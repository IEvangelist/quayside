//! AI in Quayside (docs/ai.md): Settings › AI and four narrow assists that explain facts Quayside
//! already computed. Off until a provider is chosen; every request can be previewed; secrets are
//! redacted before a request is built; nothing changes without the user confirming it.
//!
//! Every provider goes through the Copilot SDK. Its runtime is a child process Quayside starts on
//! the first request and stops after a few idle minutes, so AI costs nothing while unused.

mod context;
mod fix;
mod provider;
pub mod redact;
mod runtime;
mod secrets;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use copilot_sdk::Client;
use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ObjectType, compose,
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
    persist,
    state::AppState,
    telemetry::{self, Call, CallKind, Outcome},
};
use context::{AssistInput, AssistKind, Built, FailedCommand, JobFacts};
use provider::{AiSettings, Credential, Plan, ProviderKind};
use runtime::RuntimeStatus;
use secrets::Secret;

/// The runtime stops after this long without a request, giving its memory back.
const IDLE: Duration = Duration::from_secs(300);
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// The longest a whole answer may take, and the longest silence while it streams.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(240);
const QUIET_TIMEOUT: Duration = Duration::from_secs(120);
/// Previews kept for Send: the newest few, so a forgotten preview doesn't linger.
const KEEP_PREPARED: usize = 8;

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
}

struct FixSource {
    file: PathBuf,
    source: String,
    finding: String,
}

struct Inner {
    dir: PathBuf,
    settings: Mutex<AiSettings>,
    live: tokio::sync::Mutex<Option<Live>>,
    prepared: Mutex<VecDeque<Prepared>>,
}

#[derive(Clone)]
pub struct Ai(Arc<Inner>);

impl Ai {
    /// `dir` is Quayside's data folder; settings go in `ai.json`, runtime state under `ai/`.
    pub fn new(dir: PathBuf) -> Self {
        let settings = persist::load_json::<AiSettings>(&dir.join("ai.json")).unwrap_or_default();
        Ai(Arc::new(Inner { dir, settings: Mutex::new(settings), live: tokio::sync::Mutex::new(None), prepared: Mutex::new(VecDeque::new()) }))
    }

    fn settings(&self) -> AiSettings {
        self.0.settings.lock_safe().clone()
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
        if let Some(live) = self.0.live.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), live.client.stop()).await;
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
        let Some((exe, _)) = runtime::locate(&self.0.dir) else {
            return Err(EngineError::InvalidInput("Download the Copilot runtime in Settings › AI first.".into()));
        };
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

    fn stop_when_idle(&self) {
        let ai = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(IDLE).await;
                let mut live = ai.0.live.lock().await;
                match live.as_ref() {
                    None => return,
                    Some(l) if l.used.elapsed() >= IDLE => {
                        if let Some(l) = live.take() {
                            let _ = tokio::time::timeout(Duration::from_secs(5), l.client.stop()).await;
                        }
                        return;
                    }
                    Some(_) => {}
                }
            }
        });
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
}

#[tauri::command]
pub fn ai_settings(ai: State<'_, Ai>) -> AiView {
    ai.view()
}

#[tauri::command]
pub async fn ai_settings_save(ai: State<'_, Ai>, settings: AiSettings) -> EngineResult<AiView> {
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

#[tauri::command]
pub async fn ai_secret_save(ai: State<'_, Ai>, secret: Secret, value: String) -> EngineResult<AiView> {
    let value = value.trim();
    if value.is_empty() {
        return Err(EngineError::InvalidInput("Paste the key first.".into()));
    }
    secrets::set(secret, value).map_err(|e| EngineError::Io(format!("Quayside couldn't save it in the credential store: {e}")))?;
    ai.stop().await;
    Ok(ai.view())
}

#[tauri::command]
pub async fn ai_secret_forget(ai: State<'_, Ai>, secret: Secret) -> EngineResult<AiView> {
    secrets::delete(secret).map_err(|e| EngineError::Io(format!("Quayside couldn't remove it from the credential store: {e}")))?;
    ai.stop().await;
    Ok(ai.view())
}

#[tauri::command]
pub async fn ai_runtime_install(state: State<'_, AppState>, ai: State<'_, Ai>, job_id: String, on_output: Channel<String>) -> EngineResult<AiView> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = runtime::install(&ai.0.dir, &token, &mut log).await;
    state.finish_job(&job_id);
    result.map(|()| ai.view())
}

#[tauri::command]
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
#[tauri::command]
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
#[tauri::command]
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

