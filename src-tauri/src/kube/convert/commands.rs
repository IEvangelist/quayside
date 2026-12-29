//! Reading an app for conversion and serving the window: the compose file and the files it names,
//! read through `mounts::may_touch` so a network share is never opened, the ports images expose
//! from the engine, and the commands for Preview for Kubernetes.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::Value;
use tauri::{State, ipc::Channel};

use super::{
    Choices, Conversion, Facts, Files, Read, Target,
    build::MAX_COPY,
    folder::{self, Saved},
    plan::{self, Deployed, Plan},
};
use crate::{
    engine::{
        Backend, ObjectType, QUERY_TIMEOUT,
        build::BuildSpec,
        compose::{self, Project},
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    kube::cluster::{self, Engines},
    state::AppState,
};

/// The most files copied from one folder.
const MAX_FILES: usize = 64;
/// How long an image's exposed ports are remembered.
const PORTS_TTL: Duration = Duration::from_secs(300);
const MAX_INSPECTS: usize = 16;
/// How long deploy output gathers before it goes to the window, so a build printing hundreds of
/// lines a second arrives as a few messages a second.
const OUTPUT_BATCH: Duration = Duration::from_millis(100);

/// Files as the conversion reads them: on this PC, never on a network share (or through a link to
/// one), at most `MAX_COPY` bytes, and a folder only when it holds files alone.
pub struct DiskFiles;

/// The path a link leads to, without opening what it names, checked at every step.
fn resolve(path: &Path) -> Result<PathBuf, String> {
    let mut at = path.to_path_buf();
    for _ in 0..8 {
        if !crate::mounts::may_touch(&at.to_string_lossy()) {
            return Err("it's on a network share, which Quayside doesn't open".into());
        }
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&at).map_err(|e| e.to_string())?;
                at = if target.is_absolute() { target } else { at.parent().map(|p| p.join(&target)).unwrap_or(target) };
            }
            _ => return Ok(at),
        }
    }
    Err("it links to itself".into())
}

