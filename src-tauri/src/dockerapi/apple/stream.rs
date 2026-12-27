//! Apple endpoints whose answers stream or take over the connection: logs, attach, exec, stats,
//! events, waits, pulls, pushes, builds and archives, and the Docker API Apple's containers reach
//! for themselves (Testcontainers' Ryuk).

use std::{
    collections::HashMap,
    convert::Infallible,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::{BufMut, Bytes, BytesMut};
use http::{HeaderMap, HeaderValue, Request, Response, StatusCode, header};
use http_body_util::BodyExt;
use hyper::{
    body::{Frame, Incoming},
    upgrade::OnUpgrade,
};
use hyper_util::rt::TokioIo;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{broadcast, mpsc},
};

use super::{Query, Reply, bad_request, container, convert, find_image, id_of, images, items, now_ns, platform, unsupported};
use crate::{
    dockerapi::{
        Cli, Target,
        proxy::{self, Body},
        wslc::cli_error,
    },
    engine::{cli, strings},
    locks::LockExt,
    streams::LossyLines,
};

const RAW: &str = "application/vnd.docker.raw-stream";
const MULTIPLEXED: &str = "application/vnd.docker.multiplexed-stream";
/// Long enough for a big image to save or load.
const LONG: Duration = Duration::from_secs(30 * 60);

struct Shared {
    execs: Mutex<HashMap<String, Arc<Exec>>>,
    /// Archives copied into a container before it started, by container: Apple copies into
    /// running containers only, so they go in as it starts.
    pending: Mutex<HashMap<String, Vec<(String, PathBuf)>>>,
    /// Each container's last CPU reading (microseconds) and when it was taken (nanoseconds).
    samples: Mutex<HashMap<String, (u64, i64)>>,
    /// The port of the Docker API Quayside opens for Apple's containers, once open.
    bridge: tokio::sync::Mutex<Option<u16>>,
    events: broadcast::Sender<Value>,
    polling: AtomicBool,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        execs: Mutex::default(),
        pending: Mutex::default(),
        samples: Mutex::default(),
        bridge: tokio::sync::Mutex::default(),
        events: broadcast::channel(256).0,
        polling: AtomicBool::new(false),
    })
}

/// 64 hex digits, like Docker's IDs.
pub(super) fn random_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seed = format!("{}-{}-{}", now_ns(), std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
    Sha256::digest(seed.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Drops what Quayside kept for a container that's gone.
pub(super) fn forget(id: &str) {
    let s = shared();
    s.execs.lock_safe().retain(|_, e| e.container != id);
    s.samples.lock_safe().remove(id);
    for (_, file) in s.pending.lock_safe().remove(id).unwrap_or_default() {
        let _ = std::fs::remove_file(file);
    }
}

fn temp_path(what: &str) -> PathBuf {
    std::env::temp_dir().join(format!("quayside-apple-{what}-{}", &random_id()[..16]))
}

/// Deletes a temp file or folder when dropped, so a client leaving mid-request (which drops the
/// handler's future) doesn't leave it behind. `keep` hands the path on to whatever cleans it up.
struct Temp(Option<PathBuf>);

impl Temp {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }

    fn keep(mut self) -> PathBuf {
        self.0.take().unwrap_or_default()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }
}

fn program(target: &Target) -> Result<PathBuf, Response<Body>> {
    target.cli.program().map(Path::to_path_buf).ok_or_else(|| unsupported("This needs Apple's container CLI."))
}

fn io_error(e: std::io::Error) -> Response<Body> {
    proxy::error(StatusCode::INTERNAL_SERVER_ERROR, format!("Quayside couldn't use a temporary file: {e}"))
}

// ───────────── Bodies that stream ─────────────

struct Channel(mpsc::Receiver<Bytes>);

impl hyper::body::Body for Channel {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|chunk| chunk.map(|b| Ok(Frame::data(b))))
    }
}

fn body_of(rx: mpsc::Receiver<Bytes>) -> Body {
    Channel(rx).map_err(|never| match never {}).boxed()
}

fn channel() -> (mpsc::Sender<Bytes>, Body) {
    let (tx, rx) = mpsc::channel(64);
    (tx, body_of(rx))
}

fn streaming(content_type: &'static str, body: Body) -> Response<Body> {
    let mut response = Response::new(body);
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

/// Docker's multiplexed stream: each chunk after an 8-byte header naming its stream (1 for stdout,
/// 2 for stderr) and its length.
pub(super) fn frame(stream: u8, data: &[u8]) -> Bytes {
    let mut out = BytesMut::with_capacity(8 + data.len());
    out.put_u8(stream);
    out.put_bytes(0, 3);
    out.put_u32(data.len() as u32);
    out.extend_from_slice(data);
    out.freeze()
}

fn chunk(stream: u8, data: &[u8], raw: bool) -> Bytes {
    if raw { Bytes::copy_from_slice(data) } else { frame(stream, data) }
}

fn json_line(value: &Value) -> Bytes {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    Bytes::from(bytes)
}

/// Takes over the client's connection (`101 Switching Protocols`). What `output` carries goes to
/// the client, whose connection closes when it ends; what the client sends goes to `input`.
fn hijack(upgrade: OnUpgrade, content_type: &'static str, output: mpsc::Receiver<Bytes>, input: Option<mpsc::Sender<Bytes>>) -> Response<Body> {
    tokio::spawn(async move {
        if let Ok(io) = upgrade.await {
            join(TokioIo::new(io), output, input).await;
        }
    });
    let mut response = Response::new(proxy::empty_body());
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("tcp"));
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

async fn join<S>(io: S, mut output: mpsc::Receiver<Bytes>, input: Option<mpsc::Sender<Bytes>>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut read, mut write) = tokio::io::split(io);
    let inbound = async move {
        let mut buf = vec![0u8; 16 << 10];
        while let Ok(n) = read.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if let Some(tx) = &input {
                let _ = tx.send(Bytes::copy_from_slice(&buf[..n])).await;
            }
        }
        // The client is done sending: the process sees the end of its input.
        drop(input);
        std::future::pending::<()>().await
    };
    let outbound = async move {
        while let Some(chunk) = output.recv().await {
            if write.write_all(&chunk).await.is_err() {
                return;
            }
        }
        let _ = write.flush().await;
        let _ = write.shutdown().await;
    };
    tokio::select! {
        () = outbound => {}
        () = inbound => {}
    }
}

/// Sends what a pipe prints; false once the client has gone.
async fn pump(pipe: Option<impl AsyncRead + Unpin>, stream: u8, output: &mpsc::Sender<Bytes>, raw: bool) -> bool {
    let Some(mut pipe) = pipe else { return true };
    let mut buf = vec![0u8; 32 << 10];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => return true,
            Ok(n) => {
                if output.send(chunk(stream, &buf[..n], raw)).await.is_err() {
                    return false;
                }
            }
        }
    }
}

