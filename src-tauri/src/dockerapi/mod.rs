//! Quayside's Docker Engine API endpoint (docs/docker-api.md).
//!
//! Docker clients (the `docker` CLI, Compose, Testcontainers, VS Code, Aspire) talk to Quayside's
//! pipe, `\\.\pipe\quayside-docker` (a `0600` socket on macOS and Linux), and to Windows' default
//! `\\.\pipe\docker_engine` too when nothing else holds it. Each connection reaches the daemon of
//! the engine selected in Quayside at that moment; see `upstream` for how, and `wslc` for what
//! WSL Containers needs changed on the way. Both pipes are open only to the signed-in user, and
//! the setting to turn the endpoint off is in Settings > Docker API. Pipe names are shared by every
//! account on a Windows computer, so when one is taken Quayside says who holds it (`holder`), and
//! serves its own endpoint under a name nobody else can guess while `\\.\pipe\quayside-docker` is
//! someone else's.

pub(crate) mod address;
pub(crate) mod apple;
mod distro;
pub(crate) mod holder;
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

    /// A client's request may have changed the engine, so a container list from before it is too
    /// old to share (`engine::shared`).
    fn changed(&self) {}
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

    fn changed(&self) {
        crate::engine::shared::changed(self);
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
    /// Another program serves it; `holder` says which, when Windows does.
    Taken,
    /// Left alone on purpose; the reason says why. Only Windows has a default pipe to leave alone.
    #[cfg_attr(not(windows), allow(dead_code))]
    Skipped,
    Failed,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    address: String,
    /// The `DOCKER_HOST` value for it.
    docker_host: String,
    state: EndpointState,
    reason: Option<String>,
    /// Who holds the pipe: the default pipe's while it's taken, or `\\.\pipe\quayside-docker`'s
    /// while Quayside serves its own endpoint on the fallback.
    holder: Option<holder::Holder>,
    /// What Settings warns, when that holder is another account or a sandboxed program.
    warning: Option<String>,
    /// The holder's process, for the insight's evidence.
    #[serde(skip)]
    holder_pid: Option<u32>,
}

impl Endpoint {
    fn at(address: &str) -> Endpoint {
        Endpoint { address: address.to_string(), docker_host: docker_host(address), ..Default::default() }
    }

    /// Quayside's own endpoint listening at `address`: its pipe, or the fallback while `taken`
    /// holds that.
    fn own(address: &str, taken: Option<&holder::Found>) -> Endpoint {
        let mut endpoint = Endpoint { state: EndpointState::Listening, ..Endpoint::at(address) };
        if let Some(found) = taken {
            let primary = own_address();
            endpoint.reason = Some(holder::fallback_reason(&primary, &found.holder));
            endpoint.warning = holder::warning(&primary, &found.holder, true);
            endpoint.holder = Some(found.holder.clone());
            endpoint.holder_pid = found.pid;
        }
        endpoint
    }

    /// A pipe someone else holds, left alone.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn taken(address: &str, found: &holder::Found) -> Endpoint {
        Endpoint {
            state: EndpointState::Taken,
            reason: Some(holder::taken_reason(&found.holder)),
            warning: holder::warning(address, &found.holder, false),
            holder: Some(found.holder.clone()),
            holder_pid: found.pid,
            ..Endpoint::at(address)
        }
    }

    fn failed(address: &str, reason: String) -> Endpoint {
        Endpoint { state: EndpointState::Failed, reason: Some(reason), ..Endpoint::at(address) }
    }

    /// The pipe someone else holds, for the insight: the default pipe while it's taken, or
    /// Quayside's own name while it serves on the fallback.
    fn taken_pipe(&self, which: Which) -> Option<holder::TakenPipe> {
        let holder = self.holder.clone()?;
        let own = which == Which::Own;
        let (address, instead) = match which {
            Which::Own if self.state == EndpointState::Listening => (own_address(), Some(self.address.clone())),
            _ => (self.address.clone(), None),
        };
        Some(holder::TakenPipe { address, own, holder, pid: self.holder_pid, instead })
    }
}

