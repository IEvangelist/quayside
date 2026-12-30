//! The recorder: every session Quayside has seen, newest first, and what Keep Containers and Stable
//! Ports do for them. One mutex guards it. Nothing waits while holding it: connecting to Ryuk,
//! listening on a port and removing containers happen after it's let go, from the [`Effects`] a
//! change asks for.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    MAX_SESSIONS,
    hook::{Activity, From, Inspected, Op},
    model::{Outcome, ReadyBy, RemovedBy, Saved, Session, StablePort, TestContainer},
};
use crate::{engine::model::EngineKind, locks::LockExt};

/// Containers a test client created before Quayside knew its session (Testcontainers for Node.js
/// sends none), kept until an inspect's labels say whose they are.
const MAX_PENDING: usize = 256;
/// Processes kept per session: a test run can fork a few.
const MAX_PROCESSES: usize = 8;
/// Ryuk waits this long after its last client leaves before it removes anything.
const RYUK_GRACE_MS: i64 = 10_000;

pub struct Recorder {
    inner: Mutex<Inner>,
    record: AtomicBool,
    keep: AtomicBool,
    labs: AtomicBool,
    /// Whether the engine's ports are on this computer, for Ryuk and Stable Ports.
    here: AtomicBool,
    owned: AtomicUsize,
    notify: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            inner: Mutex::default(),
            record: AtomicBool::new(true),
            keep: AtomicBool::new(false),
            labs: AtomicBool::new(false),
            here: AtomicBool::new(true),
            owned: AtomicUsize::new(0),
            notify: OnceLock::new(),
        }
    }
}

#[derive(Default)]
struct Inner {
    sessions: Vec<Session>,
    /// A container's full ID to its session's.
    owners: HashMap<String, String>,
    /// A container's name to its full ID.
    names: HashMap<String, String>,
    pending: Vec<Pending>,
    holds: Vec<Hold>,
    next_hold: u64,
    links: HashMap<String, Link>,
    stable: Vec<StablePort>,
    forwards: Vec<Forward>,
    /// One listener per stable port, while any container wants the port.
    listeners: HashMap<u16, Listener>,
    next_listener: u64,
}

struct Pending {
    from: From,
    container: TestContainer,
}

/// A removal Keep Containers holds back.
struct Hold {
    id: u64,
    session: String,
    container: String,
    op: &'static str,
    at: i64,
    /// Lets the request go; none once the tests stopped waiting for it.
    wake: Option<oneshot::Sender<()>>,
}

/// Quayside's own connection to a kept session's Ryuk, which keeps it from removing anything.
struct Link {
    cancel: CancellationToken,
    held: bool,
}

/// A container's port that a stable port rule names, and how its forward stands.
struct Forward {
    session: String,
    container: String,
    port: u16,
    stable: u16,
    target: u16,
    state: ForwardState,
}

/// A stable port's listener. It forwards for one container at a time; when that one goes, the next
/// container that wants the port takes it over without the port closing.
struct Listener {
    /// Which listener this is, so one that was let go can't report for the next on the same port.
    id: u64,
    /// The container and port it forwards for now.
    container: String,
    port: u16,
    /// Where new connections go: that container's published port.
    target: Arc<AtomicU16>,
    state: ForwardState,
    cancel: CancellationToken,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum ForwardState {
    Starting,
    Listening,
    /// Couldn't listen: another program has the port, or the OS refused. Tried again while a
    /// container wants the port.
    Failed(String),
    /// Another container of a session has the port; this one takes it over once that one goes.
    Taken(String),
}

/// What a change asks for once the lock is let go.
#[derive(Default)]
struct Effects {
    wake: Vec<oneshot::Sender<()>>,
    cancel: Vec<CancellationToken>,
    links: Vec<(String, u16, CancellationToken)>,
    listens: Vec<(u16, u64, Arc<AtomicU16>, CancellationToken)>,
    remove: Vec<(Option<EngineKind>, String)>,
    changed: bool,
}

/// A removal held back, which waits for Release.
pub struct Held {
    rec: &'static Recorder,
    id: u64,
    rx: Option<oneshot::Receiver<()>>,
}

impl Held {
    pub async fn wait(mut self) {
        if let Some(rx) = self.rx.take() {
            let _ = rx.await;
        }
        self.id = 0;
    }
}

impl Drop for Held {
    /// The tests stopped waiting (their connection closed): the container stays until Release,
    /// which removes it.
    fn drop(&mut self) {
        if self.id != 0 {
            self.rec.abandon(self.id);
        }
    }
}

fn container_mut<'a>(sessions: &'a mut [Session], owners: &HashMap<String, String>, id: &str) -> Option<(&'a mut Session, usize)> {
    let sid = owners.get(id)?;
    let s = sessions.iter_mut().find(|s| &s.id == sid)?;
    let i = s.containers.iter().position(|c| c.id == id)?;
    Some((s, i))
}

