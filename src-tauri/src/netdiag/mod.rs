//! Network diagnostics: known-failure findings from inspect data, nginx proxy checks, and traces
//! that probe from inside a container's own network namespace through a short-lived helper.

pub mod caddy;
pub mod compose;
pub mod connections;
pub mod doctor;
pub mod facts;
pub mod findings;
pub mod nginx;
pub mod trace;
pub mod traefik;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr, TcpStream},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli,
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
        volumes::{HELPER_PREFIX, HELPER_PULL, is_helper},
    },
    state::AppState,
};
use facts::{ContainerFacts, Topology};
use findings::{Finding, cli_name, is_loopback};
use trace::*;

/// How long one probe may run; the scripts time their own commands out well before this.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const CONFIG_FILE_LIMIT: u64 = 256 << 10;
const CONFIG_MAX_FILES: usize = 32;

fn inspect_args(kind: EngineKind, object: &str, ids: Vec<String>) -> Vec<String> {
    let mut args: Vec<String> = match (kind, object) {
        (EngineKind::Podman, _) | (_, "network") => vec![object.into(), "inspect".into()],
        _ => vec!["inspect".into(), "--type".into(), object.into()],
    };
    args.extend(ids.into_iter().filter_map(|id| operand(&id, "name").ok()));
    args
}

/// Inspect output even when some objects vanished between listing and inspecting.
async fn inspect_json(backend: &Backend, args: Vec<String>) -> String {
    match cli::capture(&backend.exe, &backend.argv(args), QUERY_TIMEOUT).await {
        Ok(out) => out.stdout,
        Err(_) => String::new(),
    }
}

/// `node:22-alpine`, `docker.io/library/node:22-alpine` and `node` (= `:latest`) are one image.
pub(crate) use crate::engine::parse::image_key;

/// Reads every container, network and image the engine knows, in three inspect calls.
pub async fn topology(backend: &Backend) -> EngineResult<Topology> {
    crate::telemetry::work("netdiag.topology", backend.kind.display_name(), read_topology(backend)).await
}

async fn read_topology(backend: &Backend) -> EngineResult<Topology> {
    let kind = backend.kind;
    let (containers, networks) = tokio::join!(backend.containers(), backend.networks());
    let ids: Vec<String> = containers?.into_iter().filter(|c| !is_helper(&c.name)).map(|c| c.id).collect();
    let names: Vec<String> = networks?.into_iter().map(|n| n.name).collect();
    let (container_json, network_json) = tokio::join!(
        async {
            if ids.is_empty() { String::new() } else { inspect_json(backend, inspect_args(kind, "container", ids)).await }
        },
        async {
            if names.is_empty() { String::new() } else { inspect_json(backend, inspect_args(kind, "network", names)).await }
        }
    );
    let mut containers = facts::containers_from_inspect(&container_json);
    let images: BTreeSet<String> = containers.iter().map(|c| c.image.clone()).filter(|i| !i.is_empty()).collect();
    if !images.is_empty() {
        let mut exposed: BTreeMap<String, facts::ImagePorts> = BTreeMap::new();
        for (refs, ports) in facts::image_exposed(&inspect_json(backend, inspect_args(kind, "image", images.into_iter().collect())).await) {
            for r in refs {
                exposed.insert(image_key(&r), ports.clone());
            }
        }
        for c in &mut containers {
            if let Some(ports) = exposed.get(&image_key(&c.image)) {
                c.image_ports = ports.tcp.clone();
                c.udp_ports.extend(&ports.udp);
            }
        }
    }
    Ok(Topology { kind, containers, networks: facts::networks_from_inspect(kind, &network_json) })
}

/// Host ports that stopped containers publish and something on this PC already listens on.
async fn ports_in_use(topo: &Topology) -> BTreeSet<u16> {
    let running: BTreeSet<u16> = topo.containers.iter().filter(|c| c.running).flat_map(|c| c.published.iter().map(|p| p.host_port)).collect();
    let candidates: Vec<u16> = topo
        .containers
        .iter()
        .filter(|c| !c.running)
        .flat_map(|c| c.published.iter().filter(|p| p.protocol == "tcp").map(|p| p.host_port))
        .filter(|p| !running.contains(p))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(16)
        .collect();
    if candidates.is_empty() {
        return BTreeSet::new();
    }
    tauri::async_runtime::spawn_blocking(move || {
        candidates.into_iter().filter(|p| TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], *p)), Duration::from_millis(150)).is_ok()).collect()
    })
    .await
    .unwrap_or_default()
}

/// Reads nginx's main file and whatever it includes, two levels deep and within fixed limits,
/// through the same `exec head` path as file previews.
async fn nginx_files(backend: &Backend, id: &str) -> (Vec<(String, String)>, Option<String>) {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut note = None;
    let read = |path: String| async move { backend.read_file(id, &path, CONFIG_FILE_LIMIT).await.map(|b| (path, String::from_utf8_lossy(&b).into_owned())) };
    let mut patterns = match read("/etc/nginx/nginx.conf".into()).await {
        Ok(main) => {
            let found = nginx::parse(&main.1).map(|t| nginx::includes(&t)).unwrap_or_default();
            files.push(main);
            found
        }
        Err(e @ EngineError::Unsupported(_)) => return (files, Some(e.to_string())),
        Err(_) => vec!["/etc/nginx/conf.d/*.conf".into()],
    };
    let mut seen: BTreeSet<String> = BTreeSet::from(["/etc/nginx/nginx.conf".to_string()]);
    for _depth in 0..2 {
        let mut next = Vec::new();
        for pattern in std::mem::take(&mut patterns) {
            let paths: Vec<String> = if pattern.contains('*') {
                let dir = pattern.rsplit_once('/').map(|(d, _)| if d.is_empty() { "/" } else { d }).unwrap_or("/").to_string();
                match backend.list_files(id, &dir).await {
                    Ok(entries) => entries
                        .into_iter()
                        .filter(|e| !e.is_dir)
                        .map(|e| format!("{}/{}", dir.trim_end_matches('/'), e.name))
                        .filter(|p| nginx::glob_match(&pattern, p))
                        .collect(),
                    Err(_) => Vec::new(),
                }
            } else {
                vec![pattern]
            };
            for path in paths {
                if files.len() >= CONFIG_MAX_FILES {
                    note = Some(format!("Quayside read the first {CONFIG_MAX_FILES} config files only."));
                    break;
                }
                if !seen.insert(path.clone()) || path.ends_with("mime.types") || path.ends_with("_params") {
                    continue;
                }
                if let Ok(file) = read(path).await {
                    next.extend(nginx::parse(&file.1).map(|t| nginx::includes(&t)).unwrap_or_default());
                    files.push(file);
                }
            }
        }
        patterns = next;
    }
    (files, note)
}

