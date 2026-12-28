//! `quayside status`: whether Quayside is running and whether its engine answers. It never starts
//! Quayside; when Quayside is closed it says so, with its own exit code.

use std::time::Duration;

use serde_json::{Value, json};
use tauri::Manager;

use crate::cli::{BoxFuture, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names};

pub const COMMAND: Command = Command {
    name: "status",
    summary: "Whether Quayside is running, and whether its engine answers",
    order: 10,
    run: Some(run),
    methods: &[Method { name: "status", handler: status }],
    examples: &[
        ("quayside status", "Quayside's version, its engine and how many containers run"),
        ("quayside status --json", "The same as JSON; exit code 3 means Quayside isn't running"),
    ],
    ..Command::EMPTY
};

/// How long the engine gets to list its containers.
const ENGINE_WAIT: Duration = Duration::from_secs(10);

fn run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let Some(status) = ctx.ask("status", json!({}), 2 * ENGINE_WAIT + Duration::from_secs(5))? else {
        if ctx.json {
            ctx.out.json(&json!({ "running": false }));
        } else {
            let line = ctx.out.lamp(Tone::Off, "Quayside isn't running.");
            ctx.out.say(line);
            ctx.out.tell("Start it, or run quayside open.");
        }
        return Ok(exit::NOT_RUNNING);
    };
    let engine = &status["engine"];
    let code = if engine["answering"] == Value::Bool(true) { exit::OK } else { exit::NO_ENGINE };
    if ctx.json {
        ctx.out.json(&status);
        return Ok(code);
    }
    let version = status["version"].as_str().unwrap_or("?");
    let line = ctx.out.lamp(Tone::Run, &format!("Quayside {version} is running."));
    ctx.out.say(line);
    let name = engine["name"].as_str().unwrap_or("The engine");
    let line = if engine.is_null() {
        ctx.out.lamp(Tone::Off, "No engine is selected. Run quayside engines to see them.")
    } else if engine["answering"] == Value::Bool(true) {
        let (running, total) = (engine["containers"]["running"].as_u64().unwrap_or(0), engine["containers"]["total"].as_u64().unwrap_or(0));
        let counts = if total == 0 { "no containers".to_string() } else { format!("{running} of {} running", names::count(total, "container", "containers")) };
        ctx.out.lamp(Tone::Run, &format!("{name} answers: {counts}."))
    } else {
        let reason = engine["reason"].as_str().unwrap_or("It didn't answer.");
        ctx.out.lamp(Tone::Bad, &format!("{name} isn't answering: {reason}"))
    };
    ctx.out.say(line);
    let on = |v: &Value| if v.as_bool() == Some(true) { "on" } else { "off" };
    let agents = status["mcp"]["agents"].as_u64().unwrap_or(0);
    let mcp = match (on(&status["mcp"]["enabled"]), agents) {
        ("on", n) if n > 0 => format!("on, {} connected", names::count(n, "agent", "agents")),
        (state, _) => state.to_string(),
    };
    let line = ctx.out.dim(&format!("MCP server {mcp} · Docker API {}", on(&status["dockerApi"]["enabled"])));
    ctx.out.say(line);
    Ok(code)
}

fn status(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let caller = crate::telemetry::Caller::current;
        // Started from a terminal, Quayside may not have connected to its engine yet: connect to
        // the one chosen before, as its window and every other command would.
        let mut not_ready = Value::Null;
        if req.state().active().is_none()
            && let Some(saved) = req.state().saved_engine()
            && let Ok(Ok(picked)) = tokio::time::timeout(ENGINE_WAIT, crate::commands::engines_bootstrap(req.app.clone(), req.state(), caller())).await
            && picked.active.is_none()
            && let Some(info) = picked.engines.iter().find(|e| e.kind == saved)
        {
            not_ready = json!({ "kind": names::engine_id(saved), "name": info.display_name, "answering": false, "reason": info.state.summary() });
        }
        let engine = match req.state().active() {
            None => not_ready,
            Some(active) => {
                let mut engine = json!({ "kind": names::engine_id(active.kind), "name": active.kind.display_name() });
                // Docker Engine or Podman on another computer goes by the name it was given.
                if let Some(remote) = &active.remote {
                    engine["name"] = json!(remote.name);
                    engine["remote"] = json!({ "name": remote.name, "host": remote.host });
                }
                let backend = req.state().backend_for(active.kind)?;
                match tokio::time::timeout(ENGINE_WAIT, backend.containers()).await {
                    Ok(Ok(list)) => {
                        let running = list.iter().filter(|c| c.state == crate::engine::model::ContainerState::Running).count();
                        engine["answering"] = json!(true);
                        engine["containers"] = json!({ "running": running, "total": list.len() });
                    }
                    Ok(Err(e)) => {
                        engine["answering"] = json!(false);
                        engine["reason"] = json!(e.to_string());
                    }
                    Err(_) => {
                        engine["answering"] = json!(false);
                        engine["reason"] = json!(format!("It didn't answer within {} seconds.", ENGINE_WAIT.as_secs()));
                    }
                }
                engine
            }
        };
        let mcp =
            req.app.try_state::<crate::mcp::Mcp>().map(|s| serde_json::to_value(crate::mcp::mcp_status(s, caller())).unwrap_or_default()).unwrap_or_default();
        let docker = req
            .app
            .try_state::<crate::dockerapi::DockerApi>()
            .map(|s| serde_json::to_value(crate::dockerapi::docker_api_status(s, caller())).unwrap_or_default())
            .unwrap_or_default();
        Ok(json!({
            "running": true,
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "engine": engine,
            "mcp": { "enabled": mcp["enabled"], "listening": mcp["listening"], "agents": mcp["clients"].as_array().map_or(0, Vec::len) },
            "dockerApi": { "enabled": docker["enabled"] },
        }))
    })
}
