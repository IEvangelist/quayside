//! Duplicate: a new container with another's settings, a new name and free host ports.
//!
//! The settings come from the engine's `inspect`, so the copy gets what the original was created
//! with rather than what a form can show: environment, command, entrypoint, mounts, networks,
//! limits, restart policy, health check, terminal, DNS, hosts, capabilities and the rest. Values the
//! image already provides are left to the image, as the Edit dialog does. Each published port keeps
//! its host address and moves to the next free host port. Named volumes are shared unless the user
//! gives the copy its own, empty or copied.
//!
//! WSL Containers' own `inspect` leaves out most of `HostConfig` and the terminal settings. Its
//! session daemon has them, but with ports and folders as WSL Containers' VM sees them, and without
//! the restart policy `wslc` applies itself, so those and the labels come from `wslc` and the rest
//! from the daemon.
//!
//! Moving to another engine reads `inspect` too (`migrate::spec_from_inspect`), but drops what
//! another engine may refuse and rewrites folder paths for it. A duplicate stays on the same engine,
//! so it keeps those settings and the engine's own paths.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{WSLC_METADATA_LABEL, container_name, session_docker};
use crate::engine::{
    ACTION_TIMEOUT, Backend, ContainerAction, EnvVar, HealthSpec, ObjectType, PortSpec, QUERY_TIMEOUT, RunSpec, VolumeSpec,
    error::{EngineError, EngineResult},
    gpus::{self, Gpus},
    hosts,
    model::*,
    strings,
    volumes::VolumeOp,
};
use crate::streams::{Signal, stream_lines};

/// One published port of the original, and the host port the copy gets.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPort {
    pub container_port: u16,
    pub protocol: String,
    /// The address the original publishes on, which the copy keeps. `None` is the engine's default.
    pub host_ip: Option<String>,
    /// The original's host port. `None` when the engine picked one.
    pub host_port: Option<u16>,
    /// A free host port for the copy, or `None` to let the engine pick one.
    pub suggested: Option<u16>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MountKind {
    /// A named volume.
    Volume,
    /// A folder on this computer.
    Bind,
    /// A volume the engine made for this container alone; the copy gets a fresh one.
    Anonymous,
    /// Memory; the copy starts with it empty.
    Tmpfs,
}

/// One mount of the original, as the copy gets it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedMount {
    pub kind: MountKind,
    /// The volume's name, or the folder as this computer names it. Empty for the others.
    pub source: String,
    pub target: String,
    pub read_only: bool,
    /// A free name for a volume of the copy's own, for a named volume.
    pub new_name: Option<String>,
}

/// One thing the copy has in common with the original, by key (`env`, `command`, `restart` and so
/// on), with what it is. The window labels the keys.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub key: &'static str,
    pub value: String,
}

/// What Duplicate will do, for the dialog to show before anything changes.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePlan {
    /// The original's name.
    pub source: String,
    /// What the copy runs: the original's image reference, or its image ID when the reference now
    /// names a different image.
    pub image: String,
    /// A free name for the copy.
    pub name: String,
    pub running: bool,
    /// The Compose app the original belongs to; the copy belongs to none.
    pub app: Option<String>,
    pub ports: Vec<PlannedPort>,
    pub mounts: Vec<PlannedMount>,
    /// The networks the copy joins.
    pub networks: Vec<String>,
    pub kept: Vec<Kept>,
    /// What the copy doesn't get, each with why.
    pub left_out: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MountMode {
    /// The copy mounts the same volume.
    Share,
    /// The copy gets a new volume with the original's files in it.
    Copy,
    /// The copy gets a new, empty volume.
    Empty,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VolumeChoice {
    /// The mount's path in the container.
    pub target: String,
    pub mode: MountMode,
    /// The new volume's name, for Copy and Empty.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PortChoice {
    pub container_port: u16,
    pub protocol: String,
    /// `None` lets the engine pick one.
    #[serde(default)]
    pub host_port: Option<u16>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateRequest {
    pub name: String,
    #[serde(default)]
    pub ports: Vec<PortChoice>,
    #[serde(default)]
    pub volumes: Vec<VolumeChoice>,
    #[serde(default)]
    pub start: bool,
    /// What the copy has that the original doesn't, from a Portability finding.
    #[serde(default)]
    pub changes: Changes,
}

/// Changes a copy gets that its original doesn't have: what a container's Portability tab asks for
/// with Duplicate with This Changed.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    /// Every port published on 127.0.0.1, so it opens on this computer only.
    #[serde(default)]
    pub loopback: bool,
    /// Settings the copy leaves out: `privileged`, `init`, `readOnly`, `securityOpt`, `sysctls`
    /// and `devices`.
    #[serde(default)]
    pub drop: Vec<String>,
    /// The copy's restart policy instead of the original's: `no`, `always`, `unless-stopped` or
    /// `on-failure`.
    #[serde(default)]
    pub restart: Option<String>,
}

/// Makes `changes` to a copy's settings, refusing any Quayside doesn't know.
pub fn apply_changes(spec: &mut RunSpec, changes: &Changes) -> EngineResult<()> {
    if changes.loopback {
        for port in &mut spec.ports {
            port.host_ip = Some("127.0.0.1".into());
        }
    }
    for setting in &changes.drop {
        match setting.as_str() {
            "privileged" => spec.privileged = false,
            "init" => spec.init = false,
            "readOnly" => spec.read_only = false,
            "securityOpt" => spec.security_opt.clear(),
            "sysctls" => spec.sysctls.clear(),
            "devices" => spec.devices.clear(),
            other => {
                let shown: String = other.chars().filter(|c| !c.is_control()).take(40).collect();
                return Err(EngineError::InvalidInput(format!("Duplicate can't leave out {shown}.")));
            }
        }
    }
    match changes.restart.as_deref() {
        None => {}
        Some("no") => spec.restart = None,
        Some(policy @ ("always" | "unless-stopped" | "on-failure")) => spec.restart = Some(policy.to_string()),
        Some(other) => {
            let shown: String = other.chars().filter(|c| !c.is_control()).take(40).collect();
            return Err(EngineError::InvalidInput(format!("{shown} isn't a restart policy.")));
        }
    }
    Ok(())
}

/// The original, read for copying.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub name: String,
    pub running: bool,
    pub app: Option<String>,
    /// The copy's settings, without a name.
    pub spec: RunSpec,
    /// Each mount, in the order `spec.volumes` and `spec.tmpfs` hold them.
    pub mounts: Vec<PlannedMount>,
    /// Networks to join after the copy is created, besides `spec.network`.
    pub networks: Vec<String>,
    pub kept: Vec<Kept>,
    pub left_out: Vec<String>,
}

