//! Who did what. An action of Quayside's runs inside a [`Scope`] that says who asked for it, so the
//! code it calls (the Compose runner) records it as theirs. Before it touches containers it says
//! which engine events it expects ([`acting`]); an event that matches while it runs, or within a few
//! seconds after, is that action's, credited to the same actor. Anything else the engine reports,
//! it did on its own: a restart policy, a crash, a command run outside Quayside.
//!
//! WSL Containers' events don't carry a container's labels, so Quayside also remembers which app
//! and service each container it has listed or seen belongs to ([`saw`]).

use std::{
    collections::HashMap,
    future::Future,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use super::{Actor, Kind, now_ms, recording};
use crate::{
    engine::{
        ContainerAction,
        model::{Container, EngineKind},
    },
    locks::LockExt,
};

/// How long after an action ends its events still count as its own: the engine reports a moment later.
const GRACE: Duration = Duration::from_secs(10);
/// The longest an action's expectations last, in case one never ends.
const MAX_AGE: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_INTENTS: usize = 256;
const MAX_KNOWN: usize = 4096;

/// Who's acting, and what they're doing, for everything an action's future does.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub actor: Actor,
    /// What the Compose runner records an app's recreate as: a rebuild, for Watch and rebuild_service.
    pub kind: Option<Kind>,
    /// Files whose change set it off (Watch).
    pub files: Vec<String>,
    /// The MCP tool an agent called.
    pub tool: Option<String>,
    /// The action's id, which the events it sets off carry.
    pub cause: Option<String>,
    /// Set once the Compose runner has recorded the action, so it isn't recorded twice.
    pub recorded: Arc<AtomicBool>,
}

impl Scope {
    pub fn new(actor: Actor) -> Scope {
        Scope { actor, ..Scope::default() }
    }

    pub fn kind(mut self, kind: Kind) -> Scope {
        self.kind = Some(kind);
        self
    }

    pub fn files(mut self, files: Vec<String>) -> Scope {
        self.files = files;
        self
    }

    pub fn tool(mut self, tool: &str) -> Scope {
        self.tool = Some(tool.to_string());
        self
    }
}

tokio::task_local! {
    static SCOPE: Scope;
}

/// Runs `fut` as `scope`'s actor.
pub fn by<F: Future>(scope: Scope, fut: F) -> impl Future<Output = F::Output> {
    SCOPE.scope(scope, Box::pin(fut))
}

/// Who's acting in the running task, if anyone said.
pub fn scope() -> Option<Scope> {
    SCOPE.try_with(Clone::clone).ok()
}

/// The engine events an action expects to set off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    Start,
    Stop,
    Restart,
    Remove,
    /// New containers: created, started, and renamed into place.
    Create,
    /// One container replaced: the old one stops, is renamed or removed, the new one is created and started.
    Recreate,
    Update,
    /// A container renamed in place.
    Rename,
    /// A commit pauses the container while its files are written, then resumes it.
    Commit,
}

impl Expect {
    /// What a container action expects the engine to report.
    pub fn of(action: ContainerAction) -> Expect {
        match action {
            ContainerAction::Start | ContainerAction::Unpause => Expect::Start,
            ContainerAction::Stop | ContainerAction::Kill | ContainerAction::Pause => Expect::Stop,
            ContainerAction::Restart => Expect::Restart,
        }
    }

    /// A container action as a verb: "Couldn't stop".
    pub fn verb(action: ContainerAction) -> &'static str {
        match action {
            ContainerAction::Start => "start",
            ContainerAction::Stop => "stop",
            ContainerAction::Restart => "restart",
            ContainerAction::Kill => "kill",
            ContainerAction::Pause => "pause",
            ContainerAction::Unpause => "resume",
        }
    }

    fn covers(self, kind: Kind) -> bool {
        match self {
            Expect::Start => matches!(kind, Kind::Start | Kind::Unpause),
            Expect::Stop => matches!(kind, Kind::Die | Kind::Pause),
            Expect::Restart => matches!(kind, Kind::Die | Kind::Start),
            Expect::Remove => matches!(kind, Kind::Die | Kind::Destroy),
            Expect::Create => matches!(kind, Kind::Create | Kind::Start | Kind::Rename),
            Expect::Recreate => matches!(kind, Kind::Create | Kind::Start | Kind::Die | Kind::Destroy | Kind::Rename),
            Expect::Update => matches!(kind, Kind::Update),
            Expect::Rename => matches!(kind, Kind::Rename),
            Expect::Commit => matches!(kind, Kind::Pause | Kind::Unpause),
        }
    }
}