impl Inner {
    fn session(&self, sid: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == sid)
    }

    fn session_mut(&mut self, sid: &str) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == sid)
    }

    /// The session, made now when it's new.
    fn session_or_new(&mut self, sid: &str, from: &From, at: i64) -> (&mut Session, bool) {
        let new = self.session(sid).is_none();
        if new {
            self.sessions.insert(0, Session { id: sid.to_string(), started: at, last_seen: at, ..Default::default() });
            self.cap();
        }
        let s = self.session_mut(sid).expect("made above");
        merge(s, from);
        (s, new)
    }

    /// Keeps the newest [`MAX_SESSIONS`], dropping the oldest that ended first.
    fn cap(&mut self) {
        while self.sessions.len() > MAX_SESSIONS {
            let at = self.sessions.iter().rposition(|s| !s.running()).unwrap_or(self.sessions.len() - 1);
            let gone = self.sessions.remove(at);
            for c in &gone.containers {
                self.owners.remove(&c.id);
                if let Some(name) = &c.name {
                    self.names.remove(name);
                }
            }
            self.holds.retain(|h| h.session != gone.id);
        }
    }

    fn adopt(&mut self, sid: &str, c: &TestContainer) {
        self.owners.insert(c.id.clone(), sid.to_string());
        if let Some(name) = &c.name {
            self.names.insert(name.clone(), c.id.clone());
        }
    }

    fn resolve(&self, target: &str) -> Option<String> {
        if self.owners.contains_key(target) || self.pending.iter().any(|p| p.container.id == target) {
            return Some(target.to_string());
        }
        if let Some(id) = self.names.get(target.trim_start_matches('/')) {
            return Some(id.clone());
        }
        let hex = target.len() >= 12 && target.chars().all(|c| c.is_ascii_hexdigit());
        hex.then(|| self.owners.keys().chain(self.pending.iter().map(|p| &p.container.id)).find(|id| id.starts_with(target)).cloned()).flatten()
    }

    /// A container as the Tests page names it.
    fn label_of(&self, id: &str) -> String {
        self.owners
            .get(id)
            .and_then(|sid| self.session(sid))
            .and_then(|s| s.containers.iter().find(|c| c.id == id))
            .map(TestContainer::label)
            .unwrap_or_else(|| "another container".into())
    }

    /// Each forward on `stable` as its listener stands: the container it forwards for shows the
    /// listener's state, the others wait their turn, and while another program has the port they
    /// all say so. Returns whether any changed.
    fn show_listener(&mut self, stable: u16) -> bool {
        let Some(l) = self.listeners.get(&stable) else { return false };
        let (container, port, state) = (l.container.clone(), l.port, l.state.clone());
        let who = self.label_of(&container);
        let mut changed = false;
        for f in self.forwards.iter_mut().filter(|f| f.stable == stable) {
            let next = match &state {
                ForwardState::Failed(_) => state.clone(),
                _ if f.container == container && f.port == port => state.clone(),
                _ => ForwardState::Taken(format!("{stable} is already forwarded to {who}.")),
            };
            if f.state != next {
                f.state = next;
                changed = true;
            }
        }
        changed
    }
}

/// What a request says about who's running the tests, kept where the session doesn't know yet.
fn merge(s: &mut Session, from: &From) {
    if s.lang.is_none() {
        s.lang = from.lang.clone();
    }
    if s.version.is_none() {
        s.version = from.version.clone();
    }
    if s.folder.is_none() {
        s.folder = from.folder.clone();
    }
    if s.distro.is_none() {
        s.distro = from.distro.clone();
    }
    if s.engine.is_none() {
        s.engine = from.engine;
    }
    if let Some(p) = &from.process
        && !s.live.processes.contains(p)
        && s.live.processes.len() < MAX_PROCESSES
    {
        s.live.processes.push(p.clone());
        s.live.gone = None;
    }
}

/// Ends a session that's still running, at `at`.
fn end(s: &mut Session, at: i64) {
    if s.ended.is_none() {
        s.ended = Some(at.max(s.started));
    }
    s.settle();
}

impl Recorder {
    pub fn recording(&self) -> bool {
        self.record.load(Ordering::Relaxed)
    }

    /// Keep Containers holds removals now: its switch, the Labs flag and recording are all on.
    pub fn keeping(&self) -> bool {
        self.recording() && self.keep.load(Ordering::Relaxed) && self.labs.load(Ordering::Relaxed)
    }

    pub fn labs(&self) -> bool {
        self.labs.load(Ordering::Relaxed)
    }

    pub fn has_containers(&self) -> bool {
        self.owned.load(Ordering::Relaxed) > 0
    }

    /// Called whenever something changed, to save and tell the window (`super::store`).
    pub fn on_change(&self, notify: impl Fn() + Send + Sync + 'static) {
        let _ = self.notify.set(Box::new(notify));
    }

    fn changed(&self) {
        if let Some(notify) = self.notify.get() {
            notify();
        }
    }

    fn counted(&self, inner: &Inner) {
        self.owned.store(inner.owners.len() + inner.pending.len(), Ordering::Relaxed);
    }

