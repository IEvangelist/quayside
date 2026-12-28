//! Sandboxes: a container with its own kernel (gVisor, Kata, libkrun or an Apple VM), no network
//! unless the user lists hosts, host folders only when named (read-only unless marked writable),
//! and a review of all of that before it first starts. One sandbox can be handed to an agent
//! through MCP, where it's the grant scope `sandbox:<id>` and the agent gets nothing else.
//!
//! The isolation comes from the engine Quayside already runs (docs/sandboxes.md, option 1). The
//! definitions, the review, the egress policy and the hand-off don't depend on that, so a
//! sandbox backed by a VM Quayside runs itself can use them unchanged.

pub mod egress;
pub mod isolation;
#[cfg(test)]
mod live;

use std::{
    path::{Component, Path},
    sync::Mutex,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};

use self::{
    egress::Network,
    isolation::{Isolation, IsolationKind},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ContainerAction, EnvVar, ObjectType, PULL_TIMEOUT, RunSpec, VolumeSpec, cli,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
    },
    locks::LockExt,
    persist,
    state::AppState,
};

const FILE: &str = "sandboxes.json";
/// The label on a sandbox's container, and on its egress gateway.
pub const LABEL: &str = "dev.quayside.sandbox";
pub const LABEL_EGRESS: &str = "dev.quayside.sandbox-egress";
const MAX_SANDBOXES: usize = 100;
const MAX_SHARES: usize = 16;
/// The sandbox's first process: it waits, and exits as soon as it's asked to stop. Needs `/bin/sh`.
const KEEP_ALIVE: &str = "trap 'exit 0' TERM INT; while :; do sleep 3600 & wait $!; done";
/// Where an agent's MCP relay finds its hand-off key.
pub const KEY_ENV: &str = "QUAYSIDE_SANDBOX_KEY";

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

// ───────────── What's saved ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    /// A folder on this computer.
    pub host: String,
    /// Where the sandbox sees it.
    pub target: String,
    /// Read-only unless the user said otherwise.
    #[serde(default)]
    pub writable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    /// SHA-256 of the key the agent holds. The key itself is shown once and never saved.
    pub key_sha256: String,
    /// Which agent's configuration it was made for: vscode, cli or claude.
    pub agent: String,
    pub since_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sandbox {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub image: String,
    /// What `--runtime` gets. None for Apple's containers, which are VMs already.
    #[serde(default)]
    pub runtime: Option<String>,
    pub isolation: IsolationKind,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub shares: Vec<Share>,
    pub created_ms: u64,
    /// The policy the user approved on the review screen. Any other one needs reviewing again.
    #[serde(default)]
    pub approved: Option<String>,
    #[serde(default)]
    pub handoff: Option<Handoff>,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    sandboxes: Vec<Sandbox>,
}

/// Held for each read-modify-write of the file, never across an await.
static FILE_LOCK: Mutex<()> = Mutex::new(());

pub fn load(dir: &Path) -> Vec<Sandbox> {
    persist::load_json::<Saved>(&dir.join(FILE)).map(|s| s.sandboxes).unwrap_or_default()
}

/// Changes the saved sandboxes; nothing is written when `f` fails.
pub fn change<T>(dir: &Path, f: impl FnOnce(&mut Vec<Sandbox>) -> EngineResult<T>) -> EngineResult<T> {
    let _held = FILE_LOCK.lock_safe();
    let mut list = load(dir);
    let out = f(&mut list)?;
    persist::write_json(&dir.join(FILE), &Saved { sandboxes: list }).map_err(|e| EngineError::Io(format!("Couldn't save the sandboxes: {e}")))?;
    Ok(out)
}

/// A sandbox by its id or name.
pub fn find<'a>(list: &'a [Sandbox], query: &str) -> EngineResult<&'a Sandbox> {
    let query = query.trim();
    list.iter()
        .find(|s| s.id == query)
        .or_else(|| list.iter().find(|s| s.name.eq_ignore_ascii_case(query)))
        .ok_or_else(|| EngineError::InvalidInput(format!("There's no sandbox named {query}.")))
}

// ───────────── The policy and its review ─────────────

