//! The rules at work. Quayside follows the logs of each running container an enabled rule covers
//! on the active engine, reads them as the Logs tab does (`engine::logs`), and counts each rule's
//! matches. What to follow is worked out again when the flag, the rules or the engine change, and
//! when a container starts, stops or goes away, from the engine's event stream Quayside already
//! follows. A rule on a Kubernetes app follows its pods' containers instead, from one watch of its
//! pods (`super::kube`), and counts here the same way. A quiet rule ("no match for M minutes") is
//! checked every 15 seconds, only while one follows something. With the flag off nothing here runs.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tauri::{AppHandle, Emitter, Manager};
use tokio_util::sync::CancellationToken;

use super::{EVENT_CHANGED, EVENT_FIRED, Firing, FiringKind, Preview, Rule, Status, When, kube, webhook};
use crate::{
    engine::{
        Backend,
        logs::{LogLine, LogStream},
        model::{Container, ContainerState, EngineEvent, EngineKind, PodOf},
    },
    locks::LockExt,
    logquery::{
        eval::{Compiled, EntryRef, compile, time_ms},
        now_ms,
        saved::Scope,
    },
    state::AppState,
    streams::{Signal, stream_lines},
};

/// Firings a rule keeps for its status.
const FIRED_KEPT: usize = 10;
/// Matching lines a firing carries, and how long each may be.
const SAMPLE_LINES: usize = 5;
const SAMPLE_CHARS: usize = 300;
/// Continuation lines kept per entry while it's read.
const MAX_MORE: usize = 200;
/// How long a firing stays an insight.
pub const INSIGHT_MS: i64 = 60 * 60_000;
const QUIET_EVERY: Duration = Duration::from_secs(15);
/// Events come in bursts (an app starting); what to follow is worked out once they settle.
const SETTLE: Duration = Duration::from_millis(500);
/// What a rule on a Kubernetes app says while no context is chosen.
pub(super) const NO_CONTEXT: &str = "Choose a Kubernetes context on the Apps page first.";

// ───────────── Counting ─────────────

/// One rule's matches, across everything it follows.
#[derive(Default, Debug)]
pub(crate) struct Counter {
    /// When recent matches arrived, at most the rule's count of them.
    times: VecDeque<i64>,
    /// When the last match arrived, or following began.
    last: i64,
    /// A rule that fired waits out its window before it fires again.
    quiet_until: i64,
    /// A quiet rule fired, and waits for a match before it can again.
    quiet_fired: bool,
    /// The last few matching lines, masked.
    pub(crate) sample: VecDeque<String>,
}

impl Counter {
    /// Counts a match at `now`, and says how many matched when it makes the rule fire.
    pub(crate) fn on_match(&mut self, when: When, now: i64, line: Option<String>) -> Option<u32> {
        self.last = now;
        self.quiet_fired = false;
        if let Some(line) = line {
            if self.sample.len() == SAMPLE_LINES {
                self.sample.pop_front();
            }
            self.sample.push_back(line);
        }
        let When::AtLeast { count, minutes } = when else { return None };
        let window = i64::from(minutes) * 60_000;
        self.times.push_back(now);
        while self.times.front().is_some_and(|t| *t <= now - window) {
            self.times.pop_front();
        }
        if self.times.len() >= count as usize && now >= self.quiet_until {
            let n = self.times.len() as u32;
            self.times.clear();
            self.quiet_until = now + window;
            return Some(n);
        }
        while self.times.len() > count as usize {
            self.times.pop_front();
        }
        None
    }

    /// Whether a quiet rule fires at `now`: once for each quiet stretch.
    pub(crate) fn quiet(&mut self, when: When, now: i64) -> bool {
        let When::None { minutes } = when else { return false };
        if self.quiet_fired || now - self.last < i64::from(minutes) * 60_000 {
            return false;
        }
        self.quiet_fired = true;
        true
    }

    /// Quiet counts from now: following began.
    pub(crate) fn start(&mut self, now: i64) {
        self.last = now;
        self.quiet_fired = false;
    }
}

/// Fires a rule would have made on matches at `times` (sorted), over lines spanning `span`.
pub(super) fn dry_run(when: When, times: &[i64], span: Option<(i64, i64)>) -> Preview {
    let mut firings = Vec::new();
    match when {
        When::AtLeast { .. } => {
            let mut counter = Counter::default();
            firings.extend(times.iter().filter(|t| counter.on_match(when, **t, None).is_some()));
        }
        When::None { minutes } => {
            if let Some((from, to)) = span {
                let window = i64::from(minutes) * 60_000;
                let mut last = from;
                for &t in times.iter().chain(std::iter::once(&to)) {
                    if t - last >= window {
                        firings.push(last + window);
                    }
                    last = last.max(t);
                }
            }
        }
    }
    Preview {
        count: firings.len() as u32,
        firings: firings.into_iter().take(20).collect(),
        matches: times.len() as u32,
        from: span.map(|s| s.0),
        to: span.map(|s| s.1),
    }
}

// ───────────── What to follow ─────────────

/// A rule that covers a container, and what `service:` matches in the container's lines for that
/// rule: a Compose app's service, or the container's name, as the Logs tab the rule was made on
/// names it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Covered {
    pub rule: String,
    pub source: String,
}

/// A running container to follow, and the rules that cover it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Target {
    pub id: String,
    pub name: String,
    pub rules: Vec<Covered>,
}

/// The dev container a container's labels say it's for, by key (`crate::devcontainers::key`), which
/// stays the same across rebuilds.
fn dev_key(c: &Container) -> Option<String> {
    c.devcontainer.as_ref().map(|d| crate::devcontainers::key(&d.folder, d.config.as_deref()))
}

