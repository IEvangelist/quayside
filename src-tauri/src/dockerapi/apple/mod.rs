//! Apple's `container` behind Docker's Engine API (docs/docker-api.md, "Apple containers").
//!
//! Apple's containers have no Docker daemon, so each request becomes `container` commands and the
//! JSON they print is rewritten as Docker's (`convert`). Quayside's own screens reach Apple's
//! containers the same way, through its pinned `docker` CLI on a private socket, so the app and
//! every Docker client see the same containers. What Apple can't do is refused with the reason,
//! and what it does differently comes back as a warning (`create`).

mod convert;
mod create;
#[cfg(all(test, unix))]
mod live;
mod stream;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use bytes::Bytes;
use http::{HeaderValue, Method, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use serde_json::{Map, Value, json};

use super::{
    Cli, Connect, Handler, Target,
    proxy::{self, Body},
    upstream,
    wslc::cli_error,
};
use crate::engine::{
    ACTION_TIMEOUT, cli,
    error::{EngineError, EngineResult},
    model::EngineKind,
    strings,
};

pub const API_VERSION: &str = "1.44";

type Query = HashMap<String, String>;
/// A response either way; the error is the response to send.
type Reply = Result<Response<Body>, Response<Body>>;

/// Apple's `container` CLI.
pub struct AppleCli {
    pub exe: PathBuf,
}

#[async_trait::async_trait]
impl Cli for AppleCli {
    async fn run(&self, args: Vec<String>) -> EngineResult<String> {
        cli::run(&self.exe, &args, ACTION_TIMEOUT).await
    }

    async fn run_input(&self, args: Vec<String>, input: Bytes) -> EngineResult<String> {
        cli::run_with_input(&self.exe, &args, &input, ACTION_TIMEOUT).await
    }

    fn program(&self) -> Option<&Path> {
        Some(&self.exe)
    }
}

struct NoDaemon;

#[async_trait::async_trait]
impl Connect for NoDaemon {
    async fn take(&self) -> io::Result<upstream::Stream> {
        Err(io::Error::other("Apple containers have no Docker daemon; Quayside answers for them."))
    }
}

impl Target {
    /// Apple's containers, answered by Quayside through `exe`.
    pub fn apple(exe: PathBuf, generation: u64) -> Arc<Target> {
        let route = format!("{} (translated by Quayside)", exe.display());
        Arc::new(Target {
            kind: EngineKind::Apple,
            generation,
            handler: Handler::Apple,
            cli: Arc::new(AppleCli { exe }),
            connect: Arc::new(NoDaemon),
            session: Default::default(),
            route,
        })
    }
}

/// Docker's name for this Mac's architecture.
pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    }
}

fn platform() -> String {
    format!("linux/{}", arch())
}

pub(super) fn now_ns() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

fn now() -> i64 {
    now_ns() / 1_000_000_000
}

fn bad_request(message: impl Into<String>) -> Response<Body> {
    proxy::error(StatusCode::BAD_REQUEST, message)
}

fn unsupported(message: impl Into<String>) -> Response<Body> {
    proxy::error(StatusCode::NOT_IMPLEMENTED, message)
}

pub async fn handle(target: &Arc<Target>, req: Request<Incoming>) -> Response<Body> {
    let segs = proxy::segments(req.uri().path());
    let q = proxy::query(req.uri().query());
    let method = req.method().clone();
    let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let cli = &*target.cli;
    let result = match (&method, segs.as_slice()) {
        (&Method::GET | &Method::HEAD, ["_ping"]) => Ok(ping(method == Method::HEAD)),
        (&Method::GET, ["version"]) => version(cli).await,
        (&Method::GET, ["info"]) => info(cli).await,
        (&Method::GET, ["system", "df"]) => df(cli).await,
        (&Method::GET, ["events"]) => stream::events(target, &q),
        (&Method::POST, ["auth"]) => auth(cli, req).await,

        (&Method::GET, ["containers", "json"]) => list_containers(cli, &q).await,
        (&Method::POST, ["containers", "create"]) => create(target, &q, req).await,
        (&Method::POST, ["containers", "prune"]) => prune_containers(cli, &q).await,
        (&Method::GET, ["containers", id, "json"]) => container(cli, id).await.map(|c| proxy::json(StatusCode::OK, &convert::container_inspect(&c))),
        (&Method::POST, ["containers", id, "start"]) => start(target, id).await,
        (&Method::POST, ["containers", id, "stop"]) => stop(cli, id, &q).await,
        (&Method::POST, ["containers", id, "restart"]) => restart(target, id, &q).await,
        (&Method::POST, ["containers", id, "kill"]) => kill(cli, id, &q).await,
        (&Method::POST, ["containers", id, "wait"]) => stream::wait(target, id, &q).await,
        (&Method::DELETE, ["containers", id]) => remove(cli, id, &q).await,
        (&Method::GET, ["containers", id, "logs"]) => stream::logs(target, id, &q).await,
        (&Method::POST, ["containers", id, "attach"]) => stream::attach(target, id, &q, req).await,
        (&Method::POST, ["containers", _, "resize"]) => Ok(proxy::status(StatusCode::OK)),
        (&Method::GET, ["containers", id, "top"]) => top(cli, id).await,
        (&Method::GET, ["containers", id, "stats"]) => stream::stats(target, id, &q).await,
        (&Method::PUT, ["containers", id, "archive"]) => stream::put_archive(target, id, &q, req).await,
        (&Method::GET | &Method::HEAD, ["containers", id, "archive"]) => stream::get_archive(target, id, &q, method == Method::HEAD).await,
        (&Method::GET, ["containers", id, "export"]) => stream::export(target, id).await,
        (&Method::POST, ["containers", id, "exec"]) => stream::exec_create(cli, id, req).await,
        (&Method::POST, ["exec", id, "start"]) => stream::exec_start(target, id, req).await,
        (&Method::POST, ["exec", id, "resize"]) => stream::exec_resize(id, &q),
        (&Method::GET, ["exec", id, "json"]) => stream::exec_inspect(id),
        (&Method::POST, ["containers", _, "pause" | "unpause"]) => Err(unsupported("Apple containers can't pause. Stop the container instead.")),
        (&Method::POST, ["containers", _, "rename"]) => Err(unsupported("Apple containers keep the name they're created with. Recreate the container to rename it.")),
        (&Method::POST, ["containers", _, "update"]) => Err(unsupported("Apple containers can't change a container's settings in place. Recreate it with the new settings.")),
        (&Method::GET, ["containers", _, "changes"]) => Err(unsupported("Apple containers don't report a container's file changes.")),
        (&Method::POST, ["commit"]) => commit(cli, &q).await,

        (&Method::GET, ["images", "json"]) => list_images(cli, &q).await,
        (&Method::POST, ["images", "create"]) => stream::pull(target, &q, req.headers()).await,
        (&Method::POST, ["images", "load"]) => stream::load(target, req).await,
        (&Method::POST, ["images", "prune"]) => prune_images(cli, &q).await,
        (&Method::GET, ["images", "get"]) => stream::save(target, proxy::query_all(req.uri().query(), "names")).await,
        (&Method::GET, ["images", "search"]) => Err(unsupported("Apple containers can't search registries. Search on the registry's website.")),
        (&Method::POST, ["build"]) => stream::build(target, req).await,
        (&Method::POST, ["build", "prune"]) => Ok(proxy::json(StatusCode::OK, &json!({"CachesDeleted": [], "SpaceReclaimed": 0}))),
        (&Method::GET, ["images", name @ .., "json"]) if !name.is_empty() => inspect_image(cli, &name.join("/")).await,
        (&Method::GET, ["images", name @ .., "history"]) if !name.is_empty() => history(cli, &name.join("/")).await,
        (&Method::GET, ["images", name @ .., "get"]) if !name.is_empty() => stream::save(target, vec![name.join("/")]).await,
        (&Method::POST, ["images", name @ .., "tag"]) if !name.is_empty() => tag(cli, &name.join("/"), &q).await,
        (&Method::POST, ["images", name @ .., "push"]) if !name.is_empty() => stream::push(target, &name.join("/"), &q, req.headers()).await,
        (&Method::DELETE, ["images", name @ ..]) if !name.is_empty() => remove_image(cli, &name.join("/"), &q).await,
        (&Method::GET, ["distribution", ..]) => Err(unsupported("Apple containers can't read a registry's manifest without pulling. Pull the image instead.")),

        (&Method::GET, ["networks"]) => list_networks(cli, &q).await,
        (&Method::POST, ["networks", "create"]) => create_network(cli, req).await,
        (&Method::POST, ["networks", "prune"]) => prune_networks(cli, &q).await,
        (&Method::GET, ["networks", id]) => inspect_network(cli, id).await,
        (&Method::DELETE, ["networks", id]) => remove_network(cli, id).await,
        (&Method::POST, ["networks", id, verb @ ("connect" | "disconnect")]) => network_member(cli, id, verb, req).await,

        (&Method::GET, ["volumes"]) => list_volumes(cli, &q).await,
        (&Method::POST, ["volumes", "create"]) => create_volume(cli, req).await,
        (&Method::POST, ["volumes", "prune"]) => prune_volumes(cli, &q).await,
        (&Method::GET, ["volumes", name]) => inspect_volume(cli, name).await,
        (&Method::DELETE, ["volumes", name]) => remove_volume(cli, name).await,
        (&Method::GET, ["plugins"]) => Ok(proxy::json(StatusCode::OK, &json!([]))),

        _ => Err(proxy::error(StatusCode::NOT_FOUND, format!("Apple containers have no {method} {}.", proxy::api_path(req.uri().path())))),
    };
    result.unwrap_or_else(|response| response)
}

