//! The MCP server for one connected agent, on the app side of the pipe. It names the agent from the
//! initialize handshake, lists the tools and resources, runs calls through `tools`, and records each
//! one in the Diagnostics call log so the user can audit what agents did.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, CompleteRequestParams, CompleteResult, CompletionInfo, ContentBlock, GetPromptRequestParams, GetPromptResponse,
        GetPromptResult, Implementation, InitializeRequestParams, InitializeResult, JsonObject, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
        PaginatedRequestParams, ProgressNotificationParam, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ResourceContents, ResourceUpdatedNotificationParam,
        ServerCapabilities, ServerConfig, SubscribeRequestParams, UnsubscribeRequestParams,
    },
    service::RequestContext,
};
use serde_json::{Value, json};

use super::{
    apps,
    confirm::Grants,
    prompts, redact,
    tools::{self, Consent, Ctx, Host},
};
use crate::{
    locks::LockExt,
    telemetry::{self, Call, CallKind, Outcome},
};

const INSTRUCTIONS: &str = "Quayside manages Linux containers on the engine the user chose in Quayside: WSL Containers, Docker Engine or Podman. \
Every tool works on that active engine; get_engines says which it is. You start with the core tools; load_toolset adds the rest by group (apps, images, builds, network, system, sandbox, craft). get_insights lists what Quayside's own checks noticed, a good start when asked what's wrong. Read tools answer right away. \
Tools that change something wait until the user allows them in Quayside's own window; if they decline, or don't answer within 2 minutes, \
the tool says so and nothing happens, so don't retry on your own. Environment values and other secrets are masked in results.";

const SANDBOX_INSTRUCTIONS: &str = "The user handed you one sandbox in Quayside: a Linux environment with its own kernel that reaches only the hosts and folders they allowed. \
get_sandbox says what it can reach and whether it's running; start_sandbox and stop_sandbox start and stop it; exec_in_sandbox runs one command in it at a time; \
expose_port opens a server in it on 127.0.0.1; get_flight_record lists what ran and what it reached. \
These tools work on that sandbox only and take no sandbox name. Files stay on its disk between commands. A host it can't reach is refused; the user can allow it in Quayside. If the user revokes your access, calls fail and say so.";

/// Added for a `--gateway` connection.
const GATEWAY_INSTRUCTIONS: &str = " The user also added third-party MCP servers to Quayside's gateway: load_toolset lists each by its name, and its tools are <server>.<tool>. \
A server starts on its first call, which can take a moment. Each tool is off, asks the user first, or runs, as the user chose in Quayside.";

/// What a connection's client calls itself, made safe to show: no control characters, not too long.
pub fn display_name(name: &str, title: Option<&str>) -> String {
    let raw = title.filter(|t| !t.trim().is_empty()).unwrap_or(name);
    let clean: String = raw.chars().filter(|c| !c.is_control() && !('\u{202a}'..='\u{202e}').contains(c) && !('\u{2066}'..='\u{2069}').contains(c)).take(60).collect();
    let clean = clean.trim();
    if clean.is_empty() { "An MCP client".into() } else { clean.to_string() }
}

/// Told the client's name once its handshake arrives.
pub type OnNamed = Arc<dyn Fn(u64, &str) + Send + Sync>;

/// One agent connection.
pub struct Session {
    host: Arc<dyn Host>,
    id: u64,
    grants: Arc<Mutex<Grants>>,
    on_named: OnNamed,
    /// Resource URIs the agent subscribed to, and whether the task telling it about changes runs.
    subscribed: Arc<Mutex<std::collections::BTreeSet<String>>>,
    watching: Arc<std::sync::atomic::AtomicBool>,
    /// The one sandbox a handed-off connection may use; it sees nothing else.
    bound: Option<Arc<tools::Bound>>,
    /// The toolsets this connection lists besides the core tools.
    loaded: Arc<Mutex<Vec<&'static str>>>,
    /// The Quayside extensions' toolsets it lists.
    extensions: Arc<Mutex<tools::ExtLoaded>>,
    /// Whether it asked for the gateway's servers (`quayside mcp --gateway`).
    gateway: bool,
    /// The gateway servers whose toolsets it loaded, by name.
    servers: Arc<Mutex<Vec<String>>>,
    /// Every server's tools from the start, with `--all-tools`.
    all_servers: bool,
}