/// What an action acts on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A container, by ID, name or both.
    Container { id: Option<String>, name: Option<String> },
    /// An app's containers, or one service's.
    App { name: String, service: Option<String> },
}

impl Target {
    pub fn container(id: &str, name: Option<&str>) -> Target {
        Target::Container { id: Some(id.to_string()).filter(|i| !i.is_empty()), name: name.map(str::to_string) }
    }

    pub fn app(name: &str) -> Target {
        Target::App { name: name.to_string(), service: None }
    }

    pub fn service(app: &str, service: &str) -> Target {
        Target::App { name: app.to_string(), service: Some(service.to_string()) }
    }

    fn matches(&self, id: &str, name: Option<&str>, app: Option<&str>, service: Option<&str>) -> bool {
        match self {
            Target::Container { id: want, name: want_name } => {
                want.as_deref().is_some_and(|w| same_id(w, id)) || (want_name.is_some() && want_name.as_deref() == name)
            }
            Target::App { name: want, service: want_service } => app == Some(want.as_str()) && want_service.as_deref().is_none_or(|s| service == Some(s)),
        }
    }
}

/// Two IDs of one container, either one perhaps shortened.
pub fn same_id(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_start_matches("sha256:"), b.trim_start_matches("sha256:"));
    a.len() >= 12 && b.len() >= 12 && (a.starts_with(b) || b.starts_with(a))
}

struct Intent {
    /// The action's handle; 0 for expectations without one.
    seq: u64,
    engine: EngineKind,
    target: Target,
    expect: Expect,
    actor: Actor,
    cause: String,
    from: Instant,
    /// When its events stop counting; `None` while the action runs.
    until: Option<Instant>,
}

static INTENTS: Mutex<Vec<Intent>> = Mutex::new(Vec::new());
static SEQ: AtomicU64 = AtomicU64::new(0);

/// A new action id: unique across runs of Quayside, short enough to repeat on every event.
pub fn new_cause() -> (u64, String) {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    (seq, format!("{:x}-{seq:x}", now_ms()))
}

/// An action in progress. Its events stop counting as its own a few seconds after it's dropped.
pub struct Acting {
    seq: u64,
    cause: String,
    actor: Actor,
    started: i64,
}

impl Acting {
    pub fn cause(&self) -> &str {
        &self.cause
    }

    pub fn actor(&self) -> &Actor {
        &self.actor
    }

    /// When the action began, in milliseconds since 1970.
    pub fn started(&self) -> i64 {
        self.started
    }
}

impl Drop for Acting {
    fn drop(&mut self) {
        let until = Instant::now() + GRACE;
        if let Some(intent) = INTENTS.lock_safe().iter_mut().find(|i| i.seq == self.seq) {
            intent.until = Some(until);
        }
    }
}

/// Says an action is about to act on `target`, expecting these events.
pub fn acting(engine: EngineKind, target: Target, expect: Expect, actor: Actor) -> Acting {
    let (seq, cause) = new_cause();
    if recording() {
        push(Intent { seq, engine, target, expect, actor: actor.clone(), cause: cause.clone(), from: Instant::now(), until: None });
    }
    Acting { seq, cause, actor, started: super::now_ms() }
}

