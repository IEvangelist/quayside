//! Reading a remote engine through its own API, over kept `dial-stdio` connections (`forward`),
//! rather than a command over SSH for each read: Windows' OpenSSH can't share a connection, so each
//! command signs in to the host again.
//!
//! - Podman in use reads its containers, their use, its images, volumes and networks through its
//!   endpoint's connections, in Podman's own API (`/libpod`). Its answers are what `podman …
//!   --format json` prints, once a container's creation time and status are written the way the
//!   command line writes them, so the same readers take either. Its other commands still run on the
//!   host over SSH.
//! - The Engines page's glances at a remote engine that isn't in use go over connections of their
//!   own, made with the first glance and let go a minute after the last: Podman's API as above, and
//!   Docker's for Docker Engine, whose CPU use is measured from one glance to the next. A Podman
//!   glance's connection gets a ping when it has sat 5 s, since Podman's service lets one go after
//!   10 s without a request.
//!
//! A host whose API doesn't answer (Podman's socket is off, which the connection test warns about)
//! is read over SSH as before, and not asked through its API again for five minutes.

use std::{
    collections::HashMap,
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use super::{
    RemoteEngine, RemoteKind,
    forward::{self, Upstream},
    ssh,
};
use crate::{
    engine::{
        Backend, QUERY_TIMEOUT,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, ContainerStats, DevLabels, EngineKind, PortBinding},
        parse::{health_from_status, parse_time},
    },
    locks::LockExt,
};

/// How long a host whose API didn't answer is read over SSH before its API is tried again.
const NO_API_FOR: Duration = Duration::from_secs(5 * 60);
/// How long a glance's connections stay after the last glance: the Engines page glances every 10 s.
const GLANCES_KEPT: Duration = Duration::from_secs(60);
/// How long a Podman glance's connection sits before a ping keeps it. Podman's service, started by
/// its socket as hosts usually run it, lets a connection go after 10 s without a request, which a
/// glance every 10 s would often just miss.
const PODMAN_PING_AFTER: Duration = Duration::from_secs(5);
/// Docker stats asked for at once in a glance, each over a connection of its own.
const STATS_AT_ONCE: usize = 4;

/// What a read asks for: a list command's output, in Podman's API when it can.
#[derive(Clone, Copy, Debug)]
pub enum Read<'a> {
    Containers,
    /// Every running container's use, or one container's.
    Stats(Option<&'a str>),
    Images,
    Volumes,
    Networks,
}

impl Read<'_> {
    /// The request in Podman's API, or None when it can't be asked there.
    fn podman_path(&self) -> Option<String> {
        Some(match self {
            Read::Containers => "/v4.0.0/libpod/containers/json?all=true".into(),
            Read::Stats(None) => "/v4.0.0/libpod/containers/stats?stream=false".into(),
            Read::Stats(Some(name)) => {
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
                    return None;
                }
                format!("/v4.0.0/libpod/containers/stats?stream=false&containers={name}")
            }
            Read::Images => "/v4.0.0/libpod/images/json".into(),
            Read::Volumes => "/v4.0.0/libpod/volumes/json".into(),
            Read::Networks => "/v4.0.0/libpod/networks/json".into(),
        })
    }
}

/// Why a read through the API didn't answer.
#[derive(Debug)]
pub enum ApiError {
    /// The API couldn't be reached: the read goes over SSH instead.
    Unreachable(String),
    /// The engine answered with an error, which is the read's answer.
    Engine(EngineError),
}

static NO_API: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn api_answers(id: &str) -> bool {
    NO_API.lock_safe().as_ref().and_then(|m| m.get(id)).is_none_or(|at| at.elapsed() >= NO_API_FOR)
}

fn api_unreachable(id: &str, why: &str) {
    NO_API.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), Instant::now());
    crate::telemetry::warn("Remote engine · API", id, &format!("Reading over SSH for 5 minutes: {why}"));
}

/// `body`, with engine `id`'s lists read by their commands over SSH while it runs, as they were
/// before Podman's were read through its API.
#[cfg(test)]
pub(crate) async fn by_commands<T>(id: &str, body: impl Future<Output = T>) -> T {
    NO_API.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), Instant::now());
    let out = body.await;
    NO_API.lock_safe().as_mut().map(|m| m.remove(id));
    out
}

