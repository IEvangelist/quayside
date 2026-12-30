//! `quayside cluster`: Quayside's own Kubernetes cluster, as Settings > Kubernetes runs it
//! (src-tauri/src/kube/cluster.rs). It says where the cluster runs and how kubectl reaches it, or
//! why it can't start when something outside Quayside took part of it away, lists the k3s versions
//! it can run, and sets it up, starts, stops, upgrades, resets and removes it. Starting makes the
//! network of a cluster in containers again when a prune took it. Setting up, upgrading, resetting
//! and removing say what happens and ask first, unless given `--yes`. Each change runs as a job in
//! Quayside's Activity, which Ctrl+C in the terminal stops.

use std::{collections::BTreeMap, sync::Mutex};

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{
    Manager,
    ipc::{Channel, InvokeResponseBody},
};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Out, Parsed, Request, Tone, args, exit, names},
    engine::{
        model::{EngineKind, Support},
        reset::ResetLevel,
    },
    kube::{
        cluster::{self, ClusterKind, Runtime, SetupEvent, SetupRequest},
        k3d::PortMap,
        versions::{self, SupportStatus},
    },
    locks::LockExt,
    state::AppState,
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "cluster",
    summary: "Quayside's Kubernetes cluster: whether it runs, and setting it up, upgrading or removing it",
    order: 48,
    default: Some("status"),
    subcommands: &[STATUS, VERSIONS, SETUP, START, STOP, UPGRADE, RESET, REMOVE, LOAD],
    ..Command::EMPTY
};

const STATUS: Command = Command {
    name: "status",
    summary: "Where the cluster runs, its state, its k3s version and how kubectl reaches it",
    run: Some(status_run),
    methods: &[Method { name: "cluster.status", handler: status }],
    examples: &[("quayside cluster", "Whether the cluster runs, on which k3s, and its kubectl context")],
    ..Command::EMPTY
};

const VERSIONS: Command = Command {
    name: "versions",
    summary: "The k3s versions the cluster can run, and how long upstream patches each",
    run: Some(versions_run),
    methods: &[Method { name: "cluster.versionNames", handler: version_names }],
    examples: &[("quayside cluster versions", "Each version with its Kubernetes, and whether upstream still patches it")],
    ..Command::EMPTY
};

const SETUP: Command = Command {
    name: "setup",
    summary: "Set the cluster up: say what it makes, ask, then make it",
    args: &[
        Arg::value("in", None, "<where>", "containers: k3s in containers on the engine in use, with k3d; wsl: a WSL distro of its own, on Windows")
            .complete(Complete::Choices(&["containers", "wsl"])),
        Arg::value("version", None, "<version>", "The k3s version, like v1.36.8+k3s1 or 1.36; the newest supported one otherwise")
            .complete(Complete::App("cluster.versionNames")),
        Arg::value("agents", None, "<n>", "Agent nodes beside the server, from 0 to 2, in containers only"),
        Arg::value("ports", None, "<host:port,...>", "Ports on 127.0.0.1 for LoadBalancer Services, in containers only, like 8080:80,8443:443"),
        Arg::value("location", None, "<folder>", "The folder for a WSL distro's disk; Quayside's data folder otherwise"),
        Arg::flag("no-metrics", None, "Don't run metrics-server, which gives nodes and pods their CPU and memory readings"),
        Arg::flag("no-context", None, "Don't add the quayside context to your kubeconfig"),
        Arg::flag("yes", Some('y'), "Set it up without asking"),
    ],
    run: Some(setup_run),
    methods: &[Method { name: "cluster.plan", handler: plan }, Method { name: "cluster.setup", handler: setup }],
    examples: &[
        ("quayside cluster setup", "Say what it makes on the engine in use, ask, then set it up with metrics-server and the quayside context"),
        (
            "quayside cluster setup --agents 1 --ports 8080:80 -y",
            "A server and an agent, with 127.0.0.1:8080 going to port 80 of a LoadBalancer Service, without asking",
        ),
    ],
    ..Command::EMPTY
};

const START: Command = Command {
    name: "start",
    summary: "Start the cluster, making its network again when a prune took it",
    run: Some(start_run),
    methods: &[Method { name: "cluster.start", handler: start }],
    ..Command::EMPTY
};

const STOP: Command = Command {
    name: "stop",
    summary: "Stop the cluster; its workloads and data stay",
    run: Some(stop_run),
    methods: &[Method { name: "cluster.stop", handler: stop }],
    ..Command::EMPTY
};