impl Session {
    pub fn new(host: Arc<dyn Host>, id: u64, on_named: OnNamed) -> Self {
        Self {
            host,
            id,
            grants: Arc::default(),
            on_named,
            subscribed: Arc::default(),
            watching: Arc::default(),
            bound: None,
            loaded: Arc::default(),
            extensions: Arc::default(),
            gateway: false,
            servers: Arc::default(),
            all_servers: false,
        }
    }

    /// A connection whose agent asked for every tool from the start (`quayside mcp --all-tools`).
    pub fn with_all_tools(mut self) -> Self {
        *self.loaded.lock_safe() = tools::TOOLSETS.iter().map(|t| t.name).collect();
        self.extensions.lock_safe().all = true;
        self.all_servers = self.gateway;
        self
    }

    /// A connection that offers the gateway's servers too (`quayside mcp --gateway`).
    pub fn with_gateway(mut self, on: bool) -> Self {
        self.gateway = on;
        self
    }

    /// Lists more toolsets. True when that changed the list.
    fn load(&self, sets: &[&'static str], extensions: &[tools::extensions::Offer]) -> bool {
        let mut loaded = self.loaded.lock_safe();
        let before = loaded.len();
        for set in sets {
            if !loaded.contains(set) {
                loaded.push(set);
            }
        }
        let mut ext = self.extensions.lock_safe();
        let ext_before = ext.ids.len();
        for offer in extensions {
            if !ext.has(&offer.id) {
                ext.ids.push(offer.id.clone());
            }
        }
        loaded.len() != before || ext.ids.len() != ext_before
    }

    /// A connection that presented a sandbox's hand-off key.
    pub fn bound_to(host: Arc<dyn Host>, id: u64, on_named: OnNamed, bound: tools::Bound) -> Self {
        Self { bound: Some(Arc::new(bound)), ..Self::new(host, id, on_named) }
    }

    fn ctx(&self, context: &RequestContext<RoleServer>) -> Ctx {
        let client = context.peer.peer_info().map(|info| display_name(&info.client_info.name, info.client_info.title.as_deref())).unwrap_or_else(|| display_name("", None));
        Ctx { host: self.host.clone(), session: self.id, client, grants: self.grants.clone(), progress: progress(context), bound: self.bound.clone() }
    }

    fn refuse_unbound(&self) -> Result<(), McpError> {
        if self.bound.is_some() {
            return Err(McpError::invalid_params("This connection can only use the sandbox it was handed.", None));
        }
        Ok(())
    }

    /// What this connection lists now.
    fn listing(&self) -> Vec<rmcp::model::Tool> {
        let (loaded, extensions, servers) = (self.loaded.lock_safe().clone(), self.extensions.lock_safe().clone(), self.servers.lock_safe().clone());
        listing(self.host.as_ref(), &loaded, &extensions, self.gateway, &servers, self.all_servers)
    }
}

/// A connection's tools: the core ones, its loaded toolsets and the extensions' it loaded and, for a
/// `--gateway` one, the gateway's servers it loaded, with load_toolset offering the rest.
fn listing(
    host: &dyn Host,
    loaded: &[&'static str],
    extensions: &tools::ExtLoaded,
    gateway: bool,
    servers: &[String],
    all_servers: bool,
) -> Vec<rmcp::model::Tool> {
    if !gateway {
        return tools::listed_catalog_with(loaded, extensions, &[]);
    }
    let offered: Vec<(String, String)> =
        if all_servers { Vec::new() } else { tools::gateway::offered(host).into_iter().filter(|(name, _)| !servers.contains(name)).collect() };
    let mut list = tools::listed_catalog_with(loaded, extensions, &offered);
    list.extend(tools::gateway::listed(host, servers, all_servers));
    list
}

/// Progress notifications for the call, when the agent asked for them, so it knows a call is
/// waiting on the user rather than stuck. Each one is sent before the call goes on.
fn progress(context: &RequestContext<RoleServer>) -> tools::Progress {
    let Some(token) = context.meta.get_progress_token() else {
        return Arc::new(|_| Box::pin(async {}));
    };
    let peer = context.peer.clone();
    let step = Arc::new(AtomicU64::new(0));
    Arc::new(move |message: String| {
        let (peer, token) = (peer.clone(), token.clone());
        let progress = step.fetch_add(1, Ordering::Relaxed) as f64 + 1.0;
        Box::pin(async move {
            let notice = peer.notify_progress(ProgressNotificationParam::new(token, progress).with_message(message));
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), notice).await;
        })
    })
}

