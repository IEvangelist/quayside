//! Managed settings: the policy an organization deploys to set, lock or hide parts of Quayside.
//!
//! Quayside reads it when it starts, and again when View Policy asks, from these places in order.
//! An earlier place wins over a later one key by key, so a policy for your account can't undo one
//! for every user of the computer:
//!
//! - Windows: `HKLM\SOFTWARE\Policies\Quayside`, then `HKCU\SOFTWARE\Policies\Quayside`. Each can
//!   hold a `Policy` string value with the whole policy as JSON, plus typed values and subkeys
//!   named like its keys (`Features`, `Settings`, `Updates\Channel`), which win over the JSON.
//! - macOS: `/Library/Managed Preferences/<user>/dev.quayside.app.plist`, then
//!   `/Library/Managed Preferences/dev.quayside.app.plist`, as configuration profiles install them.
//! - Linux: `/etc/quayside/policy.json`.
//! - The JSON file `QUAYSIDE_POLICY_FILE` names, last of all, for tests.
//!
//! Nothing in a policy is fatal. A key Quayside doesn't know, or a value it can't use, is skipped
//! and listed under Diagnostics. A policy never leaves this computer.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, RwLock},
    time::Instant,
};

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::{
    locks::RwLockExt,
    telemetry::{Health, HealthCheck},
};

/// The schema version this Quayside reads.
pub const VERSION: u64 = 1;
/// Names a JSON policy file read after the OS's own places, for tests.
pub const ENV: &str = "QUAYSIDE_POLICY_FILE";
/// Sent to the window when a policy read again differs from the one before.
pub const EVENT: &str = "policy-changed";
/// The most Quayside reads from one place.
const MAX_BYTES: u64 = 1 << 20;
/// How deep registry keys and property lists are read.
#[cfg(any(windows, target_os = "macos", test))]
const MAX_DEPTH: usize = 6;
/// The most values or subkeys read from one registry key.
#[cfg(windows)]
const MAX_ITEMS: u32 = 512;
/// What a masked value shows instead.
const MASK: &str = "••••";
#[cfg(windows)]
const REGISTRY_KEY: &str = r"SOFTWARE\Policies\Quayside";
#[cfg(target_os = "macos")]
const PLIST: &str = "dev.quayside.app.plist";
#[cfg(target_os = "linux")]
const LINUX_FILE: &str = "/etc/quayside/policy.json";

/// The settings a policy can set or lock, by the name the app keeps each under. The first group is
/// the window's preferences (`src/lib/preferences.tsx`); `src/test/policy.test.ts` checks every one
/// of them is listed. A setting saved by the backend joins this list when a policy may set it.
pub const SETTINGS: &[&str] = &[
    "language",
    "theme",
    "palette",
    "accent",
    "accentReach",
    "density",
    "motion",
    "textScale",
    "fontUi",
    "fontMono",
    "fontProse",
    "desktopNotifications",
    "notifyOnSuccess",
    "notifyOnFailure",
    "notifyOnDisconnect",
    "logTimestamps",
    "logWrap",
    "sidebarCollapsed",
    "closeToTray",
    "nativeTitleBar",
    "logMaxLines",
    "diagnosticsDays",
    "diagnosticsMaxMb",
    "scanWith",
    "updateMode",
    "updateChannel",
    "imageUpdateChecks",
    "singleKeyShortcuts",
    "flightRecordMb",
    "flightEventsShown",
    "flightStepSeconds",
    "imageSuggestions",
];

/// The AI providers a policy can allow, by the names `ai.json` uses.
pub const AI_PROVIDERS: &[&str] = &["copilot", "openAi", "local"];
/// The MCP scopes `mcp.defaultPolicy` sets, and the levels it sets them to.
const MCP_SCOPES: &[&str] = &["engine", "kube", "sandbox"];
const MCP_LEVELS: &[&str] = &["ask", "allowChanges", "readOnly"];
/// Keys a policy sets that a setting in the window follows: `updates.channel` locks the channel.
const SETTING_ALIASES: &[(&str, &str)] = &[("updates.channel", "updateChannel"), ("updates.mode", "updateMode")];

/// What a policy says about one Labs feature.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    /// On, and the user can't turn it off.
    On,
    /// Off, and the user can't turn it on.
    Off,
    /// Off and left out of Labs.
    Hidden,
}

/// Who a place's policy applies to.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// Every user of this computer.
    Machine,
    /// Your account. Linux has no per-account place.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    User,
    /// The file `QUAYSIDE_POLICY_FILE` names.
    Test,
}

/// A place Quayside found a policy, and how many of the keys that apply came from it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub location: String,
    pub scope: Scope,
    pub keys: usize,
}

/// A key Quayside skipped: one it doesn't know, a value it can't use, or a place it couldn't read.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// The key, such as `updates.channel`; empty for the whole place.
    pub key: String,
    pub source: String,
    pub problem: String,
}

/// A setting a policy sets: locked, or the value a new install starts with and Reset goes back to.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub key: String,
    pub value: Value,
    pub locked: bool,
    pub source: String,
}

/// The policy that applies, after reading every place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policy {
    sources: Vec<Source>,
    /// Each key that applies (`features.energy`, `updates.channel`) with the place that set it.
    keys: BTreeMap<String, (Value, usize)>,
    unknown: Vec<Issue>,
    issues: Vec<Issue>,
    read_ms: f64,
}

impl Policy {
    /// Whether any key applies.
    pub fn managed(&self) -> bool {
        !self.keys.is_empty()
    }

    fn entry(&self, key: &str) -> Option<(&Value, &str)> {
        self.keys.get(key).map(|(value, source)| (value, self.sources[*source].location.as_str()))
    }

    pub fn has(&self, key: &str) -> bool {
        self.keys.contains_key(key)
    }

    /// A key's value as checked, whatever its shape, and where it's set.
    pub fn value(&self, key: &str) -> Option<(&Value, &str)> {
        self.entry(key)
    }

    /// What the policy says about a Labs feature, by its id, and where it says it.
    pub fn rule(&self, feature: &str) -> Option<(Rule, &str)> {
        let (value, source) = self.entry(&format!("features.{feature}"))?;
        let rule = match value.as_str()? {
            "on" => Rule::On,
            "off" => Rule::Off,
            _ => Rule::Hidden,
        };
        Some((rule, source))
    }

    pub fn boolean(&self, key: &str) -> Option<(bool, &str)> {
        self.entry(key).and_then(|(v, source)| v.as_bool().map(|b| (b, source)))
    }

    pub fn text(&self, key: &str) -> Option<(&str, &str)> {
        self.entry(key).and_then(|(v, source)| v.as_str().map(|t| (t, source)))
    }

    pub fn strings(&self, key: &str) -> Option<(Vec<String>, &str)> {
        let (value, source) = self.entry(key)?;
        Some((value.as_array()?.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(), source))
    }

    /// A key set as a value that's locked unless the policy says otherwise (`network.mode`): the
    /// value, whether it's locked, and where it's set.
    pub fn pinned(&self, key: &str) -> Option<(&Value, bool, &str)> {
        let (value, source) = self.entry(key)?;
        Some((value.get("value")?, value.get("locked").and_then(Value::as_bool).unwrap_or(true), source))
    }

    /// Every setting the policy sets, with `updates.*` as the settings they lock.
    pub fn settings(&self) -> Vec<Setting> {
        let mut settings: Vec<Setting> = self
            .keys
            .iter()
            .filter_map(|(key, (value, source))| {
                let key = key.strip_prefix("settings.")?;
                Some(Setting {
                    key: key.to_string(),
                    value: value.get("value").cloned().unwrap_or(Value::Null),
                    locked: value.get("locked").and_then(Value::as_bool).unwrap_or(true),
                    source: self.sources[*source].location.clone(),
                })
            })
            .collect();
        for (alias, key) in SETTING_ALIASES {
            if settings.iter().any(|s| s.key == *key) {
                continue;
            }
            if let Some((value, source)) = self.entry(alias) {
                settings.push(Setting { key: key.to_string(), value: value.clone(), locked: true, source: source.to_string() });
            }
        }
        settings
    }

    /// The level `mcp.defaultPolicy` gives a scope kind (`engine`, `kube` or `sandbox`).
    pub fn mcp_default(&self, scope: &str) -> Option<&str> {
        self.text(&format!("mcp.defaultPolicy.{scope}")).map(|(level, _)| level)
    }

    /// Why the policy refuses an AI provider (`copilot`, `openAi` or `local`), if it does.
    pub fn ai_refusal(&self, provider: &str) -> Option<String> {
        if let Some((true, _)) = self.boolean("ai.off") {
            return Some("Your organization turned off AI in Quayside.".into());
        }
        let (allowed, _) = self.strings("ai.allowedProviders")?;
        (!allowed.iter().any(|a| a == provider)).then(|| {
            let names: Vec<&str> = allowed.iter().map(|a| provider_name(a)).collect();
            if names.is_empty() {
                "Your organization doesn't allow any AI provider in Quayside.".to_string()
            } else {
                format!("Your organization allows {} for AI in Quayside.", or_list(&names))
            }
        })
    }

    /// The view View Policy shows: every key with its place, secrets masked.
    pub fn view(&self) -> View {
        let entries = self
            .keys
            .iter()
            .map(|(key, (value, source))| {
                let (value, secret) = shown(key, value);
                Entry { key: key.clone(), value, source: self.sources[*source].location.clone(), secret }
            })
            .collect();
        View {
            managed: self.managed(),
            sources: self.sources.clone(),
            entries,
            settings: self.settings(),
            unknown: self.unknown.clone(),
            issues: self.issues.clone(),
            read_ms: self.read_ms,
        }
    }
}

