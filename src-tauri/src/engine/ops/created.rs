//! What a container was created with, read from the engine's `inspect`: environment, command,
//! entrypoint, mounts, networks, limits, restart policy, health check, terminal, DNS, hosts,
//! capabilities, devices, GPUs and the rest, rather than what a form can show. Values the image
//! already provides are left to the image, as the Edit dialog does.
//!
//! Two kinds of work read it. A copy (`Purpose::Copy`: Duplicate, and the pod and the Quadlet unit
//! made from a container) is a container of its own beside the original, so it gets fresh anonymous
//! volumes and none of the original's network aliases, Compose labels or Quayside's markers. A
//! recreate (`Purpose::Recreate`: an image update, its roll back, and the container either puts
//! back when the new one won't start) is the same container on another image, so it keeps all of
//! those: it mounts the same anonymous volumes by name, answers to the same aliases on each network,
//! stays in its app and its pod, and keeps Quayside's labels. What neither can carry over is listed
//! by key (`Omitted`), so Duplicate's dialog and an update's preview say so before anything changes.
//!
//! WSL Containers' own `inspect` leaves out most of `HostConfig` and the terminal settings. Its
//! session daemon has them, but with ports and folders as WSL Containers' VM sees them, and without
//! the restart policy `wslc` applies itself, so those and the labels come from `wslc` and the rest
//! from the daemon.
//!
//! Moving to another engine reads `inspect` too (`migrate::spec_from_inspect`), but drops what
//! another engine may refuse and rewrites folder paths for it. Copies and recreates stay on the same
//! engine, so they keep those settings and the engine's own paths.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{WSLC_METADATA_LABEL, session_docker};
use crate::engine::{
    Backend, EnvVar, HealthSpec, ObjectType, PortSpec, QUERY_TIMEOUT, RunSpec, VolumeSpec,
    error::{EngineError, EngineResult},
    gpus::{self, Gpus},
    hosts,
    model::*,
    strings,
};

/// What a container's settings are read for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A new container beside the original.
    Copy,
    /// The same container, replaced by one on another image.
    Recreate,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MountKind {
    /// A named volume.
    Volume,
    /// A folder on this computer.
    Bind,
    /// A volume the engine made for this container alone: a copy gets a fresh one, a recreate the
    /// same one by name.
    Anonymous,
    /// Memory; the copy starts with it empty.
    Tmpfs,
}

/// One mount of the original, as the copy gets it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedMount {
    pub kind: MountKind,
    /// The volume's name, or the folder as this computer names it. Empty for memory, and for an
    /// anonymous volume a copy gets afresh.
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

/// A setting the new container doesn't get, by key, with what it was. The window words each key.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Omitted {
    /// `restartLimit`, `mount`, `vmFolders`, `publishAll`, `address`, `pidHost`, `groups`, `links`,
    /// `userns` or `tuning`; for a copy, `aliases` and `compose` too.
    pub key: &'static str,
    /// What it was: a count, a path, an address, a mode, or names and flags joined with ", ".
    pub value: String,
    /// What else it needs to be named: a mount's type, the network an address is on.
    pub detail: Option<String>,
}

impl Omitted {
    fn new(key: &'static str, value: impl Into<String>) -> Omitted {
        Omitted { key, value: value.into(), detail: None }
    }

    fn on(key: &'static str, value: impl Into<String>, detail: impl Into<String>) -> Omitted {
        Omitted { key, value: value.into(), detail: Some(detail.into()) }
    }

