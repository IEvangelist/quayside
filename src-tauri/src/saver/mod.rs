//! Resource saver (docs/specs/w2-resource-saver.md): when the engine in use has had no running
//! containers, no Docker API traffic and no work from Quayside, agents or the command line for a
//! while (10 minutes unless Settings says otherwise), Quayside stops it, and starts it again when
//! something needs it. Docker clients wait in the Docker API endpoint while it wakes, for up to 30
//! seconds; an action in Quayside wakes it first; agents and the command line wake it too.
//!
//! Nothing polls. The idle clock (`idle`) moves on engine events, on requests through the Docker API
//! endpoint and on calls into Quayside; one timer sleeps until the engine would rest. It lists the
//! engine's running containers once when it starts following an engine and once more before it
//! rests, in case an event went missing. With the Labs flag off, none of this runs: the endpoint and
//! the event stream check one atomic and carry on.
//!
//! How each engine rests is in `engines`.

pub mod commands;
pub(crate) mod engines;
pub(crate) mod idle;
#[cfg(test)]
mod live;
mod settings;
#[cfg(test)]
mod tests;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::{
    sync::{Notify, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

pub use engines::Plan;
pub use engines::connection_of;
use engines::{Rested, Skip};
use idle::Idle;
pub use settings::Settings;

use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{EngineEvent, EngineKind},
    },
    features::{self, FeatureId},
    locks::{LockExt, RwLockExt},
    state::AppState,
    telemetry::{Health, HealthCheck},
};

/// Sent to the window with the whole view whenever anything in it changes.
pub const EVENT: &str = "resource-saver://changed";
/// How long a Docker client waits for the engine to wake before its request fails.
pub const CLIENT_WAIT: Duration = Duration::from_secs(30);
/// Between letting go of the engine and stopping it: reads already on their way finish first.
const GRACE: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_millis(1500) };
/// Rests and wakes kept for Settings and Diagnostics.
const HISTORY: usize = 10;

static ON: AtomicBool = AtomicBool::new(false);
static SAVER: RwLock<Option<Arc<Saver>>> = RwLock::new(None);

/// Whether Resource saver runs now: one relaxed load, so every request and engine event can ask.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Where the engine is in its rest.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Awake,
    /// Letting go of the engine and stopping it.
    Stopping,
    Resting,
    Waking,
}

/// What woke the engine, or asked it to rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waker {
    /// An action in Quayside's window, or Wake Now.
    Quayside,
    /// A Docker client, by its program's name when Quayside could tell.
    Client(Option<String>),
    /// An agent, by its MCP client's name.
    Agent(String),
    CommandLine,
    /// A scheduled volume backup.
    Schedule,
}

impl Waker {
    /// Who, for "Waking Docker Engine for docker". None for the window itself.
    pub fn label(&self) -> Option<String> {
        match self {
            Waker::Quayside => None,
            Waker::Client(Some(name)) => Some(name.clone()),
            Waker::Client(None) => Some("a Docker client".into()),
            Waker::Agent(name) => Some(name.clone()),
            Waker::CommandLine => Some("the command line".into()),
            Waker::Schedule => Some("a scheduled backup".into()),
        }
    }
}

