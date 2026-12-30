//! Quayside's own diagnostics: every engine command, stream and registry request is recorded with
//! its duration and outcome, secrets redacted. Records live in a bounded in-memory buffer for the
//! Diagnostics page and in a daily JSONL file in Quayside's log folder (the last week is kept).
//! Each record carries W3C trace ids; work done inside a `Scope` records as that scope's children.
//! Nothing leaves the machine unless OpenTelemetry export is on (`crate::otel`).

use std::{
    collections::VecDeque,
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
};

const CAPACITY: usize = 3000;
/// How much of Quayside's own log history to keep; set from Settings > Logs.
static KEEP_DAYS: AtomicU64 = AtomicU64::new(7);
static MAX_BYTES: AtomicU64 = AtomicU64::new(100 << 20);
const MAX_DETAIL: usize = 600;
/// A failure's output keeps its last 16 KB: the end is where the error is.
const MAX_OUTPUT: usize = 16 << 10;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum CallKind {
    /// A short engine or tool command.
    Command,
    /// A long-lived process: logs, events, pulls, builds.
    Stream,
    /// A registry or API request.
    Http,
    /// Quayside's own work, such as reading and saving its state.
    Ipc,
    /// A request from an agent through Quayside's MCP server.
    Mcp,
    /// A request from a Docker client through Quayside's Docker API endpoint.
    DockerApi,
    /// A call a Quayside extension's page made through the bridge, allowed or refused.
    Extension,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Ok,
    /// The server answered but declined (4xx): often expected, like an anonymous token challenge.
    Rejected,
    Error,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub id: u64,
    /// Unix milliseconds when the call started.
    pub at: u64,
    pub kind: CallKind,
    /// A stable grouping such as `wslc container list` or `GET hub.docker.com`.
    pub operation: String,
    /// The full command line or URL, with secrets masked.
    pub detail: String,
    pub duration_ms: u64,
    pub outcome: Outcome,
    /// Exit code or HTTP status.
    pub status: Option<String>,
    pub error: Option<String>,
    /// What a failure printed in full (a command's stderr, or the error's details), secrets masked,
    /// so the log shows more than its one-line summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Where the call sits in a trace. `record` fills it in from the enclosing `Scope`, if any.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub trace: Option<TraceIds>,
    /// Made by work Quayside does on its own, inside [`quietly`], such as sampling the engine for
    /// metrics export. `record` sets it; the call log marks these calls, and they aren't exported.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
}

/// W3C trace context ids, as lowercase hex: the same ids an OpenTelemetry backend shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceIds {
    pub trace_id: String,
    pub span_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

// ───────────── Trace context ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpanContext {
    trace: u128,
    span: u64,
}

tokio::task_local! {
    static CURRENT: SpanContext;
    static QUIET: ();
}

/// Runs work Quayside does on its own rather than for something on screen, such as sampling the
/// engine for metrics export. Its calls go in the call log marked as background, so the cost shows,
/// but they aren't exported and it raises no log records.
pub fn quietly<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    QUIET.scope((), fut)
}

/// Whether the current task runs inside [`quietly`].
fn in_background() -> bool {
    QUIET.try_with(|_| ()).is_ok()
}

fn current() -> Option<SpanContext> {
    CURRENT.try_with(|c| *c).ok()
}

/// A random non-zero id; the standard library's hasher keys are random per process and per thread.
pub(crate) fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(SEQ.fetch_add(1, Ordering::Relaxed));
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
    h.finish().max(1)
}

fn new_trace() -> u128 {
    (u128::from(random_u64()) << 64) | u128::from(random_u64())
}

fn ids(ctx: SpanContext, parent: Option<u64>) -> TraceIds {
    TraceIds { trace_id: format!("{:032x}", ctx.trace), span_id: format!("{:016x}", ctx.span), parent_id: parent.map(|p| format!("{p:016x}")) }
}

/// Ids for a call made inside whatever scope is current: a child of it, or a trace of its own.
fn child_ids() -> TraceIds {
    let parent = current();
    ids(SpanContext { trace: parent.map_or_else(new_trace, |p| p.trace), span: random_u64() }, parent.map(|p| p.span))
}

/// A call that makes other calls: a Docker client's request, an agent's tool call. Work run through
/// `run` records as its children, so a trace shows which engine commands each request caused.
pub struct Scope {
    ctx: SpanContext,
    parent: Option<u64>,
    pub started: (u64, Instant),
}

impl Scope {
    pub fn begin() -> Self {
        let parent = current();
        Scope { ctx: SpanContext { trace: parent.map_or_else(new_trace, |p| p.trace), span: random_u64() }, parent: parent.map(|p| p.span), started: start() }
    }

    /// A request from a program that sent a W3C `traceparent` header, such as a Docker client in a
    /// test: its span goes in that trace, under the program's span, so a collector shows the work
    /// the request caused inside the program's own. A missing or malformed header starts a trace
    /// of its own, as [`Scope::begin`] does.
    pub fn continuing(traceparent: Option<&str>) -> Self {
        match traceparent.and_then(parse_traceparent) {
            Some(caller) => Scope { ctx: SpanContext { trace: caller.trace, span: random_u64() }, parent: Some(caller.span), started: start() },
            None => Self::begin(),
        }
    }

    pub fn run<F: Future>(&self, fut: F) -> impl Future<Output = F::Output> {
        CURRENT.scope(self.ctx, fut)
    }

    pub fn ids(&self) -> TraceIds {
        ids(self.ctx, self.parent)
    }

    /// Records the scope's own call, under the ids its children already point at.
    pub fn record(&self, mut call: Call) {
        call.trace = Some(self.ids());
        record(call);
    }
}

/// Carries the current scope into a spawned task, which would otherwise start a trace of its own.
pub fn propagate<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    let ctx = current();
    async move {
        match ctx {
            Some(c) => CURRENT.scope(c, fut).await,
            None => fut.await,
        }
    }
}

pub use quayside_macros::command;

/// The window's call a command runs for, from the W3C `traceparent` header the UI sends with every
/// call (`src/lib/api.ts`). `#[telemetry::command]` adds it to each command and runs the body in
/// it, so what the command does records as children of the call. Tauri spawns async commands
/// itself, so a task-local set around the invoke would never reach them; this is how the trace
/// crosses that spawn without tokio's unstable spawn hooks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Caller(Option<SpanContext>);

/// Commands the window calls constantly (polling, keystrokes); a span for each would bury the rest.
const QUIET_COMMANDS: [&str; 7] = ["diagnostics_calls", "diagnostics_ui_calls", "otel_status", "terminal_write", "terminal_resize", "mcp_status", "ai_voice_feed"];

/// What a command returned, as a span's outcome: `#[telemetry::command]` uses this for commands
/// that return a `Result`, and treats every other return as success.
pub trait Served {
    fn failure(&self) -> Option<String>;
}

impl<T, E: std::fmt::Display> Served for Result<T, E> {
    fn failure(&self) -> Option<String> {
        self.as_ref().err().map(|e| e.to_string())
    }
}

impl Caller {
    /// The scope the caller already runs in, for a command called from Quayside's own code (the
    /// command line's requests) rather than from the window, so its span nests under that scope.
    pub fn current() -> Self {
        Caller(current())
    }

    /// The command's own span: a child of the window's call, and the parent of what the command does.
    fn serve(self, name: &'static str) -> Option<(SpanContext, Option<u64>, (u64, Instant))> {
        if QUIET_COMMANDS.contains(&name) {
            return None;
        }
        let parent = self.0;
        Some((SpanContext { trace: parent.map_or_else(new_trace, |p| p.trace), span: random_u64() }, parent.map(|p| p.span), start()))
    }

