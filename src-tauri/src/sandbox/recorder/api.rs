//! The flight recorder's reads through the engine's own Docker API: the egress gateway's log,
//! followed on one connection, and the sandbox's use, read on another kept between samples. On
//! Docker Desktop and Podman, Quayside opens the engine's pipe or socket itself, so following a
//! sandbox starts no process. Elsewhere each connection is one `dial-stdio` process for as long as
//! it lasts, the way the Docker API endpoint reaches the engine (`dockerapi::upstream`). Never through
//! Quayside's own endpoint, whose hooks would wake, record and screen these reads.

use std::{collections::HashMap, fmt, io, path::PathBuf, sync::Mutex, time::Duration};

use bytes::Bytes;
use http::{HeaderMap, Request, Response, header};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{body::Incoming, client::conn::http1};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Deserializer};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::{
    dockerapi::upstream::{self, Route, Stream},
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
};

/// How long the engine has to start answering, and to finish a reading.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// The most a stats reading or an error may hold; Docker's readings are a few kilobytes.
const MAX_BODY: usize = 1 << 20;
/// The longest line handed on; the rest of a longer one is dropped. The gateway's are about 150 bytes.
const MAX_LINE: usize = 64 << 10;

/// Where the Docker CLI goes with no context or host set.
#[cfg(windows)]
const DEFAULT_HOST: &str = "npipe:////./pipe/docker_engine";
#[cfg(not(windows))]
const DEFAULT_HOST: &str = "unix:///var/run/docker.sock";

// ───────────── Reaching the daemon ─────────────

/// How the recorder reaches an engine's daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// The daemon's own pipe or socket, which the Docker CLI's context names.
    Direct(String),
    /// The Docker API endpoint's route: a pipe or socket the engine serves, or a `dial-stdio` process.
    Upstream(Route),
}

impl fmt::Display for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Way::Direct(path) => f.write_str(path),
            Way::Upstream(route) => f.write_str(&route.describe()),
        }
    }
}

/// The way to `backend`'s daemon. Docker Engine on this computer is reached at the pipe or socket
/// its CLI's context names, rather than through `docker system dial-stdio`, unless that's
/// Quayside's own endpoint; every other engine the way the Docker API endpoint reaches it.
/// Podman's socket comes from `podman info`, so it's kept once found, for the recordings after.
pub async fn way(backend: &Backend) -> EngineResult<Way> {
    if backend.kind == EngineKind::Docker && backend.remote().is_none() && !backend.in_wsl() {
        let endpoint = crate::engine::proxy::containers::docker_endpoint(&backend.prefix).unwrap_or_else(|| DEFAULT_HOST.to_string());
        if let Some(path) = local_path(&endpoint) {
            if quaysides(&path) {
                return Err(EngineError::Unsupported(format!("The Docker CLI's context points at Quayside's own Docker API, {endpoint}.")));
            }
            return Ok(Way::Direct(path));
        }
    }
    let keeps = backend.kind == EngineKind::Podman && backend.remote().is_none();
    let key = (backend.exe.clone(), backend.prefix.clone());
    if keeps && let Some((_, way)) = KEPT.lock_safe().iter().find(|(k, _)| *k == key) {
        return Ok(way.clone());
    }
    let way = upstream::route_for(backend).await.map(Way::Upstream)?;
    if keeps {
        let mut kept = KEPT.lock_safe();
        kept.retain(|(k, _)| *k != key);
        kept.push((key, way.clone()));
    }
    Ok(way)
}

/// A backend's program and the arguments before its commands, which tell its engine apart.
type BackendKey = (PathBuf, Vec<String>);

/// Podman's ways found, by backend.
static KEPT: Mutex<Vec<(BackendKey, Way)>> = Mutex::new(Vec::new());

/// Forgets the way kept for `backend`, so the next recording looks for it again: a recording that
/// couldn't use it reads through the engine's commands.
pub fn forget(backend: &Backend) {
    KEPT.lock_safe().retain(|((exe, prefix), _)| !(*exe == backend.exe && *prefix == backend.prefix));
}

/// The pipe or socket an endpoint names on this computer: `npipe:////./pipe/x` is `\\.\pipe\x`.
fn local_path(endpoint: &str) -> Option<String> {
    if cfg!(windows) {
        endpoint.strip_prefix("npipe://").filter(|p| p.len() > 1).map(|p| p.replace('/', "\\"))
    } else {
        endpoint.strip_prefix("unix://").filter(|p| p.starts_with('/')).map(str::to_string)
    }
}

/// Whether a pipe or socket is Quayside's own Docker API endpoint, this build's or the installed
/// app's, or a fallback of either. Docker's default pipe, which Quayside serves where nothing else
/// does, is checked once it's open (`open_direct`).
fn quaysides(path: &str) -> bool {
    #[cfg(windows)]
    {
        path.to_ascii_lowercase().starts_with(r"\\.\pipe\quayside-docker")
    }
    #[cfg(unix)]
    {
        ["docker.sock", "docker-debug.sock"].iter().any(|name| crate::mcp::pipe::private_path(name) == std::path::Path::new(path))
    }
}

