//! Dictation for Ask Quayside (docs/ai.md): speech to text in the question field. Two
//! engines, sniffed per computer: the system's own recognizer where there is one (Windows speech
//! recognition here; on macOS the web view's, which the app checks for itself), and an on-device
//! model Quayside downloads on first use, the same kind of model the Copilot CLI and VS Code use.

mod model;
#[cfg(windows)]
mod winspeech;

use std::sync::Arc;

use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::Ai;
use crate::{
    engine::error::{EngineError, EngineResult},
    state::AppState,
};
use model::ModelStatus;

/// The most audio one dictation sends for transcription: two minutes of 16 kHz 16-bit mono.
const MAX_PCM: usize = 2 * 60 * 16_000 * 2;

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

/// What the system recognizer heard: a guess that may change, or a finished phrase.
/// Only Windows' recognizer runs in Rust; macOS uses the web view's.
#[derive(Serialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum VoiceEvent {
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
    model::remove(&ai.0.dir)?;
    Ok(status(&ai))
}

/// Transcribes the request body, 16 kHz mono 16-bit little-endian PCM, with the on-device model.
#[crate::telemetry::command]
pub async fn ai_voice_transcribe(ai: State<'_, Ai>, request: tauri::ipc::Request<'_>) -> EngineResult<String> {
    let tauri::ipc::InvokeBody::Raw(pcm) = request.body() else {
        return Err(EngineError::InvalidInput("Dictation sent no audio.".into()));
    };
    if pcm.len() > MAX_PCM {
        return Err(EngineError::InvalidInput("Dictation is limited to two minutes at a time.".into()));
    }
    model::transcribe(&ai.0.dir, pcm, &CancellationToken::new()).await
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
