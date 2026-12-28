//! `quayside templates`: the catalog on the Templates page, and launching one as its Launch… does
//! (src-tauri/src/templates). Ports publish on 127.0.0.1, passwords go to the credential store and
//! show masked, as on the page, and a license is accepted only by the person at the terminal.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, args, exit, names},
    engine::model::Support,
    templates::{
        catalog::{self, Template},
        launch::{self, Event, StepStatus},
        plan::{self, Taken},
        records::{self, Keyring},
        views,
    },
};

pub const COMMAND: Command = Command {
    name: "templates",
    summary: "List templates and launch one: databases, brokers, emulators and dashboards",
    order: 46,
    default: Some("list"),
    subcommands: &[LIST, LAUNCH],
    ..Command::EMPTY
};

const LIST: Command = Command {
    name: "list",
    summary: "List templates, whether each runs here, and what you've launched (the default)",
    run: Some(list_run),
    methods: &[Method { name: "templates.list", handler: list }, Method { name: "templates.names", handler: names }],
    examples: &[("quayside templates", "Each template by category, and what you've launched with its ports")],
    ..Command::EMPTY
};

const LAUNCH: Command = Command {
    name: "launch",
    summary: "Launch a template, as Launch… on the Templates page does",
    args: &[
        Arg::positional("template", "The template's id, as quayside templates lists it").complete(Complete::App("templates.names")),
        Arg::value("name", None, "<name>", "What to call it, in lowercase letters, digits and hyphens; Quayside picks a free name otherwise"),
        Arg::flag("no-volume", None, "Don't keep its data in a volume, so it goes when the container does"),
        Arg::flag("accept-license", None, "Accept the licenses the template names, as ticking the box on the Templates page does"),
        Arg::flag("yes", Some('y'), "Launch it without asking"),
    ],
    run: Some(launch_run),
    methods: &[Method { name: "templates.plan", handler: plan_method }, Method { name: "templates.launch", handler: launch_method }],
    examples: &[
        ("quayside templates launch postgres", "Say what it creates, ask, then launch PostgreSQL and print how to connect"),
        ("quayside templates launch valkey --name cache -y", "Launch Valkey as cache without asking"),
    ],
    ..Command::EMPTY
};

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("templates.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = answer["templates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let note = t["unavailable"].as_str().or(t["needs"].as_str()).unwrap_or_default();
            vec![
                Cell::from(t["id"].as_str().unwrap_or_default()),
                Cell::from(t["name"].as_str().unwrap_or_default()),
                Cell::from(t["category"].as_str().unwrap_or_default()),
                if t["unavailable"].is_string() { Cell::lamp(Tone::Off, "not here") } else { Cell::lamp(Tone::Ok, "ready") },
                Cell::from(note),
            ]
        })
        .collect();
    ctx.out.table(&["TEMPLATE", "NAME", "CATEGORY", "RUNS HERE", "NOTES"], &rows, Some(4));
    let launched: Vec<Vec<Cell>> = answer["launched"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let connection = l["connections"].get(0).map(|c| c["value"].as_str().unwrap_or_default()).unwrap_or_default();
            vec![
                Cell::from(l["name"].as_str().unwrap_or_default()),
                Cell::from(l["templateName"].as_str().unwrap_or_default()),
                Cell::from(ports(l)),
                Cell::from(connection),
            ]
        })
        .collect();
    if !launched.is_empty() {
        ctx.out.say("");
        ctx.out.table(&["LAUNCHED", "TEMPLATE", "PORTS", "CONNECT WITH"], &launched, Some(3));
    }
    Ok(exit::OK)
}

/// A launch's ports, as `127.0.0.1:5432 -> 5432/tcp`.
fn ports(launch: &Value) -> String {
    let bind = launch["bind"].as_str().unwrap_or(plan::LOOPBACK);
    let list = launch["ports"].as_array().into_iter().flatten();
    list.map(|p| format!("{bind}:{} -> {}/{}", p["host"], p["container"], p["protocol"].as_str().unwrap_or("tcp"))).collect::<Vec<_>>().join(", ")
}

