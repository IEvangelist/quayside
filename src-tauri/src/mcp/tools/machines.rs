//! The machines tools (Labs: Linux machines): the Linux machines on this computer, and starting,
//! stopping or taking a snapshot of one, for an agent helping someone with WSL distros, Podman or
//! Lima. Making, restoring and deleting machines stay in Quayside's window, where the user sees
//! what changes. A change asks under the machine's own grant scope, never an engine's.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, Spec, Stop, ask_with};
use crate::{
    engine::model::EngineKind,
    machines::{self, Action, Look, Machine, MachineState, snapshots},
};

fn look(ctx: &Ctx) -> Look {
    Look::with(ctx.host.data_dir(), ctx.host.backend().ok().as_ref())
}

fn why_not(a: &crate::wsldoctor::Ability) -> Value {
    if a.available { Value::Bool(true) } else { json!(a.reason) }
}

fn summary(m: &Machine) -> Value {
    json!({
        "id": m.id,
        "name": m.name,
        "kind": m.provider.noun(),
        "state": m.state,
        "default": m.default,
        "os": m.os,
        "wsl_version": m.version,
        "cpus": m.cpus,
        "memory_bytes": m.memory_bytes,
        "disk_bytes": m.disk_bytes,
        "engine_inside": m.engine,
        "docker_reaches_quayside": m.docker,
        "user": m.user,
        "snapshots": m.snapshots.count,
        "last_snapshot": m.snapshots.last_ms.map(crate::savepoints::rfc3339),
        "note": m.note,
        "can": { "start": why_not(&m.can.start), "stop": why_not(&m.can.stop), "snapshot": why_not(&m.can.snapshot) },
    })
}

pub(super) async fn list(ctx: &Ctx) -> Result<Value, Stop> {
    let overview = machines::overview(&look(ctx)).await;
    let unavailable: Vec<Value> = overview.providers.iter().filter(|p| !p.available).map(|p| json!({ "kind": p.label, "why": p.reason })).collect();
    Ok(json!({ "machines": overview.machines.iter().map(summary).collect::<Vec<_>>(), "unavailable": unavailable }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ActionArgs {
    machine: String,
    action: String,
    #[serde(default)]
    note: Option<String>,
}

pub(super) async fn action(ctx: &Ctx, spec: &Spec, a: ActionArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let look = look(ctx);
    let m = machines::resolve(&machines::overview(&look).await.machines, &a.machine)?;
    let (name, noun) = (m.name.as_str(), m.provider.noun());
    let engine_note = match m.engine {
        Some(engine) => format!(" {} runs in it, so its containers stop too.", engine.display_name()),
        None => String::new(),
    };
    let (title, detail, ability) = match a.action.as_str() {
        "start" => (format!("Start {name}?"), format!("Starts the {noun} {name}."), &m.can.start),
        "stop" => (format!("Stop {name}?"), format!("Stops the {noun} {name}, and every program running in it.{engine_note}"), &m.can.stop),
        "snapshot" => (
            format!("Take a snapshot of {name}?"),
            format!("Copies the {noun} {name} into a snapshot Quayside keeps, which you can restore it from. It keeps running."),
            &m.can.snapshot,
        ),
        other => return Err(Stop::Invalid(format!("action is start, stop or snapshot, not {}.", machines::shown(other)))),
    };
    machines::allowed(ability)?;
    if a.action == "start" && m.state == MachineState::Running {
        return Ok(format!("{name} is already running."));
    }
    let engine = m.engine.or(ctx.host.active()).unwrap_or(EngineKind::Wslc);
    ask_with(ctx, spec, engine, &format!("machine:{}", m.id), title, detail, None, consent).await?;
    if a.action == "snapshot" {
        let note = snapshots::check_note(a.note)?;
        let job = Job::start(ctx, engine, "task", format!("Take a snapshot of {name}"), format!("Took a snapshot of {name}"))?;
        let token = job.token.clone();
        let quiet = |_: &machines::Report| {};
        let result = snapshots::take(&look, &m, note, false, snapshots::Reason::Agent, &token, &quiet).await;
        job.finish(&result);
        return Ok(result?.verdict.map(|v| v.summary).unwrap_or_else(|| format!("Took a snapshot of {name}.")));
    }
    let action = if a.action == "start" { Action::Start } else { Action::Stop };
    let after = machines::act(&look, m.provider, &m.name, action).await?;
    Ok(match after.state {
        MachineState::Running => format!("{name} is running."),
        MachineState::Stopped => format!("{name} is stopped."),
        state => format!("{name} is {}.", serde_json::to_value(state).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()),
    })
}