fn provider_name(id: &str) -> &str {
    match id {
        "copilot" => "GitHub Copilot",
        "openAi" => "an OpenAI-compatible provider",
        "local" => "a local model",
        other => other,
    }
}

/// "a, b or c".
fn or_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// One key as View Policy shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub key: String,
    pub value: Value,
    pub source: String,
    /// Part of the value was masked.
    pub secret: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub managed: bool,
    pub sources: Vec<Source>,
    pub entries: Vec<Entry>,
    pub settings: Vec<Setting>,
    pub unknown: Vec<Issue>,
    pub issues: Vec<Issue>,
    pub read_ms: f64,
}

// ───────────── Masking ─────────────

/// A value as View Policy shows it: header values masked, and passwords and secret-looking query
/// parameters in URLs.
fn shown(key: &str, value: &Value) -> (Value, bool) {
    match (key, value) {
        ("reporting.headers", Value::Object(headers)) => (Value::Object(headers.keys().map(|k| (k.clone(), json!(MASK))).collect()), !headers.is_empty()),
        ("reporting.endpoint" | "tools.mirror", Value::String(url)) => {
            let (url, masked) = masked_url(url);
            (Value::String(url), masked)
        }
        ("network.pacUrl", Value::Object(pinned)) => {
            let mut shown = pinned.clone();
            let (url, masked) = masked_url(pinned.get("value").and_then(Value::as_str).unwrap_or_default());
            shown.insert("value".into(), Value::String(url));
            (Value::Object(shown), masked)
        }
        // A PEM certificate is long and says nothing at a glance: its fingerprint does.
        ("network.certificates", Value::Array(items)) => {
            let shown = items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| match crate::http::certs::parse_file(item.as_bytes()) {
                    Ok(ders) if item.contains("-----BEGIN") => {
                        let prints: Vec<String> = ders.iter().map(|der| crate::http::certs::fingerprint(der)[..16].to_string()).collect();
                        Value::String(format!("PEM certificate, SHA-256 {}…", prints.join("…, ")))
                    }
                    _ => Value::String(item.to_string()),
                })
                .collect();
            (Value::Array(shown), false)
        }
        // A PEM key is long and says nothing at a glance: its fingerprint does.
        ("registries.requireSigned", Value::Array(items)) => {
            (Value::Array(items.iter().filter_map(Value::as_str).map(|item| Value::String(crate::org::signed::shown(item))).collect()), false)
        }
        ("bundles.publicKey", Value::String(text)) => (Value::String(crate::org::bundle::signing::shown(text)), false),
        _ => (value.clone(), false),
    }
}

/// A URL with its password and secret-looking query values masked, and whether anything was.
fn masked_url(text: &str) -> (String, bool) {
    let Ok(url) = reqwest::Url::parse(text) else { return (text.to_string(), false) };
    let mut masked = false;
    let mut out = format!("{}://", url.scheme());
    if !url.username().is_empty() {
        out.push_str(url.username());
        if url.password().is_some() {
            out.push(':');
            out.push_str(MASK);
            masked = true;
        }
        out.push('@');
    }
    out.push_str(url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        out.push_str(&format!(":{port}"));
    }
    out.push_str(url.path());
    if url.query().is_some() {
        let pairs: Vec<String> = url
            .query_pairs()
            .map(|(k, v)| {
                if crate::telemetry::secretish(&k) || crate::telemetry::looks_like_token(&v) {
                    masked = true;
                    format!("{k}={MASK}")
                } else {
                    format!("{k}={v}")
                }
            })
            .collect();
        out.push('?');
        out.push_str(&pairs.join("&"));
    }
    (out, masked)
}

// ───────────── Checking a policy ─────────────

/// What one place sets, checked.
#[derive(Default, Debug, PartialEq)]
struct Checked {
    keys: Vec<(String, Value)>,
    unknown: Vec<String>,
    problems: Vec<(String, String)>,
}

type Check = fn(&Value) -> Result<Value, String>;

impl Checked {
    fn put(&mut self, key: String, value: &Value, check: Check) {
        match check(value) {
            Ok(value) => self.keys.push((key, value)),
            Err(problem) => self.problems.push((key, problem)),
        }
    }

    /// A section of named keys, such as `updates`.
    fn fields(&mut self, section: &str, value: &Value, fields: &[(&str, Check)]) {
        let Some(map) = value.as_object() else {
            self.problems.push((section.into(), "Expected an object of keys.".into()));
            return;
        };
        for (name, value) in map {
            match fields.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
                Some((known, check)) => self.put(format!("{section}.{known}"), value, *check),
                None => self.unknown.push(format!("{section}.{name}")),
            }
        }
    }

    /// A map whose entries are keys of their own, such as `features.energy`.
    fn each(&mut self, section: &str, value: &Value, name: fn(&str) -> Option<String>, check: Check) {
        let Some(map) = value.as_object() else {
            self.problems.push((section.into(), "Expected an object of keys.".into()));
            return;
        };
        for (key, value) in map {
            match name(key) {
                Some(known) => self.put(format!("{section}.{known}"), value, check),
                None => self.unknown.push(format!("{section}.{key}")),
            }
        }
    }
}

/// Checks a policy key by key against schema version 1.
fn check(policy: &Value) -> Checked {
    let mut out = Checked::default();
    let Some(root) = policy.as_object() else {
        out.problems.push((String::new(), "A policy is a JSON object.".into()));
        return out;
    };
    for (name, value) in root {
        match name.to_ascii_lowercase().as_str() {
            "version" => match value.as_u64() {
                Some(VERSION) => {}
                Some(n) => out
                    .problems
                    .push(("version".into(), format!("This Quayside reads version {VERSION}, so it applied only the keys it knows from version {n}."))),
                None => out.problems.push(("version".into(), "Expected a number.".into())),
            },
            "features" => out.each("features", value, feature_name, feature_rule),
            "settings" => out.each("settings", value, setting_name, setting),
            "registries" => out.fields("registries", value, &[("allow", registry_list), ("mirrors", mirrors), ("requireSigned", require_signed)]),
            "updates" => out.fields("updates", value, &[("channel", update_channel), ("mode", update_mode)]),
            "network" => out.fields(
                "network",
                value,
                &[
                    ("mode", network_mode),
                    ("httpProxy", network_proxy),
                    ("httpsProxy", network_proxy),
                    ("bypass", network_bypass),
                    ("pacUrl", network_pac),
                    ("certificates", network_certificates),
                    ("containerProxy", network_switch),
                    ("containerCertificates", network_switch),
                ],
            ),
            "ai" => out.fields("ai", value, &[("off", boolean), ("allowedProviders", providers)]),
            "mcp" => match value.as_object() {
                Some(map) => {
                    for (name, value) in map {
                        if name.eq_ignore_ascii_case("enabled") {
                            out.put("mcp.enabled".into(), value, boolean);
                        } else if name.eq_ignore_ascii_case("defaultPolicy") {
                            out.each("mcp.defaultPolicy", value, mcp_scope, mcp_level);
                        } else {
                            out.unknown.push(format!("mcp.{name}"));
                        }
                    }
                }
                None => out.problems.push(("mcp".into(), "Expected an object of keys.".into())),
            },
            "tools" => out.fields("tools", value, &[("mirror", https_url)]),
            "bundles" => out.fields("bundles", value, &[("publicKey", bundle_key)]),
            "reporting" => out.fields("reporting", value, &[("endpoint", https_url), ("headers", headers), ("interval", minutes), ("includeNames", boolean)]),
            _ => out.unknown.push(name.clone()),
        }
    }
    out
}

fn feature_name(name: &str) -> Option<String> {
    crate::features::FeatureId::parse(&name.to_ascii_lowercase()).map(|id| id.as_str().to_string())
}

fn setting_name(name: &str) -> Option<String> {
    SETTINGS.iter().find(|s| s.eq_ignore_ascii_case(name)).map(|s| s.to_string())
}

fn mcp_scope(name: &str) -> Option<String> {
    MCP_SCOPES.iter().find(|s| s.eq_ignore_ascii_case(name)).map(|s| s.to_string())
}

fn quoted_list(options: &[&str]) -> String {
    let quoted: Vec<String> = options.iter().map(|o| format!("\"{o}\"")).collect();
    let quoted: Vec<&str> = quoted.iter().map(String::as_str).collect();
    or_list(&quoted)
}

fn one_of(value: &Value, options: &[&str]) -> Result<Value, String> {
    let text = value.as_str().map(str::trim).unwrap_or_default();
    options.iter().find(|o| o.eq_ignore_ascii_case(text)).map(|o| json!(o)).ok_or_else(|| format!("Expected {}.", quoted_list(options)))
}

fn boolean(value: &Value) -> Result<Value, String> {
    match value {
        Value::Bool(b) => Ok(json!(b)),
        Value::Number(n) if matches!(n.as_u64(), Some(0 | 1)) => Ok(json!(n.as_u64() == Some(1))),
        Value::String(s) if ["true", "1"].contains(&s.trim().to_ascii_lowercase().as_str()) => Ok(json!(true)),
        Value::String(s) if ["false", "0"].contains(&s.trim().to_ascii_lowercase().as_str()) => Ok(json!(false)),
        _ => Err("Expected true or false.".into()),
    }
}