async fn open(way: &Way) -> io::Result<Stream> {
    match way {
        Way::Direct(path) => open_direct(path).await,
        Way::Upstream(route) => upstream::connect(route).await,
    }
}

/// Opens the daemon's own pipe, refusing one this process serves: Quayside's endpoint on
/// `\\.\pipe\docker_engine`.
#[cfg(windows)]
async fn open_direct(path: &str) -> io::Result<Stream> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

    let pipe = upstream::open_pipe(path).await?;
    let mut server = 0u32;
    // SAFETY: the handle is the open pipe's, and the call only writes the server's process ID.
    let known = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) } != 0;
    if known && server == std::process::id() {
        return Err(io::Error::other(format!("{path} is Quayside's own Docker API endpoint")));
    }
    Ok(Box::new(pipe))
}

#[cfg(unix)]
async fn open_direct(path: &str) -> io::Result<Stream> {
    Ok(Box::new(tokio::net::UnixStream::connect(path).await?))
}

/// Why a read through the API didn't go through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// No connection to the daemon could be opened.
    Unreachable(String),
    /// The daemon answered with an error.
    Refused { status: u16, message: String },
    /// The connection broke, or the answer couldn't be read.
    Broken(String),
}

impl ApiError {
    /// The container isn't there, which the engine's commands would find too.
    pub fn missing(&self) -> bool {
        matches!(self, ApiError::Refused { status: 404, .. })
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Unreachable(why) | ApiError::Broken(why) => f.write_str(why),
            ApiError::Refused { status, message } => write!(f, "The engine answered {status}: {message}"),
        }
    }
}

type Sender = http1::SendRequest<Empty<Bytes>>;

/// A connection to the daemon for one of a recording's streams, kept between requests and opened
/// again when it breaks.
pub struct Conn {
    way: Way,
    sender: Option<Sender>,
}

impl Conn {
    pub fn new(way: Way) -> Conn {
        Conn { way, sender: None }
    }

    async fn connect(&self) -> Result<Sender, ApiError> {
        let io = open(&self.way).await.map_err(|e| ApiError::Unreachable(format!("Quayside couldn't connect to {}: {e}", self.way)))?;
        let (sender, connection) = http1::Builder::new().handshake(TokioIo::new(io)).await.map_err(|e| ApiError::Unreachable(e.to_string()))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Ok(sender)
    }

    /// Sends `GET path` on the kept connection, or on a new one when there's none or it went away.
    async fn get(&mut self, path: &str) -> Result<Response<Incoming>, ApiError> {
        let request = || Request::get(path).header(header::HOST, "docker").body(Empty::new()).map_err(|e| ApiError::Broken(e.to_string()));
        if let Some(mut kept) = self.sender.take()
            && kept.ready().await.is_ok()
            && let Ok(response) = kept.send_request(request()?).await
        {
            self.sender = Some(kept);
            return Ok(response);
        }
        let mut sender = self.connect().await?;
        let response = sender.send_request(request()?).await.map_err(|e| ApiError::Broken(e.to_string()))?;
        self.sender = Some(sender);
        Ok(response)
    }

    /// Ends the connection: a stream left partway can't carry another request.
    fn close(&mut self) {
        self.sender = None;
    }
}

/// A container name, which becomes part of a request's path.
fn checked(name: &str) -> Result<&str, ApiError> {
    let ok = !name.is_empty() && name.len() <= 255 && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    ok.then_some(name).ok_or_else(|| ApiError::Broken(format!("“{name}” isn't a container name.")))
}

/// The engine's error for a request it refused, from its `{"message": …}`.
async fn refusal(response: Response<Incoming>) -> ApiError {
    let status = response.status();
    let body = timeout(ANSWER_WITHIN, Limited::new(response.into_body(), MAX_BODY).collect()).await;
    let text = body.ok().and_then(Result::ok).map(|c| c.to_bytes()).unwrap_or_default();
    let message = serde_json::from_slice::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("message").and_then(serde_json::Value::as_str).map(str::to_string))
        .unwrap_or_else(|| String::from_utf8_lossy(&text).trim().to_string());
    let message = if message.is_empty() { status.canonical_reason().unwrap_or_default().to_string() } else { message };
    ApiError::Refused { status: status.as_u16(), message }
}

fn slow(conn: &Conn) -> ApiError {
    ApiError::Broken(format!("{} didn't answer within {} s.", conn.way, ANSWER_WITHIN.as_secs()))
}

// ───────────── Following a log ─────────────

/// Follows a container's log from `since` (seconds since 1970), or from its start, handing each
/// whole line to `line` until the log ends, as it does when the container stops or the engine goes
/// away, or until `token` is cancelled.
pub async fn follow(conn: &mut Conn, container: &str, since: Option<u64>, token: &CancellationToken, line: &mut impl FnMut(&str)) -> Result<(), ApiError> {
    logs(conn, container, since, true, token, line).await
}

