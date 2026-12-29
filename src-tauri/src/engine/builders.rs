//! BuildKit's builders and build cache. Docker Engine builds with BuildKit, and so does WSL
//! Containers: its session runs Docker Engine, whose own `docker` CLI (with Buildx) Quayside
//! reaches through `wslc system session run docker`. Podman builds with Buildah, which keeps cached
//! steps as images, and Apple's builder keeps its cache inside its own builder VM.
//!
//! On Docker Engine Quayside also makes, starts, stops, chooses and removes builders: BuildKit in a
//! container on the engine, a BuildKit daemon reached over TCP or SSH, or BuildKit pods in a
//! Kubernetes cluster.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Backend, QUERY_TIMEOUT,
    cli::operand,
    disk::{UsageCategory, UsageKind, parse_system_df},
    error::{EngineError, EngineResult},
    field, field_value, json_records,
    model::{EngineKind, Support},
};

/// One builder from `docker buildx ls`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Builder {
    pub name: String,
    /// `docker`, `docker-container`, `kubernetes` or `remote`.
    pub driver: Option<String>,
    /// The one `docker buildx build` uses.
    pub current: bool,
    /// `running`, `inactive`, `stopped` or `error`, from its first node.
    pub status: String,
    /// BuildKit's version on its first node.
    pub buildkit: Option<String>,
    /// Every platform its nodes build for, in the order they list them.
    pub platforms: Vec<String>,
    pub nodes: usize,
    pub error: Option<String>,
    /// When it last built, as Buildx records it.
    pub last_activity: Option<String>,
    /// Each node in detail, for Inspect.
    pub details: Vec<BuilderNode>,
}

/// One node of a builder: where BuildKit runs and how it's set up.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuilderNode {
    pub name: String,
    pub endpoint: Option<String>,
    pub status: String,
    pub buildkit: Option<String>,
    pub platforms: Vec<String>,
    /// The `--driver-opt` values it was made with, like `image` or `default-load`.
    pub driver_opts: Vec<Setting>,
    /// BuildKit daemon flags.
    pub flags: Vec<String>,
    /// What BuildKit says about its worker (executor, snapshotter, network), without the
    /// `org.mobyproject.buildkit.worker.` prefix.
    pub labels: Vec<Setting>,
    /// When BuildKit clears its cache, rule by rule.
    pub gc: Vec<GcRule>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Setting {
    pub key: String,
    pub value: String,
}

/// One of BuildKit's garbage collection rules.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GcRule {
    /// Applies to every cache record, not only ones no image uses.
    pub all: bool,
    pub filters: Vec<String>,
    /// Keeps what was used within this many seconds.
    pub keep_seconds: Option<u64>,
    pub max_used_bytes: Option<u64>,
    pub reserved_bytes: Option<u64>,
    pub min_free_bytes: Option<u64>,
}

/// Whether the engine has BuildKit builders and a build cache Quayside can list and clear.
pub fn cache_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Wslc => Support::Available,
        EngineKind::Podman => {
            Support::Unsupported { reason: "Podman builds with Buildah, which keeps cached steps as images. Removing unused images clears them.".into() }
        }
        EngineKind::Apple => Support::Unsupported { reason: "Apple's builder keeps its cache inside its own VM, which Quayside can't read yet.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_CACHE.into() },
    }
}

/// Whether Quayside can make, start, stop, choose and remove builders, and build on a chosen one.
pub fn manage_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker => Support::Available,
        EngineKind::Wslc => Support::Unsupported {
            reason: "WSL Containers builds with its own builder, and wslc build can't use another, so Quayside doesn't make or choose builders there.".into(),
        },
        EngineKind::Podman => Support::Unsupported { reason: "Podman builds with Buildah, which has no builders to make or choose.".into() },
        EngineKind::Apple => Support::Unsupported { reason: "Apple's engine builds with the one builder in its own VM.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

pub fn clears_cache(kind: EngineKind) -> bool {
    cache_support(kind) == Support::Available
}

fn unsupported(kind: EngineKind) -> EngineError {
    match cache_support(kind) {
        Support::Unsupported { reason } => EngineError::Unsupported(reason),
        Support::Available => EngineError::Unsupported(String::new()),
    }
}

fn cannot_manage(kind: EngineKind) -> EngineResult<()> {
    match manage_support(kind) {
        Support::Unsupported { reason } => Err(EngineError::Unsupported(reason)),
        Support::Available => Ok(()),
    }
}

/// A builder's name as Buildx accepts it: letters, digits, dots, dashes and underscores, starting
/// with a letter or digit.
pub fn checked_name(name: &str) -> EngineResult<String> {
    let n = name.trim();
    let ok = (1..=63).contains(&n.len())
        && n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !ok {
        return Err(EngineError::InvalidInput(format!(
            "“{n}” isn't a builder name. Use letters, digits, dots, dashes and underscores, starting with a letter or digit."
        )));
    }
    Ok(n.to_string())
}

fn gc_rules(node: &serde_json::Map<String, Value>) -> Vec<GcRule> {
    let bytes = |r: &serde_json::Map<String, Value>, keys: &[&str]| keys.iter().find_map(|k| r.get(*k).and_then(Value::as_u64)).filter(|b| *b > 0);
    field_value(node, "GCPolicy")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|r| GcRule {
            all: r.get("all").and_then(Value::as_bool).unwrap_or(false),
            filters: r.get("filter").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            // Nanoseconds, as Go's time.Duration marshals.
            keep_seconds: r.get("keepDuration").and_then(Value::as_u64).filter(|d| *d > 0).map(|d| d / 1_000_000_000),
            max_used_bytes: bytes(r, &["maxUsedSpace"]),
            // Buildx before 0.17 called it keepBytes.
            reserved_bytes: bytes(r, &["reservedSpace", "keepBytes"]),
            min_free_bytes: bytes(r, &["minFreeSpace"]),
        })
        .collect()
}

