//! OpenTelemetry export: every call the Diagnostics page records, sent as OTLP over HTTP (JSON) to a
//! collector the user picks, such as the Aspire dashboard, Jaeger or an OpenTelemetry Collector.
//! Calls become spans (nested under the request or tool call that caused them), failures also
//! become log records, and each operation's count and duration become metrics.
//!
//! Off by default. Turned on from the Diagnostics page (saved in `otel.json`), or by the standard
//! `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_HEADERS` variables, which win over the
//! saved endpoint and headers. Header values (API keys) live in the OS credential store. The data is
//! what the call log already holds, secrets masked; turning off details leaves out command lines,
//! URLs, arguments and failure output.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    ai::secrets::{self, Secret},
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    telemetry::{Call, CallKind, Outcome, TraceIds},
};

/// What may be sent: the call log's kinds, plus the UI's own calls into the backend.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Command,
    Stream,
    Http,
    Ipc,
    Mcp,
    DockerApi,
    Ui,
}

impl Source {
    const ALL: [Source; 7] = [Source::Command, Source::Stream, Source::Http, Source::Ipc, Source::Mcp, Source::DockerApi, Source::Ui];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }

    fn of(kind: CallKind) -> Self {
        match kind {
            CallKind::Command => Source::Command,
            CallKind::Stream => Source::Stream,
            CallKind::Http => Source::Http,
            // An extension's call reaches Quayside the way the window's own calls do.
            CallKind::Ipc | CallKind::Extension => Source::Ipc,
            CallKind::Mcp => Source::Mcp,
            CallKind::DockerApi => Source::DockerApi,
        }
    }
}

pub const DEFAULT_ENDPOINT: &str = "http://localhost:4318";

/// `otel.json`. Every field has a default, so older and newer files both read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    /// The collector's OTLP/HTTP base address; `/v1/traces`, `/v1/logs` and `/v1/metrics` are added.
    pub endpoint: String,
    pub traces: bool,
    pub metrics: bool,
    pub logs: bool,
    pub sources: Vec<Source>,
    /// Command lines, URLs, tool arguments and failure output (masked), not only operation names.
    pub details: bool,
    /// Where Open Trace goes: an Aspire dashboard's address, or a link with `{traceId}` in it.
    pub viewer: String,
    /// Export goes to the Aspire dashboard Quayside runs (`crate::dashboard`), and Open Trace signs in to it.
    pub dashboard: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            endpoint: DEFAULT_ENDPOINT.into(),
            traces: true,
            metrics: true,
            logs: true,
            sources: Source::ALL.to_vec(),
            details: true,
            viewer: String::new(),
            dashboard: false,
        }
    }
}

/// What the Diagnostics page shows about the exporter.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub settings: Settings,
    /// Calls are going out now.
    pub active: bool,
    /// Open Trace has somewhere to go: Quayside's own dashboard, or a viewer link.
    pub can_open: bool,
    /// The endpoint actually used: the environment's, when it sets one.
    pub endpoint: String,
    /// `OTEL_EXPORTER_OTLP_ENDPOINT` is set, so export is on whatever the saved setting says.
    pub from_environment: bool,
    pub has_headers: bool,
    pub credential_store: bool,
    pub spans: u64,
    pub logs: u64,
    pub metric_exports: u64,
    pub dropped: u64,
    pub failures: u64,
    pub last_error: Option<String>,
    /// Unix milliseconds of the last export the collector accepted.
    pub last_success: Option<u64>,
    /// The last half hour, a minute at a time, oldest first: what went out and what didn't.
    pub history: Vec<Minute>,
}

/// One minute of exporting.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Minute {
    /// Unix milliseconds at the start of the minute.
    pub at: u64,
    pub sent: u64,
    pub dropped: u64,
    /// Requests the collector didn't take.
    pub failures: u64,
}

const HISTORY_MINUTES: usize = 30;
static HISTORY: Mutex<VecDeque<Minute>> = Mutex::new(VecDeque::new());

/// Adds to the current minute, starting a new one (and forgetting the oldest) as time moves on.
fn note(update: impl FnOnce(&mut Minute)) {
    note_at(now_ns() / 1_000_000, update);
}

fn note_at(now_ms: u64, update: impl FnOnce(&mut Minute)) {
    let at = now_ms - now_ms % 60_000;
    let mut history = HISTORY.lock_safe();
    if history.back().is_none_or(|m| m.at < at) {
        history.push_back(Minute { at, ..Minute::default() });
    }
    while history.front().is_some_and(|m| m.at + (HISTORY_MINUTES as u64) * 60_000 <= at) {
        history.pop_front();
    }
    if let Some(minute) = history.back_mut() {
        update(minute);
    }
}

fn dropped(n: u64) {
    if n > 0 {
        DROPPED.fetch_add(n, Ordering::Relaxed);
        note(|m| m.dropped += n);
    }
}

/// The last half hour with a slot for every minute, so quiet minutes show as gaps.
fn history(now_ms: u64) -> Vec<Minute> {
    let now = now_ms - now_ms % 60_000;
    let first = now - (HISTORY_MINUTES as u64 - 1) * 60_000;
    let kept = HISTORY.lock_safe();
    (0..HISTORY_MINUTES as u64)
        .map(|i| first + i * 60_000)
        .map(|at| kept.iter().find(|m| m.at == at).copied().unwrap_or(Minute { at, ..Minute::default() }))
        .collect()
}

struct Config {
    settings: Settings,
    endpoint: String,
    from_environment: bool,
    /// Parsed `key=value,…` pairs from the environment or the credential store.
    headers: Vec<(String, String)>,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static SOURCES: AtomicU8 = AtomicU8::new(0);
static SIGNALS: AtomicU8 = AtomicU8::new(0);
static DETAILS: AtomicBool = AtomicBool::new(true);
const TRACES: u8 = 1;
const LOGS: u8 = 2;
const METRICS: u8 = 4;

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static SETTINGS_PATH: OnceLock<PathBuf> = OnceLock::new();
static QUEUE: Mutex<Queue> = Mutex::new(Queue { spans: Vec::new(), logs: Vec::new() });
static METRIC_DATA: Mutex<Option<HashMap<MetricKey, Aggregate>>> = Mutex::new(None);
static STARTED_NS: OnceLock<u64> = OnceLock::new();
static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();

static SPANS: AtomicU64 = AtomicU64::new(0);
static LOG_COUNT: AtomicU64 = AtomicU64::new(0);
static METRIC_EXPORTS: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static FAILURES: AtomicU64 = AtomicU64::new(0);
static LAST_SUCCESS: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Held in memory while the collector is down; past this, the oldest wait is over and new ones drop.
const MAX_QUEUE: usize = 4096;
const BATCH: usize = 512;
const FLUSH_EVERY: Duration = Duration::from_secs(2);
const METRICS_EVERY: Duration = Duration::from_secs(10);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(10);
/// Duration histogram bounds, in seconds.
const BOUNDS: [f64; 14] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0];

/// A span or log record, with the resource it belongs to: `quayside`, or the engine CLI that ran.
type Item = (String, Value);

struct Queue {
    spans: Vec<Item>,
    logs: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MetricKey {
    /// `quayside.call.kind`: the call log's kind, or `ui` for the window's own calls.
    kind: &'static str,
    operation: String,
    outcome: Outcome,
}

/// The slowest call since the last metrics export, sent with the histogram so a chart's spike
/// links to its trace.
#[derive(Debug, Clone, Default)]
struct Exemplar {
    seconds: f64,
    time_ns: u64,
    trace_id: String,
    span_id: String,
}

#[derive(Debug, Clone, Default)]
struct Aggregate {
    count: u64,
    /// Streams count but have no duration: they last as long as someone watches.
    timed: u64,
    sum: f64,
    min: f64,
    max: f64,
    buckets: [u64; BOUNDS.len() + 1],
    slowest: Option<Exemplar>,
}

/// The containers for one metrics export: how many are in each state, and the stats the engine last
/// gave for each running one, with its image.
#[derive(Debug, Clone, Default)]
struct ContainerSample {
    engine: String,
    /// Container count by state.
    states: Vec<(String, u64)>,
    stats: Vec<(crate::engine::model::ContainerStats, String)>,
}

/// How often the exporter looks at what it knows about the engine in use.
const SAMPLE_EVERY: Duration = Duration::from_secs(15);
/// The least time between the exporter's own reads, so it stays within a hidden window's budget of
/// 2 engine calls a minute (docs/performance.md) even with the window in the tray.
const OWN_READ_GAP_MS: u64 = 30_000;
/// How often container stats are read for export while the window isn't reading them.
const STATS_EVERY_MS: u64 = 60_000;
/// How often the lists are read again when no engine event said they changed.
const REFRESH_EVERY_MS: u64 = 5 * 60_000;
/// How long an engine that stopped answering waits before the exporter asks it again.
const RETRY_EVERY_MS: u64 = 60_000;
/// How long a change waits for the window to read the list again before the exporter does.
const CHANGE_GRACE_MS: u64 = 10_000;

/// The active engine's images and volumes, and whether it answered, for one metrics export.
#[derive(Debug, Clone, Default, PartialEq)]
struct Inventory {
    engine: String,
    up: bool,
    /// How many images, and their total size in bytes.
    images: Option<(u64, u64)>,
    volumes: Option<u64>,
}

/// A read metrics export can make itself, when the window hasn't made it lately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    Containers,
    Stats,
    Images,
    Volumes,
}

/// When something was read, by the window or the exporter, and when an engine event first said it
/// changed since, in Unix milliseconds.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    at: Option<u64>,
    changed: Option<u64>,
}

impl Seen {
    fn read(&mut self, now: u64) {
        *self = Seen { at: Some(now), changed: None };
    }

    fn change(&mut self, now: u64) {
        if self.at.is_some() && self.changed.is_none() {
            self.changed = Some(now);
        }
    }

    /// Never read, changed long enough ago that the window had its chance to read it, or older than `every`.
    fn due(&self, now: u64, every: u64) -> bool {
        self.at.is_none_or(|at| self.changed.is_some_and(|c| now.saturating_sub(c) >= CHANGE_GRACE_MS) || now.saturating_sub(at) >= every)
    }

    fn within(&self, now: u64, window: u64) -> bool {
        self.at.is_some_and(|at| now.saturating_sub(at) < window)
    }
}

/// What metrics export knows about the engine in use. The window's own reads fill it in as they
/// happen, engine events say what's out of date, and the exporter reads only what the window hasn't
/// read lately (`next_read`), so with the window open it rarely asks the engine anything.
#[derive(Debug, Clone, Default)]
struct Picture {
    engine: Option<EngineKind>,
    /// Whether the engine answered its last container list.
    up: Option<bool>,
    /// Container count by state, from the last list.
    states: Vec<(String, u64)>,
    /// Each container's name, ID and image, to put an image on its stats.
    containers: Vec<(String, String, String)>,
    running: bool,
    stats: Vec<crate::engine::model::ContainerStats>,
    images: Option<(u64, u64)>,
    volumes: Option<u64>,
    seen_containers: Seen,
    seen_stats: Seen,
    seen_images: Seen,
    seen_volumes: Seen,
    /// When the exporter last read the engine itself.
    own: Option<u64>,
}

impl Picture {
    /// The picture for `engine`, started again when the engine in use changed.
    fn of(&mut self, engine: EngineKind) -> &mut Self {
        if self.engine != Some(engine) {
            *self = Picture { engine: Some(engine), ..Picture::default() };
        }
        self
    }

