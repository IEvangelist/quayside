//! Insights: patterns Quayside notices in what it already has, and what to do about them.
//!
//! Detection is deterministic and local; nothing here talks to an AI provider. The UI sends the
//! lists it already keeps (containers, images, disk usage, apps and their cached checks, and the
//! stats it sampled while the window was showing), and this module adds three things only the
//! backend has, each at almost no cost:
//!
//! - container exits and out-of-memory kills, recorded from the engine's event stream as they pass;
//! - `inspect` of the few containers already in trouble, cached until their state changes;
//! - the saved scan reports, read from disk and cached by file time.
//!
//! The detectors themselves are pure functions in [`detect`], so tests pin each one.

pub mod detect;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{
    engine::{
        Backend, ObjectType,
        error::EngineResult,
        model::{EngineEvent, EngineKind},
    },
    locks::LockExt,
    security::{ScanReport, Severity as VulnSeverity},
    state::AppState,
};

// ───────────── What an insight is ─────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Problem,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum InsightKind {
    RestartLoop,
    Crashed,
    OomKilled,
    Unhealthy,
    MemoryNearLimit,
    MemoryGrowing,
    CpuPegged,
    DanglingImages,
    BuildCache,
    StoppedContainers,
    UnusedVolumes,
    UnusedImages,
    FixableVulnerabilities,
    AppChecks,
    UnpinnedImage,
    PortConflict,
    /// Kubernetes: an image the cluster can't pull.
    ImagePull,
    /// Kubernetes: a pod no node can take.
    Unschedulable,
    /// The drive holding an engine's data, or Quayside's, is almost full.
    LowDisk,
    /// An engine's data disk is close to its size limit.
    DataDiskFull,
    /// Pulls fail at the proxy, on a certificate the engine doesn't trust, or going around the
    /// proxy Quayside uses (`engine::proxy`).
    PullNetwork,
    /// A log alert rule fired (`logalerts`, behind the `log-alerts` flag).
    LogAlert,
    /// Newer images are published for tags here.
    ImageUpdates,
    /// An update fixes critical vulnerabilities the image here has.
    UpdateFixesCritical,
    /// The image here is signed and its update isn't.
    UnsignedUpdate,
    /// A WSL disk of one of Quayside's engines takes several times what it holds (`wsldoctor`).
    WslDiskBloat,
    /// The WSL VM the engine runs in holds far more memory than its containers use.
    WslMemoryHeld,
    /// Another account or a sandboxed program holds a pipe Docker clients use (`dockerapi::holder`).
    DockerPipeTaken,
    /// An engine with no container running kept a CPU busy, as energy estimates saw it (`energy`,
    /// behind the `energy` flag).
    EngineIdleCpu,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SubjectKind {
    Container,
    App,
    Image,
    Volume,
    /// The engine as a whole: its disk, build cache, stopped containers.
    Engine,
    /// A Podman pod, by name.
    Pod,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub kind: SubjectKind,
    /// The container ID, app name or image reference; empty for the engine.
    pub id: String,
    pub name: String,
}

/// A one-click step the app already offers, so insights help even with AI off.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Action {
    Prune { target: PruneTargetName },
    Restart { id: String, name: String },
    Open { href: String, label: String },
}

/// The prune targets an insight can offer, named as the UI's `PruneTarget`.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PruneTargetName {
    Containers,
    DanglingImages,
    BuildCache,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Insight {
    /// Stable across refreshes (kind and subject), for keys, dismissals and deep links.
    pub id: String,
    pub kind: InsightKind,
    pub severity: Severity,
    pub subject: Subject,
    pub title: String,
    /// What Quayside saw, in plain words, with the numbers.
    pub detail: String,
    pub recommendation: String,
    /// The individual facts behind it, one per line; these go to Fix with AI too.
    pub evidence: Vec<String>,
    pub action: Option<Action>,
}

// ───────────── What the UI sends ─────────────

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedPort {
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub health: Option<String>,
    pub status: String,
    pub created_at: Option<i64>,
    pub ports: Vec<ObservedPort>,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedImage {
    pub id: String,
    pub repository: Option<String>,
    pub tag: Option<String>,
    pub size_bytes: Option<u64>,
    pub containers: Option<u32>,
}

/// A `system df` row, as the Storage page has it.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedUsage {
    pub kind: String,
    pub count: u64,
    pub active: u64,
    pub size_bytes: Option<u64>,
    pub reclaimable_bytes: Option<u64>,
}

#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Sample {
    /// Milliseconds since the epoch.
    pub t: u64,
    /// Percent of one CPU (200 is two full CPUs).
    pub cpu: f64,
    pub memory: u64,
}

