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
const MAX_RESULT_CHARS: usize = 256 << 10;
const MAX_LOG_LINE_CHARS: usize = 2000;
const DEFAULT_TAIL: u32 = 100;
const MAX_TAIL: u32 = 1000;
const DEFAULT_VULNERABILITIES: u32 = 50;
const MAX_VULNERABILITIES: u32 = 500;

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
    fn start_job(&self, id: &str) -> EngineResult<CancellationToken>;
    fn finish_job(&self, id: &str);
    fn job(&self, event: JobEvent);
    /// Shows a confirmation in Quayside; the answer arrives on the receiver.
    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>);
    /// Closes a confirmation nobody will answer.
    fn withdraw(&self, id: u64);
    fn app_action(&self, engine: EngineKind, op: &AppOp, stage: AppStage);
}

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
    description: &'static str,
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
    reader("list_containers", "List Containers", "Containers on the active engine with their state, health, image, ports and Compose app. Filter to one app or to running containers."),
    reader("list_images", "List Images", "Images on the active engine with their tags, sizes and how many containers use them."),
    reader("list_volumes", "List Volumes", "Volumes on the active engine."),
    reader("list_networks", "List Networks", "Networks on the active engine."),
    reader(
        "inspect",
        "Inspect",
        "The engine's full details for one container, image, volume or network. Environment values and other secrets are masked.",
    ),
    reader(
        "get_logs",
        "Get Logs",
        "Recent log lines from a container, or from every container in an app, oldest first with timestamps. Secrets are masked. Give exactly one of container or app.",
    ),
    reader("list_apps", "List Apps", "Compose apps on the active engine: running ones, and compose files opened in Quayside, with each app's state."),
    reader(
        "get_app",
        "Get App",
        "One app's model: its services and their containers, roles (main, init, sidecar), ports, mounts, networks, volumes, and the dependency graph between them.",
    ),
    reader(
        "get_preflight",
        "Check App",
        "Checks an app's compose file against this PC and the engine before it starts: missing files and folders, ports in use, images for another architecture, and more. Each finding says how to fix it.",
    ),
    reader(
        "get_network_findings",
        "Get Network Findings",
        "Network problems Quayside detects between containers: names that don't resolve, ports nothing listens on, containers on different networks, proxy settings that point nowhere. Scope to a container or an app, or leave both out for everything.",
    ),
    reader("list_scan_reports", "List Scan Reports", "Saved vulnerability scan summaries for images on the active engine."),
    reader("get_scan_report", "Get Scan Report", "The saved vulnerability scan for one image: counts by severity and the most severe findings first, with fixed versions."),
    changer("start_container", "Start Container", "Starts a stopped container. Quayside asks the user to allow this first.", false),
    changer("stop_container", "Stop Container", "Stops a running container; nothing is deleted. Quayside asks the user to allow this first.", false),
    changer("restart_container", "Restart Container", "Stops and starts a container. Quayside asks the user to allow this first.", false),
    Spec {
        name: "remove_container",
        title: "Remove Container",
        description: "Deletes a container. Set force to remove a running one. Its volumes and image stay. Quayside always asks the user to allow this first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer("pull_image", "Pull Image", "Downloads an image from its registry to the active engine. Quayside asks the user to allow this first.", true),
    changer(
        "start_app",
        "Start App",
        "Starts an app: creates and starts its services from the compose file when Quayside knows it, or starts its existing containers. Quayside asks the user to allow this first.",
        true,
    ),
    changer(
        "apply_app_changes",
        "Apply App Changes",
        "Applies an app's compose file: recreates services whose configuration changed and starts anything missing (like compose up). Quayside asks the user to allow this first.",
        true,
    ),
    changer("stop_app", "Stop App", "Stops every running container in an app; nothing is deleted. Quayside asks the user to allow this first.", false),
    changer("restart_app", "Restart App", "Restarts every container in an app. Quayside asks the user to allow this first.", false),
    Spec {
        name: "remove_app",
        title: "Remove App",
        description: "Removes an app's containers and networks (like compose down). Set remove_volumes to delete its volumes and their data too. Quayside always asks the user to allow this first.",
        effect: Effect::Destroy,
        open_world: false,
    },
    changer(
        "run_network_trace",
        "Trace a Request",
        "Traces a request from one container to another container, service, host:port or URL, step by step: name lookup, listening, connection and HTTP. Runs a short-lived helper container in the source's network. Quayside asks the user to allow this first.",
        false,
    ),
    changer(
        "scan_image",
        "Scan Image",
        "Scans an image for known vulnerabilities with Trivy or Grype (installed in Quayside's Security page) and saves the report. Quayside asks the user to allow this first.",
        true,
    ),
];

