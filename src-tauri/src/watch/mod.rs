//! Watch and rebuild: Compose `develop.watch`, run by Quayside so it works on every engine.
//!
//! Each watched app gets one session: a native file watcher (`notify`: ReadDirectoryChangesW on
//! Windows, inotify and FSEvents elsewhere) on every rule's path, feeding a clock-free scheduler
//! (`plan`) that gathers bursts into one action per service. Nothing polls: with no changes, the
//! session sleeps on its channels, and no engine command runs until a file under a rule changes.
//!
//! - `sync` copies what changed into the container in one tar through the engine's `cp -`, and
//!   deletes what's gone with one `rm` (`sync`).
//! - `rebuild` runs the same build as the Build dialog, so it lands on the Builds page with its log
//!   and in Activity, then recreates the service's container the way Apply Changes does.
//! - `restart`, `sync+restart` and `sync+exec` restart the container or run a command after copying.
//!
//! Watching stops when you stop or remove the app from Quayside, when its containers all stop,
//! when the engine changes, and when Quayside quits. Turning Watch on is remembered per app, and
//! watching resumes when you start the app from Quayside again.

pub mod fingerprint;
pub mod ignore;
pub mod plan;
pub mod propose;
pub mod sync;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod runner_tests;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use notify::{EventKind as FsKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio_util::sync::CancellationToken;

use self::plan::{Batch, Change, Outcome, Scheduler};
use crate::{
    appmodel::WatchSpec,
    apps::AppAction,
    engine::{
        ACTION_TIMEOUT, Backend, ContainerAction,
        build::{BuildProgress, now_ms},
        compose::{self, Project, WatchAction, WatchRule},
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineEvent, EngineKind},
    },
    locks::LockExt,
    state::AppState,
};

pub const EVENT_WATCH: &str = "watch://event";
pub const EVENT_BUILD: &str = "watch://build";

/// How many recent events each app keeps.
const MAX_EVENTS: usize = 100;
/// How many changed files one event names.
const MAX_FILES_LISTED: usize = 20;
/// After a container stops, how long to wait before checking whether the whole app stopped.
const CHECK_DELAY: Duration = Duration::from_millis(1500);
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

static NEXT_EVENT: AtomicU64 = AtomicU64::new(1);
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EventKind {
    Started,
    Stopped,
    Synced,
    Restarted,
    Ran,
    Rebuilding,
    Rebuilt,
    Cancelled,
    Failed,
    /// A watched folder is gone (or the watcher failed), and Quayside is waiting for it.
    Waiting,
    Resumed,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WatchEvent {
    pub id: u64,
    pub at_ms: u64,
    pub kind: EventKind,
    pub service: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    /// What changed, relative to the compose file's folder.
    pub files: Vec<String>,
    /// How many more changed than `files` names.
    pub more_files: usize,
    /// The rebuild's job and build history id.
    pub job_id: Option<String>,
    pub took_ms: Option<u64>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WatchState {
    /// Waiting for changes.
    Watching,
    /// Syncing, restarting or rebuilding.
    Working,
    /// A watched folder is missing, or the watcher failed; Quayside keeps trying.
    Waiting,
    Stopped,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub engine: EngineKind,
    pub app: String,
    pub file: String,
    pub state: WatchState,
    /// What it's doing right now, like "Rebuilding api".
    pub activity: Option<String>,
    pub services: Vec<String>,
    pub started_ms: u64,
    pub stopped_reason: Option<String>,
    /// Watching resumes when the app is started from Quayside.
    pub remembered: bool,
    /// Newest first.
    pub events: Vec<WatchEvent>,
}

/// What `watch://event` carries: the session's state, and the event that changed it, if any.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Notice {
    engine: EngineKind,
    app: String,
    state: WatchState,
    activity: Option<String>,
    event: Option<WatchEvent>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct BuildNotice {
    job_id: String,
    title: String,
    engine: EngineKind,
    progress: BuildProgress,
}

struct Shared {
    engine: EngineKind,
    app: String,
    file: String,
    services: Vec<String>,
    started_ms: u64,
    state: WatchState,
    activity: Option<String>,
    stopped_reason: Option<String>,
    events: VecDeque<WatchEvent>,
}

impl Shared {
    fn notice(&self, event: Option<WatchEvent>) -> Notice {
        Notice { engine: self.engine, app: self.app.clone(), state: self.state, activity: self.activity.clone(), event }
    }

    fn status(&self, remembered: bool) -> WatchStatus {
        WatchStatus {
            engine: self.engine,
            app: self.app.clone(),
            file: self.file.clone(),
            state: self.state,
            activity: self.activity.clone(),
            services: self.services.clone(),
            started_ms: self.started_ms,
            stopped_reason: self.stopped_reason.clone(),
            remembered,
            events: self.events.iter().cloned().collect(),
        }
    }
}

enum Control {
    /// A container stopped; see whether the app still runs.
    Check,
}

struct Session {
    shared: Arc<Mutex<Shared>>,
    token: CancellationToken,
    control: UnboundedSender<Control>,
}

type Key = (EngineKind, String);

/// Every app being watched, and the last session of apps that stopped, for their history.
#[derive(Default)]
pub struct Watches {
    sessions: Mutex<HashMap<Key, Session>>,
    ended: Mutex<HashMap<Key, Arc<Mutex<Shared>>>>,
}

impl Watches {
    /// Stops watching an app. `reason` is shown with the Stopped event; none stops quietly.
    fn stop(&self, engine: EngineKind, app: &str, reason: Option<String>) -> bool {
        let Some(session) = self.sessions.lock_safe().remove(&(engine, app.to_string())) else { return false };
        session.end(reason);
        true
    }

    /// Stops the session that owns `shared`, if it's still the app's: a session replaced by a
    /// newer one leaves the newer one running.
    fn stop_own(&self, engine: EngineKind, app: &str, shared: &Arc<Mutex<Shared>>, reason: Option<String>) -> bool {
        let session = {
            let mut sessions = self.sessions.lock_safe();
            let key = (engine, app.to_string());
            if !sessions.get(&key).is_some_and(|s| Arc::ptr_eq(&s.shared, shared)) {
                return false;
            }
            sessions.remove(&key)
        };
        session.is_some_and(|s| {
            s.end(reason);
            true
        })
    }

    /// Makes `session` the app's, stopping the one it replaces quietly.
    fn replace(&self, engine: EngineKind, app: &str, session: Session) {
        let old = self.sessions.lock_safe().insert((engine, app.to_string()), session);
        if let Some(old) = old {
            old.end(None);
        }
    }

    fn active(&self, engine: EngineKind, app: &str) -> bool {
        self.sessions.lock_safe().contains_key(&(engine, app.to_string()))
    }
}

impl Session {
    fn end(self, reason: Option<String>) {
        self.shared.lock_safe().stopped_reason = reason;
        self.token.cancel();
    }
}

// ───────────── The engine and the app, as a session sees them ─────────────

/// The engine calls a session makes. `Backend` makes them; tests use a fake.
pub trait Engine: Send + Sync + 'static {
    fn run(&self, args: Vec<String>, timeout: Duration) -> impl Future<Output = EngineResult<String>> + Send;
    /// Extracts a tar at the container's root (`cp -`).
    fn copy_archive(&self, container: &str, archive: Vec<u8>) -> impl Future<Output = EngineResult<()>> + Send;
    fn containers(&self) -> impl Future<Output = EngineResult<Vec<Container>>> + Send;
    fn container_action(&self, container: &str, action: ContainerAction) -> impl Future<Output = EngineResult<()>> + Send;
}

impl Engine for Backend {
    fn run(&self, args: Vec<String>, timeout: Duration) -> impl Future<Output = EngineResult<String>> + Send {
        Backend::run(self, args, timeout)
    }

    fn copy_archive(&self, container: &str, archive: Vec<u8>) -> impl Future<Output = EngineResult<()>> + Send {
        Backend::copy_archive(self, container, archive)
    }

    fn containers(&self) -> impl Future<Output = EngineResult<Vec<Container>>> + Send {
        Backend::containers(self)
    }

    fn container_action(&self, container: &str, action: ContainerAction) -> impl Future<Output = EngineResult<()>> + Send {
        Backend::container_action(self, container, action)
    }
}

/// What a session needs from the app: where its notices go, the engine, the list of sessions, and
/// rebuilds (which go through the build history). `AppHandle` in the app; tests use a fake.
trait Host: Clone + Send + Sync + 'static {
    type Engine: Engine;
    fn notify(&self, notice: Notice);
    fn engine(&self, kind: EngineKind) -> EngineResult<Self::Engine>;
    fn watches(&self) -> Option<&Watches>;
    fn rebuild(&self, env: &Env<Self>, engine: &Self::Engine, service: &str, reason: &str, token: CancellationToken, done: &UnboundedSender<Done>) -> impl Future<Output = Outcome> + Send;
}

