//! Local domains with HTTPS (docs/specs/w3-local-domains.md), behind the Labs flag `local-domains`.
//! While it's on, Quayside listens on this computer's loopback addresses, on ports 80 and 443
//! (8080 and 8443 when those are taken), and opens each container that publishes a web port at a
//! name: `web.shop.localhost` for a service in an app, `shop-web-1.localhost` for any container,
//! and the names a `dev.quayside.domain` label gives. Browsers and curl send every `.localhost`
//! name to this computer themselves (RFC 6761), so nothing changes in DNS.
//!
//! - `names`: which name opens which container port.
//! - `ca`: the certificate authority, name-constrained to `.localhost`, its key in the credential
//!   store, and each name's certificate made when it's first asked for.
//! - `proxy`: the listeners and the reverse proxy.
//! - `trust`: trusting the authority on this computer, and taking that back.
//! - `hosts`: hosts-file lines for programs that don't know `.localhost`.
//!
//! The routes come from the container list the window already reads (`saw`), from the engine when
//! a container starts or stops (its event stream), and when a name doesn't answer. A container's
//! labels can't change, so each one's are read once, beside its image's (once per image), which
//! tell the labels the container set from the ones its image did. Nothing polls.

pub mod ca;
pub mod hosts;
#[cfg(test)]
mod live;
pub mod names;
pub mod proxy;
pub mod remote;
#[cfg(test)]
mod tests;
pub mod trust;

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Listener as _, Manager};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use crate::{
    endpoints::{Endpoint, Phase, Protocol, Reach, Target},
    engine::{
        Backend, ObjectType,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
    },
    features::{FeatureId, Here, Os},
    locks::LockExt,
    persist,
    state::AppState,
};

/// Sent to the window with the new status whenever the listeners, the authority, its trust or the
/// names change.
pub const EVENT: &str = "local-domains-changed";
const FILE: &str = "local-domains.json";
/// The authority's certificate as a file, for the commands that take one.
const PEM_FILE: &str = "local-domains-ca.pem";
/// The ports each listener tries, in order.
const HTTP_PORTS: [u16; 2] = [80, 8080];
const HTTPS_PORTS: [u16; 2] = [443, 8443];
/// A name that doesn't answer reads the containers again, at most this often.
const REFRESH_GAP: Duration = Duration::from_secs(2);
/// Engine events settle for this long before the containers are read, so an app's start reads once.
const SETTLE: Duration = Duration::from_millis(400);
/// The most containers whose labels are read at once, and in one go.
const INSPECT_AT_ONCE: usize = 4;
const MAX_INSPECT: usize = 64;
/// Container events that can change a name's port: everything that starts, stops or renames one.
const CHANGES: [&str; 13] = ["start", "restart", "die", "died", "stop", "kill", "destroy", "remove", "rename", "pause", "unpause", "cleanup", "update"];

/// What `local-domains.json` holds. The authority's key isn't here: it's in the credential store.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    #[serde(default)]
    pub authority: Option<ca::Saved>,
    /// When Quayside last added the authority to this computer's trusted roots.
    #[serde(default)]
    pub trusted_ms: Option<i64>,
}

// ───────────── What the window, agents and the command line read ─────────────

/// A port a listener couldn't use, and why, in words.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    pub port: u16,
    pub taken: proxy::Taken,
    pub reason: String,
}

/// One listener: HTTP or HTTPS.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listener {
    /// The port it listens on, or none when it doesn't.
    pub port: Option<u16>,
    /// The port it wants: 80 or 443.
    pub wanted: u16,
    /// It listens on [::1] as well as 127.0.0.1.
    pub ipv6: bool,
    pub skipped: Vec<Skip>,
}