pub fn spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.name == name)
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

const CONTAINER: &str = "A container's name or ID, as list_containers shows.";
const APP: &str = "An app's name, as list_apps shows.";

fn schema(name: &str) -> Value {
    let container = || json!({ "type": "string", "description": CONTAINER });
    let app = || json!({ "type": "string", "description": APP });
    match name {
        "list_containers" => object(
            json!({ "app": { "type": "string", "description": "Only this app's containers." }, "running": { "type": "boolean", "description": "Only running containers." } }),
            &[],
        ),
        "inspect" => object(
            json!({ "kind": { "type": "string", "enum": ["container", "image", "volume", "network"] }, "id": { "type": "string", "description": "Its name or ID." } }),
            &["kind", "id"],
        ),
        "get_logs" => object(
            json!({ "container": container(), "app": app(), "tail": { "type": "integer", "minimum": 1, "maximum": MAX_TAIL, "description": "How many recent lines (per container for an app). Default 100." } }),
            &[],
        ),
        "get_app" | "get_preflight" | "start_app" | "apply_app_changes" | "stop_app" | "restart_app" => object(json!({ "app": app() }), &["app"]),
        "remove_app" => object(
            json!({ "app": app(), "remove_volumes": { "type": "boolean", "description": "Also delete the app's volumes and all data in them. Default false." } }),
            &["app"],
        ),
        "get_network_findings" => object(json!({ "container": container(), "app": app() }), &[]),
        "get_scan_report" => object(
            json!({ "image": { "type": "string", "description": "The image reference, such as nginx:latest." }, "limit": { "type": "integer", "minimum": 1, "maximum": MAX_VULNERABILITIES, "description": "How many findings to include, most severe first. Default 50." } }),
            &["image"],
        ),
        "start_container" | "stop_container" | "restart_container" => object(json!({ "container": container() }), &["container"]),
        "remove_container" => object(
            json!({ "container": container(), "force": { "type": "boolean", "description": "Stop it first if it's running. Default false." } }),
            &["container"],
        ),
        "pull_image" => object(json!({ "reference": { "type": "string", "description": "The image to pull, such as nginx:1.27 or ghcr.io/owner/app:tag." } }), &["reference"]),
        "run_network_trace" => object(
            json!({
                "from": { "type": "string", "description": "The running container the request starts in." },
                "to": { "type": "string", "description": "A container or service name, host:port, or URL." },
                "port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "The port, when `to` doesn't include one." },
                "allow_helper_pull": { "type": "boolean", "description": "Pull Quayside's small helper image if the engine doesn't have it. Default false." }
            }),
            &["from", "to"],
        ),
        "scan_image" => object(
            json!({ "image": { "type": "string", "description": "The image reference, such as nginx:latest." }, "scanner": { "type": "string", "enum": ["trivy", "grype"], "description": "Which scanner; the first installed one when left out." } }),
            &["image"],
        ),
        _ => object(json!({}), &[]),
    }
}

/// Every tool, as `tools/list` returns them.
pub fn catalog() -> Vec<Tool> {
    SPECS
        .iter()
        .map(|s| {
            let schema = match schema(s.name) {
                Value::Object(map) => map,
                _ => JsonObject::new(),
            };
            let annotations = ToolAnnotations::with_title(s.title).read_only(s.effect == Effect::Read).open_world(s.open_world);
            let annotations = if s.effect == Effect::Read { annotations } else { annotations.destructive(s.effect == Effect::Destroy) };
            Tool::new(s.name, s.description, Arc::new(schema)).with_title(s.title).with_annotations(annotations)
        })
        .collect()
}

