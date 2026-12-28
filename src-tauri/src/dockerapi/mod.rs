//! Quayside's Docker Engine API endpoint (docs/docker-api.md).
//!
//! Docker clients (the `docker` CLI, Compose, Testcontainers, VS Code, Aspire) talk to Quayside's
//! pipe, `\\.\pipe\quayside-docker` (a `0600` socket on macOS and Linux), and to Windows' default
//! `\\.\pipe\docker_engine` too when nothing else holds it. Each connection reaches the daemon of
//! the engine selected in Quayside at that moment; see `upstream` for how, and `wslc` for what
//! WSL Containers needs changed on the way. Both pipes are open only to the signed-in user, and
//! the setting to turn the endpoint off is in Settings > Docker API.

pub(crate) mod apple;
mod distro;
mod podman;
pub(crate) mod proxy;
pub(crate) mod translate;
pub(crate) mod upstream;
mod wsl;
pub(crate) mod wslc;

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use bytes::Bytes;
use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    mcp::pipe,
    persist,
    state::AppState,
};

pub const EVENT_STATUS: &str = "docker-api://status";
pub const CONTEXT_NAME: &str = "quayside";

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    enabled: bool,
    claim_default: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: true, claim_default: true }
    }
}

/// Runs engine commands; `Backend` in the app, a recorder in tests.
#[async_trait::async_trait]
pub trait Cli: Send + Sync {
    async fn run(&self, args: Vec<String>) -> EngineResult<String>;

    /// Runs a command with `input` on its stdin.
    async fn run_input(&self, _args: Vec<String>, _input: Bytes) -> EngineResult<String> {
        Err(EngineError::Unsupported("This engine's commands take no input here.".into()))
    }

    /// The program, for commands whose output streams; none in tests.
    fn program(&self) -> Option<&Path> {
        None
    }

    /// The WSL distro the engine runs in, for paths inside it (`\\wsl.localhost\<distro>\…`).
    fn wsl_distro(&self) -> Option<&str> {
        None
    }

    /// Whether folders on this computer reach the engine's containers: not for a Docker context
    /// on another computer (`engine::proxy::containers::folders_reach`).
    fn folders_reach(&self) -> bool {
        true
    }
}

#[async_trait::async_trait]
impl Cli for Backend {
    async fn run(&self, args: Vec<String>) -> EngineResult<String> {
        Backend::run(self, args, ACTION_TIMEOUT).await
    }

    fn wsl_distro(&self) -> Option<&str> {
        crate::engine::wsl::distro_of(&self.prefix)
    }

    fn folders_reach(&self) -> bool {
        crate::engine::proxy::containers::folders_reach(self)
    }
}

/// Opens connections to the engine's daemon.
#[async_trait::async_trait]
pub trait Connect: Send + Sync {
    async fn take(&self) -> io::Result<upstream::Stream>;
}

#[async_trait::async_trait]
impl Connect for upstream::Pool {
    async fn take(&self) -> io::Result<upstream::Stream> {
        upstream::Pool::take(self).await
    }
}

/// What a request needs changed on its way to the daemon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handler {
    Wslc,
    DockerInWsl,
    /// No daemon: Quayside answers with Apple's `container` CLI (`apple`).
    Apple,
    Pass,
}

/// The engine that new connections reach.
pub struct Target {
    pub kind: EngineKind,
    pub generation: u64,
    pub handler: Handler,
    pub cli: Arc<dyn Cli>,
    pub connect: Arc<dyn Connect>,
    pub session: wslc::Session,
    pub route: String,
}

#[derive(Serialize, Clone, Copy, Default, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum EndpointState {
    #[default]
    Off,
    Listening,
    /// Another program serves it (Docker Desktop, Podman).
    Taken,
    /// Left alone on purpose; the reason says why. Only Windows has a default pipe to leave alone.
    #[cfg_attr(not(windows), allow(dead_code))]
    Skipped,
    Failed,
}

#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    address: String,
    /// The `DOCKER_HOST` value for it.
    docker_host: String,
    state: EndpointState,
    reason: Option<String>,
}

#[derive(Default)]
struct Inner {
    listener: Option<CancellationToken>,
    own: Endpoint,
    default: Option<Endpoint>,
    target: Option<Arc<Target>>,
    pool: Option<Arc<upstream::Pool>>,
}