    /// It as a sentence: about a copy of `original` for Duplicate's dialog, or about the new
    /// container for an update's log.
    pub fn note(&self, purpose: Purpose, original: &str) -> String {
        let (value, detail) = (self.value.as_str(), self.detail.as_deref().unwrap_or_default());
        let copy = purpose == Purpose::Copy;
        match self.key {
            "restartLimit" if copy => format!("The limit of {value} restarts: the copy restarts on failure as often as it fails."),
            "restartLimit" => format!("The limit of {value} restarts: it restarts on failure as often as it fails."),
            "mount" => format!("The {detail} mount at {value}: Quayside carries over volumes, folders and memory mounts."),
            "aliases" => format!("Network aliases ({value}): those names stay with {original}, so traffic for them doesn't reach the copy."),
            "vmFolders" => "Folders from WSL Containers' VM, which only a Docker client can mount.".into(),
            "compose" => "Compose's labels: the copy is a container of its own, outside the app.".into(),
            "publishAll" => "Every port the image exposes, published on a random host port (--publish-all).".into(),
            "address" if copy => format!("The fixed address {value} on {detail}: the copy gets one of its own."),
            "address" => format!("The fixed address {value} on {detail}: the engine gives it another."),
            "pidHost" => "Seeing the host's processes (--pid host).".into(),
            "groups" => format!("The extra groups {value} (--group-add)."),
            "links" => format!("Links to {value} (--link)."),
            "userns" => format!("The user namespace mode {value} (--userns)."),
            "tuning" => format!("Resource settings Quayside doesn't carry over: {value}."),
            other => format!("{other}: {value}"),
        }
    }
}

/// A container, read for a copy or a recreate.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub name: String,
    pub running: bool,
    pub app: Option<String>,
    /// The new container's settings, without a name.
    pub spec: RunSpec,
    /// Each mount, in the order `spec.volumes` and `spec.tmpfs` hold them.
    pub mounts: Vec<PlannedMount>,
    /// Networks to join after the new container is created, besides `spec.network`.
    pub networks: Vec<String>,
    /// For a recreate, the aliases it answers to on each of `networks`.
    pub aliases: BTreeMap<String, Vec<String>>,
    pub kept: Vec<Kept>,
    /// What it doesn't get, each as `Omitted::note` says it.
    pub left_out: Vec<String>,
    /// The same, by key.
    pub omitted: Vec<Omitted>,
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

/// Reads what a copy needs from a container's `inspect` and its image's.
pub fn source(c: &Value, image: Option<&Value>, kind: EngineKind) -> EngineResult<Source> {
    read(c, image, kind, Purpose::Copy)
}

