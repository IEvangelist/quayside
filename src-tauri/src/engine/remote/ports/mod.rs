//! A remote engine's ports on this computer (docs/specs/remote-ports.md; for people,
//! website/content/docs/engines.md#forward-a-port-to-this-computer).
//!
//! Forward to This Computer carries `127.0.0.1:<port>`, and `[::1]:<port>` for browsers that try
//! IPv6 first, to a port a remote engine published on its host. Each forward is one `ssh -N` with a
//! `-L` for each loopback address (`tunnel`), run with the engine's own settings, hidden and
//! watched: when the connection drops, ssh starts again after a pause that doubles up to 30
//! seconds. A forward ends when it's turned off, its container stops, the engine in use changes or
//! Quayside quits. The port here is the host's when it's free, else the next free one (`local`).
//!
//! The engine's own connection can't carry them: `forward` serves the Docker API over `dial-stdio`,
//! which reaches the engine's socket and nothing else, and Podman's commands run one `ssh` each,
//! so a host port through either would need a helper container on the host for every connection.
//! One `ssh` per forward signs in once and then carries every connection through it. It doesn't
//! share the engine's connection on macOS and Linux either: a forward added to a shared connection
//! outlives the `ssh` that asked for it, so ending that `ssh` wouldn't end the forward.
//!
//! Forward This App's Ports keeps an app's published ports forwarded, containers that start later
//! included, until it's turned off: the engine's `forward_apps` in `remote-engines.json`.
//!
//! With no forwards and no app switched on, nothing runs: no process, no timer, no connection.
//! While there are, one task follows the engine's events, so a container that stops takes its
//! forwards with it and one that starts in a switched-on app gets its own. An event only says when
//! to look: once they settle, the containers are read and the forwards settled against them,
//! because an engine can deliver a stop after the container is running again (Podman reads its
//! events from a file). The window's container lists (`saw`) settle anything an event missed,
//! without asking the engine again.

pub mod commands;
pub mod local;
pub mod tunnel;

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    future::Future,
    net::Ipv4Addr,
    pin::Pin,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{broadcast::error::RecvError, watch},
};
use tokio_util::sync::CancellationToken;

use self::{
    local::Moved,
    tunnel::{End, Step},
};
use super::{RemoteEngine, RemoteRef, ssh::Target};
use crate::{
    endpoints::{Endpoint, Phase, Protocol, Target as EndpointTarget},
    engine::{
        Backend, cli,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineEvent},
    },
    locks::LockExt,
    state::AppState,
};

/// Sent to the window with the whole `Overview` whenever a forward starts, changes or ends.
pub const EVENT: &str = "remote-ports://changed";
/// How long ssh may take to sign in and open its listeners.
const READY: Duration = Duration::from_secs(30);
/// How long Forward to This Computer waits for its forwards to listen or fail before answering.
pub const SETTLE: Duration = Duration::from_secs(40);
/// Container events settle this long before the containers are read, so an app's start reads once.
const QUIET: Duration = Duration::from_millis(400);
/// A forward that kept listening this long starts its next pause from the shortest again.
const STEADY: Duration = Duration::from_secs(30);
/// How many ports a forward tries when the one it picked is taken by the time ssh opens it.
const PORT_TRIES: u32 = 8;
/// The most forwards at once; far more than anyone opens.
pub const MAX_FORWARDS: usize = 256;
/// Container events after which its ports aren't published anymore.
const STOPS: [&str; 6] = ["die", "died", "stop", "destroy", "remove", "cleanup"];
/// Container events after which an app's container may publish ports.
const STARTS: [&str; 3] = ["start", "restart", "unpause"];

// ───────────── What the window, the command line and local domains read ─────────────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ForwardState {
    /// ssh is signing in and opening the listeners.
    Starting,
    Listening,
    /// The connection dropped; ssh starts again after `retry_ms`.
    Reconnecting {
        attempt: u32,
        retry_ms: u64,
    },
    /// It won't start again by itself: `problem` says what to fix, then Try Again.
    Failed,
}

/// Why a forward isn't working, or what it found on the host, and what to do about it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// `refused`, `nothingListens`, `unreachable`, `noPort`, `sshConfig`, `timedOut`, `ssh`, or
    /// ssh's own reasons (`denied`, `hostKeyUnknown`, `refused`…) as `ssh::Failure::code` names them.
    pub code: String,
    pub message: String,
    pub fix: Option<String>,
}

impl Problem {
    fn new(code: &str, message: impl Into<String>, fix: Option<String>) -> Problem {
        Problem { code: code.into(), message: message.into(), fix }
    }

    /// The error a command answers with.
    pub fn error(&self) -> EngineError {
        EngineError::Command { message: self.message.clone(), detail: self.fix.clone() }
    }
}

/// One published port of a remote engine's container, forwarded to this computer.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    /// `<container ID, 12 digits>:<container port>`, stable while the container lives.
    pub id: String,
    /// The remote engine's id.
    pub engine: String,
    pub container_id: String,
    pub container: String,
    pub app: Option<String>,
    pub service: Option<String>,
    pub container_port: u16,
    /// Where the engine published it on its host, as the engine reported it.
    pub host_ip: Option<String>,
    pub host_port: u16,
    /// The host as a browser reaches it, for `build-box:8080`.
    pub host: String,
    /// The port here, or 0 before one is picked.
    pub local_port: u16,
    /// Why `local_port` isn't `host_port`.
    pub moved: Option<Moved>,
    /// It listens on `[::1]` as well as `127.0.0.1`.
    pub ipv6: bool,
    pub state: ForwardState,
    pub problem: Option<Problem>,
    /// Kept by Forward This App's Ports, rather than turned on alone.
    pub by_app: bool,
    pub started_ms: u64,
    /// How many times ssh started again after the connection dropped.
    pub restarts: u32,
    /// How long the last start took to listen, in milliseconds.
    pub ready_ms: Option<u64>,
}