impl Host for AppHandle {
    type Engine = Backend;

    fn notify(&self, notice: Notice) {
        let _ = self.emit(EVENT_WATCH, notice);
    }

    fn engine(&self, kind: EngineKind) -> EngineResult<Backend> {
        self.state::<AppState>().backend_for(kind)
    }

    fn watches(&self) -> Option<&Watches> {
        self.try_state::<Watches>().map(|s| s.inner())
    }

    fn rebuild(&self, env: &Env<Self>, engine: &Backend, service: &str, reason: &str, token: CancellationToken, done: &UnboundedSender<Done>) -> impl Future<Output = Outcome> + Send {
        rebuild(env, engine, service, reason, token, done)
    }
}

// ───────────── Remembering ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Remembered {
    engine: EngineKind,
    app: String,
    file: String,
}

fn prefs_path(data_dir: &Path) -> PathBuf {
    data_dir.join("watch.json")
}

fn remembered(data_dir: &Path) -> Vec<Remembered> {
    crate::persist::load_json(&prefs_path(data_dir)).unwrap_or_default()
}

fn set_remembered(data_dir: &Path, engine: EngineKind, app: &str, file: Option<&str>) {
    let mut list = remembered(data_dir);
    list.retain(|r| !(r.engine == engine && r.app == app));
    if let Some(file) = file {
        list.push(Remembered { engine, app: app.to_string(), file: file.to_string() });
    }
    if let Err(e) = crate::persist::write_json(&prefs_path(data_dir), &list) {
        crate::telemetry::warn("save watch", app, &format!("Couldn't remember whether to watch {app}: {e}"));
    }
}

// ───────────── Rules ─────────────

/// A rule ready to match paths: which service it belongs to and what it skips.
struct Compiled {
    service: String,
    rule: WatchRule,
    filter: sync::Filter,
}

fn compile(spec: &WatchSpec) -> Vec<Compiled> {
    let mut out = Vec::new();
    for w in &spec.workloads {
        let context = w.context.as_ref().map(|c| {
            let dir = PathBuf::from(c);
            let patterns = std::fs::read_to_string(dir.join(".dockerignore")).map(|t| ignore::Patterns::parse(&t)).unwrap_or_default();
            (dir, patterns)
        });
        for rule in &w.rules {
            out.push(Compiled {
                service: w.name.clone(),
                filter: sync::Filter {
                    root: PathBuf::from(&rule.path),
                    ignore: ignore::Patterns::new(&rule.ignore),
                    include: (!rule.include.is_empty()).then(|| ignore::Patterns::new(&rule.include)),
                    context: context.clone(),
                },
                rule: rule.clone(),
            });
        }
    }
    out
}

/// Each distinct path to watch, and how. A path inside a folder already watched recursively is
/// covered by it.
fn roots(rules: &[Compiled]) -> Vec<(PathBuf, RecursiveMode)> {
    let mut paths: Vec<(PathBuf, RecursiveMode)> = rules
        .iter()
        .map(|c| {
            let p = c.filter.root.clone();
            let mode = if p.is_file() { RecursiveMode::NonRecursive } else { RecursiveMode::Recursive };
            (p, mode)
        })
        .collect();
    paths.sort_by_key(|(p, _)| p.components().count());
    let mut kept: Vec<(PathBuf, RecursiveMode)> = Vec::new();
    for (p, mode) in paths {
        if !kept.iter().any(|(k, m)| *m == RecursiveMode::Recursive && sync::relative(k, &p).is_some()) {
            kept.push((p, mode));
        }
    }
    kept
}

