//! Apps: Compose projects as first-class things. Quayside finds them from Compose's container labels
//! and from compose files you've opened, and runs them itself with the engine's own commands, so
//! they work on engines that have no `compose` command (WSL Containers) and look the same as apps
//! started by `docker compose` everywhere else.

use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    appmodel::{AppModel, AppProvider, ComposeProvider},
    engine::{
        ACTION_TIMEOUT, Backend, HealthSpec, ObjectType, PortSpec, QUERY_TIMEOUT, RunSpec, VolumeSpec,
        build::BuildSpec,
        compose::{self, LABEL_CONFIG_HASH, LABEL_NETWORK, LABEL_PROJECT, LABEL_VOLUME, MountKind, Project, Service},
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
    },
    streams::{Signal, stream_lines},
};

// ───────────── Discovery ─────────────

fn provider(data_dir: &Path, engine: EngineKind) -> ComposeProvider<'_> {
    ComposeProvider { data_dir, engine }
}

/// Remembers a compose file you opened, so its app is listed even while nothing runs.
pub fn remember(data_dir: &Path, engine: EngineKind, project: &Project) {
    provider(data_dir, engine).remember(project);
}

pub fn forget(data_dir: &Path, engine: EngineKind, name: &str) {
    provider(data_dir, engine).forget(name);
}

/// Every app on an engine: those with containers, and those you've opened but haven't started.
pub fn summarize(containers: &[Container], data_dir: &Path, engine: EngineKind) -> Vec<AppModel> {
    provider(data_dir, engine).discover(containers)
}

/// An app's watch rules, read fresh from its compose file.
pub fn watch_spec(data_dir: &Path, engine: EngineKind, file: &Path) -> EngineResult<crate::appmodel::WatchSpec> {
    provider(data_dir, engine).watch_spec(file)
}
// ───────────── Running ─────────────

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AppAction {
    Up,
    Down,
    Stop,
    Start,
    Restart,
    Pull,
    Build,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppOp {
    pub action: AppAction,
    pub name: String,
    /// The compose file, when there is one; Stop, Start, Restart and Down work without it.
    pub file: Option<String>,
    #[serde(default)]
    pub remove_volumes: bool,
}

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

fn check(token: &CancellationToken) -> EngineResult<()> {
    if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

fn project_containers<'a>(all: &'a [Container], name: &str) -> Vec<&'a Container> {
    all.iter().filter(|c| c.compose_project.as_deref() == Some(name)).collect()
}

