//! `quayside ports`: every published port with what answers at it, where it goes and the program
//! holding it, as the Ports page shows them, or everything about one host port. The app reads
//! them with `endpoints::collect` and `endpoints::port_report`, as the MCP tool `list_endpoints`
//! does.
//!
//! `ports forward` and `ports unforward` carry a remote engine's published port to this computer
//! and stop it, as Forward to This Computer does on the Ports page (`engine::remote::ports`).
//! Forwarding opens a port here, so it says what will listen and asks first.

use serde_json::{Value, json};
use tauri::Manager;

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    engine::remote::ports::commands as remote_ports,
};

const FORWARD: Command = Command {
    name: "forward",
    summary: "Forward a remote engine's published port to this computer",
    args: &[
        Arg::optional("container", "A container and its port, like web:80; without a port, every port it publishes"),
        Arg::value("app", None, "<name>", "Forward an app's published ports, and those of its containers that start later"),
        Arg::flag("yes", Some('y'), "Go ahead without asking"),
    ],
    run: Some(forward),
    methods: &[Method { name: "ports.plan", handler: plan }, Method { name: "ports.forward", handler: forward_now }],
    examples: &[
        ("quayside ports forward shop-web-1:80", "Say what listens here, ask, then forward shop-web-1's port 80"),
        ("quayside ports forward --app shop -y", "Keep the shop app's ports forwarded, without asking"),
    ],
    ..Command::EMPTY
};

