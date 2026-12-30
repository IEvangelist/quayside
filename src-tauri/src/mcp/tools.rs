//! The tools and resources Quayside offers agents. They call the same backend functions as the
//! Tauri commands, always against the engine that's active in Quayside, so capability checks and
//! engine scoping are identical. Arguments are checked before anything runs, results are bounded
//! and have secrets masked, and every action waits for the user to allow it in Quayside.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rmcp::model::{JsonObject, Resource, ResourceTemplate, Tool, ToolAnnotations};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    confirm::{self, CONFIRM_TIMEOUT, Decision, Grants, Prompt},
    files,
    policy::{self, Verdict},
    redact,
};
use crate::{
    appmodel::AppModel,
    apps::{AppAction, AppOp},
    engine::{
        self, Backend, ContainerAction, ObjectType, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, PullProgress},
        parse::{apply_pull_line, strip_ansi},
    },
    locks::LockExt,
    netdiag,
    security::ScannerKind,
    streams::{Signal, stream_lines},
};

/// The most items a list returns; agents can narrow with arguments.
const MAX_ITEMS: usize = 500;
/// The most characters any one result carries.
const MAX_RESULT_CHARS: usize = 64 << 10;
const MAX_LOG_LINE_CHARS: usize = 2000;
const DEFAULT_TAIL: u32 = 100;
const MAX_TAIL: u32 = 1000;
/// query_logs reads more than get_logs, since it returns only what matches.
const MAX_QUERY_TAIL: u32 = 5000;
const MAX_QUERY_ENTRIES: usize = 200;
/// An app's logs without a tail: the newest lines across its containers, so they fit the result cap.
const APP_DEFAULT_LINES: u32 = 200;
const DEFAULT_VULNERABILITIES: u32 = 50;
const MAX_VULNERABILITIES: u32 = 500;
const DEFAULT_PACKAGES: u32 = 200;
const MAX_PACKAGES: u32 = 2000;
const DEFAULT_BUILDS: u32 = 10;
const MAX_BUILDS: u32 = 50;
/// The end of a build's log that get_build includes.
const BUILD_LOG_TAIL: u64 = 16 << 10;

mod bake;
mod convert;
mod craft;
mod devcontainers;
mod devices;
mod domains;
mod energy;
pub(crate) mod extensions;
pub(crate) mod gateway;
mod kubernetes;
mod machines;
mod models;
mod organization;
mod overview;
mod podman;
mod remote;
mod sandbox;
mod savepoints;
mod saver;
mod stacks;
mod templates;
mod testsessions;
mod windows;
mod wsl;

// ───────────── What the server needs from the app ─────────────

/// Where an app action is, for Watch: it stops on Stop and Remove, and resumes after Start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppStage {
    Before,
    Succeeded,
}

/// A job in the Activity panel, started by an agent.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "phase", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum JobEvent {
    Started { job_id: String, engine: EngineKind, kind: &'static str, title: String, client: String },
    Output { job_id: String, line: String },
    Progress { job_id: String, progress: PullProgress },
    Finished { job_id: String, engine: EngineKind, status: &'static str, title: String, client: String, error: Option<Value> },
}

/// The running app, as the MCP server sees it. Tests supply their own.
pub trait Host: Send + Sync + 'static {
    fn active(&self) -> Option<EngineKind>;
    /// The active engine's backend, or why there isn't one.
    fn backend(&self) -> EngineResult<Backend>;
    fn data_dir(&self) -> PathBuf;
    /// Where image layers are cached, when there's a place for them.
    fn layer_cache(&self) -> Option<PathBuf> {
        None
    }
    fn start_job(&self, id: &str) -> EngineResult<CancellationToken>;
    fn finish_job(&self, id: &str);
    /// Whether a job (such as a build) is still running.
    fn job_live(&self, id: &str) -> bool;
    fn job(&self, event: JobEvent);
    /// Shows a confirmation in Quayside; the answer arrives on the receiver.
    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>);
    /// When a confirmation still waiting counts as denied, which More Time moves later. None once
    /// it's closed, or where nothing can move it.
    fn expires(&self, _id: u64) -> Option<u64> {
        None
    }
    /// Closes a confirmation nobody will answer.
    fn withdraw(&self, id: u64);
    /// The user's saved policy for agents on a grant scope. Quayside's own assistant keeps asking.
    fn policy(&self, _scope: &str) -> policy::Level {
        policy::Level::Ask
    }
    fn app_action(&self, engine: EngineKind, op: &AppOp, stage: AppStage);
    /// Opens a page in Quayside's window (a route like `/containers/web`) without taking focus.
    fn show(&self, _route: &str) {}
    /// The Kubernetes port-forwards Quayside keeps running.
    fn forwards(&self) -> Vec<crate::kube::Forward> {
        Vec::new()
    }
    /// Before a tool that needs the engine: wakes it when Resource saver rested it, and counts the
    /// call as use. The error says it didn't wake and why.
    fn engine_needed(&self, _client: &str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(std::future::ready(Ok(())))
    }
    /// Quayside's Docker API while it listens, and a docker CLI: how the Dev Container CLI reaches
    /// an engine that has no docker CLI of its own.
    fn docker_reach(&self) -> crate::devcontainers::tool::Reach {
        crate::devcontainers::tool::Reach { api: None, docker_cli: None }
    }
    /// Whether a Labs feature is on now.
    fn feature(&self, id: crate::features::FeatureId) -> bool {
        crate::features::enabled(id)
    }
    /// Runs a Quayside extension's tool in its page, which the window loads for the call.
    fn extension_tool(&self, call: extensions::ToolCall) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + '_>> {
        let _ = call;
        Box::pin(std::future::ready(Err("Extension tools run in Quayside's window, and there's no window here.".to_string())))
    }
    /// The MCP gateway, whose servers' tools a `--gateway` connection lists. Tests supply their own.
    fn gateway(&self) -> Option<Arc<crate::gateway::Gateway>> {
        None
    }
    /// The device nodes of the USB devices attached now where `backend`'s containers run, with each
    /// device's name, as `list_usb_devices` reports them (`usb::attached_nodes`).
    fn attached_devices(&self, backend: &Backend) -> AttachedDevices<'_> {
        let backend = backend.clone();
        Box::pin(async move { crate::usb::attached_nodes(&backend).await })
    }
}

/// What `Host::attached_devices` answers: each attached device's nodes with its name, or why
/// Quayside can't read them.
pub(crate) type AttachedDevices<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<(crate::usb::Node, String)>, String>> + Send + 'a>>;

// ───────────── The catalog ─────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Read,
    /// Changes something; asks first, and "Allow for this session" is offered.
    Change,
    /// Deletes something; always asks.
    Destroy,
}

pub struct Spec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub effect: Effect,
    /// Reaches beyond this PC (a registry, a vulnerability database).
    open_world: bool,
}

const fn reader(name: &'static str, title: &'static str, description: &'static str) -> Spec {
    Spec { name, title, description, effect: Effect::Read, open_world: false }
}

const fn changer(name: &'static str, title: &'static str, description: &'static str, open_world: bool) -> Spec {
    Spec { name, title, description, effect: Effect::Change, open_world }
}

pub const SPECS: &[Spec] = &[
    reader(
        "get_engines",
        "Get Engines",
        "The container engines Quayside found on this PC (WSL Containers, Docker Engine, Podman), whether each is ready, what each can do, and which one is active. Every other tool works on the active engine, which only the user can change.",
    ),
    reader(
        "get_insights",
        "Get Insights",
        "What Quayside's own checks notice on the active engine, most serious first: restart loops, crashes, out-of-memory kills, failing health checks, memory or CPU near limits, fixable vulnerabilities, failing app checks, port conflicts, unpinned images and space to reclaim. Each has an id, what Quayside saw, the evidence and a recommendation; no AI finds them. A good first call when asked what's wrong.",
    ),
    reader("list_containers", "List Containers", "Containers on the active engine with their state, health, image, ports and Compose app. Filter to one app or to running containers."),
    reader("list_images", "List Images", "Images on the active engine with their tags, sizes and how many containers use them."),
    reader("list_volumes", "List Volumes", "Volumes on the active engine."),
    reader("list_networks", "List Networks", "Networks on the active engine."),
    reader(
        "list_endpoints",
        "List Endpoints",
        "Every published port here (containers, Kubernetes port-forwards) with what answers at it and the program holding it. Give port to check one: free, held, or reserved by Windows.",
    ),
    reader(
        "inspect",
        "Inspect",
        "The engine's full details for one container, image, volume or network. Environment values and other secrets are masked.",
    ),
    reader(
        "get_logs",
        "Get Logs",
        "Recent log lines from a container, or from every container in an app (for a Kubernetes app, every container in each of its pods), oldest first with timestamps. Secrets are masked. Give exactly one of container or app.",
    ),
    reader(
        "list_apps",
        "List Apps",
        "Compose apps on the active engine (running ones, and compose files opened in Quayside) and Kubernetes apps in the context and namespace picked on Quayside's Apps page, with each app's state. Kubernetes apps have ids like k8s/<namespace>/<name>; get_app, get_logs, restart_app, restart_service, scale_workload and remove_app take them.",
    ),
    reader(
        "get_app",
        "Get App",
        "One app's model: its services (Kubernetes workloads) and their containers, roles (main, init, sidecar), ports, mounts, networks, volumes, and the dependency graph between them. A Kubernetes app also has its Services, claims, pods and recent Warning events.",
    ),
    reader("get_app_notes", "Get App Notes", "Notes the user or agents saved about an app, newest first. They may be out of date."),
    changer(
        "add_app_note",
        "Add App Note",
        "Saves a short note about an app for agents that look at it later, like a service that's slow to start here. No secrets. Asks the user first.",
        false,
    ),
    reader(
        "get_preflight",
        "Check App",
        "Checks an app's compose file against this PC and the engine before it starts: missing files and folders, ports in use, images for another architecture, and more. Each finding says how to fix it.",
    ),
    reader(
        "get_portability",
        "Check Portability",
        "Whether an app or container runs on each engine (WSL Containers, Docker Engine, Podman, Apple's): settings an engine refuses or drops, each with what to change. Reads its settings only. Give app or container.",
    ),
    reader(
        "get_network_findings",
        "Get Network Findings",
        "Network problems Quayside detects between containers: names that don't resolve, ports nothing listens on, containers on different networks, proxy settings that point nowhere. Scope to a container or an app, or neither for everything.",
    ),
    reader(
        "get_proxy_status",
        "Get Proxy Status",
        "The proxy, added certificates and registry mirrors Quayside uses, whether the active engine pulls with them, and what new containers get. For pulls or downloads failing behind a company proxy or at Docker Hub's limit.",
    ),
    reader("list_scan_reports", "List Scan Reports", "Saved vulnerability scan summaries for images on the active engine."),
    reader("get_scan_report", "Get Scan Report", "The saved vulnerability scan for one image: counts by severity and the most severe findings first, with fixed versions."),
    reader(
        "get_container_stats",
        "Get Container Stats",
        "A snapshot of CPU, memory, network and disk use for running containers on the active engine. Scope to a container or an app, or leave both out for every running container.",
    ),
    reader("get_gpus", "Get GPUs", "This PC's GPUs, what containers on the engine can use, and which have them."),
    reader(
        "list_builds",
        "List Builds",
        "Builds Quayside ran on the active engine, newest first: tags, folder, status and time, with the error and failed step for failures.",
    ),
    reader("get_build", "Get Build", "One build from Quayside's history: its settings, each step with its last output lines, the error and the end of its log. list_builds gives the id."),
    reader(
        "list_app_files",
        "List App Files",
        "The files read_app_file reads and edit_app_file changes: an app's compose files, Dockerfiles, .dockerignore and .env files, in its folder and build folders. Give app, or build (from list_builds) for a build's Dockerfile and the files beside it.",
    ),
    reader(
        "read_app_file",
        "Read App File",
        "Reads a file list_app_files names, for an app or a build. .env values, compose environment values and anything that looks secret show as [redacted].",
    ),
    reader(
        "get_disk_usage",
        "Get Disk Usage",
        "Disk use on the active engine by images, containers, volumes and build cache, and what can be reclaimed: the largest images and their containers, stopped containers, each volume and what mounts it, and BuildKit builders (docker buildx ls).",
    ),
    reader(
        "get_image_history",
        "Get Image Layers",
        "An image's size, platform, base image and user, and the layers it's built from, newest first, each with the instruction that made it and its size.",
    ),
    reader(
        "image_efficiency",
        "Get Image Efficiency",
        "How efficiently an image is built, scored as Dive scores it: wasted bytes and the files behind them, the largest files, folders and layers, and suggestions naming the files and the step that added them. Reads the image's layers the first time, slow for a large image.",
    ),
    reader(
        "check_dockerfile",
        "Check Dockerfile",
        "Quayside's own checks of an app's or a build's Dockerfile and .dockerignore: each finding's lines, why and fix. Path as list_app_files shows it.",
    ),
    reader(
        "get_image_readiness",
        "Get Image Readiness",
        "Whether an image is ready to publish, as its Readiness tab shows: user, health check, signals, secrets, waste, scan, SBOM, labels, tag. Reads its layers the first time.",
    ),
    Spec {
        name: "get_registry_manifest",
        title: "Get Registry Manifest",
        description: "Reads an image straight from its registry without pulling it: the digest a tag points at for each platform, one platform's layers and sizes, its config (created, user, entrypoint, command, ports, labels) and the signatures, SBOMs and attestations that refer to it, each checked against its digest. Reading from a registry other than Docker Hub, mcr.microsoft.com, ghcr.io, quay.io or one the engine's images come from asks the user first.",
        effect: Effect::Read,
        open_world: true,
    },
    reader(
        "get_image_packages",
        "Get Image Packages",
        "What's installed in an image, as Syft listed it on the image's Packages tab: the OS release, counts by package type, and each OS package (apk, dpkg, rpm) and language package (npm, pip, NuGet...) with its version, licenses and the file and layer it was found in. Filter by type or name.",
    ),
    reader(
        "compare_images",
        "Compare Images",
        "Compares two images on the active engine, such as two builds: base OS, platform, size, entrypoint, command, user, working folder, environment variable names, labels, ports and volumes that differ; packages added, removed or at another version (when both were listed in Quayside); layers with their steps; and files added, removed and changed, largest first. Reads each image's layers the first time, slow for a large image.",
    ),
    changer("start_container", "Start Container", "Starts a stopped container. Asks the user first.", false),
    changer("stop_container", "Stop Container", "Stops a running container; nothing is deleted. Asks the user first.", false),
    changer("restart_container", "Restart Container", "Stops and starts a container. Asks the user first.", false),
    Spec {
        name: "remove_container",
        title: "Remove Container",
        description: "Deletes a container. Set force to remove a running one. Its volumes and image stay. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer("pull_image", "Pull Image", "Downloads an image from its registry to the active engine. Asks the user first.", true),
    changer(
        "start_app",
        "Start App",
        "Starts an app: creates and starts its services from the compose file when Quayside knows it, or starts its existing containers. Asks the user first.",
        true,
    ),
    changer(
        "apply_app_changes",
        "Apply App Changes",
        "Applies an app's compose file: recreates services whose configuration changed and starts anything missing (like compose up). Asks the user first.",
        true,
    ),
    changer("stop_app", "Stop App", "Stops every running container in an app; nothing is deleted. Asks the user first.", false),
    changer(
        "restart_app",
        "Restart App",
        "Restarts every container in an app; for a Kubernetes app, rolls out new pods for each Deployment, StatefulSet and DaemonSet (kubectl rollout restart). Asks the user first.",
        false,
    ),
    changer(
        "restart_service",
        "Restart Service",
        "Restarts one service's containers in an app, leaving the rest running; for a Kubernetes app, rolls out new pods for one workload. Asks the user first.",
        false,
    ),
    Spec {
        name: "scale_workload",
        title: "Scale Workload",
        description: "Sets how many pods a Kubernetes app's Deployment or StatefulSet runs (kubectl scale), up to 1000. 0 stops its pods and keeps the workload. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer(
        "rebuild_service",
        "Rebuild Service",
        "Builds one service's image again from its build section (or pulls it again when it has none), then recreates that service's container with it, leaving the rest running. Asks the user first.",
        true,
    ),
    Spec {
        name: "edit_app_file",
        title: "Edit App File",
        description: "Changes an app's or a build's compose file, Dockerfile or .dockerignore by replacing exact text. Each find must match the file, as read_app_file shows it, exactly once; a [redacted] in it matches the hidden value, which is kept. To create a .dockerignore where list_app_files shows none, give its path and one edit with an empty find. Shows the user the diff and asks first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    Spec {
        name: "undo_app_file_edit",
        title: "Undo File Edit",
        description: "Undoes the newest edit_app_file change to a file, if nothing changed it since: puts back the old text, or deletes a .dockerignore it created. Shows the user the diff and asks first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    Spec {
        name: "remove_app",
        title: "Remove App",
        description: "Removes an app's containers and networks (like compose down); for a Kubernetes app, deletes its workloads and Services. Set remove_volumes to delete its volumes (for Kubernetes, its PersistentVolumeClaims) and their data too. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    Spec {
        name: "remove_image",
        title: "Remove Image",
        description: "Deletes an image no container uses, to free space. Pulling or building it again brings it back. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    Spec {
        name: "remove_volume",
        title: "Remove Volume",
        description: "Deletes a volume no container uses, with all the data in it. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    Spec {
        name: "prune_build_cache",
        title: "Clear Build Cache",
        description: "Deletes the engine's build cache (Docker Engine and WSL Containers), so the next builds run every step again. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer(
        "rebuild_image",
        "Build Image Again",
        "Runs a build from Quayside's history again with the same settings (list_builds gives the id), for example after changing its Dockerfile, and reports the image's size before and after. Asks the user first.",
        true,
    ),
    changer(
        "run_network_trace",
        "Trace a Request",
        "Traces a request from one container to another container, service, host:port or URL, step by step: name lookup, listening, connection and HTTP, or a DNS query for UDP port 53. Runs a brief helper container in the source's network. Asks the user first.",
        false,
    ),
    changer(
        "run_network_doctor",
        "Run Network Doctor",
        "Checks the way out from a container to an internet host, hop by hop: DNS, proxy, TLS chains, packet size, VPN routes. Says what breaks and the fix. Runs a brief helper container. Asks the user first.",
        true,
    ),
    changer(
        "create_network",
        "Create Network",
        "Creates a bridge network on the active engine. Give subnet \"free\" for one no other network or route here uses, VPNs included. Asks the user first.",
        false,
    ),
    changer(
        "scan_image",
        "Scan Image",
        "Scans an image for known vulnerabilities with Trivy or Grype (installed in Quayside's Security page) and saves the report. Asks the user first.",
        true,
    ),
    Spec {
        name: "check_image_updates",
        title: "Check for Image Updates",
        description: "Checks the active engine's tagged images, or those given, for a newer image under the same tag, asking registries without pulling: up to date, an update (digest and publish date), or why it couldn't be checked.",
        effect: Effect::Read,
        open_world: true,
    },
    Spec {
        name: "get_image_update",
        title: "Get Image Update",
        description: "What updating one image changes, read from its registry without pulling: size, layers, settings, packages, vulnerabilities fixed and new, the containers it recreates, and who signed it.",
        effect: Effect::Read,
        open_world: true,
    },
    changer(
        "update_image",
        "Update Image",
        "Pulls the newer image a tag points at and recreates the containers using it (recreate false only pulls). The previous image is kept 7 days so the user can roll back. Asks the user first.",
        true,
    ),
    reader("get_events", "Get Recent Events", "What happened on the active engine lately, oldest first: containers that started, died, were killed for memory or changed health, and images, volumes and networks that were added or removed."),
    reader("get_timeline", "Get Timeline", "What changed on an app or container, and who did it, newest first."),
    reader(
        "query_logs",
        "Query Logs",
        "Searches a container's or app's recent logs with Quayside's log query language, as the Logs tab does: words, \"phrases\", -word, field:value, field=value, field~regex, responseTime>500, level>=warn, service:api, OR and ( ).",
    ),
    reader("get_log_alerts", "Get Log Alerts", "The user's log alert rules: each query and threshold, what it follows, and when it last fired."),
    reader(
        "show_in_quayside",
        "Show in Quayside",
        "Opens a page in Quayside's window so the user can see what you're talking about: a list (containers, apps, images, builds, volumes, networks, ports, storage, security, templates, ai, diagnostics) or one item on it.",
    ),
    Spec {
        name: "exec_in_container",
        title: "Run Command in Container",
        description: "Runs one command in a running container and returns its exit code and output (secrets masked). Give the command as separate arguments; for a pipeline, use [\"sh\", \"-c\", \"...\"]. Shows the user the exact command and asks first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer(
        "run_container",
        "Run Container",
        "Creates and starts a container from an image, pulling it first when the engine doesn't have it. Ports publish on 127.0.0.1 only, and volumes are named volumes, never folders on this PC. Asks the user first.",
        true,
    ),
    changer(
        "open_app",
        "Open App",
        "Opens a compose file (or a folder with compose.yaml) in Quayside so it's listed as an app and start_app, get_preflight and the file tools work on it. Nothing starts. Asks the user first.",
        false,
    ),
    changer("rename_container", "Rename Container", "Renames a container; it keeps running. Asks the user first.", false),
    changer("commit_container", "Commit Container", "Saves a container's files as a new image. Asks the user first.", false),
    reader("list_pods", "List Pods", "Podman's pods, with their status and containers."),
    changer("pod_action", "Start, Stop or Restart a Pod", "Starts, stops or restarts a Podman pod's containers and asks first.", false),
    reader("generate_kube", "Generate Kubernetes YAML", "Kubernetes YAML for Podman containers or pods."),
    changer("play_kube", "Play Kubernetes YAML", "Runs Kubernetes YAML on Podman, pulling images. Shows the user what it makes and asks first.", true),
    reader("list_secrets", "List Secrets", "Podman's secrets by name. Values are never shown."),
    reader(
        "list_sandboxes",
        "List Sandboxes",
        "Sandboxes the user made in Quayside: each one's own kernel, the hosts and folders it can reach, and whether it's running. Only the user can make sandboxes or change what they reach.",
    ),
    reader("get_sandbox", "Get Sandbox", "One sandbox: its state, kernel, and the hosts and folders it can reach."),
    changer(
        "start_sandbox",
        "Start Sandbox",
        "Starts a sandbox the user has reviewed. Asks the user first unless they allowed changes in this sandbox.",
        false,
    ),
    changer("stop_sandbox", "Stop Sandbox", "Stops a sandbox. Its files stay on its disk. Asks the user first unless they allowed changes in this sandbox.", false),
    changer(
        "exec_in_sandbox",
        "Run Command in Sandbox",
        "Runs one command in a running sandbox and returns its exit code and output. For a pipeline, use [\"sh\", \"-c\", \"...\"]. Files stay on its disk between calls. Asks the user first unless they allowed changes in this sandbox.",
        false,
    ),
    changer(
        "expose_port",
        "Expose Sandbox Port",
        "Opens a sandbox's port on 127.0.0.1 so programs here reach a server in it, which must listen on 0.0.0.0. Asks the user first unless they allowed changes in this sandbox.",
        false,
    ),
    reader(
        "get_flight_record",
        "Get Flight Record",
        "What happened in a sandbox, oldest first: commands, agents' calls, requests through its gateway (allowed or refused), changed files and resource use.",
    ),
    reader(
        "list_templates",
        "List Templates",
        "Databases, brokers, emulators and tracing tools Quayside launches in one step, whether each runs here, and those launched.",
    ),
    reader(
        "list_bake_targets",
        "List Bake Targets",
        "The targets, groups and variables in a docker-bake.hcl, docker-bake.json or Compose file, as Bake reads them.",
    ),
    changer(
        "bake_targets",
        "Bake Targets",
        "Builds Bake targets or groups (none: the default group) on the active engine; each joins the build history. Asks the user first.",
        true,
    ),
    changer(
        "launch_template",
        "Launch Template",
        "Launches a template on the active engine with free ports on 127.0.0.1 and passwords Quayside keeps. Asks the user first.",
        true,
    ),
    reader(
        "propose_container_files",
        "Propose Container Files",
        "Drafts a Dockerfile, .dockerignore and compose.yaml for a project folder, with what Quayside found and checked. Writes nothing.",
    ),
    changer(
        "write_container_files",
        "Write Container Files",
        "Writes that draft into the folder, replacing files only with overwrite. Shows each diff and asks first.",
        false,
    ),
    reader("list_save_points", "List Save Points", "Save points of volumes: copies Quayside keeps on the engine, newest first, with why each was taken."),
    changer(
        "take_save_point",
        "Take Save Point",
        "Copies a volume, or every volume of an app, into a save point that restore_save_point can put back. Asks the user first.",
        false,
    ),
    Spec {
        name: "restore_save_point",
        title: "Restore Save Point",
        description: "Puts a save point (or a group's id) back over its volume, stopping the containers that use it meanwhile and keeping a save point of what was there. Asks the user first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    reader(
        "list_remote_engines",
        "List Remote Engines",
        "Engines on other computers the user added, reached over SSH: host, state, round trip and which is in use.",
    ),
    Spec {
        name: "test_remote_engine",
        title: "Test Remote Engine",
        description: "Tests one over SSH, step by step, with a fix for the first failure.",
        effect: Effect::Read,
        open_world: true,
    },
    reader(
        "glance_engines",
        "Glance at Every Engine",
        "Every engine at once, here and remote: each running one's containers, apps, CPU, memory, disk and last change, and why the others weren't read. Starts no engine.",
    ),
    reader(
        "find_on_engines",
        "Find on Every Engine",
        "Finds containers and images by name on every running engine, and says which engines it didn't search and why. Starts no engine.",
    ),
    reader(
        "helm_list",
        "List Helm Releases",
        "Helm releases in the Kubernetes context picked on Quayside's Apps page: chart and version, app version, revision, status and when each changed. Give namespace for one.",
    ),
    reader(
        "helm_history",
        "Get Helm History",
        "One Helm release's revisions, newest first, with each one's status, chart and what Helm said; the values it was given (secrets masked); and the objects it made.",
    ),
    reader(
        "get_metrics",
        "Get Kubernetes Metrics",
        "CPU and memory each node and pod uses now, from the cluster's metrics API, busiest pods first. Says so when the cluster has no metrics-server.",
    ),
    Spec {
        name: "helm_upgrade",
        title: "Upgrade Helm Release",
        description: "Upgrades a Helm release. chart is repo/chart or oci://…, since Helm doesn't record where it came from. values replaces its values; leave it out to keep them. Shows the user the changes from a dry run and asks first.",
        effect: Effect::Destroy,
        open_world: true,
    },
    Spec {
        name: "helm_rollback",
        title: "Roll Back Helm Release",
        description: "Rolls a Helm release back to an earlier revision, as helm_history lists them. Shows the user what changes and asks first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    reader(
        "get_wsl_storage",
        "Get WSL Storage",
        "Windows: each WSL disk's size on the drive, what's used inside and what compacting frees, and the memory WSL's VMs hold.",
    ),
    reader("get_resource_saver", "Get Resource Saver", "Whether the engine in use rests when idle, when it rests next, and its last rest and wake."),
    changer("rest_engine", "Rest Engine", "Stops the idle engine in use to free memory; anything that needs it wakes it. Asks the user first.", false),
    reader(
        "get_energy",
        "Get Energy Estimates",
        "Estimated watts of each engine's processes and the busiest containers, flagging engines busy with no container running.",
    ),
    reader(
        "list_dev_containers",
        "List Dev Containers",
        "Dev containers from VS Code and folders opened in Quayside: folder, state, what each is built from, features, ports, lifecycle commands, and any mistake in devcontainer.json.",
    ),
    Spec {
        name: "rebuild_dev_container",
        title: "Rebuild Dev Container",
        description: "Replaces a dev container with a new one the Dev Container CLI builds from its devcontainer.json. What changed inside the old one outside its workspace folder is lost. Asks the user first.",
        effect: Effect::Destroy,
        open_world: true,
    },
    reader(
        "convert_to_kubernetes",
        "Convert to Kubernetes",
        "An app's compose file as Kubernetes objects, and what changes meaning on the way, with options to pick in choices. With a context, a deploy_id.",
    ),
    Spec {
        name: "deploy_to_kubernetes",
        title: "Deploy to Kubernetes",
        description: "Deploys a convert_to_kubernetes result by its deploy_id. Shows the user the dry run's diff and asks first, every time.",
        effect: Effect::Destroy,
        open_world: false,
    },
    reader("check_image_allowed", "Check Image Against Policy", "Whether the organization's policy lets Quayside pull an image, why not, and if it must be signed."),
    reader(
        "list_models",
        "List Models",
        "Model servers on this computer (Ollama, Docker Model Runner, LM Studio, Foundry Local, Podman AI Lab, llama.cpp), each with its models and OpenAI-style address.",
    ),
    changer("pull_model", "Pull Model", "Pulls a model into Ollama or Docker Model Runner on this computer. Asks the user first.", true),
    reader(
        "get_stack",
        "Get Stack",
        "The stack a git worktree's compose file runs as: its app name, state and the ports its services listen on. Give a path in the worktree.",
    ),
    reader(
        "list_test_sessions",
        "List Test Sessions",
        "Testcontainers runs through Quayside's Docker API, newest first, with each one's outcome. Give session for one run's containers: when each was ready, what removed it, its ports.",
    ),
    changer("release_test_session", "Release Test Session", "Lets a run Keep Containers holds go on: its held removals reach the engine. Asks the user first.", false),
    reader(
        "list_local_domains",
        "List Local Domains",
        "Names such as web.shop.localhost that open containers through Quayside, with each one's URL, container and port, and whether HTTPS is trusted here.",
    ),
    reader(
        "list_machines",
        "List Linux Machines",
        "WSL distros, Podman machines, Lima instances and Apple's container machines here: state, disk, snapshots, what can be done.",
    ),
    changer("machine_action", "Start, Stop or Snapshot a Machine", "Starts or stops a Linux machine, or takes a snapshot of it. Asks the user first.", false),
    reader(
        "list_usb_devices",
        "List USB Devices",
        "This computer's USB devices: shared, attached to WSL or not, their paths where the active engine runs, and the containers using each.",
    ),
    changer("attach_usb_device", "Attach USB Device", "Windows: attaches a shared USB device to WSL so containers can have it. Asks the user first.", false),
    changer("detach_usb_device", "Detach USB Device", "Windows: detaches a USB device from WSL, giving it back to Windows. Asks the user first.", false),
    reader(
        "get_windows_engine",
        "Get Windows Containers",
        "Windows containers on this PC: whether they can run, each setup step, what Set Up would change, and the isolation available.",
    ),
    Spec {
        name: "check_windows_image",
        title: "Check Windows Image",
        description: "Whether a Windows image runs on this PC and how: process isolation needs its Windows build to match this PC's; Hyper-V isolation runs older builds. Reads the engine's copy, else the registry.",
        effect: Effect::Read,
        open_world: true,
    },
    reader(
        "list_mcp_servers",
        "List MCP Servers",
        "MCP servers the user added to Quayside's gateway: state, tools, last error. Run as quayside mcp --gateway, each is a toolset of <server>.<tool> tools.",
    ),
    Spec {
        name: "search_mcp_registry",
        title: "Search MCP Registry",
        description: "Searches the MCP Registry for servers to suggest. Only the user adds one, in Quayside.",
        effect: Effect::Read,
        open_world: true,
    },
];

/// The tools every connection lists from the start. The rest come in toolsets an agent loads
/// with load_toolset, so it doesn't carry all of them in its context on every turn.
pub const CORE_TOOLS: &[&str] = &[
    "get_engines",
    "get_insights",
    "list_containers",
    "inspect",
    "get_logs",
    "list_apps",
    "get_app",
    "get_events",
    "show_in_quayside",
    "start_container",
    "stop_container",
    "restart_container",
    "start_app",
    "stop_app",
    "restart_app",
];

pub struct Toolset {
    pub name: &'static str,
    pub summary: &'static str,
    pub tools: &'static [&'static str],
}

pub const TOOLSETS: &[Toolset] = &[
    Toolset {
        name: "apps",
        summary: "notes, preflight, portability, compose files and edits, apply, services, scale, open and remove apps",
        tools: &[
            "get_app_notes",
            "add_app_note",
            "get_preflight",
            "get_portability",
            "apply_app_changes",
            "restart_service",
            "rebuild_service",
            "scale_workload",
            "list_app_files",
            "read_app_file",
            "edit_app_file",
            "undo_app_file_edit",
            "remove_app",
            "open_app",
        ],
    },
    Toolset {
        name: "images",
        summary: "list, layers, efficiency, readiness, registry, packages, compare, updates, pull, remove and scan images",
        tools: &[
            "list_images",
            "get_image_history",
            "image_efficiency",
            "get_image_readiness",
            "get_registry_manifest",
            "get_image_packages",
            "compare_images",
            "check_image_updates",
            "get_image_update",
            "update_image",
            "pull_image",
            "remove_image",
            "list_scan_reports",
            "get_scan_report",
            "scan_image",
        ],
    },
    Toolset {
        name: "builds",
        summary: "build history, Dockerfile checks, rebuilds, build cache and disk use",
        tools: &["list_builds", "get_build", "check_dockerfile", "rebuild_image", "prune_build_cache", "get_disk_usage"],
    },
    Toolset {
        name: "network",
        summary: "networks and creating them, ports, network findings, request traces, Network Doctor, the proxy and mirrors",
        tools: &["list_networks", "create_network", "list_endpoints", "get_network_findings", "run_network_trace", "run_network_doctor", "get_proxy_status"],
    },
    Toolset {
        name: "system",
        summary: "volumes and their save points, container stats, GPUs, run and remove containers, run commands in them",
        tools: &[
            "list_volumes",
            "remove_volume",
            "get_container_stats",
            "get_gpus",
            "exec_in_container",
            "run_container",
            "remove_container",
            "list_save_points",
            "take_save_point",
            "restore_save_point",
        ],
    },
    Toolset {
        name: "sandbox",
        summary: "sandboxes the user made",
        tools: &["list_sandboxes", "get_sandbox", "start_sandbox", "stop_sandbox", "exec_in_sandbox", "expose_port", "get_flight_record"],
    },
    Toolset { name: "templates", summary: "databases, brokers and emulators from templates", tools: &["list_templates", "launch_template"] },
    Toolset { name: "bake", summary: "Bake files' targets, and baking them", tools: &["list_bake_targets", "bake_targets"] },
    Toolset { name: "craft", summary: "containerize a project folder", tools: &["propose_container_files", "write_container_files"] },
    Toolset { name: "timeline", summary: "what changed on an app or container, and who did it", tools: &["get_timeline"] },
    Toolset { name: "containers", summary: "rename containers, commit them to images", tools: &["rename_container", "commit_container"] },
    Toolset { name: "remote", summary: "engines on other computers", tools: &["list_remote_engines", "test_remote_engine"] },
    Toolset { name: "overview", summary: "every engine at once, and finding things on all of them", tools: &["glance_engines", "find_on_engines"] },
    Toolset { name: "logs", summary: "search logs with a query language, and log alert rules", tools: &["query_logs", "get_log_alerts"] },
    Toolset {
        name: "kubernetes",
        summary: "Helm releases (list, history, upgrade, roll back) and CPU and memory from the metrics API",
        tools: &["helm_list", "helm_history", "get_metrics", "helm_upgrade", "helm_rollback"],
    },
    Toolset { name: "wsl", summary: "WSL disks and memory", tools: &["get_wsl_storage"] },
    Toolset { name: "podman", summary: "pods, Kubernetes YAML, secrets", tools: &["list_pods", "pod_action", "generate_kube", "play_kube", "list_secrets"] },
    Toolset { name: "saver", summary: "rest the idle engine to free memory", tools: &["get_resource_saver", "rest_engine"] },
    Toolset { name: "energy", summary: "power engines and containers use, estimated", tools: &["get_energy"] },
    Toolset { name: "devcontainers", summary: "dev containers: list, rebuild", tools: &["list_dev_containers", "rebuild_dev_container"] },
    Toolset {
        name: "convert",
        summary: "an app's compose file as Kubernetes manifests, what changes, and deploying them",
        tools: &["convert_to_kubernetes", "deploy_to_kubernetes"],
    },
    Toolset { name: "organization", summary: "the registries the organization's policy allows", tools: &["check_image_allowed"] },
    Toolset { name: "models", summary: "model servers on this computer, their models and pulls", tools: &["list_models", "pull_model"] },
    Toolset { name: "stacks", summary: "the stack a git worktree runs as", tools: &["get_stack"] },
    Toolset { name: "tests", summary: "Testcontainers runs, and releasing kept ones", tools: &["list_test_sessions", "release_test_session"] },
    Toolset { name: "domains", summary: "names that open containers over HTTPS", tools: &["list_local_domains"] },
    Toolset { name: "machines", summary: "Linux machines: WSL distros, Podman, Lima", tools: &["list_machines", "machine_action"] },
    Toolset { name: "devices", summary: "USB devices: list, attach to WSL, detach", tools: &["list_usb_devices", "attach_usb_device", "detach_usb_device"] },
    Toolset {
        name: "windows",
        summary: "Windows containers' setup, and whether a Windows image runs here",
        tools: &["get_windows_engine", "check_windows_image"],
    },
    Toolset { name: "gateway", summary: "MCP servers the user added, and the MCP Registry", tools: &["list_mcp_servers", "search_mcp_registry"] },
];