/// Stats sampled while the window showed: the last couple of minutes, and a sparser trend.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedStats {
    pub id: String,
    pub memory_limit: u64,
    /// Every sample, oldest first (about every 3 seconds).
    pub recent: Vec<Sample>,
    /// One sample every 30 seconds or more, oldest first.
    pub trend: Vec<Sample>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedFinding {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub containers: Vec<String>,
    pub title: String,
    pub detail: String,
    pub fix: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedEndpoint {
    pub workload: String,
    pub host_ip: Option<String>,
    pub host_port: u16,
    pub protocol: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedApp {
    pub name: String,
    pub file: Option<String>,
    pub phase: String,
    pub endpoints: Vec<ObservedEndpoint>,
    /// The latest preflight findings Quayside already has, if any.
    pub checks: Vec<ObservedFinding>,
    /// The latest network findings Quayside already has, if any.
    pub network: Vec<ObservedFinding>,
    /// A Kubernetes app's containers and Warning events, as the Apps page has them.
    pub kube: Option<ObservedKube>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedKube {
    /// `k8s/<namespace>/<name>`.
    pub id: String,
    pub context: String,
    pub containers: Vec<ObservedKubeContainer>,
    pub events: Vec<ObservedKubeEvent>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedKubeContainer {
    pub workload: String,
    pub name: String,
    /// Why it's waiting or how it ended: CrashLoopBackOff, ImagePullBackOff, OOMKilled, Unschedulable…
    pub reason: Option<String>,
    pub restarts: Option<u32>,
    pub exit_code: Option<i64>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ObservedKubeEvent {
    pub object_kind: String,
    pub object_name: String,
    pub reason: String,
    pub message: String,
    pub count: u32,
}

/// Everything the UI already has. Missing lists mean "not known", never "empty".
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Observed {
    pub containers: Vec<ObservedContainer>,
    pub images: Option<Vec<ObservedImage>>,
    pub disk: Option<Vec<ObservedUsage>>,
    pub stats: Vec<ObservedStats>,
    /// CPUs the engine can use, when the Resources page has said.
    pub cpus: Option<f64>,
    pub apps: Option<Vec<ObservedApp>>,
}

// ───────────── What the backend adds ─────────────

/// The parts of a container's `inspect` the detectors read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inspected {
    pub exit_code: Option<i64>,
    pub oom_killed: bool,
    pub restart_count: Option<i64>,
    pub restart_policy: Option<String>,
    pub started_ms: Option<u64>,
    pub finished_ms: Option<u64>,
    pub failing_streak: Option<i64>,
    pub last_check: Option<String>,
    pub healthcheck: Option<String>,
    pub memory_limit: Option<u64>,
    /// In CPUs.
    pub cpu_limit: Option<f64>,
    pub error: Option<String>,
}

/// A container exit (or out-of-memory kill) the event stream reported.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitEvent {
    pub id: String,
    pub name: Option<String>,
    pub at_ms: u64,
    pub oom: bool,
}

/// A scan report reduced to what an insight needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReportFacts {
    pub image: String,
    pub image_id: Option<String>,
    pub scanned_ms: u64,
    pub fixable_critical: usize,
    pub fixable_high: usize,
    /// The most severe fixable findings: "CVE-… in openssl 3.0.1, fixed in 3.0.8 (critical)".
    pub top: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Gathered {
    /// By container ID, only for containers worth a look.
    pub inspected: HashMap<String, Inspected>,
    pub exits: Vec<ExitEvent>,
    pub reports: Vec<ReportFacts>,
    /// The drives holding the engine's data and Quayside's, with what's on each.
    pub drives: Vec<DriveUse>,
    /// The engine's data disk, when its data is on one of its own (`engine::datadisk`).
    pub data_disk: Option<DataDiskUse>,
    /// Pulls that failed lately on a network problem, newest last.
    pub pulls: Vec<PullFailure>,
    /// Quayside's proxy and certificates, and what Settings > Network last said of the engine;
    /// read only when a pull failed.
    pub network: NetworkFacts,
    /// Alert rules that fired in the last hour.
    pub log_alerts: Vec<crate::logalerts::Firing>,
    /// Updates the last check found, with what previews and signature checks learned about them.
    pub updates: Vec<UpdateFacts>,
    /// What the Storage page last measured of WSL's disks and the engine's VM, never measured here.
    pub wsl: Option<WslFacts>,
    /// Docker API pipes someone else holds (Windows).
    pub pipes: Vec<crate::dockerapi::holder::TakenPipe>,
    /// Engines that kept a CPU busy with no container running, as energy estimates last sampled them.
    pub energy: Vec<EnergyFacts>,
}

/// An engine that kept a CPU busy with no container running (`energy`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnergyFacts {
    pub engine: EngineKind,
    /// Whose processes: "WSL Containers' VM", "WSL's VM".
    pub label: String,
    /// They also run work that isn't the engine's, as WSL's VM runs your other distros.
    pub shared: bool,
    /// macOS counted the energy, so `watts` is measured.
    pub measured: bool,
    /// CPUs' worth of work and watts, averaged over the quiet stretch.
    pub cpu: f64,
    pub watts: f64,
    pub minutes: u64,
    pub samples: usize,
    pub on_battery: bool,
    /// What the computer drew from its battery at the last sample.
    pub draw_w: Option<f64>,
    /// The processor's power at full load the estimate used.
    pub rated_w: f64,
    pub laptop: bool,
    /// The engine runs in a VM that can be stopped while it's idle; native Linux engines don't.
    pub rests: bool,
    /// Resource saver, for the engine in use while it's in Labs: whether it's on. None for another
    /// engine, which Resource saver doesn't rest.
    pub resource_saver: Option<bool>,
}

/// WSL's disks and memory as the Storage page last read them (`wsldoctor`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WslFacts {
    /// Quayside's engines' disks whose use inside is known.
    pub disks: Vec<WslDisk>,
    /// The VM the engine runs in.
    pub vm: Option<WslVm>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WslDisk {
    /// The Storage page's name for it, `docker:data`.
    pub id: String,
    /// "Docker Engine's data disk".
    pub name: String,
    pub path: String,
    pub on_disk_bytes: u64,
    pub used_bytes: u64,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WslVm {
    pub id: String,
    pub label: String,
    pub held_bytes: u64,
    /// Its file cache, which Reclaim Now gives back.
    pub cache_bytes: Option<u64>,
}

/// A pull that failed, from Pull, an app's pull or Run.
#[derive(Debug, Clone, PartialEq)]
pub struct PullFailure {
    pub reference: String,
    pub message: String,
    pub at_ms: u64,
}

/// What a failed pull's insight says about the network.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetworkFacts {
    /// The proxy Quayside's own connections take to Docker Hub, `proxy.contoso.com:8080`.
    pub proxy: Option<String>,
    /// Certificates added in Settings > Network, the organization's included.
    pub certificates: usize,
    /// The engine's row in Settings > Network, when it was read lately.
    pub engine: Option<crate::engine::proxy::engines::EngineNetwork>,
}

/// An update a check found, from `image-updates.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateFacts {
    pub reference: String,
    pub image_id: String,
    pub published: Option<String>,
    pub fixes_critical: Option<u32>,
    pub new_critical: Option<u32>,
    pub signed: Option<bool>,
    pub current_signed: Option<bool>,
}

/// The updates the engine's last check found, with what Quayside learned about each since.
fn updates(data_dir: &Path, engine: EngineKind) -> Vec<UpdateFacts> {
    let store = crate::layers::updates::read(data_dir);
    let Some(checks) = store.checks.get(&crate::layers::updates::engine_key(engine)) else { return Vec::new() };
    checks
        .iter()
        .filter(|c| c.status == crate::layers::updates::Status::UpdateAvailable)
        .map(|c| {
            let facts = c.latest.as_ref().and_then(|l| store.facts.get(l)).filter(|f| Some(&f.current) == c.current.as_ref());
            UpdateFacts {
                reference: c.reference.clone(),
                image_id: c.image_id.clone(),
                published: c.published.clone(),
                fixes_critical: facts.and_then(|f| f.fixes_critical),
                new_critical: facts.and_then(|f| f.new_critical),
                signed: facts.and_then(|f| f.signed),
                current_signed: facts.and_then(|f| f.current_signed),
            }
        })
        .collect()
}

/// How full an engine's data disk is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataDiskUse {
    pub label: String,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub limit_bytes: u64,
}