async fn endpoint_models(base: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    use crate::telemetry::TimedSend;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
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
    let list: ModelList = crate::http::json_capped(response, 4 << 20).await.map_err(|e| format!("The endpoint's model list couldn't be read: {e}"))?;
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
#[tauri::command]
pub async fn ai_test(ai: State<'_, Ai>) -> EngineResult<ConnectionTest> {
    let settings = ai.settings();
    if !matches!(settings.provider, ProviderKind::OpenAi | ProviderKind::Local) {
        return Err(EngineError::InvalidInput("Test Connection checks an endpoint; choose one first.".into()));
    }
    let base = match endpoint_of(&settings) {
        Ok(base) => base,
        Err(e) => return Ok(ConnectionTest { ok: false, message: e.to_string(), models: Vec::new() }),
    };
    let key = (settings.provider == ProviderKind::OpenAi).then(|| secrets::get(Secret::ProviderKey).ok().flatten()).flatten();
    Ok(match endpoint_models(&base, key.as_deref()).await {
        Ok(models) => {
            let chosen = if settings.provider == ProviderKind::Local { &settings.local_model } else { &settings.endpoint_model };
            let message = match (models.len(), chosen.trim()) {
                (0, _) => format!("{base} answered, but lists no models yet."),
                (n, c) if !c.is_empty() && !models.iter().any(|m| m == c) => format!("{base} answered with {n} models, but not {c}."),
                (n, _) => format!("{base} answered with {n} {}.", if n == 1 { "model" } else { "models" }),
            };
            ConnectionTest { ok: !models.is_empty(), message, models }
        }
        Err(message) => ConnectionTest { ok: false, message, models: Vec::new() },
    })
}

/// Foundry Local listens on a port it picks; its CLI says which.
#[tauri::command]
pub async fn ai_local_detect(preset: provider::LocalPreset) -> Option<String> {
    if preset != provider::LocalPreset::FoundryLocal {
        return Some(preset.default_endpoint().to_string()).filter(|e| !e.is_empty());
    }
    let exe = crate::engine::cli::find_executable("foundry", &[])?;
    let out = crate::engine::cli::run(&exe, &["service".into(), "status".into()], Duration::from_secs(8)).await.ok()?;
    let re = regex::Regex::new(r"https?://(?:localhost|127\.0\.0\.1|\[::1\]):\d+").ok()?;
    re.find(&out).map(|m| format!("{}/v1", m.as_str()))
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
    /// Settings › AI's "Preview requests before sending".
    confirm: bool,
}

/// The most recent failed engine command within a job's run, from the Diagnostics call log.
fn failed_command(job: &JobFacts) -> Option<FailedCommand> {
    let start = job.started_ms?.saturating_sub(1_000);
    let end = job.ended_ms.unwrap_or(u64::MAX).saturating_add(1_000);
    telemetry::since(0)
        .into_iter()
        .rev()
        .find(|c| matches!(c.kind, CallKind::Command | CallKind::Stream) && matches!(c.outcome, Outcome::Error | Outcome::TimedOut) && c.at >= start && c.at <= end)
        .map(|c| FailedCommand { command: c.detail, error: c.error, status: c.status })
}

/// Builds a request: redacted facts, the provider and model, ready for the preview and for Send.
#[tauri::command]
pub async fn ai_assist_prepare(state: State<'_, AppState>, ai: State<'_, Ai>, input: AssistInput) -> EngineResult<Preview> {
    let plan = ai.plan()?;
    if runtime::locate(&ai.0.dir).is_none() {
        return Err(EngineError::InvalidInput("Download the Copilot runtime in Settings › AI first.".into()));
    }
    let engine = input.engine();
    let mut fix_source = None;
    let built = match &input {
        AssistInput::Failure { job, .. } => context::failure(engine, job, failed_command(job).as_ref()),
        AssistInput::LogEntry { entry, .. } => context::log_entry(engine, entry),
        AssistInput::Trace { trace, .. } => context::trace(engine, trace),
        AssistInput::Fix { file, finding, .. } => {
            let path = compose::find_file(Path::new(file))?;
            let source = std::fs::read_to_string(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display())))?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "compose.yaml".into());
            let built = context::suggest_fix(engine, finding, &name, &source);
            fix_source = Some(FixSource { file: path, source, finding: finding.id.clone() });
            built
        }
        AssistInput::Container { id, trouble, .. } => {
            let backend = state.backend_for(engine)?;
            let raw = backend.inspect(ObjectType::Container, id).await?;
            let logs = recent_logs(&backend, id, 40).await;
            context::container(engine, *trouble, &context::container_facts(&raw), &logs)
        }
        AssistInput::App { name, .. } => {
            let backend = state.backend_for(engine)?;
            let containers = crate::apps::containers(&backend).await?;
            let model = crate::apps::summarize(&containers, &state.data_dir(), engine)
                .into_iter()
                .find(|a| &a.name == name)
                .ok_or_else(|| EngineError::InvalidInput(format!("Quayside can't find the app {name} any more.")))?;
            let mut logs = Vec::new();
            for c in model.workloads.iter().flat_map(|w| &w.containers).filter(|c| struggling(c)).take(3) {
                if let Some(id) = &c.container_id {
                    logs.push((c.name.clone(), recent_logs(&backend, id, 20).await));
                }
            }
            let findings = match &model.file {
                Some(file) => crate::preflight::run(&backend, Path::new(file)).await.findings,
                None => Vec::new(),
            };
            context::app(engine, &model, &logs, &findings)
        }
        AssistInput::Vulnerability { image, vulnerability, .. } => {
            let backend = state.backend_for(engine)?;
            let ctx = image_context(&state, &backend, engine, image).await;
            context::vulnerability(engine, image, vulnerability, &ctx)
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
    prepared.push_back(Prepared { id, engine, plan, built, fix: fix_source });
    while prepared.len() > KEEP_PREPARED {
        prepared.pop_front();
    }
    Ok(preview)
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
        let scanner = serde_json::to_value(report.scanner).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        ctx.scanner = Some(match report.scanner_version {
            Some(v) => format!("{scanner} {v}"),
            None => scanner,
        });
        ctx.scanned = chrono::DateTime::from_timestamp_millis(report.scanned_ms as i64).map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string());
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