/// What `service:` matches in `c`'s lines for a rule on `scope`, or none when the rule doesn't
/// cover `c`. `want` is the rule's dev container key, `dev` is `c`'s, and `dev_apps` the Compose
/// projects each dev container runs as.
fn covers(
    scope: &Scope,
    want: Option<&str>,
    c: &Container,
    pod: Option<&PodOf>,
    dev: Option<&str>,
    dev_apps: &HashMap<String, HashSet<String>>,
) -> Option<String> {
    let service = || c.compose_service.clone().unwrap_or_else(|| c.name.clone());
    match scope {
        Scope::Container { name } => (c.name == *name).then(service),
        Scope::App { name } => (c.compose_project.as_deref() == Some(name.as_str())).then(service),
        Scope::Pod { name } => pod.is_some_and(|p| !p.infra && p.pod == *name).then(|| c.name.clone()),
        Scope::DevContainer { .. } => {
            let want = want?;
            let in_its_app = c.compose_project.as_ref().is_some_and(|p| dev_apps.get(want).is_some_and(|apps| apps.contains(p)));
            (dev == Some(want) || in_its_app).then(|| c.name.clone())
        }
    }
}

/// The running containers enabled rules on the engine cover. Nothing else is followed. `pods` is
/// the Podman pod each container is in, by ID. A rule on a Kubernetes app follows its cluster
/// instead (`super::kube`).
pub(crate) fn plan(rules: &[Rule], containers: &[Container], pods: &HashMap<String, PodOf>) -> Vec<Target> {
    let rules: Vec<(&Rule, Option<String>)> = rules
        .iter()
        .filter(|r| r.enabled && r.scope.kube_app().is_none())
        .map(|r| match &r.scope {
            Scope::DevContainer { folder, config, .. } => (r, Some(crate::devcontainers::key(folder, config.as_deref()))),
            _ => (r, None),
        })
        .collect();
    if rules.is_empty() {
        return Vec::new();
    }
    let devs: Vec<Option<String>> =
        if rules.iter().any(|(_, want)| want.is_some()) { containers.iter().map(dev_key).collect() } else { vec![None; containers.len()] };
    // A Compose dev container is every container in its project, though only the one VS Code opens is labeled.
    let mut dev_apps: HashMap<String, HashSet<String>> = HashMap::new();
    for (c, dev) in containers.iter().zip(&devs) {
        if let (Some(dev), Some(project)) = (dev, &c.compose_project) {
            dev_apps.entry(dev.clone()).or_default().insert(project.clone());
        }
    }
    containers
        .iter()
        .zip(&devs)
        .filter(|(c, _)| c.state == ContainerState::Running)
        .filter_map(|(c, dev)| {
            let covered: Vec<Covered> = rules
                .iter()
                .filter_map(|(r, want)| {
                    let source = covers(&r.scope, want.as_deref(), c, pods.get(&c.id), dev.as_deref(), &dev_apps)?;
                    Some(Covered { rule: r.id.clone(), source })
                })
                .collect();
            (!covered.is_empty()).then(|| Target { id: c.id.clone(), name: c.name.clone(), rules: covered })
        })
        .collect()
}

// ───────────── Reading lines into entries ─────────────

/// Lines from a follow folded into entries, as the Logs tab folds them. An entry is done when the
/// next one starts on its stream, or at the next tick.
#[derive(Default)]
pub(crate) struct Reader {
    streams: [LogStream; 2],
    out: Vec<LogLine>,
    open: [Option<(LogLine, Vec<String>)>; 2],
    done: Vec<(LogLine, Vec<String>)>,
}

impl Reader {
    pub(crate) fn push(&mut self, stderr: bool, raw: &str) {
        self.streams[usize::from(stderr)].push(if stderr { "stderr" } else { "stdout" }, raw, &mut self.out);
        self.fold();
    }

    fn fold(&mut self) {
        for line in self.out.drain(..) {
            let i = usize::from(line.stream == "stderr");
            if line.cont
                && let Some((_, more)) = &mut self.open[i]
            {
                if more.len() < MAX_MORE {
                    more.push(line.text);
                }
                continue;
            }
            if let Some(previous) = self.open[i].replace((line, Vec::new())) {
                self.done.push(previous);
            }
        }
    }

    /// The entries finished by now.
    pub(crate) fn tick(&mut self) -> Vec<(LogLine, Vec<String>)> {
        let (out, streams) = (&mut self.out, &mut self.streams);
        streams.iter_mut().for_each(|s| s.tick(out));
        self.fold();
        self.done.extend(self.open.iter_mut().filter_map(Option::take));
        std::mem::take(&mut self.done)
    }

    pub(crate) fn finish(&mut self) -> Vec<(LogLine, Vec<String>)> {
        let (out, streams) = (&mut self.out, &mut self.streams);
        streams.iter_mut().for_each(|s| s.finish(out));
        self.tick()
    }
}

// ───────────── The runtime ─────────────

pub(super) struct Follower {
    /// The container's name; on a cluster, its name in its pod.
    pub name: String,
    /// The pod it's in, on a Kubernetes cluster.
    pub pod: Option<String>,
    /// The Kubernetes app it's followed for; none for a container on the engine.
    pub kube: Option<String>,
    pub token: CancellationToken,
    pub rules: Vec<Covered>,
    /// Tells this follow apart from an earlier one of the same container.
    pub serial: u64,
}

impl Follower {
    /// How a rule's status lists it: by name, or as `pod/container` on a cluster.
    fn label(&self) -> String {
        match &self.pod {
            Some(pod) => format!("{pod}/{}", self.name),
            None => self.name.clone(),
        }
    }

    fn has(&self, rule: &str) -> bool {
        self.rules.iter().any(|c| c.rule == rule)
    }
}

/// A Kubernetes app's one watch, while enabled rules name the app.
pub(super) struct KubeWatch {
    /// The context it's followed in; none while no context is chosen.
    pub context: Option<String>,
    pub token: CancellationToken,
    pub serial: u64,
    /// Why nothing of the app's is followed, while it isn't.
    pub problem: Option<String>,
}

