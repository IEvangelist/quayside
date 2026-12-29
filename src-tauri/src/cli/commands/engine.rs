//! `quayside engine use <engine>`: switch the engine Quayside uses, as Settings > Engines does: one
//! of this computer's, or a remote engine by the name it was saved under (Settings > Engines >
//! Remote engines). `quayside engine rest` and `quayside engine wake` rest the engine in use now and
//! wake it, as Resource saver does (Settings > Labs).

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, args, exit, names},
    engine::{error::EngineError, remote::RemoteEngine},
    saver::{self, Waker},
    telemetry::Caller,
};

/// `quayside engine`: `use`, `rest` and `wake`.
pub const COMMAND: Command = Command {
    name: "engine",
    summary: "Switch the engine Quayside uses, or rest and wake it",
    order: 21,
    subcommands: &[
        Command {
            name: "use",
            summary: "Switch Quayside to another engine",
            args: &[Arg::positional("engine", "The engine: wslc, docker, podman or apple, or a remote engine's name").complete(Complete::Engines)],
            run: Some(switch),
            methods: &[Method { name: "engine.use", handler: select }],
            examples: &[
                ("quayside engine use docker", "Use Docker Engine, as choosing it in Settings > Engines does"),
                ("quayside engine use build-box", "Use the remote engine saved as build-box"),
            ],
            ..Command::EMPTY
        },
        Command {
            name: "rest",
            summary: "Stop the engine in use now to free its memory, as Resource saver does when it's idle",
            run: Some(rest_run),
            methods: &[Method { name: "engine.rest", handler: rest }],
            examples: &[("quayside engine rest", "Rest the idle engine; anything that needs it wakes it")],
            ..Command::EMPTY
        },
        Command {
            name: "wake",
            summary: "Start the engine in use again if Resource saver rested it",
            run: Some(wake_run),
            methods: &[Method { name: "engine.wake", handler: wake }],
            examples: &[("quayside engine wake", "Wake the resting engine and wait until it answers")],
            ..Command::EMPTY
        },
    ],
    ..Command::EMPTY
};

fn switch(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let word = parsed.required("engine");
    // Checked here first, so a mistyped engine gets its answer without starting Quayside.
    let engine = match names::engine_named(word) {
        Ok(kind) => names::engine_id(kind).to_string(),
        Err(local) => {
            let remotes = crate::home::dir().map(|dir| crate::engine::remote::load_from(&dir)).unwrap_or_default();
            match remote_named(&remotes, word) {
                Some(remote) => remote.id.clone(),
                None => return Err(not_an_engine(word, local, &remotes)),
            }
        }
    };
    let answer = ctx.call("engine.use", json!({ "engine": engine }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let name = answer["name"].as_str().unwrap_or(word);
        let line = ctx.out.lamp(Tone::Run, &format!("Quayside now uses {name}."));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

/// A remote engine by its name, in any case, or by its id.
pub(super) fn remote_named<'a>(remotes: &'a [RemoteEngine], word: &str) -> Option<&'a RemoteEngine> {
    let word = word.trim();
    remotes.iter().find(|e| e.name.eq_ignore_ascii_case(word) || e.id == word)
}

/// What a word that's neither an engine here nor a saved remote engine gets: with remote engines
/// saved, their names join the engines it lists and the guess at what was meant.
fn not_an_engine(word: &str, local: Failure, remotes: &[RemoteEngine]) -> Failure {
    if local.code != "usage" || remotes.is_empty() {
        return local;
    }
    let shown: String = word.chars().filter(|c| !c.is_control()).take(40).collect();
    let remote_names: Vec<&str> = remotes.iter().map(|e| e.name.as_str()).collect();
    let failure = Failure::usage(format!(
        "{shown} isn't an engine Quayside knows. Use {}, or a remote engine: {}.",
        args::list_or(names::HERE),
        args::list_or(&remote_names)
    ));
    match args::closest(word, names::HERE.iter().copied().chain(remote_names.iter().copied())) {
        Some(near) => failure.with_hint(format!("Did you mean {near}?")),
        None => failure,
    }
}

fn select(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            engine: String,
        }
        let word = req.params::<Params>()?.engine;
        let active = match names::engine_named(&word) {
            Ok(kind) => crate::commands::engine_select(req.app.clone(), req.state(), kind, Caller::current()).await?,
            Err(local) => {
                let remotes = crate::engine::remote::list();
                let Some(remote) = remote_named(&remotes, &word) else { return Err(not_an_engine(&word, local, &remotes)) };
                crate::engine::remote::commands::select_recorded(&req.app, &req.state(), remote).await?
            }
        };
        let name = active.remote.as_ref().map_or_else(|| active.kind.display_name().to_string(), |r| r.name.clone());
        let mut answer = json!({ "engine": names::engine_id(active.kind), "name": name, "generation": active.generation });
        if let Some(remote) = &active.remote {
            answer["remote"] = json!({ "name": remote.name, "host": remote.host });
        }
        Ok(answer)
    })
}

