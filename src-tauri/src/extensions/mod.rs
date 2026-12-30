//! Docker Desktop extensions (the Extensions SDK), on every engine. An extension is an image with
//! labels and a `/metadata.json` naming its UI, its backend (`vm`) and binaries for this PC (`host`).
//!
//! - Installing pulls the image, copies those files out of a created (never started) container,
//!   and shows what the extension gets before anything is kept.
//! - The backend runs with the docker CLI and Compose against Quayside's own Docker API, so
//!   `/var/run/docker.sock` mounts and published ports work as they do on Docker Desktop, WSL
//!   Containers included. A bridge container shares its `/run/guest-services` volume, and
//!   `ddClient.extension.vm.service` calls reach the socket by `docker exec` into it, so nothing
//!   listens on this PC.
//! - The UI is served from `http://<id>.localhost:<port>`, one origin per extension, with a
//!   `window.ddClient` that only talks to Quayside through `postMessage` (see `server`).

pub mod calls;
pub mod listing;
#[cfg(all(test, windows))]
mod live;
pub mod pulls;
pub mod quayside;
pub mod server;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType,
        cli::{self, operand},
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
    streams::{Signal, stream_lines},
};

pub const BRIDGE_IMAGE: &str = "alpine/socat:1.8.1.3";
const GUEST_SERVICES: &str = "/run/guest-services";
const VOLUME: &str = "quayside_guest_services";

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

// ───────────── What an extension is ─────────────

