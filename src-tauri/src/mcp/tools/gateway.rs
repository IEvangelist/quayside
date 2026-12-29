//! The gateway in an agent's session. A connection made with `quayside mcp --gateway` gets each
//! enabled server as a toolset named after it, whose tools are `<server>.<tool>`. Every call goes
//! through the tool's level (`policy::decide_tool`): Off refuses it without asking and without
//! reaching the server, Ask First asks you in Quayside under the server's own grant scope
//! (`mcp:<server>`), and Allow runs it. The server starts when its first call arrives.
//!
//! Also the gateway's own tools, which any agent gets once the flag is on: the servers you added,
//! and a search of the MCP Registry for servers to suggest.

use rmcp::model::{CallToolResult, JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Asking, Consent, Ctx, Host, Stop, confirm_with_user, visible};
use crate::{
    engine::model::EngineKind,
    gateway::{self, Server, commands, runtime::ToolList},
    mcp::{
        confirm::{self, PromptServer},
        policy::{self, ToolLevel, Verdict},
        redact,
    },
};

/// The most of an agent's arguments the confirmation shows.
const SHOWN_ARGUMENTS: usize = 2_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchArgs {
    query: String,
    cursor: Option<String>,
}

fn host_gateway(ctx: &Ctx) -> Result<std::sync::Arc<gateway::Gateway>, Stop> {
    let g = ctx.host.gateway().ok_or_else(|| Stop::Invalid("Quayside's MCP gateway isn't ready yet.".into()))?;
    if !g.on() {
        return Err(Stop::Invalid(crate::features::refusal(crate::features::FeatureId::McpGateway)));
    }
    Ok(g)
}

/// The gateway when it's on.
fn gateway_on(host: &dyn Host) -> Option<std::sync::Arc<gateway::Gateway>> {
    host.gateway().filter(|g| g.on())
}

/// list_mcp_servers: each server, its state and tools, from Quayside's own records.
pub(super) fn list(ctx: &Ctx) -> Result<Value, Stop> {
    let g = host_gateway(ctx)?;
    let servers: Vec<Value> = g
        .servers()
        .iter()
        .map(|s| {
            let view = commands::view(&g, s);
            json!({
                "toolset": s.name,
                "title": s.title,
                "publisher": s.publisher,
                "registry": s.registry,
                "runs": if s.is_remote() { "remote" } else { "in a sandbox on this computer" },
                "state": view.state,
                "detail": view.detail,
                "tools": view.tools_on,
                "toolsKnown": view.tools_known,
                "calls": view.calls,
                "lastError": view.last_error.map(|e| e.message),
            })
        })
        .collect();
    Ok(json!({
        "servers": servers,
        "note": "Connected with quayside mcp --gateway, load a server's toolset by its name with load_toolset; its tools are <toolset>.<tool>. Without --gateway, they aren't offered here.",
    }))
}

/// search_mcp_registry: servers the user could add, in a few words each.
pub(super) async fn search(ctx: &Ctx, a: SearchArgs) -> Result<Value, Stop> {
    host_gateway(ctx)?;
    if a.query.trim().is_empty() {
        return Err(Stop::Invalid("Give words to search for, such as github or postgres.".into()));
    }
    let page = gateway::catalog::search(&a.query, a.cursor.as_deref()).await?;
    let added: Vec<Server> = ctx.host.gateway().map(|g| g.servers()).unwrap_or_default();
    let servers: Vec<Value> = page
        .servers
        .iter()
        .map(|s| {
            let ways: Vec<String> = gateway::plan::ways(s).iter().filter(|w| w.unsupported.is_none()).map(|w| w.source.label()).collect();
            json!({
                "name": s.name,
                "title": s.title,
                "description": s.description,
                "publisher": s.publisher,
                "version": s.version,
                "runs": ways,
                "added": added.iter().find(|a| a.registry == s.name).map(|a| a.name.clone()),
            })
        })
        .collect();
    Ok(json!({ "servers": servers, "next": page.next, "note": "Only the user can add a server, in MCP servers on Quayside's AI page." }))
}

/// The servers a gateway connection may load, with a few words for load_toolset's list.
pub(crate) fn offered(host: &dyn Host) -> Vec<(String, String)> {
    let Some(g) = gateway_on(host) else { return Vec::new() };
    g.servers()
        .iter()
        .filter(|s| s.enabled)
        .map(|s| {
            let known = g.tools_of(&s.id).map(|l| l.tools.iter().filter(|t| s.level(&t.name) != ToolLevel::Off).count());
            let what = match known {
                Some(n) => format!("{}, MCP server, {n} tools", gateway::catalog::clean(s.shown(), 60)),
                None => format!("{}, MCP server", gateway::catalog::clean(s.shown(), 60)),
            };
            (s.name.clone(), what)
        })
        .collect()
}

/// The tools a connection lists for the server toolsets it loaded, or every server's with `all`.
pub(crate) fn listed(host: &dyn Host, loaded: &[String], all: bool) -> Vec<Tool> {
    if loaded.is_empty() && !all {
        return Vec::new();
    }
    let Some(g) = gateway_on(host) else { return Vec::new() };
    g.servers()
        .iter()
        .filter(|s| s.enabled && (all || loaded.contains(&s.name)))
        .flat_map(|s| g.tools_of(&s.id).map(|list| commands::listed_tools(s, &list)).unwrap_or_default())
        .collect()
}