const UPGRADE: Command = Command {
    name: "upgrade",
    summary: "Move the cluster to a newer k3s version, keeping its workloads and data",
    args: &[
        Arg::optional("version", "The version to move to, like v1.37.4+k3s1 or 1.37; the newest it can otherwise")
            .complete(Complete::App("cluster.versionNames")),
        Arg::flag("yes", Some('y'), "Upgrade without asking"),
    ],
    run: Some(upgrade_run),
    methods: &[Method { name: "cluster.upgrade", handler: upgrade }],
    examples: &[("quayside cluster upgrade", "Say which version it moves to, ask, then upgrade")],
    ..Command::EMPTY
};

const RESET: Command = Command {
    name: "reset",
    summary: "Restart the cluster's system, or delete everything in it",
    args: &[
        Arg::flag("everything", None, "Delete every workload, Service and other object, persistent volumes and loaded images too"),
        Arg::flag("yes", Some('y'), "Go ahead without asking"),
    ],
    run: Some(reset_run),
    methods: &[Method { name: "cluster.reset", handler: reset }],
    examples: &[
        ("quayside cluster reset", "Restart k3s and its system pods; workloads and data stay"),
        ("quayside cluster reset --everything -y", "Empty the cluster without asking"),
    ],
    ..Command::EMPTY
};

const REMOVE: Command = Command {
    name: "remove",
    summary: "Delete the cluster with everything in it, and its quayside context",
    args: &[Arg::flag("yes", Some('y'), "Remove it without asking")],
    run: Some(remove_run),
    methods: &[Method { name: "cluster.remove", handler: remove }],
    ..Command::EMPTY
};

const LOAD: Command = Command {
    name: "load",
    summary: "Copy an image from the engine in use into the cluster, so pods run it without a registry",
    args: &[Arg::positional("image", "The image as the engine names it, like web:dev")],
    run: Some(load_run),
    methods: &[Method { name: "cluster.load", handler: load }],
    examples: &[("quayside cluster load web:dev", "Copy web:dev in; a pod with imagePullPolicy: IfNotPresent then runs it")],
    ..Command::EMPTY
};

// ───────────── In the terminal ─────────────

/// The cluster as the app reports it, when it's set up.
fn set_up(ctx: &mut Ctx) -> Result<Value, Failure> {
    let s = ctx.call("cluster.status", json!({}))?;
    if let Some(distro) = s["damage"]["distro"].as_str().filter(|_| s["damage"]["kind"] == "unregistered") {
        return Err(Failure::not_found(format!("Quayside's cluster can't start: its WSL distro, {distro}, was removed outside Quayside."))
            .with_hint("Set it up again with quayside cluster setup."));
    }
    if s["state"] == "notInstalled" {
        return Err(Failure::not_found("Quayside's cluster isn't set up.").with_hint("Set it up with quayside cluster setup."));
    }
    Ok(s)
}

/// Why a cluster that's set up can't start as it is, and the command that brings it back.
fn damage_line(damage: &Value) -> Option<String> {
    match damage["kind"].as_str()? {
        "network" => Some(format!(
            "Its network, {}, was removed, so it can't start as it is. quayside cluster start makes it again as k3d made it, then starts it.",
            damage["network"].as_str().unwrap_or("k3d-quayside")
        )),
        "parts" => {
            let names = |key: &str| damage[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
            Some(format!(
                "It can't start: {}. quayside cluster reset --everything makes it again, empty.",
                crate::kube::cluster::gone(&names("containers"), &names("volumes"))
            ))
        }
        _ => None,
    }
}

fn engine_name(engine: &Value) -> &'static str {
    serde_json::from_value::<EngineKind>(engine.clone()).map_or("the engine", |kind| kind.display_name())
}

/// Where a cluster of `kind` runs: in containers on Docker Engine, or in a WSL distro of its own.
fn place(kind: &Value, engine: &Value) -> String {
    match kind.as_str() {
        Some("wsl") => "in a WSL distro of its own".into(),
        _ => format!("in containers on {}", engine_name(engine)),
    }
}

fn nodes(agents: u64) -> String {
    match agents {
        0 => "1 server".into(),
        1 => "1 server and 1 agent".into(),
        n => format!("1 server and {n} agents"),
    }
}

fn support_word(status: SupportStatus) -> &'static str {
    match status {
        SupportStatus::Supported => "supported",
        SupportStatus::EndsSoon => "ends soon",
        SupportStatus::EndOfLife => "end of life",
    }
}