/// The engine operations the saver needs, so tests can stand in for an engine.
#[async_trait::async_trait]
pub(crate) trait Engine: Send + Sync {
    fn kind(&self) -> EngineKind;
    fn plan(&self) -> Plan;
    /// The ids of containers running, paused or restarting.
    async fn running(&self) -> EngineResult<Vec<String>>;
    async fn rest(&self) -> EngineResult<Result<Rested, Skip>>;
    /// Starts it again. The containers running then, when starting it listed them.
    async fn wake(&self) -> EngineResult<Option<Vec<String>>>;
    /// Takes up (true) or lets go of (false) what Quayside keeps open to the engine: its event
    /// stream and the Docker API endpoint's ready connections.
    fn hold(&self, held: bool);
    /// Why the engine should stay awake although it's idle: a job, Watch, the cluster.
    fn kept_awake(&self, settings: &Settings) -> Option<String>;
    /// The WSL distro or Podman machine it runs in, when it rests by stopping one.
    fn machine(&self) -> Option<String> {
        match self.plan() {
            Plan::Distro { distro } if !distro.is_empty() => Some(distro),
            _ => None,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RestNote {
    pub engine: EngineKind,
    pub at_ms: u64,
    /// Memory the engine's processes held when it stopped, when Quayside could read it.
    pub freed_bytes: Option<u64>,
    /// Minutes it sat idle first; none when someone asked.
    pub idle_minutes: Option<u32>,
    /// Who asked, when someone did.
    pub by: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WakeNote {
    pub engine: EngineKind,
    pub at_ms: u64,
    pub took_ms: u64,
    pub by: Option<String>,
    /// What waking this engine should take at most.
    pub budget_ms: Option<u64>,
}

struct Tracked {
    engine: Arc<dyn Engine>,
    generation: u64,
    idle: Idle,
    phase: Phase,
    phase_at: SystemTime,
    waker: Option<Waker>,
    /// Why it didn't rest last time it could have.
    skipped: Option<String>,
    /// Why the last rest or wake failed.
    error: Option<String>,
    timer: CancellationToken,
}

#[derive(Default)]
struct State {
    settings: Settings,
    path: Option<PathBuf>,
    tracked: Option<Tracked>,
    rests: VecDeque<RestNote>,
    wakes: VecDeque<WakeNote>,
}

type Emit = Box<dyn Fn(View) + Send + Sync>;

pub(crate) struct Saver {
    state: Mutex<State>,
    /// Wakes the idle timer to look at its deadline again.
    notify: Notify,
    /// Bumped on every change of phase, for whoever waits on a wake.
    phases: watch::Sender<u64>,
    emit: Emit,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn ms_of(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn push<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() == HISTORY {
        list.pop_back();
    }
    list.push_front(item);
}

/// How the window shows one engine here.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineView {
    pub engine: EngineKind,
    pub rests: bool,
    /// What resting does, or why it doesn't.
    pub how: String,
    pub minutes: u32,
    /// WSL Containers' own idle timeout, in seconds.
    pub own_idle_seconds: Option<u32>,
    pub budget_ms: Option<u64>,
}

/// The engine in use, as the saver follows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveView {
    pub engine: EngineKind,
    pub generation: u64,
    pub phase: Phase,
    /// When the phase began.
    pub since_ms: u64,
    /// When it rests if nothing happens first; none while it's in use or can't rest.
    pub rests_at_ms: Option<u64>,
    /// What keeps it in use now.
    pub in_use: Option<String>,
    /// Who is waking it, or woke it last.
    pub waker: Option<String>,
    pub skipped: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub on: bool,
    pub settings: Settings,
    pub engines: Vec<EngineView>,
    pub active: Option<ActiveView>,
    pub last_rest: Option<RestNote>,
    pub last_wake: Option<WakeNote>,
    pub wakes: Vec<WakeNote>,
}

/// What a [`Busy`] holds the engine for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// A Docker client's request, until it ends.
    Request,
    /// A USB device attached to WSL, until it's detached.
    Device,
}

/// Keeps the engine in use while a Docker client's request is open, or while a USB device is
/// attached to WSL, until dropped.
pub struct Busy {
    saver: Arc<Saver>,
    generation: u64,
    hold: Hold,
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut state = self.saver.state.lock_safe();
        if let Some(t) = state.tracked.as_mut().filter(|t| t.generation == self.generation) {
            match self.hold {
                Hold::Request => t.idle.end(Instant::now()),
                Hold::Device => t.idle.detach(Instant::now()),
            }
        }
        drop(state);
        // A device's hold changes what Settings says keeps the engine in use; requests come and
        // go too often to say each one.
        if self.hold == Hold::Device {
            self.saver.changed();
        } else {
            self.saver.notify.notify_one();
        }
    }
}

impl Saver {
    pub(crate) fn new(settings: Settings, path: Option<PathBuf>, emit: Emit) -> Arc<Self> {
        Arc::new(Self { state: Mutex::new(State { settings, path, ..Default::default() }), notify: Notify::new(), phases: watch::channel(0).0, emit })
    }

    fn view_of(&self, state: &State, on: bool) -> View {
        let tracked_kind = state.tracked.as_ref().map(|t| t.engine.kind());
        let engines = crate::engine::shown_here()
            .map(|kind| {
                let plan = match &state.tracked {
                    Some(t) if t.engine.kind() == kind => t.engine.plan(),
                    _ => engines::plan_for_kind(kind),
                };
                EngineView {
                    engine: kind,
                    rests: plan.rests(),
                    how: plan.how(),
                    minutes: state.settings.minutes(kind),
                    own_idle_seconds: match &plan {
                        Plan::Release { idle_seconds } => Some(*idle_seconds),
                        _ => None,
                    },
                    budget_ms: plan.budget().map(|b| b.as_millis() as u64),
                }
            })
            .collect();
        let now = Instant::now();
        let active = state.tracked.as_ref().map(|t| ActiveView {
            engine: t.engine.kind(),
            generation: t.generation,
            phase: t.phase,
            since_ms: ms_of(t.phase_at),
            rests_at_ms: (t.phase == Phase::Awake && t.engine.plan().rests())
                .then(|| t.idle.deadline())
                .flatten()
                .map(|at| now_ms() + at.saturating_duration_since(now).as_millis() as u64),
            in_use: t.idle.in_use().map(|u| u.describe()),
            waker: t.waker.as_ref().and_then(Waker::label),
            skipped: t.skipped.clone(),
            error: t.error.clone(),
        });
        let last_rest = state.rests.iter().find(|r| Some(r.engine) == tracked_kind).cloned();
        let last_wake = state.wakes.iter().find(|w| Some(w.engine) == tracked_kind).cloned();
        View { on, settings: state.settings.clone(), engines, active, last_rest, last_wake, wakes: state.wakes.iter().cloned().collect() }
    }

