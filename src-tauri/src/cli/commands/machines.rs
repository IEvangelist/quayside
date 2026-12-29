//! `quayside machines`: the Linux machines on this computer, as the Machines page lists them: WSL
//! distros, Podman machines, Lima instances and Apple's container machines, and starting,
//! stopping or taking a snapshot of one. Linux machines is a Labs feature: while it's off, each
//! command says how to turn it on and exits with code 6. Making, restoring and deleting machines
//! stay on the Machines page, where Quayside shows what changes first.

use serde_json::{Value, json};
use tauri::Manager;

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    features::FeatureId,
    machines::{self, Action, Look, Machine, MachineState, snapshots},
    state::AppState,
};

pub const COMMAND: Command = Command {
    name: "machines",
    summary: "List Linux machines; start, stop or take a snapshot of one",
    order: 49,
    default: Some("list"),
    subcommands: &[LIST, START, STOP, SNAPSHOT],
    ..Command::EMPTY
};

const MACHINE: Arg =
    Arg::positional("machine", "A machine's name, or its id (wsl/Ubuntu-24.04) when two share a name").complete(Complete::App("machines.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List WSL distros, Podman machines, Lima instances and Apple's container machines",
    run: Some(list_run),
    methods: &[Method { name: "machines.list", handler: list }, Method { name: "machines.names", handler: machine_names }],
    examples: &[
        ("quayside machines", "Each machine with its state, its disk and its snapshots"),
        ("quayside machines --json", "The same as JSON, as the MCP tool list_machines gives it"),
    ],
    ..Command::EMPTY
};

const START: Command = Command {
    name: "start",
    summary: "Start a machine, or wake one Resource saver rested",
    args: &[MACHINE],
    run: Some(start_run),
    methods: &[Method { name: "machines.action", handler: action }],
    examples: &[("quayside machines start ubuntu", "Start the WSL distro ubuntu and keep it running")],
    ..Command::EMPTY
};

const STOP: Command = Command {
    name: "stop",
    summary: "Stop a machine and everything running in it",
    args: &[MACHINE],
    run: Some(stop_run),
    // machines.action, which start serves.
    examples: &[("quayside machines stop ubuntu", "Stop the WSL distro ubuntu")],
    ..Command::EMPTY
};

const SNAPSHOT: Command = Command {
    name: "snapshot",
    summary: "Take a snapshot of a machine, as Take Snapshot… does",
    args: &[
        MACHINE,
        Arg::value("note", None, "<text>", "A note shown with it, such as what you're about to change"),
        Arg::flag("stop", None, "Stop it while it's copied, so files hold still, then start it again"),
    ],
    run: Some(snapshot_run),
    methods: &[Method { name: "machines.snapshot", handler: snapshot }],
    examples: &[
        ("quayside machines snapshot ubuntu --note \"before upgrading\"", "Copy ubuntu into a snapshot with a note"),
        ("quayside machines snapshot ubuntu --stop", "Stop ubuntu for the copy, then start it again"),
    ],
    ..Command::EMPTY
};

// ───────────── In the terminal ─────────────

/// A machine's state as a lamp.
pub fn lamp(state: &str) -> (Tone, &str) {
    match state {
        "running" => (Tone::Run, "running"),
        "resting" => (Tone::Off, "resting"),
        "starting" | "waking" => (Tone::Busy, "starting"),
        "stopping" => (Tone::Busy, "stopping"),
        "broken" => (Tone::Bad, "broken"),
        "stopped" => (Tone::Off, "stopped"),
        _ => (Tone::Off, "unknown"),
    }
}

/// "3 snapshots, 2.4 GB", or nothing.
pub fn snapshots_text(m: &Value) -> String {
    let count = m["snapshots"]["count"].as_u64().unwrap_or(0);
    let bytes = m["snapshots"]["bytes"].as_u64().unwrap_or(0);
    match (count, bytes) {
        (0, _) => String::new(),
        (n, 0) => names::count(n, "snapshot", "snapshots"),
        (n, b) => format!("{}, {}", names::count(n, "snapshot", "snapshots"), names::size(b)),
    }
}

fn row(m: &Value) -> Vec<Cell> {
    let (tone, word) = lamp(m["state"].as_str().unwrap_or_default());
    let name = match m["default"].as_bool() {
        Some(true) => format!("{} (default)", m["name"].as_str().unwrap_or_default()),
        _ => m["name"].as_str().unwrap_or_default().to_string(),
    };
    let kind = match m["provider"].as_str() {
        Some("wsl") => format!("WSL {}", m["version"].as_u64().unwrap_or(2)),
        Some("podman") => "Podman".into(),
        Some("lima") => "Lima".into(),
        Some("apple") => "Apple".into(),
        _ => String::new(),
    };
    vec![
        Cell::from(name),
        Cell::from(kind),
        Cell::lamp(tone, word),
        Cell::from(m["diskBytes"].as_u64().map(names::size).unwrap_or_default()),
        Cell::from(snapshots_text(m)),
    ]
}

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("machines.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let list = answer["machines"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        ctx.out.say("There are no Linux machines here. Make one on Quayside's Machines page: quayside open machines");
    } else {
        let rows: Vec<Vec<Cell>> = list.iter().map(row).collect();
        ctx.out.table(&["MACHINE", "KIND", "STATE", "DISK", "SNAPSHOTS"], &rows, Some(0));
    }
    for p in answer["providers"].as_array().into_iter().flatten().filter(|p| p["available"] == Value::Bool(false)) {
        if let Some(why) = p["reason"].as_str() {
            ctx.out.tell(format!("{}: {why}", p["label"].as_str().unwrap_or_default()));
        }
    }
    Ok(exit::OK)
}

