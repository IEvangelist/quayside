//! Quayside as an MCP server (docs/ai.md). Agents run `quayside mcp`, which relays MCP over stdio
//! to the running app through a per-user pipe; the app serves each connection with the same
//! backend functions as its own commands. It's off until the user turns it on on the AI page, and
//! every action waits for the user to allow it in a Quayside dialog.

pub(crate) mod agents;
mod apps;
pub(crate) mod confirm;
pub(crate) mod events;
pub(crate) mod files;
pub(crate) mod pipe;
pub(crate) mod policy;
mod prompts;
pub(crate) mod redact;
pub(crate) mod relay;
pub(crate) mod server;
pub(crate) mod skill;
pub(crate) mod tools;
pub(crate) mod undo;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use rmcp::ServiceExt;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use self::{
    confirm::{Decision, MoreTimeError, Prompt, RespondError},
    tools::{AppStage, JobEvent},
};
use crate::{
    apps::AppOp,
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    persist,
    state::AppState,
};

pub use relay::{requested, run as relay};

pub const EVENT_STATUS: &str = "mcp://status";
pub const EVENT_CONFIRM: &str = "mcp://confirm";
pub const EVENT_CONFIRM_CLOSED: &str = "mcp://confirm-closed";
pub const EVENT_JOB: &str = "mcp://job";
/// An agent asked Quayside's window to show a page.
pub const EVENT_SHOW: &str = "mcp://show";

/// A connection that hasn't finished its MCP handshake by then is dropped.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// The most of a connection's first line read to look for a sandbox hand-off.
const MAX_FIRST_LINE: u64 = 1 << 20;

