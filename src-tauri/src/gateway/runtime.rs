//! The gateway at work: a server starts when an agent first calls one of its tools (or loads its
//! toolset before Quayside knows its tools), its connection is kept while it's used, and it stops
//! once it has sat idle. Each server's tool list is kept on disk, so agents see a stopped server's
//! tools without starting it. Calls are counted per tool, with the last error, for the AI page.
//!
//! How a server starts is up to a `Launch`: the app's runs it in its sandbox or connects to it
//! (`launch::AppLaunch`); tests start servers in this process.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation, JsonObject, Tool},
    service::{NotificationContext, RunningService},
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::CancellationToken;

use super::{Server, catalog::clean, folder, load, now_ms};
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    persist,
    sandbox::flight::{self, Event, Masker},
};

/// The longest a server may take to answer its first message: npx and uvx fetch a package then,
/// which on a slow network or through a mirror can take minutes the first time.
const HANDSHAKE: Duration = Duration::from_secs(600);
/// The longest getting a server going may take before its handshake, an image pull included.
const LAUNCH: Duration = Duration::from_secs(900);
/// The longest one tool call waits for its result.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(300);
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
/// How often idle servers are looked for, while any runs.
const IDLE_TICK: Duration = Duration::from_secs(15);
/// The most tools Quayside lists for one server.
pub const MAX_TOOLS: usize = 200;
/// The longest tool description passed on, and the largest input schema.
const MAX_DESCRIPTION: usize = 4_000;
const MAX_SCHEMA: usize = 32 << 10;
/// Lines of a server's standard error kept, to say why it failed.
const TAIL_LINES: usize = 40;
const TOOLS_FILE: &str = "tools.json";
const STATS_FILE: &str = "stats.json";

pub type Boxed<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// The end of what a server wrote to standard error, masked, which says why it failed.
#[derive(Clone, Default)]
pub struct Tail {
    lines: Arc<Mutex<VecDeque<String>>>,
    masker: Masker,
}

impl Tail {
    pub fn new(masker: Masker) -> Tail {
        Tail { lines: Arc::default(), masker }
    }

    pub fn push(&self, line: &str) {
        // npm's notices (a newer npm exists) never say why a server failed, and push out what does.
        if line.starts_with("npm notice") {
            return;
        }
        let line = self.masker.text(&clean(line, 500));
        if line.is_empty() {
            return;
        }
        let mut lines = self.lines.lock_safe();
        if lines.len() == TAIL_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    /// The last few lines, joined, for an error message.
    pub fn text(&self, last: usize) -> String {
        let lines = self.lines.lock_safe();
        lines.iter().skip(lines.len().saturating_sub(last)).cloned().collect::<Vec<_>>().join("\n")
    }
}

/// A started server's connection.
pub enum Link {
    /// Its standard output and input, and whatever keeps the process going (dropped when it stops).
    Stdio { read: Box<dyn AsyncRead + Send + Unpin>, write: Box<dyn AsyncWrite + Send + Unpin>, keep: Box<dyn std::any::Any + Send + Sync>, errors: Tail },
    /// A remote server over Streamable HTTP.
    Http(super::remote::Transport),
}

/// Starts and stops servers. The app's runs them in sandboxes and connects to remote ones; tests
/// start servers in this process.
pub trait Launch: Send + Sync + 'static {
    fn launch<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<Link>>;
    fn stop<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<()>>;
    /// The values of the server's secrets, to mask in what it writes and returns.
    fn secret_values(&self, _server: &Server) -> Vec<String> {
        Vec::new()
    }
}

/// A server's tools as Quayside last read them.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToolList {
    pub fetched_ms: u64,
    pub tools: Vec<Tool>,
    /// Tools left out, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Skipped>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolStats {
    pub calls: u64,
    pub errors: u64,
    pub last_ms: u64,
    pub total_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LastError {
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub message: String,
}

/// A server's counts, kept across restarts.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    #[serde(default)]
    pub tools: BTreeMap<String, ToolStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<LastError>,
    #[serde(default)]
    pub starts: u64,
    /// How long the last start took, from the first call to its tools being listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_start_ms: Option<u64>,
}

/// Where a server is, besides running or stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Starting,
    Failed(String),
    /// A remote server answered that it needs you to sign in.
    SignIn,
}

/// The MCP client the gateway is to one server: it hears when the server's tools change.
#[derive(Clone)]
pub struct Handler {
    server: String,
    gateway: Weak<Gateway>,
}