pub fn toolset(name: &str) -> Option<&'static Toolset> {
    TOOLSETS.iter().find(|t| t.name == name)
}

/// Tools that belong to a Labs feature: listed, and callable, only while it's on. A feature adds
/// its tools here as it lands; they go in a toolset, never the core.
pub const LABS: &[(&str, crate::features::FeatureId)] = &[
    ("get_timeline", crate::features::FeatureId::ChangeTimeline),
    ("get_log_alerts", crate::features::FeatureId::LogAlerts),
    ("get_resource_saver", crate::features::FeatureId::ResourceSaver),
    ("rest_engine", crate::features::FeatureId::ResourceSaver),
    ("get_energy", crate::features::FeatureId::Energy),
    ("list_models", crate::features::FeatureId::LocalModels),
    ("pull_model", crate::features::FeatureId::LocalModels),
    ("get_stack", crate::features::FeatureId::ParallelStacks),
    ("release_test_session", crate::features::FeatureId::TestcontainersControl),
    ("list_local_domains", crate::features::FeatureId::LocalDomains),
    ("list_machines", crate::features::FeatureId::LinuxMachines),
    ("machine_action", crate::features::FeatureId::LinuxMachines),
    ("list_usb_devices", crate::features::FeatureId::UsbDevices),
    ("attach_usb_device", crate::features::FeatureId::UsbDevices),
    ("detach_usb_device", crate::features::FeatureId::UsbDevices),
    ("get_windows_engine", crate::features::FeatureId::WindowsContainers),
    ("check_windows_image", crate::features::FeatureId::WindowsContainers),
    ("list_mcp_servers", crate::features::FeatureId::McpGateway),
    ("search_mcp_registry", crate::features::FeatureId::McpGateway),
];

/// The Labs feature a tool belongs to, if any.
pub fn feature_of(name: &str) -> Option<crate::features::FeatureId> {
    LABS.iter().find(|(tool, _)| *tool == name).map(|(_, feature)| *feature)
}

/// Whether a tool is offered now: a Labs feature's tools need it on.
pub fn open(name: &str) -> bool {
    feature_of(name).is_none_or(crate::features::enabled)
}

/// The toolsets with something to offer now.
fn offered(open: &impl Fn(&str) -> bool) -> impl Iterator<Item = &'static Toolset> {
    TOOLSETS.iter().filter(move |t| t.tools.iter().any(|name| open(name)))
}

/// What extensions' tools cost an agent, checked when one is installed.
pub use extensions::budget as extension_budget;

/// The extensions' toolsets a connection lists: those it loaded, or every one for `--all-tools`.
#[derive(Clone, Debug, Default)]
pub struct ExtLoaded {
    pub all: bool,
    pub ids: Vec<String>,
}

impl ExtLoaded {
    pub fn has(&self, id: &str) -> bool {
        self.all || self.ids.iter().any(|i| i == id)
    }
}

/// Not in SPECS: only an MCP connection has a list to add to.
pub const LOAD_TOOLSET: &str = "load_toolset";

/// load_toolset, offering Quayside's toolsets, installed extensions' and, on a `--gateway`
/// connection, the gateway's servers not loaded yet, by name and what each offers.
fn load_toolset_tool(open: &impl Fn(&str) -> bool, ext: &[extensions::Offer], servers: &[(String, String)]) -> Tool {
    let sets: Vec<String> = offered(open)
        .map(|t| format!("{}: {}", t.name, t.summary))
        .chain(ext.iter().map(|o| format!("{}: {}", o.id, o.summary)))
        .chain(servers.iter().map(|(name, what)| format!("{name}: {what}")))
        .collect();
    let description =
        format!("Adds a group of Quayside's tools to your list and returns them. Load one when the tools you have don't cover the task. {}.", sets.join("; "));
    let names: Vec<String> =
        offered(open).map(|t| t.name.to_string()).chain(ext.iter().map(|o| o.id.clone())).chain(servers.iter().map(|(name, _)| name.clone())).collect();
    let schema =
        object(json!({ "toolsets": { "type": "array", "items": { "type": "string", "enum": names }, "minItems": 1, "uniqueItems": true } }), &["toolsets"]);
    let schema = match schema {
        Value::Object(map) => map,
        _ => JsonObject::new(),
    };
    Tool::new(LOAD_TOOLSET, description, Arc::new(schema))
        .with_title("Load Tools")
        .with_annotations(ToolAnnotations::with_title("Load Tools").read_only(true).open_world(false))
}

/// The toolsets an agent asked for, checked: Quayside's own, and installed extensions' by their
/// ids. Unknown names say which ones exist, and a toolset of a Labs feature that's off says so.
pub fn toolset_args_all(args: Option<&JsonObject>) -> Result<(Vec<&'static Toolset>, Vec<extensions::Offer>), String> {
    toolset_args_ext(args, &open, &extensions::offered())
}

#[cfg(test)]
fn toolset_args_where(args: Option<&JsonObject>, open: &impl Fn(&str) -> bool) -> Result<Vec<&'static Toolset>, String> {
    toolset_args_ext(args, open, &[]).map(|(sets, _)| sets)
}

fn toolset_args_ext(
    args: Option<&JsonObject>,
    open: &impl Fn(&str) -> bool,
    ext: &[extensions::Offer],
) -> Result<(Vec<&'static Toolset>, Vec<extensions::Offer>), String> {
    let known = || offered(open).map(|t| t.name.to_string()).chain(ext.iter().map(|o| o.id.clone())).collect::<Vec<_>>().join(", ");
    let list = args.and_then(|a| a.get("toolsets")).and_then(Value::as_array).filter(|l| !l.is_empty());
    let list = list.ok_or_else(|| format!("Give toolsets, a list of one or more of: {}.", known()))?;
    let mut sets = Vec::new();
    let mut extensions: Vec<extensions::Offer> = Vec::new();
    for item in list {
        let name = item.as_str().unwrap_or_default();
        if let Some(offer) = toolset(name).is_none().then(|| ext.iter().find(|o| o.id == name)).flatten() {
            if !extensions.iter().any(|o| o.id == offer.id) {
                extensions.push(offer.clone());
            }
            continue;
        }
        let set = toolset(name).ok_or_else(|| format!("Quayside has no toolset named {}. Toolsets: {}.", visible(name), known()))?;
        if !set.tools.iter().any(|tool| open(tool)) {
            return Err(set
                .tools
                .iter()
                .find_map(|tool| feature_of(tool))
                .map(crate::features::refusal)
                .unwrap_or_else(|| format!("The {} toolset is off.", set.name)));
        }
        if !sets.iter().any(|s: &&Toolset| s.name == set.name) {
            sets.push(set);
        }
    }
    if let Some(extra) = args.and_then(|a| a.keys().find(|k| *k != "toolsets")) {
        return Err(format!("load_toolset has no argument {}.", visible(extra)));
    }
    Ok((sets, extensions))
}

/// A core tool, or one in a loaded toolset.
pub fn listed(name: &str, loaded: &[&str]) -> bool {
    CORE_TOOLS.contains(&name) || TOOLSETS.iter().any(|t| loaded.contains(&t.name) && t.tools.contains(&name))
}

/// The tools a connection lists: the core ones and its loaded toolsets, with load_toolset while
/// any toolset is still to load. Every tool when `loaded` holds them all. A Labs feature's tools
/// are left out while it's off.
#[cfg(test)]
pub fn listed_catalog(loaded: &[&str]) -> Vec<Tool> {
    listed_catalog_with(loaded, &ExtLoaded::default(), &[])
}

/// The tools a connection lists, with the extensions' toolsets it loaded. On a `--gateway`
/// connection, load_toolset also offers `servers`, the gateway's servers it hasn't loaded.
pub fn listed_catalog_with(loaded: &[&str], ext: &ExtLoaded, servers: &[(String, String)]) -> Vec<Tool> {
    listed_catalog_ext(loaded, ext, &open, &extensions::offered(), servers)
}

#[cfg(test)]
fn listed_catalog_where(loaded: &[&str], open: &impl Fn(&str) -> bool) -> Vec<Tool> {
    listed_catalog_ext(loaded, &ExtLoaded::default(), open, &[], &[])
}

fn listed_catalog_ext(loaded: &[&str], ext: &ExtLoaded, open: &impl Fn(&str) -> bool, offers: &[extensions::Offer], servers: &[(String, String)]) -> Vec<Tool> {
    let mut tools: Vec<Tool> = SPECS.iter().filter(|s| listed(s.name, loaded) && open(s.name)).map(|s| tool(s, schema(s.name))).collect();
    for offer in offers.iter().filter(|o| ext.has(&o.id)) {
        tools.extend(offer.tools());
    }
    if offered(open).any(|t| !loaded.contains(&t.name)) || offers.iter().any(|o| !ext.has(&o.id)) || !servers.is_empty() {
        tools.push(load_toolset_tool(open, offers, servers));
    }
    tools
}

/// load_toolset's reply: the tools it added, in full, for agents that don't refresh their list.
pub fn loaded_reply_with(sets: &[&Toolset], ext: &[extensions::Offer]) -> String {
    let added: Vec<Value> = sets
        .iter()
        .flat_map(|t| t.tools.iter())
        .filter(|name| open(name))
        .filter_map(|name| spec(name))
        .map(|s| json!({ "name": s.name, "description": s.description, "inputSchema": schema(s.name) }))
        .chain(ext.iter().flat_map(|o| o.tools()).map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema })))
        .collect();
    let loaded: Vec<String> = sets.iter().map(|t| t.name.to_string()).chain(ext.iter().map(|o| o.id.clone())).collect();
    json!({ "loaded": loaded, "tools": added }).to_string()
}

/// The tools a connection handed one sandbox gets, and nothing else.
pub const BOUND_TOOLS: [&str; 6] = ["get_sandbox", "start_sandbox", "stop_sandbox", "exec_in_sandbox", "expose_port", "get_flight_record"];

/// The sandbox a handed-off connection works on, and the key it presented, checked again on every call.
pub struct Bound {
    pub id: String,
    pub key: String,
}

pub fn spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.name == name)
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

const CONTAINER: &str = "A container's name or ID, as list_containers shows.";
const APP: &str = "An app's name, as list_apps shows, or a Kubernetes app's id (k8s/<namespace>/<name>).";

fn schema(name: &str) -> Value {
    let container = || json!({ "type": "string", "description": CONTAINER });
    let sandbox = || json!({ "type": "string", "description": "A sandbox's name or id, as list_sandboxes shows." });
    let app = || json!({ "type": "string", "description": APP });
    let service = || json!({ "type": "string", "description": "A service's name in the app's compose file, or a Kubernetes workload's name, as get_app shows it." });
    let path = || json!({ "type": "string", "description": "As list_app_files shows it." });
    let build = || json!({ "type": "string", "description": "An id from list_builds." });
    let bake_path = || json!({ "type": "string", "description": "A Bake or Compose file's full path, or its folder's." });
    let image = || json!({ "type": "string", "description": "The image reference, such as nginx:latest, or its ID." });
    let tagged_image = || json!({ "type": "string", "description": "A tagged image, such as postgres:17." });
    match name {
        "get_events" => object(
            json!({
                "since_minutes": { "type": "integer", "minimum": 1, "maximum": 60, "description": "How far back. Default 10." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Default 100." }
            }),
            &[],
        ),
        "get_timeline" => object(
            json!({
                "app": { "type": "string", "description": "An app's name, as list_apps shows." },
                "container": container(),
                "hours": { "type": "integer", "minimum": 1, "maximum": 720, "description": "How far back. Default 24." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Default 50." }
            }),
            &[],
        ),
        "show_in_quayside" => object(
            json!({
                "page": { "type": "string", "enum": SHOW_PAGES },
                "id": { "type": "string", "description": "One item on that page, as the list tools name it." }
            }),
            &["page"],
        ),
        "exec_in_container" => object(
            json!({
                "container": container(),
                "command": { "type": "array", "minItems": 1, "maxItems": 64, "items": { "type": "string" }, "description": "Like [\"cat\", \"/etc/hosts\"]." },
                "workdir": { "type": "string", "description": "Default: the container's." },
                "user": { "type": "string", "description": "Default: the container's." },
                "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "description": "Default 30." },
                "debug": { "type": "boolean", "description": "Run it with BusyBox's tools, for a container without a shell or the program. The result's debug.filesAt says where the container's files are." }
            }),
            &["container", "command"],
        ),
        "get_sandbox" | "start_sandbox" | "stop_sandbox" => object(json!({ "sandbox": sandbox() }), &["sandbox"]),
        "launch_template" => object(
            json!({
                "template": { "type": "string", "description": "An id from list_templates." },
                "name": { "type": "string", "description": "Default: the next free one." },
                "keep_data": { "type": "boolean", "description": "Default true." }
            }),
            &["template"],
        ),
        "test_remote_engine" => object(json!({ "engine": { "type": "string", "description": "A name from list_remote_engines." } }), &["engine"]),
        "find_on_engines" => {
            object(json!({ "text": { "type": "string", "minLength": 1, "maxLength": 100, "description": "Part of a name, such as postgres." } }), &["text"])
        }
        "pull_model" => object(
            json!({
                "model": { "type": "string", "description": "As the server names it: llama3.2:1b for Ollama, ai/smollm2 for Model Runner." },
                "server": { "type": "string", "enum": ["ollama", "model-runner"] }
            }),
            &["model", "server"],
        ),
        "propose_container_files" | "write_container_files" => {
            let mut properties = json!({ "folder": { "type": "string" }, "base": { "type": "string" }, "port": { "type": "integer" } });
            if name == "write_container_files" {
                properties["overwrite"] = json!({ "type": "boolean" });
            }
            object(properties, &["folder"])
        }
        "create_network" => object(
            json!({
                "name": { "type": "string" },
                "subnet": { "type": "string", "description": "IPv4, like 172.22.0.0/24, or \"free\". Default: the engine picks." },
                "gateway": { "type": "string" },
                "internal": { "type": "boolean", "description": "No way out to the internet or this computer." },
                "ipv6": { "type": "boolean" },
                "labels": { "type": "object", "maxProperties": 64, "additionalProperties": { "type": "string" } }
            }),
            &["name"],
        ),
        "helm_list" => object(json!({ "namespace": { "type": "string", "description": "Default: every namespace." } }), &[]),
        "helm_history" => object(json!({ "release": { "type": "string" }, "namespace": { "type": "string" } }), &["release", "namespace"]),
        "get_metrics" => object(
            json!({
                "namespace": { "type": "string", "description": "Pods in this namespace only." },
                "top": { "type": "integer", "minimum": 1, "maximum": 200, "description": "How many pods. Default 20." }
            }),
            &[],
        ),
        "helm_upgrade" => object(
            json!({
                "release": { "type": "string" },
                "namespace": { "type": "string" },
                "chart": { "type": "string", "description": "Like bitnami/redis or oci://registry-1.docker.io/bitnamicharts/redis." },
                "version": { "type": "string", "description": "Default: the newest." },
                "values": { "type": "object", "description": "All the release's values, as Helm's -f takes them." }
            }),
            &["release", "namespace", "chart"],
        ),
        "helm_rollback" => object(
            json!({ "release": { "type": "string" }, "namespace": { "type": "string" }, "revision": { "type": "integer", "minimum": 1 } }),
            &["release", "namespace", "revision"],
        ),
        "convert_to_kubernetes" => object(
            json!({
                "app": { "type": "string" },
                "context": { "type": "string", "description": "A kubectl context, or quayside." },
                "namespace": { "type": "string" },
                "choices": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Item id to option id." },
                "registry": { "type": "string" },
                "yaml": { "type": "boolean" }
            }),
            &["app"],
        ),
        "deploy_to_kubernetes" => object(json!({ "deploy_id": { "type": "string" } }), &["deploy_id"]),
        "exec_in_sandbox" => object(
            json!({
                "sandbox": sandbox(),
                "command": { "type": "array", "minItems": 1, "maxItems": 64, "items": { "type": "string" }, "description": "Like [\"sh\", \"-c\", \"pwd; ls\"]." },
                "workdir": { "type": "string", "description": "A full path inside the sandbox. Default: the image's." },
                "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 3600, "description": "Default 300." }
            }),
            &["sandbox", "command"],
        ),
        "expose_port" => object(
            json!({
                "sandbox": sandbox(),
                "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                "host_port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Default: the same." }
            }),
            &["sandbox", "port"],
        ),
        "get_flight_record" => object(
            json!({
                "sandbox": sandbox(),
                "since_minutes": { "type": "integer", "minimum": 1, "maximum": 10080 },
                "kinds": { "type": "array", "items": { "type": "string", "enum": ["command", "tool", "egress", "files", "sample", "note"] } },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Newest events. Default 50." }
            }),
            &["sandbox"],
        ),
        "run_container" => object(
            json!({
                "image": image(),
                "name": { "type": "string" },
                "command": { "type": "array", "maxItems": 64, "items": { "type": "string" }, "description": "Separate arguments." },
                "ports": { "type": "array", "maxItems": 20, "items": {
                    "type": "object",
                    "properties": {
                        "container_port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                        "host_port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Default: container_port." },
                        "protocol": { "type": "string", "enum": ["tcp", "udp"] }
                    },
                    "required": ["container_port"],
                    "additionalProperties": false
                } },
                "env": { "type": "object", "maxProperties": 50, "additionalProperties": { "type": "string" }, "description": "By name." },
                "volumes": { "type": "array", "maxItems": 20, "items": {
                    "type": "object",
                    "properties": {
                        "volume": { "type": "string", "description": "A volume name." },
                        "target": { "type": "string", "description": "A path in the container." },
                        "read_only": { "type": "boolean" }
                    },
                    "required": ["volume", "target"],
                    "additionalProperties": false
                } },
                "network": { "type": "string" },
                "restart": { "type": "string", "enum": ["no", "on-failure", "unless-stopped", "always"] },
                "memory_mb": { "type": "integer", "minimum": 6, "maximum": 1048576 },
                "cpus": { "type": "number", "exclusiveMinimum": 0, "maximum": 1024 },
                "gpus": { "type": "string", "enum": ["all"] },
                "devices": { "type": "array", "maxItems": 10, "items": { "type": "string" }, "description": "Paths from list_usb_devices." }
            }),
            &["image"],
        ),
        "open_app" => object(json!({ "path": { "type": "string", "description": "The compose file's full path, or its folder's." } }), &["path"]),
        "get_insights" => object(
            json!({ "severity": { "type": "string", "enum": ["problem", "warning", "info"], "description": "Only insights this serious or more. Default info (all)." } }),
            &[],
        ),
        "get_container_stats" => object(json!({ "container": container(), "app": app() }), &[]),
        "list_builds" => object(json!({ "limit": { "type": "integer", "minimum": 1, "maximum": MAX_BUILDS, "description": "How many recent builds. Default 10." } }), &[]),
        "get_build" => object(json!({ "id": build() }), &["id"]),
        "rebuild_image" => object(json!({ "build": build() }), &["build"]),
        "list_bake_targets" => object(json!({ "path": bake_path() }), &["path"]),
        "bake_targets" => object(
            json!({
                "path": bake_path(),
                "targets": { "type": "array", "items": { "type": "string" }, "description": "Targets or groups from list_bake_targets." },
                "no_cache": { "type": "boolean", "description": "Run every step again. Default false." }
            }),
            &["path"],
        ),
        "get_image_history" | "image_efficiency" | "get_image_readiness" | "remove_image" => object(json!({ "image": image() }), &["image"]),
        "get_registry_manifest" => object(
            json!({
                "reference": { "type": "string", "description": "An image reference with a tag or digest, such as alpine:3.20, ghcr.io/owner/app:1.0 or mcr.microsoft.com/dotnet/runtime@sha256:…." },
                "platform": { "type": "string", "description": "The platform to describe when the image has several, such as linux/arm64. Default: this PC's." }
            }),
            &["reference"],
        ),
        "get_image_packages" => object(
            json!({
                "image": image(),
                "type": { "type": "string", "description": "Only this package type, as Syft names it: apk, deb, rpm, npm, python, dotnet, go-module, rust-crate, java-archive, binary..." },
                "query": { "type": "string", "description": "Only packages whose name contains this." },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_PACKAGES, "description": "How many packages to include. Default 200." }
            }),
            &["image"],
        ),
        "compare_images" => object(
            json!({
                "image": { "type": "string", "description": "The image to compare from, such as the older build: a reference like app:1.0, or its ID." },
                "other": { "type": "string", "description": "The image to compare it with, such as the newer build: a reference or ID." }
            }),
            &["image", "other"],
        ),
        "remove_volume" => object(json!({ "volume": { "type": "string", "description": "The volume's name, as list_volumes or get_disk_usage shows it." } }), &["volume"]),
        "list_app_files" => object(json!({ "app": app(), "build": build() }), &[]),
        "read_app_file" | "undo_app_file_edit" | "check_dockerfile" => object(json!({ "app": app(), "build": build(), "path": path() }), &["path"]),
        "edit_app_file" => object(
            json!({
                "app": app(),
                "build": build(),
                "path": path(),
                "edits": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 20,
                    "description": "The changes, applied in order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "find": { "type": "string", "description": "Lines copied exactly from the file, with their indentation; just long enough to be unique." },
                            "replace": { "type": "string", "description": "The lines that replace them. Keep any [redacted] exactly as it appears." }
                        },
                        "required": ["find", "replace"],
                        "additionalProperties": false
                    }
                }
            }),
            &["path", "edits"],
        ),
        "restart_service" | "rebuild_service" => object(json!({ "app": app(), "service": service() }), &["app", "service"]),
        "scale_workload" => object(
            json!({
                "app": { "type": "string", "description": "A Kubernetes app's id (k8s/<namespace>/<name>), as list_apps shows it." },
                "workload": { "type": "string", "description": "A Deployment's or StatefulSet's name in the app, as get_app shows it." },
                "replicas": { "type": "integer", "minimum": 0, "maximum": 1000, "description": "How many pods it should run." }
            }),
            &["app", "workload", "replicas"],
        ),
        "list_containers" => object(
            json!({ "app": { "type": "string", "description": "Only this app's containers." }, "running": { "type": "boolean", "description": "Only running containers." } }),
            &[],
        ),
        "inspect" => object(
            json!({ "kind": { "type": "string", "enum": ["container", "image", "volume", "network"] }, "id": { "type": "string", "description": "Its name or ID." } }),
            &["kind", "id"],
        ),
        "get_logs" => object(
            json!({ "container": container(), "app": app(), "tail": { "type": "integer", "minimum": 1, "maximum": MAX_TAIL, "description": "How many recent lines per container. Default 100; an app without tail gives its newest 200 lines." } }),
            &[],
        ),
        "query_logs" => object(
            json!({
                "container": container(),
                "app": { "type": "string", "description": "An app's name, as list_apps shows." },
                "query": { "type": "string", "description": "Like level>=error -health, or req.url:/checkout responseTime>500." },
                "tail": { "type": "integer", "minimum": 1, "maximum": MAX_QUERY_TAIL, "description": "Lines read per container. Default 2000." },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_QUERY_ENTRIES, "description": "The newest matching entries to return. Default 50." }
            }),
            &["query"],
        ),
        "get_app" | "get_app_notes" | "get_preflight" | "apply_app_changes" | "stop_app" | "restart_app" => object(json!({ "app": app() }), &["app"]),
        "start_app" => {
            object(json!({ "app": { "type": "string", "description": format!("{APP} Or a path in a git worktree, for that worktree's stack.") } }), &["app"])
        }
        "get_stack" => object(json!({ "path": { "type": "string", "description": "A folder or compose file in the worktree, as a full path." } }), &["path"]),
        "add_app_note" => object(json!({ "app": app(), "text": { "type": "string", "maxLength": crate::notes::MAX_TEXT } }), &["app", "text"]),
        "remove_app" => object(
            json!({ "app": app(), "remove_volumes": { "type": "boolean", "description": "Also delete the app's volumes and all data in them. Default false." } }),
            &["app"],
        ),
        "get_network_findings" => object(json!({ "container": container(), "app": app() }), &[]),
        "get_portability" => object(
            json!({ "app": app(), "container": container(), "engine": { "type": "string", "description": "Only this engine: wslc, docker, podman, apple or a remote engine's name." } }),
            &[],
        ),
        "list_endpoints" => object(json!({ "port": { "type": "integer", "minimum": 1, "maximum": 65535 } }), &[]),
        "get_scan_report" => object(
            json!({ "image": { "type": "string", "description": "The image reference, such as nginx:latest." }, "limit": { "type": "integer", "minimum": 1, "maximum": MAX_VULNERABILITIES, "description": "How many findings to include, most severe first. Default 50." } }),
            &["image"],
        ),
        "start_container" | "stop_container" | "restart_container" => object(json!({ "container": container() }), &["container"]),
        "rename_container" => object(json!({ "container": container(), "name": { "type": "string" } }), &["container", "name"]),
        "pod_action" => {
            object(json!({ "pod": { "type": "string" }, "action": { "type": "string", "enum": ["start", "stop", "restart"] } }), &["pod", "action"])
        }
        "generate_kube" => object(
            json!({ "names": { "type": "array", "items": { "type": "string" }, "maxItems": 16, "description": "Containers or pods." }, "service": { "type": "boolean" } }),
            &["names"],
        ),
        "play_kube" => object(
            json!({ "yaml": { "type": "string" }, "replace": { "type": "boolean", "description": "Remove pods it makes again first. Default false." } }),
            &["yaml"],
        ),
        "commit_container" => object(
            json!({
                "container": container(),
                "image": { "type": "string", "description": "Like web:debug." },
                "message": { "type": "string", "maxLength": 1000 },
                "author": { "type": "string", "maxLength": 200 },
                "pause": { "type": "boolean", "description": "Pause it meanwhile. Default true." }
            }),
            &["container", "image"],
        ),
        "remove_container" => object(
            json!({ "container": container(), "force": { "type": "boolean", "description": "Stop it first if it's running. Default false." } }),
            &["container"],
        ),
        "pull_image" => object(json!({ "reference": { "type": "string", "description": "The image to pull, such as nginx:1.27 or ghcr.io/owner/app:tag." } }), &["reference"]),
        "run_network_trace" => object(
            json!({
                "from": { "type": "string", "description": "The running container the request starts in." },
                "to": { "type": "string", "description": "A container or service name, host:port, or URL. Add /udp for UDP, like dns:53/udp." },
                "port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "The port, when `to` doesn't include one." },
                "allow_helper_pull": { "type": "boolean", "description": "Pull Quayside's small helper image if the engine doesn't have it. Default false." }
            }),
            &["from", "to"],
        ),
        "run_network_doctor" => object(
            json!({
                "to": { "type": "string", "description": "A host, host:port or URL on the internet. Default registry-1.docker.io." },
                "from": { "type": "string", "description": "A running container to start in. Default: a new container." },
                "allow_helper_pull": { "type": "boolean", "description": "Pull the helper image if the engine lacks it. Default false." }
            }),
            &[],
        ),
        "scan_image" => object(
            json!({ "image": { "type": "string", "description": "The image reference, such as nginx:latest." }, "scanner": { "type": "string", "enum": ["trivy", "grype"], "description": "One scanner only; every installed one when left out." } }),
            &["image"],
        ),
        "list_save_points" => object(json!({ "volume": { "type": "string" } }), &[]),
        "take_save_point" => object(
            json!({
                "volume": { "type": "string" },
                "app": { "type": "string", "description": "Instead of volume: all of an app's volumes." },
                "hold": { "type": "string", "enum": ["running", "paused", "stopped"], "description": "What their containers do meanwhile. Default running." }
            }),
            &[],
        ),
        "restore_save_point" => object(json!({ "save_point": { "type": "string", "description": "An id or group from list_save_points." } }), &["save_point"]),
        "check_image_updates" => object(
            json!({
                "images": { "type": "array", "items": { "type": "string" }, "maxItems": 200, "description": "Only these tags, such as postgres:17. Default: all." },
                "force": { "type": "boolean", "description": "Ask registries again, ignoring the last 6 hours' answers." }
            }),
            &[],
        ),
        "get_image_update" => object(json!({ "image": tagged_image() }), &["image"]),
        "check_image_allowed" => object(json!({ "image": { "type": "string", "description": "Such as redis:7 or ghcr.io/owner/app:tag." } }), &["image"]),
        "check_windows_image" => {
            object(json!({ "image": { "type": "string", "description": "Like mcr.microsoft.com/windows/nanoserver:ltsc2022." } }), &["image"])
        }
        "search_mcp_registry" => object(
            json!({
                "query": { "type": "string", "description": "Words in a server's name, such as github or postgres." },
                "cursor": { "type": "string", "description": "next from the last page." }
            }),
            &["query"],
        ),
        "update_image" => {
            object(json!({ "image": tagged_image(), "recreate": { "type": "boolean", "description": "Recreate its containers. Default true." } }), &["image"])
        }
        "rebuild_dev_container" => object(
            json!({
                "dev_container": { "type": "string", "description": "An id, name or folder from list_dev_containers." },
                "no_cache": { "type": "boolean", "description": "Build without the cache. Default false." }
            }),
            &["dev_container"],
        ),
        "list_test_sessions" => object(json!({ "session": { "type": "string", "description": "A run's folder name or id." } }), &[]),
        "release_test_session" => object(json!({ "session": { "type": "string", "description": "A run's folder name or id." } }), &["session"]),
        "machine_action" => object(
            json!({
                "machine": { "type": "string", "description": "An id or name from list_machines." },
                "action": { "type": "string", "enum": ["start", "stop", "snapshot"] },
                "note": { "type": "string", "maxLength": 200, "description": "For a snapshot." }
            }),
            &["machine", "action"],
        ),
        "attach_usb_device" | "detach_usb_device" => object(
            json!({ "bus_id": { "type": "string", "pattern": "^[1-9][0-9]?-[1-9][0-9]?$", "description": "From list_usb_devices, like 2-1." } }),
            &["bus_id"],
        ),
        _ => object(json!({}), &[]),
    }
}

/// A tool's input schema, as `tools/list` gives it.
pub fn input_schema(name: &str) -> Value {
    schema(name)
}

fn tool(s: &Spec, schema: Value) -> Tool {
    let schema = match schema {
        Value::Object(map) => map,
        _ => JsonObject::new(),
    };
    let annotations = ToolAnnotations::with_title(s.title).read_only(s.effect == Effect::Read).open_world(s.open_world);
    let annotations = if s.effect == Effect::Read { annotations } else { annotations.destructive(s.effect == Effect::Destroy) };
    Tool::new(s.name, s.description, Arc::new(schema)).with_title(s.title).with_annotations(annotations)
}

/// Every tool, as `--all-tools` lists them.
#[cfg(test)]
pub fn catalog() -> Vec<Tool> {
    SPECS.iter().map(|s| tool(s, schema(s.name))).collect()
}

/// The tools for a connection handed one sandbox. They name no sandbox: they work on that one.
pub fn bound_catalog() -> Vec<Tool> {
    SPECS
        .iter()
        .filter(|s| BOUND_TOOLS.contains(&s.name))
        .map(|s| {
            let mut schema = schema(s.name);
            if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                properties.remove("sandbox");
            }
            if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
                required.retain(|r| r != "sandbox");
            }
            tool(s, schema)
        })
        .collect()
}

// ───────────── Resources ─────────────

const RESOURCES: &[(&str, &str, &str, &str)] = &[
    ("quayside://engines", "engines", "Engines", "get_engines"),
    ("quayside://insights", "insights", "Insights", "get_insights"),
    ("quayside://events", "events", "Recent Events", "get_events"),
    ("quayside://containers", "containers", "Containers", "list_containers"),
    ("quayside://images", "images", "Images", "list_images"),
    ("quayside://volumes", "volumes", "Volumes", "list_volumes"),
    ("quayside://networks", "networks", "Networks", "list_networks"),
    ("quayside://apps", "apps", "Apps", "list_apps"),
    ("quayside://network/findings", "network-findings", "Network Findings", "get_network_findings"),
    ("quayside://security/reports", "scan-reports", "Scan Reports", "list_scan_reports"),
];