/// A drive and whose data is on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DriveUse {
    pub root: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    /// The engine whose data is here, if it is.
    pub engine: Option<EngineKind>,
    /// "WSL Containers' data in D:\WSLC", "Quayside's data in C:\Users\…".
    pub holds: Vec<String>,
}

// ───────────── Exits from the event stream ─────────────

/// How long recorded exits are kept.
const EXIT_MEMORY_MS: u64 = 30 * 60_000;
const MAX_EXITS: usize = 500;
/// A stop, kill or restart this close to an exit means someone asked for it.
const ASKED_MS: u64 = 15_000;

#[derive(Default)]
struct Recorder {
    exits: Vec<ExitEvent>,
    /// When stops, kills and restarts were asked for, by container ID.
    asked: Vec<(String, u64)>,
}

static RECORDED: LazyLock<Mutex<HashMap<EngineKind, Recorder>>> = LazyLock::new(Default::default);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Called for every engine event; keeps container exits and OOM kills, and stops someone asked for.
pub fn record(event: &EngineEvent) {
    record_at(event, now_ms());
}

fn record_at(event: &EngineEvent, at_ms: u64) {
    if event.object_type != "container" {
        return;
    }
    let verb = event.action.split([':', ' ']).next().unwrap_or_default().to_ascii_lowercase();
    let mut all = RECORDED.lock_safe();
    let r = all.entry(event.engine).or_default();
    let cutoff = at_ms.saturating_sub(EXIT_MEMORY_MS);
    r.exits.retain(|e| e.at_ms >= cutoff);
    r.asked.retain(|(_, t)| *t >= cutoff);
    match verb.as_str() {
        "die" | "died" | "oom" => {
            r.exits.push(ExitEvent { id: event.id.clone(), name: event.name.clone(), at_ms, oom: verb == "oom" });
            let over = r.exits.len().saturating_sub(MAX_EXITS);
            r.exits.drain(..over);
        }
        "stop" | "kill" | "restart" => {
            r.asked.push((event.id.clone(), at_ms));
            let over = r.asked.len().saturating_sub(MAX_EXITS);
            r.asked.drain(..over);
        }
        _ => {}
    }
}

