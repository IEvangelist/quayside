//! Test sessions (the Tests page, docs/specs/w2-testcontainers.md): what Testcontainers does
//! through Quayside's Docker API endpoint, one session per test run.
//!
//! - The proxy's hook (`hook`) reads each request's headers and method, and the small JSON answers
//!   that say which containers a session made, from which images, on which ports. Bodies pass
//!   through untouched, and nothing is read while recording is off (Settings > Test sessions).
//! - The engine's event stream, which Quayside already follows (`streams::watch_events`), says when
//!   each of those containers started, became healthy, exited and went, Ryuk's removals included.
//! - A session ends when its Ryuk leaves, or, without Ryuk, when its test process exits. A session
//!   Quayside can't watch either way is checked with one container list once it goes quiet.
//! - Keep Containers and Stable Ports (`keep`, `ports`) are the Labs flag `testcontainers-control`.
//!
//! Everything lives in [`RECORDER`], saved to `testcontainers.json` off the request path (`store`).

mod client;
pub mod commands;
pub mod hook;
mod keep;
pub mod model;
mod ports;
mod recorder;
mod store;

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    path::Path,
    sync::{LazyLock, OnceLock},
    time::Duration,
};

use tauri::{AppHandle, Listener, Manager};

pub use client::peer_pid;
pub use hook::{Client, seen};
pub use recorder::{Recorder, SessionDetail, SessionView, TestsView};

use crate::{
    engine::{
        ObjectType,
        model::{EngineEvent, EngineKind},
    },
    features::FeatureId,
    state::AppState,
};

/// Sent to the window when sessions change, so an open Tests page reads them again.
pub const EVENT: &str = "tests://changed";
pub const FILE: &str = "testcontainers.json";
/// Sessions kept, newest first.
pub const MAX_SESSIONS: usize = 50;
/// How often Quayside looks for sessions whose tests are done, while any run.
const TICK: Duration = Duration::from_secs(5);

pub static RECORDER: LazyLock<Recorder> = LazyLock::new(Recorder::default);

static APP: OnceLock<AppHandle> = OnceLock::new();
static TICKER: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// A session started: the ticker wakes to watch it.
pub(crate) fn wake_ticker() {
    TICKER.notify_one();
}

/// Lets a kept session's held removals go, or every session's, from the window, the command line
/// or an agent; says how many went.
pub fn release(session: Option<&str>) -> usize {
    let released = RECORDER.release(session);
    let what = match session {
        Some(id) => format!("Release test session {}", id.chars().take(12).collect::<String>()),
        None => "Release every test session".into(),
    };
    crate::telemetry::outcome("tests.released", what, &[("quayside.held", released.to_string())], &Ok::<(), crate::engine::error::EngineError>(()));
    released
}

/// Why a name matched no session, or more than one.
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Missing,
    /// That many sessions' IDs start with it.
    Ambiguous(usize),
}

/// The session someone means, for the command line and MCP: its ID or the start of it (4
/// characters or more), else the newest run in a folder by that name, one Keep Containers holds
/// first. `sessions` are newest first, as [`Recorder::view`] lists them.
pub fn find<'a>(sessions: &'a [SessionView], name: &str) -> Result<&'a SessionView, Lookup> {
    let name = name.trim();
    if let Some(s) = sessions.iter().find(|s| s.id.eq_ignore_ascii_case(name)) {
        return Ok(s);
    }
    let in_folder: Vec<&SessionView> =
        sessions.iter().filter(|s| s.folder.as_deref().and_then(folder_name).is_some_and(|f| f.eq_ignore_ascii_case(name))).collect();
    if let Some(newest) = in_folder.first() {
        return Ok(in_folder.iter().find(|s| s.held > 0 || s.ryuk_held).unwrap_or(newest));
    }
    let start = name.to_ascii_lowercase();
    let by_id: Vec<&SessionView> =
        if start.len() >= 4 { sessions.iter().filter(|s| s.id.to_ascii_lowercase().starts_with(&start)).collect() } else { Vec::new() };
    match by_id.as_slice() {
        [one] => Ok(one),
        [] => Err(Lookup::Missing),
        many => Err(Lookup::Ambiguous(many.len())),
    }
}

/// The last part of a folder, which names the project: `orders` for `C:\src\orders`.
pub fn folder_name(folder: &str) -> Option<&str> {
    folder.rsplit(['\\', '/']).find(|part| !part.is_empty())
}

/// A Testcontainers library's language as people write it: "Java", ".NET", "Node.js".
pub fn language(lang: Option<&str>) -> String {
    match lang {
        Some("java") => "Java".into(),
        Some("go") => "Go".into(),
        Some("dotnet") => ".NET".into(),
        Some("node") => "Node.js".into(),
        Some("python") => "Python".into(),
        Some("rust") => "Rust".into(),
        Some("ruby") => "Ruby".into(),
        Some(other) => other.chars().take(1).flat_map(char::to_uppercase).chain(other.chars().skip(1)).collect(),
        None => "Testcontainers".into(),
    }
}

