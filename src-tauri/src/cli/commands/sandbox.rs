//! `quayside sandbox`: list, make, start and stop sandboxes, run commands in them, open their ports
//! and read their flight records. Starting one for the first time shows what it can reach and
//! asks, as the review on the Sandboxes page does.

use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    engine::{Backend, error::EngineError, model::EngineKind},
    sandbox::{self, Sandbox, Status, flight, isolation, presets},
    telemetry::{self, CallKind, Caller},
};

pub const COMMAND: Command = Command {
    name: "sandbox",
    summary: "List, make, start and stop sandboxes, run commands in them and read their flight records",
    order: 60,
    default: Some("list"),
    subcommands: &[LIST, START, STOP, EXEC, PRESETS, NEW, EXPOSE, RECORD],
    ..Command::EMPTY
};

const NAME: Arg = Arg::positional("sandbox", "The sandbox's name").complete(Complete::App("sandbox.names"));
const PRESET_IDS: &[&str] = &["claude-code", "codex", "copilot", "opencode", "gemini", "aider"];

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

const PRESETS: Command = Command {
    name: "presets",
    summary: "List the agent presets a sandbox can start from",
    run: Some(presets_run),
    methods: &[Method { name: "sandbox.presets", handler: presets_list }],
    examples: &[("quayside sandbox presets", "Each agent with its image, hosts and keys")],
    ..Command::EMPTY
};

const NEW: Command = Command {
    name: "new",
    summary: "Make a sandbox, from an agent preset or not; nothing runs until you start it",
    args: &[
        Arg::positional("name", "What to call it"),
        Arg::value("preset", Some('p'), "<preset>", "Start from an agent preset, such as claude-code").complete(Complete::Choices(PRESET_IDS)),
        Arg::value("folder", Some('f'), "<path>", "A project folder to share: read-write at /workspace with a preset, read-only at /work without")
            .complete(Complete::Files),
        Arg::value("image", Some('i'), "<image>", "The image, if not the preset's (ubuntu:24.04 without one)"),
        Arg::flag("microvm", None, "Run it in a microVM of its own on Windows, instead of on the engine"),
        Arg::value("disk-gb", None, "<GB>", "The size of a microVM's disk (16 unless you say)"),
    ],
    run: Some(new_run),
    methods: &[Method { name: "sandbox.new", handler: create }],
    examples: &[
        ("quayside sandbox new claude-shop --preset claude-code --folder .", "A Claude Code sandbox for the project here"),
        ("quayside sandbox new scratch", "An Ubuntu sandbox with no network and no folders"),
        ("quayside sandbox new pr-review --microvm --folder .", "A microVM on Windows Hypervisor Platform, reading the project here"),
    ],
    ..Command::EMPTY
};

const EXPOSE: Command = Command {
    name: "expose",
    summary: "Open a sandbox's port on 127.0.0.1, or close it",
    args: &[
        NAME,
        Arg::positional("port", "The port a program in the sandbox listens on"),
        Arg::value("host-port", None, "<port>", "Answer at this port on 127.0.0.1 instead of the same one"),
        Arg::flag("close", None, "Close the port"),
    ],
    run: Some(expose_run),
    methods: &[Method { name: "sandbox.expose", handler: expose }],
    examples: &[("quayside sandbox expose claude-shop 5173", "Reach its dev server at http://127.0.0.1:5173")],
    ..Command::EMPTY
};