// ───────────── Reading Apple's output ─────────────

/// A list command's items. Output Quayside can't read is an error, not an empty list: an empty
/// list would make every container, image or volume look gone.
fn items(out: &str) -> Result<Vec<Value>, String> {
    let out = out.trim();
    if out.is_empty() {
        return Ok(Vec::new());
    }
    match serde_json::from_str::<Value>(out) {
        Ok(Value::Array(items)) => Ok(items),
        Ok(one @ Value::Object(_)) => Ok(vec![one]),
        _ => Err(format!("Apple's container CLI listed something Quayside can't read: {}", out.chars().take(200).collect::<String>())),
    }
}

async fn list(cli: &dyn Cli, args: &[&str]) -> Result<Vec<Value>, Response<Body>> {
    let out = cli.run(strings(args)).await.map_err(cli_error)?;
    items(&out).map_err(|e| proxy::error(StatusCode::BAD_GATEWAY, e))
}

async fn containers(cli: &dyn Cli) -> Result<Vec<Value>, Response<Body>> {
    list(cli, &["list", "--all", "--format", "json"]).await
}

async fn images(cli: &dyn Cli) -> Result<Vec<Value>, Response<Body>> {
    list(cli, &["image", "list", "--format", "json"]).await
}

async fn networks(cli: &dyn Cli) -> Result<Vec<Value>, Response<Body>> {
    list(cli, &["network", "list", "--format", "json"]).await
}

async fn volumes(cli: &dyn Cli) -> Result<Vec<Value>, Response<Body>> {
    list(cli, &["volume", "list", "--format", "json"]).await
}

pub(super) fn id_of(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// An item by its ID, or by a prefix of it that only one has, as Docker finds them.
pub(super) fn find<'a>(list: &'a [Value], reference: &str) -> Option<&'a Value> {
    let r = reference.trim_start_matches('/');
    if r.is_empty() {
        return None;
    }
    if let Some(exact) = list.iter().find(|c| id_of(c) == r) {
        return Some(exact);
    }
    let mut prefixed = list.iter().filter(|c| id_of(c).starts_with(r));
    match (prefixed.next(), prefixed.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

pub(super) async fn container(cli: &dyn Cli, reference: &str) -> Result<Value, Response<Body>> {
    let list = containers(cli).await?;
    find(&list, reference).cloned().ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("No such container: {reference}")))
}

/// Docker's `filters` query: `{"label":["a=b"]}`, or the older `{"label":{"a=b":true}}`.
pub(super) fn filters(q: &Query) -> HashMap<String, Vec<String>> {
    let Some(Ok(Value::Object(map))) = q.get("filters").map(|raw| serde_json::from_str::<Value>(raw)) else { return HashMap::new() };
    map.into_iter()
        .map(|(key, v)| {
            let values = match v {
                Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                Value::Object(o) => o.into_iter().filter(|(_, on)| on.as_bool() != Some(false)).map(|(k, _)| k).collect(),
                Value::String(s) => vec![s],
                _ => Vec::new(),
            };
            (key, values)
        })
        .collect()
}

/// Whether labels have every `key` or `key=value` asked for.
pub(super) fn labels_match(labels: &Value, wanted: &[String]) -> bool {
    wanted.iter().all(|w| match w.split_once('=') {
        Some((k, v)) => labels.get(k).and_then(Value::as_str) == Some(v),
        None => labels.get(w).is_some(),
    })
}

/// Docker's prune filters: `label`, `label!` and `until`. Apple's prune commands take none of
/// them, so a filtered prune lists, filters and deletes one by one. Testcontainers' Ryuk prunes by
/// its session's label; ignoring the filter would delete everything unused.
#[derive(Default, Debug)]
pub(super) struct PruneFilter {
    labels: Vec<String>,
    not_labels: Vec<String>,
    until: Option<i64>,
}

impl PruneFilter {
    /// None when nothing narrows the prune. `extra` are the endpoint's own filters (`dangling`,
    /// `all`), read elsewhere; any other key is refused, as Docker does.
    pub(super) fn parse(q: &Query, extra: &[&str], now: i64) -> Result<Option<Self>, Response<Body>> {
        let mut f = Self::default();
        for (key, values) in filters(q) {
            match key.as_str() {
                _ if values.is_empty() => {}
                "label" => f.labels = values,
                "label!" => f.not_labels = values,
                "until" => f.until = Some(until(&values[0], now).ok_or_else(|| bad_request(format!("Cannot parse until filter: {}", values[0])))?),
                k if extra.contains(&k) => {}
                k => return Err(bad_request(format!("invalid filter '{k}'"))),
            }
        }
        Ok((!f.labels.is_empty() || !f.not_labels.is_empty() || f.until.is_some()).then_some(f))
    }