    /// Runs a change, then whatever it asks for.
    fn change<T>(&'static self, f: impl FnOnce(&mut Inner, &mut Effects) -> T) -> T {
        let mut fx = Effects::default();
        let out = {
            let mut inner = self.inner.lock_safe();
            let out = f(&mut inner, &mut fx);
            self.counted(&inner);
            out
        };
        self.apply(fx);
        out
    }

    fn apply(&'static self, fx: Effects) {
        for tx in fx.wake {
            let _ = tx.send(());
        }
        for cancel in fx.cancel {
            cancel.cancel();
        }
        for (sid, port, cancel) in fx.links {
            super::keep::link(self, sid, port, cancel);
        }
        for (stable, id, target, cancel) in fx.listens {
            super::ports::listen(self, stable, id, target, cancel);
        }
        if !fx.remove.is_empty() {
            super::remove_containers(self, fx.remove);
        }
        if fx.changed {
            self.changed();
        }
    }

    /// Which Ryuk connections and stable ports should exist now, and starts or stops them to match.
    fn plan(&self, inner: &mut Inner, fx: &mut Effects) {
        let here = self.here.load(Ordering::Relaxed);
        let mut links: HashMap<String, u16> = HashMap::new();
        if self.keeping() && here {
            for s in inner.sessions.iter().filter(|s| s.running() && !s.live.released) {
                let ryuk = s.ryuk().filter(|r| !r.gone() && r.exited.is_none());
                if let Some(port) = ryuk.and_then(|r| r.ports.iter().find(|p| p.protocol == "tcp").and_then(|p| p.host_port)) {
                    links.insert(s.id.clone(), port);
                }
            }
        }
        inner.links.retain(|sid, link| {
            let keep = links.contains_key(sid);
            if !keep {
                fx.cancel.push(link.cancel.clone());
                fx.changed = true;
            }
            keep
        });
        for (sid, port) in links {
            if !inner.links.contains_key(&sid) {
                let cancel = CancellationToken::new();
                inner.links.insert(sid.clone(), Link { cancel: cancel.clone(), held: false });
                fx.links.push((sid, port, cancel));
            }
        }

        let mut wanted: Vec<(String, String, u16, u16, u16)> = Vec::new();
        if self.labs() && self.recording() && here {
            for s in &inner.sessions {
                for c in s.containers.iter().filter(|c| !c.ryuk && !c.gone() && c.exited.is_none() && c.started.is_some()) {
                    let Some(image) = c.image.as_deref() else { continue };
                    for rule in inner.stable.iter().filter(|r| super::ports::matches(&r.image, image)) {
                        let target = c.ports.iter().find(|p| p.port == rule.container_port && p.protocol == "tcp").and_then(|p| p.host_port);
                        if let Some(target) = target {
                            wanted.push((s.id.clone(), c.id.clone(), rule.container_port, rule.host_port, target));
                        }
                    }
                }
            }
        }
        // One forward per container port a rule names, which keeps that container's port as it is now.
        inner.forwards.retain(|f| {
            let keep = wanted.iter().any(|w| w.1 == f.container && w.2 == f.port && w.3 == f.stable);
            fx.changed |= !keep;
            keep
        });
        for (session, container, port, stable, target) in wanted {
            match inner.forwards.iter_mut().find(|f| f.container == container && f.port == port && f.stable == stable) {
                Some(f) if f.target != target => {
                    f.target = target;
                    fx.changed = true;
                }
                Some(_) => {}
                None => {
                    inner.forwards.push(Forward { session, container, port, stable, target, state: ForwardState::Starting });
                    fx.changed = true;
                }
            }
        }
        // One listener per stable port while any container wants it, so a handover never closes it:
        // a database tool connected to it stays connected, and the next container gets the port.
        let ports: BTreeSet<u16> = inner.forwards.iter().map(|f| f.stable).collect();
        inner.listeners.retain(|stable, l| {
            let keep = ports.contains(stable);
            if !keep {
                fx.cancel.push(l.cancel.clone());
                fx.changed = true;
            }
            keep
        });
        for stable in ports {
            // The container it forwards for while that one still wants it, else the first that does.
            let held = inner.listeners.get(&stable).map(|l| (l.container.clone(), l.port));
            let owner = inner
                .forwards
                .iter()
                .find(|f| f.stable == stable && held.as_ref().is_some_and(|(c, p)| *c == f.container && *p == f.port))
                .or_else(|| inner.forwards.iter().find(|f| f.stable == stable));
            let Some((container, port, target)) = owner.map(|f| (f.container.clone(), f.port, f.target)) else { continue };
            if !inner.listeners.contains_key(&stable) {
                inner.next_listener += 1;
                let l = Listener {
                    id: inner.next_listener,
                    container: container.clone(),
                    port,
                    target: Arc::new(AtomicU16::new(target)),
                    state: ForwardState::Starting,
                    cancel: CancellationToken::new(),
                };
                fx.listens.push((stable, l.id, l.target.clone(), l.cancel.clone()));
                fx.changed = true;
                inner.listeners.insert(stable, l);
            }
            let listener = inner.listeners.get_mut(&stable).expect("made above");
            if listener.container != container || listener.port != port {
                listener.container = container;
                listener.port = port;
                fx.changed = true;
            }
            listener.target.store(target, Ordering::Relaxed);
            fx.changed |= inner.show_listener(stable);
        }
    }