/// The forwards of the remote engine in use.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// The remote engine in use, while one is.
    pub engine: Option<RemoteRef>,
    pub forwards: Vec<Forward>,
    /// Apps whose ports it keeps forwarded.
    pub apps: Vec<String>,
}

/// What one forward carries: one published TCP port of one container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub container_id: String,
    pub container: String,
    pub app: Option<String>,
    pub service: Option<String>,
    pub container_port: u16,
    pub host_ip: Option<String>,
    pub host_port: u16,
    /// Where the host's side connects: `127.0.0.1:8080`.
    pub remote: String,
}

impl Spec {
    pub fn id(&self) -> String {
        forward_id(&self.container_id, self.container_port)
    }
}

fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

pub fn forward_id(container_id: &str, container_port: u16) -> String {
    format!("{}:{container_port}", short(container_id))
}

/// Whether two IDs name one container: engines give full IDs in one place and short ones in another.
pub fn same_container(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

/// Whether `list` has `f`'s container still publishing its port where the forward reaches it. One
/// started again on another port needs a forward of its own. A paused or restarting container that
/// lists no ports keeps its forward.
fn still_published(list: &[Container], f: &Forward) -> bool {
    list.iter().any(|c| {
        if !same_container(&c.id, &f.container_id) {
            return false;
        }
        let published = specs(c, Some(f.container_port));
        let same_port = published.iter().any(|s| s.host_port == f.host_port);
        match c.state {
            ContainerState::Running => same_port,
            ContainerState::Paused | ContainerState::Restarting => same_port || published.is_empty(),
            _ => false,
        }
    })
}

/// A container's published TCP ports as forwards would carry them, one per container port (an
/// engine lists one binding per address family; the IPv4 one is kept). `only` keeps one port.
pub fn specs(c: &Container, only: Option<u16>) -> Vec<Spec> {
    let mut out: Vec<Spec> = Vec::new();
    for p in &c.ports {
        let Some(host_port) = p.host_port.filter(|p| *p != 0) else { continue };
        if Protocol::parse(&p.protocol) != Some(Protocol::Tcp) || only.is_some_and(|o| o != p.container_port) {
            continue;
        }
        let Some(remote) = tunnel::remote_address(p.host_ip.as_deref(), host_port) else { continue };
        let spec = Spec {
            container_id: c.id.clone(),
            container: c.name.clone(),
            app: c.compose_project.clone().filter(|a| !a.is_empty()),
            service: c.compose_service.clone().filter(|s| !s.is_empty()),
            container_port: p.container_port,
            host_ip: p.host_ip.clone(),
            host_port,
            remote,
        };
        match out.iter_mut().find(|s| s.container_port == spec.container_port) {
            Some(kept) if kept.remote.starts_with('[') && !spec.remote.starts_with('[') => *kept = spec,
            Some(_) => {}
            None => out.push(spec),
        }
    }
    out
}

fn now_ms() -> u64 {
    crate::engine::build::now_ms()
}

/// Spawns on the runtime the caller runs on, else on Tauri's.
fn spawn<F: Future<Output = ()> + Send + 'static>(fut: F) {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => drop(handle.spawn(fut)),
        Err(_) => drop(tauri::async_runtime::spawn(fut)),
    }
}

// ───────────── Running forwards ─────────────

/// Where a forward's engine is and how to reach it.
#[derive(Clone, Debug)]
pub struct Session {
    pub engine: RemoteRef,
    pub target: Target,
}

/// One start of a forward's ssh.
pub struct Run {
    pub session: Session,
    pub spec: Spec,
    pub local: u16,
    pub ipv6: bool,
    /// Runs cat on the host beside the forward, which keeps old clients from delaying each
    /// exchange (`tunnel::args`).
    pub with_session: bool,
    pub cancel: CancellationToken,
    pub report: Reporter,
}

/// How one start of a forward's ssh ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    Cancelled,
    /// The port here turned out to be taken, or reserved, as ssh opened it.
    PortTaken(Moved),
    /// `[::1]` isn't on this computer after all.
    NoIpv6,
    /// It can't work until something changes.
    Failed(Problem),
    /// The connection went, after listening for `listened` when it did. Worth trying again.
    Dropped {
        listened: Option<Duration>,
        why: Option<Problem>,
    },
    /// The session's command ended on the host: the account can't run one. Again without.
    SessionEnded,
}

/// Starts a forward's ssh and waits for it to end.
pub type Runner = Arc<dyn Fn(Run) -> Pin<Box<dyn Future<Output = Ended> + Send>> + Send + Sync>;

/// Reads the remote engine's containers, for the events' follower to check what they said.
pub type Lister = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = EngineResult<Vec<Container>>> + Send>> + Send + Sync>;

/// A `Lister` over `backend`.
pub fn lister_of(backend: Backend) -> Lister {
    Arc::new(move || {
        let backend = backend.clone();
        Box::pin(async move { backend.containers().await })
    })
}

/// The pause before ssh starts again: 1 s, doubling to 30 s.
#[derive(Debug, Default)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    pub fn pause(&mut self) -> Duration {
        let secs = (1u64 << self.attempt.min(5)).min(30);
        self.attempt += 1;
        Duration::from_secs(secs)
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }
}