impl rmcp::ClientHandler for Handler {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("quayside-gateway", env!("CARGO_PKG_VERSION")).with_title("Quayside MCP gateway"))
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        if let Some(gateway) = self.gateway.upgrade() {
            let id = self.server.clone();
            // Off the connection's own task, which reading the new list needs.
            tauri::async_runtime::spawn(async move { gateway.refresh_tools(&id).await });
        }
    }
}

/// One running server.
pub struct Live {
    client: RunningService<RoleClient, Handler>,
    _keep: Box<dyn std::any::Any + Send + Sync>,
    errors: Tail,
    masker: Masker,
    last_used: AtomicU64,
    in_flight: AtomicUsize,
    pub started_ms: u64,
    /// Cancelled when the server's output ends: it exited, or its connection closed.
    closed: CancellationToken,
    /// The server as it was started, for its record when it exits.
    server: Server,
}

impl Live {
    fn touch(&self) {
        self.last_used.store(now_ms(), Ordering::Relaxed);
    }

    fn gone(&self) -> bool {
        self.closed.is_cancelled() || self.client.peer().is_transport_closed()
    }

    /// Whether it has sat idle longer than `server` may at `now`: no call in flight, and none since.
    fn idle(&self, server: &Server, now: u64) -> bool {
        self.in_flight.load(Ordering::SeqCst) == 0
            && now.saturating_sub(self.last_used.load(Ordering::SeqCst)) >= u64::from(server.idle_minutes.max(1)) * 60_000
    }
}

/// Ends a read that ran out (the process exited) by cancelling a token, so the gateway hears it.
struct Watched<R> {
    inner: R,
    closed: CancellationToken,
}

impl<R: AsyncRead + Unpin> AsyncRead for Watched<R> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(&polled, Poll::Ready(Err(_))) || matches!(&polled, Poll::Ready(Ok(()))) && buf.filled().len() == before {
            self.closed.cancel();
        }
        polled
    }
}

/// Why a server stopped, for its flight record.
#[derive(Clone, Copy)]
pub enum Stopped<'a> {
    Idle(u32),
    By(&'a str),
    Removed,
    Quit,
    /// The `mcp-gateway` Labs flag was turned off.
    TurnedOff,
}

pub struct Gateway {
    dir: PathBuf,
    launcher: Arc<dyn Launch>,
    live: Mutex<HashMap<String, Arc<Live>>>,
    starts: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    phases: Mutex<HashMap<String, Phase>>,
    tools: Mutex<HashMap<String, Arc<ToolList>>>,
    stats: Mutex<HashMap<String, Stats>>,
    /// Servers whose counts changed since they were last written, and whether a write is on its way.
    unsaved: Mutex<(BTreeSet<String>, bool)>,
    /// Held while counts are written, so writes never cross and each file ends with the newest.
    saving: tokio::sync::Mutex<()>,
    /// Held while a server's folder is written or removed, so a removed server's isn't made again.
    disk: Mutex<()>,
    /// The saved servers as last read, with the file's time and size then.
    cache: Mutex<Option<(Stamp, Arc<Vec<Server>>)>>,
    changes: tokio::sync::watch::Sender<u64>,
    on_change: Box<dyn Fn() + Send + Sync>,
    /// Set while a notice about new counts waits to go to the window.
    noticing: AtomicBool,
    idle: Mutex<Option<CancellationToken>>,
    me: Weak<Gateway>,
    /// Whether it's on regardless of the Labs flag: only tests set this.
    forced: Option<bool>,
}

type Stamp = (Option<std::time::SystemTime>, u64);

/// How often, at most, the window hears that counts changed while agents make calls.
const NOTICE_EVERY: Duration = Duration::from_millis(500);
/// How soon changed counts are written, together, while agents make calls.
const SAVE_EVERY: Duration = Duration::from_secs(1);

impl Gateway {
    pub fn new(dir: PathBuf, launcher: Arc<dyn Launch>, on_change: impl Fn() + Send + Sync + 'static) -> Arc<Gateway> {
        Self::build(dir, launcher, Box::new(on_change), None)
    }

    /// A gateway that's on whatever the Labs flag says, for tests that run beside others.
    #[cfg(test)]
    pub fn for_tests(dir: PathBuf, launcher: Arc<dyn Launch>) -> Arc<Gateway> {
        Self::build(dir, launcher, Box::new(|| {}), Some(true))
    }