    pub(super) fn matches(&self, labels: &Value, created: i64) -> bool {
        labels_match(labels, &self.labels) && !self.not_labels.iter().any(|w| labels_match(labels, std::slice::from_ref(w))) && self.until.is_none_or(|u| created < u)
    }
}

/// Docker's `until`: Unix seconds, an RFC 3339 time, or a duration back from now like `24h`.
fn until(value: &str, now: i64) -> Option<i64> {
    if let Ok(seconds) = value.parse::<f64>() {
        return Some(seconds as i64);
    }
    if let Ok(t) = time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339) {
        return Some(t.unix_timestamp());
    }
    let unit = match value.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => return None,
    };
    let amount: i64 = value[..value.len() - 1].parse().ok()?;
    Some(now - amount * unit)
}

/// Docker matches names as regular expressions, with or without the leading `/`.
fn name_matches(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| match regex::Regex::new(p) {
        Ok(r) => r.is_match(name) || r.is_match(&format!("/{name}")),
        Err(_) => name.contains(p.as_str()),
    })
}

fn container_matches(s: &Value, filters: &HashMap<String, Vec<String>>) -> bool {
    let name = s["Names"][0].as_str().unwrap_or_default().trim_start_matches('/');
    let id = s["Id"].as_str().unwrap_or_default();
    let image = s["Image"].as_str().unwrap_or_default();
    filters.iter().all(|(key, values)| {
        values.is_empty()
            || match key.as_str() {
                "label" => labels_match(&s["Labels"], values),
                "name" => name_matches(name, values),
                "id" => values.iter().any(|v| id.starts_with(v.as_str())),
                "status" => values.iter().any(|v| s["State"] == *v),
                "ancestor" => values.iter().any(|v| image == v || convert::repository(image) == v || s["ImageID"] == *v),
                "network" => values.iter().any(|v| s["NetworkSettings"]["Networks"].get(v).is_some()),
                _ => true,
            }
    })
}

// ───────────── System ─────────────

fn ping(head: bool) -> Response<Body> {
    let mut response = Response::new(if head { proxy::empty_body() } else { proxy::full("OK") });
    let headers = response.headers_mut();
    for (name, value) in [("Api-Version", API_VERSION), ("Ostype", "linux"), ("Builder-Version", "1"), ("Docker-Experimental", "false"), ("Cache-Control", "no-cache, no-store, must-revalidate")] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    response
}

async fn system_status(cli: &dyn Cli) -> Result<Value, Response<Body>> {
    let out = cli.run(strings(&["system", "status", "--format", "json"])).await.map_err(cli_error)?;
    serde_json::from_str(out.trim()).map_err(|e| proxy::error(StatusCode::BAD_GATEWAY, format!("Apple's container CLI answered with something Quayside can't read: {e}")))
}

fn apple_version(status: &Value) -> &str {
    status.pointer("/server/version").or_else(|| status.pointer("/client/version")).and_then(Value::as_str).unwrap_or_default()
}

pub fn version_json(status: &Value) -> Value {
    let version = apple_version(status);
    let commit = status.pointer("/server/commit").and_then(Value::as_str).unwrap_or_default();
    json!({
        "Platform": {"Name": "Apple Containers"},
        "Components": [{"Name": "Apple container", "Version": version, "Details": {"ApiVersion": API_VERSION, "GitCommit": commit, "Os": "linux", "Arch": arch()}}],
        "Version": version,
        "ApiVersion": API_VERSION,
        "MinAPIVersion": "1.24",
        "GitCommit": commit,
        "GoVersion": "",
        "Os": "linux",
        "Arch": arch(),
        "KernelVersion": "",
        "BuildTime": "",
    })
}

async fn version(cli: &dyn Cli) -> Reply {
    Ok(proxy::json(StatusCode::OK, &version_json(&system_status(cli).await?)))
}

async fn info(cli: &dyn Cli) -> Reply {
    let (status, all, images) = tokio::join!(system_status(cli), containers(cli), images(cli));
    let status = status?;
    let all = all.unwrap_or_default();
    let running = all.iter().filter(|c| convert::state(c) == "running").count();
    let images = convert::image_summaries(&images.unwrap_or_default(), arch()).len();
    let version = apple_version(&status);
    let os = status.pointer("/host/operatingSystem").and_then(Value::as_str).unwrap_or_default();
    let system_time = time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default();
    let mut info = json!({
        "ID": "apple-container",
        "Name": "apple-container",
        "Containers": all.len(),
        "ContainersRunning": running,
        "ContainersPaused": 0,
        "ContainersStopped": all.len() - running,
        "Images": images,
        "Driver": "apple",
        "DriverStatus": [],
        "Plugins": {"Volume": ["local"], "Network": ["bridge"], "Authorization": null, "Log": []},
        "SystemTime": system_time,
        "OperatingSystem": format!("Apple Containers {version}"),
        "OSVersion": os,
        "OSType": "linux",
        "Architecture": std::env::consts::ARCH,
        "NCPU": status.pointer("/host/cpus").and_then(Value::as_u64).unwrap_or(0),
        "MemTotal": crate::engine::resources::host_memory().unwrap_or(0),
        "DockerRootDir": status.pointer("/paths/appRoot").and_then(Value::as_str).unwrap_or_default(),
        "ServerVersion": version,
    });
    let defaults = json!({
        "MemoryLimit": true,
        "SwapLimit": false,
        "CpuCfsPeriod": true,
        "CpuCfsQuota": true,
        "IPv4Forwarding": true,
        "Debug": false,
        "NFd": 0,
        "NGoroutines": 0,
        "LoggingDriver": "apple",
        "CgroupDriver": "none",
        "CgroupVersion": "2",
        "NEventsListener": 0,
        "KernelVersion": "",
        "IndexServerAddress": "https://index.docker.io/v1/",
        "RegistryConfig": {"IndexConfigs": {}, "InsecureRegistryCIDRs": [], "Mirrors": []},
        "Labels": [],
        "ExperimentalBuild": false,
        "Runtimes": {"apple": {"path": "container"}},
        "DefaultRuntime": "apple",
        "Swarm": {"LocalNodeState": "inactive", "NodeID": "", "NodeAddr": "", "ControlAvailable": false, "Error": "", "RemoteManagers": null},
        "LiveRestoreEnabled": false,
        "Isolation": "",
        "SecurityOptions": [],
        "Warnings": [],
    });
    if let (Some(info), Value::Object(defaults)) = (info.as_object_mut(), defaults) {
        info.extend(defaults);
    }
    Ok(proxy::json(StatusCode::OK, &info))
}

/// What a volume's disk image takes on this Mac. Apple's volumes are sparse files sized for the
/// most they may hold, so their length says nothing about what they use.
fn allocated(volume: &Value) -> i64 {
    let Some(source) = volume.pointer("/configuration/source").and_then(Value::as_str) else { return -1 };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(source).map(|m| (m.blocks() * 512) as i64).unwrap_or(-1)
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(source).map(|m| m.len() as i64).unwrap_or(-1)
    }
}

fn mounts_volume(container: &Value, name: &str) -> bool {
    container.pointer("/configuration/mounts").and_then(Value::as_array).is_some_and(|m| m.iter().any(|m| m.pointer("/type/volume/name").and_then(Value::as_str) == Some(name)))
}