/// What a running forward's ssh tells the registry as it goes.
#[derive(Clone)]
pub struct Reporter {
    forwards: &'static Forwards,
    id: String,
    serial: u64,
}

impl Reporter {
    /// Every listener opened, `took` after ssh started.
    pub fn listening(&self, ipv6: bool, took: Duration) {
        self.forwards.update(&self.id, self.serial, |f| {
            f.state = ForwardState::Listening;
            f.ipv6 = ipv6;
            f.ready_ms = Some(took.as_millis().min(u64::MAX as u128) as u64);
            // A reason it dropped is over; what the host's port answers is found again.
            f.problem = None;
        });
    }

    /// The first connection through it has found what's on the host's port, or given up: what
    /// Forward to This Computer waits for before it answers.
    pub fn knocked(&self) {
        self.forwards.settle(&self.id, self.serial);
    }

    /// What a connection through it found on the host, or None once one got through.
    pub fn found(&self, problem: Option<Problem>) {
        self.forwards.update(&self.id, self.serial, |f| {
            let warning = f.problem.as_ref().is_some_and(|p| p.code == "nothingListens" || p.code == "unreachable");
            if problem.is_some() || warning {
                f.problem = problem;
            }
        });
    }
}

struct Entry {
    forward: Forward,
    serial: u64,
    cancel: CancellationToken,
    /// True once it listens or has failed.
    settled: watch::Sender<bool>,
}

#[derive(Default)]
struct Registry {
    /// The remote engine in use, while one is.
    engine: Option<RemoteRef>,
    apps: Vec<String>,
    entries: Vec<Entry>,
    /// Ports turned off by hand while their app keeps its ports forwarded, as (container ID,
    /// container port): left off until the container stops.
    held_back: HashSet<(String, u16)>,
    follow: Option<CancellationToken>,
    serial: u64,
    /// Engines whose SSH config was checked for forwards of its own.
    config_checked: HashSet<String>,
    /// Reads the engine in use's containers.
    lister: Option<Lister>,
}

/// What one engine event asks of the follower.
enum Notice {
    Nothing,
    ReadAgain,
    Closed,
}

/// Every forward Quayside runs.
pub struct Forwards {
    registry: Mutex<Registry>,
    /// Picking a port and recording it happen one forward at a time, so two never pick one port.
    picking: tokio::sync::Mutex<()>,
    runner: Runner,
    /// Called after every change: the window and local domains hear of it.
    changed: fn(),
}

static FORWARDS: LazyLock<Forwards> = LazyLock::new(|| Forwards::new(ssh_runner(), changed));
static APP: OnceLock<AppHandle> = OnceLock::new();

/// The forwards Quayside runs.
pub fn forwards() -> &'static Forwards {
    &FORWARDS
}

