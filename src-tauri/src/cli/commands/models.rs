//! `quayside models`: the model servers on this computer and the models each keeps, as the Models
//! page shows them, with how much memory each needs against the GPU's. Local models is a Labs
//! feature: while it's off, the command says how to turn it on and exits with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    features::FeatureId,
};

pub const COMMAND: Command = Command {
    name: "models",
    summary: "List the model servers on this computer and their models",
    order: 48,
    args: &[Arg::flag("all", Some('a'), "Also list the servers Quayside looked for and didn't find")],
    run: Some(run),
    methods: &[Method { name: "models.list", handler: list }],
    examples: &[
        ("quayside models", "Each model with its server, size, context and whether it fits the GPU"),
        ("quayside models --all", "And where Quayside looked for the servers it didn't find"),
        ("quayside models --json", "Every server and model as JSON"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let view = ctx.call("models.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&view);
        return Ok(exit::OK);
    }
    let servers: Vec<&Value> = view["servers"].as_array().into_iter().flatten().collect();
    let found: Vec<&Value> = servers.iter().copied().filter(|s| s["state"]["kind"] != "notFound").collect();
    if found.is_empty() && !parsed.flag("all") {
        let looked: Vec<String> = servers
            .iter()
            .filter(|s| s["address"].as_str().is_some_and(|a| !a.is_empty()))
            .map(|s| format!("{} at {}", text(s, "name"), shown_address(s)))
            .collect();
        ctx.out.say(format!("No model servers answer on this computer. Quayside looked for {}.", looked.join(", ")));
        return Ok(exit::OK);
    }
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for s in if parsed.flag("all") { &servers } else { &found } {
        let models: Vec<&Value> = s["models"].as_array().into_iter().flatten().collect();
        if models.is_empty() {
            rows.push(vec![Cell::from(text(s, "name")), server_lamp(s), Cell::from(""), Cell::from(""), Cell::from(""), Cell::from("")]);
        }
        for m in models {
            rows.push(vec![
                Cell::from(text(s, "name")),
                Cell::from(text(m, "id")),
                Cell::from(m["sizeBytes"].as_u64().map(names::size).unwrap_or_default()),
                Cell::from(m["contextLength"].as_u64().map(|c| c.to_string()).unwrap_or_default()),
                fit_lamp(m),
                Cell::from(if m["loaded"].is_object() { "loaded" } else { "" }),
            ]);
        }
    }
    ctx.out.table(&["SERVER", "MODEL", "SIZE", "CONTEXT", "GPU", "STATE"], &rows, Some(1));
    for s in &found {
        if let Some(listens) = s["exposure"]["listens"].as_array() {
            let at: Vec<&str> = listens.iter().filter_map(Value::as_str).collect();
            ctx.out.tell(format!("{} listens on {} and takes requests without a key. {}", text(s, "name"), at.join(" and "), text(&s["exposure"], "fix")));
        }
        if let Some(note) = s["note"].as_str() {
            ctx.out.tell(note);
        }
    }
    Ok(exit::OK)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn shown_address(s: &Value) -> String {
    text(s, "address").trim_start_matches("http://").to_string()
}

fn server_lamp(s: &Value) -> Cell {
    match s["state"]["kind"].as_str().unwrap_or_default() {
        "running" => Cell::lamp(Tone::Off, "no models"),
        "needsKey" => Cell::lamp(Tone::Warn, "asks for an API key"),
        "checking" => Cell::lamp(Tone::Busy, "checking"),
        "error" => Cell::lamp(Tone::Bad, s["state"]["message"].as_str().unwrap_or("not answering").to_string()),
        _ => Cell::lamp(Tone::Off, format!("not found at {}", shown_address(s))),
    }
}

/// Whether a model fits the GPU, in the words the Models page uses.
fn fit_lamp(m: &Value) -> Cell {
    match m["fit"]["lamp"].as_str().unwrap_or_default() {
        "fits" => Cell::lamp(Tone::Ok, "fits"),
        "partly" => Cell::lamp(
            Tone::Warn,
            match m["fit"]["onGpu"].as_f64() {
                Some(share) => format!("{:.0}% on the GPU", share * 100.0),
                None => "partly".into(),
            },
        ),
        "cpu" => Cell::lamp(Tone::Off, "CPU"),
        _ => Cell::from("unknown"),
    }
}

fn list(_req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        if !crate::features::enabled(FeatureId::LocalModels) {
            return Err(
                Failure::new("featureOff", crate::features::refusal(FeatureId::LocalModels)).with_hint("Run quayside features on local-models to turn it on.")
            );
        }
        Ok(serde_json::to_value(crate::models::scan(true).await).unwrap_or_default())
    })
}
