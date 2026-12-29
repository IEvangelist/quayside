//! The test session tools: the runs Testcontainers made through Quayside's Docker API, one with
//! each container's life, and releasing one that Keep Containers holds. Releasing belongs to the
//! Labs feature testcontainers-control and asks first.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Spec, Stop, ask, operand, visible};
use crate::testsessions::{self, Lookup, RECORDER, SessionView, model::Outcome, now_ms};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListArgs {
    session: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReleaseArgs {
    session: String,
}

fn find<'a>(sessions: &'a [SessionView], name: &str) -> Result<&'a SessionView, Stop> {
    testsessions::find(sessions, name).map_err(|lookup| {
        Stop::Invalid(match lookup {
            Lookup::Missing => format!("Quayside has no test session named {}. list_test_sessions names them by folder.", visible(name)),
            Lookup::Ambiguous(n) => format!("{n} test sessions have IDs starting {}. Give more of the ID.", visible(name)),
        })
    })
}

fn kept(s: &SessionView) -> bool {
    s.held > 0 || s.ryuk_held
}

fn outcome(s: &SessionView) -> &'static str {
    if kept(s) {
        return "kept";
    }
    match s.outcome {
        Outcome::Running => "running",
        Outcome::Finished => "finished",
        Outcome::CleanedUp => "cleaned up by Ryuk",
        Outcome::LeftBehind => "left containers behind",
        Outcome::Unknown => "unknown",
    }
}

/// "Testcontainers for Java 1.21.3".
fn library(s: &SessionView) -> String {
    let name = if s.lang.is_some() { format!("Testcontainers for {}", testsessions::language(s.lang.as_deref())) } else { "Testcontainers".into() };
    match &s.version {
        Some(version) => format!("{name} {version}"),
        None => name,
    }
}

fn summary(s: &SessionView, now: i64) -> Value {
    json!({
        "session": testsessions::title(s),
        "id": s.id,
        "library": library(s),
        "folder": s.folder,
        "outcome": outcome(s),
        "started": crate::savepoints::rfc3339(s.started.max(0) as u64),
        "seconds": (s.ended.unwrap_or(now.max(s.last_seen)) - s.started).max(0) / 1000,
        "containers": s.containers,
        "still_there": s.left,
        "held_removals": s.held,
        "images": s.images,
    })
}

/// Every session, newest first; or one, with each container's life.
pub(super) fn list(a: ListArgs) -> Result<Value, Stop> {
    let now = now_ms();
    let view = RECORDER.view(now);
    let Some(name) = a.session else {
        let mut out = json!({
            "recording": view.record,
            "keep_containers": view.keeping,
            "sessions": view.sessions.iter().take(super::MAX_ITEMS).map(|s| summary(s, now)).collect::<Vec<_>>(),
        });
        if view.sessions.is_empty() {
            out["note"] = json!("No test session yet. Testcontainers is recorded when DOCKER_HOST points at Quayside's Docker API.");
        }
        return Ok(out);
    };
    let name = operand(&name, "session")?;
    let id = find(&view.sessions, &name)?.id.clone();
    let detail = RECORDER.detail(&id, now).ok_or_else(|| Stop::Invalid("That test session just left the history.".into()))?;
    let mut out = summary(&detail.summary, now);
    out["engine"] = json!(detail.summary.engine);
    out["containers"] = detail
        .lanes
        .iter()
        .map(|c| {
            json!({
                "name": if c.ryuk { "Ryuk".to_string() } else { c.label() },
                "image": c.image,
                "ready_after_ms": c.ready.zip(c.started).map(|(ready, started)| (ready - started).max(0)),
                "ready_by": c.ready_by,
                "exit_code": c.exit_code,
                "removed_by": c.removed_by,
                "still_there": c.removed.is_none(),
                "ports": c.ports.iter().filter_map(|p| p.host_port.map(|host| format!("{}/{} on 127.0.0.1:{host}", p.port, p.protocol))).collect::<Vec<_>>(),
            })
        })
        .collect();
    out["held"] = detail
        .holds
        .iter()
        .map(|h| json!({ "container": h.name.clone().unwrap_or_else(|| h.container.chars().take(12).collect()), "request": h.op, "tests_waiting": h.waiting }))
        .collect();
    Ok(out)
}

/// Lets a kept session's held removals go, after asking.
pub(super) async fn release(ctx: &Ctx, spec: &Spec, a: ReleaseArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let name = operand(&a.session, "session")?;
    let view = RECORDER.view(now_ms());
    let s = find(&view.sessions, &name)?;
    let title = testsessions::title(s);
    if !kept(s) {
        return Ok(format!("Keep Containers holds nothing for {title}."));
    }
    let engine = match s.engine {
        Some(engine) => engine,
        None => ctx.host.backend()?.kind,
    };
    let holds = match s.held {
        0 => "its Ryuk".to_string(),
        1 => "1 removal".to_string(),
        n => format!("{n} removals"),
    };
    let detail = format!("Keep Containers holds {holds} for this test run. Releasing lets the tests remove their containers, and Ryuk the rest.");
    ask(ctx, spec, engine, format!("Release {title}?"), detail, consent).await?;
    let went = match testsessions::release(Some(&s.id)) {
        0 => "Ryuk can clean up its containers now".to_string(),
        1 => format!("1 held removal went on to {}", engine.display_name()),
        n => format!("{n} held removals went on to {}", engine.display_name()),
    };
    Ok(format!("Released {title}: {went}."))
}
