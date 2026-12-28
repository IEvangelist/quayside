//! The Builds page's Bake, builder and BuildKit history commands. Each acts on the active engine
//! only; what an engine can't do comes back as `unsupported` with the reason.

use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{run, setup};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
        bake::{self, BakeDefinition, BakeSource, FoundFile},
        builders::{self, NewBuilder},
        buildkit_history::{self, HistoryAbility, HistoryDetail, HistoryRecord},
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
    streams::{Signal, stream_lines},
    telemetry,
};

/// The most history records the Builds page lists.
const HISTORY_LIMIT: usize = 200;
/// What `history --help` said, per engine CLI; Buildx only changes when it's updated.
const ABILITY_TTL: Duration = Duration::from_secs(10 * 60);
static ABILITIES: Mutex<Vec<(String, Instant, HistoryAbility)>> = Mutex::new(Vec::new());

fn random_id() -> EngineResult<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

#[derive(Debug, Serialize)]
pub struct BakeFolder {
    pub folder: String,
    pub files: Vec<FoundFile>,
}

/// The Bake files in a folder, or in the folder a file is in.
#[crate::telemetry::command]
pub fn bake_files(path: String) -> EngineResult<BakeFolder> {
    folder_of(&path)
}

fn folder_of(path: &str) -> EngineResult<BakeFolder> {
    let path = Path::new(path.trim());
    let folder = if path.is_dir() { Some(path) } else { path.parent().filter(|_| path.is_file()) };
    let folder = folder.filter(|f| f.is_absolute()).ok_or_else(|| EngineError::InvalidInput("Quayside can't read what was chosen.".into()))?;
    Ok(BakeFolder { folder: folder.to_string_lossy().into_owned(), files: bake::find_files(folder) })
}

/// A definition's targets, groups and variables, as `docker buildx bake` resolves them.
#[crate::telemetry::command]
pub async fn bake_read(state: State<'_, AppState>, engine: EngineKind, source: BakeSource) -> EngineResult<BakeDefinition> {
    let backend = state.backend_for(engine)?;
    run::read(&backend, &source).await
}

/// Runs a Bake definition as job `job_id`. Each target it builds joins the build history as a
/// job of its own, so cancelling any of them, or the run, stops the run.
#[crate::telemetry::command]
pub async fn bake_run(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: run::BakeRequest,
    job_id: String,
    on_progress: Channel<run::RunReport>,
) -> EngineResult<run::RunReport> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let planned = tokio::select! {
        _ = token.cancelled() => Err(EngineError::Cancelled),
        plan = run::plan(&backend, &request) => plan,
    };
    let plan = match planned {
        Ok(plan) => plan,
        Err(e) => {
            state.finish_job(&job_id);
            return Err(e);
        }
    };
    let ids: Vec<String> = match plan.targets.iter().map(|_| random_id()).collect() {
        Ok(ids) => ids,
        Err(e) => {
            state.finish_job(&job_id);
            return Err(e);
        }
    };
    // Bake is one process, so cancelling one target's build stops the run.
    let done = CancellationToken::new();
    for id in &ids {
        if let Ok(own) = state.start_job(id) {
            let (run, done) = (token.clone(), done.clone());
            tokio::spawn(async move {
                tokio::select! {
                    _ = own.cancelled() => run.cancel(),
                    _ = done.cancelled() => {}
                }
            });
        }
    }
    let result = run::execute(&backend, &state.data_dir(), &job_id, &plan, &ids, token, |report| {
        let _ = on_progress.send(report.clone());
    })
    .await;
    done.cancel();
    for id in &ids {
        state.finish_job(id);
    }
    state.finish_job(&job_id);
    let names: Vec<String> = plan.targets.iter().map(|t| t.name.clone()).collect();
    telemetry::outcome(
        "image.baked",
        format_args!("Bake {}", bake::list_words(&names)),
        &[("bake.folder", plan.folder.to_string_lossy().into_owned()), ("bake.targets", names.join(", "))],
        &result,
    );
    result
}

/// Every command making a builder runs, for the dialog to show first. It checks the settings as
/// making the builder would.
#[crate::telemetry::command]
pub fn builder_plan(state: State<'_, AppState>, engine: EngineKind, spec: NewBuilder) -> EngineResult<Vec<setup::Planned>> {
    setup::plan(&state.backend_for(engine)?, &spec)
}

/// Makes a builder as job `job_id`, reporting each step on `on_report`.
#[crate::telemetry::command]
pub async fn builder_create(
    state: State<'_, AppState>,
    engine: EngineKind,
    spec: NewBuilder,
    job_id: String,
    on_report: Channel<setup::SetupReport>,
) -> EngineResult<setup::SetupReport> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let result = setup::create(&backend, &spec, token, |report| {
        let _ = on_report.send(report.clone());
    })
    .await;
    state.finish_job(&job_id);
    builders::forget_builders(&backend);
    let made = match &result {
        Ok(r) if r.verdict.as_ref().is_some_and(|v| v.status == crate::netdiag::trace::StepStatus::Fail) => {
            Err(r.verdict.as_ref().map(|v| v.summary.clone()).unwrap_or_default())
        }
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    };
    telemetry::outcome("builder.created", format_args!("Make builder {}", spec.name.trim()), &[("builder.driver", spec.driver.name().to_string())], &made);
    result
}

