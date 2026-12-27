//! Quayside's own Kubernetes: k3s in a WSL distro of its own (`quayside-k3s`), so it works whichever
//! engine is selected, WSL Containers included (which can't run the privileged containers kind and
//! k3d need). WSL forwards the distro's ports to this PC, so the API server is on 127.0.0.1.
//!
//! Setting it up downloads a pinned Alpine root filesystem and k3s binary, checks each against its
//! SHA-256, and imports the distro into a folder you pick. While it runs, Quayside holds k3s's
//! process in its job object; stopping terminates the distro, and it stops with Quayside. Its
//! context, `quayside`, goes into your kubeconfig only when you say so.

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

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli, datadisk, docker,
        error::{EngineError, EngineResult},
        model::{EngineKind, Support},
        reset::ResetLevel,
        strings,
    },
    http::read_capped_with,
    security::{exe_name, http, sha256_hex},
    state::AppState,
};

pub const DISTRO: &str = "quayside-k3s";
pub const CONTEXT: &str = "quayside";
pub const K3S_VERSION: &str = "v1.37.4+k3s1";
pub const KUBECTL_VERSION: &str = "v1.37.4";
const ALPINE_VERSION: &str = "3.25.1";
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

pub fn k3s(arch: &str) -> Option<Pinned> {
    let (file, sha256) = match arch {
        "x86_64" => ("k3s", "ad6b0a993104a25431e33689048daa021c446e0dbe084da22ab3efe4cea65107"),
        "aarch64" => ("k3s-arm64", "01b36617b995c4f796072a711c52eb82631cb7340e0de07884b80ff6125118f0"),
        _ => return None,
    };
    Some(Pinned { url: format!("https://github.com/k3s-io/k3s/releases/download/{}/{file}", K3S_VERSION.replace('+', "%2B")), sha256 })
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
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {name}."), detail: Some(e.to_string()) };
    log(format!("Downloading {name}…"));
    let response = http()?.get(&pin.url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    /// The folder holding the distro's disk.
    pub location: Option<PathBuf>,
    pub port: u16,
    /// Add the `quayside` context to the kubeconfig when the cluster starts.
    pub add_context: bool,
    pub start_with_quayside: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { location: None, port: 6443, add_context: true, start_with_quayside: false }
    }
}

fn saved_path(data_dir: &Path) -> PathBuf {
    data_dir.join("kube-cluster.json")
}

pub fn saved(data_dir: &Path) -> Saved {
    crate::persist::load_json(&saved_path(data_dir)).unwrap_or_default()
}