fn act_run(ctx: &mut Ctx, parsed: &Parsed, action: &str) -> Result<i32, Failure> {
    let machine = parsed.required("machine");
    let answer = ctx.call("machines.action", json!({ "machine": machine, "action": action }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["name"].as_str().unwrap_or(machine);
    let (tone, word) = lamp(answer["state"].as_str().unwrap_or_default());
    let line = ctx.out.lamp(tone, &format!("{name} is {word}."));
    ctx.out.say(line);
    Ok(exit::OK)
}

fn start_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    act_run(ctx, parsed, "start")
}

fn stop_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    act_run(ctx, parsed, "stop")
}

fn snapshot_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let machine = parsed.required("machine");
    let json = ctx.json;
    let params = json!({ "machine": machine, "note": parsed.value("note"), "stop": parsed.flag("stop") });
    let done = ctx.follow("machines.snapshot", params, |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(line);
        }
    })?;
    if json {
        ctx.out.json(&done);
        return Ok(exit::OK);
    }
    ctx.out.say(done["verdict"]["summary"].as_str().unwrap_or("Took the snapshot."));
    Ok(exit::OK)
}

// ───────────── In the app ─────────────

fn on() -> Result<(), Failure> {
    if crate::features::enabled(FeatureId::LinuxMachines) {
        Ok(())
    } else {
        Err(Failure::new("featureOff", crate::features::refusal(FeatureId::LinuxMachines)).with_hint("Run quayside features on linux-machines to turn it on."))
    }
}

fn look(req: &Request) -> Look {
    Look::here(&req.state())
}

async fn find(req: &Request, wanted: &str) -> Result<(Look, Machine), Failure> {
    let look = look(req);
    let machine = machines::resolve(&machines::overview(&look).await.machines, wanted)
        .map_err(|e| Failure::not_found(e.to_string()).with_hint("Run quayside machines to see them."))?;
    Ok((look, machine))
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        on()?;
        Ok(serde_json::to_value(machines::overview(&look(&req)).await).unwrap_or_default())
    })
}