/// Everything the review screen shows, so approving one policy never approves another.
pub fn fingerprint(s: &Sandbox) -> String {
    let policy = serde_json::json!([s.engine, s.image, s.runtime, s.isolation, s.network, s.shares]);
    Sha256::digest(policy.to_string().as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

pub fn needs_review(s: &Sandbox) -> bool {
    s.approved.as_deref() != Some(fingerprint(s).as_str())
}

/// What the sandbox can reach and change, in sentences, for the review screen and for agents.
pub fn reach(s: &Sandbox) -> Vec<String> {
    let engine = s.engine.display_name();
    let mut lines = vec![match (s.isolation, s.runtime.as_deref()) {
        (IsolationKind::AppleVm, _) => "Runs in its own VM with its own kernel, like every Apple container.".to_string(),
        (kind, Some(runtime)) => format!("Runs on its own kernel through {} ({runtime}), not on {engine}'s.", kind.label()),
        (kind, None) => format!("Runs on its own kernel through {}.", kind.label()),
    }];
    lines.push(match &s.network {
        Network::Off if s.engine == EngineKind::Apple => "No network: it's alone on a network of its own with no way out.".to_string(),
        Network::Off => "No network: it can't reach the internet, this computer or other containers.".to_string(),
        Network::Allow { hosts } => format!(
            "Reaches only {} on ports 80 and 443, through Quayside's egress gateway. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; everything else is blocked.",
            hosts.join(", ")
        ),
    });
    if s.shares.is_empty() {
        lines.push("No folders from this computer.".into());
    }
    for share in &s.shares {
        lines.push(if share.writable {
            format!("Reads and changes {} as {}.", share.host, share.target)
        } else {
            format!("Reads {} as {} (read-only).", share.host, share.target)
        });
    }
    lines.push(match &s.handoff {
        Some(_) => "One agent holds a key to it: it can start and stop it and run commands in it, and nothing else in Quayside.".into(),
        None => "No agent has been given a key to it.".into(),
    });
    lines
}

/// A new sandbox as the user describes it.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewSandbox {
    pub name: String,
    pub image: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub shares: Vec<Share>,
}

fn name_ok(name: &str) -> bool {
    (1..=40).contains(&name.chars().count())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || " _.-".contains(c))
}

fn target_ok(target: &str) -> bool {
    let reserved = ["/proc", "/sys", "/dev"];
    target.starts_with('/')
        && target != "/"
        && !target.contains([':', '\\', '\0', ','])
        && !target.split('/').any(|part| part == "..")
        && !reserved.iter().any(|r| target == *r || target.starts_with(&format!("{r}/")))
}

/// Checks a new sandbox against the engine, its verified runtimes and the folders on this computer.
pub fn validate(
    engine: EngineKind,
    new: NewSandbox,
    existing: &[Sandbox],
    verified: impl Fn(Option<&str>) -> bool,
    is_dir: impl Fn(&str) -> bool,
) -> EngineResult<Sandbox> {
    let name = new.name.trim().to_string();
    if !name_ok(&name) {
        return Err(EngineError::InvalidInput("Name the sandbox with up to 40 letters, numbers, spaces, _ . or -, starting with a letter or number.".into()));
    }
    if existing.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
        return Err(EngineError::InvalidInput(format!("There's already a sandbox named {name}.")));
    }
    if existing.len() >= MAX_SANDBOXES {
        return Err(EngineError::InvalidInput(format!("Quayside keeps at most {MAX_SANDBOXES} sandboxes. Delete one first.")));
    }
    let image = crate::mcp::tools::image_reference(new.image.trim()).map_err(EngineError::InvalidInput)?;
    let runtime = new.runtime.map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
    let isolation = match (engine, runtime.as_deref()) {
        (EngineKind::Wslc, _) => return Err(EngineError::Unsupported(isolation::offer(engine, &[], &Default::default()).reason.unwrap_or_default())),
        (EngineKind::Apple, None) => IsolationKind::AppleVm,
        (EngineKind::Apple, Some(_)) => return Err(EngineError::InvalidInput("Apple containers are VMs already; there's no runtime to choose.".into())),
        (_, None) => return Err(EngineError::InvalidInput("Choose the runtime that gives the sandbox its own kernel.".into())),
        (_, Some(name)) => {
            let kind = IsolationKind::from_runtime(name)
                .ok_or_else(|| EngineError::InvalidInput(format!("{name} shares the engine's kernel, so it can't run a sandbox.")))?;
            cli::operand(name, "runtime")?;
            kind
        }
    };
    if !verified(runtime.as_deref()) {
        return Err(EngineError::InvalidInput(format!(
            "Check {} on {} first, so Quayside knows it starts a container with its own kernel here.",
            runtime.as_deref().unwrap_or("isolation"),
            engine.display_name()
        )));
    }
    let network = egress::normalize(&new.network)?;
    if new.shares.len() > MAX_SHARES {
        return Err(EngineError::InvalidInput(format!("A sandbox can share at most {MAX_SHARES} folders.")));
    }
    let mut shares: Vec<Share> = Vec::new();
    for share in new.shares {
        let host = share.host.trim().to_string();
        let target = share.target.trim().trim_end_matches('/').to_string();
        let path = Path::new(&host);
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(EngineError::InvalidInput(format!("“{host}” isn't a full path to a folder on this computer.")));
        }
        if !is_dir(&host) {
            return Err(EngineError::InvalidInput(format!("There's no folder at {host}.")));
        }
        if !target_ok(&target) {
            return Err(EngineError::InvalidInput(format!(
                "“{target}” isn't a path the sandbox can use: give a full path like /work, outside /proc, /sys and /dev."
            )));
        }
        if shares.iter().any(|s| s.target == target) {
            return Err(EngineError::InvalidInput(format!("Two folders are shared at {target}.")));
        }
        shares.push(Share { host, target, writable: share.writable });
    }
    Ok(Sandbox { id: new_id()?, name, engine, image, runtime, isolation, network, shares, created_ms: now_ms(), approved: None, handoff: None })
}