fn feature_rule(value: &Value) -> Result<Value, String> {
    match value {
        Value::Bool(true) => Ok(json!("on")),
        Value::Bool(false) => Ok(json!("off")),
        Value::Number(n) => match n.as_u64() {
            Some(1) => Ok(json!("on")),
            Some(0) => Ok(json!("off")),
            Some(2) => Ok(json!("hidden")),
            _ => Err(format!("Expected {}.", quoted_list(&["on", "off", "hidden"]))),
        },
        _ => one_of(value, &["on", "off", "hidden"]),
    }
}

fn update_channel(value: &Value) -> Result<Value, String> {
    one_of(value, &["stable", "preview"])
}

fn update_mode(value: &Value) -> Result<Value, String> {
    one_of(value, &["auto", "notify", "manual"])
}

fn mcp_level(value: &Value) -> Result<Value, String> {
    one_of(value, MCP_LEVELS)
}

/// `{ "value": v, "locked": true or false }`, or just the value, which is locked.
fn unpin(value: &Value) -> Result<(&Value, bool), String> {
    match value {
        Value::Object(map) => {
            let mut inner = None;
            let mut locked = false;
            for (name, v) in map {
                if name.eq_ignore_ascii_case("value") {
                    inner = Some(v);
                } else if name.eq_ignore_ascii_case("locked") {
                    locked = boolean(v).map_err(|_| "Expected \"locked\" to be true or false.".to_string())?.as_bool().unwrap_or(true);
                } else {
                    return Err(format!("Expected only \"value\" and \"locked\", not \"{name}\"."));
                }
            }
            Ok((inner.ok_or_else(|| "Expected a \"value\".".to_string())?, locked))
        }
        other => Ok((other, true)),
    }
}

fn setting(value: &Value) -> Result<Value, String> {
    let (value, locked) = unpin(value)?;
    match value {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => Ok(json!({ "value": value, "locked": locked })),
        _ => Err("Expected a string, a number, or true or false.".into()),
    }
}

/// A network setting: its value checked by `check`, kept with whether it's locked.
fn pinned(value: &Value, check: Check) -> Result<Value, String> {
    let (value, locked) = unpin(value)?;
    Ok(json!({ "value": check(value)?, "locked": locked }))
}

fn network_mode(value: &Value) -> Result<Value, String> {
    pinned(value, |v| one_of(v, &["system", "manual", "pac", "off"]))
}

/// A switch in Settings > Network, such as passing the proxy to new containers.
fn network_switch(value: &Value) -> Result<Value, String> {
    pinned(value, boolean)
}

/// A proxy address as Settings > Network takes it; empty leaves it unset.
fn network_proxy(value: &Value) -> Result<Value, String> {
    pinned(value, |v| {
        let text = v.as_str().map(str::trim).ok_or("Expected a proxy address, such as http://proxy.contoso.com:8080.")?;
        if text.len() > 2048 {
            return Err("That address is too long.".into());
        }
        if !text.is_empty() {
            crate::http::settings::proxy_url(text)?;
        }
        Ok(json!(text))
    })
}

/// Addresses that skip the proxy, as a list or one string separated by commas.
fn network_bypass(value: &Value) -> Result<Value, String> {
    pinned(value, |v| {
        let joined = list(v)?.join(", ");
        if joined.len() > crate::http::bypass::MAX_LEN {
            return Err("The list is too long.".into());
        }
        let invalid = crate::http::bypass::Bypass::invalid(&joined);
        if !invalid.is_empty() {
            return Err(format!(
                "These can't skip the proxy: {}. Use host names, domains such as .contoso.com, addresses or networks such as 10.0.0.0/8.",
                invalid.join(", ")
            ));
        }
        Ok(json!(joined))
    })
}

fn network_pac(value: &Value) -> Result<Value, String> {
    pinned(value, |v| {
        let text = v.as_str().map(str::trim).ok_or("Expected the address of an auto-config script.")?;
        if text.len() > 2048 {
            return Err("That address is too long.".into());
        }
        if !text.is_empty() {
            crate::http::settings::pac_url(text)?;
        }
        Ok(json!(text))
    })
}

/// Certificates Quayside and its tools trust: PEM text, or full paths to PEM or DER files. They're
/// always in effect, so there's no `locked`. Files are read later, off the startup path.
fn network_certificates(value: &Value) -> Result<Value, String> {
    const MARKER: &str = "-----BEGIN CERTIFICATE-----";
    let items: Vec<String> = match value {
        Value::Array(items) => items
            .iter()
            .map(|i| i.as_str().map(|s| s.trim().to_string()).ok_or_else(|| "Expected a list of certificate files or PEM certificates.".to_string()))
            .collect::<Result<_, _>>()?,
        Value::String(s) if s.contains(MARKER) => vec![s.trim().to_string()],
        Value::String(s) => s.split([';', '\n']).map(|i| i.trim().to_string()).collect(),
        Value::Object(_) => return Err("Quayside always trusts a policy's certificates, so list them without \"value\" and \"locked\".".into()),
        _ => return Err("Expected a list of certificate files or PEM certificates.".into()),
    };
    let items: Vec<String> = items.into_iter().filter(|i| !i.is_empty()).collect();
    if items.len() > crate::http::certs::MAX_CERTS {
        return Err(format!("Expected at most {} certificates.", crate::http::certs::MAX_CERTS));
    }
    for item in &items {
        if item.contains(MARKER) {
            for der in crate::http::certs::parse_file(item.as_bytes())? {
                crate::http::certs::read(&der)?;
            }
        } else if item.len() > 1024 || !std::path::Path::new(item).is_absolute() {
            return Err(format!("{item} isn't a full path to a certificate file or a PEM certificate."));
        }
    }
    Ok(json!(items))
}

/// A list as an array of strings, or one string of items separated by commas.
fn list(value: &Value) -> Result<Vec<String>, String> {
    let items: Vec<String> = match value {
        Value::Array(items) => {
            items.iter().map(|i| i.as_str().map(|s| s.trim().to_string()).ok_or_else(|| "Expected a list of strings.".to_string())).collect::<Result<_, _>>()?
        }
        Value::String(s) => s.split([',', ';', '\n']).map(|i| i.trim().to_string()).collect(),
        _ => return Err("Expected a list of strings.".into()),
    };
    let items: Vec<String> = items.into_iter().filter(|i| !i.is_empty()).collect();
    if items.len() > 500 || items.iter().any(|i| i.len() > 512) {
        return Err("The list is too long.".into());
    }
    Ok(items)
}

/// A registry host and optional path prefix: `mcr.microsoft.com`, `*.azurecr.io`, `ghcr.io/contoso`.
pub(crate) fn registry_pattern(text: &str) -> bool {
    let (host, path) = text.split_once('/').unwrap_or((text, ""));
    let host = host.strip_prefix("*.").unwrap_or(host);
    let (name, port) = host.rsplit_once(':').map_or((host, None), |(n, p)| (n, Some(p)));
    let labels = !name.is_empty() && name.split('.').all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !l.starts_with('-'));
    let port = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()));
    let path = path.split('/').all(|seg| seg != "..") && path.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    labels && port && path
}

fn registry_list(value: &Value) -> Result<Value, String> {
    let items: Vec<String> = list(value)?.into_iter().map(|i| i.to_ascii_lowercase()).collect();
    match items.iter().find(|i| !registry_pattern(i)) {
        Some(bad) => Err(format!("{bad} isn't a registry such as mcr.microsoft.com, *.azurecr.io or ghcr.io/contoso.")),
        None => Ok(json!(items)),
    }
}

/// `registries.mirrors`: each registry with its mirrors in the order to try them. Given as
/// `{ "docker.io": [...] }`, which locks them, or `{ "value": { ... }, "locked": false }`, and
/// kept as `{ "value": ..., "locked": ... }` with each registry and mirror normalized.
fn mirrors(value: &Value) -> Result<Value, String> {
    use crate::engine::mirrors::{MAX_MIRRORS, MAX_REGISTRIES, parse_mirror, parse_upstream};
    let Some(object) = value.as_object() else { return Err("Expected an object of registries, each with a list of mirrors.".into()) };
    let pinned = object.keys().any(|k| k.eq_ignore_ascii_case("value"))
        && object.iter().all(|(k, v)| (k.eq_ignore_ascii_case("value") && v.is_object()) || k.eq_ignore_ascii_case("locked"));
    let (map, locked) = if pinned {
        let (inner, locked) = unpin(value)?;
        (inner.as_object().ok_or("Expected \"value\" to be an object of registries, each with a list of mirrors.")?, locked)
    } else {
        (object, true)
    };
    if map.len() > MAX_REGISTRIES {
        return Err(format!("Expected mirrors for at most {MAX_REGISTRIES} registries."));
    }
    let mut out = Map::new();
    for (upstream, mirrors) in map {
        let upstream = parse_upstream(upstream).map_err(|_| format!("{} isn't a registry such as docker.io or ghcr.io.", upstream.trim()))?;
        let mut urls: Vec<String> = Vec::new();
        for item in list(mirrors)? {
            let mirror = parse_mirror(&item)?;
            if !urls.contains(&mirror.url) {
                urls.push(mirror.url);
            }
        }
        if urls.len() > MAX_MIRRORS {
            return Err(format!("Expected at most {MAX_MIRRORS} mirrors for {upstream}."));
        }
        out.insert(upstream, json!(urls));
    }
    Ok(json!({ "value": out, "locked": locked }))
}

