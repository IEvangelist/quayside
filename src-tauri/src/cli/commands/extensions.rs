//! `quayside extensions`: Quayside's own extensions from a terminal. Lists them, installs one from
//! a folder (dev mode) or an image after saying what it asks for, and turns them on or off or
//! removes them. A Labs feature: while it's off, each says how to turn it on and exits with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    extensions::quayside::{
        self as qext, install,
        manifest::{Manifest, Problem},
        registry::Installed,
    },
    features::FeatureId,
};

pub const COMMAND: Command = Command {
    name: "extensions",
    summary: "List, install and remove Quayside extensions",
    order: 52,
    default: Some("list"),
    subcommands: &[LIST, INSTALL, ENABLE, DISABLE, REMOVE],
    ..Command::EMPTY
};

const ID: Arg = Arg::positional("id", "The extension's id, as quayside extensions lists it").complete(Complete::App("extensions.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List installed Quayside extensions",
    run: Some(list_run),
    methods: &[Method { name: "extensions.list", handler: list }, Method { name: "extensions.names", handler: names }],
    examples: &[("quayside extensions", "Each extension with its version, whether it's on and where it's from")],
    ..Command::EMPTY
};

const INSTALL: Command = Command {
    name: "install",
    summary: "Install an extension from a folder or an image",
    args: &[
        Arg::positional("source", "A folder that holds quayside-extension.json, or an image labeled dev.quayside.extension").complete(Complete::Files),
        Arg::flag("yes", Some('y'), "Install it without asking first"),
    ],
    run: Some(install_run),
    methods: &[
        Method { name: "extensions.prepare", handler: prepare },
        Method { name: "extensions.install", handler: install_method },
        Method { name: "extensions.discard", handler: discard },
    ],
    examples: &[
        ("quayside extensions install ./hello", "Say what the folder's extension asks for, ask, then install it in dev mode"),
        ("quayside extensions install ghcr.io/acme/port-notes:1.2.0", "Pull it, say who signed it and what it asks for, ask, then install it"),
    ],
    ..Command::EMPTY
};

const ENABLE: Command = Command {
    name: "enable",
    summary: "Turn an installed extension on",
    args: &[ID],
    run: Some(enable_run),
    methods: &[Method { name: "extensions.set", handler: set }],
    ..Command::EMPTY
};

const DISABLE: Command = Command { name: "disable", summary: "Turn an installed extension off", args: &[ID], run: Some(disable_run), ..Command::EMPTY };

const REMOVE: Command = Command {
    name: "remove",
    summary: "Remove an installed extension",
    args: &[ID, Arg::flag("yes", Some('y'), "Remove it without asking first")],
    run: Some(remove_run),
    methods: &[Method { name: "extensions.remove", handler: remove }],
    examples: &[("quayside extensions remove hello", "Ask, then remove it. A dev folder stays where it is")],
    ..Command::EMPTY
};

// ───────────── The terminal's side ─────────────

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("extensions.list", Value::Null)?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let views = answer["extensions"].as_array().cloned().unwrap_or_default();
    if views.is_empty() {
        ctx.out.say("No Quayside extensions are installed. Install one with quayside extensions install <folder or image>.");
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = views.iter().filter_map(row).collect();
    ctx.out.table(&["ID", "NAME", "VERSION", "STATE", "FROM"], &rows, Some(4));
    Ok(exit::OK)
}

fn row(view: &Value) -> Option<Vec<Cell>> {
    let installed: Installed = serde_json::from_value(view.clone()).ok()?;
    let (tone, state) = state(view, &installed);
    Some(vec![
        Cell::from(installed.id()),
        Cell::from(installed.manifest.name.as_str()),
        Cell::from(installed.manifest.version.as_str()),
        Cell::lamp(tone, state),
        Cell::from(from(&installed)),
    ])
}

/// What the STATE column says: a manifest's problems and an update to review come before on or off.
fn state(view: &Value, installed: &Installed) -> (Tone, String) {
    let problems = view["problems"].as_array().map_or(0, Vec::len);
    match () {
        _ if problems == 1 => (Tone::Bad, "1 problem in its manifest".into()),
        _ if problems > 1 => (Tone::Bad, format!("{problems} problems in its manifest")),
        _ if installed.pending.is_some() => (Tone::Warn, "update to review in Quayside".into()),
        _ if installed.enabled => (Tone::Run, "on".into()),
        _ => (Tone::Off, "off".into()),
    }
}

fn from(installed: &Installed) -> String {
    let at = qext::location(installed);
    if installed.dev() { format!("{at} (dev mode)") } else { at }
}

fn install_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let source = parsed.required("source");
    let json = ctx.json;
    // The app runs elsewhere, so a folder is made whole here; anything that isn't one is an image.
    let params = match std::path::Path::new(source).is_dir() {
        true => {
            let folder = std::path::absolute(source).map_err(|e| Failure::usage(format!("{} isn't a path Quayside can read: {e}", qext::shown(source))))?;
            json!({ "folder": folder.to_string_lossy() })
        }
        false => json!({ "image": source }),
    };
    let prepared = ctx.follow("extensions.prepare", params, |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(format!("  {line}"));
        }
    })?;
    if prepared["dockerExtension"] == true {
        return Err(Failure::unsupported(format!("{} is a Docker Desktop extension.", qext::shown(source)))
            .with_hint("Install it from Extensions in Quayside, which runs Docker Desktop's extensions too."));
    }
    let problems: Vec<Problem> = serde_json::from_value(prepared["problems"].clone()).unwrap_or_default();
    if !problems.is_empty() {
        if json {
            ctx.out.json(&prepared);
        } else {
            for problem in &problems {
                ctx.out.tell(format!("  {problem}"));
            }
        }
        return Err(Failure::failed(qext::manifest::summary(&problems)).with_hint("Fix quayside-extension.json, then try again."));
    }
    let review = &prepared["review"];
    let manifest: Manifest =
        serde_json::from_value(review["manifest"].clone()).map_err(|e| Failure::failed(format!("Quayside sent a review it couldn't read: {e}")))?;
    if !json {
        for line in review_lines(review, &manifest) {
            ctx.out.tell(line);
        }
    }
    let what = format!("{} {}", manifest.name, manifest.version);
    if !parsed.flag("yes") && !ctx.confirm(&format!("Install {what}?"), "--yes")? {
        let _ = ctx.call("extensions.discard", json!({ "id": manifest.id }));
        return Err(Failure::declined(format!("{what} isn't installed.")));
    }
    let installed = ctx.follow("extensions.install", json!({ "id": manifest.id }), |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(format!("  {line}"));
        }
    })?;
    if json {
        ctx.out.json(&installed);
        return Ok(exit::OK);
    }
    let line = ctx.out.lamp(Tone::Run, &format!("{what} is installed. Open it from Extensions in Quayside."));
    ctx.out.say(line);
    Ok(exit::OK)
}