/// Exits nobody asked for: a stop, kill or restart near an exit means it was on purpose.
fn recorded(engine: EngineKind) -> Vec<ExitEvent> {
    let all = RECORDED.lock_safe();
    let Some(r) = all.get(&engine) else { return Vec::new() };
    r.exits
        .iter()
        .filter(|e| e.oom || !r.asked.iter().any(|(id, t)| detect::same_id(id, &e.id) && t.abs_diff(e.at_ms) <= ASKED_MS))
        .cloned()
        .collect()
}

// ───────────── Pulls that failed ─────────────

/// How long a failed pull is kept, and how many.
const PULL_MEMORY_MS: u64 = 30 * 60_000;
const MAX_PULLS: usize = 20;

static PULLS: LazyLock<Mutex<HashMap<EngineKind, Vec<PullFailure>>>> = LazyLock::new(Default::default);

/// Called after every pull Quayside runs. A failure on a network problem is kept for the pull
/// insight; a pull that works clears the engine's, since the problem is gone.
pub fn record_pull<T>(engine: EngineKind, reference: &str, result: &crate::engine::error::EngineResult<T>) {
    record_pull_at(engine, reference, result.as_ref().err(), now_ms());
}

fn record_pull_at(engine: EngineKind, reference: &str, error: Option<&crate::engine::error::EngineError>, at_ms: u64) {
    let mut all = PULLS.lock_safe();
    let kept = all.entry(engine).or_default();
    let Some(error) = error else {
        kept.clear();
        return;
    };
    let message = match error.detail() {
        Some(detail) if detail.len() > error.to_string().len() => detail.to_string(),
        _ => error.to_string(),
    };
    if detect::pull_trouble(&message).is_none() {
        return;
    }
    kept.retain(|p| p.at_ms + PULL_MEMORY_MS >= at_ms);
    kept.push(PullFailure { reference: reference.to_string(), message: detect::clip(message.trim(), 600), at_ms });
    let over = kept.len().saturating_sub(MAX_PULLS);
    kept.drain(..over);
}

fn pull_failures(engine: EngineKind, now: u64) -> Vec<PullFailure> {
    PULLS.lock_safe().get(&engine).map(|p| p.iter().filter(|f| f.at_ms + PULL_MEMORY_MS >= now).cloned().collect()).unwrap_or_default()
}

/// What Quayside uses and what Settings > Network last read from the engine, without asking it.
async fn network_facts(engine: EngineKind) -> NetworkFacts {
    let found = tokio::task::spawn_blocking(|| {
        let config = crate::http::config();
        (crate::engine::proxy::Proxies::from_config(&config).host(), config.roots.len())
    })
    .await;
    let (proxy, certificates) = found.unwrap_or_default();
    NetworkFacts { proxy, certificates, engine: crate::engine::proxy::engines::last_read(engine) }
}

// ───────────── Inspect, cached ─────────────

/// At most this many containers are inspected per refresh; the rest wait for the next.
const MAX_INSPECTS: usize = 8;

type InspectCache = HashMap<(EngineKind, String), (String, Inspected)>;
static INSPECTED: LazyLock<Mutex<InspectCache>> = LazyLock::new(Default::default);