impl Listener {
    fn idle(wanted: u16) -> Listener {
        Listener { port: None, wanted, ipv6: false, skipped: Vec::new() }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AuthorityView {
    /// `Quayside local domains 1a2b3c4d`.
    pub name: String,
    pub sha256: String,
    pub created_ms: i64,
    pub not_after_ms: i64,
    /// Its certificate, PEM. It's public.
    pub certificate: String,
    /// Where the certificate's file is, for the commands that take one.
    pub path: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RouteView {
    #[serde(flatten)]
    pub route: names::Route,
    /// The address that opens it, or none for a wildcard.
    pub url: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The flag, after the policy and `QUAYSIDE_FEATURES`.
    pub on: bool,
    /// The listeners and the authority are being set up.
    pub starting: bool,
    pub os: Os,
    pub http: Listener,
    pub https: Listener,
    /// The authority, while there is one. While the flag is off, the one Quayside saved, so it
    /// can still be removed.
    pub authority: Option<AuthorityView>,
    /// Why there's no authority, or why it can't be used.
    pub authority_problem: Option<String>,
    /// This computer's own verifier accepts the names' certificates.
    pub trusted: bool,
    /// What Trust does here, and what Remove does.
    pub trust: Option<trust::Plan>,
    pub untrust: Option<trust::Plan>,
    /// Plain HTTP answers with a redirect to HTTPS.
    pub redirects: bool,
    pub engine: Option<EngineKind>,
    /// Why names can't open the active engine's containers, when they can't.
    pub unsupported: Option<String>,
    pub routes: Vec<RouteView>,
    /// On a remote engine: names whose container's port isn't forwarded here yet.
    pub waiting: Vec<remote::Waiting>,
    pub conflicts: Vec<names::Conflict>,
    pub problems: Vec<names::Problem>,
    /// Requests passed to containers since Quayside started listening.
    pub forwarded: u64,
    /// Linux: the command that lets Quayside listen on ports 80 and 443, when it couldn't.
    pub capability: Option<String>,
}

// ───────────── State ─────────────

struct Running {
    http: Listener,
    https: Listener,
    http_cancel: CancellationToken,
    https_cancel: Option<CancellationToken>,
    follow: CancellationToken,
}

#[derive(Default)]
struct Inner {
    running: Option<Running>,
    authority: Option<Arc<ca::Authority>>,
    authority_problem: Option<String>,
    trusted: bool,
    starting: bool,
    unsupported: Option<String>,
    /// A remote engine's names whose ports aren't forwarded here.
    waiting: Vec<remote::Waiting>,
    /// A fingerprint of the container list the routes were last built from.
    seen: u64,
}

struct Domains {
    inner: Mutex<Inner>,
    shared: Arc<proxy::Shared>,
    /// What each container's labels say once its image's are taken out, by ID: they can't change,
    /// so each container is read once.
    labels: Mutex<HashMap<String, names::Labels>>,
    /// Starting, stopping and changing the authority happen one at a time.
    lifecycle: tokio::sync::Mutex<()>,
    last_refresh: Mutex<Option<Instant>>,
    /// Each build of the routes takes a number; only the newest one's routes are kept.
    builds: AtomicU64,
    /// The signature of the routes last sent to the window.
    sent: AtomicU64,
}

static APP: OnceLock<AppHandle> = OnceLock::new();
static DIR: OnceLock<PathBuf> = OnceLock::new();
static DOMAINS: LazyLock<Domains> = LazyLock::new(|| Domains {
    inner: Mutex::new(Inner::default()),
    shared: proxy::Shared::new(Arc::new(ca::Resolver::default()), Box::new(refresh_soon)),
    labels: Mutex::new(HashMap::new()),
    lifecycle: tokio::sync::Mutex::new(()),
    last_refresh: Mutex::new(None),
    builds: AtomicU64::new(0),
    sent: AtomicU64::new(0),
});

fn enabled() -> bool {
    crate::features::enabled(FeatureId::LocalDomains)
}

fn data_dir() -> PathBuf {
    DIR.get().cloned().or_else(crate::home::dir).unwrap_or_else(std::env::temp_dir)
}

fn refuse() -> EngineResult<()> {
    if enabled() { Ok(()) } else { Err(EngineError::Unsupported(crate::features::refusal(FeatureId::LocalDomains))) }
}

/// Starts with Quayside when the flag is on, and follows it from then on.
pub fn init(app: &AppHandle, data_dir: &Path) {
    let _ = APP.set(app.clone());
    let _ = DIR.set(data_dir.to_path_buf());
    let mut changes = crate::features::subscribe();
    tauri::async_runtime::spawn(async move {
        let mut was = enabled();
        if was {
            start().await;
        }
        while changes.changed().await.is_ok() {
            let on = enabled();
            if on == was {
                continue;
            }
            was = on;
            if on { start().await } else { stop().await }
        }
    });
    // Another engine has other containers.
    app.listen_any(crate::state::EVENT_ACTIVE, |_| refresh_now());
}

/// Stops listening as Quayside closes.
pub fn shut_down() {
    if let Some(running) = DOMAINS.inner.lock_safe().running.take() {
        cancel(&running);
    }
}

fn cancel(running: &Running) {
    running.http_cancel.cancel();
    if let Some(https) = &running.https_cancel {
        https.cancel();
    }
    running.follow.cancel();
}

fn emit() {
    if let Some(app) = APP.get() {
        let _ = app.emit(EVENT, status());
    }
}

/// The authority Quayside saved and the key in `keys`, or a new one when there's none, its key is
/// gone or it has run out. A key that can't be read is a problem to show, never a reason to make
/// another: the one this computer trusts would be left behind.
fn open_or_create(dir: &Path, keys: &dyn ca::KeyStore, now_ms: i64) -> Result<ca::Authority, String> {
    let path = dir.join(FILE);
    let mut store: Store = persist::load_json(&path).unwrap_or_default();
    if let Some(saved) = store.authority.clone().filter(|s| s.not_after_ms > now_ms + 86_400_000)
        && let Some(authority) = ca::open(saved, keys, now_ms)?
    {
        write_pem(dir, &authority.saved.certificate);
        return Ok(authority);
    }
    let authority = ca::create(keys, now_ms)?;
    store.authority = Some(authority.saved.clone());
    store.trusted_ms = None;
    persist::write_json(&path, &store).map_err(|e| format!("Quayside couldn't save local-domains.json: {e}"))?;
    write_pem(dir, &authority.saved.certificate);
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "local_domains.authority",
        format_args!("Made the certificate authority {}", authority.saved.common_name()),
        &[],
    );
    Ok(authority)
}

fn write_pem(dir: &Path, pem: &str) -> PathBuf {
    let path = dir.join(PEM_FILE);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(pem) {
        let _ = persist::write_atomic(&path, pem.as_bytes());
    }
    path
}

async fn load_authority() -> (Option<Arc<ca::Authority>>, Option<String>) {
    let dir = data_dir();
    match tokio::task::spawn_blocking(move || open_or_create(&dir, &ca::Keyring, ca::now_ms())).await {
        Ok(Ok(authority)) => (Some(Arc::new(authority)), None),
        Ok(Err(problem)) => (None, Some(problem)),
        Err(e) => (None, Some(e.to_string())),
    }
}

async fn is_trusted(authority: &Option<Arc<ca::Authority>>) -> bool {
    let Some(authority) = authority.clone() else { return false };
    tokio::task::spawn_blocking(move || trust::trusted(&authority)).await.unwrap_or(false)
}

/// Each port a listener skipped, with the program that holds it when the system says.
async fn explain(skipped: Vec<proxy::Skipped>) -> Vec<Skip> {
    let ports: Vec<u16> = skipped.iter().map(|s| s.port).collect();
    let holders = crate::endpoints::owners::owners(&ports).await.unwrap_or_default();
    let me = std::process::id();
    skipped
        .into_iter()
        .map(|s| {
            let holder = holders.iter().find(|o| o.port == s.port && o.protocol == Protocol::Tcp && o.pid != Some(me) && o.process.is_some());
            let port = s.port;
            let reason = match (s.taken, holder) {
                (proxy::Taken::InUseIpv6, Some(o)) => format!("{} holds port {port} at [::1], where browsers look first", program(o)),
                (_, Some(o)) => format!("{} holds port {port}", program(o)),
                (proxy::Taken::InUseIpv6, None) => format!("Another program holds port {port} at [::1], where browsers look first"),
                (proxy::Taken::InUse, None) => format!("Another program holds port {port}"),
                (proxy::Taken::NotAllowed, None) if Here::NOW.os == Os::Linux && port < 1024 => {
                    format!("Linux lets only programs with the CAP_NET_BIND_SERVICE capability use port {port}")
                }
                (proxy::Taken::NotAllowed, None) => {
                    format!("The system doesn't let Quayside listen on port {port}: another program may hold it, or Windows reserved it")
                }
                (proxy::Taken::Failed, None) => format!("Port {port}: {}", s.detail),
            };
            Skip { port, taken: s.taken, reason }
        })
        .collect()
}

fn program(o: &crate::endpoints::owners::Owner) -> String {
    let name = o.process.clone().unwrap_or_else(|| "A program".into());
    match o.pid {
        Some(pid) => format!("{name} (PID {pid})"),
        None => name,
    }
}

fn listener(wanted: u16, pair: Option<&proxy::Pair>, skipped: Vec<Skip>) -> Listener {
    Listener { port: pair.map(|p| p.port), wanted, ipv6: pair.is_some_and(proxy::Pair::ipv6), skipped }
}

/// Listens for HTTPS with `authority`, when it can. Returns the listener and what stops it.
async fn open_https(authority: &Arc<ca::Authority>) -> (Listener, Option<CancellationToken>) {
    DOMAINS.shared.resolver.set(Some(authority.clone()));
    let tls = match proxy::tls_config(DOMAINS.shared.resolver.clone()) {
        Ok(tls) => tls,
        Err(e) => return (Listener { skipped: vec![Skip { port: 443, taken: proxy::Taken::Failed, reason: e }], ..Listener::idle(443) }, None),
    };
    let (pair, skipped) = proxy::bind_pair(&HTTPS_PORTS);
    let skipped = explain(skipped).await;
    let view = listener(443, pair.as_ref(), skipped);
    let cancel = pair.map(|pair| {
        let cancel = CancellationToken::new();
        proxy::serve(pair, DOMAINS.shared.clone(), Some(tls), cancel.clone());
        cancel
    });
    (view, cancel)
}

async fn start() {
    let _lifecycle = DOMAINS.lifecycle.lock().await;
    if DOMAINS.inner.lock_safe().running.is_some() {
        return;
    }
    DOMAINS.inner.lock_safe().starting = true;
    emit();
    let (authority, problem) = load_authority().await;
    let trusted = is_trusted(&authority).await;

    let (http_pair, http_skipped) = proxy::bind_pair(&HTTP_PORTS);
    let http = listener(80, http_pair.as_ref(), explain(http_skipped).await);
    let http_cancel = CancellationToken::new();
    if let Some(pair) = http_pair {
        proxy::serve(pair, DOMAINS.shared.clone(), None, http_cancel.clone());
    }
    let (https, https_cancel) = match &authority {
        Some(authority) => open_https(authority).await,
        None => (Listener::idle(443), None),
    };
    DOMAINS.shared.set_ports(http.port, https.port);
    DOMAINS.shared.set_redirect(trusted);
    let follow = CancellationToken::new();
    follow_events(follow.clone());
    let said = format!(
        "Local domains listen on {} for HTTP and {} for HTTPS",
        http.port.map_or("no port".to_string(), |p| format!("port {p}")),
        https.port.map_or("no port".to_string(), |p| format!("port {p}"))
    );
    {
        let mut inner = DOMAINS.inner.lock_safe();
        inner.running = Some(Running { http, https, http_cancel, https_cancel, follow });
        inner.authority = authority;
        inner.authority_problem = problem;
        inner.trusted = trusted;
        inner.starting = false;
        inner.seen = 0;
    }
    crate::telemetry::event(crate::telemetry::Level::Info, "local_domains.started", said, &[]);
    emit();
    refresh().await;
}

async fn stop() {
    let _lifecycle = DOMAINS.lifecycle.lock().await;
    let running = DOMAINS.inner.lock_safe().running.take();
    let Some(running) = running else { return };
    cancel(&running);
    let shared = &DOMAINS.shared;
    shared.set_table(names::Table::default());
    shared.resolver.set(None);
    shared.set_ports(None, None);
    shared.set_redirect(false);
    DOMAINS.labels.lock_safe().clear();
    {
        let mut inner = DOMAINS.inner.lock_safe();
        *inner = Inner::default();
    }
    crate::telemetry::event(crate::telemetry::Level::Info, "local_domains.stopped", "Local domains stopped listening", &[]);
    emit();
}

fn running() -> bool {
    DOMAINS.inner.lock_safe().running.is_some()
}

// ───────────── Routes ─────────────

/// Reads the routes again soon, after a name didn't answer: at most once every two seconds.
fn refresh_soon() {
    {
        let mut last = DOMAINS.last_refresh.lock_safe();
        if last.is_some_and(|at| at.elapsed() < REFRESH_GAP) {
            return;
        }
        *last = Some(Instant::now());
    }
    refresh_now();
}

fn refresh_now() {
    if running() {
        tauri::async_runtime::spawn(refresh());
    }
}

/// A remote engine's forwards changed: its names follow them.
pub fn forwards_changed() {
    let remote = APP.get().and_then(|app| app.try_state::<AppState>()).and_then(|state| state.active()).is_some_and(|a| a.remote.is_some());
    if remote {
        refresh_now();
    }
}

/// Reads the active engine's containers and builds the routes from them.
async fn refresh() {
    let Some(state) = APP.get().and_then(|app| app.try_state::<AppState>()) else { return };
    let Some(active) = state.active() else {
        publish(DOMAINS.builds.fetch_add(1, Ordering::SeqCst) + 1, names::Table::default(), None, Vec::new());
        return;
    };
    let Ok(backend) = state.backend_for(active.kind) else { return };
    if let Ok(list) = backend.containers().await {
        apply(Some(&backend), active.kind, active.remote.as_ref(), &list).await;
    }
}

/// Builds the routes for `engine` from the window's container list, without asking the engine for
/// anything but the labels of containers it hasn't seen. Called for every list the window reads.
pub fn saw(engine: EngineKind, list: &[Container]) {
    if !running() {
        return;
    }
    let Some(state) = APP.get().and_then(|app| app.try_state::<AppState>()) else { return };
    let Some(active) = state.active().filter(|a| a.kind == engine) else { return };
    let seen = fingerprint(list);
    {
        let mut inner = DOMAINS.inner.lock_safe();
        if inner.seen == seen && DOMAINS.shared.table().engine == Some(engine) {
            return;
        }
        inner.seen = seen;
    }
    let Ok(backend) = state.backend_for(engine) else { return };
    let list = list.to_vec();
    tauri::async_runtime::spawn(async move { apply(Some(&backend), engine, active.remote.as_ref(), &list).await });
}

/// What the routes depend on in a container list.
fn fingerprint(list: &[Container]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for c in list.iter().filter(|c| c.state == ContainerState::Running) {
        (&c.id, &c.name, &c.compose_project, &c.compose_service).hash(&mut hasher);
        for p in &c.ports {
            (&p.host_ip, p.host_port, p.container_port, &p.protocol).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// A container's or an image's labels in its inspect output, from any engine's shape.
fn labels_in(inspected: &serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    ["/Config/Labels", "/configuration/labels", "/Labels"]
        .iter()
        .find_map(|at| inspected.pointer(at).and_then(serde_json::Value::as_object))
        .cloned()
        .unwrap_or_default()
}

/// The image a container's inspect output says it runs: its ID where the engine gives one.
fn image_of(inspected: &serde_json::Value) -> Option<String> {
    ["/Image", "/configuration/image/descriptor/digest", "/configuration/image/reference", "/Config/Image"]
        .iter()
        .find_map(|at| inspected.pointer(at).and_then(serde_json::Value::as_str).filter(|s| !s.is_empty()))
        .map(str::to_string)
}

/// The `dev.quayside.domain` label in a container's inspect output, from any engine's shape.
#[cfg(test)]
fn label_in(inspected: &serde_json::Value) -> Option<String> {
    labels_in(inspected).get(names::LABEL).and_then(serde_json::Value::as_str).map(|value| value.chars().take(1024).collect())
}

/// An image's labels, read once however many containers run it.
type ImageLabels = Arc<tokio::sync::OnceCell<Option<serde_json::Map<String, serde_json::Value>>>>;

/// What a container's labels say once its image's are taken out. None when either couldn't be
/// read; it's asked again next time.
async fn read_labels(backend: &Backend, id: &str, images: &Mutex<HashMap<String, ImageLabels>>) -> Option<names::Labels> {
    let inspected = backend.inspect(ObjectType::Container, id).await.ok()?;
    let own = labels_in(&inspected);
    let image = image_of(&inspected)?;
    let cell = images.lock_safe().entry(image.clone()).or_default().clone();
    let read = cell.get_or_init(|| async { backend.inspect(ObjectType::Image, &image).await.ok().map(|v| labels_in(&v)) }).await;
    Some(names::own_labels(&own, read.as_ref()?))
}

/// The space Parallel stacks names each of `engine`'s stacks under, by project, from Quayside's
/// own records rather than anything a container says.
async fn stack_spaces(engine: EngineKind) -> HashMap<String, String> {
    let dir = data_dir();
    tokio::task::spawn_blocking(move || crate::stacks::domain_spaces(&dir, engine)).await.unwrap_or_default()
}

async fn apply(backend: Option<&Backend>, engine: EngineKind, remote: Option<&crate::engine::remote::RemoteRef>, list: &[Container]) {
    let build = DOMAINS.builds.fetch_add(1, Ordering::SeqCst) + 1;
    let unknown: Vec<String> = {
        let labels = DOMAINS.labels.lock_safe();
        list.iter()
            .filter(|c| c.state == ContainerState::Running && c.ports.iter().any(|p| p.host_port.is_some()) && !labels.contains_key(&c.id))
            .map(|c| c.id.clone())
            .take(MAX_INSPECT)
            .collect()
    };
    if let Some(backend) = backend {
        let images: Arc<Mutex<HashMap<String, ImageLabels>>> = Arc::default();
        for chunk in unknown.chunks(INSPECT_AT_ONCE) {
            let mut asks = tokio::task::JoinSet::new();
            for id in chunk {
                let (backend, id, images) = (backend.clone(), id.clone(), images.clone());
                asks.spawn(async move {
                    let labels = read_labels(&backend, &id, &images).await;
                    (id, labels)
                });
            }
            for (id, labels) in asks.join_all().await {
                // A container that couldn't be read is asked again next time.
                if let Some(labels) = labels {
                    DOMAINS.labels.lock_safe().insert(id, labels);
                }
            }
        }
    }
    let labels: HashMap<String, names::Labels> = {
        let mut cache = DOMAINS.labels.lock_safe();
        cache.retain(|id, _| list.iter().any(|c| &c.id == id));
        cache.clone()
    };
    match remote {
        // A remote engine's names go through its ports' forwards here. Its stacks aren't in this
        // computer's records, so none of their spaces apply.
        Some(remote) => {
            let known = names::Known { labels, stacks: HashMap::new() };
            let (table, waiting) = remote::table(engine, list, &known, &crate::engine::remote::ports::forwards_of(&remote.id));
            publish(build, table, None, waiting);
        }
        None => {
            let stacks = if labels.values().any(|l| l.compose) { stack_spaces(engine).await } else { HashMap::new() };
            publish(build, names::build(Some(engine), list, &names::Known { labels, stacks }), None, Vec::new());
        }
    }
}

/// Keeps `table` unless a newer build has started since `build` did, and tells the window when
/// the names changed.
fn publish(build: u64, table: names::Table, unsupported: Option<String>, waiting: Vec<remote::Waiting>) {
    if DOMAINS.builds.load(Ordering::SeqCst) != build || !running() {
        return;
    }
    let waits = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for w in &waiting {
            (&w.name, &w.container_id, w.container_port).hash(&mut hasher);
        }
        hasher.finish()
    };
    let signature = table.signature() ^ unsupported.as_ref().map_or(0, |u| u.len() as u64) ^ waits.rotate_left(1);
    DOMAINS.shared.set_table(table);
    {
        let mut inner = DOMAINS.inner.lock_safe();
        inner.unsupported = unsupported;
        inner.waiting = waiting;
    }
    if DOMAINS.sent.swap(signature, Ordering::SeqCst) != signature {
        emit();
    }
}

/// Follows the engine's events while the proxy runs: a container that starts, stops or goes away
/// reads the routes again once things settle. No timer runs between events.
fn follow_events(cancel: CancellationToken) {
    let mut events = crate::mcp::events::subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let event = tokio::select! {
                () = cancel.cancelled() => return,
                event = events.recv() => event,
            };
            match event {
                Ok(e) if e.object_type.eq_ignore_ascii_case("container") && CHANGES.contains(&e.action.split(':').next().unwrap_or_default().trim()) => {}
                Ok(_) => continue,
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
            let settle = tokio::time::sleep(SETTLE);
            tokio::pin!(settle);
            loop {
                tokio::select! {
                    () = &mut settle => break,
                    () = cancel.cancelled() => return,
                    event = events.recv() => if matches!(event, Err(RecvError::Closed)) { return },
                }
            }
            refresh().await;
        }
    });
}

// ───────────── Status ─────────────

fn authority_view(saved: &ca::Saved, path: &Path) -> AuthorityView {
    let der = crate::http::certs::parse_file(saved.certificate.as_bytes()).ok().and_then(|mut f| (!f.is_empty()).then(|| f.remove(0))).unwrap_or_default();
    AuthorityView {
        name: saved.common_name(),
        sha256: ca::sha256(&der),
        created_ms: saved.created_ms,
        not_after_ms: saved.not_after_ms,
        certificate: saved.certificate.clone(),
        path: path.display().to_string(),
    }
}

/// Where everything stands, as the window, agents and `quayside domains` read it.
pub fn status() -> Status {
    let dir = data_dir();
    let pem = dir.join(PEM_FILE);
    let os = Here::NOW.os;
    let shared = &DOMAINS.shared;
    let table = shared.table();
    let inner = DOMAINS.inner.lock_safe();
    let saved = match &inner.authority {
        Some(authority) => Some(authority.saved.clone()),
        None if inner.running.is_none() => persist::load_json::<Store>(&dir.join(FILE)).and_then(|s| s.authority),
        None => None,
    };
    let plans = saved.as_ref().map(|s| {
        let tools = if os == Os::Linux { trust::LinuxTools::here() } else { trust::LinuxTools::default() };
        (trust::plan(trust::Action::Trust, os, &pem, &s.common_name(), tools), trust::plan(trust::Action::Untrust, os, &pem, &s.common_name(), tools))
    });
    let (http, https) = match &inner.running {
        Some(r) => (r.http.clone(), r.https.clone()),
        None => (Listener::idle(80), Listener::idle(443)),
    };
    let low_ports = os == Os::Linux && http.skipped.iter().chain(&https.skipped).any(|s| s.taken == proxy::Taken::NotAllowed && s.port < 1024);
    let capability = low_ports.then(capability_command).flatten();
    Status {
        on: enabled(),
        starting: inner.starting,
        os,
        http,
        https,
        authority: saved.as_ref().map(|s| authority_view(s, &pem)),
        authority_problem: inner.authority_problem.clone(),
        trusted: inner.trusted,
        trust: plans.as_ref().map(|p| p.0.clone()),
        untrust: plans.map(|p| p.1),
        redirects: shared.redirects(),
        engine: table.engine,
        unsupported: inner.unsupported.clone(),
        routes: table.routes.iter().map(|r| RouteView { route: r.clone(), url: shared.url(&r.name).filter(|_| !r.name.starts_with("*.")) }).collect(),
        waiting: inner.waiting.clone(),
        conflicts: table.conflicts.clone(),
        problems: table.problems.clone(),
        forwarded: shared.forwarded.load(Ordering::Relaxed),
        capability,
    }
}

/// Linux: the command that gives this Quayside the right to listen on ports below 1024. None in a
/// Flatpak, whose sandbox keeps that right from any program.
fn capability_command() -> Option<String> {
    if std::env::var_os("FLATPAK_ID").is_some() {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    Some(format!("sudo setcap cap_net_bind_service=+ep '{}'", exe.display().to_string().replace('\'', r"'\''")))
}

/// The proxy's own ports, for the Ports page, `list_endpoints` and `quayside ports`.
pub fn endpoints() -> Vec<Endpoint> {
    let inner = DOMAINS.inner.lock_safe();
    let Some(running) = &inner.running else { return Vec::new() };
    let names = DOMAINS.shared.table().routes.len();
    [(running.http.port, false), (running.https.port, true)]
        .into_iter()
        .filter_map(|(port, https)| {
            let port = port?;
            let (address, _, check) = crate::endpoints::address(Some("127.0.0.1"), port);
            Some(Endpoint {
                id: format!("domains:{}", if https { "https" } else { "http" }),
                address,
                host_ip: Some(Ipv4Addr::LOCALHOST.to_string()),
                host_port: port,
                protocol: Protocol::Tcp,
                reach: Reach::ThisComputer,
                phase: Phase::Live,
                target: Target::Domains { names, https, port },
                engine: None,
                check,
                remote: None,
            })
        })
        .collect()
}

/// Adds the proxy's ports to a list of endpoints, in port order.
pub fn add_endpoints(list: &mut Vec<Endpoint>) {
    let mine = endpoints();
    if mine.is_empty() {
        return;
    }
    list.extend(mine);
    list.sort_by(|a, b| (a.host_port, a.protocol, &a.id).cmp(&(b.host_port, b.protocol, &b.id)));
}

// ───────────── Commands ─────────────

/// Where local domains stand. `check` asks this computer again whether it trusts the authority,
/// and reads the containers again: Check Again, after running Linux's commands.
#[crate::telemetry::command]
pub async fn local_domains_status(check: Option<bool>) -> Status {
    if check.unwrap_or(false) && running() {
        let authority = DOMAINS.inner.lock_safe().authority.clone();
        let trusted = is_trusted(&authority).await;
        DOMAINS.inner.lock_safe().trusted = trusted;
        DOMAINS.shared.set_redirect(trusted);
        refresh().await;
    }
    status()
}

/// Trusts the authority on this computer, as the window's confirmation showed: Windows' trusted
/// roots for this account, or the login keychain on macOS. The system asks first.
#[crate::telemetry::command]
pub async fn local_domains_trust() -> EngineResult<Status> {
    refuse()?;
    let authority =
        DOMAINS.inner.lock_safe().authority.clone().ok_or_else(|| EngineError::InvalidInput("There's no certificate authority to trust yet.".into()))?;
    let dir = data_dir();
    let pem = write_pem(&dir, &authority.saved.certificate);
    let os = Here::NOW.os;
    let plan = trust::plan(trust::Action::Trust, os, &pem, &authority.saved.common_name(), trust::LinuxTools::here());
    if !plan.runs {
        return Err(EngineError::InvalidInput(
            "Quayside can't change Linux's certificate stores itself. Run the commands it shows, then select Check Again.".into(),
        ));
    }
    let result = trust::carry_out_here(plan, authority.der().to_vec()).await;
    crate::telemetry::outcome("local_domains.trusted", "Trust the local certificate authority", &[], &result);
    result.map_err(EngineError::InvalidInput)?;
    let path = dir.join(FILE);
    let mut store: Store = persist::load_json(&path).unwrap_or_default();
    store.trusted_ms = Some(ca::now_ms());
    let _ = persist::write_json(&path, &store);
    let trusted = is_trusted(&Some(authority)).await;
    DOMAINS.inner.lock_safe().trusted = trusted;
    DOMAINS.shared.set_redirect(trusted);
    emit();
    Ok(status())
}

/// Takes the authority out of this computer's trusted roots (the system asks first), then deletes
/// its key from the credential store and its certificate from the data folder. HTTPS stops until
/// a new authority is made; names keep working over HTTP.
#[crate::telemetry::command]
pub async fn local_domains_remove_authority() -> EngineResult<Status> {
    let _lifecycle = DOMAINS.lifecycle.lock().await;
    let dir = data_dir();
    let path = dir.join(FILE);
    let mut store: Store = persist::load_json(&path).unwrap_or_default();
    let Some(saved) = store.authority.clone() else { return Ok(status()) };
    let der = crate::http::certs::parse_file(saved.certificate.as_bytes()).ok().and_then(|mut f| (!f.is_empty()).then(|| f.remove(0))).unwrap_or_default();
    let pem = write_pem(&dir, &saved.certificate);
    let plan = trust::plan(trust::Action::Untrust, Here::NOW.os, &pem, &saved.common_name(), trust::LinuxTools::here());
    if plan.runs {
        let result = trust::carry_out_here(plan, der).await;
        crate::telemetry::outcome("local_domains.untrusted", "Take the local certificate authority out of the trusted roots", &[], &result);
        result.map_err(EngineError::InvalidInput)?;
    }
    tokio::task::spawn_blocking(|| ca::KeyStore::delete(&ca::Keyring))
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?
        .map_err(|e| EngineError::Io(format!("Quayside couldn't delete the key from the credential store: {e}")))?;
    store.authority = None;
    store.trusted_ms = None;
    persist::write_json(&path, &store).map_err(|e| EngineError::Io(format!("Quayside couldn't save local-domains.json: {e}")))?;
    let _ = std::fs::remove_file(&pem);
    {
        let mut inner = DOMAINS.inner.lock_safe();
        inner.authority = None;
        inner.authority_problem = None;
        inner.trusted = false;
        if let Some(running) = inner.running.as_mut() {
            if let Some(https) = running.https_cancel.take() {
                https.cancel();
            }
            running.https = Listener::idle(443);
            DOMAINS.shared.set_ports(running.http.port, None);
        }
    }
    DOMAINS.shared.resolver.set(None);
    DOMAINS.shared.set_redirect(false);
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "local_domains.removed",
        format_args!("Removed the certificate authority {}", saved.common_name()),
        &[],
    );
    emit();
    Ok(status())
}

/// Makes a certificate authority when there's none, and starts HTTPS with it.
#[crate::telemetry::command]
pub async fn local_domains_create_authority() -> EngineResult<Status> {
    refuse()?;
    let _lifecycle = DOMAINS.lifecycle.lock().await;
    if !running() {
        return Err(EngineError::InvalidInput("Local domains are starting. Try again in a moment.".into()));
    }
    if DOMAINS.inner.lock_safe().authority.is_some() {
        return Ok(status());
    }
    let (authority, problem) = load_authority().await;
    let trusted = is_trusted(&authority).await;
    let (https, cancel) = match &authority {
        Some(authority) => open_https(authority).await,
        None => (Listener::idle(443), None),
    };
    {
        let mut inner = DOMAINS.inner.lock_safe();
        if let Some(running) = inner.running.as_mut() {
            DOMAINS.shared.set_ports(running.http.port, https.port);
            running.https = https;
            running.https_cancel = cancel;
        }
        inner.authority = authority;
        inner.authority_problem = problem.clone();
        inner.trusted = trusted;
    }
    DOMAINS.shared.set_redirect(trusted);
    emit();
    match problem {
        Some(problem) => Err(EngineError::Io(problem)),
        None => Ok(status()),
    }
}

/// What a name answers through Quayside, and whether this computer trusts its certificate.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub url: String,
    pub status: Option<u16>,
    pub title: Option<String>,
    pub ms: u32,
    /// This computer's own verifier accepts its certificate, so a browser opens it without a warning.
    pub trusted: bool,
    pub error: Option<String>,
}

/// Opens a name through Quayside's own listener, as a browser would: `name`, or the first one.
#[crate::telemetry::command]
pub async fn local_domains_check(name: Option<String>) -> EngineResult<Check> {
    refuse()?;
    let table = DOMAINS.shared.table();
    let route = match name.as_deref().map(|n| names::normalize(n, false)) {
        Some(Ok(name)) => table.lookup(&name).cloned().map(|r| (name, r)),
        Some(Err(e)) => return Err(EngineError::InvalidInput(e)),
        None => table.routes.iter().find(|r| !r.name.starts_with("*.")).cloned().map(|r| (r.name.clone(), r)),
    };
    let (name, _) = route.ok_or_else(|| EngineError::InvalidInput("No container has a name to open yet.".into()))?;
    let (authority, trusted, ports) = {
        let inner = DOMAINS.inner.lock_safe();
        let ports = inner.running.as_ref().map(|r| (r.http.port, r.https.port)).unwrap_or_default();
        (inner.authority.clone(), inner.trusted, ports)
    };
    let (url, port, https) = match (ports.1, &authority, ports.0) {
        (Some(port), Some(_), _) => (format!("https://{name}{}/", if port == 443 { String::new() } else { format!(":{port}") }), port, true),
        (_, _, Some(port)) => (format!("http://{name}{}/", if port == 80 { String::new() } else { format!(":{port}") }), port, false),
        _ => return Err(EngineError::InvalidInput("Local domains aren't listening on any port.".into())),
    };
    let mut builder = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none());
    builder = builder.resolve(&name, SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
    if let (true, Some(authority)) = (https, &authority) {
        let ours = reqwest::Certificate::from_der(authority.der()).map_err(|e| EngineError::Io(e.to_string()))?;
        builder = builder.tls_certs_only([ours]);
    }
    let client = builder.build().map_err(|e| EngineError::Io(e.to_string()))?;
    let started = Instant::now();
    let (status, title, error) = match client.get(&url).send().await {
        Ok(mut response) => {
            let status = response.status().as_u16();
            // Enough of the page for its title; a container serving something large isn't read whole.
            let mut head = Vec::new();
            while head.len() < CHECK_READ {
                match response.chunk().await {
                    Ok(Some(chunk)) => head.extend_from_slice(&chunk),
                    _ => break,
                }
            }
            head.truncate(CHECK_READ);
            (Some(status), crate::endpoints::probe::title(&String::from_utf8_lossy(&head)), None)
        }
        Err(e) => (None, None, Some(e.to_string())),
    };
    Ok(Check { name, url, status, title, ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX), trusted: trusted && https, error })
}