fn save(data_dir: &Path, s: &Saved) -> EngineResult<()> {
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

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClusterStatus {
    #[serde(flatten)]
    pub support: Support,
    pub state: ClusterState,
    pub version: &'static str,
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
    /// The kubectl Quayside uses, and whether it's the copy Quayside downloaded.
    pub kubectl: Option<String>,
    pub kubectl_downloaded: bool,
    pub kubectl_version: &'static str,
    pub error: Option<String>,
}

#[derive(Default)]
struct Runtime {
    child: Option<tokio::process::Child>,
    starting: bool,
    error: Option<String>,
}

fn runtime() -> std::sync::MutexGuard<'static, Runtime> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RUNTIME.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn support() -> Support {
    if !cfg!(windows) {
        return Support::Unsupported { reason: "Quayside's own cluster runs in WSL, so it's on Windows only for now. kind, k3d and minikube work with Docker Engine and Podman.".into() };
    }
    if wsl_exe().is_none() {
        return Support::Unsupported { reason: "Quayside's own cluster runs in WSL, which isn't installed. Run wsl --install, then check again.".into() };
    }
    Support::Available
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

/// Whether WSL has the distro. An error means WSL couldn't be listed (it can take a while to wake),
/// which says nothing either way.
async fn registered(wsl: &Path) -> EngineResult<bool> {
    let out = cli::capture(wsl, &strings(&["--list", "--quiet"]), Duration::from_secs(15)).await?;
    // With no distros at all, WSL fails and prints a sentence, which holds no names.
    Ok(docker::parse_wsl_names(&out.stdout).iter().any(|name| name == DISTRO))
}

fn port_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

fn disk_of(location: &Path) -> Option<u64> {
    std::fs::metadata(location.join("ext4.vhdx")).ok().map(|m| m.len())
}

pub async fn status(data_dir: &Path) -> ClusterStatus {
    let s = saved(data_dir);
    let (kubectl, kubectl_downloaded) = match super::locate() {
        Some(p) => {
            let ours = p.starts_with(tools_dir(data_dir));
            (Some(p.display().to_string()), ours)
        }
        None => (None, false),
    };
    let mut status = ClusterStatus {
        support: support(),
        state: ClusterState::NotInstalled,
        version: K3S_VERSION,
        location: s.location.as_ref().map(|l| l.display().to_string()),
        default_location: data_dir.join("k3s").display().to_string(),
        disk_bytes: s.location.as_deref().and_then(disk_of),
        port: s.port,
        context: CONTEXT,
        in_kubeconfig: kubeconfig_path().and_then(|p| read_kubeconfig(&p).ok()).is_some_and(|t| has_context(&t)),
        add_context: s.add_context,
        start_with_quayside: s.start_with_quayside,
        kubectl,
        kubectl_downloaded,
        kubectl_version: KUBECTL_VERSION,
        error: None,
    };
    let Some(wsl) = wsl_exe().filter(|_| status.support == Support::Available) else { return status };
    match registered(&wsl).await {
        Ok(true) => {}
        Ok(false) => return status,
        Err(e) => {
            status.error = Some(format!("Couldn't list WSL's distros: {e}"));
            return status;
        }
    }
    let rt = runtime();
    status.error = rt.error.clone();
    status.state = if rt.starting {
        ClusterState::Starting
    } else if rt.child.is_some() && port_open(s.port) {
        ClusterState::Running
    } else if rt.error.is_some() {
        ClusterState::Failed
    } else {
        ClusterState::Stopped
    };
    status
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

pub async fn install(data_dir: &Path, location: &Path, add_context: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if let Support::Unsupported { reason } = support() {
        return Err(EngineError::Unsupported(reason));
    }
    let Some(_guard) = InstallGuard::acquire() else {
        return Err(EngineError::InvalidInput("Quayside is already setting up the cluster.".into()));
    };
    let wsl = wsl()?;
    let listed = registered(&wsl).await.map_err(|e| EngineError::Command { message: "Couldn't list WSL's distros, so Quayside didn't set up the cluster. Try again in a moment.".into(), detail: Some(e.to_string()) })?;
    if listed {
        return Err(EngineError::InvalidInput(format!("WSL already has a distro named {DISTRO}. Remove the cluster first, or start it.")));
    }
    if location.join("ext4.vhdx").exists() {
        return Err(EngineError::InvalidInput(format!("{} already holds a WSL disk. Choose an empty folder.", location.display())));
    }
    let (Some(rootfs_pin), Some(k3s_pin)) = (alpine(arch()), k3s(arch())) else {
        return Err(EngineError::Unsupported("Quayside has no k3s download for this processor.".into()));
    };
    let rootfs = fetch(&format!("Alpine Linux {ALPINE_VERSION}"), &rootfs_pin, token, log).await?;
    let binary = fetch(&format!("k3s {K3S_VERSION}"), &k3s_pin, token, log).await?;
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
        save(data_dir, &Saved { location: Some(location.to_path_buf()), port, add_context, ..saved(data_dir) })?;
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
    // A new cluster keeps its data on a disk of its own from the start; see `engine::datadisk`.
    log("Giving the cluster a data disk of its own…".into());
    let target = datadisk::Target { owner: datadisk::Owner::Kubernetes, distro: DISTRO.into(), base: location.to_path_buf() };
    if let Err(e) = datadisk::separate(&target, Cluster { data_dir: data_dir.to_path_buf() }, &mut *log).await {
        log(format!("Its data stays on the distro's own disk: {e}"));
    }
    start(data_dir, token, log).await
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

pub async fn start(data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let wsl = wsl()?;
    if !registered(&wsl).await? {
        return Err(EngineError::InvalidInput("Set up Quayside's cluster first.".into()));
    }
    let s = saved(data_dir);
    let had_child = {
        let mut rt = runtime();
        if rt.starting {
            return Err(EngineError::InvalidInput("The cluster is already starting.".into()));
        }
        if rt.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) && port_open(s.port) {
            return Ok(());
        }
        if port_open(s.port) {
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
    if s.add_context {
        match add_context(&wsl, s.port).await {
            Ok(()) => log(format!("kubectl reaches it as the {CONTEXT} context")),
            Err(e) => log(format!("Couldn't add the {CONTEXT} context to your kubeconfig: {e}")),
        }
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
    log(format!("Starting k3s {K3S_VERSION}…"));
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
        if port_open(s.port) && ready(wsl).await {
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
    let wsl = wsl()?;
    let _ = stop().await;
    if registered(&wsl).await? {
        let data_disk = datadisk::let_go(&wsl, DISTRO, "true").await?;
        cli::run(&wsl, &strings(&["--unregister", DISTRO]), ACTION_TIMEOUT).await?;
        if let Some(conf) = data_disk {
            let _ = std::fs::remove_file(&conf.vhdx);
        }
    }
    if let Some(path) = kubeconfig_path()
        && let Ok(text) = read_kubeconfig(&path)
        && has_context(&text)
    {
        crate::persist::write_atomic(&write_target(&path), without_context(&text)?.as_bytes())?;
    }
    let s = saved(data_dir);
    if let Some(dir) = &s.location {
        let _ = std::fs::remove_dir(dir);
    }
    save(data_dir, &Saved { location: None, ..s })?;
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

async fn add_context(wsl: &Path, port: u16) -> EngineResult<()> {
    let k3s_yaml = run_in(wsl, &["cat", "/etc/rancher/k3s/k3s.yaml"], QUERY_TIMEOUT).await?;
    let paths = kubeconfig_paths();
    let path = paths.first().cloned().ok_or_else(|| EngineError::Io("Couldn't find your home folder.".into()))?;
    let raw = read_raw(&path)?;
    let existing = raw.as_deref().map_or_else(|| Ok(String::new()), |bytes| decode(bytes, &path))?;
    // A file Quayside can't read might set it, so only a readable one without it counts.
    let current_elsewhere = paths[1..].iter().any(|p| read_kubeconfig(p).map_or(true, |t| sets_current(&t)));
    let next = with_context(&existing, &k3s_yaml, port, current_elsewhere)?;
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

/// Copies an image from the engine into the cluster's containerd, so pods can use it without a
/// registry (with `imagePullPolicy: IfNotPresent` or `Never`).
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
    let pin = kubectl(std::env::consts::OS, arch()).ok_or_else(|| EngineError::Unsupported("Quayside has no kubectl download for this PC.".into()))?;
    let bytes = fetch(&format!("kubectl {KUBECTL_VERSION}"), &pin, token, log).await?;
    let path = tools_dir(data_dir).join(exe_name("kubectl"));
    crate::dockertools::write_executable(&path, &bytes)?;
    log(format!("kubectl {KUBECTL_VERSION} verified and installed in {}", path.display()));
    Ok(path)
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
    Ok(status(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_install(state: State<'_, AppState>, location: String, add_context: bool, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let location = PathBuf::from(location.trim());
    if !location.is_absolute() {
        return Err(EngineError::InvalidInput("Choose a folder for the cluster's disk.".into()));
    }
    job(&state, &job_id, on_output, |token, mut log| async move { install(&data_dir, &location, add_context, &token, &mut log).await }).await?;
    Ok(status(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_start(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, |token, mut log| async move { start(&data_dir, &token, &mut log).await }).await?;
    Ok(status(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_stop(state: State<'_, AppState>) -> EngineResult<ClusterStatus> {
    stop().await?;
    Ok(status(&state.data_dir()).await)
}

/// `level` is left out by callers from before there were two; they meant `Everything`.
#[crate::telemetry::command]
pub async fn kube_cluster_reset(state: State<'_, AppState>, level: Option<ResetLevel>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let level = level.unwrap_or(ResetLevel::Everything);
    job(&state, &job_id, on_output, |token, mut log| async move { reset(&data_dir, level, &token, &mut log).await }).await?;
    Ok(status(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_remove(state: State<'_, AppState>) -> EngineResult<ClusterStatus> {
    remove(&state.data_dir()).await?;
    Ok(status(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_set(state: State<'_, AppState>, add_context: Option<bool>, start_with_quayside: Option<bool>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    let mut s = saved(&data_dir);
    s.add_context = add_context.unwrap_or(s.add_context);
    s.start_with_quayside = start_with_quayside.unwrap_or(s.start_with_quayside);
    save(&data_dir, &s)?;
    Ok(status(&data_dir).await)
}

#[crate::telemetry::command]
pub async fn kube_cluster_load_image(state: State<'_, AppState>, engine: EngineKind, image: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    job(&state, &job_id, on_output, |token, mut log| async move { load_image(&backend, &image, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn kubectl_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<ClusterStatus> {
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, |token, mut log| async move { install_kubectl(&data_dir, &token, &mut log).await.map(drop) }).await?;
    Ok(status(&state.data_dir()).await)
}

/// Starts the cluster in the background when Quayside starts, if asked to.
pub fn setup(data_dir: PathBuf) {
    super::set_tools_dir(tools_dir(&data_dir));
    let s = saved(&data_dir);
    if s.start_with_quayside && s.location.is_some() && support() == Support::Available {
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
        assert!(k3s("x86_64").unwrap().url.ends_with("/v1.37.4%2Bk3s1/k3s"));
        assert!(k3s("aarch64").unwrap().url.ends_with("/k3s-arm64"));
        assert!(alpine("x86_64").unwrap().url.ends_with("/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz"));
        assert_eq!(kubectl("windows", "x86_64").unwrap().url, "https://dl.k8s.io/release/v1.37.4/bin/windows/amd64/kubectl.exe");
        assert_eq!(kubectl("macos", "aarch64").unwrap().url, "https://dl.k8s.io/release/v1.37.4/bin/darwin/arm64/kubectl");
        assert!(kubectl("freebsd", "x86_64").is_none());
        assert!(k3s_config(16443).contains("https-listen-port: 16443\n"));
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
        let wsl = wsl().unwrap();
        if registered(&wsl).await.unwrap() {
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
            assert!(!registered(&wsl).await.unwrap());
            assert!(!status(&data).await.in_kubeconfig);
        }
    }
}