    fn served(name: &'static str, ctx: SpanContext, parent: Option<u64>, started: (u64, Instant), failure: Option<String>) {
        let call = Call {
            id: 0,
            at: started.0,
            kind: CallKind::Ipc,
            operation: name.to_string(),
            detail: name.to_string(),
            duration_ms: started.1.elapsed().as_millis() as u64,
            outcome: if failure.is_some() { Outcome::Error } else { Outcome::Ok },
            status: None,
            error: failure.map(truncate),
            output: None,
            trace: Some(ids(ctx, parent)),
            background: false,
        };
        // The window already shows this call in the call log; the collector gets the backend's side.
        crate::otel::served(&call);
    }

    /// Runs an async command that returns a `Result`.
    pub fn run<F: Future>(self, name: &'static str, fut: F) -> impl Future<Output = F::Output>
    where
        F::Output: Served,
    {
        self.drive(name, Box::pin(fut), Served::failure)
    }

    /// Runs an async command that can't fail.
    pub fn run_plain<F: Future>(self, name: &'static str, fut: F) -> impl Future<Output = F::Output> {
        self.drive(name, Box::pin(fut), |_| None)
    }

    // The body is boxed before anything holds it, so a command another one awaits (an agent's tool
    // calling it, say) adds a pointer to the caller's future rather than copies of its body.
    async fn drive<F: Future>(self, name: &'static str, fut: std::pin::Pin<Box<F>>, failure: impl FnOnce(&F::Output) -> Option<String>) -> F::Output {
        match (self.serve(name), self.0) {
            (Some((ctx, parent, started)), _) => {
                let out = CURRENT.scope(ctx, fut).await;
                Self::served(name, ctx, parent, started, failure(&out));
                out
            }
            (None, Some(c)) => CURRENT.scope(c, fut).await,
            (None, None) => fut.await,
        }
    }

    /// Runs a synchronous command that returns a `Result`.
    pub fn sync<T: Served>(self, name: &'static str, f: impl FnOnce() -> T) -> T {
        match self.serve(name) {
            Some((ctx, parent, started)) => {
                let out = CURRENT.sync_scope(ctx, f);
                Self::served(name, ctx, parent, started, out.failure());
                out
            }
            None => self.sync_plain(name, f),
        }
    }

    /// Runs a synchronous command that can't fail.
    pub fn sync_plain<T>(self, name: &'static str, f: impl FnOnce() -> T) -> T {
        match (self.serve(name), self.0) {
            (Some((ctx, parent, started)), _) => {
                let out = CURRENT.sync_scope(ctx, f);
                Self::served(name, ctx, parent, started, None);
                out
            }
            (None, Some(c)) => CURRENT.sync_scope(c, f),
            (None, None) => f(),
        }
    }
}

/// A step of Quayside's own work worth seeing on its own, such as reading an image's layers or
/// checking an app's networking: recorded as a call (kind `ipc`) with what it did nested under it.
pub fn work<T, E: std::fmt::Display, F: Future<Output = Result<T, E>>>(
    operation: &str,
    detail: impl std::fmt::Display,
    fut: F,
) -> impl Future<Output = Result<T, E>> {
    traced(operation.to_string(), detail.to_string(), Box::pin(fut), |out| out.failure())
}

/// [`work`] for a step that can't fail.
pub fn step<F: Future>(operation: &str, detail: impl std::fmt::Display, fut: F) -> impl Future<Output = F::Output> {
    traced(operation.to_string(), detail.to_string(), Box::pin(fut), |_| None)
}

// The step is boxed before anything holds it, so it adds a pointer to whatever awaits it rather
// than its whole future: the MCP tool dispatcher awaits many and would outgrow a worker's stack.
async fn traced<F: Future>(operation: String, detail: String, fut: std::pin::Pin<Box<F>>, failure: impl FnOnce(&F::Output) -> Option<String>) -> F::Output {
    let scope = Scope::begin();
    let out = scope.run(fut).await;
    let error = failure(&out);
    scope.record(Call {
        id: 0,
        at: scope.started.0,
        kind: CallKind::Ipc,
        operation,
        detail: truncate(detail),
        duration_ms: scope.started.1.elapsed().as_millis() as u64,
        outcome: if error.is_some() { Outcome::Error } else { Outcome::Ok },
        status: None,
        output: error.as_deref().and_then(output_text),
        error: error.map(|e| e.lines().next().unwrap_or_default().to_string()),
        trace: None,
        background: false,
    });
    out
}

/// How much a structured log record matters, with OpenTelemetry's severity numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// A structured log record for something that happened, as opposed to a call that took time:
/// Quayside starting, an engine going down, a user removing a container. It carries the current
/// trace, so a collector links it to the call it happened in. `event` names it (`engine.selected`);
/// attributes are masked like the call log and must never hold secrets.
pub fn event(level: Level, event: &str, message: impl std::fmt::Display, attributes: &[(&str, String)]) {
    if in_background() {
        return;
    }
    let trace = current().map(|c| ids(c, None));
    let masked: Vec<(String, String)> = attributes.iter().map(|(k, v)| (k.to_string(), truncate(crate::ai::redact::redact(v).text))).collect();
    crate::otel::event(level, event, &truncate(crate::ai::redact::redact(&message.to_string()).text), &masked, trace);
}

/// Logs how a change someone asked for went: `Info` when it worked, `Warn` with the reason when
/// it didn't.
pub fn outcome<T, E: std::fmt::Display>(name: &str, what: impl std::fmt::Display, attributes: &[(&str, String)], result: &Result<T, E>) {
    match result {
        Ok(_) => event(Level::Info, name, what, attributes),
        Err(e) => event(Level::Warn, name, format_args!("{what} failed: {e}"), attributes),
    }
}

impl<'de, R: tauri::Runtime> tauri::ipc::CommandArg<'de, R> for Caller {
    fn from_command(command: tauri::ipc::CommandItem<'de, R>) -> Result<Self, tauri::ipc::InvokeError> {
        Ok(Caller(command.message.headers().get("traceparent").and_then(|v| v.to_str().ok()).and_then(parse_traceparent)))
    }
}

/// `00-<32 hex trace id>-<16 hex span id>-<2 hex flags>`, in lowercase as the spec writes it, with
/// nothing after the flags in version 00. All-zero ids are invalid, as in the spec. Docker clients
/// send whatever their tracing library writes, so anything else is ignored rather than guessed at.
fn parse_traceparent(value: &str) -> Option<SpanContext> {
    let mut parts = value.trim().split('-');
    let (version, trace, span, flags) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let hex = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex(version, 2) || version == "ff" || !hex(trace, 32) || !hex(span, 16) || !hex(flags, 2) || (version == "00" && parts.next().is_some()) {
        return None;
    }
    let ctx = SpanContext { trace: u128::from_str_radix(trace, 16).ok()?, span: u64::from_str_radix(span, 16).ok()? };
    (ctx.trace != 0 && ctx.span != 0).then_some(ctx)
}

/// The trace id a W3C `traceparent` header names, as lowercase hex, when the header is valid.
pub fn trace_id_of(traceparent: &str) -> Option<String> {
    parse_traceparent(traceparent).map(|ctx| format!("{:032x}", ctx.trace))
}

/// Ids for a call the window recorded itself, when it sent valid ones.
pub fn ids_from(trace_id: &str, span_id: &str) -> Option<TraceIds> {
    let ctx = parse_traceparent(&format!("00-{trace_id}-{span_id}-01"))?;
    Some(ids(ctx, None))
}

static CALLS: Mutex<VecDeque<Call>> = Mutex::new(VecDeque::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static WRITER: OnceLock<mpsc::Sender<String>> = OnceLock::new();
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// Starts writing records to `dir`, pruning all but the most recent week of files.
pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    prune(&dir);
    let _ = LOG_DIR.set(dir.clone());
    let (tx, rx) = mpsc::channel::<String>();
    if WRITER.set(tx).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("quayside-log".into())
        .spawn(move || {
            let mut open: Option<(String, std::fs::File)> = None;
            let mut since_prune: u64 = 0;
            while let Ok(line) = rx.recv() {
                let day = day_of(now_ms());
                let path = dir.join(format!("quayside-{day}.jsonl"));
                let new_day = open.as_ref().is_some_and(|(d, _)| *d != day);
                // Keep the folder within its limits as it grows, not only at startup.
                if new_day || since_prune > MAX_BYTES.load(Ordering::Relaxed) / 10 {
                    prune(&dir);
                    since_prune = 0;
                }
                // Reopen on a new day, or when the file was deleted (Clear Logs) while open; Windows
                // lets an open file be deleted, and writes would otherwise vanish with it.
                if open.is_none() || new_day || !path.exists() {
                    open = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok().map(|f| (day, f));
                }
                if let Some((_, file)) = open.as_mut()
                    && writeln!(file, "{line}").is_ok()
                {
                    since_prune += line.len() as u64 + 1;
                }
            }
        })
        .ok();
}

pub fn log_dir() -> Option<&'static PathBuf> {
    LOG_DIR.get()
}

