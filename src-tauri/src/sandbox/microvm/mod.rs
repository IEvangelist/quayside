//! microVM sandboxes on Windows (docs/sandboxes.md, option 2): a sandbox Quayside runs in a small
//! virtual machine of its own, with no container engine involved. Each one runs OpenVMM on Windows
//! Hypervisor Platform with NVX's Linux kernel and Ubuntu userland (`release`), keeps its writes on
//! an ext4 disk of its own, reaches the network only through Quayside's proxy (`proxy`), and runs
//! every command through NVX's guest agent and Quayside's multiplexer (`vm`, `mux`).
//!
//! It's the same sandbox as one on an engine: the same review, presets, keys, ports, flight
//! recorder, egress requests, snapshots and hand-off to an agent. This module is how each of those
//! is done in a VM. Behind the `microvm-sandboxes` flag.

// OpenVMM's microVMs run on Windows Hypervisor Platform only, so on macOS and Linux most of this
// is never called: those builds keep it compiled and tested, without warnings for it.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(all(test, windows))]
mod live;
pub mod mux;
pub mod proxy;
pub mod release;
#[cfg(windows)]
pub mod vm;
pub mod whp;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Channel};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_util::sync::CancellationToken;

use super::{Limits, Sandbox, Share, Status, egress, flight::Event};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
    },
    features::{self, FeatureId},
    locks::LockExt,
    state::AppState,
};

pub const DEFAULT_CPUS: u32 = 2;
/// A plain sandbox's memory. An idle VM holds about 19 MB of this computer's memory for each GB it
/// has, so 2 GB and more stay a choice (docs/performance.md, "microVM sandboxes"); an agent's
/// preset asks for 4 GB.
pub const DEFAULT_MEMORY_MB: u64 = 1024;
pub const DEFAULT_DISK_GB: u32 = 16;
pub const MAX_DISK_GB: u32 = 256;
const MIN_MEMORY_MB: u64 = 256;
const MAX_MEMORY_MB: u64 = 65_536;
/// The most of a stream's output an `exec` keeps, from its end.
const MAX_OUTPUT: usize = 1 << 20;
/// How much input to a port's connection may wait for the program in the VM at once.
const PORT_WINDOW: usize = 256 << 10;
/// How long closing Quayside waits for its microVMs' guests to shut down.
const SHUT_DOWN_GRACE: Duration = Duration::from_secs(3);

/// The image a microVM sandbox shows, naming the userland and the NVX release it comes from.
pub fn image() -> String {
    format!("nvx/ubuntu:26.04.1@{}", release::TAG)
}

/// What a microVM sandbox keeps beyond what every sandbox does.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VmSettings {
    /// The size of its disk, in GiB. The file takes only what's written to it.
    pub disk_gb: u32,
}

/// A microVM as New Sandbox asks for one.
#[derive(Deserialize, Clone, Copy, Debug, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewVm {
    #[serde(default)]
    pub disk_gb: Option<u32>,
}

pub fn settings(new: NewVm) -> EngineResult<VmSettings> {
    let disk_gb = new.disk_gb.unwrap_or(DEFAULT_DISK_GB);
    if !(1..=MAX_DISK_GB).contains(&disk_gb) {
        return Err(EngineError::InvalidInput(format!("A microVM's disk runs from 1 to {MAX_DISK_GB} GB.")));
    }
    Ok(VmSettings { disk_gb })
}

pub fn processors(limits: &Limits) -> u32 {
    limits.cpus.map(|c| c as u32).unwrap_or(DEFAULT_CPUS)
}

pub fn memory_mb(limits: &Limits) -> u64 {
    limits.memory_mb.unwrap_or(DEFAULT_MEMORY_MB)
}

/// A microVM takes whole CPUs, as OpenVMM's microVM machine does, and memory; no swap or process cap.
pub fn check_limits(limits: &Limits) -> EngineResult<()> {
    if limits.cpus.is_some_and(|c| !matches!(c, 1.0 | 2.0 | 4.0 | 8.0)) {
        return Err(EngineError::InvalidInput("A microVM takes 1, 2, 4 or 8 CPUs.".into()));
    }
    if limits.memory_mb.is_some_and(|m| !(MIN_MEMORY_MB..=MAX_MEMORY_MB).contains(&m)) {
        return Err(EngineError::InvalidInput(format!("A microVM's memory runs from {MIN_MEMORY_MB} MB to 64 GB.")));
    }
    if limits.swap_mb.is_some() || limits.pids.is_some() {
        return Err(EngineError::Unsupported("A microVM has no swap and no cap on processes: set its CPUs and memory.".into()));
    }
    Ok(())
}

/// Why a folder can't be shared at `target` in a microVM, beyond what every sandbox checks: the
/// paths NVX's guest keeps for itself, and characters its boot line can't carry.
pub fn target_problem(target: &str) -> Option<String> {
    let trees = ["/.nvx-agent", "/etc/machine-id", "/etc/resolv.conf", "/run/nvx/time"];
    let exact = ["/etc", "/run", "/run/nvx"];
    let reserved = trees.iter().any(|t| target == *t || target.starts_with(&format!("{t}/"))) || exact.contains(&target);
    if reserved {
        return Some(format!("{target} is kept by the microVM's own system. Share the folder somewhere else, like /work."));
    }
    target.contains(['=', '"']).then(|| format!("A path in a microVM can't hold = or \": {target}"))
}

/// Folders that contain each other, which one VM can't share both of.
pub fn overlap(shares: &[Share]) -> Option<String> {
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_ascii_lowercase().replace('/', "\\");
    for (i, a) in shares.iter().enumerate() {
        for b in &shares[i + 1..] {
            let (x, y) = (norm(&a.host), norm(&b.host));
            if x == y || y.starts_with(&format!("{x}\\")) || x.starts_with(&format!("{y}\\")) {
                return Some(format!("{} and {} overlap. A microVM shares each folder once: share the outer one.", a.host, b.host));
            }
        }
    }
    None
}

