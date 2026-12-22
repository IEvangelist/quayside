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
        PaginatedRequestParams, ProgressNotificationParam, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ResourceContents, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
};
use serde_json::Value;

use super::{
    confirm::Grants,
    prompts, redact,
    tools::{self, Consent, Ctx, Host},
};
use crate::telemetry::{self, Call, CallKind, Outcome};

const INSTRUCTIONS: &str = "Quayside manages Linux containers on the engine the user chose in Quayside: WSL Containers, Docker Engine or Podman. \
Every tool works on that active engine; get_engines says which it is. get_insights lists what Quayside's own checks noticed, a good start when asked what's wrong. Read tools answer right away. \
Tools that change something wait until the user allows them in Quayside's own window; if they decline, or don't answer within 2 minutes, \
the tool says so and nothing happens, so don't retry on your own. Environment values and other secrets are masked in results.";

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
}

impl Session {
    pub fn new(host: Arc<dyn Host>, id: u64, on_named: OnNamed) -> Self {
        Self { host, id, grants: Arc::default(), on_named }
    }

    fn ctx(&self, context: &RequestContext<RoleServer>) -> Ctx {
        let client = context.peer.peer_info().map(|info| display_name(&info.client_info.name, info.client_info.title.as_deref())).unwrap_or_else(|| display_name("", None));
        Ctx { host: self.host.clone(), session: self.id, client, grants: self.grants.clone(), progress: progress(context) }
    }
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

fn record(operation: String, detail: String, started: (u64, std::time::Instant), result: &Result<String, String>, consent: Option<Consent>) {
    telemetry::record(audit(operation, detail, started, result, consent));
}

/// One call as the Diagnostics call log shows it: a denial is the user's answer, not a failure.
fn audit(operation: String, detail: String, started: (u64, std::time::Instant), result: &Result<String, String>, consent: Option<Consent>) -> Call {
    let outcome = match (result, consent) {
        (Ok(_), _) => Outcome::Ok,
        (Err(_), Some(Consent::Denied)) => Outcome::Rejected,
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
    }
}

impl ServerHandler for Session {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_resources().enable_prompts().enable_completions().build())
            .with_server_info(Implementation::new("quayside", env!("CARGO_PKG_VERSION")).with_title("Quayside"))
            .with_instructions(INSTRUCTIONS)
    }

    async fn initialize(&self, request: InitializeRequestParams, context: RequestContext<RoleServer>) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        (self.on_named)(self.id, &display_name(&request.client_info.name, request.client_info.title.as_deref()));
        self.negotiate_initialize(&request)
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tools::catalog()))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        if tools::spec(&name).is_none() {
            return Err(McpError::invalid_params(format!("Quayside has no tool named {name}."), None));
        }
        let ctx = self.ctx(&context);
        let detail = format!("{} · {name} {}", ctx.client, shown_args(request.arguments.as_ref()));
        let started = telemetry::start();
        let outcome = tools::call(&ctx, &name, request.arguments).await;
        record(format!("MCP · {name}"), detail, started, &outcome.result, outcome.consent);
        Ok(match outcome.result {
            Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        }
        .into())
    }

    async fn list_resources(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(tools::resources()))
    }

    async fn list_resource_templates(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult::with_all_items(tools::templates()))
    }

    async fn read_resource(&self, request: ReadResourceRequestParams, context: RequestContext<RoleServer>) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        let Some((tool, args)) = tools::resource_call(&uri) else {
            return Err(McpError::resource_not_found(format!("Quayside has no resource at {uri}."), None));
        };
        let ctx = self.ctx(&context);
        let shown: String = uri.chars().take(200).collect();
        let started = telemetry::start();
        let result = tools::read(&ctx, tool, args).await;
        record(format!("MCP · {tool}"), format!("{} · read {shown}", ctx.client), started, &result, None);
        match result {
            Ok(text) => Ok(ReadResourceResult::new(vec![ResourceContents::text(text, uri).with_mime_type("application/json")]).into()),
            Err(message) => Err(McpError::internal_error(message, None)),
        }
    }

    async fn list_prompts(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(prompts::catalog()))
    }

    async fn get_prompt(&self, request: GetPromptRequestParams, context: RequestContext<RoleServer>) -> Result<GetPromptResponse, McpError> {
        let ctx = self.ctx(&context);
        let name = request.name.clone();
        let shown = if prompts::spec(&name).is_some() { name.as_str() } else { "(unknown)" };
        let detail = format!("{} · prompt {shown} {}", ctx.client, shown_args(request.arguments.as_ref()));
        let started = telemetry::start();
        // Boxed: gathering a prompt's facts is a large future, too large for a runtime thread's stack in debug builds.
        let result = Box::pin(prompts::get(ctx.host.as_ref(), &name, request.arguments)).await.map_err(|e| redact::line(&e.to_string()));
        let logged = result.as_ref().map(|_| String::new()).map_err(|e| e.clone());
        record(format!("MCP · prompt {shown}"), detail, started, &logged, None);
        match result {
            Ok((description, message)) => Ok(GetPromptResult::new(vec![message]).with_description(description).into()),
            Err(message) => Err(McpError::invalid_params(message, None)),
        }
    }

    async fn complete(&self, request: CompleteRequestParams, context: RequestContext<RoleServer>) -> Result<CompleteResult, McpError> {
        let ctx = self.ctx(&context);
        let values = Box::pin(prompts::complete(ctx.host.as_ref(), &request.argument.name, &request.argument.value)).await;
        CompletionInfo::new(values).map(CompleteResult::new).map_err(|e| McpError::internal_error(e, None))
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
        let read = audit("MCP · list_images".into(), String::new(), started, &Err("x".repeat(1000)), None);
        assert_eq!((read.outcome, read.status, read.error.map(|e| e.len())), (Outcome::Error, None, Some(300)));
    }
}