/// The review as the terminal shows it before asking: where it's from, who signed it, each
/// permission (new ones marked), what its backend runs and what it adds to Quayside.
fn review_lines(review: &Value, m: &Manifest) -> Vec<String> {
    let mut lines = vec![format!("{} {}, from {}", m.name, m.version, m.publisher)];
    if let Some(old) = review["replaces"].as_str() {
        lines.push(format!("  Replaces {old}"));
    }
    if let Some(summary) = review["signature"]["summary"].as_str() {
        lines.push(format!("  Signature: {summary}"));
    }
    if review["permissions"].as_array().is_some_and(Vec::is_empty) {
        lines.push("  It asks for nothing: it can show a page and nothing else.".into());
    } else {
        lines.push("  It can:".into());
    }
    for asked in review["permissions"].as_array().into_iter().flatten() {
        let new = if asked["new"] == true { " (new)" } else { "" };
        lines.push(format!("    {}{new}", asked["text"].as_str().unwrap_or_default()));
    }
    if let Some(backend) = review["backend"].as_object() {
        let images: Vec<&str> = backend.get("images").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        lines.push(format!("  Its backend runs {} on your engine.", if images.is_empty() { "containers".to_string() } else { images.join(", ") }));
    }
    let adds = adds(m);
    if !adds.is_empty() {
        lines.push(format!("  It adds {}.", adds.join(", ")));
    }
    lines
}