const RECORD: Command = Command {
    name: "record",
    summary: "Show what happened in a sandbox: commands, agents, requests, files and use",
    args: &[
        NAME,
        Arg::value("last", Some('n'), "<n>", "Show this many events (20 unless you say)"),
        Arg::flag("markdown", None, "Print the whole record as Markdown"),
    ],
    run: Some(record_run),
    methods: &[Method { name: "sandbox.record", handler: record }],
    examples: &[
        ("quayside sandbox record claude-shop", "Its summary and the last 20 events"),
        ("quayside sandbox record claude-shop --markdown > record.md", "The whole record, to keep or share"),
        ("quayside sandbox record claude-shop --json", "Every event, as the JSON export"),
    ],
    ..Command::EMPTY
};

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
    let json = ctx.json;
    let mut answer = ctx.follow("sandbox.start", json!({ "sandbox": name }), |out, note| {
        if !json {
            show_step(out, &note);
        }
    })?;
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
        let json = ctx.json;
        answer = ctx.follow("sandbox.start", json!({ "sandbox": name, "approve": answer["fingerprint"] }), |out, note| {
            if !json {
                show_step(out, &note);
            }
        })?;
    }
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let line = ctx.out.lamp(Tone::Run, &format!("Started {}.", answer["sandbox"]["name"].as_str().unwrap_or(name)));
        ctx.out.say(line);
    }
    if let Some(error) = answer["installError"].as_str() {
        return Err(Failure::failed(format!("Its install command didn't finish: {error}"))
            .with_hint(format!("Run it again from Quayside's Sandboxes page, or with quayside sandbox exec {name} -- sh -c '<command>'.")));
    }
    Ok(exit::OK)
}

/// What a stage of starting says on standard error, and the lines a build or an install prints.
fn step_text(step: &str, state: &str) -> Option<&'static str> {
    match (step, state) {
        ("build", "running") => Some("Building the devcontainer's Dockerfile…"),
        ("pull", "running") => Some("Pulling the image…"),
        ("disk", "running") => Some("Making its disk…"),
        ("gateway", "running") => Some("Starting the egress gateway…"),
        ("container", "running") => Some("Starting the sandbox…"),
        ("ports", "running") => Some("Opening its ports…"),
        ("install", "running") => Some("Running its install command…"),
        _ => None,
    }
}

fn show_step(out: &mut crate::cli::Out, note: &Value) {
    let (step, state) = (note["step"].as_str().unwrap_or_default(), note["state"].as_str().unwrap_or_default());
    match note["text"].as_str() {
        Some(text) if state == "running" && matches!(step, "build" | "install") => out.tell(out.dim(&format!("  {text}"))),
        Some(text) if state == "failed" => out.tell(format!("  {text}")),
        Some(_) => {}
        None => {
            if let Some(line) = step_text(step, state) {
                out.tell(line);
            }
        }
    }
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

/// The engine a sandbox runs on, checked. A microVM sandbox runs without one.
async fn engine_for(req: &Request, s: &Sandbox) -> Result<Option<(EngineKind, Backend)>, Failure> {
    if s.is_microvm() {
        return Ok(None);
    }
    let (kind, backend) = req.engine().await?;
    on_engine(kind, s)?;
    Ok(Some((kind, backend)))
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let kind = match req.engine().await {
            Ok((kind, _)) => kind,
            // microVM sandboxes are listed without an engine.
            Err(_) if sandbox::load(&req.state().data_dir()).iter().all(Sandbox::is_microvm) => req.state().saved_engine().unwrap_or(EngineKind::Docker),
            Err(e) => return Err(e),
        };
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
        let s = find(&req, &params.sandbox)?;
        let backend = engine_for(&req, &s).await?.map(|(_, b)| b);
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
        let dir = req.state().data_dir();
        if let Some(reviewed) = &params.approve {
            sandbox::approve(&dir, &s.id, reviewed)?;
        }
        let s = find(&req, &params.sandbox)?;
        let notes = req.notes.clone();
        let progress = move |step: sandbox::Step| {
            notes.send(serde_json::to_value(&step).unwrap_or_default());
        };
        let started = sandbox::start_on(backend.as_ref(), &dir, &s, sandbox::BY_CLI, &progress, &req.cancel).await?;
        let view = sandbox::view_of(backend.as_ref(), &dir, &s.id).await?;
        Ok(json!({ "started": true, "sandbox": view, "installError": started.install_error }))
    })
}

