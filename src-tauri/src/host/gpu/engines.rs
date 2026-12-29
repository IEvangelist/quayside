//! What each engine can do with this computer's GPUs: a pure function over what detection found
//! and what the engine says (`docker info`, a Podman machine's NVIDIA toolkit), so every case is
//! tested without the hardware. Settings > Engines shows one row per engine; the Run dialog reads
//! the active engine's for its GPUs field.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;

use super::{Gpu, GpuHost};
use crate::{
    engine::{
        self, Backend, ObjectType, QUERY_TIMEOUT, cli,
        gpus::{APPLE_REASON, GpuDriver, WINDOWS_ALL_OR_NONE, WSLC_ALL_OR_NONE, is_cdi_name},
        model::EngineKind,
        strings, wsl,
    },
    locks::LockExt,
    state::AppState,
};

/// Check GPU's image: CUDA 12.8.2's base image, the smallest of NVIDIA's recent ones, pinned. The
/// NVIDIA toolkit adds `nvidia-smi` to it from the driver.
pub const CUDA_IMAGE: &str = "docker.io/nvidia/cuda@sha256:b382332b575435b081b805b15b3aa1779a350a4e513f4d0449b4d7ad098e94ff";
pub const CUDA_IMAGE_SHOWN: &str = "nvidia/cuda:12.8.2-base-ubuntu24.04";
/// What pulling it downloads, from its manifests: 34.8 MB on linux/amd64, 33.9 MB on linux/arm64.
pub const CUDA_IMAGE_BYTES: u64 = if cfg!(target_arch = "aarch64") { 33_933_559 } else { 34_792_394 };
/// The CUDA version the image is built for.
pub const CUDA_IMAGE_CUDA: &str = "12.8";

pub const TOOLKIT_GUIDE: &str = "https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub const HERE: Os = if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Mac
    } else {
        Os::Linux
    };
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    /// Containers can use the GPUs listed in `apis`.
    Ready,
    /// There's an NVIDIA GPU, and the engine needs NVIDIA's toolkit before it can pass it.
    Setup,
    NoGpu,
    /// The engine can't give containers a GPU at all.
    Unsupported,
    NotRunning,
    /// The engine runs on another computer, or didn't say enough.
    Unknown,
}

/// A way containers use a GPU.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GpuApi {
    Cuda,
    Directx,
    Dri,
    Vulkan,
}

impl GpuApi {
    pub fn label(self) -> &'static str {
        match self {
            GpuApi::Cuda => "CUDA",
            GpuApi::Directx => "DirectX 12 through WSL",
            GpuApi::Dri => "/dev/dri",
            GpuApi::Vulkan => "Vulkan",
        }
    }

    /// What it's called on `engine`: Windows containers reach DirectX through the GPU's device class, not WSL.
    pub fn label_on(self, engine: EngineKind) -> &'static str {
        match (self, engine) {
            (GpuApi::Directx, EngineKind::WindowsContainers) => "DirectX through the GPU's device class",
            _ => self.label(),
        }
    }
}

/// One GPU the Run dialog can choose on its own: `id` is what the engine takes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuChoice {
    pub id: String,
    /// The GPU's id in `GpuHost`, when Quayside knows which one it is.
    pub gpu: Option<String>,
    pub label: String,
}

/// A setup step: what to do, whether it's done (`None` when Quayside can't tell), and the command.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem {
    pub id: &'static str,
    pub title: String,
    pub done: Option<bool>,
    pub detail: String,
    pub command: Option<String>,
}

/// What Check GPU will do on this engine.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CheckPlan {
    /// Runs `nvidia-smi` in the pinned CUDA image, which `present` says is on the engine already.
    Cuda { image: String, shown: String, bytes: u64, present: bool },
    /// Looks for WSL's DirectX 12 device where the engine runs; pulls nothing.
    Directx,
    /// Nothing to run, and why.
    None { reason: String },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineGpus {
    pub engine: EngineKind,
    pub name: String,
    pub state: Readiness,
    pub summary: String,
    pub apis: Vec<GpuApi>,
    /// Whether the Run dialog's All works here, and the driver it passes GPUs with (unset is the
    /// engine's own: `--gpus all` on WSL Containers).
    pub all: bool,
    pub driver: Option<GpuDriver>,
    /// GPUs to choose one at a time; when empty, `choose_note` says why.
    pub choices: Vec<GpuChoice>,
    pub choose_note: Option<String>,
    pub notes: Vec<String>,
    pub checklist: Vec<ChecklistItem>,
    pub check: CheckPlan,
    /// Where the engine's Linux runs, for Check GPU: Docker's WSL distro or a Podman machine.
    #[serde(skip)]
    pub vm: Option<String>,
}

impl EngineGpus {
    fn new(engine: EngineKind, name: impl Into<String>, state: Readiness, summary: impl Into<String>) -> Self {
        let summary = summary.into();
        EngineGpus {
            engine,
            name: name.into(),
            state,
            check: CheckPlan::None { reason: summary.clone() },
            summary,
            apis: Vec::new(),
            all: false,
            driver: None,
            choices: Vec::new(),
            choose_note: None,
            notes: Vec::new(),
            checklist: Vec::new(),
            vm: None,
        }
    }
}

/// What an engine says about GPUs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineFacts {
    pub running: bool,
    /// Why it isn't running, when it isn't.
    pub reason: Option<String>,
    /// Docker's runtimes: `runc`, `nvidia`.
    pub runtimes: Vec<String>,
    /// CDI devices the engine, or its machine, knows.
    pub cdi: Vec<String>,
    pub desktop: bool,
    /// The engine's Linux runs in WSL 2 (its kernel says `microsoft`).
    pub wsl: bool,
    /// NVIDIA's container toolkit where the engine runs, by its version line.
    pub toolkit: Option<String>,
    /// A Podman machine sees WSL's CUDA libraries.
    pub vm_cuda: Option<bool>,
    pub machine: Option<String>,
    /// A Podman machine's provider: `wsl`, `applehv`, `libkrun`.
    pub vm_type: Option<String>,
    /// The WSL distro Docker Engine runs in.
    pub distro: Option<String>,
    /// The CUDA image Check GPU runs is on the engine.
    pub check_image: bool,
}

fn usable(host: &GpuHost) -> Vec<&Gpu> {
    host.gpus.iter().collect()
}