fn remember(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn changed() {
    if let Some(app) = APP.get() {
        let _ = app.emit(EVENT, FORWARDS.overview());
    }
    crate::domains::forwards_changed();
}

impl Forwards {
    pub fn new(runner: Runner, changed: fn()) -> Forwards {
        Forwards { registry: Mutex::new(Registry::default()), picking: tokio::sync::Mutex::const_new(()), runner, changed }
    }

    pub fn overview(&self) -> Overview {
        let r = self.registry.lock_safe();
        Overview { engine: r.engine.clone(), forwards: r.entries.iter().map(|e| e.forward.clone()).collect(), apps: r.apps.clone() }
    }

    /// The forwards of engine `id`.
    pub fn of(&self, id: &str) -> Vec<Forward> {
        let r = self.registry.lock_safe();
        r.entries.iter().filter(|e| e.forward.engine == id).map(|e| e.forward.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<Forward> {
        self.registry.lock_safe().entries.iter().find(|e| e.forward.id == id).map(|e| e.forward.clone())
    }

    /// The engine the forwards are for, and the apps it keeps forwarded.
    pub fn engine(&self) -> (Option<RemoteRef>, Vec<String>) {
        let r = self.registry.lock_safe();
        (r.engine.clone(), r.apps.clone())
    }

    pub fn app_on(&self, app: &str) -> bool {
        self.registry.lock_safe().apps.iter().any(|a| a == app)
    }

    fn update(&'static self, id: &str, serial: u64, change: impl FnOnce(&mut Forward)) {
        let changed = {
            let mut r = self.registry.lock_safe();
            let Some(entry) = r.entries.iter_mut().find(|e| e.serial == serial && e.forward.id == id) else { return };
            let before = entry.forward.clone();
            change(&mut entry.forward);
            if entry.forward.state == ForwardState::Failed {
                entry.settled.send_replace(true);
            }
            entry.forward != before
        };
        if changed {
            (self.changed)();
        }
    }

    /// Makes `engine` the one forwards are for, with the apps it keeps forwarded. Another engine's
    /// forwards stop.
    pub fn set_engine(&'static self, engine: RemoteRef, apps: Vec<String>) {
        let stopped: Vec<Entry> = {
            let mut r = self.registry.lock_safe();
            let other = r.engine.as_ref().is_some_and(|e| e.id != engine.id);
            r.engine = Some(engine);
            r.apps = apps;
            if other {
                r.held_back.clear();
                r.lister = None;
                std::mem::take(&mut r.entries)
            } else {
                Vec::new()
            }
        };
        for entry in &stopped {
            entry.cancel.cancel();
        }
        self.sync_follow();
        (self.changed)();
    }

    pub fn set_apps(&'static self, apps: Vec<String>) {
        self.registry.lock_safe().apps = apps;
        self.sync_follow();
    }

    /// How the events' follower reads the engine in use's containers.
    pub fn set_lister(&self, lister: Lister) {
        self.registry.lock_safe().lister = Some(lister);
    }

    /// Where the forwards' count stands: a container list read after this settles only the
    /// forwards started before it (`reconcile`), since a newer one began from a newer view.
    pub fn mark(&self) -> u64 {
        self.registry.lock_safe().serial
    }

    /// Stops every forward of engine `id`, which isn't in use anymore.
    pub fn engine_gone(&'static self, id: &str) {
        let stopped: Vec<Entry> = {
            let mut r = self.registry.lock_safe();
            if !r.engine.as_ref().is_some_and(|e| e.id == id) && !r.entries.iter().any(|e| e.forward.engine == id) {
                return;
            }
            r.engine = None;
            r.apps.clear();
            r.held_back.clear();
            r.config_checked.remove(id);
            r.lister = None;
            std::mem::take(&mut r.entries)
        };
        for entry in &stopped {
            entry.cancel.cancel();
        }
        self.sync_follow();
        (self.changed)();
    }

    /// Stops every forward, as Quayside quits.
    pub fn stop_everything(&self) {
        let stopped: Vec<Entry> = {
            let mut r = self.registry.lock_safe();
            if let Some(follow) = r.follow.take() {
                follow.cancel();
            }
            std::mem::take(&mut r.entries)
        };
        for entry in &stopped {
            entry.cancel.cancel();
        }
    }

    /// Starts forwarding `spec`, unless it's forwarded already: then that forward's id and its
    /// settling. A failed forward starts again. `config` is what checking the SSH config found.
    pub fn start(&'static self, session: &Session, spec: Spec, by_app: bool, config: Result<(), Problem>) -> EngineResult<(String, watch::Receiver<bool>)> {
        let id = spec.id();
        let mut r = self.registry.lock_safe();
        if !r.engine.as_ref().is_some_and(|e| e.id == session.engine.id) {
            return Err(EngineError::EngineChanged);
        }
        if let Some(at) = r.entries.iter().position(|e| e.forward.id == id) {
            if r.entries[at].forward.state != ForwardState::Failed {
                return Ok((id, r.entries[at].settled.subscribe()));
            }
            r.entries.remove(at).cancel.cancel();
        }
        if r.entries.len() >= MAX_FORWARDS {
            return Err(EngineError::InvalidInput(format!("Quayside forwards at most {MAX_FORWARDS} ports at once. Stop some, then try again.")));
        }
        r.serial += 1;
        let serial = r.serial;
        r.held_back.remove(&(spec.container_id.clone(), spec.container_port));
        let failed = config.err();
        let (settled, settling) = watch::channel(failed.is_some());
        let cancel = CancellationToken::new();
        let forward = Forward {
            id: id.clone(),
            engine: session.engine.id.clone(),
            container_id: spec.container_id.clone(),
            container: spec.container.clone(),
            app: spec.app.clone(),
            service: spec.service.clone(),
            container_port: spec.container_port,
            host_ip: spec.host_ip.clone(),
            host_port: spec.host_port,
            host: session.engine.host.clone(),
            local_port: 0,
            moved: None,
            ipv6: false,
            state: if failed.is_some() { ForwardState::Failed } else { ForwardState::Starting },
            problem: failed.clone(),
            by_app,
            started_ms: now_ms(),
            restarts: 0,
            ready_ms: None,
        };
        r.entries.push(Entry { forward, serial, cancel: cancel.clone(), settled });
        drop(r);
        if failed.is_none() {
            spawn(self.supervise(id.clone(), serial, session.clone(), spec, cancel));
        }
        self.sync_follow();
        (self.changed)();
        Ok((id, settling))
    }

    /// Stops forward `id`. One its app keeps forwarded stays off until its container stops.
    pub fn stop(&'static self, id: &str) -> Option<Forward> {
        let entry = {
            let mut r = self.registry.lock_safe();
            let at = r.entries.iter().position(|e| e.forward.id == id)?;
            let entry = r.entries.remove(at);
            let f = &entry.forward;
            if f.app.as_ref().is_some_and(|a| r.apps.contains(a)) {
                r.held_back.insert((f.container_id.clone(), f.container_port));
            }
            entry
        };
        entry.cancel.cancel();
        self.sync_follow();
        (self.changed)();
        Some(entry.forward)
    }

    /// Stops the forwards `gone` picks, without holding any back. Returns them.
    fn stop_where(&'static self, gone: impl Fn(&Forward) -> bool) -> Vec<Forward> {
        self.stop_entries(|e| gone(&e.forward))
    }

    fn stop_entries(&'static self, gone: impl Fn(&Entry) -> bool) -> Vec<Forward> {
        let stopped: Vec<Entry> = {
            let mut r = self.registry.lock_safe();
            let (stop, keep): (Vec<Entry>, Vec<Entry>) = r.entries.drain(..).partition(|e| gone(e));
            r.entries = keep;
            stop
        };
        for entry in &stopped {
            entry.cancel.cancel();
        }
        if !stopped.is_empty() {
            self.sync_follow();
            (self.changed)();
        }
        stopped.into_iter().map(|e| e.forward).collect()
    }

    /// An app's forwards stop, with its switch.
    pub fn stop_app(&'static self, app: &str) -> Vec<Forward> {
        {
            let mut r = self.registry.lock_safe();
            let ids: Vec<(String, u16)> = r
                .entries
                .iter()
                .filter(|e| e.forward.app.as_deref() == Some(app))
                .map(|e| (e.forward.container_id.clone(), e.forward.container_port))
                .collect();
            r.held_back.retain(|k| !ids.contains(k));
        }
        self.stop_where(|f| f.by_app && f.app.as_deref() == Some(app))
    }

    /// A container stopped: its forwards go, and ports held back from its app may come back when it
    /// starts again.
    pub fn container_stopped(&'static self, container_id: &str) -> Vec<Forward> {
        self.registry.lock_safe().held_back.retain(|(id, _)| !same_container(id, container_id));
        self.stop_where(|f| same_container(&f.container_id, container_id))
    }

    /// Whether `spec`'s port is forwarded already, or held back from its app.
    fn known(&self, spec: &Spec) -> bool {
        let r = self.registry.lock_safe();
        r.entries.iter().any(|e| e.forward.id == spec.id())
            || r.held_back.iter().any(|(id, port)| *port == spec.container_port && same_container(id, &spec.container_id))
    }

    fn config_checked(&self, engine: &str) -> bool {
        self.registry.lock_safe().config_checked.contains(engine)
    }

    fn mark_config_checked(&self, engine: &str) {
        self.registry.lock_safe().config_checked.insert(engine.to_string());
    }

    /// Settles the forwards against `list`, the engine's containers when it was read: forwards of
    /// containers that stopped, or that publish their port elsewhere now, go, and switched-on apps'
    /// running containers get theirs. Forwards started after `mark` (`Forwards::mark`, taken
    /// before the list was read) stay, since the list may be older than what started them. Asks
    /// the engine nothing.
    pub async fn reconcile(&'static self, session: Option<Session>, list: &[Container], mark: u64) {
        let alive = |id: &str| {
            list.iter().any(|c| same_container(&c.id, id) && matches!(c.state, ContainerState::Running | ContainerState::Paused | ContainerState::Restarting))
        };
        self.stop_entries(|e| e.serial <= mark && !still_published(list, &e.forward));
        {
            let mut r = self.registry.lock_safe();
            r.held_back.retain(|(id, _)| alive(id));
        }
        let Some(session) = session else { return };
        let apps = self.engine().1;
        let wanted: Vec<Spec> = list
            .iter()
            .filter(|c| c.state == ContainerState::Running && c.compose_project.as_ref().is_some_and(|p| apps.contains(p)))
            .flat_map(|c| specs(c, None))
            .filter(|s| !self.known(s))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let config = self.check_config(&session).await;
        for spec in wanted {
            if let Err(e) = self.start(&session, spec, true, config.clone()) {
                crate::telemetry::warn("Remote engine · forward", &session.engine.name, &e.to_string());
            }
        }
    }

    /// Checks once per engine that `~/.ssh/config` opens no forwards of its own for the host.
    pub async fn check_config(&self, session: &Session) -> Result<(), Problem> {
        if self.config_checked(&session.engine.id) {
            return Ok(());
        }
        match tunnel::read_config_forwards(&session.target).await {
            Ok(found) if found.is_empty() => {
                self.mark_config_checked(&session.engine.id);
                Ok(())
            }
            Ok(found) => Err(Problem::new(
                "sshConfig",
                format!("Your SSH config opens forwards of its own for {}: {}.", session.engine.name, found.join(", ")),
                Some(format!(
                    "Quayside forwards each port over a connection that opens nothing else. Move those lines to a Host entry of their own, such as Host {}-tunnels, then try again.",
                    session.target.host
                )),
            )),
            // The connection itself says what's wrong, if anything is.
            Err(_) => Ok(()),
        }
    }

    // ───────────── One forward's life ─────────────

    /// The port for forward `id`: the one it had when that's still free, else the host's port or
    /// the next free one. Recorded before ssh starts, so no other forward picks it.
    async fn pick(&self, id: &str, serial: u64, wanted: u16, avoid: &[u16], ipv6: bool) -> Option<(u16, Option<Moved>)> {
        let _picking = self.picking.lock().await;
        let (ours, previous) = {
            let r = self.registry.lock_safe();
            let ours: Vec<u16> = r.entries.iter().filter(|e| e.forward.id != id).map(|e| e.forward.local_port).filter(|p| *p != 0).collect();
            let previous = r.entries.iter().find(|e| e.serial == serial).map(|e| (e.forward.local_port, e.forward.moved));
            (ours, previous)
        };
        let mut candidates = local::candidates(wanted);
        if let Some((port, _)) = previous.filter(|(p, _)| *p != 0) {
            candidates.push(port);
        }
        candidates.truncate(crate::endpoints::owners::MAX_PORTS);
        let mut held: Vec<u16> = crate::endpoints::owners::owners(&candidates)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|o| o.protocol == Protocol::Tcp)
            .map(|o| o.port)
            .collect();
        held.extend(avoid);
        let picked = match previous {
            Some((port, moved)) if port != 0 && local::choose(port, &ours, &held, ipv6) == Some((port, None)) => Some((port, moved)),
            _ => local::choose(wanted, &ours, &held, ipv6),
        };
        if let Some((port, moved)) = picked {
            let mut r = self.registry.lock_safe();
            if let Some(entry) = r.entries.iter_mut().find(|e| e.serial == serial) {
                entry.forward.local_port = port;
                entry.forward.moved = moved;
            }
        }
        picked
    }

    fn settle(&self, id: &str, serial: u64) {
        if let Some(entry) = self.registry.lock_safe().entries.iter().find(|e| e.serial == serial && e.forward.id == id) {
            entry.settled.send_replace(true);
        }
    }

    fn fail(&'static self, id: &str, serial: u64, problem: Problem) {
        self.update(id, serial, |f| {
            f.state = ForwardState::Failed;
            f.problem = Some(problem);
        });
    }

    /// Runs forward `id`'s ssh until it's cancelled or can't work, starting it again after a pause
    /// whenever the connection drops.
    async fn supervise(&'static self, id: String, serial: u64, session: Session, spec: Spec, cancel: CancellationToken) {
        let mut ipv6 = local::ipv6_loopback();
        let mut with_session = true;
        let mut avoid: Vec<u16> = Vec::new();
        let mut backoff = Backoff::default();
        let mut tries = 0;
        loop {
            let picked = tokio::select! {
                () = cancel.cancelled() => return,
                picked = self.pick(&id, serial, spec.host_port, &avoid, ipv6) => picked,
            };
            let Some((local, _)) = picked else {
                let problem = Problem::new(
                    "noPort",
                    format!("No port from {} up is free on this computer.", spec.host_port),
                    Some("Stop a program that listens on one of them, then try again.".into()),
                );
                self.fail(&id, serial, problem);
                return;
            };
            let report = Reporter { forwards: self, id: id.clone(), serial };
            let run = Run { session: session.clone(), spec: spec.clone(), local, ipv6, with_session, cancel: cancel.clone(), report };
            match (self.runner)(run).await {
                Ended::Cancelled => return,
                Ended::PortTaken(why) => {
                    tries += 1;
                    avoid.push(local);
                    if local == spec.host_port {
                        self.update(&id, serial, |f| f.moved = Some(why));
                    }
                    if tries >= PORT_TRIES {
                        let problem = Problem::new("noPort", format!("Ports from {} up kept being taken as ssh opened them.", spec.host_port), None);
                        self.fail(&id, serial, problem);
                        return;
                    }
                }
                Ended::NoIpv6 => ipv6 = false,
                Ended::SessionEnded if with_session => with_session = false,
                Ended::Failed(problem) => {
                    self.fail(&id, serial, problem);
                    return;
                }
                ended @ (Ended::SessionEnded | Ended::Dropped { .. }) => {
                    let (listened, why) = match ended {
                        Ended::Dropped { listened, why } => (listened, why),
                        _ => (None, None),
                    };
                    if listened.is_some_and(|d| d >= STEADY) {
                        backoff.reset();
                    }
                    let wait = backoff.pause();
                    let attempt = backoff.attempt();
                    self.update(&id, serial, |f| {
                        f.state = ForwardState::Reconnecting { attempt, retry_ms: wait.as_millis() as u64 };
                        f.problem = why;
                        f.restarts += 1;
                    });
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = tokio::time::sleep(wait) => {}
                    }
                }
            }
        }
    }

    // ───────────── Following the engine ─────────────

    /// Follows the engine's events while there are forwards or apps to keep forwarded, and only then.
    fn sync_follow(&'static self) {
        let mut r = self.registry.lock_safe();
        let needed = !r.entries.is_empty() || (r.engine.is_some() && !r.apps.is_empty());
        match (&r.follow, needed) {
            (None, true) => {
                let cancel = CancellationToken::new();
                r.follow = Some(cancel.clone());
                drop(r);
                spawn(self.follow(cancel));
            }
            (Some(_), false) => {
                if let Some(follow) = r.follow.take() {
                    follow.cancel();
                }
            }
            _ => {}
        }
    }

    async fn follow(&'static self, cancel: CancellationToken) {
        let mut events = crate::mcp::events::subscribe();
        loop {
            let event = tokio::select! {
                () = cancel.cancelled() => return,
                event = events.recv() => event,
            };
            let mut stopped = Vec::new();
            match self.notice(event, &mut stopped) {
                Notice::Nothing => continue,
                Notice::Closed => return,
                Notice::ReadAgain => {}
            }
            // Events come in bursts, as a container stops or an app's containers start: read the
            // containers once they settle.
            let quiet = tokio::time::sleep(QUIET);
            tokio::pin!(quiet);
            loop {
                tokio::select! {
                    () = &mut quiet => break,
                    () = cancel.cancelled() => return,
                    event = events.recv() => {
                        if let Notice::Closed = self.notice(event, &mut stopped) {
                            return;
                        }
                    }
                }
            }
            self.read_again(&stopped).await;
        }
    }

    /// What one event asks for. A stop is only a reason to look, noted in `stopped` in case the
    /// engine can't be read.
    fn notice(&self, event: Result<EngineEvent, RecvError>, stopped: &mut Vec<String>) -> Notice {
        match event {
            Ok(e) if e.object_type.eq_ignore_ascii_case("container") => {
                let action = e.action.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
                if STOPS.contains(&action.as_str()) && self.watching(&e.id) {
                    stopped.push(e.id);
                    Notice::ReadAgain
                } else if STARTS.contains(&action.as_str()) && e.details.project.as_deref().is_some_and(|p| self.app_on(p)) {
                    Notice::ReadAgain
                } else {
                    Notice::Nothing
                }
            }
            Ok(_) => Notice::Nothing,
            Err(RecvError::Lagged(_)) => Notice::ReadAgain,
            Err(RecvError::Closed) => Notice::Closed,
        }
    }

    /// Whether a container has forwards, or ports held back from its app.
    fn watching(&self, container_id: &str) -> bool {
        let r = self.registry.lock_safe();
        r.entries.iter().any(|e| same_container(&e.forward.container_id, container_id)) || r.held_back.iter().any(|(id, _)| same_container(id, container_id))
    }

    /// Reads the containers and settles the forwards against them. When the engine can't be read,
    /// the stops are taken at their word.
    async fn read_again(&'static self, stopped: &[String]) {
        let mark = self.mark();
        let session = in_use_now().map(|(session, _)| session);
        let lister = self.registry.lock_safe().lister.clone();
        let list = match lister {
            Some(lister) => lister().await,
            None => match in_use_now() {
                Some((_, backend)) => backend.containers().await,
                None => Err(EngineError::NoEngine),
            },
        };
        match list {
            Ok(list) => self.reconcile(session, &list, mark).await,
            Err(_) => {
                for id in stopped {
                    self.container_stopped(id);
                }
            }
        }
    }
}

/// The remote engine in use and its backend, from the app's state, while one is.
fn in_use_now() -> Option<(Session, Backend)> {
    let state = APP.get()?.try_state::<AppState>()?;
    let active = state.active()?;
    let place = active.remote?;
    let backend = state.backend_for(active.kind).ok()?;
    let engine = super::get(&place.id)?;
    let session = session_of(&engine, place, &state.data_dir()).ok()?;
    Some((session, backend))
}

/// How forwards reach `engine`'s host.
pub fn session_of(engine: &RemoteEngine, place: RemoteRef, data: &std::path::Path) -> EngineResult<Session> {
    let target = super::commands::target_of(engine, data)?;
    Ok(Session { engine: place, target })
}

// ───────────── The real ssh ─────────────

fn ssh_runner() -> Runner {
    Arc::new(|run| Box::pin(run_ssh(run)))
}

/// One connection through a forward that just opened, so ssh says what the host's port answers:
/// the host refusing to forward, nothing listening there, or a connection that got through. It
/// sends nothing, waits for the far side to close or two seconds, and closes; then, once ssh has
/// had a moment to say what it found, the forward has settled.
async fn knock(local: u16, report: Reporter) {
    let connect = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, local));
    if let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_secs(2), connect).await {
        let _ = stream.shutdown().await;
        let mut buf = [0u8; 512];
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Ok(n) = stream.read(&mut buf).await {
                if n == 0 {
                    break;
                }
            }
        })
        .await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    report.knocked();
}

