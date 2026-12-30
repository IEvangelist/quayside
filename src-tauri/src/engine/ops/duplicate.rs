//! Duplicate: a new container with another's settings, a new name and free host ports.
//!
//! The settings are what the original was created with, read as a copy (`created`): environment,
//! command, entrypoint, mounts, networks, limits, restart policy, health check, terminal, DNS,
//! hosts, capabilities and the rest, with values the image already provides left to the image.
//! Each published port keeps its host address and moves to the next free host port. Named volumes
//! are shared unless the user gives the copy its own, empty or copied.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{
    container_name,
    created::{Kept, MountKind, PlannedMount},
};
use crate::engine::{
    ACTION_TIMEOUT, Backend, ContainerAction, ObjectType, PortSpec, RunSpec,
    error::{EngineError, EngineResult},
    model::*,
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
    /// What Duplicate will make of container `id`.
    pub async fn duplicate_plan(&self, id: &str) -> EngineResult<DuplicatePlan> {
        let (source, containers, volumes) = tokio::join!(self.copy_source(id), self.containers(), self.volumes());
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
        let (source, containers, volumes, helper) = tokio::try_join!(self.copy_source(id), self.containers(), self.volumes(), helper)?;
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
