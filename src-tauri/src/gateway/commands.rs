//! What the window asks of the gateway: the catalog, adding and changing servers, their tools'
//! levels, starting, stopping and signing in. Everything checks the `mcp-gateway` flag first, and
//! every argument is checked here: the window isn't trusted.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use super::{
    Gateway, IDLE_MINUTES, MAX_SERVERS, Server, catalog,
    catalog::CatalogServer,
    change, find, load, new_id, now_ms, oauth,
    plan::{self, Setting, Source, Target, Way},
    runtime::{LastError, Phase, Stopped, ToolList},
    secrets,
};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    mcp::policy::ToolLevel,
    sandbox::{self, Share, egress::Network, flight, isolation::IsolationKind},
    state::AppState,
};

/// Who did something, as a server's flight record names Quayside's gateway.
pub const BY_GATEWAY: &str = "Quayside's MCP gateway";

/// Starts the gateway for the app: its servers start only when used, and stop when the Labs flag
/// turns off.
pub fn setup(app: &AppHandle, data: &Path) {
    let emitter = app.clone();
    let launcher = Arc::new(super::launch::AppLaunch { app: app.clone() });
    let gateway = Gateway::new(data.to_path_buf(), launcher, move || {
        let _ = emitter.emit(super::EVENT, ());
    });
    let watched = gateway.clone();
    tauri::async_runtime::spawn(async move {
        let mut labs = crate::features::subscribe();
        while labs.changed().await.is_ok() {
            if !super::on() && !watched.running_ids().is_empty() {
                watched.stop_all(Stopped::TurnedOff).await;
            }
        }
    });
    app.manage(gateway);
}

