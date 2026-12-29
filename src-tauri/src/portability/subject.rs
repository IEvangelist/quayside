//! What the checks read: an app's services, or one container, as the settings the facts are about.
//! Apps come from the compose project the app page already loaded; containers from their
//! `inspect`. Both end up in the same shape, so they're checked the same way.

use std::collections::HashMap;

use oneyaml::Value as Yaml;
use serde_json::Value;

use crate::engine::{
    compose::{MountKind, Project},
    gpus::Gpus,
    hosts,
};

/// One service, or one container.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workload {
    pub name: String,
    pub privileged: bool,
    pub init: bool,
    pub read_only: bool,
    pub security_opt: Vec<String>,
    /// Kernel parameters by name.
    pub sysctls: Vec<String>,
    pub devices: Vec<String>,
    pub privileged_hook: bool,
    /// Any policy but `no`.
    pub restart: Option<String>,
    /// A health check of its own that isn't turned off.
    pub healthcheck: bool,
    /// The services it waits on to be healthy.
    pub waits_healthy: Vec<String>,
    /// `host`, `none`, `service:<name>` or `container:<name>`.
    pub network_mode: Option<String>,
    pub hostname: Option<String>,
    /// The details it came from don't say (WSL Containers' `inspect` has no host name).
    pub hostname_unread: bool,
    /// The details it came from can't say (Podman's `inspect` has no kernel parameters).
    pub sysctls_unread: bool,
    /// Where anonymous volumes mount.
    pub anonymous: Vec<String>,
    /// Bind mounts as (source, target), sources as Quayside resolved them.
    pub binds: Vec<(String, String)>,
    /// Binds the file writes as Windows paths, as (path as written, target, whether it's inside
    /// the app's folder, so a relative path can replace it).
    pub windows_binds: Vec<(String, String, bool)>,
    /// Published ports with no address: (host port, container port, protocol).
    pub open_ports: Vec<(Option<u16>, u16, String)>,
    /// Every published port: (address, host port, container port, protocol).
    pub ports: Vec<(Option<String>, Option<u16>, u16, String)>,
    /// Binds of folders on this computer, as a person reads them (`./web/public`), besides the
    /// ones written as Windows paths (`windows_binds`): a remote engine can't reach them.
    pub local_binds: Vec<String>,
    /// The image it runs, when it isn't built from a folder here.
    pub image: Option<String>,
    /// It's built from a folder on this computer (`build:`).
    pub builds: bool,
    pub platform: Option<String>,
    pub build_secrets: Vec<String>,
    pub build_platforms: Vec<String>,
    pub gpus: Gpus,
    /// A memory or CPU limit.
    pub limits: bool,
    pub cpus: Option<f64>,
    pub extra_hosts: bool,
    /// Secrets or configs copied in before it starts.
    pub files: bool,
    /// The networks it joins, by name.
    pub networks: Vec<String>,
}

