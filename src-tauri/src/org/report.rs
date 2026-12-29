//! Organization reporting (Labs flag `org-reporting`): a summary of this Quayside sent to the
//! collector the organization's policy names (`reporting.endpoint`), as OpenTelemetry metrics over
//! OTLP/HTTP JSON, every `reporting.interval` minutes (60 when it doesn't say).
//!
//! A report says which Quayside and OS this is, its engines and their versions, the Labs flags on,
//! how well it follows the policy, how many containers, images, volumes and apps the engine in use
//! has, and the vulnerability totals of each scanned image by its ID. Names (the computer's, your
//! account's, images') go only when `reporting.includeNames` is true; otherwise a random ID made
//! once for this install tells reports apart. It goes through Settings > Network's proxy, only to
//! the policy's endpoint, with the policy's headers. Every report sent is kept in
//! `org-reports.json` exactly as it went, for Settings > Organization.

use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use tauri::{AppHandle, Manager};

use crate::{
    engine::{error::EngineError, model::EngineKind},
    features::FeatureId,
    locks::LockExt,
    policy::Policy,
    security::Summary,
};

pub const ENDPOINT: &str = "reporting.endpoint";
pub const HEADERS: &str = "reporting.headers";
pub const INTERVAL: &str = "reporting.interval";
pub const NAMES: &str = "reporting.includeNames";
const DEFAULT_MINUTES: u64 = 60;
/// The first report after Quayside starts waits this long, off the startup path.
const FIRST_AFTER: Duration = Duration::from_secs(120);
/// A failed report tries again this soon, at most, rather than waiting the whole interval.
const RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
const TIMEOUT: Duration = Duration::from_secs(30);
const FILE: &str = "org-reports.json";
const KEEP: usize = 10;
pub const EVENT: &str = "org-report";

// ───────────── What the policy says ─────────────

/// Where and how often to report, from the policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub endpoint: String,
    pub headers: Vec<(String, String)>,
    pub minutes: u64,
    pub names: bool,
    pub source: String,
}

pub fn settings(policy: &Policy) -> Option<Settings> {
    let (endpoint, source) = policy.text(ENDPOINT)?;
    let headers = policy
        .value(HEADERS)
        .and_then(|(v, _)| v.as_object().cloned())
        .map(|m| m.into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))).collect())
        .unwrap_or_default();
    let minutes = policy.value(INTERVAL).and_then(|(v, _)| v.as_u64()).unwrap_or(DEFAULT_MINUTES);
    let names = policy.boolean(NAMES).is_some_and(|(b, _)| b);
    Some(Settings { endpoint: endpoint.to_string(), headers, minutes, names, source: source.to_string() })
}

/// Where a report goes: the endpoint as written, or `/v1/metrics` on it when it's only a host, as
/// an OTLP collector's address is usually given.
pub fn target(endpoint: &str) -> String {
    match reqwest::Url::parse(endpoint) {
        Ok(url) if url.path() == "/" || url.path().is_empty() => format!("{}/v1/metrics", endpoint.trim_end_matches('/')),
        _ => endpoint.to_string(),
    }
}

/// The endpoint as Settings shows it, with secrets in it masked as View Policy masks them.
fn shown_endpoint(policy: &Policy) -> Option<String> {
    policy.view().entries.into_iter().find(|e| e.key == ENDPOINT).and_then(|e| e.value.as_str().map(str::to_string))
}

// ───────────── What a report says ─────────────

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineFact {
    pub kind: Option<EngineKind>,
    pub state: String,
    pub client: Option<String>,
    pub server: Option<String>,
    pub active: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub engine: Option<EngineKind>,
    pub running: usize,
    pub stopped: usize,
    pub images: usize,
    pub volumes: usize,
    pub apps: usize,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageVulns {
    pub engine: Option<EngineKind>,
    pub image_id: String,
    pub name: Option<String>,
    pub summary: Summary,
}

/// Everything a report says, gathered; [`payload`] writes it as OTLP.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    pub instance: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub host: Option<String>,
    pub user: Option<String>,
    pub engines: Vec<EngineFact>,
    pub counts: Option<Counts>,
    pub flags: Vec<String>,
    pub managed: bool,
    pub policy_keys: usize,
    pub policy_skipped: usize,
    /// Images on the engine in use from registries the allowlist leaves out.
    pub blocked_images: Option<usize>,
    /// Running containers whose image Quayside hasn't verified, when signatures are required.
    pub unverified: Option<usize>,
    pub vulnerabilities: Vec<ImageVulns>,
}