/// Answers every request on a connection whose sandbox key opens nothing, then closes it.
async fn refuse_connection<R: tokio::io::AsyncBufRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(read: R, write: &mut W, message: &str) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    crate::telemetry::warn("MCP · connect", "sandbox", message);
    let mut lines = read.lines();
    while let Ok(Ok(Some(line))) = tokio::time::timeout(HANDSHAKE_TIMEOUT, lines.next_line()).await {
        if let Some(reply) = relay::refusal(&line, message)
            && (write.write_all(format!("{reply}\n").as_bytes()).await.is_err() || write.flush().await.is_err())
        {
            break;
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    enabled: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Client {
    id: u64,
    name: String,
    connected_ms: u64,
}

#[derive(Default)]
struct Inner {
    /// The running listener, by generation, so a stopped one finishing late can't clear a newer one.
    listener: Option<(u64, CancellationToken)>,
    listening: bool,
    error: Option<String>,
    clients: BTreeMap<u64, Client>,
}

/// The MCP server's state in the app.
pub struct Mcp {
    settings: PathBuf,
    enabled: AtomicBool,
    /// Where the saved trust policies live, and the policies.
    policies_file: PathBuf,
    policies: Mutex<policy::Policies>,
    inner: Mutex<Inner>,
    book: confirm::Book,
    next_session: AtomicU64,
    next_listener: AtomicU64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    name: &'static str,
    title: &'static str,
    /// read, change (asks; can be allowed for the session) or destroy (always asks).
    effect: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    listening: bool,
    error: Option<String>,
    clients: Vec<Client>,
    /// The program agents run, with `mcp` as its argument.
    command: Option<String>,
    /// The pipe (or socket) the app listens on.
    address: Option<String>,
    tools: Vec<ToolInfo>,
    /// Where an organization's policy turns the server on or off, which the user then can't change.
    managed: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// The program an agent runs as `<program> mcp`. Inside a Flatpak, Quayside's own path exists
/// only in the sandbox, so it's the command Flatpak exports to start the app from the host. The
/// Store's package has the version in its path, so it's the execution alias, which updates keep.
pub(crate) fn own_command() -> Option<String> {
    crate::flatpak::launcher().or_else(crate::msix::alias).or_else(|| std::env::current_exe().ok()).map(|p| p.display().to_string())
}

impl Mcp {
    /// Agents connected right now, for the metrics.
    pub(crate) fn agent_count(&self) -> usize {
        self.inner.lock_safe().clients.len()
    }

    fn status(&self) -> Status {
        let inner = self.inner.lock_safe();
        Status {
            enabled: self.enabled.load(Ordering::SeqCst),
            listening: inner.listening,
            error: inner.error.clone(),
            clients: inner.clients.values().cloned().collect(),
            command: own_command(),
            address: pipe::address().ok(),
            tools: tools::SPECS
                .iter()
                .filter(|s| tools::open(s.name))
                .map(|s| ToolInfo {
                    name: s.name,
                    title: s.title,
                    effect: match s.effect {
                        tools::Effect::Read => "read",
                        tools::Effect::Change => "change",
                        tools::Effect::Destroy => "destroy",
                    },
                })
                .collect(),
            managed: managed_enabled().map(|(_, source)| source),
        }
    }
}

/// Whether an organization's policy turns the server on or off, and where it says so.
fn managed_enabled() -> Option<(bool, String)> {
    crate::policy::current().boolean("mcp.enabled").map(|(on, source)| (on, source.to_string()))
}

fn emit_status(app: &AppHandle) {
    let _ = app.emit(EVENT_STATUS, ());
}

/// Loads the saved choice and starts listening if the user turned the server on, or the
/// organization's policy did.
pub fn setup(app: &AppHandle, config_dir: PathBuf) {
    let settings = config_dir.join("mcp.json");
    let saved = persist::load_json::<Settings>(&settings).is_some_and(|s| s.enabled);
    let enabled = managed_enabled().map_or(saved, |(on, _)| on);
    let policies_file = config_dir.join("mcp-policies.json");
    let policies = Mutex::new(persist::load_json::<policy::Policies>(&policies_file).unwrap_or_default());
    app.manage(Mcp {
        settings,
        enabled: AtomicBool::new(enabled),
        policies_file,
        policies,
        inner: Mutex::default(),
        book: confirm::Book::default(),
        next_session: AtomicU64::new(0),
        next_listener: AtomicU64::new(0),
    });
    if enabled {
        start(app);
    }
}

fn start(app: &AppHandle) {
    let mcp = app.state::<Mcp>();
    let cancel = CancellationToken::new();
    let generation = mcp.next_listener.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut inner = mcp.inner.lock_safe();
        if inner.listener.is_some() {
            return;
        }
        inner.listener = Some((generation, cancel.clone()));
        inner.error = None;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        listen(&app, generation, cancel).await;
        let mcp = app.state::<Mcp>();
        let mut inner = mcp.inner.lock_safe();
        match inner.listener {
            Some((current, _)) if current != generation => {}
            _ => {
                inner.listener = None;
                inner.listening = false;
            }
        }
        drop(inner);
        emit_status(&app);
    });
}

fn stop(app: &AppHandle) {
    let mcp = app.state::<Mcp>();
    if let Some((_, cancel)) = mcp.inner.lock_safe().listener.take() {
        cancel.cancel();
    }
}

async fn listen(app: &AppHandle, generation: u64, cancel: CancellationToken) {
    let mcp = app.state::<Mcp>();
    let mut listener = match pipe::Listener::bind().await {
        Ok(listener) => listener,
        Err(e) => {
            let message = format!("Quayside couldn't open its MCP pipe: {e}");
            crate::telemetry::warn("MCP · listen", pipe::address().unwrap_or_default(), &message);
            mcp.inner.lock_safe().error = Some(message);
            return;
        }
    };
    {
        let mut inner = mcp.inner.lock_safe();
        if inner.listener.as_ref().is_none_or(|(current, _)| *current != generation) {
            return;
        }
        inner.listening = true;
    }
    emit_status(app);
    let host: Arc<dyn tools::Host> = Arc::new(AppHost { app: app.clone() });
    loop {
        let stream = tokio::select! {
            _ = cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok(Some(stream)) => stream,
                Ok(None) => continue,
                Err(e) => {
                    let message = format!("Quayside's MCP pipe stopped accepting agents: {e}");
                    crate::telemetry::warn("MCP · listen", pipe::address().unwrap_or_default(), &message);
                    mcp.inner.lock_safe().error = Some(message);
                    break;
                }
            },
        };
        let session = mcp.next_session.fetch_add(1, Ordering::Relaxed) + 1;
        tauri::async_runtime::spawn(serve(app.clone(), host.clone(), stream, session, cancel.child_token()));
    }
}

