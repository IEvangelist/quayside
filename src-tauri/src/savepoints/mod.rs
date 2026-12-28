//! Save points and backups of volumes (docs/specs/w2-volume-backups.md).
//!
//! A save point is a copy of a volume in a hidden volume on the same engine, taken in seconds and
//! restored in place (`copy`, `points`). Quayside takes one on its own before something recreates a
//! container that mounts a volume: Apply Changes, an image update, or an agent changing an app.
//! Every caller goes through [`before`] (or [`guarding`], which collects what an Apply Changes
//! takes), within the limits in Settings, and never fills the engine's disk.
//!
//! A backup leaves the engine: a tar stream from a helper, compressed with zstd and, when asked,
//! encrypted with age, to a folder with a manifest beside it (`backup`) or to a registry as an OCI
//! artifact (`oci`). Schedules back a volume up to a folder every hour, day or week (`schedule`).

mod backup;
pub mod commands;
mod copy;
mod keys;
mod oci;
mod pipeline;
mod points;
mod schedule;
mod store;

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::{
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

pub use backup::{Into as ImportTo, rfc3339};
pub use copy::{LABEL, is_save_point};
pub use points::{Target, list, plan, restore, take_app, take_manual};
pub use store::{Hold, SavePoint, Settings, Trigger};

/// Whether the credential store keeps a backup passphrase for `volume`, so an encrypted backup
/// needs none typed.
pub fn kept_passphrase(data_dir: &std::path::Path, volume: &str) -> bool {
    keys::latest_for(data_dir, volume).is_some()
}

use crate::{
    engine::{Backend, ContainerAction, ObjectType, model::EngineKind},
    locks::LockExt,
};

/// Sent when Quayside took (or skipped) save points on its own, for the toast with Restore.
pub const EVENT_TAKEN: &str = "savepoint://taken";
/// Sent when save points, backups or schedules changed, so open lists read them again.
pub const EVENT_CHANGED: &str = "savepoint://changed";
/// A scheduled backup started or ended, for Activity.
pub const EVENT_JOB: &str = "savepoint://job";

static DATA: OnceLock<PathBuf> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Where the state file lives, and the window events go to. Starts the backup schedules.
pub fn init(data_dir: PathBuf, app: AppHandle) {
    let _ = DATA.set(data_dir);
    let _ = APP.set(app);
    schedule::start();
}

pub(crate) fn data_dir() -> PathBuf {
    DATA.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("quayside-savepoints"))
}

pub(crate) fn now_ms() -> u64 {
    crate::engine::build::now_ms()
}

fn emit<T: Serialize + Clone>(event: &str, payload: T) {
    if let Some(app) = APP.get() {
        let _ = app.emit(event, payload);
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Changed {
    engine: EngineKind,
}

pub(crate) fn changed(engine: EngineKind) {
    emit(EVENT_CHANGED, Changed { engine });
}

/// A volume a save point wasn't taken of, and why.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    pub volume: String,
    pub reason: String,
}

/// What a round of automatic save points took and skipped.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Taken {
    pub taken: Vec<SavePoint>,
    pub skipped: Vec<Skip>,
}

impl Taken {
    pub fn is_empty(&self) -> bool {
        self.taken.is_empty() && self.skipped.is_empty()
    }