    // ───────────── What the proxy sees ─────────────

    /// A container's full ID, from an ID, the start of one, or a name.
    pub fn resolve(&self, target: &str) -> Option<String> {
        self.inner.lock_safe().resolve(target)
    }

    /// The session a container belongs to.
    pub fn owner(&self, id: &str) -> Option<String> {
        self.inner.lock_safe().owners.get(id).cloned()
    }

    /// A request from a session's tests.
    pub fn touch(&'static self, sid: &str, from: &From, activity: &Activity, at: i64) {
        self.change(|inner, fx| {
            let (s, new) = inner.session_or_new(sid, from, at);
            s.last_seen = s.last_seen.max(at);
            s.requests += 1;
            if s.ended.is_some() {
                s.ended = None;
                s.settle();
            }
            match activity {
                Activity::Wait(id) => {
                    if let Some(c) = s.containers.iter_mut().find(|c| &c.id == id && c.started.is_some() && c.ready.is_none()) {
                        c.last_wait = Some(at);
                    }
                }
                Activity::Move => {
                    for c in s.containers.iter_mut().filter(|c| c.started.is_some() && c.ready.is_none()) {
                        if let Some(waited) = c.last_wait {
                            c.ready = Some(waited);
                            c.ready_by = Some(ReadyBy::Wait);
                        }
                    }
                }
                Activity::Neutral => {}
            }
            fx.changed = true;
            if new {
                super::wake_ticker();
            }
        })
    }

    /// A container the tests created. Without a session yet, it waits for an inspect to say whose it is.
    pub fn created(&'static self, sid: Option<&str>, from: &From, id: &str, name: Option<&str>, at: i64) {
        let container = TestContainer {
            id: id.to_string(),
            name: name.map(|n| n.trim_start_matches('/').chars().take(255).collect()),
            created: Some(at),
            trace_id: from.trace_id.clone(),
            ..Default::default()
        };
        self.change(|inner, fx| {
            fx.changed = true;
            match sid {
                Some(sid) => {
                    let (s, _) = inner.session_or_new(sid, from, at);
                    if !s.containers.iter().any(|c| c.id == id) {
                        s.containers.push(container.clone());
                    }
                    inner.adopt(sid, &container);
                }
                None => {
                    if inner.pending.len() >= MAX_PENDING {
                        inner.pending.remove(0);
                    }
                    inner.pending.push(Pending { from: from.clone(), container });
                }
            }
        })
    }

    pub fn started(&'static self, id: &str, at: i64) {
        self.change(|inner, fx| {
            if let Some(p) = inner.pending.iter_mut().find(|p| p.container.id == id) {
                p.container.started.get_or_insert(at);
                return;
            }
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            let c = &mut s.containers[i];
            if c.started.is_none() {
                c.started = Some(at);
                fx.changed = true;
            }
            self.plan(inner, fx);
        })
    }

    /// What an inspect said: whose container it is, its image, ports and health.
    pub fn inspected(&'static self, sid: Option<&str>, from: &From, found: &Inspected, at: i64) {
        self.change(|inner, fx| {
            let id = found.id.as_str();
            let sid = sid.map(str::to_string).or_else(|| inner.owners.get(id).cloned());
            let pending = inner.pending.iter().position(|p| p.container.id == id);
            match (&sid, pending) {
                (Some(sid), Some(at_pending)) => {
                    let Pending { from: earlier, container } = inner.pending.remove(at_pending);
                    let (s, _) = inner.session_or_new(sid, &earlier, container.created.unwrap_or(at));
                    s.started = s.started.min(container.created.unwrap_or(at));
                    merge(s, from);
                    s.containers.push(container.clone());
                    inner.adopt(sid, &container);
                }
                (Some(sid), None) if !inner.owners.contains_key(id) => {
                    // Made before Quayside started, or through another endpoint.
                    let container = TestContainer { id: id.to_string(), ..Default::default() };
                    let (s, _) = inner.session_or_new(sid, from, at);
                    s.containers.push(container.clone());
                    inner.adopt(sid, &container);
                }
                _ => {}
            }
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            if s.lang.is_none() {
                s.lang = found.lang.clone();
            }
            if s.version.is_none() {
                s.version = found.version.clone();
            }
            let c = &mut s.containers[i];
            if let Some(name) = &found.name {
                c.name = Some(name.clone());
            }
            if found.image.is_some() {
                c.image = found.image.clone();
            }
            c.ryuk |= found.ryuk;
            if !found.ports.is_empty() || c.ports.is_empty() {
                c.ports = found.ports.clone();
            }
            if found.running && c.started.is_none() {
                c.started = Some(at);
            }
            if found.healthy && c.ready_by != Some(ReadyBy::HealthCheck) {
                c.ready = Some(at);
                c.ready_by = Some(ReadyBy::HealthCheck);
            }
            let name = c.name.clone();
            if let Some(name) = name {
                inner.names.insert(name, id.to_string());
            }
            fx.changed = true;
            self.plan(inner, fx);
        })
    }