fn machine_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        if on().is_err() {
            return Ok(json!([]));
        }
        let list = machines::overview(&look(&req)).await.machines;
        Ok(json!(list.iter().map(|m| json!([m.name, m.provider.noun()])).collect::<Vec<_>>()))
    })
}

fn action(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            machine: String,
            action: String,
        }
        on()?;
        let params: Params = req.params()?;
        let action = match params.action.as_str() {
            "start" => Action::Start,
            "stop" => Action::Stop,
            other => return Err(Failure::usage(format!("{} isn't something a machine does.", machines::shown(other)))),
        };
        let (look, m) = find(&req, &params.machine).await?;
        if action == Action::Start && m.state == MachineState::Running {
            return Ok(serde_json::to_value(&m).unwrap_or_default());
        }
        let after = machines::act(&look, m.provider, &m.name, action).await?;
        machines::changed(&req.app);
        Ok(serde_json::to_value(after).unwrap_or_default())
    })
}

fn snapshot(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            machine: String,
            #[serde(default)]
            note: Option<String>,
            #[serde(default)]
            stop: bool,
        }
        on()?;
        let params: Params = req.params()?;
        let (look, m) = find(&req, &params.machine).await?;
        machines::allowed(&m.can.snapshot)?;
        let note = snapshots::check_note(params.note)?;
        let _busy = machines::Busy::claim(m.provider, &m.name)?;
        let job = format!("cli-machine-snapshot-{:016x}", crate::telemetry::random_u64());
        let token = req.state().start_job(&job)?;
        // Ctrl+C in the terminal ends the connection, which cancels the snapshot.
        let (app, cancel, id) = (req.app.clone(), req.cancel.clone(), job.clone());
        let hang_up = tauri::async_runtime::spawn(async move {
            cancel.cancelled().await;
            app.state::<AppState>().cancel_job(&id);
        });
        let notes = req.notes.clone();
        let last = std::sync::Mutex::new((String::new(), std::time::Instant::now()));
        let send = move |r: &machines::Report| {
            let Some(step) = r.steps.iter().find(|s| s.status == machines::StepStatus::Running) else { return };
            let line = match r.transfer {
                Some(t) => format!("{} · {}", step.title, names::size(t.bytes)),
                None => step.title.clone(),
            };
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            if line != last.0 && (last.1.elapsed() >= std::time::Duration::from_secs(1) || !line.starts_with(&step.title) || r.transfer.is_none()) {
                notes.send(json!({ "line": line }));
                *last = (line, std::time::Instant::now());
            }
        };
        let result = snapshots::take(&look, &m, note, params.stop, snapshots::Reason::You, &token, &send).await;
        hang_up.abort();
        req.state().finish_job(&job);
        machines::changed(&req.app);
        Ok(serde_json::to_value(result?).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rows_read_as_the_machines_page_shows_them() {
        let m = json!({ "name": "Ubuntu-24.04", "provider": "wsl", "version": 2, "default": true, "state": "resting", "diskBytes": 4_617_089_843u64, "snapshots": { "count": 3, "bytes": 2_400_000_000u64 } });
        let cells: Vec<String> = row(&m).iter().map(|c| c.text.clone()).collect();
        assert_eq!(cells, ["Ubuntu-24.04 (default)", "WSL 2", "resting", "4.3 GB", "3 snapshots, 2.2 GB"]);
        let lima = json!({ "name": "default", "provider": "lima", "state": "broken", "snapshots": { "count": 0, "bytes": 0 } });
        assert_eq!(row(&lima).iter().map(|c| c.text.clone()).collect::<Vec<_>>(), ["default", "Lima", "broken", "", ""]);
        assert_eq!(lamp("waking"), (Tone::Busy, "starting"));
        assert_eq!(snapshots_text(&json!({ "snapshots": { "count": 1, "bytes": 0 } })), "1 snapshot");
    }
}