fn settings(node: &serde_json::Map<String, Value>, key: &str, strip: &str) -> Vec<Setting> {
    let mut list: Vec<Setting> = field_value(node, key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some(Setting { key: k.strip_prefix(strip).unwrap_or(k).to_string(), value: v.as_str()?.to_string() }))
        .collect();
    list.sort_by(|a, b| a.key.cmp(&b.key));
    list
}

fn node_detail(node: &serde_json::Map<String, Value>) -> BuilderNode {
    let error = field(node, "Err");
    BuilderNode {
        name: field(node, "Name").unwrap_or_default(),
        endpoint: field(node, "Endpoint"),
        status: if error.is_some() { "error".into() } else { field(node, "Status").map(|s| s.to_lowercase()).unwrap_or_else(|| "inactive".into()) },
        buildkit: field(node, "Version"),
        platforms: field_value(node, "Platforms").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        driver_opts: settings(node, "DriverOpts", ""),
        flags: field_value(node, "Flags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        labels: settings(node, "Labels", "org.mobyproject.buildkit.worker."),
        gc: gc_rules(node),
        error,
    }
}

/// Parses `docker buildx ls --format json`: one object per builder. Older Buildx leaves out
/// `Current` and can print a builder twice; a builder Docker can't reach has `Err` and no nodes.
pub fn parse_builders(out: &str) -> Vec<Builder> {
    let mut list: Vec<Builder> = Vec::new();
    for r in json_records(out) {
        let Some(name) = field(&r, "Name") else { continue };
        if list.iter().any(|b| b.name == name) {
            continue;
        }
        let nodes: Vec<&serde_json::Map<String, Value>> = field_value(&r, "Nodes")
            .and_then(Value::as_array)
            .map(|n| n.iter().filter_map(Value::as_object).filter(|n| field(n, "Name").is_some()).collect())
            .unwrap_or_default();
        let mut platforms: Vec<String> = Vec::new();
        for node in &nodes {
            for p in field_value(node, "Platforms").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !platforms.iter().any(|q| q == p) {
                    platforms.push(p.to_string());
                }
            }
        }
        let first = nodes.first();
        let error = field(&r, "Err").or_else(|| first.and_then(|n| field(n, "Err")));
        let status = if error.is_some() {
            "error".to_string()
        } else {
            first.and_then(|n| field(n, "Status")).map(|s| s.to_lowercase()).unwrap_or_else(|| "inactive".into())
        };
        list.push(Builder {
            name,
            driver: field(&r, "Driver"),
            current: field_value(&r, "Current").and_then(Value::as_bool).unwrap_or(false),
            status,
            buildkit: first.and_then(|n| field(n, "Version")),
            platforms,
            nodes: nodes.len(),
            error,
            // Go's zero time means it never built.
            last_activity: field(&r, "LastActivity").filter(|t| !t.starts_with("0001-")),
            details: nodes.iter().map(|n| node_detail(n)).collect(),
        });
    }
    // Buildx before 0.13 doesn't say which builder is current; with one builder, that's it.
    if list.len() == 1 && !list.iter().any(|b| b.current) {
        list[0].current = true;
    }
    list
}

/// Where a remote builder's BuildKit daemon answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Tcp {
        host: String,
        port: u16,
    },
    /// BuildKit's SSH helper runs `buildctl dial-stdio` on the host, through `socket` when given.
    Ssh {
        user: Option<String>,
        host: String,
        port: Option<u16>,
        socket: Option<String>,
    },
}

impl Endpoint {
    pub fn url(&self) -> String {
        match self {
            Endpoint::Tcp { host, port } => format!("tcp://{host}:{port}"),
            Endpoint::Ssh { user, host, port, socket } => {
                let user = user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
                let port = port.map(|p| format!(":{p}")).unwrap_or_default();
                format!("ssh://{user}{host}{port}{}", socket.as_deref().unwrap_or_default())
            }
        }
    }
}

/// A host name, an IPv4 address or a bracketed IPv6 address.
fn valid_host(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host.split('.').all(|label| !label.is_empty() && label.len() <= 63 && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// `host:port`, with the host possibly a bracketed IPv6 address.
fn host_and_port(text: &str) -> (&str, Option<&str>) {
    if text.starts_with('[') {
        return match text.split_once("]:") {
            Some((host, port)) => (&text[..host.len() + 1], Some(port)),
            None => (text, None),
        };
    }
    match text.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (text, None),
    }
}

/// Reads `tcp://host:port` or `ssh://[user@]host[:port][/socket]`, the endpoints Quayside connects
/// remote builders to.
pub fn parse_endpoint(text: &str) -> EngineResult<Endpoint> {
    let text = text.trim();
    let wrong = || {
        EngineError::InvalidInput("Use tcp://host:port for a BuildKit daemon that listens on TCP, or ssh://user@host for one Quayside reaches over SSH.".into())
    };
    let port = |p: &str| {
        p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| EngineError::InvalidInput(format!("“{p}” isn't a port. Use a number from 1 to 65535.")))
    };
    if let Some(rest) = text.strip_prefix("tcp://") {
        let (host, p) = host_and_port(rest.trim_end_matches('/'));
        if !valid_host(host) {
            return Err(EngineError::InvalidInput(format!("“{host}” isn't a host name or address.")));
        }
        let p = p.ok_or_else(|| EngineError::InvalidInput("Add the port BuildKit listens on, as in tcp://buildkit.example.com:1234.".into()))?;
        return Ok(Endpoint::Tcp { host: host.to_string(), port: port(p)? });
    }
    if let Some(rest) = text.strip_prefix("ssh://") {
        let (authority, socket) = match rest.find('/') {
            Some(i) => (&rest[..i], Some(&rest[i..])),
            None => (rest, None),
        };
        let (user, hostport) = match authority.rsplit_once('@') {
            Some((user, hostport)) => (Some(user), hostport),
            None => (None, authority),
        };
        if let Some(user) = user
            && (user.is_empty() || user.starts_with('-') || !user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
        {
            return Err(EngineError::InvalidInput(format!("“{user}” isn't a user name for SSH.")));
        }
        let (host, p) = host_and_port(hostport);
        if !valid_host(host) {
            return Err(EngineError::InvalidInput(format!("“{host}” isn't a host name or address.")));
        }
        let socket = socket.filter(|s| *s != "/");
        if let Some(s) = socket
            && !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
        {
            return Err(EngineError::InvalidInput(format!("“{s}” isn't a path to BuildKit's socket.")));
        }
        return Ok(Endpoint::Ssh {
            user: user.map(str::to_string),
            host: host.to_string(),
            port: p.map(port).transpose()?,
            socket: socket.map(str::to_string),
        });
    }
    Err(wrong())
}

/// TLS for a remote builder over TCP: files on this PC that Buildx reads.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTls {
    /// The certificate authority that signed BuildKit's certificate.
    pub ca_cert: String,
    /// A client certificate and key, when BuildKit asks for one.
    #[serde(default)]
    pub cert: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// The name on BuildKit's certificate, when it isn't the endpoint's host.
    #[serde(default)]
    pub server_name: Option<String>,
}