async fn df(cli: &dyn Cli) -> Reply {
    let (all, image_list, volume_list) = tokio::join!(containers(cli), images(cli), volumes(cli));
    let (all, image_list, volume_list) = (all?, image_list?, volume_list?);
    let at = now();
    let summaries: Vec<Value> = all
        .iter()
        .map(|c| {
            let mut s = convert::container_summary(c, at);
            s["SizeRw"] = json!(0);
            s["SizeRootFs"] = json!(0);
            s
        })
        .collect();
    let mut image_summaries = convert::image_summaries(&image_list, arch());
    let mut layers = 0;
    for image in &mut image_summaries {
        let used = summaries.iter().filter(|c| c["ImageID"] == image["Id"]).count();
        image["Containers"] = json!(used);
        image["SharedSize"] = json!(0);
        layers += image["Size"].as_u64().unwrap_or(0);
    }
    let volume_items: Vec<Value> = volume_list
        .iter()
        .map(|v| {
            let mut out = convert::volume_inspect(v);
            let name = out["Name"].as_str().unwrap_or_default().to_string();
            out["UsageData"] = json!({"Size": allocated(v), "RefCount": all.iter().filter(|c| mounts_volume(c, &name)).count()});
            out
        })
        .collect();
    Ok(proxy::json(StatusCode::OK, &json!({"LayersSize": layers, "Images": image_summaries, "Containers": summaries, "Volumes": volume_items, "BuildCache": []})))
}

/// Docker Hub's names for itself, as Apple's `registry login` knows it.
pub(super) fn registry_server(server: &str) -> String {
    let host = server.trim().trim_start_matches("https://").trim_start_matches("http://");
    let host = host.split('/').next().unwrap_or_default();
    match host {
        "" | "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => "docker.io".into(),
        other => other.to_string(),
    }
}

/// Logs Apple's CLI in to a registry; Apple keeps the credentials in the keychain.
pub(super) async fn login(cli: &dyn Cli, server: &str, username: &str, password: &str) -> EngineResult<()> {
    if username.is_empty() || username.starts_with('-') {
        return Err(EngineError::InvalidInput("The registry user name is missing.".into()));
    }
    let server = registry_server(server);
    if server.starts_with('-') {
        return Err(EngineError::InvalidInput(format!("“{server}” isn't a registry.")));
    }
    let args = vec!["registry".into(), "login".into(), "--username".into(), username.into(), "--password-stdin".into(), server];
    cli.run_input(args, Bytes::from(password.to_string())).await.map(drop)
}

async fn auth(cli: &dyn Cli, req: Request<Incoming>) -> Reply {
    let body = proxy::read_json(req.into_body()).await?;
    let field = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or_default();
    login(cli, field("serveraddress"), field("username"), field("password"))
        .await
        .map_err(|e| proxy::error(StatusCode::UNAUTHORIZED, e.to_string()))?;
    Ok(proxy::json(StatusCode::OK, &json!({"Status": "Login Succeeded", "IdentityToken": ""})))
}

// ───────────── Containers ─────────────

async fn list_containers(cli: &dyn Cli, q: &Query) -> Reply {
    let filters = filters(q);
    let all = proxy::flag(q, "all") || filters.contains_key("status");
    let at = now();
    let mut items: Vec<Value> = containers(cli)
        .await?
        .iter()
        .map(|c| convert::container_summary(c, at))
        .filter(|s| all || s["State"] == "running")
        .filter(|s| container_matches(s, &filters))
        .collect();
    items.sort_by_key(|s| std::cmp::Reverse(s["Created"].as_i64().unwrap_or(0)));
    if let Some(limit) = q.get("limit").and_then(|l| l.parse::<usize>().ok()).filter(|l| *l > 0) {
        items.truncate(limit);
    }
    Ok(proxy::json(StatusCode::OK, &Value::Array(items)))
}

/// An image by reference, or by the ID or ID prefix Docker clients also use. Returns it with
/// every reference to the same image, as Docker shows them.
async fn image(cli: &dyn Cli, reference: &str) -> Result<(Value, Vec<String>), Response<Body>> {
    let all = images(cli).await?;
    let found = find_image(&all, reference).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("No such image: {reference}")))?;
    let id = convert::image_id(found);
    let tags = all.iter().filter(|i| convert::image_id(i) == id).map(|i| convert::short_reference(convert::image_reference(i))).collect();
    Ok((found.clone(), tags))
}

pub(super) fn find_image<'a>(all: &'a [Value], reference: &str) -> Option<&'a Value> {
    let full = convert::full_reference(reference);
    if let Some(found) = all.iter().find(|i| convert::image_reference(i) == full) {
        return Some(found);
    }
    let hex = reference.trim_start_matches("sha256:");
    if hex.len() < 4 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    all.iter().find(|i| convert::image_id(i).trim_start_matches("sha256:").starts_with(hex))
}

/// Where Quayside listens for Apple's containers: every address, since they reach this Mac from
/// their VMs. Apple's containers run only on macOS; elsewhere this code runs only in unit tests,
/// which listen on loopback so they don't open a port to the network or set off a firewall prompt.
const ANY_ADDRESS: &str = if cfg!(target_os = "macos") { "0.0.0.0" } else { "127.0.0.1" };

/// A free port on this Mac for a container to publish.
fn free_port(ip: Option<&str>, proto: &str) -> Result<u16, Response<Body>> {
    let address = ip.unwrap_or(ANY_ADDRESS);
    let port = if proto == "udp" {
        std::net::UdpSocket::bind((address, 0)).and_then(|s| s.local_addr())
    } else {
        std::net::TcpListener::bind((address, 0)).and_then(|l| l.local_addr())
    };
    port.map(|a| a.port()).map_err(|e| proxy::error(StatusCode::INTERNAL_SERVER_ERROR, format!("Quayside couldn't find a free port on {address}: {e}")))
}

/// The container ports a create publishes: `--publish [ip:]host:container/proto`.
fn published_ports(flags: &[String]) -> Vec<(u16, String)> {
    flags
        .windows(2)
        .filter(|w| w[0] == "--publish")
        .filter_map(|w| {
            let (rest, proto) = w[1].rsplit_once('/')?;
            let port = rest.rsplit(':').next()?.parse().ok()?;
            Some((port, proto.to_string()))
        })
        .collect()
}

async fn ensure_volume(cli: &dyn Cli, name: &str) -> Result<(), Response<Body>> {
    let existing = volumes(cli).await?;
    if existing.iter().any(|v| id_of(v) == name) {
        return Ok(());
    }
    cli.run(vec!["volume".into(), "create".into(), name.into()]).await.map(drop).map_err(cli_error)
}

/// Apple's default DNS domain (`[dns] domain` in its config), when one is set up.
async fn dns_domain(cli: &dyn Cli) -> Option<String> {
    let out = cli.run(strings(&["system", "property", "list", "--format", "json"])).await.ok()?;
    let value: Value = serde_json::from_str(out.trim()).ok()?;
    value.pointer("/dns/domain").and_then(Value::as_str).filter(|d| !d.is_empty()).map(str::to_string)
}

