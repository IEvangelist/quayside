//! `quayside engine use <engine>`: switch the engine Quayside uses, as Settings > Engines does.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    telemetry::Caller,
};

/// `quayside engine`, whose one command is `use`.
pub const COMMAND: Command = Command {
    name: "engine",
    summary: "Switch the engine Quayside uses",
    order: 21,
    subcommands: &[Command {
        name: "use",
        summary: "Switch Quayside to another engine",
        args: &[Arg::positional("engine", "The engine: wslc, docker, podman or apple").complete(Complete::Engines)],
        run: Some(switch),
        methods: &[Method { name: "engine.use", handler: select }],
        examples: &[("quayside engine use docker", "Use Docker Engine, as choosing it in Settings > Engines does")],
        ..Command::EMPTY
    }],
    ..Command::EMPTY
};

fn switch(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let kind = names::engine_named(parsed.required("engine"))?;
    let answer = ctx.call("engine.use", json!({ "engine": names::engine_id(kind) }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let line = ctx.out.lamp(Tone::Run, &format!("Quayside now uses {}.", kind.display_name()));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn select(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            engine: String,
        }
        let kind = names::engine_named(&req.params::<Params>()?.engine)?;
        let active = crate::commands::engine_select(req.app.clone(), req.state(), kind, Caller::current()).await?;
        Ok(json!({ "engine": names::engine_id(active.kind), "name": active.kind.display_name(), "generation": active.generation }))
    })
}
