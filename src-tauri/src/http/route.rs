//! Which proxy, if any, each request goes through. Manual settings and the environment are read
//! in memory; the system's settings and auto-config scripts go through a cache per scheme and
//! host, because finding them can take seconds. A lookup that takes longer than `CAP` falls back
//! to connecting directly and leaves a note for Settings and Diagnostics; the answer still lands
//! in the cache for the next request.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use reqwest::Url;
use serde::Serialize;

use super::{
    Config,
    bypass::{self, Bypass},
    settings::{Mode, proxy_url},
    system::Source,
};
use crate::locks::LockExt;

/// How long a lookup's answer is kept.
pub const TTL: Duration = Duration::from_secs(5 * 60);
/// How long a request waits for a lookup before connecting directly.
pub const CAP: Duration = Duration::from_secs(2);

/// Where a request goes: straight to the server, or through a proxy.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Direct,
    /// The proxy's scheme, host and port, without credentials.
    Proxy(Url),
}

impl Route {
    /// "directly", or the proxy's host and port, for sentences like "Docker Hub connects through proxy:8080".
    pub fn describe(&self) -> String {
        match self {
            Route::Direct => "directly".into(),
            Route::Proxy(url) => format!("through {}", host_port(url)),
        }
    }

    pub fn proxy(&self) -> Option<&Url> {
        match self {
            Route::Direct => None,
            Route::Proxy(url) => Some(url),
        }
    }
}

/// `proxy.contoso.com:8080`, as people write a proxy.
pub fn host_port(url: &Url) -> String {
    match (url.host_str(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_string(),
        _ => url.to_string(),
    }
}

/// Proxies that don't change per address: Manual settings, `HTTP_PROXY` and friends, and the
/// fixed proxies in the system's settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fixed {
    http: Option<Url>,
    https: Option<Url>,
    bypass: Bypass,
}

impl Fixed {
    /// `https` falls back to `http` when only one proxy is given.
    pub fn new(http: Option<Url>, https: Option<Url>, bypass: &str) -> Self {
        let https = https.or_else(|| http.clone());
        Self { http, https, bypass: Bypass::parse(bypass) }
    }

    pub fn route(&self, url: &Url) -> Route {
        let Some(host) = url.host_str() else { return Route::Direct };
        if bypass::is_loopback(host) || self.bypass.matches(host, url.port_or_known_default()) {
            return Route::Direct;
        }
        let proxy = match url.scheme() {
            "http" => &self.http,
            "https" => &self.https,
            _ => &None,
        };
        proxy.clone().map_or(Route::Direct, Route::Proxy)
    }
}

/// The proxy variables Go tools, curl and reqwest read, in the order hyper (and so Quayside before
/// these settings) reads them.
const HTTP_VARS: [&str; 2] = ["HTTP_PROXY", "http_proxy"];
const HTTPS_VARS: [&str; 2] = ["HTTPS_PROXY", "https_proxy"];
const ALL_VARS: [&str; 2] = ["ALL_PROXY", "all_proxy"];
const NO_VARS: [&str; 2] = ["NO_PROXY", "no_proxy"];

fn first_var(names: &[&str], get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    names.iter().find_map(|n| get(n)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// A proxy from the environment, which may carry a user name and password.
fn env_proxy(value: &str) -> Option<Url> {
    let with_scheme = if value.contains("://") { value.to_string() } else { format!("http://{value}") };
    let url = Url::parse(&with_scheme).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty())).then_some(url)
}

/// The proxies the environment sets, if it sets any. In System mode these win over the system's
/// settings, as they always have.
pub fn from_env(get: &dyn Fn(&str) -> Option<String>) -> Option<Fixed> {
    let all = first_var(&ALL_VARS, get).and_then(|v| env_proxy(&v));
    let http = first_var(&HTTP_VARS, get).and_then(|v| env_proxy(&v)).or_else(|| all.clone());
    let https = first_var(&HTTPS_VARS, get).and_then(|v| env_proxy(&v)).or(all);
    if http.is_none() && https.is_none() {
        return None;
    }
    let no = first_var(&NO_VARS, get).unwrap_or_default();
    Some(Fixed { http, https, bypass: Bypass::parse(&no) })
}