fn rest_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("engine.rest", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["name"].as_str().unwrap_or("The engine");
    let freed = answer["freedBytes"].as_u64().map(|b| format!(" It was using about {}.", saver::bytes_text(b))).unwrap_or_default();
    let line = ctx.out.lamp(Tone::Off, &format!("{name} is resting.{freed} Anything that needs it wakes it."));
    ctx.out.say(line);
    Ok(exit::OK)
}

fn wake_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("engine.wake", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let name = answer["name"].as_str().unwrap_or("The engine");
    let text = match answer["tookMs"].as_u64() {
        Some(ms) if answer["woke"] == Value::Bool(true) => format!("{name} is awake. It woke in {:.1} s.", ms as f64 / 1000.0),
        _ => format!("{name} is awake."),
    };
    let line = ctx.out.lamp(Tone::Run, &text);
    ctx.out.say(line);
    Ok(exit::OK)
}

/// Remote engines never rest, so these act on the engine here that's in use.
fn engine_in_use(req: &Request) -> Result<crate::engine::model::EngineKind, Failure> {
    Ok(req.state().active().ok_or(EngineError::NoEngine)?.kind)
}

fn rest(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let engine = engine_in_use(&req)?;
        let view = saver::commands::rest(engine, Waker::CommandLine).await?;
        let freed = view.last_rest.as_ref().and_then(|r| r.freed_bytes);
        Ok(json!({ "engine": names::engine_id(engine), "name": engine.display_name(), "resting": true, "freedBytes": freed }))
    })
}

fn wake(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        if !saver::on() {
            return Err(Failure::unsupported(crate::features::refusal(crate::features::FeatureId::ResourceSaver)));
        }
        let engine = engine_in_use(&req)?;
        let was = saver::resting(engine);
        let view = saver::commands::wake(engine, Waker::CommandLine).await?;
        let took = view.last_wake.as_ref().filter(|_| was).map(|w| w.took_ms);
        Ok(json!({ "engine": names::engine_id(engine), "name": engine.display_name(), "woke": was, "tookMs": took }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(id: &str, name: &str) -> RemoteEngine {
        serde_json::from_value(json!({ "id": id, "name": name, "kind": "docker", "host": "build-box.lan", "identity": { "kind": "agent" } })).unwrap()
    }

    #[test]
    fn a_remote_engine_goes_by_its_name_in_any_case_or_its_id() {
        let saved = [remote("0a1b2c3d", "Build Box"), remote("9e8d7c6b", "nas")];
        assert_eq!(remote_named(&saved, "build box").map(|e| e.id.as_str()), Some("0a1b2c3d"));
        assert_eq!(remote_named(&saved, " NAS ").map(|e| e.id.as_str()), Some("9e8d7c6b"));
        assert_eq!(remote_named(&saved, "9e8d7c6b").map(|e| e.name.as_str()), Some("nas"));
        assert!(remote_named(&saved, "build").is_none(), "a name is matched whole");
    }

    #[test]
    fn a_word_that_isnt_an_engine_hears_about_remote_engines_too() {
        let saved = [remote("0a1b2c3d", "nas")];
        let local = names::engine_named("nsa").unwrap_err();
        let failure = not_an_engine("nsa", local, &saved);
        assert_eq!(failure.exit_code(), exit::USAGE);
        assert!(failure.message.ends_with("or a remote engine: nas."), "{}", failure.message);
        assert_eq!(failure.hint.as_deref(), Some("Did you mean nas?"));
        let unsupported = names::engine_named(if cfg!(windows) { "apple" } else { "wslc" }).unwrap_err();
        assert_eq!(not_an_engine("x", unsupported.clone(), &saved).message, unsupported.message, "an engine this OS can't run says so");
    }
}