fn day_of(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|d| d.format(time::macros::format_description!("[year]-[month]-[day]")).ok())
        .unwrap_or_else(|| "unknown".into())
}

/// Removes the oldest daily files beyond the days kept, then oldest-first until the total fits.
/// Today's file is never removed.
fn prune(dir: &Path) {
    let mut files: Vec<(PathBuf, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("quayside-") && n.ends_with(".jsonl")))
        .map(|p| {
            let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            (p, len)
        })
        .collect();
    files.sort();
    for path in plan_prune(&files, KEEP_DAYS.load(Ordering::Relaxed) as usize, MAX_BYTES.load(Ordering::Relaxed)) {
        let _ = std::fs::remove_file(path);
    }
}

/// Which files (sorted oldest first) to delete so at most `days` remain and their total stays
/// within `max_bytes`, always keeping the newest.
pub fn plan_prune(files: &[(PathBuf, u64)], days: usize, max_bytes: u64) -> Vec<PathBuf> {
    let keep_from = files.len().saturating_sub(days.max(1));
    let mut remove: Vec<PathBuf> = files[..keep_from].iter().map(|(p, _)| p.clone()).collect();
    let mut total: u64 = files[keep_from..].iter().map(|(_, n)| n).sum();
    for (path, len) in &files[keep_from..files.len().saturating_sub(1)] {
        if total <= max_bytes {
            break;
        }
        total -= len;
        remove.push(path.clone());
    }
    remove
}

#[crate::telemetry::command]
pub fn diagnostics_set_retention(days: u64, max_mb: u64) {
    KEEP_DAYS.store(days.clamp(1, 365), Ordering::Relaxed);
    MAX_BYTES.store(max_mb.clamp(10, 10_240) << 20, Ordering::Relaxed);
    if let Some(dir) = log_dir() {
        prune(dir);
    }
}

pub fn record(mut call: Call) {
    if call.trace.is_none() {
        call.trace = Some(child_ids());
    }
    // Background calls show in the call log, where their cost can be seen, but stay out of the export.
    if in_background() {
        call.background = true;
    } else {
        crate::otel::export(&call);
    }
    store(call);
}

/// Adds a call to the call log and the log file, without exporting it.
fn store(mut call: Call) {
    // The id is taken under the lock so the buffer stays sorted for `since`'s binary search.
    let mut calls = CALLS.lock_safe();
    call.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    if let (Some(tx), Ok(line)) = (WRITER.get(), serde_json::to_string(&call)) {
        let _ = tx.send(line);
    }
    if calls.len() == CAPACITY {
        calls.pop_front();
    }
    calls.push_back(call);
}

/// Records a problem in Quayside's own work, such as a state file it couldn't read or save: in the
/// call log, and for a collector as a WARN log record, since nothing took time.
pub fn warn(operation: &str, detail: impl std::fmt::Display, error: &str) {
    let detail = truncate(detail.to_string());
    event(Level::Warn, operation, format!("{operation}: {error}"), &[("quayside.detail", detail.clone())]);
    store(Call {
        id: 0,
        at: now_ms(),
        kind: CallKind::Ipc,
        operation: operation.to_string(),
        detail,
        duration_ms: 0,
        outcome: Outcome::Error,
        status: None,
        error: Some(error.to_string()),
        output: None,
        trace: Some(child_ids()),
        background: in_background(),
    });
}

/// Records newer than `since`, oldest first.
pub fn since(since: u64) -> Vec<Call> {
    let calls = CALLS.lock_safe();
    let start = calls.partition_point(|c| c.id <= since);
    calls.range(start..).cloned().collect()
}

// ───────────── Processes ─────────────

/// The program and leading subcommands: `wslc container list`, `docker ps`, `docker (WSL) ps`.
pub fn operation(exe: &Path, args: &[String]) -> String {
    let mut program = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("process").to_lowercase();
    let mut rest = args;
    if program == "wsl"
        && let Some(at) = args.iter().position(|a| a == "--exec" || a == "-e")
        && let Some(inner) = args.get(at + 1)
    {
        program = format!("{} (WSL)", Path::new(inner).file_stem().and_then(|s| s.to_str()).unwrap_or(inner));
        rest = &args[at + 2..];
    }
    let words: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .take_while(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !a.starts_with('-'))
        .take(2)
        .collect();
    if words.is_empty() { program } else { format!("{program} {}", words.join(" ")) }
}

pub(crate) const SECRET_FLAGS: [&str; 5] = ["--password", "--token", "--secret", "--registry-token", "--identity-token"];

pub(crate) fn secretish(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["pass", "secret", "token", "key", "credential", "auth", "pwd", "connectionstring"].iter().any(|s| k.contains(s))
}

