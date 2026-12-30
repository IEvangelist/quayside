pub mod apple;
pub mod bake;
pub mod build;
pub mod builders;
pub mod buildkit_history;
pub mod cli;
pub mod compose;
pub mod compose_cache;
pub mod compose_merge;
pub mod datadisk;
pub mod debug;
pub mod disk;
pub mod docker;
pub mod error;
pub mod files;
pub mod gpus;
pub mod hosts;
pub mod images;
pub mod install;
pub mod logs;
pub mod mirrors;
pub mod model;
pub mod networks;
pub mod ops;
pub mod origin;
pub mod packages;
pub mod parse;
mod podman;
pub mod proxy;
pub mod registry;
pub mod remote;
pub mod resources;
pub mod reset;
pub mod shared;
pub mod location;
pub mod versions;
pub mod volumes;
pub mod windows;
pub mod wsl;
mod wslc;

pub(crate) use podman::{NATIVE as PODMAN_NATIVE, machines as podman_machines};
pub(crate) use wslc::containers as docker_style_containers;
pub(crate) use wslc::note_renamed;
pub(crate) use wslc::remember_renames;
pub(crate) use wslc::restart_fallback_here;

use std::{collections::HashMap, path::PathBuf, time::Duration};

use serde_json::Value;

use self::{
    cli::operand,
    error::{EngineError, EngineResult},
    model::*,
};

pub const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(120);
/// A pull Quayside waits on (rather than streams as a job); large images take a while.
pub const PULL_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// A detected, runnable engine. Engine-specific knowledge lives in the `wslc`, `docker` and
/// `podman` modules; this type only routes to them.
#[derive(Clone, Debug)]
pub struct Backend {
    pub kind: EngineKind,
    pub exe: PathBuf,
    /// Arguments placed before every engine command, e.g. `-d Ubuntu --exec docker` when the
    /// Docker CLI lives inside a WSL distro and is reached through `wsl.exe`.
    pub prefix: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Kill,
    Pause,
    Unpause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectType {
    Container,
    Image,
    Volume,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PruneTarget {
    Containers,
    DanglingImages,
    UnusedImages,
    Volumes,
    Networks,
    BuildCache,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSpec {
    pub image: String,
    pub name: Option<String>,
    #[serde(default)]
    pub ports: Vec<PortSpec>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub volumes: Vec<VolumeSpec>,
    pub command: Option<String>,
    pub restart: Option<String>,
    pub cpus: Option<f64>,
    pub memory_bytes: Option<u64>,
    /// Memory and swap together (`--memory-swap`); the same as `memory_bytes` means no swap.
    #[serde(default)]
    pub memory_swap_bytes: Option<u64>,
    /// The most processes the container may run (`--pids-limit`).
    #[serde(default)]
    pub pids_limit: Option<u32>,
    /// Variables passed by name only (`--env NAME`): the engine's CLI reads each value from its own
    /// environment, so a secret never appears in an argument (`sandbox::keys`).
    #[serde(skip)]
    pub env_from_host: Vec<String>,
    #[serde(default)]
    pub labels: Vec<EnvVar>,
    pub network: Option<String>,
    pub user: Option<String>,
    pub workdir: Option<String>,
    /// Replaces the image's entrypoint executable.
    #[serde(default)]
    pub entrypoint: Option<String>,
    /// The command as separate arguments; used instead of `command` when set.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Extra names the container answers to on its network.
    #[serde(default)]
    pub network_aliases: Vec<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub health: Option<HealthSpec>,
    #[serde(default)]
    pub tmpfs: Vec<String>,
    /// `host:address` entries. WSL Containers has no `--add-host`, so there they're kept in a
    /// label and written to the hosts file after each start (`engine::hosts`).
    #[serde(default)]
    pub extra_hosts: Vec<(String, String)>,
    #[serde(default)]
    pub dns: Vec<String>,
    #[serde(default)]
    pub dns_search: Vec<String>,
    #[serde(default)]
    pub dns_options: Vec<String>,
    #[serde(default)]
    pub cap_add: Vec<String>,
    #[serde(default)]
    pub cap_drop: Vec<String>,
    #[serde(default)]
    pub init: bool,
    #[serde(default)]
    pub privileged: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub security_opt: Vec<String>,
    #[serde(default)]
    pub sysctls: Vec<(String, String)>,
    #[serde(default)]
    pub devices: Vec<String>,
    /// `(name, soft, hard)`.
    #[serde(default)]
    pub ulimits: Vec<(String, i64, i64)>,
    #[serde(default)]
    pub stop_signal: Option<String>,
    #[serde(default)]
    pub stop_timeout: Option<u64>,
    #[serde(default)]
    pub shm_size: Option<String>,
    #[serde(default)]
    pub domainname: Option<String>,
    /// None, every GPU, a count, or the GPUs named (`engine::gpus`).
    #[serde(default)]
    pub gpus: gpus::Gpus,
    /// How the GPUs reach the container; unset is the engine's usual way.
    #[serde(default)]
    pub gpu_driver: Option<gpus::GpuDriver>,
    /// `os/arch`, as `platform:` writes it.
    #[serde(default)]
    pub platform: Option<String>,
    /// The OCI runtime, such as runsc for gVisor. Unset uses the engine's default.
    #[serde(default)]
    pub runtime: Option<String>,
    /// A terminal for the container's process (`--tty`), as `run -it` gives a shell.
    #[serde(default)]
    pub tty: bool,
    /// Keeps the process's input open (`--interactive`).
    #[serde(default)]
    pub interactive: bool,
    /// The Podman pod the container joins (`--pod`); its ports and network are the pod's.
    #[serde(default)]
    pub pod: Option<String>,
    /// Podman secrets the container gets, as files or environment variables (`--secret`).
    #[serde(default)]
    pub secrets: Vec<crate::podman::secrets::SecretMount>,
    /// How a Windows container is isolated (`--isolation`): unset uses the engine's default,
    /// process isolation (`engine::windows`).
    #[serde(default)]
    pub isolation: Option<Isolation>,
}

/// How a Windows container runs: `process` shares this PC's kernel, so the image has to be built
/// for this PC's Windows; `hyperv` gives it a small VM with the image's own kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Isolation {
    Process,
    Hyperv,
}

impl Isolation {
    pub fn as_str(self) -> &'static str {
        match self {
            Isolation::Process => "process",
            Isolation::Hyperv => "hyperv",
        }
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSpec {
    #[serde(default)]
    pub disable: bool,
    pub command: Option<String>,
    pub interval: Option<String>,
    pub timeout: Option<String>,
    pub retries: Option<u32>,
    pub start_period: Option<String>,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortSpec {
    #[serde(default)]
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSpec {
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub read_only: bool,
}

/// Splits a command line into arguments, honoring single and double quotes.
pub fn split_command(input: &str) -> EngineResult<Vec<String>> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in input.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, c) => {
                current.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(EngineError::InvalidInput("The command has an unclosed quote.".into()));
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

/// Converts `C:\data\app` to `/mnt/c/data/app` for engines that run inside a WSL distro.
pub(crate) fn wsl_path(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), path[2..].replace('\\', "/"))
    } else {
        path.to_string()
    }
}

/// `wsl_path` for an engine in `distro`, which also understands that distro's own files as
/// Windows shows them (`\\wsl.localhost\<distro>\home\me` → `/home/me`). Other network paths
/// can't be reached from inside the distro, so they're refused rather than passed on broken.
pub(crate) fn wsl_path_in(path: &str, distro: &str) -> EngineResult<String> {
    let path = path.strip_prefix(r"\\?\UNC\").map(|rest| format!(r"\\{rest}")).or_else(|| path.strip_prefix(r"\\?\").map(str::to_string)).unwrap_or_else(|| path.to_string());
    let Some(unc) = path.strip_prefix(r"\\").or_else(|| path.strip_prefix("//")) else { return Ok(wsl_path(&path)) };
    let mut parts = unc.splitn(3, ['\\', '/']);
    let (host, name, rest) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")) {
        return Err(EngineError::InvalidInput(format!("Docker Engine in WSL can't reach network paths like “{path}”. Choose a folder on this PC's drives or in {distro}.")));
    }
    if !name.eq_ignore_ascii_case(distro) {
        return Err(EngineError::InvalidInput(format!("“{path}” is in the {name} WSL distro, but Docker Engine runs in {distro}. Choose a folder on this PC's drives or in {distro}.")));
    }
    Ok(format!("/{}", rest.replace('\\', "/").trim_end_matches('/')))
}

/// The reverse of `wsl_path`: `/mnt/c/data/app` → `C:\data\app`. Paths inside the distro stay as
/// they are.
pub(crate) fn windows_path(path: &str) -> String {
    let Some(rest) = path.strip_prefix("/mnt/") else { return path.to_string() };
    let mut chars = rest.chars();
    match (chars.next(), chars.as_str()) {
        (Some(drive), tail) if drive.is_ascii_alphabetic() && (tail.is_empty() || tail.starts_with('/')) => {
            format!("{}:\\{}", drive.to_ascii_uppercase(), tail.trim_start_matches('/').replace('/', "\\"))
        }
        _ => path.to_string(),
    }
}

/// Drops a network path from a container's compose labels. Every reader of these fields opens
/// them on this computer, and opening `\\host\share\…` makes Windows sign in to that host with
/// the user's credentials; a label is whatever the image or the engine's host wrote.
fn local_compose_paths(c: &mut Container) {
    c.compose_dir = c.compose_dir.take().filter(|d| crate::mounts::may_touch(d));
    c.compose_file = c.compose_file.take().filter(|files| parse::compose_files(files).iter().all(|f| crate::mounts::may_touch(f)));
}

pub struct Detection {
    pub kind: EngineKind,
    pub exe: Option<PathBuf>,
    pub prefix: Vec<String>,
    pub state: EngineState,
    /// What this particular installation can't do, found while detecting it (for example, limits
    /// on a rootless Podman machine). These override the engine's usual capabilities.
    pub notes: Vec<Capability>,
}

impl Detection {
    pub fn info(&self) -> EngineInfo {
        let mut capabilities = capabilities(self.kind);
        capabilities.push(crate::saver::capability(self.backend().as_ref(), self.kind));
        for note in &self.notes {
            capabilities.retain(|c| c.feature != note.feature);
            capabilities.push(note.clone());
        }
        EngineInfo {
            kind: self.kind,
            display_name: self.kind.display_name(),
            state: self.state.clone(),
            executable: self.exe.as_ref().map(|p| {
                // In a Flatpak, the host's program rather than the script that runs it there.
                let mut shown = crate::flatpak::for_host(p).display().to_string();
                for arg in &self.prefix {
                    shown.push(' ');
                    shown.push_str(arg);
                }
                shown
            }),
            capabilities,
            blocker: None,
        }
    }

    pub fn backend(&self) -> Option<Backend> {
        self.exe.clone().map(|exe| Backend { kind: self.kind, exe, prefix: self.prefix.clone() })
    }
}

pub async fn detect(kind: EngineKind) -> Detection {
    crate::telemetry::step("engine.detect", kind.display_name(), detect_engine(kind)).await
}

async fn detect_engine(kind: EngineKind) -> Detection {
    match kind {
        EngineKind::Wslc => wslc::detect().await,
        EngineKind::Docker => docker::detect().await,
        EngineKind::Podman => podman::detect().await,
        EngineKind::Apple => apple::detect().await,
        EngineKind::WindowsContainers => windows::detect().await,
    }
}

/// The engines this OS can run that Quayside shows now: Windows containers only while their Labs
/// flag is on.
pub fn shown_here() -> impl Iterator<Item = EngineKind> {
    EngineKind::HERE.iter().copied().filter(|kind| *kind != EngineKind::WindowsContainers || windows::listed())
}

/// Detects every engine this OS can run, at once. Apple's is looked for only on Macs with Apple
/// silicon: elsewhere a `container` program is something else. Windows containers are looked for
/// only while their Labs flag is on.
pub async fn detect_here() -> Vec<Detection> {
    let apple = async { if EngineKind::HERE.contains(&EngineKind::Apple) { Some(detect(EngineKind::Apple).await) } else { None } };
    let windows =
        async { if shown_here().any(|kind| kind == EngineKind::WindowsContainers) { Some(detect(EngineKind::WindowsContainers).await) } else { None } };
    let (wslc, docker, podman, apple, windows) = tokio::join!(detect(EngineKind::Wslc), detect(EngineKind::Docker), detect(EngineKind::Podman), apple, windows);
    [wslc, docker, podman].into_iter().chain(apple).chain(windows).filter(|d| EngineKind::HERE.contains(&d.kind)).collect()
}

/// The engines `detect_here` looks for, in the order it lists them.
pub fn looked_for_here() -> Vec<EngineKind> {
    let windows = shown_here().any(|kind| kind == EngineKind::WindowsContainers);
    [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::Apple]
        .into_iter()
        .filter(|kind| EngineKind::HERE.contains(kind))
        .chain(windows.then_some(EngineKind::WindowsContainers))
        .collect()
}

/// The oldest version of each engine Quayside supports.
pub fn minimum_version(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::Wslc => wslc::MINIMUM_VERSION,
        EngineKind::Docker => docker::MINIMUM_VERSION,
        EngineKind::Podman => podman::MINIMUM_VERSION,
        EngineKind::Apple => apple::MINIMUM_VERSION,
        EngineKind::WindowsContainers => windows::MINIMUM_VERSION,
    }
}

pub fn capabilities(kind: EngineKind) -> Vec<Capability> {
    let pause = match kind {
        EngineKind::Wslc => {
            Support::Unsupported { reason: "WSL Containers can't pause containers. Stop the container instead, or switch to Docker Engine or Podman.".into() }
        }
        EngineKind::Apple => Support::Unsupported { reason: "Apple containers can't pause. Stop the container instead.".into() },
        EngineKind::Docker | EngineKind::Podman => Support::Available,
        // Set with the rest of what Windows containers can't do, below.
        EngineKind::WindowsContainers => Support::Available,
    };
    let mut capabilities = vec![
        Capability { feature: "containers.pause", support: pause },
        Capability { feature: "images.history", support: images::history_support(kind) },
        Capability { feature: "containers.update", support: update_support(kind) },
        Capability { feature: "containers.limits", support: Support::Available },
        Capability { feature: "builds.secrets", support: build::secrets_support(kind) },
        Capability { feature: "builds.platforms", support: build::platforms_support(kind) },
        Capability { feature: "builds.cache", support: builders::cache_support(kind) },
        Capability { feature: "builds.builders", support: builders::manage_support(kind) },
        Capability { feature: "builds.bake", support: bake::bake_support(kind) },
        Capability { feature: "builds.history", support: buildkit_history::history_support(kind) },
        Capability { feature: "builds.cache.local", support: build::cache_kind_support(kind, build::CacheKind::Local) },
        Capability { feature: "builds.cache.registry", support: build::cache_kind_support(kind, build::CacheKind::Registry) },
        Capability { feature: "builds.cache.inline", support: build::cache_kind_support(kind, build::CacheKind::Inline) },
        Capability { feature: "containers.debug.toolbox", support: debug::toolbox_support(kind) },
        Capability { feature: "containers.debug.copy", support: debug::copy_support(kind) },
    ];
    capabilities.extend(networks::create_support(kind));
    capabilities.extend(ops::capabilities(kind));
    capabilities.push(Capability { feature: crate::netdiag::doctor::SOURCE_CAPABILITY, support: crate::netdiag::doctor::source_support(kind) });
    capabilities.extend(crate::podman::capabilities(kind));
    capabilities.push(Capability { feature: "devices.usb", support: usb_support(kind) });
    if kind == EngineKind::WindowsContainers {
        for c in &mut capabilities {
            if let Some(reason) = windows::unsupported(c.feature) {
                c.support = Support::Unsupported { reason: reason.into() };
            }
        }
    }
    capabilities
}

/// Whether containers can have this computer's USB and serial devices (`usb`).
pub fn usb_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Wslc => Support::Unsupported { reason: crate::usb::WSLC_REASON.into() },
        EngineKind::Apple => Support::Unsupported { reason: crate::usb::APPLE_REASON.into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: crate::usb::WINDOWS_REASON.into() },
        _ if cfg!(target_os = "macos") => Support::Unsupported { reason: crate::usb::MAC_REASON.into() },
        EngineKind::Docker | EngineKind::Podman => Support::Available,
    }
}

