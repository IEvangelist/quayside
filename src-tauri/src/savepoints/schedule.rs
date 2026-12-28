//! Backup schedules: a volume backed up to a folder every hour, day or week, keeping the newest few
//! there. One task sleeps until the next backup is due, so nothing touches an engine until then; a
//! backup missed while Quayside was closed runs a minute after it starts. Each run shows in
//! Activity, and a failure says so wherever you are.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::Manager;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::{
    APP, EVENT_JOB, backup, changed, data_dir, emit,
    keys::{self, Keyring, Vault},
    now_ms,
    points::bytes_text,
    store::{self, Every, Run, RunStatus, Schedule},
};
use crate::{
    engine::{
        self,
        error::{EngineError, EngineResult},
        model::{EngineKind, EngineState},
        volumes::volume_name,
    },
    locks::LockExt,
    state::AppState,
};

/// After startup, the wait before catching up on missed backups.
const SETTLE: Duration = Duration::from_secs(60);
/// The longest the runner sleeps before looking at the clock again, which a sleeping PC skews.
const NAP: Duration = Duration::from_secs(3600);

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Schedules running now, so the runner and Run Now never run one twice at once.
static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// When a schedule runs next after running at `at_ms`: one period on from when it was due, or from
/// now when it's fallen behind (a PC that slept through a few).
pub fn next_after(due_ms: u64, at_ms: u64, every: Every) -> u64 {
    let next = due_ms.saturating_add(every.ms());
    if next > at_ms { next } else { at_ms.saturating_add(every.ms()) }
}

/// The soonest an enabled schedule is due.
pub fn soonest(schedules: &[Schedule]) -> Option<u64> {
    schedules.iter().filter(|s| s.enabled).map(|s| s.next_ms).min()
}

/// Starts the runner, once. It waits a minute before catching up, so startup stays quick.
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(SETTLE).await;
        loop {
            let dir = data_dir();
            let now = now_ms();
            let due: Vec<Schedule> = store::load(&dir).schedules.into_iter().filter(|s| s.enabled && s.next_ms <= now).collect();
            for schedule in due {
                let _ = run(&dir, &schedule.id).await;
            }
            let wait = match soonest(&store::load(&dir).schedules) {
                Some(next) => Duration::from_millis(next.saturating_sub(now_ms())).min(NAP),
                None => NAP,
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = wake().notified() => {}
            }
        }
    });
}

/// A scheduled backup's job, for Activity.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "phase", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum JobEvent {
    Started { job_id: String, engine: EngineKind, title: String },
    Progress { job_id: String, line: String },
    Finished { job_id: String, engine: EngineKind, title: String, status: RunStatus, message: String, schedule: String, volume: String },
}

/// The engine's backend when it's ready, or why it isn't. One that Resource saver rested wakes for
/// the backup.
async fn ready(kind: EngineKind) -> Result<engine::Backend, String> {
    if crate::saver::resting(kind) {
        crate::saver::wake_for(crate::saver::Waker::Schedule, Duration::from_secs(90)).await?;
    }
    if let Some(state) = APP.get().and_then(|a| a.try_state::<AppState>())
        && let Ok(backend) = state.backend_for(kind)
    {
        return Ok(backend);
    }
    let detection = engine::detect(kind).await;
    match (&detection.state, detection.backend()) {
        (EngineState::Ready { .. }, Some(backend)) => Ok(backend),
        (state, _) => Err(format!("{} wasn't running: {}", kind.display_name(), state.summary())),
    }
}

fn job_token(job_id: &str) -> CancellationToken {
    APP.get().and_then(|a| a.try_state::<AppState>()).and_then(|s| s.start_job(job_id).ok()).unwrap_or_default()
}

fn job_done(job_id: &str) {
    if let Some(state) = APP.get().and_then(|a| a.try_state::<AppState>()) {
        state.finish_job(job_id);
    }
}

/// Runs one schedule now: backs up, removes what it wrote beyond the ones it keeps, and records
/// how it went.
pub async fn run(data_dir: &Path, id: &str) -> EngineResult<Run> {
    let schedule =
        store::load(data_dir).schedules.into_iter().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That schedule is gone.".into()))?;
    if !RUNNING.lock_safe().insert(schedule.id.clone()) {
        return Err(EngineError::InvalidInput(format!("The backup of {} is running already.", schedule.volume)));
    }
    let job_id = format!("backup-{}-{}", schedule.id, now_ms());
    let title = format!("Back up {} on schedule", schedule.volume);
    emit(EVENT_JOB, JobEvent::Started { job_id: job_id.clone(), engine: schedule.engine, title: title.clone() });
    let token = job_token(&job_id);
    let started = now_ms();
    let outcome = run_one(data_dir, &schedule, &token, &job_id, &Keyring).await;
    job_done(&job_id);
    RUNNING.lock_safe().remove(&schedule.id);
    let at = now_ms();
    let run = match outcome {
        Ok((file, bytes, removed)) => {
            let kept = if removed.is_empty() { String::new() } else { format!(" Removed {} older.", removed.len()) };
            Run {
                at_ms: at,
                status: RunStatus::Done,
                message: format!("Backed up {} ({}).{kept}", schedule.volume, bytes_text(bytes)),
                file: Some(file),
                bytes: Some(bytes),
            }
        }
        Err(Skipped(reason)) => Run { at_ms: at, status: RunStatus::Skipped, message: reason, file: None, bytes: None },
        Err(Failed(e)) => Run {
            at_ms: at,
            status: if matches!(e, EngineError::Cancelled) { RunStatus::Skipped } else { RunStatus::Failed },
            message: e.to_string(),
            file: None,
            bytes: None,
        },
    };
    store::update(data_dir, |s| {
        if let Some(found) = s.schedules.iter_mut().find(|s| s.id == schedule.id) {
            found.last = Some(run.clone());
            found.next_ms = next_after(found.next_ms.min(started), at, found.every);
        }
    })?;
    emit(
        EVENT_JOB,
        JobEvent::Finished {
            job_id,
            engine: schedule.engine,
            title,
            status: run.status,
            message: run.message.clone(),
            schedule: schedule.id.clone(),
            volume: schedule.volume.clone(),
        },
    );
    changed(schedule.engine);
    wake().notify_one();
    Ok(run)
}

