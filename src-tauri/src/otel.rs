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
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    ai::secrets::{self, Secret},
    engine::error::{EngineError, EngineResult},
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
            CallKind::Ipc => Source::Ipc,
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
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, endpoint: DEFAULT_ENDPOINT.into(), traces: true, metrics: true, logs: true, sources: Source::ALL.to_vec(), details: true }
    }
}

/// What the Diagnostics page shows about the exporter.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub settings: Settings,
    /// Calls are going out now.
    pub active: bool,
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
static INSTANCE: OnceLock<String> = OnceLock::new();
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

struct Queue {
    spans: Vec<Value>,
    logs: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MetricKey {
    kind: CallKind,
    operation: String,
    outcome: Outcome,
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
    }
}

fn current_settings() -> Settings {
    CONFIG.lock_safe().as_ref().map(|c| c.settings.clone()).unwrap_or_default()
}

#[tauri::command]
pub fn otel_status() -> Status {
    status()
}

#[tauri::command]
pub fn otel_save(settings: Settings) -> EngineResult<Status> {
    let mut settings = settings;
    settings.endpoint = normalize_endpoint(&settings.endpoint).map_err(EngineError::Io)?;
    let mut seen = std::collections::HashSet::new();
    settings.sources.retain(|s| seen.insert(*s));
    if let Some(path) = SETTINGS_PATH.get() {
        crate::persist::write_json(path, &settings).map_err(|e| EngineError::Io(format!("Couldn't save the OpenTelemetry settings: {e}")))?;
    }
    apply(settings);
    Ok(status())
}

/// Saves headers such as an API key to the credential store; an empty value removes them.
#[tauri::command]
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

/// Sends one span now and reports what the collector said.
#[tauri::command]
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
    post(&client, &endpoint, &headers, "traces", traces_body(vec![span])).await.map_err(EngineError::Io)?;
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
#[tauri::command]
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
            trace: Some(crate::telemetry::Scope::begin().ids()),
        };
        enqueue(&call, Source::Ui);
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
        enqueue(call, source);
    }
}

/// Counts a call in the metrics only: for traffic too constant to be worth a span each, such as
/// Docker clients polling `/_ping` every second.
pub fn count(call: &Call) {
    if wants(Source::of(call.kind)) && SIGNALS.load(Ordering::Relaxed) & METRICS != 0 {
        aggregate(call);
    }
}