/// How much of a page Check reads, for its title.
const CHECK_READ: usize = 64 << 10;

/// The hosts-file lines that send the names to this computer, and the command that adds them.
#[crate::telemetry::command]
pub async fn local_domains_hosts() -> EngineResult<hosts::Hosts> {
    refuse()?;
    let names: Vec<String> = DOMAINS.shared.table().names().map(str::to_string).collect();
    let os = Here::NOW.os;
    tokio::task::spawn_blocking(move || hosts::check_file(os, &hosts::path(), &names)).await.map_err(|e| EngineError::Io(e.to_string()))
}

#[cfg(test)]
mod store_tests {
    use super::{ca::KeyStore, *};

    #[test]
    fn the_shipped_local_domains_file_still_reads() {
        let store: Store = persist::fixtures::load("v0.12.0/local-domains.json");
        let saved = store.authority.expect("an authority");
        assert_eq!(saved.common_name(), "Quayside local domains 1a2b3c4d");
        assert!(saved.certificate.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(!serde_json::to_string(&saved).unwrap().contains("PRIVATE KEY"));
        assert_eq!(store.trusted_ms, Some(1_798_800_000_000));
    }

    #[test]
    fn an_authority_is_made_once_and_opened_after_that() {
        let dir = std::env::temp_dir().join(format!("quayside-local-domains-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keys = ca::Memory::default();
        let now = 1_800_000_000_000;
        let first = open_or_create(&dir, &keys, now).unwrap();
        let again = open_or_create(&dir, &keys, now + 1000).unwrap();
        assert_eq!(first.sha256(), again.sha256(), "the same authority after a restart");
        assert!(dir.join(PEM_FILE).exists());
        let file = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            !file.contains("PRIVATE KEY") && !std::fs::read_to_string(dir.join(PEM_FILE)).unwrap().contains("PRIVATE KEY"),
            "the key is in the key store only"
        );

        keys.delete().unwrap();
        let fresh = open_or_create(&dir, &keys, now + 2000).unwrap();
        assert_ne!(fresh.sha256(), first.sha256(), "a lost key means a new authority");

        let unreadable = Unreadable;
        assert!(open_or_create(&dir, &unreadable, now).unwrap_err().contains("couldn't read"), "a key store that fails never makes a new one");
        let expired = open_or_create(&dir, &keys, fresh.saved.not_after_ms).unwrap();
        assert_ne!(expired.sha256(), fresh.sha256(), "one that ran out is made again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct Unreadable;

    impl ca::KeyStore for Unreadable {
        fn get(&self) -> std::io::Result<Option<String>> {
            Err(std::io::Error::other("The Secret Service is locked"))
        }
        fn set(&self, _: &str) -> std::io::Result<()> {
            Err(std::io::Error::other("locked"))
        }
        fn delete(&self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn labels_read_from_every_engines_inspect_shape() {
        let docker = serde_json::json!({ "Image": "sha256:feed", "Config": { "Image": "nginx", "Labels": { "dev.quayside.domain": "docs.localhost" } } });
        let apple =
            serde_json::json!({ "configuration": { "labels": { "dev.quayside.domain": "api" }, "image": { "descriptor": { "digest": "sha256:beef" } } } });
        let none = serde_json::json!({ "Config": { "Labels": null } });
        assert_eq!(label_in(&docker).as_deref(), Some("docs.localhost"));
        assert_eq!(label_in(&apple).as_deref(), Some("api"));
        assert_eq!(label_in(&none), None);
        assert_eq!((image_of(&docker).as_deref(), image_of(&apple).as_deref(), image_of(&none)), (Some("sha256:feed"), Some("sha256:beef"), None));
        let podman_image = serde_json::json!({ "Labels": { "maintainer": "x" } });
        assert_eq!(labels_in(&podman_image).len(), 1, "Podman's image inspect has its labels at the top");
    }
}