/// How a new builder runs BuildKit.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewDriver {
    /// BuildKit in a container on this engine.
    DockerContainer {
        /// The BuildKit image; Buildx's own when empty.
        #[serde(default)]
        image: Option<String>,
    },
    /// A BuildKit daemon that's already running, reached over TCP or SSH.
    Remote {
        endpoint: String,
        #[serde(default)]
        tls: Option<RemoteTls>,
    },
    /// BuildKit pods in the cluster of the current Kubernetes context.
    Kubernetes {
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        replicas: Option<u32>,
    },
}

impl NewDriver {
    pub fn name(&self) -> &'static str {
        match self {
            NewDriver::DockerContainer { .. } => "docker-container",
            NewDriver::Remote { .. } => "remote",
            NewDriver::Kubernetes { .. } => "kubernetes",
        }
    }
}

/// A builder to make.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewBuilder {
    pub name: String,
    pub driver: NewDriver,
    /// The platforms it builds for; empty lets BuildKit say what it can.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Loads what it builds into the engine, as the `docker` driver does.
    #[serde(default)]
    pub load: bool,
    /// Makes it the builder `docker buildx build` uses once it's running.
    #[serde(default)]
    pub make_default: bool,
}

/// An absolute path to an existing file, safe inside Buildx's comma-separated driver options.
fn tls_file(path: &str, what: &str) -> EngineResult<String> {
    let path = operand(path, what)?;
    if !Path::new(&path).is_absolute() || path.contains([',', '"']) {
        return Err(EngineError::InvalidInput(format!("Choose the {what} by its full path, without commas or quotes.")));
    }
    if !Path::new(&path).is_file() {
        return Err(EngineError::InvalidInput(format!("There's no {what} at {path}.")));
    }
    Ok(path)
}

/// A Kubernetes namespace: lowercase letters, digits and dashes.
fn namespace(name: &str) -> EngineResult<String> {
    let n = name.trim();
    let ok =
        (1..=63).contains(&n.len()) && !n.starts_with('-') && !n.ends_with('-') && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !ok {
        return Err(EngineError::InvalidInput(format!("“{n}” isn't a Kubernetes namespace. Use lowercase letters, digits and dashes.")));
    }
    Ok(n.to_string())
}

/// `linux/arm64` or `linux/arm/v7`.
fn checked_platform(platform: &str) -> EngineResult<String> {
    let p = platform.trim();
    let parts: Vec<&str> = p.split('/').collect();
    if (2..=3).contains(&parts.len()) && parts.iter().all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')) {
        Ok(p.to_string())
    } else {
        Err(EngineError::InvalidInput(format!("“{p}” isn't a platform. Use the form linux/arm64.")))
    }
}

/// A BuildKit image reference for the docker-container driver.
fn buildkit_image(image: &str) -> EngineResult<String> {
    let i = operand(image, "BuildKit image")?;
    if !i.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '@')) {
        return Err(EngineError::InvalidInput(format!("“{i}” isn't an image reference.")));
    }
    Ok(i)
}

/// Driver names Buildx gives builders that belong to a Docker context, which can't be removed
/// or stopped.
pub fn is_context_builder(driver: Option<&str>) -> bool {
    matches!(driver, Some("docker") | None)
}

/// What a failed builder command means, in plain words, when its own words don't say.
pub fn explain_failure(message: &str, endpoint: Option<&str>) -> String {
    let lower = message.to_lowercase();
    let at = endpoint.map(|e| format!(" at {e}")).unwrap_or_default();
    if lower.contains("context deadline exceeded") || lower.contains("connection refused") || lower.contains("no such host") || lower.contains("i/o timeout") {
        return format!(
            "Nothing answered{at} within 20 seconds. Check that buildkitd is running and listening there, as with buildkitd --addr tcp://0.0.0.0:1234, and that no firewall blocks the port."
        );
    }
    if lower.contains("x509") || lower.contains("certificate") {
        return format!("BuildKit{at} answered with a certificate this PC doesn't trust. Check the CA certificate and the server name.");
    }
    if lower.contains("existing instance") {
        return "A builder with that name already exists. Choose another name.".into();
    }
    message.to_string()
}

