//! `quayside container`: rename, duplicate, commit and export a container, as the menus on its
//! page do. Duplicate says what the copy gets and asks first, and export asks before it replaces a
//! file. Duplicate, commit and export run as jobs, so Ctrl+C cancels them.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit, names},
    engine::{
        model::Container,
        ops::{CommitSpec, DuplicateRequest, commit_reference, container_name},
    },
    telemetry::Caller,
};

const CONTAINER: Arg = Arg::positional("container", "The container's name or ID").complete(Complete::App("containers.names"));
const YES: Arg = Arg::flag("yes", Some('y'), "Go ahead without asking");

const RENAME: Command = Command {
    name: "rename",
    summary: "Give a container a new name; it keeps its ID, settings and files",
    args: &[CONTAINER, Arg::positional("name", "Its new name")],
    run: Some(rename),
    examples: &[("quayside container rename web web-old", "Rename web to web-old")],
    ..Command::EMPTY
};

const VOLUME_MODES: &[&str] = &["share", "copy", "empty"];

const DUPLICATE: Command = Command {
    name: "duplicate",
    summary: "Make a copy of a container, with free host ports and a new name",
    args: &[
        CONTAINER,
        Arg::value("name", None, "<name>", "The copy's name (a free one like web-copy unless you say)"),
        Arg::value("volumes", None, "<mode>", "What the copy does with each named volume: share it (the default), copy it, or start empty")
            .complete(Complete::Choices(VOLUME_MODES)),
        Arg::flag("start", None, "Start the copy, even when the original is stopped"),
        Arg::flag("no-start", None, "Leave the copy stopped, even when the original runs"),
        YES,
    ],
    run: Some(duplicate),
    examples: &[
        ("quayside container duplicate web", "Say what the copy gets, ask, then make it"),
        ("quayside container duplicate db --name db-test --volumes copy --yes", "A copy with its own copy of each volume, without asking"),
    ],
    ..Command::EMPTY
};

const COMMIT: Command = Command {
    name: "commit",
    summary: "Save a container's files as a new image",
    args: &[
        CONTAINER,
        Arg::positional("image", "The new image's name, like web:debug"),
        Arg::value("message", Some('m'), "<text>", "A message saying what changed"),
        Arg::value("author", None, "<name>", "Who made the change, like \"Ada <ada@example.com>\""),
        Arg::flag("no-pause", None, "Don't pause a running container while its files are saved"),
    ],
    run: Some(commit),
    examples: &[("quayside container commit web web:debug -m \"With curl added\"", "Save web's files as the image web:debug")],
    ..Command::EMPTY
};