/// Quayside's own endpoint, or Windows' default pipe.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Which {
    Own,
    #[cfg_attr(not(windows), allow(dead_code))]
    Default,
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
    /// Quayside's data folder, where the fallback pipe's name is kept.
    #[cfg_attr(not(windows), allow(dead_code))]
    data_dir: PathBuf,
    settings: Mutex<Settings>,
    inner: Mutex<Inner>,
    connections: AtomicU64,
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// Pipes someone else holds, for the insights, which run without the app's state.
static TAKEN: Mutex<Vec<holder::TakenPipe>> = Mutex::new(Vec::new());

/// Pipes Docker clients use that someone else holds right now.
pub(crate) fn taken() -> Vec<holder::TakenPipe> {
    TAKEN.lock_safe().clone()
}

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

/// The `DOCKER_HOST` value for a pipe or socket Quayside serves, as the docker CLI reads it.
pub fn docker_host(address: &str) -> String {
    if cfg!(windows) { address::host_for_path(address) } else { format!("unix://{address}") }
}

/// Where Quayside's own Docker clients that start apart from the app (the WSL bridge) look for it:
/// the fallback first when Quayside ever needed one, then `own_address`.
pub fn own_pipes() -> Vec<String> {
    holder::candidates(&own_address(), crate::home::dir().as_deref())
}

#[cfg(windows)]
const DEFAULT_PIPE: &str = r"\\.\pipe\docker_engine";

/// How often Quayside tries a pipe again while someone else holds it: its own pipe while it serves
/// on the fallback, and the default pipe while another account or a sandboxed program has it.
#[cfg(windows)]
const RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// Docker Desktop serves the default pipe itself when it runs, so Quayside leaves it alone where
/// Docker Desktop is installed rather than racing it.
#[cfg(windows)]
fn docker_desktop_installed() -> bool {
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    program_files.join(r"Docker\Docker\Docker Desktop.exe").exists()
}

