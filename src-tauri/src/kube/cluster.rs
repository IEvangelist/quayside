//! Quayside's own Kubernetes, one cluster that runs one of two ways:
//!
//! - In a WSL distro of its own (`quayside-k3s`, Windows only), so it works whichever engine is
//!   selected, WSL Containers included. WSL forwards the distro's ports to this PC, so the API
//!   server is on 127.0.0.1. Setting it up downloads a pinned Alpine root filesystem and k3s
//!   binary, checks each against its SHA-256, and imports the distro into a folder you pick. While
//!   it runs, Quayside holds k3s's process in its job object; stopping terminates the distro, and it
//!   stops with Quayside.
//! - In containers on Docker Engine or Podman, made by k3d (`k3d`), on any OS. Its containers keep
//!   running after Quayside quits, like any others.
//!
//! Either way it runs a k3s version from the bundled table (`versions`), can upgrade to a newer
//! one, and runs metrics-server when asked (`metrics`). Its context, `quayside`, goes into your
//! kubeconfig only when you say so.

use crate::telemetry::TimedSend;
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    k3d::{self, PortMap},
    metrics,
    versions::{self, Release, SupportStatus},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli, datadisk,
        error::{EngineError, EngineResult},
        model::{EngineKind, Support},
        reset::ResetLevel,
        strings,
    },
    http::read_capped_with,
    security::{exe_name, http, sha256_hex},
    state::AppState,
    wsldoctor::inventory,
};

pub const DISTRO: &str = "quayside-k3s";
pub const CONTEXT: &str = "quayside";
pub const KUBECTL_VERSION: &str = "v1.37.4";
pub const ALPINE_VERSION: &str = "3.25.1";
const K3S: &str = "/usr/local/bin/k3s";
const LOG: &str = "/var/log/k3s.log";
const MAX_DOWNLOAD: u64 = 200 << 20;

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

// ───────────── Pinned downloads ─────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Pinned {
    pub url: String,
    pub sha256: &'static str,
}

/// `x86_64` or `aarch64`, as Rust names them.
fn arch() -> &'static str {
    std::env::consts::ARCH
}

pub fn alpine(arch: &str) -> Option<Pinned> {
    let (dir, sha256) = match arch {
        "x86_64" => ("x86_64", "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53"),
        "aarch64" => ("aarch64", "ec3045bc27d4fdb0a6f4405f7f8a71058477832225c03f853f062e949d442964"),
        _ => return None,
    };
    let minor = ALPINE_VERSION.rsplit_once('.').map_or(ALPINE_VERSION, |(m, _)| m);
    Some(Pinned { url: format!("https://dl-cdn.alpinelinux.org/alpine/v{minor}/releases/{dir}/alpine-minirootfs-{ALPINE_VERSION}-{dir}.tar.gz"), sha256 })
}

/// The k3s binary of `release` for this processor.
pub fn k3s(release: &Release, arch: &str) -> Option<Pinned> {
    versions::binary(release, arch).map(|(url, sha256)| Pinned { url, sha256 })
}

pub fn kubectl(os: &str, arch: &str) -> Option<Pinned> {
    let sha256 = match (os, arch) {
        ("windows", "x86_64") => "f167b827e2592ab050128d6d73c6d369fad6e6092b89c27ef1c48b923688acee",
        ("windows", "aarch64") => "70169e0334a33371bd9581b30ccbc74fb74c862154c8695a3db13256c1608d17",
        ("linux", "x86_64") => "dbb78632a3ce9f64c5dbe98bf4200d3063ef67f806745cdf95caf0e1497f4ca8",
        ("linux", "aarch64") => "266da77a984d697e61062c7e37ddfee81b95804913ea7e564a9188a04784d871",
        ("macos", "x86_64") => "c05ca5243893c412800aae8f5fbec76408775bc4df5bff20c0d174cc8a51f410",
        ("macos", "aarch64") => "8d1fa50cc2f7d4bce004a0fd91c3e4d25cb4f8af4ba72c0ca2f6087c594b4e70",
        _ => return None,
    };
    let goos = if os == "macos" { "darwin" } else { os };
    let goarch = if arch == "x86_64" { "amd64" } else { "arm64" };
    let file = if os == "windows" { "kubectl.exe" } else { "kubectl" };
    Some(Pinned { url: format!("https://dl.k8s.io/release/{KUBECTL_VERSION}/bin/{goos}/{goarch}/{file}"), sha256 })
}

/// Downloads a pinned file and checks it, reporting progress every tenth.
async fn fetch(name: &str, pin: &Pinned, token: &CancellationToken, log: Log<'_>) -> EngineResult<Vec<u8>> {
    // An offline bundle may have put this exact download here already.
    if let Some(bytes) = crate::org::bundle::cached(pin.sha256) {
        log(format!("Using {name} from an offline bundle"));
        return Ok(bytes);
    }
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {name}."), detail: Some(e.to_string()) };
    log(format!("Downloading {name}…"));
    let response = http()?.get(crate::org::mirror::url(&pin.url)).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last = 0;
    let download = read_capped_with(response, MAX_DOWNLOAD, |received, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            let tenth = received * 10 / total;
            if tenth > last {
                last = tenth;
                log(format!("{name}: {}%", tenth * 10));
            }
        }
    });
    let bytes = tokio::select! {
        bytes = download => bytes.map_err(|e| net(&e))?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let expected = pin.sha256;
    let (bytes, sha) = tokio::task::spawn_blocking(move || {
        let sha = sha256_hex(&bytes);
        (bytes, sha)
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?;
    if sha != expected {
        return Err(EngineError::Command { message: format!("{name} didn't match its checksum, so Quayside didn't use it."), detail: Some(format!("expected {}\ngot {sha}", pin.sha256)) });
    }
    Ok(bytes)
}

// ───────────── Settings and state ─────────────

/// Where Quayside's cluster runs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ClusterKind {
    /// k3s in the `quayside-k3s` WSL distro. Settings from before there was a choice read as this.
    #[default]
    Wsl,
    /// k3s in containers on Docker Engine or Podman, made by k3d.
    K3d,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    /// The folder holding the distro's disk.
    pub location: Option<PathBuf>,
    /// The API server's port on 127.0.0.1.
    pub port: u16,
    /// Add the `quayside` context to the kubeconfig when the cluster starts.
    pub add_context: bool,
    pub start_with_quayside: bool,
    /// Start the cluster when the Kubernetes page opens on its context and finds it stopped.
    pub start_on_open: bool,
    pub kind: ClusterKind,
    /// The k3s release it runs. Unset for a cluster set up before there was a choice, which runs
    /// `versions::SHIPPED_FIRST`.
    pub version: Option<String>,
    /// Whether Quayside runs metrics-server in it.
    pub metrics: bool,
    /// k3d: the engine its containers run on, its agents, and the ports its load balancer publishes.
    pub engine: Option<EngineKind>,
    pub agents: u8,
    pub ports: Vec<PortMap>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            location: None,
            port: 6443,
            add_context: true,
            start_with_quayside: false,
            start_on_open: false,
            kind: ClusterKind::Wsl,
            version: None,
            metrics: false,
            engine: None,
            agents: 0,
            ports: Vec::new(),
        }
    }
}

impl Saved {
    pub fn version(&self) -> &str {
        self.version.as_deref().unwrap_or(versions::SHIPPED_FIRST)
    }

    pub fn release(&self) -> &'static Release {
        versions::find(self.version()).unwrap_or(&versions::RELEASES[0])
    }

    /// Whether a k3d cluster is set up. A distro's is known from WSL itself.
    fn k3d_set_up(&self) -> bool {
        self.kind == ClusterKind::K3d && self.engine.is_some()
    }

    fn k3d_spec(&self, rootless: bool) -> k3d::Spec {
        k3d::Spec { name: k3d::name(), release: self.release(), agents: self.agents, api_port: self.port, ports: self.ports.clone(), rootless }
    }
}

fn saved_path(data_dir: &Path) -> PathBuf {
    data_dir.join("kube-cluster.json")
}

pub fn saved(data_dir: &Path) -> Saved {
    crate::persist::load_json(&saved_path(data_dir)).unwrap_or_default()
}

fn save(data_dir: &Path, s: &Saved) -> EngineResult<()> {
    CHANGES.fetch_add(1, Ordering::AcqRel);
    crate::persist::write_json(&saved_path(data_dir), s).map_err(|e| EngineError::Io(format!("Couldn't save the cluster's settings: {e}")))
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ClusterState {
    NotInstalled,
    Stopped,
    Starting,
    Running,
    Failed,
}

/// A part of the cluster that something outside Quayside took away, so it can't start as it is.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Damage {
    /// The network k3d made for its containers is gone, as a prune takes a stopped cluster's.
    /// Starting makes it again as k3d made it, and what the cluster stores stays.
    Network { network: String },
    /// Containers or volumes of it are gone. Resetting makes the cluster again, empty.
    Parts { containers: Vec<String>, volumes: Vec<String> },
    /// Its WSL distro was unregistered, and its disk went with it. Setting up makes a new cluster.
    Unregistered { distro: String },
}

impl Damage {
    /// What's gone of a k3d cluster, worst first: parts only a reset brings back, then its network.
    fn of(name: &str, missing: &k3d::Missing) -> Option<Damage> {
        if !missing.containers.is_empty() || !missing.volumes.is_empty() {
            Some(Damage::Parts { containers: missing.containers.clone(), volumes: missing.volumes.clone() })
        } else if missing.network {
            Some(Damage::Network { network: k3d::network_name(name) })
        } else {
            None
        }
    }

    /// Why the cluster can't start as it is, and what brings it back.
    pub fn sentence(&self) -> String {
        match self {
            Damage::Network { network } => format!("Its network, {network}, was removed, so it can't start. Start makes it again as k3d made it."),
            Damage::Parts { containers, volumes } => {
                format!("It can't start: {}. Reset makes the cluster again, empty.", gone(containers, volumes))
            }
            Damage::Unregistered { distro } => {
                format!("Its WSL distro, {distro}, was removed outside Quayside, and what the cluster stored with it. Set it up again for a new one.")
            }
        }
    }
}

/// "k3d-quayside-server-0 and the volume k3d-quayside-server-0-data are gone".
pub fn gone(containers: &[String], volumes: &[String]) -> String {
    let mut parts = Vec::new();
    if !containers.is_empty() {
        parts.push(and_list(containers));
    }
    if !volumes.is_empty() {
        parts.push(format!("the volume{} {}", if volumes.len() == 1 { "" } else { "s" }, and_list(volumes)));
    }
    let verb = if containers.len() + volumes.len() == 1 { "is" } else { "are" };
    format!("{} {verb} gone", parts.join(if containers.len() > 1 { ", and " } else { " and " }))
}

/// One way the cluster could run here, and whether it can.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Runtime {
    pub kind: ClusterKind,
    /// k3d: the engine its containers would run on, the one Quayside uses now.
    pub engine: Option<EngineKind>,
    #[serde(flatten)]
    pub support: Support,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClusterStatus {
    /// Whether Quayside's cluster can run here at all, one way or the other.
    #[serde(flatten)]
    pub support: Support,
    pub state: ClusterState,
    /// How it runs, once it's set up.
    pub kind: Option<ClusterKind>,
    /// The ways it could run here, for setting it up.
    pub runtimes: Vec<Runtime>,
    /// The k3s release it runs, or would run.
    pub version: String,
    pub version_status: SupportStatus,
    /// Releases it can upgrade to, newest first.
    pub upgrades: Vec<String>,
    pub metrics: bool,
    pub engine: Option<EngineKind>,
    pub agents: u8,
    pub ports: Vec<PortMap>,
    pub location: Option<String>,
    /// Where setting up puts the disk when no folder is chosen: `k3s` in Quayside's data folder.
    pub default_location: String,
    pub disk_bytes: Option<u64>,
    pub port: u16,
    pub context: &'static str,
    /// Whether the kubeconfig has the `quayside` context.
    pub in_kubeconfig: bool,
    pub add_context: bool,
    pub start_with_quayside: bool,
    pub start_on_open: bool,
    /// The kubectl Quayside uses, and whether it's the copy Quayside downloaded.
    pub kubectl: Option<String>,
    pub kubectl_downloaded: bool,
    pub kubectl_version: &'static str,
    pub error: Option<String>,
    /// What's gone of a cluster that's set up, when something outside Quayside removed part of it.
    pub damage: Option<Damage>,
}

#[derive(Default)]
struct Running {
    child: Option<tokio::process::Child>,
    starting: bool,
    error: Option<String>,
}

fn runtime() -> std::sync::MutexGuard<'static, Running> {
    static RUNTIME: OnceLock<Mutex<Running>> = OnceLock::new();
    RUNTIME.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether Quayside's cluster is starting or running, from what Quayside started; asks nothing.
pub fn running() -> bool {
    let rt = runtime();
    rt.starting || rt.child.is_some()
}

/// Whether the WSL distro cluster can run here.
pub fn support() -> Support {
    if !cfg!(windows) {
        return Support::Unsupported {
            reason: "A cluster in a WSL distro needs Windows. Quayside's cluster runs in containers on Docker Engine or Podman instead.".into(),
        };
    }
    if wsl_exe().is_none() {
        return Support::Unsupported { reason: "Quayside's own cluster runs in WSL, which isn't installed. Run wsl --install, then check again.".into() };
    }
    Support::Available
}

/// The ways Quayside's cluster could run here, with `active` the engine Quayside uses now.
pub fn runtimes(active: Option<EngineKind>) -> Vec<Runtime> {
    let mut list = Vec::new();
    if cfg!(windows) {
        list.push(Runtime { kind: ClusterKind::Wsl, engine: None, support: support() });
    }
    let k3d = match active {
        Some(engine) => Runtime { kind: ClusterKind::K3d, engine: Some(engine), support: k3d::support(engine) },
        None => Runtime {
            kind: ClusterKind::K3d,
            engine: None,
            support: Support::Unsupported { reason: "Choose Docker Engine or Podman as Quayside's engine first.".into() },
        },
    };
    list.push(k3d);
    list
}

/// Available when any way of running the cluster is, or the reasons none is.
fn overall(runtimes: &[Runtime]) -> Support {
    if runtimes.iter().any(|r| r.support == Support::Available) {
        return Support::Available;
    }
    let reasons: Vec<String> =
        runtimes.iter().filter_map(|r| if let Support::Unsupported { reason } = &r.support { Some(reason.clone()) } else { None }).collect();
    Support::Unsupported { reason: reasons.last().cloned().unwrap_or_else(|| "Quayside's cluster can't run here.".into()) }
}

fn wsl_exe() -> Option<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"])
}

fn wsl() -> EngineResult<PathBuf> {
    wsl_exe().ok_or_else(|| EngineError::Unsupported("WSL isn't available.".into()))
}

fn in_distro(args: &[&str]) -> Vec<String> {
    let mut all = strings(&["-d", DISTRO, "-u", "root", "--exec"]);
    all.extend(args.iter().map(|s| s.to_string()));
    all
}

/// Whether WSL lists the distro, read from its registry entries the way `wsl --list` reads them, so
/// it starts no process. An error means they couldn't be read, which says nothing either way.
async fn registered() -> EngineResult<bool> {
    blocking(|| inventory::read_lxss().map(|lxss| lxss.lists(DISTRO)).map_err(|e| EngineError::Io(e.to_string()))).await
}

