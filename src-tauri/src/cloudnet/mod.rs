//! Cloud networks: connect a container network to a private network in a cloud (or anywhere) over
//! a site-to-site tunnel. Quayside runs a small gateway container on the chosen network that speaks
//! WireGuard or IPsec (IKEv2), routes the cloud's ranges through it for every running container on
//! that network, and can forward the cloud's private DNS zones. It's the same on every engine that
//! can share a container's network namespace; `support` says where that isn't so.
//!
//! How containers reach the cloud: each one gets a route for the cloud's ranges via the gateway's
//! address, added by a short-lived helper in its network namespace (`--network container:<id>`
//! with `NET_ADMIN`), so the container itself needs no extra rights. For private DNS, its
//! `/etc/resolv.conf` points at the gateway's dnsmasq, which sends the listed domains through the
//! tunnel and every other name to the engine's own resolver. Containers that start later get the
//! same, from the engine's event stream.

pub mod config;
#[cfg(test)]
mod live;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use self::config::{CloudLink, LinkDraft, Protocol, Secrets};
use crate::{
    ai::secrets,
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType, QUERY_TIMEOUT, RunSpec,
        error::{EngineError, EngineResult},
        model::{EngineEvent, EngineKind, Support},
        volumes::HELPER_PREFIX,
    },
    locks::LockExt,
    state::AppState,
};

const FILE: &str = "cloud-networks.json";
/// The gateway and the route helpers run on Alpine; its packages give WireGuard's and strongSwan's tools.
pub const GATEWAY_IMAGE: &str = "alpine:3.21";
pub const GATEWAY_PREFIX: &str = "quayside-gw-";
pub const LABEL: &str = "dev.quayside.cloudnet";
const SCRIPT: &str = include_str!("gateway.sh");
/// The first start downloads the gateway's tools.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(180);
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// WireGuard re-handshakes every two minutes while traffic flows, and keepalives keep it flowing.
const HANDSHAKE_FRESH_SECS: u64 = 180;

const ROUTE_SCRIPT: &str = r#"gw=$1; shift; for c; do ip route replace "$c" via "$gw" || exit 1; done"#;
const UNROUTE_SCRIPT: &str = r#"gw=$1; shift; for c; do ip route del "$c" via "$gw" 2>/dev/null; done; true"#;
const DNS_SCRIPT: &str = r#"[ -f /etc/resolv.conf.quayside ] || cp /etc/resolv.conf /etc/resolv.conf.quayside || exit 1; { echo "nameserver $1"; grep -v '^nameserver' /etc/resolv.conf.quayside; } > /etc/resolv.conf"#;
const UNDNS_SCRIPT: &str = "[ -f /etc/resolv.conf.quayside ] && cat /etc/resolv.conf.quayside > /etc/resolv.conf && rm -f /etc/resolv.conf.quayside; true";

/// Serializes changes to the saved links.
static LOCK: Mutex<()> = Mutex::new(());
/// What the last connect or apply did to each container, by link id.
static RESULTS: Mutex<Option<HashMap<String, Vec<MemberResult>>>> = Mutex::new(None);

pub fn gateway_name(id: &str) -> String {
    format!("{GATEWAY_PREFIX}{id}")
}

pub fn is_gateway(name: &str) -> bool {
    name.trim_start_matches('/').starts_with(GATEWAY_PREFIX)
}

/// Whether this engine can run a gateway and send other containers through it.
pub fn support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman => Support::Available,
        EngineKind::Apple => Support::Unsupported {
            reason: "Each Apple container is its own small VM and can't share another container's network, so Quayside can't route containers through a gateway. Use Docker Engine or Podman on this Mac for cloud networks.".into(),
        },
        EngineKind::WindowsContainers => Support::Unsupported {
            reason: "Quayside's gateway is a Linux container, and Windows containers can't share a Linux container's network. Use a Linux engine for cloud networks.".into(),
        },
    }
}

// ---- Saved links -------------------------------------------------------------------------------

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Vec<CloudLink> {
    crate::persist::load_json(&path(data_dir)).unwrap_or_default()
}