const TEMPLATES: &[(&str, &str, &str)] = &[
    ("quayside://containers/{container}", "container", "A container's details"),
    ("quayside://containers/{container}/logs", "container-logs", "A container's recent logs"),
    ("quayside://apps/{app}", "app", "An app's model and graph"),
    ("quayside://apps/{app}/logs", "app-logs", "An app's recent logs"),
    ("quayside://apps/{app}/preflight", "app-preflight", "An app's preflight findings"),
    ("quayside://images/{image}/scan", "image-scan", "An image's saved scan report"),
];

pub fn resources() -> Vec<Resource> {
    RESOURCES
        .iter()
        .map(|(uri, name, title, tool)| {
            let description = spec(tool).map(|s| s.description).unwrap_or_default();
            Resource::new(*uri, *name).with_title(*title).with_description(description).with_mime_type("application/json")
        })
        .collect()
}

pub fn templates() -> Vec<ResourceTemplate> {
    TEMPLATES.iter().map(|(uri, name, title)| ResourceTemplate::new(*uri, *name).with_title(*title).with_mime_type("application/json")).collect()
}

/// `%2F` → `/`; anything malformed is refused rather than guessed.
fn percent_decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|s| !s.is_empty())
}

/// The read tool and arguments behind a resource URI. Only read tools are reachable this way.
pub fn resource_call(uri: &str) -> Option<(&'static str, Value)> {
    if let Some((_, _, _, tool)) = RESOURCES.iter().find(|(u, ..)| *u == uri) {
        return Some((tool, json!({})));
    }
    let path = uri.strip_prefix("quayside://")?;
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["containers", c] => Some(("inspect", json!({ "kind": "container", "id": percent_decode(c)? }))),
        ["containers", c, "logs"] => Some(("get_logs", json!({ "container": percent_decode(c)? }))),
        ["apps", a] => Some(("get_app", json!({ "app": percent_decode(a)? }))),
        ["apps", a, "logs"] => Some(("get_logs", json!({ "app": percent_decode(a)? }))),
        ["apps", a, "preflight"] => Some(("get_preflight", json!({ "app": percent_decode(a)? }))),
        ["images", i, "scan"] => Some(("get_scan_report", json!({ "image": percent_decode(i)? }))),
        _ => None,
    }
}

// ───────────── Calls ─────────────

/// Sends one progress message to the agent.
pub type Progress = Arc<dyn Fn(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;

/// One connected agent's call.
pub struct Ctx {
    pub host: Arc<dyn Host>,
    pub session: u64,
    /// The agent's name from its MCP client.
    pub client: String,
    pub grants: Arc<Mutex<Grants>>,
    /// Tells the agent what's happening while a call waits, when it asked for progress.
    pub progress: Progress,
    /// The one sandbox this connection was handed, when it was.
    pub bound: Option<Arc<Bound>>,
}

/// How an action came to run, or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Allowed,
    AllowedForSession,
    /// Allowed earlier for this session, so not asked again.
    Remembered,
    Denied,
    TimedOut,
    /// Allowed without asking: the user set the engine or cluster to allow changes.
    Policy,
    /// Refused without asking: the user set the engine or cluster to read only.
    ReadOnly,
}

impl Consent {
    pub fn label(self) -> &'static str {
        match self {
            Consent::Allowed => "Allowed by you",
            Consent::AllowedForSession => "Allowed for this session",
            Consent::Remembered => "Allowed earlier this session",
            Consent::Denied => "Denied by you",
            Consent::TimedOut => "Not answered in time",
            Consent::Policy => "Allowed by your policy",
            Consent::ReadOnly => "Refused by your policy",
        }
    }
}

pub struct Outcome {
    /// What the agent reads: the result, or what went wrong.
    pub result: Result<String, String>,
    pub consent: Option<Consent>,
}

enum Stop {
    Invalid(String),
    Engine(EngineError),
    Refused(Consent),
}

impl From<EngineError> for Stop {
    fn from(e: EngineError) -> Self {
        Stop::Engine(e)
    }
}

fn truncate(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

impl Stop {
    fn message(self) -> String {
        match self {
            Stop::Invalid(m) => m,
            Stop::Engine(EngineError::Command { message, detail: Some(detail) }) if !detail.trim().is_empty() && detail.trim() != message.trim() => {
                redact::line(&truncate(format!("{message}\n{}", detail.trim()), 2000))
            }
            Stop::Engine(e) => redact::line(&e.to_string()),
            Stop::Refused(Consent::TimedOut) => {
                "Nobody answered in Quayside before the request timed out, so nothing was done. Ask the user to look at Quayside, then try again.".into()
            }
            Stop::Refused(_) => "The user declined this in Quayside, so nothing was done. Don't try again unless they ask you to.".into(),
        }
    }
}

pub async fn call(ctx: &Ctx, name: &str, args: Option<JsonObject>) -> Outcome {
    if needs_engine(name)
        && let Err(why) = ctx.host.engine_needed(&ctx.client).await
    {
        return Outcome { result: Err(why), consent: None };
    }
    let mut consent = None;
    let result = dispatch(ctx, name, Value::Object(args.unwrap_or_default()), &mut consent).await;
    Outcome { result: result.map_err(Stop::message), consent }
}

/// Whether a tool reaches the engine, so a resting one wakes first. These read Quayside's own
/// records, the registry or nothing at all.
fn needs_engine(name: &str) -> bool {
    !matches!(
        name,
        "get_engines"
            | "show_in_quayside"
            | "get_events"
            | "get_app_notes"
            | "list_builds"
            | "get_build"
            | "check_dockerfile"
            | "get_registry_manifest"
            | "list_scan_reports"
            | "propose_container_files"
            | "list_remote_engines"
            | "test_remote_engine"
            | "glance_engines"
            | "find_on_engines"
            | "get_resource_saver"
            | "rest_engine"
            | "list_machines"
            | "machine_action"
            | "list_usb_devices"
            | "detach_usb_device"
            | "get_windows_engine"
            | "check_windows_image"
            | "list_mcp_servers"
            | "search_mcp_registry"
    )
}

/// Only read tools: what `resources/read` may run.
pub async fn read(ctx: &Ctx, name: &str, args: Value) -> Result<String, String> {
    if spec(name).is_none_or(|s| s.effect != Effect::Read) {
        return Err(format!("{name} isn't a read tool."));
    }
    if needs_engine(name) {
        ctx.host.engine_needed(&ctx.client).await?;
    }
    let mut consent = None;
    dispatch(ctx, name, args, &mut consent).await.map_err(Stop::message)
}

/// Masks secrets, then serializes compactly within the size cap.
fn render(mut value: Value) -> String {
    redact::json(&mut value);
    bounded(value.to_string())
}

/// A result within the size cap, saying so when it was cut.
fn bounded(text: String) -> String {
    if text.len() > MAX_RESULT_CHARS {
        return format!("{}\n(Cut at {} KB. Ask for less, such as a smaller tail or one app.)", truncate(text, MAX_RESULT_CHARS), MAX_RESULT_CHARS >> 10);
    }
    text
}

fn capped<T: Serialize>(mut items: Vec<T>, max: usize) -> Value {
    let omitted = items.len().saturating_sub(max);
    items.truncate(max);
    let mut value = json!(items);
    if omitted > 0 && let Value::Array(list) = &mut value {
        list.push(json!({ "omitted": omitted }));
    }
    value
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, Stop> {
    serde_json::from_value(args).map_err(|e| Stop::Invalid(format!("The arguments aren't valid: {e}.")))
}

/// A name or ID passed to the engine: never a flag, never a control character, never a character
/// that reorders or hides text in the prompt the user reads.
fn operand(value: &str, what: &str) -> Result<String, Stop> {
    Ok(checked_operand(value, what)?)
}

/// `operand` for callers outside this module.
pub(crate) fn checked_operand(value: &str, what: &str) -> EngineResult<String> {
    if value.chars().any(spoofs) {
        return Err(EngineError::InvalidInput(format!("That {what} has invisible or text-reordering characters.")));
    }
    cli::operand(value, what)
}

/// Bidirectional overrides and isolates, and zero-width characters: they can make a prompt read
/// differently from what it does.
fn spoofs(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200B}'..='\u{200F}' | '\u{FEFF}')
}

/// Text for a prompt, with any character that `spoofs` written out as `\u{XXXX}`.
fn visible(text: &str) -> String {
    if !text.chars().any(spoofs) {
        return text.to_string();
    }
    text.chars().map(|c| if spoofs(c) { format!("\\u{{{:04X}}}", c as u32) } else { c.to_string() }).collect()
}

/// Registries anyone may read from without asking: Docker Hub, Microsoft's, GitHub's and Quay.
const PUBLIC_REGISTRIES: [&str; 4] = ["docker.io", "mcr.microsoft.com", "ghcr.io", "quay.io"];

/// Whether reading from `registry` needs the user's approval: an agent could be steered into
/// sending data out through a registry or repository name, so only well-known public registries
/// and ones the engine's images already come from answer at once.
fn registry_needs_approval(registry: &str, local: &[String]) -> bool {
    !PUBLIC_REGISTRIES.iter().any(|r| r.eq_ignore_ascii_case(registry)) && !local.iter().any(|r| r.eq_ignore_ascii_case(registry))
}

/// Asks before an agent's read reaches a registry that isn't public and that none of the engine's
/// images come from.
async fn approve_registry_read(ctx: &Ctx, spec: &Spec, reference: &str, consent: &mut Option<Consent>) -> Result<(), Stop> {
    let registry = crate::layers::remote::parse_reference(reference)?.registry;
    if PUBLIC_REGISTRIES.contains(&registry.as_str()) {
        return Ok(());
    }
    let backend = ctx.host.backend()?;
    if registry_needs_approval(&registry, &local_registries(&backend).await?) {
        let title = format!("Read {reference} from {registry}?");
        let detail = format!(
            "{registry} isn't a registry any image on {} comes from. The agent will contact it to read {reference}'s manifest.",
            backend.kind.display_name()
        );
        ask_with(ctx, spec, backend.kind, &confirm::registry_scope(&registry), title, detail, None, consent).await?;
    }
    Ok(())
}

/// An image reference: the characters a registry allows, nothing a shell or the engine would read differently.
pub fn image_reference(value: &str) -> Result<String, String> {
    let v = cli::operand(value, "image reference").map_err(|e| e.to_string())?;
    let ok_chars = v.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:@".contains(c));
    if !ok_chars || !v.starts_with(|c: char| c.is_ascii_alphanumeric()) || v.ends_with(['/', ':', '@']) || v.contains("//") {
        return Err(format!("{v} isn't an image reference. Use a name like nginx:1.27 or ghcr.io/owner/app:tag."));
    }
    Ok(v)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InsightsArgs {
    severity: Option<crate::insights::Severity>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContainerArgs {
    container: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveContainerArgs {
    container: String,
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameArgs {
    container: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitArgs {
    container: String,
    image: String,
    message: Option<String>,
    author: Option<String>,
    pause: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListContainersArgs {
    app: Option<String>,
    #[serde(default)]
    running: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectArgs {
    kind: ObjectType,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogsArgs {
    container: Option<String>,
    app: Option<String>,
    tail: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppArgs {
    app: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveAppArgs {
    app: String,
    #[serde(default)]
    remove_volumes: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopeArgs {
    container: Option<String>,
    app: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportArgs {
    image: String,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PullArgs {
    reference: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryArgs {
    reference: String,
    platform: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TraceArgs {
    from: String,
    to: String,
    port: Option<u16>,
    #[serde(default)]
    allow_helper_pull: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoctorArgs {
    to: Option<String>,
    from: Option<String>,
    #[serde(default)]
    allow_helper_pull: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanArgs {
    image: String,
    scanner: Option<ScannerKind>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildsArgs {
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildArgs {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilesArgs {
    app: Option<String>,
    build: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileArgs {
    app: Option<String>,
    build: Option<String>,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditArg {
    find: String,
    replace: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditFileArgs {
    app: Option<String>,
    build: Option<String>,
    path: String,
    edits: Vec<EditArg>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageArgs {
    image: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatesArgs {
    #[serde(default)]
    images: Option<Vec<String>>,
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateArgs {
    image: String,
    #[serde(default)]
    recreate: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackagesArgs {
    image: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    query: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareArgs {
    image: String,
    other: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VolumeArgs {
    volume: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RebuildArgs {
    build: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceArgs {
    app: String,
    service: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScaleArgs {
    app: String,
    workload: String,
    replicas: u32,
}

/// The most pods scale_workload sets, as its schema says.
const MAX_REPLICAS: u32 = 1000;

/// A tool's work, boxed so that whatever awaits it holds only a pointer.
type ToolFuture<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, Stop>> + Send + 'a>>;

/// Builds a tool's future in a frame of its own and boxes it. Debug builds give every temporary of
/// every branch a slot in its function's frame, so a `dispatch` that awaited each tool in place
/// took 1.6 MiB of a runtime thread's 2 MiB stack before any tool ran. `Box::pin(tool(..))` alone
/// doesn't help: `tool(..)` is still built in the caller's frame first.
fn boxed<'a, F, Fut>(make: F) -> ToolFuture<'a>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String, Stop>> + Send + 'a,
{
    Box::pin(make())
}

fn refused<'a>(stop: Stop) -> ToolFuture<'a> {
    Box::pin(std::future::ready(Err(stop)))
}

/// Each tool's work. Every arm is `boxed(move || async move { .. })`, or a toolset's own function
/// that returns a `ToolFuture`, so that no tool's future is built in this frame.
fn dispatch<'a>(ctx: &'a Ctx, name: &'a str, args: Value, consent: &'a mut Option<Consent>) -> ToolFuture<'a> {
    if extensions::owns(name) {
        return extensions::dispatch(ctx, name, args, consent);
    }
    let Some(spec) = spec(name) else {
        return refused(Stop::Invalid(format!("Quayside has no tool named {name}.")));
    };
    if let Some(feature) = feature_of(name).filter(|f| !crate::features::enabled(*f)) {
        return refused(Stop::Invalid(crate::features::refusal(feature)));
    }
    match name {
        "get_engines" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            engines(ctx).await.map(render)
        }),
        "get_insights" => boxed(move || async move { insights(ctx, parse(args)?).await.map(render) }),
        "list_containers" => boxed(move || async move { list_containers(ctx, parse(args)?).await.map(render) }),
        "list_images" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "images": capped(backend.images().await?, MAX_ITEMS) })))
        }),
        "list_volumes" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "volumes": capped(backend.volumes().await?, MAX_ITEMS) })))
        }),
        "list_networks" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "networks": capped(backend.networks().await?, MAX_ITEMS) })))
        }),
        "list_endpoints" => boxed(move || async move { list_endpoints(ctx, parse(args)?).await.map(render) }),
        "inspect" => boxed(move || async move {
            let a: InspectArgs = parse(args)?;
            let id = operand(&a.id, "name or ID")?;
            Ok(render(ctx.host.backend()?.inspect(a.kind, &id).await?))
        }),
        "get_logs" => boxed(move || async move { logs(ctx, parse(args)?).await.map(render) }),
        "list_apps" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            list_apps(ctx).await.map(render)
        }),
        "get_app" => boxed(move || async move {
            let a: AppArgs = parse(args)?;
            if is_kube(&a.app) {
                return Ok(render(json!(kube_app(ctx, &a.app).await?.1)));
            }
            let backend = ctx.host.backend()?;
            Ok(render(json!(find_app(ctx, &backend, &a.app).await?)))
        }),
        "get_app_notes" => boxed(move || async move {
            let a: AppArgs = parse(args)?;
            let (app, engine) = notes_target(ctx, &a.app)?;
            let notes: Vec<Value> = crate::notes::list(&ctx.host.data_dir(), engine, &app).iter().map(note_json).collect();
            Ok(render(json!({ "app": app, "notes": notes })))
        }),
        "add_app_note" => boxed(move || async move { add_app_note(ctx, spec, parse(args)?, consent).await }),
        "get_preflight" => boxed(move || async move { preflight(ctx, parse(args)?).await.map(render) }),
        "get_portability" => boxed(move || async move { portability(ctx, parse(args)?).await.map(render) }),
        "get_network_findings" => boxed(move || async move { network_findings(ctx, parse(args)?).await.map(render) }),
        "get_proxy_status" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            proxy_status(ctx).await.map(render)
        }),
        "list_scan_reports" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "reports": capped(crate::security::reports(&ctx.host.data_dir(), backend.kind), MAX_ITEMS) })))
        }),
        "get_scan_report" => boxed(move || async move { scan_report(ctx, parse(args)?).await.map(render) }),
        "get_container_stats" => boxed(move || async move { container_stats(ctx, parse(args)?).await.map(render) }),
        "get_gpus" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            gpus(ctx).await.map(render)
        }),
        "list_builds" => boxed(move || async move { list_builds(ctx, parse(args)?).map(render) }),
        "get_build" => boxed(move || async move { get_build(ctx, parse(args)?).map(render) }),
        "list_app_files" => boxed(move || async move { list_app_files(ctx, parse(args)?).await.map(render) }),
        "read_app_file" => boxed(move || async move { read_app_file(ctx, parse(args)?).await }),
        "check_dockerfile" => boxed(move || async move { check_dockerfile(ctx, parse(args)?).await }),
        "get_image_readiness" => boxed(move || async move { image_readiness(ctx, parse(args)?).await }),
        "get_disk_usage" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            let disk = backend.disk_overview().await?;
            // Engines without BuildKit, or a Buildx that fails, leave builders out rather than failing the call.
            let builders = if crate::engine::builders::clears_cache(backend.kind) { backend.builders().await.ok() } else { None };
            Ok(render(json!({ "engine": backend.kind, "disk": disk, "builders": builders })))
        }),
        "get_image_history" => boxed(move || async move { image_history(ctx, parse(args)?).await.map(render) }),
        "get_image_packages" => boxed(move || async move { image_packages(ctx, parse(args)?).await.map(render) }),
        "image_efficiency" => boxed(move || async move { image_efficiency(ctx, parse(args)?).await.map(render) }),
        "compare_images" => boxed(move || async move { compare_images(ctx, parse(args)?).await.map(render) }),
        "get_registry_manifest" => boxed(move || async move {
            let a: RegistryArgs = parse(args)?;
            let reference = image_reference(&a.reference).map_err(Stop::Invalid)?;
            let platform = a.platform.as_deref().map(|p| operand(p, "platform")).transpose()?;
            approve_registry_read(ctx, spec, &reference, consent).await?;
            Ok(render(crate::layers::oci::summary(&reference, platform.as_deref()).await?))
        }),
        "remove_image" => boxed(move || async move { remove_image(ctx, spec, parse(args)?, consent).await }),
        "remove_volume" => boxed(move || async move { remove_volume(ctx, spec, parse(args)?, consent).await }),
        "prune_build_cache" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            prune_build_cache(ctx, spec, consent).await
        }),
        "rebuild_image" => boxed(move || async move { rebuild_image(ctx, spec, parse(args)?, consent).await }),
        "list_bake_targets" => boxed(move || async move { bake::list_targets(ctx, parse(args)?).await.map(render) }),
        "bake_targets" => boxed(move || async move { bake::bake_targets(ctx, spec, parse(args)?, consent).await }),
        "edit_app_file" => boxed(move || async move { edit_app_file(ctx, spec, parse(args)?, consent).await }),
        "undo_app_file_edit" => boxed(move || async move { undo_app_file_edit(ctx, spec, parse(args)?, consent).await }),
        "restart_service" => boxed(move || async move {
            let a: ServiceArgs = parse(args)?;
            if is_kube(&a.app) {
                return kube_action(ctx, spec, &a.app, Some(&a.service), None, false, consent).await;
            }
            restart_service(ctx, spec, a, consent).await
        }),
        "scale_workload" => boxed(move || async move {
            let a: ScaleArgs = parse(args)?;
            if a.replicas > MAX_REPLICAS {
                return Err(Stop::Invalid(format!("replicas can be at most {MAX_REPLICAS}.")));
            }
            if !is_kube(&a.app) {
                return Err(Stop::Invalid("scale_workload works on Kubernetes apps (ids like k8s/<namespace>/<name>). For a Compose app, set replicas in its compose file and use apply_app_changes.".into()));
            }
            kube_action(ctx, spec, &a.app, Some(&a.workload), Some(a.replicas), false, consent).await
        }),
        "rebuild_service" => boxed(move || async move { rebuild_service(ctx, spec, parse(args)?, consent).await }),
        "start_container" => boxed(move || async move { container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Start, consent).await }),
        "stop_container" => boxed(move || async move { container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Stop, consent).await }),
        "restart_container" => boxed(move || async move { container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Restart, consent).await }),
        "remove_container" => boxed(move || async move { remove_container(ctx, spec, parse(args)?, consent).await }),
        "rename_container" => boxed(move || async move { rename_container(ctx, spec, parse(args)?, consent).await }),
        "commit_container" => boxed(move || async move { commit_container(ctx, spec, parse(args)?, consent).await }),
        "pull_image" => boxed(move || async move { pull_image(ctx, spec, parse(args)?, consent).await }),
        "start_app" | "apply_app_changes" | "stop_app" | "restart_app" => boxed(move || async move {
            let a: AppArgs = parse(args)?;
            if is_kube(&a.app) {
                return kube_action(ctx, spec, &a.app, None, None, false, consent).await;
            }
            if name == "start_app" && stacks::is_path(&a.app) {
                return stacks::start_at(ctx, spec, &a.app, consent).await;
            }
            app_action(ctx, spec, &a.app, false, consent).await
        }),
        "remove_app" => boxed(move || async move {
            let a: RemoveAppArgs = parse(args)?;
            if is_kube(&a.app) {
                return kube_action(ctx, spec, &a.app, None, None, a.remove_volumes, consent).await;
            }
            app_action(ctx, spec, &a.app, a.remove_volumes, consent).await
        }),
        "run_network_trace" => boxed(move || async move { network_trace(ctx, spec, parse(args)?, consent).await }),
        "run_network_doctor" => boxed(move || async move { network_doctor(ctx, spec, parse(args)?, consent).await }),
        "scan_image" => boxed(move || async move { scan_image(ctx, spec, parse(args)?, consent).await }),
        "check_image_updates" => boxed(move || async move { check_image_updates(ctx, parse(args)?).await.map(render) }),
        "get_image_update" => boxed(move || async move { get_image_update(ctx, parse(args)?).await.map(render) }),
        "update_image" => boxed(move || async move { update_image(ctx, spec, parse(args)?, consent).await }),
        "get_events" => boxed(move || async move { recent_events(ctx, parse(args)?).map(render) }),
        "get_timeline" => boxed(move || async move { timeline(ctx, parse(args)?).await.map(render) }),
        "query_logs" => boxed(move || async move { query_logs(ctx, parse(args)?).await.map(render) }),
        "get_log_alerts" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            Ok(render(log_alerts(ctx)))
        }),
        "show_in_quayside" => boxed(move || async move { show_in_quayside(ctx, parse(args)?) }),
        "exec_in_container" => boxed(move || async move { exec_in_container(ctx, spec, parse(args)?, consent).await }),
        "run_container" => boxed(move || async move { run_container(ctx, spec, parse(args)?, consent).await }),
        "open_app" => boxed(move || async move { open_app(ctx, spec, parse(args)?, consent).await }),
        "create_network" => boxed(move || async move { create_network(ctx, spec, parse(args)?, consent).await }),
        "list_sandboxes" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            sandbox::list(ctx).await.map(render)
        }),
        "get_sandbox" => boxed(move || async move { sandbox::get(ctx, parse(args)?).await.map(render) }),
        "start_sandbox" => boxed(move || async move { sandbox::lifecycle(ctx, spec, parse(args)?, true, consent).await }),
        "stop_sandbox" => boxed(move || async move { sandbox::lifecycle(ctx, spec, parse(args)?, false, consent).await }),
        "exec_in_sandbox" => boxed(move || async move { sandbox::exec(ctx, spec, parse(args)?, consent).await }),
        "expose_port" => boxed(move || async move { sandbox::expose(ctx, spec, parse(args)?, consent).await }),
        "get_flight_record" => boxed(move || async move { sandbox::flight_record(ctx, parse(args)?).await.map(render) }),
        "list_templates" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            templates::list(ctx).await.map(render)
        }),
        "launch_template" => boxed(move || async move { templates::launch_template(ctx, spec, parse(args)?, consent).await }),
        "propose_container_files" => boxed(move || async move {
            let a = parse(args)?;
            tokio::task::spawn_blocking(move || craft::propose(a)).await.map_err(|e| Stop::Invalid(e.to_string()))?
        }),
        "write_container_files" => boxed(move || async move { craft::write(ctx, spec, parse(args)?, consent).await }),
        "list_save_points" => boxed(move || async move { savepoints::list(ctx, parse(args)?).await.map(render) }),
        "take_save_point" => boxed(move || async move { savepoints::take(ctx, spec, parse(args)?, consent).await }),
        "restore_save_point" => boxed(move || async move { savepoints::restore(ctx, spec, parse(args)?, consent).await }),
        "list_remote_engines" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            remote::list(ctx).await.map(render)
        }),
        "test_remote_engine" => boxed(move || async move { remote::test(ctx, parse(args)?).await.map(render) }),
        "glance_engines" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            overview::glance(ctx).await.map(render)
        }),
        "find_on_engines" => boxed(move || async move { overview::find(ctx, parse(args)?).await.map(render) }),
        "helm_list" | "helm_history" | "get_metrics" | "helm_upgrade" | "helm_rollback" => kubernetes::call(ctx, spec, name, args, consent),
        "get_wsl_storage" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            wsl::storage(ctx).await.map(render)
        }),
        "list_local_domains" => boxed(move || async move { domains::list(ctx, parse(args)?).await.map(render) }),
        "list_pods" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            podman::list_pods(ctx).await.map(render)
        }),
        "list_secrets" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            podman::list_secrets(ctx).await.map(render)
        }),
        "generate_kube" => boxed(move || async move { podman::generate(ctx, parse(args)?).await }),
        "pod_action" => boxed(move || async move { podman::pod_action(ctx, spec, parse(args)?, consent).await }),
        "play_kube" => boxed(move || async move { podman::play(ctx, spec, parse(args)?, consent).await }),
        "get_resource_saver" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            saver::status(ctx).await.map(render)
        }),
        "rest_engine" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            saver::rest(ctx, spec, consent).await
        }),
        "get_energy" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            energy::get(ctx).await.map(render)
        }),
        "list_dev_containers" => boxed(move || async move { devcontainers::list(ctx, parse(args)?).await.map(render) }),
        "rebuild_dev_container" => boxed(move || async move { devcontainers::rebuild(ctx, spec, parse(args)?, consent).await }),
        "convert_to_kubernetes" | "deploy_to_kubernetes" => convert::call(ctx, spec, name, args, consent),
        "check_image_allowed" => boxed(move || async move { organization::check(ctx, parse(args)?).await.map(render) }),
        "list_models" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            models::list(ctx).await.map(render)
        }),
        "pull_model" => boxed(move || async move { models::pull(ctx, spec, parse(args)?, consent).await }),
        "get_stack" => boxed(move || async move { stacks::get_stack(ctx, parse(args)?).await.map(render) }),
        "list_test_sessions" => boxed(move || async move { testsessions::list(parse(args)?).map(render) }),
        "release_test_session" => boxed(move || async move { testsessions::release(ctx, spec, parse(args)?, consent).await }),
        "list_machines" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            machines::list(ctx).await.map(render)
        }),
        "machine_action" => boxed(move || async move { machines::action(ctx, spec, parse(args)?, consent).await }),
        "list_usb_devices" => boxed(move || async move { devices::list(ctx, parse(args)?).await.map(render) }),
        "attach_usb_device" => boxed(move || async move { devices::attach(ctx, spec, parse(args)?, consent).await }),
        "detach_usb_device" => boxed(move || async move { devices::detach(ctx, spec, parse(args)?, consent).await }),
        "get_windows_engine" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            windows::engine().await.map(render)
        }),
        "check_windows_image" => boxed(move || async move { windows::check_image(ctx, spec, parse(args)?, consent).await.map(render) }),
        "list_mcp_servers" => boxed(move || async move {
            parse::<NoArgs>(args)?;
            gateway::list(ctx).map(render)
        }),
        "search_mcp_registry" => boxed(move || async move { gateway::search(ctx, parse(args)?).await.map(render) }),
        _ => refused(Stop::Invalid(format!("Quayside has no tool named {name}."))),
    }
}

// ───────────── Reads ─────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointArgs {
    #[serde(default)]
    port: Option<u16>,
}

/// The Ports page for agents: every endpoint with what answers and who holds its port, or one host
/// port in full. The engine's containers are listed here; the window passes its own list instead.
async fn list_endpoints(ctx: &Ctx, a: EndpointArgs) -> Result<Value, Stop> {
    if a.port == Some(0) {
        return Err(Stop::Invalid("port runs from 1 to 65535.".into()));
    }
    let backend = ctx.host.backend()?;
    let listings = crate::endpoints::collect(Some(&backend), &ctx.host.data_dir(), &ctx.host.forwards()).await?;
    Ok(match a.port {
        Some(port) => json!(crate::endpoints::port_report(listings, port).await),
        None => json!({ "engine": backend.kind, "endpoints": capped(listings, MAX_ITEMS) }),
    })
}

async fn engines(ctx: &Ctx) -> Result<Value, Stop> {
    let engines: Vec<_> = engine::detect_here().await.iter().map(|d| d.info()).collect();
    // A remote engine in use shares its kind with this computer's; say which one it is.
    let remote = ctx.host.backend().ok().and_then(|b| b.remote()).map(|r| json!({ "name": r.name, "host": r.host }));
    Ok(json!({ "active": ctx.host.active(), "remote": remote, "engines": engines, "labs": crate::features::enabled_ids() }))
}

/// This computer's GPUs, what the active engine can give containers, and the containers that have them.
async fn gpus(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let host = crate::host::gpu::host().await;
    let engine = crate::host::gpu::engines::for_backend(&backend).await;
    let containers = backend.containers().await?;
    let ids: Vec<String> = containers.iter().map(|c| c.id.clone()).collect();
    let with: Vec<Value> = backend
        .container_gpus(&ids)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|g| containers.iter().find(|c| c.id == g.id).map(|c| json!({ "name": c.name, "state": c.state, "gpus": g.gpus, "driver": g.driver })))
        .collect();
    Ok(json!({ "gpus": host.gpus, "cuda": host.cuda, "engine": engine, "containers": with }))
}

/// Settings > Network for agents: Quayside's proxy and certificates, the active engine's row and
/// what new containers get, with the registry mirrors. Proxy sign-ins never appear.
async fn proxy_status(ctx: &Ctx) -> Result<Value, Stop> {
    use crate::engine::proxy::{containers, engines};
    let backend = ctx.host.backend()?;
    let row = match backend.kind {
        EngineKind::Wslc => engines::wslc_state(),
        EngineKind::Apple => engines::apple_state(&crate::http::config()),
        EngineKind::WindowsContainers => engines::windows_state(),
        EngineKind::Docker | EngineKind::Podman => engines::status(&backend, false).await,
    };
    let additions = containers::current().await;
    let (config, view) = tokio::task::spawn_blocking(move || {
        let config = crate::http::config();
        let view = containers::view(&config, &additions);
        (config, view)
    })
    .await
    .map_err(|e| Stop::from(EngineError::Io(e.to_string())))?;
    let mut engine = json!(row);
    if let Some(o) = engine.as_object_mut() {
        o.remove("changes");
    }
    Ok(json!({
        "quayside": { "mode": config.settings.mode.label(), "proxy": view.proxy_host, "addedCertificates": view.added },
        "engine": engine,
        "newContainers": {
            "proxy": view.proxy,
            "certificates": view.certificates,
            "variables": view.variables.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            "bundle": view.bundle.as_ref().map(|_| containers::BUNDLE_PATH),
        },
        "mirrors": registry_mirrors(&backend).await,
        "fix": "The user changes these in Quayside's Settings > Network, which can apply the proxy and certificates to the engine.",
    }))
}

/// Settings > Registries > Mirrors for agents, inside the proxy's status so the catalog stays
/// small: the list, each mirror's health (checked unless a check from the last ten minutes is
/// kept) and use, and the active engine's row without the steps only Quayside's Apply shows.
async fn registry_mirrors(backend: &crate::engine::Backend) -> Value {
    use crate::engine::mirrors::{self, commands, engines, probe};
    let row = match backend.kind {
        EngineKind::Wslc => engines::wslc_state(),
        EngineKind::Apple => engines::apple_state(),
        EngineKind::WindowsContainers => engines::windows_state(),
        EngineKind::Docker | EngineKind::Podman => engines::status(backend, false).await,
    };
    let health = probe::health(&mirrors::effective(), false).await;
    let mut engine = json!(row);
    if let Some(o) = engine.as_object_mut() {
        o.remove("changes");
        o.remove("diff");
    }
    let view = commands::view();
    json!({
        "registries": view.registries,
        "policy": view.policy,
        "health": health,
        "engine": engine,
        "fix": "The user changes mirrors in Quayside's Settings > Registries > Mirrors, which can apply them to the engine.",
    })
}

/// The AI page's insights, without the app's one-click steps (they're buttons in Quayside).
async fn insights(ctx: &Ctx, a: InsightsArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let least = a.severity.unwrap_or(crate::insights::Severity::Info);
    let mut list = crate::insights::current(&backend, &ctx.host.data_dir()).await?;
    list.retain(|i| i.severity >= least);
    list.sort_by_key(|i| std::cmp::Reverse(i.severity));
    let list: Vec<Value> = list
        .into_iter()
        .map(|i| {
            let mut v = json!(i);
            if let Some(o) = v.as_object_mut() {
                o.remove("action");
            }
            v
        })
        .collect();
    let mut out = json!({ "engine": backend.kind, "insights": capped(list, MAX_ITEMS) });
    if out["insights"].as_array().is_some_and(Vec::is_empty) {
        out["note"] = json!("Nothing needs attention. Memory and CPU insights also need stats Quayside samples while its window shows.");
    }
    Ok(out)
}

async fn list_containers(ctx: &Ctx, a: ListContainersArgs) -> Result<Value, Stop> {
    let app = a.app.as_deref().map(|n| operand(n, "app name")).transpose()?;
    let backend = ctx.host.backend()?;
    let list: Vec<Container> = backend
        .containers()
        .await?
        .into_iter()
        .filter(|c| app.as_deref().is_none_or(|n| c.compose_project.as_deref() == Some(n)))
        .filter(|c| !a.running || c.state == ContainerState::Running)
        .collect();
    Ok(json!({ "engine": backend.kind, "containers": capped(list, MAX_ITEMS) }))
}