/// What a failed batch-mode SSH check means and how to fix it. Quayside never types a password or
/// accepts a host key, so both end up here.
pub fn explain_ssh(output: &str, endpoint: &Endpoint) -> String {
    let lower = output.to_lowercase();
    let (host, target) = match endpoint {
        Endpoint::Ssh { user, host, .. } => (host.clone(), user.as_ref().map_or_else(|| host.clone(), |u| format!("{u}@{host}"))),
        Endpoint::Tcp { host, .. } => (host.clone(), host.clone()),
    };
    if lower.contains("host key verification failed") || lower.contains("no matching host key") || lower.contains("remote host identification has changed") {
        return format!(
            "This PC doesn't know {host}'s host key yet. Connect once from a terminal with ssh {target}, check the fingerprint and accept it. Quayside never accepts a host key for you."
        );
    }
    if lower.contains("permission denied") || lower.contains("too many authentication failures") {
        return format!(
            "{host} asked for a password or a key this PC doesn't offer. Add your public key to the server, for example with ssh-copy-id {target}, or load it into ssh-agent. Quayside never types a password."
        );
    }
    if lower.contains("could not resolve hostname") || lower.contains("name or service not known") {
        return format!("There's no host called {host}. Check the name.");
    }
    if lower.contains("connection refused") || lower.contains("timed out") || lower.contains("no route to host") || lower.contains("network is unreachable") {
        return format!("Nothing answered SSH at {host}. Check the host and port, and that its SSH server is running.");
    }
    if lower.contains("buildctl") && (lower.contains("not found") || lower.contains("no such file")) {
        return format!("SSH to {host} works, but it has no buildctl. Install BuildKit there, so buildkitd and buildctl are on its PATH.");
    }
    let last = super::cli::meaningful_lines(output).last().map(|l| l.to_string());
    last.unwrap_or_else(|| format!("SSH to {host} failed without saying why."))
}

impl NewBuilder {
    /// The endpoint of a remote builder.
    pub fn endpoint(&self) -> EngineResult<Option<Endpoint>> {
        match &self.driver {
            NewDriver::Remote { endpoint, .. } => parse_endpoint(endpoint).map(Some),
            _ => Ok(None),
        }
    }
}

/// Each engine CLI's builders, read at most this often for deciding whether a build needs `--load`.
const LISTED_TTL: std::time::Duration = std::time::Duration::from_secs(30);
type Listed = (String, std::time::Instant, Vec<Builder>);
static LISTED: std::sync::Mutex<Vec<Listed>> = std::sync::Mutex::new(Vec::new());

fn cli_key(backend: &Backend) -> String {
    format!("{}\u{0}{}", backend.exe.display(), backend.prefix.join("\u{0}"))
}

/// Forgets the builders read for `backend`, after Quayside makes, removes or chooses one.
pub fn forget_builders(backend: &Backend) {
    use crate::locks::LockExt;
    let key = cli_key(backend);
    LISTED.lock_safe().retain(|(k, ..)| *k != key);
}

async fn cached_builders(backend: &Backend) -> Option<Vec<Builder>> {
    use crate::locks::LockExt;
    let key = cli_key(backend);
    if let Some((.., list)) = LISTED.lock_safe().iter().find(|(k, at, _)| *k == key && at.elapsed() < LISTED_TTL) {
        return Some(list.clone());
    }
    let list = backend.builders().await.ok()?;
    let mut cache = LISTED.lock_safe();
    cache.retain(|(k, ..)| *k != key);
    cache.push((key, std::time::Instant::now(), list.clone()));
    Some(list)
}

/// Whether a builder loads what it builds into the engine by itself: the `docker` driver does,
/// and so does any builder made with `default-load=true`.
fn loads_by_itself(b: &Builder) -> bool {
    is_context_builder(b.driver.as_deref()) || b.details.iter().any(|n| n.driver_opts.iter().any(|o| o.key == "default-load" && o.value == "true"))
}

/// Whether a build on Docker Engine needs `--load` to put its image in the engine: when the
/// builder it uses (`name`, or the one `docker buildx` uses) keeps what it builds in its own cache.
/// A chosen builder Quayside can't find is taken to need it.
pub async fn keeps_images(backend: &Backend, name: Option<&str>) -> bool {
    if backend.kind != EngineKind::Docker {
        return false;
    }
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let list = cached_builders(backend).await.unwrap_or_default();
    match name {
        Some(name) => list.iter().find(|b| b.name == name).is_none_or(|b| !loads_by_itself(b)),
        None => list.iter().find(|b| b.current).is_some_and(|b| !loads_by_itself(b)),
    }
}

impl Backend {
    /// A `docker` command as this engine runs it against its BuildKit daemon: inside WSL
    /// Containers' session, or as is for Docker Engine. `None` for engines without BuildKit.
    pub(crate) fn docker_args(&self, args: &[&str]) -> Option<Vec<String>> {
        let args = args.iter().map(|a| a.to_string());
        match self.kind {
            EngineKind::Wslc => Some(["system", "session", "run", "docker"].iter().map(|a| a.to_string()).chain(args).collect()),
            EngineKind::Docker => Some(args.collect()),
            EngineKind::Podman | EngineKind::Apple | EngineKind::WindowsContainers => None,
        }
    }

    pub async fn builders(&self) -> EngineResult<Vec<Builder>> {
        let args = self.docker_args(&["buildx", "ls", "--format", "json"]).ok_or_else(|| unsupported(self.kind))?;
        Ok(parse_builders(&self.run(args, QUERY_TIMEOUT).await?))
    }