/// What `quayside cluster` prints: the state, which carries the lamp, then the version, the nodes
/// and how to reach them.
fn describe(s: &Value) -> (Tone, Vec<String>) {
    if s["state"] == "notInstalled" {
        if let Some(distro) = s["damage"]["distro"].as_str().filter(|_| s["damage"]["kind"] == "unregistered") {
            return (
                Tone::Bad,
                vec![format!(
                    "Quayside's cluster can't start: its WSL distro, {distro}, was removed outside Quayside, and what the cluster stored with it. Set it up again: quayside cluster setup"
                )],
            );
        }
        let ways: Vec<String> =
            s["runtimes"].as_array().into_iter().flatten().filter(|r| r["support"] == "available").map(|r| place(&r["kind"], &r["engine"])).collect();
        if ways.is_empty() {
            let why = s["reason"].as_str().unwrap_or("Nothing here can run it.");
            return (Tone::Off, vec![format!("Quayside's cluster can't run here. {why}")]);
        }
        let ways: Vec<&str> = ways.iter().map(String::as_str).collect();
        return (Tone::Off, vec![format!("Quayside's cluster isn't set up. It can run {}: quayside cluster setup", args::list_or(&ways))]);
    }
    let damage = damage_line(&s["damage"]);
    let (tone, state) = match s["state"].as_str() {
        _ if s["damage"]["kind"] == "parts" => (Tone::Bad, "can't start"),
        Some("running") => (Tone::Run, "is running"),
        Some("starting") => (Tone::Busy, "is starting"),
        Some("failed") => (Tone::Bad, "failed to start"),
        _ => (Tone::Off, "is stopped"),
    };
    let mut lines = vec![format!("Quayside's cluster {state}, {}.", place(&s["kind"], &s["engine"]))];
    let support = match s["versionStatus"].as_str() {
        Some("endsSoon") => "upstream support for it ends soon",
        Some("endOfLife") => "upstream no longer patches it",
        _ => "supported upstream",
    };
    let mut version = format!("k3s {}, {support}.", s["version"].as_str().unwrap_or_default());
    if let Some(newest) = s["upgrades"][0].as_str() {
        version.push_str(&format!(" {newest} is out: quayside cluster upgrade"));
    }
    lines.push(version);
    let nodes = if s["kind"] == "k3d" { nodes(s["agents"].as_u64().unwrap_or(0)) } else { "1 node".into() };
    let context = if s["inKubeconfig"] == true { "kubectl context quayside" } else { "not in your kubeconfig" };
    let metrics = if s["metrics"] == true { "metrics-server on" } else { "metrics-server off" };
    lines.push(format!("{nodes} · API server on 127.0.0.1:{} · {context} · {metrics}", s["port"]));
    let ports: Vec<String> = s["ports"].as_array().into_iter().flatten().map(|p| format!("127.0.0.1:{} -> {}", p["host"], p["cluster"])).collect();
    if !ports.is_empty() {
        lines.push(format!("LoadBalancer ports: {}", ports.join(", ")));
    }
    if let Some(damage) = damage {
        lines.push(damage);
    } else if let Some(error) = s["error"].as_str() {
        lines.push(format!("Last error: {error}"));
    }
    (tone, lines)
}

fn status_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let s = ctx.call("cluster.status", json!({}))?;
    if ctx.json {
        ctx.out.json(&s);
    } else {
        let (tone, lines) = describe(&s);
        for (i, line) in lines.iter().enumerate() {
            let line = if i == 0 { ctx.out.lamp(tone, line) } else { line.clone() };
            ctx.out.say(line);
        }
    }
    let unsupported = s["state"] == "notInstalled" && s["support"] == "unsupported";
    Ok(if unsupported { exit::UNSUPPORTED } else { exit::OK })
}

/// The table is part of this binary, so it's read without Quayside running.
fn versions_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let table = versions::table(versions::today());
    if ctx.json {
        ctx.out.json(&serde_json::to_value(&table).unwrap_or_default());
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = table
        .iter()
        .map(|v| {
            let tone = match v.status {
                SupportStatus::Supported => Tone::Ok,
                SupportStatus::EndsSoon => Tone::Warn,
                SupportStatus::EndOfLife => Tone::Bad,
            };
            vec![
                Cell::from(if v.default { format!("{} (default)", v.version) } else { v.version.to_string() }),
                Cell::from(v.kubernetes.as_str()),
                Cell::lamp(tone, support_word(v.status)),
                Cell::from(v.end_of_life.as_deref().unwrap_or_default()),
            ]
        })
        .collect();
    ctx.out.table(&["VERSION", "KUBERNETES", "UPSTREAM", "PATCHED UNTIL"], &rows, None);
    Ok(exit::OK)
}