fn text_at(v: &serde_json::Value, path: &str) -> Option<String> {
    v.pointer(path).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn time_at(v: &serde_json::Value, path: &str) -> Option<u64> {
    text_at(v, path).and_then(|t| crate::engine::parse::parse_time(&t)).filter(|t| *t > 0).map(|t| t as u64 * 1000)
}

/// Reads Docker-, Podman- or WSL Containers-shaped `inspect`; what an engine leaves out stays unknown.
pub fn inspected(v: &serde_json::Value) -> Inspected {
    let v = if let serde_json::Value::Array(a) = v { a.first().unwrap_or(v) } else { v };
    let health = v.pointer("/State/Health").or_else(|| v.pointer("/State/Healthcheck"));
    let test: Vec<String> = match v.pointer("/Config/Healthcheck/Test") {
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let healthcheck = match test.first().map(String::as_str) {
        None | Some("NONE") => None,
        Some("CMD-SHELL" | "CMD") => Some(test[1..].join(" ")),
        Some(_) => Some(test.join(" ")),
    };
    let last_check = health.and_then(|h| h.get("Log")).and_then(|l| l.as_array()).and_then(|l| l.last()).map(|e| {
        let code = e.get("ExitCode").and_then(|c| c.as_i64()).map_or("?".to_string(), |c| c.to_string());
        let output = e.get("Output").and_then(|s| s.as_str()).unwrap_or("").trim().replace('\n', " ");
        detect::clip(&format!("exit {code}: {output}"), 200)
    });
    let nano = v.pointer("/HostConfig/NanoCpus").and_then(|c| c.as_i64()).filter(|n| *n > 0).map(|n| n as f64 / 1e9);
    let quota = v.pointer("/HostConfig/CpuQuota").and_then(|c| c.as_i64()).filter(|n| *n > 0);
    let period = v.pointer("/HostConfig/CpuPeriod").and_then(|c| c.as_i64()).filter(|n| *n > 0);
    Inspected {
        exit_code: v.pointer("/State/ExitCode").and_then(|c| c.as_i64()),
        oom_killed: v.pointer("/State/OOMKilled").and_then(|c| c.as_bool()).unwrap_or(false),
        restart_count: v.get("RestartCount").and_then(|c| c.as_i64()),
        restart_policy: text_at(v, "/HostConfig/RestartPolicy/Name"),
        started_ms: time_at(v, "/State/StartedAt"),
        finished_ms: time_at(v, "/State/FinishedAt"),
        failing_streak: health.and_then(|h| h.get("FailingStreak")).and_then(|s| s.as_i64()),
        last_check,
        healthcheck,
        memory_limit: v.pointer("/HostConfig/Memory").and_then(|c| c.as_u64()).filter(|m| *m > 0),
        cpu_limit: nano.or_else(|| Some(quota? as f64 / period? as f64)),
        error: text_at(v, "/State/Error"),
    }
}

async fn inspect_candidates(backend: Option<&Backend>, engine: EngineKind, observed: &Observed, exits: &[ExitEvent]) -> HashMap<String, Inspected> {
    let mut found = HashMap::new();
    let wanted: Vec<(&ObservedContainer, String)> = observed
        .containers
        .iter()
        .filter(|c| detect::worth_inspecting(c, exits, observed))
        .map(|c| {
            let exits = exits.iter().filter(|e| detect::same_id(&e.id, &c.id)).count();
            (c, format!("{}|{}|{exits}", c.state, c.health.as_deref().unwrap_or_default()))
        })
        .collect();
    let mut stale = Vec::new();
    {
        let mut cache = INSPECTED.lock_safe();
        cache.retain(|(kind, id), _| *kind != engine || observed.containers.iter().any(|c| &c.id == id));
        for (c, signature) in wanted {
            match cache.get(&(engine, c.id.clone())) {
                Some((s, i)) if *s == signature => {
                    found.insert(c.id.clone(), i.clone());
                }
                _ => stale.push((c.id.clone(), signature)),
            }
        }
    }
    let Some(backend) = backend else { return found };
    let mut set = tokio::task::JoinSet::new();
    for (id, signature) in stale.into_iter().take(MAX_INSPECTS) {
        let backend = backend.clone();
        set.spawn(async move {
            let result = backend.inspect(ObjectType::Container, &id).await;
            (id, signature, result)
        });
    }
    while let Some(joined) = set.join_next().await {
        if let Ok((id, signature, Ok(raw))) = joined {
            let facts = inspected(&raw);
            INSPECTED.lock_safe().insert((engine, id.clone()), (signature, facts.clone()));
            found.insert(id, facts);
        }
    }
    found
}

// ───────────── Scan reports, cached ─────────────

type ReportCache = HashMap<PathBuf, (SystemTime, Option<(EngineKind, ReportFacts)>)>;
static REPORTS: LazyLock<Mutex<ReportCache>> = LazyLock::new(Default::default);

/// Keeps what an insight says about a report: fixable critical and high findings.
pub fn report_facts(r: &ScanReport) -> ReportFacts {
    let fixable: Vec<&crate::security::Vulnerability> =
        r.vulnerabilities.iter().filter(|v| matches!(v.severity, VulnSeverity::Critical | VulnSeverity::High) && v.fixed.is_some()).collect();
    let word = |s: VulnSeverity| if s == VulnSeverity::Critical { "critical" } else { "high" };
    ReportFacts {
        image: r.image.clone(),
        image_id: r.image_id.clone(),
        scanned_ms: r.scanned_ms,
        fixable_critical: fixable.iter().filter(|v| v.severity == VulnSeverity::Critical).count(),
        fixable_high: fixable.iter().filter(|v| v.severity == VulnSeverity::High).count(),
        top: fixable
            .iter()
            .take(5)
            .map(|v| format!("{} in {} {}, fixed in {} ({})", v.id, v.package, v.installed, v.fixed.as_deref().unwrap_or_default(), word(v.severity)))
            .collect(),
    }
}

fn reports(data_dir: &std::path::Path, engine: EngineKind) -> Vec<ReportFacts> {
    let Ok(entries) = std::fs::read_dir(crate::security::reports_dir(data_dir)) else { return Vec::new() };
    let files: Vec<(PathBuf, SystemTime)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (p, t)))
        .collect();
    let mut cache = REPORTS.lock_safe();
    cache.retain(|p, _| files.iter().any(|(f, _)| f == p));
    let mut out = Vec::new();
    for (path, modified) in files {
        let entry = match cache.get(&path) {
            Some((t, facts)) if *t == modified => facts.clone(),
            _ => {
                let facts = crate::persist::load_json::<ScanReport>(&path).map(|r| (r.engine, report_facts(&r)));
                cache.insert(path, (modified, facts.clone()));
                facts
            }
        };
        if let Some((kind, facts)) = entry
            && kind == engine
        {
            out.push(facts);
        }
    }
    out
}