fn random_hex(bytes: usize) -> EngineResult<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn new_id() -> EngineResult<String> {
    random_hex(4)
}

// ───────────── Hand-off to an agent ─────────────

pub fn hash_key(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The sandbox a key opens. Any other key, a revoked one, or a deleted sandbox opens nothing.
pub fn holder(list: &[Sandbox], id: &str, key: &str) -> EngineResult<Sandbox> {
    let revoked = || {
        EngineError::InvalidInput(
            "This agent's access to the sandbox was revoked in Quayside, or the sandbox was deleted. Ask the user to hand it over again.".into(),
        )
    };
    let s = list.iter().find(|s| s.id == id).ok_or_else(revoked)?;
    match &s.handoff {
        Some(h) if same(&h.key_sha256, &hash_key(key)) => Ok(s.clone()),
        _ => Err(revoked()),
    }
}

/// Gives the sandbox a new key for `agent`, which replaces any earlier one. Returns the key, once.
pub fn hand_off(list: &mut [Sandbox], id: &str, agent: &str) -> EngineResult<String> {
    if !matches!(agent, "vscode" | "cli" | "claude") {
        return Err(EngineError::InvalidInput("Choose VS Code, Copilot CLI or Claude.".into()));
    }
    let s = list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That sandbox was deleted.".into()))?;
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("Review and start {} before handing it to an agent.", s.name)));
    }
    let key = random_hex(32)?;
    s.handoff = Some(Handoff { key_sha256: hash_key(&key), agent: agent.into(), since_ms: now_ms() });
    Ok(key)
}

// ───────────── On the engine ─────────────

pub fn container_name(id: &str) -> String {
    format!("quayside-sbx-{id}")
}

fn gateway_name(id: &str) -> String {
    format!("quayside-sbx-{id}-egress")
}

/// The sandbox's own network: internal, so it has no route out.
fn inner_network(id: &str) -> String {
    format!("quayside-sbx-{id}")
}

/// The gateway's way out.
fn outer_network(id: &str) -> String {
    format!("quayside-sbx-{id}-out")
}

fn hostname(name: &str) -> String {
    let host: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let host = host.trim_matches('-').chars().take(63).collect::<String>();
    if host.is_empty() { "sandbox".into() } else { host }
}

/// The sandbox's container.
pub fn sandbox_spec(s: &Sandbox, gateway_ip: Option<&str>) -> RunSpec {
    let allow = matches!(s.network, Network::Allow { .. });
    let network = if allow || s.engine == EngineKind::Apple { inner_network(&s.id) } else { "none".into() };
    RunSpec {
        image: s.image.clone(),
        name: Some(container_name(&s.id)),
        volumes: s.shares.iter().map(|sh| VolumeSpec { source: sh.host.clone(), target: sh.target.clone(), read_only: !sh.writable }).collect(),
        labels: vec![EnvVar { key: LABEL.into(), value: s.id.clone() }],
        network: Some(network),
        hostname: Some(hostname(&s.name)),
        entrypoint: Some("/bin/sh".into()),
        args: Some(vec!["-c".into(), KEEP_ALIVE.into()]),
        runtime: s.runtime.clone(),
        env: if allow { egress::proxy_env().into_iter().map(|(key, value)| EnvVar { key, value }).collect() } else { Vec::new() },
        extra_hosts: gateway_ip.map(|ip| vec![(egress::GATEWAY_HOST.to_string(), ip.to_string())]).unwrap_or_default(),
        ..Default::default()
    }
}

/// The egress gateway's container, created on its way-out network.
pub fn gateway_spec(s: &Sandbox) -> EngineResult<Option<RunSpec>> {
    let Network::Allow { hosts } = &s.network else { return Ok(None) };
    Ok(Some(RunSpec {
        image: egress::GATEWAY_IMAGE.into(),
        name: Some(gateway_name(&s.id)),
        labels: vec![EnvVar { key: LABEL_EGRESS.into(), value: s.id.clone() }],
        network: Some(outer_network(&s.id)),
        entrypoint: Some("/bin/sh".into()),
        args: Some(egress::gateway_args(&egress::squid_config(hosts)?)),
        ..Default::default()
    }))
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Stopped,
    /// Approved or not, it has no container yet.
    NotCreated,
    /// It belongs to an engine Quayside isn't using right now.
    OtherEngine,
}

