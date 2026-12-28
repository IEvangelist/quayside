//! Servers read through their OpenAI-style APIs: LM Studio (its REST API at `/api/v1/models`, or
//! `/api/v0/models` before LM Studio 0.4, which say more than `/v1/models`), llama.cpp's server
//! (`/props` and `/v1/models`), and Test's chat for every server but Ollama: one streamed
//! `/chat/completions` whose last chunks carry the token count and, from llama.cpp, Ollama and
//! Model Runner, the speed it measured itself.

use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{LIST, MAX_TOKENS, Miss, Model, ModelKind, PROMPT, Server, TestResult, get_json};
use crate::{
    engine::error::{EngineError, EngineResult},
    http::Purpose,
};

// ───────────── LM Studio ─────────────

#[derive(Deserialize, Default)]
pub(crate) struct LmModels {
    #[serde(default)]
    pub models: Vec<LmModel>,
}

/// One model in LM Studio's v1 REST API.
#[derive(Deserialize, Default)]
pub(crate) struct LmModel {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub quantization: Option<LmQuantization>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub params_string: Option<String>,
    #[serde(default)]
    pub loaded_instances: Vec<LmInstance>,
    #[serde(default)]
    pub max_context_length: Option<u64>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub capabilities: Option<LmCapabilities>,
}