// ───────────── Reading inspect ─────────────

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A list of strings, or one string as a list of one (Podman has given `Entrypoint` both ways).
fn texts(v: &Value, pointer: &str) -> Vec<String> {
    match v.pointer(pointer) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn number(v: &Value, pointer: &str) -> Option<f64> {
    v.pointer(pointer).and_then(Value::as_f64)
}

fn yes(v: &Value, pointer: &str) -> bool {
    v.pointer(pointer).and_then(Value::as_bool).unwrap_or(false)
}

fn pairs(v: &Value, pointer: &str) -> Vec<(String, String)> {
    v.pointer(pointer)
        .and_then(Value::as_object)
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect())
        .unwrap_or_default()
}

/// A duration in nanoseconds, or a string like `30s` (Podman has written both), as the engines'
/// flags take it.
fn duration(v: &Value, pointer: &str) -> Option<String> {
    match v.pointer(pointer)? {
        Value::Number(n) => {
            let nanos = n.as_u64().filter(|n| *n > 0)?;
            let millis = nanos / 1_000_000;
            Some(if millis % 1000 == 0 { format!("{}s", millis / 1000) } else { format!("{millis}ms") })
        }
        Value::String(s) if !s.trim().is_empty() && s.trim() != "0s" => Some(s.trim().to_string()),
        _ => None,
    }
}

/// `C:\…` for the folder a bind mount comes from, as people know it. Docker Desktop reports
/// `/run/desktop/mnt/host/c/…`, and engines in WSL `/mnt/c/…`; the engine's own path is what the
/// copy mounts.
pub fn shown_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("/run/desktop/mnt/host/") {
        let mut parts = rest.splitn(2, '/');
        if let Some(drive) = parts.next().filter(|d| d.len() == 1 && d.chars().all(|c| c.is_ascii_alphabetic())) {
            let tail = parts.next().unwrap_or_default().replace('/', "\\");
            return format!("{}:\\{tail}", drive.to_ascii_uppercase());
        }
    }
    crate::engine::windows_path(path)
}

/// A volume name the engine generated (64 hex digits) for an anonymous volume.
fn anonymous(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A device the GPU flags give a container again: NVIDIA's nodes, WSL's DirectX 12 device,
/// `/dev/dri`, or a CDI device name.
fn gpu_node(host: &str) -> bool {
    host.starts_with("/dev/nvidia") || host == gpus::DXG || host == gpus::DRI || host.starts_with("/dev/dri/") || gpus::is_cdi_name(host)
}

/// GPUs as the copy's list of what comes along has them: `all`, a count, or the devices' names.
fn gpus_kept(gpus: &Gpus) -> String {
    match gpus {
        Gpus::None => String::new(),
        Gpus::All => "all".into(),
        Gpus::Count(n) => n.to_string(),
        Gpus::Devices(ids) => ids.join(","),
    }
}

/// Labels the copy doesn't take: Compose's (the copy belongs to no app), WSL Containers' record of
/// the original's ports and folders, and Quayside's own markers. Quayside's hosts label becomes
/// `extra_hosts`, which writes it again where an engine needs it.
fn engine_label(key: &str) -> bool {
    key.starts_with("com.docker.compose.") || key == WSLC_METADATA_LABEL || key.starts_with("dev.quayside.")
}

/// Runtimes engines use when none is chosen.
const DEFAULT_RUNTIMES: [&str; 5] = ["runc", "crun", "io.containerd.runc.v2", "oci", "containerd"];

/// `/dev/shm`'s size when none is set: 64 MiB on Docker, and on Podman 64 MiB or 65,536,000 bytes
/// depending on how its version reads `65536k`.
const DEFAULT_SHM: [u64; 3] = [64 << 20, 65_536_000, 64_000_000];

/// A port's host address as the copy publishes on it: every address the engine reports for "any"
/// means the engine's default, which may itself be loopback.
fn host_ip(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim).filter(|ip| !ip.is_empty() && *ip != "0.0.0.0" && *ip != "::").map(str::to_string)
}