/// Whether the agent's host renders MCP Apps views; only then do tools point at them.
fn shows_views(context: &RequestContext<RoleServer>) -> bool {
    context.peer.peer_info().is_some_and(|info| apps::supported(&info.capabilities))
}

/// Arguments as the call log shows them: compact, secrets masked, cut short.
fn shown_args(args: Option<&JsonObject>) -> String {
    let mut value = Value::Object(args.cloned().unwrap_or_default());
    redact::json(&mut value);
    let mut text = value.to_string();
    if text.len() > 300 {
        let mut end = 300;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

fn record(operation: String, detail: String, scope: &telemetry::Scope, result: &Result<String, String>, consent: Option<Consent>) {
    if let Some(consent) = consent {
        let level = if matches!(consent, Consent::Denied | Consent::TimedOut) { telemetry::Level::Warn } else { telemetry::Level::Info };
        telemetry::event(
            level,
            "mcp.consent",
            format_args!("{operation}: {}", consent.label()),
            &[("mcp.tool", operation.clone()), ("mcp.consent", consent.label().to_string())],
        );
    }
    scope.record(audit(operation, detail, scope.started, result, consent));
}

/// One call as the Diagnostics call log shows it: a denial is the user's answer, not a failure.
fn audit(operation: String, detail: String, started: (u64, std::time::Instant), result: &Result<String, String>, consent: Option<Consent>) -> Call {
    let outcome = match (result, consent) {
        (Ok(_), _) => Outcome::Ok,
        (Err(_), Some(Consent::Denied | Consent::ReadOnly)) => Outcome::Rejected,
        (Err(_), Some(Consent::TimedOut)) => Outcome::TimedOut,
        (Err(_), _) => Outcome::Error,
    };
    Call {
        id: 0,
        at: started.0,
        kind: CallKind::Mcp,
        operation,
        detail,
        duration_ms: started.1.elapsed().as_millis() as u64,
        outcome,
        status: consent.map(|c| c.label().to_string()),
        error: result.as_ref().err().map(|e| e.chars().take(300).collect()),
        output: result.as_ref().err().filter(|e| e.chars().count() > 300).and_then(|e| crate::telemetry::output_text(e)),
        trace: None,
        background: false,
    }
}

impl Session {
    /// load_toolset: lists the toolsets, tells the agent its list changed, and returns their tools
    /// in full so an agent that doesn't refresh its list can still call them. On a `--gateway`
    /// connection a name may also be a server's, whose tools are read from its last start, or by
    /// starting it when Quayside doesn't know them yet.
    async fn load_toolset(&self, args: Option<&JsonObject>, context: &RequestContext<RoleServer>) -> CallToolResult {
        let ctx = self.ctx(context);
        let detail = format!("{} · {} {}", ctx.client, tools::LOAD_TOOLSET, shown_args(args));
        let scope = telemetry::Scope::begin();
        let asked: Vec<String> = args
            .and_then(|a| a.get("toolsets"))
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let (servers, ours): (Vec<String>, Vec<String>) =
            asked.into_iter().partition(|name| self.gateway && tools::gateway::is_server(self.host.as_ref(), name));
        let result = async {
            let mut reply = json!({ "loaded": [], "tools": [] });
            let mut changed = false;
            if !ours.is_empty() || servers.is_empty() {
                let mut own = args.cloned().unwrap_or_default();
                own.insert("toolsets".into(), json!(ours));
                let (sets, extensions) = tools::toolset_args_all(Some(&own))?;
                let names: Vec<&'static str> = sets.iter().map(|t| t.name).collect();
                changed |= self.load(&names, &extensions);
                reply = serde_json::from_str(&tools::loaded_reply_with(&sets, &extensions)).unwrap_or(reply);
            }
            if !servers.is_empty() {
                let found = scope.run(Box::pin(tools::gateway::load(&ctx, &servers))).await?;
                let mut loaded = self.servers.lock_safe();
                for name in &servers {
                    if !loaded.contains(name) {
                        loaded.push(name.clone());
                        changed = true;
                    }
                }
                drop(loaded);
                if let Some(names) = reply["loaded"].as_array_mut() {
                    names.extend(servers.iter().map(|s| json!(s)));
                }
                if let Some(tools) = reply["tools"].as_array_mut() {
                    tools.extend(found);
                }
            }
            Ok::<_, String>((changed, reply.to_string()))
        }
        .await;
        if let Ok((true, _)) = result {
            notify_list_changed(context).await;
        }
        let result = result.map(|(_, text)| text);
        record(format!("MCP · {}", tools::LOAD_TOOLSET), detail, &scope, &result, None);
        match result {
            Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        }
    }

    /// A gateway server's tool, `<server>.<tool>`, on a `--gateway` connection.
    async fn gateway_call(&self, name: &str, arguments: Option<JsonObject>, context: &RequestContext<RoleServer>) -> CallToolResult {
        let ctx = self.ctx(context);
        let args = shown_args(arguments.as_ref());
        let (server, tool) = name.split_once('.').unwrap_or((name, ""));
        let scope = telemetry::Scope::begin();
        let (result, consent) = scope.run(Box::pin(tools::gateway::call(&ctx, server, tool, arguments))).await;
        let detail = tools::gateway::masked(self.host.as_ref(), server, &format!("{} · {name} {args}", ctx.client));
        let logged = match &result {
            Ok(r) if r.is_error == Some(true) => {
                Err(r.content.iter().find_map(|c| c.as_text().map(|t| t.text.clone())).unwrap_or_else(|| "The tool said it failed.".into()))
            }
            Ok(_) => Ok(String::new()),
            Err(e) => Err(e.clone()),
        };
        record(format!("MCP · {name}"), detail, &scope, &logged, consent);
        match result {
            Ok(result) => result,
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        }
    }
}

/// Tells the agent to fetch tools/list again. One that doesn't listen still gets the tools in the reply.
async fn notify_list_changed(context: &RequestContext<RoleServer>) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), context.peer.notify_tool_list_changed()).await;
}

