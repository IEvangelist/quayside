//! The flight recorder at work, and live egress requests.
//!
//! While a sandbox runs, Quayside follows three things for its record (`flight`): its egress
//! While a sandbox runs, Quayside follows three things for its record (`flight`): its egress
//! gateway's access log, handled in 250 ms batches; its writable folders (the OS's own change
//! notifications); and its CPU, memory, processes and network every 15 seconds. The log and the
//! readings come through the engine's own Docker API (`api`), on two connections the recording
//! keeps, so no process starts for a sample; where the API can't be reached, the engine's
//! `logs --follow` and `stats` stand in until the sandbox next starts. An MCP server's sandbox has
//! no follower: the gateway records its calls itself and says when the server was used, and the
//! recorder reads the access log then, sampling at most every 2 minutes, through the API where a
//! connection to it starts no process and through the engine's commands elsewhere. Which sandboxes
//! to follow is worked out from the engine's event stream Quayside already reads, as alert rules
//! do, so nothing runs while no sandbox does.
//!
//! When the gateway refuses a host that isn't on the sandbox's list, Quayside asks you: the window
//! shows a card and a notification. Allow Once puts the host on the gateway's running list until a
//! request to it finishes, or 2 minutes pass. Always for This Sandbox adds it to the sandbox's own
//! list. Deny keeps it out without asking again until the sandbox stops. Unanswered, it stays
//! refused. The gateway takes each new list without restarting (`egress::reload_args`).

pub(crate) mod api;
#[cfg(test)]
mod through_api;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_util::sync::CancellationToken;

use super::{
    Sandbox, change_one, container_name,
    egress::{self, Access, Network},
    flight::{self, Event},
    gateway_name, load, microvm, note, now_ms, reload_gateway, reload_on,
};
use crate::{
    dockerapi::upstream::Route,
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{ContainerState, EngineEvent, EngineKind},
    },
    locks::LockExt,
    state::AppState,
    streams::{Signal, stream_lines},
};

/// Batches of new events for an open Flight Recorder tab.
pub const EVENT_FLIGHT: &str = "sandbox://flight";
/// The requests waiting for an answer changed.
pub const EVENT_EGRESS: &str = "sandbox://egress";
/// How often what's been read is handled and written.
pub const BATCH: Duration = Duration::from_millis(250);
/// How often the sandbox's use is read: one request on a connection the recording keeps.
const SAMPLE_EVERY: Duration = Duration::from_secs(15);
/// A first reading has nothing to measure the CPU against, so the next comes this soon after it.
const SECOND_READING: Duration = Duration::from_secs(1);
/// How long a follow of the gateway's log waits before following it again once it ends.
const FOLLOW_AGAIN: Duration = Duration::from_secs(2);
/// An MCP server's sandbox is sampled only while it's used, and at most this often.
const SERVER_SAMPLE_EVERY: Duration = Duration::from_secs(120);
/// How long after a call an MCP server's recorder reads its gateway's log: time for the call's
/// requests to be logged, and for a burst of calls to make one read.
const USED_SETTLE: Duration = Duration::from_secs(2);
/// While calls keep coming, the gateway's log is read at most this often, and once after they stop.
/// On WSL Containers each read is a `logs` process.
const READ_EVERY: Duration = Duration::from_secs(10);
/// The most one read of a gateway's log may take.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How long an Allow Once lasts when the sandbox doesn't try again.
pub const ONCE_FOR_MS: u64 = 120_000;
/// Events come in bursts (a sandbox starting); what to follow is worked out once they settle.
const SETTLE: Duration = Duration::from_millis(500);
/// Requests waiting at once, across sandboxes; the oldest go first.
const MAX_REQUESTS: usize = 50;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    Once,
    Always,
    Deny,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RequestState {
    Waiting,
    /// Allowed once, until it's used or `until_ms`.
    AllowedOnce,
}

/// A host a sandbox tried to reach and couldn't.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EgressRequest {
    pub sandbox: String,
    pub sandbox_name: String,
    pub engine: EngineKind,
    pub host: String,
    pub port: Option<u16>,
    pub method: String,
    pub first_ms: u64,
    pub last_ms: u64,
    /// How many requests it refused.
    pub count: u32,
    pub state: RequestState,
    pub until_ms: Option<u64>,
}

/// What the window hears when requests change.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EgressChange {
    pub requests: Vec<EgressRequest>,
    /// A request that's new, for its notification.
    pub raised: Option<EgressRequest>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FlightBatch {
    pub sandbox: String,
    pub events: Vec<Event>,
}

struct Recording {
    token: CancellationToken,
    serial: u64,
    /// It follows a microVM, which runs whichever engine Quayside uses.
    vm: bool,
}

#[derive(Default)]
struct Runtime {
    engine: Option<EngineKind>,
    recordings: HashMap<String, Recording>,
    requests: Vec<EgressRequest>,
    /// Hosts you denied, by sandbox, until it stops.
    denied: HashMap<String, HashSet<String>>,
    /// Hosts allowed once, by sandbox, with when each allowance ends.
    once: HashMap<String, HashMap<String, u64>>,
}

static RUNTIME: LazyLock<Mutex<Runtime>> = LazyLock::new(Default::default);
static APP: OnceLock<AppHandle> = OnceLock::new();
static PENDING: AtomicU64 = AtomicU64::new(0);
static SERIAL: AtomicU64 = AtomicU64::new(0);
/// Why a sandbox's latest recording read it through the engine's commands, by sandbox.
static THROUGH_COMMANDS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn emit<T: Serialize + Clone>(event: &str, payload: T) {
    if let Some(app) = APP.get() {
        let _ = app.emit(event, payload);
    }
}

// ───────────── Requests ─────────────

/// What one access log line did to the requests.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Outcome {
    pub raised: Option<EgressRequest>,
    /// A host allowed once that's been used, so the gateway's list shrinks again.
    pub used: Option<String>,
    pub changed: bool,
}

/// Works out what an access to `host` means for the requests, for a sandbox with these hosts.
fn on_access(rt: &mut Runtime, s: &Sandbox, a: &Access) -> Outcome {
    let mut out = Outcome::default();
    let listed = match &s.network {
        Network::Allow { hosts } => hosts.as_slice(),
        Network::Off => &[],
    };
    if a.allowed {
        let once = rt.once.get_mut(&s.id);
        if once.is_some_and(|hosts| hosts.remove(&a.host).is_some()) {
            rt.requests.retain(|r| !(r.sandbox == s.id && r.host == a.host));
            out.used = Some(a.host.clone());
            out.changed = true;
        }
        return out;
    }
    if egress::allows_host(listed, &a.host) || rt.denied.get(&s.id).is_some_and(|d| d.contains(&a.host)) {
        return out;
    }
    if let Some(r) = rt.requests.iter_mut().find(|r| r.sandbox == s.id && r.host == a.host) {
        r.last_ms = r.last_ms.max(a.at_ms);
        r.count += 1;
        out.changed = true;
        return out;
    }
    let request = EgressRequest {
        sandbox: s.id.clone(),
        sandbox_name: s.name.clone(),
        engine: s.engine,
        host: a.host.clone(),
        port: a.port,
        method: a.method.clone(),
        first_ms: a.at_ms,
        last_ms: a.at_ms,
        count: 1,
        state: RequestState::Waiting,
        until_ms: None,
    };
    rt.requests.push(request.clone());
    if rt.requests.len() > MAX_REQUESTS {
        rt.requests.remove(0);
    }
    out.raised = Some(request);
    out.changed = true;
    out
}

