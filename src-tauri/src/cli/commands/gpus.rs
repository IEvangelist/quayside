//! `quayside gpus`: the GPUs on this computer and what the engine can give containers, as
//! Settings > Engines and the Run dialog read them, and `gpus check`, which proves it as Check GPU
//! does: on NVIDIA by running `nvidia-smi` in a pinned CUDA image, which it asks before pulling.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names, steps},
    engine::model::EngineKind,
    telemetry::Caller,
};

const ENGINE: Arg = Arg::value("engine", None, "<engine>", "Ask about this engine on this computer rather than the one in use").complete(Complete::Engines);

const SHOW: Command = Command {
    name: "show",
    summary: "This computer's GPUs, and what the engine can give containers",
    args: &[ENGINE],
    run: Some(show),
    examples: &[("quayside gpus", "Each GPU, then what the engine in use can do with them"), ("quayside gpus --engine podman", "What Podman can do with them")],
    ..Command::EMPTY
};

const CHECK: Command = Command {
    name: "check",
    summary: "Prove a container can use a GPU, as Check GPU does",
    args: &[ENGINE, Arg::flag("yes", Some('y'), "Pull the CUDA image without asking, when the check needs it")],
    run: Some(check),
    examples: &[("quayside gpus check", "Run nvidia-smi in a container, after asking to pull the CUDA image the first time")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "gpus",
    summary: "Show this computer's GPUs and what containers can use, and check one works",
    order: 48,
    subcommands: &[SHOW, CHECK],
    default: Some("show"),
    methods: &[Method { name: "gpus.show", handler: gpus }, Method { name: "gpus.check", handler: check_gpu }],
    examples: &[("quayside gpus", "Each GPU, then what the engine in use can do with them"), ("quayside gpus check", "Prove it with a container")],
    ..Command::EMPTY
};

fn engine_param(parsed: &Parsed) -> Result<Value, Failure> {
    Ok(match parsed.value("engine") {
        Some(word) => json!(names::engine_id(names::engine_named(word)?)),
        None => Value::Null,
    })
}

/// An engine's GPU readiness as a lamp.
fn readiness(state: &str) -> Tone {
    match state {
        "ready" => Tone::Ok,
        "setup" => Tone::Warn,
        "unknown" => Tone::Info,
        _ => Tone::Off,
    }
}

fn show(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("gpus.show", json!({ "engine": engine_param(parsed)? }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let host = &answer["host"];
    let gpus = host["gpus"].as_array().cloned().unwrap_or_default();
    if gpus.is_empty() {
        ctx.out.say("Quayside found no GPU on this computer.");
    } else {
        let rows: Vec<Vec<Cell>> = gpus
            .iter()
            .map(|g| {
                let memory = match (g["memoryBytes"].as_u64(), g["sharedBytes"].as_u64()) {
                    (Some(own), _) if own > 0 => names::size(own),
                    (_, Some(shared)) => format!("{} shared", names::size(shared)),
                    _ => String::new(),
                };
                vec![
                    Cell::from(g["name"].as_str().unwrap_or_default()),
                    Cell::from(vendor(g["vendor"].as_str().unwrap_or_default())),
                    Cell::from(memory),
                    Cell::from(g["driver"].as_str().unwrap_or_default()),
                ]
            })
            .collect();
        ctx.out.table(&["GPU", "VENDOR", "MEMORY", "DRIVER"], &rows, Some(0));
        if let Some(cuda) = host["cuda"].as_str() {
            let wsl = if host["wslCuda"] == true { ", and WSL has its CUDA libraries" } else { "" };
            ctx.out.say(format!("NVIDIA's driver supports CUDA {cuda}{wsl}."));
        }
    }
    for note in host["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ctx.out.tell(note);
    }
    let engine = &answer["engine"];
    let Some(name) = engine["name"].as_str() else {
        ctx.out.say("\nNo engine is in use, so there's nothing to say about containers. quayside gpus --engine <engine> asks about one.");
        return Ok(exit::OK);
    };
    let lamp = ctx.out.lamp(readiness(engine["state"].as_str().unwrap_or_default()), &format!("{name}: {}", engine["summary"].as_str().unwrap_or_default()));
    ctx.out.say(format!("\n{lamp}"));
    let apis: Vec<&str> = engine["apis"].as_array().into_iter().flatten().filter_map(Value::as_str).map(api).collect();
    if !apis.is_empty() {
        ctx.out.say(format!("Containers can use {}.", crate::cli::args::list_and(&apis)));
    }
    let choices: Vec<String> = engine["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| format!("{} ({})", c["id"].as_str().unwrap_or_default(), c["label"].as_str().unwrap_or_default()))
        .collect();
    match (engine["all"] == true, choices.is_empty()) {
        (true, false) => ctx.out.say(format!("The Run dialog gives a container all of them or one of {}.", choices.join(", "))),
        (true, true) => ctx.out.say("The Run dialog gives a container all of them."),
        (false, false) => ctx.out.say(format!("The Run dialog gives a container one of {}.", choices.join(", "))),
        (false, true) => {}
    }
    if let Some(why) = engine["chooseNote"].as_str() {
        ctx.out.say(why);
    }
    for item in engine["checklist"].as_array().into_iter().flatten().filter(|i| i["done"] != true) {
        let head = ctx.out.lamp(if item["done"] == false { Tone::Warn } else { Tone::Info }, item["title"].as_str().unwrap_or_default());
        ctx.out.say(head);
        if let Some(detail) = item["detail"].as_str().filter(|d| !d.is_empty()) {
            ctx.out.say(format!("  {detail}"));
        }
        if let Some(command) = item["command"].as_str() {
            ctx.out.say(format!("    {command}"));
        }
    }
    for note in engine["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ctx.out.say(note);
    }
    Ok(exit::OK)
}

fn vendor(id: &str) -> &str {
    match id {
        "nvidia" => "NVIDIA",
        "amd" => "AMD",
        "intel" => "Intel",
        "apple" => "Apple",
        "qualcomm" => "Qualcomm",
        _ => "Other",
    }
}

fn api(id: &str) -> &str {
    match id {
        "cuda" => "CUDA",
        "directx" => "DirectX 12 through WSL",
        "dri" => "/dev/dri",
        "vulkan" => "Vulkan",
        other => other,
    }
}

fn check(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let engine = engine_param(parsed)?;
    let shown = ctx.call("gpus.show", json!({ "engine": engine }))?;
    let plan = &shown["engine"]["check"];
    if let Some(reason) = plan["reason"].as_str().filter(|_| plan["kind"] == "none") {
        if shown["engine"]["state"] == "notRunning" {
            return Err(Failure::new("notReady", reason));
        }
        return Err(Failure::unsupported(format!("There's nothing to check on {}: {reason}", shown["engine"]["name"].as_str().unwrap_or("this engine"))));
    }
    let pull = plan["kind"] == "cuda" && plan["present"] != true;
    if pull && !parsed.flag("yes") {
        let image = plan["shown"].as_str().unwrap_or("the CUDA image");
        let size = plan["bytes"].as_u64().map(|b| format!(" ({} MB)", (b as f64 / 1_000_000.0).round() as u64)).unwrap_or_default();
        if !ctx.json {
            ctx.out.tell(format!("Check GPU runs nvidia-smi in {image}{size}, which the engine doesn't have yet."));
        }
        if !ctx.confirm(&format!("Pull {image} and check?"), "--yes")? {
            return Err(Failure::declined("Nothing was pulled or checked."));
        }
    }
    let json = ctx.json;
    let mut shown_steps = steps::Steps::default();
    let report = ctx.follow("gpus.check", json!({ "engine": shown["engine"]["engine"], "allowPull": pull }), |out, note| {
        if !json {
            shown_steps.show(out, &note["report"]["steps"]);
        }
    })?;
    if json {
        ctx.out.json(&report);
        return Ok(if report["verdict"]["status"] == "fail" { exit::FAILED } else { exit::OK });
    }
    shown_steps.show(&mut ctx.out, &report["steps"]);
    let failed = steps::verdict(&mut ctx.out, &report["verdict"]);
    Ok(if failed { exit::FAILED } else { exit::OK })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params {
    engine: Option<EngineKind>,
    #[serde(default)]
    allow_pull: bool,
}

/// The engine asked about, or the one in use; none when nothing is in use and nothing was named.
async fn which(req: &Request, asked: Option<EngineKind>) -> Option<EngineKind> {
    match asked {
        Some(kind) => Some(kind),
        None => req.engine().await.ok().map(|(kind, _)| kind),
    }
}

fn gpus(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let host = crate::host::gpu::gpu_host(Caller::current()).await;
        let engine = match which(&req, params.engine).await {
            Some(kind) => Some(crate::host::gpu::gpu_engine(req.state(), kind, false, Caller::current()).await?),
            None => None,
        };
        Ok(json!({ "host": host, "engine": engine }))
    })
}

fn check_gpu(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let kind = which(&req, params.engine).await.ok_or(crate::engine::error::EngineError::NoEngine)?;
        let job = req.job("gpu-check");
        let report = crate::host::gpu::gpu_check(req.state(), kind, params.allow_pull, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_reads_as_a_lamp() {
        assert_eq!(readiness("ready"), Tone::Ok);
        assert_eq!(readiness("setup"), Tone::Warn);
        assert_eq!(readiness("notRunning"), Tone::Off);
        assert_eq!((vendor("nvidia"), api("directx")), ("NVIDIA", "DirectX 12 through WSL"));
    }
}