impl Files for DiskFiles {
    fn read(&self, path: &str) -> Read {
        // On Windows, a Linux path names a file on the engine's machine, not this PC.
        if cfg!(windows) && path.starts_with('/') {
            return Read::Refused("it's a path on the engine's machine, not this PC".into());
        }
        let at = match resolve(Path::new(path)) {
            Ok(p) => p,
            Err(why) => return Read::Refused(why),
        };
        let Ok(meta) = std::fs::metadata(&at) else { return Read::Missing };
        if meta.is_file() {
            if meta.len() > MAX_COPY as u64 {
                return Read::Refused(format!("it's {}, more than a ConfigMap holds", super::names::bytes_quantity(meta.len())));
            }
            return std::fs::read(&at).map(Read::File).unwrap_or_else(|e| Read::Refused(e.to_string()));
        }
        if !meta.is_dir() {
            return Read::Refused("it isn't a file or a folder".into());
        }
        let Ok(entries) = std::fs::read_dir(&at) else { return Read::Refused("Quayside can't list it".into()) };
        let mut files = Vec::new();
        let mut total = 0usize;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(p) = resolve(&entry.path()) else { return Read::Refused(format!("{name} links to a network share")) };
            let Ok(m) = std::fs::metadata(&p) else { continue };
            if m.is_dir() {
                return Read::Refused("it has folders in it, which a ConfigMap can't hold".into());
            }
            total += m.len() as usize;
            if files.len() >= MAX_FILES || total > MAX_COPY {
                return Read::Refused("it holds more than a ConfigMap does".into());
            }
            match std::fs::read(&p) {
                Ok(bytes) => files.push((name, bytes)),
                Err(e) => return Read::Refused(e.to_string()),
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        Read::Folder(files)
    }
}

/// Each service as the compose file writes it, and the profiles each names, from its text.
pub fn source_facts(source: &str) -> (BTreeMap<String, String>, BTreeMap<String, Vec<String>>) {
    let mut written = BTreeMap::new();
    let mut profiles = BTreeMap::new();
    let Ok(oneyaml::Value::Mapping(root)) = oneyaml::from_str_with::<oneyaml::Value>(source, &oneyaml::Compat::serde_yaml()) else {
        return (written, profiles);
    };
    let Some(oneyaml::Value::Mapping(services)) = root.get(&oneyaml::Value::from("services")) else { return (written, profiles) };
    for (name, body) in services {
        let Some(name) = name.as_str() else { continue };
        let mut one = oneyaml::Mapping::new();
        one.insert(oneyaml::Value::from(name), body.clone());
        if let Ok(text) = oneyaml::to_string(&oneyaml::Value::Mapping(one)) {
            written.insert(name.to_string(), text);
        }
        if let oneyaml::Value::Mapping(m) = body
            && let Some(list) = m.get(&oneyaml::Value::from("profiles"))
        {
            let names: Vec<String> = match list {
                oneyaml::Value::Sequence(items) => items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
                other => other.as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
            };
            if !names.is_empty() {
                profiles.insert(name.to_string(), names);
            }
        }
    }
    (written, profiles)
}

/// The profiles the report's choices turn on.
fn included(choices: &Choices) -> Vec<String> {
    choices.picks.iter().filter_map(|(id, pick)| id.strip_prefix("profile:").filter(|_| pick == "include").map(str::to_string)).collect()
}

/// Reads an app's compose file for conversion, with the profiles its choices include turned on.
pub fn load(file: &str, choices: &Choices) -> EngineResult<(Project, Facts)> {
    if !crate::mounts::may_touch(file) {
        return Err(EngineError::InvalidInput("Quayside doesn't open compose files on network shares. Copy the app to this PC to convert it.".into()));
    }
    let path = compose::find_file(Path::new(file))?;
    let text = std::fs::read_to_string(&path).map_err(|e| EngineError::InvalidInput(format!("Quayside couldn't read {}: {e}", path.display())))?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut vars: HashMap<String, String> = compose::variables(&dir);
    let extra = included(choices);
    if !extra.is_empty() {
        let mut on: Vec<String> =
            vars.get("COMPOSE_PROFILES").map(|p| p.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        for p in &extra {
            if !on.contains(p) {
                on.push(p.clone());
            }
        }
        vars.insert("COMPOSE_PROFILES".into(), on.join(","));
    }
    let project = compose::parse(&text, &path, &dir, &vars)?;
    let (written, profiles) = source_facts(&text);
    let before: Vec<String> = compose::chosen_profiles(&path);
    let facts = Facts {
        exposed: BTreeMap::new(),
        written,
        profiles,
        included: extra.into_iter().filter(|p| !before.contains(p) && project.active_profiles.contains(p)).collect(),
    };
    Ok((project, facts))
}

type PortCache = Vec<(EngineKind, String, Instant, Vec<(u16, String)>)>;
static PORTS: Mutex<PortCache> = Mutex::new(Vec::new());

/// `{"Config": {"ExposedPorts": {"6379/tcp": {}}}}`, from an image's inspect.
pub fn exposed_ports(inspected: &Value) -> Vec<(u16, String)> {
    let one = inspected.get(0).unwrap_or(inspected);
    let ports = one.pointer("/Config/ExposedPorts").or_else(|| one.pointer("/ContainerConfig/ExposedPorts")).and_then(Value::as_object);
    let mut out: Vec<(u16, String)> = ports
        .into_iter()
        .flatten()
        .filter_map(|(k, _)| {
            let (port, proto) = k.split_once('/').unwrap_or((k.as_str(), "tcp"));
            Some((port.parse().ok()?, proto.to_ascii_lowercase()))
        })
        .collect();
    out.sort();
    out
}

/// What ports the images of services with none declared expose, as the engine says, when it has
/// them. Remembered for a few minutes, so changing a choice doesn't ask again.
pub async fn image_facts(backend: &Backend, project: &Project) -> BTreeMap<String, Vec<(u16, String)>> {
    let mut out = BTreeMap::new();
    let wanted: Vec<String> = project
        .services
        .iter()
        .filter(|s| s.ports.is_empty() && s.extras.expose.is_empty() && s.extras.network_mode.is_none())
        .map(|s| project.image(s))
        .take(MAX_INSPECTS)
        .collect();
    for image in wanted {
        let cached = PORTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(k, i, at, _)| *k == backend.kind && *i == image && at.elapsed() < PORTS_TTL)
            .map(|(_, _, _, p)| p.clone());
        let ports = match cached {
            Some(p) => p,
            None => {
                let found = match tokio::time::timeout(QUERY_TIMEOUT, backend.inspect(ObjectType::Image, &image)).await {
                    Ok(Ok(v)) => exposed_ports(&v),
                    _ => Vec::new(),
                };
                let mut cache = PORTS.lock().unwrap_or_else(|e| e.into_inner());
                cache.retain(|(_, _, at, _)| at.elapsed() < PORTS_TTL);
                cache.push((backend.kind, image.clone(), Instant::now(), found.clone()));
                found
            }
        };
        if !ports.is_empty() {
            out.insert(image, ports);
        }
    }
    out
}

/// What building each service's image takes, for deploying images that aren't built yet.
pub fn builds(project: &Project) -> Vec<(String, BuildSpec)> {
    project.services.iter().filter_map(|s| crate::apps::build_spec(project, s).map(|b| (s.name.clone(), b))).collect()
}

/// An app converted as the window, the command line and agents ask: read, with the engine's image
/// facts when there's an engine, for `context` when one is chosen.
pub async fn convert_file(backend: Option<&Backend>, file: &str, choices: &Choices, context: Option<&str>) -> EngineResult<(Conversion, Project)> {
    let (f, c) = (file.to_string(), choices.clone());
    let (project, mut facts) = tokio::task::spawn_blocking(move || load(&f, &c)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    if let Some(b) = backend {
        facts.exposed = image_facts(b, &project).await;
    }
    let target = Target { context: context.map(str::to_string), own: context.is_some_and(|c| c == cluster::CONTEXT) };
    let (p, c) = (project.clone(), choices.clone());
    let conversion = tokio::task::spawn_blocking(move || super::convert(&p, &DiskFiles, &facts, &target, &c))
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?
        .map_err(EngineError::InvalidInput)?;
    Ok((conversion, project))
}

/// The engine to read images from: the one asked for when it's ready, else none.
fn backend_of(state: &AppState, engine: Option<EngineKind>) -> Option<Backend> {
    engine.and_then(|e| state.backend_for(e).ok())
}

/// Checks `c` against the cluster at `context`, keeping the plan for `deploy`.
pub async fn plan_for(
    data_dir: &Path,
    engines: &dyn Engines,
    backend: Option<&Backend>,
    conversion: &Conversion,
    project: &Project,
    context: &str,
    token: &tokio_util::sync::CancellationToken,
) -> EngineResult<Plan> {
    let own = context == cluster::CONTEXT;
    let (k, _kc) = plan::kubectl_for(context, own, data_dir, engines).await?;
    plan::plan(&k, conversion, own, backend, builds(project), token).await
}

/// Saves `c` as a Kustomize folder. Files that differ are replaced only with `overwrite`.
pub async fn save_folder(conversion: Conversion, folder: &str, overwrite: bool) -> EngineResult<Saved> {
    let at = folder::check_folder(folder).map_err(EngineError::InvalidInput)?;
    tokio::task::spawn_blocking(move || folder::save(&at, &conversion.files, overwrite))
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?
        .map_err(|e| EngineError::Io(format!("Quayside couldn't write the folder: {e}")))
}

/// Runs `work`, passing the lines it logs into `pending` on to `send` gathered: a batch at most
/// every `OUTPUT_BATCH`, and what's left when `work` ends.
pub(super) async fn in_batches<T>(work: impl Future<Output = T>, pending: &Mutex<Vec<String>>, mut send: impl FnMut(Vec<String>)) -> T {
    let mut work = std::pin::pin!(work);
    let mut tick = tokio::time::interval(OUTPUT_BATCH);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut flush = || {
        let lines = std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()));
        if !lines.is_empty() {
            send(lines);
        }
    };
    loop {
        tokio::select! {
            out = &mut work => {
                flush();
                return out;
            }
            _ = tick.tick() => flush(),
        }
    }
}

