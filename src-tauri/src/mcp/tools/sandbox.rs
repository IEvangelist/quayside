//! The sandbox tools. A connection handed one sandbox (`Ctx::bound`) names none: it works on that
//! one for as long as its key still opens it, checked on every call. Other agents name a sandbox.
//! Either way a change asks under the sandbox's own grant scope and policy, never the engine's.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, MAX_EXEC_OUTPUT, Spec, Stop, ask_with, command_args, confirm, exec_output, operand, render, shell_word, still_active};
use crate::{
    engine::{Backend, error::EngineError},
    sandbox::{self as sbx, Sandbox, Status},
};

const DEFAULT_TIMEOUT: u64 = 300;
const MAX_TIMEOUT: u64 = 3600;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SandboxArgs {
    sandbox: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExecArgs {
    sandbox: Option<String>,
    command: Vec<String>,
    workdir: Option<String>,
    timeout_seconds: Option<u64>,
}

/// The sandbox a call is about: the handed-over one, or the one it names.
fn target(ctx: &Ctx, named: Option<&str>) -> Result<Sandbox, Stop> {
    let list = sbx::load(&ctx.host.data_dir());
    match (&ctx.bound, named) {
        (Some(_), Some(_)) => Err(Stop::Invalid("This connection works on the one sandbox it was handed, so it takes no sandbox argument.".into())),
        (Some(bound), None) => Ok(sbx::holder(&list, &bound.id, &bound.key)?),
        (None, Some(name)) => Ok(sbx::find(&list, &operand(name, "sandbox")?)?.clone()),
        (None, None) => Err(Stop::Invalid("Name the sandbox, as list_sandboxes shows it.".into())),
    }
}

/// The active engine's backend, when it's the one the sandbox lives on.
fn on_engine(ctx: &Ctx, s: &Sandbox) -> Result<Backend, Stop> {
    let backend = ctx.host.backend()?;
    if backend.kind != s.engine {
        return Err(Stop::Invalid(format!(
            "{} is on {}, but Quayside is using {}. Ask the user to switch engines in Quayside.",
            s.name,
            s.engine.display_name(),
            backend.kind.display_name()
        )));
    }
    Ok(backend)
}

fn described(s: &Sandbox, status: Status) -> Value {
    json!({
        "name": s.name,
        "id": s.id,
        "engine": s.engine,
        "image": s.image,
        "kernel": s.isolation.label(),
        "runtime": s.runtime,
        "status": status,
        "reviewed": !sbx::needs_review(s),
        "reaches": sbx::reach(s),
    })
}

async fn status(ctx: &Ctx, s: &Sandbox) -> Status {
    let Some(active) = ctx.host.active() else { return Status::OtherEngine };
    let containers = match ctx.host.backend() {
        Ok(backend) => backend.containers().await.unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    sbx::status_of(s, active, &containers)
}

pub(super) async fn list(ctx: &Ctx) -> Result<Value, Stop> {
    let list = sbx::load(&ctx.host.data_dir());
    let mut out = Vec::with_capacity(list.len());
    for s in &list {
        out.push(described(s, status(ctx, s).await));
    }
    Ok(json!({ "sandboxes": out }))
}

pub(super) async fn get(ctx: &Ctx, a: SandboxArgs) -> Result<Value, Stop> {
    let s = target(ctx, a.sandbox.as_deref())?;
    let status = status(ctx, &s).await;
    Ok(described(&s, status))
}

pub(super) async fn lifecycle(ctx: &Ctx, spec: &Spec, a: SandboxArgs, start: bool, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let s = target(ctx, a.sandbox.as_deref())?;
    on_engine(ctx, &s)?;
    if start && sbx::needs_review(&s) {
        return Err(Stop::Invalid(format!(
            "The user hasn't reviewed {} in Quayside, so it can't start. Ask them to review it on Quayside's Sandboxes page.",
            s.name
        )));
    }
    let (title, detail) = if start {
        (format!("Start the sandbox {}?", s.name), format!("Starts {} on {}.\n\n{}", s.name, s.engine.display_name(), sbx::reach(&s).join("\n")))
    } else {
        (format!("Stop the sandbox {}?", s.name), format!("Stops {}. Its files stay on its disk.", s.name))
    };
    ask_with(ctx, spec, s.engine, &confirm::sandbox_scope(&s.id), title, detail, None, consent).await?;
    let backend = still_active(ctx, s.engine)?;
    // The key may have been revoked while the user was asked.
    let s = target(ctx, a.sandbox.as_deref())?;
    if start {
        sbx::start(&backend, &s).await?;
        Ok(format!("Started the sandbox {}.", s.name))
    } else {
        sbx::stop(&backend, &s).await?;
        Ok(format!("Stopped the sandbox {}.", s.name))
    }
}

pub(super) async fn exec(ctx: &Ctx, spec: &Spec, a: ExecArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    if a.command.is_empty() {
        return Err(Stop::Invalid("Give the command to run, such as [\"sh\", \"-c\", \"pwd; ls\"].".into()));
    }
    let command = command_args(&a.command, "command")?;
    let workdir = a.workdir.as_deref().map(|w| operand(w, "folder")).transpose()?;
    if workdir.as_deref().is_some_and(|w| !w.starts_with('/')) {
        return Err(Stop::Invalid("workdir is a full path inside the sandbox, like /work.".into()));
    }
    let timeout = Duration::from_secs(a.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT).clamp(1, MAX_TIMEOUT));
    let s = target(ctx, a.sandbox.as_deref())?;
    on_engine(ctx, &s)?;
    if status(ctx, &s).await != Status::Running {
        return Err(Stop::Invalid(format!("The sandbox {} isn't running. Start it with start_sandbox first.", s.name)));
    }
    let shown = command.iter().map(|arg| shell_word(arg)).collect::<Vec<_>>().join(" ");
    let mut detail = format!("Runs this command in the sandbox {}", s.name);
    if let Some(w) = &workdir {
        detail.push_str(&format!(" in {w}"));
    }
    detail.push_str(&format!(":\n\n{shown}\n\n{}", sbx::reach(&s).join("\n")));
    ask_with(ctx, spec, s.engine, &confirm::sandbox_scope(&s.id), format!("Run a command in the sandbox {}?", s.name), detail, None, consent).await?;
    let backend = still_active(ctx, s.engine)?;
    let s = target(ctx, a.sandbox.as_deref())?;
    let job = Job::start(ctx, s.engine, "task", format!("Run a command in the sandbox {}", s.name), format!("Ran a command in the sandbox {}", s.name))?;
    let result = sbx::exec(&backend, &s, &command, workdir.as_deref(), timeout).await;
    job.finish(&result);
    let (out, code) = match result {
        Err(EngineError::Timeout(secs)) => {
            return Err(Stop::Invalid(format!("Quayside stopped waiting after {secs} seconds. The command may still be running in {}.", s.name)));
        }
        other => other?,
    };
    let (stdout, cut_out) = exec_output(&out.stdout);
    let (stderr, cut_err) = exec_output(&out.stderr);
    let mut value = json!({ "sandbox": s.name, "exitCode": code, "stdout": stdout, "stderr": stderr });
    if cut_out || cut_err {
        value["note"] = json!(format!("Only the last {} KB of each stream is shown.", MAX_EXEC_OUTPUT >> 10));
    }
    Ok(render(value))
}
