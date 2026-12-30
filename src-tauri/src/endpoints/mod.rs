//! Endpoints: every port published to this computer, in one list. A container's published ports
//! (a plain container, a service in a Compose app, or a sandbox) and the Kubernetes port-forwards
//! Quayside keeps running each become an `Endpoint`, with a `Target` saying what's behind it.
//! Local domain names (w3-local-domains) join as another kind of target. The Ports page, the
//! `list_endpoints` MCP tool and the command line all read this model.
//!
//! - `probe`: what answers at an endpoint (HTTP with the page's title, HTTPS, another TCP
//!   protocol, or nothing), asked over loopback only, at most eight at once, a second each.
//! - `owners`: which program holds a host port, from the OS's own socket tables.
//! - `reserved`: the port ranges Windows keeps from every program, cached for five minutes.
//!
//! The window passes in the container list it already has, so the Ports page costs no engine call
//! of its own. `collect` lists the containers itself, for callers without a list: agents, and the
//! `quayside ports` command once the command line lands (docs/specs/w1-cli.md).

pub mod inside;
pub mod owners;
pub mod probe;
pub mod reserved;

#[cfg(test)]
mod live;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    path::Path,
};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, PortBinding},
    },
    kube::{Forward, ForwardState, Forwards},
    sandbox::Sandbox,
    state::AppState,
};

/// The most containers the window may send; far more than any engine runs.
const MAX_CONTAINERS: usize = 5000;
/// The most ports one container may publish here. Docker caps a range at 64 ports already.
const MAX_PORTS: usize = 1024;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    /// `tcp` or `udp` as engines write them; anything else (sctp) isn't an endpoint Quayside shows.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "tcp" => Some(Protocol::Tcp),
            "udp" => Some(Protocol::Udp),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
        }
    }
}

/// Who can connect to an endpoint.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reach {
    /// Published on every interface (`0.0.0.0` or `::`): other computers on the network can
    /// connect too, unless a firewall stops them.
    Everywhere,
    /// Published on a loopback address: only programs on this computer.
    ThisComputer,
    /// Published on one of this computer's other addresses.
    Address,
}

/// Whether the endpoint's program can answer now.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Live,
    /// A paused container keeps its ports published, but nothing behind them answers.
    Paused,
    Restarting,
    /// A port-forward that kubectl hasn't opened yet.
    Starting,
}

/// What's behind an endpoint. New kinds (a local domain name) are added as variants; the UI shows
/// a kind it doesn't know by its address alone.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Target {
    /// A container's port.
    Container { id: String, name: String, image: String, port: u16 },
    /// A service's container in a Compose app.
    Service { app: String, service: String, container_id: String, container: String, image: String, port: u16 },
    /// A sandbox's container. Sandboxes publish nothing today; one that does shows here.
    Sandbox { id: String, name: String, container_id: String, port: u16 },
    /// A `kubectl port-forward` Quayside keeps running.
    Forward { id: String, context: String, namespace: String, resource: String, port: u16 },
    /// Quayside's own listener for local domains (`crate::domains`), which opens containers by
    /// name. `port` is the listener's own.
    Domains { names: usize, https: bool, port: u16 },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    /// Stable while the thing behind it lives: `<engine>:<container>:<port>/<protocol>`, or
    /// `forward:<id>`.
    pub id: String,
    /// Where a program on this computer reaches it: `localhost:8080`, `[::1]:8080`, or the one
    /// address it's published on.
    pub address: String,
    /// The address it was published on, as the engine reported it.
    pub host_ip: Option<String>,
    pub host_port: u16,
    pub protocol: Protocol,
    pub reach: Reach,
    pub phase: Phase,
    pub target: Target,
    /// The engine that publishes it; none for a port-forward, which kubectl runs.
    pub engine: Option<EngineKind>,
    /// The loopback address `probe` asks (`127.0.0.1:8080`), or none when it isn't asked: UDP,
    /// a port published on one other address, or a program that can't answer now.
    pub check: Option<String>,
    /// On a remote engine: the port on its host, and its forward to this computer when there is
    /// one (`engine::remote::ports::localize`). None on this computer's engines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<crate::engine::remote::ports::RemoteSide>,
}

