//! `quayside volumes`: volumes with their save points, as the Volumes page and a volume's Save
//! Points tab show them (src-tauri/src/savepoints). It takes a save point, backs a volume up to a
//! folder or a registry, and restores one from a save point or a backup. A restore says first
//! what it replaces and which containers stop, and asks unless given `--yes`; without a terminal
//! to ask in, it does nothing unless given `--yes`.

use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tauri::{
    Manager,
    ipc::{Channel, InvokeResponseBody},
};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Notes, Parsed, Request, exit, names},
    engine::Backend,
    savepoints::{
        self, Hold, ImportTo, SavePoint, Target, Trigger,
        commands::{Encrypt, From as Source, To},
    },
    state::AppState,
    telemetry::Caller,
};

/// Where a backup's passphrase comes from when the credential store keeps none for the volume.
const PASSPHRASE_ENV: &str = "QUAYSIDE_BACKUP_PASSPHRASE";

pub const COMMAND: Command = Command {
    name: "volumes",
    summary: "List volumes and their save points; take a save point, back a volume up or restore it",
    order: 44,
    default: Some("list"),
    subcommands: &[LIST, SAVE_POINT, BACK_UP, RESTORE],
    ..Command::EMPTY
};

const VOLUME: Arg = Arg::positional("volume", "The volume's name").complete(Complete::App("volumes.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List volumes with their save points, or one volume's save points",
    args: &[Arg::optional("volume", "A volume: its save points, newest first").complete(Complete::App("volumes.names"))],
    run: Some(list_run),
    methods: &[Method { name: "volumes.list", handler: list }, Method { name: "volumes.names", handler: volume_names }],
    examples: &[
        ("quayside volumes", "Each volume, how many save points it has, and the newest"),
        ("quayside volumes list shop_pgdata", "shop_pgdata's save points: when, why and how big"),
    ],
    ..Command::EMPTY
};

const SAVE_POINT: Command = Command {
    name: "save-point",
    summary: "Take a save point of a volume, as Take Save Point… does",
    args: &[
        VOLUME,
        Arg::value("note", None, "<text>", "A note shown with it, such as what you're about to change"),
        Arg::flag("stop", None, "Stop the containers using it while it copies, then start them again"),
        Arg::flag("pause", None, "Pause the containers using it while it copies"),
    ],
    run: Some(save_point_run),
    methods: &[Method { name: "volumes.savePoint", handler: save_point }],
    examples: &[
        ("quayside volumes save-point shop_pgdata --stop", "Copy shop_pgdata with the database that uses it stopped for the copy"),
        ("quayside volumes save-point shop_pgdata --note migration", "A save point with a note, for picking it out later"),
    ],
    ..Command::EMPTY
};

const BACK_UP: Command = Command {
    name: "back-up",
    summary: "Back a volume up to a folder or a registry",
    args: &[
        VOLUME,
        Arg::value("to", None, "<folder>", "Write a .tar.zst archive and its manifest into this folder"),
        Arg::value("registry", None, "<repository>", "Send it to this repository as an OCI artifact, such as ghcr.io/you/backups"),
        Arg::flag("encrypt", None, "Encrypt it with QUAYSIDE_BACKUP_PASSPHRASE, or else the passphrase kept for the volume"),
        Arg::flag("stop", None, "Stop the containers using it while it's read"),
    ],
    run: Some(back_up_run),
    methods: &[Method { name: "volumes.backUp", handler: back_up }],
    examples: &[
        ("quayside volumes back-up shop_pgdata --to D:\\Backups", "shop_pgdata as a compressed archive in D:\\Backups"),
        ("quayside volumes back-up shop_pgdata --registry ghcr.io/you/backups --encrypt", "Encrypted, to a registry"),
    ],
    ..Command::EMPTY
};

const RESTORE: Command = Command {
    name: "restore",
    summary: "Restore a volume from its newest save point, another save point or a backup",
    args: &[
        VOLUME,
        Arg::value("save-point", None, "<name>", "Restore this save point, as quayside volumes list <volume> names it"),
        Arg::value("backup", None, "<file|reference>", "Restore a backup file, or a backup in a registry"),
        Arg::flag("yes", Some('y'), "Go ahead without asking"),
    ],
    run: Some(restore_run),
    methods: &[Method { name: "volumes.restorePlan", handler: restore_plan }, Method { name: "volumes.restore", handler: restore }],
    examples: &[
        ("quayside volumes restore shop_pgdata", "Say what it replaces, ask, then put back shop_pgdata's newest save point"),
        ("quayside volumes restore shop_pgdata --backup D:\\Backups\\shop_pgdata-20261228-120000.tar.zst", "Replace what's in shop_pgdata with a backup"),
    ],
    ..Command::EMPTY
};

// ───────────── In the terminal ─────────────

fn list_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let volume = parsed.positional("volume");
    let answer = ctx.call("volumes.list", json!({ "volume": volume }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let points: Vec<SavePoint> = serde_json::from_value(answer["savePoints"].clone()).unwrap_or_default();
    let now = answer["now"].as_u64().unwrap_or_else(now_ms);
    match volume {
        Some(volume) => one_volume(ctx, volume, &points, now),
        None => every_volume(ctx, &answer, &points, now),
    }
    Ok(exit::OK)
}

fn every_volume(ctx: &mut Ctx, answer: &Value, points: &[SavePoint], now: u64) {
    let on_engine: Vec<&str> = answer["volumes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    // A volume that's gone still has its save points, and restoring one makes it again.
    let mut volumes: Vec<&str> = on_engine.clone();
    volumes.extend(points.iter().map(|p| p.volume.as_str()).filter(|v| !on_engine.contains(v)));
    volumes.sort_unstable();
    volumes.dedup();
    if volumes.is_empty() {
        if ctx.out.tty {
            ctx.out.say("There are no volumes yet.");
        }
        return;
    }
    let rows: Vec<Vec<Cell>> = volumes
        .iter()
        .map(|volume| {
            let mine: Vec<&SavePoint> = points.iter().filter(|p| p.volume == *volume).collect();
            let name = if on_engine.contains(volume) { Cell::from(*volume) } else { Cell::from(format!("{volume} (gone)")) };
            match mine.first() {
                None => vec![name, Cell::from("none"), Cell::from(""), Cell::from("")],
                Some(newest) => {
                    let bytes: u64 = mine.iter().filter_map(|p| p.size_bytes).sum();
                    vec![name, Cell::from(format!("{} · {}", mine.len(), names::size(bytes))), Cell::from(age(newest.created_ms, now)), Cell::from(why(newest))]
                }
            }
        })
        .collect();
    ctx.out.table(&["VOLUME", "SAVE POINTS", "NEWEST", "WHY"], &rows, Some(3));
    if ctx.out.tty {
        let engine = answer["engineName"].as_str().unwrap_or("the engine");
        let total = names::size(answer["usedBytes"].as_u64().unwrap_or(0));
        let automatic = if answer["automatic"] == Value::Bool(false) { "off" } else { "on" };
        ctx.out.say(format!("Save points use {total} on {engine}. Automatic save points are {automatic}."));
    }
}

fn one_volume(ctx: &mut Ctx, volume: &str, points: &[SavePoint], now: u64) {
    if points.is_empty() {
        if ctx.out.tty {
            ctx.out.say(format!("{volume} has no save points yet. Take one with quayside volumes save-point {volume}"));
        }
        return;
    }
    let rows: Vec<Vec<Cell>> = points
        .iter()
        .map(|p| {
            let why = match &p.note {
                Some(note) => format!("{}: {note}", why(p)),
                None => why(p),
            };
            vec![Cell::from(p.id.as_str()), Cell::from(age(p.created_ms, now)), Cell::from(why), Cell::from(p.size_bytes.map(names::size).unwrap_or_default())]
        })
        .collect();
    ctx.out.table(&["SAVE POINT", "TAKEN", "WHY", "SIZE"], &rows, Some(2));
}

fn save_point_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let volume = parsed.required("volume");
    let hold = match (parsed.flag("stop"), parsed.flag("pause")) {
        (true, true) => return Err(Failure::usage("Choose --stop or --pause, not both.")),
        (true, false) => "stopped",
        (false, true) => "paused",
        (false, false) => "running",
    };
    let json = ctx.json;
    let point =
        ctx.follow("volumes.savePoint", json!({ "volume": volume, "hold": hold, "note": parsed.value("note") }), |out, note| progress(out, &note, json))?;
    if json {
        ctx.out.json(&point);
        return Ok(exit::OK);
    }
    let size = point["sizeBytes"].as_u64().map(names::size).unwrap_or_else(|| "size not measured".into());
    ctx.out.say(format!("Took a save point of {volume}: {} ({size}).", point["id"].as_str().unwrap_or_default()));
    let xattrs = point["xattrFiles"].as_u64().unwrap_or(0);
    if xattrs > 0 {
        ctx.out.tell(format!("{} had extended attributes the copy doesn't keep.", names::count(xattrs, "file", "files")));
    }
    Ok(exit::OK)
}

fn back_up_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let volume = parsed.required("volume");
    let to = match (parsed.value("to"), parsed.value("registry")) {
        (Some(folder), None) => json!({ "kind": "folder", "folder": absolute(folder) }),
        (None, Some(reference)) => json!({ "kind": "registry", "reference": reference.trim() }),
        (Some(_), Some(_)) => return Err(Failure::usage("Back up to a folder or a registry, not both.")),
        (None, None) => return Err(Failure::usage("Say where the backup goes: --to <folder> or --registry <repository>.")),
    };
    let encrypt = parsed.flag("encrypt");
    let passphrase = encrypt.then(env_passphrase).flatten();
    let json = ctx.json;
    let params = json!({ "volume": volume, "to": to, "encrypt": encrypt, "passphrase": passphrase, "stop": parsed.flag("stop") });
    let backup = ctx.follow("volumes.backUp", params, |out, note| progress(out, &note, json))?;
    if json {
        ctx.out.json(&backup);
        return Ok(exit::OK);
    }
    let destination = &backup["destination"];
    let place = destination["file"].as_str().or(destination["reference"].as_str()).unwrap_or_default();
    let (bytes, tar) = (backup["bytes"].as_u64().unwrap_or(0), backup["tarBytes"].as_u64().unwrap_or(0));
    let sealed = if backup["encrypted"] == Value::Bool(true) { " Encrypted." } else { "" };
    ctx.out.say(format!("Backed up {volume} to {place} ({}, {} before compression).{sealed}", names::size(bytes), names::size(tar)));
    Ok(exit::OK)
}

fn restore_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let volume = parsed.required("volume");
    let (save_point, backup) = (parsed.value("save-point"), parsed.value("backup"));
    if save_point.is_some() && backup.is_some() {
        return Err(Failure::usage("Restore a save point or a backup, not both."));
    }
    let backup = match backup.map(str::trim) {
        Some(b) if Path::new(b).exists() => Some(absolute(b)),
        Some(b) if looks_like_a_path(b) => return Err(Failure::not_found(format!("There's no backup file at {b}."))),
        other => other.map(str::to_string),
    };
    let plan = ctx.call("volumes.restorePlan", json!({ "volume": volume, "savePoint": save_point, "backup": backup }))?;
    // A backup whose passphrase this PC doesn't keep can only be read with one from the environment.
    let passphrase = if plan["encrypted"] == Value::Bool(true) && plan["keyKnown"] != Value::Bool(true) {
        Some(env_passphrase().ok_or_else(|| {
            Failure::usage("This backup is encrypted, and this PC doesn't keep its passphrase.")
                .with_hint(format!("Set {PASSPHRASE_ENV} to the passphrase it was made with, then try again."))
        })?)
    } else {
        None
    };
    if !ctx.json {
        let now = plan["now"].as_u64().unwrap_or_else(now_ms);
        for line in plan_lines(volume, &plan, now) {
            ctx.out.tell(line);
        }
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Restore {volume}?"), "--yes")? {
        return Err(Failure::declined("Nothing was restored."));
    }
    let json = ctx.json;
    let params = json!({ "volume": volume, "savePoint": plan["savePoint"]["id"], "backup": backup, "passphrase": passphrase });
    let done = ctx.follow("volumes.restore", params, |out, note| progress(out, &note, json))?;
    if json {
        ctx.out.json(&done);
        return Ok(exit::OK);
    }
    let kept: Vec<&str> = done["kept"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
    let undo = match kept.as_slice() {
        [] => String::new(),
        ids => format!(" What was there before is in the save point {}.", ids.join(", ")),
    };
    ctx.out.say(format!("Restored {volume}.{undo}"));
    Ok(exit::OK)
}

/// What a restore replaces, who stops, and that it keeps a save point first.
fn plan_lines(volume: &str, plan: &Value, now: u64) -> Vec<String> {
    let what = if plan["kind"] == "backup" {
        let size = names::size(plan["bytes"].as_u64().unwrap_or(0));
        let taken = plan["createdMs"].as_u64().map(|at| format!(", from {}", age(at, now))).unwrap_or_default();
        let of = plan["from"].as_str().filter(|from| *from != volume).map(|from| format!(" of {from}")).unwrap_or_default();
        format!("the backup {}{of} ({size}{taken})", plan["source"].as_str().unwrap_or_default())
    } else {
        let point: SavePoint = serde_json::from_value(plan["savePoint"].clone()).unwrap_or_else(|_| placeholder(volume));
        let size = point.size_bytes.map(|b| format!(", {}", names::size(b))).unwrap_or_default();
        format!("its save point from {} ({}{size})", age(point.created_ms, now), why(&point))
    };
    let missing = plan["missing"] == Value::Bool(true);
    let mut lines = vec![if missing {
        format!("There's no volume named {volume}, so restoring makes it from {what}.")
    } else {
        format!("Restoring {volume} replaces everything in it with {what}.")
    }];
    let stops: Vec<&str> = plan["stops"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    match stops.as_slice() {
        [] => {}
        [one] => lines.push(format!("{one} stops while the data is copied, and starts again after.")),
        [rest @ .., last] => lines.push(format!("{} and {last} stop while the data is copied, and start again after.", rest.join(", "))),
    }
    if !missing {
        lines.push("Quayside keeps a save point of what's there now first, so this can be undone.".into());
    }
    lines
}

/// A save point standing in for one the plan didn't describe in full.
fn placeholder(volume: &str) -> SavePoint {
    SavePoint {
        id: String::new(),
        engine: crate::engine::model::EngineKind::Docker,
        volume: volume.into(),
        created_ms: now_ms(),
        size_bytes: None,
        trigger: Trigger::Manual,
        group: None,
        app: None,
        hold: Hold::Running,
        held: Vec::new(),
        labels: Default::default(),
        xattr_files: 0,
        took_ms: 0,
        restored_ms: None,
        note: None,
    }
}

/// A job's progress line, on standard error unless the output is JSON.
fn progress(out: &mut crate::cli::Out, note: &Value, json: bool) {
    if let Some(line) = note["line"].as_str().filter(|_| !json) {
        out.tell(line);
    }
}

/// Why a save point exists, as its row on the Save Points tab says it.
fn why(p: &SavePoint) -> String {
    match &p.trigger {
        Trigger::Manual => "taken by you".into(),
        Trigger::ApplyChanges { app } => format!("before Apply Changes to {app}"),
        Trigger::ImageUpdate { image } => format!("before updating {image}"),
        Trigger::Agent { app, client } => format!("before {client} changed {app}"),
        Trigger::Restore { .. } => "what was there before a restore".into(),
        Trigger::Import { .. } => "what was there before an import".into(),
        Trigger::Found => "found on the engine".into(),
    }
}

/// How long ago `at` was, as a person says it.
fn age(at: u64, now: u64) -> String {
    let secs = now.saturating_sub(at) / 1000;
    match secs {
        0..45 => "just now".into(),
        45..5_400 => format!("{} min ago", (secs + 30) / 60),
        5_400..129_600 => format!("{} h ago", (secs + 1_800) / 3_600),
        _ => format!("{} days ago", (secs + 43_200) / 86_400),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A path as this terminal means it: Quayside runs elsewhere, so a relative one is made whole here.
fn absolute(path: &str) -> String {
    let path = path.trim();
    std::path::absolute(path).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| path.to_string())
}

/// Whether `text` names a file rather than a registry reference: it has a Windows folder separator,
/// starts like a path or a drive, or ends like a backup does.
fn looks_like_a_path(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let drive = matches!(text.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    text.contains('\\')
        || drive
        || ["/", "./", "../", "~"].iter().any(|start| text.starts_with(start))
        || [".tar", ".zst", ".age", ".json"].iter().any(|end| lower.ends_with(end))
}

fn env_passphrase() -> Option<String> {
    std::env::var(PASSPHRASE_ENV).ok().filter(|p| !p.is_empty())
}

// ───────────── In the app ─────────────

fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn no_volume(volume: &str) -> Failure {
    Failure::not_found(format!("There's no volume named {}.", shown(volume))).with_hint("Run quayside volumes to see them.")
}

async fn on_engine(backend: &Backend, volume: &str) -> Result<bool, Failure> {
    Ok(backend.volumes().await?.iter().any(|v| v.name == volume))
}

async fn exists(backend: &Backend, volume: &str) -> Result<(), Failure> {
    if on_engine(backend, volume).await? { Ok(()) } else { Err(no_volume(volume)) }
}

/// A job's id, unique to this request.
fn job_id(what: &str) -> String {
    format!("cli-{what}-{:016x}", crate::telemetry::random_u64())
}

/// Ctrl+C in the terminal ends the connection, which stops the job as Cancel in Activity would.
fn stop_on_hang_up(req: &Request, job: &str) -> tauri::async_runtime::JoinHandle<()> {
    let (app, cancel, job) = (req.app.clone(), req.cancel.clone(), job.to_string());
    tauri::async_runtime::spawn(async move {
        cancel.cancelled().await;
        app.state::<AppState>().cancel_job(&job);
    })
}

/// A job's lines, as notes to the terminal.
fn lines(notes: Notes) -> Channel<String> {
    Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body
            && let Ok(line) = serde_json::from_str::<String>(&text)
        {
            notes.send(json!({ "line": line }));
        }
        Ok(())
    })
}

/// A transfer's progress as notes: each new step, and how far it got at most once a second.
fn transfers<T>(notes: Notes) -> Channel<T> {
    let last: Mutex<(String, Option<Instant>)> = Mutex::new((String::new(), None));
    Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body
            && let Ok(p) = serde_json::from_str::<Value>(&text)
        {
            let step = p["step"].as_str().unwrap_or_default().to_string();
            let (done, total) = (p["doneBytes"].as_u64().unwrap_or(0), p["totalBytes"].as_u64());
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            let due = last.1.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) || total.is_some_and(|t| done >= t);
            if step != last.0 || due {
                let line = match (done, total) {
                    (0, _) => step.clone(),
                    (done, Some(total)) => format!("{step} · {} of {}", names::size(done.min(total)), names::size(total)),
                    (done, None) => format!("{step} · {}", names::size(done)),
                };
                notes.send(json!({ "line": line }));
                *last = (step, Some(Instant::now()));
            }
        }
        Ok(())
    })
}

