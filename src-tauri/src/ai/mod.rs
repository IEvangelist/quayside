//! AI in Quayside (docs/ai.md): the AI page's setup and the assist panel. Off until a provider is
//! chosen; secrets are redacted before anything is sent; the assistant investigates with Quayside's
//! own tools, and nothing changes until the user approves it in the panel.
//!
//! Every provider goes through the Copilot SDK. Its runtime is a child process Quayside starts on
//! the first request and stops after a few idle minutes, so AI costs nothing while unused.

mod agent;
pub(crate) mod context;
pub(crate) mod fix;
mod provider;
pub mod redact;
mod runtime;
pub(crate) mod secrets;
mod usage;
pub mod voice;

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use copilot_sdk::{Client, session::Session};
use serde::Serialize;
use tauri::{AppHandle, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend, ObjectType, compose,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    persist,
    state::AppState,
    telemetry::{self, Call, CallKind, Outcome},
};
use context::{AssistInput, AssistKind, Built, ContainerTrouble, FailedCommand, JobFacts};
use provider::{AiSettings, Credential, Plan, ProviderKind};
use runtime::RuntimeStatus;
use secrets::Secret;

/// The runtime stops after this long without a request, giving its memory back.
const IDLE: Duration = Duration::from_secs(300);
/// The name the assistant's tool calls go by, so the change timeline credits them to it.
pub(crate) const AGENT_CLIENT: &str = agent::CLIENT;
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// The longest the model may work on one question (time spent in tools and waiting on the user
/// aside), and the longest silence while it works.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(240);
const QUIET_TIMEOUT: Duration = Duration::from_secs(120);
/// How often a turn checks its clocks between events.
const TICK: Duration = Duration::from_millis(500);
/// Previews kept for Send: the newest few, so a forgotten preview doesn't linger.
const KEEP_PREPARED: usize = 8;
/// Conversations kept open for follow-ups: the newest few; older ones end.
const KEEP_CONVERSATIONS: usize = 4;
/// The longest follow-up question.
const MAX_QUESTION: usize = 4_000;
/// Added to a background diagnosis's request, so the model knows up front that it can only read.
const BACKGROUND_NOTE: &str = "\n\nThis is a background diagnosis: nobody is watching, so you can only read. Tools that change anything are refused and nothing asks the user. Find the cause with read-only tools, then answer with what you found and the fix as exact steps for the user to approve later.";

struct Live {
    key: String,
    client: Client,
    used: Instant,
}

/// A built request waiting to be sent, exactly as previewed.
struct Prepared {
    id: String,
    engine: crate::engine::model::EngineKind,
    plan: Plan,
    built: Built,
    fix: Option<FixSource>,
    refine: Option<RefineSource>,
}

#[derive(Clone)]
struct FixSource {
    file: PathBuf,
    source: String,
    finding: String,
}

/// Containerize a Folder's drafts that Refine with AI changes, never on disk: as the page sent
/// them, and with every answer's changes so far, which the next answer builds on.
#[derive(Clone)]
struct RefineSource {
    folder: PathBuf,
    sent: Vec<crate::craft::scaffold::refine::DraftFile>,
    drafts: Vec<crate::craft::scaffold::refine::DraftFile>,
}

/// An assist session kept open so the user can ask follow-ups in the same panel.
struct Conversation {
    id: String,
    engine: crate::engine::model::EngineKind,
    kind: AssistKind,
    plan: Plan,
    session: Arc<Session>,
    runner: Arc<agent::Runner>,
    fix: Option<FixSource>,
    refine: Option<RefineSource>,
}

struct Inner {
    dir: PathBuf,
    settings: Mutex<AiSettings>,
    live: tokio::sync::Mutex<Option<Live>>,
    prepared: Mutex<VecDeque<Prepared>>,
    conversations: tokio::sync::Mutex<VecDeque<Conversation>>,
    /// The approval cards of each running turn, by its job id, for Approve and Deny.
    turns: Mutex<HashMap<String, Arc<agent::Approvals>>>,
    /// Turns running now. A turn can outlast IDLE (its clocks pause for tools and approvals), so
    /// the idle stop waits for these rather than trusting the last time a turn started.
    running: std::sync::atomic::AtomicUsize,
}

/// Counts a running turn while it lives.
struct Working(Ai);

impl Drop for Working {
    fn drop(&mut self) {
        self.0.0.running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        self.0.touch();
    }
}

/// Whether the runtime has sat unused long enough to stop: no turn running, and none for IDLE.
fn idle_due(unused_for: Duration, running: usize) -> bool {
    running == 0 && unused_for >= IDLE
}

#[derive(Clone)]
pub struct Ai(Arc<Inner>);

impl Ai {
    /// `dir` is Quayside's data folder; settings go in `ai.json`, runtime state under `ai/`.
    pub fn new(dir: PathBuf) -> Self {
        let path = dir.join("ai.json");
        let mut settings = persist::load_json::<AiSettings>(&path);
        if let Some(s) = settings.as_mut()
            && s.migrate()
        {
            let _ = persist::write_json(&path, s);
        }
        Ai(Arc::new(Inner {
            dir,
            settings: Mutex::new(settings.unwrap_or_default()),
            live: tokio::sync::Mutex::new(None),
            prepared: Mutex::new(VecDeque::new()),
            conversations: tokio::sync::Mutex::new(VecDeque::new()),
            turns: Mutex::new(HashMap::new()),
            running: std::sync::atomic::AtomicUsize::new(0),
        }))
    }

    /// The settings in effect: the saved ones, with the provider off while an organization's
    /// managed settings don't allow it. The saved choice comes back once they do.
    fn settings(&self) -> AiSettings {
        let mut settings = self.0.settings.lock_safe().clone();
        if settings.provider != ProviderKind::Off && crate::policy::current().ai_refusal(provider_id(settings.provider)).is_some() {
            settings.provider = ProviderKind::Off;
        }
        settings
    }

    fn home(&self) -> EngineResult<PathBuf> {
        let home = self.0.dir.join("ai").join("home");
        std::fs::create_dir_all(&home).map_err(|e| EngineError::Io(format!("Quayside couldn't create its AI folder: {e}")))?;
        Ok(home)
    }

    fn view(&self) -> AiView {
        AiView {
            settings: self.settings(),
            has_provider_key: secrets::exists(Secret::ProviderKey),
            has_github_token: secrets::exists(Secret::GitHubToken),
            credential_store: secrets::SUPPORTED,
            runtime: runtime::status(&self.0.dir),
            ready: self.plan().ok().filter(|_| runtime::locate(&self.0.dir).is_some()).map(|p| format!("{} · {}", p.label, p.model_label)),
            managed: managed(&crate::policy::current()),
        }
    }

    fn plan(&self) -> EngineResult<Plan> {
        let settings = self.settings();
        let key = (settings.provider == ProviderKind::OpenAi).then(|| secrets::get(Secret::ProviderKey).ok().flatten()).flatten();
        let token = (settings.provider == ProviderKind::Copilot).then(|| secrets::get(Secret::GitHubToken).ok().flatten()).flatten();
        provider::plan(&settings, key, token).map_err(EngineError::InvalidInput)
    }