/// Where a program on this computer reaches a port published on `ip`, who else can, and the
/// loopback address that reaches the same listener.
pub fn address(ip: Option<&str>, port: u16) -> (String, Reach, Option<String>) {
    let ip = ip.map(|ip| ip.trim().trim_matches(['[', ']'])).filter(|ip| !ip.is_empty());
    match ip {
        None | Some("0.0.0.0" | "*") => (format!("localhost:{port}"), Reach::Everywhere, Some(format!("127.0.0.1:{port}"))),
        Some("::") => (format!("localhost:{port}"), Reach::Everywhere, Some(format!("[::1]:{port}"))),
        Some(ip) => match ip.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) if v4.is_loopback() => (format!("localhost:{port}"), Reach::ThisComputer, Some(format!("{v4}:{port}"))),
            Ok(IpAddr::V6(v6)) if v6.is_loopback() => (format!("[{v6}]:{port}"), Reach::ThisComputer, Some(format!("[{v6}]:{port}"))),
            Ok(IpAddr::V4(v4)) => (format!("{v4}:{port}"), Reach::Address, None),
            Ok(IpAddr::V6(v6)) => (format!("[{v6}]:{port}"), Reach::Address, None),
            Err(_) => (format!("{ip}:{port}"), Reach::Address, None),
        },
    }
}

fn engine_key(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
        EngineKind::WindowsContainers => "windows",
    }
}

/// A host address as a bind sees it: every interface, in either family, is one.
fn any_address(ip: Option<&str>) -> String {
    match ip.map(|ip| ip.trim().trim_matches(['[', ']'])) {
        None | Some("" | "0.0.0.0" | "::" | "*") => String::new(),
        Some(ip) => ip.to_string(),
    }
}

/// Podman's name for a pod's infra container: the pod ID's first 12 characters, then `-infra`.
pub fn is_infra(name: &str) -> bool {
    name.strip_suffix("-infra").is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Every endpoint: the published ports of `engine`'s containers that hold them now (running,
/// paused or restarting), and Quayside's port-forwards. Sorted by host port.
pub fn build(engine: Option<EngineKind>, containers: &[Container], sandboxes: &[Sandbox], forwards: &[Forward]) -> Vec<Endpoint> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    // An address and port is bound once. Podman reports a pod's ports on every container in it,
    // which share the infra container's network: that's one endpoint, kept on the infra container.
    let mut bound: BTreeMap<(String, u16, Protocol), usize> = BTreeMap::new();
    if let Some(engine) = engine {
        for c in containers {
            let phase = match c.state {
                ContainerState::Running => Phase::Live,
                ContainerState::Paused => Phase::Paused,
                ContainerState::Restarting => Phase::Restarting,
                _ => continue,
            };
            let sandbox = sandboxes
                .iter()
                .find(|s| s.engine == engine && (crate::sandbox::container_name(&s.id) == c.name || crate::sandbox::ports::forwards_for(&s.id, &c.name)));
            for p in c.ports.iter().take(MAX_PORTS) {
                let (Some(host_port), Some(protocol)) = (p.host_port, Protocol::parse(&p.protocol)) else { continue };
                // Engines list one binding per address family; they're one endpoint.
                if host_port == 0 || !seen.insert((c.id.clone(), host_port, protocol)) {
                    continue;
                }
                let endpoint = container_endpoint(engine, c, p, host_port, protocol, phase, sandbox);
                match bound.get(&(any_address(p.host_ip.as_deref()), host_port, protocol)) {
                    Some(&at) if is_infra(&c.name) => out[at] = endpoint,
                    Some(_) => {}
                    None => {
                        bound.insert((any_address(p.host_ip.as_deref()), host_port, protocol), out.len());
                        out.push(endpoint);
                    }
                }
            }
        }
    }
    for f in forwards {
        let Some(port) = f.local_port.filter(|p| *p != 0) else { continue };
        let (address, reach, check) = address(Some("127.0.0.1"), port);
        let phase = if f.state == ForwardState::Running { Phase::Live } else { Phase::Starting };
        out.push(Endpoint {
            id: format!("forward:{}", f.id),
            address,
            host_ip: Some("127.0.0.1".into()),
            host_port: port,
            protocol: Protocol::Tcp,
            reach,
            phase,
            target: Target::Forward {
                id: f.id.clone(),
                context: f.context.clone(),
                namespace: f.namespace.clone(),
                resource: f.target.clone(),
                port: f.remote_port,
            },
            engine: None,
            check: check.filter(|_| phase == Phase::Live),
            remote: None,
        });
    }
    out.sort_by(|a, b| (a.host_port, a.protocol, &a.id).cmp(&(b.host_port, b.protocol, &b.id)));
    out
}