pub fn status_of(s: &Sandbox, active: EngineKind, containers: &[Container]) -> Status {
    if s.engine != active {
        return Status::OtherEngine;
    }
    match containers.iter().find(|c| c.name == container_name(&s.id)) {
        Some(c) if c.state == ContainerState::Running => Status::Running,
        Some(_) => Status::Stopped,
        None => Status::NotCreated,
    }
}

fn engine_of(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    if backend.kind != s.engine {
        return Err(EngineError::InvalidInput(format!(
            "{} is on {}. Switch Quayside to {} to use it.",
            s.name,
            s.engine.display_name(),
            s.engine.display_name()
        )));
    }
    Ok(())
}

async fn ensure_network(backend: &Backend, name: &str, internal: bool) -> EngineResult<()> {
    if !backend.networks().await?.iter().any(|n| n.name == name) {
        backend.create_network(name, internal).await?;
    }
    Ok(())
}

async fn ensure_image(backend: &Backend, image: &str) -> EngineResult<()> {
    if backend.inspect(ObjectType::Image, image).await.is_err() {
        backend.run(vec!["pull".into(), cli::operand(image, "image")?], PULL_TIMEOUT).await?;
    }
    Ok(())
}

/// The gateway's address on the sandbox's network, from container inspect.
pub fn address_on(inspect: &Value, network: &str) -> Option<String> {
    inspect.pointer("/NetworkSettings/Networks")?.get(network)?.get("IPAddress")?.as_str().filter(|ip| !ip.is_empty()).map(str::to_string)
}

/// Whether the sandbox's hosts file still points at the gateway's address.
pub fn points_at(inspect: &Value, ip: &str) -> bool {
    let want = format!("{}:{ip}", egress::GATEWAY_HOST);
    inspect.pointer("/HostConfig/ExtraHosts").and_then(Value::as_array).is_some_and(|hosts| hosts.iter().any(|h| h.as_str() == Some(want.as_str())))
}

/// Starts the gateway (making it first, and its networks) and returns its address.
async fn start_gateway(backend: &Backend, s: &Sandbox, containers: &[Container]) -> EngineResult<Option<String>> {
    let Some(spec) = gateway_spec(s)? else {
        if s.engine == EngineKind::Apple {
            ensure_network(backend, &inner_network(&s.id), true).await?;
        }
        return Ok(None);
    };
    let (inner, outer, name) = (inner_network(&s.id), outer_network(&s.id), gateway_name(&s.id));
    ensure_network(backend, &inner, true).await?;
    ensure_network(backend, &outer, false).await?;
    match containers.iter().find(|c| c.name == name) {
        None => {
            ensure_image(backend, egress::GATEWAY_IMAGE).await?;
            backend.run(backend.args_spec(&spec, false)?, ACTION_TIMEOUT).await?;
            backend.network_connect(&inner, &name, None).await?;
            backend.container_action(&name, ContainerAction::Start).await?;
        }
        Some(c) if c.state != ContainerState::Running => backend.container_action(&name, ContainerAction::Start).await?,
        Some(_) => {}
    }
    let inspect = backend.inspect(ObjectType::Container, &name).await?;
    address_on(&inspect, &inner)
        .map(Some)
        .ok_or_else(|| EngineError::Command { message: "The sandbox's egress gateway started without an address.".into(), detail: None })
}

/// Starts a reviewed sandbox, creating its container (and gateway) the first time.
pub async fn start(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("{} hasn't been reviewed. Review it on Quayside's Sandboxes page first.", s.name)));
    }
    let containers = backend.containers().await?;
    let ip = start_gateway(backend, s, &containers).await?;
    let name = container_name(&s.id);
    match containers.iter().find(|c| c.name == name) {
        None => {
            backend.run_container(&sandbox_spec(s, ip.as_deref())).await?;
        }
        Some(c) => {
            if let Some(ip) = &ip
                && !points_at(&backend.inspect(ObjectType::Container, &name).await?, ip)
            {
                return Err(EngineError::Command {
                    message: format!(
                        "{}'s egress gateway came back on a new address ({ip}), so the sandbox can't reach it. Delete the sandbox and make it again.",
                        s.name
                    ),
                    detail: None,
                });
            }
            if c.state != ContainerState::Running {
                backend.container_action(&name, ContainerAction::Start).await?;
            }
        }
    }
    Ok(())
}

