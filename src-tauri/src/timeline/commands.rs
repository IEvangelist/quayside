//! The window's commands: read a timeline, how much the change timeline keeps, delete what it
//! kept, and the logs a minute either side of an entry. Reading and Logs Around This refuse while the
//! flag is off; deleting always works.

use serde::Serialize;
use tauri::State;

use super::{
    Subject, compose, now_ms, recording,
    store::{self, Period, Query, Store, Usage},
    writer,
};
use crate::{
    engine::{
        Backend, QUERY_TIMEOUT, cli, compose as compose_file,
        error::{EngineError, EngineResult},
        model::EngineKind,
        parse::{split_log_timestamp, strip_ansi},
    },
    features::FeatureId,
    state::AppState,
};

/// A page of a timeline, and when recording was on.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TimelinePage {
    pub entries: Vec<super::Entry>,
    pub more: bool,
    pub bytes: u64,
    pub periods: Vec<Period>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TimelineStatus {
    pub on: bool,
    pub bytes: u64,
    /// Apps and containers with a timeline.
    pub files: usize,
    pub periods: Vec<Period>,
}

/// A container's logs a minute either side of a moment.
#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct LogWindow {
    pub from: i64,
    pub to: i64,
    pub lines: Vec<LogLine>,
    /// Lines left out at either end, past the cap.
    pub cut: usize,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub at: Option<i64>,
    pub text: String,
    pub stderr: bool,
}

/// Lines the window around a moment keeps, nearest the moment first.
const MAX_LOG_LINES: usize = 2_000;
/// Either side of the moment.
const LOG_SPAN_MS: i64 = 60_000;
/// Entries one read returns at most.
const MAX_PAGE: u32 = 1_000;

fn refuse_off() -> EngineResult<()> {
    if recording() { Ok(()) } else { Err(EngineError::InvalidInput(crate::features::refusal(FeatureId::ChangeTimeline))) }
}

/// A subject's name, checked: the webview isn't trusted.
fn checked(subject: Subject) -> EngineResult<Subject> {
    let name = subject.name();
    if name.trim().is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("That isn't an app or container name Quayside knows.".into()));
    }
    Ok(subject)
}

fn root() -> EngineResult<std::path::PathBuf> {
    writer::root().ok_or_else(|| EngineError::Io("The change timeline isn't ready yet.".into()))
}

fn joined<T>(result: Result<EngineResult<T>, tokio::task::JoinError>) -> EngineResult<T> {
    result.map_err(|e| EngineError::Io(format!("Quayside couldn't read the change timeline: {e}")))?
}

/// A page of an app's or container's timeline, newest first. With an app's compose file, a change
/// to it since Quayside last read it is recorded first, so the page includes it.
#[crate::telemetry::command]
pub async fn timeline_list(engine: EngineKind, subject: Subject, before: Option<i64>, limit: Option<u32>, file: Option<String>) -> EngineResult<TimelinePage> {
    list(engine, subject, before, limit, file).await
}

/// What `timeline_list` reads, for `quayside timeline` too.
pub async fn list(engine: EngineKind, subject: Subject, before: Option<i64>, limit: Option<u32>, file: Option<String>) -> EngineResult<TimelinePage> {
    refuse_off()?;
    let subject = checked(subject)?;
    let root = root()?;
    let limit = limit.unwrap_or(200).clamp(1, MAX_PAGE) as usize;
    let task = tokio::task::spawn_blocking(move || {
        if let (Subject::App(app), Some(file)) = (&subject, file) {
            notice_compose(engine, app, &file);
        }
        let store = Store::new(root);
        let page = store::read(&store.path(engine, &subject), &Query { before, after: None, limit }, now_ms())
            .map_err(|e| EngineError::Io(format!("Quayside couldn't read the change timeline: {e}")))?;
        Ok(TimelinePage { entries: page.entries, more: page.more, bytes: page.bytes, periods: store.state().periods })
    });
    joined(task.await)
}

/// Reads an app's compose file and records a change to it, when the file is that app's. Waits for
/// the writer, so a read right after sees the entry.
fn notice_compose(engine: EngineKind, app: &str, file: &str) {
    let Ok(project) = compose_file::load(std::path::Path::new(file)) else { return };
    if project.name != app {
        return;
    }
    let modified = compose::modified(std::path::Path::new(&project.file));
    let (app, file, source) = (app.to_string(), project.file, project.source);
    writer::wait(move |store| {
        if let Some(entry) = compose::seen_in(store, engine, &app, &file, &source, modified, now_ms()) {
            writer::append(engine, vec![Subject::App(app)], entry);
        }
    });
    // The append above is queued behind this; wait for it too.
    writer::wait(|_| ());
}

fn status_of(store: &Store) -> TimelineStatus {
    let Usage { bytes, files } = store.usage();
    TimelineStatus { on: recording(), bytes, files, periods: store.state().periods }
}

/// Whether the change timeline records, how much it keeps, and when it was on. Works while it's off,
/// so turning it off can offer to delete what it kept.
#[crate::telemetry::command]
pub async fn timeline_status() -> EngineResult<TimelineStatus> {
    let root = root()?;
    joined(tokio::task::spawn_blocking(move || Ok(status_of(&Store::new(root)))).await)
}