/// Allowances past their time, by sandbox, which come off the gateway's list.
fn expire(rt: &mut Runtime, now: u64) -> Vec<String> {
    let mut sandboxes = Vec::new();
    for (id, hosts) in &mut rt.once {
        let before = hosts.len();
        hosts.retain(|_, until| *until > now);
        if hosts.len() != before {
            sandboxes.push(id.clone());
        }
    }
    rt.requests.retain(|r| r.state != RequestState::AllowedOnce || r.until_ms.is_some_and(|u| u > now));
    sandboxes
}

/// The hosts a sandbox has been allowed once and hasn't used yet.
pub fn allowed_once(id: &str) -> Vec<String> {
    let now = now_ms();
    let mut hosts: Vec<String> =
        RUNTIME.lock_safe().once.get(id).map(|h| h.iter().filter(|(_, until)| **until > now).map(|(host, _)| host.clone()).collect()).unwrap_or_default();
    hosts.sort();
    hosts
}

pub fn requests() -> Vec<EgressRequest> {
    RUNTIME.lock_safe().requests.clone()
}

fn changed_requests(raised: Option<EgressRequest>) {
    emit(EVENT_EGRESS, EgressChange { requests: requests(), raised });
}

/// Answers a request for a host, and gives the gateway (or a microVM's proxy) its new list.
pub async fn answer(backend: Option<&Backend>, dir: &Path, s: &Sandbox, host: &str, answer: Answer, by: &str) -> EngineResult<()> {
    let host = match egress::parse_host(host)? {
        egress::Host::Domain(d) => d,
        egress::Host::Range(r) => r.split('/').next().unwrap_or_default().to_string(),
        egress::Host::Wildcard(_) => return Err(EngineError::InvalidInput("Answer for one host, not a wildcard.".into())),
    };
    if matches!(s.network, Network::Off) && answer != Answer::Deny {
        return Err(EngineError::InvalidInput(format!("{} has no network, so it can't reach {host}.", s.name)));
    }
    match answer {
        Answer::Once => {
            let until = now_ms() + ONCE_FOR_MS;
            {
                let mut rt = RUNTIME.lock_safe();
                rt.once.entry(s.id.clone()).or_default().insert(host.clone(), until);
                for r in rt.requests.iter_mut().filter(|r| r.sandbox == s.id && r.host == host) {
                    r.state = RequestState::AllowedOnce;
                    r.until_ms = Some(until);
                }
            }
            reload_on(backend, s, &allowed_once(&s.id)).await?;
            note(dir, &s.id, by, &format!("Allowed {host} once"));
        }
        Answer::Always => {
            let updated = change_one(dir, &s.id, |saved| {
                let Network::Allow { hosts } = &saved.network else {
                    return Err(EngineError::InvalidInput(format!("{} has no network.", saved.name)));
                };
                let was_approved = !super::needs_review(saved);
                let mut hosts = hosts.clone();
                hosts.push(host.clone());
                saved.network = egress::normalize(&Network::Allow { hosts })?;
                // You approved this host yourself, so the rest of what you approved still stands.
                if was_approved {
                    saved.approved = Some(super::fingerprint(saved));
                }
                Ok(saved.clone())
            })?;
            {
                let mut rt = RUNTIME.lock_safe();
                rt.requests.retain(|r| !(r.sandbox == s.id && r.host == host));
                if let Some(once) = rt.once.get_mut(&s.id) {
                    once.remove(&host);
                }
            }
            reload_on(backend, &updated, &allowed_once(&s.id)).await?;
            note(dir, &s.id, by, &format!("Added {host} to its hosts"));
        }
        Answer::Deny => {
            let was_open = {
                let mut rt = RUNTIME.lock_safe();
                rt.denied.entry(s.id.clone()).or_default().insert(host.clone());
                rt.requests.retain(|r| !(r.sandbox == s.id && r.host == host));
                rt.once.get_mut(&s.id).is_some_and(|once| once.remove(&host).is_some())
            };
            // Denying a host allowed once ends that allowance at once.
            if was_open {
                reload_on(backend, s, &allowed_once(&s.id)).await?;
            }
            note(dir, &s.id, by, &format!("Kept {host} out"));
        }
    }
    changed_requests(None);
    Ok(())
}

// ───────────── Following a sandbox ─────────────

/// One thing a recording heard, on its way to the next batch.
enum Heard {
    Access(Access),
    File { folder: String, path: String, kind: FileChange },
    Sample(Event),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileChange {
    Created,
    Changed,
    Removed,
}

/// Files changed in one folder since the last batch, each path once.
#[derive(Default)]
pub(crate) struct FileBatch {
    seen: HashMap<String, FileChange>,
}

impl FileBatch {
    pub(crate) fn add(&mut self, path: String, kind: FileChange) {
        let entry = self.seen.entry(path).or_insert(kind);
        // A file made in this batch stays made however often it's written; a removal wins.
        if kind == FileChange::Removed || *entry != FileChange::Created {
            *entry = kind;
        }
    }

    pub(crate) fn event(self, folder: &str, at_ms: u64) -> Option<Event> {
        if self.seen.is_empty() {
            return None;
        }
        let count = |k: FileChange| self.seen.values().filter(|v| **v == k).count() as u32;
        let (created, changed, removed) = (count(FileChange::Created), count(FileChange::Changed), count(FileChange::Removed));
        let mut paths: Vec<String> = self.seen.into_keys().collect();
        paths.sort();
        paths.truncate(flight::MAX_PATHS);
        Some(Event::Files { at_ms, folder: folder.into(), created, changed, removed, paths })
    }
}

/// A path inside a shared folder, as the sandbox sees it, relative to the share.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let text = rel.to_string_lossy().replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

fn file_change(kind: &notify::EventKind) -> Option<FileChange> {
    use notify::EventKind;
    match kind {
        EventKind::Create(_) => Some(FileChange::Created),
        EventKind::Modify(notify::event::ModifyKind::Metadata(_)) => None,
        EventKind::Modify(_) => Some(FileChange::Changed),
        EventKind::Remove(_) => Some(FileChange::Removed),
        _ => None,
    }
}

/// Watches the sandbox's writable folders on this computer. Read-only ones can't change from inside.
fn watch_folders(s: &Sandbox, tx: &UnboundedSender<Heard>) -> Vec<notify::RecommendedWatcher> {
    use notify::Watcher;
    let mut watchers = Vec::new();
    for share in s.shares.iter().filter(|sh| sh.writable) {
        let (root, folder, tx) = (PathBuf::from(&share.host), share.target.clone(), tx.clone());
        let base = root.clone();
        let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else { return };
            let Some(kind) = file_change(&event.kind) else { return };
            for path in &event.paths {
                if let Some(rel) = relative(&base, path) {
                    let _ = tx.send(Heard::File { folder: folder.clone(), path: rel, kind });
                }
            }
        });
        if let Ok(mut watcher) = watcher
            && watcher.watch(&root, notify::RecursiveMode::Recursive).is_ok()
        {
            watchers.push(watcher);
        }
    }
    watchers
}

