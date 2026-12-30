//! The provider-neutral app model (docs/app-model.md): an app is workloads made of containers, each
//! with a role (main, init or sidecar), plus the networks, volumes, endpoints and edges between them.
//! The Compose provider here builds the model from a compose file and live containers; the
//! Kubernetes provider (`crate::kube`) builds it from what a cluster reports.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::engine::{
    compose::{self, MountKind, Project, Service, WatchRule},
    error::EngineResult,
    model::{Container, ContainerState, EngineKind, Health, PortBinding},
};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Compose,
    Kubernetes,
    /// A dev container (`crate::devcontainers`): VS Code's and the Dev Container CLI's.
    Devcontainer,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Runs for as long as the app does.
    Main,
    /// Runs once to completion before the containers that wait on it start.
    Init,
    /// Shares a main container's network namespace and runs beside it.
    Sidecar,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppModel {
    pub name: String,
    pub provider: ProviderKind,
    /// The compose file, when Quayside knows it.
    pub file: Option<String>,
    pub dir: Option<String>,
    pub workloads: Vec<Workload>,
    pub networks: Vec<AppNetwork>,
    pub volumes: Vec<AppVolume>,
    pub endpoints: Vec<Endpoint>,
    pub edges: Vec<Edge>,
    pub status: AppStatus,
    /// Containers running right now, of any role.
    pub running: usize,
    /// When you last opened its compose file in Quayside.
    pub opened_ms: Option<u64>,
    /// The compose file was opened before but is gone now.
    pub missing: bool,
    /// What to watch while developing (Compose `develop.watch`); empty when the app declares nothing.
    pub watch: WatchSpec,
    /// The models the compose file declares (Compose `models:`), and who serves them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<crate::models::compose::AppModelInfo>,
    /// Where a Kubernetes app lives and what else belongs to it: Services, claims and events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kube: Option<crate::kube::KubeInfo>,
    /// The git checkout its compose file is in: the repository, and the worktree and branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<crate::stacks::CheckoutView>,
    /// The stack it runs as, for a compose file in a linked git worktree (`crate::stacks`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<crate::stacks::Stack>,
}

/// An app's watch rules, per workload, in a shape every provider can fill.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WatchSpec {
    pub workloads: Vec<WatchedWorkload>,
    /// Rules that were left out, each with why.
    pub issues: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchedWorkload {
    pub name: String,
    /// The folder its image is built from, whose `.dockerignore` applies to every rule.
    pub context: Option<String>,
    /// Every rule that matches a changed file acts on it, as in Docker Compose.
    pub rules: Vec<WatchRule>,
}

impl WatchSpec {
    pub fn is_empty(&self) -> bool {
        self.workloads.iter().all(|w| w.rules.is_empty())
    }

    /// From a Compose project: each service's `develop.watch`.
    pub fn from_compose(project: &Project) -> Self {
        Self {
            workloads: project
                .services
                .iter()
                .filter(|s| !s.extras.watch.is_empty())
                .map(|s| WatchedWorkload { name: s.name.clone(), context: s.build.as_ref().map(|b| b.context.clone()), rules: s.extras.watch.clone() })
                .collect(),
            issues: project.services.iter().flat_map(|s| s.extras.watch_issues.iter().cloned()).collect(),
        }
    }
}

/// One Compose service or Kubernetes workload.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    pub name: String,
    pub replicas: u32,
    pub containers: Vec<AppContainer>,
    /// Kubernetes: Deployment, StatefulSet, DaemonSet, Job or Pod.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Kubernetes: replicas that are ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<u32>,
    /// Kubernetes: its pods; each of the workload's containers runs once in every one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pods: Vec<crate::kube::PodSummary>,
}