/// Reads a container's log from `since` (seconds since 1970), or from its start, up to now, once:
/// how an MCP server's recorder reads its gateway after a call.
pub async fn read(conn: &mut Conn, container: &str, since: Option<u64>, token: &CancellationToken, line: &mut impl FnMut(&str)) -> Result<(), ApiError> {
    logs(conn, container, since, false, token, line).await
}

async fn logs(
    conn: &mut Conn,
    container: &str,
    since: Option<u64>,
    follow: bool,
    token: &CancellationToken,
    line: &mut impl FnMut(&str),
) -> Result<(), ApiError> {
    let mut path = format!("/containers/{}/logs?follow={}&stdout=1&stderr=1", checked(container)?, u8::from(follow));
    if let Some(since) = since {
        path.push_str(&format!("&since={since}"));
    }
    let answer = tokio::select! {
        () = token.cancelled() => return Ok(()),
        answer = timeout(ANSWER_WITHIN, conn.get(&path)) => answer,
    };
    let response = match answer {
        Ok(response) => response?,
        Err(_) => {
            conn.close();
            return Err(slow(conn));
        }
    };
    if !response.status().is_success() {
        return Err(refusal(response).await);
    }
    let mut demux = Demux::new(layout(response.headers()));
    let mut body = response.into_body();
    loop {
        let frame = tokio::select! {
            () = token.cancelled() => {
                conn.close();
                return Ok(());
            }
            frame = body.frame() => frame,
        };
        let failed = match frame {
            None => return Ok(()),
            Some(Err(e)) => e.to_string(),
            Some(Ok(frame)) => match frame.data_ref().map(|data| demux.push(data, &mut |_, text| line(text))) {
                Some(Err(e)) => e,
                _ => continue,
            },
        };
        conn.close();
        return Err(ApiError::Broken(failed));
    }
}

/// A log's layout, from its response's type. Docker names a multiplexed one since API 1.42; an older
/// daemon or another engine may call either `raw-stream`, so its first bytes tell.
fn layout(headers: &HeaderMap) -> Layout {
    let multiplexed = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.contains("multiplexed-stream"));
    if multiplexed { Layout::Multiplexed } else { Layout::Unknown }
}

/// Which of a container's outputs a line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Stdout,
    Stderr,
}

/// How the body of a container's log is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Frames, each an 8-byte header (its stream, then its length in big-endian) and that many bytes.
    Multiplexed,
    /// The output as it is, stdout and stderr together, as a container with a TTY writes it.
    Raw,
    /// Not known yet: a header's stream and three zero bytes, or anything else.
    Unknown,
}

/// Whole lines from the body of `GET /containers/{id}/logs`, which may split a frame or a line
/// across reads anywhere: an unfinished line is held until the rest of it arrives.
pub struct Demux {
    layout: Layout,
    /// The header being read, or while the layout isn't known, the body's first bytes.
    head: [u8; 8],
    head_len: usize,
    /// Within a frame, what's left of it, and whose output it is.
    in_frame: bool,
    left: usize,
    output: Output,
    /// The engine's own error, sent as a frame of stream 3, as it's read.
    error: Option<Vec<u8>>,
    /// The unfinished line of stdout and of stderr.
    held: [Vec<u8>; 2],
}

impl Demux {
    pub fn new(layout: Layout) -> Demux {
        Demux { layout, head: [0; 8], head_len: 0, in_frame: false, left: 0, output: Output::Stdout, error: None, held: [Vec::new(), Vec::new()] }
    }

    /// Reads the next bytes of the body, handing `line` each line they finish, without its line
    /// break. An error is the engine's own, sent in the log, or a body that isn't a log.
    pub fn push(&mut self, mut bytes: &[u8], line: &mut impl FnMut(Output, &str)) -> Result<(), String> {
        if self.layout == Layout::Unknown {
            let take = (4 - self.head_len).min(bytes.len());
            self.head[self.head_len..self.head_len + take].copy_from_slice(&bytes[..take]);
            self.head_len += take;
            bytes = &bytes[take..];
            let seen = &self.head[..self.head_len];
            let raw = seen.first().is_some_and(|stream| *stream > 3) || seen.iter().skip(1).any(|b| *b != 0);
            if !raw && self.head_len < 4 {
                return Ok(());
            }
            self.layout = if raw { Layout::Raw } else { Layout::Multiplexed };
            let (first, len) = (self.head, std::mem::take(&mut self.head_len));
            self.push(&first[..len], line)?;
        }
        if self.layout == Layout::Raw {
            self.text(Output::Stdout, bytes, line);
            return Ok(());
        }
        loop {
            if !self.in_frame {
                if bytes.is_empty() {
                    return Ok(());
                }
                let take = (8 - self.head_len).min(bytes.len());
                self.head[self.head_len..self.head_len + take].copy_from_slice(&bytes[..take]);
                self.head_len += take;
                bytes = &bytes[take..];
                if self.head_len < 8 {
                    return Ok(());
                }
                self.head_len = 0;
                match self.head[0] {
                    0 | 1 => self.output = Output::Stdout,
                    2 => self.output = Output::Stderr,
                    3 => self.error = Some(Vec::new()),
                    other => return Err(format!("The log's stream {other} isn't one Docker sends.")),
                }
                self.left = u32::from_be_bytes([self.head[4], self.head[5], self.head[6], self.head[7]]) as usize;
                self.in_frame = true;
            }
            let (payload, rest) = bytes.split_at(self.left.min(bytes.len()));
            match &mut self.error {
                Some(message) => keep(message, payload),
                None => self.text(self.output, payload, line),
            }
            self.left -= payload.len();
            bytes = rest;
            if self.left > 0 {
                return Ok(());
            }
            self.in_frame = false;
            if let Some(message) = self.error.take() {
                return Err(String::from_utf8_lossy(&message).trim().to_string());
            }
        }
    }

