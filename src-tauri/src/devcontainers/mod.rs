//! Dev Containers as apps (docs/specs/w2-devcontainers.md): the third app provider, beside Compose
//! and Kubernetes (docs/app-model.md#dev-containers).
//!
//! A dev container is found two ways: from the labels VS Code and the Dev Container CLI put on its
//! container (`devcontainer.local_folder` and `devcontainer.config_file`), and from a folder with a
//! devcontainer.json opened in Quayside, which stays listed before anything is built from it. Its
//! devcontainer.json is read as JSONC (`jsonc`, `config`). Open in VS Code builds the
//! `vscode-remote://dev-container+…` link (`vscode`); Rebuild runs the Dev Container CLI (`tool`);
//! Stop, Start and Remove act on its containers (`actions`). Each is credited in the change
//! timeline, where a dev container outside a Compose project keeps one history across rebuilds
//! ([`timeline_app`]).

pub mod actions;
pub mod commands;
pub mod config;
pub mod jsonc;
pub mod paths;
pub mod tool;
pub mod vscode;

#[cfg(test)]
pub(crate) mod live;
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::{
    appmodel::{self, AppContainer, AppModel, AppStatus, Endpoint, ProviderKind, Role, WatchSpec, Workload},
    engine::{
        error::{EngineError, EngineResult},
        model::{Container, ContainerState},
    },
};
use config::{DevConfig, Read, Source};
use jsonc::Problem;

pub const LABEL_FOLDER: &str = "devcontainer.local_folder";
pub const LABEL_CONFIG: &str = "devcontainer.config_file";
/// The merged configuration the CLI keeps on the container, including what the image and features add.
pub const LABEL_METADATA: &str = "devcontainer.metadata";
/// Folders opened in Quayside, in the data folder.
const STATE_FILE: &str = "devcontainers.json";
const MAX_REMEMBERED: usize = 30;

