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

/// The apps you've opened on an engine, by name, whether or not anything of them runs.
pub fn remembered(data_dir: &Path, engine: EngineKind) -> Vec<String> {
    provider(data_dir, engine).remembered()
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
    /// What an agent's request was checked against: every file the project was read from, hashed.
    /// The run reads them again and refuses when any changed, so it runs exactly what was checked.
    #[serde(skip)]
    pub checked: Option<compose::Inputs>,
}

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

fn check(token: &CancellationToken) -> EngineResult<()> {
    if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

fn project_containers<'a>(all: &'a [Container], name: &str) -> Vec<&'a Container> {
    all.iter().filter(|c| c.compose_project.as_deref() == Some(name)).collect()
}

/// This app's container called `name`, if it has one. A container of that name that belongs to
/// something else (another app, or one made by hand) is never replaced; it's a conflict, as it is
/// for `docker compose`.
fn claimed<'a>(existing: &[&'a Container], all: &'a [Container], name: &str) -> EngineResult<Option<&'a Container>> {
    if let Some(c) = existing.iter().find(|c| c.name == name) {
        return Ok(Some(c));
    }
    match all.iter().find(|c| c.name == name) {
        Some(other) => Err(EngineError::InvalidInput(format!(
            "The container name {name} is already in use by container {} ({}). Remove or rename that container, or change this service's container_name.",
            other.id.chars().take(12).collect::<String>(),
            other.compose_project.as_deref().map(|p| format!("app {p}")).unwrap_or_else(|| "not part of an app".into())
        ))),
        None => Ok(None),
    }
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

/// What a service's container gets in its environment: the file's variables, and in a worktree's
/// stack the `QUAYSIDE_PORT_…` ones the file doesn't set. Those are added here rather than when the
/// file is read, so reading a large stack's file stays as quick as any other.
fn environment(project: &Project, service: &Service) -> Vec<crate::engine::EnvVar> {
    let mut env: Vec<crate::engine::EnvVar> = service.environment.iter().map(|(k, v)| crate::engine::EnvVar { key: k.clone(), value: v.clone() }).collect();
    if let Some(stack) = &project.stack {
        let set: HashSet<&str> = service.environment.iter().map(|(k, _)| k.as_str()).collect();
        let vars = crate::stacks::apply::port_vars(&stack.ports).into_iter().filter(|(k, _)| !set.contains(k.as_str()));
        env.extend(vars.map(|(key, value)| crate::engine::EnvVar { key, value }));
    }
    env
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
    let o = &service.options;
    Ok(RunSpec {
        image: project.image(service),
        name: Some(project.container_name(service)),
        ports: service
            .ports
            .iter()
            .map(|p| PortSpec { host_ip: p.host_ip.clone(), host_port: p.host, container_port: p.container, protocol: p.protocol.clone() })
            .collect(),
        env: environment(project, service),
        volumes,
        command: None,
        restart: service.restart.clone(),
        cpus,
        memory_bytes,
        memory_swap_bytes: None,
        pids_limit: None,
        env_from_host: Vec::new(),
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
        extra_hosts: o.extra_hosts.clone(),
        dns: o.dns.clone(),
        dns_search: o.dns_search.clone(),
        dns_options: o.dns_opt.clone(),
        cap_add: o.cap_add.clone(),
        cap_drop: o.cap_drop.clone(),
        init: o.init,
        privileged: o.privileged,
        read_only: o.read_only,
        security_opt: o.security_opt.clone(),
        sysctls: o.sysctls.clone(),
        devices: o.devices.clone(),
        ulimits: o.ulimits.clone(),
        stop_signal: o.stop_signal.clone(),
        stop_timeout: o.stop_timeout,
        shm_size: o.shm_size.clone(),
        domainname: o.domainname.clone(),
        gpus: o.gpus.clone(),
        gpu_driver: o.gpu_driver,
        platform: service.extras.platform.clone(),
        runtime: None,
        tty: false,
        interactive: false,
        pod: None,
        secrets: Vec::new(),
        isolation: o.isolation,
    })
}

/// The names an app's services reach each other by: service names, aliases, host and container
/// names. They skip the proxy new containers get.
pub fn peers(project: &Project) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for s in &project.services {
        names.push(s.name.clone());
        names.extend(s.networks.iter().flat_map(|n| n.aliases.iter().cloned()));
        names.extend(s.hostname.iter().cloned());
        names.extend(s.container_name.iter().cloned());
    }
    names.sort();
    names.dedup();
    names
}