#[derive(serde::Deserialize)]
struct ListParams {
    #[serde(default)]
    volume: Option<String>,
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: ListParams = req.params()?;
        let (engine, backend) = req.engine().await?;
        let volume = params.volume.as_deref().map(str::trim).filter(|v| !v.is_empty());
        let mut on_engine: Vec<String> = backend.volumes().await?.into_iter().map(|v| v.name).collect();
        let view = savepoints::list(&backend, &req.state().data_dir(), volume).await?;
        if let Some(volume) = volume {
            on_engine.retain(|v| v == volume);
            if on_engine.is_empty() && view.save_points.is_empty() {
                return Err(no_volume(volume));
            }
        }
        Ok(json!({
            "engine": names::engine_id(engine),
            // Docker Engine or Podman on another computer goes by the name it was given, as in status.
            "engineName": backend.remote().map(|r| r.name).unwrap_or_else(|| engine.display_name().to_string()),
            "volumes": on_engine,
            "savePoints": view.save_points,
            "usedBytes": view.used_bytes,
            "automatic": view.settings.automatic,
            "now": now_ms(),
        }))
    })
}

/// Volumes for Tab completion. It never picks an engine: with none in use, there's nothing to
/// complete.
fn volume_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let volumes = req.state().backend_for(active.kind)?.volumes().await?;
        Ok(volumes.into_iter().map(|v| json!(v.name)).collect())
    })
}

