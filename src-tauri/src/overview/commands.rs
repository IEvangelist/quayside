//! The Engines page's commands: a glance at one engine, and one engine's images for a search.
//! Each names its engine: `engine` for one on this computer, or `remote` for a remote engine's id.

use tauri::State;

use super::{Glance, Tagged, Target};
use crate::{
    engine::{error::EngineResult, model::EngineKind},
    state::AppState,
};

/// One engine at a glance: its containers, what the running ones use, the room it takes and its
/// last change. The window asks for each running engine every 10 seconds while the Engines page
/// shows. It never starts an engine: a stopped or resting one says so instead.
#[crate::telemetry::command]
pub async fn overview_glance(state: State<'_, AppState>, engine: Option<EngineKind>, remote: Option<String>) -> EngineResult<Glance> {
    let target = Target::from_args(engine, remote)?;
    let (active, data) = (state.active_backend(), state.data_dir());
    super::glance(active.as_ref(), &data, &target).await
}

/// One engine's tagged images, for finding an image on every engine. Asked when a search starts.
#[crate::telemetry::command]
pub async fn overview_images(state: State<'_, AppState>, engine: Option<EngineKind>, remote: Option<String>) -> EngineResult<Vec<Tagged>> {
    let target = Target::from_args(engine, remote)?;
    let (active, data) = (state.active_backend(), state.data_dir());
    super::images(active.as_ref(), &data, &target).await
}