const UNFORWARD: Command = Command {
    name: "unforward",
    summary: "Stop forwarding a remote engine's port to this computer",
    args: &[
        Arg::optional("container", "A container and its port, like web:80; without a port, each of its forwards"),
        Arg::value("app", None, "<name>", "Stop keeping an app's ports forwarded"),
    ],
    run: Some(unforward),
    methods: &[Method { name: "ports.unforward", handler: unforward_now }],
    examples: &[
        ("quayside ports unforward shop-web-1:80", "Stop forwarding shop-web-1's port 80"),
        ("quayside ports unforward --app shop", "Stop keeping the shop app's ports forwarded"),
    ],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "ports",
    summary: "List published ports, what answers at each and the program holding it",
    order: 45,
    args: &[Arg::optional("port", "A host port: what publishes it, what listens on it, and whether Windows reserved it")],
    subcommands: &[FORWARD, UNFORWARD],
    run: Some(run),
    methods: &[Method { name: "ports", handler: ports }],
    examples: &[
        ("quayside ports", "Each published port: what answers there, where it goes and which program holds it"),
        ("quayside ports 8080", "Port 8080: what publishes it, what listens on it, and whether it's free"),
        ("quayside ports --json", "The same as JSON, as the MCP tool list_endpoints gives it"),
        ("quayside ports forward shop-web-1:80", "On a remote engine: forward a port to this computer"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let port = match parsed.positional("port") {
        None => None,
        Some(text) => Some(text.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
            let shown: String = text.chars().filter(|c| !c.is_control()).take(20).collect();
            Failure::usage(format!("{shown} isn't a port. Give one from 1 to 65535."))
        })?),
    };
    let answer = ctx.call("ports", json!({ "port": port }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    match port {
        Some(port) => report(ctx, port, &answer),
        None => list(ctx, &answer["endpoints"]),
    }
    Ok(exit::OK)
}

fn list(ctx: &mut Ctx, endpoints: &Value) {
    let endpoints = endpoints.as_array().cloned().unwrap_or_default();
    if endpoints.is_empty() {
        if ctx.out.tty {
            ctx.out.say("Nothing publishes a port. quayside ps shows the containers.");
        }
        return;
    }
    let rows: Vec<Vec<Cell>> = endpoints
        .iter()
        .map(|e| {
            let (tone, word, detail) = status(e);
            let status = match detail {
                Some(detail) => format!("{word} · {detail}"),
                None => word,
            };
            let held = holders(e);
            let mut holder = held.shown.map(program).unwrap_or_default();
            if !held.others.is_empty() {
                holder = format!("{holder}, and {}", held.others.into_iter().map(program).collect::<Vec<_>>().join(", "));
            }
            vec![Cell::from(address_of(e)), Cell::lamp(tone, status), Cell::from(target(e)), Cell::from(holder), Cell::from(engine(e))]
        })
        .collect();
    ctx.out.table(&["ADDRESS", "STATUS", "GOES TO", "HELD BY", "ENGINE"], &rows, Some(1));
}

/// Where an endpoint is from here: its address, and for a remote engine's forwarded port, where
/// on the host it goes (`localhost:8080 -> build-box:8080`).
pub fn address_of(e: &Value) -> String {
    let address = e["address"].as_str().unwrap_or_default();
    match e["remote"]["forward"].is_object().then(|| e["remote"]["address"].as_str()).flatten() {
        Some(there) => format!("{address} -> {there}"),
        None => address.to_string(),
    }
}

fn report(ctx: &mut Ctx, port: u16, report: &Value) {
    if report["free"] == Value::Bool(true) {
        let line = ctx.out.lamp(Tone::Ok, &format!("Port {port} is free: nothing publishes it or listens on it."));
        ctx.out.say(line);
        return;
    }
    if let Some(range) = report["reserved"].as_object() {
        let (start, end) = (range["start"].as_u64().unwrap_or(0), range["end"].as_u64().unwrap_or(0));
        let ports = if start == end { format!("port {start}") } else { format!("ports {start} to {end}") };
        let line = ctx.out.lamp(Tone::Bad, &format!("Windows reserved {ports}, so no program can listen on {port}."));
        ctx.out.say(line);
        ctx.out.tell("Reserved by Windows on Quayside's Ports page shows how to free a range: quayside open ports");
    }
    for e in report["endpoints"].as_array().into_iter().flatten() {
        let (tone, word, detail) = status(e);
        let answer = detail.map_or(word.clone(), |d| format!("{word} · {d}"));
        let line = ctx.out.lamp(tone, &format!("{} goes to {} on {}: {answer}", e["address"].as_str().unwrap_or_default(), target(e), engine(e)));
        ctx.out.say(line);
    }
    for owner in report["heldBy"].as_array().into_iter().flatten() {
        let at = owner["address"].as_str().unwrap_or("*");
        ctx.out.say(format!("{} listens on it at {at}.", program(owner)));
    }
}

/// What answers at an endpoint, in the Ports page's words: a lamp, its label and the line under it.
pub fn status(e: &Value) -> (Tone, String, Option<String>) {
    let text = |key: &str, of: &Value| of[key].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    match e["phase"].as_str() {
        Some("paused") => return (Tone::Off, "Paused".into(), Some("Nothing answers while it's paused".into())),
        Some("restarting") => return (Tone::Busy, "Restarting".into(), None),
        Some("starting") => return (Tone::Busy, "Starting".into(), Some("kubectl is opening the port".into())),
        _ => {}
    }
    // A remote engine's port: on its host until it's forwarded here.
    let remote = &e["remote"];
    if remote.is_object() && e["protocol"] != "udp" {
        let forward = &remote["forward"];
        let problem = text("message", &forward["problem"]);
        match forward["state"]["kind"].as_str() {
            None => return (Tone::Off, format!("On {}", remote["engine"].as_str().unwrap_or("the host")), Some("Not forwarded to this computer".into())),
            Some("starting") => return (Tone::Busy, "Forwarding".into(), None),
            Some("reconnecting") => {
                let secs = forward["state"]["retryMs"].as_u64().unwrap_or(0).div_ceil(1000);
                return (Tone::Warn, "Reconnecting".into(), Some(problem.unwrap_or_else(|| format!("Trying again in {secs} s"))));
            }
            Some("failed") => return (Tone::Bad, "Can't forward".into(), problem),
            _ => {}
        }
    }
    if e["protocol"] == "udp" {
        return (Tone::Off, "UDP".into(), Some("Quayside checks TCP ports".into()));
    }
    let answer = &e["answer"];
    match answer["kind"].as_str() {
        _ if e["check"].is_null() => (Tone::Off, "Not checked".into(), Some(format!("Published on {} only", e["hostIp"].as_str().unwrap_or("one address")))),
        Some("http") => {
            let code = answer["status"].as_u64().unwrap_or(0);
            let tone = if code >= 500 {
                Tone::Bad
            } else if code >= 400 {
                Tone::Warn
            } else {
                Tone::Ok
            };
            let detail = text("title", answer)
                .or_else(|| text("redirect", answer).map(|to| format!("Redirects to {to}")))
                .or_else(|| text("landed", answer).map(|at| format!("Lands on {at}")))
                .or_else(|| text("contentType", answer));
            (tone, format!("HTTP {code}"), detail)
        }
        Some("https") => {
            let detail = if answer["trusted"] == Value::Bool(false) {
                Some("Its certificate isn't trusted here".into())
            } else {
                text("title", answer)
                    .or_else(|| text("redirect", answer).map(|to| format!("Redirects to {to}")))
                    .or_else(|| answer["status"].as_u64().map(|code| format!("HTTP {code}")))
            };
            (Tone::Ok, "HTTPS".into(), detail)
        }
        Some("tcp") => {
            let slow = answer["slow"] == Value::Bool(true);
            let detail =
                text("banner", answer).unwrap_or_else(|| if slow { "No HTTP answer within a second".into() } else { "Answers, but not with HTTP".into() });
            (Tone::Info, "TCP open".into(), Some(detail))
        }
        Some("noReply") => (Tone::Warn, "No reply".into(), Some("Nothing listens behind it".into())),
        Some("closed") => (Tone::Bad, "Closed".into(), Some("Nothing listens on this port".into())),
        _ => (Tone::Off, "Not checked".into(), None),
    }
}

/// Where an endpoint goes: a container and its port, an app's service, a sandbox or a port-forward.
pub fn target(e: &Value) -> String {
    let t = &e["target"];
    let s = |key: &str| t[key].as_str().unwrap_or_default();
    let port = t["port"].as_u64().map(|p| format!(":{p}")).unwrap_or_default();
    match t["kind"].as_str() {
        Some("container") => format!("{}{port}", s("name")),
        Some("service") => format!("{} in {} ({}{port})", s("service"), s("app"), s("container")),
        Some("sandbox") => format!("sandbox {}{port}", s("name")),
        Some("forward") => format!("{}{port} in {} ({})", s("resource"), s("namespace"), s("context")),
        Some("domains") => {
            let names = t["names"].as_u64().unwrap_or(0);
            format!("local domains, {names} name{}", if names == 1 { "" } else { "s" })
        }
        _ => String::new(),
    }
}

fn engine(e: &Value) -> String {
    if let Some(name) = e["remote"]["engine"].as_str() {
        return name.to_string();
    }
    match e["engine"].as_str() {
        Some(id) => names::engine_named(id).map(|k| k.display_name().to_string()).unwrap_or_else(|_| id.to_string()),
        None if e["target"]["kind"] == "domains" => "Quayside".into(),
        None => "Kubernetes".into(),
    }
}

/// A program as people say it: `node.exe (PID 4812)`.
fn program(owner: &Value) -> String {
    let name = owner["process"].as_str().unwrap_or("A program Quayside can't name");
    match owner["pid"].as_u64() {
        Some(pid) => format!("{name} (PID {pid})"),
        None => name.to_string(),
    }
}

/// Whether a program on an endpoint's port is what forwards it: the engine's relay, or kubectl for
/// a port-forward.
fn is_relay(owner: &Value, e: &Value) -> bool {
    match owner["role"].as_str() {
        Some("engine") => true,
        Some("kubectl") => e["target"]["kind"] == "forward",
        _ => e["engine"] == "wslc" && owner["process"].as_str().is_some_and(|p| p.eq_ignore_ascii_case("dllhost.exe")),
    }
}

struct Holders<'a> {
    /// The program to name: the forwarder, or whatever holds the port when Quayside knows no forwarder.
    shown: Option<&'a Value>,
    /// Other programs listening beside a forwarder Quayside knows, which a browser may reach instead.
    others: Vec<&'a Value>,
}

fn holders(e: &Value) -> Holders<'_> {
    let on: Vec<&Value> = e["heldBy"].as_array().into_iter().flatten().collect();
    let relays: Vec<&Value> = on.iter().copied().filter(|o| is_relay(o, e)).collect();
    let mut others: Vec<&Value> = Vec::new();
    if !relays.is_empty() {
        for o in on.iter().copied().filter(|o| !is_relay(o, e) && o["role"] != "system" && !relays.iter().any(|r| r["pid"] == o["pid"])) {
            if !others.iter().any(|p| p["pid"] == o["pid"] && p["process"] == o["process"]) {
                others.push(o);
            }
        }
    }
    Holders { shown: relays.first().or(on.first()).copied(), others }
}