    pub(crate) fn view(&self) -> View {
        let state = self.state.lock_safe();
        self.view_of(&state, on())
    }

    /// Tells the window and every waiter that something changed.
    fn changed(&self) {
        let view = self.view();
        self.phases.send_modify(|n| *n = n.wrapping_add(1));
        self.notify.notify_one();
        (self.emit)(view);
    }

    pub(crate) fn settings(&self) -> Settings {
        self.state.lock_safe().settings.clone()
    }

    pub(crate) fn set_settings(&self, settings: Settings) -> EngineResult<()> {
        settings.check()?;
        let path = self.state.lock_safe().path.clone();
        if let Some(path) = &path {
            crate::persist::write_json(path, &settings).map_err(|e| EngineError::Io(format!("Quayside couldn't save Resource saver's settings: {e}")))?;
        }
        {
            let mut state = self.state.lock_safe();
            if let Some(t) = state.tracked.as_mut() {
                t.idle.set_after(settings.idle_after(t.engine.kind()));
            }
            state.settings = settings;
        }
        self.changed();
        Ok(())
    }

    /// Follows `engine`, in place of whatever was followed. Its running containers are read once.
    pub(crate) fn track(self: &Arc<Self>, engine: Arc<dyn Engine>, generation: u64) {
        let timer = CancellationToken::new();
        let rests = engine.plan().rests();
        {
            let mut state = self.state.lock_safe();
            let after = state.settings.idle_after(engine.kind());
            if let Some(old) = state.tracked.take() {
                old.timer.cancel();
            }
            state.tracked = Some(Tracked {
                engine: engine.clone(),
                generation,
                idle: Idle::new(after, Instant::now()),
                phase: Phase::Awake,
                phase_at: SystemTime::now(),
                waker: None,
                skipped: None,
                error: None,
                timer: timer.clone(),
            });
        }
        self.changed();
        if !rests {
            return;
        }
        let saver = self.clone();
        tokio::spawn(async move {
            if let Ok(running) = engine.running().await {
                saver.with(generation, |t| t.idle.seed(running, Instant::now()));
                saver.changed();
            }
            saver.timer(generation, timer).await;
        });
    }

    /// Stops following the engine. One that rests stays stopped.
    pub(crate) fn untrack(&self) {
        let old = self.state.lock_safe().tracked.take();
        if let Some(old) = old {
            old.timer.cancel();
            self.changed();
        }
    }

    /// Runs `f` on the followed engine when it's still `generation`.
    fn with<T>(&self, generation: u64, f: impl FnOnce(&mut Tracked) -> T) -> Option<T> {
        let mut state = self.state.lock_safe();
        state.tracked.as_mut().filter(|t| t.generation == generation).map(f)
    }

    fn set_phase(&self, generation: u64, phase: Phase) {
        self.with(generation, |t| {
            t.phase = phase;
            t.phase_at = SystemTime::now();
        });
    }

    /// The followed engine and its generation.
    fn followed(&self) -> Option<(Arc<dyn Engine>, u64, Phase)> {
        self.state.lock_safe().tracked.as_ref().map(|t| (t.engine.clone(), t.generation, t.phase))
    }

    pub(crate) fn phase(&self) -> Option<(EngineKind, Phase)> {
        self.state.lock_safe().tracked.as_ref().map(|t| (t.engine.kind(), t.phase))
    }

    /// Something used the engine: an action in Quayside, an agent, the command line.
    pub(crate) fn touch(&self) {
        let mut state = self.state.lock_safe();
        if let Some(t) = state.tracked.as_mut().filter(|t| t.phase == Phase::Awake) {
            t.idle.touch(Instant::now());
        }
    }

    pub(crate) fn event(&self, event: &EngineEvent) {
        let Some(change) = idle::change(&event.object_type, &event.action) else { return };
        let mut state = self.state.lock_safe();
        let Some(t) = state.tracked.as_mut().filter(|t| t.generation == event.generation && t.engine.kind() == event.engine) else { return };
        let was = t.idle.running();
        t.idle.event(&event.id, change, Instant::now());
        let now = t.idle.running();
        drop(state);
        if (was == 0) != (now == 0) {
            self.changed();
        }
    }

    /// A Docker client's request is open, until the guard drops.
    pub(crate) fn request(self: &Arc<Self>) -> Option<Busy> {
        let mut state = self.state.lock_safe();
        let t = state.tracked.as_mut()?;
        t.idle.begin(Instant::now());
        Some(Busy { saver: self.clone(), generation: t.generation, hold: Hold::Request })
    }