/// The server toolset a name is, when it's one.
pub(crate) fn is_server(host: &dyn Host, name: &str) -> bool {
    gateway_on(host).is_some_and(|g| g.servers().iter().any(|s| s.enabled && s.name == name))
}

/// Loads server toolsets: each server's tools in full, read from its last start or, when Quayside
/// doesn't know them yet, by starting it.
pub(crate) async fn load(ctx: &Ctx, names: &[String]) -> Result<Vec<Value>, String> {
    let g = host_gateway(ctx).map_err(Stop::message)?;
    let servers = g.servers();
    let mut out = Vec::new();
    for name in names {
        let server = servers
            .iter()
            .find(|s| s.enabled && &s.name == name)
            .ok_or_else(|| format!("There's no MCP server named {} in Quayside's gateway.", visible(name)))?;
        if g.tools_of(&server.id).is_none() {
            (ctx.progress)(format!("Starting {} to read its tools", server.shown())).await;
            g.ensure(server, &ctx.client).await?;
        }
        let list: std::sync::Arc<ToolList> = g.tools_of(&server.id).unwrap_or_default();
        out.extend(
            commands::listed_tools(server, &list).into_iter().map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema })),
        );
    }
    Ok(out)
}

/// The arguments as the confirmation shows them: secrets masked, cut short.
fn shown(arguments: Option<&JsonObject>) -> String {
    let mut value = Value::Object(arguments.cloned().unwrap_or_default());
    redact::json(&mut value);
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    if text.chars().count() > SHOWN_ARGUMENTS { format!("{}…", text.chars().take(SHOWN_ARGUMENTS).collect::<String>()) } else { text }
}

/// Text about a call with the server's own secrets hidden, should an agent ever pass one on.
pub(crate) fn masked(host: &dyn Host, server_name: &str, text: &str) -> String {
    let Some(g) = host.gateway() else { return text.to_string() };
    match g.servers().iter().find(|s| s.name == server_name) {
        Some(server) => g.mask(&server.id, text),
        None => text.to_string(),
    }
}

/// One call to a server's tool, as `<server>.<tool>`: its level decides, then the server answers.
pub(crate) async fn call(ctx: &Ctx, server_name: &str, tool: &str, arguments: Option<JsonObject>) -> (Result<CallToolResult, String>, Option<Consent>) {
    let mut consent = None;
    let result = calling(ctx, server_name, tool, arguments, &mut consent).await;
    (result, consent)
}

async fn calling(ctx: &Ctx, server_name: &str, tool: &str, arguments: Option<JsonObject>, consent: &mut Option<Consent>) -> Result<CallToolResult, String> {
    let g = host_gateway(ctx).map_err(Stop::message)?;
    let servers = g.servers();
    let server =
        servers.iter().find(|s| s.name == server_name).ok_or_else(|| format!("There's no MCP server named {} in Quayside's gateway.", visible(server_name)))?;
    let full = format!("{}.{tool}", server.name);
    if !server.enabled {
        return Err(format!("The user turned the MCP server {} off in Quayside.", server.name));
    }
    let known = g.tools_of(&server.id);
    let listed = known.as_ref().and_then(|l| l.tools.iter().find(|t| t.name == tool).cloned());
    if known.is_some() && listed.is_none() {
        return Err(format!("{} has no tool named {}.", server.name, visible(tool)));
    }
    match policy::decide_tool(server.level(tool)) {
        Verdict::Refuse => {
            *consent = Some(Consent::ReadOnly);
            g.record_call(server, &ctx.client, tool, false, consent.map(Consent::label));
            return Err(policy::tool_refusal(&full));
        }
        Verdict::Allow => *consent = Some(Consent::Policy),
        Verdict::Ask => {
            let destructive = listed.as_ref().and_then(|t| t.annotations.as_ref()).and_then(|a| a.destructive_hint).unwrap_or(false);
            let place = match (&server.sandbox, server.engine) {
                (Some(_), Some(engine)) => format!("It runs in its sandbox on {}.", engine.display_name()),
                _ => "It runs elsewhere, so the arguments leave this computer.".to_string(),
            };
            let asking = Asking {
                tool: full.clone(),
                destructive,
                engine: server.engine.or_else(|| ctx.host.active()).unwrap_or(EngineKind::Wslc),
                scope: confirm::gateway_scope(&server.name),
                title: format!("Run {tool} on {}?", server.shown()),
                detail: format!("{} ({}) gets the arguments below and does what its tool does. {place}", server.shown(), server.publisher),
                diff: None,
                files: Vec::new(),
                host: Vec::new(),
                server: Some(PromptServer {
                    name: server.name.clone(),
                    title: server.shown().to_string(),
                    publisher: server.publisher.clone(),
                    arguments: shown(arguments.as_ref()),
                    local: !server.is_remote(),
                }),
            };
            if let Err(stop) = confirm_with_user(ctx, asking, consent).await {
                g.record_call(server, &ctx.client, tool, false, consent.map(Consent::label));
                return Err(stop.message());
            }
        }
    }
    let result = g.call(server, tool, arguments, &ctx.client).await;
    g.record_call(server, &ctx.client, tool, result.as_ref().is_ok_and(|r| r.is_error != Some(true)), consent.map(Consent::label));
    result
}
