use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::{LockExt, RwLockExt},
    persist, streams,
};

pub const EVENT_ACTIVE: &str = "engine://active";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveEngine {
    pub kind: EngineKind,
    pub generation: u64,
    /// The remote engine in use, when it's on another computer (`engine::remote`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<crate::engine::remote::RemoteRef>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Settings {
    engine: Option<EngineKind>,
    /// The remote engine chosen, by id, when the engine is on another computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote: Option<String>,
}

pub struct AppState {
    active: RwLock<Option<(Backend, u64)>>,
    generation: AtomicU64,
    /// Held for all of `activate`, so two switches at once can't leave the newest generation on one
    /// engine and the event watcher or Docker API on another.
    switching: Mutex<()>,
    jobs: Mutex<HashMap<String, CancellationToken>>,
    events: Mutex<Option<CancellationToken>>,
    settings_path: PathBuf,
    /// Engines that detection calls ready but that failed when Quayside tried to use them, with the
    /// engine's error. Checked again only when asked.
    failed: Mutex<HashMap<EngineKind, Failure>>,
}

/// Why an engine failed when it was used, and what on this PC stops it, when Quayside knows.
#[derive(Clone, Debug)]
pub struct Failure {
    pub reason: String,
    pub blocker: Option<crate::host::Blocker>,
}

impl AppState {
    pub fn new(settings_path: PathBuf) -> Self {
        Self {
            active: RwLock::new(None),
            generation: AtomicU64::new(0),
            switching: Mutex::new(()),
            jobs: Mutex::new(HashMap::new()),
            events: Mutex::new(None),
            settings_path,
            failed: Mutex::new(HashMap::new()),
        }
    }

    pub fn failure(&self, kind: EngineKind) -> Option<Failure> {
        self.failed.lock_safe().get(&kind).cloned()
    }

    pub fn set_failure(&self, kind: EngineKind, reason: Option<Failure>) {
        let mut failed = self.failed.lock_safe();
        match reason {
            Some(r) => failed.insert(kind, r),
            None => failed.remove(&kind),
        };
    }

    pub fn active(&self) -> Option<ActiveEngine> {
        self.active.read_safe().as_ref().map(|(b, g)| ActiveEngine { kind: b.kind, generation: *g, remote: b.remote() })
    }

    /// The active engine's backend, for Resource saver, which stops and starts it.
    pub fn active_backend(&self) -> Option<Backend> {
        self.active.read_safe().as_ref().map(|(b, _)| b.clone())
    }

    /// Stops following the engine's events while it rests: reconnecting would wake it.
    pub fn pause_events(&self, generation: u64) {
        if self.active.read_safe().as_ref().is_some_and(|(_, g)| *g == generation)
            && let Some(events) = self.events.lock_safe().take()
        {
            events.cancel();
        }
    }

    /// Follows the engine's events again once it's awake, unless another engine is in use by now.
    pub fn resume_events(&self, app: &AppHandle, generation: u64) {
        let Some(backend) = self.active.read_safe().as_ref().filter(|(_, g)| *g == generation).map(|(b, _)| b.clone()) else { return };
        let cancel = CancellationToken::new();
        if let Some(previous) = self.events.lock_safe().replace(cancel.clone()) {
            previous.cancel();
        }
        streams::watch_events(app.clone(), backend, generation, cancel);
    }

    /// Returns the backend for `engine` only if it is still the active engine, so a request
    /// issued before an engine switch can never run against the newly selected engine.
    pub fn backend_for(&self, engine: EngineKind) -> EngineResult<Backend> {
        match self.active.read_safe().as_ref() {
            None => Err(EngineError::NoEngine),
            Some((b, _)) if b.kind != engine => Err(EngineError::EngineChanged),
            Some((b, _)) if b.kind == EngineKind::WindowsContainers => crate::engine::windows::check_on().map(|()| b.clone()),
            Some((b, _)) => Ok(b.clone()),
        }
    }