/// The release a person means: its whole name, or a Kubernetes version or minor version such as
/// 1.36.8 or 1.36, which picks the newest release of it.
fn release_named(word: &str) -> Result<&'static str, Failure> {
    let wanted = word.trim().trim_start_matches('v');
    if let Some(exact) = versions::RELEASES.iter().find(|r| r.version.trim_start_matches('v') == wanted) {
        return Ok(exact.version);
    }
    let kubernetes = |version: &str| version.trim_start_matches('v').split('+').next().unwrap_or_default().to_string();
    let newest = versions::RELEASES
        .iter()
        .filter(|r| !wanted.is_empty() && (kubernetes(r.version) == wanted || kubernetes(r.version).starts_with(&format!("{wanted}."))))
        .max_by_key(|r| versions::parse(r.version));
    newest.map(|r| r.version).ok_or_else(|| {
        let shown: String = word.chars().filter(|c| !c.is_control()).take(40).collect();
        Failure::usage(format!("Quayside's cluster can't run k3s {shown}.")).with_hint("Run quayside cluster versions to see the versions it can.")
    })
}

/// `--ports 8080:80,8443:443`: each a port on 127.0.0.1, then the LoadBalancer Service port it reaches.
fn ports_named(text: &str) -> Result<Vec<PortMap>, Failure> {
    let shown: String = text.chars().filter(|c| !c.is_control()).take(60).collect();
    let bad = || Failure::usage(format!("--ports takes pairs of ports, like 8080:80,8443:443, not {shown}."));
    let port = |p: &str| p.trim().parse::<u16>().ok().filter(|n| *n > 0);
    text.split(',')
        .filter(|pair| !pair.trim().is_empty())
        .map(|pair| {
            let (host, cluster) = pair.split_once(':').ok_or_else(bad)?;
            Ok(PortMap { host: port(host).ok_or_else(bad)?, cluster: port(cluster).ok_or_else(bad)? })
        })
        .collect()
}

/// A job's line, as it arrives, when the output is text.
fn tell_line(out: &mut Out, note: &Value, json: bool) {
    if let Some(line) = note["line"].as_str().filter(|_| !json) {
        out.tell(line);
    }
}

fn setup_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let place_given = parsed.value("in");
    let agents = parsed.value("agents").map(|_| parsed.number("agents", 0, 2)).transpose()?;
    let ports = parsed.value("ports").map(ports_named).transpose()?;
    if place_given == Some("wsl") && (agents.is_some_and(|a| a > 0) || ports.as_ref().is_some_and(|p| !p.is_empty())) {
        return Err(Failure::usage("A cluster in a WSL distro has one node and no load balancer, so --agents and --ports go with --in containers."));
    }
    if place_given == Some("containers") && parsed.value("location").is_some() {
        return Err(Failure::usage("--location is for a cluster in a WSL distro. One in containers keeps its data in volumes."));
    }
    let version = parsed.value("version").map(release_named).transpose()?;
    let wanted = json!({
        "kind": place_given.map(|w| if w == "wsl" { "wsl" } else { "k3d" }),
        "version": version,
        "agents": agents,
        "ports": ports,
        "location": parsed.value("location"),
        "metrics": !parsed.flag("no-metrics"),
        "addContext": if parsed.flag("no-context") { json!(false) } else { Value::Null },
    });
    let plan = ctx.call("cluster.plan", wanted)?;
    let problems: Vec<&str> = plan["problems"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !problems.is_empty() {
        return Err(Failure::failed(problems.join(" ")));
    }
    let request = plan["request"].clone();
    if !ctx.json {
        let version = request["version"].as_str().unwrap_or_default();
        ctx.out.tell(format!("Setting up Quayside's cluster {}, on k3s {version}:", place(&request["kind"], &plan["engine"])));
        for line in plan["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            ctx.out.tell(format!("  {line}"));
        }
    }
    if !parsed.flag("yes") && !ctx.confirm("Set it up?", "--yes")? {
        return Err(Failure::declined("Nothing was set up."));
    }
    let json = ctx.json;
    let s = ctx.follow("cluster.setup", request, |out, note| tell_line(out, &note, json))?;
    if json {
        ctx.out.json(&s);
        return Ok(exit::OK);
    }
    let line = ctx.out.lamp(
        Tone::Run,
        &format!("Quayside's cluster is running {}, with its API server on https://127.0.0.1:{}.", place(&s["kind"], &s["engine"]), s["port"]),
    );
    ctx.out.say(line);
    if s["inKubeconfig"] == true {
        ctx.out.say("kubectl reaches it as the quayside context: kubectl --context quayside get nodes");
    }
    Ok(exit::OK)
}