/// A dev container's id: the same for its folder and devcontainer.json however each is written
/// (a drive letter's case, `/` or `\`, `/mnt/c` from WSL).
pub fn key(folder: &str, config: Option<&str>) -> String {
    let config = config.map(str::to_string).unwrap_or_else(|| default_config(folder));
    let digest = sha2::Sha256::digest(format!("{}\n{}", paths::fold(folder), paths::fold(&config)).as_bytes());
    digest[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// Where VS Code looks first.
pub fn default_config(folder: &str) -> String {
    paths::join(folder, &[".devcontainer", "devcontainer.json"])
}

/// The name the change timeline keeps a dev container under when it isn't a Compose project, so
/// every container a rebuild makes has one history.
pub fn timeline_app(folder: &str, config: Option<&str>) -> String {
    format!("dev-container-{}", key(folder, config))
}

/// A dev container as the Apps page lists it: the app model, plus what makes it a dev container.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DevContainerApp {
    #[serde(flatten)]
    pub app: AppModel,
    pub devcontainer: DevContainerInfo,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DevContainerInfo {
    pub key: String,
    /// The folder on this computer it's for.
    pub folder: String,
    pub config_file: String,
    /// What its devcontainer.json says, when Quayside could read it.
    pub config: Option<DevConfig>,
    /// Where its devcontainer.json stops being valid JSONC.
    pub problem: Option<Problem>,
    /// Its devcontainer.json isn't there, or is somewhere Quayside doesn't open (a network share).
    pub config_missing: bool,
    /// Why its devcontainer.json couldn't be read, when it's there.
    pub unreadable: Option<String>,
    /// A configuration other than the folder's default: `python` for `.devcontainer/python/devcontainer.json`.
    pub variant: Option<String>,
    /// A Compose dev container's project.
    pub compose_project: Option<String>,
    /// The Compose service VS Code opens.
    pub service: Option<String>,
    /// The folder VS Code opens inside the container.
    pub workspace_folder: String,
    /// The change timeline's name for it: its Compose project, or [`timeline_app`].
    pub timeline_app: String,
    /// VS Code's link to it.
    pub uri: String,
    /// When its folder was opened in Quayside, if it was.
    pub opened_ms: Option<u64>,
    /// Found from a container's labels, rather than only from a folder opened in Quayside.
    pub labeled: bool,
}

impl DevContainerApp {
    /// Its containers, by ID and name.
    pub fn containers(&self) -> Vec<(&str, &str, Option<ContainerState>)> {
        self.app
            .workloads
            .iter()
            .flat_map(|w| &w.containers)
            .filter_map(|c| Some((c.container_id.as_deref()?, c.container_name.as_deref().unwrap_or(&c.name), c.state)))
            .collect()
    }

    pub fn has_container(&self) -> bool {
        !self.containers().is_empty()
    }
}

// ───────────── Folders opened in Quayside ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Remembered {
    /// As the CLI writes it into a label: tidied, a lower-case drive letter.
    pub folder: String,
    pub config: String,
    pub opened_ms: u64,
}

impl Remembered {
    pub fn key(&self) -> String {
        key(&self.folder, Some(&self.config))
    }
}

pub fn remembered(data_dir: &Path) -> Vec<Remembered> {
    crate::persist::load_json(&data_dir.join(STATE_FILE)).unwrap_or_default()
}

/// The list only helps find dev containers again, so a failed save is logged rather than failing.
fn save(data_dir: &Path, list: &[Remembered]) {
    let path = data_dir.join(STATE_FILE);
    if let Err(e) = crate::persist::write_json(&path, list) {
        crate::telemetry::warn("save dev containers", path.display(), &format!("Couldn't save the list of dev container folders: {e}"));
    }
}

/// Remembers a folder's devcontainer.json, newest first, so it's listed before it's built.
pub fn remember(data_dir: &Path, folder: &str, config: &str) -> Remembered {
    let entry = Remembered { folder: paths::label_form(folder), config: paths::label_form(config), opened_ms: crate::engine::build::now_ms() };
    let key = entry.key();
    let mut list = remembered(data_dir);
    list.retain(|r| r.key() != key);
    list.insert(0, entry.clone());
    list.truncate(MAX_REMEMBERED);
    save(data_dir, &list);
    entry
}

/// Takes a folder off the list; its containers, if any, stay listed from their labels.
pub fn forget(data_dir: &Path, key: &str) -> bool {
    let mut list = remembered(data_dir);
    let before = list.len();
    list.retain(|r| r.key() != key);
    let changed = list.len() != before;
    if changed {
        save(data_dir, &list);
    }
    changed
}

/// Opens a folder (or its `.devcontainer` folder, or a devcontainer.json) as dev containers: every
/// configuration it has is remembered. Returns their keys, the folder's default first.
pub fn open(data_dir: &Path, path: &str) -> EngineResult<Vec<String>> {
    let path = path.trim();
    if !paths::is_absolute(path) {
        return Err(EngineError::InvalidInput("Choose a folder on this computer.".into()));
    }
    if !crate::mounts::may_touch(path) {
        return Err(EngineError::InvalidInput("Quayside doesn't open dev containers from network shares. Copy the folder to this computer first.".into()));
    }
    let p = Path::new(path);
    let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let (folder, configs) = if p.is_file() {
        let folder = config::folder_of(p)
            .filter(|_| name.ends_with("devcontainer.json"))
            .ok_or_else(|| EngineError::InvalidInput("That isn't a devcontainer.json. Choose the project's folder, or its .devcontainer folder.".into()))?;
        (folder, vec![p.to_path_buf()])
    } else if p.is_dir() {
        let folder = if name == ".devcontainer" { p.parent().map(Path::to_path_buf).unwrap_or_else(|| p.to_path_buf()) } else { p.to_path_buf() };
        let configs = config::find(&folder);
        (folder, configs)
    } else {
        return Err(EngineError::InvalidInput(format!("{path} isn't there anymore.")));
    };
    if configs.is_empty() {
        return Err(EngineError::InvalidInput(format!(
            "There's no devcontainer.json in {}. Quayside looks for .devcontainer/devcontainer.json, .devcontainer.json and .devcontainer/<name>/devcontainer.json.",
            folder.display()
        )));
    }
    let folder = folder.to_string_lossy().into_owned();
    // Oldest first, so the folder's default ends up first in the list.
    let entries: Vec<Remembered> = configs.iter().rev().map(|c| remember(data_dir, &folder, &c.to_string_lossy())).collect();
    Ok(entries.iter().rev().map(Remembered::key).collect())
}

// ───────────── Discovery ─────────────

/// One dev container, as found: its folder and devcontainer.json, and the containers it has.
struct Found<'c> {
    folder: String,
    config: String,
    containers: Vec<&'c Container>,
    project: Option<String>,
    labeled: bool,
    opened_ms: Option<u64>,
}