    /// Takes in a container list, or the engine not answering for one. Returns whether the engine
    /// started or stopped answering with it.
    fn saw_containers(&mut self, now: u64, list: Option<&[crate::engine::model::Container]>) -> Option<bool> {
        self.seen_containers.read(now);
        let was = self.up;
        self.up = Some(list.is_some());
        let Some(list) = list else {
            return (was != Some(false)).then_some(false);
        };
        let mut states: Vec<(String, u64)> = Vec::new();
        for c in list {
            let state = serde_json::to_value(c.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "unknown".into());
            match states.iter_mut().find(|(s, _)| *s == state) {
                Some((_, n)) => *n += 1,
                None => states.push((state, 1)),
            }
        }
        self.states = states;
        self.containers = list.iter().map(|c| (c.name.clone(), c.id.clone(), c.image.clone())).collect();
        self.running = list.iter().any(|c| c.state == crate::engine::model::ContainerState::Running);
        (was == Some(false)).then_some(true)
    }

    fn saw_stats(&mut self, now: u64, stats: &[crate::engine::model::ContainerStats]) {
        self.seen_stats.read(now);
        self.stats = stats.to_vec();
    }

    fn saw_images(&mut self, now: u64, images: Option<&[crate::engine::model::Image]>) {
        self.seen_images.read(now);
        self.images = images.map(|list| (list.len() as u64, list.iter().filter_map(|i| i.size_bytes).sum()));
    }

    fn saw_volumes(&mut self, now: u64, count: Option<usize>) {
        self.seen_volumes.read(now);
        self.volumes = count.map(|n| n as u64);
    }

    /// Marks what an engine event changed. Exec, attach, health and mount events change nothing
    /// exported. Docker and WSL Containers say "die" and "destroy", Podman "died" and "remove".
    fn event(&mut self, now: u64, event: &crate::engine::model::EngineEvent) {
        if self.engine != Some(event.engine) {
            return;
        }
        let verb = event.action.split([':', ' ']).next().unwrap_or_default().to_ascii_lowercase();
        match (event.object_type.as_str(), verb.as_str()) {
            ("container", "create" | "start" | "restart" | "stop" | "die" | "died" | "kill" | "destroy" | "remove" | "pause" | "unpause" | "rename") => {
                self.seen_containers.change(now)
            }
            ("image", "pull" | "delete" | "remove" | "untag" | "tag" | "import" | "load" | "loadfromarchive" | "prune" | "build") => {
                self.seen_images.change(now)
            }
            ("volume", "create" | "destroy" | "remove" | "prune") => self.seen_volumes.change(now),
            _ => {}
        }
    }

    /// What the exporter should read itself now, if anything: one read at least `OWN_READ_GAP_MS`
    /// after its last, and only what the window hasn't read lately. An engine that stopped
    /// answering is asked for its containers once a minute, and nothing else.
    fn next_read(&self, now: u64) -> Option<Read> {
        if self.own.is_some_and(|at| now.saturating_sub(at) < OWN_READ_GAP_MS) {
            return None;
        }
        if self.up == Some(false) {
            return self.seen_containers.due(now, RETRY_EVERY_MS).then_some(Read::Containers);
        }
        if self.seen_containers.due(now, REFRESH_EVERY_MS) {
            Some(Read::Containers)
        } else if self.running && self.seen_stats.due(now, STATS_EVERY_MS) {
            Some(Read::Stats)
        } else if self.seen_images.due(now, REFRESH_EVERY_MS) {
            Some(Read::Images)
        } else if self.seen_volumes.due(now, REFRESH_EVERY_MS) {
            Some(Read::Volumes)
        } else {
            None
        }
    }

    /// The containers for an export, while the last list is recent enough to stand for now: within
    /// two refreshes, and stats within two of their reads.
    fn sample(&self, now: u64) -> Option<ContainerSample> {
        let engine = self.engine?;
        if self.up != Some(true) || !self.seen_containers.within(now, 2 * REFRESH_EVERY_MS) {
            return None;
        }
        let image_of = |s: &crate::engine::model::ContainerStats| {
            self.containers
                .iter()
                .find(|(name, id, _)| *name == s.name || (!s.id.is_empty() && (id.starts_with(&s.id) || s.id.starts_with(id.as_str()))))
                .map(|(.., image)| image.clone())
                .unwrap_or_default()
        };
        let stats = if self.seen_stats.within(now, 2 * STATS_EVERY_MS) { self.stats.iter().map(|s| (s.clone(), image_of(s))).collect() } else { Vec::new() };
        Some(ContainerSample { engine: engine.display_name().to_string(), states: self.states.clone(), stats })
    }

    /// Whether the engine answered, and its images and volumes, for an export: each part while it's
    /// within two refreshes of being read.
    fn inventory(&self, now: u64) -> Option<Inventory> {
        let engine = self.engine?;
        let up = self.up?;
        if !self.seen_containers.within(now, 2 * REFRESH_EVERY_MS) {
            return None;
        }
        let fresh = |seen: &Seen| up && seen.within(now, 2 * REFRESH_EVERY_MS);
        Some(Inventory {
            engine: engine.display_name().to_string(),
            up,
            images: self.images.filter(|_| fresh(&self.seen_images)),
            volumes: self.volumes.filter(|_| fresh(&self.seen_volumes)),
        })
    }
}

static PICTURE: LazyLock<Mutex<Picture>> = LazyLock::new(Default::default);

/// Whether metrics are going out; the exporter keeps its picture only then.
fn sampling() -> bool {
    ENABLED.load(Ordering::Relaxed) && SIGNALS.load(Ordering::Relaxed) & METRICS != 0
}

fn now_ms() -> u64 {
    now_ns() / 1_000_000
}

/// A container list the engine gave whoever asked, the window or the exporter, or its failure to
/// give one. A change in whether the engine answers is also a log record.
pub fn saw_containers(engine: EngineKind, list: Result<&[crate::engine::model::Container], &EngineError>) {
    if !sampling() {
        return;
    }
    let answering = PICTURE.lock_safe().of(engine).saw_containers(now_ms(), list.ok());
    let name = engine.display_name();
    match (answering, list) {
        (Some(true), _) => crate::telemetry::event(
            crate::telemetry::Level::Info,
            "engine.answering",
            format!("{name} is answering again."),
            &[("quayside.engine", name.into())],
        ),
        (Some(false), Err(e)) => crate::telemetry::event(
            crate::telemetry::Level::Error,
            "engine.unreachable",
            format!("{name} stopped answering: {e}"),
            &[("quayside.engine", name.into())],
        ),
        _ => {}
    }
}

/// The containers' stats the engine gave whoever asked; empty when it gave none.
pub fn saw_stats(engine: EngineKind, stats: &[crate::engine::model::ContainerStats]) {
    if sampling() {
        PICTURE.lock_safe().of(engine).saw_stats(now_ms(), stats);
    }
}

/// The images the engine listed for whoever asked, or `None` when it couldn't.
pub fn saw_images(engine: EngineKind, images: Option<&[crate::engine::model::Image]>) {
    if sampling() {
        PICTURE.lock_safe().of(engine).saw_images(now_ms(), images);
    }
}

/// How many volumes the engine listed for whoever asked, or `None` when it couldn't.
pub fn saw_volumes(engine: EngineKind, count: Option<usize>) {
    if sampling() {
        PICTURE.lock_safe().of(engine).saw_volumes(now_ms(), count);
    }
}

/// An engine event: what it changes is read again, by the window if it's open, else by the exporter.
pub fn on_engine_event(event: &crate::engine::model::EngineEvent) {
    if sampling() {
        PICTURE.lock_safe().event(now_ms(), event);
    }
}

/// What metrics export should read from `engine` itself now, if anything. Asking counts as reading,
/// so the next read waits its turn even when this one fails.
pub fn next_read(engine: EngineKind) -> Option<Read> {
    if !sampling() {
        return None;
    }
    let now = now_ms();
    let mut picture = PICTURE.lock_safe();
    let picture = picture.of(engine);
    let read = picture.next_read(now)?;
    picture.own = Some(now);
    Some(read)
}

/// Reads from the engine in use what metrics export needs and the window hasn't read lately, if
/// anything, and returns what it read. The engine command runs quietly, so the call log marks it as
/// a background call; what it found is taken in outside, where a change in whether the engine
/// answers is also a log record.
pub async fn read_for_export(backend: &crate::engine::Backend) -> Option<Read> {
    let kind = backend.kind;
    let read = next_read(kind)?;
    match read {
        Read::Containers => saw_containers(kind, crate::telemetry::quietly(backend.containers()).await.as_deref()),
        Read::Stats => saw_stats(kind, crate::telemetry::quietly(backend.stats()).await.as_deref().unwrap_or_default()),
        Read::Images => saw_images(kind, crate::telemetry::quietly(backend.images()).await.as_deref().ok()),
        Read::Volumes => saw_volumes(kind, crate::telemetry::quietly(backend.volumes()).await.ok().map(|v| v.len())),
    }
    Some(read)
}

/// What's connected to Quayside: Docker clients through its Docker API endpoint and agents through its MCP server.
#[derive(Debug, Clone, Copy, Default)]
pub struct Activity {
    pub docker_api_connections: u64,
    pub docker_api_requests: u64,
    pub mcp_agents: u64,
}

static ACTIVITY: Mutex<Option<Activity>> = Mutex::new(None);

pub fn observe_activity(activity: Activity) {
    *ACTIVITY.lock_safe() = Some(activity);
}

/// Quayside's own resident memory, where the platform says.
#[cfg(windows)]
fn process_memory() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing, and `counters` is a
    // properly sized, writable PROCESS_MEMORY_COUNTERS whose `cb` says so.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    (ok != 0).then_some(counters.WorkingSetSize as u64)
}

#[cfg(target_os = "linux")]
fn process_memory() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf only reads a configuration value.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (page > 0).then(|| pages * page as u64)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_memory() -> Option<u64> {
    None
}

type Sampler = std::sync::Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;
static SAMPLER: OnceLock<Sampler> = OnceLock::new();

/// How the exporter reads what it needs from the engine in use (`next_read`); set once at startup
/// by `lib.rs`.
pub fn set_sampler(sampler: Sampler) {
    let _ = SAMPLER.set(sampler);
}

fn now_ns() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or_default()
}

// ───────────── Settings ─────────────

/// Accepts a base address or one with a signal path, keeping only the base: `http(s)://host[:port][/prefix]`.
pub fn normalize_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let url = reqwest::Url::parse(trimmed).map_err(|_| format!("{trimmed} isn't a web address. Use one like {DEFAULT_ENDPOINT}."))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err("The endpoint must be an http:// or https:// address.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Put credentials in the headers, not the address.".into());
    }
    let mut base = url.as_str().trim_end_matches('/').to_string();
    for signal in ["/v1/traces", "/v1/logs", "/v1/metrics"] {
        if let Some(stripped) = base.strip_suffix(signal) {
            base = stripped.to_string();
        }
    }
    Ok(base)
}

/// The Aspire dashboard's trace page, added when the viewer address has no `{traceId}` of its own.
const ASPIRE_TRACE_PATH: &str = "/traces/detail/{traceId}?spanId={spanId}";

/// Empty (no viewer), or an http(s) link with `{traceId}` in it. A bare address is taken as an
/// Aspire dashboard's: `http://localhost:18888` becomes `http://localhost:18888/traces/detail/{traceId}?spanId={spanId}`.
pub fn normalize_viewer(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let probe = trimmed.replace("{traceId}", "0").replace("{spanId}", "0");
    let url = reqwest::Url::parse(&probe).map_err(|_| format!("{trimmed} isn't a web address. Use one like http://localhost:18888."))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err("The trace viewer must be an http:// or https:// address.".into());
    }
    Ok(if trimmed.contains("{traceId}") { trimmed.to_string() } else { format!("{}{ASPIRE_TRACE_PATH}", trimmed.trim_end_matches('/')) })
}