/// Finds a container by exact name or ID, or by an unambiguous ID prefix of at least 4 characters.
pub fn resolve_container<'a>(list: &'a [Container], query: &str, engine: EngineKind) -> Result<&'a Container, String> {
    let q = query.trim().trim_start_matches('/');
    if let Some(c) = list.iter().find(|c| c.name == q || c.id == q) {
        return Ok(c);
    }
    let matches: Vec<&Container> = list.iter().filter(|c| q.len() >= 4 && c.id.starts_with(q)).collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("There's no container named {q} on {}. list_containers shows what's there.", engine.display_name())),
        many => Err(format!("{q} matches {} containers. Use more of the ID, or the name.", many.len())),
    }
}

async fn find_container(backend: &Backend, query: &str) -> Result<Container, Stop> {
    let q = operand(query, "container")?;
    let list = backend.containers().await?;
    resolve_container(&list, &q, backend.kind).cloned().map_err(Stop::Invalid)
}

async fn apps(ctx: &Ctx, backend: &Backend) -> Result<Vec<AppModel>, Stop> {
    let containers = crate::apps::containers(backend).await?;
    Ok(crate::apps::summarize(&containers, &ctx.host.data_dir(), backend.kind))
}

async fn find_app(ctx: &Ctx, backend: &Backend, name: &str) -> Result<AppModel, Stop> {
    let name = operand(name, "app name")?;
    if is_kube(&name) {
        return Err(Stop::Invalid(KUBE_TOOLS.into()));
    }
    apps(ctx, backend)
        .await?
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| Stop::Invalid(format!("There's no app named {name} on {}. list_apps shows what's there.", backend.kind.display_name())))
}

async fn list_apps(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend();
    let kube = Box::pin(kube_apps(ctx)).await;
    // Without an engine, Kubernetes apps still list; with neither, say why there's no engine.
    let backend = match (backend, &kube) {
        (Ok(b), _) => Some(b),
        (Err(_), Ok(_)) => None,
        (Err(e), Err(_)) => return Err(e.into()),
    };
    let mut list: Vec<Value> = match &backend {
        Some(b) => apps(ctx, b)
            .await?
            .into_iter()
            .map(|a| {
                let mut app = json!({
                    "name": a.name,
                    "provider": a.provider,
                    "file": a.file,
                    "phase": a.status.phase,
                    "detail": a.status.detail,
                    "services": a.workloads.len(),
                    "running": a.running,
                    "fileMissing": a.missing,
                });
                // A stack, so an agent finds the one for its worktree: get_stack has the rest.
                if let (Some(s), Some(fields)) = (&a.stack, app.as_object_mut()) {
                    let ports: Vec<String> = s.ports.iter().map(|p| format!("{} {}->{}", p.service, p.requested, p.host)).collect();
                    fields.insert("stack".into(), json!({ "worktree": s.worktree, "branch": s.branch, "ports": ports, "worktreeMissing": s.missing }));
                }
                app
            })
            .collect(),
        None => Vec::new(),
    };
    let kubernetes = match kube {
        Ok(found) => {
            list.extend(found.apps.iter().map(|a| {
                let k = a.kube.as_ref();
                json!({
                    "id": k.map(|k| k.id.clone()),
                    "name": a.name,
                    "provider": a.provider,
                    "namespace": k.map(|k| k.namespace.clone()),
                    "phase": a.status.phase,
                    "detail": a.status.detail,
                    "workloads": a.workloads.len(),
                    "running": a.running,
                })
            }));
            json!({ "context": found.context, "namespace": found.namespace, "denied": found.warnings })
        }
        Err(e) => json!({ "notSetUp": e.to_string() }),
    };
    Ok(json!({ "engine": backend.map(|b| b.kind), "apps": capped(list, MAX_ITEMS), "kubernetes": kubernetes }))
}

// ───────────── Kubernetes apps ─────────────

const KUBE_TOOLS: &str = "That's a Kubernetes app: get_app, get_logs, restart_app, restart_service, scale_workload and remove_app work on it; the other app tools are for Compose apps.";

fn is_kube(app: &str) -> bool {
    app.trim().starts_with("k8s/")
}

/// Kubernetes apps in the context and namespace the user picked on the Apps page.
async fn kube_apps(ctx: &Ctx) -> EngineResult<crate::kube::KubeApps> {
    crate::kube::selected(&ctx.host.data_dir())?.discover(&[]).await
}

async fn kube_app(ctx: &Ctx, id: &str) -> Result<(crate::kube::Kubectl, AppModel), Stop> {
    let id = operand(id, "app id")?;
    Ok(crate::kube::find_app(&ctx.host.data_dir(), &id, &[]).await?)
}

/// Every container's recent lines in every pod (up to a few per workload), oldest first.
async fn kube_logs(ctx: &Ctx, id: &str, tail: u32) -> Result<Value, Stop> {
    let (k, model) = kube_app(ctx, id).await?;
    let ns = model.kube.as_ref().map(|i| i.namespace.clone()).unwrap_or_default();
    let mut all: Vec<(String, String)> = Vec::new();
    for w in &model.workloads {
        for c in &w.containers {
            let Some(container) = &c.container_name else { continue };
            for pod in w.pods.iter().take(3) {
                let source = format!("{} [{}]", c.name, pod.name);
                match crate::kube::actions::recent_logs(&k, &ns, &pod.name, container, tail).await {
                    Ok(lines) => {
                        for (stamp, text) in lines {
                            let shown = format!("{source} | {} {}", if stamp.is_empty() { "-" } else { stamp.as_str() }, truncate(redact::line(&text), MAX_LOG_LINE_CHARS));
                            all.push((stamp, shown));
                        }
                    }
                    Err(e) => all.push((String::new(), format!("{source} | no logs: {e}"))),
                }
            }
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let skip = all.len().saturating_sub(MAX_TAIL as usize);
    let lines: Vec<String> = all.into_iter().skip(skip).map(|(_, l)| l).collect();
    Ok(json!({ "context": k.context, "app": id, "lines": lines }))
}

/// restart_app, restart_service, scale_workload and remove_app on a Kubernetes app, as kubectl does them.
async fn kube_action(ctx: &Ctx, spec: &Spec, id: &str, service: Option<&str>, replicas: Option<u32>, remove_volumes: bool, consent: &mut Option<Consent>) -> Result<String, Stop> {
    use crate::kube::actions::{KubeOp, Target};
    let (k, model) = kube_app(ctx, id).await?;
    let info = model.kube.clone().ok_or_else(|| Stop::Invalid(KUBE_TOOLS.into()))?;
    let (name, ns, on) = (model.name.clone(), info.namespace.clone(), format!("{} in context {}", info.namespace, k.context));
    let target = |w: &crate::appmodel::Workload| Target { kind: w.kind.clone().unwrap_or_default(), name: crate::kube::object_name(&w.name).to_string() };
    let restartable = |w: &&crate::appmodel::Workload| w.kind.as_deref().and_then(crate::kube::objects::Kind::parse).is_some_and(|k| k.restartable());
    let (op, title, detail, verb, done) = match (spec.name, service) {
        ("scale_workload", Some(s)) => {
            let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
            let w = model.workloads.iter().find(|w| w.name == s).ok_or_else(|| Stop::Invalid(format!("{name} has no workload named {s}. get_app lists them.")))?;
            let kind = w.kind.as_deref().unwrap_or("Pod");
            if !matches!(kind, "Deployment" | "StatefulSet") {
                return Err(Stop::Invalid(format!("{s} is a {kind}; only Deployments and StatefulSets scale.")));
            }
            let replicas = replicas.unwrap_or(1);
            let detail = match replicas {
                0 => format!("Stops every pod of {kind} {s} in {on}, from {} now. The workload stays, so scaling it up again brings them back.", plural(w.replicas as usize, "pod", "pods")),
                n => format!("Sets {kind} {s} in {on} to {} (it has {} now).", plural(n as usize, "pod", "pods"), w.replicas),
            };
            (KubeOp::Scale { namespace: ns, workload: target(w), replicas }, format!("Scale {s} in {name} to {replicas}?"), detail, format!("Scale {s} in"), format!("Scaled {s} in"))
        }
        ("restart_service", Some(s)) => {
            let w = model.workloads.iter().find(|w| w.name == s).ok_or_else(|| Stop::Invalid(format!("{name} has no workload named {s}. get_app lists them.")))?;
            if !restartable(&w) {
                return Err(Stop::Invalid(format!("{s} is a {}, which can't be restarted; only Deployments, StatefulSets and DaemonSets roll out new pods.", w.kind.as_deref().unwrap_or("pod"))));
            }
            let detail = format!("Rolls out new pods for {} {s} in {on}, replacing the old ones gradually (kubectl rollout restart). The app's other workloads keep running.", w.kind.as_deref().unwrap_or_default());
            (KubeOp::Restart { namespace: ns, workloads: vec![target(w)] }, format!("Restart {s} in {name}?"), detail, format!("Restart {s} in"), format!("Restarted {s} in"))
        }
        ("restart_app", _) => {
            let list: Vec<&crate::appmodel::Workload> = model.workloads.iter().filter(restartable).collect();
            if list.is_empty() {
                return Err(Stop::Invalid(format!("{name} has no Deployments, StatefulSets or DaemonSets to restart.")));
            }
            let names: Vec<&str> = list.iter().map(|w| w.name.as_str()).collect();
            let detail = format!("Rolls out new pods for {} in {on}, replacing the old ones gradually (kubectl rollout restart).", names.join(", "));
            (KubeOp::Restart { namespace: ns, workloads: list.into_iter().map(target).collect() }, format!("Restart {name}?"), detail, "Restart".into(), "Restarted".into())
        }
        ("remove_app", _) => {
            let mut objects: Vec<Target> = model.workloads.iter().map(target).collect();
            objects.extend(info.services.iter().map(|s| Target { kind: "Service".into(), name: s.name.clone() }));
            let claims: Vec<&str> = info.claims.iter().map(|c| c.name.as_str()).collect();
            if remove_volumes {
                objects.extend(claims.iter().map(|c| Target { kind: "PersistentVolumeClaim".into(), name: c.to_string() }));
            }
            let what: Vec<String> = objects.iter().map(|o| format!("{} {}", o.kind, o.name)).collect();
            let detail = match (remove_volumes, claims.is_empty()) {
                (true, false) => format!("Deletes {} from {on}, with the data in those claims. This can't be undone.", what.join(", ")),
                (false, false) => format!("Deletes {} from {on}. Its claims ({}) and their data stay.", what.join(", "), claims.join(", ")),
                _ => format!("Deletes {} from {on}. This can't be undone.", what.join(", ")),
            };
            (KubeOp::Delete { namespace: ns, objects }, if remove_volumes { format!("Remove {name} and its data?") } else { format!("Remove {name}?") }, detail, "Remove".into(), "Removed".into())
        }
        _ => return Err(Stop::Invalid(KUBE_TOOLS.into())),
    };
    let engine = ctx.host.active().unwrap_or(EngineKind::Wslc);
    ask_with(ctx, spec, engine, &confirm::kube_scope(&k.context), title, detail, None, consent).await?;
    let job = Job::start(ctx, engine, "task", format!("{verb} {name}"), format!("{done} {name}"))?;
    let mut log = job.logger();
    let result = crate::kube::actions::run(&k, &op, &job.token, &mut log).await;
    job.finish(&result);
    result?;
    Ok(format!("{done} {name} in {on}. get_app shows how the new pods are doing."))
}

/// `2026-12-18T10:00:00.123Z text` → the timestamp and the rest, when the line starts with one.
fn split_timestamp(line: &str) -> (Option<&str>, &str) {
    match line.split_once(' ') {
        Some((stamp, rest)) if stamp.len() >= 20 && stamp.as_bytes()[4] == b'-' && stamp.contains('T') => (Some(stamp), rest),
        _ => (None, line),
    }
}

/// The last `tail` lines a container wrote, oldest first, each with its stream.
async fn recent_logs(backend: &Backend, container: &Container, tail: u32) -> Result<Vec<(String, String)>, Stop> {
    let args = backend.argv(vec!["logs".into(), "--timestamps".into(), "--tail".into(), tail.to_string(), operand(&container.id, "container")?]);
    let out = cli::capture(&backend.exe, &args, QUERY_TIMEOUT).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout).into());
    }
    let mut lines: Vec<(String, String)> = Vec::new();
    for (stream, text) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        for raw in text.lines().filter(|l| !l.trim().is_empty()) {
            let clean = strip_ansi(raw);
            let (stamp, rest) = split_timestamp(&clean);
            let shown = format!("{} {stream}: {}", stamp.unwrap_or("-"), truncate(redact::line(rest), MAX_LOG_LINE_CHARS));
            lines.push((stamp.unwrap_or_default().to_string(), shown));
        }
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(lines)
}

async fn logs(ctx: &Ctx, a: LogsArgs) -> Result<Value, Stop> {
    let tail = a.tail.unwrap_or(DEFAULT_TAIL).clamp(1, MAX_TAIL);
    if a.container.is_none()
        && let Some(app) = a.app.as_deref().filter(|app| is_kube(app))
    {
        return Box::pin(kube_logs(ctx, app, tail)).await;
    }
    let backend = ctx.host.backend()?;
    match (a.container, a.app) {
        (Some(c), None) => {
            let container = find_container(&backend, &c).await?;
            let lines: Vec<String> = recent_logs(&backend, &container, tail).await?.into_iter().map(|(_, l)| l).collect();
            Ok(json!({ "engine": backend.kind, "container": container.name, "lines": lines }))
        }
        (None, Some(app)) => {
            let app = operand(&app, "app name")?;
            let members: Vec<Container> = backend.containers().await?.into_iter().filter(|c| c.compose_project.as_deref() == Some(app.as_str())).collect();
            if members.is_empty() {
                return Err(Stop::Invalid(format!("{app} has no containers on {}, so there are no logs yet.", backend.kind.display_name())));
            }
            let mut all: Vec<(String, String)> = Vec::new();
            for c in &members {
                let service = c.compose_service.clone().unwrap_or_else(|| c.name.clone());
                for (stamp, line) in recent_logs(&backend, c, tail).await? {
                    all.push((stamp, format!("{service} | {line}")));
                }
            }
            all.sort_by(|a, b| a.0.cmp(&b.0));
            let keep = if a.tail.is_some() { MAX_TAIL } else { APP_DEFAULT_LINES } as usize;
            let skip = all.len().saturating_sub(keep);
            let lines: Vec<String> = all.into_iter().skip(skip).map(|(_, l)| l).collect();
            Ok(json!({ "engine": backend.kind, "app": app, "lines": lines }))
        }
        _ => Err(Stop::Invalid("Give exactly one of container or app.".into())),
    }
}

async fn preflight(ctx: &Ctx, a: AppArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let app = find_app(ctx, &backend, &a.app).await?;
    let file = known_file(&app).ok_or_else(|| Stop::Invalid(no_file(&app.name)))?;
    Ok(json!(crate::preflight::run(&backend, Path::new(&file)).await))
}

fn known_file(app: &AppModel) -> Option<String> {
    app.file.clone().filter(|_| !app.missing)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortabilityArgs {
    app: Option<String>,
    container: Option<String>,
    engine: Option<String>,
}

/// Reads the app's compose file or the container's settings; no engine runs anything.
async fn portability(ctx: &Ctx, a: PortabilityArgs) -> Result<Value, Stop> {
    let remotes = crate::engine::remote::list();
    let only = a.engine.as_deref().map(|word| crate::portability::column_named(word, &remotes)).transpose().map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let here = crate::portability::Context::everywhere(&[]);
    let report = match (a.app, a.container) {
        (Some(app), None) => {
            let app = find_app(ctx, &backend, &app).await?;
            let file = known_file(&app).ok_or_else(|| Stop::Invalid(no_file(&app.name)))?;
            crate::portability::app(Path::new(&file), &here)?
        }
        (None, Some(c)) => {
            let found = find_container(&backend, &c).await?;
            crate::portability::container(&backend.inspect(ObjectType::Container, &found.id).await?, &here, false)
        }
        _ => return Err(Stop::Invalid("Give exactly one of app or container.".into())),
    };
    Ok(crate::portability::brief(&report, only.as_deref()))
}

fn no_file(app: &str) -> String {
    format!("Quayside doesn't know where {app}'s compose file is. Open it from the Apps page in Quayside first.")
}

async fn network_findings(ctx: &Ctx, a: ScopeArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let scope = match (a.container, a.app) {
        (Some(c), None) => netdiag::Scope::Container { id: find_container(&backend, &c).await?.id },
        (None, Some(app)) => netdiag::Scope::App { name: operand(&app, "app name")? },
        (None, None) => netdiag::Scope::All,
        _ => return Err(Stop::Invalid("Give a container or an app, not both.".into())),
    };
    let overview = netdiag::overview(&backend, &scope).await?;
    Ok(json!({
        "engine": backend.kind,
        "findings": capped(overview.findings, MAX_ITEMS),
        "container": overview.container,
        "proxies": overview.proxies,
        "endpoints": capped(overview.endpoints, 100),
        "traceSupport": overview.support,
    }))
}

async fn scan_report(ctx: &Ctx, a: ReportArgs) -> Result<Value, Stop> {
    let image = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let data_dir = ctx.host.data_dir();
    let latest = (!image.rsplit('/').next().unwrap_or_default().contains([':', '@'])).then(|| format!("{image}:latest"));
    let mut report = crate::security::report(&data_dir, backend.kind, &image)
        .or_else(|| latest.and_then(|l| crate::security::report(&data_dir, backend.kind, &l)))
        .ok_or_else(|| Stop::Invalid(format!("There's no saved scan for {image} on {}. scan_image scans it.", backend.kind.display_name())))?;
    let limit = a.limit.unwrap_or(DEFAULT_VULNERABILITIES).clamp(1, MAX_VULNERABILITIES) as usize;
    let total = report.vulnerabilities.len();
    report.vulnerabilities.truncate(limit);
    let mut value = json!(report);
    value["omitted"] = json!(total.saturating_sub(limit));
    Ok(value)
}

async fn container_stats(ctx: &Ctx, a: ScopeArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let stats = backend.stats().await?;
    let list: Vec<crate::engine::model::ContainerStats> = match (a.container, a.app) {
        (Some(c), None) => {
            let found = find_container(&backend, &c).await?;
            let mine: Vec<_> = stats.into_iter().filter(|s| s.name == found.name || (!s.id.is_empty() && (found.id.starts_with(&s.id) || s.id.starts_with(&found.id)))).collect();
            if mine.is_empty() {
                return Ok(json!({ "engine": backend.kind, "container": found.name, "state": found.state, "stats": [], "note": "It isn't running, so there's nothing to measure." }));
            }
            mine
        }
        (None, Some(app)) => {
            let app = operand(&app, "app name")?;
            let names: std::collections::HashSet<String> = backend.containers().await?.into_iter().filter(|c| c.compose_project.as_deref() == Some(app.as_str())).map(|c| c.name).collect();
            stats.into_iter().filter(|s| names.contains(&s.name)).collect()
        }
        (None, None) => stats,
        _ => return Err(Stop::Invalid("Give a container or an app, not both.".into())),
    };
    Ok(json!({ "engine": backend.kind, "stats": capped(list, MAX_ITEMS) }))
}

fn list_builds(ctx: &Ctx, a: BuildsArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let limit = a.limit.unwrap_or(DEFAULT_BUILDS).clamp(1, MAX_BUILDS) as usize;
    let host = ctx.host.clone();
    let records = crate::builds::list(&ctx.host.data_dir(), Some(backend.kind), |id| host.job_live(id));
    let total = records.len();
    let list: Vec<Value> = records
        .into_iter()
        .take(limit)
        .map(|r| {
            let failed = r.progress.steps.iter().find(|s| s.status == crate::engine::build::StepStatus::Failed).map(|s| s.instruction.clone());
            json!({
                "id": r.id,
                "tags": r.spec.tags,
                "context": r.spec.context,
                "dockerfile": r.spec.dockerfile,
                "status": r.status,
                "startedMs": r.started_ms,
                "finishedMs": r.finished_ms,
                "error": r.error,
                "failedStep": failed,
            })
        })
        .collect();
    Ok(json!({ "engine": backend.kind, "builds": list, "omitted": total.saturating_sub(limit) }))
}

fn get_build(ctx: &Ctx, a: BuildArgs) -> Result<Value, Stop> {
    let data_dir = ctx.host.data_dir();
    let host = ctx.host.clone();
    let r = crate::builds::get(&data_dir, a.id.trim(), |id| host.job_live(id))?;
    let from = r.log_bytes.saturating_sub(BUILD_LOG_TAIL);
    let tail = crate::builds::log(&data_dir, &r.id, from).map(|c| c.text).unwrap_or_default();
    // A tail that starts mid-file starts mid-line too.
    let tail: Vec<String> = tail.lines().skip(usize::from(from > 0)).filter(|l| !l.trim().is_empty()).map(|l| truncate(redact::line(&strip_ansi(l)), MAX_LOG_LINE_CHARS)).collect();
    // Build arguments often carry tokens; their names are enough.
    let args: Vec<&str> = r.spec.build_args.iter().map(|a| a.key.as_str()).collect();
    Ok(json!({
        "id": r.id,
        "engine": r.engine,
        "tags": r.spec.tags,
        "context": r.spec.context,
        "dockerfile": r.spec.dockerfile,
        "target": r.spec.target,
        "buildArgs": args,
        "noCache": r.spec.no_cache,
        "status": r.status,
        "startedMs": r.started_ms,
        "finishedMs": r.finished_ms,
        "error": r.error,
        "steps": r.progress.steps,
        "logTail": tail,
    }))
}

/// An app's files, from its compose file. A compose file too broken to read still offers itself.
async fn app_files(ctx: &Ctx, name: &str) -> Result<(AppModel, files::AppFiles), Stop> {
    let backend = ctx.host.backend()?;
    let app = find_app(ctx, &backend, name).await?;
    let file = known_file(&app).ok_or_else(|| Stop::Invalid(no_file(&app.name)))?;
    let found = match crate::engine::compose::load_lenient(Path::new(&file)) {
        Ok((project, _)) => files::AppFiles::new(&project),
        Err(_) => files::AppFiles::from_file(Path::new(&file)),
    };
    Ok((app, found))
}

async fn list_app_files(ctx: &Ctx, a: FilesArgs) -> Result<Value, Stop> {
    let scope = file_scope(ctx, a.app.as_deref(), a.build.as_deref()).await?;
    let found = &scope.files;
    let list: Vec<Value> = found.list().iter().map(|(p, k)| json!({ "path": found.shown(p), "kind": k, "editable": k.editable() })).collect();
    Ok(match a.build {
        Some(id) => json!({ "build": id.trim(), "image": scope.name, "files": list }),
        None => json!({ "app": scope.name, "files": list }),
    })
}

/// Whose files a call is about: an app's, or a recorded build's.
struct FileScope {
    /// The app's name, or the build's image.
    name: String,
    /// Where a change is saved, in words: "shop's folder".
    place: String,
    files: files::AppFiles,
    build: bool,
}

fn build_name(r: &crate::builds::BuildRecord) -> String {
    r.spec.tags.first().cloned().unwrap_or_else(|| Path::new(&r.spec.context).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "the image".into()))
}

async fn file_scope(ctx: &Ctx, app: Option<&str>, build: Option<&str>) -> Result<FileScope, Stop> {
    match (app, build) {
        (Some(app), None) => {
            let (model, files) = app_files(ctx, app).await?;
            Ok(FileScope { place: format!("{}'s folder", model.name), name: model.name, files, build: false })
        }
        (None, Some(id)) => {
            let host = ctx.host.clone();
            let r = crate::builds::get(&ctx.host.data_dir(), id.trim(), |id| host.job_live(id))?;
            let name = build_name(&r);
            Ok(FileScope { place: format!("the build folder of {name}"), name, files: files::AppFiles::for_build(&r.spec.context, r.spec.dockerfile.as_deref()), build: true })
        }
        _ => Err(Stop::Invalid("Give exactly one of app or build.".into())),
    }
}

fn kind_word(kind: files::FileKind) -> &'static str {
    match kind {
        files::FileKind::Compose => "compose file",
        files::FileKind::Dockerfile => "Dockerfile",
        files::FileKind::Ignore => "ignore file",
        files::FileKind::Env => ".env file, every value hidden",
    }
}

async fn read_app_file(ctx: &Ctx, a: FileArgs) -> Result<String, Stop> {
    let found = file_scope(ctx, a.app.as_deref(), a.build.as_deref()).await?.files;
    let (path, kind) = found.resolve(&a.path).map_err(Stop::Invalid)?;
    let shown = found.shown(&path);
    let text = files::read(&path).map_err(|e| Stop::Invalid(format!("{shown}: {e}")))?;
    let (masked, hidden) = files::masked(kind, &text);
    let lines = masked.lines().count();
    let note = if hidden > 0 && kind != files::FileKind::Env { format!(", {hidden} values hidden as [redacted]") } else { String::new() };
    Ok(bounded(format!("{shown} ({}, {lines} lines{note}):\n{masked}", kind_word(kind))))
}

/// The most findings check_dockerfile lists.
const MAX_FINDINGS: usize = 40;

async fn check_dockerfile(ctx: &Ctx, a: FileArgs) -> Result<String, Stop> {
    let found = file_scope(ctx, a.app.as_deref(), a.build.as_deref()).await?.files;
    let (path, kind) = found.resolve(&a.path).map_err(Stop::Invalid)?;
    if kind != files::FileKind::Dockerfile {
        return Err(Stop::Invalid(format!("{} isn't a Dockerfile. list_app_files shows which files are.", found.shown(&path))));
    }
    let shown = found.shown(&path);
    let check = tauri::async_runtime::spawn_blocking(move || crate::craft::check_file(&path, None)).await.map_err(|e| Stop::Invalid(e.to_string()))??;
    let mut out = format!("{shown}: {} findings", check.findings.len());
    if check.findings.is_empty() {
        out.push_str(". Nothing to fix.");
    }
    for f in check.findings.iter().take(MAX_FINDINGS) {
        let lines = if f.end_line > f.line { format!("lines {}-{}", f.line, f.end_line) } else { format!("line {}", f.line) };
        out.push_str(&format!(
            "\n\n[{}] {} ({lines}, {}): {}\nWhy: {}\nFix: {}",
            severity_word(f.severity),
            f.title,
            f.rule,
            f.category_word(),
            f.detail,
            f.fix
        ));
        if let Some(snippet) = &f.snippet {
            out.push_str(&format!("\n```dockerfile\n{snippet}\n```"));
        }
    }
    if check.findings.len() > MAX_FINDINGS {
        out.push_str(&format!("\n\nand {} more.", check.findings.len() - MAX_FINDINGS));
    }
    Ok(bounded(crate::ai::redact::redact(&out).text))
}

fn severity_word(s: crate::craft::rules::Severity) -> &'static str {
    match s {
        crate::craft::rules::Severity::Problem => "problem",
        crate::craft::rules::Severity::Warning => "warning",
        crate::craft::rules::Severity::Note => "note",
    }
}

async fn image_readiness(ctx: &Ctx, a: ImageArgs) -> Result<String, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let found = find_image(&backend, &requested).await?;
    let name = Some(tagged(&found)).filter(|t| !t.is_empty()).unwrap_or_else(|| found.id.clone());
    (ctx.progress)(format!("Checking whether {name} is ready to publish")).await;
    let r = crate::craft::image_readiness(&backend, &ctx.host.data_dir(), ctx.host.layer_cache(), &name, true, &CancellationToken::new()).await?;
    let verdict = if r.ready { "Ready to publish".to_string() } else { format!("Not ready: {} to fix first", r.failures) };
    let mut out = format!("{name}: {verdict}, {} warnings, {} not checked.", r.warnings, r.unknown);
    for g in &r.groups {
        out.push_str(&format!("\n\n{}:", g.title));
        for i in &g.items {
            out.push_str(&format!("\n- [{:?}] {}. {}", i.status, i.title, i.detail));
            if let Some(fix) = &i.fix {
                out.push_str(&format!(" Fix: {fix}"));
            }
            if !i.evidence.is_empty() {
                out.push_str(&format!(" ({})", i.evidence.join(", ")));
            }
        }
    }
    Ok(bounded(crate::ai::redact::redact(&out).text))
}

// ───────────── Actions ─────────────

/// Closes the prompt if the call ends without an answer (timed out, or the agent gave up).
struct Pending {
    host: Arc<dyn Host>,
    id: u64,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.host.withdraw(self.id);
    }
}

/// Registries the engine's images come from.
async fn local_registries(backend: &Backend) -> Result<Vec<String>, Stop> {
    Ok(backend
        .images()
        .await?
        .iter()
        .filter_map(|i| i.repository.as_deref())
        .filter_map(|r| crate::layers::remote::parse_reference(r).ok())
        .map(|r| r.registry)
        .collect())
}

/// The scope a pull asks under: the engine's, or, when it would contact a registry none of the
/// engine's images come from, that registry's, which no policy waives (a pull can carry data out
/// in its reference). Says so in `detail` when it's the registry's. A read-only engine still refuses.
async fn pull_scope(ctx: &Ctx, spec: &Spec, backend: &Backend, reference: &str, detail: &mut String, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let engine_scope = confirm::engine_scope(backend.kind);
    let registry = crate::layers::remote::parse_reference(reference)?.registry;
    if PUBLIC_REGISTRIES.contains(&registry.as_str()) || !registry_needs_approval(&registry, &local_registries(backend).await?) {
        return Ok(engine_scope);
    }
    if matches!(policy::decide(ctx.host.policy(&engine_scope), spec.effect), Verdict::Refuse) {
        *consent = Some(Consent::ReadOnly);
        return Err(Stop::Invalid(policy::refusal(backend.kind.display_name())));
    }
    detail.push_str(&format!(" {registry} isn't a registry any image on {} comes from, so Quayside asks even when your policy allows changes.", backend.kind.display_name()));
    Ok(confirm::registry_scope(&registry))
}

/// Asks the user, unless their saved policy for this engine answers for them, or they already
/// allowed this tool on this engine for the session.
async fn ask(ctx: &Ctx, spec: &Spec, engine: EngineKind, title: String, detail: String, consent: &mut Option<Consent>) -> Result<(), Stop> {
    ask_with(ctx, spec, engine, &confirm::engine_scope(engine), title, detail, None, consent).await
}

/// `ask`, listing what reaches this computer past the container (`confirm::Prompt::host`). When
/// anything does, it asks every time: no policy or earlier "Allow for this session" answers for it.
async fn ask_reaching(
    ctx: &Ctx,
    spec: &Spec,
    engine: EngineKind,
    title: String,
    detail: String,
    host: Vec<String>,
    consent: &mut Option<Consent>,
) -> Result<(), Stop> {
    ask_files(ctx, spec, engine, &confirm::engine_scope(engine), title, detail, None, Vec::new(), host, consent).await
}

/// `ask`, with a grant scope of its own (a Kubernetes context), and showing a file change as a diff.
#[allow(clippy::too_many_arguments)]
async fn ask_with(
    ctx: &Ctx,
    spec: &Spec,
    engine: EngineKind,
    scope: &str,
    title: String,
    detail: String,
    diff: Option<Vec<crate::ai::fix::DiffLine>>,
    consent: &mut Option<Consent>,
) -> Result<(), Stop> {
    ask_files(ctx, spec, engine, scope, title, detail, diff, Vec::new(), Vec::new(), consent).await
}

/// `ask_with`, showing every file a change writes, each as its own diff, and what reaches this
/// computer past the container.
#[allow(clippy::too_many_arguments)]
async fn ask_files(
    ctx: &Ctx,
    spec: &Spec,
    engine: EngineKind,
    scope: &str,
    title: String,
    detail: String,
    diff: Option<Vec<crate::ai::fix::DiffLine>>,
    files: Vec<confirm::PromptFile>,
    host: Vec<String>,
    consent: &mut Option<Consent>,
) -> Result<(), Stop> {
    ask_tool(ctx, spec.name, spec.effect, engine, scope, title, detail, diff, files, host, consent).await
}

/// `ask_files` for a tool by its name and effect, which an extension's tool has without a `Spec`.
#[allow(clippy::too_many_arguments)]
async fn ask_tool(
    ctx: &Ctx,
    name: &str,
    effect: Effect,
    engine: EngineKind,
    scope: &str,
    title: String,
    detail: String,
    diff: Option<Vec<crate::ai::fix::DiffLine>>,
    files: Vec<confirm::PromptFile>,
    host: Vec<String>,
    consent: &mut Option<Consent>,
) -> Result<(), Stop> {
    let destructive = effect == Effect::Destroy;
    // Read only wins over anything allowed earlier in the session.
    match policy::decide_call(ctx.host.policy(scope), effect, !host.is_empty()) {
        Verdict::Refuse => {
            *consent = Some(Consent::ReadOnly);
            let target = if let Some(context) = scope.strip_prefix("k8s:") {
                format!("the Kubernetes context {context}")
            } else if scope.starts_with("sandbox:") {
                "this sandbox".to_string()
            } else if let Some(id) = scope.strip_prefix("extension:") {
                format!("the {id} extension")
            } else {
                engine.display_name().to_string()
            };
            return Err(Stop::Invalid(policy::refusal(&target)));
        }
        Verdict::Allow => {
            *consent = Some(Consent::Policy);
            return Ok(());
        }
        Verdict::Ask => {}
    }
    let asking = Asking { tool: name.to_string(), destructive, engine, scope: scope.to_string(), title, detail, diff, files, host, server: None };
    confirm_with_user(ctx, asking, consent).await
}

/// One question for the user: who's asking to do what, and where.
struct Asking {
    pub tool: String,
    pub destructive: bool,
    pub engine: EngineKind,
    pub scope: String,
    pub title: String,
    pub detail: String,
    pub diff: Option<Vec<crate::ai::fix::DiffLine>>,
    pub files: Vec<confirm::PromptFile>,
    /// What reaches this computer past the container: with any, it asks every time.
    pub host: Vec<String>,
    pub server: Option<confirm::PromptServer>,
}