pub struct DockerApi {
    settings_path: PathBuf,
    settings: Mutex<Settings>,
    inner: Mutex<Inner>,
    connections: AtomicU64,
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// Open client connections and requests served since Quayside started, for the metrics.
pub(crate) fn activity(app: &tauri::AppHandle) -> (u64, u64) {
    use tauri::Manager;
    let connections = app.try_state::<DockerApi>().map_or(0, |api| api.connections.load(Ordering::Relaxed));
    (connections, REQUESTS.load(Ordering::Relaxed))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextStatus {
    name: &'static str,
    exists: bool,
    current: bool,
    /// Where Docker keeps contexts; `DOCKER_CONFIG` or `~/.docker`.
    config_dir: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    claim_default: bool,
    endpoints: Vec<Endpoint>,
    engine: Option<EngineKind>,
    /// How connections reach the engine's daemon.
    route: Option<String>,
    connections: u64,
    requests: u64,
    context: ContextStatus,
}

/// Quayside's own pipe, kept apart from the installed app's in debug builds.
pub fn own_address() -> String {
    let debug = if cfg!(debug_assertions) { "-debug" } else { "" };
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\quayside-docker{debug}")
    }
    #[cfg(unix)]
    {
        pipe::private_path(&format!("docker{debug}.sock")).display().to_string()
    }
}

pub fn docker_host(address: &str) -> String {
    if cfg!(windows) { format!("npipe://{}", address.replace('\\', "/")) } else { format!("unix://{address}") }
}

#[cfg(windows)]
const DEFAULT_PIPE: &str = r"\\.\pipe\docker_engine";

/// Docker Desktop serves the default pipe itself when it runs, so Quayside leaves it alone where
/// Docker Desktop is installed rather than racing it.
#[cfg(windows)]
fn docker_desktop_installed() -> bool {
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    program_files.join(r"Docker\Docker\Docker Desktop.exe").exists()
}

impl DockerApi {
    /// Whether Quayside's own pipe is listening, so Docker clients Quayside starts can use it.
    pub fn listening(&self) -> bool {
        self.inner.lock_safe().own.state == EndpointState::Listening
    }

    fn status(&self) -> Status {
        let settings = *self.settings.lock_safe();
        let inner = self.inner.lock_safe();
        Status {
            enabled: settings.enabled,
            claim_default: settings.claim_default,
            endpoints: std::iter::once(inner.own.clone()).chain(inner.default.clone()).collect(),
            engine: inner.target.as_ref().map(|t| t.kind),
            route: inner.target.as_ref().map(|t| t.route.clone()),
            connections: self.connections.load(Ordering::Relaxed),
            requests: REQUESTS.load(Ordering::Relaxed),
            context: context_status(),
        }
    }
}

fn emit_status(app: &AppHandle) {
    let _ = app.emit(EVENT_STATUS, ());
}

/// Loads the saved choice and starts listening unless the user turned the endpoint off.
pub fn setup(app: &AppHandle, config_dir: PathBuf) {
    let settings_path = config_dir.join("docker-api.json");
    let settings = persist::load_json::<Settings>(&settings_path).unwrap_or_default();
    let own = Endpoint { address: own_address(), docker_host: docker_host(&own_address()), ..Default::default() };
    app.manage(DockerApi { settings_path, settings: Mutex::new(settings), inner: Mutex::new(Inner { own, ..Default::default() }), connections: AtomicU64::new(0) });
    if EngineKind::HERE.contains(&EngineKind::Apple) {
        tauri::async_runtime::spawn(serve_apple());
    }
    if settings.enabled {
        start(app);
    }
}

/// Quayside's own socket for Apple's containers, which the Apple engine's `docker` CLI talks to
/// (`engine::apple`). It answers for Apple whichever engine Docker clients reach, and whether or
/// not the endpoint is on.
async fn serve_apple() {
    let address = crate::engine::apple::socket_path().display().to_string();
    let mut listener = match pipe::Listener::bind_named(&address).await {
        Ok(listener) => listener,
        Err(e) => {
            crate::telemetry::warn("Docker API · Apple", &address, &e.to_string());
            return;
        }
    };
    while let Ok(accepted) = listener.accept().await {
        let Some(stream) = accepted else { continue };
        let target = crate::engine::apple::cli().map(|exe| Target::apple(exe, 0)).ok_or_else(|| "Apple's container CLI isn't installed.".to_string());
        tauri::async_runtime::spawn(proxy::serve(stream, proxy::Conn::new(target)));
    }
}

/// Called when the selected engine changes: the next connection reaches the new engine, and its
/// ready connections are opened now so the first client doesn't wait.
pub fn engine_changed(app: &AppHandle) {
    let Some(api) = app.try_state::<DockerApi>() else { return };
    if !api.settings.lock_safe().enabled {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = target(&app).await;
        emit_status(&app);
    });
}