#[derive(Default)]
pub(super) struct Runtime {
    pub rules: Vec<Rule>,
    pub compiled: HashMap<String, Arc<Compiled>>,
    /// What's followed: a container on the engine by its ID, one on a cluster by
    /// `<app id>/<pod>/<container>`.
    pub followers: HashMap<String, Follower>,
    pub counters: HashMap<String, Counter>,
    pub status: HashMap<String, Status>,
    pub engine: Option<EngineKind>,
    /// The Kubernetes apps enabled rules name, by id.
    pub kube: HashMap<String, KubeWatch>,
    quiet: Option<CancellationToken>,
    /// Recent firings, for insights.
    recent: Vec<Firing>,
}

static RUNTIME: LazyLock<Mutex<Runtime>> = LazyLock::new(Default::default);
static APP: OnceLock<AppHandle> = OnceLock::new();
static PENDING: AtomicU64 = AtomicU64::new(0);
static SERIAL: AtomicU64 = AtomicU64::new(0);

pub(super) fn init(app: AppHandle, rules: Vec<Rule>) {
    let _ = APP.set(app);
    set_rules(&mut RUNTIME.lock_safe(), rules);
}

fn emit_changed() {
    if let Some(app) = APP.get() {
        let _ = app.emit(EVENT_CHANGED, ());
    }
}

pub(super) fn set_rules(rt: &mut Runtime, rules: Vec<Rule>) {
    let now = now_ms();
    let old: HashMap<String, Rule> = rt.rules.drain(..).map(|r| (r.id.clone(), r)).collect();
    rt.compiled.clear();
    for rule in &rules {
        if let Ok(Some(q)) = compile(&rule.query, now) {
            rt.compiled.insert(rule.id.clone(), Arc::new(q));
        }
        // A rule that now looks for something else, or over another window, counts from scratch.
        let same = old.get(&rule.id).is_some_and(|o| o.query == rule.query && o.when == rule.when && o.scope == rule.scope && o.enabled == rule.enabled);
        if !same {
            rt.counters.remove(&rule.id);
        }
    }
    let ids: HashSet<&String> = rules.iter().map(|r| &r.id).collect();
    rt.counters.retain(|id, _| ids.contains(id));
    rt.status.retain(|id, _| ids.contains(id));
    rt.recent.retain(|f| ids.contains(&f.rule));
    rt.rules = rules;
}

/// The rules changed on disk: count with the new ones and work out what to follow again.
pub(super) fn rules_changed(rules: Vec<Rule>) {
    set_rules(&mut RUNTIME.lock_safe(), rules);
    soon();
    emit_changed();
}

pub(super) fn statuses() -> HashMap<String, Status> {
    RUNTIME.lock_safe().status.clone()
}

/// Works out what to follow once things settle.
pub(super) fn soon() {
    let generation = PENDING.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        if PENDING.load(Ordering::SeqCst) == generation {
            reconcile().await;
        }
    });
}

/// Whether an enabled rule follows something on the engine, rather than a cluster.
fn engine_rules(rt: &Runtime) -> bool {
    rt.rules.iter().any(|r| r.enabled && r.scope.kube_app().is_none())
}

/// Engine events that change what rules follow: a container starting, stopping, going away or
/// renamed. Everything else, and everything while the flag is off, is ignored at once.
pub fn on_engine_event(event: &EngineEvent) {
    if event.object_type != "container" {
        return;
    }
    let verb = event.action.split([':', ' ']).next().unwrap_or_default().to_ascii_lowercase();
    if !matches!(verb.as_str(), "start" | "die" | "died" | "destroy" | "remove" | "rename" | "restart") || !super::enabled() {
        return;
    }
    if engine_rules(&RUNTIME.lock_safe()) {
        soon();
    }
}

/// An engine's event stream connected: Quayside started, or switched engines.
pub fn on_connected(_backend: &Backend) {
    if super::enabled() && engine_rules(&RUNTIME.lock_safe()) {
        soon();
    }
}

/// The context the Apps page shows changed: rules on Kubernetes apps follow them there now.
pub(super) fn kube_changed() {
    if super::enabled() && RUNTIME.lock_safe().rules.iter().any(|r| r.enabled && r.scope.kube_app().is_some()) {
        soon();
    }
}

async fn reconcile() {
    let Some(app) = APP.get() else { return };
    if !super::enabled() {
        return stop_all();
    }
    let state = app.try_state::<AppState>();
    let (on_engine, on_cluster) = {
        let rt = RUNTIME.lock_safe();
        (engine_rules(&rt), rt.rules.iter().any(|r| r.enabled && r.scope.kube_app().is_some()))
    };
    // The context the Apps page shows, read only while a rule needs it.
    let context = if on_cluster { state.as_ref().and_then(|s| crate::kube::settings(&s.data_dir()).context) } else { None };
    let (starts, changed) = reconcile_kube(&mut RUNTIME.lock_safe(), context);
    for (id, (serial, token), context) in starts {
        tauri::async_runtime::spawn(kube::watch(id, serial, context, token));
    }
    if changed {
        emit_changed();
    }
    let backend = state.and_then(|s| s.active().and_then(|a| s.backend_for(a.kind).ok()));
    let Some(backend) = backend.filter(|_| on_engine) else {
        let mut rt = RUNTIME.lock_safe();
        if rt.followers.values().any(|f| f.kube.is_none()) {
            stop_engine_followers(&mut rt);
            drop(rt);
            emit_changed();
        }
        return;
    };
    match backend.containers_in_pods().await {
        Ok((containers, pods)) => apply(&backend, &containers, &pods),
        Err(e) => crate::telemetry::event(crate::telemetry::Level::Warn, "log_alerts.list", format!("Alert rules couldn't list containers: {e}"), &[]),
    }
}

/// The rules on a Kubernetes app, each matching on the container's name.
fn kube_rules(rules: &[Rule], app: &str, container: &str) -> Vec<Covered> {
    rules
        .iter()
        .filter(|r| r.enabled && r.scope.kube_app().is_some() && r.scope.name() == app)
        .map(|r| Covered { rule: r.id.clone(), source: container.to_string() })
        .collect()
}

/// What `reconcile_kube` asks to start: an app's watch, its serial and token, and the context.
pub(super) type KubeStart = (String, (u64, CancellationToken), String);