/// Runs reads of files, the registry and PATH on the blocking pool, so they hold no async worker.
async fn blocking<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(read).await {
        Ok(value) => value,
        // Only a panic in `read` ends it early: pass it on.
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// How long a status waits for the API server to accept a connection. Windows takes about two
/// seconds to refuse one on a port nothing listens on, so the wait ends first.
const ANSWER: Duration = Duration::from_millis(300);

/// Whether something accepts connections on the port on 127.0.0.1, waiting without holding a worker.
async fn answers(port: u16) -> bool {
    matches!(tokio::time::timeout(ANSWER, tokio::net::TcpStream::connect(("127.0.0.1", port))).await, Ok(Ok(_)))
}

fn disk_of(location: &Path) -> Option<u64> {
    std::fs::metadata(location.join("ext4.vhdx")).ok().map(|m| m.len())
}

/// What every status starts from: the saved settings, kubectl and the kubeconfig.
fn base(data_dir: &Path, s: &Saved) -> ClusterStatus {
    let (kubectl, kubectl_downloaded) = match super::locate() {
        Some(p) => {
            let ours = p.starts_with(tools_dir(data_dir));
            (Some(p.display().to_string()), ours)
        }
        None => (None, false),
    };
    ClusterStatus {
        support: support(),
        state: ClusterState::NotInstalled,
        kind: None,
        runtimes: Vec::new(),
        version: versions::default_version().into(),
        version_status: SupportStatus::Supported,
        upgrades: Vec::new(),
        metrics: s.metrics,
        engine: None,
        agents: 0,
        ports: Vec::new(),
        location: s.location.as_ref().map(|l| l.display().to_string()),
        default_location: data_dir.join("k3s").display().to_string(),
        disk_bytes: s.location.as_deref().and_then(disk_of),
        port: s.port,
        context: CONTEXT,
        in_kubeconfig: kubeconfig_path().and_then(|p| read_kubeconfig(&p).ok()).is_some_and(|t| has_context(&t)),
        add_context: s.add_context,
        start_with_quayside: s.start_with_quayside,
        start_on_open: s.start_on_open,
        kubectl,
        kubectl_downloaded,
        kubectl_version: KUBECTL_VERSION,
        error: None,
        damage: None,
    }
}

/// Fills in the version a cluster that's set up runs, how long it's supported and what it can
/// upgrade to. One that isn't set up shows the version setting up would pick.
fn with_version(mut status: ClusterStatus, s: &Saved) -> ClusterStatus {
    let today = versions::today();
    if status.state != ClusterState::NotInstalled {
        status.version = s.version().to_string();
        status.upgrades = versions::upgrades(s.version()).iter().map(|r| r.version.to_string()).collect();
    }
    status.version_status = versions::status(&status.version, today);
    status
}

/// The WSL distro cluster's status.
pub async fn status(data_dir: &Path) -> ClusterStatus {
    let dir = data_dir.to_path_buf();
    let (s, status) = blocking(move || {
        let s = saved(&dir);
        let status = base(&dir, &s);
        (s, status)
    })
    .await;
    distro_status(status, &s).await
}

/// Whether the distro is worth looking for: Quayside set one up (its folder is saved), a setup is
/// making one, or Quayside runs one. Otherwise WSL isn't asked at all.
fn may_have_distro(s: &Saved, installing: bool, running: bool) -> bool {
    s.location.is_some() || installing || running
}

/// The distro cluster's status, from what every status starts with.
async fn distro_status(mut status: ClusterStatus, s: &Saved) -> ClusterStatus {
    if status.support != Support::Available || !may_have_distro(s, INSTALLING.load(Ordering::Acquire), running()) {
        return with_version(status, s);
    }
    let listed = match registered().await {
        Ok(listed) => listed,
        Err(e) => {
            status.error = Some(format!("Couldn't list WSL's distros: {e}"));
            return with_version(status, s);
        }
    };
    let (starting, child, error) = {
        let rt = runtime();
        (rt.starting, rt.child.is_some(), rt.error.clone())
    };
    let running = listed && child && answers(s.port).await;
    (status.kind, status.state, status.damage) = distro_state(listed, s, starting, running, error.is_some());
    if listed {
        status.error = error;
    }
    with_version(status, s)
}

/// How the distro cluster is, from whether WSL lists its distro, its settings, and what Quayside
/// started: starting, running and answering, or failed. A cluster Quayside set up and didn't
/// remove whose distro WSL no longer lists was unregistered outside Quayside.
fn distro_state(listed: bool, s: &Saved, starting: bool, running: bool, failed: bool) -> (Option<ClusterKind>, ClusterState, Option<Damage>) {
    if !listed {
        let gone = (s.kind == ClusterKind::Wsl && s.location.is_some()).then(|| Damage::Unregistered { distro: DISTRO.into() });
        return (None, ClusterState::NotInstalled, gone);
    }
    let state = if starting {
        ClusterState::Starting
    } else if running {
        ClusterState::Running
    } else if failed {
        ClusterState::Failed
    } else {
        ClusterState::Stopped
    };
    (Some(ClusterKind::Wsl), state, None)
}

/// The k3d cluster's status, from its engine's container list and its API server's port, and
/// when it isn't running, from the engine's volumes and networks too.
async fn k3d_status(mut status: ClusterStatus, s: &Saved, engines: &dyn Engines) -> ClusterStatus {
    status.kind = Some(ClusterKind::K3d);
    status.support = Support::Available;
    (status.location, status.disk_bytes) = (None, None);
    (status.engine, status.agents, status.ports) = (s.engine, s.agents, s.ports.clone());
    let Some(engine) = s.engine else { return with_version(status, s) };
    let spec = s.k3d_spec(false);
    let backend = engines.backend(engine);
    let (found, answering) = tokio::join!(
        async {
            match &backend {
                Some(b) => Some(status_inventory(b, &spec).await),
                None => None,
            }
        },
        answers(s.port)
    );
    let (starting, error) = {
        let rt = runtime();
        (rt.starting, rt.error.clone())
    };
    status.error = error.clone();
    if let Some(Ok(inventory)) = &found {
        status.damage = Damage::of(&spec.name, &inventory.missing);
    }
    status.state = if starting {
        ClusterState::Starting
    } else {
        match found.as_ref().map(|f| f.as_ref().map(|i| i.containers)) {
            Some(Ok(k3d::Containers::Running)) if answering => ClusterState::Running,
            Some(Ok(k3d::Containers::Running)) => ClusterState::Starting,
            Some(Ok(k3d::Containers::Partial)) if answering => {
                status.error = Some("Some of its nodes are stopped. Start brings them back.".into());
                ClusterState::Running
            }
            Some(Ok(_)) if matches!(status.damage, Some(Damage::Parts { .. })) => ClusterState::Failed,
            Some(Ok(k3d::Containers::Partial | k3d::Containers::Stopped)) => {
                if error.is_some() {
                    ClusterState::Failed
                } else {
                    ClusterState::Stopped
                }
            }
            Some(Ok(k3d::Containers::Missing)) => {
                status.error = Some(format!("Its containers aren't on {} anymore. Remove it, then set it up again.", engine.display_name()));
                ClusterState::Failed
            }
            Some(Err(e)) => {
                status.error = Some(format!("Couldn't list {}'s containers: {e}", engine.display_name()));
                ClusterState::Failed
            }
            None if answering => ClusterState::Running,
            None => {
                status.error = Some(format!("It runs on {}. Switch Quayside to {} to start it.", engine.display_name(), engine.display_name()));
                ClusterState::Stopped
            }
        }
    };
    if let Some(damage) = status.damage.as_ref().filter(|_| !starting) {
        status.error = Some(damage.sentence());
    }
    with_version(status, s)
}

/// The engines the cluster can reach: a backend for the one it runs on, when that's ready.
pub trait Engines: Send + Sync {
    fn active(&self) -> Option<EngineKind>;
    fn backend(&self, kind: EngineKind) -> Option<Backend>;
}

impl Engines for AppState {
    fn active(&self) -> Option<EngineKind> {
        AppState::active(self).map(|a| a.kind)
    }

    fn backend(&self, kind: EngineKind) -> Option<Backend> {
        self.backend_for(kind).ok()
    }
}

/// The cluster's engine, ready to use: the active one, or found again when Quayside uses another.
async fn backend_of(engines: &dyn Engines, kind: EngineKind) -> EngineResult<Backend> {
    if let Some(b) = engines.backend(kind) {
        return Ok(b);
    }
    let found = crate::engine::detect(kind).await;
    match (found.state.is_ready(), found.backend()) {
        (true, Some(b)) => Ok(b),
        _ => Err(EngineError::Unsupported(format!("Quayside's cluster runs on {}, which isn't running. Start it, then try again.", kind.display_name()))),
    }
}

/// Quayside's cluster as Settings, the Apps page and the cluster browser show it.
pub async fn current(data_dir: &Path, engines: &dyn Engines) -> ClusterStatus {
    let mut status = found(data_dir, engines).await;
    // A setup in flight has nothing to show until its distro or containers exist; it's starting,
    // rather than there to set up again.
    if status.state == ClusterState::NotInstalled && INSTALLING.load(Ordering::Acquire) {
        status.state = ClusterState::Starting;
    }
    status
}

/// The cluster as its distro or containers show it.
async fn found(data_dir: &Path, engines: &dyn Engines) -> ClusterStatus {
    let (dir, active) = (data_dir.to_path_buf(), engines.active());
    let (s, start, runtimes) = blocking(move || {
        let s = saved(&dir);
        let start = base(&dir, &s);
        (s, start, runtimes(active))
    })
    .await;
    let mut status = if s.k3d_set_up() { k3d_status(start, &s, engines).await } else { distro_status(start, &s).await };
    status.runtimes = runtimes;
    status.support = if status.state == ClusterState::NotInstalled { overall(&status.runtimes) } else { Support::Available };
    status
}

// ───────────── What the status keeps ─────────────

/// Counts the changes Quayside makes to the cluster and its settings, so what the status kept from
/// before one isn't used after it.
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Held while Quayside changes the cluster: it counts as a change when it begins and again when it ends.
struct Changing;

impl Changing {
    fn begin() -> Self {
        CHANGES.fetch_add(1, Ordering::AcqRel);
        Changing
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        CHANGES.fetch_add(1, Ordering::AcqRel);
    }
}

/// How long the window and `quayside cluster` reuse a status: pages and menus that ask together share one read.
const FRESH: Duration = Duration::from_secs(3);

/// What a kept status was read for. A change Quayside made, a start or setup, a failure, or another
/// engine in use reads it again.
#[derive(Clone, PartialEq, Debug)]
struct Asked {
    data_dir: PathBuf,
    active: Option<EngineKind>,
    changes: u64,
    installing: bool,
    starting: bool,
    child: bool,
    failed: bool,
}

impl Asked {
    fn now(data_dir: &Path, engines: &dyn Engines) -> Asked {
        let rt = runtime();
        Asked {
            data_dir: data_dir.to_path_buf(),
            active: engines.active(),
            changes: CHANGES.load(Ordering::Acquire),
            installing: INSTALLING.load(Ordering::Acquire),
            starting: rt.starting,
            child: rt.child.is_some(),
            failed: rt.error.is_some(),
        }
    }
}

struct Kept {
    at: Instant,
    asked: Asked,
    status: ClusterStatus,
}

impl Kept {
    fn serves(&self, asked: &Asked) -> bool {
        self.asked == *asked && self.at.elapsed() < FRESH
    }
}

fn kept_status() -> std::sync::MutexGuard<'static, Option<Kept>> {
    static KEPT: OnceLock<Mutex<Option<Kept>>> = OnceLock::new();
    KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Quayside's cluster as the window and `quayside cluster` read it: `current`, reused for `FRESH`.
pub async fn kept(data_dir: &Path, engines: &dyn Engines) -> ClusterStatus {
    let asked = Asked::now(data_dir, engines);
    if let Some(k) = kept_status().as_ref().filter(|k| k.serves(&asked)) {
        return k.status.clone();
    }
    let status = current(data_dir, engines).await;
    *kept_status() = Some(Kept { at: Instant::now(), asked, status: status.clone() });
    status
}

/// How long the status keeps what's gone of a cluster that isn't running.
const GONE_FOR: Duration = Duration::from_secs(60);

/// What's gone of a k3d cluster that isn't running, as its status last read it. A stopped cluster's
/// volumes and networks change only when something removes them, so its status reads them at most
/// once a minute; a change Quayside makes, or to which of its containers the engine has, reads them again.
#[derive(Clone)]
struct Gone {
    at: Instant,
    changes: u64,
    engine: EngineKind,
    name: String,
    present: Vec<String>,
    missing: k3d::Missing,
}

fn gone_kept() -> std::sync::MutexGuard<'static, Option<Gone>> {
    static GONE: OnceLock<Mutex<Option<Gone>>> = OnceLock::new();
    GONE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

impl Gone {
    fn serves(&self, changes: u64, engine: EngineKind, name: &str, present: &[String]) -> bool {
        self.at.elapsed() < GONE_FOR && self.changes == changes && self.engine == engine && self.name == name && self.present == present
    }
}

/// The cluster's inventory for its status: its containers from the engine's list each time, and what's
/// gone of it from `Gone` while that's fresh.
async fn status_inventory(backend: &Backend, spec: &k3d::Spec) -> EngineResult<k3d::Inventory> {
    let list = k3d::listed(backend).await?;
    let (containers, present) = k3d::found_in(&list, spec);
    if containers == k3d::Containers::Running {
        return Ok(k3d::Inventory { containers, present, missing: k3d::Missing::default() });
    }
    let changes = CHANGES.load(Ordering::Acquire);
    if let Some(missing) = gone_kept().as_ref().filter(|g| g.serves(changes, backend.kind, &spec.name, &present)).map(|g| g.missing.clone()) {
        return Ok(k3d::Inventory { containers, present, missing });
    }
    let missing = k3d::missing_now(backend, spec, &present).await?;
    *gone_kept() =
        Some(Gone { at: Instant::now(), changes, engine: backend.kind, name: spec.name.clone(), present: present.clone(), missing: missing.clone() });
    Ok(k3d::Inventory { containers, present, missing })
}

// ───────────── Setting up, starting and stopping ─────────────

/// `/etc/rancher/k3s/config.yaml`: no Traefik or metrics-server, to keep it small, and a
/// kubeconfig Quayside can read.
pub fn k3s_config(port: u16) -> String {
    format!("write-kubeconfig-mode: \"0644\"\nhttps-listen-port: {port}\nnode-name: quayside\ntls-san:\n  - 127.0.0.1\n  - localhost\ndisable:\n  - traefik\n  - metrics-server\n")
}

/// The first free port of 6443 and 16443 onward, for the API server.
fn free_port() -> u16 {
    std::iter::once(6443).chain(16443..16543).find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap_or(16443)
}

/// Held while a setup runs, so a second can't race it for the distro's name.
struct InstallGuard;

static INSTALLING: AtomicBool = AtomicBool::new(false);

impl InstallGuard {
    fn acquire() -> Option<Self> {
        INSTALLING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok().then_some(InstallGuard)
    }
}

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::Release);
    }
}