    fn text(&mut self, output: Output, mut bytes: &[u8], line: &mut impl FnMut(Output, &str)) {
        let held = &mut self.held[output as usize];
        while let Some(end) = bytes.iter().position(|b| *b == b'\n') {
            if held.is_empty() {
                hand(output, &bytes[..end], line);
            } else {
                keep(held, &bytes[..end]);
                hand(output, held, line);
                held.clear();
            }
            bytes = &bytes[end + 1..];
        }
        keep(held, bytes);
    }
}

/// Adds to an unfinished line, up to `MAX_LINE`.
fn keep(held: &mut Vec<u8>, bytes: &[u8]) {
    let room = MAX_LINE.saturating_sub(held.len());
    held.extend_from_slice(&bytes[..bytes.len().min(room)]);
}

fn hand(output: Output, raw: &[u8], line: &mut impl FnMut(Output, &str)) {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    match std::str::from_utf8(raw) {
        Ok(text) => line(output, text),
        Err(_) => line(output, &String::from_utf8_lossy(raw)),
    }
}

// ───────────── Reading a container's use ─────────────

/// One reading of a container's use, `stream=0&one-shot=1`: the engine reads it once, where
/// `docker stats` has it read twice a second apart.
pub async fn stats(conn: &mut Conn, container: &str) -> Result<Stats, ApiError> {
    let path = format!("/containers/{}/stats?stream=0&one-shot=1", checked(container)?);
    let read = async {
        let response = conn.get(&path).await?;
        if !response.status().is_success() {
            return Err(refusal(response).await);
        }
        let body = Limited::new(response.into_body(), MAX_BODY).collect().await.map_err(|e| ApiError::Broken(e.to_string()))?.to_bytes();
        serde_json::from_slice(&body).map_err(|e| ApiError::Broken(format!("The engine's reading couldn't be read: {e}")))
    };
    let result = match timeout(ANSWER_WITHIN, read).await {
        Ok(result) => result,
        Err(_) => Err(slow(conn)),
    };
    if matches!(result, Err(ApiError::Broken(_))) {
        conn.close();
    }
    result
}

/// A reading of a container's use as the engine wrote it: a one-shot one, or the first two
/// documents of a stream. For the live tests, which print them to refresh the fixtures.
#[cfg(test)]
pub async fn stats_text(conn: &mut Conn, container: &str, stream: bool) -> Result<Vec<String>, ApiError> {
    let name = checked(container)?;
    let path = if stream { format!("/containers/{name}/stats?stream=1") } else { format!("/containers/{name}/stats?stream=0&one-shot=1") };
    let response = conn.get(&path).await?;
    if !response.status().is_success() {
        return Err(refusal(response).await);
    }
    let mut body = response.into_body();
    let (mut text, mut docs) = (Vec::new(), Vec::new());
    while docs.len() < if stream { 2 } else { 1 } {
        let Some(frame) = timeout(ANSWER_WITHIN, body.frame()).await.map_err(|_| slow(conn))? else { break };
        if let Some(data) = frame.map_err(|e| ApiError::Broken(e.to_string()))?.data_ref() {
            text.extend_from_slice(data);
        }
        while let Some(end) = text.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = text.drain(..=end).collect();
            docs.extend(Some(String::from_utf8_lossy(&line).trim().to_string()).filter(|l| !l.is_empty()));
        }
    }
    docs.extend(Some(String::from_utf8_lossy(&text).trim().to_string()).filter(|l| !l.is_empty() && docs.is_empty()));
    conn.close();
    Ok(docs)
}

/// What a reading takes from `GET /containers/{id}/stats`, as Docker, Podman and Quayside's own
/// answer for Apple's containers write it.
#[derive(Deserialize, Default, Debug)]
pub struct Stats {
    #[serde(default, deserialize_with = "or_default")]
    cpu_stats: Cpu,
    #[serde(default, deserialize_with = "or_default")]
    precpu_stats: Cpu,
    #[serde(default, deserialize_with = "or_default")]
    memory_stats: Memory,
    #[serde(default, deserialize_with = "or_default")]
    pids_stats: Pids,
    #[serde(default)]
    networks: Option<HashMap<String, Net>>,
}