async fn network_gateway(cli: &dyn Cli, name: &str) -> Option<String> {
    let list = networks(cli).await.ok()?;
    let network = list.iter().find(|n| id_of(n) == name)?;
    network.pointer("/status/ipv4Gateway").and_then(Value::as_str).map(str::to_string)
}

async fn create(target: &Arc<Target>, q: &Query, req: Request<Incoming>) -> Reply {
    let mut body = proxy::read_json(req.into_body()).await?;
    // The proxy and certificates Settings > Network gives new containers.
    crate::engine::proxy::containers::add_to_body(&mut body, crate::engine::model::EngineKind::Apple, true).await;
    let cli = &*target.cli;
    let name = q.get("name").map(String::as_str);
    let (domain, all) = tokio::join!(dns_domain(cli), containers(cli));
    let taken: Vec<String> = all?.iter().flat_map(convert::aliases).collect();
    let dns = create::Dns { domain: domain.as_deref(), taken: &taken };
    let mut plan = create::plan(&body, name, q.get("platform").map(String::as_str), &dns).map_err(bad_request)?;
    let reference = plan.tail.first().cloned().ok_or_else(|| bad_request("The container needs an image."))?;
    let (image, _) = image(cli, &reference).await?;
    // Apple names images in full; one found by a short name or ID runs by that.
    plan.tail[0] = convert::image_reference(&image).to_string();
    for volume in &plan.volumes {
        ensure_volume(cli, volume).await?;
    }
    if plan.publish_all {
        let image_ports = convert::image_inspect(&image, &[], arch())["Config"]["ExposedPorts"].as_object().map(|p| p.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let mut exposed = plan.exposed.clone();
        for key in image_ports {
            let (port, proto) = key.split_once('/').unwrap_or((&key, "tcp"));
            if let Ok(port) = port.parse() {
                exposed.push((port, proto.to_string()));
            }
        }
        let taken = published_ports(&plan.flags);
        for (port, proto) in exposed {
            if !taken.contains(&(port, proto.clone())) && !plan.random_ports.iter().any(|(_, p, pr)| *p == port && *pr == proto) {
                plan.random_ports.push((None, port, proto));
            }
        }
    }
    for (ip, port, proto) in std::mem::take(&mut plan.random_ports) {
        let host = free_port(ip.as_deref(), &proto)?;
        let prefix = ip.as_deref().map(|ip| if ip.contains(':') { format!("[{ip}]:") } else { format!("{ip}:") }).unwrap_or_default();
        plan.flags.extend(["--publish".into(), format!("{prefix}{host}:{port}/{proto}")]);
    }
    if plan.docker_socket {
        let network = plan.networks.first().cloned().unwrap_or_else(|| "default".into());
        let gateway = network_gateway(cli, &network).await.ok_or_else(|| proxy::error(StatusCode::INTERNAL_SERVER_ERROR, format!("Quayside couldn't find the gateway of the {network} network.")))?;
        let port = stream::bridge(target).await?;
        plan.flags.extend(["--env".into(), format!("DOCKER_HOST=tcp://{gateway}:{port}"), "--label".into(), format!("{}=1", convert::LABEL_DOCKER_API)]);
        plan.warnings.push("Apple containers can't share this Mac's Docker socket; the container reaches Quayside's Docker API at DOCKER_HOST instead.".into());
    }
    let mut args = plan.flags;
    args.extend(plan.tail);
    let out = cli.run(args).await.map_err(cli_error)?;
    let id = created_id(&out)
        .ok_or_else(|| proxy::error(StatusCode::BAD_GATEWAY, format!("Apple's container CLI created the container but didn't print its ID: {}", out.trim())))?;
    Ok(proxy::json(StatusCode::CREATED, &json!({"Id": id, "Warnings": plan.warnings})))
}

/// The ID `container create` prints on its last line: one word, no spaces.
fn created_id(out: &str) -> Option<String> {
    out.lines().map(str::trim).rfind(|l| !l.is_empty()).filter(|l| !l.contains(char::is_whitespace)).map(str::to_string)
}

async fn start(target: &Arc<Target>, reference: &str) -> Reply {
    let cli = &*target.cli;
    let c = container(cli, reference).await?;
    if convert::state(&c) == "running" {
        return Ok(proxy::status(StatusCode::NOT_MODIFIED));
    }
    let id = id_of(&c).to_string();
    cli.run(vec!["start".into(), id.clone()]).await.map_err(cli_error)?;
    after_start(target, &id).await;
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

/// What Docker does as a container starts that Apple doesn't: files copied in before it started,
/// and `host.docker.internal` and `ExtraHosts` in its hosts file.
async fn after_start(target: &Arc<Target>, id: &str) {
    stream::apply_pending(target, id).await;
    let cli = &*target.cli;
    let Ok(c) = container(cli, id).await else { return };
    let lines = create::hosts_lines(&convert::extra_hosts(&c), convert::gateway(&c).as_deref());
    if lines.is_empty() {
        return;
    }
    let script = "printf '%s\\n' \"$@\" >> /etc/hosts";
    let mut args = strings(&["exec", id, "sh", "-c", script, "sh"]);
    args.extend(lines);
    let _ = cli.run(args).await;
}

fn seconds(q: &Query) -> Option<String> {
    q.get("t").or_else(|| q.get("timeout")).filter(|t| t.parse::<i64>().is_ok_and(|t| t >= 0)).cloned()
}

async fn stop(cli: &dyn Cli, reference: &str, q: &Query) -> Reply {
    let c = container(cli, reference).await?;
    if convert::state(&c) != "running" {
        return Ok(proxy::status(StatusCode::NOT_MODIFIED));
    }
    let mut args = strings(&["stop"]);
    if let Some(t) = seconds(q) {
        args.extend(["--time".into(), t]);
    }
    if let Some(signal) = q.get("signal").filter(|s| !s.is_empty() && !s.starts_with('-')) {
        args.extend(["--signal".into(), signal.clone()]);
    }
    args.push(id_of(&c).to_string());
    cli.run(args).await.map_err(cli_error)?;
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

async fn restart(target: &Arc<Target>, reference: &str, q: &Query) -> Reply {
    let cli = &*target.cli;
    let c = container(cli, reference).await?;
    let id = id_of(&c).to_string();
    if convert::state(&c) == "running" {
        stop(cli, &id, q).await?;
    }
    cli.run(vec!["start".into(), id.clone()]).await.map_err(cli_error)?;
    after_start(target, &id).await;
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

async fn kill(cli: &dyn Cli, reference: &str, q: &Query) -> Reply {
    let c = container(cli, reference).await?;
    if convert::state(&c) != "running" {
        return Err(proxy::error(StatusCode::CONFLICT, format!("Container {reference} is not running")));
    }
    let mut args = strings(&["kill"]);
    if let Some(signal) = q.get("signal").filter(|s| !s.is_empty() && !s.starts_with('-')) {
        args.extend(["--signal".into(), signal.clone()]);
    }
    args.push(id_of(&c).to_string());
    cli.run(args).await.map_err(cli_error)?;
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

async fn remove(cli: &dyn Cli, reference: &str, q: &Query) -> Reply {
    let c = container(cli, reference).await?;
    let force = proxy::flag(q, "force");
    if convert::state(&c) == "running" && !force {
        return Err(proxy::error(StatusCode::CONFLICT, format!("You cannot remove a running container {reference}. Stop the container before attempting removal or force remove")));
    }
    let id = id_of(&c).to_string();
    let mut args = strings(&["delete"]);
    if force {
        args.push("--force".into());
    }
    args.push(id.clone());
    cli.run(args).await.map_err(cli_error)?;
    stream::forget(&id);
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

async fn prune_containers(cli: &dyn Cli, q: &Query) -> Reply {
    let at = now();
    if let Some(f) = PruneFilter::parse(q, &[], at)? {
        let mut deleted = Vec::new();
        for c in containers(cli).await?.iter().filter(|c| convert::state(c) != "running") {
            let summary = convert::container_summary(c, at);
            let id = id_of(c).to_string();
            if f.matches(&summary["Labels"], summary["Created"].as_i64().unwrap_or(0)) && cli.run(vec!["delete".into(), id.clone()]).await.is_ok() {
                stream::forget(&id);
                deleted.push(id);
            }
        }
        return Ok(proxy::json(StatusCode::OK, &json!({"ContainersDeleted": deleted, "SpaceReclaimed": 0})));
    }
    let before: Vec<String> = containers(cli).await?.iter().filter(|c| convert::state(c) != "running").map(|c| id_of(c).to_string()).collect();
    cli.run(strings(&["prune"])).await.map_err(cli_error)?;
    let after = containers(cli).await?;
    let deleted: Vec<String> = before.into_iter().filter(|id| !after.iter().any(|c| id_of(c) == id)).collect();
    for id in &deleted {
        stream::forget(id);
    }
    Ok(proxy::json(StatusCode::OK, &json!({"ContainersDeleted": deleted, "SpaceReclaimed": 0})))
}

/// `ps` output as Docker's `top`: titles, then each process's columns, the last taking the rest.
pub(super) fn top_json(out: &str) -> Value {
    let mut lines = out.lines().filter(|l| !l.trim().is_empty());
    let titles: Vec<&str> = lines.next().map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let processes: Vec<Vec<String>> = lines
        .map(|line| {
            let mut columns: Vec<String> = Vec::new();
            let mut rest = line.trim_start();
            while columns.len() + 1 < titles.len() {
                let Some((column, tail)) = rest.split_once(char::is_whitespace) else { break };
                columns.push(column.to_string());
                rest = tail.trim_start();
            }
            columns.push(rest.to_string());
            columns
        })
        .collect();
    json!({"Titles": titles, "Processes": processes})
}

async fn top(cli: &dyn Cli, reference: &str) -> Reply {
    let c = container(cli, reference).await?;
    if convert::state(&c) != "running" {
        return Err(proxy::error(StatusCode::CONFLICT, format!("Container {reference} is not running")));
    }
    let out = cli.run(vec!["exec".into(), id_of(&c).into(), "ps".into(), "-ef".into()]).await.map_err(cli_error)?;
    Ok(proxy::json(StatusCode::OK, &top_json(&out)))
}

async fn commit(cli: &dyn Cli, q: &Query) -> Reply {
    let reference = q.get("container").ok_or_else(|| bad_request("The commit has no container."))?;
    let c = container(cli, reference).await?;
    let repo = q.get("repo").filter(|r| !r.is_empty()).ok_or_else(|| bad_request("Apple containers need a name for the committed image (repo)."))?;
    let tag = q.get("tag").filter(|t| !t.is_empty()).map_or("latest", String::as_str);
    let image_ref = format!("{repo}:{tag}");
    if image_ref.starts_with('-') {
        return Err(bad_request(format!("“{image_ref}” isn't an image name.")));
    }
    cli.run(vec!["commit".into(), id_of(&c).into(), image_ref.clone()]).await.map_err(cli_error)?;
    let id = image(cli, &image_ref).await.map(|(i, _)| convert::image_id(&i)).unwrap_or_default();
    Ok(proxy::json(StatusCode::CREATED, &json!({"Id": id})))
}

// ───────────── Images ─────────────

/// Docker's `reference` filter: `repo` or `repo:tag`, with `*` matching within a path part.
fn reference_matches(tags: &[Value], pattern: &str) -> bool {
    let regex = format!("^{}$", regex::escape(pattern).replace("\\*", "[^/]*"));
    let Ok(r) = regex::Regex::new(&regex) else { return false };
    tags.iter().filter_map(Value::as_str).any(|t| r.is_match(t) || r.is_match(convert::repository(t)))
}

async fn list_images(cli: &dyn Cli, q: &Query) -> Reply {
    let filters = filters(q);
    let mut items = convert::image_summaries(&images(cli).await?, arch());
    items.retain(|i| {
        filters.iter().all(|(key, values)| {
            values.is_empty()
                || match key.as_str() {
                    "reference" => values.iter().any(|p| reference_matches(i["RepoTags"].as_array().map(Vec::as_slice).unwrap_or(&[]), p)),
                    "label" => labels_match(&i["Labels"], values),
                    "dangling" => values.iter().all(|v| v == "false"),
                    _ => true,
                }
        })
    });
    items.sort_by_key(|i| std::cmp::Reverse(i["Created"].as_i64().unwrap_or(0)));
    Ok(proxy::json(StatusCode::OK, &Value::Array(items)))
}

async fn inspect_image(cli: &dyn Cli, reference: &str) -> Reply {
    let (found, tags) = image(cli, reference).await?;
    Ok(proxy::json(StatusCode::OK, &convert::image_inspect(&found, &tags, arch())))
}

async fn history(cli: &dyn Cli, reference: &str) -> Reply {
    let (found, _) = image(cli, reference).await?;
    Ok(proxy::json(StatusCode::OK, &Value::Array(convert::image_history(&found, arch()))))
}

async fn tag(cli: &dyn Cli, reference: &str, q: &Query) -> Reply {
    let (found, _) = image(cli, reference).await?;
    let repo = q.get("repo").filter(|r| !r.is_empty()).ok_or_else(|| bad_request("The tag has no repository."))?;
    let tag = q.get("tag").filter(|t| !t.is_empty()).map_or("latest", String::as_str);
    let target = format!("{repo}:{tag}");
    if target.starts_with('-') {
        return Err(bad_request(format!("“{target}” isn't an image name.")));
    }
    cli.run(vec!["image".into(), "tag".into(), convert::image_reference(&found).into(), target.clone()]).await.map_err(cli_error)?;
    stream::emit("image", "tag", &convert::image_id(&found), &[("name", &target)]);
    Ok(proxy::status(StatusCode::CREATED))
}

async fn remove_image(cli: &dyn Cli, reference: &str, q: &Query) -> Reply {
    let all = images(cli).await?;
    let found = find_image(&all, reference).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("No such image: {reference}")))?;
    let id = convert::image_id(found);
    let by_name = convert::image_reference(found) == convert::full_reference(reference);
    let references: Vec<String> = if by_name {
        vec![convert::image_reference(found).to_string()]
    } else {
        all.iter().filter(|i| convert::image_id(i) == id).map(|i| convert::image_reference(i).to_string()).collect()
    };
    let others = all.iter().filter(|i| convert::image_id(i) == id).count() - references.len();
    let mut args = strings(&["image", "delete"]);
    if proxy::flag(q, "force") {
        args.push("--force".into());
    }
    args.extend(references.iter().cloned());
    cli.run(args).await.map_err(cli_error)?;
    let mut out: Vec<Value> = references.iter().map(|r| json!({"Untagged": convert::short_reference(r)})).collect();
    if others == 0 {
        out.push(json!({"Deleted": id}));
        stream::emit("image", "delete", &id, &[]);
    }
    Ok(proxy::json(StatusCode::OK, &Value::Array(out)))
}

async fn prune_images(cli: &dyn Cli, q: &Query) -> Reply {
    let all = filters(q).get("dangling").is_some_and(|d| d.iter().any(|v| v == "false" || v == "0"));
    if let Some(f) = PruneFilter::parse(q, &["dangling"], now())? {
        let (raw, in_use) = (images(cli).await?, containers(cli).await?);
        let used = |image: &Value| {
            let digest = image.pointer("/configuration/descriptor/digest").and_then(Value::as_str);
            in_use.iter().any(|c| {
                c.pointer("/configuration/image/reference").and_then(Value::as_str) == Some(convert::image_reference(image))
                    || (digest.is_some() && c.pointer("/configuration/image/descriptor/digest").and_then(Value::as_str) == digest)
            })
        };
        let mut deleted = Vec::new();
        for summary in convert::image_summaries(&raw, arch()) {
            let tagged = summary["RepoTags"].as_array().is_some_and(|t| !t.is_empty());
            if (tagged && !all) || !f.matches(&summary["Labels"], summary["Created"].as_i64().unwrap_or(0)) {
                continue;
            }
            let id = summary["Id"].as_str().unwrap_or_default();
            let references: Vec<&Value> = raw.iter().filter(|i| convert::image_id(i) == id).collect();
            if references.iter().any(|i| used(i)) {
                continue;
            }
            for image in references {
                let reference = convert::image_reference(image);
                if cli.run(vec!["image".into(), "delete".into(), reference.into()]).await.is_ok() {
                    deleted.push(json!({"Untagged": convert::short_reference(reference)}));
                }
            }
            stream::emit("image", "delete", id, &[]);
        }
        return Ok(proxy::json(StatusCode::OK, &json!({"ImagesDeleted": deleted, "SpaceReclaimed": 0})));
    }
    let before = images(cli).await?;
    let mut args = strings(&["image", "prune"]);
    if all {
        args.push("--all".into());
    }
    cli.run(args).await.map_err(cli_error)?;
    let after = images(cli).await?;
    let deleted: Vec<Value> = before
        .iter()
        .filter(|i| !after.iter().any(|a| convert::image_reference(a) == convert::image_reference(i)))
        .map(|i| json!({"Untagged": convert::short_reference(convert::image_reference(i))}))
        .collect();
    Ok(proxy::json(StatusCode::OK, &json!({"ImagesDeleted": deleted, "SpaceReclaimed": 0})))
}

// ───────────── Networks ─────────────

fn find_network<'a>(list: &'a [Value], reference: &str) -> Option<&'a Value> {
    find(list, convert::apple_network(reference))
}

async fn list_networks(cli: &dyn Cli, q: &Query) -> Reply {
    let filters = filters(q);
    let items: Vec<Value> = networks(cli)
        .await?
        .iter()
        .map(|n| convert::network_inspect(n, &[]))
        .filter(|n| {
            filters.iter().all(|(key, values)| {
                values.is_empty()
                    || match key.as_str() {
                        "name" => values.iter().any(|v| n["Name"].as_str().unwrap_or_default().contains(v.as_str())),
                        "id" => values.iter().any(|v| n["Id"].as_str().unwrap_or_default().starts_with(v.as_str())),
                        "label" => labels_match(&n["Labels"], values),
                        "driver" => values.iter().any(|v| v == "bridge"),
                        _ => true,
                    }
            })
        })
        .collect();
    Ok(proxy::json(StatusCode::OK, &Value::Array(items)))
}

async fn inspect_network(cli: &dyn Cli, reference: &str) -> Reply {
    let (list, members) = tokio::join!(networks(cli), containers(cli));
    let list = list?;
    let network = find_network(&list, reference).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("network {reference} not found")))?;
    Ok(proxy::json(StatusCode::OK, &convert::network_inspect(network, &members.unwrap_or_default())))
}