/// The run spec for one of a service's replicas (`n` counts from 1).
fn replica_spec(project: &Project, service: &Service, n: u32) -> EngineResult<RunSpec> {
    let mut spec = run_spec(project, service)?;
    spec.name = Some(project.replica_name(service, n));
    if let Some(l) = spec.labels.iter_mut().find(|l| l.key == compose::LABEL_NUMBER) {
        l.value = n.to_string();
    }
    Ok(spec)
}

/// Mounts the anonymous volumes of `old`, the container a replica replaces, in its new `spec`, as
/// `docker compose up` does unless asked to renew them (`-V`): one at a path the service mounts an
/// anonymous volume at, or `image` (the one it runs now) declares a `VOLUME` at, goes back by name,
/// so the data in it stays with the service. A path the service now mounts a named volume, a
/// folder or memory at keeps that.
pub(crate) fn keep_anonymous_volumes(spec: &mut RunSpec, old: &Value, image: &Value) {
    let clean = |path: &str| match path.trim().trim_end_matches('/') {
        "" => "/".to_string(),
        trimmed => trimmed.to_string(),
    };
    let declared: HashSet<String> =
        image.pointer("/Config/Volumes").and_then(Value::as_object).map(|v| v.keys().map(|k| clean(k)).collect()).unwrap_or_default();
    for m in old.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
        let name = m.get("Name").and_then(Value::as_str).unwrap_or_default();
        let Some(target) = m.get("Destination").and_then(Value::as_str).map(clean) else { continue };
        if m.get("Type").and_then(Value::as_str) != Some("volume") || !crate::engine::origin::is_anonymous(name) {
            continue;
        }
        let in_memory = spec.tmpfs.iter().any(|t| clean(t.split(':').next().unwrap_or(t)) == target);
        match spec.volumes.iter_mut().find(|v| clean(&v.target) == target) {
            Some(v) if v.source.trim().is_empty() => v.source = name.to_string(),
            Some(_) => {}
            None if declared.contains(&target) && !in_memory => {
                spec.volumes.push(VolumeSpec { source: name.to_string(), target, read_only: m.get("RW").and_then(Value::as_bool) == Some(false) });
            }
            None => {}
        }
    }
}

/// A service's secrets and configs as one archive, copied into its container before it starts.
/// (WSL Containers can't bind-mount a single file, so copying works the same on every engine.)
fn file_archive(project: &Project, service: &Service) -> EngineResult<Option<Vec<u8>>> {
    let o = &service.options;
    if o.secrets.is_empty() && o.configs.is_empty() {
        return Ok(None);
    }
    let mut tar = tar::Builder::new(Vec::new());
    for f in o.secrets.iter().chain(&o.configs) {
        let bytes = match (&f.file, &f.content) {
            (_, Some(text)) => text.clone().into_bytes(),
            (Some(file), None) => {
                let path = Path::new(&project.dir).join(file);
                std::fs::read(&path).map_err(|e| EngineError::InvalidInput(format!("{}: can't read {} for {}: {e}", service.name, path.display(), f.name)))?
            }
            (None, None) => continue,
        };
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o444);
        header.set_mtime(0);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, f.target.trim_start_matches('/'), bytes.as_slice()).map_err(|e| EngineError::InvalidInput(format!("{}: {}: {e}", service.name, f.target)))?;
    }
    tar.into_inner().map(Some).map_err(|e| EngineError::InvalidInput(e.to_string()))
}

/// Runs a service's `post_start` or `pre_stop` hooks in its container, in order.
async fn run_hooks(backend: &Backend, container: &str, service: &str, hooks: &[compose::Hook], which: &str, log: Log<'_>) -> EngineResult<()> {
    for hook in hooks {
        let mut args: Vec<String> = vec!["exec".into()];
        if let Some(user) = &hook.user {
            args.extend(["--user".into(), user.clone()]);
        }
        if let Some(dir) = &hook.working_dir {
            args.extend(["--workdir".into(), dir.clone()]);
        }
        if hook.privileged {
            if backend.kind == EngineKind::Wslc {
                return Err(EngineError::Unsupported(format!("{service}: WSL Containers can't run a privileged {which} hook.")));
            }
            args.push("--privileged".into());
        }
        for (k, v) in &hook.environment {
            args.extend(["--env".into(), format!("{k}={v}")]);
        }
        args.push(container.to_string());
        args.extend(hook.command.iter().cloned());
        log(format!("{service} | {which}: {}", hook.command.join(" ")));
        backend.run(args, ACTION_TIMEOUT).await.map_err(|e| match e {
            EngineError::Command { message, detail } => EngineError::Command { message: format!("{service}'s {which} hook failed: {message}"), detail },
            other => other,
        })?;
    }
    Ok(())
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
    let result = stream(backend, backend.args_pull(&image)?, token, &service.name, log).await;
    crate::insights::record_pull(backend.kind, &image, &result);
    result
}