impl Workload {
    fn compose(name: &str, container: AppContainer) -> Self {
        Workload { name: name.to_string(), replicas: 1, containers: vec![container], kind: None, ready: None, pods: Vec::new() }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppContainer {
    /// The service (or pod container) name, which is what the UI shows.
    pub name: String,
    pub role: Role,
    /// For a sidecar, the workload whose network it shares.
    pub sidecar_of: Option<String>,
    /// The engine's container, once created.
    pub container_id: Option<String>,
    pub container_name: Option<String>,
    pub image: Option<String>,
    /// Built from source rather than pulled.
    pub build: bool,
    pub state: Option<ContainerState>,
    pub health: Option<Health>,
    /// Whether the app defines a health check (images can bring their own too).
    pub healthcheck: bool,
    /// How it exited, for stopped containers.
    pub exit_code: Option<i64>,
    /// Published ports: live once created, as declared before that.
    pub ports: Vec<PortBinding>,
    /// Network keys it joins.
    pub networks: Vec<String>,
    pub mounts: Vec<AppMount>,
    /// Kubernetes: why it's waiting or how it ended (`CrashLoopBackOff`, `ImagePullBackOff`, `OOMKilled`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Kubernetes: restarts across its pods.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarts: Option<u32>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppMount {
    pub kind: MountKind,
    /// The host path for binds, the volume key for named volumes, none for anonymous volumes and tmpfs.
    pub source: Option<String>,
    /// The engine's volume name, for named volumes.
    pub volume: Option<String>,
    pub target: String,
    pub read_only: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppNetwork {
    pub key: String,
    pub name: String,
    pub external: bool,
    pub internal: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppVolume {
    pub key: String,
    pub name: String,
    pub external: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub workload: String,
    pub host_ip: Option<String>,
    pub host_port: u16,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EdgeKind {
    /// `to` waits for `from` (Compose `depends_on`), gated by `condition` when set.
    DependsOn,
    /// `to` shares `from`'s network namespace.
    SharesNetwork,
    /// `from` joins the network `to` (a network key).
    Network,
    /// `from` mounts the volume `to` (a volume key).
    Volume,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    /// `service_healthy` or `service_completed_successfully`; none when starting is enough.
    pub condition: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    NotStarted,
    /// Every main is running, but a health check or an init container hasn't finished yet.
    Starting,
    /// Every main and sidecar is running (and healthy where checked), and every init completed.
    Up,
    Partial,
    Stopped,
    Unhealthy,
    /// An init container exited with an error, so what waits on it can't start.
    Failed,
    Missing,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub phase: Phase,
    /// Main and sidecar containers, and how many of them are running and healthy.
    pub long_running: usize,
    pub long_running_up: usize,
    /// Init containers, and how many completed successfully.
    pub inits: usize,
    pub inits_done: usize,
    /// One plain sentence about what's wrong, when something is.
    pub detail: Option<String>,
}

/// What every app provider does. Actions (up, down, …) stay in `apps.rs` until a second provider
/// needs them behind this trait too.
pub trait AppProvider {
    fn kind(&self) -> ProviderKind;
    /// Every app this provider knows on the engine: running ones and remembered sources.
    fn discover(&self, containers: &[Container]) -> Vec<AppModel>;
    /// What to watch while developing, read fresh from the app's source (a compose file).
    fn watch_spec(&self, source: &Path) -> EngineResult<WatchSpec>;
}

// ───────────── Roles ─────────────

/// Each service's role and, for sidecars, the main whose network it shares.
///
/// - Sidecar: `network_mode: service:<x>`, or `container:<name>` naming another service's container.
///   A sidecar of a sidecar belongs to the first main up the chain.
/// - Init: something waits on it with `condition: service_completed_successfully`; or it says
///   `restart: "no"` explicitly, something depends on it, and it has no health check or published
///   ports (a one-shot step rather than a server).
/// - Main: everything else.
pub fn roles(project: &Project) -> HashMap<String, (Role, Option<String>)> {
    let shares = |s: &Service| -> Option<String> {
        if let Some(target) = s.network_service() {
            return project.service(target).map(|t| t.name.clone());
        }
        let container = s.extras.network_mode.as_deref()?.strip_prefix("container:")?.trim();
        project.services.iter().find(|t| t.name != s.name && project.container_name(t) == container).map(|t| t.name.clone())
    };
    let waited_on = |name: &str, completion_only: bool| {
        project
            .services
            .iter()
            .filter(|s| s.name != name)
            .flat_map(|s| &s.depends_on)
            .any(|d| d.service == name && (!completion_only || d.condition == "service_completed_successfully"))
    };
    let mut out = HashMap::new();
    for s in &project.services {
        let role = if let Some(mut main) = shares(s) {
            for _ in 0..project.services.len() {
                match project.service(&main).and_then(shares) {
                    Some(next) if next != s.name => main = next,
                    _ => break,
                }
            }
            (Role::Sidecar, Some(main))
        } else if waited_on(&s.name, true)
            || (s.restart.as_deref() == Some("no") && waited_on(&s.name, false) && s.healthcheck.as_ref().is_none_or(|h| h.disable) && s.ports.is_empty())
        {
            (Role::Init, None)
        } else {
            (Role::Main, None)
        };
        out.insert(s.name.clone(), role);
    }
    out
}

// ───────────── Status ─────────────

/// `Exited (3) 2 minutes ago` → 3, as Docker, Podman and WSL Containers all write it.
pub fn exit_code(status: &str) -> Option<i64> {
    let rest = &status[status.find("Exited (")? + "Exited (".len()..];
    rest[..rest.find(')')?].trim().parse().ok()
}

/// "Is my app up?": every main and sidecar running and healthy where checked, every init completed.
pub fn status(containers: &[&AppContainer], missing: bool) -> AppStatus {
    let created = containers.iter().filter(|c| c.container_id.is_some()).count();
    let (inits, long): (Vec<&AppContainer>, Vec<&AppContainer>) = containers.iter().partition(|c| c.role == Role::Init);
    let running = |c: &AppContainer| c.state == Some(ContainerState::Running);
    let up = |c: &AppContainer| running(c) && c.health != Some(Health::Unhealthy) && c.health != Some(Health::Starting);
    let done = |c: &AppContainer| c.state == Some(ContainerState::Exited) && c.exit_code == Some(0);
    let failed = inits.iter().find(|c| matches!(c.state, Some(ContainerState::Exited | ContainerState::Dead)) && c.exit_code.is_some_and(|code| code != 0));
    let unhealthy = long.iter().find(|c| c.health == Some(Health::Unhealthy));
    let mut status = AppStatus {
        phase: Phase::Partial,
        long_running: long.len(),
        long_running_up: long.iter().filter(|c| up(c)).count(),
        inits: inits.len(),
        inits_done: inits.iter().filter(|c| done(c)).count(),
        detail: None,
    };
    status.phase = if missing && created == 0 {
        Phase::Missing
    } else if created == 0 {
        Phase::NotStarted
    } else if let Some(c) = failed {
        status.detail = Some(format!("{} exited with code {}, so what waits on it didn't start.", c.name, c.exit_code.unwrap_or_default()));
        Phase::Failed
    } else if let Some(c) = unhealthy {
        status.detail = Some(format!("{} reports unhealthy.", c.name));
        Phase::Unhealthy
    } else if status.long_running_up == long.len() && status.inits_done == inits.len() {
        Phase::Up
    } else if !containers.iter().any(|c| running(c)) {
        Phase::Stopped
    } else if long.iter().all(|c| running(c)) {
        Phase::Starting
    } else {
        Phase::Partial
    };
    status
}

// ───────────── Compose provider ─────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recent {
    file: String,
    name: String,
    engine: EngineKind,
    opened_ms: u64,
    /// For a stack: its worktree, ports, networks and volumes (`crate::stacks`). Versions before
    /// 0.12.0 don't write it and skip it when they read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stack: Option<crate::stacks::StackRecord>,
}

/// Every stack `apps.json` keeps, on every engine, with its app's name and compose file.
pub fn recorded_stacks(data_dir: &Path) -> Vec<crate::stacks::Recorded> {
    let list: Vec<Recent> = crate::persist::load_json(&data_dir.join("apps.json")).unwrap_or_default();
    list.into_iter().filter_map(|r| Some(crate::stacks::Recorded { record: r.stack?, engine: r.engine, name: r.name, file: r.file })).collect()
}

pub struct ComposeProvider<'a> {
    pub data_dir: &'a Path,
    pub engine: EngineKind,
}

const MAX_RECENTS: usize = 30;

impl ComposeProvider<'_> {
    fn recents_path(&self) -> std::path::PathBuf {
        self.data_dir.join("apps.json")
    }

    fn recents(&self) -> Vec<Recent> {
        crate::persist::load_json(&self.recents_path()).unwrap_or_default()
    }

    /// The list only helps find apps again, so a failed save is logged rather than failing the action.
    fn write_recents(&self, list: &[Recent]) {
        let path = self.recents_path();
        if let Err(e) = crate::persist::write_json(&path, list) {
            crate::telemetry::warn("save apps", path.display(), &format!("Couldn't save the list of apps: {e}"));
        }
    }

    /// Remembers a compose file you opened, so its app is listed even while nothing runs. A stack's
    /// record goes with it.
    pub fn remember(&self, project: &Project) {
        let mut list = self.recents();
        list.retain(|r| !(r.engine == self.engine && (r.file.eq_ignore_ascii_case(&project.file) || r.name == project.name)));
        let stack = project.stack.as_ref().map(|s| s.record(project));
        list.insert(
            0,
            Recent { file: project.file.clone(), name: project.name.clone(), engine: self.engine, opened_ms: crate::engine::build::now_ms(), stack },
        );
        list.truncate(MAX_RECENTS);
        self.write_recents(&list);
    }

    pub fn forget(&self, name: &str) {
        let mut list = self.recents();
        list.retain(|r| !(r.engine == self.engine && r.name == name));
        self.write_recents(&list);
    }

    /// The names of the apps remembered on this engine.
    pub fn remembered(&self) -> Vec<String> {
        self.recents().into_iter().filter(|r| r.engine == self.engine).map(|r| r.name).collect()
    }
}

impl AppProvider for ComposeProvider<'_> {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Compose
    }

