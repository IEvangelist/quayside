//! Local models (Labs flag `local-models`, docs/specs/w3-local-models.md): the model servers on this
//! computer and the models each keeps, read from their own APIs on loopback only (127.0.0.1 and
//! ::1). Ollama, Docker Model Runner, LM Studio, Podman AI Lab and llama.cpp's server answer over
//! HTTP at their usual ports; Foundry Local picks a port each time it starts, which its CLI says.
//!
//! Nothing here polls: a scan runs when the Models page or AI setup asks, every probe has a short
//! timeout and they run side by side, so with every server absent a scan ends in well under a
//! second. Test sends one fixed short prompt to the server the user picked, and Pull and Remove go
//! to the server that keeps the model. Quayside never changes a server's own settings: one that
//! listens beyond loopback and takes requests without a key gets a warning with how to bind it to
//! loopback.
//!
//! `compose` provides the models compose files declare (Compose's `models:`), through Docker Model
//! Runner when the engine has it and through Ollama in a container otherwise.

pub mod compose;
mod fit;
mod foundry;
#[cfg(test)]
mod live;
pub(crate) mod ollama;
pub(crate) mod openai;
pub(crate) mod runner;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tauri::{State, ipc::Channel};

pub use self::fit::{Fit, GpuBudget};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::PullProgress,
    },
    features::FeatureId,
    http::Purpose,
    locks::LockExt,
    state::AppState,
};

/// A ping: does anything answer where the server listens? A server on this computer answers in
/// milliseconds, so this bounds a scan with every server absent.
const PING: Purpose = Purpose::Loopback(Duration::from_millis(600));
/// A ping to a port the OS lists no listener on. Windows retries a refused connection on loopback
/// for about a second, so without this an absent server costs the whole `PING`. A server behind
/// WSL's mirrored networking isn't in that list but answers in a few milliseconds.
const PING_UNLISTED: Duration = Duration::from_millis(150);
/// Reading a server's models once it answered.
pub(crate) const LIST: Purpose = Purpose::Loopback(Duration::from_secs(4));
/// The most a listing may hold.
const LIST_BYTES: u64 = 8 << 20;
/// A scan answers from the last one for this long, so the Models page and AI setup share it.
const FRESH: Duration = Duration::from_secs(5);
/// The prompt Test sends, and how long its answer may be.
pub const PROMPT: &str = "In one short sentence, what does a container image hold?";
pub const MAX_TOKENS: u32 = 64;

/// Something that serves models on this computer.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Ollama,
    ModelRunner,
    LmStudio,
    FoundryLocal,
    AiLab,
    LlamaCpp,
}

impl Provider {
    pub const ALL: [Provider; 6] = [Provider::Ollama, Provider::ModelRunner, Provider::LmStudio, Provider::FoundryLocal, Provider::AiLab, Provider::LlamaCpp];

    pub fn name(self) -> &'static str {
        match self {
            Provider::Ollama => "Ollama",
            Provider::ModelRunner => "Docker Model Runner",
            Provider::LmStudio => "LM Studio",
            Provider::FoundryLocal => "Foundry Local",
            Provider::AiLab => "Podman AI Lab",
            Provider::LlamaCpp => "llama.cpp server",
        }
    }

    /// The id the command line and agents use: `ollama`, `model-runner`.
    pub fn id(self) -> &'static str {
        match self {
            Provider::Ollama => "ollama",
            Provider::ModelRunner => "model-runner",
            Provider::LmStudio => "lm-studio",
            Provider::FoundryLocal => "foundry-local",
            Provider::AiLab => "ai-lab",
            Provider::LlamaCpp => "llama-cpp",
        }
    }

    pub fn parse(id: &str) -> Option<Provider> {
        Self::ALL.into_iter().find(|p| p.id().eq_ignore_ascii_case(id.trim()))
    }

    /// Where it listens unless told otherwise. Foundry Local picks a port each time it starts.
    pub fn port(self) -> Option<u16> {
        match self {
            Provider::Ollama => Some(11434),
            Provider::ModelRunner => Some(12434),
            Provider::LmStudio => Some(1234),
            Provider::FoundryLocal => None,
            Provider::AiLab => Some(10434),
            Provider::LlamaCpp => Some(8080),
        }
    }

    /// Its OpenAI-compatible API, under the server's address.
    pub fn api_path(self) -> &'static str {
        match self {
            Provider::ModelRunner => "/engines/v1",
            _ => "/v1",
        }
    }

    /// Quayside can pull models into it, with transfer progress, and remove them.
    pub fn manages(self) -> bool {
        matches!(self, Provider::Ollama | Provider::ModelRunner)
    }
}