/// A path as people read it in the app: relative to the compose file's folder when it's inside.
fn shown(project: &Project, path: &Path) -> String {
    match sync::relative(Path::new(&project.dir), path) {
        Some(rel) if !rel.is_empty() => rel,
        _ => path.to_string_lossy().into_owned(),
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

// ───────────── The session ─────────────

#[derive(Clone)]
struct Env<H = AppHandle> {
    host: H,
    engine: EngineKind,
    name: String,
    project: Arc<Project>,
    shared: Arc<Mutex<Shared>>,
    /// Cancelled when the session stops.
    session: CancellationToken,
    /// What each rule has put in the container, by rule.
    synced: Arc<Mutex<HashMap<usize, sync::Synced>>>,
}

impl<H: Host> Env<H> {
    fn emit(&self, kind: EventKind, service: Option<&str>, message: String, extra: impl FnOnce(&mut WatchEvent)) {
        let mut event = WatchEvent {
            id: NEXT_EVENT.fetch_add(1, Ordering::Relaxed),
            at_ms: now_ms(),
            kind,
            service: service.map(str::to_string),
            message,
            detail: None,
            files: Vec::new(),
            more_files: 0,
            job_id: None,
            took_ms: None,
        };
        extra(&mut event);
        let notice = {
            let mut shared = self.shared.lock_safe();
            shared.events.push_front(event.clone());
            shared.events.truncate(MAX_EVENTS);
            shared.notice(Some(event))
        };
        self.host.notify(notice);
    }

    fn update(&self, state: WatchState, activity: Option<String>) {
        let notice = {
            let mut shared = self.shared.lock_safe();
            if shared.state == state && shared.activity == activity {
                return;
            }
            shared.state = state;
            shared.activity = activity;
            shared.notice(None)
        };
        self.host.notify(notice);
    }

    fn files(&self, paths: impl IntoIterator<Item = PathBuf>) -> (Vec<String>, usize) {
        let all: Vec<String> = paths.into_iter().map(|p| shown(&self.project, &p)).collect();
        let more = all.len().saturating_sub(MAX_FILES_LISTED);
        (all.into_iter().take(MAX_FILES_LISTED).collect(), more)
    }
}

enum Done {
    /// The rebuild is replacing containers now, so it can't be cancelled.
    Committed(String),
    Finished { service: String, outcome: Outcome },
}

struct Runner<H = AppHandle> {
    env: Env<H>,
    rules: Arc<Vec<Compiled>>,
    watcher: RecommendedWatcher,
    roots: Vec<(PathBuf, RecursiveMode)>,
    /// Folders that are gone (or whose watch failed), with when to look again and the next wait.
    missing: BTreeMap<PathBuf, (Instant, Duration)>,
    scheduler: Scheduler,
    /// Each running batch's token, and the rule and path pairs it took.
    inflight: HashMap<String, (CancellationToken, Vec<(usize, PathBuf)>)>,
    /// What each rule last took, so an event that changes nothing does nothing.
    prints: fingerprint::Fingerprints,
    check_at: Option<Instant>,
    done_tx: UnboundedSender<Done>,
}

/// What a file-system event means for syncing: each path, how it changed, and whether it was a
/// removal (which matters when the path is a watched folder itself). A folder that only reports a
/// change of its own is left out: something in it changed, and that reports too.
fn classify(event: &notify::Event) -> Vec<(PathBuf, Change, bool)> {
    event
        .paths
        .iter()
        .filter_map(|path| match event.kind {
            FsKind::Remove(_) => Some((path.clone(), Change::Path, true)),
            FsKind::Create(_) | FsKind::Modify(ModifyKind::Name(_)) => Some((path.clone(), if path.is_dir() { Change::Tree } else { Change::Path }, false)),
            FsKind::Modify(_) if !path.is_dir() => Some((path.clone(), Change::Path, false)),
            _ => None,
        })
        .collect()
}

impl<H: Host> Runner<H> {
    fn now() -> Instant {
        Instant::now()
    }

    fn is_root(&self, path: &Path) -> Option<&(PathBuf, RecursiveMode)> {
        self.roots.iter().find(|(root, _)| sync::relative(root, path).is_some_and(|r| r.is_empty()))
    }

    /// A watched path is gone or its watch failed: wait for it, looking again with backoff.
    fn lose(&mut self, root: PathBuf, why: String) {
        if self.missing.contains_key(&root) {
            return;
        }
        let _ = self.watcher.unwatch(&root);
        self.missing.insert(root.clone(), (Self::now() + RETRY_FIRST, RETRY_FIRST));
        let shown = shown(&self.env.project, &root);
        self.env.emit(EventKind::Waiting, None, format!("{shown} {why}. Quayside watches it again once it's back."), |_| {});
        self.refresh();
    }

    fn watch(&mut self, root: &Path, mode: RecursiveMode) -> Result<(), String> {
        if !root.exists() {
            return Err("isn't there".into());
        }
        self.watcher.watch(root, mode).map_err(|e| format!("can't be watched ({e})"))
    }

    /// Treats every rule under `root` as changed throughout, as after the watcher lost events.
    fn rescan(&mut self, root: Option<&Path>) {
        let now = Self::now();
        for (i, c) in self.rules.iter().enumerate() {
            if root.is_some_and(|r| sync::relative(r, &c.filter.root).is_none()) {
                continue;
            }
            let change = if c.filter.root.is_dir() { Change::Tree } else { Change::Path };
            if self.scheduler.record(&c.service, i, c.filter.root.clone(), change, c.rule.action == WatchAction::Rebuild, now)
                && let Some((t, _)) = self.inflight.get(&c.service)
            {
                t.cancel();
            }
        }
    }

    /// Hands a changed path to every rule that takes it, as Docker Compose does, unless the file's
    /// content is what that rule last took.
    fn route(&mut self, path: &Path, change: Change) {
        let (now, wall) = (Self::now(), std::time::SystemTime::now());
        let mut probe = fingerprint::Probe::new(path);
        for (i, c) in self.rules.iter().enumerate() {
            if c.filter.skips(path, change == Change::Tree) {
                continue;
            }
            if change == Change::Path && !self.prints.changed(i, &mut probe, wall) {
                continue;
            }
            if self.scheduler.record(&c.service, i, path.to_path_buf(), change, c.rule.action == WatchAction::Rebuild, now)
                && let Some((t, _)) = self.inflight.get(&c.service)
            {
                t.cancel();
            }
        }
    }

    fn on_fs(&mut self, result: notify::Result<notify::Event>) {
        let event = match result {
            Ok(event) => event,
            Err(e) => {
                let paths: Vec<PathBuf> = if e.paths.is_empty() { self.roots.iter().map(|(r, _)| r.clone()).collect() } else { e.paths.clone() };
                for p in paths {
                    let root = self.roots.iter().find(|(root, _)| sync::relative(root, &p).is_some()).map(|(r, _)| r.clone());
                    if let Some(root) = root {
                        self.lose(root, format!("stopped reporting changes ({e})"));
                    }
                }
                return;
            }
        };
        if event.need_rescan() {
            self.rescan(None);
            return;
        }
        for (path, change, removed) in classify(&event) {
            match self.is_root(&path).cloned() {
                Some((root, RecursiveMode::Recursive)) if removed => self.lose(root, "isn't there anymore".into()),
                // A file watched on its own: its watch went with it (inotify watches the file, not
                // its name), so after a rename-over save or a checkout it has to be watched again.
                Some((root, mode)) if removed => {
                    self.route(&path, change);
                    let _ = self.watcher.unwatch(&root);
                    if self.watch(&root, mode).is_err() {
                        self.lose(root, "isn't there anymore".into());
                    }
                }
                _ => self.route(&path, change),
            }
        }
    }

    fn refresh(&self) {
        if !self.inflight.is_empty() {
            return;
        }
        let state = if self.missing.is_empty() { WatchState::Watching } else { WatchState::Waiting };
        self.env.update(state, None);
    }

    fn dispatch(&mut self) {
        for (service, batch) in self.scheduler.take_due(Self::now()) {
            let token = CancellationToken::new();
            let took = batch.rules.iter().flat_map(|(rule, paths)| paths.keys().map(move |p| (*rule, p.clone()))).collect();
            self.inflight.insert(service.clone(), (token.clone(), took));
            let verb = if batch.rebuild.is_some() { "Rebuilding" } else { "Syncing" };
            self.env.update(WatchState::Working, Some(format!("{verb} {service}")));
            let (env, rules, done) = (self.env.clone(), self.rules.clone(), self.done_tx.clone());
            tauri::async_runtime::spawn(async move {
                let outcome = execute(&env, &rules, &service, batch, token, &done).await;
                let _ = done.send(Done::Finished { service, outcome });
            });
        }
    }

    fn on_done(&mut self, done: Done) {
        match done {
            Done::Committed(service) => self.scheduler.commit(&service),
            Done::Finished { service, outcome } => {
                let took = self.inflight.remove(&service).map(|(_, took)| took).unwrap_or_default();
                // Work that failed or was dropped didn't land, so the same content counts next time.
                if !self.scheduler.finish(&service, outcome) && outcome != Outcome::Finished {
                    for (rule, path) in took {
                        self.prints.forget(rule, &path);
                    }
                }
                self.refresh();
            }
        }
    }

    fn retry_missing(&mut self) {
        let now = Self::now();
        let due: Vec<PathBuf> = self.missing.iter().filter(|(_, (at, _))| *at <= now).map(|(p, _)| p.clone()).collect();
        for root in due {
            let mode = self.roots.iter().find(|(r, _)| *r == root).map_or(RecursiveMode::Recursive, |(_, m)| *m);
            match self.watch(&root, mode) {
                Ok(()) => {
                    self.missing.remove(&root);
                    let shown = shown(&self.env.project, &root);
                    self.env.emit(EventKind::Resumed, None, format!("{shown} is back, so Quayside is watching it again"), |_| {});
                    // What changed while it was gone is unknown, so everything under it counts.
                    self.rescan(Some(&root));
                    self.refresh();
                }
                Err(_) => {
                    if let Some((at, wait)) = self.missing.get_mut(&root) {
                        *wait = (*wait * 2).min(RETRY_MAX);
                        *at = now + *wait;
                    }
                }
            }
        }
    }

    /// After a container stopped: stops watching when none of the app's containers run anymore.
    async fn app_still_runs(&mut self) -> bool {
        if self.scheduler.busy() {
            // Rebuilds and restarts stop containers on purpose; look again once they're done.
            self.check_at = Some(Self::now() + CHECK_DELAY);
            return true;
        }
        self.check_at = None;
        let Ok(backend) = self.env.host.engine(self.env.engine) else { return false };
        match backend.containers().await {
            Ok(all) => all.iter().any(|c| c.compose_project.as_deref() == Some(self.env.name.as_str()) && c.state == ContainerState::Running),
            Err(_) => true,
        }
    }

    fn wake_at(&self) -> Option<Instant> {
        [self.scheduler.deadline(), self.missing.values().map(|(at, _)| *at).min(), self.check_at].into_iter().flatten().min()
    }

    async fn run(mut self, token: CancellationToken, mut fs_rx: UnboundedReceiver<notify::Result<notify::Event>>, mut done_rx: UnboundedReceiver<Done>, mut control_rx: UnboundedReceiver<Control>) {
        let services = self.env.shared.lock_safe().services.clone();
        let syncing = self.rules.iter().filter(|c| c.rule.action.syncs()).count();
        self.env.emit(
            EventKind::Started,
            None,
            match services.as_slice() {
                [one] => format!("Watching {one}"),
                many => format!("Watching {}: {}", plural(many.len(), "service"), many.join(", ")),
            },
            |e| e.detail = Some(format!("{}: {syncing} copy changes in, {} rebuild or restart.", plural(self.rules.len(), "rule"), self.rules.len() - syncing)),
        );
        for (root, mode) in self.roots.clone() {
            if let Err(why) = self.watch(&root, mode) {
                self.lose(root, why);
            }
        }
        let now = Self::now();
        for (i, c) in self.rules.iter().enumerate().filter(|(_, c)| c.rule.initial_sync && c.rule.action.syncs()) {
            let change = if c.filter.root.is_dir() { Change::Tree } else { Change::Path };
            self.scheduler.record(&c.service, i, c.filter.root.clone(), change, false, now);
        }
        self.note_baseline();
        self.refresh();

        let far = || tokio::time::Instant::now() + Duration::from_secs(86_400);
        loop {
            let wake = self.wake_at();
            let sleep = tokio::time::sleep_until(wake.map_or_else(far, tokio::time::Instant::from_std));
            tokio::select! {
                _ = token.cancelled() => break,
                Some(result) = fs_rx.recv() => self.on_fs(result),
                Some(done) = done_rx.recv() => self.on_done(done),
                Some(Control::Check) = control_rx.recv() => {
                    self.check_at.get_or_insert(Self::now() + CHECK_DELAY);
                }
                _ = sleep, if wake.is_some() => {
                    self.dispatch();
                    self.retry_missing();
                    if self.check_at.is_some_and(|at| at <= Self::now()) && !self.app_still_runs().await {
                        let reason = format!("{} isn't running anymore", self.env.name);
                        if let Some(w) = self.env.host.watches() {
                            w.stop_own(self.env.engine, &self.env.name, &self.env.shared, Some(reason));
                        }
                        break;
                    }
                }
            }
        }
        for (t, _) in self.inflight.values() {
            t.cancel();
        }
        // A session replaced by a newer one for the same app stops quietly.
        let reason = self.env.shared.lock_safe().stopped_reason.clone();
        if let Some(reason) = reason {
            self.env.emit(EventKind::Stopped, None, format!("Stopped watching: {reason}"), |_| {});
            self.env.update(WatchState::Stopped, None);
            if let Some(w) = self.env.host.watches() {
                w.ended.lock_safe().insert((self.env.engine, self.env.name.clone()), self.env.shared.clone());
            }
        }
    }

    /// Notes what each syncing rule's folder holds as the session starts, so files deleted while
    /// the watcher wasn't reporting can be found later even if nothing was synced yet. Rules that
    /// sync on start learn it from that sync instead.
    fn note_baseline(&self) {
        let rules: Vec<(usize, sync::Filter, String)> = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, c)| c.rule.action.syncs() && !c.rule.initial_sync)
            .filter_map(|(i, c)| Some((i, c.filter.clone(), c.rule.target.clone()?)))
            .collect();
        if rules.is_empty() {
            return;
        }
        let synced = self.env.synced.clone();
        tauri::async_runtime::spawn_blocking(move || {
            for (i, filter, target) in rules {
                if !filter.root.is_dir() {
                    continue;
                }
                // A folder too big to sync is too big to note; a re-sync of it fails the same way.
                if let Ok(mut walked) = sync::plan(&filter, &target, &[(filter.root.clone(), Change::Tree)].into()) {
                    walked.deletes.clear();
                    synced.lock_safe().entry(i).or_default().record(&walked);
                }
            }
        });
    }
}