impl Backend {
    /// A list command's output. For Podman on another computer it's read through its endpoint's
    /// kept connections, in Podman's own API, and written as the command prints it; for any other
    /// engine, and when that API doesn't answer, the command runs.
    ///
    /// The future comes boxed, and the API's part in a box of its own: these engine calls are
    /// awaited deep inside long futures, and a debug build gives each one's future a copy in every
    /// frame it passes through, past what a test thread's stack holds (`sandbox::live`'s did).
    pub(crate) fn read<'a>(&'a self, args: Vec<String>, what: Read<'a>) -> Reading<'a, EngineResult<String>> {
        Box::pin(async move {
            if let Some(api) = through_api(self, what)
                && let Some(answer) = api.await
            {
                return answer;
            }
            self.run(args, QUERY_TIMEOUT).await
        })
    }
}

/// A read still to come, boxed.
pub(crate) type Reading<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The read through Podman's API when it can be asked there: its answer, or None when the API
/// couldn't be reached and the command should run instead.
fn through_api<'a>(backend: &Backend, what: Read<'a>) -> Option<Reading<'a, Option<EngineResult<String>>>> {
    let (id, upstream) = podman_upstream(backend)?;
    let path = what.podman_path()?;
    Some(Box::pin(async move {
        match tokio::time::timeout(QUERY_TIMEOUT, podman_text(&upstream, &path, what)).await {
            Ok(Ok(text)) => Some(Ok(text)),
            Ok(Err(ApiError::Engine(e))) => Some(Err(e)),
            Ok(Err(ApiError::Unreachable(why))) => {
                api_unreachable(&id, &why);
                None
            }
            Err(_) => Some(Err(EngineError::Timeout(QUERY_TIMEOUT.as_secs()))),
        }
    }))
}

/// The kept connections of a remote Podman engine's endpoint, while it serves and its API answers.
fn podman_upstream(backend: &Backend) -> Option<(String, Arc<Upstream>)> {
    if backend.kind != EngineKind::Podman || !super::over_ssh(backend) {
        return None;
    }
    let remote = backend.remote()?;
    if !api_answers(&remote.id) {
        return None;
    }
    let forwarder = forward::running(&remote.id)?;
    Some((remote.id, forwarder.upstream.clone()))
}

/// `GET path`'s body, or why there isn't one: an engine's error from its own JSON.
async fn get(upstream: &Arc<Upstream>, path: &str) -> Result<Vec<u8>, ApiError> {
    let (status, body) = upstream.get(path).await.map_err(ApiError::Unreachable)?;
    if status.is_success() {
        return Ok(body.to_vec());
    }
    let message = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("message").or_else(|| v.get("cause")).and_then(Value::as_str).map(str::to_string))
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| format!("The engine answered {status}."));
    Err(ApiError::Engine(EngineError::Command { message, detail: None }))
}