async fn create_network(cli: &dyn Cli, req: Request<Incoming>) -> Reply {
    let body = proxy::read_json(req.into_body()).await?;
    let name = body.get("Name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or_else(|| bad_request("The network has no name."))?;
    if name.starts_with('-') || matches!(name, "bridge" | "default" | "host" | "none") {
        return Err(proxy::error(StatusCode::CONFLICT, format!("network with name {name} already exists")));
    }
    let mut warning = String::new();
    if let Some(driver) = body.get("Driver").and_then(Value::as_str).filter(|d| !d.is_empty() && *d != "bridge") {
        warning = format!("Apple containers have one kind of network; the {driver} driver was ignored.");
    }
    let mut args = strings(&["network", "create"]);
    if body.get("Internal").and_then(Value::as_bool) == Some(true) {
        args.push("--internal".into());
    }
    for (key, value) in body.get("Labels").and_then(Value::as_object).into_iter().flatten() {
        args.extend(["--label".into(), format!("{key}={}", value.as_str().unwrap_or_default())]);
    }
    let mut ignored = Vec::new();
    for config in body.pointer("/IPAM/Config").and_then(Value::as_array).into_iter().flatten() {
        if let Some(subnet) = config.get("Subnet").and_then(Value::as_str).filter(|s| !s.is_empty() && !s.starts_with('-')) {
            args.extend([if subnet.contains(':') { "--subnet-v6" } else { "--subnet" }.into(), subnet.into()]);
        }
        for (key, what) in [("Gateway", "gateway"), ("IPRange", "IP range")] {
            if config.get(key).and_then(Value::as_str).is_some_and(|v| !v.is_empty()) && !ignored.contains(&what) {
                ignored.push(what);
            }
        }
    }
    if !ignored.is_empty() {
        let (given, verb) = if ignored.len() == 1 { ("the one given", "was") } else { ("the ones given", "were") };
        let note = format!("Apple containers choose a network's {} themselves, so {given} {verb} ignored.", ignored.join(" and "));
        warning = if warning.is_empty() { note } else { format!("{warning} {note}") };
    }
    args.push(name.into());
    cli.run(args).await.map_err(cli_error)?;
    stream::emit("network", "create", name, &[("name", name)]);
    Ok(proxy::json(StatusCode::CREATED, &json!({"Id": name, "Warning": warning})))
}

async fn remove_network(cli: &dyn Cli, reference: &str) -> Reply {
    let list = networks(cli).await?;
    let network = find_network(&list, reference).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("network {reference} not found")))?;
    let name = id_of(network).to_string();
    if name == "default" {
        return Err(proxy::error(StatusCode::FORBIDDEN, "bridge is a pre-defined network and cannot be removed"));
    }
    cli.run(vec!["network".into(), "delete".into(), name.clone()]).await.map_err(cli_error)?;
    stream::emit("network", "destroy", &name, &[("name", &name)]);
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