fn enqueue(call: &Call, source: Source) {
    let signals = SIGNALS.load(Ordering::Relaxed);
    let details = DETAILS.load(Ordering::Relaxed);
    if signals & METRICS != 0 {
        aggregate(call);
    }
    let failed = matches!(call.outcome, Outcome::Error | Outcome::TimedOut);
    let mut queue = QUEUE.lock_safe();
    if signals & TRACES != 0 {
        if queue.spans.len() < MAX_QUEUE {
            queue.spans.push(span(call, source, details));
        } else {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
    if signals & LOGS != 0 && failed {
        if queue.logs.len() < MAX_QUEUE {
            queue.logs.push(log(call, details));
        } else {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
    if queue.spans.len() >= BATCH
        && let Some(wake) = WAKE.get()
    {
        wake.notify_one();
    }
}

fn aggregate(call: &Call) {
    let key = MetricKey { kind: call.kind, operation: call.operation.clone(), outcome: call.outcome };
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
        CallKind::Ipc | CallKind::Mcp => {
            if details && call.detail != call.operation {
                a.push(attr("quayside.call.detail", call.detail.clone()));
            }
            if let Some(status) = &call.status {
                a.push(attr("quayside.call.status", status.clone()));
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

fn resource() -> Value {
    let instance = INSTANCE.get_or_init(|| crate::telemetry::Scope::begin().ids().span_id);
    json!({
        "attributes": [
            attr("service.name", "quayside"),
            attr("service.version", env!("CARGO_PKG_VERSION")),
            attr("service.instance.id", instance.clone()),
            attr("os.type", std::env::consts::OS),
            attr("host.arch", std::env::consts::ARCH),
            attr("telemetry.sdk.name", "quayside"),
            attr("telemetry.sdk.language", "rust"),
        ]
    })
}

fn scope() -> Value {
    json!({ "name": "quayside", "version": env!("CARGO_PKG_VERSION") })
}

fn traces_body(spans: Vec<Value>) -> Value {
    json!({ "resourceSpans": [{ "resource": resource(), "scopeSpans": [{ "scope": scope(), "spans": spans }] }] })
}

fn logs_body(logs: Vec<Value>) -> Value {
    json!({ "resourceLogs": [{ "resource": resource(), "scopeLogs": [{ "scope": scope(), "logRecords": logs }] }] })
}

fn metrics_body(data: &HashMap<MetricKey, Aggregate>, start: u64, now: u64) -> Value {
    let mut counts = Vec::new();
    let mut durations = Vec::new();
    for (key, agg) in data {
        let attributes = vec![
            attr("quayside.call.kind", kind_name(key.kind)),
            attr("quayside.call.operation", key.operation.clone()),
            attr("quayside.call.outcome", outcome_name(key.outcome)),
        ];
        counts
            .push(json!({ "attributes": attributes, "startTimeUnixNano": start.to_string(), "timeUnixNano": now.to_string(), "asInt": agg.count.to_string() }));
        if agg.timed > 0 {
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
            }));
        }
    }
    // Aggregation temporality 2 is cumulative: totals since Quayside started.
    let metrics = json!([
        { "name": "quayside.calls", "description": "Calls Quayside made or answered, by operation and outcome.", "unit": "{call}",
          "sum": { "dataPoints": counts, "aggregationTemporality": 2, "isMonotonic": true } },
        { "name": "quayside.call.duration", "description": "How long calls took (streams aren't timed).", "unit": "s",
          "histogram": { "dataPoints": durations, "aggregationTemporality": 2 } },
    ]);
    json!({ "resourceMetrics": [{ "resource": resource(), "scopeMetrics": [{ "scope": scope(), "metrics": metrics }] }] })
}

// ───────────── Exporting ─────────────

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().timeout(TIMEOUT).user_agent(concat!("Quayside/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())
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
            *LAST_ERROR.lock_safe() = Some(e);
            false
        }
    }
}

/// Puts a batch the collector didn't take back at the front of its queue. When the queue has no
/// room for all of it, the oldest records go.
fn put_back(list: &mut Vec<Value>, batch: Vec<Value>) {
    let keep = batch.len().min(MAX_QUEUE.saturating_sub(list.len()));
    let skip = batch.len() - keep;
    DROPPED.fetch_add(skip as u64, Ordering::Relaxed);
    list.splice(0..0, batch.into_iter().skip(skip));
}

/// Sends whatever is queued. Returns false when the collector didn't take a batch, which stays queued.
async fn flush(client: &reqwest::Client) -> bool {
    let Some((endpoint, headers)) = CONFIG.lock_safe().as_ref().map(|c| (c.endpoint.clone(), c.headers.clone())) else { return true };
    loop {
        let (spans, logs) = {
            let mut queue = QUEUE.lock_safe();
            let n = queue.spans.len().min(BATCH);
            let spans: Vec<Value> = queue.spans.drain(..n).collect();
            let n = queue.logs.len().min(BATCH);
            let logs: Vec<Value> = queue.logs.drain(..n).collect();
            (spans, logs)
        };
        if spans.is_empty() && logs.is_empty() {
            return true;
        }
        if !spans.is_empty() {
            let n = spans.len() as u64;
            if outcome(post(client, &endpoint, &headers, "traces", traces_body(spans.clone())).await) {
                SPANS.fetch_add(n, Ordering::Relaxed);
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

async fn flush_metrics(client: &reqwest::Client) {
    let Some((endpoint, headers)) = CONFIG.lock_safe().as_ref().map(|c| (c.endpoint.clone(), c.headers.clone())) else { return };
    let body = {
        let data = METRIC_DATA.lock_safe();
        match data.as_ref().filter(|d| !d.is_empty()) {
            Some(d) => metrics_body(d, *STARTED_NS.get().unwrap_or(&0), now_ns()),
            None => return,
        }
    };
    if outcome(post(client, &endpoint, &headers, "metrics", body).await) {
        METRIC_EXPORTS.fetch_add(1, Ordering::Relaxed);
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
            let Ok(client) = client() else { return };
            let mut since_metrics = std::time::Instant::now();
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
                wait = if flush(&client).await { FLUSH_EVERY } else { (wait * 2).min(MAX_BACKOFF) };
                if wait != FLUSH_EVERY {
                    continue;
                }
                if since_metrics.elapsed() >= METRICS_EVERY && SIGNALS.load(Ordering::Relaxed) & METRICS != 0 {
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
        let key = MetricKey { kind: CallKind::Command, operation: "docker ps".into(), outcome: Outcome::Ok };
        let agg: &mut Aggregate = data.entry(key).or_default();
        agg.count = 2;
        agg.timed = 2;
        agg.sum = 0.3;
        agg.min = 0.1;
        agg.max = 0.2;
        agg.buckets[4] = 1;
        agg.buckets[5] = 1;
        data.insert(MetricKey { kind: CallKind::Stream, operation: "docker logs".into(), outcome: Outcome::Ok }, Aggregate { count: 1, ..Default::default() });
        let body = metrics_body(&data, 1, 2);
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
        let mut child = call(CallKind::Command, "otel-e2e child", "docker ps", Outcome::Error, Some("1"));
        child.trace = None;
        block_on(scope.run(async { crate::telemetry::record(child) }));
        scope.record(call(CallKind::DockerApi, "otel-e2e parent", "GET /containers/json", Outcome::Ok, Some("200")));

        let (mut spans, mut logs) = (Vec::new(), Vec::new());
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while (spans.len() < 2 || logs.is_empty()) && std::time::Instant::now() < deadline {
            let Ok((path, key, body)) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
            assert_eq!(key, "k3y", "headers go with every request");
            let found = |list: &Value| list.as_array().into_iter().flatten().filter(|v| v.to_string().contains("otel-e2e")).cloned().collect::<Vec<_>>();
            match path.as_str() {
                "/v1/traces" => spans.extend(found(&body["resourceSpans"][0]["scopeSpans"][0]["spans"])),
                "/v1/logs" => logs.extend(found(&body["resourceLogs"][0]["scopeLogs"][0]["logRecords"])),
                _ => {}
            }
        }
        apply(Settings::default());
        let named = |n: &str| spans.iter().find(|s| s["name"] == n).cloned().unwrap_or_else(|| panic!("{n} wasn't exported: {spans:?}"));
        let (parent, child) = (named("otel-e2e parent"), named("otel-e2e child"));
        assert_eq!(child["traceId"], parent["traceId"]);
        assert_eq!(child["parentSpanId"], parent["spanId"]);
        assert_eq!(logs.len(), 1, "only the failure is a log record");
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
        data.insert(
            MetricKey { kind: CallKind::Command, operation: "docker start".into(), outcome: Outcome::Ok },
            Aggregate { count: 1, timed: 1, sum: 0.25, min: 0.25, max: 0.25, buckets: [0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
        );
        let client = client().unwrap();
        block_on(async {
            post(&client, &endpoint, &[], "traces", traces_body(vec![span(&parent, Source::DockerApi, true), span(&child, Source::Command, true)]))
                .await
                .unwrap();
            post(&client, &endpoint, &[], "logs", logs_body(vec![log(&child, true)])).await.unwrap();
            post(&client, &endpoint, &[], "metrics", metrics_body(&data, now_ns() - 1_000_000_000, now_ns())).await.unwrap();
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
