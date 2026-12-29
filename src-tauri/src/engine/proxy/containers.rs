//! What new containers get from Settings > Network (docs/specs/w1-proxy-engines.md).
//!
//! With **Pass the proxy to new containers** on, a container gets `HTTP_PROXY`, `HTTPS_PROXY` and
//! `NO_PROXY` in upper and lower case, without the proxy's sign-in: anyone who can inspect a
//! container can read its variables. With **Trust added certificates in new containers** on and
//! certificates added, it gets this computer's trusted roots and the added certificates as one
//! bundle, mounted read-only at `/etc/ssl/quayside/ca-bundle.crt`, with the variables that point
//! TLS clients at it. A container that sets one of these variables itself keeps its own, as with
//! the Docker CLI's `proxies` setting.
//!
//! The Run dialog, agents' `run_container`, the Compose runner and creates from Docker API clients
//! all come through here. Creating a container mustn't wait on a proxy lookup or a file, so what to
//! add is worked out when the network settings change and kept (`current`); a create only merges
//! it in.
//!
//! The bundle sits alone in a folder of its own, since WSL Containers mounts folders but not single
//! files, and mounting that folder rather than the data folder keeps the rest of Quayside's files
//! out of containers. Once the folder exists Quayside keeps the bundle current, so containers made
//! earlier see certificates added or removed later.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{Value, json};

use super::{Proxies, safe, tidy_list};
use crate::{
    engine::{Backend, EnvVar, RunSpec, VolumeSpec, model::EngineKind},
    http::{Config, route},
    locks::{LockExt, RwLockExt},
};

/// Where the bundle's folder is mounted in a container.
pub const TARGET_DIR: &str = "/etc/ssl/quayside";
pub const BUNDLE_NAME: &str = "ca-bundle.crt";
/// The bundle as containers see it.
pub const BUNDLE_PATH: &str = "/etc/ssl/quayside/ca-bundle.crt";
/// The variables that point TLS clients at the bundle: OpenSSL, Go and Ruby read `SSL_CERT_FILE`,
/// Python's requests `REQUESTS_CA_BUNDLE`, curl `CURL_CA_BUNDLE` and git `GIT_SSL_CAINFO`; Node.js
/// adds `NODE_EXTRA_CA_CERTS` to its own roots. Java keeps its own trust store.
pub const CERT_VARS: [&str; 5] = ["SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "NODE_EXTRA_CA_CERTS"];
/// The names containers reach this computer by, which never go through the proxy.
const HOST_NAMES: &str = "host.docker.internal,host.containers.internal,host.wslc.internal";

/// What new containers get under the network settings in effect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Additions {
    /// The proxy variables, without a sign-in. Empty while the switch is off or there's no proxy.
    pub proxy: Vec<(&'static str, String)>,
    /// The folder with the bundle, mounted at `TARGET_DIR`. `None` while the switch is off or no
    /// certificate is added.
    pub certificates: Option<PathBuf>,
}

impl Additions {
    pub fn is_empty(&self) -> bool {
        self.proxy.is_empty() && self.certificates.is_none()
    }
}

/// One line saying what new containers get, for an agent's approval card and an app's log.
pub fn describe(additions: &Additions) -> Option<String> {
    let proxy = additions
        .proxy
        .iter()
        .find(|(name, _)| *name == "HTTPS_PROXY" || *name == "HTTP_PROXY")
        .map(|(_, value)| value.trim_start_matches("http://").trim_start_matches("https://").to_string());
    match (proxy, &additions.certificates) {
        (Some(proxy), Some(_)) => Some(format!(
            "From Settings > Network: the proxy {proxy} in HTTP_PROXY, HTTPS_PROXY and NO_PROXY, and the added certificates, mounted read-only at {BUNDLE_PATH}."
        )),
        (Some(proxy), None) => Some(format!("From Settings > Network: the proxy {proxy} in HTTP_PROXY, HTTPS_PROXY and NO_PROXY.")),
        (None, Some(_)) => Some(format!("From Settings > Network: the added certificates, mounted read-only at {BUNDLE_PATH}.")),
        (None, None) => None,
    }
}

struct Kept {
    generation: u64,
    at: Instant,
    additions: Arc<Additions>,
}

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static KEPT: RwLock<Option<Kept>> = RwLock::new(None);

/// The folder in the data folder that holds the containers' bundle.
pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("container-certificates")
}

