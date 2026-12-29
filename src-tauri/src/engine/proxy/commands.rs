//! The commands behind Settings > Network's Engines and Containers rows.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use tauri::State;

use super::{
    containers::{self, ContainersView},
    engines::{self, EngineNetwork},
};
use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    http::settings::NetworkSettings,
    locks::LockExt,
    state::AppState,
};

fn io(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

/// How long an engine found for a row is kept: finding one runs its CLI.
const DETECTED_TTL: Duration = Duration::from_secs(60);

type Detected = HashMap<EngineKind, (Instant, Result<Backend, String>)>;
static DETECTED: Mutex<Option<Detected>> = Mutex::new(None);

/// The engine's backend: the active one, or another that's ready now. `Err` has the reason it isn't.
pub(crate) async fn backend(state: &AppState, engine: EngineKind, refresh: bool) -> Result<Backend, String> {
    if let Ok(backend) = state.backend_for(engine) {
        return Ok(backend);
    }
    if !refresh
        && let Some((at, found)) = DETECTED.lock_safe().as_ref().and_then(|all| all.get(&engine)).cloned()
        && at.elapsed() < DETECTED_TTL
    {
        return found;
    }
    let detection = crate::engine::detect(engine).await;
    let found = match detection.backend().filter(|_| detection.state.is_ready()) {
        Some(backend) => Ok(backend),
        None => Err(detection.state.summary()),
    };
    DETECTED.lock_safe().get_or_insert_with(HashMap::new).insert(engine, (Instant::now(), found.clone()));
    found
}

/// One engine's proxy and certificates, for its row in Settings > Network. Kept for a minute
/// unless `refresh`; Settings asks when it opens, and nothing polls.
#[crate::telemetry::command]
pub async fn network_engine_status(state: State<'_, AppState>, engine: EngineKind, refresh: bool) -> EngineResult<EngineNetwork> {
    if !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("{} doesn't run on this computer.", engine.display_name())));
    }
    match engine {
        EngineKind::Wslc => return Ok(engines::wslc_state()),
        EngineKind::Apple => return Ok(engines::apple_state(&crate::http::config())),
        EngineKind::WindowsContainers => return Ok(engines::windows_state()),
        EngineKind::Docker | EngineKind::Podman => {}
    }
    Ok(match backend(&state, engine, refresh).await {
        Ok(backend) => engines::status(&backend, refresh).await,
        Err(reason) => EngineNetwork::stopped(engine, &reason),
    })
}

/// Writes Quayside's proxy and certificates into an engine, after its preview. `restart` restarts
/// Docker Engine so it reads them, which stops its running containers.
#[crate::telemetry::command]
pub async fn network_engine_apply(state: State<'_, AppState>, engine: EngineKind, restart: bool) -> EngineResult<EngineNetwork> {
    if !matches!(engine, EngineKind::Docker | EngineKind::Podman) || !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("Quayside can't set {}'s proxy.", engine.display_name())));
    }
    let backend = backend(&state, engine, false).await.map_err(|detail| EngineError::NotReady { engine: engine.display_name().into(), detail })?;
    engines::apply(&backend, restart).await
}

/// The container switches and what new containers get now.
#[crate::telemetry::command]
pub async fn network_containers_status() -> EngineResult<ContainersView> {
    view().await
}

async fn view() -> EngineResult<ContainersView> {
    let additions = containers::current().await;
    tokio::task::spawn_blocking(move || containers::view(&crate::http::config(), &additions)).await.map_err(io)
}

/// Turns the container switches on or off. A switch the organization's policy locks can't change.
#[crate::telemetry::command]
pub async fn network_containers_save(state: State<'_, AppState>, proxy: Option<bool>, certificates: Option<bool>) -> EngineResult<ContainersView> {
    let current = crate::http::config();
    let mut next = current.settings.clone();
    if let Some(on) = proxy {
        next.container_proxy = on;
    }
    if let Some(on) = certificates {
        next.container_certificates = on;
    }
    crate::http::settings::managed().check(&current.settings, &next).map_err(EngineError::InvalidInput)?;
    let dir = state.data_dir();
    let result = tokio::task::spawn_blocking(move || {
        // Over what was saved, so a starting value from policy isn't written down as the user's.
        let mut saved = NetworkSettings::load(&dir).unwrap_or_else(|| current.settings.clone());
        saved.container_proxy = next.container_proxy;
        saved.container_certificates = next.container_certificates;
        saved.save(&dir)?;
        crate::http::reload(&dir, None);
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(io)?
    .map_err(|e| io(format!("Couldn't save the network settings: {e}")));
    let attrs = [("quayside.network.container_proxy", format!("{proxy:?}")), ("quayside.network.container_certificates", format!("{certificates:?}"))];
    crate::telemetry::outcome("network.containers-saved", "Container network settings saved", &attrs, &result);
    result?;
    view().await
}