// ───────────── Drives ─────────────

/// How long an engine's data folder is remembered; it only changes when someone moves it.
const LOCATION_TTL: std::time::Duration = std::time::Duration::from_secs(600);

type Remembered = (std::time::Instant, Option<PathBuf>);

static LOCATIONS: LazyLock<Mutex<HashMap<EngineKind, Remembered>>> = LazyLock::new(Default::default);

async fn engine_folder(backend: Option<&Backend>, engine: EngineKind) -> Option<PathBuf> {
    if let Some((at, path)) = LOCATIONS.lock_safe().get(&engine)
        && at.elapsed() < LOCATION_TTL
    {
        return path.clone();
    }
    let path = backend?.data_location().await.path;
    LOCATIONS.lock_safe().insert(engine, (std::time::Instant::now(), path.clone()));
    path
}

/// The drives under the engine's data and Quayside's, each read now (free space is cheap to ask).
async fn drives(backend: Option<&Backend>, engine: EngineKind, data_dir: &Path) -> Vec<DriveUse> {
    let quayside = crate::places::folder().unwrap_or_else(|| data_dir.to_path_buf());
    let mut found = Vec::<(PathBuf, Option<EngineKind>, String)>::new();
    if let Some(path) = engine_folder(backend, engine).await {
        found.push((path.clone(), Some(engine), format!("{}'s data in {}", engine.display_name(), path.display())));
    }
    found.push((quayside.clone(), None, format!("Quayside's data in {}", quayside.display())));
    let mut out: Vec<DriveUse> = Vec::new();
    for (path, kind, holds) in found {
        let Some(d) = crate::storage::drive_space(&path) else { continue };
        match out.iter_mut().find(|u| u.root == d.root) {
            Some(u) => {
                u.engine = u.engine.or(kind);
                u.holds.push(holds);
            }
            None => out.push(DriveUse { root: d.root, free_bytes: d.free_bytes, total_bytes: d.total_bytes, engine: kind, holds: vec![holds] }),
        }
    }
    out
}

// ───────────── The command, and the MCP server's way in ─────────────

/// How long a data disk's use is remembered: reading it runs a command in the engine's distro.
const DATA_DISK_TTL: std::time::Duration = std::time::Duration::from_secs(120);

type RememberedDisk = (std::time::Instant, Option<DataDiskUse>);

static DATA_DISK: LazyLock<Mutex<Option<RememberedDisk>>> = LazyLock::new(Default::default);