pub(crate) fn looks_like_token(value: &str) -> bool {
    ["ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "eyJ"].iter().any(|p| value.starts_with(p))
}

pub(crate) fn redact_assignment(arg: &str) -> String {
    match arg.split_once('=') {
        Some((key, _)) if secretish(key.trim_start_matches('-')) => format!("{key}=••••"),
        Some((key, value)) if looks_like_token(value) => format!("{key}=••••"),
        _ if looks_like_token(arg) => "••••".into(),
        _ => arg.to_string(),
    }
}

/// Flags whose value is a `KEY=value` the command hands to a container or build: every value is masked.
const ENV_FLAGS: [&str; 3] = ["-e", "--env", "--build-arg"];

/// `KEY=value` → `KEY=••••`; a bare `KEY` (passed through from the environment) is kept.
fn mask_env_value(arg: &str) -> String {
    match arg.split_once('=') {
        Some((key, _)) => format!("{key}=••••"),
        None => arg.to_string(),
    }
}

/// Masks credentials embedded anywhere in an argument: `scheme://user:password@host` and
/// connection-string segments such as `AccountKey=…;`, `Password=…;` and `SharedAccessSignature=…`.
fn mask_embedded(arg: &str) -> String {
    let mut out = arg.to_string();
    let mut from = 0;
    while let Some(found) = out[from..].find("://") {
        let start = from + found + 3;
        let end = out[start..].find(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace()).map_or(out.len(), |i| start + i);
        from = end;
        let Some(at) = out[start..end].rfind('@') else { continue };
        let Some(colon) = out[start..start + at].find(':') else { continue };
        out.replace_range(start + colon + 1..start + at, "••••");
        from = start + colon + 1 + "••••".len();
    }
    for key in ["accountkey=", "password=", "pwd=", "sharedaccesssignature=", "sharedaccesskey="] {
        let mut from = 0;
        while let Some(found) = out[from..].to_ascii_lowercase().find(key) {
            let start = from + found + key.len();
            let end = out[start..].find([';', ' ', '"', '\'']).map_or(out.len(), |i| start + i);
            if end > start {
                out.replace_range(start..end, "••••");
            }
            from = start + if end > start { "••••".len() } else { 0 };
        }
    }
    out
}

/// The command line with secret values masked: `--password x`, every `-e`/`--env`/`--build-arg`
/// value, secret-looking assignments, raw tokens, URL passwords and connection-string keys.
pub fn redact_command(exe: &Path, args: &[String]) -> String {
    let mut out = vec![exe.file_name().and_then(|s| s.to_str()).unwrap_or("process").to_string()];
    let mut mask_next = false;
    let mut env_next = false;
    for arg in args {
        if mask_next {
            out.push("••••".into());
            mask_next = false;
            continue;
        }
        if SECRET_FLAGS.contains(&arg.as_str()) {
            mask_next = true;
            out.push(arg.clone());
            continue;
        }
        if ENV_FLAGS.contains(&arg.as_str()) {
            env_next = true;
            out.push(arg.clone());
            continue;
        }
        let shown = if std::mem::take(&mut env_next) {
            mask_env_value(arg)
        } else {
            let arg = mask_embedded(arg);
            match arg.split_once('=') {
                Some((flag, value)) if ENV_FLAGS.contains(&flag) => format!("{flag}={}", mask_env_value(value)),
                Some((flag, value)) if flag.starts_with("--") && value.contains('=') => format!("{flag}={}", redact_assignment(value)),
                Some((flag, _)) if SECRET_FLAGS.contains(&flag) => format!("{flag}=••••"),
                _ => redact_assignment(&arg),
            }
        };
        out.push(if shown.contains(' ') { format!("\"{shown}\"") } else { shown });
    }
    truncate(out.join(" "))
}

fn truncate(mut text: String) -> String {
    if text.len() > MAX_DETAIL {
        let mut end = MAX_DETAIL;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Records a finished process run.
pub fn process(kind: CallKind, exe: &Path, args: &[String], started: (u64, Instant), result: Result<Option<i32>, &EngineError>) {
    let output = result.err().and_then(EngineError::detail).and_then(output_text);
    finished(kind, exe, args, started, result, None, output);
}

/// Records a process that exited unsuccessfully, keeping its exit code and everything it printed
/// (stderr, or stdout when stderr is empty) rather than only the line picked as its message.
pub fn process_failed(kind: CallKind, exe: &Path, args: &[String], started: (u64, Instant), code: Option<i32>, stderr: &str, stdout: &str) {
    record(failed_call(kind, exe, args, started, code, stderr, stdout));
}

fn failed_call(kind: CallKind, exe: &Path, args: &[String], started: (u64, Instant), code: Option<i32>, stderr: &str, stdout: &str) -> Call {
    let error = crate::engine::cli::command_error(stderr, stdout);
    let printed = if stderr.trim().is_empty() { stdout } else { stderr };
    call_for(kind, exe, args, started, Err(&error), code, output_text(printed))
}

fn finished(
    kind: CallKind,
    exe: &Path,
    args: &[String],
    started: (u64, Instant),
    result: Result<Option<i32>, &EngineError>,
    failed_code: Option<i32>,
    output: Option<String>,
) {
    record(call_for(kind, exe, args, started, result, failed_code, output));
}

fn call_for(
    kind: CallKind,
    exe: &Path,
    args: &[String],
    started: (u64, Instant),
    result: Result<Option<i32>, &EngineError>,
    failed_code: Option<i32>,
    output: Option<String>,
) -> Call {
    let (outcome, status, error) = match result {
        Ok(code) => (Outcome::Ok, code.map(|c| c.to_string()), None),
        Err(EngineError::Cancelled) => (Outcome::Cancelled, None, None),
        Err(EngineError::Timeout(_)) => (Outcome::TimedOut, None, Some("Timed out".to_string())),
        // Asking whether something exists and hearing "no" is an answer, not a failure.
        Err(e) if is_absent(args, e) => (Outcome::Rejected, failed_code.map(|c| c.to_string()), Some(e.to_string())),
        Err(e) => (Outcome::Error, failed_code.map(|c| c.to_string()), Some(e.to_string())),
    };
    Call {
        id: 0,
        at: started.0,
        kind,
        operation: operation(exe, args),
        detail: redact_command(exe, args),
        duration_ms: started.1.elapsed().as_millis() as u64,
        outcome,
        status,
        error,
        output,
        trace: None,
        background: false,
    }
}

/// A failure's full text for the log: secrets masked, the tail kept, nothing when it's empty.
pub fn output_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut masked = crate::ai::redact::redact(text).text;
    if masked.len() > MAX_OUTPUT {
        let mut start = masked.len() - MAX_OUTPUT;
        while !masked.is_char_boundary(start) {
            start += 1;
        }
        masked.replace_range(..start, "…");
    }
    Some(masked)
}

/// An `inspect` the engine answered with "there's no such object" (wslc, Docker and Podman word it differently).
fn is_absent(args: &[String], error: &EngineError) -> bool {
    if !args.iter().any(|a| a == "inspect") {
        return false;
    }
    let text = error.to_string().to_ascii_lowercase();
    ["not found", "no such", "not known"].iter().any(|p| text.contains(p))
}

pub fn start() -> (u64, Instant) {
    (now_ms(), Instant::now())
}

// ───────────── HTTP ─────────────

fn redact_url(url: &reqwest::Url) -> String {
    let mut clean = url.clone();
    if url.query().is_some() {
        let pairs: Vec<(String, String)> =
            url.query_pairs().map(|(k, v)| (k.to_string(), if secretish(&k) || looks_like_token(&v) { "••••".to_string() } else { v.to_string() })).collect();
        clean.query_pairs_mut().clear().extend_pairs(pairs);
    }
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    truncate(clean.to_string())
}

/// `send()` that records the request's duration and outcome.
pub trait TimedSend {
    fn send_timed(self) -> impl Future<Output = reqwest::Result<reqwest::Response>> + Send;
}

impl TimedSend for reqwest::RequestBuilder {
    async fn send_timed(self) -> reqwest::Result<reqwest::Response> {
        let (client, request) = self.build_split();
        let request = request?;
        let method = request.method().to_string();
        let url = request.url().clone();
        let started = start();
        let result = client.execute(request).await;
        let (outcome, status, error) = match &result {
            Ok(r) if r.status().is_success() || r.status().is_redirection() => (Outcome::Ok, Some(r.status().as_u16().to_string()), None),
            Ok(r) if r.status().is_client_error() => (Outcome::Rejected, Some(r.status().as_u16().to_string()), None),
            Ok(r) => (Outcome::Error, Some(r.status().as_u16().to_string()), None),
            Err(e) if e.is_timeout() => (Outcome::TimedOut, None, Some("Timed out".into())),
            Err(e) => (Outcome::Error, None, Some(e.to_string())),
        };
        record(Call {
            id: 0,
            at: started.0,
            kind: CallKind::Http,
            operation: format!("{method} {}", url.host_str().unwrap_or("?")),
            detail: format!("{method} {}", redact_url(&url)),
            duration_ms: started.1.elapsed().as_millis() as u64,
            outcome,
            status,
            error,
            output: None,
            trace: None,
            background: false,
        });
        result
    }
}

// ───────────── Health ─────────────

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Health {
    Ok,
    Warn,
    Error,
    Info,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthCheck {
    pub id: String,
    pub label: String,
    pub status: Health,
    pub summary: String,
    pub detail: Option<String>,
    pub duration_ms: Option<u64>,
}

fn check(id: &str, label: &str, status: Health, summary: String) -> HealthCheck {
    HealthCheck { id: id.into(), label: label.into(), status, summary, detail: None, duration_ms: None }
}

const SLOW_ENGINE_MS: u64 = 2000;
const SLOW_REGISTRY_MS: u64 = 1500;
const LOW_DISK_BYTES: u64 = 5 << 30;

async fn engine_checks(kind: EngineKind) -> Vec<HealthCheck> {
    let started = Instant::now();
    let detection = crate::engine::detect(kind).await;
    let name = kind.display_name();
    let mut installed = check(
        "engine",
        name,
        if detection.state.is_ready() { Health::Ok } else { Health::Error },
        match &detection.state {
            crate::engine::model::EngineState::Ready { version } => format!("Ready · version {version}"),
            state => state.summary(),
        },
    );
    installed.detail = detection.exe.as_ref().map(|p| p.display().to_string());
    installed.duration_ms = Some(started.elapsed().as_millis() as u64);

    let Some(backend) = detection.backend().filter(|_| detection.state.is_ready()) else {
        return vec![installed];
    };
    let started = Instant::now();
    let listed = backend.containers().await;
    let ms = started.elapsed().as_millis() as u64;
    let mut responds = match listed {
        Ok(list) => check(
            "engine-response",
            "Engine response",
            if ms > SLOW_ENGINE_MS { Health::Warn } else { Health::Ok },
            format!(
                "Listed {} {} in {ms} ms{}",
                list.len(),
                if list.len() == 1 { "container" } else { "containers" },
                if ms > SLOW_ENGINE_MS { ", which is slow" } else { "" }
            ),
        ),
        Err(e) => check("engine-response", "Engine response", Health::Error, e.to_string()),
    };
    responds.duration_ms = Some(ms);
    vec![installed, responds]
}

async fn registry_check(id: &str, label: &str, host: &str) -> HealthCheck {
    let client = match crate::http::client(crate::http::Purpose::Api(Duration::from_secs(6))) {
        Ok(c) => c,
        Err(e) => return check(id, label, Health::Error, e.to_string()),
    };
    let started = Instant::now();
    let result = client.get(format!("https://{host}/v2/")).send_timed().await;
    let ms = started.elapsed().as_millis() as u64;
    let mut c = match result {
        // 401 is the normal answer to an anonymous ping: the registry is up and wants a token.
        Ok(r) if r.status().is_success() || r.status() == reqwest::StatusCode::UNAUTHORIZED => {
            check(id, label, if ms > SLOW_REGISTRY_MS { Health::Warn } else { Health::Ok }, format!("Reachable in {ms} ms"))
        }
        Ok(r) => check(id, label, Health::Warn, format!("Answered {} in {ms} ms", r.status())),
        Err(e) if e.is_timeout() => check(id, label, Health::Error, "Didn't answer within 6 seconds".into()),
        Err(e) => {
            let route = match reqwest::Url::parse(&format!("https://{host}/")) {
                Ok(url) => crate::http::route::route_async(crate::http::config(), url).await,
                Err(_) => crate::http::route::Route::Direct,
            };
            check(id, label, Health::Error, crate::http::probe::explain(&e, &route, host).summary)
        }
    };
    c.detail = Some(host.into());
    c.duration_ms = Some(ms);
    c
}

/// The proxy each of the usual addresses goes through, and whether the network inspects HTTPS.
async fn network_checks() -> Vec<HealthCheck> {
    use crate::http::inspect::State;
    let (summary, notes, inspection) = crate::http::commands::diagnostics().await;
    let mut proxy = check("network-proxy", "Proxy", if notes.is_empty() { Health::Info } else { Health::Warn }, summary);
    proxy.detail = (!notes.is_empty()).then(|| notes.join(" "));
    let issuer = inspection.issuer.as_deref().unwrap_or("an unknown authority");
    let (status, summary) = match inspection.state {
        State::Public => (Health::Ok, format!("{}'s certificate comes from a public authority", inspection.host)),
        State::Trusted => (Health::Info, format!("Your network inspects HTTPS, signing it as {issuer}, which this computer trusts")),
        State::Untrusted => (
            Health::Error,
            format!("Your network inspects HTTPS, signing it as {issuer}, which nothing here trusts. Add the certificate in Settings > Network."),
        ),
        State::Failed => (Health::Warn, inspection.detail.clone().unwrap_or_else(|| "Couldn't check".into())),
    };
    let mut tls = check("network-https", "HTTPS inspection", status, summary);
    tls.detail = inspection.certificate.as_ref().map(|c| format!("{} · SHA-256 {}", c.subject, c.fingerprint));
    vec![proxy, tls]
}

#[cfg(windows)]
fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and `free` outlives the call; unused outputs are null.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_space(_path: &Path) -> Option<u64> {
    None
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b < 1 << 10 => format!("{b} B"),
        b if b < 1 << 20 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
    }
}

fn folder_size(dir: &Path) -> (u64, usize) {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .fold((0, 0), |(b, n), m| (b + m.len(), n + 1))
}

fn storage_checks(data_dir: &Path) -> Vec<HealthCheck> {
    let probe = data_dir.join(".quayside-write-check");
    let writable = std::fs::create_dir_all(data_dir).and_then(|_| std::fs::write(&probe, b"ok")).and_then(|_| std::fs::remove_file(&probe));
    let mut folder = match writable {
        Ok(()) => check("data-folder", "Quayside data folder", Health::Ok, "Writable".into()),
        Err(e) => check("data-folder", "Quayside data folder", Health::Error, format!("Quayside can't save settings here: {e}")),
    };
    folder.detail = Some(data_dir.display().to_string());

    let mut checks = vec![folder];
    if let Some(free) = free_space(data_dir) {
        let gb = free as f64 / (1u64 << 30) as f64;
        checks.push(check(
            "disk",
            "Free disk space",
            if free < LOW_DISK_BYTES { Health::Warn } else { Health::Ok },
            if free < LOW_DISK_BYTES { format!("{gb:.1} GB free. Pulls and builds may fail; clean up in Storage.") } else { format!("{gb:.0} GB free") },
        ));
    }
    if let Some(dir) = log_dir() {
        let (bytes, files) = folder_size(dir);
        let mut logs = check(
            "logs",
            "Quayside logs",
            Health::Info,
            format!(
                "{files} {} · {} · keeping {} days, up to {}",
                if files == 1 { "file" } else { "files" },
                human_bytes(bytes),
                KEEP_DAYS.load(Ordering::Relaxed),
                human_bytes(MAX_BYTES.load(Ordering::Relaxed))
            ),
        );
        logs.detail = Some(dir.display().to_string());
        checks.push(logs);
    }
    checks
}

#[crate::telemetry::command]
pub fn diagnostics_calls(since: u64) -> Vec<Call> {
    self::since(since)
}

#[crate::telemetry::command]
pub async fn diagnostics_health(state: tauri::State<'_, crate::state::AppState>, engine: Option<EngineKind>) -> EngineResult<Vec<HealthCheck>> {
    Ok(health(&state.data_dir(), engine).await)
}

async fn health(data_dir: &Path, engine: Option<EngineKind>) -> Vec<HealthCheck> {
    let engine = async {
        match engine {
            // Checking a resting engine would wake it.
            Some(kind) if crate::saver::resting(kind) => vec![crate::saver::resting_check(kind)],
            Some(kind) => engine_checks(kind).await,
            None => vec![check("engine", "Engine", Health::Warn, "No engine is selected.".into())],
        }
    };
    let (engine, hub, ghcr, quay, mcr, network) = tokio::join!(
        engine,
        registry_check("registry-hub", "Docker Hub", "registry-1.docker.io"),
        registry_check("registry-ghcr", "GitHub Container Registry", "ghcr.io"),
        registry_check("registry-quay", "Quay", "quay.io"),
        registry_check("registry-mcr", "Microsoft Artifact Registry", "mcr.microsoft.com"),
        network_checks(),
    );
    let mut checks = engine;
    checks.extend([hub, ghcr, quay, mcr]);
    checks.extend(network);
    checks.extend(storage_checks(data_dir));
    checks.extend(crate::policy::health_checks());
    checks.extend(crate::features::health_checks());
    checks.extend(crate::saver::health_checks());
    checks
}

// ───────────── Troubleshooting ─────────────

const BUNDLE_README: &str = "Quayside diagnostics bundle

summary.json   Quayside and OS versions, every engine Quayside can find, the health checks,
               which Labs features are on, and any managed settings (secrets masked).
calls.json     Recent engine commands, streams and registry requests, with timings.
logs/          Quayside's daily call logs (the last week).

Passwords, tokens, environment and build-argument values, credentials in URLs and connection
strings, and secret-looking URL parameters are masked before they're recorded. Nothing was
uploaded: share this file only with people you trust.
";

/// Writes a zip with everything needed to understand a problem, secrets already masked.
#[crate::telemetry::command]
pub async fn diagnostics_export(
    state: tauri::State<'_, crate::state::AppState>,
    path: String,
    engine: Option<EngineKind>,
    client: serde_json::Value,
) -> EngineResult<String> {
    use std::io::Write as _;
    use zip::write::SimpleFileOptions;

    let data_dir = state.data_dir();
    let (checks, detections) = tokio::join!(health(&data_dir, engine), async {
        let mut list = Vec::new();
        for kind in crate::engine::shown_here() {
            list.push(crate::engine::detect(kind).await.info());
        }
        list
    });
    let summary = serde_json::json!({
        "quayside": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "createdAt": now_ms(),
        "activeEngine": engine,
        "engines": detections,
        "health": checks,
        "labs": crate::features::view(),
        "managedSettings": crate::policy::current().view(),
        "app": client,
    });

    let file = std::fs::File::create(&path).map_err(|e| EngineError::Io(format!("Couldn't create {path}: {e}")))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let io = |e: std::io::Error| EngineError::Io(e.to_string());
    let zipped = |e: zip::result::ZipError| EngineError::Io(e.to_string());
    let mut add = |name: &str, bytes: &[u8]| -> EngineResult<()> {
        zip.start_file(name, options).map_err(zipped)?;
        zip.write_all(bytes).map_err(io)
    };
    add("README.txt", BUNDLE_README.as_bytes())?;
    add("summary.json", serde_json::to_string_pretty(&summary).unwrap_or_default().as_bytes())?;
    add("calls.json", serde_json::to_string_pretty(&since(0)).unwrap_or_default().as_bytes())?;
    if let Some(dir) = log_dir() {
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect();
        files.sort();
        for file in files {
            if let (Some(name), Ok(bytes)) = (file.file_name().and_then(|n| n.to_str()), std::fs::read(&file)) {
                add(&format!("logs/{name}"), &bytes)?;
            }
        }
    }
    zip.finish().map_err(zipped)?;
    Ok(path)
}

/// Empties Quayside's call logs and the live buffer.
#[crate::telemetry::command]
pub fn diagnostics_clear_logs() -> EngineResult<()> {
    CALLS.lock_safe().clear();
    if let Some(dir) = log_dir() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|x| x == "jsonl") && std::fs::remove_file(&path).is_err() {
                // Today's file is open for writing; empty it instead.
                let _ = std::fs::OpenOptions::new().write(true).open(&path).and_then(|f| f.set_len(0));
            }
        }
    }
    Ok(())
}