/// What the host refusing a forward means, and what fixes it.
pub fn refused(engine: &RemoteRef, target: &Target) -> Problem {
    Problem::new(
        "refused",
        format!("{} refused the forward: AllowTcpForwarding is off there.", engine.name),
        Some(format!(
            "Set AllowTcpForwarding yes in /etc/ssh/sshd_config on {}, then restart sshd (sudo systemctl restart sshd). If it's on already, look for no-port-forwarding or restrict on your key's line in ~/.ssh/authorized_keys, or a PermitOpen that leaves this port out.",
            target.host
        )),
    )
}

fn nothing_listens(session: &Session, spec: &Spec) -> Problem {
    Problem::new(
        "nothingListens",
        format!("Nothing answers on {}:{} yet.", super::uri::url_host(&session.engine.host), spec.host_port),
        Some(format!("Check that the program in {} listens on port {} at 0.0.0.0, not only on its own loopback.", spec.container, spec.container_port)),
    )
}

async fn end(child: &mut tokio::process::Child) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
}

async fn run_ssh(run: Run) -> Ended {
    let Run { session, spec, local, ipv6, with_session, cancel, report } = run;
    let args = tunnel::args(&session.target, local, ipv6, &spec.remote, with_session);
    let mut cmd = cli::command(&session.target.ssh, &args);
    // The session's cat reads this stdin, which stays open and empty while the forward runs.
    cmd.stdout(Stdio::null()).stdin(if with_session { Stdio::piped() } else { Stdio::null() });
    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return Ended::Failed(Problem::new("ssh", format!("Quayside couldn't start ssh: {e}"), None)),
    };
    cli::contain(&child);
    let _stdin = child.stdin.take();
    let Some(stderr) = child.stderr.take() else {
        end(&mut child).await;
        return Ended::Failed(Problem::new("ssh", "ssh started without its error output.", None));
    };
    let mut lines = BufReader::new(stderr).lines();
    let mut reader = tunnel::Reader::new(local, ipv6);
    let mut listening: Option<Instant> = None;
    let deadline = tokio::time::sleep(READY);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = cancel.cancelled() => {
                end(&mut child).await;
                return Ended::Cancelled;
            }
            () = &mut deadline, if listening.is_none() => {
                end(&mut child).await;
                let why = Problem::new("timedOut", format!("{} didn't open the forward within {} seconds.", session.engine.name, READY.as_secs()), None);
                return Ended::Dropped { listened: None, why: Some(why) };
            }
            line = lines.next_line() => match line {
                Ok(Some(line)) => match reader.read(&line) {
                    Step::Ready { ipv6 } => {
                        listening = Some(Instant::now());
                        report.listening(ipv6, started.elapsed());
                        spawn(knock(local, report.clone()));
                    }
                    Step::Prohibited => {
                        end(&mut child).await;
                        return Ended::Failed(refused(&session.engine, &session.target));
                    }
                    Step::NothingListens => report.found(Some(nothing_listens(&session, &spec))),
                    Step::Unreachable(why) => {
                        let host = super::uri::url_host(&session.engine.host);
                        report.found(Some(Problem::new("unreachable", format!("{host} couldn't reach {}: {why}", spec.remote), None)));
                    }
                    Step::Answered => report.found(None),
                    Step::Nothing => {}
                },
                Ok(None) | Err(_) => break,
            }
        }
    }
    end(&mut child).await;
    let listened = listening.map(|at| at.elapsed());
    let name = session.engine.name.as_str();
    match reader.ended() {
        End::PortTaken(tunnel::BindWhy::Denied) => Ended::PortTaken(Moved::Reserved),
        End::PortTaken(_) => Ended::PortTaken(Moved::Taken),
        End::NoIpv6 => Ended::NoIpv6,
        End::Failed(failure) => Ended::Failed(Problem::new(failure.code(), failure.message(name), failure.fix(session.target.key.as_deref()))),
        End::Said(line) => Ended::Failed(Problem::new("ssh", line, None)),
        End::SessionEnded => Ended::SessionEnded,
        End::Dropped(why) => Ended::Dropped { listened, why: why.map(|f| Problem::new(f.code(), f.message(name), f.fix(session.target.key.as_deref()))) },
    }
}

