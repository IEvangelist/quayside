//! `quayside-extension.json`: what a Quayside extension is, what it asks for and what it adds.
//! [`parse`] reads one and returns every problem at once, each with where it is, so an author
//! fixing a folder in dev mode sees all of them rather than one per save.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const FILE: &str = "quayside-extension.json";
/// The only manifest version this Quayside reads.
pub const VERSION: u64 = 1;
/// The largest manifest read.
pub const MAX_BYTES: usize = 64 << 10;

pub const MAX_PAGES: usize = 5;
pub const MAX_TABS: usize = 6;
pub const MAX_COMMANDS: usize = 10;
pub const MAX_TOOLS: usize = 10;
pub const MAX_HOSTS: usize = 20;
/// The most one tool's input schema may take, as JSON.
pub const MAX_SCHEMA_BYTES: usize = 4096;

pub const CONTAINERS_READ: &str = "containers:read";
pub const CONTAINERS_ACT: &str = "containers:act";
pub const IMAGES_READ: &str = "images:read";
pub const LOGS_READ: &str = "logs:read";
pub const MCP_TOOLS: &str = "mcp:tools";
pub const PALETTE_COMMANDS: &str = "palette:commands";
pub const NOTIFICATIONS: &str = "notifications";
/// `network:fetch:` and the hosts, comma separated. Each host becomes a permission of its own.
pub const FETCH: &str = "network:fetch:";

/// Every permission but `network:fetch:<hosts>`.
pub const PERMISSIONS: [&str; 7] = [CONTAINERS_READ, CONTAINERS_ACT, IMAGES_READ, LOGS_READ, MCP_TOOLS, PALETTE_COMMANDS, NOTIFICATIONS];

/// Ids Quayside keeps for itself, besides its own toolsets' names.
const RESERVED: [&str; 5] = ["quayside", "core", "all", "ext", "docker"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub manifest_version: u64,
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub ui: Ui,
    /// Each permission once, sorted, with `network:fetch:` split into one per host.
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub contributes: Contributes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<BackendSpec>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Ui {
    /// The page every frame loads unless a page or tab names another: `index.html`.
    pub entry: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Contributes {
    pub pages: Vec<Page>,
    pub tabs: Vec<Tab>,
    pub commands: Vec<Command>,
    pub tools: Vec<Tool>,
}

/// A page of its own in Quayside, with an item in the sidebar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A tab on every container's, image's or app's page.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    pub title: String,
    #[serde(rename = "for")]
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Container,
    Image,
    App,
}

impl Target {
    pub fn word(self) -> &'static str {
        match self {
            Target::Container => "container",
            Target::Image => "image",
            Target::App => "app",
        }
    }
}

/// A command in the command palette.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub id: String,
    pub title: String,
}

/// A tool for agents, in a toolset named after the extension.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub name: String,
    pub title: String,
    pub description: String,
    pub effect: Effect,
    /// A JSON schema for its arguments: always an object, with `additionalProperties` set.
    pub input: Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    /// Reads only; agents call it without asking.
    Read,
    /// Changes something; Quayside asks first, and offers to allow it for the session.
    Change,
    /// Deletes something; Quayside always asks.
    Destroy,
}

/// A backend the extension runs with Docker Compose.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackendSpec {
    /// The compose file, in the extension's folder.
    pub compose: String,
    /// The socket under `/run/guest-services` its UI calls through `quayside.backend.request`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
}

impl Manifest {
    /// The hosts `network:fetch` lets it reach.
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        hosts_of(&self.permissions)
    }

    /// The file a page or a tab shows, or the entry when neither is named. `None` for a page or tab
    /// it doesn't have.
    pub fn frame_path(&self, page: Option<&str>, tab: Option<&str>) -> Option<&str> {
        match (page, tab) {
            (Some(page), _) => self.contributes.pages.iter().find(|p| p.id == page).map(|p| p.path.as_deref().unwrap_or(&self.ui.entry)),
            (None, Some(tab)) => self.contributes.tabs.iter().find(|t| t.id == tab).map(|t| t.path.as_deref().unwrap_or(&self.ui.entry)),
            (None, None) => Some(&self.ui.entry),
        }
    }

    /// Every file the manifest names, with where it names it: each must be in the extension's folder.
    pub fn files(&self) -> Vec<(String, &str)> {
        let mut out = vec![("ui.entry".to_string(), self.ui.entry.as_str())];
        if let Some(icon) = &self.icon {
            out.push(("icon".into(), icon));
        }
        for (i, page) in self.contributes.pages.iter().enumerate() {
            if let Some(path) = &page.path {
                out.push((format!("contributes.pages[{i}].path"), path));
            }
        }
        for (i, tab) in self.contributes.tabs.iter().enumerate() {
            if let Some(path) = &tab.path {
                out.push((format!("contributes.tabs[{i}].path"), path));
            }
        }
        if let Some(backend) = &self.backend {
            out.push(("backend.compose".into(), &backend.compose));
        }
        out
    }
}