/// Keeps one watch for each Kubernetes app enabled rules name, in `context`, and stops the rest.
/// Returns the watches to start, and whether anything changed.
pub(super) fn reconcile_kube(rt: &mut Runtime, context: Option<String>) -> (Vec<KubeStart>, bool) {
    let wanted: HashSet<String> = rt.rules.iter().filter(|r| r.enabled && r.scope.kube_app().is_some()).map(|r| r.scope.name().to_string()).collect();
    let stale: Vec<String> = rt.kube.iter().filter(|(app, w)| !wanted.contains(*app) || w.context != context).map(|(app, _)| app.clone()).collect();
    let mut changed = !stale.is_empty();
    for app in stale {
        stop_kube(rt, &app);
    }
    let mut start = Vec::new();
    for app in wanted {
        if rt.kube.contains_key(&app) {
            continue;
        }
        let token = CancellationToken::new();
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        if let Some(ctx) = &context {
            start.push((app.clone(), (serial, token.clone()), ctx.clone()));
        }
        let problem = context.is_none().then(|| NO_CONTEXT.to_string());
        rt.kube.insert(app, KubeWatch { context: context.clone(), token, serial, problem });
        changed = true;
    }
    // A rule added to an app that's followed already counts its containers too.
    let rules = &rt.rules;
    for f in rt.followers.values_mut() {
        if let Some(app) = &f.kube {
            f.rules = kube_rules(rules, app, &f.name);
        }
    }
    refresh_following(rt);
    if changed {
        ensure_quiet_checks(rt);
    }
    (start, changed)
}

/// Stops a Kubernetes app's watch and everything it follows.
fn stop_kube(rt: &mut Runtime, app: &str) {
    if let Some(w) = rt.kube.remove(app) {
        w.token.cancel();
    }
    rt.followers.retain(|_, f| {
        let keep = f.kube.as_deref() != Some(app);
        if !keep {
            f.token.cancel();
        }
        keep
    });
}

fn apply(backend: &Backend, containers: &[Container], pods: &HashMap<String, PodOf>) {
    let now = now_ms();
    let mut guard = RUNTIME.lock_safe();
    let rt = &mut *guard;
    if rt.engine != Some(backend.kind) {
        stop_engine_followers(rt);
        rt.engine = Some(backend.kind);
    }
    let targets = plan(&rt.rules, containers, pods);
    rt.followers.retain(|key, f| {
        let keep = f.kube.is_some() || targets.iter().any(|t| &t.id == key);
        if !keep {
            f.token.cancel();
        }
        keep
    });
    for t in targets {
        if let Some(f) = rt.followers.get_mut(&t.id) {
            f.rules = t.rules;
            continue;
        }
        start_counting(rt, &t.rules, now);
        let token = CancellationToken::new();
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        rt.followers.insert(t.id.clone(), Follower { name: t.name, pod: None, kube: None, token: token.clone(), rules: t.rules, serial });
        tauri::async_runtime::spawn(follow(backend.clone(), t.id, serial, token));
    }
    refresh_following(rt);
    ensure_quiet_checks(rt);
    drop(guard);
    emit_changed();
}

/// A rule that wasn't following anything starts its quiet clock now.
fn start_counting(rt: &mut Runtime, rules: &[Covered], now: i64) {
    for c in rules {
        if !rt.followers.values().any(|f| f.has(&c.rule)) {
            rt.counters.entry(c.rule.clone()).or_default().start(now);
        }
    }
}

pub(super) fn refresh_following(rt: &mut Runtime) {
    for rule in &rt.rules {
        let mut names: Vec<String> = rt.followers.values().filter(|f| f.has(&rule.id)).map(Follower::label).collect();
        names.sort();
        let watch = rule.scope.kube_app().and_then(|_| rt.kube.get(rule.scope.name()));
        let status = rt.status.entry(rule.id.clone()).or_default();
        status.following = names;
        status.problem = watch.filter(|_| rule.enabled).and_then(|w| w.problem.clone());
        status.context = watch.and_then(|w| w.context.clone());
    }
}

/// Stops following on the engine: it changed, or nothing there is wanted.
fn stop_engine_followers(rt: &mut Runtime) {
    rt.followers.retain(|_, f| {
        let keep = f.kube.is_some();
        if !keep {
            f.token.cancel();
        }
        keep
    });
    refresh_following(rt);
    ensure_quiet_checks(rt);
}

/// Stops every follow and watch.
pub(super) fn stop_everything(rt: &mut Runtime) {
    for f in rt.followers.values() {
        f.token.cancel();
    }
    rt.followers.clear();
    for w in rt.kube.values() {
        w.token.cancel();
    }
    rt.kube.clear();
    if let Some(quiet) = rt.quiet.take() {
        quiet.cancel();
    }
    for status in rt.status.values_mut() {
        status.following.clear();
        status.problem = None;
        status.context = None;
    }
}

/// The flag went off: stops following and forgets what was counted and fired.
pub(super) fn stop_all() {
    {
        let mut rt = RUNTIME.lock_safe();
        stop_everything(&mut rt);
        rt.counters.clear();
        rt.recent.clear();
        rt.status.clear();
    }
    emit_changed();
}

/// Counts with `rules` and starts the watches their Kubernetes apps need in `context`, as
/// reconciling does with the Apps page's context.
#[cfg(test)]
pub(super) fn follow_kube(rules: Vec<Rule>, context: &str) {
    let starts = {
        let mut rt = RUNTIME.lock_safe();
        set_rules(&mut rt, rules);
        reconcile_kube(&mut rt, Some(context.to_string())).0
    };
    for (id, (serial, token), context) in starts {
        tokio::spawn(kube::watch(id, serial, context, token));
    }
}

/// Quayside is closing: every follow stops.
pub fn shut_down() {
    stop_everything(&mut RUNTIME.lock_safe());
}

async fn follow(backend: Backend, id: String, serial: u64, token: CancellationToken) {
    if let Ok(args) = backend.args_logs(&id, 0) {
        let mut reader = Reader::default();
        let _ = stream_lines(&backend.exe, &args, token, |signal| match signal {
            Signal::Line { stderr, text } => reader.push(stderr, &text),
            Signal::Tick => on_entries(&id, serial, reader.tick()),
            Signal::Started => {}
        })
        .await;
        on_entries(&id, serial, reader.finish());
    }
    // The container stopped, or the follow was stopped.
    end_follow(&id, serial);
}

