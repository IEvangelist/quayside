//! `quayside tests`: the test sessions Testcontainers ran through Quayside's Docker API, newest
//! first, as the Tests page lists them, and `release` to let a kept session's held removals go.
//! Keep Containers is a Labs feature: while it's off, `release` says how to turn it on and exits
//! with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    features::FeatureId,
    testsessions::{self, Lookup, RECORDER, SessionView, model::Outcome, now_ms},
};

pub const COMMAND: Command = Command {
    name: "tests",
    summary: "List the test runs Testcontainers made through Quayside",
    order: 43,
    default: Some("list"),
    subcommands: &[LIST, RELEASE],
    ..Command::EMPTY
};

const LIST: Command = Command {
    name: "list",
    summary: "List test sessions, newest first, with how each ended",
    run: Some(list_run),
    methods: &[Method { name: "tests.list", handler: list }, Method { name: "tests.names", handler: names }],
    examples: &[("quayside tests", "Each test session with its outcome"), ("quayside tests --json", "Every session as JSON, with what Keep Containers holds")],
    ..Command::EMPTY
};

const RELEASE: Command = Command {
    name: "release",
    summary: "Let a kept test session's held removals go",
    args: &[
        Arg::optional("session", "A session's folder name, its ID or the start of its ID").complete(Complete::App("tests.names")),
        Arg::flag("all", None, "Release every kept session"),
    ],
    run: Some(release_run),
    methods: &[Method { name: "tests.release", handler: release }],
    examples: &[
        ("quayside tests release orders", "Let the orders run's held removals go, so its tests finish"),
        ("quayside tests release --all", "Release every kept session"),
    ],
    ..Command::EMPTY
};

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let view = ctx.call("tests.list", json!({}))?;
    let sessions: Vec<SessionView> = serde_json::from_value(view["sessions"].clone()).unwrap_or_default();
    if ctx.json {
        ctx.out.json(&view["sessions"]);
        return Ok(exit::OK);
    }
    if view["record"] == false && ctx.out.tty {
        ctx.out.say("Quayside isn't recording test sessions. Settings > Test sessions turns recording on.");
    }
    if sessions.is_empty() {
        if ctx.out.tty && view["record"] != false {
            ctx.out.say("No test session is recorded yet. Run tests that use Testcontainers with DOCKER_HOST set to Quayside's Docker API.");
        }
        return Ok(exit::OK);
    }
    let now = view["now"].as_i64().unwrap_or_else(now_ms);
    let rows: Vec<Vec<Cell>> = sessions
        .iter()
        .map(|s| {
            let containers = if s.ended.is_some() && s.left > 0 { format!("{} of {} left", s.left, s.containers) } else { s.containers.to_string() };
            vec![
                Cell::from(testsessions::title(s)),
                Cell::from(library(s)),
                outcome(s),
                Cell::from(containers),
                Cell::from(span(s.ended.unwrap_or(now.max(s.last_seen)) - s.started)),
                Cell::from(super::timeline::ago(s.started, now)),
            ]
        })
        .collect();
    ctx.out.table(&["SESSION", "LIBRARY", "OUTCOME", "CONTAINERS", "DURATION", "STARTED"], &rows, Some(1));
    let kept = sessions.iter().find(|s| s.held > 0 || s.ryuk_held);
    if let Some(s) = kept.filter(|_| ctx.out.tty) {
        ctx.out.say(format!("Keep Containers holds {}. quayside tests release {} lets it go.", testsessions::title(s), testsessions::title(s)));
    }
    Ok(exit::OK)
}