/// Tells the agent its tool list changed when a Labs feature with tools turns on or off, a Quayside
/// extension with tools is installed, removed, turned on or off, or, for a `--gateway` connection,
/// a server it can load or its tools change. It ends once the agent has gone, which it notices at
/// the next change.
async fn follow_changes(
    peer: rmcp::Peer<RoleServer>,
    names: impl Fn() -> Vec<String> + Send + 'static,
    mut gateway: Option<tokio::sync::watch::Receiver<u64>>,
) {
    let mut labs = crate::features::subscribe();
    let mut installed = crate::extensions::quayside::registry::subscribe();
    let mut listed = names();
    loop {
        let alive = match gateway.as_mut() {
            Some(g) => tokio::select! {
                labs_changed = labs.changed() => labs_changed.is_ok(),
                installed_changed = installed.changed() => installed_changed.is_ok(),
                gateway_changed = g.changed() => gateway_changed.is_ok(),
            },
            None => tokio::select! {
                labs_changed = labs.changed() => labs_changed.is_ok(),
                installed_changed = installed.changed() => installed_changed.is_ok(),
            },
        };
        if !alive || peer.is_transport_closed() {
            return;
        }
        let now = names();
        if now != listed {
            listed = now;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), peer.notify_tool_list_changed()).await;
        }
    }
}