const EXPORT: Command = Command {
    name: "export",
    summary: "Save a container's files to a .tar file",
    args: &[CONTAINER, Arg::positional("file", "Where to save it: a file ending in .tar").complete(Complete::Files), YES],
    run: Some(export),
    examples: &[("quayside container export web web.tar", "Write web's files to web.tar in the folder you're in")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "container",
    summary: "Rename, duplicate, commit or export a container",
    order: 40,
    subcommands: &[RENAME, DUPLICATE, COMMIT, EXPORT],
    methods: &[
        Method { name: "container.rename", handler: rename_one },
        Method { name: "container.duplicatePlan", handler: duplicate_plan },
        Method { name: "container.duplicate", handler: duplicate_one },
        Method { name: "container.commit", handler: commit_one },
        Method { name: "container.export", handler: export_one },
    ],
    examples: &[
        ("quayside container rename web web-old", "Rename web to web-old"),
        ("quayside container duplicate web", "Make a copy of web on free ports, after asking"),
        ("quayside container export web web.tar", "Save web's files to web.tar"),
    ],
    ..Command::EMPTY
};

fn rename(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = container_name(parsed.required("name"))?;
    let answer = ctx.call("container.rename", json!({ "container": parsed.required("container"), "name": name }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let before = answer["was"].as_str().unwrap_or_default();
    ctx.out.say(format!("Renamed {before} to {name}."));
    if let Some(app) = answer["app"].as_str() {
        ctx.out.tell(format!("{app} finds it by name, so starting {app} again makes another {before}."));
    }
    Ok(exit::OK)
}

/// The request the Duplicate dialog starts from, as the options change it: the plan's name, its
/// free ports, each named volume shared or given a volume of its own under the plan's free name.
pub fn duplicate_request(plan: &Value, parsed: &Parsed) -> Result<Value, Failure> {
    let name = match parsed.value("name") {
        Some(name) => container_name(name)?,
        None => plan["name"].as_str().unwrap_or_default().to_string(),
    };
    let mode = parsed.value("volumes").unwrap_or("share");
    let ports: Vec<Value> = plan["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| json!({ "containerPort": p["containerPort"], "protocol": p["protocol"], "hostPort": p["suggested"] }))
        .collect();
    let volumes: Vec<Value> = plan["mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["kind"] == "volume")
        .map(|m| json!({ "target": m["target"], "mode": mode, "name": if mode == "share" { Value::Null } else { m["newName"].clone() } }))
        .collect();
    let start = match (parsed.flag("start"), parsed.flag("no-start")) {
        (true, true) => return Err(Failure::usage("Choose --start or --no-start, not both.")),
        (true, false) => true,
        (false, true) => false,
        (false, false) => plan["running"].as_bool().unwrap_or(false),
    };
    Ok(json!({ "name": name, "ports": ports, "volumes": volumes, "start": start }))
}

/// What the copy gets, in the Duplicate dialog's words.
fn describe(plan: &Value, request: &Value) -> Vec<String> {
    let source = plan["source"].as_str().unwrap_or_default();
    let name = request["name"].as_str().unwrap_or_default();
    let mut lines = vec![format!(
        "Duplicating {source} as {name}, from {}. {}",
        plan["image"].as_str().unwrap_or_default(),
        if request["start"] == true { "It starts once it's made." } else { "It stays stopped." }
    )];
    let ports: Vec<String> = plan["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let host = p["suggested"].as_u64().map_or_else(|| "a free port".to_string(), |n| n.to_string());
            format!("{host} -> {}/{}", p["containerPort"], p["protocol"].as_str().unwrap_or("tcp"))
        })
        .collect();
    if !ports.is_empty() {
        lines.push(format!("Ports: {}", ports.join(", ")));
    }
    let mode = request["volumes"].as_array().and_then(|v| v.first()).and_then(|v| v["mode"].as_str()).unwrap_or("share");
    for m in plan["mounts"].as_array().into_iter().flatten() {
        let (from, at) = (m["source"].as_str().unwrap_or_default(), m["target"].as_str().unwrap_or_default());
        let fresh = m["newName"].as_str().unwrap_or_default();
        lines.push(match (m["kind"].as_str().unwrap_or_default(), mode) {
            ("volume", "copy") => format!("Volume {fresh}, a copy of {from}, at {at}"),
            ("volume", "empty") => format!("Volume {fresh}, new and empty, at {at}"),
            ("volume", _) => format!("Volume {from} at {at}, shared with {source}"),
            ("bind", _) if m["readOnly"] == true => format!("Folder {from} at {at}, shared and read-only"),
            ("bind", _) => format!("Folder {from} at {at}, shared"),
            ("tmpfs", _) => format!("Memory at {at}, starting empty"),
            _ => format!("A new volume of its own at {at}, empty"),
        });
    }
    if let Some(networks) = plan["networks"].as_array().filter(|n| !n.is_empty()) {
        let networks: Vec<&str> = networks.iter().filter_map(Value::as_str).collect();
        lines.push(format!("Networks: {}", networks.join(", ")));
    }
    for left in plan["leftOut"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        lines.push(format!("Left out: {left}"));
    }
    lines
}

fn duplicate(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let plan = ctx.call("container.duplicatePlan", json!({ "container": parsed.required("container") }))?;
    let request = duplicate_request(&plan, parsed)?;
    let source = plan["source"].as_str().unwrap_or_default().to_string();
    if !ctx.json {
        for line in describe(&plan, &request) {
            ctx.out.tell(line);
        }
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Duplicate {source}?"), "--yes")? {
        return Err(Failure::declined("Nothing was made."));
    }
    let json = ctx.json;
    let answer = ctx.follow("container.duplicate", json!({ "container": plan["id"], "request": request }), |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(line);
        }
    })?;
    if json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!("Duplicated {source} as {}.", request["name"].as_str().unwrap_or_default()));
    }
    Ok(exit::OK)
}