fn start_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let before = set_up(ctx)?;
    if before["damage"]["kind"] == "parts" {
        return Err(Failure::failed(damage_line(&before["damage"]).unwrap_or_else(|| "Parts of Quayside's cluster are gone, so it can't start.".into())));
    }
    let s = if before["state"] == "running" {
        before
    } else {
        let json = ctx.json;
        ctx.follow("cluster.start", json!({}), |out, note| tell_line(out, &note, json))?
    };
    if ctx.json {
        ctx.out.json(&s);
    } else {
        let line = ctx.out.lamp(Tone::Run, &format!("Quayside's cluster is running, {}.", place(&s["kind"], &s["engine"])));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn stop_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    set_up(ctx)?;
    let s = ctx.call("cluster.stop", json!({}))?;
    if ctx.json {
        ctx.out.json(&s);
    } else {
        ctx.out.say("Stopped Quayside's cluster. Its workloads and data stay, and quayside cluster start starts it again.");
    }
    Ok(exit::OK)
}

fn upgrade_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let s = set_up(ctx)?;
    let from = s["version"].as_str().unwrap_or_default().to_string();
    let upgrades: Vec<&str> = s["upgrades"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let to = match parsed.positional("version") {
        Some(word) => {
            let to = release_named(word)?;
            if !upgrades.contains(&to) {
                let failure = Failure::usage(format!("Quayside's cluster can't move from k3s {from} to {to}."));
                return Err(match upgrades.as_slice() {
                    [] => failure.with_hint(format!("{from} is the newest version Quayside knows.")),
                    list => failure.with_hint(format!("It can move to {}.", args::list_or(list))),
                });
            }
            to.to_string()
        }
        None => match upgrades.first() {
            Some(newest) => newest.to_string(),
            None => {
                if ctx.json {
                    ctx.out.json(&s);
                } else {
                    ctx.out.say(format!("Quayside's cluster runs k3s {from}, the newest version Quayside knows."));
                }
                return Ok(exit::OK);
            }
        },
    };
    if !ctx.json {
        let how = if s["kind"] == "wsl" {
            format!("Quayside downloads k3s {to}, checked against its pinned checksum, and starts the cluster again on it.")
        } else {
            format!("Quayside makes its containers again on k3s {to}, on the same volumes.")
        };
        ctx.out.tell(format!(
            "Upgrading Quayside's cluster from k3s {from} to {to}. {how} Workloads and data stay, and the cluster is away while it starts again."
        ));
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Upgrade to {to}?"), "--yes")? {
        return Err(Failure::declined("Nothing was upgraded."));
    }
    let json = ctx.json;
    let after = ctx.follow("cluster.upgrade", json!({ "version": to }), |out, note| tell_line(out, &note, json))?;
    if json {
        ctx.out.json(&after);
    } else {
        let line = ctx.out.lamp(Tone::Run, &format!("Quayside's cluster runs k3s {to}."));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn reset_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let s = set_up(ctx)?;
    let everything = parsed.flag("everything");
    let k3d = s["kind"] == "k3d";
    if !ctx.json {
        if everything {
            ctx.out.tell("Quayside deletes everything in the cluster, and it can't be brought back: every workload, Service and other object, persistent volumes and their data, and images loaded into it.");
            ctx.out.tell(if k3d {
                let metrics = if s["metrics"] == true { ", with metrics-server" } else { "" };
                format!("It then makes the cluster again on k3s {}, empty{metrics}.", s["version"].as_str().unwrap_or_default())
            } else {
                "k3s itself stays and starts again empty.".to_string()
            });
        } else {
            let restart = if k3d {
                format!("Its containers on {} stop and start again.", engine_name(&s["engine"]))
            } else {
                "The quayside-k3s WSL distro stops, and k3s starts again in it.".to_string()
            };
            ctx.out.tell(format!(
                "Resetting the cluster's system: {restart} Pods stop and start again with it. Workloads, volumes and images loaded into the cluster stay."
            ));
        }
    }
    let question = if everything { "Delete everything in Quayside's cluster?" } else { "Reset the cluster's system?" };
    if !parsed.flag("yes") && !ctx.confirm(question, "--yes")? {
        return Err(Failure::declined("Nothing was reset."));
    }
    let level = if everything { "everything" } else { "system" };
    let json = ctx.json;
    let after = ctx.follow("cluster.reset", json!({ "level": level }), |out, note| tell_line(out, &note, json))?;
    if json {
        ctx.out.json(&after);
    } else if everything {
        ctx.out.say("Deleted everything in Quayside's cluster. It's running, empty.");
    } else {
        ctx.out.say("Reset Quayside's cluster. It's running.");
    }
    Ok(exit::OK)
}

fn remove_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let s = set_up(ctx)?;
    if !ctx.json {
        ctx.out.tell(if s["kind"] == "k3d" {
            format!(
                "Quayside deletes the cluster's containers on {} and their volumes, with everything the cluster stores, and takes the quayside context out of your kubeconfig.",
                engine_name(&s["engine"])
            )
        } else {
            let disk = s["diskBytes"].as_u64().map(|b| format!(" ({})", names::size(b))).unwrap_or_default();
            format!("Quayside deletes the quayside-k3s distro and its disk{disk}, and takes the quayside context out of your kubeconfig.")
        });
    }
    if !parsed.flag("yes") && !ctx.confirm("Remove Quayside's cluster?", "--yes")? {
        return Err(Failure::declined("Nothing was removed."));
    }
    let after = ctx.call("cluster.remove", json!({}))?;
    if ctx.json {
        ctx.out.json(&after);
    } else {
        ctx.out.say("Removed Quayside's cluster.");
    }
    Ok(exit::OK)
}