// ───────────── Actions ─────────────

async fn container_of(backend: &impl Engine, app: &str, service: &str) -> EngineResult<Option<Container>> {
    Ok(backend.containers().await?.into_iter().find(|c| c.compose_project.as_deref() == Some(app) && c.compose_service.as_deref() == Some(service)))
}

/// Runs one batch for one service, and says how it ended.
async fn execute<H: Host>(env: &Env<H>, rules: &[Compiled], service: &str, batch: Batch, token: CancellationToken, done: &UnboundedSender<Done>) -> Outcome {
    let backend = match env.host.engine(env.engine) {
        Ok(b) => b,
        Err(e) => {
            env.emit(EventKind::Failed, Some(service), format!("Couldn't update {service}"), |ev| ev.detail = Some(e.to_string()));
            return Outcome::Failed;
        }
    };
    if let Some(reason) = &batch.rebuild {
        let reason = shown(&env.project, reason);
        return env.host.rebuild(env, &backend, service, &reason, token, done).await;
    }
    update(env, &backend, rules, service, batch).await
}

/// Copies, then restarts or runs commands as the fired rules ask.
async fn update<H: Host>(env: &Env<H>, backend: &H::Engine, rules: &[Compiled], service: &str, batch: Batch) -> Outcome {
    let fired: Vec<(usize, BTreeMap<PathBuf, Change>)> = batch.rules.into_iter().collect();
    let changed: Vec<PathBuf> = fired.iter().flat_map(|(_, paths)| paths.keys().cloned()).collect();
    let plans: Vec<(usize, sync::Filter, String, BTreeMap<PathBuf, Change>)> = fired
        .iter()
        .filter_map(|(i, paths)| {
            let c = &rules[*i];
            Some((*i, c.filter.clone(), c.rule.target.clone().filter(|_| c.rule.action.syncs())?, paths.clone()))
        })
        .collect();
    let synced = env.synced.clone();
    type Planned = (sync::SyncPlan, Vec<(usize, sync::SyncPlan)>, Vec<u8>);
    let planned = tauri::async_runtime::spawn_blocking(move || -> EngineResult<Planned> {
        let mut all = sync::SyncPlan::default();
        let mut by_rule = Vec::new();
        for (i, filter, target, paths) in plans {
            let mut plan = sync::plan(&filter, &target, &paths)?;
            // The whole folder was walked, as after lost events: what it synced before and no
            // longer holds was deleted meanwhile.
            if paths.get(&filter.root) == Some(&Change::Tree)
                && let Some(before) = synced.lock_safe().get(&i)
            {
                plan.deletes.extend(before.vanished(&plan, &target));
                sync::tidy(&mut plan.deletes);
            }
            if !plan.is_empty() {
                all.extend(plan.clone());
                by_rule.push((i, plan));
            }
        }
        let archive = sync::archive(&all).map_err(|e| EngineError::Io(format!("Quayside couldn't read the changed files: {e}")))?;
        Ok((all, by_rule, archive))
    })
    .await;
    let (plan, by_rule, archive) = match planned {
        Ok(Ok(planned)) => planned,
        Ok(Err(e)) => {
            env.emit(EventKind::Failed, Some(service), format!("Couldn't sync {service}"), |ev| ev.detail = Some(e.to_string()));
            return Outcome::Failed;
        }
        Err(e) => {
            env.emit(EventKind::Failed, Some(service), format!("Couldn't sync {service}"), |ev| ev.detail = Some(e.to_string()));
            return Outcome::Failed;
        }
    };
    let action = |i: &usize| rules[*i].rule.action;
    let synced_rules: Vec<usize> = by_rule.iter().map(|(i, _)| *i).collect();
    let restart = fired.iter().any(|(i, _)| action(i) == WatchAction::Restart) || synced_rules.iter().any(|i| action(i) == WatchAction::SyncRestart);
    let execs: Vec<usize> = synced_rules.iter().copied().filter(|i| action(i) == WatchAction::SyncExec).collect();
    if plan.is_empty() && !restart {
        return Outcome::Finished;
    }

    let container = match container_of(backend, &env.name, service).await {
        Ok(Some(c)) => c,
        Ok(None) => {
            env.emit(EventKind::Failed, Some(service), format!("{service} has no container, so the change wasn't copied"), |ev| {
                ev.detail = Some(format!("Start {} to create it.", env.name));
            });
            return Outcome::Failed;
        }
        Err(e) => {
            env.emit(EventKind::Failed, Some(service), format!("Couldn't find {service}'s container"), |ev| ev.detail = Some(e.to_string()));
            return Outcome::Failed;
        }
    };

    if !plan.is_empty() {
        let started = Instant::now();
        let (files, more) = env.files(changed);
        match sync::apply(backend, &container.id, &plan, archive).await {
            Ok(()) => {
                {
                    let mut synced = env.synced.lock_safe();
                    for (i, p) in &by_rule {
                        synced.entry(*i).or_default().record(p);
                    }
                }
                let copied = plan.copies.len() + plan.folders.len();
                let removed = plan.deletes.len();
                let message = match (copied, removed) {
                    (1, 0) => format!("Synced {} to {service}", plan.copies.first().map_or_else(|| "a folder".to_string(), |(p, _)| shown(&env.project, p))),
                    (n, 0) => format!("Synced {} to {service}", plural(n, "file")),
                    (0, r) => format!("Removed {} from {service}", plural(r, "file")),
                    (n, r) => format!("Synced {} to {service} and removed {r}", plural(n, "file")),
                };
                env.emit(EventKind::Synced, Some(service), message, |ev| {
                    ev.files = files;
                    ev.more_files = more;
                    ev.took_ms = Some(started.elapsed().as_millis() as u64);
                });
            }
            Err(e) => {
                env.emit(EventKind::Failed, Some(service), format!("Couldn't sync {service}"), |ev| {
                    ev.detail = Some(e.to_string());
                    ev.files = files;
                    ev.more_files = more;
                });
                return Outcome::Failed;
            }
        }
    }

    let mut outcome = Outcome::Finished;
    if restart {
        env.update(WatchState::Working, Some(format!("Restarting {service}")));
        let started = Instant::now();
        let acting = crate::timeline::acting(
            env.engine,
            crate::timeline::Target::container(&container.id, Some(&container.name)),
            crate::timeline::Expect::Restart,
            crate::timeline::Actor::Watch,
        );
        let restarted = backend.container_action(&container.id, ContainerAction::Restart).await;
        drop(acting);
        match restarted {
            Ok(()) => {
                let took = started.elapsed();
                env.emit(EventKind::Restarted, Some(service), format!("Restarted {service}"), |ev| {
                    ev.took_ms = Some(took.as_millis() as u64);
                    // Engines wait 10 seconds for a process that ignores SIGTERM before they kill it.
                    if took >= Duration::from_secs(9) {
                        ev.detail = Some(format!(
                            "{service} took {} seconds to stop, which usually means its process ignores SIGTERM (Node.js and Python do when they're the container's first process), so the engine waited before stopping it. Handling SIGTERM, or running under an init such as tini, makes restarts quick.",
                            took.as_secs()
                        ));
                    }
                });
            }
            Err(e) => {
                outcome = Outcome::Failed;
                env.emit(EventKind::Failed, Some(service), format!("Couldn't restart {service}"), |ev| ev.detail = Some(e.to_string()));
            }
        }
    }

    for i in execs {
        let Some(exec) = &rules[i].rule.exec else { continue };
        let mut args: Vec<String> = vec!["exec".into()];
        if let Some(user) = &exec.user {
            args.extend(["--user".into(), user.clone()]);
        }
        if let Some(dir) = &exec.working_dir {
            args.extend(["--workdir".into(), dir.clone()]);
        }
        for (k, v) in &exec.environment {
            args.extend(["--env".into(), format!("{k}={v}")]);
        }
        args.push(container.id.clone());
        args.extend(exec.command.iter().cloned());
        let shown_command = exec.command.join(" ");
        env.update(WatchState::Working, Some(format!("Running {shown_command} in {service}")));
        let started = Instant::now();
        match backend.run(args, ACTION_TIMEOUT).await {
            Ok(_) => env.emit(EventKind::Ran, Some(service), format!("Ran {shown_command} in {service}"), |ev| ev.took_ms = Some(started.elapsed().as_millis() as u64)),
            Err(e) => {
                outcome = Outcome::Failed;
                env.emit(EventKind::Failed, Some(service), format!("{shown_command} failed in {service}"), |ev| ev.detail = Some(e.to_string()));
            }
        }
    }
    outcome
}

