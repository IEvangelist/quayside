use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State, ipc::Channel};

use crate::{
    engine::{
        self, ContainerAction, ObjectType, PruneTarget, RunSpec,
        error::{EngineError, EngineResult},
        model::*,
        parse::{apply_pull_line, strip_ansi},
    },
    state::{ActiveEngine, AppState, Failure, choose_engine},
    streams::{Signal, stream_lines},
    telemetry,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub(crate) engines: Vec<EngineInfo>,
    pub(crate) active: Option<ActiveEngine>,
    /// The engine in use answered before the others did, so `engines` holds only what's answered
    /// so far; `engines_found` answers with every engine once the rest have.
    pub(crate) detecting: bool,
}

async fn detect_all() -> Vec<engine::Detection> {
    engine::detect_here().await
}

/// Every engine this computer looks for, each detected on a task of its own, so startup can wait
/// for the one it uses while the others are still answering.
pub(crate) struct Detecting {
    order: Vec<EngineKind>,
    running: tokio::task::JoinSet<engine::Detection>,
    done: Vec<engine::Detection>,
}

impl Detecting {
    fn start() -> Self {
        Self::with(engine::looked_for_here(), engine::detect)
    }

    fn with<F>(order: Vec<EngineKind>, detect: impl Fn(EngineKind) -> F) -> Self
    where
        F: std::future::Future<Output = engine::Detection> + Send + 'static,
    {
        let mut running = tokio::task::JoinSet::new();
        for kind in &order {
            running.spawn(telemetry::propagate(detect(*kind)));
        }
        Self { order, running, done: Vec::new() }
    }

    /// `kind`'s detection, as soon as it has answered, whether or not the others have. None when
    /// this computer doesn't look for it.
    async fn of(&mut self, kind: EngineKind) -> Option<&mut engine::Detection> {
        while !self.done.iter().any(|d| d.kind == kind) {
            if let Ok(detection) = self.running.join_next().await? {
                self.done.push(detection);
            }
        }
        self.done.iter_mut().find(|d| d.kind == kind)
    }

    /// Every detection, once the last has answered, in the order engines are listed.
    async fn all(mut self) -> Vec<engine::Detection> {
        while let Some(joined) = self.running.join_next().await {
            if let Ok(detection) = joined {
                self.done.push(detection);
            }
        }
        let order = self.order;
        self.done.sort_by_key(|d| order.iter().position(|k| *k == d.kind));
        self.done
    }
}

/// Every engine from the last startup, once all have answered: the round it's from, and the list.
static FOUND: std::sync::LazyLock<tokio::sync::watch::Sender<(u64, Option<Vec<EngineInfo>>)>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new((0, None)));

/// Starts a round of looking for engines; what an earlier round finds after this is dropped.
fn next_round() -> u64 {
    let mut round = 0;
    FOUND.send_modify(|(r, list)| {
        *r += 1;
        *list = None;
        round = *r;
    });
    round
}

fn publish(round: u64, engines: Vec<EngineInfo>) {
    FOUND.send_if_modified(|(r, list)| {
        let current = *r == round;
        if current {
            *list = Some(engines);
        }
        current
    });
}

/// Every engine, once the round of looking that startup began has finished.
pub(crate) async fn found() -> Vec<EngineInfo> {
    let mut found = FOUND.subscribe();
    loop {
        if let Some(list) = found.borrow_and_update().1.clone() {
            return list;
        }
        if found.changed().await.is_err() {
            return Vec::new();
        }
    }
}

/// Marks each engine that failed when Quayside last used it, which detecting it can't tell.
fn remembered_failures(state: &AppState, detections: &mut [engine::Detection]) {
    for d in detections {
        if let Some(failure) = state.failure(d.kind) {
            mark_failed(d, &failure);
        }
    }
}

/// Whether a ready engine runs commands. An engine can answer `version` and `info` while every
/// real command fails, like a WSL Containers session that can't start.
async fn answers(backend: &engine::Backend) -> Result<(), String> {
    backend.containers().await.map(drop).map_err(|e| e.to_string())
}

/// Why an engine failed, with what on this PC stops it when that's known; that also becomes the reason.
pub async fn failure_of(reason: String) -> Failure {
    let blocker = crate::host::blocker_for(&reason).await;
    Failure { reason: blocker.as_ref().map(crate::host::Blocker::explain).unwrap_or(reason), blocker }
}

/// Shows a ready engine that failed when it was used as not responding, with the engine's error.
fn mark_failed(detection: &mut engine::Detection, failure: &Failure) {
    if let EngineState::Ready { version } = &detection.state {
        detection.state = EngineState::Unreachable { version: Some(version.clone()), reason: failure.reason.clone() };
    }
}

/// Each engine's info, with what stops a failed one.
fn infos(state: &AppState, detections: &[engine::Detection]) -> Vec<EngineInfo> {
    detections
        .iter()
        .map(|d| EngineInfo { blocker: state.failure(d.kind).and_then(|f| f.blocker).filter(|_| !d.state.is_ready()), ..d.info() })
        .collect()
}

/// Activates `detection` only if it runs commands; otherwise remembers why, and marks it.
async fn try_activate(app: &AppHandle, state: &AppState, detection: &mut engine::Detection) -> Result<ActiveEngine, String> {
    let backend = detection.backend().ok_or_else(|| "Not installed.".to_string())?;
    match answers(&backend).await {
        Ok(()) => {
            state.set_failure(detection.kind, None);
            Ok(state.activate(app, backend))
        }
        Err(reason) => {
            let failure = failure_of(reason).await;
            mark_failed(detection, &failure);
            state.set_failure(detection.kind, Some(failure.clone()));
            Err(failure.reason)
        }
    }
}

/// Detects the engines and activates the one to use. Only the engine in use, or the one chosen
/// last time, is waited for: once it answers, and runs commands, the window can show its
/// containers while the others are still being looked for (Docker Engine on Windows asks every
/// running WSL distro, which can take many seconds). `engines_found` has the full list then.
#[crate::telemetry::command]
pub async fn engines_bootstrap(app: AppHandle, state: State<'_, AppState>) -> EngineResult<Bootstrap> {
    let round = next_round();
    let mut detecting = Detecting::start();
    let early = match state.active() {
        // A window that opened again keeps the engine in use while it still answers.
        Some(a) if a.remote.is_some() => Some(a),
        Some(a) => detecting.of(a.kind).await.is_some_and(|d| usable(&state, d)).then_some(a),
        // A remote engine chosen last time comes back when it answers; a local one of the same kind
        // never stands in for it.
        None => match state.saved_remote() {
            Some(id) => engine::remote::commands::restore(&app, &state, &id).await,
            None => match state.saved_engine() {
                Some(kind) => match detecting.of(kind).await {
                    Some(d) => {
                        if usable(&state, d) {
                            try_activate(&app, &state, d).await.ok()
                        } else {
                            None
                        }
                    }
                    None => None,
                },
                None => None,
            },
        },
    };
    if let Some(active) = early {
        remembered_failures(&state, &mut detecting.done);
        let engines = infos(&state, &detecting.done);
        let app = app.clone();
        tauri::async_runtime::spawn(telemetry::propagate(async move {
            let mut detections = detecting.all().await;
            let state = app.state::<AppState>();
            remembered_failures(&state, &mut detections);
            publish(round, infos(&state, &detections));
        }));
        return Ok(Bootstrap { engines, active: Some(active), detecting: true });
    }
    // Nothing chosen answers: the welcome screen lists every engine, and the only one ready is used.
    let mut detections = detecting.all().await;
    remembered_failures(&state, &mut detections);
    let ready: Vec<EngineKind> = detections.iter().filter(|d| d.state.is_ready()).map(|d| d.kind).collect();
    let active = match state.active().filter(|a| a.remote.is_some() || ready.contains(&a.kind)) {
        Some(a) => Some(a),
        // Restored above, or not at all.
        None if state.saved_remote().is_some() => None,
        // A chosen engine that fails isn't swapped for another: the welcome screen says why.
        None => match choose_engine(state.saved_engine(), &ready).and_then(|kind| detections.iter_mut().find(|d| d.kind == kind)) {
            Some(d) => try_activate(&app, &state, d).await.ok(),
            None => None,
        },
    };
    let engines = infos(&state, &detections);
    publish(round, engines.clone());
    Ok(Bootstrap { engines, active, detecting: false })
}

