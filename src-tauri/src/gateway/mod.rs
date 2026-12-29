//! The MCP gateway (docs/specs/w3-mcp-gateway.md): third-party MCP servers that agents reach
//! through Quayside's own MCP server, one tool at a time, as you allow each tool.
//!
//! You add a server from the MCP Registry (`catalog`), with the settings and secrets it asks for
//! (`plan`, `secrets`). One that runs on this computer gets a sandbox of its own (`crate::sandbox`):
//! its image, the hosts it may reach through the sandbox's egress gateway, folders only when you
//! share them, and its secrets from the credential store. Its container's first process is the
//! server, which the gateway attaches to when an agent first calls one of its tools, and stops once
//! it has sat idle (`runtime`). A remote server is reached over Streamable HTTP (`remote`), with
//! the headers you gave it or a sign-in in your browser (`oauth`).
//!
//! Agents connected with `quayside mcp --gateway` see each enabled server as a toolset named after
//! it, whose tools are `<server>.<tool>`. Each tool is Off, Ask First or Allow
//! (`crate::mcp::policy::ToolLevel`), asked about through the same confirmation as Quayside's own
//! tools, and recorded in the call log, OpenTelemetry and the server's flight record.
//!
//! Everything here is behind the `mcp-gateway` Labs flag.

pub mod catalog;
pub mod commands;
pub mod launch;
#[cfg(test)]
mod live;
pub mod oauth;
pub mod plan;
pub mod remote;
pub mod runtime;
pub mod secrets;
#[cfg(test)]
mod standin;
#[cfg(test)]
pub(crate) mod tests;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

pub use self::runtime::Gateway;
use self::plan::{Setting, Source};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    mcp::policy::ToolLevel,
    persist,
};

const FILE: &str = "mcp-gateway.json";
/// Where each server's own files live: its tool list and its counts.
pub const DIR: &str = "mcp-gateway";
/// The most servers Quayside keeps.
pub const MAX_SERVERS: usize = 50;
/// How long a server may sit without a call before it's stopped, unless you set another time.
pub const IDLE_MINUTES: u32 = 10;
/// Sent to the window whenever a server, its tools or its state change.
pub const EVENT: &str = "gateway://changed";

fn yes() -> bool {
    true
}

fn idle_default() -> u32 {
    IDLE_MINUTES
}

/// A server you added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    /// Eight hex digits, made when it's added.
    pub id: String,
    /// Its toolset's name, which prefixes its tools: `everything` gives `everything.echo`.
    pub name: String,
    /// Its name in the MCP Registry.
    pub registry: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub source: Source,
    /// What it takes, from its entry. Secret values are in the credential store, never here.
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// The values you gave its settings that aren't secret, by setting key.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// What its entry asks for that Quayside leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
    /// For a server on this computer: the engine its sandbox lives on, and the sandbox's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    /// Off, its tools aren't offered and it never starts.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "idle_default")]
    pub idle_minutes: u32,
    /// Each tool you set to Off or Allow; the rest ask first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, ToolLevel>,
    #[serde(default)]
    pub added_ms: u64,
}

impl Server {
    pub fn level(&self, tool: &str) -> ToolLevel {
        self.tools.get(tool).copied().unwrap_or_default()
    }

    pub fn is_remote(&self) -> bool {
        self.source.is_remote()
    }

    /// Where its flight record is kept: its sandbox's record, or for a remote server one under its own id.
    pub fn record_id(&self) -> &str {
        self.sandbox.as_deref().unwrap_or(&self.id)
    }

    /// What it's called in sentences: its title, or its toolset name.
    pub fn shown(&self) -> &str {
        if self.title.is_empty() { &self.name } else { &self.title }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    servers: Vec<Server>,
}

/// Held for each read-modify-write of the file, never across an await.
static FILE_LOCK: Mutex<()> = Mutex::new(());

pub fn load(dir: &Path) -> Vec<Server> {
    persist::load_json::<Saved>(&dir.join(FILE)).map(|s| s.servers).unwrap_or_default()
}

/// Changes the saved servers; nothing is written when `f` fails.
pub fn change<T>(dir: &Path, f: impl FnOnce(&mut Vec<Server>) -> EngineResult<T>) -> EngineResult<T> {
    let _held = FILE_LOCK.lock_safe();
    let mut list = load(dir);
    let out = f(&mut list)?;
    persist::write_json(&dir.join(FILE), &Saved { servers: list }).map_err(|e| EngineError::Io(format!("Couldn't save the MCP servers: {e}")))?;
    Ok(out)
}

/// One server, by id or toolset name.
pub fn find<'a>(list: &'a [Server], query: &str) -> EngineResult<&'a Server> {
    let query = query.trim();
    list.iter()
        .find(|s| s.id == query)
        .or_else(|| list.iter().find(|s| s.name.eq_ignore_ascii_case(query)))
        .ok_or_else(|| EngineError::InvalidInput(format!("There's no MCP server named {}.", catalog::clean(query, 60))))
}

/// A server's own folder: its tool list and its counts.
pub fn folder(dir: &Path, id: &str) -> PathBuf {
    dir.join(DIR).join(id)
}

/// A URL for a server on this computer, which may use plain HTTP.
pub fn loopback_url(url: &reqwest::Url) -> bool {
    url.host_str().is_some_and(|host| {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
    })
}

/// Whether the gateway is on: the `mcp-gateway` Labs flag.
pub fn on() -> bool {
    crate::features::enabled(crate::features::FeatureId::McpGateway)
}

/// What a caller is told when the flag is off.
pub fn off() -> EngineError {
    EngineError::Unsupported(crate::features::refusal(crate::features::FeatureId::McpGateway))
}

/// Stops with the flag's refusal while it's off.
pub fn require_on() -> EngineResult<()> {
    if on() { Ok(()) } else { Err(off()) }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

pub(crate) fn new_id() -> EngineResult<String> {
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}