/// Rebuilds the service's image through the build history, then recreates its container.
async fn rebuild(env: &Env, backend: &Backend, service: &str, reason: &str, token: CancellationToken, done: &UnboundedSender<Done>) -> Outcome {
    let Some(spec) = env.project.service(service).and_then(|s| crate::apps::build_spec(&env.project, s)) else {
        env.emit(EventKind::Failed, Some(service), format!("{service} has no build section, so it can't be rebuilt"), |_| {});
        return Outcome::Failed;
    };
    let state = env.host.state::<AppState>();
    let job_id = format!("watch-{:x}-{}", now_ms(), NEXT_JOB.fetch_add(1, Ordering::Relaxed));
    let job_token = match state.start_job(&job_id) {
        Ok(t) => t,
        Err(e) => {
            env.emit(EventKind::Failed, Some(service), format!("Couldn't rebuild {service}"), |ev| ev.detail = Some(e.to_string()));
            return Outcome::Failed;
        }
    };
    // Superseding cancels the batch's token; that stops the build the same way Cancel in Activity does.
    let link = {
        let (batch, job) = (token.clone(), job_token.clone());
        tauri::async_runtime::spawn(async move {
            batch.cancelled().await;
            job.cancel();
        })
    };
    let started = Instant::now();
    env.emit(EventKind::Rebuilding, Some(service), format!("Rebuilding {service} because {reason} changed"), |ev| ev.job_id = Some(job_id.clone()));
    let (app, engine, title) = (env.host.clone(), env.engine, format!("Rebuild {service}"));
    let result = crate::builds::run(backend, &state.data_dir(), &job_id, &spec, job_token, |progress| {
        let _ = app.emit(EVENT_BUILD, BuildNotice { job_id: job_id.clone(), title: title.clone(), engine, progress: progress.clone() });
    })
    .await;
    link.abort();
    match result {
        Ok(()) => {}
        Err(EngineError::Cancelled) => {
            state.finish_job(&job_id);
            // The batch's token is cancelled when newer changes supersede it or the session stops;
            // otherwise the job was cancelled from Activity.
            let message = if env.session.is_cancelled() {
                format!("Stopped rebuilding {service}")
            } else if token.is_cancelled() {
                format!("Starting {service}'s rebuild over with the latest changes")
            } else {
                format!("Cancelled {service}'s rebuild")
            };
            env.emit(EventKind::Cancelled, Some(service), message, |ev| ev.job_id = Some(job_id.clone()));
            return Outcome::Cancelled;
        }
        Err(e) => {
            state.finish_job(&job_id);
            crate::timeline::rebuild_failed(
                env.engine,
                &env.project.name,
                service,
                &e.to_string(),
                crate::timeline::Scope::new(crate::timeline::Actor::Watch).files(vec![reason.to_string()]),
            );
            env.emit(EventKind::Failed, Some(service), format!("Couldn't rebuild {service}"), |ev| {
                ev.detail = Some(e.to_string());
                ev.job_id = Some(job_id.clone());
            });
            return Outcome::Failed;
        }
    }

    let _ = done.send(Done::Committed(service.to_string()));
    env.update(WatchState::Working, Some(format!("Recreating {service}")));
    // Replacing containers runs to the end even if the job is cancelled now, so the app isn't left half done.
    let scope = crate::timeline::Scope::new(crate::timeline::Actor::Watch).kind(crate::timeline::Kind::Rebuild).files(vec![reason.to_string()]);
    let result = crate::timeline::by(scope, crate::apps::recreate(backend, &env.project, &[service.to_string()], &CancellationToken::new(), &mut |_| {})).await;
    state.finish_job(&job_id);
    let took = Some(started.elapsed().as_millis() as u64);
    match result {
        Ok(fresh) if fresh.is_empty() => env.emit(EventKind::Rebuilt, Some(service), format!("Rebuilt {service}; the image didn't change, so its container kept running"), |ev| {
            ev.job_id = Some(job_id.clone());
            ev.took_ms = took;
        }),
        Ok(fresh) => env.emit(EventKind::Rebuilt, Some(service), format!("Rebuilt {service} and recreated {}", if fresh.len() == 1 { "its container".to_string() } else { fresh.join(", ") }), |ev| {
            ev.job_id = Some(job_id.clone());
            ev.took_ms = took;
        }),
        Err(e) => {
            env.emit(EventKind::Failed, Some(service), format!("Rebuilt {service}, but couldn't recreate its container"), |ev| {
                ev.detail = Some(e.to_string());
                ev.job_id = Some(job_id.clone());
            });
            return Outcome::Failed;
        }
    }
    Outcome::Finished
}