fn load_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let image = parsed.required("image").trim().to_string();
    set_up(ctx)?;
    let json = ctx.json;
    ctx.follow("cluster.load", json!({ "image": image }), |out, note| tell_line(out, &note, json))?;
    if json {
        ctx.out.json(&json!({ "image": image, "loaded": true }));
    } else {
        let line = ctx.out.lamp(Tone::Ok, &format!("{image} is in Quayside's cluster. A pod runs it with imagePullPolicy: IfNotPresent or Never."));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

// ───────────── In the app ─────────────

/// Picks the engine the way the window does when it hasn't yet, as when the command line has just
/// started Quayside: a cluster in containers runs on it. A cluster in a WSL distro needs no engine,
/// so not having one isn't a failure here.
async fn pick_engine(req: &Request) {
    let _ = req.engine().await;
}

/// An id for the job Activity shows, and a task that stops the job when the terminal hangs up, as
/// Ctrl+C does, the way Cancel in Activity would. Abort the task once the job ends.
fn job(req: &Request, what: &str) -> (String, tauri::async_runtime::JoinHandle<()>) {
    let id = format!("cli-cluster-{what}-{:016x}", crate::telemetry::random_u64());
    let (app, cancel, job) = (req.app.clone(), req.cancel.clone(), id.clone());
    let hang_up = tauri::async_runtime::spawn(async move {
        cancel.cancelled().await;
        app.state::<AppState>().cancel_job(&job);
    });
    (id, hang_up)
}

/// Passes what a job prints on to the terminal, line by line.
fn lines(req: &Request) -> Channel<String> {
    let notes = req.notes.clone();
    Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body
            && let Ok(line) = serde_json::from_str::<String>(&text)
        {
            notes.send(json!({ "line": line }));
        }
        Ok(())
    })
}

/// Passes a setup's or an upgrade's steps on to the terminal: each as it starts, and how it ended.
fn steps(req: &Request) -> Channel<SetupEvent> {
    let notes = req.notes.clone();
    let titles = Mutex::new(BTreeMap::new());
    Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body
            && let Ok(event) = serde_json::from_str::<Value>(&text)
            && let Some(line) = step_line(&mut titles.lock_safe(), &event)
        {
            notes.send(json!({ "line": line }));
        }
        Ok(())
    })
}

