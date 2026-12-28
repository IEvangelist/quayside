//! `quayside ps`: the containers on the engine Quayside uses, running ones unless `--all`.

use serde_json::{Value, json};

use crate::cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit};

pub const COMMAND: Command = Command {
    name: "ps",
    summary: "List containers",
    order: 40,
    args: &[Arg::flag("all", Some('a'), "Show stopped containers too"), Arg::flag("quiet", Some('q'), "Print only container IDs")],
    run: Some(run),
    methods: &[Method { name: "containers.list", handler: list }, Method { name: "containers.names", handler: names }],
    examples: &[
        ("quayside ps", "The running containers, with their ports"),
        ("quayside ps --all", "Every container, stopped ones too"),
        ("quayside ps --json", "The running containers as JSON"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("containers.list", json!({}))?;
    let mut list: Vec<Value> = answer.as_array().cloned().unwrap_or_default();
    if !parsed.flag("all") {
        list.retain(|c| c["state"] == "running");
    }
    list.sort_by_key(|c| (c["state"] != "running", c["name"].as_str().unwrap_or_default().to_ascii_lowercase()));
    if ctx.json {
        ctx.out.json(&Value::Array(list));
        return Ok(exit::OK);
    }
    if parsed.flag("quiet") {
        for c in &list {
            ctx.out.say(c["id"].as_str().unwrap_or_default().chars().take(12).collect::<String>());
        }
        return Ok(exit::OK);
    }
    if list.is_empty() {
        if ctx.out.tty {
            ctx.out.say(if parsed.flag("all") { "There are no containers." } else { "No containers are running. quayside ps --all shows stopped ones too." });
        }
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = list
        .iter()
        .map(|c| {
            let (tone, word) = lamp(c);
            vec![
                Cell::from(c["name"].as_str().unwrap_or_default()),
                Cell::from(c["image"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(c["status"].as_str().unwrap_or_default()),
                Cell::from(ports(c)),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "IMAGE", "STATE", "STATUS", "PORTS"], &rows, Some(1));
    Ok(exit::OK)
}

/// A container's state as a lamp, health first for a running one.
pub fn lamp(c: &Value) -> (Tone, &str) {
    let state = c["state"].as_str().unwrap_or("unknown");
    match (state, c["health"].as_str()) {
        ("running", Some("healthy")) => (Tone::Ok, "healthy"),
        ("running", Some("unhealthy")) => (Tone::Warn, "unhealthy"),
        ("running", Some("starting")) => (Tone::Busy, "starting"),
        ("running", _) => (Tone::Run, "running"),
        ("paused" | "restarting" | "removing", _) => (Tone::Busy, state),
        ("dead", _) => (Tone::Bad, "dead"),
        _ => (Tone::Off, state),
    }
}

/// Published ports as `localhost:8080->80/tcp`, once each though the engine lists IPv4 and IPv6.
pub fn ports(c: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    for p in c["ports"].as_array().into_iter().flatten() {
        let Some(container) = p["containerPort"].as_u64() else { continue };
        let protocol = p["protocol"].as_str().unwrap_or("tcp");
        let text = match p["hostPort"].as_u64() {
            Some(host) => {
                let ip = p["hostIp"].as_str().filter(|ip| !matches!(*ip, "" | "0.0.0.0" | "::" | "[::]")).unwrap_or("localhost");
                format!("{ip}:{host}->{container}/{protocol}")
            }
            None => format!("{container}/{protocol}"),
        };
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out.join(", ")
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (_, backend) = req.engine().await?;
        Ok(serde_json::to_value(backend.containers().await?).unwrap_or_default())
    })
}

/// Container names and images for shell completion. It never picks an engine: with none in use,
/// there's nothing to complete.
fn names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let containers = req.state().backend_for(active.kind)?.containers().await?;
        Ok(containers.iter().map(|c| json!([c.name, c.image])).collect())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn ports_read_as_addresses_once_each() {
        let web = json!({ "ports": [
            { "hostIp": "0.0.0.0", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" },
            { "hostIp": "::", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" },
            { "hostIp": "127.0.0.1", "hostPort": 5432, "containerPort": 5432, "protocol": "tcp" },
            { "hostIp": null, "hostPort": null, "containerPort": 9090, "protocol": "udp" },
        ] });
        assert_eq!(ports(&web), "localhost:8080->80/tcp, 127.0.0.1:5432->5432/tcp, 9090/udp");
        assert_eq!(ports(&json!({ "ports": [] })), "");
    }

    #[test]
    fn health_shows_ahead_of_running() {
        assert_eq!(lamp(&json!({ "state": "running", "health": "unhealthy" })), (Tone::Warn, "unhealthy"));
        assert_eq!(lamp(&json!({ "state": "running", "health": null })), (Tone::Run, "running"));
        assert_eq!(lamp(&json!({ "state": "exited" })), (Tone::Off, "exited"));
        assert_eq!(lamp(&json!({ "state": "dead" })), (Tone::Bad, "dead"));
    }
}
