//! `quayside timeline <app|container>`: what changed on an app or container and who did it, newest
//! first, as its Timeline tab shows. The change timeline is a Labs feature: while it's off, the
//! command says how to turn it on and exits with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    engine::model::{Container, EngineKind},
    features::FeatureId,
    timeline::{Entry, Outcome, Subject, commands::list as read_page},
};

pub const COMMAND: Command = Command {
    name: "timeline",
    summary: "Show what changed on an app or container, and who did it",
    order: 42,
    args: &[
        Arg::positional("name", "An app's name, or a container's name or ID").complete(Complete::App("timeline.names")),
        Arg::flag("app", None, "Read the name as an app's, when a container has it too"),
        Arg::value("limit", Some('n'), "<n>", "Show this many changes, newest first (50 unless you say, at most 1000)"),
    ],
    run: Some(run),
    methods: &[Method { name: "timeline.list", handler: list }, Method { name: "timeline.names", handler: names }],
    examples: &[
        ("quayside timeline shop", "What changed on the shop app, and who did it"),
        ("quayside timeline shop-web-1 -n 10", "A container's last 10 changes"),
        ("quayside timeline shop --json", "Every change as JSON, with what it changed"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let limit = parsed.number("limit", 50, 1000)?;
    let name = parsed.required("name");
    let answer = ctx.call("timeline.list", json!({ "name": name, "app": parsed.flag("app"), "limit": limit }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let entries: Vec<Entry> = serde_json::from_value(answer["entries"].clone()).unwrap_or_default();
    let shown = answer["app"].as_str().or(answer["container"].as_str()).unwrap_or(name);
    if entries.is_empty() {
        if ctx.out.tty {
            ctx.out.say(format!("Nothing is recorded for {shown} yet. The change timeline records what happens while it's on."));
        }
        return Ok(exit::OK);
    }
    let now = answer["now"].as_i64().unwrap_or_else(crate::timeline::now_ms);
    let rows: Vec<Vec<Cell>> = entries
        .iter()
        .map(|e| {
            let what = match e.outcome {
                Some(Outcome::Failed) => Cell::lamp(Tone::Bad, e.title.clone()),
                Some(Outcome::Warn) => Cell::lamp(Tone::Warn, e.title.clone()),
                _ => Cell::from(e.title.as_str()),
            };
            vec![Cell::from(ago(e.at, now)), what, Cell::from(who(e))]
        })
        .collect();
    ctx.out.table(&["WHEN", "WHAT", "BY"], &rows, Some(1));
    if answer["more"] == true && ctx.out.tty {
        ctx.out.say(format!("Older changes are left out. Add -n {} to see more.", (limit * 2).min(1000)));
    }
    Ok(exit::OK)
}

/// How long ago `at` was, as a person says it.
pub(super) fn ago(at: i64, now: i64) -> String {
    let secs = (now - at).max(0) / 1000;
    match secs {
        0..45 => "just now".into(),
        45..5_400 => format!("{} min ago", (secs + 30) / 60),
        5_400..129_600 => format!("{} h ago", (secs + 1_800) / 3_600),
        _ => format!("{} days ago", (secs + 43_200) / 86_400),
    }
}

/// Who did it, as the BY column says it: "you", "Claude Code", "the engine".
fn who(e: &Entry) -> String {
    let by = e.by.by();
    by.strip_prefix("by ").map(str::to_string).unwrap_or(by)
}

/// The timeline someone means: a container by its name, ID or the start of its ID; else an app by
/// its Compose project's name; else one recorded before its app or container went away.
fn subject(containers: &[Container], name: &str, app: bool) -> Result<Subject, Failure> {
    if app {
        return Ok(Subject::App(name.to_string()));
    }
    match super::logs::find(containers, name) {
        Ok(c) => Ok(Subject::Container(c.name.clone())),
        Err(missing) if missing.code != "notFound" => Err(missing),
        Err(_) if containers.iter().any(|c| c.compose_project.as_deref() == Some(name)) => Ok(Subject::App(name.to_string())),
        Err(_) => Err(Failure::not_found(format!("There's no app or container named {}.", shown(name)))
            .with_hint("Run quayside ps --all to see containers. An app goes by its Compose project's name.")),
    }
}

fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            name: String,
            #[serde(default)]
            app: bool,
            limit: u32,
        }
        let params: Params = req.params()?;
        if !crate::timeline::recording() {
            return Err(Failure::new("featureOff", crate::features::refusal(FeatureId::ChangeTimeline))
                .with_hint("Run quayside features on change-timeline to turn it on."));
        }
        let (engine, backend) = req.engine().await?;
        let containers = backend.containers().await?;
        let subject = match subject(&containers, &params.name, params.app) {
            Ok(subject) => subject,
            // An app or container that's gone keeps its timeline under its name.
            Err(missing) => match recorded(engine, &params.name).await {
                Some(subject) => subject,
                None => return Err(missing),
            },
        };
        let page = read_page(engine, subject.clone(), None, Some(params.limit), None).await?;
        let mut out = json!({ "engine": engine, "entries": page.entries, "more": page.more, "now": crate::timeline::now_ms() });
        match &subject {
            Subject::App(name) => out["app"] = json!(name),
            Subject::Container(name) => out["container"] = json!(name),
        }
        Ok(out)
    })
}