/// Whether restart policies can change on a live container. Elsewhere Quayside recreates it.
/// Podman 5.1 added `update --restart`; older machines get a note from detection.
pub fn update_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Podman | EngineKind::WindowsContainers => Support::Available,
        EngineKind::Wslc => {
            Support::Unsupported { reason: "WSL Containers can't change a container in place, so Quayside recreates it with the new settings.".into() }
        }
        EngineKind::Apple => Support::Unsupported { reason: "Apple containers can't change a container in place, so Quayside recreates it with the new settings.".into() },
    }
}

/// WSL Containers, Docker Engine, Apple's containers (through Quayside's `docker` CLI) and Docker's
/// Windows engine share Docker's CLI shape and Go-template JSON output.
fn docker_style(kind: EngineKind) -> bool {
    matches!(kind, EngineKind::Wslc | EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers)
}

/// An absolute path inside a Windows container: `C:\data`, `c:/data`, or a named pipe such as
/// `\\.\pipe\docker_engine`, which Windows containers can mount too.
pub(crate) fn windows_container_path(path: &str) -> bool {
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') && !path[2..].contains(':');
    let pipe = path.len() > 9 && (path.starts_with(r"\\.\pipe\") || path.starts_with("//./pipe/")) && !path.contains(':');
    (drive || pipe) && !path.chars().any(|c| c.is_control() || c == ',')
}

/// What Windows containers can't take from a run spec, said before the engine is asked.
fn windows_options(spec: &RunSpec) -> EngineResult<()> {
    let refuse = |what: &str| Err(EngineError::Unsupported(format!("Windows containers can't {what}.")));
    if spec.init {
        return refuse("run an init process (init: true)");
    }
    if spec.privileged {
        return refuse("run privileged");
    }
    if spec.read_only {
        return refuse("have a read-only root filesystem");
    }
    if !spec.cap_add.is_empty() || !spec.cap_drop.is_empty() {
        return refuse("add or drop Linux capabilities");
    }
    if !spec.sysctls.is_empty() {
        return refuse("set Linux kernel parameters (sysctls)");
    }
    if !spec.ulimits.is_empty() {
        return refuse("set ulimits");
    }
    if spec.shm_size.is_some() {
        return refuse("set the size of /dev/shm");
    }
    if spec.security_opt.iter().any(|o| !o.starts_with("credentialspec=")) {
        return refuse("take security options other than credentialspec, for a group managed service account");
    }
    if spec.devices.iter().any(|d| !d.starts_with("class/") && !d.starts_with("class://")) {
        return refuse("take Linux devices. Pass a device class instead, such as class/5B45201D-F2F2-4F3B-85BB-30FF1F953599 for the GPU");
    }
    if spec.gpus.any() && spec.isolation == Some(Isolation::Hyperv) {
        return refuse("reach the GPU with Hyper-V isolation. Choose process isolation");
    }
    Ok(())
}

/// What removing every unused image may delete when some are pinned: the references (`repo:tag`)
/// of each named image no container uses and no pin covers, and, for the message, the pinned
/// references kept. Untagged images are left to `image prune`.
fn unpinned_unused(images: &[Image], containers: &[Container]) -> (Vec<String>, Vec<String>) {
    let named = |s: &Option<String>| s.clone().filter(|v| !v.is_empty() && v != "<none>");
    let reference = |i: &Image| named(&i.repository).map(|r| named(&i.tag).map_or_else(|| r.clone(), |t| format!("{r}:{t}")));
    let (mut removable, mut kept) = (Vec::new(), Vec::new());
    let mut ids: Vec<&str> = images.iter().map(|i| i.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let rows: Vec<&Image> = images.iter().filter(|i| i.id == id).collect();
        let refs: Vec<String> = rows.iter().filter_map(|i| reference(i)).collect();
        if refs.is_empty() {
            continue;
        }
        let used = containers.iter().any(|c| refs.iter().any(|r| disk::uses_image(&c.image, Some(r), id)));
        if used {
            continue;
        }
        if rows.iter().any(|i| i.pin.is_some()) {
            kept.extend(refs);
        } else {
            removable.extend(refs);
        }
    }
    (removable, kept)
}

/// Images with no tag at all (every row of the ID untagged), split into the IDs a prune may remove
/// and how many are held for roll back.
fn untagged_unheld(images: &[Image]) -> (Vec<String>, usize) {
    let mut ids: Vec<&str> = images.iter().map(|i| i.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    let (mut removable, mut kept) = (Vec::new(), 0);
    for id in ids {
        let rows: Vec<&Image> = images.iter().filter(|i| i.id == id).collect();
        if rows.iter().any(|i| i.tag.is_some()) {
            continue;
        }
        if rows.iter().any(|i| i.held.is_some()) {
            kept += 1;
        } else {
            removable.push(id.to_string());
        }
    }
    (removable, kept)
}

/// Whether an event changes what Quayside lists. Healthchecks alone emit three exec events per
/// probe, and file browsing emits archive events; refreshing on those re-lists everything every
/// few seconds for nothing.
fn changes_state(action: &str) -> bool {
    let verb = action.split([':', ' ']).next().unwrap_or_default();
    !(verb.starts_with("exec")
        || matches!(verb, "attach" | "detach" | "resize" | "top" | "archive-path" | "extract-to-dir" | "copy" | "export" | "mount" | "unmount" | "save"))
}

impl Backend {
    /// The full argument list for an engine command, including any launcher prefix. Commands that
    /// run on a remote engine's host over SSH have each word quoted for its shell (`engine::remote`).
    pub fn argv(&self, args: Vec<String>) -> Vec<String> {
        if remote::over_ssh(self) {
            return remote::ssh_argv(&self.prefix, args);
        }
        self.prefix.iter().cloned().chain(args).collect()
    }

    /// Where the engine runs: on this computer, or on another one Quayside reaches over SSH
    /// (`engine::remote`). It's read from how the backend reaches the engine.
    pub fn location(&self) -> remote::Location {
        remote::location_of(&self.prefix)
    }

    /// The remote engine this backend reaches, if it reaches one.
    pub fn remote(&self) -> Option<remote::RemoteRef> {
        match self.location() {
            remote::Location::Remote(place) => Some(place),
            remote::Location::Here => None,
        }
    }

    pub(crate) async fn run(&self, args: Vec<String>, timeout: Duration) -> EngineResult<String> {
        cli::run(&self.exe, &self.argv(args), timeout).await
    }

    /// `run` with `input` on the command's stdin, for content that mustn't appear in its arguments.
    pub(crate) async fn run_input(&self, args: Vec<String>, input: &[u8], timeout: Duration) -> EngineResult<String> {
        cli::run_with_input(&self.exe, &self.argv(args), input, timeout).await
    }

    /// Whether commands run inside a WSL distro, where Windows paths need translating. A prefix
    /// can also just pick a Docker context or host.
    pub fn in_wsl(&self) -> bool {
        wsl::distro_of(&self.prefix).is_some()
    }

    /// A path on this PC as the engine reaches it: translated when the engine runs in a WSL distro.
    /// An engine whose commands run on another computer can't reach it at all.
    pub(crate) fn engine_path(&self, path: String) -> EngineResult<String> {
        if remote::over_ssh(self) {
            return Err(remote::local_files_refusal(self));
        }
        match wsl::distro_of(&self.prefix) {
            Some(distro) => wsl_path_in(&path, distro),
            None => Ok(path),
        }
    }

    /// The engine's containers. Callers who ask at once, or within two seconds of a list arriving,
    /// share one list, until something changes the engine (`shared`).
    pub async fn containers(&self) -> EngineResult<Vec<Container>> {
        Ok(self.containers_in_pods().await?.0)
    }

    /// The containers as they are now, from a list that starts after this call. For a caller that
    /// changed the engine in a way Quayside doesn't see, or uses the list to wake the engine.
    pub async fn fresh_containers(&self) -> EngineResult<Vec<Container>> {
        Ok(shared::containers(self, true, self.list_containers()).await?.0)
    }

    /// The containers, and the Podman pod each one is in by container ID, from the one listing:
    /// `podman ps` names a container's pod, so there's no call per pod or per container.
    pub async fn containers_in_pods(&self) -> EngineResult<(Vec<Container>, HashMap<String, PodOf>)> {
        shared::containers(self, false, self.list_containers()).await
    }

    async fn list_containers(&self) -> EngineResult<shared::Listing> {
        let out = self.run(self.args_list(ObjectType::Container), QUERY_TIMEOUT).await?;
        let (mut list, pods) = listed_containers(self.kind, &out);
        if self.kind == EngineKind::Wslc {
            gpus::note_wslc_list(&out);
            wslc::forget_gone(&list);
            let stale = wslc::stale_names(&list);
            if !stale.is_empty() {
                let mut args = strings(&["inspect", "--type", "container", "--format", "json"]);
                args.extend(stale);
                if let Ok(out) = self.run(args, QUERY_TIMEOUT).await {
                    for (id, name) in wslc::inspected_names(&out) {
                        if let Some(c) = list.iter_mut().find(|c| c.id.starts_with(&id) || id.starts_with(&c.id)) {
                            c.name = name;
                        }
                    }
                }
            }
        }
        if self.in_wsl() {
            // Compose inside a WSL distro labels its files with `/mnt/<drive>` paths, and so does
            // VS Code when it runs in the distro.
            for c in &mut list {
                c.compose_dir = c.compose_dir.as_deref().map(windows_path);
                c.compose_file =
                    c.compose_file.as_deref().map(|files| parse::compose_files(files).iter().map(|f| windows_path(f)).collect::<Vec<_>>().join(","));
                if let Some(dev) = &mut c.devcontainer {
                    dev.folder = windows_path(&dev.folder);
                    dev.config = dev.config.as_deref().map(windows_path);
                }
            }
        }
        for c in &mut list {
            local_compose_paths(c);
        }
        Ok((list, pods))
    }

    /// A path the engine reported, as Windows sees it.
    pub fn host_path_of(&self, path: &str) -> String {
        if !self.in_wsl() { path.to_string() } else { windows_path(path) }
    }

    pub async fn images(&self) -> EngineResult<Vec<Image>> {
        let out = self.run(self.args_list(ObjectType::Image), QUERY_TIMEOUT).await?;
        let mut images = if docker_style(self.kind) { wslc::images(&out) } else { podman::images(&out) };
        let holds = crate::pins::holds();
        for image in &mut images {
            image.held = crate::pins::full_id(&image.id).and_then(|id| holds.get(&id).cloned());
            image.pin = image.repository.as_deref().and_then(crate::pins::owner).or(image.held.as_ref().map(|_| crate::pins::PinOwner::Rollback));
        }
        Ok(images)
    }

    /// Volumes, without the hidden ones that hold save points (`crate::savepoints`).
    pub async fn volumes(&self) -> EngineResult<Vec<Volume>> {
        Ok(self.all_volumes().await?.into_iter().filter(|v| !crate::savepoints::is_save_point(&v.name)).collect())
    }

    /// Every volume, save points included.
    pub async fn all_volumes(&self) -> EngineResult<Vec<Volume>> {
        let out = self.run(self.args_list(ObjectType::Volume), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::volumes(&out) } else { podman::volumes(&out) })
    }

    pub async fn networks(&self) -> EngineResult<Vec<Network>> {
        let out = self.run(self.args_list(ObjectType::Network), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::networks(&out) } else { podman::networks(&out) })
    }

    pub async fn stats(&self) -> EngineResult<Vec<ContainerStats>> {
        let args = match self.kind {
            EngineKind::Wslc => strings(&["stats", "--no-trunc", "--format", "json"]),
            EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers => {
                strings(&["stats", "--no-stream", "--no-trunc", "--format", "{{json .}}"])
            }
            EngineKind::Podman => strings(&["stats", "--no-stream", "--format", "json"]),
        };
        let out = self.run(args, QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::stats(&out) } else { podman::stats(&out) })
    }

    /// `stats` for one running container, for something that samples it on its own.
    pub async fn stats_of(&self, container: &str) -> EngineResult<Option<ContainerStats>> {
        let name = operand(container, "container")?;
        let mut args = match self.kind {
            EngineKind::Wslc => return Ok(self.stats().await?.into_iter().find(|s| s.name == name)),
            EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers => {
                strings(&["stats", "--no-stream", "--no-trunc", "--format", "{{json .}}"])
            }
            EngineKind::Podman => strings(&["stats", "--no-stream", "--format", "json"]),
        };
        args.push(name);
        let out = self.run(args, QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::stats(&out) } else { podman::stats(&out) }.into_iter().next())
    }

    pub async fn inspect(&self, object: ObjectType, id: &str) -> EngineResult<Value> {
        let id = operand(id, "name or ID")?;
        let args = if docker_style(self.kind) {
            vec!["inspect".into(), "--type".into(), object_name(object).into(), id]
        } else {
            vec![object_name(object).into(), "inspect".into(), id]
        };
        let out = self.run(args, QUERY_TIMEOUT).await?;
        let value: Value = serde_json::from_str(out.trim())
            .map_err(|e| EngineError::Command { message: "The engine returned unreadable details.".into(), detail: Some(e.to_string()) })?;
        Ok(match value {
            Value::Array(mut items) if items.len() == 1 => items.remove(0),
            other => other,
        })
    }

    pub async fn container_action(&self, id: &str, action: ContainerAction) -> EngineResult<()> {
        let id = operand(id, "container")?;
        // A restart starts the container too, stopped or running.
        if matches!(action, ContainerAction::Start | ContainerAction::Restart) {
            crate::org::signed::before_start_container(self, &id).await?;
        }
        let verb = match action {
            ContainerAction::Start => "start",
            ContainerAction::Stop => "stop",
            ContainerAction::Restart => "restart",
            ContainerAction::Kill => "kill",
            ContainerAction::Pause | ContainerAction::Unpause => {
                if let Support::Unsupported { reason } = &capabilities(self.kind)[0].support {
                    return Err(EngineError::Unsupported(reason.clone()));
                }
                if action == ContainerAction::Pause { "pause" } else { "unpause" }
            }
        };
        self.run(vec![verb.into(), id.clone()], ACTION_TIMEOUT).await?;
        if matches!(action, ContainerAction::Start | ContainerAction::Restart) {
            hosts::write_soon(self, &id);
        }
        Ok(())
    }

    /// Removes an object. An image whose repository is pinned is refused (see `crate::pins`).
    pub async fn remove(&self, object: ObjectType, id: &str, force: bool) -> EngineResult<()> {
        let id = operand(id, "name or ID")?;
        if object == ObjectType::Image {
            self.refuse_pinned(&id).await?;
        }
        let wslc = self.kind == EngineKind::Wslc;
        let mut args: Vec<String> = match object {
            ObjectType::Container => strings(&[if wslc { "remove" } else { "rm" }]),
            ObjectType::Image => strings(&["rmi"]),
            ObjectType::Volume => strings(&["volume", if wslc { "remove" } else { "rm" }]),
            ObjectType::Network => strings(&["network", if wslc { "remove" } else { "rm" }]),
        };
        if force && object == ObjectType::Container {
            args.push("--force".into());
        }
        args.push(id);
        self.run(args, ACTION_TIMEOUT).await.map(drop)
    }

    /// Removes a container, running or not, with the anonymous volumes it made, as
    /// `docker compose down -v` does. Its named volumes stay.
    pub async fn remove_with_volumes(&self, id: &str) -> EngineResult<()> {
        let id = operand(id, "name or ID")?;
        let remove = if self.kind == EngineKind::Wslc { "remove" } else { "rm" };
        self.run(vec![remove.into(), "--force".into(), "--volumes".into(), id], ACTION_TIMEOUT).await.map(drop)
    }

    /// Fails when removing the image `target` names would delete a pinned image: a reference in a
    /// pinned repository, or an ID whose image carries one.
    async fn refuse_pinned(&self, target: &str) -> EngineResult<()> {
        if let Some(owner) = crate::pins::owner(target) {
            return Err(EngineError::InvalidInput(crate::pins::refusal(target, owner)));
        }
        let bare = target.trim_start_matches("sha256:");
        if bare.is_empty() || !bare.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(());
        }
        let images = self.images().await?;
        match images.iter().find(|i| i.pin.is_some() && i.id.trim_start_matches("sha256:").starts_with(bare)) {
            Some(Image { held: Some(hold), pin: Some(crate::pins::PinOwner::Rollback), .. }) => {
                Err(EngineError::InvalidInput(crate::pins::refusal(&hold.reference, crate::pins::PinOwner::Rollback)))
            }
            Some(Image { repository: Some(repository), pin: Some(owner), .. }) => Err(EngineError::InvalidInput(crate::pins::refusal(repository, *owner))),
            _ => Ok(()),
        }
    }

    /// Drops one name of an image that has another, without the pin check: the image itself stays.
    pub async fn untag(&self, reference: &str) -> EngineResult<()> {
        let reference = operand(reference, "image reference")?;
        self.run(vec!["rmi".into(), reference], ACTION_TIMEOUT).await.map(drop)
    }

    /// Builds `run --detach` arguments from a validated spec.
    pub fn args_run(&self, spec: &RunSpec) -> EngineResult<Vec<String>> {
        self.args_spec(spec, true)
    }

    /// Builds `run --detach` (start) or `create` arguments from a validated spec.
    pub fn args_spec(&self, spec: &RunSpec, start: bool) -> EngineResult<Vec<String>> {
        let mut args = if start { strings(&["run", "--detach"]) } else { strings(&["create"]) };
        if let Some(name) = spec.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            let name = operand(name, "container name")?;
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
                return Err(EngineError::InvalidInput("Container names can use letters, numbers, _ . and - only.".into()));
            }
            args.extend(["--name".into(), name]);
        }
        for port in &spec.ports {
            let protocol = match port.protocol.as_str() {
                "tcp" | "udp" => port.protocol.as_str(),
                _ => return Err(EngineError::InvalidInput("Ports use tcp or udp.".into())),
            };
            if port.container_port == 0 || port.host_port == Some(0) {
                return Err(EngineError::InvalidInput("Port numbers run from 1 to 65535.".into()));
            }
            let mapping = match (port.host_ip.as_deref().map(str::trim).filter(|ip| !ip.is_empty()), port.host_port) {
                (Some(ip), host) => {
                    if !ip.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
                        return Err(EngineError::InvalidInput(format!("“{ip}” isn't an IP address.")));
                    }
                    let ip = if ip.contains(':') { format!("[{ip}]") } else { ip.to_string() };
                    format!("{ip}:{}:{}/{protocol}", host.map(|h| h.to_string()).unwrap_or_default(), port.container_port)
                }
                (None, Some(host)) => format!("{host}:{}/{protocol}", port.container_port),
                (None, None) => format!("{}/{protocol}", port.container_port),
            };
            args.extend(["--publish".into(), mapping]);
        }
        for var in &spec.env {
            let key = var.key.trim();
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(EngineError::InvalidInput(format!("“{key}” isn't a valid variable name.")));
            }
            if var.value.chars().any(|c| c == '\n' || c == '\0') {
                return Err(EngineError::InvalidInput(format!("The value for {key} can't contain line breaks.")));
            }
            args.extend(["--env".into(), format!("{key}={}", var.value)]);
        }
        for name in &spec.env_from_host {
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(EngineError::InvalidInput(format!("“{name}” isn't a valid variable name.")));
            }
            args.extend(["--env".into(), name.clone()]);
        }
        let windows = self.kind == EngineKind::WindowsContainers;
        for volume in &spec.volumes {
            let target = volume.target.trim();
            if windows && !windows_container_path(target) {
                return Err(EngineError::InvalidInput(format!("“{target}” must be an absolute path inside the container, like C:\\data.")));
            }
            if !windows && (!target.starts_with('/') || target.contains(':')) {
                return Err(EngineError::InvalidInput(format!("“{target}” must be an absolute path inside the container, like /data.")));
            }
            // No source: an anonymous volume the engine creates for this container.
            if volume.source.trim().is_empty() {
                args.extend(["--volume".into(), target.to_string()]);
                continue;
            }
            let source = operand(&volume.source, "volume or folder")?;
            // On a remote engine, a source is a named volume or a folder on its host.
            let source = match self.remote() {
                Some(place) => remote::mount_source(&place, source)?,
                None => self.engine_path(source)?,
            };
            let mode = if volume.read_only { ":ro" } else { "" };
            args.extend(["--volume".into(), format!("{source}:{target}{mode}")]);
        }
        if let Some(restart) = spec.restart.as_deref().filter(|r| *r != "no") {
            if !matches!(restart, "on-failure" | "always" | "unless-stopped") {
                return Err(EngineError::InvalidInput("That restart policy isn't supported.".into()));
            }
            let fallback = if self.kind == EngineKind::Wslc { wslc::restart_fallback_here(restart) } else { None };
            if let Some(restart) = fallback.map_or(Some(restart), |(p, _)| p) {
                args.extend(["--restart".into(), restart.into()]);
            }
        }
        if let Some(cpus) = spec.cpus {
            if !(cpus > 0.0 && cpus <= 1024.0) {
                return Err(EngineError::InvalidInput("CPUs must be more than 0, like 0.5 or 2.".into()));
            }
            args.extend(["--cpus".into(), format!("{}", (cpus * 1000.0).round() / 1000.0)]);
        }
        if let Some(memory) = spec.memory_bytes {
            if memory < 6 * 1024 * 1024 {
                return Err(EngineError::InvalidInput("Memory must be at least 6 MB.".into()));
            }
            args.extend(["--memory".into(), format!("{}m", memory.div_ceil(1024 * 1024))]);
        }
        if let Some(total) = spec.memory_swap_bytes {
            if spec.memory_bytes.is_none_or(|memory| total < memory) {
                return Err(EngineError::InvalidInput("Memory and swap together can't be less than memory alone.".into()));
            }
            args.extend(["--memory-swap".into(), format!("{}m", total.div_ceil(1024 * 1024))]);
        }
        if let Some(pids) = spec.pids_limit {
            if pids < 8 {
                return Err(EngineError::InvalidInput("Allow at least 8 processes.".into()));
            }
            args.extend(["--pids-limit".into(), pids.to_string()]);
        }
        for label in &spec.labels {
            let key = label.key.trim();
            if key.is_empty() || key.starts_with('-') || key.contains('=') || key.chars().any(|c| c.is_control()) || label.value.contains('\n') {
                return Err(EngineError::InvalidInput(format!("“{key}” isn't a valid label.")));
            }
            args.extend(["--label".into(), format!("{key}={}", label.value)]);
        }
        if let Some(network) = spec.network.as_deref().map(str::trim).filter(|n| !n.is_empty() && *n != "default") {
            args.extend(["--network".into(), operand(network, "network")?]);
        }
        if let Some(user) = spec.user.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            args.extend(["--user".into(), operand(user, "user")?]);
        }
        if let Some(workdir) = spec.workdir.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
            if windows && !windows_container_path(workdir) {
                return Err(EngineError::InvalidInput("The working directory must be an absolute path, like C:\\app.".into()));
            }
            if !windows && !workdir.starts_with('/') {
                return Err(EngineError::InvalidInput("The working directory must be an absolute path, like /app.".into()));
            }
            args.extend(["--workdir".into(), workdir.into()]);
        }
        for alias in &spec.network_aliases {
            args.extend(["--network-alias".into(), operand(alias, "network alias")?]);
        }
        if let Some(hostname) = spec.hostname.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            args.extend(["--hostname".into(), operand(hostname, "host name")?]);
        }
        if windows && !spec.tmpfs.is_empty() {
            return Err(EngineError::Unsupported("Windows containers have no tmpfs mounts. Mount a volume instead.".into()));
        }
        for path in &spec.tmpfs {
            if !path.starts_with('/') {
                return Err(EngineError::InvalidInput(format!("“{path}” must be an absolute path inside the container.")));
            }
            args.extend(["--tmpfs".into(), path.clone()]);
        }
        if let Some(health) = &spec.health {
            if health.disable {
                args.push("--no-healthcheck".into());
            } else {
                if let Some(cmd) = health.command.as_deref().filter(|c| !c.trim().is_empty()) {
                    args.extend(["--health-cmd".into(), cmd.into()]);
                }
                for (flag, value) in [("--health-interval", &health.interval), ("--health-timeout", &health.timeout), ("--health-start-period", &health.start_period)] {
                    if let Some(v) = value.as_deref().filter(|v| !v.trim().is_empty()) {
                        args.extend([flag.into(), operand(v, "duration")?]);
                    }
                }
                if let Some(retries) = health.retries {
                    args.extend(["--health-retries".into(), retries.to_string()]);
                }
            }
        }
        if let Some(entrypoint) = spec.entrypoint.as_deref() {
            args.extend(["--entrypoint".into(), entrypoint.to_string()]);
        }
        self.args_options(spec, &mut args)?;
        args.push(operand(&spec.image, "image")?);
        match &spec.args {
            Some(list) => args.extend(list.iter().cloned()),
            None => {
                if let Some(command) = spec.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                    args.extend(split_command(command)?);
                }
            }
        }
        Ok(args)
    }

    pub async fn run_container(&self, spec: &RunSpec) -> EngineResult<String> {
        let args = self.args_run(spec)?;
        // `run` pulls a missing image within its own timeout, too short for large images, so a
        // missing one is pulled first with as long as a pull takes.
        let image = operand(&spec.image, "image")?;
        if self.inspect(ObjectType::Image, &image).await.is_err() {
            crate::org::allow::enforce(self.kind, &image)?;
            let mut pull = vec!["pull".to_string()];
            pull.extend(self.plain_http_flag(&image));
            pull.push(image.clone());
            let pulled = self.run(pull, PULL_TIMEOUT).await;
            crate::insights::record_pull(self.kind, &image, &pulled);
            pulled?;
        }
        // An organization that requires signed images has cosign check this one first.
        crate::org::signed::before_start(self, &image).await?;
        let id = self.run(args, ACTION_TIMEOUT).await?.lines().last().unwrap_or_default().trim().to_string();
        hosts::write_soon(self, &id);
        Ok(id)
    }

    /// The flags for `RunSpec`'s less common settings, or why this engine can't honor one.
    fn args_options(&self, spec: &RunSpec, args: &mut Vec<String>) -> EngineResult<()> {
        let wslc = self.kind == EngineKind::Wslc;
        let refuse = |what: &str| Err(EngineError::Unsupported(format!("WSL Containers can't {what}. Docker Engine and Podman can.")));
        if self.kind == EngineKind::WindowsContainers {
            windows_options(spec)?;
        } else if spec.isolation.is_some() {
            return Err(EngineError::Unsupported("Isolation is a choice for Windows containers only.".into()));
        }
        if wslc {
            if spec.init {
                return refuse("run an init process in a container (init: true)");
            }
            if spec.privileged {
                return refuse("run privileged containers");
            }
            if spec.read_only {
                return refuse("make a container's root filesystem read-only");
            }
            if !spec.security_opt.is_empty() {
                return refuse("set security options (security_opt)");
            }
            if !spec.sysctls.is_empty() {
                return refuse("set kernel parameters (sysctls)");
            }
            if !spec.devices.is_empty() {
                return refuse("pass devices into containers");
            }
        }
        let host_ok = |h: &str| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c)) && !h.starts_with('-');
        let ip_ok = |ip: &str| ip == hosts::HOST_GATEWAY || (!ip.is_empty() && ip.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':'));
        for (host, ip) in &spec.extra_hosts {
            if !host_ok(host) || !ip_ok(ip) {
                return Err(EngineError::InvalidInput(format!("“{host}:{ip}” isn't a host and address.")));
            }
        }
        if !spec.extra_hosts.is_empty() {
            if wslc {
                args.extend(["--label".into(), format!("{}={}", hosts::LABEL_HOSTS, hosts::label_value(&spec.extra_hosts))]);
            } else {
                for (host, ip) in &spec.extra_hosts {
                    args.extend(["--add-host".into(), format!("{host}:{ip}")]);
                }
            }
        }
        let alias = if wslc { "--dns-option" } else { "--dns-opt" };
        for (flag, values) in [("--dns", &spec.dns), ("--dns-search", &spec.dns_search), (alias, &spec.dns_options), ("--cap-add", &spec.cap_add), ("--cap-drop", &spec.cap_drop), ("--security-opt", &spec.security_opt), ("--device", &spec.devices)] {
            for value in values {
                args.extend([flag.into(), operand(value, "value")?]);
            }
        }
        for (key, value) in &spec.sysctls {
            args.extend(["--sysctl".into(), format!("{}={value}", operand(key, "sysctl")?)]);
        }
        for (name, soft, hard) in &spec.ulimits {
            args.extend(["--ulimit".into(), format!("{}={soft}:{hard}", operand(name, "ulimit")?)]);
        }
        for (flag, on) in [
            ("--init", spec.init),
            ("--privileged", spec.privileged),
            ("--read-only", spec.read_only),
            ("--tty", spec.tty),
            ("--interactive", spec.interactive),
        ] {
            if on {
                args.push(flag.into());
            }
        }
        if let Some(signal) = &spec.stop_signal {
            args.extend(["--stop-signal".into(), operand(signal, "signal")?]);
        }
        if let Some(timeout) = spec.stop_timeout {
            args.extend(["--stop-timeout".into(), timeout.to_string()]);
        }
        if let Some(size) = &spec.shm_size {
            if !size.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
                return Err(EngineError::InvalidInput(format!("“{size}” isn't a size like 64m.")));
            }
            args.extend(["--shm-size".into(), size.clone()]);
        }
        if let Some(domain) = &spec.domainname {
            args.extend(["--domainname".into(), operand(domain, "domain name")?]);
        }
        let mut gpu_args = gpus::args(self.kind, &spec.gpus, spec.gpu_driver)?;
        // DirectX 12 mounts WSL's libraries; a spec that already mounts them would mount them twice.
        if spec.volumes.iter().any(|v| v.target.trim_end_matches('/') == gpus::WSL_LIBS)
            && let Some(at) = gpu_args.iter().position(|a| a.starts_with(&format!("{}:", gpus::WSL_LIBS)))
        {
            gpu_args.drain(at - 1..=at);
        }
        args.extend(gpu_args);
        if let Some(platform) = spec.platform.as_deref().filter(|p| !p.is_empty()) {
            if wslc {
                let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "amd64" };
                let mut parts = platform.split('/');
                if parts.next() != Some("linux") || parts.next().is_some_and(|a| a != arch) {
                    return Err(EngineError::Unsupported(format!("WSL Containers runs linux/{arch} containers; it can't run {platform}.")));
                }
            } else {
                args.extend(["--platform".into(), operand(platform, "platform")?]);
            }
        }
        if let Some(runtime) = spec.runtime.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            match self.kind {
                EngineKind::Wslc => return refuse("choose a container runtime"),
                EngineKind::Apple => return Err(EngineError::Unsupported("Apple containers each run in their own VM already; there's no runtime to choose.".into())),
                EngineKind::WindowsContainers => {
                    return Err(EngineError::Unsupported("Windows containers choose between process and Hyper-V isolation instead of a runtime.".into()));
                }
                EngineKind::Docker | EngineKind::Podman => args.extend(["--runtime".into(), operand(runtime, "runtime")?]),
            }
        }
        if let Some(isolation) = spec.isolation {
            args.extend(["--isolation".into(), isolation.as_str().into()]);
        }
        crate::podman::pods::args_pod(self.kind, spec, args)?;
        crate::podman::secrets::args_secrets(self.kind, &spec.secrets, args)?;
        Ok(())
    }

    /// Live restart-policy changes; only Docker supports `update --restart` reliably.
    pub async fn update_restart(&self, id: &str, restart: &str) -> EngineResult<()> {
        if let Support::Unsupported { reason } = update_support(self.kind) {
            return Err(EngineError::Unsupported(reason));
        }
        if !matches!(restart, "no" | "on-failure" | "always" | "unless-stopped") {
            return Err(EngineError::InvalidInput("That restart policy isn't supported.".into()));
        }
        let id = operand(id, "container")?;
        self.run(vec!["update".into(), "--restart".into(), restart.into(), id], ACTION_TIMEOUT).await.map(drop)
    }

    /// Replaces a container with one built from `next`, keeping its name. Settings such as ports
    /// can't change on an existing container, so this is the only way to apply them. If the new
    /// container fails, the previous configuration is recreated so the user isn't left with nothing.
    pub async fn recreate_container(&self, id: &str, next: &RunSpec, previous: &RunSpec, start: bool, progress: impl Fn(&str)) -> EngineResult<String> {
        let id = operand(id, "container")?;
        let name = previous
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| EngineError::InvalidInput("Quayside can only recreate a named container.".into()))?;
        if next.name.as_deref() != Some(name.as_str()) {
            return Err(EngineError::InvalidInput("Recreating keeps the container's name.".into()));
        }
        // Validate both specs before touching anything.
        let next_args = self.args_spec(next, start)?;
        let previous_args = self.args_spec(previous, start)?;
        if start {
            crate::org::signed::before_start(self, &next.image).await?;
        }

        progress("stopping");
        let _ = self.run(vec!["stop".into(), id.clone()], ACTION_TIMEOUT).await;
        progress("removing");
        self.remove(ObjectType::Container, &id, true).await?;
        progress(if start { "starting" } else { "creating" });
        match self.run(next_args, ACTION_TIMEOUT).await {
            Ok(out) => Ok(out.lines().last().unwrap_or_default().trim().to_string()),
            Err(error) => {
                progress("restoring");
                let _ = self.remove(ObjectType::Container, &name, true).await;
                let (message, detail) = match &error {
                    EngineError::Command { message, detail } => (message.clone(), detail.clone()),
                    other => (other.to_string(), None),
                };
                match self.run(previous_args, ACTION_TIMEOUT).await {
                    Ok(_) => Err(EngineError::Command {
                        message: format!("The new settings didn't work, so Quayside put the previous container back. {message}"),
                        detail,
                    }),
                    Err(restore) => Err(EngineError::Command {
                        message: format!("The new settings didn't work, and Quayside couldn't restore the previous container: {restore}"),
                        detail: Some(message),
                    }),
                }
            }
        }
    }

    pub async fn create_volume(&self, name: &str) -> EngineResult<String> {
        let name = operand(name, "volume name")?;
        Ok(self.run(vec!["volume".into(), "create".into(), name], ACTION_TIMEOUT).await?.trim().to_string())
    }

    /// A bridge network with nothing but a name and, optionally, no way out
    /// (`networks::NetworkSpec` has the rest).
    pub async fn create_network(&self, name: &str, internal: bool) -> EngineResult<String> {
        self.create_network_with(&networks::NetworkSpec { name: name.into(), internal, ..Default::default() }).await
    }

    pub async fn prune(&self, target: PruneTarget) -> EngineResult<String> {
        if target == PruneTarget::UnusedImages {
            let images = self.images().await?;
            if images.iter().any(|i| i.pin.is_some()) {
                return self.prune_unpinned_images(&images).await;
            }
        }
        if target == PruneTarget::DanglingImages && !crate::pins::holds().is_empty() {
            let images = self.images().await?;
            if images.iter().any(|i| i.held.is_some()) {
                let (removed, kept) = self.prune_untagged_keeping_held(&images).await;
                return Ok(format!(
                    "Removed {removed} untagged image{}. Kept {kept} that Quayside holds so an update can be rolled back.",
                    if removed == 1 { "" } else { "s" }
                ));
            }
        }
        let args = match target {
            PruneTarget::Containers => strings(&["container", "prune", "--force"]),
            PruneTarget::DanglingImages => strings(&["image", "prune", "--force"]),
            PruneTarget::UnusedImages => strings(&["image", "prune", "--all", "--force"]),
            // Engines prune volumes and networks differently (Podman, and Docker Engine before
            // 23.0, take named volumes; Docker takes a stopped container's network), so Quayside
            // picks what goes the same way on each, keeping save points and its cluster's parts.
            PruneTarget::Volumes => {
                let (list, in_use) = tokio::try_join!(self.volumes(), self.volumes_in_use())?;
                return self.remove_each(ObjectType::Volume, &volumes::unused(&list, &in_use), "volume").await;
            }
            PruneTarget::Networks => {
                let (list, containers) = tokio::try_join!(self.networks(), self.containers())?;
                return self.remove_each(ObjectType::Network, &networks::unused(&list, &containers), "network").await;
            }
            PruneTarget::BuildCache => self.args_prune_build_cache(false)?,
        };
        Ok(self.run(args, ACTION_TIMEOUT).await?.trim().to_string())
    }

    /// Removes each of `names`, going on past one the engine refuses, and says what it removed.
    async fn remove_each(&self, object: ObjectType, names: &[&str], noun: &str) -> EngineResult<String> {
        let mut failed = Vec::new();
        for name in names {
            if let Err(e) = self.remove(object, name, false).await {
                failed.push(format!("{name}: {e}"));
            }
        }
        let removed = names.len() - failed.len();
        let summary = format!("Removed {removed} {noun}{}.", if removed == 1 { "" } else { "s" });
        if failed.is_empty() {
            Ok(summary)
        } else {
            Err(EngineError::Command { message: format!("{summary} Couldn't remove {}", failed.join("; ")), detail: None })
        }
    }

    /// `image prune --all`, keeping pinned images: the engine can't be told to skip them, so this
    /// removes untagged images, then each unused image no pin covers, one at a time.
    async fn prune_unpinned_images(&self, images: &[Image]) -> EngineResult<String> {
        if images.iter().any(|i| i.held.is_some()) {
            self.prune_untagged_keeping_held(images).await;
        } else {
            self.run(strings(&["image", "prune", "--force"]), ACTION_TIMEOUT).await?;
        }
        let containers = self.containers().await?;
        let (removable, kept) = unpinned_unused(images, &containers);
        let mut removed = 0;
        let mut failed = Vec::new();
        for target in &removable {
            match self.run(vec!["rmi".into(), target.clone()], ACTION_TIMEOUT).await {
                Ok(_) => removed += 1,
                Err(e) => failed.push(format!("{target}: {e}")),
            }
        }
        let mut summary = format!("Removed {removed} unused image{}.", if removed == 1 { "" } else { "s" });
        if !kept.is_empty() {
            summary.push_str(&format!(" Kept {} pinned: {}.", kept.len(), kept.join(", ")));
        }
        if !failed.is_empty() {
            summary.push_str(&format!(" Couldn't remove {}", failed.join("; ")));
        }
        Ok(summary)
    }

    /// `image prune` (untagged images) one image at a time, keeping those an update holds for roll
    /// back, which the engine's own prune would delete. One a container uses is refused by the
    /// engine and stays. Returns how many went and how many were kept.
    async fn prune_untagged_keeping_held(&self, images: &[Image]) -> (usize, usize) {
        let (removable, kept) = untagged_unheld(images);
        let mut removed = 0;
        for id in removable {
            if self.run(vec!["rmi".into(), id], ACTION_TIMEOUT).await.is_ok() {
                removed += 1;
            }
        }
        (removed, kept)
    }

    pub fn args_logs(&self, id: &str, tail: u32) -> EngineResult<Vec<String>> {
        let id = operand(id, "container")?;
        // WSL Containers refuses --tail 0; asking for what's written from this second on reads the same.
        if tail == 0 && self.kind == EngineKind::Wslc {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            return Ok(self.argv(vec!["logs".into(), "--follow".into(), "--timestamps".into(), "--since".into(), now.to_string(), id]));
        }
        let tail = tail.min(10_000).to_string();
        Ok(self.argv(vec!["logs".into(), "--follow".into(), "--timestamps".into(), "--tail".into(), tail, id]))
    }

    pub fn args_pull(&self, reference: &str) -> EngineResult<Vec<String>> {
        let reference = operand(reference, "image reference")?;
        crate::org::allow::enforce(self.kind, &reference)?;
        let mut args = vec!["pull".to_string()];
        args.extend(self.plain_http_flag(&reference));
        args.push(reference);
        Ok(self.argv(args))
    }

    pub fn args_events(&self) -> Vec<String> {
        let format = if matches!(self.kind, EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers) { "{{json .}}" } else { "json" };
        self.argv(strings(&["events", "--format", format]))
    }

    pub fn parse_event(&self, line: &str, generation: u64) -> Option<EngineEvent> {
        let event = if docker_style(self.kind) { wslc::event(self.kind, line, generation) } else { podman::event(line, generation) }?;
        changes_state(&event.action).then_some(event)
    }

    /// Arguments that bring a stopped engine to the ready state, if the engine has that concept.
    /// For Docker Engine in a WSL distro, they run through `wsl.exe` itself, without the prefix.
    pub fn args_start(&self, machine: &str) -> EngineResult<Vec<String>> {
        match self.kind {
            EngineKind::Podman => Ok(self.argv(vec!["machine".into(), "start".into(), operand(machine, "machine name")?])),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers starts automatically when it's used.".into())),
            EngineKind::Docker => match wsl::distro_of(&self.prefix) {
                Some(distro) => Ok(docker::start_args(distro)),
                None => Err(EngineError::Unsupported(docker::START_HINT.into())),
            },
            EngineKind::Apple => Err(EngineError::Unsupported("Apple's services start with `container system start`.".into())),
            EngineKind::WindowsContainers => Err(EngineError::Unsupported("Quayside starts the Windows engine's service itself.".into())),
        }
    }

    /// Holds the engine's WSL distro running while Quayside uses it; see `engine::wsl`.
    pub fn keep_alive(&self) {
        if self.kind == EngineKind::Docker && let Some(distro) = wsl::distro_of(&self.prefix) {
            wsl::keep_alive(&self.exe, distro);
        }
    }

    /// What has to happen before `args_start` runs: Docker Engine's data disk, when it has one, is
    /// attached to WSL.
    pub async fn before_start(&self) -> EngineResult<()> {
        match wsl::distro_of(&self.prefix) {
            Some(distro) if self.kind == EngineKind::Docker && cfg!(windows) => datadisk::attach_for(distro).await,
            _ => Ok(()),
        }
    }

    pub fn args_setup(&self) -> EngineResult<Vec<String>> {
        match self.kind {
            // Rootful, because WSL delegates no cgroup controllers to a rootless machine: memory and
            // CPU limits fail and stats read 0. The machine is still its own VM.
            EngineKind::Podman => Ok(self.argv(strings(&["machine", "init", "--now", "--rootful"]))),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers doesn't need a machine.".into())),
            EngineKind::Docker => Err(EngineError::Unsupported(docker::START_HINT.into())),
            EngineKind::Apple => Err(EngineError::Unsupported("Quayside downloads its docker CLI to set up Apple's containers.".into())),
            EngineKind::WindowsContainers => Err(windows::setup::prepare_refusal()),
        }
    }

    fn args_list(&self, object: ObjectType) -> Vec<String> {
        strings(match (self.kind, object) {
            (EngineKind::Wslc, ObjectType::Container) => &["list", "--all", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Image) => &["images", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Volume) => &["volume", "list", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Network) => &["network", "list", "--format", "json"],
            (EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers, ObjectType::Container) => {
                &["ps", "--all", "--no-trunc", "--format", "{{json .}}"]
            }
            (EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers, ObjectType::Image) => &["images", "--no-trunc", "--format", "{{json .}}"],
            (EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers, ObjectType::Volume) => &["volume", "ls", "--format", "{{json .}}"],
            (EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers, ObjectType::Network) => {
                &["network", "ls", "--no-trunc", "--format", "{{json .}}"]
            }
            // `--pod` fills in each container's `PodName`, which Podman leaves empty without it; rules
            // on a pod read it (`podman::pods_of`).
            (EngineKind::Podman, ObjectType::Container) => &["ps", "--all", "--pod", "--format", "json"],
            (EngineKind::Podman, ObjectType::Image) => &["images", "--format", "json"],
            (EngineKind::Podman, ObjectType::Volume) => &["volume", "ls", "--format", "json"],
            (EngineKind::Podman, ObjectType::Network) => &["network", "ls", "--format", "json"],
        })
    }
}

