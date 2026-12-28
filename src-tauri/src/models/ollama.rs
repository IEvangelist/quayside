//! Ollama's own API (`/api/*`), which Podman AI Lab's API speaks too: the models it keeps
//! (`/api/tags`), the ones in memory (`/api/ps`), their layer shapes (`/api/show`, once per model
//! digest), pulls with progress (`/api/pull`), removal (`/api/delete`) and a chat for Test
//! (`/api/chat`), whose last line says how long loading and answering took.

use std::time::Instant;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{DETAILS, LIST, MAX_TOKENS, Miss, Model, ModelKind, PROMPT, Provider, Server, Shape, TestResult, get_json, post_json};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::{LayerPhase, LayerProgress, PullProgress},
    },
    http::Purpose,
    locks::LockExt,
};

#[derive(Deserialize)]
struct Version {
    version: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct Tags {
    #[serde(default)]
    pub models: Vec<Tag>,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct Tag {
    pub name: String,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub details: TagDetails,
    /// From Ollama 0.7: what the model does (`completion`, `tools`, `embedding`, `vision`, `thinking`).
    #[serde(default)]
    pub capabilities: Option<Vec<String>>,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct TagDetails {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub family: Option<String>,
    #[serde(default)]
    pub parameter_size: Option<String>,
    #[serde(default)]
    pub quantization_level: Option<String>,
    /// Newer Ollama lists these too, which spares a call to /api/show.
    #[serde(default)]
    pub context_length: Option<u64>,
}

#[derive(Deserialize, Default)]
pub(crate) struct Ps {
    #[serde(default)]
    pub models: Vec<Running>,
}

#[derive(Deserialize, Default)]
pub(crate) struct Running {
    pub name: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub size_vram: Option<u64>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub context_length: Option<u64>,
}

#[derive(Deserialize, Default)]
pub(crate) struct Show {
    #[serde(default)]
    pub model_info: Map<String, Value>,
    #[serde(default)]
    pub capabilities: Option<Vec<String>>,
}

/// What /api/show adds to a listing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Details {
    pub context: Option<u64>,
    pub capabilities: Option<Vec<String>>,
    pub shape: Option<Shape>,
}

/// The first number of a metadata value: some models give per-layer counts as a list.
fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(n) => n.as_u64(),
        Value::Array(items) => items.iter().filter_map(Value::as_u64).max(),
        _ => None,
    }
}

impl Show {
    pub(crate) fn details(&self) -> Details {
        let info = &self.model_info;
        let arch = info.get("general.architecture").and_then(Value::as_str).unwrap_or_default();
        let key = |k: &str| info.get(&format!("{arch}.{k}"));
        let shape = match (number(key("block_count")), number(key("embedding_length")), number(key("attention.head_count"))) {
            (Some(layers), Some(embedding), Some(heads)) => {
                Some(Shape { layers, embedding, heads, kv_heads: number(key("attention.head_count_kv")).unwrap_or(heads) })
            }
            _ => None,
        };
        Details { context: number(key("context_length")), capabilities: self.capabilities.clone(), shape }
    }
}

/// A listing's models, with what's in memory and any details /api/show gave before.
pub(crate) fn models(tags: Tags, ps: Ps, details: &dyn Fn(&str) -> Option<Details>) -> Vec<Model> {
    tags.models
        .into_iter()
        .map(|t| {
            let more = t.digest.as_deref().and_then(details).unwrap_or_default();
            let capabilities = t.capabilities.clone().or(more.capabilities);
            let has = |c: &str| capabilities.as_ref().map(|list| list.iter().any(|x| x == c));
            let family = t.details.family.clone().filter(|f| !f.is_empty());
            let embedding = has("embedding").unwrap_or(false) || (capabilities.is_none() && family.as_deref().is_some_and(|f| f.contains("bert")));
            let loaded = ps.models.iter().find(|r| r.name == t.name).map(|r| super::Loaded {
                bytes: r.size,
                gpu_bytes: r.size_vram,
                context: r.context_length,
                until: r.expires_at.clone(),
            });
            Model {
                id: t.name.clone(),
                family,
                parameters: t.details.parameter_size.clone().filter(|p| !p.is_empty()),
                quantization: t.details.quantization_level.clone().filter(|q| !q.is_empty()),
                format: t.details.format.clone().filter(|f| !f.is_empty()),
                size_bytes: t.size,
                context_length: t.details.context_length.or(more.context),
                kind: if embedding { ModelKind::Embedding } else { ModelKind::Chat },
                tools: has("tools"),
                vision: has("vision"),
                loaded,
                fit: Default::default(),
                modified: t.modified_at.clone(),
                shape: more.shape,
            }
        })
        .collect()
}