/// Reads what a copy or a recreate needs from a container's `inspect` and the `image` it runs,
/// whose own settings stay the image's.
pub fn read(c: &Value, image: Option<&Value>, kind: EngineKind, purpose: Purpose) -> EngineResult<Source> {
    let recreate = purpose == Purpose::Recreate;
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
        return Err(EngineError::Unsupported(if recreate {
            "This container is a sandbox. Quayside keeps a sandbox to what you reviewed, so it doesn't recreate one on another image.".into()
        } else {
            "This container is a sandbox. Quayside keeps a sandbox to what you reviewed, so it doesn't copy one.".into()
        }));
    }
    if recreate && yes(c, "/IsInfra") {
        return Err(EngineError::Unsupported("This is its pod's infra container, which Podman makes and replaces itself.".into()));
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
    let mut omitted = Vec::new();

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
    let dropped = |key: &str| match purpose {
        Purpose::Copy => engine_label(key),
        // The same container stays in its app and keeps Quayside's labels. WSL Containers writes
        // its record again, the hosts label comes back from `extra_hosts`, and the VM's folders
        // don't come along (below).
        Purpose::Recreate => key == WSLC_METADATA_LABEL || key == hosts::LABEL_HOSTS || key == crate::dockerapi::translate::LABEL_VM_BINDS,
    };
    spec.labels =
        labels.iter().filter(|(k, v)| !dropped(k) && image_labels.get(*k) != Some(*v)).map(|(k, v)| EnvVar { key: k.clone(), value: v.clone() }).collect();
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
            omitted.push(Omitted::new("restartLimit", tries.to_string()));
        }
    }
    spec.cpus = number(c, "/HostConfig/NanoCpus").filter(|n| *n > 0.0).map(|n| n / 1e9).or_else(|| {
        let quota = number(c, "/HostConfig/CpuQuota").filter(|q| *q > 0.0)?;
        Some(quota / number(c, "/HostConfig/CpuPeriod").filter(|p| *p > 0.0).unwrap_or(100_000.0))
    });
    spec.memory_bytes = number(c, "/HostConfig/Memory").filter(|m| *m > 0.0).map(|m| m as u64);
    if matches!(kind, EngineKind::Docker | EngineKind::Podman) {
        // Swap other than the engines' twice the memory, and a process limit other than Podman's
        // 2048, which each engine gives a container that doesn't ask.
        spec.memory_swap_bytes = number(c, "/HostConfig/MemorySwap")
            .filter(|n| *n > 0.0)
            .map(|n| n as u64)
            .filter(|swap| spec.memory_bytes.is_some_and(|memory| *swap >= memory && *swap != memory * 2));
        spec.pids_limit = number(c, "/HostConfig/PidsLimit")
            .filter(|n| *n >= 8.0 && *n <= f64::from(u32::MAX) && !(kind == EngineKind::Podman && *n == 2048.0))
            .map(|n| n as u32);
    }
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
    // GPUs go to the new container as GPU flags, which bring their device nodes back with them. WSL
    // Containers gives every GPU or none and says which in its list, which `read_container` reads.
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
                // A recreate mounts the same anonymous volume again, by the name the engine gave it.
                Some(name) if recreate => (MountKind::Anonymous, name.to_string()),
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
                omitted.push(Omitted::on("mount", target, other));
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
    let user = |n: &str| !defaults.contains(&n) && !matches!(n, "host" | "none") && !n.starts_with("container:");
    let attached: Vec<(String, Value)> =
        c.pointer("/NetworkSettings/Networks").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    spec.network = if !defaults.contains(&mode) {
        Some(mode.to_string())
    } else if attached.iter().any(|(n, _)| defaults.contains(&n.as_str())) {
        None
    } else {
        // Podman's mode is "bridge" on any network of its own, so a container on none of the
        // defaults was created on one of the user's. Rootless Podman can't join it afterwards.
        attached.iter().map(|(n, _)| n.clone()).find(|n| user(n))
    };
    let primary = spec.network.clone().unwrap_or_else(|| attached.iter().map(|(n, _)| n.clone()).find(|n| defaults.contains(&n.as_str())).unwrap_or_default());
    s.networks =
        attached.iter().map(|(n, _)| n.clone()).filter(|n| *n != primary && !defaults.contains(&n.as_str()) && !mode.starts_with("container:")).collect();
    // The names the engine gives every container (its own, its ID's start and its host name) come
    // back on their own; the rest were asked for.
    let own = |alias: &str| alias == s.name || id.starts_with(alias) || spec.hostname.as_deref() == Some(alias);
    let mut aliases: Vec<String> = Vec::new();
    for (network, info) in &attached {
        let asked: Vec<String> = texts(info, "/Aliases").into_iter().filter(|a| !own(a)).collect();
        for alias in &asked {
            if !aliases.contains(alias) {
                aliases.push(alias.clone());
            }
        }
        if recreate {
            // Aliases need a network of the user's: the one it's created on, or one it joins after.
            if *network == primary && spec.network.as_deref().is_some_and(user) {
                spec.network_aliases.extend(asked);
            } else if s.networks.contains(network) && !asked.is_empty() {
                s.aliases.insert(network.clone(), asked);
            }
        }
        for address in [text(info, "/IPAMConfig/IPv4Address"), text(info, "/IPAMConfig/IPv6Address")].into_iter().flatten() {
            omitted.push(Omitted::on("address", address, network.clone()));
        }
    }
    if !recreate && !aliases.is_empty() {
        omitted.push(Omitted::new("aliases", aliases.join(", ")));
    }
    if labels.contains_key(crate::dockerapi::translate::LABEL_VM_BINDS) {
        omitted.push(Omitted::new("vmFolders", String::new()));
    }
    if !recreate && s.app.is_some() {
        omitted.push(Omitted::new("compose", s.app.clone().unwrap_or_default()));
    }
    // A container back in its Podman pod gets the pod's ports, network, names, DNS and hosts again.
    if let Some(pod) = text(c, "/Pod").filter(|_| recreate && kind == EngineKind::Podman) {
        spec.pod = Some(pod.to_string());
        spec.ports.clear();
        spec.network = None;
        spec.hostname = None;
        spec.network_aliases.clear();
        spec.dns.clear();
        spec.dns_search.clear();
        spec.dns_options.clear();
        spec.extra_hosts.clear();
        s.networks.clear();
        s.aliases.clear();
        omitted.retain(|o| o.key != "address");
        keep("pod", pod.to_string());
    }

    // What no setting of Quayside's holds, so neither a copy nor a recreate gets it. Each is checked
    // against what every engine reports for a container that didn't ask.
    if yes(c, "/HostConfig/PublishAllPorts") {
        omitted.push(Omitted::new("publishAll", String::new()));
    }
    if text(c, "/HostConfig/PidMode") == Some("host") {
        omitted.push(Omitted::new("pidHost", "host"));
    }
    let groups = texts(c, "/HostConfig/GroupAdd");
    if !groups.is_empty() {
        omitted.push(Omitted::new("groups", groups.join(", ")));
    }
    // Docker writes each link as `/db:/web/db`: the container linked, then the name it's known by.
    let links: Vec<String> = texts(c, "/HostConfig/Links")
        .iter()
        .filter_map(|l| l.trim_start_matches('/').split(':').next().map(str::to_string).filter(|n| !n.is_empty()))
        .collect();
    if !links.is_empty() {
        omitted.push(Omitted::new("links", links.join(", ")));
    }
    if let Some(userns) = text(c, "/HostConfig/UsernsMode").filter(|m| *m != "private") {
        omitted.push(Omitted::new("userns", userns));
    }
    let tuning: Vec<String> = [
        text(c, "/HostConfig/CpusetCpus").map(|v| format!("--cpuset-cpus {v}")),
        text(c, "/HostConfig/CpusetMems").map(|v| format!("--cpuset-mems {v}")),
        number(c, "/HostConfig/MemoryReservation").filter(|n| *n > 0.0).map(|n| format!("--memory-reservation {}", n as u64)),
        yes(c, "/HostConfig/OomKillDisable").then(|| "--oom-kill-disable".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !tuning.is_empty() {
        omitted.push(Omitted::new("tuning", tuning.join(", ")));
    }
    s.kept = kept;
    s.left_out = omitted.iter().map(|o| o.note(purpose, &s.name)).collect();
    s.omitted = omitted;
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

impl Backend {
    /// Container `id` read for `purpose`, with the `inspect` it came from: merged with the session
    /// daemon's on WSL Containers. `image` is the one a recreate moves it from, by ID; a copy reads
    /// the image its reference names.
    async fn read_container(&self, id: &str, purpose: Purpose, image: Option<&str>) -> EngineResult<(Value, Source)> {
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
        let image = match image {
            // Its tag may name the new image already, so the image it was made from is read by ID:
            // without it, the old image's own variables and labels would look like the container's.
            Some(from) => Some(self.inspect(ObjectType::Image, from).await.map_err(|e| EngineError::Command {
                message: "Quayside couldn't read the image it runs, so it can't tell its own settings from the image's.".into(),
                detail: Some(e.to_string()),
            })?),
            None => {
                let reference = container.pointer("/Config/Image").or_else(|| container.get("ImageName")).and_then(Value::as_str).unwrap_or_default();
                if reference.is_empty() { None } else { self.inspect(ObjectType::Image, reference).await.ok() }
            }
        };
        let mut s = read(&container, image.as_ref(), self.kind, purpose)?;
        // WSL Containers keeps `--gpus all` in its own record of the container, which inspect leaves out.
        if self.kind == EngineKind::Wslc {
            let full = container.get("Id").and_then(Value::as_str).unwrap_or(id);
            let mut ids = vec![full.to_string()];
            if full != id {
                ids.push(id.to_string());
            }
            if let Some(found) = self.container_gpus(&ids).await.ok().and_then(|g| g.into_iter().next()) {
                s.kept.push(Kept { key: "gpus", value: gpus_kept(&found.gpus) });
                s.spec.gpus = found.gpus;
                s.spec.gpu_driver = found.driver;
            }
        }
        Ok((container, s))
    }

    /// Container `id` as Duplicate copies it.
    pub async fn copy_source(&self, id: &str) -> EngineResult<Source> {
        Ok(self.read_container(id, Purpose::Copy, None).await?.1)
    }

    /// Container `id` as it's recreated on another image, with its `inspect`: `image` is the one it
    /// runs now, by ID.
    pub async fn recreate_source(&self, id: &str, image: &str) -> EngineResult<(Value, Source)> {
        self.read_container(id, Purpose::Recreate, Some(image)).await
    }
}
