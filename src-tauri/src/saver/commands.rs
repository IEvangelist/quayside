//! The window's commands for Resource saver. Waking is open while the flag is off, so an engine that
//! rested before it was turned off can always come back.

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    features::{self, FeatureId},
};

use super::{CLIENT_WAIT, Phase, Settings, View, Waker, saver, view as current};

fn require_on() -> EngineResult<()> {
    if super::on() { Ok(()) } else { Err(EngineError::Unsupported(features::refusal(FeatureId::ResourceSaver))) }
}

#[crate::telemetry::command]
pub fn resource_saver_status() -> View {
    current()
}

#[crate::telemetry::command]
pub fn resource_saver_set(settings: Settings) -> EngineResult<View> {
    require_on()?;
    let saver = saver().ok_or(EngineError::NoEngine)?;
    let result = saver.set_settings(settings);
    crate::telemetry::outcome("saver.settings", "Change Resource saver's settings", &[], &result);
    result?;
    Ok(saver.view())
}

/// Something in the window used the engine: an action, not a refresh.
#[crate::telemetry::command]
pub fn resource_saver_touch() {
    super::touch();
}

/// Rests the engine in use now, as its idle time running out would.
pub async fn rest(engine: EngineKind, by: Waker) -> EngineResult<View> {
    require_on()?;
    let saver = saver().ok_or(EngineError::NoEngine)?;
    let followed = saver.followed().filter(|(e, _, _)| e.kind() == engine);
    let Some((_, generation, _)) = followed else {
        return Err(EngineError::InvalidInput(format!("{} isn't the engine in use, so Quayside can't rest it.", engine.display_name())));
    };
    match saver.rest(generation, Some(by)).await? {
        None => Ok(saver.view()),
        Some(skipped) => Err(EngineError::InvalidInput(skipped)),
    }
}

/// Wakes the engine if it rests, waiting up to a minute.
pub async fn wake(engine: EngineKind, by: Waker) -> EngineResult<View> {
    let Some(saver) = saver() else { return Ok(current()) };
    if !saver.phase().is_some_and(|(kind, phase)| kind == engine && phase != Phase::Awake) {
        return Ok(saver.view());
    }
    match tokio::time::timeout(super::engines::WAKE_LIMIT + CLIENT_WAIT, saver.wake(by)).await {
        Ok(Ok(())) => Ok(saver.view()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(EngineError::NotReady { engine: engine.display_name().into(), detail: "It didn't wake in time.".into() }),
    }
}

#[crate::telemetry::command]
pub async fn engine_rest(engine: EngineKind) -> EngineResult<View> {
    let result = rest(engine, Waker::Quayside).await;
    crate::telemetry::outcome("engine.rest", format_args!("Rest {}", engine.display_name()), &[("quayside.engine", engine.display_name().into())], &result);
    result
}

#[crate::telemetry::command]
pub async fn engine_wake(engine: EngineKind) -> EngineResult<View> {
    wake(engine, Waker::Quayside).await
}