/// An OTLP attribute: `{"key": …, "value": {"stringValue": …}}`.
#[derive(Serialize)]
struct Attribute<'a> {
    key: &'a str,
    value: AnyValue<'a>,
}

/// OTLP's `AnyValue`, as its JSON spells each kind.
#[derive(Serialize)]
enum AnyValue<'a> {
    #[serde(rename = "stringValue")]
    String(&'a str),
    #[serde(rename = "boolValue")]
    Bool(bool),
    #[serde(rename = "arrayValue")]
    Array { values: Vec<AnyValue<'a>> },
}

fn string<'a>(key: &'a str, value: &'a str) -> Attribute<'a> {
    Attribute { key, value: AnyValue::String(value) }
}

fn boolean(key: &str, value: bool) -> Attribute<'_> {
    Attribute { key, value: AnyValue::Bool(value) }
}

/// A gauge's point. OTLP's JSON writes 64-bit integers as strings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Point<'a> {
    attributes: Vec<Attribute<'a>>,
    time_unix_nano: &'a str,
    #[serde(serialize_with = "as_text")]
    as_int: usize,
}

fn as_text<S: serde::Serializer>(n: &usize, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(n)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Gauge<'a> {
    data_points: Vec<Point<'a>>,
}

#[derive(Serialize)]
struct Metric<'a> {
    name: &'static str,
    description: &'static str,
    unit: &'static str,
    gauge: Gauge<'a>,
}

fn gauge<'a>(name: &'static str, description: &'static str, unit: &'static str, data_points: Vec<Point<'a>>) -> Metric<'a> {
    Metric { name, description, unit, gauge: Gauge { data_points } }
}

#[derive(Serialize)]
struct Scope {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct ScopeMetrics<'a> {
    scope: Scope,
    metrics: Vec<Metric<'a>>,
}

#[derive(Serialize)]
struct Resource<'a> {
    attributes: Vec<Attribute<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceMetrics<'a> {
    resource: Resource<'a>,
    scope_metrics: [ScopeMetrics<'a>; 1],
}

/// OTLP/HTTP's `ExportMetricsServiceRequest`, as JSON.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Export<'a> {
    resource_metrics: [ResourceMetrics<'a>; 1],
}

fn engine_name(kind: Option<EngineKind>) -> &'static str {
    match kind {
        Some(EngineKind::Wslc) => "wslc",
        Some(EngineKind::Docker) => "docker",
        Some(EngineKind::Podman) => "podman",
        Some(EngineKind::Apple) => "apple",
        Some(EngineKind::WindowsContainers) => "windows",
        None => "none",
    }
}