/// `OTEL_EXPORTER_OTLP_HEADERS` format: `key=value,key2=value2`, values percent-decoded.
pub fn parse_headers(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for pair in text.split([',', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').ok_or_else(|| "Write each header as name=value, separated by commas.".to_string())?;
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(format!("{key} isn't a valid header name."));
        }
        let value: String = percent_decode(value.trim());
        if value.chars().any(char::is_control) {
            return Err(format!("The value for {key} has characters a header can't hold."));
        }
        out.push((key.to_string(), value));
    }
    Ok(out)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn apply(settings: Settings) {
    let env_endpoint = env("OTEL_EXPORTER_OTLP_ENDPOINT").and_then(|e| normalize_endpoint(&e).ok());
    let disabled = env("OTEL_SDK_DISABLED").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let from_environment = env_endpoint.is_some();
    let headers = match env("OTEL_EXPORTER_OTLP_HEADERS") {
        Some(text) => parse_headers(&text).unwrap_or_default(),
        None => secrets::get(Secret::OtlpHeaders).ok().flatten().and_then(|t| parse_headers(&t).ok()).unwrap_or_default(),
    };
    let endpoint = env_endpoint.unwrap_or_else(|| settings.endpoint.clone());
    let on = !disabled && (settings.enabled || from_environment);
    let signals = (if settings.traces { TRACES } else { 0 }) | (if settings.logs { LOGS } else { 0 }) | (if settings.metrics { METRICS } else { 0 });
    SOURCES.store(settings.sources.iter().fold(0, |bits, s| bits | s.bit()), Ordering::Relaxed);
    SIGNALS.store(signals, Ordering::Relaxed);
    DETAILS.store(settings.details, Ordering::Relaxed);
    *CONFIG.lock_safe() = Some(Config { settings, endpoint, from_environment, headers });
    let was = ENABLED.swap(on, Ordering::Relaxed);
    if was && !on {
        let mut queue = QUEUE.lock_safe();
        queue.spans.clear();
        queue.logs.clear();
    }
    if on {
        start_exporter();
    }
}

/// Reads `otel.json` and the environment, and starts exporting if either asks for it.
pub fn init(config_dir: &Path) {
    let path = config_dir.join("otel.json");
    let settings = crate::persist::load_json::<Settings>(&path).unwrap_or_default();
    let _ = SETTINGS_PATH.set(path);
    let _ = STARTED_NS.set(now_ns());
    apply(settings);
}

pub fn status() -> Status {
    let config = CONFIG.lock_safe();
    let (settings, endpoint, from_environment, has_headers) = match config.as_ref() {
        Some(c) => (c.settings.clone(), c.endpoint.clone(), c.from_environment, !c.headers.is_empty()),
        None => (Settings::default(), DEFAULT_ENDPOINT.to_string(), false, false),
    };
    let last = LAST_SUCCESS.load(Ordering::Relaxed);
    Status {
        can_open: settings.dashboard || !settings.viewer.is_empty(),
        settings,
        active: ENABLED.load(Ordering::Relaxed),
        endpoint,
        from_environment,
        has_headers,
        credential_store: secrets::SUPPORTED,
        spans: SPANS.load(Ordering::Relaxed),
        logs: LOG_COUNT.load(Ordering::Relaxed),
        metric_exports: METRIC_EXPORTS.load(Ordering::Relaxed),
        dropped: DROPPED.load(Ordering::Relaxed),
        failures: FAILURES.load(Ordering::Relaxed),
        last_error: LAST_ERROR.lock_safe().clone(),
        last_success: (last > 0).then_some(last),
        history: history(now_ns() / 1_000_000),
    }
}

fn current_settings() -> Settings {
    CONFIG.lock_safe().as_ref().map(|c| c.settings.clone()).unwrap_or_default()
}

#[crate::telemetry::command]
pub fn otel_status() -> Status {
    status()
}

#[crate::telemetry::command]
pub fn otel_save(settings: Settings) -> EngineResult<Status> {
    let mut settings = settings;
    settings.endpoint = normalize_endpoint(&settings.endpoint).map_err(EngineError::Io)?;
    settings.viewer = normalize_viewer(&settings.viewer).map_err(EngineError::Io)?;
    // Pointing export somewhere else means it no longer goes to Quayside's own dashboard.
    settings.dashboard &= settings.endpoint == crate::dashboard::OTLP_ENDPOINT;
    let mut seen = std::collections::HashSet::new();
    settings.sources.retain(|s| seen.insert(*s));
    save(settings)?;
    Ok(status())
}

fn save(settings: Settings) -> EngineResult<()> {
    if let Some(path) = SETTINGS_PATH.get() {
        crate::persist::write_json(path, &settings).map_err(|e| EngineError::Io(format!("Couldn't save the OpenTelemetry settings: {e}")))?;
    }
    apply(settings);
    Ok(())
}

/// Sends everything to the Aspire dashboard Quayside runs, signing requests with its API key.
pub(crate) fn use_dashboard(api_key: &str) -> EngineResult<()> {
    secrets::set(Secret::OtlpHeaders, &format!("x-otlp-api-key={api_key}"))
        .map_err(|e| EngineError::Io(format!("Couldn't reach the credential store: {e}")))?;
    save(Settings { enabled: true, endpoint: crate::dashboard::OTLP_ENDPOINT.into(), dashboard: true, ..current_settings() })
}

/// The dashboard stopped, so there's nowhere to send to until it starts again.
pub(crate) fn dashboard_stopped() -> EngineResult<()> {
    let settings = current_settings();
    if settings.dashboard && settings.enabled { save(Settings { enabled: false, ..settings }) } else { Ok(()) }
}

/// Opens a trace (or, without one, the home page) in the trace viewer: Quayside's own Aspire
/// dashboard, signed in, or the viewer link from the settings.
#[crate::telemetry::command]
pub async fn otel_open(trace_id: Option<String>, span_id: Option<String>) -> EngineResult<()> {
    let hex = |id: &Option<String>, len: usize| match id {
        Some(v) if v.len() == len && v.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Some(v.to_ascii_lowercase())),
        Some(_) => Err(EngineError::InvalidInput("That isn't a trace or span ID.".into())),
        None => Ok(None),
    };
    let (trace, span) = (hex(&trace_id, 32)?, hex(&span_id, 16)?);
    let settings = current_settings();
    let url = if settings.dashboard {
        let path = match (&trace, &span) {
            (Some(t), Some(s)) => format!("/traces/detail/{t}?spanId={s}"),
            (Some(t), None) => format!("/traces/detail/{t}"),
            _ => "/".into(),
        };
        crate::dashboard::sign_in_url(&path)?
    } else if let Some(t) = trace.filter(|_| !settings.viewer.is_empty()) {
        settings.viewer.replace("{traceId}", &t).replace("{spanId}", span.as_deref().unwrap_or_default())
    } else {
        return Err(EngineError::Io("Set a trace viewer in the OpenTelemetry settings first.".into()));
    };
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| EngineError::Io(e.to_string()))
}

/// Saves headers such as an API key to the credential store; an empty value removes them.
#[crate::telemetry::command]
pub fn otel_headers_save(headers: String) -> EngineResult<Status> {
    if headers.len() > 8192 {
        return Err(EngineError::Io("Those headers are too long.".into()));
    }
    let parsed = parse_headers(&headers).map_err(EngineError::Io)?;
    let saved = if parsed.is_empty() { secrets::delete(Secret::OtlpHeaders) } else { secrets::set(Secret::OtlpHeaders, headers.trim()) };
    saved.map_err(|e| EngineError::Io(format!("Couldn't reach the credential store: {e}")))?;
    apply(current_settings());
    Ok(status())
}

/// Sends to `endpoint` with `headers`, leaving the credential store alone.
#[cfg(test)]
pub(crate) fn send_to(endpoint: &str, headers: Vec<(String, String)>) {
    apply(Settings { enabled: true, endpoint: endpoint.into(), dashboard: true, ..Settings::default() });
    if let Some(c) = CONFIG.lock_safe().as_mut() {
        c.headers = headers;
    }
}

/// Sends one span now and reports what the collector said.
#[crate::telemetry::command]
pub async fn otel_test() -> EngineResult<String> {
    let (endpoint, headers) = {
        let config = CONFIG.lock_safe();
        let c = config.as_ref().ok_or_else(|| EngineError::Io("OpenTelemetry isn't set up yet.".into()))?;
        (c.endpoint.clone(), c.headers.clone())
    };
    let now = now_ns();
    let trace = crate::telemetry::Scope::begin().ids();
    let span = json!({
        "traceId": trace.trace_id, "spanId": trace.span_id, "name": "Quayside connection test", "kind": 1,
        "startTimeUnixNano": now.to_string(), "endTimeUnixNano": now.to_string(), "attributes": [], "status": {}
    });
    let client = client().map_err(EngineError::Io)?;
    post(&client, &endpoint, &headers, "traces", traces_body(vec![("quayside".into(), span)])).await.map_err(EngineError::Io)?;
    Ok(format!("The collector at {endpoint} accepted a test span named \"Quayside connection test\" from service quayside."))
}

/// A call the UI timed: an IPC request into the backend, or a failure in the UI itself.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiCall {
    pub at: u64,
    pub operation: String,
    #[serde(default)]
    pub detail: Option<String>,
    pub duration_ms: u64,
    pub outcome: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    /// The ids the window sent in the call's `traceparent`, so the backend's work nests under it.
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub span_id: Option<String>,
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The UI's calls, exported (not logged: the Diagnostics page already holds them).
#[crate::telemetry::command]
pub fn diagnostics_ui_calls(calls: Vec<UiCall>) {
    if !wants(Source::Ui) {
        return;
    }
    for c in calls.into_iter().take(1000) {
        let outcome = match c.outcome.as_str() {
            "ok" => Outcome::Ok,
            "cancelled" => Outcome::Cancelled,
            "rejected" => Outcome::Rejected,
            "timedOut" => Outcome::TimedOut,
            _ => Outcome::Error,
        };
        let operation = clip(&c.operation, 200);
        let call = Call {
            id: 0,
            at: c.at,
            kind: CallKind::Ipc,
            detail: clip(&c.detail.unwrap_or_else(|| operation.clone()), 600),
            operation,
            duration_ms: c.duration_ms.min(86_400_000),
            outcome,
            status: None,
            error: c.error.map(|e| clip(&crate::ai::redact::redact(&e).text, 2000)),
            output: c.output.and_then(|o| crate::telemetry::output_text(&o)),
            trace: Some(
                c.trace_id
                    .as_deref()
                    .zip(c.span_id.as_deref())
                    .and_then(|(t, s)| crate::telemetry::ids_from(t, s))
                    .unwrap_or_else(|| crate::telemetry::Scope::begin().ids()),
            ),
            background: false,
        };
        enqueue(&call, Source::Ui, false);
    }
}

// ───────────── Recording ─────────────

fn wants(source: Source) -> bool {
    ENABLED.load(Ordering::Relaxed) && SOURCES.load(Ordering::Relaxed) & source.bit() != 0
}

/// Queues a recorded call for export, if export is on and wants calls of its kind. Cheap when off.
pub fn export(call: &Call) {
    let source = Source::of(call.kind);
    if wants(source) {
        enqueue(call, source, false);
    }
}

