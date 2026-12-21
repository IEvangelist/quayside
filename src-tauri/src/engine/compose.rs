//! Compose projects: reading a compose file into a normalized project, and the labels and names
//! Compose uses, so apps Quayside starts look exactly like apps started by `docker compose`.
//!
//! Quayside covers the subset of the Compose Specification that apps use day to day. Anything it
//! doesn't apply is reported as a warning rather than silently ignored.

use std::{
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use oneyaml::{Mapping, Value as Yaml};
use serde::Serialize;

use super::{
    EnvVar,
    error::{EngineError, EngineResult},
    files, split_command,
};

/// File names Compose looks for, in order.
pub const FILE_NAMES: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"];

pub const LABEL_PROJECT: &str = "com.docker.compose.project";
pub const LABEL_SERVICE: &str = "com.docker.compose.service";
pub const LABEL_WORKING_DIR: &str = "com.docker.compose.project.working_dir";
pub const LABEL_CONFIG_FILES: &str = "com.docker.compose.project.config_files";
pub const LABEL_CONFIG_HASH: &str = "com.docker.compose.config-hash";
pub const LABEL_NUMBER: &str = "com.docker.compose.container-number";
pub const LABEL_ONEOFF: &str = "com.docker.compose.oneoff";
pub const LABEL_NETWORK: &str = "com.docker.compose.network";
pub const LABEL_VOLUME: &str = "com.docker.compose.volume";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub name: String,
    pub dir: String,
    pub file: String,
    pub services: Vec<Service>,
    pub networks: Vec<NetworkDef>,
    pub volumes: Vec<VolumeDef>,
    /// Keys defined under the top-level `secrets:` and `configs:`.
    pub secrets: Vec<String>,
    pub configs: Vec<String>,
    /// Services left out because they belong to a profile.
    pub skipped: Vec<String>,
    pub warnings: Vec<String>,
    /// The file as written, for showing it.
    pub source: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub image: Option<String>,
    pub build: Option<BuildDef>,
    pub command: Option<Vec<String>>,
    pub entrypoint: Option<Vec<String>>,
    pub environment: Vec<(String, String)>,
    pub ports: Vec<Port>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<ServiceNetwork>,
    pub depends_on: Vec<Dependency>,
    pub restart: Option<String>,
    pub container_name: Option<String>,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub labels: Vec<(String, String)>,
    pub healthcheck: Option<Healthcheck>,
    pub cpus: Option<String>,
    pub memory: Option<String>,
    #[serde(flatten)]
    pub extras: ServiceExtras,
}

/// Settings read for roles and preflight. Only `network_mode` shapes the container, and it joins
/// the config hash only when set, so containers created before Quayside read these aren't recreated.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceExtras {
    /// `service:<name>`, `container:<name>`, `host`, `none` or `bridge`.
    pub network_mode: Option<String>,
    /// `platform:` as written, like `linux/arm64`. Quayside doesn't pass it to the engine.
    pub platform: Option<String>,
    /// Names under the service's `secrets:` and `configs:` (Quayside doesn't apply either yet).
    pub secrets: Vec<String>,
    pub configs: Vec<String>,
    /// `env_file:` entries, resolved against the project folder.
    pub env_files: Vec<EnvFileRef>,
    /// `develop.watch` rules, in file order. Rules Quayside can't follow are left out and explained
    /// in `watch_issues` (and the project's warnings).
    pub watch: Vec<WatchRule>,
    pub watch_issues: Vec<String>,
}

/// What a `develop.watch` rule does when a file under its path changes.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WatchAction {
    /// Copy the change into the running container.
    #[serde(rename = "sync")]
    Sync,
    /// Rebuild the service's image and recreate its container.
    #[serde(rename = "rebuild")]
    Rebuild,
    /// Restart the container, copying nothing.
    #[serde(rename = "restart")]
    Restart,
    #[serde(rename = "sync+restart")]
    SyncRestart,
    /// Copy, then run a command in the container.
    #[serde(rename = "sync+exec")]
    SyncExec,
}

impl WatchAction {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "sync" => Self::Sync,
            "rebuild" => Self::Rebuild,
            "restart" => Self::Restart,
            "sync+restart" => Self::SyncRestart,
            "sync+exec" => Self::SyncExec,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Rebuild => "rebuild",
            Self::Restart => "restart",
            Self::SyncRestart => "sync+restart",
            Self::SyncExec => "sync+exec",
        }
    }

    /// Whether the rule copies files into the container, and so needs a `target`.
    pub fn syncs(self) -> bool {
        matches!(self, Self::Sync | Self::SyncRestart | Self::SyncExec)
    }
}

/// One `develop.watch` entry, with its path resolved on this PC.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchRule {
    pub action: WatchAction,
    /// An absolute folder or file on this PC.
    pub path: String,
    /// Where `path` lands in the container (an absolute path); set for the sync actions.
    pub target: Option<String>,
    /// `.dockerignore`-style patterns, relative to `path`.
    pub ignore: Vec<String>,
    /// When set, only matching files count; relative to `path` too.
    pub include: Vec<String>,
    /// Copy everything under `path` when watching starts, not just what changes after.
    pub initial_sync: bool,
    pub exec: Option<WatchExec>,
}

/// The command a `sync+exec` rule runs after copying.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchExec {
    pub command: Vec<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub environment: Vec<(String, String)>,
}