/// Reads an Ollama (or Podman AI Lab) server's version and models.
pub(crate) async fn read(server: &mut Server) -> Result<(), Miss> {
    let base = server.address.clone();
    let (version_url, tags_url, ps_url) = (format!("{base}/api/version"), format!("{base}/api/tags"), format!("{base}/api/ps"));
    let (version, tags, ps) = tokio::join!(get_json::<Version>(LIST, &version_url), get_json::<Tags>(LIST, &tags_url), get_json::<Ps>(LIST, &ps_url));
    server.version = version.ok().map(|v| v.version);
    let tags = tags?;
    // Podman AI Lab answers /api/show with nothing, so only Ollama is asked for shapes.
    if server.provider == Provider::Ollama {
        learn_details(&base, &tags).await;
    }
    let known = DETAILS.lock_safe().clone();
    server.models = models(tags, ps.unwrap_or_default(), &|digest| known.get(digest).cloned());
    Ok(())
}

/// Asks /api/show about models it hasn't asked about, four at a time; a digest's answer never changes.
async fn learn_details(base: &str, tags: &Tags) {
    let wanted: Vec<(String, String)> = {
        let known = DETAILS.lock_safe();
        tags.models.iter().filter_map(|t| Some((t.name.clone(), t.digest.clone()?))).filter(|(_, d)| !known.contains_key(d)).take(32).collect()
    };
    for chunk in wanted.chunks(4) {
        let mut asking = tokio::task::JoinSet::new();
        for (name, digest) in chunk.iter().cloned() {
            let url = format!("{base}/api/show");
            asking.spawn(async move { (digest, post_json::<Show>(LIST, &url, &json!({ "model": name })).await) });
        }
        for (digest, show) in asking.join_all().await {
            if let Ok(show) = show {
                let mut known = DETAILS.lock_safe();
                if known.len() > 512 {
                    known.clear();
                }
                known.insert(digest, show.details());
            }
        }
    }
}

// ───────────── Pulls ─────────────

/// One line of a pull's progress.
#[derive(Deserialize, Default)]
pub(crate) struct PullLine {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub completed: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Applies one line of `/api/pull` to the progress. Errors end the pull with Ollama's words.
pub(crate) fn apply(progress: &mut PullProgress, line: &str) -> EngineResult<bool> {
    let Ok(p) = serde_json::from_str::<PullLine>(line.trim()) else { return Ok(false) };
    if let Some(error) = p.error {
        return Err(EngineError::Command { message: pull_error(&error), detail: Some(error) });
    }
    let status = p.status.unwrap_or_default();
    match (p.digest, status.as_str()) {
        (Some(digest), _) => {
            let id = digest.trim_start_matches("sha256:").to_string();
            let total = p.total;
            let current = p.completed.unwrap_or(0);
            let done = total.is_some_and(|t| current >= t && t > 0);
            let phase = if done { LayerPhase::Done } else { LayerPhase::Downloading };
            match progress.layers.iter_mut().find(|l| l.id == id) {
                Some(layer) => {
                    layer.phase = phase;
                    layer.current_bytes = Some(current);
                    layer.total_bytes = total.or(layer.total_bytes);
                }
                None => progress.layers.push(LayerProgress { id, phase, current_bytes: Some(current), total_bytes: total }),
            }
            progress.message = None;
        }
        (None, "verifying sha256 digest") => {
            for layer in progress.layers.iter_mut().filter(|l| l.phase != LayerPhase::Done) {
                layer.phase = LayerPhase::Verifying;
            }
            progress.message = Some("Verifying".into());
        }
        (None, "success") => {
            for layer in &mut progress.layers {
                layer.phase = LayerPhase::Done;
                layer.current_bytes = layer.total_bytes.or(layer.current_bytes);
            }
            progress.message = Some("Pulled".into());
        }
        (None, "pulling manifest") => progress.message = Some("Reading the manifest".into()),
        (None, "writing manifest") => progress.message = Some("Writing the manifest".into()),
        (None, other) if !other.is_empty() => progress.message = Some(super::shown_long(other)),
        _ => return Ok(false),
    }
    Ok(true)
}

/// Ollama's pull errors, in words that say what to do.
fn pull_error(error: &str) -> String {
    if error.contains("file does not exist") || error.contains("not found") {
        "Ollama's library has no model by that name. Check the name and tag on ollama.com/library.".into()
    } else if error.contains("no space left") {
        "The disk Ollama keeps its models on is full.".into()
    } else {
        format!("Ollama couldn't pull it: {}", super::shown_long(error))
    }
}

pub(crate) async fn pull(base: &str, model: &str, report: &mut (dyn FnMut(&PullProgress, bool) + Send)) -> EngineResult<()> {
    let client = crate::http::client(Purpose::LoopbackStream).map_err(|e| EngineError::Io(e.to_string()))?;
    let response = client
        .post(format!("{base}/api/pull"))
        .json(&json!({ "model": model, "stream": true }))
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("Ollama"), detail: Some(e.to_string()) })?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let said = super::error_text(response).await;
        return Err(EngineError::Command {
            message: said.as_deref().map(pull_error).unwrap_or_else(|| format!("Ollama answered the pull with HTTP {code}.")),
            detail: said,
        });
    }
    let mut progress = PullProgress::default();
    let mut lines = LineReader::new(response);
    let mut succeeded = false;
    while let Some(line) = lines.next().await? {
        if apply(&mut progress, &line)? {
            succeeded |= line.contains("\"success\"");
            report(&progress, succeeded);
        }
    }
    if succeeded { Ok(()) } else { Err(EngineError::Command { message: "Ollama stopped before the pull finished.".into(), detail: None }) }
}