/// A Podman API read, written as the matching `podman … --format json` prints it.
async fn podman_text(upstream: &Arc<Upstream>, path: &str, what: Read<'_>) -> Result<String, ApiError> {
    let body = get(upstream, path).await?;
    let unreadable =
        |e: String| ApiError::Engine(EngineError::Command { message: "Podman's API answered in a form Quayside can't read.".into(), detail: Some(e) });
    match what {
        Read::Containers => podman_ps(&body, now_secs()).map_err(unreadable),
        Read::Stats(_) => podman_stats(&body).map_err(unreadable),
        Read::Images | Read::Volumes | Read::Networks => String::from_utf8(body).map_err(|e| unreadable(e.to_string())),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `GET /libpod/containers/json` as `podman ps --format json` prints it: `Created` in seconds
/// rather than as a date, and `Status` as the sentence the command line writes from the state,
/// the start or exit time and the health (`Up 5 minutes (healthy)`).
pub fn podman_ps(body: &[u8], now: i64) -> Result<String, String> {
    let Value::Array(mut items) = serde_json::from_slice::<Value>(body).map_err(|e| e.to_string())? else {
        return Err("not a list".into());
    };
    for item in items.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(created) = item.get("Created").and_then(Value::as_str).and_then(parse_time) {
            item.insert("Created".into(), json!(created));
        }
        let status = ps_status(item, now);
        item.insert("Status".into(), json!(status));
    }
    serde_json::to_string(&items).map_err(|e| e.to_string())
}

/// The status Podman's command line writes for a container (`psReporter.Status`).
fn ps_status(item: &Map<String, Value>, now: i64) -> String {
    let number = |key: &str| item.get(key).and_then(Value::as_i64).unwrap_or(0);
    let state = item.get("State").and_then(Value::as_str).unwrap_or_default();
    let mut text = match state {
        "running" => format!("Up {}", human_duration(now - number("StartedAt"))),
        "exited" | "stopped" => format!("Exited ({}) {} ago", number("ExitCode"), human_duration(now - number("ExitedAt"))),
        other => {
            let mut chars = other.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    };
    if let Some(health) = item.get("Status").and_then(Value::as_str).filter(|h| !h.is_empty()) {
        text.push_str(&format!(" ({health})"));
    }
    text
}

/// How long something has run, as Docker's and Podman's command lines say it (go-units'
/// `HumanDuration`): `Less than a second`, `About a minute`, `3 hours`, `2 weeks`.
pub fn human_duration(secs: i64) -> String {
    let secs = secs.max(0);
    let (minutes, hours) = (secs / 60, (secs as f64 / 3600.0 + 0.5) as i64);
    match secs {
        0 => "Less than a second".into(),
        1 => "1 second".into(),
        2..60 => format!("{secs} seconds"),
        _ if minutes == 1 => "About a minute".into(),
        _ if minutes < 60 => format!("{minutes} minutes"),
        _ if hours == 1 => "About an hour".into(),
        _ if hours < 48 => format!("{hours} hours"),
        _ if hours < 24 * 7 * 2 => format!("{} days", hours / 24),
        _ if hours < 24 * 30 * 2 => format!("{} weeks", hours / 24 / 7),
        _ if hours < 24 * 365 * 2 => format!("{} months", hours / 24 / 30),
        _ => format!("{} years", secs / 3600 / 24 / 365),
    }
}

/// `GET /libpod/containers/stats` as `podman stats --format json` prints it, with the byte counts
/// exact rather than rounded to three figures.
pub fn podman_stats(body: &[u8]) -> Result<String, String> {
    let report: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    if let Some(error) = report.get("Error").filter(|e| !e.is_null()) {
        return Err(error.to_string());
    }
    let count = |s: &Value, key: &str| s.get(key).and_then(Value::as_u64).unwrap_or(0);
    let rows: Vec<Value> = report
        .get("Stats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|s| {
            let (rx, tx) = s
                .get("Network")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|n| n.values())
                .fold((0u64, 0u64), |(rx, tx), n| (rx.saturating_add(count(n, "RxBytes")), tx.saturating_add(count(n, "TxBytes"))));
            let id = s.get("ContainerID").and_then(Value::as_str).unwrap_or_default();
            json!({
                "id": id.get(..12).unwrap_or(id),
                "name": s.get("Name").and_then(Value::as_str).unwrap_or_default(),
                "cpu_percent": format!("{:.2}%", s.get("CPU").and_then(Value::as_f64).unwrap_or(0.0)),
                "mem_usage": format!("{}B / {}B", count(s, "MemUsage"), count(s, "MemLimit")),
                "net_io": format!("{rx}B / {tx}B"),
                "block_io": format!("{}B / {}B", count(s, "BlockInput"), count(s, "BlockOutput")),
                "pids": count(s, "PIDs").to_string(),
            })
        })
        .collect();
    serde_json::to_string(&rows).map_err(|e| e.to_string())
}

// ───────────── Glances at engines that aren't in use ─────────────

struct Glanced {
    command: Vec<String>,
    upstream: Arc<Upstream>,
    used: Instant,
    podman: bool,
}

static GLANCED: Mutex<Option<HashMap<String, Glanced>>> = Mutex::new(None);
static TIDYING: AtomicBool = AtomicBool::new(false);
/// Each Docker container's CPU counters at the last glance, by engine and container.
static COUNTERS: Mutex<Option<HashMap<(String, String), crate::sandbox::recorder::api::Counters>>> = Mutex::new(None);