    /// Stops the runtime. Used when settings change, before removing it, and at exit.
    async fn stop(&self) {
        self.end_conversations().await;
        if let Some(live) = self.0.live.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), live.client.stop()).await;
        }
    }

    /// Ends every open conversation; their panels can still ask again.
    async fn end_conversations(&self) {
        let ended: Vec<Conversation> = self.0.conversations.lock().await.drain(..).collect();
        for c in ended {
            c.runner.end_turn();
            let _ = tokio::time::timeout(Duration::from_secs(3), c.session.disconnect()).await;
        }
    }

    /// Keeps a conversation for follow-ups, ending the oldest past the limit.
    async fn keep(&self, conversation: Conversation) {
        let old = {
            let mut list = self.0.conversations.lock().await;
            list.push_back(conversation);
            let extra = list.len().saturating_sub(KEEP_CONVERSATIONS);
            list.drain(..extra).collect::<Vec<_>>()
        };
        for c in old {
            let _ = tokio::time::timeout(Duration::from_secs(3), c.session.disconnect()).await;
        }
    }

    /// Refine with AI builds on its own answers: the conversation's next changes are made on these drafts.
    async fn refined(&self, conversation: &str, drafts: Vec<crate::craft::scaffold::refine::DraftFile>) {
        let mut list = self.0.conversations.lock().await;
        if let Some(source) = list.iter_mut().find(|c| c.id == conversation).and_then(|c| c.refine.as_mut()) {
            source.drafts = drafts;
        }
    }

    pub fn force_stop(&self) {
        if let Ok(mut live) = self.0.live.try_lock()
            && let Some(live) = live.take()
        {
            live.client.force_stop();
        }
    }

    /// A running client for this plan's sign-in, started if needed.
    async fn client(&self, plan: &Plan) -> EngineResult<Client> {
        let Some((exe, source)) = runtime::locate(&self.0.dir) else {
            return Err(EngineError::InvalidInput("Download the Copilot runtime on the AI page first.".into()));
        };
        // Quayside's own copy is checked whole, as `programs` says, before it starts.
        if source == "quayside"
            && let Some(dir) = exe.parent()
        {
            crate::programs::check_dir(dir).await?;
        }
        let key = match &plan.credential {
            Credential::None => format!("byok|{}", exe.display()),
            Credential::LoggedInUser => format!("user|{}", exe.display()),
            Credential::Token(t) => format!("token:{}|{}", fix::fingerprint(t), exe.display()),
        };
        let mut live = self.0.live.lock().await;
        if let Some(l) = live.as_mut()
            && l.key == key
        {
            l.used = Instant::now();
            return Ok(l.client.clone());
        }
        if let Some(old) = live.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), old.client.stop()).await;
        }
        let options = provider::client_options(&plan.credential, exe, self.home()?);
        let client = match tokio::time::timeout(START_TIMEOUT, Client::start(options)).await {
            Ok(Ok(client)) => client,
            Ok(Err(e)) => return Err(EngineError::Command { message: "Quayside couldn't start the Copilot runtime.".into(), detail: Some(redact::redact(&e.to_string()).text) }),
            Err(_) => return Err(EngineError::Timeout(START_TIMEOUT.as_secs())),
        };
        *live = Some(Live { key, client: client.clone(), used: Instant::now() });
        drop(live);
        self.stop_when_idle();
        Ok(client)
    }

    /// Marks a turn as running until the guard drops.
    fn working(&self) -> Working {
        self.0.running.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Working(self.clone())
    }

    fn stop_when_idle(&self) {
        let ai = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(IDLE).await;
                let mut live = ai.0.live.lock().await;
                let running = ai.0.running.load(std::sync::atomic::Ordering::SeqCst);
                if running > 0
                    && let Some(l) = live.as_mut()
                {
                    // Still answering: idle time starts when the last turn ends.
                    l.used = Instant::now();
                }
                match live.as_ref() {
                    None => return,
                    Some(l) if idle_due(l.used.elapsed(), running) => {
                        if let Some(l) = live.take() {
                            drop(live);
                            ai.end_conversations().await;
                            let _ = tokio::time::timeout(Duration::from_secs(5), l.client.stop()).await;
                            let pruner = ai.clone();
                            let _ = tauri::async_runtime::spawn_blocking(move || pruner.prune_runtimes()).await;
                        }
                        return;
                    }
                    Some(_) => {}
                }
            }
        });
    }

    /// Clears out runtimes an earlier Quayside downloaded, once this version's is in place, and
    /// only while no runtime is running. False when it couldn't run now.
    pub fn prune_runtimes(&self) -> bool {
        let idle = self.0.running.load(std::sync::atomic::Ordering::SeqCst) == 0 && self.0.live.try_lock().is_ok_and(|live| live.is_none());
        if idle {
            runtime::prune_old(&self.0.dir);
        }
        idle
    }

    fn touch(&self) {
        if let Ok(mut live) = self.0.live.try_lock()
            && let Some(l) = live.as_mut()
        {
            l.used = Instant::now();
        }
    }
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AiView {
    settings: AiSettings,
    has_provider_key: bool,
    has_github_token: bool,
    /// Whether keys can be kept in the OS credential store here.
    credential_store: bool,
    runtime: RuntimeStatus,
    /// Where assists go and with which model, once the provider is fully set up: "GitHub Copilot · Auto".
    ready: Option<String>,
    /// What an organization's managed settings allow, when they limit AI.
    managed: Option<AiManaged>,
}

/// The providers an organization allows (none when it turned AI off), and where it says so.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiManaged {
    allowed: Vec<String>,
    source: String,
}

fn managed(policy: &crate::policy::Policy) -> Option<AiManaged> {
    if let Some((true, source)) = policy.boolean("ai.off") {
        return Some(AiManaged { allowed: Vec::new(), source: source.to_string() });
    }
    policy.strings("ai.allowedProviders").map(|(allowed, source)| AiManaged { allowed, source: source.to_string() })
}

/// A provider's name in `ai.json` and in managed settings.
fn provider_id(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Off => "off",
        ProviderKind::Copilot => "copilot",
        ProviderKind::OpenAi => "openAi",
        ProviderKind::Local => "local",
    }
}

#[crate::telemetry::command]
pub fn ai_settings(ai: State<'_, Ai>) -> AiView {
    ai.view()
}

#[crate::telemetry::command]
pub async fn ai_settings_save(ai: State<'_, Ai>, mut settings: AiSettings) -> EngineResult<AiView> {
    if settings.provider != ProviderKind::Off
        && let Some(reason) = crate::policy::current().ai_refusal(provider_id(settings.provider))
    {
        return Err(EngineError::InvalidInput(reason));
    }
    settings.version = provider::SETTINGS_VERSION;
    let previous = ai.settings();
    persist::write_json(&ai.0.dir.join("ai.json"), &settings).map_err(|e| EngineError::Io(format!("Quayside couldn't save the AI settings: {e}")))?;
    *ai.0.settings.lock_safe() = settings.clone();
    if previous.provider != settings.provider || previous.github_auth != settings.github_auth {
        ai.stop().await;
    }
    if settings.provider == ProviderKind::Off {
        ai.0.prepared.lock_safe().clear();
    }
    Ok(ai.view())
}

#[crate::telemetry::command]
pub async fn ai_secret_save(ai: State<'_, Ai>, secret: Secret, value: String) -> EngineResult<AiView> {
    let value = value.trim();
    if value.is_empty() {
        return Err(EngineError::InvalidInput("Paste the key first.".into()));
    }
    secrets::set(secret, value).map_err(|e| EngineError::Io(format!("Quayside couldn't save it in the credential store: {e}")))?;
    ai.stop().await;
    Ok(ai.view())
}

#[crate::telemetry::command]
pub async fn ai_secret_forget(ai: State<'_, Ai>, secret: Secret) -> EngineResult<AiView> {
    secrets::delete(secret).map_err(|e| EngineError::Io(format!("Quayside couldn't remove it from the credential store: {e}")))?;
    ai.stop().await;
    Ok(ai.view())
}

#[crate::telemetry::command]
pub async fn ai_runtime_install(state: State<'_, AppState>, ai: State<'_, Ai>, job_id: String, on_output: Channel<String>) -> EngineResult<AiView> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = runtime::install(&ai.0.dir, &token, &mut log).await;
    state.finish_job(&job_id);
    if result.is_ok() {
        let ai = ai.inner().clone();
        tauri::async_runtime::spawn_blocking(move || ai.prune_runtimes());
    }
    result.map(|()| ai.view())
}

#[crate::telemetry::command]
pub async fn ai_runtime_remove(ai: State<'_, Ai>) -> EngineResult<AiView> {
    ai.stop().await;
    runtime::remove(&ai.0.dir)?;
    Ok(ai.view())
}

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CopilotStatus {
    signed_in: bool,
    login: Option<String>,
    /// How Quayside is signed in, in words: "GitHub CLI".
    source: Option<String>,
    message: Option<String>,
}

fn auth_source(kind: Option<&str>) -> Option<String> {
    Some(
        match kind? {
            "user" => "your Copilot CLI sign-in",
            "gh-cli" => "GitHub CLI",
            "env" => "a GitHub token in the environment",
            "token" => "the token you saved",
            other => other,
        }
        .to_string(),
    )
}

/// Who Quayside is signed in to GitHub as for Copilot, and how.
#[crate::telemetry::command]
pub async fn ai_copilot_status(ai: State<'_, Ai>) -> EngineResult<CopilotStatus> {
    let mut settings = ai.settings();
    settings.provider = ProviderKind::Copilot;
    let token = secrets::get(Secret::GitHubToken).ok().flatten();
    let plan = match provider::plan(&settings, None, token) {
        Ok(plan) => plan,
        Err(message) => return Ok(CopilotStatus { message: Some(message), ..Default::default() }),
    };
    let client = ai.client(&plan).await?;
    let status = client.get_auth_status().await.map_err(|e| EngineError::Command { message: "Quayside couldn't ask Copilot who's signed in.".into(), detail: Some(e.to_string()) })?;
    Ok(CopilotStatus {
        signed_in: status.is_authenticated,
        login: status.login.filter(|l| !l.is_empty()),
        source: if status.is_authenticated { auth_source(status.auth_type.as_deref()) } else { None },
        message: (!status.is_authenticated).then(|| status.status_message.unwrap_or_else(|| "Not signed in.".into())),
    })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    id: String,
    name: String,
}

/// The models the chosen provider offers: Copilot's list, or the endpoint's `/models`.
#[crate::telemetry::command]
pub async fn ai_models(ai: State<'_, Ai>) -> EngineResult<Vec<ModelOption>> {
    let settings = ai.settings();
    match settings.provider {
        ProviderKind::Off => Ok(Vec::new()),
        ProviderKind::Copilot => {
            let plan = ai.plan()?;
            let client = ai.client(&plan).await?;
            let models = client.list_models().await.map_err(|e| EngineError::Command { message: "Copilot didn't list its models.".into(), detail: Some(e.to_string()) })?;
            Ok(models.into_iter().map(|m| ModelOption { id: m.id, name: m.name }).collect())
        }
        ProviderKind::OpenAi | ProviderKind::Local => {
            let base = endpoint_of(&settings)?;
            let key = (settings.provider == ProviderKind::OpenAi).then(|| secrets::get(Secret::ProviderKey).ok().flatten()).flatten();
            let ids = endpoint_models(&base, key.as_deref()).await.map_err(EngineError::InvalidInput)?;
            Ok(ids.into_iter().map(|id| ModelOption { name: id.clone(), id }).collect())
        }
    }
}

