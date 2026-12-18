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
    streams,
};

pub const EVENT_ACTIVE: &str = "engine://active";

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveEngine {
    pub kind: EngineKind,
    pub generation: u64,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Settings {
    engine: Option<EngineKind>,
}

pub struct AppState {
    active: RwLock<Option<(Backend, u64)>>,
    generation: AtomicU64,
    jobs: Mutex<HashMap<String, CancellationToken>>,
    events: Mutex<Option<CancellationToken>>,
    settings_path: PathBuf,
}

impl AppState {
    pub fn new(settings_path: PathBuf) -> Self {
        Self { active: RwLock::new(None), generation: AtomicU64::new(0), jobs: Mutex::new(HashMap::new()), events: Mutex::new(None), settings_path }
    }

    pub fn active(&self) -> Option<ActiveEngine> {
        self.active.read().unwrap().as_ref().map(|(b, g)| ActiveEngine { kind: b.kind, generation: *g })
    }

    /// Returns the backend for `engine` only if it is still the active engine, so a request
    /// issued before an engine switch can never run against the newly selected engine.
    pub fn backend_for(&self, engine: EngineKind) -> EngineResult<Backend> {
        match self.active.read().unwrap().as_ref() {
            None => Err(EngineError::NoEngine),
            Some((b, _)) if b.kind != engine => Err(EngineError::EngineChanged),
            Some((b, _)) => Ok(b.clone()),
        }
    }

    pub fn activate(&self, app: &AppHandle, backend: Backend) -> ActiveEngine {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let kind = backend.kind;
        *self.active.write().unwrap() = Some((backend.clone(), generation));

        let cancel = CancellationToken::new();
        if let Some(previous) = self.events.lock().unwrap().replace(cancel.clone()) {
            previous.cancel();
        }
        streams::watch_events(app.clone(), backend, generation, cancel);
        self.save(Some(kind));

        let active = ActiveEngine { kind, generation };
        let _ = app.emit(EVENT_ACTIVE, active);
        active
    }

    /// Quayside's own data folder, next to its settings file.
    pub fn data_dir(&self) -> PathBuf {
        self.settings_path.parent().map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
    }

    pub fn saved_engine(&self) -> Option<EngineKind> {
        std::fs::read_to_string(&self.settings_path).ok().and_then(|s| serde_json::from_str::<Settings>(&s).ok()).and_then(|s| s.engine)
    }

    fn save(&self, engine: Option<EngineKind>) {
        if let Some(dir) = self.settings_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(&Settings { engine }) {
            let _ = std::fs::write(&self.settings_path, json);
        }
    }

    pub fn start_job(&self, id: &str) -> EngineResult<CancellationToken> {
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.contains_key(id) {
            return Err(EngineError::InvalidInput("That job is already running.".into()));
        }
        let token = CancellationToken::new();
        jobs.insert(id.to_string(), token.clone());
        Ok(token)
    }

    pub fn finish_job(&self, id: &str) {
        self.jobs.lock().unwrap().remove(id);
    }

    pub fn job_running(&self, id: &str) -> bool {
        self.jobs.lock().unwrap().contains_key(id)
    }

    pub fn cancel_job(&self, id: &str) -> bool {
        match self.jobs.lock().unwrap().remove(id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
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