/// Reads a streamed body a line at a time.
pub(crate) struct LineReader {
    response: reqwest::Response,
    pending: Vec<u8>,
    done: bool,
}

/// The longest line a stream may send before it's cut off.
const MAX_LINE: usize = 1 << 20;

impl LineReader {
    pub(crate) fn new(response: reqwest::Response) -> Self {
        LineReader { response, pending: Vec::new(), done: false }
    }

    pub(crate) async fn next(&mut self) -> EngineResult<Option<String>> {
        loop {
            if let Some(at) = self.pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=at).collect();
                return Ok(Some(String::from_utf8_lossy(&line).trim_end().to_string()));
            }
            if self.done {
                if self.pending.is_empty() {
                    return Ok(None);
                }
                let rest = std::mem::take(&mut self.pending);
                return Ok(Some(String::from_utf8_lossy(&rest).trim_end().to_string()));
            }
            match self.response.chunk().await {
                Ok(Some(chunk)) => {
                    self.pending.extend_from_slice(&chunk);
                    if self.pending.len() > MAX_LINE {
                        return Err(EngineError::Io("The server sent a line longer than a megabyte.".into()));
                    }
                }
                Ok(None) => self.done = true,
                Err(e) if e.is_timeout() => {
                    return Err(EngineError::Command { message: "The model server stopped sending for five minutes.".into(), detail: Some(e.to_string()) });
                }
                Err(e) => return Err(EngineError::Command { message: "The model server closed the connection.".into(), detail: Some(e.to_string()) }),
            }
        }
    }
}

// ───────────── Remove ─────────────

pub(crate) async fn remove(base: &str, model: &str) -> EngineResult<()> {
    let client = crate::http::client(LIST).map_err(|e| EngineError::Io(e.to_string()))?;
    let response = client
        .delete(format!("{base}/api/delete"))
        .json(&json!({ "model": model }))
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("Ollama"), detail: Some(e.to_string()) })?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        404 => Err(EngineError::InvalidInput(format!("Ollama doesn't have {model}."))),
        code => Err(EngineError::Command { message: format!("Ollama answered with HTTP {code}."), detail: super::error_text(response).await }),
    }
}

// ───────────── Test ─────────────

