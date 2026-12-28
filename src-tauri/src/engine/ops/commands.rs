//! The window's commands for rename, duplicate, commit and export. Duplicate, commit and export run
//! as jobs: Activity shows them and Cancel stops them.

use tauri::{State, ipc::Channel};

use super::{CommitSpec, DuplicatePlan, DuplicateRequest, ExportProgress, export, export_path};
use crate::{
    engine::{error::EngineResult, model::EngineKind},
    state::AppState,
    telemetry,
    timeline::{self, Actor, Expect, Target},
};

#[crate::telemetry::command]
pub async fn container_rename(state: State<'_, AppState>, engine: EngineKind, id: String, name: String) -> EngineResult<()> {
    let result = state.backend_for(engine)?.rename_as(&id, &name, Actor::You).await;
    telemetry::outcome("container.renamed", format_args!("Rename {id} to {name}"), &[("container.id", id.clone()), ("container.name", name.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn container_duplicate_plan(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<DuplicatePlan> {
    state.backend_for(engine)?.duplicate_plan(&id).await
}

/// Makes the copy, sending what it's doing (copying a volume, creating, starting) as lines.
#[crate::telemetry::command]
pub async fn container_duplicate(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    request: DuplicateRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    // The copy's create and start are yours on the change timeline.
    let acting = timeline::acting(engine, Target::container("", Some(&request.name)), Expect::Create, Actor::You);
    let result = backend.duplicate(&id, &request, &token, &mut log).await;
    if let Err(e) = &result {
        timeline::action_failed(engine, &id, None, "duplicate", e, Actor::You);
    }
    drop(acting);
    state.finish_job(&job_id);
    telemetry::outcome(
        "container.duplicated",
        format_args!("Duplicate {id} as {}", request.name),
        &[("container.id", id.clone()), ("container.name", request.name.clone())],
        &result,
    );
    result
}

/// Returns the new image's ID, sending what the engine prints as lines.
#[crate::telemetry::command]
pub async fn container_commit(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    spec: CommitSpec,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.commit_as(&id, &spec, token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome(
        "container.committed",
        format_args!("Commit {id} to {}", spec.reference),
        &[("container.id", id.clone()), ("image.reference", spec.reference.clone())],
        &result,
    );
    result
}

/// Writes the container's files to `path` as a tar and returns its size, sending progress every 100 ms.
#[crate::telemetry::command]
pub async fn container_export(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    path: String,
    job_id: String,
    on_progress: Channel<ExportProgress>,
) -> EngineResult<u64> {
    let path = export_path(&path)?;
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut send = |progress: ExportProgress| drop(on_progress.send(progress));
    let result = export::export(&backend, &id, &path, &token, &mut send).await;
    state.finish_job(&job_id);
    telemetry::outcome("container.exported", format_args!("Export {id}"), &[("container.id", id.clone())], &result);
    result
}