fn stop(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Named = req.params()?;
        let s = find(&req, &params.sandbox)?;
        let backend = engine_for(&req, &s).await?.map(|(_, b)| b);
        let dir = req.state().data_dir();
        sandbox::stop_on(backend.as_ref(), &s).await?;
        sandbox::note(&dir, &s.id, sandbox::BY_CLI, "Stopped it");
        let view = sandbox::view_of(backend.as_ref(), &dir, &s.id).await?;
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
        let s = find(&req, &params.sandbox)?;
        let not_running = || Failure::failed(format!("{} isn't running.", s.name)).with_hint(format!("Start it with quayside sandbox start {}.", s.name));
        // The end of the output, for the flight record.
        let mut tail = String::new();
        let send = |stream: usize, carry: &mut Vec<u8>, tail: &mut String| {
            let text = text(carry);
            tail.push_str(&text);
            if tail.len() > 8192 {
                let mut cut = tail.len() - 4096;
                while !tail.is_char_boundary(cut) {
                    cut += 1;
                }
                tail.drain(..cut);
            }
            text.is_empty() || req.notes.send(json!({ "stream": (if stream == 0 { "stdout" } else { "stderr" }), "text": text }))
        };
        let flush = |carry: &mut [Vec<u8>; 2]| {
            for (stream, rest) in carry.iter_mut().enumerate() {
                if !rest.is_empty() {
                    let text = String::from_utf8_lossy(&std::mem::take(rest)).into_owned();
                    req.notes.send(json!({ "stream": (if stream == 0 { "stdout" } else { "stderr" }), "text": text }));
                }
            }
        };
        let mut carry = [Vec::new(), Vec::new()];
        let began = std::time::Instant::now();
        if s.is_microvm() {
            if !sandbox::microvm::running(&s.id) {
                return Err(not_running());
            }
            let names = s.keys.clone();
            let keys = tokio::task::spawn_blocking(move || sandbox::keys::values(&names)).await.unwrap_or_default();
            let ran = sandbox::microvm::exec_following(&s, &keys, &params.command, params.workdir.as_deref(), &req.cancel, |stderr, bytes| {
                let stream = usize::from(stderr);
                carry[stream].extend_from_slice(bytes);
                send(stream, &mut carry[stream], &mut tail)
            })
            .await;
            flush(&mut carry);
            let code = match ran {
                Ok(code) => code,
                Err(EngineError::Cancelled) => return Err(Failure::interrupted()),
                Err(e) => return Err(e.into()),
            };
            let ran = sandbox::Ran { by: sandbox::BY_CLI, command: &params.command, exit_code: Some(code), began, stdout: &tail, stderr: "" };
            sandbox::record_command(&req.state().data_dir(), &s, ran);
            return Ok(json!({ "sandbox": s.name, "exitCode": code }));
        }
        let (kind, backend) = req.engine().await?;
        on_engine(kind, &s)?;
        if sandbox::status_of(&s, kind, &backend.containers().await?) != Status::Running {
            return Err(not_running());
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
        let (mut out_done, mut err_done) = (false, false);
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
                    if !send(stream, &mut carry[stream], &mut tail) {
                        let _ = child.kill().await;
                        return Err(Failure::interrupted());
                    }
                }
            }
        }
        flush(&mut carry);
        let status = child.wait().await.map_err(|e| Failure::failed(format!("Couldn't wait for the command: {e}")))?;
        telemetry::process(CallKind::Stream, &backend.exe, &args, started, Ok(status.code()));
        let output = tail;
        let ran = sandbox::Ran { by: sandbox::BY_CLI, command: &params.command, exit_code: status.code(), began, stdout: &output, stderr: "" };
        sandbox::record_command(&req.state().data_dir(), &s, ran);
        Ok(json!({ "sandbox": s.name, "exitCode": status.code() }))
    })
}

// ───────────── Presets, new sandboxes, ports and flight records ─────────────

fn presets_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("sandbox.presets", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = answer
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let keys: Vec<String> = p["saved"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|k| format!("{}{}", k["name"].as_str().unwrap_or_default(), if k["saved"] == Value::Bool(true) { " (saved)" } else { "" }))
                .collect();
            let hosts: Vec<&str> = p["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            vec![
                Cell::from(p["id"].as_str().unwrap_or_default()),
                Cell::from(p["name"].as_str().unwrap_or_default()),
                Cell::from(p["image"].as_str().unwrap_or_default()),
                Cell::from(keys.join(", ")),
                Cell::from(hosts.join(", ")),
            ]
        })
        .collect();
    ctx.out.table(&["PRESET", "AGENT", "IMAGE", "KEYS", "HOSTS"], &rows, Some(4));
    ctx.out.tell("Make one with quayside sandbox new <name> --preset <preset> --folder <path>.");
    Ok(exit::OK)
}