    pub fn activate(&self, app: &AppHandle, backend: Backend) -> ActiveEngine {
        let _switching = self.switching.lock_safe();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let kind = backend.kind;
        // Watching follows one engine's containers, so switching ends it (each app's choice is kept).
        // Reconnecting to the same engine leaves it running.
        if self.active.read_safe().as_ref().is_some_and(|(b, _)| !crate::engine::remote::same_engine(b, &backend)) {
            let name = backend.remote().map(|r| r.name).unwrap_or_else(|| kind.display_name().to_string());
            crate::watch::stop_all(app, &format!("Quayside switched to {name}"));
        }
        let replaced = self.active.write_safe().replace((backend.clone(), generation)).map(|(b, _)| b);
        // A remote engine that's no longer in use stops its endpoint and latency readings.
        crate::engine::remote::commands::activated(replaced.as_ref(), &backend);
        // A WSL distro held up for Docker Engine may go idle once another engine or distro is in use.
        if let Some(old) = replaced.filter(|b| b.kind != kind || crate::engine::wsl::distro_of(&b.prefix) != crate::engine::wsl::distro_of(&backend.prefix))
            && let Some(distro) = crate::engine::wsl::distro_of(&old.prefix).map(str::to_string)
        {
            tauri::async_runtime::spawn(crate::telemetry::propagate(async move { crate::engine::wsl::release(&old.exe, &distro).await }));
        }
        backend.keep_alive();
        // Distros reach Docker Engine in a distro directly while it's the engine.
        crate::distros::engine_changed(app, &backend);

        let remote = backend.remote();
        let cancel = CancellationToken::new();
        if let Some(previous) = self.events.lock_safe().replace(cancel.clone()) {
            previous.cancel();
        }
        streams::watch_events(app.clone(), backend.clone(), generation, cancel);
        self.save(Some(kind), remote.as_ref().map(|r| r.id.clone()));
        crate::saver::activated(app, &backend, generation);
        crate::usb::activated(&backend);

        let active = ActiveEngine { kind, generation, remote };
        let _ = app.emit(EVENT_ACTIVE, active.clone());
        crate::dockerapi::engine_changed(app);
        active
    }

    /// Quayside's own data folder, next to its settings file.
    pub fn data_dir(&self) -> PathBuf {
        self.settings_path.parent().map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
    }

    pub fn saved_engine(&self) -> Option<EngineKind> {
        persist::load_json::<Settings>(&self.settings_path).and_then(|s| s.engine)
    }

    /// The remote engine chosen last time, by id, when the choice was one.
    pub fn saved_remote(&self) -> Option<String> {
        persist::load_json::<Settings>(&self.settings_path).and_then(|s| s.remote)
    }

    /// The engine is already active when this runs, so a failed save is logged rather than failing the switch.
    fn save(&self, engine: Option<EngineKind>, remote: Option<String>) {
        if let Err(e) = persist::write_json(&self.settings_path, &Settings { engine, remote }) {
            crate::telemetry::warn("save settings", self.settings_path.display(), &format!("Couldn't save the chosen engine: {e}"));
        }
    }

    pub fn start_job(&self, id: &str) -> EngineResult<CancellationToken> {
        let mut jobs = self.jobs.lock_safe();
        if jobs.contains_key(id) {
            return Err(EngineError::InvalidInput("That job is already running.".into()));
        }
        let token = CancellationToken::new();
        jobs.insert(id.to_string(), token.clone());
        Ok(token)
    }

    pub fn finish_job(&self, id: &str) {
        self.jobs.lock_safe().remove(id);
    }

    pub fn job_running(&self, id: &str) -> bool {
        self.jobs.lock_safe().contains_key(id)
    }

    pub fn running_jobs(&self) -> usize {
        self.jobs.lock_safe().len()
    }

