//! `quayside apps`: the apps on the engine Quayside uses, as the Apps page lists them, and `up`,
//! `down`, `start`, `stop` and `restart`, which run the page's own actions as jobs: each step
//! prints as it happens, and Ctrl+C cancels it. `up` checks the app first, as Start does, and asks
//! before going ahead when the check finds a problem; `down` says what it deletes and asks.

use serde_json::{Value, json};

use crate::{
    apps::{AppAction, AppOp},
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    telemetry::Caller,
};

const APP: Arg = Arg::optional("app", "An app's name, or its compose file or the folder it's in; the folder you're in unless you name another")
    .complete(Complete::App("apps.names"));
const YES: Arg = Arg::flag("yes", Some('y'), "Go ahead without asking");

const LIST: Command = Command {
    name: "list",
    summary: "List the apps on the engine Quayside uses",
    run: Some(list),
    examples: &[("quayside apps", "Each app with its state, ports and compose file"), ("quayside apps --json", "Every app as the Apps page reads it")],
    ..Command::EMPTY
};

const UP: Command = Command {
    name: "up",
    summary: "Start an app from its compose file, making or updating its containers",
    args: &[APP, YES],
    run: Some(up),
    examples: &[
        ("quayside apps up", "Start the app in ./compose.yaml, after checking what would stop it"),
        ("quayside apps up shop --yes", "Start shop without asking, even when the check finds a problem"),
    ],
    ..Command::EMPTY
};

const DOWN: Command = Command {
    name: "down",
    summary: "Remove an app's containers and networks, and with --volumes its data",
    args: &[APP, Arg::flag("volumes", None, "Delete its volumes too, with the data in them"), YES],
    run: Some(down),
    examples: &[("quayside apps down shop", "Say what goes, ask, then remove shop's containers and networks")],
    ..Command::EMPTY
};

const START: Command = Command {
    name: "start",
    summary: "Start an app's stopped containers",
    args: &[APP],
    run: Some(start),
    examples: &[("quayside apps start shop", "Start shop's containers in the order they depend on each other")],
    ..Command::EMPTY
};

const STOP: Command = Command {
    name: "stop",
    summary: "Stop an app's containers; they keep their files",
    args: &[APP],
    run: Some(stop),
    examples: &[("quayside apps stop shop", "Stop shop's containers, last first")],
    ..Command::EMPTY
};