/// Manual mode's proxies. The settings were checked when they were saved.
pub fn manual(http: &str, https: &str, bypass: &str) -> Fixed {
    let parse = |v: &str| (!v.trim().is_empty()).then(|| proxy_url(v).ok()).flatten();
    Fixed::new(parse(http), parse(https), bypass)
}

/// The route for `url` under `config`. May wait up to `CAP` for the system's answer.
pub fn route(config: &Config, url: &Url) -> Route {
    let Some(host) = url.host_str() else { return Route::Direct };
    if bypass::is_loopback(host) {
        return Route::Direct;
    }
    match config.settings.mode {
        Mode::Off => Route::Direct,
        Mode::Manual => config.manual.route(url),
        Mode::System => match &config.env {
            Some(env) => env.route(url),
            None => cached(config, url, Source::System),
        },
        Mode::Pac => match &config.pac {
            Some(script) => cached(config, url, Source::Pac(script.clone())),
            None => Route::Direct,
        },
    }
}

/// Whether `route` would have to look anything up for this config.
pub fn looks_up(config: &Config) -> bool {
    match config.settings.mode {
        Mode::System => config.env.is_none(),
        Mode::Pac => config.pac.is_some(),
        Mode::Manual | Mode::Off => false,
    }
}

// ───────────── The cache ─────────────

/// Answers by config generation, scheme and host. The generation keeps an answer found under old
/// settings from being used under new ones.
type Key = (u64, String, String);

struct Pending {
    answer: Mutex<Option<Route>>,
    ready: Condvar,
    /// A request already gave up waiting on this lookup, so later ones don't wait again.
    overdue: AtomicBool,
}

#[derive(Default)]
struct Cache {
    answers: HashMap<Key, (Instant, Route)>,
    pending: HashMap<Key, Arc<Pending>>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    f(CACHE.lock_safe().get_or_insert_with(Cache::default))
}

/// Forgets every answer, when the settings change.
pub fn clear() {
    with_cache(|c| {
        c.answers.clear();
        c.pending.clear();
    });
}

fn cached(config: &Config, url: &Url, source: Source) -> Route {
    let key: Key = (config.generation, url.scheme().to_string(), url.host_str().unwrap_or_default().to_ascii_lowercase());
    let (pending, start) = match with_cache(|c| {
        if let Some((at, route)) = c.answers.get(&key)
            && at.elapsed() < TTL
        {
            return Ok(route.clone());
        }
        Err(match c.pending.get(&key) {
            Some(p) => (p.clone(), false),
            None => {
                let p = Arc::new(Pending { answer: Mutex::new(None), ready: Condvar::new(), overdue: AtomicBool::new(false) });
                c.pending.insert(key.clone(), p.clone());
                (p, true)
            }
        })
    }) {
        Ok(route) => return route,
        Err(found) => found,
    };
    if start {
        let (lookup, key, url, pending) = (config.lookup.clone(), key.clone(), url.clone(), pending.clone());
        spawn_lookup(move || {
            let answer = lookup(&source, &url);
            if let Some(note) = &answer.note {
                self::note(&key.2, note);
            }
            with_cache(|c| {
                // Settings that changed meanwhile cleared the pending entry; the answer is stale then.
                if c.pending.get(&key).is_some_and(|p| Arc::ptr_eq(p, &pending)) {
                    c.pending.remove(&key);
                    c.answers.insert(key.clone(), (Instant::now(), answer.route.clone()));
                }
            });
            *pending.answer.lock_safe() = Some(answer.route);
            pending.ready.notify_all();
        });
    }
    if pending.overdue.load(Ordering::Relaxed) {
        return Route::Direct;
    }
    match wait(&pending, CAP) {
        Some(route) => route,
        None => {
            if !pending.overdue.swap(true, Ordering::Relaxed) {
                note(&key.2, &format!("Finding the proxy for {} took longer than {} seconds, so Quayside connected directly.", key.2, CAP.as_secs()));
            }
            Route::Direct
        }
    }
}

/// Waits for a lookup without stalling the async runtime: on one of its worker threads, the
/// worker's other tasks move to another thread first.
fn wait(pending: &Pending, cap: Duration) -> Option<Route> {
    let block = || {
        let guard = pending.answer.lock_safe();
        let (guard, _) = pending.ready.wait_timeout_while(guard, cap, |answer| answer.is_none()).unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(block),
        _ => block(),
    }
}