/// What a session is called, as the Tests page names it: its folder, or its language and the
/// start of its ID.
pub fn title(s: &SessionView) -> String {
    match s.folder.as_deref().and_then(folder_name) {
        Some(name) => name.to_string(),
        None => format!("{} session {}", language(s.lang.as_deref()), s.id.chars().take(8).collect::<String>()),
    }
}

/// Loads `testcontainers.json`, follows the Labs flag and the engine in use, and starts the writer
/// and the ticker.
pub fn init(app: &AppHandle, data_dir: &Path) {
    let _ = APP.set(app.clone());
    let rec: &'static Recorder = &RECORDER;
    rec.load(store::load(&data_dir.join(FILE)));
    rec.set_labs(crate::features::enabled(FeatureId::TestcontainersControl));
    store::start(rec, data_dir.join(FILE), Some(app.clone()));
    let mut changes = crate::features::subscribe();
    tauri::async_runtime::spawn(async move {
        while changes.changed().await.is_ok() {
            RECORDER.set_labs(crate::features::enabled(FeatureId::TestcontainersControl));
        }
    });
    let handle = app.clone();
    app.listen_any(crate::state::EVENT_ACTIVE, move |_| follow_engine(&handle));
    follow_engine(app);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            if !RECORDER.any_running() {
                TICKER.notified().await;
                continue;
            }
            tokio::time::sleep(TICK).await;
            for (engine, sessions) in RECORDER.tick(now_ms()) {
                check(&handle, engine, sessions).await;
            }
        }
    });
}

/// Ryuk's port and stable ports are on 127.0.0.1 only while the engine runs on this computer.
fn follow_engine(app: &AppHandle) {
    let here = app.try_state::<AppState>().and_then(|s| s.active()).is_none_or(|a| a.remote.is_none());
    RECORDER.set_here(here);
}

/// Lets held removals go and closes stable ports and Ryuk connections, as Quayside exits.
pub fn shut_down() {
    RECORDER.set_keep_for_exit();
}

/// Asks the engine which of these sessions' containers are still there.
async fn check(app: &AppHandle, engine: EngineKind, sessions: Vec<String>) {
    let state = app.state::<AppState>();
    if state.active().is_none_or(|a| a.kind != engine) {
        return;
    }
    let Ok(backend) = state.backend_for(engine) else { return };
    if let Ok(list) = backend.containers().await {
        let present: HashSet<String> = list.into_iter().map(|c| c.id).collect();
        RECORDER.found(&sessions, &present, now_ms());
    }
}

/// Checks every running session on `engine` now, for the Tests page as it opens and Check Again.
pub async fn check_all(app: &AppHandle, engine: EngineKind) {
    let sessions: Vec<String> = RECORDER.view(now_ms()).sessions.into_iter().filter(|s| s.ended.is_none() && s.engine == Some(engine)).map(|s| s.id).collect();
    if !sessions.is_empty() {
        check(app, engine, sessions).await;
    }
}

/// Removes containers whose removal Keep Containers held back after the tests stopped waiting, and
/// what Remove Leftovers names.
pub(crate) fn remove_containers(rec: &'static Recorder, list: Vec<(Option<EngineKind>, String)>) {
    let Some(app) = APP.get().cloned() else { return };
    tauri::async_runtime::spawn(crate::telemetry::propagate(async move {
        let state = app.state::<AppState>();
        for (engine, id) in list {
            let Some(engine) = engine.or_else(|| state.active().map(|a| a.kind)) else { continue };
            let Ok(backend) = state.backend_for(engine) else { continue };
            match backend.remove(ObjectType::Container, &id, true).await {
                Ok(()) => rec.removed(&id, Some(model::RemovedBy::Quayside), now_ms()),
                Err(e) => {
                    let short: String = id.chars().take(12).collect();
                    crate::telemetry::warn("Test sessions · remove", &short, &e.to_string());
                }
            }
        }
    }));
}

/// Engine events about a session's containers: started, healthy, exited, gone.
pub fn on_engine_event(event: &EngineEvent) {
    if event.object_type != "container" || !RECORDER.recording() || !RECORDER.has_containers() {
        return;
    }
    let Some(id) = RECORDER.resolve(&event.id) else { return };
    let at = event.details.time_ms.or(event.time.map(|s| s * 1000)).unwrap_or_else(now_ms);
    let rec: &'static Recorder = &RECORDER;
    match event.action.as_str() {
        "start" => rec.started(&id, at),
        "die" => rec.exited(&id, event.details.exit_code, at),
        "destroy" => rec.removed(&id, None, at),
        action if action.starts_with("health_status") && event.details.health.as_deref() == Some("healthy") => rec.healthy(&id, at),
        _ => {}
    }
}

impl Recorder {
    /// As Quayside exits: held requests go on to the engine, and Ryuk and stable ports are let go.
    fn set_keep_for_exit(&'static self) {
        self.release(None);
        self.set_labs(false);
    }
}