fn save_point(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            volume: String,
            hold: Hold,
            #[serde(default)]
            note: Option<String>,
        }
        let params: Params = req.params()?;
        let (engine, backend) = req.engine().await?;
        exists(&backend, &params.volume).await?;
        let job = job_id("savepoint");
        let stop = stop_on_hang_up(&req, &job);
        let note = params.note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let result =
            savepoints::commands::savepoint_take(req.state(), engine, params.volume, params.hold, note, job, lines(req.notes.clone()), Caller::current()).await;
        stop.abort();
        Ok(serde_json::to_value(result?).unwrap_or_default())
    })
}

fn back_up(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            volume: String,
            to: To,
            #[serde(default)]
            encrypt: bool,
            #[serde(default)]
            passphrase: Option<String>,
            #[serde(default)]
            stop: bool,
        }
        let params: Params = req.params()?;
        let (engine, backend) = req.engine().await?;
        exists(&backend, &params.volume).await?;
        let encrypt = match (params.encrypt, params.passphrase) {
            (false, _) => None,
            (true, Some(passphrase)) => Some(Encrypt { key: None, passphrase: Some(passphrase), remember: false }),
            (true, None) if savepoints::kept_passphrase(&req.state().data_dir(), &params.volume) => {
                Some(Encrypt { key: None, passphrase: None, remember: false })
            }
            (true, None) => {
                return Err(Failure::usage(format!("No backup passphrase is kept for {} on this PC.", shown(&params.volume)))
                    .with_hint(format!("Set {PASSPHRASE_ENV} to one, or make an encrypted backup of it in Quayside's window and keep its passphrase there.")));
            }
        };
        let job = job_id("backup");
        let stop = stop_on_hang_up(&req, &job);
        let result = savepoints::commands::backup_run(
            req.state(),
            engine,
            params.volume,
            params.to,
            encrypt,
            params.stop,
            job,
            transfers(req.notes.clone()),
            Caller::current(),
        )
        .await;
        stop.abort();
        Ok(serde_json::to_value(result?).unwrap_or_default())
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreParams {
    volume: String,
    #[serde(default)]
    save_point: Option<String>,
    #[serde(default)]
    backup: Option<String>,
    #[serde(default)]
    passphrase: Option<String>,
}