// ───────────── Resources ─────────────

const RESOURCES: &[(&str, &str, &str, &str)] = &[
    ("quayside://engines", "engines", "Engines", "get_engines"),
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
}

impl Consent {
    pub fn label(self) -> &'static str {
        match self {
            Consent::Allowed => "Allowed by you",
            Consent::AllowedForSession => "Allowed for this session",
            Consent::Remembered => "Allowed earlier this session",
            Consent::Denied => "Denied by you",
            Consent::TimedOut => "Not answered in 2 minutes",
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
                "Nobody answered in Quayside within 2 minutes, so nothing was done. Ask the user to look at Quayside, then try again.".into()
            }
            Stop::Refused(_) => "The user declined this in Quayside, so nothing was done. Don't try again unless they ask you to.".into(),
        }
    }
}

pub async fn call(ctx: &Ctx, name: &str, args: Option<JsonObject>) -> Outcome {
    let mut consent = None;
    let result = dispatch(ctx, name, Value::Object(args.unwrap_or_default()), &mut consent).await;
    Outcome { result: result.map_err(Stop::message), consent }
}

/// Only read tools: what `resources/read` may run.
pub async fn read(ctx: &Ctx, name: &str, args: Value) -> Result<String, String> {
    if spec(name).is_none_or(|s| s.effect != Effect::Read) {
        return Err(format!("{name} isn't a read tool."));
    }
    let mut consent = None;
    dispatch(ctx, name, args, &mut consent).await.map_err(Stop::message)
}

/// Masks secrets, then serializes compactly within the size cap.
fn render(mut value: Value) -> String {
    redact::json(&mut value);
    let text = value.to_string();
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

/// A name or ID passed to the engine: never a flag, never a control character.
fn operand(value: &str, what: &str) -> Result<String, Stop> {
    Ok(cli::operand(value, what)?)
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
struct TraceArgs {
    from: String,
    to: String,
    port: Option<u16>,
    #[serde(default)]
    allow_helper_pull: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanArgs {
    image: String,
    scanner: Option<ScannerKind>,
}

async fn dispatch(ctx: &Ctx, name: &str, args: Value, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let Some(spec) = spec(name) else {
        return Err(Stop::Invalid(format!("Quayside has no tool named {name}.")));
    };
    match name {
        "get_engines" => {
            parse::<NoArgs>(args)?;
            engines(ctx).await.map(render)
        }
        "list_containers" => list_containers(ctx, parse(args)?).await.map(render),
        "list_images" => {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "images": capped(backend.images().await?, MAX_ITEMS) })))
        }
        "list_volumes" => {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "volumes": capped(backend.volumes().await?, MAX_ITEMS) })))
        }
        "list_networks" => {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "networks": capped(backend.networks().await?, MAX_ITEMS) })))
        }
        "inspect" => {
            let a: InspectArgs = parse(args)?;
            let id = operand(&a.id, "name or ID")?;
            Ok(render(ctx.host.backend()?.inspect(a.kind, &id).await?))
        }
        "get_logs" => logs(ctx, parse(args)?).await.map(render),
        "list_apps" => {
            parse::<NoArgs>(args)?;
            list_apps(ctx).await.map(render)
        }
        "get_app" => {
            let a: AppArgs = parse(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!(find_app(ctx, &backend, &a.app).await?)))
        }
        "get_preflight" => preflight(ctx, parse(args)?).await.map(render),
        "get_network_findings" => network_findings(ctx, parse(args)?).await.map(render),
        "list_scan_reports" => {
            parse::<NoArgs>(args)?;
            let backend = ctx.host.backend()?;
            Ok(render(json!({ "engine": backend.kind, "reports": capped(crate::security::reports(&ctx.host.data_dir(), backend.kind), MAX_ITEMS) })))
        }
        "get_scan_report" => scan_report(ctx, parse(args)?).await.map(render),
        "start_container" => container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Start, consent).await,
        "stop_container" => container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Stop, consent).await,
        "restart_container" => container_lifecycle(ctx, spec, parse(args)?, ContainerAction::Restart, consent).await,
        "remove_container" => remove_container(ctx, spec, parse(args)?, consent).await,
        "pull_image" => pull_image(ctx, spec, parse(args)?, consent).await,
        "start_app" | "apply_app_changes" | "stop_app" | "restart_app" => {
            let a: AppArgs = parse(args)?;
            app_action(ctx, spec, &a.app, false, consent).await
        }
        "remove_app" => {
            let a: RemoveAppArgs = parse(args)?;
            app_action(ctx, spec, &a.app, a.remove_volumes, consent).await
        }
        "run_network_trace" => network_trace(ctx, spec, parse(args)?, consent).await,
        "scan_image" => scan_image(ctx, spec, parse(args)?, consent).await,
        _ => Err(Stop::Invalid(format!("Quayside has no tool named {name}."))),
    }
}

