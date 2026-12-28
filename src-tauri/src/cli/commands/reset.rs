//! `quayside reset <engine>`: puts an engine back to a clean state, as Settings > Engines > Reset
//! does. It says first what goes, and asks unless given `--yes`; without a terminal to ask in, it
//! does nothing unless given `--yes`.

use serde_json::{Value, json};
use tauri::{Manager, ipc::InvokeResponseBody};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit, names},
    engine::reset::ResetLevel,
    state::AppState,
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "reset",
    summary: "Reset an engine: restart its system, or delete everything on it first",
    order: 51,
    args: &[
        Arg::positional("engine", "The engine: wslc, docker, podman or apple").complete(Complete::Engines),
        Arg::flag("everything", None, "Delete every container, image, volume, network and the build cache first"),
        Arg::flag("yes", Some('y'), "Go ahead without asking"),
    ],
    run: Some(run),
    methods: &[Method { name: "reset.preview", handler: preview }, Method { name: "reset.run", handler: reset }],
    examples: &[
        ("quayside reset wslc", "Restart WSL Containers' session; images, containers and volumes stay"),
        ("quayside reset docker --everything", "Say what goes, ask, then delete it all and restart Docker Engine"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let kind = names::engine_named(parsed.required("engine"))?;
    let (id, name) = (names::engine_id(kind), kind.display_name());
    let everything = parsed.flag("everything");
    let preview = ctx.call("reset.preview", json!({ "engine": id }))?;
    let restart = preview["restart"].as_str();
    if restart.is_none() && !everything {
        return Err(Failure::unsupported(format!("Quayside can't reset {name}: {}", preview["reason"].as_str().unwrap_or("it doesn't know how."))));
    }
    let gone = losses(&preview);
    let plan = match restart {
        Some(restart) if !everything => format!("Resetting {name}: {restart} Its images, containers, volumes and settings stay."),
        Some(restart) => format!("Resetting {name} deletes {gone}. Then: {restart}"),
        None => format!("Resetting {name} deletes {gone}. Quayside can't restart it: {}", preview["reason"].as_str().unwrap_or_default()),
    };
    if !ctx.json {
        ctx.out.tell(&plan);
    }
    if !parsed.flag("yes") {
        let question = if everything { format!("Delete everything on {name} and reset it?") } else { format!("Reset {name}?") };
        if !ctx.confirm(&question, "--yes")? {
            return Err(Failure::declined("Nothing was reset."));
        }
    }
    let level = if everything { "everything" } else { "system" };
    let json = ctx.json;
    ctx.follow("reset.run", json!({ "engine": id, "level": level }), |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(line);
        }
    })?;
    if json {
        ctx.out.json(&json!({ "engine": id, "level": level, "reset": true }));
    } else {
        ctx.out.say(format!("Reset {name}."));
    }
    Ok(exit::OK)
}

/// What `--everything` deletes, counted as the preview found it.
fn losses(preview: &Value) -> String {
    let mut parts = Vec::new();
    for category in preview["usage"].as_array().into_iter().flatten() {
        let count = category["count"].as_u64().unwrap_or(0);
        let bytes = category["sizeBytes"].as_u64().unwrap_or(0);
        if count == 0 && bytes == 0 {
            continue;
        }
        let size = if bytes > 0 { format!(" ({})", names::size(bytes)) } else { String::new() };
        let part = match category["kind"].as_str() {
            Some("containers") => names::count(count, "container", "containers"),
            Some("images") => names::count(count, "image", "images"),
            Some("volumes") => names::count(count, "volume", "volumes"),
            Some("buildCache") => "the build cache".to_string(),
            _ => continue,
        };
        parts.push(format!("{part}{size}"));
    }
    let networks = preview["networks"].as_u64().unwrap_or(0);
    if networks > 0 {
        parts.push(names::count(networks, "network you made", "networks you made"));
    }
    match parts.as_slice() {
        [] => "nothing but its own networks".to_string(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[derive(serde::Deserialize)]
struct Params {
    engine: String,
    #[serde(default)]
    level: Option<ResetLevel>,
}

fn preview(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let kind = names::engine_named(&req.params::<Params>()?.engine)?;
        Ok(serde_json::to_value(crate::commands::engine_reset_preview(kind, Caller::current()).await?).unwrap_or_default())
    })
}

fn reset(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let kind = names::engine_named(&params.engine)?;
        let level = params.level.ok_or_else(|| Failure::usage("Say how far to reset: system or everything."))?;
        let job = format!("cli-reset-{:016x}", crate::telemetry::random_u64());
        let notes = req.notes.clone();
        let output = tauri::ipc::Channel::<String>::new(move |body| {
            if let InvokeResponseBody::Json(text) = body
                && let Ok(line) = serde_json::from_str::<String>(&text)
            {
                notes.send(json!({ "line": line }));
            }
            Ok(())
        });
        // Ctrl+C in the terminal ends the connection, which stops the reset as Cancel in Activity would.
        let stop = {
            let (app, cancel, job) = (req.app.clone(), req.cancel.clone(), job.clone());
            tauri::async_runtime::spawn(async move {
                cancel.cancelled().await;
                app.state::<AppState>().cancel_job(&job);
            })
        };
        let result = crate::commands::engine_reset(req.state(), kind, level, job, output, Caller::current()).await;
        stop.abort();
        result?;
        Ok(json!({ "engine": names::engine_id(kind), "reset": true }))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::losses;

    #[test]
    fn everything_names_what_goes_with_its_size() {
        let preview = json!({
            "usage": [
                { "kind": "images", "count": 12, "active": 3, "sizeBytes": 3_650_722_201u64 },
                { "kind": "containers", "count": 1, "active": 1, "sizeBytes": 0 },
                { "kind": "volumes", "count": 0, "active": 0, "sizeBytes": null },
                { "kind": "buildCache", "count": 4, "active": 0, "sizeBytes": 838_860_800u64 },
            ],
            "networks": 2,
        });
        assert_eq!(losses(&preview), "12 images (3.4 GB), 1 container, the build cache (800 MB) and 2 networks you made");
        assert_eq!(losses(&json!({ "usage": [], "networks": 0 })), "nothing but its own networks");
    }
}