/// `/metadata.json`, as the Extensions SDK defines it.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Metadata {
    pub icon: Option<String>,
    pub vm: Option<Vm>,
    pub ui: Option<BTreeMap<String, UiTab>>,
    pub host: Option<Host>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Vm {
    pub image: Option<String>,
    pub composefile: Option<String>,
    pub exposes: Option<Exposes>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Exposes {
    pub socket: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct UiTab {
    pub title: Option<String>,
    pub root: Option<String>,
    pub src: Option<String>,
    pub backend: Option<Exposes>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Host {
    /// One entry per binary, each listing its file for darwin, linux and windows.
    pub binaries: Vec<BTreeMap<String, Vec<BinaryPath>>>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct BinaryPath {
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Ui {
    pub title: String,
    /// A page Quayside serves from the extension's files (`index.html`), or an address the
    /// backend serves itself (`http://localhost:49000`).
    pub src: String,
    pub external: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackendSpec {
    /// The compose file in the extension's folder (written for `vm.image`).
    pub compose: String,
    pub services: Vec<String>,
    /// The socket under `/run/guest-services` the UI calls through `ddClient.extension.vm.service`.
    pub socket: Option<String>,
    /// The port on 127.0.0.1 an older bridge published. Kept so extension files from before 0.6
    /// still read; the first backend call restarts such a backend without it.
    pub bridge_port: Option<u16>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    /// From the image's repository: `docker-disk-usage-extension`.
    pub id: String,
    pub image: String,
    pub title: String,
    pub description: Option<String>,
    pub vendor: Option<String>,
    pub publisher_url: Option<String>,
    /// The SDK version it asks for, like `>= 0.3.0`.
    pub api_version: Option<String>,
    /// The icon's file in the extension's folder.
    pub icon: Option<String>,
    pub ui: Option<Ui>,
    pub backend: Option<BackendSpec>,
    pub host_binaries: Vec<String>,
    pub installed_ms: u64,
}

/// What an extension would be allowed to do, shown before it's installed.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    pub images: Vec<String>,
    pub docker_socket: bool,
    pub privileged: bool,
    pub ports: Vec<String>,
    /// What else reaches the engine's host: host namespaces, added capabilities, devices, security
    /// options and folders mounted from the host, each shown in the confirmation.
    pub host_access: Vec<String>,
    pub host_binaries: Vec<String>,
    /// The docker CLI and Compose have to be downloaded first.
    pub needs_docker_cli: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    pub extension: Extension,
    pub permissions: Permissions,
    /// The image of the copy it would replace.
    pub replaces: Option<String>,
}

/// `docker.io/docker/disk-usage-extension:0.2.9` → `docker-disk-usage-extension`, a host name label.
pub fn id_for(image: &str) -> String {
    let repo = image.split('@').next().unwrap_or(image);
    let repo = match repo.rsplit_once(':') {
        Some((r, tag)) if !tag.contains('/') => r,
        _ => repo,
    };
    let repo = repo.strip_prefix("docker.io/").unwrap_or(repo);
    let mut id: String = repo.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id = id.trim_matches('-');
    id.chars().take(60).collect::<String>().trim_end_matches('-').to_string()
}

/// The image with a tag, as `pull` names it.
pub fn with_tag(image: &str) -> String {
    let last = image.rsplit('/').next().unwrap_or(image);
    if image.contains('@') || last.contains(':') { image.to_string() } else { format!("{image}:latest") }
}

fn label(labels: &Value, key: &str) -> Option<String> {
    labels.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Text from the HTML some labels hold, for showing as text.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The HTML entities extension labels use, as text.
pub fn decode(text: &str) -> String {
    text.replace("&nbsp;", " ").replace("&amp;", "&").replace("&rsquo;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

/// The extension a set of labels and a metadata.json describe, before its files are known.
pub fn describe(image: &str, labels: &Value, meta: &Metadata) -> Extension {
    let tab = meta.ui.as_ref().and_then(|ui| ui.get("dashboard-tab").or_else(|| ui.values().next()));
    let ui = tab.and_then(|t| {
        let src = t.src.clone()?;
        let external = src.starts_with("http://") || src.starts_with("https://");
        Some(Ui { title: t.title.clone().unwrap_or_default(), src, external })
    });
    let title = label(labels, "org.opencontainers.image.title").or_else(|| ui.as_ref().map(|u| u.title.clone()).filter(|t| !t.is_empty())).unwrap_or_else(|| id_for(image));
    Extension {
        id: id_for(image),
        image: with_tag(image),
        title,
        description: label(labels, "org.opencontainers.image.description").or_else(|| label(labels, "com.docker.extension.detailed-description").map(|d| plain(&d))),
        vendor: label(labels, "org.opencontainers.image.vendor"),
        publisher_url: label(labels, "com.docker.extension.publisher-url"),
        api_version: label(labels, "com.docker.desktop.extension.api.version"),
        icon: None,
        ui,
        backend: None,
        host_binaries: Vec::new(),
        installed_ms: crate::engine::build::now_ms(),
    }
}

/// A compose file's text as Compose reads it: `${VAR:-default}` becomes its default (or
/// alternative), `$DESKTOP_PLUGIN_IMAGE` the image, and other variables nothing, so values
/// hidden behind a variable are seen too.
fn interpolate(compose: &str, image: &str) -> String {
    let mut out = String::with_capacity(compose.len());
    let mut rest = compose;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(tail) = after.strip_prefix('$') {
            out.push_str("$$");
            rest = tail;
        } else if let Some(inner) = after.strip_prefix('{')
            && let Some(end) = inner.find('}')
        {
            let body = &inner[..end];
            let name_len = body.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(body.len());
            let (name, op) = body.split_at(name_len);
            let value = if name == "DESKTOP_PLUGIN_IMAGE" && !op.contains('+') {
                image.to_string()
            } else {
                match op.find(['-', '+', '?']) {
                    Some(i) if op[..i].is_empty() || &op[..i] == ":" => op[i + 1..].to_string(),
                    _ => String::new(),
                }
            };
            out.push_str(&value);
            rest = &inner[end + 1..];
        } else {
            let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
            if &after[..name_len] == "DESKTOP_PLUGIN_IMAGE" {
                out.push_str(image);
            } else if name_len == 0 {
                out.push('$');
            }
            rest = &after[name_len..];
        }
    }
    out.push_str(rest);
    out
}

fn parse_compose(compose: &str, image: &str) -> EngineResult<Value> {
    let mut v = oneyaml::from_str(&interpolate(compose, image)).map_err(|e| EngineError::InvalidInput(format!("The extension's compose file isn't YAML Quayside can read: {e}")))?;
    merge_keys(&mut v);
    Ok(v)
}

/// Applies YAML's `<<: *anchor` merge keys, as Compose does, so merged-in settings are seen.
fn merge_keys(v: &mut Value) {
    match v {
        Value::Object(map) => {
            while let Some(merged) = map.remove("<<") {
                let sources = match merged {
                    Value::Array(items) => items,
                    one => vec![one],
                };
                for source in sources {
                    if let Value::Object(source) = source {
                        for (k, val) in source {
                            map.entry(k).or_insert(val);
                        }
                    }
                }
            }
            map.values_mut().for_each(merge_keys);
        }
        Value::Array(items) => items.iter_mut().for_each(merge_keys),
        _ => {}
    }
}

/// Compose's booleans, which may also be written as strings.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "t" | "1" | "yes" | "y" | "on"),
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        _ => false,
    }
}

fn is_docker_socket(source: &str) -> bool {
    matches!(source.trim_start_matches(['/', '\\']), "var/run/docker.sock" | "run/docker.sock" | "var/run/docker.sock.raw")
}

/// A mount's source when it's a path rather than a named volume: `/etc`, `./data`, `~/x`, `C:\x`.
fn host_path(source: &str) -> bool {
    let b = source.as_bytes();
    source.starts_with(['/', '\\', '.', '~']) || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// A `volumes:` entry's source, from `src:dst[:mode]` or the long form.
fn mount_source(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let b = s.as_bytes();
            // `C:\data:/data` starts with a drive, whose colon isn't the separator.
            let from = if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' { 2 } else { 0 };
            s[from..].find(':').map(|i| s[..from + i].to_string())
        }
        Value::Object(m) => m.get("source").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

fn entries(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| match i {
                Value::String(s) => s.clone(),
                Value::Object(m) => m.get("source").and_then(Value::as_str).map_or_else(|| i.to_string(), str::to_string),
                other => other.to_string(),
            })
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Compose directives that read files on this PC rather than the engine's, which an extension's
/// compose file has no business with.
pub fn host_side_directives(compose: &str, image: &str) -> EngineResult<Vec<String>> {
    let v = parse_compose(compose, image)?;
    let mut found = Vec::new();
    if v.get("include").is_some() {
        found.push("include".to_string());
    }
    for kind in ["secrets", "configs"] {
        for (name, s) in v.get(kind).and_then(Value::as_object).into_iter().flatten() {
            if s.get("file").is_some() {
                found.push(format!("{kind}.{name}.file"));
            }
        }
    }
    for (name, s) in v.get("services").and_then(Value::as_object).into_iter().flatten() {
        for key in ["build", "env_file", "label_file"] {
            if s.get(key).is_some() {
                found.push(format!("services.{name}.{key}"));
            }
        }
        if s.get("extends").and_then(|e| e.get("file")).is_some() {
            found.push(format!("services.{name}.extends.file"));
        }
    }
    Ok(found)
}

/// Refuses a compose file that reads files on this PC.
pub fn check_compose(compose: &str, image: &str) -> EngineResult<()> {
    let found = host_side_directives(compose, image)?;
    if found.is_empty() {
        Ok(())
    } else {
        Err(EngineError::InvalidInput(format!(
            "Quayside won't install this extension: its compose file uses {}, which read files on this PC rather than the engine's.",
            found.join(", ")
        )))
    }
}

/// Refuses a UI page Quayside would serve from outside the extension's UI folder.
pub fn check_ui(image: &str, ui: Option<&Ui>) -> EngineResult<()> {
    match ui {
        Some(ui) if !ui.external && server::file_for(&ui.src).is_none() => {
            Err(EngineError::InvalidInput(format!("{image}'s metadata.json names a UI page outside its UI folder: {}", ui.src)))
        }
        _ => Ok(()),
    }
}

/// What a backend's compose file asks for: its images, the Docker socket, privileges, ports, and
/// anything else reaching the engine's host (its namespaces, capabilities, devices and folders).
pub fn permissions(compose: &str, image: &str) -> (Vec<String>, Permissions) {
    let v = parse_compose(compose, image).unwrap_or(Value::Null);
    let mut p = Permissions::default();
    let mut services = Vec::new();
    for (name, s) in v.get("services").and_then(Value::as_object).into_iter().flatten() {
        services.push(name.clone());
        if let Some(i) = s.get("image").and_then(Value::as_str) {
            let i = i.to_string();
            if !p.images.contains(&i) {
                p.images.push(i);
            }
        }
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Object(m) => format!("{}:{}", m.get("source").and_then(Value::as_str).unwrap_or_default(), m.get("target").and_then(Value::as_str).unwrap_or_default()),
            other => other.to_string(),
        };
        for mount in s.get("volumes").and_then(Value::as_array).into_iter().flatten() {
            p.docker_socket |= text(mount).contains("docker.sock");
            if let Some(source) = mount_source(mount).filter(|s| host_path(s) && !is_docker_socket(s)) {
                p.host_access.push(format!("{name} mounts {source}"));
            }
        }
        p.privileged |= truthy(s.get("privileged"));
        for key in ["pid", "ipc", "uts", "userns_mode", "cgroup", "network_mode"] {
            if s.get(key).and_then(Value::as_str).is_some_and(|m| m.trim() == "host") {
                p.host_access.push(format!("{name} uses {key}: host"));
            }
        }
        for (key, what) in [("cap_add", "adds the capability"), ("devices", "uses the device"), ("device_cgroup_rules", "allows devices"), ("security_opt", "sets security_opt")] {
            p.host_access.extend(entries(s.get(key)).into_iter().map(|e| format!("{name} {what} {e}")));
        }
        p.ports.extend(s.get("ports").and_then(Value::as_array).into_iter().flatten().map(text));
    }
    for (name, vol) in v.get("volumes").and_then(Value::as_object).into_iter().flatten() {
        if let Some(device) = vol.pointer("/driver_opts/device").and_then(Value::as_str) {
            p.host_access.push(format!("volume {name} is the host's {device}"));
        }
    }
    (services, p)
}

/// Compose service and socket names, which Quayside writes into its override file.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The compose file for a `vm.image` backend.
pub fn image_compose() -> String {
    "services:\n  backend:\n    image: ${DESKTOP_PLUGIN_IMAGE}\n    restart: unless-stopped\n".to_string()
}

/// Docker Desktop's VM has `/var/run/docker.sock.raw`, the daemon's socket without its proxy;
/// elsewhere the daemon's socket is just `/var/run/docker.sock`.
pub fn desktop_paths(compose: &str) -> String {
    compose.replace("/var/run/docker.sock.raw", "/var/run/docker.sock")
}

/// What Quayside adds to a backend: the guest-services volume on each service, and a bridge
/// container holding that volume, which Quayside execs into to reach the socket. Nothing is
/// published on this PC. Names that could break out of their YAML are refused.
pub fn override_compose(services: &[String], socket: Option<&str>) -> EngineResult<String> {
    if let Some(bad) = services.iter().map(String::as_str).chain(socket).find(|n| !safe_name(n)) {
        return Err(EngineError::InvalidInput(format!("{bad:?} isn't a name Quayside accepts for a backend service or socket; use letters, digits, '.', '_' and '-'.")));
    }
    let mut out = String::from("services:\n");
    for s in services {
        out.push_str(&format!("  {s}:\n    volumes:\n      - {VOLUME}:{GUEST_SERVICES}\n"));
    }
    if socket.is_some() {
        out.push_str(&format!(
            "  quayside-bridge:\n    image: {BRIDGE_IMAGE}\n    restart: unless-stopped\n    entrypoint: [\"tail\", \"-f\", \"/dev/null\"]\n    network_mode: none\n    volumes:\n      - {VOLUME}:{GUEST_SERVICES}\n"
        ));
    }
    out.push_str(&format!("volumes:\n  {VOLUME}: {{}}\n"));
    Ok(out)
}

// ───────────── Where they're kept ─────────────

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("extensions")
}

pub fn dir(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join(id)
}

fn staging(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join(".staging").join(id)
}

pub fn list(data_dir: &Path) -> Vec<Extension> {
    let mut out: Vec<Extension> = std::fs::read_dir(root(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| crate::persist::load_json::<Extension>(&e.path().join("extension.json")))
        .collect();
    out.sort_by_key(|e| e.title.to_lowercase());
    out
}

pub fn get(data_dir: &Path, id: &str) -> EngineResult<Extension> {
    let id = operand(id, "extension")?;
    crate::persist::load_json(&dir(data_dir, &id).join("extension.json")).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))
}

pub fn project(id: &str) -> String {
    format!("quayside-ext-{id}")
}

// ───────────── The docker CLI they use ─────────────

/// The docker CLI with Compose, pointed at Quayside's own Docker API, and its environment.
#[derive(Clone, Debug)]
pub struct DockerCli {
    pub exe: PathBuf,
    pub env: Vec<(String, String)>,
}

impl DockerCli {
    pub fn new(app: &tauri::AppHandle, data_dir: &Path) -> EngineResult<DockerCli> {
        // The address Quayside serves on, which is the fallback while another program holds its pipe.
        let Some(address) = app.try_state::<crate::dockerapi::DockerApi>().and_then(|api| api.served()) else {
            return Err(EngineError::Unsupported(
                "Extensions reach the engine through Quayside's Docker API, which is off. Turn it on in Settings > Docker API.".into(),
            ));
        };
        Self::at(data_dir, &address)
    }

    /// The CLI against the Docker API at `address`.
    pub fn at(data_dir: &Path, address: &str) -> EngineResult<DockerCli> {
        let (exe, plugins) = crate::dockertools::cli_with_compose(data_dir)
            .ok_or_else(|| EngineError::Unsupported("Extensions use the docker CLI and Compose, which Quayside hasn't downloaded yet. Get them in Settings > Docker API.".into()))?;
        let config = root(data_dir).join("docker-config");
        std::fs::create_dir_all(&config)?;
        crate::persist::write_json(&config.join("config.json"), &serde_json::json!({ "cliPluginsExtraDirs": [plugins.display().to_string()] }))?;
        let host = crate::dockerapi::docker_host(address);
        Ok(DockerCli { exe, env: vec![("DOCKER_HOST".into(), host), ("DOCKER_CONFIG".into(), config.display().to_string())] })
    }

    pub fn command(&self, args: &[String]) -> tokio::process::Command {
        let mut cmd = cli::command(&self.exe, args);
        cmd.envs(self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd
    }

    /// Runs a command, its output into `log`, failing with its last error line.
    pub async fn stream(&self, args: Vec<String>, extra_env: &[(&str, &str)], token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        let mut cmd = self.command(&args);
        cmd.envs(extra_env.iter().copied());
        let mut child = cmd.spawn()?;
        cli::contain(&child);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(bool, String)>();
        if let Some(out) = child.stdout.take() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut lines = crate::streams::LossyLines::new(tokio::io::BufReader::new(out));
                while let Ok(Some(line)) = lines.next_line().await {
                    let _ = tx.send((false, line));
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut lines = crate::streams::LossyLines::new(tokio::io::BufReader::new(err));
                while let Ok(Some(line)) = lines.next_line().await {
                    let _ = tx.send((true, line));
                }
            });
        }
        drop(tx);
        let mut last = String::new();
        loop {
            tokio::select! {
                next = rx.recv() => match next {
                    Some((is_err, line)) => {
                        let line = crate::engine::parse::strip_ansi(&line).trim_end().to_string();
                        if line.is_empty() {
                            continue;
                        }
                        if is_err {
                            last = line.clone();
                        }
                        log(line);
                    }
                    None => break,
                },
                () = token.cancelled() => {
                    let _ = child.start_kill();
                    return Err(EngineError::Cancelled);
                }
            }
        }
        let status = child.wait().await?;
        if status.success() {
            Ok(())
        } else {
            Err(EngineError::Command { message: if last.is_empty() { format!("docker {} failed.", args.first().cloned().unwrap_or_default()) } else { last }, detail: None })
        }
    }
}

// ───────────── Installing ─────────────

async fn pull(backend: &Backend, image: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    log(format!("Pulling {image}…"));
    let mut last = String::new();
    let result = stream_lines(&backend.exe, &backend.args_pull(image)?, token.clone(), |signal| {
        if let Signal::Line { text, stderr } = signal {
            let text = crate::engine::parse::strip_ansi(&text).trim().to_string();
            if stderr && !text.is_empty() {
                last = text;
            }
        }
    })
    .await;
    result.map_err(|e| match e {
        EngineError::Command { message, .. } if !last.is_empty() => EngineError::Command { message: last.clone(), detail: Some(message) },
        other => other,
    })
}

/// A file or folder from the image, copied out of `container` to `to`.
async fn take(backend: &Backend, container: &str, from: &str, to: &Path, is_dir: bool) -> EngineResult<()> {
    let from = if from.starts_with('/') { from.to_string() } else { format!("/{from}") };
    if is_dir {
        // `cp <c>:/ui <dir>/` puts the folder inside <dir>, so it lands beside its place and is renamed.
        let parent = to.parent().ok_or_else(|| EngineError::Io("No folder to copy into.".into()))?;
        std::fs::create_dir_all(parent)?;
        backend.copy_from(container, &from, &parent.display().to_string(), true).await?;
        let name = from.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        let landed = parent.join(name);
        if landed != to {
            std::fs::rename(&landed, to)?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        backend.copy_from(container, &from, &to.display().to_string(), false).await
    }
}

/// Removes the container files were copied out of, with the anonymous volumes its image's
/// `VOLUME`s made, which a plain remove leaves behind.
async fn discard_container(backend: &Backend, container: &str) {
    let rm = if backend.kind == EngineKind::Wslc { "remove" } else { "rm" };
    let _ = backend.run(vec![rm.into(), "-f".into(), "-v".into(), container.to_string()], ACTION_TIMEOUT).await;
}

/// Pulls the extension and copies its files into a staging folder, then says what it would get.
pub async fn prepare(backend: &Backend, data_dir: &Path, image: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<Prepared> {
    let image = with_tag(&operand(image.trim(), "image")?);
    let id = id_for(&image);
    if id.is_empty() {
        return Err(EngineError::InvalidInput("That isn't an image name.".into()));
    }
    pull(backend, &image, token, log).await?;
    let info = backend.inspect(ObjectType::Image, &image).await?;
    let labels = info.pointer("/Config/Labels").cloned().unwrap_or(Value::Null);
    if label(&labels, "com.docker.desktop.extension.api.version").is_none() {
        return Err(EngineError::InvalidInput(format!("{image} isn't a Docker extension: it has no com.docker.desktop.extension.api.version label.")));
    }
    let stage = staging(data_dir, &id);
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let container = format!("quayside-ext-extract-{id}");
    discard_container(backend, &container).await;
    backend.run(vec!["create".into(), "--name".into(), container.clone(), "--entrypoint".into(), "/quayside-none".into(), image.clone()], ACTION_TIMEOUT).await?;
    let result = async {
        log("Reading metadata.json…".into());
        take(backend, &container, "/metadata.json", &stage.join("metadata.json"), false).await?;
        let meta: Metadata =
            serde_json::from_str(&std::fs::read_to_string(stage.join("metadata.json"))?).map_err(|e| EngineError::InvalidInput(format!("{image}'s metadata.json isn't valid: {e}")))?;
        let mut ext = describe(&image, &labels, &meta);
        check_ui(&image, ext.ui.as_ref())?;
        let mut permissions = Permissions::default();
        if let Some(icon) = meta.icon.as_deref().filter(|i| !i.contains("..")) {
            let name = format!("icon{}", Path::new(icon).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
            if take(backend, &container, icon, &stage.join(&name), false).await.is_ok() {
                ext.icon = Some(name);
            }
        }
        let tab = meta.ui.as_ref().and_then(|ui| ui.get("dashboard-tab").or_else(|| ui.values().next()));
        if let (Some(ui), Some(root)) = (&ext.ui, tab.and_then(|t| t.root.clone()))
            && !ui.external
            && !root.contains("..")
        {
            log("Copying its UI…".into());
            take(backend, &container, &root, &stage.join("ui"), true).await?;
        }
        if let Some(vm) = &meta.vm {
            let compose = match vm.composefile.as_deref().filter(|f| !f.contains("..")) {
                Some(file) => {
                    take(backend, &container, file, &stage.join("vm").join("compose.yaml"), false).await?;
                    let text = desktop_paths(&std::fs::read_to_string(stage.join("vm").join("compose.yaml"))?);
                    std::fs::write(stage.join("vm").join("compose.yaml"), &text)?;
                    text
                }
                None => {
                    std::fs::create_dir_all(stage.join("vm"))?;
                    std::fs::write(stage.join("vm").join("compose.yaml"), image_compose())?;
                    image_compose()
                }
            };
            check_compose(&compose, &image)?;
            let (services, p) = self::permissions(&compose, &image);
            permissions = p;
            let socket = vm.exposes.as_ref().and_then(|e| e.socket.clone()).or_else(|| tab.and_then(|t| t.backend.as_ref()).and_then(|b| b.socket.clone()));
            override_compose(&services, socket.as_deref())?;
            if socket.is_some() {
                permissions.images.push(BRIDGE_IMAGE.into());
            }
            ext.backend = Some(BackendSpec { compose: "vm/compose.yaml".into(), services, socket, bridge_port: None });
        }
        if let Some(host) = &meta.host {
            for binary in &host.binaries {
                for path in binary.get("windows").into_iter().flatten().map(|b| b.path.clone()).filter(|p| !p.contains("..")) {
                    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if name.is_empty() {
                        continue;
                    }
                    take(backend, &container, &path, &stage.join("host").join(&name), false).await?;
                    ext.host_binaries.push(name);
                }
            }
        }
        permissions.host_binaries = ext.host_binaries.clone();
        Ok::<_, EngineError>((ext, permissions))
    }
    .await;
    discard_container(backend, &container).await;
    let (ext, mut permissions) = result.inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&stage);
    })?;
    permissions.needs_docker_cli = ext.backend.is_some() && crate::dockertools::cli_with_compose(data_dir).is_none();
    crate::persist::write_json(&stage.join("extension.json"), &ext)?;
    let replaces = get(data_dir, &id).ok().map(|e| e.image);
    log(format!("{} is ready to install", ext.title));
    Ok(Prepared { extension: ext, permissions, replaces })
}

fn compose_args(data_dir: &Path, ext: &Extension, spec: &BackendSpec) -> Vec<String> {
    let folder = dir(data_dir, &ext.id);
    let mut args = vec!["compose".into(), "-p".into(), project(&ext.id), "-f".into(), folder.join(&spec.compose).display().to_string()];
    let overrides = folder.join("vm").join("quayside.override.yaml");
    if overrides.exists() {
        args.extend(["-f".into(), overrides.display().to_string()]);
    }
    args
}

/// Starts (or updates) an extension's backend: its compose file plus Quayside's override, with
/// Compose against Quayside's Docker API.
pub async fn start_backend(docker: &DockerCli, data_dir: &Path, ext: &Extension, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let Some(spec) = &ext.backend else { return Ok(()) };
    let overrides = override_compose(&spec.services, spec.socket.as_deref())?;
    std::fs::write(dir(data_dir, &ext.id).join("vm").join("quayside.override.yaml"), overrides)?;
    log(format!("Starting {}'s backend…", ext.title));
    let mut args = compose_args(data_dir, ext, spec);
    args.extend(["up".into(), "-d".into(), "--remove-orphans".into()]);
    docker.stream(args, &[("DESKTOP_PLUGIN_IMAGE", &ext.image)], token, log).await
}

pub async fn stop_backend(docker: &DockerCli, data_dir: &Path, ext: &Extension, remove_volumes: bool, log: Log<'_>) -> EngineResult<()> {
    let Some(spec) = &ext.backend else { return Ok(()) };
    let mut args = compose_args(data_dir, ext, spec);
    args.extend(["down".into(), "--remove-orphans".into()]);
    if remove_volumes {
        args.push("-v".into());
    }
    docker.stream(args, &[("DESKTOP_PLUGIN_IMAGE", &ext.image)], &CancellationToken::new(), log).await
}

/// Keeps a prepared extension: replaces the installed copy, if any, and starts its backend.
/// `docker` is only needed, and only fails the install, when a backend is involved.
pub async fn commit(docker: EngineResult<DockerCli>, data_dir: &Path, id: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<Extension> {
    let id = operand(id, "extension")?;
    let stage = staging(data_dir, &id);
    let mut ext: Extension = crate::persist::load_json(&stage.join("extension.json")).ok_or_else(|| EngineError::InvalidInput("Prepare the extension again; its files are gone.".into()))?;
    let old = get(data_dir, &id).ok();
    let docker = if ext.backend.is_some() || old.as_ref().is_some_and(|o| o.backend.is_some()) { Some(docker?) } else { None };
    if let Some(old) = old {
        log(format!("Replacing {}…", old.image));
        if let Some(docker) = &docker {
            let _ = stop_backend(docker, data_dir, &old, false, log).await;
        }
    }
    if let Some(b) = ext.backend.as_mut() {
        b.bridge_port = None;
    }
    let target = dir(data_dir, &id);
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&stage, &target)?;
    crate::persist::write_json(&target.join("extension.json"), &ext)?;
    if let Some(docker) = &docker {
        start_backend(docker, data_dir, &ext, token, log).await?;
    }
    Ok(ext)
}

/// Stops the backend, deletes its volumes and the extension's files, and removes its image.
pub async fn remove(docker: EngineResult<DockerCli>, backend: &Backend, data_dir: &Path, id: &str, log: Log<'_>) -> EngineResult<()> {
    let ext = get(data_dir, id)?;
    if ext.backend.is_some() {
        // A backend left running would hold its ports and volumes with nothing to remove it.
        stop_backend(&docker?, data_dir, &ext, true, log).await?;
    }
    std::fs::remove_dir_all(dir(data_dir, &ext.id))?;
    if let Err(e) = backend.remove(ObjectType::Image, &ext.image, false).await {
        log(format!("Kept the image {}: {e}", ext.image));
    }
    Ok(())
}

// ───────────── Commands ─────────────

/// An extension in Docker Hub's catalog, the one Docker Desktop's Marketplace shows.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    /// The image repository, which is what installing takes.
    pub image: String,
    pub title: String,
    pub publisher: String,
    pub description: String,
    pub logo: Option<String>,
    /// The exact count from Docker Hub's repository API, when Quayside read it in the last day
    /// (`pulls::extensions_pull_counts` reads the rest).
    pub pulls: Option<u64>,
    /// The catalog's own figure, which Docker Hub rounds ("10K+").
    pub rounded_pulls: Option<pulls::RoundedPulls>,
    /// Docker reviewed it.
    pub reviewed: bool,
    pub categories: Vec<String>,
}

const CATALOG: &str = "https://hub.docker.com/api/search/v3/catalog/search";

pub fn catalog_page(page: &Value) -> (Vec<CatalogEntry>, u64) {
    let total = page.get("total").and_then(Value::as_u64).unwrap_or(0);
    let entries = page
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.get("archived").and_then(Value::as_bool) != Some(true))
        .filter_map(|r| {
            let image = r.get("slug").and_then(Value::as_str)?.to_string();
            let text = |key: &str| r.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
            Some(CatalogEntry {
                title: Some(text("name")).filter(|t| !t.is_empty()).unwrap_or_else(|| image.clone()),
                publisher: r.pointer("/publisher/name").and_then(Value::as_str).unwrap_or_default().to_string(),
                description: text("short_description"),
                logo: r.pointer("/logo_url/large").and_then(Value::as_str).filter(|u| u.starts_with("https://desktop.docker.com/")).map(str::to_string),
                pulls: None,
                rounded_pulls: pulls::rounded(r.pointer("/rate_plans/0/repositories/0/pull_count")),
                reviewed: r.get("extension_reviewed").and_then(Value::as_bool).unwrap_or(false),
                categories: r.get("categories").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("name").or(Some(c)).and_then(Value::as_str).map(str::to_string)).collect(),
                image,
            })
        })
        .collect();
    (entries, total)
}