fn endpoint_of(settings: &AiSettings) -> EngineResult<String> {
    let (raw, sends_key) = match settings.provider {
        ProviderKind::Local => (settings.local_endpoint_or_default().to_string(), false),
        _ => (settings.endpoint.clone(), secrets::exists(Secret::ProviderKey)),
    };
    provider::normalize_endpoint(&raw, sends_key).map_err(EngineError::InvalidInput)
}

#[derive(serde::Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(serde::Deserialize)]
struct ModelEntry {
    id: String,
}

/// Listing an endpoint's models: a short call with a small answer.
const MODEL_LIST: crate::http::Purpose = crate::http::Purpose::Api(Duration::from_secs(10));

async fn endpoint_models(base: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    let client = crate::http::client(MODEL_LIST).map_err(|e| e.to_string())?;
    list_models(&client, base, key).await
}

async fn list_models(client: &reqwest::Client, base: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    use crate::telemetry::TimedSend;
    let mut request = client.get(format!("{base}/models"));
    if let Some(key) = key {
        let azure = reqwest::Url::parse(base).ok().and_then(|u| u.host_str().map(|h| h.ends_with(".azure.com"))).unwrap_or(false);
        request = if azure { request.header("api-key", key) } else { request.bearer_auth(key) };
    }
    let response = request.send_timed().await.map_err(|e| {
        if e.is_connect() || e.is_timeout() { format!("Nothing answered at {base}. Check the address, and that the server is running.") } else { format!("Couldn't reach {base}: {e}") }
    })?;
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err("The endpoint turned the key down. Check the key and that it can use this endpoint.".into()),
        404 => return Err(format!("{base} answered, but doesn't list models there. OpenAI-compatible addresses usually end in /v1.")),
        code => return Err(format!("{base} answered with HTTP {code}.")),
    }
    let list: ModelList =
        crate::http::json_capped(response, MODEL_LIST.max_body()).await.map_err(|e| format!("The endpoint's model list couldn't be read: {e}"))?;
    let mut ids: Vec<String> = list.data.into_iter().map(|m| m.id).collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    ok: bool,
    message: String,
    models: Vec<String>,
}

/// Test Connection: whether the endpoint answers, and which models it has.
#[crate::telemetry::command]
pub async fn ai_test(ai: State<'_, Ai>) -> EngineResult<ConnectionTest> {
    let settings = ai.settings();
    if !matches!(settings.provider, ProviderKind::OpenAi | ProviderKind::Local) {
        return Err(EngineError::InvalidInput("Test Connection checks an endpoint; choose one first.".into()));
    }
    let key = (settings.provider == ProviderKind::OpenAi).then(|| secrets::get(Secret::ProviderKey).ok().flatten()).flatten();
    Ok(connection_test(&settings, key.as_deref()).await)
}

async fn connection_test(settings: &AiSettings, key: Option<&str>) -> ConnectionTest {
    let base = match endpoint_of(settings) {
        Ok(base) => base,
        Err(e) => return ConnectionTest { ok: false, message: e.to_string(), models: Vec::new() },
    };
    match endpoint_models(&base, key).await {
        Ok(models) => {
            let foundry = settings.provider == ProviderKind::Local && settings.local_preset == provider::LocalPreset::FoundryLocal;
            let downloaded = if foundry && !models.is_empty() { foundry_downloaded().await } else { None };
            connection_result(settings, &base, models, downloaded)
        }
        Err(message) => ConnectionTest { ok: false, message, models: Vec::new() },
    }
}

/// What Test Connection says about the endpoint's `models`, and for Foundry Local, the models
/// downloaded on this PC.
fn connection_result(settings: &AiSettings, base: &str, models: Vec<String>, downloaded: Option<Vec<FoundryModel>>) -> ConnectionTest {
    let chosen = if settings.provider == ProviderKind::Local { &settings.local_model } else { &settings.endpoint_model }.trim();
    // Azure lists its models, not the deployment names requests use.
    let azure = reqwest::Url::parse(base).ok().and_then(|u| u.host_str().map(provider::is_azure)).unwrap_or(false);
    let missing = !azure && !chosen.is_empty() && !models.iter().any(|m| m == chosen);
    let n = models.len();
    let count = format!("{n} {}", if n == 1 { "model" } else { "models" });
    let alias_of = downloaded.as_deref().and_then(|d| d.iter().find(|m| m.alias.eq_ignore_ascii_case(chosen)));
    let message = match (n, alias_of) {
        (0, _) => format!("{base} answered, but lists no models yet."),
        (_, Some(m)) if missing => format!("{base} answered, but Foundry Local takes a model's id rather than its alias: choose {}.", m.id),
        _ if missing => {
            let pull = if settings.provider == ProviderKind::Local && settings.local_preset == provider::LocalPreset::Ollama { format!(" Get it with `ollama pull {chosen}`.") } else { String::new() };
            format!("{base} answered with {count}, but not {chosen}.{pull}")
        }
        _ => format!("{base} answered with {count}."),
    };
    // Foundry Local lists its whole catalog; the models it has downloaded are the useful choices.
    let models = match downloaded.filter(|d| !d.is_empty()) {
        Some(d) => {
            let mut ids: Vec<String> = d.into_iter().map(|m| m.id).collect();
            ids.sort();
            ids
        }
        None => models,
    };
    ConnectionTest { ok: n > 0 && !missing, message, models }
}

#[derive(serde::Deserialize, Debug)]
struct FoundryModel {
    alias: String,
    id: String,
}

/// The models in Foundry Local's cache, from `foundry cache ls -o json`.
async fn foundry_downloaded() -> Option<Vec<FoundryModel>> {
    #[derive(serde::Deserialize)]
    struct Cache {
        models: Vec<FoundryModel>,
    }
    let exe = crate::engine::cli::find_executable("foundry", &[])?;
    let out = crate::engine::cli::run(&exe, &["cache".into(), "ls".into(), "-o".into(), "json".into()], Duration::from_secs(15)).await.ok()?;
    serde_json::from_str::<Cache>(out.get(out.find('{')?..)?.trim()).ok().map(|c| c.models)
}

/// Foundry Local listens on a port it picks; its CLI says which.
#[crate::telemetry::command]
pub async fn ai_local_detect(preset: provider::LocalPreset) -> Option<String> {
    if preset != provider::LocalPreset::FoundryLocal {
        return Some(preset.default_endpoint().to_string()).filter(|e| !e.is_empty());
    }
    let exe = crate::engine::cli::find_executable("foundry", &[])?;
    let re = regex::Regex::new(r"https?://(?:localhost|127\.0\.0\.1|\[::1\]):\d+").ok()?;
    // `server status` from 0.14; `service status` before that.
    for group in ["server", "service"] {
        if let Ok(out) = crate::engine::cli::run(&exe, &[group.into(), "status".into()], Duration::from_secs(8)).await
            && let Some(found) = re.find(&out)
        {
            return Some(format!("{}/v1", found.as_str()));
        }
    }
    None
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    id: String,
    assist: AssistKind,
    name: &'static str,
    /// Where it goes, in words.
    provider: String,
    model: String,
    system: String,
    prompt: String,
    redactions: usize,
    /// The AI page's "Preview requests before sending".
    confirm: bool,
}

/// The most recent failed engine command within a job's run, from the Diagnostics call log. Calls
/// Quayside made in the background at the same time aren't the job's.
fn failed_command(job: &JobFacts) -> Option<FailedCommand> {
    let start = job.started_ms?.saturating_sub(1_000);
    let end = job.ended_ms.unwrap_or(u64::MAX).saturating_add(1_000);
    telemetry::since(0)
        .into_iter()
        .rev()
        .find(|c| {
            !c.background
                && matches!(c.kind, CallKind::Command | CallKind::Stream)
                && matches!(c.outcome, Outcome::Error | Outcome::TimedOut)
                && c.at >= start
                && c.at <= end
        })
        .map(|c| FailedCommand { command: c.detail, error: c.error, status: c.status })
}