/// The hosts among permissions.
pub fn hosts_of(permissions: &[String]) -> impl Iterator<Item = &str> {
    permissions.iter().filter_map(|p| p.strip_prefix(FETCH))
}

/// Something wrong with a manifest, and where: `contributes.tools[0].name`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.path.is_empty() { write!(f, "{}", self.message) } else { write!(f, "{}: {}", self.path, self.message) }
    }
}

/// The problems as one message, for errors that have room for a single line.
pub fn summary(problems: &[Problem]) -> String {
    match problems {
        [] => String::new(),
        [one] => format!("{FILE} has a problem: {one}"),
        [first, rest @ ..] => format!("{FILE} has {} problems. The first: {first}", rest.len() + 1),
    }
}

// ───────────── Reading ─────────────

struct Check {
    problems: Vec<Problem>,
}

impl Check {
    fn problem(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.problems.push(Problem { path: path.into(), message: message.into() });
    }

    /// The keys an object may have; others are reported, since a typo would otherwise do nothing.
    fn keys(&mut self, obj: &Map<String, Value>, path: &str, allowed: &[&str]) {
        for key in obj.keys().filter(|k| !allowed.contains(&k.as_str())) {
            let near = closest(key, allowed.iter().copied()).map(|n| format!(" Did you mean {n}?")).unwrap_or_default();
            self.problem(join(path, key), format!("Quayside doesn't know this key.{near}"));
        }
    }

    /// A string of one line, trimmed, at most `max` characters.
    fn text(&mut self, obj: &Map<String, Value>, path: &str, key: &str, required: bool, max: usize) -> Option<String> {
        let at = join(path, key);
        match obj.get(key) {
            None | Some(Value::Null) if required => {
                self.problem(at, "This is required.");
                None
            }
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let s = s.trim();
                if s.is_empty() {
                    self.problem(at, "This can't be empty.");
                    None
                } else if s.chars().any(|c| c.is_control() || bidi(c)) {
                    self.problem(at, "This can't hold control characters or text direction marks.");
                    None
                } else if s.chars().count() > max {
                    self.problem(at, format!("This is {} characters; the most is {max}.", s.chars().count()));
                    None
                } else {
                    Some(s.to_string())
                }
            }
            Some(_) => {
                self.problem(at, "This must be a string.");
                None
            }
        }
    }

    /// A file in the extension's folder, as a relative path with forward slashes.
    fn file(&mut self, obj: &Map<String, Value>, path: &str, key: &str, required: bool, kinds: &[&str]) -> Option<String> {
        let at = join(path, key);
        let text = self.text(obj, path, key, required, 200)?;
        match relative_path(&text) {
            Ok(file) => {
                let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                if kinds.contains(&ext.as_str()) {
                    Some(file)
                } else {
                    self.problem(at, format!("This must be a .{} file.", kinds.join(" or .")));
                    None
                }
            }
            Err(why) => {
                self.problem(at, why);
                None
            }
        }
    }

    fn array<'a>(&mut self, obj: &'a Map<String, Value>, path: &str, key: &str, max: usize) -> Vec<(String, &'a Value)> {
        let at = join(path, key);
        match obj.get(key) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                if items.len() > max {
                    self.problem(at.clone(), format!("This lists {}; the most is {max}.", items.len()));
                }
                items.iter().take(max).enumerate().map(|(i, v)| (format!("{at}[{i}]"), v)).collect()
            }
            Some(_) => {
                self.problem(at, "This must be a list.");
                Vec::new()
            }
        }
    }

    fn object<'a>(&mut self, value: &'a Value, path: &str) -> Option<&'a Map<String, Value>> {
        match value {
            Value::Object(map) => Some(map),
            _ => {
                self.problem(path, "This must be an object.");
                None
            }
        }
    }

    /// An id: lowercase letters, digits and single hyphens, starting with a letter.
    fn slug(&mut self, obj: &Map<String, Value>, path: &str, key: &str, max: usize, seen: &mut BTreeSet<String>) -> Option<String> {
        let id = self.text(obj, path, key, true, max)?;
        if !slug(&id) {
            self.problem(join(path, key), "Use lowercase letters, digits and single hyphens, starting with a letter.");
            return None;
        }
        if !seen.insert(id.clone()) {
            self.problem(join(path, key), format!("{id} is used twice."));
            return None;
        }
        Some(id)
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_string() } else { format!("{path}.{key}") }
}