// ───────────── Starting and stopping ─────────────

/// Starts watching an app, replacing any session it already has.
pub async fn start(app: &AppHandle, engine: EngineKind, name: &str, file: &str) -> EngineResult<WatchStatus> {
    let state = app.state::<AppState>();
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let project = compose::load(Path::new(file))?;
    let spec = crate::apps::watch_spec(&data_dir, engine, Path::new(file))?;
    if spec.is_empty() {
        return Err(EngineError::InvalidInput(format!("{name} has no develop.watch rules Quayside can follow yet. Add some to its compose file and Watch follows them.")));
    }
    let containers = backend.containers().await?;
    if !containers.iter().any(|c| c.compose_project.as_deref() == Some(name) && c.state == ContainerState::Running) {
        return Err(EngineError::InvalidInput(format!("Start {name} first. Watch keeps its running containers up to date as you edit.")));
    }

    let rules = compile(&spec);
    let roots = roots(&rules);
    let (fs_tx, fs_rx) = mpsc::unbounded_channel();
    let watcher = notify::recommended_watcher(move |result| {
        let _ = fs_tx.send(result);
    })
    .map_err(|e| EngineError::Io(format!("Quayside couldn't start watching files: {e}")))?;

    let watches = app.state::<Watches>();
    let shared = Arc::new(Mutex::new(Shared {
        engine,
        app: name.to_string(),
        file: project.file.clone(),
        services: spec.workloads.iter().map(|w| w.name.clone()).collect(),
        started_ms: now_ms(),
        state: WatchState::Watching,
        activity: None,
        stopped_reason: None,
        events: VecDeque::new(),
    }));
    let token = CancellationToken::new();
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = mpsc::unbounded_channel();
    watches.replace(engine, name, Session { shared: shared.clone(), token: token.clone(), control: control_tx });
    watches.ended.lock_safe().remove(&(engine, name.to_string()));
    set_remembered(&data_dir, engine, name, Some(&project.file));

    let runner = Runner {
        env: Env { host: app.clone(), engine, name: name.to_string(), project: Arc::new(project), shared: shared.clone(), session: token.clone(), synced: Default::default() },
        rules: Arc::new(rules),
        watcher,
        roots,
        missing: BTreeMap::new(),
        scheduler: Scheduler::default(),
        inflight: HashMap::new(),
        prints: fingerprint::Fingerprints::default(),
        check_at: None,
        done_tx,
    };
    tauri::async_runtime::spawn(runner.run(token, fs_rx, done_rx, control_rx));
    let status = shared.lock_safe().status(true);
    Ok(status)
}

/// Stops every session, as when the engine changes or Quayside quits. Each app's choice to watch is
/// kept, so starting it from Quayside again resumes watching.
pub fn stop_all(app: &AppHandle, reason: &str) {
    let Some(watches) = app.try_state::<Watches>() else { return };
    let keys: Vec<Key> = watches.sessions.lock_safe().keys().cloned().collect();
    for (engine, name) in keys {
        watches.stop(engine, &name, Some(reason.to_string()));
    }
}

/// Whether Watch follows any app now.
pub fn any_running(app: &AppHandle) -> bool {
    app.try_state::<Watches>().is_some_and(|w| !w.sessions.lock_safe().is_empty())
}

/// A container stopped somewhere on the engine: sessions on it check whether their app still runs.
/// Costs nothing while nothing is watched.
pub fn on_engine_event(app: &AppHandle, event: &EngineEvent) {
    if event.object_type != "container" {
        return;
    }
    let verb = event.action.split([':', ' ']).next().unwrap_or_default();
    if !matches!(verb, "die" | "stop" | "kill" | "destroy" | "remove" | "oom") {
        return;
    }
    let Some(watches) = app.try_state::<Watches>() else { return };
    for ((engine, _), session) in watches.sessions.lock_safe().iter() {
        if *engine == event.engine {
            let _ = session.control.send(Control::Check);
        }
    }
}