/// Runs a lookup on a thread of its own, not a runtime's blocking pool: a runtime waits for its
/// blocking tasks when it shuts down, so an answer the system never gives would hold that up.
fn spawn_lookup(work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("proxy-lookup".into()).spawn(work);
}

/// `route` from async code, on a blocking thread.
pub async fn route_async(config: Arc<Config>, url: Url) -> Route {
    tokio::task::spawn_blocking(move || route(&config, &url)).await.unwrap_or(Route::Direct)
}

// ───────────── Notes ─────────────

/// Something that happened while finding a proxy, for Settings and Diagnostics.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub at_ms: u64,
    pub host: String,
    pub text: String,
}

const MAX_NOTES: usize = 20;
static NOTES: Mutex<VecDeque<Note>> = Mutex::new(VecDeque::new());

fn note(host: &str, text: &str) {
    let mut notes = NOTES.lock_safe();
    notes.retain(|n| n.text != text);
    if notes.len() == MAX_NOTES {
        notes.pop_front();
    }
    notes.push_back(Note { at_ms: crate::engine::build::now_ms(), host: host.to_string(), text: text.to_string() });
}

/// Notes from the last `TTL`, newest first.
pub fn notes() -> Vec<Note> {
    let since = crate::engine::build::now_ms().saturating_sub(TTL.as_millis() as u64);
    NOTES.lock_safe().iter().rev().filter(|n| n.at_ms >= since).cloned().collect()
}