fn store(data_dir: &Path, links: &[CloudLink]) -> EngineResult<()> {
    crate::persist::write_json(&path(data_dir), links).map_err(|e| EngineError::Io(format!("Quayside couldn't save the cloud network: {e}")))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn new_id(created_ms: u64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{created_ms:x}{:04x}", NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

fn secret_name(id: &str, which: &str) -> String {
    format!("cloudnet/{id}/{which}")
}

fn keyring_error(e: std::io::Error) -> EngineError {
    EngineError::Io(format!("Quayside couldn't use the credential store: {e}"))
}

fn read_secret(id: &str, which: &str) -> EngineResult<Option<String>> {
    secrets::get_named(&secret_name(id, which)).map_err(keyring_error)
}

pub fn read_secrets(id: &str) -> EngineResult<Secrets> {
    Ok(Secrets { private_key: read_secret(id, "private-key")?, preshared_key: read_secret(id, "preshared-key")?, psk: read_secret(id, "psk")? })
}

fn forget_secrets(id: &str) {
    for which in ["private-key", "preshared-key", "psk"] {
        let _ = secrets::delete_named(&secret_name(id, which));
    }
}

/// Saves a new link or changes one, keeping its secrets in the credential store.
pub fn save(data_dir: &Path, engine: EngineKind, draft: &LinkDraft) -> EngineResult<CloudLink> {
    let _guard = LOCK.lock_safe();
    let mut links = load(data_dir);
    let existing = match draft.id.as_deref() {
        Some(id) => Some(
            links
                .iter()
                .position(|l| l.id == id && l.engine == engine)
                .ok_or_else(|| EngineError::InvalidInput("That cloud network is gone. Add it again.".into()))?,
        ),
        None => None,
    };
    let has_psk = existing.is_some_and(|i| read_secret(&links[i].id, "psk").ok().flatten().is_some());
    let mut link = config::check(draft, engine, has_psk)?;
    for other in links.iter().filter(|l| l.engine == engine && l.network == link.network && Some(&l.id) != draft.id.as_ref()) {
        for a in &link.remote_cidrs {
            for b in &other.remote_cidrs {
                if config::overlaps(config::cidr(a)?, config::cidr(b)?) {
                    return Err(EngineError::InvalidInput(format!("{a} overlaps {b}, which {} already routes on {}.", other.name, link.network)));
                }
            }
        }
    }
    match existing {
        Some(i) => {
            link.id = links[i].id.clone();
            link.created_ms = links[i].created_ms;
            link.public_key = links[i].public_key.clone();
        }
        None => {
            link.created_ms = now_ms();
            link.id = new_id(link.created_ms);
        }
    }
    match link.protocol {
        Protocol::Wireguard => {
            let private = read_secret(&link.id, "private-key")?;
            match private {
                Some(private) if link.public_key.is_some() => link.public_key = Some(config::public_key_of(&private)?),
                _ => {
                    let (private, public) = config::generate_key()?;
                    secrets::set_named(&secret_name(&link.id, "private-key"), &private).map_err(keyring_error)?;
                    link.public_key = Some(public);
                }
            }
            match draft.preshared_key.as_deref().map(str::trim) {
                Some("") => secrets::delete_named(&secret_name(&link.id, "preshared-key")).map_err(keyring_error)?,
                Some(key) => secrets::set_named(&secret_name(&link.id, "preshared-key"), key).map_err(keyring_error)?,
                None => {}
            }
            let _ = secrets::delete_named(&secret_name(&link.id, "psk"));
        }
        Protocol::Ipsec => {
            if let Some(psk) = draft.psk.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
                secrets::set_named(&secret_name(&link.id, "psk"), psk).map_err(keyring_error)?;
            }
            link.public_key = None;
            let _ = secrets::delete_named(&secret_name(&link.id, "private-key"));
            let _ = secrets::delete_named(&secret_name(&link.id, "preshared-key"));
        }
    }
    match existing {
        Some(i) => links[i] = link.clone(),
        None => links.push(link.clone()),
    }
    store(data_dir, &links)?;
    Ok(link)
}

fn find(data_dir: &Path, engine: EngineKind, id: &str) -> EngineResult<CloudLink> {
    load(data_dir)
        .into_iter()
        .find(|l| l.id == id && l.engine == engine)
        .ok_or_else(|| EngineError::InvalidInput("That cloud network is gone. Refresh the page.".into()))
}

fn remove_saved(data_dir: &Path, engine: EngineKind, id: &str) -> EngineResult<()> {
    let _guard = LOCK.lock_safe();
    let mut links = load(data_dir);
    links.retain(|l| !(l.id == id && l.engine == engine));
    store(data_dir, &links)?;
    forget_secrets(id);
    if let Some(results) = RESULTS.lock_safe().as_mut() {
        results.remove(id);
    }
    Ok(())
}

// ---- Status ------------------------------------------------------------------------------------

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LinkState {
    Stopped,
    Starting,
    Connecting,
    Connected,
    Failed,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkStatus {
    pub state: LinkState,
    pub message: Option<String>,
    /// The gateway's address on the container network: the route's next hop and the DNS server.
    pub gateway_ip: Option<String>,
    pub handshake_secs_ago: Option<u64>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
}

impl LinkStatus {
    fn stopped(message: Option<&str>) -> Self {
        LinkStatus {
            state: LinkState::Stopped,
            message: message.map(str::to_string),
            gateway_ip: None,
            handshake_secs_ago: None,
            rx_bytes: None,
            tx_bytes: None,
        }
    }
}

/// What happened to one container on the link's network.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MemberResult {
    pub name: String,
    pub routed: bool,
    /// `None` when the link has no private DNS.
    pub dns: Option<bool>,
    pub note: Option<String>,
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn ip_on(container: &Value, network: &str) -> Option<String> {
    text(container.pointer("/NetworkSettings/Networks").and_then(|n| n.get(network)).and_then(|n| n.get("IPAddress")))
}

/// Reads the gateway's state from its container and its own report.
pub fn status_from(inspect: Option<&Value>, report: Option<&str>, link: &CloudLink, now_unix: u64) -> LinkStatus {
    let Some(container) = inspect else { return LinkStatus::stopped(None) };
    if container.pointer("/State/Running").and_then(Value::as_bool) != Some(true) {
        return LinkStatus::stopped(Some("The gateway stopped. Connect again to start it."));
    }
    let mut status = LinkStatus {
        state: LinkState::Starting,
        message: None,
        gateway_ip: ip_on(container, &link.network),
        handshake_secs_ago: None,
        rx_bytes: None,
        tx_bytes: None,
    };
    let report = config::parse_report(report.unwrap_or_default(), link.protocol);
    status.rx_bytes = report.rx_bytes;
    status.tx_bytes = report.tx_bytes;
    status.handshake_secs_ago = report.handshake_unix.map(|t| now_unix.saturating_sub(t));
    match report.status.as_str() {
        "up" => {
            let answered = match link.protocol {
                Protocol::Wireguard => status.handshake_secs_ago.is_some_and(|s| s < HANDSHAKE_FRESH_SECS),
                Protocol::Ipsec => report.established,
            };
            if answered {
                status.state = LinkState::Connected;
            } else {
                status.state = LinkState::Connecting;
                status.message = Some(match link.protocol {
                    Protocol::Wireguard => "Waiting for the far side to answer. Check that it has this link's public key and that its port is open.".into(),
                    Protocol::Ipsec => {
                        "Waiting for the cloud's VPN gateway to answer. Check the shared key, both IDs and the address ranges on both sides.".into()
                    }
                });
            }
        }
        s if s.starts_with("failed: ") => {
            status.state = LinkState::Failed;
            let why = &s["failed: ".len()..];
            let mut chars = why.chars();
            status.message = Some(chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default());
        }
        "installing" => status.message = Some("Downloading the gateway's tools.".into()),
        "waiting" => status.message = Some("The gateway is waiting for its keys. Connect again if this doesn't change.".into()),
        _ => status.message = Some("Starting the tunnel.".into()),
    }
    status
}

async fn inspect_gateway(backend: &Backend, id: &str) -> Option<Value> {
    backend.inspect(ObjectType::Container, &gateway_name(id)).await.ok()
}

async fn report(backend: &Backend, id: &str) -> Option<String> {
    backend.run(vec!["exec".into(), gateway_name(id), "sh".into(), "-c".into(), config::REPORT_SCRIPT.into()], QUERY_TIMEOUT).await.ok()
}

pub async fn status(backend: &Backend, link: &CloudLink) -> LinkStatus {
    let inspect = inspect_gateway(backend, &link.id).await;
    let running = inspect.as_ref().and_then(|c| c.pointer("/State/Running")).and_then(Value::as_bool) == Some(true);
    let report = if running { report(backend, &link.id).await } else { None };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
    status_from(inspect.as_ref(), report.as_deref(), link, now)
}

// ---- Connect and disconnect --------------------------------------------------------------------

async fn gateway_state(backend: &Backend, id: &str) -> String {
    backend
        .run(vec!["exec".into(), gateway_name(id), "cat".into(), "/run/quayside/status".into()], QUERY_TIMEOUT)
        .await
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Polls the gateway's status until `done` says so, it fails, or `timeout` passes.
async fn wait_for(backend: &Backend, id: &str, done: impl Fn(&str) -> bool, timeout: Duration, what: &str) -> EngineResult<()> {
    let started = Instant::now();
    loop {
        let state = gateway_state(backend, id).await;
        if let Some(why) = state.strip_prefix("failed: ") {
            return Err(EngineError::Command { message: format!("The gateway couldn't start: {why}"), detail: None });
        }
        if done(&state) {
            return Ok(());
        }
        if state.is_empty()
            && let Some(gw) = inspect_gateway(backend, id).await
            && gw.pointer("/State/Running").and_then(Value::as_bool) == Some(false)
        {
            return Err(EngineError::Command {
                message: format!("The gateway container {} stopped before it was ready. Its logs say why.", gateway_name(id)),
                detail: None,
            });
        }
        if started.elapsed() > timeout {
            return Err(EngineError::Command {
                message: format!("The gateway didn't finish {what} within {} seconds. Its logs say what it's doing.", timeout.as_secs()),
                detail: None,
            });
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Writes `content` to `file` in the gateway's tmpfs through stdin, so secrets never appear in a
/// command line, the call log or the container's settings.
async fn deliver(backend: &Backend, id: &str, file: &str, content: &str) -> EngineResult<()> {
    let script = format!("umask 077; cat > /run/quayside/{file}.tmp && mv /run/quayside/{file}.tmp /run/quayside/{file}");
    backend
        .run_input(vec!["exec".into(), "--interactive".into(), gateway_name(id), "sh".into(), "-c".into(), script], content.as_bytes(), ACTION_TIMEOUT)
        .await
        .map(drop)
}

async fn subnet_of(backend: &Backend, network: &str) -> EngineResult<String> {
    let inspect = backend
        .inspect(ObjectType::Network, network)
        .await
        .map_err(|_| EngineError::InvalidInput(format!("The {network} network isn't on this engine. Create it, or edit the link to pick another.")))?;
    config::network_subnet(&inspect).ok_or_else(|| {
        EngineError::Unsupported(format!("The {network} network has no IPv4 subnet, so the gateway can't route for it. Choose a bridge network."))
    })
}

pub fn gateway_spec(kind: EngineKind, link: &CloudLink) -> RunSpec {
    RunSpec {
        image: GATEWAY_IMAGE.into(),
        name: Some(gateway_name(&link.id)),
        network: Some(link.network.clone()),
        cap_add: vec!["NET_ADMIN".into()],
        // WSL Containers can't set sysctls, and already forwards inside containers.
        sysctls: if kind == EngineKind::Wslc { Vec::new() } else { vec![("net.ipv4.ip_forward".into(), "1".into())] },
        tmpfs: vec!["/run/quayside".into()],
        labels: vec![crate::engine::EnvVar { key: LABEL.into(), value: link.id.clone() }],
        args: Some(vec!["sh".into(), "-c".into(), SCRIPT.replace('\r', ""), "sh".into(), link.protocol.word().into()]),
        ..RunSpec::default()
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectOutcome {
    pub status: LinkStatus,
    pub members: Vec<MemberResult>,
}

/// Starts (or restarts) the link's gateway, hands it its keys, waits for the tunnel to come up,
/// then routes every running container on the network through it.
pub async fn connect(backend: &Backend, link: &CloudLink, secrets: &Secrets) -> EngineResult<ConnectOutcome> {
    if let Support::Unsupported { reason } = support(backend.kind) {
        return Err(EngineError::Unsupported(reason));
    }
    let subnet = subnet_of(backend, &link.network).await?;
    let local = config::cidr(&subnet)?;
    for r in &link.remote_cidrs {
        if config::overlaps(local, config::cidr(r)?) {
            return Err(EngineError::InvalidInput(format!(
                "{r} overlaps {}'s own subnet {subnet}, so traffic for it would never leave. Use a network with another subnet.",
                link.network
            )));
        }
    }
    let tunnel = match link.protocol {
        Protocol::Wireguard => config::wireguard_conf(link, secrets)?,
        Protocol::Ipsec => config::swanctl_conf(link, &subnet, secrets)?,
    };
    let name = gateway_name(&link.id);
    let _ = backend.remove(ObjectType::Container, &name, true).await;
    backend.run_container(&gateway_spec(backend.kind, link)).await?;
    wait_for(backend, &link.id, |s| s == "waiting", INSTALL_TIMEOUT, "downloading its tools").await?;
    deliver(backend, &link.id, "tunnel.conf", &tunnel).await?;
    deliver(backend, &link.id, "config", &config::shell_config(link)).await?;
    wait_for(backend, &link.id, |s| s == "up", START_TIMEOUT, "starting the tunnel").await?;
    let members = apply(backend, link).await?;
    Ok(ConnectOutcome { status: status(backend, link).await, members })
}

/// Takes the routes and DNS back out of the network's containers, then removes the gateway.
pub async fn disconnect(backend: &Backend, link: &CloudLink) -> EngineResult<()> {
    let inspect = inspect_gateway(backend, &link.id).await;
    if let Some(ip) = inspect.as_ref().and_then(|c| ip_on(c, &link.network)) {
        for member in running_members(backend, &link.network).await.unwrap_or_default() {
            let _ = unapply_member(backend, link, &ip, &member).await;
        }
    }
    if inspect.is_some() {
        backend.remove(ObjectType::Container, &gateway_name(&link.id), true).await?;
    }
    if let Some(results) = RESULTS.lock_safe().as_mut() {
        results.remove(&link.id);
    }
    Ok(())
}

async fn running_members(backend: &Backend, network: &str) -> EngineResult<Vec<String>> {
    Ok(backend.network_members(network).await?.into_iter().filter(|m| m.running && !is_gateway(&m.name)).map(|m| m.name).collect())
}

fn helper_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{HELPER_PREFIX}route-{:x}{:x}", now_ms(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn container_operand(name: &str) -> EngineResult<String> {
    let name = name.trim_start_matches('/');
    if name.is_empty() || name.starts_with('-') || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput(format!("“{name}” isn't a container name.")));
    }
    Ok(name.to_string())
}

/// `run` arguments for a helper in `container`'s network namespace that runs `script` with the
/// gateway's address and the link's ranges as arguments.
pub fn helper_args(container: &str, script: &str, gateway_ip: &str, cidrs: &[String]) -> EngineResult<Vec<String>> {
    let mut args = vec![
        "run".to_string(),
        "--rm".into(),
        "--name".into(),
        helper_name(),
        "--label".into(),
        format!("{LABEL}.helper=route"),
        "--network".into(),
        format!("container:{}", container_operand(container)?),
        "--cap-add".into(),
        "NET_ADMIN".into(),
        GATEWAY_IMAGE.into(),
        "sh".into(),
        "-c".into(),
        script.into(),
        "sh".into(),
        gateway_ip.into(),
    ];
    args.extend(cidrs.iter().cloned());
    Ok(args)
}

fn dns_args(container: &str, script: &str, gateway_ip: &str) -> EngineResult<Vec<String>> {
    Ok(vec!["exec".into(), "--user".into(), "0".into(), container_operand(container)?, "sh".into(), "-c".into(), script.into(), "sh".into(), gateway_ip.into()])
}

async fn apply_member(backend: &Backend, link: &CloudLink, gateway_ip: &str, container: &str) -> MemberResult {
    let mut result = MemberResult { name: container.trim_start_matches('/').to_string(), routed: false, dns: None, note: None };
    match helper_args(container, ROUTE_SCRIPT, gateway_ip, &link.remote_cidrs) {
        Ok(args) => match backend.run(args, ACTION_TIMEOUT).await {
            Ok(_) => result.routed = true,
            Err(e) => result.note = Some(format!("Quayside couldn't add the route: {e}")),
        },
        Err(e) => result.note = Some(e.to_string()),
    }
    if !link.dns_servers.is_empty() {
        let ok = match dns_args(container, DNS_SCRIPT, gateway_ip) {
            Ok(args) => backend.run(args, ACTION_TIMEOUT).await.is_ok(),
            Err(_) => false,
        };
        result.dns = Some(ok);
        if !ok && result.note.is_none() {
            result.note = Some(format!(
                "It has no shell Quayside can use, so its DNS still goes to the engine. Recreate it with {gateway_ip} as its DNS server to resolve private names."
            ));
        }
    }
    result
}

async fn unapply_member(backend: &Backend, link: &CloudLink, gateway_ip: &str, container: &str) -> EngineResult<()> {
    backend.run(helper_args(container, UNROUTE_SCRIPT, gateway_ip, &link.remote_cidrs)?, ACTION_TIMEOUT).await?;
    if !link.dns_servers.is_empty() {
        let _ = backend.run(dns_args(container, UNDNS_SCRIPT, gateway_ip)?, ACTION_TIMEOUT).await;
    }
    Ok(())
}

fn remember(id: &str, members: &[MemberResult]) {
    RESULTS.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), members.to_vec());
}

/// Routes every running container on the link's network through its gateway, in parallel.
pub async fn apply(backend: &Backend, link: &CloudLink) -> EngineResult<Vec<MemberResult>> {
    let inspect = inspect_gateway(backend, &link.id).await;
    let ip = inspect.as_ref().filter(|c| c.pointer("/State/Running").and_then(Value::as_bool) == Some(true)).and_then(|c| ip_on(c, &link.network));
    let Some(ip) = ip else { return Err(EngineError::InvalidInput("The gateway isn't running. Connect first.".into())) };
    let mut tasks = tokio::task::JoinSet::new();
    for member in running_members(backend, &link.network).await? {
        let (backend, link, ip) = (backend.clone(), link.clone(), ip.clone());
        tasks.spawn(async move { apply_member(&backend, &link, &ip, &member).await });
    }
    let mut results: Vec<MemberResult> = tasks.join_all().await;
    results.sort_by(|a, b| a.name.cmp(&b.name));
    remember(&link.id, &results);
    Ok(results)
}

/// A container that starts on a connected link's network gets its route and DNS, too.
pub fn on_engine_event(app: &AppHandle, event: &EngineEvent) {
    if event.object_type != "container" || event.action.split([':', ' ']).next() != Some("start") {
        return;
    }
    let name = event.name.clone().unwrap_or_default();
    if is_gateway(&name) || name.starts_with(HELPER_PREFIX) {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else { return };
    let links: Vec<CloudLink> = load(&state.data_dir()).into_iter().filter(|l| l.engine == event.engine).collect();
    if links.is_empty() {
        return;
    }
    let Ok(backend) = state.backend_for(event.engine) else { return };
    let id = event.id.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(container) = backend.inspect(ObjectType::Container, &id).await else { return };
        let name = text(container.get("Name")).unwrap_or(id).trim_start_matches('/').to_string();
        for link in links {
            if ip_on(&container, &link.network).is_none() {
                continue;
            }
            let Some(gw) = inspect_gateway(&backend, &link.id).await else { continue };
            let Some(ip) = ip_on(&gw, &link.network).filter(|_| gw.pointer("/State/Running").and_then(Value::as_bool) == Some(true)) else { continue };
            let result = apply_member(&backend, &link, &ip, &name).await;
            let mut results = RESULTS.lock_safe();
            let list = results.get_or_insert_with(HashMap::new).entry(link.id.clone()).or_default();
            list.retain(|r| r.name != result.name);
            list.push(result);
            list.sort_by(|a, b| a.name.cmp(&b.name));
        }
    });
}

// ---- Commands ----------------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    #[serde(flatten)]
    pub link: CloudLink,
    pub status: LinkStatus,
    pub has_preshared_key: bool,
    pub members: Vec<MemberResult>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CloudNetworks {
    #[serde(flatten)]
    pub support: Support,
    pub links: Vec<LinkView>,
}

#[crate::telemetry::command]
pub async fn cloudnet_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<CloudNetworks> {
    let links: Vec<CloudLink> = load(&state.data_dir()).into_iter().filter(|l| l.engine == engine).collect();
    let backend = state.backend_for(engine).ok();
    let mut views = Vec::new();
    for link in links {
        let status = match &backend {
            Some(b) => status(b, &link).await,
            None => LinkStatus::stopped(None),
        };
        let has_preshared_key = link.protocol == Protocol::Wireguard && read_secret(&link.id, "preshared-key").ok().flatten().is_some();
        let members = if status.state == LinkState::Stopped {
            Vec::new()
        } else {
            RESULTS.lock_safe().as_ref().and_then(|r| r.get(&link.id).cloned()).unwrap_or_default()
        };
        views.push(LinkView { link, status, has_preshared_key, members });
    }
    Ok(CloudNetworks { support: support(engine), links: views })
}

#[crate::telemetry::command]
pub async fn cloudnet_save(state: State<'_, AppState>, engine: EngineKind, draft: LinkDraft) -> EngineResult<CloudLink> {
    save(&state.data_dir(), engine, &draft)
}

#[crate::telemetry::command]
pub async fn cloudnet_connect(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<ConnectOutcome> {
    let link = find(&state.data_dir(), engine, &id)?;
    let backend = state.backend_for(engine)?;
    connect(&backend, &link, &read_secrets(&link.id)?).await
}

#[crate::telemetry::command]
pub async fn cloudnet_disconnect(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<()> {
    let link = find(&state.data_dir(), engine, &id)?;
    disconnect(&state.backend_for(engine)?, &link).await
}

#[crate::telemetry::command]
pub async fn cloudnet_apply(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<Vec<MemberResult>> {
    let link = find(&state.data_dir(), engine, &id)?;
    apply(&state.backend_for(engine)?, &link).await
}

#[crate::telemetry::command]
pub async fn cloudnet_delete(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<()> {
    let link = find(&state.data_dir(), engine, &id)?;
    if let Ok(backend) = state.backend_for(engine) {
        disconnect(&backend, &link).await?;
    }
    remove_saved(&state.data_dir(), engine, &id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloudnet::config::Provider;

    fn link(protocol: Protocol) -> CloudLink {
        CloudLink {
            id: "18f0a1b2c3d40001".into(),
            name: "Azure dev".into(),
            engine: EngineKind::Docker,
            network: "shop_default".into(),
            provider: Provider::Azure,
            protocol,
            endpoint: "relay.example.com:51820".into(),
            remote_cidrs: vec!["10.1.0.0/16".into()],
            dns_servers: vec![],
            dns_domains: vec![],
            tunnel_address: Some("10.99.0.2/32".into()),
            peer_public_key: Some("/LkxjUCXo8nxp34eWmuWjewJ8vyMmWnZlqPVSThhx1A=".into()),
            public_key: Some("C6cij6gNH1aABY+I7yhtkZLk263AR8yDCUCFiSlqgA0=".into()),
            local_id: None,
            remote_id: None,
            created_ms: 1,
        }
    }

    fn running(ip: &str) -> Value {
        serde_json::json!({"State": {"Running": true}, "NetworkSettings": {"Networks": {"shop_default": {"IPAddress": ip}}}})
    }

    #[test]
    fn status_says_how_far_the_gateway_got() {
        let wg = link(Protocol::Wireguard);
        assert_eq!(status_from(None, None, &wg, 0).state, LinkState::Stopped);
        let stopped = serde_json::json!({"State": {"Running": false}});
        assert!(status_from(Some(&stopped), None, &wg, 0).message.unwrap().contains("Connect again"));

        let gw = running("172.18.0.5");
        let s = status_from(Some(&gw), Some("up\n@@\nKEY\t1000\nKEY\t10\t20\n"), &wg, 1060);
        assert_eq!((s.state, s.gateway_ip.as_deref(), s.handshake_secs_ago, s.rx_bytes), (LinkState::Connected, Some("172.18.0.5"), Some(60), Some(10)));
        assert_eq!(status_from(Some(&gw), Some("up\n@@\nKEY\t1000\n"), &wg, 1000 + HANDSHAKE_FRESH_SECS).state, LinkState::Connecting);
        assert_eq!(status_from(Some(&gw), Some("up\n@@\nKEY\t0\n"), &wg, 5).state, LinkState::Connecting);

        let failed = status_from(Some(&gw), Some("failed: this engine's Linux kernel has no WireGuard module.\n@@\n"), &wg, 0);
        assert_eq!((failed.state, failed.message.as_deref()), (LinkState::Failed, Some("This engine's Linux kernel has no WireGuard module.")));
        assert_eq!(status_from(Some(&gw), Some("installing\n@@\n"), &wg, 0).state, LinkState::Starting);

        let ipsec = link(Protocol::Ipsec);
        assert_eq!(status_from(Some(&gw), Some("up\n@@\n"), &ipsec, 0).state, LinkState::Connecting);
        assert_eq!(
            status_from(Some(&gw), Some("up\n@@\nq: #1, ESTABLISHED, IKEv2\n  q: #1, reqid 1, INSTALLED, TUNNEL\n"), &ipsec, 0).state,
            LinkState::Connected
        );
    }

    #[test]
    fn the_gateway_starts_with_no_secrets_and_only_the_rights_it_needs() {
        let wg = link(Protocol::Wireguard);
        let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: vec![] };
        let args = docker.args_run(&gateway_spec(EngineKind::Docker, &wg)).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("--name quayside-gw-18f0a1b2c3d40001"));
        assert!(joined.contains("--network shop_default") && joined.contains("--cap-add NET_ADMIN") && joined.contains("--tmpfs /run/quayside"));
        assert!(joined.contains("--sysctl net.ipv4.ip_forward=1"));
        assert!(!joined.contains("--privileged") && !joined.contains("--restart"));
        assert_eq!(args.last().map(String::as_str), Some("wireguard"));
        assert!(!args.iter().any(|a| a.contains('\r')));
        // WSL Containers can't take sysctls; its containers forward already.
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc".into(), prefix: vec![] };
        assert!(!wslc.args_run(&gateway_spec(EngineKind::Wslc, &wg)).unwrap().iter().any(|a| a == "--sysctl"));
    }

    #[test]
    fn helpers_join_the_container_and_take_values_as_arguments() {
        let args = helper_args("/shop-web-1", ROUTE_SCRIPT, "172.18.0.5", &["10.1.0.0/16".into(), "10.2.0.0/16".into()]).unwrap();
        assert!(args.windows(2).any(|w| w == ["--network", "container:shop-web-1"]));
        assert!(args[3].starts_with(HELPER_PREFIX));
        assert_eq!(args[args.len() - 3..], ["172.18.0.5", "10.1.0.0/16", "10.2.0.0/16"]);
        assert!(helper_args("web;reboot", ROUTE_SCRIPT, "1.2.3.4", &[]).is_err());
        assert!(helper_args("--privileged", ROUTE_SCRIPT, "1.2.3.4", &[]).is_err());
    }

    #[test]
    fn apple_says_why_it_cant() {
        assert!(matches!(support(EngineKind::Apple), Support::Unsupported { reason } if reason.contains("Docker Engine or Podman")));
        for kind in [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman] {
            assert_eq!(support(kind), Support::Available);
        }
    }

    #[test]
    fn the_first_shipped_file_still_loads() {
        let links: Vec<CloudLink> = crate::persist::fixtures::load("v0.9.0/cloud-networks.json");
        assert_eq!(links.len(), 2);
        assert_eq!((links[0].protocol, links[0].public_key.is_some()), (Protocol::Wireguard, true));
        assert_eq!((links[1].protocol, links[1].local_id.as_deref()), (Protocol::Ipsec, Some("203.0.113.7")));
    }
}