fn launch_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let template = parsed.required("template");
    let plan = ctx.call("templates.plan", json!({ "template": template, "name": parsed.value("name") }))?;
    let (title, name, on) =
        (plan["title"].as_str().unwrap_or(template), plan["name"].as_str().unwrap_or_default().to_string(), plan["on"].as_str().unwrap_or_default());
    let keep_data = !parsed.flag("no-volume");
    if !ctx.json {
        ctx.out.tell(format!("Launching {title} as {name} on {on}:"));
        for line in plan["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            ctx.out.tell(format!("  {line}"));
        }
        let volumes: Vec<&str> = plan["volumes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !volumes.is_empty() && (keep_data || plan["stack"] == Value::Bool(true)) {
            ctx.out.tell(format!("  Keeps its data in {}.", volumes.join(", ")));
        }
    }
    let licenses: Vec<String> = plan["licenses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| format!("{} ({})", l["name"].as_str().unwrap_or_default(), l["url"].as_str().unwrap_or_default()))
        .collect();
    let mut accept = plan["accepted"] == Value::Bool(true);
    if !licenses.is_empty() && !accept {
        if !ctx.json {
            ctx.out.tell(format!("  {title} comes with {}.", licenses.join(" and ")));
        }
        accept = parsed.flag("accept-license") || (ctx.interactive && ctx.confirm("Accept its licenses?", "--accept-license")?);
        if !accept {
            let failure = Failure::declined(format!("{title} launches only once its licenses are accepted."));
            return Err(if ctx.interactive { failure } else { Failure::usage(failure.message).with_hint("Add --accept-license to accept them.") });
        }
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Launch {title} as {name}?"), "--yes")? {
        return Err(Failure::declined(format!("{title} wasn't launched.")));
    }
    let json = ctx.json;
    let params = json!({ "template": plan["template"], "name": name, "keepData": keep_data, "acceptLicense": accept });
    let launched = ctx.follow("templates.launch", params, |out, note| {
        if let Some(line) = note["line"].as_str().filter(|_| !json) {
            out.tell(format!("  {line}"));
        }
    })?;
    if json {
        ctx.out.json(&launched);
        return Ok(exit::OK);
    }
    let ready = launched["ready"] != Value::Bool(false);
    let (tone, state) = if ready { (Tone::Ok, "and it's ready") } else { (Tone::Warn, "and it's running, but didn't say it was ready in time") };
    let line = ctx.out.lamp(tone, &format!("Launched {title} as {name} on {on}, {state}."));
    ctx.out.say(line);
    ctx.out.say(format!("Ports: {}", ports(&launched)));
    for c in launched["connections"].as_array().into_iter().flatten() {
        ctx.out.say(format!("{}: {}", c["label"].as_str().unwrap_or_default(), c["value"].as_str().unwrap_or_default()));
    }
    if launched["connections"].as_array().into_iter().flatten().any(|c| c["secret"] == Value::Bool(true)) {
        ctx.out.tell("Passwords show masked. Copy them from Quayside's Templates page: quayside open templates");
    }
    Ok(exit::OK)
}

/// The template someone means, by its id, with the nearest ids when there's none by that name.
fn find(id: &str) -> Result<&'static Template, Failure> {
    let id = id.trim();
    catalog::find(id).map_err(|_| {
        let shown: String = id.chars().filter(|c| !c.is_control()).take(40).collect();
        let failure = Failure::not_found(format!("There's no template called {shown}."));
        let ids = catalog::catalog().map(|c| c.templates.iter().map(|t| t.id.as_str()).collect::<Vec<_>>()).unwrap_or_default();
        match args::closest(id, ids.into_iter()) {
            Some(near) => failure.with_hint(format!("Did you mean {near}? Run quayside templates to see them all.")),
            None => failure.with_hint("Run quayside templates to see them."),
        }
    })
}