fn presets_list(_req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(serde_json::to_value(sandbox::sandbox_presets(Caller::current()).await?).unwrap_or_default()) })
}

/// A folder as the app needs it: a full path, from where the command runs. A folder on a network
/// share is refused, as the app would refuse it: a sandbox shares folders on this computer's drives.
fn full_path(folder: &str) -> Result<String, Failure> {
    let path = std::path::Path::new(folder);
    let full = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().map_err(|e| Failure::failed(e.to_string()))?.join(path) };
    let full = full.canonicalize().map_err(|_| Failure::not_found(format!("There's no folder at {folder}.")))?;
    local_folder(&full.display().to_string())
}

/// A canonical path as people write it, `\\?\C:\src` as `C:\src` and `\\?\UNC\server\share` as
/// `\\server\share`, or why a sandbox can't share it.
fn local_folder(canonical: &str) -> Result<String, Failure> {
    let plain = match canonical.strip_prefix(r"\\?\") {
        Some(rest) => rest.strip_prefix(r"UNC\").map_or_else(|| rest.to_string(), |share| format!(r"\\{share}")),
        None => canonical.to_string(),
    };
    if plain.starts_with(r"\\") {
        return Err(Failure::unsupported(format!("{plain} is on a network share. A sandbox shares folders on this computer's own drives.")));
    }
    Ok(plain)
}

fn new_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let folder = parsed.value("folder").map(full_path).transpose()?;
    let disk_gb =
        parsed.value("disk-gb").map(|g| g.parse::<u32>().map_err(|_| Failure::usage("--disk-gb is a whole number of GB, such as 32."))).transpose()?;
    if disk_gb.is_some() && !parsed.flag("microvm") {
        return Err(Failure::usage("--disk-gb sizes a microVM's disk: add --microvm."));
    }
    let params = json!({
        "name": parsed.required("name"),
        "preset": parsed.value("preset"),
        "folder": folder,
        "image": parsed.value("image"),
        "microvm": parsed.flag("microvm"),
        "diskGb": disk_gb,
    });
    let json = ctx.json;
    let answer = ctx.follow("sandbox.new", params, |out, note| {
        if !json && let Some(text) = note["text"].as_str() {
            out.tell(text);
        }
    })?;
    if json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["sandbox"]["name"].as_str().unwrap_or_default().to_string();
    let line = match answer["sandbox"]["preset"].as_str().and_then(presets::preset) {
        Some(p) => format!("Made {name} from the {} preset.", p.name),
        None => format!("Made {name}."),
    };
    ctx.out.say(line);
    for key in answer["missingKeys"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ctx.out.tell(format!("{key} isn't saved yet. Save it on Quayside's Sandboxes page, or sign the agent in inside the sandbox."));
    }
    ctx.out.tell(format!("Nothing runs until you approve what it can reach: quayside sandbox start {name}"));
    Ok(exit::OK)
}