async fn prune_networks(cli: &dyn Cli, q: &Query) -> Reply {
    if let Some(f) = PruneFilter::parse(q, &[], now())? {
        let (list, members) = (networks(cli).await?, containers(cli).await?);
        let mut deleted = Vec::new();
        for network in &list {
            let name = id_of(network).to_string();
            let n = convert::network_inspect(network, &members);
            let empty = n["Containers"].as_object().is_none_or(Map::is_empty);
            if name == "default" || !empty || !f.matches(&n["Labels"], convert::epoch(n["Created"].as_str())) {
                continue;
            }
            if cli.run(vec!["network".into(), "delete".into(), name.clone()]).await.is_ok() {
                stream::emit("network", "destroy", &name, &[("name", &name)]);
                deleted.push(name);
            }
        }
        return Ok(proxy::json(StatusCode::OK, &json!({"NetworksDeleted": deleted})));
    }
    let before: Vec<String> = networks(cli).await?.iter().map(|n| id_of(n).to_string()).collect();
    cli.run(strings(&["network", "prune"])).await.map_err(cli_error)?;
    let after = networks(cli).await?;
    let deleted: Vec<String> = before.into_iter().filter(|n| !after.iter().any(|a| id_of(a) == n)).collect();
    Ok(proxy::json(StatusCode::OK, &json!({"NetworksDeleted": deleted})))
}