/// Text direction marks, which could make a name read as something else.
fn bidi(c: char) -> bool {
    ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c) || c == '\u{200e}' || c == '\u{200f}'
}

/// Lowercase letters, digits and single hyphens, starting with a letter and not ending with a hyphen.
pub fn slug(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && !s.ends_with('-')
        && !s.contains("--")
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// An extension's id: a slug of 2 to 30 characters, so `<id>.localhost` is a host name and
/// `ext_<id>_<tool>` fits an MCP tool name.
pub fn valid_id(id: &str) -> bool {
    (2..=30).contains(&id.len()) && slug(id)
}

/// A tool's name: lowercase letters, digits and underscores, starting with a letter.
pub fn valid_tool_name(name: &str) -> bool {
    (1..=29).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A path inside the extension's folder: relative, forward slashes, no `..`.
pub fn relative_path(text: &str) -> Result<String, String> {
    let text = text.trim().trim_start_matches("./");
    if text.is_empty() {
        return Err("Name a file in the extension's folder.".into());
    }
    if text.starts_with('/') || text.contains('\\') || text.contains(':') {
        return Err("Use a path inside the extension's folder, with forward slashes, like ui/index.html.".into());
    }
    if text.contains(['?', '#']) {
        return Err("A file path can't have ? or #.".into());
    }
    let mut parts = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err("A file path can't climb out of the extension's folder with ...".into()),
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return Err("Name a file in the extension's folder.".into());
    }
    Ok(parts.join("/"))
}

/// `MAJOR.MINOR.PATCH`, with an optional `-prerelease` and `+build`, as semver writes it.
pub fn semver(version: &str) -> bool {
    let (core, rest) = match version.find(['-', '+']) {
        Some(at) => (&version[..at], Some(&version[at..])),
        None => (version, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    let numeric = |p: &&str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && (p.len() == 1 || !p.starts_with('0'));
    if parts.len() != 3 || !parts.iter().all(numeric) {
        return false;
    }
    let Some(rest) = rest else { return true };
    let ident = |s: &str| !s.is_empty() && s.split('.').all(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    let (pre, build) = match rest.strip_prefix('-') {
        Some(pre) => match pre.split_once('+') {
            Some((p, b)) => (Some(p), Some(b)),
            None => (Some(pre), None),
        },
        None => (None, rest.strip_prefix('+')),
    };
    pre.is_none_or(ident) && build.is_none_or(ident)
}

/// A host `network:fetch` may name: a lowercase DNS name, `*.` and a name of two labels or more, or
/// an IPv4 address.
pub fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let octets: Vec<&str> = host.split('.').collect();
    if octets.len() == 4 && octets.iter().all(|o| o.chars().all(|c| c.is_ascii_digit())) {
        return octets.iter().all(|o| o.parse::<u8>().is_ok() && (o.len() == 1 || !o.starts_with('0')));
    }
    let (wild, name) = match host.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, host),
    };
    let labels: Vec<&str> = name.split('.').collect();
    let label = |l: &&str| {
        (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    labels.iter().all(label) && (!wild || labels.len() >= 2)
}

/// Whether a request's host is one `allowed` names: exactly, or under a `*.` name.
pub fn host_allowed<'a>(host: &str, mut allowed: impl Iterator<Item = &'a str>) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allowed.any(|a| match a.strip_prefix("*.") {
        Some(domain) => host.len() > domain.len() + 1 && host.ends_with(domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.',
        None => host == a,
    })
}

/// The closest of `candidates` to a mistyped word, when it's close enough to be a typo.
pub fn closest<'a>(word: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let cur = row[j + 1];
                row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
                prev = cur;
            }
        }
        row[b.len()]
    };
    candidates.map(|c| (distance(word, c), c)).filter(|(d, c)| *d <= 2.max(c.len() / 4)).min_by_key(|(d, _)| *d).map(|(_, c)| c)
}