#[derive(serde::Deserialize)]
struct Params {
    #[serde(default)]
    port: Option<u16>,
}

fn ports(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        if params.port == Some(0) {
            return Err(Failure::usage("A port runs from 1 to 65535."));
        }
        let forwards = req.app.try_state::<crate::kube::Forwards>().map(|f| f.list()).unwrap_or_default();
        let data = req.state().data_dir();
        let Some(port) = params.port else {
            let (kind, backend) = req.engine().await?;
            let endpoints = crate::endpoints::collect(Some(&backend), &data, &forwards).await?;
            return Ok(json!({ "engine": names::engine_id(kind), "endpoints": endpoints }));
        };
        // One port can be checked with no engine chosen: then only this computer is asked.
        let backend = match req.engine().await {
            Ok((_, backend)) => Some(backend),
            Err(failure) if failure.code == "noEngine" => None,
            Err(failure) => return Err(failure),
        };
        let listings = crate::endpoints::collect(backend.as_ref(), &data, &forwards).await?;
        Ok(json!(crate::endpoints::port_report(listings, port).await))
    })
}

// ───────────── Forwarding a remote engine's ports ─────────────

/// What `forward` and `unforward` act on: a container's ports, or an app's.
#[derive(Debug, PartialEq)]
enum Wanted {
    Container { name: String, port: Option<u16> },
    App(String),
}