fn nvidia_choices(host: &GpuHost) -> Vec<GpuChoice> {
    host.nvidia().filter_map(|g| g.index.map(|i| GpuChoice { id: i.to_string(), gpu: Some(g.id.clone()), label: format!("{} (GPU {i})", g.name) })).collect()
}

/// CDI devices for one GPU each (not `all`), matched to the GPU they name where Quayside can.
fn cdi_choices(host: &GpuHost, names: &[String]) -> Vec<GpuChoice> {
    names
        .iter()
        .filter(|n| n.starts_with("nvidia.com/gpu=") && !n.ends_with("=all") && !n.contains(':'))
        .map(|n| {
            let id = n.rsplit_once('=').map(|(_, id)| id).unwrap_or_default();
            let gpu = host.nvidia().find(|g| g.index.map(|i| i.to_string()).as_deref() == Some(id) || g.uuid.as_deref() == Some(id));
            GpuChoice { id: n.clone(), gpu: gpu.map(|g| g.id.clone()), label: gpu.map(|g| format!("{} ({n})", g.name)).unwrap_or_else(|| n.clone()) }
        })
        .collect()
}

fn has_nvidia_cdi(names: &[String]) -> bool {
    names.iter().any(|n| n.starts_with("nvidia.com/gpu="))
}

const WSL_ONE_GPU: &str = "On WSL a container that gets a GPU sees every GPU, through one device. To use one, set CUDA_VISIBLE_DEVICES in the container.";

fn item(id: &'static str, title: impl Into<String>, done: Option<bool>, detail: impl Into<String>, command: Option<String>) -> ChecklistItem {
    ChecklistItem { id, title: title.into(), done, detail: detail.into(), command }
}

fn cuda_check(facts: &EngineFacts) -> CheckPlan {
    CheckPlan::Cuda { image: CUDA_IMAGE.into(), shown: CUDA_IMAGE_SHOWN.into(), bytes: CUDA_IMAGE_BYTES, present: facts.check_image }
}

fn docker_name(os: Os, facts: &EngineFacts) -> String {
    match (&facts.distro, facts.desktop) {
        (_, true) => "Docker Desktop".into(),
        (Some(distro), _) => format!("Docker Engine in {distro}"),
        _ if os == Os::Mac => "Docker Engine".into(),
        _ => "Docker Engine".into(),
    }
}

/// What `kind` can do with `host`'s GPUs, given what it said about itself.
pub fn readiness(kind: EngineKind, os: Os, host: &GpuHost, facts: &EngineFacts) -> EngineGpus {
    match kind {
        EngineKind::Apple => EngineGpus::new(kind, "Apple Containers", Readiness::Unsupported, APPLE_REASON),
        EngineKind::Wslc => wslc(host, facts),
        EngineKind::Docker => docker(os, host, facts),
        EngineKind::Podman => podman(os, host, facts),
        EngineKind::WindowsContainers => windows(host, facts),
    }
}

/// Windows containers reach the GPU through DirectX with its device class, with process
/// isolation only. Check GPU's images are Linux images, so it can't try one here.
fn windows(host: &GpuHost, facts: &EngineFacts) -> EngineGpus {
    let kind = EngineKind::WindowsContainers;
    let name = kind.display_name();
    if !facts.running {
        return not_running(kind, name.into(), facts);
    }
    let gpus = usable(host);
    if gpus.is_empty() {
        return EngineGpus::new(kind, name, Readiness::NoGpu, "Windows has no GPU to give containers on this PC.");
    }
    let mut row = EngineGpus::new(
        kind,
        name,
        Readiness::Ready,
        format!(
            "Containers with process isolation get {} through DirectX, with the GPU's device class. Containers with Hyper-V isolation get none.",
            GpuHost::named(gpus.iter().copied())
        ),
    );
    row.all = true;
    row.apis = vec![GpuApi::Directx];
    row.driver = Some(GpuDriver::Directx);
    row.choose_note = Some(WINDOWS_ALL_OR_NONE.into());
    row.check = CheckPlan::None {
        reason: "Check GPU runs a Linux image, so it can't check Windows containers. Run your own Windows image with All GPUs to try it.".into(),
    };
    row
}

fn not_running(kind: EngineKind, name: String, facts: &EngineFacts) -> EngineGpus {
    let reason = facts.reason.clone().unwrap_or_else(|| "It isn't running.".into());
    EngineGpus::new(kind, name, Readiness::NotRunning, format!("{reason} Start it to see what it can do with this computer's GPUs."))
}

fn wslc(host: &GpuHost, facts: &EngineFacts) -> EngineGpus {
    let kind = EngineKind::Wslc;
    let name = "WSL Containers";
    if !facts.running {
        return not_running(kind, name.into(), facts);
    }
    let gpus = usable(host);
    if gpus.is_empty() {
        return EngineGpus::new(kind, name, Readiness::NoGpu, "WSL has no GPU to give containers on this PC.");
    }
    let nvidia: Vec<&Gpu> = host.nvidia().collect();
    let mut row = if !nvidia.is_empty() && host.wsl_cuda {
        let mut row = EngineGpus::new(
            kind,
            name,
            Readiness::Ready,
            format!("Containers get every GPU with --gpus all: CUDA on {}, and DirectX 12 on all of them.", GpuHost::named(nvidia.iter().copied())),
        );
        row.apis = vec![GpuApi::Cuda, GpuApi::Directx];
        row.check = cuda_check(facts);
        row
    } else {
        let mut row = EngineGpus::new(
            kind,
            name,
            Readiness::Ready,
            format!("Containers get {} through DirectX 12 with --gpus all. CUDA needs an NVIDIA GPU.", GpuHost::named(gpus.iter().copied())),
        );
        if !nvidia.is_empty() {
            row.summary = format!("Containers get {} through DirectX 12 with --gpus all.", GpuHost::named(gpus.iter().copied()));
            row.notes
                .push("NVIDIA's driver on this PC doesn't give WSL its CUDA libraries, so containers get no CUDA. Update the driver from nvidia.com.".into());
        }
        row.apis = vec![GpuApi::Directx];
        row.check = CheckPlan::Directx;
        row
    };
    row.all = true;
    row.choose_note = Some(WSLC_ALL_OR_NONE.replace(", so it can't take a list. Choose All.", "."));
    row
}