/// Starts a builder's BuildKit as job `job_id`, streaming what it prints.
#[crate::telemetry::command]
pub async fn builder_start(state: State<'_, AppState>, engine: EngineKind, name: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let args = backend.args_start_builder(&name)?;
    let token = state.start_job(&job_id)?;
    let result = stream_lines(&backend.exe, &backend.argv(args), token, |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = crate::engine::parse::strip_ansi(&text).trim().to_string();
            if !line.is_empty() {
                let _ = on_output.send(line);
            }
        }
    })
    .await;
    state.finish_job(&job_id);
    builders::forget_builders(&backend);
    let endpoint = backend
        .builders()
        .await
        .ok()
        .and_then(|list| list.into_iter().find(|b| b.name == name.trim()))
        .and_then(|b| b.details.first().and_then(|n| n.endpoint.clone()));
    let result = result.map_err(|e| match e {
        EngineError::Command { message, detail } => {
            EngineError::Command { message: builders::explain_failure(&message, endpoint.as_deref().filter(|e| e.contains("://"))), detail }
        }
        other => other,
    });
    telemetry::outcome("builder.started", format_args!("Start builder {}", name.trim()), &[], &result);
    result
}

/// A builder Quayside can stop or remove: not one that belongs to a Docker context.
async fn own_builder(backend: &Backend, name: &str, verb: &str) -> EngineResult<String> {
    let name = builders::checked_name(name)?;
    if let Ok(list) = backend.builders().await
        && let Some(b) = list.iter().find(|b| b.name == name)
        && builders::is_context_builder(b.driver.as_deref())
    {
        return Err(EngineError::InvalidInput(format!("{name} belongs to a Docker context, so it can't be {verb}. It runs as long as its engine does.")));
    }
    Ok(name)
}

/// Stops a builder's BuildKit; its cache stays for when it starts again.
#[crate::telemetry::command]
pub async fn builder_stop(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let name = own_builder(&backend, &name, "stopped").await?;
    let result = backend.run(backend.args_stop_builder(&name)?, ACTION_TIMEOUT).await.map(drop);
    builders::forget_builders(&backend);
    telemetry::outcome("builder.stopped", format_args!("Stop builder {name}"), &[], &result);
    result
}

/// Makes a builder the one `docker build` and Quayside's builds use.
#[crate::telemetry::command]
pub async fn builder_use(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let result = backend.run(backend.args_use_builder(&name)?, ACTION_TIMEOUT).await.map(drop);
    builders::forget_builders(&backend);
    telemetry::outcome("builder.used", format_args!("Use builder {}", name.trim()), &[], &result);
    result
}

/// Removes a builder, with its BuildKit container and its cache.
#[crate::telemetry::command]
pub async fn builder_remove(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let name = own_builder(&backend, &name, "removed").await?;
    let result = backend.run(backend.args_remove_builder(&name)?, ACTION_TIMEOUT).await.map(drop);
    builders::forget_builders(&backend);
    telemetry::outcome("builder.removed", format_args!("Remove builder {name}"), &[], &result);
    result
}

/// What this engine's Buildx can do with BuildKit's history, read once in a while.
async fn ability(backend: &Backend) -> EngineResult<HistoryAbility> {
    let key = format!("{}\u{0}{}", backend.exe.display(), backend.prefix.join("\u{0}"));
    if let Some((.., a)) = ABILITIES.lock_safe().iter().find(|(k, at, _)| *k == key && at.elapsed() < ABILITY_TTL) {
        return Ok(a.clone());
    }
    let (help, list) = tokio::join!(backend.run(backend.args_history_help()?, QUERY_TIMEOUT), backend.builders());
    let desktop = list.is_ok_and(|l| l.iter().any(|b| b.name.starts_with("desktop-") && builders::is_context_builder(b.driver.as_deref())));
    let ability = match help {
        Ok(out) => buildkit_history::parse_history_help(&out, desktop),
        Err(e) => HistoryAbility { reason: Some(e.to_string()), ..Default::default() },
    };
    let mut cache = ABILITIES.lock_safe();
    cache.retain(|(k, ..)| *k != key);
    cache.push((key, Instant::now(), ability.clone()));
    Ok(ability)
}

/// Why reading the history of `builder` (the one in use for none) could stop it, if it could.
pub(super) async fn history_refusal(backend: &Backend, builder: Option<&str>) -> EngineResult<Option<String>> {
    let list = backend.builders().await?;
    let target = match builder.map(str::trim).filter(|b| !b.is_empty()) {
        Some(name) => list.iter().find(|b| b.name == name),
        None => list.iter().find(|b| b.current),
    };
    Ok(target.and_then(buildkit_history::unsafe_history))
}