impl Wanted {
    fn read(parsed: &Parsed) -> Result<Wanted, Failure> {
        match (parsed.positional("container"), parsed.value("app")) {
            (Some(_), Some(_)) => Err(Failure::usage("Name a container or --app, not both.")),
            (None, None) => Err(Failure::usage("Name a container, like web:80, or an app with --app.")),
            (None, Some(app)) => Ok(Wanted::App(app.trim().to_string())),
            (Some(word), None) => {
                let shown: String = word.chars().filter(|c| !c.is_control()).take(80).collect();
                match word.rsplit_once(':') {
                    Some((name, port)) => {
                        let port = port
                            .trim()
                            .parse::<u16>()
                            .ok()
                            .filter(|p| *p > 0)
                            .ok_or_else(|| Failure::usage(format!("{shown} has a port that isn't one. Write it as web:80.")))?;
                        Ok(Wanted::Container { name: name.trim().to_string(), port: Some(port) })
                    }
                    None => Ok(Wanted::Container { name: word.trim().to_string(), port: None }),
                }
            }
        }
    }

    fn params(&self) -> Value {
        match self {
            Wanted::Container { name, port } => json!({ "container": name, "port": port }),
            Wanted::App(app) => json!({ "app": app }),
        }
    }
}

/// `localhost:8081 -> build-box:8080 (shop-web-1, port 80)`.
fn forward_line(f: &Value) -> String {
    let host = f["host"].as_str().unwrap_or_default();
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    format!(
        "localhost:{} -> {host}:{} ({}, port {})",
        f["localPort"].as_u64().unwrap_or(0),
        f["hostPort"].as_u64().unwrap_or(0),
        f["container"].as_str().unwrap_or_default(),
        f["containerPort"].as_u64().unwrap_or(0)
    )
}