#[derive(Deserialize, Default, Debug)]
struct Cpu {
    #[serde(default, deserialize_with = "or_default")]
    cpu_usage: CpuUsage,
    #[serde(default)]
    system_cpu_usage: Option<u64>,
    #[serde(default)]
    online_cpus: Option<u32>,
}

#[derive(Deserialize, Default, Debug)]
struct CpuUsage {
    #[serde(default)]
    total_usage: u64,
    #[serde(default)]
    percpu_usage: Option<Vec<u64>>,
}

#[derive(Deserialize, Default, Debug)]
struct Memory {
    #[serde(default)]
    usage: Option<u64>,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    stats: Option<MemoryStats>,
}

#[derive(Deserialize, Default, Debug)]
struct MemoryStats {
    /// cgroup v2's page cache that can be dropped.
    #[serde(default)]
    inactive_file: Option<u64>,
    /// cgroup v1's.
    #[serde(default)]
    total_inactive_file: Option<u64>,
}

#[derive(Deserialize, Default, Debug)]
struct Pids {
    #[serde(default)]
    current: Option<u64>,
}

#[derive(Deserialize, Default, Debug)]
struct Net {
    #[serde(default)]
    rx_bytes: u64,
    #[serde(default)]
    tx_bytes: u64,
}

/// A field an engine may write as `null`.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// The CPU counters of a reading, which the next one is measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counters {
    /// The container's CPU time.
    cpu_ns: u64,
    /// Every CPU's time on the engine's host, 0 when the engine doesn't say.
    system_ns: u64,
    /// When Quayside took the reading, 0 for the engine's own earlier one.
    at_ms: u64,
}

/// A container's use at one reading. Its CPU is a share of one core, 100% for a whole one, as
/// `docker stats` shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    /// `None` for a first reading, which has nothing to be measured against.
    pub cpu_pct: Option<f64>,
    pub memory_bytes: u64,
    pub memory_limit_bytes: Option<u64>,
    pub pids: Option<u32>,
    pub net_in_bytes: u64,
    pub net_out_bytes: u64,
}

impl Stats {
    /// What an engine answers for a container that isn't running: nothing was read.
    pub fn is_empty(&self) -> bool {
        self.cpu_stats.cpu_usage.total_usage == 0 && self.memory_stats.usage.unwrap_or(0) == 0
    }

    /// The container's use at this reading, taken at `at_ms`, and its counters. The CPU is worked
    /// out as `docker stats` does, from the change in the container's CPU time over the change in
    /// the host's, times its CPUs: since `before`, the reading before this one, or else since the
    /// engine's own earlier reading (`precpu_stats`), which a one-shot reading doesn't have.
    pub fn read(&self, at_ms: u64, before: Option<&Counters>) -> (Use, Counters) {
        let cpu = &self.cpu_stats;
        let now = Counters { cpu_ns: cpu.cpu_usage.total_usage, system_ns: cpu.system_cpu_usage.unwrap_or(0), at_ms };
        let online = cpu.online_cpus.filter(|n| *n > 0).or_else(|| cpu.cpu_usage.percpu_usage.as_ref().map(|p| p.len() as u32)).unwrap_or(1).max(1);
        let engines = Counters { cpu_ns: self.precpu_stats.cpu_usage.total_usage, system_ns: self.precpu_stats.system_cpu_usage.unwrap_or(0), at_ms: 0 };
        let cpu_pct = share(&now, before.unwrap_or(&engines), online);
        let memory = &self.memory_stats;
        let (rx, tx) = self.networks.iter().flatten().fold((0u64, 0u64), |(rx, tx), (_, n)| (rx.saturating_add(n.rx_bytes), tx.saturating_add(n.tx_bytes)));
        let usage = Use {
            cpu_pct,
            memory_bytes: memory_used(memory),
            memory_limit_bytes: memory.limit.filter(|l| *l > 0),
            pids: self.pids_stats.current.filter(|p| *p > 0).map(|p| u32::try_from(p).unwrap_or(u32::MAX)),
            net_in_bytes: rx,
            net_out_bytes: tx,
        };
        (usage, now)
    }
}

/// The share of one core used between two readings: from the host's CPU time when both have it,
/// else from the time between them. `None` when there's nothing to measure, or the container's CPU
/// time went backwards, as it does when the container restarts.
fn share(now: &Counters, before: &Counters, online: u32) -> Option<f64> {
    let cpu = now.cpu_ns.checked_sub(before.cpu_ns)? as f64;
    if before.system_ns > 0 && now.system_ns > before.system_ns {
        return Some(cpu / (now.system_ns - before.system_ns) as f64 * f64::from(online) * 100.0);
    }
    let wall_ms = now.at_ms.checked_sub(before.at_ms).filter(|ms| *ms > 0 && before.at_ms > 0)?;
    Some(cpu / (wall_ms as f64 * 1e6) * 100.0)
}