fn docker(os: Os, host: &GpuHost, facts: &EngineFacts) -> EngineGpus {
    let kind = EngineKind::Docker;
    let name = docker_name(os, facts);
    if os == Os::Mac {
        return EngineGpus::new(
            kind,
            name,
            Readiness::Unsupported,
            "Docker runs containers in a Linux VM on a Mac, and the VM has no GPU. Podman machines on krunkit can give containers this Mac's GPU.",
        );
    }
    if !facts.running {
        return not_running(kind, name, facts);
    }
    let nvidia_runtime = facts.runtimes.iter().any(|r| r == "nvidia");
    let nvidia_cdi = has_nvidia_cdi(&facts.cdi);
    let mut row;
    if os == Os::Windows && !facts.wsl {
        row = EngineGpus::new(kind, name, Readiness::Unknown, "Docker runs on another computer here, so this PC's GPUs don't apply to it.");
        if nvidia_runtime {
            row.summary.push_str(" It has NVIDIA's runtime, so --gpus may work there.");
            row.all = true;
            row.driver = Some(GpuDriver::Nvidia);
            row.apis = vec![GpuApi::Cuda];
            row.check = cuda_check(facts);
        }
        return row;
    }
    if os == Os::Linux && facts.desktop {
        return EngineGpus::new(
            kind,
            name,
            Readiness::Unsupported,
            "Docker Desktop runs containers in a VM with no GPU. Docker Engine without Docker Desktop can use this computer's GPUs.",
        );
    }
    let nvidia: Vec<&Gpu> = host.nvidia().collect();
    let in_distro = facts.distro.as_deref().map(|d| format!(" in {d}")).unwrap_or_default();
    // Docker Desktop on Windows brings NVIDIA's toolkit itself.
    let cuda_ready = !nvidia.is_empty() && (os != Os::Windows || host.wsl_cuda) && (nvidia_runtime || nvidia_cdi || (facts.desktop && os == Os::Windows));
    if cuda_ready {
        row = EngineGpus::new(
            kind,
            name,
            Readiness::Ready,
            format!("Containers get {} through NVIDIA's container toolkit, with CUDA.", GpuHost::named(nvidia.iter().copied())),
        );
        row.apis = if facts.wsl { vec![GpuApi::Cuda, GpuApi::Directx] } else { vec![GpuApi::Cuda] };
        row.all = true;
        let cdi_only = !nvidia_runtime && !facts.desktop && nvidia_cdi;
        row.driver = Some(if cdi_only { GpuDriver::Cdi } else { GpuDriver::Nvidia });
        if facts.wsl {
            row.choose_note = Some(WSL_ONE_GPU.into());
        } else {
            row.choices = if cdi_only { cdi_choices(host, &facts.cdi) } else { nvidia_choices(host) };
        }
        row.check = cuda_check(facts);
    } else if !nvidia.is_empty() && !(os == Os::Windows && !host.wsl_cuda) {
        row = EngineGpus::new(
            kind,
            name,
            Readiness::Setup,
            format!(
                "This computer has {}, and Docker Engine needs NVIDIA's container toolkit{in_distro} to give it to containers.",
                GpuHost::named(nvidia.iter().copied())
            ),
        );
        let configured = nvidia_runtime;
        row.checklist = vec![
            item("driver", "NVIDIA's driver", Some(true), format!("nvidia-smi sees {}.", GpuHost::named(nvidia.iter().copied())), None),
            item(
                "toolkit",
                format!("Install NVIDIA's container toolkit{in_distro}"),
                Some(facts.toolkit.is_some() || configured),
                format!("Follow NVIDIA's install guide for your distribution: {TOOLKIT_GUIDE}"),
                None,
            ),
            item(
                "runtime",
                "Let Docker use it",
                Some(configured),
                "Adds NVIDIA's runtime to Docker's daemon.json.",
                Some("sudo nvidia-ctk runtime configure --runtime=docker".into()),
            ),
            item("restart", "Restart Docker", Some(configured), "Docker reads the new runtime when it starts.", Some("sudo systemctl restart docker".into())),
        ];
        if facts.wsl {
            row.apis = vec![GpuApi::Directx];
            row.all = true;
            row.driver = Some(GpuDriver::Directx);
            row.notes.push("Until then, All gives containers DirectX 12 through /dev/dxg.".into());
        }
        row.check = cuda_check(facts);
    } else if facts.wsl && !usable(host).is_empty() {
        let gpus = usable(host);
        let why = if nvidia.is_empty() {
            "Docker passes GPUs with NVIDIA's container toolkit, which needs an NVIDIA GPU."
        } else {
            "NVIDIA's driver on this PC doesn't give WSL its CUDA libraries, so NVIDIA's container toolkit can't pass the GPU."
        };
        row = EngineGpus::new(
            kind,
            name,
            Readiness::Ready,
            format!("{why} Containers get {} through DirectX 12 instead: /dev/dxg and WSL's Direct3D 12 libraries.", GpuHost::named(gpus.iter().copied())),
        );
        row.apis = vec![GpuApi::Directx];
        row.all = true;
        row.driver = Some(GpuDriver::Directx);
        row.choose_note = Some(WSL_ONE_GPU.replace(" To use one, set CUDA_VISIBLE_DEVICES in the container.", ""));
        row.check = CheckPlan::Directx;
    } else if os == Os::Linux && !host.render_nodes.is_empty() {
        let gpus = usable(host);
        row = EngineGpus::new(
            kind,
            name,
            Readiness::Ready,
            format!("Containers get {} through /dev/dri, for VA-API, Vulkan and OpenGL.", GpuHost::named(gpus.iter().copied())),
        );
        row.apis = vec![GpuApi::Dri];
        row.all = true;
        row.driver = Some(GpuDriver::Dri);
        row.check = CheckPlan::None { reason: "Check GPU runs nvidia-smi, which needs an NVIDIA GPU.".into() };
    } else {
        row = EngineGpus::new(kind, name, Readiness::NoGpu, "This computer has no GPU Docker can give containers.");
    }
    if facts.cdi.iter().any(|d| d == "docker.com/gpu=webgpu") {
        row.notes.push("Docker Desktop also offers docker.com/gpu=webgpu, a WebGPU device for apps built with Docker's libwebgpu.".into());
    }
    row.vm = facts.distro.clone().or_else(|| (facts.desktop && facts.wsl).then(|| "docker-desktop".to_string()));
    row
}

