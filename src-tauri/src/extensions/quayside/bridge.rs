//! The host side of an extension's `postMessage` calls. Quayside's window passes each call on with
//! the origin it came from; this checks it was the extension's own origin and that the extension
//! was granted what the method needs, runs it, and records it in the call log with secrets masked.

use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::AppHandle;

use super::{
    backend,
    manifest::{self, CONTAINERS_ACT, CONTAINERS_READ, IMAGES_READ, LOGS_READ, MCP_TOOLS, NOTIFICATIONS},
    registry::{self, Installed},
    server,
};
use crate::{
    engine::{
        Backend, ContainerAction, ObjectType, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    extensions::calls::ServiceRequest,
    locks::LockExt,
    telemetry::{self, Call, CallKind, Outcome},
};

/// A method an extension's page can call, and the permission it needs.
#[derive(Debug)]
pub struct Method {
    pub name: &'static str,
    /// `None` for what every extension may do; `network:fetch` for a host it was granted.
    pub permission: Option<&'static str>,
    /// What it does, for a refusal: "Hello wasn't allowed to start a container".
    pub does: &'static str,
}

const fn method(name: &'static str, permission: Option<&'static str>, does: &'static str) -> Method {
    Method { name, permission, does }
}

/// Every method the SDK's client (`sdk.js`) sends. `hello` and the events the window sends are
/// between the window and the page, and never reach here.
pub const METHODS: &[Method] = &[
    method("containers.list", Some(CONTAINERS_READ), "list your containers"),
    method("containers.inspect", Some(CONTAINERS_READ), "read a container's details"),
    method("containers.start", Some(CONTAINERS_ACT), "start a container"),
    method("containers.stop", Some(CONTAINERS_ACT), "stop a container"),
    method("containers.restart", Some(CONTAINERS_ACT), "restart a container"),
    method("images.list", Some(IMAGES_READ), "list your images"),
    method("images.inspect", Some(IMAGES_READ), "read an image's details"),
    method("logs.read", Some(LOGS_READ), "read a container's logs"),
    method("net.fetch", Some("network:fetch"), "reach the network"),
    method("notify", Some(NOTIFICATIONS), "show notifications"),
    method("navigate", None, "open a page in Quayside"),
    method("openExternal", None, "open a link in your browser"),
    method("backend.request", None, "call its backend"),
    method("tools.result", Some(MCP_TOOLS), "answer an agent's call to its tools"),
];

pub fn find_method(name: &str) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.name == name)
}

/// Why a call didn't run, as the page's promise rejects with it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CallError {
    /// `off`, `unknown`, `disabled`, `origin`, `method`, `permission`, `busy`, `invalid` or `failed`.
    pub code: String,
    pub message: String,
}

impl CallError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        CallError { code: code.into(), message: message.into() }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<EngineError> for CallError {
    fn from(e: EngineError) -> Self {
        let code = if matches!(e, EngineError::InvalidInput(_)) { "invalid" } else { "failed" };
        CallError::new(code, crate::mcp::redact::line(&e.to_string()))
    }
}

/// Checks a call before it runs: the extension is installed and on, the call came from its own
/// origin, and it was granted what the method needs.
pub fn check(ext: Option<&Installed>, id: &str, origin: &str, expected: &str, method: &str, params: &Value) -> Result<&'static Method, CallError> {
    let id_shown = super::shown(id);
    let ext = ext.ok_or_else(|| CallError::new("unknown", format!("No extension named {id_shown} is installed.")))?;
    if !ext.enabled {
        return Err(CallError::new("disabled", format!("{} is turned off.", ext.manifest.name)));
    }
    if origin != expected {
        let from: String = origin.chars().filter(|c| !c.is_control()).take(100).collect();
        return Err(CallError::new("origin", format!("Quayside refused a call for {} from {from}: its calls come only from {expected}.", ext.manifest.name)));
    }
    let m = find_method(method).ok_or_else(|| {
        let shown: String = method.chars().filter(|c| !c.is_control()).take(40).collect();
        CallError::new("method", format!("Quayside has no method {shown} for extensions."))
    })?;
    let allowed = match m.permission {
        None => true,
        Some("network:fetch") => {
            let host = params.get("url").and_then(Value::as_str).and_then(|u| reqwest::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_string));
            match host {
                Some(host) if manifest::host_allowed(&host, ext.hosts()) => true,
                Some(host) => {
                    let granted: Vec<&str> = ext.hosts().collect();
                    let can = if granted.is_empty() { "no host".to_string() } else { granted.join(", ") };
                    return Err(CallError::new("permission", format!("{} wasn't allowed to reach {host}. It can reach {can}.", ext.manifest.name)));
                }
                None => return Err(CallError::invalid("net.fetch takes a url, like https://api.github.com/.")),
            }
        }
        Some(p) => ext.has(p),
    };
    if !allowed {
        let needs = m.permission.unwrap_or_default();
        return Err(CallError::new("permission", format!("{} wasn't allowed to {}: that needs {needs}, which it wasn't granted.", ext.manifest.name, m.does)));
    }
    Ok(m)
}