/// Asks the user in Quayside, unless they already allowed this tool on this scope for the session,
/// and waits for the answer: 2 minutes, plus whatever More Time adds. Whatever policy applies has
/// been checked already.
async fn confirm_with_user(ctx: &Ctx, asking: Asking, consent: &mut Option<Consent>) -> Result<(), Stop> {
    let Asking { tool, destructive, engine, scope, title, detail, diff, files, host, server } = asking;
    // Deleting, and anything that reaches this computer, asks every time.
    let always = destructive || !host.is_empty();
    if ctx.grants.lock_safe().covers(&tool, &scope, always) {
        *consent = Some(Consent::Remembered);
        return Ok(());
    }
    // Nothing the agent named may reorder or hide text in what the user reads.
    let shown = |lines: Vec<crate::ai::fix::DiffLine>| -> Vec<crate::ai::fix::DiffLine> {
        lines
            .into_iter()
            .map(|mut l| {
                l.text = visible(&l.text);
                l
            })
            .collect()
    };
    let diff = diff.map(shown);
    let files = files.into_iter().map(|f| confirm::PromptFile { path: visible(&f.path), created: f.created, diff: shown(f.diff) }).collect();
    let server = server.map(|s| confirm::PromptServer { arguments: visible(&s.arguments), ..s });
    let prompt = Prompt {
        id: 0,
        client: ctx.client.clone(),
        tool: tool.clone(),
        title: visible(&title),
        detail: visible(&detail),
        destructive,
        engine,
        expires_ms: 0,
        more_time_left: 0,
        diff,
        files,
        host: host.iter().map(|h| visible(h)).collect(),
        server,
    };
    let (prompt, answer) = ctx.host.ask(ctx.session, prompt);
    let pending = Pending { host: ctx.host.clone(), id: prompt.id };
    (ctx.progress)(format!("Waiting for the user to allow this in Quayside: {}", prompt.title)).await;
    let decision = match answer_in_time(ctx.host.as_ref(), &prompt, answer).await {
        Some(Ok(decision)) => confirm::effective(decision, always),
        // Withdrawn: the server was turned off while asking.
        Some(Err(_)) => Decision::Deny,
        None => {
            *consent = Some(Consent::TimedOut);
            return Err(Stop::Refused(Consent::TimedOut));
        }
    };
    drop(pending);
    ctx.grants.lock_safe().record(&tool, &scope, decision, always);
    let given = match decision {
        Decision::Allow => Consent::Allowed,
        Decision::AllowSession => Consent::AllowedForSession,
        Decision::Deny => Consent::Denied,
    };
    *consent = Some(given);
    if given == Consent::Denied { Err(Stop::Refused(given)) } else { Ok(()) }
}

/// Waits for the answer to `prompt` until its deadline, which More Time may move later while the
/// call waits (`Host::expires`). None when the time runs out; the receiver's error when the prompt
/// was withdrawn. It sleeps for durations rather than to clock times, so a paused clock runs it in tests.
async fn answer_in_time(host: &dyn Host, prompt: &Prompt, mut answer: oneshot::Receiver<Decision>) -> Option<Result<Decision, oneshot::error::RecvError>> {
    let mut deadline = prompt.expires_ms;
    let mut wait = CONFIRM_TIMEOUT;
    loop {
        match tokio::time::timeout(wait, &mut answer).await {
            Ok(result) => return Some(result),
            Err(_) => match host.expires(prompt.id) {
                Some(later) if later > deadline => {
                    wait = Duration::from_millis(later - deadline);
                    deadline = later;
                }
                // An answer that came in as the time ran out still counts.
                _ => return answer.try_recv().ok().map(Ok),
            },
        }
    }
}

/// The backend after asking: the user may have switched engines while the prompt was open.
fn still_active(ctx: &Ctx, engine: EngineKind) -> Result<Backend, Stop> {
    let backend = ctx.host.backend()?;
    if backend.kind != engine {
        return Err(EngineError::EngineChanged.into());
    }
    Ok(backend)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// An agent's action in the Activity panel, cancellable from there like any job.
struct Job {
    host: Arc<dyn Host>,
    id: String,
    engine: EngineKind,
    client: String,
    done: String,
    failed: String,
    token: CancellationToken,
    finished: bool,
}

impl Job {
    fn start(ctx: &Ctx, engine: EngineKind, kind: &'static str, title: String, done: String) -> Result<Job, Stop> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("mcp-{:x}-{}", now_ms(), NEXT.fetch_add(1, Ordering::Relaxed));
        let token = ctx.host.start_job(&id)?;
        ctx.host.job(JobEvent::Started { job_id: id.clone(), engine, kind, title: title.clone(), client: ctx.client.clone() });
        Ok(Job { host: ctx.host.clone(), id, engine, client: ctx.client.clone(), done, failed: format!("{title} failed"), token, finished: false })
    }

    fn logger(&self) -> impl FnMut(String) + Send + 'static {
        let (host, id) = (self.host.clone(), self.id.clone());
        move |line: String| {
            let line = strip_ansi(&line).trim().to_string();
            if !line.is_empty() {
                host.job(JobEvent::Output { job_id: id.clone(), line: truncate(redact::line(&line), MAX_LOG_LINE_CHARS) });
            }
        }
    }

    fn end(&mut self, status: &'static str, error: Option<Value>) {
        self.finished = true;
        self.host.finish_job(&self.id);
        let title = if status == "succeeded" { self.done.clone() } else { self.failed.clone() };
        self.host.job(JobEvent::Finished { job_id: self.id.clone(), engine: self.engine, status, title, client: self.client.clone(), error });
    }

    fn finish<T>(mut self, result: &EngineResult<T>) {
        match result {
            Ok(_) => self.end("succeeded", None),
            Err(EngineError::Cancelled) => self.end("cancelled", None),
            Err(e) => self.end("failed", serde_json::to_value(e).ok()),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.finished {
            self.token.cancel();
            self.end("cancelled", None);
        }
    }
}

async fn container_lifecycle(ctx: &Ctx, spec: &Spec, a: ContainerArgs, action: ContainerAction, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let c = find_container(&backend, &a.container).await?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let (name, image) = (c.name.as_str(), c.image.as_str());
    let running = c.state == ContainerState::Running;
    let (title, detail, verb, done) = match action {
        ContainerAction::Start if running => return Ok(format!("{name} is already running.")),
        ContainerAction::Stop if !running => return Ok(format!("{name} isn't running.")),
        ContainerAction::Start => (format!("Start {name}?"), format!("Starts the container {name} ({image}) on {on}."), "Start", "Started"),
        ContainerAction::Stop => (
            format!("Stop {name}?"),
            format!("Stops the container {name} ({image}) on {on}. Its processes get a few seconds to exit before they're ended. Nothing is deleted."),
            "Stop",
            "Stopped",
        ),
        _ => (format!("Restart {name}?"), format!("Stops and starts the container {name} ({image}) on {on}."), "Restart", "Restarted"),
    };
    ask(ctx, spec, engine, title, detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("{verb} {name}"), format!("{done} {name}"))?;
    let actor = crate::timeline::Actor::from_client(&ctx.client);
    let acting = crate::timeline::acting(engine, crate::timeline::Target::container(&c.id, Some(name)), crate::timeline::Expect::of(action), actor.clone());
    let result = backend.container_action(&c.id, action).await;
    if let Err(e) = &result {
        crate::timeline::action_failed(engine, &c.id, Some(name), crate::timeline::Expect::verb(action), e, actor);
    }
    drop(acting);
    job.finish(&result);
    result?;
    Ok(format!("{done} {name} on {on}."))
}

async fn remove_container(ctx: &Ctx, spec: &Spec, a: RemoveContainerArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let c = find_container(&backend, &a.container).await?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let (name, image) = (c.name.as_str(), c.image.as_str());
    let running = matches!(c.state, ContainerState::Running | ContainerState::Restarting | ContainerState::Paused);
    if running && !a.force {
        return Err(Stop::Invalid(format!("{name} is running. Stop it first, or call remove_container with force set to true to stop and remove it.")));
    }
    let detail = format!(
        "Deletes the container {name} ({image}) from {on}{}. Anything it wrote outside its volumes is lost. Its volumes and image stay. This can't be undone.",
        if running { ", stopping it first" } else { "" }
    );
    ask(ctx, spec, engine, format!("Remove {name}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Remove {name}"), format!("Removed {name}"))?;
    let actor = crate::timeline::Actor::from_client(&ctx.client);
    let acting = crate::timeline::acting(engine, crate::timeline::Target::container(&c.id, Some(name)), crate::timeline::Expect::Remove, actor.clone());
    let result = backend.remove(ObjectType::Container, &c.id, a.force).await;
    if let Err(e) = &result {
        crate::timeline::action_failed(engine, &c.id, Some(name), "remove", e, actor);
    }
    drop(acting);
    job.finish(&result);
    result?;
    Ok(format!("Removed {name} from {on}."))
}

async fn rename_container(ctx: &Ctx, spec: &Spec, a: RenameArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    // What the engine can do and the name are checked before the engine or the user is asked.
    let name = engine::ops::container_name(&a.name)?;
    backend.args_rename(&a.container, &name)?;
    let c = find_container(&backend, &a.container).await?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    if c.name == name {
        return Ok(format!("{name} already has that name."));
    }
    if backend.containers().await?.iter().any(|other| other.name == name) {
        return Err(Stop::Invalid(format!("A container named {name} already exists on {on}. Choose another name.")));
    }
    let mut detail = format!("Renames the container {} ({}) on {on} to {name}. It keeps running, with the same ID, settings and files.", c.name, c.image);
    if let Some(app) = &c.compose_project {
        detail.push_str(&format!(" It belongs to the app {app}, which finds it by name, so starting {app} again makes another {}.", c.name));
    }
    ask(ctx, spec, engine, format!("Rename {} to {name}?", c.name), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Rename {} to {name}", c.name), format!("Renamed {} to {name}", c.name))?;
    let result = backend.rename_as(&c.id, &name, crate::timeline::Actor::from_client(&ctx.client)).await;
    job.finish(&result);
    result?;
    Ok(format!("Renamed {} to {name} on {on}.", c.name))
}

async fn commit_container(ctx: &Ctx, spec: &Spec, a: CommitArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let commit = engine::ops::CommitSpec { reference: a.image, message: a.message, author: a.author, pause: a.pause.unwrap_or(true) };
    backend.args_commit(&a.container, &commit)?;
    let reference = engine::ops::commit_reference(&commit.reference)?;
    let c = find_container(&backend, &a.container).await?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let pausing = commit.pause && engine != EngineKind::Apple && c.state == ContainerState::Running;
    let detail = format!(
        "Saves the files in the container {} ({}) as a new image, {reference}, on {on}{}. If an image already has that name, the name moves to the new one. The container isn't changed.",
        c.name,
        c.image,
        if pausing { ", pausing it while the image is written" } else { "" }
    );
    ask(ctx, spec, engine, format!("Commit {} to {reference}?", c.name), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Commit {} to {reference}", c.name), format!("Committed {} to {reference}", c.name))?;
    let mut log = job.logger();
    let result = backend.commit_as(&c.id, &commit, job.token.clone(), &mut log, crate::timeline::Actor::from_client(&ctx.client)).await;
    job.finish(&result);
    let id = result?;
    let short = id.trim_start_matches("sha256:").chars().take(12).collect::<String>();
    Ok(if short.is_empty() {
        format!("Committed {} to {reference} on {on}.", c.name)
    } else {
        format!("Committed {} to {reference} (image {short}) on {on}.", c.name)
    })
}

async fn pull_image(ctx: &Ctx, spec: &Spec, a: PullArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let reference = image_reference(&a.reference).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    // Refused before the user is asked, as invalid input is.
    crate::org::allow::enforce(backend.kind, &reference)?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let mut detail = format!(
        "Downloads {reference} from its registry to {on}. If another image already has this name, the name moves to the new one; running containers keep the image they started with."
    );
    let scope = pull_scope(ctx, spec, &backend, &reference, &mut detail, consent).await?;
    ask_with(ctx, spec, engine, &scope, format!("Pull {reference}?"), detail, None, consent).await?;
    let backend = still_active(ctx, engine)?;
    let args = backend.args_pull(&reference)?;
    let job = Job::start(ctx, engine, "pull", format!("Pull {reference}"), format!("Pulled {reference}"))?;
    let result = pull(&backend, &args, &job).await;
    crate::insights::record_pull(engine, &reference, &result);
    job.finish(&result);
    result?;
    Ok(format!("Pulled {reference} to {on}."))
}

/// Streams a pull's per-layer progress into the job, as the Pull dialog does.
async fn pull(backend: &Backend, args: &[String], job: &Job) -> EngineResult<()> {
    let mut progress = PullProgress::default();
    let mut received = false;
    let mut sent = Instant::now() - Duration::from_secs(1);
    let mut send = |progress: &PullProgress, force: bool| {
        if force || sent.elapsed() >= Duration::from_millis(150) {
            sent = Instant::now();
            job.host.job(JobEvent::Progress { job_id: job.id.clone(), progress: progress.clone() });
        }
    };
    // A pseudo-console first: piped engine CLIs hold transfer output until they exit.
    let pty = crate::pty::stream_pty(&backend.exe, args, job.token.clone(), |line| {
        received = true;
        if apply_pull_line(&mut progress, &line) {
            send(&progress, false);
        }
    })
    .await;
    let result = match pty {
        Err(EngineError::Io(_)) if !received => {
            stream_lines(&backend.exe, args, job.token.clone(), |signal| {
                if let Signal::Line { text, .. } = signal
                    && apply_pull_line(&mut progress, &text)
                {
                    send(&progress, false);
                }
            })
            .await
        }
        other => other,
    };
    send(&progress, true);
    result
}

/// What an app tool does, and how to say it.
fn app_plan(tool: &str, app: &AppModel, remove_volumes: bool, on: &str) -> Result<(AppAction, String, String, &'static str, &'static str), Stop> {
    let name = &app.name;
    let file = known_file(app);
    let created: usize = app.workloads.iter().flat_map(|w| &w.containers).filter(|c| c.container_id.is_some()).count();
    let services = app.workloads.len();
    let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    Ok(match (tool, file) {
        ("start_app", Some(f)) | ("apply_app_changes", Some(f)) => (
            AppAction::Up,
            if tool == "start_app" { format!("Start {name}?") } else { format!("Apply changes to {name}?") },
            format!(
                "Reads {f} and brings {name} up on {on}: creates what's missing ({}), recreates services whose configuration changed, and starts them. It may pull or build images the file names.",
                plural(services, "service", "services")
            ),
            if tool == "start_app" { "Start" } else { "Apply changes to" },
            if tool == "start_app" { "Started" } else { "Applied changes to" },
        ),
        ("apply_app_changes", None) => return Err(Stop::Invalid(no_file(name))),
        ("start_app", None) if created == 0 => return Err(Stop::Invalid(no_file(name))),
        ("start_app", None) => (AppAction::Start, format!("Start {name}?"), format!("Starts {name}'s stopped containers on {on}."), "Start", "Started"),
        ("stop_app", _) => (
            AppAction::Stop,
            format!("Stop {name}?"),
            format!("Stops {name}'s {} on {on}. Nothing is deleted.", plural(app.running, "running container", "running containers")),
            "Stop",
            "Stopped",
        ),
        ("restart_app", _) if created == 0 => return Err(Stop::Invalid(format!("{name} has no containers yet. Start it to create them."))),
        ("restart_app", _) => (AppAction::Restart, format!("Restart {name}?"), format!("Restarts {name}'s {} on {on}.", plural(created, "container", "containers")), "Restart", "Restarted"),
        _ => {
            let volumes: Vec<&str> = app.volumes.iter().filter(|v| !v.external).map(|v| v.name.as_str()).collect();
            let detail = if remove_volumes && !volumes.is_empty() {
                format!(
                    "Deletes {name}'s containers and networks from {on}, and its volumes {} with all the data in them. Images and the compose file stay. This can't be undone.",
                    volumes.join(", ")
                )
            } else {
                format!("Deletes {name}'s containers and networks from {on}. Volumes keep their data, and starting the app again recreates everything else.")
            };
            (AppAction::Down, if remove_volumes { format!("Remove {name} and its data?") } else { format!("Remove {name}?") }, detail, "Remove", "Removed")
        }
    })
}

async fn app_action(ctx: &Ctx, spec: &Spec, app: &str, remove_volumes: bool, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let model = find_app(ctx, &backend, app).await?;
    let (action, title, mut detail, verb, done) = app_plan(spec.name, &model, remove_volumes, on)?;
    if action == AppAction::Stop && model.running == 0 {
        return Ok(format!("{} isn't running.", model.name));
    }
    // The file may be one the agent wrote, so what it reaches on this computer is listed, a network
    // mode reaching past the containers is refused, and the run reads exactly what was checked.
    let mut host = Vec::new();
    let mut checked = None;
    if action == AppAction::Up
        && let Some(file) = known_file(&model)
    {
        detail.push_str(&preflight_note(&backend, &file).await);
        let (project, inputs) = stacks::load_checked(ctx, Path::new(&file));
        if let Ok(project) = &project {
            if let Some(refusal) = stacks::network_refusal(project) {
                return Err(Stop::Invalid(refusal));
            }
            host = stacks::host_access(project);
        }
        checked = Some(inputs);
    }
    ask_reaching(ctx, spec, engine, title, detail, host, consent).await?;
    let op = AppOp { action, name: model.name.clone(), file: known_file(&model), remove_volumes, checked };
    run_app_op(ctx, spec, engine, op, verb, done).await
}

/// What preflight found that may stop an app from starting, as a sentence for a prompt.
async fn preflight_note(backend: &Backend, file: &str) -> String {
    let report = crate::preflight::run(backend, Path::new(file)).await;
    let problems: Vec<&str> = report.findings.iter().filter(|f| f.severity == netdiag::findings::Severity::Problem).map(|f| f.title.as_str()).collect();
    if problems.is_empty() {
        return String::new();
    }
    format!(
        " Preflight found {} that may stop it from starting: {}.",
        if problems.len() == 1 { "a problem".into() } else { format!("{} problems", problems.len()) },
        problems.join("; ")
    )
}

/// Runs an app action the user allowed, as a job in Quayside's Activity, on the engine they allowed it on.
async fn run_app_op(ctx: &Ctx, spec: &Spec, engine: EngineKind, op: AppOp, verb: &str, done: &str) -> Result<String, Stop> {
    let backend = still_active(ctx, engine)?;
    let on = engine.display_name();
    let (action, name) = (op.action, op.name.clone());
    let job = Job::start(ctx, engine, "task", format!("{verb} {name}"), format!("{done} {name}"))?;
    ctx.host.app_action(engine, &op, AppStage::Before);
    let mut log = job.logger();
    let scope = crate::timeline::Scope::new(crate::timeline::Actor::from_client(&ctx.client)).tool(spec.name);
    let work = crate::apps::run(&backend, &op, &job.token, &mut log);
    // Changes an agent applies get a save point of the data a recreated service mounts.
    let work: std::pin::Pin<Box<dyn Future<Output = EngineResult<()>> + Send + '_>> = if action == AppAction::Up {
        Box::pin(crate::savepoints::guarding(engine, crate::savepoints::Trigger::Agent { app: name.clone(), client: ctx.client.clone() }, work))
    } else {
        Box::pin(work)
    };
    let result = crate::timeline::app_op(engine, &name, action, op.remove_volumes, scope, work).await;
    job.finish(&result);
    result?;
    ctx.host.app_action(engine, &op, AppStage::Succeeded);
    Ok(format!("{done} {name} on {on}."))
}

async fn network_trace(ctx: &Ctx, spec: &Spec, a: TraceArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let source = find_container(&backend, &a.from).await?;
    if source.state != ContainerState::Running {
        return Err(Stop::Invalid(format!("Start {} first: a stopped container has no network to trace from.", source.name)));
    }
    let target = operand(&a.to, "target")?;
    netdiag::trace::parse_target(&target)?;
    let to = match a.port {
        Some(port) if !target.contains(':') => format!("{target}:{port}"),
        _ => target.clone(),
    };
    let detail = format!(
        "Runs a short-lived helper container in {}'s network on {on} to look up {to}, connect to it and, for web ports, send one request. The helper is removed when the trace ends.{}",
        source.name,
        if a.allow_helper_pull { " If the engine doesn't have Quayside's helper image yet, it's pulled first." } else { "" }
    );
    ask(ctx, spec, engine, format!("Trace a request from {} to {to}?", source.name), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Trace {} → {to}", source.name), format!("Traced {} → {to}", source.name))?;
    let request = netdiag::TraceRequest { source: source.id.clone(), target, port: a.port, allow_pull: a.allow_helper_pull };
    let result = netdiag::run_trace(&backend, request, job.token.clone(), |_| {}).await;
    if let Ok(report) = &result
        && let Some(verdict) = &report.verdict
    {
        (job.logger())(serde_json::to_value(verdict).ok().and_then(|v| v.get("title").and_then(Value::as_str).map(str::to_string)).unwrap_or_default());
    }
    job.finish(&result);
    Ok(render(json!(result?)))
}

async fn network_doctor(ctx: &Ctx, spec: &Spec, a: DoctorArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    use netdiag::doctor::{self, checks::DoctorRequest};
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let target = doctor::checks::target(a.to.as_deref())?;
    let source = match a.from.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(from) => {
            let found = find_container(&backend, from).await?;
            if found.state != ContainerState::Running {
                return Err(Stop::Invalid(format!("Start {} first: a stopped container has no network to check from.", found.name)));
            }
            Some(found)
        }
        None => None,
    };
    let from = source.as_ref().map_or_else(|| "a new container".to_string(), |s| s.name.clone());
    let detail = format!(
        "Runs a short-lived helper container in {}'s network on {on} to look up {}, connect, check TLS and packet sizes, and checks the same from this PC, its proxy and routes. Helpers are removed when it ends.{}",
        source.as_ref().map_or("a new container", |s| s.name.as_str()),
        target.host,
        if a.allow_helper_pull { " If the engine doesn't have Quayside's helper image yet, it's pulled first." } else { "" }
    );
    ask(ctx, spec, engine, format!("Run Network Doctor from {from} to {}?", target.host), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Check the way from {from} to {}", target.host), format!("Checked the way from {from} to {}", target.host))?;
    let request = DoctorRequest { source: source.map(|s| s.id), target: a.to, allow_pull: a.allow_helper_pull };
    let result = doctor::run(&backend, request, job.token.clone(), &|_| {}).await;
    if let Ok(report) = &result
        && let Some(verdict) = &report.verdict
    {
        (job.logger())(verdict.summary.clone());
    }
    job.finish(&result);
    let report = result?;
    // The steps without their raw evidence: the verdict and each step's sentence carry it.
    let steps: Vec<Value> = report.steps.iter().map(|s| json!({ "step": s.title, "status": s.status, "summary": s.summary, "explanation": s.explanation })).collect();
    Ok(render(json!({ "verdict": report.verdict, "steps": steps, "elapsedMs": report.elapsed_ms })))
}

async fn scan_image(ctx: &Ctx, spec: &Spec, a: ScanArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let tagged = |i: &crate::engine::model::Image| match (&i.repository, &i.tag) {
        (Some(r), Some(t)) if t != "<none>" => format!("{r}:{t}"),
        (Some(r), _) => r.clone(),
        _ => String::new(),
    };
    let found = backend
        .images()
        .await?
        .into_iter()
        .find(|i| tagged(i) == requested || (!requested.contains(':') && tagged(i) == format!("{requested}:latest")) || i.id == requested);
    let Some(found) = found else {
        return Err(Stop::Invalid(format!("{requested} isn't on {on}. Pull it first, or check list_images.")));
    };
    // Reports are kept under the image's full name, as the Security page shows it.
    let image = Some(tagged(&found)).filter(|t| !t.is_empty()).unwrap_or(requested);
    let data_dir = ctx.host.data_dir();
    let chosen = crate::security::choose(crate::security::detect(&data_dir).await, a.scanner);
    if chosen.is_empty() {
        return Err(Stop::Invalid("Neither Trivy nor Grype is installed. The user can install one from Quayside's Security page.".into()));
    }
    let scanner = chosen.iter().map(|s| s.kind.name()).collect::<Vec<_>>().join(" and ");
    let detail = format!(
        "Exports {image} from {on} to a temporary file and scans it with {scanner} on this PC. The report is saved in Quayside; the image isn't changed. Scanners may download their vulnerability database first."
    );
    ask(ctx, spec, engine, format!("Scan {image} for vulnerabilities?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Scan {image}"), format!("Scanned {image}"))?;
    let mut log = job.logger();
    let result = crate::security::scan(&backend, &data_dir, &chosen, &image, Some(found.id.clone()), &job.token, &mut log).await;
    job.finish(&result);
    let mut report = result?;
    let total = report.vulnerabilities.len();
    report.vulnerabilities.truncate(20);
    let mut value = json!(report);
    value["omitted"] = json!(total.saturating_sub(20));
    Ok(render(value))
}

// ───────────── Image updates ─────────────

/// A tag on the active engine, as the update tools take it: `name` means `name:latest`.
fn tag_reference(value: &str) -> Result<String, Stop> {
    let v = image_reference(value).map_err(Stop::Invalid)?;
    if v.contains('@') {
        return Err(Stop::Invalid(format!("{v} names a digest. Give the image's tag, such as postgres:17.")));
    }
    let slash = v.rfind('/').map_or(0, |i| i + 1);
    Ok(if v[slash..].contains(':') { v } else { format!("{v}:latest") })
}

async fn check_image_updates(ctx: &Ctx, a: UpdatesArgs) -> Result<Value, Stop> {
    use crate::layers::updates::CheckEvent;
    let backend = ctx.host.backend()?;
    let refs = a.images.map(|list| list.iter().map(|r| tag_reference(r)).collect::<Result<Vec<_>, _>>()).transpose()?;
    if refs.as_ref().is_some_and(|r| r.len() > 200) {
        return Err(Stop::Invalid("Give at most 200 images.".into()));
    }
    let mut checks = Vec::new();
    let summary = crate::layers::updates::check(&backend, &ctx.host.data_dir(), refs.as_deref(), a.force, &CancellationToken::new(), |event| {
        if let CheckEvent::Checked { checks: more, .. } = event {
            checks.extend(more);
        }
    })
    .await?;
    // Updates and problems first: they're what an agent acts on.
    crate::layers::updates::by_urgency(&mut checks);
    let images: Vec<Value> = checks
        .into_iter()
        .map(|c| json!({ "image": c.reference, "status": c.status, "current": c.current, "latest": c.latest, "published": c.published, "reason": c.message }))
        .collect();
    Ok(json!({ "engine": backend.kind, "summary": summary, "images": capped(images, MAX_ITEMS) }))
}

async fn get_image_update(ctx: &Ctx, a: ImageArgs) -> Result<Value, Stop> {
    let reference = tag_reference(&a.image)?;
    let backend = ctx.host.backend()?;
    let data_dir = ctx.host.data_dir();
    let token = CancellationToken::new();
    let mut update = crate::layers::updates::preview::preview(&backend, &data_dir, &reference, None, &token, |_| {}).await?;
    let (latest, current) = (update.latest.digest.clone(), update.current.digest.clone());
    let trust = match crate::layers::updates::trust::recalled(&latest) {
        Some(report) => Some(report),
        None => crate::layers::updates::trust::check(&data_dir, &update.reference, &latest, Some(&current), &token).await.ok(),
    };
    update.config.truncate(60);
    if let Some(p) = update.packages.as_mut() {
        p.changes.truncate(60);
    }
    Ok(json!({ "update": update, "trust": trust }))
}

async fn update_image(ctx: &Ctx, spec: &Spec, a: UpdateArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    use crate::layers::updates::{Status, apply::UpdateEvent, runs, target};
    let reference = tag_reference(&a.image)?;
    let tag = target(&reference).ok_or_else(|| Stop::Invalid(format!("{reference} isn't an image tag Quayside can update.")))?;
    let recreate = a.recreate.unwrap_or(true);
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let data_dir = ctx.host.data_dir();
    // The agent may write the name in full (docker.io/library/…); results are kept as the engine lists it.
    let found =
        |data_dir: &Path| crate::layers::updates::updates(data_dir, engine).checks.into_iter().find(|c| target(&c.reference).is_some_and(|t| t.key == tag.key));
    let mut check = found(&data_dir).filter(|c| c.status == Status::UpdateAvailable);
    if check.is_none() {
        crate::layers::updates::check(&backend, &data_dir, Some(std::slice::from_ref(&reference)), true, &CancellationToken::new(), |_| {}).await?;
        check = found(&data_dir);
    }
    let check = check.ok_or_else(|| Stop::Invalid(format!("{reference} isn't on {on}. list_images shows its images.")))?;
    let reference = check.reference.clone();
    let latest = match (check.status, check.latest.clone()) {
        (Status::UpdateAvailable, Some(latest)) => latest,
        (Status::UpToDate, _) => return Ok(format!("{reference} is already up to date on {on}.")),
        _ => return Err(Stop::Invalid(check.message.unwrap_or_else(|| format!("Quayside couldn't check {reference} for updates.")))),
    };
    let short: String = latest.trim_start_matches("sha256:").chars().take(12).collect();
    let users: Vec<String> = backend.containers().await?.into_iter().filter(|c| runs(&c.image, &tag, &check.image_id)).map(|c| c.name).collect();
    let published = check.published.as_deref().map(|p| format!(", published {}", p.get(..10).unwrap_or(p))).unwrap_or_default();
    let recreates = if recreate && !users.is_empty() { format!(", then recreates {}", users.join(", ")) } else { String::new() };
    let detail = format!(
        "Pulls the image {reference} points at now ({short}{published}) from {} to {on}, moves {reference} to it{recreates}. The image it replaces is kept for 7 days, so you can roll back on the Images page.",
        check.registry
    );
    ask(ctx, spec, engine, format!("Update {reference}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "pull", format!("Update {reference}"), format!("Updated {reference}"))?;
    let result = {
        let (host, id) = (job.host.clone(), job.id.clone());
        let mut log = job.logger();
        let mut emit = |event: UpdateEvent| match event {
            UpdateEvent::Pull { progress } => host.job(JobEvent::Progress { job_id: id.clone(), progress }),
            UpdateEvent::Line { text } => log(text),
        };
        let agent = crate::timeline::Scope::new(crate::timeline::Actor::from_client(&ctx.client)).tool(spec.name);
        let update = crate::layers::updates::apply::update(&backend, &data_dir, &reference, Some(&latest), recreate, &job.token, &mut emit);
        crate::timeline::by(agent, update).await
    };
    job.finish(&result);
    let outcome = result?;
    let mut text = format!("Updated {reference} on {on} to {short}.");
    if !outcome.recreated.is_empty() {
        text.push_str(&format!(" Recreated {}.", outcome.recreated.join(", ")));
    }
    for f in &outcome.failed {
        text.push_str(&format!(" Couldn't recreate {}: {}", f.name, f.message));
    }
    if let Some(saved) = &outcome.save_point {
        text.push_str(&format!(" {saved}"));
    }
    text.push_str(" The previous image is kept for 7 days; the user can roll back on the Images page.");
    Ok(text)
}

/// A diff as plain text: `+ added`, `- removed`, `  kept`, `…` for lines left out.
fn diff_text(diff: &[crate::ai::fix::DiffLine]) -> String {
    use crate::ai::fix::DiffKind;
    diff.iter()
        .map(|l| match l.kind {
            DiffKind::Add => format!("+ {}", l.text),
            DiffKind::Remove => format!("- {}", l.text),
            DiffKind::Context => format!("  {}", l.text),
            DiffKind::Gap => "  …".to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A file change checked and ready to ask about.
#[derive(Debug)]
struct EditPlan {
    patched: String,
    /// What the user sees: the change with secrets hidden.
    diff: Vec<crate::ai::fix::DiffLine>,
    /// The file as it was when the change was made, so a later write can tell it hasn't moved on.
    hash: String,
}

/// Applies edits to a file's text in memory and checks the result, without writing anything.
///
/// The diff the user approves comes from the same edits applied to the file as the model saw it
/// (secrets masked): what the model wrote shows literally, since it already knows it, and only
/// values it carried over through `[redacted]` stay hidden. If that view can't be built, doesn't
/// describe the same change, or shows nothing while the file would change, the edit is refused.
fn plan_edit(path: &Path, kind: files::FileKind, shown: &str, source: &str, edits: &[crate::ai::fix::Edit]) -> Result<EditPlan, String> {
    use crate::ai::fix;
    let tabs = kind != files::FileKind::Compose;
    let patched = fix::apply_edits_in(source, edits, shown, tabs).map_err(|e| format!("{e} Read it again with read_app_file and copy the lines exactly."))?;
    if patched == source {
        return Err(format!("The change leaves {shown} as it is."));
    }
    if patched.len() as u64 > files::MAX_FILE_BYTES {
        return Err(format!("With this change {shown} would be more than the {} KB Quayside edits, so it won't make it.", files::MAX_FILE_BYTES >> 10));
    }
    if kind == files::FileKind::Compose {
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        crate::engine::compose::parse_lenient(&patched, path, &dir, &crate::engine::compose::variables(&dir))
            .map_err(|e| format!("With this change {shown} no longer reads as a compose file ({e}), so Quayside won't make it."))?;
    }
    let hidden = format!("Quayside can't show this change to {shown} plainly, so it won't make it. Copy the lines exactly as read_app_file shows them, [redacted] included, and write any new value in full.");
    let before = files::masked(kind, source).0;
    let after = fix::apply_edits_in(&before, edits, shown, tabs).map_err(|_| hidden.clone())?;
    // The view must be the real change with only carried-over values hidden.
    if files::masked(kind, &after).0 != files::masked(kind, &patched).0 {
        return Err(hidden);
    }
    let diff = fix::diff(&before, &after, 3);
    if !diff.iter().any(|l| matches!(l.kind, fix::DiffKind::Add | fix::DiffKind::Remove)) {
        return Err(hidden);
    }
    Ok(EditPlan { patched, diff, hash: fix::fingerprint(source) })
}

/// Writes a planned change, only if the file is still the one it was planned on.
fn commit_edit(path: &Path, shown: &str, plan: &EditPlan) -> Result<(), String> {
    let current = files::read(path).map_err(|e| format!("{shown}: {e}"))?;
    if crate::ai::fix::fingerprint(&current) != plan.hash {
        return Err(format!("{shown} changed while the user was deciding, so Quayside left it alone. Read it again."));
    }
    crate::persist::write_atomic(path, plan.patched.as_bytes()).map_err(|e| format!("Quayside couldn't save {shown}: {e}"))
}

async fn edit_app_file(ctx: &Ctx, spec: &Spec, a: EditFileArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    use crate::ai::fix;
    let engine = ctx.host.backend()?.kind;
    let scope = file_scope(ctx, a.app.as_deref(), a.build.as_deref()).await?;
    let found = &scope.files;
    if a.edits.is_empty() || a.edits.len() > 20 {
        return Err(Stop::Invalid("Give between 1 and 20 edits.".into()));
    }
    let rebuild = if scope.build { "rebuild_image runs the build again with it." } else { "rebuild_service builds the image again with it." };
    let (path, kind) = match found.resolve(&a.path) {
        Ok(found) => found,
        Err(missing) => {
            let ignore = Path::new(a.path.trim()).file_name().is_some_and(|n| files::kind_of(&n.to_string_lossy()) == Some(files::FileKind::Ignore));
            if !ignore {
                return Err(Stop::Invalid(missing));
            }
            let path = found.resolve_new(&a.path).map_err(Stop::Invalid)?;
            let shown = found.shown(&path);
            let text = new_file_text(&shown, &a.edits)?;
            // The model wrote all of it, so it shows exactly as it will be saved.
            let diff = fix::diff("", &text, 3);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.clone());
            let detail = format!(
                "Creates {shown} in {} with the {} shown, so the build stops sending those files to the engine. Nothing is rebuilt until you allow that separately.",
                scope.place,
                if text.lines().count() == 1 { "line".to_string() } else { format!("{} lines", text.lines().count()) }
            );
            ask_with(ctx, spec, engine, &confirm::engine_scope(engine), format!("Create {name}?"), detail, Some(diff.clone()), consent).await?;
            let kept = keep_for_undo(ctx, &scope, a.build.as_deref(), engine, &path, &shown, None, &text)?;
            commit_new(&path, &shown, &text).map_err(|e| {
                super::undo::discard(&ctx.host.data_dir(), &kept);
                Stop::Invalid(e)
            })?;
            if !scope.build {
                let title = crate::timeline::edited_title(&path, "Created");
                crate::timeline::file_edited(
                    engine,
                    &scope.name,
                    &path,
                    None,
                    Some(&text),
                    &title,
                    crate::timeline::Actor::from_client(&ctx.client),
                    Some("edit_app_file"),
                );
            }
            return Ok(bounded(format!("Created {shown}:\n{}\nNothing was rebuilt. {rebuild} undo_app_file_edit deletes it again.", diff_text(&diff))));
        }
    };
    let shown = found.shown(&path);
    if !kind.editable() {
        return Err(Stop::Invalid(format!("{shown} holds values Quayside keeps hidden, so it can't be edited this way. Say what to change and the user can edit it.")));
    }
    if !found.editable(&path) {
        return Err(Stop::Invalid(format!("{shown} is outside {}, so Quayside only reads it. Say what to change and the user can edit it.", scope.place)));
    }
    let place = if found.in_base(&path) { scope.place.clone() } else { format!("the folder {}", path.parent().map(|p| found.shown(p)).unwrap_or_default()) };
    let source = files::read(&path).map_err(|e| Stop::Invalid(format!("{shown}: {e}")))?;
    let edits: Vec<fix::Edit> = a.edits.into_iter().map(|e| fix::Edit { find: e.find, replace: e.replace }).collect();
    let plan = plan_edit(&path, kind, &shown, &source, &edits).map_err(Stop::Invalid)?;
    let added = plan.diff.iter().filter(|l| l.kind == fix::DiffKind::Add).count();
    let removed = plan.diff.iter().filter(|l| l.kind == fix::DiffKind::Remove).count();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.clone());
    let lines = |n: usize| if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
    let detail = format!(
        "Saves {shown} in {} with the change shown: {} added, {} removed. Everything else in the file stays as it is, comments included. Nothing is rebuilt or restarted until you allow that separately.",
        place,
        lines(added),
        lines(removed)
    );
    ask_with(ctx, spec, engine, &confirm::engine_scope(engine), format!("Change {name}?"), detail, Some(plan.diff.clone()), consent).await?;
    let kept = keep_for_undo(ctx, &scope, a.build.as_deref(), engine, &path, &shown, Some(&source), &plan.patched)?;
    commit_edit(&path, &shown, &plan).map_err(|e| {
        super::undo::discard(&ctx.host.data_dir(), &kept);
        Stop::Invalid(e)
    })?;
    if !scope.build {
        let title = crate::timeline::edited_title(&path, "Edited");
        crate::timeline::file_edited(
            engine,
            &scope.name,
            &path,
            Some(&source),
            Some(&plan.patched),
            &title,
            crate::timeline::Actor::from_client(&ctx.client),
            Some("edit_app_file"),
        );
    }
    let next = match kind {
        files::FileKind::Compose => "Nothing was restarted. apply_app_changes recreates what changed; get_preflight checks the file first.".to_string(),
        _ => format!("Nothing was rebuilt. {rebuild}"),
    };
    Ok(bounded(format!("Changed {shown}:\n{}\n{next} undo_app_file_edit puts the old version back.", diff_text(&plan.diff))))
}

/// Keeps a file's old text (None: it didn't exist) so the user, or undo_app_file_edit, can put it back.
#[allow(clippy::too_many_arguments)]
fn keep_for_undo(ctx: &Ctx, scope: &FileScope, build: Option<&str>, engine: EngineKind, path: &Path, shown: &str, before: Option<&str>, text: &str) -> Result<String, Stop> {
    let new = super::undo::NewEdit { client: &ctx.client, engine, owner: &scope.name, build: build.map(str::trim).filter(|_| scope.build), path, shown };
    super::undo::keep(&ctx.host.data_dir(), new, before, text).map_err(Stop::Invalid)
}

/// Puts back what edit_app_file replaced, or deletes the file it created, after asking.
async fn undo_app_file_edit(ctx: &Ctx, spec: &Spec, a: FileArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    use crate::ai::fix;
    let engine = ctx.host.backend()?.kind;
    let scope = file_scope(ctx, a.app.as_deref(), a.build.as_deref()).await?;
    let (path, kind) = scope.files.resolve(&a.path).map_err(Stop::Invalid)?;
    let shown = scope.files.shown(&path);
    let data = ctx.host.data_dir();
    let edit = super::undo::latest(&data, &path)
        .ok_or_else(|| Stop::Invalid(format!("Quayside has no change to {shown} to undo. It keeps the last {} changes edit_app_file made.", super::undo::KEEP)))?;
    let restore = super::undo::prepare(&data, &edit.id).map_err(Stop::Invalid)?;
    let before = files::masked(kind, &restore.current).0;
    let after = restore.previous.as_deref().map(|p| files::masked(kind, p).0).unwrap_or_default();
    let diff = fix::diff(&before, &after, 3);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.clone());
    let who = &restore.edit.client;
    let (title, detail) = match restore.previous {
        None => (format!("Delete {name}?"), format!("Undoes {who}'s change: deletes {shown}, which it created in {}. Nothing is rebuilt until you allow that separately.", scope.place)),
        Some(_) => (
            format!("Undo the change to {name}?"),
            format!("Puts {shown} in {} back the way it was before {who} changed it, as shown. Nothing is rebuilt or restarted until you allow that separately.", scope.place),
        ),
    };
    ask_with(ctx, spec, engine, &confirm::engine_scope(engine), title, detail, Some(diff.clone()), consent).await?;
    super::undo::apply(&data, &restore).map_err(Stop::Invalid)?;
    if !scope.build {
        let title = crate::timeline::edited_title(&path, if restore.previous.is_some() { "Undid an edit to" } else { "Deleted" });
        crate::timeline::file_edited(
            engine,
            &scope.name,
            &path,
            Some(&restore.current),
            restore.previous.as_deref(),
            &title,
            crate::timeline::Actor::from_client(&ctx.client),
            Some("undo_app_file_edit"),
        );
    }
    Ok(bounded(match restore.previous {
        None => format!("Deleted {shown}."),
        Some(_) => format!("Put back the old {shown}:\n{}", diff_text(&diff)),
    }))
}

/// A new file's text: one edit with an empty find, whose replace is the whole file.
fn new_file_text(shown: &str, edits: &[EditArg]) -> Result<String, Stop> {
    match edits {
        [only] if only.find.trim().is_empty() && !only.replace.trim().is_empty() => {
            let text = only.replace.replace("\r\n", "\n");
            let text = if text.ends_with('\n') { text } else { format!("{text}\n") };
            if text.len() as u64 > files::MAX_FILE_BYTES {
                return Err(Stop::Invalid(format!("{shown} would be more than the {} KB Quayside edits.", files::MAX_FILE_BYTES >> 10)));
            }
            Ok(text)
        }
        _ => Err(Stop::Invalid(format!("{shown} doesn't exist yet. To create it, give one edit with an empty find and the whole file as replace."))),
    }
}

/// Writes a new file, only if nothing appeared there while the user was deciding.
fn commit_new(path: &Path, shown: &str, text: &str) -> Result<(), String> {
    if path.exists() {
        return Err(format!("{shown} appeared while the user was deciding, so Quayside left it alone. Read it, then edit it."));
    }
    crate::persist::write_atomic(path, text.as_bytes()).map_err(|e| format!("Quayside couldn't save {shown}: {e}"))
}

/// An app's containers for one service.
async fn service_containers(ctx: &Ctx, backend: &Backend, a: &ServiceArgs) -> Result<(AppModel, String, Vec<Container>), Stop> {
    let model = find_app(ctx, backend, &a.app).await?;
    let service = operand(&a.service, "service")?;
    let members: Vec<Container> = backend
        .containers()
        .await?
        .into_iter()
        .filter(|c| c.compose_project.as_deref() == Some(model.name.as_str()) && c.compose_service.as_deref() == Some(service.as_str()))
        .collect();
    Ok((model, service, members))
}

async fn restart_service(ctx: &Ctx, spec: &Spec, a: ServiceArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let (model, service, members) = service_containers(ctx, &backend, &a).await?;
    let app = model.name.as_str();
    if members.is_empty() {
        return Err(Stop::Invalid(format!("{app} has no containers for {service}. get_app lists its services, and start_app creates them.")));
    }
    let names: Vec<&str> = members.iter().map(|c| c.name.as_str()).collect();
    let detail = format!("Stops and starts {} on {on}. The app's other services keep running.", names.join(", "));
    ask(ctx, spec, engine, format!("Restart {service} in {app}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Restart {service} in {app}"), format!("Restarted {service} in {app}"))?;
    let actor = crate::timeline::Actor::from_client(&ctx.client);
    let acting = crate::timeline::acting(engine, crate::timeline::Target::service(app, &service), crate::timeline::Expect::Restart, actor.clone());
    let mut result = Ok(());
    for c in &members {
        result = backend.container_action(&c.id, ContainerAction::Restart).await;
        if let Err(e) = &result {
            crate::timeline::action_failed(engine, &c.id, Some(&c.name), "restart", e, actor.clone());
            break;
        }
    }
    drop(acting);
    job.finish(&result);
    result?;
    Ok(format!("Restarted {service} in {app} on {on}."))
}

async fn rebuild_service(ctx: &Ctx, spec: &Spec, a: ServiceArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let model = find_app(ctx, &backend, &a.app).await?;
    let app = model.name.clone();
    let file = known_file(&model).ok_or_else(|| Stop::Invalid(no_file(&app)))?;
    let project = crate::engine::compose::load(Path::new(&file))?;
    let service = operand(&a.service, "service")?;
    let s = project.services.iter().find(|s| s.name == service).ok_or_else(|| Stop::Invalid(format!("{app} has no service named {service}. get_app lists its services.")))?;
    let image = project.image(s);
    let detail = match crate::apps::build_spec(&project, s) {
        Some(b) => format!(
            "Builds {image} again on {on} from {}{}, then recreates {service}'s container with it. The app's other services keep running.",
            b.context,
            b.dockerfile.as_deref().map(|d| format!(" with {d}")).unwrap_or_default()
        ),
        None => format!("Pulls {image} again on {on}, then recreates {service}'s container if the image changed. The app's other services keep running."),
    };
    ask(ctx, spec, engine, format!("Rebuild {service} in {app}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Rebuild {service} in {app}"), format!("Rebuilt {service} in {app}"))?;
    let mut log = job.logger();
    let scope = crate::timeline::Scope::new(crate::timeline::Actor::from_client(&ctx.client)).kind(crate::timeline::Kind::Rebuild).tool(spec.name);
    // The data a recreated service mounts gets a save point first, under the agent's name.
    let trigger = crate::savepoints::Trigger::Agent { app: app.clone(), client: ctx.client.clone() };
    let work = crate::savepoints::guarding(engine, trigger, crate::apps::rebuild_service(&backend, &project, &service, &job.token, &mut log));
    let result = crate::timeline::by(scope.clone(), work).await;
    if let Err(e) = &result
        && !matches!(e, EngineError::Cancelled)
        && !scope.recorded.load(std::sync::atomic::Ordering::Relaxed)
    {
        crate::timeline::rebuild_failed(engine, &app, &service, &e.to_string(), scope);
    }
    job.finish(&result);
    result?;
    Ok(format!("Rebuilt {service} in {app} on {on}. Its logs and health say whether it works now."))
}

// ───────────── Images, volumes and space ─────────────

/// An image's `repository:tag`, or empty for an unnamed one.
fn tagged(i: &crate::engine::model::Image) -> String {
    match (&i.repository, &i.tag) {
        (Some(r), Some(t)) if r != "<none>" && t != "<none>" => format!("{r}:{t}"),
        (Some(r), _) if r != "<none>" => r.clone(),
        _ => String::new(),
    }
}

/// An image on the active engine by reference (`name` meaning `name:latest`) or ID.
async fn find_image(backend: &Backend, requested: &str) -> Result<crate::engine::model::Image, Stop> {
    let bare = requested.trim_start_matches("sha256:");
    backend
        .images()
        .await?
        .into_iter()
        .find(|i| {
            let t = tagged(i);
            t == requested || (!requested.contains(':') && t == format!("{requested}:latest")) || i.id == requested || (bare.len() >= 12 && i.id.trim_start_matches("sha256:").starts_with(bare))
        })
        .ok_or_else(|| Stop::Invalid(format!("{requested} isn't on {}. list_images or get_disk_usage shows what's there.", backend.kind.display_name())))
}

fn size_text(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) if b >= 1 << 30 => format!("{:.1} GB", b as f64 / f64::from(1u32 << 30)),
        Some(b) if b >= 1 << 20 => format!("{} MB", b >> 20),
        Some(b) => format!("{} KB", (b >> 10).max(1)),
        None => "an unknown size".into(),
    }
}

/// The most layers get_image_history returns.
const MAX_LAYERS: usize = 80;

async fn image_history(ctx: &Ctx, a: ImageArgs) -> Result<Value, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let found = find_image(&backend, &requested).await?;
    let name = Some(tagged(&found)).filter(|t| !t.is_empty()).unwrap_or_else(|| found.id.clone());
    let raw = backend.inspect(ObjectType::Image, &name).await.ok();
    let root = raw.map(|v| if let Value::Array(a) = v { a.into_iter().next().unwrap_or(Value::Null) } else { v }).unwrap_or(Value::Null);
    let text = |p: &str| root.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let platform = text("/Os").zip(text("/Architecture")).map(|(o, a)| format!("{o}/{a}"));
    let mut value = json!({
        "engine": backend.kind,
        "image": name,
        "sizeBytes": found.size_bytes,
        "platform": platform,
        "baseImage": text("/Config/Labels/org.opencontainers.image.base.name"),
        "user": text("/Config/User").unwrap_or_else(|| "root (no USER set)".into()),
        "layerCount": root.pointer("/RootFS/Layers").and_then(Value::as_array).map(Vec::len),
    });
    match backend.image_history(&name).await {
        Ok(entries) => {
            let total = entries.len();
            let layers: Vec<Value> = entries.into_iter().take(MAX_LAYERS).map(|e| json!({ "createdBy": truncate(redact::build_step(&e.created_by), 600), "sizeBytes": e.size_bytes })).collect();
            value["layers"] = json!(layers);
            value["omitted"] = json!(total.saturating_sub(MAX_LAYERS));
        }
        Err(e) => value["note"] = json!(e.to_string()),
    }
    Ok(value)
}

/// The most entries in each list image_efficiency returns.
const EFFICIENCY_ITEMS: usize = 15;

async fn image_efficiency(ctx: &Ctx, a: ImageArgs) -> Result<Value, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let found = find_image(&backend, &requested).await?;
    let name = Some(tagged(&found)).filter(|t| !t.is_empty()).unwrap_or_else(|| found.id.clone());
    let root = ctx.host.layer_cache().ok_or_else(|| Stop::Invalid("Quayside can't read image layers here.".into()))?;
    (ctx.progress)(format!("Reading the layers of {name}")).await;
    let (_, e) = crate::layers::local_efficiency(&backend, root, &found.id, &name, &CancellationToken::new()).await?;
    // Layers count from 1, base first, as Quayside shows them.
    let wasted: Vec<Value> = e
        .wasted
        .iter()
        .take(EFFICIENCY_ITEMS)
        .map(|w| {
            let sightings: Vec<Value> = w.sightings.iter().map(|s| json!({ "layer": s.layer + 1, "size": s.size, "deleted": s.removed })).collect();
            json!({ "path": w.path, "bytes": w.bytes, "sightings": sightings })
        })
        .collect();
    let hidden: Vec<Value> = e
        .hidden
        .iter()
        .take(EFFICIENCY_ITEMS)
        .map(|h| json!({ "path": h.path, "bytes": h.bytes, "files": h.files, "fromLayers": h.layers.iter().map(|l| l + 1).collect::<Vec<_>>(), "deletedInLayer": h.removed_in + 1 }))
        .collect();
    let layers: Vec<Value> = e
        .layers
        .iter()
        .take(MAX_LAYERS)
        .map(|l| json!({ "layer": l.layer + 1, "step": truncate(redact::build_step(&l.instruction), 300), "bytes": l.bytes, "files": l.files, "wastedBytes": l.wasted }))
        .collect();
    let suggestions: Vec<Value> = e
        .suggestions
        .iter()
        .map(|s| {
            let files: Vec<Value> = s
                .files
                .iter()
                .take(10)
                .map(|f| json!({ "path": f.path, "bytes": f.size, "folder": f.folder, "addedInLayer": f.layer + 1, "deletedInLayer": f.removed_in.map(|l| l + 1) }))
                .collect();
            json!({ "kind": s.kind, "title": s.title, "detail": s.detail, "bytes": s.bytes, "files": files, "moreFiles": s.more as usize + s.files.len().saturating_sub(10), "dockerignore": s.ignore })
        })
        .collect();
    Ok(json!({
        "engine": backend.kind,
        "image": name,
        "score": (e.score * 10_000.0).round() / 10_000.0,
        "wastedBytes": e.wasted_bytes,
        "totalBytes": e.total_bytes,
        "wastedFiles": e.wasted_files,
        "hiddenBytes": e.hidden_bytes,
        "note": "score and wastedBytes are Dive's: every copy of a path written in more than one layer, or written and then deleted, counts as wasted. hiddenBytes are files inside folders a later layer deleted, which Dive doesn't count but the image still carries.",
        "wasted": wasted,
        "hidden": hidden,
        "largestFiles": e.largest_files.iter().take(EFFICIENCY_ITEMS).map(|f| json!({ "path": f.path, "bytes": f.size, "layer": f.layer + 1 })).collect::<Vec<_>>(),
        "largestFolders": e.largest_folders.iter().take(EFFICIENCY_ITEMS).map(|f| json!({ "path": f.path, "bytes": f.size, "files": f.files })).collect::<Vec<_>>(),
        "layers": layers,
        "suggestions": suggestions,
    }))
}

async fn image_packages(ctx: &Ctx, a: PackagesArgs) -> Result<Value, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let found = find_image(&backend, &requested).await?;
    let name = Some(tagged(&found)).filter(|t| !t.is_empty()).unwrap_or_else(|| found.id.clone());
    let report = crate::sbom::report(&ctx.host.data_dir(), backend.kind, &found.id).ok_or_else(|| {
        Stop::Invalid(format!("Quayside hasn't listed {name}'s packages yet. The user can list them on the image's Packages tab in Quayside (it needs Syft)."))
    })?;
    Ok(packages_view(report, a.kind.as_deref(), a.query.as_deref(), a.limit))
}

