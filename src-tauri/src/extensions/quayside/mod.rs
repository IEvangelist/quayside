//! Quayside's own extensions (website/content/docs/extension-api.md), behind the
//! `quayside-extensions` Labs flag. An extension is a folder with `quayside-extension.json`: its
//! UI, the permissions it asks for, and what it adds (pages, tabs on container, image and app
//! pages, palette commands and tools for agents).
//!
//! - It's installed from a folder in dev mode (served from there, and read again when it
//!   changes) or from an image labeled `dev.quayside.extension`, after the user reviews what it
//!   asks for (`install`), and again when an update asks for more.
//! - Its UI is served on `http://<id>.localhost:<port>` (`server`), one origin per extension, on
//!   127.0.0.1 and [::1]. Its page reaches Quayside only through `postMessage` to the window, which
//!   hands each call to `qext_call`: the bridge (`bridge`) checks the call's origin and the
//!   permission its method needs, and records it in the call log.
//! - Its tools are a toolset of their own for agents (`mcp::tools::extensions`), run in its page.
//! - A backend, when it has one, runs with Docker Compose as Docker extensions' do (`backend`).

mod backend;
pub mod bridge;
mod dev;
pub mod fetch;
pub mod install;
#[cfg(test)]
mod live;
pub mod manifest;
pub mod registry;
pub mod server;
pub mod tools;

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use self::{
    manifest::Problem,
    registry::{Installed, Source},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    features::FeatureId,
    state::AppState,
};

/// Sent to the window when an extension is installed, removed, turned on or off, or its dev
/// folder's manifest changes.
pub const EVENT_CHANGED: &str = "qext://changed";
/// Sent to the window when a dev folder's files change, so its frames load them again.
pub const EVENT_RELOAD: &str = "qext://reload";

static DATA: OnceLock<PathBuf> = OnceLock::new();

/// Whether Quayside extensions run now.
pub fn enabled() -> bool {
    crate::features::enabled(FeatureId::QuaysideExtensions)
}

/// The data folder, for the MCP server and the command line, which have no `AppState`.
pub fn data_dir() -> Option<PathBuf> {
    DATA.get().cloned().or_else(crate::home::dir)
}

/// What the window and the command line say while the flag is off.
pub fn off() -> EngineError {
    EngineError::Unsupported("Quayside extensions are off. Turn them on in Settings > Labs.".into())
}

fn check_on() -> EngineResult<()> {
    if enabled() { Ok(()) } else { Err(off()) }
}

/// Starts watching dev folders while the flag is on.
pub fn init(app: &AppHandle, data_dir: &Path) {
    let _ = DATA.set(data_dir.to_path_buf());
    dev::init(app, data_dir);
}

/// Tells the window something about extensions changed.
pub fn tell(app: &AppHandle) {
    let _ = app.emit(EVENT_CHANGED, ());
}

pub fn now_ms() -> u64 {
    crate::engine::build::now_ms()
}

/// An installed extension as the window and the command line show it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub installed: Installed,
    /// What's wrong with its folder's manifest now, in dev mode.
    pub problems: Vec<Problem>,
    /// What its pending update asks for beyond what it was granted.
    pub more: Vec<String>,
}

impl View {
    pub fn of(installed: Installed) -> View {
        let problems = registry::problems(installed.id());
        let more = installed.pending.as_ref().map(|p| installed.more(p)).unwrap_or_default();
        View { installed, problems, more }
    }
}

/// Every installed extension; none while the flag is off.
pub fn views(data_dir: &Path) -> Vec<View> {
    if !enabled() {
        return Vec::new();
    }
    registry::read(data_dir).extensions.into_iter().map(View::of).collect()
}