fn release_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let session = parsed.positional("session");
    if session.is_none() && !parsed.flag("all") {
        return Err(Failure::usage("Name a test session to release, or add --all to release every one.").with_hint("Run quayside tests to see them."));
    }
    let answer = ctx.call("tests.release", json!({ "session": session }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let released = answer["released"].as_u64().unwrap_or_default();
    let name = answer["session"]["title"].as_str();
    let line = match (name, released) {
        (Some(name), 0) => ctx.out.lamp(Tone::Off, &format!("Keep Containers holds nothing for {name}.")),
        (None, 0) => ctx.out.lamp(Tone::Off, "Keep Containers holds nothing."),
        (Some(name), n) => ctx.out.lamp(Tone::Ok, &format!("Released {name}: {} went on to the engine, and Ryuk cleans up the rest.", removals(n))),
        (None, n) => ctx.out.lamp(Tone::Ok, &format!("Released every session: {} went on to the engine, and Ryuk cleans up the rest.", removals(n))),
    };
    ctx.out.say(line);
    Ok(exit::OK)
}

fn removals(n: u64) -> String {
    if n == 1 { "1 held removal".into() } else { format!("{n} held removals") }
}

/// "Java 1.21.3".
fn library(s: &SessionView) -> String {
    let lang = if s.lang.is_some() { testsessions::language(s.lang.as_deref()) } else { "Unknown".into() };
    match &s.version {
        Some(version) => format!("{lang} {version}"),
        None => lang,
    }
}

/// The OUTCOME column: kept first, since it says why a run doesn't end.
fn outcome(s: &SessionView) -> Cell {
    if s.held > 0 || s.ryuk_held {
        return Cell::lamp(Tone::Info, "kept");
    }
    match s.outcome {
        Outcome::Running => Cell::lamp(Tone::Run, "running"),
        Outcome::Finished => Cell::lamp(Tone::Ok, "finished"),
        Outcome::CleanedUp => Cell::lamp(Tone::Off, "cleaned up"),
        Outcome::LeftBehind => Cell::lamp(Tone::Warn, "left behind"),
        Outcome::Unknown => Cell::lamp(Tone::Off, "unknown"),
    }
}

/// A length of time as the Tests page says it: "0.4 s", "41 s", "2 min 5 s", "1 h 3 min".
fn span(ms: i64) -> String {
    let ms = ms.max(0);
    if ms < 10_000 {
        return format!("{:.1} s", ms as f64 / 1000.0).replace(".0 s", " s");
    }
    let secs = (ms + 500) / 1000;
    match secs {
        0..60 => format!("{secs} s"),
        60..3_600 => match secs % 60 {
            0 => format!("{} min", secs / 60),
            rest => format!("{} min {rest} s", secs / 60),
        },
        _ => match (secs / 60) % 60 {
            0 => format!("{} h", secs / 3_600),
            rest => format!("{} h {rest} min", secs / 3_600),
        },
    }
}

fn feature_off() -> Failure {
    Failure::new("featureOff", crate::features::refusal(FeatureId::TestcontainersControl))
        .with_hint("Run quayside features on testcontainers-control to turn it on.")
}

/// The session `name` means, or why there's none.
fn find<'a>(sessions: &'a [SessionView], name: &str) -> Result<&'a SessionView, Failure> {
    let shown: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    testsessions::find(sessions, name).map_err(|lookup| match lookup {
        Lookup::Ambiguous(n) => Failure::usage(format!("{n} test sessions have IDs starting {shown}. Give more of the ID.")),
        Lookup::Missing => {
            Failure::not_found(format!("There's no test session named {shown}.")).with_hint("Run quayside tests to see them, named by their folders.")
        }
    })
}

fn list(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(serde_json::to_value(RECORDER.view(now_ms())).unwrap_or_default()) })
}

/// Sessions for Tab completion, by folder name, each once.
fn names(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let mut seen = std::collections::HashSet::new();
        let view = RECORDER.view(now_ms());
        Ok(view
            .sessions
            .iter()
            .map(|s| (testsessions::title(s), library(s)))
            .filter(|(title, _)| seen.insert(title.clone()))
            .map(|(t, l)| json!([t, l]))
            .collect())
    })
}

fn release(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            session: Option<String>,
        }
        let params: Params = req.params()?;
        if !RECORDER.labs() {
            return Err(feature_off());
        }
        let view = RECORDER.view(now_ms());
        let session = params.session.as_deref().map(|name| find(&view.sessions, name)).transpose()?;
        let released = testsessions::release(session.map(|s| s.id.as_str()));
        Ok(json!({
            "released": released,
            "session": session.map(|s| json!({ "id": s.id, "title": testsessions::title(s), "folder": s.folder })),
            "held": RECORDER.view(now_ms()).held,
        }))
    })
}

#[cfg(test)]
mod spans {
    use super::*;

    #[test]
    fn spans_read_as_the_tests_page_says_them() {
        assert_eq!(span(400), "0.4 s");
        assert_eq!(span(3_000), "3 s");
        assert_eq!(span(41_200), "41 s");
        assert_eq!(span(125_000), "2 min 5 s");
        assert_eq!(span(180_000), "3 min");
        assert_eq!(span(3_780_000), "1 h 3 min");
        assert_eq!(span(-5), "0 s", "a clock that moved back");
    }
}
