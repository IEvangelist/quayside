//! Quayside's HTTP layer. Every connection Quayside makes goes through a client from
//! `client(Purpose)`, which sets the purpose's timeouts, user agent and redirects, then applies the
//! network settings (`settings`): the proxy for each address (`route`, through the system's
//! settings in `system`), the proxy's sign-in, and certificates added alongside the system's
//! (`certs`). The tools Quayside runs get the same through their environment (`tools`).
//!
//! Response bodies are read with a size limit (`read_capped`), so a misbehaving or hostile server
//! can't make Quayside buffer an unbounded amount of memory.

pub mod bypass;
pub mod certs;
pub mod commands;
pub mod inspect;
pub mod probe;
pub mod route;
pub mod settings;
pub mod system;
pub mod tools;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use reqwest::Url;
use serde::de::DeserializeOwned;

use self::{
    route::{Fixed, Route},
    settings::{Locks, NetworkSettings},
    system::{Lookup, Source},
};
use crate::locks::LockExt;

pub const USER_AGENT: &str = concat!("Quayside/", env!("CARGO_PKG_VERSION"));

/// What a client is for, which sets its timeouts, redirects and body limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    /// A service on this computer, such as the Aspire dashboard: never through a proxy, and
    /// redirects are returned rather than followed. The time limit covers the whole request.
    Loopback(Duration),
    /// A long answer from a service on this computer, such as a model's reply or a model pull
    /// (`models`): as `Loopback`, but 2 seconds to connect and 5 minutes between reads, with no
    /// limit on the whole.
    LoopbackStream,
    /// A small API call: a registry's or GitHub's API, Docker Hub search, the update feed, an AI
    /// endpoint. The time limit covers the whole request.
    Api(Duration),
    /// Registry reads that move manifests and layers: 15 seconds to connect and 60 between
    /// reads, with no limit on the whole, since a layer can take minutes.
    Registry,
    /// Registry reads through a mirror (`engine::mirrors`): as `Registry`, but 4 seconds to
    /// connect, so a mirror that's down hands the read to the registry quickly.
    Mirror,
    /// A download: 20 seconds to connect, and a limit on the whole when there is one.
    Download(Option<Duration>),
    /// The OpenTelemetry exporter.
    Export(Duration),
    /// An alert rule's webhook (`logalerts`): 10 seconds for the whole call, and a redirect is
    /// returned rather than followed, so what the rule sends never goes anywhere it didn't name.
    Webhook,
    /// A remote MCP server (`gateway::remote`): 15 seconds to connect, the call's own limit on the
    /// whole, and a redirect is returned rather than followed, so the headers and sign-in it was
    /// given go nowhere else.
    Mcp(Duration),
}

impl Purpose {
    /// The most a response read whole may hold, for callers without a limit of their own.
    pub const fn max_body(self) -> u64 {
        match self {
            Purpose::Loopback(_) | Purpose::LoopbackStream | Purpose::Export(_) => 1 << 20,
            Purpose::Webhook => 64 << 10,
            Purpose::Api(_) => 4 << 20,
            Purpose::Mcp(_) => 16 << 20,
            Purpose::Registry | Purpose::Mirror => 64 << 20,
            Purpose::Download(_) => 1 << 30,
        }
    }

    fn builder(self) -> reqwest::ClientBuilder {
        let builder = reqwest::Client::builder().user_agent(USER_AGENT);
        match self {
            Purpose::Loopback(limit) => builder.timeout(limit).redirect(reqwest::redirect::Policy::none()).no_proxy(),
            Purpose::LoopbackStream => {
                builder.connect_timeout(Duration::from_secs(2)).read_timeout(Duration::from_secs(300)).redirect(reqwest::redirect::Policy::none()).no_proxy()
            }
            Purpose::Api(limit) | Purpose::Export(limit) => builder.timeout(limit),
            Purpose::Webhook => builder.timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()),
            Purpose::Mcp(limit) => builder.connect_timeout(Duration::from_secs(15)).timeout(limit).redirect(reqwest::redirect::Policy::none()),
            Purpose::Registry => builder.connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(60)),
            Purpose::Mirror => builder.connect_timeout(Duration::from_secs(4)).read_timeout(Duration::from_secs(60)),
            Purpose::Download(limit) => {
                let builder = builder.connect_timeout(Duration::from_secs(20));
                match limit {
                    Some(limit) => builder.timeout(limit),
                    None => builder,
                }
            }
        }
    }
}