/// Published ports from `HostConfig.PortBindings` (what was asked for), or WSL Containers' `Ports`.
fn ports_of(c: &Value) -> Vec<PortSpec> {
    let bindings = c.pointer("/HostConfig/PortBindings").filter(|v| v.as_object().is_some_and(|o| !o.is_empty())).or_else(|| c.get("Ports"));
    let mut ports: Vec<PortSpec> = Vec::new();
    for (key, list) in bindings.and_then(Value::as_object).into_iter().flatten() {
        let (port, protocol) = key.split_once('/').unwrap_or((key.as_str(), "tcp"));
        let Ok(container_port) = port.parse::<u16>() else { continue };
        if !matches!(protocol, "tcp" | "udp") {
            continue;
        }
        for binding in list.as_array().into_iter().flatten() {
            let host_port = binding.get("HostPort").and_then(Value::as_str).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p > 0);
            let spec = PortSpec { host_ip: host_ip(binding.get("HostIp").and_then(Value::as_str)), host_port, container_port, protocol: protocol.to_string() };
            if !ports
                .iter()
                .any(|p| p.container_port == spec.container_port && p.protocol == spec.protocol && p.host_ip == spec.host_ip && p.host_port == spec.host_port)
            {
                ports.push(spec);
            }
        }
    }
    ports.sort_by(|a, b| (a.container_port, &a.protocol).cmp(&(b.container_port, &b.protocol)));
    ports
}