// ───────────── Where the rest of Quayside meets them ─────────────

/// Called once a remote engine is in use: forwards are for it now, and the apps it keeps
/// forwarded get their ports again (one container list, only when there are such apps).
pub fn engine_ready(app: &AppHandle, engine: &RemoteEngine, active: &crate::state::ActiveEngine) {
    remember(app);
    let place = active.remote.clone().unwrap_or_else(|| RemoteRef { id: engine.id.clone(), name: engine.name.clone(), host: engine.host.clone() });
    forwards().set_engine(place, engine.forward_apps.clone());
    if let Some(backend) = app.try_state::<AppState>().and_then(|state| state.backend_for(active.kind).ok()) {
        forwards().set_lister(lister_of(backend));
    }
    if !engine.forward_apps.is_empty() {
        spawn(async {
            if let Some((session, backend)) = in_use_now() {
                let mark = forwards().mark();
                if let Ok(list) = backend.containers().await {
                    forwards().reconcile(Some(session), &list, mark).await;
                }
            }
        });
    }
}

/// Called when remote engine `id` stops being the one in use: its forwards stop.
pub fn engine_changed(id: &str) {
    forwards().engine_gone(id);
}

/// On exit: every forward's ssh stops.
pub fn stop_all() {
    forwards().stop_everything();
}