/// Where a scan found a server, or why it didn't.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ServerState {
    Running,
    /// Nothing answered where it listens.
    NotFound,
    /// It answered, and wants an API key Quayside doesn't have.
    NeedsKey,
    /// Its CLI is still saying where it listens (Foundry Local, on the first scan).
    Checking,
    /// It answered with something Quayside couldn't read.
    Error {
        message: String,
    },
}

/// A server that answers beyond this computer and takes requests without a key.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Exposure {
    /// Where it listens, as the OS reports it: `0.0.0.0:11434`.
    pub listens: Vec<String>,
    /// How to bind it to loopback, in a sentence.
    pub fix: String,
    /// What to type, when there's one command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ModelKind {
    /// Answers prompts.
    #[default]
    Chat,
    /// Turns text into vectors; doesn't chat.
    Embedding,
}

/// A model held in memory right now.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Loaded {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// How much of it sits in GPU memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// When the server unloads it, unless it's used again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// Layer shapes the memory estimate needs, from the model's metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Shape {
    pub layers: u64,
    pub embedding: u64,
    pub heads: u64,
    pub kv_heads: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    /// What requests name it: `smollm:135m`, `ai/smollm2:latest`.
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Parameters, as the server writes them: `134.52M`, `7B`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// The longest context the model takes, in tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    pub kind: ModelKind,
    /// It was trained to call tools, which Quayside's assists need. None when the server doesn't say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded: Option<Loaded>,
    pub fit: Fit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(skip)]
    pub shape: Option<Shape>,
}

/// One server: where it answers, what it keeps and anything worth a warning.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub provider: Provider,
    pub name: &'static str,
    pub state: ServerState,
    /// Where it answers: `http://127.0.0.1:11434`. Where Quayside looked, while it isn't found.
    pub address: String,
    /// Its OpenAI-compatible API, for apps and Quayside's AI: `http://127.0.0.1:11434/v1`.
    pub api: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub models: Vec<Model>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<Exposure>,
    /// The program holding its port, when the OS says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Quayside pulls and removes its models.
    pub manages: bool,
    /// One plain sentence worth knowing, such as why a listing came back short.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How long it took to answer, in milliseconds.
    pub ms: u32,
}

impl Server {
    pub(crate) fn absent(provider: Provider, address: String) -> Server {
        Server {
            provider,
            name: provider.name(),
            state: ServerState::NotFound,
            api: format!("{address}{}", provider.api_path()),
            address,
            version: None,
            models: Vec::new(),
            exposure: None,
            process: None,
            manages: provider.manages(),
            note: None,
            ms: 0,
        }
    }

    pub(crate) fn found(provider: Provider, address: &str, ms: u32) -> Server {
        Server { state: ServerState::Running, ms, ..Server::absent(provider, address.to_string()) }
    }

    pub fn running(&self) -> bool {
        self.state == ServerState::Running
    }
}

/// The GPU a model would load into.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuSummary {
    pub name: String,
    pub memory_bytes: u64,
    /// Memory it shares with the system (Apple silicon), rather than its own.
    pub shared: bool,
}