/// Deletes what the change timeline kept: everything, or one app's or container's.
#[crate::telemetry::command]
pub async fn timeline_clear(engine: Option<EngineKind>, subject: Option<Subject>) -> EngineResult<TimelineStatus> {
    let target = match (engine, subject) {
        (Some(engine), Some(subject)) => Some((engine, checked(subject)?)),
        (None, None) => None,
        _ => return Err(EngineError::InvalidInput("Say which engine's app or container to clear, or neither to clear everything.".into())),
    };
    root()?;
    let what = match &target {
        Some((_, subject)) => format!("Clear the change timeline of {}", subject.name()),
        None => "Delete the change timeline".to_string(),
    };
    let task = tokio::task::spawn_blocking(move || {
        let cleared = writer::wait(move |store| {
            let freed = match &target {
                Some((engine, subject)) => store.clear(*engine, subject),
                None => store.clear_all(),
            };
            if target.is_none() && recording() {
                store.mark(true, now_ms());
            }
            freed.map(|_| status_of(store))
        });
        match cleared {
            Some(Ok(status)) => Ok(status),
            Some(Err(e)) => Err(EngineError::Io(format!("Quayside couldn't delete the change timeline: {e}"))),
            None => Err(EngineError::Io("Quayside couldn't delete the change timeline in time. Try again.".into())),
        }
    });
    let result = joined(task.await);
    crate::telemetry::outcome("timeline.cleared", what, &[], &result);
    result
}

/// A container's logs a minute either side of `at`, for Logs Around This.
#[crate::telemetry::command]
pub async fn timeline_logs(state: State<'_, AppState>, engine: EngineKind, container: String, at: i64) -> EngineResult<LogWindow> {
    refuse_off()?;
    let id = cli::operand(&container, "container")?;
    if at <= 0 {
        return Err(EngineError::InvalidInput("That moment isn't a time.".into()));
    }
    read_window(&state.backend_for(engine)?, &id, at).await
}

/// Reads a container's logs a minute either side of `at`. Engines that take `--since` and `--until`
/// send only that stretch; the lines are filtered by their own times either way.
async fn read_window(backend: &Backend, id: &str, at: i64) -> EngineResult<LogWindow> {
    let (from, to) = (at - LOG_SPAN_MS, at + LOG_SPAN_MS);
    let seconds = |ms: i64| ms.div_euclid(1000).to_string();
    let args = backend.argv(vec![
        "logs".into(),
        "--timestamps".into(),
        "--since".into(),
        seconds(from),
        "--until".into(),
        seconds(to + 999),
        "--tail".into(),
        "10000".into(),
        id.to_string(),
    ]);
    let out = cli::capture(&backend.exe, &args, QUERY_TIMEOUT).await?;
    if !out.success && out.stdout.trim().is_empty() {
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    Ok(window(&out.stdout, &out.stderr, at, from, to))
}

/// A container's lines from a minute either side of `at`, the `max` nearest the moment, each with
/// its time: what Diagnose From Here sends the assistant.
pub async fn logs_around(backend: &Backend, id: &str, at: i64, max: usize) -> Vec<String> {
    let Ok(id) = cli::operand(id, "container") else { return Vec::new() };
    let Ok(window) = read_window(backend, &id, at).await else { return Vec::new() };
    let lines = window.lines;
    let moment = lines.partition_point(|l| l.at.unwrap_or(at) < at);
    let start = moment.saturating_sub(max / 2).min(lines.len().saturating_sub(max));
    lines.iter().skip(start).take(max).map(|l| format!("{} {}", l.at.map(store::clock).unwrap_or_default(), l.text).trim_start().to_string()).collect()
}

/// The lines between `from` and `to`, in time order, at most [`MAX_LOG_LINES`] of them, keeping the
/// ones nearest `at`. Lines without a time stay where they fell.
pub(super) fn window(stdout: &str, stderr: &str, at: i64, from: i64, to: i64) -> LogWindow {
    let parse = |text: &str, stderr: bool| -> Vec<LogLine> {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|raw| {
                let (stamp, rest) = split_log_timestamp(&strip_ansi(raw));
                let at = stamp
                    .and_then(|s| time::OffsetDateTime::parse(&s, &time::format_description::well_known::Rfc3339).ok())
                    .map(|t| (t.unix_timestamp_nanos() / 1_000_000) as i64);
                LogLine { at, text: rest, stderr }
            })
            .collect()
    };
    let mut lines: Vec<LogLine> = parse(stdout, false).into_iter().chain(parse(stderr, true)).filter(|l| l.at.is_none_or(|t| t >= from && t <= to)).collect();
    lines.sort_by_key(|l| l.at.unwrap_or(at));
    let cut = lines.len().saturating_sub(MAX_LOG_LINES);
    if cut > 0 {
        // Keep the lines nearest the moment: centered on it, as far as the ends allow.
        let moment = lines.partition_point(|l| l.at.unwrap_or(at) < at);
        let start = moment.saturating_sub(MAX_LOG_LINES / 2).min(lines.len() - MAX_LOG_LINES);
        lines = lines.drain(start..start + MAX_LOG_LINES).collect();
    }
    LogWindow { from, to, lines, cut }
}