// ───────────── Whether microVMs can run here ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct License {
    pub component: &'static str,
    pub license: &'static str,
    /// Where its source is offered, for the GPL parts.
    pub source: Option<&'static str>,
}

/// What ships in the runtime, and under which licenses.
pub const LICENSES: &[License] = &[
    License { component: "OpenVMM", license: "MIT", source: None },
    License { component: "NVX and its guest programs", license: "MIT", source: None },
    License {
        component: "Linux 7.3.7 with NVX's patches",
        license: "GPL-2.0-only",
        source: Some("The kernel and initramfs source archive next to each Quayside release"),
    },
    License {
        component: "Alpine 3.24.1 initramfs (56 packages)",
        license: "GPL-1.0 to GPL-3.0, LGPL, MIT, BSD, Apache-2.0, MPL-2.0, ISC, Zlib and public domain",
        source: Some("The kernel and initramfs source archive next to each Quayside release"),
    },
    License {
        component: "Ubuntu 26.04.1 userland",
        license: "Each package's own; Ubuntu publishes their source",
        source: Some("https://launchpad.net/ubuntu"),
    },
];

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeView {
    pub installed: bool,
    /// The image a microVM sandbox shows: the userland and the release it comes from.
    pub image: String,
    pub tag: &'static str,
    pub commit: &'static str,
    pub openvmm: &'static str,
    pub kernel: &'static str,
    pub initramfs: &'static str,
    pub userland: &'static str,
    pub url: String,
    /// What the download takes, in bytes: the parts of the release a sandbox uses.
    pub download_bytes: u64,
    /// What the installed runtime takes on disk.
    pub disk_bytes: u64,
    pub folder: Option<String>,
    pub installed_ms: Option<u64>,
    pub licenses: &'static [License],
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    /// The `microvm-sandboxes` flag is on.
    pub enabled: bool,
    pub supported: bool,
    /// Why microVM sandboxes can't run here, when they can't.
    pub reason: Option<String>,
    pub hypervisor: whp::Hypervisor,
    pub runtime: RuntimeView,
    /// Everything's in place to start one.
    pub ready: bool,
    pub running: u32,
}

/// About 68 MB: the compressed bytes of the files a sandbox uses, as the release's zip holds them.
pub const DOWNLOAD_BYTES: u64 = 68_605_440;

pub fn setup(data_dir: &Path) -> Setup {
    let enabled = features::enabled(FeatureId::MicrovmSandboxes);
    // NVX's Windows package, its kernel and its guest are x64.
    let supported = cfg!(all(windows, target_arch = "x86_64"));
    let hypervisor = whp::state();
    let installed = release::installed(data_dir);
    let reason = if !supported {
        Some(
            if cfg!(windows) { "microVM sandboxes run on x64 Windows; NVX has no Arm64 package yet." } else { "microVM sandboxes run on Windows only." }
                .to_string(),
        )
    } else if !enabled {
        Some(features::refusal(FeatureId::MicrovmSandboxes))
    } else {
        None
    };
    let ready = enabled && supported && hypervisor.state == whp::State::Ready && installed.is_some();
    Setup {
        enabled,
        supported,
        reason,
        hypervisor,
        runtime: RuntimeView {
            installed: installed.is_some(),
            image: image(),
            tag: release::TAG,
            commit: release::COMMIT,
            openvmm: release::OPENVMM_REVISION,
            kernel: release::KERNEL,
            initramfs: release::INITRAMFS,
            userland: release::USERLAND,
            url: release::url(),
            download_bytes: DOWNLOAD_BYTES,
            disk_bytes: release::installed_bytes(),
            folder: installed.as_ref().map(|_| release::dir(data_dir).display().to_string()),
            installed_ms: installed.map(|i| i.installed_ms),
            licenses: LICENSES,
        },
        ready,
        running: LIVE.lock_safe().len() as u32,
    }
}

/// Why a microVM sandbox can't start now, if it can't, in a sentence the window and agents show.
pub fn refusal(data_dir: &Path) -> Option<String> {
    let setup = setup(data_dir);
    if let Some(reason) = setup.reason {
        return Some(reason);
    }
    match setup.hypervisor.state {
        whp::State::Off => {
            return Some("Windows Hypervisor Platform is off. Turn it on from the Sandboxes page, which needs administrator rights and a restart.".into());
        }
        whp::State::Restart => return Some(
            "Windows Hypervisor Platform is on, but no hypervisor is running yet. Restart Windows, or turn on virtualization in the PC's firmware settings."
                .into(),
        ),
        whp::State::Unsupported => return Some("microVM sandboxes run on Windows only.".into()),
        whp::State::Ready => {}
    }
    (!setup.runtime.installed).then(|| "The microVM runtime isn't downloaded yet. Download it from the Sandboxes page.".into())
}

// ───────────── Running VMs ─────────────

/// A microVM that's running, as Quayside keeps track of it.
struct Live {
    #[cfg(windows)]
    driver: vm::Driver,
    pid: u32,
    started_ms: u64,
    boot_ms: u64,
    proxy: Option<proxy::Proxy>,
    /// Ends its proxy and port listeners.
    token: CancellationToken,
    /// The proxy's requests, until the flight recorder takes them.
    accesses: Mutex<Option<UnboundedReceiver<egress::Access>>>,
    ports: Mutex<HashMap<u16, CancellationToken>>,
    /// CPU time and when it was read, for the next sample's share.
    last_cpu: Mutex<Option<(Duration, Instant)>>,
}

static LIVE: LazyLock<Mutex<HashMap<String, Arc<Live>>>> = LazyLock::new(Default::default);
static STARTING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// The runtime's files are checked against their pins once a session, at the first start, and
/// again by a start that finds no sandbox initramfs, which the check makes.
static VERIFIED: AtomicBool = AtomicBool::new(false);