/// Serves one agent until it disconnects or the server is turned off. A relay handed one sandbox
/// sends a line naming it and its key before any MCP; that connection gets that sandbox only. A
/// relay run with --all-tools sends a line asking for every tool instead.
async fn serve(app: AppHandle, host: Arc<dyn tools::Host>, stream: pipe::ServerStream, session: u64, cancel: CancellationToken) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let mcp = app.state::<Mcp>();
    let (read, mut write) = tokio::io::split(stream);
    let mut read = tokio::io::BufReader::new(read);
    let mut first = Vec::new();
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, (&mut read).take(MAX_FIRST_LINE).read_until(b'\n', &mut first)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return crate::telemetry::warn("MCP · connect", "handshake", &format!("An agent's connection failed: {e}")),
        Err(_) => return crate::telemetry::warn("MCP · connect", "handshake", "An agent connected but didn't start MCP within 30 seconds."),
    }
    let mut bound = None;
    if let Some((id, key)) = relay::read_handoff(&first) {
        match crate::sandbox::holder(&crate::sandbox::load(&host.data_dir()), &id, &key) {
            Ok(s) => bound = Some((tools::Bound { id, key }, s.name)),
            Err(e) => {
                refuse_connection(read, &mut write, &e.to_string()).await;
                return;
            }
        }
        first.clear();
    }
    let options = if bound.is_none() { relay::read_options(&first) } else { None };
    if options.is_some() {
        first.clear();
    }
    let options = options.unwrap_or_default();
    // The name stays empty until the agent's handshake says who it is.
    mcp.inner.lock_safe().clients.insert(session, Client { id: session, name: String::new(), connected_ms: now_ms() });
    emit_status(&app);
    let sandbox_name = bound.as_ref().map(|(_, name)| name.clone());
    let named = {
        let app = app.clone();
        Arc::new(move |id: u64, name: &str| {
            if let Some(client) = app.state::<Mcp>().inner.lock_safe().clients.get_mut(&id) {
                client.name = match &sandbox_name {
                    Some(sandbox) => format!("{name} (sandbox {sandbox})"),
                    None => name.to_string(),
                };
            }
            emit_status(&app);
        })
    };
    let handler = match bound {
        Some((bound, _)) => server::Session::bound_to(host, session, named, bound),
        None => {
            let session = server::Session::new(host, session, named).with_gateway(options.gateway);
            if options.all_tools { session.with_all_tools() } else { session }
        }
    };
    let reader = std::io::Cursor::new(first).chain(read);
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, handler.serve_with_ct((reader, write), cancel)).await {
        Ok(Ok(running)) => {
            let _ = running.waiting().await;
        }
        Ok(Err(e)) => crate::telemetry::warn("MCP · connect", "handshake", &format!("An agent's connection failed: {e}")),
        Err(_) => crate::telemetry::warn("MCP · connect", "handshake", "An agent connected but didn't start MCP within 30 seconds."),
    }
    mcp.inner.lock_safe().clients.remove(&session);
    for id in mcp.book.withdraw_session(session) {
        let _ = app.emit(EVENT_CONFIRM_CLOSED, id);
    }
    emit_status(&app);
}

/// Shows the window if it's hidden or minimized and flashes it in the taskbar. It never asks for focus,
/// and the dialog keeps Allow disabled for a moment, so typing meant for the editor can't answer it.
fn draw_attention(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_visible().unwrap_or(true) || window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.emit(crate::tray::EVENT_WINDOW, "shown");
        }
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
    }
}

/// The running app, for MCP connections and for Quayside's own assistant.
pub(crate) struct AppHost {
    app: AppHandle,
}

impl AppHost {
    pub(crate) fn new(app: AppHandle) -> Self {
        AppHost { app }
    }
}

impl tools::Host for AppHost {
    fn active(&self) -> Option<EngineKind> {
        self.app.state::<AppState>().active().map(|a| a.kind)
    }

    fn backend(&self) -> EngineResult<Backend> {
        let state = self.app.state::<AppState>();
        let kind = state.active().ok_or(EngineError::NoEngine)?.kind;
        state.backend_for(kind)
    }