/// The connections the Engines page's glances at `engine`, which isn't in use, go over: its own
/// `dial-stdio`, made with the first glance and let go a minute after the last.
pub fn glance_upstream(engine: &RemoteEngine, data_dir: &Path) -> EngineResult<Option<Arc<Upstream>>> {
    if !api_answers(&engine.id) {
        return Ok(None);
    }
    let target = super::commands::target_of(engine, data_dir)?;
    let dial: Vec<String> = [engine.kind.program(), "system", "dial-stdio"].iter().map(|w| w.to_string()).collect();
    let args = target.command(ssh::Mode::Normal, &dial, false);
    let command: Vec<String> = std::iter::once(target.ssh.display().to_string()).chain(args.iter().cloned()).collect();
    let podman = matches!(engine.kind, RemoteKind::Podman);
    let mut glanced = GLANCED.lock_safe();
    let entry = glanced.get_or_insert_with(HashMap::new).entry(engine.id.clone()).or_insert_with(|| Glanced {
        command: command.clone(),
        upstream: Upstream::new(target.ssh.clone(), args.clone()),
        used: Instant::now(),
        podman,
    });
    if entry.command != command {
        // The engine was changed since: its old connections go.
        entry.upstream.drain();
        *entry = Glanced { command, upstream: Upstream::new(target.ssh.clone(), args), used: Instant::now(), podman };
    }
    entry.used = Instant::now();
    let upstream = entry.upstream.clone();
    drop(glanced);
    tidy_later();
    Ok(Some(upstream))
}

/// Pings a Podman glance's connections before its service can let them go, and lets go of every
/// glance's connections a minute after its last glance.
fn tidy_later() {
    if TIDYING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let podman: Vec<Arc<Upstream>> = {
                let mut glanced = GLANCED.lock_safe();
                let map = glanced.get_or_insert_with(HashMap::new);
                map.retain(|_, g| {
                    let keep = g.used.elapsed() < GLANCES_KEPT;
                    if !keep {
                        g.upstream.drain();
                    }
                    keep
                });
                if map.is_empty() {
                    TIDYING.store(false, Ordering::SeqCst);
                    return;
                }
                map.values().filter(|g| g.podman).map(|g| g.upstream.clone()).collect()
            };
            for upstream in podman {
                upstream.keep_warm(PODMAN_PING_AFTER).await;
            }
        }
    });
}

/// A glance's containers, read through the engine's API.
pub async fn glance_containers(engine: &RemoteEngine, upstream: &Arc<Upstream>) -> Result<Vec<Container>, ApiError> {
    let result = match engine.kind {
        RemoteKind::Podman => {
            podman_text(upstream, "/v4.0.0/libpod/containers/json?all=true", Read::Containers).await.map(|t| crate::engine::podman::containers(&t))
        }
        RemoteKind::Docker => get(upstream, "/containers/json?all=1").await.and_then(|body| {
            docker_containers(&body)
                .map_err(|e| ApiError::Engine(EngineError::Command { message: "Docker's API answered in a form Quayside can't read.".into(), detail: Some(e) }))
        }),
    };
    if let Err(ApiError::Unreachable(why)) = &result {
        api_unreachable(&engine.id, why);
    }
    result
}

/// A glance's reading of what the running containers use, through the engine's API. Docker's is
/// measured from the glance before, so a first glance has the memory but not yet the CPU.
pub async fn glance_stats(engine: &RemoteEngine, upstream: &Arc<Upstream>, running: &[&Container]) -> Result<Vec<ContainerStats>, ApiError> {
    let result = match engine.kind {
        RemoteKind::Podman => {
            podman_text(upstream, "/v4.0.0/libpod/containers/stats?stream=false", Read::Stats(None)).await.map(|t| crate::engine::podman::stats(&t))
        }
        RemoteKind::Docker => docker_stats(&engine.id, upstream, running).await,
    };
    if let Err(ApiError::Unreachable(why)) = &result {
        api_unreachable(&engine.id, why);
    }
    result
}

/// `GET /containers/json` as Quayside reads `docker ps`: the same container, port by port.
pub fn docker_containers(body: &[u8]) -> Result<Vec<Container>, String> {
    let items: Vec<Value> = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    Ok(items
        .iter()
        .filter_map(|c| {
            let text = |key: &str| c.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            let labels = c.get("Labels").and_then(Value::as_object);
            let label = |key: &str| labels.and_then(|l| l.get(key)).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            let status = text("Status").unwrap_or_default();
            Some(Container {
                id: text("Id")?,
                name: c.pointer("/Names/0").and_then(Value::as_str).unwrap_or_default().trim_start_matches('/').to_string(),
                image: text("Image").unwrap_or_default(),
                command: text("Command"),
                state: ContainerState::parse(&text("State").unwrap_or_default()),
                health: health_from_status(&status),
                status,
                created_at: c.get("Created").and_then(Value::as_i64).filter(|t| *t > 0),
                ports: docker_ports(c.get("Ports")),
                compose_project: label("com.docker.compose.project"),
                compose_service: label("com.docker.compose.service"),
                compose_dir: label("com.docker.compose.project.working_dir"),
                compose_file: label("com.docker.compose.project.config_files"),
                networks: c.pointer("/NetworkSettings/Networks").and_then(Value::as_object).map(|n| n.keys().cloned().collect()).unwrap_or_default(),
                devcontainer: DevLabels::from_labels(label("devcontainer.local_folder"), label("devcontainer.config_file")),
            })
        })
        .collect())
}

