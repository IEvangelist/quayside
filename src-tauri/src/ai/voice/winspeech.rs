//! Windows speech recognition for dictation: the system's dictation recognizer, which captures the
//! default microphone itself. It uses Microsoft's online speech service, so it's only offered when
//! online speech recognition is on in Windows Settings, and the AI page says audio leaves the PC.

use std::{sync::Arc, time::Duration};

use tokio_util::sync::CancellationToken;
use windows::{
    Foundation::TypedEventHandler,
    Media::SpeechRecognition::{
        SpeechContinuousRecognitionCompletedEventArgs, SpeechContinuousRecognitionResultGeneratedEventArgs, SpeechContinuousRecognitionSession,
        SpeechRecognitionHypothesisGeneratedEventArgs, SpeechRecognitionResultStatus, SpeechRecognitionScenario, SpeechRecognitionTopicConstraint,
        SpeechRecognizer,
    },
    core::HSTRING,
};

use super::{SystemStatus, VoiceEvent};
use crate::engine::error::{EngineError, EngineResult};

/// The longest one dictation runs.
const MAX_LISTEN: Duration = Duration::from_secs(120);
/// "The speech privacy policy was not accepted": online speech recognition is off.
const PRIVACY_NOT_ACCEPTED: i32 = 0x8004_5509_u32 as i32;

/// Whether online speech recognition is on (Settings › Privacy & security › Speech).
fn online_speech_on() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = "Software\\Microsoft\\Speech_OneCore\\Settings\\OnlineSpeechPrivacy\0".encode_utf16().collect();
    let name: Vec<u16> = "HasAccepted\0".encode_utf16().collect();
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both strings are NUL-terminated and `value` is a DWORD-sized buffer whose size is passed.
    let status =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut value).cast(), &raw mut size) };
    status == 0 && value == 1
}

/// WinRT calls from Tauri's threads need the process in the multithreaded apartment.
fn enter_mta() {
    static MTA: std::sync::Once = std::sync::Once::new();
    MTA.call_once(|| {
        let mut cookie = std::ptr::null_mut();
        // SAFETY: the cookie is kept for the life of the process, as the API intends.
        unsafe { windows_sys::Win32::System::Com::CoIncrementMTAUsage(&raw mut cookie) };
    });
}

fn language() -> Option<String> {
    enter_mta();
    let language = SpeechRecognizer::SystemSpeechLanguage().ok()?;
    let tag = language.LanguageTag().ok()?.to_string();
    let supported = SpeechRecognizer::SupportedTopicLanguages().ok()?;
    supported
        .into_iter()
        .any(|l| l.LanguageTag().is_ok_and(|t| t.to_string().eq_ignore_ascii_case(&tag)))
        .then(|| language.DisplayName().map(|n| n.to_string()).unwrap_or(tag))
}

pub fn status() -> SystemStatus {
    let Some(language) = language() else {
        return SystemStatus {
            kind: Some("windows"),
            available: false,
            note: Some("Windows speech recognition doesn't support this computer's speech language.".into()),
        };
    };
    if !online_speech_on() {
        return SystemStatus {
            kind: Some("windows"),
            available: false,
            note: Some("Turn on Online speech recognition in Windows Settings › Privacy & security › Speech to use it.".into()),
        };
    }
    SystemStatus {
        kind: Some("windows"),
        available: true,
        note: Some(format!("Recognizes {language}. Windows sends the audio to Microsoft's online speech service.")),
    }
}