/// The target for a new connection, made once per engine selection.
async fn target(app: &AppHandle) -> Result<Arc<Target>, String> {
    let state = app.state::<AppState>();
    let api = app.state::<DockerApi>();
    let active = state.active().ok_or_else(|| "Quayside has no container engine selected. Open Quayside and choose one.".to_string())?;
    if let Some(target) = api.inner.lock_safe().target.clone().filter(|t| t.generation == active.generation) {
        return Ok(target);
    }
    let backend = state.backend_for(active.kind).map_err(|e| e.to_string())?;
    let (target, pool) = Target::new(backend, active.generation).await?;
    let mut inner = api.inner.lock_safe();
    // Another connection may have made it meanwhile; keep the newest generation.
    if let Some(existing) = inner.target.clone().filter(|t| t.generation >= active.generation) {
        if let Some(pool) = pool {
            pool.drain();
        }
        return Ok(existing);
    }
    if let Some(old) = std::mem::replace(&mut inner.pool, pool) {
        old.drain();
    }
    inner.target = Some(target.clone());
    Ok(target)
}

impl Target {
    /// The target for an engine, with its connections opened ahead of the first client. Apple's
    /// containers have no daemon to connect to.
    pub async fn new(backend: Backend, generation: u64) -> Result<(Arc<Target>, Option<Arc<upstream::Pool>>), String> {
        if backend.kind == EngineKind::Apple {
            let exe = crate::engine::apple::cli().ok_or("Apple's container CLI isn't installed. Get it from https://github.com/apple/container/releases.")?;
            return Ok((Target::apple(exe, generation), None));
        }
        let route = upstream::route_for(&backend).await.map_err(|e| format!("Quayside can't reach {}'s API: {e}", backend.kind.display_name()))?;
        let pool = upstream::Pool::new(route.clone());
        pool.refill();
        let handler = match backend.kind {
            EngineKind::Wslc => Handler::Wslc,
            EngineKind::Docker if backend.in_wsl() => Handler::DockerInWsl,
            _ => Handler::Pass,
        };
        let target = Arc::new(Target {
            kind: backend.kind,
            generation,
            handler,
            cli: Arc::new(backend),
            connect: pool.clone(),
            session: wslc::Session::default(),
            route: route.describe(),
        });
        Ok((target, Some(pool)))
    }
}

fn start(app: &AppHandle) {
    let api = app.state::<DockerApi>();
    let cancel = CancellationToken::new();
    {
        let mut inner = api.inner.lock_safe();
        if inner.listener.is_some() {
            return;
        }
        inner.listener = Some(cancel.clone());
    }
    let own = own_address();
    tauri::async_runtime::spawn(listen(app.clone(), own, false, cancel.clone()));
    #[cfg(windows)]
    {
        let settings = *api.settings.lock_safe();
        let mut endpoint = Endpoint { address: DEFAULT_PIPE.into(), docker_host: docker_host(DEFAULT_PIPE), ..Default::default() };
        if !settings.claim_default {
            endpoint.state = EndpointState::Skipped;
            endpoint.reason = Some("Turned off in Settings.".into());
        } else if docker_desktop_installed() {
            endpoint.state = EndpointState::Skipped;
            endpoint.reason = Some("Docker Desktop is installed and serves this pipe when it runs.".into());
        }
        let skipped = endpoint.state == EndpointState::Skipped;
        api.inner.lock_safe().default = Some(endpoint);
        if !skipped {
            tauri::async_runtime::spawn(listen(app.clone(), DEFAULT_PIPE.into(), true, cancel));
        }
    }
    engine_changed(app);
}

fn stop(app: &AppHandle) {
    let api = app.state::<DockerApi>();
    let mut inner = api.inner.lock_safe();
    if let Some(cancel) = inner.listener.take() {
        cancel.cancel();
    }
    inner.own.state = EndpointState::Off;
    inner.own.reason = None;
    inner.default = None;
    if let Some(pool) = inner.pool.take() {
        pool.drain();
    }
    inner.target = None;
}