fn live(id: &str) -> Option<Arc<Live>> {
    LIVE.lock_safe().get(id).cloned()
}

fn running_live(s: &Sandbox) -> EngineResult<Arc<Live>> {
    live(&s.id).ok_or_else(|| EngineError::InvalidInput(format!("{} isn't running. Start it first.", s.name)))
}

pub fn running(id: &str) -> bool {
    LIVE.lock_safe().contains_key(id)
}

pub fn running_ids() -> Vec<String> {
    LIVE.lock_safe().keys().cloned().collect()
}

/// Where a microVM sandbox's own files are: its disk, its snapshots, and its VM's log.
pub fn sandbox_dir(data_dir: &Path, id: &str) -> PathBuf {
    release::root(data_dir).join("sandboxes").join(id)
}

pub fn disk_path(data_dir: &Path, id: &str) -> PathBuf {
    sandbox_dir(data_dir, id).join("disk.ext4")
}

pub fn status(data_dir: &Path, s: &Sandbox) -> Status {
    if running(&s.id) {
        Status::Running
    } else if disk_path(data_dir, &s.id).is_file() {
        Status::Stopped
    } else {
        Status::NotCreated
    }
}

/// What the Sandboxes page shows about a microVM.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VmView {
    pub processors: u32,
    pub memory_mb: u64,
    pub disk_gb: u32,
    /// What its disk file takes on this computer.
    pub disk_bytes: Option<u64>,
    /// How long its last boot took, to its guest agent answering.
    pub boot_ms: Option<u64>,
    pub started_ms: Option<u64>,
    pub kernel: &'static str,
    pub userland: &'static str,
    pub runtime: &'static str,
}

pub fn view(data_dir: &Path, s: &Sandbox) -> VmView {
    let live = live(&s.id);
    VmView {
        processors: processors(&s.limits),
        memory_mb: memory_mb(&s.limits),
        disk_gb: s.vm.map_or(DEFAULT_DISK_GB, |v| v.disk_gb),
        disk_bytes: disk_bytes(&disk_path(data_dir, &s.id)),
        boot_ms: live.as_ref().map(|l| l.boot_ms),
        started_ms: live.as_ref().map(|l| l.started_ms),
        kernel: release::KERNEL,
        userland: release::USERLAND,
        runtime: release::TAG,
    }
}

fn disk_bytes(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    return vm::used_bytes(path).or_else(|| std::fs::metadata(path).ok().map(|m| m.len()));
    #[cfg(not(windows))]
    std::fs::metadata(path).ok().map(|m| m.len())
}

fn hostname(name: &str) -> String {
    let host: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let host = host.trim_matches('-').chars().take(63).collect::<String>();
    if host.is_empty() { "sandbox".into() } else { host }
}

/// What every command in the VM starts with: a home, a path that finds what's installed under it,
/// the sandbox's own variables, and the proxy when it has a network.
pub fn base_env(s: &Sandbox, proxy_port: Option<u16>) -> Vec<(String, String)> {
    #[cfg(windows)]
    let (home, gateway) = (vm::HOME, vm::GATEWAY);
    #[cfg(not(windows))]
    let (home, gateway) = ("/tmp", "10.0.0.1");
    let mut env: Vec<(String, String)> = vec![
        ("HOME".into(), home.into()),
        ("USER".into(), "nvx".into()),
        ("PATH".into(), format!("{home}/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")),
        ("LANG".into(), "C.UTF-8".into()),
        ("TERM".into(), "xterm-256color".into()),
        ("NPM_CONFIG_PREFIX".into(), format!("{home}/.local")),
    ];
    env.extend(s.env.iter().map(|e| (e.key.clone(), e.value.clone())));
    if let Some(port) = proxy_port {
        let url = format!("http://{gateway}:{port}");
        for (key, value) in egress::proxy_env() {
            let value = if value.starts_with("http://") { url.clone() } else { value };
            env.push((key, value));
        }
    }
    env
}

/// Shares as the VM takes them: each folder's full path without `\\?\`.
fn planned(shares: &[Share]) -> EngineResult<Vec<(PathBuf, String, bool)>> {
    shares
        .iter()
        .map(|sh| {
            let canonical = std::fs::canonicalize(&sh.host).map_err(|e| EngineError::InvalidInput(format!("Couldn't share {}: {e}", sh.host)))?;
            let plain = canonical.display().to_string();
            let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain).to_string();
            if plain.starts_with(r"UNC\") || plain.starts_with(r"\\") {
                return Err(EngineError::InvalidInput(format!("{} is on a network share. A microVM shares folders on this computer's own drives.", sh.host)));
            }
            Ok((PathBuf::from(plain), sh.target.clone(), sh.writable))
        })
        .collect()
}

type Progress<'a> = super::Progress<'a>;

/// Starts a microVM sandbox: checks the runtime once a session, makes its disk the first time,
/// starts its egress proxy, boots it and opens its ports. Keys aren't needed: each command gets
/// them when it starts.
pub async fn start(data_dir: &Path, s: &Sandbox, progress: Progress<'_>, cancel: &CancellationToken) -> EngineResult<()> {
    if let Some(reason) = refusal(data_dir) {
        return Err(EngineError::Unsupported(reason));
    }
    if running(&s.id) {
        return Ok(());
    }
    if !STARTING.lock_safe().insert(s.id.clone()) {
        return Err(EngineError::InvalidInput(format!("{} is starting already.", s.name)));
    }
    let result = start_inner(data_dir, s, progress, cancel).await;
    STARTING.lock_safe().remove(&s.id);
    result
}