/// Where the bundle's folder goes, and the first look at what containers get. Once, at startup.
pub fn init(data_dir: &Path) {
    let _ = DATA_DIR.set(data_dir.to_path_buf());
    changed();
}

/// The network settings changed: works out what new containers get on a thread of its own, so the
/// next create finds it ready. Nothing until `init` names the data folder.
pub fn changed() {
    if DATA_DIR.get().is_some() {
        let _ = std::thread::Builder::new().name("container-network".into()).spawn(|| drop(refresh()));
    }
}

fn refresh() -> Arc<Additions> {
    let config = crate::http::config();
    let additions = Arc::new(compute(&config, DATA_DIR.get().map(PathBuf::as_path)));
    let mut kept = KEPT.write_safe();
    // A newer config's answer may have landed meanwhile.
    if kept.as_ref().is_none_or(|k| k.generation <= config.generation) {
        *kept = Some(Kept { generation: config.generation, at: Instant::now(), additions: additions.clone() });
    }
    additions
}

/// What new containers get now: kept per network settings, and looked up again after the proxy
/// lookup cache's five minutes in System and PAC Script modes.
pub async fn current() -> Arc<Additions> {
    let config = crate::http::config();
    if let Some(kept) = KEPT.read_safe().as_ref()
        && kept.generation == config.generation
        && (kept.at.elapsed() < route::TTL || !route::looks_up(&config))
    {
        return kept.additions.clone();
    }
    tokio::task::spawn_blocking(refresh).await.unwrap_or_default()
}

/// Works out what new containers get, and keeps the bundle current. Can wait for a proxy lookup.
fn compute(config: &Config, data_dir: Option<&Path>) -> Additions {
    let proxy = if config.settings.container_proxy { variables_for(&Proxies::from_config(config)) } else { Vec::new() };
    let certificates = data_dir.and_then(|dir| keep_bundle(config, dir));
    Additions { proxy, certificates }
}

/// The proxy variables a container gets, without the sign-in, and with the names containers reach
/// this computer by skipping the proxy.
pub fn variables_for(proxies: &Proxies) -> Vec<(&'static str, String)> {
    if proxies.is_empty() {
        return Vec::new();
    }
    let mut proxies = proxies.clone();
    proxies.no_proxy = tidy_list(&format!("{},{HOST_NAMES}", proxies.no_proxy));
    proxies.vars(None, false)
}

/// Rewrites the bundle when what's trusted changed, once its folder exists, and returns the folder
/// while new containers get it.
fn keep_bundle(config: &Config, data_dir: &Path) -> Option<PathBuf> {
    let dir = folder(data_dir);
    let wanted = config.settings.container_certificates && !config.roots.is_empty();
    if !wanted && !dir.exists() {
        return None;
    }
    let file = dir.join(BUNDLE_NAME);
    let text = config
        .bundle
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_else(|| crate::http::certs::bundle_text(&file, config.roots.iter().map(Vec::as_slice)).into_bytes());
    if std::fs::read(&file).ok().as_deref() != Some(text.as_slice())
        && let Err(e) = crate::persist::write_atomic(&file, &text)
    {
        crate::telemetry::warn("write container certificates", file.display(), &format!("Couldn't write the certificate bundle for containers: {e}"));
        return None;
    }
    wanted.then_some(dir)
}

// ───────────── Merging into a create ─────────────