fn rand_id() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
    h.finish()
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AssistEvent {
    /// What's happening before the answer starts: "Starting Copilot…".
    Status { text: String },
    /// The next piece of the answer.
    Delta { text: String },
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
    /// The answer as Markdown; for Suggest a Fix, without its edit blocks.
    text: String,
    fix: Option<FixProposal>,
}

/// Sends a prepared request and streams the answer. Cancelling (job_cancel) stops the model.
#[tauri::command]
pub async fn ai_assist_run(state: State<'_, AppState>, ai: State<'_, Ai>, id: String, job_id: String, on_event: Channel<AssistEvent>) -> EngineResult<AssistAnswer> {
    let prepared = {
        let mut list = ai.0.prepared.lock_safe();
        let at = list.iter().position(|p| p.id == id).ok_or_else(|| EngineError::InvalidInput("That request expired. Ask again.".into()))?;
        list.remove(at).expect("position is in range")
    };
    let token = state.start_job(&job_id)?;
    let started = telemetry::start();
    let mut emit = |event: AssistEvent| {
        let _ = on_event.send(event);
    };
    let result = run_assist(&ai, &prepared, &token, &mut emit).await;
    state.finish_job(&job_id);
    ai.touch();

    let sent = prepared.built.system.len() + prepared.built.prompt.len();
    let (outcome, error) = match &result {
        Ok(_) => (Outcome::Ok, None),
        Err(EngineError::Cancelled) => (Outcome::Cancelled, None),
        Err(EngineError::Timeout(_)) => (Outcome::TimedOut, Some("Timed out".into())),
        Err(e) => (Outcome::Error, Some(e.to_string())),
    };
    telemetry::record(Call {
        id: 0,
        at: started.0,
        kind: CallKind::Http,
        operation: format!("AI {}", prepared.plan.label),
        detail: format!("{} · {} · {sent} characters sent, {} values redacted", prepared.built.kind.name(), prepared.plan.model_label, prepared.built.redactions),
        duration_ms: started.1.elapsed().as_millis() as u64,
        outcome,
        status: None,
        error,
    });
    let text = result?;

    let Some(source) = &prepared.fix else {
        return Ok(AssistAnswer { text, fix: None });
    };
    let (prose, edits) = fix::split_answer(&text);
    if edits.is_empty() {
        return Ok(AssistAnswer { text: prose, fix: None });
    }
    let proposal = propose_fix(&state, prepared.engine, source, &edits).await;
    Ok(AssistAnswer { text: prose, fix: Some(proposal) })
}

