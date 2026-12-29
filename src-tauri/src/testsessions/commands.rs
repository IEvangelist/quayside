//! The Tests page's commands.

use tauri::{AppHandle, State};

use super::{
    RECORDER, SessionDetail, TestsView, check_all, hook,
    model::StablePort,
    now_ms,
    ports::{self, MAX_RULES},
};
use crate::{
    engine::error::{EngineError, EngineResult},
    features::FeatureId,
    state::AppState,
};

/// A session ID from the window, checked.
fn session(id: &str) -> EngineResult<String> {
    hook::session_id(id).ok_or_else(|| EngineError::InvalidInput("That isn't a test session Quayside knows.".into()))
}

fn labs_on() -> EngineResult<()> {
    if RECORDER.labs() { Ok(()) } else { Err(EngineError::InvalidInput(crate::features::refusal(FeatureId::TestcontainersControl))) }
}

/// Every session, newest first, with Keep Containers and Stable Ports as they stand.
#[crate::telemetry::command]
pub fn tests_list() -> TestsView {
    RECORDER.view(now_ms())
}

/// One session: each container's lane, what Keep Containers holds and its stable ports.
#[crate::telemetry::command]
pub fn tests_session(id: String) -> EngineResult<SessionDetail> {
    let id = session(&id)?;
    RECORDER.detail(&id, now_ms()).ok_or_else(|| EngineError::InvalidInput("Quayside has no test session with that ID. It keeps the last 50.".into()))
}

/// Asks the engine which running sessions' containers are still there: one container list, as the
/// page opens and on Check Again.
#[crate::telemetry::command]
pub async fn tests_check(app: AppHandle, engine: crate::engine::model::EngineKind) -> TestsView {
    check_all(&app, engine).await;
    RECORDER.view(now_ms())
}

/// Lets a kept session's removals go, or every session's.
#[crate::telemetry::command]
pub fn tests_release(id: Option<String>) -> EngineResult<TestsView> {
    let id = id.as_deref().map(session).transpose()?;
    super::release(id.as_deref());
    Ok(RECORDER.view(now_ms()))
}

/// Records sessions, or stops; and turns Keep Containers on or off.
#[crate::telemetry::command]
pub fn tests_settings_set(record: Option<bool>, keep: Option<bool>) -> EngineResult<TestsView> {
    if keep == Some(true) {
        labs_on()?;
    }
    if let Some(on) = record {
        RECORDER.set_record(on);
    }
    if let Some(on) = keep {
        RECORDER.set_keep(on);
        crate::telemetry::event(crate::telemetry::Level::Info, "tests.keep", if on { "Keep Containers turned on" } else { "Keep Containers turned off" }, &[]);
    }
    Ok(RECORDER.view(now_ms()))
}

/// Adds or changes a stable port: `image`'s `container_port` also listens on 127.0.0.1:`host_port`.
/// Without `host_port`, removes the rule.
#[crate::telemetry::command]
pub fn tests_stable_port(image: String, container_port: u16, host_port: Option<u16>) -> EngineResult<TestsView> {
    let mut rules = RECORDER.stable();
    match host_port {
        None => {
            let image = image.trim().to_string();
            rules.retain(|r| !(r.image == image && r.container_port == container_port));
        }
        Some(host_port) => {
            labs_on()?;
            let image = ports::check(&image, container_port, host_port).map_err(EngineError::InvalidInput)?;
            if let Some(other) = rules.iter().find(|r| r.host_port == host_port && !(r.image == image && r.container_port == container_port)) {
                return Err(EngineError::InvalidInput(format!("{host_port} is already the stable port for {}'s {}.", other.image, other.container_port)));
            }
            rules.retain(|r| !(r.image == image && r.container_port == container_port));
            if rules.len() >= MAX_RULES {
                return Err(EngineError::InvalidInput(format!("Quayside keeps at most {MAX_RULES} stable ports. Remove one first.")));
            }
            rules.push(StablePort { image, container_port, host_port });
        }
    }
    RECORDER.set_stable(rules);
    Ok(RECORDER.view(now_ms()))
}

/// Forgets every session that ended.
#[crate::telemetry::command]
pub fn tests_clear() -> TestsView {
    let cleared = RECORDER.clear();
    crate::telemetry::outcome("tests.cleared", "Clear test session history", &[("quayside.sessions", cleared.to_string())], &Ok::<(), EngineError>(()));
    RECORDER.view(now_ms())
}

/// Removes the containers a session left behind.
#[crate::telemetry::command]
pub async fn tests_remove_leftovers(state: State<'_, AppState>, id: String) -> EngineResult<TestsView> {
    let id = session(&id)?;
    let (engine, ids) =
        RECORDER.leftovers(&id).ok_or_else(|| EngineError::InvalidInput("Quayside has no test session with that ID. It keeps the last 50.".into()))?;
    let engine = engine.or_else(|| state.active().map(|a| a.kind)).ok_or(EngineError::NoEngine)?;
    let backend = state.backend_for(engine)?;
    let mut failed = None;
    for container in &ids {
        match backend.remove(crate::engine::ObjectType::Container, container, true).await {
            Ok(()) => RECORDER.removed(container, Some(super::model::RemovedBy::Quayside), now_ms()),
            Err(e) => failed = Some(e),
        }
    }
    let result = failed.map_or(Ok(()), Err);
    crate::telemetry::outcome("tests.leftovers_removed", "Remove a test session's leftovers", &[("quayside.containers", ids.len().to_string())], &result);
    result?;
    Ok(RECORDER.view(now_ms()))
}
