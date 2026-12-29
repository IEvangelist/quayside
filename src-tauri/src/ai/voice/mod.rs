//! Dictation for Ask Quayside (docs/ai.md): speech to text in the question field. Two
//! engines, sniffed per computer: the system's own recognizer where there is one (Windows speech
//! recognition here; on macOS the web view's, which the app checks for itself), and an on-device
//! model Quayside downloads on first use, the same kind of model the Copilot CLI and VS Code use.
//! Both stream: what's said shows in the field while it's said.

mod model;
mod stream;
#[cfg(windows)]
mod winspeech;

use std::sync::Arc;

use serde::Serialize;
use tauri::{State, ipc::Channel};

use super::Ai;
use crate::{
    engine::error::{EngineError, EngineResult},
    state::AppState,
};
use model::ModelStatus;

/// The most audio one `ai_voice_feed` call carries: ten seconds of 16 kHz 16-bit mono.
const MAX_CHUNK: usize = 10 * 16_000 * 2;
/// A job id is a UUID: the first bytes of each chunk Quayside feeds the on-device model.
const ID_LEN: usize = 36;

/// The system's own speech recognizer, as far as Quayside can tell without listening.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    /// "windows" where Quayside drives one itself; none elsewhere.
    pub kind: Option<&'static str>,
    pub available: bool,
    /// Why it isn't available, or what using it means.
    pub note: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    system: SystemStatus,
    model: ModelStatus,
}

/// What a recognizer heard: a guess that may change, or a finished phrase. The on-device model
/// also says when it's taking audio (`Started`) and when it's loaded and decoding (`Ready`).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VoiceEvent {
    Started,
    Ready,
    Partial { text: String },
    Final { text: String },
}

fn system_status() -> SystemStatus {
    #[cfg(windows)]
    return winspeech::status();
    #[cfg(not(windows))]
    SystemStatus { kind: None, available: false, note: None }
}

fn status(ai: &Ai) -> VoiceStatus {
    VoiceStatus { system: system_status(), model: model::status(&ai.0.dir) }
}

#[crate::telemetry::command]
pub async fn ai_voice_status(ai: State<'_, Ai>) -> EngineResult<VoiceStatus> {
    let ai = ai.inner().clone();
    tauri::async_runtime::spawn_blocking(move || status(&ai)).await.map_err(|e| EngineError::Io(e.to_string()))
}

#[crate::telemetry::command]
pub async fn ai_voice_model_install(state: State<'_, AppState>, ai: State<'_, Ai>, job_id: String, on_output: Channel<String>) -> EngineResult<VoiceStatus> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = model::install(&ai.0.dir, &token, &mut log).await;
    state.finish_job(&job_id);
    result.map(|()| status(&ai))
}

#[crate::telemetry::command]
pub fn ai_voice_model_remove(ai: State<'_, Ai>) -> EngineResult<VoiceStatus> {
    stream::unload();
    model::remove(&ai.0.dir)?;
    Ok(status(&ai))
}

/// Dictates with the on-device model until the job is cancelled: takes audio from `ai_voice_feed`
/// and streams what it hears. The first dictation loads the model, which takes a few seconds; the
/// audio sent meanwhile waits and is decoded once it's loaded.
#[crate::telemetry::command]
pub async fn ai_voice_stream(state: State<'_, AppState>, ai: State<'_, Ai>, job_id: String, on_event: Channel<VoiceEvent>) -> EngineResult<()> {
    let dir = model::installed_dir(&ai.0.dir)?;
    if job_id.len() != ID_LEN || !job_id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(EngineError::InvalidInput("Dictation needs a UUID for its job.".into()));
    }
    // The libraries it loads into Quayside are checked, as `programs` says, before they're used.
    for libraries in ["bin", "lib"].map(|d| dir.join(d)).into_iter().filter(|d| d.is_dir()) {
        crate::programs::check_dir(&libraries).await?;
    }
    let token = state.start_job(&job_id)?;
    let audio = stream::open_session(&job_id);
    let _ = on_event.send(VoiceEvent::Started);
    let result = tauri::async_runtime::spawn_blocking(move || {
        stream::run(&dir, &audio, &token, &|event| {
            let _ = on_event.send(event);
        })
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
    .and_then(|r| r);
    stream::close_session(&job_id);
    state.finish_job(&job_id);
    result
}

/// Audio for a running `ai_voice_stream`: the job id, then 16 kHz mono 16-bit little-endian PCM.
#[crate::telemetry::command]
pub async fn ai_voice_feed(request: tauri::ipc::Request<'_>) -> EngineResult<()> {
    let tauri::ipc::InvokeBody::Raw(body) = request.body() else {
        return Err(EngineError::InvalidInput("Dictation sent no audio.".into()));
    };
    if body.len() < ID_LEN || body.len() - ID_LEN > MAX_CHUNK {
        return Err(EngineError::InvalidInput("Dictation sent audio Quayside can't use.".into()));
    }
    let (id, pcm) = body.split_at(ID_LEN);
    let id = std::str::from_utf8(id).map_err(|_| EngineError::InvalidInput("Dictation sent audio Quayside can't use.".into()))?;
    stream::feed(id, pcm);
    Ok(())
}

/// Listens with the system recognizer until the job is cancelled, streaming what it hears.
#[crate::telemetry::command]
pub async fn ai_voice_listen(state: State<'_, AppState>, job_id: String, on_event: Channel<VoiceEvent>) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let emit: Arc<dyn Fn(VoiceEvent) + Send + Sync> = Arc::new(move |event| {
        let _ = on_event.send(event);
    });
    #[cfg(windows)]
    let result = winspeech::listen(&token, emit).await;
    #[cfg(not(windows))]
    let result = {
        let _ = (token, emit);
        Err(EngineError::Unsupported("This system has no speech recognizer Quayside can use.".into()))
    };
    state.finish_job(&job_id);
    result
}