/// Builds a request: redacted facts, the provider and model, ready for the preview and for Send.
#[crate::telemetry::command]
pub async fn ai_assist_prepare(state: State<'_, AppState>, ai: State<'_, Ai>, input: AssistInput) -> EngineResult<Preview> {
    let plan = ai.plan()?;
    if runtime::locate(&ai.0.dir).is_none() {
        return Err(EngineError::InvalidInput("Download the Copilot runtime on the AI page first.".into()));
    }
    let engine = input.engine();
    let mut fix_source = None;
    let mut refine_source = None;
    let built = match &input {
        AssistInput::Failure { job, .. } => context::failure(engine, job, failed_command(job).as_ref()),
        AssistInput::LogEntry { entry, .. } => context::log_entry(engine, entry),
        AssistInput::Trace { trace, .. } => context::trace(engine, trace),
        AssistInput::Fix { file, finding, .. } => {
            let path = compose::find_file(Path::new(file))?;
            let source = std::fs::read_to_string(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display())))?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "compose.yaml".into());
            let mut built = context::suggest_fix(engine, finding, &name, &source);
            // The tools find files by app, so the assistant needs the app's name.
            if let Ok((project, _)) = compose::load_lenient(&path) {
                built.prompt.push_str(&format!("\nApp: {}", project.name));
            }
            fix_source = Some(FixSource { file: path, source, finding: finding.id.clone() });
            built
        }
        AssistInput::Container { id, trouble, at, .. } => {
            container_built(engine, &state.backend_for(engine)?, &state.data_dir(), id, Some(*trouble), *at).await?
        }
        AssistInput::App { name, at, .. } => app_built(engine, &state.backend_for(engine)?, &state.data_dir(), name, *at).await?,
        AssistInput::KubeApp { id, .. } => kube_app_built(&state.data_dir(), id).await?,
        AssistInput::Vulnerability { image, vulnerability, .. } => {
            let backend = state.backend_for(engine)?;
            let ctx = image_context(&state, &backend, engine, image).await;
            context::vulnerability(engine, image, vulnerability, &ctx)
        }
        AssistInput::Insight { insight, .. } => insight_built(engine, state.backend_for(engine).ok().as_ref(), &state.data_dir(), insight).await,
        AssistInput::Ask { question, context: page, .. } => {
            let question: String = question.trim().chars().take(MAX_QUESTION).collect();
            if question.is_empty() {
                return Err(EngineError::InvalidInput("Type a question first.".into()));
            }
            let facts = ask_facts(&state, engine, page).await;
            context::ask(engine, &question, page, &facts)
        }
        AssistInput::Dockerfile { build, .. } => {
            let running = |job: &str| state.job_running(job);
            dockerfile_built(engine, &state.backend_for(engine)?, &state.data_dir(), &running, build).await?
        }
        AssistInput::Harden { name, .. } => harden_built(engine, &state.backend_for(engine)?, &state.data_dir(), name).await?,
        AssistInput::Space { .. } => space_built(engine, &state.backend_for(engine)?).await?,
        AssistInput::Performance { id, .. } => performance_built(engine, &state.backend_for(engine)?, &state.data_dir(), id).await?,
        AssistInput::Containerize { folder, files, .. } => {
            crate::craft::scaffold::refine::checked(files)?;
            let (folder, drafts) = (PathBuf::from(folder), files.clone());
            let (at, kept) = (folder.clone(), drafts.clone());
            let facts = tokio::task::spawn_blocking(move || containerize_facts(&at, kept)).await.map_err(|e| EngineError::Io(e.to_string()))??;
            refine_source = Some(RefineSource { folder, sent: drafts.clone(), drafts });
            context::containerize(engine, &facts)
        }
    };
    let id = format!("{:016x}", rand_id());
    let preview = Preview {
        id: id.clone(),
        assist: built.kind,
        name: built.kind.name(),
        provider: plan.label.clone(),
        model: plan.model_label.clone(),
        system: built.system.clone(),
        prompt: built.prompt.clone(),
        redactions: built.redactions,
        confirm: ai.settings().preview,
    };
    let mut prepared = ai.0.prepared.lock_safe();
    prepared.push_back(Prepared { id, engine, plan, built, fix: fix_source, refine: refine_source });
    while prepared.len() > KEEP_PREPARED {
        prepared.pop_front();
    }
    Ok(preview)
}

// ───────────── Facts for assists, shared with the MCP server's prompts ─────────────

/// What Containerize a Folder finds in `folder` now, and Quayside's checks of the drafted Dockerfile.
fn containerize_facts(folder: &Path, drafts: Vec<crate::craft::scaffold::refine::DraftFile>) -> EngineResult<context::ContainerizeFacts> {
    use crate::craft::scaffold::{self, detect::Fact, refine};
    let proposal = scaffold::propose(folder, &scaffold::Choices::default())?;
    let report = proposal.report.ok_or_else(|| EngineError::InvalidInput("Quayside no longer finds a project in that folder.".into()))?;
    let fact = |label: &str, f: &Fact| {
        let from = f.from.as_deref().map(|s| format!(" (from {s})")).unwrap_or_else(|| " (Quayside's default)".into());
        format!("{label}: {}{from}", f.value)
    };
    let mut found = vec![format!("Stack: {}", report.label)];
    found.extend(report.framework.map(|f| format!("Framework: {f}")));
    found.push(fact("Runtime version", &report.version));
    found.push(fact("Installs with", &report.tool));
    found.extend(report.entry.as_ref().map(|e| fact("Runs", e)));
    found.extend(report.port.as_ref().map(|p| fact("Port", p)));
    let findings = refine::check_draft(folder, &drafts)
        .iter()
        .map(|f| format!("{} on line {} ({}): {}", f.rule, f.line, format!("{:?}", f.severity).to_ascii_lowercase(), f.title))
        .collect();
    Ok(context::ContainerizeFacts {
        folder: folder.to_string_lossy().into_owned(),
        found,
        evidence: report.evidence.iter().map(|e| format!("{}: {}", e.file, e.says)).collect(),
        notes: report.notes,
        findings,
        drafts,
    })
}

/// Why a container needs a look: its health check failing, or anything else (an exit, a restart loop).
pub(crate) fn trouble_of(c: &context::ContainerFacts) -> ContainerTrouble {
    if c.health_status.as_deref() == Some("unhealthy") { ContainerTrouble::Unhealthy } else { ContainerTrouble::Stopped }
}

/// A container's state and last lines, and what the change timeline recorded about it: the latest
/// changes, or those around `at` with its logs from then. Without `trouble`, what the container is
/// doing now decides it.
pub(crate) async fn container_built(
    engine: EngineKind,
    backend: &Backend,
    data_dir: &Path,
    id: &str,
    trouble: Option<ContainerTrouble>,
    at: Option<i64>,
) -> EngineResult<Built> {
    let raw = backend.inspect(ObjectType::Container, id).await?;
    let facts = context::container_facts(&raw);
    let logs = recent_logs(backend, id, 40).await;
    let notes = notes_of(data_dir, engine, facts.app.as_deref());
    let mut recorded =
        context::Changes { lines: crate::timeline::evidence(engine, &crate::timeline::Subject::Container(facts.name.clone()), at, 20), at, logs: Vec::new() };
    if let Some(at) = at {
        recorded.logs = crate::timeline::logs_around(backend, id, at, 60).await;
    }
    Ok(context::container(engine, trouble.unwrap_or_else(|| trouble_of(&facts)), &facts, &logs, &notes, &recorded))
}

/// The notes saved about an app (a Compose app's name or a Kubernetes app's id), newest first.
fn notes_of(data_dir: &Path, engine: EngineKind, app: Option<&str>) -> Vec<crate::notes::Note> {
    app.map(|a| crate::notes::list(data_dir, Some(engine), a)).unwrap_or_default()
}

async fn compose_app(engine: EngineKind, backend: &Backend, data_dir: &Path, name: &str) -> EngineResult<crate::appmodel::AppModel> {
    let containers = crate::apps::containers(backend).await?;
    crate::apps::summarize(&containers, data_dir, engine)
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| EngineError::InvalidInput(format!("Quayside can't find the app {name} any more.")))
}

/// A Compose app's model, the last lines of up to three struggling containers, its checks, and what
/// the change timeline recorded: the latest changes, or those around `at`.
pub(crate) async fn app_built(engine: EngineKind, backend: &Backend, data_dir: &Path, name: &str, at: Option<i64>) -> EngineResult<Built> {
    let model = compose_app(engine, backend, data_dir, name).await?;
    let mut logs = Vec::new();
    for c in model.workloads.iter().flat_map(|w| &w.containers).filter(|c| struggling(c)).take(3) {
        if let Some(id) = &c.container_id {
            logs.push((c.name.clone(), recent_logs(backend, id, 20).await));
        }
    }
    let findings = match &model.file {
        Some(file) => crate::preflight::run(backend, Path::new(file)).await.findings,
        None => Vec::new(),
    };
    let recorded =
        context::Changes { lines: crate::timeline::evidence(engine, &crate::timeline::Subject::App(name.to_string()), at, 30), at, logs: Vec::new() };
    Ok(context::app(engine, &model, &logs, &findings, &notes_of(data_dir, engine, Some(name)), &recorded))
}

/// A Kubernetes app's model and the last lines of up to three troubled containers.
pub(crate) async fn kube_app_built(data_dir: &Path, id: &str) -> EngineResult<Built> {
    let (k, model) = crate::kube::find_app(data_dir, id, &[]).await?;
    let ns = model.kube.as_ref().map(|i| i.namespace.clone()).unwrap_or_default();
    let mut logs = Vec::new();
    let troubled = model.workloads.iter().flat_map(|w| &w.containers).filter(|c| c.reason.is_some() || struggling(c) || c.health == Some(crate::engine::model::Health::Starting));
    for c in troubled.take(3) {
        // A finished Job or a scaled-down workload stands in for its pod; there are no logs to read then.
        if let (Some(pod), Some(container)) = (c.container_id.as_deref().filter(|p| !p.contains('/')), &c.container_name)
            && let Ok(lines) = crate::kube::actions::recent_logs(&k, &ns, pod, container, 20).await
        {
            logs.push((format!("{} in {pod}", c.name), lines.into_iter().map(|(_, l)| l).collect()));
        }
    }
    Ok(context::kube_app(&model, &logs, &crate::notes::list(data_dir, None, id)))
}

/// An insight, with the container's state and last lines when it's about one that's still there.
pub(crate) async fn insight_built(engine: EngineKind, backend: Option<&Backend>, data_dir: &Path, insight: &context::InsightFacts) -> Built {
    let mut facts = None;
    let mut logs = Vec::new();
    if insight.subject.kind == "container"
        && let Some(backend) = backend
        && let Ok(raw) = backend.inspect(ObjectType::Container, &insight.subject.id).await
    {
        facts = Some(context::container_facts(&raw));
        logs = recent_logs(backend, &insight.subject.id, 30).await;
    }
    let app = match &facts {
        Some(c) => c.app.as_deref(),
        None if insight.subject.kind == "app" => Some(if insight.subject.id.is_empty() { insight.subject.name.as_str() } else { insight.subject.id.as_str() }),
        None => None,
    };
    let notes = notes_of(data_dir, engine, app);
    context::insight(engine, insight, facts.as_ref(), &logs, &notes)
}