pub fn clear_notes() {
    NOTES.lock_safe().clear();
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::http::{Config, settings::NetworkSettings, system::Lookup};

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn shown(route: Route) -> String {
        match route {
            Route::Direct => "DIRECT".into(),
            Route::Proxy(url) => host_port(&url),
        }
    }

    #[test]
    fn manual_proxies_and_their_bypass_list() {
        let fixed = manual("proxy.contoso.com:8080", "", ".contoso.com, 10.0.0.0/8, <local>");
        assert_eq!(shown(fixed.route(&url("https://registry-1.docker.io/v2/"))), "proxy.contoso.com:8080");
        assert_eq!(shown(fixed.route(&url("http://example.com/"))), "proxy.contoso.com:8080");
        for direct in
            ["https://git.contoso.com/", "http://10.1.2.3:5000/", "http://buildbox/", "http://localhost:5000/", "https://127.0.0.1/", "http://[::1]:4318/"]
        {
            assert_eq!(shown(fixed.route(&url(direct))), "DIRECT", "{direct}");
        }
        let split = manual("http-proxy:3128", "https-proxy:3129", "");
        assert_eq!(shown(split.route(&url("http://example.com/"))), "http-proxy:3128");
        assert_eq!(shown(split.route(&url("https://example.com/"))), "https-proxy:3129");
        assert_eq!(shown(manual("", "s:1", "").route(&url("http://example.com/"))), "DIRECT");
    }

    #[test]
    fn the_environment_reads_like_curl_and_hyper() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
        assert!(from_env(&env(&[])).is_none());
        assert!(from_env(&env(&[("NO_PROXY", "example.com")])).is_none());
        let fixed = from_env(&env(&[("HTTPS_PROXY", "http://alice:s3cret@proxy:8080"), ("no_proxy", ".internal")])).unwrap();
        let Route::Proxy(proxy) = fixed.route(&url("https://ghcr.io/")) else { panic!("expected a proxy") };
        // Credentials in the variable stay with the proxy, for reqwest to send.
        assert_eq!((proxy.username(), proxy.password()), ("alice", Some("s3cret")));
        assert_eq!(fixed.route(&url("http://ghcr.io/")), Route::Direct);
        assert_eq!(fixed.route(&url("https://api.internal/")), Route::Direct);
        let all = from_env(&env(&[("ALL_PROXY", "proxy:3128"), ("HTTP_PROXY", "socks5://nope:1")])).unwrap();
        assert_eq!(shown(all.route(&url("http://example.com/"))), "proxy:3128");
        assert_eq!(shown(all.route(&url("https://example.com/"))), "proxy:3128");
    }

    fn config_with(mode: Mode, lookup: impl Fn(&Source, &Url) -> Lookup + Send + Sync + 'static) -> Config {
        let settings = NetworkSettings { mode, pac_url: "http://wpad.contoso.com/wpad.dat".into(), ..Default::default() };
        let mut config = Config::new(settings, None, Default::default(), Vec::new(), None, &|_| None);
        config.lookup = Arc::new(lookup);
        config
    }

    #[test]
    fn system_lookups_are_cached_per_scheme_and_host() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let config = config_with(Mode::System, move |source, url| {
            counted.fetch_add(1, Ordering::SeqCst);
            assert_eq!(source, &Source::System);
            Lookup { route: if url.host_str() == Some("ghcr.io") { Route::Direct } else { Route::Proxy(Url::parse("http://proxy:8080").unwrap()) }, note: None }
        });
        assert_eq!(shown(route(&config, &url("https://registry-1.docker.io/v2/"))), "proxy:8080");
        assert_eq!(shown(route(&config, &url("https://registry-1.docker.io/v2/library/alpine/manifests/3"))), "proxy:8080");
        assert_eq!(shown(route(&config, &url("https://REGISTRY-1.docker.io/"))), "proxy:8080");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(route(&config, &url("https://ghcr.io/")), Route::Direct);
        assert_eq!(route(&config, &url("http://registry-1.docker.io/")), Route::Proxy(Url::parse("http://proxy:8080").unwrap()));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // Loopback never asks.
        assert_eq!(route(&config, &url("http://127.0.0.1:18888/")), Route::Direct);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_slow_lookup_falls_back_to_direct_within_the_cap_and_fills_the_cache_later() {
        let config = config_with(Mode::Pac, |source, _| {
            assert!(matches!(source, Source::Pac(_)));
            std::thread::sleep(CAP + Duration::from_millis(600));
            Lookup { route: Route::Proxy(Url::parse("http://slow-proxy:3128").unwrap()), note: None }
        });
        let started = Instant::now();
        assert_eq!(route(&config, &url("https://slow.example/")), Route::Direct);
        let waited = started.elapsed();
        assert!(waited >= CAP && waited < CAP + Duration::from_millis(500), "waited {waited:?}");
        // While that lookup is still running, other requests don't wait for it again.
        let again = Instant::now();
        assert_eq!(route(&config, &url("https://slow.example/again")), Route::Direct);
        assert!(again.elapsed() < Duration::from_millis(100));
        assert!(notes().iter().any(|n| n.host == "slow.example" && n.text.contains("longer than 2 seconds")));
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(shown(route(&config, &url("https://slow.example/"))), "slow-proxy:3128");
    }

    #[test]
    fn a_lookup_that_never_answers_doesnt_hold_up_a_runtime_shutting_down() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let config = config_with(Mode::System, move |_, _| {
            let _ = held.lock_safe().recv();
            Lookup::direct()
        });
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let answer = runtime.block_on(async { route(&config, &url("https://stuck.example/")) });
            drop(runtime);
            let _ = done.send(answer);
        });
        let answer = finished.recv_timeout(CAP + Duration::from_secs(3));
        let _ = release.send(());
        assert_eq!(answer, Ok(Route::Direct), "the runtime waited for the lookup");
    }

    #[test]
    fn cached_lookups_take_under_a_tenth_of_a_millisecond() {
        let config = config_with(Mode::System, |_, _| Lookup { route: Route::Proxy(Url::parse("http://proxy:8080").unwrap()), note: None });
        let target = url("https://registry-1.docker.io/v2/");
        route(&config, &target);
        let rounds = 10_000;
        let started = Instant::now();
        for _ in 0..rounds {
            assert!(matches!(route(&config, &target), Route::Proxy(_)));
        }
        let each = started.elapsed() / rounds;
        println!("cached proxy lookup: {each:?} each");
        assert!(each < Duration::from_micros(100), "a cached lookup took {each:?}");
    }

    #[test]
    fn off_and_manual_never_look_anything_up() {
        let asked = Arc::new(AtomicBool::new(false));
        let flag = asked.clone();
        let mut config = config_with(Mode::Off, move |_, _| {
            flag.store(true, Ordering::SeqCst);
            Lookup::direct()
        });
        assert_eq!(route(&config, &url("https://registry-1.docker.io/")), Route::Direct);
        config.settings.mode = Mode::Manual;
        config.manual = manual("proxy:8080", "", "");
        assert_eq!(shown(route(&config, &url("https://registry-1.docker.io/"))), "proxy:8080");
        assert!(!looks_up(&config));
        assert!(!asked.load(Ordering::SeqCst));
    }
}
