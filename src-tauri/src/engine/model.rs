use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Wslc,
    Docker,
    Podman,
    /// Apple's `container`, which runs each Linux container in its own lightweight VM.
    Apple,
    /// Docker's Windows engine, which Quayside installs as a service of its own, running Windows
    /// containers beside the Linux engines (`engine::windows`). Behind the `windows-containers` flag.
    #[serde(rename = "windows")]
    WindowsContainers,
}

impl EngineKind {
    pub const ALL: [EngineKind; 5] = [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::Apple, EngineKind::WindowsContainers];

    /// The engines this OS can run: WSL Containers and Windows containers are Windows only, and
    /// Apple containers need a Mac with Apple silicon. Windows containers are listed only while
    /// their Labs flag is on (`engine::windows::listed`).
    pub const HERE: &[EngineKind] = if cfg!(windows) {
        &[EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::WindowsContainers]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &[EngineKind::Docker, EngineKind::Podman, EngineKind::Apple]
    } else {
        &[EngineKind::Docker, EngineKind::Podman]
    };

    pub fn display_name(self) -> &'static str {
        match self {
            EngineKind::Wslc => "WSL Containers",
            EngineKind::Docker => "Docker Engine",
            EngineKind::Podman => "Podman",
            EngineKind::Apple => "Apple Containers",
            EngineKind::WindowsContainers => "Windows Containers",
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EngineState {
    Missing { install_url: String },
    Outdated { version: String, minimum: String },
    SetupRequired { version: String, reason: String },
    Stopped { version: String, machine: String },
    Ready { version: String },
    Unreachable { version: Option<String>, reason: String },
}

impl EngineState {
    pub fn is_ready(&self) -> bool {
        matches!(self, EngineState::Ready { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            EngineState::Missing { .. } => "It isn't installed.".into(),
            EngineState::Outdated { version, minimum } => {
                format!("Version {version} is installed; {minimum} or later is required.")
            }
            EngineState::SetupRequired { reason, .. } => reason.clone(),
            EngineState::Stopped { machine, .. } => format!("{machine} is stopped."),
            EngineState::Ready { .. } => "It's ready.".into(),
            EngineState::Unreachable { reason, .. } => reason.clone(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub kind: EngineKind,
    pub display_name: &'static str,
    pub state: EngineState,
    pub executable: Option<String>,
    pub capabilities: Vec<Capability>,
    /// What on this PC stops a failed engine, and its fix.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker: Option<crate::host::Blocker>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "support", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Support {
    Available,
    Unsupported { reason: String },
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub feature: &'static str,
    #[serde(flatten)]
    pub support: Support,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Unknown,
}

impl ContainerState {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "created" | "configured" | "initialized" => Self::Created,
            "running" | "up" => Self::Running,
            "paused" => Self::Paused,
            "restarting" => Self::Restarting,
            "removing" => Self::Removing,
            "exited" | "stopped" => Self::Exited,
            "dead" => Self::Dead,
            _ => Self::Unknown,
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Starting,
    Healthy,
    Unhealthy,
}

impl Health {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "starting" | "health: starting" => Some(Self::Starting),
            "healthy" => Some(Self::Healthy),
            "unhealthy" => Some(Self::Unhealthy),
            _ => None,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortBinding {
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub command: Option<String>,
    pub state: ContainerState,
    pub health: Option<Health>,
    pub status: String,
    pub created_at: Option<i64>,
    pub ports: Vec<PortBinding>,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    /// Where the app's compose file lives, from Compose's own labels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose_file: Option<String>,
    /// Networks the container is attached to, by name.
    #[serde(default)]
    pub networks: Vec<String>,
    /// What a dev container's labels say it's for (`crate::devcontainers`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devcontainer: Option<DevLabels>,
}

/// A dev container's own labels, as VS Code and the Dev Container CLI write them.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DevLabels {
    /// `devcontainer.local_folder`: the folder on the computer that opened it.
    pub folder: String,
    /// `devcontainer.config_file`: its devcontainer.json. Containers from before the CLI wrote it
    /// have only the folder.
    pub config: Option<String>,
}

impl DevLabels {
    /// From the two labels; none without the folder.
    pub fn from_labels(folder: Option<String>, config: Option<String>) -> Option<DevLabels> {
        let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty())?;
        Some(DevLabels { folder, config: config.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()) })
    }
}

/// The Podman pod a container is in, as `podman ps` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodOf {
    pub pod: String,
    /// The container that holds the pod's namespaces, rather than one of yours.
    pub infra: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub id: String,
    pub repository: Option<String>,
    pub tag: Option<String>,
    pub size_bytes: Option<u64>,
    pub created_at: Option<i64>,
    pub containers: Option<u32>,
    /// Who pinned its repository, so Quayside won't delete it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<crate::pins::PinOwner>,
    /// The update it's kept for, while Quayside holds it so the update can be rolled back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<crate::pins::Hold>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    pub name: String,
    pub driver: String,
    pub mountpoint: Option<String>,
    pub created_at: Option<i64>,
    /// Where it came from (`engine::origin`).
    #[serde(flatten)]
    pub origin: Origin,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub internal: bool,
    pub ipv6: bool,
    pub builtin: bool,
    pub created_at: Option<i64>,
    /// Where it came from (`engine::origin`).
    #[serde(flatten)]
    pub origin: Origin,
}

/// Where a network or volume came from, read from its labels, or its name where the engine kept
/// none (`engine::origin`).
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    /// The Compose app that made it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// Part of Quayside's Kubernetes cluster in containers.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cluster: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContainerStats {
    pub id: String,
    pub name: String,
    /// `None` when the engine printed no reading (`--`, as Docker shows a container that's starting).
    pub cpu_percent: Option<f64>,
    pub memory_used_bytes: u64,
    pub memory_limit_bytes: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    pub block_read_bytes: u64,
    pub block_write_bytes: u64,
    pub pids: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineEvent {
    pub engine: EngineKind,
    pub generation: u64,
    pub object_type: String,
    pub action: String,
    pub id: String,
    pub name: Option<String>,
    pub time: Option<i64>,
    /// What the change timeline reads; the window doesn't need it.
    #[serde(skip)]
    pub details: EventDetails,
}

/// What a container event says beyond its action, from the actor's attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventDetails {
    /// The Compose app and service, from the container's labels. WSL Containers leaves labels out.
    pub project: Option<String>,
    pub service: Option<String>,
    pub image: Option<String>,
    pub exit_code: Option<i64>,
    /// `healthy` or `unhealthy`, for a health_status event.
    pub health: Option<String>,
    /// The name before a rename.
    pub old_name: Option<String>,
    /// When it happened, in milliseconds, where the engine gives more than whole seconds.
    pub time_ms: Option<i64>,
    /// For a dev container outside a Compose project, the name its timeline keeps it under
    /// (`crate::devcontainers::timeline_app`), so its history carries on across rebuilds.
    pub devcontainer: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LayerPhase {
    Queued,
    Downloading,
    Verifying,
    Extracting,
    Done,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LayerProgress {
    pub id: String,
    pub phase: LayerPhase,
    pub current_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullProgress {
    pub layers: Vec<LayerProgress>,
    pub message: Option<String>,
}

pub use super::logs::LogLine;