/// What the Models page shows.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelsView {
    pub servers: Vec<Server>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuSummary>,
    pub checked_ms: u64,
    /// How long the scan took, in milliseconds.
    pub took_ms: u32,
}

impl ModelsView {
    pub fn server(&self, provider: Provider) -> Option<&Server> {
        self.servers.iter().find(|s| s.provider == provider)
    }
}

// ───────────── Addresses and names ─────────────

/// Whether `host` is this computer: 127.0.0.0/8, ::1 or localhost.
pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A server's address, checked: plain HTTP on loopback, with a port and nothing after it. The
/// window and agents name servers by address, so nothing they send reaches anywhere else.
pub fn loopback_address(raw: &str) -> EngineResult<String> {
    let bad = || {
        EngineError::InvalidInput(format!("{} isn't a model server on this computer. Quayside talks to model servers on 127.0.0.1 and ::1 only.", shown(raw)))
    };
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| bad())?;
    let host = url.host_str().ok_or_else(bad)?;
    let bare = matches!(url.path(), "" | "/") && url.query().is_none() && url.fragment().is_none() && url.username().is_empty() && url.password().is_none();
    let Some(port) = url.port().filter(|_| url.scheme() == "http" && is_loopback_host(host) && bare) else { return Err(bad()) };
    let host = if host.eq_ignore_ascii_case("localhost") { "127.0.0.1" } else { host };
    Ok(format!("http://{host}:{port}"))
}