/// A staging folder no other setup uses, even in this process.
fn staging_dir() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("quayside-k3s-{}-{nanos:x}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

/// Sets up the distro cluster on the newest release in one go, as the live tests do.
#[cfg(test)]
pub async fn install(data_dir: &Path, location: &Path, add_context: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let Some(_guard) = InstallGuard::acquire() else {
        return Err(EngineError::InvalidInput("Quayside is already setting up the cluster.".into()));
    };
    let release = versions::find(versions::default_version()).unwrap_or(&versions::RELEASES[0]);
    make_distro(data_dir, location, add_context, release, token, log).await?;
    give_data_disk(data_dir, location, log).await;
    start(data_dir, token, log).await
}

/// Downloads Alpine Linux and `release`'s k3s, each checked against its pin, and imports the
/// distro with k3s and its config in it. Nothing is left behind when it fails.
async fn make_distro(data_dir: &Path, location: &Path, add_context: bool, release: &Release, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if let Support::Unsupported { reason } = support() {
        return Err(EngineError::Unsupported(reason));
    }
    let wsl = wsl()?;
    let listed = registered().await.map_err(|e| EngineError::Command {
        message: "Couldn't list WSL's distros, so Quayside didn't set up the cluster. Try again in a moment.".into(),
        detail: Some(e.to_string()),
    })?;
    if listed {
        return Err(EngineError::InvalidInput(format!("WSL already has a distro named {DISTRO}. Remove the cluster first, or start it.")));
    }
    if location.join("ext4.vhdx").exists() {
        return Err(EngineError::InvalidInput(format!("{} already holds a WSL disk. Choose an empty folder.", location.display())));
    }
    let (Some(rootfs_pin), Some(k3s_pin)) = (alpine(arch()), k3s(release, arch())) else {
        return Err(EngineError::Unsupported("Quayside has no k3s download for this processor.".into()));
    };
    let rootfs = fetch(&format!("Alpine Linux {ALPINE_VERSION}"), &rootfs_pin, token, log).await?;
    let binary = fetch(&format!("k3s {}", release.version), &k3s_pin, token, log).await?;
    let staging = staging_dir();
    std::fs::create_dir_all(&staging)?;
    std::fs::create_dir_all(location)?;
    // Only a distro this call imported is unregistered when setup fails.
    let mut imported = false;
    let result = async {
        let (rootfs_file, k3s_file) = (staging.join("rootfs.tar.gz"), staging.join("k3s"));
        std::fs::write(&rootfs_file, &rootfs)?;
        std::fs::write(&k3s_file, &binary)?;
        drop((rootfs, binary));
        log(format!("Creating the {DISTRO} WSL distro in {}…", location.display()));
        let import = ["--import".to_string(), DISTRO.into(), location.display().to_string(), rootfs_file.display().to_string(), "--version".into(), "2".into()];
        cli::run(&wsl, &import, Duration::from_secs(600)).await?;
        imported = true;
        let port = free_port();
        let setup = format!(
            "install -m 0755 \"$(wslpath -u \"$0\")\" {K3S} && mkdir -p /etc/rancher/k3s && printf '%s' \"$1\" > /etc/rancher/k3s/config.yaml && printf '[interop]\\nappendWindowsPath = false\\n' > /etc/wsl.conf"
        );
        cli::run(&wsl, &in_distro(&["sh", "-c", &setup, &k3s_file.display().to_string(), &k3s_config(port)]), ACTION_TIMEOUT).await?;
        let keep = saved(data_dir);
        save(
            data_dir,
            &Saved {
                location: Some(location.to_path_buf()),
                port,
                add_context,
                kind: ClusterKind::Wsl,
                version: Some(release.version.to_string()),
                metrics: false,
                engine: None,
                agents: 0,
                ports: Vec::new(),
                start_with_quayside: keep.start_with_quayside,
                start_on_open: keep.start_on_open,
            },
        )?;
        // wsl.conf applies from the next start.
        let _ = cli::run(&wsl, &strings(&["--terminate", DISTRO]), ACTION_TIMEOUT).await;
        Ok::<(), EngineError>(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    if let Err(e) = result {
        if imported {
            let _ = cli::run(&wsl, &strings(&["--unregister", DISTRO]), ACTION_TIMEOUT).await;
        }
        return Err(e);
    }
    Ok(())
}

/// A new cluster keeps its data on a disk of its own from the start; see `engine::datadisk`.
async fn give_data_disk(data_dir: &Path, location: &Path, log: Log<'_>) -> Option<String> {
    log("Giving the cluster a data disk of its own…".into());
    let target = datadisk::Target { owner: datadisk::Owner::Kubernetes, distro: DISTRO.into(), base: location.to_path_buf() };
    match datadisk::separate(&target, Cluster { data_dir: data_dir.to_path_buf() }, &mut *log).await {
        Ok(()) => None,
        Err(e) => {
            let said = format!("Its data stays on the distro's own disk: {e}");
            log(said.clone());
            Some(said)
        }
    }
}

/// Runs a command in the distro and returns what it printed.
async fn run_in(wsl: &Path, args: &[&str], timeout: Duration) -> EngineResult<String> {
    cli::run(wsl, &in_distro(args), timeout).await
}

/// The API server answers, the node is Ready, and the default service account exists (pods can't
/// be created in `default` until it does).
async fn ready(wsl: &Path) -> bool {
    let script = format!(
        "{K3S} kubectl get --raw /readyz >/dev/null 2>&1 && {K3S} kubectl get serviceaccount default -n default >/dev/null 2>&1 && {K3S} kubectl get nodes -o jsonpath='{{.items[*].status.conditions[?(@.type==\"Ready\")].status}}' 2>/dev/null"
    );
    run_in(wsl, &["sh", "-c", &script], QUERY_TIMEOUT).await.is_ok_and(|out| out.trim() == "True")
}

/// Why k3s stopped, from the end of its log.
async fn last_lines(wsl: &Path) -> String {
    run_in(wsl, &["sh", "-c", &format!("tail -n 15 {LOG} 2>/dev/null | grep -E 'level=(error|fatal)' | tail -n 3")], QUERY_TIMEOUT).await.unwrap_or_default()
}

/// Starts the cluster, whichever way it runs, and adds its context when that's on.
pub async fn start(data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    boot(data_dir, token, log).await?;
    let s = saved(data_dir);
    if s.add_context {
        match add_wsl_context(s.port).await {
            Ok(()) => log(format!("kubectl reaches it as the {CONTEXT} context")),
            Err(e) => log(format!("Couldn't add the {CONTEXT} context to your kubeconfig: {e}")),
        }
    }
    Ok(())
}

/// Starts k3s in the distro and waits for it to be ready.
async fn boot(data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let wsl = wsl()?;
    if !registered().await? {
        return Err(EngineError::InvalidInput("Set up Quayside's cluster first.".into()));
    }
    let s = saved(data_dir);
    let open = answers(s.port).await;
    let had_child = {
        let mut rt = runtime();
        if rt.starting {
            return Err(EngineError::InvalidInput("The cluster is already starting.".into()));
        }
        if rt.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) && open {
            return Ok(());
        }
        if open {
            return Err(EngineError::InvalidInput(format!("Port {} is already in use, so k3s can't listen on it. Stop what's using it, or remove and set up the cluster again to pick another port.", s.port)));
        }
        rt.starting = true;
        rt.error = None;
        rt.child.take().is_some()
    };
    // Dropping the old child only ends wsl.exe; its k3s may still run in the distro.
    if had_child {
        let _ = cli::run(&wsl, &strings(&["--terminate", DISTRO]), ACTION_TIMEOUT).await;
    }
    let result = match datadisk::attach_for(DISTRO).await {
        Ok(()) => start_k3s(&wsl, &s, token, log).await,
        Err(e) => Err(e),
    };
    let result = {
        let mut rt = runtime();
        rt.starting = false;
        match result {
            Ok(child) => {
                rt.child = Some(child);
                Ok(())
            }
            Err(e) => {
                rt.error = Some(e.to_string());
                Err(e)
            }
        }
    };
    if let Err(e) = result {
        let _ = cli::run(&wsl, &strings(&["--terminate", DISTRO]), ACTION_TIMEOUT).await;
        return Err(e);
    }
    Ok(())
}

/// Mounts the cluster's data disk first when it has one, so k3s never starts on empty folders.
fn with_data_disk(then: &str) -> String {
    format!("if [ -f {} ]; then {} || exit 1; fi; {then}", datadisk::CONF, datadisk::MOUNT_SCRIPT)
}

fn k3s_command() -> String {
    format!("exec >>{LOG} 2>&1; {}", with_data_disk(&format!("exec {K3S} server")))
}

async fn start_k3s(wsl: &Path, s: &Saved, token: &CancellationToken, log: Log<'_>) -> EngineResult<tokio::process::Child> {
    log(format!("Starting k3s {}…", s.version()));
    let mut cmd = cli::command(wsl, &in_distro(&["sh", "-c", &k3s_command()]));
    cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = cmd.spawn()?;
    cli::contain(&child);
    let started = Instant::now();
    let mut said = 0;
    loop {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if let Ok(Some(code)) = child.try_wait() {
            let why = last_lines(wsl).await;
            return Err(EngineError::Command { message: format!("k3s stopped while starting ({code})."), detail: (!why.trim().is_empty()).then_some(why) });
        }
        if answers(s.port).await && ready(wsl).await {
            log(format!("The cluster is ready on https://127.0.0.1:{}", s.port));
            return Ok(child);
        }
        let waited = started.elapsed().as_secs();
        if waited > 240 {
            let _ = child.start_kill();
            return Err(EngineError::Timeout(240));
        }
        if waited / 15 > said {
            said = waited / 15;
            log(format!("Waiting for the API server and node ({waited}s)…"));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Stops k3s and everything it runs by terminating the distro.
pub async fn stop() -> EngineResult<()> {
    let _changing = Changing::begin();
    let wsl = wsl()?;
    let child = runtime().child.take();
    let result = cli::run(&wsl, &strings(&["--terminate", DISTRO]), ACTION_TIMEOUT).await.map(drop);
    drop(child);
    result
}

/// Stops the cluster when Quayside quits, if Quayside started it (or is starting it).
pub fn shut_down() {
    let ours = {
        let mut rt = runtime();
        let had_child = rt.child.take().is_some();
        had_child || rt.starting
    };
    if ours && let Some(wsl) = wsl_exe() {
        let mut cmd = std::process::Command::new(wsl);
        cmd.args(["--terminate", DISTRO]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let _ = cmd.output();
    }
}

/// Resets the cluster. `System` stops its distro and starts k3s again, keeping what the cluster
/// runs and stores; `Everything` deletes all of that first, keeping k3s.
pub async fn reset(data_dir: &Path, level: ResetLevel, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    stop().await?;
    if level == ResetLevel::Everything {
        log("Deleting the cluster's workloads and data…".into());
        let wsl = wsl()?;
        datadisk::attach_for(DISTRO).await?;
        run_in(&wsl, &["sh", "-c", &with_data_disk(&format!("rm -rf /var/lib/rancher/k3s /etc/rancher/k3s/k3s.yaml /run/k3s {LOG}"))], ACTION_TIMEOUT).await?;
    }
    start(data_dir, token, log).await
}

/// Quayside's cluster, for moving its data onto a data disk.
#[derive(Clone)]
pub struct Cluster {
    pub data_dir: PathBuf,
}

impl datadisk::Engine for Cluster {
    async fn stop(&self) -> EngineResult<bool> {
        let running = status(&self.data_dir).await.state == ClusterState::Running;
        stop().await?;
        Ok(running)
    }

    async fn start(&self) -> EngineResult<()> {
        start(&self.data_dir, &CancellationToken::new(), &mut |_| {}).await
    }

    async fn inventory(&self) -> EngineResult<String> {
        Ok(String::new())
    }
}

/// The cluster's data disk target, once it's set up.
pub fn data_disk_target(data_dir: &Path) -> Option<datadisk::Target> {
    saved(data_dir).location.map(|base| datadisk::Target { owner: datadisk::Owner::Kubernetes, distro: DISTRO.into(), base })
}

/// Unregisters the distro, which deletes its disk, deletes its data disk, and takes the context
/// out of the kubeconfig.
pub async fn remove(data_dir: &Path) -> EngineResult<()> {
    let _changing = Changing::begin();
    let wsl = wsl()?;
    let _ = stop().await;
    if registered().await? {
        let data_disk = datadisk::let_go(&wsl, DISTRO, "true").await?;
        cli::run(&wsl, &strings(&["--unregister", DISTRO]), ACTION_TIMEOUT).await?;
        if let Some(conf) = data_disk {
            let _ = std::fs::remove_file(&conf.vhdx);
        }
    }
    drop_context()?;
    let s = saved(data_dir);
    if let Some(dir) = &s.location {
        let _ = std::fs::remove_dir(dir);
    }
    save(data_dir, &Saved { location: None, version: None, metrics: false, ..s })?;
    runtime().error = None;
    Ok(())
}

// ───────────── kubeconfig ─────────────

/// Every file kubectl merges: those in `KUBECONFIG`, or `~/.kube/config`.
fn kubeconfig_paths() -> Vec<PathBuf> {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let listed: Vec<PathBuf> = std::env::var("KUBECONFIG").map(|v| v.split(separator).filter(|p| !p.trim().is_empty()).map(PathBuf::from).collect()).unwrap_or_default();
    if !listed.is_empty() {
        return listed;
    }
    dirs_home().map(|h| h.join(".kube").join("config")).into_iter().collect()
}

/// The file kubectl writes to: the first in `KUBECONFIG`, or `~/.kube/config`.
pub fn kubeconfig_path() -> Option<PathBuf> {
    kubeconfig_paths().into_iter().next()
}

/// A kubeconfig's bytes, or `None` when there's no file yet. Any other error (a lock, no access)
/// is an error, so Quayside never replaces a file it couldn't read.
fn read_raw(path: &Path) -> EngineResult<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(EngineError::Io(format!("Couldn't read {}, so Quayside left it alone: {e}", path.display()))),
    }
}

/// Text from UTF-8 (with or without a BOM) or UTF-16 with a BOM, as PowerShell 5.1's `>` writes.
fn decode(bytes: &[u8], path: &Path) -> EngineResult<String> {
    let bad = || EngineError::InvalidInput(format!("{} isn't UTF-8 or UTF-16 text, so Quayside left it alone.", path.display()));
    let utf16 = |rest: &[u8], le: bool| {
        if !rest.len().is_multiple_of(2) {
            return Err(bad());
        }
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) }).collect();
        String::from_utf16(&units).map_err(|_| bad())
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|_| bad()),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8(bytes.to_vec()).map_err(|_| bad()),
    }
}

/// A kubeconfig's text: empty when there's no file yet.
fn read_kubeconfig(path: &Path) -> EngineResult<String> {
    read_raw(path)?.map_or_else(|| Ok(String::new()), |bytes| decode(&bytes, path))
}

/// Where writing `path` should go: the file a symlink points to, so the link stays a link.
fn write_target(path: &Path) -> PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path).unwrap_or_else(|_| match std::fs::read_link(path) {
            Ok(link) => path.parent().map_or(link.clone(), |dir| dir.join(&link)),
            Err(_) => path.to_path_buf(),
        }),
        _ => path.to_path_buf(),
    }
}

/// Whether a kubeconfig sets a current context.
fn sets_current(text: &str) -> bool {
    parse_yaml(text).ok().is_some_and(|v| v.get("current-context").and_then(Value::as_str).is_some_and(|c| !c.is_empty()))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn parse_yaml(text: &str) -> EngineResult<Value> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    oneyaml::from_str::<Value>(text).map_err(|e| EngineError::InvalidInput(format!("The kubeconfig isn't valid YAML: {e}")))
}

fn has_context(text: &str) -> bool {
    parse_yaml(text).ok().and_then(|v| v.get("contexts").and_then(Value::as_array).cloned()).is_some_and(|c| c.iter().any(|x| x.get("name").and_then(Value::as_str) == Some(CONTEXT)))
}

/// Puts `entry` into the named list, replacing one with the same name.
fn upsert(config: &mut Value, list: &str, entry: Value) {
    if !config.get(list).is_some_and(Value::is_array) {
        config[list] = json!([]);
    }
    let items = config[list].as_array_mut().expect("just made it a list");
    items.retain(|x| x.get("name") != entry.get("name"));
    items.push(entry);
}

/// The kubeconfig with k3s's cluster and user as `quayside`, reached on 127.0.0.1. kubectl's
/// current context changes only when there isn't one, here or (`current_elsewhere`) in another
/// file `KUBECONFIG` merges.
pub fn with_context(existing: &str, k3s_yaml: &str, port: u16, current_elsewhere: bool) -> EngineResult<String> {
    let k3s = parse_yaml(k3s_yaml)?;
    let mut cluster = k3s.pointer("/clusters/0/cluster").cloned().ok_or_else(|| EngineError::Io("k3s's kubeconfig has no cluster.".into()))?;
    let user = k3s.pointer("/users/0/user").cloned().ok_or_else(|| EngineError::Io("k3s's kubeconfig has no user.".into()))?;
    cluster["server"] = json!(format!("https://127.0.0.1:{port}"));
    let mut config = parse_yaml(existing)?;
    if !config.is_object() {
        config = json!({ "apiVersion": "v1", "kind": "Config", "preferences": {} });
    }
    upsert(&mut config, "clusters", json!({ "name": CONTEXT, "cluster": cluster }));
    upsert(&mut config, "users", json!({ "name": CONTEXT, "user": user }));
    upsert(&mut config, "contexts", json!({ "name": CONTEXT, "context": { "cluster": CONTEXT, "user": CONTEXT } }));
    if !current_elsewhere && config.get("current-context").and_then(Value::as_str).is_none_or(str::is_empty) {
        config["current-context"] = json!(CONTEXT);
    }
    oneyaml::to_string(&config).map_err(|e| EngineError::Io(e.to_string()))
}

/// The kubeconfig without the `quayside` cluster, user and context.
pub fn without_context(existing: &str) -> EngineResult<String> {
    let mut config = parse_yaml(existing)?;
    for list in ["clusters", "users", "contexts"] {
        if let Some(items) = config.get_mut(list).and_then(Value::as_array_mut) {
            items.retain(|x| x.get("name").and_then(Value::as_str) != Some(CONTEXT));
        }
    }
    if config.get("current-context").and_then(Value::as_str) == Some(CONTEXT) {
        config["current-context"] = json!("");
    }
    oneyaml::to_string(&config).map_err(|e| EngineError::Io(e.to_string()))
}

async fn add_wsl_context(port: u16) -> EngineResult<()> {
    let wsl = wsl()?;
    let k3s_yaml = run_in(&wsl, &["cat", "/etc/rancher/k3s/k3s.yaml"], QUERY_TIMEOUT).await?;
    merge_context(&k3s_yaml, port)
}

/// Puts the cluster's kubeconfig (k3s's or k3d's) into yours as the `quayside` context.
pub(super) fn merge_context(k3s_yaml: &str, port: u16) -> EngineResult<()> {
    let paths = kubeconfig_paths();
    let path = paths.first().cloned().ok_or_else(|| EngineError::Io("Couldn't find your home folder.".into()))?;
    let raw = read_raw(&path)?;
    let existing = raw.as_deref().map_or_else(|| Ok(String::new()), |bytes| decode(bytes, &path))?;
    // A file Quayside can't read might set it, so only a readable one without it counts.
    let current_elsewhere = paths[1..].iter().any(|p| read_kubeconfig(p).map_or(true, |t| sets_current(&t)));
    let next = with_context(&existing, k3s_yaml, port, current_elsewhere)?;
    let target = write_target(&path);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // One backup, from before Quayside first changed it, byte for byte.
    let backup = target.with_extension("quayside-backup");
    if let Some(raw) = raw.filter(|r| !r.is_empty())
        && !backup.exists()
    {
        std::fs::write(&backup, raw)?;
    }
    crate::persist::write_atomic(&target, next.as_bytes())?;
    Ok(())
}