/// Runs `container args`, sending its output as Docker's multiplexed stream (or raw), with `input`
/// on its stdin. The exit code, or `None` when it couldn't run or the client left.
async fn run_piped(exe: &Path, args: &[String], output: &mpsc::Sender<Bytes>, input: Option<mpsc::Receiver<Bytes>>, raw: bool) -> Option<i64> {
    let mut command = cli::command(exe, args);
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = output.send(chunk(2, format!("{e}\n").as_bytes(), raw)).await;
            return None;
        }
    };
    cli::contain(&child);
    let feed = match (child.stdin.take(), input) {
        (Some(mut stdin), Some(mut input)) => Some(tokio::spawn(async move {
            while let Some(chunk) = input.recv().await {
                if stdin.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        })),
        _ => None,
    };
    let pumps = async { tokio::join!(pump(child.stdout.take(), 1, output, raw), pump(child.stderr.take(), 2, output, raw)) };
    // The client leaving ends it, even when the process is quiet and no send has failed yet.
    let left = tokio::select! {
        (out, err) = pumps => !(out && err),
        () = output.closed() => true,
    };
    if let Some(feed) = feed {
        feed.abort();
    }
    if left {
        let _ = child.kill().await;
        return None;
    }
    child.wait().await.ok().and_then(|s| s.code()).map(i64::from)
}

/// Sends a command's stdout as it comes, unframed (archives, exports).
async fn send_stdout(exe: &Path, args: &[String], output: &mpsc::Sender<Bytes>) {
    let mut command = cli::command(exe, args);
    command.stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else { return };
    cli::contain(&child);
    if !pump(child.stdout.take(), 1, output, true).await {
        let _ = child.kill().await;
    }
    let _ = child.wait().await;
}

/// Runs a command whose output is progress, sending each line as `line_json` makes it. A failure
/// comes back as its error message.
async fn progress(exe: &Path, args: &[String], output: &mpsc::Sender<Bytes>, line_json: impl Fn(&str) -> Value) -> Result<(), String> {
    let mut child = cli::command(exe, args).spawn().map_err(|e| e.to_string())?;
    cli::contain(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else { return Err("The command's output couldn't be read.".into()) };
    let (mut out, mut err) = (LossyLines::new(BufReader::new(stdout)), LossyLines::new(BufReader::new(stderr)));
    let (mut out_done, mut err_done) = (false, false);
    let mut errors: Vec<String> = Vec::new();
    while !(out_done && err_done) {
        let (line, is_err) = tokio::select! {
            line = out.next_line(), if !out_done => (line, false),
            line = err.next_line(), if !err_done => (line, true),
        };
        let Ok(Some(line)) = line else {
            if is_err { err_done = true } else { out_done = true }
            continue;
        };
        for part in line.split('\r').map(str::trim_end).filter(|p| !p.trim().is_empty()) {
            if is_err {
                errors.push(part.to_string());
                if errors.len() > 20 {
                    errors.remove(0);
                }
            }
            if output.send(json_line(&line_json(part))).await.is_err() {
                let _ = child.kill().await;
                return Err("The client left.".into());
            }
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(cli::command_error(&errors.join("\n"), "").to_string()) }
}

/// Streams a file, then deletes it.
fn send_file(file: PathBuf, content_type: &'static str) -> Response<Body> {
    let (tx, body) = channel();
    tokio::spawn(async move {
        if let Ok(mut f) = tokio::fs::File::open(&file).await {
            let mut buf = vec![0u8; 64 << 10];
            while let Ok(n) = f.read(&mut buf).await {
                if n == 0 || tx.send(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
                    break;
                }
            }
        }
        let _ = tokio::fs::remove_file(&file).await;
    });
    streaming(content_type, body)
}

async fn write_body(mut body: Incoming, to: &Path) -> Result<(), Response<Body>> {
    let mut file = tokio::fs::File::create(to).await.map_err(io_error)?;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| bad_request(format!("Quayside couldn't read the request: {e}")))?;
        if let Ok(data) = frame.into_data() {
            file.write_all(&data).await.map_err(io_error)?;
        }
    }
    file.flush().await.map_err(io_error)
}

// ───────────── Base64, for Docker's headers ─────────────

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(super) fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let n = group.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= group.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Standard or URL-safe base64, padded or not.
pub(super) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = buf << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ───────────── Logs, attach and wait ─────────────

struct LogOptions {
    follow: bool,
    tail: Option<u64>,
    timestamps: bool,
    stream: u8,
    raw: bool,
}

/// Sends `container logs` line by line. Apple's `--follow` keeps going after the container stops;
/// Docker's ends, so following stops a second after the container does.
async fn send_logs(exe: &Path, cli: &dyn Cli, id: &str, options: &LogOptions, output: &mpsc::Sender<Bytes>) {
    let mut args = strings(&["logs"]);
    if options.follow {
        args.push("--follow".into());
    }
    if let Some(n) = options.tail {
        args.extend(["-n".into(), n.to_string()]);
    }
    args.push(id.into());
    let Ok(mut child) = cli::command(exe, &args).spawn() else { return };
    cli::contain(&child);
    let Some(stdout) = child.stdout.take() else { return };
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut stopped: Option<Instant> = None;
    loop {
        tokio::select! {
            read = reader.read_until(b'\n', &mut line) => match read {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if options.timestamps {
                        let stamp = OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default();
                        line.splice(0..0, format!("{stamp} ").into_bytes());
                    }
                    let sent = output.send(chunk(options.stream, &line, options.raw)).await;
                    // Cleared only once whole: a line read in part before the tick stays put.
                    line.clear();
                    if sent.is_err() {
                        break;
                    }
                }
            },
            _ = tick.tick(), if options.follow => {
                let running = container(cli, id).await.is_ok_and(|c| convert::state(&c) == "running");
                match (running, stopped) {
                    (true, _) => stopped = None,
                    (false, None) => stopped = Some(Instant::now()),
                    (false, Some(at)) if at.elapsed() >= Duration::from_secs(1) => break,
                    _ => {}
                }
            }
            // A quiet container sends nothing that would fail, so notice the client leaving.
            () = output.closed() => break,
        }
    }
    if !line.is_empty() {
        let _ = output.send(chunk(options.stream, &line, options.raw)).await;
    }
    let _ = child.kill().await;
}