pub(crate) fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// A model's name, checked before it goes into a request or a path: what Ollama, Model Runner and
/// Hugging Face references use, and nothing that reads as an option or climbs a path.
pub fn model_name(raw: &str) -> EngineResult<String> {
    let name = raw.trim();
    let ok = !name.is_empty()
        && name.len() <= 256
        && !name.starts_with(['-', '/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-:/@+".contains(c));
    if ok { Ok(name.to_string()) } else { Err(EngineError::InvalidInput(format!("{} isn't a model name Quayside can use.", shown(name)))) }
}

/// The addresses a provider may answer at: its port on 127.0.0.1 and ::1, and for Ollama, first
/// the port `OLLAMA_HOST` names when that's on this computer.
fn candidates(provider: Provider, ollama_host: Option<&str>) -> Vec<String> {
    let mut ports: Vec<u16> = provider.port().into_iter().collect();
    if provider == Provider::Ollama
        && let Some(port) = ollama_host.and_then(ollama_port)
        && !ports.contains(&port)
    {
        ports.insert(0, port);
    }
    ports.into_iter().flat_map(|p| [format!("http://127.0.0.1:{p}"), format!("http://[::1]:{p}")]).collect()
}

/// The port in `OLLAMA_HOST` (`127.0.0.1:11435`, `http://localhost:11435`, `0.0.0.0:11435`), when the
/// server would listen on this computer. A host elsewhere is none of the scan's business.
pub(crate) fn ollama_port(value: &str) -> Option<u16> {
    let value = value.trim();
    let rest = value.split_once("://").map_or(value, |(_, r)| r).trim_end_matches('/');
    let (host, port) = rest.rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (host.is_empty() || is_loopback_host(host) || host == "0.0.0.0" || host == "::").then(|| port.parse().ok()).flatten()
}

// ───────────── Requests ─────────────

/// Why a request didn't give an answer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Miss {
    /// Nothing listens there, or it didn't answer in time.
    Absent,
    Status(u16),
    Unreadable(String),
}

impl Miss {
    pub(crate) fn of(e: &reqwest::Error) -> Miss {
        if e.is_connect() || e.is_timeout() || e.is_request() { Miss::Absent } else { Miss::Unreadable(e.to_string()) }
    }

    pub(crate) fn sentence(&self, what: &str) -> String {
        match self {
            Miss::Absent => format!("{what} stopped answering."),
            Miss::Status(code) => format!("{what} answered with HTTP {code}."),
            Miss::Unreadable(e) => format!("{what} answered with something Quayside couldn't read: {e}"),
        }
    }
}

pub(crate) async fn get_json<T: DeserializeOwned>(purpose: Purpose, url: &str) -> Result<T, Miss> {
    let client = crate::http::client(purpose).map_err(|e| Miss::Unreadable(e.to_string()))?;
    let response = client.get(url).send().await.map_err(|e| Miss::of(&e))?;
    if !response.status().is_success() {
        return Err(Miss::Status(response.status().as_u16()));
    }
    crate::http::json_capped(response, LIST_BYTES).await.map_err(|e| Miss::Unreadable(e.to_string()))
}

pub(crate) async fn post_json<T: DeserializeOwned>(purpose: Purpose, url: &str, body: &serde_json::Value) -> Result<T, Miss> {
    let client = crate::http::client(purpose).map_err(|e| Miss::Unreadable(e.to_string()))?;
    let response = client.post(url).json(body).send().await.map_err(|e| Miss::of(&e))?;
    if !response.status().is_success() {
        return Err(Miss::Status(response.status().as_u16()));
    }
    crate::http::json_capped(response, LIST_BYTES).await.map_err(|e| Miss::Unreadable(e.to_string()))
}

/// The server's error in its own words, from `{"error":"…"}` or `{"error":{"message":"…"}}`.
pub(crate) async fn error_text(response: reqwest::Response) -> Option<String> {
    let body: serde_json::Value = crate::http::json_capped(response, 64 << 10).await.ok()?;
    let error = body.get("error").or_else(|| body.get("message"))?;
    let text = error.as_str().or_else(|| error.get("message").and_then(|m| m.as_str()))?;
    Some(shown_long(text))
}

pub(crate) fn shown_long(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(400).collect()
}

/// The first candidate, in order, that answers `path` with a 2xx, a 401 or a 403: where the
/// server is. Every candidate is asked at once.
async fn first_answer(addresses: &[String], path: &str, unlisted: &BTreeSet<u16>) -> Option<(String, u16, u32)> {
    let started = Instant::now();
    let client = crate::http::client(PING).ok()?;
    let mut asking = tokio::task::JoinSet::new();
    for (i, address) in addresses.iter().enumerate() {
        let mut request = client.get(format!("{address}{path}"));
        if port_of(address).is_some_and(|p| unlisted.contains(&p)) {
            request = request.timeout(PING_UNLISTED);
        }
        let address = address.clone();
        asking.spawn(async move {
            match request.send().await {
                Ok(r) if r.status().is_success() || matches!(r.status().as_u16(), 401 | 403) => Some((i, address, r.status().as_u16())),
                _ => None,
            }
        });
    }
    let mut answers: Vec<(usize, String, u16)> = asking.join_all().await.into_iter().flatten().collect();
    answers.sort_by_key(|a| a.0);
    answers.into_iter().next().map(|(_, address, status)| (address, status, started.elapsed().as_millis() as u32))
}

// ───────────── Scanning ─────────────

static LAST: Mutex<Option<(Instant, ModelsView)>> = Mutex::new(None);

/// Details only a slower call gives, by model digest. A digest's details never change.
pub(crate) static DETAILS: LazyLock<Mutex<BTreeMap<String, ollama::Details>>> = LazyLock::new(Default::default);

/// Every server and its models, from a scan at most `FRESH` old unless `refresh`.
pub async fn scan(refresh: bool) -> ModelsView {
    if !refresh
        && let Some((at, view)) = LAST.lock_safe().as_ref()
        && at.elapsed() < FRESH
    {
        return view.clone();
    }
    let view = scan_now(&Targets::here()).await;
    *LAST.lock_safe() = Some((Instant::now(), view.clone()));
    view
}

/// Forgets the last scan, after something changed what a server keeps.
pub(crate) fn forget() {
    *LAST.lock_safe() = None;
}

/// Where a scan looks. Tests point it at stand-in servers.
#[derive(Clone, Debug, Default)]
pub(crate) struct Targets {
    /// Addresses to try for each provider, in order.
    pub addresses: BTreeMap<Provider, Vec<String>>,
    /// Where Foundry Local's CLI says it listens.
    pub foundry: foundry::Lookup,
    /// The GPU memory a model may use; read from this computer unless given.
    pub gpu: Option<GpuBudget>,
    /// Who listens on each port, for the exposure check; read from the OS unless given.
    pub listeners: Option<Vec<crate::endpoints::owners::Owner>>,
}

impl Targets {
    fn here() -> Targets {
        let ollama_host = std::env::var("OLLAMA_HOST").ok();
        let addresses = Provider::ALL.into_iter().filter(|p| p.port().is_some()).map(|p| (p, candidates(p, ollama_host.as_deref()))).collect();
        Targets { addresses, foundry: foundry::lookup(), gpu: None, listeners: None }
    }
}

pub(crate) async fn scan_now(targets: &Targets) -> ModelsView {
    let started = Instant::now();
    let gpu = match &targets.gpu {
        Some(given) => given.clone(),
        None => fit::budget(&crate::host::gpu::host().await),
    };
    // Windows lists its listeners through an API call rather than a program, so they're read before
    // the pings there, and a port no program listens on gets `PING_UNLISTED`.
    let early = match &targets.listeners {
        None if cfg!(windows) => {
            let ports: Vec<u16> = targets.addresses.values().flatten().filter_map(|a| port_of(a)).collect();
            crate::endpoints::owners::owners(&ports).await.ok()
        }
        _ => None,
    };
    let unlisted: Arc<BTreeSet<u16>> = Arc::new(match &early {
        Some(listening) => targets.addresses.values().flatten().filter_map(|a| port_of(a)).filter(|p| !listening.iter().any(|o| o.port == *p)).collect(),
        None => BTreeSet::new(),
    });
    let mut probes = tokio::task::JoinSet::new();
    for (i, provider) in Provider::ALL.into_iter().enumerate() {
        let addresses = targets.addresses.get(&provider).cloned().unwrap_or_default();
        let foundry = targets.foundry.clone();
        let unlisted = unlisted.clone();
        probes.spawn(async move {
            let server = match provider {
                Provider::FoundryLocal => foundry::probe(&foundry).await,
                _ => probe(provider, &addresses, &unlisted).await,
            };
            (i, server)
        });
    }
    let mut found = probes.join_all().await;
    found.sort_by_key(|(i, _)| *i);
    let mut servers: Vec<Server> = found.into_iter().map(|(_, s)| s).collect();
    let ports: Vec<u16> = servers.iter().filter(|s| s.running()).filter_map(|s| port_of(&s.address)).collect();
    let listeners = match (&targets.listeners, early) {
        (Some(given), _) => Some(given.clone()),
        (None, Some(read)) => Some(read),
        (None, None) if ports.is_empty() => Some(Vec::new()),
        (None, None) => crate::endpoints::owners::owners(&ports).await.ok(),
    };
    for server in &mut servers {
        if let Some(listeners) = &listeners {
            exposure(server, listeners);
        }
        for model in &mut server.models {
            model.fit = fit::estimate(model, &gpu);
        }
    }
    ModelsView { servers, gpu: gpu.summary(), checked_ms: crate::engine::build::now_ms(), took_ms: started.elapsed().as_millis() as u32 }
}

fn port_of(address: &str) -> Option<u16> {
    reqwest::Url::parse(address).ok()?.port()
}

/// Finds one provider where it usually answers and reads its models.
async fn probe(provider: Provider, addresses: &[String], unlisted: &BTreeSet<u16>) -> Server {
    let looked = addresses.first().cloned().unwrap_or_default();
    let ping = match provider {
        Provider::Ollama | Provider::AiLab => "/api/version",
        Provider::ModelRunner => "/models",
        Provider::LmStudio => "/v1/models",
        Provider::LlamaCpp => "/props",
        Provider::FoundryLocal => "/openai/status",
    };
    let Some((address, status, ms)) = first_answer(addresses, ping, unlisted).await else { return Server::absent(provider, looked) };
    let mut server = Server::found(provider, &address, ms);
    if matches!(status, 401 | 403) {
        server.state = ServerState::NeedsKey;
        server.note = Some(format!("{} asks for an API key, so Quayside can't list its models. Apps with the key still reach it.", provider.name()));
        return server;
    }
    let read = match provider {
        Provider::Ollama | Provider::AiLab => ollama::read(&mut server).await,
        Provider::ModelRunner => runner::read(&mut server).await,
        Provider::LmStudio => openai::read_lm_studio(&mut server).await,
        Provider::LlamaCpp => openai::read_llama_cpp(&mut server).await,
        Provider::FoundryLocal => Ok(()),
    };
    match read {
        Ok(()) => {}
        // llama.cpp's port is a common one: something else answering there isn't llama.cpp.
        Err(Miss::Status(_) | Miss::Unreadable(_)) if provider == Provider::LlamaCpp => return Server::absent(provider, looked),
        Err(miss) => server.state = ServerState::Error { message: miss.sentence(provider.name()) },
    }
    server.models.sort_by(|a, b| a.id.cmp(&b.id));
    server
}

/// Warns when a server listens beyond loopback and took Quayside's requests without a key.
fn exposure(server: &mut Server, listeners: &[crate::endpoints::owners::Owner]) {
    if !server.running() {
        return;
    }
    let Some(port) = port_of(&server.address) else { return };
    let here: Vec<&crate::endpoints::owners::Owner> = listeners.iter().filter(|o| o.port == port && o.protocol == crate::endpoints::Protocol::Tcp).collect();
    server.process = here.iter().find_map(|o| o.process.clone());
    let mut open: Vec<String> = here.iter().filter(|o| beyond_loopback(&o.address)).map(|o| listen_text(&o.address, port)).collect();
    open.dedup();
    if open.is_empty() {
        return;
    }
    let (fix, snippet) = bind_fix(server.provider, port);
    server.exposure = Some(Exposure { listens: open, fix, snippet });
}

/// Whether a listening address reaches past this computer: `0.0.0.0`, `::`, `*`, or a network's own.
pub fn beyond_loopback(address: &str) -> bool {
    let a = address.trim().trim_start_matches('[').trim_end_matches(']');
    let a = a.split('%').next().unwrap_or(a);
    !(a.is_empty() || is_loopback_host(a))
}

fn listen_text(address: &str, port: u16) -> String {
    let a = address.trim();
    if a.contains(':') && !a.starts_with('[') { format!("[{a}]:{port}") } else { format!("{a}:{port}") }
}

/// How to have a server listen on loopback only. Quayside says it; it never changes the server.
fn bind_fix(provider: Provider, port: u16) -> (String, Option<String>) {
    match provider {
        Provider::Ollama => {
            let snippet = if cfg!(windows) {
                format!("setx OLLAMA_HOST 127.0.0.1:{port}")
            } else if cfg!(target_os = "macos") {
                format!("launchctl setenv OLLAMA_HOST 127.0.0.1:{port}")
            } else {
                "sudo systemctl edit ollama".to_string()
            };
            let how = if cfg!(any(windows, target_os = "macos")) { "" } else { " (add Environment=\"OLLAMA_HOST=127.0.0.1\" under [Service])" };
            (format!("Set OLLAMA_HOST to 127.0.0.1 for the Ollama server{how}, then quit Ollama and start it again."), Some(snippet))
        }
        Provider::ModelRunner => (
            "Install Docker Model Runner again bound to 127.0.0.1. On Docker Desktop, turn host-side TCP support off and on again in Settings > AI, which binds it to localhost."
                .into(),
            Some("docker model reinstall-runner --host 127.0.0.1".into()),
        ),
        Provider::LmStudio => ("In LM Studio's Developer tab, turn off Serve on Local Network, or turn on Require Authentication.".into(), None),
        Provider::LlamaCpp => (
            "Start llama-server with --host 127.0.0.1, its default, or give it a key with --api-key.".into(),
            Some(format!("llama-server --host 127.0.0.1 --port {port} -m model.gguf")),
        ),
        Provider::FoundryLocal => ("Foundry Local listens on localhost unless its settings say otherwise. Check them with foundry service set --show.".into(), None),
        Provider::AiLab => ("Podman AI Lab's API listens on 127.0.0.1 unless its settings say otherwise. Check them in Podman Desktop under Settings > AI Lab.".into(), None),
    }
}

// ───────────── Commands ─────────────

/// Refuses while the Labs flag is off, as the MCP tools and the command line do.
pub fn ensure_on() -> EngineResult<()> {
    if crate::features::enabled(FeatureId::LocalModels) { Ok(()) } else { Err(EngineError::InvalidInput(crate::features::refusal(FeatureId::LocalModels))) }
}

/// The servers on this computer and the models each keeps.
#[crate::telemetry::command]
pub async fn models_scan(refresh: Option<bool>) -> EngineResult<ModelsView> {
    ensure_on()?;
    Ok(scan(refresh.unwrap_or(false)).await)
}

/// A server the window or an agent names, checked against what a scan found there.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerRef {
    pub provider: Provider,
    pub address: String,
}