    fn discover(&self, containers: &[Container]) -> Vec<AppModel> {
        struct Found<'c> {
            file: Option<String>,
            dir: Option<String>,
            containers: Vec<&'c Container>,
            opened_ms: Option<u64>,
            from_recent: bool,
            /// The file the user opened this app from, if they did.
            recent_file: Option<String>,
            /// What apps.json keeps about it, when it's a stack.
            stack: Option<crate::stacks::StackRecord>,
        }
        let mut found: BTreeMap<String, Found> = BTreeMap::new();
        for c in containers {
            let Some(project) = &c.compose_project else { continue };
            let entry = found.entry(project.clone()).or_insert_with(|| Found {
                file: None,
                dir: None,
                containers: Vec::new(),
                opened_ms: None,
                from_recent: false,
                recent_file: None,
                stack: None,
            });
            // Compose lists every file it merged, comma-separated; the first is the project's own.
            entry.file = entry.file.take().or_else(|| c.compose_file.as_deref().and_then(|f| crate::engine::parse::compose_files(f).into_iter().next()));
            entry.dir = entry.dir.take().or_else(|| c.compose_dir.clone());
            entry.containers.push(c);
        }
        for recent in self.recents().into_iter().filter(|r| r.engine == self.engine) {
            let entry = found.entry(recent.name.clone()).or_insert_with(|| Found {
                file: Some(recent.file.clone()),
                dir: Path::new(&recent.file).parent().map(|p| p.to_string_lossy().into_owned()),
                containers: Vec::new(),
                opened_ms: None,
                from_recent: true,
                recent_file: None,
                stack: None,
            });
            entry.opened_ms = Some(recent.opened_ms);
            entry.file.get_or_insert(recent.file.clone());
            entry.from_recent = true;
            entry.stack = recent.stack;
        }
        let mut list: Vec<AppModel> = found
            .into_iter()
            .map(|(name, f)| {
                // A file named only by a container label is never opened from a network share;
                // one the user opened (a recent) is theirs to open. Each is parsed again only
                // once one of its files changes.
                let loaded = f
                    .file
                    .as_deref()
                    .filter(|file| f.recent_file.as_deref() == Some(*file) || crate::mounts::may_touch(file))
                    .map(|file| crate::engine::compose_cache::load(Path::new(file)));
                // A remembered file that's gone, with nothing created from it, is all that's left of the app.
                let missing = f.from_recent && f.containers.is_empty() && matches!(loaded, Some(Err(_)));
                let project = loaded.and_then(Result::ok);
                let mut model = build(&name, project.as_ref(), &f.containers, missing);
                model.provider = self.kind();
                model.file = f.file;
                model.dir = model.dir.or(f.dir);
                model.opened_ms = f.opened_ms;
                // A stack whose file can't be read is still a stack, shown with what apps.json kept.
                if model.stack.is_none() && project.is_none() {
                    model.stack = f.stack.as_ref().map(crate::stacks::Stack::recorded);
                }
                model.git = match (&model.stack, model.dir.as_deref()) {
                    (Some(stack), _) => Some(crate::stacks::CheckoutView::of_stack(stack)),
                    (None, Some(dir)) if project.is_some() => crate::stacks::checkout(dir),
                    _ => None,
                };
                model
            })
            .collect();
        // Running apps first, then the ones you opened most recently.
        list.sort_by(|a, b| (b.running > 0).cmp(&(a.running > 0)).then(b.opened_ms.cmp(&a.opened_ms)).then(a.name.cmp(&b.name)));
        list
    }

    fn watch_spec(&self, source: &Path) -> EngineResult<WatchSpec> {
        compose::load(source).map(|p| WatchSpec::from_compose(&p))
    }
}