    pub fn cancel_job(&self, id: &str) -> bool {
        match self.jobs.lock_safe().remove(id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// Cancels every running job and the event stream, which stops their processes. Used on exit.
    pub fn cancel_all(&self) {
        for (_, token) in self.jobs.lock_safe().drain() {
            token.cancel();
        }
        if let Some(events) = self.events.lock_safe().take() {
            events.cancel();
        }
    }
}

/// Picks the engine to activate at startup without ever switching silently: keep the saved
/// choice if it's ready, otherwise auto-select only when exactly one engine is ready.
pub fn choose_engine(saved: Option<EngineKind>, ready: &[EngineKind]) -> Option<EngineKind> {
    match saved {
        Some(s) if ready.contains(&s) => Some(s),
        Some(_) => None,
        None if ready.len() == 1 => Some(ready[0]),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineKind::*;

    #[test]
    fn reads_settings_written_by_0_1_0() {
        let s: Settings = serde_json::from_str(include_str!("../tests/fixtures/v0.1.0/settings.json")).unwrap();
        assert_eq!(s.engine, Some(Wslc));
        assert_eq!(s.remote, None);
    }

    #[test]
    fn reads_a_remote_engine_choice() {
        let s: Settings = crate::persist::fixtures::load("v0.12.0/settings-remote.json");
        assert_eq!(s.engine, Some(Docker));
        assert_eq!(s.remote.as_deref(), Some("3f9a0c1e"));
    }

    #[test]
    fn reads_windows_containers_as_the_engine_in_use() {
        let s: Settings = crate::persist::fixtures::load("v0.12.0/settings-windows.json");
        assert_eq!(s.engine, Some(WindowsContainers));
        assert_eq!(serde_json::to_value(WindowsContainers).unwrap(), "windows", "the id every file and the window use");
    }

    #[test]
    fn work_on_windows_containers_stops_once_their_flag_is_off() {
        let state = AppState::new(std::env::temp_dir().join("quayside-test-settings-windows.json"));
        *state.active.write().unwrap() = Some((Backend { kind: WindowsContainers, exe: "docker.exe".into(), prefix: Vec::new() }, 1));
        match state.backend_for(WindowsContainers) {
            Ok(b) => assert!(crate::engine::windows::listed(), "{b:?}"),
            Err(e) => assert!(!crate::engine::windows::listed() && e.to_string().contains("Windows containers"), "{e}"),
        }
    }

    #[test]
    fn startup_choice_never_switches_silently() {
        assert_eq!(choose_engine(Some(Podman), &[Wslc, Podman]), Some(Podman));
        assert_eq!(choose_engine(Some(Podman), &[Wslc]), None, "saved engine not ready: ask instead of switching");
        assert_eq!(choose_engine(None, &[Wslc]), Some(Wslc));
        assert_eq!(choose_engine(None, &[Wslc, Podman]), None, "both ready and no preference: ask");
        assert_eq!(choose_engine(None, &[]), None);
    }

    #[test]
    fn requests_are_scoped_to_the_active_engine() {
        let state = AppState::new(std::env::temp_dir().join("quayside-test-settings.json"));
        assert!(matches!(state.backend_for(Wslc), Err(EngineError::NoEngine)));
        *state.active.write().unwrap() = Some((Backend { kind: Wslc, exe: "wslc.exe".into(), prefix: Vec::new() }, 1));
        assert!(state.backend_for(Wslc).is_ok());
        assert!(matches!(state.backend_for(Podman), Err(EngineError::EngineChanged)));
    }

    #[test]
    fn jobs_are_unique_and_cancellable() {
        let state = AppState::new(std::env::temp_dir().join("quayside-test-settings.json"));
        let token = state.start_job("pull-1").unwrap();
        assert!(state.start_job("pull-1").is_err());
        assert!(state.cancel_job("pull-1"));
        assert!(token.is_cancelled());
        assert!(!state.cancel_job("pull-1"));
    }
}