pub(super) async fn logs(target: &Arc<Target>, reference: &str, q: &Query) -> Reply {
    let c = container(&*target.cli, reference).await?;
    let (stdout, stderr) = (proxy::flag(q, "stdout"), proxy::flag(q, "stderr"));
    if !stdout && !stderr {
        return Err(bad_request("You must choose at least one stream"));
    }
    let exe = program(target)?;
    let options = LogOptions {
        follow: proxy::flag(q, "follow"),
        tail: q.get("tail").and_then(|t| t.parse().ok()),
        timestamps: proxy::flag(q, "timestamps"),
        // Apple keeps one log for both streams.
        stream: if stdout { 1 } else { 2 },
        raw: convert::tty(&c),
    };
    let id = id_of(&c).to_string();
    let cli = target.cli.clone();
    let content_type = if options.raw { RAW } else { MULTIPLEXED };
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move { send_logs(&exe, &*cli, &id, &options, &tx).await }));
    Ok(streaming(content_type, body))
}

/// Output only: Apple can't join a running process's input, so what the client sends is read and
/// dropped. Attached before the start (`docker run`, `compose up`), it waits for the start.
pub(super) async fn attach(target: &Arc<Target>, reference: &str, q: &Query, mut req: Request<Incoming>) -> Reply {
    let c = container(&*target.cli, reference).await?;
    let exe = program(target)?;
    let id = id_of(&c).to_string();
    let raw = convert::tty(&c);
    let follow = proxy::flag(q, "stream");
    let past = proxy::flag(q, "logs");
    let was_running = convert::state(&c) == "running";
    let started = convert::started(&c).map(str::to_string);
    let (tx, rx) = mpsc::channel(64);
    let (in_tx, mut in_rx) = mpsc::channel::<Bytes>(16);
    tokio::spawn(async move { while in_rx.recv().await.is_some() {} });
    let cli = target.cli.clone();
    tokio::spawn(crate::telemetry::propagate(async move {
        if follow && !was_running {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if tx.is_closed() {
                    return;
                }
                match container(&*cli, &id).await {
                    Ok(c) if convert::state(&c) == "running" || convert::started(&c) != started.as_deref() => break,
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        }
        let tail = if past || !was_running { None } else { Some(0) };
        send_logs(&exe, &*cli, &id, &LogOptions { follow, tail, timestamps: false, stream: 1, raw }, &tx).await;
    }));
    let content_type = if raw { RAW } else { MULTIPLEXED };
    Ok(if proxy::wants_upgrade(req.headers()) { hijack(hyper::upgrade::on(&mut req), content_type, rx, Some(in_tx)) } else { streaming(content_type, body_of(rx)) })
}

/// Apple doesn't keep exit codes, so a wait always reports 0.
pub(super) async fn wait(target: &Arc<Target>, reference: &str, q: &Query) -> Reply {
    let cli = target.cli.clone();
    let c = container(&*cli, reference).await?;
    let id = id_of(&c).to_string();
    let condition = q.get("condition").cloned().unwrap_or_else(|| "not-running".into());
    let started = convert::started(&c).map(str::to_string);
    let mut seen_running = convert::state(&c) == "running";
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move {
        loop {
            // Only a container that's gone ends the wait; a CLI hiccup is tried again.
            let now = match container(&*cli, &id).await {
                Ok(c) => Some(c),
                Err(e) if e.status() == StatusCode::NOT_FOUND => None,
                Err(_) => {
                    if tx.is_closed() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
            };
            let done = match (condition.as_str(), &now) {
                (_, None) => true,
                ("removed", Some(_)) => false,
                ("next-exit", Some(c)) => {
                    let running = convert::state(c) == "running";
                    seen_running |= running;
                    !running && (seen_running || convert::started(c) != started.as_deref())
                }
                (_, Some(c)) => convert::state(c) != "running",
            };
            if done {
                break;
            }
            if tx.is_closed() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let _ = tx.send(json_line(&json!({"StatusCode": 0, "Error": null}))).await;
    }));
    Ok(streaming("application/json", body))
}

// ───────────── Exec ─────────────

pub(super) struct Exec {
    container: String,
    config: Value,
    started: AtomicBool,
    running: AtomicBool,
    exit: Mutex<Option<i64>>,
    pty: Mutex<Option<Box<dyn MasterPty + Send>>>,
}

fn strings_of(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

pub(super) fn exec_args(container: &str, config: &Value, tty: bool, detach: bool) -> Vec<String> {
    let mut args = strings(&["exec"]);
    if detach {
        args.push("--detach".into());
    } else if config["AttachStdin"].as_bool() == Some(true) {
        args.push("--interactive".into());
    }
    if tty {
        args.push("--tty".into());
    }
    for env in strings_of(&config["Env"]).into_iter().filter(|e| !e.starts_with('-')) {
        args.extend(["--env".into(), env]);
    }
    if let Some(user) = config["User"].as_str().filter(|u| !u.is_empty() && !u.starts_with('-')) {
        args.extend(["--user".into(), user.into()]);
    }
    if let Some(dir) = config["WorkingDir"].as_str().filter(|d| !d.is_empty() && !d.starts_with('-')) {
        args.extend(["--workdir".into(), dir.into()]);
    }
    args.push(container.into());
    args.extend(strings_of(&config["Cmd"]));
    args
}

pub(super) async fn exec_create(cli: &dyn Cli, reference: &str, req: Request<Incoming>) -> Reply {
    let config = proxy::read_json(req.into_body()).await?;
    let c = container(cli, reference).await?;
    if convert::state(&c) != "running" {
        return Err(proxy::error(StatusCode::CONFLICT, format!("Container {reference} is not running")));
    }
    if strings_of(&config["Cmd"]).is_empty() {
        return Err(bad_request("No exec command specified"));
    }
    let id = random_id();
    let exec = Exec {
        container: id_of(&c).to_string(),
        config,
        started: AtomicBool::new(false),
        running: AtomicBool::new(false),
        exit: Mutex::new(None),
        pty: Mutex::new(None),
    };
    let mut execs = shared().execs.lock_safe();
    if execs.len() > 256 {
        execs.retain(|_, e| e.running.load(Ordering::SeqCst) || !e.started.load(Ordering::SeqCst));
    }
    execs.insert(id.clone(), Arc::new(exec));
    Ok(proxy::json(StatusCode::CREATED, &json!({"Id": id})))
}

fn find_exec(id: &str) -> Result<Arc<Exec>, Response<Body>> {
    shared().execs.lock_safe().get(id).cloned().ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("No such exec instance: {id}")))
}

