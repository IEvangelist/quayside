//! `quayside pods`: Podman's pods with their status, containers and ports, or one pod's containers
//! and what they share. Other engines answer with why they have no pods. The app reads them as the
//! Pods page does, with `Backend::pods`, and the ports from each pod's infra container.

use serde_json::{Value, json};

use super::ps;
use crate::cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, names};

pub const COMMAND: Command = Command {
    name: "pods",
    summary: "List Podman's pods and their containers",
    order: 43,
    args: &[Arg::optional("pod", "A pod's name or ID: its containers, ports and what they share")],
    run: Some(run),
    methods: &[Method { name: "pods.list", handler: list }, Method { name: "pods.get", handler: get }],
    examples: &[
        ("quayside pods", "Each pod with its status, containers and ports"),
        ("quayside pods shop", "The pod shop: its containers, ports and what they share"),
        ("quayside pods --json", "The pods as JSON, as the MCP tool list_pods gives them"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    if let Some(pod) = parsed.positional("pod") {
        let answer = ctx.call("pods.get", json!({ "pod": pod.trim() }))?;
        if ctx.json {
            ctx.out.json(&answer);
        } else {
            one(ctx, &answer);
        }
        return Ok(exit::OK);
    }
    let answer = ctx.call("pods.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let pods = answer["pods"].as_array().cloned().unwrap_or_default();
    if pods.is_empty() {
        if ctx.out.tty {
            ctx.out.say("There are no pods. Make one from containers on Quayside's Pods page, or play Kubernetes YAML there.");
        }
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = pods
        .iter()
        .map(|p| {
            let (tone, word) = lamp(p);
            vec![Cell::from(p["name"].as_str().unwrap_or_default()), Cell::lamp(tone, word), Cell::from(containers(p)), Cell::from(ps::ports(p))]
        })
        .collect();
    ctx.out.table(&["NAME", "STATUS", "CONTAINERS", "PORTS"], &rows, Some(1));
    Ok(exit::OK)
}

fn one(ctx: &mut Ctx, p: &Value) {
    let (tone, word) = lamp(p);
    let line = ctx.out.lamp(tone, &format!("{} is {word}", p["name"].as_str().unwrap_or("The pod")));
    ctx.out.say(line);
    let rows: Vec<Vec<Cell>> = yours(p)
        .map(|m| {
            let (tone, word) = ps::lamp(m);
            vec![Cell::from(m["name"].as_str().unwrap_or_default()), Cell::lamp(tone, word)]
        })
        .collect();
    if rows.is_empty() {
        ctx.out.say("It has no containers of its own yet.");
    } else {
        ctx.out.table(&["CONTAINER", "STATE"], &rows, Some(1));
    }
    let ports = ps::ports(p);
    if !ports.is_empty() {
        ctx.out.say(format!("It publishes {ports}."));
    }
    let shared: Vec<&str> = p["shared"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !shared.is_empty() {
        ctx.out.say(format!("Its containers share these namespaces: {}.", shared.join(", ")));
    }
}

/// A pod's containers, without the infra container that holds its namespaces.
fn yours(p: &Value) -> impl Iterator<Item = &Value> {
    p["members"].as_array().into_iter().flatten().filter(|m| m["infra"] != Value::Bool(true))
}

/// A pod's status as a lamp.
pub fn lamp(p: &Value) -> (Tone, &str) {
    match p["status"].as_str().unwrap_or("unknown") {
        "running" => (Tone::Run, "running"),
        "degraded" => (Tone::Warn, "degraded"),
        "paused" => (Tone::Busy, "paused"),
        "dead" | "error" => (Tone::Bad, "failed"),
        "created" => (Tone::Off, "created"),
        "exited" | "stopped" => (Tone::Off, "stopped"),
        other => (Tone::Off, other),
    }
}

/// Its containers by name, and how many run: `web, api (1 of 2 running)`.
pub fn containers(p: &Value) -> String {
    let list: Vec<&Value> = yours(p).collect();
    if list.is_empty() {
        return "none yet".into();
    }
    let running = list.iter().filter(|m| m["state"] == "running").count();
    let names: Vec<&str> = list.iter().filter_map(|m| m["name"].as_str()).collect();
    format!("{} ({running} of {} running)", names.join(", "), list.len())
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (kind, backend) = req.engine().await?;
        let (pods, containers) = tokio::try_join!(backend.pods(), backend.containers())?;
        let pods: Vec<Value> = pods
            .iter()
            .map(|p| {
                let infra = p.infra_id.as_deref().and_then(|id| containers.iter().find(|c| crate::podman::pods::same_id(&c.id, id)));
                let mut value = serde_json::to_value(p).unwrap_or_default();
                value["ports"] = json!(infra.map(|c| c.ports.clone()).unwrap_or_default());
                value
            })
            .collect();
        Ok(json!({ "engine": names::engine_id(kind), "pods": pods }))
    })
}

#[derive(serde::Deserialize)]
struct One {
    pod: String,
}

fn get(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: One = req.params()?;
        let (_, backend) = req.engine().await?;
        Ok(serde_json::to_value(backend.pod(&params.pod).await?).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_pods_status_and_containers_read_plainly() {
        let pod = json!({
            "name": "shop",
            "status": "degraded",
            "members": [
                { "name": "shop-web", "state": "running", "infra": false },
                { "name": "shop-api", "state": "exited", "infra": false },
                { "name": "1c2d3e4f5a6b-infra", "state": "running", "infra": true },
            ],
            "ports": [{ "hostIp": null, "hostPort": 8080, "containerPort": 80, "protocol": "tcp" }],
        });
        assert_eq!(lamp(&pod), (Tone::Warn, "degraded"));
        assert_eq!(containers(&pod), "shop-web, shop-api (1 of 2 running)", "the infra container isn't one of yours");
        assert_eq!(ps::ports(&pod), "localhost:8080->80/tcp");
        assert_eq!(containers(&json!({ "members": [{ "name": "x-infra", "state": "created", "infra": true }] })), "none yet");
        assert_eq!(lamp(&json!({ "status": "exited" })), (Tone::Off, "stopped"));
        assert_eq!(lamp(&json!({ "status": "error" })), (Tone::Bad, "failed"));
    }
}