impl Hash for ServiceExtras {
    fn hash<H: Hasher>(&self, state: &mut H) {
        if let Some(mode) = &self.network_mode {
            mode.hash(state);
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvFileRef {
    pub path: String,
    pub required: bool,
}

/// Something `parse` refuses, or that Compose fills with an empty string. A lenient parse collects
/// these instead of stopping, so preflight can explain each one.
#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    /// `${NAME:?message}` or `${NAME?message}` with no value.
    RequiredVariable { name: String, message: String, service: Option<String> },
    /// `${NAME}` or `$NAME` with no value and no default: Compose uses an empty string.
    UnsetVariable { name: String, service: Option<String> },
    MissingEnvFile { service: String, path: String },
    UndefinedNetwork { service: String, key: String },
    UndefinedVolume { service: String, key: String },
    UnknownDependency { service: String, dependency: String },
    /// Anything else that stops the app from starting, said plainly, with what to change.
    Invalid { service: Option<String>, message: String, fix: String },
}

impl Issue {
    /// What strict parsing reports for this issue; `None` when it isn't an error there.
    fn strict_error(&self) -> Option<EngineError> {
        Some(invalid(match self {
            Issue::RequiredVariable { name, message, .. } => {
                if message.is_empty() {
                    format!("{name} must be set to start this app.")
                } else {
                    format!("{name}: {message}")
                }
            }
            Issue::UnsetVariable { .. } => return None,
            Issue::MissingEnvFile { service, path } => format!("The {service} service's env_file {path} doesn't exist."),
            Issue::UndefinedNetwork { service, key } => format!("The {service} service uses the {key} network, which isn't defined under networks:."),
            Issue::UndefinedVolume { service, key } => format!("The {service} service mounts the {key} volume, which isn't defined under volumes:."),
            Issue::UnknownDependency { service, dependency } => format!("{service} depends on {dependency}, which isn't a service in this file."),
            Issue::Invalid { message, fix, .. } => format!("{message} {fix}"),
        }))
    }
}

/// Collects issues, or turns the first error into a failure when parsing strictly.
struct Issues {
    lenient: bool,
    list: Vec<Issue>,
}

impl Issues {
    fn push(&mut self, issue: Issue) -> EngineResult<()> {
        if !self.lenient && let Some(e) = issue.strict_error() {
            return Err(e);
        }
        if !self.list.contains(&issue) {
            self.list.push(issue);
        }
        Ok(())
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct BuildDef {
    pub context: String,
    pub dockerfile: Option<String>,
    pub args: Vec<(String, String)>,
    pub target: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    pub host_ip: Option<String>,
    pub host: Option<u16>,
    pub container: u16,
    pub protocol: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum MountKind {
    Bind,
    Volume,
    Tmpfs,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Mount {
    pub kind: MountKind,
    /// A host path for binds, a project volume key for volumes, none for anonymous volumes.
    pub source: Option<String>,
    pub target: String,
    pub read_only: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct ServiceNetwork {
    pub key: String,
    pub aliases: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub service: String,
    /// `service_started`, `service_healthy` or `service_completed_successfully`.
    pub condition: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Healthcheck {
    pub disable: bool,
    /// The shell command to run (CMD forms are joined).
    pub test: Option<String>,
    pub interval: Option<String>,
    pub timeout: Option<String>,
    pub retries: Option<u32>,
    pub start_period: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDef {
    pub key: String,
    pub name: String,
    pub external: bool,
    pub internal: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeDef {
    pub key: String,
    pub name: String,
    pub external: bool,
}

/// Service keys Quayside applies. Others are reported.
const SUPPORTED: &[&str] = &[
    "image",
    "build",
    "command",
    "entrypoint",
    "environment",
    "env_file",
    "ports",
    "volumes",
    "networks",
    "depends_on",
    "restart",
    "container_name",
    "hostname",
    "user",
    "working_dir",
    "labels",
    "healthcheck",
    "profiles",
    "deploy",
    "expose",
    "stdin_open",
    "tty",
    "network_mode",
    "develop",
];

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// The compose file for a path: the file itself, or the first standard name in a folder.
pub fn find_file(path: &Path) -> EngineResult<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if path.is_dir() {
        return FILE_NAMES
            .iter()
            .map(|n| path.join(n))
            .find(|p| p.is_file())
            .ok_or_else(|| invalid(format!("There's no compose.yaml in {}. Choose the compose file itself, or a folder that has one.", path.display())));
    }
    Err(invalid(format!("{} doesn't exist anymore.", path.display())))
}

/// Compose project names are lowercase letters, digits, dashes and underscores.
pub fn project_name(raw: &str) -> String {
    let name: String = raw.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let name = name.trim_start_matches(['-', '_']).to_string();
    if name.is_empty() { "app".into() } else { name }
}

/// Reads `KEY=value` lines, as in `.env` and `env_file`.
pub fn parse_env_file(text: &str) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let value = if value.len() >= 2 && ((value.starts_with('"') && value.ends_with('"')) || (value.starts_with('\'') && value.ends_with('\''))) {
            value[1..value.len() - 1].to_string()
        } else {
            value.split(" #").next().unwrap_or(value).trim().to_string()
        };
        vars.push((key.trim().to_string(), value));
    }
    vars
}

/// `${VAR}`, `${VAR:-default}`, `${VAR-default}`, `${VAR:?message}`, `$VAR` and `$$`.
pub fn interpolate(input: &str, vars: &HashMap<String, String>) -> EngineResult<String> {
    let mut issues = Issues { lenient: false, list: Vec::new() };
    interpolate_with(input, &mut Interp { vars, service: None, issues: &mut issues })
}

/// Interpolation state: which service is being read, and where unset variables are reported.
struct Interp<'a> {
    vars: &'a HashMap<String, String>,
    service: Option<String>,
    issues: &'a mut Issues,
}

fn interpolate_with(input: &str, ctx: &mut Interp) -> EngineResult<String> {
    let vars = ctx.vars;
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            Some('$') => {
                out.push('$');
                i += 2;
            }
            Some('{') => {
                let end = chars[i + 2..].iter().position(|c| *c == '}').map(|p| p + i + 2).ok_or_else(|| invalid(format!("“{input}” has an unclosed ${{.")))?;
                let body: String = chars[i + 2..end].iter().collect();
                out.push_str(&expand(&body, ctx)?);
                i = end + 1;
            }
            Some(c) if c.is_ascii_alphabetic() || *c == '_' => {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let name: String = chars[start..end].iter().collect();
                match vars.get(&name) {
                    Some(v) => out.push_str(v),
                    None => ctx.issues.push(Issue::UnsetVariable { name, service: ctx.service.clone() })?,
                }
                i = end;
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    Ok(out)
}

fn expand(body: &str, ctx: &mut Interp) -> EngineResult<String> {
    let split = body.find([':', '-', '?', '+']);
    let (name, op) = match split {
        Some(at) => body.split_at(at),
        None => (body, ""),
    };
    let value = ctx.vars.get(name);
    let set = value.is_some();
    let non_empty = value.is_some_and(|v| !v.is_empty());
    let current = value.cloned().unwrap_or_default();
    Ok(if let Some(default) = op.strip_prefix(":-") {
        if non_empty { current } else { default.to_string() }
    } else if let Some(default) = op.strip_prefix('-') {
        if set { current } else { default.to_string() }
    } else if let Some(message) = op.strip_prefix(":?").or_else(|| op.strip_prefix('?')) {
        if non_empty || (set && !op.starts_with(':')) {
            current
        } else {
            ctx.issues.push(Issue::RequiredVariable { name: name.to_string(), message: message.to_string(), service: ctx.service.clone() })?;
            String::new()
        }
    } else if let Some(alt) = op.strip_prefix(":+") {
        if non_empty { alt.to_string() } else { String::new() }
    } else if let Some(alt) = op.strip_prefix('+') {
        if set { alt.to_string() } else { String::new() }
    } else {
        if !set {
            ctx.issues.push(Issue::UnsetVariable { name: name.to_string(), service: ctx.service.clone() })?;
        }
        current
    })
}

fn interpolate_tree(value: &mut Yaml, ctx: &mut Interp) -> EngineResult<()> {
    match value {
        Yaml::String(s) => *s = interpolate_with(s, ctx)?,
        Yaml::Sequence(items) => {
            for item in items {
                interpolate_tree(item, ctx)?;
            }
        }
        Yaml::Mapping(map) => {
            for (_, v) in map.iter_mut() {
                interpolate_tree(v, ctx)?;
            }
        }
        Yaml::Tagged(tagged) => interpolate_tree(&mut tagged.value, ctx)?,
        _ => {}
    }
    Ok(())
}

/// Interpolates the whole file, noting which service each unset variable belongs to.
fn interpolate_root(root: &mut Yaml, ctx: &mut Interp) -> EngineResult<()> {
    let Yaml::Mapping(map) = root else { return interpolate_tree(root, ctx) };
    for (key, value) in map.iter_mut() {
        match (key.as_str(), value) {
            (Some("services"), Yaml::Mapping(services)) => {
                for (name, service) in services.iter_mut() {
                    ctx.service = scalar(name);
                    interpolate_tree(service, ctx)?;
                }
                ctx.service = None;
            }
            (_, other) => interpolate_tree(other, ctx)?,
        }
    }
    Ok(())
}

/// A scalar as text: numbers and booleans included, so `PORT: 80` works.
fn scalar(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn get<'a>(map: &'a Mapping, key: &str) -> Option<&'a Yaml> {
    map.get(&Yaml::String(key.into())).filter(|v| !v.is_null())
}

fn text(map: &Mapping, key: &str) -> Option<String> {
    get(map, key).and_then(scalar).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn strings(v: &Yaml) -> Vec<String> {
    match v {
        Yaml::Sequence(items) => items.iter().filter_map(scalar).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// `command:` as a list, or a string split like a shell would.
fn command(v: Option<&Yaml>) -> EngineResult<Option<Vec<String>>> {
    Ok(match v {
        None => None,
        Some(seq @ Yaml::Sequence(_)) => Some(strings(seq)),
        Some(other) => scalar(other).map(|s| split_command(&s)).transpose()?,
    })
}

/// `environment:` and `labels:` accept a list of `KEY=value` or a map.
fn pairs(v: Option<&Yaml>, from_shell: &HashMap<String, String>) -> Vec<(String, String)> {
    match v {
        Some(Yaml::Sequence(items)) => items
            .iter()
            .filter_map(scalar)
            .filter_map(|item| match item.split_once('=') {
                Some((k, v)) => Some((k.trim().to_string(), v.to_string())),
                // `- KEY` takes the value from the shell, and is dropped when it isn't set.
                None => from_shell.get(item.trim()).map(|v| (item.trim().to_string(), v.clone())),
            })
            .collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let k = scalar(k)?;
                match scalar(v) {
                    Some(v) => Some((k, v)),
                    None if v.is_null() => from_shell.get(&k).map(|v| (k.clone(), v.clone())),
                    None => None,
                }
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn resolve_path(dir: &Path, raw: &str) -> String {
    let path = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        std::env::home_dir().map(|h| h.join(rest)).unwrap_or_else(|| PathBuf::from(raw))
    } else {
        let p = PathBuf::from(raw);
        if p.is_absolute() || raw.starts_with('/') { p } else { dir.join(p) }
    };
    clean(&path)
}

/// Folds `.` and `..` without touching the disk, so missing folders still read well.
fn clean(path: &Path) -> String {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// `"8080:80"`, `"127.0.0.1:8080:80/udp"`, `"80"`, or the long form.
fn ports(v: Option<&Yaml>, service: &str, warnings: &mut Vec<String>) -> Vec<Port> {
    let mut out = Vec::new();
    let Some(Yaml::Sequence(items)) = v else { return out };
    for item in items {
        if let Yaml::Mapping(m) = item {
            let container = text(m, "target").and_then(|t| t.parse().ok());
            let host = text(m, "published").and_then(|p| p.parse().ok());
            match container {
                Some(container) => out.push(Port {
                    host_ip: text(m, "host_ip"),
                    host,
                    container,
                    protocol: text(m, "protocol").unwrap_or_else(|| "tcp".into()),
                }),
                None => warnings.push(format!("{service}: a port entry has no target, so it was skipped.")),
            }
            continue;
        }
        let Some(raw) = scalar(item) else { continue };
        let (spec, protocol) = raw.split_once('/').map(|(s, p)| (s.to_string(), p.to_string())).unwrap_or((raw.clone(), "tcp".into()));
        let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
        let parsed = match parts.as_slice() {
            [c] => c.parse().ok().map(|c| Port { host_ip: None, host: None, container: c, protocol: protocol.clone() }),
            [c, h] => c.parse().ok().map(|c| Port { host_ip: None, host: h.parse().ok(), container: c, protocol: protocol.clone() }),
            [c, h, ip] => c.parse().ok().map(|c| Port { host_ip: Some(ip.trim_matches(['[', ']']).to_string()), host: h.parse().ok(), container: c, protocol: protocol.clone() }),
            _ => None,
        };
        match parsed {
            Some(p) => out.push(p),
            None => warnings.push(format!("{service}: Quayside can't publish “{raw}” (port ranges aren't supported yet).")),
        }
    }
    out
}

/// `"./data:/data:ro"`, `"db-data:/var/lib/db"`, `"/cache"`, or the long form.
fn mounts(v: Option<&Yaml>, dir: &Path, service: &str, warnings: &mut Vec<String>) -> Vec<Mount> {
    let mut out = Vec::new();
    let Some(Yaml::Sequence(items)) = v else { return out };
    let is_path = |s: &str| s.starts_with('.') || s.starts_with('/') || s.starts_with('~') || s.contains('\\') || s.as_bytes().get(1) == Some(&b':');
    for item in items {
        if let Yaml::Mapping(m) = item {
            let kind = match text(m, "type").as_deref() {
                Some("bind") => MountKind::Bind,
                Some("tmpfs") => MountKind::Tmpfs,
                Some("volume") | None => MountKind::Volume,
                Some(other) => {
                    warnings.push(format!("{service}: {other} mounts aren't supported, so one was skipped."));
                    continue;
                }
            };
            let Some(target) = text(m, "target") else { continue };
            let source = text(m, "source").map(|s| if kind == MountKind::Bind { resolve_path(dir, &s) } else { s });
            let read_only = get(m, "read_only").and_then(Yaml::as_bool).unwrap_or(false);
            out.push(Mount { kind, source, target, read_only });
            continue;
        }
        let Some(raw) = scalar(item) else { continue };
        // A Windows drive letter's colon isn't a separator: C:\data:/data.
        let (source, rest) = match raw.as_bytes() {
            [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => match raw[2..].split_once(':') {
                Some((s, r)) => (Some(format!("{}{}", &raw[..2], s)), r.to_string()),
                None => (None, raw.clone()),
            },
            _ => match raw.split_once(':') {
                Some((s, r)) => (Some(s.to_string()), r.to_string()),
                None => (None, raw.clone()),
            },
        };
        let (target, mode) = rest.split_once(':').map(|(t, m)| (t.to_string(), m.to_string())).unwrap_or((rest, String::new()));
        let read_only = mode.split(',').any(|m| m == "ro");
        out.push(match source {
            Some(s) if is_path(&s) => Mount { kind: MountKind::Bind, source: Some(resolve_path(dir, &s)), target, read_only },
            Some(s) => Mount { kind: MountKind::Volume, source: Some(s), target, read_only },
            None => Mount { kind: MountKind::Volume, source: None, target, read_only },
        });
    }
    out
}

fn service_networks(v: Option<&Yaml>) -> Vec<ServiceNetwork> {
    match v {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).map(|key| ServiceNetwork { key, aliases: Vec::new() }).collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let key = scalar(k)?;
                let aliases = match v {
                    Yaml::Mapping(m) => get(m, "aliases").map(strings).unwrap_or_default(),
                    _ => Vec::new(),
                };
                Some(ServiceNetwork { key, aliases })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn depends_on(v: Option<&Yaml>) -> Vec<Dependency> {
    match v {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).map(|service| Dependency { service, condition: "service_started".into() }).collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let service = scalar(k)?;
                let condition = match v {
                    Yaml::Mapping(m) => text(m, "condition"),
                    _ => None,
                }
                .unwrap_or_else(|| "service_started".into());
                Some(Dependency { service, condition })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn healthcheck(v: Option<&Yaml>) -> Option<Healthcheck> {
    let Some(Yaml::Mapping(m)) = v else { return None };
    let disable = get(m, "disable").and_then(Yaml::as_bool).unwrap_or(false);
    let test = match get(m, "test") {
        Some(Yaml::Sequence(items)) => {
            let parts: Vec<String> = items.iter().filter_map(scalar).collect();
            match parts.split_first() {
                Some((first, _)) if first == "NONE" => {
                    return Some(Healthcheck { disable: true, test: None, interval: None, timeout: None, retries: None, start_period: None });
                }
                Some((first, rest)) if first == "CMD-SHELL" => Some(rest.join(" ")),
                Some((first, rest)) if first == "CMD" => Some(rest.iter().map(|a| if a.contains(char::is_whitespace) { format!("'{a}'") } else { a.clone() }).collect::<Vec<_>>().join(" ")),
                Some(_) => Some(parts.join(" ")),
                None => None,
            }
        }
        Some(other) => scalar(other),
        None => None,
    };
    Some(Healthcheck {
        disable,
        test,
        interval: text(m, "interval"),
        timeout: text(m, "timeout"),
        retries: text(m, "retries").and_then(|r| r.parse().ok()),
        start_period: text(m, "start_period"),
    })
}

/// `develop.watch`: which files to follow while developing, and what to do when they change. A rule
/// Quayside can't follow is left out, with one plain sentence saying why.
fn develop_watch(v: Option<&Yaml>, dir: &Path, service: &str, has_build: bool) -> (Vec<WatchRule>, Vec<String>) {
    let (mut rules, mut problems) = (Vec::new(), Vec::new());
    let Some(Yaml::Mapping(develop)) = v else { return (rules, problems) };
    let items = match get(develop, "watch") {
        Some(Yaml::Sequence(items)) => items,
        Some(_) => {
            problems.push(format!("{service}: develop.watch should be a list of rules, so it's ignored."));
            return (rules, problems);
        }
        None => return (rules, problems),
    };
    for (i, item) in items.iter().enumerate() {
        let n = i + 1;
        let Yaml::Mapping(m) = item else {
            problems.push(format!("{service}: watch rule {n} isn't a mapping, so it's skipped."));
            continue;
        };
        let Some(path) = text(m, "path") else {
            problems.push(format!("{service}: watch rule {n} has no path, so it's skipped."));
            continue;
        };
        let action = match text(m, "action") {
            Some(raw) => match WatchAction::parse(&raw) {
                Some(a) => a,
                None => {
                    problems.push(format!("{service}: watch rule {n} has the action “{raw}”, which isn't sync, rebuild, restart, sync+restart or sync+exec, so it's skipped."));
                    continue;
                }
            },
            None => {
                problems.push(format!("{service}: watch rule {n} ({path}) has no action, so it's skipped."));
                continue;
            }
        };
        let target = text(m, "target");
        if action.syncs() {
            match target.as_deref() {
                None => {
                    problems.push(format!("{service}: watch rule {n} ({path}) needs a target to {} into, so it's skipped.", action.as_str()));
                    continue;
                }
                Some(t) if !t.starts_with('/') => {
                    problems.push(format!("{service}: watch rule {n}'s target “{t}” isn't an absolute path in the container (like /app/src), so it's skipped."));
                    continue;
                }
                _ => {}
            }
        }
        if action == WatchAction::Rebuild && !has_build {
            problems.push(format!("{service}: watch rule {n} ({path}) rebuilds, but the service has no build section, so it's skipped."));
            continue;
        }
        let exec = match get(m, "exec") {
            Some(Yaml::Mapping(e)) => command(get(e, "command")).ok().flatten().filter(|c| !c.is_empty()).map(|command| WatchExec {
                command,
                user: text(e, "user"),
                working_dir: text(e, "working_dir"),
                environment: pairs(get(e, "environment"), &HashMap::new()),
            }),
            _ => None,
        };
        if action == WatchAction::SyncExec && exec.is_none() {
            problems.push(format!("{service}: watch rule {n} ({path}) is sync+exec but has no exec.command, so it's skipped."));
            continue;
        }
        rules.push(WatchRule {
            action,
            path: resolve_path(dir, &path),
            target: target.filter(|_| action.syncs()).map(|t| files::container_path(&t).unwrap_or(t)),
            ignore: get(m, "ignore").map(strings).unwrap_or_default(),
            include: get(m, "include").map(strings).unwrap_or_default(),
            initial_sync: get(m, "initial_sync").and_then(Yaml::as_bool).unwrap_or(false),
            exec: exec.filter(|_| action == WatchAction::SyncExec),
        });
    }
    (rules, problems)
}

fn parse_service(name: &str, map: &Mapping, dir: &Path, vars: &HashMap<String, String>, warnings: &mut Vec<String>, issues: &mut Issues) -> EngineResult<Service> {
    for (key, _) in map {
        if let Some(key) = key.as_str() && !SUPPORTED.contains(&key) {
            warnings.push(format!("{name}: Quayside doesn't apply “{key}” yet, so it's ignored."));
        }
    }
    let build = match get(map, "build") {
        Some(Yaml::Mapping(b)) => Some(BuildDef {
            context: resolve_path(dir, &text(b, "context").unwrap_or_else(|| ".".into())),
            dockerfile: text(b, "dockerfile"),
            args: pairs(get(b, "args"), vars),
            target: text(b, "target"),
        }),
        Some(other) => scalar(other).map(|c| BuildDef { context: resolve_path(dir, &c), dockerfile: None, args: Vec::new(), target: None }),
        None => None,
    };
    let image = text(map, "image");
    if image.is_none() && build.is_none() {
        return Err(invalid(format!("The {name} service needs an image or a build section.")));
    }

    // env_file first, then environment, which wins.
    let mut environment: Vec<(String, String)> = Vec::new();
    let env_files = match get(map, "env_file") {
        Some(Yaml::Sequence(items)) => items
            .iter()
            .filter_map(|i| match i {
                Yaml::Mapping(m) => text(m, "path").map(|p| (p, get(m, "required").and_then(Yaml::as_bool).unwrap_or(true))),
                other => scalar(other).map(|p| (p, true)),
            })
            .collect(),
        Some(other) => scalar(other).map(|p| vec![(p, true)]).unwrap_or_default(),
        None => Vec::new(),
    };
    let mut env_refs = Vec::new();
    for (file, required) in env_files {
        let path = resolve_path(dir, &file);
        match std::fs::read_to_string(&path) {
            Ok(text) => environment.extend(parse_env_file(&text)),
            Err(_) if !required => {}
            Err(_) => issues.push(Issue::MissingEnvFile { service: name.to_string(), path: path.clone() })?,
        }
        env_refs.push(EnvFileRef { path, required });
    }
    for (k, v) in pairs(get(map, "environment"), vars) {
        environment.retain(|(key, _)| *key != k);
        environment.push((k, v));
    }

    let (mut cpus, mut memory) = (None, None);
    if let Some(Yaml::Mapping(deploy)) = get(map, "deploy") {
        if let Some(Yaml::Mapping(resources)) = get(deploy, "resources") && let Some(Yaml::Mapping(limits)) = get(resources, "limits") {
            cpus = text(limits, "cpus");
            memory = text(limits, "memory");
        }
        for (key, _) in deploy {
            if key.as_str().is_some_and(|k| k != "resources") {
                warnings.push(format!("{name}: only deploy.resources.limits applies outside Swarm; the rest of deploy is ignored."));
                break;
            }
        }
    }

    let restart = text(map, "restart").map(|r| r.split(':').next().unwrap_or("no").to_string());
    if let Some(r) = &restart && !matches!(r.as_str(), "no" | "always" | "on-failure" | "unless-stopped") {
        return Err(invalid(format!("The {name} service's restart policy “{r}” isn't one Compose knows.")));
    }

    let network_mode = text(map, "network_mode");
    if network_mode.is_some() && get(map, "networks").is_some() {
        issues.push(Issue::Invalid {
            service: Some(name.to_string()),
            message: format!("The {name} service sets both network_mode and networks, and Compose allows only one."),
            fix: "Keep network_mode to share another service's network, or networks to join your own.".into(),
        })?;
    }
    // Long-form secrets and configs name their source as `source:`.
    let refs = |key: &str| -> Vec<String> {
        match get(map, key) {
            Some(Yaml::Sequence(items)) => items
                .iter()
                .filter_map(|i| match i {
                    Yaml::Mapping(m) => text(m, "source"),
                    other => scalar(other),
                })
                .collect(),
            _ => Vec::new(),
        }
    };

    let mounts = mounts(get(map, "volumes"), dir, name, warnings);
    let (mut watch, mut watch_issues) = develop_watch(get(map, "develop"), dir, name, build.is_some());
    // As Compose does: a folder that's already bind-mounted shows changes in the container by itself.
    watch.retain(|rule| {
        let mounted = mounts.iter().any(|m| m.kind == MountKind::Bind && m.source.as_deref().is_some_and(|s| Path::new(s).eq(Path::new(&rule.path))));
        if mounted && rule.action.syncs() {
            watch_issues.push(format!("{name}: {} is already mounted into the container, so its watch rule isn't needed and is skipped.", rule.path));
        }
        !(mounted && rule.action.syncs())
    });
    warnings.extend(watch_issues.iter().cloned());

    Ok(Service {
        name: name.to_string(),
        image,
        build,
        command: command(get(map, "command"))?,
        entrypoint: command(get(map, "entrypoint"))?,
        environment,
        ports: ports(get(map, "ports"), name, warnings),
        mounts,
        networks: if network_mode.is_some() { Vec::new() } else { service_networks(get(map, "networks")) },
        depends_on: depends_on(get(map, "depends_on")),
        restart,
        container_name: text(map, "container_name"),
        hostname: text(map, "hostname"),
        user: text(map, "user"),
        working_dir: text(map, "working_dir"),
        labels: pairs(get(map, "labels"), &HashMap::new()),
        healthcheck: healthcheck(get(map, "healthcheck")),
        cpus,
        memory,
        extras: ServiceExtras {
            network_mode,
            platform: text(map, "platform"),
            secrets: refs("secrets"),
            configs: refs("configs"),
            env_files: env_refs,
            watch,
            watch_issues,
        },
    })
}

/// Variables for interpolation: `.env` beside the compose file, overridden by the environment.
pub fn variables(dir: &Path) -> HashMap<String, String> {
    let mut vars: HashMap<String, String> = std::fs::read_to_string(dir.join(".env")).map(|t| parse_env_file(&t).into_iter().collect()).unwrap_or_default();
    vars.extend(std::env::vars());
    vars
}

/// The project name when the file doesn't set one: its folder, except that `aspire publish`
/// writes into `aspire-output` (or a folder under it), so those take the AppHost folder's name.
fn default_name(dir: &Path) -> String {
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut at = dir;
    for _ in 0..2 {
        if named(at).eq_ignore_ascii_case("aspire-output") {
            return at.parent().map(named).unwrap_or_default();
        }
        match at.parent() {
            Some(p) => at = p,
            None => break,
        }
    }
    named(dir)
}

/// Reads and normalizes a compose file.
pub fn load(file: &Path) -> EngineResult<Project> {
    let (text, file, dir) = read(file)?;
    parse(&text, &file, &dir, &variables(&dir))
}

/// Reads a compose file for preflight: problems `load` refuses come back as issues instead.
pub fn load_lenient(file: &Path) -> EngineResult<(Project, Vec<Issue>)> {
    let (text, file, dir) = read(file)?;
    parse_lenient(&text, &file, &dir, &variables(&dir))
}

fn read(file: &Path) -> EngineResult<(String, PathBuf, PathBuf)> {
    let file = find_file(file)?;
    let text = std::fs::read_to_string(&file).map_err(|e| invalid(format!("Quayside couldn't read {}: {e}", file.display())))?;
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok((text, file, dir))
}

pub fn parse(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>) -> EngineResult<Project> {
    parse_with(source, file, dir, vars, false).map(|(p, _)| p)
}

pub fn parse_lenient(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>) -> EngineResult<(Project, Vec<Issue>)> {
    parse_with(source, file, dir, vars, true)
}

fn parse_with(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>, lenient: bool) -> EngineResult<(Project, Vec<Issue>)> {
    let mut issues = Issues { lenient, list: Vec::new() };
    let mut root: Yaml = oneyaml::from_str_with(source, &oneyaml::Compat::serde_yaml()).map_err(|e| invalid(format!("{} isn't valid YAML: {e}", file.file_name().unwrap_or_default().to_string_lossy())))?;
    interpolate_root(&mut root, &mut Interp { vars, service: None, issues: &mut issues })?;
    let Yaml::Mapping(root) = root else { return Err(invalid("A compose file starts with a services: section.")) };
    let name = project_name(&text(&root, "name").unwrap_or_else(|| default_name(dir)));
    let mut warnings = Vec::new();
    for (key, _) in &root {
        if let Some(key) = key.as_str() && !matches!(key, "name" | "services" | "networks" | "volumes" | "version") && !key.starts_with("x-") {
            warnings.push(format!("Quayside doesn't apply the top-level “{key}” section yet."));
        }
    }

    let Some(Yaml::Mapping(services_map)) = get(&root, "services") else {
        return Err(invalid("This compose file has no services."));
    };
    let mut services = Vec::new();
    let mut skipped = Vec::new();
    for (key, value) in services_map {
        let Some(service_name) = scalar(key) else { continue };
        let Yaml::Mapping(map) = value else { return Err(invalid(format!("The {service_name} service is empty."))) };
        if get(map, "profiles").is_some_and(|p| !strings(p).is_empty()) {
            skipped.push(service_name);
            continue;
        }
        services.push(parse_service(&service_name, map, dir, vars, &mut warnings, &mut issues)?);
    }
    if services.is_empty() {
        return Err(invalid("Every service in this file belongs to a profile, so there's nothing to start."));
    }

    let mut networks: Vec<NetworkDef> = definitions(get(&root, "networks"))
        .into_iter()
        .map(|(key, def)| NetworkDef {
            name: def.name.unwrap_or_else(|| if def.external { key.clone() } else { format!("{name}_{key}") }),
            external: def.external,
            internal: def.internal,
            key,
        })
        .collect();
    // Services without networks join the project's default network, as do services that name it.
    // A service with network_mode uses another's network (or none), so it joins nothing itself.
    let joins = |s: &Service| s.extras.network_mode.is_none();
    let wants_default = services.iter().any(|s| joins(s) && (s.networks.is_empty() || s.networks.iter().any(|n| n.key == "default")));
    if wants_default && !networks.iter().any(|n| n.key == "default") {
        networks.push(NetworkDef { key: "default".into(), name: format!("{name}_default"), external: false, internal: false });
    }
    for service in &mut services {
        if service.networks.is_empty() && joins(service) {
            service.networks.push(ServiceNetwork { key: "default".into(), aliases: Vec::new() });
        }
        let mut undefined = Vec::new();
        for net in &service.networks {
            if !networks.iter().any(|n| n.key == net.key) {
                issues.push(Issue::UndefinedNetwork { service: service.name.clone(), key: net.key.clone() })?;
                undefined.push(net.key.clone());
            }
        }
        service.networks.retain(|n| !undefined.contains(&n.key));
    }

    let volumes: Vec<VolumeDef> = definitions(get(&root, "volumes"))
        .into_iter()
        .map(|(key, def)| VolumeDef { name: def.name.unwrap_or_else(|| if def.external { key.clone() } else { format!("{name}_{key}") }), external: def.external, key })
        .collect();
    for service in &services {
        for m in service.mounts.iter().filter(|m| m.kind == MountKind::Volume) {
            if let Some(source) = &m.source && !volumes.iter().any(|v| &v.key == source) {
                issues.push(Issue::UndefinedVolume { service: service.name.clone(), key: source.clone() })?;
            }
        }
    }

    // Dependencies on services that aren't in the file are dropped once reported, so the rest still orders.
    let known: Vec<String> = services.iter().map(|s| s.name.clone()).collect();
    for service in &mut services {
        let mut unknown = Vec::new();
        for dep in &service.depends_on {
            if !known.contains(&dep.service) {
                issues.push(Issue::UnknownDependency { service: service.name.clone(), dependency: dep.service.clone() })?;
                unknown.push(dep.service.clone());
            }
        }
        service.depends_on.retain(|d| !unknown.contains(&d.service));
        if let Some(target) = service.network_service().map(str::to_string) {
            if target == service.name || !known.contains(&target) {
                issues.push(Issue::Invalid {
                    service: Some(service.name.clone()),
                    message: format!("{} shares the network of {target} (network_mode: service:{target}), which isn't another service in this file.", service.name),
                    fix: format!("Name the service whose network {} should share.", service.name),
                })?;
                service.extras.network_mode = None;
            } else if !service.ports.is_empty() {
                issues.push(Issue::Invalid {
                    service: Some(service.name.clone()),
                    message: format!("{} shares {target}'s network, so it can't publish ports of its own.", service.name),
                    fix: format!("Move its ports: to {target}."),
                })?;
            }
        }
    }

    let project = Project {
        name,
        dir: dir.to_string_lossy().into_owned(),
        file: file.to_string_lossy().into_owned(),
        services,
        networks,
        volumes,
        secrets: definitions(get(&root, "secrets")).into_keys().collect(),
        configs: definitions(get(&root, "configs")).into_keys().collect(),
        skipped,
        warnings,
        source: source.to_string(),
    };
    if let Err(e) = order(&project) {
        issues.push(Issue::Invalid { service: None, message: e.to_string(), fix: "Remove one depends_on entry from the loop.".into() })?;
    }
    Ok((project, issues.list))
}
struct Definition {
    name: Option<String>,
    external: bool,
    internal: bool,
}

fn definitions(v: Option<&Yaml>) -> BTreeMap<String, Definition> {
    let mut out = BTreeMap::new();
    let Some(Yaml::Mapping(map)) = v else { return out };
    for (k, v) in map {
        let Some(key) = scalar(k) else { continue };
        let def = match v {
            Yaml::Mapping(m) => Definition {
                name: text(m, "name"),
                external: get(m, "external").map(|e| e.as_bool().unwrap_or(true)).unwrap_or(false),
                internal: get(m, "internal").and_then(Yaml::as_bool).unwrap_or(false),
            },
            _ => Definition { name: None, external: false, internal: false },
        };
        out.insert(key, def);
    }
    out
}

/// Services in start order: everything a service depends on comes before it.
pub fn order(project: &Project) -> EngineResult<Vec<&Service>> {
    let by_name: HashMap<&str, &Service> = project.services.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut done: Vec<&Service> = Vec::new();
    let mut visiting: Vec<&str> = Vec::new();
    fn visit<'a>(s: &'a Service, by_name: &HashMap<&str, &'a Service>, done: &mut Vec<&'a Service>, visiting: &mut Vec<&'a str>) -> EngineResult<()> {
        if done.iter().any(|d| d.name == s.name) {
            return Ok(());
        }
        if visiting.contains(&s.name.as_str()) {
            return Err(EngineError::InvalidInput(format!("The services depend on each other in a loop: {} → {}.", visiting.join(" → "), s.name)));
        }
        visiting.push(&s.name);
        for dep in s.depends_on.iter().map(|d| d.service.as_str()).chain(s.network_service()) {
            let target = by_name.get(dep).ok_or_else(|| EngineError::InvalidInput(format!("{} depends on {dep}, which isn't a service in this file.", s.name)))?;
            visit(target, by_name, done, visiting)?;
        }
        visiting.pop();
        done.push(s);
        Ok(())
    }
    for s in &project.services {
        visit(s, &by_name, &mut done, &mut visiting)?;
    }
    Ok(done)
}

impl Service {
    /// The service whose network this one shares (`network_mode: service:<name>`).
    pub fn network_service(&self) -> Option<&str> {
        self.extras.network_mode.as_deref()?.strip_prefix("service:").map(str::trim)
    }
}

impl Project {
    pub fn container_name(&self, service: &Service) -> String {
        service.container_name.clone().unwrap_or_else(|| format!("{}-{}-1", self.name, service.name))
    }

    /// The image a service runs: its own, or the one Compose names for a build.
    pub fn image(&self, service: &Service) -> String {
        service.image.clone().unwrap_or_else(|| format!("{}-{}", self.name, service.name))
    }

    pub fn network(&self, key: &str) -> Option<&NetworkDef> {
        self.networks.iter().find(|n| n.key == key)
    }

    pub fn volume(&self, key: &str) -> Option<&VolumeDef> {
        self.volumes.iter().find(|v| v.key == key)
    }

    pub fn service(&self, name: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.name == name)
    }

    /// A fingerprint of everything that shapes a service's container. When it changes, the
    /// container is recreated; when it doesn't, an existing container is reused.
    pub fn config_hash(&self, service: &Service) -> String {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        service.hash(&mut h);
        self.image(service).hash(&mut h);
        for n in &service.networks {
            self.network(&n.key).map(|d| &d.name).hash(&mut h);
        }
        format!("{:016x}", h.finish())
    }

    /// The labels Compose puts on a service's container.
    pub fn labels(&self, service: &Service) -> Vec<EnvVar> {
        let mut labels: Vec<EnvVar> = service.labels.iter().map(|(k, v)| EnvVar { key: k.clone(), value: v.clone() }).collect();
        for (key, value) in [
            (LABEL_PROJECT, self.name.clone()),
            (LABEL_SERVICE, service.name.clone()),
            (LABEL_WORKING_DIR, self.dir.clone()),
            (LABEL_CONFIG_FILES, self.file.clone()),
            (LABEL_CONFIG_HASH, self.config_hash(service)),
            (LABEL_NUMBER, "1".into()),
            (LABEL_ONEOFF, "False".into()),
        ] {
            labels.push(EnvVar { key: key.into(), value });
        }
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(text: &str, vars: &[(&str, &str)]) -> EngineResult<Project> {
        let vars = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        parse(text, Path::new(&crate::engine::native(r"C:\src\shop\compose.yaml")), Path::new(&crate::engine::native(r"C:\src\shop")), &vars)
    }

    #[test]
    fn interpolates_like_compose() {
        let vars: HashMap<String, String> = [("TAG".into(), "8".into()), ("EMPTY".into(), String::new())].into();
        assert_eq!(interpolate("redis:${TAG}", &vars).unwrap(), "redis:8");
        assert_eq!(interpolate("${MISSING:-alpine}", &vars).unwrap(), "alpine");
        assert_eq!(interpolate("${EMPTY:-x}|${EMPTY-x}", &vars).unwrap(), "x|");
        assert_eq!(interpolate("$TAG and $$HOME", &vars).unwrap(), "8 and $HOME");
        assert!(interpolate("${PASSWORD:?set a password}", &vars).unwrap_err().to_string().contains("set a password"));
    }

    #[test]
    fn reads_a_typical_app() {
        let p = parse_str(
            r#"
name: Shop
services:
  web:
    build: ./web
    ports: ["8080:80", "127.0.0.1:9229:9229/tcp"]
    environment:
      API_URL: http://api:5000
      DEBUG: true
    depends_on:
      api:
        condition: service_healthy
  api:
    image: shop/api:${TAG:-latest}
    command: ["dotnet", "Api.dll"]
    volumes: ["./config:/config:ro", "data:/var/lib/api", "/tmp/cache"]
    networks: [back]
    healthcheck:
      test: ["CMD-SHELL", "curl -f http://localhost:5000/health"]
      interval: 10s
    deploy: { resources: { limits: { cpus: "0.5", memory: 512M } } }
  tools:
    image: alpine
    profiles: [debug]
networks:
  back: {}
volumes:
  data:
"#,
            &[],
        )
        .unwrap();
        assert_eq!(p.name, "shop");
        assert_eq!(p.skipped, ["tools"]);
        let web = &p.services.iter().find(|s| s.name == "web").unwrap();
        assert_eq!(web.build.as_ref().unwrap().context, crate::engine::native(r"C:\src\shop\web"));
        assert_eq!(web.ports[1], Port { host_ip: Some("127.0.0.1".into()), host: Some(9229), container: 9229, protocol: "tcp".into() });
        assert!(web.environment.contains(&("DEBUG".into(), "true".into())));
        assert_eq!(web.networks[0].key, "default");
        assert_eq!(p.image(web), "shop-web");
        let api = &p.services.iter().find(|s| s.name == "api").unwrap();
        assert_eq!(api.image.as_deref(), Some("shop/api:latest"));
        assert_eq!(api.mounts[0], Mount { kind: MountKind::Bind, source: Some(crate::engine::native(r"C:\src\shop\config")), target: "/config".into(), read_only: true });
        assert_eq!(api.mounts[1].kind, MountKind::Volume);
        assert_eq!(api.mounts[2], Mount { kind: MountKind::Volume, source: None, target: "/tmp/cache".into(), read_only: false });
        assert_eq!(api.healthcheck.as_ref().unwrap().test.as_deref(), Some("curl -f http://localhost:5000/health"));
        assert_eq!((api.cpus.as_deref(), api.memory.as_deref()), (Some("0.5"), Some("512M")));
        assert_eq!(p.network("back").unwrap().name, "shop_back");
        assert_eq!(p.volume("data").unwrap().name, "shop_data");
        let names: Vec<&str> = order(&p).unwrap().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["api", "web"]);
        assert_eq!(p.container_name(web), "shop-web-1");
        assert!(p.labels(web).iter().any(|l| l.key == LABEL_PROJECT && l.value == "shop"));
    }

    #[test]
    fn reports_problems_plainly() {
        assert!(parse_str("services:\n  a:\n    image: x\n    depends_on: [b]\n  b:\n    image: y\n    depends_on: [a]\n", &[]).unwrap_err().to_string().contains("loop"));
        assert!(parse_str("services:\n  a:\n    environment: {}\n", &[]).unwrap_err().to_string().contains("needs an image"));
        assert!(parse_str("services:\n  a:\n    image: x\n    volumes: [missing:/data]\n", &[]).unwrap_err().to_string().contains("isn't defined"));
        let p = parse_str("services:\n  a:\n    image: x\n    privileged: true\nsecrets: {}\n", &[]).unwrap();
        assert_eq!(p.warnings.len(), 2);
    }

    #[test]
    fn hash_changes_with_config() {
        let a = parse_str("services:\n  web:\n    image: nginx\n", &[]).unwrap();
        let b = parse_str("services:\n  web:\n    image: nginx\n    ports: [\"80:80\"]\n", &[]).unwrap();
        assert_eq!(a.config_hash(&a.services[0]), parse_str("services:\n  web:\n    image: nginx\n", &[]).unwrap().config_hash(&a.services[0]));
        assert_ne!(a.config_hash(&a.services[0]), b.config_hash(&b.services[0]));
    }

    #[test]
    fn reads_develop_watch() {
        let p = parse_str(
            r#"
services:
  web:
    build: ./web
    volumes: ["./web/static:/app/static"]
    develop:
      watch:
        - action: sync
          path: ./web/src
          target: /app/src/./
          ignore: [node_modules/, "*.tmp"]
          initial_sync: true
        - action: rebuild
          path: ./web/package.json
        - action: sync+exec
          path: ./web/styles
          target: /app/styles
          exec:
            command: npm run css
            user: node
        - action: sync
          path: ./web/static
          target: /app/static
        - action: sync
          path: ${SRC:-./web/lib}
          target: lib
        - action: teleport
          path: ./web
        - action: sync+exec
          path: ./web/x
          target: /x
  db:
    image: postgres
    develop:
      watch:
        - action: rebuild
          path: ./db
"#,
            &[],
        )
        .unwrap();
        let web = p.service("web").unwrap();
        let rules = &web.extras.watch;
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].action, WatchAction::Sync);
        assert_eq!(rules[0].path, crate::engine::native(r"C:\src\shop\web\src"));
        assert_eq!(rules[0].target.as_deref(), Some("/app/src"));
        assert_eq!(rules[0].ignore, ["node_modules/", "*.tmp"]);
        assert!(rules[0].initial_sync);
        assert_eq!(rules[1].action, WatchAction::Rebuild);
        assert_eq!(rules[1].target, None);
        assert_eq!(rules[2].exec.as_ref().unwrap().command, ["npm", "run", "css"]);
        assert_eq!(rules[2].exec.as_ref().unwrap().user.as_deref(), Some("node"));
        let issues = web.extras.watch_issues.join("\n");
        assert!(issues.contains("already mounted"), "{issues}");
        assert!(issues.contains("“lib” isn't an absolute path"), "{issues}");
        assert!(issues.contains("“teleport”"), "{issues}");
        assert!(issues.contains("no exec.command"), "{issues}");
        assert!(p.service("db").unwrap().extras.watch_issues[0].contains("no build section"));
        // Every skipped rule is also a warning on the app; develop itself isn't.
        assert_eq!(p.warnings.len(), 5);
        // Watch rules don't change what the container is, so they never recreate it.
        let plain = parse_str("services:\n  web:\n    build: ./web\n    volumes: [\"./web/static:/app/static\"]\n", &[]).unwrap();
        assert_eq!(p.config_hash(web), plain.config_hash(&plain.services[0]));
    }

    #[test]
    fn env_files_and_names() {
        assert_eq!(parse_env_file("# c\nA=1\nexport B=\"two words\"\nC=3 # note\n"), [("A".into(), "1".into()), ("B".into(), "two words".into()), ("C".into(), "3".into())]);
        assert_eq!(project_name("My App!"), "myapp");
    }
    #[test]
    fn aspire_output_takes_the_apphost_name() {
        use std::path::Path;
        assert_eq!(super::default_name(Path::new("C:/src/shop/aspire-output")), "shop");
        assert_eq!(super::default_name(Path::new("C:/src/shop/aspire-output/compose")), "shop");
        assert_eq!(super::default_name(Path::new("C:/src/shop")), "shop");
    }
}