/// Reads what the copy needs from a container's `inspect` and its image's.
pub fn source(c: &Value, image: Option<&Value>, kind: EngineKind) -> EngineResult<Source> {
    let none = Value::Null;
    let image = image.unwrap_or(&none);
    let name = text(c, "/Name")
        .map(|n| n.trim_start_matches('/').to_string())
        .ok_or_else(|| EngineError::Command { message: "The engine didn't say what the container is called.".into(), detail: None })?;
    let labels: BTreeMap<String, String> = {
        let config = pairs(c, "/Config/Labels");
        if config.is_empty() { pairs(c, "/Labels") } else { config }.into_iter().collect()
    };
    if labels.contains_key(crate::sandbox::LABEL) {
        return Err(EngineError::Unsupported("This container is a sandbox. Quayside keeps a sandbox to what you reviewed, so it doesn't copy one.".into()));
    }
    let image_labels: BTreeMap<String, String> = pairs(image, "/Config/Labels").into_iter().collect();
    let mut s = Source {
        name,
        running: yes(c, "/State/Running"),
        app: labels.get(crate::engine::compose::LABEL_PROJECT).filter(|p| !p.is_empty()).cloned(),
        ..Default::default()
    };
    let spec = &mut s.spec;
    let mut kept = Vec::new();
    let mut keep = |key: &'static str, value: String| kept.push(Kept { key, value });

    // The image: by reference when it still names the image the container runs.
    let reference = text(c, "/Config/Image").or_else(|| text(c, "/ImageName")).unwrap_or_default().to_string();
    let image_id = text(c, "/Image").unwrap_or_default().to_string();
    let same_image = |id: &str| !id.is_empty() && id.trim_start_matches("sha256:") == image_id.trim_start_matches("sha256:");
    spec.image = if !reference.is_empty() && (image_id.is_empty() || text(image, "/Id").is_some_and(same_image)) { reference } else { image_id };
    if spec.image.is_empty() {
        return Err(EngineError::Command { message: "The engine didn't say which image the container runs.".into(), detail: None });
    }
    keep("image", spec.image.clone());

    // Environment, labels and the rest, where they differ from the image's. Variables the engine
    // sets on every container (Podman's `container=podman`, `HOSTNAME`, and `TERM` for a terminal)
    // it sets on the copy too, so they aren't copied.
    let image_env: HashSet<String> = texts(image, "/Config/Env").into_iter().collect();
    let hostname = text(c, "/Config/Hostname").unwrap_or_default().to_string();
    let tty = yes(c, "/Config/Tty");
    let engine_set = |line: &str| {
        line.strip_prefix("HOSTNAME=").is_some_and(|h| h == hostname)
            || (kind == EngineKind::Podman && line == "container=podman")
            || (tty && line == "TERM=xterm")
    };
    spec.env = texts(c, "/Config/Env")
        .into_iter()
        .filter(|line| !image_env.contains(line) && !engine_set(line))
        .map(|line| match line.split_once('=') {
            Some((key, value)) => EnvVar { key: key.to_string(), value: value.to_string() },
            None => EnvVar { key: line, value: String::new() },
        })
        .collect();
    if !spec.env.is_empty() {
        keep("env", spec.env.len().to_string());
    }
    spec.extra_hosts = hosts::from_label(labels.get(hosts::LABEL_HOSTS).map(String::as_str));
    spec.labels =
        labels.iter().filter(|(k, v)| !engine_label(k) && image_labels.get(*k) != Some(*v)).map(|(k, v)| EnvVar { key: k.clone(), value: v.clone() }).collect();
    if !spec.labels.is_empty() {
        keep("labels", spec.labels.len().to_string());
    }

    let entrypoint = texts(c, "/Config/Entrypoint");
    let image_entrypoint = texts(image, "/Config/Entrypoint");
    let cmd = texts(c, "/Config/Cmd");
    if entrypoint != image_entrypoint {
        // `--entrypoint` takes the program; anything after it, and the command, are arguments.
        spec.entrypoint = Some(entrypoint.first().cloned().unwrap_or_default());
        spec.args = Some(entrypoint.iter().skip(1).cloned().chain(cmd.iter().cloned()).collect());
        keep("entrypoint", entrypoint.join(" "));
    } else if cmd != texts(image, "/Config/Cmd") {
        spec.args = Some(cmd.clone());
    }
    if let Some(args) = spec.args.as_ref().filter(|a| !a.is_empty()) {
        keep("command", args.join(" "));
    }
    let differs = |pointer: &str| text(c, pointer).filter(|v| Some(*v) != text(image, pointer)).map(str::to_string);
    spec.user = differs("/Config/User");
    spec.workdir = differs("/Config/WorkingDir").filter(|w| w != "/" || text(image, "/Config/WorkingDir").is_some());
    if let Some(user) = &spec.user {
        keep("user", user.clone());
    }
    if let Some(workdir) = &spec.workdir {
        keep("workdir", workdir.clone());
    }
    let id = text(c, "/Id").unwrap_or_default();
    spec.hostname = text(c, "/Config/Hostname").filter(|h| !id.starts_with(h)).map(str::to_string);
    spec.domainname = text(c, "/Config/Domainname").map(str::to_string);
    if let Some(hostname) = &spec.hostname {
        keep("hostname", hostname.clone());
    }
    spec.stop_signal = differs("/Config/StopSignal");
    spec.stop_timeout = number(c, "/Config/StopTimeout").filter(|t| *t >= 0.0 && !(kind == EngineKind::Podman && *t == 10.0)).map(|t| t as u64);
    spec.tty = tty;
    spec.interactive = yes(c, "/Config/OpenStdin");
    if spec.tty || spec.interactive {
        keep("terminal", String::new());
    }

    // The health check, where it isn't the image's.
    if c.pointer("/Config/Healthcheck") != image.pointer("/Config/Healthcheck") {
        let test = texts(c, "/Config/Healthcheck/Test");
        let command = match test.first().map(String::as_str) {
            Some("CMD-SHELL") => Some(test[1..].join(" ")),
            Some("CMD") => Some(test[1..].iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ")),
            _ => None,
        };
        spec.health = if test.first().map(String::as_str) == Some("NONE") {
            Some(HealthSpec { disable: true, ..Default::default() })
        } else {
            command.filter(|c| !c.trim().is_empty()).map(|command| HealthSpec {
                command: Some(command),
                interval: duration(c, "/Config/Healthcheck/Interval"),
                timeout: duration(c, "/Config/Healthcheck/Timeout"),
                start_period: duration(c, "/Config/Healthcheck/StartPeriod"),
                retries: number(c, "/Config/Healthcheck/Retries").filter(|r| *r > 0.0).map(|r| r as u32),
                ..Default::default()
            })
        };
        if let Some(health) = &spec.health {
            keep("health", health.command.clone().unwrap_or_default());
        }
    }

    // Restart, limits and the host settings.
    let restart = text(c, "/HostConfig/RestartPolicy/Name").unwrap_or("no");
    if matches!(restart, "always" | "unless-stopped" | "on-failure") {
        spec.restart = Some(restart.to_string());
        keep("restart", restart.to_string());
        let tries = number(c, "/HostConfig/RestartPolicy/MaximumRetryCount").unwrap_or(0.0);
        if restart == "on-failure" && tries > 0.0 {
            s.left_out.push(format!("The limit of {tries} restarts: the copy restarts on failure as often as it fails."));
        }
    }
    spec.cpus = number(c, "/HostConfig/NanoCpus").filter(|n| *n > 0.0).map(|n| n / 1e9).or_else(|| {
        let quota = number(c, "/HostConfig/CpuQuota").filter(|q| *q > 0.0)?;
        Some(quota / number(c, "/HostConfig/CpuPeriod").filter(|p| *p > 0.0).unwrap_or(100_000.0))
    });
    spec.memory_bytes = number(c, "/HostConfig/Memory").filter(|m| *m > 0.0).map(|m| m as u64);
    if let Some(cpus) = spec.cpus {
        keep("cpus", ((cpus * 100.0).round() / 100.0).to_string());
    }
    if let Some(memory) = spec.memory_bytes {
        keep("memory", memory.to_string());
    }
    spec.dns = texts(c, "/HostConfig/Dns");
    spec.dns_search = texts(c, "/HostConfig/DnsSearch");
    spec.dns_options = texts(c, "/HostConfig/DnsOptions");
    if !spec.dns.is_empty() || !spec.dns_search.is_empty() {
        keep("dns", spec.dns.iter().chain(&spec.dns_search).cloned().collect::<Vec<_>>().join(", "));
    }
    for entry in texts(c, "/HostConfig/ExtraHosts") {
        if let Some((host, ip)) = entry.split_once(':').or_else(|| entry.split_once('=')) {
            spec.extra_hosts.push((host.to_string(), ip.to_string()));
        }
    }
    if !spec.extra_hosts.is_empty() {
        keep("hosts", spec.extra_hosts.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>().join(", "));
    }
    spec.cap_add = texts(c, "/HostConfig/CapAdd");
    spec.cap_drop = texts(c, "/HostConfig/CapDrop");
    if !spec.cap_add.is_empty() || !spec.cap_drop.is_empty() {
        keep("capabilities", spec.cap_add.iter().map(|c| format!("+{c}")).chain(spec.cap_drop.iter().map(|c| format!("-{c}"))).collect::<Vec<_>>().join(" "));
    }
    spec.init = yes(c, "/HostConfig/Init");
    spec.privileged = yes(c, "/HostConfig/Privileged");
    spec.read_only = yes(c, "/HostConfig/ReadonlyRootfs");
    spec.security_opt = texts(c, "/HostConfig/SecurityOpt");
    spec.sysctls = pairs(c, "/HostConfig/Sysctls");
    spec.devices = c
        .pointer("/HostConfig/Devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let host = text(d, "/PathOnHost")?;
            let inside = text(d, "/PathInContainer").filter(|p| *p != host);
            let perms = text(d, "/CgroupPermissions").filter(|p| *p != "rwm");
            Some(match (inside, perms) {
                (Some(inside), Some(perms)) => format!("{host}:{inside}:{perms}"),
                (Some(inside), None) => format!("{host}:{inside}"),
                (None, Some(perms)) => format!("{host}:{host}:{perms}"),
                (None, None) => host.to_string(),
            })
        })
        .collect();
    spec.ulimits = c
        .pointer("/HostConfig/Ulimits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|u| {
            // Podman names them as the kernel does (RLIMIT_NOFILE); the flag takes `nofile`.
            let name = text(u, "/Name")?.trim_start_matches("RLIMIT_").to_ascii_lowercase();
            Some((name, u.get("Soft")?.as_i64()?, u.get("Hard")?.as_i64()?))
        })
        .collect();
    spec.shm_size = number(c, "/HostConfig/ShmSize").map(|n| n as u64).filter(|n| *n > 0 && !DEFAULT_SHM.contains(n)).map(|n| n.to_string());
    // GPUs go to the copy as GPU flags, which bring their device nodes back with them. WSL Containers
    // gives every GPU or none and says which in its list, which `duplicate_source` reads.
    if let Some((gpus, driver)) = gpus::from_inspect(c) {
        spec.devices.retain(|d| !gpu_node(d.split(':').next().unwrap_or_default()));
        if kind != EngineKind::Wslc {
            keep("gpus", gpus_kept(&gpus));
            spec.gpus = gpus;
            spec.gpu_driver = driver;
        }
    }
    let runtime = text(c, "/OCIRuntime").or_else(|| text(c, "/HostConfig/Runtime"));
    spec.runtime = runtime.filter(|r| !DEFAULT_RUNTIMES.contains(r)).map(str::to_string);
    if let Some(runtime) = &spec.runtime {
        keep("runtime", runtime.clone());
    }
    for (flag, on) in [("init", spec.init), ("privileged", spec.privileged), ("readOnly", spec.read_only)] {
        if on {
            keep(flag, String::new());
        }
    }

    // Ports, mounts and networks.
    spec.ports = ports_of(c);
    let tmpfs = pairs(c, "/HostConfig/Tmpfs");
    for (path, options) in &tmpfs {
        spec.tmpfs.push(if options.is_empty() { path.clone() } else { format!("{path}:{options}") });
        s.mounts.push(PlannedMount { kind: MountKind::Tmpfs, source: String::new(), target: path.clone(), read_only: false, new_name: None });
    }
    for m in c.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
        let Some(target) = text(m, "/Destination") else { continue };
        let read_only = m.get("RW").or_else(|| m.get("ReadWrite")).and_then(Value::as_bool) == Some(false);
        let (kind, source) = match text(m, "/Type").unwrap_or("volume") {
            "volume" => match text(m, "/Name").or_else(|| text(m, "/Source").filter(|s| !s.starts_with('/'))) {
                Some(name) if !anonymous(name) => (MountKind::Volume, name.to_string()),
                _ => (MountKind::Anonymous, String::new()),
            },
            "bind" => match text(m, "/Source") {
                Some(source) => (MountKind::Bind, source.to_string()),
                None => continue,
            },
            "tmpfs" if tmpfs.is_empty() => {
                spec.tmpfs.push(target.to_string());
                s.mounts.push(PlannedMount { kind: MountKind::Tmpfs, source: String::new(), target: target.to_string(), read_only: false, new_name: None });
                continue;
            }
            "tmpfs" => continue,
            other => {
                s.left_out.push(format!("The {other} mount at {target}: Quayside copies volumes, folders and memory mounts."));
                continue;
            }
        };
        spec.volumes.push(VolumeSpec { source: source.clone(), target: target.to_string(), read_only });
        let shown = if kind == MountKind::Bind { shown_path(&source) } else { source };
        s.mounts.push(PlannedMount { kind, source: shown, target: target.to_string(), read_only, new_name: None });
    }
    // Podman's secrets, mounted as files: the copy gets the same secrets by name.
    for secret in c.pointer("/Config/Secrets").and_then(Value::as_array).into_iter().flatten() {
        if let Some(name) = text(secret, "/Name") {
            spec.secrets.push(crate::podman::secrets::SecretMount { name: name.to_string(), ..Default::default() });
        }
    }

    let mode = text(c, "/HostConfig/NetworkMode").unwrap_or("default");
    let defaults = ["bridge", "default", "podman", "slirp4netns", "pasta", "private"];
    let attached: Vec<(String, Value)> =
        c.pointer("/NetworkSettings/Networks").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    spec.network = (!defaults.contains(&mode)).then(|| mode.to_string());
    let primary = spec.network.clone().unwrap_or_else(|| attached.iter().map(|(n, _)| n.clone()).find(|n| defaults.contains(&n.as_str())).unwrap_or_default());
    s.networks =
        attached.iter().map(|(n, _)| n.clone()).filter(|n| *n != primary && !defaults.contains(&n.as_str()) && !mode.starts_with("container:")).collect();
    let mut aliases: Vec<String> = Vec::new();
    for (_, info) in &attached {
        for alias in texts(info, "/Aliases") {
            let own = alias == s.name || id.starts_with(&alias) || spec.hostname.as_deref() == Some(alias.as_str());
            if !own && !aliases.contains(&alias) {
                aliases.push(alias);
            }
        }
    }
    if !aliases.is_empty() {
        s.left_out.push(format!("Network aliases ({}): those names stay with {}, so traffic for them doesn't reach the copy.", aliases.join(", "), s.name));
    }
    if labels.contains_key(crate::dockerapi::translate::LABEL_VM_BINDS) {
        s.left_out.push("Folders from WSL Containers' VM, which only a Docker client can mount.".into());
    }
    if s.app.is_some() {
        s.left_out.push("Compose's labels: the copy is a container of its own, outside the app.".into());
    }
    s.kept = kept;
    Ok(s)
}