/// The variables to add to a container that sets `sets` already. A container that sets either case
/// of a proxy variable keeps its own for both. `peers` (the app's other services) join `NO_PROXY`,
/// so services reach each other directly. `host` is the name the container reaches this computer
/// by (`host_name`), which stands in for a proxy on loopback: inside a container, `127.0.0.1` is
/// the container itself.
pub fn variables(additions: &Additions, peers: &[String], certificates: bool, host: Option<&str>, sets: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let extra = tidy_list(&peers.iter().filter(|p| safe(p)).cloned().collect::<Vec<_>>().join(","));
    for (name, value) in &additions.proxy {
        if sets(name) {
            continue;
        }
        let value = if name.eq_ignore_ascii_case("NO_PROXY") {
            if extra.is_empty() { value.clone() } else { format!("{value},{extra}") }
        } else {
            host.and_then(|host| reachable(value, host)).unwrap_or_else(|| value.clone())
        };
        out.push((name.to_string(), value));
    }
    if certificates {
        out.extend(CERT_VARS.iter().filter(|v| !sets(v)).map(|v| (v.to_string(), BUNDLE_PATH.to_string())));
    }
    out
}

/// The name containers on an engine reach this computer by, loopback included: Docker Desktop
/// resolves `host.docker.internal`, Quayside writes it into containers on WSL Containers
/// (`engine::hosts`), and Podman resolves `host.containers.internal`. Containers of Docker Engine in
/// a WSL distro, Apple's, and Windows containers behind Windows' NAT have no name that reaches this
/// computer's loopback.
pub fn host_name(kind: EngineKind, in_wsl: bool) -> Option<&'static str> {
    match kind {
        EngineKind::Docker if in_wsl => None,
        EngineKind::Docker | EngineKind::Wslc => Some("host.docker.internal"),
        EngineKind::Podman => Some("host.containers.internal"),
        EngineKind::Apple | EngineKind::WindowsContainers => None,
    }
}