/// Brings the app up: networks and volumes, images, then each service in dependency order.
/// Containers whose settings haven't changed are kept; changed ones are recreated. A stack's port
/// that another program took since it was given moves first (`crate::stacks::settle`).
pub async fn up(backend: &Backend, project: &Project, force_build: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let settled = Box::pin(crate::stacks::settle(backend, project, log)).await?;
    converge(backend, settled.as_ref().unwrap_or(project), None, force_build, token, log).await.map(drop)
}

/// Recreates only these services from their current images (and the sidecars sharing their
/// network), without waiting on what they depend on, as `docker compose up --no-deps` does after a
/// rebuild. A service whose image didn't change keeps its container. Returns the services whose
/// containers were created anew.
pub async fn recreate(backend: &Backend, project: &Project, services: &[String], token: &CancellationToken, log: Log<'_>) -> EngineResult<Vec<String>> {
    converge(backend, project, Some(services), false, token, log).await
}

async fn converge(backend: &Backend, project: &Project, only: Option<&[String]>, force_build: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<Vec<String>> {
    // Refused before anything runs, so the change timeline has nothing to record.
    if let Some(place) = backend.remote() {
        crate::engine::remote::check_project_mounts(&place, project)?;
    }
    // The models the file declares (Compose's models:): who serves them, and the variables and the
    // service that takes (crate::models::compose).
    let (provided, mut models) = match Box::pin(crate::models::compose::prepare(backend, project, log)).await? {
        Some((provided, models)) => (Some(provided), Some(models)),
        None => (None, None),
    };
    let project = provided.as_ref().unwrap_or(project);
    // After the models, so the Ollama service Quayside adds for them is checked too.
    crate::org::allow::check_project(backend, project).await?;
    let run = crate::timeline::Converging::start(backend.kind, project, only);
    let mut report = crate::timeline::Report::default();
    let result = Box::pin(converge_into(backend, project, only, force_build, token, log, &run, &mut report, models.as_mut())).await;
    run.finish(project, only, report, result.as_ref().err());
    result
}

/// `converge`, saying what it does to each service as it goes, for the change timeline.
#[allow(clippy::too_many_arguments)]
async fn converge_into(
    backend: &Backend,
    project: &Project,
    only: Option<&[String]>,
    force_build: bool,
    token: &CancellationToken,
    log: Log<'_>,
    run: &crate::timeline::Converging,
    report: &mut crate::timeline::Report,
    mut models: Option<&mut crate::models::compose::Provision>,
) -> EngineResult<Vec<String>> {
    if only.is_none() {
        for w in &project.warnings {
            log(format!("Note | {w}"));
        }
    }
    ensure_resources(backend, project, log).await?;
    let ordered = compose::order(project)?;
    for service in ordered.iter().filter(|_| only.is_none()) {
        check(token)?;
        ensure_image(backend, project, service, force_build, token, log).await?;
    }

    let all = backend.containers().await?;
    let existing = project_containers(&all, &project.name);
    // New containers get the proxy and certificates Settings > Network asks for, and the app's
    // services reach each other without the proxy.
    let additions = crate::engine::proxy::containers::current().await;
    let folders = crate::engine::proxy::containers::folders_reach(backend);
    let host = crate::engine::proxy::containers::host_name(backend.kind, backend.in_wsl());
    let peers = peers(project);
    if only.is_none()
        && let Some(line) = crate::engine::proxy::containers::describe(&additions)
    {
        log(format!("Note | {line}"));
    }
    // A container sharing another's network has to follow it when that one is created anew, and
    // so does one that depends on it with `restart: true`.
    let mut fresh: HashSet<&str> = HashSet::new();
    for service in &ordered {
        check(token)?;
        let follows = service.network_service().is_some_and(|main| fresh.contains(main)) || service.options.restart_with.iter().any(|d| fresh.contains(d.as_str()));
        if let Some(only) = only {
            if !only.contains(&service.name) && !follows {
                continue;
            }
        } else {
            for dep in &service.depends_on {
                wait_for(backend, project, dep, token, log).await?;
            }
        }
        // A service that uses a model starts once the model is there.
        if !service.extras.models.is_empty()
            && let Some(models) = models.as_deref_mut()
        {
            Box::pin(models.ensure(backend, project, token, log)).await?;
        }
        let replicas = service.options.replicas.unwrap_or(1);
        if replicas > 1 {
            if service.container_name.is_some() {
                return Err(EngineError::InvalidInput(format!("{} sets container_name, so it can't run {replicas} replicas. Remove one or the other.", service.name)));
            }
            if let Some(p) = service.ports.iter().find(|p| p.host.is_some()) {
                return Err(EngineError::InvalidInput(format!(
                    "{} publishes host port {}, which only one of its {replicas} replicas can have. Publish just the container port ({}) instead.",
                    service.name,
                    p.host.unwrap_or_default(),
                    p.container
                )));
            }
        }
        // The image ID is part of the fingerprint, so a rebuilt or newly pulled image recreates the container.
        let image_info = backend.inspect(ObjectType::Image, &project.image(service)).await.unwrap_or(Value::Null);
        let image_id = image_info.get("Id").and_then(Value::as_str).unwrap_or_default().to_string();
        let config = project.config_hash(service);
        let hash = format!("{}-{}", config, image_id.trim_start_matches("sha256:").chars().take(12).collect::<String>());
        let files = file_archive(project, service)?;
        let keep: Vec<String> = (1..=replicas).map(|n| project.replica_name(service, n)).collect();
        let had = existing.iter().filter(|c| c.compose_service.as_deref() == Some(service.name.as_str())).count();
        if only.is_none() && had > 0 && had != replicas as usize {
            report.scaled(&service.name, had, replicas as usize);
        }
        for (n, name) in (1..=replicas).zip(&keep) {
            check(token)?;
            let label = if replicas > 1 { format!("{}-{n}", service.name) } else { service.name.clone() };
            let current = claimed(&existing, &all, name)?;
            // The container a replica replaces, whose anonymous volumes the new one keeps.
            let mut replaced: Option<Value> = None;
            if let Some(c) = current {
                let info = backend.inspect(ObjectType::Container, &c.id).await.ok();
                let old_hash = info.as_ref().and_then(|i| self::label(i, LABEL_CONFIG_HASH));
                let same = old_hash.as_deref() == Some(hash.as_str());
                if same && !follows {
                    if c.state != ContainerState::Running {
                        backend.container_action(&c.id, crate::engine::ContainerAction::Start).await?;
                        run_hooks(backend, &c.id, &service.name, &service.options.post_start, "post_start", log).await?;
                        log(format!("{label} | started"));
                        report.started(&service.name, name);
                    } else {
                        log(format!("{label} | running, unchanged"));
                        report.kept();
                    }
                    continue;
                }
                let why = if !same { "settings changed" } else if service.network_service().is_some_and(|m| fresh.contains(m)) { "its network's container was recreated" } else { "a service it restarts with was recreated" };
                log(format!("{label} | {why}, recreating"));
                let old_image = info.as_ref().and_then(|i| i.get("Image")).and_then(Value::as_str).unwrap_or_default();
                let digest = |s: &str| {
                    let hex = s.trim_start_matches("sha256:");
                    hex.len() >= 12 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                };
                let moved = digest(old_image) && digest(&image_id) && !crate::timeline::same_id(old_image, &image_id);
                let settings_same = old_hash.as_deref().and_then(|h| h.rsplit_once('-')).map(|(c, _)| c) == Some(config.as_str());
                let reason = match (same, moved, settings_same) {
                    (false, true, true) => "its image changed",
                    (false, true, false) => "its settings and image changed",
                    (false, _, _) => "its settings changed",
                    _ => why,
                };
                if moved {
                    report.image(crate::timeline::ImageChange {
                        app: Some(project.name.clone()),
                        service: Some(service.name.clone()),
                        container: Some(name.clone()),
                        reference: project.image(service),
                        from: old_image.to_string(),
                        to: image_id.clone(),
                    });
                }
                report.recreated(&service.name, name, reason);
                stop_hooks(backend, Some(project), c, log).await;
                run.replacing(&c.id, &c.name);
                // Inside Apply Changes, the data it mounts gets a save point first (crate::savepoints).
                // Its stop is this run's, and so is the removal after it, however long the copy took.
                let saved = crate::savepoints::before_recreate(backend, info.as_ref(), &c.id, token).await;
                if !saved.is_empty() {
                    for line in saved.lines() {
                        log(format!("{label} | {line}"));
                    }
                    run.replacing(&c.id, &c.name);
                }
                backend.remove(ObjectType::Container, &c.id, true).await?;
                replaced = info;
            } else {
                report.created(&service.name, name);
            }
            fresh.insert(service.name.as_str());
            let mut spec = replica_spec(project, service, n)?;
            if let Some(old) = &replaced {
                keep_anonymous_volumes(&mut spec, old, &image_info);
            }
            if let Some(l) = spec.labels.iter_mut().find(|l| l.key == LABEL_CONFIG_HASH) {
                l.value = hash.clone();
            }
            if let Some((_, note)) = spec.restart.as_deref().filter(|_| backend.kind == EngineKind::Wslc).and_then(crate::engine::restart_fallback_here) {
                log(format!("{label} | {note}"));
            }
            crate::engine::proxy::containers::add_to_spec_with(&mut spec, &additions, folders, host, &peers);
            let id = start_container(backend, &spec, files.as_deref()).await.map_err(|e| match e {
                EngineError::Command { message, detail } => EngineError::Command { message: format!("Starting {label} failed: {message}"), detail },
                other => other,
            })?;
            run.created(&id, name, &service.name, &project.image(service));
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
            run_hooks(backend, &id, &service.name, &service.options.post_start, "post_start", log).await?;
            log(format!("{label} | started"));
        }
        // Replicas past the count, from a larger `scale` before.
        for c in existing.iter().filter(|c| c.compose_service.as_deref() == Some(service.name.as_str()) && !keep.contains(&c.name)) {
            stop_hooks(backend, Some(project), c, log).await;
            run.replacing(&c.id, &c.name);
            backend.remove(ObjectType::Container, &c.id, true).await?;
            report.removed(&service.name, &c.name, &format!("scaled to {replicas}"));
            log(format!("{} | removed {}, scaled to {replicas}", service.name, c.name));
        }
    }
    let known: HashSet<&str> = project.services.iter().map(|s| s.name.as_str()).collect();
    for orphan in existing.iter().filter(|c| only.is_none() && c.compose_service.as_deref().is_some_and(|s| !known.contains(s))) {
        log(format!("Note | {} isn't in the compose file anymore. Remove the app to clean it up.", orphan.name));
    }
    Ok(ordered.iter().filter(|s| fresh.contains(s.name.as_str())).map(|s| s.name.clone()).collect())
}

/// Builds or pulls a service's image as its `pull_policy` asks (`missing` when it doesn't say).
async fn ensure_image(backend: &Backend, project: &Project, service: &Service, force_build: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let image = project.image(service);
    let policy = service.options.pull_policy.as_deref().unwrap_or("missing");
    if service.build.is_some() && (force_build || policy == "build" || !image_exists(backend, &image).await) {
        return build_service(backend, project, service, token, log).await;
    }
    match policy {
        "always" => pull_service(backend, project, service, token, log).await,
        "never" if !image_exists(backend, &image).await => {
            Err(EngineError::InvalidInput(format!("{}'s pull_policy is never, and {image} isn't on this engine. Pull or build it first.", service.name)))
        }
        _ if !image_exists(backend, &image).await => pull_service(backend, project, service, token, log).await,
        _ => Ok(()),
    }
}

/// Creates and starts a container. With secrets or configs, it's created first so they can be
/// copied in before it starts.
async fn start_container(backend: &Backend, spec: &RunSpec, files: Option<&[u8]>) -> EngineResult<String> {
    let Some(files) = files else { return backend.run_container(spec).await };
    let id = backend.run(backend.args_spec(spec, false)?, ACTION_TIMEOUT).await?.lines().last().unwrap_or_default().trim().to_string();
    let started = async {
        backend.copy_archive(&id, files.to_vec()).await?;
        backend.container_action(&id, crate::engine::ContainerAction::Start).await
    }
    .await;
    if let Err(e) = started {
        let _ = backend.remove(ObjectType::Container, &id, true).await;
        return Err(e);
    }
    Ok(id)
}

/// Runs a running container's `pre_stop` hooks. A failing hook is logged and doesn't keep the
/// container from stopping.
async fn stop_hooks(backend: &Backend, project: Option<&Project>, c: &Container, log: Log<'_>) {
    let Some(service) = project.zip(c.compose_service.as_deref()).and_then(|(p, s)| p.service(s)) else { return };
    if c.state != ContainerState::Running || service.options.pre_stop.is_empty() {
        return;
    }
    if let Err(e) = run_hooks(backend, &c.id, &service.name, &service.options.pre_stop, "pre_stop", log).await {
        log(format!("{} | {e}", service.name));
    }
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

/// Stops and removes the app's containers and networks; volumes too when asked, named ones and the
/// anonymous ones its containers made, as `docker compose down -v` does. Without its compose file,
/// a stack's networks and volumes come from what Quayside recorded about it.
pub async fn down(backend: &Backend, name: &str, project: Option<&Project>, remove_volumes: bool, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let all = backend.containers().await?;
    for c in project_containers(&all, name) {
        check(token)?;
        stop_hooks(backend, project, c, log).await;
        if remove_volumes {
            backend.remove_with_volumes(&c.id).await?;
        } else {
            backend.remove(ObjectType::Container, &c.id, true).await?;
        }
        log(format!("{} | removed", c.compose_service.as_deref().unwrap_or(&c.name)));
    }
    let recorded = if project.is_none() { crate::stacks::leftovers(backend.kind, name) } else { None };
    let networks: Vec<String> = match (project, &recorded) {
        (Some(p), _) => p.networks.iter().filter(|n| !n.external).map(|n| n.name.clone()).collect(),
        (None, Some((networks, _))) => networks.clone(),
        (None, None) => vec![format!("{name}_default")],
    };
    let existing: HashSet<String> = backend.networks().await?.into_iter().map(|n| n.name).collect();
    for net in networks.into_iter().filter(|n| existing.contains(n)) {
        backend.remove(ObjectType::Network, &net, false).await?;
        log(format!("Network {net} | removed"));
    }
    if remove_volumes {
        let names: Vec<String> = match (project, &recorded) {
            (Some(p), _) => p.volumes.iter().filter(|v| !v.external).map(|v| v.name.clone()).collect(),
            (None, Some((_, volumes))) => volumes.clone(),
            (None, None) => Vec::new(),
        };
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
        if verb != crate::engine::ContainerAction::Start {
            stop_hooks(backend, project, c, log).await;
        }
        backend.container_action(&c.id, verb).await?;
        if verb != crate::engine::ContainerAction::Stop
            && let Some(service) = project.zip(c.compose_service.as_deref()).and_then(|(p, s)| p.service(s))
        {
            run_hooks(backend, &c.id, &service.name, &service.options.post_start, "post_start", log).await?;
        }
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

/// Runs an app action end to end, reading the compose file when the action needs it. An agent's
/// request (`AppOp::checked`) is refused when any file the project is read from changed since it
/// was checked: a different file would run something the user wasn't shown.
pub async fn run(backend: &Backend, op: &AppOp, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let project = match (op.file.as_deref(), &op.checked) {
        (Some(f), Some(checked)) => {
            let (project, now) = compose::recorded(|| compose::load(Path::new(f)));
            if let Some(changed) = checked.changed(&now) {
                return Err(EngineError::InvalidInput(format!(
                    "{} changed after {} was checked, so Quayside didn't run it. Ask again to see what it does now.",
                    changed.display(),
                    op.name
                )));
            }
            Some(project).transpose()
        }
        (file, _) => file.map(|f| compose::load(Path::new(f))).transpose(),
    };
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

    /// An agent's start runs exactly the files it was checked against: the compose file, an env
    /// file it names, `.env`, and an override file made since, each refused when it changed.
    #[tokio::test]
    async fn an_agents_start_refuses_files_changed_since_the_check() {
        let dir = std::env::temp_dir().join(format!("quayside-checked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("compose.yaml");
        let checked_text = "name: probe\nservices:\n  web:\n    image: nginx\n    env_file: [app.env]\n";
        std::fs::write(&file, checked_text).unwrap();
        std::fs::write(dir.join("app.env"), "MODE=dev\n").unwrap();
        std::fs::write(dir.join(".env"), "TAG=1\n").unwrap();
        let (project, checked) = compose::recorded(|| compose::load(&file));
        assert!(project.is_ok(), "{project:?}");
        let read: Vec<&Path> = checked.files().collect();
        assert!(read.contains(&dir.join("app.env").as_path()) && read.contains(&dir.join(".env").as_path()), "{read:?}");
        assert!(read.contains(&dir.join("compose.override.yaml").as_path()), "an override looked for and missing counts: {read:?}");

        let backend = Backend { kind: EngineKind::Wslc, exe: dir.join("quayside-no-such-engine.exe"), prefix: Vec::new() };
        let op = AppOp {
            action: AppAction::Up,
            name: "probe".into(),
            file: Some(file.to_string_lossy().into_owned()),
            remove_volumes: false,
            checked: Some(checked),
        };
        let start = || async { run(&backend, &op, &CancellationToken::new(), &mut |_| {}).await.unwrap_err().to_string() };
        let unchanged = start().await;
        assert!(!unchanged.contains("changed after"), "unchanged, it goes on to the engine, which isn't there: {unchanged}");

        let changed = [
            ("compose.yaml", "name: probe\nservices:\n  web:\n    image: nginx\n    privileged: true\n    volumes: [\"/:/host\"]\n"),
            ("app.env", "MODE=prod\n"),
            (".env", "TAG=2\n"),
            ("compose.override.yaml", "services:\n  web:\n    privileged: true\n"),
        ];
        for (name, text) in changed {
            let path = dir.join(name);
            let before = std::fs::read_to_string(&path).ok();
            std::fs::write(&path, text).unwrap();
            let refused = start().await;
            assert!(refused.contains(&format!("{name} changed after probe was checked, so Quayside didn't run it")), "{name}: {refused}");
            match before {
                Some(before) => std::fs::write(&path, before).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
        }
        assert!(!start().await.contains("changed after"), "put back, it runs again");
        let _ = std::fs::remove_dir_all(&dir);
    }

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
    fn a_recreated_replica_keeps_its_anonymous_volumes_as_compose_up_does() {
        let vars = Default::default();
        let p = compose::parse(
            "name: shop\nservices:\n  db:\n    image: postgres:17-alpine\n    volumes: [\"/scratch\", \"logs:/var/log\", \"./conf:/etc/app\"]\n    tmpfs: [\"/run/cache\"]\nvolumes:\n  logs: {}\n",
            Path::new(r"C:\shop\compose.yaml"),
            Path::new(r"C:\shop"),
            &vars,
        )
        .unwrap();
        let anonymous = |n: u8| format!("{n:x}").repeat(64);
        let mount = |kind: &str, name: &str, target: &str| serde_json::json!({ "Type": kind, "Name": name, "Destination": target, "RW": true });
        let old = serde_json::json!({ "Mounts": [
            mount("volume", &anonymous(1), "/scratch"),
            mount("volume", &anonymous(2), "/var/lib/postgresql/data/"),
            mount("volume", &anonymous(3), "/var/log"),
            mount("volume", &anonymous(4), "/etc/app"),
            mount("volume", &anonymous(5), "/run/cache"),
            mount("volume", &anonymous(6), "/gone"),
            mount("volume", "shop_logs", "/old-logs"),
        ] });
        // The image declares its data folder, the memory mount's path, and one the old container had.
        let image = serde_json::json!({ "Config": { "Volumes": { "/var/lib/postgresql/data": {}, "/run/cache": {} } } });
        let mut spec = replica_spec(&p, &p.services[0], 1).unwrap();
        keep_anonymous_volumes(&mut spec, &old, &image);
        let at = |target: &str| spec.volumes.iter().find(|v| v.target == target).map(|v| v.source.clone());
        assert_eq!(at("/scratch"), Some(anonymous(1)), "the service's anonymous volume, by name");
        assert_eq!(at("/var/lib/postgresql/data"), Some(anonymous(2)), "the image's, by name");
        assert_eq!(at("/var/log").as_deref(), Some("shop_logs"), "the named volume the file says");
        assert!(at("/etc/app").is_some_and(|s| !crate::engine::origin::is_anonymous(&s)), "the folder the file says");
        assert_eq!((at("/run/cache"), at("/gone")), (None, None), "memory where the file says, and nothing where nothing declares one now");
        assert_eq!((spec.volumes.len(), spec.tmpfs.clone()), (4, vec!["/run/cache".to_string()]));
        // A replica made for the first time has nothing to keep.
        let fresh = replica_spec(&p, &p.services[0], 1).unwrap();
        assert_eq!(fresh.volumes.iter().find(|v| v.target == "/scratch").map(|v| v.source.as_str()), Some(""));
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

    #[test]
    fn options_reach_each_engine_or_are_refused() {
        let vars = [("DB_PASSWORD".to_string(), "s3cret".to_string())].into();
        let p = compose::parse(
            "name: shop\nservices:\n  api:\n    image: shop/api\n    extra_hosts: [\"db.local:10.0.0.5\", \"me=host-gateway\"]\n    cap_add: [NET_ADMIN]\n    ulimits: { nofile: { soft: 1024, hard: 2048 } }\n    stop_grace_period: 1m\n    secrets: [db]\n    configs: [{ source: site, target: /etc/site.conf }]\n    scale: 2\nsecrets:\n  db: { environment: DB_PASSWORD }\nconfigs:\n  site: { content: \"port=80\" }\n",
            Path::new(r"C:\shop\compose.yaml"),
            Path::new(r"C:\shop"),
            &vars,
        )
        .unwrap();
        let api = &p.services[0];
        let spec = replica_spec(&p, api, 2).unwrap();
        assert_eq!(spec.name.as_deref(), Some("shop-api-2"));
        assert!(spec.labels.iter().any(|l| l.key == compose::LABEL_NUMBER && l.value == "2"));
        assert_eq!(spec.stop_timeout, Some(60));

        let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = docker.args_run(&spec).unwrap();
        for pair in [["--add-host", "db.local:10.0.0.5"], ["--add-host", "me:host-gateway"], ["--cap-add", "NET_ADMIN"], ["--ulimit", "nofile=1024:2048"], ["--stop-timeout", "60"]] {
            assert!(args.windows(2).any(|w| w == pair), "{pair:?} in {args:?}");
        }
        // WSL Containers has no --add-host: the hosts ride along in a label instead.
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let args = wslc.args_run(&spec).unwrap();
        assert!(!args.iter().any(|a| a == "--add-host"));
        assert!(args.iter().any(|a| a.starts_with(&format!("{}=", crate::engine::hosts::LABEL_HOSTS))));
        let privileged = RunSpec { privileged: true, ..spec.clone() };
        assert!(matches!(wslc.args_run(&privileged), Err(EngineError::Unsupported(_))));
        assert!(docker.args_run(&privileged).unwrap().iter().any(|a| a == "--privileged"));

        // Secrets and configs travel as one read-only archive, copied in before the container starts.
        let tar = file_archive(&p, api).unwrap().unwrap();
        let mut archive = tar::Archive::new(tar.as_slice());
        let files: Vec<(String, u32, String)> = archive
            .entries()
            .unwrap()
            .map(|e| {
                let mut e = e.unwrap();
                let mut body = String::new();
                std::io::Read::read_to_string(&mut e, &mut body).unwrap();
                (e.path().unwrap().to_string_lossy().into_owned(), e.header().mode().unwrap(), body)
            })
            .collect();
        assert_eq!(files, [("run/secrets/db".to_string(), 0o444, "s3cret".to_string()), ("etc/site.conf".to_string(), 0o444, "port=80".to_string())]);
    }

    #[test]
    fn a_name_held_outside_the_app_is_a_conflict_not_a_recreate() {
        let container = |id: &str, name: &str, project: Option<&str>| Container {
            id: id.into(),
            name: name.into(),
            image: "postgres".into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: project.map(str::to_string),
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        };
        let all = [container("aaa", "db", Some("blog")), container("bbb", "shop-db-1", None), container("ccc", "shop-api-1", Some("shop"))];
        let existing = project_containers(&all, "shop");
        assert_eq!(claimed(&existing, &all, "shop-api-1").unwrap().map(|c| c.id.as_str()), Some("ccc"));
        assert!(claimed(&existing, &all, "shop-web-1").unwrap().is_none());
        let err = claimed(&existing, &all, "db").unwrap_err().to_string();
        assert!(err.contains("already in use by container aaa") && err.contains("app blog"), "{err}");
        assert!(claimed(&existing, &all, "shop-db-1").unwrap_err().to_string().contains("not part of an app"));
    }
}