/// The backend's side of one of the window's calls (`telemetry::Caller`): a server span, between the
/// window's `quayside-ui` span and what the command did. Not in the call log, which already shows
/// the window's side.
pub fn served(call: &Call) {
    if wants(Source::Ipc) {
        enqueue(call, Source::Ipc, true);
    }
}

/// Counts a call in the metrics only: for traffic too constant to be worth a span each, such as
/// Docker clients polling `/_ping` every second.
pub fn count(call: &Call) {
    let source = Source::of(call.kind);
    if wants(source) && SIGNALS.load(Ordering::Relaxed) & METRICS != 0 {
        aggregate(call, source);
    }
}

fn enqueue(call: &Call, source: Source, server: bool) {
    let signals = SIGNALS.load(Ordering::Relaxed);
    let details = DETAILS.load(Ordering::Relaxed);
    if signals & METRICS != 0 {
        aggregate(call, source);
    }
    let failed = matches!(call.outcome, Outcome::Error | Outcome::TimedOut);
    let resource = resource_of(call, source);
    let mut queue = QUEUE.lock_safe();
    if signals & TRACES != 0 {
        if queue.spans.len() < MAX_QUEUE {
            let mut value = span(call, source, details);
            if server {
                value["kind"] = json!(2);
                if let Some(list) = value["attributes"].as_array_mut() {
                    list.extend([attr("rpc.system", "tauri"), attr("rpc.method", call.operation.clone())]);
                }
            }
            // Under the CLI's own resource, `wslc container list` reads better as `container list`.
            if let Some(rest) = call.operation.strip_prefix(resource.as_str()).map(str::trim_start).filter(|r| resource != "quayside" && !r.is_empty()) {
                value["name"] = Value::String(rest.to_string());
            }
            queue.spans.push((resource.clone(), value));
        } else {
            dropped(1);
        }
    }
    if signals & LOGS != 0 && failed {
        if queue.logs.len() < MAX_QUEUE {
            queue.logs.push((resource, log(call, details)));
        } else {
            dropped(1);
        }
    }
    if queue.spans.len() >= BATCH
        && let Some(wake) = WAKE.get()
    {
        wake.notify_one();
    }
}

fn aggregate(call: &Call, source: Source) {
    let kind = if source == Source::Ui { "ui" } else { kind_name(call.kind) };
    let key = MetricKey { kind, operation: call.operation.clone(), outcome: call.outcome };
    let mut data = METRIC_DATA.lock_safe();
    let agg = data.get_or_insert_with(HashMap::new).entry(key).or_default();
    agg.count += 1;
    if call.kind != CallKind::Stream {
        let seconds = call.duration_ms as f64 / 1000.0;
        agg.min = if agg.timed == 0 { seconds } else { agg.min.min(seconds) };
        agg.max = agg.max.max(seconds);
        agg.timed += 1;
        agg.sum += seconds;
        agg.buckets[BOUNDS.iter().position(|b| seconds <= *b).unwrap_or(BOUNDS.len())] += 1;
        if let Some(ids) = &call.trace
            && agg.slowest.as_ref().is_none_or(|e| seconds >= e.seconds)
        {
            let time_ns = times(call).1;
            agg.slowest = Some(Exemplar { seconds, time_ns, trace_id: ids.trace_id.clone(), span_id: ids.span_id.clone() });
        }
    }
}

/// Which resource a call belongs to in a collector. The window's calls are `quayside-ui`; an engine
/// command or stream belongs to the CLI that ran it, so a trace reads `quayside-ui` -> `quayside`
/// -> `wslc`; everything else is Quayside's own.
fn resource_of(call: &Call, source: Source) -> String {
    if source == Source::Ui {
        return "quayside-ui".into();
    }
    if !matches!(call.kind, CallKind::Command | CallKind::Stream) {
        return "quayside".into();
    }
    let program = call.operation.split_whitespace().next().unwrap_or_default();
    if !program.is_empty() && program.len() <= 40 && program.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        program.to_string()
    } else {
        "quayside".into()
    }
}

// ───────────── OTLP JSON ─────────────

fn attr(key: &str, value: impl Into<AttrValue>) -> Value {
    match value.into() {
        AttrValue::Str(s) => json!({ "key": key, "value": { "stringValue": s } }),
        AttrValue::Int(i) => json!({ "key": key, "value": { "intValue": i.to_string() } }),
    }
}

enum AttrValue {
    Str(String),
    Int(i64),
}

impl From<&str> for AttrValue {
    fn from(s: &str) -> Self {
        AttrValue::Str(s.to_string())
    }
}

impl From<String> for AttrValue {
    fn from(s: String) -> Self {
        AttrValue::Str(s)
    }
}

impl From<i64> for AttrValue {
    fn from(i: i64) -> Self {
        AttrValue::Int(i)
    }
}

fn kind_name(kind: CallKind) -> &'static str {
    match kind {
        CallKind::Command => "command",
        CallKind::Stream => "stream",
        CallKind::Http => "http",
        CallKind::Ipc => "ipc",
        CallKind::Mcp => "mcp",
        CallKind::DockerApi => "dockerApi",
        CallKind::Extension => "extension",
    }
}

fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Ok => "ok",
        Outcome::Rejected => "rejected",
        Outcome::Error => "error",
        Outcome::Cancelled => "cancelled",
        Outcome::TimedOut => "timedOut",
    }
}

/// Semantic-convention attributes for a call: process, HTTP and error details where they apply.
fn attributes(call: &Call, source: Source, details: bool) -> Vec<Value> {
    let mut a = vec![
        attr("quayside.call.kind", if source == Source::Ui { "ui" } else { kind_name(call.kind) }),
        attr("quayside.call.outcome", outcome_name(call.outcome)),
        attr("quayside.call.duration_ms", call.duration_ms as i64),
    ];
    let status = call.status.as_deref().and_then(|s| s.parse::<i64>().ok());
    match call.kind {
        CallKind::Command | CallKind::Stream => {
            if let Some(program) = call.operation.split_whitespace().next() {
                a.push(attr("process.executable.name", program));
            }
            if details {
                a.push(attr("process.command_line", call.detail.clone()));
            }
            if let Some(code) = status {
                a.push(attr("process.exit.code", code));
            }
        }
        CallKind::Http | CallKind::DockerApi => {
            if let Some((method, rest)) = call.detail.split_once(' ') {
                a.push(attr("http.request.method", method));
                if call.kind == CallKind::Http {
                    if let Ok(url) = reqwest::Url::parse(rest) {
                        if let Some(host) = url.host_str() {
                            a.push(attr("server.address", host));
                        }
                        if details {
                            a.push(attr("url.full", rest));
                        }
                    }
                } else {
                    if let Some((_, route)) = call.operation.trim_start_matches("Docker API · ").split_once(' ') {
                        a.push(attr("http.route", route));
                    }
                    if details {
                        a.push(attr("url.path", rest));
                    }
                }
            }
            if let Some(code) = status {
                a.push(attr("http.response.status_code", code));
            }
        }
        CallKind::Ipc | CallKind::Mcp | CallKind::Extension => {
            if details && call.detail != call.operation {
                a.push(attr("quayside.call.detail", call.detail.clone()));
            }
            if let Some(status) = &call.status {
                a.push(attr("quayside.call.status", status.clone()));
            }
            // An agent's tool call names the tool and, through the MCP gateway, the server it went to.
            if call.kind == CallKind::Mcp
                && let Some(tool) = call.operation.strip_prefix("MCP · ").filter(|t| !t.contains(' '))
            {
                a.push(attr("mcp.method.name", "tools/call"));
                match tool.split_once('.') {
                    Some((server, name)) => {
                        a.push(attr("gen_ai.tool.name", name));
                        a.push(attr("quayside.mcp.server", server));
                    }
                    None => a.push(attr("gen_ai.tool.name", tool)),
                }
            }
        }
    }
    match call.outcome {
        Outcome::TimedOut => a.push(attr("error.type", "timeout")),
        Outcome::Error => a.push(attr("error.type", status.map_or_else(|| "error".to_string(), |s| s.to_string()))),
        _ => {}
    }
    a
}

fn times(call: &Call) -> (u64, u64) {
    let start = call.at.saturating_mul(1_000_000);
    (start, start.saturating_add(call.duration_ms.saturating_mul(1_000_000)))
}

fn span(call: &Call, source: Source, details: bool) -> Value {
    let ids = call.trace.clone().unwrap_or_else(|| crate::telemetry::Scope::begin().ids());
    let (start, end) = times(call);
    // SpanKind: 1 internal, 2 server (requests Quayside answers), 3 client (requests it makes).
    let kind = match call.kind {
        CallKind::Mcp | CallKind::DockerApi => 2,
        CallKind::Ipc if source != Source::Ui => 1,
        _ => 3,
    };
    let status = match call.outcome {
        Outcome::Error | Outcome::TimedOut => json!({ "code": 2, "message": call.error.clone().unwrap_or_default() }),
        _ => json!({}),
    };
    let mut events = Vec::new();
    if let Some(error) = call.error.as_ref().filter(|_| matches!(call.outcome, Outcome::Error | Outcome::TimedOut)) {
        let mut ev = vec![attr("exception.message", error.clone())];
        if details && let Some(output) = &call.output {
            ev.push(attr("exception.stacktrace", output.clone()));
        }
        events.push(json!({ "timeUnixNano": end.to_string(), "name": "exception", "attributes": ev }));
    }
    let mut value = json!({
        "traceId": ids.trace_id,
        "spanId": ids.span_id,
        "name": call.operation,
        "kind": kind,
        "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": end.to_string(),
        "attributes": attributes(call, source, details),
        "events": events,
        "status": status,
    });
    if let Some(parent) = ids.parent_id {
        value["parentSpanId"] = Value::String(parent);
    }
    value
}

/// A call as a collector receives it, for the live tests that check where a client's requests sit.
#[cfg(test)]
pub(crate) fn exported(call: &Call) -> Value {
    span(call, Source::of(call.kind), true)
}

fn log(call: &Call, details: bool) -> Value {
    let ids: Option<TraceIds> = call.trace.clone();
    let (_, end) = times(call);
    let (severity, text) = if call.outcome == Outcome::TimedOut { (13, "WARN") } else { (17, "ERROR") };
    let mut attributes = vec![attr("quayside.call.kind", kind_name(call.kind)), attr("quayside.call.operation", call.operation.clone())];
    if details {
        attributes.push(attr("quayside.call.detail", call.detail.clone()));
        if let Some(output) = &call.output {
            attributes.push(attr("exception.stacktrace", output.clone()));
        }
    }
    if let Some(status) = &call.status {
        attributes.push(attr("quayside.call.status", status.clone()));
    }
    let mut value = json!({
        "timeUnixNano": end.to_string(),
        "observedTimeUnixNano": now_ns().to_string(),
        "severityNumber": severity,
        "severityText": text,
        "body": { "stringValue": format!("{}: {}", call.operation, call.error.as_deref().unwrap_or("failed")) },
        "attributes": attributes,
    });
    if let Some(ids) = ids {
        value["traceId"] = Value::String(ids.trace_id);
        value["spanId"] = Value::String(ids.span_id);
    }
    value
}

/// The resource a batch of telemetry belongs to. Every resource shares `service.namespace`
/// `quayside`, so a collector groups Quayside with the engine CLIs and containers it reports on.
fn resource(name: &str, extra: Vec<Value>) -> Value {
    let mut attributes = vec![attr("service.name", name), attr("service.namespace", "quayside")];
    if name == "quayside" {
        attributes.extend([
            attr("service.version", env!("CARGO_PKG_VERSION")),
            attr("os.type", std::env::consts::OS),
            attr("host.arch", std::env::consts::ARCH),
            attr("telemetry.sdk.name", "quayside"),
            attr("telemetry.sdk.language", "rust"),
        ]);
    } else if extra.is_empty() {
        attributes.push(attr("process.executable.name", name));
    }
    attributes.extend(extra);
    json!({ "attributes": attributes })
}