fn create(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Params {
            name: String,
            preset: Option<String>,
            folder: Option<String>,
            image: Option<String>,
            #[serde(default)]
            microvm: bool,
            #[serde(default)]
            disk_gb: Option<u32>,
        }
        let p: Params = req.params()?;
        let preset = match p.preset.as_deref() {
            Some(id) => Some(
                presets::preset(id)
                    .ok_or_else(|| Failure::usage(format!("There's no preset named {id}.")).with_hint("Run quayside sandbox presets to see them."))?,
            ),
            None => None,
        };
        if p.microvm {
            if p.image.is_some() {
                return Err(Failure::usage(
                    "A microVM runs NVX's Ubuntu, so --image doesn't apply. Leave it out, or drop --microvm to run the image on an engine.",
                ));
            }
            return create_microvm(&req, &p.name, preset, p.folder.as_deref(), p.disk_gb).await;
        }
        let (kind, backend) = req.engine().await?;
        // A runtime that isolates here: one checked already, or the first offered, checked now.
        let offered = isolation::isolation(&backend).await?;
        if let Some(reason) = offered.reason {
            return Err(EngineError::Unsupported(reason).into());
        }
        let runtime = match offered.runtimes.iter().find(|r| r.check.as_ref().is_some_and(|c| c.ok)) {
            Some(r) => r.name.clone(),
            None => {
                let first = offered.runtimes.first().ok_or_else(|| Failure::unsupported("This engine offers no runtime that isolates."))?;
                req.notes.send(
                    json!({ "text": format!("Checking that {} gives a container its own kernel…", first.name.as_deref().unwrap_or("Apple's container VM")) }),
                );
                let check = isolation::boot_check(&backend, first.name.as_deref()).await?;
                if !check.ok {
                    return Err(Failure::unsupported(check.message));
                }
                first.name.clone()
            }
        };
        let mut new = sandbox::NewSandbox::plain(
            &p.name,
            p.image.as_deref().or(preset.map(|pr| pr.image)).unwrap_or("ubuntu:24.04"),
            runtime.as_deref(),
            preset.map_or(sandbox::egress::Network::Off, |pr| sandbox::egress::Network::Allow { hosts: pr.hosts.iter().map(|h| h.to_string()).collect() }),
            Vec::new(),
        );
        if let Some(folder) = &p.folder {
            let (target, writable) = if preset.is_some() { (presets::WORKSPACE, true) } else { ("/work", false) };
            new.shares.push(sandbox::Share { host: folder.clone(), target: target.into(), writable });
        }
        if let Some(pr) = preset {
            new.preset = Some(pr.id.into());
            new.keys = pr.keys.iter().map(|k| k.to_string()).collect();
            new.install = Some(pr.install.into());
            new.workdir = Some(presets::WORKSPACE.into());
            // Apple's containers take CPU and memory limits only.
            new.limits = if kind == EngineKind::Apple { sandbox::Limits { swap_mb: None, pids: None, ..pr.limits } } else { pr.limits };
            if let Some(reason) = sandbox::keys::refusal(&backend) {
                new.keys.clear();
                req.notes.send(json!({ "text": reason }));
            }
        }
        let dir = req.state().data_dir();
        let made = sandbox::change(&dir, |list| {
            let s = sandbox::validate(kind, new, list, |runtime| isolation::verified(kind, runtime).is_some(), |path| std::path::Path::new(path).is_dir())?;
            list.push(s.clone());
            Ok(s)
        })?;
        sandbox::note(&dir, &made.id, sandbox::BY_CLI, "Made it");
        let missing: Vec<&String> = made.keys.iter().filter(|k| !sandbox::keys::saved_cached(k)).collect();
        let view = sandbox::view_of(Some(&backend), &dir, &made.id).await?;
        Ok(json!({ "sandbox": view, "missingKeys": missing }))
    })
}