#[derive(Deserialize, Default)]
pub(crate) struct LmQuantization {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct LmInstance {
    #[serde(default)]
    pub config: LmInstanceConfig,
}

#[derive(Deserialize, Default)]
pub(crate) struct LmInstanceConfig {
    #[serde(default)]
    pub context_length: Option<u64>,
}

#[derive(Deserialize, Default)]
pub(crate) struct LmCapabilities {
    #[serde(default)]
    pub vision: Option<bool>,
    #[serde(default)]
    pub trained_for_tool_use: Option<bool>,
}

/// LM Studio's v0 REST API, before 0.4.
#[derive(Deserialize, Default)]
pub(crate) struct LmModelsV0 {
    #[serde(default)]
    pub data: Vec<LmModelV0>,
}

#[derive(Deserialize, Default)]
pub(crate) struct LmModelV0 {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub compatibility_type: Option<String>,
    #[serde(default)]
    pub quantization: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub max_context_length: Option<u64>,
}

pub(crate) fn lm_models(list: LmModels) -> Vec<Model> {
    list.models
        .into_iter()
        .filter(|m| !m.key.is_empty() && m.kind != "decision")
        .map(|m| {
            let loaded = m.loaded_instances.first().map(|i| super::Loaded { context: i.config.context_length, ..Default::default() });
            Model {
                id: m.key,
                family: m.architecture.filter(|a| !a.is_empty()),
                parameters: m.params_string.filter(|p| !p.is_empty()),
                quantization: m.quantization.and_then(|q| q.name).filter(|q| !q.is_empty()),
                format: m.format,
                size_bytes: m.size_bytes,
                context_length: m.max_context_length,
                kind: if m.kind == "embedding" || m.kind == "embeddings" { ModelKind::Embedding } else { ModelKind::Chat },
                tools: m.capabilities.as_ref().and_then(|c| c.trained_for_tool_use),
                vision: m.capabilities.as_ref().and_then(|c| c.vision),
                loaded,
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) fn lm_models_v0(list: LmModelsV0) -> Vec<Model> {
    list.data
        .into_iter()
        .filter(|m| !m.id.is_empty())
        .map(|m| Model {
            loaded: (m.state.as_deref() == Some("loaded")).then(super::Loaded::default),
            id: m.id,
            family: m.arch.filter(|a| !a.is_empty()),
            quantization: m.quantization.filter(|q| !q.is_empty()),
            format: m.compatibility_type,
            context_length: m.max_context_length,
            kind: if m.kind.starts_with("embedding") { ModelKind::Embedding } else { ModelKind::Chat },
            vision: Some(m.kind == "vlm"),
            ..Default::default()
        })
        .collect()
}

pub(crate) async fn read_lm_studio(server: &mut Server) -> Result<(), Miss> {
    let base = server.address.clone();
    match get_json::<LmModels>(LIST, &format!("{base}/api/v1/models")).await {
        Ok(list) => server.models = lm_models(list),
        Err(Miss::Status(404)) => match get_json::<LmModelsV0>(LIST, &format!("{base}/api/v0/models")).await {
            Ok(list) => server.models = lm_models_v0(list),
            Err(Miss::Status(404)) => {
                server.models = generic(&base).await?;
                server.note = Some("This LM Studio lists only its models' names. LM Studio 0.4 or later also says their size and context.".into());
            }
            Err(other) => return Err(other),
        },
        Err(other) => return Err(other),
    }
    Ok(())
}

// ───────────── llama.cpp ─────────────

/// `/props`: the server's settings. Its shape tells llama.cpp from another server on the port.
#[derive(Deserialize)]
pub(crate) struct Props {
    pub default_generation_settings: Value,
    #[serde(default)]
    pub model_path: Option<String>,
    #[serde(default)]
    pub build_info: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct OpenAiModels {
    #[serde(default)]
    pub data: Vec<OpenAiModel>,
}

#[derive(Deserialize, Default)]
pub(crate) struct OpenAiModel {
    #[serde(default)]
    pub id: String,
    /// llama.cpp adds the GGUF file's facts.
    #[serde(default)]
    pub meta: Option<LlamaMeta>,
}

#[derive(Deserialize, Default)]
pub(crate) struct LlamaMeta {
    #[serde(default)]
    pub n_params: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub n_ctx_train: Option<u64>,
}

/// `1235814432` parameters as `1.2B`.
pub(crate) fn params(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{:.1}B", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.0}M", n as f64 / 1e6),
        n => n.to_string(),
    }
}

pub(crate) fn llama_models(props: &Props, list: OpenAiModels) -> Vec<Model> {
    let context = props.default_generation_settings.get("n_ctx").and_then(Value::as_u64);
    list.data
        .into_iter()
        .filter(|m| !m.id.is_empty())
        .map(|m| {
            let meta = m.meta.unwrap_or_default();
            Model {
                parameters: meta.n_params.map(params),
                size_bytes: meta.size,
                context_length: meta.n_ctx_train,
                format: Some("gguf".into()),
                // llama-server serves the model it was started with, so it's loaded.
                loaded: Some(super::Loaded { context, ..Default::default() }),
                kind: if m.id.to_ascii_lowercase().contains("embed") { ModelKind::Embedding } else { ModelKind::Chat },
                id: m.id,
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) async fn read_llama_cpp(server: &mut Server) -> Result<(), Miss> {
    let base = server.address.clone();
    let props: Props = get_json(LIST, &format!("{base}/props")).await?;
    let list: OpenAiModels = get_json(LIST, &format!("{base}/v1/models")).await?;
    server.version = props.build_info.clone();
    server.models = llama_models(&props, list);
    if server.models.is_empty()
        && let Some(path) = props.model_path.as_deref()
    {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        server.models.push(Model { id: file, format: Some("gguf".into()), loaded: Some(super::Loaded::default()), ..Default::default() });
    }
    Ok(())
}

/// Names from `/v1/models`, for servers that say nothing else.
async fn generic(base: &str) -> Result<Vec<Model>, Miss> {
    let list: OpenAiModels = get_json(LIST, &format!("{base}/v1/models")).await?;
    Ok(list.data.into_iter().filter(|m| !m.id.is_empty()).map(|m| Model { id: m.id, ..Default::default() }).collect())
}

// ───────────── Test ─────────────

/// What a streamed chat's chunks add up to.
#[derive(Default)]
pub(crate) struct Stream {
    pub reply: String,
    pub first_token_ms: Option<u32>,
    pub last_token_ms: Option<u32>,
    pub chunks: u32,
    pub tokens: Option<u32>,
    pub rate: Option<f64>,
    pub cut_short: bool,
    pub done: bool,
}

impl Stream {
    /// Takes one server-sent line, `ms` after the request went out. Returns new text, if any.
    pub(crate) fn take(&mut self, line: &str, ms: u32) -> EngineResult<Option<String>> {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { return Ok(None) };
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else { return Ok(None) };
        if let Some(error) = chunk.get("error") {
            let text = error.get("message").and_then(Value::as_str).or_else(|| error.as_str()).unwrap_or("an error");
            return Err(EngineError::Command { message: format!("The model couldn't answer: {}", super::shown_long(text)), detail: None });
        }
        if let Some(n) = chunk.pointer("/usage/completion_tokens").and_then(Value::as_u64) {
            self.tokens = Some(n as u32);
        }
        if let Some(rate) = chunk.pointer("/timings/predicted_per_second").and_then(Value::as_f64).filter(|r| r.is_finite() && *r > 0.0) {
            self.rate = Some(rate);
        }
        let choice = chunk.pointer("/choices/0");
        if choice.and_then(|c| c.get("finish_reason")).and_then(Value::as_str) == Some("length") {
            self.cut_short = true;
        }
        let delta = choice.and_then(|c| c.get("delta"));
        let text =
            ["content", "reasoning_content", "reasoning"].iter().find_map(|k| delta.and_then(|d| d.get(*k)).and_then(Value::as_str).filter(|t| !t.is_empty()));
        let Some(text) = text else { return Ok(None) };
        self.first_token_ms.get_or_insert(ms);
        self.last_token_ms = Some(ms);
        self.chunks += 1;
        self.reply.push_str(text);
        Ok(Some(text.to_string()))
    }

    pub(crate) fn result(&self, total_ms: u32) -> TestResult {
        let tokens = self.tokens.or((self.chunks > 0).then_some(self.chunks));
        let rate = self.rate.or_else(|| {
            let (first, last, n) = (self.first_token_ms?, self.last_token_ms?, tokens?);
            (last > first && n > 1).then(|| (n - 1) as f64 / ((last - first) as f64 / 1000.0))
        });
        TestResult {
            prompt: PROMPT.into(),
            reply: self.reply.trim().to_string(),
            tokens,
            tokens_per_second: rate,
            first_token_ms: self.first_token_ms,
            load_ms: None,
            total_ms,
            cut_short: self.cut_short,
        }
    }
}

pub(crate) async fn chat(api: &str, model: &str, on_text: &mut (dyn FnMut(&str) + Send)) -> EngineResult<TestResult> {
    let client = crate::http::client(Purpose::LoopbackStream).map_err(|e| EngineError::Io(e.to_string()))?;
    let started = Instant::now();
    let mut body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": PROMPT }],
        "max_tokens": MAX_TOKENS,
        "temperature": 0,
        "stream": true,
        "stream_options": { "include_usage": true },
    });
    let mut response = send(&client, api, &body).await?;
    // Some servers turn down stream_options; ask again without it.
    if response.status().as_u16() == 400 {
        if let Some(map) = body.as_object_mut() {
            map.remove("stream_options");
        }
        response = send(&client, api, &body).await?;
    }
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let said = super::error_text(response).await;
        return Err(match (code, said) {
            (404, _) => EngineError::InvalidInput(format!("The server doesn't have {model}.")),
            (_, Some(said)) => EngineError::Command { message: format!("The model couldn't answer: {said}"), detail: None },
            (code, None) => EngineError::Command { message: format!("The server answered with HTTP {code}."), detail: None },
        });
    }
    let mut stream = Stream::default();
    let mut lines = super::ollama::LineReader::new(response);
    while let Some(line) = lines.next().await? {
        if let Some(text) = stream.take(&line, started.elapsed().as_millis() as u32)? {
            on_text(&text);
        }
        if stream.done {
            break;
        }
    }
    if stream.chunks == 0 && stream.tokens.is_none() {
        return Err(EngineError::Command { message: "The model answered with nothing.".into(), detail: None });
    }
    Ok(stream.result(started.elapsed().as_millis() as u32))
}

async fn send(client: &reqwest::Client, api: &str, body: &Value) -> EngineResult<reqwest::Response> {
    client
        .post(format!("{api}/chat/completions"))
        .json(body)
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("The model server"), detail: Some(e.to_string()) })
}
