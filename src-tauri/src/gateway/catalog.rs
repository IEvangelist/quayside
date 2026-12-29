//! The MCP Registry (registry.modelcontextprotocol.io): servers to add, found by search, each with
//! what it needs to run. Its entries follow `server.json`: packages Quayside runs in a sandbox (npm,
//! PyPI or an OCI image, over stdio), remote endpoints it connects to, and the settings, secrets and
//! folders each one takes. Answers are cached for five minutes, so typing a search doesn't send a
//! request per key.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    telemetry::TimedSend,
};

/// The registry's list endpoint. A search, a page cursor and `version=latest` go in its query.
pub const API: &str = "https://registry.modelcontextprotocol.io/v0/servers";
const TIMEOUT: Duration = Duration::from_secs(15);
const CACHE_FOR: Duration = Duration::from_secs(300);
const MAX_CACHED: usize = 64;
/// The most servers one page asks for.
pub const PAGE: u32 = 30;
/// The most bytes a page may take; a page of 30 is about 40 KB.
const MAX_BODY: u64 = 4 << 20;
const MAX_TEXT: usize = 2_000;

/// Servers the catalog shows before you search, with the hosts each reaches beyond what its entry
/// says. They're published by the projects themselves.
pub const RECOMMENDED: &[(&str, &[&str])] = &[
    ("io.github.github/github-mcp-server", &["api.github.com", "github.com", "uploads.github.com"]),
    ("io.github.microsoft/playwright-mcp", &[]),
    ("io.github.modelcontextprotocol/server-filesystem", &[]),
    ("io.github.modelcontextprotocol/server-fetch", &[]),
    ("io.github.modelcontextprotocol/server-git", &[]),
    ("io.github.modelcontextprotocol/server-memory", &[]),
    ("io.github.modelcontextprotocol/server-time", &[]),
    ("io.github.modelcontextprotocol/server-everything", &[]),
];

/// Hosts a recommended server reaches that its entry doesn't name.
pub fn known_hosts(name: &str) -> &'static [&'static str] {
    RECOMMENDED.iter().find(|(n, _)| *n == name).map(|(_, hosts)| *hosts).unwrap_or_default()
}

/// One input a server takes: an environment variable, a header, an argument's variable or a part of
/// a remote's URL.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    /// `string`, `number`, `boolean` or `filepath`: a filepath is a folder or file on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// A fixed value, which may name variables in braces, such as `Bearer {api_key}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The variables `value` names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, Input>,
}

/// An argument for the package or its runtime.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Argument {
    /// `positional` or `named`.
    pub kind: String,
    /// A named argument's flag, such as `--port` or `-e`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub input: Input,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_hint: Option<String>,
    #[serde(default)]
    pub repeated: bool,
}

/// A way to run the server on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    /// `npm`, `pypi`, `oci`, `nuget` or `mcpb`.
    pub registry_type: String,
    /// The package name, or for `oci` the whole image reference.
    pub identifier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_base_url: Option<String>,
    /// `stdio`, `streamable-http` or `sse`.
    pub transport: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<Input>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub package_args: Vec<Argument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_args: Vec<Argument>,
}

/// A server that runs elsewhere, reached over HTTP.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    /// `streamable-http` or `sse`.
    pub kind: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Input>,
    /// The parts of `url` in braces.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, Input>,
}

/// A server as the catalog shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CatalogServer {
    /// The registry's name, such as `io.github.github/github-mcp-server`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    /// Who published it, from the namespace the registry verified: `github.com/<owner>` for
    /// `io.github.<owner>`, or the domain.
    #[serde(default)]
    pub publisher: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<Package>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remotes: Vec<Remote>,
    /// `active` or `deprecated`; deleted servers aren't listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

/// One page of a search.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    pub servers: Vec<CatalogServer>,
    /// Where the next page starts, when there is one.
    pub next: Option<String>,
}

