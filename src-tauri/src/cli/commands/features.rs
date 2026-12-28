//! `quayside features`: Labs from a terminal. Lists the flags and turns them on or off, under the
//! same rules as Settings > Labs: an organization's policy or `QUAYSIDE_FEATURES` can hold one,
//! and the first time one goes on, it says what turning it on changes and asks.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    features::{self, FeatureId, Lock},
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "features",
    summary: "List Labs features and turn them on or off",
    order: 80,
    default: Some("list"),
    subcommands: &[LIST, ON, OFF],
    ..Command::EMPTY
};

const FEATURE: Arg = Arg::positional("feature", "The feature's id, as quayside features lists it").complete(Complete::App("features.names"));

const LIST: Command = Command {
    name: "list",
    summary: "List Labs features and whether each is on",
    args: &[Arg::flag("all", None, "Include features that haven't shipped yet")],
    run: Some(list_run),
    methods: &[Method { name: "features.list", handler: list }, Method { name: "features.names", handler: names }],
    examples: &[("quayside features", "Each Labs feature with its state")],
    ..Command::EMPTY
};

const ON: Command = Command {
    name: "on",
    summary: "Turn a Labs feature on",
    args: &[FEATURE, Arg::flag("yes", Some('y'), "Turn it on without asking first")],
    run: Some(on_run),
    methods: &[Method { name: "features.set", handler: set }],
    examples: &[("quayside features on resource-saver", "Say what it changes, ask, then turn it on")],
    ..Command::EMPTY
};

const OFF: Command = Command { name: "off", summary: "Turn a Labs feature off", args: &[FEATURE], run: Some(off_run), ..Command::EMPTY };

fn state(f: &Value) -> (Tone, &'static str) {
    match (f["on"].as_bool(), f["active"].as_bool()) {
        (Some(true), Some(true)) => (Tone::Run, "on"),
        (Some(true), _) => (Tone::Busy, "on at restart"),
        (_, Some(true)) => (Tone::Busy, "off at restart"),
        _ => (Tone::Off, "off"),
    }
}

fn note(f: &Value) -> String {
    match f["lock"]["by"].as_str() {
        Some("policy") => return "Set by your organization".into(),
        Some("environment") => return "Set by QUAYSIDE_FEATURES".into(),
        _ => {}
    }
    if let Some(reason) = f["reason"].as_str() {
        return reason.to_string();
    }
    if f["shipped"] == Value::Bool(false) {
        return "Not in Labs yet".into();
    }
    String::new()
}

fn list_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let view = ctx.call("features.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&view);
        return Ok(exit::OK);
    }
    let shown: Vec<&Value> = view["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["hidden"] != Value::Bool(true) && (parsed.flag("all") || f["shipped"] == Value::Bool(true)))
        .collect();
    if shown.is_empty() {
        ctx.out.say("Labs has no features yet. quayside features list --all shows the ones on their way.");
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = shown
        .iter()
        .map(|f| {
            let (tone, word) = state(f);
            vec![
                Cell::from(f["id"].as_str().unwrap_or_default()),
                Cell::from(f["title"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(note(f)),
            ]
        })
        .collect();
    ctx.out.table(&["FEATURE", "NAME", "STATE", "NOTES"], &rows, Some(3));
    Ok(exit::OK)
}

fn on_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let id = parsed.required("feature");
    let view = ctx.call("features.list", json!({}))?;
    let feature = view["features"].as_array().into_iter().flatten().find(|f| f["id"] == id).cloned();
    // Only a change Labs would make is worth a question; the app says why it won't make the others.
    let askable = |f: &Value| {
        f["shipped"] == Value::Bool(true)
            && f["available"] == Value::Bool(true)
            && f["lock"].is_null()
            && f["on"] != Value::Bool(true)
            && f["confirmed"] != Value::Bool(true)
    };
    if let Some(feature) = feature.filter(askable) {
        let title = feature["title"].as_str().unwrap_or(id).to_string();
        if !ctx.json {
            ctx.out.tell(format!("Turning on {title}:"));
            for effect in feature["effects"].as_array().into_iter().flatten().filter_map(|e| e["text"].as_str()) {
                ctx.out.tell(format!("  {effect}"));
            }
            ctx.out.tell(format!("You can turn it off at any time with quayside features off {id}."));
        }
        if !parsed.flag("yes") && !ctx.confirm(&format!("Turn on {title}?"), "--yes")? {
            return Err(Failure::declined(format!("{title} stays off.")));
        }
    }
    finish(ctx, id, true)
}

fn off_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    finish(ctx, parsed.required("feature"), false)
}

fn finish(ctx: &mut Ctx, id: &str, on: bool) -> Result<i32, Failure> {
    let answer = ctx.call("features.set", json!({ "id": id, "on": on }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let title = answer["feature"]["title"].as_str().unwrap_or(id);
    let restart = answer["feature"]["restart"] == Value::Bool(true) && answer["feature"]["on"] != answer["feature"]["active"];
    let line = match (on, restart) {
        (true, false) => ctx.out.lamp(Tone::Run, &format!("{title} is on.")),
        (false, false) => ctx.out.lamp(Tone::Off, &format!("{title} is off.")),
        (true, true) => ctx.out.lamp(Tone::Busy, &format!("{title} turns on when Quayside restarts.")),
        (false, true) => ctx.out.lamp(Tone::Busy, &format!("{title} turns off when Quayside restarts.")),
    };
    ctx.out.say(line);
    Ok(exit::OK)
}

fn list(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(serde_json::to_value(features::features_list(Caller::current())).unwrap_or_default()) })
}

fn names(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(features::list().iter().filter(|f| f.shipped && !f.hidden).map(|f| json!([f.id.as_str(), f.title])).collect()) })
}

/// Turns a flag on or off, refusing first what Labs wouldn't let anyone change, with the code that says why.
fn set(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            id: String,
            on: bool,
        }
        let params: Params = req.params()?;
        let shown: String = params.id.chars().filter(|c| !c.is_control()).take(40).collect();
        let id = FeatureId::parse(&params.id).ok_or_else(|| {
            Failure::not_found(format!("Quayside has no Labs feature named {shown}.")).with_hint("Run quayside features list --all to see them.")
        })?;
        let current =
            features::list().into_iter().find(|f| f.id == id).ok_or_else(|| Failure::not_found(format!("Quayside has no Labs feature named {shown}.")))?;
        let title = current.title;
        if !current.shipped {
            return Err(Failure::unsupported(format!("{title} isn't in Labs yet.")));
        }
        match &current.lock {
            Some(Lock::Policy { .. }) => return Err(Failure::new("managed", format!("Your organization manages {title}, so it can't be changed here."))),
            Some(Lock::Environment { .. }) => {
                return Err(Failure::new("locked", format!("QUAYSIDE_FEATURES turns {title} on while Quayside runs."))
                    .with_hint("Start Quayside without it to change this."));
            }
            None => {}
        }
        if let Some(reason) = current.reason.as_deref().filter(|_| params.on) {
            return Err(Failure::unsupported(format!("{title} can't run here: {reason}.")));
        }
        let view = features::features_set(req.app.clone(), params.id, params.on, Caller::current())?;
        let feature = view.features.iter().find(|f| f.id == id).cloned();
        Ok(json!({ "feature": feature, "features": view.features }))
    })
}