fn failure(status: SpeechRecognitionResultStatus) -> Option<String> {
    let text = match status {
        SpeechRecognitionResultStatus::Success
        | SpeechRecognitionResultStatus::UserCanceled
        | SpeechRecognitionResultStatus::TimeoutExceeded
        | SpeechRecognitionResultStatus::PauseLimitExceeded => {
            return None;
        }
        SpeechRecognitionResultStatus::MicrophoneUnavailable => {
            "Windows couldn't use the microphone. Check that one is connected and that desktop apps may use it in Windows Settings › Privacy & security › Microphone."
        }
        SpeechRecognitionResultStatus::NetworkFailure => "Windows speech recognition couldn't reach Microsoft's speech service.",
        SpeechRecognitionResultStatus::TopicLanguageNotSupported | SpeechRecognitionResultStatus::GrammarLanguageMismatch => {
            "Windows speech recognition doesn't support this computer's speech language."
        }
        SpeechRecognitionResultStatus::AudioQualityFailure => "Windows couldn't hear clearly enough to recognize speech.",
        _ => "Windows speech recognition stopped.",
    };
    Some(text.into())
}

fn winrt_err(e: &windows::core::Error) -> EngineError {
    if e.code().0 == PRIVACY_NOT_ACCEPTED {
        return EngineError::InvalidInput(
            "Turn on Online speech recognition in Windows Settings › Privacy & security › Speech, or choose the on-device model on the AI page.".into(),
        );
    }
    EngineError::Command { message: "Windows speech recognition didn't start.".into(), detail: Some(e.message()) }
}

/// Listens on the default microphone until `token` is cancelled, Windows ends the session, or
/// two minutes pass, streaming what it hears through `emit`.
pub async fn listen(token: &CancellationToken, emit: Arc<dyn Fn(VoiceEvent) + Send + Sync>) -> EngineResult<()> {
    enter_mta();
    let recognizer = SpeechRecognizer::new().map_err(|e| winrt_err(&e))?;
    let topic = SpeechRecognitionTopicConstraint::Create(SpeechRecognitionScenario::Dictation, &HSTRING::from("dictation")).map_err(|e| winrt_err(&e))?;
    recognizer.Constraints().and_then(|c| c.Append(&topic)).map_err(|e| winrt_err(&e))?;
    let compiled = recognizer.CompileConstraintsAsync().map_err(|e| winrt_err(&e))?.await.map_err(|e| winrt_err(&e))?;
    if let Some(message) = compiled.Status().ok().and_then(failure) {
        return Err(EngineError::InvalidInput(message));
    }

    let partial = emit.clone();
    recognizer
        .HypothesisGenerated(&TypedEventHandler::<SpeechRecognizer, SpeechRecognitionHypothesisGeneratedEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                partial(VoiceEvent::Partial { text: args.Hypothesis()?.Text()?.to_string() });
            }
            Ok(())
        }))
        .map_err(|e| winrt_err(&e))?;
    let session = recognizer.ContinuousRecognitionSession().map_err(|e| winrt_err(&e))?;
    let heard = emit.clone();
    session
        .ResultGenerated(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionResultGeneratedEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let result = args.Result()?;
                if result.Status()? == SpeechRecognitionResultStatus::Success {
                    heard(VoiceEvent::Final { text: result.Text()?.to_string() });
                }
            }
            Ok(())
        }))
        .map_err(|e| winrt_err(&e))?;
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Option<String>>();
    let done_tx = std::sync::Mutex::new(Some(done_tx));
    session
        .Completed(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionCompletedEventArgs>::new(move |_, args| {
            let reason = args.as_ref().and_then(|a| a.Status().ok()).and_then(failure);
            if let Some(tx) = done_tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(reason);
            }
            Ok(())
        }))
        .map_err(|e| winrt_err(&e))?;

    session.StartAsync().map_err(|e| winrt_err(&e))?.await.map_err(|e| winrt_err(&e))?;
    let ended = tokio::select! {
        () = token.cancelled() => None,
        () = tokio::time::sleep(MAX_LISTEN) => None,
        reason = done_rx => Some(reason.ok().flatten()),
    };
    match ended {
        // Stopping (rather than cancelling) lets Windows finish the phrase in progress.
        None => {
            if let Ok(stop) = session.StopAsync() {
                let _ = tokio::time::timeout(Duration::from_secs(5), stop).await;
            }
            Ok(())
        }
        Some(Some(reason)) => Err(EngineError::InvalidInput(reason)),
        Some(None) => Ok(()),
    }
}
