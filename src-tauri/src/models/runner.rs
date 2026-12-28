//! Docker Model Runner: its own API at `/models` (the models it keeps, pulls through
//! `/models/create`, removal with DELETE) and, for Compose, the `docker model` CLI plugin, as
//! Docker Compose drives it (`status --json` for the address containers use, `ls --json`, `pull`
//! and `configure`).

use serde::Deserialize;
use serde_json::json;

use super::{LIST, Miss, Model, ModelKind, Server, get_json};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::{LayerPhase, LayerProgress, PullProgress},
    },
    http::Purpose,
};

/// One model, as `/models` and `docker model ls --json` list it.
#[derive(Deserialize, Default, Clone, Debug)]
pub(crate) struct RunnerModel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub config: Config,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub(crate) struct Config {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub quantization: Option<String>,
    #[serde(default)]
    pub parameters: Option<String>,
    #[serde(default)]
    pub architecture: Option<String>,
    /// `256.35 MiB`.
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub context_size: Option<u64>,
}

/// `256.35 MiB`, `1.88 GiB`, `850 MB` as bytes.
pub(crate) fn bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = text.split_at(split);
    let n: f64 = number.trim().parse().ok()?;
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        _ => return None,
    };
    Some((n * factor) as u64)
}

/// Embedding models by their architecture, which is all Model Runner says about them.
fn embedding(architecture: Option<&str>, name: &str) -> bool {
    architecture.is_some_and(|a| a.contains("bert")) || ["embed", "minilm"].iter().any(|w| name.to_ascii_lowercase().contains(w))
}

pub(crate) fn models(list: Vec<RunnerModel>) -> Vec<Model> {
    list.into_iter()
        .map(|m| {
            let id = m.tags.first().cloned().unwrap_or_else(|| m.id.clone());
            let c = m.config;
            Model {
                kind: if embedding(c.architecture.as_deref(), &id) { ModelKind::Embedding } else { ModelKind::Chat },
                id,
                family: c.architecture.filter(|a| !a.is_empty()),
                parameters: c.parameters.map(|p| p.replace(' ', "")).filter(|p| !p.is_empty()),
                quantization: c.quantization.filter(|q| !q.is_empty()),
                format: c.format.filter(|f| !f.is_empty()),
                size_bytes: c.size.as_deref().and_then(bytes),
                context_length: c.context_size,
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) async fn read(server: &mut Server) -> Result<(), Miss> {
    let list: Vec<RunnerModel> = get_json(LIST, &format!("{}/models", server.address)).await?;
    server.models = models(list);
    Ok(())
}

/// One line of `/models/create`'s progress.
#[derive(Deserialize, Default)]
struct ProgressLine {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    layer: Option<Layer>,
}

#[derive(Deserialize, Default)]
struct Layer {
    #[serde(default)]
    id: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    current: u64,
}

/// Applies one line of a Model Runner pull to the progress.
pub(crate) fn apply(progress: &mut PullProgress, line: &str) -> EngineResult<bool> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(false);
    }
    let Ok(p) = serde_json::from_str::<ProgressLine>(line) else {
        progress.message = Some(super::shown_long(line));
        return Ok(true);
    };
    match p.kind.as_str() {
        "error" => {
            return Err(EngineError::Command {
                message: format!("Docker Model Runner couldn't pull it: {}", super::shown_long(&p.message)),
                detail: Some(p.message),
            });
        }
        "success" => {
            for layer in &mut progress.layers {
                layer.phase = LayerPhase::Done;
                layer.current_bytes = layer.total_bytes;
            }
            progress.message = Some("Pulled".into());
        }
        _ => match p.layer.filter(|l| !l.id.is_empty()) {
            Some(l) => {
                let id = l.id.trim_start_matches("sha256:").to_string();
                let total = (l.size > 0).then_some(l.size);
                let phase = if total.is_some_and(|t| l.current >= t) { LayerPhase::Done } else { LayerPhase::Downloading };
                match progress.layers.iter_mut().find(|x| x.id == id) {
                    Some(x) => {
                        x.phase = phase;
                        x.current_bytes = Some(l.current);
                        x.total_bytes = total.or(x.total_bytes);
                    }
                    None => progress.layers.push(LayerProgress { id, phase, current_bytes: Some(l.current), total_bytes: total }),
                }
            }
            None if !p.message.is_empty() => progress.message = Some(super::shown_long(&p.message)),
            None => return Ok(false),
        },
    }
    Ok(true)
}

pub(crate) async fn pull(base: &str, model: &str, report: &mut (dyn FnMut(&PullProgress, bool) + Send)) -> EngineResult<()> {
    let client = crate::http::client(Purpose::LoopbackStream).map_err(|e| EngineError::Io(e.to_string()))?;
    let response = client
        .post(format!("{base}/models/create"))
        .json(&json!({ "from": model }))
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("Docker Model Runner"), detail: Some(e.to_string()) })?;
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let said = super::error_text(response).await;
        return Err(EngineError::Command {
            message: said
                .clone()
                .map(|s| format!("Docker Model Runner couldn't pull it: {s}"))
                .unwrap_or_else(|| format!("Docker Model Runner answered the pull with HTTP {code}.")),
            detail: said,
        });
    }
    let mut progress = PullProgress::default();
    let mut lines = super::ollama::LineReader::new(response);
    let mut succeeded = false;
    while let Some(line) = lines.next().await? {
        if apply(&mut progress, &line)? {
            succeeded |= progress.message.as_deref() == Some("Pulled");
            report(&progress, succeeded);
        }
    }
    // Older versions end without a success line; a pull that ended with every layer done worked.
    if succeeded || (!progress.layers.is_empty() && progress.layers.iter().all(|l| l.phase == LayerPhase::Done)) {
        report(&progress, true);
        Ok(())
    } else {
        Err(EngineError::Command { message: "Docker Model Runner stopped before the pull finished.".into(), detail: None })
    }
}