/// A follow ended, by itself or because it was stopped.
pub(super) fn end_follow(key: &str, serial: u64) {
    let mut guard = RUNTIME.lock_safe();
    if guard.followers.get(key).is_some_and(|f| f.serial == serial) {
        guard.followers.remove(key);
        refresh_following(&mut guard);
        ensure_quiet_checks(&mut guard);
        drop(guard);
        emit_changed();
    }
}

// ───────────── Kubernetes apps ─────────────

/// Counts a container on a Kubernetes cluster for its app's rules, while `watch` is still the app's
/// watch. Returns the follow's serial and token, or none when nothing wants it any more.
pub(super) fn add_kube_follower(rt: &mut Runtime, app: &str, watch: u64, key: &str, pod: &str, container: &str) -> Option<(u64, CancellationToken)> {
    let w = rt.kube.get(app).filter(|w| w.serial == watch && w.problem.is_none())?;
    let token = w.token.child_token();
    let rules = kube_rules(&rt.rules, app, container);
    if rules.is_empty() {
        return None;
    }
    start_counting(rt, &rules, now_ms());
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let follower = Follower { name: container.to_string(), pod: Some(pod.to_string()), kube: Some(app.to_string()), token: token.clone(), rules, serial };
    if let Some(old) = rt.followers.insert(key.to_string(), follower) {
        old.token.cancel();
    }
    refresh_following(rt);
    ensure_quiet_checks(rt);
    Some((serial, token))
}

pub(super) fn kube_follower(app: &str, watch: u64, key: &str, pod: &str, container: &str) -> Option<(u64, CancellationToken)> {
    let started = add_kube_follower(&mut RUNTIME.lock_safe(), app, watch, key, pod, container);
    if started.is_some() {
        emit_changed();
    }
    started
}

/// Stops one follow of a Kubernetes app's: its pod went, or left the app.
pub(super) fn stop_follow(key: &str) {
    let mut guard = RUNTIME.lock_safe();
    if let Some(f) = guard.followers.remove(key) {
        f.token.cancel();
        refresh_following(&mut guard);
        ensure_quiet_checks(&mut guard);
        drop(guard);
        emit_changed();
    }
}

/// Says why a Kubernetes app's rules can't follow it, or with none that they can again. While
/// there's a problem nothing of the app's is followed, so a quiet rule can't fire. Returns whether
/// anything changed.
pub(super) fn set_kube_problem(rt: &mut Runtime, app: &str, watch: u64, problem: Option<String>) -> bool {
    let Some(w) = rt.kube.get_mut(app).filter(|w| w.serial == watch) else { return false };
    if w.problem == problem {
        return false;
    }
    w.problem = problem;
    if w.problem.is_some() {
        rt.followers.retain(|_, f| {
            let keep = f.kube.as_deref() != Some(app);
            if !keep {
                f.token.cancel();
            }
            keep
        });
    }
    refresh_following(rt);
    ensure_quiet_checks(rt);
    true
}

pub(super) fn kube_problem(app: &str, watch: u64, problem: Option<String>) {
    if set_kube_problem(&mut RUNTIME.lock_safe(), app, watch, problem) {
        emit_changed();
    }
}

// ───────────── Firing ─────────────

/// Where a rule fired: the follow, the container's name, and its pod on a cluster.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Where {
    pub key: String,
    pub name: String,
    pub pod: Option<String>,
}

/// A firing on its way out: the rule, where it fired, and what it saw.
#[derive(Debug)]
pub(super) struct Pending {
    pub rule: Rule,
    pub at: Option<Where>,
    pub matches: u32,
    pub lines: Vec<String>,
    pub kind: FiringKind,
}

fn sample(line: &LogLine) -> String {
    let masked = crate::mcp::redact::line(&line.text);
    if masked.chars().count() <= SAMPLE_CHARS { masked } else { masked.chars().take(SAMPLE_CHARS).chain(['…']).collect() }
}

/// Counts what a follow read, and says which rules fire.
pub(super) fn count_entries(rt: &mut Runtime, key: &str, serial: u64, entries: &[(LogLine, Vec<String>)], now: i64) -> Vec<Pending> {
    let mut fired = Vec::new();
    let Some(f) = rt.followers.get(key).filter(|f| f.serial == serial) else { return fired };
    let (name, pod, covered) = (f.name.clone(), f.pod.clone(), f.rules.clone());
    for (line, more) in entries {
        let time = line.timestamp.as_deref().and_then(time_ms);
        for c in &covered {
            let entry = EntryRef { line, more, time, source: &c.source };
            let (Some(q), Some(rule)) = (rt.compiled.get(&c.rule), rt.rules.iter().find(|r| r.id == c.rule)) else { continue };
            if !q.matches(&entry) {
                continue;
            }
            let counter = rt.counters.entry(c.rule.clone()).or_default();
            if let Some(matches) = counter.on_match(rule.when, now, Some(sample(line))) {
                let lines = counter.sample.iter().cloned().collect();
                let at = Where { key: key.to_string(), name: name.clone(), pod: pod.clone() };
                fired.push(Pending { rule: rule.clone(), at: Some(at), matches, lines, kind: FiringKind::AtLeast });
            }
        }
    }
    fired
}

pub(super) fn on_entries(key: &str, serial: u64, entries: Vec<(LogLine, Vec<String>)>) {
    if entries.is_empty() {
        return;
    }
    let fired = count_entries(&mut RUNTIME.lock_safe(), key, serial, &entries, now_ms());
    fired.into_iter().for_each(fire);
}