/// Every extension in the catalog, most pulled first: by the exact counts Quayside read in the last
/// day, and by the catalog's rounded figure for the rest.
#[crate::telemetry::command]
pub async fn extensions_catalog(state: State<'_, AppState>) -> EngineResult<Vec<CatalogEntry>> {
    let client = crate::hub::client_with(Duration::from_secs(15))?;
    let mut all = Vec::new();
    let mut from = 0u64;
    loop {
        let page: Value = client
            .get(CATALOG)
            .query(&[("query", ""), ("type", "extension"), ("from", &from.to_string()), ("size", "100")])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| EngineError::Command { message: "Couldn't reach Docker Hub's extension catalog.".into(), detail: Some(e.to_string()) })?
            .json()
            .await
            .map_err(|e| EngineError::Command { message: "Docker Hub's extension catalog answered with something Quayside can't read.".into(), detail: Some(e.to_string()) })?;
        let (entries, total) = catalog_page(&page);
        let got = page.get("results").and_then(Value::as_array).map_or(0, Vec::len) as u64;
        all.extend(entries);
        from += got;
        if got == 0 || from >= total || from >= 1000 {
            break;
        }
    }
    pulls::fill(&mut all, &pulls::load(&state.data_dir()), crate::engine::build::now_ms());
    all.sort_by(|a, b| pulls::best(b).cmp(&pulls::best(a)).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    Ok(all)
}