    /// `docker buildx create` for a new builder, without starting it. Like every `args_*` here,
    /// for `run`, which adds the engine's prefix.
    pub fn args_create_builder(&self, spec: &NewBuilder) -> EngineResult<Vec<String>> {
        cannot_manage(self.kind)?;
        let name = checked_name(&spec.name)?;
        let mut args: Vec<String> = ["buildx", "create", "--name", &name, "--driver", spec.driver.name()].map(String::from).to_vec();
        let platforms = spec.platforms.iter().filter(|p| !p.trim().is_empty()).map(|p| checked_platform(p)).collect::<EngineResult<Vec<_>>>()?;
        if !platforms.is_empty() {
            args.extend(["--platform".into(), platforms.join(",")]);
        }
        let mut opts: Vec<String> = Vec::new();
        let mut endpoint = None;
        let given = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        match &spec.driver {
            NewDriver::DockerContainer { image } => {
                if let Some(image) = given(image) {
                    opts.push(format!("image={}", buildkit_image(&image)?));
                }
            }
            NewDriver::Remote { endpoint: text, tls } => {
                let parsed = parse_endpoint(text)?;
                if let Some(tls) = tls {
                    if !matches!(parsed, Endpoint::Tcp { .. }) {
                        return Err(EngineError::InvalidInput("TLS files are for a builder over TCP. Over SSH, SSH protects the connection.".into()));
                    }
                    opts.push(format!("cacert={}", self.engine_path(tls_file(&tls.ca_cert, "CA certificate")?)?));
                    match (given(&tls.cert), given(&tls.key)) {
                        (Some(cert), Some(key)) => {
                            opts.push(format!("cert={}", self.engine_path(tls_file(&cert, "client certificate")?)?));
                            opts.push(format!("key={}", self.engine_path(tls_file(&key, "client key")?)?));
                        }
                        (None, None) => {}
                        _ => return Err(EngineError::InvalidInput("A client certificate needs its key, and a key needs its certificate.".into())),
                    }
                    if let Some(server) = given(&tls.server_name) {
                        if !valid_host(&server) {
                            return Err(EngineError::InvalidInput(format!("“{server}” isn't a server name.")));
                        }
                        opts.push(format!("servername={server}"));
                    }
                }
                endpoint = Some(parsed.url());
            }
            NewDriver::Kubernetes { namespace: ns, replicas } => {
                if let Some(ns) = given(ns) {
                    opts.push(format!("namespace={}", namespace(&ns)?));
                }
                if let Some(replicas) = replicas {
                    if !(1..=20).contains(replicas) {
                        return Err(EngineError::InvalidInput("Choose from 1 to 20 replicas.".into()));
                    }
                    opts.push(format!("replicas={replicas}"));
                }
            }
        }
        if spec.load {
            opts.push("default-load=true".into());
        }
        for opt in opts {
            args.extend(["--driver-opt".into(), opt]);
        }
        args.extend(endpoint);
        Ok(args)
    }

    /// `docker buildx <verb> <name>` for a builder Quayside can manage here.
    fn args_for_builder(&self, verb: &[&str], name: &str) -> EngineResult<Vec<String>> {
        cannot_manage(self.kind)?;
        let name = checked_name(name)?;
        Ok(["buildx"].iter().chain(verb).map(|s| s.to_string()).chain([name]).collect())
    }

    /// Removes a builder, with its BuildKit container and the cache in it.
    pub fn args_remove_builder(&self, name: &str) -> EngineResult<Vec<String>> {
        self.args_for_builder(&["rm"], name)
    }

    /// Makes `name` the builder `docker buildx build` and `docker build` use.
    pub fn args_use_builder(&self, name: &str) -> EngineResult<Vec<String>> {
        self.args_for_builder(&["use"], name)
    }

    /// Stops a builder's BuildKit, keeping its cache for when it starts again.
    pub fn args_stop_builder(&self, name: &str) -> EngineResult<Vec<String>> {
        self.args_for_builder(&["stop"], name)
    }

    /// Starts a builder's BuildKit and waits until it answers.
    pub fn args_start_builder(&self, name: &str) -> EngineResult<Vec<String>> {
        self.args_for_builder(&["inspect", "--bootstrap"], name)
    }

    /// `ssh` as BuildKit's SSH helper runs it, but in batch mode, so it fails rather than asks for
    /// a password or to trust a host key. It runs where the engine's CLI runs (inside the WSL distro
    /// for Docker Engine there) and asks the host for buildctl's version, which the helper needs.
    pub fn ssh_check(&self, endpoint: &Endpoint) -> EngineResult<(PathBuf, Vec<String>)> {
        let Endpoint::Ssh { user, host, port, socket } = endpoint else {
            return Err(EngineError::InvalidInput("That builder isn't reached over SSH.".into()));
        };
        let mut args: Vec<String> = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=10"].map(String::from).to_vec();
        if let Some(port) = port {
            args.extend(["-p".into(), port.to_string()]);
        }
        if let Some(user) = user {
            args.extend(["-l".into(), user.clone()]);
        }
        args.extend(["--".into(), host.trim_start_matches('[').trim_end_matches(']').to_string(), "buildctl".into()]);
        if let Some(socket) = socket {
            args.extend(["--addr".into(), format!("unix://{socket}")]);
        }
        args.push("--version".into());
        match super::wsl::distro_of(&self.prefix) {
            Some(distro) => Ok((self.exe.clone(), ["-d", distro, "--exec", "ssh"].iter().map(|s| s.to_string()).chain(args).collect())),
            None => {
                let ssh = super::cli::find_executable("ssh", &[r"C:\Windows\System32\OpenSSH\ssh.exe"]).ok_or_else(|| {
                    EngineError::InvalidInput("Quayside can't find ssh on this PC. Install OpenSSH's client to reach a builder over SSH.".into())
                })?;
                Ok((ssh, args))
            }
        }
    }

    pub(crate) fn args_prune_build_cache(&self, all: bool) -> EngineResult<Vec<String>> {
        let args: &[&str] = if all { &["builder", "prune", "--all", "--force"] } else { &["builder", "prune", "--force"] };
        self.docker_args(args).ok_or_else(|| unsupported(self.kind))
    }