pub(super) async fn exec_start(target: &Arc<Target>, id: &str, mut req: Request<Incoming>) -> Reply {
    let exec = find_exec(id)?;
    let upgrade = proxy::wants_upgrade(req.headers()).then(|| hyper::upgrade::on(&mut req));
    let body = proxy::read_json(req.into_body()).await?;
    if exec.started.swap(true, Ordering::SeqCst) {
        return Err(proxy::error(StatusCode::CONFLICT, format!("Exec {id} has already run")));
    }
    let tty = body["Tty"].as_bool().unwrap_or(false) || exec.config["Tty"].as_bool().unwrap_or(false);
    if body["Detach"].as_bool() == Some(true) {
        target.cli.run(exec_args(&exec.container, &exec.config, tty, true)).await.map_err(cli_error)?;
        *exec.exit.lock_safe() = Some(0);
        return Ok(proxy::status(StatusCode::OK));
    }
    let exe = program(target)?;
    let size = match body.pointer("/ConsoleSize").and_then(Value::as_array).map(Vec::as_slice) {
        Some([rows, cols]) => (rows.as_u64().unwrap_or(24) as u16, cols.as_u64().unwrap_or(80) as u16),
        _ => (24, 80),
    };
    let (out_tx, out_rx) = mpsc::channel(64);
    let stdin = exec.config["AttachStdin"].as_bool() == Some(true) && upgrade.is_some();
    let (in_tx, in_rx) = if stdin {
        let (tx, rx) = mpsc::channel(64);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let args = exec_args(&exec.container, &exec.config, tty, false);
    exec.running.store(true, Ordering::SeqCst);
    let session = exec.clone();
    tokio::spawn(crate::telemetry::propagate(async move {
        let code = if tty { run_pty(&exe, &args, &out_tx, in_rx, &session, size).await } else { run_piped(&exe, &args, &out_tx, in_rx, false).await };
        // Recorded before the output ends, so a client that inspects right after sees it.
        *session.exit.lock_safe() = Some(code.unwrap_or(126));
        session.running.store(false, Ordering::SeqCst);
        drop(out_tx);
    }));
    let content_type = if tty { RAW } else { MULTIPLEXED };
    Ok(match upgrade {
        Some(upgrade) => hijack(upgrade, content_type, out_rx, in_tx),
        None => streaming(content_type, body_of(out_rx)),
    })
}

/// Runs `container exec --tty` in a pseudo-terminal, so it gets a terminal of the size asked for.
async fn run_pty(exe: &Path, args: &[String], output: &mpsc::Sender<Bytes>, input: Option<mpsc::Receiver<Bytes>>, exec: &Exec, (rows, cols): (u16, u16)) -> Option<i64> {
    let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).ok()?;
    let mut command = CommandBuilder::new(exe);
    command.args(args);
    let mut child = pair.slave.spawn_command(command).ok()?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().ok()?;
    let writer = pair.master.take_writer().ok()?;
    *exec.pty.lock_safe() = Some(pair.master);
    let (tx, mut rx) = mpsc::channel::<Bytes>(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 << 10];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.blocking_send(Bytes::copy_from_slice(&buf[..n])).is_err() {
                break;
            }
        }
    });
    // Held until the process ends when nothing writes to it: closing it ends the terminal's input.
    let mut idle_writer = None;
    match input {
        Some(mut input) => {
            let mut writer = writer;
            std::thread::spawn(move || {
                while let Some(chunk) = input.blocking_recv() {
                    if writer.write_all(&chunk).and_then(|()| writer.flush()).is_err() {
                        break;
                    }
                }
            });
        }
        None => idle_writer = Some(writer),
    }
    let mut killer = child.clone_killer();
    let mut wait = tokio::task::spawn_blocking(move || child.wait());
    let mut code = None;
    let mut exited = false;
    loop {
        tokio::select! {
            status = &mut wait, if !exited => {
                exited = true;
                code = status.ok().and_then(Result::ok).map(|s| i64::from(s.exit_code()));
                // The terminal closes, so the reader drains what's left and ends.
                exec.pty.lock_safe().take();
            }
            chunk = rx.recv() => match chunk {
                Some(chunk) => {
                    if output.send(chunk).await.is_err() {
                        let _ = killer.kill();
                    }
                }
                None => break,
            },
        }
    }
    drop(idle_writer);
    if !exited {
        code = wait.await.ok().and_then(Result::ok).map(|s| i64::from(s.exit_code()));
    }
    code
}

pub(super) fn exec_resize(id: &str, q: &Query) -> Reply {
    let exec = find_exec(id)?;
    let dimension = |key: &str| q.get(key).and_then(|v| v.parse::<u16>().ok()).filter(|v| *v > 0);
    if let (Some(rows), Some(cols)) = (dimension("h"), dimension("w"))
        && let Some(pty) = exec.pty.lock_safe().as_ref()
    {
        let _ = pty.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
    Ok(proxy::status(StatusCode::OK))
}

pub(super) fn exec_inspect(id: &str) -> Reply {
    let exec = find_exec(id)?;
    let cmd = strings_of(&exec.config["Cmd"]);
    let flag = |key: &str| exec.config[key].as_bool().unwrap_or(false);
    Ok(proxy::json(
        StatusCode::OK,
        &json!({
            "ID": id,
            "Running": exec.running.load(Ordering::SeqCst),
            "ExitCode": *exec.exit.lock_safe(),
            "ProcessConfig": {
                "tty": flag("Tty"),
                "entrypoint": cmd.first().cloned().unwrap_or_default(),
                "arguments": cmd.iter().skip(1).collect::<Vec<_>>(),
                "privileged": false,
                "user": exec.config["User"].as_str().unwrap_or_default(),
            },
            "OpenStdin": flag("AttachStdin"),
            "OpenStderr": flag("AttachStderr"),
            "OpenStdout": flag("AttachStdout"),
            "CanRemove": false,
            "ContainerID": exec.container,
            "DetachKeys": "",
            "Pid": 0,
        }),
    ))
}

// ───────────── Stats and events ─────────────

/// One reading as Docker's stats, with the CPU use since the previous one.
async fn sample(cli: &dyn Cli, id: &str, cpus: u64) -> Value {
    let report = cli
        .run(strings(&["stats", "--no-stream", "--format", "json", id]))
        .await
        .ok()
        .and_then(|out| items(&out).ok()?.into_iter().next())
        .unwrap_or_else(|| json!({}));
    let at = now_ns();
    let previous = shared().samples.lock_safe().get(id).copied();
    let value = convert::stats(&report, cpus, at, previous, id);
    if let Some(usage) = report.get("cpuUsageUsec").and_then(Value::as_u64) {
        shared().samples.lock_safe().insert(id.into(), (usage, at));
    }
    value
}

pub(super) async fn stats(target: &Arc<Target>, reference: &str, q: &Query) -> Reply {
    let cli = target.cli.clone();
    let c = container(&*cli, reference).await?;
    let id = id_of(&c).to_string();
    let cpus = c.pointer("/configuration/resources/cpus").and_then(Value::as_u64).unwrap_or(1);
    let stream = !q.get("stream").is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false"));
    if !stream {
        // Docker reads twice a second apart, so the first reading has a CPU percentage too.
        let recent = shared().samples.lock_safe().get(&id).is_some_and(|(_, at)| now_ns() - at < 5_000_000_000);
        if !recent && convert::state(&c) == "running" && !proxy::flag(q, "one-shot") {
            sample(&*cli, &id, cpus).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        return Ok(proxy::json(StatusCode::OK, &sample(&*cli, &id, cpus).await));
    }
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move {
        loop {
            let value = sample(&*cli, &id, cpus).await;
            if tx.send(json_line(&value)).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            // Docker ends the stream once the container is gone.
            if container(&*cli, &id).await.is_err_and(|e| e.status() == StatusCode::NOT_FOUND) {
                forget(&id);
                break;
            }
        }
    }));
    Ok(streaming("application/json", body))
}