fn ensure_quiet_checks(rt: &mut Runtime) {
    let wanted = rt.rules.iter().any(|r| r.enabled && matches!(r.when, When::None { .. }) && rt.followers.values().any(|f| f.has(&r.id)));
    match (wanted, rt.quiet.is_some()) {
        (true, false) => {
            let token = CancellationToken::new();
            rt.quiet = Some(token.clone());
            tauri::async_runtime::spawn(async move {
                let mut every = tokio::time::interval(QUIET_EVERY);
                every.tick().await;
                loop {
                    tokio::select! {
                        _ = token.cancelled() => return,
                        _ = every.tick() => check_quiet(),
                    }
                }
            });
        }
        (false, true) => {
            if let Some(quiet) = rt.quiet.take() {
                quiet.cancel();
            }
        }
        _ => {}
    }
}

/// The quiet rules that fire at `now`: those that follow something and saw no match for their
/// window. What a rule doesn't follow, such as a cluster it can't reach, can't make it fire.
pub(super) fn quiet_firings(rt: &mut Runtime, now: i64) -> Vec<Pending> {
    let mut fired = Vec::new();
    for rule in rt.rules.iter().filter(|r| r.enabled && matches!(r.when, When::None { .. })) {
        let mut followed: Vec<(&String, &Follower)> = rt.followers.iter().filter(|(_, f)| f.has(&rule.id)).collect();
        if followed.is_empty() || !rt.counters.entry(rule.id.clone()).or_default().quiet(rule.when, now) {
            continue;
        }
        followed.sort_by_key(|(key, _)| *key);
        // A container's rule names the container; the others speak for everything they follow.
        let at = match (&rule.scope, followed.first()) {
            (Scope::Container { .. }, Some((key, f))) => Some(Where { key: (*key).clone(), name: f.name.clone(), pod: None }),
            _ => None,
        };
        fired.push(Pending { rule: rule.clone(), at, matches: 0, lines: Vec::new(), kind: FiringKind::None });
    }
    fired
}

fn check_quiet() {
    let fired = quiet_firings(&mut RUNTIME.lock_safe(), now_ms());
    fired.into_iter().for_each(fire);
}

/// Where the change timeline keeps what happened around a firing, when it keeps anything.
fn evidence_subject(p: &Pending) -> Option<crate::timeline::Subject> {
    use crate::timeline::Subject;
    let fired_on = p.at.as_ref().filter(|w| w.pod.is_none()).map(|w| Subject::Container(w.name.clone()));
    match &p.rule.scope {
        Scope::App { name } => p.rule.scope.kube_app().is_none().then(|| Subject::App(name.clone())),
        Scope::Container { name } => fired_on.or_else(|| Some(Subject::Container(name.clone()))),
        Scope::Pod { .. } => fired_on,
        Scope::DevContainer { folder, config, .. } => fired_on.or_else(|| Some(Subject::App(crate::devcontainers::timeline_app(folder, config.as_deref())))),
    }
}

/// The firing a pending one becomes, at `at` on `engine` (or in `context`, on a cluster).
pub(super) fn firing_of(p: &Pending, at: i64, engine: Option<EngineKind>, context: Option<String>, changes: Vec<String>) -> Firing {
    let on_engine = p.at.as_ref().filter(|w| w.pod.is_none());
    Firing {
        rule: p.rule.id.clone(),
        rule_name: p.rule.name.clone(),
        at,
        engine,
        context,
        scope: p.rule.scope.clone(),
        container: p.at.as_ref().map(|w| w.name.clone()),
        container_id: on_engine.map(|w| w.key.clone()),
        pod: p.at.as_ref().and_then(|w| w.pod.clone()),
        kind: p.kind,
        matches: p.matches,
        minutes: p.rule.when.minutes(),
        query: p.rule.query.clone(),
        lines: p.lines.clone(),
        changes,
    }
}