// ───────────── Images and kubectl ─────────────

/// Copies an image from the engine into the distro cluster's containerd, so pods can use it
/// without a registry (with `imagePullPolicy: IfNotPresent` or `Never`).
pub async fn load_image(backend: &Backend, image: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let image = cli::operand(image, "image")?;
    let wsl = wsl()?;
    if runtime().child.is_none() {
        return Err(EngineError::InvalidInput("Start Quayside's cluster first.".into()));
    }
    log(format!("Copying {image} from {} into the cluster…", backend.kind.display_name()));
    let k3s = Backend { kind: EngineKind::Docker, exe: wsl, prefix: in_distro(&[K3S]) };
    crate::migrate::pipe(backend, vec!["save".into(), image.clone()], &k3s, strings(&["ctr", "-n", "k8s.io", "images", "import", "-"]), token).await?;
    log(format!("{image} is in the cluster"));
    Ok(())
}

fn tools_dir(data_dir: &Path) -> PathBuf {
    crate::dockertools::bin_dir(data_dir)
}

/// Downloads the pinned kubectl beside Quayside's docker CLI.
pub async fn install_kubectl(data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<PathBuf> {
    let _changing = Changing::begin();
    let pin = kubectl(std::env::consts::OS, arch()).ok_or_else(|| EngineError::Unsupported("Quayside has no kubectl download for this PC.".into()))?;
    let bytes = fetch(&format!("kubectl {KUBECTL_VERSION}"), &pin, token, log).await?;
    let path = tools_dir(data_dir).join(exe_name("kubectl"));
    crate::dockertools::write_executable(&path, &bytes)?;
    // What `programs` checks it against when another account could have changed it.
    crate::programs::record(&path, &crate::security::sha256_hex(&bytes));
    log(format!("kubectl {KUBECTL_VERSION} verified and installed in {}", path.display()));
    Ok(path)
}

/// The kubectl Quayside uses, downloading the pinned one first when there's none, and whether it
/// had to.
async fn ensure_kubectl(data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<(PathBuf, bool)> {
    match super::locate() {
        Some(found) => Ok((found, false)),
        None => install_kubectl(data_dir, token, log).await.map(|p| (p, true)),
    }
}

// ───────────── A kubeconfig of the cluster's own ─────────────

/// The cluster's kubeconfig in a file only this run reads, deleted when it's dropped, so Quayside
/// reaches the cluster whether or not your kubeconfig has its context.
pub struct OwnKubeconfig(PathBuf);

impl OwnKubeconfig {
    pub fn write(k3s_yaml: &str, port: u16) -> EngineResult<OwnKubeconfig> {
        let text = with_context("", k3s_yaml, port, false)?;
        let path = staging_dir().with_extension("kubeconfig");
        crate::persist::write_atomic(&path, text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(OwnKubeconfig(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn kubectl(&self) -> EngineResult<super::Kubectl> {
        let exe = super::locate().ok_or_else(super::not_set_up)?;
        Ok(super::Kubectl { exe, context: CONTEXT.into(), global: vec!["--kubeconfig".into(), self.0.display().to_string()] })
    }
}

impl Drop for OwnKubeconfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The cluster's own kubeconfig, from k3s in the distro or from k3d.
pub async fn own_kubeconfig(data_dir: &Path, engines: &dyn Engines) -> EngineResult<OwnKubeconfig> {
    let s = saved(data_dir);
    let yaml = match s.engine.filter(|_| s.k3d_set_up()) {
        Some(engine) => {
            let backend = backend_of(engines, engine).await?;
            let runner = k3d::runner(&backend, data_dir, &CancellationToken::new(), &mut |_| {}).await?;
            k3d::kubeconfig(&runner, &k3d::name()).await?
        }
        None => run_in(&wsl()?, &["cat", "/etc/rancher/k3s/k3s.yaml"], QUERY_TIMEOUT).await?,
    };
    OwnKubeconfig::write(&yaml, s.port)
}

/// How long the nodes and the API server get to be ready.
const READY_WAIT: Duration = Duration::from_secs(240);

/// Answers in a row, a second apart, that count as the API server answering steadily.
const STEADY_ANSWERS: usize = 4;

/// The longest the API server gets to answer steadily once the nodes are Ready.
const STEADY_WAIT: Duration = Duration::from_secs(30);

/// Waits until `want` nodes are Ready, pods can be made in `default`, and the API server answers
/// steadily through the kubeconfig's address. Right after a start, k3s lists the nodes it had
/// before it stopped as soon as it first answers, and a node whose address in the cluster isn't
/// its container's stops as it starts until the two agree (`k3d::start_containers`), so one answer
/// isn't enough. It asks for `/version`, which doesn't wait on k3s's own checks. When the answers
/// aren't steady after `STEADY_WAIT`, the start goes on, as it did before it waited.
async fn wait_nodes(k: &super::Kubectl, want: usize, token: &CancellationToken, log: Log<'_>) -> EngineResult<usize> {
    let started = Instant::now();
    let mut said = 0;
    let ready = loop {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        let nodes = k.run(super::args(["get", "nodes", "-o", "json"]), QUERY_TIMEOUT).await.ok().and_then(|out| serde_json::from_str::<Value>(&out).ok());
        let ready = nodes.as_ref().map_or(0, ready_nodes);
        if ready >= want && k.run(super::args(["get", "serviceaccount", "default", "-n", "default", "-o", "name"]), QUERY_TIMEOUT).await.is_ok() {
            break ready;
        }
        let waited = started.elapsed().as_secs();
        if waited > READY_WAIT.as_secs() {
            return Err(EngineError::Command { message: format!("{ready} of {want} nodes were Ready after 4 minutes."), detail: None });
        }
        if waited / 15 > said {
            said = waited / 15;
            log(format!("{ready} of {want} nodes Ready ({waited}s)…"));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    let answers = || {
        let waited = started.elapsed().as_secs();
        if waited / 15 > said {
            said = waited / 15;
            log(format!("{ready} of {want} nodes Ready; waiting for the API server ({waited}s)…"));
        }
        async move { k.run(super::args(["get", "--raw", "/version"]), QUERY_TIMEOUT).await.is_ok() }
    };
    let within = READY_WAIT.saturating_sub(started.elapsed()).min(STEADY_WAIT);
    if !answers_steadily(answers, STEADY_ANSWERS, Duration::from_secs(1), within, token).await? {
        log(format!("{ready} of {want} nodes Ready; the API server isn't answering steadily yet, so going on."));
    }
    Ok(ready)
}

/// Whether `answer` succeeds `need` times in a row, `every` apart, within `within`. An answer that
/// fails starts the count again.
async fn answers_steadily<F, Fut>(mut answer: F, need: usize, every: Duration, within: Duration, token: &CancellationToken) -> EngineResult<bool>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + within;
    let mut run = 0;
    loop {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        run = if answer().await { run + 1 } else { 0 };
        if run >= need {
            return Ok(true);
        }
        if tokio::time::Instant::now() + every > deadline {
            return Ok(false);
        }
        tokio::time::sleep(every).await;
    }
}

/// How many nodes in `kubectl get nodes -o json` are Ready.
pub fn ready_nodes(list: &Value) -> usize {
    list.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|n| {
            n.pointer("/status/conditions").and_then(Value::as_array).is_some_and(|cs| {
                cs.iter().any(|c| c.get("type").and_then(Value::as_str) == Some("Ready") && c.get("status").and_then(Value::as_str) == Some("True"))
            })
        })
        .count()
}

// ───────────── Steps ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Running,
    Done,
    Skipped,
    /// Done, but not as hoped: the cluster runs without it.
    Warn,
    Failed,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub id: &'static str,
    pub title: String,
}

/// What a setup or upgrade reports as it goes: its steps, then each as it starts and ends, and
/// the lines the tools print.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SetupEvent {
    Steps { steps: Vec<StepInfo> },
    Step { id: &'static str, status: StepStatus, summary: Option<String>, elapsed_ms: Option<u64> },
    Log { line: String },
}

/// Sends a setup's steps as they start and end.
pub struct Steps<'a> {
    send: &'a mut (dyn FnMut(SetupEvent) + Send),
    current: Option<(&'static str, Instant)>,
}

impl<'a> Steps<'a> {
    pub fn new(send: &'a mut (dyn FnMut(SetupEvent) + Send)) -> Self {
        Steps { send, current: None }
    }

    pub fn plan(&mut self, steps: Vec<StepInfo>) {
        (self.send)(SetupEvent::Steps { steps });
    }

    pub fn begin(&mut self, id: &'static str) {
        self.current = Some((id, Instant::now()));
        (self.send)(SetupEvent::Step { id, status: StepStatus::Running, summary: None, elapsed_ms: None });
    }

    pub fn end(&mut self, status: StepStatus, summary: Option<String>) {
        if let Some((id, started)) = self.current.take() {
            (self.send)(SetupEvent::Step { id, status, summary, elapsed_ms: Some(started.elapsed().as_millis() as u64) });
        }
    }

    pub fn skip(&mut self, id: &'static str, why: impl Into<String>) {
        (self.send)(SetupEvent::Step { id, status: StepStatus::Skipped, summary: Some(why.into()), elapsed_ms: None });
    }

    /// Ends the running step with `result`: done with `summary`, or failed with the error.
    pub fn ok<T>(&mut self, result: EngineResult<T>, summary: impl FnOnce(&T) -> Option<String>) -> EngineResult<T> {
        match &result {
            Ok(v) => self.end(StepStatus::Done, summary(v)),
            Err(EngineError::Cancelled) => self.end(StepStatus::Failed, Some("Cancelled".into())),
            Err(e) => self.end(StepStatus::Failed, Some(e.to_string())),
        }
        result
    }

    pub fn line(&mut self, line: String) {
        (self.send)(SetupEvent::Log { line });
    }

    /// A log for the tools a step runs, whose lines become the step's.
    pub fn logger(&mut self) -> impl FnMut(String) + Send + '_ {
        move |line| self.line(line)
    }
}

// ───────────── Setting up, with a plan ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SetupRequest {
    pub kind: ClusterKind,
    pub version: String,
    #[serde(default)]
    pub metrics: bool,
    #[serde(default = "yes")]
    pub add_context: bool,
    /// The distro's folder; Quayside's data folder when it's left out.
    pub location: Option<String>,
    #[serde(default)]
    pub agents: u8,
    #[serde(default)]
    pub ports: Vec<PortMap>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanLine {
    /// download, create, volume, lock, kubeconfig, metrics or keep.
    pub icon: &'static str,
    pub text: String,
}

/// What setting up would change, before it does.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub lines: Vec<PlanLine>,
    /// What stops it, each in a sentence. Empty when it can go ahead.
    pub problems: Vec<String>,
    pub steps: Vec<StepInfo>,
    pub api_port: u16,
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn nodes_text(agents: u8) -> String {
    match agents {
        0 => "1 server".into(),
        1 => "1 server and 1 agent".into(),
        n => format!("1 server and {n} agents"),
    }
}

fn location_of(data_dir: &Path, request: &SetupRequest) -> PathBuf {
    request.location.as_deref().map(str::trim).filter(|l| !l.is_empty()).map_or_else(|| data_dir.join("k3s"), PathBuf::from)
}

/// The steps a setup takes, in order.
pub fn setup_steps(request: &SetupRequest, engine: Option<EngineKind>) -> Vec<StepInfo> {
    let step = |id, title: String| StepInfo { id, title };
    let mut steps = vec![step("kubectl", "Get kubectl".into())];
    match request.kind {
        ClusterKind::Wsl => {
            steps.push(step("download", format!("Download Alpine Linux and k3s {}", request.version)));
            steps.push(step("distro", format!("Create the {DISTRO} WSL distro")));
            steps.push(step("disk", "Give it a data disk of its own".into()));
            steps.push(step("start", "Start k3s".into()));
        }
        ClusterKind::K3d => {
            let on = engine.map_or("the engine".into(), |e| e.display_name().to_string());
            steps.push(step("tool", format!("Get k3d {}", crate::dockertools::K3D_VERSION)));
            steps.push(step("create", format!("Create {} on {on}", nodes_text(request.agents))));
            steps.push(step("ready", "Wait for the nodes".into()));
        }
    }
    steps.push(step("context", format!("Add the {CONTEXT} context")));
    steps.push(step("metrics", "Start metrics-server".into()));
    steps
}

/// What setting up with `request` would do and what stops it, from the settings, this computer's
/// ports and the engine Quayside uses (`active`). Nothing changes.
pub fn plan(data_dir: &Path, request: &SetupRequest, active: Option<EngineKind>, set_up: bool) -> Plan {
    let mut problems = Vec::new();
    let mut lines = Vec::new();
    let line = |icon: &'static str, text: String| PlanLine { icon, text };
    let api_port = free_port();
    if set_up {
        problems.push("Quayside's cluster is set up already. Remove it to set it up another way.".into());
    }
    let release = versions::find(&request.version);
    if release.is_none() {
        problems.push(format!("{} isn't a k3s version Quayside knows.", request.version));
    }
    let runtime = runtimes(active).into_iter().find(|r| r.kind == request.kind);
    match runtime.map(|r| r.support) {
        Some(Support::Unsupported { reason }) => problems.push(reason),
        None => problems.push(support_reason(request.kind)),
        Some(Support::Available) => {}
    }
    if super::locate().is_none() {
        lines.push(line("download", format!("Downloads kubectl {KUBECTL_VERSION} into Quayside's tools folder, checked against a pinned checksum.")));
    }
    let kubeconfig = kubeconfig_path().map_or_else(|| "your kubeconfig".into(), |p| p.display().to_string());
    match request.kind {
        ClusterKind::Wsl => {
            let location = location_of(data_dir, request);
            if !location.is_absolute() {
                problems.push("Choose a folder for the cluster's disk.".into());
            } else if location.join("ext4.vhdx").exists() {
                problems.push(format!("{} already holds a WSL disk. Choose an empty folder.", location.display()));
            }
            lines.push(line(
                "download",
                format!("Downloads Alpine Linux {ALPINE_VERSION} and k3s {} (about 85 MB), each checked against a pinned checksum.", request.version),
            ));
            lines.push(line("create", format!("Creates a WSL distro named {DISTRO} with its disk in {}.", location.display())));
            lines.push(line("lock", format!("Its API server listens on 127.0.0.1:{api_port}, reachable from this computer only.")));
            lines.push(line("keep", "It stops when Quayside quits.".into()));
        }
        ClusterKind::K3d => {
            let on = active.map_or("the engine".into(), |e| e.display_name().to_string());
            if request.agents > k3d::MAX_AGENTS {
                problems.push(format!("A cluster has up to {} agents.", k3d::MAX_AGENTS));
            }
            if let Err(e) = k3d::check_ports(api_port, &request.ports) {
                problems.push(e.to_string());
            }
            for p in &request.ports {
                if p.host != 0 && !port_free(p.host) {
                    problems.push(format!("Port {} is in use on this computer.", p.host));
                }
            }
            if !crate::dockertools::kube_tool_current(data_dir, crate::dockertools::Tool::K3d) {
                lines.push(line(
                    "download",
                    format!("Downloads k3d {} into Quayside's tools folder, checked against a pinned checksum.", crate::dockertools::K3D_VERSION),
                ));
            }
            if let Some(release) = release {
                lines.push(line("download", format!("{on} pulls rancher/k3s {} (about 70 MB), pinned by its digest.", release.version.replace('+', "-"))));
            }
            let spec = k3d::Spec {
                name: k3d::name(),
                release: release.unwrap_or(&versions::RELEASES[0]),
                agents: request.agents.min(k3d::MAX_AGENTS),
                api_port,
                ports: request.ports.clone(),
                rootless: false,
            };
            lines.push(line(
                "create",
                format!(
                    "Creates {} as containers on {on}: {}, with a load balancer, k3d-{}-serverlb.",
                    nodes_text(spec.agents),
                    and_list(&spec.nodes()),
                    k3d::name()
                ),
            ));
            lines.push(line("volume", format!("Keeps each node's data in volumes named k3d-{}-*-data and -node, so an upgrade keeps it.", k3d::name())));
            let mut published = vec![format!("the API server on 127.0.0.1:{api_port}")];
            published.extend(request.ports.iter().map(|p| format!("127.0.0.1:{} to port {}", p.host, p.cluster)));
            lines.push(line("lock", format!("Publishes {}, reachable from this computer only.", and_list(&published))));
            lines.push(line("keep", "Its containers keep running after Quayside quits, like any others. Stop stops them.".into()));
        }
    }
    if request.add_context {
        lines.push(line("kubeconfig", format!("Adds a {CONTEXT} context to {kubeconfig}, keeping a copy of the file as it was.")));
    }
    if request.metrics {
        lines.push(line("metrics", format!("Runs metrics-server {} in kube-system, which asks for about 70 MB of memory.", metrics::METRICS_SERVER_VERSION)));
    }
    Plan { lines, problems, steps: setup_steps(request, active), api_port }
}

fn support_reason(kind: ClusterKind) -> String {
    match kind {
        ClusterKind::Wsl => "A cluster in a WSL distro needs Windows.".into(),
        ClusterKind::K3d => "Choose Docker Engine or Podman as Quayside's engine first.".into(),
    }
}

/// Sets up Quayside's cluster as `request` asks, reporting each step.
pub async fn setup(data_dir: &Path, engines: &dyn Engines, request: &SetupRequest, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let Some(_guard) = InstallGuard::acquire() else {
        return Err(EngineError::InvalidInput("Quayside is already setting up the cluster.".into()));
    };
    let set_up = found(data_dir, engines).await.state != ClusterState::NotInstalled;
    let active = engines.active();
    let plan = plan(data_dir, request, active, set_up);
    if let Some(problem) = plan.problems.first() {
        return Err(EngineError::InvalidInput(problem.clone()));
    }
    let release =
        versions::find(&request.version).ok_or_else(|| EngineError::InvalidInput(format!("{} isn't a k3s version Quayside knows.", request.version)))?;
    steps.plan(plan.steps.clone());

    steps.begin("kubectl");
    let got = {
        let mut log = steps.logger();
        ensure_kubectl(data_dir, token, &mut log).await
    };
    steps.ok(got, |(path, fetched)| {
        Some(if *fetched { format!("kubectl {KUBECTL_VERSION}, verified against its pinned checksum") } else { format!("Using {}", path.display()) })
    })?;

    let kc = match request.kind {
        ClusterKind::Wsl => Box::pin(setup_wsl(data_dir, request, release, token, steps)).await?,
        ClusterKind::K3d => {
            let engine = active.ok_or(EngineError::NoEngine)?;
            let backend = backend_of(engines, engine).await?;
            Box::pin(setup_k3d(data_dir, &backend, request, release, plan.api_port, token, steps)).await?
        }
    };
    Box::pin(finish_setup(data_dir, request, &kc, token, steps)).await;
    Ok(())
}

/// Sets up a k3d cluster for another module's live test, under the throwaway name `k3d::use_name`
/// gave it and beside whatever cluster this computer has, which `setup` would refuse to replace.
/// The cluster's own live test does the same from inside this module.
#[cfg(test)]
pub(crate) async fn setup_throwaway(
    data_dir: &Path,
    backend: &Backend,
    request: &SetupRequest,
    token: &CancellationToken,
    steps: &mut Steps<'_>,
) -> EngineResult<()> {
    assert!(request.kind == ClusterKind::K3d && k3d::name() != k3d::NAME, "a live test sets up only a k3d cluster with a name of its own");
    let release =
        versions::find(&request.version).ok_or_else(|| EngineError::InvalidInput(format!("{} isn't a k3s version Quayside knows.", request.version)))?;
    let kc = Box::pin(setup_k3d(data_dir, backend, request, release, free_port(), token, steps)).await?;
    Box::pin(finish_setup(data_dir, request, &kc, token, steps)).await;
    Ok(())
}

async fn setup_wsl(
    data_dir: &Path,
    request: &SetupRequest,
    release: &Release,
    token: &CancellationToken,
    steps: &mut Steps<'_>,
) -> EngineResult<OwnKubeconfig> {
    let location = location_of(data_dir, request);
    steps.begin("download");
    let made = {
        let mut log = steps.logger();
        make_distro(data_dir, &location, request.add_context, release, token, &mut log).await
    };
    // Downloading and importing happen in one go, so the distro step closes with it.
    steps.ok(made, |_| Some(format!("Alpine Linux {ALPINE_VERSION} and k3s {}, verified", release.version)))?;
    steps.begin("distro");
    steps.end(StepStatus::Done, Some(format!("{DISTRO}, in {}", location.display())));
    steps.begin("disk");
    let disk = {
        let mut log = steps.logger();
        give_data_disk(data_dir, &location, &mut log).await
    };
    match disk {
        None => steps.end(StepStatus::Done, Some("Its data lives on a disk of its own".into())),
        Some(why) => steps.end(StepStatus::Warn, Some(why)),
    }
    steps.begin("start");
    let booted = {
        let mut log = steps.logger();
        boot(data_dir, token, &mut log).await
    };
    let port = saved(data_dir).port;
    steps.ok(booted, |_| Some(format!("Ready on https://127.0.0.1:{port}")))?;
    let yaml = run_in(&wsl()?, &["cat", "/etc/rancher/k3s/k3s.yaml"], QUERY_TIMEOUT).await?;
    OwnKubeconfig::write(&yaml, port)
}

async fn setup_k3d(
    data_dir: &Path,
    backend: &Backend,
    request: &SetupRequest,
    release: &'static Release,
    api_port: u16,
    token: &CancellationToken,
    steps: &mut Steps<'_>,
) -> EngineResult<OwnKubeconfig> {
    steps.begin("tool");
    let had = crate::dockertools::kube_tool_current(data_dir, crate::dockertools::Tool::K3d);
    let runner = {
        let mut log = steps.logger();
        k3d::runner(backend, data_dir, token, &mut log).await
    };
    let runner = steps.ok(runner, |_| Some(if had { "Quayside has it already".into() } else { "Verified against its pinned checksum".into() }))?;
    if k3d::containers(backend, &k3d::name()).await? != k3d::Containers::Missing {
        return Err(EngineError::InvalidInput(format!(
            "{} already has a k3d cluster named {}. Delete it with k3d first, or remove it from Quayside.",
            backend.kind.display_name(),
            k3d::name()
        )));
    }
    let spec = k3d::Spec { name: k3d::name(), release, agents: request.agents, api_port, ports: request.ports.clone(), rootless: runner.rootless };
    steps.begin("create");
    {
        let mut rt = runtime();
        rt.starting = true;
        rt.error = None;
    }
    let made = {
        let mut log = steps.logger();
        Box::pin(k3d::create(&runner, backend, &spec, None, token, &mut log)).await
    };
    runtime().starting = false;
    if let Err(e) = made {
        steps.ok::<()>(Err(e), |_| None).err();
        // A failed setup leaves nothing behind.
        let _ = k3d::delete(&runner, &k3d::name(), &CancellationToken::new(), &mut |_| {}).await;
        let _ = k3d::remove_volumes(backend, &k3d::name(), request.agents).await;
        return Err(EngineError::Command { message: "k3d couldn't create the cluster, so Quayside removed what it had made.".into(), detail: None });
    }
    let keep = saved(data_dir);
    save(
        data_dir,
        &Saved {
            location: None,
            port: api_port,
            add_context: request.add_context,
            start_with_quayside: keep.start_with_quayside,
            start_on_open: keep.start_on_open,
            kind: ClusterKind::K3d,
            version: Some(release.version.to_string()),
            metrics: false,
            engine: Some(backend.kind),
            agents: request.agents,
            ports: request.ports.clone(),
        },
    )?;
    steps.end(StepStatus::Done, Some(format!("{} on {}, API server on 127.0.0.1:{api_port}", nodes_text(request.agents), backend.kind.display_name())));
    steps.begin("ready");
    let kc = async {
        let kc = OwnKubeconfig::write(&k3d::kubeconfig(&runner, &k3d::name()).await?, api_port)?;
        let k = kc.kubectl()?;
        let mut log = |_: String| {};
        let ready = wait_nodes(&k, spec.nodes().len(), token, &mut log).await?;
        Ok::<_, EngineError>((kc, ready))
    }
    .await;
    let (kc, _) = steps.ok(kc, |(_, ready)| Some(format!("{ready} node{} Ready", if *ready == 1 { "" } else { "s" })))?;
    Ok(kc)
}

/// The steps after the cluster runs, which it can do without: its context and metrics-server.
async fn finish_setup(data_dir: &Path, request: &SetupRequest, kc: &OwnKubeconfig, token: &CancellationToken, steps: &mut Steps<'_>) {
    let port = saved(data_dir).port;
    if request.add_context {
        steps.begin("context");
        let yaml = std::fs::read_to_string(kc.path()).map_err(EngineError::from);
        match yaml.and_then(|y| merge_context(&y, port)) {
            Ok(()) => steps.end(StepStatus::Done, Some(format!("kubectl, Helm and your editor reach it as {CONTEXT}"))),
            Err(e) => steps.end(StepStatus::Warn, Some(format!("Couldn't add it to your kubeconfig: {e}"))),
        }
    } else {
        steps.skip("context", "Off: Quayside reaches the cluster on its own");
    }
    if request.metrics {
        steps.begin("metrics");
        let on = match kc.kubectl() {
            Ok(k) => {
                let mut log = steps.logger();
                Box::pin(metrics::turn_on(&k, token, &mut log)).await
            }
            Err(e) => Err(e),
        };
        match on {
            Ok(()) => {
                let mut s = saved(data_dir);
                s.metrics = true;
                let _ = save(data_dir, &s);
                steps.end(StepStatus::Done, Some("CPU and memory show in the cluster browser".into()));
            }
            Err(e) => steps.end(StepStatus::Warn, Some(format!("{e} Turn it on again from Settings > Kubernetes."))),
        }
    } else {
        steps.skip("metrics", "Off: turn it on in Settings > Kubernetes for CPU and memory");
    }
}

// ───────────── Upgrading ─────────────

/// Moves the cluster to a newer k3s release, keeping what it runs and stores.
pub async fn upgrade(data_dir: &Path, engines: &dyn Engines, to: &str, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if current(data_dir, engines).await.state == ClusterState::NotInstalled {
        return Err(EngineError::InvalidInput("Set up Quayside's cluster first.".into()));
    }
    if let Some(problem) = versions::upgrade_problem(s.version(), to) {
        return Err(EngineError::InvalidInput(problem));
    }
    let release = versions::find(to).ok_or_else(|| EngineError::InvalidInput(format!("{to} isn't a k3s version Quayside knows.")))?;
    let Some(_guard) = InstallGuard::acquire() else {
        return Err(EngineError::InvalidInput("Quayside is already changing the cluster.".into()));
    };
    match s.engine.filter(|_| s.k3d_set_up()) {
        Some(engine) => {
            let backend = backend_of(engines, engine).await?;
            Box::pin(upgrade_k3d(data_dir, &backend, &s, release, token, steps)).await
        }
        None => Box::pin(upgrade_wsl(data_dir, &s, release, token, steps)).await,
    }
}

async fn upgrade_wsl(data_dir: &Path, s: &Saved, release: &Release, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    let (from, to) = (s.version().to_string(), release.version);
    let step = |id, title: String| StepInfo { id, title };
    steps.plan(vec![
        step("download", format!("Download k3s {to}")),
        step("stop", format!("Stop k3s {from}")),
        step("swap", format!("Put k3s {to} in place")),
        step("start", format!("Start k3s {to}")),
        step("context", format!("Refresh the {CONTEXT} context")),
    ]);
    let pin = k3s(release, arch()).ok_or_else(|| EngineError::Unsupported("Quayside has no k3s download for this processor.".into()))?;
    steps.begin("download");
    let binary = {
        let mut log = steps.logger();
        fetch(&format!("k3s {to}"), &pin, token, &mut log).await
    };
    let binary = steps.ok(binary, |_| Some("Verified against its pinned checksum".into()))?;
    steps.begin("stop");
    steps.ok(stop().await, |_| None)?;
    steps.begin("swap");
    let swapped = async {
        let wsl = wsl()?;
        let staging = staging_dir();
        std::fs::create_dir_all(&staging)?;
        let file = staging.join("k3s");
        std::fs::write(&file, &binary)?;
        let script = format!("install -m 0755 \"$(wslpath -u \"$0\")\" {K3S}");
        let result = run_in(&wsl, &["sh", "-c", &script, &file.display().to_string()], ACTION_TIMEOUT).await;
        let _ = std::fs::remove_dir_all(&staging);
        result?;
        let mut next = saved(data_dir);
        next.version = Some(to.to_string());
        save(data_dir, &next)
    }
    .await;
    steps.ok(swapped, |_| Some(format!("{K3S} is k3s {to}")))?;
    steps.begin("start");
    let booted = {
        let mut log = steps.logger();
        boot(data_dir, token, &mut log).await
    };
    steps.ok(booted, |_| Some(format!("Ready on k3s {to}")))?;
    refresh_context(s, add_wsl_context(s.port).await, steps);
    Ok(())
}

async fn upgrade_k3d(
    data_dir: &Path,
    backend: &Backend,
    s: &Saved,
    release: &'static Release,
    token: &CancellationToken,
    steps: &mut Steps<'_>,
) -> EngineResult<()> {
    let to = release.version;
    let step = |id, title: String| StepInfo { id, title };
    steps.plan(vec![
        step("tool", format!("Get k3d {}", crate::dockertools::K3D_VERSION)),
        step("token", "Read the cluster's join token".into()),
        step("delete", "Remove its containers, keeping its data volumes".into()),
        step("create", format!("Create {} on k3s {to}", nodes_text(s.agents))),
        step("ready", "Wait for the nodes".into()),
        step("context", format!("Refresh the {CONTEXT} context")),
    ]);
    steps.begin("tool");
    let runner = {
        let mut log = steps.logger();
        k3d::runner(backend, data_dir, token, &mut log).await
    };
    let runner = steps.ok(runner, |_| None)?;
    steps.begin("token");
    let join = join_token(&runner, backend).await;
    let join = steps.ok(join, |_| Some("The new containers join the data with it".into()))?;
    steps.begin("delete");
    let deleted = {
        let mut log = steps.logger();
        k3d::delete(&runner, &k3d::name(), token, &mut log).await
    };
    steps.ok(deleted, |_| None)?;
    let spec = k3d::Spec { release, ..s.k3d_spec(runner.rootless) };
    steps.begin("create");
    {
        let mut rt = runtime();
        rt.starting = true;
        rt.error = None;
    }
    let made = {
        let mut log = steps.logger();
        Box::pin(k3d::create(&runner, backend, &spec, Some(&join), token, &mut log)).await
    };
    let failed = made.as_ref().err().map(|e| format!("The cluster didn't come back on k3s {to}: {e} Its data is still in its volumes; Remove deletes them."));
    {
        let mut rt = runtime();
        rt.starting = false;
        rt.error = failed.clone();
    }
    steps.ok(made, |_| Some(format!("Running k3s {to}")))?;
    let mut next = saved(data_dir);
    next.version = Some(to.to_string());
    save(data_dir, &next)?;
    steps.begin("ready");
    let waited = async {
        let yaml = k3d::kubeconfig(&runner, &k3d::name()).await?;
        let kc = OwnKubeconfig::write(&yaml, s.port)?;
        let mut log = |_: String| {};
        let ready = wait_nodes(&kc.kubectl()?, spec.nodes().len(), token, &mut log).await?;
        Ok::<_, EngineError>((yaml, ready))
    }
    .await;
    let (yaml, _) = steps.ok(waited, |(_, ready)| Some(format!("{ready} node{} Ready on {to}", if *ready == 1 { "" } else { "s" })))?;
    refresh_context(s, merge_context(&yaml, s.port), steps);
    Ok(())
}

fn refresh_context(s: &Saved, merged: EngineResult<()>, steps: &mut Steps<'_>) {
    if !s.add_context {
        steps.skip("context", "Off");
        return;
    }
    steps.begin("context");
    match merged {
        Ok(()) => steps.end(StepStatus::Done, None),
        Err(e) => steps.end(StepStatus::Warn, Some(format!("Couldn't update your kubeconfig: {e}"))),
    }
}

/// The token the cluster's nodes join with: from k3d's list, or the server's environment.
async fn join_token(runner: &k3d::Runner, backend: &Backend) -> EngineResult<String> {
    if let Ok(Some(listed)) = k3d::list(runner, &k3d::name()).await
        && let Some(token) = listed.token
    {
        return Ok(token);
    }
    let server = format!("k3d-{}-server-0", k3d::name());
    let inspected = backend.inspect(crate::engine::ObjectType::Container, &server).await?;
    inspected
        .pointer("/Config/Env")
        .or_else(|| inspected.pointer("/0/Config/Env"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find_map(|e| e.strip_prefix("K3S_TOKEN="))
        .map(str::to_string)
        .ok_or_else(|| EngineError::Command {
            message: "Quayside couldn't read the cluster's join token, so it left the cluster as it was.".into(),
            detail: None,
        })
}

// ───────────── Whichever way it runs ─────────────

/// The k3d cluster's runner and engine, ready to use.
async fn k3d_parts(data_dir: &Path, engines: &dyn Engines, s: &Saved, token: &CancellationToken, log: Log<'_>) -> EngineResult<(Backend, k3d::Runner)> {
    let engine = s.engine.ok_or_else(|| EngineError::InvalidInput("Set up Quayside's cluster first.".into()))?;
    let backend = backend_of(engines, engine).await?;
    let runner = k3d::runner(&backend, data_dir, token, log).await?;
    Ok((backend, runner))
}

pub async fn start_any(data_dir: &Path, engines: &dyn Engines, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let mut send = as_lines(log);
    Box::pin(start_stepped(data_dir, engines, token, &mut Steps::new(&mut send))).await
}

/// A run's steps as plain lines, for a job whose output is lines (Activity, `quayside cluster`):
/// what each step prints, and what it came to.
fn as_lines<'a>(log: Log<'a>) -> impl FnMut(SetupEvent) + Send + 'a {
    move |event| match event {
        SetupEvent::Log { line } => log(line),
        SetupEvent::Step { status: StepStatus::Done | StepStatus::Warn, summary: Some(summary), .. } => log(summary),
        _ => {}
    }
}

/// What the Kubernetes page asks of Quayside's cluster when kubectl can't reach it.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Recovery {
    /// Start it, making its network again first when that's gone.
    Start,
    /// Make it again, empty, when containers or volumes of it are gone.
    Reset,
}

/// Starts the cluster or makes it again, reporting each step as setting up does.
pub async fn recover(data_dir: &Path, engines: &dyn Engines, recovery: Recovery, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    match recovery {
        Recovery::Start => Box::pin(start_stepped(data_dir, engines, token, steps)).await,
        Recovery::Reset => Box::pin(remake(data_dir, engines, token, steps)).await,
    }
}

/// The steps starting takes: making the network again when it's gone, starting, waiting for the
/// nodes and adding the context.
fn start_steps(s: &Saved, network: bool, engine: Option<EngineKind>) -> Vec<StepInfo> {
    let step = |id, title: String| StepInfo { id, title };
    let mut steps = Vec::new();
    if s.k3d_set_up() {
        if network {
            steps.push(step("network", format!("Make its network, {}, again", k3d::network_name(&k3d::name()))));
        }
        let on = engine.or(s.engine).map_or("the engine", |e| e.display_name());
        steps.push(step("start", format!("Start its containers on {on}")));
        steps.push(step("ready", "Wait for the nodes".into()));
    } else {
        steps.push(step("start", format!("Start k3s in the {DISTRO} WSL distro")));
    }
    steps.push(step("context", format!("Add the {CONTEXT} context")));
    steps
}

/// Starts the cluster, whichever way it runs, and adds its context when that's on. A k3d cluster
/// whose network a prune took gets it back first, as k3d made it; one with containers or volumes
/// gone can't start, and says so.
async fn start_stepped(data_dir: &Path, engines: &dyn Engines, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        steps.plan(start_steps(&s, false, None));
        steps.begin("start");
        let booted = {
            let mut log = steps.logger();
            boot(data_dir, token, &mut log).await
        };
        steps.ok(booted, |_| Some(format!("Ready on https://127.0.0.1:{}", s.port)))?;
        if s.add_context {
            steps.begin("context");
            match add_wsl_context(s.port).await {
                Ok(()) => steps.end(StepStatus::Done, Some(format!("kubectl reaches it as the {CONTEXT} context"))),
                Err(e) => steps.end(StepStatus::Warn, Some(format!("Couldn't add the {CONTEXT} context to your kubeconfig: {e}"))),
            }
        } else {
            steps.skip("context", "Off: Quayside reaches the cluster on its own");
        }
        return Ok(());
    }
    let (backend, runner) = {
        let mut log = steps.logger();
        k3d_parts(data_dir, engines, &s, token, &mut log).await?
    };
    let spec = s.k3d_spec(runner.rootless);
    let found = k3d::inventory(&backend, &spec).await?;
    if let Some(parts @ Damage::Parts { .. }) = Damage::of(&spec.name, &found.missing) {
        return Err(EngineError::InvalidInput(parts.sentence()));
    }
    steps.plan(start_steps(&s, found.missing.network, Some(backend.kind)));
    {
        let mut rt = runtime();
        if rt.starting {
            return Err(EngineError::InvalidInput("The cluster is already starting.".into()));
        }
        rt.starting = true;
        rt.error = None;
    }
    let started = Box::pin(start_k3d(&backend, &runner, &s, &spec, &found, token, steps)).await;
    {
        let mut rt = runtime();
        rt.starting = false;
        rt.error = started.as_ref().err().map(ToString::to_string);
    }
    started?;
    if s.add_context {
        steps.begin("context");
        match k3d::kubeconfig(&runner, &spec.name).await.and_then(|yaml| merge_context(&yaml, s.port)) {
            Ok(()) => steps.end(StepStatus::Done, Some(format!("kubectl reaches it as the {CONTEXT} context"))),
            Err(e) => steps.end(StepStatus::Warn, Some(format!("Couldn't add the {CONTEXT} context to your kubeconfig: {e}"))),
        }
    } else {
        steps.skip("context", "Off: Quayside reaches the cluster on its own");
    }
    Ok(())
}

/// The k3d part of starting: its network when it's gone, its containers, then its nodes.
async fn start_k3d(
    backend: &Backend,
    runner: &k3d::Runner,
    s: &Saved,
    spec: &k3d::Spec,
    found: &k3d::Inventory,
    token: &CancellationToken,
    steps: &mut Steps<'_>,
) -> EngineResult<()> {
    if found.missing.network {
        steps.begin("network");
        let made = k3d::make_network(backend, &spec.name, &found.present).await;
        steps.ok(made, |_| Some(format!("{} is back, made as k3d made it", k3d::network_name(&spec.name))))?;
    }
    steps.begin("start");
    let started = if runner.engine == EngineKind::Podman {
        k3d::start_containers(backend, spec).await
    } else {
        let mut log = steps.logger();
        k3d::start(runner, &spec.name, token, &mut log).await
    };
    steps.ok(started, |_| Some(format!("Its containers run on {}", backend.kind.display_name())))?;
    if super::locate().is_none() {
        steps.skip("ready", "There's no kubectl here to ask the nodes");
        return Ok(());
    }
    steps.begin("ready");
    let waited = async {
        let kc = OwnKubeconfig::write(&k3d::kubeconfig(runner, &spec.name).await?, s.port)?;
        let mut log = |_: String| {};
        wait_nodes(&kc.kubectl()?, spec.nodes().len(), token, &mut log).await
    }
    .await;
    steps.ok(waited, |ready| Some(format!("{ready} node{} Ready", if *ready == 1 { "" } else { "s" })))?;
    Ok(())
}

/// The steps making a k3d cluster again takes.
fn remake_steps(s: &Saved) -> Vec<StepInfo> {
    let step = |id, title: String| StepInfo { id, title };
    let on = s.engine.map_or("the engine", |e| e.display_name());
    vec![
        step("delete", "Delete what's left of it, its volumes too".into()),
        step("create", format!("Create {} on k3s {} on {on}", nodes_text(s.agents), s.version())),
        step("ready", "Wait for the nodes".into()),
        step("context", format!("Add the {CONTEXT} context")),
        step("metrics", "Start metrics-server".into()),
    ]
}

/// Makes a k3d cluster again, empty, on the version and with the nodes and ports it was set up
/// with: what's left of it goes first, its volumes too.
async fn remake(data_dir: &Path, engines: &dyn Engines, token: &CancellationToken, steps: &mut Steps<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        return Err(EngineError::InvalidInput("A cluster in a WSL distro starts again empty with Reset > Delete Everything, or is set up again.".into()));
    }
    let Some(_guard) = InstallGuard::acquire() else {
        return Err(EngineError::InvalidInput("Quayside is already changing the cluster.".into()));
    };
    let (backend, runner) = {
        let mut log = steps.logger();
        k3d_parts(data_dir, engines, &s, token, &mut log).await?
    };
    let spec = s.k3d_spec(runner.rootless);
    steps.plan(remake_steps(&s));
    steps.begin("delete");
    let deleted = {
        let mut log = steps.logger();
        match k3d::delete(&runner, &spec.name, token, &mut log).await {
            Ok(()) => k3d::remove_volumes(&backend, &spec.name, s.agents).await,
            Err(e) => Err(e),
        }
    };
    steps.ok(deleted, |_| None)?;
    steps.begin("create");
    {
        let mut rt = runtime();
        rt.starting = true;
        rt.error = None;
    }
    let made = {
        let mut log = steps.logger();
        Box::pin(k3d::create(&runner, &backend, &spec, None, token, &mut log)).await
    };
    {
        let mut rt = runtime();
        rt.starting = false;
        rt.error = made.as_ref().err().map(ToString::to_string);
    }
    steps.ok(made, |_| Some(format!("{} on {}, empty", nodes_text(s.agents), backend.kind.display_name())))?;
    steps.begin("ready");
    let ready = async {
        let yaml = k3d::kubeconfig(&runner, &spec.name).await?;
        let kc = OwnKubeconfig::write(&yaml, s.port)?;
        let mut log = |_: String| {};
        let ready = wait_nodes(&kc.kubectl()?, spec.nodes().len(), token, &mut log).await?;
        Ok::<_, EngineError>((yaml, kc, ready))
    }
    .await;
    let (yaml, kc, _) = steps.ok(ready, |(_, _, ready)| Some(format!("{ready} node{} Ready", if *ready == 1 { "" } else { "s" })))?;
    if s.add_context {
        steps.begin("context");
        match merge_context(&yaml, s.port) {
            Ok(()) => steps.end(StepStatus::Done, Some(format!("kubectl reaches it as the {CONTEXT} context"))),
            Err(e) => steps.end(StepStatus::Warn, Some(format!("Couldn't add the {CONTEXT} context to your kubeconfig: {e}"))),
        }
    } else {
        steps.skip("context", "Off: Quayside reaches the cluster on its own");
    }
    if s.metrics {
        steps.begin("metrics");
        let on = match kc.kubectl() {
            Ok(k) => {
                let mut log = steps.logger();
                Box::pin(metrics::turn_on(&k, token, &mut log)).await
            }
            Err(e) => Err(e),
        };
        match on {
            Ok(()) => steps.end(StepStatus::Done, Some("CPU and memory show in the cluster browser".into())),
            Err(e) => steps.end(StepStatus::Warn, Some(format!("{e} Turn it on again from Settings > Kubernetes."))),
        }
    } else {
        steps.skip("metrics", "Off");
    }
    Ok(())
}

pub async fn stop_any(data_dir: &Path, engines: &dyn Engines) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        return stop().await;
    }
    let (_, runner) = k3d_parts(data_dir, engines, &s, &CancellationToken::new(), &mut |_| {}).await?;
    k3d::stop(&runner, &k3d::name()).await
}