fn scope() -> Value {
    json!({ "name": "quayside", "version": env!("CARGO_PKG_VERSION") })
}

/// Items grouped by resource, in the order each resource first appears.
fn grouped(items: Vec<Item>) -> Vec<(String, Vec<Value>)> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for (name, value) in items {
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.push(value),
            None => groups.push((name, vec![value])),
        }
    }
    groups
}

fn traces_body(items: Vec<Item>) -> Value {
    let resources: Vec<Value> = grouped(items)
        .into_iter()
        .map(|(name, spans)| json!({ "resource": resource(&name, vec![]), "scopeSpans": [{ "scope": scope(), "spans": spans }] }))
        .collect();
    json!({ "resourceSpans": resources })
}

fn logs_body(items: Vec<Item>) -> Value {
    let resources: Vec<Value> = grouped(items)
        .into_iter()
        .map(|(name, logs)| json!({ "resource": resource(&name, vec![]), "scopeLogs": [{ "scope": scope(), "logRecords": logs }] }))
        .collect();
    json!({ "resourceLogs": resources })
}

fn gauge(name: &str, description: &str, unit: &str, points: Vec<Value>) -> Value {
    json!({ "name": name, "description": description, "unit": unit, "gauge": { "dataPoints": points } })
}

fn point(attributes: Vec<Value>, now: u64, value: f64) -> Value {
    json!({ "attributes": attributes, "timeUnixNano": now.to_string(), "asDouble": value })
}

fn metrics_body(data: &HashMap<MetricKey, Aggregate>, containers: Option<&ContainerSample>, inventory: Option<&Inventory>, start: u64, now: u64) -> Value {
    let mut counts = Vec::new();
    let mut durations = Vec::new();
    for (key, agg) in data {
        let attributes = vec![
            attr("quayside.call.kind", key.kind),
            attr("quayside.call.operation", key.operation.clone()),
            attr("quayside.call.outcome", outcome_name(key.outcome)),
        ];
        counts
            .push(json!({ "attributes": attributes, "startTimeUnixNano": start.to_string(), "timeUnixNano": now.to_string(), "asInt": agg.count.to_string() }));
        if agg.timed > 0 {
            let exemplars: Vec<Value> = agg
                .slowest
                .iter()
                .map(|e| json!({ "timeUnixNano": e.time_ns.to_string(), "asDouble": e.seconds, "traceId": e.trace_id, "spanId": e.span_id }))
                .collect();
            durations.push(json!({
                "attributes": attributes,
                "startTimeUnixNano": start.to_string(),
                "timeUnixNano": now.to_string(),
                "count": agg.timed.to_string(),
                "sum": agg.sum,
                "min": agg.min,
                "max": agg.max,
                "bucketCounts": agg.buckets.iter().map(u64::to_string).collect::<Vec<_>>(),
                "explicitBounds": BOUNDS,
                "exemplars": exemplars,
            }));
        }
    }
    // Aggregation temporality 2 is cumulative: totals since Quayside started.
    let mut metrics = vec![
        json!({ "name": "quayside.calls", "description": "Calls Quayside made or answered, by operation and outcome.", "unit": "{call}",
          "sum": { "dataPoints": counts, "aggregationTemporality": 2, "isMonotonic": true } }),
        json!({ "name": "quayside.call.duration", "description": "How long calls took (streams aren't timed).", "unit": "s",
          "histogram": { "dataPoints": durations, "aggregationTemporality": 2 } }),
    ];
    metrics.extend(runtime_metrics(start, now, inventory));
    let mut resources = Vec::new();
    if let Some(sample) = containers {
        let engine = attr("quayside.engine", sample.engine.clone());
        let points = sample.states.iter().map(|(state, n)| point(vec![engine.clone(), attr("container.state", state.clone())], now, *n as f64)).collect();
        metrics.push(gauge("quayside.containers", "Containers on the active engine, by state.", "{container}", points));
        for (s, image) in &sample.stats {
            let mut extra = vec![attr("container.name", s.name.clone()), engine.clone()];
            if !s.id.is_empty() {
                extra.push(attr("container.id", s.id.chars().take(12).collect::<String>()));
            }
            if !image.is_empty() {
                extra.push(attr("container.image.name", image.clone()));
            }
            let io = |name: &str, description: &str, pairs: [(&str, u64); 2], key: &str| {
                let points: Vec<Value> = pairs
                    .iter()
                    .map(|(direction, bytes)| json!({ "attributes": [attr(key, *direction)], "startTimeUnixNano": start.to_string(), "timeUnixNano": now.to_string(), "asInt": bytes.to_string() }))
                    .collect();
                json!({ "name": name, "description": description, "unit": "By", "sum": { "dataPoints": points, "aggregationTemporality": 2, "isMonotonic": true } })
            };
            // An engine without a CPU reading gives no point, rather than a 0 the chart would show as idle.
            let cpu: Vec<Value> = s.cpu_percent.map(|c| point(vec![], now, c / 100.0)).into_iter().collect();
            let container_metrics = vec![
                gauge("container.cpu.utilization", "Share of one CPU the container used (1 is a whole CPU).", "1", cpu),
                gauge("container.memory.usage", "Memory the container is using.", "By", vec![point(vec![], now, s.memory_used_bytes as f64)]),
                gauge("container.memory.limit", "The most memory the container may use.", "By", vec![point(vec![], now, s.memory_limit_bytes as f64)]),
                gauge("container.pids", "Processes running in the container.", "{process}", vec![point(vec![], now, f64::from(s.pids))]),
                io(
                    "container.network.io",
                    "Bytes the container received and sent.",
                    [("receive", s.net_rx_bytes), ("transmit", s.net_tx_bytes)],
                    "network.io.direction",
                ),
                io(
                    "container.disk.io",
                    "Bytes the container read and wrote.",
                    [("read", s.block_read_bytes), ("write", s.block_write_bytes)],
                    "disk.io.direction",
                ),
            ];
            resources.push(json!({ "resource": resource(&s.name, extra), "scopeMetrics": [{ "scope": scope(), "metrics": container_metrics }] }));
        }
    }
    resources.insert(0, json!({ "resource": resource("quayside", vec![]), "scopeMetrics": [{ "scope": scope(), "metrics": metrics }] }));
    json!({ "resourceMetrics": resources })
}
// ───────────── Exporting ─────────────

fn client() -> Result<reqwest::Client, String> {
    crate::http::client(crate::http::Purpose::Export(TIMEOUT)).map_err(|e| e.to_string())
}

/// One OTLP/HTTP request. Deliberately not `send_timed`: exporting must not record more calls.
async fn post(client: &reqwest::Client, endpoint: &str, headers: &[(String, String)], signal: &str, body: Value) -> Result<(), String> {
    let mut request = client.post(format!("{endpoint}/v1/{signal}")).header("Content-Type", "application/json").body(body.to_string());
    for (key, value) in headers {
        request = request.header(key.as_str(), value.as_str());
    }
    match request.send().await {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) => {
            let status = r.status();
            let text = r.text().await.unwrap_or_default();
            Err(format!(
                "The collector answered {status} for {signal}{}",
                if text.trim().is_empty() { String::new() } else { format!(": {}", clip(text.trim(), 300)) }
            ))
        }
        Err(e) if e.is_timeout() => Err(format!("The collector at {endpoint} didn't answer within {} seconds.", TIMEOUT.as_secs())),
        Err(e) if e.is_connect() => Err(format!("Couldn't connect to {endpoint}. Is the collector running?")),
        Err(e) => Err(e.to_string()),
    }
}

fn outcome(result: Result<(), String>) -> bool {
    match result {
        Ok(()) => {
            LAST_SUCCESS.store(now_ns() / 1_000_000, Ordering::Relaxed);
            *LAST_ERROR.lock_safe() = None;
            true
        }
        Err(e) => {
            FAILURES.fetch_add(1, Ordering::Relaxed);
            note(|m| m.failures += 1);
            *LAST_ERROR.lock_safe() = Some(e);
            false
        }
    }
}

/// Puts a batch the collector didn't take back at the front of its queue. When the queue has no
/// room for all of it, the oldest records go.
fn put_back<T>(list: &mut Vec<T>, batch: Vec<T>) {
    let keep = batch.len().min(MAX_QUEUE.saturating_sub(list.len()));
    let skip = batch.len() - keep;
    dropped(skip as u64);
    list.splice(0..0, batch.into_iter().skip(skip));
}

/// Sends whatever is queued. Returns false when the collector didn't take a batch, which stays queued.
async fn flush(client: &reqwest::Client) -> bool {
    let Some((endpoint, headers)) = CONFIG.lock_safe().as_ref().map(|c| (c.endpoint.clone(), c.headers.clone())) else { return true };
    loop {
        let (spans, logs) = {
            let mut queue = QUEUE.lock_safe();
            let n = queue.spans.len().min(BATCH);
            let spans: Vec<Item> = queue.spans.drain(..n).collect();
            let n = queue.logs.len().min(BATCH);
            let logs: Vec<Item> = queue.logs.drain(..n).collect();
            (spans, logs)
        };
        if spans.is_empty() && logs.is_empty() {
            return true;
        }
        if !spans.is_empty() {
            let n = spans.len() as u64;
            if outcome(post(client, &endpoint, &headers, "traces", traces_body(spans.clone())).await) {
                SPANS.fetch_add(n, Ordering::Relaxed);
                note(|m| m.sent += n);
            } else {
                let mut queue = QUEUE.lock_safe();
                put_back(&mut queue.spans, spans);
                put_back(&mut queue.logs, logs);
                return false;
            }
        }
        if !logs.is_empty() {
            let n = logs.len() as u64;
            if outcome(post(client, &endpoint, &headers, "logs", logs_body(logs.clone())).await) {
                LOG_COUNT.fetch_add(n, Ordering::Relaxed);
            } else {
                put_back(&mut QUEUE.lock_safe().logs, logs);
                return false;
            }
        }
    }
}

fn counter(name: &str, description: &str, unit: &str, start: u64, now: u64, value: u64) -> Value {
    let points = json!([{ "attributes": [], "startTimeUnixNano": start.to_string(), "timeUnixNano": now.to_string(), "asInt": value.to_string() }]);
    json!({ "name": name, "description": description, "unit": unit, "sum": { "dataPoints": points, "aggregationTemporality": 2, "isMonotonic": true } })
}