/// Stops the sandbox and its gateway. Its files stay on its disk.
pub async fn stop(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    let containers = backend.containers().await?;
    for name in [container_name(&s.id), gateway_name(&s.id)] {
        if containers.iter().any(|c| c.name == name && c.state == ContainerState::Running) {
            backend.container_action(&name, ContainerAction::Stop).await?;
        }
    }
    Ok(())
}

/// Deletes the sandbox's container, gateway and networks, with everything on its disk.
pub async fn remove(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    let containers = backend.containers().await?;
    for name in [container_name(&s.id), gateway_name(&s.id)] {
        if containers.iter().any(|c| c.name == name) {
            backend.remove(ObjectType::Container, &name, true).await?;
        }
    }
    let networks = backend.networks().await?;
    for name in [inner_network(&s.id), outer_network(&s.id)] {
        if networks.iter().any(|n| n.name == name) {
            backend.remove(ObjectType::Network, &name, false).await?;
        }
    }
    Ok(())
}

/// `exec` arguments for one command in a sandbox.
pub fn exec_args(s: &Sandbox, command: &[String], workdir: Option<&str>) -> Vec<String> {
    let mut args = vec!["exec".to_string()];
    if let Some(w) = workdir {
        args.extend(["-w".into(), w.into()]);
    }
    args.push(container_name(&s.id));
    args.extend(command.iter().cloned());
    args
}

pub async fn exec(backend: &Backend, s: &Sandbox, command: &[String], workdir: Option<&str>, timeout: Duration) -> EngineResult<(cli::Captured, Option<i32>)> {
    engine_of(backend, s)?;
    cli::capture_with_code(&backend.exe, &backend.argv(exec_args(s, command, workdir)), timeout).await
}

// ───────────── What the Sandboxes page reads ─────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub agent: String,
    pub since_ms: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub image: String,
    pub runtime: Option<String>,
    pub isolation: IsolationKind,
    pub network: Network,
    pub shares: Vec<Share>,
    pub created_ms: u64,
    pub container: String,
    pub status: Status,
    pub needs_review: bool,
    pub fingerprint: String,
    pub reach: Vec<String>,
    pub agent: Option<AgentView>,
}

pub fn view(s: &Sandbox, status: Status) -> View {
    View {
        id: s.id.clone(),
        name: s.name.clone(),
        engine: s.engine,
        image: s.image.clone(),
        runtime: s.runtime.clone(),
        isolation: s.isolation,
        network: s.network.clone(),
        shares: s.shares.clone(),
        created_ms: s.created_ms,
        container: container_name(&s.id),
        status,
        needs_review: needs_review(s),
        fingerprint: fingerprint(s),
        reach: reach(s),
        agent: s.handoff.as_ref().map(|h| AgentView { agent: h.agent.clone(), since_ms: h.since_ms }),
    }
}

async fn views(backend: &Backend, list: &[Sandbox]) -> EngineResult<Vec<View>> {
    let containers = backend.containers().await?;
    Ok(list.iter().map(|s| view(s, status_of(s, backend.kind, &containers))).collect())
}

async fn one(backend: &Backend, dir: &Path, id: &str) -> EngineResult<View> {
    let s = find(&load(dir), id)?.clone();
    let containers = backend.containers().await?;
    Ok(view(&s, status_of(&s, backend.kind, &containers)))
}

#[crate::telemetry::command]
pub async fn sandbox_isolation(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Isolation> {
    isolation::isolation(&state.backend_for(engine)?).await
}

/// Starts a container with the runtime and one without, and compares their kernels.
#[crate::telemetry::command]
pub async fn sandbox_check(state: State<'_, AppState>, engine: EngineKind, runtime: Option<String>) -> EngineResult<Isolation> {
    let backend = state.backend_for(engine)?;
    isolation::boot_check(&backend, runtime.as_deref()).await?;
    isolation::isolation(&backend).await
}

#[crate::telemetry::command]
pub async fn sandboxes_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<View>> {
    let backend = state.backend_for(engine)?;
    views(&backend, &load(&state.data_dir())).await
}

/// Saves a new sandbox. Nothing runs until the user approves its review.
#[crate::telemetry::command]
pub async fn sandbox_create(state: State<'_, AppState>, engine: EngineKind, sandbox: NewSandbox) -> EngineResult<View> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let made = change(&dir, |list| {
        let s = validate(engine, sandbox, list, |runtime| isolation::verified(engine, runtime).is_some(), |path| Path::new(path).is_dir())?;
        list.push(s.clone());
        Ok(s)
    })?;
    let containers = backend.containers().await?;
    Ok(view(&made, status_of(&made, engine, &containers)))
}