/// A proxy's address with its loopback host swapped for `host`, or `None` when it isn't on loopback.
fn reachable(value: &str, host: &str) -> Option<String> {
    let url = reqwest::Url::parse(value).ok()?;
    if !url.host_str().is_some_and(crate::http::bypass::is_loopback) {
        return None;
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{}://{host}{port}", url.scheme()))
}

/// Whether a path in a container is the bundle's folder or inside it.
fn covers(target: &str) -> bool {
    let target = target.trim().trim_end_matches('/');
    target == TARGET_DIR || target.starts_with(&format!("{TARGET_DIR}/"))
}

/// Adds what new containers get to a spec from the Run dialog, an agent or the Compose runner.
/// Windows containers get the proxy but not the certificate bundle: they trust what Windows trusts,
/// and the bundle's Linux path means nothing in them.
pub async fn add_to_spec(spec: &mut RunSpec, backend: &Backend, peers: &[String]) {
    let additions = current().await;
    if !additions.is_empty() {
        let folders = folders_reach(backend) && backend.kind != EngineKind::WindowsContainers;
        add_to_spec_with(spec, &additions, folders, host_name(backend.kind, backend.in_wsl()), peers);
    }
}

/// `add_to_spec` with what to add given. `folders` is whether folders on this computer reach the
/// engine's containers; without that the bundle and its variables stay out. `host` is the engine's
/// `host_name`.
pub fn add_to_spec_with(spec: &mut RunSpec, additions: &Additions, folders: bool, host: Option<&str>, peers: &[String]) {
    let mount = additions.certificates.as_ref().filter(|_| folders && !spec.volumes.iter().any(|v| covers(&v.target)));
    let env = &spec.env;
    let added = variables(additions, peers, mount.is_some(), host, &|name| env.iter().any(|v| v.key.trim().eq_ignore_ascii_case(name)));
    spec.env.extend(added.into_iter().map(|(key, value)| EnvVar { key, value }));
    if let Some(dir) = mount {
        spec.volumes.push(VolumeSpec { source: dir.display().to_string(), target: TARGET_DIR.into(), read_only: true });
    }
}

/// Adds what new containers get to a Docker API create request's body, before the engine's own
/// handler reads it. Docker API clients reach Docker Engine through Quayside only when it runs in
/// a WSL distro; Docker Desktop's talk to it directly.
pub async fn add_to_body(body: &mut Value, kind: EngineKind, folders: bool) {
    let additions = current().await;
    if !additions.is_empty() {
        let source = additions.certificates.as_deref().filter(|_| folders).map(|dir| mount_source(dir, kind));
        add_to_body_with(body, &additions, source.as_deref(), host_name(kind, kind == EngineKind::Docker));
    }
}

/// The bundle's folder as the engine reads a bind mount from a Docker API client. Podman's API runs
/// inside its machine, which sees Windows' drives under `/mnt`; the others take the path as it is
/// (Docker Engine in WSL is translated with the rest of the request).
fn mount_source(dir: &Path, kind: EngineKind) -> String {
    let path = dir.display().to_string();
    if kind == EngineKind::Podman && cfg!(windows) { crate::engine::wsl_path(&path) } else { path }
}

/// `add_to_body` with what to add given; `source` is the bundle folder's path for the engine, and
/// `this_computer` the engine's `host_name`.
pub fn add_to_body_with(body: &mut Value, additions: &Additions, source: Option<&str>, this_computer: Option<&str>) {
    fn bind_covers(v: &Value) -> bool {
        v.as_str().and_then(crate::dockerapi::translate::split_bind).is_some_and(|(_, dst, _)| covers(&dst))
    }
    fn mount_covers(v: &Value) -> bool {
        v.get("Target").and_then(Value::as_str).is_some_and(covers)
    }
    let Some(map) = body.as_object_mut() else { return };
    let host = map.get("HostConfig");
    let taken = |key: &str, hit: fn(&Value) -> bool| host.and_then(|h| h.get(key)).and_then(Value::as_array).is_some_and(|items| items.iter().any(hit));
    let mount = source.filter(|_| additions.certificates.is_some() && !taken("Binds", bind_covers) && !taken("Mounts", mount_covers));
    let env: Vec<String> =
        map.get("Env").and_then(Value::as_array).map(|e| e.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let sets = |name: &str| env.iter().any(|e| e.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(name)));
    let added = variables(additions, &[], mount.is_some(), this_computer, &sets);
    if !added.is_empty() {
        let mut all: Vec<Value> = env.iter().cloned().map(Value::String).collect();
        all.extend(added.into_iter().map(|(k, v)| Value::String(format!("{k}={v}"))));
        map.insert("Env".into(), Value::Array(all));
    }
    if let Some(source) = mount {
        let host = map.entry("HostConfig").or_insert_with(|| json!({}));
        if !host.is_object() {
            *host = json!({});
        }
        let binds = host.as_object_mut().map(|h| h.entry("Binds").or_insert_with(|| json!([])));
        if let Some(binds) = binds {
            if !binds.is_array() {
                *binds = json!([]);
            }
            if let Some(list) = binds.as_array_mut() {
                list.push(Value::String(format!("{source}:{TARGET_DIR}:ro")));
            }
        }
    }
}

// ───────────── Engines on another computer ─────────────

/// How long an engine's endpoint is remembered: reading it reads Docker's config files.
const ENDPOINT_TTL: Duration = Duration::from_secs(60);

type Endpoints = HashMap<Vec<String>, (Instant, bool)>;
static REACH: Mutex<Option<Endpoints>> = Mutex::new(None);

/// Whether folders on this computer reach the engine's containers. They don't for a Docker
/// context on another computer (`ssh://`, or `tcp://` to an address that isn't this one).
pub fn folders_reach(backend: &Backend) -> bool {
    if backend.remote().is_some() {
        return false;
    }
    if backend.kind != EngineKind::Docker || backend.in_wsl() {
        return true;
    }
    if let Some((at, reach)) = REACH.lock_safe().as_ref().and_then(|m| m.get(&backend.prefix)).copied()
        && at.elapsed() < ENDPOINT_TTL
    {
        return reach;
    }
    let reach = !docker_endpoint(&backend.prefix).as_deref().is_some_and(is_remote);
    REACH.lock_safe().get_or_insert_with(HashMap::new).insert(backend.prefix.clone(), (Instant::now(), reach));
    reach
}

/// The address the Docker CLI reaches with `prefix`: its `--host`, its `--context`'s, `DOCKER_HOST`,
/// or the current context's. `None` is the CLI's default, on this computer.
pub(crate) fn docker_endpoint(prefix: &[String]) -> Option<String> {
    let flag = |names: &[&str]| prefix.windows(2).find(|w| names.contains(&w[0].as_str())).map(|w| w[1].clone());
    if let Some(host) = flag(&["--host", "-H"]) {
        return Some(host);
    }
    let context = flag(&["--context", "-c"]).or_else(|| std::env::var("DOCKER_CONTEXT").ok().filter(|c| !c.is_empty()));
    if context.is_none()
        && let Some(host) = std::env::var("DOCKER_HOST").ok().filter(|h| !h.is_empty())
    {
        return Some(host);
    }
    let config = crate::dockerapi::docker_config_dir()?;
    let context = context.or_else(|| {
        let text = std::fs::read_to_string(config.join("config.json")).ok()?;
        serde_json::from_str::<Value>(&text).ok()?.get("currentContext")?.as_str().map(str::to_string)
    })?;
    if context == "default" {
        return None;
    }
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(crate::dockerapi::context_meta_path(&config, &context)).ok()?).ok()?;
    meta.pointer("/Endpoints/docker/Host").and_then(Value::as_str).map(str::to_string)
}