impl ServerHandler for Session {
    fn get_info(&self) -> ServerConfig {
        let instructions = match (&self.bound, self.gateway) {
            (Some(_), _) => SANDBOX_INSTRUCTIONS.to_string(),
            (None, true) => format!("{INSTRUCTIONS}{GATEWAY_INSTRUCTIONS}"),
            (None, false) => INSTRUCTIONS.to_string(),
        };
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_tool_list_changed().enable_resources().enable_resources_subscribe().enable_prompts().enable_completions().build())
            .with_server_info(Implementation::new("quayside", env!("CARGO_PKG_VERSION")).with_title("Quayside"))
            .with_instructions(instructions)
    }

    async fn initialize(&self, request: InitializeRequestParams, context: RequestContext<RoleServer>) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        let agent = display_name(&request.client_info.name, request.client_info.title.as_deref());
        telemetry::event(
            telemetry::Level::Info,
            "mcp.agent_connected",
            format_args!("{agent} connected"),
            &[
                ("mcp.client", request.client_info.name.clone()),
                ("mcp.client.version", request.client_info.version.clone()),
                ("mcp.session", self.id.to_string()),
            ],
        );
        (self.on_named)(self.id, &agent);
        let gateway = if self.gateway { self.host.gateway().map(|g| g.subscribe()) } else { None };
        if self.bound.is_none() && (!tools::LABS.is_empty() || gateway.is_some()) {
            let (host, loaded, extensions, servers) = (self.host.clone(), self.loaded.clone(), self.extensions.clone(), self.servers.clone());
            let (on, all) = (self.gateway, self.all_servers);
            let names = move || {
                let (loaded, extensions, servers) = (loaded.lock_safe().clone(), extensions.lock_safe().clone(), servers.lock_safe().clone());
                listing(host.as_ref(), &loaded, &extensions, on, &servers, all).into_iter().map(|t| t.name.to_string()).collect::<Vec<_>>()
            };
            tokio::spawn(follow_changes(context.peer.clone(), names, gateway));
        }
        self.negotiate_initialize(&request)
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListToolsResult, McpError> {
        if self.bound.is_some() {
            return Ok(ListToolsResult::with_all_items(tools::bound_catalog()));
        }
        let tools = self.listing();
        Ok(ListToolsResult::with_all_items(if shows_views(&context) { apps::decorate(tools) } else { tools }))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        if name == tools::LOAD_TOOLSET && self.bound.is_none() {
            return Ok(self.load_toolset(request.arguments.as_ref(), &context).await.into());
        }
        // Quayside's own tools and extensions' have no dots: a dotted name is a gateway server's tool.
        if self.gateway && self.bound.is_none() && name.contains('.') {
            return Ok(self.gateway_call(&name, request.arguments, &context).await.into());
        }
        let known = tools::spec(&name).is_some() || (self.bound.is_none() && tools::extensions::owns(&name));
        if !known || (self.bound.is_some() && !tools::BOUND_TOOLS.contains(&name.as_str())) {
            return Err(McpError::invalid_params(format!("Quayside has no tool named {name}."), None));
        }
        let ctx = self.ctx(&context);
        let detail = format!("{} · {name} {}", ctx.client, shown_args(request.arguments.as_ref()));
        let scope = telemetry::Scope::begin();
        let outcome = scope.run(tools::call(&ctx, &name, request.arguments)).await;
        record(format!("MCP · {name}"), detail, &scope, &outcome.result, outcome.consent);
        Ok(match outcome.result {
            Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        }
        .into())
    }

    async fn list_resources(&self, _request: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListResourcesResult, McpError> {
        if self.bound.is_some() {
            return Ok(ListResourcesResult::with_all_items(Vec::new()));
        }
        let mut resources = tools::resources();
        if shows_views(&context) {
            resources.extend(apps::resources());
        }
        Ok(ListResourcesResult::with_all_items(resources))
    }

    async fn list_resource_templates(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult::with_all_items(if self.bound.is_some() { Vec::new() } else { tools::templates() }))
    }

    async fn read_resource(&self, request: ReadResourceRequestParams, context: RequestContext<RoleServer>) -> Result<ReadResourceResponse, McpError> {
        self.refuse_unbound()?;
        let uri = request.uri;
        if let Some(view) = apps::read(&uri) {
            return Ok(ReadResourceResult::new(vec![view]).into());
        }
        let Some((tool, args)) = tools::resource_call(&uri) else {
            return Err(McpError::resource_not_found(format!("Quayside has no resource at {uri}."), None));
        };
        let ctx = self.ctx(&context);
        let shown: String = uri.chars().take(200).collect();
        let scope = telemetry::Scope::begin();
        let result = scope.run(tools::read(&ctx, tool, args)).await;
        record(format!("MCP · {tool}"), format!("{} · read {shown}", ctx.client), &scope, &result, None);
        match result {
            Ok(text) => Ok(ReadResourceResult::new(vec![ResourceContents::text(text, uri).with_mime_type("application/json")]).into()),
            Err(message) => Err(McpError::internal_error(message, None)),
        }
    }

    #[allow(deprecated)]
    async fn subscribe(&self, request: SubscribeRequestParams, context: RequestContext<RoleServer>) -> Result<(), McpError> {
        self.refuse_unbound()?;
        if tools::resource_call(&request.uri).is_none() {
            return Err(McpError::invalid_params(format!("Quayside has no resource at {}.", request.uri.chars().take(200).collect::<String>()), None));
        }
        let mut subscribed = self.subscribed.lock_safe();
        if subscribed.len() >= MAX_SUBSCRIPTIONS && !subscribed.contains(&request.uri) {
            return Err(McpError::invalid_params(format!("An agent can follow at most {MAX_SUBSCRIPTIONS} resources."), None));
        }
        subscribed.insert(request.uri);
        drop(subscribed);
        if !self.watching.swap(true, Ordering::SeqCst) {
            tokio::spawn(watch(self.host.clone(), self.subscribed.clone(), self.watching.clone(), context.peer.clone()));
        }
        Ok(())
    }

    #[allow(deprecated)]
    async fn unsubscribe(&self, request: UnsubscribeRequestParams, _context: RequestContext<RoleServer>) -> Result<(), McpError> {
        self.subscribed.lock_safe().remove(&request.uri);
        Ok(())
    }

    async fn list_prompts(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(if self.bound.is_some() { Vec::new() } else { prompts::catalog() }))
    }

    async fn get_prompt(&self, request: GetPromptRequestParams, context: RequestContext<RoleServer>) -> Result<GetPromptResponse, McpError> {
        self.refuse_unbound()?;
        let ctx = self.ctx(&context);
        let name = request.name.clone();
        let shown = if prompts::spec(&name).is_some() { name.as_str() } else { "(unknown)" };
        let detail = format!("{} · prompt {shown} {}", ctx.client, shown_args(request.arguments.as_ref()));
        let scope = telemetry::Scope::begin();
        // Boxed: gathering a prompt's facts is a large future, too large for a runtime thread's stack in debug builds.
        let result = scope.run(Box::pin(prompts::get(ctx.host.as_ref(), &name, request.arguments))).await.map_err(|e| redact::line(&e.to_string()));
        // The assist's instructions name tools outside the core set; list them before the agent reads it.
        if result.is_ok()
            && let Some(spec) = prompts::spec(&name)
            && self.load(spec.toolsets, &[])
        {
            notify_list_changed(&context).await;
        }
        let logged = result.as_ref().map(|_| String::new()).map_err(|e| e.clone());
        record(format!("MCP · prompt {shown}"), detail, &scope, &logged, None);
        match result {
            Ok((description, message)) => Ok(GetPromptResult::new(vec![message]).with_description(description).into()),
            Err(message) => Err(McpError::invalid_params(message, None)),
        }
    }

    async fn complete(&self, request: CompleteRequestParams, context: RequestContext<RoleServer>) -> Result<CompleteResult, McpError> {
        if self.bound.is_some() {
            return CompletionInfo::new(Vec::new()).map(CompleteResult::new).map_err(|e| McpError::internal_error(e, None));
        }
        let ctx = self.ctx(&context);
        let values = Box::pin(prompts::complete(ctx.host.as_ref(), &request.argument.name, &request.argument.value)).await;
        CompletionInfo::new(values).map(CompleteResult::new).map_err(|e| McpError::internal_error(e, None))
    }
}