    /// A USB device is attached to WSL, until the guard drops. Only an engine that rests by
    /// stopping a WSL distro or a Podman machine needs holding: WSL Containers' VM is its own, and
    /// an engine that never rests can't detach anything.
    pub(crate) fn device(self: &Arc<Self>) -> Option<Busy> {
        let busy = {
            let mut state = self.state.lock_safe();
            let t = state.tracked.as_mut()?;
            if !matches!(t.engine.plan(), Plan::Distro { .. } | Plan::Machine) {
                return None;
            }
            t.idle.attach(Instant::now());
            Busy { saver: self.clone(), generation: t.generation, hold: Hold::Device }
        };
        self.changed();
        Some(busy)
    }

    /// Sleeps until the engine would rest, and rests it then if nothing happened meanwhile.
    async fn timer(self: Arc<Self>, generation: u64, cancel: CancellationToken) {
        loop {
            let deadline = self.with(generation, |t| (t.phase == Phase::Awake).then(|| t.idle.deadline()).flatten());
            let Some(deadline) = deadline else { return };
            let sleep = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = cancel.cancelled() => return,
                () = self.notify.notified() => continue,
                () = sleep => {}
            }
            self.on_deadline(generation).await;
        }
    }

    async fn on_deadline(self: &Arc<Self>, generation: u64) {
        let now = Instant::now();
        let Some((engine, due)) = self.with(generation, |t| (t.engine.clone(), t.phase == Phase::Awake && t.idle.due(now))) else { return };
        if !due {
            return;
        }
        let settings = self.settings();
        if let Some(reason) = engine.kept_awake(&settings) {
            // Kept awake: the countdown starts over, and the window says why.
            self.with(generation, |t| {
                t.idle.touch(now);
                t.skipped = Some(reason);
            });
            self.changed();
            return;
        }
        let _ = self.rest(generation, None).await;
    }

    /// Rests the followed engine now: when it's sat idle long enough (`by` is none), or because
    /// someone asked. Refused while containers run.
    pub(crate) async fn rest(self: &Arc<Self>, generation: u64, by: Option<Waker>) -> EngineResult<Option<String>> {
        let started = self.with(generation, |t| {
            if t.phase != Phase::Awake {
                return Err(EngineError::InvalidInput(format!("{} is already {}.", t.engine.kind().display_name(), phase_word(t.phase))));
            }
            if !t.engine.plan().rests() {
                return Err(EngineError::Unsupported(format!("{}.", t.engine.plan().how())));
            }
            if t.idle.devices() > 0 {
                let (what, it) = if t.idle.devices() == 1 {
                    ("a USB device is attached to WSL".to_string(), "it")
                } else {
                    (format!("{} USB devices are attached to WSL", t.idle.devices()), "them")
                };
                return Err(EngineError::InvalidInput(format!(
                    "{} didn't rest because {what}, and resting would detach {it}. Detach {it} on the Devices page first.",
                    t.engine.kind().display_name()
                )));
            }
            t.phase = Phase::Stopping;
            t.phase_at = SystemTime::now();
            t.skipped = None;
            t.error = None;
            Ok((t.engine.clone(), t.idle.after()))
        });
        let (engine, after) = started.ok_or(EngineError::EngineChanged)??;
        self.changed();
        let name = engine.kind().display_name();

        let back_awake = |saver: &Arc<Self>, skipped: Option<String>, error: Option<String>| {
            saver.with(generation, |t| {
                t.phase = Phase::Awake;
                t.phase_at = SystemTime::now();
                t.idle.touch(Instant::now());
                t.skipped = skipped;
                t.error = error;
            });
            saver.changed();
        };
        match engine.running().await {
            Ok(running) if !running.is_empty() => {
                let n = running.len();
                self.with(generation, |t| t.idle.seed(running, Instant::now()));
                back_awake(self, None, None);
                let what = if n == 1 { "1 container is running".to_string() } else { format!("{n} containers are running") };
                return Err(EngineError::InvalidInput(format!("{name} didn't rest because {what}.")));
            }
            Ok(_) => {}
            Err(e) => {
                back_awake(self, None, Some(e.to_string()));
                return Err(e);
            }
        }
        engine.hold(false);
        tokio::time::sleep(GRACE).await;
        let detail = by.as_ref().and_then(Waker::label).unwrap_or_else(|| format!("{} min idle", after.as_secs() / 60));
        let detail = format!("{name} · {detail}");
        let result = crate::telemetry::work("Resource saver · rest", detail, engine.rest()).await;
        match result {
            Ok(Ok(rested)) => {
                let note = RestNote {
                    engine: engine.kind(),
                    at_ms: now_ms(),
                    freed_bytes: rested.freed_bytes,
                    idle_minutes: by.is_none().then_some((after.as_secs() / 60) as u32),
                    by: by.as_ref().map(|w| w.label().unwrap_or_else(|| "you".into())),
                };
                {
                    let mut state = self.state.lock_safe();
                    push(&mut state.rests, note.clone());
                }
                self.set_phase(generation, Phase::Resting);
                self.changed();
                crate::telemetry::event(
                    crate::telemetry::Level::Info,
                    "engine.rested",
                    format_args!("{name} rested{}", note.freed_bytes.map(|b| format!(", freeing {}", bytes_text(b))).unwrap_or_default()),
                    &[("quayside.engine", name.into())],
                );
                Ok(None)
            }
            Ok(Err(Skip(why))) => {
                engine.hold(true);
                back_awake(self, Some(why.clone()), None);
                Ok(Some(why))
            }
            Err(e) => {
                engine.hold(true);
                back_awake(self, None, Some(e.to_string()));
                Err(e)
            }
        }
    }