fn commit(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let image = commit_reference(parsed.required("image"))?;
    let spec = json!({ "reference": image, "message": parsed.value("message"), "author": parsed.value("author"), "pause": !parsed.flag("no-pause") });
    let json = ctx.json;
    let answer = ctx.follow("container.commit", json!({ "container": parsed.required("container"), "spec": spec }), |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(line);
        }
    })?;
    if json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let id: String = answer["id"].as_str().unwrap_or_default().trim_start_matches("sha256:").chars().take(12).collect();
    let id = if id.is_empty() { String::new() } else { format!(" ({id})") };
    ctx.out.say(format!("Committed {} to {image}{id}.", answer["container"].as_str().unwrap_or_default()));
    Ok(exit::OK)
}

/// Where an export goes, made whole from the folder the command was typed in: the app may run
/// from another one.
fn export_file(given: &str) -> Result<PathBuf, Failure> {
    let path = std::path::absolute(given.trim()).map_err(|e| Failure::usage(format!("{given} isn't a path Quayside can save to: {e}")))?;
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")) {
        return Err(Failure::usage("Exports are saved as .tar files. Give a file name ending in .tar."));
    }
    if path.is_dir() {
        return Err(Failure::usage(format!("{} is a folder. Give a file name ending in .tar.", path.display())));
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(Failure::not_found(format!("There's no folder for {}.", path.display())));
    }
    Ok(path)
}

fn export(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let path = export_file(parsed.required("file"))?;
    if path.exists() && !parsed.flag("yes") {
        if !ctx.json {
            ctx.out.tell(format!("{} is there already. Exporting replaces it.", path.display()));
        }
        if !ctx.confirm(&format!("Replace {}?", path.display()), "--yes")? {
            return Err(Failure::declined("Nothing was exported."));
        }
    }
    let container = parsed.required("container").to_string();
    let answer = ctx.follow("container.export", json!({ "container": container, "path": path }), |out, note| {
        let written = note["progress"]["bytes"].as_u64().unwrap_or(0);
        let text = match note["progress"]["total"].as_u64().filter(|t| *t > 0) {
            Some(total) => format!("Exporting {container}: {} of about {}", names::size(written), names::size(total)),
            None => format!("Exporting {container}: {}", names::size(written)),
        };
        out.progress(&text);
    })?;
    ctx.out.progress_done();
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let bytes = answer["bytes"].as_u64().unwrap_or(0);
        ctx.out.say(format!("Exported {} to {} ({}).", answer["container"].as_str().unwrap_or_default(), path.display(), names::size(bytes)));
    }
    Ok(exit::OK)
}

/// The container a request names, on the engine Quayside uses.
async fn container(req: &Request) -> Result<(crate::engine::model::EngineKind, Container), Failure> {
    #[derive(serde::Deserialize)]
    struct Named {
        container: String,
    }
    let named: Named = req.params()?;
    let (engine, backend) = req.engine().await?;
    let containers = backend.containers().await?;
    Ok((engine, super::logs::find(&containers, &named.container)?.clone()))
}

fn rename_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let name = container_name(req.params.get("name").and_then(Value::as_str).unwrap_or_default())?;
        let (engine, c) = container(&req).await?;
        crate::engine::ops::commands::container_rename(req.state(), engine, c.id.clone(), name.clone(), Caller::current()).await?;
        Ok(json!({ "id": c.id, "was": c.name, "name": name, "app": c.compose_project }))
    })
}

fn duplicate_plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (engine, c) = container(&req).await?;
        let plan = crate::engine::ops::commands::container_duplicate_plan(req.state(), engine, c.id.clone(), Caller::current()).await?;
        let mut plan = serde_json::to_value(plan).unwrap_or_default();
        plan["id"] = json!(c.id);
        Ok(plan)
    })
}

fn duplicate_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let request: DuplicateRequest =
            serde_json::from_value(req.params["request"].clone()).map_err(|e| Failure::usage(format!("Quayside couldn't read the copy's settings: {e}")))?;
        let (engine, c) = container(&req).await?;
        let job = req.job("duplicate");
        let name = request.name.clone();
        let id = crate::engine::ops::commands::container_duplicate(
            req.state(),
            engine,
            c.id.clone(),
            request,
            job.id.clone(),
            req.channel("line"),
            Caller::current(),
        )
        .await?;
        Ok(json!({ "container": c.name, "copy": name, "id": id }))
    })
}

