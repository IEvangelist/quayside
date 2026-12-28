//! `quayside sandbox`: list, start and stop sandboxes, and run commands in them. Starting one for
//! the first time shows what it can reach and asks, as the review on the Sandboxes page does.

use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    engine::model::EngineKind,
    sandbox::{self, Sandbox, Status},
    telemetry::{self, CallKind, Caller},
};

pub const COMMAND: Command = Command {
    name: "sandbox",
    summary: "List, start and stop sandboxes, and run commands in them",
    order: 60,
    default: Some("list"),
    subcommands: &[LIST, START, STOP, EXEC],
    ..Command::EMPTY
};

const NAME: Arg = Arg::positional("sandbox", "The sandbox's name").complete(Complete::App("sandbox.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List sandboxes and what each can reach",
    run: Some(list_run),
    methods: &[Method { name: "sandbox.list", handler: list }, Method { name: "sandbox.names", handler: names }],
    examples: &[("quayside sandbox", "Each sandbox with its state, kernel and network")],
    ..Command::EMPTY
};

const START: Command = Command {
    name: "start",
    summary: "Start a sandbox; the first time, read what it can reach and approve it",
    args: &[NAME, Arg::flag("yes", Some('y'), "Approve what it can reach without asking")],
    run: Some(start_run),
    methods: &[Method { name: "sandbox.start", handler: start }],
    examples: &[("quayside sandbox start untrusted-pr", "Start it, showing what it can reach first if it hasn't been approved")],
    ..Command::EMPTY
};

const STOP: Command = Command {
    name: "stop",
    summary: "Stop a sandbox; its files stay on its disk",
    args: &[NAME],
    run: Some(stop_run),
    methods: &[Method { name: "sandbox.stop", handler: stop }],
    ..Command::EMPTY
};

const EXEC: Command = Command {
    name: "exec",
    summary: "Run a command in a running sandbox",
    args: &[
        NAME,
        Arg::value("workdir", Some('w'), "<path>", "Run it in this folder inside the sandbox"),
        Arg::rest("command", "The command and its arguments"),
    ],
    run: Some(exec_run),
    methods: &[Method { name: "sandbox.exec", handler: exec }],
    examples: &[
        ("quayside sandbox exec untrusted-pr -- npm test", "Run the tests inside the sandbox; quayside exits with their exit code"),
        ("quayside sandbox exec untrusted-pr -w /work -- ls -la", "List /work inside it"),
    ],
    ..Command::EMPTY
};

/// The most a command to run can be: as many arguments, and bytes, as an agent's exec_in_sandbox takes.
const MAX_ARGS: usize = 64;
const MAX_ARG_BYTES: usize = 16 << 10;

fn lamp(status: &str) -> (Tone, &'static str) {
    match status {
        "running" => (Tone::Run, "running"),
        "stopped" => (Tone::Off, "stopped"),
        "notCreated" => (Tone::Off, "not started yet"),
        _ => (Tone::Off, "on another engine"),
    }
}

fn network(sandbox: &Value) -> String {
    match sandbox["network"]["mode"].as_str() {
        Some("allow") => {
            let hosts: Vec<&str> = sandbox["network"]["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            format!("Only {}", hosts.join(", "))
        }
        _ => "No network".into(),
    }
}

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("sandbox.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let list = answer.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        ctx.out.say("There are no sandboxes. Make one on Quayside's Sandboxes page: quayside open sandboxes");
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = list
        .iter()
        .map(|s| {
            let (tone, word) = lamp(s["status"].as_str().unwrap_or_default());
            let note = if s["needsReview"] == Value::Bool(true) { "Not approved yet" } else { "" };
            vec![
                Cell::from(s["name"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(s["kernel"].as_str().unwrap_or_default()),
                Cell::from(s["image"].as_str().unwrap_or_default()),
                Cell::from(network(s)),
                Cell::from(note),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "STATE", "KERNEL", "IMAGE", "NETWORK", "NOTES"], &rows, Some(3));
    Ok(exit::OK)
}

fn start_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = parsed.required("sandbox");
    let mut answer = ctx.call("sandbox.start", json!({ "sandbox": name }))?;
    if answer["needsReview"] == Value::Bool(true) {
        let shown = answer["name"].as_str().unwrap_or(name).to_string();
        if !ctx.json {
            ctx.out.tell(format!("{shown} hasn't been approved yet. Here's what it can reach:"));
            for line in answer["reach"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                ctx.out.tell(format!("  {line}"));
            }
        }
        if !parsed.flag("yes") && !ctx.confirm("Approve this and start it?", "--yes")? {
            return Err(Failure::declined(format!("{shown} wasn't started.")));
        }
        answer = ctx.call("sandbox.start", json!({ "sandbox": name, "approve": answer["fingerprint"] }))?;
    }
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let line = ctx.out.lamp(Tone::Run, &format!("Started {}.", answer["sandbox"]["name"].as_str().unwrap_or(name)));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn stop_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = parsed.required("sandbox");
    let answer = ctx.call("sandbox.stop", json!({ "sandbox": name }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let line = ctx.out.lamp(Tone::Off, &format!("Stopped {}. Its files stay on its disk.", answer["sandbox"]["name"].as_str().unwrap_or(name)));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn exec_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let json = ctx.json;
    let params = json!({ "sandbox": parsed.required("sandbox"), "command": parsed.rest(), "workdir": parsed.value("workdir") });
    let answer = ctx.follow("sandbox.exec", params, |out, note| {
        if json {
            out.json_line(&note);
        } else {
            out.raw(note["text"].as_str().unwrap_or_default(), note["stream"] == "stderr");
        }
    })?;
    if json {
        ctx.out.json_line(&answer);
    }
    // A command that was killed has no exit code of its own.
    Ok(answer["exitCode"].as_i64().and_then(|c| i32::try_from(c).ok()).unwrap_or(exit::FAILED))
}

#[derive(serde::Deserialize)]
struct Named {
    sandbox: String,
    #[serde(default)]
    approve: Option<String>,
}

/// The sandbox someone means, by its name or ID.
fn find(req: &Request, query: &str) -> Result<Sandbox, Failure> {
    let list = sandbox::load(&req.state().data_dir());
    let query = query.trim();
    list.iter().find(|s| s.id == query || s.name.eq_ignore_ascii_case(query)).cloned().ok_or_else(|| {
        let shown: String = query.chars().filter(|c| !c.is_control()).take(80).collect();
        Failure::not_found(format!("There's no sandbox named {shown}.")).with_hint("Run quayside sandbox list to see them.")
    })
}

/// A sandbox runs on the engine it was made on.
fn on_engine(active: EngineKind, s: &Sandbox) -> Result<(), Failure> {
    if active == s.engine {
        return Ok(());
    }
    Err(Failure::new("otherEngine", format!("{} is on {}, but Quayside is using {}.", s.name, s.engine.display_name(), active.display_name()))
        .with_hint(format!("Switch with quayside engine use {}.", crate::cli::names::engine_id(s.engine))))
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (kind, _) = req.engine().await?;
        let views = sandbox::sandboxes_list(req.state(), kind, Caller::current()).await?;
        Ok(views
            .iter()
            .map(|v| {
                let mut value = serde_json::to_value(v).unwrap_or_default();
                value["kernel"] = json!(v.isolation.label());
                value
            })
            .collect())
    })
}

fn names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(sandbox::load(&req.state().data_dir()).iter().map(|s| json!([s.name, s.image])).collect()) })
}

fn start(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Named = req.params()?;
        let (kind, _) = req.engine().await?;
        let s = find(&req, &params.sandbox)?;
        on_engine(kind, &s)?;
        let fingerprint = sandbox::fingerprint(&s);
        if sandbox::needs_review(&s) && params.approve.as_deref() != Some(fingerprint.as_str()) {
            if params.approve.is_some() {
                return Err(Failure::usage(format!(
                    "{} changed while you read it. Run quayside sandbox start {} again to see it as it is now.",
                    s.name, s.name
                )));
            }
            return Ok(json!({ "needsReview": true, "name": s.name, "fingerprint": fingerprint, "reach": sandbox::reach(&s) }));
        }
        let view = sandbox::sandbox_start(req.state(), kind, s.id, params.approve, Caller::current()).await?;
        Ok(json!({ "started": true, "sandbox": view }))
    })
}