fn event_json(kind: &str, action: &str, id: &str, attributes: Map<String, Value>, from: &str) -> Value {
    let ns = now_ns();
    json!({
        "status": action,
        "id": id,
        "from": from,
        "Type": kind,
        "Action": action,
        "Actor": {"ID": id, "Attributes": attributes},
        "scope": "local",
        "time": ns / 1_000_000_000,
        "timeNano": ns,
    })
}

/// Announces a change Quayside made that listing containers wouldn't show.
pub(super) fn emit(kind: &str, action: &str, id: &str, attributes: &[(&str, &str)]) {
    let s = shared();
    if s.events.receiver_count() == 0 {
        return;
    }
    let attributes = attributes.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let _ = s.events.send(event_json(kind, action, id, attributes, ""));
}

fn container_event(action: &str, c: &Value) -> Value {
    let mut attributes = convert::visible_labels(c);
    let id = id_of(c);
    let image = convert::short_reference(c.pointer("/configuration/image/reference").and_then(Value::as_str).unwrap_or_default());
    attributes.insert("name".into(), json!(id));
    attributes.insert("image".into(), json!(image));
    if action == "die" {
        attributes.insert("exitCode".into(), json!("0"));
    }
    event_json("container", action, id, attributes, &image)
}

/// Docker's events for what changed between two listings of Apple's containers.
pub(super) fn container_events(before: &HashMap<String, Value>, now: &HashMap<String, Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, c) in now {
        let running = convert::state(c) == "running";
        match before.get(id) {
            None => {
                out.push(container_event("create", c));
                if running {
                    out.push(container_event("start", c));
                }
            }
            Some(old) => {
                let was = convert::state(old) == "running";
                if running && (!was || convert::started(old) != convert::started(c)) {
                    out.push(container_event("start", c));
                }
                if was && !running {
                    out.push(container_event("die", c));
                    out.push(container_event("stop", c));
                }
            }
        }
    }
    for (id, c) in before {
        if !now.contains_key(id) {
            if convert::state(c) == "running" {
                out.push(container_event("die", c));
            }
            out.push(container_event("destroy", c));
        }
    }
    out
}

/// Lists Apple's containers every second while anyone listens for events.
fn poll_events(cli: Arc<dyn Cli>) {
    let s = shared();
    if s.polling.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(crate::telemetry::propagate(async move {
        let mut last: Option<HashMap<String, Value>> = None;
        while s.events.receiver_count() > 0 {
            // Output it can't read is skipped, not taken as every container gone.
            if let Ok(Ok(list)) = cli.run(strings(&["list", "--all", "--format", "json"])).await.map(|out| items(&out)) {
                let now: HashMap<String, Value> = list.into_iter().map(|c| (id_of(&c).to_string(), c)).collect();
                if let Some(before) = &last {
                    for event in container_events(before, &now) {
                        let _ = s.events.send(event);
                    }
                }
                last = Some(now);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        s.polling.store(false, Ordering::SeqCst);
        if s.events.receiver_count() > 0 {
            poll_events(cli);
        }
    }));
}

pub(super) fn event_matches(event: &Value, filters: &HashMap<String, Vec<String>>) -> bool {
    let attributes = &event["Actor"]["Attributes"];
    let id = event["Actor"]["ID"].as_str().unwrap_or_default();
    filters.iter().all(|(key, values)| {
        values.is_empty()
            || match key.as_str() {
                "type" => values.iter().any(|v| event["Type"] == *v),
                "event" | "action" => values.iter().any(|v| event["Action"] == *v),
                "container" => event["Type"] == "container" && values.iter().any(|v| id.starts_with(v.as_str()) || attributes["name"] == *v),
                "image" => values.iter().any(|v| attributes["image"] == *v || event["from"] == *v),
                "network" => event["Type"] == "network" && values.iter().any(|v| id == v),
                "volume" => event["Type"] == "volume" && values.iter().any(|v| id == v),
                "label" => super::labels_match(attributes, values),
                _ => true,
            }
    })
}

pub(super) fn events(target: &Arc<Target>, q: &Query) -> Reply {
    let filters = super::filters(q);
    let until = q.get("until").and_then(|u| u.split('.').next()?.parse::<i64>().ok());
    let (tx, body) = channel();
    let now = now_ns() / 1_000_000_000;
    // Apple keeps no history of events, so a window that has ended is empty.
    if until.is_some_and(|u| u <= now) {
        return Ok(streaming("application/json", body));
    }
    let mut rx = shared().events.subscribe();
    poll_events(target.cli.clone());
    tokio::spawn(crate::telemetry::propagate(async move {
        let deadline = until.map(|u| Duration::from_secs((u - now).max(0) as u64));
        let end = async move {
            match deadline {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(end);
        loop {
            tokio::select! {
                () = &mut end => break,
                () = tx.closed() => break,
                event = rx.recv() => match event {
                    Ok(event) => {
                        if event_matches(&event, &filters) && tx.send(json_line(&event)).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
            }
        }
    }));
    Ok(streaming("application/json", body))
}

// ───────────── Images ─────────────

/// `X-Registry-Auth`: base64url JSON with `username`, `password` and `serveraddress`.
pub(super) fn registry_auth(headers: &HeaderMap) -> Option<(String, String, String)> {
    let raw = headers.get("X-Registry-Auth")?.to_str().ok()?;
    let v: Value = serde_json::from_slice(&base64_decode(raw)?).ok()?;
    let user = v["username"].as_str().filter(|u| !u.is_empty())?;
    let password = v["password"].as_str().filter(|p| !p.is_empty())?;
    Some((user.into(), password.into(), v["serveraddress"].as_str().unwrap_or_default().into()))
}

async fn log_in_for(target: &Target, reference: &str, headers: &HeaderMap) -> Result<(), Response<Body>> {
    let Some((user, password, server)) = registry_auth(headers) else { return Ok(()) };
    let server = if server.is_empty() { reference.split('/').next().unwrap_or_default().to_string() } else { server };
    super::login(&*target.cli, &server, &user, &password).await.map_err(|e| proxy::error(StatusCode::UNAUTHORIZED, e.to_string()))
}

pub(super) async fn pull(target: &Arc<Target>, q: &Query, headers: &HeaderMap) -> Reply {
    if q.get("fromSrc").is_some_and(|s| !s.is_empty()) {
        return Err(unsupported("Apple containers can't import a file system as an image."));
    }
    let from = q.get("fromImage").filter(|f| !f.is_empty()).ok_or_else(|| bad_request("The pull has no image."))?;
    let reference = match q.get("tag").filter(|t| !t.is_empty()) {
        Some(tag) if tag.starts_with("sha256:") => format!("{from}@{tag}"),
        Some(tag) => format!("{from}:{tag}"),
        None => from.clone(),
    };
    let reference = convert::full_reference(&reference);
    if reference.starts_with('-') {
        return Err(bad_request(format!("“{reference}” isn't an image.")));
    }
    let platform = q.get("platform").filter(|p| !p.is_empty() && !p.starts_with('-')).cloned().unwrap_or_else(platform);
    log_in_for(target, &reference, headers).await?;
    let exe = program(target)?;
    let args = vec!["image".into(), "pull".into(), "--progress".into(), "plain".into(), "--platform".into(), platform, reference.clone()];
    let short = convert::short_reference(&reference);
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move {
        let last = match progress(&exe, &args, &tx, |line| json!({"status": line})).await {
            Ok(()) => {
                emit("image", "pull", &short, &[("name", &short)]);
                json!({"status": format!("Status: Image is up to date for {short}")})
            }
            Err(message) => json!({"errorDetail": {"message": message}, "error": message}),
        };
        let _ = tx.send(json_line(&last)).await;
    }));
    Ok(streaming("application/json", body))
}

pub(super) async fn push(target: &Arc<Target>, name: &str, q: &Query, headers: &HeaderMap) -> Reply {
    let reference = match q.get("tag").filter(|t| !t.is_empty()) {
        Some(tag) => format!("{name}:{tag}"),
        None => name.to_string(),
    };
    let all = images(&*target.cli).await?;
    let found = find_image(&all, &reference).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("An image does not exist locally with the tag: {reference}")))?;
    let apple_reference = convert::image_reference(found).to_string();
    log_in_for(target, &apple_reference, headers).await?;
    let exe = program(target)?;
    let args = vec!["image".into(), "push".into(), "--progress".into(), "plain".into(), "--platform".into(), platform(), apple_reference];
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move {
        let last = match progress(&exe, &args, &tx, |line| json!({"status": line})).await {
            Ok(()) => json!({"status": format!("{reference}: pushed")}),
            Err(message) => json!({"errorDetail": {"message": message}, "error": message}),
        };
        let _ = tx.send(json_line(&last)).await;
    }));
    Ok(streaming("application/json", body))
}