/// The server a request goes to: one a scan found running at that address.
pub async fn found(server: &ServerRef) -> EngineResult<Server> {
    let address = loopback_address(&server.address)?;
    let pick = |view: &ModelsView| view.servers.iter().find(|s| s.provider == server.provider && s.address == address && s.running()).cloned();
    if let Some(s) = pick(&scan(false).await) {
        return Ok(s);
    }
    pick(&scan(true).await).ok_or_else(|| EngineError::InvalidInput(format!("{} isn't answering at {address}.", server.provider.name())))
}

/// What Test reports while the model answers.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TestEvent {
    /// More of the reply.
    Text { text: String },
}

/// What Test found: the reply and how fast it came.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    pub prompt: String,
    pub reply: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_token_ms: Option<u32>,
    /// Loading the model into memory first, when the server says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_ms: Option<u32>,
    pub total_ms: u32,
    /// It stopped at the token limit rather than finishing its sentence.
    pub cut_short: bool,
}

/// Sends the one fixed prompt to a model and reports how fast it answered.
#[crate::telemetry::command]
pub async fn models_test(
    state: State<'_, AppState>,
    server: ServerRef,
    model: String,
    job_id: String,
    on_event: Channel<TestEvent>,
) -> EngineResult<TestResult> {
    ensure_on()?;
    let model = model_name(&model)?;
    let server = found(&server).await?;
    if server.models.iter().any(|m| m.id == model && m.kind == ModelKind::Embedding) {
        return Err(EngineError::InvalidInput(format!("{model} is an embedding model: it turns text into vectors and doesn't answer prompts.")));
    }
    let token = state.start_job(&job_id)?;
    let mut batch = Batcher::new(|text: String| {
        let _ = on_event.send(TestEvent::Text { text });
    });
    let mut on_text = |text: &str| batch.push(text);
    let result = tokio::select! {
        r = test_model(&server, &model, &mut on_text) => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    batch.flush();
    state.finish_job(&job_id);
    crate::telemetry::outcome("model.tested", format_args!("Test {model} on {}", server.name), &[("model.provider", server.provider.id().into())], &result);
    result
}

/// Sends text on in batches at most every 100 ms, so a fast model doesn't flood the window.
pub(crate) struct Batcher<F: FnMut(String)> {
    send: F,
    pending: String,
    last: Instant,
}

impl<F: FnMut(String)> Batcher<F> {
    pub(crate) fn new(send: F) -> Self {
        Batcher { send, pending: String::new(), last: Instant::now() }
    }

    pub(crate) fn push(&mut self, text: &str) {
        self.pending.push_str(text);
        if self.last.elapsed() >= Duration::from_millis(100) {
            self.flush();
        }
    }

    pub(crate) fn flush(&mut self) {
        if !self.pending.is_empty() {
            (self.send)(std::mem::take(&mut self.pending));
        }
        self.last = Instant::now();
    }
}

pub(crate) async fn test_model(server: &Server, model: &str, on_text: &mut (dyn FnMut(&str) + Send)) -> EngineResult<TestResult> {
    match server.provider {
        Provider::Ollama => ollama::chat(&server.address, model, on_text).await,
        _ => openai::chat(&server.api, model, on_text).await,
    }
}

/// Pulls a model into Ollama or Docker Model Runner, reporting each layer as it moves.
#[crate::telemetry::command]
pub async fn models_pull(state: State<'_, AppState>, server: ServerRef, model: String, job_id: String, on_progress: Channel<PullProgress>) -> EngineResult<()> {
    ensure_on()?;
    let model = model_name(&model)?;
    if !server.provider.manages() {
        return Err(EngineError::Unsupported(format!("{} gets its own models. Quayside pulls into Ollama and Docker Model Runner.", server.provider.name())));
    }
    let server = found(&server).await?;
    let token = state.start_job(&job_id)?;
    let mut last: Option<Instant> = None;
    let mut report = |progress: &PullProgress, force: bool| {
        // At most one update every 100 ms, and always the last one.
        if force || last.is_none_or(|at| at.elapsed() >= Duration::from_millis(100)) {
            last = Some(Instant::now());
            let _ = on_progress.send(progress.clone());
        }
    };
    let result = tokio::select! {
        r = pull(&server, &model, &mut report) => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    forget();
    crate::telemetry::outcome("model.pulled", format_args!("Pull {model} into {}", server.name), &[("model.provider", server.provider.id().into())], &result);
    result
}

pub(crate) async fn pull(server: &Server, model: &str, report: &mut (dyn FnMut(&PullProgress, bool) + Send)) -> EngineResult<()> {
    match server.provider {
        Provider::Ollama => ollama::pull(&server.address, model, report).await,
        Provider::ModelRunner => runner::pull(&server.address, model, report).await,
        other => Err(EngineError::Unsupported(format!("{} gets its own models.", other.name()))),
    }
}

/// Removes a model from the server that keeps it, and scans again.
#[crate::telemetry::command]
pub async fn models_remove(server: ServerRef, model: String) -> EngineResult<ModelsView> {
    ensure_on()?;
    let model = model_name(&model)?;
    if !server.provider.manages() {
        return Err(EngineError::Unsupported(remove_elsewhere(server.provider)));
    }
    let server = found(&server).await?;
    let result = match server.provider {
        Provider::Ollama => ollama::remove(&server.address, &model).await,
        _ => runner::remove(&server.address, &model).await,
    };
    crate::telemetry::outcome(
        "model.removed",
        format_args!("Remove {model} from {}", server.name),
        &[("model.provider", server.provider.id().into())],
        &result,
    );
    result?;
    Ok(scan(true).await)
}

/// Where a server's own models are removed, for the servers that keep theirs themselves.
pub fn remove_elsewhere(provider: Provider) -> String {
    match provider {
        Provider::LmStudio => "LM Studio removes its models from its My Models page.".into(),
        Provider::FoundryLocal => "Foundry Local removes its models with foundry cache remove.".into(),
        Provider::AiLab => "Podman AI Lab removes its models from its Models page in Podman Desktop.".into(),
        Provider::LlamaCpp => "llama.cpp's server serves the model file it was started with.".into(),
        other => format!("{} keeps its own models.", other.name()),
    }
}