/// `registries.requireSigned`: `true` for any signature cosign can check, `false`, or who may sign.
/// Each signer is a public key (PEM text, a full path to a `.pub` or `.pem` file, or an `https://`
/// URL ending in one) or a certificate identity, where `*` matches any run of characters.
fn require_signed(value: &Value) -> Result<Value, String> {
    const EXPECTED: &str = "Expected true or false, or a list of signer identities and public keys.";
    let items: Vec<String> = match value {
        Value::Array(items) => items.iter().map(|i| i.as_str().map(|s| s.trim().to_string()).ok_or_else(|| EXPECTED.to_string())).collect::<Result<_, _>>()?,
        Value::String(s) if s.contains(crate::org::signed::PEM_START) => vec![s.trim().to_string()],
        Value::String(s) if boolean(value).is_err() => s.split([',', ';', '\n']).map(|i| i.trim().to_string()).collect(),
        Value::Bool(_) | Value::Number(_) | Value::String(_) => return boolean(value).map_err(|_| EXPECTED.to_string()),
        _ => return Err(EXPECTED.into()),
    };
    let items: Vec<String> = items.into_iter().filter(|i| !i.is_empty()).collect();
    if items.is_empty() {
        return Err("List at least one signer, or use true for any signature cosign can check.".into());
    }
    if items.len() > 100 {
        return Err("Expected at most 100 signers.".into());
    }
    for item in &items {
        crate::org::signed::Signer::parse(item)?;
    }
    Ok(json!(items))
}

fn providers(value: &Value) -> Result<Value, String> {
    let mut out = Vec::new();
    for item in list(value)? {
        match AI_PROVIDERS.iter().find(|p| p.eq_ignore_ascii_case(&item)) {
            Some(p) => out.push(*p),
            None => return Err(format!("{item} isn't a provider Quayside knows. Use {}.", quoted_list(AI_PROVIDERS))),
        }
    }
    Ok(json!(out))
}

/// An https:// URL, or http:// to this computer.
fn https_url(value: &Value) -> Result<Value, String> {
    let text = value.as_str().map(str::trim).unwrap_or_default();
    let ok = text.len() <= 2048
        && reqwest::Url::parse(text).is_ok_and(|url| {
            url.host_str().is_some_and(|h| !h.is_empty())
                && (url.scheme() == "https" || (url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
        });
    if ok { Ok(json!(text)) } else { Err("Expected an https:// URL.".into()) }
}

fn bundle_key(value: &Value) -> Result<Value, String> {
    let text = value.as_str().map(str::trim).unwrap_or_default();
    crate::org::bundle::signing::check_text(text).map(|()| json!(text))
}

fn headers(value: &Value) -> Result<Value, String> {
    let Some(map) = value.as_object() else { return Err("Expected an object of header names and values.".into()) };
    let token = |name: &str| (1..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c));
    for (name, v) in map {
        if !token(name) {
            return Err(format!("{name} isn't a header name."));
        }
        match v.as_str() {
            Some(s) if s.len() <= 4096 && !s.contains(['\r', '\n']) => {}
            _ => return Err(format!("The value for {name} isn't a header value.")),
        }
    }
    Ok(value.clone())
}

fn minutes(value: &Value) -> Result<Value, String> {
    let n = match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    match n {
        Some(n) if (5..=1440).contains(&n) => Ok(json!(n)),
        _ => Err("Expected a number of minutes from 5 to 1440.".into()),
    }
}

// ───────────── Reading ─────────────

/// One place a policy was found: what it holds, and anything that stopped part of it being read.
struct Found {
    location: String,
    scope: Scope,
    value: Option<Value>,
    problem: Option<String>,
}

/// Lays `top` over `base`: objects merge key by key, ignoring case, and anything else replaces.
#[cfg(any(windows, target_os = "macos", test))]
fn overlay(base: &mut Value, top: Value) {
    match (base, top) {
        (Value::Object(base), Value::Object(top)) => {
            for (key, value) in top {
                let existing = base.keys().find(|k| k.eq_ignore_ascii_case(&key)).cloned();
                match existing.and_then(|k| base.get_mut(&k)) {
                    Some(slot) => overlay(slot, value),
                    None => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, top) => *base = top,
    }
}

/// Parses a whole policy held as JSON text, as the registry's `Policy` value or a plist's.
#[cfg(any(windows, target_os = "macos", test))]
fn embedded(text: &str) -> Result<Value, String> {
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err("The Policy value isn't a JSON object.".into()),
        Err(e) => Err(format!("The Policy value isn't valid JSON: {e}.")),
    }
}

/// A registry key as Quayside read it, keeping the registry's own types.
#[cfg(any(windows, test))]
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RegKey {
    pub values: Vec<(String, RegValue)>,
    pub keys: Vec<(String, RegKey)>,
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RegValue {
    Sz(String),
    Dword(u32),
    Qword(u64),
    MultiSz(Vec<String>),
    Other,
}

/// `Updates` → `updates`, `RequireSigned` → `requireSigned`.
#[cfg(any(windows, test))]
fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_ascii_lowercase().to_string() + chars.as_str()).unwrap_or_default()
}

#[cfg(any(windows, test))]
fn typed(key: &RegKey, root: bool) -> Value {
    let mut map = Map::new();
    for (name, value) in &key.values {
        if name.is_empty() || (root && name.eq_ignore_ascii_case("Policy")) {
            continue;
        }
        let value = match value {
            RegValue::Sz(s) => json!(s),
            RegValue::Dword(n) => json!(n),
            RegValue::Qword(n) => json!(n),
            RegValue::MultiSz(items) => json!(items),
            RegValue::Other => continue,
        };
        map.insert(lower_first(name), value);
    }
    for (name, sub) in &key.keys {
        map.insert(lower_first(name), typed(sub, false));
    }
    Value::Object(map)
}

/// The policy a registry key holds: its `Policy` string as JSON, with the typed values and subkeys
/// laid over it, and why the `Policy` string couldn't be used, if it couldn't.
#[cfg(any(windows, test))]
pub(crate) fn from_registry(key: &RegKey) -> (Value, Option<String>) {
    let mut problem = None;
    let mut policy = json!({});
    if let Some((_, RegValue::Sz(text))) = key.values.iter().find(|(name, _)| name.eq_ignore_ascii_case("Policy")) {
        match embedded(text) {
            Ok(value) => policy = value,
            Err(e) => problem = Some(e),
        }
    }
    overlay(&mut policy, typed(key, true));
    (policy, problem)
}

#[cfg(windows)]
pub(crate) mod registry {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_QWORD, REG_SZ, RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
            RegQueryInfoKeyW,
        },
    };

    use super::{MAX_BYTES, MAX_DEPTH, MAX_ITEMS, RegKey, RegValue};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Closes the key when dropped.
    struct Open(HKEY);

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: the handle came from RegOpenKeyExW and is closed only here, once.
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn open(parent: HKEY, path: &str) -> Result<Option<Open>, std::io::Error> {
        let name = wide(path);
        let mut key: HKEY = null_mut();
        // SAFETY: `name` is NUL-terminated and outlives the call; `key` receives the handle.
        let status = unsafe { RegOpenKeyExW(parent, name.as_ptr(), 0, KEY_READ, &mut key) };
        match status {
            ERROR_SUCCESS => Ok(Some(Open(key))),
            ERROR_FILE_NOT_FOUND => Ok(None),
            other => Err(std::io::Error::from_raw_os_error(other as i32)),
        }
    }

    /// The key `path` under `root` and everything in it, or `None` when it doesn't exist.
    pub fn read(root: HKEY, path: &str) -> Result<Option<RegKey>, std::io::Error> {
        Ok(open(root, path)?.map(|key| tree(&key, 0)))
    }

    fn tree(key: &Open, depth: usize) -> RegKey {
        let mut out = RegKey::default();
        let (mut subkeys, mut max_subkey, mut values, mut max_name, mut max_data) = (0u32, 0u32, 0u32, 0u32, 0u32);
        // SAFETY: each output points at a live local; the ones Quayside doesn't need are null.
        let status = unsafe {
            RegQueryInfoKeyW(
                key.0,
                null_mut(),
                null_mut(),
                null(),
                &mut subkeys,
                &mut max_subkey,
                null_mut(),
                &mut values,
                &mut max_name,
                &mut max_data,
                null_mut(),
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return out;
        }
        let mut name = vec![0u16; max_name as usize + 1];
        let mut data = vec![0u8; (max_data as usize).min(MAX_BYTES as usize) + 2];
        for index in 0..values.min(MAX_ITEMS) {
            let mut name_len = name.len() as u32;
            let mut data_len = data.len() as u32;
            let mut kind = 0u32;
            // SAFETY: `name` holds `name_len` UTF-16 units and `data` holds `data_len` bytes.
            let status = unsafe { RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut name_len, null(), &mut kind, data.as_mut_ptr(), &mut data_len) };
            if status != ERROR_SUCCESS {
                continue;
            }
            let value_name = String::from_utf16_lossy(&name[..name_len as usize]);
            out.values.push((value_name, value_of(kind, &data[..data_len as usize])));
        }
        if depth >= MAX_DEPTH {
            return out;
        }
        let mut sub = vec![0u16; max_subkey as usize + 1];
        for index in 0..subkeys.min(MAX_ITEMS) {
            let mut len = sub.len() as u32;
            // SAFETY: `sub` holds `len` UTF-16 units; the class and write-time outputs are null.
            let status = unsafe { RegEnumKeyExW(key.0, index, sub.as_mut_ptr(), &mut len, null(), null_mut(), null_mut(), null_mut()) };
            if status != ERROR_SUCCESS {
                continue;
            }
            let child_name = String::from_utf16_lossy(&sub[..len as usize]);
            if let Ok(Some(child)) = open(key.0, &child_name) {
                out.keys.push((child_name, tree(&child, depth + 1)));
            }
        }
        out
    }

    fn value_of(kind: u32, data: &[u8]) -> RegValue {
        let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        match kind {
            REG_SZ | REG_EXPAND_SZ => {
                let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                RegValue::Sz(String::from_utf16_lossy(&units[..end]))
            }
            REG_DWORD => data.get(..4).and_then(|b| b.try_into().ok()).map_or(RegValue::Other, |b| RegValue::Dword(u32::from_le_bytes(b))),
            REG_QWORD => data.get(..8).and_then(|b| b.try_into().ok()).map_or(RegValue::Other, |b| RegValue::Qword(u64::from_le_bytes(b))),
            REG_MULTI_SZ => RegValue::MultiSz(units.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()),
            _ => RegValue::Other,
        }
    }
}