/// A named volume whose driver Quayside doesn't apply.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeDriver {
    pub key: String,
    pub driver: Option<String>,
    pub options: Vec<String>,
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SubjectKind {
    App,
    Container,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subject {
    pub kind: SubjectKind,
    pub name: String,
    /// The compose file, for an app.
    pub file: Option<String>,
    /// The app's folder, which relative paths start from.
    pub dir: Option<String>,
    pub workloads: Vec<Workload>,
    pub volume_drivers: Vec<VolumeDriver>,
    /// Settings Move recreates a container without, when the check is for a move.
    pub uncarried: Vec<String>,
    /// A container Duplicate can copy with a finding's change made, for its Portability tab.
    pub duplicable: bool,
}

/// An app, from its compose project.
pub fn from_project(project: &Project) -> Subject {
    let mut written = windows_binds(&project.source, &project.dir);
    let home = crate::engine::remote::config::home();
    let workloads = project
        .services
        .iter()
        .map(|s| {
            let o = &s.options;
            let cpus = s.cpus.as_deref().and_then(|c| c.trim().parse::<f64>().ok());
            let windows_binds = written.remove(&s.name).unwrap_or_default();
            let local_binds = s
                .mounts
                .iter()
                .filter(|m| m.kind == MountKind::Bind && !windows_binds.iter().any(|(_, target, _)| *target == m.target))
                .filter_map(|m| m.source.as_deref())
                .filter(|source| crate::engine::remote::local_source(source, Some(&project.dir), home.as_deref()))
                .map(|source| shown_local(source, &project.dir))
                .collect();
            Workload {
                name: s.name.clone(),
                privileged: o.privileged,
                init: o.init,
                read_only: o.read_only,
                security_opt: o.security_opt.clone(),
                sysctls: o.sysctls.iter().map(|(k, _)| k.clone()).collect(),
                devices: o.devices.clone(),
                privileged_hook: o.post_start.iter().chain(&o.pre_stop).any(|h| h.privileged),
                restart: s.restart.clone().filter(|r| r != "no"),
                healthcheck: s.healthcheck.as_ref().is_some_and(|h| !h.disable && h.test.is_some()),
                waits_healthy: s.depends_on.iter().filter(|d| d.condition == "service_healthy").map(|d| d.service.clone()).collect(),
                network_mode: s.extras.network_mode.clone().filter(|m| m != "bridge" && m != "default"),
                hostname: s.hostname.clone(),
                hostname_unread: false,
                sysctls_unread: false,
                anonymous: s.mounts.iter().filter(|m| m.kind == MountKind::Volume && m.source.is_none()).map(|m| m.target.clone()).collect(),
                binds: s.mounts.iter().filter(|m| m.kind == MountKind::Bind).filter_map(|m| Some((m.source.clone()?, m.target.clone()))).collect(),
                windows_binds,
                open_ports: s
                    .ports
                    .iter()
                    .filter(|p| p.host_ip.as_deref().is_none_or(str::is_empty))
                    .map(|p| (p.host, p.container, p.protocol.clone()))
                    .collect(),
                ports: s.ports.iter().map(|p| (p.host_ip.clone().filter(|ip| !ip.is_empty()), p.host, p.container, p.protocol.clone())).collect(),
                local_binds,
                image: s.image.clone().filter(|i| s.build.is_none() && !i.trim().is_empty()),
                builds: s.build.is_some(),
                platform: s.extras.platform.clone(),
                build_secrets: s.extras.build_secrets.clone(),
                build_platforms: s.extras.build_platforms.clone(),
                gpus: o.gpus.clone(),
                limits: s.cpus.is_some() || s.memory.is_some(),
                cpus,
                extra_hosts: !o.extra_hosts.is_empty(),
                files: !o.secrets.is_empty() || !o.configs.is_empty(),
                networks: s.networks.iter().map(|n| project.network(&n.key).map_or_else(|| n.key.clone(), |d| d.name.clone())).collect(),
            }
        })
        .collect();
    let volume_drivers = project
        .volumes
        .iter()
        .filter(|v| !v.external && (v.driver.as_deref().is_some_and(|d| d != "local") || !v.driver_opts.is_empty()))
        .map(|v| VolumeDriver { key: v.key.clone(), driver: v.driver.clone(), options: v.driver_opts.clone() })
        .collect();
    Subject {
        kind: SubjectKind::App,
        name: project.name.clone(),
        file: Some(project.file.clone()),
        dir: Some(project.dir.clone()),
        workloads,
        volume_drivers,
        uncarried: Vec::new(),
        duplicable: false,
    }
}

/// A folder on this computer as the compose file most likely writes it: `./web/public` inside the
/// app's folder, the path itself elsewhere.
fn shown_local(source: &str, dir: &str) -> String {
    let path = std::path::Path::new(source);
    match path.strip_prefix(dir) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("./{}", rest.to_string_lossy().replace('\\', "/")),
        _ => source.to_string(),
    }
}

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Whether a path is one of Windows' (`C:\data`, `D:/data`, `\\server\share`) or one an engine
/// reaches a Windows drive by: `/mnt/c/data` in WSL, `/run/desktop/mnt/host/c/data` in Docker Desktop.
pub fn windows_path(path: &str) -> bool {
    let drive = |p: &str| {
        let b = p.as_bytes();
        b.first().is_some_and(u8::is_ascii_alphabetic) && b.get(1).is_none_or(|c| *c == b'/')
    };
    let mounted = path.strip_prefix("/mnt/").or_else(|| path.strip_prefix("/run/desktop/mnt/host/")).is_some_and(drive);
    mounted || crate::preflight::is_windows_path(path)
}