/// The window listed the containers of `backend`'s engine, from a read that began at `mark`
/// (`Forwards::mark`): forwards of containers that stopped go, and switched-on apps' new containers
/// get theirs. Asks the engine nothing.
pub fn saw(backend: &Backend, list: &[Container], mark: u64) {
    let Some(remote) = backend.remote() else { return };
    let interested = {
        let r = FORWARDS.registry.lock_safe();
        r.engine.as_ref().is_some_and(|e| e.id == remote.id) && (!r.entries.is_empty() || !r.apps.is_empty())
    };
    if !interested {
        return;
    }
    forwards().set_lister(lister_of(backend.clone()));
    let list = list.to_vec();
    spawn(async move {
        let session = in_use_now().map(|(s, _)| s);
        forwards().reconcile(session, &list, mark).await;
    });
}

/// The forwards of remote engine `id`, for local domains' names.
pub fn forwards_of(id: &str) -> Vec<Forward> {
    forwards().of(id)
}

/// A remote engine's published port as the Ports page shows it: where it is on the host, and its
/// forward here, if any.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSide {
    /// The remote engine's name.
    pub engine: String,
    /// `build-box:8080`.
    pub address: String,
    /// Where it's published on the host, as the engine reported it.
    pub host_ip: Option<String>,
    pub port: u16,
    pub forward: Option<Forward>,
}