/// One argument as POSIX `sh` reads it, for a health check given as `CMD` arguments.
fn shell_quote(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c)) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// WSL Containers' `inspect` with the daemon's view filled in: ports, mounts, labels and the restart
/// policy (which `wslc` applies itself, so the daemon's says `no`) as `wslc` gives them, the rest
/// from the daemon.
pub fn merge_wslc(own: &Value, mut daemon: Value) -> Value {
    if let Some(ports) = own.get("Ports").filter(|p| p.is_object()) {
        daemon["HostConfig"]["PortBindings"] = ports.clone();
    }
    daemon["Mounts"] = own.get("Mounts").cloned().unwrap_or(Value::Array(Vec::new()));
    if let Some(labels) = own.pointer("/Config/Labels") {
        daemon["Config"]["Labels"] = labels.clone();
    }
    if let Some(restart) = own.pointer("/HostConfig/RestartPolicy") {
        daemon["HostConfig"]["RestartPolicy"] = restart.clone();
    }
    daemon
}

/// The first object of an `inspect` that may be an array of one.
fn first(value: Value) -> Value {
    match value {
        Value::Array(mut items) if !items.is_empty() => items.remove(0),
        other => other,
    }
}

// ───────────── Planning ─────────────

/// `<name>-copy`, or `-copy-2` and on, whichever no container has. Not `-2`: Compose names an app's
/// second replica that way.
pub fn free_name(base: &str, taken: &HashSet<String>) -> String {
    let base = base.trim_end_matches("-copy");
    (1..=999)
        .map(|n| if n == 1 { format!("{base}-copy") } else { format!("{base}-copy-{n}") })
        .find(|n| !taken.contains(n))
        .unwrap_or_else(|| format!("{base}-copy-{}", taken.len() + 1))
}