fn podman(os: Os, host: &GpuHost, facts: &EngineFacts) -> EngineGpus {
    let kind = EngineKind::Podman;
    let name = "Podman";
    if !facts.running {
        return not_running(kind, name.into(), facts);
    }
    let machine = facts.machine.clone().unwrap_or_else(|| "podman-machine-default".into());
    let ssh = |command: &str| Some(format!("podman machine ssh {machine} \"{command}\""));
    let nvidia: Vec<&Gpu> = host.nvidia().collect();
    let cdi: Vec<String> = if os == Os::Linux { host.cdi.iter().chain(&facts.cdi).cloned().collect() } else { facts.cdi.clone() };
    let mut row;
    match os {
        Os::Mac => {
            if facts.vm_type.as_deref() == Some("libkrun") {
                row = EngineGpus::new(
                    kind,
                    name,
                    Readiness::Ready,
                    format!("The machine runs on krunkit, so containers get {} through Vulkan (Venus) with /dev/dri.", GpuHost::named(usable(host))),
                );
                row.apis = vec![GpuApi::Vulkan];
                row.all = true;
                row.driver = Some(GpuDriver::Dri);
                row.check = CheckPlan::None {
                    reason: "Check GPU runs nvidia-smi, which needs an NVIDIA GPU. Run vulkaninfo in a container to see the Mac's GPU.".into(),
                };
            } else {
                row = EngineGpus::new(
                    kind,
                    name,
                    Readiness::Setup,
                    "Podman machines on Apple's hypervisor give containers no GPU. A machine on krunkit gives them the Mac's GPU through Vulkan.",
                );
                row.checklist = vec![item(
                    "machine",
                    "Make a machine on krunkit",
                    Some(false),
                    "Podman makes its machines with the provider CONTAINERS_MACHINE_PROVIDER names. Then run containers with /dev/dri, which Quayside passes when GPUs is All.",
                    Some("CONTAINERS_MACHINE_PROVIDER=libkrun podman machine init --now".into()),
                )];
            }
            return row;
        }
        Os::Windows if !nvidia.is_empty() && host.wsl_cuda && has_nvidia_cdi(&cdi) => {
            row = EngineGpus::new(kind, name, Readiness::Ready, format!("Containers get {} through CDI, with CUDA.", GpuHost::named(nvidia.iter().copied())));
            row.apis = vec![GpuApi::Cuda, GpuApi::Directx];
            row.all = true;
            row.driver = Some(GpuDriver::Cdi);
            row.choose_note = Some(WSL_ONE_GPU.into());
            row.check = cuda_check(facts);
        }
        Os::Windows if !nvidia.is_empty() && host.wsl_cuda => {
            row = EngineGpus::new(
                kind,
                name,
                Readiness::Setup,
                format!(
                    "This PC has {}, and the {machine} machine needs NVIDIA's container toolkit to give it to containers.",
                    GpuHost::named(nvidia.iter().copied())
                ),
            );
            row.checklist = vec![
                item(
                    "driver",
                    "NVIDIA's driver gives WSL its CUDA libraries",
                    Some(facts.vm_cuda != Some(false)),
                    format!("The machine finds them in /usr/lib/wsl/lib, from {}.", super::WSL_LIB),
                    None,
                ),
                item(
                    "toolkit",
                    "Install NVIDIA's container toolkit in the machine",
                    Some(facts.toolkit.is_some()),
                    "Adds NVIDIA's package repository to the machine, then installs nvidia-container-toolkit.",
                    ssh(
                        "curl -s -L https://nvidia.github.io/libnvidia-container/stable/rpm/nvidia-container-toolkit.repo | sudo tee /etc/yum.repos.d/nvidia-container-toolkit.repo && sudo yum install -y nvidia-container-toolkit",
                    ),
                ),
                item(
                    "cdi",
                    "Describe the GPU to Podman with CDI",
                    Some(has_nvidia_cdi(&cdi)),
                    "Writes a CDI spec that names nvidia.com/gpu=all for Podman.",
                    ssh("sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml"),
                ),
                item("verify", "Check GPU", None, "Runs nvidia-smi in a container to prove it.", None),
            ];
            row.apis = vec![GpuApi::Directx];
            row.all = true;
            row.driver = Some(GpuDriver::Directx);
            row.notes.push("Until then, All gives containers DirectX 12 through /dev/dxg.".into());
            row.check = cuda_check(facts);
        }
        Os::Windows if !usable(host).is_empty() => {
            let gpus = usable(host);
            let why = if nvidia.is_empty() {
                "Podman passes NVIDIA GPUs through CDI, which needs an NVIDIA GPU."
            } else {
                "NVIDIA's driver on this PC doesn't give WSL its CUDA libraries."
            };
            row = EngineGpus::new(
                kind,
                name,
                Readiness::Ready,
                format!("{why} Containers get {} through DirectX 12 instead: /dev/dxg and WSL's Direct3D 12 libraries.", GpuHost::named(gpus.iter().copied())),
            );
            row.apis = vec![GpuApi::Directx];
            row.all = true;
            row.driver = Some(GpuDriver::Directx);
            row.choose_note = Some(WSL_ONE_GPU.replace(" To use one, set CUDA_VISIBLE_DEVICES in the container.", ""));
            row.check = CheckPlan::Directx;
        }
        Os::Linux if !nvidia.is_empty() && has_nvidia_cdi(&cdi) => {
            row = EngineGpus::new(kind, name, Readiness::Ready, format!("Containers get {} through CDI, with CUDA.", GpuHost::named(nvidia.iter().copied())));
            row.apis = vec![GpuApi::Cuda];
            row.all = true;
            row.driver = Some(GpuDriver::Cdi);
            row.choices = cdi_choices(host, &cdi);
            row.check = cuda_check(facts);
        }
        Os::Linux if !nvidia.is_empty() => {
            row = EngineGpus::new(
                kind,
                name,
                Readiness::Setup,
                format!(
                    "This computer has {}, and Podman needs a CDI spec for it, which NVIDIA's container toolkit writes.",
                    GpuHost::named(nvidia.iter().copied())
                ),
            );
            row.checklist = vec![
                item("driver", "NVIDIA's driver", Some(true), format!("nvidia-smi sees {}.", GpuHost::named(nvidia.iter().copied())), None),
                item(
                    "toolkit",
                    "Install NVIDIA's container toolkit",
                    Some(facts.toolkit.is_some()),
                    format!("Follow NVIDIA's install guide for your distribution: {TOOLKIT_GUIDE}"),
                    None,
                ),
                item(
                    "cdi",
                    "Describe the GPU to Podman with CDI",
                    Some(false),
                    "Writes a CDI spec that names nvidia.com/gpu=all and each GPU.",
                    Some("sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml".into()),
                ),
                item("verify", "Check GPU", None, "Runs nvidia-smi in a container to prove it.", None),
            ];
            row.check = cuda_check(facts);
        }
        Os::Linux if !host.render_nodes.is_empty() => {
            row = EngineGpus::new(
                kind,
                name,
                Readiness::Ready,
                format!("Containers get {} through /dev/dri, for VA-API, Vulkan and OpenGL.", GpuHost::named(usable(host))),
            );
            row.apis = vec![GpuApi::Dri];
            row.all = true;
            row.driver = Some(GpuDriver::Dri);
            row.check = CheckPlan::None { reason: "Check GPU runs nvidia-smi, which needs an NVIDIA GPU.".into() };
        }
        _ => row = EngineGpus::new(kind, name, Readiness::NoGpu, "This computer has no GPU Podman can give containers."),
    }
    row.vm = facts.machine.clone();
    row
}