const RESTART: Command = Command {
    name: "restart",
    summary: "Restart an app's containers",
    args: &[APP],
    run: Some(restart),
    examples: &[("quayside apps restart shop", "Restart every container in shop")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "apps",
    summary: "List apps, and start, stop, restart or remove one",
    order: 39,
    subcommands: &[LIST, UP, DOWN, START, STOP, RESTART],
    default: Some("list"),
    methods: &[
        Method { name: "apps.list", handler: apps },
        Method { name: "apps.names", handler: app_names },
        Method { name: "apps.plan", handler: plan },
        Method { name: "apps.run", handler: run_job },
    ],
    examples: &[
        ("quayside apps", "Each app with its state, ports and compose file"),
        ("quayside apps up", "Start the app in ./compose.yaml"),
        ("quayside apps down shop --volumes", "Remove shop and the data in its volumes, after asking"),
    ],
    ..Command::EMPTY
};

/// An app's state as a lamp, as the Apps page shows it.
pub fn lamp(app: &Value) -> (Tone, String) {
    let status = &app["status"];
    match status["phase"].as_str().unwrap_or_default() {
        "up" => (Tone::Run, "running".into()),
        "starting" => (Tone::Busy, "starting".into()),
        "partial" => (Tone::Warn, format!("{} of {} running", status["longRunningUp"], status["longRunning"])),
        "unhealthy" => (Tone::Bad, "unhealthy".into()),
        "failed" => (Tone::Bad, "init failed".into()),
        "stopped" => (Tone::Off, "stopped".into()),
        "missing" => (Tone::Warn, "file missing".into()),
        _ => (Tone::Off, "not started".into()),
    }
}

/// Published ports as `localhost:8080->80/tcp`, once each.
fn ports(app: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    for e in app["endpoints"].as_array().into_iter().flatten() {
        let ip = e["hostIp"].as_str().filter(|ip| !matches!(*ip, "" | "0.0.0.0" | "::" | "[::]")).unwrap_or("localhost");
        let text = format!("{ip}:{}->{}/{}", e["hostPort"], e["containerPort"], e["protocol"].as_str().unwrap_or("tcp"));
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out.join(", ")
}

fn list(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("apps.list", json!({}))?;
    let mut apps = answer.as_array().cloned().unwrap_or_default();
    apps.sort_by_key(|a| a["name"].as_str().unwrap_or_default().to_ascii_lowercase());
    if ctx.json {
        ctx.out.json(&Value::Array(apps));
        return Ok(exit::OK);
    }
    if apps.is_empty() {
        if ctx.out.tty {
            ctx.out.say("There are no apps. quayside apps up starts the one in the folder you're in.");
        }
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = apps
        .iter()
        .map(|a| {
            let (tone, word) = lamp(a);
            let services = a["workloads"].as_array().map_or(0, Vec::len);
            vec![
                Cell::from(a["name"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(services.to_string()),
                Cell::from(ports(a)),
                Cell::from(a["file"].as_str().unwrap_or_default()),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "STATE", "SERVICES", "PORTS", "COMPOSE FILE"], &rows, Some(4));
    Ok(exit::OK)
}

/// What the app needs to find the app someone means: a compose file's full path, or a name.
fn target(parsed: &Parsed) -> Result<Value, Failure> {
    let typed = parsed.positional("app").unwrap_or(".");
    Ok(match super::check::local(typed)? {
        Some(file) => json!({ "file": file, "name": null }),
        None => json!({ "file": null, "name": typed }),
    })
}

/// What `action` will do to an app: the app as the Apps page reads it, and for `up` what its check
/// found.
fn planned(ctx: &mut Ctx, parsed: &Parsed, action: &str) -> Result<Value, Failure> {
    let mut params = target(parsed)?;
    params["action"] = json!(action);
    ctx.call("apps.plan", params)
}

fn up(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = planned(ctx, parsed, "up")?;
    let name = plan["app"]["name"].as_str().unwrap_or_default().to_string();
    let findings = plan["findings"].as_array().cloned().unwrap_or_default();
    let problems: Vec<&Value> = findings.iter().filter(|f| f["severity"] == "problem").collect();
    if !ctx.json {
        for f in &findings {
            let tone = if f["severity"] == "problem" { Tone::Bad } else { Tone::Warn };
            let head = ctx.out.lamp(tone, f["title"].as_str().unwrap_or_default());
            ctx.out.tell(head);
            for part in ["detail", "fix"] {
                if let Some(text) = f[part].as_str().filter(|t| !t.is_empty()) {
                    ctx.out.tell(format!("  {text}"));
                }
            }
        }
    }
    if !problems.is_empty() && !parsed.flag("yes") {
        let question = format!("{name} has {} to fix first. Start it anyway?", names::count(problems.len() as u64, "problem", "problems"));
        if !ctx.confirm(&question, "--yes")? {
            return Err(Failure::declined(format!("{name} wasn't started.")));
        }
    }
    act(ctx, &plan, "up", false)
}

fn down(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = planned(ctx, parsed, "down")?;
    let name = plan["app"]["name"].as_str().unwrap_or_default().to_string();
    let volumes = parsed.flag("volumes");
    if !ctx.json {
        let containers: Vec<&str> = plan["app"]["workloads"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|w| w["containers"].as_array().into_iter().flatten())
            .filter_map(|c| c["containerName"].as_str())
            .collect();
        let these = if containers.is_empty() { String::new() } else { format!(" ({})", containers.join(", ")) };
        ctx.out.tell(if volumes {
            format!(
                "Removing {name} deletes its containers{these}, networks and volumes, including any data in those volumes. Images and the compose file stay. This can't be undone."
            )
        } else {
            format!("Removing {name} deletes its containers{these} and networks. Volumes keep their data, and starting the app again recreates everything else.")
        });
    }
    if !parsed.flag("yes") {
        let question = if volumes { format!("Remove {name} and its data?") } else { format!("Remove {name}?") };
        if !ctx.confirm(&question, "--yes")? {
            return Err(Failure::declined("Nothing was removed."));
        }
    }
    act(ctx, &plan, "down", volumes)
}

fn start(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = planned(ctx, parsed, "start")?;
    act(ctx, &plan, "start", false)
}

fn stop(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = planned(ctx, parsed, "stop")?;
    act(ctx, &plan, "stop", false)
}

fn restart(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = planned(ctx, parsed, "restart")?;
    act(ctx, &plan, "restart", false)
}

/// Runs an action on the app the plan found, printing what it does on standard error as it goes.
fn act(ctx: &mut Ctx, plan: &Value, action: &str, volumes: bool) -> Result<i32, Failure> {
    let app = &plan["app"];
    let name = app["name"].as_str().unwrap_or_default().to_string();
    let json = ctx.json;
    let params = json!({ "action": action, "name": name, "file": app["file"], "removeVolumes": volumes });
    let answer = ctx.follow("apps.run", params, |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(line);
        }
    })?;
    if json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    ctx.out.say(match action {
        "up" | "start" => format!("Started {name}."),
        "stop" => format!("Stopped {name}."),
        "restart" => format!("Restarted {name}."),
        _ if volumes => format!("Removed {name} and its volumes."),
        _ => format!("Removed {name}."),
    });
    Ok(exit::OK)
}

fn apps(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (engine, _) = req.engine().await?;
        let apps = crate::commands::apps_list(req.state(), engine, Caller::current()).await?;
        Ok(serde_json::to_value(apps).unwrap_or_default())
    })
}

/// App names for Tab completion, with their state. It never picks an engine: with none in use,
/// there's nothing to offer.
fn app_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let apps = crate::commands::apps_list(req.state(), active.kind, Caller::current()).await?;
        Ok(apps.iter().map(|a| json!([a.name, lamp(&serde_json::to_value(a).unwrap_or_default()).1])).collect())
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    action: AppAction,
    name: Option<String>,
    file: Option<String>,
    #[serde(default)]
    remove_volumes: bool,
}

/// Finds the app someone means, opening a compose file as the Apps page's Open does, and for `up`
/// runs the check Start runs first.
fn plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let target: Target = req.params()?;
        let (engine, _) = req.engine().await?;
        let name = match (&target.file, &target.name) {
            (Some(file), _) => crate::commands::app_open(req.state(), engine, file.clone(), Caller::current())?.name,
            (None, Some(name)) => name.clone(),
            (None, None) => return Err(Failure::usage("Name an app, or give its compose file.")),
        };
        let apps = crate::commands::apps_list(req.state(), engine, Caller::current()).await?;
        let app = find(&apps, &name, engine)?;
        let file = app.file.clone().filter(|_| !app.missing);
        let findings = match (target.action, &file) {
            (AppAction::Up, Some(file)) => crate::preflight::app_preflight(req.state(), engine, file.clone(), Caller::current()).await?.findings,
            (AppAction::Up, None) => {
                return Err(Failure::not_found(format!("Quayside doesn't know where {}'s compose file is.", shown(&name)))
                    .with_hint("Give its path instead, or run quayside apps up in its folder."));
            }
            _ => Vec::new(),
        };
        Ok(json!({ "app": app, "findings": findings }))
    })
}