#[cfg(windows)]
fn registry_places() -> Vec<Found> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [(HKEY_LOCAL_MACHINE, "HKLM", Scope::Machine), (HKEY_CURRENT_USER, "HKCU", Scope::User)]
        .into_iter()
        .filter_map(|(root, name, scope)| {
            let location = format!(r"{name}\{REGISTRY_KEY}");
            match registry::read(root, REGISTRY_KEY) {
                Ok(None) => None,
                Ok(Some(key)) => {
                    let (value, problem) = from_registry(&key);
                    Some(Found { location, scope, value: Some(value), problem })
                }
                Err(e) => Some(Found { location, scope, value: None, problem: Some(format!("Quayside couldn't read it: {e}")) }),
            }
        })
        .collect()
}

/// A configuration profile's managed preferences: the plist's keys as the policy, laid over a
/// `Policy` string holding JSON if there is one. A profile's own `Payload…` keys are left out.
#[cfg(any(target_os = "macos", test))]
fn from_plist(bytes: &[u8]) -> Result<(Value, Option<String>), String> {
    fn convert(value: plist::Value, depth: usize) -> Option<Value> {
        Some(match value {
            plist::Value::Dictionary(d) if depth < MAX_DEPTH => {
                Value::Object(d.into_iter().filter_map(|(k, v)| convert(v, depth + 1).map(|v| (k, v))).collect())
            }
            plist::Value::Array(a) if depth < MAX_DEPTH => Value::Array(a.into_iter().filter_map(|v| convert(v, depth + 1)).collect()),
            plist::Value::Boolean(b) => Value::Bool(b),
            plist::Value::String(s) => Value::String(s),
            plist::Value::Integer(i) => i.as_signed().map(Value::from).or_else(|| i.as_unsigned().map(Value::from))?,
            plist::Value::Real(r) => serde_json::Number::from_f64(r).map(Value::Number)?,
            plist::Value::Date(d) => Value::String(d.to_xml_format()),
            _ => return None,
        })
    }
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes)).map_err(|e| format!("It isn't a property list Quayside can read: {e}."))?;
    let dict = value.into_dictionary().ok_or_else(|| "It isn't a dictionary of keys.".to_string())?;
    let mut problem = None;
    let mut policy = json!({});
    let mut typed = Map::new();
    for (key, value) in dict {
        if key.starts_with("Payload") {
            continue;
        }
        if key.eq_ignore_ascii_case("Policy")
            && let plist::Value::String(text) = &value
        {
            match embedded(text) {
                Ok(json) => policy = json,
                Err(e) => problem = Some(e),
            }
            continue;
        }
        if let Some(json) = convert(value, 1) {
            typed.insert(key, json);
        }
    }
    overlay(&mut policy, Value::Object(typed));
    Ok((policy, problem))
}

/// The signed-in user's short name, as managed preferences are filed under it.
#[cfg(target_os = "macos")]
fn user_name() -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 4096];
    // SAFETY: a zeroed passwd is a valid out-parameter; getpwuid_r fills it from `buf`.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: `pwd`, `buf` and `result` outlive the call, and `buf.len()` is its size.
    let status = unsafe { libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result) };
    if status != 0 || result.is_null() || pwd.pw_name.is_null() {
        return None;
    }
    // SAFETY: `pw_name` points at a NUL-terminated string inside `buf`, which is still alive.
    let name = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }.to_string_lossy().into_owned();
    (!name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..").then_some(name)
}

#[cfg(target_os = "macos")]
fn managed_preferences() -> Vec<Found> {
    let root = Path::new("/Library/Managed Preferences");
    let user = user_name().map(|u| (root.join(u).join(PLIST), Scope::User));
    user.into_iter()
        .chain(std::iter::once((root.join(PLIST), Scope::Machine)))
        .filter_map(|(path, scope)| {
            let location = path.display().to_string();
            let bytes = match read_capped(&path) {
                Ok(None) => return None,
                Ok(Some(bytes)) => bytes,
                Err(problem) => return Some(Found { location, scope, value: None, problem: Some(problem) }),
            };
            Some(match from_plist(&bytes) {
                Ok((value, problem)) => Found { location, scope, value: Some(value), problem },
                Err(problem) => Found { location, scope, value: None, problem: Some(problem) },
            })
        })
        .collect()
}

/// A file's bytes, `None` when it isn't there, or why it can't be used.
fn read_capped(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Quayside couldn't read it: {e}")),
    };
    if meta.len() > MAX_BYTES {
        return Err("It's bigger than 1 MB, so Quayside didn't read it.".into());
    }
    std::fs::read(path).map(Some).map_err(|e| format!("Quayside couldn't read it: {e}"))
}

fn json_file(path: &Path, scope: Scope) -> Option<Found> {
    let location = path.display().to_string();
    let bytes = match read_capped(path) {
        Ok(None) => return None,
        Ok(Some(bytes)) => bytes,
        Err(problem) => return Some(Found { location, scope, value: None, problem: Some(problem) }),
    };
    let text = String::from_utf8_lossy(&bytes);
    Some(match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(value) => Found { location, scope, value: Some(value), problem: None },
        Err(e) => Found { location, scope, value: None, problem: Some(format!("It isn't valid JSON: {e}.")) },
    })
}

/// Every place a policy is, in the order they win.
fn places() -> Vec<Found> {
    #[allow(unused_mut)]
    let mut found = Vec::new();
    #[cfg(windows)]
    found.extend(registry_places());
    #[cfg(target_os = "macos")]
    found.extend(managed_preferences());
    #[cfg(target_os = "linux")]
    found.extend(json_file(Path::new(LINUX_FILE), Scope::Machine));
    if let Some(path) = std::env::var_os(ENV).filter(|p| !p.is_empty()) {
        found.extend(json_file(Path::new(&path), Scope::Test));
    }
    found
}

/// The policy from these places: the first to set a key wins.
fn merge(found: Vec<Found>) -> Policy {
    let mut policy = Policy::default();
    for place in found {
        let index = policy.sources.len();
        let location = place.location.clone();
        policy.sources.push(Source { location: place.location, scope: place.scope, keys: 0 });
        if let Some(problem) = place.problem {
            policy.issues.push(Issue { key: String::new(), source: location.clone(), problem });
        }
        let Some(value) = place.value else { continue };
        let checked = check(&value);
        for (key, value) in checked.keys {
            policy.keys.entry(key).or_insert((value, index));
        }
        policy.unknown.extend(checked.unknown.into_iter().map(|key| Issue {
            key,
            source: location.clone(),
            problem: "Quayside doesn't know this key.".into(),
        }));
        policy.issues.extend(checked.problems.into_iter().map(|(key, problem)| Issue { key, source: location.clone(), problem }));
    }
    for (_, source) in policy.keys.values() {
        policy.sources[*source].keys += 1;
    }
    policy
}

/// Reads every place now, timed.
pub fn read() -> Policy {
    let started = Instant::now();
    let mut policy = merge(places());
    policy.read_ms = started.elapsed().as_secs_f64() * 1000.0;
    policy
}

/// A policy from one place, for tests elsewhere.
#[cfg(test)]
pub(crate) fn from_value(location: &str, value: Value) -> Policy {
    merge(vec![Found { location: location.into(), scope: Scope::Test, value: Some(value), problem: None }])
}

static CURRENT: RwLock<Option<Arc<Policy>>> = RwLock::new(None);

/// Reads the policy and keeps it, saying in the log what applies and what was skipped.
pub fn init() -> Arc<Policy> {
    let policy = Arc::new(read());
    log(&policy);
    *CURRENT.write_safe() = Some(policy.clone());
    policy
}

/// The policy in effect: read on first use, then kept until [`reload`].
pub fn current() -> Arc<Policy> {
    #[cfg(test)]
    if let Some(policy) = testing::current() {
        return policy;
    }
    let kept = CURRENT.read_safe().clone();
    kept.unwrap_or_else(init)
}

/// Puts a policy in effect for one test's thread, so a test can check what a policy does without
/// reading or writing this computer's own. Work a test hands to another thread doesn't see it.
#[cfg(test)]
pub(crate) mod testing {
    use std::{cell::RefCell, path::Path, sync::Arc};

    use serde_json::Value;

    use super::{Policy, RegKey, RegValue, Scope, json_file, merge};

    thread_local! {
        static POLICY: RefCell<Option<Arc<Policy>>> = const { RefCell::new(None) };
    }