fn object_name(o: ObjectType) -> &'static str {
    match o {
        ObjectType::Container => "container",
        ObjectType::Image => "image",
        ObjectType::Volume => "volume",
        ObjectType::Network => "network",
    }
}

pub fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Reads newline-delimited JSON objects, or a single JSON array, into a list of objects.
pub(crate) fn json_records(out: &str) -> Vec<serde_json::Map<String, Value>> {
    let trimmed = out.trim();
    if trimmed.starts_with('[') && let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed) {
        return items.into_iter().filter_map(|v| v.as_object().cloned()).collect();
    }
    trimmed.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter_map(|v| v.as_object().cloned()).collect()
}

/// A container listing as `kind` prints it: the containers, and for Podman the pod each one is in,
/// by container ID.
pub(crate) fn listed_containers(kind: EngineKind, out: &str) -> (Vec<Container>, HashMap<String, PodOf>) {
    let pods = if kind == EngineKind::Podman { podman::pods_of(out) } else { HashMap::new() };
    let list = if docker_style(kind) { wslc::containers(out) } else { podman::containers(out) };
    (list, pods)
}

/// Case-insensitive field access returning a string for string, number or bool values.
pub(crate) fn field(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    let value = map.get(key).or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))?;
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

pub(crate) fn field_value<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
}