/// A build's Dockerfile, .dockerignore and where its image's size comes from.
pub(crate) async fn dockerfile_built(engine: EngineKind, backend: &Backend, data_dir: &Path, job_running: &(dyn Fn(&str) -> bool + Sync), build: &str) -> EngineResult<Built> {
    Ok(context::dockerfile(engine, &dockerfile_facts(data_dir, job_running, backend, build).await?))
}

/// An app's compose file, model and checks, for hardening.
pub(crate) async fn harden_built(engine: EngineKind, backend: &Backend, data_dir: &Path, name: &str) -> EngineResult<Built> {
    let model = compose_app(engine, backend, data_dir, name).await?;
    let file = model
        .file
        .clone()
        .filter(|_| !model.missing)
        .ok_or_else(|| EngineError::InvalidInput(format!("Quayside doesn't know where {name}'s compose file is. Open it from the Apps page first.")))?;
    let path = compose::find_file(Path::new(&file))?;
    let source = std::fs::read_to_string(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display())))?;
    let findings = crate::preflight::run(backend, &path).await.findings;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "compose.yaml".into());
    Ok(context::harden(engine, &model, &file_name, &source, &findings, &notes_of(data_dir, engine, Some(name))))
}

pub(crate) async fn space_built(engine: EngineKind, backend: &Backend) -> EngineResult<Built> {
    Ok(context::space(engine, &backend.disk_overview().await?))
}

/// A container's limits, a stats sample and its last lines.
pub(crate) async fn performance_built(engine: EngineKind, backend: &Backend, data_dir: &Path, id: &str) -> EngineResult<Built> {
    let raw = backend.inspect(ObjectType::Container, id).await?;
    let facts = context::container_facts(&raw);
    let stats = backend.stats().await.ok().and_then(|list| list.into_iter().find(|s| s.name == facts.name || (!s.id.is_empty() && (id.starts_with(&s.id) || s.id.starts_with(id)))));
    let logs = recent_logs(backend, id, 40).await;
    let notes = notes_of(data_dir, engine, facts.app.as_deref());
    Ok(context::performance(engine, &facts, stats.as_ref(), &logs, &notes))
}

/// A container that explains why its app isn't up: stopped with an error, restarting or unhealthy.
fn struggling(c: &crate::appmodel::AppContainer) -> bool {
    use crate::engine::model::{ContainerState, Health};
    matches!(c.health, Some(Health::Unhealthy))
        || matches!(c.state, Some(ContainerState::Restarting | ContainerState::Dead))
        || (matches!(c.state, Some(ContainerState::Exited)) && c.exit_code.is_some_and(|x| x != 0))
}

/// The last `tail` lines a container wrote, both streams in time order, without escape codes.
async fn recent_logs(backend: &crate::engine::Backend, id: &str, tail: u32) -> Vec<String> {
    let Ok(id) = crate::engine::cli::operand(id, "container") else { return Vec::new() };
    let args = backend.argv(vec!["logs".into(), "--timestamps".into(), "--tail".into(), tail.to_string(), id]);
    let Ok(out) = crate::engine::cli::capture(&backend.exe, &args, crate::engine::QUERY_TIMEOUT).await else { return Vec::new() };
    let mut lines: Vec<(String, String)> = [&out.stdout, &out.stderr]
        .into_iter()
        .flat_map(|text| text.lines())
        .filter(|l| !l.trim().is_empty())
        .map(|raw| {
            let (stamp, rest) = crate::engine::parse::split_log_timestamp(&crate::engine::parse::strip_ansi(raw));
            (stamp.unwrap_or_default(), rest)
        })
        .collect();
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    let skip = lines.len().saturating_sub(tail as usize);
    lines.into_iter().skip(skip).map(|(_, l)| l).collect()
}

/// The scan report's source, the image's platform and base, and which containers use it.
async fn image_context(state: &AppState, backend: &crate::engine::Backend, engine: crate::engine::model::EngineKind, image: &str) -> context::ImageContext {
    let mut ctx = context::ImageContext::default();
    if let Some(report) = crate::security::report(&state.data_dir(), engine, image) {
        let used: Vec<String> = report
            .scanners
            .iter()
            .filter(|r| r.error.is_none())
            .map(|r| match &r.version {
                Some(v) => format!("{} {v}", r.kind.exe()),
                None => r.kind.exe().to_string(),
            })
            .collect();
        ctx.scanner = Some(used.join(", "));
        ctx.scanned = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(report.scanned_ms) * 1_000_000)
            .ok()
            .and_then(|t| t.format(time::macros::format_description!("[year]-[month]-[day] [hour]:[minute] UTC")).ok());
    }
    if let Ok(raw) = backend.inspect(ObjectType::Image, image).await {
        let raw = if let serde_json::Value::Array(a) = &raw { a.first().cloned().unwrap_or(raw) } else { raw };
        let os = raw.get("Os").and_then(|v| v.as_str());
        let arch = raw.get("Architecture").and_then(|v| v.as_str());
        ctx.platform = os.zip(arch).map(|(o, a)| format!("{o}/{a}"));
        ctx.base_image = raw.pointer("/Config/Labels/org.opencontainers.image.base.name").and_then(|v| v.as_str()).map(str::to_string);
    }
    if let Ok(containers) = backend.containers().await {
        let wanted = image.strip_suffix(":latest").unwrap_or(image);
        for c in containers.iter().filter(|c| c.image.strip_suffix(":latest").unwrap_or(&c.image) == wanted) {
            if c.state == crate::engine::model::ContainerState::Running {
                ctx.running.push(c.name.clone());
            } else {
                ctx.stopped.push(c.name.clone());
            }
        }
    }
    ctx
}