async fn job<T, F, Fut>(state: &AppState, job_id: &str, on_output: Channel<String>, timeout: Duration, work: F) -> EngineResult<T>
where
    F: FnOnce(CancellationToken, Box<dyn FnMut(String) + Send>) -> Fut,
    Fut: std::future::Future<Output = EngineResult<T>>,
{
    let token = state.start_job(job_id)?;
    let log = Box::new(move |line: String| {
        let _ = on_output.send(line);
    });
    let result = tokio::time::timeout(timeout, work(token, log)).await.unwrap_or(Err(EngineError::Timeout(timeout.as_secs())));
    state.finish_job(job_id);
    result
}

#[crate::telemetry::command]
pub fn extensions_list(state: State<'_, AppState>) -> Vec<Extension> {
    list(&state.data_dir())
}

#[crate::telemetry::command]
pub async fn extension_prepare(state: State<'_, AppState>, engine: EngineKind, image: String, job_id: String, on_output: Channel<String>) -> EngineResult<Prepared> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, Duration::from_secs(1800), |token, mut log| async move { prepare(&backend, &data_dir, &image, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn extension_install(app: tauri::AppHandle, state: State<'_, AppState>, id: String, job_id: String, on_output: Channel<String>) -> EngineResult<Extension> {
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, Duration::from_secs(1800), |token, mut log| async move {
        // `ddClient.docker.cli.exec` needs the CLI even without a backend.
        if crate::dockertools::cli_with_compose(&data_dir).is_none() {
            crate::dockertools::download(&data_dir, &token, &mut log).await?;
        }
        commit(DockerCli::new(&app, &data_dir), &data_dir, &id, &token, &mut log).await
    })
    .await
}