/// Stops every server that runs, as Quayside closes, waiting at most a few seconds.
pub fn shut_down(app: &AppHandle) {
    if let Some(gateway) = app.try_state::<Arc<Gateway>>() {
        let gateway = gateway.inner().clone();
        if gateway.running_ids().is_empty() {
            return;
        }
        tauri::async_runtime::block_on(async move {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), gateway.shut_down()).await;
        });
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ServerState {
    Running,
    Starting,
    Stopped,
    /// A setting it needs has no value yet.
    NeedsSecret,
    /// A remote server that needs you to sign in.
    SignIn,
    /// Its last start failed.
    Failed,
    /// You turned it off.
    Off,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SandboxBrief {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub isolation: IsolationKind,
    pub runtime: Option<String>,
    /// Why it runs on the engine's own kernel, when it does.
    pub plain: Option<String>,
    pub hosts: Vec<String>,
    pub folders: Vec<Share>,
    pub reach: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SettingView {
    #[serde(flatten)]
    pub setting: Setting,
    /// The value you gave, for a setting that isn't secret.
    pub value: Option<String>,
    /// Whether a secret setting has a value in the credential store.
    pub saved: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub registry: String,
    pub title: String,
    pub description: String,
    pub publisher: String,
    pub version: String,
    pub repository: Option<String>,
    pub source: Source,
    pub source_label: String,
    pub remote: bool,
    pub enabled: bool,
    pub state: ServerState,
    /// Why it failed, or what it still needs.
    pub detail: Option<String>,
    pub missing: Vec<String>,
    /// How many of its tools Quayside knows, and how many agents get.
    pub tools: usize,
    pub tools_on: usize,
    pub tools_known: bool,
    pub calls: u64,
    pub last_error: Option<LastError>,
    pub last_used_ms: Option<u64>,
    pub started_ms: Option<u64>,
    pub last_start_ms: Option<u64>,
    pub idle_minutes: u32,
    pub engine: Option<EngineKind>,
    pub sandbox: Option<SandboxBrief>,
    pub signed_in: bool,
    pub settings: Vec<SettingView>,
    pub ignored: Vec<String>,
    /// The size of the tools agents get when they load its toolset, in bytes of JSON.
    pub catalog_bytes: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    pub name: String,
    /// As agents see it: `<server>.<tool>`.
    pub full_name: String,
    pub title: Option<String>,
    pub description: String,
    pub level: ToolLevel,
    /// What the server says about it. Hints only: they never change whether Quayside asks.
    pub read_only: bool,
    pub destructive: bool,
    pub calls: u64,
    pub errors: u64,
    pub last_ms: Option<u64>,
    pub average_ms: Option<u64>,
    pub schema_bytes: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServerDetail {
    #[serde(flatten)]
    pub server: ServerView,
    pub tools_list: Vec<ToolView>,
    pub skipped: Vec<super::runtime::Skipped>,
    pub fetched_ms: Option<u64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GatewayView {
    pub on: bool,
    pub servers: Vec<ServerView>,
    /// The command agents run to reach these servers.
    pub command: Option<String>,
}

fn gateway(app: &AppHandle) -> EngineResult<Arc<Gateway>> {
    app.try_state::<Arc<Gateway>>().map(|g| g.inner().clone()).ok_or_else(|| EngineError::Io("The MCP gateway isn't ready yet.".into()))
}

fn settings_of(server: &Server) -> Vec<SettingView> {
    server
        .settings
        .iter()
        .map(|s| SettingView {
            value: if s.secret { None } else { plan::value_of(s, &server.values).map(str::to_string) },
            saved: s.secret && secrets::saved(&server.id, &s.key),
            setting: s.clone(),
        })
        .collect()
}

/// What agents get for a server's toolset: its tools, renamed, without the ones that are off.
pub fn listed_tools(server: &Server, list: &ToolList) -> Vec<rmcp::model::Tool> {
    list.tools
        .iter()
        .filter(|t| server.level(&t.name) != ToolLevel::Off)
        .map(|t| {
            let mut tool = t.clone();
            tool.name = format!("{}.{}", server.name, t.name).into();
            tool
        })
        .collect()
}

fn brief(dir: &Path, server: &Server) -> Option<SandboxBrief> {
    let id = server.sandbox.as_deref()?;
    let s = sandbox::find(&sandbox::load(dir), id).ok()?.clone();
    Some(SandboxBrief {
        id: s.id.clone(),
        name: s.name.clone(),
        engine: s.engine,
        isolation: s.isolation,
        runtime: s.runtime.clone(),
        plain: s.serves.as_ref().and_then(|v| v.plain.clone()),
        hosts: match &s.network {
            Network::Allow { hosts } => hosts.clone(),
            Network::Off => Vec::new(),
        },
        folders: s.shares.clone(),
        reach: sandbox::reach(&s),
    })
}

/// A server as the AI page shows it. Reads Quayside's own records and the credential store, never the engine.
pub fn view(g: &Gateway, server: &Server) -> ServerView {
    let stats = g.stats(&server.id);
    let list = g.tools_of(&server.id);
    let missing = plan::missing(&server.settings, &server.values, &|key| secrets::saved(&server.id, key));
    let phase = g.phase(&server.id);
    let running = g.running(&server.id);
    let signed_in = server.is_remote() && oauth::signed_in(&server.id);
    let state = match (server.enabled, running, &phase) {
        (false, false, _) => ServerState::Off,
        (_, true, _) => ServerState::Running,
        (_, false, Some(Phase::Starting)) => ServerState::Starting,
        (_, false, Some(Phase::SignIn)) => ServerState::SignIn,
        _ if !missing.is_empty() => ServerState::NeedsSecret,
        (_, false, Some(Phase::Failed(_))) => ServerState::Failed,
        _ => ServerState::Stopped,
    };
    let detail = match (&state, &phase) {
        (ServerState::Failed, Some(Phase::Failed(message))) => Some(message.clone()),
        (ServerState::NeedsSecret, _) => Some(format!("Needs {} before it can start.", and_list(&missing))),
        (ServerState::SignIn, _) => Some("Sign in to let agents use it.".into()),
        _ => None,
    };
    let activity = g.activity(&server.id);
    let tools = list.as_ref().map_or(0, |l| l.tools.len());
    let tools_on = list.as_ref().map_or(0, |l| l.tools.iter().filter(|t| server.level(&t.name) != ToolLevel::Off).count());
    let catalog_bytes = list.as_ref().map_or(0, |l| serde_json::to_string(&listed_tools(server, l)).map(|s| s.len()).unwrap_or(0));
    ServerView {
        id: server.id.clone(),
        name: server.name.clone(),
        registry: server.registry.clone(),
        title: server.title.clone(),
        description: server.description.clone(),
        publisher: server.publisher.clone(),
        version: server.version.clone(),
        repository: server.repository.clone(),
        source_label: server.source.label(),
        source: server.source.clone(),
        remote: server.is_remote(),
        enabled: server.enabled,
        state,
        detail,
        missing,
        tools,
        tools_on,
        tools_known: list.is_some(),
        calls: stats.tools.values().map(|t| t.calls).sum(),
        last_error: stats.last_error.clone(),
        last_used_ms: activity.map(|(used, _)| used),
        started_ms: activity.map(|(_, started)| started),
        last_start_ms: stats.last_start_ms,
        idle_minutes: server.idle_minutes,
        engine: server.engine,
        sandbox: brief(g.dir(), server),
        signed_in,
        settings: settings_of(server),
        ignored: server.ignored.clone(),
        catalog_bytes,
    }
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A server with its tools, for its page.
pub fn detail(g: &Gateway, server: &Server) -> ServerDetail {
    let stats = g.stats(&server.id);
    let list = g.tools_of(&server.id);
    let tools_list = list
        .as_ref()
        .map(|l| {
            l.tools
                .iter()
                .map(|t| {
                    let s = stats.tools.get(t.name.as_ref()).cloned().unwrap_or_default();
                    let hints = t.annotations.as_ref();
                    ToolView {
                        name: t.name.to_string(),
                        full_name: format!("{}.{}", server.name, t.name),
                        title: t.title.clone().or_else(|| hints.and_then(|a| a.title.clone())),
                        description: t.description.as_deref().unwrap_or_default().to_string(),
                        level: server.level(&t.name),
                        read_only: hints.and_then(|a| a.read_only_hint).unwrap_or(false),
                        destructive: hints.and_then(|a| a.destructive_hint).unwrap_or(false),
                        calls: s.calls,
                        errors: s.errors,
                        last_ms: (s.last_ms > 0).then_some(s.last_ms),
                        average_ms: (s.calls > 0).then(|| s.total_ms / s.calls),
                        schema_bytes: serde_json::to_string(&t.input_schema).map(|j| j.len()).unwrap_or(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ServerDetail {
        server: view(g, server),
        tools_list,
        skipped: list.as_ref().map(|l| l.skipped.clone()).unwrap_or_default(),
        fetched_ms: list.as_ref().map(|l| l.fetched_ms),
    }
}

/// Every server, as the AI page lists them.
#[crate::telemetry::command]
pub async fn gateway_status(app: AppHandle) -> EngineResult<GatewayView> {
    let g = gateway(&app)?;
    if !super::on() {
        return Ok(GatewayView { on: false, servers: Vec::new(), command: crate::mcp::own_command() });
    }
    tokio::task::spawn_blocking(move || {
        let servers = g.servers();
        GatewayView { on: true, servers: servers.iter().map(|s| view(&g, s)).collect(), command: crate::mcp::own_command() }
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}

/// One server, with its tools.
#[crate::telemetry::command]
pub async fn gateway_server(app: AppHandle, id: String) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    tokio::task::spawn_blocking(move || {
        let list = g.servers();
        let server = find(&list, &id)?;
        Ok(detail(&g, server))
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
}

/// A catalog entry with the ways Quayside can run it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    #[serde(flatten)]
    pub server: CatalogServer,
    pub ways: Vec<Way>,
    /// The toolset it's already added as, when it is.
    pub added: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogView {
    pub servers: Vec<CatalogEntry>,
    pub next: Option<String>,
    /// The recommended list, rather than a search.
    pub recommended: bool,
}

fn entry(server: CatalogServer, added: &[Server]) -> CatalogEntry {
    CatalogEntry { ways: plan::ways(&server), added: added.iter().find(|a| a.registry == server.name).map(|a| a.name.clone()), server }
}

/// Searches the MCP Registry, or lists the recommended servers for an empty search.
#[crate::telemetry::command]
pub async fn gateway_catalog(app: AppHandle, query: String, cursor: Option<String>) -> EngineResult<CatalogView> {
    super::require_on()?;
    let added = load(gateway(&app)?.dir());
    let recommended = query.trim().is_empty() && cursor.is_none();
    let page = if recommended { catalog::recommended().await? } else { catalog::search(&query, cursor.as_deref()).await? };
    Ok(CatalogView { servers: page.servers.into_iter().map(|s| entry(s, &added)).collect(), next: page.next, recommended })
}

/// How a server would run on the engine in use: its own kernel through a checked runtime, or the
/// engine's with the reason.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Isolating {
    pub engine: EngineKind,
    pub isolation: IsolationKind,
    pub runtime: Option<String>,
    /// Why it would run on the engine's own kernel, when it would.
    pub plain: Option<String>,
    /// Why it can't run on this engine at all, when it can't.
    pub unsupported: Option<String>,
    /// Why a server's secrets can't reach its sandbox on this engine, when they can't.
    pub secrets: Option<String>,
}

/// The runtime a server's sandbox gets: one whose boot check passed, then one the engine reports
/// that passes a check now, then the engine's own kernel, with the reason.
async fn isolating(backend: &crate::engine::Backend, check: bool) -> Isolating {
    let engine = backend.kind;
    if backend.remote().is_some() {
        return Isolating {
            engine,
            isolation: IsolationKind::Plain,
            runtime: None,
            plain: None,
            unsupported: Some("Quayside runs MCP servers on an engine on this computer, which shares its folders and secrets with them.".into()),
            secrets: None,
        };
    }
    if engine == EngineKind::Apple {
        return Isolating { engine, isolation: IsolationKind::AppleVm, runtime: None, plain: None, unsupported: None, secrets: secrets_refusal(backend) };
    }
    if engine == EngineKind::WindowsContainers {
        return Isolating {
            engine,
            isolation: IsolationKind::Plain,
            runtime: None,
            plain: None,
            unsupported: Some(
                "MCP servers run in Linux sandboxes, and Windows containers run Windows images only. Switch to a Linux engine to add one.".into(),
            ),
            secrets: None,
        };
    }
    let offered = sandbox::isolation::isolation(backend).await.ok();
    let runtimes = offered.as_ref().map(|o| o.runtimes.clone()).unwrap_or_default();
    if let Some(r) = runtimes.iter().find(|r| r.check.as_ref().is_some_and(|c| c.ok)) {
        return Isolating { engine, isolation: r.kind, runtime: r.name.clone(), plain: None, unsupported: None, secrets: None };
    }
    if check {
        for r in &runtimes {
            if let Ok(c) = sandbox::isolation::boot_check(backend, r.name.as_deref()).await
                && c.ok
            {
                return Isolating { engine, isolation: r.kind, runtime: r.name.clone(), plain: None, unsupported: None, secrets: None };
            }
        }
    }
    let reason = match (offered.and_then(|o| o.reason), runtimes.first()) {
        (Some(reason), _) => reason,
        (None, Some(r)) if !check => format!(
            "Quayside checks {} when you add the server, and uses it if a container starts with its own kernel.",
            r.name.as_deref().unwrap_or("isolation")
        ),
        (None, Some(r)) => format!("{} is installed, but a container didn't start with its own kernel.", r.name.as_deref().unwrap_or("The runtime")),
        (None, None) => format!("{} reports no runtime that gives a container its own kernel.", engine.display_name()),
    };
    Isolating { engine, isolation: IsolationKind::Plain, runtime: None, plain: Some(reason), unsupported: None, secrets: None }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    /// How a server on this computer would run, on the engine in use.
    pub isolating: Option<Isolating>,
    /// The toolset name it would get; `name` is the registry's.
    pub toolset: String,
}

/// What adding a server would do, before you add it.
#[crate::telemetry::command]
pub async fn gateway_preview(app: AppHandle, state: State<'_, AppState>, registry: String) -> EngineResult<Preview> {
    super::require_on()?;
    let added = load(gateway(&app)?.dir());
    let server = catalog::latest(&registry).await?;
    let name = plan::short_name(&server.name, &taken(&state.data_dir(), &added));
    let isolating = match state.active() {
        Some(active) => match state.backend_for(active.kind) {
            Ok(backend) => Some(isolating(&backend, false).await),
            Err(_) => None,
        },
        None => None,
    };
    Ok(Preview { entry: entry(server, &added), isolating, toolset: name })
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewServer {
    pub registry: String,
    /// Which of its ways: its index among packages then remotes.
    pub way: usize,
    pub name: String,
    /// Values for settings that aren't secret, by setting key.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// Values for secret settings, by setting key. Saved to the credential store and dropped.
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    /// The hosts its sandbox may reach, which you may have changed from what the entry gives.
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// Checks the values you gave against the server's settings.
fn checked_values(settings: &[Setting], values: &BTreeMap<String, String>) -> EngineResult<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (key, value) in values {
        let setting = settings
            .iter()
            .find(|s| &s.key == key)
            .ok_or_else(|| EngineError::InvalidInput(format!("This server has no setting {}.", catalog::clean(key, 60))))?;
        if setting.secret {
            return Err(EngineError::InvalidInput(format!("{} is a secret: it goes to the credential store, not here.", setting.label)));
        }
        let checked = plan::checked_value(setting, value, &|p| Path::new(p).is_dir())?;
        if !checked.is_empty() {
            out.insert(key.clone(), checked);
        }
    }
    Ok(out)
}

/// Saves secret values in the server's own place in the credential store, and fills the secret
/// templates (`Bearer {token}`) whose variables now all have values.
fn save_secrets(id: &str, settings: &[Setting], values: &BTreeMap<String, String>, given: &BTreeMap<String, String>) -> EngineResult<()> {
    for (key, value) in given {
        let setting = settings
            .iter()
            .find(|s| &s.key == key && s.secret && s.asked())
            .ok_or_else(|| EngineError::InvalidInput(format!("This server has no secret {}.", catalog::clean(key, 60))))?;
        let value = value.trim();
        if value.is_empty() {
            secrets::clear(id, key);
            continue;
        }
        if value.len() > 16 << 10 || value.chars().any(char::is_control) {
            return Err(EngineError::InvalidInput(format!("{} is one line, without control characters.", setting.label)));
        }
        secrets::set(id, key, value)?;
    }
    for s in settings.iter().filter(|s| s.secret) {
        let template = match &s.target {
            Target::Env { template: Some(t), .. } | Target::Header { template: Some(t), .. } => t,
            _ => continue,
        };
        let vars = plan::template_vars(template);
        let ready = vars.iter().all(|v| {
            let key = format!("var:{}:{v}", s.key);
            settings.iter().find(|x| x.key == key).is_some_and(|x| if x.secret { secrets::saved(id, &x.key) } else { plan::value_of(x, values).is_some() })
        });
        if ready {
            secrets::set(id, &s.key, &plan::fill(template, &s.key, settings, values, &|key| secrets::value(id, key)))?;
        } else {
            secrets::clear(id, &s.key);
        }
    }
    Ok(())
}

/// What a local server's sandbox is made from: its command, environment, keys and folders.
type SandboxParts = (sandbox::Serves, Vec<sandbox::EnvPair>, Vec<String>, Vec<Share>);

/// The sandbox a local server's settings describe: its command, environment, keys and folders.
fn sandbox_parts(server: &Server) -> EngineResult<SandboxParts> {
    let command = plan::command(&server.source, &server.settings, &server.values)
        .ok_or_else(|| EngineError::InvalidInput(format!("{} doesn't run on this computer.", server.shown())))?;
    let env = plan::environment(&server.settings, &server.values).into_iter().map(|(key, value)| sandbox::EnvPair { key, value }).collect();
    let keys = plan::secret_env(&server.settings);
    if let Some(bad) = keys.iter().find(|k| !sandbox::keys::name_ok(k)) {
        return Err(EngineError::InvalidInput(format!("{} keeps a secret in {bad}, a name Quayside can't pass from the credential store.", server.shown())));
    }
    let shares = plan::folders(&server.settings, &server.values).into_iter().map(|(host, target)| Share { host, target, writable: true }).collect();
    Ok((sandbox::Serves { server: server.id.clone(), entrypoint: command.entrypoint, args: command.args, plain: None }, env, keys, shares))
}

/// Adds a server: saves its record and secrets and, for one on this computer, makes its sandbox
/// with what you approved. Nothing starts until an agent calls one of its tools.
#[crate::telemetry::command]
pub async fn gateway_add(app: AppHandle, state: State<'_, AppState>, server: NewServer) -> EngineResult<ServerView> {
    super::require_on()?;
    let g = gateway(&app)?;
    let entry = catalog::latest(&server.registry).await?;
    let local = !plan::ways(&entry).get(server.way).is_some_and(|w| w.source.is_remote());
    let backend = if local {
        let active = state.active().ok_or(EngineError::NoEngine)?;
        Some(state.backend_for(active.kind)?)
    } else {
        None
    };
    let added = add(&state.data_dir(), backend.as_ref(), &entry, server, true).await?;
    g.changed();
    Ok(view(&g, &added))
}

/// Adds a server from its catalog entry, the way it runs and your values. A local one gets its
/// sandbox on `backend`, approved as you saw it; `check` runs the engine's isolation check first
/// when it hasn't passed yet.
pub async fn add(dir: &Path, backend: Option<&crate::engine::Backend>, entry: &CatalogServer, server: NewServer, check: bool) -> EngineResult<Server> {
    let ways = plan::ways(entry);
    let way = ways.get(server.way).ok_or_else(|| EngineError::InvalidInput("Choose one of the ways this server runs.".into()))?.clone();
    if let Some(why) = &way.unsupported {
        return Err(EngineError::Unsupported(why.clone()));
    }
    let name = server.name.trim().to_string();
    if !plan::name_ok(&name) {
        return Err(EngineError::InvalidInput(
            "Name it with up to 32 lowercase letters, digits and hyphens, starting with a letter, and not one of Quayside's own toolsets.".into(),
        ));
    }
    let values = checked_values(&way.settings, &server.values)?;
    let id = new_id()?;
    let record = Server {
        id: id.clone(),
        name,
        registry: entry.name.clone(),
        title: entry.title.clone().unwrap_or_default(),
        description: entry.description.clone(),
        publisher: entry.publisher.clone(),
        version: entry.version.clone(),
        repository: entry.repository.clone(),
        source: way.source.clone(),
        settings: way.settings.clone(),
        values,
        ignored: way.ignored.clone(),
        engine: None,
        sandbox: None,
        enabled: true,
        idle_minutes: IDLE_MINUTES,
        tools: BTreeMap::new(),
        added_ms: now_ms(),
    };
    {
        let list = load(dir);
        if list.len() >= MAX_SERVERS {
            return Err(EngineError::InvalidInput(format!("Quayside keeps at most {MAX_SERVERS} MCP servers. Remove one first.")));
        }
        if list.iter().any(|s| s.name == record.name) {
            return Err(EngineError::InvalidInput(format!("There's already a server named {}.", record.name)));
        }
        if extension_named(dir, &record.name) {
            return Err(EngineError::InvalidInput(format!("The Quayside extension {} names its tools that way. Give this server another name.", record.name)));
        }
    }
    if !record.is_remote()
        && let Some(why) = backend.and_then(secrets_refusal)
        && !plan::secret_env(&record.settings).is_empty()
    {
        return Err(EngineError::Unsupported(why));
    }
    let saved = {
        let (sid, settings, values, given) = (id.clone(), record.settings.clone(), record.values.clone(), server.secrets.clone());
        tokio::task::spawn_blocking(move || save_secrets(&sid, &settings, &values, &given)).await.map_err(|e| EngineError::Io(e.to_string())).and_then(|r| r)
    };
    let added = match saved {
        Ok(()) => place(dir, backend, record, &way, &server.hosts, check).await,
        Err(e) => Err(e),
    };
    let added = match added {
        Ok(added) => added,
        Err(e) => {
            // Nothing was added, so the secrets it was given go too.
            let settings = way.settings.clone();
            let _ = tokio::task::spawn_blocking(move || settings.iter().filter(|s| s.secret).for_each(|s| secrets::clear(&id, &s.key))).await;
            return Err(e);
        }
    };
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "mcp.gateway.added",
        format_args!("Added the MCP server {}", added.name),
        &[("mcp.server", added.name.clone()), ("mcp.server.registry", added.registry.clone())],
    );
    Ok(added)
}

/// Whether an installed Quayside extension has this id, which names its toolset, so a server
/// named the same couldn't be loaded by name.
fn extension_named(dir: &Path, name: &str) -> bool {
    crate::extensions::quayside::registry::read(dir).extensions.iter().any(|e| e.id() == name)
}

/// The toolset names a new server can't have: the servers' and installed extensions' ids.
pub(super) fn taken(dir: &Path, added: &[Server]) -> Vec<String> {
    let extensions = crate::extensions::quayside::registry::read(dir).extensions;
    added.iter().map(|s| s.name.clone()).chain(extensions.iter().map(|e| e.id().to_string())).collect()
}

/// Why a server's secrets can't reach its sandbox on this engine, when they can't.
fn secrets_refusal(backend: &crate::engine::Backend) -> Option<String> {
    (backend.kind == EngineKind::Apple).then(|| {
        "Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't give a server its secrets there."
            .to_string()
    })
}

/// The rest of adding a server once its secrets are saved: for one on this computer, its sandbox,
/// approved as you saw it; then its record.
async fn place(
    dir: &Path,
    backend: Option<&crate::engine::Backend>,
    mut record: Server,
    way: &plan::Way,
    hosts: &[String],
    check: bool,
) -> EngineResult<Server> {
    if !record.is_remote() {
        let backend = backend.ok_or(EngineError::NoEngine)?;
        let how = isolating(backend, check).await;
        if let Some(why) = how.unsupported {
            return Err(EngineError::Unsupported(why));
        }
        let (mut serves, env, keys, shares) = sandbox_parts(&record)?;
        serves.plain = how.plain.clone();
        let hosts = if hosts.is_empty() { way.hosts.clone() } else { hosts.to_vec() };
        let network = if hosts.is_empty() { Network::Off } else { Network::Allow { hosts } };
        let image = record.source.image().unwrap_or_default();
        let mut new = sandbox::NewSandbox::plain(&format!("mcp {}", record.name), &image, how.runtime.as_deref(), network, shares);
        new.env = env;
        new.keys = keys;
        new.serves = Some(serves);
        let engine = backend.kind;
        let made = sandbox::change(dir, |list| {
            let mut s =
                sandbox::validate(engine, new, list, |runtime| sandbox::isolation::verified(engine, runtime).is_some(), |path| Path::new(path).is_dir())?;
            // You approved exactly this on the review before adding it.
            s.approved = Some(sandbox::fingerprint(&s));
            list.push(s.clone());
            Ok(s)
        })?;
        sandbox::note(dir, &made.id, sandbox::BY_YOU, &format!("Made it for the MCP server {}", record.name));
        record.engine = Some(engine);
        record.sandbox = Some(made.id);
    }
    let saved = record.clone();
    let added = change(dir, move |list| {
        if list.iter().any(|s| s.name == saved.name) {
            return Err(EngineError::InvalidInput(format!("There's already a server named {}.", saved.name)));
        }
        list.push(saved.clone());
        Ok(saved)
    });
    if added.is_err()
        && let Some(sid) = &record.sandbox
    {
        let _ = sandbox::change(dir, |list| {
            list.retain(|s| &s.id != sid);
            Ok(())
        });
    }
    added
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerChange {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub idle_minutes: Option<u32>,
    /// New values for settings that aren't secret; an empty value clears one.
    #[serde(default)]
    pub values: Option<BTreeMap<String, String>>,
    /// New values for secret settings; an empty value clears one.
    #[serde(default)]
    pub secrets: Option<BTreeMap<String, String>>,
    /// The hosts its sandbox may reach, in place of the ones it has; none means no network.
    #[serde(default)]
    pub hosts: Option<Vec<String>>,
}

/// Changes a server. A change to what its sandbox runs stops it, and its container is made again
/// on its next start, with what you set now.
#[crate::telemetry::command]
pub async fn gateway_update(app: AppHandle, state: State<'_, AppState>, id: String, change: ServerChange) -> EngineResult<ServerView> {
    super::require_on()?;
    let g = gateway(&app)?;
    let dir = state.data_dir();
    let before = find(&load(&dir), &id)?.clone();
    if let Some(name) = change.name.as_deref().map(str::trim)
        && name != before.name
        && (!plan::name_ok(name) || load(&dir).iter().any(|s| s.name == name) || extension_named(&dir, name))
    {
        return Err(EngineError::InvalidInput(
            "Name it with up to 32 lowercase letters, digits and hyphens, starting with a letter, and not a name another server, a Quayside extension or one of Quayside's toolsets has.".into(),
        ));
    }
    if change.idle_minutes.is_some_and(|m| !(1..=1440).contains(&m)) {
        return Err(EngineError::InvalidInput("Stop it after 1 to 1,440 minutes without a call.".into()));
    }
    let network = match &change.hosts {
        Some(_) if before.is_remote() => return Err(EngineError::InvalidInput(format!("{} runs elsewhere, so it has no sandbox to limit.", before.shown()))),
        Some(hosts) if hosts.is_empty() => Some(Network::Off),
        Some(hosts) => Some(sandbox::egress::normalize(&Network::Allow { hosts: hosts.clone() })?),
        None => None,
    };
    let mut values = before.values.clone();
    if let Some(given) = &change.values {
        for (key, value) in
            checked_values(&before.settings, &given.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect())?
        {
            values.insert(key, value);
        }
        for (key, _) in given.iter().filter(|(_, v)| v.trim().is_empty()) {
            if before.settings.iter().any(|s| &s.key == key && !s.secret && s.asked()) {
                values.remove(key);
            }
        }
    }
    if let Some(given) = change.secrets.clone() {
        let (sid, settings, kept) = (before.id.clone(), before.settings.clone(), values.clone());
        tokio::task::spawn_blocking(move || save_secrets(&sid, &settings, &kept, &given)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    } else if change.values.is_some() {
        let (sid, settings, kept) = (before.id.clone(), before.settings.clone(), values.clone());
        tokio::task::spawn_blocking(move || save_secrets(&sid, &settings, &kept, &BTreeMap::new())).await.map_err(|e| EngineError::Io(e.to_string()))??;
    }
    let after = change_server(&dir, &id, |s| {
        if let Some(name) = change.name.as_deref().map(str::trim) {
            s.name = name.to_string();
        }
        if let Some(on) = change.enabled {
            s.enabled = on;
        }
        if let Some(minutes) = change.idle_minutes {
            s.idle_minutes = minutes;
        }
        s.values = values.clone();
        Ok(())
    })?;
    let runs_differently = after.values != before.values || change.secrets.is_some() || network.is_some();
    if runs_differently || !after.enabled || after.name != before.name {
        let _ = g.stop(&before, Stopped::By(sandbox::BY_YOU)).await;
    }
    if runs_differently && !after.is_remote() {
        refit_sandbox(&state, &after, network).await?;
    }
    if after.name != before.name {
        crate::mcp::forget_scope(&app, &crate::mcp::confirm::gateway_scope(&before.name));
    }
    g.changed();
    Ok(view(&g, &after))
}

fn change_server(dir: &Path, id: &str, f: impl FnOnce(&mut Server) -> EngineResult<()>) -> EngineResult<Server> {
    change(dir, |list| {
        let s = list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That server was removed.".into()))?;
        f(s)?;
        Ok(s.clone())
    })
}

/// Gives a local server's sandbox what its settings say now, and the hosts you gave, approved since
/// you just set them, and removes its container so the next start makes it with those. A new list
/// of hosts removes its egress gateway too, which the next start makes with the new list.
async fn refit_sandbox(state: &AppState, server: &Server, network: Option<Network>) -> EngineResult<()> {
    let Some(sid) = server.sandbox.as_deref() else { return Ok(()) };
    let dir = state.data_dir();
    let (serves, env, keys, shares) = sandbox_parts(server)?;
    let network_changed = network.is_some();
    let updated = sandbox::change_one(&dir, sid, |s| {
        let plain = s.serves.as_ref().and_then(|v| v.plain.clone());
        s.serves = Some(sandbox::Serves { plain, ..serves });
        s.env = env;
        s.keys = keys;
        s.shares = shares;
        if let Some(network) = network {
            s.network = network;
        }
        s.approved = Some(sandbox::fingerprint(s));
        Ok(s.clone())
    })?;
    if let Ok(backend) = state.backend_for(updated.engine) {
        let mut names = vec![sandbox::container_name(&updated.id)];
        if network_changed {
            names.push(sandbox::gateway_name(&updated.id));
        }
        let containers = backend.containers().await?;
        for name in names {
            if containers.iter().any(|c| c.name == name) {
                backend.remove(crate::engine::ObjectType::Container, &name, true).await?;
            }
        }
    }
    sandbox::note(&dir, sid, sandbox::BY_YOU, if network_changed { "Changed the hosts the server can reach" } else { "Changed the server's settings" });
    Ok(())
}

/// Sets one tool's level, or every tool's when `tool` is empty.
#[crate::telemetry::command]
pub async fn gateway_set_tool(app: AppHandle, id: String, tool: String, level: ToolLevel) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    let known: Vec<String> = g.tools_of(&id).map(|l| l.tools.iter().map(|t| t.name.to_string()).collect()).unwrap_or_default();
    let tool = tool.trim().to_string();
    if !tool.is_empty() && !known.contains(&tool) {
        return Err(EngineError::InvalidInput(format!("This server has no tool named {}.", catalog::clean(&tool, 80))));
    }
    let after = change_server(g.dir(), &id, |s| {
        let names = if tool.is_empty() { known.clone() } else { vec![tool.clone()] };
        for name in names {
            if level == ToolLevel::Ask {
                s.tools.remove(&name);
            } else {
                s.tools.insert(name, level);
            }
        }
        Ok(())
    })?;
    g.changed();
    Ok(detail(&g, &after))
}

/// Starts a server now, rather than when an agent first calls it, so its tools are known.
#[crate::telemetry::command]
pub async fn gateway_start(app: AppHandle, id: String) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    let server = find(&g.servers(), &id)?.clone();
    if !server.enabled {
        return Err(EngineError::InvalidInput(format!("{} is off. Turn it on first.", server.shown())));
    }
    g.ensure(&server, sandbox::BY_YOU).await.map_err(|message| EngineError::Command { message, detail: None })?;
    Ok(detail(&g, &server))
}

#[crate::telemetry::command]
pub async fn gateway_stop(app: AppHandle, id: String) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    let server = find(&g.servers(), &id)?.clone();
    g.stop(&server, Stopped::By(sandbox::BY_YOU)).await?;
    Ok(detail(&g, &server))
}

/// Removes a server: stops it, deletes its sandbox and its secrets, and forgets its tools.
#[crate::telemetry::command]
pub async fn gateway_remove(app: AppHandle, state: State<'_, AppState>, id: String) -> EngineResult<()> {
    super::require_on()?;
    let g = gateway(&app)?;
    let dir = state.data_dir();
    let server = find(&load(&dir), &id)?.clone();
    let _ = g.stop(&server, Stopped::Removed).await;
    if let Some(sid) = server.sandbox.as_deref()
        && let Ok(s) = sandbox::find(&sandbox::load(&dir), sid).cloned()
    {
        if let Ok(backend) = state.backend_for(s.engine) {
            sandbox::remove(&backend, &s).await?;
        }
        sandbox::change(&dir, |list| {
            list.retain(|x| x.id != s.id);
            Ok(())
        })?;
    }
    flight::remove(&dir, server.record_id());
    let sid = server.id.clone();
    let settings = server.settings.clone();
    tokio::task::spawn_blocking(move || {
        for s in settings.iter().filter(|s| s.secret) {
            secrets::clear(&sid, &s.key);
        }
        oauth::sign_out(&sid);
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?;
    change(&dir, |list| {
        list.retain(|s| s.id != server.id);
        Ok(())
    })?;
    g.forget(&server.id);
    crate::mcp::forget_scope(&app, &crate::mcp::confirm::gateway_scope(&server.name));
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "mcp.gateway.removed",
        format_args!("Removed the MCP server {}", server.name),
        &[("mcp.server", server.name.clone())],
    );
    g.changed();
    Ok(())
}

/// Signs in to a remote server in your browser, then starts it.
#[crate::telemetry::command]
pub async fn gateway_sign_in(app: AppHandle, id: String) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    let server = find(&g.servers(), &id)?.clone();
    let Source::Remote { url } = &server.source else {
        return Err(EngineError::InvalidInput(format!("{} runs on this computer; it takes its secrets in its settings.", server.shown())));
    };
    let url = plan::remote_url(url, &server.settings, &server.values)?;
    let opener: oauth::Opener = Arc::new(|page: &str| tauri_plugin_opener::open_url(page, None::<&str>).map_err(|e| e.to_string()));
    oauth::sign_in(&server.id, &url, opener).await?;
    let _ = g.stop(&server, Stopped::By(sandbox::BY_YOU)).await;
    g.ensure(&server, sandbox::BY_YOU).await.map_err(|message| EngineError::Command { message, detail: None })?;
    Ok(detail(&g, &server))
}

#[crate::telemetry::command]
pub async fn gateway_sign_out(app: AppHandle, id: String) -> EngineResult<ServerDetail> {
    super::require_on()?;
    let g = gateway(&app)?;
    let server = find(&g.servers(), &id)?.clone();
    let _ = g.stop(&server, Stopped::By(sandbox::BY_YOU)).await;
    let sid = server.id.clone();
    tokio::task::spawn_blocking(move || oauth::sign_out(&sid)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    g.changed();
    Ok(detail(&g, &server))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightView {
    pub events: Vec<flight::Event>,
    pub summary: flight::Summary,
}

/// A server's flight record: its sandbox's, or for a remote server the gateway's own.
#[crate::telemetry::command]
pub async fn gateway_flight(app: AppHandle, id: String) -> EngineResult<FlightView> {
    super::require_on()?;
    let g = gateway(&app)?;
    let server = find(&g.servers(), &id)?.clone();
    let dir = g.dir().to_path_buf();
    tokio::task::spawn_blocking(move || {
        let events = flight::read(&dir, server.record_id());
        let summary = flight::summarize(&events);
        let start = events.len().saturating_sub(2_000);
        FlightView { events: events[start..].to_vec(), summary }
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}
