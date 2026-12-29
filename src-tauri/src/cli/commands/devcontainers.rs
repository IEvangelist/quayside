//! `quayside devcontainers`: the dev containers on the engine and in folders opened in Quayside, as
//! the Dev Containers page lists them. `rebuild` says what the Dev Container CLI does, asks, then
//! prints each step as it settles; `open` opens one in VS Code. Both take a dev container's name or
//! its folder, the folder you're in unless you say.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit, steps},
    devcontainers::{DevContainerApp, actions::Op, commands as dev_commands, tool},
    telemetry::Caller,
};

const DEV: Arg = Arg::optional("devcontainer", "A dev container's name, or its folder; the folder you're in unless you name another")
    .complete(Complete::App("devcontainers.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List dev containers",
    run: Some(list),
    examples: &[("quayside devcontainers", "Each dev container with its state and folder")],
    ..Command::EMPTY
};

const REBUILD: Command = Command {
    name: "rebuild",
    summary: "Build a dev container again from its devcontainer.json, as VS Code's Rebuild does",
    args: &[
        DEV,
        Arg::flag("no-cache", None, "Build the image without the cache, picking up a newer base image and features"),
        Arg::flag("yes", Some('y'), "Go ahead without asking"),
    ],
    run: Some(rebuild),
    examples: &[("quayside devcontainers rebuild", "Rebuild the dev container for the folder you're in, after asking")],
    ..Command::EMPTY
};

const OPEN: Command = Command {
    name: "open",
    summary: "Open a dev container in VS Code",
    args: &[DEV],
    run: Some(open),
    examples: &[("quayside devcontainers open", "Open the folder you're in, in its dev container, in VS Code")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "devcontainers",
    summary: "List dev containers, rebuild one, or open one in VS Code",
    order: 46,
    subcommands: &[LIST, REBUILD, OPEN],
    default: Some("list"),
    methods: &[
        Method { name: "devcontainers.list", handler: devcontainers },
        Method { name: "devcontainers.names", handler: dev_names },
        Method { name: "devcontainers.find", handler: find },
        Method { name: "devcontainers.rebuild", handler: rebuild_one },
        Method { name: "devcontainers.open", handler: open_one },
    ],
    examples: &[
        ("quayside devcontainers", "Each dev container with its state and folder"),
        ("quayside devcontainers rebuild api --no-cache", "Rebuild api's dev container without the cache"),
    ],
    ..Command::EMPTY
};

fn list(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("devcontainers.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let devs = answer.as_array().cloned().unwrap_or_default();
    if devs.is_empty() {
        if ctx.out.tty {
            ctx.out.say("There are no dev containers. quayside devcontainers open starts the one for the folder you're in.");
        }
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = devs
        .iter()
        .map(|d| {
            let (tone, word) = super::apps::lamp(d);
            let info = &d["devcontainer"];
            vec![
                Cell::from(d["name"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(info["folder"].as_str().unwrap_or_default()),
                Cell::from(info["variant"].as_str().unwrap_or_default()),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "STATE", "FOLDER", "CONFIGURATION"], &rows, Some(2));
    Ok(exit::OK)
}

/// What the app needs to find the dev container someone means: a folder's full path, or a name.
fn target(parsed: &Parsed) -> Result<Value, Failure> {
    let typed = parsed.positional("devcontainer").unwrap_or(".");
    let path = std::path::absolute(typed).map_err(|e| Failure::usage(format!("{typed} isn't a path: {e}")))?;
    let pathlike = typed == "." || typed.contains(['/', '\\']);
    Ok(match (path.exists(), pathlike) {
        (true, _) => json!({ "folder": path, "name": null }),
        (false, true) => return Err(Failure::not_found(format!("There's no folder at {}.", path.display()))),
        (false, false) => json!({ "folder": null, "name": typed }),
    })
}

fn rebuild(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let found = ctx.call("devcontainers.find", target(parsed)?)?;
    let name = found["dev"]["name"].as_str().unwrap_or_default().to_string();
    if !ctx.json {
        ctx.out.tell(format!(
            "Rebuilding {name}: Quayside runs the Dev Container CLI, the tool VS Code uses, to build a new container from {} and start it in place of the old one.",
            found["dev"]["devcontainer"]["configFile"].as_str().unwrap_or_default()
        ));
        for step in found["plan"].as_array().into_iter().flatten() {
            ctx.out.tell(format!("  {}", step["title"].as_str().unwrap_or_default()));
        }
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Rebuild {name}?"), "--yes")? {
        return Err(Failure::declined("Nothing was rebuilt."));
    }
    let json = ctx.json;
    let mut timeline: Vec<Value> = Vec::new();
    let mut shown = steps::Steps::default();
    let answer =
        ctx.follow("devcontainers.rebuild", json!({ "key": found["dev"]["devcontainer"]["key"], "noCache": parsed.flag("no-cache") }), |out, note| {
            if json {
                return;
            }
            let event = &note["event"];
            match event["kind"].as_str() {
                Some("steps") => {
                    timeline =
                        event["steps"].as_array().into_iter().flatten().map(|s| json!({ "id": s["id"], "title": s["title"], "status": "pending" })).collect();
                }
                Some("step") => {
                    if let Some(step) = timeline.iter_mut().find(|s| s["id"] == event["id"]) {
                        step["status"] = event["status"].clone();
                        step["summary"] = event["summary"].clone();
                        step["elapsedMs"] = event["elapsedMs"].clone();
                    }
                    shown.show(out, &Value::Array(timeline.clone()));
                }
                Some("log") => {
                    for line in event["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        out.tell(format!("  {line}"));
                    }
                }
                _ => {}
            }
        })?;
    if json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!("Rebuilt {name}."));
    }
    Ok(exit::OK)
}

fn open(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let found = ctx.call("devcontainers.find", target(parsed)?)?;
    let answer = ctx.call("devcontainers.open", json!({ "key": found["dev"]["devcontainer"]["key"] }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    ctx.out.say(format!("Opened {} in VS Code.", found["dev"]["name"].as_str().unwrap_or_default()));
    if let Some(command) = answer["command"].as_str() {
        ctx.out.tell(format!("From a terminal, that's: {command}"));
    }
    Ok(exit::OK)
}

fn devcontainers(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (engine, _) = req.engine().await?;
        let list = dev_commands::devcontainers_list(req.state(), engine, Caller::current()).await?;
        Ok(serde_json::to_value(list).unwrap_or_default())
    })
}

/// Dev containers for Tab completion. It never picks an engine: with none in use, there's nothing
/// to offer.
fn dev_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let list = dev_commands::devcontainers_list(req.state(), active.kind, Caller::current()).await?;
        Ok(list.iter().map(|d| json!([d.app.name, d.devcontainer.folder])).collect())
    })
}

/// The dev container a name or folder means. A folder Quayside hasn't seen is opened first, as
/// the Dev Containers page's Open Folder does.
pub fn pick<'a>(list: &'a [DevContainerApp], name: Option<&str>, keys: &[String]) -> Result<&'a DevContainerApp, Failure> {
    let found: Vec<&DevContainerApp> = match name {
        Some(name) => list.iter().filter(|d| d.app.name.eq_ignore_ascii_case(name) || d.devcontainer.key == name).collect(),
        None => keys.iter().filter_map(|k| list.iter().find(|d| &d.devcontainer.key == k)).collect(),
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => {
            let shown: String = name.unwrap_or("that folder").chars().filter(|c| !c.is_control()).take(80).collect();
            Err(Failure::not_found(format!("There's no dev container named {shown}."))
                .with_hint("Run quayside devcontainers to see them, or give a folder with a devcontainer.json."))
        }
        many => {
            let names: Vec<&str> = many.iter().map(|d| d.app.name.as_str()).collect();
            Err(Failure::usage(format!("That folder has {} dev containers: {}. Name one.", many.len(), crate::cli::args::list_and(&names))))
        }
    }
}

