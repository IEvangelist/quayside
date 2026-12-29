//! The remote engines tools: the engines the user added on other computers, and a test of one, for
//! an agent helping when such an engine misbehaves. Adding, trusting a host key, switching and
//! removing stay with the user, in Quayside.

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{Ctx, Stop};
use crate::engine::remote::{self as remotes, check, commands};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TestArgs {
    engine: String,
}

fn in_use(ctx: &Ctx) -> Option<String> {
    ctx.host.backend().ok().and_then(|b| b.remote()).map(|r| r.id)
}

pub(super) async fn list(ctx: &Ctx) -> Result<Value, Stop> {
    let active = in_use(ctx);
    let engines: Vec<Value> = commands::views(active.as_deref())
        .into_iter()
        .map(|v| {
            json!({
                "name": v.engine.name,
                "kind": v.engine.kind,
                "host": v.label,
                "state": v.info.state,
                "checked": v.checked_ms.is_some(),
                "latency_ms": v.latency.as_ref().and_then(|l| l.ms),
                "in_use": active.as_deref() == Some(v.engine.id.as_str()),
                "terminal_context": v.engine.terminal,
            })
        })
        .collect();
    Ok(json!({ "engines": engines }))
}

pub(super) async fn test(ctx: &Ctx, args: TestArgs) -> Result<Value, Stop> {
    let wanted = args.engine.trim();
    let engine = remotes::list()
        .into_iter()
        .find(|e| e.name.eq_ignore_ascii_case(wanted) || e.id == wanted)
        .ok_or_else(|| Stop::Invalid(format!("Quayside has no remote engine named {}. list_remote_engines shows them.", super::visible(wanted))))?;
    let checked = commands::checked_of(&engine);
    let report = check::run(&checked, &ctx.host.data_dir(), &CancellationToken::new(), &mut |_| {}).await;
    // What the host said goes with the engine, for the portability check's column.
    commands::keep_facts(&checked, &report);
    let steps: Vec<Value> = report
        .steps
        .iter()
        .map(|s| json!({ "step": s.title, "status": s.status, "summary": s.summary, "explanation": s.explanation, "ms": s.elapsed_ms }))
        .collect();
    let mut verdict = json!(report.verdict);
    if report.host_key.is_some() {
        verdict["only_the_user"] = json!("A new host key needs the user: they compare its fingerprint and trust it in Quayside, from Edit on the engine.");
    }
    Ok(
        json!({ "engine": engine.name, "target": report.target, "verdict": verdict, "steps": steps, "version": report.version, "latency_ms": report.latency_ms }),
    )
}