/// Where a backup someone named is: a file that's there, or else a registry reference.
fn source(backup: &str) -> Source {
    if Path::new(backup).exists() { Source::File { path: backup.to_string() } } else { Source::Registry { reference: backup.to_string() } }
}

/// The save point a restore puts back: the one named, or the volume's newest.
async fn chosen(req: &Request, backend: &Backend, volume: &str, id: Option<&str>) -> Result<SavePoint, Failure> {
    let points = savepoints::list(backend, &req.state().data_dir(), Some(volume)).await?.save_points;
    match id.map(str::trim) {
        Some(id) => points.into_iter().find(|p| p.id == id).ok_or_else(|| {
            Failure::not_found(format!("{} has no save point {}.", shown(volume), shown(id)))
                .with_hint(format!("Run quayside volumes list {} to see its save points.", shown(volume)))
        }),
        None => points.into_iter().next().ok_or_else(|| {
            Failure::not_found(format!("{} has no save points.", shown(volume)))
                .with_hint(format!("Take one with quayside volumes save-point {}", shown(volume)))
        }),
    }
}

fn restore_plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: RestoreParams = req.params()?;
        let (_, backend) = req.engine().await?;
        let volume = params.volume.trim().to_string();
        if let Some(backup) = params.backup.as_deref() {
            let missing = !on_engine(&backend, &volume).await?;
            let found = savepoints::commands::backup_inspect(source(backup), Caller::current()).await?;
            let found = serde_json::to_value(found).unwrap_or_default();
            let using = if missing { Vec::new() } else { backend.containers_using(std::slice::from_ref(&volume)).await? };
            let stops: Vec<String> = using.into_iter().filter(|c| c.state == crate::engine::model::ContainerState::Running).map(|c| c.name).collect();
            let created = found["manifest"]["createdMs"].as_u64().or_else(|| found["created"].as_str().and_then(rfc3339_ms));
            return Ok(json!({
                "kind": "backup",
                "source": backup,
                "bytes": found["bytes"],
                "createdMs": created,
                "encrypted": found["encrypted"],
                "keyKnown": found["keyKnown"],
                "from": found["volume"],
                "stops": stops,
                "missing": missing,
                "now": now_ms(),
            }));
        }
        let point = chosen(&req, &backend, &volume, params.save_point.as_deref()).await?;
        let plan = savepoints::plan(&backend, &req.state().data_dir(), &Target::One { id: point.id.clone() }).await?;
        Ok(json!({
            "kind": "savePoint",
            "savePoint": point,
            "missing": plan.missing.contains(&volume),
            "stops": plan.stops,
            "now": now_ms(),
        }))
    })
}