fn stop(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Named = req.params()?;
        let (kind, _) = req.engine().await?;
        let s = find(&req, &params.sandbox)?;
        on_engine(kind, &s)?;
        let view = sandbox::sandbox_stop(req.state(), kind, s.id, Caller::current()).await?;
        Ok(json!({ "stopped": true, "sandbox": view }))
    })
}

/// A command to run, as given: a program first, then its arguments, within the size an agent gets.
fn command_ok(command: &[String]) -> Result<(), Failure> {
    let Some(first) = command.first() else { return Err(Failure::usage("Give the command to run after --, such as -- ls -la.")) };
    if first.trim().is_empty() || first.starts_with('-') {
        return Err(Failure::usage("The command starts with the program to run, such as ls or npm, not an option."));
    }
    if command.len() > MAX_ARGS || command.iter().map(String::len).sum::<usize>() > MAX_ARG_BYTES {
        return Err(Failure::usage(format!("The command is too long: at most {MAX_ARGS} arguments and {} KB.", MAX_ARG_BYTES >> 10)));
    }
    if command.iter().any(|a| a.contains('\0')) {
        return Err(Failure::usage("The command has a NUL character in it."));
    }
    Ok(())
}

/// Text from a stream's bytes, keeping a character split across reads for the next one.
fn text(carry: &mut Vec<u8>) -> String {
    match std::str::from_utf8(carry) {
        Ok(text) => {
            let text = text.to_string();
            carry.clear();
            text
        }
        Err(e) if e.error_len().is_none() => {
            let rest = carry.split_off(e.valid_up_to());
            let text = String::from_utf8_lossy(carry).into_owned();
            *carry = rest;
            text
        }
        Err(_) => String::from_utf8_lossy(&std::mem::take(carry)).into_owned(),
    }
}