fn permissions(check: &mut Check, obj: &Map<String, Value>) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut hosts = 0;
    for (path, item) in check.array(obj, "", "permissions", 40) {
        let Some(text) = item.as_str().map(str::trim) else {
            check.problem(path, "A permission is a string, like containers:read.");
            continue;
        };
        if let Some(list) = text.strip_prefix(FETCH) {
            if list.split(',').all(|h| h.trim().is_empty()) {
                check.problem(path, "Name the hosts it may reach, like network:fetch:api.github.com.");
                continue;
            }
            for host in list.split(',').map(str::trim).filter(|h| !h.is_empty()) {
                if valid_host(host) {
                    hosts += 1;
                    out.insert(format!("{FETCH}{host}"));
                } else {
                    check.problem(
                        path.clone(),
                        format!("{host} isn't a host network:fetch can name. Use a lowercase name like api.github.com, *.example.com for every name under one, or an IPv4 address."),
                    );
                }
            }
        } else if PERMISSIONS.contains(&text) {
            out.insert(text.to_string());
        } else {
            let near = closest(text, PERMISSIONS.iter().copied()).map(|n| format!(" Did you mean {n}?")).unwrap_or_default();
            check.problem(path, format!("{text} isn't a permission Quayside knows.{near} It knows {}, and network:fetch:<hosts>.", PERMISSIONS.join(", ")));
        }
    }
    if hosts > MAX_HOSTS {
        check.problem("permissions", format!("network:fetch names {hosts} hosts; the most is {MAX_HOSTS}."));
    }
    out.into_iter().collect()
}

/// JSON schema keywords a tool's input may use, at any depth.
const SCHEMA_KEYS: [&str; 18] = [
    "type",
    "description",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "default",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "pattern",
    "format",
    "title",
    "examples",
];
const SCHEMA_TYPES: [&str; 7] = ["string", "number", "integer", "boolean", "array", "object", "null"];

/// Checks a schema: known keywords, known types, and nesting no deeper than 4.
fn schema_part(check: &mut Check, value: &Value, path: &str, depth: usize) {
    let Some(obj) = check.object(value, path) else { return };
    if depth > 4 {
        check.problem(path, "Nest schemas no deeper than 4.");
        return;
    }
    check.keys(obj, path, &SCHEMA_KEYS);
    match obj.get("type") {
        None => {}
        Some(Value::String(t)) if SCHEMA_TYPES.contains(&t.as_str()) => {}
        Some(Value::Array(ts)) if ts.iter().all(|t| t.as_str().is_some_and(|t| SCHEMA_TYPES.contains(&t))) => {}
        Some(_) => check.problem(join(path, "type"), format!("A type is one of {}.", SCHEMA_TYPES.join(", "))),
    }
    match obj.get("properties") {
        None => {}
        Some(Value::Object(props)) => {
            for (key, prop) in props {
                schema_part(check, prop, &format!("{path}.properties.{key}"), depth + 1);
            }
        }
        Some(_) => check.problem(join(path, "properties"), "This must be an object of property schemas."),
    }
    if let Some(items) = obj.get("items") {
        schema_part(check, items, &join(path, "items"), depth + 1);
    }
    if let Some(required) = obj.get("required") {
        let props = obj.get("properties").and_then(Value::as_object);
        match required {
            Value::Array(names) => {
                for (i, name) in names.iter().enumerate() {
                    match name.as_str() {
                        Some(n) if props.is_some_and(|p| p.contains_key(n)) => {}
                        Some(n) => check.problem(format!("{path}.required[{i}]"), format!("{n} isn't one of its properties.")),
                        None => check.problem(format!("{path}.required[{i}]"), "A required property is named by a string."),
                    }
                }
            }
            _ => check.problem(join(path, "required"), "This must be a list of property names."),
        }
    }
    if obj.get("additionalProperties").is_some_and(|a| !a.is_boolean()) {
        check.problem(join(path, "additionalProperties"), "This must be true or false.");
    }
}