/// A name for the copy's own volume. A volume named after the original (`web-data` for `web`) is
/// named after the copy instead (`web-copy-data`); one named for its app loses the app's prefix
/// (`shop_pgdata` → `<copy>-pgdata`); anything else follows the copy's name.
pub fn volume_name(copy: &str, volume: &str, original: &str, app: Option<&str>, taken: &HashSet<String>) -> String {
    let after_original = volume.strip_prefix(original).filter(|rest| rest.is_empty() || rest.starts_with(['-', '_']));
    let base = match (after_original, app.and_then(|a| volume.strip_prefix(&format!("{a}_")))) {
        (Some(rest), _) => format!("{copy}{rest}"),
        (None, Some(short)) => format!("{copy}-{short}"),
        (None, None) => format!("{copy}-{volume}"),
    };
    (1..=999).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|n| !taken.contains(n)).unwrap_or(base)
}

/// The host ports any container on the engine publishes, by protocol, running or not: a copy that
/// took a stopped container's port would stop it from starting again.
pub fn claimed(containers: &[Container]) -> HashSet<(u16, String)> {
    containers.iter().flat_map(|c| c.ports.iter().filter_map(|p| Some((p.host_port?, p.protocol.clone())))).collect()
}

/// How far past the original's port to look for a free one.
const PORT_SEARCH: u16 = 200;