/// Where a follow of the gateway's log starts: the second of the last request recorded, or now.
/// Apple's containers replay the whole log, and what's at or before that request is dropped as
/// it arrives.
fn since_secs(backend: &Backend, since_ms: u64) -> Option<u64> {
    (backend.kind != EngineKind::Apple).then(|| if since_ms == 0 { now_ms() / 1000 } else { since_ms / 1000 })
}

/// `logs --follow` for the gateway, from just after the last request recorded.
fn follow_args(backend: &Backend, s: &Sandbox, since_ms: u64) -> Vec<String> {
    let mut args = vec!["logs".to_string(), "--follow".to_string()];
    if let Some(since) = since_secs(backend, since_ms) {
        args.extend(["--since".into(), since.to_string()]);
    }
    args.push(gateway_name(&s.id));
    backend.argv(args)
}

/// Why the sandbox's latest recording read it through the engine's commands rather than its API,
/// if it did.
#[cfg(test)]
pub fn read_through_commands(id: &str) -> Option<String> {
    THROUGH_COMMANDS.lock_safe().get(id).cloned()
}

/// From now until the sandbox next starts, its recording reads through the engine's commands: said
/// once in the log, with why. The next recording looks for the way to the engine's API again.
fn fall_back(backend: &Backend, s: &Sandbox, why: &str) {
    api::forget(backend);
    if THROUGH_COMMANDS.lock_safe().insert(s.id.clone(), why.to_string()).is_none() {
        let engine = backend.kind.display_name();
        let line =
            format!("Quayside reads {}'s gateway log and use with {engine}'s commands until it next starts, since it can't read {engine}'s API: {why}", s.name);
        crate::telemetry::warn("Flight recorder", &s.name, &line);
    }
}

/// Follows the gateway's log from just after the last request recorded: through the engine's API,
/// or its `logs --follow` when the API can't be reached. When the log ends, as it does when the
/// gateway or the engine restarts, it's followed again from the last request read, so none is lost
/// or read twice.
async fn follow_gateway(backend: Backend, s: Sandbox, since_ms: u64, way: Option<api::Way>, tx: UnboundedSender<Heard>, token: CancellationToken) {
    let gateway = gateway_name(&s.id);
    let mut conn = way.map(api::Conn::new);
    // Whether the API has answered in this recording; until it has, an error sends it to the commands.
    let mut answered = false;
    let mut since = since_ms;
    while !token.is_cancelled() {
        let mut newest = since;
        let mut on_line = |text: &str| {
            if let Some(a) = egress::parse_access(text)
                && a.at_ms > since
            {
                newest = newest.max(a.at_ms);
                let _ = tx.send(Heard::Access(a));
            }
        };
        let failed = match conn.as_mut() {
            Some(c) => match api::follow(c, &gateway, since_secs(&backend, since), &token, &mut on_line).await {
                Ok(()) | Err(api::ApiError::Broken(_)) => {
                    answered = true;
                    None
                }
                Err(e) => (!answered && !e.missing()).then_some(e),
            },
            None => {
                let _ = stream_lines(&backend.exe, &follow_args(&backend, &s, since), token.child_token(), |signal| {
                    if let Signal::Line { text, .. } = signal {
                        on_line(&text);
                    }
                })
                .await;
                None
            }
        };
        since = newest;
        if let Some(e) = failed {
            fall_back(&backend, &s, &e.to_string());
            conn = None;
            continue;
        }
        tokio::select! {
            _ = token.cancelled() => return,
            _ = tokio::time::sleep(FOLLOW_AGAIN) => {}
        }
    }
}

/// Reads the sandbox's use every `SAMPLE_EVERY`: through the engine's API, or its `stats` when the
/// API can't be reached.
async fn sample(backend: Backend, s: Sandbox, way: Option<api::Way>, tx: UnboundedSender<Heard>, token: CancellationToken) {
    let name = container_name(&s.id);
    let mut conn = way.map(api::Conn::new);
    let mut answered = false;
    let mut before: Option<api::Counters> = None;
    let mut every = tokio::time::interval(SAMPLE_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = token.cancelled() => return,
            _ = every.tick() => {}
        }
        if let Some(c) = conn.as_mut() {
            match api::stats(c, &name).await {
                Ok(stats) if stats.is_empty() => {}
                Ok(stats) => {
                    answered = true;
                    let at_ms = now_ms();
                    let (used, counters) = stats.read(at_ms, before.as_ref());
                    before = Some(counters);
                    match used.cpu_pct {
                        Some(cpu_pct) => {
                            let _ = tx.send(Heard::Sample(Event::Sample {
                                at_ms,
                                cpu_pct,
                                memory_bytes: used.memory_bytes,
                                memory_limit_bytes: used.memory_limit_bytes,
                                pids: used.pids,
                                net_in_bytes: used.net_in_bytes,
                                net_out_bytes: used.net_out_bytes,
                            }));
                        }
                        None => every.reset_after(SECOND_READING),
                    }
                }
                Err(e) if !answered && !e.missing() => {
                    fall_back(&backend, &s, &e.to_string());
                    conn = None;
                }
                Err(_) => {}
            }
            if conn.is_some() {
                continue;
            }
        }
        sample_once(&backend, &s, &tx).await;
    }
}

/// One reading of the sandbox's use through the engine's `stats`.
async fn sample_once(backend: &Backend, s: &Sandbox, tx: &UnboundedSender<Heard>) {
    if let Ok(Some(stats)) = backend.stats_of(&container_name(&s.id)).await {
        let _ = tx.send(Heard::Sample(Event::Sample {
            at_ms: now_ms(),
            cpu_pct: stats.cpu_percent.unwrap_or_default(),
            memory_bytes: stats.memory_used_bytes,
            memory_limit_bytes: Some(stats.memory_limit_bytes).filter(|l| *l > 0),
            pids: Some(stats.pids).filter(|p| *p > 0),
            net_in_bytes: stats.net_rx_bytes,
            net_out_bytes: stats.net_tx_bytes,
        }));
    }
}

// ───────────── MCP servers' sandboxes ─────────────

/// Wakes the recorder of an MCP server's sandbox, and says when its server was last used.
#[derive(Default)]
struct Used {
    wake: tokio::sync::Notify,
    /// When the server last started or answered a call, in milliseconds since `SINCE`.
    last_ms: AtomicU64,
}