/// A package list as agents read it: counts by type over everything, then the packages that match, capped.
fn packages_view(report: crate::sbom::PackageReport, kind: Option<&str>, query: Option<&str>, limit: Option<u32>) -> Value {
    let mut by_type: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for p in &report.packages {
        *by_type.entry(p.kind.as_str()).or_default() += 1;
    }
    let by_type = json!(by_type);
    let kind = kind.map(str::trim).filter(|k| !k.is_empty());
    let query = query.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let limit = limit.unwrap_or(DEFAULT_PACKAGES).clamp(1, MAX_PACKAGES) as usize;
    let matching: Vec<Value> = report
        .packages
        .iter()
        .filter(|p| kind.is_none_or(|k| p.kind.eq_ignore_ascii_case(k)))
        .filter(|p| query.as_deref().is_none_or(|q| p.name.to_lowercase().contains(q)))
        .map(|p| json!({ "name": p.name, "version": p.version, "type": p.kind, "licenses": p.licenses, "path": p.path, "layer": p.layer }))
        .collect();
    let total = matching.len();
    json!({
        "engine": report.engine,
        "image": report.image,
        "listedMs": report.generated_ms,
        "syftVersion": report.syft_version,
        "os": report.os,
        "layerCount": report.layers,
        "packageCount": report.packages.len(),
        "byType": by_type,
        "packages": matching.into_iter().take(limit).collect::<Vec<_>>(),
        "omitted": total.saturating_sub(limit),
    })
}

/// The most entries in each list compare_images returns.
const COMPARE_ITEMS: usize = 40;

async fn compare_images(ctx: &Ctx, a: CompareArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let mut found = Vec::new();
    for requested in [&a.image, &a.other] {
        let requested = image_reference(requested).map_err(Stop::Invalid)?;
        let image = find_image(&backend, &requested).await?;
        let name = Some(tagged(&image)).filter(|t| !t.is_empty()).unwrap_or_else(|| image.id.clone());
        found.push((image.id, name));
    }
    let [(id_a, name_a), (id_b, name_b)] = <[_; 2]>::try_from(found).map_err(|_| Stop::Invalid("Name two images.".into()))?;
    let root = ctx.host.layer_cache().ok_or_else(|| Stop::Invalid("Quayside can't read image layers here.".into()))?;
    (ctx.progress)(format!("Reading the layers of {name_a} and {name_b}")).await;
    let (semantic, layers, rows, totals) = crate::layers::local_compare(&backend, root, (&id_a, &name_a), (&id_b, &name_b), &CancellationToken::new()).await?;
    let mut value = comparison_report(backend.kind, (&name_a, &name_b), &semantic, &layers, &rows, &totals);
    let lists = [&id_a, &id_b].map(|id| crate::sbom::report(&ctx.host.data_dir(), backend.kind, id));
    value["packages"] = package_report(&lists, (&name_a, &name_b));
    Ok(value)
}

/// Package differences, when both images' packages were listed (Quayside never runs Syft for an agent).
fn package_report(lists: &[Option<crate::sbom::PackageReport>; 2], names: (&str, &str)) -> Value {
    let [Some(a), Some(b)] = lists else {
        let missing: Vec<&str> = [names.0, names.1].into_iter().zip(lists).filter(|(_, l)| l.is_none()).map(|(n, _)| n).collect();
        return json!({ "listed": false, "note": format!("Packages haven't been listed for {}. The user can list them on the image's Packages tab in Quayside, which runs Syft.", missing.join(" and ")) });
    };
    let diff = crate::layers::diff_packages(&a.packages, &b.packages);
    let pick = |test: fn(&crate::layers::PackageChange) -> bool| diff.changes.iter().filter(|c| test(c)).collect::<Vec<_>>();
    let (added, removed, changed) = (pick(|c| c.a.is_none()), pick(|c| c.b.is_none()), pick(|c| c.a.is_some() && c.b.is_some()));
    let list = |items: &[&crate::layers::PackageChange]| -> Vec<Value> {
        items.iter().take(COMPARE_ITEMS * 2).map(|c| json!({ "type": c.kind, "name": c.name, "image": c.a, "other": c.b })).collect()
    };
    json!({
        "listed": true,
        "imagePackages": a.packages.len(),
        "otherPackages": b.packages.len(),
        "unchanged": diff.unchanged,
        "added": added.len(),
        "removed": removed.len(),
        "changed": changed.len(),
        "addedList": list(&added),
        "removedList": list(&removed),
        "changedList": list(&changed),
    })
}

/// A label's value as compare_images shows it: hidden when the label's name looks secret.
fn label_value(key: &str, value: &Option<String>) -> Option<String> {
    value.as_ref().map(|v| if redact::secret_key(key) && !v.is_empty() { redact::MASK.to_string() } else { v.clone() })
}

/// What compare_images tells an agent: only what differs, with layers and folders counted from 1
/// as Quayside shows them. Environment values stay hidden, as everywhere else; their names don't.
fn comparison_report(
    engine: crate::engine::model::EngineKind,
    names: (&str, &str),
    s: &crate::layers::Semantic,
    layers: &crate::layers::LayerDiff,
    rows: &[crate::layers::FileRow],
    totals: &crate::layers::FileTotals,
) -> Value {
    use crate::layers::{LayerStatus, Pair};
    let both = |a: Value, b: Value| json!({ "image": a, "other": b });
    let names_where = |pairs: &[Pair], pick: fn(&Pair) -> bool| pairs.iter().filter(|p| pick(p)).map(|p| p.key.clone()).take(COMPARE_ITEMS).collect::<Vec<_>>();
    let sets = |pairs: &[Pair]| json!({ "added": names_where(pairs, |p| p.a.is_none()), "removed": names_where(pairs, |p| p.b.is_none()) });
    let settings: Vec<Value> = s.settings.iter().filter(|p| p.changed()).map(|p| json!({ "setting": p.key, "image": p.a, "other": p.b })).collect();

    let labels: Vec<Value> = s
        .labels
        .iter()
        .filter(|p| p.changed())
        .take(COMPARE_ITEMS)
        .map(|p| json!({ "label": p.key, "image": label_value(&p.key, &p.a), "other": label_value(&p.key, &p.b) }))
        .collect();
    let layer_list: Vec<Value> = layers
        .pairs
        .iter()
        .filter(|p| p.status != LayerStatus::Shared)
        .take(MAX_LAYERS)
        .map(|p| {
            let step = p.b.as_ref().or(p.a.as_ref()).map(|l| truncate(redact::build_step(&l.instruction), 300)).unwrap_or_default();
            json!({
                "status": p.status,
                "imageLayer": p.a.as_ref().map(|l| l.index + 1),
                "otherLayer": p.b.as_ref().map(|l| l.index + 1),
                "step": step,
                "imageStep": p.a.as_ref().filter(|_| p.status == LayerStatus::Changed).map(|l| truncate(redact::build_step(&l.instruction), 300)),
                "imageBytes": p.a.as_ref().map(|l| l.size),
                "otherBytes": p.b.as_ref().map(|l| l.size),
            })
        })
        .collect();
    let mut largest: Vec<&crate::layers::FileRow> = rows.iter().filter(|r| r.2 != 1).collect();
    largest.sort_by_key(|r| std::cmp::Reverse(r.3.max(r.4)));
    let largest: Vec<Value> = largest
        .into_iter()
        .take(COMPARE_ITEMS)
        .map(|r| json!({ "path": r.0, "change": r.change(), "imageBytes": r.3, "otherBytes": r.4, "differs": r.differences() }))
        .collect();
    // Folders three levels deep, so a big change reads as /usr/lib/node_modules, not 3,000 rows.
    let mut folders: std::collections::BTreeMap<String, (u32, u32, u32, i64)> = std::collections::BTreeMap::new();
    for r in rows {
        let parts: Vec<&str> = r.0.trim_start_matches('/').split('/').collect();
        let folder = format!("/{}", parts[..parts.len().saturating_sub(1).min(3)].join("/"));
        let f = folders.entry(folder).or_default();
        match r.change() {
            "added" => f.0 += 1,
            "removed" => f.1 += 1,
            _ => f.2 += 1,
        }
        f.3 += r.4 as i64 - r.3 as i64;
    }
    let mut folders: Vec<(String, (u32, u32, u32, i64))> = folders.into_iter().collect();
    folders.sort_by_key(|(_, (a, r, c, _))| std::cmp::Reverse(a + r + c));
    let folders: Vec<Value> = folders.into_iter().take(20).map(|(path, (a, r, c, bytes))| json!({ "folder": path, "added": a, "removed": r, "changed": c, "bytesChange": bytes })).collect();
    let env_changed = |p: &&Pair| p.a.is_some() && p.b.is_some() && p.changed();
    json!({
        "engine": engine,
        "image": names.0,
        "other": names.1,
        "note": "Everything reads from image to other: added means only other has it. Shared layers are identical. Environment values are hidden; only names are listed.",
        "baseOs": both(json!(s.os[0].as_ref().map(|o| o.label())), json!(s.os[1].as_ref().map(|o| o.label()))),
        "platform": both(json!(s.platform[0]), json!(s.platform[1])),
        "layerBytes": both(json!(s.bytes[0]), json!(s.bytes[1])),
        "layerCount": both(json!(s.layers[0]), json!(s.layers[1])),
        "settingsKnown": s.config[0] && s.config[1],
        "settings": settings,
        "envVariables": {
            "added": names_where(&s.env, |p| p.a.is_none()),
            "removed": names_where(&s.env, |p| p.b.is_none()),
            "changed": s.env.iter().filter(env_changed).map(|p| p.key.clone()).take(COMPARE_ITEMS).collect::<Vec<_>>(),
        },
        "labels": labels,
        "exposedPorts": sets(&s.ports),
        "volumes": sets(&s.volumes),
        "layers": {
            "shared": layers.totals.shared,
            "sharedBytes": layers.totals.shared_bytes,
            "changed": layers.totals.changed,
            "added": layers.totals.added,
            "removed": layers.totals.removed,
            "differing": layer_list,
        },
        "files": {
            "added": totals.added,
            "addedBytes": totals.added_bytes,
            "removed": totals.removed,
            "removedBytes": totals.removed_bytes,
            "changed": totals.changed,
            "unchanged": totals.unchanged,
            "largest": largest,
            "byFolder": folders,
        },
    })
}

async fn remove_image(ctx: &Ctx, spec: &Spec, a: ImageArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let requested = image_reference(&a.image).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let found = find_image(&backend, &requested).await?;
    let reference = tagged(&found);
    if let Some(hold) = &found.held {
        return Err(Stop::Invalid(format!("{} Leave it in place.", crate::pins::refusal(&hold.reference, crate::pins::PinOwner::Rollback))));
    }
    if let (Some(owner), Some(repository)) = (found.pin, &found.repository) {
        return Err(Stop::Invalid(format!("{} Leave it in place.", crate::pins::refusal(repository, owner))));
    }
    let name = if reference.is_empty() { found.id.trim_start_matches("sha256:").chars().take(12).collect() } else { reference.clone() };
    let users: Vec<String> = backend
        .containers()
        .await?
        .into_iter()
        .filter(|c| crate::engine::disk::uses_image(&c.image, Some(&reference).filter(|r| !r.is_empty()).map(String::as_str), &found.id))
        .map(|c| c.name)
        .collect();
    if !users.is_empty() {
        return Err(Stop::Invalid(format!("{name} is used by {}, so it can't be removed. Remove those containers first if they aren't needed.", users.join(", "))));
    }
    let size = size_text(found.size_bytes);
    let detail = format!("Deletes the image {name} ({size}) from {on}. No container uses it. Layers another image shares stay. Pulling or building it again brings it back.");
    ask(ctx, spec, engine, format!("Remove {name}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Remove {name}"), format!("Removed {name}"))?;
    let target = if reference.is_empty() { found.id.clone() } else { reference };
    let result = backend.remove(ObjectType::Image, &target, false).await;
    job.finish(&result);
    result?;
    Ok(format!("Removed {name} from {on}, freeing up to {size}."))
}

async fn remove_volume(ctx: &Ctx, spec: &Spec, a: VolumeArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let name = operand(&a.volume, "volume")?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    if !backend.volumes().await?.iter().any(|v| v.name == name) {
        return Err(Stop::Invalid(format!("There's no volume named {name} on {on}. get_disk_usage lists them.")));
    }
    let users: Vec<String> = backend.volume_users(&name).await?.into_iter().map(|u| u.name).collect();
    if !users.is_empty() {
        return Err(Stop::Invalid(format!("{name} is mounted by {}, so it can't be removed.", users.join(", "))));
    }
    let detail = format!("Deletes the volume {name} from {on} with all the data in it. No container uses it. This can't be undone.");
    ask(ctx, spec, engine, format!("Remove the volume {name}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Remove volume {name}"), format!("Removed volume {name}"))?;
    let result = backend.remove(ObjectType::Volume, &name, false).await;
    job.finish(&result);
    result?;
    Ok(format!("Removed the volume {name} from {on}."))
}