fn find(data_dir: &Path, id: &str) -> EngineResult<Installed> {
    registry::find(data_dir, id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {} is installed.", shown(id))))
}

/// An id as text a person reads: no control characters, not too long.
pub fn shown(id: &str) -> String {
    id.chars().filter(|c| !c.is_control()).take(40).collect()
}

async fn job<T, F, Fut>(state: &AppState, job_id: &str, on_output: Channel<String>, timeout: Duration, work: F) -> EngineResult<T>
where
    F: FnOnce(CancellationToken, Box<dyn FnMut(String) + Send>) -> Fut,
    Fut: std::future::Future<Output = EngineResult<T>>,
{
    let token = state.start_job(job_id)?;
    let log = Box::new(move |line: String| {
        let _ = on_output.send(line);
    });
    let result = tokio::time::timeout(timeout, work(token, log)).await.unwrap_or(Err(EngineError::Timeout(timeout.as_secs())));
    state.finish_job(job_id);
    result
}

/// The docker CLI against Quayside's Docker API, which an extension's backend runs with.
fn docker(app: &AppHandle, data_dir: &Path) -> EngineResult<crate::extensions::DockerCli> {
    crate::extensions::DockerCli::new(app, data_dir)
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub fn qext_list(state: State<'_, AppState>) -> Vec<View> {
    views(&state.data_dir())
}

/// Reads a folder's manifest and says what installing it would give it.
#[crate::telemetry::command]
pub async fn qext_prepare_folder(state: State<'_, AppState>, path: String) -> EngineResult<install::Prepared> {
    check_on()?;
    let data_dir = state.data_dir();
    tokio::task::spawn_blocking(move || install::prepare_folder(&data_dir, &path)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

/// Pulls an image, copies its extension out of it and says what installing it would give it, with
/// who signed the image.
#[crate::telemetry::command]
pub async fn qext_prepare_image(
    state: State<'_, AppState>,
    engine: EngineKind,
    image: String,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<install::Prepared> {
    check_on()?;
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, install::INSTALL_TIMEOUT, |token, mut log| async move {
        install::prepare_image(&backend, &data_dir, &image, &token, &mut log).await
    })
    .await
}

/// Installs what the user reviewed, and starts its backend when it has one.
#[crate::telemetry::command]
pub async fn qext_install(app: AppHandle, state: State<'_, AppState>, id: String, job_id: String, on_output: Channel<String>) -> EngineResult<View> {
    check_on()?;
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, install::INSTALL_TIMEOUT, |token, mut log| async move { install_reviewed(&app, &data_dir, &id, &token, &mut log).await })
        .await
}

/// `qext_install`, for the window and the command line.
pub(crate) async fn install_reviewed(
    app: &AppHandle,
    data_dir: &Path,
    id: &str,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<View> {
    let result = install::commit(data_dir, id, || docker(app, data_dir), token, log).await;
    crate::telemetry::outcome("extension.installed", "Install a Quayside extension", &[], &result);
    tell(app);
    result.map(View::of)
}

#[crate::telemetry::command]
pub fn qext_discard(state: State<'_, AppState>, id: String) -> EngineResult<()> {
    install::discard(&state.data_dir(), &id)
}

/// Stops its backend, deletes its copied files and its image, and forgets it. A dev folder stays.
#[crate::telemetry::command]
pub async fn qext_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    id: String,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    let data_dir = state.data_dir();
    let backend = engine.and_then(|e| state.backend_for(e).ok());
    job(
        &state,
        &job_id,
        on_output,
        ACTION_TIMEOUT * 3,
        |_token, mut log| async move { remove_installed(&app, &data_dir, backend.as_ref(), &id, &mut log).await },
    )
    .await
}

/// `qext_remove`, for the window and the command line.
pub(crate) async fn remove_installed(
    app: &AppHandle,
    data_dir: &Path,
    engine: Option<&Backend>,
    id: &str,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<()> {
    let result = install::remove(data_dir, id, || docker(app, data_dir), engine, log).await;
    crate::telemetry::outcome("extension.removed", "Remove a Quayside extension", &[], &result);
    tell(app);
    result
}

/// Turns an extension on or off: off, its pages, tabs, commands and tools go, and its backend stops.
#[crate::telemetry::command]
pub async fn qext_set_enabled(app: AppHandle, state: State<'_, AppState>, id: String, enabled: bool) -> EngineResult<View> {
    check_on()?;
    turn(&app, &state.data_dir(), &id, enabled).await
}

/// `qext_set_enabled`, for the window and the command line.
pub(crate) async fn turn(app: &AppHandle, data_dir: &Path, id: &str, enabled: bool) -> EngineResult<View> {
    let result = install::set_enabled(data_dir, id, enabled, || docker(app, data_dir)).await;
    tell(app);
    result.map(View::of)
}

/// What a dev folder's update asks for, to review before it gets it.
#[crate::telemetry::command]
pub fn qext_review(state: State<'_, AppState>, id: String) -> EngineResult<install::Review> {
    check_on()?;
    install::review_pending(&state.data_dir(), &id)
}

/// Grants what a reviewed update asks for, and applies it.
#[crate::telemetry::command]
pub fn qext_accept(app: AppHandle, state: State<'_, AppState>, id: String) -> EngineResult<View> {
    check_on()?;
    let result = install::accept(&state.data_dir(), &id);
    crate::telemetry::outcome("extension.updated", "Grant what an extension's update asks for", &[], &result);
    tell(&app);
    result.map(View::of)
}

/// Reads a dev folder again now, rather than waiting for it to change.
#[crate::telemetry::command]
pub async fn qext_reload(app: AppHandle, state: State<'_, AppState>, id: String) -> EngineResult<View> {
    check_on()?;
    let data_dir = state.data_dir();
    let ext = find(&data_dir, &id)?;
    if !ext.dev() {
        return Err(EngineError::InvalidInput(format!("{} wasn't installed from a folder, so there's nothing to read again.", ext.manifest.name)));
    }
    let id = ext.id().to_string();
    let dir = data_dir.clone();
    tokio::task::spawn_blocking(move || dev::reread(&dir, &id)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    dev::reloaded(&app, ext.id());
    find(&data_dir, ext.id()).map(View::of)
}

/// Where a frame for an extension's page or tab loads from, and the origin its messages come from.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub url: String,
    pub origin: String,
}

#[crate::telemetry::command]
pub async fn qext_frame(state: State<'_, AppState>, id: String, page: Option<String>, tab: Option<String>) -> EngineResult<Frame> {
    check_on()?;
    let data_dir = state.data_dir();
    let ext = find(&data_dir, &id)?;
    if !ext.enabled {
        return Err(EngineError::InvalidInput(format!("{} is turned off.", ext.manifest.name)));
    }
    let path = ext
        .manifest
        .frame_path(page.as_deref(), tab.as_deref())
        .ok_or_else(|| EngineError::InvalidInput(format!("{} has no such page.", ext.manifest.name)))?;
    let port = server::port(&data_dir).await?;
    Ok(Frame { url: server::url(ext.id(), port, path), origin: server::origin(ext.id(), port) })
}

#[crate::telemetry::command]
pub async fn qext_icon(state: State<'_, AppState>, id: String) -> EngineResult<Option<String>> {
    check_on()?;
    let data_dir = state.data_dir();
    let ext = find(&data_dir, &id)?;
    if ext.manifest.icon.is_none() {
        return Ok(None);
    }
    let port = server::port(&data_dir).await?;
    Ok(Some(server::url(ext.id(), port, server::ICON_PATH)))
}

/// A call an extension's page made, which the window passes on with the origin it came from.
#[crate::telemetry::command]
pub async fn qext_call(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    id: String,
    origin: String,
    method: String,
    params: Value,
) -> Result<Value, bridge::CallError> {
    let data_dir = state.data_dir();
    let backend = engine.map(|e| state.backend_for(e));
    bridge::handle(&app, &data_dir, backend, &id, &origin, &method, params).await
}

/// What the window does for an agent's call to an extension's tool, through its page.
pub(crate) fn run_tool(
    app: &AppHandle,
    call: crate::mcp::tools::extensions::ToolCall,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + '_>> {
    Box::pin(tools::run(app, call))
}

/// The folder a path names, as people read it: without Windows' `\\?\` prefix.
pub fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
}

/// Where an installed extension's files are, for the command line's output.
pub fn location(installed: &Installed) -> String {
    match &installed.source {
        Source::Folder { path } => path.clone(),
        Source::Image { image, .. } => image.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_without_the_long_path_prefix() {
        assert_eq!(display_path(Path::new(r"\\?\C:\Users\dev\hello")), r"C:\Users\dev\hello");
        assert_eq!(display_path(Path::new(r"\\?\UNC\server\share\hello")), r"\\server\share\hello");
        assert_eq!(display_path(Path::new("/home/dev/hello")), "/home/dev/hello");
    }

    #[test]
    fn views_say_what_an_update_asks_for() {
        let registry: registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let view = View::of(registry.get("hello").unwrap().clone());
        assert_eq!(view.more, ["containers:act"]);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["manifest"]["id"], "hello", "the installed fields sit at the top");
        assert_eq!(json["more"][0], "containers:act");
        assert_eq!(json["source"]["kind"], "folder");
    }
}