pub(crate) async fn remove(base: &str, model: &str) -> EngineResult<()> {
    let client = crate::http::client(LIST).map_err(|e| EngineError::Io(e.to_string()))?;
    let response = client
        .delete(format!("{base}/models/{model}"))
        .send()
        .await
        .map_err(|e| EngineError::Command { message: Miss::of(&e).sentence("Docker Model Runner"), detail: Some(e.to_string()) })?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        404 => Err(EngineError::InvalidInput(format!("Docker Model Runner doesn't have {model}."))),
        code => Err(EngineError::Command { message: format!("Docker Model Runner answered with HTTP {code}."), detail: super::error_text(response).await }),
    }
}

// ───────────── The CLI, for Compose ─────────────

/// `docker model status --json`.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub kind: Option<String>,
    /// Where containers reach it: `http://model-runner.docker.internal/v1/`.
    #[serde(default)]
    pub endpoint: String,
    /// Where this computer reaches it.
    #[serde(default)]
    pub endpoint_host: Option<String>,
}

/// The status, from the first JSON object in the output (the plugin may print notes around it).
pub fn status(output: &str) -> Option<Status> {
    let start = output.find('{')?;
    let end = output.rfind('}')?;
    serde_json::from_str(output.get(start..=end)?).ok()
}

/// The tags of every model `docker model ls --json` lists, as Compose compares them.
pub fn tags(output: &str) -> Vec<String> {
    let start = output.find('[');
    let end = output.rfind(']');
    let list: Vec<RunnerModel> = match (start, end) {
        (Some(s), Some(e)) if e > s => serde_json::from_str(&output[s..=e]).unwrap_or_default(),
        _ => Vec::new(),
    };
    list.into_iter().flat_map(|m| m.tags).map(|t| normalize(&t)).collect()
}

/// A model reference in the form Model Runner lists it under, as Docker Compose normalizes it:
/// `ai/smollm2` is `docker.io/ai/smollm2:latest`, and a Hugging Face reference is lowercased under
/// `huggingface.co`, keeping its tag's case.
pub fn normalize(model: &str) -> String {
    let model = model.trim();
    if let Some((host, path)) = model.split_once('/')
        && (host.eq_ignore_ascii_case("hf.co") || host.eq_ignore_ascii_case("huggingface.co"))
    {
        let (path, tag) = match path.rfind(':') {
            Some(i) if i > path.rfind('/').unwrap_or(0) => (&path[..i], &path[i + 1..]),
            _ => (path, ""),
        };
        return format!("huggingface.co/{}:{}", path.to_ascii_lowercase(), if tag.is_empty() { "latest" } else { tag });
    }
    let (model, digest) = match model.split_once('@') {
        Some((name, digest)) => (name, Some(digest)),
        None => (model, None),
    };
    let (name, tag) = match model.rfind(':') {
        Some(i) if i > model.rfind('/').unwrap_or(0) => (&model[..i], Some(&model[i + 1..])),
        _ => (model, None),
    };
    let first = name.split('/').next().unwrap_or_default();
    let has_registry = name.contains('/') && (first.contains('.') || first.contains(':') || first == "localhost");
    let name = if has_registry {
        name.to_string()
    } else if name.contains('/') {
        format!("docker.io/{name}")
    } else {
        format!("docker.io/library/{name}")
    };
    match (tag, digest) {
        (_, Some(digest)) => format!("{name}{}@{digest}", tag.map(|t| format!(":{t}")).unwrap_or_default()),
        (Some(tag), None) => format!("{name}:{tag}"),
        (None, None) => format!("{name}:latest"),
    }
}