/// Before an app action: stopping or removing the app stops watching it (the choice to watch stays).
pub fn before_app_action(app: &AppHandle, engine: EngineKind, name: &str, action: AppAction) {
    let reason = match action {
        AppAction::Stop => format!("you stopped {name}"),
        AppAction::Down => format!("you removed {name}"),
        _ => return,
    };
    if let Some(watches) = app.try_state::<Watches>() {
        watches.stop(engine, name, Some(reason));
    }
}

/// After an app action succeeds: starting the app resumes watching it if you'd turned Watch on, and
/// Apply Changes restarts a session so it follows the compose file's latest rules.
pub async fn after_app_action(app: &AppHandle, engine: EngineKind, name: &str, file: Option<&str>, action: AppAction) {
    if !matches!(action, AppAction::Up | AppAction::Start | AppAction::Restart) {
        return;
    }
    let Some(watches) = app.try_state::<Watches>() else { return };
    let active = watches.active(engine, name);
    let data_dir = app.state::<AppState>().data_dir();
    let saved = remembered(&data_dir).into_iter().find(|r| r.engine == engine && r.app == name).map(|r| r.file);
    if !starts_after(action, active, saved.is_some()) {
        return;
    }
    let Some(file) = file.map(str::to_string).or(saved) else { return };
    if let Err(e) = start(app, engine, name, &file).await {
        crate::telemetry::warn("resume watch", name, &e.to_string());
    }
}

/// Whether an app action that succeeded starts a session: Up (Apply Changes) replaces one that's
/// running, and Up, Start and Restart resume one you'd turned on that isn't running (a restart that
/// took a while may have stopped it).
fn starts_after(action: AppAction, active: bool, remembered: bool) -> bool {
    match action {
        AppAction::Up => active || remembered,
        AppAction::Start | AppAction::Restart => !active && remembered,
        _ => false,
    }
}

// ───────────── Commands ─────────────

/// Every app being watched on an engine, and the last session of each that stopped.
#[crate::telemetry::command]
pub fn watch_list(watches: State<'_, Watches>, state: State<'_, AppState>, engine: EngineKind) -> Vec<WatchStatus> {
    let saved = remembered(&state.data_dir());
    let is_saved = |app: &str| saved.iter().any(|r| r.engine == engine && r.app == app);
    let mut list: Vec<WatchStatus> = Vec::new();
    for ((e, name), session) in watches.sessions.lock_safe().iter() {
        if *e == engine {
            list.push(session.shared.lock_safe().status(is_saved(name)));
        }
    }
    for ((e, name), shared) in watches.ended.lock_safe().iter() {
        if *e == engine && !list.iter().any(|s| &s.app == name) {
            let mut status = shared.lock_safe().status(is_saved(name));
            status.state = WatchState::Stopped;
            list.push(status);
        }
    }
    list.sort_by(|a, b| a.app.cmp(&b.app));
    list
}

#[crate::telemetry::command]
pub async fn watch_start(app: AppHandle, engine: EngineKind, name: String, file: String) -> EngineResult<WatchStatus> {
    start(&app, engine, &name, &file).await
}

/// Turns Watch off for an app, and forgets that it was on.
#[crate::telemetry::command]
pub fn watch_stop(watches: State<'_, Watches>, state: State<'_, AppState>, engine: EngineKind, name: String) {
    watches.stop(engine, &name, Some("you turned Watch off".into()));
    set_remembered(&state.data_dir(), engine, &name, None);
}

/// Suggested watch rules for an app's services built from source.
#[crate::telemetry::command]
pub fn watch_proposal(file: String) -> EngineResult<propose::Proposal> {
    propose::propose(Path::new(&file))
}