    /// Wakes the followed engine and waits until it answers, or the wake fails. Many callers at
    /// once share one wake.
    pub(crate) async fn wake(self: &Arc<Self>, waker: Waker) -> EngineResult<()> {
        let mut changes = self.phases.subscribe();
        let mut saw_wake = false;
        loop {
            let start = {
                let mut state = self.state.lock_safe();
                let Some(t) = state.tracked.as_mut() else { return Ok(()) };
                match t.phase {
                    Phase::Awake => return Ok(()),
                    Phase::Resting if saw_wake => {
                        let error = t.error.clone().unwrap_or_else(|| "It stopped again.".into());
                        return Err(EngineError::NotReady { engine: t.engine.kind().display_name().into(), detail: error });
                    }
                    Phase::Resting => {
                        t.phase = Phase::Waking;
                        t.phase_at = SystemTime::now();
                        t.waker = Some(waker.clone());
                        t.error = None;
                        Some((t.engine.clone(), t.generation))
                    }
                    Phase::Waking | Phase::Stopping => None,
                }
            };
            if let Some((engine, generation)) = start {
                saw_wake = true;
                self.changed();
                let saver = self.clone();
                let waker = waker.clone();
                tokio::spawn(async move { saver.run_wake(engine, generation, waker).await });
            } else if self.phase().is_some_and(|(_, p)| p == Phase::Waking) {
                saw_wake = true;
            }
            if changes.changed().await.is_err() {
                return Ok(());
            }
        }
    }

    async fn run_wake(self: Arc<Self>, engine: Arc<dyn Engine>, generation: u64, waker: Waker) {
        let name = engine.kind().display_name();
        let started = Instant::now();
        let by = waker.label();
        let work = async {
            match tokio::time::timeout(engines::WAKE_LIMIT, engine.wake()).await {
                Ok(result) => result,
                Err(_) => {
                    Err(EngineError::NotReady { engine: name.into(), detail: format!("It didn't answer within {} seconds.", engines::WAKE_LIMIT.as_secs()) })
                }
            }
        };
        let detail = format!("{name}{}", by.as_ref().map(|b| format!(" · for {b}")).unwrap_or_default());
        let result = crate::telemetry::work("Resource saver · wake", detail, work).await;
        match result {
            Ok(listed) => {
                engine.hold(true);
                let running = match listed {
                    Some(running) => running,
                    None => engine.running().await.unwrap_or_default(),
                };
                let took = started.elapsed();
                let note = WakeNote {
                    engine: engine.kind(),
                    at_ms: now_ms(),
                    took_ms: took.as_millis() as u64,
                    by: by.clone(),
                    budget_ms: engine.plan().budget().map(|b| b.as_millis() as u64),
                };
                {
                    let mut state = self.state.lock_safe();
                    push(&mut state.wakes, note);
                }
                self.with(generation, |t| {
                    t.phase = Phase::Awake;
                    t.phase_at = SystemTime::now();
                    t.idle.seed(running, Instant::now());
                    t.idle.touch(Instant::now());
                });
                self.changed();
                crate::telemetry::event(
                    crate::telemetry::Level::Info,
                    "engine.woke",
                    format_args!("{name} woke in {:.1} s{}", took.as_secs_f64(), by.map(|b| format!(" for {b}")).unwrap_or_default()),
                    &[("quayside.engine", name.into()), ("quayside.wake.ms", took.as_millis().to_string())],
                );
            }
            Err(e) => {
                let reason = match &e {
                    EngineError::NotReady { detail, .. } => detail.clone(),
                    other => other.to_string(),
                };
                self.with(generation, |t| {
                    t.phase = Phase::Resting;
                    t.phase_at = SystemTime::now();
                    t.error = Some(reason.clone());
                });
                self.changed();
                crate::telemetry::warn("Resource saver · wake", name, &reason);
            }
        }
    }
}

