//! The rules at work. Quayside follows the logs of each running container an enabled rule covers
//! on the active engine, reads them as the Logs tab does (`engine::logs`), and counts each rule's
//! matches. What to follow is worked out again when the flag, the rules or the engine change, and
//! when a container starts, stops or goes away, from the engine's event stream Quayside already
//! follows. A quiet rule ("no match for M minutes") is checked every 15 seconds, only while one
//! follows something. With the flag off nothing here runs.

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

use super::{EVENT_CHANGED, EVENT_FIRED, Firing, FiringKind, Preview, Rule, Status, When, webhook};
use crate::{
    engine::{
        Backend,
        logs::{LogLine, LogStream},
        model::{Container, ContainerState, EngineEvent, EngineKind},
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

/// A running container to follow, and the rules that cover it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Target {
    pub id: String,
    pub name: String,
    /// What `service:` matches: its Compose service, or its name.
    pub source: String,
    pub rules: Vec<String>,
}

fn covers(scope: &Scope, c: &Container) -> bool {
    match scope {
        Scope::Container(name) => c.name == *name,
        Scope::App(app) => c.compose_project.as_deref() == Some(app.as_str()),
    }
}

/// The running containers enabled rules cover. Nothing else is followed.
pub(crate) fn plan(rules: &[Rule], containers: &[Container]) -> Vec<Target> {
    containers
        .iter()
        .filter(|c| c.state == ContainerState::Running)
        .filter_map(|c| {
            let rules: Vec<String> = rules.iter().filter(|r| r.enabled && covers(&r.scope, c)).map(|r| r.id.clone()).collect();
            (!rules.is_empty()).then(|| Target {
                id: c.id.clone(),
                name: c.name.clone(),
                source: c.compose_service.clone().unwrap_or_else(|| c.name.clone()),
                rules,
            })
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

struct Follower {
    name: String,
    source: String,
    token: CancellationToken,
    rules: Vec<String>,
    /// Tells this follow apart from an earlier one of the same container.
    serial: u64,
}

#[derive(Default)]
struct Runtime {
    rules: Vec<Rule>,
    compiled: HashMap<String, Arc<Compiled>>,
    followers: HashMap<String, Follower>,
    counters: HashMap<String, Counter>,
    status: HashMap<String, Status>,
    engine: Option<EngineKind>,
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

fn set_rules(rt: &mut Runtime, rules: Vec<Rule>) {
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
    if RUNTIME.lock_safe().rules.iter().any(|r| r.enabled) {
        soon();
    }
}

/// An engine's event stream connected: Quayside started, or switched engines.
pub fn on_connected(_backend: &Backend) {
    if super::enabled() && RUNTIME.lock_safe().rules.iter().any(|r| r.enabled) {
        soon();
    }
}

async fn reconcile() {
    let Some(app) = APP.get() else { return };
    if !super::enabled() {
        return stop_all();
    }
    let wanted = RUNTIME.lock_safe().rules.iter().any(|r| r.enabled);
    let backend = app.try_state::<AppState>().and_then(|s| s.active().and_then(|a| s.backend_for(a.kind).ok()));
    let Some(backend) = backend.filter(|_| wanted) else {
        stop_followers(&mut RUNTIME.lock_safe());
        return emit_changed();
    };
    match backend.containers().await {
        Ok(containers) => apply(&backend, &containers),
        Err(e) => crate::telemetry::event(crate::telemetry::Level::Warn, "log_alerts.list", format!("Alert rules couldn't list containers: {e}"), &[]),
    }
}

fn apply(backend: &Backend, containers: &[Container]) {
    let now = now_ms();
    let mut guard = RUNTIME.lock_safe();
    let rt = &mut *guard;
    if rt.engine != Some(backend.kind) {
        stop_followers(rt);
        rt.engine = Some(backend.kind);
    }
    let targets = plan(&rt.rules, containers);
    rt.followers.retain(|id, f| {
        let keep = targets.iter().any(|t| &t.id == id);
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
        for rule in &t.rules {
            if !rt.followers.values().any(|f| f.rules.contains(rule)) {
                rt.counters.entry(rule.clone()).or_default().start(now);
            }
        }
        let token = CancellationToken::new();
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        rt.followers.insert(t.id.clone(), Follower { name: t.name, source: t.source, token: token.clone(), rules: t.rules, serial });
        tauri::async_runtime::spawn(follow(backend.clone(), t.id, serial, token));
    }
    refresh_following(rt);
    ensure_quiet_checks(rt);
    drop(guard);
    emit_changed();
}

fn refresh_following(rt: &mut Runtime) {
    for rule in &rt.rules {
        let mut names: Vec<String> = rt.followers.values().filter(|f| f.rules.contains(&rule.id)).map(|f| f.name.clone()).collect();
        names.sort();
        rt.status.entry(rule.id.clone()).or_default().following = names;
    }
}

fn stop_followers(rt: &mut Runtime) {
    for f in rt.followers.values() {
        f.token.cancel();
    }
    rt.followers.clear();
    if let Some(quiet) = rt.quiet.take() {
        quiet.cancel();
    }
    for status in rt.status.values_mut() {
        status.following.clear();
    }
}

/// The flag went off: stops following and forgets what was counted and fired.
pub(super) fn stop_all() {
    {
        let mut rt = RUNTIME.lock_safe();
        stop_followers(&mut rt);
        rt.counters.clear();
        rt.recent.clear();
        rt.status.clear();
    }
    emit_changed();
}

/// Quayside is closing: every follow stops.
pub fn shut_down() {
    stop_followers(&mut RUNTIME.lock_safe());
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
    let mut guard = RUNTIME.lock_safe();
    if guard.followers.get(&id).is_some_and(|f| f.serial == serial) {
        guard.followers.remove(&id);
        refresh_following(&mut guard);
        ensure_quiet_checks(&mut guard);
        drop(guard);
        emit_changed();
    }
}

/// A firing on its way out: the rule, where it fired, and what it saw.
struct Pending {
    rule: Rule,
    container: Option<(String, String)>,
    matches: u32,
    lines: Vec<String>,
    kind: FiringKind,
}

fn sample(line: &LogLine) -> String {
    let masked = crate::mcp::redact::line(&line.text);
    if masked.chars().count() <= SAMPLE_CHARS { masked } else { masked.chars().take(SAMPLE_CHARS).chain(['…']).collect() }
}

fn on_entries(id: &str, serial: u64, entries: Vec<(LogLine, Vec<String>)>) {
    if entries.is_empty() {
        return;
    }
    let now = now_ms();
    let mut fired = Vec::new();
    {
        let mut guard = RUNTIME.lock_safe();
        let rt = &mut *guard;
        let Some(f) = rt.followers.get(id).filter(|f| f.serial == serial) else { return };
        let (name, source, rules) = (f.name.clone(), f.source.clone(), f.rules.clone());
        for (line, more) in &entries {
            let entry = EntryRef { line, more, time: line.timestamp.as_deref().and_then(time_ms), source: &source };
            for id_of in &rules {
                let (Some(q), Some(rule)) = (rt.compiled.get(id_of), rt.rules.iter().find(|r| &r.id == id_of)) else { continue };
                if !q.matches(&entry) {
                    continue;
                }
                let counter = rt.counters.entry(id_of.clone()).or_default();
                if let Some(matches) = counter.on_match(rule.when, now, Some(sample(line))) {
                    let lines = counter.sample.iter().cloned().collect();
                    fired.push(Pending { rule: rule.clone(), container: Some((id.to_string(), name.clone())), matches, lines, kind: FiringKind::AtLeast });
                }
            }
        }
    }
    fired.into_iter().for_each(fire);
}

fn ensure_quiet_checks(rt: &mut Runtime) {
    let wanted = rt.rules.iter().any(|r| r.enabled && matches!(r.when, When::None { .. }) && rt.followers.values().any(|f| f.rules.contains(&r.id)));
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

fn check_quiet() {
    let now = now_ms();
    let mut fired = Vec::new();
    {
        let mut guard = RUNTIME.lock_safe();
        let rt = &mut *guard;
        for rule in rt.rules.iter().filter(|r| r.enabled && matches!(r.when, When::None { .. })) {
            let followed: Vec<(&String, &Follower)> = rt.followers.iter().filter(|(_, f)| f.rules.contains(&rule.id)).collect();
            if followed.is_empty() || !rt.counters.entry(rule.id.clone()).or_default().quiet(rule.when, now) {
                continue;
            }
            // A container's rule names the container; an app's speaks for the whole app.
            let container = match (&rule.scope, followed.first()) {
                (Scope::Container(_), Some((id, f))) => Some(((*id).clone(), f.name.clone())),
                _ => None,
            };
            fired.push(Pending { rule: rule.clone(), container, matches: 0, lines: Vec::new(), kind: FiringKind::None });
        }
    }
    fired.into_iter().for_each(fire);
}

fn fire(p: Pending) {
    let Some(engine) = RUNTIME.lock_safe().engine else { return };
    tauri::async_runtime::spawn(async move {
        let at = now_ms();
        let subject = match (&p.rule.scope, &p.container) {
            (Scope::App(app), _) => crate::timeline::Subject::App(app.clone()),
            (Scope::Container(_), Some((_, name))) | (Scope::Container(name), None) => crate::timeline::Subject::Container(name.clone()),
        };
        // What changed just before, from the change timeline while it records.
        let changes = tokio::task::spawn_blocking(move || crate::timeline::evidence(engine, &subject, Some(at), 3)).await.unwrap_or_default();
        let firing = Firing {
            rule: p.rule.id.clone(),
            rule_name: p.rule.name.clone(),
            at,
            engine,
            scope: p.rule.scope.clone(),
            container: p.container.as_ref().map(|(_, name)| name.clone()),
            container_id: p.container.as_ref().map(|(id, _)| id.clone()),
            kind: p.kind,
            matches: p.matches,
            minutes: p.rule.when.minutes(),
            query: p.rule.query.clone(),
            lines: p.lines,
            changes,
        };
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
    rt.recent.retain(|r| !(r.rule == f.rule && r.container == f.container) && f.at - r.at <= INSIGHT_MS);
    rt.recent.push(f.clone());
}

/// Firings in the last hour on `engine`, the latest per rule and container, for insights.
pub fn recent(engine: EngineKind, now: u64) -> Vec<Firing> {
    let now = now as i64;
    RUNTIME.lock_safe().recent.iter().filter(|f| f.engine == engine && now - f.at <= INSIGHT_MS).cloned().collect()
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

    crate::live::on_every_engine!(a_rule_fires_on_a_containers_real_logs);

    /// A container that writes three payment errors trips a rule for three in a minute, carrying
    /// those lines and nothing else, a moment after the third is written. The time it took is printed.
    async fn a_rule_fires_on_a_containers_real_logs(b: Backend) {
        let name = "quayside-live-alerts";
        let _ = b.remove(ObjectType::Container, name, true).await;
        ensure_image(&b, ALPINE).await;
        // The errors come after a pause, so the rule follows before they're written; tail 0 reads only new lines.
        let script = "sleep 8; for i in 1 2 3; do echo \"ERROR payment failed for order $i\"; done; while true; do echo heartbeat; sleep 1; done";
        let spec = RunSpec { name: Some(name.into()), image: ALPINE.into(), command: Some(format!("sh -c '{script}'")), ..Default::default() };
        b.run_container(&spec).await.unwrap();
        let containers = b.containers().await.unwrap();
        let rule = Rule {
            id: "live-payments".into(),
            name: "Payments".into(),
            scope: Scope::Container(name.into()),
            query: "\"payment failed\"".into(),
            when: When::AtLeast { count: 3, minutes: 1 },
            webhook: None,
            enabled: true,
            created_ms: 0,
        };
        set_rules(&mut RUNTIME.lock_safe(), vec![rule]);
        apply(&b, &containers);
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
}