/// Text from the registry, made safe to show: no control characters or text-reordering marks, and bounded.
pub fn clean(text: &str, max: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
            || ('\u{200b}'..='\u{200f}').contains(&c)
            || c == '\u{feff}'
    };
    let kept: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !hidden(*c)).collect();
    let trimmed = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.chars().count() > max { format!("{}…", trimmed.chars().take(max.saturating_sub(1)).collect::<String>().trim_end()) } else { trimmed }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(|s| clean(s, MAX_TEXT)).filter(|s| !s.is_empty())
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// A link from the registry, kept only when it's https.
fn link(v: &Value, key: &str) -> Option<String> {
    let raw = v.get(key).and_then(Value::as_str)?.trim();
    let url = reqwest::Url::parse(raw).ok()?;
    (url.scheme() == "https" && url.host_str().is_some()).then(|| url.to_string())
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn variables(v: &Value) -> BTreeMap<String, Input> {
    v.get("variables")
        .and_then(Value::as_object)
        .map(|map| map.iter().take(32).map(|(k, var)| (clean(k, 80), Input { name: clean(k, 80), ..input(var) })).collect())
        .unwrap_or_default()
}

fn input(v: &Value) -> Input {
    Input {
        name: text(v, "name").unwrap_or_default(),
        description: text(v, "description").unwrap_or_default(),
        required: flag(v, "isRequired"),
        secret: flag(v, "isSecret"),
        format: text(v, "format"),
        default: v.get("default").and_then(scalar),
        choices: v.get("choices").and_then(Value::as_array).map(|c| c.iter().filter_map(scalar).take(50).collect()).unwrap_or_default(),
        value: v.get("value").and_then(scalar),
        variables: variables(v),
    }
}

fn argument(v: &Value) -> Argument {
    Argument {
        kind: text(v, "type").unwrap_or_else(|| "positional".into()),
        name: text(v, "name"),
        input: Input { name: String::new(), ..input(v) },
        value_hint: text(v, "valueHint"),
        repeated: flag(v, "isRepeated"),
    }
}

fn list<T>(v: &Value, key: &str, f: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    v.get(key).and_then(Value::as_array).map(|items| items.iter().take(64).filter_map(f).collect()).unwrap_or_default()
}

fn package(v: &Value) -> Option<Package> {
    Some(Package {
        registry_type: text(v, "registryType")?.to_ascii_lowercase(),
        identifier: text(v, "identifier")?,
        version: text(v, "version"),
        registry_base_url: link(v, "registryBaseUrl"),
        transport: v.pointer("/transport/type").and_then(Value::as_str).map(|t| clean(t, 40)).unwrap_or_else(|| "stdio".into()),
        env: list(v, "environmentVariables", |e| Some(input(e))),
        package_args: list(v, "packageArguments", |a| Some(argument(a))),
        runtime_args: list(v, "runtimeArguments", |a| Some(argument(a))),
    })
}

fn remote(v: &Value) -> Option<Remote> {
    let url = v.get("url").and_then(Value::as_str)?.trim().to_string();
    if url.is_empty() || url.len() > 2_000 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some(Remote {
        kind: text(v, "type").unwrap_or_else(|| "streamable-http".into()),
        url,
        headers: list(v, "headers", |h| Some(input(h))),
        variables: variables(v),
    })
}

/// Who published a server, from its name's namespace, which the registry verified when it was published.
pub fn publisher(name: &str) -> String {
    let namespace = name.split('/').next().unwrap_or_default();
    if let Some(owner) = namespace.strip_prefix("io.github.") {
        return format!("github.com/{owner}");
    }
    let mut parts: Vec<&str> = namespace.split('.').filter(|p| !p.is_empty()).collect();
    parts.reverse();
    parts.join(".")
}

/// A registry name: `namespace/name`, without spaces or control characters.
pub fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && name.contains('/') && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// One registry entry: `{ "server": {...}, "_meta": {...} }`, or a bare server.json.
pub fn parse_entry(entry: &Value) -> Option<CatalogServer> {
    let server = entry.get("server").unwrap_or(entry);
    let name = server.get("name").and_then(Value::as_str)?.trim();
    if !name_ok(name) {
        return None;
    }
    let official = entry.pointer("/_meta/io.modelcontextprotocol.registry~1official");
    let status = official.and_then(|o| text(o, "status")).or_else(|| text(server, "status"));
    if status.as_deref() == Some("deleted") {
        return None;
    }
    Some(CatalogServer {
        name: name.to_string(),
        title: text(server, "title").map(|t| clean(&t, 80)),
        description: text(server, "description").unwrap_or_default(),
        version: text(server, "version").map(|v| clean(&v, 60)).unwrap_or_default(),
        publisher: publisher(name),
        repository: server.get("repository").and_then(|r| link(r, "url")),
        website: link(server, "websiteUrl"),
        packages: list(server, "packages", package),
        remotes: list(server, "remotes", remote),
        status,
        updated: official.and_then(|o| text(o, "updatedAt")),
        recommended: RECOMMENDED.iter().any(|(n, _)| *n == name),
    })
}

/// A page of the registry's list.
pub fn parse_page(body: &str) -> Result<CatalogPage, String> {
    let value: Value = serde_json::from_str(body).map_err(|e| format!("The MCP Registry sent something Quayside can't read: {e}"))?;
    let servers = value.get("servers").and_then(Value::as_array).ok_or("The MCP Registry's answer has no list of servers.")?;
    let next = value.pointer("/metadata/nextCursor").and_then(Value::as_str).map(str::to_string).filter(|c| !c.is_empty() && c.len() <= 400);
    let mut seen = std::collections::HashSet::new();
    let servers = servers.iter().filter_map(parse_entry).filter(|s| seen.insert(s.name.clone())).collect();
    Ok(CatalogPage { servers, next })
}

/// What the registry said when it refused a request, from its problem document.
pub fn problem(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let detail = value.get("detail").and_then(Value::as_str).or_else(|| value.get("title").and_then(Value::as_str))?;
    let why = value.pointer("/errors/0/message").and_then(Value::as_str);
    Some(clean(&why.map_or_else(|| detail.to_string(), |why| format!("{detail}: {why}")), 300))
}

static CACHE: LazyLock<Mutex<HashMap<String, (Instant, CatalogPage)>>> = LazyLock::new(Default::default);

fn cached(key: &str) -> Option<CatalogPage> {
    CACHE.lock_safe().get(key).filter(|(at, _)| at.elapsed() < CACHE_FOR).map(|(_, page)| page.clone())
}

fn remember(key: String, page: &CatalogPage) {
    let mut cache = CACHE.lock_safe();
    if cache.len() >= MAX_CACHED {
        cache.retain(|_, (at, _)| at.elapsed() < CACHE_FOR);
        if cache.len() >= MAX_CACHED
            && let Some(oldest) = cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, (Instant::now(), page.clone()));
}

async fn fetch(url: reqwest::Url) -> EngineResult<String> {
    let client = crate::http::client(crate::http::Purpose::Api(TIMEOUT)).map_err(|e| EngineError::Io(format!("Quayside couldn't set up a connection: {e}")))?;
    let unreachable =
        |e: &dyn std::fmt::Display| EngineError::Command { message: "Quayside couldn't reach the MCP Registry.".into(), detail: Some(e.to_string()) };
    let response = client.get(url).header("Accept", "application/json").send_timed().await.map_err(|e| unreachable(&e))?;
    let status = response.status();
    let body = crate::http::text_capped(response, MAX_BODY).await.map_err(|e| unreachable(&e))?;
    if !status.is_success() {
        return Err(EngineError::Command { message: format!("The MCP Registry answered {status}."), detail: problem(&body) });
    }
    Ok(body)
}

/// Searches the registry by name, the newest version of each server only. An empty query lists the
/// registry from the start; `cursor` continues where a page ended.
pub async fn search(query: &str, cursor: Option<&str>) -> EngineResult<CatalogPage> {
    let query = query.trim();
    if query.chars().count() > 100 || query.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Search with up to 100 characters.".into()));
    }
    if cursor.is_some_and(|c| c.is_empty() || c.len() > 400 || c.chars().any(char::is_control)) {
        return Err(EngineError::InvalidInput("That isn't a page of results.".into()));
    }
    let key = format!("{query}\u{0}{}", cursor.unwrap_or_default());
    if let Some(page) = cached(&key) {
        return Ok(page);
    }
    let mut url = reqwest::Url::parse(API).map_err(|e| EngineError::Io(e.to_string()))?;
    {
        let mut pairs = url.query_pairs_mut();
        if !query.is_empty() {
            pairs.append_pair("search", query);
        }
        pairs.append_pair("limit", &PAGE.to_string()).append_pair("version", "latest");
        if let Some(cursor) = cursor {
            pairs.append_pair("cursor", cursor);
        }
    }
    let page = parse_page(&fetch(url).await?).map_err(EngineError::InvalidInput)?;
    remember(key, &page);
    Ok(page)
}