    /// The tests asked the engine to remove a container.
    pub fn removing(&self, id: &str) {
        let mut guard = self.inner.lock_safe();
        let inner = &mut *guard;
        if let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) {
            s.containers[i].removing = true;
        }
    }

    /// The engine refused a removal.
    pub fn not_removing(&self, id: &str) {
        let mut guard = self.inner.lock_safe();
        let inner = &mut *guard;
        if let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) {
            s.containers[i].removing = false;
        }
    }

    /// A container went. `by` names who removed it; without it, Quayside works it out: the tests
    /// when they had asked, Ryuk when the session has one running, something else otherwise. Ryuk
    /// going ends its session, since it leaves once it has cleaned up.
    pub fn removed(&'static self, id: &str, by: Option<RemovedBy>, at: i64) {
        self.change(|inner, fx| {
            if let Some(p) = inner.pending.iter().position(|p| p.container.id == id) {
                inner.pending.remove(p);
                return;
            }
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            let ryuk_running = s.ryuk().is_some_and(|r| !r.gone() && r.id != id);
            let c = &mut s.containers[i];
            if c.gone() {
                if let Some(by) = by {
                    c.removed_by = Some(by);
                }
            } else {
                let inferred = if c.removing {
                    RemovedBy::Test
                } else if c.ryuk || ryuk_running {
                    RemovedBy::Ryuk
                } else {
                    RemovedBy::Other
                };
                c.removed = Some(at);
                c.removed_by = Some(by.unwrap_or(inferred));
                c.approx = false;
            }
            c.removing = false;
            if c.exited.is_none() {
                c.exited = Some(at);
            }
            let ryuk = c.ryuk;
            if ryuk && s.running() {
                end(s, at);
            } else {
                s.settle();
            }
            let sid = s.id.clone();
            // Removed by something else meanwhile: a held request for it can go too.
            inner.holds.retain_mut(|h| {
                let held = h.session == sid && h.container == id;
                if held && let Some(tx) = h.wake.take() {
                    fx.wake.push(tx);
                }
                !held
            });
            fx.changed = true;
            self.plan(inner, fx);
        })
    }

    /// A container stopped, with its exit code when the engine says.
    pub fn exited(&'static self, id: &str, code: Option<i64>, at: i64) {
        self.change(|inner, fx| {
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            let c = &mut s.containers[i];
            if c.exited.is_none() {
                c.exited = Some(at);
                c.exit_code = code;
                fx.changed = true;
                self.plan(inner, fx);
            }
        })
    }

    /// The engine said the container's health check passed.
    pub fn healthy(&'static self, id: &str, at: i64) {
        self.change(|inner, fx| {
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            let c = &mut s.containers[i];
            if c.ready_by != Some(ReadyBy::HealthCheck) {
                c.ready = Some(at);
                c.ready_by = Some(ReadyBy::HealthCheck);
                fx.changed = true;
            }
        })
    }

    /// The tests stopped following a container's log before it ended: what they waited for came.
    pub fn log_closed(&'static self, id: &str, at: i64) {
        self.change(|inner, fx| {
            let Some((s, i)) = container_mut(&mut inner.sessions, &inner.owners, id) else { return };
            let c = &mut s.containers[i];
            if c.started.is_some() && c.ready.is_none() && c.exited.is_none() && !c.gone() {
                c.ready = Some(at);
                c.ready_by = Some(ReadyBy::Log);
                fx.changed = true;
            }
        })
    }

    // ───────────── Keep Containers ─────────────

    /// Holds a removal back while Keep Containers is on and the session isn't released.
    pub fn hold(&'static self, session: &str, container: &str, op: &Op, at: i64) -> Option<Held> {
        if !self.keeping() {
            return None;
        }
        let (id, rx) = self.change(|inner, fx| {
            let s = inner.session(session)?;
            if s.live.released {
                return None;
            }
            let (tx, rx) = oneshot::channel();
            inner.next_hold += 1;
            let id = inner.next_hold;
            inner.holds.push(Hold { id, session: session.to_string(), container: container.to_string(), op: op.verb(), at, wake: Some(tx) });
            fx.changed = true;
            self.plan(inner, fx);
            Some((id, rx))
        })?;
        Some(Held { rec: self, id, rx: Some(rx) })
    }

    fn abandon(&'static self, id: u64) {
        self.change(|inner, fx| {
            if let Some(h) = inner.holds.iter_mut().find(|h| h.id == id) {
                h.wake = None;
                fx.changed = true;
            }
        })
    }

    /// Lets a session's held removals go, and Ryuk with them. Held requests whose tests stopped
    /// waiting are carried out by Quayside. `None` releases every session. Returns how many
    /// removals it let go.
    pub fn release(&'static self, session: Option<&str>) -> usize {
        self.change(|inner, fx| {
            let mut ids = HashSet::new();
            for s in inner.sessions.iter_mut().filter(|s| session.is_none_or(|sid| s.id == sid)) {
                s.live.released = true;
                ids.insert(s.id.clone());
            }
            let count = self.let_go(inner, fx, |h| ids.contains(&h.session));
            fx.changed = true;
            self.plan(inner, fx);
            count
        })
    }

    /// Lets every held removal go without releasing the sessions: Keep Containers, its flag or
    /// recording went off.
    fn let_go_all(&'static self) {
        self.change(|inner, fx| {
            self.let_go(inner, fx, |_| true);
            fx.changed = true;
            self.plan(inner, fx);
        })
    }

    fn let_go(&self, inner: &mut Inner, fx: &mut Effects, which: impl Fn(&Hold) -> bool) -> usize {
        let engines: HashMap<String, Option<EngineKind>> = inner.sessions.iter().map(|s| (s.id.clone(), s.engine)).collect();
        let mut count = 0;
        inner.holds.retain_mut(|h| {
            if !which(h) {
                return true;
            }
            count += 1;
            match h.wake.take() {
                Some(tx) => fx.wake.push(tx),
                None => {
                    if !fx.remove.iter().any(|(_, id)| id == &h.container) {
                        fx.remove.push((engines.get(&h.session).copied().flatten(), h.container.clone()));
                    }
                }
            }
            false
        });
        count
    }

    pub(super) fn link_held(&self, sid: &str, held: bool) {
        let mut inner = self.inner.lock_safe();
        if let Some(link) = inner.links.get_mut(sid)
            && link.held != held
        {
            link.held = held;
            drop(inner);
            self.changed();
        }
    }

    /// What a stable port's listener reports: listening, or why it can't. One that was let go, or
    /// replaced by another on the same port, is no longer heard.
    pub(super) fn listener_state(&self, stable: u16, id: u64, state: ForwardState) {
        let mut inner = self.inner.lock_safe();
        let Some(l) = inner.listeners.get_mut(&stable).filter(|l| l.id == id && l.state != state) else { return };
        l.state = state;
        inner.show_listener(stable);
        drop(inner);
        self.changed();
    }

    // ───────────── Settings ─────────────

    pub fn set_record(&'static self, on: bool) {
        self.record.store(on, Ordering::Relaxed);
        if !on {
            self.let_go_all();
        } else {
            self.replan();
        }
    }

    pub fn set_keep(&'static self, on: bool) {
        self.keep.store(on, Ordering::Relaxed);
        if !on {
            self.let_go_all();
        } else {
            self.replan();
        }
    }

    pub fn set_labs(&'static self, on: bool) {
        let was = self.labs.swap(on, Ordering::Relaxed);
        if was && !on {
            self.let_go_all();
        } else if was != on {
            self.replan();
        }
    }

    /// Whether the engine in use runs on this computer, so its ports are on 127.0.0.1.
    pub fn set_here(&'static self, here: bool) {
        if self.here.swap(here, Ordering::Relaxed) != here {
            self.replan();
        }
    }

    pub fn set_stable(&'static self, rules: Vec<StablePort>) {
        self.change(|inner, fx| {
            inner.stable = rules;
            fx.changed = true;
            self.plan(inner, fx);
        })
    }

    pub fn stable(&self) -> Vec<StablePort> {
        self.inner.lock_safe().stable.clone()
    }

    fn replan(&'static self) {
        self.change(|inner, fx| {
            fx.changed = true;
            self.plan(inner, fx);
        })
    }

    /// Forgets sessions that ended; running ones stay.
    pub fn clear(&'static self) -> usize {
        self.change(|inner, fx| {
            let before = inner.sessions.len();
            let gone: Vec<Session> = inner.sessions.iter().filter(|s| !s.running()).cloned().collect();
            inner.sessions.retain(Session::running);
            for s in &gone {
                for c in &s.containers {
                    inner.owners.remove(&c.id);
                    if let Some(name) = &c.name {
                        inner.names.remove(name);
                    }
                }
            }
            fx.changed = true;
            before - inner.sessions.len()
        })
    }

    // ───────────── Saving and loading ─────────────

    pub fn load(&'static self, saved: Saved) {
        self.record.store(saved.record, Ordering::Relaxed);
        self.keep.store(saved.keep, Ordering::Relaxed);
        self.change(|inner, fx| {
            *inner = Inner { stable: saved.stable_ports, ..Inner::default() };
            let mut sessions = saved.sessions;
            sessions.retain(|s| super::hook::session_id(&s.id).is_some());
            sessions.sort_by_key(|s| std::cmp::Reverse(s.started));
            sessions.truncate(MAX_SESSIONS);
            for s in &mut sessions {
                s.settle();
            }
            inner.sessions = sessions;
            let adopted: Vec<(String, TestContainer)> =
                inner.sessions.iter().flat_map(|s| s.containers.iter().filter(|c| !c.gone()).map(|c| (s.id.clone(), c.clone()))).collect();
            for (sid, c) in &adopted {
                inner.adopt(sid, c);
            }
            fx.changed = false;
            self.plan(inner, fx);
        })
    }

    pub fn saved(&self) -> Saved {
        let inner = self.inner.lock_safe();
        Saved {
            version: 1,
            record: self.recording(),
            keep: self.keep.load(Ordering::Relaxed),
            stable_ports: inner.stable.clone(),
            sessions: inner.sessions.clone(),
        }
    }

    // ───────────── When sessions end ─────────────

    pub fn any_running(&self) -> bool {
        self.inner.lock_safe().sessions.iter().any(Session::running)
    }

    /// Looks for sessions whose tests are done, at `now`. Returns the sessions to check with the
    /// engine, by engine: those whose processes left a while ago with Ryuk still listed, and those
    /// Quayside can't watch a process for that have gone quiet.
    pub fn tick(&'static self, now: i64) -> Vec<(EngineKind, Vec<String>)> {
        self.change(|inner, fx| {
            let mut due: HashMap<EngineKind, Vec<String>> = HashMap::new();
            for s in inner.sessions.iter_mut().filter(|s| s.running()) {
                if !s.live.processes.is_empty() && s.live.gone.is_none() && s.live.processes.iter().all(|p| !p.alive()) {
                    s.live.gone = Some(now);
                    fx.changed = true;
                }
                let ryuk_running = s.ryuk().is_some_and(|r| !r.gone());
                if let Some(gone) = s.live.gone
                    && !ryuk_running
                    && s.work().all(TestContainer::gone)
                {
                    // Nothing left and nobody running: done.
                    end(s, gone.max(s.last_seen));
                    fx.changed = true;
                    continue;
                }
                let since_check = s.live.checked.map_or(i64::MAX, |c| now - c);
                let check = match s.live.gone {
                    Some(gone) => now - gone > RYUK_GRACE_MS * 2 && since_check > 60_000,
                    None => s.live.processes.is_empty() && now - s.last_seen > 120_000 && since_check > 120_000,
                };
                if check && let Some(engine) = s.engine {
                    s.live.checked = Some(now);
                    due.entry(engine).or_default().push(s.id.clone());
                }
            }
            due.into_iter().collect()
        })
    }

    /// Applies a look at the engine's containers (full IDs) to these sessions, at `now`: whatever
    /// isn't there any more went, and a session whose Ryuk went, or whose tests are gone, ended.
    pub fn found(&'static self, sessions: &[String], present: &HashSet<String>, now: i64) {
        self.change(|inner, fx| {
            for s in inner.sessions.iter_mut().filter(|s| sessions.contains(&s.id)) {
                s.live.checked = Some(now);
                let had_ryuk = s.ryuk().is_some();
                // Ryuk removes what's left about 10 seconds after the tests' last connection to it closes.
                let estimate = s.live.gone.map_or(s.last_seen, |g| g + RYUK_GRACE_MS).min(now);
                for c in s.containers.iter_mut().filter(|c| !c.gone()) {
                    if !present.contains(&c.id) && !present.iter().any(|p| p.starts_with(&c.id) || c.id.starts_with(p.as_str())) {
                        c.removed = Some(estimate.max(c.created.unwrap_or(estimate)));
                        c.removed_by = Some(if had_ryuk { RemovedBy::Ryuk } else { RemovedBy::Other });
                        c.approx = true;
                        c.exited.get_or_insert(estimate);
                        fx.changed = true;
                    }
                }
                let ryuk_gone = s.ryuk().is_none_or(TestContainer::gone);
                let quiet = now - s.last_seen;
                let done = ryuk_gone && (had_ryuk || s.live.gone.is_some() || quiet > 600_000 || (s.work().all(TestContainer::gone) && quiet > 120_000));
                if done && s.running() {
                    end(s, s.live.gone.unwrap_or(s.last_seen).min(now));
                    fx.changed = true;
                } else {
                    s.settle();
                }
            }
            self.plan(inner, fx);
        })
    }

    /// A session's containers that are still there, to remove (Remove Leftovers).
    pub fn leftovers(&self, sid: &str) -> Option<(Option<EngineKind>, Vec<String>)> {
        let inner = self.inner.lock_safe();
        let s = inner.session(sid)?;
        Some((s.engine, s.containers.iter().filter(|c| !c.gone()).map(|c| c.id.clone()).collect()))
    }

    // ───────────── Views ─────────────

    pub fn view(&self, now: i64) -> TestsView {
        let inner = self.inner.lock_safe();
        TestsView {
            record: self.recording(),
            keep: self.keep.load(Ordering::Relaxed),
            keeping: self.keeping(),
            labs: self.labs(),
            here: self.here.load(Ordering::Relaxed),
            held: inner.holds.len(),
            sessions: inner.sessions.iter().map(|s| summary(&inner, s)).collect(),
            stable_ports: inner
                .stable
                .iter()
                .map(|r| StablePortView {
                    rule: r.clone(),
                    listening: inner.forwards.iter().filter(|f| f.stable == r.host_port && f.state == ForwardState::Listening).count(),
                })
                .collect(),
            now,
        }
    }

    pub fn detail(&self, sid: &str, now: i64) -> Option<SessionDetail> {
        let inner = self.inner.lock_safe();
        let s = inner.session(sid)?;
        let name_of = |id: &str| s.containers.iter().find(|c| c.id == id).map(TestContainer::label);
        Some(SessionDetail {
            summary: summary(&inner, s),
            lanes: s.containers.clone(),
            holds: inner
                .holds
                .iter()
                .filter(|h| h.session == sid)
                .map(|h| HoldView { container: h.container.clone(), name: name_of(&h.container), op: h.op, at: h.at, waiting: h.wake.is_some() })
                .collect(),
            bindings: inner
                .forwards
                .iter()
                .filter(|f| f.session == sid)
                .map(|f| Binding {
                    container: f.container.clone(),
                    port: f.port,
                    stable: f.stable,
                    target: f.target,
                    state: match &f.state {
                        ForwardState::Starting => "starting",
                        ForwardState::Listening => "listening",
                        ForwardState::Failed(_) | ForwardState::Taken(_) => "failed",
                    },
                    reason: match &f.state {
                        ForwardState::Failed(reason) | ForwardState::Taken(reason) => Some(reason.clone()),
                        _ => None,
                    },
                })
                .collect(),
            now,
        })
    }
}