/// Every dev container on the engine and in folders opened in Quayside. Reads each one's
/// devcontainer.json, so call it off the async runtime.
pub fn discover(containers: &[Container], remembered: &[Remembered]) -> Vec<DevContainerApp> {
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    for c in containers {
        let Some(dev) = &c.devcontainer else { continue };
        let config = dev.config.clone().unwrap_or_else(|| default_config(&dev.folder));
        let entry = found.entry(key(&dev.folder, dev.config.as_deref())).or_insert_with(|| Found {
            folder: dev.folder.clone(),
            config,
            containers: Vec::new(),
            project: None,
            labeled: true,
            opened_ms: None,
        });
        entry.project = entry.project.take().or_else(|| c.compose_project.clone());
        entry.containers.push(c);
    }
    // A Compose dev container is every container of its project; only the service VS Code opens is labeled.
    for f in found.values_mut() {
        if let Some(project) = &f.project {
            for c in containers.iter().filter(|c| c.compose_project.as_deref() == Some(project.as_str())) {
                if !f.containers.iter().any(|x| x.id == c.id) {
                    f.containers.push(c);
                }
            }
        }
    }
    for r in remembered {
        let entry = found.entry(r.key()).or_insert_with(|| Found {
            folder: r.folder.clone(),
            config: r.config.clone(),
            containers: Vec::new(),
            project: None,
            labeled: false,
            opened_ms: None,
        });
        entry.opened_ms = entry.opened_ms.max(Some(r.opened_ms));
    }
    let mut list: Vec<DevContainerApp> = found.into_iter().map(|(key, f)| model(key, f)).collect();
    // Running ones first, then the ones opened most recently, then by name.
    list.sort_by(|a, b| {
        (b.app.running > 0).cmp(&(a.app.running > 0)).then(b.devcontainer.opened_ms.cmp(&a.devcontainer.opened_ms)).then(a.app.name.cmp(&b.app.name))
    });
    list
}

/// What the Apps list calls it: its folder's name, and a non-default configuration's own name.
fn display_name(folder: &str, variant: Option<&str>) -> String {
    let base = paths::basename(folder);
    let base = if base.is_empty() { folder } else { base };
    match variant {
        Some(v) => format!("{base} ({v})"),
        None => base.to_string(),
    }
}

/// What the Apps list calls the dev container for a folder and devcontainer.json, without reading either.
pub fn name_for(folder: &str, config: Option<&str>) -> String {
    display_name(folder, config.and_then(|c| config::variant(c, folder)).as_deref())
}

fn model(key: String, f: Found) -> DevContainerApp {
    let read = config::read(&f.config, &f.folder);
    let (config, problem, config_missing, unreadable) = match read {
        Read::Config(c) => (Some(*c), None, false, None),
        Read::Invalid(p) => (None, Some(p), false, None),
        Read::Missing => (None, None, true, None),
        Read::Unreadable(why) => (None, None, false, Some(why)),
    };
    let variant = config::variant(&f.config, &f.folder);
    let name = display_name(&f.folder, variant.as_deref());
    let workspace_folder = config::workspace_folder(config.as_ref(), &f.folder);
    let service = match config.as_ref().map(|c| &c.source) {
        Some(Source::Compose { service, .. }) => service.clone(),
        _ => None,
    };
    let missing = config_missing && f.containers.is_empty();
    let mut app = match &f.project {
        Some(project) => compose_model(project, &f.containers),
        None => single_model(&name, &f.containers, config.as_ref(), missing),
    };
    if f.containers.is_empty()
        && let Some(Source::Compose { service: Some(main), run_services, .. }) = config.as_ref().map(|c| &c.source)
    {
        // Built from a folder but never started: the services it would start.
        let mut names = vec![main.clone()];
        names.extend(run_services.iter().filter(|s| *s != main).cloned());
        app.workloads = names.iter().map(|n| workload(n, placeholder(n, None, true))).collect();
    }
    app.name = name;
    app.provider = ProviderKind::Devcontainer;
    app.file = None;
    app.dir = Some(f.folder.clone());
    app.opened_ms = f.opened_ms;
    app.missing = missing;
    let uri = vscode::uri(&f.folder, &f.config, &workspace_folder);
    let timeline_app = f.project.clone().unwrap_or_else(|| timeline_app(&f.folder, Some(&f.config)));
    DevContainerApp {
        app,
        devcontainer: DevContainerInfo {
            key,
            folder: f.folder,
            config_file: f.config,
            config,
            problem,
            config_missing,
            unreadable,
            variant,
            compose_project: f.project,
            service,
            workspace_folder,
            timeline_app,
            uri,
            opened_ms: f.opened_ms,
            labeled: f.labeled,
        },
    }
}