/// A path segment with everything but unreserved characters percent-encoded (`/` becomes `%2F`).
fn url_segment(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// One server's newest entry, by its registry name.
pub async fn latest(name: &str) -> EngineResult<CatalogServer> {
    let name = name.trim();
    if !name_ok(name) {
        return Err(EngineError::InvalidInput("That isn't an MCP Registry name, like io.github.owner/server.".into()));
    }
    let key = format!("\u{1}{name}");
    if let Some(server) = cached(&key).and_then(|page| page.servers.into_iter().next()) {
        return Ok(server);
    }
    let url = reqwest::Url::parse(&format!("{API}/{}/versions/latest", url_segment(name))).map_err(|e| EngineError::Io(e.to_string()))?;
    let body = fetch(url).await?;
    let value: Value =
        serde_json::from_str(&body).map_err(|e| EngineError::InvalidInput(format!("The MCP Registry sent something Quayside can't read: {e}")))?;
    let server = parse_entry(&value).ok_or_else(|| EngineError::InvalidInput(format!("The MCP Registry has no server named {name}.")))?;
    remember(key, &CatalogPage { servers: vec![server.clone()], next: None });
    Ok(server)
}

/// The recommended servers, read from the registry together (mostly from the cache). Any that
/// can't be read are left out, unless none can.
pub async fn recommended() -> EngineResult<CatalogPage> {
    let mut reads = tokio::task::JoinSet::new();
    for (i, (name, _)) in RECOMMENDED.iter().enumerate() {
        reads.spawn(crate::telemetry::propagate(async move { (i, latest(name).await) }));
    }
    let mut found: Vec<(usize, CatalogServer)> = Vec::new();
    let mut failure = None;
    while let Some(read) = reads.join_next().await {
        match read {
            Ok((i, Ok(server))) => found.push((i, server)),
            Ok((_, Err(e))) => failure = Some(e),
            Err(e) => failure = Some(EngineError::Io(e.to_string())),
        }
    }
    found.sort_by_key(|(i, _)| *i);
    match failure {
        Some(e) if found.is_empty() => Err(e),
        _ => Ok(CatalogPage { servers: found.into_iter().map(|(_, s)| s).collect(), next: None }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixture(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp-registry").join(name)).unwrap()
    }

    #[test]
    fn the_reference_servers_read_with_their_packages() {
        let page = parse_page(&fixture("reference.json")).unwrap();
        let names: Vec<&str> = page.servers.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"io.github.modelcontextprotocol/server-everything"), "{names:?}");
        assert_eq!(page.next, None);
        let everything = page.servers.iter().find(|s| s.name.ends_with("/server-everything")).unwrap();
        assert_eq!(everything.publisher, "github.com/modelcontextprotocol");
        assert_eq!(everything.repository.as_deref(), Some("https://github.com/modelcontextprotocol/servers"));
        assert_eq!(everything.packages[0].registry_type, "npm");
        assert_eq!(everything.packages[0].identifier, "@modelcontextprotocol/server-everything");
        assert_eq!(everything.packages[0].transport, "stdio");
        assert!(everything.recommended);
        let filesystem = page.servers.iter().find(|s| s.name.ends_with("/server-filesystem")).unwrap();
        let arg = &filesystem.packages[0].package_args[0];
        assert_eq!((arg.kind.as_str(), arg.input.format.as_deref(), arg.input.required, arg.repeated), ("positional", Some("filepath"), true, true));
        let fetch = page.servers.iter().find(|s| s.name.ends_with("/server-fetch")).unwrap();
        assert_eq!(fetch.packages[0].registry_type, "pypi");
    }

    #[test]
    fn an_oci_package_and_a_remote_with_a_secret_header() {
        let page = parse_page(&fixture("github.json")).unwrap();
        let github = page.servers.iter().find(|s| s.name == "io.github.github/github-mcp-server").unwrap();
        assert_eq!(github.title.as_deref(), Some("GitHub"));
        let oci = &github.packages[0];
        assert_eq!((oci.registry_type.as_str(), oci.identifier.as_str()), ("oci", "ghcr.io/github/github-mcp-server:2.4.2"));
        let token = oci.runtime_args.iter().find(|a| a.input.value.as_deref().is_some_and(|v| v.contains("{token}"))).unwrap();
        assert_eq!(token.name.as_deref(), Some("-e"));
        assert!(token.input.variables["token"].secret);
        let remote = &github.remotes[0];
        assert_eq!((remote.kind.as_str(), remote.url.as_str()), ("streamable-http", "https://api.githubcopilot.com/mcp/"));
        assert_eq!((remote.headers[0].name.as_str(), remote.headers[0].secret), ("Authorization", true));
    }

    #[test]
    fn environment_secrets_header_templates_and_folders() {
        let brave = parse_page(&fixture("brave.json")).unwrap();
        let npm = brave.servers.iter().find(|s| s.name == "io.github.brave/brave-search-mcp-server").unwrap();
        let key = &npm.packages[0].env[0];
        assert_eq!((key.name.as_str(), key.required, key.secret), ("BRAVE_API_KEY", true, true));
        assert_eq!(npm.packages[0].registry_base_url.as_deref(), Some("https://registry.npmjs.org/"));
        let smithery = brave.servers.iter().find(|s| s.name == "ai.smithery/brave").unwrap();
        assert_eq!(smithery.remotes[0].headers[0].value.as_deref(), Some("Bearer {smithery_api_key}"));
        assert_eq!(smithery.publisher, "smithery.ai");
        let notion = parse_page(&fixture("notion.json")).unwrap();
        let folder =
            notion.servers.iter().flat_map(|s| s.packages.iter()).flat_map(|p| p.env.iter()).find(|e| e.format.as_deref() == Some("filepath")).unwrap();
        assert_eq!(folder.name, "NOTION_TOKENS_DIR");
    }

    #[test]
    fn a_page_says_where_the_next_one_starts() {
        let page = parse_page(&fixture("playwright-page.json")).unwrap();
        assert_eq!(page.servers.len(), 10);
        assert_eq!(page.next.as_deref(), Some("io.github.microsoft/playwright-mcp:0.0.86"));
        let templated = page.servers.iter().find(|s| s.name == "com.microsoft/playwright-cloud-browsers").unwrap();
        assert!(templated.remotes[0].url.contains("{region}"));
        assert_eq!(parse_page(&fixture("empty.json")).unwrap(), CatalogPage::default());
    }

    #[test]
    fn one_servers_entry_and_the_registrys_refusals() {
        let value: Value = serde_json::from_str(&fixture("everything-latest.json")).unwrap();
        let server = parse_entry(&value).unwrap();
        assert_eq!(
            (server.name.as_str(), server.version.as_str(), server.status.as_deref()),
            ("io.github.modelcontextprotocol/server-everything", "2.5.1", Some("active"))
        );
        assert_eq!(problem(&fixture("invalid-limit.json")).as_deref(), Some("validation failed: invalid integer"));
        assert!(parse_page("<html>").unwrap_err().contains("can't read"));
        assert!(parse_page("{}").unwrap_err().contains("no list"));
    }

    #[test]
    fn registry_text_is_made_safe_to_show() {
        assert_eq!(clean("Reads \u{202e}evil\u{202c} files\nfast", 100), "Reads evil files fast");
        assert_eq!(clean(&"x".repeat(50), 10).chars().count(), 10);
        let deleted =
            serde_json::json!({ "server": { "name": "io.github.a/b" }, "_meta": { "io.modelcontextprotocol.registry/official": { "status": "deleted" } } });
        assert_eq!(parse_entry(&deleted), None, "deleted servers aren't listed");
        assert_eq!(parse_entry(&serde_json::json!({ "server": { "name": "io.github.a/b c" } })), None);
        let plain_http = serde_json::json!({ "server": { "name": "io.github.a/b", "websiteUrl": "http://example.com" } });
        assert_eq!(parse_entry(&plain_http).unwrap().website, None, "links are https or nothing");
        assert_eq!(publisher("com.example.tools/thing"), "tools.example.com");
        assert_eq!(url_segment("io.github.a/b"), "io.github.a%2Fb");
    }
}