/// Quayside itself, the active engine, what's connected, and the exporter: the context a chart of
/// calls needs. What Quayside hasn't heard from the engine lately is left out rather than shown as
/// current (`Picture::inventory`).
fn runtime_metrics(start: u64, now: u64, inventory: Option<&Inventory>) -> Vec<Value> {
    let mut metrics =
        vec![gauge("process.uptime", "How long Quayside has been running.", "s", vec![point(vec![], now, now.saturating_sub(start) as f64 / 1e9)])];
    if let Some(bytes) = process_memory() {
        metrics.push(gauge("process.memory.usage", "Memory Quayside itself is using.", "By", vec![point(vec![], now, bytes as f64)]));
    }
    if let Some(inv) = inventory {
        let engine = vec![attr("quayside.engine", inv.engine.clone())];
        metrics.push(gauge(
            "quayside.engine.up",
            "Whether the active engine answered: 1 when it did, 0 when it didn't.",
            "1",
            vec![point(engine.clone(), now, if inv.up { 1.0 } else { 0.0 })],
        ));
        if let Some((images, bytes)) = inv.images {
            metrics.push(gauge("quayside.images", "Images on the active engine.", "{image}", vec![point(engine.clone(), now, images as f64)]));
            metrics.push(gauge("quayside.images.size", "The total size of the active engine's images.", "By", vec![point(engine.clone(), now, bytes as f64)]));
        }
        if let Some(volumes) = inv.volumes {
            metrics.push(gauge("quayside.volumes", "Volumes on the active engine.", "{volume}", vec![point(engine, now, volumes as f64)]));
        }
    }
    if let Some(a) = *ACTIVITY.lock_safe() {
        metrics.push(gauge(
            "quayside.docker_api.connections",
            "Docker clients connected to Quayside's Docker API endpoint.",
            "{connection}",
            vec![point(vec![], now, a.docker_api_connections as f64)],
        ));
        metrics.push(counter(
            "quayside.docker_api.requests",
            "Requests Docker clients made to Quayside's Docker API endpoint.",
            "{request}",
            start,
            now,
            a.docker_api_requests,
        ));
        metrics.push(gauge("quayside.mcp.agents", "Agents connected to Quayside's MCP server.", "{agent}", vec![point(vec![], now, a.mcp_agents as f64)]));
    }
    let queued = {
        let queue = QUEUE.lock_safe();
        (queue.spans.len() + queue.logs.len()) as f64
    };
    metrics.push(gauge("quayside.exporter.queued", "Spans and logs waiting to be sent.", "{record}", vec![point(vec![], now, queued)]));
    metrics.push(counter(
        "quayside.exporter.dropped",
        "Spans and logs Quayside dropped because the collector couldn't take them in time.",
        "{record}",
        start,
        now,
        DROPPED.load(Ordering::Relaxed),
    ));
    metrics
}

/// A structured log record from `telemetry::event`, under the `quayside` resource.
pub fn event(level: crate::telemetry::Level, name: &str, message: &str, attributes: &[(String, String)], trace: Option<TraceIds>) {
    if !ENABLED.load(Ordering::Relaxed) || SIGNALS.load(Ordering::Relaxed) & LOGS == 0 {
        return;
    }
    let (number, text) = match level {
        crate::telemetry::Level::Info => (9, "INFO"),
        crate::telemetry::Level::Warn => (13, "WARN"),
        crate::telemetry::Level::Error => (17, "ERROR"),
    };
    let mut attrs = vec![attr("event.name", name)];
    attrs.extend(attributes.iter().map(|(k, v)| attr(k, v.clone())));
    let now = now_ns();
    let mut value = json!({
        "timeUnixNano": now.to_string(),
        "observedTimeUnixNano": now.to_string(),
        "severityNumber": number,
        "severityText": text,
        "body": { "stringValue": message },
        "attributes": attrs,
    });
    if let Some(ids) = trace {
        value["traceId"] = Value::String(ids.trace_id);
        value["spanId"] = Value::String(ids.span_id);
    }
    let mut queue = QUEUE.lock_safe();
    if queue.logs.len() < MAX_QUEUE {
        queue.logs.push(("quayside".into(), value));
    } else {
        dropped(1);
    }
}

async fn flush_metrics(client: &reqwest::Client) {
    let Some((endpoint, headers)) = CONFIG.lock_safe().as_ref().map(|c| (c.endpoint.clone(), c.headers.clone())) else { return };
    let (containers, inventory) = {
        let picture = PICTURE.lock_safe();
        let now = now_ms();
        (picture.sample(now), picture.inventory(now))
    };
    let body = {
        let data = METRIC_DATA.lock_safe();
        let empty = HashMap::new();
        let d = data.as_ref().unwrap_or(&empty);
        metrics_body(d, containers.as_ref(), inventory.as_ref(), *STARTED_NS.get().unwrap_or(&0), now_ns())
    };
    if outcome(post(client, &endpoint, &headers, "metrics", body).await) {
        METRIC_EXPORTS.fetch_add(1, Ordering::Relaxed);
        // Each export's exemplar is the slowest call since the one before.
        for agg in METRIC_DATA.lock_safe().iter_mut().flat_map(|d| d.values_mut()) {
            agg.slowest = None;
        }
    }
}