// ───────────── Asking each engine ─────────────

/// Docker's runtimes, its CDI devices (Docker 28.2 and later list them), whether it's Docker
/// Desktop, and whether its Linux runs in WSL 2, from `docker info --format '{{json .}}'`.
pub fn docker_info(json: &str, facts: &mut EngineFacts) {
    let value: Value = serde_json::from_str(json.trim()).unwrap_or_default();
    let mut runtimes: Vec<String> = value.get("Runtimes").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
    runtimes.sort();
    facts.runtimes = runtimes;
    facts.cdi = value
        .get("DiscoveredDevices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("Source").and_then(Value::as_str) == Some("cdi"))
        .filter_map(|d| d.get("ID").and_then(Value::as_str).map(str::to_string))
        .filter(|id| is_cdi_name(id))
        .collect();
    facts.desktop = value.get("OperatingSystem").and_then(Value::as_str) == Some("Docker Desktop");
    facts.wsl = value.get("KernelVersion").and_then(Value::as_str).is_some_and(|k| k.to_ascii_lowercase().contains("microsoft") || k.contains("WSL"));
}

/// The machine Podman runs on, and its provider, from `podman machine list --format json`: the
/// running one first.
pub fn podman_machine(list: &str) -> Option<(String, bool, Option<String>)> {
    let records = engine::json_records(list);
    let pick = records
        .iter()
        .find(|r| engine::field(r, "Running").as_deref() == Some("true"))
        .or_else(|| records.iter().find(|r| engine::field(r, "Default").as_deref() == Some("true")))
        .or(records.first())?;
    let name = engine::field(pick, "Name")?.trim_end_matches('*').to_string();
    Some((name, engine::field(pick, "Running").as_deref() == Some("true"), engine::field(pick, "VMType").map(|v| v.to_ascii_lowercase())))
}

/// What a Podman machine has for NVIDIA GPUs. A fixed script: nothing in it comes from the user.
pub const MACHINE_PROBE: &str = "command -v nvidia-ctk >/dev/null 2>&1 && echo \"toolkit=$(nvidia-ctk --version 2>/dev/null | head -n1)\"; [ -e /usr/lib/wsl/lib/libcuda.so.1 ] && echo wsl-cuda=yes; [ -e /dev/dxg ] && echo dxg=yes; nvidia-ctk cdi list 2>/dev/null | grep '=' | sed 's/^/cdi=/'; exit 0";

/// Reads `MACHINE_PROBE`'s output.
pub fn machine_probe(out: &str, facts: &mut EngineFacts) {
    let mut cuda = false;
    for line in out.lines().map(str::trim) {
        match line.split_once('=') {
            Some(("toolkit", version)) if !version.trim().is_empty() => facts.toolkit = Some(version.trim().to_string()),
            Some(("wsl-cuda", _)) => cuda = true,
            Some(("cdi", name)) if is_cdi_name(name.trim()) && !facts.cdi.iter().any(|c| c == name.trim()) => facts.cdi.push(name.trim().to_string()),
            _ => {}
        }
    }
    facts.vm_cuda = Some(cuda);
}

fn toolkit_here() -> Option<String> {
    cli::find_executable("nvidia-ctk", &["/usr/bin/nvidia-ctk"]).map(|p| p.display().to_string())
}

/// Asks the engine what it knows about GPUs. Anything it can't say is left out, so the row says
/// less rather than guess.
pub async fn gather(b: &Backend, host: &GpuHost) -> EngineFacts {
    let mut facts = EngineFacts { running: true, ..EngineFacts::default() };
    match b.kind {
        EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => {}
        EngineKind::Docker => {
            match b.run(strings(&["info", "--format", "{{json .}}"]), QUERY_TIMEOUT).await {
                Ok(out) => docker_info(&out, &mut facts),
                Err(e) => {
                    facts.running = false;
                    facts.reason = Some(e.to_string());
                    return facts;
                }
            }
            facts.distro = wsl::distro_of(&b.prefix).map(str::to_string);
            if host.has_nvidia() && !facts.runtimes.iter().any(|r| r == "nvidia") {
                facts.toolkit = match &facts.distro {
                    Some(distro) => cli::run(&b.exe, &strings(&["-d", distro, "--exec", "nvidia-ctk", "--version"]), QUERY_TIMEOUT)
                        .await
                        .ok()
                        .and_then(|o| o.lines().next().map(str::to_string)),
                    None if Os::HERE == Os::Linux => toolkit_here(),
                    None => None,
                };
            }
        }
        EngineKind::Podman => {
            // Podman runs containers itself on Linux, and in a machine elsewhere.
            if Os::HERE == Os::Linux {
                facts.toolkit = toolkit_here();
            } else {
                let list = b.run(strings(&["machine", "list", "--format", "json"]), QUERY_TIMEOUT).await.unwrap_or_default();
                match podman_machine(&list) {
                    Some((machine, running, vm_type)) => {
                        facts.running = running;
                        if !running {
                            facts.reason = Some(format!("The {machine} machine isn't running."));
                        }
                        facts.vm_type = vm_type;
                        if running
                            && host.has_nvidia()
                            && Os::HERE == Os::Windows
                            && let Ok(machine) = cli::operand(&machine, "machine")
                            && let Ok(out) = b.run(vec!["machine".into(), "ssh".into(), machine, MACHINE_PROBE.into()], Duration::from_secs(60)).await
                        {
                            machine_probe(&out, &mut facts);
                        }
                        facts.machine = Some(machine);
                    }
                    None => {
                        facts.running = false;
                        facts.reason = Some("Podman has no machine to run containers in yet.".into());
                    }
                }
            }
        }
    }
    if facts.running && host.has_nvidia() && b.kind != EngineKind::Apple {
        facts.check_image = b.inspect(ObjectType::Image, CUDA_IMAGE).await.is_ok();
    }
    facts
}

// ───────────── Status, kept a minute ─────────────

const KEEP: Duration = Duration::from_secs(60);
static STATUS: Mutex<Option<HashMap<EngineKind, (Instant, EngineGpus)>>> = Mutex::new(None);
type Found = HashMap<EngineKind, (Instant, Result<Backend, String>)>;
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// The engine's backend: the active one, or another that's ready now (found again after a minute).
pub async fn backend(state: &AppState, engine: EngineKind, refresh: bool) -> Result<Backend, String> {
    if let Ok(backend) = state.backend_for(engine) {
        return Ok(backend);
    }
    if !refresh
        && let Some((at, found)) = FOUND.lock_safe().as_ref().and_then(|all| all.get(&engine)).cloned()
        && at.elapsed() < KEEP
    {
        return found;
    }
    let detection = engine::detect(engine).await;
    let found = match detection.backend().filter(|_| detection.state.is_ready()) {
        Some(backend) => Ok(backend),
        None => Err(detection.state.summary()),
    };
    FOUND.lock_safe().get_or_insert_with(HashMap::new).insert(engine, (Instant::now(), found.clone()));
    found
}

/// The engine's row, kept a minute unless `refresh`.
pub async fn status(state: &AppState, engine: EngineKind, refresh: bool) -> EngineGpus {
    if !refresh
        && let Some((at, row)) = STATUS.lock_safe().as_ref().and_then(|all| all.get(&engine)).cloned()
        && at.elapsed() < KEEP
    {
        return row;
    }
    let host = super::host().await;
    let facts = match engine {
        EngineKind::Apple => EngineFacts { running: true, ..EngineFacts::default() },
        _ => match backend(state, engine, refresh).await {
            Ok(b) => gather(&b, &host).await,
            Err(reason) => EngineFacts { running: false, reason: Some(reason), ..EngineFacts::default() },
        },
    };
    let row = readiness(engine, Os::HERE, &host, &facts);
    STATUS.lock_safe().get_or_insert_with(HashMap::new).insert(engine, (Instant::now(), row.clone()));
    row
}

/// The row for a backend in hand, for preflight and agents.
pub async fn for_backend(b: &Backend) -> EngineGpus {
    if let Some((at, row)) = STATUS.lock_safe().as_ref().and_then(|all| all.get(&b.kind)).cloned()
        && at.elapsed() < KEEP
    {
        return row;
    }
    let host = super::host().await;
    let facts = gather(b, &host).await;
    let row = readiness(b.kind, Os::HERE, &host, &facts);
    STATUS.lock_safe().get_or_insert_with(HashMap::new).insert(b.kind, (Instant::now(), row.clone()));
    row
}

/// Forgets an engine's row, so the next read asks it again.
pub fn forget(engine: EngineKind) {
    if let Some(all) = STATUS.lock_safe().as_mut() {
        all.remove(&engine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::gpu::Vendor;

    fn gpu(vendor: Vendor, name: &str, index: Option<u32>) -> Gpu {
        Gpu {
            id: index.map(|i| format!("GPU-{i}")).unwrap_or_else(|| format!("luid:{name}")),
            vendor,
            name: name.into(),
            memory_bytes: Some(8 << 30),
            shared_bytes: None,
            driver: None,
            integrated: vendor != Vendor::Nvidia,
            index,
            uuid: index.map(|i| format!("GPU-{i}")),
        }
    }

    /// This project's test PC: an AMD Radeon 860M, no NVIDIA driver.
    fn amd() -> GpuHost {
        GpuHost { gpus: vec![gpu(Vendor::Amd, "AMD Radeon(TM) 860M Graphics", None)], ..GpuHost::default() }
    }

    fn nvidia(wsl_cuda: bool) -> GpuHost {
        GpuHost {
            gpus: vec![gpu(Vendor::Nvidia, "NVIDIA GeForce RTX 4090", Some(0)), gpu(Vendor::Nvidia, "NVIDIA GeForce RTX 3060", Some(1))],
            cuda: Some("13.0".into()),
            wsl_cuda,
            ..GpuHost::default()
        }
    }

    fn running() -> EngineFacts {
        EngineFacts { running: true, ..EngineFacts::default() }
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gpu").join(name)).unwrap()
    }

    fn docker_desktop() -> EngineFacts {
        let mut facts = running();
        docker_info(&fixture("docker-info-desktop.json"), &mut facts);
        facts
    }

    #[test]
    fn docker_info_says_runtimes_cdi_and_wsl() {
        let facts = docker_desktop();
        assert_eq!(facts.runtimes, ["io.containerd.runc.v2", "nvidia", "runc"]);
        assert_eq!(facts.cdi, ["docker.com/gpu=webgpu"]);
        assert!(facts.desktop && facts.wsl);
        let mut linux = running();
        docker_info(r#"{"OperatingSystem":"Ubuntu 24.04.3 LTS","KernelVersion":"6.8.0-90-generic","Runtimes":{"runc":{}}}"#, &mut linux);
        assert!(!linux.desktop && !linux.wsl && linux.cdi.is_empty());
    }

    #[test]
    fn on_an_amd_pc_wsl_engines_give_directx_and_say_why_not_cuda() {
        let host = amd();
        let w = readiness(EngineKind::Wslc, Os::Windows, &host, &running());
        assert_eq!((w.state, w.apis.as_slice(), w.all, w.driver), (Readiness::Ready, &[GpuApi::Directx][..], true, None));
        assert_eq!(w.summary, "Containers get the AMD Radeon(TM) 860M Graphics through DirectX 12 with --gpus all. CUDA needs an NVIDIA GPU.");
        assert_eq!(w.check, CheckPlan::Directx, "nothing to pull without NVIDIA");
        assert!(w.choices.is_empty() && w.choose_note.as_deref() == Some("WSL Containers gives a container every GPU or none."));

        let d = readiness(EngineKind::Docker, Os::Windows, &host, &docker_desktop());
        assert_eq!((d.name.as_str(), d.state, d.driver), ("Docker Desktop", Readiness::Ready, Some(GpuDriver::Directx)));
        assert!(d.summary.starts_with("Docker passes GPUs with NVIDIA's container toolkit, which needs an NVIDIA GPU. Containers get the AMD Radeon(TM) 860M Graphics through DirectX 12 instead"), "{}", d.summary);
        assert!(d.notes.iter().any(|n| n.contains("docker.com/gpu=webgpu")));
        assert_eq!(d.check, CheckPlan::Directx);

        let p = readiness(EngineKind::Podman, Os::Windows, &host, &EngineFacts { machine: Some("podman-machine-default".into()), ..running() });
        assert_eq!((p.state, p.driver), (Readiness::Ready, Some(GpuDriver::Directx)));
    }

    #[test]
    fn windows_containers_get_every_gpu_through_directx_and_cant_be_checked_with_a_linux_image() {
        let w = readiness(EngineKind::WindowsContainers, Os::Windows, &amd(), &running());
        assert_eq!((w.state, w.apis.as_slice(), w.all, w.driver), (Readiness::Ready, &[GpuApi::Directx][..], true, Some(GpuDriver::Directx)));
        assert!(w.summary.contains("Hyper-V isolation get none"), "{}", w.summary);
        assert!(matches!(&w.check, CheckPlan::None { reason } if reason.contains("Linux image")), "{:?}", w.check);
        assert_eq!(w.choose_note.as_deref(), Some(WINDOWS_ALL_OR_NONE));
        assert_eq!(GpuApi::Directx.label_on(EngineKind::WindowsContainers), "DirectX through the GPU's device class");
        assert_eq!(GpuApi::Directx.label_on(EngineKind::Wslc), "DirectX 12 through WSL");

        let none = readiness(EngineKind::WindowsContainers, Os::Windows, &GpuHost::default(), &running());
        assert_eq!((none.state, none.all), (Readiness::NoGpu, false));
        let stopped = readiness(EngineKind::WindowsContainers, Os::Windows, &amd(), &EngineFacts::default());
        assert_eq!(stopped.state, Readiness::NotRunning);
    }

    #[test]
    fn with_nvidia_in_wsl_every_engine_offers_cuda() {
        let host = nvidia(true);
        let w = readiness(EngineKind::Wslc, Os::Windows, &host, &EngineFacts { check_image: true, ..running() });
        assert_eq!((w.state, w.apis.as_slice()), (Readiness::Ready, &[GpuApi::Cuda, GpuApi::Directx][..]));
        assert!(w.summary.contains("CUDA on the NVIDIA GeForce RTX 4090 and the NVIDIA GeForce RTX 3060"), "{}", w.summary);
        assert!(matches!(&w.check, CheckPlan::Cuda { present: true, bytes, .. } if *bytes == CUDA_IMAGE_BYTES));

        let d = readiness(EngineKind::Docker, Os::Windows, &host, &docker_desktop());
        assert_eq!((d.state, d.driver, d.all), (Readiness::Ready, Some(GpuDriver::Nvidia), true));
        assert!(d.choices.is_empty() && d.choose_note.as_deref() == Some(WSL_ONE_GPU), "WSL can't pick one GPU");
        assert!(matches!(d.check, CheckPlan::Cuda { present: false, .. }));
    }

    #[test]
    fn nvidia_without_wsl_libraries_still_gets_directx() {
        let host = nvidia(false);
        let w = readiness(EngineKind::Wslc, Os::Windows, &host, &running());
        assert_eq!((w.apis.as_slice(), &w.check), (&[GpuApi::Directx][..], &CheckPlan::Directx));
        assert!(w.notes[0].contains("Update the driver"));
        let d = readiness(EngineKind::Docker, Os::Windows, &host, &docker_desktop());
        assert_eq!((d.state, d.driver), (Readiness::Ready, Some(GpuDriver::Directx)));
        assert!(d.summary.contains("doesn't give WSL its CUDA libraries"), "{}", d.summary);
    }

    #[test]
    fn podman_machines_without_the_toolkit_get_a_checklist() {
        let host = nvidia(true);
        let mut facts = EngineFacts { machine: Some("podman-machine-default".into()), ..running() };
        machine_probe("wsl-cuda=yes\ndxg=yes\n", &mut facts);
        let p = readiness(EngineKind::Podman, Os::Windows, &host, &facts);
        assert_eq!(p.state, Readiness::Setup);
        let done: Vec<(&str, Option<bool>)> = p.checklist.iter().map(|i| (i.id, i.done)).collect();
        assert_eq!(done, [("driver", Some(true)), ("toolkit", Some(false)), ("cdi", Some(false)), ("verify", None)]);
        assert!(p.checklist[1].command.as_deref().unwrap().starts_with(
            "podman machine ssh podman-machine-default \"curl -s -L https://nvidia.github.io/libnvidia-container/stable/rpm/nvidia-container-toolkit.repo"
        ));
        assert_eq!(
            p.checklist[2].command.as_deref(),
            Some("podman machine ssh podman-machine-default \"sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml\"")
        );
        assert_eq!(p.driver, Some(GpuDriver::Directx), "DirectX meanwhile");

        // MACHINE_PROBE prefixes each device `nvidia-ctk cdi list` prints with cdi=.
        let listed: String = fixture("nvidia-ctk-cdi-list.txt").lines().filter(|l| l.contains('=')).map(|l| format!("cdi={l}\n")).collect();
        machine_probe(&format!("toolkit=NVIDIA Container Toolkit CLI version 1.18.1\nwsl-cuda=yes\n{listed}"), &mut facts);
        assert_eq!(facts.cdi, ["nvidia.com/gpu=0", "nvidia.com/gpu=GPU-cb95705e-08f6-ce0e-6472-206e27afae06", "nvidia.com/gpu=all"]);
        let ready = readiness(EngineKind::Podman, Os::Windows, &host, &facts);
        assert_eq!((ready.state, ready.driver, ready.apis.as_slice()), (Readiness::Ready, Some(GpuDriver::Cdi), &[GpuApi::Cuda, GpuApi::Directx][..]));
    }

    #[test]
    fn on_linux_cdi_devices_become_choices() {
        let host = GpuHost {
            cdi: vec!["nvidia.com/gpu=0".into(), "nvidia.com/gpu=1".into(), "nvidia.com/gpu=all".into(), "nvidia.com/gpu=0:1".into()],
            ..nvidia(false)
        };
        let p = readiness(EngineKind::Podman, Os::Linux, &host, &running());
        assert_eq!((p.state, p.driver), (Readiness::Ready, Some(GpuDriver::Cdi)));
        let ids: Vec<&str> = p.choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["nvidia.com/gpu=0", "nvidia.com/gpu=1"], "no all, no MIG slices");
        assert_eq!(p.choices[0].label, "NVIDIA GeForce RTX 4090 (nvidia.com/gpu=0)");

        let none = readiness(EngineKind::Podman, Os::Linux, &nvidia(false), &EngineFacts { toolkit: Some("/usr/bin/nvidia-ctk".into()), ..running() });
        assert_eq!(none.state, Readiness::Setup);
        assert_eq!(none.checklist.iter().map(|i| i.done).collect::<Vec<_>>(), [Some(true), Some(true), Some(false), None]);

        let mut linux = running();
        docker_info(r#"{"OperatingSystem":"Ubuntu 24.04.3 LTS","KernelVersion":"6.8.0-90-generic","Runtimes":{"nvidia":{},"runc":{}}}"#, &mut linux);
        let d = readiness(EngineKind::Docker, Os::Linux, &nvidia(false), &linux);
        assert_eq!((d.state, d.driver), (Readiness::Ready, Some(GpuDriver::Nvidia)));
        assert_eq!(d.choices.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["0", "1"], "Docker takes indexes");
    }

    #[test]
    fn docker_on_linux_without_the_toolkit_lists_its_steps() {
        let mut facts = running();
        docker_info(r#"{"OperatingSystem":"Fedora Linux 43","KernelVersion":"6.17.1-300.fc43.x86_64","Runtimes":{"runc":{}}}"#, &mut facts);
        let d = readiness(EngineKind::Docker, Os::Linux, &nvidia(false), &facts);
        assert_eq!(d.state, Readiness::Setup);
        assert_eq!(
            d.checklist.iter().map(|i| i.command.as_deref()).collect::<Vec<_>>(),
            [None, None, Some("sudo nvidia-ctk runtime configure --runtime=docker"), Some("sudo systemctl restart docker")]
        );
        assert!(!d.all, "nothing to give until it's set up");
        assert!(d.checklist[1].detail.contains(TOOLKIT_GUIDE));
    }

    #[test]
    fn linux_gpus_without_nvidia_go_through_dev_dri() {
        let host =
            GpuHost { gpus: vec![gpu(Vendor::Amd, "AMD Radeon RX 7800 XT", None)], render_nodes: vec!["/dev/dri/renderD128".into()], ..GpuHost::default() };
        let d = readiness(EngineKind::Docker, Os::Linux, &host, &running());
        assert_eq!((d.state, d.driver, d.apis.as_slice()), (Readiness::Ready, Some(GpuDriver::Dri), &[GpuApi::Dri][..]));
        assert!(matches!(d.check, CheckPlan::None { .. }));
    }

    #[test]
    fn engines_that_cant_pass_gpus_say_why() {
        let a = readiness(EngineKind::Apple, Os::Mac, &GpuHost::default(), &running());
        assert_eq!((a.state, a.summary.as_str()), (Readiness::Unsupported, APPLE_REASON));
        let d = readiness(EngineKind::Docker, Os::Mac, &GpuHost::default(), &running());
        assert_eq!(d.state, Readiness::Unsupported);
        let mut desktop = running();
        docker_info(r#"{"OperatingSystem":"Docker Desktop","KernelVersion":"6.10.14-linuxkit","Runtimes":{"runc":{}}}"#, &mut desktop);
        assert_eq!(readiness(EngineKind::Docker, Os::Linux, &nvidia(false), &desktop).state, Readiness::Unsupported, "Docker Desktop's VM on Linux");
        let mut remote = running();
        docker_info(r#"{"OperatingSystem":"Ubuntu 22.04.5 LTS","KernelVersion":"5.15.0-1084-azure","Runtimes":{"runc":{}}}"#, &mut remote);
        assert_eq!(readiness(EngineKind::Docker, Os::Windows, &amd(), &remote).state, Readiness::Unknown, "a remote engine");
        let stopped = readiness(
            EngineKind::Podman,
            Os::Windows,
            &amd(),
            &EngineFacts { running: false, reason: Some("podman-machine-default is stopped.".into()), ..EngineFacts::default() },
        );
        assert_eq!(
            (stopped.state, stopped.summary.as_str()),
            (Readiness::NotRunning, "podman-machine-default is stopped. Start it to see what it can do with this computer's GPUs.")
        );
        let none = readiness(EngineKind::Wslc, Os::Windows, &GpuHost::default(), &running());
        assert_eq!(none.state, Readiness::NoGpu);
    }

    #[test]
    fn podman_on_a_mac_needs_krunkit() {
        let host = GpuHost { gpus: vec![gpu(Vendor::Apple, "Apple M3 Pro GPU", None)], ..GpuHost::default() };
        let applehv = readiness(EngineKind::Podman, Os::Mac, &host, &EngineFacts { vm_type: Some("applehv".into()), ..running() });
        assert_eq!(applehv.state, Readiness::Setup);
        assert!(applehv.checklist.iter().any(|i| i.command.as_deref() == Some("CONTAINERS_MACHINE_PROVIDER=libkrun podman machine init --now")));
        let krun = readiness(EngineKind::Podman, Os::Mac, &host, &EngineFacts { vm_type: Some("libkrun".into()), ..running() });
        assert_eq!((krun.state, krun.driver, krun.apis.as_slice()), (Readiness::Ready, Some(GpuDriver::Dri), &[GpuApi::Vulkan][..]));
    }

    #[test]
    fn podman_machine_lists_say_which_machine_and_provider() {
        let list = r#"[{"Name":"podman-machine-default*","Default":true,"Running":false,"VMType":"wsl"},{"Name":"gpu","Default":false,"Running":true,"VMType":"libkrun"}]"#;
        assert_eq!(podman_machine(list), Some(("gpu".into(), true, Some("libkrun".into()))));
        assert_eq!(
            podman_machine(r#"[{"Name":"podman-machine-default*","Default":true,"Running":false}]"#),
            Some(("podman-machine-default".into(), false, None))
        );
        assert_eq!(podman_machine("[]"), None);
    }
}