fn container_endpoint(
    engine: EngineKind,
    c: &Container,
    p: &PortBinding,
    host_port: u16,
    protocol: Protocol,
    phase: Phase,
    sandbox: Option<&Sandbox>,
) -> Endpoint {
    let (address, reach, check) = address(p.host_ip.as_deref(), host_port);
    let port = p.container_port;
    let target = match (sandbox, c.compose_project.as_deref(), c.compose_service.as_deref()) {
        (Some(s), _, _) => Target::Sandbox { id: s.id.clone(), name: s.name.clone(), container_id: c.id.clone(), port },
        (None, Some(app), Some(service)) if !app.is_empty() && !service.is_empty() => Target::Service {
            app: app.to_string(),
            service: service.to_string(),
            container_id: c.id.clone(),
            container: c.name.clone(),
            image: c.image.clone(),
            port,
        },
        _ => Target::Container { id: c.id.clone(), name: c.name.clone(), image: c.image.clone(), port },
    };
    let short: String = c.id.chars().take(12).collect();
    Endpoint {
        id: format!("{}:{short}:{host_port}/{}", engine_key(engine), protocol.as_str()),
        address,
        host_ip: p.host_ip.clone(),
        host_port,
        protocol,
        reach,
        phase,
        target,
        engine: Some(engine),
        check: check.filter(|_| protocol == Protocol::Tcp && phase == Phase::Live),
        remote: None,
    }
}

// ───────────── For callers without a container list ─────────────

/// One endpoint with what answers at it and who holds its host port, as `list_endpoints` and
/// `quayside ports` report it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    #[serde(flatten)]
    pub endpoint: Endpoint,
    /// None when it wasn't asked (see `Endpoint::check`).
    pub answer: Option<probe::Answer>,
    /// The programs listening on its host port.
    pub held_by: Vec<owners::Owner>,
}

/// Everything about one host port, whether or not anything publishes it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PortReport {
    pub port: u16,
    pub endpoints: Vec<Listing>,
    pub held_by: Vec<owners::Owner>,
    /// The range Windows reserved that keeps programs off it, when one does.
    pub reserved: Option<reserved::Range>,
    /// Nothing publishes it or listens on it, and Windows hasn't reserved it.
    pub free: bool,
}

/// Every endpoint on the active engine and Quayside's port-forwards, with what answers at each and
/// which program holds each host port. Lists containers through the engine.
pub async fn collect(backend: Option<&Backend>, data_dir: &Path, forwards: &[Forward]) -> EngineResult<Vec<Listing>> {
    let containers = match backend {
        Some(b) => b.containers().await?,
        None => Vec::new(),
    };
    let mut endpoints = build(backend.map(|b| b.kind), &containers, &crate::sandbox::load(data_dir), forwards);
    // A remote engine's ports are where it is, unless they're forwarded here.
    crate::engine::remote::ports::localize(&mut endpoints, backend.and_then(Backend::remote).as_ref());
    crate::domains::add_endpoints(&mut endpoints);
    Ok(described(endpoints).await)
}

/// What answers at each endpoint and who holds its port, asked side by side.
pub async fn described(endpoints: Vec<Endpoint>) -> Vec<Listing> {
    let mut held_at: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &endpoints {
        if let Some(check) = &e.check {
            held_at.entry(check).or_default().push(&e.id);
        }
    }
    let (checks, owners): (Vec<String>, Vec<String>) =
        held_at.into_iter().take(probe::MAX_CHECKS).map(|(check, mut ids)| (check.to_string(), owner_of(&mut ids))).unzip();
    let ports: Vec<u16> = endpoints.iter().map(|e| e.host_port).collect::<BTreeSet<_>>().into_iter().take(owners::MAX_PORTS).collect();
    let targets = probe::parse_asked(&checks, &owners).unwrap_or_default();
    let (answers, held) = tokio::join!(probe::probe_all(&targets, false), owners::owners(&ports));
    let answers: BTreeMap<String, probe::Answer> = answers.into_iter().map(|p| (p.check, p.answer)).collect();
    let held = held.unwrap_or_default();
    endpoints
        .into_iter()
        .map(|e| Listing {
            answer: e.check.as_ref().and_then(|c| answers.get(c).cloned()),
            held_by: held.iter().filter(|o| o.port == e.host_port && o.protocol == e.protocol).cloned().collect(),
            endpoint: e,
        })
        .collect()
}

