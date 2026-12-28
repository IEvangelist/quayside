//! The window's commands for pods, Kubernetes YAML, Quadlet units, secrets, and checkpoint and
//! restore. Making a pod, playing YAML, installing a unit and CRIU run as jobs: Activity shows
//! them and Cancel stops what can stop.

use tauri::{State, ipc::Channel};

use super::{
    checkpoint::{CheckpointRequest, RestoreRequest},
    kube::{GenerateRequest, KubePlan, PlayRequest},
    pods::{Pod, PodAction, PodDetail, PodPlan, PodRequest},
    quadlet::{InstallRequest, QuadletList, QuadletStatus, UnitAction, UnitPreview},
    secrets::Secret,
};
use crate::{
    engine::{error::EngineResult, model::EngineKind},
    state::AppState,
    telemetry,
    timeline::Actor,
};

#[crate::telemetry::command]
pub async fn podman_pods(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Pod>> {
    state.backend_for(engine)?.pods().await
}

#[crate::telemetry::command]
pub async fn podman_pod(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<PodDetail> {
    state.backend_for(engine)?.pod(&name).await
}

#[crate::telemetry::command]
pub async fn podman_pod_action(state: State<'_, AppState>, engine: EngineKind, name: String, action: PodAction) -> EngineResult<()> {
    let result = state.backend_for(engine)?.pod_action_as(&name, action, Actor::You).await;
    telemetry::outcome(
        "pod.action",
        format_args!("{} pod {name}", action.verb()),
        &[("pod.name", name.clone()), ("pod.action", action.verb().into())],
        &result,
    );
    result
}

#[crate::telemetry::command]
pub async fn podman_pod_remove(state: State<'_, AppState>, engine: EngineKind, name: String, force: bool) -> EngineResult<()> {
    let result = state.backend_for(engine)?.pod_remove_as(&name, force, Actor::You).await;
    telemetry::outcome("pod.removed", format_args!("Remove pod {name}"), &[("pod.name", name.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn podman_pod_plan(state: State<'_, AppState>, engine: EngineKind, request: PodRequest) -> EngineResult<PodPlan> {
    state.backend_for(engine)?.pod_plan(&request).await
}

/// Makes the pod, sending each step as a line. Returns the pod's ID.
#[crate::telemetry::command]
pub async fn podman_pod_create(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: PodRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.pod_create_as(&request, &token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome(
        "pod.created",
        format_args!("Make pod {} from {} containers", request.name, request.containers.len()),
        &[("pod.name", request.name.clone())],
        &result,
    );
    result
}

#[crate::telemetry::command]
pub async fn podman_kube_plan(state: State<'_, AppState>, engine: EngineKind, yaml: String, replace: bool) -> EngineResult<KubePlan> {
    state.backend_for(engine)?.kube_plan(&yaml, replace).await
}

/// Plays Kubernetes YAML, sending what Podman prints as lines. Returns the pods it made.
#[crate::telemetry::command]
pub async fn podman_kube_play(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: PlayRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<Vec<String>> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let scratch = state.data_dir().join("tmp");
    let result = backend.kube_play_as(&request, &scratch, token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome("kube.played", format_args!("Play Kubernetes YAML"), &[("kube.replace", request.replace.to_string())], &result);
    result
}

#[crate::telemetry::command]
pub async fn podman_kube_generate(state: State<'_, AppState>, engine: EngineKind, request: GenerateRequest) -> EngineResult<String> {
    state.backend_for(engine)?.kube_generate(&request).await
}

/// Writes the YAML for containers or pods to a file, and returns its size.
#[crate::telemetry::command]
pub async fn podman_kube_save(state: State<'_, AppState>, engine: EngineKind, request: GenerateRequest, path: String) -> EngineResult<u64> {
    state.backend_for(engine)?.kube_save(&request, &path).await
}

/// A YAML file chosen to play, for the editor.
#[crate::telemetry::command]
pub async fn podman_kube_read(path: String) -> EngineResult<String> {
    super::kube::read_file(&path).await
}

#[crate::telemetry::command]
pub async fn podman_secrets(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Secret>> {
    state.backend_for(engine)?.secrets().await
}

/// Makes a secret. The value goes to Podman on stdin and nowhere else: not in the outcome, the
/// call log or an error.
#[crate::telemetry::command]
pub async fn podman_secret_create(state: State<'_, AppState>, engine: EngineKind, name: String, value: String) -> EngineResult<String> {
    let result = state.backend_for(engine)?.secret_create(&name, &value).await;
    drop(value);
    telemetry::outcome("secret.created", format_args!("Create secret {name}"), &[("secret.name", name.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn podman_secret_remove(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<()> {
    let result = state.backend_for(engine)?.secret_remove(&name).await;
    telemetry::outcome("secret.removed", format_args!("Remove secret {name}"), &[("secret.name", name.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn podman_quadlet_status(state: State<'_, AppState>, engine: EngineKind, fresh: Option<bool>) -> EngineResult<QuadletStatus> {
    state.backend_for(engine)?.quadlet_status(fresh.unwrap_or(false)).await
}

#[crate::telemetry::command]
pub async fn podman_quadlet_units(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<QuadletList> {
    state.backend_for(engine)?.quadlet_units().await
}

#[crate::telemetry::command]
pub async fn podman_quadlet_preview(state: State<'_, AppState>, engine: EngineKind, container: String, at_login: bool) -> EngineResult<UnitPreview> {
    state.backend_for(engine)?.quadlet_preview(&container, at_login).await
}

/// Writes a container's unit and, when asked, starts its service in the container's place.
#[crate::telemetry::command]
pub async fn podman_quadlet_install(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: InstallRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<UnitPreview> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.quadlet_install_as(&request, &token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome(
        "quadlet.installed",
        format_args!("Write a Quadlet unit for {}", request.container),
        &[("container.id", request.container.clone())],
        &result,
    );
    result
}

#[crate::telemetry::command]
pub async fn podman_quadlet_action(state: State<'_, AppState>, engine: EngineKind, file: String, action: UnitAction) -> EngineResult<()> {
    let result = state.backend_for(engine)?.quadlet_action_as(&file, action, Actor::You).await;
    telemetry::outcome("quadlet.action", format_args!("{action:?} {file}"), &[("quadlet.file", file.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn podman_quadlet_remove(state: State<'_, AppState>, engine: EngineKind, file: String) -> EngineResult<()> {
    let result = state.backend_for(engine)?.quadlet_remove_as(&file, Actor::You).await;
    telemetry::outcome("quadlet.removed", format_args!("Remove {file}"), &[("quadlet.file", file.clone())], &result);
    result
}

/// Checkpoints a container with CRIU, sending what Podman prints as lines.
#[crate::telemetry::command]
pub async fn podman_checkpoint(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    request: CheckpointRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.checkpoint_as(&id, &request, token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome("container.checkpointed", format_args!("Checkpoint {id}"), &[("container.id", id.clone())], &result);
    result
}

/// Restores a container from its checkpoint or an archive, and returns its ID.
#[crate::telemetry::command]
pub async fn podman_restore(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    request: RestoreRequest,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.restore_as(&id, &request, token, &mut log, Actor::You).await;
    state.finish_job(&job_id);
    telemetry::outcome("container.restored", format_args!("Restore {id}"), &[("container.id", id.clone())], &result);
    result
}