/// Docker Engine's data disk while its distro runs. Other engines don't have one.
async fn data_disk(backend: Option<&Backend>, engine: EngineKind) -> Option<DataDiskUse> {
    if engine != EngineKind::Docker || !cfg!(windows) {
        return None;
    }
    if let Some((at, used)) = DATA_DISK.lock_safe().as_ref()
        && at.elapsed() < DATA_DISK_TTL
    {
        return used.clone();
    }
    let distro = backend?.distro().await?;
    let base = crate::engine::location::wsl_distros().await.ok()?.remove(&distro)?;
    let disk = crate::engine::datadisk::status(&crate::engine::datadisk::Target { owner: crate::engine::datadisk::Owner::Docker, distro, base }).await;
    let used = match (disk.separate, disk.used_bytes, disk.free_bytes, disk.limit_bytes) {
        (true, Some(used_bytes), Some(free_bytes), Some(limit_bytes)) => Some(DataDiskUse { label: disk.label, used_bytes, free_bytes, limit_bytes }),
        _ => None,
    };
    *DATA_DISK.lock_safe() = Some((std::time::Instant::now(), used.clone()));
    used
}

/// What the UI last sent, by engine: stats it sampled and apps with their cached checks are only
/// known there, so an agent's read borrows them.
static FROM_UI: LazyLock<Mutex<HashMap<EngineKind, Observed>>> = LazyLock::new(Default::default);

async fn run(backend: Option<&Backend>, engine: EngineKind, data_dir: &Path, observed: &Observed) -> Vec<Insight> {
    let now = now_ms();
    let exits = recorded(engine);
    let inspected = inspect_candidates(backend, engine, observed, &exits).await;
    let pulls = pull_failures(engine, now);
    let network = if pulls.is_empty() { NetworkFacts::default() } else { network_facts(engine).await };
    let gathered = Gathered {
        inspected,
        exits,
        reports: reports(data_dir, engine),
        drives: drives(backend, engine, data_dir).await,
        data_disk: data_disk(backend, engine).await,
        pulls,
        network,
        log_alerts: crate::logalerts::recent(engine, now),
        updates: updates(data_dir, engine),
        wsl: crate::wsldoctor::facts(engine),
        pipes: crate::dockerapi::taken(),
        energy: crate::energy::facts(),
    };
    detect::detect(engine, observed, &gathered, now)
}

/// What Quayside notices right now, from what the UI already has. Inspects only containers already
/// in trouble (cached until their state changes), reads scan reports from disk and asks how much
/// room the drives under the engine's data and Quayside's have.
#[crate::telemetry::command]
pub async fn insights_detect(state: State<'_, AppState>, engine: EngineKind, observed: Observed) -> EngineResult<Vec<Insight>> {
    FROM_UI.lock_safe().insert(engine, observed.clone());
    let backend = state.backend_for(engine).ok();
    Ok(run(backend.as_ref(), engine, &state.data_dir(), &observed).await)
}

/// The same list the AI page shows, for an agent: the engine's containers, images and disk use read
/// now, with the stats and app checks the window last had. Works with the window closed; stats-based
/// insights then wait until it has sampled some.
pub async fn current(backend: &Backend, data_dir: &Path) -> EngineResult<Vec<Insight>> {
    crate::telemetry::work("insights.detect", backend.kind.display_name(), gather_current(backend, data_dir)).await
}

async fn gather_current(backend: &Backend, data_dir: &Path) -> EngineResult<Vec<Insight>> {
    let (containers, images, disk) = tokio::join!(backend.containers(), backend.images(), backend.disk_usage());
    let ui = FROM_UI.lock_safe().get(&backend.kind).cloned().unwrap_or_default();
    let observed = Observed {
        containers: observe(&containers?),
        images: images.ok().map(|i| observe(&i)),
        disk: disk.ok().map(|d| observe(&d.categories)),
        stats: ui.stats,
        cpus: ui.cpus,
        apps: ui.apps,
    };
    Ok(run(Some(backend), backend.kind, data_dir, &observed).await)
}