/// Expects one container's events for a little while, within an action already under way: a
/// container an apply replaces is removed in the middle of it.
pub fn expect(engine: EngineKind, target: Target, expect: Expect, actor: Actor, cause: String) {
    if recording() {
        let now = Instant::now();
        push(Intent { seq: 0, engine, target, expect, actor, cause, from: now, until: Some(now + GRACE * 3) });
    }
}

fn push(intent: Intent) {
    let mut list = INTENTS.lock_safe();
    let now = Instant::now();
    list.retain(|i| i.until.is_none_or(|u| u > now) && now.duration_since(i.from) < MAX_AGE);
    list.push(intent);
    let extra = list.len().saturating_sub(MAX_INTENTS);
    list.drain(..extra);
}

/// Who set off an event that arrived at `seen`, and that action's id, if one of Quayside's did.
pub fn attribute(
    engine: EngineKind,
    kind: Kind,
    seen: Instant,
    id: &str,
    name: Option<&str>,
    app: Option<&str>,
    service: Option<&str>,
) -> Option<(Actor, String)> {
    INTENTS
        .lock_safe()
        .iter()
        .rev()
        .find(|i| {
            i.engine == engine && i.from <= seen && i.until.is_none_or(|u| u >= seen) && i.expect.covers(kind) && i.target.matches(id, name, app, service)
        })
        .map(|i| (i.actor.clone(), i.cause.clone()))
}

/// What Quayside knows about a container from listing it or from earlier events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub name: String,
    pub app: Option<String>,
    pub service: Option<String>,
    pub image: Option<String>,
}

static KNOWN: LazyLock<Mutex<HashMap<(EngineKind, String), Known>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(engine: EngineKind, id: &str) -> (EngineKind, String) {
    let id = id.trim_start_matches("sha256:");
    (engine, id.get(..12).unwrap_or(id).to_string())
}

pub fn learn(engine: EngineKind, id: &str, known: Known) {
    if id.is_empty() || known.name.is_empty() || !recording() {
        return;
    }
    let mut map = KNOWN.lock_safe();
    if map.len() >= MAX_KNOWN {
        map.clear();
    }
    map.insert(key(engine, id), known);
}

pub fn known(engine: EngineKind, id: &str) -> Option<Known> {
    KNOWN.lock_safe().get(&key(engine, id)).cloned()
}

pub fn forget(engine: EngineKind, id: &str) {
    KNOWN.lock_safe().remove(&key(engine, id));
}

/// Drops everything held to attribute events, as recording stops.
pub fn forget_all() {
    INTENTS.lock_safe().clear();
    KNOWN.lock_safe().clear();
}

/// Remembers the containers a list just showed: which app and service each belongs to, for engines
/// whose events leave that out. A dev container outside a Compose project belongs to its own
/// (`crate::devcontainers::timeline_app`).
pub fn saw(engine: EngineKind, containers: &[Container]) {
    if !recording() {
        return;
    }
    for c in containers {
        let app = c.compose_project.clone().or_else(|| c.devcontainer.as_ref().map(|d| crate::devcontainers::timeline_app(&d.folder, d.config.as_deref())));
        learn(engine, &c.id, Known { name: c.name.clone(), app, service: c.compose_service.clone(), image: Some(c.image.clone()) });
    }
}

/// Marks an action as recorded by the Compose runner.
pub fn mark_recorded(scope: &Scope) {
    scope.recorded.store(true, Ordering::Relaxed);
}

pub fn was_recorded(scope: &Scope) -> bool {
    scope.recorded.load(Ordering::Relaxed)
}

/// For tests: an intent without the flag.
#[cfg(test)]
pub(super) fn push_for_test(engine: EngineKind, target: Target, expect: Expect, actor: Actor, cause: &str, until: Option<Instant>) {
    push(Intent { seq: 0, engine, target, expect, actor, cause: cause.to_string(), from: Instant::now(), until });
}

/// For tests: what a list would teach, without the flag.
#[cfg(test)]
pub(super) fn learn_for_test(engine: EngineKind, id: &str, known: Known) {
    KNOWN.lock_safe().insert(key(engine, id), known);
}