/// The next free host port after each of the original's, skipping ports a container claims and
/// ports `busy` says something on this PC already uses.
pub fn plan_ports(ports: &[PortSpec], mut claimed: HashSet<(u16, String)>, busy: impl Fn(u16, &str) -> bool) -> Vec<PlannedPort> {
    ports
        .iter()
        .map(|p| {
            let suggested = p.host_port.and_then(|from| {
                let found = (1..=PORT_SEARCH)
                    .filter_map(|step| from.checked_add(step))
                    .find(|port| !claimed.contains(&(*port, p.protocol.clone())) && !busy(*port, &p.protocol));
                if let Some(port) = found {
                    claimed.insert((port, p.protocol.clone()));
                }
                found
            });
            PlannedPort { container_port: p.container_port, protocol: p.protocol.clone(), host_ip: p.host_ip.clone(), host_port: p.host_port, suggested }
        })
        .collect()
}

/// Whether something on this PC uses a host port, checked on loopback only so nothing listens where
/// the network could reach it (and Windows' firewall never asks): a TCP port that accepts a
/// connection, or that Windows won't let a program bind (its excluded port ranges), and a UDP port
/// another socket holds.
pub fn port_busy(port: u16, protocol: &str) -> bool {
    use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
    let loopback = SocketAddr::from(([127, 0, 0, 1], port));
    if protocol == "udp" {
        return UdpSocket::bind(loopback).is_err();
    }
    TcpStream::connect_timeout(&loopback, std::time::Duration::from_millis(150)).is_ok() || TcpListener::bind(loopback).is_err()
}

impl Backend {
    /// The container as Duplicate reads it: `inspect`, merged with the session daemon's on WSL
    /// Containers, and its image's.
    async fn duplicate_source(&self, id: &str) -> EngineResult<Source> {
        let own = self.inspect(ObjectType::Container, id).await?;
        let container = if self.kind == EngineKind::Wslc {
            let full = own.get("Id").and_then(Value::as_str).unwrap_or(id).to_string();
            let args = session_docker(strings(&["inspect", "--type", "container", &full]));
            match self.run(args, QUERY_TIMEOUT).await.ok().and_then(|out| serde_json::from_str::<Value>(out.trim()).ok()) {
                Some(daemon) => merge_wslc(&own, first(daemon)),
                None => own,
            }
        } else {
            own
        };
        let reference = container.pointer("/Config/Image").or_else(|| container.get("ImageName")).and_then(Value::as_str).unwrap_or_default().to_string();
        let image = if reference.is_empty() { None } else { self.inspect(ObjectType::Image, &reference).await.ok() };
        let mut read = source(&container, image.as_ref(), self.kind)?;
        // WSL Containers keeps `--gpus all` in its own record of the container, which inspect leaves out.
        if self.kind == EngineKind::Wslc {
            let full = container.get("Id").and_then(Value::as_str).unwrap_or(id);
            let mut ids = vec![full.to_string()];
            if full != id {
                ids.push(id.to_string());
            }
            if let Some(found) = self.container_gpus(&ids).await.ok().and_then(|g| g.into_iter().next()) {
                read.kept.push(Kept { key: "gpus", value: gpus_kept(&found.gpus) });
                read.spec.gpus = found.gpus;
                read.spec.gpu_driver = found.driver;
            }
        }
        Ok(read)
    }

    /// What Duplicate will make of container `id`.
    pub async fn duplicate_plan(&self, id: &str) -> EngineResult<DuplicatePlan> {
        let (source, containers, volumes) = tokio::join!(self.duplicate_source(id), self.containers(), self.volumes());
        let (source, containers) = (source?, containers?);
        let names: HashSet<String> = containers.iter().map(|c| c.name.clone()).collect();
        let volume_names: HashSet<String> = volumes.map(|v| v.into_iter().map(|v| v.name).collect()).unwrap_or_default();
        let name = free_name(&source.name, &names);
        let ports = source.spec.ports.clone();
        let taken = claimed(&containers);
        let ports = tokio::task::spawn_blocking(move || plan_ports(&ports, taken, port_busy)).await.map_err(|e| EngineError::Io(e.to_string()))?;
        let mut new_volumes = volume_names.clone();
        let mounts = source
            .mounts
            .iter()
            .map(|m| {
                let mut m = m.clone();
                if m.kind == MountKind::Volume {
                    let fresh = volume_name(&name, &m.source, &source.name, source.app.as_deref(), &new_volumes);
                    new_volumes.insert(fresh.clone());
                    m.new_name = Some(fresh);
                }
                m
            })
            .collect();
        let mut networks: Vec<String> = source.spec.network.iter().cloned().collect();
        networks.extend(source.networks.iter().cloned());
        Ok(DuplicatePlan {
            source: source.name,
            image: source.spec.image,
            name,
            running: source.running,
            app: source.app,
            ports,
            mounts,
            networks,
            kept: source.kept,
            left_out: source.left_out,
        })
    }