fn declared_ports(s: &Service) -> Vec<PortBinding> {
    s.ports.iter().map(|p| PortBinding { host_ip: p.host_ip.clone(), host_port: p.host, container_port: p.container, protocol: p.protocol.clone() }).collect()
}

fn container_from(name: &str, c: Option<&Container>, s: Option<&Service>, project: Option<&Project>, role: (Role, Option<String>)) -> AppContainer {
    AppContainer {
        name: name.to_string(),
        role: role.0,
        sidecar_of: role.1,
        container_id: c.map(|c| c.id.clone()),
        container_name: c.map(|c| c.name.clone()),
        image: c.map(|c| c.image.clone()).or_else(|| Some(project?.image(s?))),
        build: s.is_some_and(|s| s.build.is_some()),
        state: c.map(|c| c.state),
        health: c.and_then(|c| c.health),
        healthcheck: s.and_then(|s| s.healthcheck.as_ref()).is_some_and(|h| !h.disable),
        exit_code: c.filter(|c| c.state != ContainerState::Running).and_then(|c| exit_code(&c.status)),
        ports: match (c, s) {
            (Some(c), _) => c.ports.clone(),
            (None, Some(s)) => declared_ports(s),
            _ => Vec::new(),
        },
        networks: s.map(|s| s.networks.iter().map(|n| n.key.clone()).collect()).unwrap_or_default(),
        mounts: s
            .map(|s| {
                s.mounts
                    .iter()
                    .map(|m| AppMount {
                        kind: m.kind,
                        source: m.source.clone(),
                        volume: match (m.kind, &m.source, project) {
                            (MountKind::Volume, Some(key), Some(p)) => Some(p.volume(key).map(|v| v.name.clone()).unwrap_or_else(|| key.clone())),
                            _ => None,
                        },
                        target: m.target.clone(),
                        read_only: m.read_only,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        reason: None,
        restarts: None,
    }
}

/// The model for one Compose app, from its file (when readable) and its live containers.
pub fn build(name: &str, project: Option<&Project>, live: &[&Container], missing: bool) -> AppModel {
    let roles = project.map(roles).unwrap_or_default();
    let role_of = |service: &str| roles.get(service).cloned().unwrap_or((Role::Main, None));
    let live_for = |service: &str| live.iter().copied().find(|c| c.compose_service.as_deref() == Some(service));

    let mut workloads: Vec<Workload> = Vec::new();
    if let Some(p) = project {
        for s in &p.services {
            workloads.push(Workload::compose(&s.name, container_from(&s.name, live_for(&s.name), Some(s), Some(p), role_of(&s.name))));
        }
    }
    // Containers the file doesn't describe (or every container, without a file) still belong to the app.
    for c in live {
        let service = c.compose_service.clone().unwrap_or_else(|| c.name.clone());
        if !workloads.iter().any(|w| w.name == service) {
            workloads.push(Workload::compose(&service, container_from(&service, Some(c), None, project, role_of(&service))));
        }
    }
    workloads.sort_by(|a, b| a.name.cmp(&b.name));

    let mut edges = Vec::new();
    if let Some(p) = project {
        for s in &p.services {
            for d in &s.depends_on {
                let condition = Some(d.condition.clone()).filter(|c| c != "service_started");
                edges.push(Edge { from: d.service.clone(), to: s.name.clone(), kind: EdgeKind::DependsOn, condition });
            }
            if let Some((Role::Sidecar, Some(main))) = roles.get(&s.name) {
                edges.push(Edge { from: main.clone(), to: s.name.clone(), kind: EdgeKind::SharesNetwork, condition: None });
            }
            for n in &s.networks {
                edges.push(Edge { from: s.name.clone(), to: n.key.clone(), kind: EdgeKind::Network, condition: None });
            }
            for m in s.mounts.iter().filter(|m| m.kind == MountKind::Volume) {
                if let Some(key) = &m.source {
                    edges.push(Edge { from: s.name.clone(), to: key.clone(), kind: EdgeKind::Volume, condition: None });
                }
            }
        }
    }

    let endpoints = workloads
        .iter()
        .flat_map(|w| w.containers.iter().map(move |c| (w, c)))
        .flat_map(|(w, c)| {
            c.ports.iter().filter_map(|p| {
                Some(Endpoint { workload: w.name.clone(), host_ip: p.host_ip.clone(), host_port: p.host_port?, container_port: p.container_port, protocol: p.protocol.clone() })
            })
        })
        .collect();

    let all: Vec<&AppContainer> = workloads.iter().flat_map(|w| &w.containers).collect();
    let running = all.iter().filter(|c| c.state == Some(ContainerState::Running)).count();
    let status = status(&all, missing);
    let live_services: Vec<&str> = live.iter().filter_map(|c| c.compose_service.as_deref()).collect();
    let models = project
        .filter(|p| !p.models.is_empty())
        .map(|p| crate::models::compose::app_models(p, &live_services, running > 0, crate::features::enabled(crate::features::FeatureId::LocalModels)))
        .unwrap_or_default();
    AppModel {
        name: name.to_string(),
        provider: ProviderKind::Compose,
        file: project.map(|p| p.file.clone()),
        dir: project.map(|p| p.dir.clone()),
        networks: project
            .map(|p| p.networks.iter().map(|n| AppNetwork { key: n.key.clone(), name: n.name.clone(), external: n.external, internal: n.internal }).collect())
            .unwrap_or_default(),
        volumes: project.map(|p| p.volumes.iter().map(|v| AppVolume { key: v.key.clone(), name: v.name.clone(), external: v.external }).collect()).unwrap_or_default(),
        workloads,
        endpoints,
        edges,
        status,
        running,
        opened_ms: None,
        missing,
        watch: project.map(WatchSpec::from_compose).unwrap_or_default(),
        models,
        kube: None,
        git: None,
        stack: project.and_then(|p| p.stack.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_app_list_written_by_0_1_0() {
        let list: Vec<Recent> = serde_json::from_str(include_str!("../tests/fixtures/v0.1.0/apps.json")).unwrap();
        assert_eq!((list[0].name.as_str(), list[0].engine), ("storefront", EngineKind::Wslc));
    }

    #[test]
    fn reads_the_app_list_written_by_0_12_0() {
        let list: Vec<Recent> = crate::persist::fixtures::load("v0.12.0/apps.json");
        assert_eq!(list.iter().map(|r| (r.name.as_str(), r.stack.is_some())).collect::<Vec<_>>(), [("shop-feature-cart", true), ("shop", false)]);
    }

    fn project(yaml: &str) -> Project {
        compose::parse(yaml, Path::new(r"C:\shop\compose.yaml"), Path::new(r"C:\shop"), &HashMap::new()).unwrap()
    }

    fn live(service: &str, state: ContainerState, health: Option<Health>, status: &str) -> Container {
        Container {
            id: format!("id-{service}"),
            name: format!("shop-{service}-1"),
            image: "img".into(),
            command: None,
            state,
            health,
            status: status.into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: Some("shop".into()),
            compose_service: Some(service.into()),
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    const APP: &str = r#"
name: shop
services:
  migrate:
    image: shop/migrate
    depends_on: { db: { condition: service_healthy } }
  seed:
    image: shop/seed
    restart: "no"
  db:
    image: postgres
    restart: "no"
    healthcheck: { test: ["CMD", "pg_isready"] }
  web:
    image: nginx
    ports: ["8080:80"]
    depends_on:
      migrate: { condition: service_completed_successfully }
      seed: { condition: service_started }
      db: { condition: service_healthy }
  proxy:
    image: envoy
    network_mode: service:web
  logs:
    image: fluentbit
    network_mode: service:proxy
  tail:
    image: busybox
    network_mode: container:shop-web-1
"#;

    #[test]
    fn detects_roles() {
        let r = roles(&project(APP));
        assert_eq!(r["migrate"], (Role::Init, None));
        // restart: "no", depended on, no health check or ports: a one-shot step.
        assert_eq!(r["seed"], (Role::Init, None));
        // restart: "no" but it has a health check, so it's a server.
        assert_eq!(r["db"], (Role::Main, None));
        assert_eq!(r["web"], (Role::Main, None));
        assert_eq!(r["proxy"], (Role::Sidecar, Some("web".into())));
        // A sidecar of a sidecar belongs to the main at the top.
        assert_eq!(r["logs"], (Role::Sidecar, Some("web".into())));
        assert_eq!(r["tail"], (Role::Sidecar, Some("web".into())));
    }

    #[test]
    fn edges_and_endpoints_come_from_the_file() {
        let p = project(APP);
        let m = build("shop", Some(&p), &[], false);
        assert_eq!(m.workloads.len(), 7);
        assert!(m.edges.contains(&Edge { from: "migrate".into(), to: "web".into(), kind: EdgeKind::DependsOn, condition: Some("service_completed_successfully".into()) }));
        assert!(m.edges.contains(&Edge { from: "seed".into(), to: "web".into(), kind: EdgeKind::DependsOn, condition: None }));
        assert!(m.edges.contains(&Edge { from: "web".into(), to: "proxy".into(), kind: EdgeKind::SharesNetwork, condition: None }));
        // Sidecars join no network of their own.
        assert!(!m.edges.iter().any(|e| e.from == "proxy" && e.kind == EdgeKind::Network));
        assert_eq!(m.endpoints, [Endpoint { workload: "web".into(), host_ip: None, host_port: 8080, container_port: 80, protocol: "tcp".into() }]);
        assert_eq!(m.status.phase, Phase::NotStarted);
    }

    #[test]
    fn app_is_up_when_mains_run_and_inits_completed() {
        let p = project("name: shop\nservices:\n  init:\n    image: a\n  web:\n    image: b\n    healthcheck: { test: [\"CMD\", \"true\"] }\n    depends_on: { init: { condition: service_completed_successfully } }\n");
        let phase = |containers: Vec<Container>| {
            let refs: Vec<&Container> = containers.iter().collect();
            build("shop", Some(&p), &refs, false).status
        };
        let up = phase(vec![
            live("init", ContainerState::Exited, None, "Exited (0) 1 minute ago"),
            live("web", ContainerState::Running, Some(Health::Healthy), "Up 1 minute (healthy)"),
        ]);
        assert_eq!((up.phase, up.inits_done, up.long_running_up), (Phase::Up, 1, 1));
        let starting = phase(vec![
            live("init", ContainerState::Exited, None, "Exited (0) 1 minute ago"),
            live("web", ContainerState::Running, Some(Health::Starting), "Up 2 seconds (health: starting)"),
        ]);
        assert_eq!(starting.phase, Phase::Starting);
        let failed = phase(vec![live("init", ContainerState::Exited, None, "Exited (3) 5 seconds ago")]);
        assert_eq!(failed.phase, Phase::Failed);
        assert!(failed.detail.unwrap().contains("code 3"));
        let stopped = phase(vec![
            live("init", ContainerState::Exited, None, "Exited (0) 1 minute ago"),
            live("web", ContainerState::Exited, None, "Exited (137) 1 minute ago"),
        ]);
        assert_eq!(stopped.phase, Phase::Stopped);
        let partial = phase(vec![live("init", ContainerState::Running, None, "Up 1 second")]);
        assert_eq!(partial.phase, Phase::Partial);
        let unhealthy = phase(vec![
            live("init", ContainerState::Exited, None, "Exited (0) 1 minute ago"),
            live("web", ContainerState::Running, Some(Health::Unhealthy), "Up 1 minute (unhealthy)"),
        ]);
        assert_eq!(unhealthy.phase, Phase::Unhealthy);
    }

    #[test]
    fn apps_without_a_file_list_their_containers_as_mains() {
        let c = [live("api", ContainerState::Running, None, "Up 1 minute"), live("db", ContainerState::Running, None, "Up 1 minute")];
        let refs: Vec<&Container> = c.iter().collect();
        let m = build("shop", None, &refs, false);
        assert_eq!(m.workloads.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["api", "db"]);
        assert!(m.workloads.iter().all(|w| w.containers[0].role == Role::Main));
        assert_eq!((m.status.phase, m.running), (Phase::Up, 2));
    }

    #[test]
    fn reads_exit_codes() {
        assert_eq!(exit_code("Exited (0) 2 minutes ago"), Some(0));
        assert_eq!(exit_code("Exited (137) Less than a second ago"), Some(137));
        assert_eq!(exit_code("Up 2 hours"), None);
    }
}