/// What keeps a template from launching from a terminal: values only the Templates page takes.
fn needs_the_page(t: &Template) -> Option<String> {
    t.values
        .iter()
        .find(|v| v.input.is_some())
        .map(|v| format!("{} needs your {}, which you type on Quayside's Templates page.", t.name, v.label.to_lowercase()))
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let c = catalog::catalog()?;
        let engine = req.state().active().map(|a| a.kind);
        let arch = catalog::host_arch();
        let saved = records::load(&req.state().data_dir());
        let category = |id: &str| c.categories.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default();
        let templates: Vec<Value> = c
            .templates
            .iter()
            .map(|t| {
                let mut item = json!({ "id": t.id, "name": t.name, "category": category(&t.category), "summary": t.summary });
                if let Some(engine) = engine
                    && let Support::Unsupported { reason } = catalog::support(t, engine, arch)
                {
                    item["unavailable"] = json!(reason);
                } else if let Some(why) = needs_the_page(t) {
                    item["needs"] = json!(why);
                } else if t.accept.is_some() && !saved.accepted.contains_key(&t.id) {
                    item["needs"] = json!("Its license, which launching it asks you to accept");
                }
                item
            })
            .collect();
        let launched: Vec<Value> =
            saved.launches.iter().filter(|l| Some(l.engine) == engine).map(|l| serde_json::to_value(views::launch_view(l, None)).unwrap_or_default()).collect();
        Ok(json!({ "engine": engine.map(names::engine_id), "templates": templates, "launched": launched }))
    })
}

fn names(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(catalog::catalog().map(|c| c.templates.iter().map(|t| json!([t.id, t.name])).collect()).unwrap_or_default()) })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LaunchParams {
    template: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default = "yes")]
    keep_data: bool,
    #[serde(default)]
    accept_license: bool,
}

fn yes() -> bool {
    true
}

/// The template, checked for this engine, and the name to launch it as.
async fn prepare(req: &Request, params: &LaunchParams) -> Result<(&'static Template, crate::engine::Backend, Taken, String), Failure> {
    let t = find(&params.template)?;
    let (kind, backend) = req.engine().await?;
    if let Support::Unsupported { reason } = catalog::support(t, kind, catalog::host_arch()) {
        return Err(Failure::unsupported(reason));
    }
    if let Some(why) = needs_the_page(t) {
        return Err(Failure::unsupported(why).with_hint("Launch it there: quayside open templates"));
    }
    let taken = Taken::read(&backend, &req.state().data_dir()).await?;
    let name = match params.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            if let Some(problem) = taken.name_problem(t, name) {
                return Err(Failure::usage(problem));
            }
            name.to_string()
        }
        None => taken.suggest(t),
    };
    Ok((t, backend, taken, name))
}

fn plan_method(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: LaunchParams = req.params()?;
        let (t, backend, taken, name) = prepare(&req, &params).await?;
        let on = backend.kind.display_name();
        let chosen = plan::pick_ports(t, &BTreeMap::new(), &taken, &plan::port_free).map_err(Failure::usage)?;
        let what = if t.is_stack() { format!("the app {name}") } else { format!("the container {name}") };
        let images: Vec<String> = t.images().iter().map(|i| catalog::display_image(i)).collect();
        let mut lines = vec![
            format!("Creates and starts {what} from {}, downloading what {on} doesn't have.", images.join(" and ")),
            format!("Ports, reachable from this PC only: {}", launch::ports_text(&chosen, plan::LOOPBACK)),
        ];
        if t.values.iter().any(|v| v.secret) {
            lines.push("Makes its passwords now and keeps them in your credential store.".into());
        }
        let accepted = records::load(&req.state().data_dir()).accepted.contains_key(&t.id);
        Ok(json!({
            "template": t.id,
            "title": t.name,
            "name": name,
            "on": on,
            "stack": t.is_stack(),
            "lines": lines,
            "volumes": plan::volume_names(t, &name),
            "licenses": if t.accept.is_some() { json!(t.licenses) } else { json!([]) },
            "accepted": accepted,
        }))
    })
}