impl DockerApi {
    /// Where Quayside's own endpoint is listening: `\\.\pipe\quayside-docker`, or the fallback while
    /// another program holds that. Docker clients Quayside starts, and the `quayside` context, use it.
    pub fn served(&self) -> Option<String> {
        let inner = self.inner.lock_safe();
        (inner.own.state == EndpointState::Listening).then(|| inner.own.address.clone())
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
    let own = Endpoint::at(&own_address());
    app.manage(DockerApi {
        settings_path,
        data_dir: config_dir,
        settings: Mutex::new(settings),
        inner: Mutex::new(Inner { own, ..Default::default() }),
        connections: AtomicU64::new(0),
    });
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

/// Called when the selected engine changes: the next connection reaches the new engine. Its
/// connections open when a client first connects (`upstream::Pool`).
pub fn engine_changed(app: &AppHandle) {
    let Some(api) = app.try_state::<DockerApi>() else { return };
    // A resting engine gets its connections when a client wakes it, not now, which would wake it.
    if !api.settings.lock_safe().enabled || crate::saver::resting_now() {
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
    /// The target for an engine. Apple's containers have no daemon to connect to.
    pub async fn new(backend: Backend, generation: u64) -> Result<(Arc<Target>, Option<Arc<upstream::Pool>>), String> {
        if backend.kind == EngineKind::Apple {
            let exe = crate::engine::apple::cli().ok_or("Apple's container CLI isn't installed. Get it from https://github.com/apple/container/releases.")?;
            return Ok((Target::apple(exe, generation), None));
        }
        let route = upstream::route_for(&backend).await.map_err(|e| format!("Quayside can't reach {}'s API: {e}", backend.kind.display_name()))?;
        let pool = upstream::Pool::new(route.clone());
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
    tauri::async_runtime::spawn(listen(app.clone(), Which::Own, cancel.clone()));
    #[cfg(windows)]
    {
        let settings = *api.settings.lock_safe();
        let mut endpoint = Endpoint::at(DEFAULT_PIPE);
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
            tauri::async_runtime::spawn(listen(app.clone(), Which::Default, cancel));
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
    // The fallback, and what Quayside knew of who holds the pipes, go with the listeners.
    inner.own = Endpoint::at(&own_address());
    inner.default = None;
    if let Some(pool) = inner.pool.take() {
        pool.drain();
    }
    inner.target = None;
    TAKEN.lock_safe().clear();
}

/// Called on exit: closes the pipes and the ready connections.
pub fn shut_down(app: &AppHandle) {
    if app.try_state::<DockerApi>().is_some() {
        stop(app);
    }
}

/// While the engine rests, keeps no connections to it ready, since each would hold it up; once
/// it's awake, readies them again if a client has connected (`upstream::Pool::rest`).
pub(crate) fn rest_connections(app: &AppHandle, resting: bool) {
    let Some(api) = app.try_state::<DockerApi>() else { return };
    let pool = api.inner.lock_safe().pool.clone();
    if let Some(pool) = pool {
        pool.rest(resting);
    }
}

/// Changes an endpoint to what `change` makes of it (`None` leaves it), and says so in the log, to
/// the window and to the insights. Nothing changes once `cancel` stopped the listeners making it.
fn set_endpoint(app: &AppHandle, which: Which, cancel: &CancellationToken, change: impl FnOnce(&Endpoint) -> Option<Endpoint>) {
    let api = app.state::<DockerApi>();
    let mut inner = api.inner.lock_safe();
    // `stop` cancels under this lock, so a change from listeners it stopped can't land after it.
    if cancel.is_cancelled() {
        return;
    }
    let slot = match which {
        Which::Own => &mut inner.own,
        Which::Default => match inner.default.as_mut() {
            Some(default) => default,
            None => return,
        },
    };
    let Some(next) = change(slot).filter(|next| next != slot) else { return };
    *slot = next.clone();
    *TAKEN.lock_safe() = [inner.own.taken_pipe(Which::Own), inner.default.as_ref().and_then(|d| d.taken_pipe(Which::Default))].into_iter().flatten().collect();
    drop(inner);
    let (level, message) = match next.state {
        EndpointState::Listening => (crate::telemetry::Level::Info, "Docker API listening"),
        EndpointState::Failed => (crate::telemetry::Level::Warn, "Docker API stopped listening"),
        _ => (crate::telemetry::Level::Info, "Docker API endpoint changed"),
    };
    let holder = next.holder.as_ref().and_then(|h| serde_json::to_value(h).ok()).and_then(|v| v.get("kind").and_then(Value::as_str).map(str::to_string));
    let mut attributes = vec![
        ("endpoint", if which == Which::Own { "quayside" } else { "default" }.to_string()),
        ("state", format!("{:?}", next.state).to_lowercase()),
        ("holder", holder.unwrap_or_default()),
        ("fallback", (which == Which::Own && next.address != own_address()).to_string()),
    ];
    // A holder's reason can name an account or a program, and the fallback's address is meant to
    // stay unknown; the holder's kind says enough.
    if next.holder.is_none() {
        attributes.push(("reason", next.reason.clone().unwrap_or_default()));
    }
    crate::telemetry::event(level, "docker_api.endpoint", message, &attributes);
    emit_status(app);
}

async fn listen(app: AppHandle, which: Which, cancel: CancellationToken) {
    let opened = match which {
        Which::Own => open_own(&app, &cancel).await,
        #[cfg(windows)]
        Which::Default => open_default(&app, &cancel).await.map(|listener| {
            set_endpoint(&app, Which::Default, &cancel, |_| Some(Endpoint { state: EndpointState::Listening, ..Endpoint::at(DEFAULT_PIPE) }));
            (listener, DEFAULT_PIPE.to_string())
        }),
        #[cfg(not(windows))]
        Which::Default => None,
    };
    if let Some((listener, address)) = opened {
        serve(app, listener, address, which, cancel).await;
    }
}

/// Opens Quayside's own endpoint where nothing else can stand in for it.
#[cfg(unix)]
async fn open_own(app: &AppHandle, cancel: &CancellationToken) -> Option<(pipe::Listener, String)> {
    let address = own_address();
    match pipe::Listener::bind_messages(&address).await {
        Ok(listener) => {
            set_endpoint(app, Which::Own, cancel, |_| Some(Endpoint::own(&address, None)));
            Some((listener, address))
        }
        Err(e) => {
            crate::telemetry::warn("Docker API · listen", &address, &e.to_string());
            set_endpoint(app, Which::Own, cancel, |_| Some(Endpoint::failed(&address, format!("Quayside couldn't open {address}: {e}"))));
            None
        }
    }
}

/// Opens Quayside's own endpoint: its pipe, or the fallback while something other than this user's
/// Quayside holds that. Existing `quayside` contexts follow, and the pipe is tried again now and
/// then while Quayside is on the fallback.
#[cfg(windows)]
async fn open_own(app: &AppHandle, cancel: &CancellationToken) -> Option<(pipe::Listener, String)> {
    let primary = own_address();
    let me = match holder::Me::current() {
        Ok(me) => Arc::new(me),
        Err(e) => {
            set_endpoint(app, Which::Own, cancel, |_| Some(Endpoint::failed(&primary, format!("Quayside couldn't read which account it runs as: {e}"))));
            return None;
        }
    };
    let data_dir = app.state::<DockerApi>().data_dir.clone();
    match bind_own(&primary, &data_dir, Arc::new(holder::Windows), me.clone()).await {
        Own::Listening { listener, address, taken } => {
            set_endpoint(app, Which::Own, cancel, |_| Some(Endpoint::own(&address, taken.as_ref())));
            // A context follows Quayside to the fallback, and back from one an earlier start needed.
            if taken.is_some() || holder::saved_suffix(&data_dir).is_some() {
                follow_context(app, &address);
            }
            if taken.is_some() {
                tauri::async_runtime::spawn(reclaim(app.clone(), me, cancel.clone()));
            }
            Some((listener, address))
        }
        Own::Left(found) => {
            set_endpoint(app, Which::Own, cancel, |_| Some(Endpoint::taken(&primary, &found)));
            None
        }
        Own::Failed(endpoint) => {
            crate::telemetry::warn("Docker API · listen", &primary, "Quayside couldn't open its Docker API pipe.");
            set_endpoint(app, Which::Own, cancel, |_| Some(endpoint));
            None
        }
    }
}

/// Quayside's own endpoint, bound.
#[cfg(windows)]
pub(crate) enum Own {
    Listening {
        listener: pipe::Listener,
        address: String,
        taken: Option<holder::Found>,
    },
    /// Another copy of Quayside running as you serves the pipe.
    Left(holder::Found),
    Failed(Endpoint),
}

/// Binds `primary`, or the fallback when something other than this user's Quayside holds it.
/// `lookup` is Windows in the app and a stand-in in tests.
#[cfg(windows)]
pub(crate) async fn bind_own(primary: &str, data_dir: &Path, lookup: Arc<dyn holder::Lookup>, me: Arc<holder::Me>) -> Own {
    match claim(primary, lookup, me).await {
        Claimed::Bound(listener) => Own::Listening { listener, address: primary.to_string(), taken: None },
        Claimed::Held(found) if found.holder == holder::Holder::Quayside => Own::Left(found),
        Claimed::Held(found) => match bind_fallback(primary, data_dir).await {
            Ok((listener, address)) => Own::Listening { listener, address, taken: Some(found) },
            Err(e) => Own::Failed(Endpoint {
                holder: Some(found.holder.clone()),
                holder_pid: found.pid,
                ..Endpoint::failed(primary, format!("{} holds {primary}, and Quayside couldn't open a pipe of its own instead: {e}", found.holder.who()))
            }),
        },
        Claimed::Failed(reason) => Own::Failed(Endpoint::failed(primary, reason)),
    }
}

/// A pipe name, bound or found to be someone else's.
#[cfg(windows)]
enum Claimed {
    Bound(pipe::Listener),
    Held(holder::Found),
    Failed(String),
}

/// Binds `name`, or says who else holds it. Only a pipe nobody else holds, such as this process's
/// own from a moment ago that's still closing, is waited for; a holder is named at once.
#[cfg(windows)]
async fn claim(name: &str, lookup: Arc<dyn holder::Lookup>, me: Arc<holder::Me>) -> Claimed {
    let mut error = String::new();
    for _ in 0..10 {
        // Message mode, as dockerd's pipe: clients such as the docker CLI end their input for
        // `exec -i` and `run -i` with a zero-byte message and read on, which a byte pipe can't carry.
        match pipe::Listener::try_bind_messages(name).await {
            Ok(listener) => return Claimed::Bound(listener),
            Err(e) => error = e.to_string(),
        }
        match identify(lookup.clone(), me.clone(), name).await {
            Some(found) => return Claimed::Held(found),
            None => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
    Claimed::Failed(format!("Quayside couldn't open {name}: {error}"))
}

/// The fallback: the name saved before, so `DOCKER_HOST` values and contexts stay right across
/// restarts, or a new one if that's taken too.
#[cfg(windows)]
async fn bind_fallback(primary: &str, data_dir: &Path) -> io::Result<(pipe::Listener, String)> {
    if let Some(suffix) = holder::saved_suffix(data_dir) {
        let address = holder::fallback_address(primary, &suffix);
        if let Ok(listener) = pipe::Listener::bind_messages(&address).await {
            return Ok((listener, address));
        }
        // Only something that read Quayside's data folder knows that name: make another.
    }
    let suffix = holder::new_suffix()?;
    let address = holder::fallback_address(primary, &suffix);
    let listener = pipe::Listener::bind_messages(&address).await?;
    // Saved once Quayside holds it, so the file never names a pipe anything could take first.
    if let Err(e) = holder::save_suffix(data_dir, &suffix) {
        crate::telemetry::warn("Docker API · fallback", primary, &format!("Couldn't save the fallback pipe's name: {e}"));
    }
    Ok((listener, address))
}

/// Who holds `name`, read off the async runtime: naming a domain account can wait on the network.
#[cfg(windows)]
async fn identify(lookup: Arc<dyn holder::Lookup>, me: Arc<holder::Me>, name: &str) -> Option<holder::Found> {
    let name = name.to_string();
    tokio::task::spawn_blocking(move || holder::identify(lookup.as_ref(), &me, &name)).await.ok().flatten()
}

/// While Quayside serves on the fallback, tries its own pipe again every so often and serves it
/// too once it's free, with the `quayside` context back on it. Clients on the fallback carry on.
#[cfg(windows)]
async fn reclaim(app: AppHandle, me: Arc<holder::Me>, cancel: CancellationToken) {
    let primary = own_address();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(RECHECK) => {}
        }
        let fallback = app.state::<DockerApi>().inner.lock_safe().own.address.clone();
        match claim(&primary, Arc::new(holder::Windows), me.clone()).await {
            Claimed::Bound(listener) => {
                set_endpoint(&app, Which::Own, &cancel, |current| (current.address == fallback).then(|| Endpoint::own(&primary, None)));
                follow_context(&app, &primary);
                serve(app, listener, primary, Which::Own, cancel).await;
                return;
            }
            // Still someone else's: say whose, should that have changed.
            Claimed::Held(found) => set_endpoint(&app, Which::Own, &cancel, |current| {
                (current.address == fallback && current.state == EndpointState::Listening).then(|| Endpoint::own(&fallback, Some(&found)))
            }),
            Claimed::Failed(_) => {}
        }
    }
}

/// Opens Windows' default pipe unless someone else holds it, and says who does. Docker Desktop,
/// Podman and the like keep it; another account or a sandboxed program is warned about, and the
/// pipe is tried again now and then so Quayside takes it once it's free.
#[cfg(windows)]
async fn open_default(app: &AppHandle, cancel: &CancellationToken) -> Option<pipe::Listener> {
    let me = match holder::Me::current() {
        Ok(me) => Arc::new(me),
        Err(e) => {
            set_endpoint(app, Which::Default, cancel, |_| {
                Some(Endpoint::failed(DEFAULT_PIPE, format!("Quayside couldn't read which account it runs as: {e}")))
            });
            return None;
        }
    };
    loop {
        match claim(DEFAULT_PIPE, Arc::new(holder::Windows), me.clone()).await {
            Claimed::Bound(listener) => return Some(listener),
            Claimed::Failed(reason) => {
                set_endpoint(app, Which::Default, cancel, |_| Some(Endpoint::failed(DEFAULT_PIPE, reason)));
                return None;
            }
            Claimed::Held(found) => {
                let untrusted = found.holder.untrusted();
                set_endpoint(app, Which::Default, cancel, |_| Some(Endpoint::taken(DEFAULT_PIPE, &found)));
                if !untrusted {
                    return None;
                }
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => return None,
            _ = tokio::time::sleep(RECHECK) => {}
        }
    }
}

/// Points the `quayside` context at `address` when it names another of Quayside's own addresses,
/// so it follows Quayside to the fallback and back.
#[cfg_attr(not(windows), allow(dead_code))]
fn follow_context(app: &AppHandle, address: &str) {
    let Some(config) = docker_config_dir() else { return };
    let meta = context_meta_path(&config, CONTEXT_NAME);
    match holder::follow_context(&meta, &docker_host(address), &docker_host(&own_address())) {
        Ok(true) => {
            crate::telemetry::event(crate::telemetry::Level::Info, "docker_api.context", "The quayside context follows Quayside's Docker API pipe.", &[]);
            emit_status(app);
        }
        Ok(false) => {}
        Err(e) => crate::telemetry::warn("Docker API · context", CONTEXT_NAME, &e.to_string()),
    }
}

/// Accepts Docker clients on one pipe until the endpoint stops.
async fn serve(app: AppHandle, mut listener: pipe::Listener, address: String, which: Which, cancel: CancellationToken) {
    loop {
        let stream = tokio::select! {
            _ = cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok(Some(stream)) => stream,
                Ok(None) => continue,
                Err(e) => {
                    // The fallback's name stays out of the log.
                    let logged = if which == Which::Own { own_address() } else { address.clone() };
                    crate::telemetry::warn("Docker API · listen", &logged, &e.to_string());
                    let reason = format!("{address} stopped accepting connections: {e}");
                    set_endpoint(&app, which, &cancel, |current| {
                        (current.address == address).then(|| Endpoint { state: EndpointState::Failed, reason: Some(reason), ..current.clone() })
                    });
                    return;
                }
            },
        };
        let app = app.clone();
        let cancel = cancel.clone();
        // A client reaching a resting engine waits here while it wakes, named by its program.
        let client = crate::saver::resting_now().then(|| crate::saver::client_of(&stream)).flatten();
        // Which process connected, so a test session ends when its process does (the Tests page).
        let pid = crate::testsessions::peer_pid(&stream);
        tauri::async_runtime::spawn(async move {
            let api = app.state::<DockerApi>();
            api.connections.fetch_add(1, Ordering::Relaxed);
            let target = match crate::saver::wake_for(crate::saver::Waker::Client(client), crate::saver::CLIENT_WAIT).await {
                Ok(()) => target(&app).await,
                Err(why) => Err(why),
            };
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = proxy::serve_client_from(stream, target, pid) => {}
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
        background: false,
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

/// Writes the `quayside` context's address, the one Quayside is serving on (`served`), and makes it
/// current or stops it being so. Without an address Quayside holds, it can only stop being current.
fn write_context(current: Option<bool>, served: Option<&str>) -> EngineResult<()> {
    let config = docker_config_dir().ok_or_else(|| EngineError::Io("Quayside couldn't find your home folder.".into()))?;
    let io_error = |e: io::Error| EngineError::Io(format!("Couldn't write Docker's settings in {}: {e}", config.display()));
    match served {
        Some(address) => {
            let meta = context_meta_path(&config, CONTEXT_NAME);
            persist::write_json(&meta, &context_meta(CONTEXT_NAME, &docker_host(address))).map_err(io_error)?;
        }
        None if current == Some(false) => {}
        None => return Err(EngineError::Unsupported("Quayside's Docker API isn't listening, so it left the quayside context alone.".into())),
    }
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
    let api = app.state::<DockerApi>();
    write_context(current, api.served().as_deref())?;
    emit_status(&app);
    Ok(api.status())
}

#[cfg(test)]
mod clients;
#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
pub(crate) mod live;
#[cfg(test)]
mod testcontainers;
