//! AI settings and how they map onto the Copilot SDK: GitHub Copilot through the user's GitHub
//! sign-in, every other provider as bring-your-own-key with Copilot's own models turned off, so
//! nothing goes to GitHub when another provider is chosen. Keys never live here; see `secrets`.

use std::{path::PathBuf, sync::Arc};

use copilot_sdk::{
    CliProgram, ClientMode, ClientOptions, OwnedRuntimeOptions, RuntimeConnection, SpawnedProcessOptions,
    handler::DenyAllHandler,
    types::{CapiSessionOptions, CreateSessionOptions, DeferMode, NamedProviderConfig, SystemMessageConfig, Tool, ToolSearchConfig},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ProviderKind {
    #[default]
    Off,
    Copilot,
    OpenAi,
    Local,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum LocalPreset {
    #[default]
    Ollama,
    FoundryLocal,
    Other,
}

impl LocalPreset {
    pub fn default_endpoint(self) -> &'static str {
        match self {
            LocalPreset::Ollama => "http://localhost:11434/v1",
            LocalPreset::FoundryLocal => "http://localhost:5273/v1",
            LocalPreset::Other => "",
        }
    }

    /// The product's name, for the presets that have one.
    fn label(self) -> Option<&'static str> {
        match self {
            LocalPreset::Ollama => Some("Ollama"),
            LocalPreset::FoundryLocal => Some("Foundry Local"),
            LocalPreset::Other => None,
        }
    }

    /// The runtime's telemetry name for the product serving the model.
    fn model_provider(self) -> Option<&'static str> {
        match self {
            LocalPreset::Ollama => Some("ollama"),
            LocalPreset::FoundryLocal => Some("foundry_local"),
            LocalPreset::Other => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum WireApi {
    /// Chat Completions: what nearly every OpenAI-compatible server speaks.
    #[default]
    Completions,
    /// The Responses API, which some newer models on OpenAI and Foundry need.
    Responses,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum GitHubAuth {
    /// The Copilot CLI's sign-in, then GitHub CLI's, as the runtime finds them.
    #[default]
    Automatic,
    /// A token the user pasted, kept in the OS credential store.
    Token,
}

/// The settings file's format. Version 1 made sending without a preview the default.
pub const SETTINGS_VERSION: u32 = 1;

/// What the AI page saves. Secrets are absent by construction.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    /// Absent (0) in files saved before versions existed.
    #[serde(default)]
    pub version: u32,
    pub provider: ProviderKind,
    /// Show each request, exactly as it will be sent, before sending it. Off by default.
    pub preview: bool,
    /// Empty means Auto: Copilot picks.
    pub copilot_model: String,
    pub github_auth: GitHubAuth,
    pub endpoint: String,
    pub endpoint_model: String,
    pub wire_api: WireApi,
    pub local_preset: LocalPreset,
    /// Empty uses the preset's usual address.
    pub local_endpoint: String,
    pub local_model: String,
    /// Which speech-to-text the mic in Ask Quayside uses.
    pub dictation: Dictation,
    /// New problems Quayside's insights find are diagnosed in the background with read-only tools.
    /// Off by default; absent in files saved before it existed, which reads as off.
    pub background_diagnosis: bool,
}

/// Dictation's speech-to-text (docs/ai.md). Auto uses the system's when this computer
/// has one ready, and otherwise the on-device model.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Dictation {
    #[default]
    Auto,
    System,
    Model,
    Off,
}

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings {
            version: SETTINGS_VERSION,
            provider: ProviderKind::Off,
            preview: false,
            copilot_model: String::new(),
            github_auth: GitHubAuth::Automatic,
            endpoint: String::new(),
            endpoint_model: String::new(),
            wire_api: WireApi::Completions,
            local_preset: LocalPreset::Ollama,
            local_endpoint: String::new(),
            local_model: String::new(),
            dictation: Dictation::Auto,
            background_diagnosis: false,
        }
    }
}