#[cfg(not(windows))]
async fn start_inner(_: &Path, _: &Sandbox, _: Progress<'_>, _: &CancellationToken) -> EngineResult<()> {
    Err(EngineError::Unsupported("microVM sandboxes run on Windows only.".into()))
}

#[cfg(windows)]
async fn start_inner(data_dir: &Path, s: &Sandbox, progress: Progress<'_>, cancel: &CancellationToken) -> EngineResult<()> {
    use tokio::sync::mpsc::unbounded_channel;

    use super::{StepKind, now_ms, step};
    if !VERIFIED.load(Ordering::SeqCst) || !release::sandbox_initramfs_path(data_dir).is_file() {
        let dir = data_dir.to_path_buf();
        tokio::task::spawn_blocking(move || release::verify(&dir)).await.map_err(|e| EngineError::Io(e.to_string()))??;
        VERIFIED.store(true, Ordering::SeqCst);
    }
    let disk = disk_path(data_dir, &s.id);
    let own = sandbox_dir(data_dir, &s.id);
    if !disk.is_file() {
        let gib = s.vm.map_or(DEFAULT_DISK_GB, |v| v.disk_gb);
        let (dir, disk, own, cancel) = (data_dir.to_path_buf(), disk.clone(), own.clone(), cancel.clone());
        step(progress, StepKind::Disk, async move {
            tokio::task::spawn_blocking(move || vm::make_disk(&dir, &disk, gib, &own, &cancel)).await.map_err(|e| EngineError::Io(e.to_string()))?
        })
        .await?;
    }
    let token = CancellationToken::new();
    let (tx, rx) = unbounded_channel();
    let proxy = match &s.network {
        egress::Network::Allow { .. } => {
            let hosts = super::gateway_hosts(s, &super::recorder::allowed_once(&s.id));
            let started = step(progress, StepKind::Gateway, async {
                proxy::Proxy::start(hosts, proxy::Rules::default(), tx, token.clone())
                    .await
                    .map_err(|e| EngineError::Io(format!("Couldn't start the sandbox's egress proxy: {e}")))
            })
            .await?;
            Some(started)
        }
        egress::Network::Off => None,
    };
    let shares = planned(&s.shares)?.into_iter().map(|(host, target, writable)| vm::Shared { host, target, writable, file: false }).collect();
    let plan = vm::Plan {
        data_dir: data_dir.to_path_buf(),
        vm_dir: own.join("vm"),
        disk: Some(disk),
        processors: processors(&s.limits),
        memory_mib: memory_mb(&s.limits),
        hostname: hostname(&s.name),
        proxy_port: proxy.as_ref().map(proxy::Proxy::port),
        shares,
    };
    let env = base_env(s, plan.proxy_port);
    let id = s.id.clone();
    let ended = token.clone();
    let on_end: Box<dyn FnOnce(Option<String>) + Send> = Box::new(move |why| {
        ended.cancel();
        let removed = LIVE.lock_safe().remove(&id);
        if removed.is_some() {
            if let Some(why) = why {
                crate::telemetry::warn("run a microVM sandbox", &id, &why);
            }
            super::recorder::changed();
        }
    });
    let cancel_boot = cancel.clone();
    let booted = step(progress, StepKind::Container, async move {
        tokio::task::spawn_blocking(move || vm::start(plan, env, cancel_boot, on_end)).await.map_err(|e| EngineError::Io(e.to_string()))?
    })
    .await;
    let started = match booted {
        Ok(started) => started,
        Err(e) => {
            token.cancel();
            return Err(e);
        }
    };
    let live = Arc::new(Live {
        pid: started.driver.pid,
        driver: started.driver,
        started_ms: now_ms(),
        boot_ms: started.boot.as_millis() as u64,
        proxy,
        token,
        accesses: Mutex::new(Some(rx)),
        ports: Mutex::new(HashMap::new()),
        last_cpu: Mutex::new(None),
    });
    LIVE.lock_safe().insert(s.id.clone(), live.clone());
    if !live.driver.alive() {
        LIVE.lock_safe().remove(&s.id);
        return Err(EngineError::Command { message: format!("{} stopped as soon as it started.", s.name), detail: None });
    }
    if !s.ports.is_empty() {
        step(progress, StepKind::Ports, async {
            for p in &s.ports {
                open_port(&live, *p).await?;
            }
            Ok(())
        })
        .await?;
    }
    super::recorder::changed();
    Ok(())
}

/// Stops a microVM sandbox: its commands end, the guest shuts down, and its proxy and ports close.
pub async fn stop(s: &Sandbox) -> EngineResult<()> {
    let Some(live) = LIVE.lock_safe().remove(&s.id) else { return Ok(()) };
    live.token.cancel();
    #[cfg(windows)]
    tokio::task::spawn_blocking(move || live.driver.stop()).await.map_err(|e| EngineError::Io(e.to_string()))?;
    super::recorder::changed();
    Ok(())
}

/// Deletes a microVM sandbox's disk, snapshots and VM folder, stopping it first.
pub async fn remove(data_dir: &Path, s: &Sandbox) -> EngineResult<()> {
    stop(s).await?;
    let dir = sandbox_dir(data_dir, &s.id);
    tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(EngineError::Io(format!("Couldn't delete the sandbox's disk: {e}"))),
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    super::recorder::forget(&s.id);
    Ok(())
}

/// Stops every microVM, as Quayside closes. Each guest gets a moment to shut down; OpenVMM ends
/// with Quayside in any case, through its job object.
pub fn shut_down() {
    let all: Vec<Arc<Live>> = LIVE.lock_safe().drain().map(|(_, l)| l).collect();
    let count = all.len();
    let (done, finished) = std::sync::mpsc::channel();
    for live in all {
        live.token.cancel();
        let done = done.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            live.driver.stop();
            drop(live);
            let _ = done.send(());
        });
    }
    let deadline = Instant::now() + SHUT_DOWN_GRACE;
    for _ in 0..count {
        if finished.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
            break;
        }
    }
}