fn phase_word(phase: Phase) -> &'static str {
    match phase {
        Phase::Awake => "awake",
        Phase::Stopping => "going to rest",
        Phase::Resting => "resting",
        Phase::Waking => "waking",
    }
}

/// Bytes in SI units (1 GB = 1000 MB), as container CLIs and Quayside's window show them.
pub fn bytes_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else { format!("{:.0} MB", (b / 1e6).max(1.0)) }
}

// ───────────── The app's saver ─────────────

/// The engine in use, as the app drives it.
struct Live {
    app: AppHandle,
    backend: Backend,
    generation: u64,
    plan: Plan,
    /// The Podman machine resting stopped.
    rested: Mutex<Option<String>>,
}

#[async_trait::async_trait]
impl Engine for Live {
    fn kind(&self) -> EngineKind {
        self.backend.kind
    }

    fn plan(&self) -> Plan {
        self.plan.clone()
    }

    async fn running(&self) -> EngineResult<Vec<String>> {
        engines::running(&self.backend).await
    }

    async fn rest(&self) -> EngineResult<Result<Rested, Skip>> {
        let result = engines::rest(&self.backend, &self.plan).await?;
        if let Ok(rested) = &result {
            *self.rested.lock_safe() = rested.machine.clone();
        }
        Ok(result)
    }

    async fn wake(&self) -> EngineResult<Option<Vec<String>>> {
        let machine = self.rested.lock_safe().clone();
        engines::wake(Some(&self.app), &self.backend, &self.plan, machine.as_deref()).await
    }

    fn hold(&self, held: bool) {
        if let Some(state) = self.app.try_state::<AppState>() {
            if held {
                state.resume_events(&self.app, self.generation);
            } else {
                state.pause_events(self.generation);
            }
        }
        crate::dockerapi::rest_connections(&self.app, !held);
    }

    fn kept_awake(&self, settings: &Settings) -> Option<String> {
        if self.app.try_state::<AppState>().is_some_and(|s| s.running_jobs() > 0) {
            return Some("Quayside is running a job on it, such as a pull or a build.".into());
        }
        if settings.awake_for_watch && crate::watch::any_running(&self.app) {
            return Some("Watch is following an app.".into());
        }
        if settings.awake_for_cluster && crate::kube::cluster::running() {
            return Some("Quayside's Kubernetes cluster is running.".into());
        }
        None
    }

    fn machine(&self) -> Option<String> {
        match &self.plan {
            Plan::Distro { distro } => Some(distro.clone()).filter(|d| !d.is_empty()),
            Plan::Machine => {
                self.rested.lock_safe().clone().or_else(|| engines::connection_of(&self.backend.prefix).map(|c| c.trim_end_matches("-root").to_string()))
            }
            _ => None,
        }
    }
}

fn saver() -> Option<Arc<Saver>> {
    SAVER.read_safe().clone()
}

/// Resource saver as the window, agents and the command line see it.
pub fn view() -> View {
    saver().map(|s| s.view()).unwrap_or(View {
        on: on(),
        settings: Settings::default(),
        engines: Vec::new(),
        active: None,
        last_rest: None,
        last_wake: None,
        wakes: Vec::new(),
    })
}

/// Puts a saver in place of the app's, switched on, for live tests that have no app.
#[cfg(test)]
pub(crate) fn install(saver: Option<Arc<Saver>>) {
    ON.store(saver.is_some(), Ordering::Relaxed);
    *SAVER.write_safe() = saver;
}

/// Reads the settings, and starts following Labs: the saver runs only while its flag is on.
pub fn setup(app: &AppHandle, data_dir: &Path) {
    let path = data_dir.join(settings::FILE);
    let settings = crate::persist::load_json::<Settings>(&path).unwrap_or_default();
    let handle = app.clone();
    let emit: Emit = Box::new(move |view| {
        let _ = handle.emit(EVENT, view);
    });
    *SAVER.write_safe() = Some(Saver::new(settings, Some(path), emit));
    ON.store(features::enabled(FeatureId::ResourceSaver), Ordering::Relaxed);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut changes = features::subscribe();
        while changes.changed().await.is_ok() {
            flag_changed(&app);
        }
    });
}

fn flag_changed(app: &AppHandle) {
    let now = features::enabled(FeatureId::ResourceSaver);
    if ON.swap(now, Ordering::Relaxed) == now {
        return;
    }
    let Some(saver) = saver() else { return };
    if now {
        if let Some(state) = app.try_state::<AppState>()
            && let (Some(active), Some(backend)) = (state.active(), state.active_backend())
        {
            follow(app, &saver, backend, active.generation);
        }
        saver.changed();
        return;
    }
    // Turned off: an engine that rests wakes, as it was before the feature.
    let resting = saver.phase().is_some_and(|(_, p)| p != Phase::Awake);
    if resting {
        tauri::async_runtime::spawn(async move {
            let _ = saver.wake(Waker::Quayside).await;
            saver.untrack();
        });
    } else {
        saver.untrack();
    }
}