/// What it adds to Quayside, as the review lists it.
fn adds(m: &Manifest) -> Vec<String> {
    let c = &m.contributes;
    let mut out: Vec<String> = c.pages.iter().map(|p| format!("the page {}", p.title)).collect();
    out.extend(c.tabs.iter().map(|t| format!("a {} tab on every {}'s page", t.title, t.target.word())));
    out.extend(c.commands.iter().map(|cmd| format!("the command {}", cmd.title)));
    out.extend(c.tools.iter().map(|t| format!("the agent tool {}", t.title)));
    out
}

fn enable_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    turn(ctx, parsed.required("id"), true)
}

fn disable_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    turn(ctx, parsed.required("id"), false)
}

fn turn(ctx: &mut Ctx, id: &str, enabled: bool) -> Result<i32, Failure> {
    let answer = ctx.call("extensions.set", json!({ "id": id, "enabled": enabled }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["manifest"]["name"].as_str().unwrap_or(id);
    let line = match enabled {
        true => ctx.out.lamp(Tone::Run, &format!("{name} is on.")),
        false => ctx.out.lamp(Tone::Off, &format!("{name} is off. Its pages, tabs, commands and tools are gone until you turn it on.")),
    };
    ctx.out.say(line);
    Ok(exit::OK)
}

fn remove_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let id = parsed.required("id");
    let shown = qext::shown(id);
    if !parsed.flag("yes") && !ctx.confirm(&format!("Remove {shown}?"), "--yes")? {
        return Err(Failure::declined(format!("{shown} stays installed.")));
    }
    let json = ctx.json;
    let answer = ctx.follow("extensions.remove", json!({ "id": id }), |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(format!("  {line}"));
        }
    })?;
    if json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let line = ctx.out.lamp(Tone::Off, &format!("Removed {shown}."));
    ctx.out.say(line);
    Ok(exit::OK)
}

// ───────────── The app's side ─────────────

fn check_on() -> Result<(), Failure> {
    if qext::enabled() {
        return Ok(());
    }
    Err(Failure::new("featureOff", crate::features::refusal(FeatureId::QuaysideExtensions))
        .with_hint("Run quayside features on quayside-extensions to turn them on."))
}

fn data_dir(req: &Request) -> std::path::PathBuf {
    req.state().data_dir()
}

#[derive(serde::Deserialize)]
struct IdParams {
    id: String,
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        check_on()?;
        Ok(json!({ "extensions": qext::views(&data_dir(&req)) }))
    })
}

/// Ids for Tab completion; none while the feature is off.
fn names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(qext::views(&data_dir(&req)).iter().map(|v| json!([v.installed.id(), v.installed.manifest.name])).collect()) })
}

/// Reads a folder, or pulls an image and copies its extension out, for the review.
fn prepare(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            folder: Option<String>,
            image: Option<String>,
        }
        check_on()?;
        let params: Params = req.params()?;
        let data_dir = data_dir(&req);
        let prepared = match (params.folder, params.image) {
            (Some(folder), _) => {
                tokio::task::spawn_blocking(move || install::prepare_folder(&data_dir, &folder)).await.map_err(|e| Failure::failed(e.to_string()))??
            }
            (None, Some(image)) => {
                let (_, backend) = req.engine().await?;
                let notes = req.notes.clone();
                let mut log = move |line: String| {
                    notes.send(json!({ "line": line }));
                };
                let work = install::prepare_image(&backend, &data_dir, &image, &req.cancel, &mut log);
                tokio::time::timeout(install::INSTALL_TIMEOUT, work).await.map_err(|_| Failure::failed("Pulling the image took more than 30 minutes."))??
            }
            (None, None) => return Err(Failure::usage("Give a folder or an image.")),
        };
        Ok(serde_json::to_value(prepared).unwrap_or_default())
    })
}