/// Memory in use without the page cache the kernel can drop, as `docker stats` shows it.
fn memory_used(memory: &Memory) -> u64 {
    let usage = memory.usage.unwrap_or(0);
    let stats = memory.stats.as_ref();
    for cache in [stats.and_then(|s| s.total_inactive_file), stats.and_then(|s| s.inactive_file)].into_iter().flatten() {
        if cache < usage {
            return usage - cache;
        }
    }
    usage
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// One frame of a multiplexed log, as Docker writes it.
    pub(crate) fn frame(stream: u8, text: &str) -> Vec<u8> {
        let mut frame = vec![stream, 0, 0, 0];
        frame.extend((text.len() as u32).to_be_bytes());
        frame.extend(text.as_bytes());
        frame
    }

    /// Every line `body` makes, read in the pieces `cuts` split it into.
    fn lines(layout: Layout, body: &[u8], cuts: &[usize]) -> Result<Vec<(Output, String)>, String> {
        let mut demux = Demux::new(layout);
        let mut out = Vec::new();
        let mut from = 0;
        for &cut in cuts.iter().chain(std::iter::once(&body.len())) {
            demux.push(&body[from..cut], &mut |output, text| out.push((output, text.to_string())))?;
            from = cut;
        }
        Ok(out)
    }

    #[test]
    fn frames_split_anywhere_make_the_same_lines() {
        let body = [frame(1, "first line\nsecond "), frame(2, "a warning\n"), frame(1, "line\n"), frame(0, ""), frame(1, "third\r\n")].concat();
        let want: Vec<(Output, String)> =
            [(Output::Stdout, "first line"), (Output::Stderr, "a warning"), (Output::Stdout, "second line"), (Output::Stdout, "third")]
                .map(|(o, t)| (o, t.to_string()))
                .to_vec();
        for layout in [Layout::Multiplexed, Layout::Unknown] {
            for a in 0..=body.len() {
                for b in a..=body.len() {
                    assert_eq!(lines(layout, &body, &[a, b]).unwrap(), want, "{layout:?} cut at {a} and {b}");
                }
            }
            let one_at_a_time: Vec<usize> = (1..body.len()).collect();
            assert_eq!(lines(layout, &body, &one_at_a_time).unwrap(), want, "{layout:?} a byte at a time");
        }
    }

    #[test]
    fn a_line_is_held_until_the_rest_of_it_arrives() {
        let mut demux = Demux::new(Layout::Multiplexed);
        let mut out: Vec<String> = Vec::new();
        demux.push(&frame(1, "1798491581.784      0 172.20.0.3 TCP_DENIED/403 1559 CONNECT py"), &mut |_, t| out.push(t.into())).unwrap();
        demux.push(&frame(2, "squid's own log\n"), &mut |_, t| out.push(t.into())).unwrap();
        assert_eq!(out, ["squid's own log"], "another output's line doesn't finish it");
        demux.push(&frame(1, "pi.org:443 - HIER_NONE/- text/html\n"), &mut |_, t| out.push(t.into())).unwrap();
        assert_eq!(out[1], "1798491581.784      0 172.20.0.3 TCP_DENIED/403 1559 CONNECT pypi.org:443 - HIER_NONE/- text/html");
    }

    #[test]
    fn a_tty_log_has_no_headers() {
        let body = b"2026/12/28 20:59:46| Accepting HTTP Socket connections\r\n1798491579.062    334 172.20.0.3 TCP_TUNNEL/200 5415 CONNECT github.com:443 - HIER_DIRECT/1.2.3.4 -\n";
        let want = [
            "2026/12/28 20:59:46| Accepting HTTP Socket connections",
            "1798491579.062    334 172.20.0.3 TCP_TUNNEL/200 5415 CONNECT github.com:443 - HIER_DIRECT/1.2.3.4 -",
        ];
        for layout in [Layout::Raw, Layout::Unknown] {
            for cut in 0..=body.len() {
                let got = lines(layout, body, &[cut]).unwrap();
                assert_eq!(got.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), want, "{layout:?} cut at {cut}");
                assert!(got.iter().all(|(o, _)| *o == Output::Stdout));
            }
        }
        // A short first read can't tell yet, and a byte that can't start a header settles it.
        assert_eq!(lines(Layout::Unknown, b"\x01\x00ab\n", &[1, 2]).unwrap(), [(Output::Stdout, "\x01\x00ab".to_string())]);
    }

    #[test]
    fn the_engines_own_error_ends_the_log_and_a_body_that_isnt_a_log_is_refused() {
        let body = [frame(1, "a line\n"), frame(3, "error from daemon in stream: the log file was rotated\n")].concat();
        let mut seen = Vec::new();
        let mut demux = Demux::new(Layout::Multiplexed);
        let error = demux.push(&body, &mut |_, t| seen.push(t.to_string())).unwrap_err();
        assert_eq!((seen.as_slice(), error.as_str()), (&["a line".to_string()][..], "error from daemon in stream: the log file was rotated"));
        assert!(lines(Layout::Multiplexed, &[9, 0, 0, 0, 0, 0, 0, 1, b'x'], &[]).is_err());
    }

    #[test]
    fn a_line_past_the_longest_is_cut_and_the_next_comes_whole() {
        let long = "x".repeat(MAX_LINE + 10);
        let body = [frame(1, &long[..40_000]), frame(1, &format!("{}\nnext\n", &long[40_000..]))].concat();
        let got = lines(Layout::Multiplexed, &body, &[]).unwrap();
        assert_eq!((got[0].1.len(), got[1].1.as_str()), (MAX_LINE, "next"));
    }

    /// What `docker stats` printed, as numbers.
    #[derive(Debug)]
    struct Shown {
        cpu_pct: Option<f64>,
        memory_bytes: u64,
        memory_limit_bytes: u64,
        net_in_bytes: u64,
        net_out_bytes: u64,
        pids: u32,
    }

    /// A recorded engine's stats documents, `stats-<name>.json` in
    /// `tests/fixtures/sandbox-recorder/<engine>`, what `docker stats` printed for each very
    /// document (`docker-stats.json`), and the names it printed them for. The CLI saw each document
    /// replayed to it, or, for `no-stream`, through a tee between it and the engine for its own
    /// request. `one-shot-pair` is the second one-shot reading with the first one's `cpu_stats` as
    /// its `precpu_stats`, which is how the recorder measures the second against the first.
    fn recorded(engine: &str) -> (impl Fn(&str) -> Stats, impl Fn(&str) -> Shown, Vec<String>) {
        use crate::engine::parse::{parse_percent, parse_size_pair};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sandbox-recorder").join(engine);
        let docs = dir.clone();
        let shown: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("docker-stats.json")).unwrap()).unwrap();
        let names = shown["shown"].as_object().unwrap().keys().cloned().collect();
        let doc = move |name: &str| serde_json::from_str::<Stats>(&std::fs::read_to_string(docs.join(format!("stats-{name}.json"))).unwrap()).unwrap();
        let cli = move |name: &str| {
            let text = |key: &str| shown["shown"][name][key].as_str().unwrap_or_else(|| panic!("{name} has {key}")).to_string();
            let ((memory_bytes, memory_limit_bytes), (net_in_bytes, net_out_bytes)) = (parse_size_pair(&text("MemUsage")), parse_size_pair(&text("NetIO")));
            Shown {
                cpu_pct: parse_percent(&text("CPUPerc")),
                memory_bytes,
                memory_limit_bytes,
                net_in_bytes,
                net_out_bytes,
                pids: text("PIDs").parse().unwrap(),
            }
        };
        (doc, cli, names)
    }

    /// Whether `ours` reads as `shown` in the CLI's rounding: `digits` significant digits.
    fn rounds_to(ours: u64, shown: u64, digits: i32) -> bool {
        ours.abs_diff(shown) as f64 <= shown as f64 * 0.5 * 10f64.powi(1 - digits) + 1.0
    }

    #[test]
    fn readings_agree_with_docker_stats_for_the_same_documents() {
        for engine in ["docker-29.10.2", "podman-6.2.1"] {
            let (doc, cli, names) = recorded(engine);
            let (_, first) = doc("one-shot-1").read(1_000, None);
            for name in &names {
                let pair = name == "one-shot-pair";
                let stats = doc(if pair { "one-shot-2" } else { name.as_str() });
                let (used, _) = stats.read(2_000, pair.then_some(&first));
                let shown = cli(name);
                let what = format!("{engine} {name}");
                // Memory: 4 significant digits in MiB or GiB; network: 3 in kB or MB.
                assert!(rounds_to(used.memory_bytes, shown.memory_bytes, 4), "{what}: {used:?} against {shown:?}");
                assert!(used.memory_limit_bytes.is_some_and(|limit| rounds_to(limit, shown.memory_limit_bytes, 4)), "{what}: {used:?} against {shown:?}");
                assert!(
                    rounds_to(used.net_in_bytes, shown.net_in_bytes, 3) && rounds_to(used.net_out_bytes, shown.net_out_bytes, 3),
                    "{what}: {used:?} against {shown:?}"
                );
                assert_eq!(used.pids, Some(shown.pids), "{what}");
                // Measured against the reading before it, or against the engine's own earlier
                // reading when the document carries one, over the host's CPU time since then.
                // Without an earlier reading, the CLI shows the share since the container started.
                // When the host's time hasn't moved on, as in Podman's first streamed reading,
                // taken a millisecond after its earlier one, the CLI shows 0. The recorder shows
                // nothing for either.
                let earlier = if pair { first.system_ns } else { stats.precpu_stats.system_cpu_usage.unwrap_or(0) };
                let measured = earlier > 0 && stats.cpu_stats.system_cpu_usage.unwrap_or(0) > earlier;
                match (used.cpu_pct, shown.cpu_pct) {
                    (Some(ours), Some(theirs)) => assert!(measured && (ours - theirs).abs() <= 0.005 + 1e-9, "{what}: CPU {ours} against {theirs}"),
                    (ours, _) => assert!(!measured && ours.is_none(), "{what}: CPU {ours:?} against {:?}", shown.cpu_pct),
                }
            }
        }
    }

    #[test]
    fn a_reading_without_the_hosts_cpu_time_is_measured_by_the_clock_and_a_restart_starts_again() {
        let reading = |cpu_ns: u64| {
            serde_json::from_value::<Stats>(serde_json::json!({ "cpu_stats": { "cpu_usage": { "total_usage": cpu_ns } }, "memory_stats": { "usage": 1 } }))
                .unwrap()
        };
        let (_, first) = reading(4_000_000_000).read(10_000, None);
        let (used, second) = reading(5_500_000_000).read(13_000, Some(&first));
        assert_eq!(used.cpu_pct, Some(50.0), "1.5 s of CPU in 3 s is half a core");
        assert_eq!(reading(100_000_000).read(16_000, Some(&second)).0.cpu_pct, None, "its CPU time went back: it restarted");
        assert!(
            serde_json::from_str::<Stats>(r#"{"read":"0001-01-01T00:00:00Z","cpu_stats":{"cpu_usage":{"total_usage":0}},"memory_stats":{}}"#)
                .unwrap()
                .is_empty()
        );
        let nulls: Stats = serde_json::from_str(
            r#"{"cpu_stats":null,"precpu_stats":{"cpu_usage":null},"memory_stats":{"usage":5,"stats":null},"pids_stats":null,"networks":null}"#,
        )
        .unwrap();
        assert_eq!(nulls.read(1, None).0.memory_bytes, 5, "an engine's nulls read as nothing");
    }

    #[tokio::test]
    async fn podmans_socket_is_asked_for_once_and_again_once_forgotten() {
        let runs = std::env::temp_dir().join(format!("quayside-test-podman-way-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&runs);
        // A stand-in for `podman info` that notes each run and names a socket.
        #[cfg(windows)]
        let (podman, socket) = {
            let runs = runs.display().to_string();
            let prefix = ["/d", "/c", "echo", "run>>", &runs, "&", "echo", "npipe:////./pipe/quayside-test-podman", "&", "rem"];
            (
                Backend { kind: EngineKind::Podman, exe: r"C:\Windows\System32\cmd.exe".into(), prefix: prefix.map(String::from).to_vec() },
                r"\\.\pipe\quayside-test-podman",
            )
        };
        #[cfg(unix)]
        let (podman, socket) = {
            let script = format!("echo run >> '{}'; echo unix:///tmp/quayside-test-podman.sock", runs.display());
            (Backend { kind: EngineKind::Podman, exe: "/bin/sh".into(), prefix: vec!["-c".into(), script, "sh".into()] }, "/tmp/quayside-test-podman.sock")
        };
        let asked = || std::fs::read_to_string(&runs).map_or(0, |text| text.lines().count());
        let found = Way::Upstream(Route::Socket(socket.into()));
        assert_eq!(way(&podman).await.unwrap(), found);
        assert_eq!(way(&podman).await.unwrap(), found);
        assert_eq!(asked(), 1, "the second recording uses the socket the first found");
        forget(&podman);
        assert_eq!(way(&podman).await.unwrap(), found);
        assert_eq!(asked(), 2, "a recording that couldn't use it has the next one ask again");
        forget(&podman);
        let _ = std::fs::remove_file(&runs);
    }

    #[test]
    fn docker_is_reached_at_its_own_pipe_or_socket_and_never_at_quaysides() {
        if cfg!(windows) {
            assert_eq!(local_path("npipe:////./pipe/dockerDesktopLinuxEngine").as_deref(), Some(r"\\.\pipe\dockerDesktopLinuxEngine"));
            assert_eq!(local_path("unix:///var/run/docker.sock"), None);
            assert!(quaysides(r"\\.\pipe\quayside-docker") && quaysides(r"\\.\PIPE\Quayside-Docker-debug"));
            assert!(quaysides(r"\\.\pipe\quayside-docker-0123456789abcdef0123456789abcdef"));
            assert!(!quaysides(r"\\.\pipe\docker_engine") && !quaysides(r"\\.\pipe\podman-machine-default"));
        } else {
            assert_eq!(local_path("unix:///var/run/docker.sock").as_deref(), Some("/var/run/docker.sock"));
            assert_eq!(local_path("npipe:////./pipe/docker_engine"), None);
            assert!(quaysides(&crate::dockerapi::own_address()));
            assert!(!quaysides("/var/run/docker.sock"));
        }
        assert_eq!(local_path("tcp://127.0.0.1:2375"), None);
        assert_eq!(local_path("ssh://dev@build-box"), None);
        assert!(checked("quayside-sbx-0f3a9c2e-egress").is_ok());
        for bad in ["", "-x", "../containers", "a/b", "a?follow=0", "a b"] {
            assert!(checked(bad).is_err(), "{bad:?}");
        }
    }
}