// ───────────── Commands ─────────────

/// An app as Kubernetes objects, with the parity report, for Preview for Kubernetes.
#[crate::telemetry::command]
pub async fn kube_convert_preview(
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    file: String,
    choices: Choices,
    context: Option<String>,
) -> EngineResult<Conversion> {
    let backend = backend_of(&state, engine);
    convert_file(backend.as_ref(), &file, &choices, context.as_deref()).await.map(|(c, _)| c)
}

/// What deploying would change on `context`, from a server-side dry run. Cancelling `job_id`
/// stops it.
#[crate::telemetry::command]
pub async fn kube_convert_plan(
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    file: String,
    choices: Choices,
    context: String,
    job_id: String,
) -> EngineResult<Plan> {
    let backend = backend_of(&state, engine);
    let token = state.start_job(&job_id)?;
    let data_dir = state.data_dir();
    let result = async {
        let (conversion, project) = convert_file(backend.as_ref(), &file, &choices, Some(&context)).await?;
        plan_for(&data_dir, &*state, backend.as_ref(), &conversion, &project, &context, &token).await
    }
    .await;
    state.finish_job(&job_id);
    result
}

/// Deploys a plan as an Activity job: exactly the objects it showed. Its output reaches the window
/// in batches (`OUTPUT_BATCH`).
#[crate::telemetry::command]
pub async fn kube_convert_deploy(state: State<'_, AppState>, plan_id: String, job_id: String, on_output: Channel<Vec<String>>) -> EngineResult<Deployed> {
    let token = state.start_job(&job_id)?;
    let data_dir = state.data_dir();
    let pending = Mutex::new(Vec::new());
    let mut log = |line: String| pending.lock().unwrap_or_else(|e| e.into_inner()).push(line);
    let deploy = Box::pin(plan::deploy(&plan_id, &data_dir, &*state, &token, &mut log));
    let result = in_batches(deploy, &pending, |lines| {
        let _ = on_output.send(lines);
    })
    .await;
    state.finish_job(&job_id);
    let context = result.as_ref().map(|d| d.context.clone()).unwrap_or_default();
    crate::telemetry::outcome("kube.deployed", format_args!("Deploy a Compose app to {context}"), &[("kube.context", context.clone())], &result);
    result
}

/// Saves the conversion as a Kustomize folder, holding back files that differ unless `overwrite`.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn kube_convert_save(
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    file: String,
    choices: Choices,
    context: Option<String>,
    folder: String,
    overwrite: bool,
) -> EngineResult<Saved> {
    let backend = backend_of(&state, engine);
    let (conversion, _) = convert_file(backend.as_ref(), &file, &choices, context.as_deref()).await?;
    save_folder(conversion, &folder, overwrite).await
}