// ───────────── Commands in a VM ─────────────

/// Keeps the end of a stream's output.
fn keep(buf: &mut Vec<u8>, more: &[u8]) {
    buf.extend_from_slice(more);
    if buf.len() > MAX_OUTPUT {
        let cut = buf.len() - MAX_OUTPUT;
        buf.drain(..cut);
    }
}

#[cfg(windows)]
fn spawn_in(
    s: &Sandbox,
    keys: &[(String, String)],
    argv: Vec<String>,
    workdir: Option<&str>,
    terminal: Option<(u16, u16)>,
    stdin: bool,
) -> EngineResult<(Arc<Live>, u32, UnboundedReceiver<vm::StreamEvent>)> {
    let live = running_live(s)?;
    let spawn = mux::Spawn { argv, env: keys.to_vec(), cwd: workdir.or(s.workdir.as_deref()).unwrap_or(vm::HOME).to_string(), terminal, stdin };
    let (id, rx) = live.driver.spawn(&spawn)?;
    Ok((live, id, rx))
}

/// Ends a command in the VM when what was following it goes away before it exits.
#[cfg(windows)]
struct Following {
    live: Arc<Live>,
    id: u32,
    ended: bool,
}

#[cfg(windows)]
impl Drop for Following {
    fn drop(&mut self) {
        if !self.ended {
            self.live.driver.forget(self.id);
        }
    }
}

/// Runs one command in a running microVM, handing its output to `chunk` as it arrives (`true` for
/// standard error), and returns its exit status. Cancelling, `chunk` returning false, or dropping
/// the future ends the command.
#[cfg(windows)]
pub async fn exec_following(
    s: &Sandbox,
    keys: &[(String, String)],
    command: &[String],
    workdir: Option<&str>,
    cancel: &CancellationToken,
    mut chunk: impl FnMut(bool, &[u8]) -> bool,
) -> EngineResult<i32> {
    let (live, id, mut rx) = spawn_in(s, keys, command.to_vec(), workdir, None, false)?;
    let mut following = Following { live, id, ended: false };
    loop {
        let event = tokio::select! {
            event = rx.recv() => event,
            () = cancel.cancelled() => return Err(EngineError::Cancelled),
        };
        match event {
            Some(vm::StreamEvent::Out(data)) if !chunk(false, &data) => return Err(EngineError::Cancelled),
            Some(vm::StreamEvent::Err(data)) if !chunk(true, &data) => return Err(EngineError::Cancelled),
            Some(vm::StreamEvent::Exit(code)) => {
                following.ended = true;
                return Ok(code);
            }
            Some(vm::StreamEvent::Failed(why)) => {
                following.ended = true;
                return Err(EngineError::Command { message: format!("The command didn't run in {}.", s.name), detail: Some(why) });
            }
            Some(_) => {}
            None => {
                following.ended = true;
                return Err(EngineError::Command { message: format!("{} stopped while the command ran.", s.name), detail: None });
            }
        }
    }
}

#[cfg(not(windows))]
pub async fn exec_following(
    _: &Sandbox,
    _: &[(String, String)],
    _: &[String],
    _: Option<&str>,
    _: &CancellationToken,
    _: impl FnMut(bool, &[u8]) -> bool,
) -> EngineResult<i32> {
    Err(EngineError::Unsupported("microVM sandboxes run on Windows only.".into()))
}

/// Runs one command in a running microVM sandbox, as `exec` does on an engine.
pub async fn exec(
    s: &Sandbox,
    keys: &[(String, String)],
    command: &[String],
    workdir: Option<&str>,
    timeout: Duration,
) -> EngineResult<(cli::Captured, Option<i32>)> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let never = CancellationToken::new();
    let ran = exec_following(s, keys, command, workdir, &never, |stderr, data| {
        keep(if stderr { &mut err } else { &mut out }, data);
        true
    });
    let code = tokio::time::timeout(timeout, ran).await.map_err(|_| EngineError::Timeout(timeout.as_secs()))??;
    let captured = cli::Captured { stdout: String::from_utf8_lossy(&out).into_owned(), stderr: String::from_utf8_lossy(&err).into_owned(), success: code == 0 };
    Ok((captured, Some(code)))
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
pub fn terminal(
    _: tauri::AppHandle,
    _: &crate::terminal::Terminals,
    _: &Sandbox,
    _: &[(String, String)],
    _: &str,
    _: String,
    _: u16,
    _: u16,
    _: Channel<crate::terminal::TerminalEvent>,
    _: impl FnOnce() + Send + 'static,
) -> EngineResult<()> {
    Err(EngineError::Unsupported("microVM sandboxes run on Windows only.".into()))
}

/// Runs a shell command in the VM with its output as a step's lines, within `timeout`; for the
/// install step. Returns its last 40 lines.
pub async fn streamed(
    s: &Sandbox,
    keys: &[(String, String)],
    script: &str,
    kind: super::StepKind,
    progress: Progress<'_>,
    cancel: &CancellationToken,
    timeout: Duration,
) -> EngineResult<Vec<String>> {
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut partial = Vec::new();
    let line = |bytes: &[u8], tail: &mut std::collections::VecDeque<String>| {
        let text = String::from_utf8_lossy(bytes).trim_end().to_string();
        if !text.is_empty() {
            progress(super::Step::line(kind, text.clone()));
            if tail.len() == 40 {
                tail.pop_front();
            }
            tail.push_back(text);
        }
    };
    let command = ["/bin/sh".to_string(), "-c".into(), script.into()];
    let ran = exec_following(s, keys, &command, None, cancel, |_, data| {
        partial.extend_from_slice(data);
        while let Some(at) = partial.iter().position(|b| *b == b'\n' || *b == b'\r') {
            let rest = partial.split_off(at + 1);
            line(&partial, &mut tail);
            partial = rest;
        }
        true
    });
    let result = tokio::time::timeout(timeout, ran).await;
    if !partial.is_empty() {
        line(&partial, &mut tail);
    }
    match result.map_err(|_| EngineError::Timeout(timeout.as_secs()))?? {
        0 => Ok(tail.into()),
        code => Err(EngineError::Command { message: format!("It exited with status {code}."), detail: None }),
    }
}