// ───────────── Pacing ─────────────

/// Each extension may make this many calls at once, then this many a second.
const BURST: f64 = 60.0;
const PER_SECOND: f64 = 30.0;

static BUCKETS: LazyLock<Mutex<HashMap<String, (f64, Instant)>>> = LazyLock::new(Default::default);

/// Takes one call from an extension's allowance, so a runaway page can't flood the engine.
fn pace(id: &str, now: Instant) -> bool {
    let mut buckets = BUCKETS.lock_safe();
    let (tokens, at) = buckets.entry(id.to_string()).or_insert((BURST, now));
    *tokens = (*tokens + now.saturating_duration_since(*at).as_secs_f64() * PER_SECOND).min(BURST);
    *at = now;
    if *tokens >= 1.0 {
        *tokens -= 1.0;
        true
    } else {
        false
    }
}

/// Lists every extension asks for within this long share one answer from the engine.
const LIST_TTL: Duration = Duration::from_secs(2);
type Lists = HashMap<(EngineKind, &'static str), (Instant, Value)>;
static LISTS: LazyLock<Mutex<Lists>> = LazyLock::new(Default::default);

async fn list(backend: &Backend, what: &'static str) -> EngineResult<Value> {
    let key = (backend.kind, what);
    if let Some((at, value)) = LISTS.lock_safe().get(&key)
        && at.elapsed() < LIST_TTL
    {
        return Ok(value.clone());
    }
    let value = match what {
        "containers" => serde_json::to_value(backend.containers().await?).unwrap_or_default(),
        _ => serde_json::to_value(backend.images().await?).unwrap_or_default(),
    };
    LISTS.lock_safe().insert(key, (Instant::now(), value.clone()));
    Ok(value)
}

// ───────────── Running a call ─────────────

/// A call from an extension's page: checked, run, and recorded in the call log.
pub async fn handle(
    app: &AppHandle,
    data_dir: &Path,
    backend: Option<EngineResult<Backend>>,
    id: &str,
    origin: &str,
    method: &str,
    params: Value,
) -> Result<Value, CallError> {
    let started = telemetry::start();
    let result =
        if super::enabled() { run(app, data_dir, backend, id, origin, method, &params).await } else { Err(CallError::new("off", super::off().to_string())) };
    record(id, method, &params, started, &result);
    result
}

async fn run(
    app: &AppHandle,
    data_dir: &Path,
    backend: Option<EngineResult<Backend>>,
    id: &str,
    origin: &str,
    method: &str,
    params: &Value,
) -> Result<Value, CallError> {
    let ext = registry::find(data_dir, id);
    let port = server::port(data_dir).await?;
    let expected = server::origin(id, port);
    let m = check(ext.as_ref(), id, origin, &expected, method, params)?;
    let ext = ext.ok_or_else(|| CallError::new("unknown", "That extension isn't installed."))?;
    if !pace(id, Instant::now()) {
        return Err(CallError::new("busy", format!("{} is calling Quayside too often. Try again in a moment.", ext.manifest.name)));
    }
    let engine = || match &backend {
        Some(Ok(b)) => Ok(b.clone()),
        Some(Err(e)) => Err(CallError::new("failed", e.to_string())),
        None => Err(CallError::from(EngineError::NoEngine)),
    };
    match m.name {
        "containers.list" => {
            let all = params.get("all").and_then(Value::as_bool).unwrap_or(true);
            let list = list(&engine()?, "containers").await?;
            Ok(if all { list } else { Value::Array(list.as_array().into_iter().flatten().filter(|c| c["state"] == "running").cloned().collect()) })
        }
        "images.list" => Ok(list(&engine()?, "images").await?),
        "containers.inspect" | "images.inspect" => {
            let (kind, key) = if m.name == "containers.inspect" { (ObjectType::Container, "id") } else { (ObjectType::Image, "ref") };
            let target = operand(params, key)?;
            let mut value = engine()?.inspect(kind, &target).await?;
            crate::mcp::redact::json(&mut value);
            Ok(value)
        }
        "containers.start" | "containers.stop" | "containers.restart" => {
            let action = match m.name {
                "containers.start" => ContainerAction::Start,
                "containers.stop" => ContainerAction::Stop,
                _ => ContainerAction::Restart,
            };
            let target = operand(params, "id")?;
            engine()?.container_action(&target, action).await?;
            LISTS.lock_safe().clear();
            Ok(json!({ "ok": true }))
        }
        "logs.read" => logs(&engine()?, params).await,
        "net.fetch" => {
            let request: super::fetch::Request =
                serde_json::from_value(params.clone()).map_err(|e| CallError::invalid(format!("net.fetch's request isn't valid: {e}.")))?;
            let hosts: Vec<String> = ext.hosts().map(str::to_string).collect();
            Ok(serde_json::to_value(super::fetch::fetch(&hosts, request).await?).unwrap_or_default())
        }
        "notify" => notification(params),
        "navigate" => Ok(json!({ "route": route(&ext, params)? })),
        "openExternal" => {
            let url = external(params)?;
            use tauri_plugin_opener::OpenerExt;
            app.opener().open_url(&url, None::<&str>).map_err(|e| CallError::new("failed", format!("Couldn't open the link: {e}")))?;
            Ok(json!({ "ok": true }))
        }
        "backend.request" => {
            let request: ServiceRequest =
                serde_json::from_value(params.clone()).map_err(|e| CallError::invalid(format!("backend.request's request isn't valid: {e}.")))?;
            let docker = crate::extensions::DockerCli::new(app, data_dir)?;
            Ok(backend::request(&docker, &ext, &request).await?)
        }
        "tools.result" => {
            let call = params.get("call").and_then(Value::as_str).ok_or_else(|| CallError::invalid("tools.result names its call."))?;
            let result = if params.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(params.get("value").cloned().unwrap_or(Value::Null))
            } else {
                Err(params.get("error").and_then(Value::as_str).unwrap_or("The extension's tool failed.").chars().take(2000).collect())
            };
            super::tools::resolve(id, call, result)?;
            Ok(json!({ "ok": true }))
        }
        other => Err(CallError::new("method", format!("Quayside has no method {other} for extensions."))),
    }
}