/// A tool's input schema: an object, strict unless it says otherwise. `Null` when it has problems.
fn input_schema(check: &mut Check, obj: &Map<String, Value>, path: &str) -> Value {
    let at = join(path, "input");
    let Some(value) = obj.get("input").filter(|v| !v.is_null()) else {
        return json!({ "type": "object", "properties": {}, "additionalProperties": false });
    };
    let before = check.problems.len();
    schema_part(check, value, &at, 0);
    if check.problems.len() > before {
        return Value::Null;
    }
    if value.get("type").and_then(Value::as_str) != Some("object") {
        check.problem(join(&at, "type"), "A tool's input is an object: set type to object.");
        return Value::Null;
    }
    let mut schema = value.clone();
    if let Some(map) = schema.as_object_mut() {
        map.entry("properties").or_insert_with(|| json!({}));
        map.entry("additionalProperties").or_insert(Value::Bool(false));
    }
    let bytes = schema.to_string().len();
    if bytes > MAX_SCHEMA_BYTES {
        check.problem(at, format!("This schema is {bytes} bytes; the most is {MAX_SCHEMA_BYTES}."));
        return Value::Null;
    }
    schema
}

fn contributes(check: &mut Check, obj: &Map<String, Value>, granted: &[String]) -> Contributes {
    let mut out = Contributes::default();
    let Some(value) = obj.get("contributes").filter(|v| !v.is_null()) else { return out };
    let Some(c) = check.object(value, "contributes") else { return out };
    check.keys(c, "contributes", &["pages", "tabs", "commands", "tools"]);

    let mut ids = BTreeSet::new();
    for (path, item) in check.array(c, "contributes", "pages", MAX_PAGES) {
        let Some(p) = check.object(item, &path) else { continue };
        check.keys(p, &path, &["id", "title", "path"]);
        let id = check.slug(p, &path, "id", 30, &mut ids);
        let title = check.text(p, &path, "title", true, 30);
        let file = check.file(p, &path, "path", false, &["html", "htm"]);
        if let (Some(id), Some(title)) = (id, title) {
            out.pages.push(Page { id, title, path: file });
        }
    }

    let mut ids = BTreeSet::new();
    for (path, item) in check.array(c, "contributes", "tabs", MAX_TABS) {
        let Some(t) = check.object(item, &path) else { continue };
        check.keys(t, &path, &["id", "title", "for", "path"]);
        let id = check.slug(t, &path, "id", 30, &mut ids);
        let title = check.text(t, &path, "title", true, 24);
        let target = match t.get("for").and_then(Value::as_str) {
            Some("container") => Some(Target::Container),
            Some("image") => Some(Target::Image),
            Some("app") => Some(Target::App),
            _ => {
                check.problem(join(&path, "for"), "A tab is for container, image or app pages.");
                None
            }
        };
        let file = check.file(t, &path, "path", false, &["html", "htm"]);
        if let (Some(id), Some(title), Some(target)) = (id, title, target) {
            out.tabs.push(Tab { id, title, target, path: file });
        }
    }

    let mut ids = BTreeSet::new();
    let commands = check.array(c, "contributes", "commands", MAX_COMMANDS);
    if !commands.is_empty() && !granted.iter().any(|g| g == PALETTE_COMMANDS) {
        check.problem("contributes.commands", format!("Commands need the {PALETTE_COMMANDS} permission. Add it to permissions."));
    }
    for (path, item) in commands {
        let Some(cmd) = check.object(item, &path) else { continue };
        check.keys(cmd, &path, &["id", "title"]);
        let id = check.slug(cmd, &path, "id", 30, &mut ids);
        let title = check.text(cmd, &path, "title", true, 60);
        if let (Some(id), Some(title)) = (id, title) {
            out.commands.push(Command { id, title });
        }
    }

    let mut names = BTreeSet::new();
    let tools = check.array(c, "contributes", "tools", MAX_TOOLS);
    if !tools.is_empty() && !granted.iter().any(|g| g == MCP_TOOLS) {
        check.problem("contributes.tools", format!("Tools need the {MCP_TOOLS} permission. Add it to permissions."));
    }
    for (path, item) in tools {
        let Some(t) = check.object(item, &path) else { continue };
        check.keys(t, &path, &["name", "title", "description", "effect", "input"]);
        let name = match check.text(t, &path, "name", true, 29) {
            Some(n) if !valid_tool_name(&n) => {
                check.problem(join(&path, "name"), "Use lowercase letters, digits and underscores, starting with a letter.");
                None
            }
            Some(n) if !names.insert(n.clone()) => {
                check.problem(join(&path, "name"), format!("{n} is used twice."));
                None
            }
            other => other,
        };
        let title = check.text(t, &path, "title", true, 40);
        let description = check.text(t, &path, "description", true, 500);
        let effect = match t.get("effect").and_then(Value::as_str) {
            Some("read") => Some(Effect::Read),
            Some("change") => Some(Effect::Change),
            Some("destroy") => Some(Effect::Destroy),
            _ => {
                check.problem(join(&path, "effect"), "Say what calling it does: read, change or destroy. Quayside asks the user before change and destroy.");
                None
            }
        };
        let input = input_schema(check, t, &path);
        if let (Some(name), Some(title), Some(description), Some(effect), false) = (name, title, description, effect, input.is_null()) {
            out.tools.push(Tool { name, title, description, effect, input });
        }
    }
    out
}