/// Opens a terminal in the VM on a pseudo-terminal of its own, registered as `session_id`, so
/// `terminal_write`, `_resize` and `_close` reach it.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn terminal(
    app: tauri::AppHandle,
    terminals: &crate::terminal::Terminals,
    s: &Sandbox,
    keys: &[(String, String)],
    script: &str,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<crate::terminal::TerminalEvent>,
    on_exit: impl FnOnce() + Send + 'static,
) -> EngineResult<()> {
    let (live, id, mut rx) = spawn_in(s, keys, vec!["/bin/sh".into(), "-c".into(), script.into()], None, Some((cols, rows)), true)?;
    let driver = live.driver.clone();
    let control = Box::new(MuxTerminal { driver: driver.clone(), id });
    let (input, queued) = std::sync::mpsc::sync_channel::<Vec<u8>>(256);
    std::thread::spawn(move || {
        for bytes in queued {
            if driver.send(mux::input(id, &bytes)).is_err() {
                break;
            }
        }
    });
    let serial = terminals.register(session_id.clone(), input, control);
    let events = on_event.clone();
    tauri::async_runtime::spawn(async move {
        let mut decoder = crate::terminal::Utf8Stream::default();
        let mut code = None;
        while let Some(event) = rx.recv().await {
            match event {
                vm::StreamEvent::Out(data) | vm::StreamEvent::Err(data) => {
                    let data = decoder.push(&data);
                    if !data.is_empty() && events.send(crate::terminal::TerminalEvent::Data { data }).is_err() {
                        live.driver.forget(id);
                        break;
                    }
                }
                vm::StreamEvent::Exit(status) => {
                    code = u32::try_from(status).ok();
                    break;
                }
                vm::StreamEvent::Failed(why) => {
                    let _ = events.send(crate::terminal::TerminalEvent::Data { data: format!("\r\n\x1b[31m{why}\x1b[0m\r\n") });
                    break;
                }
                vm::StreamEvent::Written(_) => {}
            }
        }
        use tauri::Manager;
        app.state::<crate::terminal::Terminals>().forget(&session_id, serial);
        on_exit();
        let _ = on_event.send(crate::terminal::TerminalEvent::Exit { code });
    });
    Ok(())
}

#[cfg(windows)]
struct MuxTerminal {
    driver: vm::Driver,
    id: u32,
}

#[cfg(windows)]
impl crate::terminal::Control for MuxTerminal {
    fn resize(&self, cols: u16, rows: u16) -> EngineResult<()> {
        self.driver.send(mux::resize(self.id, cols, rows))
    }

    fn kill(&mut self) {
        let _ = self.driver.send(mux::signal(self.id, true));
    }
}

// ───────────── Ports ─────────────

/// Opens a port of a running VM at 127.0.0.1: the multiplexer in the VM makes each connection to the
/// port itself, so nothing in the VM is published and its network stays as it is.
#[cfg(windows)]
async fn open_port(live: &Arc<Live>, port: super::Port) -> EngineResult<()> {
    if live.ports.lock_safe().contains_key(&port.port) {
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], port.host_port)))
        .await
        .map_err(|e| EngineError::InvalidInput(format!("127.0.0.1:{} is taken on this computer ({e}). Choose another port for it.", port.host_port)))?;
    let token = live.token.child_token();
    live.ports.lock_safe().insert(port.port, token.clone());
    let driver = live.driver.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let stream = tokio::select! {
                accepted = listener.accept() => match accepted { Ok((s, _)) => s, Err(_) => continue },
                () = token.cancelled() => return,
            };
            let (driver, token) = (driver.clone(), token.clone());
            tauri::async_runtime::spawn(async move {
                tokio::select! {
                    () = relay(stream, &driver, port.port) => {}
                    () = token.cancelled() => {}
                }
            });
        }
    });
    Ok(())
}

/// Passes one connection to the program listening on `port` in the VM, through the multiplexer:
/// each side's close reaches the other, and the connection ends when the program closes it.
#[cfg(windows)]
async fn relay(stream: tokio::net::TcpStream, driver: &vm::Driver, port: u16) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok((id, mut rx)) = driver.connect(port) else { return };
    let _ = stream.set_nodelay(true);
    let (mut read, mut write) = stream.into_split();
    let window = Arc::new(tokio::sync::Semaphore::new(PORT_WINDOW));
    let upstream = {
        let (driver, window) = (driver.clone(), window.clone());
        async move {
            let mut buf = vec![0u8; 32 << 10];
            loop {
                let n = match read.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Ok(permit) = window.acquire_many(n as u32).await else { break };
                permit.forget();
                if driver.send(mux::input(id, &buf[..n])).is_err() {
                    break;
                }
            }
            let _ = driver.send(mux::encode(b'C', id, &[]));
        }
    };
    let downstream = async move {
        while let Some(event) = rx.recv().await {
            match event {
                vm::StreamEvent::Out(data) => {
                    if write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                vm::StreamEvent::Written(n) => window.add_permits(n as usize),
                vm::StreamEvent::Exit(_) | vm::StreamEvent::Failed(_) => break,
                vm::StreamEvent::Err(_) => {}
            }
        }
        let _ = write.shutdown().await;
    };
    tokio::pin!(upstream, downstream);
    // The program closing the connection ends it; this computer's side closing only ends what it sends.
    tokio::select! {
        () = &mut downstream => {}
        () = &mut upstream => downstream.await,
    }
    driver.forget(id);
}