/// One host port: the endpoints that publish it, the programs listening on it, and the range
/// Windows reserved around it.
pub async fn port_report(listings: Vec<Listing>, port: u16) -> PortReport {
    let endpoints: Vec<Listing> = listings.into_iter().filter(|l| l.endpoint.host_port == port).collect();
    let ports = [port];
    let (held, ranges) = tokio::join!(owners::owners(&ports), reserved::excluded(false));
    let held_by = held.unwrap_or_default();
    let reserved = reserved::blocking(&ranges.ranges, port).cloned();
    let free = endpoints.is_empty() && held_by.is_empty() && reserved.is_none();
    PortReport { port, endpoints, held_by, reserved, free }
}

// ───────────── Commands ─────────────

/// What the window sends of each container: the shape `containers_list` returns, of which only
/// these fields are read.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub image: String,
    pub state: String,
    #[serde(default)]
    pub ports: Vec<ListedPort>,
    #[serde(default)]
    pub compose_project: Option<String>,
    #[serde(default)]
    pub compose_service: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ListedPort {
    #[serde(default)]
    pub host_ip: Option<String>,
    #[serde(default)]
    pub host_port: Option<u16>,
    pub container_port: u16,
    #[serde(default)]
    pub protocol: String,
}

impl Listed {
    fn into_container(self) -> Container {
        Container {
            id: self.id,
            name: self.name,
            image: self.image,
            command: None,
            state: ContainerState::parse(&self.state),
            health: None,
            status: String::new(),
            created_at: None,
            ports: self
                .ports
                .into_iter()
                .map(|p| PortBinding { host_ip: p.host_ip, host_port: p.host_port, container_port: p.container_port, protocol: p.protocol })
                .collect(),
            compose_project: self.compose_project,
            compose_service: self.compose_service,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }
}

/// The Ports page's list: the published ports of the containers the window already has (so the
/// page costs no engine call of its own), with Quayside's port-forwards and its sandboxes' names.
#[crate::telemetry::command]
pub fn endpoints_list(state: State<'_, AppState>, forwards: State<'_, Forwards>, engine: EngineKind, containers: Vec<Listed>) -> EngineResult<Vec<Endpoint>> {
    if containers.len() > MAX_CONTAINERS {
        return Err(EngineError::InvalidInput(format!("Quayside lists the ports of at most {MAX_CONTAINERS} containers at once.")));
    }
    let containers: Vec<Container> = containers.into_iter().map(Listed::into_container).collect();
    let mut list = build(Some(engine), &containers, &crate::sandbox::load(&state.data_dir()), &forwards.list());
    // A remote engine's ports are where it is, unless they're forwarded here.
    let remote = state.active().filter(|a| a.kind == engine).and_then(|a| a.remote);
    crate::engine::remote::ports::localize(&mut list, remote.as_ref());
    crate::domains::add_endpoints(&mut list);
    Ok(list)
}

/// Who holds an address, as its answer is kept: the ids of the endpoints there, in order, the way
/// the window joins them (`src/lib/endpoints.ts`).
fn owner_of(ids: &mut [&str]) -> String {
    ids.sort_unstable();
    ids.join(" ")
}

/// What answers at each of `checks` (loopback addresses from `Endpoint::check`), with who holds
/// each (`owners`, the endpoints' ids, in the same order). Answers from the last 55 seconds for the
/// same address and owner are reused unless `fresh` is set.
#[crate::telemetry::command]
pub async fn endpoints_probe(checks: Vec<String>, fresh: bool, owners: Option<Vec<String>>) -> EngineResult<Vec<probe::Probe>> {
    let targets = probe::parse_asked(&checks, owners.as_deref().unwrap_or_default())?;
    let detail = format!("{} addresses", targets.len());
    Ok(crate::telemetry::step("endpoints.probe", detail, probe::probe_all(&targets, fresh)).await)
}

/// The programs listening on each of `ports`, TCP and UDP.
#[crate::telemetry::command]
pub async fn host_port_owners(ports: Vec<u16>) -> EngineResult<Vec<owners::Owner>> {
    if ports.len() > owners::MAX_PORTS {
        return Err(EngineError::InvalidInput(format!("Ask about at most {} ports at once.", owners::MAX_PORTS)));
    }
    owners::owners(&ports).await
}

/// The TCP port ranges Windows reserved, read again when `refresh` is set and otherwise kept for
/// five minutes. Elsewhere, nothing.
#[crate::telemetry::command]
pub async fn excluded_port_ranges(refresh: Option<bool>) -> EngineResult<reserved::Reserved> {
    Ok(reserved::excluded(refresh.unwrap_or(false)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(ip: Option<&str>, host: Option<u16>, container: u16, protocol: &str) -> PortBinding {
        PortBinding { host_ip: ip.map(str::to_string), host_port: host, container_port: container, protocol: protocol.into() }
    }

    fn container(id: &str, name: &str, state: ContainerState, ports: Vec<PortBinding>, app: Option<(&str, &str)>) -> Container {
        let mut c = Listed {
            id: id.into(),
            name: name.into(),
            image: "nginx:1.29-alpine".into(),
            state: "running".into(),
            ports: Vec::new(),
            compose_project: app.map(|a| a.0.into()),
            compose_service: app.map(|a| a.1.into()),
        }
        .into_container();
        c.state = state;
        c.ports = ports;
        c
    }

    fn sandbox(id: &str, name: &str) -> Sandbox {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "engine": "docker", "image": "python:3.13-slim", "runtime": "runsc", "isolation": "gvisor", "network": { "mode": "off" }, "createdMs": 0
        }))
        .unwrap()
    }