/// One background thread with its own small runtime, so exporting never competes with the app's work.
fn start_exporter() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = WAKE.set(tokio::sync::Notify::new());
    let spawned = std::thread::Builder::new().name("quayside-otel".into()).spawn(|| {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        runtime.block_on(async {
            let mut since_metrics = std::time::Instant::now();
            let mut since_sample: Option<std::time::Instant> = None;
            let mut wait = FLUSH_EVERY;
            loop {
                // While the collector is down, wait longer each time; a full batch doesn't cut it short.
                match WAKE.get() {
                    Some(wake) if wait == FLUSH_EVERY => drop(tokio::time::timeout(wait, wake.notified()).await),
                    _ => tokio::time::sleep(wait).await,
                }
                if !ENABLED.load(Ordering::Relaxed) {
                    wait = FLUSH_EVERY;
                    continue;
                }
                // Taken each time, so a change to the network settings reaches the exporter.
                let Ok(client) = client() else {
                    wait = MAX_BACKOFF;
                    continue;
                };
                wait = if flush(&client).await { FLUSH_EVERY } else { (wait * 2).min(MAX_BACKOFF) };
                if wait != FLUSH_EVERY || SIGNALS.load(Ordering::Relaxed) & METRICS == 0 {
                    continue;
                }
                // What the window hasn't read lately, the exporter reads itself (`next_read`). Its
                // engine commands run quietly, so the call log marks them as background calls.
                if since_sample.is_none_or(|t| t.elapsed() >= SAMPLE_EVERY)
                    && let Some(sampler) = SAMPLER.get()
                {
                    since_sample = Some(std::time::Instant::now());
                    sampler().await;
                }
                if since_metrics.elapsed() >= METRICS_EVERY {
                    since_metrics = std::time::Instant::now();
                    flush_metrics(&client).await;
                }
            }
        });
    });
    if let Err(e) = spawned {
        *LAST_ERROR.lock_safe() = Some(format!("Couldn't start the exporter: {e}"));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn call(kind: CallKind, operation: &str, detail: &str, outcome: Outcome, status: Option<&str>) -> Call {
        Call {
            id: 1,
            at: 1_700_000_000_000,
            kind,
            operation: operation.into(),
            detail: detail.into(),
            duration_ms: 250,
            outcome,
            status: status.map(String::from),
            error: (outcome == Outcome::Error).then(|| "boom".to_string()),
            output: (outcome == Outcome::Error).then(|| "the full stderr".to_string()),
            trace: Some(TraceIds {
                trace_id: "0af7651916cd43dd8448eb211c80319c".into(),
                span_id: "b7ad6b7169203331".into(),
                parent_id: Some("00f067aa0ba902b7".into()),
            }),
            background: false,
        }
    }

    fn attrs(span: &Value) -> HashMap<String, Value> {
        span["attributes"].as_array().unwrap().iter().map(|a| (a["key"].as_str().unwrap().to_string(), a["value"].clone())).collect()
    }

    #[test]
    fn endpoints_keep_only_the_base_address() {
        assert_eq!(normalize_endpoint("http://localhost:4318/").unwrap(), "http://localhost:4318");
        assert_eq!(normalize_endpoint(" http://localhost:18890/v1/traces ").unwrap(), "http://localhost:18890");
        assert_eq!(normalize_endpoint("https://otel.example.com/prefix").unwrap(), "https://otel.example.com/prefix");
        assert!(normalize_endpoint("localhost:4318").is_err());
        assert!(normalize_endpoint("ftp://example.com").is_err());
        assert!(normalize_endpoint("https://user:pw@example.com").is_err());
    }

    #[test]
    fn headers_parse_like_the_environment_variable() {
        assert_eq!(
            parse_headers("x-otlp-api-key=abc, Authorization=Bearer%20t0k").unwrap(),
            vec![("x-otlp-api-key".into(), "abc".into()), ("Authorization".into(), "Bearer t0k".into())]
        );
        assert!(parse_headers("").unwrap().is_empty());
        assert!(parse_headers("no-equals-sign").is_err());
        assert!(parse_headers("bad header=x").is_err());
        assert!(parse_headers("x=a%0Ab").is_err());
    }

    /// A Docker client's request that came with the client's `traceparent` exports in the client's
    /// trace, under the client's span, so a collector shows a test's container work inside the test.
    #[tokio::test]
    async fn a_docker_clients_request_exports_under_the_clients_span() {
        let scope = crate::telemetry::Scope::continuing(Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"));
        let mut c = call(CallKind::DockerApi, "Docker API · POST /containers/create", "POST /containers/create", Outcome::Ok, Some("201"));
        c.trace = Some(scope.ids());
        let request = span(&c, Source::DockerApi, true);
        assert_eq!((request["traceId"].as_str(), request["parentSpanId"].as_str()), (Some("4bf92f3577b34da6a3ce929d0e0e4736"), Some("00f067aa0ba902b7")));
        assert_eq!(request["kind"], 2, "a request Quayside answers");
        let mut engine = call(CallKind::Command, "wslc create", "wslc create nginx", Outcome::Ok, Some("0"));
        engine.trace = None;
        let caused = scope.run(async { span(&engine, Source::Command, true) }).await;
        assert_eq!((caused["traceId"].as_str(), caused["parentSpanId"].as_str()), (Some("4bf92f3577b34da6a3ce929d0e0e4736"), request["spanId"].as_str()));
    }

    #[test]
    fn a_failed_command_is_a_client_span_with_its_exit_code_and_output() {
        let c = call(CallKind::Command, "docker pull", "docker pull shop/api", Outcome::Error, Some("1"));
        let span = span(&c, Source::Command, true);
        assert_eq!(span["kind"], 3);
        assert_eq!(span["parentSpanId"], "00f067aa0ba902b7");
        assert_eq!(span["startTimeUnixNano"], "1700000000000000000");
        assert_eq!(span["endTimeUnixNano"], "1700000000250000000");
        assert_eq!(span["status"]["code"], 2);
        let a = attrs(&span);
        assert_eq!(a["process.executable.name"]["stringValue"], "docker");
        assert_eq!(a["process.command_line"]["stringValue"], "docker pull shop/api");
        assert_eq!(a["process.exit.code"]["intValue"], "1");
        assert_eq!(span["events"][0]["name"], "exception");

        let quiet = super::span(&c, Source::Command, false);
        let a = attrs(&quiet);
        assert!(!a.contains_key("process.command_line"));
        assert!(quiet["events"][0]["attributes"].as_array().unwrap().iter().all(|e| e["key"] != "exception.stacktrace"));
    }

    #[test]
    fn requests_carry_http_attributes() {
        let http = span(&call(CallKind::Http, "GET ghcr.io", "GET https://ghcr.io/v2/", Outcome::Rejected, Some("401")), Source::Http, true);
        let a = attrs(&http);
        assert_eq!(a["http.request.method"]["stringValue"], "GET");
        assert_eq!(a["server.address"]["stringValue"], "ghcr.io");
        assert_eq!(a["http.response.status_code"]["intValue"], "401");
        assert_eq!(http["status"], json!({}), "a 4xx answer isn't an error on its own");

        let api = span(
            &call(CallKind::DockerApi, "Docker API · POST /containers/{id}/start", "POST /containers/abc/start", Outcome::Ok, Some("204")),
            Source::DockerApi,
            true,
        );
        assert_eq!(api["kind"], 2);
        assert_eq!(attrs(&api)["http.route"]["stringValue"], "/containers/{id}/start");
    }

    #[test]
    fn an_agents_tool_call_names_its_tool_and_any_gateway_server() {
        let gateway =
            span(&call(CallKind::Mcp, "MCP · github.create_issue", "VS Code · github.create_issue {}", Outcome::Ok, Some("Allowed by you")), Source::Mcp, true);
        let a = attrs(&gateway);
        assert_eq!(a["mcp.method.name"]["stringValue"], "tools/call");
        assert_eq!(a["gen_ai.tool.name"]["stringValue"], "create_issue");
        assert_eq!(a["quayside.mcp.server"]["stringValue"], "github");
        let own = attrs(&span(&call(CallKind::Mcp, "MCP · list_containers", "VS Code · list_containers {}", Outcome::Ok, None), Source::Mcp, true));
        assert_eq!(own["gen_ai.tool.name"]["stringValue"], "list_containers");
        assert!(!own.contains_key("quayside.mcp.server"));
        let prompt = attrs(&span(&call(CallKind::Mcp, "MCP · prompt explain", "x", Outcome::Ok, None), Source::Mcp, true));
        assert!(!prompt.contains_key("gen_ai.tool.name"), "a prompt isn't a tool call");
    }

    #[test]
    fn only_failures_become_log_records() {
        let c = call(CallKind::Command, "wslc run", "wslc run x", Outcome::Error, Some("1"));
        let record = log(&c, true);
        assert_eq!(record["severityText"], "ERROR");
        assert_eq!(record["traceId"], "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(record["body"]["stringValue"], "wslc run: boom");
    }

    #[test]
    fn metrics_are_cumulative_counts_and_duration_histograms() {
        let mut data = HashMap::new();
        let key = MetricKey { kind: "command", operation: "docker ps".into(), outcome: Outcome::Ok };
        let agg: &mut Aggregate = data.entry(key).or_default();
        agg.count = 2;
        agg.timed = 2;
        agg.sum = 0.3;
        agg.min = 0.1;
        agg.max = 0.2;
        agg.buckets[4] = 1;
        agg.buckets[5] = 1;
        data.insert(MetricKey { kind: "stream", operation: "docker logs".into(), outcome: Outcome::Ok }, Aggregate { count: 1, ..Default::default() });
        let body = metrics_body(&data, None, None, 1, 2);
        let metrics = &body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
        assert_eq!(metrics[0]["sum"]["dataPoints"].as_array().unwrap().len(), 2);
        let histogram = metrics[1]["histogram"]["dataPoints"].as_array().unwrap();
        assert_eq!(histogram.len(), 1, "streams aren't timed");
        assert_eq!(histogram[0]["count"], "2");
        assert_eq!(histogram[0]["bucketCounts"].as_array().unwrap().len(), BOUNDS.len() + 1);
    }

    #[test]
    fn recorded_calls_reach_the_collector_as_otlp_json() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<(String, String, Value)>();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                let _ = reader.read_line(&mut request_line);
                let (mut length, mut key) = (0, String::new());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                    if let Some(v) = line.strip_prefix("x-otlp-api-key:") {
                        key = v.trim().to_string();
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
                let path = request_line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let _ = tx.send((path, key, serde_json::from_slice(&body).unwrap_or(Value::Null)));
            }
        });

        apply(Settings { enabled: true, endpoint: format!("http://127.0.0.1:{port}"), ..Settings::default() });
        if let Some(c) = CONFIG.lock_safe().as_mut() {
            c.headers = vec![("x-otlp-api-key".into(), "k3y".into())];
        }
        let scope = crate::telemetry::Scope::begin();
        // A call made in the background, such as for metrics export, stays in the call log.
        let background = call(CallKind::Command, "otel-e2e background", "docker stats --no-stream", Outcome::Error, Some("1"));
        block_on(crate::telemetry::quietly(async { crate::telemetry::record(background) }));
        let mut child = call(CallKind::Command, "otel-e2e child", "docker ps", Outcome::Error, Some("1"));
        child.trace = None;
        block_on(scope.run(async { crate::telemetry::record(child) }));
        scope.record(call(CallKind::DockerApi, "otel-e2e parent", "GET /containers/json", Outcome::Ok, Some("200")));

        let (mut spans, mut logs) = (Vec::new(), Vec::new());
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while (spans.len() < 2 || logs.is_empty()) && std::time::Instant::now() < deadline {
            let Ok((path, key, body)) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
            assert_eq!(key, "k3y", "headers go with every request");
            // Each record paired with the service.name of the resource it came under.
            let found = |resources: &Value, scopes: &str, records: &str| {
                let mut out = Vec::new();
                for r in resources.as_array().into_iter().flatten() {
                    let service = r["resource"]["attributes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|a| a["key"] == "service.name")
                        .map(|a| a["value"]["stringValue"].clone())
                        .unwrap_or_default();
                    for v in r[scopes][0][records].as_array().into_iter().flatten().filter(|v| v.to_string().contains("otel-e2e")) {
                        out.push((service.clone(), v.clone()));
                    }
                }
                out
            };
            match path.as_str() {
                "/v1/traces" => spans.extend(found(&body["resourceSpans"], "scopeSpans", "spans")),
                "/v1/logs" => logs.extend(found(&body["resourceLogs"], "scopeLogs", "logRecords")),
                _ => {}
            }
        }
        apply(Settings::default());
        let named = |n: &str| spans.iter().find(|(_, s)| s["name"] == n).cloned().unwrap_or_else(|| panic!("{n} wasn't exported: {spans:?}"));
        let ((parent_service, parent), (child_service, child)) = (named("otel-e2e parent"), named("child"));
        assert_eq!(child["traceId"], parent["traceId"]);
        assert_eq!(child["parentSpanId"], parent["spanId"]);
        assert_eq!(parent_service, "quayside");
        assert_eq!(child_service, "otel-e2e", "an engine command belongs to the CLI that ran it");
        assert_eq!(logs.len(), 1, "only the failure is a log record");
        assert_eq!(logs[0].0, "otel-e2e");
        assert!(!spans.iter().any(|(_, s)| s["name"] == "background"), "a background call isn't exported: {spans:?}");
    }

    fn container(name: &str, state: crate::engine::model::ContainerState) -> crate::engine::model::Container {
        crate::engine::model::Container {
            id: format!("{name}0123456789abcdef"),
            name: name.into(),
            image: format!("shop/{name}:1.4"),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    fn engine_event(object_type: &str, action: &str) -> crate::engine::model::EngineEvent {
        crate::engine::model::EngineEvent {
            engine: EngineKind::Docker,
            generation: 1,
            object_type: object_type.into(),
            action: action.into(),
            id: "api0123456789abcdef".into(),
            name: Some("api".into()),
            time: None,
            details: Default::default(),
        }
    }

    const MINUTE: u64 = 60_000;
    /// How often the exporter looks, in milliseconds, as `start_exporter` calls the sampler.
    const TICK: u64 = SAMPLE_EVERY.as_millis() as u64;

    /// The exporter's loop for `minutes`, from `start`: each tick it reads what `next_read` asks for
    /// and takes in the answer, with `window` reading what the window would first. Returns each read
    /// the exporter made itself, with when.
    fn run(picture: &mut Picture, start: u64, minutes: u64, mut window: impl FnMut(&mut Picture, u64)) -> Vec<(u64, Read)> {
        let running = [container("api", crate::engine::model::ContainerState::Running), container("db", crate::engine::model::ContainerState::Exited)];
        let stats = [crate::engine::model::ContainerStats { id: "api0123456789ab".into(), name: "api".into(), cpu_percent: Some(3.0), ..Default::default() }];
        let mut reads = Vec::new();
        let mut now = start;
        while now < start + minutes * MINUTE {
            window(picture, now);
            if now.is_multiple_of(TICK)
                && let Some(read) = picture.next_read(now)
            {
                picture.own = Some(now);
                reads.push((now, read));
                match read {
                    Read::Containers => {
                        picture.saw_containers(now, Some(&running));
                    }
                    Read::Stats => picture.saw_stats(now, &stats),
                    Read::Images => picture.saw_images(now, Some(&[])),
                    Read::Volumes => picture.saw_volumes(now, Some(3)),
                }
            }
            now += 1_000;
        }
        reads
    }

    fn docker() -> Picture {
        let mut picture = Picture::default();
        picture.of(EngineKind::Docker);
        picture
    }

    /// A picture of `engine` with everything read at `at`: one container running, with its stats.
    fn known(engine: EngineKind, at: u64) -> Picture {
        let mut picture = Picture::default();
        picture.of(engine);
        picture.saw_containers(at, Some(&[container("api", crate::engine::model::ContainerState::Running)]));
        picture.saw_stats(at, &[crate::engine::model::ContainerStats { name: "api".into(), ..Default::default() }]);
        picture.saw_images(at, Some(&[]));
        picture.saw_volumes(at, Some(1));
        picture
    }

    /// The hidden budget in docs/performance.md is 2 engine calls a minute. With the window in the
    /// tray nothing else reads the engine, and the exporter still keeps every metric current.
    #[test]
    fn with_the_window_hidden_metrics_export_reads_the_engine_at_most_twice_a_minute() {
        let mut picture = docker();
        let reads = run(&mut picture, 0, 60, |_, _| {});
        for from in (0..60 * MINUTE).step_by(TICK as usize) {
            let inside = reads.iter().filter(|(at, _)| (from..from + MINUTE).contains(at)).count();
            assert!(inside <= 2, "{inside} reads in the minute from {from} ms: {reads:?}");
        }
        let stats: Vec<u64> = reads.iter().filter(|(_, r)| *r == Read::Stats).map(|(at, _)| *at).collect();
        assert!(stats.windows(2).all(|w| w[1] - w[0] <= MINUTE + 2 * TICK), "stats read about once a minute: {stats:?}");
        for list in [Read::Containers, Read::Images, Read::Volumes] {
            let at: Vec<u64> = reads.iter().filter(|(_, r)| *r == list).map(|(at, _)| *at).collect();
            assert!(at.len() >= 11 && at.windows(2).all(|w| w[1] - w[0] <= REFRESH_EVERY_MS + 2 * TICK), "{list:?} every 5 minutes: {at:?}");
        }
        let now = 60 * MINUTE;
        let sample = picture.sample(now).expect("containers are exported");
        assert_eq!(sample.states, [("running".to_string(), 1), ("exited".to_string(), 1)]);
        assert_eq!(sample.stats.len(), 1, "with their stats");
        assert_eq!(sample.stats[0].1, "shop/api:1.4", "named by their image");
        assert_eq!(picture.inventory(now), Some(Inventory { engine: "Docker Engine".into(), up: true, images: Some((0, 0)), volumes: Some(3) }));
    }

    /// The Containers page lists every 15 seconds and samples stats every 3; the exporter takes
    /// those and reads only images and volumes, which the window doesn't keep fresh, every 5 minutes.
    #[test]
    fn with_the_window_open_metrics_export_reads_only_what_the_window_doesnt() {
        let mut picture = docker();
        let running = [container("api", crate::engine::model::ContainerState::Running)];
        let stats = [crate::engine::model::ContainerStats { name: "api".into(), ..Default::default() }];
        let reads = run(&mut picture, 0, 30, |p, now| {
            if now % 15_000 == 0 {
                p.saw_containers(now, Some(&running));
            }
            if now % 3_000 == 0 {
                p.saw_stats(now, &stats);
            }
        });
        assert!(reads.iter().all(|(_, r)| matches!(r, Read::Images | Read::Volumes)), "{reads:?}");
        assert!(reads.len() <= 14, "images and volumes every 5 minutes: {reads:?}");
    }

    /// An engine event says what's out of date. The window's own refresh usually reads it again
    /// first; when it doesn't, the exporter does, once the window has had 10 seconds.
    #[test]
    fn a_change_waits_for_the_window_then_the_exporter_reads_it_itself() {
        let at = 10 * MINUTE;
        let mut picture = known(EngineKind::Docker, at);
        let running = [container("api", crate::engine::model::ContainerState::Running)];
        assert_eq!(picture.next_read(at), None, "everything is fresh");
        picture.event(at, &engine_event("container", "die"));
        assert_eq!(picture.next_read(at + 5_000), None, "the window gets its chance");
        picture.saw_containers(at + 3_000, Some(&running));
        assert_eq!(picture.next_read(at + 15_000), None, "and took it");
        picture.event(at + 20_000, &engine_event("container", "start"));
        picture.event(at + 25_000, &engine_event("container", "die"));
        assert_eq!(picture.next_read(at + 29_000), None);
        assert_eq!(picture.next_read(at + 30_000), Some(Read::Containers), "10 seconds after the first change, though changes keep coming");
        picture.saw_containers(at + 30_000, Some(&running));
        picture.event(at + 30_000, &engine_event("image", "pull"));
        picture.event(at + 30_000, &engine_event("volume", "create"));
        assert_eq!(picture.next_read(at + 40_000), Some(Read::Images));
        picture.saw_images(at + 40_000, Some(&[]));
        assert_eq!(picture.next_read(at + 40_000), Some(Read::Volumes));
    }

    /// Health checks run `exec` every few seconds, and a running container mounts its volumes:
    /// none of it changes what's exported, so none of it costs a read. Nor does another engine's event.
    #[test]
    fn exec_health_and_mount_events_change_nothing_exported() {
        let at = 10 * MINUTE;
        let mut picture = known(EngineKind::Docker, at);
        for (kind, action) in [
            ("container", "exec_create: sh -c curl -f http://localhost/health"),
            ("container", "exec_start: sh -c curl -f http://localhost/health"),
            ("container", "exec_die"),
            ("container", "health_status: healthy"),
            ("container", "attach"),
            ("volume", "mount"),
            ("volume", "unmount"),
            ("network", "connect"),
            ("image", "push"),
        ] {
            picture.event(at, &engine_event(kind, action));
        }
        assert_eq!(picture.next_read(at + 30_000), None);
        let mut podman = known(EngineKind::Podman, at);
        podman.event(at, &engine_event("container", "die"));
        assert_eq!(podman.next_read(at + 30_000), None, "a Docker event changes nothing on Podman");
    }

    /// An engine that stops answering shows as down and is asked once a minute, for its containers
    /// only, until it answers. Each change is said once.
    #[test]
    fn an_engine_that_stops_answering_is_asked_once_a_minute_until_it_answers() {
        let at = 10 * MINUTE;
        let mut picture = known(EngineKind::Docker, at);
        let running = [container("api", crate::engine::model::ContainerState::Running)];
        assert_eq!(picture.saw_containers(at + 1_000, None), Some(false), "stopped answering");
        assert_eq!(picture.saw_containers(at + 2_000, None), None, "said once");
        assert_eq!(picture.inventory(at + 2_000), Some(Inventory { engine: "Docker Engine".into(), up: false, images: None, volumes: None }));
        assert!(picture.sample(at + 2_000).is_none(), "its containers aren't shown as current");
        assert_eq!(picture.next_read(at + 30_000), None, "not every 30 seconds");
        assert_eq!(picture.next_read(at + 62_000), Some(Read::Containers), "a minute later, and only its containers");
        assert_eq!(picture.saw_containers(at + 62_000, Some(&running)), Some(true), "answering again");
        assert_eq!(picture.saw_containers(at + 63_000, Some(&running)), None);
    }

    /// What Quayside hasn't heard lately isn't exported as if it were current: stats after two of
    /// their reads, the rest after two refreshes. Another engine starts over.
    #[test]
    fn what_isnt_known_lately_isnt_exported() {
        let at = 10 * MINUTE;
        let mut picture = known(EngineKind::Docker, at);
        assert_eq!(picture.sample(at + 2 * STATS_EVERY_MS - 1).unwrap().stats.len(), 1);
        assert!(picture.sample(at + 2 * STATS_EVERY_MS).unwrap().stats.is_empty(), "stats too old");
        assert!(picture.sample(at + 2 * REFRESH_EVERY_MS).is_none());
        assert!(picture.inventory(at + 2 * REFRESH_EVERY_MS).is_none());
        picture.of(EngineKind::Podman);
        assert!(picture.sample(at).is_none() && picture.inventory(at).is_none(), "Podman's picture starts empty");
        assert_eq!(picture.next_read(at), Some(Read::Containers));
    }

    crate::live::on_every_engine!(metrics_export_reads_the_engine_in_the_background);

    /// What metrics export reads itself on a real engine (`cargo test --lib -- --ignored
    /// metrics_export_reads ::docker --test-threads=1`): the container list first, the next read
    /// only after its turn, and every call it made in the call log, marked as background.
    async fn metrics_export_reads_the_engine_in_the_background(b: crate::engine::Backend) {
        use crate::engine::{ObjectType, RunSpec};
        let name = crate::live::name();
        let _ = b.remove(ObjectType::Container, &name, true).await;
        crate::live::ensure_image(&b, crate::live::ALPINE).await;
        let spec = RunSpec { name: Some(name.clone()), image: crate::live::ALPINE.into(), command: Some("sleep 300".into()), ..Default::default() };
        b.run_container(&spec).await.unwrap();
        // Metrics on, sent nowhere: the exporter keeps its picture only while metrics go out.
        apply(Settings { enabled: true, endpoint: "http://127.0.0.1:9".into(), ..Settings::default() });
        *PICTURE.lock_safe() = Picture::default();
        let from = crate::telemetry::since(0).last().map_or(0, |c| c.id);
        // The reads run in a trace of their own, which tells their calls from the ones the start
        // above still makes in a task of its own (WSL Containers writes the new container's hosts file).
        let scope = crate::telemetry::Scope::begin();
        let trace = scope.ids().trace_id;

        assert_eq!(scope.run(read_for_export(&b)).await, Some(Read::Containers), "with nothing known, the container list first");
        let sample = PICTURE.lock_safe().sample(now_ms()).expect("the engine answered");
        assert!(sample.states.iter().any(|(state, n)| state == "running" && *n >= 1), "{:?}", sample.states);
        assert_eq!(scope.run(read_for_export(&b)).await, None, "the next read waits its turn");
        PICTURE.lock_safe().own = None;
        assert_eq!(scope.run(read_for_export(&b)).await, Some(Read::Stats), "then stats, since a container runs");
        let sample = PICTURE.lock_safe().sample(now_ms()).expect("still answering");
        let (stats, image) = sample.stats.iter().find(|(s, _)| s.name == name).unwrap_or_else(|| panic!("{name} has stats: {:?}", sample.stats));
        assert!(stats.memory_used_bytes > 0 && image.contains("alpine"), "{stats:?} {image}");

        let made: Vec<Call> = crate::telemetry::since(from).into_iter().filter(|c| c.trace.as_ref().is_some_and(|t| t.trace_id == trace)).collect();
        assert!(made.len() >= 2 && made.iter().all(|c| c.background), "a call or more for each read, every one marked: {made:?}");
        apply(Settings::default());
        b.remove(ObjectType::Container, &name, true).await.unwrap();
    }

    /// Runs a future to completion on a throwaway runtime.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(fut)
    }

    /// Against a real collector: `QUAYSIDE_OTLP_ENDPOINT=http://localhost:18890 cargo test --lib -- --ignored otel::tests::live`.
    #[test]
    #[ignore = "needs a running OpenTelemetry collector"]
    fn live_collector_accepts_every_signal() {
        let Some(endpoint) = env("QUAYSIDE_OTLP_ENDPOINT") else { return };
        let endpoint = normalize_endpoint(&endpoint).unwrap();
        let mut parent = call(CallKind::DockerApi, "Docker API · POST /containers/{id}/start", "POST /containers/abc/start", Outcome::Ok, Some("204"));
        parent.at = now_ns() / 1_000_000;
        let mut child = call(CallKind::Command, "docker start", "docker start abc", Outcome::Error, Some("1"));
        child.at = parent.at + 5;
        child.trace = Some(TraceIds {
            trace_id: parent.trace.clone().unwrap().trace_id,
            span_id: "1111111111111111".into(),
            parent_id: Some(parent.trace.clone().unwrap().span_id),
        });
        let mut data = HashMap::new();
        let slowest = Some(Exemplar {
            seconds: 0.25,
            time_ns: child.at * 1_000_000 + 250_000_000,
            trace_id: parent.trace.clone().unwrap().trace_id,
            span_id: "1111111111111111".into(),
        });
        data.insert(
            MetricKey { kind: "command", operation: "docker start".into(), outcome: Outcome::Ok },
            Aggregate { count: 1, timed: 1, sum: 0.25, min: 0.25, max: 0.25, buckets: [0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], slowest },
        );
        let stats = crate::engine::model::ContainerStats {
            id: "4ca06238c23f".into(),
            name: "shop-api-1".into(),
            cpu_percent: Some(12.5),
            memory_used_bytes: 96 << 20,
            memory_limit_bytes: 512 << 20,
            net_rx_bytes: 1 << 20,
            net_tx_bytes: 2 << 20,
            block_read_bytes: 4 << 20,
            block_write_bytes: 1 << 20,
            pids: 9,
        };
        let sample = ContainerSample { engine: "Docker Engine".into(), states: vec![("running".into(), 1)], stats: vec![(stats, "shop/api:1.4".into())] };
        let client = client().unwrap();
        block_on(async {
            post(
                &client,
                &endpoint,
                &[],
                "traces",
                traces_body(vec![("quayside".into(), span(&parent, Source::DockerApi, true)), ("docker".into(), span(&child, Source::Command, true))]),
            )
            .await
            .unwrap();
            post(&client, &endpoint, &[], "logs", logs_body(vec![("docker".into(), log(&child, true))])).await.unwrap();
            post(&client, &endpoint, &[], "metrics", metrics_body(&data, Some(&sample), None, now_ns() - 1_000_000_000, now_ns())).await.unwrap();
        });
    }

    #[test]
    fn a_batch_the_collector_missed_goes_back_first_and_only_overflow_is_dropped() {
        let mut queue: Vec<Value> = (0..MAX_QUEUE - 2).map(|i| json!(format!("new{i}"))).collect();
        let before = DROPPED.load(Ordering::Relaxed);
        put_back(&mut queue, vec![json!("old0"), json!("old1"), json!("old2")]);
        assert_eq!(queue.len(), MAX_QUEUE);
        assert_eq!((&queue[0], &queue[1], &queue[2]), (&json!("old1"), &json!("old2"), &json!("new0")));
        assert!(DROPPED.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn settings_from_older_or_partial_files_fill_in_defaults() {
        let partial: Settings = serde_json::from_str(r#"{"enabled":true,"endpoint":"http://collector:4318"}"#).unwrap();
        assert!(partial.enabled && partial.traces && partial.details);
        assert_eq!(partial.sources.len(), Source::ALL.len());
    }

    #[test]
    fn shipped_settings_still_read() {
        let s: Settings = crate::persist::fixtures::load("v0.7.0/otel.json");
        assert!(s.enabled);
        assert_eq!(s.endpoint, "http://localhost:18890");
        assert!(!s.metrics);
        assert_eq!(s.sources, vec![Source::Command, Source::Http, Source::DockerApi]);
    }
}