    /// One line per volume, for a job's log.
    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.taken.iter().map(|p| format!("save point of {} taken: {}", p.volume, p.id)).collect();
        lines.extend(self.skipped.iter().map(|s| format!("no save point of {}: {}", s.volume, s.reason)));
        lines
    }

    /// A sentence for an outcome, such as an image update's: the save points taken, if any.
    pub fn summary(&self) -> Option<String> {
        match self.taken.as_slice() {
            [] => None,
            [one] => Some(format!("Save point of {} taken ({}).", one.volume, one.id)),
            many => Some(format!("Save points taken of {}.", many.iter().map(|p| p.volume.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    fn extend(&mut self, other: Taken) {
        self.taken.extend(other.taken);
        self.skipped.extend(other.skipped);
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct TakenEvent {
    engine: EngineKind,
    trigger: Trigger,
    group: Option<String>,
    taken: Vec<SavePoint>,
    skipped: Vec<Skip>,
}

fn announce(engine: EngineKind, trigger: &Trigger, group: Option<String>, taken: Taken) {
    if taken.is_empty() {
        return;
    }
    emit(EVENT_TAKEN, TakenEvent { engine, trigger: trigger.clone(), group, taken: taken.taken, skipped: taken.skipped });
    changed(engine);
}

/// An Apply Changes (or an agent's) in progress: what it should call its save points, and what
/// they took so far, announced together when it ends.
struct Guard {
    engine: EngineKind,
    trigger: Trigger,
    group: String,
    taken: Mutex<Taken>,
}

tokio::task_local! {
    static GUARD: Arc<Guard>;
}

pub(crate) fn new_group() -> String {
    format!("g{:x}{:04x}", now_ms(), rand_u16())
}

fn rand_u16() -> u16 {
    let mut bytes = [0u8; 2];
    let _ = getrandom::fill(&mut bytes);
    u16::from_le_bytes(bytes)
}

/// Runs `work` so that each container it recreates with a named volume gets a save point first
/// (`before_recreate`), all in one group, announced once when `work` ends.
pub fn guarding<F>(engine: EngineKind, trigger: Trigger, work: F) -> impl Future<Output = F::Output> + Send
where
    F: Future + Send,
    F::Output: Send,
{
    let guard = Arc::new(Guard { engine, trigger, group: new_group(), taken: Mutex::new(Taken::default()) });
    // Boxed before it's held, so the work's state isn't copied into this future's.
    let scoped = GUARD.scope(guard.clone(), Box::pin(work));
    async move {
        let out = scoped.await;
        let taken = std::mem::take(&mut *guard.taken.lock_safe());
        announce(guard.engine, &guard.trigger, Some(guard.group.clone()), taken);
        out
    }
}

/// Inside [`guarding`], the group its save points join and what it has taken so far, so an image
/// update can tell Roll Back which save points hold the data from before it.
pub fn guarded() -> Option<(String, Taken)> {
    GUARD.try_with(|g| (g.group.clone(), g.taken.lock_safe().clone())).ok()
}

/// Takes automatic save points of `volumes` before `trigger` changes them, within the limits in
/// Settings. It never fails the action that called it: what it couldn't take comes back (and is
/// announced) as skipped, with the reason. Inside [`guarding`] the save points join its group.
pub async fn before(backend: &Backend, trigger: Trigger, volumes: &[String], token: &CancellationToken) -> Taken {
    let guard = GUARD.try_with(Arc::clone).ok();
    let group = guard.as_ref().map(|g| g.group.clone()).unwrap_or_else(new_group);
    let taken = points::automatic(backend, &data_dir(), &trigger, volumes, &group, token).await;
    match guard {
        Some(g) => g.taken.lock_safe().extend(taken.clone()),
        None => announce(backend.kind, &trigger, Some(group), taken.clone()),
    }
    taken
}

/// Before a guarded Apply Changes removes a container to recreate it: stops it, so its data rests,
/// and takes save points of the named volumes it mounts. Does nothing outside [`guarding`], or when
/// automatic save points are off, or the container mounts no named volume.
pub async fn before_recreate(backend: &Backend, inspect: Option<&Value>, container: &str, token: &CancellationToken) -> Taken {
    let Ok(trigger) = GUARD.try_with(|g| g.trigger.clone()) else { return Taken::default() };
    if !store::settings(&data_dir()).automatic {
        return Taken::default();
    }
    let volumes = inspect.map(copy::named_volumes).unwrap_or_default();
    if volumes.is_empty() {
        return Taken::default();
    }
    let running = inspect.and_then(|i| i.pointer("/State/Running")).and_then(Value::as_bool).unwrap_or(false);
    if running {
        let _ = backend.container_action(container, ContainerAction::Stop).await;
    }
    before(backend, trigger, &volumes, token).await
}

/// The named volumes these containers mount, for callers that have containers rather than volumes.
pub async fn volumes_of(backend: &Backend, containers: &[String]) -> Vec<String> {
    let mut volumes = Vec::new();
    for c in containers {
        if let Ok(info) = backend.inspect(ObjectType::Container, c).await {
            for v in copy::named_volumes(&info) {
                if !volumes.contains(&v) {
                    volumes.push(v);
                }
            }
        }
    }
    volumes
}
