//! The Tauri commands for save points and backups. Long work runs as a job the Activity panel can
//! cancel, and reports over a Channel.

use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Channel};

use super::{
    Hold, SavePoint, Settings, Taken,
    backup::{self, Found, Imported, Into, Passphrase, Transfer},
    keys::{self, Keyring},
    oci::{self, Remote},
    points::{self, Plan, Restored, Target, View},
    schedule::{self, Draft},
    store::{self, Backup, Key, Run, Schedule},
};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
    telemetry,
};

/// Runs `work` as the job `job_id`, with its token, and always ends the job.
async fn job<T, F, Fut>(state: &AppState, job_id: &str, work: F) -> EngineResult<T>
where
    F: FnOnce(tokio_util::sync::CancellationToken) -> Fut,
    Fut: std::future::Future<Output = EngineResult<T>>,
{
    let token = state.start_job(job_id)?;
    let result = Box::pin(work(token)).await;
    state.finish_job(job_id);
    result
}

#[crate::telemetry::command]
pub async fn savepoints_list(state: State<'_, AppState>, engine: EngineKind, volume: Option<String>) -> EngineResult<View> {
    let backend = state.backend_for(engine)?;
    points::list(&backend, &state.data_dir(), volume.as_deref()).await
}

/// Takes a save point of one volume, holding its containers as asked.
#[crate::telemetry::command]
pub async fn savepoint_take(
    state: State<'_, AppState>,
    engine: EngineKind,
    volume: String,
    hold: Hold,
    note: Option<String>,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<SavePoint> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let result = job(&state, &job_id, |token| async move {
        points::take_manual(&backend, &dir, &volume, hold, note.as_deref(), &token, &mut |line| drop(on_output.send(line))).await
    })
    .await;
    telemetry::outcome("savepoint.taken", "Take a save point", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

/// Takes save points of every volume an app's containers mount, together.
#[crate::telemetry::command]
pub async fn savepoint_take_app(
    state: State<'_, AppState>,
    engine: EngineKind,
    app: String,
    hold: Hold,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<Taken> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let result =
        job(&state, &job_id, |token| async move { points::take_app(&backend, &dir, &app, hold, &token, &mut |line| drop(on_output.send(line))).await }).await;
    telemetry::outcome("savepoint.app", "Take an app's save point", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

/// What restoring would replace and stop, for the confirmation.
#[crate::telemetry::command]
pub async fn savepoint_restore_plan(state: State<'_, AppState>, engine: EngineKind, target: Target) -> EngineResult<Plan> {
    let backend = state.backend_for(engine)?;
    points::plan(&backend, &state.data_dir(), &target).await
}

#[crate::telemetry::command]
pub async fn savepoint_restore(
    state: State<'_, AppState>,
    engine: EngineKind,
    target: Target,
    keep: bool,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<Restored> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let result =
        job(&state, &job_id, |token| async move { points::restore(&backend, &dir, &target, keep, &token, &mut |line| drop(on_output.send(line))).await }).await;
    telemetry::outcome("savepoint.restored", "Restore a save point", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

#[crate::telemetry::command]
pub async fn savepoint_delete(state: State<'_, AppState>, engine: EngineKind, ids: Vec<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let result = points::delete(&backend, &state.data_dir(), &ids).await;
    telemetry::outcome("savepoint.deleted", format_args!("Delete {} save points", ids.len()), &[("quayside.engine", engine.display_name().into())], &result);
    result
}

#[crate::telemetry::command]
pub fn savepoint_settings(state: State<'_, AppState>) -> Settings {
    store::settings(&state.data_dir())
}

#[crate::telemetry::command]
pub fn savepoint_settings_save(state: State<'_, AppState>, settings: Settings) -> EngineResult<Settings> {
    let settings = settings.clamped();
    store::update(&state.data_dir(), |s| s.settings = settings.clone())?;
    Ok(settings)
}

// ───────────── Backups ─────────────

/// Where a backup goes.
#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum To {
    Folder { folder: String },
    Registry { reference: String },
}

/// How a backup is encrypted: with a passphrase the credential store keeps (`key`), or a new one.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Encrypt {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
    /// Keep a new passphrase in the credential store, so restores on this PC don't ask for it.
    #[serde(default)]
    pub remember: bool,
}

fn passphrase(state: &AppState, volume: &str, encrypt: Option<Encrypt>) -> EngineResult<Option<Passphrase>> {
    let Some(encrypt) = encrypt else { return Ok(None) };
    if let Some(typed) = encrypt.passphrase.as_deref().filter(|p| !p.is_empty()) {
        let secret = keys::secret(typed)?;
        let key = if encrypt.remember { Some(keys::remember(&state.data_dir(), &Keyring, volume, typed)?) } else { None };
        return Ok(Some(Passphrase { key, secret }));
    }
    // A passphrase kept already: the one named, or the newest made for this volume.
    let key = encrypt
        .key
        .or_else(|| keys::latest_for(&state.data_dir(), volume))
        .ok_or_else(|| EngineError::InvalidInput("Enter a passphrase to encrypt the backup with.".into()))?;
    let secret = keys::passphrase(&Keyring, &key)?
        .ok_or_else(|| EngineError::InvalidInput("That passphrase is gone from the credential store. Enter a new one.".into()))?;
    Ok(Some(Passphrase { key: Some(key), secret }))
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn backup_run(
    state: State<'_, AppState>,
    engine: EngineKind,
    volume: String,
    to: To,
    encrypt: Option<Encrypt>,
    stop: bool,
    job_id: String,
    on_progress: Channel<Transfer>,
) -> EngineResult<Backup> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let passphrase = passphrase(&state, &volume, encrypt)?;
    let result = job(&state, &job_id, |token| async move {
        let report = &mut |p: Transfer| drop(on_progress.send(p));
        match to {
            To::Folder { folder } => {
                backup::to_folder(&backend, &dir, &volume, &backup::folder(&folder)?, passphrase, stop, None, &token, report).await.map(|(b, _)| b)
            }
            To::Registry { reference } => oci::push(&backend, &dir, &volume, &reference, passphrase, stop, &token, report).await,
        }
    })
    .await;
    telemetry::outcome("backup.made", "Back up a volume", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

/// Whether Quayside can push to a repository, before a backup is sent there.
#[crate::telemetry::command]
pub async fn backup_probe(reference: String, volume: String) -> EngineResult<String> {
    oci::probe(&reference, &volume).await
}

/// Where an import reads from.
#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum From {
    File { path: String },
    Registry { reference: String },
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Inspected {
    File(Found),
    Registry(Remote),
}

#[crate::telemetry::command]
pub async fn backup_inspect(from: From) -> EngineResult<Inspected> {
    match from {
        From::File { path } => {
            tokio::task::spawn_blocking(move || backup::inspect_file(&Keyring, &path)).await.map_err(|e| EngineError::Io(e.to_string()))?.map(Inspected::File)
        }
        From::Registry { reference } => oci::inspect(&Keyring, &reference).await.map(Inspected::Registry),
    }
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn backup_import(
    state: State<'_, AppState>,
    engine: EngineKind,
    from: From,
    into: Into,
    passphrase: Option<String>,
    job_id: String,
    on_progress: Channel<Transfer>,
) -> EngineResult<Imported> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let secret = passphrase.filter(|p| !p.is_empty()).map(age::secrecy::SecretString::from);
    let result = job(&state, &job_id, |token| async move {
        let report = &mut |p: Transfer| drop(on_progress.send(p));
        match from {
            From::File { path } => backup::import_file(&backend, &dir, &Keyring, &path, &into, secret, &token, report).await,
            From::Registry { reference } => oci::import(&backend, &dir, &Keyring, &reference, &into, secret, &token, report).await,
        }
    })
    .await;
    telemetry::outcome("backup.imported", "Import a backup", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

/// The backups Quayside made, newest first, for an engine and maybe one volume.
#[crate::telemetry::command]
pub fn backups_list(state: State<'_, AppState>, engine: EngineKind, volume: Option<String>) -> Vec<Backup> {
    store::load(&state.data_dir()).backups.into_iter().filter(|b| b.engine == engine && volume.as_deref().is_none_or(|v| b.volume == v)).collect()
}

#[crate::telemetry::command]
pub fn backup_schedules(state: State<'_, AppState>) -> Vec<Schedule> {
    store::load(&state.data_dir()).schedules
}

#[crate::telemetry::command]
pub fn backup_schedule_save(state: State<'_, AppState>, draft: Draft) -> EngineResult<Schedule> {
    schedule::save(&state.data_dir(), &Keyring, &draft)
}

#[crate::telemetry::command]
pub fn backup_schedule_remove(state: State<'_, AppState>, id: String) -> EngineResult<()> {
    schedule::remove(&state.data_dir(), &id)
}

/// Runs a schedule now, without changing when it runs next.
#[crate::telemetry::command]
pub async fn backup_schedule_run(state: State<'_, AppState>, id: String) -> EngineResult<Run> {
    schedule::run(&state.data_dir(), &id).await
}

#[crate::telemetry::command]
pub fn backup_keys(state: State<'_, AppState>) -> Vec<Key> {
    store::load(&state.data_dir()).keys
}

#[crate::telemetry::command]
pub fn backup_key_forget(state: State<'_, AppState>, id: String) -> EngineResult<()> {
    keys::forget(&state.data_dir(), &Keyring, &id)
}