/// One line per step that finishes, as the Activity panel shows a launch.
fn step_line(titles: &BTreeMap<String, String>, event: &Event) -> Option<String> {
    let Event::Step { id, status, summary, elapsed_ms } = event else { return None };
    let title = titles.get(id).cloned().unwrap_or_else(|| id.clone());
    let time = elapsed_ms.map(|ms| format!(" ({:.1} s)", ms as f64 / 1000.0)).unwrap_or_default();
    let more = summary.as_deref().map(|s| format!(": {s}")).unwrap_or_default();
    match status {
        StepStatus::Running => None,
        StepStatus::Done | StepStatus::Warn => Some(format!("{title}{time}{more}")),
        StepStatus::Skipped => Some(format!("{title}: skipped{more}")),
        StepStatus::Failed => Some(format!("{title} failed{time}")),
    }
}

fn launch_method(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: LaunchParams = req.params()?;
        let (t, backend, taken, name) = prepare(&req, &params).await?;
        if t.accept.is_some() && !params.accept_license && !records::load(&req.state().data_dir()).accepted.contains_key(&t.id) {
            return Err(Failure::usage(format!("{} launches only once its licenses are accepted.", t.name)).with_hint("Add --accept-license to accept them."));
        }
        let chosen = plan::pick_ports(t, &BTreeMap::new(), &taken, &plan::port_free).map_err(Failure::usage)?;
        let mut request = launch::Request::new(&t.id, &name);
        request.ports = chosen.iter().map(|p| (p.id.clone(), p.host)).collect();
        request.keep_data = params.keep_data;
        request.accept_licenses = t.accept.is_some();
        let data_dir = req.state().data_dir();
        let mut titles: BTreeMap<String, String> = BTreeMap::new();
        let notes = req.notes.clone();
        let mut events = |event: Event| {
            if let Event::Steps { steps } = &event {
                titles.extend(steps.iter().map(|s| (s.id.clone(), s.title.clone())));
            }
            if let Some(line) = step_line(&titles, &event) {
                notes.send(json!({ "line": line }));
            }
        };
        let cx = launch::Context { backend: &backend, data_dir: &data_dir, secrets: &Keyring, token: &req.cancel, port_free: &plan::port_free };
        let outcome = launch::launch(&cx, &request, &mut events).await?;
        Ok(serde_json::to_value(views::launch_view(&outcome.launch, Some(outcome.ready))).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_that_needs_typing_points_to_the_page_and_a_typo_gets_the_nearest() {
        assert!(needs_the_page(catalog::find("localstack").unwrap()).unwrap().contains("auth token"));
        assert_eq!(needs_the_page(catalog::find("postgres").unwrap()), None);
        let missing = find("postgress").unwrap_err();
        assert_eq!(missing.exit_code(), exit::NOT_FOUND);
        assert_eq!(missing.hint.as_deref(), Some("Did you mean postgres? Run quayside templates to see them all."));
    }

    #[test]
    fn finished_steps_read_as_lines() {
        let titles = BTreeMap::from([("pull".to_string(), "Download postgres:18.7-alpine".to_string())]);
        let done = Event::Step { id: "pull".into(), status: StepStatus::Done, summary: None, elapsed_ms: Some(8200) };
        assert_eq!(step_line(&titles, &done).as_deref(), Some("Download postgres:18.7-alpine (8.2 s)"));
        assert_eq!(step_line(&titles, &Event::Step { id: "pull".into(), status: StepStatus::Running, summary: None, elapsed_ms: None }), None);
    }

    #[test]
    fn launched_ports_read_as_addresses() {
        let launch = json!({ "bind": "127.0.0.1", "ports": [{ "host": 15432, "container": 5432, "protocol": "tcp" }] });
        assert_eq!(ports(&launch), "127.0.0.1:15432 -> 5432/tcp");
    }
}