impl Used {
    /// The server was used now: its recorder wakes, and knows when.
    fn mark(&self) {
        self.last_ms.store(u64::try_from(SINCE.elapsed().as_millis()).unwrap_or(u64::MAX), Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn last(&self) -> Instant {
        *SINCE + Duration::from_millis(self.last_ms.load(Ordering::SeqCst))
    }

    /// Drops a wake-up left by calls that the read about to be decided on already covers.
    async fn clear(&self) {
        tokio::select! {
            biased;
            () = self.wake.notified() => {}
            () = std::future::ready(()) => {}
        }
    }
}

/// What `Used::last_ms` counts from.
static SINCE: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Each MCP server's sandbox's `Used`, by sandbox.
static USED: LazyLock<Mutex<HashMap<String, std::sync::Arc<Used>>>> = LazyLock::new(Default::default);

fn used_signal(id: &str) -> std::sync::Arc<Used> {
    USED.lock_safe().entry(id.to_string()).or_default().clone()
}

/// The MCP server in this sandbox started or answered a call: its recorder reads what the egress
/// gateway logged since it last looked, and takes a sample when one is due. One that isn't
/// recording yet reads as soon as it starts.
pub fn used(id: &str) {
    used_signal(id).mark();
}

/// The way to the engine's API an MCP server's reads take: one where a connection starts no
/// process, Docker Engine's own pipe or socket and Podman's socket. Elsewhere (WSL Containers, a
/// Docker CLI in a WSL distro) each connection is a process, as each command is, so the engine's
/// commands read, as they do for Apple's containers.
fn without_a_process(backend: &Backend, way: Option<api::Way>) -> Option<api::Way> {
    match way? {
        _ if backend.kind == EngineKind::Apple => None,
        way @ (api::Way::Direct(_) | api::Way::Upstream(Route::Socket(_))) => Some(way),
        api::Way::Upstream(Route::Process { .. }) => None,
    }
}

/// `logs` for the gateway, once, from just after the last request recorded.
fn read_args(backend: &Backend, s: &Sandbox, since_ms: u64) -> Vec<String> {
    let mut args = vec!["logs".to_string()];
    if let Some(since) = read_since(backend, since_ms) {
        args.extend(["--since".into(), since.to_string()]);
    }
    args.push(gateway_name(&s.id));
    backend.argv(args)
}

/// Where a read of the gateway's log starts: the second of the last request recorded, or the log's
/// start when there's none yet, so a server's first download is recorded too.
fn read_since(backend: &Backend, since_ms: u64) -> Option<u64> {
    (backend.kind != EngineKind::Apple && since_ms > 0).then_some(since_ms / 1000)
}

/// How an MCP server's recorder reads its sandbox: through the engine's API while it answers, or
/// its commands.
struct Reader {
    conn: Option<api::Conn>,
    /// Whether the API has answered in this recording; until it has, an error sends it to the commands.
    answered: bool,
    /// The last reading of the sandbox's use, which the next one's CPU is measured against.
    before: Option<api::Counters>,
}

impl Reader {
    fn new(way: Option<api::Way>) -> Self {
        Reader { conn: way.map(api::Conn::new), answered: false, before: None }
    }

    /// An error before the API has answered sends this recording to the engine's commands.
    fn failed(&mut self, backend: &Backend, s: &Sandbox, e: &api::ApiError) {
        if !self.answered && !e.missing() {
            fall_back(backend, s, &e.to_string());
            self.conn = None;
        }
    }

    /// Reads the gateway's log once and returns the newest request's time.
    async fn read_gateway(&mut self, backend: &Backend, s: &Sandbox, since: u64, tx: &UnboundedSender<Heard>) -> u64 {
        let mut newest = since;
        let mut on_line = |text: &str| {
            if let Some(a) = egress::parse_access(text)
                && a.at_ms > since
            {
                newest = newest.max(a.at_ms);
                let _ = tx.send(Heard::Access(a));
            }
        };
        let gateway = gateway_name(&s.id);
        if let Some(c) = self.conn.as_mut() {
            let never = CancellationToken::new();
            let reading = api::read(c, &gateway, read_since(backend, since), &never, &mut on_line);
            match tokio::time::timeout(READ_TIMEOUT, reading).await {
                Ok(Ok(())) => self.answered = true,
                Ok(Err(e)) => self.failed(backend, s, &e),
                Err(_) => {}
            }
        }
        if self.conn.is_none() {
            let args = read_args(backend, s, since);
            let reading = stream_lines(&backend.exe, &args, CancellationToken::new(), |signal| {
                if let Signal::Line { text, .. } = signal {
                    on_line(&text);
                }
            });
            // Dropping the read on its timeout ends the command.
            let _ = tokio::time::timeout(READ_TIMEOUT, reading).await;
        }
        newest
    }

    /// One reading of the sandbox's use: through the API, measured against the reading before (a
    /// first one is read again a moment later), or through the engine's `stats`.
    async fn sample(&mut self, backend: &Backend, s: &Sandbox, tx: &UnboundedSender<Heard>) {
        let name = container_name(&s.id);
        for _ in 0..2 {
            let Some(c) = self.conn.as_mut() else { break };
            match api::stats(c, &name).await {
                Ok(stats) if stats.is_empty() => return,
                Ok(stats) => {
                    self.answered = true;
                    let at_ms = now_ms();
                    let (used, counters) = stats.read(at_ms, self.before.as_ref());
                    self.before = Some(counters);
                    let Some(cpu_pct) = used.cpu_pct else {
                        tokio::time::sleep(SECOND_READING).await;
                        continue;
                    };
                    let _ = tx.send(Heard::Sample(Event::Sample {
                        at_ms,
                        cpu_pct,
                        memory_bytes: used.memory_bytes,
                        memory_limit_bytes: used.memory_limit_bytes,
                        pids: used.pids,
                        net_in_bytes: used.net_in_bytes,
                        net_out_bytes: used.net_out_bytes,
                    }));
                    return;
                }
                Err(e) => self.failed(backend, s, &e),
            }
            if self.conn.is_some() {
                return;
            }
        }
        if self.conn.is_none() {
            sample_once(backend, s, tx).await;
        }
    }
}

/// How an MCP server's recorder paces its reads of the gateway's log.
#[derive(Clone, Copy, Debug)]
struct Pace {
    /// After a call, how long it waits to read, so a burst's calls are read together.
    settle: Duration,
    /// The least time from one read to the next while calls keep coming.
    every: Duration,
}

const PACE: Pace = Pace { settle: USED_SETTLE, every: READ_EVERY };

/// When an MCP server's recorder reads next: `settle` after the server's last call, at most every
/// `every` while calls keep coming, and once after they stop.
struct Paced {
    pace: Pace,
    /// When the last read began.
    last: Option<Instant>,
    /// A read is still owed to a call made too close to the last read, or after it began.
    owed: bool,
}

impl Paced {
    fn new(pace: Pace) -> Self {
        Paced { pace, last: None, owed: false }
    }

    /// Waits until the next read is due: after a call, or at once when the recording stops.
    async fn next(&mut self, used: &Used, token: &CancellationToken) {
        let stopping = if self.owed {
            token.is_cancelled()
        } else {
            tokio::select! {
                _ = token.cancelled() => true,
                _ = used.wake.notified() => false,
            }
        };
        if !stopping {
            let call = used.last();
            let due = (call + self.pace.settle).max(self.last.map_or(call, |at| at + self.pace.every));
            tokio::select! {
                _ = token.cancelled() => {}
                _ = tokio::time::sleep_until(due.into()) => {}
            }
        }
        self.last = Some(Instant::now());
    }

    /// After a read: calls made `settle` before it began are in it, and a later one is owed another.
    async fn read(&mut self, used: &Used) {
        used.clear().await;
        self.owed = self.last.is_some_and(|began| used.last() + self.pace.settle > began);
    }
}

/// An MCP server's sandbox, recorded without a follower: the gateway sees each call and tells the
/// recorder (`used`), which reads what the egress gateway logged a moment later: once for a burst
/// of calls, at most every 10 seconds while they keep coming and once after they stop. It samples
/// at most every 2 minutes. When the server stops, it reads once more. An idle server costs
/// nothing, where a follower and samples would cost a connection or a process each, the whole time
/// it runs.
async fn record_when_used(backend: Backend, s: Sandbox, since_ms: u64, way: Option<api::Way>, tx: UnboundedSender<Heard>, token: CancellationToken) {
    let used = used_signal(&s.id);
    let mut reader = Reader::new(way);
    let mut since = since_ms;
    let mut sampled: Option<Instant> = None;
    let mut paced = Paced::new(PACE);
    loop {
        paced.next(&used, &token).await;
        if matches!(s.network, Network::Allow { .. }) {
            since = reader.read_gateway(&backend, &s, since, &tx).await;
        }
        if token.is_cancelled() {
            return;
        }
        if sampled.is_none_or(|at| at.elapsed() >= SERVER_SAMPLE_EVERY) {
            sampled = Some(Instant::now());
            reader.sample(&backend, &s, &tx).await;
        }
        paced.read(&used).await;
    }
}

/// Where a recording's batches go: the data folder, and the window when there is one.
pub trait Sink: Send + 'static {
    fn batch(&mut self, sandbox: &str, events: &[Event]);

    /// The sandbox as it's saved now, whose list may have grown since the recording began.
    fn current(&self, _id: &str) -> Option<Sandbox> {
        None
    }
}

pub struct ToDisk {
    pub dir: PathBuf,
}

impl Sink for ToDisk {
    fn batch(&mut self, sandbox: &str, events: &[Event]) {
        if let Err(e) = flight::append(&self.dir, sandbox, events) {
            crate::telemetry::warn("record a sandbox", sandbox, &format!("Couldn't write the flight record: {e}"));
        }
        emit(EVENT_FLIGHT, FlightBatch { sandbox: sandbox.to_string(), events: events.to_vec() });
    }