    fn data_dir(&self) -> PathBuf {
        self.app.state::<AppState>().data_dir()
    }

    fn layer_cache(&self) -> Option<PathBuf> {
        crate::layers::cache_root(&self.app).ok()
    }

    fn start_job(&self, id: &str) -> EngineResult<CancellationToken> {
        self.app.state::<AppState>().start_job(id)
    }

    fn finish_job(&self, id: &str) {
        self.app.state::<AppState>().finish_job(id);
    }

    fn job_live(&self, id: &str) -> bool {
        self.app.state::<AppState>().job_running(id)
    }

    fn job(&self, event: JobEvent) {
        let _ = self.app.emit(EVENT_JOB, event);
    }

    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
        let opened = self.app.state::<Mcp>().book.open(session, prompt, now_ms());
        let _ = self.app.emit(EVENT_CONFIRM, &opened.0);
        draw_attention(&self.app);
        opened
    }

    fn expires(&self, id: u64) -> Option<u64> {
        self.app.state::<Mcp>().book.expires(id)
    }

    fn withdraw(&self, id: u64) {
        if self.app.state::<Mcp>().book.withdraw(id) {
            let _ = self.app.emit(EVENT_CONFIRM_CLOSED, id);
        }
    }

    fn policy(&self, scope: &str) -> policy::Level {
        let saved = self.app.state::<Mcp>().policies.lock_safe().saved(scope);
        saved.or_else(|| policy::organization_default(&crate::policy::current(), scope)).unwrap_or_default()
    }

    fn app_action(&self, engine: EngineKind, op: &AppOp, stage: AppStage) {
        match stage {
            AppStage::Before => crate::watch::before_app_action(&self.app, engine, &op.name, op.action),
            AppStage::Succeeded => {
                let (app, op) = (self.app.clone(), op.clone());
                tauri::async_runtime::spawn(crate::telemetry::propagate(async move {
                    crate::watch::after_app_action(&app, engine, &op.name, op.file.as_deref(), op.action).await
                }));
            }
        }
    }

    fn show(&self, route: &str) {
        let _ = self.app.emit(EVENT_SHOW, route);
        if let Some(window) = self.app.get_webview_window("main")
            && (!window.is_visible().unwrap_or(true) || window.is_minimized().unwrap_or(false))
        {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.emit(crate::tray::EVENT_WINDOW, "shown");
        }
    }

    fn forwards(&self) -> Vec<crate::kube::Forward> {
        self.app.try_state::<crate::kube::Forwards>().map(|f| f.list()).unwrap_or_default()
    }

    fn engine_needed(&self, client: &str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>> {
        let waker = crate::saver::Waker::Agent(client.to_string());
        Box::pin(crate::saver::wake_for(waker, std::time::Duration::from_secs(60)))
    }
    fn docker_reach(&self) -> crate::devcontainers::tool::Reach {
        crate::devcontainers::commands::reach(&self.app, &self.app.state::<AppState>().data_dir())
    }

    fn extension_tool(
        &self,
        call: tools::extensions::ToolCall,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, String>> + Send + '_>> {
        crate::extensions::quayside::run_tool(&self.app, call)
    }

    fn gateway(&self) -> Option<Arc<crate::gateway::Gateway>> {
        self.app.try_state::<Arc<crate::gateway::Gateway>>().map(|g| g.inner().clone())
    }
}

#[crate::telemetry::command]
pub fn mcp_status(mcp: tauri::State<'_, Mcp>) -> Status {
    mcp.status()
}

/// Turns the server on or off and remembers the choice. Turning it off disconnects every agent.
#[crate::telemetry::command]
pub fn mcp_set_enabled(app: AppHandle, mcp: tauri::State<'_, Mcp>, enabled: bool) -> EngineResult<Status> {
    if managed_enabled().is_some() {
        return Err(EngineError::InvalidInput("Your organization manages the MCP server, so it can't be turned on or off here.".into()));
    }
    persist::write_json(&mcp.settings, &Settings { enabled }).map_err(|e| EngineError::Io(format!("Couldn't save the MCP setting: {e}")))?;
    mcp.enabled.store(enabled, Ordering::SeqCst);
    if enabled {
        start(&app);
    } else {
        stop(&app);
    }
    emit_status(&app);
    Ok(mcp.status())
}