async fn run_assist(ai: &Ai, prepared: &Prepared, token: &CancellationToken, emit: &mut (dyn FnMut(AssistEvent) + Send)) -> EngineResult<String> {
    let plan = &prepared.plan;
    let starting = if plan.kind == ProviderKind::Copilot { "Starting Copilot…" } else { "Starting the model connection…" };
    emit(AssistEvent::Status { text: starting.into() });
    let client = tokio::select! {
        client = ai.client(plan) => client?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let options = provider::session_options(plan, &prepared.built.system, ai.home()?);
    let session = tokio::select! {
        session = client.create_session(options) => session.map_err(|e| model_error(plan, &e.to_string()))?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let mut events = session.subscribe();
    emit(AssistEvent::Status { text: format!("Waiting for {}…", plan.model_label) });
    if let Err(e) = session.send(prepared.built.prompt.as_str()).await {
        let _ = session.disconnect().await;
        return Err(model_error(plan, &e.to_string()));
    }

    let deadline = tokio::time::Instant::now() + ANSWER_TIMEOUT;
    let mut streamed = String::new();
    let mut last = None;
    let outcome = loop {
        let next = tokio::select! {
            () = token.cancelled() => break Err(EngineError::Cancelled),
            () = tokio::time::sleep_until(deadline) => break Err(EngineError::Timeout(ANSWER_TIMEOUT.as_secs())),
            next = tokio::time::timeout(QUIET_TIMEOUT, events.recv()) => next,
        };
        let event = match next {
            Err(_) => break Err(EngineError::Timeout(QUIET_TIMEOUT.as_secs())),
            Ok(Err(_)) => break Err(EngineError::Command { message: "The Copilot runtime stopped before answering.".into(), detail: None }),
            Ok(Ok(event)) => event,
        };
        match event.event_type.as_str() {
            "assistant.message_delta" => {
                if let Some(delta) = event.data.get("deltaContent").and_then(|v| v.as_str()) {
                    streamed.push_str(delta);
                    emit(AssistEvent::Delta { text: delta.to_string() });
                }
            }
            "assistant.message" => {
                if let Some(content) = event.data.get("content").and_then(|v| v.as_str()) {
                    last = Some(content.to_string());
                }
            }
            "session.idle" => break Ok(()),
            "session.error" => {
                let message = event.data.get("message").and_then(|v| v.as_str()).unwrap_or("The model couldn't answer.");
                break Err(model_error(plan, message));
            }
            _ => {}
        }
    };
    if matches!(outcome, Err(EngineError::Cancelled) | Err(EngineError::Timeout(_))) {
        let _ = tokio::time::timeout(Duration::from_secs(3), session.abort()).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(3), session.disconnect()).await;
    outcome?;
    let text = last.filter(|t| !t.trim().is_empty()).unwrap_or(streamed);
    if text.trim().is_empty() {
        return Err(EngineError::Command { message: "The model sent back an empty answer.".into(), detail: None });
    }
    Ok(text)
}

/// A provider's error in words that say what to do.
fn model_error(plan: &Plan, raw: &str) -> EngineError {
    let lower = raw.to_ascii_lowercase();
    let message = if lower.contains("not available") || lower.contains("model_not_found") || lower.contains("does not exist") {
        format!("{} isn't available from {}. Choose another model in Settings › AI.", plan.model_label, plan.label)
    } else if lower.contains("401") || lower.contains("unauthorized") || lower.contains("authenticat") || lower.contains("not signed in") || lower.contains("403") {
        match plan.kind {
            ProviderKind::Copilot => "Copilot couldn't sign you in. Run `copilot login` or `gh auth login`, or paste a token in Settings › AI.".to_string(),
            _ => format!("{} turned the request down. Check the key in Settings › AI.", plan.label),
        }
    } else if lower.contains("connect") || lower.contains("refused") || lower.contains("dns") {
        format!("Quayside couldn't reach {}. Check that it's running and the address in Settings › AI.", plan.label)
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
#[tauri::command]
pub fn ai_fix_apply(file: String, hash: String, patched: String) -> EngineResult<()> {
    let path = PathBuf::from(&file);
    let current = std::fs::read_to_string(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {file}: {e}")))?;
    if fix::fingerprint(&current) != hash {
        return Err(EngineError::InvalidInput("The compose file changed since this fix was suggested. Ask again.".into()));
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    compose::parse_lenient(&patched, &path, &dir, &compose::variables(&dir))
        .map_err(|e| EngineError::InvalidInput(format!("With this change the file no longer reads as a compose file: {e}")))?;
    persist::write_atomic(&path, patched.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save the compose file: {e}")))
}

#[cfg(test)]
mod tests;