    /// Puts back what was in effect before, when dropped.
    pub struct Guard(Option<Arc<Policy>>);

    impl Drop for Guard {
        fn drop(&mut self) {
            let previous = self.0.take();
            POLICY.with(|p| *p.borrow_mut() = previous);
        }
    }

    pub(super) fn current() -> Option<Arc<Policy>> {
        POLICY.with(|p| p.borrow().clone())
    }

    /// Whether this thread has a policy of its own in effect.
    pub fn active() -> bool {
        current().is_some()
    }

    pub fn set(policy: Policy) -> Guard {
        Guard(POLICY.with(|p| p.borrow_mut().replace(Arc::new(policy))))
    }

    /// The policy a JSON value sets, as a file at `policy.json` would.
    pub fn value(value: Value) -> Guard {
        set(super::from_value("policy.json", value))
    }

    /// The policy a fixture file sets.
    pub fn file(path: &Path) -> Guard {
        set(merge(json_file(path, Scope::Test).into_iter().collect()))
    }

    /// Reads a Windows Registry Editor 5.00 export (UTF-16 or UTF-8) into the key its first section
    /// names, with later sections as its subkeys. Strings, dwords, qwords and multi-strings only.
    pub fn parse_reg(bytes: &[u8]) -> RegKey {
        let text = if bytes.starts_with(&[0xff, 0xfe]) {
            String::from_utf16_lossy(&bytes[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_string()
        };
        let joined = text.replace("\\\r\n", "").replace("\\\n", "");
        let mut root = RegKey::default();
        let mut base: Option<String> = None;
        let mut path: Vec<String> = Vec::new();
        for line in joined.lines().map(str::trim) {
            if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let base = base.get_or_insert_with(|| section.to_string());
                path = section.strip_prefix(base.as_str()).unwrap_or_default().split('\\').filter(|p| !p.is_empty()).map(str::to_string).collect();
                continue;
            }
            let Some(rest) = line.strip_prefix('"') else { continue };
            let Some((name, data)) = rest.split_once("\"=") else { continue };
            let value = if let Some(s) = data.strip_prefix('"').and_then(|d| d.strip_suffix('"')) {
                RegValue::Sz(s.replace("\\\"", "\"").replace("\\\\", "\\"))
            } else if let Some(hex) = data.strip_prefix("dword:") {
                RegValue::Dword(u32::from_str_radix(hex, 16).unwrap())
            } else if let Some(hex) = data.strip_prefix("hex(b):") {
                let bytes: Vec<u8> = hex.split(',').map(|b| u8::from_str_radix(b.trim(), 16).unwrap()).collect();
                RegValue::Qword(u64::from_le_bytes(bytes[..8].try_into().unwrap()))
            } else if let Some(hex) = data.strip_prefix("hex(7):") {
                let bytes: Vec<u8> = hex.split(',').map(|b| u8::from_str_radix(b.trim(), 16).unwrap()).collect();
                let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                RegValue::MultiSz(units.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect())
            } else {
                RegValue::Other
            };
            let mut key = &mut root;
            for part in &path {
                let at = match key.keys.iter().position(|(n, _)| n == part) {
                    Some(at) => at,
                    None => {
                        key.keys.push((part.clone(), RegKey::default()));
                        key.keys.len() - 1
                    }
                };
                key = &mut key.keys[at].1;
            }
            key.values.push((name.replace("\\\"", "\""), value));
        }
        root
    }
}

/// Reads the policy again. True when what applies changed.
pub fn reload() -> bool {
    let before = current();
    let fresh = init();
    before.keys != fresh.keys
}

fn log(policy: &Policy) {
    if policy.sources.is_empty() {
        return;
    }
    let from: Vec<&str> = policy.sources.iter().map(|s| s.location.as_str()).collect();
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "policy.read",
        format_args!("Read managed settings in {:.1} ms: {} from {}", policy.read_ms, count(policy.keys.len(), "key"), from.join(", ")),
        &[("quayside.policy.keys", policy.keys.len().to_string())],
    );
    for issue in policy.unknown.iter().chain(&policy.issues) {
        let key = if issue.key.is_empty() { issue.source.clone() } else { format!("{} in {}", issue.key, issue.source) };
        crate::telemetry::warn("managed settings", key, &issue.problem);
    }
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// What Diagnostics says about managed settings: nothing without a policy.
pub fn health_checks() -> Vec<HealthCheck> {
    let policy = current();
    if policy.sources.is_empty() {
        return Vec::new();
    }
    let skipped: Vec<&Issue> = policy.unknown.iter().chain(&policy.issues).collect();
    let from: Vec<&str> = policy.sources.iter().filter(|s| s.keys > 0).map(|s| s.location.as_str()).collect();
    let mut summary = if policy.managed() {
        format!("Your organization sets {} from {}. Read in {:.1} ms.", count(policy.keys.len(), "key"), from.join(" and "), policy.read_ms)
    } else {
        "A policy is in place but sets nothing Quayside uses.".to_string()
    };
    if !skipped.is_empty() {
        let named: Vec<&str> = skipped.iter().map(|i| if i.key.is_empty() { i.source.as_str() } else { i.key.as_str() }).take(3).collect();
        summary.push_str(&format!(" Skipped {}: {}{}.", count(skipped.len(), "key"), named.join(", "), if skipped.len() > 3 { " and more" } else { "" }));
    }
    let detail = skipped
        .iter()
        .map(|i| if i.key.is_empty() { format!("{}: {}", i.source, i.problem) } else { format!("{} ({}): {}", i.key, i.source, i.problem) })
        .collect::<Vec<_>>()
        .join("\n");
    vec![HealthCheck {
        id: "policy".into(),
        label: "Managed settings".into(),
        status: if skipped.is_empty() { Health::Info } else { Health::Warn },
        summary,
        detail: (!detail.is_empty()).then_some(detail),
        duration_ms: None,
    }]
}

/// The policy that applies, for View Policy. `reload` reads every place again first, and puts what
/// changed in effect: Labs flags, and the network's proxy and certificates.
#[crate::telemetry::command]
pub fn policy_get(app: tauri::AppHandle, reload: Option<bool>) -> View {
    if reload == Some(true) {
        use tauri::{Emitter, Manager};
        // Windows' own list for WSL Containers is read again too, though it isn't Quayside's policy.
        let wsl = crate::org::allow::reload_intune();
        let changed = self::reload();
        if changed {
            crate::http::policy_changed(&app.state::<crate::state::AppState>().data_dir());
        }
        if changed || wsl {
            let _ = app.emit(EVENT, ());
            crate::features::changed(&app);
        }
    }
    current().view()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::fixtures;

    fn found(location: &str, scope: Scope, value: Value) -> Found {
        Found { location: location.into(), scope, value: Some(value), problem: None }
    }

    use super::testing::parse_reg;

    fn fixture_bytes(name: &str) -> Vec<u8> {
        std::fs::read(fixtures::path(name)).unwrap()
    }

    #[test]
    fn a_policy_file_sets_every_section_and_nothing_is_skipped() {
        let value: Value = serde_json::from_slice(&fixture_bytes("v0.12.0/policy.json")).unwrap();
        let policy = merge(vec![found("/etc/quayside/policy.json", Scope::Machine, value)]);
        assert!(policy.unknown.is_empty() && policy.issues.is_empty(), "{:?} {:?}", policy.unknown, policy.issues);
        assert_eq!(policy.rule("local-domains"), Some((Rule::Off, "/etc/quayside/policy.json")));
        assert_eq!(policy.rule("mcp-gateway").map(|r| r.0), Some(Rule::Hidden));
        assert_eq!(policy.rule("energy").map(|r| r.0), Some(Rule::On));
        assert_eq!(policy.strings("registries.allow").unwrap().0, ["mcr.microsoft.com", "ghcr.io/contoso", "*.azurecr.io"]);
        assert_eq!(policy.text("updates.channel").map(|t| t.0), Some("stable"));
        assert_eq!(policy.mcp_default("kube"), Some("readOnly"));
        assert_eq!(policy.boolean("mcp.enabled").map(|b| b.0), Some(true));
        assert_eq!(policy.text("reporting.endpoint").map(|t| t.0), Some("https://collector.contoso.com/v1/quayside"));
        assert!(policy.has("tools.mirror") && policy.has("registries.mirrors") && policy.has("registries.requireSigned") && policy.has("reporting.interval"));

        let settings = policy.settings();
        let theme = settings.iter().find(|s| s.key == "theme").unwrap();
        assert_eq!((theme.value.clone(), theme.locked), (json!("dark"), false), "an object without a lock is a starting value");
        let wrap = settings.iter().find(|s| s.key == "logWrap").unwrap();
        assert_eq!((wrap.value.clone(), wrap.locked), (json!(true), true), "a bare value is locked");
        let channel = settings.iter().find(|s| s.key == "updateChannel").unwrap();
        assert_eq!((channel.value.clone(), channel.locked), (json!("stable"), true), "updates.channel locks the channel");

        assert_eq!(policy.pinned("network.mode"), Some((&json!("manual"), true, "/etc/quayside/policy.json")));
        assert_eq!(
            policy.pinned("network.bypass").map(|p| p.0.clone()),
            Some(json!(".contoso.com, 10.0.0.0/8, <local>")),
            "a list reads as Settings writes it"
        );
        assert_eq!(policy.pinned("network.pacUrl").map(|p| p.1), Some(false), "an object with locked false is a starting value");
        let shown = policy.view().entries.into_iter().find(|e| e.key == "network.certificates").unwrap().value;
        assert_eq!(shown, json!(["PEM certificate, SHA-256 88f6af03a968e582…"]), "View Policy shows a certificate by its fingerprint");
    }

    #[test]
    fn network_keys_follow_the_rules_settings_does() {
        let policy = merge(vec![found(
            "policy.json",
            Scope::Machine,
            json!({ "network": {
                "mode": "tunnel",
                "httpProxy": "socks5://proxy:1080",
                "httpsProxy": { "value": "proxy.contoso.com:8443", "locked": false },
                "bypass": "10.0.0.0/99",
                "pacUrl": "ftp://wpad/wpad.dat",
                "certificates": ["certs/root.cer", "-----BEGIN CERTIFICATE-----\nnope\n-----END CERTIFICATE-----"],
            } }),
        )]);
        let mut problems: Vec<(String, String)> = policy.issues.iter().map(|i| (i.key.clone(), i.problem.clone())).collect();
        problems.sort();
        let keys: Vec<&str> = problems.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["network.bypass", "network.certificates", "network.httpProxy", "network.mode", "network.pacUrl"]);
        assert!(problems[1].1.contains("certs/root.cer isn't a full path"), "{:?}", problems[1]);
        assert!(problems[2].1.contains("SOCKS"), "{:?}", problems[2]);
        assert_eq!(policy.pinned("network.httpsProxy"), Some((&json!("proxy.contoso.com:8443"), false, "policy.json")), "the rest still apply");

        let unlocked = merge(vec![found("p", Scope::Machine, json!({ "network": { "certificates": { "value": [], "locked": false } } }))]);
        assert!(unlocked.issues[0].problem.contains("always trusts"), "{:?}", unlocked.issues);
    }