fn find(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            folder: Option<String>,
            name: Option<String>,
        }
        let params: Params = req.params()?;
        let keys = match &params.folder {
            Some(folder) => dev_commands::devcontainer_open_folder(req.state(), folder.clone(), Caller::current())?,
            None => Vec::new(),
        };
        let (engine, _) = req.engine().await?;
        let list = dev_commands::devcontainers_list(req.state(), engine, Caller::current()).await?;
        let dev = pick(&list, params.name.as_deref(), &keys)?;
        let plan = tool::plan(dev.devcontainer.config.as_ref(), dev.has_container());
        Ok(json!({ "dev": dev, "plan": plan }))
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Keyed {
    key: String,
    #[serde(default)]
    no_cache: bool,
}

fn rebuild_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Keyed { key, no_cache } = req.params()?;
        let (engine, _) = req.engine().await?;
        let op = Op { action: crate::devcontainers::actions::Action::Rebuild, key: key.clone(), no_cache };
        let job = req.job("devcontainer");
        dev_commands::devcontainer_job(req.app.clone(), req.state(), engine, op, job.id.clone(), req.channel("event"), Caller::current()).await?;
        Ok(json!({ "key": key, "rebuilt": true }))
    })
}

fn open_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Keyed { key, .. } = req.params()?;
        let (engine, _) = req.engine().await?;
        let list = dev_commands::devcontainers_list(req.state(), engine, Caller::current()).await?;
        let dev = pick(&list, Some(&key), &[])?;
        let info = &dev.devcontainer;
        let plan = dev_commands::devcontainer_open_vscode(info.folder.clone(), info.config_file.clone(), info.workspace_folder.clone(), Caller::current())?;
        Ok(serde_json::to_value(plan).unwrap_or_default())
    })
}