/// A sandbox in a microVM of its own: NVX's Ubuntu, with a preset's agent installed under its home
/// along with Node.js, which the userland lacks.
async fn create_microvm(
    req: &Request,
    name: &str,
    preset: Option<&'static presets::Preset>,
    folder: Option<&str>,
    disk_gb: Option<u32>,
) -> Result<Value, Failure> {
    let dir = req.state().data_dir();
    let refused = {
        let dir = dir.clone();
        tokio::task::spawn_blocking(move || sandbox::microvm::refusal(&dir)).await.map_err(|e| Failure::failed(e.to_string()))?
    };
    if let Some(reason) = refused {
        return Err(Failure::unsupported(reason));
    }
    let mut new = sandbox::NewSandbox::plain(name, "", None, sandbox::egress::Network::Off, Vec::new());
    new.microvm = Some(sandbox::microvm::NewVm { disk_gb });
    if let Some(folder) = folder {
        let (target, writable) = if preset.is_some() { (presets::WORKSPACE, true) } else { ("/work", false) };
        new.shares.push(sandbox::Share { host: folder.to_string(), target: target.into(), writable });
    }
    if let Some(pr) = preset {
        let install = presets::microvm_install(pr).ok_or_else(|| {
            Failure::unsupported(format!("{} installs with pip, and a microVM's Ubuntu has no Python. Drop --microvm to run it on an engine.", pr.name))
        })?;
        let hosts = pr.hosts.iter().chain(presets::MICROVM_HOSTS).map(|h| h.to_string()).collect();
        new.network = sandbox::egress::Network::Allow { hosts };
        new.preset = Some(pr.id.into());
        new.keys = pr.keys.iter().map(|k| k.to_string()).collect();
        new.install = Some(install);
        new.workdir = Some(presets::WORKSPACE.into());
        // A microVM takes CPUs and memory; it has no swap or process cap to set.
        new.limits = sandbox::Limits { memory_mb: pr.limits.memory_mb, ..sandbox::Limits::default() };
    }
    let kind = req.state().active().map(|a| a.kind).or_else(|| req.state().saved_engine()).unwrap_or(EngineKind::Docker);
    let made = sandbox::change(&dir, |list| {
        let s = sandbox::validate(kind, new, list, |_| false, |path| std::path::Path::new(path).is_dir())?;
        list.push(s.clone());
        Ok(s)
    })?;
    sandbox::note(&dir, &made.id, sandbox::BY_CLI, "Made it");
    let missing: Vec<&String> = made.keys.iter().filter(|k| !sandbox::keys::saved_cached(k)).collect();
    let view = sandbox::view_of(None, &dir, &made.id).await?;
    Ok(json!({ "sandbox": view, "missingKeys": missing }))
}

fn expose_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let port: u16 = parsed.required("port").parse().map_err(|_| Failure::usage("The port is a number from 1 to 65535."))?;
    let host_port = parsed.value("host-port").map(|p| p.parse::<u16>().map_err(|_| Failure::usage("--host-port is a number from 1 to 65535."))).transpose()?;
    let close = parsed.flag("close");
    let answer = ctx.call("sandbox.expose", json!({ "sandbox": parsed.required("sandbox"), "port": port, "hostPort": host_port, "close": close }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["sandbox"].as_str().unwrap_or_default();
    if close {
        ctx.out.say(format!("Closed port {port} of {name}."));
    } else {
        let url = answer["url"].as_str().unwrap_or_default();
        ctx.out.say(format!("Port {port} of {name} answers at {url}"));
        if answer["open"] == Value::Bool(false) {
            ctx.out.tell(format!("It opens when {name} starts."));
        }
        ctx.out.tell("A server in the sandbox has to listen on 0.0.0.0, not 127.0.0.1, to be reached.");
    }
    Ok(exit::OK)
}

fn expose(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Params {
            sandbox: String,
            port: u16,
            host_port: Option<u16>,
            #[serde(default)]
            close: bool,
        }
        let p: Params = req.params()?;
        let s = find(&req, &p.sandbox)?;
        let engine = engine_for(&req, &s).await?;
        let backend = engine.as_ref().map(|(_, b)| b);
        let dir = req.state().data_dir();
        if p.close {
            sandbox::unexpose_on(backend, &dir, &s, p.port, sandbox::BY_CLI).await?;
            return Ok(json!({ "sandbox": s.name, "port": p.port, "closed": true }));
        }
        let port = sandbox::expose_on(backend, &dir, &s, sandbox::ports::NewPort { port: p.port, host_port: p.host_port }, sandbox::BY_CLI).await?;
        let open = match &engine {
            Some((kind, b)) => sandbox::status_of(&s, *kind, &b.containers().await?) == Status::Running,
            None => sandbox::microvm::running(&s.id),
        };
        Ok(json!({ "sandbox": s.name, "port": port.port, "hostPort": port.host_port, "url": format!("http://127.0.0.1:{}", port.host_port), "open": open }))
    })
}