    fn current(&self, id: &str) -> Option<Sandbox> {
        load(&self.dir).into_iter().find(|s| s.id == id)
    }
}

/// Handles one batch: writes its events and answers what its requests changed. Returns hosts that
/// were allowed once and used, whose allowance ends now.
fn handle(s: &Sandbox, accesses: Vec<Access>, files: &mut HashMap<String, FileBatch>, samples: Vec<Event>, sink: &mut dyn Sink) -> Vec<String> {
    let now = now_ms();
    let mut events: Vec<Event> = Vec::with_capacity(accesses.len() + samples.len() + files.len());
    let mut used = Vec::new();
    let mut raised = Vec::new();
    let mut changed = false;
    {
        let mut rt = RUNTIME.lock_safe();
        for a in &accesses {
            let outcome = on_access(&mut rt, s, a);
            changed |= outcome.changed;
            raised.extend(outcome.raised);
            used.extend(outcome.used);
        }
    }
    events.extend(accesses.into_iter().map(|a| Event::Egress {
        at_ms: a.at_ms,
        host: a.host,
        port: a.port,
        method: a.method,
        allowed: a.allowed,
        status: a.status,
        bytes: a.bytes,
        duration_ms: a.duration_ms,
    }));
    for (folder, batch) in files.drain() {
        events.extend(batch.event(&folder, now));
    }
    events.extend(samples);
    events.sort_by_key(Event::at_ms);
    if !events.is_empty() {
        sink.batch(&s.id, &events);
    }
    if changed {
        let first = raised.first().cloned();
        changed_requests(first);
    }
    used
}

/// What a recording follows the sandbox through: its engine (the gateway's log and `stats`), or its
/// microVM (the proxy's requests and the VM's process, both in Quayside, so no command runs).
#[derive(Clone)]
pub enum Follow {
    Engine(Backend),
    MicroVm,
}

impl Follow {
    async fn reload(&self, s: &Sandbox, extra: &[String]) {
        match self {
            Follow::Engine(backend) => drop(reload_gateway(backend, s, extra).await),
            Follow::MicroVm => microvm::reload(s, extra),
        }
    }
}

/// Hands the microVM proxy's requests to the recording.
async fn follow_proxy(mut accesses: UnboundedReceiver<Access>, tx: UnboundedSender<Heard>, token: CancellationToken) {
    loop {
        tokio::select! {
            access = accesses.recv() => match access {
                Some(a) => { let _ = tx.send(Heard::Access(a)); }
                None => return,
            },
            () = token.cancelled() => return,
        }
    }
}

/// Samples a microVM's process: no engine command, a few system calls.
async fn sample_vm(s: Sandbox, tx: UnboundedSender<Heard>, token: CancellationToken) {
    let limit = microvm::memory_mb(&s.limits) << 20;
    let mut every = tokio::time::interval(SAMPLE_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = token.cancelled() => return,
            _ = every.tick() => {}
        }
        if let Some(sample) = microvm::sample(&s.id, limit) {
            let _ = tx.send(Heard::Sample(sample));
        }
    }
}

/// Records a running sandbox until `token` is cancelled: its gateway's log, its folders and its use.
#[cfg(test)]
pub async fn record(backend: Backend, s: Sandbox, since_ms: u64, sink: impl Sink, token: CancellationToken) {
    record_on(Follow::Engine(backend), s, since_ms, sink, token).await;
}