/// A container's ports as `docker ps` lists them: one for each container port and protocol, the
/// IPv6 copy of a published port left out.
fn docker_ports(ports: Option<&Value>) -> Vec<PortBinding> {
    let mut out: Vec<PortBinding> = Vec::new();
    for p in ports.and_then(Value::as_array).into_iter().flatten() {
        let Some(container_port) = p.get("PrivatePort").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()) else { continue };
        let binding = PortBinding {
            host_ip: p.get("IP").and_then(Value::as_str).filter(|ip| !ip.is_empty()).map(str::to_string),
            host_port: p.get("PublicPort").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).filter(|n| *n != 0),
            container_port,
            protocol: p.get("Type").and_then(Value::as_str).unwrap_or("tcp").to_ascii_lowercase(),
        };
        if !out.iter().any(|o| o.host_port == binding.host_port && o.container_port == binding.container_port && o.protocol == binding.protocol) {
            out.push(binding);
        }
    }
    out
}

/// What each running container uses, from one-shot readings (`one-shot=true` answers at once
/// rather than after a second's sample), `STATS_AT_ONCE` at a time. CPU is measured against each
/// container's reading at the glance before.
async fn docker_stats(engine_id: &str, upstream: &Arc<Upstream>, running: &[&Container]) -> Result<Vec<ContainerStats>, ApiError> {
    let mut out = Vec::new();
    for chunk in running.chunks(STATS_AT_ONCE) {
        let mut reads = tokio::task::JoinSet::new();
        for (i, c) in chunk.iter().enumerate() {
            let (upstream, path) = (upstream.clone(), format!("/containers/{}/stats?stream=false&one-shot=true", c.id));
            reads.spawn(async move { (i, get(&upstream, &path).await) });
        }
        let mut answers: Vec<(usize, Result<Vec<u8>, ApiError>)> = reads.join_all().await;
        answers.sort_by_key(|(i, _)| *i);
        for (i, answer) in answers {
            let c = chunk[i];
            let body = match answer {
                Ok(body) => body,
                // A container that stopped since the list has nothing to read.
                Err(ApiError::Engine(_)) => continue,
                Err(e) => return Err(e),
            };
            let Ok(stats) = serde_json::from_slice::<crate::sandbox::recorder::api::Stats>(&body) else { continue };
            let key = (engine_id.to_string(), c.id.clone());
            let before = COUNTERS.lock_safe().as_ref().and_then(|m| m.get(&key).copied());
            let (used, counters) = stats.read(crate::engine::build::now_ms(), before.as_ref());
            COUNTERS.lock_safe().get_or_insert_with(HashMap::new).insert(key, counters);
            out.push(ContainerStats {
                id: c.id.clone(),
                name: c.name.clone(),
                cpu_percent: used.cpu_pct,
                memory_used_bytes: used.memory_bytes,
                memory_limit_bytes: used.memory_limit_bytes.unwrap_or(0),
                net_rx_bytes: used.net_in_bytes,
                net_tx_bytes: used.net_out_bytes,
                block_read_bytes: 0,
                block_write_bytes: 0,
                pids: used.pids.unwrap_or(0),
            });
        }
    }
    // Containers no longer running needn't be remembered.
    if let Some(map) = COUNTERS.lock_safe().as_mut() {
        map.retain(|(engine, id), _| engine != engine_id || running.iter().any(|c| &c.id == id));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glances_share_connections_until_the_engine_changes() {
        if ssh::client().is_none() {
            return;
        }
        let engine = RemoteEngine {
            id: "9e1a5c3b".into(),
            name: "build-box".into(),
            kind: RemoteKind::Docker,
            host: "build-box".into(),
            user: Some("dev".into()),
            port: None,
            identity: super::super::Identity::Agent,
            socket: None,
            terminal: None,
            added_ms: 0,
            forward_apps: Vec::new(),
            facts: None,
        };
        let data = Path::new(".");
        let first = glance_upstream(&engine, data).unwrap().expect("an API to try");
        let again = glance_upstream(&engine, data).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again), "every glance goes over the same connections");
        assert_eq!(first.connections_made(), 0, "nothing connects until a glance reads");
        let command = GLANCED.lock_safe().as_ref().and_then(|m| m.get(&engine.id)).map(|g| g.command.join(" ")).unwrap_or_default();
        assert!(command.ends_with("dev@build-box docker system dial-stdio"), "{command}");

        let moved = RemoteEngine { port: Some(2222), ..engine.clone() };
        assert!(!Arc::ptr_eq(&first, &glance_upstream(&moved, data).unwrap().unwrap()), "a changed connection makes new ones");
        api_unreachable(&engine.id, "the socket is off");
        assert!(glance_upstream(&engine, data).unwrap().is_none(), "a host whose API didn't answer is read over SSH for a while");
        GLANCED.lock_safe().as_mut().map(|m| m.remove(&engine.id));
        NO_API.lock_safe().as_mut().map(|m| m.remove(&engine.id));
    }

    #[test]
    fn durations_read_as_the_command_line_writes_them() {
        for (secs, text) in [
            (0, "Less than a second"),
            (1, "1 second"),
            (59, "59 seconds"),
            (60, "About a minute"),
            (119, "About a minute"),
            (120, "2 minutes"),
            (3599, "59 minutes"),
            (3600, "About an hour"),
            (5399, "About an hour"),
            (5400, "2 hours"),
            (47 * 3600, "47 hours"),
            (48 * 3600, "2 days"),
            (14 * 86_400, "2 weeks"),
            (60 * 86_400, "2 months"),
            (2 * 365 * 86_400, "2 years"),
            (-5, "Less than a second"),
        ] {
            assert_eq!(human_duration(secs), text, "{secs} s");
        }
    }

    /// Podman 5's `GET /libpod/containers/json`, trimmed: a running container with a health check,
    /// an exited one, one created and never started, and a pod's infra container.
    const PODMAN_LIST: &str = r#"[
        {"AutoRemove":false,"Command":["redis-server"],"Created":"2026-12-30T10:00:00.123456789-06:00","Exited":false,"ExitedAt":-62135596800,"ExitCode":0,"Id":"abc123def4567890abc123def4567890abc123def4567890abc123def4567890","Image":"docker.io/library/redis:7","IsInfra":false,"Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"cache"},"Names":["shop-cache-1"],"Networks":["shop_default"],"Pod":"","PodName":"","Ports":[{"host_ip":"","container_port":6379,"host_port":16379,"range":1,"protocol":"tcp"}],"StartedAt":1798650000,"State":"running","Status":"healthy"},
        {"Command":null,"Created":"2026-12-29T08:00:00Z","ExitedAt":1798640000,"ExitCode":137,"Id":"def456","Image":"docker.io/library/alpine:3.21","Labels":null,"Names":["one-off"],"Ports":null,"StartedAt":1798639000,"State":"exited","Status":""},
        {"Created":"2026-12-29T08:00:00Z","Id":"0aa111","Image":"docker.io/library/nginx:1.29","Names":["waiting"],"State":"created","Status":""},
        {"Created":"2026-12-29T08:00:00Z","Id":"0bb222","Image":"localhost/podman-pause:5.4.1","IsInfra":true,"Names":["7f3a9c1e2b4d-infra"],"Pod":"7f3a9c1e2b4d","PodName":"blog","StartedAt":1798650000,"State":"running","Status":""}
    ]"#;

    #[test]
    fn podmans_api_list_reads_as_its_command_line_prints_it() {
        let now = 1_798_650_000 + 5 * 60;
        let text = podman_ps(PODMAN_LIST.as_bytes(), now).unwrap();
        let (list, pods) = crate::engine::listed_containers(EngineKind::Podman, &text);
        assert_eq!(list.len(), 4);
        let cache = &list[0];
        assert_eq!(cache.status, "Up 5 minutes (healthy)");
        assert_eq!(cache.health, Some(crate::engine::model::Health::Healthy));
        assert_eq!(cache.created_at, Some(1_798_646_400), "the date becomes seconds, as the command line prints it");
        assert_eq!((cache.image.as_str(), cache.compose_service.as_deref()), ("redis:7", Some("cache")));
        assert_eq!((cache.ports[0].host_port, cache.ports[0].container_port), (Some(16379), 6379));
        assert_eq!(list[1].status, format!("Exited (137) {} ago", human_duration(now - 1_798_640_000)));
        assert_eq!(list[1].state, ContainerState::Exited);
        assert_eq!(list[2].status, "Created");
        assert_eq!(pods.get("0bb222").map(|p| (p.pod.as_str(), p.infra)), Some(("blog", true)), "a pod's containers are named by its pod");
    }

    #[test]
    fn podmans_api_stats_read_as_its_command_line_prints_them() {
        let body = br#"{"Error":null,"Stats":[{"AvgCPU":1.5,"ContainerID":"abc123def4567890abc1","Name":"shop-cache-1","CPU":12.345,"MemUsage":8478720,"MemLimit":16656396288,"MemPerc":0.05,"Network":{"eth0":{"RxBytes":1200,"TxBytes":648},"eth1":{"RxBytes":10,"TxBytes":2}},"BlockInput":4096,"BlockOutput":0,"PIDs":5}]}"#;
        let stats = crate::engine::podman::stats(&podman_stats(body).unwrap());
        assert_eq!(stats.len(), 1);
        let s = &stats[0];
        assert_eq!((s.id.as_str(), s.name.as_str()), ("abc123def456", "shop-cache-1"), "the short id, as podman stats prints it");
        assert_eq!(s.cpu_percent, Some(12.35));
        assert_eq!((s.memory_used_bytes, s.memory_limit_bytes), (8_478_720, 16_656_396_288), "exact, not rounded to three figures");
        assert_eq!((s.net_rx_bytes, s.net_tx_bytes, s.block_read_bytes, s.pids), (1210, 650, 4096, 5));
        assert!(podman_stats(br#"{"Error":{"message":"no such container"},"Stats":null}"#).is_err());
        assert_eq!(podman_stats(br#"{"Error":null,"Stats":[]}"#).unwrap(), "[]", "nothing running");
    }

    #[test]
    fn dockers_api_list_reads_as_docker_ps_does() {
        let body = br#"[{"Id":"9f1c","Names":["/shop-web-1"],"Image":"nginx:1.29","Command":"/docker-entrypoint.sh nginx -g 'daemon off;'","Created":1798646400,"Ports":[{"IP":"0.0.0.0","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},{"IP":"::","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},{"PrivatePort":443,"Type":"tcp"}],"Labels":{"com.docker.compose.project":"shop","devcontainer.local_folder":"/home/dev/shop"},"State":"running","Status":"Up 2 hours (unhealthy)","NetworkSettings":{"Networks":{"shop_default":{}}}}]"#;
        let list = docker_containers(body).unwrap();
        let c = &list[0];
        assert_eq!((c.name.as_str(), c.state, c.health), ("shop-web-1", ContainerState::Running, Some(crate::engine::model::Health::Unhealthy)));
        assert_eq!(c.ports.len(), 2, "the IPv6 copy of 8080 is left out, as docker ps leaves it");
        assert_eq!((c.ports[0].host_ip.as_deref(), c.ports[0].host_port, c.ports[1].host_port), (Some("0.0.0.0"), Some(8080), None));
        assert_eq!((c.compose_project.as_deref(), c.networks.as_slice()), (Some("shop"), ["shop_default".to_string()].as_slice()));
        assert!(c.devcontainer.is_some());
        let via_cli = crate::engine::wslc::containers(
            r#"{"ID":"9f1c","Names":"shop-web-1","Image":"nginx:1.29","Command":"\"/docker-entrypoint.sh nginx -g 'daemon off;'\"","State":"running","Status":"Up 2 hours (unhealthy)","Ports":"0.0.0.0:8080->80/tcp, :::8080->80/tcp, 443/tcp","Labels":"com.docker.compose.project=shop,devcontainer.local_folder=/home/dev/shop","Networks":"shop_default"}"#,
        );
        assert_eq!((via_cli[0].ports.clone(), via_cli[0].command.clone()), (c.ports.clone(), c.command.clone()), "the same container either way");
    }
}