/// The app by its name, or what was meant.
fn find<'a>(apps: &'a [crate::appmodel::AppModel], name: &str, engine: crate::engine::model::EngineKind) -> Result<&'a crate::appmodel::AppModel, Failure> {
    if let Some(app) = apps.iter().find(|a| a.name == name) {
        return Ok(app);
    }
    let failure = Failure::not_found(format!("There's no app named {} on {}.", shown(name), engine.display_name()));
    let near = crate::cli::args::closest(name, apps.iter().map(|a| a.name.as_str()));
    Err(match near {
        Some(near) => failure.with_hint(format!("Did you mean {near}?")),
        None => failure.with_hint("Run quayside apps to see them, or give an app's compose file."),
    })
}

fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// Runs an action as the Apps page does, as a job Ctrl+C cancels.
fn run_job(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let target: Target = req.params()?;
        let name = target.name.ok_or_else(|| Failure::usage("Name the app."))?;
        let (engine, _) = req.engine().await?;
        let action = target.action;
        let op = AppOp { action, name: name.clone(), file: target.file, remove_volumes: target.remove_volumes, checked: None };
        let job = req.job("app");
        crate::commands::app_job(req.app.clone(), req.state(), engine, op, job.id.clone(), req.channel("line"), Caller::current()).await?;
        Ok(json!({ "app": name, "action": format!("{action:?}").to_lowercase(), "removeVolumes": target.remove_volumes }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_lamp_reads_as_the_apps_page_shows_it() {
        let app = |phase: &str| json!({ "status": { "phase": phase, "longRunning": 3, "longRunningUp": 2 } });
        assert_eq!(lamp(&app("up")), (Tone::Run, "running".into()));
        assert_eq!(lamp(&app("partial")), (Tone::Warn, "2 of 3 running".into()));
        assert_eq!(lamp(&app("notStarted")), (Tone::Off, "not started".into()));
        assert_eq!(lamp(&app("missing")), (Tone::Warn, "file missing".into()));
        let web = json!({ "endpoints": [
            { "hostIp": "0.0.0.0", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" },
            { "hostIp": "::", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" },
            { "hostIp": "127.0.0.1", "hostPort": 5432, "containerPort": 5432, "protocol": "tcp" },
        ] });
        assert_eq!(ports(&web), "localhost:8080->80/tcp, 127.0.0.1:5432->5432/tcp");
    }
}