fn record_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let format = if parsed.flag("markdown") {
        "markdown"
    } else if ctx.json {
        "json"
    } else {
        "summary"
    };
    let last = parsed.number("last", 20, 2000)?;
    let answer = ctx.call("sandbox.record", json!({ "sandbox": parsed.required("sandbox"), "format": format, "last": last }))?;
    match format {
        "markdown" => {
            ctx.out.raw(answer["markdown"].as_str().unwrap_or_default(), false);
            return Ok(exit::OK);
        }
        "json" => {
            ctx.out.json(&answer);
            return Ok(exit::OK);
        }
        _ => {}
    }
    for line in summary_lines(&answer) {
        ctx.out.say(line);
    }
    let events: Vec<flight::Event> = serde_json::from_value(answer["events"].clone()).unwrap_or_default();
    let rows: Vec<Vec<Cell>> = events
        .iter()
        .filter_map(|e| {
            let (who, what) = flight::describe(e)?;
            let time = flight::stamp(e.at_ms());
            Some(vec![Cell::from(time.split(' ').nth(1).unwrap_or_default()), Cell::from(who), Cell::from(what)])
        })
        .collect();
    if !rows.is_empty() {
        ctx.out.say("");
        ctx.out.table(&["TIME (UTC)", "WHO", "WHAT"], &rows, Some(2));
    }
    Ok(exit::OK)
}

/// The summary of a flight record, in a few lines.
fn summary_lines(answer: &Value) -> Vec<String> {
    let s = &answer["summary"];
    let n = |k: &str| s[k].as_u64().unwrap_or_default();
    let recording = if answer["recording"] == Value::Bool(true) { "recording now" } else { "not recording: it isn't running" };
    let mut lines = vec![
        format!("{}: {recording}.", answer["sandbox"].as_str().unwrap_or_default()),
        format!("{} commands ({} failed), {} agent tool calls.", n("commands"), n("failedCommands"), n("toolCalls")),
        format!("{} requests through the gateway, {} refused. {} file changes.", n("requests"), n("denied"), n("filesChanged")),
    ];
    let hosts: Vec<String> = s["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .take(5)
        .map(|h| format!("{} ({})", h["host"].as_str().unwrap_or_default(), h["requests"].as_u64().unwrap_or_default()))
        .collect();
    if !hosts.is_empty() {
        lines.push(format!("Busiest hosts: {}.", hosts.join(", ")));
    }
    lines
}

fn record(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            sandbox: String,
            format: String,
            #[serde(default)]
            last: Option<usize>,
        }
        let p: Params = req.params()?;
        let s = find(&req, &p.sandbox)?;
        let dir = req.state().data_dir();
        let recording = sandbox::recorder::recording(&s.id);
        tokio::task::spawn_blocking(move || match p.format.as_str() {
            "markdown" => Ok(json!({ "markdown": sandbox::export_text(&dir, &s, true) })),
            "json" => serde_json::from_str::<Value>(&sandbox::export_text(&dir, &s, false)).map_err(|e| Failure::failed(e.to_string())),
            _ => {
                let events = flight::read(&dir, &s.id);
                let summary = flight::summarize(&events);
                let last = p.last.unwrap_or(20).min(2000);
                let shown: Vec<&flight::Event> = events.iter().filter(|e| !matches!(e, flight::Event::Sample { .. })).collect();
                let shown = &shown[shown.len().saturating_sub(last)..];
                Ok(json!({ "sandbox": s.name, "recording": recording, "summary": summary, "events": shown }))
            }
        })
        .await
        .map_err(|e| Failure::failed(e.to_string()))?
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
    fn a_folder_reads_as_typed_and_a_network_share_is_refused_by_its_own_name() {
        assert_eq!(local_folder(r"\\?\C:\src\shop").unwrap(), r"C:\src\shop");
        assert_eq!(local_folder("/home/dev/shop").unwrap(), "/home/dev/shop");
        // B13: the share was named `UNC\server\share\proj`, which the app then refused as not a full path.
        let share = local_folder(r"\\?\UNC\fileserver\team\shop").unwrap_err();
        assert_eq!(share.message, r"\\fileserver\team\shop is on a network share. A sandbox shares folders on this computer's own drives.");
        assert_eq!(share.exit_code(), exit::UNSUPPORTED);
        assert!(local_folder(r"\\wsl.localhost\Ubuntu\home\dev").is_err());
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