    #[test]
    fn the_container_switches_lock_or_start_from_a_value() {
        let policy = merge(vec![found(
            "HKLM",
            Scope::Machine,
            json!({ "network": { "containerProxy": 1, "containerCertificates": { "value": "true", "locked": false } } }),
        )]);
        assert!(policy.issues.is_empty() && policy.unknown.is_empty(), "{:?} {:?}", policy.issues, policy.unknown);
        assert_eq!(policy.pinned("network.containerProxy"), Some((&json!(true), true, "HKLM")), "a registry DWORD of 1 locks it on");
        assert_eq!(policy.pinned("network.containerCertificates"), Some((&json!(true), false, "HKLM")));

        let bad = merge(vec![found("p", Scope::Machine, json!({ "network": { "containerProxy": "sometimes" } }))]);
        assert_eq!(
            bad.issues.iter().map(|i| (i.key.as_str(), i.problem.as_str())).collect::<Vec<_>>(),
            [("network.containerProxy", "Expected true or false.")]
        );
    }

    #[test]
    fn an_earlier_place_wins_key_by_key_and_each_key_names_its_place() {
        let machine = json!({ "features": { "energy": "off" }, "updates": { "channel": "stable" } });
        let user = json!({ "features": { "energy": "on", "local-models": "on" }, "updates": { "channel": "preview", "mode": "notify" } });
        let test = json!({ "updates": { "mode": "manual" }, "ai": { "off": true } });
        let policy = merge(vec![found("HKLM", Scope::Machine, machine), found("HKCU", Scope::User, user), found("test.json", Scope::Test, test)]);
        assert_eq!(policy.rule("energy"), Some((Rule::Off, "HKLM")));
        assert_eq!(policy.rule("local-models"), Some((Rule::On, "HKCU")));
        assert_eq!(policy.text("updates.channel"), Some(("stable", "HKLM")));
        assert_eq!(policy.text("updates.mode"), Some(("notify", "HKCU")));
        assert_eq!(policy.boolean("ai.off"), Some((true, "test.json")), "a test file still fills in what nothing else set");
        assert_eq!(policy.sources.iter().map(|s| s.keys).collect::<Vec<_>>(), [2, 2, 1]);
    }

    #[test]
    fn unknown_keys_and_unusable_values_are_skipped_and_named_never_fatal() {
        let policy = merge(vec![found(
            "policy.json",
            Scope::Machine,
            json!({
                "version": 2,
                "updates": { "chanel": "stable", "mode": "sometimes" },
                "features": { "warp-drive": "on", "energy": "maybe", "usb-devices": "on" },
                "settings": { "theme": { "value": "dark", "lock": true }, "colour": "red", "logWrap": [1] },
                "ai": { "allowedProviders": ["copilot", "gemini"] },
                "reporting": { "endpoint": "http://collector.contoso.com", "interval": 2 },
                "registries": { "allow": ["mcr.microsoft.com", "../etc"] },
                "telemetry": true
            }),
        )]);
        let mut unknown: Vec<&str> = policy.unknown.iter().map(|i| i.key.as_str()).collect();
        unknown.sort();
        assert_eq!(unknown, ["features.warp-drive", "settings.colour", "telemetry", "updates.chanel"]);
        let mut problems: Vec<&str> = policy.issues.iter().map(|i| i.key.as_str()).collect();
        problems.sort();
        assert_eq!(
            problems,
            [
                "ai.allowedProviders",
                "features.energy",
                "registries.allow",
                "reporting.endpoint",
                "reporting.interval",
                "settings.logWrap",
                "settings.theme",
                "updates.mode",
                "version"
            ]
        );
        assert!(policy.issues.iter().all(|i| i.source == "policy.json" && !i.problem.is_empty()));
        assert_eq!(policy.rule("usb-devices").map(|r| r.0), Some(Rule::On), "the keys that are fine still apply");
        assert!(policy.managed());

        let broken = merge(vec![Found { location: "bad.json".into(), scope: Scope::Test, value: None, problem: Some("It isn't valid JSON.".into()) }]);
        assert!(!broken.managed());
        assert_eq!(broken.issues.len(), 1);
        assert_eq!(merge(vec![found("x", Scope::Test, json!([1, 2]))]).issues[0].problem, "A policy is a JSON object.");
    }

    #[test]
    fn the_registry_holds_a_json_policy_with_typed_values_laid_over_it() {
        let key = parse_reg(&fixture_bytes("v0.12.0/policy-hklm.reg"));
        let (value, problem) = from_registry(&key);
        assert_eq!(problem, None);
        let policy = merge(vec![found(r"HKLM\SOFTWARE\Policies\Quayside", Scope::Machine, value)]);
        assert!(policy.unknown.is_empty() && policy.issues.is_empty(), "{:?} {:?}", policy.unknown, policy.issues);
        assert_eq!(policy.rule("local-domains").map(|r| r.0), Some(Rule::Off), "from the Policy string");
        assert_eq!(policy.rule("mcp-gateway").map(|r| r.0), Some(Rule::Hidden), "a typed value under Features");
        assert_eq!(policy.rule("energy").map(|r| r.0), Some(Rule::Off), "a typed value wins over the Policy string");
        assert_eq!(policy.text("updates.channel").map(|t| t.0), Some("stable"));
        assert_eq!(policy.boolean("mcp.enabled").map(|b| b.0), Some(false), "a DWORD of 0 is false");
        assert_eq!(policy.strings("registries.allow").unwrap().0, ["mcr.microsoft.com", "ghcr.io/contoso"], "from a REG_MULTI_SZ");
        assert_eq!(policy.entry("reporting.interval").map(|e| e.0.clone()), Some(json!(60)), "a REG_QWORD");
        let close = policy.settings().into_iter().find(|s| s.key == "closeToTray").unwrap();
        assert_eq!((close.value, close.locked), (json!(0), false), "a subkey with Value and Locked");
        let notify = policy.settings().into_iter().find(|s| s.key == "notifyOnSuccess").unwrap();
        assert_eq!((notify.value, notify.locked), (json!(0), true));
    }

    #[test]
    fn a_bad_policy_string_still_leaves_the_typed_values() {
        let key = RegKey {
            values: vec![("Policy".into(), RegValue::Sz("{ nope".into()))],
            keys: vec![("Features".into(), RegKey { values: vec![("energy".into(), RegValue::Dword(1))], keys: vec![] })],
        };
        let (value, problem) = from_registry(&key);
        assert!(problem.unwrap().starts_with("The Policy value isn't valid JSON"));
        assert_eq!(value, json!({ "features": { "energy": 1 } }));
    }

    #[test]
    fn a_configuration_profile_reads_like_the_json() {
        let (value, problem) = from_plist(&fixture_bytes("v0.12.0/dev.quayside.app.plist")).unwrap();
        assert_eq!(problem, None);
        let policy = merge(vec![found("/Library/Managed Preferences/dev.quayside.app.plist", Scope::Machine, value)]);
        assert!(policy.unknown.is_empty() && policy.issues.is_empty(), "{:?} {:?}", policy.unknown, policy.issues);
        assert_eq!(policy.rule("local-domains").map(|r| r.0), Some(Rule::Off));
        assert_eq!(policy.text("updates.mode").map(|t| t.0), Some("notify"));
        assert_eq!(policy.strings("ai.allowedProviders").unwrap().0, ["copilot", "local"]);
        assert_eq!(policy.boolean("registries.requireSigned").map(|b| b.0), Some(true));
        let theme = policy.settings().into_iter().find(|s| s.key == "theme").unwrap();
        assert!(!theme.locked);
        assert!(from_plist(b"not a plist").is_err());
    }