/// The most resources one agent follows.
const MAX_SUBSCRIPTIONS: usize = 100;
/// Changes are gathered this long before the agent hears of them, so a burst is one notice per resource.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

/// Tells the agent which subscribed resources changed, from the active engine's events, until it
/// disconnects or follows nothing.
async fn watch(host: Arc<dyn Host>, subscribed: Arc<Mutex<std::collections::BTreeSet<String>>>, watching: Arc<std::sync::atomic::AtomicBool>, peer: rmcp::Peer<RoleServer>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut events = super::events::subscribe();
    loop {
        let mut changed = std::collections::BTreeSet::new();
        let mut first = true;
        loop {
            let next = if first { events.recv().await } else {
                match tokio::time::timeout(SETTLE, events.recv()).await {
                    Ok(next) => next,
                    Err(_) => break,
                }
            };
            first = false;
            let followed = subscribed.lock_safe().clone();
            match next {
                Ok(event) if Some(event.engine) == host.active() => changed.extend(followed.into_iter().filter(|uri| super::events::affects(&event, uri))),
                Ok(_) => {}
                // Missed some: anything may have changed.
                Err(RecvError::Lagged(_)) => changed.extend(followed),
                Err(RecvError::Closed) => {
                    watching.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }
        for uri in changed {
            if peer.notify_resource_updated(ResourceUpdatedNotificationParam::new(uri)).await.is_err() {
                watching.store(false, Ordering::SeqCst);
                return;
            }
        }
        if subscribed.lock_safe().is_empty() {
            watching.store(false, Ordering::SeqCst);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::display_name;

    #[test]
    fn client_names_are_safe_to_show() {
        assert_eq!(display_name("vscode", Some("Visual Studio Code")), "Visual Studio Code");
        assert_eq!(display_name("claude-ai", None), "claude-ai");
        assert_eq!(display_name("  ", Some("")), "An MCP client");
        assert_eq!(display_name("evil\u{202e}edoc\n", None), "eviledoc");
        assert_eq!(display_name(&"x".repeat(500), None).len(), 60);
    }

    #[test]
    fn the_call_log_records_who_asked_and_what_the_user_answered() {
        use super::{Consent, Outcome, audit};
        let started = crate::telemetry::start();
        let denied = audit("MCP · pull_image".into(), "Test Agent · pull_image {}".into(), started, &Err("declined".into()), Some(Consent::Denied));
        assert_eq!(denied.kind, crate::telemetry::CallKind::Mcp);
        assert_eq!((denied.outcome, denied.status.as_deref()), (Outcome::Rejected, Some("Denied by you")));
        let late = audit("MCP · stop_container".into(), String::new(), started, &Err("late".into()), Some(Consent::TimedOut));
        assert_eq!(late.outcome, Outcome::TimedOut);
        let allowed = audit("MCP · stop_container".into(), String::new(), started, &Ok("Stopped web.".into()), Some(Consent::AllowedForSession));
        assert_eq!((allowed.outcome, allowed.status.as_deref(), allowed.error), (Outcome::Ok, Some("Allowed for this session"), None));
        let policy = audit("MCP · stop_container".into(), String::new(), started, &Ok("Stopped web.".into()), Some(Consent::Policy));
        assert_eq!((policy.outcome, policy.status.as_deref()), (Outcome::Ok, Some("Allowed by your policy")));
        let read_only = audit("MCP · stop_container".into(), String::new(), started, &Err("read only".into()), Some(Consent::ReadOnly));
        assert_eq!((read_only.outcome, read_only.status.as_deref()), (Outcome::Rejected, Some("Refused by your policy")));
        let read = audit("MCP · list_images".into(), String::new(), started, &Err("x".repeat(1000)), None);
        assert_eq!((read.outcome, read.status, read.error.map(|e| e.len())), (Outcome::Error, None, Some(300)));
    }
}