/// Forgets Quayside's own state: the chosen engine and remembered registries. Engines, containers,
/// images and volumes are untouched, and so are registry credentials, which the engines keep.
#[crate::telemetry::command]
pub fn quayside_reset(state: tauri::State<'_, crate::state::AppState>) -> EngineResult<()> {
    let dir = state.data_dir();
    for name in ["settings.json", "registries.json"] {
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| EngineError::Io(format!("Couldn't remove {}: {e}", path.display())))?;
        }
    }
    Ok(())
}

#[crate::telemetry::command]
pub fn diagnostics_open_logs() -> EngineResult<()> {
    let dir = log_dir().ok_or_else(|| EngineError::Io("Quayside's log folder isn't set up yet.".into()))?;
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(|e| EngineError::Io(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_objects_are_answers_not_failures() {
        let missing = EngineError::Command { message: "Object not found: app-web".into(), detail: None };
        assert!(is_absent(&s(&["inspect", "--type", "image", "app-web"]), &missing));
        assert!(is_absent(&s(&["image", "inspect", "x"]), &EngineError::Command { message: "Error: No such image: x".into(), detail: None }));
        assert!(!is_absent(&s(&["rm", "app-web"]), &missing));
        assert!(!is_absent(&s(&["inspect", "x"]), &EngineError::Command { message: "permission denied".into(), detail: None }));
    }

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[tokio::test]
    async fn calls_inside_a_scope_are_its_children_even_in_spawned_tasks() {
        let scope = Scope::begin();
        let ids = scope.ids();
        assert_eq!((ids.trace_id.len(), ids.span_id.len()), (32, 16));
        let child = scope.run(async { child_ids() }).await;
        assert_eq!(child.trace_id, ids.trace_id);
        assert_eq!(child.parent_id.as_deref(), Some(ids.span_id.as_str()));
        assert_ne!(child.span_id, ids.span_id);

        let nested = scope.run(async { Scope::begin().ids() }).await;
        assert_eq!((nested.trace_id.as_str(), nested.parent_id.as_deref()), (ids.trace_id.as_str(), Some(ids.span_id.as_str())));

        let spawned = scope.run(async { tokio::spawn(propagate(async { child_ids() })).await.unwrap() }).await;
        assert_eq!(spawned.parent_id.as_deref(), Some(ids.span_id.as_str()));

        let outside = child_ids();
        assert_ne!(outside.trace_id, ids.trace_id);
        assert_eq!(outside.parent_id, None);
    }

    #[test]
    fn the_window_s_traceparent_is_read_strictly() {
        let ctx = parse_traceparent("00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01").unwrap();
        assert_eq!(ids(ctx, None).trace_id, "0af7651916cd43dd8448eb211c80319c");
        // A later version may add fields after the flags.
        assert!(parse_traceparent("01-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01-what-comes-next").is_some());
        for bad in [
            "",
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331",
            "00-00000000000000000000000000000000-b7ad6b7169203331-01",
            "00-0af7651916cd43dd8448eb211c80319c-0000000000000000-01",
            "ff-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
            "00-0af7651916cd43dd8448eb211c80319z-b7ad6b7169203331-01",
            "00-0AF7651916CD43DD8448EB211C80319C-B7AD6B7169203331-01",
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01-extra",
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b716920333-01",
        ] {
            assert!(parse_traceparent(bad).is_none(), "{bad}");
        }
        assert_eq!(trace_id_of("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").as_deref(), Some("4bf92f3577b34da6a3ce929d0e0e4736"));
        assert_eq!(trace_id_of("00-4bf92f3577b34da6a3ce929d0e0e4736"), None);
    }

    /// A Docker client's request continues the client's trace when it sends a valid `traceparent`.
    #[tokio::test]
    async fn a_request_with_a_traceparent_continues_the_callers_trace() {
        let scope = Scope::continuing(Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"));
        let ids = scope.ids();
        assert_eq!((ids.trace_id.as_str(), ids.parent_id.as_deref()), ("4bf92f3577b34da6a3ce929d0e0e4736", Some("00f067aa0ba902b7")));
        assert_ne!(ids.span_id, "00f067aa0ba902b7", "the request is a span of its own");
        let child = scope.run(async { child_ids() }).await;
        assert_eq!((child.trace_id.as_str(), child.parent_id.as_deref()), ("4bf92f3577b34da6a3ce929d0e0e4736", Some(ids.span_id.as_str())));
        for own in [None, Some("garbage"), Some("00-4BF92F3577B34DA6A3CE929D0E0E4736-00F067AA0BA902B7-01")] {
            let ids = Scope::continuing(own).ids();
            assert!(ids.trace_id != "4bf92f3577b34da6a3ce929d0e0e4736" && ids.parent_id.is_none(), "{own:?} starts a trace of its own");
        }
    }

    /// `work` sits between whoever asked and the calls it makes, and records its failure.
    #[tokio::test]
    async fn a_step_is_a_span_between_its_caller_and_its_own_calls() {
        let scope = Scope::begin();
        let caller = scope.ids();
        let operation = format!("probe.step.{}", caller.span_id);
        let inner = std::sync::Mutex::new(None);
        let out = scope
            .run(work(&operation, "x", async {
                *inner.lock().unwrap() = Some(child_ids());
                Err::<(), _>("broke")
            }))
            .await;
        assert!(out.is_err());
        let failed = since(0).into_iter().rev().find(|c| c.operation == operation).expect("recorded");
        assert_eq!((failed.outcome, failed.error.as_deref()), (Outcome::Error, Some("broke")));
        let ids = failed.trace.expect("ids");
        assert_eq!((ids.trace_id.as_str(), ids.parent_id.as_deref()), (caller.trace_id.as_str(), Some(caller.span_id.as_str())));
        assert_eq!(inner.lock().unwrap().take().unwrap().parent_id.as_deref(), Some(ids.span_id.as_str()));

        let plain = format!("probe.plain.{}", caller.span_id);
        scope.run(step(&plain, "", async {})).await;
        assert_eq!(since(0).into_iter().rev().find(|c| c.operation == plain).expect("recorded").outcome, Outcome::Ok);
    }

    /// Work Quayside does on its own, such as sampling for metrics export, shows in the call log
    /// marked as background, where Diagnostics and `e2e/perf.mjs` count it; the window's own calls
    /// aren't marked. A warning in the background is a background call too.
    #[tokio::test]
    async fn calls_made_in_the_background_are_logged_and_marked() {
        let tag = random_u64();
        let probe = |operation: String| Call {
            id: 0,
            at: now_ms(),
            kind: CallKind::Command,
            detail: format!("docker {operation}"),
            operation,
            duration_ms: 12,
            outcome: Outcome::Ok,
            status: Some("0".into()),
            error: None,
            output: None,
            trace: None,
            background: false,
        };
        let (quiet, plain, warned) = (format!("probe.background.{tag}"), format!("probe.foreground.{tag}"), format!("probe.warned.{tag}"));
        quietly(async {
            record(probe(quiet.clone()));
            warn(&warned, "settings.json", "unreadable");
        })
        .await;
        record(probe(plain.clone()));
        let logged =
            |operation: &str| since(0).into_iter().rev().find(|c| c.operation == operation).unwrap_or_else(|| panic!("{operation} isn't in the call log"));
        let (quiet, plain, warned) = (logged(&quiet), logged(&plain), logged(&warned));
        assert!(quiet.background && warned.background && !plain.background);
        assert!(serde_json::to_string(&quiet).unwrap().contains(r#""background":true"#));
        assert!(!serde_json::to_string(&plain).unwrap().contains("background"), "only background calls say so");
    }
    /// What `#[telemetry::command]` does with a command's body: calls it makes are the window's call's children.
    #[tokio::test]
    async fn a_command_s_work_nests_under_the_window_s_call() {
        let window = parse_traceparent("00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01").unwrap();
        // The command's own span sits between the window's call and its work.
        let child = Caller(Some(window))
            .run_plain("probe", async {
                tokio::task::yield_now().await;
                child_ids()
            })
            .await;
        assert_eq!(child.trace_id, "0af7651916cd43dd8448eb211c80319c");
        assert!(child.parent_id.as_deref().is_some_and(|p| p != "b7ad6b7169203331"), "{child:?}");
        let sync = Caller(Some(window)).sync_plain("probe", child_ids);
        assert_eq!(sync.trace_id, "0af7651916cd43dd8448eb211c80319c");
        // A polling command gets no span of its own; its work is the window's call's child directly.
        assert_eq!(Caller(Some(window)).sync_plain("diagnostics_calls", child_ids).parent_id.as_deref(), Some("b7ad6b7169203331"));
        assert_eq!(Caller::default().sync_plain("diagnostics_calls", child_ids).parent_id, None);
    }

    /// Tauri spawns async commands itself, so only `#[telemetry::command]` carries the window's trace
    /// into them. A plain `#[tauri::command]` would quietly start a trace of its own.
    #[test]
    fn every_command_runs_inside_its_caller() {
        fn walk(dir: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.extend(
                        text.lines()
                            .enumerate()
                            .filter(|(_, l)| l.trim_start().starts_with("#[tauri::command"))
                            .map(|(i, _)| format!("{}:{}", path.display(), i + 1)),
                    );
                }
            }
        }
        let mut found = Vec::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.is_empty(), "use #[crate::telemetry::command] instead of #[tauri::command]: {found:?}");
    }

    /// The whole path, through Tauri's own IPC: a `traceparent` header on an invoke reaches the body
    /// of an async command Tauri spawned, and of a synchronous one.
    #[cfg(test)]
    mod ipc {
        use super::super::*;

        #[crate::telemetry::command]
        async fn probe_async() -> Result<Option<String>, String> {
            tokio::task::yield_now().await;
            Ok(Some(child_ids().trace_id))
        }

        #[crate::telemetry::command]
        fn probe_sync() -> Option<String> {
            Some(child_ids().trace_id)
        }

        #[crate::telemetry::command]
        async fn probe_large() -> Result<u8, String> {
            let held = [1u8; 256 * 1024];
            tokio::task::yield_now().await;
            Ok(held[held.len() - 1])
        }

        /// Tauri builds each command's future on the main thread, whose stack is 1 MB on Windows, so the
        /// future must stay small however much its body holds. 0.8.1's grew with its body and overflowed
        /// that stack as the window's first calls arrived.
        #[test]
        fn a_command_s_future_stays_small_however_much_its_body_holds() {
            let size = std::mem::size_of_val(&probe_large(Caller::default()));
            assert!(size < 1024, "the command's future is {size} bytes");
        }

        fn invoke(webview: &tauri::WebviewWindow<tauri::test::MockRuntime>, cmd: &str, traceparent: Option<&str>) -> Option<String> {
            let mut headers = tauri::http::HeaderMap::new();
            if let Some(t) = traceparent {
                headers.insert("traceparent", t.parse().unwrap());
            }
            let request = tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: if cfg!(any(windows, target_os = "android")) { "http://tauri.localhost" } else { "tauri://localhost" }.parse().unwrap(),
                body: tauri::ipc::InvokeBody::default(),
                headers,
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            };
            tauri::test::get_ipc_response(webview, request).unwrap().deserialize::<Option<String>>().unwrap()
        }

        #[test]
        fn a_traceparent_header_reaches_the_command_body() {
            let app = tauri::test::mock_builder()
                .invoke_handler(tauri::generate_handler![probe_async, probe_sync])
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .unwrap();
            let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
            let header = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
            assert_eq!(invoke(&webview, "probe_async", Some(header)).as_deref(), Some("0af7651916cd43dd8448eb211c80319c"));
            assert_eq!(invoke(&webview, "probe_sync", Some(header)).as_deref(), Some("0af7651916cd43dd8448eb211c80319c"));
            assert_ne!(
                invoke(&webview, "probe_async", None).as_deref(),
                Some("0af7651916cd43dd8448eb211c80319c"),
                "without the header a command starts its own trace"
            );
        }
    }

    #[test]
    fn operations_group_by_program_and_subcommands() {
        assert_eq!(operation(Path::new(&crate::engine::native(r"C:\bin\wslc.exe")), &s(&["container", "list", "--format", "json"])), "wslc container list");
        assert_eq!(operation(Path::new("docker"), &s(&["inspect", "--type", "container", "abc123"])), "docker inspect");
        assert_eq!(operation(Path::new("docker"), &s(&["logs", "web-1"])), "docker logs");
        assert_eq!(operation(Path::new("wsl.exe"), &s(&["-d", "Ubuntu", "--exec", "docker", "ps", "-a"])), "docker (WSL) ps");
        assert_eq!(operation(Path::new("podman"), &[]), "podman");
    }

    #[test]
    fn commands_mask_secrets_but_keep_the_shape() {
        let line = redact_command(
            Path::new("wslc.exe"),
            &s(&[
                "run",
                "-e",
                "API_KEY=abc",
                "-e",
                "MODE=prod",
                "--env=DB_PASSWORD=hunter2",
                "--password",
                "p4ss",
                "-e",
                "X=ghp_abcdef",
                "--label",
                "a b=c",
                "alpine",
            ]),
        );
        assert_eq!(line, "wslc.exe run -e API_KEY=•••• -e MODE=•••• --env=DB_PASSWORD=•••• --password •••• -e X=•••• --label \"a b=c\" alpine");
    }

    #[test]
    fn environment_values_and_embedded_credentials_are_masked() {
        let line = redact_command(
            Path::new("docker"),
            &s(&[
                "run",
                "--env",
                "AZURE_STORAGE_CONNECTION_STRING=DefaultEndpointsProtocol=https;AccountName=a;AccountKey=xyz==;EndpointSuffix=core.windows.net",
                "-e",
                "DATABASE_URL=postgres://u:pw@h/db",
                "--build-arg=NPM=abc",
                "-e",
                "HOME",
                "--label",
                "src=https://bob:s3cret@git.example/x",
                "--label",
                "c=Server=h;Password=hunter2;SharedAccessSignature=sv=1&sig=zz",
                "img",
            ]),
        );
        for leaked in ["xyz", "pw@", "abc", "s3cret", "hunter2", "sig=zz"] {
            assert!(!line.contains(leaked), "{leaked} leaked: {line}");
        }
        assert!(line.contains("AZURE_STORAGE_CONNECTION_STRING=••••") && line.contains("-e HOME"));
        assert!(line.contains("https://bob:••••@git.example/x") && line.contains("Server=h;Password=••••;"));
    }

    #[test]
    fn urls_mask_secret_query_values_and_credentials() {
        let url = reqwest::Url::parse("https://user:pw@ghcr.io/token?scope=repository:a/b:pull&access_token=xyz&page=2").unwrap();
        let clean = redact_url(&url);
        assert!(!clean.contains("xyz") && !clean.contains("pw@"));
        assert!(clean.contains("page=2") && clean.contains("access_token=%E2%80%A2"));
    }

    #[test]
    fn pruning_keeps_the_newest_days_within_the_size_cap() {
        let files: Vec<(PathBuf, u64)> = (1..=5).map(|d| (PathBuf::from(format!("quayside-2026-12-0{d}.jsonl")), 40)).collect();
        let names = |v: Vec<PathBuf>| v.into_iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(plan_prune(&files, 3, 1_000)), ["quayside-2026-12-01.jsonl", "quayside-2026-12-02.jsonl"]);
        assert_eq!(names(plan_prune(&files, 5, 100)), ["quayside-2026-12-01.jsonl", "quayside-2026-12-02.jsonl", "quayside-2026-12-03.jsonl"]);
        // Today's file stays even when it alone is over the cap.
        assert!(plan_prune(&files[4..], 7, 10).is_empty());
    }

    #[test]
    fn a_failed_command_keeps_its_exit_code_and_everything_it_printed() {
        let stderr = "WARNING: noise\nError response from daemon: pull access denied for shop/api\nrepository does not exist or may require 'docker login' with token ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let call = failed_call(CallKind::Command, Path::new("docker"), &s(&["pull", "shop/api"]), start(), Some(1), stderr, "");
        assert_eq!(call.outcome, Outcome::Error);
        assert_eq!(call.status.as_deref(), Some("1"));
        let output = call.output.expect("output kept");
        assert!(output.contains("pull access denied") && output.contains("docker login"), "{output}");
        assert!(!output.contains("ghp_abcdefghij"), "tokens are masked: {output}");

        let long = "x".repeat(MAX_OUTPUT * 2) + "\nthe real error";
        let kept = output_text(&long).expect("kept");
        assert!(kept.len() <= MAX_OUTPUT + "…".len() && kept.ends_with("the real error"));
        assert_eq!(output_text("  \n "), None);
    }

    #[test]
    fn the_buffer_is_bounded_and_read_incrementally() {
        let first = NEXT_ID.load(Ordering::Relaxed);
        for _ in 0..(CAPACITY + 5) {
            record(Call {
                id: 0,
                at: 0,
                kind: CallKind::Command,
                operation: "x".into(),
                detail: "x".into(),
                duration_ms: 1,
                outcome: Outcome::Ok,
                status: None,
                error: None,
                output: None,
                trace: None,
                background: false,
            });
        }
        assert!(since(0).len() <= CAPACITY);
        let tail = since(first + CAPACITY as u64);
        assert!(tail.iter().all(|c| c.id > first + CAPACITY as u64));
    }
}
