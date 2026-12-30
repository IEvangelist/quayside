//! The Templates page's commands. Each one reads or acts on the active engine only, and the
//! catalog and records come from `templates.json` and the build, so a CLI can call the same functions.

use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    catalog, launch, newer, plan,
    records::{self, Secrets},
    views::{self, LaunchView, Revealed},
};
use crate::{
    engine::{error::EngineResult, model::EngineKind},
    state::AppState,
};

/// Every template, with whether it runs here.
#[crate::telemetry::command]
pub fn templates_catalog(engine: EngineKind) -> EngineResult<catalog::CatalogView> {
    catalog::view(engine)
}

/// Templates whose image has a newer tag of the same kind than the one Quayside tested. Answers
/// stand for six hours unless `force`. It reads registries, so the window calls it only when someone
/// asks or Settings > Images checks for updates on its own.
#[crate::telemetry::command]
pub async fn templates_newer_tags(force: bool) -> EngineResult<newer::NewerTags> {
    newer::check(force).await
}

/// What the Launch dialog starts from: a free name, free ports and what would download.
#[crate::telemetry::command]
pub async fn templates_plan(state: State<'_, AppState>, engine: EngineKind, template: String) -> EngineResult<plan::Plan> {
    let backend = state.backend_for(engine)?;
    let t = catalog::find(&template)?;
    plan::plan(&backend, &state.data_dir(), t).await
}

/// Launches a template as job `job_id` (`job_cancel` stops it), reporting each step on `on_event`.
#[crate::telemetry::command]
pub async fn templates_launch(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: launch::Request,
    job_id: String,
    on_event: Channel<launch::Event>,
) -> EngineResult<LaunchView> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let token = state.start_job(&job_id)?;
    let mut events = |event: launch::Event| {
        let _ = on_event.send(event);
    };
    let cx = launch::Context { backend: &backend, data_dir: &data_dir, secrets: &records::Keyring, token: &token, port_free: &plan::port_free };
    let result = launch::launch(&cx, &request, &mut events).await;
    state.finish_job(&job_id);
    let outcome = result?;
    Ok(views::launch_view(&outcome.launch, Some(outcome.ready)))
}

/// The launches Quayside remembers on an engine, with their secrets masked. Reads only its own records.
#[crate::telemetry::command]
pub fn templates_launches(state: State<'_, AppState>, engine: EngineKind) -> Vec<LaunchView> {
    records::load(&state.data_dir()).launches.iter().filter(|l| l.engine == engine).map(|l| views::launch_view(l, None)).collect()
}

/// A launch's values and connection strings in full, for Show and Copy.
#[crate::telemetry::command]
pub fn templates_reveal(state: State<'_, AppState>, engine: EngineKind, launch: String) -> EngineResult<Revealed> {
    let saved = records::load(&state.data_dir());
    let found = saved
        .launches
        .iter()
        .find(|l| l.id == launch && l.engine == engine)
        .ok_or_else(|| crate::engine::error::EngineError::InvalidInput("Quayside doesn't know that launch any more. Refresh the Templates page.".into()))?;
    let secrets = if found.secrets.is_empty() { Default::default() } else { records::Keyring.read(&found.id)? };
    views::reveal(found, &secrets)
}

/// Removes a launch's container or app (and its volumes when `delete_data`), and forgets it.
#[crate::telemetry::command]
pub async fn templates_remove(state: State<'_, AppState>, engine: EngineKind, launch: String, delete_data: bool) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let removed = launch::remove(&backend, &state.data_dir(), &records::Keyring, &launch, delete_data, &CancellationToken::new()).await;
    crate::telemetry::outcome("template.removed", format_args!("Remove launch {launch}"), &[("delete_data", delete_data.to_string())], &removed);
    removed.map(drop)
}