/// Reads a Caddyfile and the files it imports, two levels deep, through the same `exec head` path
/// as nginx configs.
async fn caddy_files(backend: &Backend, id: &str, main: &str) -> (Vec<(String, String)>, Option<String>) {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut note = None;
    let read = |path: String| async move { backend.read_file(id, &path, CONFIG_FILE_LIMIT).await.map(|b| (path, String::from_utf8_lossy(&b).into_owned())) };
    let mut patterns = match read(main.to_string()).await {
        Ok(file) => {
            let found = caddy::parse(&file.1).map(|t| caddy::imports(&t, main)).unwrap_or_default();
            files.push(file);
            found
        }
        Err(e @ EngineError::Unsupported(_)) => return (files, Some(e.to_string())),
        Err(_) => return (files, Some(format!("Quayside couldn't read {main}."))),
    };
    let mut seen: BTreeSet<String> = BTreeSet::from([main.to_string()]);
    for _depth in 0..2 {
        let mut next = Vec::new();
        for pattern in std::mem::take(&mut patterns) {
            let paths: Vec<String> = if pattern.contains('*') {
                let dir = pattern.rsplit_once('/').map(|(d, _)| if d.is_empty() { "/" } else { d }).unwrap_or("/").to_string();
                match backend.list_files(id, &dir).await {
                    Ok(entries) => entries
                        .into_iter()
                        .filter(|e| !e.is_dir)
                        .map(|e| format!("{}/{}", dir.trim_end_matches('/'), e.name))
                        .filter(|p| nginx::glob_match(&pattern, p))
                        .collect(),
                    Err(_) => Vec::new(),
                }
            } else {
                vec![pattern]
            };
            for path in paths {
                if files.len() >= CONFIG_MAX_FILES {
                    note = Some(format!("Quayside read the first {CONFIG_MAX_FILES} config files only."));
                    break;
                }
                if !seen.insert(path.clone()) {
                    continue;
                }
                if let Ok(file) = read(path.clone()).await {
                    next.extend(caddy::parse(&file.1).map(|t| caddy::imports(&t, &path)).unwrap_or_default());
                    files.push(file);
                }
            }
        }
        patterns = next;
    }
    (files, note)
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Scope {
    Container { id: String },
    App { name: String },
    All,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub service: Option<String>,
    pub project: Option<String>,
    pub running: bool,
    pub ports: Vec<u16>,
    pub udp_ports: Vec<u16>,
    pub networks: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    pub name: String,
    pub compose_key: Option<String>,
    pub driver: String,
    pub internal: bool,
    /// Whether containers there find each other by name.
    pub dns: bool,
    pub ip: Option<String>,
    pub gateway: Option<String>,
    pub aliases: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContainerNet {
    pub network_mode: Option<String>,
    pub networks: Vec<NetworkView>,
    /// Ports the container or its image declares, and any it publishes.
    pub ports: Vec<u16>,
}

/// Proxy settings Quayside read for one container: nginx or Caddy config files, or Traefik labels.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProxyCheck {
    /// `nginx`, `caddy` or `traefik`.
    pub kind: &'static str,
    pub container: String,
    pub files: Vec<String>,
    /// Upstreams for nginx and Caddy, routers for Traefik.
    pub targets: usize,
    pub note: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HelperStatus {
    pub image: String,
    pub installed: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TraceSupport {
    /// Checked against a real engine, not only its documentation.
    pub verified: bool,
    pub note: Option<String>,
}

pub fn trace_support(kind: EngineKind) -> TraceSupport {
    match kind {
        EngineKind::WindowsContainers => TraceSupport { verified: false, note: Some(crate::engine::windows::NO_LINUX_HELPER.into()) },
        // Verified with the live suite on every engine (`live_traces_and_findings`).
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman | EngineKind::Apple => TraceSupport { verified: true, note: None },
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub findings: Vec<Finding>,
    /// Containers a trace can start from or go to.
    pub endpoints: Vec<Endpoint>,
    pub container: Option<ContainerNet>,
    pub proxies: Vec<ProxyCheck>,
    pub helper: HelperStatus,
    pub support: TraceSupport,
}

fn container_net(topo: &Topology, c: &ContainerFacts) -> ContainerNet {
    ContainerNet {
        network_mode: c.network_mode.clone(),
        networks: c
            .attachments
            .iter()
            .map(|a| {
                let n = topo.network(&a.network);
                NetworkView {
                    name: a.network.clone(),
                    compose_key: n.and_then(|n| n.compose_key.clone()),
                    driver: n.map(|n| n.driver.clone()).unwrap_or_else(|| "bridge".into()),
                    internal: topo.internal(&a.network),
                    dns: topo.dns_on(&a.network),
                    ip: a.ip.clone(),
                    gateway: a.gateway.clone(),
                    aliases: a.aliases.iter().filter(|x| !(x.len() >= 12 && c.id.starts_with(x.as_str())) && **x != c.name).cloned().collect(),
                }
            })
            .collect(),
        ports: c.known_ports().into_iter().collect(),
    }
}

pub async fn overview(backend: &Backend, scope: &Scope) -> EngineResult<Overview> {
    let topo = topology(backend).await?;
    let in_use = ports_in_use(&topo).await;
    let mut all = findings::check(&topo, &in_use);
    let in_scope: Vec<&ContainerFacts> = match scope {
        Scope::Container { id } => vec![topo.find(id).ok_or_else(|| EngineError::InvalidInput("That container no longer exists.".into()))?],
        Scope::App { name } => topo.containers.iter().filter(|c| c.project.as_deref() == Some(name.as_str())).collect(),
        Scope::All => topo.containers.iter().collect(),
    };
    let names: BTreeSet<&str> = in_scope.iter().map(|c| c.name.as_str()).collect();
    all.retain(|f| f.containers.iter().any(|c| names.contains(c.as_str())));

    let mut proxies = Vec::new();
    if !matches!(scope, Scope::All) {
        for c in in_scope.iter().filter(|c| nginx::is_nginx(c)) {
            if !c.running {
                proxies.push(ProxyCheck { kind: "nginx", container: c.name.clone(), files: Vec::new(), targets: 0, note: Some(format!("Start {} to check its proxy settings.", c.label())) });
                continue;
            }
            let (files, note) = nginx_files(backend, &c.id).await;
            let analysis = nginx::analyze(&files);
            all.extend(nginx::check(&analysis, &topo, c));
            proxies.push(ProxyCheck {
                kind: "nginx",
                container: c.name.clone(),
                files: files.into_iter().map(|(p, _)| p).collect(),
                targets: analysis.targets.len(),
                note: note.or_else(|| analysis.targets.is_empty().then(|| "It serves files only; it doesn't proxy to other containers.".into())),
            });
        }
        for c in in_scope.iter().filter(|c| caddy::is_caddy(c)) {
            if !c.running {
                proxies.push(ProxyCheck { kind: "caddy", container: c.name.clone(), files: Vec::new(), targets: 0, note: Some(format!("Start {} to check its proxy settings.", c.label())) });
                continue;
            }
            let (files, note) = match caddy::config_path(c) {
                Ok(main) => caddy_files(backend, &c.id, &main).await,
                Err(e) => (Vec::new(), Some(e)),
            };
            let analysis = caddy::analyze(&files, &c.env);
            all.extend(caddy::check(&analysis, &topo, c));
            proxies.push(ProxyCheck {
                kind: "caddy",
                container: c.name.clone(),
                files: files.into_iter().map(|(p, _)| p).collect(),
                targets: analysis.targets.len(),
                note: note.or_else(|| analysis.targets.is_empty().then(|| "It serves files only; it doesn't proxy to other containers.".into())),
            });
        }
    }
    for c in &in_scope {
        let labels = traefik::parse(&c.labels);
        if !labels.is_empty() && labels.enabled != Some(false) && !traefik::is_traefik(c) {
            let summary = traefik::summary(&labels, c);
            proxies.push(ProxyCheck { kind: "traefik", container: c.name.clone(), files: Vec::new(), targets: labels.routers.len(), note: (!summary.is_empty()).then_some(summary) });
        }
    }
    all.sort_by_key(|f| f.severity);

    let mut endpoints: Vec<Endpoint> = topo
        .containers
        .iter()
        .map(|c| Endpoint {
            id: c.id.clone(),
            name: c.name.clone(),
            service: c.service.clone(),
            project: c.project.clone(),
            running: c.running,
            ports: c.known_ports().into_iter().collect(),
            udp_ports: c.known_udp_ports().into_iter().collect(),
            networks: c.networks().map(str::to_string).collect(),
        })
        .collect();
    endpoints.sort_by(|a, b| b.running.cmp(&a.running).then_with(|| a.project.cmp(&b.project)).then_with(|| a.name.cmp(&b.name)));

    let installed = backend.installed_helper_image().await.ok().flatten();
    Ok(Overview {
        findings: all,
        endpoints,
        container: match scope {
            Scope::Container { .. } => in_scope.first().map(|c| container_net(&topo, c)),
            _ => None,
        },
        proxies,
        helper: HelperStatus { image: installed.clone().unwrap_or_else(|| HELPER_PULL.into()), installed: installed.is_some() },
        support: trace_support(backend.kind),
    })
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TraceRequest {
    /// The container to trace from, by ID or name.
    pub source: String,
    /// A container or service name, `host:port`, or URL.
    pub target: String,
    pub port: Option<u16>,
    /// Whether the user agreed to pull the helper image if it's missing.
    #[serde(default)]
    pub allow_pull: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TraceReport {
    pub engine: EngineKind,
    pub source: String,
    pub target: String,
    pub host: String,
    pub port: Option<u16>,
    /// `tcp`, or `udp` for DNS queries and UDP ports.
    pub protocol: &'static str,
    pub url: Option<String>,
    /// The container the target turned out to be, if any.
    pub target_container: Option<String>,
    pub helper_image: String,
    pub started_ms: i64,
    pub steps: Vec<Step>,
    pub verdict: Option<Verdict>,
}

/// Shows an engine command the way someone would type it.
fn shown(kind: EngineKind, args: &[String]) -> String {
    std::iter::once(cli_name(kind).to_string())
        .chain(args.iter().map(|a| {
            if a.is_empty() || a.chars().any(|c| c.is_whitespace() || "\"'$;&|<>()".contains(c)) { format!("'{}'", a.replace('\'', "'\\''")) } else { a.clone() }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

fn suffix() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}", nanos & 0xffff_ffff_ffff)
}

fn ms(t: Option<u64>) -> String {
    match t {
        Some(0) => "under 10 ms".into(),
        Some(t) => format!("{t} ms"),
        None => String::new(),
    }
}

fn joined(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{} and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

struct Run<'a, F: Fn(&TraceReport)> {
    backend: &'a Backend,
    cancel: &'a CancellationToken,
    emit: F,
    report: TraceReport,
}

impl<F: Fn(&TraceReport)> Run<'_, F> {
    fn step(&mut self, id: StepId) -> &mut Step {
        self.report.steps.iter_mut().find(|s| s.id == id).expect("every step is planned up front")
    }

    fn publish(&self) {
        (self.emit)(&self.report);
    }

    fn start(&mut self, id: StepId) {
        self.step(id).status = StepStatus::Running;
        self.publish();
    }

    /// Runs an engine command, stopping it if the trace is cancelled.
    async fn exec(&self, args: Vec<String>, timeout: Duration) -> EngineResult<cli::Captured> {
        let argv = self.backend.argv(args);
        tokio::select! {
            _ = self.cancel.cancelled() => Err(EngineError::Cancelled),
            out = cli::capture(&self.backend.exe, &argv, timeout) => out,
        }
    }

    async fn probe(&self, helper: &str, script: &str, args: &[&str]) -> EngineResult<ProbeOutput> {
        let out = self.exec(probe_args(helper, script, args)?, PROBE_TIMEOUT).await?;
        if !out.success && !out.stdout.contains("@@ rc=") {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
        Ok(parse_probe(&out.stdout))
    }
}

/// Traces a request from `source` to a target, step by step, through a helper container in the
/// source's network namespace. Every helper is removed before this returns, including on cancel.
pub async fn run_trace(backend: &Backend, request: TraceRequest, cancel: CancellationToken, emit: impl Fn(&TraceReport)) -> EngineResult<TraceReport> {
    let kind = backend.kind;
    let topo = topology(backend).await?;
    let source = topo.find(&request.source).cloned().ok_or_else(|| EngineError::InvalidInput("That container no longer exists.".into()))?;
    if !source.running {
        return Err(EngineError::InvalidInput(format!("Start {} first: a stopped container has no network to trace from.", source.name)));
    }
    if source.network_mode.as_deref() == Some("none") {
        return Err(EngineError::InvalidInput(format!("{} has networking turned off (network mode none), so it can't reach anything.", source.name)));
    }
    let spec = parse_target(&request.target)?;
    let loopback = is_loopback(&spec.host);
    let literal = spec.host.parse::<IpAddr>().is_ok();
    let target: Option<ContainerFacts> = if loopback {
        None
    } else if literal {
        topo.containers.iter().find(|c| c.ip_matches(&spec.host)).cloned()
    } else {
        topo.by_name_from(&source, &spec.host)
            .first()
            .map(|(c, _)| (*c).clone())
            .or_else(|| topo.by_name_anywhere(&spec.host, source.project.as_deref()).into_iter().find(|c| c.id != source.id).cloned())
    };
    let known_tcp: Vec<u16> = target.as_ref().map(|t| t.known_ports().into_iter().collect()).unwrap_or_default();
    let known_udp: Vec<u16> = target.as_ref().map(|t| t.known_udp_ports().into_iter().collect()).unwrap_or_default();
    let mut port = spec.port.or(request.port);
    let dns_server = target.as_ref().is_some_and(|t| is_dns_image(&t.image));
    if port.is_none() && dns_server && spec.udp != Some(false) && (known_udp.is_empty() || known_udp.contains(&53)) {
        port = Some(53);
    }
    // DNS is UDP first; elsewhere UDP is chosen when it's the only way the target takes that port.
    let udp = match (spec.udp, port) {
        (Some(udp), _) => udp,
        (None, Some(p)) => spec.url.is_none() && (p == 53 || (known_udp.contains(&p) && !known_tcp.contains(&p))),
        (None, None) => known_tcp.is_empty() && !known_udp.is_empty(),
    };
    let known = if udp { known_udp } else { known_tcp };
    port = port.or_else(|| (known.len() == 1).then(|| known[0]));
    let proto = if udp { "UDP " } else { "" };
    if port.is_none() {
        match &target {
            None => return Err(EngineError::InvalidInput(format!("Add a port to trace, like {}:80.", spec.host))),
            Some(t) if known.len() > 1 => {
                return Err(EngineError::InvalidInput(format!(
                    "{} listens on more than one {proto}port ({}). Choose one to trace.",
                    t.label(),
                    known.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
                )));
            }
            Some(_) => {}
        }
    }
    let installed = backend.installed_helper_image().await?;
    if installed.is_none() && !request.allow_pull {
        return Err(EngineError::InvalidInput(format!("Quayside needs to pull {HELPER_PULL} to run the trace.")));
    }
    let image = installed.clone().unwrap_or_else(|| HELPER_PULL.into());
    let target_label = target.as_ref().map(|t| t.label().to_string()).unwrap_or_else(|| if loopback { source.label().to_string() } else { spec.host.clone() });
    let source_label = source.label().to_string();

    let dns = udp && port == Some(53);
    let steps = vec![
        Step::pending(StepId::Probe, format!("Start a probe in {source_label}'s network")),
        Step::pending(StepId::Resolve, format!("Look up {}", spec.host)),
        Step::pending(StepId::Network, "Check for a shared network"),
        Step::pending(StepId::Listen, format!("Check what {target_label} listens on{}", if udp { " over UDP" } else { "" })),
        Step::pending(StepId::Connect, if dns { format!("Query DNS at {} over UDP", spec.host) } else if udp { format!("Reach {} over UDP", spec.host) } else { format!("Connect to {}", spec.host) }),
        Step::pending(StepId::Http, "Send an HTTP request"),
    ];
    let started_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let mut run = Run {
        backend,
        cancel: &cancel,
        emit,
        report: TraceReport {
            engine: kind,
            source: source.name.clone(),
            target: request.target.trim().to_string(),
            host: spec.host.clone(),
            port,
            protocol: if udp { "udp" } else { "tcp" },
            url: spec.url.clone(),
            target_container: target.as_ref().map(|t| t.name.clone()),
            helper_image: image.clone(),
            started_ms,
            steps,
            verdict: None,
        },
    };
    run.publish();

    let tag = suffix();
    let helper = format!("{HELPER_PREFIX}trace-{tag}");
    let listener = format!("{HELPER_PREFIX}listen-{tag}");
    let mut listen_started = false;
    let result = trace_steps(&mut run, &topo, &source, target.as_ref(), &spec, &mut port, &image, installed.is_none(), &helper, &listener, &mut listen_started).await;

    // Always clean up, whatever happened. `--rm` and the probe's own timer are the backstop.
    for (name, needed) in [(&helper, true), (&listener, listen_started)] {
        if needed && let Ok(args) = remove_args(kind, name) {
            let _ = cli::capture(&backend.exe, &backend.argv(args), ACTION_TIMEOUT).await;
        }
    }

    match result {
        Ok(()) => Ok(run.report),
        Err(EngineError::Cancelled) => {
            for s in run.report.steps.iter_mut().filter(|s| matches!(s.status, StepStatus::Running | StepStatus::Pending)) {
                s.skip("Cancelled.");
            }
            run.publish();
            Err(EngineError::Cancelled)
        }
        Err(e) => {
            let message = e.to_string();
            for s in run.report.steps.iter_mut() {
                match s.status {
                    StepStatus::Running => s.set(StepStatus::Fail, "Quayside couldn't finish this step.", Some(message.clone())),
                    StepStatus::Pending => s.skip("Not run."),
                    _ => {}
                }
            }
            run.report.verdict = Some(Verdict {
                status: StepStatus::Fail,
                summary: format!("Quayside couldn't finish the trace: {message}"),
                fix: Some("Check that both containers are still running, then trace again.".into()),
                snippet: None,
            });
            run.publish();
            Ok(run.report)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn trace_steps<F: Fn(&TraceReport)>(
    run: &mut Run<'_, F>,
    topo: &Topology,
    source: &ContainerFacts,
    target: Option<&ContainerFacts>,
    spec: &TargetSpec,
    port: &mut Option<u16>,
    image: &str,
    pull: bool,
    helper: &str,
    listener: &str,
    listen_started: &mut bool,
) -> EngineResult<()> {
    let kind = topo.kind;
    let source_label = source.label().to_string();
    let target_label = target.map(|t| t.label().to_string()).unwrap_or_else(|| spec.host.clone());
    let loopback = is_loopback(&spec.host);
    let literal = spec.host.parse::<IpAddr>().is_ok();

    // Probe.
    run.start(StepId::Probe);
    let mut evidence = Vec::new();
    if pull {
        let args = vec!["pull".to_string(), image.to_string()];
        let out = run.exec(args.clone(), ACTION_TIMEOUT).await?;
        if !out.success {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
        evidence.push(Evidence { command: shown(kind, &args), output: excerpt(out.stdout.lines().last().unwrap_or_default()) });
    }
    let args = helper_args(kind, helper, &source.id, image)?;
    let out = run.exec(args.clone(), ACTION_TIMEOUT).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    let mut display = args.clone();
    if let Some(ns) = display.iter_mut().find(|a| a.starts_with("container:")) {
        *ns = format!("container:{}", source.name);
    }
    evidence.push(Evidence { command: shown(kind, &display), output: out.stdout.trim().chars().take(12).collect() });
    let step = run.step(StepId::Probe);
    step.evidence = evidence;
    step.set(
        StepStatus::Pass,
        if pull { format!("Pulled {image} and started it in {source_label}'s network") } else { format!("Started {image} in {source_label}'s network") },
        Some(format!(
            "The probe shares {source_label}'s network namespace, so it sees exactly what {source_label} sees: the same addresses, DNS server and routes. It works for any image, even ones without a shell, and it's removed when the trace ends."
        )),
    );
    run.publish();

    // Resolve.
    run.start(StepId::Resolve);
    let resolution;
    let mut addresses: Vec<String> = Vec::new();
    if loopback {
        resolution = Resolution::Localhost;
        addresses.push(if spec.host.contains(':') { "::1".into() } else { "127.0.0.1".into() });
        run.step(StepId::Resolve).set(
            StepStatus::Warn,
            format!("{} always means {source_label} itself", spec.host),
            Some("Inside a container, localhost is the container's own loopback interface. It never leads to your PC or to other containers.".into()),
        );
    } else if literal {
        resolution = Resolution::Literal;
        addresses.push(spec.host.clone());
        run.step(StepId::Resolve).skip(format!("No lookup needed: {} is an IP address.", spec.host));
    } else {
        let probe = run.probe(helper, &resolve_script(), &[&spec.host]).await?;
        let lookup = parse_lookup(&probe);
        addresses.extend(lookup.hosts_file.iter().cloned());
        addresses.extend(lookup.addresses.iter().filter(|a| !lookup.hosts_file.contains(a)).cloned());
        let ns = lookup.nameserver.clone().unwrap_or_default();
        let server = match (kind, ns.as_str()) {
            (_, "127.0.0.11") => "the engine's DNS server at 127.0.0.11".to_string(),
            (_, "") => "the container's resolver".to_string(),
            (EngineKind::Podman, ns) => format!("Podman's DNS server (aardvark-dns) at {ns}"),
            (_, ns) => format!("the DNS server at {ns}"),
        };
        let step = run.step(StepId::Resolve);
        step.elapsed_ms = probe.elapsed_ms;
        let mut output = probe.text.clone();
        if !lookup.hosts_file.is_empty() {
            output = format!("/etc/hosts: {} {}\n\n{output}", lookup.hosts_file.join(", "), spec.host);
        }
        step.evidence.push(Evidence { command: shown_reproduce(kind, &source.name, image, &format!("nslookup {}. {ns}", spec.host)), output });
        if addresses.is_empty() {
            let why = lookup.error.clone().unwrap_or_else(|| "The DNS server had no answer for it.".into());
            step.set(StepStatus::Fail, format!("{} doesn't resolve", spec.host), Some(format!("{source_label} asked {server}. {why}")));
            resolution = Resolution::NotFound(why);
        } else {
            let via = if lookup.hosts_file.is_empty() { format!("Answered by {server}.") } else { format!("Found in {source_label}'s hosts file.") };
            let foreign = target.is_some_and(|t| !addresses.iter().any(|a| t.ip_matches(a)));
            if foreign {
                step.set(
                    StepStatus::Warn,
                    format!("{} → {}", spec.host, joined(&addresses)),
                    Some(format!("{via} None of these is {target_label}'s address, so another container may also answer to {}.", spec.host)),
                );
            } else {
                step.set(StepStatus::Pass, format!("{} → {}", spec.host, joined(&addresses)), Some(via));
            }
            resolution = Resolution::Found(addresses.clone());
        }
    }
    run.publish();

    // Shared network.
    run.start(StepId::Network);
    let mut join_snippet = None;
    let sharing = match target {
        _ if loopback => {
            run.step(StepId::Network).skip(format!("Not needed: localhost stays inside {source_label}."));
            Sharing::External { internal_only: false }
        }
        Some(t) => {
            let shared = topo.shared(source, t);
            let dns: Vec<String> = shared.iter().filter(|n| topo.dns_on(n)).cloned().collect();
            let step_evidence = Evidence {
                command: format!("{} inspect {} {}", cli_name(kind), source.name, t.name),
                output: format!("{}: {}\n{}: {}", source.name, source.networks().collect::<Vec<_>>().join(", "), t.name, t.networks().collect::<Vec<_>>().join(", ")),
            };
            let step = run.step(StepId::Network);
            step.evidence.push(step_evidence);
            if !dns.is_empty() {
                let described: Vec<String> = dns.iter().map(|n| topo.describe_network(n)).collect();
                step.set(StepStatus::Pass, format!("Both are on {}", joined(&described)), Some("Containers on the same network reach each other directly, by name or address.".into()));
                Sharing::Shared(dns)
            } else if !shared.is_empty() {
                let status = if literal { StepStatus::Pass } else { StepStatus::Fail };
                step.set(
                    status,
                    format!("They share only {}", joined(&shared)),
                    Some("That's the engine's default network, where containers can reach each other by address but not by name.".into()),
                );
                Sharing::NoDns(shared)
            } else {
                let join: Vec<String> = t.networks().filter(|n| topo.dns_on(n)).map(str::to_string).collect();
                let described: Vec<String> = join.iter().map(|n| topo.describe_network(n)).collect();
                step.set(
                    StepStatus::Fail,
                    format!("{source_label} and {target_label} don't share a network"),
                    Some(if described.is_empty() {
                        format!("{target_label} isn't on any network {source_label} could join.")
                    } else {
                        format!("{target_label} is on {}. {source_label} needs to join {}.", joined(&described), if described.len() == 1 { "it" } else { "one of them" })
                    }),
                );
                join_snippet = join.first().map(|n| findings::join_snippet(topo, source, n));
                Sharing::NotShared { join: described }
            }
        }
        None => {
            let internal_only = !source.attachments.is_empty() && source.networks().all(|n| topo.internal(n));
            if internal_only {
                run.step(StepId::Network).set(
                    StepStatus::Fail,
                    format!("{source_label} is only on internal networks"),
                    Some("Internal networks have no route outside the engine, so nothing beyond its containers is reachable.".into()),
                );
            } else {
                run.step(StepId::Network).skip(format!("{} isn't a container here, so traffic leaves through the engine's own network.", spec.host));
            }
            Sharing::External { internal_only }
        }
    };
    run.publish();

    // Listening.
    run.start(StepId::Listen);
    let udp = run.report.protocol == "udp";
    let netstat = format!("netstat {}", netstat_flags(udp));
    let mut target_running = target.map(|t| t.running);
    let listening = if loopback {
        // The target is the source itself; the probe already shares its namespace.
        let out = run.exec(probe_args(helper, &netstat, &[])?, PROBE_TIMEOUT).await?;
        listen_step(run, &out.stdout, port, &source_label, &shown_reproduce(kind, &source.name, image, &netstat), udp)
    } else {
        match target {
            None => {
                run.step(StepId::Listen).skip("Checked only when the target is a container.");
                Listening::NotContainer
            }
            Some(t) if !t.running => {
                run.step(StepId::Listen).set(StepStatus::Fail, format!("{target_label} isn't running"), Some("A stopped container has no network, so nothing in it can answer.".into()));
                Listening::NotRunning
            }
            Some(t) => {
                *listen_started = true;
                let out = run.exec(listen_args(kind, listener, &t.id, image, udp)?, PROBE_TIMEOUT).await?;
                if out.success {
                    listen_step(run, &out.stdout, port, &target_label, &shown_reproduce(kind, &t.name, image, &netstat), udp)
                } else {
                    let e = cli::command_error(&out.stderr, &out.stdout).to_string();
                    if e.to_lowercase().contains("not running") || e.to_lowercase().contains("is not running") {
                        target_running = Some(false);
                    }
                    run.step(StepId::Listen).set(StepStatus::Warn, "Quayside couldn't look inside", Some(e.clone()));
                    Listening::Unknown(e)
                }
            }
        }
    };
    run.report.port = *port;
    let dns_query = udp && *port == Some(53);
    if let Some(p) = *port {
        run.step(StepId::Connect).title = if dns_query {
            format!("Query DNS at {}:{p} over UDP", spec.host)
        } else if udp {
            format!("Reach {}:{p} over UDP", spec.host)
        } else {
            format!("Connect to {}:{p}", spec.host)
        };
    }
    run.publish();

    // Connect.
    run.start(StepId::Connect);
    let address = match (&resolution, &sharing) {
        (Resolution::Found(a), _) => target.and_then(|t| a.iter().find(|ip| t.ip_matches(ip))).or(a.first()).cloned(),
        (Resolution::NotFound(_), Sharing::NoDns(shared)) => target.and_then(|t| t.on(&shared[0])).and_then(|a| a.ip.as_deref()).map(|ip| facts::strip_prefix_len(ip).to_string()),
        (Resolution::NotFound(_), _) => None,
        _ => addresses.first().cloned(),
    };
    let mut dns_answer = None;
    let connection = match (address.as_deref(), *port) {
        (_, None) => {
            run.step(StepId::Connect).skip("No port to try.");
            Connection::NotTried
        }
        (None, _) => {
            run.step(StepId::Connect).skip(format!("Nothing to connect to: {} didn't resolve.", spec.host));
            Connection::NotTried
        }
        (Some(_), Some(p)) if udp && !dns_query => {
            run.step(StepId::Connect).skip(format!(
                "UDP has no handshake, so Quayside can't test port {p} without speaking the app's protocol. The listen check shows whether something is bound to it."
            ));
            Connection::NotTried
        }
        (Some(addr), Some(p)) if udp => {
            let probe = run.probe(helper, &dns_query_script(), &[DNS_PROBE_NAME, addr, &p.to_string(), &DNS_WAIT_SECS.to_string()]).await?;
            let answer = parse_dns_answer(&probe);
            let step = run.step(StepId::Connect);
            step.elapsed_ms = probe.elapsed_ms;
            step.evidence.push(Evidence {
                command: shown_reproduce(kind, &source.name, image, &format!("nslookup -type=a -port={p} {DNS_PROBE_NAME} {addr}")),
                output: if probe.text.is_empty() { format!("(no output; exit code {})", probe.rc.unwrap_or(-1)) } else { probe.text.clone() },
            });
            let shown_addr = if addr.contains(':') { format!("[{addr}]:{p}") } else { format!("{addr}:{p}") };
            match &answer.connection {
                Connection::Open => step.set(
                    StepStatus::Pass,
                    format!("{shown_addr} answered in {}{}", ms(probe.elapsed_ms), answer.answer.as_deref().map(|a| format!(": {a}")).unwrap_or_default()),
                    Some(format!("Quayside asked it for {DNS_PROBE_NAME} over UDP. Any reply, even “no such name”, shows the DNS server is reachable.")),
                ),
                Connection::Refused => step.set(
                    StepStatus::Fail,
                    format!("{shown_addr} turned the query away"),
                    Some("The address answered that nothing listens on that UDP port.".into()),
                ),
                Connection::TimedOut => step.set(
                    StepStatus::Fail,
                    format!("No DNS answer from {shown_addr} after {DNS_WAIT_SECS} seconds"),
                    Some("The query went out and nothing came back. The server may be down, refusing to answer this client, or a firewall may be dropping UDP.".into()),
                ),
                Connection::Error(e) => step.set(StepStatus::Fail, format!("Couldn't query {shown_addr}"), Some(e.clone())),
                Connection::NotTried => {}
            }
            dns_answer = answer.answer;
            answer.connection
        }
        (Some(addr), Some(p)) => {
            let probe = run.probe(helper, &connect_script(), &[addr, &p.to_string(), &CONNECT_WAIT_SECS.to_string()]).await?;
            let connection = parse_connect(&probe, CONNECT_WAIT_SECS);
            let step = run.step(StepId::Connect);
            step.elapsed_ms = probe.elapsed_ms;
            step.evidence.push(Evidence {
                command: shown_reproduce(kind, &source.name, image, &format!("nc -z -w {CONNECT_WAIT_SECS} {addr} {p}")),
                output: if probe.text.is_empty() { format!("(no output; exit code {})", probe.rc.unwrap_or(-1)) } else { probe.text.clone() },
            });
            let shown_addr = if addr.contains(':') { format!("[{addr}]:{p}") } else { format!("{addr}:{p}") };
            match &connection {
                Connection::Open => step.set(StepStatus::Pass, format!("Connected to {shown_addr} in {}", ms(probe.elapsed_ms)), None),
                Connection::Refused => step.set(
                    StepStatus::Fail,
                    format!("{shown_addr} refused the connection"),
                    Some("The address answered, but nothing accepted connections on that port.".into()),
                ),
                Connection::TimedOut => step.set(
                    StepStatus::Fail,
                    format!("No answer from {shown_addr} after {CONNECT_WAIT_SECS} seconds"),
                    Some("Packets went out and nothing came back, which usually means a firewall or a missing route is dropping them.".into()),
                ),
                Connection::Error(e) => step.set(StepStatus::Fail, format!("Couldn't connect to {shown_addr}"), Some(e.clone())),
                Connection::NotTried => {}
            }
            connection
        }
    };
    run.publish();

    // HTTP.
    run.start(StepId::Http);
    let wanted = spec.url.is_some() || port.is_some_and(is_http_port);
    let http = match (*port, &connection) {
        _ if udp => {
            run.step(StepId::Http).skip("Not for UDP: HTTP runs over TCP.");
            HttpResult::NotTried
        }
        (_, c) if *c != Connection::Open => {
            run.step(StepId::Http).skip("Skipped: the connection didn't succeed.");
            HttpResult::NotTried
        }
        (Some(p), _) if !wanted => {
            run.step(StepId::Http).skip(format!("Port {p} isn't a usual web port, so Quayside didn't send an HTTP request."));
            HttpResult::NotTried
        }
        (p, _) => {
            let url = spec.url.clone().unwrap_or_else(|| {
                let p = p.unwrap_or(80);
                let scheme = if matches!(p, 443 | 8443) { "https" } else { "http" };
                let host = if spec.host.contains(':') { format!("[{}]", spec.host) } else { spec.host.clone() };
                format!("{scheme}://{host}:{p}/")
            });
            let https = url.to_ascii_lowercase().starts_with("https://");
            let probe = run.probe(helper, &http_script(), &[&url]).await?;
            let http = parse_http(&probe);
            let step = run.step(StepId::Http);
            step.title = format!("Request {url}");
            step.elapsed_ms = probe.elapsed_ms;
            step.evidence.push(Evidence { command: shown_reproduce(kind, &source.name, image, &format!("wget -S --spider -T 8 {url}")), output: probe.text.clone() });
            let tls = if https { " The probe doesn't check HTTPS certificates." } else { "" };
            match &http {
                HttpResult::Status { code, reason, headers } => {
                    let shown_headers = headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(" · ");
                    let status = if *code < 400 { StepStatus::Pass } else { StepStatus::Warn };
                    let meaning = match code {
                        200..=299 => "The server answered the request.",
                        300..=399 => "The server answered with a redirect.",
                        400..=499 => "The server is reachable, but turned this request down; the path may not exist or may need signing in.",
                        _ => "The server is reachable, but failed to handle the request.",
                    };
                    step.set(
                        status,
                        format!("{code} {reason} in {}", ms(probe.elapsed_ms)),
                        Some(format!("{meaning}{}{tls}", if shown_headers.is_empty() { String::new() } else { format!(" {shown_headers}.") })),
                    );
                }
                HttpResult::NoResponse(why) => step.set(
                    if spec.url.is_some() { StepStatus::Fail } else { StepStatus::Warn },
                    "No HTTP answer",
                    Some(format!("{why} That's expected if the port doesn't serve HTTP.{tls}")),
                ),
                HttpResult::NotTried => {}
            }
            http
        }
    };
    run.publish();

    let published_by = if loopback {
        port.and_then(|p| topo.containers.iter().find_map(|c| c.published.iter().find(|x| x.host_port == p).map(|x| (c.label().to_string(), x.container_port))))
    } else {
        None
    };
    let outcomes = Outcomes {
        kind,
        source: source_label,
        target: target_label,
        host: spec.host.clone(),
        port: *port,
        url: spec.url.is_some(),
        udp,
        dns_answer,
        target_running,
        resolution,
        sharing,
        listening,
        connection,
        http,
        published_by,
        join_snippet,
    };
    run.report.verdict = Some(verdict(&outcomes));
    run.publish();
    Ok(())
}

fn shown_reproduce(kind: EngineKind, namespace_of: &str, image: &str, command: &str) -> String {
    reproduce(kind, namespace_of, image, command.trim_end())
}

/// Reads `netstat -tln` (or `-uln`) into the listen step, inferring the port when there's only one choice.
fn listen_step<F: Fn(&TraceReport)>(run: &mut Run<'_, F>, netstat: &str, port: &mut Option<u16>, label: &str, command: &str, udp: bool) -> Listening {
    let listeners = parse_listeners(netstat, udp);
    let proto = if udp { "UDP" } else { "TCP" };
    let what = if udp { "UDP port" } else { "port" };
    let mut ports: Vec<u16> = listeners.iter().map(|l| l.port).collect();
    ports.dedup();
    let mut inferred = false;
    if port.is_none() && ports.len() == 1 {
        *port = Some(ports[0]);
        inferred = true;
    }
    let listening = match *port {
        Some(p) => listening_on(&listeners, p),
        None => Listening::Nothing(ports.clone()),
    };
    let step = run.step(StepId::Listen);
    step.evidence.push(Evidence { command: command.to_string(), output: excerpt(netstat.trim_end()) });
    let note = if inferred { format!(" It's the only {what} {label} listens on, so Quayside traces that one.") } else { String::new() };
    let p = port.map(|p| p.to_string()).unwrap_or_default();
    let reach = if udp { "Other containers can send to it." } else { "Other containers can connect to it." };
    match &listening {
        Listening::All => step.set(StepStatus::Pass, format!("{label} listens on {what} {p} on all addresses"), Some(format!("{reach}{note}"))),
        Listening::Specific(a) => step.set(StepStatus::Pass, format!("{label} listens on {a}:{p}"), Some(format!("It accepts {} on that address only.{note}", if udp { "packets" } else { "connections" }))),
        Listening::Loopback(a) => step.set(
            StepStatus::Fail,
            format!("{label} listens on {a}:{p} only"),
            Some(format!("A server bound to {a} only accepts connections from inside its own container, so other containers are refused. This is the classic “binds to localhost” bug.")),
        ),
        Listening::Nothing(others) if port.is_none() => step.set(
            StepStatus::Warn,
            if others.is_empty() { format!("Nothing in {label} listens on {proto}") } else { format!("{label} listens on {}", others.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")) },
            Some("Pick one of these ports to trace.".into()),
        ),
        Listening::Nothing(others) => step.set(
            StepStatus::Fail,
            format!("Nothing in {label} listens on {what} {p}"),
            Some(if others.is_empty() {
                format!("{label} has no listening {proto} sockets at all. The app may have crashed or not started yet.")
            } else {
                format!("It listens on {} instead.", others.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))
            }),
        ),
        _ => {}
    }
    listening
}

#[crate::telemetry::command]
pub async fn netdiag_overview(state: State<'_, AppState>, engine: EngineKind, scope: Scope) -> EngineResult<Overview> {
    overview(&state.backend_for(engine)?, &scope).await
}

/// Runs a trace as a cancellable job, streaming the report as each step changes.
#[crate::telemetry::command]
pub async fn netdiag_trace(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: TraceRequest,
    job_id: String,
    on_progress: Channel<TraceReport>,
) -> EngineResult<TraceReport> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let result = run_trace(&backend, request, token, |report| {
        let _ = on_progress.send(report.clone());
    })
    .await;
    state.finish_job(&job_id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_arguments_follow_each_engine() {
        let ids = || vec!["a".to_string(), "-x".to_string()];
        assert_eq!(inspect_args(EngineKind::Wslc, "container", ids()), ["inspect", "--type", "container", "a"]);
        assert_eq!(inspect_args(EngineKind::Docker, "network", ids()), ["network", "inspect", "a"]);
        assert_eq!(inspect_args(EngineKind::Podman, "image", ids()), ["image", "inspect", "a"]);
    }

    #[test]
    fn image_names_normalize() {
        assert_eq!(image_key("docker.io/library/node:22-alpine"), "node:22-alpine");
        assert_eq!(image_key("redis"), "redis:latest");
        assert_eq!(image_key("localhost:5000/app"), "localhost:5000/app:latest");
        assert_eq!(image_key("mcr.microsoft.com/aspire/dashboard:latest"), "mcr.microsoft.com/aspire/dashboard:latest");
    }

    #[test]
    fn commands_are_shown_quoted() {
        let args: Vec<String> = ["exec", "x", "sh", "-c", "echo $1", "it's"].iter().map(|s| s.to_string()).collect();
        assert_eq!(shown(EngineKind::Wslc, &args), "wslc exec x sh -c 'echo $1' 'it'\\''s'");
    }

    crate::live::on_every_engine!(live_traces_and_findings);

    /// The `netdiag` fixture, copied into the test's temp folder with `app` in place of every
    /// `quayside-nd` in it: the app's name, its containers' and network's, and nginx's upstream.
    fn netdiag_fixture(app: &str) -> std::path::PathBuf {
        let to = crate::live::temp_dir("netdiag");
        for entry in std::fs::read_dir(crate::live::fixture("netdiag")).unwrap().flatten().filter(|e| e.path().is_file()) {
            let text = std::fs::read_to_string(entry.path()).unwrap();
            std::fs::write(to.join(entry.file_name()), text.replace("quayside-nd", app)).unwrap();
        }
        to.join("compose.yaml")
    }

    /// Traces the storefront demo and the netdiag fixtures (`src-tauri/tests/fixtures`), each copied
    /// and named from the test: `<nd>-local` (busybox httpd on 127.0.0.1:9000) and `<nd>-src` share
    /// `<nd>-test`; `<nd>-nginx` proxies to `<nd>-local` on it.
    async fn live_traces_and_findings(backend: Backend) {
        let token = CancellationToken::new();
        let mut log = |line: String| println!("  {line}");
        let (shop, nd) = (crate::live::name(), crate::live::named("nd"));
        let files = [crate::live::app_fixture("storefront/compose.yaml", &shop), netdiag_fixture(&nd)];
        let projects: Vec<_> = files.iter().map(|f| crate::engine::compose::load(f).unwrap()).collect();
        for p in &projects {
            let _ = crate::apps::down(&backend, &p.name, Some(p), true, &token, &mut log).await;
            crate::apps::up(&backend, p, false, &token, &mut log).await.unwrap();
        }
        live_traces_and_findings_on(&backend, &shop, &nd).await;
        for p in &projects {
            crate::apps::down(&backend, &p.name, Some(p), true, &token, &mut log).await.unwrap();
        }
    }

    async fn live_traces_and_findings_on(backend: &Backend, shop: &str, nd: &str) {
        let backend = backend.clone();
        let trace = |source: &str, target: &str| {
            let request = TraceRequest { source: source.into(), target: target.into(), port: None, allow_pull: true };
            let backend = backend.clone();
            async move { run_trace(&backend, request, CancellationToken::new(), |_| {}).await.unwrap() }
        };
        let show = |r: &TraceReport| {
            for s in &r.steps {
                println!("  {:?} {:?}: {} | {}", s.id, s.status, s.summary, s.explanation.as_deref().unwrap_or_default());
            }
            println!("  => {:?}\n", r.verdict);
        };
        let verdict = |r: &TraceReport| r.verdict.as_ref().map(|v| v.status);
        let (api, web_1) = (format!("{shop}-api-1"), format!("{shop}-web-1"));
        let (src, nginx) = (format!("{nd}-src"), format!("{nd}-nginx"));

        let ok = trace(&api, "db").await;
        show(&ok);
        assert_eq!(verdict(&ok), Some(StepStatus::Pass));
        assert_eq!(ok.port, Some(5432));

        let web = trace(&api, "http://web/").await;
        show(&web);
        assert_eq!(verdict(&web), Some(StepStatus::Pass));
        assert_eq!(web.steps.last().unwrap().status, StepStatus::Pass);

        let unshared = trace(&web_1, "db:5432").await;
        show(&unshared);
        assert_eq!(verdict(&unshared), Some(StepStatus::Fail));
        assert!(unshared.verdict.unwrap().fix.unwrap().contains(&format!("{shop}_backend")));

        let local = trace(&src, &format!("{nd}-local:9000")).await;
        show(&local);
        assert_eq!(local.steps.iter().find(|s| s.id == StepId::Listen).unwrap().status, StepStatus::Fail);
        assert!(local.verdict.unwrap().summary.contains("127.0.0.1:9000 only"));

        // A real DNS query over UDP to a DNS server on the same network.
        let dns = trace(&src, &format!("{nd}-dns:53/udp")).await;
        show(&dns);
        assert_eq!((dns.protocol, verdict(&dns)), ("udp", Some(StepStatus::Pass)));
        assert!(dns.verdict.unwrap().summary.contains("DNS server answered"));

        let localhost = trace(&web_1, "localhost:18080").await;
        show(&localhost);
        assert!(localhost.verdict.unwrap().fix.unwrap().starts_with("Use api:8080 instead."));

        let all = overview(&backend, &Scope::App { name: shop.into() }).await.unwrap();
        println!("storefront findings: {:#?}", all.findings);
        let nginx = overview(&backend, &Scope::Container { id: nginx }).await.unwrap();
        println!("nginx: {:#?}\n{:#?}", nginx.proxies, nginx.findings);
        assert!(nginx.findings.iter().any(|f| f.kind == "nginx-stale-dns"));

        let leftovers = backend.containers().await.unwrap();
        assert!(!leftovers.iter().any(|c| c.name.starts_with("quayside-helper-")), "helpers are removed");

        let everything = overview(&backend, &Scope::All).await.unwrap();
        println!("all findings: {:#?}", everything.findings);
        let web = overview(&backend, &Scope::Container { id: web_1 }).await.unwrap();
        println!("web nginx: {:#?}", web.proxies);

        // Cancelling mid-probe stops the trace and still removes its helper.
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(2500)).await;
            stop.cancel();
        });
        let request = TraceRequest { source: api, target: "10.255.255.1:81".into(), port: None, allow_pull: false };
        let began = std::time::Instant::now();
        let cancelled = run_trace(&backend, request, cancel, |r| {
            let running = r.steps.iter().find(|s| s.status == StepStatus::Running).map(|s| s.id);
            println!("  {:>5} ms: running {running:?}", began.elapsed().as_millis());
        })
        .await;
        println!("cancelled after {} ms", began.elapsed().as_millis());
        assert!(matches!(cancelled, Err(EngineError::Cancelled)), "{cancelled:?}");
        let leftovers = backend.containers().await.unwrap();
        assert!(!leftovers.iter().any(|c| c.name.starts_with("quayside-helper-")), "cancelled helpers are removed");
    }
}
