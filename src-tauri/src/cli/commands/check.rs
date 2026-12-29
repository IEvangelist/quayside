//! `quayside check [app|file] [--engine <engine>]`: whether an app runs on each engine, and what to
//! change where it won't, as its Portability tab shows (`portability`). A compose file, or the
//! folder it's in, is checked in the command line's own process: it reads the file and asks no
//! engine, so Quayside needn't be running, as in a CI job. Remote engines come from the data
//! folder, as their last connection test left them. An app's name asks Quayside where its compose
//! file is. With `--engine` (an engine's id or a remote engine's name), the exit code is 1 when
//! that engine has a blocker.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    engine::compose,
    portability::{self, Context, Counts, EngineReport, Status, facts::Verdict},
};

const ENGINES: &[&str] = &["wslc", "docker", "podman", "apple"];

pub const COMMAND: Command = Command {
    name: "check",
    summary: "Check whether an app runs on each engine, and what to change where it won't",
    order: 43,
    args: &[
        Arg::optional("app", "An app's name, or its compose file or the folder it's in; the folder you're in unless you name another")
            .complete(Complete::App("check.names")),
        Arg::value(
            "engine",
            None,
            "<engine>",
            "Only this engine: wslc, docker, podman or apple, or a remote engine's name. Exits with 1 when something stops the app there",
        )
        .complete(Complete::Choices(ENGINES)),
    ],
    run: Some(run),
    methods: &[Method { name: "check.app", handler: app_file }, Method { name: "check.names", handler: app_names }],
    examples: &[
        ("quayside check shop", "Each engine's verdict on the shop app, remote engines included"),
        ("quayside check --engine wslc", "What stops ./compose.yaml on WSL Containers and what to change; exits with 1 if anything does"),
        ("quayside check --engine build-box", "The same for the remote engine saved as build-box, from what its last connection test read"),
        ("quayside check deploy/compose.yaml --json", "The report as JSON, as the MCP tool get_portability gives it"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let target = parsed.positional("app").unwrap_or(".");
    // Remote engines as Quayside saved them, so their columns need nothing from Quayside running.
    let remotes = crate::home::dir().map(|dir| crate::engine::remote::load_from(&dir)).unwrap_or_default();
    let only = parsed.value("engine").map(|word| portability::column_named(word, &remotes).map_err(Failure::usage)).transpose()?;
    let file = match local(target)? {
        Some(file) => file,
        None => {
            let answer = ctx.call("check.app", json!({ "name": target }))?;
            PathBuf::from(answer["file"].as_str().unwrap_or_default())
        }
    };
    let report = portability::app(&file, &Context::here().with_remotes(&remotes))?;
    let one = only.as_deref().and_then(|id| report.column(id));
    let blocked = one.is_some_and(|e| e.status == Status::Blockers);
    if ctx.json {
        ctx.out.json(&portability::brief(&report, only.as_deref()));
    } else {
        if ctx.out.tty {
            ctx.out.tell(format!("{} ({})", report.name, file.display()));
        }
        match one {
            Some(one) => detail(ctx, &report.name, one),
            None => overview(ctx, parsed.positional("app"), &report.engines),
        }
    }
    Ok(if blocked { exit::FAILED } else { exit::OK })
}

/// An engine's name in a report: a remote engine goes by its own.
fn named(e: &EngineReport) -> String {
    e.remote.as_ref().map_or_else(|| e.engine.display_name().to_string(), |r| r.name.clone())
}

/// The compose file `target` names when it's a path: a file, or a folder with one. `None` when it's
/// a word that names no file here, which makes it an app's name.
pub(super) fn local(target: &str) -> Result<Option<PathBuf>, Failure> {
    let shown: String = target.chars().filter(|c| !c.is_control()).take(200).collect();
    let path = std::path::absolute(target).map_err(|e| Failure::usage(format!("{shown} isn't a path Quayside can read: {e}")))?;
    let pathlike = target.contains(['/', '\\', '.']) || target.ends_with(".yaml") || target.ends_with(".yml");
    if !path.exists() {
        return if pathlike { Err(Failure::not_found(format!("There's no file or folder at {}.", path.display()))) } else { Ok(None) };
    }
    Ok(Some(compose::find_file(&path)?))
}

/// "2 blockers · 1 issue", or "Ready · 1 note".
fn counted(c: &Counts) -> String {
    let parts: Vec<String> =
        [(c.blockers, "blocker", "blockers"), (c.issues, "issue", "issues"), (c.unchecked, "not checked", "not checked"), (c.notes, "note", "notes")]
            .into_iter()
            .filter(|(n, ..)| *n > 0)
            .map(|(n, one, many)| names::count(n as u64, one, many))
            .collect();
    let ready = c.blockers + c.issues + c.unchecked == 0;
    match (ready, parts.is_empty()) {
        (true, true) => "Ready".into(),
        (true, false) => format!("Ready · {}", parts.join(" · ")),
        _ => parts.join(" · "),
    }
}

fn tone(status: Status) -> Tone {
    match status {
        Status::Blockers => Tone::Bad,
        Status::Issues => Tone::Warn,
        Status::Unchecked => Tone::Off,
        Status::Ready => Tone::Ok,
    }
}

fn overview(ctx: &mut Ctx, typed: Option<&str>, engines: &[EngineReport]) {
    let rows: Vec<Vec<Cell>> = engines
        .iter()
        .map(|e| {
            let mut verdict = counted(&e.counts);
            if e.remote.is_some() {
                verdict.push_str(" · remote");
            } else if !e.here {
                verdict.push_str(" · not on this computer");
            }
            vec![Cell::from(named(e)), Cell::lamp(tone(e.status), verdict)]
        })
        .collect();
    ctx.out.table(&["ENGINE", "VERDICT"], &rows, Some(1));
    if ctx.out.tty && engines.iter().any(|e| !e.findings.is_empty()) {
        let again = typed.map(|t| format!("{t} ")).unwrap_or_default();
        ctx.out.tell(format!("Add --engine for what to change, like quayside check {again}--engine {}.", names::engine_id(engines[0].engine)));
    }
}

fn detail(ctx: &mut Ctx, app: &str, e: &EngineReport) {
    let line = ctx.out.lamp(tone(e.status), &format!("{app} on {}: {}", named(e), counted(&e.counts)));
    ctx.out.say(line);
    for f in &e.findings {
        let (shape, word) = match f.verdict {
            Verdict::Blocker => (Tone::Bad, "Blocker"),
            Verdict::Issue => (Tone::Warn, "Issue"),
            Verdict::Unchecked => (Tone::Off, "Not checked"),
            Verdict::Note | Verdict::Works => (Tone::Info, "Note"),
        };
        let head = ctx.out.lamp(shape, &format!("{word}: {}", f.title));
        ctx.out.say(format!("\n{head}"));
        ctx.out.say(format!("  {}", f.detail));
        ctx.out.say(format!("  {}", f.fix));
        if let Some(snippet) = &f.snippet {
            for line in snippet.lines() {
                ctx.out.say(format!("    {line}"));
            }
        }
    }
    if let Some(caveat) = &e.caveat {
        ctx.out.say(format!("\n{caveat}"));
    }
}

/// Where an app's compose file is, by the app's name on the engine Quayside uses.
fn app_file(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            name: String,
        }
        let name = req.params::<Params>()?.name;
        let shown: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
        let (engine, backend) = req.engine().await?;
        let containers = crate::apps::containers(&backend).await?;
        let app = crate::apps::summarize(&containers, &req.state().data_dir(), engine).into_iter().find(|a| a.name == name).ok_or_else(|| {
            Failure::not_found(format!("There's no app or compose file named {shown}.")).with_hint(format!(
                "Give its compose file's path, or open it on Quayside's Apps page. quayside ps --all lists what runs on {}.",
                engine.display_name()
            ))
        })?;
        match app.file.filter(|f| !app.missing && Path::new(f).is_absolute()) {
            Some(file) => Ok(json!({ "app": app.name, "file": file })),
            None => Err(Failure::not_found(format!("Quayside doesn't know where {shown}'s compose file is.")).with_hint("Give its path instead.")),
        }
    })
}