enum Outcome {
    Skipped(String),
    Failed(EngineError),
}
use Outcome::{Failed, Skipped};

impl From<EngineError> for Outcome {
    fn from(e: EngineError) -> Self {
        Failed(e)
    }
}

async fn run_one(
    data_dir: &Path,
    schedule: &Schedule,
    token: &CancellationToken,
    job_id: &str,
    vault: &dyn Vault,
) -> Result<(String, u64, Vec<String>), Outcome> {
    let folder = Path::new(&schedule.folder);
    if !folder.is_dir() {
        return Err(Skipped(format!("{} isn't there. Connect the drive it's on, or choose another folder.", schedule.folder)));
    }
    let backend = ready(schedule.engine).await.map_err(Skipped)?;
    let passphrase = match &schedule.key {
        Some(key) => match keys::passphrase(vault, key)? {
            Some(secret) => Some(backup::Passphrase { key: Some(key.clone()), secret }),
            None => {
                return Err(Failed(EngineError::InvalidInput("Its passphrase is gone from the credential store. Edit the schedule to set one again.".into())));
            }
        },
        None => None,
    };
    let (backup, _) = backup::to_folder(&backend, data_dir, &schedule.volume, folder, passphrase, schedule.stop, Some(&schedule.id), token, &mut |progress| {
        emit(EVENT_JOB, JobEvent::Progress { job_id: job_id.to_string(), line: backup::transfer_line(&progress) })
    })
    .await?;
    let removed = backup::rotate(folder, &schedule.id, schedule.keep);
    let file = match &backup.destination {
        store::Destination::Folder { file } => file.clone(),
        store::Destination::Registry { reference, .. } => reference.clone(),
    };
    Ok((file, backup.bytes, removed))
}

/// A schedule as Settings or the Backups tab sends it.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: Option<String>,
    pub engine: EngineKind,
    pub volume: String,
    pub folder: String,
    pub every: Every,
    pub keep: u32,
    /// Encrypt with this new passphrase.
    #[serde(default)]
    pub passphrase: Option<String>,
    /// Or with one the credential store keeps already.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub encrypt: bool,
    #[serde(default)]
    pub stop: bool,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

fn new_id() -> String {
    let mut bytes = [0u8; 6];
    let _ = getrandom::fill(&mut bytes);
    format!("s{}", super::pipeline::hex(&bytes))
}

/// Saves a new schedule or changes one. A new one runs right away, so its first backup shows.
pub fn save(data_dir: &Path, vault: &dyn Vault, draft: &Draft) -> EngineResult<Schedule> {
    let volume = volume_name(&draft.volume)?;
    let folder = backup::folder(&draft.folder)?;
    if !(1..=100).contains(&draft.keep) {
        return Err(EngineError::InvalidInput("Keep between 1 and 100 backups.".into()));
    }
    let key = match (draft.encrypt, draft.passphrase.as_deref().filter(|p| !p.is_empty()), draft.key.as_deref()) {
        (false, _, _) => None,
        (true, Some(typed), _) => Some(keys::remember(data_dir, vault, &volume, typed)?),
        (true, None, Some(id)) if store::load(data_dir).keys.iter().any(|k| k.id == id) => Some(id.to_string()),
        (true, None, _) => return Err(EngineError::InvalidInput("Enter a passphrase to encrypt these backups with.".into())),
    };
    let now = now_ms();
    let saved = store::update(data_dir, |s| {
        let existing = draft.id.as_deref().and_then(|id| s.schedules.iter().position(|x| x.id == id));
        let schedule = match existing {
            Some(i) => {
                let old = &s.schedules[i];
                let next_ms = if old.every == draft.every { old.next_ms } else { old.last.as_ref().map_or(now, |l| next_after(l.at_ms, now, draft.every)) };
                Schedule {
                    folder: folder.display().to_string(),
                    every: draft.every,
                    keep: draft.keep,
                    key: key.clone(),
                    stop: draft.stop,
                    enabled: draft.enabled,
                    next_ms: if draft.enabled && !old.enabled { now } else { next_ms },
                    ..old.clone()
                }
            }
            None => Schedule {
                id: new_id(),
                engine: draft.engine,
                volume: volume.clone(),
                folder: folder.display().to_string(),
                every: draft.every,
                keep: draft.keep,
                key: key.clone(),
                stop: draft.stop,
                enabled: draft.enabled,
                created_ms: now,
                next_ms: now,
                last: None,
            },
        };
        match existing {
            Some(i) => s.schedules[i] = schedule.clone(),
            None => s.schedules.push(schedule.clone()),
        }
        schedule
    })?;
    changed(saved.engine);
    wake().notify_one();
    Ok(saved)
}

/// Stops a schedule for good. The backups it made stay in their folder.
pub fn remove(data_dir: &Path, id: &str) -> EngineResult<()> {
    let engine = store::update(data_dir, |s| {
        let engine = s.schedules.iter().find(|x| x.id == id).map(|x| x.engine);
        s.schedules.retain(|x| x.id != id);
        engine
    })?;
    if let Some(engine) = engine {
        changed(engine);
    }
    wake().notify_one();
    Ok(())
}