/// A line for a step that starts or ends, from the events the setup dialog in Settings shows.
fn step_line(titles: &mut BTreeMap<String, String>, event: &Value) -> Option<String> {
    match event["kind"].as_str()? {
        "steps" => {
            for step in event["steps"].as_array()? {
                if let (Some(id), Some(title)) = (step["id"].as_str(), step["title"].as_str()) {
                    titles.insert(id.to_string(), title.to_string());
                }
            }
            None
        }
        "step" => {
            let id = event["id"].as_str()?;
            let title = titles.get(id).map_or(id, String::as_str);
            let time = event["elapsedMs"].as_u64().map(|ms| format!(" ({:.1} s)", ms as f64 / 1000.0)).unwrap_or_default();
            let summary = event["summary"].as_str();
            match event["status"].as_str()? {
                "running" => Some(format!("{title}…")),
                "done" => Some(format!("  {}{time}", summary.unwrap_or("Done"))),
                "warn" => Some(format!("  Warning: {}{time}", summary.unwrap_or("it didn't finish"))),
                "skipped" => Some(format!("  Skipped{}", summary.map(|s| format!(": {s}")).unwrap_or_default())),
                "failed" => Some(format!("  Failed{time}")),
                _ => None,
            }
        }
        _ => None,
    }
}

fn status(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        pick_engine(&req).await;
        let s = cluster::kube_cluster_status(req.state(), Caller::current()).await?;
        Ok(serde_json::to_value(s).unwrap_or_default())
    })
}

fn version_names(_: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        Ok(versions::table(versions::today())
            .into_iter()
            .map(|v| json!([v.version, format!("Kubernetes {}, {}", v.kubernetes, support_word(v.status))]))
            .collect())
    })
}

/// What `quayside cluster setup` asks for. What it leaves out is filled in as the setup dialog in
/// Settings fills it in.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wanted {
    kind: Option<ClusterKind>,
    version: Option<String>,
    agents: Option<u8>,
    ports: Option<Vec<PortMap>>,
    location: Option<String>,
    #[serde(default = "yes")]
    metrics: bool,
    add_context: Option<bool>,
}

fn yes() -> bool {
    true
}

/// How the setup dialog picks where the cluster runs: in containers when the engine can run them,
/// or else the first way that can.
fn preferred(runtimes: &[Runtime]) -> ClusterKind {
    let can = |r: &&Runtime| r.support == Support::Available;
    let way = runtimes.iter().filter(can).find(|r| r.kind == ClusterKind::K3d).or_else(|| runtimes.iter().find(can)).or(runtimes.first());
    way.map_or(ClusterKind::K3d, |r| r.kind)
}

fn plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let wanted: Wanted = req.params()?;
        pick_engine(&req).await;
        let status = cluster::kube_cluster_status(req.state(), Caller::current()).await?;
        let kind = wanted.kind.unwrap_or_else(|| preferred(&status.runtimes));
        match status.runtimes.iter().find(|r| r.kind == kind).map(|r| &r.support) {
            Some(Support::Available) => {}
            Some(Support::Unsupported { reason }) => return Err(Failure::unsupported(reason.clone())),
            None => return Err(Failure::unsupported("A cluster in a WSL distro needs Windows.").with_hint("Leave out --in to set it up in containers.")),
        }
        let request = SetupRequest {
            kind,
            version: wanted.version.unwrap_or_else(|| versions::default_version().to_string()),
            metrics: wanted.metrics,
            add_context: wanted.add_context.unwrap_or(status.add_context),
            location: wanted.location,
            agents: wanted.agents.unwrap_or(0),
            ports: wanted.ports.unwrap_or_default(),
        };
        let planned = cluster::kube_cluster_plan(req.state(), request.clone(), Caller::current()).await?;
        let engine = req.state().active().map(|a| a.kind);
        Ok(json!({
            "request": request,
            "engine": engine,
            "lines": planned.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            "problems": planned.problems,
        }))
    })
}

fn setup(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let request: SetupRequest = req.params()?;
        pick_engine(&req).await;
        let (id, hang_up) = job(&req, "setup");
        let done = cluster::kube_cluster_setup(req.state(), request, id, steps(&req), Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(done?).unwrap_or_default())
    })
}

fn start(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        pick_engine(&req).await;
        let (id, hang_up) = job(&req, "start");
        let done = cluster::kube_cluster_start(req.state(), id, lines(&req), Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(done?).unwrap_or_default())
    })
}

fn stop(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        pick_engine(&req).await;
        Ok(serde_json::to_value(cluster::kube_cluster_stop(req.state(), Caller::current()).await?).unwrap_or_default())
    })
}

#[derive(Deserialize)]
struct UpgradeParams {
    version: String,
}