/// Called on exit: closes the pipes and the ready connections.
pub fn shut_down(app: &AppHandle) {
    if app.try_state::<DockerApi>().is_some() {
        stop(app);
    }
}

fn set_endpoint(app: &AppHandle, default: bool, state: EndpointState, reason: Option<String>) {
    let (level, message) = match state {
        EndpointState::Listening => (crate::telemetry::Level::Info, "Docker API listening"),
        EndpointState::Failed => (crate::telemetry::Level::Warn, "Docker API stopped listening"),
        _ => (crate::telemetry::Level::Info, "Docker API endpoint changed"),
    };
    let attributes = [
        ("endpoint", if default { "default" } else { "quayside" }.to_string()),
        ("state", format!("{state:?}").to_lowercase()),
        ("reason", reason.clone().unwrap_or_default()),
    ];
    crate::telemetry::event(level, "docker_api.endpoint", message, &attributes);
    let api = app.state::<DockerApi>();
    let mut inner = api.inner.lock_safe();
    let endpoint = if default { inner.default.as_mut() } else { Some(&mut inner.own) };
    if let Some(endpoint) = endpoint {
        endpoint.state = state;
        endpoint.reason = reason;
    }
    drop(inner);
    emit_status(app);
}

async fn listen(app: AppHandle, address: String, default: bool, cancel: CancellationToken) {
    // Message mode, as dockerd's pipe: clients such as the docker CLI end their input for `exec -i`
    // and `run -i` with a zero-byte message and read on, which a byte pipe can't carry.
    let mut listener = match pipe::Listener::bind_messages(&address).await {
        Ok(listener) => listener,
        Err(e) => {
            // The default pipe being someone else's is normal: Docker Desktop or Podman serve it.
            let (state, reason) = if default {
                (EndpointState::Taken, "Another program (Docker Desktop or Podman) already serves this pipe, so Quayside leaves it alone.".to_string())
            } else {
                crate::telemetry::warn("Docker API · listen", &address, &e.to_string());
                (EndpointState::Failed, format!("Quayside couldn't open {address}: {e}"))
            };
            set_endpoint(&app, default, state, Some(reason));
            return;
        }
    };
    if cancel.is_cancelled() {
        return;
    }
    set_endpoint(&app, default, EndpointState::Listening, None);
    loop {
        let stream = tokio::select! {
            _ = cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok(Some(stream)) => stream,
                Ok(None) => continue,
                Err(e) => {
                    crate::telemetry::warn("Docker API · listen", &address, &e.to_string());
                    set_endpoint(&app, default, EndpointState::Failed, Some(format!("{address} stopped accepting connections: {e}")));
                    return;
                }
            },
        };
        let app = app.clone();
        let cancel = cancel.clone();
        tauri::async_runtime::spawn(async move {
            let api = app.state::<DockerApi>();
            api.connections.fetch_add(1, Ordering::Relaxed);
            let target = target(&app).await;
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = proxy::serve_client(stream, target) => {}
            }
            api.connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

/// Records a request in Diagnostics.
pub(crate) fn record(scope: &crate::telemetry::Scope, method: &Method, path: &str, status: StatusCode) {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let api_path = proxy::api_path(path);
    // Clients poll these constantly (Compose checks health every second); they'd bury the rest of
    // the call log and a collector's traces, so they only count toward the OpenTelemetry metrics.
    let poll = api_path == "/_ping" || (api_path.ends_with("/json") && status.is_success() && *method == Method::GET);
    use crate::telemetry::{Call, CallKind, Outcome};
    let outcome = if status.is_success() || status.is_informational() || status == StatusCode::NOT_MODIFIED {
        Outcome::Ok
    } else if status.is_client_error() {
        Outcome::Rejected
    } else {
        Outcome::Error
    };
    let call = Call {
        id: 0,
        at: scope.started.0,
        kind: CallKind::DockerApi,
        operation: format!("Docker API · {}", proxy::operation(method, path)),
        detail: format!("{method} {api_path}"),
        duration_ms: scope.started.1.elapsed().as_millis() as u64,
        outcome,
        status: Some(status.as_u16().to_string()),
        error: None,
        output: None,
        trace: Some(scope.ids()),
    };
    if poll {
        crate::otel::count(&call);
    } else {
        crate::telemetry::record(call);
    }
}

// ───────────── Docker context ─────────────

pub(crate) fn docker_config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DOCKER_CONFIG").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".docker"))
}

/// Where Docker keeps a context's metadata: `contexts/meta/<sha256 of the name>/meta.json`.
pub fn context_meta_path(config: &std::path::Path, name: &str) -> PathBuf {
    let digest: String = Sha256::digest(name.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    config.join("contexts").join("meta").join(digest).join("meta.json")
}

pub fn context_meta(name: &str, host: &str) -> Value {
    json!({
        "Name": name,
        "Metadata": { "Description": "Quayside: the engine selected in Quayside" },
        "Endpoints": { "docker": { "Host": host, "SkipTLSVerify": false } }
    })
}

fn context_status() -> ContextStatus {
    let config = docker_config_dir();
    let exists = config.as_ref().is_some_and(|c| context_meta_path(c, CONTEXT_NAME).exists());
    let current = std::env::var("DOCKER_CONTEXT").ok().filter(|c| !c.is_empty()).map(|c| c == CONTEXT_NAME).unwrap_or_else(|| {
        config
            .as_ref()
            .and_then(|c| std::fs::read_to_string(c.join("config.json")).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|v| v.get("currentContext").and_then(Value::as_str) == Some(CONTEXT_NAME))
    });
    ContextStatus { name: CONTEXT_NAME, exists, current, config_dir: config.map(|c| c.display().to_string()) }
}

/// Sets `currentContext` in Docker's `config.json`, keeping everything else in it.
pub fn with_current_context(config: Option<Value>, name: Option<&str>) -> Value {
    let mut config = match config {
        Some(Value::Object(map)) => Value::Object(map),
        _ => json!({}),
    };
    let map = config.as_object_mut().expect("an object");
    match name {
        Some(name) => {
            map.insert("currentContext".into(), Value::String(name.to_string()));
        }
        None => {
            map.remove("currentContext");
        }
    }
    config
}

fn write_context(current: Option<bool>) -> EngineResult<()> {
    let config = docker_config_dir().ok_or_else(|| EngineError::Io("Quayside couldn't find your home folder.".into()))?;
    let io_error = |e: io::Error| EngineError::Io(format!("Couldn't write Docker's settings in {}: {e}", config.display()));
    let meta = context_meta_path(&config, CONTEXT_NAME);
    persist::write_json(&meta, &context_meta(CONTEXT_NAME, &docker_host(&own_address()))).map_err(io_error)?;
    let Some(current) = current else { return Ok(()) };
    let file = config.join("config.json");
    let existing = match std::fs::read_to_string(&file) {
        Ok(text) => Some(serde_json::from_str::<Value>(&text).map_err(|e| EngineError::Io(format!("{} isn't valid JSON, so Quayside left it alone: {e}", file.display())))?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_error(e)),
    };
    let is_ours = existing.as_ref().and_then(|v| v.get("currentContext")).and_then(Value::as_str) == Some(CONTEXT_NAME);
    if !current && !is_ours {
        return Ok(());
    }
    let next = with_current_context(existing, current.then_some(CONTEXT_NAME));
    persist::write_json(&file, &next).map_err(io_error)
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub fn docker_api_status(api: tauri::State<'_, DockerApi>) -> Status {
    api.status()
}

/// Turns the endpoint, or just the default pipe, on or off, and remembers the choice.
#[crate::telemetry::command]
pub async fn docker_api_set(app: AppHandle, enabled: bool, claim_default: bool) -> EngineResult<Status> {
    let api = app.state::<DockerApi>();
    let settings = Settings { enabled, claim_default };
    persist::write_json(&api.settings_path, &settings).map_err(|e| EngineError::Io(format!("Couldn't save the Docker API setting: {e}")))?;
    *api.settings.lock_safe() = settings;
    // Restart so the default pipe is taken or released as asked.
    stop(&app);
    if enabled {
        // A pipe that was just closed can take a moment to go.
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        start(&app);
    }
    emit_status(&app);
    Ok(api.status())
}

/// Creates (or updates) the `quayside` Docker context, and makes it current or stops it being so.
#[crate::telemetry::command]
pub fn docker_context_set(app: AppHandle, current: Option<bool>) -> EngineResult<Status> {
    write_context(current)?;
    emit_status(&app);
    Ok(app.state::<DockerApi>().status())
}

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
pub(crate) mod live;
#[cfg(test)]
mod testcontainers;