/// Turns endpoints of a remote engine's containers into what they are from here: a forwarded one
/// at its address on this computer, and the rest at the host's, never asked (Quayside asks only
/// this computer's loopback, and a port there isn't theirs).
pub fn localize(list: &mut [Endpoint], remote: Option<&RemoteRef>) {
    let Some(remote) = remote else { return };
    localize_with(list, remote, &forwards_of(&remote.id));
}

pub fn localize_with(list: &mut [Endpoint], remote: &RemoteRef, forwards: &[Forward]) {
    let host = super::uri::url_host(&remote.host);
    for e in list.iter_mut().filter(|e| e.engine.is_some()) {
        let (container_id, container_port) = match &e.target {
            EndpointTarget::Container { id, port, .. } => (id.clone(), *port),
            EndpointTarget::Service { container_id, port, .. } | EndpointTarget::Sandbox { container_id, port, .. } => (container_id.clone(), *port),
            _ => continue,
        };
        let forward = forwards
            .iter()
            .find(|f| e.protocol == Protocol::Tcp && f.container_port == container_port && same_container(&f.container_id, &container_id))
            .cloned();
        let side = RemoteSide {
            engine: remote.name.clone(),
            address: format!("{host}:{}", e.host_port),
            host_ip: e.host_ip.clone(),
            port: e.host_port,
            forward: forward.clone(),
        };
        match forward.filter(|f| f.local_port != 0) {
            Some(f) => {
                let (address, reach, check) = crate::endpoints::address(Some("127.0.0.1"), f.local_port);
                e.address = address;
                e.reach = reach;
                e.host_ip = Some("127.0.0.1".into());
                e.host_port = f.local_port;
                e.check = check.filter(|_| f.state == ForwardState::Listening && e.phase == Phase::Live);
            }
            None => {
                e.address = side.address.clone();
                e.check = None;
            }
        }
        e.remote = Some(side);
    }
    list.sort_by(|a, b| (a.host_port, a.protocol, &a.id).cmp(&(b.host_port, b.protocol, &b.id)));
}