/// Prompts still waiting, for a window that reloaded while one was open.
#[crate::telemetry::command]
pub fn mcp_prompts(mcp: tauri::State<'_, Mcp>) -> Vec<Prompt> {
    mcp.book.open_prompts(now_ms())
}

/// The saved trust policies for agents; engines and contexts not listed ask first.
#[crate::telemetry::command]
pub fn mcp_policies(mcp: tauri::State<'_, Mcp>) -> Vec<policy::Entry> {
    mcp.policies.lock_safe().entries()
}

/// Saves the policy for one engine, Kubernetes context or sandbox. It applies to agents' next calls.
#[crate::telemetry::command]
pub fn mcp_set_policy(mcp: tauri::State<'_, Mcp>, target: policy::Target, level: policy::Level) -> EngineResult<Vec<policy::Entry>> {
    let scope = target.scope().ok_or_else(|| EngineError::InvalidInput("That isn't a Kubernetes context name or a sandbox.".into()))?;
    let organization = policy::organization_default(&crate::policy::current(), &scope);
    change_policies(&mcp, |p| p.set_over(&scope, level, organization))
}

fn save_policy(mcp: &Mcp, scope: &str, level: policy::Level) -> EngineResult<Vec<policy::Entry>> {
    change_policies(mcp, |p| p.set(scope, level))
}

fn change_policies(mcp: &Mcp, change: impl FnOnce(&mut policy::Policies)) -> EngineResult<Vec<policy::Entry>> {
    let mut policies = mcp.policies.lock_safe();
    let mut next = policies.clone();
    change(&mut next);
    persist::write_json(&mcp.policies_file, &next).map_err(|e| EngineError::Io(format!("Couldn't save the agent policy: {e}")))?;
    *policies = next;
    Ok(policies.entries())
}

/// Drops the policy for something that's gone, such as a deleted sandbox.
pub(crate) fn forget_scope(app: &AppHandle, scope: &str) {
    if let Some(mcp) = app.try_state::<Mcp>()
        && let Err(e) = save_policy(&mcp, scope, policy::Level::Ask)
    {
        crate::telemetry::warn("MCP · policy", scope, &e.to_string());
    }
}

/// Lets changes run without asking on `scope`, unless the user already set a policy for it.
pub(crate) fn allow_changes_unless_set(app: &AppHandle, scope: &str) -> EngineResult<()> {
    let mcp = app.state::<Mcp>();
    let current = mcp.policies.lock_safe().level(scope);
    if current == policy::Level::Ask {
        save_policy(&mcp, scope, policy::Level::AllowChanges)?;
    }
    Ok(())
}

/// The user's answer to a prompt.
#[crate::telemetry::command]
pub fn mcp_respond(app: AppHandle, mcp: tauri::State<'_, Mcp>, id: u64, decision: Decision) -> EngineResult<()> {
    let result = mcp.book.respond(id, decision, now_ms());
    let _ = app.emit(EVENT_CONFIRM_CLOSED, id);
    result.map_err(|e| match e {
        RespondError::Expired => EngineError::InvalidInput("That request's time ran out, so it was already denied.".into()),
        RespondError::Unknown => EngineError::InvalidInput("That request was already answered, or the agent gave up on it.".into()),
    })
}

/// More Time on a prompt: 2 more minutes before it counts as denied. The agent's call waits for
/// the new deadline. Returns the prompt as it is now.
#[crate::telemetry::command]
pub fn mcp_more_time(mcp: tauri::State<'_, Mcp>, id: u64) -> EngineResult<Prompt> {
    mcp.book.more_time(id, now_ms()).map_err(more_time_error)
}

/// Why More Time didn't move a prompt or an approval card, in words the window shows.
pub(crate) fn more_time_error(e: MoreTimeError) -> EngineError {
    EngineError::InvalidInput(
        match e {
            MoreTimeError::Unknown => "That request was already answered, or withdrawn.",
            MoreTimeError::Expired => "That request's time ran out, so it was already denied.",
            MoreTimeError::Limit => "That request already had all the extra time it can get.",
        }
        .into(),
    )
}

#[cfg(test)]
mod tests;