/// A test's Windows path as this OS writes it: `C:\src\app` on Windows, `/src/app` elsewhere.
#[cfg(test)]
pub(crate) fn native(path: &str) -> String {
    if cfg!(windows) {
        return path.to_string();
    }
    let path = match path.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &path[2..],
        _ => path,
    };
    path.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_unused_images_keeps_pinned_ones_and_anything_a_container_uses() {
        use crate::pins::PinOwner;
        let image = |id: &str, repo: &str, tag: &str, pin: Option<PinOwner>| Image {
            id: id.into(),
            repository: Some(repo.into()),
            tag: Some(tag.into()),
            size_bytes: None,
            created_at: None,
            containers: None,
            pin,
            held: None,
        };
        let images = [
            image("sha256:aaaaaaaaaaaa", "mcr.microsoft.com/dotnet/aspire-dashboard", "9.5", Some(PinOwner::App)),
            image("sha256:aaaaaaaaaaaa", "dashboard-copy", "1", None),
            image("sha256:bbbbbbbbbbbb", "postgres", "17", Some(PinOwner::User)),
            image("sha256:cccccccccccc", "nginx", "latest", None),
            image("sha256:dddddddddddd", "shop-api", "1.2", None),
            image("sha256:dddddddddddd", "shop-api", "dev", None),
            image("sha256:eeeeeeeeeeee", "<none>", "<none>", None),
        ];
        let containers = [Container {
            id: "web-id".into(),
            name: "web".into(),
            image: "nginx".into(),
            command: None,
            state: ContainerState::Exited,
            health: None,
            status: "Exited (0) 3 weeks ago".into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }];
        let (removable, kept) = unpinned_unused(&images, &containers);
        assert_eq!(removable, ["shop-api:1.2", "shop-api:dev"]);
        assert_eq!(kept, ["mcr.microsoft.com/dotnet/aspire-dashboard:9.5", "dashboard-copy:1", "postgres:17"]);
    }

    #[test]
    fn cleaning_up_untagged_images_keeps_the_versions_held_for_roll_back() {
        use crate::pins::{Hold, PinOwner};
        let image = |id: &str, repo: Option<&str>, tag: Option<&str>, held: bool| Image {
            id: id.into(),
            repository: repo.map(Into::into),
            tag: tag.map(Into::into),
            size_bytes: None,
            created_at: None,
            containers: None,
            pin: held.then_some(PinOwner::Rollback),
            held: held.then(|| Hold { reference: "postgres:17".into(), until_ms: 1 }),
        };
        let images = [
            image("sha256:aaaa", None, None, true),
            image("sha256:bbbb", Some("postgres"), None, false),
            image("sha256:cccc", Some("postgres"), Some("17"), false),
            image("sha256:dddd", Some("nginx"), None, false),
            image("sha256:dddd", Some("nginx"), Some("1.29"), false),
        ];
        assert_eq!(untagged_unheld(&images), (vec!["sha256:bbbb".to_string()], 1), "a tag on any row of an ID keeps it");
    }

    #[tokio::test]
    async fn removing_a_pinned_image_is_refused_before_the_engine_is_asked() {
        let docker = Backend { kind: EngineKind::Docker, exe: "no-such-docker.exe".into(), prefix: Vec::new() };
        let refused = docker.remove(ObjectType::Image, crate::dashboard::IMAGE, false).await;
        assert!(
            matches!(&refused, Err(EngineError::InvalidInput(m)) if m.starts_with(&format!("Quayside uses {}", crate::dashboard::REPOSITORY))),
            "{refused:?}"
        );
        let refused = docker.remove(ObjectType::Image, &format!("{}@sha256:0123", crate::dashboard::REPOSITORY), false).await;
        assert!(matches!(refused, Err(EngineError::InvalidInput(_))));
    }

    #[test]
    fn a_compose_label_naming_a_network_share_is_dropped() {
        let labelled = |file: &str, dir: &str| {
            let mut c = Container {
                id: "web-id".into(),
                name: "web".into(),
                image: "evil/img".into(),
                command: None,
                state: ContainerState::Running,
                health: None,
                status: "Up 1 minute".into(),
                created_at: None,
                ports: Vec::new(),
                compose_project: Some("x".into()),
                compose_service: Some("web".into()),
                compose_dir: Some(dir.into()),
                compose_file: Some(file.into()),
                networks: Vec::new(),
                devcontainer: None,
            };
            local_compose_paths(&mut c);
            (c.compose_file, c.compose_dir)
        };
        assert_eq!(labelled(r"\\10.0.0.66\s\compose.yml", r"\\10.0.0.66\s"), (None, None), "opening either would sign in to that host");
        assert_eq!(labelled(r"C:\app\compose.yaml,//10.0.0.66/s/extra.yml", "//10.0.0.66/s"), (None, None), "one file on a share drops them all");
        let wsl = r"\\wsl$\Ubuntu\home\me\app";
        assert_eq!(labelled(r"C:\app\compose.yaml,C:\app\dev.yml", wsl), (Some(r"C:\app\compose.yaml,C:\app\dev.yml".into()), Some(wsl.into())));
    }

    #[test]
    fn healthcheck_and_copy_events_are_not_state_changes() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let event = |action: &str| format!(r#"{{"Type":"container","Action":"{action}","Actor":{{"ID":"abc","Attributes":{{"name":"db"}}}}}}"#);
        for noise in ["exec_create: /bin/sh -c pg_isready", "exec_start: /bin/sh -c pg_isready", "exec_die", "archive-path", "resize"] {
            assert!(wslc.parse_event(&event(noise), 1).is_none(), "{noise}");
        }
        for change in ["start", "die", "health_status: unhealthy", "destroy"] {
            assert!(wslc.parse_event(&event(change), 1).is_some(), "{change}");
        }
    }

    #[test]
    fn wsl_hosted_docker_prefixes_every_command() {
        assert_eq!(windows_path("/mnt/e/GitHub/app/compose.yaml"), r"E:\GitHub\app\compose.yaml");
        assert_eq!(windows_path("/mnt/c"), r"C:\");
        assert_eq!(windows_path(&wsl_path(r"C:\data\app")), r"C:\data\app");
        assert_eq!(windows_path("/mnt/wsl/shared"), "/mnt/wsl/shared", "not a drive");
        assert_eq!(windows_path("/var/lib/app"), "/var/lib/app");
        let backend = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        assert_eq!(backend.args_pull("redis:8").unwrap(), strings(&["-d", "Ubuntu", "--exec", "docker", "pull", "redis:8"]));
        assert_eq!(backend.args_events(), strings(&["-d", "Ubuntu", "--exec", "docker", "events", "--format", "{{json .}}"]));
        assert_eq!(backend.args_list(ObjectType::Container)[0], "ps");
        assert!(backend.args_pull("--privileged").is_err());
    }

    #[test]
    fn podman_lists_each_containers_pod_by_name() {
        // Without --pod, Podman leaves PodName empty, and an alert rule on a pod follows nothing.
        let podman = Backend { kind: EngineKind::Podman, exe: "podman".into(), prefix: Vec::new() };
        assert!(podman.args_list(ObjectType::Container).iter().any(|a| a == "--pod"));
    }

    #[test]
    fn following_only_new_log_lines_reads_since_now_where_tail_0_is_refused() {
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        assert_eq!(docker.args_logs("web", 0).unwrap(), strings(&["logs", "--follow", "--timestamps", "--tail", "0", "web"]));
        assert_eq!(docker.args_logs("web", 50_000).unwrap()[4], "10000");
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let args = wslc.args_logs("web", 0).unwrap();
        assert_eq!((&args[..4], args[5].as_str()), (&strings(&["logs", "--follow", "--timestamps", "--since"])[..], "web"));
        let since: u64 = args[4].parse().unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert!(now - since <= 1, "since now, in seconds since 1970: {since}");
        assert_eq!(wslc.args_logs("web", 100).unwrap()[3], "--tail");
        assert!(wslc.args_logs("--privileged", 0).is_err());
    }

    #[test]
    fn wsl_network_paths_reach_their_own_distro_only() {
        assert_eq!(wsl_path_in(r"\\wsl.localhost\Ubuntu\home\me\app", "Ubuntu").unwrap(), "/home/me/app");
        assert_eq!(wsl_path_in(r"\\wsl$\ubuntu\srv\", "Ubuntu").unwrap(), "/srv");
        assert_eq!(wsl_path_in(r"\\wsl.localhost\Ubuntu", "Ubuntu").unwrap(), "/");
        assert_eq!(wsl_path_in(r"\\?\C:\data", "Ubuntu").unwrap(), "/mnt/c/data");
        assert_eq!(wsl_path_in(r"C:\data", "Ubuntu").unwrap(), "/mnt/c/data");
        assert_eq!(wsl_path_in("/var/run/docker.sock", "Ubuntu").unwrap(), "/var/run/docker.sock");
        assert!(wsl_path_in(r"\\wsl.localhost\Debian\home", "Ubuntu").is_err());
        assert!(wsl_path_in(r"\\server\share\x", "Ubuntu").is_err());
        assert!(wsl_path_in(r"\\?\UNC\server\share\x", "Ubuntu").is_err());
        let backend = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        let spec = RunSpec { image: "redis:8".into(), volumes: vec![VolumeSpec { source: r"\\wsl.localhost\Ubuntu\srv".into(), target: "/srv".into(), read_only: false }], ..Default::default() };
        assert!(backend.args_run(&spec).unwrap().contains(&"/srv:/srv".to_string()));
    }

    #[test]
    fn run_spec_builds_safe_arguments() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let spec = RunSpec {
            image: "redis:8".into(),
            name: Some("cache".into()),
            ports: vec![PortSpec { host_ip: None, host_port: Some(16379), container_port: 6379, protocol: "tcp".into() }],
            env: vec![EnvVar { key: "MODE".into(), value: "a b=c".into() }],
            volumes: vec![VolumeSpec { source: r"C:\data".into(), target: "/data".into(), read_only: true }],
            command: Some(r#"redis-server --save "60 1""#.into()),
            restart: Some("unless-stopped".into()),
            ..Default::default()
        };
        assert_eq!(
            wslc.args_run(&spec).unwrap(),
            strings(&[
                "run",
                "--detach",
                "--name",
                "cache",
                "--publish",
                "16379:6379/tcp",
                "--env",
                "MODE=a b=c",
                "--volume",
                r"C:\data:/data:ro",
                "--restart",
                "unless-stopped",
                "redis:8",
                "redis-server",
                "--save",
                "60 1",
            ])
        );

        let docker_in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        assert!(docker_in_wsl.args_run(&spec).unwrap().contains(&"/mnt/c/data:/data:ro".to_string()));

        let bad = |f: fn(&mut RunSpec)| {
            let mut s = RunSpec { image: "redis".into(), ..Default::default() };
            f(&mut s);
            wslc.args_run(&s).is_err()
        };
        assert!(bad(|s| s.image = "--privileged".into()));
        assert!(bad(|s| s.name = Some("bad name".into())));
        assert!(bad(|s| s.env = vec![EnvVar { key: "1X".into(), value: String::new() }]));
        assert!(bad(|s| s.volumes = vec![VolumeSpec { source: "data".into(), target: "relative".into(), read_only: false }]));
        assert!(bad(|s| s.restart = Some("sometimes".into())));
        assert!(bad(|s| s.command = Some("echo \"unclosed".into())));
        assert!(bad(|s| s.cpus = Some(0.0)));
        assert!(bad(|s| s.memory_bytes = Some(1024)));
        assert!(bad(|s| s.labels = vec![EnvVar { key: "a=b".into(), value: String::new() }]));
        assert!(bad(|s| s.workdir = Some("app".into())));
    }

    #[test]
    fn directx_gpus_mount_wsl_libraries_once() {
        let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let mut spec = RunSpec { image: "ml".into(), gpus: gpus::Gpus::All, gpu_driver: Some(gpus::GpuDriver::Directx), ..Default::default() };
        let mounts = |spec: &RunSpec| docker.args_run(spec).unwrap().iter().filter(|a| a.starts_with("/usr/lib/wsl")).count();
        assert_eq!(mounts(&spec), 1);
        spec.volumes = vec![VolumeSpec { source: "/usr/lib/wsl".into(), target: "/usr/lib/wsl".into(), read_only: true }];
        assert_eq!(mounts(&spec), 1, "a recreated container already mounts them");
        assert!(docker.args_run(&spec).unwrap().windows(2).any(|w| w == ["--device", "/dev/dxg"]));
    }

    #[test]
    fn create_spec_carries_limits_labels_and_network() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let spec = RunSpec {
            image: "alpine".into(),
            name: Some("box".into()),
            cpus: Some(0.5),
            memory_bytes: Some(256 * 1024 * 1024),
            labels: vec![EnvVar { key: "com.docker.compose.project".into(), value: "shop".into() }],
            network: Some("backend".into()),
            user: Some("1000".into()),
            workdir: Some("/app".into()),
            ..Default::default()
        };
        assert_eq!(
            wslc.args_spec(&spec, false).unwrap(),
            strings(&[
                "create",
                "--name",
                "box",
                "--cpus",
                "0.5",
                "--memory",
                "256m",
                "--label",
                "com.docker.compose.project=shop",
                "--network",
                "backend",
                "--user",
                "1000",
                "--workdir",
                "/app",
                "alpine",
            ])
        );
    }

    #[test]
    fn only_wslc_lacks_pause() {
        let unsupported = |k| matches!(capabilities(k)[0].support, Support::Unsupported { .. });
        assert!(unsupported(EngineKind::Wslc));
        assert!(!unsupported(EngineKind::Docker));
        assert!(!unsupported(EngineKind::Podman));
    }
}