/// Starts a sandbox. With `approve`, the fingerprint of the review the user just read, it records
/// their approval first, and only if that's still the sandbox's policy.
#[crate::telemetry::command]
pub async fn sandbox_start(state: State<'_, AppState>, engine: EngineKind, id: String, approve: Option<String>) -> EngineResult<View> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    if let Some(reviewed) = approve {
        change(&dir, |list| {
            let s = list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That sandbox was deleted.".into()))?;
            if fingerprint(s) != reviewed {
                return Err(EngineError::InvalidInput("The sandbox changed after you reviewed it. Review it again.".into()));
            }
            s.approved = Some(reviewed);
            Ok(())
        })?;
    }
    let s = find(&load(&dir), &id)?.clone();
    start(&backend, &s).await?;
    one(&backend, &dir, &id).await
}

#[crate::telemetry::command]
pub async fn sandbox_stop(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<View> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    stop(&backend, &s).await?;
    one(&backend, &dir, &id).await
}

/// Deletes the sandbox, its disk, its gateway and any agent's access to it.
#[crate::telemetry::command]
pub async fn sandbox_remove(app: AppHandle, state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    remove(&backend, &s).await?;
    change(&dir, |list| {
        list.retain(|x| x.id != s.id);
        Ok(())
    })?;
    crate::mcp::forget_scope(&app, &crate::mcp::confirm::sandbox_scope(&s.id));
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandOff {
    /// Shown once, for the agent's configuration.
    pub key: String,
    pub sandbox: View,
}

/// Gives one agent a key to this sandbox, replacing any earlier key, and lets changes inside it run
/// without asking unless the user already chose a policy for it.
#[crate::telemetry::command]
pub async fn sandbox_hand_off(app: AppHandle, state: State<'_, AppState>, engine: EngineKind, id: String, agent: String) -> EngineResult<HandOff> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    let key = change(&dir, |list| hand_off(list, &id, &agent))?;
    crate::mcp::allow_changes_unless_set(&app, &crate::mcp::confirm::sandbox_scope(&id))?;
    Ok(HandOff { key, sandbox: one(&backend, &dir, &id).await? })
}

/// Ends the agent's access: its next call is refused.
#[crate::telemetry::command]
pub async fn sandbox_revoke(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<View> {
    let backend = state.backend_for(engine)?;
    let dir = state.data_dir();
    change(&dir, |list| {
        let s = list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That sandbox was deleted.".into()))?;
        s.handoff = None;
        Ok(())
    })?;
    one(&backend, &dir, &id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> String {
        std::env::temp_dir().display().to_string()
    }

    fn new(name: &str) -> NewSandbox {
        NewSandbox { name: name.into(), image: "ubuntu:24.04".into(), runtime: Some("runsc".into()), network: Network::Off, shares: Vec::new() }
    }

    fn make(engine: EngineKind, n: NewSandbox) -> EngineResult<Sandbox> {
        validate(engine, n, &[], |_| true, |p| Path::new(p).is_dir())
    }

    #[test]
    fn a_new_sandbox_needs_a_verified_runtime_that_isolates() {
        let s = make(EngineKind::Docker, new("web dev")).unwrap();
        assert_eq!((s.isolation, s.runtime.as_deref(), s.id.len()), (IsolationKind::Gvisor, Some("runsc"), 8));
        assert!(needs_review(&s), "nothing runs before the review");
        assert!(s.image.contains("ubuntu:24.04"));

        let unchecked = validate(EngineKind::Docker, new("a"), &[], |_| false, |_| true).unwrap_err().to_string();
        assert!(unchecked.contains("Check runsc"), "{unchecked}");
        assert!(
            make(EngineKind::Docker, NewSandbox { runtime: Some("runc".into()), ..new("a") }).unwrap_err().to_string().contains("shares the engine's kernel")
        );
        assert!(make(EngineKind::Docker, NewSandbox { runtime: None, ..new("a") }).is_err());
        assert!(matches!(make(EngineKind::Wslc, new("a")), Err(EngineError::Unsupported(r)) if r.contains("WSL Containers")));
        let apple = make(EngineKind::Apple, NewSandbox { runtime: None, ..new("a") }).unwrap();
        assert_eq!((apple.isolation, apple.runtime), (IsolationKind::AppleVm, None));
        assert!(make(EngineKind::Apple, new("a")).is_err(), "Apple has no runtime flag");
    }

    #[test]
    fn names_images_and_folders_are_checked() {
        let existing = vec![make(EngineKind::Docker, new("Web")).unwrap()];
        assert!(validate(EngineKind::Docker, new("web"), &existing, |_| true, |_| true).unwrap_err().to_string().contains("already"));
        for bad in ["", " ", "-x", "a/b", &"x".repeat(41)] {
            assert!(make(EngineKind::Docker, new(bad)).is_err(), "{bad:?}");
        }
        assert!(make(EngineKind::Docker, NewSandbox { image: "--privileged".into(), ..new("a") }).is_err());

        let share = |host: &str, target: &str| NewSandbox { shares: vec![Share { host: host.into(), target: target.into(), writable: false }], ..new("a") };
        let s = make(EngineKind::Docker, share(&folder(), "/work/")).unwrap();
        assert_eq!(s.shares, vec![Share { host: folder(), target: "/work".into(), writable: false }], "read-only unless marked");
        assert!(make(EngineKind::Docker, share("relative/path", "/work")).is_err());
        assert!(make(EngineKind::Docker, share(&format!("{}{}..{}x", folder(), std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR), "/work")).is_err());
        assert!(
            make(EngineKind::Docker, share(&std::env::temp_dir().join("quayside-no-such-folder").display().to_string(), "/work"))
                .unwrap_err()
                .to_string()
                .contains("no folder")
        );
        for target in ["work", "/", "/proc", "/sys/fs", "/dev", "/a/../etc", "/a:b", "C:\\x"] {
            assert!(make(EngineKind::Docker, share(&folder(), target)).is_err(), "{target}");
        }
        let twice = NewSandbox {
            shares: vec![Share { host: folder(), target: "/w".into(), writable: false }, Share { host: folder(), target: "/w".into(), writable: true }],
            ..new("a")
        };
        assert!(make(EngineKind::Docker, twice).unwrap_err().to_string().contains("Two folders"));
    }

    #[test]
    fn approving_one_policy_never_approves_another() {
        let mut s = make(EngineKind::Docker, new("a")).unwrap();
        s.approved = Some(fingerprint(&s));
        assert!(!needs_review(&s));
        let mut wider = s.clone();
        wider.network = Network::Allow { hosts: vec!["github.com".into()] };
        assert!(needs_review(&wider), "a new host needs a new review");
        let mut writable = s.clone();
        writable.shares = vec![Share { host: folder(), target: "/w".into(), writable: true }];
        assert!(needs_review(&writable));
        let mut handed = s.clone();
        handed.handoff = Some(Handoff { key_sha256: "x".into(), agent: "cli".into(), since_ms: 1 });
        assert!(!needs_review(&handed), "handing it to an agent doesn't change what it can reach");
    }

    #[test]
    fn the_review_names_everything_it_can_reach() {
        let mut s = make(EngineKind::Docker, new("a")).unwrap();
        let off = reach(&s);
        assert!(off[0].contains("gVisor (runsc)") && off[0].contains("not on Docker Engine's"), "{off:?}");
        assert!(off[1].starts_with("No network"));
        assert!(off.iter().any(|l| l == "No folders from this computer."));
        s.network = Network::Allow { hosts: vec!["github.com".into(), "*.npmjs.org".into()] };
        s.shares = vec![Share { host: folder(), target: "/src".into(), writable: false }, Share { host: folder(), target: "/out".into(), writable: true }];
        let open = reach(&s);
        assert!(open[1].contains("github.com, *.npmjs.org") && open[1].contains("ports 80 and 443"), "{open:?}");
        assert!(open.iter().any(|l| l.starts_with("Reads ") && l.contains("/src (read-only)")));
        assert!(open.iter().any(|l| l.starts_with("Reads and changes") && l.contains("/out")));
    }

    #[test]
    fn a_key_opens_one_sandbox_until_it_is_revoked_or_replaced() {
        let mut list = vec![make(EngineKind::Docker, new("a")).unwrap(), make(EngineKind::Docker, new("b")).unwrap()];
        let (a, b) = (list[0].id.clone(), list[1].id.clone());
        assert!(hand_off(&mut list, &a, "cli").unwrap_err().to_string().contains("Review"), "only a reviewed sandbox is handed over");
        for s in &mut list {
            s.approved = Some(fingerprint(s));
        }
        assert!(hand_off(&mut list, &a, "cursor").is_err());
        let key = hand_off(&mut list, &a, "cli").unwrap();
        assert_eq!(key.len(), 64);
        assert!(!serde_json::to_string(&list).unwrap().contains(&key), "the key itself is never saved");
        assert_eq!(holder(&list, &a, &key).unwrap().id, a);
        assert!(holder(&list, &b, &key).is_err(), "it opens no other sandbox");
        assert!(holder(&list, &a, "guess").is_err());
        let newer = hand_off(&mut list, &a, "vscode").unwrap();
        assert!(holder(&list, &a, &key).is_err(), "a new key replaces the old one");
        assert!(holder(&list, &a, &newer).is_ok());
        list[0].handoff = None;
        assert!(holder(&list, &a, &newer).unwrap_err().to_string().contains("revoked"));
    }

    #[test]
    fn the_container_gets_its_runtime_network_folders_and_gateway() {
        let mut s = make(EngineKind::Docker, new("Web Dev")).unwrap();
        s.shares = vec![Share { host: folder(), target: "/src".into(), writable: false }];
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = backend.args_run(&sandbox_spec(&s, None)).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--runtime", "runsc"]) && has(&["--network", "none"]) && has(&["--hostname", "web-dev"]), "{args:?}");
        assert!(has(&["--volume", &format!("{}:/src:ro", folder())]));
        assert!(has(&["--label", &format!("{LABEL}={}", s.id)]));
        assert!(!args.iter().any(|a| a.contains("PROXY")), "no proxy without a network");
        assert_eq!(gateway_spec(&s).unwrap().map(|g| g.name), None, "no gateway either");

        s.network = Network::Allow { hosts: vec!["github.com".into()] };
        let args = backend.args_run(&sandbox_spec(&s, Some("172.22.0.2"))).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--network", &inner_network(&s.id)]) && has(&["--add-host", "quayside-egress:172.22.0.2"]), "{args:?}");
        assert!(has(&["--env", "HTTPS_PROXY=http://quayside-egress:3128"]));
        let gateway = backend.args_spec(&gateway_spec(&s).unwrap().unwrap(), false).unwrap();
        assert_eq!(gateway[0], "create");
        assert!(gateway.windows(2).any(|w| w == ["--network", outer_network(&s.id).as_str()]));
        assert!(gateway.iter().any(|a| a == "acl allowed_domains dstdomain github.com"), "{gateway:?}");
        assert!(!gateway.iter().any(|a| a == "--runtime"), "the gateway runs outside the sandbox's kernel");

        let apple = Sandbox { engine: EngineKind::Apple, runtime: None, isolation: IsolationKind::AppleVm, network: Network::Off, ..s.clone() };
        assert_eq!(sandbox_spec(&apple, None).network, Some(inner_network(&s.id)), "Apple's containers get an internal network of their own");
    }

    #[test]
    fn the_gateway_address_and_the_sandbox_hosts_entry_are_read_from_inspect() {
        let gw: Value = serde_json::json!({ "NetworkSettings": { "Networks": { "quayside-sbx-1a2b3c4d": { "IPAddress": "172.22.0.2" }, "quayside-sbx-1a2b3c4d-out": { "IPAddress": "172.23.0.2" } } } });
        assert_eq!(address_on(&gw, "quayside-sbx-1a2b3c4d").as_deref(), Some("172.22.0.2"));
        assert_eq!(address_on(&gw, "bridge"), None);
        let sbx: Value = serde_json::json!({ "HostConfig": { "ExtraHosts": ["quayside-egress:172.22.0.2"] } });
        assert!(points_at(&sbx, "172.22.0.2"));
        assert!(!points_at(&sbx, "172.22.0.3"));
        assert!(!points_at(&serde_json::json!({}), "172.22.0.2"));
    }

    #[test]
    fn status_follows_the_container_on_the_active_engine() {
        let s = make(EngineKind::Docker, new("a")).unwrap();
        let c = |state| Container {
            id: "1".into(),
            name: container_name(&s.id),
            image: "ubuntu".into(),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        };
        assert_eq!(status_of(&s, EngineKind::Docker, &[]), Status::NotCreated);
        assert_eq!(status_of(&s, EngineKind::Docker, &[c(ContainerState::Running)]), Status::Running);
        assert_eq!(status_of(&s, EngineKind::Docker, &[c(ContainerState::Exited)]), Status::Stopped);
        assert_eq!(status_of(&s, EngineKind::Podman, &[c(ContainerState::Running)]), Status::OtherEngine);
        assert_eq!(exec_args(&s, &["sh".into(), "-c".into(), "ls".into()], Some("/work")), ["exec", "-w", "/work", &container_name(&s.id), "sh", "-c", "ls"]);
    }

    #[test]
    fn reads_sandboxes_saved_by_0_9_0() {
        let saved: Saved = persist::fixtures::load("v0.9.0/sandboxes.json");
        assert_eq!(saved.sandboxes.len(), 2);
        let web = find(&saved.sandboxes, "web-dev").unwrap();
        assert_eq!((web.engine, web.runtime.as_deref(), web.isolation), (EngineKind::Docker, Some("runsc"), IsolationKind::Gvisor));
        assert_eq!(web.network, Network::Allow { hosts: vec!["github.com".into(), "*.npmjs.org".into()] });
        assert!(web.handoff.is_some());
        assert_eq!(web.approved.as_deref(), Some(fingerprint(web).as_str()), "the fingerprint of a reviewed policy never changes");
        let mac = find(&saved.sandboxes, "scratch").unwrap();
        assert_eq!((mac.isolation, mac.network.clone(), mac.approved.clone()), (IsolationKind::AppleVm, Network::Off, None));
    }
}