/// Milliseconds since 1970 for an RFC 3339 time, as a registry backup's annotation has it.
fn rfc3339_ms(text: &str) -> Option<u64> {
    let parsed = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    u64::try_from(parsed.unix_timestamp_nanos() / 1_000_000).ok()
}

fn restore(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: RestoreParams = req.params()?;
        let (engine, backend) = req.engine().await?;
        let volume = params.volume.trim().to_string();
        if let Some(backup) = params.backup.as_deref() {
            // A volume that isn't there, as on a new PC, is made from the backup.
            let into = if on_engine(&backend, &volume).await? {
                ImportTo::Replace { volume: volume.clone(), keep: true }
            } else {
                ImportTo::New { name: volume.clone() }
            };
            let job = job_id("import");
            let stop = stop_on_hang_up(&req, &job);
            let passphrase = params.passphrase.filter(|p| !p.is_empty());
            let result = savepoints::commands::backup_import(
                req.state(),
                engine,
                source(backup),
                into,
                passphrase,
                job,
                transfers(req.notes.clone()),
                Caller::current(),
            )
            .await;
            stop.abort();
            let imported = serde_json::to_value(result?).unwrap_or_default();
            let kept = imported["kept"].clone();
            return Ok(json!({ "volume": volume, "imported": imported, "kept": if kept.is_null() { json!([]) } else { json!([kept]) } }));
        }
        let point = chosen(&req, &backend, &volume, params.save_point.as_deref()).await?;
        let job = job_id("restore");
        let stop = stop_on_hang_up(&req, &job);
        let result =
            savepoints::commands::savepoint_restore(req.state(), engine, Target::One { id: point.id }, true, job, lines(req.notes.clone()), Caller::current())
                .await;
        stop.abort();
        Ok(serde_json::to_value(result?).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(trigger: Trigger, created_ms: u64) -> SavePoint {
        SavePoint { trigger, created_ms, size_bytes: Some(61_300_000), ..placeholder("shop_pgdata") }
    }

    #[test]
    fn a_restore_says_what_it_replaces_who_stops_and_that_it_keeps_a_copy() {
        let now = 1_800_000_000_000;
        let plan = json!({
            "kind": "savePoint",
            "savePoint": point(Trigger::ApplyChanges { app: "shop".into() }, now - 26 * 60_000),
            "missing": false,
            "stops": ["shop-db-1", "shop-worker-1"],
        });
        assert_eq!(
            plan_lines("shop_pgdata", &plan, now),
            [
                "Restoring shop_pgdata replaces everything in it with its save point from 26 min ago (before Apply Changes to shop, 58 MB).",
                "shop-db-1 and shop-worker-1 stop while the data is copied, and start again after.",
                "Quayside keeps a save point of what's there now first, so this can be undone.",
            ]
        );
        let backup = json!({
            "kind": "backup", "source": "D:\\Backups\\shop_cache-20261228-120000.tar.zst", "from": "shop_cache",
            "bytes": 14_200_000, "createdMs": now - 3 * 3_600_000, "stops": [], "missing": true,
        });
        assert_eq!(
            plan_lines("shop_pgdata", &backup, now),
            [
                "There's no volume named shop_pgdata, so restoring makes it from the backup D:\\Backups\\shop_cache-20261228-120000.tar.zst of shop_cache (14 MB, from 3 h ago)."
            ],
            "nothing is there to keep"
        );
    }

    #[test]
    fn a_backup_named_like_a_file_is_a_file_and_anything_else_a_reference() {
        for path in ["D:\\Backups\\gone.tar.zst", "C:/Backups/gone", "./gone", "../gone", "/srv/backups/gone", "~/gone", "gone.tar.zst", "gone.tar.zst.age"] {
            assert!(looks_like_a_path(path), "{path}");
        }
        for reference in ["ghcr.io/you/backups:shop_pgdata-20261228-120000", "localhost:5000/backups@sha256:0123abcd", "backups:latest"] {
            assert!(!looks_like_a_path(reference), "{reference}");
        }
    }

    #[test]
    fn a_row_says_why_its_save_point_exists() {
        assert_eq!(why(&point(Trigger::Manual, 0)), "taken by you");
        assert_eq!(why(&point(Trigger::Agent { app: "shop".into(), client: "Claude Code".into() }, 0)), "before Claude Code changed shop");
        assert_eq!(why(&point(Trigger::Restore { from: "quayside-sp-x".into() }, 0)), "what was there before a restore");
        assert_eq!(age(1_000_000, 1_000_000 + 2 * 86_400_000), "2 days ago");
    }
}