pub async fn reset_any(data_dir: &Path, engines: &dyn Engines, level: ResetLevel, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        return Box::pin(reset(data_dir, level, token, log)).await;
    }
    if level == ResetLevel::System {
        let (_, runner) = k3d_parts(data_dir, engines, &s, token, log).await?;
        log("Stopping the cluster's containers…".into());
        k3d::stop(&runner, &k3d::name()).await?;
        return Box::pin(start_any(data_dir, engines, token, log)).await;
    }
    log("Deleting the cluster's containers and data…".into());
    let mut send = as_lines(log);
    Box::pin(remake(data_dir, engines, token, &mut Steps::new(&mut send))).await
}

/// Removes the cluster whichever way it runs, its data with it, and its context.
pub async fn remove_any(data_dir: &Path, engines: &dyn Engines) -> EngineResult<()> {
    let _changing = Changing::begin();
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        return remove(data_dir).await;
    }
    let (backend, runner) = k3d_parts(data_dir, engines, &s, &CancellationToken::new(), &mut |_| {}).await?;
    if k3d::containers(&backend, &k3d::name()).await? != k3d::Containers::Missing {
        k3d::delete(&runner, &k3d::name(), &CancellationToken::new(), &mut |_| {}).await?;
    }
    k3d::remove_volumes(&backend, &k3d::name(), s.agents).await?;
    drop_context()?;
    save(data_dir, &Saved { add_context: s.add_context, start_with_quayside: s.start_with_quayside, start_on_open: s.start_on_open, ..Saved::default() })?;
    runtime().error = None;
    Ok(())
}