fn summary(inner: &Inner, s: &Session) -> SessionView {
    let mut images: Vec<String> = Vec::new();
    for image in s.work().filter_map(|c| c.image.clone()) {
        if !images.contains(&image) {
            images.push(image);
        }
    }
    SessionView {
        id: s.id.clone(),
        engine: s.engine,
        lang: s.lang.clone(),
        version: s.version.clone(),
        folder: s.folder.clone(),
        distro: s.distro.clone(),
        started: s.started,
        last_seen: s.last_seen,
        ended: s.ended,
        outcome: s.outcome,
        requests: s.requests,
        containers: s.work().count(),
        left: s.work().filter(|c| !c.gone()).count(),
        ryuk: s.ryuk().is_some(),
        held: inner.holds.iter().filter(|h| h.session == s.id).count(),
        ryuk_held: inner.links.get(&s.id).is_some_and(|l| l.held),
        released: s.live.released,
        images,
    }
}

/// Everything the Tests page lists.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TestsView {
    pub record: bool,
    /// Keep Containers' switch.
    pub keep: bool,
    /// Removals are held now: the switch, the Labs flag and recording are all on.
    pub keeping: bool,
    /// `testcontainers-control` is on in Labs.
    pub labs: bool,
    /// The engine in use runs on this computer, so Ryuk and stable ports are on 127.0.0.1.
    pub here: bool,
    /// Removals held back, across sessions.
    pub held: usize,
    pub sessions: Vec<SessionView>,
    pub stable_ports: Vec<StablePortView>,
    pub now: i64,
}