/// A name or id the page passed, checked as anything handed to the engine is.
fn operand(params: &Value, key: &str) -> Result<String, CallError> {
    let value = params.get(key).and_then(Value::as_str).ok_or_else(|| CallError::invalid(format!("This call takes {key}.")))?;
    crate::mcp::tools::checked_operand(value, key).map_err(CallError::from)
}

/// The most log lines one call reads.
const MAX_TAIL: u64 = 1000;

async fn logs(backend: &Backend, params: &Value) -> Result<Value, CallError> {
    let id = operand(params, "id")?;
    let tail = params.get("tail").and_then(Value::as_u64).unwrap_or(100).clamp(1, MAX_TAIL);
    let args = backend.argv(vec!["logs".into(), "--timestamps".into(), "--tail".into(), tail.to_string(), id]);
    let out = cli::capture(&backend.exe, &args, QUERY_TIMEOUT).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout).into());
    }
    let mut lines = Vec::new();
    for (stream, text) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        for raw in text.lines().filter(|l| !l.trim().is_empty()) {
            let clean = crate::engine::parse::strip_ansi(raw);
            let (at, rest) = match clean.split_once(' ') {
                Some((stamp, rest)) if stamp.len() >= 20 && stamp.as_bytes().get(4) == Some(&b'-') && stamp.contains('T') => {
                    (stamp.to_string(), rest.to_string())
                }
                _ => (String::new(), clean.to_string()),
            };
            lines.push(json!({ "at": at, "stream": stream, "text": crate::mcp::redact::line(&rest) }));
        }
    }
    lines.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    Ok(json!({ "lines": lines }))
}