/// Whether a detected engine can be used: ready, and not one that failed when Quayside last used it.
fn usable(state: &AppState, detection: &mut engine::Detection) -> bool {
    remembered_failures(state, std::slice::from_mut(detection));
    detection.state.is_ready()
}

/// Every engine, once the ones startup didn't wait for have answered (`Bootstrap::detecting`).
#[crate::telemetry::command]
pub async fn engines_found() -> EngineResult<Vec<EngineInfo>> {
    Ok(found().await)
}

/// Detects every engine again. An engine that failed when used is tried again, since this is
/// the user asking to check.
#[crate::telemetry::command]
pub async fn engines_detect(state: State<'_, AppState>) -> EngineResult<Vec<EngineInfo>> {
    let mut detections = detect_all().await;
    for d in &mut detections {
        if state.failure(d.kind).is_none() || !d.state.is_ready() {
            continue;
        }
        let Some(backend) = d.backend() else { continue };
        match answers(&backend).await {
            Ok(()) => state.set_failure(d.kind, None),
            Err(reason) => {
                let failure = failure_of(reason).await;
                mark_failed(d, &failure);
                state.set_failure(d.kind, Some(failure));
            }
        }
    }
    Ok(infos(&state, &detections))
}

#[crate::telemetry::command]
pub async fn engine_select(app: AppHandle, state: State<'_, AppState>, kind: EngineKind) -> EngineResult<ActiveEngine> {
    let mut detection = engine::detect(kind).await;
    let result = match &detection.state {
        EngineState::Ready { .. } => {
            try_activate(&app, &state, &mut detection).await.map_err(|detail| EngineError::NotReady { engine: kind.display_name().into(), detail })
        }
        other => Err(EngineError::NotReady { engine: kind.display_name().into(), detail: other.summary() }),
    };
    telemetry::outcome("engine.selected", format_args!("Use {}", kind.display_name()), &[("quayside.engine", kind.display_name().into())], &result);
    result
}

/// Starts a stopped engine or creates its machine. Only ever invoked from an explicit user action.
#[crate::telemetry::command]
pub async fn engine_prepare(state: State<'_, AppState>, kind: EngineKind, job_id: String, on_output: Channel<String>) -> EngineResult<EngineInfo> {
    let detection = engine::detect(kind).await;
    if kind == EngineKind::WindowsContainers {
        return prepare_windows(&state, detection, &job_id, &on_output).await;
    }
    let backend = detection.backend().ok_or_else(|| EngineError::NotReady { engine: kind.display_name().into(), detail: "Not installed.".into() })?;
    // Colima or a desktop app behind a Docker context on macOS, started with its own command.
    let starter = match &detection.state {
        EngineState::Stopped { machine, .. } if cfg!(target_os = "macos") && kind == EngineKind::Docker => engine::docker::Starter::from_label(machine),
        _ => None,
    };
    let (exe, args) = match (&detection.state, &starter) {
        (EngineState::Stopped { .. }, _) if kind == EngineKind::Apple => engine::apple::start_command()?,
        (EngineState::SetupRequired { .. }, _) if kind == EngineKind::Apple => {
            // Apple's containers need only Quayside's docker CLI, which drives them.
            let token = state.start_job(&job_id)?;
            let result = crate::dockertools::download_cli(&state.data_dir(), &token, &mut |line| {
                let _ = on_output.send(line);
            })
            .await;
            state.finish_job(&job_id);
            result?;
            return Ok(engine::detect(kind).await.info());
        }
        (EngineState::Stopped { .. }, Some(starter)) => starter.command()?,
        (EngineState::Stopped { machine, .. }, None) => {
            backend.before_start().await?;
            (backend.exe.clone(), backend.args_start(machine)?)
        }
        (EngineState::SetupRequired { .. }, _) => (backend.exe.clone(), backend.args_setup()?),
        (EngineState::Ready { .. }, _) => return Ok(detection.info()),
        _ => {
            return Err(EngineError::Unsupported(format!("{} can't be prepared from here.", kind.display_name())));
        }
    };
    let token = state.start_job(&job_id)?;
    // A started WSL distro stops again seconds after this command exits unless something holds it.
    backend.keep_alive();
    let mut result = stream_lines(&exe, &args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = strip_ansi(&text);
            if !line.trim().is_empty() {
                let _ = on_output.send(line);
            }
        }
    })
    .await;
    if result.is_ok()
        && let Some(starter) = starter.filter(|s| !s.returns_when_ready())
    {
        let _ = on_output.send(format!("Waiting for {} to start its engine…", starter.label()));
        result = wait_until_ready(kind, &token).await;
    }
    state.finish_job(&job_id);
    result?;
    Ok(engine::detect(kind).await.info())
}

/// Windows containers start with their service, which setup let this account start without an
/// administrator. Setting them up has a page of its own, since Windows asks for approval.
async fn prepare_windows(state: &AppState, detection: engine::Detection, job_id: &str, on_output: &Channel<String>) -> EngineResult<EngineInfo> {
    engine::windows::check_on()?;
    match &detection.state {
        EngineState::Ready { .. } => Ok(detection.info()),
        EngineState::Stopped { .. } => {
            let token = state.start_job(job_id)?;
            let _ = on_output.send(format!("Starting {}…", engine::windows::SERVICE_LABEL));
            let result = tokio::select! {
                started = engine::windows::start() => started,
                () = token.cancelled() => Err(EngineError::Cancelled),
            };
            state.finish_job(job_id);
            result?;
            Ok(engine::detect(EngineKind::WindowsContainers).await.info())
        }
        EngineState::SetupRequired { .. } => Err(engine::windows::setup::prepare_refusal()),
        other => Err(EngineError::NotReady { engine: EngineKind::WindowsContainers.display_name().into(), detail: other.summary() }),
    }
}