impl AiSettings {
    pub fn local_endpoint_or_default(&self) -> &str {
        if self.local_endpoint.trim().is_empty() { self.local_preset.default_endpoint() } else { self.local_endpoint.trim() }
    }

    /// Brings settings saved by an older Quayside up to date, once. Before version 1 the preview
    /// was on by default, so a saved `preview: true` was almost always that default, not a choice:
    /// it's turned off, and the AI page still offers it. True when anything changed.
    pub fn migrate(&mut self) -> bool {
        if self.version >= SETTINGS_VERSION {
            return false;
        }
        self.preview = false;
        self.version = SETTINGS_VERSION;
        true
    }
}

/// How Quayside signs in to GitHub for Copilot.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    /// No GitHub identity at all (every non-Copilot provider).
    None,
    LoggedInUser,
    Token(String),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Credential::None => "None",
            Credential::LoggedInUser => "LoggedInUser",
            Credential::Token(_) => "Token(••••)",
        })
    }
}

/// A bring-your-own-key connection.
#[derive(Clone, PartialEq, Eq)]
pub struct Byok {
    pub base_url: String,
    pub wire_api: WireApi,
    pub api_key: Option<String>,
    pub model_provider: Option<&'static str>,
}

/// Everything a request needs, resolved from settings and the credential store.
#[derive(Clone)]
pub struct Plan {
    pub kind: ProviderKind,
    /// Where requests go, in words: "GitHub Copilot", "Ollama on this PC", "my-ai.openai.azure.com".
    pub label: String,
    pub model: Option<String>,
    pub model_label: String,
    pub byok: Option<Byok>,
    pub credential: Credential,
}

/// The runtime's built-in tool that finds deferred tools.
const TOOL_SEARCH: &str = "tool_search_tool";

/// The connection name BYOK requests use inside the runtime.
const CONNECTION: &str = "quayside";

fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub(super) fn is_azure(host: &str) -> bool {
    [".openai.azure.com", ".services.ai.azure.com", ".cognitiveservices.azure.com"].iter().any(|s| host.to_ascii_lowercase().ends_with(s))
}

/// The base URL requests go to: `/v1` (or Azure's `/openai/v1`) added when only a host was given,
/// and a pasted `/chat/completions` taken off. A key is only ever sent over https, unless the
/// endpoint is on this PC.
pub fn normalize_endpoint(input: &str, sends_key: bool) -> Result<String, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("Add the endpoint's address.".into());
    }
    let mut url = reqwest::Url::parse(text).map_err(|_| "The endpoint should be a full address, like https://api.openai.com/v1.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("The endpoint should start with https://.".into());
    }
    let host = url.host_str().unwrap_or_default().to_string();
    if host.is_empty() {
        return Err("The endpoint is missing its host name.".into());
    }
    if sends_key && url.scheme() == "http" && !is_loopback(&host) {
        return Err("Use https for an endpoint that isn't on this PC, so the key isn't sent in the clear.".into());
    }
    url.set_query(None);
    url.set_fragment(None);
    let mut path = url.path().trim_end_matches('/').to_string();
    for suffix in ["/chat/completions", "/responses", "/completions", "/models"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.to_string();
        }
    }
    if path.is_empty() {
        path = if is_azure(&host) { "/openai/v1".into() } else { "/v1".into() };
    } else if is_azure(&host) && (path.eq_ignore_ascii_case("/openai") || path.to_ascii_lowercase().starts_with("/openai/deployments/")) {
        // A classic Azure OpenAI address (a deployment's URL with its api-version): the v1 API
        // serves the same deployments, named as the model, and needs no api-version.
        path = "/openai/v1".into();
    }
    url.set_path(&path);
    Ok(url.to_string().trim_end_matches('/').to_string())
}