    fn build(dir: PathBuf, launcher: Arc<dyn Launch>, on_change: Box<dyn Fn() + Send + Sync>, forced: Option<bool>) -> Arc<Gateway> {
        Arc::new_cyclic(|me| Gateway {
            dir,
            launcher,
            live: Mutex::default(),
            starts: Mutex::default(),
            phases: Mutex::default(),
            tools: Mutex::default(),
            stats: Mutex::default(),
            unsaved: Mutex::default(),
            saving: tokio::sync::Mutex::const_new(()),
            disk: Mutex::default(),
            cache: Mutex::default(),
            changes: tokio::sync::watch::channel(0).0,
            on_change,
            noticing: AtomicBool::new(false),
            idle: Mutex::default(),
            me: me.clone(),
            forced,
        })
    }

    /// Whether the gateway is on: the `mcp-gateway` Labs flag.
    pub fn on(&self) -> bool {
        self.forced.unwrap_or_else(super::on)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The servers you added, as saved. Read again only when the file changed, since every call
    /// looks its server up here.
    pub fn servers(&self) -> Vec<Server> {
        let stamp: Option<Stamp> = std::fs::metadata(self.dir.join(super::FILE)).ok().map(|m| (m.modified().ok(), m.len()));
        if let Some(stamp) = &stamp
            && let Some((seen, list)) = self.cache.lock_safe().as_ref()
            && seen == stamp
        {
            return list.as_ref().clone();
        }
        let list = load(&self.dir);
        if let Some(stamp) = stamp {
            *self.cache.lock_safe() = Some((stamp, Arc::new(list.clone())));
        }
        list
    }

    /// Changes whenever what agents' lists show could have: servers, their tools or their levels.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Tells agents and the window that something changed.
    pub fn changed(&self) {
        // Within one tick of the file's clock a change may keep its size, so it's read again.
        *self.cache.lock_safe() = None;
        self.changes.send_modify(|n| *n += 1);
        (self.on_change)();
    }

    /// Tells the window that counts changed, at most twice a second. Agents' lists stay as they were.
    fn counted(&self) {
        if self.noticing.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.me.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(NOTICE_EVERY).await;
            if let Some(gateway) = me.upgrade() {
                gateway.noticing.store(false, Ordering::SeqCst);
                (gateway.on_change)();
            }
        });
    }

    /// Hides a running server's secrets in text about one of its calls.
    pub fn mask(&self, id: &str, text: &str) -> String {
        match self.live.lock_safe().get(id) {
            Some(live) => live.masker.values_only(text),
            None => text.to_string(),
        }
    }

    pub fn running(&self, id: &str) -> bool {
        self.live.lock_safe().get(id).is_some_and(|l| !l.gone())
    }

    pub fn phase(&self, id: &str) -> Option<Phase> {
        self.phases.lock_safe().get(id).cloned()
    }

    fn set_phase(&self, id: &str, phase: Option<Phase>) {
        let mut phases = self.phases.lock_safe();
        match phase {
            Some(p) => phases.insert(id.to_string(), p),
            None => phases.remove(id),
        };
    }

    /// When a running server was last used, and since when it runs.
    pub fn activity(&self, id: &str) -> Option<(u64, u64)> {
        self.live.lock_safe().get(id).map(|l| (l.last_used.load(Ordering::Relaxed), l.started_ms))
    }

    /// The server's tools as last read, from memory or its folder.
    pub fn tools_of(&self, id: &str) -> Option<Arc<ToolList>> {
        if let Some(list) = self.tools.lock_safe().get(id) {
            return Some(list.clone());
        }
        let list = Arc::new(persist::load_json::<ToolList>(&folder(&self.dir, id).join(TOOLS_FILE))?);
        self.tools.lock_safe().insert(id.to_string(), list.clone());
        Some(list)
    }

    pub fn stats(&self, id: &str) -> Stats {
        if let Some(stats) = self.stats.lock_safe().get(id) {
            return stats.clone();
        }
        let stats = persist::load_json::<Stats>(&folder(&self.dir, id).join(STATS_FILE)).unwrap_or_default();
        self.stats.lock_safe().insert(id.to_string(), stats.clone());
        stats
    }

    /// Changes a server's counts in place, so calls that end together all count, and writes them
    /// a moment later.
    fn update_stats(&self, id: &str, f: impl FnOnce(&mut Stats)) {
        // Read from its file the first time.
        let _ = self.stats(id);
        f(self.stats.lock_safe().entry(id.to_string()).or_default());
        self.save_stats_soon(id);
    }

    /// Writes a server's counts within `SAVE_EVERY`, with those of any others that change meanwhile.
    fn save_stats_soon(&self, id: &str) {
        let mut unsaved = self.unsaved.lock_safe();
        unsaved.0.insert(id.to_string());
        if std::mem::replace(&mut unsaved.1, true) {
            return;
        }
        let me = self.me.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(SAVE_EVERY).await;
            if let Some(gateway) = me.upgrade() {
                gateway.save_stats().await;
            }
        });
    }

    /// Writes the counts that changed since they were last written: one write at a time, each of the
    /// counts as they are when it starts, so each file ends with the newest. A lost write costs a
    /// count, never a call.
    pub async fn save_stats(&self) {
        let _turn = self.saving.lock().await;
        let ids: Vec<String> = {
            let mut unsaved = self.unsaved.lock_safe();
            unsaved.1 = false;
            std::mem::take(&mut unsaved.0).into_iter().collect()
        };
        let Some(me) = self.me.upgrade().filter(|_| !ids.is_empty()) else { return };
        let _ = tokio::task::spawn_blocking(move || {
            for id in ids {
                let _disk = me.disk.lock_safe();
                // A server removed meanwhile has no counts left to keep.
                let Some(stats) = me.stats.lock_safe().get(&id).cloned() else { continue };
                let file = folder(&me.dir, &id).join(STATS_FILE);
                if let Some(parent) = file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = persist::write_json(&file, &stats);
            }
        })
        .await;
    }

    fn save_tools(&self, id: &str, list: ToolList) -> Arc<ToolList> {
        let list = Arc::new(list);
        self.tools.lock_safe().insert(id.to_string(), list.clone());
        let file = folder(&self.dir, id).join(TOOLS_FILE);
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = persist::write_json(&file, list.as_ref()) {
            crate::telemetry::warn("MCP gateway · tools", id, &format!("Couldn't save the server's tools: {e}"));
        }
        list
    }

    /// Notes something in the server's flight record.
    fn note(&self, server: &Server, by: &str, text: &str) {
        let _ = flight::append(&self.dir, server.record_id(), &[Event::note(by, text)]);
    }

    /// The running server, started first when it isn't. One start at a time per server: a second
    /// caller waits for the first's.
    pub async fn ensure(&self, server: &Server, by: &str) -> Result<Arc<Live>, String> {
        if let Some(live) = self.current(&server.id) {
            return Ok(live);
        }
        let lock = self.starts.lock_safe().entry(server.id.clone()).or_default().clone();
        let _held = lock.lock().await;
        if let Some(live) = self.current(&server.id) {
            return Ok(live);
        }
        let began = Instant::now();
        self.set_phase(&server.id, Some(Phase::Starting));
        self.changed();
        match self.start(server).await {
            Ok(live) => {
                self.set_phase(&server.id, None);
                let took = began.elapsed().as_millis() as u64;
                self.update_stats(&server.id, |s| {
                    s.starts += 1;
                    s.last_start_ms = Some(took);
                });
                self.note(server, by, &format!("Started it in {:.1} s", took as f64 / 1000.0));
                self.used(server);
                self.watch_idle();
                self.changed();
                Ok(live)
            }
            Err(e) => {
                let message = match &e {
                    EngineError::Command { message, detail: Some(detail) } => format!("{message}\n{detail}"),
                    other => other.to_string(),
                };
                let sign_in = matches!(&e, EngineError::Unsupported(m) if m.starts_with(super::oauth::SIGN_IN));
                self.set_phase(&server.id, Some(if sign_in { Phase::SignIn } else { Phase::Failed(message.clone()) }));
                self.update_stats(&server.id, |s| s.last_error = Some(LastError { at_ms: now_ms(), tool: None, message: message.clone() }));
                self.note(server, by, &format!("Didn't start: {}", clean(&message, 300)));
                let _ = self.launcher.stop(server).await;
                self.changed();
                Err(message)
            }
        }
    }

    fn current(&self, id: &str) -> Option<Arc<Live>> {
        let found = {
            let live = self.live.lock_safe();
            let found = live.get(id).cloned();
            // Marked used while the list is held, so an idle stop that looks next leaves it running.
            if let Some(l) = found.as_ref().filter(|l| !l.gone()) {
                l.touch();
            }
            found
        };
        match found {
            Some(l) if !l.gone() => Some(l),
            // Its output ended and its watcher hasn't said so yet: say so now.
            Some(l) => {
                self.exited(id, &l);
                None
            }
            None => None,
        }
    }

    /// A server's output ended: it's no longer running, and its record says so, with what it said
    /// last. Whichever sees it first, its watcher or the next call, does this once; a server that
    /// was stopped was taken out of the list first, and its record already says why.
    fn exited(&self, id: &str, gone: &Arc<Live>) {
        {
            let mut live = self.live.lock_safe();
            if !live.get(id).is_some_and(|l| Arc::ptr_eq(l, gone)) {
                return;
            }
            live.remove(id);
        }
        let said = gone.errors.text(5);
        if !said.is_empty() {
            self.update_stats(id, |s| s.last_error = Some(LastError { at_ms: now_ms(), tool: None, message: format!("It exited: {said}") }));
        }
        self.note(&gone.server, super::commands::BY_GATEWAY, "It exited");
        self.changed();
    }

    async fn start(&self, server: &Server) -> EngineResult<Arc<Live>> {
        let link = tokio::time::timeout(LAUNCH, self.launcher.launch(server)).await.map_err(|_| EngineError::Timeout(LAUNCH.as_secs()))??;
        let handler = Handler { server: server.id.clone(), gateway: self.me.clone() };
        let closed = CancellationToken::new();
        let (client, keep, errors) = match link {
            Link::Stdio { read, write, keep, errors } => {
                let read = Watched { inner: read, closed: closed.clone() };
                let started = tokio::time::timeout(HANDSHAKE, handler.serve((read, write))).await;
                let client = match started {
                    Ok(Ok(client)) => client,
                    Ok(Err(e)) => return Err(failed(server, &format!("didn't finish MCP's handshake: {e}"), &errors)),
                    Err(_) => return Err(failed(server, &format!("didn't answer within {} seconds", HANDSHAKE.as_secs()), &errors)),
                };
                (client, keep, errors)
            }
            Link::Http(transport) => {
                let sign_in = transport.sign_in_flag();
                match tokio::time::timeout(HANDSHAKE, handler.serve(transport)).await {
                    Ok(Ok(client)) => (client, Box::new(()) as Box<dyn std::any::Any + Send + Sync>, Tail::default()),
                    Ok(Err(_)) if sign_in.load(Ordering::SeqCst) => return Err(super::oauth::needs_sign_in(server.shown())),
                    Ok(Err(e)) => {
                        return Err(EngineError::Command {
                            message: format!("{} didn't finish MCP's handshake.", server.shown()),
                            detail: Some(e.to_string()),
                        });
                    }
                    Err(_) => return Err(EngineError::Timeout(HANDSHAKE.as_secs())),
                }
            }
        };
        let tools = match tokio::time::timeout(LIST_TIMEOUT, client.peer().list_all_tools()).await {
            Ok(Ok(tools)) => tools,
            Ok(Err(e)) => return Err(failed(server, &format!("didn't list its tools: {e}"), &errors)),
            Err(_) => return Err(failed(server, "didn't list its tools within a minute", &errors)),
        };
        self.save_tools(&server.id, sanitize(tools));
        let live = Arc::new(Live {
            client,
            _keep: keep,
            errors,
            masker: Masker::new(self.launcher.secret_values(server)),
            last_used: AtomicU64::new(now_ms()),
            in_flight: AtomicUsize::new(0),
            started_ms: now_ms(),
            closed: closed.clone(),
            server: server.clone(),
        });
        self.live.lock_safe().insert(server.id.clone(), live.clone());
        // When the server's output ends, it's no longer running: say so, and why if it said.
        let me = self.me.clone();
        let id = server.id.clone();
        let watched = live.clone();
        tauri::async_runtime::spawn(async move {
            closed.cancelled().await;
            if let Some(gateway) = me.upgrade() {
                gateway.exited(&id, &watched);
            }
        });
        Ok(live)
    }

    /// Calls one of a server's tools, starting it first when it isn't running.
    pub async fn call(&self, server: &Server, tool: &str, arguments: Option<JsonObject>, by: &str) -> Result<CallToolResult, String> {
        let live = self.ensure(server, by).await?;
        live.in_flight.fetch_add(1, Ordering::SeqCst);
        live.touch();
        let began = Instant::now();
        let mut params = CallToolRequestParams::new(tool.to_string());
        if let Some(arguments) = arguments {
            params = params.with_arguments(arguments);
        }
        let answer = tokio::time::timeout(CALL_TIMEOUT, live.client.peer().call_tool(params)).await;
        // Used until the moment it's no longer in flight, so an idle stop never comes in between.
        live.touch();
        live.in_flight.fetch_sub(1, Ordering::SeqCst);
        let took = began.elapsed().as_millis() as u64;
        let result = match answer {
            Ok(Ok(result)) => Ok(mask_result(result, &live.masker)),
            Ok(Err(e)) => {
                let tail = live.errors.text(3);
                let mut message = format!("{} answered with an error: {}", server.shown(), live.masker.text(&e.to_string()));
                if live.gone() {
                    message = format!("{} stopped during the call.", server.shown());
                    if !tail.is_empty() {
                        message.push_str(&format!(" It said: {tail}"));
                    }
                }
                Err(message)
            }
            Err(_) => Err(format!(
                "{} didn't answer within {} seconds, so Quayside stopped waiting. The tool may still be running there.",
                server.shown(),
                CALL_TIMEOUT.as_secs()
            )),
        };
        let failed = match &result {
            Ok(r) => r.is_error == Some(true),
            Err(_) => true,
        };
        let error = match &result {
            Err(e) => Some(e.clone()),
            Ok(r) if failed => Some(first_text(r).map(|t| clean(&t, 300)).unwrap_or_else(|| "The tool said it failed.".into())),
            Ok(_) => None,
        };
        self.update_stats(&server.id, |s| {
            let t = s.tools.entry(tool.to_string()).or_default();
            t.calls += 1;
            t.total_ms += took;
            t.last_ms = now_ms();
            if failed {
                t.errors += 1;
            }
            if let Some(message) = &error {
                s.last_error = Some(LastError { at_ms: now_ms(), tool: Some(tool.to_string()), message: message.clone() });
            }
        });
        self.counted();
        self.used(server);
        result
    }

    /// Tells a local server's flight recorder that it was used, so it reads what the server's
    /// sandbox reached; nothing follows it between calls.
    fn used(&self, server: &Server) {
        if let Some(sandbox) = server.sandbox.as_deref() {
            crate::sandbox::recorder::used(sandbox);
        }
    }

    /// Records an agent's call in the server's flight record, with how it was allowed.
    pub fn record_call(&self, server: &Server, by: &str, tool: &str, ok: bool, consent: Option<&str>) {
        let event = Event::Tool { at_ms: now_ms(), by: by.to_string(), tool: format!("{}.{tool}", server.name), ok, consent: consent.map(str::to_string) };
        if let Err(e) = flight::append(&self.dir, server.record_id(), &[event]) {
            crate::telemetry::warn("MCP gateway · record", &server.name, &format!("Couldn't write the flight record: {e}"));
        }
    }

    /// Reads a running server's tools again, after it said they changed.
    pub async fn refresh_tools(&self, id: &str) {
        let Some(live) = self.current(id) else { return };
        if let Ok(Ok(tools)) = tokio::time::timeout(LIST_TIMEOUT, live.client.peer().list_all_tools()).await {
            self.save_tools(id, sanitize(tools));
            self.changed();
        }
    }

    /// Stops a server, if it runs, and says why in its flight record.
    pub async fn stop(&self, server: &Server, why: Stopped<'_>) -> EngineResult<()> {
        let was = self.live.lock_safe().remove(&server.id);
        self.stop_taken(server, was, why).await
    }

    /// Stops a server that's still idle at `now`: no call in flight, and none since `idle_now`
    /// chose it, both checked with the list held, so a call that took the server meanwhile keeps it
    /// running. Returns whether it stopped.
    pub async fn stop_if_idle(&self, server: &Server, now: u64) -> EngineResult<bool> {
        let was = {
            let mut live = self.live.lock_safe();
            match live.get(&server.id) {
                Some(l) if l.idle(server, now) => live.remove(&server.id),
                _ => None,
            }
        };
        if was.is_none() {
            return Ok(false);
        }
        self.stop_taken(server, was, Stopped::Idle(server.idle_minutes.max(1))).await.map(|()| true)
    }

    /// Stops what's left of a server already taken out of the running list (`was`, when it ran).
    async fn stop_taken(&self, server: &Server, was: Option<Arc<Live>>, why: Stopped<'_>) -> EngineResult<()> {
        let ran = was.is_some();
        if let Some(live) = was {
            live.client.cancellation_token().cancel();
        }
        let stopped = self.launcher.stop(server).await;
        self.set_phase(&server.id, None);
        if ran {
            let (by, text) = match why {
                Stopped::Idle(minutes) => (super::commands::BY_GATEWAY.to_string(), format!("Stopped it after {minutes} minutes without a call")),
                Stopped::By(who) => (who.to_string(), "Stopped it".to_string()),
                Stopped::Removed => (super::commands::BY_GATEWAY.to_string(), "Stopped it to remove it".to_string()),
                Stopped::Quit => (super::commands::BY_GATEWAY.to_string(), "Stopped it as Quayside closed".to_string()),
                Stopped::TurnedOff => (super::commands::BY_GATEWAY.to_string(), "Stopped it as the MCP gateway was turned off".to_string()),
            };
            self.note(server, &by, &text);
        }
        self.changed();
        stopped
    }

    /// Forgets what Quayside kept for a removed server.
    pub fn forget(&self, id: &str) {
        let _disk = self.disk.lock_safe();
        self.unsaved.lock_safe().0.remove(id);
        self.tools.lock_safe().remove(id);
        self.stats.lock_safe().remove(id);
        self.phases.lock_safe().remove(id);
        let _ = std::fs::remove_dir_all(folder(&self.dir, id));
    }

    /// Servers that have sat idle longer than they may, by id.
    pub fn idle_now(&self, servers: &[Server], now: u64) -> Vec<String> {
        let live = self.live.lock_safe();
        servers.iter().filter(|s| live.get(&s.id).is_some_and(|l| l.idle(s, now))).map(|s| s.id.clone()).collect()
    }

    /// Looks for idle servers while any runs, then stops looking.
    fn watch_idle(&self) {
        let mut idle = self.idle.lock_safe();
        if idle.is_some() {
            return;
        }
        let token = CancellationToken::new();
        *idle = Some(token.clone());
        let me = self.me.clone();
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(IDLE_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = token.cancelled() => return,
                    _ = tick.tick() => {}
                }
                let Some(gateway) = me.upgrade() else { return };
                let servers = gateway.servers();
                for id in gateway.idle_now(&servers, now_ms()) {
                    if let Some(server) = servers.iter().find(|s| s.id == id) {
                        let _ = gateway.stop_if_idle(server, now_ms()).await;
                    }
                }
                if gateway.stop_watching() {
                    return;
                }
            }
        });
    }

    /// Whether the idle watcher is done: nothing runs. It's let go with the running list checked
    /// under the same lock, so a server that starts meanwhile finds no watcher and starts one.
    fn stop_watching(&self) -> bool {
        let mut idle = self.idle.lock_safe();
        let done = self.live.lock_safe().is_empty();
        if done {
            *idle = None;
        }
        done
    }

    /// Stops every running server together, as Quayside closes.
    pub async fn shut_down(&self) {
        self.stop_all(Stopped::Quit).await;
    }

    /// Stops every running server together, for one reason.
    pub async fn stop_all(&self, why: Stopped<'static>) {
        if let Some(token) = self.idle.lock_safe().take() {
            token.cancel();
        }
        let Some(me) = self.me.upgrade() else { return };
        let servers = self.servers();
        let mut stops = tokio::task::JoinSet::new();
        for id in self.running_ids() {
            if let Some(server) = servers.iter().find(|s| s.id == id).cloned() {
                let me = me.clone();
                stops.spawn(async move {
                    let _ = me.stop(&server, why).await;
                });
            }
        }
        while stops.join_next().await.is_some() {}
        // Counts waiting to be written go now, before Quayside closes.
        self.save_stats().await;
    }

    /// The servers that run now, by id.
    pub fn running_ids(&self) -> Vec<String> {
        self.live.lock_safe().iter().filter(|(_, l)| !l.gone()).map(|(id, _)| id.clone()).collect()
    }
}