fn commit_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let spec: CommitSpec =
            serde_json::from_value(req.params["spec"].clone()).map_err(|e| Failure::usage(format!("Quayside couldn't read what to commit: {e}")))?;
        let (engine, c) = container(&req).await?;
        let job = req.job("commit");
        let image = spec.reference.clone();
        let id =
            crate::engine::ops::commands::container_commit(req.state(), engine, c.id.clone(), spec, job.id.clone(), req.channel("line"), Caller::current())
                .await?;
        Ok(json!({ "container": c.name, "image": image, "id": id }))
    })
}

fn export_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let path = req.params.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        let (engine, c) = container(&req).await?;
        let job = req.job("export");
        let bytes = crate::engine::ops::commands::container_export(
            req.state(),
            engine,
            c.id.clone(),
            path.clone(),
            job.id.clone(),
            req.channel("progress"),
            Caller::current(),
        )
        .await?;
        Ok(json!({ "container": c.name, "path": path, "bytes": bytes }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Parsed {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&DUPLICATE, "container duplicate", &words).unwrap()
    }

    fn plan(running: bool) -> Value {
        json!({
            "source": "db", "image": "postgres:17", "name": "db-2", "running": running, "app": "shop",
            "ports": [{ "containerPort": 5432, "protocol": "tcp", "hostIp": null, "hostPort": 5432, "suggested": 5433 }],
            "mounts": [
                { "kind": "volume", "source": "shop_pgdata", "target": "/var/lib/postgresql/data", "readOnly": false, "newName": "shop_pgdata-2" },
                { "kind": "bind", "source": "C:\\src\\shop\\init", "target": "/docker-entrypoint-initdb.d", "readOnly": true, "newName": null },
            ],
            "networks": ["shop_default"], "kept": [], "leftOut": ["Its place in shop: the copy belongs to no app."],
        })
    }

    #[test]
    fn a_copy_starts_from_the_dialogs_defaults() {
        let request = duplicate_request(&plan(true), &parsed("db")).unwrap();
        assert_eq!(
            request,
            json!({ "name": "db-2", "ports": [{ "containerPort": 5432, "protocol": "tcp", "hostPort": 5433 }],
                    "volumes": [{ "target": "/var/lib/postgresql/data", "mode": "share", "name": null }], "start": true })
        );
        assert!(serde_json::from_value::<DuplicateRequest>(request).is_ok(), "the app reads it as the dialog's request");
        let copied = duplicate_request(&plan(true), &parsed("db --name db-test --volumes copy --no-start")).unwrap();
        assert_eq!((copied["name"].as_str(), copied["start"].as_bool()), (Some("db-test"), Some(false)));
        assert_eq!(copied["volumes"][0], json!({ "target": "/var/lib/postgresql/data", "mode": "copy", "name": "shop_pgdata-2" }));
        assert_eq!(duplicate_request(&plan(false), &parsed("db")).unwrap()["start"], false, "a stopped original's copy stays stopped");
        assert_eq!(duplicate_request(&plan(true), &parsed("db --start --no-start")).unwrap_err().exit_code(), 2);
        assert_eq!(duplicate_request(&plan(true), &parsed("db --name -bad")).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn the_plan_says_what_the_copy_gets() {
        let request = duplicate_request(&plan(true), &parsed("db --volumes copy")).unwrap();
        let lines = describe(&plan(true), &request);
        assert_eq!(
            lines,
            [
                "Duplicating db as db-2, from postgres:17. It starts once it's made.",
                "Ports: 5433 -> 5432/tcp",
                "Volume shop_pgdata-2, a copy of shop_pgdata, at /var/lib/postgresql/data",
                "Folder C:\\src\\shop\\init at /docker-entrypoint-initdb.d, shared and read-only",
                "Networks: shop_default",
                "Left out: Its place in shop: the copy belongs to no app.",
            ]
        );
    }

    #[test]
    fn an_export_goes_to_a_tar_file_in_a_folder_that_exists() {
        let dir = std::env::temp_dir().join(format!("quayside-cli-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("web.tar");
        assert_eq!(export_file(&file.display().to_string()).unwrap(), file);
        assert!(export_file("relative.tar").unwrap().is_absolute(), "a relative path is made whole where it's typed");
        assert_eq!(export_file(&dir.join("web.zip").display().to_string()).unwrap_err().exit_code(), 2);
        assert_eq!(export_file(&dir.join("gone").join("web.tar").display().to_string()).unwrap_err().exit_code(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