/// Whether `path` sits inside the folder `dir`, comparing as Windows does: without case, either slash.
pub fn inside(path: &str, dir: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let (path, dir) = (norm(path), norm(dir));
    !dir.is_empty() && path.starts_with(&format!("{dir}/"))
}

/// The Windows paths each service bind-mounts, as the main compose file writes them (before
/// variables are filled in, so a path from `.env` isn't one: it's each computer's own).
/// Whether a compose file's text could hold a Windows path (`preflight::is_windows_path`): a drive
/// letter that starts a word, or two backslashes. Most files don't, and skip a second parse.
pub(super) fn may_hold_windows_path(source: &str) -> bool {
    let b = source.as_bytes();
    source.contains(r"\\")
        || b.windows(3)
            .enumerate()
            .any(|(i, w)| w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'\\' | b'/') && (i == 0 || !b[i - 1].is_ascii_alphanumeric()))
}

fn windows_binds(source: &str, dir: &str) -> HashMap<String, Vec<(String, String, bool)>> {
    let mut out: HashMap<String, Vec<(String, String, bool)>> = HashMap::new();
    if !may_hold_windows_path(source) {
        return out;
    }
    let key = |k: &str| Yaml::String(k.into());
    let Ok(Yaml::Mapping(root)) = oneyaml::from_str_with(source, &oneyaml::Compat::serde_yaml()) else { return out };
    let Some(Yaml::Mapping(services)) = root.get(&key("services")) else { return out };
    for (name, service) in services {
        let (Some(name), Yaml::Mapping(service)) = (name.as_str(), service) else { continue };
        let Some(Yaml::Sequence(volumes)) = service.get(&key("volumes")) else { continue };
        for v in volumes {
            let (source, target) = match v {
                Yaml::String(raw) => {
                    // A drive letter's colon isn't a separator: C:\data:/data.
                    let split = match raw.as_bytes() {
                        [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => raw[2..].split_once(':').map(|(s, r)| (format!("{}{s}", &raw[..2]), r)),
                        _ => raw.split_once(':').map(|(s, r)| (s.to_string(), r)),
                    };
                    let Some((source, rest)) = split else { continue };
                    (source, rest.split(':').next().unwrap_or_default().to_string())
                }
                Yaml::Mapping(m) if m.get(&key("type")).and_then(Yaml::as_str) == Some("bind") => {
                    let field = |k: &str| m.get(&key(k)).and_then(Yaml::as_str).unwrap_or_default().to_string();
                    (field("source"), field("target"))
                }
                _ => continue,
            };
            if crate::preflight::is_windows_path(&source) {
                let within = inside(&source, dir);
                out.entry(name.to_string()).or_default().push((source, target, within));
            }
        }
    }
    out
}

fn texts(v: &Value, pointer: &str) -> Vec<String> {
    v.pointer(pointer).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn yes(v: &Value, pointer: &str) -> bool {
    v.pointer(pointer).and_then(Value::as_bool) == Some(true)
}

fn number(v: &Value, pointer: &str) -> f64 {
    v.pointer(pointer).and_then(Value::as_f64).unwrap_or(0.0)
}

fn anonymous(name: &str) -> bool {
    name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// One container, from its `inspect` (Docker's shape, Podman's, or WSL Containers' own).
pub fn from_inspect(c: &Value) -> Workload {
    let id = text(c, "/Id").unwrap_or_default();
    let hostname = text(c, "/Config/Hostname").filter(|h| !id.starts_with(h)).map(str::to_string);
    let mut binds = Vec::new();
    let mut anonymous_targets = Vec::new();
    for m in c.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
        let Some(target) = text(m, "/Destination") else { continue };
        match text(m, "/Type") {
            Some("bind") => {
                if let Some(source) = text(m, "/Source") {
                    binds.push((source.to_string(), target.to_string()));
                }
            }
            Some("volume") | None => {
                let name = text(m, "/Name").unwrap_or_default();
                if name.is_empty() || anonymous(name) {
                    anonymous_targets.push(target.to_string());
                }
            }
            _ => {}
        }
    }
    let mut open_ports = Vec::new();
    let mut ports = Vec::new();
    if let Some(bindings) = c.pointer("/HostConfig/PortBindings").and_then(Value::as_object) {
        for (key, list) in bindings {
            let (port, protocol) = key.split_once('/').unwrap_or((key, "tcp"));
            let Ok(container) = port.parse::<u16>() else { continue };
            for b in list.as_array().into_iter().flatten() {
                let ip = text(b, "/HostIp");
                let host_port = text(b, "/HostPort").and_then(|p| p.parse().ok());
                if ip.is_none_or(|ip| ip == "0.0.0.0" || ip == "::") {
                    open_ports.push((host_port, container, protocol.to_string()));
                }
                let ip = ip.filter(|ip| *ip != "0.0.0.0" && *ip != "::").map(str::to_string);
                if !ports.contains(&(ip.clone(), host_port, container, protocol.to_string())) {
                    ports.push((ip, host_port, container, protocol.to_string()));
                }
            }
        }
    }
    open_ports.sort();
    ports.sort();
    let test = texts(c, "/Config/Healthcheck/Test");
    let nano = number(c, "/HostConfig/NanoCpus");
    let quota = number(c, "/HostConfig/CpuQuota");
    let cpus = if nano > 0.0 {
        Some(nano / 1e9)
    } else if quota > 0.0 {
        Some(quota / Some(number(c, "/HostConfig/CpuPeriod")).filter(|p| *p > 0.0).unwrap_or(100_000.0))
    } else {
        None
    };
    let mode = text(c, "/HostConfig/NetworkMode").filter(|m| matches!(*m, "host" | "none") || m.starts_with("container:"));
    let gpus = crate::engine::gpus::from_inspect(c).map(|(g, _)| g).unwrap_or_default();
    let devices: Vec<String> = c
        .pointer("/HostConfig/Devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| text(d, "/PathOnHost").map(str::to_string))
        // GPUs bring their own device nodes; they're GPUs, not devices someone added.
        .filter(|d| gpus == Gpus::None || !(d.starts_with("/dev/nvidia") || d == "/dev/dxg" || d.starts_with("/dev/dri")))
        .collect();
    let home = crate::engine::remote::config::home();
    let local_binds = binds
        .iter()
        .filter(|(source, _)| !windows_path(source) && crate::engine::remote::local_source(source, None, home.as_deref()))
        .map(|(s, _)| s.clone())
        .collect();
    // Podman's inspect has an OCIRuntime (Docker's doesn't) and no sysctls, nor does its
    // Docker-compatible API; the command that created it, when there was one, names them.
    let podman = c.get("OCIRuntime").is_some();
    let created_with = podman.then(|| create_command_sysctls(c)).flatten();
    let sysctls_unread = podman && c.pointer("/HostConfig/Sysctls").is_none() && created_with.is_none();
    let sysctls = match c.pointer("/HostConfig/Sysctls").and_then(Value::as_object) {
        Some(m) => m.keys().cloned().collect(),
        None => created_with.unwrap_or_default(),
    };
    Workload {
        name: text(c, "/Name").unwrap_or_default().trim_start_matches('/').to_string(),
        privileged: yes(c, "/HostConfig/Privileged"),
        init: yes(c, "/HostConfig/Init"),
        read_only: yes(c, "/HostConfig/ReadonlyRootfs"),
        security_opt: texts(c, "/HostConfig/SecurityOpt"),
        sysctls,
        devices,
        privileged_hook: false,
        restart: text(c, "/HostConfig/RestartPolicy/Name").filter(|r| *r != "no").map(str::to_string),
        healthcheck: test.first().is_some_and(|t| t != "NONE"),
        waits_healthy: Vec::new(),
        network_mode: mode.map(str::to_string),
        hostname,
        hostname_unread: c.get("Config").is_some_and(|config| config.get("Hostname").is_none()),
        sysctls_unread,
        anonymous: anonymous_targets,
        windows_binds: binds.iter().filter(|(source, _)| windows_path(source)).map(|(source, target)| (source.clone(), target.clone(), false)).collect(),
        binds,
        open_ports,
        ports,
        local_binds,
        image: text(c, "/Config/Image").or_else(|| text(c, "/ImageName")).map(str::to_string),
        builds: false,
        platform: None,
        build_secrets: Vec::new(),
        build_platforms: Vec::new(),
        gpus,
        limits: number(c, "/HostConfig/Memory") > 0.0 || cpus.is_some(),
        cpus,
        extra_hosts: !texts(c, "/HostConfig/ExtraHosts").is_empty()
            || ["/Config/Labels/", "/Labels/"].iter().any(|at| !hosts::from_label(text(c, &format!("{at}{}", hosts::LABEL_HOSTS))).is_empty()),
        files: false,
        networks: c.pointer("/NetworkSettings/Networks").and_then(Value::as_object).map(|n| n.keys().cloned().collect()).unwrap_or_default(),
    }
}

/// The kernel parameters a Podman container was created with, from `Config.CreateCommand`'s
/// `--sysctl` flags, up to the image (what follows is the container's own command). `None` for a
/// container that wasn't created from Podman's command line (through its API, say), which doesn't
/// keep the command.
pub fn create_command_sysctls(c: &Value) -> Option<Vec<String>> {
    let command = texts(c, "/Config/CreateCommand");
    if command.is_empty() {
        return None;
    }
    let image: Vec<&str> = [text(c, "/ImageName"), text(c, "/Config/Image")].into_iter().flatten().collect();
    let mut found = Vec::new();
    let mut args = command.iter().skip(1);
    while let Some(arg) = args.next() {
        if image.contains(&arg.as_str()) {
            break;
        }
        let value = match arg.strip_prefix("--sysctl=") {
            Some(value) => Some(value.to_string()),
            None if arg == "--sysctl" => args.next().cloned(),
            None => None,
        };
        if let Some(key) = value.as_deref().and_then(|v| v.split_once('=')).map(|(k, _)| k.trim()).filter(|k| !k.is_empty())
            && !found.iter().any(|f: &String| f == key)
        {
            found.push(key.to_string());
        }
    }
    Some(found)
}

/// A container, checked for engines to run it on as it is.
pub fn container(c: &Value) -> Subject {
    let workload = from_inspect(c);
    Subject {
        kind: SubjectKind::Container,
        name: workload.name.clone(),
        file: None,
        dir: None,
        workloads: vec![workload],
        volume_drivers: Vec::new(),
        uncarried: Vec::new(),
        duplicable: true,
    }
}

/// A container, checked for Move: Move recreates it with its ports, environment, mounts, command,
/// restart policy, limits, labels, health check and networks (`migrate::spec_from_inspect`), so the
/// rest isn't checked against the target and is listed as left behind instead.
pub fn moving(c: &Value) -> Subject {
    let mut subject = container(c);
    subject.duplicable = false;
    let w = &mut subject.workloads[0];
    let mut left = Vec::new();
    let mut leave = |label: &str, present: bool| {
        if present {
            left.push(label.to_string());
        }
    };
    leave("privileged: true", w.privileged);
    leave("init", w.init);
    leave("read_only", w.read_only);
    leave("security_opt", !w.security_opt.is_empty());
    leave("sysctls", !w.sysctls.is_empty());
    leave("devices", !w.devices.is_empty());
    leave("GPUs", w.gpus != Gpus::None);
    leave("hostname", w.hostname.is_some());
    leave("extra_hosts", w.extra_hosts);
    leave("cap_add", !texts(c, "/HostConfig/CapAdd").is_empty() || !texts(c, "/HostConfig/CapDrop").is_empty());
    leave("dns", !texts(c, "/HostConfig/Dns").is_empty());
    leave("ulimits", c.pointer("/HostConfig/Ulimits").and_then(Value::as_array).is_some_and(|u| !u.is_empty()));
    if let Some(mode) = w.network_mode.clone() {
        leave(&format!("network_mode: {}", if mode.starts_with("container:") { "container" } else { mode.as_str() }), true);
    }
    w.privileged = false;
    w.init = false;
    w.read_only = false;
    w.security_opt.clear();
    w.sysctls.clear();
    w.devices.clear();
    w.gpus = Gpus::None;
    w.hostname = None;
    w.hostname_unread = false;
    w.sysctls_unread = false;
    w.extra_hosts = false;
    w.network_mode = None;
    subject.uncarried = left;
    subject
}