#[crate::telemetry::command]
pub fn extension_discard(state: State<'_, AppState>, id: String) -> EngineResult<()> {
    let id = operand(&id, "extension")?;
    let _ = std::fs::remove_dir_all(staging(&state.data_dir(), &id));
    Ok(())
}

#[crate::telemetry::command]
pub async fn extension_remove(app: tauri::AppHandle, state: State<'_, AppState>, engine: EngineKind, id: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    job(&state, &job_id, on_output, ACTION_TIMEOUT * 3, |_token, mut log| async move { remove(DockerCli::new(&app, &data_dir), &backend, &data_dir, &id, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn extension_restart(app: tauri::AppHandle, state: State<'_, AppState>, id: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    let docker = DockerCli::new(&app, &data_dir)?;
    job(&state, &job_id, on_output, ACTION_TIMEOUT * 5, |token, mut log| async move { start_backend(&docker, &data_dir, &ext, &token, &mut log).await }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_are_host_name_labels_from_the_repository() {
        assert_eq!(id_for("docker/disk-usage-extension:0.2.9"), "docker-disk-usage-extension");
        assert_eq!(id_for("docker.io/portainer/portainer-docker-extension@sha256:abc"), "portainer-portainer-docker-extension");
        assert_eq!(id_for("localhost:5000/me/My_Ext"), "localhost-5000-me-my-ext");
        assert_eq!(with_tag("docker/disk-usage-extension"), "docker/disk-usage-extension:latest");
        assert_eq!(with_tag("localhost:5000/me/ext"), "localhost:5000/me/ext:latest");
        assert_eq!(with_tag("me/ext:1.0"), "me/ext:1.0");
    }

    #[test]
    fn labels_and_metadata_describe_an_extension() {
        let labels = json!({
            "org.opencontainers.image.title": "Disk Usage",
            "com.docker.desktop.extension.api.version": ">= 0.2.3",
            "com.docker.extension.detailed-description": "<p>Disk Usage displays &amp; categorizes</p>     <h3>Who</h3>",
        });
        let meta: Metadata = serde_json::from_str(r#"{"icon": "hard-drive.svg", "ui": {"dashboard-tab": {"title": "Disk usage", "src": "index.html", "root": "ui"}}}"#).unwrap();
        let ext = describe("docker/disk-usage-extension:0.2.9", &labels, &meta);
        assert_eq!((ext.title.as_str(), ext.api_version.as_deref()), ("Disk Usage", Some(">= 0.2.3")));
        assert_eq!(ext.description.as_deref(), Some("Disk Usage displays & categorizes Who"));
        assert_eq!(ext.ui, Some(Ui { title: "Disk usage".into(), src: "index.html".into(), external: false }));

        let portainer: Metadata = serde_json::from_str(
            r#"{"icon":"portainer.svg","vm":{"composefile":"docker-compose.yml","exposes":{"socket":"docker.sock"}},"ui":{"dashboard-tab":{"title":"Portainer","root":"/public","src":"http://localhost:49000"}}}"#,
        )
        .unwrap();
        assert!(describe("portainer/portainer-docker-extension:2.45.6", &json!({}), &portainer).ui.unwrap().external);
    }

    #[test]
    fn a_backend_compose_file_says_what_it_needs() {
        let compose = "services:\n  portainer:\n    image: ${DESKTOP_PLUGIN_IMAGE}\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock:ro\n      - portainer_data:/data\n    ports:\n      - 127.0.0.1:49000:9000\nvolumes:\n  portainer_data:\n";
        let (services, p) = permissions(compose, "portainer/portainer-docker-extension:2.45.6");
        assert_eq!(services, ["portainer"]);
        assert_eq!(p.images, ["portainer/portainer-docker-extension:2.45.6"]);
        assert!(p.docker_socket && !p.privileged);
        assert_eq!(p.ports, ["127.0.0.1:49000:9000"]);
        let o = override_compose(&services, Some("backend.sock")).unwrap();
        let v: Value = oneyaml::from_str(&o).unwrap();
        assert_eq!(v["services"]["portainer"]["volumes"][0], "quayside_guest_services:/run/guest-services");
        let bridge = &v["services"]["quayside-bridge"];
        assert!(bridge.get("ports").is_none(), "nothing is published on this PC");
        assert_eq!(bridge["network_mode"], "none");
        assert_eq!(bridge["volumes"][0], "quayside_guest_services:/run/guest-services");
        assert!(override_compose(&services, None).unwrap().contains("quayside_guest_services: {}"));
        assert_eq!(desktop_paths("      - /var/run/docker.sock.raw:/var/run/docker.sock\n"), "      - /var/run/docker.sock:/var/run/docker.sock\n");
    }

    #[test]
    fn socket_and_service_names_cant_rewrite_the_override() {
        let services = vec!["backend".to_string()];
        for bad in ["x\"]\n    privileged: true\n#", "a/b", "..", "", "x y"] {
            assert!(override_compose(&services, Some(bad)).is_err(), "{bad:?}");
            assert!(override_compose(&[bad.to_string()], None).is_err(), "{bad:?}");
        }
        assert!(override_compose(&services, Some("my_ext-1.sock")).is_ok());
    }

    #[test]
    fn host_reaching_compose_settings_are_reported() {
        let compose = r#"
services:
  a:
    image: ${DESKTOP_PLUGIN_IMAGE}
    pid: host
    network_mode: "${NET:-host}"
    privileged: "${P:-true}"
    cap_add: [SYS_ADMIN]
    devices: ["/dev/kvm:/dev/kvm"]
    security_opt: ["apparmor:unconfined"]
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /etc:/host/etc:ro
      - C:\Users:/users
      - data:/data
      - type: bind
        source: ./cfg
        target: /cfg
volumes:
  data:
  raw:
    driver_opts: { type: none, o: bind, device: /root }
"#;
        let (_, p) = permissions(compose, "me/ext:1");
        assert_eq!(p.images, ["me/ext:1"]);
        assert!(p.docker_socket && p.privileged);
        for expected in ["a uses pid: host", "a uses network_mode: host", "a adds the capability SYS_ADMIN", "a uses the device /dev/kvm:/dev/kvm", "a sets security_opt apparmor:unconfined", "a mounts /etc", "a mounts C:\\Users", "a mounts ./cfg", "volume raw is the host's /root"] {
            assert!(p.host_access.iter().any(|h| h == expected), "{expected} in {:?}", p.host_access);
        }
        assert!(!p.host_access.iter().any(|h| h.contains("docker.sock") || h.contains("data")), "{:?}", p.host_access);

        let (_, plain) = permissions("services:\n  b:\n    image: x\n    volumes: [\"data:/data\"]\n", "me/ext:1");
        assert!(!plain.privileged && plain.host_access.is_empty());
        let (_, merged) = permissions("x-base: &b\n  privileged: true\nservices:\n  a:\n    <<: *b\n    image: x\n", "me/ext:1");
        assert!(merged.privileged, "settings merged in from an anchor count too");
    }

    #[test]
    fn compose_files_that_read_this_pcs_files_are_refused() {
        assert!(check_compose(&image_compose(), "me/ext:1").is_ok());
        for bad in [
            "services:\n  a:\n    build: .\n",
            "services:\n  a:\n    build:\n      context: /\n",
            "services:\n  a:\n    image: x\n    env_file: ../../.env\n",
            "include:\n  - other.yaml\nservices: {}\n",
            "services: {}\nsecrets:\n  key:\n    file: C:/Users/me/.ssh/id_rsa\n",
            "services: {}\nconfigs:\n  c:\n    file: ./c\n",
            "services:\n  a:\n    extends:\n      file: ../x.yaml\n      service: y\n",
            "services: [unclosed\n",
        ] {
            assert!(check_compose(bad, "me/ext:1").is_err(), "{bad}");
        }
    }

    #[test]
    fn ui_pages_stay_in_the_ui_folder() {
        let ui = |src: &str, external| Ui { title: String::new(), src: src.into(), external };
        assert!(check_ui("x", Some(&ui("index.html#/../../../../.ssh/id_rsa", false))).is_ok(), "the fragment never reaches the disk");
        assert!(check_ui("x", Some(&ui("../../.ssh/id_rsa", false))).is_err());
        assert!(check_ui("x", Some(&ui("file:///C:/Windows/win.ini", false))).is_err());
        assert!(check_ui("x", Some(&ui("http://localhost:49000", true))).is_ok());
        assert!(check_ui("x", None).is_ok());
    }

    #[test]
    fn html_labels_read_as_text() {
        assert_eq!(plain("<p>Portainer&rsquo;s <b>extension</b></p>"), "Portainer's extension");
    }

    #[test]
    fn the_catalog_reads_docker_hubs_search() {
        let page = json!({
            "total": 2,
            "results": [
                { "slug": "docker/disk-usage-extension", "name": "Disk usage", "publisher": { "name": "Docker Inc." }, "short_description": " Optimize disk use ",
                  "extension_reviewed": true, "rate_plans": [{ "repositories": [{ "pull_count": "1.2M" }] }],
                  "logo_url": { "large": "https://desktop.docker.com/extensions/x.svg" }, "categories": [{ "name": "Utility tools" }] },
                { "slug": "me/gone", "archived": true },
                { "slug": "me/plain", "logo_url": { "large": "http://evil.example/x.svg" } }
            ]
        });
        let (entries, total) = catalog_page(&page);
        assert_eq!(total, 2);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].title.as_str(), entries[0].description.as_str(), entries[0].reviewed), ("Disk usage", "Optimize disk use", true));
        // The catalog's figure stays as Docker Hub wrote it; the exact count comes from the repository.
        assert_eq!(entries[0].pulls, None);
        assert_eq!(entries[0].rounded_pulls, Some(pulls::RoundedPulls { text: "1.2M".into(), about: 1_200_000 }));
        assert_eq!(entries[0].categories, ["Utility tools"]);
        assert_eq!((entries[1].title.as_str(), entries[1].logo.as_deref(), entries[1].rounded_pulls.as_ref()), ("me/plain", None, None));
    }
}