    /// The build cache row of `system df`, for WSL Containers, whose own CLI doesn't report it.
    pub(crate) async fn session_build_cache(&self) -> Option<UsageCategory> {
        let args = self.docker_args(&["system", "df", "--format", "{{json .}}"])?;
        let out = self.run(args, QUERY_TIMEOUT).await.ok()?;
        parse_system_df(&out).into_iter().find(|c| c.kind == UsageKind::BuildCache)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_docker_engine_29_builders() {
        // Docker Engine 29.10.2 with Buildx 0.39.1 in a WSL distro, trimmed of its GC policy and labels.
        let out = r#"{"Current":true,"Driver":"docker","Dynamic":false,"LastActivity":"2026-12-20T19:02:56Z","Name":"default","Nodes":[{"Endpoint":"default","GCPolicy":[{"all":false,"filter":null,"keepDuration":0}],"IDs":["hcw0jh1m3gzbipz1x45fujc50"],"Labels":{"org.mobyproject.buildkit.worker.executor":"containerd"},"Name":"default","Platforms":["linux/amd64","linux/amd64/v2","linux/amd64/v3"],"Status":"running","Version":"v0.35.2"}]}
{"Current":false,"Driver":"docker-container","Dynamic":false,"LastActivity":"2026-12-21T08:00:00Z","Name":"multi","Nodes":[{"Endpoint":"unix:///var/run/docker.sock","Name":"multi0","Platforms":["linux/amd64","linux/arm64"],"Status":"inactive"},{"Endpoint":"ssh://pi","Name":"multi1","Platforms":["linux/arm64","linux/arm/v7"],"Status":"running","Version":"v0.20.1"}]}"#;
        let b = parse_builders(out);
        assert_eq!(
            b[0],
            Builder {
                name: "default".into(),
                driver: Some("docker".into()),
                current: true,
                status: "running".into(),
                buildkit: Some("v0.35.2".into()),
                platforms: vec!["linux/amd64".into(), "linux/amd64/v2".into(), "linux/amd64/v3".into()],
                nodes: 1,
                error: None,
                last_activity: Some("2026-12-20T19:02:56Z".into()),
                details: vec![BuilderNode {
                    name: "default".into(),
                    endpoint: Some("default".into()),
                    status: "running".into(),
                    buildkit: Some("v0.35.2".into()),
                    platforms: vec!["linux/amd64".into(), "linux/amd64/v2".into(), "linux/amd64/v3".into()],
                    driver_opts: vec![],
                    flags: vec![],
                    labels: vec![Setting { key: "executor".into(), value: "containerd".into() }],
                    gc: vec![GcRule::default()],
                    error: None,
                }],
            }
        );
        assert_eq!((b[1].status.as_str(), b[1].nodes, b[1].current), ("inactive", 2, false));
        assert_eq!(b[1].platforms, ["linux/amd64", "linux/arm64", "linux/arm/v7"], "platforms of every node, once each");
    }

    #[test]
    fn reads_wsl_containers_session_builders() {
        // WSL Containers 3.1.0's session (Docker CLI 25.0.7): no Current, and the builder twice.
        let row = r#"{"Name":"default","Driver":"docker","LastActivity":"2026-12-21T00:48:41Z","Dynamic":false,"Nodes":[{"Name":"default","Endpoint":"default","Status":"running","Version":"v0.12.5","IDs":["969c669b-8e2c-4214-8f85-8feb2eeaf19b"],"Platforms":["linux/amd64","linux/amd64/v2","linux/amd64/v3","linux/386"],"Labels":{"org.mobyproject.buildkit.worker.moby.host-gateway-ip":"172.17.0.1"}}]}"#;
        let b = parse_builders(&format!("{row}\n{row}\n"));
        assert_eq!(b.len(), 1);
        assert!(b[0].current, "the only builder is the one builds use");
        assert_eq!((b[0].buildkit.as_deref(), b[0].platforms.len()), (Some("v0.12.5"), 4));
    }

    #[test]
    fn a_builder_docker_cant_reach_says_why() {
        // Docker Desktop's contexts while it isn't running.
        let out = r#"{"Current":false,"Driver":"","Dynamic":false,"Err":"failed to connect to the docker API at npipe:////./pipe/docker_engine; check if the path is correct and if the daemon is running: open //./pipe/docker_engine: The system cannot find the file specified.","LastActivity":"0001-01-01T00:00:00Z","Name":"default","Nodes":[{"Endpoint":"","Name":""}]}
{"Current":true,"Driver":"","Dynamic":false,"Err":"failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine","LastActivity":"2026-12-10T16:39:16Z","Name":"desktop-linux","Nodes":[{"Endpoint":"","Name":""}]}"#;
        let b = parse_builders(out);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].status.as_str(), b[0].driver.as_deref(), b[0].nodes), ("error", None, 0));
        assert!(b[1].current && b[1].error.as_deref().is_some_and(|e| e.contains("dockerDesktopLinuxEngine")));
        assert!(parse_builders("").is_empty());
    }

    #[test]
    fn buildkit_commands_go_where_the_engine_runs_them() {
        let backend = |kind, prefix: &[&str]| Backend { kind, exe: "x".into(), prefix: prefix.iter().map(|s| s.to_string()).collect() };
        let wslc = backend(EngineKind::Wslc, &[]);
        assert_eq!(wslc.args_prune_build_cache(false).unwrap(), ["system", "session", "run", "docker", "builder", "prune", "--force"]);
        let docker = backend(EngineKind::Docker, &["-d", "Ubuntu", "--exec", "docker"]);
        assert_eq!(docker.argv(docker.args_prune_build_cache(true).unwrap()), ["-d", "Ubuntu", "--exec", "docker", "builder", "prune", "--all", "--force"]);
        assert!(matches!(backend(EngineKind::Podman, &[]).args_prune_build_cache(false), Err(EngineError::Unsupported(r)) if r.contains("Buildah")));
        assert!(!clears_cache(EngineKind::Apple));
    }

    #[test]
    fn reads_a_docker_container_builder_in_detail() {
        // Docker Desktop 29.10.2, Buildx 0.39.0: made with --platform linux/amd64,linux/arm64 and
        // --driver-opt default-load=true, after `docker buildx inspect --bootstrap`.
        let running = r#"{"Current":false,"Driver":"docker-container","Dynamic":false,"LastActivity":"2026-12-28T13:38:08Z","Name":"quayside-live-probe","Nodes":[{"DriverOpts":{"default-load":"true","image":"moby/buildkit:buildx-stable-1"},"Endpoint":"desktop-linux","Flags":["--allow-insecure-entitlement=network.host"],"GCPolicy":[{"all":false,"filter":["type==source.local","type==exec.cachemount","type==source.git.checkout"],"keepDuration":172800000000000,"maxUsedSpace":512000000,"minFreeSpace":0,"reservedSpace":0},{"all":true,"filter":null,"keepDuration":0,"maxUsedSpace":100000000000,"minFreeSpace":202000000000,"reservedSpace":10000000000}],"IDs":["veib46ubyqf5labqlfie6cb0s"],"Labels":{"org.mobyproject.buildkit.worker.executor":"oci","org.mobyproject.buildkit.worker.snapshotter":"overlayfs"},"Name":"quayside-live-probe0","Platforms":["linux/amd64","linux/arm64","linux/riscv64"],"Status":"running","Version":"v0.35.2"}]}"#;
        let b = &parse_builders(running)[0];
        assert_eq!((b.driver.as_deref(), b.status.as_str(), b.buildkit.as_deref()), (Some("docker-container"), "running", Some("v0.35.2")));
        let node = &b.details[0];
        assert_eq!(node.endpoint.as_deref(), Some("desktop-linux"));
        assert_eq!(
            node.driver_opts.iter().map(|s| (s.key.as_str(), s.value.as_str())).collect::<Vec<_>>(),
            [("default-load", "true"), ("image", "moby/buildkit:buildx-stable-1")]
        );
        assert_eq!(node.flags, ["--allow-insecure-entitlement=network.host"]);
        assert_eq!(node.labels.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["executor", "snapshotter"], "without BuildKit's label prefix");
        assert_eq!(
            node.gc[0],
            GcRule {
                all: false,
                filters: vec!["type==source.local".into(), "type==exec.cachemount".into(), "type==source.git.checkout".into()],
                keep_seconds: Some(48 * 3600),
                max_used_bytes: Some(512_000_000),
                reserved_bytes: None,
                min_free_bytes: None
            }
        );
        assert_eq!((node.gc[1].all, node.gc[1].reserved_bytes, node.gc[1].min_free_bytes), (true, Some(10_000_000_000), Some(202_000_000_000)));
        // Stopped, and a remote builder that never answered (Buildx before 0.17 wrote keepBytes).
        let stopped = r#"{"Current":false,"Driver":"remote","Dynamic":false,"LastActivity":"0001-01-01T00:00:00Z","Name":"far","Nodes":[{"Endpoint":"tcp://10.0.0.5:1234","Name":"far0","Status":"inactive","GCPolicy":[{"all":false,"keepBytes":2000000}]}]}"#;
        let far = &parse_builders(stopped)[0];
        assert_eq!((far.status.as_str(), far.last_activity.as_deref(), far.details[0].endpoint.as_deref()), ("inactive", None, Some("tcp://10.0.0.5:1234")));
        assert_eq!(far.details[0].gc[0].reserved_bytes, Some(2_000_000));
    }

    #[test]
    fn reads_endpoints_for_remote_builders() {
        assert_eq!(parse_endpoint("tcp://buildkit.example.com:1234").unwrap(), Endpoint::Tcp { host: "buildkit.example.com".into(), port: 1234 });
        assert_eq!(parse_endpoint(" tcp://127.0.0.1:41234/ ").unwrap().url(), "tcp://127.0.0.1:41234");
        assert_eq!(parse_endpoint("tcp://[::1]:1234").unwrap(), Endpoint::Tcp { host: "[::1]".into(), port: 1234 });
        assert_eq!(
            parse_endpoint("ssh://builder@pi.local:2222/run/buildkit/buildkitd.sock").unwrap(),
            Endpoint::Ssh { user: Some("builder".into()), host: "pi.local".into(), port: Some(2222), socket: Some("/run/buildkit/buildkitd.sock".into()) }
        );
        assert_eq!(parse_endpoint("ssh://pi").unwrap(), Endpoint::Ssh { user: None, host: "pi".into(), port: None, socket: None });
        assert_eq!(parse_endpoint("ssh://me@pi:22").unwrap().url(), "ssh://me@pi:22");
        for bad in [
            "tcp://buildkit",
            "tcp://buildkit:0",
            "tcp://buildkit:99999",
            "tcp://-oProxyCommand=x:1",
            "tcp://bad host:1",
            "ssh://-oProxyCommand=calc@host",
            "ssh://@host",
            "ssh://me@-host",
            "ssh://me@host/run/$(x).sock",
            "unix:///run/buildkit.sock",
            "http://buildkit:1234",
            "",
        ] {
            assert!(parse_endpoint(bad).is_err(), "{bad}");
        }
    }

    fn docker() -> Backend {
        Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() }
    }

    fn new_builder(driver: NewDriver) -> NewBuilder {
        NewBuilder { name: "multiarch".into(), driver, platforms: vec![], load: true, make_default: false }
    }

    #[test]
    fn makes_builders_for_each_driver() {
        let container = NewBuilder {
            platforms: vec!["linux/amd64".into(), "linux/arm64".into()],
            ..new_builder(NewDriver::DockerContainer { image: Some("moby/buildkit:v0.35.2".into()) })
        };
        assert_eq!(
            docker().args_create_builder(&container).unwrap(),
            [
                "buildx",
                "create",
                "--name",
                "multiarch",
                "--driver",
                "docker-container",
                "--platform",
                "linux/amd64,linux/arm64",
                "--driver-opt",
                "image=moby/buildkit:v0.35.2",
                "--driver-opt",
                "default-load=true"
            ]
        );
        let remote = new_builder(NewDriver::Remote { endpoint: "tcp://10.0.0.5:1234".into(), tls: None });
        assert_eq!(docker().args_create_builder(&remote).unwrap().last().map(String::as_str), Some("tcp://10.0.0.5:1234"));
        let ssh = new_builder(NewDriver::Remote { endpoint: "ssh://me@pi".into(), tls: None });
        assert_eq!(docker().args_create_builder(&ssh).unwrap().last().map(String::as_str), Some("ssh://me@pi"));
        let kube = NewBuilder { load: false, ..new_builder(NewDriver::Kubernetes { namespace: Some("buildkit".into()), replicas: Some(2) }) };
        let args = docker().args_create_builder(&kube).unwrap();
        assert_eq!(args[4..], ["--driver", "kubernetes", "--driver-opt", "namespace=buildkit", "--driver-opt", "replicas=2"]);

        let bad: Vec<NewBuilder> = vec![
            NewBuilder { name: "-x".into(), ..container.clone() },
            NewBuilder { name: "two words".into(), ..container.clone() },
            NewBuilder { platforms: vec!["linux/arm64 --push".into()], ..container.clone() },
            new_builder(NewDriver::DockerContainer { image: Some("moby/buildkit latest".into()) }),
            new_builder(NewDriver::Remote { endpoint: "buildkit:1234".into(), tls: None }),
            new_builder(NewDriver::Kubernetes { namespace: Some("Build_Kit".into()), replicas: None }),
            new_builder(NewDriver::Kubernetes { namespace: None, replicas: Some(0) }),
            new_builder(NewDriver::Remote { endpoint: "ssh://me@pi".into(), tls: Some(RemoteTls { ca_cert: "C:\\ca.pem".into(), ..Default::default() }) }),
        ];
        for spec in bad {
            assert!(docker().args_create_builder(&spec).is_err(), "{spec:?}");
        }
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert!(matches!(wslc.args_create_builder(&container), Err(EngineError::Unsupported(r)) if r.contains("wslc build")));
        assert!(matches!(wslc.args_remove_builder("multiarch"), Err(EngineError::Unsupported(_))));
    }

    #[test]
    fn remote_builders_over_tcp_take_tls_files() {
        let dir = std::env::temp_dir().join(format!("quayside-builder-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["ca.pem", "cert.pem", "key.pem"] {
            std::fs::write(dir.join(f), "-----BEGIN CERTIFICATE-----").unwrap();
        }
        let path = |f: &str| dir.join(f).display().to_string();
        let tls = |cert: Option<String>, key: Option<String>| RemoteTls { ca_cert: path("ca.pem"), cert, key, server_name: Some("buildkit.internal".into()) };
        let spec = |tls| new_builder(NewDriver::Remote { endpoint: "tcp://10.0.0.5:1234".into(), tls: Some(tls) });
        let args = docker().args_create_builder(&spec(tls(Some(path("cert.pem")), Some(path("key.pem"))))).unwrap();
        let opts: Vec<&str> = args.windows(2).filter(|w| w[0] == "--driver-opt").map(|w| w[1].as_str()).collect();
        assert_eq!(
            opts,
            [
                format!("cacert={}", path("ca.pem")).as_str(),
                &format!("cert={}", path("cert.pem")),
                &format!("key={}", path("key.pem")),
                "servername=buildkit.internal",
                "default-load=true"
            ]
        );
        assert!(docker().args_create_builder(&spec(tls(Some(path("cert.pem")), None))).is_err(), "a certificate needs its key");
        assert!(docker().args_create_builder(&spec(RemoteTls { ca_cert: path("missing.pem"), ..Default::default() })).is_err());
        assert!(docker().args_create_builder(&spec(RemoteTls { ca_cert: "ca.pem".into(), ..Default::default() })).is_err(), "relative paths aren't taken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builder_commands_name_their_builder() {
        assert_eq!(docker().args_use_builder("multiarch").unwrap(), ["buildx", "use", "multiarch"]);
        assert_eq!(docker().args_remove_builder("multiarch").unwrap(), ["buildx", "rm", "multiarch"]);
        assert_eq!(docker().args_stop_builder("multiarch").unwrap(), ["buildx", "stop", "multiarch"]);
        assert_eq!(docker().args_start_builder("multiarch").unwrap(), ["buildx", "inspect", "--bootstrap", "multiarch"]);
        assert!(docker().args_remove_builder("--all-inactive").is_err());
        assert!(checked_name("quayside-live-1.b_2").is_ok() && checked_name(&"x".repeat(64)).is_err() && checked_name("_x").is_err());
        assert!(is_context_builder(Some("docker")) && !is_context_builder(Some("docker-container")));
    }

    #[test]
    fn ssh_checks_never_ask() {
        let endpoint = parse_endpoint("ssh://builder@pi.local:2222/run/buildkit/buildkitd.sock").unwrap();
        let in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: ["-d", "Ubuntu", "--exec", "docker"].map(String::from).to_vec() };
        let (exe, args) = in_wsl.ssh_check(&endpoint).unwrap();
        assert_eq!(exe, PathBuf::from("wsl.exe"));
        assert_eq!(
            args,
            [
                "-d",
                "Ubuntu",
                "--exec",
                "ssh",
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "ConnectTimeout=10",
                "-p",
                "2222",
                "-l",
                "builder",
                "--",
                "pi.local",
                "buildctl",
                "--addr",
                "unix:///run/buildkit/buildkitd.sock",
                "--version"
            ]
        );
        assert!(in_wsl.ssh_check(&parse_endpoint("tcp://pi:1234").unwrap()).is_err());
        let pi = parse_endpoint("ssh://me@pi").unwrap();
        assert!(explain_ssh("Host key verification failed.", &pi).contains("ssh me@pi"));
        assert!(explain_ssh("me@pi: Permission denied (publickey,password).", &pi).contains("ssh-copy-id me@pi"));
        assert!(explain_ssh("ssh: Could not resolve hostname pi: Name or service not known", &pi).starts_with("There's no host called pi"));
        assert!(explain_ssh("ssh: connect to host pi port 22: Connection refused", &pi).starts_with("Nothing answered SSH at pi"));
        assert!(explain_ssh("bash: line 1: buildctl: command not found", &pi).contains("no buildctl"));
        assert!(explain_failure("context deadline exceeded", Some("tcp://127.0.0.1:1")).starts_with("Nothing answered at tcp://127.0.0.1:1"));
        assert_eq!(explain_failure("something else", None), "something else");
    }
}