/// Records a sandbox through whatever runs it.
pub async fn record_on(follow: Follow, s: Sandbox, since_ms: u64, mut sink: impl Sink, token: CancellationToken) {
    let (tx, mut rx): (UnboundedSender<Heard>, UnboundedReceiver<Heard>) = unbounded_channel();
    let mut tasks = Vec::new();
    let local = match &follow {
        Follow::Engine(backend) => {
            THROUGH_COMMANDS.lock_safe().remove(&s.id);
            let way = tokio::select! {
                _ = token.cancelled() => return,
                way = api::way(backend) => way,
            };
            let way = way.map_err(|e| fall_back(backend, &s, &e.to_string())).ok();
            if s.serves.is_some() {
                let way = without_a_process(backend, way);
                tasks.push(tokio::spawn(record_when_used(backend.clone(), s.clone(), since_ms, way, tx.clone(), token.clone())));
            } else {
                if matches!(s.network, Network::Allow { .. }) {
                    tasks.push(tokio::spawn(follow_gateway(backend.clone(), s.clone(), since_ms, way.clone(), tx.clone(), token.clone())));
                }
                tasks.push(tokio::spawn(sample(backend.clone(), s.clone(), way, tx.clone(), token.clone())));
            }
            backend.remote().is_none()
        }
        Follow::MicroVm => {
            if let Some(accesses) = microvm::take_accesses(&s.id) {
                tasks.push(tokio::spawn(follow_proxy(accesses, tx.clone(), token.clone())));
            }
            tasks.push(tokio::spawn(sample_vm(s.clone(), tx.clone(), token.clone())));
            true
        }
    };
    let _watchers = if local { watch_folders(&s, &tx) } else { Vec::new() };
    drop(tx);
    let (mut accesses, mut files, mut samples): (Vec<Access>, HashMap<String, FileBatch>, Vec<Event>) = (Vec::new(), HashMap::new(), Vec::new());
    let mut due: Option<tokio::time::Instant> = None;
    let mut expiry = tokio::time::interval(Duration::from_secs(5));
    expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let flush_at = due;
        tokio::select! {
            _ = token.cancelled() => break,
            heard = rx.recv() => {
                let Some(heard) = heard else { break };
                match heard {
                    Heard::Access(a) => accesses.push(a),
                    Heard::File { folder, path, kind } => files.entry(folder).or_default().add(path, kind),
                    Heard::Sample(e) => samples.push(e),
                }
                due.get_or_insert_with(|| tokio::time::Instant::now() + BATCH);
            }
            _ = async { tokio::time::sleep_until(flush_at.unwrap_or_else(tokio::time::Instant::now)).await }, if flush_at.is_some() => {
                due = None;
                let used = handle(&s, std::mem::take(&mut accesses), &mut files, std::mem::take(&mut samples), &mut sink);
                if !used.is_empty() {
                    let now = sink.current(&s.id).unwrap_or_else(|| s.clone());
                    follow.reload(&now, &allowed_once(&s.id)).await;
                }
            }
            _ = expiry.tick() => {
                let expired = expire(&mut RUNTIME.lock_safe(), now_ms());
                if expired.contains(&s.id) {
                    let now = sink.current(&s.id).unwrap_or_else(|| s.clone());
                    follow.reload(&now, &allowed_once(&s.id)).await;
                    changed_requests(None);
                }
            }
        }
    }
    // The followers see the same token: a moment lets them end and reap their processes, and an
    // MCP server's reader take what its gateway logged last, which can take a read's time.
    let grace = if s.serves.is_some() { READ_TIMEOUT + Duration::from_secs(5) } else { Duration::from_secs(5) };
    for mut task in tasks {
        if tokio::time::timeout(grace, &mut task).await.is_err() {
            task.abort();
        }
    }
    while let Ok(heard) = rx.try_recv() {
        match heard {
            Heard::Access(a) => accesses.push(a),
            Heard::File { folder, path, kind } => files.entry(folder).or_default().add(path, kind),
            Heard::Sample(e) => samples.push(e),
        }
    }
    if !accesses.is_empty() || !files.is_empty() || !samples.is_empty() {
        handle(&s, accesses, &mut files, samples, &mut sink);
    }
}

// ───────────── Which sandboxes are followed ─────────────

/// Whether a sandbox's recorder is following it now.
pub fn recording(id: &str) -> bool {
    RUNTIME.lock_safe().recordings.contains_key(id)
}

/// A sandbox started, stopped or changed: work out what to follow once things settle.
pub fn changed() {
    if APP.get().is_none() {
        return;
    }
    let generation = PENDING.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        if PENDING.load(Ordering::SeqCst) == generation {
            reconcile().await;
        }
    });
}

/// Engine events for a sandbox's containers: one starting, stopping or going away.
pub fn on_engine_event(event: &EngineEvent) {
    if event.object_type != "container" || !event.name.as_deref().is_some_and(|n| n.starts_with("quayside-sbx-")) {
        return;
    }
    let verb = event.action.split([':', ' ']).next().unwrap_or_default().to_ascii_lowercase();
    if matches!(verb.as_str(), "start" | "die" | "stop" | "kill" | "destroy" | "remove" | "restart") {
        changed();
    }
}

/// An engine's event stream connected: Quayside started, or switched engines.
pub fn on_connected() {
    changed();
}

/// The sandbox was deleted: its requests and allowances go with it.
pub fn forget(id: &str) {
    THROUGH_COMMANDS.lock_safe().remove(id);
    USED.lock_safe().remove(id);
    let mut rt = RUNTIME.lock_safe();
    if let Some(r) = rt.recordings.remove(id) {
        r.token.cancel();
    }
    rt.requests.retain(|r| r.sandbox != id);
    rt.denied.remove(id);
    rt.once.remove(id);
}

/// Quayside is closing: every recording stops.
pub fn shut_down() {
    let mut rt = RUNTIME.lock_safe();
    for r in rt.recordings.values() {
        r.token.cancel();
    }
    rt.recordings.clear();
}

fn last_egress(dir: &Path, id: &str) -> u64 {
    flight::read(dir, id).iter().rev().find_map(|e| if let Event::Egress { at_ms, .. } = e { Some(*at_ms) } else { None }).unwrap_or(0)
}

/// The saved sandboxes running on the engine in use, or None when its containers couldn't be read
/// and its recordings stay as they are. An engine none of them is on isn't asked at all.
async fn running_on(backend: Option<&Backend>, saved: &[Sandbox]) -> Option<Vec<Sandbox>> {
    let Some(b) = backend else { return Some(Vec::new()) };
    let here: Vec<&Sandbox> = saved.iter().filter(|s| !s.is_microvm() && s.engine == b.kind).collect();
    if here.is_empty() {
        return Some(Vec::new());
    }
    let containers = b.containers().await.ok()?;
    Some(here.into_iter().filter(|s| containers.iter().any(|c| c.name == container_name(&s.id) && c.state == ContainerState::Running)).cloned().collect())
}