/// Why a forward listens on another port here, as the Ports page says it.
fn moved_note(f: &Value) -> Option<String> {
    let wanted = f["hostPort"].as_u64()?;
    match f["moved"].as_str()? {
        "taken" => Some(format!("{wanted} is taken on this computer")),
        "forwarded" => Some(format!("another forward has {wanted}")),
        "reserved" => Some(format!("this computer keeps {wanted} from programs")),
        _ => None,
    }
}

/// Says how each forward stands, and whether any failed.
fn report_forwards(ctx: &mut Ctx, list: &[Value]) -> bool {
    let mut failed = false;
    for f in list {
        let problem = &f["problem"];
        let (tone, line) = match f["state"]["kind"].as_str() {
            Some("listening") => (Tone::Ok, format!("Forwarding {}", forward_line(f))),
            Some("failed") => {
                failed = true;
                (
                    Tone::Bad,
                    format!("Couldn't forward {}: {}", f["container"].as_str().unwrap_or_default(), problem["message"].as_str().unwrap_or("ssh stopped.")),
                )
            }
            Some("reconnecting") => (Tone::Warn, format!("Reconnecting {}", forward_line(f))),
            _ => (Tone::Busy, format!("Still opening {}", forward_line(f))),
        };
        let lamp = ctx.out.lamp(tone, &line);
        ctx.out.say(lamp);
        if let Some(note) = moved_note(f).filter(|_| f["state"]["kind"] != "failed") {
            ctx.out.tell(format!("  On {} here, since {note}.", f["localPort"]));
        }
        if let Some(message) = problem["message"].as_str().filter(|_| f["state"]["kind"] != "failed") {
            ctx.out.tell(format!("  {message}"));
        }
        if let Some(fix) = problem["fix"].as_str() {
            ctx.out.tell(format!("  {fix}"));
        }
    }
    failed
}