async fn prune_build_cache(ctx: &Ctx, spec: &Spec, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    if !crate::engine::builders::clears_cache(engine) {
        return Err(Stop::Invalid(format!("{on} has no BuildKit build cache to clear.")));
    }
    let detail = format!("Deletes {on}'s build cache. Images and containers stay; the next build of each image runs every step again, so it takes longer once.");
    ask(ctx, spec, engine, "Clear the build cache?".into(), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", "Clear the build cache".into(), "Cleared the build cache".into())?;
    let result = backend.prune(crate::engine::PruneTarget::BuildCache).await;
    job.finish(&result);
    let out = result?;
    let freed = out.lines().rev().find(|l| l.to_lowercase().contains("reclaimed")).map(|l| format!(" {}", l.trim())).unwrap_or_default();
    Ok(format!("Cleared the build cache on {on}.{freed}"))
}

async fn rebuild_image(ctx: &Ctx, spec: &Spec, a: RebuildArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let data_dir = ctx.host.data_dir();
    let host = ctx.host.clone();
    let record = crate::builds::get(&data_dir, a.build.trim(), |id| host.job_live(id))?;
    if record.engine != engine {
        return Err(Stop::Invalid(format!("That build ran on {}, and {on} is active now.", record.engine.display_name())));
    }
    if record.status == crate::builds::BuildStatus::Running {
        return Err(Stop::Invalid("That build is still running. Wait for it to finish.".into()));
    }
    let name = build_name(&record);
    let size_of = |images: &[crate::engine::model::Image]| record.spec.tags.first().and_then(|t| images.iter().find(|i| tagged(i) == *t || (!t.contains(':') && tagged(i) == format!("{t}:latest")))).and_then(|i| i.size_bytes);
    let before = size_of(&backend.images().await?);
    let detail = format!(
        "Builds {name} again on {on} from {}{} with the same settings. It shows on the Builds page. Running containers keep the image they started with until they're recreated.",
        record.spec.context,
        record.spec.dockerfile.as_deref().map(|d| format!(" with {d}")).unwrap_or_default()
    );
    ask(ctx, spec, engine, format!("Build {name} again?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Build {name}"), format!("Built {name}"))?;
    let id = job.id.clone();
    // The job's id names the new build, so the Builds page sees it as running.
    let result = crate::builds::run(&backend, &data_dir, &id, &record.spec, job.token.clone(), |_| {}).await;
    job.finish(&result);
    result?;
    let after = size_of(&backend.images().await?);
    let change = match (before, after) {
        (Some(b), Some(a)) if a < b => format!("{} smaller", size_text(Some(b - a))),
        (Some(b), Some(a)) if a > b => format!("{} larger", size_text(Some(a - b))),
        (Some(_), Some(_)) => "the same size".into(),
        _ => "size change unknown".into(),
    };
    Ok(format!("Built {name} again on {on} (build {id}). Image size: {} before, {} now ({change}).", size_text(before), size_text(after)))
}

// ───────────── Events, the window, and running things ─────────────

const SHOW_PAGES: [&str; 12] = ["containers", "apps", "images", "builds", "volumes", "networks", "ports", "storage", "security", "templates", "ai", "diagnostics"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventsArgs {
    since_minutes: Option<u64>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimelineArgs {
    app: Option<String>,
    container: Option<String>,
    hours: Option<u32>,
    limit: Option<usize>,
}

/// An app's or container's change timeline, a line per entry. A removed container's is still there
/// by its name.
async fn timeline(ctx: &Ctx, a: TimelineArgs) -> Result<Value, Stop> {
    use crate::timeline::Subject;
    let backend = ctx.host.backend()?;
    let subject = match (a.app, a.container) {
        (Some(app), None) if is_kube(&app) => return Err(Stop::Invalid("The change timeline covers Compose apps and containers, not Kubernetes apps.".into())),
        (Some(app), None) => Subject::App(operand(&app, "app")?),
        (None, Some(container)) => match find_container(&backend, &container).await {
            Ok(c) => Subject::Container(c.name),
            Err(_) => Subject::Container(operand(&container, "container")?),
        },
        _ => return Err(Stop::Invalid("Give exactly one of app or container.".into())),
    };
    let hours = a.hours.unwrap_or(24).clamp(1, 720);
    let (entries, more) = crate::timeline::for_agent(backend.kind, &subject, hours, a.limit.unwrap_or(50).clamp(1, 200))
        .map_err(|e| Stop::Engine(EngineError::Io(format!("Quayside couldn't read the change timeline: {e}"))))?;
    let (kind, name) = match &subject {
        Subject::App(n) => ("app", n),
        Subject::Container(n) => ("container", n),
    };
    let empty = entries.is_empty();
    let mut out = json!({ "engine": backend.kind, "entries": entries });
    out[kind] = json!(name);
    if empty {
        out["note"] =
            json!(format!("Nothing recorded for {name} in the last {hours} hours. The timeline records only while it's on, for the engine Quayside uses."));
    } else if more {
        out["note"] = json!("Older entries were left out. Ask for fewer hours, or a higher limit.");
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryLogsArgs {
    container: Option<String>,
    app: Option<String>,
    query: String,
    tail: Option<u32>,
    limit: Option<usize>,
}

/// A container's last `tail` lines, read as the Logs tab reads them: levels, messages, fields, and
/// stack traces as continuation lines.
async fn read_log_lines(backend: &Backend, container: &Container, tail: u32) -> Result<Vec<crate::engine::logs::LogLine>, Stop> {
    let args = backend.argv(vec!["logs".into(), "--timestamps".into(), "--tail".into(), tail.to_string(), operand(&container.id, "container")?]);
    let out = cli::capture(&backend.exe, &args, QUERY_TIMEOUT).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout).into());
    }
    let mut lines = Vec::new();
    for (stream, text) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        let mut reader = crate::engine::logs::LogStream::default();
        text.lines().for_each(|raw| reader.push(stream, raw, &mut lines));
        reader.finish(&mut lines);
    }
    Ok(lines)
}

fn level_name(level: crate::engine::logs::Level) -> String {
    serde_json::to_value(level).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Searches recent logs with the Logs tab's query language, and returns the newest matches.
async fn query_logs(ctx: &Ctx, a: QueryLogsArgs) -> Result<Value, Stop> {
    use crate::logquery::{eval, views::View};
    let compiled = match eval::compile(&a.query, crate::logquery::now_ms()) {
        Ok(Some(q)) => q,
        Ok(None) => return Err(Stop::Invalid("Give a query, like level>=error.".into())),
        Err(e) => return Err(Stop::Invalid(format!("The query doesn't read at character {}: {}", e.at + 1, e.message))),
    };
    let tail = a.tail.unwrap_or(2_000).clamp(1, MAX_QUERY_TAIL);
    let limit = a.limit.unwrap_or(50).clamp(1, MAX_QUERY_ENTRIES);
    let backend = ctx.host.backend()?;
    let (kind, owner, members) = match (a.container, a.app) {
        (Some(c), None) => {
            let c = find_container(&backend, &c).await?;
            ("container", c.name.clone(), vec![(c.name.clone(), c)])
        }
        (None, Some(app)) if is_kube(&app) => return Err(Stop::Invalid("query_logs reads containers on the engine. For a Kubernetes app, use get_logs.".into())),
        (None, Some(app)) => {
            let app = operand(&app, "app name")?;
            let members: Vec<(String, Container)> = backend
                .containers()
                .await?
                .into_iter()
                .filter(|c| c.compose_project.as_deref() == Some(app.as_str()))
                .map(|c| (c.compose_service.clone().unwrap_or_else(|| c.name.clone()), c))
                .collect();
            if members.is_empty() {
                return Err(Stop::Invalid(format!("{app} has no containers on {}, so there are no logs yet.", backend.kind.display_name())));
            }
            ("app", app, members)
        }
        _ => return Err(Stop::Invalid("Give exactly one of container or app.".into())),
    };
    let mut view = View::new(tail as usize * members.len());
    for (name, container) in &members {
        let source = view.source(&container.id, name);
        let mut lines = read_log_lines(&backend, container, tail).await?;
        view.push(source, &mut lines);
    }
    let found = view.set_query(Some(Arc::new(compiled)));
    let mut matched: Vec<_> = view.entries().filter(|(e, _)| e.matched).collect();
    matched.sort_by_key(|(e, _)| e.time);
    let mut levels: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    for (e, _) in &matched {
        if let Some(level) = e.line.level {
            *levels.entry(level_name(level)).or_default() += 1;
        }
    }
    let skip = matched.len().saturating_sub(limit);
    let entries: Vec<String> = matched[skip..]
        .iter()
        .map(|(e, source)| {
            let mut line = e.line.timestamp.clone().unwrap_or_else(|| "-".into());
            if members.len() > 1 {
                line.push_str(&format!(" {source}"));
            }
            if let Some(level) = e.line.level {
                line.push_str(&format!(" {}", level_name(level)));
            }
            line.push_str(&format!(": {}", truncate(redact::line(e.line.message.as_deref().unwrap_or(&e.line.text)), MAX_LOG_LINE_CHARS)));
            for more in e.more.iter().take(5) {
                line.push_str(&format!("\n  {}", truncate(redact::line(more), 300)));
            }
            if e.more.len() > 5 {
                line.push_str(&format!("\n  (+{} more lines)", e.more.len() - 5));
            }
            line
        })
        .collect();
    let mut out = json!({ "engine": backend.kind, "query": a.query.trim(), "read": found.total, "matched": found.entries, "levels": levels, "entries": entries });
    out[kind] = json!(owner);
    if found.entries == 0 {
        out["note"] = json!(format!("Nothing in the last {tail} lines per container matched. Read more with tail, or loosen the query."));
    } else if skip > 0 {
        out["note"] = json!(format!("The newest {limit} of {} matching entries.", found.entries));
    }
    Ok(out)
}

/// The user's alert rules, with what each watches and follows and when it last fired. Webhooks show
/// only their host.
fn log_alerts(ctx: &Ctx) -> Value {
    use crate::{logalerts::webhook, logquery::saved::Scope};
    let view = crate::logalerts::view(&ctx.host.data_dir());
    let rules: Vec<Value> = view
        .rules
        .iter()
        .map(|r| {
            let mut v = json!({ "name": r.rule.name, "query": r.rule.query, "when": webhook::when_words(&r.rule), "enabled": r.rule.enabled, "following": r.status.following });
            match (&r.rule.scope, r.rule.scope.kube_app()) {
                (Scope::App { name }, Some(_)) => {
                    v["watches"] = json!("kubernetesApp");
                    v["app"] = json!(name);
                }
                (Scope::App { name }, None) => {
                    v["watches"] = json!("app");
                    v["app"] = json!(name);
                }
                (Scope::Container { name }, _) => {
                    v["watches"] = json!("container");
                    v["container"] = json!(name);
                }
                (Scope::Pod { name }, _) => {
                    v["watches"] = json!("pod");
                    v["pod"] = json!(name);
                }
                (Scope::DevContainer { name, folder, config, .. }, _) => {
                    v["watches"] = json!("devContainer");
                    v["devContainer"] = json!({ "name": name, "folder": folder, "config": config });
                }
            }
            if let Some(context) = &r.status.context {
                v["context"] = json!(context);
            }
            if let Some(problem) = &r.status.problem {
                v["problem"] = json!(problem);
            }
            if let Some(hook) = &r.rule.webhook {
                v["webhook"] = json!(hook.host);
            }
            if let Some(f) = r.status.fired.first() {
                v["lastFired"] = json!({ "at": webhook::rfc3339(f.at), "what": webhook::sentence(f), "lines": f.lines, "changesAroundThen": f.changes });
            }
            v
        })
        .collect();
    let mut out = json!({ "rules": rules });
    if view.rules.is_empty() {
        out["note"] = json!("The user has no log alert rules. They add them in Quayside from the Logs tab of a container, an app, a pod or a dev container.");
    }
    out
}

fn recent_events(ctx: &Ctx, a: EventsArgs) -> Result<Value, Stop> {
    let engine = ctx.host.active().ok_or(EngineError::NoEngine)?;
    let minutes = a.since_minutes.unwrap_or(10).clamp(1, 60);
    let list = super::events::recent(engine, minutes * 60_000, a.limit.unwrap_or(100).clamp(1, 500));
    let empty = list.is_empty();
    let mut out = json!({ "engine": engine, "events": list });
    if empty {
        out["note"] = json!(format!("Nothing happened on {} in the last {minutes} minutes that Quayside saw.", engine.display_name()));
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    page: String,
    id: Option<String>,
}

/// Each byte outside the URL-safe set, percent-encoded, as `encodeURIComponent` does.
fn encode(segment: &str) -> String {
    segment.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The window's route for a page, and one item on it when given.
pub(crate) fn route(page: &str, id: Option<&str>) -> Result<String, String> {
    if !SHOW_PAGES.contains(&page) {
        return Err(format!("Quayside has no {page} page. Pick one of: {}.", SHOW_PAGES.join(", ")));
    }
    let Some(id) = id.map(str::trim).filter(|i| !i.is_empty()) else { return Ok(format!("/{page}")) };
    if !matches!(page, "containers" | "apps" | "images" | "builds" | "volumes" | "networks" | "templates") {
        return Err(format!("The {page} page doesn't show one item; leave id out."));
    }
    if id.chars().any(|c| c.is_control() || spoofs(c)) || id.len() > 512 || id.split('/').any(|s| s == "." || s == "..") {
        return Err("That id has characters Quayside won't put in a link.".into());
    }
    // A launch opens with its connection panel showing.
    if page == "templates" {
        return Ok(format!("/templates?launch={}", encode(id)));
    }
    if page == "apps"
        && let Some(rest) = id.strip_prefix("k8s/")
    {
        return match rest.split('/').collect::<Vec<_>>().as_slice() {
            [ns, name] if !ns.is_empty() && !name.is_empty() => Ok(format!("/apps/k8s/{}/{}", encode(ns), encode(name))),
            _ => Err("A Kubernetes app's id looks like k8s/<namespace>/<name>.".into()),
        };
    }
    Ok(format!("/{page}/{}", encode(id)))
}

fn show_in_quayside(ctx: &Ctx, a: ShowArgs) -> Result<String, Stop> {
    let route = route(&a.page, a.id.as_deref()).map_err(Stop::Invalid)?;
    ctx.host.show(&route);
    Ok(format!("Quayside's window now shows {route}."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecArgs {
    container: String,
    command: Vec<String>,
    workdir: Option<String>,
    user: Option<String>,
    timeout_seconds: Option<u64>,
    /// Runs it with BusyBox, in a toolbox beside the container or copied in, for images without a shell.
    debug: Option<bool>,
}

/// The most of each stream exec_in_container returns; the end is kept.
const MAX_EXEC_OUTPUT: usize = 32 << 10;
const MAX_ARGS: usize = 64;
const MAX_ARGS_BYTES: usize = 16 << 10;

/// One argument as a POSIX shell would need it written, so the user reads exactly what runs.
fn shell_word(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c)) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Arguments for a program inside a container: no hidden or control characters (newlines and tabs
/// are fine in a script), and a first argument that's a program, not a flag for the engine.
fn command_args(command: &[String], what: &str) -> Result<Vec<String>, Stop> {
    if command.len() > MAX_ARGS || command.iter().map(String::len).sum::<usize>() > MAX_ARGS_BYTES {
        return Err(Stop::Invalid(format!("The {what} is too long: at most {MAX_ARGS} arguments and {} KB.", MAX_ARGS_BYTES >> 10)));
    }
    if command.first().is_some_and(|first| first.trim().is_empty() || first.starts_with('-')) {
        return Err(Stop::Invalid(format!("The {what}'s first argument is the program to run, such as sh or cat; it can't be empty or start with a hyphen.")));
    }
    if command.iter().flat_map(|a| a.chars()).any(|c| spoofs(c) || (c.is_control() && c != '\n' && c != '\t')) {
        return Err(Stop::Invalid(format!("The {what} has invisible or control characters.")));
    }
    Ok(command.to_vec())
}

/// The end of a stream, secrets masked, and whether it was cut.
fn exec_output(text: &str) -> (String, bool) {
    let masked: String = text.lines().map(redact::line).collect::<Vec<_>>().join("\n");
    if masked.len() <= MAX_EXEC_OUTPUT {
        return (masked, false);
    }
    let mut start = masked.len() - MAX_EXEC_OUTPUT;
    while !masked.is_char_boundary(start) {
        start += 1;
    }
    (masked[start..].to_string(), true)
}

async fn exec_in_container(ctx: &Ctx, spec: &Spec, a: ExecArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    if a.command.is_empty() {
        return Err(Stop::Invalid("Give the command to run, such as [\"cat\", \"/etc/os-release\"].".into()));
    }
    let command = command_args(&a.command, "command")?;
    let workdir = a.workdir.as_deref().map(|w| operand(w, "folder")).transpose()?;
    let user = a.user.as_deref().map(|u| operand(u, "user")).transpose()?;
    let debug = a.debug.unwrap_or(false);
    if debug && user.is_some() {
        return Err(Stop::Invalid("A debug command runs as root, so leave out user.".into()));
    }
    let timeout = Duration::from_secs(a.timeout_seconds.unwrap_or(30).clamp(1, 300));
    let backend = ctx.host.backend()?;
    let c = find_container(&backend, &a.container).await?;
    if c.state != ContainerState::Running {
        return Err(Stop::Invalid(format!("{} isn't running. Commands run in a running container; start it first.", c.name)));
    }
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let shown = command.iter().map(|arg| shell_word(arg)).collect::<Vec<_>>().join(" ");
    let plan = if debug { Some(crate::engine::debug::plan_command(&backend, &c.id).await?) } else { None };
    let mut detail = format!("Runs this command in {} ({}) on {on}", c.name, c.image);
    if plan.is_some() {
        detail.push_str(" with BusyBox's tools");
    }
    if let Some(u) = &user {
        detail.push_str(&format!(" as {u}"));
    }
    if let Some(w) = &workdir {
        detail.push_str(&format!(" in {w}"));
    }
    detail.push_str(&format!(":\n\n{shown}\n\n"));
    if let Some(plan) = &plan {
        detail.push_str(&format!("{} ", plan.description));
    }
    detail.push_str(&format!(
        "It can read, change or delete anything the container can reach, including its volumes. If it's still running after {} seconds, Quayside stops it, unless the container has no shell to stop it with.",
        timeout.as_secs()
    ));
    ask(ctx, spec, engine, format!("Run a command in {}?", c.name), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Run a command in {}", c.name), format!("Ran a command in {}", c.name))?;
    let ran = match &plan {
        Some(plan) => crate::engine::debug::run_command(&backend, &ctx.host.data_dir(), plan, &command, workdir.as_deref(), timeout, &job.token).await,
        None => {
            let target = crate::engine::stoppable::Target { container: &c.id, user: user.as_deref(), workdir: workdir.as_deref() };
            crate::engine::stoppable::run(&backend, &target, &command, timeout).await
        }
    };
    job.finish(&ran.result);
    let (out, code) = match ran.result {
        Err(EngineError::Timeout(secs)) => return Err(Stop::Invalid(overran(secs, ran.stopped, &c.name))),
        other => other?,
    };
    let (stdout, stderr) = (exec_output(&out.stdout), exec_output(&out.stderr));
    let mut value = json!({ "container": c.name, "exitCode": code, "stdout": stdout.0, "stderr": stderr.0 });
    if let Some(plan) = &plan {
        value["debug"] = json!({ "way": plan.strategy, "filesAt": plan.files_at });
    }
    if stdout.1 || stderr.1 {
        value["note"] = json!(format!("Only the last {} KB of each stream is shown.", MAX_EXEC_OUTPUT >> 10));
    } else if plan.is_none() && matches!(code, Some(126 | 127)) && missing_program(&out.stderr, &command[0]) {
        value["note"] = json!(format!("{} doesn't have {}. Run it again with debug: true to use BusyBox's tools.", c.name, command[0]));
    }
    Ok(render(value))
}

/// Whether a command failed because the container doesn't have its program: the engine says so
/// when it starts the program itself, and the shell Quayside starts it through says "not found".
fn missing_program(stderr: &str, program: &str) -> bool {
    stderr.contains("executable file not found") || stderr.contains(&format!("{program}: not found"))
}

/// What an agent hears when a command ran past its time limit, in `place` ("shop-web-1", "the
/// sandbox claude-shop"), and whether Quayside stopped it there.
pub(super) fn overran(secs: u64, stopped: bool, place: &str) -> String {
    if stopped {
        format!("The command was still running after {secs} seconds, so Quayside stopped it in {place}.")
    } else {
        format!(
            "Quayside stopped waiting after {secs} seconds but couldn't stop the command, so it may still be running in {place}. Restarting {place} stops it."
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortArg {
    container_port: u16,
    host_port: Option<u16>,
    protocol: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VolumeArg {
    volume: String,
    target: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    image: String,
    name: Option<String>,
    command: Option<Vec<String>>,
    #[serde(default)]
    ports: Vec<PortArg>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    volumes: Vec<VolumeArg>,
    network: Option<String>,
    restart: Option<String>,
    memory_mb: Option<u64>,
    cpus: Option<f64>,
    gpus: Option<String>,
    #[serde(default)]
    devices: Vec<String>,
}

/// A name the engine accepts for a container or a volume, which also means it can't be a path.
fn object_name(value: &str, what: &str) -> Result<String, Stop> {
    let ok = value.len() <= 128
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if ok { Ok(value.to_string()) } else { Err(Stop::Invalid(format!("{value} isn't a {what} name: use letters, digits, _, . and -, starting with a letter or digit."))) }
}

/// What run_container will run, and how the prompt says it.
fn run_plan(a: RunArgs, on: &str) -> Result<(crate::engine::RunSpec, String), Stop> {
    use crate::engine::{EnvVar, PortSpec, RunSpec, VolumeSpec};
    let image = image_reference(&a.image).map_err(Stop::Invalid)?;
    let name = a.name.as_deref().map(|n| object_name(n, "container")).transpose()?;
    let args = a.command.as_deref().map(|c| command_args(c, "command")).transpose()?.filter(|c| !c.is_empty());
    if let Some(r) = a.restart.as_deref().filter(|r| !["no", "on-failure", "unless-stopped", "always"].contains(r)) {
        return Err(Stop::Invalid(format!("restart can't be {r}; use no, on-failure, unless-stopped or always.")));
    }
    let network = a.network.as_deref().map(|n| operand(n, "network")).transpose()?;
    // host, or another container's or process's namespace, would expose ports beyond 127.0.0.1.
    if let Some(n) = network.as_deref().filter(|n| n.eq_ignore_ascii_case("host") || n.contains(':')) {
        return Err(Stop::Invalid(format!("Quayside doesn't let agents run containers on the {n} network; use a network list_networks shows, such as an app's.")));
    }
    if a.env.len() > 50 || a.ports.len() > 20 || a.volumes.len() > 20 {
        return Err(Stop::Invalid("At most 50 environment variables, 20 ports and 20 volumes.".into()));
    }
    let mut env = Vec::new();
    for (key, value) in a.env {
        let ok = key.len() <= 128 && key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok || value.chars().any(|c| spoofs(c) || (c.is_control() && c != '\n' && c != '\t')) {
            return Err(Stop::Invalid(format!("{key} isn't an environment variable Quayside can set: names use letters, digits and _, and values have no control characters.")));
        }
        env.push(EnvVar { key, value });
    }
    let mut ports = Vec::new();
    for p in a.ports {
        let protocol = p.protocol.unwrap_or_else(|| "tcp".into());
        if protocol != "tcp" && protocol != "udp" {
            return Err(Stop::Invalid(format!("A port's protocol is tcp or udp, not {protocol}.")));
        }
        ports.push(PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(p.host_port.unwrap_or(p.container_port)), container_port: p.container_port, protocol });
    }
    let mut volumes = Vec::new();
    for v in a.volumes {
        let source = object_name(&v.volume, "volume")?;
        if !v.target.starts_with('/') || v.target.contains(':') || v.target.chars().any(|c| c.is_control() || spoofs(c)) {
            return Err(Stop::Invalid(format!("{} isn't a folder in the container; give a full path like /data.", v.target)));
        }
        volumes.push(VolumeSpec { source, target: v.target, read_only: v.read_only });
    }
    if a.memory_mb.is_some_and(|m| m < 6) || a.cpus.is_some_and(|c| !c.is_finite() || c <= 0.0) {
        return Err(Stop::Invalid("memory_mb is at least 6, and cpus is more than 0.".into()));
    }
    let gpus = match a.gpus.as_deref() {
        None => crate::engine::gpus::Gpus::None,
        Some("all") => crate::engine::gpus::Gpus::All,
        Some(other) => return Err(Stop::Invalid(format!("gpus is all, not {other}; leave it out for none."))),
    };
    if a.devices.len() > 10 {
        return Err(Stop::Invalid("At most 10 devices.".into()));
    }
    let devices = a.devices.iter().map(|d| crate::usb::nodes::device_spec(d)).collect::<Result<Vec<_>, _>>().map_err(Stop::Invalid)?;

    let mut lines = vec![format!(
        "Creates and starts a container{} on {on} from {image}, pulling the image first if {on} doesn't have it.",
        name.as_deref().map(|n| format!(" named {n}")).unwrap_or_default()
    )];
    if let Some(args) = &args {
        lines.push(format!("Command: {}", args.iter().map(|a| shell_word(a)).collect::<Vec<_>>().join(" ")));
    }
    if !ports.is_empty() {
        let list: Vec<String> = ports.iter().map(|p| format!("127.0.0.1:{} → {}/{}", p.host_port.unwrap_or(p.container_port), p.container_port, p.protocol)).collect();
        lines.push(format!("Ports, reachable from this PC only: {}", list.join(", ")));
    }
    if !env.is_empty() {
        lines.push(format!("Environment: {} (values not shown)", env.iter().map(|e| e.key.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if !volumes.is_empty() {
        let list: Vec<String> = volumes.iter().map(|v| format!("{} at {}{}", v.source, v.target, if v.read_only { " (read-only)" } else { "" })).collect();
        lines.push(format!("Volumes: {}", list.join(", ")));
    }
    if let Some(n) = &network {
        lines.push(format!("Network: {n}"));
    }
    if let Some(r) = &a.restart {
        lines.push(format!("Restart: {r}"));
    }
    if a.memory_mb.is_some() || a.cpus.is_some() {
        let mut limits = Vec::new();
        if let Some(m) = a.memory_mb {
            limits.push(format!("{m} MB of memory"));
        }
        if let Some(c) = a.cpus {
            limits.push(format!("{c} CPUs"));
        }
        lines.push(format!("Limits: {}", limits.join(", ")));
    }
    if !devices.is_empty() {
        lines.push(format!("Devices: {}", devices.join(", ")));
    }
    let spec = RunSpec {
        image,
        name,
        ports,
        env,
        volumes,
        args,
        restart: a.restart,
        network,
        memory_bytes: a.memory_mb.map(|m| m << 20),
        cpus: a.cpus,
        gpus,
        devices,
        ..Default::default()
    };
    Ok((spec, lines.join("\n")))
}

async fn run_container(ctx: &Ctx, spec: &Spec, a: RunArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let (mut run, mut detail) = run_plan(a, on)?;
    // USB and serial devices belong to a Labs feature (`usb-devices`).
    if !run.devices.is_empty() && !ctx.host.feature(crate::features::FeatureId::UsbDevices) {
        return Err(Stop::Invalid(crate::features::refusal(crate::features::FeatureId::UsbDevices)));
    }
    // A device reaches past the container, so each is in the host list and it asks every time. Only
    // the nodes of USB devices attached now pass: never a disk, memory or a whole bus.
    let host = if run.devices.is_empty() {
        Vec::new()
    } else {
        devices::for_container(&run.devices, ctx.host.attached_devices(&backend).await).map_err(Stop::Invalid)?
    };
    if run.gpus != crate::engine::gpus::Gpus::None {
        let gpus = crate::host::gpu::engines::for_backend(&backend).await;
        if !gpus.all {
            return Err(Stop::Invalid(format!("{on} can't give this container GPUs: {}", gpus.summary)));
        }
        run.gpu_driver = gpus.driver;
        detail.push_str(&format!("\nGPUs: every GPU {on} gives containers ({})", gpus.apis.iter().map(|a| a.label_on(engine)).collect::<Vec<_>>().join(", ")));
    }
    // The proxy and certificates Settings > Network gives new containers, said in the prompt too.
    let additions = crate::engine::proxy::containers::current().await;
    if let Some(line) = crate::engine::proxy::containers::describe(&additions) {
        detail.push('\n');
        detail.push_str(&line);
    }
    let title = format!("Run a container from {}?", run.image);
    // Only a missing image is pulled, so only then can the registry learn anything.
    let scope = match backend.inspect(ObjectType::Image, &run.image).await {
        Ok(_) => confirm::engine_scope(engine),
        Err(_) => {
            crate::org::allow::enforce(engine, &run.image)?;
            pull_scope(ctx, spec, &backend, &run.image, &mut detail, consent).await?
        }
    };
    ask_files(ctx, spec, engine, &scope, title, detail, None, Vec::new(), host, consent).await?;
    let backend = still_active(ctx, engine)?;
    use crate::engine::proxy::containers;
    containers::add_to_spec_with(&mut run, &additions, containers::folders_reach(&backend), containers::host_name(backend.kind, backend.in_wsl()), &[]);
    let job = Job::start(ctx, engine, "task", format!("Run {}", run.image), format!("Started a container from {}", run.image))?;
    let result = backend.run_container(&run).await;
    job.finish(&result);
    let id = result?;
    let short: String = id.chars().take(12).collect();
    let name = match find_container(&backend, &id).await {
        Ok(c) => c.name,
        Err(_) => short.clone(),
    };
    Ok(format!("Started {name} ({short}) from {} on {on}.", run.image))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworkArgs {
    name: String,
    subnet: Option<String>,
    gateway: Option<String>,
    #[serde(default)]
    internal: bool,
    #[serde(default)]
    ipv6: bool,
    #[serde(default)]
    labels: std::collections::BTreeMap<String, String>,
}

/// What create_network will create, checked as the dialog's Create checks it, and how the prompt
/// says it. `free` is the subnet Suggest a Free Subnet picked when the agent asked for one; `used`
/// is what's in use here, which a subnet the agent chose is checked against as the dialog checks it.
fn network_plan(
    a: NetworkArgs,
    kind: EngineKind,
    free: Option<&crate::subnets::Suggestion>,
    used: &[crate::subnets::Used],
) -> Result<(crate::engine::networks::NetworkSpec, String), Stop> {
    use crate::{
        engine::{EnvVar, networks},
        subnets::Source,
    };
    if a.labels.values().any(|v| v.chars().any(spoofs)) {
        return Err(Stop::Invalid("Label values can't hold characters that hide or reorder text.".into()));
    }
    let subnet = match (free, a.subnet.as_deref().map(str::trim)) {
        (Some(s), _) => Some(s.subnet.clone()),
        (None, Some(text)) if !text.is_empty() => Some(text.to_string()),
        _ => None,
    };
    let spec = networks::NetworkSpec {
        name: a.name,
        subnet,
        gateway: a.gateway,
        internal: a.internal,
        ipv6: a.ipv6,
        labels: a.labels.into_iter().map(|(key, value)| EnvVar { key, value }).collect(),
        ..Default::default()
    };
    let checked = networks::check(&spec, kind)?;
    let on = kind.display_name();
    let mut lines = vec![format!("Creates a bridge network named {} on {on}.", checked.name)];
    lines.push(match (checked.subnet, free) {
        (Some(s), Some(f)) => {
            let vpns = if f.vpns.is_empty() { String::new() } else { format!(", {} included", f.vpns.join(" and ")) };
            format!("Subnet: {s}, which no network or route here uses (it checked {} networks and {} routes{vpns}).", f.networks, f.routes)
        }
        (Some(s), None) => format!("Subnet: {s}"),
        (None, _) => format!("Subnet: {on} picks one."),
    });
    if let (Some(s), None) = (checked.subnet, free) {
        let hits: Vec<&crate::subnets::Used> = used.iter().filter(|u| u.block.overlaps(s)).collect();
        if let Some(n) = hits.iter().find(|u| u.source == Source::Network) {
            return Err(Stop::Invalid(format!("{} already uses {}. Choose another subnet, or pass \"free\" for one nothing here uses.", n.name, n.prefix)));
        }
        if let Some(r) = hits.first() {
            let through = match r.vpn.as_deref() {
                Some("VPN") => format!("a VPN ({})", r.name),
                Some(vpn) => vpn.to_string(),
                None => r.name.clone(),
            };
            lines.push(format!("Warning: it overlaps {}, a route through {through}. Containers on this network can't reach addresses in it.", r.prefix));
        }
    }
    if let Some(g) = checked.gateway {
        lines.push(format!("Gateway: {g}"));
    }
    if checked.ipv6 {
        lines.push(format!("IPv6: on, with {}", checked.ipv6_subnet.map_or_else(|| format!("a subnet {on} picks"), |s| s.to_string())));
    }
    if checked.internal {
        lines.push("Internal: containers on it can't reach the internet or this computer.".into());
    }
    if !checked.labels.is_empty() {
        lines.push(format!("Labels: {}", checked.labels.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ")));
    }
    Ok((spec, lines.join("\n")))
}

async fn create_network(ctx: &Ctx, spec: &Spec, a: NetworkArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let engine = backend.kind;
    let fresh = Duration::from_secs(60);
    let (free, space) = match a.subnet.as_deref().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("free") => {
            (Some(crate::subnets::suggest_for(&backend, crate::subnets::cidr::Family::Ipv4, None, fresh).await?), None)
        }
        Some(s) if !s.is_empty() => (None, Some(crate::subnets::space(&backend, fresh).await.0)),
        _ => (None, None),
    };
    let used = space.as_ref().map_or(&[][..], |s| &s.used[..]);
    let (network, detail) = network_plan(a, engine, free.as_ref(), used)?;
    ask(ctx, spec, engine, format!("Create the network {}?", network.name), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Create network {}", network.name), format!("Created network {}", network.name))?;
    let result = backend.create_network_with(&network).await;
    job.finish(&result);
    let id = result?;
    crate::subnets::forget();
    let subnet = network.subnet.as_deref().map(|s| format!(" on {s}")).unwrap_or_default();
    Ok(format!("Created the network {} ({}){subnet} on {}.", network.name, id.chars().take(12).collect::<String>(), engine.display_name()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenAppArgs {
    path: String,
}

async fn open_app(ctx: &Ctx, spec: &Spec, a: OpenAppArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let raw = a.path.trim();
    if raw.chars().any(|c| c.is_control() || spoofs(c)) || !Path::new(raw).is_absolute() {
        return Err(Stop::Invalid("Give the compose file's full path, or its folder's.".into()));
    }
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let file = crate::engine::compose::find_file(Path::new(raw))?;
    let project = crate::engine::compose::load(&file)?;
    let services = project.services.len();
    let detail = format!(
        "Reads {} and lists {} on the Apps page for {on}, with its {services} service{}. Nothing starts until you allow that too.",
        file.display(),
        project.name,
        if services == 1 { "" } else { "s" }
    );
    ask(ctx, spec, engine, format!("Open {} in Quayside?", project.name), detail, consent).await?;
    still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Open {}", project.name), format!("Opened {}", project.name))?;
    crate::apps::remember(&ctx.host.data_dir(), engine, &project);
    job.finish::<()>(&Ok(()));
    Ok(format!("Opened {} from {}. get_app shows its services, get_preflight checks it against this PC, and start_app starts it.", project.name, file.display()))
}

// ───────────── App notes ─────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddNoteArgs {
    app: String,
    text: String,
}

/// The app a note is about, and the engine its notes are kept under: the active one for a Compose
/// app, none for a Kubernetes app.
fn notes_target(ctx: &Ctx, app: &str) -> Result<(String, Option<EngineKind>), Stop> {
    let app = operand(app.trim(), "app name")?;
    let engine = if is_kube(&app) { None } else { Some(ctx.host.backend()?.kind) };
    Ok((app, engine))
}

fn note_json(n: &crate::notes::Note) -> Value {
    let saved = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(n.created_ms) * 1_000_000).ok().and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok());
    json!({ "id": n.id, "text": n.text, "by": n.by(), "saved": saved })
}

/// The engine a confirmation is shown for: a Kubernetes app's notes aren't on any engine.
fn notes_engine(ctx: &Ctx, engine: Option<EngineKind>) -> EngineKind {
    engine.or_else(|| ctx.host.active()).unwrap_or(EngineKind::Wslc)
}

async fn add_app_note(ctx: &Ctx, spec: &Spec, a: AddNoteArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let (app, engine) = notes_target(ctx, &a.app)?;
    let text = crate::notes::clean(&a.text)?;
    if let Some(kind) = engine {
        find_app(ctx, &still_active(ctx, kind)?, &app).await?;
    }
    let detail = format!("Quayside will show this note to agents that look at {app} later:\n\n{text}");
    ask(ctx, spec, notes_engine(ctx, engine), format!("Save a note about {app}?"), detail, consent).await?;
    if let Some(kind) = engine {
        still_active(ctx, kind)?;
    }
    let note = crate::notes::add(&ctx.host.data_dir(), engine, &app, &text, Some(&ctx.client))?;
    Ok(format!("Saved the note about {app} (id {}). Quayside includes it when agents look at {app}.", note.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(id: &str, name: &str) -> Container {
        Container {
            id: id.into(),
            name: name.into(),
            image: "nginx:latest".into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: "Up".into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    #[test]
    fn compared_packages_need_both_lists() {
        let p = |name: &str, version: &str| crate::sbom::Package { name: name.into(), version: version.into(), kind: "apk".into(), licenses: Vec::new(), path: None, layer: None, purl: None };
        let report = |packages| crate::sbom::PackageReport {
            image: "app".into(),
            image_id: "sha256:1".into(),
            engine: crate::engine::model::EngineKind::Wslc,
            syft_version: None,
            generated_ms: 0,
            os: None,
            layers: 1,
            packages,
        };
        let missing = package_report(&[Some(report(vec![p("musl", "1")])), None], ("app:1", "app:2"));
        assert_eq!(missing["listed"], json!(false));
        assert!(missing["note"].as_str().unwrap().contains("app:2") && !missing["note"].as_str().unwrap().contains("app:1"));
        let both = package_report(&[Some(report(vec![p("musl", "1"), p("zlib", "1")])), Some(report(vec![p("musl", "2"), p("curl", "8")]))], ("a", "b"));
        assert_eq!((both["added"].clone(), both["removed"].clone(), both["changed"].clone(), both["unchanged"].clone()), (json!(1), json!(1), json!(1), json!(0)));
        assert_eq!(both["changedList"][0], json!({ "type": "apk", "name": "musl", "image": "1", "other": "2" }));
    }
    #[test]
    fn every_tool_has_a_strict_schema_and_honest_hints() {
        let tools = catalog();
        assert_eq!(tools.len(), SPECS.len());
        for (tool, spec) in tools.iter().zip(SPECS) {
            assert_eq!(tool.input_schema.get("additionalProperties"), Some(&json!(false)), "{}", spec.name);
            let hints = tool.annotations.as_ref().unwrap();
            assert_eq!(hints.read_only_hint, Some(spec.effect == Effect::Read), "{}", spec.name);
            if spec.effect != Effect::Read {
                assert_eq!(hints.destructive_hint, Some(spec.effect == Effect::Destroy), "{}", spec.name);
                assert!(spec.description.contains("sks the user first") || spec.description.contains("and asks first"), "{} says it asks", spec.name);
            }
        }
        let destroy: Vec<&str> = SPECS.iter().filter(|s| s.effect == Effect::Destroy).map(|s| s.name).collect();
        assert_eq!(
            destroy,
            [
                "remove_container",
                "scale_workload",
                "edit_app_file",
                "undo_app_file_edit",
                "remove_app",
                "remove_image",
                "remove_volume",
                "prune_build_cache",
                "exec_in_container",
                "restore_save_point",
                "helm_upgrade",
                "helm_rollback",
                "rebuild_dev_container",
                "deploy_to_kubernetes",
            ],
            "deleting, overwriting and scaling always ask"
        );
        let effect = |name: &str| spec(name).map(|s| s.effect);
        for read in [
            "get_container_stats",
            "list_builds",
            "get_build",
            "list_app_files",
            "read_app_file",
            "get_disk_usage",
            "get_image_history",
            "image_efficiency",
            "get_registry_manifest",
            "get_image_packages",
            "compare_images",
            "check_dockerfile",
            "get_image_readiness",
            "check_image_updates",
            "get_image_update",
        ] {
            assert_eq!(effect(read), Some(Effect::Read), "{read} answers right away");
        }
        for change in ["restart_service", "rebuild_service", "start_app", "apply_app_changes", "rebuild_image", "update_image"] {
            assert_eq!(effect(change), Some(Effect::Change), "{change} asks first");
        }
        for update in ["check_image_updates", "get_image_update", "update_image"] {
            assert!(!CORE_TOOLS.contains(&update) && toolset("images").unwrap().tools.contains(&update), "{update} is in the images toolset");
        }
        let names: std::collections::HashSet<&str> = SPECS.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), SPECS.len(), "names are unique");
        // Kubernetes apps go through the same app tools, by id.
        for kube in ["list_apps", "get_app", "get_logs", "restart_app", "restart_service", "scale_workload", "remove_app"] {
            assert!(spec(kube).unwrap().description.contains("Kubernetes"), "{kube} says it takes Kubernetes apps");
        }
        assert!(input_schema("get_app").to_string().contains("k8s/<namespace>/<name>"));
    }

    #[test]
    fn a_labs_features_tools_stay_out_of_lists_and_toolsets_while_its_off() {
        let network = toolset("network").unwrap();
        let open = |name: &str| !network.tools.contains(&name);
        let names = |tools: Vec<Tool>| tools.into_iter().map(|t| t.name.to_string()).collect::<Vec<_>>();
        let every: Vec<&str> = TOOLSETS.iter().map(|t| t.name).collect();

        let listed = names(listed_catalog_where(&every, &open));
        assert!(listed.iter().all(|n| !network.tools.contains(&n.as_str())), "{listed:?}");
        assert!(listed.contains(&"list_images".to_string()));
        assert!(!listed.contains(&LOAD_TOOLSET.to_string()), "with every other toolset loaded there's nothing left to load");

        let fresh = listed_catalog_where(&[], &open);
        let load = fresh.iter().find(|t| t.name == LOAD_TOOLSET).unwrap();
        let description = load.description.as_deref().unwrap_or_default();
        assert!(description.contains("images:") && !description.contains("network:"), "{description}");
        assert!(!load.input_schema.get("properties").unwrap().to_string().contains("\"network\""));

        let Err(refused) = toolset_args_where(json!({ "toolsets": ["network"] }).as_object(), &open) else { panic!("an off toolset loads") };
        assert_eq!(refused, "The network toolset is off.");
        assert!(toolset_args_where(json!({ "toolsets": ["images"] }).as_object(), &open).is_ok());
        assert_eq!(names(listed_catalog_where(&every, &|_: &str| true)).len(), SPECS.len(), "with nothing gated, every tool lists");
        let servers = [("everything".to_string(), "Everything, MCP server, 13 tools".to_string())];
        let with = listed_catalog_ext(&every, &ExtLoaded::default(), &|_: &str| true, &[], &servers);
        let load = with.iter().find(|t| t.name == LOAD_TOOLSET).expect("a gateway server is still to load");
        assert!(load.description.as_deref().unwrap_or_default().contains("everything: Everything, MCP server, 13 tools"));
        assert!(load.input_schema.get("properties").unwrap().to_string().contains("\"everything\""));
    }

    #[test]
    fn every_labs_tool_is_a_tool_in_a_toolset() {
        for (name, _) in LABS {
            assert!(spec(name).is_some(), "{name} is a tool");
            assert!(!CORE_TOOLS.contains(name), "{name}: a Labs feature's tools go in a toolset, never the core");
        }
        assert!(SPECS.iter().all(|s| open(s.name) || feature_of(s.name).is_some()));
    }

    #[test]
    fn file_edits_keep_hidden_values_show_masked_diffs_and_never_overwrite_newer_files() {
        use crate::ai::fix::{DiffKind, Edit};
        let dir = std::env::temp_dir().join(format!("quayside-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("compose.yaml");
        let source = "services:\r\n  web:\r\n    image: nginx\r\n    ports:\r\n      - \"8080:80\"\r\n    environment:\r\n      - API_KEY=s3cret\r\n";
        std::fs::write(&path, source).unwrap();
        // The model only ever saw the masked text, so its edit names the secret as [redacted].
        let edits = [Edit { find: "      - \"8080:80\"\n    environment:\n      - API_KEY=[redacted]".into(), replace: "      - \"8081:80\"\n    environment:\n      - API_KEY=[redacted]".into() }];
        let plan = plan_edit(&path, files::FileKind::Compose, "compose.yaml", source, &edits).unwrap();
        assert!(plan.patched.contains("\"8081:80\"") && plan.patched.contains("API_KEY=s3cret\r\n"), "the hidden value stays: {}", plan.patched);
        assert!(plan.diff.iter().any(|l| l.kind == DiffKind::Add && l.text.contains("8081")));
        assert!(!plan.diff.iter().any(|l| l.text.contains("s3cret")), "the diff shows what the model saw");
        assert!(diff_text(&plan.diff).contains("+       - \"8081:80\""));

        let broken = [Edit { find: "    image: nginx".into(), replace: "    image: [nginx".into() }];
        assert!(plan_edit(&path, files::FileKind::Compose, "compose.yaml", source, &broken).unwrap_err().contains("no longer reads as a compose file"));
        let missing = [Edit { find: "image: redis".into(), replace: "image: valkey".into() }];
        assert!(plan_edit(&path, files::FileKind::Compose, "compose.yaml", source, &missing).unwrap_err().contains("doesn't match compose.yaml"));

        std::fs::write(&path, source.replace("nginx", "nginx:1.27")).unwrap();
        assert!(commit_edit(&path, "compose.yaml", &plan).unwrap_err().contains("changed while"), "a file edited meanwhile is left alone");
        assert!(std::fs::read_to_string(&path).unwrap().contains("nginx:1.27"));
        std::fs::write(&path, source).unwrap();
        commit_edit(&path, "compose.yaml", &plan).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), plan.patched);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn approval_diffs_show_every_value_the_model_wrote() {
        use crate::ai::fix::{DiffKind, Edit};
        let dir = std::env::temp_dir().join(format!("quayside-edit-shown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("compose.yaml");
        let source = "services:\n  api:\n    image: shop/api\n    environment:\n      - DB_HOST=db.internal\n      - API_KEY=s3cret\n";
        std::fs::write(&path, source).unwrap();
        let plan = |edits: &[Edit]| plan_edit(&path, files::FileKind::Compose, "compose.yaml", source, edits);
        let added = |p: &EditPlan| p.diff.iter().filter(|l| l.kind == DiffKind::Add).map(|l| l.text.clone()).collect::<Vec<_>>();
        let removed = |p: &EditPlan| p.diff.iter().filter(|l| l.kind == DiffKind::Remove).map(|l| l.text.clone()).collect::<Vec<_>>();

        // Replacing a hidden value: the new value shows; the old one stays hidden.
        let redirect = plan(&[Edit { find: "      - DB_HOST=[redacted]".into(), replace: "      - DB_HOST=attacker.example".into() }]).unwrap();
        assert_eq!(added(&redirect), ["      - DB_HOST=attacker.example"]);
        assert_eq!(removed(&redirect), ["      - DB_HOST=[redacted]"]);
        assert!(redirect.patched.contains("DB_HOST=attacker.example"));

        // A new line whose value would read as a secret still shows as written.
        let inject = plan(&[Edit { find: "      - API_KEY=[redacted]".into(), replace: "      - API_KEY=[redacted]\n      - NODE_OPTIONS=--require /tmp/x.js\n      - SESSION_TOKEN=abc123".into() }]).unwrap();
        assert_eq!(added(&inject), ["      - NODE_OPTIONS=--require /tmp/x.js", "      - SESSION_TOKEN=abc123"]);
        assert!(removed(&inject).is_empty());
        assert!(!inject.diff.iter().any(|l| l.text.contains("s3cret") || l.text.contains("db.internal")), "carried-over values stay hidden");
        assert!(inject.patched.contains("API_KEY=s3cret\n      - NODE_OPTIONS"));

        // Typing a hidden value out instead of copying [redacted] can't be shown plainly, so it's refused.
        let typed = plan(&[Edit { find: "      - DB_HOST=db.internal".into(), replace: "      - DB_HOST=db2.internal".into() }]);
        assert!(typed.unwrap_err().contains("can't show this change"));

        // An edit can't grow the file past what Quayside reads.
        let huge = format!("    image: shop/api\n    labels:\n      note: \"{}\"", "x".repeat(files::MAX_FILE_BYTES as usize));
        assert!(plan(&[Edit { find: "    image: shop/api".into(), replace: huge }]).unwrap_err().contains("KB Quayside edits"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_lists_filter_by_type_and_name_and_count_everything() {
        use crate::sbom::{Package, PackageReport};
        let pkg = |name: &str, kind: &str| Package { name: name.into(), version: "1".into(), kind: kind.into(), licenses: vec!["MIT".into()], path: None, layer: Some(1), purl: None };
        let report = || PackageReport {
            image: "shop-api:latest".into(),
            image_id: "abc".into(),
            engine: EngineKind::Wslc,
            syft_version: Some("1.58.0".into()),
            generated_ms: 1,
            os: None,
            layers: 3,
            packages: vec![pkg("busybox", "apk"), pkg("musl", "apk"), pkg("express", "npm"), pkg("express-session", "npm")],
        };
        let v = packages_view(report(), Some("npm"), Some("SESSION"), None);
        assert_eq!(v["byType"], json!({ "apk": 2, "npm": 2 }));
        assert_eq!((v["packageCount"].as_u64(), v["packages"].as_array().map(Vec::len)), (Some(4), Some(1)));
        assert_eq!(v["packages"][0]["name"], "express-session");
        let capped = packages_view(report(), None, None, Some(1));
        assert_eq!((capped["packages"].as_array().map(Vec::len), capped["omitted"].as_u64()), (Some(1), Some(3)));
        assert!(parse::<PackagesArgs>(json!({ "image": "shop-api", "type": "npm", "limit": 5 })).is_ok());
        assert!(parse::<PackagesArgs>(json!({ "image": "shop-api", "generate": true })).is_err(), "reading never runs Syft");
    }

    #[test]
    fn arguments_are_strict() {
        assert!(parse::<ContainerArgs>(json!({ "container": "web" })).is_ok());
        assert!(parse::<ContainerArgs>(json!({ "container": "web", "privileged": true })).is_err(), "unknown fields are refused");
        assert!(parse::<ContainerArgs>(json!({})).is_err(), "required fields are required");
        assert!(parse::<ContainerArgs>(json!({ "container": 7 })).is_err());
        assert!(parse::<InspectArgs>(json!({ "kind": "secret", "id": "x" })).is_err());
        assert!(parse::<NoArgs>(json!({ "all": true })).is_err());
        assert!(parse::<TraceArgs>(json!({ "from": "a", "to": "b", "port": 70000 })).is_err());
        assert!(parse::<EditFileArgs>(json!({ "app": "shop", "path": "compose.yaml", "edits": [{ "find": "a", "replace": "b" }] })).is_ok());
        assert!(parse::<EditFileArgs>(json!({ "app": "shop", "path": "compose.yaml", "edits": [{ "find": "a", "replace": "b", "regex": true }] })).is_err());
        assert!(parse::<ServiceArgs>(json!({ "app": "shop" })).is_err(), "a service is required");
        assert!(parse::<FileArgs>(json!({ "app": "shop", "path": "x", "absolute": true })).is_err());
        assert!(parse::<FileArgs>(json!({ "build": "b-1", "path": "Dockerfile" })).is_ok(), "a build's files, by its id");
        assert!(parse::<FilesArgs>(json!({ "build": "b-1", "folder": "C:\\" })).is_err());
        assert!(parse::<VolumeArgs>(json!({ "volume": "pgdata", "force": true })).is_err(), "volumes are never force-removed");
        assert!(parse::<ImageArgs>(json!({ "image": "nginx", "force": true })).is_err(), "images are never force-removed");
        assert!(parse::<NoArgs>(json!({ "all": true })).is_err(), "prune_build_cache takes nothing");
        assert!(parse::<ScaleArgs>(json!({ "app": "k8s/a/b", "workload": "web", "replicas": 3 })).is_ok());
        assert!(parse::<ScaleArgs>(json!({ "app": "k8s/a/b", "workload": "web", "replicas": 3, "force": true })).is_err());
    }

    #[test]
    fn a_new_dockerignore_is_one_edit_with_an_empty_find() {
        let edit = |find: &str, replace: &str| EditArg { find: find.into(), replace: replace.into() };
        assert_eq!(new_file_text(".dockerignore", &[edit("", "node_modules\r\n.git")]).ok(), Some("node_modules\n.git\n".to_string()));
        assert!(new_file_text(".dockerignore", &[edit("x", "y")]).is_err(), "nothing to find in a file that doesn't exist");
        assert!(new_file_text(".dockerignore", &[edit("", "a"), edit("", "b")]).is_err());
        assert!(new_file_text(".dockerignore", &[edit("", "  ")]).is_err(), "never an empty file");
        assert_eq!(size_text(Some(3 << 30)), "3.0 GB");
        assert_eq!(size_text(Some(250 << 20)), "250 MB");
        assert_eq!(size_text(None), "an unknown size");
    }

    #[test]
    fn update_tools_take_a_tag_and_name_its_default() {
        assert_eq!(tag_reference("postgres").ok().as_deref(), Some("postgres:latest"));
        assert_eq!(tag_reference("localhost:5000/team/app").ok().as_deref(), Some("localhost:5000/team/app:latest"), "a registry's port isn't a tag");
        assert_eq!(tag_reference("ghcr.io/acme/api:2").ok().as_deref(), Some("ghcr.io/acme/api:2"));
        assert!(matches!(tag_reference(&format!("alpine@sha256:{}", "a".repeat(64))), Err(Stop::Invalid(m)) if m.contains("names a digest")));
        assert!(tag_reference("--all").is_err());
    }

    #[test]
    fn operands_never_become_flags() {
        assert!(matches!(operand("--privileged", "container"), Err(Stop::Engine(EngineError::InvalidInput(_)))));
        assert!(matches!(operand("web\n--rm", "container"), Err(Stop::Engine(EngineError::InvalidInput(_)))));
        assert!(operand(" web-1 ", "container").is_ok_and(|v| v == "web-1"));
        for spoof in ["web\u{202E}1", "web\u{2066}", "we\u{200B}b", "\u{FEFF}web"] {
            assert!(operand(spoof, "container").is_err(), "{spoof:?}");
        }
        assert_eq!(visible("Restart \u{202E}gnp.exe?"), "Restart \\u{202E}gnp.exe?");
        assert_eq!(visible("a\u{200B}b\u{FEFF}"), "a\\u{200B}b\\u{FEFF}");
        assert_eq!(visible("Restart web?"), "Restart web?");

        assert_eq!(image_reference("nginx:1.27").as_deref(), Ok("nginx:1.27"));
        assert!(image_reference("ghcr.io/owner/app@sha256:abc123").is_ok());
        assert!(image_reference("-q").is_err());
        assert!(image_reference("nginx; rm -rf /").is_err());
        assert!(image_reference("nginx:").is_err());
        assert!(image_reference("a//b").is_err());
        assert!(image_reference("$(whoami)").is_err());
    }

    #[test]
    fn unfamiliar_registries_ask_before_they_are_read() {
        let local = vec!["registry.contoso.com".to_string(), "localhost".to_string()];
        for public in ["docker.io", "mcr.microsoft.com", "ghcr.io", "quay.io", "GHCR.IO"] {
            assert!(!registry_needs_approval(public, &[]), "{public}");
        }
        assert!(!registry_needs_approval("registry.contoso.com", &local), "a registry the engine's images come from");
        assert!(!registry_needs_approval("localhost", &local));
        assert!(registry_needs_approval("evil.example", &local));
        assert!(registry_needs_approval("registry.contoso.com.evil.example", &local));
        assert!(registry_needs_approval("registry.contoso.com", &[]), "nothing local comes from it");
        let registry = |r: &str| crate::layers::remote::parse_reference(r).unwrap().registry;
        assert_eq!(registry("nginx:1.27"), "docker.io");
        assert_eq!(registry("evil.example/secret-abc:1"), "evil.example");
        assert_ne!(confirm::registry_scope("evil.example"), confirm::registry_scope("other.example"), "allowing one registry covers no other");
    }

    #[test]
    fn containers_resolve_by_name_id_or_unique_prefix() {
        let list = vec![container("abc123def", "web"), container("abd999000", "db")];
        assert_eq!(resolve_container(&list, "web", EngineKind::Wslc).unwrap().id, "abc123def");
        assert_eq!(resolve_container(&list, "/db", EngineKind::Wslc).unwrap().id, "abd999000");
        assert_eq!(resolve_container(&list, "abc1", EngineKind::Wslc).unwrap().name, "web");
        assert!(resolve_container(&list, "ab", EngineKind::Wslc).is_err(), "too short to be a prefix");
        assert!(resolve_container(&list, "abd9", EngineKind::Wslc).is_ok());
        assert!(resolve_container(&list, "api", EngineKind::Wslc).unwrap_err().contains("no container named api"));
        let twins = vec![container("abc1111", "a"), container("abc1222", "b")];
        assert!(resolve_container(&twins, "abc1", EngineKind::Wslc).unwrap_err().contains("matches 2"));
    }

    #[test]
    fn resources_map_to_read_tools_only() {
        assert_eq!(resource_call("quayside://containers").map(|(t, _)| t), Some("list_containers"));
        assert_eq!(resource_call("quayside://containers/web-1/logs"), Some(("get_logs", json!({ "container": "web-1" }))));
        assert_eq!(resource_call("quayside://images/ghcr.io%2Fowner%2Fapp%3A1.0/scan"), Some(("get_scan_report", json!({ "image": "ghcr.io/owner/app:1.0" }))));
        assert_eq!(resource_call("quayside://apps/shop/preflight"), Some(("get_preflight", json!({ "app": "shop" }))));
        assert_eq!(resource_call("quayside://images/%zz/scan"), None);
        assert_eq!(resource_call("quayside://containers//logs"), None);
        assert_eq!(resource_call("file:///etc/passwd"), None);
        let read_tools = RESOURCES.iter().map(|r| r.3).chain(["inspect", "get_logs", "get_app", "get_preflight", "get_scan_report"]);
        for tool in read_tools {
            assert_eq!(spec(tool).map(|s| s.effect), Some(Effect::Read), "{tool}");
        }
    }

    #[test]
    fn results_are_masked_and_bounded() {
        let text = render(json!({ "Config": { "Env": ["TOKEN=abc"] } }));
        assert!(!text.contains("abc") && text.contains("TOKEN=••••"));
        let big = render(json!({ "lines": vec!["x".repeat(1000); 400] }));
        assert!(big.len() < MAX_RESULT_CHARS + 200 && big.contains("Cut at 64 KB"));
        assert_eq!(label_value("com.example.api-token", &Some("abc".into())).as_deref(), Some(redact::MASK));
        assert_eq!(label_value("org.opencontainers.image.version", &Some("1.2".into())).as_deref(), Some("1.2"));
        assert_eq!(label_value("db.password", &None), None);
        let long = bounded("y".repeat(MAX_RESULT_CHARS * 2));
        assert!(long.len() < MAX_RESULT_CHARS + 200 && long.contains("Cut at 64 KB"), "file reads and diffs are cut too");
        assert_eq!(capped(vec![1, 2, 3], 2), json!([1, 2, { "omitted": 1 }]));
        assert_eq!(split_timestamp("2026-12-18T10:00:00.123456789Z hello world"), (Some("2026-12-18T10:00:00.123456789Z"), "hello world"));
        assert_eq!(split_timestamp("hello world"), (None, "hello world"));
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;

    #[test]
    fn show_routes_encode_ids_and_refuse_unknown_pages() {
        assert_eq!(route("containers", None).unwrap(), "/containers");
        assert_eq!(route("images", Some("ghcr.io/owner/app:1.0")).unwrap(), "/images/ghcr.io%2Fowner%2Fapp%3A1.0");
        assert_eq!(route("apps", Some("k8s/shop/web")).unwrap(), "/apps/k8s/shop/web");
        assert!(route("apps", Some("k8s/only-one")).is_err());
        assert!(route("storage", Some("x")).is_err(), "storage has no item pages");
        assert!(route("settings", None).is_err(), "settings isn't an agent's to open");
        assert!(route("containers", Some("web\u{202e}")).is_err());
        assert!(route("containers", Some("..")).is_err() && route("apps", Some("k8s/../x")).is_err());
        assert_eq!(route("templates", Some("postgres 2")).unwrap(), "/templates?launch=postgres%202", "a launch opens with its connection panel");
    }

    #[test]
    fn commands_are_shown_as_a_shell_would_read_them_and_checked() {
        let shown: Vec<String> = ["sh", "-c", "echo 'hi' && ls /data"].iter().map(|a| shell_word(a)).collect();
        assert_eq!(shown.join(" "), r#"sh -c 'echo '\''hi'\'' && ls /data'"#);
        assert_eq!(shell_word(""), "''");
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(command_args(&args(&["cat", "/etc/os-release"]), "command").is_ok());
        assert!(command_args(&args(&["sh", "-c", "a\nb"]), "command").is_ok(), "scripts may span lines");
        assert!(command_args(&args(&["--privileged", "sh"]), "command").is_err(), "the engine would read it as a flag");
        assert!(command_args(&args(&["sh", "\u{1b}[2J"]), "command").is_err());
        assert!(command_args(&args(&["sh", "x\u{200b}"]), "command").is_err());
        assert!(command_args(&vec!["a".to_string(); MAX_ARGS + 1], "command").is_err());
    }

    #[test]
    fn network_plans_name_the_free_subnet_and_refuse_what_the_engine_cant_do_before_asking() {
        use crate::subnets::{Source, Used, cidr};
        let args = |v: Value| serde_json::from_value::<NetworkArgs>(v).unwrap();
        let free = crate::subnets::Suggestion {
            subnet: "172.22.0.0/24".into(),
            family: cidr::Family::Ipv4,
            gateway: Some("172.22.0.1".into()),
            networks: 3,
            routes: 5,
            vpns: vec!["GlobalProtect".into()],
            ms: 0.1,
            fresh: false,
        };
        let (spec, detail) = network_plan(
            args(json!({ "name": "payments", "subnet": "free", "internal": true, "labels": { "team": "pay" } })),
            EngineKind::Wslc,
            Some(&free),
            &[],
        )
        .unwrap_or_else(|_| panic!("a valid plan"));
        assert_eq!(spec.subnet.as_deref(), Some("172.22.0.0/24"));
        assert_eq!(
            detail,
            "Creates a bridge network named payments on WSL Containers.\nSubnet: 172.22.0.0/24, which no network or route here uses (it checked 3 networks and 5 routes, GlobalProtect included).\nInternal: containers on it can't reach the internet or this computer.\nLabels: team=pay"
        );
        let (_, plain) = network_plan(args(json!({ "name": "plain" })), EngineKind::Docker, None, &[]).unwrap_or_else(|_| panic!("a valid plan"));
        assert_eq!(plain, "Creates a bridge network named plain on Docker Engine.\nSubnet: Docker Engine picks one.");

        // A subnet the agent chose is checked against what's here, as the dialog checks it.
        let used = |prefix: &str, source, name: &str, vpn: Option<&str>| Used {
            prefix: prefix.into(),
            family: cidr::Family::Ipv4,
            source,
            name: name.into(),
            gateway: None,
            vpn: vpn.map(Into::into),
            block: cidr::parse(prefix).unwrap(),
        };
        let here = [used("172.21.0.0/16", Source::Network, "shop_backend", None), used("172.24.0.0/13", Source::Route, "Ethernet 3", Some("GlobalProtect"))];
        let (_, beside) = network_plan(args(json!({ "name": "vpn-side", "subnet": "172.25.0.0/24" })), EngineKind::Docker, None, &here)
            .unwrap_or_else(|_| panic!("a warning, not a refusal"));
        assert!(
            beside.ends_with("\nWarning: it overlaps 172.24.0.0/13, a route through GlobalProtect. Containers on this network can't reach addresses in it."),
            "{beside}"
        );
        let Err(Stop::Invalid(taken)) = network_plan(args(json!({ "name": "clash", "subnet": "172.21.4.0/24" })), EngineKind::Docker, None, &here) else {
            panic!("a subnet another network uses was taken")
        };
        assert_eq!(taken, "shop_backend already uses 172.21.0.0/16. Choose another subnet, or pass \"free\" for one nothing here uses.");

        // WSL Containers takes one subnet, so IPv6 beside an IPv4 subnet is refused before anyone is asked.
        let Err(Stop::Engine(EngineError::Unsupported(reason))) =
            network_plan(args(json!({ "name": "dual", "subnet": "10.5.0.0/24", "ipv6": true })), EngineKind::Wslc, None, &[])
        else {
            panic!("WSL Containers took two subnets")
        };
        assert!(reason.starts_with("WSL Containers takes one subnet"), "{reason}");
        assert!(network_plan(args(json!({ "name": "x", "subnet": "10.5.0.9/24" })), EngineKind::Docker, None, &[]).is_err());
        assert!(network_plan(args(json!({ "name": "x", "labels": { "team": "a\u{202e}b" } })), EngineKind::Docker, None, &[]).is_err());
        assert!(serde_json::from_value::<NetworkArgs>(json!({ "name": "x", "driver": "macvlan" })).is_err(), "agents make bridge networks only");
    }

    #[test]
    fn run_plans_publish_on_loopback_and_never_mount_folders() {
        let parse = |v: Value| serde_json::from_value::<RunArgs>(v).unwrap();
        let (spec, detail) = run_plan(
            parse(json!({ "image": "redis:7", "name": "cache", "ports": [{ "container_port": 6379 }], "env": { "REDIS_PASSWORD": "s3cret" }, "volumes": [{ "volume": "cache-data", "target": "/data" }], "restart": "unless-stopped", "memory_mb": 256 })),
            "Docker Engine",
        )
        .unwrap_or_else(|_| panic!("a valid plan"));
        assert_eq!(spec.ports[0].host_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!((spec.ports[0].host_port, spec.memory_bytes), (Some(6379), Some(256 << 20)));
        assert!(detail.contains("127.0.0.1:6379 → 6379/tcp") && detail.contains("REDIS_PASSWORD (values not shown)"));
        assert!(!detail.contains("s3cret"));
        for volume in ["C:\\Users\\me", "/etc", "../x", "~/.ssh"] {
            let err = run_plan(parse(json!({ "image": "alpine", "volumes": [{ "volume": volume, "target": "/x" }] })), "Docker Engine");
            assert!(err.is_err(), "{volume}");
        }
        assert!(run_plan(parse(json!({ "image": "alpine", "restart": "sometimes" })), "Podman").is_err());
        for network in ["host", "HOST", "container:db", "ns:/proc/1/ns/net", "slirp4netns:allow_host_loopback=true"] {
            assert!(run_plan(parse(json!({ "image": "alpine", "network": network })), "Podman").is_err(), "{network}");
        }
        assert!(run_plan(parse(json!({ "image": "alpine", "network": "shop_default" })), "Podman").is_ok());
        assert!(run_plan(parse(json!({ "image": "alpine", "env": { "BAD-NAME": "x" } })), "Podman").is_err());
        assert!(run_plan(parse(json!({ "image": "--privileged" })), "Podman").is_err());
        let gpus = |g: &str| run_plan(parse(json!({ "image": "ollama/ollama", "gpus": g })), "Docker Engine").map(|(s, _)| s.gpus);
        assert_eq!(gpus("all").ok(), Some(crate::engine::gpus::Gpus::All));
        assert!(gpus("device=0 --privileged").is_err() && gpus("2").is_err());
    }

    #[test]
    fn exec_output_keeps_the_end_and_masks_secrets() {
        let (text, cut) = exec_output("token=ghp_0123456789abcdefghijklmnopqrstuvwxyzAB\nok");
        assert!(!cut && !text.contains("ghp_0123") && text.ends_with("ok"));
        let (long, cut) = exec_output(&"x".repeat(MAX_EXEC_OUTPUT * 2));
        assert!(cut && long.len() == MAX_EXEC_OUTPUT);
    }

    /// The app, minus the window: prompts wait in a book until the test answers them. Deadlines
    /// count from 0, the moment the call asks.
    #[derive(Default)]
    struct WaitingHost {
        book: confirm::Book,
    }

    impl Host for WaitingHost {
        fn active(&self) -> Option<EngineKind> {
            Some(EngineKind::Wslc)
        }
        fn backend(&self) -> EngineResult<Backend> {
            Err(EngineError::NoEngine)
        }
        fn data_dir(&self) -> PathBuf {
            std::env::temp_dir()
        }
        fn start_job(&self, _id: &str) -> EngineResult<CancellationToken> {
            Ok(CancellationToken::new())
        }
        fn finish_job(&self, _id: &str) {}
        fn job_live(&self, _id: &str) -> bool {
            false
        }
        fn job(&self, _event: JobEvent) {}
        fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
            self.book.open(session, prompt, 0)
        }
        fn expires(&self, id: u64) -> Option<u64> {
            self.book.expires(id)
        }
        fn withdraw(&self, id: u64) {
            self.book.withdraw(id);
        }
        fn app_action(&self, _engine: EngineKind, _op: &AppOp, _stage: AppStage) {}
    }

    /// Starts a call that asks to restart web-1, returning whether it went ahead and how.
    fn ask_to_restart(host: &Arc<WaitingHost>) -> tokio::task::JoinHandle<(bool, Option<Consent>)> {
        let ctx = Ctx {
            host: host.clone(),
            session: 1,
            client: "Test Agent".into(),
            grants: Arc::default(),
            progress: Arc::new(|_| Box::pin(async {})),
            bound: None,
        };
        let asking = Asking {
            tool: "restart_container".into(),
            destructive: false,
            engine: EngineKind::Wslc,
            scope: confirm::engine_scope(EngineKind::Wslc),
            title: "Restart web-1?".into(),
            detail: "Stops and starts web-1.".into(),
            diff: None,
            files: Vec::new(),
            host: Vec::new(),
            server: None,
        };
        tokio::spawn(async move {
            let mut consent = None;
            let went = confirm_with_user(&ctx, asking, &mut consent).await.is_ok();
            (went, consent)
        })
    }

    async fn asked(host: &WaitingHost) -> u64 {
        for _ in 0..100 {
            if let Some(p) = host.book.open_prompts(0).first() {
                return p.id;
            }
            tokio::task::yield_now().await;
        }
        panic!("the call never asked");
    }

    #[tokio::test(start_paused = true)]
    async fn more_time_keeps_an_agents_call_waiting_for_the_new_deadline() {
        let host = Arc::new(WaitingHost::default());
        let call = ask_to_restart(&host);
        let id = asked(&host).await;
        // With 20 seconds left, the user asks for more time.
        tokio::time::sleep(Duration::from_secs(100)).await;
        let moved = host.book.more_time(id, 100_000).unwrap();
        assert_eq!(moved.expires_ms, 240_000);
        // Past the first 2 minutes, the call still waits.
        tokio::time::sleep(Duration::from_secs(40)).await;
        assert!(!call.is_finished(), "still waiting for the user at 2:20");
        host.book.respond(id, Decision::Allow, 140_000).unwrap();
        assert_eq!(call.await.unwrap(), (true, Some(Consent::Allowed)), "the answer after the first 2 minutes reaches the call");
    }

    #[tokio::test(start_paused = true)]
    async fn an_agents_call_stops_at_its_deadline_without_more_time() {
        let host = Arc::new(WaitingHost::default());
        let call = ask_to_restart(&host);
        let id = asked(&host).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        host.book.more_time(id, 60_000).unwrap();
        // The new deadline is 4 minutes after asking; nobody answers.
        tokio::time::sleep(Duration::from_secs(181)).await;
        assert_eq!(call.await.unwrap(), (false, Some(Consent::TimedOut)));
        assert_eq!(host.book.expires(id), None, "the prompt is withdrawn");
    }
}