async fn refuse_unsafe(backend: &Backend, builder: Option<&str>) -> EngineResult<()> {
    match history_refusal(backend, builder).await? {
        Some(reason) => Err(EngineError::Unsupported(reason)),
        None => Ok(()),
    }
}

#[derive(Debug, Serialize)]
pub struct HistoryList {
    pub ability: HistoryAbility,
    pub records: Vec<HistoryRecord>,
    /// Whether there were more than the page lists.
    pub more: bool,
}

/// The builds BuildKit recorded on a builder (the current one when none is named), newest first.
#[crate::telemetry::command]
pub async fn buildkit_history(state: State<'_, AppState>, engine: EngineKind, builder: Option<String>) -> EngineResult<HistoryList> {
    let backend = state.backend_for(engine)?;
    let ability = ability(&backend).await?;
    if !ability.list {
        return Ok(HistoryList { ability, records: Vec::new(), more: false });
    }
    if let Some(reason) = history_refusal(&backend, builder.as_deref()).await? {
        return Ok(HistoryList { ability: HistoryAbility { list: false, reason: Some(reason), ..ability }, records: Vec::new(), more: false });
    }
    let out = backend.run(backend.args_history_list(builder.as_deref())?, QUERY_TIMEOUT).await?;
    let mut records = buildkit_history::parse_list(&out, HISTORY_LIMIT + 1);
    let more = records.len() > HISTORY_LIMIT;
    records.truncate(HISTORY_LIMIT);
    Ok(HistoryList { ability, records, more })
}

#[crate::telemetry::command]
pub async fn buildkit_history_inspect(state: State<'_, AppState>, engine: EngineKind, builder: Option<String>, id: String) -> EngineResult<HistoryDetail> {
    let backend = state.backend_for(engine)?;
    refuse_unsafe(&backend, builder.as_deref()).await?;
    let out = backend.run(backend.args_history_inspect(builder.as_deref(), &id)?, QUERY_TIMEOUT).await?;
    buildkit_history::parse_inspect(&out)
}

/// Exports records (or every one, for none) to a `.dockerbuild` file at `path`.
#[crate::telemetry::command]
pub async fn buildkit_history_export(
    state: State<'_, AppState>,
    engine: EngineKind,
    builder: Option<String>,
    ids: Vec<String>,
    path: String,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    if !ability(&backend).await?.export {
        return Err(EngineError::Unsupported("This Buildx can't export builds. Buildx 0.24 or later can.".into()));
    }
    refuse_unsafe(&backend, builder.as_deref()).await?;
    let result = backend.run(backend.args_history_export(builder.as_deref(), &ids, &path)?, ACTION_TIMEOUT).await.map(drop);
    telemetry::outcome(
        "buildkit.exported",
        format_args!("Export {} build records", if ids.is_empty() { "every".to_string() } else { ids.len().to_string() }),
        &[],
        &result,
    );
    result
}

/// Imports a `.dockerbuild` file into Docker Desktop. Returns Docker Desktop's link to it.
#[crate::telemetry::command]
pub async fn buildkit_history_import(state: State<'_, AppState>, engine: EngineKind, path: String) -> EngineResult<Option<String>> {
    let backend = state.backend_for(engine)?;
    let ability = ability(&backend).await?;
    if !ability.import {
        return Err(EngineError::Unsupported(ability.import_reason.unwrap_or_else(|| "This Buildx can't import builds.".into())));
    }
    let result = backend.run(backend.args_history_import(&path)?, ACTION_TIMEOUT).await;
    telemetry::outcome("buildkit.imported", "Import a build into Docker Desktop", &[], &result);
    Ok(buildkit_history::imported_link(&result?))
}

/// Removes one record from BuildKit's history; the image it built stays.
#[crate::telemetry::command]
pub async fn buildkit_history_remove(state: State<'_, AppState>, engine: EngineKind, builder: Option<String>, id: String) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    refuse_unsafe(&backend, builder.as_deref()).await?;
    let result = backend.run(backend.args_history_remove(builder.as_deref(), &id)?, ACTION_TIMEOUT).await.map(drop);
    telemetry::outcome("buildkit.removed", "Remove a build record", &[], &result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_look_like_build_ids() {
        let id = random_id().unwrap();
        assert_eq!(id.len(), 36);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        assert_ne!(id, random_id().unwrap());
    }

    #[test]
    fn finds_bake_files_beside_a_file_or_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("quayside-bake-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("docker-bake.hcl"), "group \"default\" {}").unwrap();
        let folder = folder_of(&dir.display().to_string()).unwrap();
        assert_eq!((folder.folder.as_str(), folder.files.len()), (dir.to_string_lossy().as_ref(), 1));
        let beside = folder_of(&dir.join("docker-bake.hcl").display().to_string()).unwrap();
        assert_eq!(beside.folder, folder.folder);
        assert!(folder_of("relative").is_err() && folder_of(&dir.join("missing.hcl").display().to_string()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