/// Apple saves OCI archives, which `docker load` and Docker's other tools read too.
pub(super) async fn save(target: &Arc<Target>, names: Vec<String>) -> Reply {
    if names.is_empty() {
        return Err(bad_request("Name at least one image to save."));
    }
    let all = images(&*target.cli).await?;
    let mut references = Vec::new();
    for name in &names {
        let found = find_image(&all, name).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("No such image: {name}")))?;
        references.push(convert::image_reference(found).to_string());
    }
    let exe = program(target)?;
    let file = Temp::new(temp_path("save").with_extension("tar"));
    let mut args = vec!["image".into(), "save".into(), "--platform".into(), platform(), "--output".into(), file.path().display().to_string()];
    args.extend(references);
    cli::run(&exe, &args, LONG).await.map_err(cli_error)?;
    Ok(send_file(file.keep(), "application/x-tar"))
}

pub(super) async fn load(target: &Arc<Target>, req: Request<Incoming>) -> Reply {
    let exe = program(target)?;
    let file = Temp::new(temp_path("load").with_extension("tar"));
    write_body(req.into_body(), file.path()).await?;
    let out = cli::run(&exe, &["image".into(), "load".into(), "--input".into(), file.path().display().to_string()], LONG).await.map_err(cli_error)?;
    drop(file);
    let lines: Vec<u8> = out.lines().filter(|l| !l.trim().is_empty()).flat_map(|l| json_line(&json!({"stream": format!("{}\n", l.trim())}))).collect();
    let mut response = Response::new(proxy::full(lines));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(response)
}

/// Unpacks a build context. The tar crate keeps every entry inside `dir`.
fn unpack(tar: &Path, dir: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::open(tar)?;
    let mut magic = [0u8; 2];
    let gzipped = file.read(&mut magic)? == 2 && magic == [0x1f, 0x8b];
    let file = std::fs::File::open(tar)?;
    if gzipped { tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(dir) } else { tar::Archive::new(file).unpack(dir) }
}

/// A Dockerfile path inside the context.
fn relative(path: &str) -> Option<&str> {
    let path = path.trim_start_matches("./");
    let inside = !path.is_empty() && !path.starts_with('/') && !path.contains('\\') && path.split('/').all(|part| part != "..");
    inside.then_some(path)
}

pub(super) fn build_args(q: &Query, tags: &[String], dockerfile: &Path, context: &Path) -> Result<Vec<String>, String> {
    let mut args = strings(&["build", "--progress", "plain", "--file"]);
    args.push(dockerfile.display().to_string());
    for tag in tags {
        if tag.is_empty() || tag.starts_with('-') {
            return Err(format!("“{tag}” isn't an image name."));
        }
        args.extend(["--tag".into(), tag.clone()]);
    }
    let pairs = |key: &str| -> Vec<String> {
        let Some(Ok(Value::Object(map))) = q.get(key).map(|raw| serde_json::from_str::<Value>(raw)) else { return Vec::new() };
        map.into_iter().filter_map(|(k, v)| v.as_str().map(|v| format!("{k}={v}"))).filter(|p| !p.starts_with('-')).collect()
    };
    for pair in pairs("buildargs") {
        args.extend(["--build-arg".into(), pair]);
    }
    for pair in pairs("labels") {
        args.extend(["--label".into(), pair]);
    }
    if let Some(stage) = q.get("target").filter(|t| !t.is_empty() && !t.starts_with('-')) {
        args.extend(["--target".into(), stage.clone()]);
    }
    let platform = q.get("platform").filter(|p| !p.is_empty() && !p.starts_with('-')).cloned().unwrap_or_else(platform);
    args.extend(["--platform".into(), platform]);
    if proxy::flag(q, "nocache") {
        args.push("--no-cache".into());
    }
    if proxy::flag(q, "pull") {
        args.push("--pull".into());
    }
    args.push(context.display().to_string());
    Ok(args)
}