/// The report as OTLP/HTTP JSON metrics: facts about this install on the resource, and counts as
/// gauges, each point labelled by what it counts. It's written straight to the text that goes and
/// is kept, without a tree of values in between.
pub fn payload(facts: &Facts, now_ns: u128) -> Result<Box<RawValue>, serde_json::Error> {
    let now = now_ns.to_string();
    let point = |attributes, as_int| Point { attributes, time_unix_nano: &now, as_int };
    let mut resource = vec![
        string("service.name", "quayside"),
        string("service.namespace", "quayside"),
        string("service.version", &facts.version),
        string("service.instance.id", &facts.instance),
        string("os.type", &facts.os),
        string("host.arch", &facts.arch),
        Attribute { key: "quayside.flags", value: AnyValue::Array { values: facts.flags.iter().map(|f| AnyValue::String(f)).collect() } },
        boolean("quayside.policy.managed", facts.managed),
    ];
    if let Some(host) = &facts.host {
        resource.push(string("host.name", host));
    }
    if let Some(user) = &facts.user {
        resource.push(string("user.name", user));
    }
    let mut metrics = Vec::new();
    let engines = facts
        .engines
        .iter()
        .map(|e| {
            let mut attributes =
                vec![string("quayside.engine", engine_name(e.kind)), string("quayside.engine.state", &e.state), boolean("quayside.engine.active", e.active)];
            if let Some(v) = &e.client {
                attributes.push(string("quayside.engine.client.version", v));
            }
            if let Some(v) = &e.server {
                attributes.push(string("quayside.engine.server.version", v));
            }
            point(attributes, 1)
        })
        .collect();
    metrics.push(gauge("quayside.engine.info", "Each engine Quayside found, with its state and versions", "1", engines));
    if let Some(c) = &facts.counts {
        let engine = || string("quayside.engine", engine_name(c.engine));
        metrics.push(gauge(
            "quayside.containers",
            "Containers on the engine in use, by state",
            "{container}",
            vec![
                point(vec![engine(), string("container.state", "running")], c.running),
                point(vec![engine(), string("container.state", "stopped")], c.stopped),
            ],
        ));
        metrics.push(gauge("quayside.images", "Images on the engine in use", "{image}", vec![point(vec![engine()], c.images)]));
        metrics.push(gauge("quayside.volumes", "Volumes on the engine in use", "{volume}", vec![point(vec![engine()], c.volumes)]));
        metrics.push(gauge("quayside.apps", "Compose apps on the engine in use", "{app}", vec![point(vec![engine()], c.apps)]));
    }
    let mut compliance = vec![point(vec![string("quayside.policy.key", "skipped")], facts.policy_skipped)];
    if let Some(n) = facts.blocked_images {
        compliance.push(point(vec![string("quayside.policy.key", super::allow::KEY)], n));
    }
    if let Some(n) = facts.unverified {
        compliance.push(point(vec![string("quayside.policy.key", super::signed::KEY)], n));
    }
    metrics.push(gauge(
        "quayside.policy.exceptions",
        "What doesn't follow the policy: images from registries it leaves out, running containers not verified as signed, and policy keys Quayside skipped",
        "1",
        compliance,
    ));
    let mut vulns = Vec::with_capacity(facts.vulnerabilities.len() * 5);
    let mut fixable = Vec::with_capacity(facts.vulnerabilities.len());
    for image in &facts.vulnerabilities {
        let base = |extra: Option<Attribute<'static>>| {
            let mut a = Vec::with_capacity(4);
            a.push(string("container.image.id", &image.image_id));
            a.push(string("quayside.engine", engine_name(image.engine)));
            if let Some(name) = &image.name {
                a.push(string("container.image.name", name));
            }
            a.extend(extra);
            a
        };
        let s = &image.summary;
        for (severity, n) in [("critical", s.critical), ("high", s.high), ("medium", s.medium), ("low", s.low), ("unknown", s.unknown)] {
            vulns.push(point(base(Some(string("vulnerability.severity", severity))), n));
        }
        fixable.push(point(base(None), s.fixable));
    }
    metrics.push(gauge("quayside.image.vulnerabilities", "Known vulnerabilities in each scanned image, by severity", "{vulnerability}", vulns));
    metrics.push(gauge("quayside.image.vulnerabilities.fixable", "Vulnerabilities with a fixed version, in each scanned image", "{vulnerability}", fixable));
    serde_json::value::to_raw_value(&Export {
        resource_metrics: [ResourceMetrics {
            resource: Resource { attributes: resource },
            scope_metrics: [ScopeMetrics { scope: Scope { name: "quayside.organization", version: "1" }, metrics }],
        }],
    })
}

// ───────────── Gathering ─────────────

fn host_name() -> Option<String> {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

fn user_name() -> Option<String> {
    ["USERNAME", "USER"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
}

/// The most scanned images a report lists.
const MAX_IMAGES: usize = 500;

/// What a report needs from a saved scan. Its findings, the bulk of the file, are skipped unread.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scanned {
    image: String,
    image_id: Option<String>,
    engine: EngineKind,
    summary: Summary,
}

/// The vulnerability totals of every image scanned on this computer's engines, by image ID, read
/// in one pass over the saved scans.
fn scanned(data_dir: &Path, names: bool) -> Vec<ImageVulns> {
    let Ok(entries) = std::fs::read_dir(crate::security::reports_dir(data_dir)) else { return Vec::new() };
    let mut list: Vec<ImageVulns> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| crate::persist::load_json::<Scanned>(&p))
        .filter(|s| EngineKind::HERE.contains(&s.engine))
        .filter_map(|s| Some(ImageVulns { engine: Some(s.engine), image_id: s.image_id?, name: names.then_some(s.image), summary: s.summary }))
        .collect();
    list.sort_by(|a, b| a.image_id.cmp(&b.image_id));
    list.truncate(MAX_IMAGES);
    list
}