async fn reconcile() {
    let Some(app) = APP.get() else { return };
    let Some(state) = app.try_state::<AppState>() else { return };
    let backend = state.active().and_then(|a| state.backend_for(a.kind).ok());
    let dir = state.data_dir();
    let saved = load(&dir);
    // A microVM runs whichever engine Quayside uses, or none.
    let vms: Vec<Sandbox> = saved.iter().filter(|s| s.is_microvm() && microvm::running(&s.id)).cloned().collect();
    let on_engine = running_on(backend.as_ref(), &saved).await;
    let mut start = Vec::new();
    {
        let mut rt = RUNTIME.lock_safe();
        let kind = backend.as_ref().map(|b| b.kind);
        if rt.engine != kind {
            let ended: Vec<String> = rt.recordings.iter().filter(|(_, r)| !r.vm).map(|(id, _)| id.clone()).collect();
            for id in ended {
                if let Some(r) = rt.recordings.remove(&id) {
                    r.token.cancel();
                }
            }
            rt.engine = kind;
        }
        let mut running: Vec<(Sandbox, bool)> = vms.into_iter().map(|s| (s, true)).collect();
        running.extend(on_engine.iter().flatten().cloned().map(|s| (s, false)));
        let ids: HashSet<String> = running.iter().map(|(s, _)| s.id.clone()).collect();
        let stopped: Vec<String> =
            rt.recordings.iter().filter(|(id, r)| !ids.contains(*id) && (r.vm || on_engine.is_some())).map(|(id, _)| id.clone()).collect();
        for id in stopped {
            if let Some(r) = rt.recordings.remove(&id) {
                r.token.cancel();
            }
            // A stopped sandbox starts over: what you denied is asked again, and allowances end.
            rt.denied.remove(&id);
            rt.once.remove(&id);
            rt.requests.retain(|r| r.sandbox != id);
        }
        for (s, vm) in running {
            if !rt.recordings.contains_key(&s.id) {
                let token = CancellationToken::new();
                let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
                rt.recordings.insert(s.id.clone(), Recording { token: token.clone(), serial, vm });
                start.push((s, token, serial, vm));
            }
        }
    }
    for (s, token, serial, vm) in start {
        let follow = match (&backend, vm) {
            (_, true) => Follow::MicroVm,
            (Some(b), false) => Follow::Engine(b.clone()),
            (None, false) => continue,
        };
        let dir = dir.clone();
        tauri::async_runtime::spawn(async move {
            let since = tokio::task::spawn_blocking({
                let (dir, id) = (dir.clone(), s.id.clone());
                move || last_egress(&dir, &id)
            })
            .await
            .unwrap_or(0);
            let id = s.id.clone();
            record_on(follow, s, since, ToDisk { dir }, token).await;
            let mut rt = RUNTIME.lock_safe();
            if rt.recordings.get(&id).is_some_and(|r| r.serial == serial) {
                rt.recordings.remove(&id);
            }
        });
    }
    changed_requests(None);
}