/// One line of a streamed `/api/chat`.
#[derive(Deserialize, Default)]
pub(crate) struct ChatLine {
    #[serde(default)]
    pub message: Option<ChatMessage>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub done_reason: Option<String>,
    #[serde(default)]
    pub load_duration: Option<u64>,
    #[serde(default)]
    pub eval_count: Option<u32>,
    #[serde(default)]
    pub eval_duration: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct ChatMessage {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub thinking: Option<String>,
}

/// What a chat's lines add up to.
#[derive(Default)]
pub(crate) struct Chat {
    pub reply: String,
    pub first_token_ms: Option<u32>,
    pub result: Option<TestResult>,
}

impl Chat {
    /// Takes one line, `ms` after the request went out. Returns the new text, if any.
    pub(crate) fn take(&mut self, line: &str, ms: u32) -> EngineResult<Option<String>> {
        let Ok(c) = serde_json::from_str::<ChatLine>(line.trim()) else { return Ok(None) };
        if let Some(error) = c.error {
            return Err(EngineError::Command { message: format!("Ollama couldn't answer: {}", super::shown_long(&error)), detail: Some(error) });
        }
        let text = c.message.map(|m| if m.content.is_empty() { m.thinking.unwrap_or_default() } else { m.content }).unwrap_or_default();
        if !text.is_empty() {
            self.first_token_ms.get_or_insert(ms);
            self.reply.push_str(&text);
        }
        if c.done {
            let rate = match (c.eval_count, c.eval_duration) {
                (Some(n), Some(ns)) if ns > 0 => Some(n as f64 / (ns as f64 / 1e9)),
                _ => None,
            };
            self.result = Some(TestResult {
                prompt: PROMPT.into(),
                reply: self.reply.trim().to_string(),
                tokens: c.eval_count,
                tokens_per_second: rate,
                first_token_ms: self.first_token_ms,
                load_ms: c.load_duration.map(|ns| (ns / 1_000_000) as u32),
                total_ms: ms,
                cut_short: c.done_reason.as_deref() == Some("length"),
            });
        }
        Ok((!text.is_empty()).then_some(text))
    }
}

pub(crate) async fn chat(base: &str, model: &str, on_text: &mut (dyn FnMut(&str) + Send)) -> EngineResult<TestResult> {
    let client = crate::http::client(Purpose::LoopbackStream).map_err(|e| EngineError::Io(e.to_string()))?;
    let started = Instant::now();
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": PROMPT }],
        "stream": true,
        "options": { "num_predict": MAX_TOKENS, "temperature": 0 },
    });
    let response = client
        .post(format!("{base}/api/chat"))
        .json(&body)
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("Ollama"), detail: Some(e.to_string()) })?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let said = super::error_text(response).await;
        return Err(match (code, said) {
            (404, _) => EngineError::InvalidInput(format!("Ollama doesn't have {model}. Pull it first.")),
            (_, Some(said)) if said.contains("does not support chat") => {
                EngineError::InvalidInput(format!("{model} doesn't answer prompts: it's an embedding model."))
            }
            (_, Some(said)) => EngineError::Command { message: format!("Ollama couldn't answer: {said}"), detail: None },
            (code, None) => EngineError::Command { message: format!("Ollama answered with HTTP {code}."), detail: None },
        });
    }
    let mut chat = Chat::default();
    let mut lines = LineReader::new(response);
    while let Some(line) = lines.next().await? {
        if let Some(text) = chat.take(&line, started.elapsed().as_millis() as u32)? {
            on_text(&text);
        }
    }
    chat.result.ok_or_else(|| EngineError::Command { message: "Ollama stopped before it finished answering.".into(), detail: None })
}

/// The `ollama pull` command's output inside a container, as lines worth logging: it draws
/// progress bars with escape codes and carriage returns even without a terminal. Each layer is
/// logged when it starts, at every quarter and when it's done.
pub(crate) struct CliPull {
    seen: std::collections::BTreeMap<String, u8>,
    said: std::collections::BTreeSet<String>,
}

impl CliPull {
    pub(crate) fn new() -> Self {
        CliPull { seen: Default::default(), said: Default::default() }
    }

    /// Lines worth logging from a chunk of output.
    pub(crate) fn lines(&mut self, chunk: &str) -> Vec<String> {
        static LAYER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"pulling ([0-9a-f]{12}):\s+(\d+)%[^0-9]*([\d.]+\s*[KMGT]?B)\s*/\s*([\d.]+\s*[KMGT]?B)").expect("pull pattern")
        });
        let text = crate::engine::parse::strip_ansi(chunk);
        let mut out = Vec::new();
        for part in text.split(['\r', '\n']) {
            let part = part.trim_matches(|c: char| c.is_whitespace() || "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".contains(c));
            if let Some(m) = LAYER.captures(part) {
                let (id, pct) = (m[1].to_string(), m[2].parse::<u8>().unwrap_or(0));
                let step = if pct >= 100 { 4 } else { pct / 25 };
                if self.seen.get(&id).is_none_or(|s| step > *s) {
                    self.seen.insert(id.clone(), step);
                    out.push(format!("pulling {id}: {pct}% of {}", m[4].trim()));
                }
            } else if matches!(part, "verifying sha256 digest" | "writing manifest" | "success") && self.said.insert(part.to_string()) {
                out.push(part.to_string());
            } else if let Some(error) = part.strip_prefix("Error: ").or_else(|| part.strip_prefix("error: ")) {
                out.push(format!("Error: {error}"));
            }
        }
        out
    }
}