/// The facts for a report, from the engines here and what Quayside keeps. Asks the engine in use
/// for its containers, images and volumes once each, and every engine for its version.
pub async fn gather(app: &AppHandle, data_dir: &Path, names: bool) -> Facts {
    let state = app.state::<crate::state::AppState>();
    let active = state.active().map(|a| a.kind);
    let mut engines = Vec::new();
    for detection in crate::engine::detect_here().await {
        let (client, server) = crate::engine::versions::installed(&detection).await;
        let state = serde_json::to_value(&detection.state).ok().and_then(|v| v.get("state").or(Some(&v)).and_then(Value::as_str).map(str::to_string));
        engines.push(EngineFact {
            kind: Some(detection.kind),
            state: state.unwrap_or_else(|| "unknown".into()),
            client,
            server,
            active: Some(detection.kind) == active,
        });
    }
    let allow = super::allow::current();
    let signed = super::signed::requirement(&crate::policy::current()).is_some();
    let mut counts = None;
    let mut blocked_images = (!allow.is_empty()).then_some(0);
    let mut unverified = signed.then_some(0);
    if let Some(kind) = active
        && let Ok(backend) = state.backend_for(kind)
    {
        let (containers, images, volumes) = tokio::join!(backend.containers(), backend.images(), backend.volumes());
        let containers = containers.unwrap_or_default();
        let images = images.unwrap_or_default();
        let running = containers.iter().filter(|c| c.state == crate::engine::model::ContainerState::Running).count();
        let mut apps: Vec<&str> = containers.iter().filter_map(|c| c.compose_project.as_deref()).collect();
        apps.sort();
        apps.dedup();
        counts = Some(Counts {
            engine: Some(kind),
            running,
            stopped: containers.len() - running,
            images: images.len(),
            volumes: volumes.map(|v| v.len()).unwrap_or(0),
            apps: apps.len(),
        });
        if let Some(n) = blocked_images.as_mut() {
            *n = images
                .iter()
                .filter_map(|i| Some(format!("{}:{}", i.repository.as_deref().filter(|r| *r != "<none>")?, i.tag.as_deref().unwrap_or("latest"))))
                .filter(|r| allow.check(Some(kind), r).is_err())
                .count();
        }
        if let Some(n) = unverified.as_mut() {
            let verified: Vec<String> = super::signed::recent(data_dir).into_iter().map(|v| v.reference).collect();
            *n = containers.iter().filter(|c| c.state == crate::engine::model::ContainerState::Running && !verified.contains(&c.image)).count();
        }
    }
    let dir = data_dir.to_path_buf();
    let vulnerabilities = tokio::task::spawn_blocking(move || scanned(&dir, names)).await.unwrap_or_default();
    let policy = crate::policy::current().view();
    Facts {
        instance: instance_id(data_dir),
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        host: names.then(host_name).flatten(),
        user: names.then(user_name).flatten(),
        engines,
        counts,
        flags: crate::features::enabled_ids().into_iter().map(str::to_string).collect(),
        managed: policy.managed,
        policy_keys: policy.entries.len(),
        policy_skipped: policy.unknown.len() + policy.issues.len(),
        blocked_images,
        unverified,
        vulnerabilities,
    }
}

// ───────────── What was sent ─────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Sent,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Trigger {
    Schedule,
    You,
}

/// One report, as it went.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub sent_ms: u64,
    /// Where it went, masked as View Policy masks it.
    pub endpoint: String,
    pub outcome: Outcome,
    pub trigger: Trigger,
    /// The collector's HTTP status, when it answered.
    pub status: Option<u16>,
    pub error: Option<String>,
    pub bytes: usize,
    pub took_ms: u64,
    /// The header names sent with it; their values are never kept.
    pub headers: Vec<String>,
    pub names: bool,
    /// The body exactly as it was sent, kept as its text.
    pub payload: Box<RawValue>,
}

/// The last report's outcome without its body, for the lamp in Settings > Organization.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Last {
    pub sent_ms: u64,
    pub outcome: Outcome,
    pub trigger: Trigger,
    pub status: Option<u16>,
    pub error: Option<String>,
}