/// The engine's own lists in the shape the UI sends; their field names match.
fn observe<T: Serialize, U: serde::de::DeserializeOwned>(items: &[T]) -> Vec<U> {
    items.iter().filter_map(|i| serde_json::to_value(i).ok().and_then(|v| serde_json::from_value(v).ok())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(engine: EngineKind, action: &str, id: &str) -> EngineEvent {
        EngineEvent {
            engine,
            generation: 1,
            object_type: "container".into(),
            action: action.into(),
            id: id.into(),
            name: Some("web".into()),
            time: None,
            details: Default::default(),
        }
    }

    #[test]
    fn records_exits_and_ooms_but_not_stops_someone_asked_for() {
        // Docker says "die", Podman "died"; a stop or kill next to an exit means it was on purpose.
        record_at(&event(EngineKind::Docker, "die", "aaa111"), 1_000_000);
        record_at(&event(EngineKind::Docker, "kill", "bbb222"), 1_000_000);
        record_at(&event(EngineKind::Docker, "die", "bbb222"), 1_002_000);
        record_at(&event(EngineKind::Docker, "oom", "ccc333"), 1_003_000);
        record_at(&event(EngineKind::Docker, "exec_start: sh", "aaa111"), 1_004_000);
        record_at(&event(EngineKind::Podman, "died", "ddd444"), 1_005_000);
        let docker = recorded(EngineKind::Docker);
        assert!(docker.iter().any(|e| e.id == "aaa111" && !e.oom));
        assert!(!docker.iter().any(|e| e.id == "bbb222"), "asked-for stops aren't crashes");
        assert!(docker.iter().any(|e| e.id == "ccc333" && e.oom));
        assert_eq!(recorded(EngineKind::Podman).len(), 1);
        assert!(recorded(EngineKind::Wslc).is_empty());
    }

    #[test]
    fn reads_docker_and_podman_inspect_and_leaves_gaps_unknown() {
        let docker = serde_json::json!([{
            "RestartCount": 4,
            "State": { "Status": "restarting", "ExitCode": 137, "OOMKilled": true, "StartedAt": "2026-12-19T10:00:00Z", "FinishedAt": "2026-12-19T10:00:05Z",
                "Health": { "Status": "unhealthy", "FailingStreak": 6, "Log": [{ "ExitCode": 1, "Output": "curl: (7) Failed to connect\n" }] } },
            "Config": { "Healthcheck": { "Test": ["CMD-SHELL", "curl -f http://localhost/"] } },
            "HostConfig": { "Memory": 268435456, "NanoCpus": 1500000000, "RestartPolicy": { "Name": "always" } }
        }]);
        let i = inspected(&docker);
        assert_eq!((i.exit_code, i.oom_killed, i.restart_count, i.failing_streak), (Some(137), true, Some(4), Some(6)));
        assert_eq!(i.restart_policy.as_deref(), Some("always"));
        assert_eq!(i.healthcheck.as_deref(), Some("curl -f http://localhost/"));
        assert_eq!(i.last_check.as_deref(), Some("exit 1: curl: (7) Failed to connect"));
        assert_eq!((i.memory_limit, i.cpu_limit), (Some(268_435_456), Some(1.5)));
        assert_eq!(i.finished_ms.unwrap() - i.started_ms.unwrap(), 5_000);

        // Podman keeps health under Healthcheck and limits CPU by quota.
        let podman = serde_json::json!({ "State": { "ExitCode": 0, "FinishedAt": "0001-01-01T00:00:00Z", "Healthcheck": { "Status": "healthy", "FailingStreak": 0 } }, "HostConfig": { "CpuQuota": 50000, "CpuPeriod": 100000 } });
        let p = inspected(&podman);
        assert_eq!((p.cpu_limit, p.failing_streak, p.finished_ms, p.restart_count), (Some(0.5), Some(0), None, None));

        // WSL Containers' inspect may lack the counters; they stay unknown rather than zero.
        let w = inspected(&serde_json::json!({ "State": { "Status": "exited", "ExitCode": 1 } }));
        assert_eq!((w.exit_code, w.restart_count, w.memory_limit, w.oom_killed), (Some(1), None, None, false));
    }

    #[test]
    fn report_facts_keep_fixable_critical_and_high_only() {
        let v = |id: &str, sev: VulnSeverity, fixed: Option<&str>| crate::security::Vulnerability {
            id: id.into(),
            severity: sev,
            package: "openssl".into(),
            installed: "3.0.1".into(),
            fixed: fixed.map(str::to_string),
            title: None,
            url: None,
            ratings: Vec::new(),
        };
        let report = ScanReport {
            image: "shop/api:1".into(),
            image_id: Some("sha256:abc".into()),
            engine: EngineKind::Docker,
            scanner: crate::security::ScannerKind::Trivy,
            scanner_version: None,
            scanned_ms: 5,
            summary: Default::default(),
            vulnerabilities: vec![
                v("CVE-1", VulnSeverity::Critical, Some("3.0.8")),
                v("CVE-2", VulnSeverity::High, None),
                v("CVE-3", VulnSeverity::High, Some("3.0.9")),
                v("CVE-4", VulnSeverity::Medium, Some("3.1")),
            ],
            scanners: Vec::new(),
        };
        let f = report_facts(&report);
        assert_eq!((f.fixable_critical, f.fixable_high), (1, 1));
        assert_eq!(f.top, ["CVE-1 in openssl 3.0.1, fixed in 3.0.8 (critical)", "CVE-3 in openssl 3.0.1, fixed in 3.0.9 (high)"]);
    }
}