/// One line a person reads: no control characters, at most `max` characters.
fn line(params: &Value, key: &str, max: usize, required: bool) -> Result<Option<String>, CallError> {
    match params.get(key) {
        None | Some(Value::Null) if required => Err(CallError::invalid(format!("This call takes {key}."))),
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string();
            if s.is_empty() && required {
                return Err(CallError::invalid(format!("{key} can't be empty.")));
            }
            Ok(Some(s.chars().take(max).collect()))
        }
        Some(_) => Err(CallError::invalid(format!("{key} must be a string."))),
    }
}

/// What a notification shows, checked: the window shows it.
pub fn notification(params: &Value) -> Result<Value, CallError> {
    let title = line(params, "title", 120, true)?;
    let body = line(params, "body", 500, false)?;
    let tone = match params.get("tone").and_then(Value::as_str).unwrap_or("info") {
        t @ ("info" | "ok" | "warn" | "danger") => t,
        other => {
            return Err(CallError::invalid(format!("A notification's tone is info, ok, warn or danger, not {}.", other.chars().take(20).collect::<String>())));
        }
    };
    Ok(json!({ "title": title, "body": body, "tone": tone }))
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Where `navigate` goes in Quayside. An extension can open Quayside's own pages for a container,
/// an image or an app, and its own pages; nothing else.
pub fn route(ext: &Installed, params: &Value) -> Result<String, CallError> {
    let to = params.get("to").and_then(Value::as_str).unwrap_or_default();
    let named = |key: &str| -> Result<String, CallError> {
        let value = line(params, key, 300, true)?.unwrap_or_default();
        Ok(encode(&value))
    };
    Ok(match to {
        "containers" => "/containers".into(),
        "images" => "/images".into(),
        "apps" => "/apps".into(),
        "container" => {
            let id = named("id")?;
            match params.get("tab").and_then(Value::as_str) {
                None => format!("/containers/{id}"),
                Some(tab @ ("logs" | "terminal" | "files" | "network" | "storage" | "stats" | "inspect")) => format!("/containers/{id}?tab={tab}"),
                Some(_) => return Err(CallError::invalid("A container's tab is logs, terminal, files, network, storage, stats or inspect.")),
            }
        }
        "image" => format!("/images/{}", named("ref")?),
        "app" => format!("/apps/{}", named("name")?),
        "page" => {
            let page = params.get("page").and_then(Value::as_str).unwrap_or_default();
            if !ext.manifest.contributes.pages.iter().any(|p| p.id == page) {
                return Err(CallError::invalid(format!("{} has no page named {}.", ext.manifest.name, page.chars().take(30).collect::<String>())));
            }
            format!("/ext/{}/{page}", ext.id())
        }
        _ => return Err(CallError::invalid("navigate goes to containers, images, apps, a container, an image, an app, or one of the extension's pages.")),
    })
}

/// A link `openExternal` may open: http or https only.
pub fn external(params: &Value) -> Result<String, CallError> {
    let text = params.get("url").and_then(Value::as_str).unwrap_or_default().trim();
    let url = reqwest::Url::parse(text).map_err(|_| CallError::invalid("openExternal takes a web address."))?;
    if !matches!(url.scheme(), "http" | "https") || text.len() > 2048 {
        return Err(CallError::invalid("openExternal opens http and https links only."));
    }
    Ok(url.to_string())
}

// ───────────── The call log ─────────────

/// Arguments as the call log shows them: compact, secrets masked, cut short.
pub fn shown(params: &Value) -> String {
    let mut value = params.clone();
    if let Some(body) = value.get_mut("body").filter(|b| b.is_string()) {
        let len = body.as_str().map_or(0, str::len);
        *body = Value::String(format!("({len} bytes)"));
    }
    crate::mcp::redact::json(&mut value);
    let mut text = if value.as_object().is_some_and(|m| m.is_empty()) || value.is_null() { String::new() } else { value.to_string() };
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

fn record(id: &str, method: &str, params: &Value, started: (u64, Instant), result: &Result<Value, CallError>) {
    let id = super::shown(id);
    let method: String = method.chars().filter(|c| !c.is_control()).take(40).collect();
    let args = shown(params);
    let (outcome, status, error) = match result {
        Ok(_) => (Outcome::Ok, Some("Allowed".to_string()), None),
        Err(e) if matches!(e.code.as_str(), "permission" | "origin" | "off" | "disabled") => {
            (Outcome::Rejected, Some("Refused".to_string()), Some(e.message.clone()))
        }
        Err(e) => (Outcome::Error, None, Some(e.message.clone())),
    };
    telemetry::record(Call {
        id: 0,
        at: started.0,
        kind: CallKind::Extension,
        operation: format!("Extension · {id} · {method}"),
        detail: if args.is_empty() { format!("{id} · {method}") } else { format!("{id} · {method} {args}") },
        duration_ms: started.1.elapsed().as_millis() as u64,
        outcome,
        status,
        error,
        output: None,
        trace: None,
        background: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::quayside::registry::Registry;

    fn hello() -> Installed {
        let registry: Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        registry.get("hello").unwrap().clone()
    }

    const ORIGIN: &str = "http://hello.localhost:5123";

    #[test]
    fn a_call_without_the_permission_is_refused_and_says_what_it_needs() {
        let ext = hello();
        assert!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "containers.list", &json!({})).is_ok());
        let refused = check(Some(&ext), "hello", ORIGIN, ORIGIN, "containers.restart", &json!({ "id": "web" })).unwrap_err();
        assert_eq!(refused.code, "permission");
        assert_eq!(refused.message, "Hello wasn't allowed to restart a container: that needs containers:act, which it wasn't granted.");
        assert_eq!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "logs.read", &json!({ "id": "web" })).unwrap_err().code, "permission");
        assert!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "notify", &json!({ "title": "hi" })).is_ok());
        assert!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "navigate", &json!({ "to": "containers" })).is_ok(), "every extension may open a page");
    }

    #[test]
    fn a_call_from_the_wrong_origin_is_refused() {
        let ext = hello();
        for origin in ["http://evil.localhost:5123", "http://hello.localhost:5124", "null", "http://tauri.localhost", ""] {
            let refused = check(Some(&ext), "hello", origin, ORIGIN, "containers.list", &json!({})).unwrap_err();
            assert_eq!(refused.code, "origin", "{origin}");
            assert!(refused.message.contains("its calls come only from http://hello.localhost:5123"), "{}", refused.message);
        }
    }

    #[test]
    fn calls_for_an_extension_that_is_off_or_missing_are_refused() {
        let mut ext = hello();
        assert_eq!(check(None, "hello", ORIGIN, ORIGIN, "containers.list", &json!({})).unwrap_err().code, "unknown");
        ext.enabled = false;
        assert_eq!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "containers.list", &json!({})).unwrap_err().code, "disabled");
        ext.enabled = true;
        assert_eq!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "containers.delete", &json!({})).unwrap_err().code, "method");
    }

    #[test]
    fn fetch_reaches_only_the_hosts_it_was_granted() {
        let ext = hello();
        assert!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "net.fetch", &json!({ "url": "https://api.github.com/zen" })).is_ok());
        let refused = check(Some(&ext), "hello", ORIGIN, ORIGIN, "net.fetch", &json!({ "url": "https://evil.example/x" })).unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            ("permission", "Hello wasn't allowed to reach evil.example. It can reach api.github.com.")
        );
        assert_eq!(check(Some(&ext), "hello", ORIGIN, ORIGIN, "net.fetch", &json!({ "url": "not a url" })).unwrap_err().code, "invalid");
    }

    #[test]
    fn every_method_is_in_the_sdks_client() {
        let sdk = include_str!("sdk.js");
        for m in METHODS {
            assert!(sdk.contains(&format!("\"{}\"", m.name)), "sdk.js sends {}", m.name);
        }
    }

    #[test]
    fn a_runaway_page_is_paced() {
        let now = Instant::now();
        let allowed = (0..100).filter(|_| pace("pace-test", now)).count();
        assert_eq!(allowed, BURST as usize, "a burst, then nothing until time passes");
        assert!(pace("pace-test", now + Duration::from_millis(100)), "30 a second come back");
        assert!(pace("pace-other", now), "each extension has its own allowance");
    }

    /// What the bridge adds to every call before it reaches the engine: the checks, the pacing and
    /// the masked line for the call log. A median, since the suite runs a thousand tests at once.
    #[test]
    fn the_checks_on_a_call_take_microseconds() {
        let ext = hello();
        let params = json!({ "url": "https://api.github.com/zen", "headers": { "Authorization": "Bearer abc123" } });
        let mut times: Vec<Duration> = (0..501)
            .map(|i| {
                let started = Instant::now();
                let m = check(Some(&ext), "hello", ORIGIN, ORIGIN, "net.fetch", &params).unwrap();
                assert!(pace(&format!("pace-time-{i}"), started));
                let line = shown(&params);
                assert!(!line.is_empty() && m.name == "net.fetch");
                started.elapsed()
            })
            .collect();
        times.sort();
        let median = times[times.len() / 2];
        println!("checking, pacing and masking one call: median {median:?}, p95 {:?}", times[times.len() * 95 / 100]);
        assert!(median < Duration::from_millis(1), "{median:?}");
    }

    #[test]
    fn navigation_stays_inside_quayside() {
        let ext = hello();
        assert_eq!(route(&ext, &json!({ "to": "container", "id": "shop web/1" })).unwrap(), "/containers/shop%20web%2F1");
        assert_eq!(route(&ext, &json!({ "to": "container", "id": "web", "tab": "logs" })).unwrap(), "/containers/web?tab=logs");
        assert_eq!(route(&ext, &json!({ "to": "image", "ref": "nginx:1.29" })).unwrap(), "/images/nginx%3A1.29");
        assert_eq!(route(&ext, &json!({ "to": "page", "page": "home" })).unwrap(), "/ext/hello/home");
        assert!(route(&ext, &json!({ "to": "page", "page": "settings" })).is_err(), "only its own pages");
        assert!(route(&ext, &json!({ "to": "settings" })).is_err());
        assert!(route(&ext, &json!({ "to": "container", "id": "web", "tab": "../../settings" })).is_err());
        assert_eq!(external(&json!({ "url": "https://github.com/x" })).unwrap(), "https://github.com/x");
        for bad in ["file:///C:/Windows/win.ini", "javascript:alert(1)", "quayside://open/settings", "x"] {
            assert!(external(&json!({ "url": bad })).is_err(), "{bad}");
        }
    }

    #[test]
    fn notifications_are_one_plain_line_each() {
        assert_eq!(notification(&json!({ "title": "Hi\nthere", "tone": "ok" })).unwrap(), json!({ "title": "Hi there", "body": null, "tone": "ok" }));
        assert!(notification(&json!({ "title": "" })).is_err());
        assert!(notification(&json!({ "title": "x", "tone": "loud" })).is_err());
        assert_eq!(notification(&json!({ "title": "x".repeat(200) })).unwrap()["title"].as_str().unwrap().len(), 120);
    }

    #[test]
    fn the_call_log_masks_secrets_and_bodies() {
        let shown = shown(
            &json!({ "url": "https://api.github.com/x?access_token=ghp_abcdefghijklmnopqrstuvwxyz", "headers": { "Authorization": "Bearer abc123" }, "body": "password=hunter2" }),
        );
        assert!(!shown.contains("ghp_abcdefghijklmnopqrstuvwxyz") && !shown.contains("abc123") && !shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("(16 bytes)"), "{shown}");
        assert_eq!(super::shown(&json!({})), "");
    }
}