/// Adds the suggested rules to the compose file, if it hasn't changed since they were suggested.
#[crate::telemetry::command]
pub fn watch_apply(file: String, hash: String) -> EngineResult<()> {
    let path = Path::new(&file);
    let engine = crate::timeline::followed().filter(|_| crate::timeline::recording());
    let before = engine.and_then(|_| compose::find_file(path).ok()).and_then(|f| std::fs::read_to_string(f).ok());
    propose::apply(path, &hash)?;
    if let (Some(engine), Some(before)) = (engine, before)
        && let Ok(project) = compose::load(path)
    {
        let file = Path::new(&project.file);
        let title = crate::timeline::edited_title(file, "Added watch rules to");
        crate::timeline::file_edited(engine, &project.name, file, Some(&before), Some(&project.source), &title, crate::timeline::Actor::You, None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watch_list_remembered_by_0_1_2_still_loads() {
        let list: Vec<Remembered> = crate::persist::fixtures::load("v0.1.2/watch.json");
        assert_eq!(
            list,
            vec![Remembered { engine: EngineKind::Wslc, app: "storefront".into(), file: r"C:\Users\ana\src\storefront\compose.yaml".into() }]
        );
    }

    fn rule(action: WatchAction, path: &str, target: Option<&str>) -> WatchRule {
        WatchRule { action, path: path.into(), target: target.map(str::to_string), ignore: Vec::new(), include: Vec::new(), initial_sync: false, exec: None }
    }

    #[test]
    fn nested_paths_share_one_recursive_watch() {
        use crate::engine::native;
        let spec = WatchSpec {
            workloads: vec![crate::appmodel::WatchedWorkload {
                name: "web".into(),
                context: None,
                rules: vec![
                    rule(WatchAction::Sync, &native(r"C:\shop\web\src"), Some("/app/src")),
                    rule(WatchAction::Rebuild, &native(r"C:\shop\web\src\package.json"), None),
                    rule(WatchAction::Sync, &native(r"C:\shop\web"), Some("/app")),
                    rule(WatchAction::Sync, &native(r"C:\shop\web\src"), Some("/srv")),
                    rule(WatchAction::Sync, &native(r"C:\shop\api"), Some("/api")),
                ],
            }],
            issues: Vec::new(),
        };
        let roots: Vec<PathBuf> = roots(&compile(&spec)).into_iter().map(|(p, _)| p).collect();
        assert_eq!(roots, [PathBuf::from(native(r"C:\shop\web")), PathBuf::from(native(r"C:\shop\api"))]);
    }

    /// The real watcher on this PC: what a save, a new folder of files, a rename and a delete look
    /// like by the time they reach `classify`. Run with `cargo test -- --ignored live_file_events`.
    #[test]
    #[ignore = "watches a temporary folder with the OS's file watcher"]
    fn live_file_events() {
        let dir = std::env::temp_dir().join(format!("quayside-test-watch-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx).unwrap();
        watcher.watch(&dir, RecursiveMode::Recursive).unwrap();
        std::thread::sleep(Duration::from_millis(200));

        std::fs::write(dir.join("a.txt"), "two").unwrap();
        std::fs::create_dir_all(dir.join("new/deep")).unwrap();
        std::fs::write(dir.join("new/deep/b.txt"), "b").unwrap();
        std::fs::rename(dir.join("new"), dir.join("moved")).unwrap();
        std::fs::remove_file(dir.join("a.txt")).unwrap();

        let mut seen: BTreeMap<String, (Change, bool)> = BTreeMap::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Ok(event) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            for (path, change, removed) in classify(&event.unwrap()) {
                let entry = seen.entry(sync::relative(&dir, &path).unwrap()).or_insert((change, removed));
                *entry = (entry.0.max(change), removed);
            }
        }
        eprintln!("{seen:?}");
        assert_eq!(seen.get("a.txt"), Some(&(Change::Path, true)), "saved, then deleted");
        assert_eq!(seen.get("moved"), Some(&(Change::Tree, false)), "a folder renamed into place is copied whole");
        assert!(seen.get("new").is_some_and(|(_, removed)| !removed) || seen.contains_key("new"), "the old name is reported so it can be deleted");
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    crate::live::on_every_engine!(live_compose_watch, live_sync);

    /// The whole loop with a small Compose app: up, sync a change through its rule, rebuild through
    /// the build history and recreate, then down. Run with
    /// `cargo test --lib -- --ignored live_compose_watch --nocapture`.
    async fn live_compose_watch(backend: crate::engine::Backend) {
        crate::live::ensure_image(&backend, "node:22-alpine").await;
        let dir = crate::live::temp_dir("compose");
        std::fs::create_dir_all(dir.join("web/public")).unwrap();
        std::fs::write(dir.join("web/Dockerfile"), "FROM node:22-alpine\nWORKDIR /app\nCOPY package.json ./\nCOPY public ./public\nCMD [\"sleep\", \"600\"]\n").unwrap();
        std::fs::write(dir.join("web/package.json"), r#"{"version":"1.0.0"}"#).unwrap();
        std::fs::write(dir.join("web/public/index.html"), "one").unwrap();
        let name = crate::live::name();
        std::fs::write(
            dir.join("compose.yaml"),
            format!("name: {name}\nservices:\n  web:\n    build: ./web\n    develop:\n      watch:\n        - action: sync\n          path: ./web/public\n          target: /app/public\n        - action: rebuild\n          path: ./web/package.json\n"),
        )
        .unwrap();
        let project = compose::load(&dir.join("compose.yaml")).unwrap();
        let token = CancellationToken::new();
        let started = Instant::now();
        crate::apps::up(&backend, &project, false, &token, &mut |line| eprintln!("up: {line}")).await.unwrap();
        eprintln!("up {:?}", started.elapsed());
        let id = || async { container_of(&backend, &name, "web").await.unwrap().expect("web is running").id };
        let cat = |id: String, path: &'static str| {
            let backend = backend.clone();
            async move { backend.run(vec!["exec".into(), id, "cat".into(), path.into()], ACTION_TIMEOUT).await.unwrap() }
        };

        let rules = compile(&WatchSpec::from_compose(&project));
        assert_eq!(rules.len(), 2);
        std::fs::write(dir.join("web/public/index.html"), "two").unwrap();
        let changes: BTreeMap<PathBuf, Change> = [(dir.join("web/public/index.html"), Change::Path)].into();
        let plan = sync::plan(&rules[0].filter, rules[0].rule.target.as_deref().unwrap(), &changes).unwrap();
        let before = id().await;
        let started = Instant::now();
        sync::apply(&backend, &before, &plan, sync::archive(&plan).unwrap()).await.unwrap();
        eprintln!("sync {:?}", started.elapsed());
        assert_eq!(cat(before.clone(), "/app/public/index.html").await, "two");

        std::fs::write(dir.join("web/package.json"), r#"{"version":"2.0.0"}"#).unwrap();
        // The rebuild moves the image's name to the new image and leaves this one without a name, so
        // it's registered by its ID.
        let image = project.image(project.service("web").unwrap());
        let first = backend
            .images()
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|i| i.repository.as_deref().is_some_and(|r| r.trim_start_matches("localhost/") == image));
        if let Some(first) = first {
            crate::live::made(crate::live::Made::Image(first.id));
        }
        let data = dir.join("data");
        let spec = crate::apps::build_spec(&project, project.service("web").unwrap()).unwrap();
        let started = Instant::now();
        crate::builds::run(&backend, &data, "watch-live", &spec, token.clone(), |_| {}).await.unwrap();
        let fresh = crate::apps::recreate(&backend, &project, &["web".to_string()], &token, &mut |line| eprintln!("recreate: {line}")).await.unwrap();
        eprintln!("rebuild and recreate {:?}", started.elapsed());
        assert_eq!(fresh, ["web"]);
        let after = id().await;
        assert_ne!(before, after, "a new container from the new image");
        assert!(cat(after, "/app/package.json").await.contains("2.0.0"));
        assert_eq!(crate::builds::get(&data, "watch-live", |_| false).unwrap().status, crate::builds::BuildStatus::Succeeded, "in the build history");
        let unchanged = crate::apps::recreate(&backend, &project, &["web".to_string()], &token, &mut |_| {}).await.unwrap();
        assert!(unchanged.is_empty(), "the same image keeps its container");

        crate::apps::down(&backend, &name, Some(&project), true, &token, &mut |_| {}).await.unwrap();
        let _ = backend.remove(crate::engine::ObjectType::Image, &project.image(project.service("web").unwrap()), true).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Syncs, deletes and restarts in a running container. Run with
    /// `cargo test --lib -- --ignored live_sync`.
    async fn live_sync(backend: crate::engine::Backend) {
        crate::live::ensure_image(&backend, "node:22-alpine").await;
        let dir = crate::live::temp_dir("sync");
        std::fs::create_dir_all(dir.join("public/css")).unwrap();
        std::fs::write(dir.join("public/index.html"), "<h1>one</h1>").unwrap();
        let name = crate::live::name();
        let id = backend
            .run(vec!["run".into(), "-d".into(), "--name".into(), name.clone(), "node:22-alpine".into(), "sleep".into(), "300".into()], ACTION_TIMEOUT)
            .await
            .unwrap()
            .trim()
            .to_string();

        let filter = sync::Filter { root: dir.join("public"), ..Default::default() };
        std::fs::write(dir.join("public/css/site.css"), "body{}").unwrap();
        let changes: BTreeMap<PathBuf, Change> = [(dir.join("public"), Change::Tree)].into();
        let plan = sync::plan(&filter, "/app/public", &changes).unwrap();
        let started = Instant::now();
        sync::apply(&backend, &id, &plan, sync::archive(&plan).unwrap()).await.unwrap();
        let first = started.elapsed();
        let read = |path: &'static str| {
            let backend = backend.clone();
            let id = id.clone();
            async move { backend.run(vec!["exec".into(), id, "cat".into(), path.into()], ACTION_TIMEOUT).await }
        };
        assert_eq!(read("/app/public/index.html").await.unwrap(), "<h1>one</h1>");
        assert_eq!(read("/app/public/css/site.css").await.unwrap(), "body{}");

        std::fs::remove_file(dir.join("public/css/site.css")).unwrap();
        std::fs::write(dir.join("public/index.html"), "<h1>two</h1>").unwrap();
        let changes: BTreeMap<PathBuf, Change> = [(dir.join("public/css/site.css"), Change::Path), (dir.join("public/index.html"), Change::Path)].into();
        let plan = sync::plan(&filter, "/app/public", &changes).unwrap();
        sync::apply(&backend, &id, &plan, sync::archive(&plan).unwrap()).await.unwrap();
        assert_eq!(read("/app/public/index.html").await.unwrap(), "<h1>two</h1>");
        assert!(read("/app/public/css/site.css").await.is_err(), "deleted on this PC, deleted in the container");

        let started = Instant::now();
        backend.container_action(&id, ContainerAction::Restart).await.unwrap();
        eprintln!("first sync {first:?}, restart {:?}", started.elapsed());
        let _ = backend.remove(crate::engine::ObjectType::Container, &id, true).await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