/// An endpoint on another computer.
pub fn is_remote(endpoint: &str) -> bool {
    if endpoint.starts_with("ssh://") {
        return true;
    }
    let Some(rest) = endpoint.strip_prefix("tcp://").or_else(|| endpoint.strip_prefix("https://")).or_else(|| endpoint.strip_prefix("http://")) else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.strip_prefix('[').and_then(|h| h.split(']').next()).unwrap_or_else(|| host.rsplit_once(':').map_or(host, |(h, _)| h));
    !crate::http::bypass::is_loopback(host)
}

// ───────────── What Settings shows ─────────────

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SwitchLocks {
    pub proxy: bool,
    pub certificates: bool,
}

/// Settings > Network's Containers rows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContainersView {
    /// Pass the proxy to new containers.
    pub proxy: bool,
    /// Trust added certificates in new containers.
    pub certificates: bool,
    pub locks: SwitchLocks,
    /// What new containers get now, in order: the proxy variables, then the bundle's.
    pub variables: Vec<Variable>,
    /// Where the bundle is on this computer, while containers get it.
    pub bundle: Option<String>,
    /// How many certificates are added, the organization's included.
    pub added: usize,
    /// The proxy containers would get, `proxy.contoso.com:8080`, even while the switch is off.
    pub proxy_host: Option<String>,
    /// The proxy is an address on this computer, so containers get it at their engine's name for
    /// this computer (`host_name`).
    pub loopback: bool,
    /// A proxy sign-in is saved, and containers don't get it.
    pub sign_in_left_out: bool,
}