fn install_method(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        check_on()?;
        let params: IdParams = req.params()?;
        let notes = req.notes.clone();
        let mut log = move |line: String| {
            notes.send(json!({ "line": line }));
        };
        let data_dir = data_dir(&req);
        let work = qext::install_reviewed(&req.app, &data_dir, &params.id, &req.cancel, &mut log);
        let view = tokio::time::timeout(install::INSTALL_TIMEOUT, work).await.map_err(|_| Failure::failed("Installing took more than 30 minutes."))??;
        Ok(serde_json::to_value(view).unwrap_or_default())
    })
}

fn discard(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: IdParams = req.params()?;
        install::discard(&data_dir(&req), &params.id)?;
        Ok(Value::Null)
    })
}

fn set(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            id: String,
            enabled: bool,
        }
        check_on()?;
        let params: Params = req.params()?;
        let data_dir = data_dir(&req);
        let missing =
            || Failure::not_found(format!("No extension named {} is installed.", qext::shown(&params.id))).with_hint("Run quayside extensions to see them.");
        if qext::registry::find(&data_dir, &params.id).is_none() {
            return Err(missing());
        }
        let view = qext::turn(&req.app, &data_dir, &params.id, params.enabled).await?;
        Ok(serde_json::to_value(view).unwrap_or_default())
    })
}

/// Removes an extension. It's allowed while the feature is off, so nothing is left behind.
fn remove(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: IdParams = req.params()?;
        let data_dir = data_dir(&req);
        if qext::registry::find(&data_dir, &params.id).is_none() {
            return Err(
                Failure::not_found(format!("No extension named {} is installed.", qext::shown(&params.id))).with_hint("Run quayside extensions to see them.")
            );
        }
        let backend = req.state().active().and_then(|a| req.state().backend_for(a.kind).ok());
        let notes = req.notes.clone();
        let mut log = move |line: String| {
            notes.send(json!({ "line": line }));
        };
        qext::remove_installed(&req.app, &data_dir, backend.as_ref(), &params.id, &mut log).await?;
        Ok(json!({ "removed": params.id }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> Installed {
        let registry: qext::registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        registry.get("hello").unwrap().clone()
    }

    #[test]
    fn the_state_column_puts_problems_and_updates_before_on_and_off() {
        let mut ext = hello();
        let view = |problems: usize| json!({ "problems": vec![json!({ "path": "id", "message": "x" }); problems] });
        assert_eq!(state(&view(2), &ext), (Tone::Bad, "2 problems in its manifest".into()));
        assert_eq!(state(&view(0), &ext), (Tone::Warn, "update to review in Quayside".into()), "the fixture's update asks for more");
        ext.pending = None;
        assert_eq!(state(&view(0), &ext), (Tone::Run, "on".into()));
        ext.enabled = false;
        assert_eq!(state(&view(0), &ext), (Tone::Off, "off".into()));
        assert!(from(&ext).ends_with("(dev mode)"), "{}", from(&ext));
    }

    #[test]
    fn the_review_says_what_it_can_do_and_what_it_adds() {
        let ext = hello();
        let review = json!({
            "replaces": "1.0.0",
            "signature": { "summary": "Signed by release@acme.dev" },
            "permissions": [
                { "text": "See your containers", "new": false },
                { "text": "Start, stop and restart your containers", "new": true },
            ],
            "backend": { "images": ["acme/notes-api:1.2.0"] },
        });
        let lines = review_lines(&review, &ext.manifest);
        assert_eq!(lines[0], format!("Hello {}, from Quayside samples", ext.manifest.version));
        assert!(lines.contains(&"  Replaces 1.0.0".to_string()) && lines.contains(&"  Signature: Signed by release@acme.dev".to_string()), "{lines:#?}");
        assert!(lines.contains(&"    Start, stop and restart your containers (new)".to_string()), "{lines:#?}");
        assert!(lines.contains(&"  Its backend runs acme/notes-api:1.2.0 on your engine.".to_string()), "{lines:#?}");
        let added = lines.last().unwrap();
        assert!(added.starts_with("  It adds ") && added.contains("the agent tool Count Containers"), "{added}");
        let nothing = review_lines(&json!({ "permissions": [] }), &ext.manifest);
        assert!(nothing.contains(&"  It asks for nothing: it can show a page and nothing else.".to_string()), "{nothing:#?}");
    }
}