/// The engine at a glance, and what Quayside knows about the object on screen, for an Ask question.
/// Whatever can't be read is left out; the assistant can look further with its tools.
async fn ask_facts(state: &AppState, engine: crate::engine::model::EngineKind, page: &context::AskContext) -> context::AskFacts {
    use crate::engine::model::{ContainerState, Health};
    let mut facts = context::AskFacts::default();
    if let Some(s) = page.subject.as_ref().filter(|s| s.kind == "app") {
        facts.notes = crate::notes::list(&state.data_dir(), Some(engine), if s.id.is_empty() { &s.name } else { &s.id });
    }
    if let Some(subject) = page.subject.as_ref().filter(|s| s.kind == "app" && s.id.starts_with("k8s/"))
        && let Ok((k, model)) = crate::kube::find_app(&state.data_dir(), &subject.id, &[]).await
    {
        facts.subject.push(format!("Kubernetes app: {} (id {}), context {}", model.name, subject.id, k.context));
        facts.subject.push(format!("Status: {}", model.status.detail.clone().unwrap_or_else(|| format!("{:?}", model.status.phase))));
        facts.subject.extend(context::app_lines(&model));
        if let Some(info) = &model.kube {
            facts.subject.extend(info.events.iter().take(5).map(|e| format!("Event {}/{} {}: {}", e.object_kind, e.object_name, e.reason, e.message)));
        }
    }
    let Ok(backend) = state.backend_for(engine) else { return facts };
    if let Ok(containers) = backend.containers().await {
        let running = containers.iter().filter(|c| c.state == ContainerState::Running).count();
        facts.engine.push(format!("Containers: {running} running, {} not running", containers.len() - running));
        let troubled: Vec<&str> = containers
            .iter()
            .filter(|c| matches!(c.health, Some(Health::Unhealthy)) || matches!(c.state, ContainerState::Restarting | ContainerState::Dead))
            .map(|c| c.name.as_str())
            .take(10)
            .collect();
        if !troubled.is_empty() {
            facts.engine.push(format!("Restarting, dead or unhealthy: {}", troubled.join(", ")));
        }
        let apps: std::collections::BTreeSet<&str> = containers.iter().filter_map(|c| c.compose_project.as_deref()).collect();
        if !apps.is_empty() {
            facts.engine.push(format!("Apps with containers: {}", apps.into_iter().take(20).collect::<Vec<_>>().join(", ")));
        }
    }
    let Some(subject) = &page.subject else { return facts };
    match subject.kind.as_str() {
        "container" => {
            if let Ok(raw) = backend.inspect(ObjectType::Container, &subject.id).await {
                facts.subject = context::container_summary(&context::container_facts(&raw));
            }
        }
        "app" => {
            if let Ok(containers) = crate::apps::containers(&backend).await
                && let Some(model) = crate::apps::summarize(&containers, &state.data_dir(), engine).into_iter().find(|a| a.name == subject.id || a.name == subject.name)
            {
                facts.subject.push(format!("App: {}", model.name));
                facts.subject.push(format!("Compose file: {}", model.file.as_deref().unwrap_or("not known")));
                facts.subject.extend(context::app_lines(&model));
            }
        }
        "image" => {
            if let Ok(images) = backend.images().await {
                let wanted = subject.id.strip_suffix(":latest").unwrap_or(&subject.id);
                if let Some(i) = images.iter().find(|i| {
                    let tagged = format!("{}:{}", i.repository.as_deref().unwrap_or_default(), i.tag.as_deref().unwrap_or_default());
                    tagged.strip_suffix(":latest").unwrap_or(&tagged) == wanted || i.id == subject.id
                }) {
                    facts.subject.push(format!("Image size: {}", i.size_bytes.map(context::bytes).unwrap_or_else(|| "not reported".into())));
                    if let Some(n) = i.containers {
                        facts.subject.push(format!("Containers using it: {n}"));
                    }
                }
            }
        }
        "build" => {
            if let Ok(r) = crate::builds::get(&state.data_dir(), &subject.id, |id| state.job_running(id)) {
                facts.subject.push(format!("Build id: {}", r.id));
                facts.subject.push(format!("Tags: {}", r.spec.tags.join(", ")));
                facts.subject.push(format!("Status: {}", serde_json::to_value(r.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()));
                facts.subject.push(format!("Folder: {}", r.spec.context));
                if let Some(e) = r.error {
                    facts.subject.push(format!("Error: {e}"));
                }
            }
        }
        _ => {}
    }
    facts
}

/// A build's Dockerfile and .dockerignore, and where its image's size comes from.
async fn dockerfile_facts(data_dir: &Path, job_running: &(dyn Fn(&str) -> bool + Sync), backend: &crate::engine::Backend, id: &str) -> EngineResult<context::DockerfileFacts> {
    use crate::engine::build::StepStatus;
    let record = crate::builds::get(data_dir, id.trim(), job_running)?;
    let file = crate::builds::dockerfile(&record)?;
    let files = crate::mcp::files::AppFiles::for_build(&record.spec.context, record.spec.dockerfile.as_deref());
    let shown = std::fs::canonicalize(&file.path).map(|p| files.shown(&p)).unwrap_or_else(|_| file.path.clone());
    let dockerfile_dir = Path::new(&file.path).parent().map(Path::to_path_buf).unwrap_or_default();
    let named_ignore = Path::new(&file.path).file_name().map(|n| dockerfile_dir.join(format!("{}.dockerignore", n.to_string_lossy())));
    let ignore = named_ignore
        .into_iter()
        .chain([".dockerignore", ".containerignore"].map(|n| Path::new(&record.spec.context).join(n)))
        .find(|p| p.is_file())
        .and_then(|p| crate::mcp::files::read(&p).ok());
    let image = record.spec.tags.first().cloned().unwrap_or_default();
    let mut facts = context::DockerfileFacts {
        build: record.id.clone(),
        image: if image.is_empty() { "untagged".into() } else { image.clone() },
        status: serde_json::to_value(record.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
        context: record.spec.context.clone(),
        dockerfile_path: shown,
        dockerfile: file.text,
        ignore,
        steps: (!record.progress.steps.is_empty()).then(|| {
            let cached = record.progress.steps.iter().filter(|s| s.status == StepStatus::Cached).count();
            format!("{} steps, {cached} cached", record.progress.steps.len())
        }),
        ..Default::default()
    };
    if image.is_empty() {
        return Ok(facts);
    }
    if let Ok(images) = backend.images().await {
        let wanted = image.strip_suffix(":latest").unwrap_or(&image);
        facts.size_bytes = images
            .iter()
            .find(|i| {
                let tagged = format!("{}:{}", i.repository.as_deref().unwrap_or_default(), i.tag.as_deref().unwrap_or_default());
                tagged.strip_suffix(":latest").unwrap_or(&tagged) == wanted
            })
            .and_then(|i| i.size_bytes);
    }
    if let Ok(raw) = backend.inspect(ObjectType::Image, &image).await {
        let raw = if let serde_json::Value::Array(a) = &raw { a.first().cloned().unwrap_or(raw) } else { raw };
        let text = |p: &str| raw.pointer(p).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
        facts.platform = text("/Os").zip(text("/Architecture")).map(|(o, a)| format!("{o}/{a}"));
        facts.user = Some(text("/Config/User").unwrap_or_else(|| "root (no USER set)".into()));
    }
    if let Ok(mut layers) = backend.image_history(&image).await {
        layers.sort_by_key(|l| std::cmp::Reverse(l.size_bytes.unwrap_or(0)));
        facts.layers = layers
            .into_iter()
            .filter(|l| l.size_bytes.unwrap_or(0) > 0)
            .take(12)
            .map(|l| format!("{} · {}", context::bytes(l.size_bytes.unwrap_or(0)), l.created_by.chars().take(200).collect::<String>()))
            .collect();
    }
    Ok(facts)
}

fn rand_id() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
    h.finish()
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AssistEvent {
    /// What's happening before the answer starts: "Starting Copilot…".
    Status { text: String },
    /// The next piece of the answer.
    Delta { text: String },
    /// What the model said before using tools. The answer so far was this note, so the panel
    /// moves it into the timeline and starts the answer again.
    Note { text: String },
    /// A tool call started, or finished.
    Step { step: agent::Step },
    /// A tool call asks the user first; `step` is the call.
    Approval { step: u64, prompt: crate::mcp::confirm::Prompt },
    /// An approval card closed: answered, timed out, or withdrawn.
    ApprovalClosed { prompt_id: u64 },
    /// The question used all its tool calls.
    Limit { text: String },
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FixProposal {
    file: String,
    /// The file's fingerprint when the fix was suggested; applying checks it hasn't changed.
    hash: String,
    patched: String,
    diff: Vec<fix::DiffLine>,
    can_apply: bool,
    /// Why it can't be applied, or what Quayside's own check found.
    note: Option<String>,
    /// Whether Quayside's checks no longer report the finding with the change made.
    resolves: Option<bool>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AssistAnswer {
    /// The answer as Markdown; for Fix with AI, without any edit blocks.
    text: String,
    fix: Option<FixProposal>,
    /// For Refine with AI, the drafts with the answer's edit blocks made on them.
    refine: Option<crate::craft::scaffold::refine::Refinement>,
    /// The conversation to send follow-ups to, while it stays open.
    conversation: Option<String>,
    /// Tool calls this turn.
    steps: u32,
    /// Values hidden from tool results and the question this turn.
    hidden: usize,
    /// Tokens (and Copilot's charge) this turn, when the provider reported them.
    usage: Option<usage::Usage>,
}

/// The current turn's events, from a channel.
fn emitter(on_event: Channel<AssistEvent>) -> agent::Emit {
    Arc::new(move |event| {
        let _ = on_event.send(event);
    })
}

/// Each turn in the Diagnostics call log: provider, model, sizes and counts, never the text.
/// `hidden` counts every value redacted this turn, the runner's tool results included.
#[allow(clippy::too_many_arguments)]
fn record_turn(plan: &Plan, kind: AssistKind, background: bool, sent: usize, hidden: usize, runner: &agent::Runner, started: (u64, Instant), result: &EngineResult<String>) {
    let (outcome, error, output) = match result {
        Ok(_) => (Outcome::Ok, None, None),
        Err(EngineError::Cancelled) => (Outcome::Cancelled, None, None),
        Err(EngineError::Timeout(_)) => (Outcome::TimedOut, Some("Timed out".into()), None),
        Err(e) => (Outcome::Error, Some(e.to_string()), e.detail().and_then(telemetry::output_text)),
    };
    let used = runner.usage().map(|u| format!(", {} tokens in, {} out", u.input_tokens, u.output_tokens)).unwrap_or_default();
    telemetry::record(Call {
        id: 0,
        at: started.0,
        kind: CallKind::Http,
        operation: format!("AI {}", plan.label),
        detail: format!("{}{} · {} · {sent} characters sent, {hidden} values redacted, {} tool calls{used}", kind.name(), if background { " (in the background)" } else { "" }, plan.model_label, runner.steps()),
        duration_ms: started.1.elapsed().as_millis() as u64,
        outcome,
        status: None,
        error,
        output,
        trace: None,
        background: false,
    });
}

/// What a finished turn shows: the answer, Fix with AI's change, or Refine with AI's, with the
/// drafts the next Refine with AI answer builds on.
struct Finished {
    text: String,
    fix: Option<FixProposal>,
    refine: Option<crate::craft::scaffold::refine::Refinement>,
    drafts: Option<Vec<crate::craft::scaffold::refine::DraftFile>>,
}

/// The answer, with Fix with AI's edit blocks (if the model wrote any instead of using its tools)
/// turned into a diff to apply, or Refine with AI's made on the drafts.
async fn finish_answer(
    state: &AppState,
    engine: crate::engine::model::EngineKind,
    fix_source: Option<&FixSource>,
    refine_source: Option<&RefineSource>,
    text: String,
) -> Finished {
    let plain = |text: String| Finished { text, fix: None, refine: None, drafts: None };
    if let Some(source) = refine_source {
        let (folder, sent, drafts, answer) = (source.folder.clone(), source.sent.clone(), source.drafts.clone(), text.clone());
        return match tokio::task::spawn_blocking(move || crate::craft::scaffold::refine::refine(&folder, &sent, &drafts, &answer)).await {
            Ok((prose, Some((refinement, next)))) => Finished { text: prose, fix: None, refine: Some(refinement), drafts: Some(next) },
            Ok((prose, None)) => plain(prose),
            Err(_) => plain(text),
        };
    }
    let Some(source) = fix_source else { return plain(text) };
    let (prose, edits) = fix::split_answer(&text);
    if edits.is_empty() {
        return plain(prose);
    }
    let proposal = propose_fix(state, engine, source, &edits).await;
    Finished { text: prose, fix: Some(proposal), refine: None, drafts: None }
}

/// Sends a prepared request as the first turn of a conversation and streams the answer, with the
/// assistant's tool calls and approval cards as events. Cancelling (job_cancel) stops it.
/// `background` is a background diagnosis: read-only tools, no cards, and no conversation kept.
#[crate::telemetry::command]
pub async fn ai_assist_run(
    app: AppHandle,
    state: State<'_, AppState>,
    ai: State<'_, Ai>,
    id: String,
    job_id: String,
    on_event: Channel<AssistEvent>,
    background: Option<bool>,
) -> EngineResult<AssistAnswer> {
    let background = background.unwrap_or(false);
    if background && !ai.settings().background_diagnosis {
        return Err(EngineError::InvalidInput("Background diagnosis is off on the AI page.".into()));
    }
    let mut prepared = {
        let mut list = ai.0.prepared.lock_safe();
        let at = list.iter().position(|p| p.id == id).ok_or_else(|| EngineError::InvalidInput("That request expired. Ask again.".into()))?;
        list.remove(at).expect("position is in range")
    };
    let token = state.start_job(&job_id)?;
    let _working = ai.working();
    let host = Arc::new(crate::mcp::AppHost::new(app));
    let runner = if background {
        prepared.built.prompt.push_str(BACKGROUND_NOTE);
        agent::Runner::read_only(host)
    } else {
        agent::Runner::new(host)
    };
    ai.0.turns.lock_safe().insert(job_id.clone(), runner.approvals());
    let started = telemetry::start();
    let emit = emitter(on_event);
    let result = run_assist(&ai, &prepared, &runner, &token, &emit).await;
    ai.0.turns.lock_safe().remove(&job_id);
    runner.end_turn();
    state.finish_job(&job_id);
    ai.touch();

    let (session, result) = match result {
        Ok((session, text)) => (Some(session), text),
        Err(e) => (None, Err(e)),
    };
    let sent = prepared.built.system.len() + prepared.built.prompt.len();
    let (steps, hidden, used) = (runner.steps(), runner.hidden(), runner.usage());
    record_turn(&prepared.plan, prepared.built.kind, background, sent, prepared.built.redactions + hidden, &runner, started, &result);
    let (engine, fix_source, refine_source) = (prepared.engine, prepared.fix.clone(), prepared.refine.clone());
    let conversation = match session {
        Some(session) if !background && opens_conversation(&result) => {
            let id = format!("{:016x}", rand_id());
            let Prepared { plan, built, fix, refine, .. } = prepared;
            ai.keep(Conversation { id: id.clone(), engine, kind: built.kind, plan, session, runner, fix, refine }).await;
            Some(id)
        }
        Some(session) => {
            let _ = tokio::time::timeout(Duration::from_secs(3), session.disconnect()).await;
            None
        }
        None => None,
    };
    let text = result?;
    let done = finish_answer(&state, engine, fix_source.as_ref(), refine_source.as_ref(), text).await;
    if let (Some(id), Some(drafts)) = (&conversation, done.drafts) {
        ai.refined(id, drafts).await;
    }
    Ok(AssistAnswer { text: done.text, fix: done.fix, refine: done.refine, conversation, steps, hidden, usage: used })
}

/// Only an answer opens a conversation. A stopped or failed first turn ends its session: the panel
/// gets the error, never the session's id, so it could neither follow up nor end it, and a kept
/// session would push a real conversation out.
fn opens_conversation(result: &EngineResult<String>) -> bool {
    result.is_ok()
}

/// Opens an assist session with Quayside's tools and runs its first turn. The session comes back
/// even when the turn fails, so the caller can keep it or end it.
async fn run_assist(ai: &Ai, prepared: &Prepared, runner: &Arc<agent::Runner>, token: &CancellationToken, emit: &agent::Emit) -> EngineResult<(Arc<Session>, EngineResult<String>)> {
    let plan = &prepared.plan;
    let starting = if plan.kind == ProviderKind::Copilot { "Starting Copilot…" } else { "Starting the model connection…" };
    emit(AssistEvent::Status { text: starting.into() });
    // The runtime retries a server that isn't there for half a minute; a model on this PC that
    // isn't running is the usual case, and says so at once.
    if plan.kind == ProviderKind::Local {
        let up = tokio::select! {
            up = listening(plan) => up,
            () = token.cancelled() => return Err(EngineError::Cancelled),
        };
        if !up {
            let at = plan.byok.as_ref().map(|b| b.base_url.as_str()).unwrap_or_default();
            return Err(EngineError::Command { message: unreachable(plan), detail: Some(format!("Nothing is listening at {at}.")) });
        }
    }
    let client = tokio::select! {
        client = ai.client(plan) => client?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let options = provider::session_options(plan, &prepared.built.system, ai.home()?, runner.tools());
    let session = tokio::select! {
        session = client.create_session(options) => Arc::new(session.map_err(|e| model_error(plan, &e.to_string()))?),
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let result = run_turn(plan, &session, &prepared.built.prompt, runner, token, emit).await;
    Ok((session, result))
}

/// Whether something accepts connections at the plan's endpoint.
async fn listening(plan: &Plan) -> bool {
    let Some(url) = plan.byok.as_ref().and_then(|b| reqwest::Url::parse(&b.base_url).ok()) else { return true };
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else { return true };
    matches!(tokio::time::timeout(Duration::from_secs(3), tokio::net::TcpStream::connect(format!("{host}:{port}"))).await, Ok(Ok(_)))
}

fn unreachable(plan: &Plan) -> String {
    format!("Quayside couldn't reach {}. Check that it's running and the address on the AI page.", plan.label)
}

/// A follow-up question in an open conversation, answered like the first: with tools, approval
/// cards and a fresh step budget.
#[crate::telemetry::command]
pub async fn ai_assist_follow_up(state: State<'_, AppState>, ai: State<'_, Ai>, conversation: String, question: String, job_id: String, on_event: Channel<AssistEvent>) -> EngineResult<AssistAnswer> {
    let question = question.trim();
    if question.is_empty() {
        return Err(EngineError::InvalidInput("Type a question first.".into()));
    }
    let question: String = question.chars().take(MAX_QUESTION).collect();
    let (session, runner, plan, kind, engine, fix_source, refine_source) = {
        let list = ai.0.conversations.lock().await;
        let c = list.iter().find(|c| c.id == conversation).ok_or_else(|| EngineError::InvalidInput("This conversation has ended. Ask again to start a new one.".into()))?;
        (c.session.clone(), c.runner.clone(), c.plan.clone(), c.kind, c.engine, c.fix.clone(), c.refine.clone())
    };
    let plan = switch_model(&ai, &conversation, &session, plan).await;
    let asked = redact::redact(&question);
    let token = state.start_job(&job_id)?;
    let _working = ai.working();
    ai.0.turns.lock_safe().insert(job_id.clone(), runner.approvals());
    let started = telemetry::start();
    let emit = emitter(on_event);
    ai.touch();
    let result = run_turn(&plan, &session, &asked.text, &runner, &token, &emit).await;
    ai.0.turns.lock_safe().remove(&job_id);
    runner.end_turn();
    state.finish_job(&job_id);
    ai.touch();
    let (steps, hidden, used) = (runner.steps(), runner.hidden() + asked.count, runner.usage());
    record_turn(&plan, kind, false, asked.text.len(), hidden, &runner, started, &result);
    let text = result?;
    let done = finish_answer(&state, engine, fix_source.as_ref(), refine_source.as_ref(), text).await;
    if let Some(drafts) = done.drafts {
        ai.refined(&conversation, drafts).await;
    }
    Ok(AssistAnswer { text: done.text, fix: done.fix, refine: done.refine, conversation: Some(conversation), steps, hidden, usage: used })
}

/// A Copilot conversation follows the model chosen since it started (in Ask Quayside's model
/// picker or on the AI page) from its next question. Other providers keep theirs: their model is
/// part of the endpoint set up for the conversation. If Copilot won't switch, it carries on as it was.
async fn switch_model(ai: &Ai, conversation: &str, session: &Session, plan: Plan) -> Plan {
    let Ok(wanted) = ai.plan() else { return plan };
    if plan.kind != ProviderKind::Copilot || wanted.kind != ProviderKind::Copilot || wanted.model == plan.model {
        return plan;
    }
    if session.set_model(wanted.model.as_deref().unwrap_or("auto"), None).await.is_err() {
        return plan;
    }
    let switched = Plan { model: wanted.model, model_label: wanted.model_label, ..plan };
    if let Some(c) = ai.0.conversations.lock().await.iter_mut().find(|c| c.id == conversation) {
        c.plan = switched.clone();
    }
    switched
}

/// Approve or Deny on an approval card in a running turn.
#[crate::telemetry::command]
pub fn ai_agent_decide(ai: State<'_, Ai>, job_id: String, prompt_id: u64, approve: bool) -> EngineResult<()> {
    let approvals = ai.0.turns.lock_safe().get(&job_id).cloned().ok_or_else(|| EngineError::InvalidInput("That answer already finished, so nothing is waiting on this.".into()))?;
    approvals.decide(prompt_id, approve).map_err(|e| match e {
        crate::mcp::confirm::RespondError::Expired => EngineError::InvalidInput("That card's time ran out, so it was already denied.".into()),
        crate::mcp::confirm::RespondError::Unknown => EngineError::InvalidInput("That was already answered, or withdrawn.".into()),
    })
}

/// More Time on an approval card: 2 more minutes before it counts as no. The step waits for the
/// new deadline. Returns the card's prompt as it is now.
#[crate::telemetry::command]
pub fn ai_agent_more_time(ai: State<'_, Ai>, job_id: String, prompt_id: u64) -> EngineResult<crate::mcp::confirm::Prompt> {
    let finished = || EngineError::InvalidInput("That answer already finished, so nothing is waiting on this.".into());
    let approvals = ai.0.turns.lock_safe().get(&job_id).cloned().ok_or_else(finished)?;
    approvals.more_time(prompt_id).map_err(crate::mcp::more_time_error)
}

/// Ends a conversation when its panel closes.
#[crate::telemetry::command]
pub async fn ai_assist_end(ai: State<'_, Ai>, conversation: String) -> EngineResult<()> {
    let ended = {
        let mut list = ai.0.conversations.lock().await;
        list.iter().position(|c| c.id == conversation).and_then(|at| list.remove(at))
    };
    if let Some(c) = ended {
        c.runner.end_turn();
        let _ = tokio::time::timeout(Duration::from_secs(3), c.session.disconnect()).await;
    }
    Ok(())
}

/// One turn: sends the prompt and streams the answer, while the session's tool calls run through
/// `runner`. The answer's clocks stop while a tool runs or waits on the user (their own limits
/// apply there), so an approval card left open for a minute doesn't time the answer out.
async fn run_turn(plan: &Plan, session: &Session, prompt: &str, runner: &agent::Runner, token: &CancellationToken, emit: &agent::Emit) -> EngineResult<String> {
    runner.begin_turn(emit.clone());
    let mut events = session.subscribe();
    emit(AssistEvent::Status { text: format!("Waiting for {}…", plan.model_label) });
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    if let Err(e) = session.send(prompt).await {
        return Err(model_error(plan, &e.to_string()));
    }

    let mut working = Duration::ZERO;
    let mut tick = Instant::now();
    let mut heard = Instant::now();
    let mut streamed = String::new();
    // The answer's parts since the last tool call: a long answer can arrive as several messages.
    let mut answer: Vec<String> = Vec::new();
    let outcome = loop {
        let next = tokio::select! {
            () = token.cancelled() => break Err(EngineError::Cancelled),
            () = tokio::time::sleep(TICK) => None,
            next = events.recv() => Some(next),
        };
        let now = Instant::now();
        if runner.busy() {
            heard = now;
        } else {
            working += now - tick;
        }
        tick = now;
        if let Some(next) = next {
            heard = now;
            let Ok(event) = next else {
                break Err(EngineError::Command { message: "The Copilot runtime stopped before answering.".into(), detail: None });
            };
            match event.event_type.as_str() {
                "assistant.message_delta" => {
                    if let Some(delta) = event.data.get("deltaContent").and_then(|v| v.as_str()) {
                        streamed.push_str(delta);
                        emit(AssistEvent::Delta { text: delta.to_string() });
                    }
                }
                "assistant.message" => {
                    let content = event.data.get("content").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
                    let uses_tools = event.data.get("toolRequests").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty());
                    if uses_tools {
                        answer.clear();
                        streamed.clear();
                        emit(AssistEvent::Note { text: content });
                    } else if !content.is_empty() {
                        answer.push(content);
                    }
                }
                "assistant.usage" => runner.count_usage(&event.data),
                "session.idle" => break Ok(()),
                "session.error" => {
                    let message = event.data.get("message").and_then(|v| v.as_str()).unwrap_or("The model couldn't answer.");
                    break Err(model_error(plan, message));
                }
                _ => {}
            }
        }
        if working >= ANSWER_TIMEOUT {
            break Err(EngineError::Timeout(ANSWER_TIMEOUT.as_secs()));
        }
        if heard.elapsed() >= QUIET_TIMEOUT {
            break Err(EngineError::Timeout(QUIET_TIMEOUT.as_secs()));
        }
    };
    if matches!(outcome, Err(EngineError::Cancelled) | Err(EngineError::Timeout(_))) {
        runner.end_turn();
        let _ = tokio::time::timeout(Duration::from_secs(3), session.abort()).await;
    }
    outcome?;
    let text = if answer.is_empty() { streamed } else { answer.join("\n\n") };
    if text.trim().is_empty() {
        return Err(EngineError::Command { message: "The model sent back an empty answer.".into(), detail: None });
    }
    Ok(text)
}

/// Whether a server turned the request down because the model can't call tools: Ollama says the
/// model "does not support tools", vLLM that tool choice needs a parser, others in their own words.
fn is_tools_refusal(lower: &str) -> bool {
    ["does not support tool", "doesn't support tool", "tools are not supported", "tool calling is not supported", "tool choice requires", "tool_choice is not supported"]
        .iter()
        .any(|p| lower.contains(p))
}

/// A provider's error in words that say what to do.
fn model_error(plan: &Plan, raw: &str) -> EngineError {
    let lower = raw.to_ascii_lowercase();
    let message = if is_tools_refusal(&lower) {
        format!("{} can't call tools, and assists investigate with Quayside's tools. Choose a model that supports tool calling on the AI page.", plan.model_label)
    } else if lower.contains("not available") || lower.contains("model_not_found") || lower.contains("does not exist") || (lower.contains("model") && lower.contains("not found")) {
        if plan.byok.as_ref().and_then(|b| b.model_provider) == Some("ollama") {
            format!("{} isn't available from {}. Get it with `ollama pull {}`, or choose another model on the AI page.", plan.model_label, plan.label, plan.model_label)
        } else {
            format!("{} isn't available from {}. Choose another model on the AI page.", plan.model_label, plan.label)
        }
    } else if lower.contains("401") || lower.contains("unauthorized") || lower.contains("authenticat") || lower.contains("not signed in") || lower.contains("403") {
        match plan.kind {
            ProviderKind::Copilot => "Copilot couldn't sign you in. Run `copilot login` or `gh auth login`, or paste a token on the AI page.".to_string(),
            _ => format!("{} turned the request down. Check the key on the AI page.", plan.label),
        }
    } else if lower.contains("connect") || lower.contains("refused") || lower.contains("dns") {
        unreachable(plan)
    } else if lower.contains("rate limit") || lower.contains("429") || lower.contains("quota") {
        format!("{} is limiting requests right now. Try again in a minute.", plan.label)
    } else {
        format!("{} couldn't answer.", plan.label)
    };
    EngineError::Command { message, detail: Some(redact::redact(raw).text) }
}

/// Applies the model's edits to the file as it was when previewed, checks the result still reads as
/// a compose file, and runs preflight on it to see whether the finding goes away.
async fn propose_fix(state: &AppState, engine: crate::engine::model::EngineKind, source: &FixSource, edits: &[fix::Edit]) -> FixProposal {
    let file = source.file.display().to_string();
    let hash = fix::fingerprint(&source.source);
    let blocked = |note: String| FixProposal { file: file.clone(), hash: hash.clone(), patched: String::new(), diff: Vec::new(), can_apply: false, note: Some(note), resolves: None };
    let patched = match fix::apply_edits(&source.source, edits) {
        Ok(text) => text,
        Err(why) => return blocked(format!("{why} Copy the change into the file instead.")),
    };
    let diff = fix::diff(&source.source, &patched, 3);
    if diff.is_empty() {
        return blocked("The suggestion leaves the file as it is.".into());
    }
    let dir = source.file.parent().map(Path::to_path_buf).unwrap_or_default();
    let vars = compose::variables(&dir);
    let (project, issues) = match compose::parse_lenient(&patched, &source.file, &dir, &vars) {
        Ok(parsed) => parsed,
        Err(e) => return FixProposal { diff, ..blocked(format!("With this change the file no longer reads as a compose file ({e}), so Quayside won't apply it.")) },
    };
    let resolves = match state.backend_for(engine) {
        Ok(backend) => {
            let facts = crate::preflight::gather(&backend, &project).await;
            Some(!crate::preflight::check(&project, &issues, &facts).iter().any(|f| f.id == source.finding))
        }
        Err(_) => None,
    };
    let note = match resolves {
        Some(true) => Some("Quayside checked the file with this change: the finding is gone.".to_string()),
        Some(false) => Some("Quayside checked the file with this change and still reports the finding, so look it over before applying.".to_string()),
        None => None,
    };
    FixProposal { file, hash, patched, diff, can_apply: true, note, resolves }
}

/// Writes a suggested fix, if the compose file is still the one it was suggested for.
#[crate::telemetry::command]
pub fn ai_fix_apply(file: String, hash: String, patched: String) -> EngineResult<()> {
    let path = PathBuf::from(&file);
    let current = std::fs::read_to_string(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {file}: {e}")))?;
    if fix::fingerprint(&current) != hash {
        return Err(EngineError::InvalidInput("The compose file changed since this fix was suggested. Ask again.".into()));
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let (project, _) = compose::parse_lenient(&patched, &path, &dir, &compose::variables(&dir))
        .map_err(|e| EngineError::InvalidInput(format!("With this change the file no longer reads as a compose file: {e}")))?;
    persist::write_atomic(&path, patched.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save the compose file: {e}")))?;
    if let Some(engine) = crate::timeline::followed() {
        let title = crate::timeline::edited_title(&path, "Applied a fix to");
        crate::timeline::file_edited(engine, &project.name, &path, Some(&current), Some(&patched), &title, crate::timeline::Actor::Assistant, None);
    }
    Ok(())
}

#[cfg(test)]
mod evals;
#[cfg(test)]
mod tests;