fn exec(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            sandbox: String,
            command: Vec<String>,
            workdir: Option<String>,
        }
        let params: Params = req.params()?;
        command_ok(&params.command)?;
        if let Some(dir) = &params.workdir
            && (!dir.starts_with('/') || dir.chars().any(char::is_control))
        {
            return Err(Failure::usage("--workdir is a full path inside the sandbox, like /work."));
        }
        let (kind, backend) = req.engine().await?;
        let s = find(&req, &params.sandbox)?;
        on_engine(kind, &s)?;
        if sandbox::status_of(&s, kind, &backend.containers().await?) != Status::Running {
            return Err(Failure::failed(format!("{} isn't running.", s.name)).with_hint(format!("Start it with quayside sandbox start {}.", s.name)));
        }
        let args = backend.argv(sandbox::exec_args(&s, &params.command, params.workdir.as_deref()));
        let started = telemetry::start();
        let mut child = crate::engine::cli::command(&backend.exe, &args).spawn().map_err(|e| Failure::failed(format!("Couldn't run the command: {e}")))?;
        crate::engine::cli::contain(&child);
        let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill().await;
            return Err(Failure::failed("Quayside couldn't read the command's output."));
        };
        let (mut out_buf, mut err_buf) = (vec![0u8; 8192], vec![0u8; 8192]);
        let mut carry = [Vec::new(), Vec::new()];
        let (mut out_done, mut err_done) = (false, false);
        let send = |stream: usize, carry: &mut Vec<u8>| {
            let text = text(carry);
            text.is_empty() || req.notes.send(json!({ "stream": (if stream == 0 { "stdout" } else { "stderr" }), "text": text }))
        };
        while !(out_done && err_done) {
            let (stream, read) = tokio::select! {
                () = req.cancel.cancelled() => {
                    let _ = child.kill().await;
                    return Err(Failure::interrupted());
                }
                read = out.read(&mut out_buf), if !out_done => (0, read),
                read = err.read(&mut err_buf), if !err_done => (1, read),
            };
            match read {
                Ok(0) | Err(_) if stream == 0 => out_done = true,
                Ok(0) | Err(_) => err_done = true,
                Ok(n) => {
                    carry[stream].extend_from_slice(if stream == 0 { &out_buf[..n] } else { &err_buf[..n] });
                    if !send(stream, &mut carry[stream]) {
                        let _ = child.kill().await;
                        return Err(Failure::interrupted());
                    }
                }
            }
        }
        for (stream, rest) in carry.iter_mut().enumerate() {
            if !rest.is_empty() {
                let text = String::from_utf8_lossy(&std::mem::take(rest)).into_owned();
                req.notes.send(json!({ "stream": (if stream == 0 { "stdout" } else { "stderr" }), "text": text }));
            }
        }
        let status = child.wait().await.map_err(|e| Failure::failed(format!("Couldn't wait for the command: {e}")))?;
        telemetry::process(CallKind::Stream, &backend.exe, &args, started, Ok(status.code()));
        Ok(json!({ "sandbox": s.name, "exitCode": status.code() }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_a_program_then_its_arguments() {
        assert!(command_ok(&["npm".into(), "test".into()]).is_ok());
        assert_eq!(command_ok(&[]).unwrap_err().exit_code(), 2);
        assert!(command_ok(&["--rm".into()]).unwrap_err().message.contains("program to run"));
        assert!(command_ok(&vec!["x".to_string(); MAX_ARGS + 1]).is_err());
    }

    #[test]
    fn a_character_split_across_reads_arrives_whole() {
        let ship = "🚢".as_bytes();
        let mut carry = b"ok ".to_vec();
        carry.extend_from_slice(&ship[..2]);
        assert_eq!(text(&mut carry), "ok ");
        assert_eq!(carry, &ship[..2]);
        carry.extend_from_slice(&ship[2..]);
        assert_eq!(text(&mut carry), "🚢");
        assert!(carry.is_empty());
        let mut broken = vec![b'a', 0xff, b'b'];
        assert_eq!(text(&mut broken), "a\u{fffd}b");
    }
}