/// `512M`, `1g`, `1.5GB`, `1048576` → bytes.
pub fn parse_bytes(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    let s = s.trim_end_matches('b');
    let (number, unit) = s.find(|c: char| c.is_ascii_alphabetic()).map(|at| s.split_at(at)).unwrap_or((s, ""));
    let n: f64 = number.trim().parse().ok()?;
    let factor = match unit {
        "" => 1.0,
        "k" => 1024.0,
        "m" => 1024.0 * 1024.0,
        "g" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((n * factor) as u64)
}

/// The engine command that creates and starts a service's container.
pub fn run_spec(project: &Project, service: &Service) -> EngineResult<RunSpec> {
    let first = service.networks.first();
    let mut network = first.and_then(|n| project.network(&n.key)).map(|n| n.name.clone());
    let mut aliases = vec![service.name.clone()];
    if let Some(n) = first {
        aliases.extend(n.aliases.iter().cloned());
    }
    let mut hostname = service.hostname.clone();
    if let Some(mode) = service.extras.network_mode.as_deref() {
        // Sharing another container's network: names and ports belong to that container.
        let shared = match service.network_service() {
            Some(target) => Some(
                project
                    .service(target)
                    .map(|t| project.container_name(t))
                    .ok_or_else(|| EngineError::InvalidInput(format!("{} shares the network of {target}, which isn't a service in this file.", service.name)))?,
            ),
            None => mode.strip_prefix("container:").map(|c| c.trim().to_string()),
        };
        if let Some(container) = shared {
            if !service.ports.is_empty() {
                return Err(EngineError::InvalidInput(format!("{} shares {container}'s network, so it can't publish ports of its own. Publish them on that service instead.", service.name)));
            }
            network = Some(format!("container:{container}"));
            hostname = None;
        } else {
            network = Some(mode.to_string());
        }
        // Aliases only exist on user-defined networks.
        aliases.clear();
    }
    let (entrypoint, mut args) = match &service.entrypoint {
        Some(parts) if !parts.is_empty() => (Some(parts[0].clone()), Some(parts[1..].to_vec())),
        _ => (None, None),
    };
    if let Some(command) = &service.command {
        args.get_or_insert_with(Vec::new).extend(command.iter().cloned());
    }
    let mut volumes = Vec::new();
    let mut tmpfs = Vec::new();
    for m in &service.mounts {
        match m.kind {
            MountKind::Tmpfs => tmpfs.push(m.target.clone()),
            MountKind::Bind => volumes.push(VolumeSpec { source: m.source.clone().unwrap_or_default(), target: m.target.clone(), read_only: m.read_only }),
            MountKind::Volume => {
                let source = match &m.source {
                    Some(key) => project.volume(key).map(|v| v.name.clone()).unwrap_or_else(|| key.clone()),
                    None => String::new(),
                };
                volumes.push(VolumeSpec { source, target: m.target.clone(), read_only: m.read_only });
            }
        }
    }
    let cpus = service.cpus.as_deref().map(|c| c.parse::<f64>().map_err(|_| EngineError::InvalidInput(format!("{}: “{c}” isn't a CPU count.", service.name)))).transpose()?;
    let memory_bytes = service
        .memory
        .as_deref()
        .map(|m| parse_bytes(m).ok_or_else(|| EngineError::InvalidInput(format!("{}: “{m}” isn't a memory size.", service.name))))
        .transpose()?;
    Ok(RunSpec {
        image: project.image(service),
        name: Some(project.container_name(service)),
        ports: service
            .ports
            .iter()
            .map(|p| PortSpec { host_ip: p.host_ip.clone(), host_port: p.host, container_port: p.container, protocol: p.protocol.clone() })
            .collect(),
        env: service.environment.iter().map(|(k, v)| crate::engine::EnvVar { key: k.clone(), value: v.clone() }).collect(),
        volumes,
        command: None,
        restart: service.restart.clone(),
        cpus,
        memory_bytes,
        labels: project.labels(service),
        network,
        user: service.user.clone(),
        workdir: service.working_dir.clone(),
        entrypoint,
        args,
        network_aliases: aliases,
        hostname,
        health: service.healthcheck.as_ref().map(|h| HealthSpec {
            disable: h.disable,
            command: h.test.clone(),
            interval: h.interval.clone(),
            timeout: h.timeout.clone(),
            retries: h.retries,
            start_period: h.start_period.clone(),
        }),
        tmpfs,
    })
}

async fn stream(backend: &Backend, args: Vec<String>, token: &CancellationToken, prefix: &str, log: Log<'_>) -> EngineResult<()> {
    let mut last_error = String::new();
    let result = stream_lines(&backend.exe, &args, token.clone(), |signal| {
        if let Signal::Line { text, stderr } = signal {
            let text = crate::engine::parse::strip_ansi(&text);
            let text = text.trim_end();
            if !text.is_empty() {
                if stderr || text.to_ascii_lowercase().contains("error") {
                    last_error = text.to_string();
                }
                log(format!("{prefix} | {text}"));
            }
        }
    })
    .await;
    result.map_err(|e| match e {
        EngineError::Command { message, .. } if !last_error.is_empty() => EngineError::Command { message: last_error.clone(), detail: Some(message) },
        other => other,
    })
}

fn label(value: &Value, key: &str) -> Option<String> {
    value.pointer("/Config/Labels").and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string)
}

