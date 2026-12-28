//! The resource saver tools: whether the engine in use rests and when, and resting it now, for an
//! agent helping someone free memory. Waking needs no tool: any call that needs the engine wakes it.

use serde_json::{Value, json};

use super::{Consent, Ctx, Spec, Stop, ask};
use crate::saver::{self, Phase, View, Waker};

fn when(ms: u64) -> String {
    crate::savepoints::rfc3339(ms)
}

fn phase(p: Phase) -> &'static str {
    match p {
        Phase::Awake => "awake",
        Phase::Stopping => "going to rest",
        Phase::Resting => "resting",
        Phase::Waking => "waking",
    }
}

fn summary(view: &View) -> Value {
    let Some(active) = &view.active else {
        return json!({ "on": view.on, "engine": null });
    };
    let engine = view.engines.iter().find(|e| e.engine == active.engine);
    json!({
        "on": view.on,
        "engine": active.engine,
        "state": phase(active.phase),
        "since": when(active.since_ms),
        "rests": engine.map(|e| e.rests),
        "how": engine.map(|e| e.how.clone()),
        "rests_after_minutes": engine.map(|e| e.minutes),
        "rests_at": active.rests_at_ms.map(when),
        "in_use": active.in_use,
        "not_rested_because": active.skipped,
        "failed": active.error,
        "last_rest": view.last_rest.as_ref().map(|r| json!({ "at": when(r.at_ms), "freed_bytes": r.freed_bytes, "by": r.by })),
        "last_wake": view.last_wake.as_ref().map(|w| json!({ "at": when(w.at_ms), "took_ms": w.took_ms, "for": w.by })),
    })
}

pub(super) async fn status(_: &Ctx) -> Result<Value, Stop> {
    Ok(summary(&saver::view()))
}

pub(super) async fn rest(ctx: &Ctx, spec: &Spec, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let engine = ctx.host.active().ok_or(Stop::Engine(crate::engine::error::EngineError::NoEngine))?;
    let view = saver::view();
    let how = view.engines.iter().find(|e| e.engine == engine).map(|e| e.how.clone()).unwrap_or_default();
    let name = engine.display_name();
    let detail = format!("Quayside stops {name} now. {how}. It starts again when Quayside, a Docker client or an agent needs it.");
    ask(ctx, spec, engine, format!("Rest {name}?"), detail, consent).await?;
    let view = saver::commands::rest(engine, Waker::Agent(ctx.client.clone())).await?;
    let freed = view.last_rest.as_ref().and_then(|r| r.freed_bytes).map(|b| format!(" It was using about {}.", saver::bytes_text(b))).unwrap_or_default();
    Ok(format!("{name} is resting.{freed} The next call that needs it wakes it."))
}