    fn forward(id: &str, local: Option<u16>, state: ForwardState) -> Forward {
        Forward { id: id.into(), context: "kind-dev".into(), namespace: "shop".into(), target: "service/web".into(), remote_port: 80, local_port: local, state }
    }

    #[test]
    fn addresses_say_who_can_connect_and_where_to_ask() {
        assert_eq!(address(None, 8080), ("localhost:8080".into(), Reach::Everywhere, Some("127.0.0.1:8080".into())));
        assert_eq!(address(Some("0.0.0.0"), 8080).1, Reach::Everywhere);
        assert_eq!(address(Some("::"), 8080), ("localhost:8080".into(), Reach::Everywhere, Some("[::1]:8080".into())));
        assert_eq!(address(Some("127.0.0.1"), 5432), ("localhost:5432".into(), Reach::ThisComputer, Some("127.0.0.1:5432".into())));
        assert_eq!(address(Some("[::1]"), 3000), ("[::1]:3000".into(), Reach::ThisComputer, Some("[::1]:3000".into())));
        assert_eq!(address(Some("192.168.1.20"), 8080), ("192.168.1.20:8080".into(), Reach::Address, None));
    }

    #[test]
    fn containers_services_sandboxes_and_forwards_become_endpoints() {
        let containers = vec![
            container("aaaaaaaaaaaa1111", "shop-web-1", ContainerState::Running, vec![binding(Some("0.0.0.0"), Some(8080), 80, "tcp")], Some(("shop", "web"))),
            container(
                "bbbbbbbbbbbb2222",
                "aspire-dashboard",
                ContainerState::Running,
                vec![
                    binding(Some("0.0.0.0"), Some(18888), 18888, "tcp"),
                    binding(Some("0.0.0.0"), Some(4317), 18889, "tcp"),
                    binding(None, None, 18890, "tcp"),
                ],
                None,
            ),
            container("cccccccccccc3333", "quayside-sbx-5e6f7a8b", ContainerState::Paused, vec![binding(Some("127.0.0.1"), Some(9000), 9000, "tcp")], None),
            container("dddddddddddd4444", "scratchpad", ContainerState::Exited, vec![binding(None, Some(7000), 7000, "tcp")], None),
            container("eeeeeeeeeeee5555", "dns", ContainerState::Running, vec![binding(Some("127.0.0.1"), Some(5353), 53, "udp")], None),
        ];
        let list = build(Some(EngineKind::Docker), &containers, &[sandbox("5e6f7a8b", "untrusted-pr")], &[forward("pf-1", Some(53817), ForwardState::Running)]);
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "docker:bbbbbbbbbbbb:4317/tcp",
                "docker:eeeeeeeeeeee:5353/udp",
                "docker:aaaaaaaaaaaa:8080/tcp",
                "docker:cccccccccccc:9000/tcp",
                "docker:bbbbbbbbbbbb:18888/tcp",
                "forward:pf-1"
            ],
            "sorted by port; a stopped container and an unpublished port aren't endpoints"
        );
        let web = &list[2];
        assert_eq!(
            web.target,
            Target::Service {
                app: "shop".into(),
                service: "web".into(),
                container_id: "aaaaaaaaaaaa1111".into(),
                container: "shop-web-1".into(),
                image: "nginx:1.29-alpine".into(),
                port: 80
            }
        );
        assert_eq!((web.check.as_deref(), web.reach), (Some("127.0.0.1:8080"), Reach::Everywhere));
        let udp = &list[1];
        assert_eq!((udp.protocol, udp.check.as_deref()), (Protocol::Udp, None), "UDP isn't asked");
        let sandboxed = &list[3];
        assert!(matches!(&sandboxed.target, Target::Sandbox { name, .. } if name == "untrusted-pr"), "{:?}", sandboxed.target);
        assert_eq!((sandboxed.phase, sandboxed.check.as_deref()), (Phase::Paused, None), "a paused container can't answer");
        let forwarded = &list[5];
        assert_eq!((forwarded.engine, forwarded.reach, forwarded.address.as_str()), (None, Reach::ThisComputer, "localhost:53817"));
        assert_eq!(
            forwarded.target,
            Target::Forward { id: "pf-1".into(), context: "kind-dev".into(), namespace: "shop".into(), resource: "service/web".into(), port: 80 }
        );
    }

    #[test]
    fn a_binding_per_address_family_is_one_endpoint() {
        let c = container(
            "aaaaaaaaaaaa1111",
            "web",
            ContainerState::Running,
            vec![binding(Some("0.0.0.0"), Some(8080), 80, "tcp"), binding(Some("::"), Some(8080), 80, "tcp"), binding(Some("0.0.0.0"), Some(8080), 80, "udp")],
            None,
        );
        let list = build(Some(EngineKind::Podman), &[c], &[], &[]);
        assert_eq!(list.iter().map(|e| (e.host_port, e.protocol)).collect::<Vec<_>>(), [(8080, Protocol::Tcp), (8080, Protocol::Udp)]);
    }

    #[test]
    fn a_pods_port_is_one_endpoint_on_its_infra_container() {
        // Podman lists the pod's ports on each of its containers, the infra container among them.
        let published = || vec![binding(Some("127.0.0.1"), Some(8085), 8080, "tcp")];
        let containers = vec![
            container("aaaaaaaaaaaa1111", "ledger-api", ContainerState::Running, published(), None),
            container("bbbbbbbbbbbb2222", "7f3a9c1e2b4d-infra", ContainerState::Running, published(), None),
            container("cccccccccccc3333", "ledger-db", ContainerState::Running, published(), None),
            container("dddddddddddd4444", "other", ContainerState::Running, vec![binding(Some("127.0.0.2"), Some(8085), 80, "tcp")], None),
        ];
        let list = build(Some(EngineKind::Podman), &containers, &[], &[]);
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["podman:bbbbbbbbbbbb:8085/tcp", "podman:dddddddddddd:8085/tcp"], "one endpoint for the pod; another address is another endpoint");
        assert!(is_infra("7f3a9c1e2b4d-infra") && !is_infra("ledger-infra") && !is_infra("7F3A9C1E2B4D-infra"));
    }

    #[test]
    fn a_forward_kubectl_hasnt_opened_yet_isnt_asked() {
        let list = build(None, &[], &[], &[forward("pf-2", Some(18080), ForwardState::Starting), forward("pf-3", None, ForwardState::Starting)]);
        assert_eq!(list.len(), 1, "a forward without its port yet has no endpoint");
        assert_eq!((list[0].phase, list[0].check.as_deref()), (Phase::Starting, None));
    }

    #[test]
    fn the_window_sends_what_containers_list_returns() {
        let sent = serde_json::json!([{
            "id": "aaaaaaaaaaaa1111", "name": "shop-api-1", "image": "shop-api:latest", "command": "node", "state": "running", "health": "healthy",
            "status": "Up 3 hours", "createdAt": 1, "networks": ["shop_backend"], "composeProject": "shop", "composeService": "api",
            "ports": [{ "hostIp": "0.0.0.0", "hostPort": 3000, "containerPort": 3000, "protocol": "tcp" }, { "hostIp": null, "hostPort": null, "containerPort": 9229, "protocol": "tcp" }]
        }]);
        let listed: Vec<Listed> = serde_json::from_value(sent).unwrap();
        let containers: Vec<Container> = listed.into_iter().map(Listed::into_container).collect();
        let list = build(Some(EngineKind::Wslc), &containers, &[], &[]);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), list[0].address.as_str()), ("wslc:aaaaaaaaaaaa:3000/tcp", "localhost:3000"));
        assert!(matches!(&list[0].target, Target::Service { app, service, .. } if app == "shop" && service == "api"));
    }
}