/// Waits for a dependency to be ready in the way `depends_on` asks.
async fn wait_for(backend: &Backend, project: &Project, dep: &compose::Dependency, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if dep.condition == "service_started" {
        return Ok(());
    }
    let Some(service) = project.services.iter().find(|s| s.name == dep.service) else { return Ok(()) };
    let name = project.container_name(service);
    let healthy = dep.condition == "service_healthy";
    if healthy && service.healthcheck.as_ref().is_none_or(|h| h.disable) {
        log(format!("{} | waiting for its image's health check", dep.service));
    } else {
        log(format!("{} | waiting until it's {}", dep.service, if healthy { "healthy" } else { "finished" }));
    }
    let deadline = Instant::now() + Duration::from_secs(if healthy { 180 } else { 600 });
    loop {
        check(token)?;
        let info = backend.inspect(ObjectType::Container, &name).await?;
        let status = info.pointer("/State/Status").and_then(Value::as_str).unwrap_or_default().to_string();
        if healthy {
            match info.pointer("/State/Health/Status").and_then(Value::as_str) {
                Some("healthy") => return Ok(()),
                Some("unhealthy") => return Err(EngineError::Command { message: format!("{} reported unhealthy, so its dependents weren't started.", dep.service), detail: None }),
                None if status != "running" => return Err(EngineError::Command { message: format!("{} stopped before it was healthy.", dep.service), detail: None }),
                None => return Err(EngineError::Command { message: format!("{} has no health check, so nothing can wait for it to be healthy.", dep.service), detail: None }),
                _ => {}
            }
        } else if status == "exited" {
            let code = info.pointer("/State/ExitCode").and_then(Value::as_i64).unwrap_or(0);
            return if code == 0 { Ok(()) } else { Err(EngineError::Command { message: format!("{} exited with code {code}, so its dependents weren't started.", dep.service), detail: None }) };
        }
        if Instant::now() > deadline {
            return Err(EngineError::Command { message: format!("Gave up waiting for {}.", dep.service), detail: None });
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
    }
}

async fn ensure_resources(backend: &Backend, project: &Project, log: Log<'_>) -> EngineResult<()> {
    let used: HashSet<&str> = project.services.iter().flat_map(|s| s.networks.iter().map(|n| n.key.as_str())).collect();
    let existing: HashSet<String> = backend.networks().await?.into_iter().map(|n| n.name).collect();
    for net in project.networks.iter().filter(|n| used.contains(n.key.as_str())) {
        if existing.contains(&net.name) {
            continue;
        }
        if net.external {
            return Err(EngineError::InvalidInput(format!("The external network {} doesn't exist. Create it first.", net.name)));
        }
        let mut args = vec!["network".into(), "create".into(), "--label".into(), format!("{LABEL_PROJECT}={}", project.name), "--label".into(), format!("{LABEL_NETWORK}={}", net.key)];
        if net.internal {
            args.push("--internal".into());
        }
        args.push(net.name.clone());
        backend.run(args, ACTION_TIMEOUT).await?;
        log(format!("Network {} | created", net.name));
    }
    let existing: HashSet<String> = backend.volumes().await?.into_iter().map(|v| v.name).collect();
    for vol in &project.volumes {
        if existing.contains(&vol.name) {
            continue;
        }
        if vol.external {
            return Err(EngineError::InvalidInput(format!("The external volume {} doesn't exist. Create it first.", vol.name)));
        }
        let args = vec!["volume".into(), "create".into(), "--label".into(), format!("{LABEL_PROJECT}={}", project.name), "--label".into(), format!("{LABEL_VOLUME}={}", vol.key), vol.name.clone()];
        backend.run(args, ACTION_TIMEOUT).await?;
        log(format!("Volume {} | created", vol.name));
    }
    Ok(())
}

async fn image_exists(backend: &Backend, image: &str) -> bool {
    backend.inspect(ObjectType::Image, image).await.is_ok()
}

/// What building a service's image takes, as `docker compose build` would run it.
pub fn build_spec(project: &Project, service: &Service) -> Option<BuildSpec> {
    let build = service.build.as_ref()?;
    // A Compose dockerfile path is relative to the build context.
    let dockerfile = build.dockerfile.as_ref().map(|f| {
        let p = Path::new(f);
        if p.is_absolute() { f.clone() } else { Path::new(&build.context).join(p).to_string_lossy().into_owned() }
    });
    Some(BuildSpec {
        context: build.context.clone(),
        dockerfile,
        tags: vec![project.image(service)],
        build_args: build.args.iter().map(|(k, v)| crate::engine::EnvVar { key: k.clone(), value: v.clone() }).collect(),
        target: build.target.clone(),
        no_cache: false,
        pull: false,
        ..Default::default()
    })
}

async fn build_service(backend: &Backend, project: &Project, service: &Service, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let Some(spec) = build_spec(project, service) else { return Ok(()) };
    log(format!("{} | building {}", service.name, project.image(service)));
    stream(backend, backend.args_build(&spec)?, token, &service.name, log).await.map_err(|e| match e {
        EngineError::Command { message, detail } => EngineError::Command { message: format!("Building {} failed: {message}", service.name), detail },
        other => other,
    })
}

async fn pull_service(backend: &Backend, project: &Project, service: &Service, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let image = project.image(service);
    log(format!("{} | pulling {image}", service.name));
    stream(backend, backend.args_pull(&image)?, token, &service.name, log).await
}

/// Brings the app up: networks and volumes, images, then each service in dependency order.
/// Containers whose settings haven't changed are kept; changed ones are recreated.
pub async fn up(backend: &Backend, project: &Project, force_build: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    converge(backend, project, None, force_build, token, log).await.map(drop)
}

/// Recreates only these services from their current images (and the sidecars sharing their
/// network), without waiting on what they depend on, as `docker compose up --no-deps` does after a
/// rebuild. A service whose image didn't change keeps its container. Returns the services whose
/// containers were created anew.
pub async fn recreate(backend: &Backend, project: &Project, services: &[String], token: &CancellationToken, log: Log<'_>) -> EngineResult<Vec<String>> {
    converge(backend, project, Some(services), false, token, log).await
}

async fn converge(backend: &Backend, project: &Project, only: Option<&[String]>, force_build: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<Vec<String>> {
    if only.is_none() {
        for w in &project.warnings {
            log(format!("Note | {w}"));
        }
    }
    ensure_resources(backend, project, log).await?;
    let ordered = compose::order(project)?;
    for service in ordered.iter().filter(|_| only.is_none()) {
        check(token)?;
        let image = project.image(service);
        if service.build.is_some() && (force_build || !image_exists(backend, &image).await) {
            build_service(backend, project, service, token, log).await?;
        } else if !image_exists(backend, &image).await {
            pull_service(backend, project, service, token, log).await?;
        }
    }

    let all = backend.containers().await?;
    let existing = project_containers(&all, &project.name);
    // A container sharing another's network has to follow it when that one is created anew.
    let mut fresh: HashSet<&str> = HashSet::new();
    for service in &ordered {
        check(token)?;
        let follows = service.network_service().is_some_and(|main| fresh.contains(main));
        if let Some(only) = only {
            if !only.contains(&service.name) && !follows {
                continue;
            }
        } else {
            for dep in &service.depends_on {
                wait_for(backend, project, dep, token, log).await?;
            }
        }
        let name = project.container_name(service);
        // The image ID is part of the fingerprint, so a rebuilt or newly pulled image recreates the container.
        let image_id = backend.inspect(ObjectType::Image, &project.image(service)).await.ok().and_then(|i| i.get("Id").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
        let hash = format!("{}-{}", project.config_hash(service), image_id.trim_start_matches("sha256:").chars().take(12).collect::<String>());
        let current = existing.iter().find(|c| c.name == name).copied().or_else(|| all.iter().find(|c| c.name == name));
        if let Some(c) = current {
            let info = backend.inspect(ObjectType::Container, &c.id).await.ok();
            let same = info.as_ref().and_then(|i| label(i, LABEL_CONFIG_HASH)).as_deref() == Some(hash.as_str());
            if same && !follows {
                if c.state != ContainerState::Running {
                    backend.container_action(&c.id, crate::engine::ContainerAction::Start).await?;
                    log(format!("{} | started", service.name));
                } else {
                    log(format!("{} | running, unchanged", service.name));
                }
                continue;
            }
            log(format!("{} | {}, recreating", service.name, if same { "its network's container was recreated" } else { "settings changed" }));
            backend.remove(ObjectType::Container, &c.id, true).await?;
        }
        fresh.insert(service.name.as_str());
        let mut spec = run_spec(project, service)?;
        if let Some(l) = spec.labels.iter_mut().find(|l| l.key == LABEL_CONFIG_HASH) {
            l.value = hash.clone();
        }
        let id = backend.run_container(&spec).await.map_err(|e| match e {
            EngineError::Command { message, detail } => EngineError::Command { message: format!("Starting {} failed: {message}", service.name), detail },
            other => other,
        })?;
        // Further networks are joined after the container exists, each with the service's name.
        for extra in service.networks.iter().skip(1) {
            let Some(net) = project.network(&extra.key) else { continue };
            let flag = if backend.kind == EngineKind::Wslc { "--network-alias" } else { "--alias" };
            let mut args = vec!["network".into(), "connect".into()];
            for alias in std::iter::once(&service.name).chain(extra.aliases.iter()) {
                args.extend([flag.into(), alias.clone()]);
            }
            args.extend([net.name.clone(), id.clone()]);
            backend.run(args, ACTION_TIMEOUT).await?;
        }
        log(format!("{} | started", service.name));
    }
    let known: HashSet<&str> = project.services.iter().map(|s| s.name.as_str()).collect();
    for orphan in existing.iter().filter(|c| only.is_none() && c.compose_service.as_deref().is_some_and(|s| !known.contains(s))) {
        log(format!("Note | {} isn't in the compose file anymore. Remove the app to clean it up.", orphan.name));
    }
    Ok(ordered.iter().filter(|s| fresh.contains(s.name.as_str())).map(|s| s.name.clone()).collect())
}

/// Rebuilds one service's image (or pulls it again, when it has no build section) and recreates
/// its container, leaving the rest of the app as it is.
pub async fn rebuild_service(backend: &Backend, project: &Project, service: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let s = project.services.iter().find(|s| s.name == service).ok_or_else(|| EngineError::InvalidInput(format!("{} has no service named {service}.", project.name)))?;
    if s.build.is_some() {
        build_service(backend, project, s, token, log).await?;
    } else {
        pull_service(backend, project, s, token, log).await?;
    }
    check(token)?;
    recreate(backend, project, &[service.to_string()], token, log).await.map(drop)
}

/// Stops and removes the app's containers and networks; volumes too when asked.
pub async fn down(backend: &Backend, name: &str, project: Option<&Project>, remove_volumes: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let all = backend.containers().await?;
    for c in project_containers(&all, name) {
        check(token)?;
        backend.remove(ObjectType::Container, &c.id, true).await?;
        log(format!("{} | removed", c.compose_service.as_deref().unwrap_or(&c.name)));
    }
    let networks: Vec<String> = match project {
        Some(p) => p.networks.iter().filter(|n| !n.external).map(|n| n.name.clone()).collect(),
        None => vec![format!("{name}_default")],
    };
    let existing: HashSet<String> = backend.networks().await?.into_iter().map(|n| n.name).collect();
    for net in networks.into_iter().filter(|n| existing.contains(n)) {
        backend.remove(ObjectType::Network, &net, false).await?;
        log(format!("Network {net} | removed"));
    }
    if remove_volumes {
        let names: Vec<String> = project.map(|p| p.volumes.iter().filter(|v| !v.external).map(|v| v.name.clone()).collect()).unwrap_or_default();
        let existing: HashSet<String> = backend.volumes().await?.into_iter().map(|v| v.name).collect();
        for vol in names.into_iter().filter(|v| existing.contains(v)) {
            backend.remove(ObjectType::Volume, &vol, false).await?;
            log(format!("Volume {vol} | removed"));
        }
    }
    Ok(())
}

/// Start, stop or restart every container in the app. Starts follow dependency order.
pub async fn lifecycle(backend: &Backend, name: &str, project: Option<&Project>, action: AppAction, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let all = backend.containers().await?;
    let mut targets = project_containers(&all, name);
    if let Some(p) = project {
        let order: Vec<String> = compose::order(p)?.iter().map(|s| s.name.clone()).collect();
        targets.sort_by_key(|c| c.compose_service.as_ref().and_then(|s| order.iter().position(|o| o == s)).unwrap_or(usize::MAX));
        if action == AppAction::Stop {
            targets.reverse();
        }
    }
    if targets.is_empty() {
        return Err(EngineError::InvalidInput(format!("{name} has no containers yet. Start it to create them.")));
    }
    let verb = match action {
        AppAction::Stop => crate::engine::ContainerAction::Stop,
        AppAction::Restart => crate::engine::ContainerAction::Restart,
        _ => crate::engine::ContainerAction::Start,
    };
    for c in targets {
        check(token)?;
        if (verb == crate::engine::ContainerAction::Stop && c.state != ContainerState::Running) || (verb == crate::engine::ContainerAction::Start && c.state == ContainerState::Running) {
            continue;
        }
        backend.container_action(&c.id, verb).await?;
        let done = match action {
            AppAction::Stop => "stopped",
            AppAction::Restart => "restarted",
            _ => "started",
        };
        log(format!("{} | {done}", c.compose_service.as_deref().unwrap_or(&c.name)));
    }
    Ok(())
}

pub async fn pull(backend: &Backend, project: &Project, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    for service in project.services.iter().filter(|s| s.image.is_some()) {
        check(token)?;
        pull_service(backend, project, service, token, log).await?;
    }
    Ok(())
}

pub async fn build(backend: &Backend, project: &Project, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let services: Vec<&Service> = project.services.iter().filter(|s| s.build.is_some()).collect();
    if services.is_empty() {
        return Err(EngineError::InvalidInput("No service in this app has a build section.".into()));
    }
    for service in services {
        check(token)?;
        build_service(backend, project, service, token, log).await?;
    }
    Ok(())
}

/// Runs an app action end to end, reading the compose file when the action needs it.
pub async fn run(backend: &Backend, op: &AppOp, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let project = op.file.as_deref().map(|f| compose::load(Path::new(f))).transpose();
    let needs_file = matches!(op.action, AppAction::Up | AppAction::Pull | AppAction::Build);
    let project = match project {
        Ok(p) => p,
        Err(e) if needs_file => return Err(e),
        Err(_) => None,
    };
    let file = || project.as_ref().ok_or_else(|| EngineError::InvalidInput("Open the app's compose file to do that.".into()));
    match op.action {
        AppAction::Up => up(backend, file()?, false, token, log).await,
        AppAction::Build => build(backend, file()?, token, log).await,
        AppAction::Pull => pull(backend, file()?, token, log).await,
        AppAction::Down => down(backend, &op.name, project.as_ref(), op.remove_volumes, token, log).await,
        action => lifecycle(backend, &op.name, project.as_ref(), action, token, log).await,
    }
}

pub async fn containers(backend: &Backend) -> EngineResult<Vec<Container>> {
    tokio::time::timeout(QUERY_TIMEOUT, backend.containers()).await.map_err(|_| EngineError::Timeout(QUERY_TIMEOUT.as_secs()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_bytes("512M"), Some(512 << 20));
        assert_eq!(parse_bytes("1g"), Some(1 << 30));
        assert_eq!(parse_bytes("1.5GB"), Some(3 << 29));
        assert_eq!(parse_bytes("2048"), Some(2048));
        assert_eq!(parse_bytes("lots"), None);
    }

    #[test]
    fn run_spec_matches_compose() {
        let vars = Default::default();
        let p = compose::parse(
            "name: shop\nservices:\n  api:\n    image: shop/api\n    entrypoint: [\"/bin/sh\", \"-c\"]\n    command: [\"echo hi\"]\n    networks:\n      back: { aliases: [backend] }\n      default: {}\n    volumes: [\"data:/data\", \"/cache\"]\n    deploy: { resources: { limits: { memory: 256M } } }\nnetworks:\n  back: {}\nvolumes:\n  data: {}\n",
            Path::new(r"C:\shop\compose.yaml"),
            Path::new(r"C:\shop"),
            &vars,
        )
        .unwrap();
        let spec = run_spec(&p, &p.services[0]).unwrap();
        assert_eq!(spec.entrypoint.as_deref(), Some("/bin/sh"));
        assert_eq!(spec.args.as_deref(), Some(&["-c".to_string(), "echo hi".to_string()][..]));
        assert_eq!(spec.network.as_deref(), Some("shop_back"));
        assert_eq!(spec.network_aliases, ["api", "backend"]);
        assert_eq!(spec.volumes[0].source, "shop_data");
        assert_eq!(spec.volumes[1].source, "");
        assert_eq!(spec.memory_bytes, Some(256 << 20));
        assert_eq!(spec.name.as_deref(), Some("shop-api-1"));
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let args = wslc.args_run(&spec).unwrap();
        let tail: Vec<&str> = args.iter().rev().take(4).rev().map(String::as_str).collect();
        assert_eq!(tail, ["/bin/sh", "shop/api", "-c", "echo hi"]);
        assert!(args.windows(2).any(|w| w == ["--volume", "/cache"]));
    }

    #[test]
    fn sidecars_share_their_main_network() {
        let vars = Default::default();
        let p = compose::parse(
            "name: shop\nservices:\n  web:\n    image: nginx\n    hostname: web\n    ports: [\"8080:80\"]\n  proxy:\n    image: envoy\n    hostname: ignored\n    network_mode: service:web\n  host:\n    image: tool\n    network_mode: host\n",
            Path::new(r"C:\shop\compose.yaml"),
            Path::new(r"C:\shop"),
            &vars,
        )
        .unwrap();
        // The sidecar starts after its main, joins no network of its own, and only web needs the default network.
        let order: Vec<&str> = compose::order(&p).unwrap().iter().map(|s| s.name.as_str()).collect();
        assert!(order.iter().position(|s| *s == "web") < order.iter().position(|s| *s == "proxy"));
        assert!(p.service("proxy").unwrap().networks.is_empty());
        let spec = run_spec(&p, p.service("proxy").unwrap()).unwrap();
        assert_eq!(spec.network.as_deref(), Some("container:shop-web-1"));
        assert!(spec.network_aliases.is_empty() && spec.hostname.is_none() && spec.ports.is_empty());
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert!(wslc.args_run(&spec).unwrap().windows(2).any(|w| w == ["--network", "container:shop-web-1"]));
        assert_eq!(run_spec(&p, p.service("host").unwrap()).unwrap().network.as_deref(), Some("host"));
        // network_mode joins the config hash only when it's set.
        assert_ne!(p.config_hash(p.service("proxy").unwrap()), {
            let mut plain = p.service("proxy").unwrap().clone();
            plain.extras.network_mode = None;
            p.config_hash(&plain)
        });
        // Ports on a sidecar are refused, plainly.
        let err = compose::parse("services:\n  web:\n    image: a\n  side:\n    image: b\n    network_mode: service:web\n    ports: [\"9000:9000\"]\n", Path::new("c.yaml"), Path::new("."), &vars).unwrap_err();
        assert!(err.to_string().contains("Move its ports: to web"));
    }
}
