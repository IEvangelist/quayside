//! `quayside engines`: the engines on this computer, each with its state and version, and which
//! one Quayside uses, with a row of its own when that one is on another computer.

use serde_json::{Value, json};

use crate::{
    cli::{BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "engines",
    summary: "List the engines on this computer and the one Quayside uses",
    order: 20,
    run: Some(run),
    methods: &[Method { name: "engines.list", handler: list }],
    examples: &[("quayside engines", "Each engine with its state and version"), ("quayside engine use podman", "Switch Quayside to Podman")],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let engines = ctx.call("engines.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&engines);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = engines.as_array().into_iter().flatten().map(row).collect();
    ctx.out.table(&["ENGINE", "NAME", "STATE", "VERSION", "NOTES"], &rows, Some(4));
    if !engines.as_array().into_iter().flatten().any(|e| e["active"] == Value::Bool(true)) {
        ctx.out.tell("Quayside isn't using an engine. Pick one with quayside engine use <engine>.");
    }
    Ok(exit::OK)
}

/// An engine's state as a lamp, in the words the Welcome page uses.
pub fn lamp(state: &Value) -> (Tone, &'static str) {
    match state["kind"].as_str().unwrap_or_default() {
        "ready" => (Tone::Run, "ready"),
        "stopped" => (Tone::Off, "stopped"),
        "missing" => (Tone::Off, "not installed"),
        "outdated" => (Tone::Warn, "too old"),
        "setupRequired" => (Tone::Warn, "needs setup"),
        _ => (Tone::Bad, "not answering"),
    }
}

fn row(engine: &Value) -> Vec<Cell> {
    let (tone, word) = lamp(&engine["state"]);
    let state = &engine["state"];
    let note = if engine["active"] == Value::Bool(true) {
        match engine["remote"]["label"].as_str() {
            Some(label) => format!("In use, on {label}"),
            None => "In use".to_string(),
        }
    } else {
        match state["kind"].as_str() {
            Some("ready") => String::new(),
            Some("stopped") => format!("{} is stopped.", state["machine"].as_str().unwrap_or("It")),
            Some("missing") => "It isn't installed.".into(),
            Some("outdated") => format!("{} or later is needed.", state["minimum"].as_str().unwrap_or("A newer version")),
            _ => state["reason"].as_str().unwrap_or_default().to_string(),
        }
    };
    vec![
        Cell::from(engine["id"].as_str().unwrap_or_default()),
        Cell::from(engine["displayName"].as_str().unwrap_or_default()),
        Cell::lamp(tone, word),
        Cell::from(state["version"].as_str().unwrap_or_default()),
        Cell::from(note),
    ]
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        // Started from a terminal, Quayside may not have connected yet: connect to the engine chosen
        // before, as its window would, so the list says which one is in use.
        let engines = if req.state().active().is_none() && req.state().saved_engine().is_some() {
            let picked = crate::commands::engines_bootstrap(req.app.clone(), req.state(), Caller::current()).await?;
            // The engine in use answered first; the list names every engine.
            if picked.detecting { crate::commands::found().await } else { picked.engines }
        } else {
            crate::commands::engines_detect(req.state(), Caller::current()).await?
        };
        let active = req.state().active();
        // Docker Engine or Podman on another computer isn't this computer's engine of the same kind:
        // it gets a row of its own, after them.
        let here = active.as_ref().filter(|a| a.remote.is_none()).map(|a| a.kind);
        let mut list: Vec<Value> = engines
            .iter()
            .map(|e| {
                let mut value = serde_json::to_value(e).unwrap_or_default();
                value["id"] = json!(names::engine_id(e.kind));
                value["active"] = json!(here == Some(e.kind));
                value
            })
            .collect();
        if let Some(remote) = active.and_then(|a| a.remote)
            && let Some(view) = crate::engine::remote::commands::views(Some(&remote.id)).into_iter().find(|v| v.engine.id == remote.id)
        {
            let mut value = serde_json::to_value(&view.info).unwrap_or_default();
            value["id"] = json!(names::engine_id(view.info.kind));
            value["displayName"] = json!(view.engine.name);
            value["active"] = json!(true);
            value["remote"] = json!({ "name": view.engine.name, "host": view.engine.host, "label": view.label });
            list.push(value);
        }
        Ok(Value::Array(list))
    })
}