    #[test]
    fn view_policy_masks_header_values_and_url_secrets() {
        let policy = merge(vec![found(
            "policy.json",
            Scope::Machine,
            json!({
                "reporting": { "endpoint": "https://quayside:hunter2@collector.contoso.com/v1?token=abc&team=web", "headers": { "Authorization": "Bearer xyz" } },
                "tools": { "mirror": "https://tools.contoso.com/quayside" },
                "registries": { "mirrors": { "docker.io": ["https://user:pw@mirror.contoso.com"] } }
            }),
        )]);
        let view = policy.view();
        let entry = |key: &str| view.entries.iter().find(|e| e.key == key).unwrap();
        assert_eq!(entry("reporting.headers").value, json!({ "Authorization": "••••" }));
        assert!(entry("reporting.headers").secret);
        assert_eq!(entry("reporting.endpoint").value, json!("https://quayside:••••@collector.contoso.com/v1?token=••••&team=web"));
        assert_eq!(entry("tools.mirror").value, json!("https://tools.contoso.com/quayside"));
        assert!(!entry("tools.mirror").secret);
        // Engines refuse a sign-in in a mirror's address, so the key is skipped, without the password.
        assert!(!view.entries.iter().any(|e| e.key == "registries.mirrors"));
        let problem = &view.issues.iter().find(|i| i.key == "registries.mirrors").unwrap().problem;
        assert!(problem.contains("can't hold a sign-in") && problem.contains("mirror.contoso.com"), "{problem}");
        let text = serde_json::to_string(&view).unwrap();
        for secret in ["hunter2", "Bearer xyz", "abc&", ":pw@"] {
            assert!(!text.contains(secret), "{secret} leaked into {text}");
        }
    }

    #[test]
    fn registry_mirrors_lock_unless_the_policy_says_otherwise() {
        let read = |value: Value| merge(vec![found("policy.json", Scope::Machine, json!({ "registries": { "mirrors": value } }))]);
        let locked = read(
            json!({ "Docker.io": ["mirror.contoso.com", "https://mirror.contoso.com/", "http://10.0.0.5:5000"], "ghcr.io": "harbor.contoso.com/ghcr-proxy" }),
        );
        assert!(locked.issues.is_empty(), "{:?}", locked.issues);
        assert_eq!(
            locked.value("registries.mirrors").unwrap().0,
            &json!({ "value": { "docker.io": ["https://mirror.contoso.com", "http://10.0.0.5:5000"], "ghcr.io": ["https://harbor.contoso.com/ghcr-proxy"] }, "locked": true }),
            "normalized, repeats dropped, order kept, and locked"
        );
        // As a registry subkey writes it: Value under its own key and Locked as a DWORD.
        let unlocked = read(json!({ "Value": { "docker.io": ["https://mirror.contoso.com"] }, "Locked": 0 }));
        assert_eq!(unlocked.value("registries.mirrors").unwrap().0["locked"], json!(false));
        assert_eq!(
            unlocked.view().entries[0].value["value"]["docker.io"],
            json!(["https://mirror.contoso.com"]),
            "View Policy shows them as Quayside keeps them"
        );

        for (bad, says) in [
            (json!({ "docker.io": ["ftp://mirror.contoso.com"] }), "ftp://"),
            (json!({ "*.azurecr.io": ["mirror.contoso.com"] }), "isn't a registry"),
            (json!({ "ghcr.io/contoso": ["mirror.contoso.com"] }), "isn't a registry"),
            (json!({ "docker.io": ["https://mirror.contoso.com/v2/"] }), "/v2"),
            (json!({ "docker.io": 5 }), "list of strings"),
        ] {
            let policy = read(bad.clone());
            let issue = policy.issues.iter().find(|i| i.key == "registries.mirrors").unwrap_or_else(|| panic!("{bad} was accepted"));
            assert!(issue.problem.contains(says), "{bad}: {}", issue.problem);
        }
    }

    #[test]
    fn ai_providers_follow_the_policy() {
        let none = Policy::default();
        assert_eq!(none.ai_refusal("openAi"), None);
        let some = merge(vec![found("p", Scope::Machine, json!({ "ai": { "allowedProviders": "copilot, local" } }))]);
        assert_eq!(some.ai_refusal("copilot"), None);
        assert_eq!(some.ai_refusal("openAi").as_deref(), Some("Your organization allows GitHub Copilot or a local model for AI in Quayside."));
        let off = merge(vec![found("p", Scope::Machine, json!({ "ai": { "off": "true", "allowedProviders": ["copilot"] } }))]);
        assert_eq!(off.ai_refusal("copilot").as_deref(), Some("Your organization turned off AI in Quayside."));
    }

    #[test]
    fn registry_patterns_take_hosts_wildcards_ports_and_paths() {
        for ok in ["mcr.microsoft.com", "*.azurecr.io", "ghcr.io/contoso", "localhost:5000", "registry.internal:443/team/app"] {
            assert!(registry_pattern(ok), "{ok}");
        }
        for bad in ["", "https://mcr.microsoft.com", "ghcr.io/../x", "a b", "*.", "host:port", "-bad.io"] {
            assert!(!registry_pattern(bad), "{bad}");
        }
    }

    #[test]
    fn every_setting_a_policy_names_is_one_the_app_has() {
        assert_eq!(setting_name("UpdateChannel").as_deref(), Some("updateChannel"));
        assert_eq!(setting_name("colour"), None);
        let mut sorted = SETTINGS.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), SETTINGS.len(), "no setting is listed twice");
    }

    #[test]
    fn reading_a_policy_file_takes_well_under_ten_milliseconds() {
        let path = fixtures::path("v0.12.0/policy.json");
        let mut times: Vec<f64> = (0..21)
            .map(|_| {
                let started = Instant::now();
                let policy = merge(json_file(&path, Scope::Test).into_iter().collect());
                assert!(policy.managed());
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        assert!(times[10] < 10.0, "median {:.2} ms", times[10]);
    }

    /// Every place this computer has, as Quayside reads them when it starts.
    #[test]
    fn reading_this_computers_policy_takes_under_ten_milliseconds() {
        let _ = read();
        let policy = read();
        assert!(policy.read_ms < 10.0, "{:.3} ms", policy.read_ms);
        println!("Read this computer's policy in {:.3} ms ({} places)", policy.read_ms, policy.sources.len());
    }

    #[test]
    fn a_missing_file_is_no_policy_and_a_broken_one_says_why() {
        let dir = std::env::temp_dir().join(format!("quayside-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(json_file(&dir.join("none.json"), Scope::Test).is_none());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bad.json"), "{ nope").unwrap();
        let bad = json_file(&dir.join("bad.json"), Scope::Test).unwrap();
        assert!(bad.value.is_none() && bad.problem.unwrap().starts_with("It isn't valid JSON"));
        std::fs::write(dir.join("bom.json"), "\u{feff}{\"features\":{\"energy\":\"off\"}}").unwrap();
        assert!(json_file(&dir.join("bom.json"), Scope::Test).unwrap().value.is_some(), "a byte order mark is fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real registry, under a test key in HKCU rather than the policy key, which needs administrator rights.
    #[cfg(windows)]
    #[test]
    fn the_registry_reader_reads_strings_numbers_lists_and_subkeys() {
        use windows_sys::Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_DWORD, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW,
                RegDeleteTreeW, RegSetValueExW,
            },
        };
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let path = format!(r"Software\Quayside-tests\policy-{}", std::process::id());
        let create = |sub: &str| -> HKEY {
            let mut key: HKEY = std::ptr::null_mut();
            let name = wide(sub);
            // SAFETY: `name` is NUL-terminated; `key` receives the handle, closed by the caller.
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    name.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS,
                    std::ptr::null(),
                    &mut key,
                    std::ptr::null_mut(),
                )
            };
            assert_eq!(status, ERROR_SUCCESS);
            key
        };
        let set = |key: HKEY, name: &str, kind: u32, data: &[u8]| {
            let name = wide(name);
            // SAFETY: `name` is NUL-terminated and `data` holds `data.len()` bytes.
            assert_eq!(unsafe { RegSetValueExW(key, name.as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) }, ERROR_SUCCESS);
        };
        let sz = |s: &str| wide(s).iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
        let root = create(&path);
        set(root, "Policy", REG_SZ, &sz(r#"{"features":{"energy":"on"}}"#));
        let features = create(&format!(r"{path}\Features"));
        set(features, "energy", REG_DWORD, &0u32.to_le_bytes());
        let registries = create(&format!(r"{path}\Registries"));
        let multi: Vec<u8> = ["mcr.microsoft.com", "ghcr.io"].iter().flat_map(|s| sz(s)).chain([0, 0]).collect();
        set(registries, "Allow", REG_MULTI_SZ, &multi);
        for key in [root, features, registries] {
            // SAFETY: each handle came from RegCreateKeyExW above.
            unsafe { RegCloseKey(key) };
        }

        let key = registry::read(HKEY_CURRENT_USER, &path).unwrap().unwrap();
        let (value, problem) = from_registry(&key);
        let name = wide(&path);
        // SAFETY: both names are NUL-terminated. The parent goes only once no other run uses it.
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, name.as_ptr());
            RegDeleteKeyW(HKEY_CURRENT_USER, wide(r"Software\Quayside-tests").as_ptr());
        }
        assert_eq!(problem, None);
        assert_eq!(value, json!({ "features": { "energy": 0 }, "registries": { "allow": ["mcr.microsoft.com", "ghcr.io"] } }));
        assert!(registry::read(HKEY_CURRENT_USER, &path).unwrap().is_none(), "a missing key is no policy");
    }
}
