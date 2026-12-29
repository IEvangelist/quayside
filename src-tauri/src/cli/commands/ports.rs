//! `quayside ports`: every published port with what answers at it, where it goes and the program
//! holding it, as the Ports page shows them, or everything about one host port. The app reads
//! them with `endpoints::collect` and `endpoints::port_report`, as the MCP tool `list_endpoints`
//! does.

use serde_json::{Value, json};
use tauri::Manager;

use crate::cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names};

pub const COMMAND: Command = Command {
    name: "ports",
    summary: "List published ports, what answers at each and the program holding it",
    order: 45,
    args: &[Arg::optional("port", "A host port: what publishes it, what listens on it, and whether Windows reserved it")],
    run: Some(run),
    methods: &[Method { name: "ports", handler: ports }],
    examples: &[
        ("quayside ports", "Each published port: what answers there, where it goes and which program holds it"),
        ("quayside ports 8080", "Port 8080: what publishes it, what listens on it, and whether it's free"),
        ("quayside ports --json", "The same as JSON, as the MCP tool list_endpoints gives it"),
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
            vec![
                Cell::from(e["address"].as_str().unwrap_or_default()),
                Cell::lamp(tone, status),
                Cell::from(target(e)),
                Cell::from(holder),
                Cell::from(engine(e)),
            ]
        })
        .collect();
    ctx.out.table(&["ADDRESS", "STATUS", "GOES TO", "HELD BY", "ENGINE"], &rows, Some(1));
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
}