/// Finds the proxy for one address. `system::lookup` unless a test says otherwise.
pub type Lookuper = Arc<dyn Fn(&Source, &Url) -> Lookup + Send + Sync>;

/// The network settings in effect, with everything read from them ready to use.
pub struct Config {
    pub settings: NetworkSettings,
    pub locks: Locks,
    /// Changes whenever the settings do, so cached clients and answers from before are dropped.
    pub generation: u64,
    password: Option<String>,
    /// `HTTP_PROXY` and friends, which win in System mode.
    pub env: Option<Fixed>,
    pub manual: Fixed,
    pub pac: Option<Url>,
    /// Added certificates, DER.
    pub roots: Vec<Vec<u8>>,
    /// The bundle given to tools as `SSL_CERT_FILE`, when certificates were added.
    pub bundle: Option<PathBuf>,
    pub lookup: Lookuper,
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

impl Config {
    pub fn new(
        settings: NetworkSettings,
        password: Option<String>,
        locks: Locks,
        roots: Vec<Vec<u8>>,
        bundle: Option<PathBuf>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Self {
        let manual = route::manual(&settings.http_proxy, &settings.https_proxy, &settings.bypass);
        let pac = (!settings.pac_url.is_empty()).then(|| settings::pac_url(&settings.pac_url).ok()).flatten();
        let lookup: Lookuper = Arc::new(system::lookup);
        Self {
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            env: route::from_env(env),
            manual,
            pac,
            roots,
            bundle,
            password,
            locks,
            settings,
            lookup,
        }
    }

    /// The proxy sign-in, when there's a user name and a saved password.
    pub fn credentials(&self) -> Option<(&str, &str)> {
        let password = self.password.as_deref()?;
        (!self.settings.username.is_empty()).then_some((self.settings.username.as_str(), password))
    }

    /// Applies these settings to a client: the proxy for each request (read from the settings in
    /// effect at the time when `live`, so a client kept for a while follows changes), its
    /// sign-in, and the added certificates alongside the system's.
    fn apply(self: &Arc<Config>, builder: reqwest::ClientBuilder, live: bool) -> reqwest::ClientBuilder {
        let fixed = self.clone();
        let mut proxy = reqwest::Proxy::custom(move |url| {
            let config = if live { config() } else { fixed.clone() };
            route::route(&config, url).proxy().cloned()
        });
        if let Some((user, password)) = self.credentials() {
            proxy = proxy.basic_auth(user, password);
        }
        let builder = builder.proxy(proxy);
        if self.roots.is_empty() {
            return builder;
        }
        builder.tls_certs_merge(self.roots.iter().filter_map(|der| reqwest::Certificate::from_der(der).ok()))
    }
}

static CONFIG: RwLock<Option<Arc<Config>>> = RwLock::new(None);
static CLIENTS: Mutex<Vec<(Purpose, u64, reqwest::Client)>> = Mutex::new(Vec::new());

/// The settings in effect. Before `init` (and in tests), the defaults: System mode, nothing added.
pub fn config() -> Arc<Config> {
    if let Some(config) = CONFIG.read().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
        return config.clone();
    }
    let mut slot = CONFIG.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    slot.get_or_insert_with(|| Arc::new(Config::new(NetworkSettings::default(), None, Locks::default(), Vec::new(), None, &env_var))).clone()
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn install(config: Config) -> Arc<Config> {
    let config = Arc::new(config);
    *CONFIG.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(config.clone());
    CLIENTS.lock_safe().clear();
    route::clear();
    route::clear_notes();
    // New containers get the proxy and certificates from these settings too.
    crate::engine::proxy::containers::changed();
    config
}

/// A client for `purpose`, kept and shared until the network settings change.
pub fn client(purpose: Purpose) -> reqwest::Result<reqwest::Client> {
    let config = config();
    if let Some((_, _, client)) = CLIENTS.lock_safe().iter().find(|(p, g, _)| *p == purpose && *g == config.generation) {
        return Ok(client.clone());
    }
    let client = build(purpose, &config, true)?;
    let mut clients = CLIENTS.lock_safe();
    clients.retain(|(p, g, _)| *p != purpose && *g == config.generation);
    clients.push((purpose, config.generation, client.clone()));
    Ok(client)
}

/// A client for `purpose` under `config` rather than the settings in effect: the connection test
/// uses this to try settings before they're saved.
pub fn client_for(purpose: Purpose, config: &Arc<Config>) -> reqwest::Result<reqwest::Client> {
    build(purpose, config, false)
}

fn build(purpose: Purpose, config: &Arc<Config>, live: bool) -> reqwest::Result<reqwest::Client> {
    let builder = purpose.builder();
    match purpose {
        Purpose::Loopback(_) | Purpose::LoopbackStream => builder.build(),
        _ => config.apply(builder, live).build(),
    }
}

/// Applies the network settings to a client someone else builds, such as the updater's.
pub fn configure(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    config().apply(builder, true)
}

/// Where the credential store keeps the proxy's password.
const PASSWORD: &str = "network/proxy-password";

/// Reads the network settings and added certificates at startup. The password, the policy's
/// certificate files, the tools' certificate bundle and the first proxy lookups follow on a thread
/// of their own, so a slow credential store, share or network never holds up the window.
pub fn init(data_dir: &Path) {
    let wants_password = !reload(data_dir, None).settings.username.is_empty();
    let dir = data_dir.to_path_buf();
    let _ = std::thread::Builder::new().name("network-init".into()).spawn(move || {
        let password = if wants_password { crate::ai::secrets::get_named(PASSWORD).ok().flatten() } else { None };
        let policy = read_policy_certs();
        let added = certs::trusted(&dir, &policy);
        let bundle = certs::write_bundle(&dir, &added);
        if password.is_some() || bundle.is_some() {
            reload_with(&dir, password, bundle, added);
        }
        warm();
    });
}

/// The certificates the organization's policy adds, as last read.
static POLICY_CERTS: RwLock<Vec<certs::Cert>> = RwLock::new(Vec::new());

pub fn policy_certs() -> Vec<certs::Cert> {
    POLICY_CERTS.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

fn read_policy_certs() -> Vec<certs::Cert> {
    let read = certs::from_policy(&settings::managed().certificates);
    *POLICY_CERTS.write().unwrap_or_else(std::sync::PoisonError::into_inner) = read.clone();
    read
}

/// Puts a policy read again in effect: its proxy settings and its certificates, for Quayside and
/// the tools' bundle.
pub fn policy_changed(data_dir: &Path) {
    let added = certs::trusted(data_dir, &read_policy_certs());
    let bundle = certs::write_bundle(data_dir, &added);
    reload_with(data_dir, config().password.clone(), bundle, added);
}

/// Reads the saved settings and certificates again and puts them in effect, keeping the password
/// unless `password` replaces it.
pub fn reload(data_dir: &Path, password: Option<Option<String>>) -> Arc<Config> {
    let current = config();
    let password = password.unwrap_or_else(|| current.password.clone());
    let added = certs::trusted(data_dir, &policy_certs());
    let bundle = if added.is_empty() { None } else { Some(certs::bundle_path(data_dir)).filter(|p| p.exists()).or_else(|| current.bundle.clone()) };
    reload_with(data_dir, password, bundle, added)
}

fn reload_with(data_dir: &Path, password: Option<String>, bundle: Option<PathBuf>, added: Vec<certs::Cert>) -> Arc<Config> {
    let saved = NetworkSettings::load(data_dir);
    let managed = settings::managed();
    let effective = managed.apply(saved.as_ref());
    let roots = added.into_iter().map(|c| c.der).collect();
    install(Config::new(effective, password, managed.locks(), roots, bundle, &env_var))
}

/// The addresses Settings, the connection test and Diagnostics check: Docker Hub's registry,
/// GitHub's and Quayside's update feed.
pub fn targets() -> Vec<(&'static str, &'static str, Url)> {
    let updates = crate::updates::endpoint(crate::updates::UpdateChannel::Stable, std::env::var("QUAYSIDE_UPDATE_ENDPOINT").ok().as_deref());
    [
        ("hub", "Docker Hub", "https://registry-1.docker.io/v2/".to_string()),
        ("ghcr", "GitHub Container Registry", "https://ghcr.io/v2/".to_string()),
        ("updates", "Quayside updates", updates),
    ]
    .into_iter()
    .filter_map(|(id, label, url)| Url::parse(&url).ok().map(|url| (id, label, url)))
    .collect()
}

/// Finds the proxies for the usual addresses ahead of the first request, so a slow system lookup
/// is paid for in the background.
fn warm() {
    let config = config();
    if !route::looks_up(&config) {
        return;
    }
    for (_, _, url) in targets() {
        route::route(&config, &url);
    }
}

/// The route for each of `targets`, looked up side by side, from the cache when it has them.
pub async fn routes(config: Arc<Config>) -> Vec<(&'static str, &'static str, Url, Route)> {
    let lookups: Vec<_> = targets()
        .into_iter()
        .map(|(id, label, url)| {
            let config = config.clone();
            (id, label, url.clone(), tokio::task::spawn_blocking(move || route::route(&config, &url)))
        })
        .collect();
    let mut found = Vec::with_capacity(lookups.len());
    for (id, label, url, lookup) in lookups {
        found.push((id, label, url, lookup.await.unwrap_or(Route::Direct)));
    }
    found
}

/// Puts a new password in the credential store (or forgets it) and the settings in effect.
pub fn set_password(data_dir: &Path, password: Option<&str>) -> std::io::Result<Arc<Config>> {
    match password {
        Some(p) => crate::ai::secrets::set_named(PASSWORD, p)?,
        None => crate::ai::secrets::delete_named(PASSWORD)?,
    }
    Ok(reload(data_dir, Some(password.map(str::to_string))))
}

// ───────────── Response bodies ─────────────

#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("The response was larger than {} MB.", .0.div_ceil(1 << 20))]
    TooLarge(u64),
    #[error("The response couldn't be read: {0}")]
    Json(#[from] serde_json::Error),
}

/// Reads at most `limit` bytes, rejecting a larger declared length before reading anything.
pub async fn read_capped(response: reqwest::Response, limit: u64) -> Result<Vec<u8>, BodyError> {
    read_capped_with(response, limit, |_, _| {}).await
}

/// Like `read_capped`, reporting bytes received so far and the declared total after each chunk.
pub async fn read_capped_with(mut response: reqwest::Response, limit: u64, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>, BodyError> {
    let total = response.content_length();
    if total.is_some_and(|t| t > limit) {
        return Err(BodyError::TooLarge(limit));
    }
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            return Err(BodyError::TooLarge(limit));
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    Ok(bytes)
}

pub async fn text_capped(response: reqwest::Response, limit: u64) -> Result<String, BodyError> {
    let bytes = read_capped(response, limit).await?;
    Ok(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

pub async fn json_capped<T: DeserializeOwned>(response: reqwest::Response, limit: u64) -> Result<T, BodyError> {
    Ok(serde_json::from_slice(&read_capped(response, limit).await?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(body: &'static str) -> reqwest::Response {
        ::http::Response::builder().status(200).body(body).unwrap().into()
    }

    #[tokio::test]
    async fn oversized_bodies_are_rejected() {
        assert!(matches!(read_capped(response("0123456789"), 9).await, Err(BodyError::TooLarge(9))));
        assert_eq!(read_capped(response("0123456789"), 10).await.unwrap(), b"0123456789");
    }

    #[tokio::test]
    async fn json_is_parsed_within_the_limit() {
        let value: serde_json::Value = json_capped(response(r#"{"ok":true}"#), 64).await.unwrap();
        assert_eq!(value["ok"], true);
        assert!(matches!(json_capped::<serde_json::Value>(response("not json"), 64).await, Err(BodyError::Json(_))));
    }
}