fn follow(app: &AppHandle, saver: &Arc<Saver>, backend: Backend, generation: u64) {
    let plan = engines::plan(&backend);
    saver.track(Arc::new(Live { app: app.clone(), backend, generation, plan, rested: Mutex::new(None) }), generation);
    // USB devices attached to WSL hold the engine this saver follows now.
    crate::usb::saver_followed();
}

/// Called when an engine becomes the one in use: the saver follows it from now on.
pub fn activated(app: &AppHandle, backend: &Backend, generation: u64) {
    if !on() {
        return;
    }
    if let Some(saver) = saver() {
        follow(app, &saver, backend.clone(), generation);
    }
}

/// Whether the engine of this kind rests, or is on its way to or from resting.
pub fn resting(kind: EngineKind) -> bool {
    on() && saver().and_then(|s| s.phase()).is_some_and(|(k, p)| k == kind && p != Phase::Awake)
}

/// Whether the engine in use rests, or is on its way to or from resting.
pub fn resting_now() -> bool {
    on() && saver().and_then(|s| s.phase()).is_some_and(|(_, p)| p != Phase::Awake)
}

/// The machine the saver stopped to rest the engine in use, for the Machines page.
#[derive(Clone, Debug, PartialEq)]
pub struct RestingMachine {
    pub engine: EngineKind,
    pub phase: Phase,
    /// The WSL distro or Podman machine; none when the saver can't tell which.
    pub machine: Option<String>,
}

/// The distro or Podman machine resting, or on its way to or from it, while Resource saver is on.
pub fn resting_machine() -> Option<RestingMachine> {
    if !on() {
        return None;
    }
    let (engine, _, phase) = saver()?.followed()?;
    (phase != Phase::Awake).then(|| RestingMachine { engine: engine.kind(), phase, machine: engine.machine() })
}

/// An engine event, as the event stream reads it.
pub fn on_engine_event(event: &EngineEvent) {
    if on()
        && let Some(saver) = saver()
    {
        saver.event(event);
    }
}

/// Something used the engine in use.
pub fn touch() {
    if on()
        && let Some(saver) = saver()
    {
        saver.touch();
    }
}

/// A Docker client's request, which keeps the engine in use until the guard drops. None, holding
/// nothing, while the saver is off.
pub fn request() -> Option<Busy> {
    if !on() {
        return None;
    }
    saver()?.request()
}

/// A USB device attached to WSL, which keeps the engine in use until the guard drops, so resting
/// doesn't detach it. None while the saver is off, or for an engine whose rest wouldn't detach it.
pub fn device() -> Option<Busy> {
    if !on() {
        return None;
    }
    saver()?.device()
}

/// Wakes the engine in use if it rests, waiting up to `limit`. The error says it didn't wake and why.
pub async fn wake_for(waker: Waker, limit: Duration) -> Result<(), String> {
    let Some(saver) = saver().filter(|_| on()) else { return Ok(()) };
    let Some((kind, phase)) = saver.phase() else { return Ok(()) };
    if phase == Phase::Awake {
        saver.touch();
        return Ok(());
    }
    let name = kind.display_name();
    match tokio::time::timeout(limit, saver.wake(waker)).await {
        Ok(Ok(())) => {
            saver.touch();
            Ok(())
        }
        Ok(Err(EngineError::NotReady { detail, .. })) => Err(format!("{name} didn't wake: {detail}")),
        Ok(Err(e)) => Err(format!("{name} didn't wake: {e}")),
        Err(_) => Err(format!(
            "{name} didn't wake within {} seconds, so Quayside stopped waiting. It may still be starting: try again in a moment, or wake it from Quayside.",
            limit.as_secs()
        )),
    }
}

/// The name of the program at the other end of a Docker API connection, for "Waking Docker Engine
/// for docker".
#[cfg(windows)]
pub fn client_of(pipe: &tokio::net::windows::named_pipe::NamedPipeServer) -> Option<String> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Pipes::GetNamedPipeClientProcessId,
            Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
    };
    let mut pid = 0u32;
    // SAFETY: the handle is the connected pipe's, valid while `pipe` lives; `pid` is a valid out pointer.
    if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle() as HANDLE, &mut pid) } == 0 {
        return None;
    }
    // SAFETY: a plain query; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: `buffer` holds `len` u16s, and `len` is updated to what was written.
    let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len) } != 0;
    // SAFETY: the handle came from OpenProcess above.
    unsafe { CloseHandle(process) };
    if !ok {
        return None;
    }
    program_name(&String::from_utf16_lossy(&buffer[..len as usize]))
}

