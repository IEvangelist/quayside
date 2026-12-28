//! `quayside engines`: the engines on this computer, each with its state and version, and which
//! one Quayside uses.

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
        "In use".to_string()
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
            crate::commands::engines_bootstrap(req.app.clone(), req.state(), Caller::current()).await?.engines
        } else {
            crate::commands::engines_detect(req.state(), Caller::current()).await?
        };
        let active = req.state().active().map(|a| a.kind);
        let list: Vec<Value> = engines
            .iter()
            .map(|e| {
                let mut value = serde_json::to_value(e).unwrap_or_default();
                value["id"] = json!(names::engine_id(e.kind));
                value["active"] = json!(active == Some(e.kind));
                value
            })
            .collect();
        Ok(Value::Array(list))
    })
}