/// Opens a port now, when the sandbox runs; a stopped one opens it when it starts.
pub async fn expose(s: &Sandbox, port: super::Port) -> EngineResult<()> {
    let Some(live) = live(&s.id) else { return Ok(()) };
    #[cfg(windows)]
    {
        close_port(s, port.port);
        open_port(&live, port).await
    }
    #[cfg(not(windows))]
    {
        let _ = (live, port);
        Ok(())
    }
}

pub fn close_port(s: &Sandbox, port: u16) {
    if let Some(live) = live(&s.id)
        && let Some(token) = live.ports.lock_safe().remove(&port)
    {
        token.cancel();
    }
}

pub fn port_open(id: &str, port: u16) -> bool {
    live(id).is_some_and(|l| l.ports.lock_safe().contains_key(&port))
}

// ───────────── The flight recorder and egress ─────────────

/// The proxy's requests for the flight recorder, once per recording.
pub fn take_accesses(id: &str) -> Option<UnboundedReceiver<egress::Access>> {
    live(id)?.accesses.lock_safe().take()
}

/// Gives the running proxy the sandbox's hosts again, with those allowed once.
pub fn reload(s: &Sandbox, extra: &[String]) {
    if let Some(proxy) = live(&s.id).and_then(|l| l.proxy.clone()) {
        proxy.set_hosts(super::gateway_hosts(s, extra));
    }
}

/// What the VM used since the last sample: its process's share of one CPU, its memory, and what
/// passed through its proxy.
pub fn sample(id: &str, memory_limit_bytes: u64) -> Option<Event> {
    let live = live(id)?;
    #[cfg(windows)]
    {
        let (cpu, _, private) = vm::usage(live.pid)?;
        let now = Instant::now();
        let pct = match live.last_cpu.lock_safe().replace((cpu, now)) {
            Some((before, at)) => (cpu.saturating_sub(before).as_secs_f64() / now.duration_since(at).as_secs_f64().max(0.001)) * 100.0,
            None => 0.0,
        };
        let (sent, received) = live.proxy.as_ref().map(proxy::Proxy::bytes).unwrap_or((0, 0));
        Some(Event::Sample {
            at_ms: super::now_ms(),
            cpu_pct: (pct * 10.0).round() / 10.0,
            memory_bytes: private,
            memory_limit_bytes: Some(memory_limit_bytes),
            pids: None,
            net_in_bytes: received,
            net_out_bytes: sent,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (live, memory_limit_bytes);
        None
    }
}

// ───────────── Snapshots: copies of the disk ─────────────

/// Why a microVM sandbox can't take or restore a snapshot now: it's copied while the VM is off.
pub fn snapshot_refusal(s: &Sandbox) -> Option<String> {
    running(&s.id).then(|| format!("Stop {} first: a microVM's snapshot is a copy of its disk, taken while it's off.", s.name))
}

fn snapshot_file(data_dir: &Path, id: &str, file: &str) -> PathBuf {
    // Only ever a file of the sandbox's own snapshots folder, whatever the saved name says.
    let name = Path::new(file).file_name().map(|n| n.to_os_string()).unwrap_or_default();
    sandbox_dir(data_dir, id).join("snapshots").join(name)
}

/// Copies the disk of a stopped sandbox, keeping only what's written. Returns the file and its size.
pub async fn snapshot_take(data_dir: &Path, s: &Sandbox, number: u32, cancel: &CancellationToken) -> EngineResult<(String, u64)> {
    if let Some(reason) = snapshot_refusal(s) {
        return Err(EngineError::InvalidInput(reason));
    }
    let disk = disk_path(data_dir, &s.id);
    if !disk.is_file() {
        return Err(EngineError::InvalidInput(format!("{} has no disk yet. Start it once first.", s.name)));
    }
    let file = format!("snapshot-{number}.ext4");
    let to = snapshot_file(data_dir, &s.id, &file);
    let cancel = cancel.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new("."))).map_err(|e| EngineError::Io(e.to_string()))?;
        copy_disk(&disk, &to, &cancel)
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    Ok((file, bytes))
}

/// Puts a snapshot's copy back as the disk. What changed on the disk since is lost.
pub async fn snapshot_restore(data_dir: &Path, s: &Sandbox, file: &str) -> EngineResult<()> {
    if let Some(reason) = snapshot_refusal(s) {
        return Err(EngineError::InvalidInput(reason));
    }
    let from = snapshot_file(data_dir, &s.id, file);
    if !from.is_file() {
        return Err(EngineError::InvalidInput("That snapshot's copy is gone.".into()));
    }
    let disk = disk_path(data_dir, &s.id);
    tokio::task::spawn_blocking(move || copy_disk(&from, &disk, &CancellationToken::new())).await.map_err(|e| EngineError::Io(e.to_string()))?.map(drop)
}

pub fn snapshot_delete(data_dir: &Path, s: &Sandbox, file: &str) {
    let _ = std::fs::remove_file(snapshot_file(data_dir, &s.id, file));
}

fn copy_disk(from: &Path, to: &Path, cancel: &CancellationToken) -> EngineResult<u64> {
    #[cfg(windows)]
    return vm::sparse_copy(from, to, cancel);
    #[cfg(not(windows))]
    {
        let _ = cancel;
        std::fs::copy(from, to).map_err(|e| EngineError::Io(e.to_string()))
    }
}

// ───────────── Commands for the window ─────────────