/// Polls until an engine a desktop app is starting answers, for up to three minutes.
async fn wait_until_ready(kind: EngineKind, token: &tokio_util::sync::CancellationToken) -> EngineResult<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    while std::time::Instant::now() < deadline {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if engine::detect(kind).await.state.is_ready() {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    Err(EngineError::NotReady { engine: kind.display_name().into(), detail: "It didn't answer within three minutes. Check the app, then try again.".into() })
}

/// Installed and released versions of every engine, with Quayside's advice. Releases are cached
/// for a day unless `refresh` is set.
#[crate::telemetry::command]
pub async fn engines_versions(state: State<'_, AppState>, refresh: bool) -> EngineResult<Vec<engine::versions::EngineVersions>> {
    let data_dir = state.data_dir();
    let mut checks = tokio::task::JoinSet::new();
    for (i, detection) in detect_all().await.into_iter().enumerate() {
        let data_dir = data_dir.clone();
        checks.spawn(async move { (i, engine::versions::versions(&data_dir, &detection, refresh).await) });
    }
    let mut versions = checks.join_all().await;
    versions.sort_by_key(|(i, _)| *i);
    Ok(versions.into_iter().map(|(_, v)| v).collect())
}

/// Installs or updates an engine. Only ever invoked from an explicit user action.
#[crate::telemetry::command]
pub async fn engine_install(
    state: State<'_, AppState>,
    kind: EngineKind,
    action: engine::versions::InstallAction,
    version: Option<String>,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<EngineInfo> {
    let detection = engine::detect(kind).await;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = engine::install::run(&state.data_dir(), &detection, action, version.as_deref(), &token, &mut log).await;
    state.finish_job(&job_id);
    result?;
    Ok(engine::detect(kind).await.info())
}

#[crate::telemetry::command]
pub async fn containers_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Container>> {
    let backend = state.backend_for(engine)?;
    let forwards = crate::engine::remote::ports::forwards().mark();
    let list = backend.containers().await;
    // Metrics export reads the window's list rather than asking the engine again.
    crate::otel::saw_containers(engine, list.as_deref());
    let list = list?;
    crate::timeline::saw(engine, &list);
    crate::energy::saw(&backend, &list);
    crate::domains::saw(engine, &list);
    crate::engine::remote::ports::saw(&backend, &list, forwards);
    Ok(list)
}

#[crate::telemetry::command]
pub async fn images_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Image>> {
    let images = state.backend_for(engine)?.images().await?;
    crate::otel::saw_images(engine, Some(&images));
    Ok(images)
}

/// The engine's volumes, each with the app that made it: from its labels, or where the engine kept
/// none, from its name and the apps Quayside remembers.
#[crate::telemetry::command]
pub async fn volumes_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Volume>> {
    let mut list = state.backend_for(engine)?.volumes().await?;
    crate::otel::saw_volumes(engine, Some(list.len()));
    let data = state.data_dir();
    engine::origin::fill_by_name(list.iter_mut().map(|v| (v.name.as_str(), &mut v.origin)), || crate::apps::remembered(&data, engine));
    Ok(list)
}

/// The engine's networks, each with the app that made it, as `volumes_list` reads it.
#[crate::telemetry::command]
pub async fn networks_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<Network>> {
    let mut list = state.backend_for(engine)?.networks().await?;
    let data = state.data_dir();
    engine::origin::fill_by_name(list.iter_mut().map(|n| (n.name.as_str(), &mut n.origin)), || crate::apps::remembered(&data, engine));
    Ok(list)
}

/// Which containers use each volume, for the volumes list's anonymous volumes. Quayside's own
/// helper containers aren't counted.
#[crate::telemetry::command]
pub async fn volumes_used_by(
    state: State<'_, AppState>,
    engine: EngineKind,
) -> EngineResult<std::collections::BTreeMap<String, Vec<engine::volumes::VolumeUser>>> {
    state.backend_for(engine)?.volume_users_by_volume().await
}

#[crate::telemetry::command]
pub async fn containers_stats(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<ContainerStats>> {
    let stats = state.backend_for(engine)?.stats().await?;
    crate::otel::saw_stats(engine, &stats);
    Ok(stats)
}

#[crate::telemetry::command]
pub async fn object_inspect(state: State<'_, AppState>, engine: EngineKind, object: ObjectType, id: String) -> EngineResult<Value> {
    state.backend_for(engine)?.inspect(object, &id).await
}

#[crate::telemetry::command]
pub async fn container_action(state: State<'_, AppState>, engine: EngineKind, id: String, action: ContainerAction) -> EngineResult<()> {
    let acting =
        crate::timeline::acting(engine, crate::timeline::Target::container(&id, None), crate::timeline::Expect::of(action), crate::timeline::Actor::You);
    let result = state.backend_for(engine)?.container_action(&id, action).await;
    if let Err(e) = &result {
        crate::timeline::action_failed(engine, &id, None, crate::timeline::Expect::verb(action), e, crate::timeline::Actor::You);
    }
    drop(acting);
    let action = format!("{action:?}").to_lowercase();
    telemetry::outcome("container.action", format_args!("{action} {id}"), &[("container.id", id.clone()), ("action", action.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn container_run(state: State<'_, AppState>, engine: EngineKind, mut spec: RunSpec) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    // The proxy and certificates Settings > Network gives new containers.
    crate::engine::proxy::containers::add_to_spec(&mut spec, &backend, &[]).await;
    backend.run_container(&spec).await
}

#[crate::telemetry::command]
pub async fn object_remove(state: State<'_, AppState>, engine: EngineKind, object: ObjectType, id: String, force: bool) -> EngineResult<()> {
    let container = object == ObjectType::Container;
    let acting = container
        .then(|| crate::timeline::acting(engine, crate::timeline::Target::container(&id, None), crate::timeline::Expect::Remove, crate::timeline::Actor::You));
    let result = state.backend_for(engine)?.remove(object, &id, force).await;
    if let (true, Err(e)) = (container, &result) {
        crate::timeline::action_failed(engine, &id, None, "remove", e, crate::timeline::Actor::You);
    }
    drop(acting);
    let object = format!("{object:?}").to_lowercase();
    telemetry::outcome(
        "object.removed",
        format_args!("Remove {object} {id}"),
        &[("object.type", object.clone()), ("object.id", id.clone()), ("force", force.to_string())],
        &result,
    );
    result
}

#[crate::telemetry::command]
pub async fn volume_create(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<String> {
    state.backend_for(engine)?.create_volume(&name).await
}

/// What a cleanup would take and what it would leave, each with its size where the engine measures
/// it and the reason it stays (`engine::cleanup`). Nothing is removed.
#[crate::telemetry::command]
pub async fn prune_plan(state: State<'_, AppState>, engine: EngineKind, target: PruneTarget) -> EngineResult<crate::engine::cleanup::CleanupPlan> {
    state.backend_for(engine)?.cleanup_plan(target).await
}

/// Removes exactly `ids`, the items `prune_plan` listed to go, or clears the build cache, which has
/// no list.
#[crate::telemetry::command]
pub async fn prune(
    state: State<'_, AppState>,
    engine: EngineKind,
    target: PruneTarget,
    ids: Option<Vec<String>>,
) -> EngineResult<crate::engine::cleanup::CleanupResult> {
    let backend = state.backend_for(engine)?;
    let result = match (target, ids) {
        (PruneTarget::BuildCache, _) => backend.clear_build_cache().await,
        (_, Some(ids)) => backend.cleanup(target, &ids).await,
        (_, None) => Err(EngineError::InvalidInput("Quayside removes only what a cleanup listed. Read the list first.".into())),
    };
    let target = format!("{target:?}");
    let (removed, freed) = result.as_ref().map_or((0, None), |r| (r.removed.len(), r.freed_bytes));
    telemetry::outcome(
        "prune",
        format_args!("Prune {target}"),
        &[
            ("prune.target", target.clone()),
            ("prune.removed", removed.to_string()),
            ("prune.freed_bytes", freed.map(|b| b.to_string()).unwrap_or_default()),
            ("quayside.engine", engine.display_name().into()),
        ],
        &result,
    );
    result
}

#[crate::telemetry::command]
pub async fn image_pull(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    job_id: String,
    on_progress: Channel<PullProgress>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let args = backend.args_pull(&reference)?;
    let result = stream_transfer(&state, &backend, args, job_id, on_progress).await;
    crate::insights::record_pull(engine, &reference, &result);
    telemetry::outcome("image.pulled", format_args!("Pull {reference}"), &[("image.reference", reference.clone())], &result);
    result
}

#[crate::telemetry::command]
pub async fn image_push(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    job_id: String,
    on_progress: Channel<PullProgress>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let args = backend.args_push(&reference)?;
    let result = stream_transfer(&state, &backend, args, job_id, on_progress).await;
    telemetry::outcome("image.pushed", format_args!("Push {reference}"), &[("image.reference", reference.clone())], &result);
    result
}

/// Streams per-layer progress for a pull or push as a cancellable job.
async fn stream_transfer(
    state: &AppState,
    backend: &engine::Backend,
    args: Vec<String>,
    job_id: String,
    on_progress: Channel<PullProgress>,
) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let mut progress = PullProgress::default();
    let mut received = false;
    // Prefer a pseudo-console: piped engine CLIs hold all transfer output until they exit.
    let pty_result = crate::pty::stream_pty(&backend.exe, &args, token.clone(), |line| {
        received = true;
        if apply_pull_line(&mut progress, &line) {
            let _ = on_progress.send(progress.clone());
        }
    })
    .await;
    let result = match pty_result {
        Err(EngineError::Io(_)) if !received => {
            let mut dirty = false;
            stream_lines(&backend.exe, &args, token, |signal| match signal {
                Signal::Line { text, .. } => dirty |= apply_pull_line(&mut progress, &text),
                Signal::Tick if dirty => {
                    let _ = on_progress.send(progress.clone());
                    dirty = false;
                }
                _ => {}
            })
            .await
        }
        other => other,
    };
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub async fn image_tag(state: State<'_, AppState>, engine: EngineKind, source: String, target: String) -> EngineResult<()> {
    state.backend_for(engine)?.tag_image(&source, &target).await
}

/// Saves, loads or imports image archives, streaming the engine's output lines.
#[crate::telemetry::command]
pub async fn image_file_job(
    state: State<'_, AppState>,
    engine: EngineKind,
    op: engine::images::ImageFileOp,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let args = backend.args_file_op(&op)?;
    let token = state.start_job(&job_id)?;
    let result = stream_lines(&backend.exe, &args, token, |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = strip_ansi(&text).trim().to_string();
            if !line.is_empty() {
                let _ = on_output.send(line);
            }
        }
    })
    .await;
    state.finish_job(&job_id);
    result
}
#[crate::telemetry::command]
pub async fn logs_follow(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    tail: u32,
    job_id: String,
    on_lines: Channel<Vec<LogLine>>,
    view: Option<crate::logquery::FeedSpec>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let args = backend.args_logs(&id, tail)?;
    // The Logs tab's view keeps the lines too, so its query runs where they were read.
    let feed = view.as_ref().map(crate::logquery::views::attach).transpose()?;
    let token = state.start_job(&job_id)?;
    let mut batch: Vec<LogLine> = Vec::new();
    // A flood goes to the window a tick's allowance at a time, newest first, with what was skipped.
    let mut outbox = crate::logquery::Outbox::new(feed.as_ref(), &on_lines);
    // Each pipe keeps its own reading state, so a stack trace only ever joins an entry from its own stream.
    let mut streams = [engine::logs::LogStream::default(), engine::logs::LogStream::default()];
    let result = stream_lines(&backend.exe, &args, token, |signal| match signal {
        Signal::Line { stderr, text } => {
            streams[usize::from(stderr)].push(if stderr { "stderr" } else { "stdout" }, &text, &mut batch);
            if batch.len() >= crate::logquery::outbox::BATCH {
                outbox.read(&mut batch, std::time::Instant::now());
            }
        }
        Signal::Tick => {
            streams.iter_mut().for_each(|s| s.tick(&mut batch));
            let now = std::time::Instant::now();
            outbox.read(&mut batch, now);
            outbox.tick(now);
        }
        _ => {}
    })
    .await;
    streams.iter_mut().for_each(|s| s.finish(&mut batch));
    outbox.read(&mut batch, std::time::Instant::now());
    outbox.finish();
    state.finish_job(&job_id);
    match result {
        Err(EngineError::Cancelled) => Ok(()),
        other => other,
    }
}

#[crate::telemetry::command]
pub fn job_cancel(state: State<'_, AppState>, job_id: String) -> bool {
    state.cancel_job(&job_id)
}

#[crate::telemetry::command]
pub async fn container_files(state: State<'_, AppState>, engine: EngineKind, id: String, path: String) -> EngineResult<Vec<engine::files::FileEntry>> {
    state.backend_for(engine)?.list_files(&id, &path).await
}

#[crate::telemetry::command]
pub async fn container_copy_from(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    path: String,
    destination: String,
    is_dir: bool,
) -> EngineResult<()> {
    state.backend_for(engine)?.copy_from(&id, &path, &destination, is_dir).await
}

#[crate::telemetry::command]
pub async fn container_copy_to(state: State<'_, AppState>, engine: EngineKind, id: String, source: String, directory: String) -> EngineResult<()> {
    state.backend_for(engine)?.copy_to(&id, &source, &directory).await
}

#[crate::telemetry::command]
pub async fn container_file_delete(state: State<'_, AppState>, engine: EngineKind, id: String, path: String) -> EngineResult<()> {
    state.backend_for(engine)?.delete_file(&id, &path).await
}

#[crate::telemetry::command]
pub async fn image_history(state: State<'_, AppState>, engine: EngineKind, reference: String) -> EngineResult<Vec<engine::images::HistoryEntry>> {
    state.backend_for(engine)?.image_history(&reference).await
}

#[crate::telemetry::command]
pub async fn container_update_restart(state: State<'_, AppState>, engine: EngineKind, id: String, restart: String) -> EngineResult<()> {
    let acting = crate::timeline::acting(engine, crate::timeline::Target::container(&id, None), crate::timeline::Expect::Update, crate::timeline::Actor::You);
    let result = state.backend_for(engine)?.update_restart(&id, &restart).await;
    if let Err(e) = &result {
        crate::timeline::action_failed(engine, &id, None, "change its restart policy", e, crate::timeline::Actor::You);
    }
    drop(acting);
    result
}

#[crate::telemetry::command]
pub async fn container_recreate(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    next: RunSpec,
    previous: RunSpec,
    start: bool,
    on_progress: Channel<String>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let name = next.name.clone().or_else(|| previous.name.clone());
    let acting = crate::timeline::acting(
        engine,
        crate::timeline::Target::container(&id, name.as_deref()),
        crate::timeline::Expect::Recreate,
        crate::timeline::Actor::You,
    );
    let result = backend.recreate_container(&id, &next, &previous, start, |phase| drop(on_progress.send(phase.to_string()))).await;
    crate::timeline::recreated(engine, &id, &previous, &next, &result, &acting);
    result
}

#[crate::telemetry::command]
pub async fn registries_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<engine::registry::Registry>> {
    let backend = state.backend_for(engine)?;
    let mut list: Vec<_> = engine::registry::load(&state.data_dir()).into_iter().filter(|r| r.engine == engine).collect();
    if engine == EngineKind::Docker && !backend.in_wsl() {
        let config = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| std::path::PathBuf::from(h).join(".docker").join("config.json"));
        if let Some(text) = config.and_then(|p| std::fs::read_to_string(p).ok()) {
            for server in engine::registry::docker_config_servers(&text) {
                if !list.iter().any(|r| r.server == server) {
                    list.push(engine::registry::Registry { engine, server, username: String::new(), source: "docker-config".into() });
                }
            }
        }
    }
    list.sort_by(|a, b| a.server.cmp(&b.server));
    Ok(list)
}

#[crate::telemetry::command]
pub async fn registry_login(state: State<'_, AppState>, engine: EngineKind, server: String, username: String, secret: String) -> EngineResult<String> {
    let signed = state.backend_for(engine)?.login(&server, &username, &secret).await;
    telemetry::outcome("registry.signed_in", "Sign in to a registry", &[("registry.server", server.clone())], &signed);
    let server = signed?;
    engine::registry::remember(
        &state.data_dir(),
        engine::registry::Registry { engine, server: server.clone(), username: username.trim().into(), source: "quayside".into() },
    )?;
    Ok(server)
}

#[crate::telemetry::command]
pub async fn registry_login_with_cli(state: State<'_, AppState>, engine: EngineKind, server: String) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let server = engine::registry::normalize_server(&server)?;
    let (cli, username, secret) = engine::registry::cli_credentials(&server).await?;
    let server = backend.login(&server, &username, &secret).await?;
    crate::layers::remote::forget_cli_credentials(&server);
    engine::registry::remember(&state.data_dir(), engine::registry::Registry { engine, server: server.clone(), username, source: cli.program().into() })?;
    Ok(server)
}

/// Signs in to ghcr.io with the GitHub CLI's account, running its browser sign-in first when it
/// isn't signed in or can't use packages. `on_step` reports the code to enter; `job_cancel` stops it.
#[crate::telemetry::command]
pub async fn registry_login_github(
    state: State<'_, AppState>,
    engine: EngineKind,
    job_id: String,
    on_step: Channel<engine::registry::GithubStep>,
) -> EngineResult<String> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let found = engine::registry::github_credentials_signing_in(&token, |step| drop(on_step.send(step))).await;
    state.finish_job(&job_id);
    let (username, secret) = found?;
    let server = backend.login("ghcr.io", &username, &secret).await?;
    crate::layers::remote::forget_cli_credentials(&server);
    engine::registry::remember(&state.data_dir(), engine::registry::Registry { engine, server: server.clone(), username, source: "gh".into() })?;
    Ok(server)
}

#[crate::telemetry::command]
pub async fn registry_logout(state: State<'_, AppState>, engine: EngineKind, server: String) -> EngineResult<()> {
    let server = state.backend_for(engine)?.logout(&server).await?;
    telemetry::event(telemetry::Level::Info, "registry.signed_out", "Sign out of a registry", &[("registry.server", server.clone())]);
    engine::registry::forget(&state.data_dir(), engine, &server)
}

/// Builds an image, streaming step-by-step progress. Failures report the build's own error.
#[crate::telemetry::command]
pub async fn image_build(
    state: State<'_, AppState>,
    engine: EngineKind,
    spec: engine::build::BuildSpec,
    job_id: String,
    on_progress: Channel<engine::build::BuildProgress>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let result = crate::builds::run(&backend, &state.data_dir(), &job_id, &spec, token, |progress| {
        let _ = on_progress.send(progress.clone());
    })
    .await;
    state.finish_job(&job_id);
    telemetry::outcome(
        "image.built",
        format_args!("Build {}", spec.context),
        &[("build.context", spec.context.clone()), ("image.tags", spec.tags.join(", "))],
        &result,
    );
    result
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AspireInfo {
    pub path: Option<String>,
    pub version: Option<String>,
}

/// "17.0.2+5c94a63…" → "17.0.2".
pub fn aspire_version(output: &str) -> Option<String> {
    let line = output.lines().map(str::trim).find(|l| l.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    Some(line.split('+').next().unwrap_or(line).to_string())
}

fn aspire_exe() -> Option<std::path::PathBuf> {
    let home_bin = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| std::path::PathBuf::from(h).join(".aspire").join("bin").join(if cfg!(windows) { "aspire.exe" } else { "aspire" }));
    let fallback = home_bin.as_ref().map(|p| p.to_string_lossy().into_owned());
    let fallbacks: Vec<&str> = fallback.iter().map(String::as_str).collect();
    engine::cli::find_executable("aspire", &fallbacks)
}

/// Whether the Aspire CLI is installed, and which version, for the Deploy page.
#[crate::telemetry::command]
pub async fn aspire_info() -> AspireInfo {
    let Some(exe) = aspire_exe() else {
        return AspireInfo { path: None, version: None };
    };
    let version = engine::cli::run(&exe, &["--version".to_string()], std::time::Duration::from_secs(15)).await.ok().and_then(|o| aspire_version(&o));
    AspireInfo { path: Some(exe.to_string_lossy().into_owned()), version }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AspirePublished {
    /// The folder Aspire wrote its artifacts to.
    pub output: String,
    /// The Compose file in it, when the AppHost has a Docker Compose environment.
    pub compose: Option<String>,
}

/// The Compose file `aspire publish` wrote, at the top of the output folder or one level down
/// (one folder per Compose environment).
pub fn find_compose(output: &std::path::Path) -> Option<std::path::PathBuf> {
    const NAMES: [&str; 4] = ["docker-compose.yaml", "docker-compose.yml", "compose.yaml", "compose.yml"];
    let here = |dir: &std::path::Path| NAMES.iter().map(|n| dir.join(n)).find(|p| p.is_file());
    here(output).or_else(|| {
        let mut dirs: Vec<_> = std::fs::read_dir(output).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        dirs.iter().find_map(|d| here(d))
    })
}

/// Runs `aspire publish` for an AppHost (its file or a folder to search), streaming the output,
/// and reports the Compose file it produced so Quayside can run it as an app.
#[crate::telemetry::command]
pub async fn aspire_publish(state: State<'_, AppState>, apphost: String, job_id: String, on_output: Channel<String>) -> EngineResult<AspirePublished> {
    let exe = aspire_exe().ok_or_else(|| EngineError::InvalidInput("Install the Aspire CLI first.".into()))?;
    let path = std::path::PathBuf::from(&apphost);
    if !path.exists() {
        return Err(EngineError::InvalidInput("That folder or file doesn't exist.".into()));
    }
    let dir = if path.is_dir() { path.clone() } else { path.parent().map(std::path::Path::to_path_buf).unwrap_or_default() };
    let output = dir.join("aspire-output");
    let args = vec![
        "publish".to_string(),
        "--apphost".to_string(),
        apphost.clone(),
        "--output-path".to_string(),
        output.to_string_lossy().into_owned(),
        "--non-interactive".to_string(),
        "--nologo".to_string(),
    ];
    let token = state.start_job(&job_id)?;
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::with_capacity(12);
    let result = crate::streams::stream_lines(&exe, &args, token, |signal| {
        if let crate::streams::Signal::Line { text, .. } = signal {
            let text = engine::parse::strip_ansi(&text);
            if text.trim().is_empty() {
                return;
            }
            if tail.len() == 12 {
                tail.pop_front();
            }
            tail.push_back(text.trim().to_string());
            let _ = on_output.send(text);
        }
    })
    .await;
    state.finish_job(&job_id);
    match result {
        Ok(()) => {}
        // Aspire reports failures on stdout; the last few lines say what went wrong.
        Err(EngineError::Command { message, detail }) => {
            let said: Vec<_> = tail.iter().filter(|l| !l.starts_with('-') && !l.starts_with('│')).cloned().collect();
            let last = said.iter().rev().find(|l| l.contains('✗') || l.to_lowercase().contains("error") || l.to_lowercase().contains("fail")).or(said.last()).cloned();
            return Err(EngineError::Command { message: last.unwrap_or(message), detail: Some(tail.into_iter().collect::<Vec<_>>().join("\n")).or(detail) });
        }
        Err(other) => return Err(other),
    }
    let compose = find_compose(&output).map(|p| p.to_string_lossy().into_owned());
    Ok(AspirePublished { output: output.to_string_lossy().into_owned(), compose })
}

/// File types the graph export writes. Anything else is refused, so this can't become a general file writer.
const EXPORT_EXTENSIONS: [&str; 4] = ["png", "svg", "mmd", "md"];

pub fn export_allowed(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXPORT_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Writes an exported graph (image or Mermaid text) to a path the user picked in a save dialog.
#[crate::telemetry::command]
pub async fn export_save(path: String, contents: Vec<u8>) -> EngineResult<()> {
    let path = std::path::PathBuf::from(path);
    if !export_allowed(&path) {
        return Err(EngineError::InvalidInput("Quayside can only save PNG, SVG or Mermaid files here.".into()));
    }
    std::fs::write(&path, contents)?;
    Ok(())
}
#[crate::telemetry::command]
pub async fn security_scanners(state: State<'_, AppState>) -> Result<Vec<crate::security::Scanner>, EngineError> {
    Ok(crate::security::detect(&state.data_dir()).await)
}

/// Downloads Trivy or Grype into Quayside's own folder, verified against the release checksum.
#[crate::telemetry::command]
pub async fn security_install(state: State<'_, AppState>, scanner: crate::security::ScannerKind, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = crate::security::install(&state.data_dir(), scanner, &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub fn security_uninstall(state: State<'_, AppState>, scanner: crate::security::ScannerKind) -> EngineResult<()> {
    crate::security::uninstall(&state.data_dir(), scanner)
}

/// Scans an image with the scanner asked for, or every installed one when none is (or it isn't installed), and saves the joined report.
#[crate::telemetry::command]
pub async fn security_scan(
    state: State<'_, AppState>,
    engine: EngineKind,
    image: String,
    image_id: Option<String>,
    scanner: Option<crate::security::ScannerKind>,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<crate::security::ScanReport> {
    let backend = state.backend_for(engine)?;
    let chosen = crate::security::choose(crate::security::detect(&state.data_dir()).await, scanner);
    if chosen.is_empty() {
        return Err(EngineError::InvalidInput("Install Trivy or Grype to scan images.".into()));
    }
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = crate::security::scan(&backend, &state.data_dir(), &chosen, &image, image_id, &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub fn security_report(state: State<'_, AppState>, engine: EngineKind, image: String) -> Option<crate::security::ScanReport> {
    crate::security::report(&state.data_dir(), engine, &image)
}

/// The saved scans' totals, read off the async workers.
#[crate::telemetry::command]
pub async fn security_reports(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<crate::security::ScanReport>> {
    let data_dir = state.data_dir();
    tokio::task::spawn_blocking(move || crate::security::reports(&data_dir, engine)).await.map_err(|e| EngineError::Io(e.to_string()))
}

#[crate::telemetry::command]
pub async fn sbom_tool(state: State<'_, AppState>) -> Result<Option<crate::sbom::Syft>, EngineError> {
    Ok(crate::sbom::detect(&state.data_dir()).await)
}

/// Downloads the pinned Syft release into Quayside's own folder, verified against its checksum.
#[crate::telemetry::command]
pub async fn sbom_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = crate::sbom::install(&state.data_dir(), &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub fn sbom_uninstall(state: State<'_, AppState>) -> EngineResult<()> {
    crate::sbom::uninstall(&state.data_dir())
}

/// The package list Syft made for this image ID, if it has.
#[crate::telemetry::command]
pub fn image_packages(state: State<'_, AppState>, engine: EngineKind, image_id: String) -> Option<crate::sbom::PackageReport> {
    crate::sbom::report(&state.data_dir(), engine, &image_id)
}

/// A saved package list, as the Compare page sums it up.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageListInfo {
    pub packages: usize,
    pub generated_ms: u64,
    /// Read from the SBOM the image's registry holds, rather than listed by Syft here.
    pub from_registry: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageComparison {
    /// Each image's list, or `None` where packages haven't been listed.
    pub lists: [Option<PackageListInfo>; 2],
    /// The differences, once both lists exist.
    pub diff: Option<crate::layers::PackageDiff>,
    /// Why a registry image has no list: it has no SBOM there, or reading it failed.
    pub notes: [Option<String>; 2],
}

/// The packages in the SBOM a registry holds for `reference`, or why there are none.
async fn registry_packages(reference: &str) -> Result<Vec<crate::sbom::Package>, String> {
    match crate::layers::oci::attached_sbom(reference).await {
        Ok(Some(found)) => crate::sbom::parse_document(&found.document).map(|p| p.packages).map_err(|e| e.to_string()),
        Ok(None) => Err("Its registry holds no SBOM for it, so pull it to list its packages.".into()),
        Err(e) => Err(format!("Quayside couldn't read its SBOM from the registry: {e}")),
    }
}

/// Compares two images' package lists, paired by type and name: a local image's saved list, or
/// the SBOM a registry image's registry holds for it.
#[crate::telemetry::command]
pub async fn image_packages_compare(state: State<'_, AppState>, engine: EngineKind, a: Option<String>, b: Option<String>, remote_a: Option<String>, remote_b: Option<String>) -> EngineResult<PackageComparison> {
    let data_dir = state.data_dir();
    let local = tauri::async_runtime::spawn_blocking(move || [a, b].map(|id| id.and_then(|id| crate::sbom::report(&data_dir, engine, &id))))
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?;
    let (ra, rb) = tokio::join!(
        async {
            match &remote_a {
                Some(r) => Some(registry_packages(r).await),
                None => None,
            }
        },
        async {
            match &remote_b {
                Some(r) => Some(registry_packages(r).await),
                None => None,
            }
        }
    );
    let mut lists: [Option<PackageListInfo>; 2] = [None, None];
    let mut notes: [Option<String>; 2] = [None, None];
    let mut packages: [Option<Vec<crate::sbom::Package>>; 2] = [None, None];
    for (i, (saved, remote)) in local.into_iter().zip([ra, rb]).enumerate() {
        if let Some(r) = saved {
            lists[i] = Some(PackageListInfo { packages: r.packages.len(), generated_ms: r.generated_ms, from_registry: false });
            packages[i] = Some(r.packages);
        } else if let Some(remote) = remote {
            match remote {
                Ok(list) => {
                    lists[i] = Some(PackageListInfo { packages: list.len(), generated_ms: 0, from_registry: true });
                    packages[i] = Some(list);
                }
                Err(note) => notes[i] = Some(note),
            }
        }
    }
    let diff = match &packages {
        [Some(x), Some(y)] => Some(crate::layers::diff_packages(x, y)),
        _ => None,
    };
    Ok(PackageComparison { lists, diff, notes })
}

/// Lists an image's packages with Syft and saves them with its SBOMs.
#[crate::telemetry::command]
pub async fn image_packages_generate(state: State<'_, AppState>, engine: EngineKind, image: String, image_id: String, job_id: String, on_output: Channel<String>) -> EngineResult<crate::sbom::PackageReport> {
    let backend = state.backend_for(engine)?;
    let syft = crate::sbom::detect(&state.data_dir()).await.ok_or_else(|| EngineError::InvalidInput("Get Syft to list an image's packages.".into()))?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = crate::sbom::generate(&backend, &state.data_dir(), &syft, &image, &image_id, &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

/// Saves an image's SBOM as CycloneDX or SPDX JSON where the user chose in a save dialog.
#[crate::telemetry::command]
pub fn sbom_export(state: State<'_, AppState>, engine: EngineKind, image_id: String, format: crate::sbom::SbomFormat, path: String) -> EngineResult<()> {
    crate::sbom::export(&state.data_dir(), engine, &image_id, format, std::path::Path::new(&path))
}

/// Every Compose app on the engine: running ones from their labels, plus files you've opened.
/// Reading their compose files runs off the async workers.
#[crate::telemetry::command]
pub async fn apps_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<crate::appmodel::AppModel>> {
    let backend = state.backend_for(engine)?;
    let containers = crate::apps::containers(&backend).await?;
    let data_dir = state.data_dir();
    tokio::task::spawn_blocking(move || crate::apps::summarize(&containers, &data_dir, engine)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// Reads a compose file (or a folder's compose.yaml) and remembers it as an app.
#[crate::telemetry::command]
pub fn app_open(state: State<'_, AppState>, engine: EngineKind, path: String) -> EngineResult<engine::compose::Project> {
    let project = engine::compose::load(std::path::Path::new(&path))?;
    crate::apps::remember(&state.data_dir(), engine, &project);
    Ok(project)
}

/// Reads an app's compose file without changing what Quayside remembers.
#[crate::telemetry::command]
pub fn app_load(path: String) -> EngineResult<engine::compose::Project> {
    engine::compose::load(std::path::Path::new(&path))
}

/// Turns on these Compose profiles for an app (on top of `COMPOSE_PROFILES`), and reads it again.
#[crate::telemetry::command]
pub fn app_profiles_set(path: String, profiles: Vec<String>) -> EngineResult<engine::compose::Project> {
    let file = engine::compose::find_file(std::path::Path::new(&path))?;
    engine::compose::choose_profiles(&file, profiles).map_err(|e| EngineError::InvalidInput(format!("Couldn't save the profiles: {e}")))?;
    engine::compose::load(&file)
}

#[crate::telemetry::command]
pub fn app_forget(state: State<'_, AppState>, engine: EngineKind, name: String) {
    crate::apps::forget(&state.data_dir(), engine, &name);
}

/// Runs an app action (up, down, start, stop, restart, pull, build), streaming what happens.
/// Stopping or removing the app stops watching it; starting it resumes watching if Watch was on.
#[crate::telemetry::command]
pub async fn app_job(app: AppHandle, state: State<'_, AppState>, engine: EngineKind, op: crate::apps::AppOp, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    crate::watch::before_app_action(&app, engine, &op.name, op.action);
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let scope = crate::timeline::Scope::new(crate::timeline::Actor::You);
    let work = crate::apps::run(&backend, &op, &token, &mut log);
    // Apply Changes takes a save point of the data a recreated service mounts (crate::savepoints).
    let work: std::pin::Pin<Box<dyn Future<Output = EngineResult<()>> + Send + '_>> = if op.action == crate::apps::AppAction::Up {
        Box::pin(crate::savepoints::guarding(engine, crate::savepoints::Trigger::ApplyChanges { app: op.name.clone() }, work))
    } else {
        Box::pin(work)
    };
    let result = crate::timeline::app_op(engine, &op.name, op.action, op.remove_volumes, scope, work).await;
    state.finish_job(&job_id);
    if result.is_ok() {
        crate::watch::after_app_action(&app, engine, &op.name, op.file.as_deref(), op.action).await;
    }
    result
}

/// Builds Quayside has run on an engine (or all engines), newest first.
#[crate::telemetry::command]
pub fn builds_list(state: State<'_, AppState>, engine: Option<EngineKind>) -> Vec<crate::builds::BuildRecord> {
    crate::builds::list(&state.data_dir(), engine, |id| state.job_running(id))
}

#[crate::telemetry::command]
pub fn build_get(state: State<'_, AppState>, id: String) -> EngineResult<crate::builds::BuildRecord> {
    crate::builds::get(&state.data_dir(), &id, |id| state.job_running(id))
}

#[crate::telemetry::command]
pub fn build_dockerfile(state: State<'_, AppState>, id: String) -> EngineResult<crate::builds::Dockerfile> {
    crate::builds::dockerfile(&crate::builds::get(&state.data_dir(), &id, |id| state.job_running(id))?)
}

/// Resolves a file or folder dropped onto the Builds page into a build's folder and Dockerfile.
#[crate::telemetry::command]
pub fn build_resolve_drop(path: String) -> EngineResult<crate::builds::DropTarget> {
    crate::builds::resolve_drop(std::path::Path::new(&path))
}

#[crate::telemetry::command]
pub fn build_log(state: State<'_, AppState>, id: String, from: Option<u64>) -> EngineResult<crate::builds::LogChunk> {
    crate::builds::log(&state.data_dir(), &id, from.unwrap_or(0))
}

/// Streams a build's log from `from` while it runs; returns when the build ends or the job is cancelled.
#[crate::telemetry::command]
pub async fn build_log_follow(state: State<'_, AppState>, id: String, from: Option<u64>, job_id: String, on_chunk: Channel<crate::builds::LogChunk>) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let result = crate::builds::follow(&state.data_dir(), &id, from.unwrap_or(0), token, |chunk| {
        let _ = on_chunk.send(chunk);
    })
    .await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub fn build_delete(state: State<'_, AppState>, id: String) -> EngineResult<()> {
    if state.job_running(&id) {
        return Err(EngineError::InvalidInput("This build is still running. Cancel it first.".into()));
    }
    crate::builds::delete(&state.data_dir(), &id)
}

#[crate::telemetry::command]
pub fn builds_clear(state: State<'_, AppState>, engine: Option<EngineKind>) -> usize {
    crate::builds::clear(&state.data_dir(), engine, |id| state.job_running(id))
}

#[crate::telemetry::command]
pub async fn disk_usage(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<engine::disk::DiskUsage> {
    state.backend_for(engine)?.disk_usage().await
}

#[crate::telemetry::command]
pub async fn volume_files(state: State<'_, AppState>, engine: EngineKind, name: String, path: String) -> EngineResult<Vec<engine::files::FileEntry>> {
    state.backend_for(engine)?.volume_files(&name, &path).await
}

#[crate::telemetry::command]
pub async fn volume_copy_from(
    state: State<'_, AppState>,
    engine: EngineKind,
    name: String,
    path: String,
    destination: String,
    is_dir: bool,
) -> EngineResult<()> {
    state.backend_for(engine)?.volume_copy_from(&name, &path, &destination, is_dir).await
}

#[crate::telemetry::command]
pub async fn volume_copy_to(state: State<'_, AppState>, engine: EngineKind, name: String, source: String, directory: String) -> EngineResult<()> {
    state.backend_for(engine)?.volume_copy_to(&name, &source, &directory).await
}

#[crate::telemetry::command]
pub async fn volume_file_delete(state: State<'_, AppState>, engine: EngineKind, name: String, path: String) -> EngineResult<()> {
    state.backend_for(engine)?.volume_delete_file(&name, &path).await
}

#[crate::telemetry::command]
pub async fn volume_users(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<Vec<engine::volumes::VolumeUser>> {
    state.backend_for(engine)?.volume_users(&name).await
}

/// Exports, imports or clones a volume as a cancellable job that streams the helper's output.
#[crate::telemetry::command]
pub async fn volume_job(
    state: State<'_, AppState>,
    engine: EngineKind,
    op: engine::volumes::VolumeOp,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let clone_target = match &op {
        engine::volumes::VolumeOp::Clone { target, .. } => {
            backend.create_volume(target).await?;
            Some(target.clone())
        }
        _ => None,
    };
    let args = backend.args_volume_op(&op).await?;
    let token = state.start_job(&job_id)?;
    let result = stream_lines(&backend.exe, &args, token, |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = strip_ansi(&text).trim().to_string();
            if !line.is_empty() {
                let _ = on_output.send(line);
            }
        }
    })
    .await;
    state.finish_job(&job_id);
    if result.is_err() && let Some(target) = clone_target {
        let _ = backend.remove(ObjectType::Volume, &target, true).await;
    }
    result
}

#[crate::telemetry::command]
pub async fn network_members(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<Vec<engine::networks::NetworkMember>> {
    state.backend_for(engine)?.network_members(&name).await
}

#[crate::telemetry::command]
pub async fn network_connect(state: State<'_, AppState>, engine: EngineKind, name: String, container: String, alias: Option<String>) -> EngineResult<()> {
    state.backend_for(engine)?.network_connect(&name, &container, alias.as_deref()).await
}

#[crate::telemetry::command]
pub async fn network_disconnect(state: State<'_, AppState>, engine: EngineKind, name: String, container: String) -> EngineResult<()> {
    state.backend_for(engine)?.network_disconnect(&name, &container).await
}

#[crate::telemetry::command]
pub async fn engine_resources(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<engine::resources::EngineResources> {
    state.backend_for(engine)?.resources().await
}

#[crate::telemetry::command]
pub async fn engine_set_resources(state: State<'_, AppState>, engine: EngineKind, values: engine::resources::ResourceValues) -> EngineResult<()> {
    state.backend_for(engine)?.set_resources(&values).await
}

#[crate::telemetry::command]
pub async fn engine_restart(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<()> {
    state.backend_for(engine)?.restart_engine().await
}

#[crate::telemetry::command]
pub async fn buildx_builders(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<engine::builders::Builder>> {
    state.backend_for(engine)?.builders().await
}

/// An installed engine that answers, in use or not, for resetting it from Settings.
async fn ready_backend(kind: EngineKind) -> EngineResult<engine::Backend> {
    let detection = engine::detect(kind).await;
    if !detection.state.is_ready() {
        return Err(EngineError::NotReady { engine: kind.display_name().into(), detail: detection.state.summary() });
    }
    detection.backend().ok_or_else(|| EngineError::NotReady { engine: kind.display_name().into(), detail: "Not installed.".into() })
}

#[crate::telemetry::command]
pub async fn engine_reset_preview(engine: EngineKind) -> EngineResult<engine::reset::ResetPreview> {
    ready_backend(engine).await?.reset_preview().await
}

/// Resets an engine. Only ever invoked from an explicit user action, after a confirmation that
/// lists what goes.
#[crate::telemetry::command]
pub async fn engine_reset(state: State<'_, AppState>, engine: EngineKind, level: engine::reset::ResetLevel, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = ready_backend(engine).await?;
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = backend.reset(level, &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileSource {
    Container { id: String },
    Volume { name: String },
}

/// A file's first bytes as raw binary, so images and media reach the UI without base64.
#[crate::telemetry::command]
pub async fn file_read(state: State<'_, AppState>, engine: EngineKind, source: FileSource, path: String, limit: u64) -> EngineResult<tauri::ipc::Response> {
    let backend = state.backend_for(engine)?;
    let limit = engine::files::preview_limit(limit);
    let bytes = match source {
        FileSource::Container { id } => backend.read_file(&id, &path, limit).await?,
        FileSource::Volume { name } => backend.volume_read_file(&name, &path, limit).await?,
    };
    Ok(tauri::ipc::Response::new(bytes))
}

/// Where "open externally" puts its copies, one folder per file.
pub(crate) fn open_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("quayside-open")
}

/// Copies opened more than this long ago are removed at startup; the app showing one has had its chance.
const OPEN_COPY_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Removes old copies left by "open externally".
pub fn sweep_open_copies() {
    sweep(&open_dir(), OPEN_COPY_MAX_AGE);
}

fn sweep(dir: &std::path::Path, max_age: std::time::Duration) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > max_age) {
            let path = entry.path();
            let _ = if meta.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }
}

/// Formats whose default handler only shows them. Anything else, including scripts, HTML, SVG,
/// shortcuts, desktop entries and programs, could run code when opened, so it opens as text.
const VIEWABLE: &[&str] = &[
    "txt", "md", "markdown", "json", "jsonc", "yaml", "yml", "toml", "ini", "conf", "cfg", "env", "log", "xml", "csv", "tsv", "png", "jpg", "jpeg", "gif", "webp", "bmp",
    "ico", "pdf",
];

/// How a copied-out file opens.
#[derive(Debug, PartialEq)]
enum Opener {
    /// The user's default app, only for formats that can't run anything.
    Default,
    /// A plain text editor: Notepad on Windows, TextEdit on macOS.
    Editor(&'static str),
    /// Linux has no one text editor, so the copy gets a `.txt` name and opens in the default one.
    AsText,
}

fn opener_for(path: &std::path::Path) -> Opener {
    let viewable = path.extension().and_then(|e| e.to_str()).is_some_and(|e| VIEWABLE.contains(&e.to_ascii_lowercase().as_str()));
    if viewable {
        Opener::Default
    } else if cfg!(windows) {
        Opener::Editor("notepad.exe")
    } else if cfg!(target_os = "macos") {
        Opener::Editor("TextEdit")
    } else {
        Opener::AsText
    }
}

/// Opens a file copied out of a container, volume or image without letting it run. On Windows it's
/// marked as coming from the internet, so Windows treats it with the same caution as a download;
/// elsewhere it loses any execute permission.
pub fn open_copy(local: &std::path::Path) -> EngineResult<()> {
    #[cfg(windows)]
    {
        let mark = format!("{}:Zone.Identifier", local.display());
        let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(unix)]
    if local.is_file() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(local, std::fs::Permissions::from_mode(0o600))?;
    }
    let open = |path: &std::path::Path, with: Option<&str>| tauri_plugin_opener::open_path(path, with).map_err(|e| EngineError::Io(e.to_string()));
    match opener_for(local) {
        Opener::Default => open(local, None),
        Opener::Editor(editor) => open(local, Some(editor)),
        Opener::AsText => {
            let mut text = local.as_os_str().to_owned();
            text.push(".txt");
            std::fs::rename(local, &text)?;
            open(std::path::Path::new(&text), None)
        }
    }
}

/// Copies a file out to a temporary folder and opens it: in its usual viewer when that's safe, in Notepad otherwise.
#[crate::telemetry::command]
pub async fn file_open_external(state: State<'_, AppState>, engine: EngineKind, source: FileSource, path: String) -> EngineResult<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let backend = state.backend_for(engine)?;
    let name = path.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("file").replace(|c: char| "<>:\"\\|?*".contains(c), "_");
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let dir = open_dir().join(format!("{stamp:x}-{:x}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&dir)?;
    let local = dir.join(&name);
    let destination = local.to_string_lossy().into_owned();
    let result = async {
        match source {
            FileSource::Container { id } => backend.copy_from(&id, &path, &destination, false).await?,
            FileSource::Volume { name } => backend.volume_copy_from(&name, &path, &destination, false).await?,
        }
        open_copy(&local)
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn copied_out_files_that_could_run_open_as_text() {
        use std::path::Path;

        use super::Opener;
        for viewable in ["notes.txt", "Compose.YAML", "logo.png", "report.pdf", "app.log"] {
            assert_eq!(super::opener_for(Path::new(viewable)), Opener::Default, "{viewable}");
        }
        let as_text = if cfg!(windows) {
            Opener::Editor("notepad.exe")
        } else if cfg!(target_os = "macos") {
            Opener::Editor("TextEdit")
        } else {
            Opener::AsText
        };
        for risky in [
            "server.js", "run.vbs", "readme.hta", "install.bat", "tool.exe", "go.lnk", "page.html", "icon.svg", "main.py", "setup.ps1", "Dockerfile", "x.url", "app.desktop", "run.sh",
            "Tool.app", "script.command",
        ] {
            assert_eq!(super::opener_for(Path::new(risky)), as_text, "{risky}");
        }
    }

    #[test]
    fn export_only_writes_graph_files() {
        assert!(super::export_allowed(std::path::Path::new(r"C:\x\graph.PNG")));
        assert!(super::export_allowed(std::path::Path::new("graph.mmd")));
        assert!(!super::export_allowed(std::path::Path::new("graph.exe")));
        assert!(!super::export_allowed(std::path::Path::new("graph")));
    }

    #[test]
    fn sweeping_removes_only_old_open_copies() {
        let dir = std::env::temp_dir().join(format!("quayside-open-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("old.txt"), dir.join("new.txt"));
        std::fs::write(&new, "new").unwrap();
        let file = std::fs::File::create(&old).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 60 * 60)).unwrap();
        drop(file);
        super::sweep(&dir, super::OPEN_COPY_MAX_AGE);
        assert!(!old.exists());
        assert!(new.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aspire_versions() {
        assert_eq!(super::aspire_version("17.0.2+5c94a6324b8e\n").as_deref(), Some("17.0.2"));
        assert_eq!(super::aspire_version("Welcome!\n13.1.0-preview.1+abc").as_deref(), Some("13.1.0-preview.1"));
        assert_eq!(super::aspire_version("command not found"), None);
    }

    #[test]
    fn finds_published_compose_files() {
        let root = std::env::temp_dir().join(format!("quayside-compose-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("env")).unwrap();
        assert_eq!(super::find_compose(&root), None);
        std::fs::write(root.join("env").join("docker-compose.yaml"), "services: {}").unwrap();
        assert_eq!(super::find_compose(&root), Some(root.join("env").join("docker-compose.yaml")));
        std::fs::write(root.join("docker-compose.yaml"), "services: {}").unwrap();
        assert_eq!(super::find_compose(&root), Some(root.join("docker-compose.yaml")));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn found_as(kind: crate::engine::model::EngineKind, state: crate::engine::model::EngineState) -> crate::engine::Detection {
        crate::engine::Detection { kind, exe: Some("engine".into()), prefix: Vec::new(), state, notes: Vec::new() }
    }

    #[tokio::test(start_paused = true)]
    async fn startup_waits_only_for_the_engine_it_uses_and_lists_the_others_once_they_answer() {
        use std::time::Duration;

        use crate::engine::model::{EngineKind::*, EngineState};
        // Docker Engine on Windows asks the WSL distros that run whether Docker is in them: 20 s here.
        let detect = |kind| async move {
            tokio::time::sleep(Duration::from_secs(if kind == Docker { 20 } else { 1 })).await;
            found_as(kind, EngineState::Ready { version: "1.0.0".into() })
        };
        let started = tokio::time::Instant::now();
        let mut detecting = super::Detecting::with(vec![Wslc, Docker, Podman], detect);
        assert!(detecting.of(Wslc).await.is_some_and(|d| d.state.is_ready()));
        assert!(started.elapsed() < Duration::from_secs(2), "the engine in use answered while Docker Engine was still looking: {:?}", started.elapsed());
        let all = detecting.all().await;
        assert_eq!(all.iter().map(|d| d.kind).collect::<Vec<_>>(), [Wslc, Docker, Podman], "listed in the usual order");
        assert!(started.elapsed() >= Duration::from_secs(20));

        let mut detecting = super::Detecting::with(vec![Wslc], detect);
        assert!(detecting.of(Apple).await.is_none(), "an engine this computer doesn't look for");
    }

    #[tokio::test]
    async fn the_engines_found_come_from_the_latest_round_of_looking() {
        use std::time::Duration;

        use crate::engine::model::{EngineKind::*, EngineState};
        let info = |kind| found_as(kind, EngineState::Missing { install_url: String::new() }).info();
        let (old, new) = (super::next_round(), super::next_round());
        super::publish(old, vec![info(Docker)]);
        let waiting = tokio::spawn(super::found());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished(), "what an earlier round finds after a new one began is dropped");
        super::publish(new, vec![info(Wslc), info(Docker)]);
        let found = tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
        assert_eq!(found.iter().map(|e| e.kind).collect::<Vec<_>>(), [Wslc, Docker]);
    }
}