fn backend(check: &mut Check, obj: &Map<String, Value>) -> Option<BackendSpec> {
    let value = obj.get("backend").filter(|v| !v.is_null())?;
    let b = check.object(value, "backend")?;
    check.keys(b, "backend", &["compose", "socket"]);
    let compose = check.file(b, "backend", "compose", true, &["yaml", "yml"]);
    let socket = check.text(b, "backend", "socket", false, 100);
    if socket.as_deref().is_some_and(|s| !crate::extensions::safe_name(s)) {
        check.problem("backend.socket", "Use letters, digits, '.', '_' and '-' for the socket's name.");
        return None;
    }
    Some(BackendSpec { compose: compose?, socket })
}

/// Reads a manifest, or says everything wrong with it. `reserved` says which ids Quayside's own
/// toolsets take, and `budget` measures what its tools would cost an agent.
pub fn parse_with(text: &str, reserved: &dyn Fn(&str) -> bool, budget: &dyn Fn(&Manifest) -> Option<Problem>) -> Result<Manifest, Vec<Problem>> {
    if text.len() > MAX_BYTES {
        return Err(vec![Problem {
            path: String::new(),
            message: format!("{FILE} is {} KB; the most Quayside reads is {} KB.", text.len() >> 10, MAX_BYTES >> 10),
        }]);
    }
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| vec![Problem { path: String::new(), message: format!("{FILE} isn't valid JSON: {e}.") }])?;
    let mut check = Check { problems: Vec::new() };
    let Some(obj) = check.object(&value, "") else { return Err(check.problems) };
    check.keys(
        obj,
        "",
        &["$schema", "manifestVersion", "id", "name", "version", "publisher", "description", "icon", "ui", "permissions", "contributes", "backend"],
    );

    match obj.get("manifestVersion").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(n) if n > VERSION => {
            check.problem("manifestVersion", format!("This Quayside reads manifest version {VERSION}. Update Quayside to install this extension."))
        }
        _ => check.problem("manifestVersion", format!("Set manifestVersion to {VERSION}.")),
    }
    let id = match check.text(obj, "", "id", true, 30) {
        Some(id) if !valid_id(&id) => {
            check.problem("id", "Use 2 to 30 lowercase letters, digits and single hyphens, starting with a letter: it becomes the extension's address.");
            None
        }
        Some(id) if RESERVED.contains(&id.as_str()) || reserved(&id) => {
            check.problem("id", format!("Quayside uses {id} itself. Choose another id."));
            None
        }
        other => other,
    };
    let name = check.text(obj, "", "name", true, 40);
    let version = match check.text(obj, "", "version", true, 64) {
        Some(v) if !semver(&v) => {
            check.problem("version", "Use a version like 1.0.0.");
            None
        }
        other => other,
    };
    let publisher = check.text(obj, "", "publisher", true, 60);
    let description = check.text(obj, "", "description", false, 300);
    let icon = check.file(obj, "", "icon", false, &["svg", "png"]);
    let ui = match obj.get("ui") {
        Some(v) => check.object(v, "ui").and_then(|u| {
            check.keys(u, "ui", &["entry"]);
            check.file(u, "ui", "entry", true, &["html", "htm"]).map(|entry| Ui { entry })
        }),
        None => {
            check.problem("ui", "Name the page Quayside shows: \"ui\": { \"entry\": \"index.html\" }.");
            None
        }
    };
    let granted = permissions(&mut check, obj);
    let contributes = contributes(&mut check, obj, &granted);
    let backend = backend(&mut check, obj);
    if !check.problems.is_empty() {
        return Err(check.problems);
    }
    let (Some(id), Some(name), Some(version), Some(publisher), Some(ui)) = (id, name, version, publisher, ui) else {
        return Err(vec![Problem { path: String::new(), message: format!("{FILE} is missing something it needs.") }]);
    };
    let manifest = Manifest { manifest_version: VERSION, id, name, version, publisher, description, icon, ui, permissions: granted, contributes, backend };
    match budget(&manifest) {
        Some(problem) => Err(vec![problem]),
        None => Ok(manifest),
    }
}

