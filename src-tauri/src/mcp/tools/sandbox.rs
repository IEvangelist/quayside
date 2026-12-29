//! The sandbox tools. A connection handed one sandbox (`Ctx::bound`) names none: it works on that
//! one for as long as its key still opens it, checked on every call. Other agents name a sandbox.
//! Either way a change asks under the sandbox's own grant scope and policy, never the engine's.
//! What an agent does in a sandbox goes in its flight record, under the agent's name.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{Consent, Ctx, Job, MAX_EXEC_OUTPUT, Spec, Stop, ask_with, command_args, confirm, exec_output, operand, render, shell_word, still_active};
use crate::{
    engine::{Backend, error::EngineError},
    features::{self, FeatureId},
    sandbox::{
        self as sbx, Sandbox, Status,
        flight::{self, Event},
        ports::NewPort,
    },
};

const DEFAULT_TIMEOUT: u64 = 300;
const MAX_TIMEOUT: u64 = 3600;
const FLIGHT_DEFAULT: usize = 50;
const FLIGHT_MAX: usize = 200;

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExposeArgs {
    sandbox: Option<String>,
    port: u16,
    host_port: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FlightArgs {
    sandbox: Option<String>,
    since_minutes: Option<u64>,
    kinds: Option<Vec<String>>,
    limit: Option<usize>,
}

/// Records an agent's call that changed the sandbox.
fn record_tool(ctx: &Ctx, s: &Sandbox, tool: &str, ok: bool, consent: &Option<Consent>) {
    let event = Event::Tool { at_ms: sbx::now_ms(), by: ctx.client.clone(), tool: tool.into(), ok, consent: consent.map(|c| c.label().to_string()) };
    let _ = flight::append(&ctx.host.data_dir(), &s.id, &[event]);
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

/// The active engine's backend, when it's the one the sandbox lives on. A microVM sandbox runs
/// without one, while its flag is on.
fn on_engine(ctx: &Ctx, s: &Sandbox) -> Result<Option<Backend>, Stop> {
    if s.is_microvm() {
        if !features::enabled(FeatureId::MicrovmSandboxes) {
            return Err(Stop::Invalid(features::refusal(FeatureId::MicrovmSandboxes)));
        }
        return Ok(None);
    }
    let backend = ctx.host.backend()?;
    if backend.kind != s.engine {
        return Err(Stop::Invalid(format!(
            "{} is on {}, but Quayside is using {}. Ask the user to switch engines in Quayside.",
            s.name,
            s.engine.display_name(),
            backend.kind.display_name()
        )));
    }
    Ok(Some(backend))
}

/// The backend after asking, as `still_active`; a microVM sandbox needs none.
fn still_on(ctx: &Ctx, s: &Sandbox) -> Result<Option<Backend>, Stop> {
    if s.is_microvm() { Ok(None) } else { still_active(ctx, s.engine).map(Some) }
}

/// Where a sandbox runs, as the user is asked about it.
fn runs_on(s: &Sandbox) -> String {
    if s.is_microvm() { "in its own microVM".into() } else { format!("on {}", s.engine.display_name()) }
}

fn described(s: &Sandbox, status: Status) -> Value {
    json!({
        "name": s.name,
        "id": s.id,
        "engine": (!s.is_microvm()).then_some(s.engine),
        "image": s.image,
        "kernel": s.isolation.label(),
        "runtime": s.runtime,
        "status": status,
        "reviewed": !sbx::needs_review(s),
        "reaches": sbx::reach(s),
    })
}

async fn status(ctx: &Ctx, s: &Sandbox) -> Status {
    if s.is_microvm() {
        return sbx::microvm::status(&ctx.host.data_dir(), s);
    }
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
        (format!("Start the sandbox {}?", s.name), format!("Starts {} {}.\n\n{}", s.name, runs_on(&s), sbx::reach(&s).join("\n")))
    } else {
        (format!("Stop the sandbox {}?", s.name), format!("Stops {}. Its files stay on its disk.", s.name))
    };
    ask_with(ctx, spec, s.engine, &confirm::sandbox_scope(&s.id), title, detail, None, consent).await?;
    // The key may have been revoked while the user was asked.
    let s = target(ctx, a.sandbox.as_deref())?;
    let backend = still_on(ctx, &s)?;
    let dir = ctx.host.data_dir();
    if start {
        let started = sbx::start_on(backend.as_ref(), &dir, &s, &ctx.client, &|_| {}, &CancellationToken::new()).await;
        record_tool(ctx, &s, "start_sandbox", started.is_ok(), consent);
        let started = started?;
        Ok(match started.install_error {
            Some(error) => format!("Started the sandbox {}, but its install command didn't finish: {error}", s.name),
            None => format!("Started the sandbox {}.", s.name),
        })
    } else {
        let stopped = sbx::stop_on(backend.as_ref(), &s).await;
        record_tool(ctx, &s, "stop_sandbox", stopped.is_ok(), consent);
        stopped?;
        sbx::note(&dir, &s.id, &ctx.client, "Stopped it");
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
    let s = target(ctx, a.sandbox.as_deref())?;
    let backend = still_on(ctx, &s)?;
    let job = Job::start(ctx, s.engine, "task", format!("Run a command in the sandbox {}", s.name), format!("Ran a command in the sandbox {}", s.name))?;
    let began = Instant::now();
    let result = sbx::exec_on(backend.as_ref(), &s, &command, workdir.as_deref(), timeout).await;
    job.finish(&result);
    let failure = result.as_ref().err().map(ToString::to_string).unwrap_or_default();
    let (code, stdout, stderr) = match &result {
        Ok((out, code)) => (*code, out.stdout.as_str(), out.stderr.as_str()),
        Err(_) => (None, "", failure.as_str()),
    };
    sbx::record_command(&ctx.host.data_dir(), &s, sbx::Ran { by: &ctx.client, command: &command, exit_code: code, began, stdout, stderr });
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

pub(super) async fn expose(ctx: &Ctx, spec: &Spec, a: ExposeArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let s = target(ctx, a.sandbox.as_deref())?;
    on_engine(ctx, &s)?;
    let asked = NewPort { port: a.port, host_port: a.host_port };
    sbx::ports::checked(&[asked])?;
    let host_port = a.host_port.unwrap_or(a.port);
    let detail = format!(
        "Programs on this computer can reach port {} in {} at 127.0.0.1:{host_port}. What the sandbox itself can reach doesn't change.",
        a.port, s.name
    );
    ask_with(ctx, spec, s.engine, &confirm::sandbox_scope(&s.id), format!("Open port {} of the sandbox {}?", a.port, s.name), detail, None, consent).await?;
    let s = target(ctx, a.sandbox.as_deref())?;
    let backend = still_on(ctx, &s)?;
    let opened = sbx::expose_on(backend.as_ref(), &ctx.host.data_dir(), &s, asked, &ctx.client).await;
    record_tool(ctx, &s, "expose_port", opened.is_ok(), consent);
    let port = opened?;
    let running = status(ctx, &s).await == Status::Running;
    Ok(render(json!({
        "sandbox": s.name,
        "port": port.port,
        "url": format!("http://127.0.0.1:{}", port.host_port),
        "open": running,
        "note": if running { "A server in the sandbox has to listen on 0.0.0.0, not 127.0.0.1, to be reached." } else { "It opens when the sandbox starts." },
    })))
}

pub(super) async fn flight_record(ctx: &Ctx, a: FlightArgs) -> Result<Value, Stop> {
    let s = target(ctx, a.sandbox.as_deref())?;
    let kinds = a.kinds.unwrap_or_default();
    if let Some(bad) = kinds.iter().find(|k| !["command", "tool", "egress", "files", "sample", "note"].contains(&k.as_str())) {
        return Err(Stop::Invalid(format!("{} isn't a kind of event. Use command, tool, egress, files, sample or note.", operand(bad, "kind")?)));
    }
    let since = a.since_minutes.map(|m| sbx::now_ms().saturating_sub(m.min(10_080) * 60_000));
    let limit = a.limit.unwrap_or(FLIGHT_DEFAULT).clamp(1, FLIGHT_MAX);
    let dir = ctx.host.data_dir();
    let id = s.id.clone();
    let events = tokio::task::spawn_blocking(move || flight::read(&dir, &id)).await.map_err(|e| Stop::Invalid(e.to_string()))?;
    let summary = flight::summarize(&events);
    let wanted: Vec<Value> = events
        .iter()
        .filter(|e| since.is_none_or(|t| e.at_ms() >= t))
        .map(|e| serde_json::to_value(e).unwrap_or_default())
        .filter(|e| kinds.is_empty() || e["kind"].as_str().is_some_and(|k| kinds.iter().any(|w| w == k)))
        .collect();
    let omitted = wanted.len().saturating_sub(limit);
    let mut value = json!({
        "sandbox": s.name,
        "recording": sbx::recorder::recording(&s.id),
        "summary": summary,
        "events": wanted[omitted..],
    });
    if omitted > 0 {
        value["omitted"] = json!(omitted);
    }
    Ok(value)
}