pub(super) async fn build(target: &Arc<Target>, req: Request<Incoming>) -> Reply {
    let raw_query = req.uri().query().map(str::to_string);
    let q = proxy::query(raw_query.as_deref());
    if q.get("remote").is_some_and(|r| !r.is_empty()) {
        return Err(unsupported("Apple containers build from a context sent with the request; remote contexts aren't supported."));
    }
    if q.get("version").is_some_and(|v| v == "2") {
        return Err(unsupported("Apple containers build with Apple's builder, not BuildKit. Set DOCKER_BUILDKIT=0, or build in Quayside."));
    }
    let dockerfile = q.get("dockerfile").filter(|d| !d.is_empty()).map_or("Dockerfile", String::as_str);
    let dockerfile = relative(dockerfile).ok_or_else(|| bad_request(format!("“{dockerfile}” isn't a path inside the build context.")))?.to_string();
    let tags = proxy::query_all(raw_query.as_deref(), "t");
    let exe = program(target)?;
    let dir = Temp::new(temp_path("build"));
    let tar = Temp::new(dir.path().with_extension("tar"));
    std::fs::create_dir_all(dir.path()).map_err(io_error)?;
    write_body(req.into_body(), tar.path()).await?;
    let (from, to) = (tar.path().to_path_buf(), dir.path().to_path_buf());
    let unpacked = tokio::task::spawn_blocking(move || unpack(&from, &to)).await;
    drop(tar);
    if !matches!(unpacked, Ok(Ok(()))) {
        return Err(bad_request("Quayside couldn't unpack the build context."));
    }
    // The name is checked as text; a Dockerfile that's a link out of the context (to a file in
    // your home folder) would have Apple's builder read it.
    let inside = dir.path().canonicalize().ok().zip(dir.path().join(&dockerfile).canonicalize().ok()).is_some_and(|(root, file)| file.starts_with(root));
    if !inside {
        return Err(bad_request(format!("“{dockerfile}” isn't a file inside the build context.")));
    }
    let args = build_args(&q, &tags, &dir.path().join(&dockerfile), dir.path()).map_err(bad_request)?;
    let cli = target.cli.clone();
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move {
        match progress(&exe, &args, &tx, |line| json!({"stream": format!("{line}\n")})).await {
            Ok(()) => {
                let found = match (tags.first(), images(&*cli).await) {
                    (Some(tag), Ok(all)) => find_image(&all, tag).map(convert::image_id),
                    _ => None,
                };
                if let Some(id) = found {
                    let short = id.trim_start_matches("sha256:").chars().take(12).collect::<String>();
                    let _ = tx.send(json_line(&json!({"aux": {"ID": id}}))).await;
                    let _ = tx.send(json_line(&json!({"stream": format!("Successfully built {short}\n")}))).await;
                    for tag in &tags {
                        let _ = tx.send(json_line(&json!({"stream": format!("Successfully tagged {tag}\n")}))).await;
                    }
                }
            }
            Err(message) => {
                let _ = tx.send(json_line(&json!({"errorDetail": {"message": message}, "error": message}))).await;
            }
        }
        // Dropping the guard deletes the context, here or if the task is cancelled.
        drop(dir);
    }));
    Ok(streaming("application/json", body))
}

// ───────────── Archives ─────────────

enum Source {
    Body(Incoming),
    File(PathBuf),
}