/// Reads a manifest, with Quayside's toolsets' names reserved and its MCP toolset budget.
pub fn parse(text: &str) -> Result<Manifest, Vec<Problem>> {
    parse_with(text, &|id| crate::mcp::tools::toolset(id).is_some(), &crate::mcp::tools::extension_budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &str) -> String {
        std::fs::read_to_string(crate::persist::fixtures::path(&format!("quayside-extensions/{path}"))).unwrap()
    }

    fn problems(text: &str) -> Vec<Problem> {
        parse(text).expect_err("it has problems")
    }

    #[test]
    fn valid_manifests_read() {
        for name in ["minimal.json", "everything.json"] {
            let m = parse(&fixture(&format!("valid/{name}"))).unwrap_or_else(|p| panic!("{name}: {p:?}"));
            assert_eq!(m.manifest_version, VERSION, "{name}");
        }
        let m = parse(&fixture("valid/everything.json")).unwrap();
        assert_eq!(m.id, "port-notes");
        assert_eq!(
            m.permissions,
            [
                "containers:act",
                "containers:read",
                "logs:read",
                "mcp:tools",
                "network:fetch:*.example.com",
                "network:fetch:api.github.com",
                "notifications",
                "palette:commands"
            ],
            "sorted, once each, with each host a permission of its own"
        );
        assert_eq!(m.hosts().collect::<Vec<_>>(), ["*.example.com", "api.github.com"]);
        assert_eq!(m.contributes.tabs[0].target, Target::Container);
        assert_eq!(m.contributes.tools[0].input["additionalProperties"], json!(false), "strict unless the schema says otherwise");
        assert_eq!(m.frame_path(Some("notes"), None), Some("notes.html"));
        assert_eq!(m.frame_path(None, Some("ports")), Some("index.html"));
        assert_eq!(m.frame_path(Some("nope"), None), None);
        assert_eq!(m.backend.as_ref().map(|b| b.compose.as_str()), Some("backend/compose.yaml"));
        let minimal = parse(&fixture("valid/minimal.json")).unwrap();
        assert!(minimal.permissions.is_empty() && minimal.contributes == Contributes::default() && minimal.backend.is_none());
    }

    #[test]
    fn the_samples_manifest_reads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/extension-hello").join(FILE);
        let m = parse(&std::fs::read_to_string(path).unwrap()).unwrap_or_else(|p| panic!("{p:?}"));
        assert_eq!(m.id, "hello");
    }

    /// Each invalid fixture lists in `_expect` the problems it has: where, and part of what's said.
    #[test]
    fn invalid_manifests_say_what_and_where() {
        let dir = crate::persist::fixtures::path("quayside-extensions/invalid");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let mut value: Value = serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let expect = value.as_object_mut().and_then(|m| m.remove("_expect")).unwrap_or_else(|| panic!("{name} says what it expects"));
            let found = problems(&value.to_string());
            for e in expect.as_array().into_iter().flatten() {
                let (path, message) = (e["path"].as_str().unwrap(), e["message"].as_str().unwrap());
                assert!(found.iter().any(|p| p.path == path && p.message.contains(message)), "{name}: expected {path}: {message} in {found:?}");
            }
            seen += 1;
        }
        assert!(seen >= 8, "the invalid fixtures are there");
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let found = problems(
            r#"{"manifestVersion":1,"id":"X","name":"","version":"1.0","publisher":"me","ui":{"entry":"../x.html"},"permissions":["containers:raed"]}"#,
        );
        let paths: Vec<&str> = found.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["id", "name", "version", "ui.entry", "permissions[0]"]);
        assert!(found[4].message.contains("Did you mean containers:read?"), "{}", found[4].message);
        assert_eq!(
            summary(&found[..1]),
            "quayside-extension.json has a problem: id: Use 2 to 30 lowercase letters, digits and single hyphens, starting with a letter: it becomes the extension's address."
        );
        assert!(summary(&found).starts_with("quayside-extension.json has 5 problems. The first: id:"));
    }

    #[test]
    fn ids_and_names_take_their_shapes() {
        assert!(
            valid_id("hello") && valid_id("port-notes2") && !valid_id("h") && !valid_id("Hello") && !valid_id("a--b") && !valid_id("a-") && !valid_id("1a")
        );
        assert!(!valid_id(&"a".repeat(31)));
        assert!(valid_tool_name("count_containers") && !valid_tool_name("Count") && !valid_tool_name("a-b") && !valid_tool_name(&"a".repeat(30)));
        let reserved = problems(r#"{"manifestVersion":1,"id":"images","name":"x","version":"1.0.0","publisher":"me","ui":{"entry":"index.html"}}"#);
        assert!(reserved[0].message.contains("Quayside uses images itself"), "{reserved:?}");
    }

    #[test]
    fn versions_are_semver() {
        for ok in ["1.0.0", "0.1.0", "10.20.30", "1.0.0-beta.1", "1.0.0+build.5", "1.0.0-rc.1+sha.abc"] {
            assert!(semver(ok), "{ok}");
        }
        for bad in ["1.0", "01.0.0", "1.0.0-", "1.0.0+", "v1.0.0", "1.0.0-be ta", ""] {
            assert!(!semver(bad), "{bad}");
        }
    }

    #[test]
    fn paths_stay_in_the_folder() {
        assert_eq!(relative_path("./ui/index.html").unwrap(), "ui/index.html");
        assert_eq!(relative_path("ui//a.html").unwrap(), "ui/a.html");
        for bad in ["../x.html", "/etc/x.html", "C:/x.html", "ui\\x.html", "a/../../x", "", "x.html?y", "http://x/y.html"] {
            assert!(relative_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hosts_match_exactly_or_under_a_wildcard() {
        for ok in ["api.github.com", "*.example.com", "localhost", "192.168.1.10", "a-b.c0.io"] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in ["*", "*.com", "API.github.com", "-a.com", "a..b", "1.2.3.256", "01.2.3.4", "exa mple.com", "*.*.com", "http://x.com", "x.com:443"] {
            assert!(!valid_host(bad), "{bad}");
        }
        let allowed = ["api.github.com", "*.example.com"];
        assert!(host_allowed("api.github.com", allowed.iter().copied()));
        assert!(host_allowed("API.GitHub.com.", allowed.iter().copied()));
        assert!(host_allowed("a.b.example.com", allowed.iter().copied()));
        assert!(!host_allowed("example.com", allowed.iter().copied()), "a wildcard covers names under it, not the name itself");
        assert!(!host_allowed("evilexample.com", allowed.iter().copied()));
        assert!(!host_allowed("github.com", allowed.iter().copied()));
        assert!(!host_allowed("api.github.com.evil.io", allowed.iter().copied()));
    }

    #[test]
    fn tools_and_commands_need_their_permissions() {
        let found = problems(
            r#"{"manifestVersion":1,"id":"hi","name":"Hi","version":"1.0.0","publisher":"me","ui":{"entry":"index.html"},
               "contributes":{"commands":[{"id":"go","title":"Go"}],"tools":[{"name":"t","title":"T","description":"d","effect":"read"}]}}"#,
        );
        assert!(found.iter().any(|p| p.path == "contributes.commands" && p.message.contains("palette:commands")), "{found:?}");
        assert!(found.iter().any(|p| p.path == "contributes.tools" && p.message.contains("mcp:tools")), "{found:?}");
    }

    #[test]
    fn tools_over_the_toolset_budget_are_refused_with_by_how_much() {
        let tool = |i: usize| {
            json!({ "name": format!("tool_{i}"), "title": "A tool", "description": "x".repeat(480), "effect": "read",
                "input": { "type": "object", "properties": { "a": { "type": "string", "description": "y".repeat(400) } } } })
        };
        let manifest = json!({ "manifestVersion": 1, "id": "big", "name": "Big", "version": "1.0.0", "publisher": "me", "ui": { "entry": "index.html" },
            "permissions": ["mcp:tools"], "contributes": { "tools": (0..10).map(tool).collect::<Vec<_>>() } });
        let found = problems(&manifest.to_string());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "contributes.tools");
        assert!(found[0].message.contains("over the 10,000 bytes"), "{}", found[0].message);
    }

    #[test]
    fn a_newer_manifest_version_asks_for_a_newer_quayside() {
        let found = problems(r#"{"manifestVersion":2,"id":"hi","name":"Hi","version":"1.0.0","publisher":"me","ui":{"entry":"index.html"}}"#);
        assert!(found[0].message.contains("Update Quayside"), "{found:?}");
        assert!(problems("{ not json")[0].message.contains("isn't valid JSON"));
        assert!(problems(&format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_BYTES)))[0].message.contains("the most Quayside reads"));
    }
}