/// Apps for Tab completion. It never picks an engine: with none in use, there's nothing to offer.
fn app_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let containers = crate::apps::containers(&req.state().backend_for(active.kind)?).await?;
        let apps = crate::apps::summarize(&containers, &req.state().data_dir(), active.kind);
        Ok(apps.into_iter().filter(|a| a.file.is_some()).map(|a| json!(a.name)).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_as_a_verdict() {
        let c = |blockers, issues, unchecked, notes| counted(&Counts { blockers, issues, unchecked, notes });
        assert_eq!(c(0, 0, 0, 0), "Ready");
        assert_eq!(c(0, 0, 0, 2), "Ready · 2 notes");
        assert_eq!(c(2, 1, 0, 0), "2 blockers · 1 issue");
        assert_eq!(c(0, 0, 1, 1), "1 not checked · 1 note");
    }

    #[test]
    fn a_word_that_names_nothing_here_is_an_app() {
        assert_eq!(local("quayside-no-such-app").unwrap(), None);
        assert_eq!(local("./quayside-no-such-folder").unwrap_err().exit_code(), exit::NOT_FOUND, "a path that isn't there");
        let dir = std::env::temp_dir().join(format!("quayside-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("compose.yaml"), "services:\n  web:\n    image: nginx\n").unwrap();
        assert_eq!(local(&dir.to_string_lossy()).unwrap(), Some(dir.join("compose.yaml")), "a folder means its compose file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