// ───────────── Reads ─────────────

async fn engines(ctx: &Ctx) -> Result<Value, Stop> {
    let (wslc, docker, podman) = tokio::join!(engine::detect(EngineKind::Wslc), engine::detect(EngineKind::Docker), engine::detect(EngineKind::Podman));
    Ok(json!({ "active": ctx.host.active(), "engines": [wslc.info(), docker.info(), podman.info()] }))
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
    apps(ctx, backend)
        .await?
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| Stop::Invalid(format!("There's no app named {name} on {}. list_apps shows what's there.", backend.kind.display_name())))
}

async fn list_apps(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let list: Vec<Value> = apps(ctx, &backend)
        .await?
        .into_iter()
        .map(|a| {
            json!({
                "name": a.name,
                "file": a.file,
                "phase": a.status.phase,
                "detail": a.status.detail,
                "services": a.workloads.len(),
                "running": a.running,
                "fileMissing": a.missing,
            })
        })
        .collect();
    Ok(json!({ "engine": backend.kind, "apps": capped(list, MAX_ITEMS) }))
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
            let skip = all.len().saturating_sub(MAX_TAIL as usize);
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
        "nginx": overview.nginx,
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

/// Asks the user, unless they already allowed this tool for the session.
async fn ask(ctx: &Ctx, spec: &Spec, engine: EngineKind, title: String, detail: String, consent: &mut Option<Consent>) -> Result<(), Stop> {
    let destructive = spec.effect == Effect::Destroy;
    if ctx.grants.lock_safe().covers(spec.name, destructive) {
        *consent = Some(Consent::Remembered);
        return Ok(());
    }
    let prompt = Prompt { id: 0, client: ctx.client.clone(), tool: spec.name.into(), title, detail, destructive, engine, expires_ms: 0 };
    let (prompt, answer) = ctx.host.ask(ctx.session, prompt);
    let pending = Pending { host: ctx.host.clone(), id: prompt.id };
    (ctx.progress)(format!("Waiting for the user to allow this in Quayside: {}", prompt.title)).await;
    let decision = match tokio::time::timeout(CONFIRM_TIMEOUT, answer).await {
        Ok(Ok(decision)) => confirm::effective(decision, destructive),
        // Withdrawn: the server was turned off while asking.
        Ok(Err(_)) => Decision::Deny,
        Err(_) => {
            *consent = Some(Consent::TimedOut);
            return Err(Stop::Refused(Consent::TimedOut));
        }
    };
    drop(pending);
    ctx.grants.lock_safe().record(spec.name, decision, destructive);
    let given = match decision {
        Decision::Allow => Consent::Allowed,
        Decision::AllowSession => Consent::AllowedForSession,
        Decision::Deny => Consent::Denied,
    };
    *consent = Some(given);
    if given == Consent::Denied { Err(Stop::Refused(given)) } else { Ok(()) }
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
    let result = backend.container_action(&c.id, action).await;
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
    let result = backend.remove(ObjectType::Container, &c.id, a.force).await;
    job.finish(&result);
    result?;
    Ok(format!("Removed {name} from {on}."))
}

async fn pull_image(ctx: &Ctx, spec: &Spec, a: PullArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let reference = image_reference(&a.reference).map_err(Stop::Invalid)?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let detail = format!(
        "Downloads {reference} from its registry to {on}. If another image already has this name, the name moves to the new one; running containers keep the image they started with."
    );
    ask(ctx, spec, engine, format!("Pull {reference}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let args = backend.args_pull(&reference)?;
    let job = Job::start(ctx, engine, "pull", format!("Pull {reference}"), format!("Pulled {reference}"))?;
    let result = pull(&backend, &args, &job).await;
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
    if action == AppAction::Up && let Some(file) = known_file(&model) {
        let report = crate::preflight::run(&backend, Path::new(&file)).await;
        let problems: Vec<&str> = report.findings.iter().filter(|f| f.severity == netdiag::findings::Severity::Problem).map(|f| f.title.as_str()).collect();
        if !problems.is_empty() {
            detail.push_str(&format!(" Preflight found {} that may stop it from starting: {}.", if problems.len() == 1 { "a problem".into() } else { format!("{} problems", problems.len()) }, problems.join("; ")));
        }
    }
    ask(ctx, spec, engine, title, detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let op = AppOp { action, name: model.name.clone(), file: known_file(&model), remove_volumes };
    let job = Job::start(ctx, engine, "task", format!("{verb} {}", model.name), format!("{done} {}", model.name))?;
    ctx.host.app_action(engine, &op, AppStage::Before);
    let mut log = job.logger();
    let result = crate::apps::run(&backend, &op, &job.token, &mut log).await;
    job.finish(&result);
    result?;
    ctx.host.app_action(engine, &op, AppStage::Succeeded);
    Ok(format!("{done} {} on {on}.", model.name))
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
    let scanners = crate::security::detect(&data_dir).await;
    let chosen = scanners
        .iter()
        .find(|s| a.scanner.is_some_and(|k| s.kind == k))
        .or_else(|| scanners.first())
        .cloned()
        .ok_or_else(|| Stop::Invalid("Neither Trivy nor Grype is installed. The user can install one from Quayside's Security page.".into()))?;
    let scanner = if chosen.kind == ScannerKind::Trivy { "Trivy" } else { "Grype" };
    let detail = format!(
        "Exports {image} from {on} to a temporary file and scans it with {scanner} on this PC. The report is saved in Quayside; the image isn't changed. {scanner} may download its vulnerability database first."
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
        }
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
                assert!(spec.description.contains("asks the user to allow this first"), "{} says it asks", spec.name);
            }
        }
        let destroy: Vec<&str> = SPECS.iter().filter(|s| s.effect == Effect::Destroy).map(|s| s.name).collect();
        assert_eq!(destroy, ["remove_container", "remove_app"]);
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
    }

    #[test]
    fn operands_never_become_flags() {
        assert!(matches!(operand("--privileged", "container"), Err(Stop::Engine(EngineError::InvalidInput(_)))));
        assert!(matches!(operand("web\n--rm", "container"), Err(Stop::Engine(EngineError::InvalidInput(_)))));
        assert!(operand(" web-1 ", "container").is_ok_and(|v| v == "web-1"));

        assert_eq!(image_reference("nginx:1.27").as_deref(), Ok("nginx:1.27"));
        assert!(image_reference("ghcr.io/owner/app@sha256:abc123").is_ok());
        assert!(image_reference("-q").is_err());
        assert!(image_reference("nginx; rm -rf /").is_err());
        assert!(image_reference("nginx:").is_err());
        assert!(image_reference("a//b").is_err());
        assert!(image_reference("$(whoami)").is_err());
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
        assert!(big.len() < MAX_RESULT_CHARS + 200 && big.contains("Cut at 256 KB"));
        assert_eq!(capped(vec![1, 2, 3], 2), json!([1, 2, { "omitted": 1 }]));
        assert_eq!(split_timestamp("2026-12-18T10:00:00.123456789Z hello world"), (Some("2026-12-18T10:00:00.123456789Z"), "hello world"));
        assert_eq!(split_timestamp("hello world"), (None, "hello world"));
    }
}