/// Apple's containers join networks when they're created. Joining one they're already on, or
/// leaving one they're not on, is what Docker would do anyway; anything else can't be done.
async fn network_member(cli: &dyn Cli, network: &str, verb: &str, req: Request<Incoming>) -> Reply {
    let body = proxy::read_json(req.into_body()).await?;
    let reference = body.get("Container").and_then(Value::as_str).unwrap_or_default();
    let c = container(cli, reference).await?;
    let on = convert::network_names(&c).iter().any(|n| n == convert::apple_network(network));
    if (verb == "connect") == on {
        return Ok(proxy::status(StatusCode::OK));
    }
    Err(unsupported(format!(
        "Apple containers join networks only when they're created, so Quayside can't {verb} {reference} {} {network}. Recreate the container with the networks it needs.",
        if verb == "connect" { "to" } else { "from" }
    )))
}

// ───────────── Volumes ─────────────

async fn list_volumes(cli: &dyn Cli, q: &Query) -> Reply {
    let filters = filters(q);
    let items: Vec<Value> = volumes(cli)
        .await?
        .iter()
        .map(convert::volume_inspect)
        .filter(|v| {
            filters.iter().all(|(key, values)| {
                values.is_empty()
                    || match key.as_str() {
                        "name" => values.iter().any(|n| v["Name"].as_str().unwrap_or_default().contains(n.as_str())),
                        "label" => labels_match(&v["Labels"], values),
                        _ => true,
                    }
            })
        })
        .collect();
    Ok(proxy::json(StatusCode::OK, &json!({"Volumes": items, "Warnings": []})))
}

async fn inspect_volume(cli: &dyn Cli, name: &str) -> Reply {
    let list = volumes(cli).await?;
    let volume = list.iter().find(|v| id_of(v) == name).ok_or_else(|| proxy::error(StatusCode::NOT_FOUND, format!("get {name}: no such volume")))?;
    Ok(proxy::json(StatusCode::OK, &convert::volume_inspect(volume)))
}

async fn create_volume(cli: &dyn Cli, req: Request<Incoming>) -> Reply {
    let body = proxy::read_json(req.into_body()).await?;
    let name = match body.get("Name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        Some(name) => name.to_string(),
        None => stream::random_id(),
    };
    if name.starts_with('-') {
        return Err(bad_request(format!("“{name}” isn't a volume name.")));
    }
    let existing = volumes(cli).await?;
    if let Some(volume) = existing.iter().find(|v| id_of(v) == name) {
        return Ok(proxy::json(StatusCode::CREATED, &convert::volume_inspect(volume)));
    }
    let mut args = strings(&["volume", "create"]);
    for (key, value) in body.get("Labels").and_then(Value::as_object).into_iter().flatten() {
        args.extend(["--label".into(), format!("{key}={}", value.as_str().unwrap_or_default())]);
    }
    if let Some(size) = body.pointer("/DriverOpts/size").and_then(Value::as_str).filter(|s| !s.is_empty() && !s.starts_with('-')) {
        args.extend(["-s".into(), size.into()]);
    }
    args.push(name.clone());
    cli.run(args).await.map_err(cli_error)?;
    stream::emit("volume", "create", &name, &[]);
    let created = volumes(cli).await?;
    let volume = created.iter().find(|v| id_of(v) == name).cloned().unwrap_or_else(|| json!({"configuration": {"name": name}}));
    Ok(proxy::json(StatusCode::CREATED, &convert::volume_inspect(&volume)))
}

async fn remove_volume(cli: &dyn Cli, name: &str) -> Reply {
    let list = volumes(cli).await?;
    if !list.iter().any(|v| id_of(v) == name) {
        return Err(proxy::error(StatusCode::NOT_FOUND, format!("get {name}: no such volume")));
    }
    if containers(cli).await?.iter().any(|c| mounts_volume(c, name)) {
        return Err(proxy::error(StatusCode::CONFLICT, format!("remove {name}: volume is in use")));
    }
    cli.run(vec!["volume".into(), "delete".into(), name.into()]).await.map_err(cli_error)?;
    stream::emit("volume", "destroy", name, &[]);
    Ok(proxy::status(StatusCode::NO_CONTENT))
}

/// Docker prunes only anonymous volumes unless asked for all. Apple's containers have none, and
/// Apple's own prune takes every unused volume, so it runs only when all were asked for.
async fn prune_volumes(cli: &dyn Cli, q: &Query) -> Reply {
    let all = filters(q).get("all").is_some_and(|v| v.iter().any(|a| a == "true" || a == "1"));
    let filter = PruneFilter::parse(q, &["all"], now())?;
    if !all {
        return Ok(proxy::json(StatusCode::OK, &json!({"VolumesDeleted": [], "SpaceReclaimed": 0})));
    }
    if let Some(f) = filter {
        let (list, in_use) = (volumes(cli).await?, containers(cli).await?);
        let mut deleted = Vec::new();
        for volume in &list {
            let v = convert::volume_inspect(volume);
            let name = v["Name"].as_str().unwrap_or_default().to_string();
            if name.is_empty() || in_use.iter().any(|c| mounts_volume(c, &name)) || !f.matches(&v["Labels"], convert::epoch(v["CreatedAt"].as_str())) {
                continue;
            }
            if cli.run(vec!["volume".into(), "delete".into(), name.clone()]).await.is_ok() {
                stream::emit("volume", "destroy", &name, &[]);
                deleted.push(name);
            }
        }
        return Ok(proxy::json(StatusCode::OK, &json!({"VolumesDeleted": deleted, "SpaceReclaimed": 0})));
    }
    let before: Vec<String> = volumes(cli).await?.iter().map(|v| id_of(v).to_string()).collect();
    cli.run(strings(&["volume", "prune"])).await.map_err(cli_error)?;
    let after = volumes(cli).await?;
    let deleted: Vec<String> = before.into_iter().filter(|v| !after.iter().any(|a| id_of(a) == v)).collect();
    Ok(proxy::json(StatusCode::OK, &json!({"VolumesDeleted": deleted, "SpaceReclaimed": 0})))
}