fn forward(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let wanted = Wanted::read(parsed)?;
    let plan = ctx.call("ports.plan", wanted.params())?;
    let engine = plan["engine"]["name"].as_str().unwrap_or("the remote engine").to_string();
    let host = plan["engine"]["host"].as_str().unwrap_or_default();
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let ports: Vec<Value> = plan["ports"].as_array().cloned().unwrap_or_default();
    let fresh: Vec<&Value> = ports.iter().filter(|p| p["forward"].is_null() || p["forward"]["state"]["kind"] == "failed").collect();
    let app = plan["app"].as_str().map(str::to_string);
    let already_on = plan["appOn"] == Value::Bool(true);
    if fresh.is_empty() && (app.is_none() || already_on) {
        let forwarded: Vec<Value> = ports.iter().map(|p| p["forward"].clone()).filter(|f| f.is_object()).collect();
        if ctx.json {
            ctx.out.json(&Value::Array(forwarded));
        } else {
            match &app {
                Some(app) if forwarded.is_empty() => {
                    ctx.out.say(format!("Quayside keeps {app}'s ports forwarded already; none of its containers publishes one now."))
                }
                Some(app) => ctx.out.say(format!("Quayside keeps {app}'s ports forwarded already.")),
                None => {}
            }
            report_forwards(ctx, &forwarded);
        }
        return Ok(exit::OK);
    }
    if !ctx.json {
        let what: Vec<String> = fresh
            .iter()
            .map(|p| format!("  {host}:{} ({}, port {})", p["hostPort"], p["container"].as_str().unwrap_or_default(), p["containerPort"]))
            .collect();
        let later = if app.is_some() { ", now and as its containers start," } else { "" };
        ctx.out.tell(format!("Quayside listens on 127.0.0.1 and ::1 on this computer{later} and carries each connection to {engine} over SSH:"));
        if what.is_empty() {
            ctx.out.tell("  Nothing yet: none of its containers publishes a port now.");
        } else {
            ctx.out.tell(what.join("\n"));
        }
    }
    let question = match &app {
        Some(app) => format!("Forward {app}'s ports to this computer?"),
        None if fresh.len() == 1 => format!("Forward {host}:{} to this computer?", fresh[0]["hostPort"]),
        None => format!("Forward these {} ports to this computer?", fresh.len()),
    };
    if !parsed.flag("yes") && !ctx.confirm(&question, "--yes")? {
        return Err(Failure::declined("Nothing was forwarded."));
    }
    if !ctx.json && ctx.out.err_tty {
        ctx.out.progress(&format!("Signing in to {engine}…"));
    }
    let answer = ctx.call("ports.forward", wanted.params())?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(if answer.as_array().into_iter().flatten().any(|f| f["state"]["kind"] == "failed") { exit::FAILED } else { exit::OK });
    }
    let list: Vec<Value> = answer.as_array().cloned().unwrap_or_default();
    if let Some(app) = &app {
        ctx.out.say(format!("Quayside keeps {app}'s ports forwarded while {engine} is in use."));
    }
    let failed = report_forwards(ctx, &list);
    Ok(if failed { exit::FAILED } else { exit::OK })
}

fn unforward(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let wanted = Wanted::read(parsed)?;
    let params = match &wanted {
        Wanted::App(app) => json!({ "app": app }),
        Wanted::Container { name, port } => {
            let plan = ctx.call("ports.plan", wanted.params())?;
            let ids: Vec<Value> = plan["ports"].as_array().into_iter().flatten().filter_map(|p| p["forward"]["id"].as_str().map(|id| json!(id))).collect();
            if ids.is_empty() {
                let what = port.map(|p| format!("{name}'s port {p} isn't")).unwrap_or_else(|| format!("None of {name}'s ports is"));
                return Err(Failure::not_found(format!("{what} forwarded to this computer.")).with_hint("quayside ports shows what is."));
            }
            json!({ "ids": ids })
        }
    };
    let answer = ctx.call("ports.unforward", params)?;
    if ctx.json {
        ctx.out.json(&answer["overview"]);
        return Ok(exit::OK);
    }
    let stopped: Vec<Value> = answer["stopped"].as_array().cloned().unwrap_or_default();
    match &wanted {
        Wanted::App(app) => ctx.out.say(format!("Quayside stopped keeping {app}'s ports forwarded.")),
        Wanted::Container { .. } => {}
    }
    for f in &stopped {
        ctx.out.say(format!("Stopped forwarding {}", forward_line(f)));
    }
    Ok(exit::OK)
}

#[derive(serde::Deserialize)]
struct Asked {
    #[serde(default)]
    container: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    ids: Vec<String>,
}

fn plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let asked: Asked = req.params()?;
        req.engine().await?;
        let state = req.state();
        let plan = match (asked.container.as_deref(), asked.app.as_deref()) {
            (Some(container), None) => remote_ports::plan_container(&state, container, asked.port).await?,
            (None, Some(app)) => remote_ports::plan_app(&state, app).await?,
            _ => return Err(Failure::usage("Name a container or an app.")),
        };
        Ok(json!(plan))
    })
}

fn forward_now(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let asked: Asked = req.params()?;
        req.engine().await?;
        let state = req.state();
        let result = match (asked.container.as_deref(), asked.app.as_deref()) {
            (Some(container), None) => remote_ports::forward_container(&state, container, asked.port).await.map(|list| json!(list)),
            (None, Some(app)) => remote_ports::forward_app(&state, app, true).await.map(|(_, started)| json!(started)),
            _ => return Err(Failure::usage("Name a container or an app.")),
        };
        crate::telemetry::outcome("remote.port_forwarded", "Forward ports to this computer from the command line", &[], &result);
        Ok(result?)
    })
}