/// Resolves the chosen provider into a plan, or says in a sentence what's missing.
pub fn plan(settings: &AiSettings, provider_key: Option<String>, github_token: Option<String>) -> Result<Plan, String> {
    match settings.provider {
        ProviderKind::Off => Err("AI is off. Choose a provider on the AI page.".into()),
        ProviderKind::Copilot => {
            let model = Some(settings.copilot_model.trim().to_string()).filter(|m| !m.is_empty());
            let credential = match (settings.github_auth, github_token) {
                (GitHubAuth::Token, Some(token)) => Credential::Token(token),
                (GitHubAuth::Token, None) => return Err("Paste a GitHub token on the AI page, or switch back to your GitHub sign-in.".into()),
                (GitHubAuth::Automatic, _) => Credential::LoggedInUser,
            };
            Ok(Plan { kind: ProviderKind::Copilot, label: "GitHub Copilot".into(), model_label: model.clone().unwrap_or_else(|| "Auto".into()), model, byok: None, credential })
        }
        ProviderKind::OpenAi => {
            let key = provider_key.filter(|k| !k.trim().is_empty());
            let base_url = normalize_endpoint(&settings.endpoint, key.is_some())?;
            let model = settings.endpoint_model.trim().to_string();
            if model.is_empty() {
                return Err("Choose the model (or deployment) to use on the AI page.".into());
            }
            let host = reqwest::Url::parse(&base_url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
            Ok(Plan {
                kind: ProviderKind::OpenAi,
                label: host,
                model: Some(model.clone()),
                model_label: model,
                byok: Some(Byok { base_url, wire_api: settings.wire_api, api_key: key, model_provider: None }),
                credential: Credential::None,
            })
        }
        ProviderKind::Local => {
            let base_url = normalize_endpoint(settings.local_endpoint_or_default(), false)?;
            let model = settings.local_model.trim().to_string();
            if model.is_empty() {
                return Err("Choose the local model to use on the AI page.".into());
            }
            // Messages read "Quayside couldn't reach {label}", so another server goes by its address.
            let label = match settings.local_preset.label() {
                Some(product) => format!("{product} on this PC"),
                None => reqwest::Url::parse(&base_url).ok().and_then(|u| u.host_str().map(|h| u.port().map_or_else(|| h.to_string(), |p| format!("{h}:{p}")))).unwrap_or_default(),
            };
            Ok(Plan {
                kind: ProviderKind::Local,
                label,
                model: Some(model.clone()),
                model_label: model,
                byok: Some(Byok { base_url, wire_api: WireApi::Completions, api_key: None, model_provider: settings.local_preset.model_provider() }),
                credential: Credential::None,
            })
        }
    }
}

/// A client hosting the runtime as a child process: it can be stopped when idle to give its
/// memory back, and a crash in it can't take Quayside down. Its state stays in Quayside's folder.
pub fn client_options(credential: &Credential, runtime: PathBuf, home: PathBuf) -> ClientOptions {
    let process = SpawnedProcessOptions {
        program: CliProgram::Path(runtime),
        owned: OwnedRuntimeOptions::new().with_base_directory(home.clone()),
        working_directory: home,
        ..SpawnedProcessOptions::default()
    };
    let options = ClientOptions::new(ClientMode::Empty)
        .with_runtime(RuntimeConnection::for_spawned_stdio(process))
        .with_observability(|o| o.with_disable_client_telemetry(true));
    match credential {
        Credential::None => options.with_github(|g| g.with_use_logged_in_user(false)),
        Credential::LoggedInUser => options.with_github(|g| g.with_use_logged_in_user(true)),
        Credential::Token(token) => options.with_github(|g| g.with_token(token.clone()).with_use_logged_in_user(false)),
    }
}

/// An assist session: one system prompt, Quayside's own tools and nothing else (no built-in tools,
/// MCP servers, skills or custom instructions), and every runtime permission request refused.
/// Quayside's tools ask the user themselves before they change anything.
pub fn session_options(plan: &Plan, system: &str, home: PathBuf, tools: Vec<Tool>) -> CreateSessionOptions {
    let mut o = CreateSessionOptions::default();
    o.model = plan.model.clone();
    o.client_name = Some("Quayside".into());
    o.system_message = Some(SystemMessageConfig::new().with_mode("replace").with_content(system));
    o.events.streaming = Some(true);
    // Tool search keeps the tools a tool marks deferrable out of the model's context until it
    // looks for them. Only GitHub Copilot's own models get it; other providers load every tool.
    let search = plan.kind == ProviderKind::Copilot && plan.byok.is_none() && tools.iter().any(|t| t.defer == Some(DeferMode::Auto));
    let mut tools = tools;
    if !search {
        for tool in &mut tools {
            tool.defer = Some(DeferMode::Never);
        }
    }
    let mut available: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
    if search {
        available.push(TOOL_SEARCH.into());
    }
    o.tools.available_tools = Some(available);
    if !tools.is_empty() {
        let mut config = ToolSearchConfig::new();
        config.enabled = Some(search);
        o.tools.search = Some(config);
        o.tools.definitions = Some(tools);
    }
    o.mcp.disabled_servers = Some(vec!["github-mcp-server".into()]);
    o.skills.enabled = Some(false);
    o.instructions.skip_custom_instructions = Some(true);
    o.enable_config_discovery = Some(false);
    o.working_directory = Some(home);
    o.github.telemetry_enabled = Some(false);
    o.permissions.on_request = Some(Arc::new(DenyAllHandler));
    if let Some(byok) = &plan.byok {
        let mut provider = NamedProviderConfig::new(CONNECTION, byok.base_url.clone());
        provider.provider_type = Some("openai".into());
        provider.wire_api = Some(match byok.wire_api {
            WireApi::Completions => "completions",
            WireApi::Responses => "responses",
        }
        .into());
        provider.api_key = byok.api_key.clone();
        provider.model_provider = byok.model_provider.map(str::to_string);
        o.inference.providers = Some(vec![provider]);
        o.inference.default_provider = Some(Some(CONNECTION.into()));
        o.github.capi = Some(CapiSessionOptions::new().with_enabled(false));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_are_completed_and_kept_safe() {
        assert_eq!(normalize_endpoint("https://api.openai.com", true).unwrap(), "https://api.openai.com/v1");
        assert_eq!(normalize_endpoint(" https://api.openai.com/v1/ ", true).unwrap(), "https://api.openai.com/v1");
        assert_eq!(normalize_endpoint("https://shop-ai.openai.azure.com/", true).unwrap(), "https://shop-ai.openai.azure.com/openai/v1");
        assert_eq!(normalize_endpoint("https://shop.services.ai.azure.com/openai/v1/chat/completions?api-version=x", true).unwrap(), "https://shop.services.ai.azure.com/openai/v1");
        assert_eq!(normalize_endpoint("https://shop-ai.openai.azure.com/openai", true).unwrap(), "https://shop-ai.openai.azure.com/openai/v1");
        assert_eq!(
            normalize_endpoint("https://shop-ai.openai.azure.com/openai/deployments/gpt-4o/chat/completions?api-version=2024-10-21", true).unwrap(),
            "https://shop-ai.openai.azure.com/openai/v1",
            "a classic deployment URL becomes the v1 API, which needs no api-version"
        );
        assert_eq!(normalize_endpoint("https://shop.cognitiveservices.azure.com/openai/v1/responses?api-version=preview", true).unwrap(), "https://shop.cognitiveservices.azure.com/openai/v1");
        assert_eq!(normalize_endpoint("https://shop.services.ai.azure.com/models", true).unwrap(), "https://shop.services.ai.azure.com/openai/v1", "Foundry's model inference address");
        assert_eq!(normalize_endpoint("https://gateway.example.com/openai/deployments/x", true).unwrap(), "https://gateway.example.com/openai/deployments/x", "only Azure's own hosts are rewritten");
        assert_eq!(normalize_endpoint("http://localhost:11434", false).unwrap(), "http://localhost:11434/v1");
        assert_eq!(normalize_endpoint("http://127.0.0.1:5273/v1", true).unwrap(), "http://127.0.0.1:5273/v1");
        assert!(normalize_endpoint("http://ai.example.com/v1", true).unwrap_err().contains("https"));
        assert_eq!(normalize_endpoint("http://gpu-box.lan:8000/v1", false).unwrap(), "http://gpu-box.lan:8000/v1");
        assert!(normalize_endpoint("api.openai.com", true).is_err());
        assert!(normalize_endpoint("ftp://x/v1", false).is_err());
        assert!(normalize_endpoint("", false).is_err());
    }

    fn settings(provider: ProviderKind) -> AiSettings {
        AiSettings { provider, ..AiSettings::default() }
    }

    #[test]
    fn off_is_the_default_and_plans_nothing() {
        let s = AiSettings::default();
        assert_eq!(s.provider, ProviderKind::Off);
        assert!(!s.preview, "requests go straight out unless the preview is turned on");
        assert!(plan(&s, None, None).is_err());
    }

    #[test]
    fn copilot_uses_github_sign_in_and_copilot_models() {
        let p = plan(&settings(ProviderKind::Copilot), Some("sk-ignored".into()), None).unwrap();
        assert_eq!((p.label.as_str(), p.model.as_deref(), p.model_label.as_str()), ("GitHub Copilot", None, "Auto"));
        assert_eq!(p.credential, Credential::LoggedInUser);
        let o = session_options(&p, "system", PathBuf::from("home"), Vec::new());
        assert!(o.inference.providers.is_none() && o.inference.default_provider.is_none());
        assert!(o.github.capi.is_none(), "Copilot's own models stay on");
        assert_eq!(o.tools.available_tools, Some(Vec::new()));
        assert_eq!(o.system_message.as_ref().and_then(|s| s.mode.as_deref()), Some("replace"));
        assert_eq!(o.system_message.as_ref().and_then(|s| s.content.as_deref()), Some("system"));
        assert_eq!(o.mcp.disabled_servers, Some(vec!["github-mcp-server".to_string()]));

        let pasted = AiSettings { github_auth: GitHubAuth::Token, copilot_model: "claude-haiku-4.5".into(), ..settings(ProviderKind::Copilot) };
        assert!(plan(&pasted, None, None).is_err(), "a pasted-token choice without a token says so");
        let p = plan(&pasted, None, Some("gho_x".into())).unwrap();
        assert_eq!(p.credential, Credential::Token("gho_x".into()));
        assert_eq!(p.model.as_deref(), Some("claude-haiku-4.5"));
        let c = client_options(&p.credential, PathBuf::from("rt.exe"), PathBuf::from("home"));
        assert_eq!((c.github.token.as_deref(), c.github.use_logged_in_user), (Some("gho_x"), Some(false)));
        assert_eq!(c.mode, ClientMode::Empty);
        assert!(matches!(&c.runtime, Some(RuntimeConnection::SpawnedStdio(p)) if matches!(&p.program, CliProgram::Path(x) if x == &PathBuf::from("rt.exe"))));
    }

    #[test]
    fn openai_compatible_is_byok_with_copilot_models_off() {
        let s = AiSettings { endpoint: "https://shop-ai.openai.azure.com".into(), endpoint_model: "gpt-5-mini".into(), wire_api: WireApi::Responses, ..settings(ProviderKind::OpenAi) };
        let p = plan(&s, Some("key-1".into()), Some("gho_unused".into())).unwrap();
        assert_eq!((p.label.as_str(), p.model.as_deref()), ("shop-ai.openai.azure.com", Some("gpt-5-mini")));
        assert_eq!(p.credential, Credential::None, "no GitHub identity for other providers");
        let o = session_options(&p, "sys", PathBuf::from("home"), Vec::new());
        let providers = o.inference.providers.as_ref().unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].base_url, "https://shop-ai.openai.azure.com/openai/v1");
        assert_eq!(providers[0].provider_type.as_deref(), Some("openai"));
        assert_eq!(providers[0].wire_api.as_deref(), Some("responses"));
        assert_eq!(providers[0].api_key.as_deref(), Some("key-1"));
        assert_eq!(o.inference.default_provider, Some(Some(CONNECTION.to_string())));
        assert_eq!(o.github.capi.as_ref().and_then(|c| c.enabled), Some(false));
        let c = client_options(&p.credential, PathBuf::from("rt"), PathBuf::from("home"));
        assert_eq!((c.github.token.as_deref(), c.github.use_logged_in_user), (None, Some(false)));

        assert!(plan(&AiSettings { endpoint_model: String::new(), ..s.clone() }, Some("k".into()), None).is_err());
        assert!(plan(&AiSettings { endpoint: "http://remote.example.com".into(), ..s }, Some("k".into()), None).is_err(), "no keys over plain http");
    }

    #[test]
    fn local_models_need_no_key_and_use_their_preset() {
        let s = AiSettings { local_model: "llama3.2".into(), ..settings(ProviderKind::Local) };
        let p = plan(&s, Some("never-sent".into()), None).unwrap();
        assert_eq!(p.label, "Ollama on this PC");
        let byok = p.byok.as_ref().unwrap();
        assert_eq!((byok.base_url.as_str(), byok.api_key.as_deref(), byok.model_provider), ("http://localhost:11434/v1", None, Some("ollama")));
        let foundry = AiSettings { local_preset: LocalPreset::FoundryLocal, local_endpoint: "http://127.0.0.1:60123/v1".into(), ..s.clone() };
        assert_eq!(plan(&foundry, None, None).unwrap().byok.unwrap().base_url, "http://127.0.0.1:60123/v1");
        let other = AiSettings { local_preset: LocalPreset::Other, local_endpoint: "http://gpu-box.lan:8000/v1".into(), ..s.clone() };
        assert_eq!(plan(&other, None, None).unwrap().label, "gpu-box.lan:8000", "another server goes by its address");
        assert!(plan(&AiSettings { local_model: " ".into(), ..s }, None, None).is_err());
    }

    #[test]
    fn older_settings_stop_previewing_once_and_keep_later_choices() {
        let old: AiSettings = serde_json::from_str(r#"{"provider":"copilot","preview":true,"copilotModel":"gpt-5"}"#).unwrap();
        assert_eq!(old.version, 0, "files from before versions read as version 0");
        let mut migrated = old.clone();
        assert!(migrated.migrate(), "an old file is rewritten");
        assert_eq!((migrated.preview, migrated.version, migrated.copilot_model.as_str()), (false, SETTINGS_VERSION, "gpt-5"));
        assert!(!migrated.migrate(), "only once");

        let chosen: AiSettings = serde_json::from_str(r#"{"version":1,"provider":"copilot","preview":true}"#).unwrap();
        let mut kept = chosen.clone();
        assert!(!kept.migrate());
        assert!(kept.preview, "turning the preview on after the change sticks");
        assert_eq!(serde_json::to_value(AiSettings::default()).unwrap()["version"], SETTINGS_VERSION);
    }

    #[test]
    fn saved_settings_carry_no_secrets_and_fill_gaps_with_defaults() {
        let s = AiSettings { provider: ProviderKind::OpenAi, endpoint: "https://x/v1".into(), endpoint_model: "m".into(), ..AiSettings::default() };
        let json = serde_json::to_string(&s).unwrap();
        for word in ["key", "token", "secret", "password"] {
            assert!(!json.to_ascii_lowercase().contains(word), "{word} in {json}");
        }
        let partial: AiSettings = serde_json::from_str(r#"{"provider":"local","localModel":"phi"}"#).unwrap();
        assert_eq!((partial.provider, partial.preview, partial.local_model.as_str()), (ProviderKind::Local, false, "phi"));
        assert_eq!(format!("{:?}", Credential::Token("gho_secret".into())), "Token(••••)");
    }
}