/// Unpacks a tar into `path` in a running container, with the container's own `tar`.
async fn extract(exe: &Path, id: &str, path: &str, source: Source) -> Result<(), String> {
    let args = strings(&["exec", "--interactive", id, "tar", "-x", "-f", "-", "-C", path]);
    let mut command = cli::command(exe, &args);
    command.stdin(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    cli::contain(&child);
    let mut stdin = child.stdin.take().ok_or("The container's tar couldn't be given the files.")?;
    let feed = async move {
        match source {
            Source::Body(mut body) => {
                while let Some(Ok(frame)) = body.frame().await {
                    if let Ok(data) = frame.into_data()
                        && stdin.write_all(&data).await.is_err()
                    {
                        break;
                    }
                }
            }
            Source::File(file) => {
                if let Ok(mut f) = tokio::fs::File::open(&file).await {
                    let _ = tokio::io::copy(&mut f, &mut stdin).await;
                }
            }
        }
        drop(stdin);
    };
    let ((), output) = tokio::join!(feed, child.wait_with_output());
    let output = output.map_err(|e| e.to_string())?;
    if output.status.success() { Ok(()) } else { Err(cli::command_error(&String::from_utf8_lossy(&output.stderr), &String::from_utf8_lossy(&output.stdout)).to_string()) }
}

fn archive_error(message: String) -> Response<Body> {
    let lower = message.to_ascii_lowercase();
    let status = if lower.contains("no such file") || lower.contains("change directory") || lower.contains("can't cd") { StatusCode::NOT_FOUND } else { StatusCode::INTERNAL_SERVER_ERROR };
    proxy::error(status, message)
}

pub(super) async fn put_archive(target: &Arc<Target>, reference: &str, q: &Query, req: Request<Incoming>) -> Reply {
    let path = q.get("path").filter(|p| !p.is_empty() && !p.starts_with('-')).cloned().ok_or_else(|| bad_request("The copy has no path."))?;
    let c = container(&*target.cli, reference).await?;
    let id = id_of(&c).to_string();
    let exe = program(target)?;
    if convert::state(&c) == "running" {
        extract(&exe, &id, &path, Source::Body(req.into_body())).await.map_err(archive_error)?;
    } else {
        let file = Temp::new(temp_path("copy").with_extension("tar"));
        write_body(req.into_body(), file.path()).await?;
        shared().pending.lock_safe().entry(id).or_default().push((path, file.keep()));
    }
    Ok(proxy::status(StatusCode::OK))
}

/// Copies in what was sent before the container started.
pub(super) async fn apply_pending(target: &Arc<Target>, id: &str) {
    let pending = shared().pending.lock_safe().remove(id).unwrap_or_default();
    let exe = program(target).ok();
    for (path, file) in pending {
        if let Some(exe) = &exe
            && let Err(e) = extract(exe, id, &path, Source::File(file.clone())).await
        {
            crate::telemetry::warn("Docker API · copy", format!("{id}:{path}"), &e);
        }
        let _ = tokio::fs::remove_file(&file).await;
    }
}

/// A Unix mode as Go's `os.FileMode`, which Docker's path stat carries.
pub(super) fn go_mode(raw: u32) -> u32 {
    let mut mode = raw & 0o777;
    mode |= match raw & 0o170000 {
        0o040000 => 1 << 31,
        0o120000 => 1 << 27,
        0o010000 => 1 << 25,
        0o140000 => 1 << 24,
        0o020000 => 1 << 26 | 1 << 21,
        0o060000 => 1 << 26,
        _ => 0,
    };
    if raw & 0o4000 != 0 {
        mode |= 1 << 23;
    }
    if raw & 0o2000 != 0 {
        mode |= 1 << 22;
    }
    if raw & 0o1000 != 0 {
        mode |= 1 << 20;
    }
    mode
}

/// Docker's path stat from `stat -c '%s|%f|%Y|%N'`.
pub(super) fn path_stat(path: &str, stat: &str) -> Value {
    let mut parts = stat.trim().splitn(4, '|');
    let size = parts.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let raw = parts.next().and_then(|m| u32::from_str_radix(m, 16).ok()).unwrap_or(0);
    let mtime = parts.next().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    let link = parts.next().and_then(|n| n.split_once(" -> ")).map(|(_, target)| target.trim_matches(['\'', '"', '`', '‘', '’']).to_string()).unwrap_or_default();
    let name = path.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("/");
    let mtime = OffsetDateTime::from_unix_timestamp(mtime).ok().and_then(|t| t.format(&Rfc3339).ok()).unwrap_or_default();
    json!({"name": name, "size": size, "mode": go_mode(raw), "mtime": mtime, "linkTarget": link})
}

pub(super) async fn get_archive(target: &Arc<Target>, reference: &str, q: &Query, head: bool) -> Reply {
    let path = q.get("path").filter(|p| !p.is_empty() && !p.starts_with('-')).cloned().ok_or_else(|| bad_request("The copy has no path."))?;
    let c = container(&*target.cli, reference).await?;
    if convert::state(&c) != "running" {
        return Err(proxy::error(StatusCode::CONFLICT, "Apple containers copy files out of running containers only. Start the container first."));
    }
    let id = id_of(&c).to_string();
    let stat = target
        .cli
        .run(strings(&["exec", &id, "stat", "-c", "%s|%f|%Y|%N", &path]))
        .await
        .map_err(|_| proxy::error(StatusCode::NOT_FOUND, format!("Could not find the file {path} in container {reference}")))?;
    let header_value = base64_encode(path_stat(&path, &stat).to_string().as_bytes());
    let header_value = HeaderValue::from_str(&header_value).unwrap_or_else(|_| HeaderValue::from_static(""));
    if head {
        let mut response = proxy::status(StatusCode::OK);
        response.headers_mut().insert("X-Docker-Container-Path-Stat", header_value);
        return Ok(response);
    }
    let exe = program(target)?;
    let trimmed = path.trim_end_matches('/');
    let (parent, name) = match trimmed.rsplit_once('/') {
        _ if trimmed.is_empty() => ("/".to_string(), ".".to_string()),
        Some(("", name)) => ("/".to_string(), name.to_string()),
        Some((parent, name)) => (parent.to_string(), name.to_string()),
        None => (".".to_string(), trimmed.to_string()),
    };
    // `--` so a name starting with `-` isn't read as an option.
    let args = strings(&["exec", &id, "tar", "-c", "-f", "-", "-C", &parent, "--", &name]);
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move { send_stdout(&exe, &args, &tx).await }));
    let mut response = streaming("application/x-tar", body);
    response.headers_mut().insert("X-Docker-Container-Path-Stat", header_value);
    Ok(response)
}

pub(super) async fn export(target: &Arc<Target>, reference: &str) -> Reply {
    let c = container(&*target.cli, reference).await?;
    let exe = program(target)?;
    let args = strings(&["export", id_of(&c)]);
    let (tx, body) = channel();
    tokio::spawn(crate::telemetry::propagate(async move { send_stdout(&exe, &args, &tx).await }));
    Ok(streaming("application/x-tar", body))
}

// ───────────── The Docker API for Apple's containers ─────────────

pub(super) fn in_subnet(ip: IpAddr, cidr: &str) -> bool {
    let (IpAddr::V4(ip), Some((network, bits))) = (ip.to_canonical(), cidr.split_once('/')) else { return false };
    let (Ok(network), Ok(bits)) = (network.parse::<Ipv4Addr>(), bits.parse::<u32>()) else { return false };
    if bits > 32 {
        return false;
    }
    let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
    u32::from(ip) & mask == u32::from(network) & mask
}

/// Whether a connection comes from a running container that asked for the Docker socket. Other
/// containers on Apple's networks are turned away: the API can mount any folder on this Mac.
async fn from_containers(cli: &dyn Cli, ip: IpAddr) -> bool {
    let Ok(list) = super::networks(cli).await else { return false };
    if !list.iter().filter_map(|n| n.pointer("/status/ipv4Subnet").and_then(Value::as_str)).any(|subnet| in_subnet(ip, subnet)) {
        return false;
    }
    let ip = ip.to_canonical().to_string();
    super::containers(cli).await.is_ok_and(|all| all.iter().any(|c| convert::may_use_docker_api(c, &ip)))
}

/// The port of a Docker API for containers that asked for the Docker socket (Testcontainers'
/// Ryuk, extensions). Apple's VMs can't share a socket from this Mac, so Quayside listens on TCP
/// and answers only those containers, by their address.
pub(super) async fn bridge(target: &Arc<Target>) -> Result<u16, Response<Body>> {
    let mut port = shared().bridge.lock().await;
    if let Some(port) = *port {
        return Ok(port);
    }
    let failed = |e: std::io::Error| proxy::error(StatusCode::INTERNAL_SERVER_ERROR, format!("Quayside couldn't open a Docker API for Apple's containers: {e}"));
    let listener = tokio::net::TcpListener::bind((super::ANY_ADDRESS, 0)).await.map_err(failed)?;
    let opened = listener.local_addr().map_err(failed)?.port();
    let target = target.clone();
    tokio::spawn(async move {
        loop {
            let (stream, peer) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let target = target.clone();
            tokio::spawn(serve_container(stream, peer.ip(), target));
        }
    });
    *port = Some(opened);
    Ok(opened)
}

/// Boxed, because a request it serves can open this listener: unboxed, its future would contain
/// itself.
fn serve_container(stream: tokio::net::TcpStream, peer: IpAddr, target: Arc<Target>) -> Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        if !from_containers(&*target.cli, peer).await {
            crate::telemetry::warn("Docker API · containers", peer, "Turned away a connection that isn't from a container given the Docker socket.");
            return;
        }
        proxy::serve(stream, proxy::Conn::new(Ok(target))).await;
    })
}
