//! Moving apps, containers, volumes and images from one engine to another: from Docker Desktop's
//! engine to WSL Containers, Docker Engine in WSL or Podman, or between any two of them.
//!
//! The source keeps everything; what moves is only stopped there, so starting it again undoes the
//! move. Images stream from the source's `save` into the target's `load`. Volumes stream as a tar
//! between a short-lived helper on each side. Compose apps start on the target from their compose
//! file, and standalone containers are recreated from their `inspect` settings.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Stdio,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use crate::{
    apps::{self, AppAction},
    engine::{
        self, Backend, ContainerAction, EnvVar, HealthSpec, ObjectType, PortSpec, RunSpec, VolumeSpec, cli, compose,
        error::{EngineError, EngineResult},
        model::{ContainerState, EngineKind, EngineState},
        parse::image_key,
        volumes::is_helper,
        windows_path,
    },
    mounts::{self, SourceKind},
    state::AppState,
};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanApp {
    pub name: String,
    pub file: Option<String>,
    pub services: Vec<String>,
    pub running: bool,
    pub volumes: Vec<String>,
    pub images: Vec<String>,
    /// Why this app can't move, if it can't.
    pub skip: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanContainer {
    pub name: String,
    pub image: String,
    pub running: bool,
    pub volumes: Vec<String>,
    pub skip: Option<String>,
    /// What each engine does with its settings, as Move recreates it (`portability::container`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portability: Option<crate::portability::Report>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanVolume {
    pub name: String,
    pub used_by: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanImage {
    pub reference: String,
    pub size_bytes: Option<u64>,
    pub used_by: Vec<String>,
}

/// Everything on an engine that can move, grouped the way people think about it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MovePlan {
    pub source: EngineKind,
    pub apps: Vec<PlanApp>,
    pub containers: Vec<PlanContainer>,
    pub volumes: Vec<PlanVolume>,
    pub images: Vec<PlanImage>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MoveRequest {
    pub source: EngineKind,
    pub target: EngineKind,
    /// The remote engine the move reads from, by id, when the source is on another computer.
    #[serde(default)]
    pub source_remote: Option<String>,
    /// The remote engine the move goes to, by id, when the target is on another computer.
    #[serde(default)]
    pub target_remote: Option<String>,
    #[serde(default)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub containers: Vec<String>,
    #[serde(default)]
    pub volumes: Vec<String>,
    #[serde(default)]
    pub images: Vec<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Image,
    Volume,
    App,
    Container,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Pending,
    Running,
    Done,
    Skipped,
    Failed,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoveItem {
    pub kind: ItemKind,
    pub name: String,
    pub status: ItemStatus,
    pub detail: Option<String>,
}

/// The whole move so far, sent after every change.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoveProgress {
    pub items: Vec<MoveItem>,
    /// The latest line of output from whatever is running.
    pub line: Option<String>,
}

/// Docker's spelling of an image name: `docker.io/library/redis:8` is `redis:8`.
fn display_image(reference: &str) -> String {
    let r = reference.strip_prefix("docker.io/").unwrap_or(reference);
    r.strip_prefix("library/").unwrap_or(r).to_string()
}

/// Groups what's on an engine into apps, standalone containers, volumes and images.
/// `volumes_of` maps a container name to the named volumes it mounts.
pub fn plan_from(
    source: EngineKind,
    containers: &[engine::model::Container],
    volumes_of: &BTreeMap<String, Vec<String>>,
    images: &[engine::model::Image],
    volumes: &[engine::model::Volume],
    file_exists: impl Fn(&str) -> bool,
) -> MovePlan {
    let containers: Vec<_> = containers.iter().filter(|c| !is_helper(&c.name)).collect();
    let mut apps: BTreeMap<String, PlanApp> = BTreeMap::new();
    let mut standalone = Vec::new();
    for c in &containers {
        let mounted = volumes_of.get(&c.name).cloned().unwrap_or_default();
        let running = c.state == ContainerState::Running;
        match &c.compose_project {
            Some(project) => {
                let app = apps.entry(project.clone()).or_insert_with(|| PlanApp {
                    name: project.clone(),
                    file: c.compose_file.as_deref().and_then(|f| crate::engine::parse::compose_files(f).into_iter().next()),
                    services: Vec::new(),
                    running: false,
                    volumes: Vec::new(),
                    images: Vec::new(),
                    skip: None,
                });
                app.services.push(c.compose_service.clone().unwrap_or_else(|| c.name.clone()));
                app.running |= running;
                app.volumes.extend(mounted);
                app.images.push(display_image(&c.image));
            }
            None => standalone.push(PlanContainer {
                name: c.name.clone(),
                image: display_image(&c.image),
                running,
                volumes: mounted,
                skip: None,
                portability: None,
            }),
        }
    }
    for app in apps.values_mut() {
        for list in [&mut app.services, &mut app.volumes, &mut app.images] {
            list.sort();
            list.dedup();
        }
        app.skip = match &app.file {
            None => Some("Its containers don't say which compose file started them, so Quayside can't start it on another engine.".into()),
            Some(f) if !file_exists(f) => Some(format!("Its compose file, {f}, isn't on this computer, so Quayside can't start it on another engine.")),
            Some(_) => None,
        };
    }
    for c in &mut standalone {
        if c.name.is_empty() {
            c.skip = Some("It has no name to recreate it under.".into());
        }
    }

    let users = |volume: &str| -> Vec<String> {
        let mut by: Vec<String> = volumes_of.iter().filter(|(_, v)| v.iter().any(|n| n == volume)).map(|(c, _)| c.clone()).collect();
        by.sort();
        by
    };
    let image_users = |reference: &str| -> Vec<String> {
        let key = image_key(reference);
        let mut by: Vec<String> = containers.iter().filter(|c| image_key(&c.image) == key).map(|c| c.name.clone()).collect();
        by.sort();
        by
    };
    let mut plan_images: Vec<PlanImage> = images
        .iter()
        .filter_map(|i| {
            let repo = i.repository.as_deref().filter(|r| *r != "<none>")?;
            let tag = i.tag.as_deref().filter(|t| *t != "<none>").unwrap_or("latest");
            let reference = display_image(&format!("{repo}:{tag}"));
            Some(PlanImage { used_by: image_users(&reference), reference, size_bytes: i.size_bytes })
        })
        .collect();
    plan_images.sort_by(|a, b| a.reference.cmp(&b.reference));
    plan_images.dedup_by(|a, b| a.reference == b.reference);

    MovePlan {
        source,
        apps: apps.into_values().collect(),
        containers: standalone,
        // Anonymous volumes have no name to move under; a moved container gets a fresh one.
        volumes: volumes.iter().filter(|v| !is_anonymous(&v.name)).map(|v| PlanVolume { name: v.name.clone(), used_by: users(&v.name) }).collect(),
        images: plan_images,
    }
}

fn is_anonymous(name: &str) -> bool {
    name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// The named volumes each container mounts, and each container's details, from one `inspect` of
/// every container.
async fn volumes_by_container(backend: &Backend) -> EngineResult<(BTreeMap<String, Vec<String>>, Vec<Value>)> {
    let containers = backend.containers().await?;
    let ids: Vec<String> = containers.iter().filter(|c| !is_helper(&c.name)).map(|c| c.id.clone()).collect();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if ids.is_empty() {
        return Ok((out, Vec::new()));
    }
    let mut args = inspect_args(backend.kind, "container");
    args.extend(ids);
    let json = backend.run(args, engine::QUERY_TIMEOUT).await?;
    for m in mounts::from_inspect(&json) {
        if let (SourceKind::Volume, Some(volume), Some(container)) = (m.kind, m.source, m.user.container) {
            out.entry(container).or_default().push(volume);
        }
    }
    let details = match serde_json::from_str::<Value>(json.trim()) {
        Ok(Value::Array(items)) => items,
        Ok(one) => vec![one],
        Err(_) => Vec::new(),
    };
    Ok((out, details))
}

fn inspect_args(kind: EngineKind, object: &str) -> Vec<String> {
    if kind == EngineKind::Podman { vec![object.into(), "inspect".into()] } else { vec!["inspect".into(), "--type".into(), object.into()] }
}

pub async fn plan(backend: &Backend) -> EngineResult<MovePlan> {
    let (containers, images, volumes, (volumes_of, details)) =
        tokio::try_join!(backend.containers(), backend.images(), backend.volumes(), volumes_by_container(backend))?;
    let mut plan = plan_from(backend.kind, &containers, &volumes_of, &images, &volumes, |f| Path::new(f).is_file());
    // What each engine would do with a container's settings, from the inspect just read, remote
    // engines included.
    let ctx = crate::portability::Context::everywhere(&[]);
    for c in plan.containers.iter_mut().filter(|c| c.skip.is_none()) {
        let named = |d: &&Value| d.get("Name").and_then(Value::as_str).map(|n| n.trim_start_matches('/')) == Some(c.name.as_str());
        if let Some(detail) = details.iter().find(named) {
            c.portability = Some(crate::portability::container(detail, &ctx, true));
        }
    }
    Ok(plan)
}

/// The engine, if it's ready and runs commands. An engine that answers detection but fails the
/// listing is remembered as not responding, as when activating it.
async fn ready(kind: EngineKind, state: Option<&AppState>) -> EngineResult<Backend> {
    let detection = engine::detect(kind).await;
    let not_ready = |detail: String| EngineError::NotReady { engine: kind.display_name().into(), detail };
    if !matches!(detection.state, EngineState::Ready { .. }) {
        return Err(not_ready(detection.state.summary()));
    }
    let backend = detection.backend().ok_or_else(|| not_ready("Not installed.".into()))?;
    if let Err(e) = backend.containers().await {
        if let Some(state) = state {
            state.set_failure(kind, Some(crate::commands::failure_of(e.to_string()).await));
        }
        return Err(not_ready(e.to_string()));
    }
    if let Some(state) = state {
        state.set_failure(kind, None);
    }
    backend.keep_alive();
    Ok(backend)
}

/// An engine a move reads from or writes to: its backend, and the remote engine whose endpoint the
/// move opened for it, which closes again when the move is done unless that engine is in use.
struct Reached {
    backend: Backend,
    opened: Option<String>,
}

impl Reached {
    fn close(&self, state: Option<&AppState>) {
        let Some(id) = &self.opened else { return };
        let in_use = state.and_then(AppState::active_backend).and_then(|b| b.remote()).is_some_and(|r| r.id == *id);
        if !in_use {
            engine::remote::forward::stop(id);
            engine::remote::unplace(id);
        }
    }
}

/// An engine of `kind` on this computer, or the remote engine `remote` of that kind.
async fn reach(kind: EngineKind, remote: Option<&str>, state: Option<&AppState>) -> EngineResult<Reached> {
    let Some(id) = remote else { return ready(kind, state).await.map(|backend| Reached { backend, opened: None }) };
    let engine = engine::remote::get(id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
    if engine.kind.engine() != kind {
        return Err(EngineError::InvalidInput(format!("{} runs {}, not {}.", engine.name, engine.kind.display_name(), kind.display_name())));
    }
    // The engine in use has its endpoint open already.
    if let Some(active) = state.and_then(AppState::active_backend).filter(|b| b.remote().is_some_and(|r| r.id == engine.id)) {
        return Ok(Reached { backend: active, opened: None });
    }
    let data = state.map(AppState::data_dir).unwrap_or_else(engine::remote::data_dir);
    let backend = engine::remote::commands::backend(&engine, &data).await?;
    let reached = Reached { backend, opened: Some(engine.id.clone()) };
    if let Err(e) = reached.backend.containers().await {
        reached.close(state);
        return Err(EngineError::NotReady { engine: engine.name.clone(), detail: e.to_string() });
    }
    Ok(reached)
}

/// An engine's name in what Move says: a remote engine goes by its own.
fn named(backend: &Backend) -> String {
    backend.remote().map_or_else(|| backend.kind.display_name().to_string(), |r| r.name)
}

/// Collects a child's stderr without blocking its other pipes.
async fn read_all(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let mut text = String::new();
    if let Some(mut pipe) = pipe {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes).await;
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    text
}

/// Runs `from` with its stdout fed into `to`'s stdin, as `from | to` would.
pub(crate) async fn pipe(from: &Backend, from_args: Vec<String>, to: &Backend, to_args: Vec<String>, token: &CancellationToken) -> EngineResult<()> {
    let from_argv = from.argv(from_args);
    let to_argv = to.argv(to_args);
    let started = crate::telemetry::start();
    let mut producer = cli::command(&from.exe, &from_argv).spawn()?;
    let mut consumer = cli::command(&to.exe, &to_argv).stdin(Stdio::piped()).spawn()?;
    let (mut out, mut input) = (producer.stdout.take(), consumer.stdin.take());
    let (producer_err, consumer_err) = (producer.stderr.take(), consumer.stderr.take());
    let consumer_out = consumer.stdout.take();
    let work = async {
        let copy = async {
            if let (Some(out), Some(input)) = (out.as_mut(), input.as_mut()) {
                tokio::io::copy(out, input).await?;
            }
            drop(input.take());
            Ok::<(), std::io::Error>(())
        };
        let (copied, from_err, to_err, _) = tokio::join!(copy, read_all(producer_err), read_all(consumer_err), read_all(consumer_out));
        let (from_status, to_status) = (producer.wait().await?, consumer.wait().await?);
        if !from_status.success() {
            return Err(cli::command_error(&from_err, ""));
        }
        if !to_status.success() {
            return Err(cli::command_error(&to_err, ""));
        }
        copied?;
        Ok(())
    };
    let result = tokio::select! {
        r = work => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    let kind = crate::telemetry::CallKind::Stream;
    crate::telemetry::process(kind, &from.exe, &from_argv, started, result.as_ref().map(|_| Some(0)));
    result
}

/// The name an image gets on the target. Podman files images that name no registry under
/// `localhost/`; other engines name them without it.
pub fn target_reference(source: EngineKind, target: EngineKind, reference: &str) -> String {
    match reference.strip_prefix("localhost/") {
        Some(rest) if source == EngineKind::Podman && target != EngineKind::Podman => rest.to_string(),
        _ => reference.to_string(),
    }
}

async fn move_image(source: &Backend, target: &Backend, reference: &str, token: &CancellationToken) -> EngineResult<()> {
    load_image(source, target, reference, token).await?;
    let renamed = target_reference(source.kind, target.kind, reference);
    if renamed != reference {
        target.tag_image(reference, &renamed).await?;
        target.untag(reference).await?;
    }
    Ok(())
}

async fn load_image(source: &Backend, target: &Backend, reference: &str, token: &CancellationToken) -> EngineResult<()> {
    let reference = cli::operand(reference, "image")?;
    if target.kind != EngineKind::Wslc {
        return pipe(source, vec!["save".into(), reference], target, vec!["load".into()], token).await;
    }
    // WSL Containers loads from a file, so the archive goes through one.
    let file = std::env::temp_dir().join(format!("quayside-move-{}-{}.tar", std::process::id(), engine::build::now_ms()));
    let result = async {
        let mut child = cli::command(&source.exe, &source.argv(vec!["save".into(), reference.clone()])).spawn()?;
        let mut out = tokio::fs::File::create(&file).await?;
        let mut stdout = child.stdout.take().ok_or_else(|| EngineError::Io("No output from save.".into()))?;
        let (copied, err) = tokio::join!(tokio::io::copy(&mut stdout, &mut out), read_all(child.stderr.take()));
        let status = tokio::select! {
            s = child.wait() => s?,
            () = token.cancelled() => return Err(EngineError::Cancelled),
        };
        if !status.success() {
            return Err(cli::command_error(&err, ""));
        }
        copied?;
        drop(out);
        target.run(vec!["load".into(), "--input".into(), file.display().to_string()], engine::ACTION_TIMEOUT * 5).await.map(drop)
    }
    .await;
    let _ = std::fs::remove_file(&file);
    result
}

async fn move_volume(source: &Backend, target: &Backend, name: &str, token: &CancellationToken) -> EngineResult<()> {
    let name = cli::operand(name, "volume")?;
    target.create_volume(&name).await?;
    let result = async {
        let (from_image, to_image) = tokio::try_join!(source.helper_image(), target.helper_image())?;
        let from_args = vec!["run".into(), "--rm".into(), "--volume".into(), format!("{name}:/volume:ro"), from_image, "tar".into(), "-cf".into(), "-".into(), "-C".into(), "/volume".into(), ".".into()];
        let to_args =
            vec!["run".into(), "--rm".into(), "--interactive".into(), "--volume".into(), format!("{name}:/volume"), to_image, "tar".into(), "-xf".into(), "-".into(), "-C".into(), "/volume".into()];
        pipe(source, from_args, target, to_args, token).await
    }
    .await;
    // A half-filled volume would pass for a moved one next time, so the one this made goes.
    if result.is_err() {
        let _ = target.remove(ObjectType::Volume, &name, true).await;
    }
    result
}

/// The volumes in `needed` that didn't move, so what mounts them shouldn't start on the target.
fn unmoved(needed: &[String], failed: &BTreeSet<String>) -> Vec<String> {
    needed.iter().filter(|v| failed.contains(*v)).cloned().collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Networks every engine creates for itself, which a moved container shouldn't ask for by name.
fn builtin_network(name: &str) -> bool {
    matches!(name, "bridge" | "default" | "podman" | "host" | "none") || name.starts_with("container:")
}

/// `30000000000` nanoseconds → `30s`.
fn seconds(v: &Value) -> Option<String> {
    v.as_u64().filter(|n| *n > 0).map(|n| format!("{}s", n.div_ceil(1_000_000_000)))
}

/// The settings a container was created with, from its `inspect`, as a spec for another engine.
/// Values the image already provides (its environment, command, user, working directory, labels
/// and health check) are left out, so the copy keeps following the image's defaults.
pub fn spec_from_inspect(container: &Value, image: &Value) -> RunSpec {
    let config = &container["Config"];
    let host = &container["HostConfig"];
    let image_config = &image["Config"];

    let image_env: BTreeSet<String> = strings(&image_config["Env"]).into_iter().collect();
    let env = strings(&config["Env"])
        .into_iter()
        .filter(|line| !image_env.contains(line))
        .filter_map(|line| line.split_once('=').map(|(k, v)| EnvVar { key: k.into(), value: v.into() }))
        .collect();

    let mut ports = Vec::new();
    if let Some(bindings) = host["PortBindings"].as_object() {
        for (key, list) in bindings {
            let (port, protocol) = key.split_once('/').unwrap_or((key, "tcp"));
            let Ok(container_port) = port.parse::<u16>() else { continue };
            for b in list.as_array().into_iter().flatten() {
                ports.push(PortSpec {
                    host_ip: text(&b["HostIp"]).filter(|ip| ip != "0.0.0.0" && ip != "::"),
                    host_port: text(&b["HostPort"]).and_then(|p| p.parse().ok()),
                    container_port,
                    protocol: protocol.into(),
                });
            }
        }
    }
    ports.sort_by_key(|p| (p.container_port, p.host_port));

    let mut volumes = Vec::new();
    let mut tmpfs = Vec::new();
    for m in container["Mounts"].as_array().into_iter().flatten() {
        let Some(target) = text(&m["Destination"]) else { continue };
        let read_only = m["RW"].as_bool() == Some(false);
        match m["Type"].as_str() {
            Some("bind") => {
                if let Some(source) = text(&m["Source"]) {
                    volumes.push(VolumeSpec { source: windows_path(&source), target, read_only });
                }
            }
            Some("volume") => {
                let name = text(&m["Name"]).unwrap_or_default();
                volumes.push(VolumeSpec { source: if is_anonymous(&name) { String::new() } else { name }, target, read_only });
            }
            Some("tmpfs") => tmpfs.push(target),
            _ => {}
        }
    }
    if let Some(t) = host["Tmpfs"].as_object() {
        tmpfs.extend(t.keys().cloned());
    }
    tmpfs.sort();
    tmpfs.dedup();

    let cmd = strings(&config["Cmd"]);
    let entrypoint = strings(&config["Entrypoint"]);
    let (entrypoint, args) = if entrypoint != strings(&image_config["Entrypoint"]) && !entrypoint.is_empty() {
        (Some(entrypoint[0].clone()), Some(entrypoint[1..].iter().cloned().chain(cmd).collect()))
    } else if cmd != strings(&image_config["Cmd"]) && !cmd.is_empty() {
        (None, Some(cmd))
    } else {
        (None, None)
    };

    let image_labels = image_config["Labels"].as_object();
    let mut labels: Vec<EnvVar> = config["Labels"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| image_labels.and_then(|l| l.get(*k)) != Some(*v))
        .filter_map(|(k, v)| v.as_str().map(|v| EnvVar { key: k.clone(), value: v.into() }))
        .collect();
    labels.sort_by(|a, b| a.key.cmp(&b.key));

    let health = (config["Healthcheck"] != image_config["Healthcheck"] && config["Healthcheck"].is_object()).then(|| {
        let h = &config["Healthcheck"];
        let test = strings(&h["Test"]);
        let command = match test.first().map(String::as_str) {
            Some("NONE") => None,
            Some("CMD-SHELL") => test.get(1).cloned(),
            Some("CMD") => Some(test[1..].join(" ")),
            _ => None,
        };
        HealthSpec {
            disable: test.first().map(String::as_str) == Some("NONE"),
            command,
            interval: seconds(&h["Interval"]),
            timeout: seconds(&h["Timeout"]),
            retries: h["Retries"].as_u64().filter(|r| *r > 0).map(|r| r as u32),
            start_period: seconds(&h["StartPeriod"]),
        }
    });

    let differs = |key: &str| text(&config[key]).filter(|v| Some(v) != text(&image_config[key]).as_ref());
    let restart = text(&host["RestartPolicy"]["Name"]).filter(|r| matches!(r.as_str(), "on-failure" | "always" | "unless-stopped"));
    let nano = host["NanoCpus"].as_u64().filter(|n| *n > 0);
    RunSpec {
        image: display_image(&text(&config["Image"]).unwrap_or_default()),
        name: text(&container["Name"]).map(|n| n.trim_start_matches('/').to_string()),
        ports,
        env,
        volumes,
        command: None,
        restart,
        cpus: nano.map(|n| n as f64 / 1e9),
        memory_bytes: host["Memory"].as_u64().filter(|m| *m > 0),
        labels,
        network: text(&host["NetworkMode"]).filter(|n| !builtin_network(n)),
        user: differs("User"),
        workdir: differs("WorkingDir"),
        entrypoint,
        args,
        network_aliases: Vec::new(),
        hostname: None,
        health,
        tmpfs,
        ..Default::default()
    }
}

/// Networks a container joined besides its main one, so the copy joins them too.
fn extra_networks(container: &Value, main: Option<&str>) -> Vec<String> {
    container["NetworkSettings"]["Networks"]
        .as_object()
        .map(|n| n.keys().filter(|k| !builtin_network(k) && Some(k.as_str()) != main).cloned().collect())
        .unwrap_or_default()
}

async fn ensure_network(target: &Backend, name: &str) -> EngineResult<()> {
    if !target.networks().await?.iter().any(|n| n.name == name) {
        target.create_network(name, false).await?;
    }
    Ok(())
}

async fn move_container(source: &Backend, target: &Backend, name: &str, start: bool) -> EngineResult<Option<String>> {
    let container = source.inspect(ObjectType::Container, name).await?;
    let image_ref = text(&container["Config"]["Image"]).unwrap_or_default();
    let image = source.inspect(ObjectType::Image, &image_ref).await.unwrap_or(Value::Null);
    let mut spec = spec_from_inspect(&container, &image);
    spec.image = target_reference(source.kind, target.kind, &spec.image);
    if let Some(network) = spec.network.as_deref() {
        ensure_network(target, network).await?;
    }
    let args = target.args_spec(&spec, start)?;
    target.run(args, engine::ACTION_TIMEOUT).await?;
    for network in extra_networks(&container, spec.network.as_deref()) {
        ensure_network(target, &network).await?;
        target.network_connect(&network, name, None).await?;
    }
    Ok(restart_note(target, spec.restart.iter()))
}

/// Says which restart policies `target` couldn't keep, if any.
fn restart_note<'a>(target: &Backend, policies: impl Iterator<Item = &'a String>) -> Option<String> {
    if target.kind != EngineKind::Wslc {
        return None;
    }
    let notes: BTreeSet<String> = policies.filter_map(|p| engine::restart_fallback_here(p)).map(|(_, note)| note).collect();
    (!notes.is_empty()).then(|| notes.into_iter().collect::<Vec<_>>().join(" "))
}

/// What the request moves once its apps' and containers' volumes and images are added.
fn expand<'a>(plan: &'a MovePlan, request: &MoveRequest) -> (Vec<String>, Vec<String>, Vec<&'a PlanApp>, Vec<&'a PlanContainer>) {
    let apps: Vec<&PlanApp> = plan.apps.iter().filter(|a| request.apps.contains(&a.name)).collect();
    let containers: Vec<&PlanContainer> = plan.containers.iter().filter(|c| request.containers.contains(&c.name)).collect();
    let known: BTreeSet<String> = plan.images.iter().map(|i| image_key(&i.reference)).collect();
    let mut images: BTreeSet<String> = request.images.iter().cloned().collect();
    let mut volumes: BTreeSet<String> = request.volumes.iter().cloned().collect();
    for app in apps.iter().filter(|a| a.skip.is_none()) {
        images.extend(app.images.iter().filter(|i| known.contains(&image_key(i))).cloned());
        volumes.extend(app.volumes.iter().cloned());
    }
    for c in containers.iter().filter(|c| c.skip.is_none()) {
        if known.contains(&image_key(&c.image)) {
            images.insert(c.image.clone());
        }
        volumes.extend(c.volumes.iter().cloned());
    }
    let mut seen = BTreeSet::new();
    let images = images.into_iter().filter(|i| seen.insert(image_key(i))).collect();
    (images, volumes.into_iter().collect(), apps, containers)
}

struct Tracker<'a> {
    progress: MoveProgress,
    emit: &'a (dyn Fn(&MoveProgress) + Send + Sync),
}

impl Tracker<'_> {
    fn add(&mut self, kind: ItemKind, name: &str) {
        self.progress.items.push(MoveItem { kind, name: name.into(), status: ItemStatus::Pending, detail: None });
    }

    fn set(&mut self, kind: ItemKind, name: &str, status: ItemStatus, detail: Option<String>) {
        if let Some(item) = self.progress.items.iter_mut().find(|i| i.kind == kind && i.name == name) {
            item.status = status;
            item.detail = detail;
        }
        (self.emit)(&self.progress);
    }

    fn line(&mut self, line: String) {
        self.progress.line = Some(line);
        (self.emit)(&self.progress);
    }

    fn finish(&mut self, kind: ItemKind, name: &str, result: EngineResult<()>) -> EngineResult<()> {
        match result {
            Ok(()) => self.set(kind, name, ItemStatus::Done, None),
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(e) => self.set(kind, name, ItemStatus::Failed, Some(e.to_string())),
        }
        Ok(())
    }

    /// [`Self::finish`] for a step that may come back with a note for its item.
    fn finish_noted(&mut self, kind: ItemKind, name: &str, result: EngineResult<Option<String>>) -> EngineResult<()> {
        match result {
            Ok(note) => {
                self.set(kind, name, ItemStatus::Done, note);
                Ok(())
            }
            Err(e) => self.finish(kind, name, Err(e)),
        }
    }
}

/// Moves what `request` names from its source engine to its target, reporting each item. A remote
/// engine's endpoint the move opens closes when it ends, unless that engine is in use.
pub async fn run(request: &MoveRequest, state: Option<&AppState>, token: &CancellationToken, emit: &(dyn Fn(&MoveProgress) + Send + Sync)) -> EngineResult<MoveProgress> {
    if request.source == request.target && request.source_remote == request.target_remote {
        return Err(EngineError::InvalidInput("Choose a different engine to move to.".into()));
    }
    let (source, target) =
        tokio::try_join!(reach(request.source, request.source_remote.as_deref(), state), reach(request.target, request.target_remote.as_deref(), state))?;
    let result = run_between(&source.backend, &target.backend, request, token, emit).await;
    source.close(state);
    target.close(state);
    result
}

/// Moves between two engines already reached: on this computer, or remote engines' endpoints.
pub(crate) async fn run_between(
    source: &Backend,
    target: &Backend,
    request: &MoveRequest,
    token: &CancellationToken,
    emit: &(dyn Fn(&MoveProgress) + Send + Sync),
) -> EngineResult<MoveProgress> {
    let plan = plan(source).await?;
    let (images, volumes, apps, containers) = expand(&plan, request);
    let target_name = named(target);

    let mut t = Tracker { progress: MoveProgress::default(), emit };
    for i in &images {
        t.add(ItemKind::Image, i);
    }
    for v in &volumes {
        t.add(ItemKind::Volume, v);
    }
    for a in &apps {
        t.add(ItemKind::App, &a.name);
    }
    for c in &containers {
        t.add(ItemKind::Container, &c.name);
    }
    (t.emit)(&t.progress);

    for image in &images {
        t.set(ItemKind::Image, image, ItemStatus::Running, None);
        let result = move_image(source, target, image, token).await;
        t.finish(ItemKind::Image, image, result)?;
    }

    // Stop what moves before copying its data, so nothing writes to a volume mid-copy.
    let target_names: BTreeSet<String> = target.containers().await?.into_iter().map(|c| c.name).collect();
    let mut log = |line: String| t.line(line);
    for app in apps.iter().filter(|a| a.skip.is_none() && a.running) {
        apps::lifecycle(source, &app.name, None, AppAction::Stop, token, &mut log).await?;
    }
    for c in containers.iter().filter(|c| c.skip.is_none() && c.running && !target_names.contains(&c.name)) {
        source.container_action(&c.name, ContainerAction::Stop).await?;
    }

    let existing: BTreeSet<String> = target.volumes().await?.into_iter().map(|v| v.name).collect();
    let mut failed: BTreeSet<String> = BTreeSet::new();
    for volume in &volumes {
        if existing.contains(volume) {
            t.set(
                ItemKind::Volume,
                volume,
                ItemStatus::Skipped,
                Some(format!("{target_name} already has a volume called {volume}; Quayside left it as it is.")),
            );
            continue;
        }
        t.set(ItemKind::Volume, volume, ItemStatus::Running, None);
        let result = move_volume(source, target, volume, token).await;
        if result.is_err() {
            failed.insert(volume.clone());
        }
        t.finish(ItemKind::Volume, volume, result)?;
    }
    let held_back = |needed: &[String]| {
        let missing = unmoved(needed, &failed);
        (!missing.is_empty()).then(|| format!("Not started on {target_name} because these volumes didn't copy: {}. Move them again first.", missing.join(", ")))
    };

    for app in &apps {
        if let Some(reason) = &app.skip {
            t.set(ItemKind::App, &app.name, ItemStatus::Skipped, Some(reason.clone()));
            continue;
        }
        if let Some(reason) = held_back(&app.volumes) {
            t.set(ItemKind::App, &app.name, ItemStatus::Failed, Some(reason));
            continue;
        }
        t.set(ItemKind::App, &app.name, ItemStatus::Running, None);
        let file = app.file.clone().unwrap_or_default();
        let result = async {
            let project = compose::load(Path::new(&file))?;
            let mut log = |line: String| t.line(line);
            apps::up(target, &project, false, token, &mut log).await?;
            Ok(restart_note(target, project.services.iter().filter_map(|s| s.restart.as_ref())))
        }
        .await;
        t.finish_noted(ItemKind::App, &app.name, result)?;
    }

    for c in &containers {
        if let Some(reason) = &c.skip {
            t.set(ItemKind::Container, &c.name, ItemStatus::Skipped, Some(reason.clone()));
            continue;
        }
        if target_names.contains(&c.name) {
            t.set(ItemKind::Container, &c.name, ItemStatus::Skipped, Some(format!("{target_name} already has a container called {}.", c.name)));
            continue;
        }
        if let Some(reason) = held_back(&c.volumes) {
            t.set(ItemKind::Container, &c.name, ItemStatus::Failed, Some(reason));
            continue;
        }
        t.set(ItemKind::Container, &c.name, ItemStatus::Running, None);
        let result = move_container(source, target, &c.name, c.running).await;
        t.finish_noted(ItemKind::Container, &c.name, result)?;
    }
    t.progress.line = None;
    Ok(t.progress)
}

/// What's on an engine that could move to another one: one on this computer, or the remote engine
/// `remote`. The engine doesn't need to be in use.
#[crate::telemetry::command]
pub async fn move_plan(state: State<'_, AppState>, engine: EngineKind, remote: Option<String>) -> EngineResult<MovePlan> {
    let reached = reach(engine, remote.as_deref(), Some(&state)).await?;
    let result = plan(&reached.backend).await;
    reached.close(Some(&state));
    result
}

/// How much one volume holds, or why it couldn't be counted.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSize {
    pub name: String,
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The most volumes one count reads.
const MOST_COUNTED: usize = 64;

/// How much each volume holds on the engine a move reads from, for the confirmation of a move that
/// crosses SSH. Counted on request, since it reads every file: one helper container a volume, two
/// at a time.
#[crate::telemetry::command]
pub async fn move_volume_sizes(state: State<'_, AppState>, engine: EngineKind, remote: Option<String>, volumes: Vec<String>) -> EngineResult<Vec<VolumeSize>> {
    if volumes.len() > MOST_COUNTED {
        return Err(EngineError::InvalidInput(format!("Quayside counts at most {MOST_COUNTED} volumes at once.")));
    }
    let names = volumes.iter().map(|v| cli::operand(v, "volume")).collect::<EngineResult<Vec<String>>>()?;
    let reached = reach(engine, remote.as_deref(), Some(&state)).await?;
    let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
    let mut counts = tokio::task::JoinSet::new();
    for (n, name) in names.into_iter().enumerate() {
        let (backend, limit) = (reached.backend.clone(), limit.clone());
        counts.spawn(crate::telemetry::propagate(async move {
            let _turn = limit.acquire_owned().await;
            let size = match backend.volume_size(&name).await {
                Ok(bytes) => VolumeSize { name, size_bytes: Some(bytes), error: None },
                Err(e) => VolumeSize { name, size_bytes: None, error: Some(e.to_string()) },
            };
            (n, size)
        }));
    }
    let mut sizes = counts.join_all().await;
    sizes.sort_by_key(|(n, _)| *n);
    reached.close(Some(&state));
    Ok(sizes.into_iter().map(|(_, size)| size).collect())
}

/// Moves apps, containers, volumes and images to another engine as a cancellable job.
#[crate::telemetry::command]
pub async fn move_run(state: State<'_, AppState>, request: MoveRequest, job_id: String, on_progress: Channel<MoveProgress>) -> EngineResult<MoveProgress> {
    let token = state.start_job(&job_id)?;
    let emit = |p: &MoveProgress| drop(on_progress.send(p.clone()));
    let result = run(&request, Some(&state), &token, &emit).await;
    state.finish_job(&job_id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::model::{Container, Image, Volume};

    fn container(name: &str, image: &str, project: Option<&str>, file: Option<&str>) -> Container {
        Container {
            id: format!("id-{name}"),
            name: name.into(),
            image: image.into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: project.map(str::to_string),
            compose_service: project.map(|_| name.rsplit('-').nth(1).unwrap_or(name).to_string()),
            compose_dir: None,
            compose_file: file.map(str::to_string),
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    #[test]
    fn what_mounts_a_volume_that_failed_to_copy_stays_stopped() {
        let failed: BTreeSet<String> = ["shop_db".to_string()].into();
        assert_eq!(unmoved(&["shop_db".into(), "shop_cache".into()], &failed), ["shop_db"]);
        assert!(unmoved(&["scratch".into()], &failed).is_empty());
    }

    #[test]
    fn plans_apps_containers_and_what_they_use() {
        let containers = [
            container("shop-db-1", "docker.io/library/postgres:17-alpine", Some("shop"), Some(r"C:\shop\compose.yaml,C:\shop\compose.override.yaml")),
            container("shop-web-1", "nginx:1.29-alpine", Some("shop"), Some(r"C:\shop\compose.yaml")),
            container("old-1", "redis:8", Some("old"), Some(r"C:\gone\compose.yaml")),
            container("tool", "alpine:3.21", None, None),
            container("quayside-helper-1", "busybox:1.37", None, None),
        ];
        let volumes_of: BTreeMap<String, Vec<String>> = [("shop-db-1".to_string(), vec!["shop_db".to_string()]), ("tool".into(), vec!["scratch".into()])].into();
        let image = |repo: &str, tag: &str| Image {
            id: repo.into(),
            repository: Some(repo.into()),
            tag: Some(tag.into()),
            size_bytes: Some(1),
            created_at: None,
            containers: None,
            pin: None,
            held: None,
        };
        let images = [image("docker.io/library/postgres", "17-alpine"), image("alpine", "3.21"), image("<none>", "<none>")];
        let anonymous = "0123456789abcdef".repeat(4);
        let volumes = [
            Volume { name: "shop_db".into(), driver: "local".into(), ..Default::default() },
            Volume { name: anonymous, driver: "local".into(), ..Default::default() },
        ];
        let plan = plan_from(EngineKind::Docker, &containers, &volumes_of, &images, &volumes, |f| f.starts_with(r"C:\shop"));

        assert_eq!(plan.apps.len(), 2);
        let shop = &plan.apps[1];
        assert_eq!((shop.name.as_str(), shop.file.as_deref(), shop.skip.as_ref()), ("shop", Some(r"C:\shop\compose.yaml"), None));
        assert_eq!(shop.images, ["nginx:1.29-alpine", "postgres:17-alpine"]);
        assert_eq!(shop.volumes, ["shop_db"]);
        assert!(plan.apps[0].skip.is_some(), "an app whose compose file is gone can't move");
        assert_eq!(plan.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["tool"], "helpers stay behind");
        assert_eq!(plan.images.iter().map(|i| (i.reference.as_str(), i.used_by.clone())).collect::<Vec<_>>(), [
            ("alpine:3.21", vec!["tool".to_string()]),
            ("postgres:17-alpine", vec!["shop-db-1".to_string()])
        ]);
        assert_eq!(plan.volumes.iter().map(|v| (v.name.as_str(), v.used_by.clone())).collect::<Vec<_>>(), [("shop_db", vec!["shop-db-1".to_string()])], "anonymous volumes stay out");

        let request = MoveRequest {
            source: EngineKind::Docker,
            target: EngineKind::Podman,
            source_remote: None,
            target_remote: None,
            apps: vec!["shop".into()],
            containers: vec!["tool".into()],
            volumes: vec![],
            images: vec![],
        };
        let (images, volumes, apps, containers) = expand(&plan, &request);
        assert_eq!(images, ["alpine:3.21", "postgres:17-alpine"], "images the engine has; nginx comes from its registry");
        assert_eq!(volumes, ["scratch", "shop_db"]);
        assert_eq!((apps.len(), containers.len()), (1, 1));
    }

    #[test]
    fn podmans_local_images_drop_localhost_elsewhere() {
        assert_eq!(target_reference(EngineKind::Podman, EngineKind::Docker, "localhost/team/app:1"), "team/app:1");
        assert_eq!(target_reference(EngineKind::Podman, EngineKind::Wslc, "localhost/app"), "app");
        assert_eq!(target_reference(EngineKind::Podman, EngineKind::Docker, "localhost:5000/app:1"), "localhost:5000/app:1", "a registry with a port stays");
        assert_eq!(target_reference(EngineKind::Docker, EngineKind::Podman, "team/app:1"), "team/app:1");
    }

    #[test]
    fn specs_keep_what_the_container_changed_from_its_image() {
        let container: Value = serde_json::from_str(
            r#"{
            "Name": "/api",
            "Config": {
                "Image": "docker.io/library/node:22-alpine",
                "Env": ["PATH=/usr/bin", "NODE_ENV=production"],
                "Cmd": ["node", "server.js"],
                "Entrypoint": ["docker-entrypoint.sh"],
                "WorkingDir": "/app",
                "User": "",
                "Labels": {"maintainer": "node", "team": "web"},
                "Healthcheck": {"Test": ["CMD-SHELL", "wget -q -O- localhost:3000"], "Interval": 5000000000, "Retries": 3}
            },
            "HostConfig": {
                "PortBindings": {"3000/tcp": [{"HostIp": "", "HostPort": "8080"}, {"HostIp": "127.0.0.1", "HostPort": "8081"}]},
                "RestartPolicy": {"Name": "unless-stopped"},
                "NanoCpus": 1500000000,
                "Memory": 268435456,
                "NetworkMode": "shop_net",
                "Tmpfs": {"/run": ""}
            },
            "Mounts": [
                {"Type": "volume", "Name": "api-data", "Destination": "/data", "RW": true},
                {"Type": "volume", "Name": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "Destination": "/cache", "RW": true},
                {"Type": "bind", "Source": "/mnt/c/src/api", "Destination": "/app/src", "RW": false}
            ],
            "NetworkSettings": {"Networks": {"shop_net": {}, "shop_back": {}, "bridge": {}}}
        }"#,
        )
        .unwrap();
        let image: Value = serde_json::from_str(
            r#"{"Config": {"Env": ["PATH=/usr/bin"], "Cmd": ["node"], "Entrypoint": ["docker-entrypoint.sh"], "WorkingDir": "", "Labels": {"maintainer": "node"}}}"#,
        )
        .unwrap();
        let spec = spec_from_inspect(&container, &image);
        assert_eq!((spec.name.as_deref(), spec.image.as_str()), (Some("api"), "node:22-alpine"));
        assert_eq!(spec.env.iter().map(|e| format!("{}={}", e.key, e.value)).collect::<Vec<_>>(), ["NODE_ENV=production"]);
        assert_eq!(spec.args, Some(vec!["node".to_string(), "server.js".to_string()]));
        assert_eq!(spec.entrypoint, None, "the image's entrypoint stays");
        assert_eq!(spec.ports.iter().map(|p| (p.host_ip.clone(), p.host_port, p.container_port)).collect::<Vec<_>>(), [
            (None, Some(8080), 3000),
            (Some("127.0.0.1".into()), Some(8081), 3000)
        ]);
        assert_eq!(spec.volumes.iter().map(|v| (v.source.as_str(), v.target.as_str(), v.read_only)).collect::<Vec<_>>(), [
            ("api-data", "/data", false),
            ("", "/cache", false),
            (r"C:\src\api", "/app/src", true)
        ]);
        assert_eq!((spec.restart.as_deref(), spec.cpus, spec.memory_bytes), (Some("unless-stopped"), Some(1.5), Some(268_435_456)));
        assert_eq!(spec.labels.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["team"]);
        assert_eq!((spec.network.as_deref(), spec.workdir.as_deref(), spec.user.as_deref()), (Some("shop_net"), Some("/app"), None));
        assert_eq!(spec.tmpfs, ["/run"]);
        let health = spec.health.unwrap();
        assert_eq!((health.command.as_deref(), health.interval.as_deref(), health.retries), (Some("wget -q -O- localhost:3000"), Some("5s"), Some(3)));
        assert_eq!(extra_networks(&container, Some("shop_net")), ["shop_back"]);
    }
}