fn failed(server: &Server, what: &str, errors: &Tail) -> EngineError {
    let said = errors.text(10);
    EngineError::Command { message: format!("{} {what}.", server.shown()), detail: Some(said).filter(|s| !s.is_empty()) }
}

/// The text a result starts with, for its error.
fn first_text(result: &CallToolResult) -> Option<String> {
    result.content.iter().find_map(|c| c.as_text().map(|t| t.text.clone()))
}

/// Hides the server's own secrets in what it returns, should it ever echo one.
fn mask_result(mut result: CallToolResult, masker: &Masker) -> CallToolResult {
    for content in result.content.iter_mut() {
        if let Some(text) = content.as_text().map(|t| t.text.clone()) {
            let masked = masker.values_only(&text);
            if masked != text {
                *content = rmcp::model::ContentBlock::text(masked);
            }
        }
    }
    result
}

/// A tool name Quayside passes on: what MCP allows, short enough to carry its server's name.
pub fn tool_name_ok(name: &str) -> bool {
    (1..=96).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// The tools Quayside lists for a server: each name checked, descriptions cleaned of hidden
/// characters and kept within bounds, and schemas within size. Anything else is left out, with why.
pub fn sanitize(tools: Vec<Tool>) -> ToolList {
    let mut kept: Vec<Tool> = Vec::new();
    let mut skipped = Vec::new();
    for mut tool in tools {
        let name = tool.name.to_string();
        if !tool_name_ok(&name) {
            skipped.push(Skipped { name: clean(&name, 80), reason: "Its name has characters MCP doesn't allow, or is too long.".into() });
            continue;
        }
        if kept.iter().any(|t| t.name == tool.name) {
            skipped.push(Skipped { name, reason: "The server listed it twice.".into() });
            continue;
        }
        if serde_json::to_string(&tool.input_schema).map(|s| s.len()).unwrap_or(usize::MAX) > MAX_SCHEMA {
            skipped.push(Skipped { name, reason: format!("Its input schema is larger than {} KB.", MAX_SCHEMA >> 10) });
            continue;
        }
        if kept.len() == MAX_TOOLS {
            skipped.push(Skipped { name, reason: format!("Quayside lists at most {MAX_TOOLS} tools per server.") });
            continue;
        }
        tool.description = tool.description.as_deref().map(|d| std::borrow::Cow::Owned(described(d)));
        tool.title = tool.title.as_deref().map(|t| clean(t, 80));
        // Quayside passes on tools, not their icons or the views their servers serve.
        tool.icons = None;
        tool.meta = None;
        kept.push(tool);
    }
    ToolList { fetched_ms: now_ms(), tools: kept, skipped }
}

/// A description as agents get it: its lines kept, hidden and reordering characters gone, bounded.
fn described(text: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n')
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
            || ('\u{200b}'..='\u{200f}').contains(&c)
            || c == '\u{feff}'
    };
    let kept: String = text.chars().filter(|c| !hidden(*c)).collect();
    if kept.chars().count() > MAX_DESCRIPTION { format!("{}…", kept.chars().take(MAX_DESCRIPTION - 1).collect::<String>()) } else { kept }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::tests::{InProcess, added, dir};

    /// B14: the idle stop looks again with the running list held, so a server a call took after the
    /// watcher chose it, or one with a call in flight, keeps running.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_idle_stop_leaves_a_server_a_call_took_meanwhile() {
        let dir = dir("idle-race");
        let launch = Arc::new(InProcess::default());
        let g = Gateway::for_tests(dir.clone(), launch.clone());
        let server = added(&dir, "everything", &[]);
        let live = g.ensure(&server, "Test Agent").await.unwrap();
        let long_ago = now_ms() - 11 * 60_000;
        live.last_used.store(long_ago, Ordering::SeqCst);
        assert_eq!(g.idle_now(std::slice::from_ref(&server), now_ms()), std::slice::from_ref(&server.id), "chosen as idle");
        // A call takes it before the stop comes.
        assert!(g.current(&server.id).is_some());
        assert!(!g.stop_if_idle(&server, now_ms()).await.unwrap(), "a server a call took keeps running");
        live.last_used.store(long_ago, Ordering::SeqCst);
        live.in_flight.fetch_add(1, Ordering::SeqCst);
        assert!(!g.stop_if_idle(&server, now_ms()).await.unwrap(), "so does one with a call in flight");
        live.in_flight.fetch_sub(1, Ordering::SeqCst);
        assert!(g.running(&server.id) && launch.stops.load(Ordering::SeqCst) == 0);

        assert!(g.stop_if_idle(&server, now_ms()).await.unwrap(), "still idle when the stop looks, it stops");
        assert!(!g.running(&server.id) && launch.stops.load(Ordering::SeqCst) == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_idle_watcher_is_let_go_only_while_nothing_runs() {
        let dir = dir("idle-watch");
        let launch = Arc::new(InProcess::default());
        let g = Gateway::for_tests(dir.clone(), launch.clone());
        let server = added(&dir, "everything", &[]);
        g.ensure(&server, "Test Agent").await.unwrap();
        assert!(!g.stop_watching() && g.idle.lock_safe().is_some(), "kept while a server runs");
        g.stop(&server, Stopped::By("You")).await.unwrap();
        assert!(g.stop_watching() && g.idle.lock_safe().is_none(), "let go once nothing runs");
        g.ensure(&server, "Test Agent").await.unwrap();
        assert!(g.idle.lock_safe().is_some(), "the next server to start is watched again");
        g.stop_all(Stopped::Quit).await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