#[cfg(unix)]
pub fn client_of(socket: &tokio::net::UnixStream) -> Option<String> {
    let pid = socket.peer_cred().ok()?.pid()?;
    #[cfg(target_os = "linux")]
    {
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        program_name(comm.trim())
    }
    #[cfg(target_os = "macos")]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: `buffer` is valid for its length, which proc_name never writes past.
        let len = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if len <= 0 {
            return None;
        }
        program_name(&String::from_utf8_lossy(&buffer[..len as usize]))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// A program's name as people know it, from its path: `Code.exe` is Visual Studio Code. Quayside's
/// own bridge, which carries clients in WSL distros, says nothing about who's behind it.
pub fn program_name(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    let known = match stem.to_ascii_lowercase().as_str() {
        "" | "quayside" => return None,
        "code" | "code - insiders" => "Visual Studio Code",
        "devenv" => "Visual Studio",
        "docker-compose" => "Docker Compose",
        "rider64" | "rider" => "Rider",
        "idea64" | "idea" => "IntelliJ IDEA",
        _ => stem,
    };
    Some(known.chars().filter(|c| !c.is_control()).take(40).collect())
}

/// A Docker client's name from its `User-Agent`, for a request on a connection that was already
/// open when the engine went to rest: `Docker-Client/27.3.1 (windows)` is the docker CLI.
pub fn client_from_agent(agent: &str) -> Option<String> {
    let product = agent.split_whitespace().next()?.split('/').next()?;
    let lower = product.to_ascii_lowercase();
    let name = match lower.as_str() {
        "" | "go-http-client" | "curl" => return None,
        "docker-client" => "docker",
        "docker-sdk-python" => "the Docker SDK for Python",
        l if l.starts_with("tc-") || l.contains("testcontainers") => "Testcontainers",
        _ => product,
    };
    Some(name.chars().filter(|c| !c.is_control()).take(40).collect())
}

/// What Diagnostics says about Resource saver while it's on: how the engine in use rests, and how
/// long its last wake took against the budget.
pub fn health_checks() -> Vec<HealthCheck> {
    let Some(saver) = saver().filter(|_| on()) else { return Vec::new() };
    let view = saver.view();
    let Some(active) = &view.active else { return Vec::new() };
    let name = active.engine.display_name();
    let engine = view.engines.iter().find(|e| e.engine == active.engine);
    let (status, summary) = match (engine, &view.last_wake) {
        (Some(e), _) if !e.rests => (Health::Info, format!("{}, so it doesn't rest.", e.how)),
        (_, Some(w)) => {
            let over = w.budget_ms.is_some_and(|b| w.took_ms > b);
            let budget = w.budget_ms.map(|b| format!(" (should take under {} s)", b / 1000)).unwrap_or_default();
            (if over { Health::Warn } else { Health::Ok }, format!("{name} last woke in {:.1} s{budget}.", w.took_ms as f64 / 1000.0))
        }
        (Some(e), None) => (Health::Info, format!("{name} rests after {} idle. It hasn't rested yet.", minutes_text(e.minutes))),
        (None, None) => return Vec::new(),
    };
    let detail = (!view.wakes.is_empty()).then(|| {
        view.wakes
            .iter()
            .map(|w| format!("{} woke in {} ms{}", w.engine.display_name(), w.took_ms, w.by.as_ref().map(|b| format!(" for {b}")).unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("\n")
    });
    vec![HealthCheck {
        id: "resource-saver".into(),
        label: "Resource saver".into(),
        status,
        summary,
        detail,
        duration_ms: view.last_wake.as_ref().map(|w| w.took_ms),
    }]
}

/// What Diagnostics shows for the engine while it rests, in place of checking it, which would wake it.
pub fn resting_check(kind: EngineKind) -> HealthCheck {
    let name = kind.display_name();
    HealthCheck {
        id: "engine".into(),
        label: name.into(),
        status: Health::Info,
        summary: "Resting. Resource saver stopped it while it was idle, and starts it when something needs it.".into(),
        detail: None,
        duration_ms: None,
    }
}

pub fn minutes_text(minutes: u32) -> String {
    match minutes {
        1 => "1 minute".into(),
        m if m % 60 == 0 && m >= 60 => match m / 60 {
            1 => "1 hour".into(),
            h => format!("{h} hours"),
        },
        m => format!("{m} minutes"),
    }
}

/// Whether the engine `backend` reaches can rest here, as a capability: on, or off with why.
pub fn capability(backend: Option<&Backend>, kind: EngineKind) -> crate::engine::model::Capability {
    use crate::engine::model::{Capability, Support};
    let plan = backend.map_or_else(|| engines::plan_for_kind(kind), engines::plan);
    let support = match plan {
        Plan::Never { reason } => Support::Unsupported { reason: format!("{reason}.") },
        _ => Support::Available,
    };
    Capability { feature: "engine.rest", support }
}