fn fire(p: Pending) {
    let (engine, context) = {
        let rt = RUNTIME.lock_safe();
        match p.rule.scope.kube_app() {
            Some(_) => (None, rt.kube.get(p.rule.scope.name()).and_then(|w| w.context.clone())),
            None => match rt.engine {
                Some(engine) => (Some(engine), None),
                None => return,
            },
        }
    };
    tauri::async_runtime::spawn(async move {
        let at = now_ms();
        // What changed just before, from the change timeline while it records.
        let changes = match (engine, evidence_subject(&p)) {
            (Some(engine), Some(subject)) => {
                tokio::task::spawn_blocking(move || crate::timeline::evidence(engine, &subject, Some(at), 3)).await.unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let firing = firing_of(&p, at, engine, context, changes);
        record(&firing);
        crate::telemetry::event(crate::telemetry::Level::Info, "log_alerts.fired", webhook::sentence(&firing), &[]);
        if let Some(app) = APP.get() {
            let _ = app.emit(EVENT_FIRED, &firing);
        }
        emit_changed();
        if p.rule.webhook.is_some() {
            let delivery = match super::saved_url(&p.rule.id).await {
                Ok(url) => webhook::send(&url, &webhook::payload(&p.rule, &firing)).await,
                Err(e) => webhook::Delivery { at: now_ms(), ok: false, status: None, took_ms: 0, error: Some(e.to_string()) },
            };
            if let Some(status) = RUNTIME.lock_safe().status.get_mut(&p.rule.id) {
                status.webhook = Some(delivery);
            }
            emit_changed();
        }
    });
}

fn record(f: &Firing) {
    let mut rt = RUNTIME.lock_safe();
    let status = rt.status.entry(f.rule.clone()).or_default();
    status.fired.insert(0, f.clone());
    status.fired.truncate(FIRED_KEPT);
    rt.recent.retain(|r| !(r.rule == f.rule && r.container == f.container && r.pod == f.pod) && f.at - r.at <= INSIGHT_MS);
    rt.recent.push(f.clone());
}

/// Firings in the last hour, the latest per rule and container, for insights on `engine`: its own,
/// and those on Kubernetes clusters, which every engine's insights show.
pub fn recent(engine: EngineKind, now: u64) -> Vec<Firing> {
    let now = now as i64;
    RUNTIME.lock_safe().recent.iter().filter(|f| f.engine.is_none_or(|e| e == engine) && now - f.at <= INSIGHT_MS).cloned().collect()
}

/// A rule at work on each engine's real logs.
#[cfg(test)]
mod live {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{
        engine::{ObjectType, RunSpec},
        live::{ALPINE, ensure_image, run},
    };

    crate::live::on_every_engine!(
        a_rule_fires_on_a_containers_real_logs,
        a_pod_rule_follows_every_container_in_the_pod,
        a_dev_container_rule_follows_it_across_rebuild
    );

    /// A container that writes three payment errors trips a rule for three in a minute, carrying
    /// those lines and nothing else, a moment after the third is written. The time it took is printed.
    async fn a_rule_fires_on_a_containers_real_logs(b: Backend) {
        let name: &str = &crate::live::name();
        let _ = b.remove(ObjectType::Container, name, true).await;
        ensure_image(&b, ALPINE).await;
        // The errors come after a pause, so the rule follows before they're written; tail 0 reads only new lines.
        let script = "sleep 8; for i in 1 2 3; do echo \"ERROR payment failed for order $i\"; done; while true; do echo heartbeat; sleep 1; done";
        let spec = RunSpec { name: Some(name.into()), image: ALPINE.into(), command: Some(format!("sh -c '{script}'")), ..Default::default() };
        b.run_container(&spec).await.unwrap();
        let (containers, pods) = b.containers_in_pods().await.unwrap();
        let rule = Rule {
            id: "live-payments".into(),
            name: "Payments".into(),
            scope: Scope::container(name),
            query: "\"payment failed\"".into(),
            when: When::AtLeast { count: 3, minutes: 1 },
            webhook: None,
            enabled: true,
            created_ms: 0,
        };
        set_rules(&mut RUNTIME.lock_safe(), vec![rule]);
        apply(&b, &containers, &pods);
        assert_eq!(statuses().get("live-payments").map(|s| s.following.clone()), Some(vec![name.to_string()]), "it follows the container it names");

        let waited = Instant::now();
        let fired = loop {
            if let Some(f) = recent(b.kind, now_ms() as u64).into_iter().find(|f| f.rule == "live-payments") {
                break f;
            }
            if waited.elapsed() > Duration::from_secs(60) {
                stop_all();
                let _ = b.remove(ObjectType::Container, name, true).await;
                panic!("the rule didn't fire within a minute");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        stop_all();
        // When the engine says the third error was written, to time the rule against.
        let logs = run(&b, &["logs", "--timestamps", name]).await;
        let _ = b.remove(ObjectType::Container, name, true).await;
        let third = logs.lines().find(|l| l.contains("order 3")).and_then(|l| l.split_whitespace().next()).and_then(time_ms);
        if let Some(third) = third {
            // By the engine's clock against this PC's: a VM's clock can run a little ahead or behind.
            eprintln!("{}: fired {} ms after the engine says the third error was written", b.kind.display_name(), fired.at - third);
        }
        assert_eq!((fired.kind, fired.matches, fired.container.as_deref()), (FiringKind::AtLeast, 3, Some(name)));
        assert_eq!(fired.lines.len(), 3, "{:?}", fired.lines);
        assert!(fired.lines.iter().all(|l| l.contains("payment failed")), "{:?}", fired.lines);
    }

    /// Waits up to `secs` for `found` to find something, or panics saying what didn't happen.
    async fn until<T>(secs: u64, what: &str, mut found: impl FnMut() -> Option<T>) -> T {
        let waited = Instant::now();
        loop {
            if let Some(it) = found() {
                eprintln!("{what} after {:?}", waited.elapsed());
                return it;
            }
            assert!(waited.elapsed() < Duration::from_secs(secs), "{what} didn't happen within {secs} s; the rules say {:?}", statuses());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn payments(id: &str, scope: Scope) -> Rule {
        Rule {
            id: id.into(),
            name: "Payments".into(),
            scope,
            query: "\"payment failed\"".into(),
            when: When::AtLeast { count: 3, minutes: 1 },
            webhook: None,
            enabled: true,
            created_ms: 0,
        }
    }

    /// Writes three payment errors to a running container's log, from a shell in it.
    async fn write_errors(b: &Backend, container: &str) {
        run(b, &["exec", container, "sh", "-c", "for i in 1 2 3; do echo \"ERROR payment failed for order $i\" > /proc/1/fd/1; done"]).await;
    }

    /// Runs `scenario` as this test, then removes what it made with `clean` whether it passed or not.
    async fn cleaned<F: Future<Output = ()> + Send + 'static>(scenario: F, clean: impl Future<Output = ()>) {
        let result = tokio::spawn(crate::live::current().scope(scenario)).await;
        stop_all();
        clean.await;
        if let Err(e) = result {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    /// A rule on a Podman pod follows each container in it, not its infra container, picks up one
    /// that joins the pod, and fires on the one that wrote the lines. The other engines have no pods.
    async fn a_pod_rule_follows_every_container_in_the_pod(b: Backend) {
        if b.kind != EngineKind::Podman {
            eprintln!("skipped: {} has no pods", b.kind.display_name());
            return;
        }
        // The pod's name is its containers' host name, which takes 63 characters at most: the
        // test's own name is longer, so the pod has a short one of its own.
        let pod = format!("quayside-live-alerts-pod-{:?}", b.kind).to_lowercase();
        crate::live::claim(&b, crate::live::Made::Pod(pod.clone())).await;
        ensure_image(&b, ALPINE).await;
        run(&b, &["pod", "create", "--name", &pod]).await;
        cleaned(pod_scenario(b.clone(), pod), async {}).await;
    }

    async fn pod_scenario(b: Backend, pod: String) {
        let (web, worker): (&str, &str) = (&crate::live::named("web"), &crate::live::named("worker"));
        run(&b, &["run", "-d", "--pod", &pod, "--name", web, ALPINE, "sleep", "600"]).await;
        set_rules(&mut RUNTIME.lock_safe(), vec![payments("live-pod", Scope::Pod { name: pod.clone() })]);
        let (containers, pods) = b.containers_in_pods().await.unwrap();
        assert!(pods.values().any(|p| p.pod == pod && p.infra), "the listing marks the pod's infra container: {pods:?}");
        apply(&b, &containers, &pods);
        assert_eq!(statuses()["live-pod"].following, [web], "it follows the pod's container, and not its infra container");

        run(&b, &["run", "-d", "--pod", &pod, "--name", worker, ALPINE, "sleep", "600"]).await;
        let (containers, pods) = b.containers_in_pods().await.unwrap();
        apply(&b, &containers, &pods);
        assert_eq!(statuses()["live-pod"].following, [web, worker], "and the one that joined");

        // Following starts as the engine answers; lines from before it don't count.
        tokio::time::sleep(Duration::from_secs(2)).await;
        write_errors(&b, worker).await;
        let fired = until(60, "the pod's rule fired", || recent(b.kind, now_ms() as u64).into_iter().find(|f| f.rule == "live-pod")).await;
        assert_eq!((fired.kind, fired.matches, fired.container.as_deref()), (FiringKind::AtLeast, 3, Some(worker)));
        assert_eq!((fired.scope.clone(), fired.engine), (Scope::Pod { name: pod }, Some(EngineKind::Podman)));
        assert!(fired.lines.iter().all(|l| l.contains("payment failed")), "{:?}", fired.lines);
    }

    /// A rule on a dev container follows its container, then the one Rebuild makes in its place,
    /// and fires on that one's lines. Built with the Dev Container CLI, as `devcontainers::live` does.
    async fn a_dev_container_rule_follows_it_across_rebuild(b: Backend) {
        use crate::devcontainers::{live as dev, paths, tool::Cli};
        let Some(npx) = dev::npx() else {
            eprintln!("skipped: npx (Node.js) isn't on PATH");
            return;
        };
        // The sample in a folder named from the test, which the CLI names the image it builds after.
        let dir = crate::live::temp_dir("devc");
        std::fs::create_dir_all(dir.join(".devcontainer")).unwrap();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/devcontainers/hello/.devcontainer/devcontainer.json");
        std::fs::copy(source, dir.join(".devcontainer").join("devcontainer.json")).unwrap();
        let folder = paths::label_form(&dir.to_string_lossy());
        dev::clean(&b, &folder).await;
        let Some(route) = dev::route(&b).await else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let cli = Cli { program: npx, prefix: vec!["-y".into(), dev::CLI.into()] };
        let scenario = dev_scenario(b.clone(), cli, route, folder.clone(), dir.join("quayside-data"));
        let clean = async {
            dev::clean(&b, &folder).await;
            let _ = std::fs::remove_dir_all(&dir);
        };
        cleaned(scenario, clean).await;
    }

    async fn dev_scenario(
        b: Backend,
        cli: crate::devcontainers::tool::Cli,
        route: crate::devcontainers::tool::Route,
        folder: String,
        data: std::path::PathBuf,
    ) {
        use crate::{
            devcontainers::{
                actions::{self, Action, Op, Who},
                commands, paths,
                tool::{self, Target, Tracker},
            },
            timeline::{Actor, same_id},
        };
        let token = CancellationToken::new();
        let config = paths::join(&folder, &[".devcontainer", "devcontainer.json"]);
        let mut tracker = Tracker::new(tool::plan(None, false));
        let target = Target { folder: &folder, config: &config, has_container: false };
        let built = tool::run(&b, &cli, &route, tool::up_args(&cli, &route, &target, false), &mut tracker, &token, &mut |_| {}).await;
        let first = built.unwrap_or_else(|e| panic!("devcontainer up: {e:?}\n{}", tracker.tail())).expect("the CLI names its container");
        // The engine names the CLI's containers: they go with the rest, however the test ends.
        crate::live::made(crate::live::Made::Container(first.clone()));

        // The rule names the dev container as its Logs tab does: its folder and configuration, by their labels.
        let key = crate::devcontainers::key(&folder, Some(&config));
        set_rules(&mut RUNTIME.lock_safe(), vec![payments("live-dev", super::super::dev_container(folder.clone(), Some(config.clone())))]);
        let (containers, pods) = b.containers_in_pods().await.unwrap();
        apply(&b, &containers, &pods);
        let named = |id: &str| containers.iter().find(|c| same_id(&c.id, id)).map(|c| c.name.clone());
        let first_name = named(&first).expect("the CLI's container is listed");
        assert_eq!(statuses()["live-dev"].following, [first_name.as_str()], "it follows the dev container's container");

        // Rebuild through Quayside: the CLI removes the container and makes a new one.
        let dev = commands::find(&b, &data, &key).await.expect("listed from its labels");
        let op = Op { action: Action::Rebuild, key: key.clone(), no_cache: false };
        actions::run(&b, &dev, &op, Who { actor: Actor::You, tool: None }, Some((&cli, &route)), None, &token, &mut |_| {}).await.unwrap();
        let dev = commands::find(&b, &data, &key).await.expect("still listed");
        let second = dev.containers()[0].0.to_string();
        crate::live::made(crate::live::Made::Container(second.clone()));
        assert!(!same_id(&second, &first), "Rebuild made a new container");

        // The engine's events would set this off in the app; here the test asks once the new one runs.
        let (containers, pods) = b.containers_in_pods().await.unwrap();
        apply(&b, &containers, &pods);
        let second_name = containers.iter().find(|c| same_id(&c.id, &second)).map(|c| c.name.clone()).expect("the new container is listed");
        assert_eq!(statuses()["live-dev"].following, [second_name.as_str()], "it follows the new container, and not the old one");

        tokio::time::sleep(Duration::from_secs(2)).await;
        write_errors(&b, &second).await;
        let fired = until(60, "the dev container's rule fired", || recent(b.kind, now_ms() as u64).into_iter().find(|f| f.rule == "live-dev")).await;
        assert_eq!((fired.kind, fired.matches, fired.container.as_deref()), (FiringKind::AtLeast, 3, Some(second_name.as_str())));
        assert!(matches!(&fired.scope, Scope::DevContainer { key: k, .. } if *k == key), "{:?}", fired.scope);
    }
}