impl From<&Record> for Last {
    fn from(r: &Record) -> Self {
        Last { sent_ms: r.sent_ms, outcome: r.outcome, trigger: r.trigger, status: r.status, error: r.error.clone() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// A random ID for this install, sent in place of names.
    #[serde(default)]
    pub instance: String,
    #[serde(default)]
    pub reports: Vec<Record>,
}

static STORE: LazyLock<Mutex<Option<(PathBuf, Store)>>> = LazyLock::new(Default::default);

fn with_store<T>(data_dir: &Path, f: impl FnOnce(&mut Store) -> T) -> T {
    let path = data_dir.join(FILE);
    let mut guard = STORE.lock_safe();
    if guard.as_ref().is_none_or(|(p, _)| *p != path) {
        *guard = Some((path.clone(), crate::persist::load_json(&path).unwrap_or_default()));
    }
    let (_, store) = guard.as_mut().expect("set above");
    f(store)
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    let _ = getrandom::fill(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// This install's random ID, made the first time it's needed.
pub fn instance_id(data_dir: &Path) -> String {
    let (id, made) = with_store(data_dir, |s| {
        if s.instance.is_empty() {
            s.instance = random_hex(16);
            (s.instance.clone(), Some(s.clone()))
        } else {
            (s.instance.clone(), None)
        }
    });
    if let Some(store) = made {
        let _ = crate::persist::write_json(&data_dir.join(FILE), &store);
    }
    id
}

pub fn records(data_dir: &Path) -> Vec<Record> {
    let mut list = with_store(data_dir, |s| s.reports.clone());
    list.reverse();
    list
}

fn keep(data_dir: &Path, record: Record) {
    let snapshot = with_store(data_dir, |s| {
        s.reports.push(record);
        let extra = s.reports.len().saturating_sub(KEEP);
        s.reports.drain(..extra);
        s.clone()
    });
    let _ = crate::persist::write_json(&data_dir.join(FILE), &snapshot);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn now_ns() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// Sends one report to the collector through the shared client, so it takes Settings > Network's
/// proxy and certificates. `Ok` is the collector's status.
pub async fn post(settings: &Settings, body: &str) -> Result<u16, (Option<u16>, String)> {
    let client = crate::http::client(crate::http::Purpose::Export(TIMEOUT)).map_err(|e| (None, e.to_string()))?;
    let url = target(&settings.endpoint);
    let mut request = client.post(&url).header("Content-Type", "application/json").body(body.to_string());
    for (key, value) in &settings.headers {
        request = request.header(key.as_str(), value.as_str());
    }
    match request.send().await {
        Ok(r) if r.status().is_success() => Ok(r.status().as_u16()),
        Ok(r) => {
            let status = r.status();
            let text: String = r.text().await.unwrap_or_default().trim().chars().take(300).collect();
            Err((Some(status.as_u16()), format!("The collector answered {status}{}", if text.is_empty() { String::new() } else { format!(": {text}") })))
        }
        Err(e) if e.is_timeout() => Err((None, format!("The collector didn't answer within {} seconds.", TIMEOUT.as_secs()))),
        Err(e) if e.is_connect() => Err((None, "Quayside couldn't connect to the collector.".into())),
        Err(e) => Err((None, e.to_string())),
    }
}

/// Gathers, sends and keeps one report. Refused while the flag is off or there's no endpoint.
pub async fn send_now(app: &AppHandle, data_dir: &Path, trigger: Trigger) -> Result<Record, EngineError> {
    if !crate::features::enabled(FeatureId::OrgReporting) {
        return Err(EngineError::InvalidInput(crate::features::refusal(FeatureId::OrgReporting)));
    }
    let policy = crate::policy::current();
    let settings = settings(&policy).ok_or_else(|| EngineError::InvalidInput("Your organization's policy names no collector (reporting.endpoint).".into()))?;
    let facts = gather(app, data_dir, settings.names).await;
    let payload = payload(&facts, now_ns()).map_err(|e| EngineError::Io(e.to_string()))?;
    let bytes = payload.get().len();
    let started = std::time::Instant::now();
    let sent = post(&settings, payload.get()).await;
    let record = Record {
        id: random_hex(8),
        sent_ms: now_ms(),
        endpoint: shown_endpoint(&policy).unwrap_or_default(),
        outcome: if sent.is_ok() { Outcome::Sent } else { Outcome::Failed },
        trigger,
        status: match &sent {
            Ok(s) => Some(*s),
            Err((s, _)) => *s,
        },
        error: sent.as_ref().err().map(|(_, e)| e.clone()),
        bytes,
        took_ms: started.elapsed().as_millis() as u64,
        headers: settings.headers.iter().map(|(k, _)| k.clone()).collect(),
        names: settings.names,
        payload,
    };
    crate::telemetry::event(
        if sent.is_ok() { crate::telemetry::Level::Info } else { crate::telemetry::Level::Warn },
        "org.reported",
        format_args!("{} a report to your organization's collector ({} bytes)", if sent.is_ok() { "Sent" } else { "Couldn't send" }, record.bytes),
        &[("quayside.report.bytes", record.bytes.to_string())],
    );
    keep(data_dir, record.clone());
    use tauri::Emitter;
    let _ = app.emit(EVENT, ());
    Ok(record)
}

// ───────────── The schedule ─────────────

/// When the next scheduled report is due, from the last one: the interval after a report that
/// went, sooner after one that failed, and a couple of minutes after starting with none.
pub fn next_due_ms(last: Option<&Record>, minutes: u64, started_ms: u64) -> u64 {
    match last {
        Some(r) if r.outcome == Outcome::Sent => r.sent_ms + minutes * 60_000,
        Some(r) => r.sent_ms + (minutes * 60_000).min(RETRY_AFTER.as_millis() as u64),
        None => started_ms + FIRST_AFTER.as_millis() as u64,
    }
    .max(started_ms + FIRST_AFTER.as_millis() as u64)
}

static STARTED_MS: LazyLock<u64> = LazyLock::new(now_ms);

/// When the next report goes, while the flag is on and the policy names a collector.
pub fn next_ms(data_dir: &Path) -> Option<u64> {
    if !crate::features::enabled(FeatureId::OrgReporting) {
        return None;
    }
    let settings = settings(&crate::policy::current())?;
    Some(with_store(data_dir, |s| {
        let last = s.reports.iter().rev().find(|r| r.trigger == Trigger::Schedule || r.outcome == Outcome::Sent);
        next_due_ms(last, settings.minutes, *STARTED_MS)
    }))
}

/// Starts the schedule. It sleeps until a report is due, sends it, and sleeps again; with the flag
/// off or no collector it waits for a change and makes no calls at all.
pub fn init(app: &AppHandle, data_dir: &Path) {
    LazyLock::force(&STARTED_MS);
    let (app, data_dir) = (app.clone(), data_dir.to_path_buf());
    let mut changes = crate::features::subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let wait = match next_ms(&data_dir) {
                Some(due) => Duration::from_millis(due.saturating_sub(now_ms())),
                None => Duration::from_secs(24 * 60 * 60),
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {
                    if next_ms(&data_dir).is_some_and(|due| due <= now_ms() + 1000) {
                        let _ = send_now(&app, &data_dir, Trigger::Schedule).await;
                    }
                }
                changed = changes.changed() => if changed.is_err() { break },
            }
        }
    });
}

/// What Settings > Organization shows about reporting.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub on: bool,
    pub available: bool,
    /// Why it can't report, when it can't.
    pub reason: Option<String>,
    pub endpoint: Option<String>,
    pub minutes: Option<u64>,
    pub names: bool,
    pub headers: Vec<String>,
    pub source: Option<String>,
    pub last: Option<Last>,
    pub next_ms: Option<u64>,
    pub instance: String,
}

pub fn status(data_dir: &Path) -> Status {
    let policy = crate::policy::current();
    let feature = crate::features::list().into_iter().find(|f| f.id == FeatureId::OrgReporting);
    let settings = settings(&policy);
    let on = feature.as_ref().is_some_and(|f| f.active);
    Status {
        on,
        available: feature.as_ref().is_some_and(|f| f.available),
        reason: feature.and_then(|f| f.reason),
        endpoint: shown_endpoint(&policy),
        minutes: settings.as_ref().map(|s| s.minutes),
        names: settings.as_ref().is_some_and(|s| s.names),
        headers: settings.as_ref().map(|s| s.headers.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default(),
        source: settings.map(|s| s.source),
        last: with_store(data_dir, |s| s.reports.last().map(Last::from)),
        next_ms: next_ms(data_dir),
        instance: instance_id(data_dir),
    }
}

/// A report as it would be sent now, without sending it, for "What will be sent".
pub async fn preview(app: &AppHandle, data_dir: &Path) -> Result<Box<RawValue>, EngineError> {
    let names = settings(&crate::policy::current()).is_some_and(|s| s.names);
    let facts = gather(app, data_dir, names).await;
    payload(&facts, now_ns()).map_err(|e| EngineError::Io(e.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use serde_json::json;

    use super::*;
    use crate::persist::fixtures;

    fn facts(names: bool) -> Facts {
        Facts {
            instance: "4f1c0d9e8a7b6c5d4e3f2a1b0c9d8e7f".into(),
            version: "0.12.0".into(),
            os: "windows".into(),
            arch: "x86_64".into(),
            host: names.then(|| "BUILD-17".to_string()),
            user: names.then(|| "dana".to_string()),
            engines: vec![EngineFact {
                kind: Some(EngineKind::Wslc),
                state: "running".into(),
                client: Some("3.1.0".into()),
                server: Some("3.1.0".into()),
                active: true,
            }],
            counts: Some(Counts { engine: Some(EngineKind::Wslc), running: 3, stopped: 2, images: 12, volumes: 4, apps: 1 }),
            flags: vec!["org-reporting".into()],
            managed: true,
            policy_keys: 6,
            policy_skipped: 1,
            blocked_images: Some(2),
            unverified: None,
            vulnerabilities: vec![ImageVulns {
                engine: Some(EngineKind::Wslc),
                image_id: "sha256:9b1f0e3c".into(),
                name: names.then(|| "shop-api:latest".to_string()),
                summary: Summary { critical: 1, high: 4, medium: 7, low: 2, unknown: 0, fixable: 9 },
            }],
        }
    }

    /// The report's body as it went, read back.
    fn sent(facts: &Facts, now_ns: u128) -> Value {
        serde_json::from_str(payload(facts, now_ns).unwrap().get()).unwrap()
    }

    fn metric<'a>(payload: &'a Value, name: &str) -> &'a Value {
        payload["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn a_report_carries_versions_engines_flags_counts_compliance_and_vulnerabilities_without_names() {
        let payload = sent(&facts(false), 1_700_000_000_000_000_000);
        let resource = payload["resourceMetrics"][0]["resource"]["attributes"].as_array().unwrap();
        let attr = |key: &str| resource.iter().find(|a| a["key"] == key).map(|a| a["value"].clone());
        assert_eq!(attr("service.version"), Some(json!({ "stringValue": "0.12.0" })));
        assert_eq!(attr("service.instance.id"), Some(json!({ "stringValue": "4f1c0d9e8a7b6c5d4e3f2a1b0c9d8e7f" })));
        assert_eq!(attr("quayside.flags"), Some(json!({ "arrayValue": { "values": [{ "stringValue": "org-reporting" }] } })));
        assert_eq!(attr("host.name"), None, "no names unless the policy allows them");
        let engine = &metric(&payload, "quayside.engine.info")["gauge"]["dataPoints"][0];
        assert!(engine["attributes"].as_array().unwrap().contains(&json!({ "key": "quayside.engine.server.version", "value": { "stringValue": "3.1.0" } })));
        let containers = &metric(&payload, "quayside.containers")["gauge"]["dataPoints"];
        assert_eq!(containers[0]["asInt"], "3");
        assert_eq!(containers[0]["timeUnixNano"], "1700000000000000000");
        let exceptions = metric(&payload, "quayside.policy.exceptions")["gauge"]["dataPoints"].as_array().unwrap();
        assert!(exceptions.iter().any(|p| p["asInt"] == "2" && p["attributes"][0]["value"]["stringValue"] == "registries.allow"));
        let vulns = metric(&payload, "quayside.image.vulnerabilities")["gauge"]["dataPoints"].as_array().unwrap();
        assert_eq!(vulns.len(), 5, "one point per severity");
        assert!(vulns.iter().all(|p| p["attributes"].as_array().unwrap().iter().all(|a| a["key"] != "container.image.name")));
        let text = payload.to_string();
        for name in ["BUILD-17", "dana", "shop-api"] {
            assert!(!text.contains(name), "{name} leaked");
        }
        let named = sent(&facts(true), 1).to_string();
        for name in ["BUILD-17", "dana", "shop-api:latest"] {
            assert!(named.contains(name), "{name} missing with includeNames");
        }
    }

    #[test]
    fn the_policy_names_the_endpoint_headers_interval_and_names() {
        let policy = crate::policy::from_value(
            "p",
            json!({ "reporting": { "endpoint": "https://collector.contoso.com", "headers": { "Authorization": "Bearer x" }, "interval": 15, "includeNames": true } }),
        );
        let s = settings(&policy).unwrap();
        assert_eq!((s.minutes, s.names, s.headers.len()), (15, true, 1));
        assert_eq!(target(&s.endpoint), "https://collector.contoso.com/v1/metrics", "a bare host gets the OTLP metrics path");
        assert_eq!(target("https://collector.contoso.com/v1/quayside"), "https://collector.contoso.com/v1/quayside", "a path is used as written");
        assert!(settings(&Policy::default()).is_none());
        let defaulted = settings(&crate::policy::from_value("p", json!({ "reporting": { "endpoint": "https://c.contoso.com/x" } }))).unwrap();
        assert_eq!((defaulted.minutes, defaulted.names), (60, false));
    }

    #[test]
    fn the_schedule_waits_the_interval_after_a_report_and_less_after_a_failure() {
        let started = 1_000_000;
        assert_eq!(next_due_ms(None, 60, started), started + 120_000, "the first waits two minutes");
        let sent = Record {
            id: "a".into(),
            sent_ms: started + 200_000,
            endpoint: String::new(),
            outcome: Outcome::Sent,
            trigger: Trigger::Schedule,
            status: Some(200),
            error: None,
            bytes: 1,
            took_ms: 1,
            headers: vec![],
            names: false,
            payload: RawValue::from_string("{}".into()).unwrap(),
        };
        assert_eq!(next_due_ms(Some(&sent), 60, started), started + 200_000 + 3_600_000);
        let failed = Record { outcome: Outcome::Failed, ..sent.clone() };
        assert_eq!(next_due_ms(Some(&failed), 60, started), started + 200_000 + 900_000);
        assert_eq!(next_due_ms(Some(&failed), 5, started), started + 200_000 + 300_000);
    }

    #[test]
    fn the_report_history_keeps_ten_exactly_as_sent() {
        let shipped: Store = crate::persist::load_json(&fixtures::path("v0.12.0/org-reports.json")).unwrap();
        assert_eq!(shipped.reports[0].headers, ["Authorization"]);
        assert!(!serde_json::to_string(&shipped).unwrap().contains("Bearer"), "header values are never kept");
        let dir = std::env::temp_dir().join(format!("quayside-reports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let id = instance_id(&dir);
        assert_eq!(id.len(), 32);
        assert_eq!(instance_id(&dir), id, "made once");
        for i in 0..12 {
            keep(&dir, Record { id: i.to_string(), ..shipped.reports[0].clone() });
        }
        let kept = records(&dir);
        assert_eq!(kept.len(), KEEP);
        assert_eq!(kept[0].id, "11", "newest first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in collector on 127.0.0.1: what it was sent, through a proxy Settings > Network names.
    #[tokio::test(flavor = "current_thread")]
    async fn a_report_goes_to_the_endpoint_with_the_policys_headers() {
        let collector = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = collector.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut stream, _) = collector.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = stream.read(&mut buf).unwrap();
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length: usize =
                        head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap();
            String::from_utf8(request).unwrap()
        });
        let settings = Settings {
            endpoint: format!("http://127.0.0.1:{port}/v1/quayside"),
            headers: vec![("Authorization".into(), "Bearer contoso".into())],
            minutes: 60,
            names: false,
            source: "p".into(),
        };
        let body = payload(&facts(false), 1).unwrap().get().to_string();
        assert_eq!(post(&settings, &body).await, Ok(200));
        let request = seen.join().unwrap();
        assert!(request.starts_with("POST /v1/quayside HTTP/1.1"), "{request}");
        assert!(request.to_ascii_lowercase().contains("authorization: bearer contoso"));
        assert!(request.contains("\"resourceMetrics\""));
    }

    #[test]
    fn a_report_lists_each_scanned_image_by_id_from_the_saved_scans() {
        let dir = std::env::temp_dir().join(format!("quayside-scanned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let scans = crate::security::reports_dir(&dir);
        std::fs::create_dir_all(&scans).unwrap();
        std::fs::copy(fixtures::path("v0.11.0/scan.json"), scans.join("docker-alpine_3.20.json")).unwrap();
        std::fs::copy(fixtures::path("v0.1.0/scan.json"), scans.join("wslc-alpine_3.20.json")).unwrap();
        let listed = scanned(&dir, false);
        assert_eq!(listed.len(), 1, "0.1.0 saved scans without the image's ID, so they can't be told apart");
        assert_eq!(listed[0].image_id, "sha256:1d34ffeaf190be23d3de5a8de0a436676b758f48f835c3a2d4768b798c15a7f1");
        assert_eq!((listed[0].engine, listed[0].summary.high, listed[0].summary.fixable, listed[0].name.as_deref()), (Some(EngineKind::Docker), 1, 2, None));
        assert_eq!(scanned(&dir, true)[0].name.as_deref(), Some("alpine:3.20"), "names only when the policy allows them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_report_of_five_hundred_images_builds_quickly() {
        let mut many = facts(true);
        many.vulnerabilities = (0..500).map(|i| ImageVulns { image_id: format!("sha256:{i:064x}"), ..many.vulnerabilities[0].clone() }).collect();
        let mut took: Vec<Duration> = (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                std::hint::black_box(payload(&many, 1).unwrap());
                started.elapsed()
            })
            .collect();
        took.sort();
        let median = took[2];
        println!(
            "A report of 500 images is {} KB, built in {:.1} ms (median of 5)",
            payload(&many, 1).unwrap().get().len() / 1024,
            median.as_secs_f64() * 1000.0
        );
        // 20 ms in a release build. Debug builds are many times slower at writing JSON, and the
        // whole suite runs beside this, so they only catch a report that grows out of proportion.
        let budget = if cfg!(debug_assertions) { Duration::from_millis(600) } else { Duration::from_millis(20) };
        assert!(median < budget, "{median:?}");
    }
}