#[crate::telemetry::command]
pub async fn microvm_setup(state: State<'_, AppState>) -> EngineResult<Setup> {
    let dir = state.data_dir();
    tokio::task::spawn_blocking(move || setup(&dir)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// Downloads and checks the runtime, its progress lines to `on_output`; `job_id` cancels it.
#[crate::telemetry::command]
pub async fn microvm_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<Setup> {
    if !features::enabled(FeatureId::MicrovmSandboxes) {
        return Err(EngineError::Unsupported(features::refusal(FeatureId::MicrovmSandboxes)));
    }
    if !cfg!(windows) {
        return Err(EngineError::Unsupported("microVM sandboxes run on Windows only.".into()));
    }
    let dir = state.data_dir();
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = release::install(&dir, &token, &mut log).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("microvm.runtime", format!("Download NVX {}", release::TAG), &[], &result);
    result?;
    VERIFIED.store(true, Ordering::SeqCst);
    Ok(setup(&dir))
}

/// Deletes the runtime. Sandboxes' disks stay, and they start again once it's downloaded.
#[crate::telemetry::command]
pub async fn microvm_remove_runtime(state: State<'_, AppState>) -> EngineResult<Setup> {
    if !LIVE.lock_safe().is_empty() {
        return Err(EngineError::InvalidInput("Stop every microVM sandbox before removing the runtime.".into()));
    }
    let dir = state.data_dir();
    let removed = dir.clone();
    tokio::task::spawn_blocking(move || release::remove(&removed)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    VERIFIED.store(false, Ordering::SeqCst);
    Ok(setup(&dir))
}

/// Turns on Windows Hypervisor Platform, after Windows asks for administrator rights. The window
/// asks first and says it takes a restart.
#[crate::telemetry::command]
pub async fn microvm_enable_hypervisor(state: State<'_, AppState>) -> EngineResult<Setup> {
    if !features::enabled(FeatureId::MicrovmSandboxes) {
        return Err(EngineError::Unsupported(features::refusal(FeatureId::MicrovmSandboxes)));
    }
    let result = whp::enable().await;
    crate::telemetry::outcome("microvm.hypervisor", "Turn on Windows Hypervisor Platform", &[], &result);
    result?;
    Ok(setup(&state.data_dir()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::tests::sample as container_sandbox;

    #[test]
    fn a_microvm_takes_whole_cpus_and_memory_but_no_swap_or_process_cap() {
        assert!(check_limits(&Limits::default()).is_ok());
        assert!(check_limits(&Limits { cpus: Some(4.0), memory_mb: Some(4096), ..Limits::default() }).is_ok());
        assert!(check_limits(&Limits { cpus: Some(3.0), ..Limits::default() }).unwrap_err().to_string().contains("1, 2, 4 or 8"));
        assert!(check_limits(&Limits { cpus: Some(0.5), ..Limits::default() }).is_err());
        assert!(check_limits(&Limits { memory_mb: Some(128), ..Limits::default() }).is_err());
        assert!(matches!(check_limits(&Limits { memory_mb: Some(1024), swap_mb: Some(0), ..Limits::default() }), Err(EngineError::Unsupported(_))));
        assert_eq!((processors(&Limits::default()), memory_mb(&Limits::default())), (DEFAULT_CPUS, DEFAULT_MEMORY_MB));
        assert_eq!(settings(NewVm::default()).unwrap().disk_gb, DEFAULT_DISK_GB);
        assert!(settings(NewVm { disk_gb: Some(0) }).is_err() && settings(NewVm { disk_gb: Some(MAX_DISK_GB + 1) }).is_err());
    }

    #[test]
    fn the_guests_own_paths_and_overlapping_folders_are_refused() {
        for bad in ["/etc", "/run", "/run/nvx", "/run/nvx/time/x", "/.nvx-agent", "/etc/resolv.conf", "/work=1", "/a\"b"] {
            assert!(target_problem(bad).is_some(), "{bad}");
        }
        for good in ["/work", "/workspace", "/etc/app", "/run/app", "/mnt/data"] {
            assert_eq!(target_problem(good), None, "{good}");
        }
        let share = |host: &str| Share { host: host.into(), target: "/w".into(), writable: false };
        assert!(overlap(&[share(r"C:\src"), share(r"C:\src\app")]).is_some());
        assert!(overlap(&[share(r"C:\src\"), share(r"c:\SRC")]).is_some());
        assert_eq!(overlap(&[share(r"C:\src"), share(r"C:\srcs")]), None);
    }

    #[test]
    fn commands_get_a_home_a_path_the_sandboxs_variables_and_the_proxy_when_it_has_hosts() {
        let mut s = container_sandbox();
        s.env = vec![super::super::EnvPair { key: "NODE_ENV".into(), value: "development".into() }];
        let off = base_env(&s, None);
        assert!(off.contains(&("HOME".into(), "/tmp".into())) && off.contains(&("NODE_ENV".into(), "development".into())));
        assert!(off.iter().any(|(k, v)| k == "PATH" && v.starts_with("/tmp/.local/bin:")));
        assert!(!off.iter().any(|(k, _)| k.ends_with("PROXY") || k.ends_with("proxy")), "no network, no proxy");
        let on = base_env(&s, Some(54321));
        assert!(on.contains(&("HTTPS_PROXY".into(), "http://10.0.0.1:54321".into())) && on.contains(&("https_proxy".into(), "http://10.0.0.1:54321".into())));
        assert!(on.contains(&("NO_PROXY".into(), "localhost,127.0.0.1,::1".into())));
        assert_eq!(hostname("Claude Shop!"), "claude-shop");
        assert!(image().starts_with("nvx/ubuntu:26.04.1@v0.1.0-dev."));
    }

    #[test]
    fn the_setup_says_what_is_missing() {
        let dir = crate::live::temp_dir("microvm-setup");
        let setup = setup(&dir);
        assert!(!setup.runtime.installed && !setup.ready);
        assert_eq!(setup.runtime.tag, release::TAG);
        assert!(setup.runtime.licenses.iter().any(|l| l.license == "GPL-2.0-only" && l.source.is_some()));
        assert!(refusal(&dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