fn upgrade(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: UpgradeParams = req.params()?;
        pick_engine(&req).await;
        let (id, hang_up) = job(&req, "upgrade");
        let done = cluster::kube_cluster_upgrade(req.state(), params.version, id, steps(&req), Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(done?).unwrap_or_default())
    })
}

#[derive(Deserialize)]
struct ResetParams {
    level: ResetLevel,
}

fn reset(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: ResetParams = req.params()?;
        pick_engine(&req).await;
        let (id, hang_up) = job(&req, "reset");
        let done = cluster::kube_cluster_reset(req.state(), Some(params.level), id, lines(&req), Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(done?).unwrap_or_default())
    })
}

fn remove(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        pick_engine(&req).await;
        Ok(serde_json::to_value(cluster::kube_cluster_remove(req.state(), Caller::current()).await?).unwrap_or_default())
    })
}

#[derive(Deserialize)]
struct LoadParams {
    image: String,
}

fn load(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: LoadParams = req.params()?;
        let (kind, _) = req.engine().await?;
        let (id, hang_up) = job(&req, "load");
        let done = cluster::kube_cluster_load_image(req.state(), kind, params.image.clone(), id, lines(&req), Caller::current()).await;
        hang_up.abort();
        done?;
        Ok(json!({ "image": params.image, "loaded": true }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_named_whole_or_by_their_kubernetes_version() {
        let newest_136 = versions::RELEASES
            .iter()
            .filter(|r| r.version.starts_with("v1.36."))
            .max_by_key(|r| versions::parse(r.version))
            .expect("the table has 1.36")
            .version;
        assert_eq!(release_named(newest_136).unwrap(), newest_136);
        assert_eq!(release_named(newest_136.trim_start_matches('v')).unwrap(), newest_136);
        assert_eq!(release_named("1.36").unwrap(), newest_136, "a minor version picks its newest release");
        assert_eq!(release_named(newest_136.trim_start_matches('v').split('+').next().unwrap()).unwrap(), newest_136);
        let unknown = release_named("1.3").unwrap_err();
        assert_eq!((unknown.exit_code(), unknown.hint.as_deref()), (exit::USAGE, Some("Run quayside cluster versions to see the versions it can.")));
        assert!(release_named("").is_err());
    }

    #[test]
    fn ports_read_as_pairs_on_this_computer() {
        let ports = ports_named("8080:80, 8443:443").unwrap();
        assert_eq!(ports, [PortMap { host: 8080, cluster: 80 }, PortMap { host: 8443, cluster: 443 }]);
        for bad in ["8080", "8080:http", "0:80", "70000:80"] {
            let failure = ports_named(bad).unwrap_err();
            assert_eq!(failure.exit_code(), exit::USAGE, "{bad}");
            assert!(failure.message.contains("like 8080:80,8443:443"), "{bad}: {}", failure.message);
        }
    }

    #[test]
    fn steps_read_as_lines_when_they_start_and_end() {
        let mut titles = BTreeMap::new();
        let plan = json!({ "kind": "steps", "steps": [{ "id": "create", "title": "Create 1 server and 1 agent on k3s v1.36.8+k3s1" }] });
        assert_eq!(step_line(&mut titles, &plan), None);
        let step = |status: &str, summary: Value, ms: Value| json!({ "kind": "step", "id": "create", "status": status, "summary": summary, "elapsedMs": ms });
        assert_eq!(step_line(&mut titles, &step("running", Value::Null, Value::Null)).as_deref(), Some("Create 1 server and 1 agent on k3s v1.36.8+k3s1…"));
        assert_eq!(
            step_line(&mut titles, &step("done", json!("1 server and 1 agent on Docker Engine"), json!(41_020))).as_deref(),
            Some("  1 server and 1 agent on Docker Engine (41.0 s)")
        );
        assert_eq!(
            step_line(&mut titles, &step("warn", json!("metrics-server didn't answer"), json!(180_000))).as_deref(),
            Some("  Warning: metrics-server didn't answer (180.0 s)")
        );
        assert_eq!(step_line(&mut titles, &step("skipped", json!("Off"), Value::Null)).as_deref(), Some("  Skipped: Off"));
        assert_eq!(step_line(&mut titles, &step("failed", Value::Null, json!(2_500))).as_deref(), Some("  Failed (2.5 s)"));
        assert_eq!(step_line(&mut titles, &json!({ "kind": "log", "line": "INFO k3d says something" })), None, "tools' own lines stay out of the terminal");
    }
}