    /// Makes the copy and returns its ID. Volumes the copy gets of its own are made first, and if
    /// anything fails, the copy and those volumes are removed again.
    pub async fn duplicate(
        &self,
        id: &str,
        request: &DuplicateRequest,
        token: &CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
    ) -> EngineResult<String> {
        let name = container_name(&request.name)?;
        // Each read is its own engine call; together they take as long as the slowest. Listing images
        // for the helper is the slowest on an engine with many of them.
        let copies = request.volumes.iter().any(|c| c.mode == MountMode::Copy);
        let helper = async { if copies { self.installed_helper_image().await } else { Ok(None) } };
        let (source, containers, volumes, helper) = tokio::try_join!(self.duplicate_source(id), self.containers(), self.volumes(), helper)?;
        if containers.iter().any(|c| c.name == name) {
            return Err(EngineError::InvalidInput(format!("A container named {name} already exists. Choose another name.")));
        }
        let mut spec = source.spec.clone();
        spec.name = Some(name.clone());
        for port in &mut spec.ports {
            let choice = request.ports.iter().find(|c| c.container_port == port.container_port && c.protocol == port.protocol);
            port.host_port = choice.and_then(|c| c.host_port).filter(|p| *p > 0);
        }
        apply_changes(&mut spec, &request.changes)?;
        let mut seen = HashSet::new();
        for port in spec.ports.iter().filter(|p| p.host_port.is_some()) {
            if !seen.insert((port.host_port, port.protocol.clone(), port.host_ip.clone())) {
                return Err(EngineError::InvalidInput(format!("Host port {} is used twice. Give each port its own.", port.host_port.unwrap_or_default())));
            }
        }
        let volumes: HashSet<String> = volumes.into_iter().map(|v| v.name).collect();
        let mut fresh: Vec<(String, Option<String>)> = Vec::new();
        for (mount, volume) in source.mounts.iter().filter(|m| m.kind != MountKind::Tmpfs).zip(spec.volumes.iter_mut()) {
            if mount.kind != MountKind::Volume {
                continue;
            }
            let Some(choice) = request.volumes.iter().find(|c| c.target == mount.target).filter(|c| c.mode != MountMode::Share) else { continue };
            let new = crate::engine::cli::operand(choice.name.as_deref().unwrap_or_default(), "volume name")?;
            if !new.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) || !new.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
                return Err(EngineError::InvalidInput(format!(
                    "{new} isn't a volume name. Start with a letter or number, then use letters, numbers, _ . and -."
                )));
            }
            if volumes.contains(&new) || fresh.iter().any(|(n, _)| *n == new) {
                return Err(EngineError::InvalidInput(format!("A volume named {new} already exists. Choose another name.")));
            }
            fresh.push((new.clone(), (choice.mode == MountMode::Copy).then(|| mount.source.clone())));
            volume.source = new;
        }

        let mut made_volumes = Vec::new();
        let mut made = None;
        let result = async {
            let helper = match helper {
                Some(image) => image,
                None if fresh.iter().any(|(_, from)| from.is_some()) => self.helper_image().await?,
                None => String::new(),
            };
            for (volume, from) in &fresh {
                if token.is_cancelled() {
                    return Err(EngineError::Cancelled);
                }
                self.create_volume(volume).await?;
                made_volumes.push(volume.clone());
                if let Some(from) = from {
                    log(format!("Copying {from} into {volume}…"));
                    let args = self.args_volume_op_with(&VolumeOp::Clone { volume: from.clone(), target: volume.clone() }, &helper)?;
                    let mut files = 0usize;
                    stream_lines(&self.exe, &args, token.clone(), |signal| {
                        if let Signal::Line { stderr: false, .. } = signal {
                            files += 1;
                        }
                    })
                    .await?;
                    log(format!("Copied {files} files and folders into {volume}"));
                }
            }
            crate::engine::proxy::containers::add_to_spec(&mut spec, self, &[]).await;
            log(format!("Creating {name}…"));
            let out = self.run(self.args_spec(&spec, false)?, ACTION_TIMEOUT).await?;
            let new_id = out.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default().to_string();
            made = Some(if new_id.is_empty() { name.clone() } else { new_id.clone() });
            for network in &source.networks {
                if token.is_cancelled() {
                    return Err(EngineError::Cancelled);
                }
                log(format!("Joining {network}…"));
                self.network_connect(network, &name, None).await?;
            }
            if request.start {
                if token.is_cancelled() {
                    return Err(EngineError::Cancelled);
                }
                log(format!("Starting {name}…"));
                self.container_action(&name, ContainerAction::Start).await?;
            }
            Ok(new_id)
        }
        .await;
        if result.is_err() {
            if let Some(made) = &made {
                let _ = self.remove(ObjectType::Container, made, true).await;
            }
            for volume in made_volumes.iter().rev() {
                let _ = self.remove(ObjectType::Volume, volume, true).await;
            }
        }
        result
    }
}