fn unforward_now(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let asked: Asked = req.params()?;
        let state = req.state();
        let mut stopped = Vec::new();
        if let Some(app) = asked.app.as_deref() {
            let before = crate::engine::remote::ports::forwards().overview().forwards;
            let (overview, _) = remote_ports::forward_app(&state, app, false).await?;
            stopped.extend(before.into_iter().filter(|f| !overview.forwards.iter().any(|o| o.id == f.id)));
        }
        for id in asked.ids.iter().take(crate::engine::remote::ports::MAX_FORWARDS) {
            if let Some(f) = crate::engine::remote::ports::forwards().stop(id) {
                stopped.push(f);
            }
        }
        Ok(json!({ "stopped": stopped, "overview": crate::engine::remote::ports::forwards().overview() }))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn statuses_read_as_the_ports_page_shows_them() {
        let live = |answer: Value| json!({ "phase": "live", "protocol": "tcp", "check": "127.0.0.1:8080", "answer": answer });
        assert_eq!(
            status(&live(json!({ "kind": "http", "status": 200, "title": "Welcome to nginx!" }))),
            (Tone::Ok, "HTTP 200".into(), Some("Welcome to nginx!".into()))
        );
        assert_eq!(status(&live(json!({ "kind": "http", "status": 502, "redirect": null }))).0, Tone::Bad);
        assert_eq!(
            status(&live(json!({ "kind": "http", "status": 302, "redirect": "https://example.com/" }))).2.as_deref(),
            Some("Redirects to https://example.com/")
        );
        assert_eq!(status(&live(json!({ "kind": "https", "trusted": false }))).2.as_deref(), Some("Its certificate isn't trusted here"));
        assert_eq!(
            status(&live(json!({ "kind": "tcp", "banner": null, "slow": false }))),
            (Tone::Info, "TCP open".into(), Some("Answers, but not with HTTP".into()))
        );
        assert_eq!(status(&live(json!({ "kind": "closed" }))).1, "Closed");
        assert_eq!(status(&json!({ "phase": "paused", "protocol": "tcp" })).1, "Paused");
        assert_eq!(status(&json!({ "phase": "live", "protocol": "udp", "check": null })).1, "UDP");
        assert_eq!(
            status(&json!({ "phase": "live", "protocol": "tcp", "check": null, "hostIp": "192.168.1.20" })).2.as_deref(),
            Some("Published on 192.168.1.20 only")
        );
    }

    #[test]
    fn targets_and_holders_name_what_people_recognize() {
        let e = json!({
            "engine": "wslc",
            "target": { "kind": "service", "app": "shop", "service": "web", "container": "shop-web-1", "port": 80 },
            "heldBy": [
                { "process": "dllhost.exe", "pid": 4100, "role": null },
                { "process": "node.exe", "pid": 4812, "role": null },
                { "process": "System", "pid": 4, "role": "system" },
            ],
        });
        assert_eq!(target(&e), "web in shop (shop-web-1:80)");
        let held = holders(&e);
        assert_eq!(held.shown.map(program).as_deref(), Some("dllhost.exe (PID 4100)"));
        assert_eq!(held.others.into_iter().map(program).collect::<Vec<_>>(), ["node.exe (PID 4812)"]);
        let alone = json!({ "engine": "docker", "target": { "kind": "container", "name": "web", "port": 80 }, "heldBy": [{ "process": "node.exe", "pid": 7, "role": null }] });
        let held = holders(&alone);
        assert_eq!(held.shown.map(program).as_deref(), Some("node.exe (PID 7)"), "with no forwarder Quayside knows, the holder isn't called a clash");
        assert!(held.others.is_empty());
        let forward = json!({ "target": { "kind": "forward", "resource": "svc/web", "namespace": "default", "context": "kind-dev", "port": 80 } });
        assert_eq!(target(&forward), "svc/web:80 in default (kind-dev)");
        assert_eq!(engine(&forward), "Kubernetes");
        let domains = json!({ "target": { "kind": "domains", "names": 3, "https": true } });
        assert_eq!((target(&domains), engine(&domains)), ("local domains, 3 names".to_string(), "Quayside".to_string()));
    }

    #[test]
    fn a_remote_engines_ports_read_as_where_they_are() {
        let forward = |state: Value, problem: Value| json!({ "localPort": 8081, "hostPort": 8080, "host": "build-box.lan", "container": "shop-web-1", "containerPort": 80, "state": state, "problem": problem, "moved": "taken" });
        let row = |f: Value| {
            json!({ "address": "localhost:8081", "phase": "live", "protocol": "tcp", "check": "127.0.0.1:8081", "engine": "docker",
                    "answer": { "kind": "http", "status": 200, "title": "Welcome to nginx!" },
                    "remote": { "engine": "build-box", "address": "build-box.lan:8080", "port": 8080, "forward": f } })
        };
        let listening = row(forward(json!({ "kind": "listening" }), Value::Null));
        assert_eq!(address_of(&listening), "localhost:8081 -> build-box.lan:8080");
        assert_eq!(status(&listening).1, "HTTP 200", "a forward answers with what's behind it");
        assert_eq!(engine(&listening), "build-box");
        assert_eq!(forward_line(&listening["remote"]["forward"]), "localhost:8081 -> build-box.lan:8080 (shop-web-1, port 80)");
        assert_eq!(moved_note(&listening["remote"]["forward"]).as_deref(), Some("8080 is taken on this computer"));
        let refused = row(forward(json!({ "kind": "failed" }), json!({ "message": "build-box refused the forward: AllowTcpForwarding is off there." })));
        assert_eq!(status(&refused), (Tone::Bad, "Can't forward".into(), Some("build-box refused the forward: AllowTcpForwarding is off there.".into())));
        assert_eq!(status(&row(forward(json!({ "kind": "reconnecting", "retryMs": 4000 }), Value::Null))).2.as_deref(), Some("Trying again in 4 s"));
        let unforwarded = json!({ "address": "build-box.lan:8080", "phase": "live", "protocol": "tcp", "check": null, "engine": "docker",
                                  "remote": { "engine": "build-box", "address": "build-box.lan:8080", "port": 8080, "forward": null } });
        assert_eq!(address_of(&unforwarded), "build-box.lan:8080");
        assert_eq!(status(&unforwarded), (Tone::Off, "On build-box".into(), Some("Not forwarded to this computer".into())));
    }

    #[test]
    fn forward_reads_a_container_and_its_port_or_an_app() {
        let read = |line: &str, command: &Command| {
            let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            Wanted::read(&crate::cli::args::parse(command, "ports forward", &words).unwrap())
        };
        assert_eq!(read("shop-web-1:80", &FORWARD).unwrap(), Wanted::Container { name: "shop-web-1".into(), port: Some(80) });
        assert_eq!(read("web", &FORWARD).unwrap(), Wanted::Container { name: "web".into(), port: None });
        assert_eq!(read("--app shop", &UNFORWARD).unwrap(), Wanted::App("shop".into()));
        assert_eq!(read("web:http", &FORWARD).unwrap_err().exit_code(), exit::USAGE);
        assert_eq!(read("web:0", &FORWARD).unwrap_err().exit_code(), exit::USAGE);
        assert!(read("web --app shop", &FORWARD).unwrap_err().message.contains("not both"));
        assert!(read("", &FORWARD).is_err());
        assert_eq!(Wanted::App("shop".into()).params(), json!({ "app": "shop" }));
    }
}