/// What Settings shows for the container switches. Can wait for a proxy lookup.
pub fn view(config: &Config, additions: &Additions) -> ContainersView {
    let proxies = Proxies::from_config(config);
    let mut variables: Vec<Variable> = additions.proxy.iter().map(|(name, value)| Variable { name: name.to_string(), value: value.clone() }).collect();
    if additions.certificates.is_some() {
        variables.extend(CERT_VARS.iter().map(|v| Variable { name: v.to_string(), value: BUNDLE_PATH.into() }));
    }
    ContainersView {
        proxy: config.settings.container_proxy,
        certificates: config.settings.container_certificates,
        locks: SwitchLocks { proxy: config.locks.container_proxy, certificates: config.locks.container_certificates },
        variables,
        bundle: additions.certificates.as_ref().map(|dir| dir.join(BUNDLE_NAME).display().to_string()),
        added: config.roots.len(),
        proxy_host: proxies.host(),
        loopback: proxies.on_loopback(),
        sign_in_left_out: !proxies.is_empty() && config.credentials().is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::settings::{Locks, Mode, NetworkSettings};

    fn additions(certificates: bool) -> Additions {
        let config = Config::new(
            NetworkSettings {
                mode: Mode::Manual,
                http_proxy: "proxy.contoso.com:8080".into(),
                bypass: ".contoso.com".into(),
                container_proxy: true,
                ..Default::default()
            },
            Some("secret".into()),
            Locks::default(),
            Vec::new(),
            None,
            &|_| None,
        );
        Additions { proxy: variables_for(&Proxies::from_config(&config)), certificates: certificates.then(|| PathBuf::from("/data/container-certificates")) }
    }

    fn env_of(spec: &RunSpec, key: &str) -> Vec<String> {
        spec.env.iter().filter(|v| v.key == key).map(|v| v.value.clone()).collect()
    }

    #[test]
    fn a_new_container_gets_the_proxy_and_the_bundle() {
        let mut spec = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut spec, &additions(true), true, None, &[]);
        assert_eq!(env_of(&spec, "HTTPS_PROXY"), ["http://proxy.contoso.com:8080"]);
        assert_eq!(env_of(&spec, "no_proxy"), ["localhost,127.0.0.1,::1,.contoso.com,host.docker.internal,host.containers.internal,host.wslc.internal"]);
        for name in CERT_VARS {
            assert_eq!(env_of(&spec, name), [BUNDLE_PATH], "{name}");
        }
        assert_eq!(spec.volumes.len(), 1);
        assert_eq!((spec.volumes[0].target.as_str(), spec.volumes[0].read_only), (TARGET_DIR, true));
        assert!(spec.env.iter().all(|v| !v.value.contains("secret")), "the proxy's sign-in never reaches a container");
    }

    #[test]
    fn what_a_container_sets_itself_is_never_overridden() {
        let mut spec = RunSpec {
            image: "alpine".into(),
            env: vec![
                EnvVar { key: "http_proxy".into(), value: "http://mine:3128".into() },
                EnvVar { key: "SSL_CERT_FILE".into(), value: "/etc/mine.pem".into() },
            ],
            ..Default::default()
        };
        add_to_spec_with(&mut spec, &additions(true), true, None, &[]);
        assert_eq!(env_of(&spec, "http_proxy"), ["http://mine:3128"]);
        assert!(env_of(&spec, "HTTP_PROXY").is_empty(), "either case of a variable keeps both cases the container's own");
        assert_eq!(env_of(&spec, "HTTPS_PROXY").len(), 1, "other variables still come");
        assert_eq!(env_of(&spec, "SSL_CERT_FILE"), ["/etc/mine.pem"]);
        assert_eq!(env_of(&spec, "CURL_CA_BUNDLE"), [BUNDLE_PATH]);
    }

    #[test]
    fn the_bundle_stays_out_where_it_cant_be_mounted() {
        let mut taken = RunSpec {
            image: "alpine".into(),
            volumes: vec![VolumeSpec { source: "certs".into(), target: "/etc/ssl/quayside/".into(), read_only: false }],
            ..Default::default()
        };
        add_to_spec_with(&mut taken, &additions(true), true, None, &[]);
        assert_eq!(taken.volumes.len(), 1);
        assert!(env_of(&taken, "SSL_CERT_FILE").is_empty(), "no variable points at a bundle that isn't there");
        let mut remote = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut remote, &additions(true), false, None, &[]);
        assert!(remote.volumes.is_empty() && env_of(&remote, "SSL_CERT_FILE").is_empty());
        assert_eq!(env_of(&remote, "HTTPS_PROXY").len(), 1, "the proxy still comes");
    }

    #[test]
    fn an_apps_services_skip_the_proxy() {
        let mut spec = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut spec, &additions(false), true, None, &["api".into(), "db".into(), "bad name".into()]);
        assert!(env_of(&spec, "NO_PROXY")[0].ends_with(",api,db"));
        assert!(spec.volumes.is_empty());
    }

    #[test]
    fn a_proxy_on_this_computer_reaches_containers_by_the_engines_name_for_it() {
        let relay = Config::new(
            NetworkSettings {
                mode: Mode::Manual,
                http_proxy: "127.0.0.1:3128".into(),
                https_proxy: "http://[::1]:3129".into(),
                container_proxy: true,
                ..Default::default()
            },
            None,
            Locks::default(),
            Vec::new(),
            None,
            &|_| None,
        );
        let relayed = Additions { proxy: variables_for(&Proxies::from_config(&relay)), certificates: None };
        let mut spec = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut spec, &relayed, true, host_name(EngineKind::Podman, false), &[]);
        assert_eq!(env_of(&spec, "http_proxy"), ["http://host.containers.internal:3128"]);
        assert_eq!(env_of(&spec, "HTTPS_PROXY"), ["http://host.containers.internal:3129"]);
        assert!(env_of(&spec, "NO_PROXY")[0].starts_with("localhost,127.0.0.1,::1,"), "addresses that skip the proxy stay as they are");

        let mut body = json!({ "Image": "alpine" });
        add_to_body_with(&mut body, &relayed, None, host_name(EngineKind::Wslc, false));
        assert!(body["Env"].as_array().unwrap().contains(&json!("HTTP_PROXY=http://host.docker.internal:3128")));

        // Docker Engine in a WSL distro has no name for this computer's loopback, and a proxy
        // elsewhere keeps its address.
        let mut in_wsl = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut in_wsl, &relayed, true, host_name(EngineKind::Docker, true), &[]);
        assert_eq!(env_of(&in_wsl, "HTTP_PROXY"), ["http://127.0.0.1:3128"]);
        let mut elsewhere = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut elsewhere, &additions(false), true, Some("host.docker.internal"), &[]);
        assert_eq!(env_of(&elsewhere, "HTTPS_PROXY"), ["http://proxy.contoso.com:8080"]);
    }

    #[test]
    fn docker_api_creates_get_the_same() {
        let mut body = json!({ "Image": "alpine", "Env": ["A=1", "NO_PROXY="], "HostConfig": { "Binds": ["C:\\src:/src"] } });
        add_to_body_with(&mut body, &additions(true), Some(r"C:\Users\me\AppData\Roaming\quayside\container-certificates"), None);
        let env: Vec<&str> = body["Env"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(env.contains(&"A=1") && env.contains(&"HTTP_PROXY=http://proxy.contoso.com:8080"));
        assert!(env.contains(&"NO_PROXY=") && !env.iter().any(|e| e.starts_with("no_proxy")), "an empty NO_PROXY is the container's own");
        assert!(env.contains(&"NODE_EXTRA_CA_CERTS=/etc/ssl/quayside/ca-bundle.crt"));
        assert_eq!(body["HostConfig"]["Binds"][1], r"C:\Users\me\AppData\Roaming\quayside\container-certificates:/etc/ssl/quayside:ro");

        let mut bare = json!({ "Image": "alpine" });
        add_to_body_with(&mut bare, &additions(true), Some("/home/me/.quayside/container-certificates"), None);
        assert_eq!(bare["HostConfig"]["Binds"], json!(["/home/me/.quayside/container-certificates:/etc/ssl/quayside:ro"]));

        let mut mounted = json!({ "Image": "alpine", "HostConfig": { "Mounts": [{ "Type": "volume", "Source": "certs", "Target": "/etc/ssl/quayside" }] } });
        add_to_body_with(&mut mounted, &additions(true), Some("/certs"), None);
        assert!(mounted["HostConfig"].get("Binds").is_none());
        assert!(!mounted["Env"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().starts_with("SSL_CERT_FILE")));
    }

    #[test]
    fn nothing_changes_while_the_switches_are_off() {
        let mut spec = RunSpec { image: "alpine".into(), ..Default::default() };
        add_to_spec_with(&mut spec, &Additions::default(), true, Some("host.docker.internal"), &["api".into()]);
        assert!(spec.env.is_empty() && spec.volumes.is_empty());
        let mut body = json!({ "Image": "alpine" });
        add_to_body_with(&mut body, &Additions::default(), Some("/certs"), None);
        assert_eq!(body, json!({ "Image": "alpine" }));
    }

    #[test]
    fn engines_on_other_computers_are_told_apart() {
        for remote in ["ssh://me@build01", "tcp://10.0.0.5:2376", "tcp://[fd00::5]:2376", "https://docker.contoso.com"] {
            assert!(is_remote(remote), "{remote}");
        }
        for local in ["unix:///var/run/docker.sock", "npipe:////./pipe/docker_engine", "tcp://127.0.0.1:2375", "tcp://localhost:2375", "tcp://[::1]:2375"] {
            assert!(!is_remote(local), "{local}");
        }
        assert_eq!(docker_endpoint(&["--host".into(), "ssh://pi".into()]).as_deref(), Some("ssh://pi"));
    }

    #[test]
    fn the_bundle_follows_whats_trusted_once_it_exists() {
        let data = std::env::temp_dir().join(format!("quayside-container-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let (root, ..) = crate::http::certs::tests::root_and_leaf("Contoso Root", "registry.test");
        let config = |on: bool, roots: Vec<Vec<u8>>| {
            Config::new(NetworkSettings { container_certificates: on, ..Default::default() }, None, Locks::default(), roots, None, &|_| None)
        };

        assert_eq!(keep_bundle(&config(true, Vec::new()), &data), None, "with nothing added there's nothing to mount");
        assert!(!folder(&data).exists());
        let dir = keep_bundle(&config(true, vec![root.der().to_vec()]), &data).expect("a folder to mount");
        let text = std::fs::read_to_string(dir.join(BUNDLE_NAME)).unwrap();
        assert!(text.ends_with(&crate::http::certs::pem(root.der())), "the added certificate comes after the system's");

        // Switched off, or the certificate removed: new containers don't get it, and the bundle
        // containers already mount drops the certificate but keeps the system's roots.
        assert_eq!(keep_bundle(&config(false, Vec::new()), &data), None);
        let after = std::fs::read_to_string(dir.join(BUNDLE_NAME)).unwrap();
        assert!(!after.contains(&crate::http::certs::pem(root.der())));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn merging_into_a_create_stays_well_under_its_budget() {
        // The spec's budget is 0.2 ms per create; merging is all a create pays once the additions
        // are kept, so it's timed here over many creates, in a debug build.
        let a = additions(true);
        let peers: Vec<String> = (0..8).map(|i| format!("service-{i}")).collect();
        let base =
            RunSpec { image: "alpine".into(), env: (0..20).map(|i| EnvVar { key: format!("VAR_{i}"), value: "x".into() }).collect(), ..Default::default() };
        let runs = 2_000;
        let started = Instant::now();
        for _ in 0..runs {
            let mut spec = base.clone();
            add_to_spec_with(&mut spec, &a, true, Some("host.docker.internal"), &peers);
            std::hint::black_box(&spec);
        }
        let each = started.elapsed() / runs;
        eprintln!("merging into a create: {each:?} each");
        // A shared CI runner's debug build can pass 0.2 ms, so the spec's budget is held with
        // QUAYSIDE_LIVE_BUDGETS set, as the live budgets are. Ten times it catches a create that
        // does far more than merge.
        let budget = if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() { Duration::from_micros(200) } else { Duration::from_millis(2) };
        assert!(each < budget, "{each:?} per create, over {budget:?}");
    }
}