/// Takes the `quayside` context out of the kubeconfig, when it's there.
fn drop_context() -> EngineResult<()> {
    if let Some(path) = kubeconfig_path()
        && let Ok(text) = read_kubeconfig(&path)
        && has_context(&text)
    {
        crate::persist::write_atomic(&write_target(&path), without_context(&text)?.as_bytes())?;
    }
    Ok(())
}

/// Copies an image from `backend` into the cluster.
pub async fn load_image_any(
    data_dir: &Path,
    engines: &dyn Engines,
    backend: &Backend,
    image: &str,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<()> {
    let s = saved(data_dir);
    if !s.k3d_set_up() {
        return load_image(backend, image, token, log).await;
    }
    if s.engine != Some(backend.kind) {
        let on = s.engine.map_or("another engine", |e| e.display_name());
        return Err(EngineError::InvalidInput(format!("Quayside's cluster runs on {on}, so it loads images from there. Pull or build the image on {on}.")));
    }
    let engine = s.engine.ok_or_else(|| EngineError::InvalidInput("Set up Quayside's cluster first.".into()))?;
    let backend = backend_of(engines, engine).await?;
    log(format!("Copying {image} from {} into the cluster's nodes…", backend.kind.display_name()));
    k3d::import_image(&backend, &s.k3d_spec(false).nodes(), image, token, log).await?;
    log(format!("{image} is in the cluster"));
    Ok(())
}

/// Turns Quayside's metrics-server on or off, and remembers which.
pub async fn set_metrics(data_dir: &Path, engines: &dyn Engines, on: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let _changing = Changing::begin();
    if current(data_dir, engines).await.state != ClusterState::Running {
        return Err(EngineError::InvalidInput("Start Quayside's cluster first.".into()));
    }
    let kc = own_kubeconfig(data_dir, engines).await?;
    let k = kc.kubectl()?;
    if on {
        Box::pin(metrics::turn_on(&k, token, log)).await?;
    } else {
        Box::pin(metrics::turn_off(&k, log)).await?;
    }
    let mut s = saved(data_dir);
    s.metrics = on;
    save(data_dir, &s)
}

// ───────────── Commands ─────────────

async fn job<F, Fut>(state: &AppState, job_id: &str, on_output: Channel<String>, work: F) -> EngineResult<()>
where
    F: FnOnce(CancellationToken, Box<dyn FnMut(String) + Send>) -> Fut,
    Fut: std::future::Future<Output = EngineResult<()>>,
{
    let token = state.start_job(job_id)?;
    let log = Box::new(move |line: String| {
        let _ = on_output.send(line);
    });
    let result = work(token, log).await;
    state.finish_job(job_id);
    result
}

#[crate::telemetry::command]
pub async fn kube_cluster_status(state: State<'_, AppState>) -> EngineResult<ClusterStatus> {
    Ok(kept(&state.data_dir(), &*state).await)
}

/// What setting up would change, before anything does.
#[crate::telemetry::command]
pub async fn kube_cluster_plan(state: State<'_, AppState>, request: SetupRequest) -> EngineResult<Plan> {
    let data_dir = state.data_dir();
    let set_up = current(&data_dir, &*state).await.state != ClusterState::NotInstalled;
    Ok(plan(&data_dir, &request, Engines::active(&*state), set_up))
}

#[crate::telemetry::command]
pub async fn kube_cluster_setup(
    state: State<'_, AppState>,
    request: SetupRequest,
    job_id: String,
    on_event: Channel<SetupEvent>,
) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let token = state.start_job(&job_id)?;
    let mut send = move |e: SetupEvent| {
        let _ = on_event.send(e);
    };
    let mut steps = Steps::new(&mut send);
    let result = setup(&data_dir, &*state, &request, &token, &mut steps).await;
    state.finish_job(&job_id);
    result?;
    Ok(current(&data_dir, &*state).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_upgrade(state: State<'_, AppState>, version: String, job_id: String, on_event: Channel<SetupEvent>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let version = cli::operand(&version, "version")?;
    let token = state.start_job(&job_id)?;
    let mut send = move |e: SetupEvent| {
        let _ = on_event.send(e);
    };
    let mut steps = Steps::new(&mut send);
    let result = upgrade(&data_dir, &*state, &version, &token, &mut steps).await;
    state.finish_job(&job_id);
    result?;
    Ok(current(&data_dir, &*state).await)
}

/// The k3s releases Quayside's cluster can run, with where upstream support for each stands.
#[crate::telemetry::command]
pub fn kube_cluster_versions() -> Vec<versions::VersionInfo> {
    versions::table(versions::today())
}

/// Releases k3s has out that are newer than Quayside's table. Asks update.k3s.io.
#[crate::telemetry::command]
pub async fn kube_cluster_newer() -> EngineResult<Vec<String>> {
    versions::newer_releases().await
}

#[crate::telemetry::command]
pub async fn kube_cluster_start(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let engines: &AppState = &state;
    job(&state, &job_id, on_output, |token, mut log| async move { start_any(&data_dir, engines, &token, &mut log).await }).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_stop(state: State<'_, AppState>) -> EngineResult<ClusterStatus> {
    stop_any(&state.data_dir(), &*state).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

/// `level` is left out by callers from before there were two; they meant `Everything`.
#[crate::telemetry::command]
pub async fn kube_cluster_reset(state: State<'_, AppState>, level: Option<ResetLevel>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let level = level.unwrap_or(ResetLevel::Everything);
    let engines: &AppState = &state;
    job(&state, &job_id, on_output, |token, mut log| async move { reset_any(&data_dir, engines, level, &token, &mut log).await }).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_remove(state: State<'_, AppState>) -> EngineResult<ClusterStatus> {
    remove_any(&state.data_dir(), &*state).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_set(
    state: State<'_, AppState>,
    add_context: Option<bool>,
    start_with_quayside: Option<bool>,
    start_on_open: Option<bool>,
) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let mut s = saved(&data_dir);
    s.add_context = add_context.unwrap_or(s.add_context);
    s.start_with_quayside = start_with_quayside.unwrap_or(s.start_with_quayside);
    s.start_on_open = start_on_open.unwrap_or(s.start_on_open);
    save(&data_dir, &s)?;
    Ok(current(&data_dir, &*state).await)
}

/// Starts Quayside's cluster, making its network again when that's gone, or makes it again, empty,
/// when containers or volumes of it are gone: what the Kubernetes page offers when kubectl can't
/// reach the cluster. Reports each step as setting up does.
#[crate::telemetry::command]
pub async fn kube_cluster_recover(
    state: State<'_, AppState>,
    recovery: Recovery,
    job_id: String,
    on_event: Channel<SetupEvent>,
) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let token = state.start_job(&job_id)?;
    let mut send = move |e: SetupEvent| {
        let _ = on_event.send(e);
    };
    let mut steps = Steps::new(&mut send);
    let result = recover(&data_dir, &*state, recovery, &token, &mut steps).await;
    state.finish_job(&job_id);
    result?;
    Ok(current(&data_dir, &*state).await)
}

/// Turns metrics-server on or off in Quayside's cluster.
#[crate::telemetry::command]
pub async fn kube_cluster_metrics(state: State<'_, AppState>, on: bool, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let engines: &AppState = &state;
    job(&state, &job_id, on_output, |token, mut log| async move { set_metrics(&data_dir, engines, on, &token, &mut log).await }).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_load_image(state: State<'_, AppState>, engine: EngineKind, image: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let engines: &AppState = &state;
    job(&state, &job_id, on_output, |token, mut log| async move { load_image_any(&data_dir, engines, &backend, &image, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn kubectl_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, |token, mut log| async move { install_kubectl(&data_dir, &token, &mut log).await.map(drop) }).await?;
    Ok(current(&state.data_dir(), &*state).await)
}

/// No engine at hand yet: at startup, before the window picks one.
struct Startup;

impl Engines for Startup {
    fn active(&self) -> Option<EngineKind> {
        None
    }

    fn backend(&self, _: EngineKind) -> Option<Backend> {
        None
    }
}

/// Starts the cluster in the background when Quayside starts, if asked to.
pub fn setup_at_start(data_dir: PathBuf) {
    super::set_tools_dir(tools_dir(&data_dir));
    let s = saved(&data_dir);
    if !s.start_with_quayside {
        return;
    }
    if s.k3d_set_up() {
        tauri::async_runtime::spawn(async move {
            let mut log = |line: String| eprintln!("cluster: {line}");
            // The engine may still be starting with Quayside, so give it a few tries.
            for attempt in 0..3 {
                match start_any(&data_dir, &Startup, &CancellationToken::new(), &mut log).await {
                    Ok(()) => return,
                    Err(e) if attempt == 2 => crate::telemetry::warn("Kubernetes · start with Quayside", k3d::name(), &e.to_string()),
                    Err(_) => tokio::time::sleep(Duration::from_secs(20)).await,
                }
            }
        });
    } else if s.location.is_some() && support() == Support::Available {
        tauri::async_runtime::spawn(async move {
            let mut log = |line: String| eprintln!("cluster: {line}");
            if let Err(e) = start(&data_dir, &CancellationToken::new(), &mut log).await {
                crate::telemetry::warn("Kubernetes · start with Quayside", DISTRO, &e.to_string());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K3S_YAML: &str = "apiVersion: v1\nclusters:\n- cluster:\n    certificate-authority-data: Q0E=\n    server: https://127.0.0.1:6443\n  name: default\ncontexts:\n- context:\n    cluster: default\n    user: default\n  name: default\ncurrent-context: default\nkind: Config\npreferences: {}\nusers:\n- name: default\n  user:\n    client-certificate-data: Q0VSVA==\n    client-key-data: S0VZ\n";

    #[test]
    fn the_context_joins_a_kubeconfig_and_leaves_it_again() {
        let theirs = "apiVersion: v1\nkind: Config\ncurrent-context: kind-dev\nclusters:\n- name: kind-dev\n  cluster:\n    server: https://127.0.0.1:40000\ncontexts:\n- name: kind-dev\n  context:\n    cluster: kind-dev\n    user: kind-dev\nusers:\n- name: kind-dev\n  user:\n    token: abc\n";
        let merged = with_context(theirs, K3S_YAML, 16443, false).unwrap();
        let v = parse_yaml(&merged).unwrap();
        assert_eq!(v["current-context"], "kind-dev", "kubectl's current context stays");
        assert_eq!(v["contexts"].as_array().unwrap().len(), 2);
        let ours = v["clusters"].as_array().unwrap().iter().find(|c| c["name"] == CONTEXT).unwrap();
        assert_eq!(ours["cluster"]["server"], "https://127.0.0.1:16443");
        assert_eq!(ours["cluster"]["certificate-authority-data"], "Q0E=");
        assert!(has_context(&merged));
        // Again replaces rather than adding a second.
        let twice = with_context(&merged, K3S_YAML, 6443, false).unwrap();
        assert_eq!(parse_yaml(&twice).unwrap()["clusters"].as_array().unwrap().len(), 2);

        let removed = without_context(&twice).unwrap();
        assert!(!has_context(&removed));
        assert_eq!(parse_yaml(&removed).unwrap()["users"][0]["user"]["token"], "abc", "their entries stay");

        let fresh = with_context("", K3S_YAML, 6443, false).unwrap();
        assert_eq!(parse_yaml(&fresh).unwrap()["current-context"], CONTEXT, "with no current context, it's the one");
        assert_eq!(parse_yaml(&without_context(&fresh).unwrap()).unwrap()["current-context"], "");

        // Another file KUBECONFIG merges sets it, so this one doesn't.
        let elsewhere = with_context("", K3S_YAML, 6443, true).unwrap();
        assert!(parse_yaml(&elsewhere).unwrap().get("current-context").is_none());
        assert!(sets_current(theirs) && !sets_current(&elsewhere));
    }

    #[test]
    fn kubeconfigs_quayside_cant_read_are_left_alone() {
        let dir = std::env::temp_dir().join(format!("quayside-kubeconfig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_kubeconfig(&dir.join("missing")).unwrap(), "", "no file yet reads as empty");
        assert!(read_kubeconfig(&dir).is_err(), "a read that fails isn't taken as empty");

        let text = "current-context: kind-dev\n";
        let utf16 = |le: bool| -> Vec<u8> {
            let bom: [u8; 2] = if le { [0xFF, 0xFE] } else { [0xFE, 0xFF] };
            bom.into_iter().chain(text.encode_utf16().flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })).collect()
        };
        let p = Path::new("config");
        assert_eq!(decode(&utf16(true), p).unwrap(), text, "PowerShell 5.1's > writes UTF-16 LE");
        assert_eq!(decode(&utf16(false), p).unwrap(), text);
        assert_eq!(decode(&[b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat(), p).unwrap(), text);
        assert!(decode(&[0xFF, 0xFE, 0x41], p).is_err());
        assert!(decode(&[0xC3, 0x28], p).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_setup_at_a_time_each_with_its_own_staging() {
        let first = InstallGuard::acquire().expect("nothing else is setting up");
        assert!(InstallGuard::acquire().is_none(), "a second setup is refused");
        drop(first);
        assert!(InstallGuard::acquire().is_some(), "and allowed once the first ends");
        assert_ne!(staging_dir(), staging_dir());
    }

    #[test]
    fn downloads_are_pinned_for_each_platform() {
        let first = versions::find(versions::SHIPPED_FIRST).unwrap();
        assert!(k3s(first, "x86_64").unwrap().url.ends_with("/v1.37.4%2Bk3s1/k3s"));
        assert_eq!(
            k3s(first, "x86_64").unwrap().sha256,
            "ad6b0a993104a25431e33689048daa021c446e0dbe084da22ab3efe4cea65107",
            "the pin the cluster shipped with"
        );
        assert!(k3s(first, "aarch64").unwrap().url.ends_with("/k3s-arm64"));
        assert!(alpine("x86_64").unwrap().url.ends_with("/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz"));
        assert_eq!(kubectl("windows", "x86_64").unwrap().url, "https://dl.k8s.io/release/v1.37.4/bin/windows/amd64/kubectl.exe");
        assert_eq!(kubectl("macos", "aarch64").unwrap().url, "https://dl.k8s.io/release/v1.37.4/bin/darwin/arm64/kubectl");
        assert!(kubectl("freebsd", "x86_64").is_none());
        assert!(k3s_config(16443).contains("https-listen-port: 16443\n"));
    }

    #[test]
    fn settings_from_before_k3d_read_as_the_distro_cluster_on_its_first_version() {
        let shipped: Saved = serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path("v0.11.0/kube-cluster.json")).unwrap()).unwrap();
        assert_eq!((shipped.kind, shipped.version(), shipped.metrics, shipped.engine), (ClusterKind::Wsl, versions::SHIPPED_FIRST, false, None));
        assert_eq!((shipped.port, shipped.add_context, shipped.location.as_deref()), (6443, true, Some(Path::new(r"D:\Quayside\kubernetes"))));
        assert!(!shipped.k3d_set_up());
        let k3d: Saved = serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path("v0.12.0/kube-cluster.json")).unwrap()).unwrap();
        assert_eq!((k3d.kind, k3d.version(), k3d.engine, k3d.agents, k3d.metrics), (ClusterKind::K3d, "v1.36.8+k3s1", Some(EngineKind::Docker), 2, true));
        assert_eq!(k3d.ports, [PortMap { host: 8080, cluster: 80 }]);
        assert!(k3d.k3d_set_up());
        assert_eq!(k3d.k3d_spec(false).nodes().len(), 3);
    }

    #[test]
    fn starting_when_kubernetes_opens_is_off_until_its_turned_on() {
        let read = |version: &str| -> Saved {
            serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path(&format!("{version}/kube-cluster.json"))).unwrap()).unwrap()
        };
        assert!(!read("v0.11.0").start_on_open && !read("v0.12.0").start_on_open, "settings from before it read as off");
        let now = read("v0.12.1");
        assert!(now.start_on_open);
        assert_eq!((now.kind, now.engine, now.agents), (ClusterKind::K3d, Some(EngineKind::Podman), 1));
        let written = serde_json::to_value(&now).unwrap();
        assert_eq!(written["startOnOpen"], true);
        assert!(!Saved::default().start_on_open);
    }

    #[test]
    fn a_distro_wsl_no_longer_lists_was_removed_outside_quayside() {
        use crate::policy::{RegKey, RegValue};
        let set_up = Saved { location: Some(PathBuf::from(r"D:\Quayside\kubernetes")), ..Saved::default() };
        // WSL's registry entries, which Quayside reads instead of running `wsl --list`, with and
        // without the cluster's distro, and with it still being imported.
        let entry = |name: &str, state: u32| {
            let values = vec![
                ("DistributionName".to_string(), RegValue::Sz(name.into())),
                ("BasePath".to_string(), RegValue::Sz(format!(r"C:\wsl\{name}"))),
                ("State".to_string(), RegValue::Dword(state)),
            ];
            (format!("{{{name}}}"), RegKey { values, keys: Vec::new() })
        };
        let lists = |keys: Vec<(String, RegKey)>| inventory::lxss_from_registry(&RegKey { values: Vec::new(), keys }).lists(DISTRO);
        let with = lists(vec![entry("Ubuntu-24.04", 1), entry(DISTRO, 1), entry("docker-desktop", 1)]);
        let importing = lists(vec![entry("Ubuntu-24.04", 1), entry(DISTRO, 3)]);
        let without = lists(vec![entry("Ubuntu-24.04", 1), entry("docker-desktop", 1)]);
        assert!(with && !without);
        assert!(!importing, "wsl --list leaves out a distro still being imported, and so does Quayside");

        assert_eq!(distro_state(with, &set_up, false, false, false), (Some(ClusterKind::Wsl), ClusterState::Stopped, None));
        assert_eq!(distro_state(true, &set_up, true, false, false).1, ClusterState::Starting);
        assert_eq!(distro_state(true, &set_up, false, true, false).1, ClusterState::Running);
        assert_eq!(distro_state(true, &set_up, false, false, true).1, ClusterState::Failed);
        assert_eq!(
            distro_state(without, &set_up, false, false, false),
            (None, ClusterState::NotInstalled, Some(Damage::Unregistered { distro: DISTRO.into() }))
        );
        // Quayside's own Remove forgets the folder, and a cluster never set up has none.
        assert_eq!(distro_state(false, &Saved::default(), false, false, false), (None, ClusterState::NotInstalled, None));
        let k3d = Saved { kind: ClusterKind::K3d, engine: Some(EngineKind::Docker), ..set_up };
        assert_eq!(distro_state(false, &k3d, false, false, false).2, None, "a cluster in containers has no distro to lose");
    }

    #[test]
    fn wsl_is_asked_only_about_a_distro_quayside_set_up_or_is_setting_up() {
        let set_up = Saved { location: Some(PathBuf::from(r"D:\k3s")), ..Saved::default() };
        assert!(!may_have_distro(&Saved::default(), false, false), "never set up, or removed: no folder, so nothing to look for");
        assert!(may_have_distro(&set_up, false, false));
        assert!(may_have_distro(&Saved::default(), true, false), "a setup makes the distro before it saves the folder");
        assert!(may_have_distro(&Saved::default(), false, true), "and Quayside runs the one it started");
    }

    fn temp_data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-cluster-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A port nothing listens on: one the system just handed out, closed again.
    fn closed_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// With nothing listening on the API server's port, the status says so within its wait, and on
    /// one thread a timer keeps ticking through it: the check holds no worker. Windows takes about
    /// two seconds to refuse a connection to a closed port, which a blocking connect waited 300 ms of.
    #[tokio::test(flavor = "current_thread")]
    async fn a_cluster_that_doesnt_answer_holds_no_worker() {
        let data = temp_data("unanswered");
        crate::persist::write_json(
            &saved_path(&data),
            &Saved { kind: ClusterKind::K3d, engine: Some(EngineKind::Docker), port: closed_port(), ..Saved::default() },
        )
        .unwrap();
        let ticking = std::sync::Arc::new(AtomicBool::new(true));
        let ticker = tokio::spawn({
            let ticking = ticking.clone();
            async move {
                let (mut last, mut longest) = (Instant::now(), Duration::ZERO);
                while ticking.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    longest = longest.max(last.elapsed());
                    last = Instant::now();
                }
                longest
            }
        });
        tokio::task::yield_now().await;
        let started = Instant::now();
        let st = current(&data, &Startup).await;
        let took = started.elapsed();
        ticking.store(false, Ordering::Release);
        let longest = ticker.await.unwrap();
        assert_eq!(st.state, ClusterState::Stopped, "{st:?}");
        assert!(took < Duration::from_millis(1_500), "the status took {took:?}");
        assert!(longest < Duration::from_millis(250), "the timer waited {longest:?} for the status to let go of the thread");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// The window's pages and menus that ask within `FRESH` share one read, and a change Quayside
    /// makes is read at once.
    #[tokio::test]
    async fn the_window_shares_one_status_read_until_quayside_changes_something() {
        let data = temp_data("kept");
        let s = Saved { kind: ClusterKind::K3d, engine: Some(EngineKind::Docker), port: closed_port(), agents: 0, ..Saved::default() };
        crate::persist::write_json(&saved_path(&data), &s).unwrap();
        let asked = Asked::now(&data, &Startup);
        let kept_now = Kept { at: Instant::now(), asked: asked.clone(), status: current(&data, &Startup).await };
        assert!(kept_now.serves(&asked));
        assert!(!kept_now.serves(&Asked { changes: asked.changes + 1, ..asked.clone() }), "after Quayside changed the cluster");
        assert!(!kept_now.serves(&Asked { starting: true, ..asked.clone() }), "once it starts");
        assert!(!kept_now.serves(&Asked { active: Some(EngineKind::Podman), ..asked.clone() }), "with another engine in use");
        assert!(!kept_now.serves(&Asked { data_dir: data.join("other"), ..asked.clone() }));
        if let Some(earlier) = Instant::now().checked_sub(FRESH) {
            assert!(!Kept { at: earlier, ..kept_now }.serves(&asked), "{FRESH:?} on");
        }

        assert_eq!(kept(&data, &Startup).await.agents, 0);
        save(&data, &Saved { agents: 1, ..s }).unwrap();
        assert_eq!(kept(&data, &Startup).await.agents, 1, "a change Quayside makes is read at once");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn what_a_stopped_cluster_lost_is_read_at_most_once_a_minute() {
        let present = vec!["k3d-quayside-server-0".to_string()];
        let gone = Gone {
            at: Instant::now(),
            changes: 7,
            engine: EngineKind::Docker,
            name: "quayside".into(),
            present: present.clone(),
            missing: k3d::Missing { network: true, ..Default::default() },
        };
        assert!(gone.serves(7, EngineKind::Docker, "quayside", &present));
        assert!(!gone.serves(8, EngineKind::Docker, "quayside", &present), "after Quayside changed the cluster");
        assert!(!gone.serves(7, EngineKind::Podman, "quayside", &present));
        assert!(!gone.serves(7, EngineKind::Docker, "quayside", &[]), "after its containers changed");
        if let Some(earlier) = Instant::now().checked_sub(GONE_FOR) {
            assert!(!Gone { at: earlier, ..gone }.serves(7, EngineKind::Docker, "quayside", &present), "a minute on");
        }
    }

    #[test]
    fn whats_gone_says_what_brings_it_back() {
        let pruned = k3d::Missing { network: true, ..Default::default() };
        let network = Damage::of(k3d::NAME, &pruned).unwrap();
        assert_eq!(network, Damage::Network { network: "k3d-quayside".into() });
        assert_eq!(network.sentence(), "Its network, k3d-quayside, was removed, so it can't start. Start makes it again as k3d made it.");
        assert_eq!(serde_json::to_value(&network).unwrap(), json!({ "kind": "network", "network": "k3d-quayside" }));

        let parts = k3d::Missing { containers: vec!["k3d-quayside-server-0".into()], volumes: vec!["k3d-quayside-server-0-data".into()], network: true };
        let parts = Damage::of(k3d::NAME, &parts).unwrap();
        assert!(matches!(parts, Damage::Parts { .. }), "a network alone can be made again; containers and volumes can't");
        assert_eq!(
            parts.sentence(),
            "It can't start: k3d-quayside-server-0 and the volume k3d-quayside-server-0-data are gone. Reset makes the cluster again, empty."
        );
        let one = Damage::Parts { containers: vec![], volumes: vec!["k3d-quayside-agent-0-node".into()] };
        assert_eq!(one.sentence(), "It can't start: the volume k3d-quayside-agent-0-node is gone. Reset makes the cluster again, empty.");
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            gone(&names(&["k3d-quayside-server-0", "k3d-quayside-serverlb"]), &names(&["k3d-quayside-server-0-data", "k3d-quayside-server-0-node"])),
            "k3d-quayside-server-0 and k3d-quayside-serverlb, and the volumes k3d-quayside-server-0-data and k3d-quayside-server-0-node are gone"
        );
        assert_eq!(Damage::of(k3d::NAME, &k3d::Missing::default()), None);
    }

    #[test]
    fn starting_and_making_again_name_their_steps() {
        let wsl = Saved { location: Some(PathBuf::from(r"D:\k3s")), ..Saved::default() };
        let ids = |steps: Vec<StepInfo>| steps.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(start_steps(&wsl, false, None)), ["start", "context"]);
        assert_eq!(start_steps(&wsl, false, None)[0].title, "Start k3s in the quayside-k3s WSL distro");
        let k3d = Saved { kind: ClusterKind::K3d, engine: Some(EngineKind::Docker), agents: 1, ..Saved::default() };
        assert_eq!(ids(start_steps(&k3d, false, None)), ["start", "ready", "context"]);
        let repair = start_steps(&k3d, true, Some(EngineKind::Docker));
        assert_eq!(ids(repair.clone()), ["network", "start", "ready", "context"], "the network first, when it's gone");
        assert_eq!((repair[0].title.as_str(), repair[1].title.as_str()), ("Make its network, k3d-quayside, again", "Start its containers on Docker Engine"));
        let again = remake_steps(&k3d);
        assert_eq!(ids(again.clone()), ["delete", "create", "ready", "context", "metrics"]);
        assert_eq!(again[1].title, format!("Create 1 server and 1 agent on k3s {} on Docker Engine", versions::SHIPPED_FIRST));
    }

    #[test]
    fn a_runs_steps_read_as_lines_where_lines_are_shown() {
        let mut lines = Vec::new();
        {
            let mut log = |line: String| lines.push(line);
            let mut send = as_lines(&mut log);
            let mut steps = Steps::new(&mut send);
            steps.plan(vec![StepInfo { id: "network", title: "Make its network, k3d-quayside, again".into() }]);
            steps.begin("network");
            steps.line("Creating network k3d-quayside".into());
            steps.end(StepStatus::Done, Some("k3d-quayside is back, made as k3d made it".into()));
            steps.skip("context", "Off");
        }
        assert_eq!(lines, ["Creating network k3d-quayside", "k3d-quayside is back, made as k3d made it"]);
    }

    #[test]
    fn the_page_asks_for_a_start_or_a_reset() {
        assert_eq!(serde_json::from_value::<Recovery>(json!("start")).unwrap(), Recovery::Start);
        assert_eq!(serde_json::from_value::<Recovery>(json!("reset")).unwrap(), Recovery::Reset);
        assert!(serde_json::from_value::<Recovery>(json!("remove")).is_err(), "nothing else");
    }

    #[test]
    fn the_plan_says_what_changes_and_what_stops_it() {
        let data = std::env::temp_dir().join(format!("quayside-plan-{}", std::process::id()));
        let request = SetupRequest {
            kind: ClusterKind::K3d,
            version: "v1.37.4+k3s1".into(),
            metrics: true,
            add_context: true,
            location: None,
            agents: 2,
            ports: vec![PortMap { host: 18089, cluster: 80 }],
        };
        let p = plan(&data, &request, Some(EngineKind::Docker), false);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let said: Vec<&str> = p.lines.iter().map(|l| l.text.as_str()).collect();
        assert!(said.iter().any(|l| l.contains("k3d-quayside-server-0, k3d-quayside-agent-0 and k3d-quayside-agent-1")), "{said:?}");
        assert!(said.iter().any(|l| l.starts_with("Publishes the API server on 127.0.0.1:") && l.contains("127.0.0.1:18089 to port 80")), "{said:?}");
        assert!(said.iter().any(|l| l.contains("metrics-server")));
        assert_eq!(p.steps.iter().map(|s| s.id).collect::<Vec<_>>(), ["kubectl", "tool", "create", "ready", "context", "metrics"]);
        let on_wslc = plan(&data, &request, Some(EngineKind::Wslc), false);
        assert!(on_wslc.problems.iter().any(|p| p.contains("privileged containers")), "{:?}", on_wslc.problems);
        let twice = plan(&data, &request, Some(EngineKind::Docker), true);
        assert!(twice.problems[0].contains("set up already"));
        let unknown = plan(&data, &SetupRequest { version: "v1.99.0+k3s1".into(), ..request.clone() }, Some(EngineKind::Docker), false);
        assert!(unknown.problems.iter().any(|p| p.contains("isn't a k3s version")));
        let crowded = plan(&data, &SetupRequest { agents: 3, ..request }, Some(EngineKind::Podman), false);
        assert!(crowded.problems.iter().any(|p| p.contains("up to 2 agents")));
    }

    #[test]
    fn steps_report_as_they_start_and_end() {
        let mut seen = Vec::new();
        let mut send = |e: SetupEvent| seen.push(e);
        let mut steps = Steps::new(&mut send);
        steps.plan(vec![StepInfo { id: "tool", title: "Get k3d".into() }]);
        steps.begin("tool");
        steps.logger()("Downloading k3d 5.9.0…".into());
        let failed: EngineResult<()> = steps.ok(Err(EngineError::Cancelled), |_| None);
        assert!(failed.is_err());
        steps.skip("metrics", "Off");
        assert_eq!(seen.len(), 5);
        assert_eq!(seen[1], SetupEvent::Step { id: "tool", status: StepStatus::Running, summary: None, elapsed_ms: None });
        assert_eq!(seen[2], SetupEvent::Log { line: "Downloading k3d 5.9.0…".into() });
        assert!(matches!(&seen[3], SetupEvent::Step { id: "tool", status: StepStatus::Failed, summary: Some(s), elapsed_ms: Some(_) } if s == "Cancelled"));
        let json = serde_json::to_value(&seen[4]).unwrap();
        assert_eq!(json, json!({ "kind": "step", "id": "metrics", "status": "skipped", "summary": "Off", "elapsedMs": null }));
    }

    #[test]
    fn ready_nodes_count_only_ready_ones() {
        let list = json!({ "items": [
            { "status": { "conditions": [{ "type": "Ready", "status": "True" }] } },
            { "status": { "conditions": [{ "type": "MemoryPressure", "status": "False" }, { "type": "Ready", "status": "False" }] } },
            { "status": {} },
        ] });
        assert_eq!(ready_nodes(&list), 1);
    }

    /// A k3d cluster on Podman, just started, answered once and then dropped the next connection
    /// (EOF): the ready step waits for answers in a row, gives up within its time, and stops when
    /// cancelled.
    #[tokio::test(start_paused = true)]
    async fn the_api_server_answers_steadily_only_after_answers_in_a_row() {
        let token = CancellationToken::new();
        let script = [false, true, false, true, true, true, true];
        let mut asked = 0;
        let answer = || {
            let answered = script.get(asked).copied().unwrap_or(true);
            asked += 1;
            async move { answered }
        };
        assert!(answers_steadily(answer, 4, Duration::from_secs(1), Duration::from_secs(60), &token).await.unwrap());
        assert_eq!(asked, 7, "one answer, then a dropped one, isn't steady");

        let started = tokio::time::Instant::now();
        let mut answered = false;
        let flapping = || {
            answered = !answered;
            std::future::ready(answered)
        };
        assert!(!answers_steadily(flapping, 4, Duration::from_secs(1), Duration::from_secs(10), &token).await.unwrap(), "one that keeps dropping never counts");
        assert!(started.elapsed() <= Duration::from_secs(10), "and the wait stops within its time: {:?}", started.elapsed());

        token.cancel();
        let cancelled = answers_steadily(|| std::future::ready(true), 4, Duration::from_secs(1), Duration::from_secs(60), &token).await;
        assert!(matches!(cancelled, Err(EngineError::Cancelled)), "{cancelled:?}");
    }

    /// Sets up the cluster in `QUAYSIDE_LIVE_CLUSTER_DIR` (or starts the one there), loads an image
    /// from WSL Containers and runs a pod from it without pulling, then reads its logs, runs a
    /// command in it and forwards a port to it, the way the Kubernetes app page does. Removes the
    /// cluster after, unless `QUAYSIDE_LIVE_KEEP_CLUSTER` is set. Uses its own kubeconfig.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: sets up k3s in WSL"]
    async fn live_cluster() {
        let Some(location) = std::env::var_os("QUAYSIDE_LIVE_CLUSTER_DIR").map(PathBuf::from) else {
            eprintln!("skipped: set QUAYSIDE_LIVE_CLUSTER_DIR to a folder for the cluster's disk");
            return;
        };
        let data = std::env::temp_dir().join("quayside-live-cluster");
        std::fs::create_dir_all(&data).unwrap();
        // SAFETY: set before anything else in this test starts a process.
        unsafe { std::env::set_var("KUBECONFIG", data.join("kubeconfig")) };
        super::super::set_tools_dir(tools_dir(&data));
        let token = CancellationToken::new();
        let mut log = |line: String| eprintln!("  {line}");
        if super::super::locate().is_none() {
            install_kubectl(&data, &token, &mut log).await.unwrap();
        }
        assert!(wsl().is_ok(), "the live cluster needs WSL");
        if registered().await.unwrap() {
            start(&data, &token, &mut log).await.unwrap();
        } else {
            install(&data, &location, true, &token, &mut log).await.unwrap();
        }
        let st = status(&data).await;
        assert_eq!(st.state, ClusterState::Running, "{st:?}");
        assert!(st.in_kubeconfig, "the context is in the kubeconfig");
        assert!(st.disk_bytes.is_some_and(|b| b > 0));

        let k = super::super::Kubectl::new(CONTEXT).unwrap();
        assert!(k.run(super::super::args(["get", "nodes", "-o", "name"]), QUERY_TIMEOUT).await.unwrap().contains("node/quayside"));
        let b = crate::live::backend(EngineKind::Wslc).await.expect("WSL Containers");
        crate::live::ensure_image(&b, crate::live::ALPINE).await;
        load_image(&b, crate::live::ALPINE, &token, &mut log).await.unwrap();

        let _ = k.run(super::super::args(["delete", "pod", "qs-live", "--ignore-not-found", "--wait=true"]), ACTION_TIMEOUT).await;
        let server = "echo hello-from-quayside; while true; do printf 'HTTP/1.0 200 OK\\r\\n\\r\\nhi-from-pod' | nc -l -p 8080; done";
        let image = format!("--image={}", crate::live::ALPINE);
        k.run(super::super::args(["run", "qs-live", &image, "--image-pull-policy=Never", "--restart=Never", "--port=8080", "--", "sh", "-c", server]), ACTION_TIMEOUT).await.unwrap();
        let started = Instant::now();
        loop {
            let phase = k.run(super::super::args(["get", "pod", "qs-live", "-o", "jsonpath={.status.phase}"]), QUERY_TIMEOUT).await.unwrap_or_default();
            if phase == "Running" {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(120), "the pod never ran: {phase}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let logs = super::super::actions::recent_logs(&k, "default", "qs-live", "qs-live", 10).await.unwrap();
        assert!(logs.iter().any(|(_, line)| line.contains("hello-from-quayside")), "{logs:?}");
        let release = k.run(super::super::args(["exec", "qs-live", "--", "cat", "/etc/alpine-release"]), QUERY_TIMEOUT).await.unwrap();
        assert!(release.trim().starts_with('3'), "{release}");
        let forwards = super::super::Forwards::default();
        let forward = forwards.start(&k, "default", "pod/qs-live", 8080, None).await.unwrap();
        let (code, body) = crate::live::http_get(&format!("http://127.0.0.1:{}", forward.local_port.unwrap()), Duration::from_secs(20)).await;
        assert_eq!((code, body.as_str()), (200, "hi-from-pod"));
        forwards.stop_all();
        let apps = super::super::discover(&k, Some("default"), &[]).await.unwrap();
        assert!(apps.apps.iter().any(|a| a.workloads.iter().any(|w| w.name == "qs-live")), "a bare pod is in its namespace's app");
        k.run(super::super::args(["delete", "pod", "qs-live", "--wait=false"]), ACTION_TIMEOUT).await.unwrap();

        stop().await.unwrap();
        assert_eq!(status(&data).await.state, ClusterState::Stopped);
        if std::env::var_os("QUAYSIDE_LIVE_KEEP_CLUSTER").is_none() {
            remove(&data).await.unwrap();
            assert!(!registered().await.unwrap());
            assert!(!status(&data).await.in_kubeconfig);
        }
    }
}

#[cfg(test)]
mod live;