/// An app's or container's timeline by a name nothing has now.
async fn recorded(engine: EngineKind, name: &str) -> Option<Subject> {
    for subject in [Subject::App(name.to_string()), Subject::Container(name.to_string())] {
        if read_page(engine, subject.clone(), None, Some(1), None).await.is_ok_and(|page| !page.entries.is_empty()) {
            return Some(subject);
        }
    }
    None
}

/// Apps and containers for Tab completion. It never picks an engine: with none in use, there's
/// nothing to complete.
fn names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let containers = req.state().backend_for(active.kind)?.containers().await?;
        let mut apps: Vec<&str> = containers.iter().filter_map(|c| c.compose_project.as_deref()).collect();
        apps.sort_unstable();
        apps.dedup();
        let apps = apps.into_iter().map(|a| json!([a, "app"]));
        Ok(apps.chain(containers.iter().map(|c| json!([c.name, c.image]))).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(name: &str, id: &str, project: Option<&str>) -> Container {
        Container {
            id: id.into(),
            name: name.into(),
            image: "nginx:latest".into(),
            command: None,
            state: crate::engine::model::ContainerState::Running,
            health: None,
            status: "Up".into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: project.map(str::to_string),
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    #[test]
    fn a_name_is_a_container_first_then_an_app() {
        let list = [container("shop-web-1", "4f2a9c01d3e5", Some("shop")), container("cache", "9e8d7c6b5a49", None)];
        assert_eq!(subject(&list, "shop-web-1", false).unwrap(), Subject::Container("shop-web-1".into()));
        assert_eq!(subject(&list, "9e8d", false).unwrap(), Subject::Container("cache".into()), "the start of an ID");
        assert_eq!(subject(&list, "shop", false).unwrap(), Subject::App("shop".into()));
        assert_eq!(subject(&list, "cache", true).unwrap(), Subject::App("cache".into()), "--app reads it as an app's name");
        let missing = subject(&list, "web", false).unwrap_err();
        assert_eq!((missing.exit_code(), missing.message.as_str()), (5, "There's no app or container named web."));
    }

    #[test]
    fn times_read_as_a_person_says_them() {
        let now = 1_800_000_000_000;
        assert_eq!(ago(now - 10_000, now), "just now");
        assert_eq!(ago(now + 5_000, now), "just now", "a clock a little ahead");
        assert_eq!(ago(now - 4 * 60_000, now), "4 min ago");
        assert_eq!(ago(now - 3 * 3_600_000, now), "3 h ago");
        assert_eq!(ago(now - 2 * 86_400_000, now), "2 days ago");
    }
}