/// How long a batch of `lines` access log lines takes to read, parse and handle, for the bench and
/// the CPU budget's test.
pub fn handle_lines(s: &Sandbox, lines: &[String], sink: &mut dyn Sink) -> Duration {
    let started = Instant::now();
    let accesses: Vec<Access> = lines.iter().filter_map(|l| egress::parse_access(l)).collect();
    handle(s, accesses, &mut HashMap::new(), Vec::new(), sink);
    started.elapsed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::tests::sample as sandbox;

    fn access(host: &str, allowed: bool, at_ms: u64) -> Access {
        Access {
            at_ms,
            duration_ms: 0,
            allowed,
            status: if allowed { 200 } else { 403 },
            bytes: 10,
            method: "CONNECT".into(),
            host: host.into(),
            port: Some(443),
        }
    }

    fn open() -> Sandbox {
        Sandbox { network: Network::Allow { hosts: vec!["github.com".into(), "*.npmjs.org".into()] }, ..sandbox() }
    }

    #[tokio::test]
    async fn an_engine_no_saved_sandbox_is_on_isnt_asked_for_its_containers() {
        use crate::engine::model::EngineKind;
        // Asking a program that isn't there for its containers fails, which reads as None.
        let docker = Backend { kind: EngineKind::Docker, exe: "quayside-no-such-engine".into(), prefix: Vec::new() };
        let on_podman = Sandbox { engine: EngineKind::Podman, ..sandbox() };
        assert_eq!(running_on(Some(&docker), &[on_podman]).await.map(|l| l.len()), Some(0), "selecting Docker Engine lists nothing for Podman's sandboxes");
        assert_eq!(running_on(Some(&docker), &[]).await.map(|l| l.len()), Some(0));
        assert_eq!(running_on(None, &[open()]).await.map(|l| l.len()), Some(0));
        let on_docker = Sandbox { engine: EngineKind::Docker, ..sandbox() };
        assert!(running_on(Some(&docker), &[on_docker]).await.is_none(), "a sandbox on the engine needs its containers");
    }

    #[test]
    fn a_refused_host_becomes_one_request_and_listed_hosts_never_do() {
        let (mut rt, s) = (Runtime::default(), open());
        let first = on_access(&mut rt, &s, &access("pypi.org", false, 10));
        let raised = first.raised.expect("a new host raises a request");
        assert_eq!((raised.host.as_str(), raised.count, raised.state), ("pypi.org", 1, RequestState::Waiting));
        let again = on_access(&mut rt, &s, &access("pypi.org", false, 20));
        assert!(again.raised.is_none() && again.changed, "the same host counts, without a second notification");
        assert_eq!((rt.requests[0].count, rt.requests[0].last_ms), (2, 20));
        assert_eq!(on_access(&mut rt, &s, &access("github.com", false, 30)), Outcome::default(), "a listed host on another port isn't a request");
        assert_eq!(on_access(&mut rt, &s, &access("registry.npmjs.org", true, 40)), Outcome::default());
        rt.denied.entry(s.id.clone()).or_default().insert("evil.example".into());
        assert_eq!(on_access(&mut rt, &s, &access("evil.example", false, 50)), Outcome::default(), "a host you denied isn't asked about again");
        assert_eq!(rt.requests.len(), 1);
    }

    #[test]
    fn allow_once_ends_with_the_next_request_or_its_time() {
        let (mut rt, s) = (Runtime::default(), open());
        on_access(&mut rt, &s, &access("pypi.org", false, 10));
        rt.once.entry(s.id.clone()).or_default().insert("pypi.org".into(), 1_000);
        rt.requests[0].state = RequestState::AllowedOnce;
        rt.requests[0].until_ms = Some(1_000);
        let used = on_access(&mut rt, &s, &access("pypi.org", true, 20));
        assert_eq!(used.used.as_deref(), Some("pypi.org"), "the first request through uses it");
        assert!(rt.requests.is_empty() && rt.once[&s.id].is_empty());
        assert!(on_access(&mut rt, &s, &access("pypi.org", false, 30)).raised.is_some(), "after that it's refused and asked about again");

        rt.once.entry(s.id.clone()).or_default().insert("files.pythonhosted.org".into(), 500);
        rt.requests[0].state = RequestState::AllowedOnce;
        rt.requests[0].until_ms = Some(500);
        assert!(expire(&mut rt, 400).is_empty());
        assert_eq!(expire(&mut rt, 600), vec![s.id.clone()], "an unused allowance runs out");
        assert!(rt.requests.is_empty());
    }

    #[test]
    fn file_changes_count_each_path_once_per_batch() {
        let mut batch = FileBatch::default();
        batch.add("src/app.ts".into(), FileChange::Changed);
        batch.add("src/app.ts".into(), FileChange::Changed);
        batch.add("new.txt".into(), FileChange::Created);
        batch.add("new.txt".into(), FileChange::Changed);
        batch.add("old.txt".into(), FileChange::Changed);
        batch.add("old.txt".into(), FileChange::Removed);
        let Some(Event::Files { created, changed, removed, paths, folder, .. }) = batch.event("/workspace", 1) else { panic!("a batch with changes") };
        assert_eq!((created, changed, removed), (1, 1, 1));
        assert_eq!(paths, ["new.txt", "old.txt", "src/app.ts"]);
        assert_eq!(folder, "/workspace");
        assert!(FileBatch::default().event("/w", 1).is_none());
        let root = std::env::temp_dir();
        assert_eq!(relative(&root, &root.join("a").join("b.txt")).as_deref(), Some("a/b.txt"));
        assert_eq!(relative(&root, &root), None);
    }

    struct Collect(Vec<Event>);
    impl Sink for Collect {
        fn batch(&mut self, _: &str, events: &[Event]) {
            self.0.extend_from_slice(events);
        }
    }

    #[test]
    fn a_batch_writes_requests_in_order_and_raises_new_hosts() {
        let s = Sandbox { id: "batch001".into(), ..open() };
        let lines: Vec<String> = [
            "1798491581.784      0 172.20.0.3 TCP_DENIED/403 1559 CONNECT pypi.org:443 - HIER_NONE/- text/html",
            "2026/12/28 20:59:46| Accepting HTTP Socket connections",
            "1798491579.062    334 172.20.0.3 TCP_TUNNEL/200 5415 CONNECT github.com:443 - HIER_DIRECT/1.2.3.4 -",
        ]
        .map(String::from)
        .to_vec();
        let mut sink = Collect(Vec::new());
        handle_lines(&s, &lines, &mut sink);
        assert_eq!(sink.0.len(), 2, "only access log lines become events");
        assert!(matches!(&sink.0[0], Event::Egress { host, allowed: true, .. } if host == "github.com"), "oldest first");
        assert!(requests().iter().any(|r| r.sandbox == "batch001" && r.host == "pypi.org"));
        forget("batch001");
        assert!(!requests().iter().any(|r| r.sandbox == "batch001"));
    }

    #[test]
    fn the_gateway_is_followed_from_the_last_request_recorded() {
        let s = open();
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        assert_eq!(follow_args(&backend, &s, 1_798_491_581_784), ["logs", "--follow", "--since", "1798491581", &gateway_name(&s.id)]);
        let apple = Backend { kind: EngineKind::Apple, exe: "docker".into(), prefix: Vec::new() };
        assert!(!follow_args(&apple, &s, 5).contains(&"--since".to_string()));
    }

    /// An engine that logs each command it's given to `calls.txt` in `dir`, and answers `logs`
    /// with one request through the gateway.
    fn engine_that_counts(dir: &Path) -> Backend {
        const LINE: &str = "1798491579.062    334 172.20.0.3 TCP_TUNNEL/200 5415 CONNECT registry.npmjs.org:443 - HIER_DIRECT/1.2.3.4 -";
        let calls = dir.join("calls.txt");
        if cfg!(windows) {
            let script = dir.join("engine.cmd");
            std::fs::write(&script, format!("@echo off\r\necho %*>> \"{}\"\r\nif \"%1\"==\"logs\" echo {LINE}\r\n", calls.display())).unwrap();
            Backend { kind: EngineKind::Docker, exe: "cmd".into(), prefix: vec!["/c".into(), script.display().to_string()] }
        } else {
            let script = dir.join("engine.sh");
            std::fs::write(&script, format!("echo \"$*\" >> '{}'\nif [ \"$1\" = logs ]; then echo '{LINE}'; fi\n", calls.display())).unwrap();
            Backend { kind: EngineKind::Docker, exe: "sh".into(), prefix: vec![script.display().to_string()] }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_mcp_servers_sandbox_is_read_after_it_was_used_and_never_followed() {
        let dir = std::env::temp_dir().join(format!("quayside-recorder-used-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let backend = engine_that_counts(&dir);
        let s = Sandbox {
            id: "srvused1".into(),
            shares: Vec::new(),
            serves: Some(super::super::Serves { server: "5c1d9e02".into(), entrypoint: None, args: Vec::new(), plain: None }),
            ..open()
        };
        let calls = || std::fs::read_to_string(dir.join("calls.txt")).unwrap_or_default();
        let (tx, mut rx) = unbounded_channel();
        let token = CancellationToken::new();
        // No way to the engine's API, as on WSL Containers: the engine's commands read.
        let recording = tokio::spawn(record_when_used(backend, s.clone(), 0, None, tx, token.clone()));

        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(calls(), "", "nothing runs while the server is idle");

        used(&s.id);
        let mut heard = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !heard.iter().any(|h| matches!(h, Heard::Access(a) if a.host == "registry.npmjs.org")) || !calls().contains("stats") {
            assert!(Instant::now() < deadline, "the request reaches the record after a call, with a sample; the engine was asked: {}", calls());
            if let Ok(Some(h)) = tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
                heard.push(h);
            }
        }
        let asked = calls();
        assert_eq!(asked.lines().filter(|l| l.starts_with("logs")).count(), 1, "{asked}");
        assert!(!asked.contains("--follow"), "{asked}");
        assert_eq!(asked.lines().filter(|l| l.starts_with("stats")).count(), 1, "one sample with the read: {asked}");

        token.cancel();
        recording.await.unwrap();
        while let Ok(h) = rx.try_recv() {
            heard.push(h);
        }
        let asked = calls();
        assert_eq!(asked.lines().filter(|l| l.starts_with("logs")).count(), 2, "it reads once more as the server stops: {asked}");
        assert_eq!(heard.iter().filter(|h| matches!(h, Heard::Access(_))).count(), 1, "and hears each request once");
        forget(&s.id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E9: an agent calling tools without a break has the gateway's log read at most every `every`
    /// and once after the calls stop, rather than a moment after each call. The reads here only
    /// note when they began, so the schedule is what's measured, not how long a read took.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_burst_of_calls_reads_the_gateways_log_at_most_every_ten_seconds() {
        // The app's pace, 30 times faster: a read 50 ms after a call, and at most one in 300 ms.
        let pace = Pace { settle: Duration::from_millis(50), every: Duration::from_millis(300) };
        let used = std::sync::Arc::new(Used::default());
        let token = CancellationToken::new();
        let began = std::sync::Arc::new(Mutex::new(Vec::new()));
        let recorder = {
            let (used, token, began) = (used.clone(), token.clone(), began.clone());
            tokio::spawn(async move {
                let mut paced = Paced::new(pace);
                loop {
                    paced.next(&used, &token).await;
                    if token.is_cancelled() {
                        return;
                    }
                    began.lock_safe().extend(paced.last);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    paced.read(&used).await;
                }
            })
        };

        // A call every 20 ms for 1.5 seconds: 75 calls.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(1_500) {
            used.mark();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let last_call = used.last();
        tokio::time::sleep(Duration::from_secs(1)).await;
        token.cancel();
        recorder.await.unwrap();

        let reads = began.lock_safe().clone();
        let gaps: Vec<Duration> = reads.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|gap| *gap >= pace.every), "at most one read in each 300 ms: {gaps:?}");
        assert!((2..=7).contains(&reads.len()), "{} reads for 75 calls over 1.5 s", reads.len());
        let after = reads.iter().filter(|at| **at >= last_call + pace.settle).count();
        assert_eq!(after, 1, "one read after the calls stop, with time for the last call's requests to be logged: {gaps:?}");
    }
}