/// A session as the Tests page lists it. The command line reads it back, so every field has a default.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionView {
    pub id: String,
    pub engine: Option<EngineKind>,
    pub lang: Option<String>,
    pub version: Option<String>,
    pub folder: Option<String>,
    pub distro: Option<String>,
    pub started: i64,
    pub last_seen: i64,
    pub ended: Option<i64>,
    pub outcome: Outcome,
    pub requests: u64,
    /// The containers the tests made, Ryuk left out.
    pub containers: usize,
    /// Of those, the ones still there.
    pub left: usize,
    pub ryuk: bool,
    pub held: usize,
    /// Quayside holds a connection to the session's Ryuk, so it removes nothing yet.
    pub ryuk_held: bool,
    pub released: bool,
    pub images: Vec<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    #[serde(flatten)]
    pub summary: SessionView,
    /// One per container, Ryuk included, in the order they were made.
    pub lanes: Vec<TestContainer>,
    pub holds: Vec<HoldView>,
    pub bindings: Vec<Binding>,
    pub now: i64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HoldView {
    pub container: String,
    pub name: Option<String>,
    /// `remove`, `kill`, `stop` or `prune`.
    pub op: &'static str,
    pub at: i64,
    /// The tests still wait for the answer; otherwise Release removes it.
    pub waiting: bool,
}

/// A stable port for one of the session's containers.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub container: String,
    pub port: u16,
    pub stable: u16,
    pub target: u16,
    /// `starting`, `listening` or `failed`.
    pub state: &'static str,
    pub reason: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StablePortView {
    #[serde(flatten)]
    pub rule: StablePort,
    /// Containers it listens for now.
    pub listening: usize,
}

#[cfg(test)]
impl Recorder {
    /// A recorder of its own for one test, with Keep Containers and its flag as given.
    pub fn leaked(keep: bool) -> &'static Recorder {
        let rec: &'static Recorder = Box::leak(Box::default());
        rec.keep.store(keep, Ordering::Relaxed);
        rec.labs.store(keep, Ordering::Relaxed);
        rec
    }

    pub fn session(&self, sid: &str) -> Option<Session> {
        self.inner.lock_safe().session(sid).cloned()
    }

    pub fn add_process(&self, sid: &str, process: super::client::Process) {
        if let Some(s) = self.inner.lock_safe().session_mut(sid) {
            s.live.processes.push(process);
        }
    }
}