fn workload(name: &str, container: AppContainer) -> Workload {
    Workload { name: name.to_string(), replicas: 1, containers: vec![container], kind: None, ready: None, pods: Vec::new() }
}

/// A container that isn't there yet.
fn placeholder(name: &str, image: Option<String>, build: bool) -> AppContainer {
    AppContainer {
        name: name.to_string(),
        role: Role::Main,
        sidecar_of: None,
        container_id: None,
        container_name: None,
        image,
        build,
        state: None,
        health: None,
        healthcheck: false,
        exit_code: None,
        ports: Vec::new(),
        networks: Vec::new(),
        mounts: Vec::new(),
        reason: None,
        restarts: None,
    }
}

fn live(c: &Container, build: bool) -> AppContainer {
    AppContainer {
        container_id: Some(c.id.clone()),
        container_name: Some(c.name.clone()),
        state: Some(c.state),
        health: c.health,
        exit_code: (c.state != ContainerState::Running).then(|| appmodel::exit_code(&c.status)).flatten(),
        ports: c.ports.clone(),
        ..placeholder(&c.name, Some(c.image.clone()), build)
    }
}

/// A dev container from an image or a Dockerfile: usually one container. Should a stale one linger
/// beside its replacement, the running and newest one comes first.
fn single_model(name: &str, containers: &[&Container], config: Option<&DevConfig>, missing: bool) -> AppModel {
    let built = config.is_some_and(|c| matches!(c.source, Source::Dockerfile { .. }) || !c.features.is_empty());
    let mut ordered: Vec<&Container> = containers.to_vec();
    ordered.sort_by(|a, b| (b.state == ContainerState::Running).cmp(&(a.state == ContainerState::Running)).then(b.created_at.cmp(&a.created_at)));
    let workloads: Vec<Workload> = if ordered.is_empty() {
        let image = match config.map(|c| &c.source) {
            Some(Source::Image { image }) => Some(image.clone()),
            _ => None,
        };
        vec![workload(name, placeholder(name, image, built))]
    } else {
        ordered.iter().map(|c| workload(&c.name, live(c, built))).collect()
    };
    let all: Vec<&AppContainer> = workloads.iter().flat_map(|w| &w.containers).collect();
    let status: AppStatus = appmodel::status(&all, missing);
    let running = all.iter().filter(|c| c.state == Some(ContainerState::Running)).count();
    let endpoints = workloads
        .iter()
        .flat_map(|w| w.containers.iter().map(move |c| (w, c)))
        .flat_map(|(w, c)| {
            c.ports.iter().filter_map(|p| {
                Some(Endpoint {
                    workload: w.name.clone(),
                    host_ip: p.host_ip.clone(),
                    host_port: p.host_port?,
                    container_port: p.container_port,
                    protocol: p.protocol.clone(),
                })
            })
        })
        .collect();
    AppModel {
        name: name.to_string(),
        provider: ProviderKind::Devcontainer,
        file: None,
        dir: None,
        workloads,
        networks: Vec::new(),
        volumes: Vec::new(),
        endpoints,
        edges: Vec::new(),
        status,
        running,
        opened_ms: None,
        missing,
        watch: WatchSpec::default(),
        kube: None,
        models: Vec::new(),
        git: None,
        stack: None,
    }
}

/// A Compose dev container: its project's containers, read as the Compose provider reads them.
fn compose_model(project: &str, containers: &[&Container]) -> AppModel {
    appmodel::build(project, None, containers, false)
}

/// A container as an engine lists it, for tests and the benches.
pub(crate) fn container_for_test(id: &str, name: &str, state: ContainerState, folder: Option<&str>, config: Option<&str>, project: Option<&str>) -> Container {
    Container {
        id: id.into(),
        name: name.into(),
        image: "mcr.microsoft.com/devcontainers/base:bookworm".into(),
        command: None,
        state,
        health: None,
        status: if state == ContainerState::Running { "Up 2 hours".into() } else { "Exited (0) 3 minutes ago".into() },
        created_at: Some(1_766_000_000),
        ports: Vec::new(),
        compose_project: project.map(str::to_string),
        compose_service: project.map(|_| name.rsplit('-').nth(1).unwrap_or(name).to_string()),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: folder.map(|f| crate::engine::model::DevLabels { folder: f.into(), config: config.map(str::to_string) }),
    }
}
