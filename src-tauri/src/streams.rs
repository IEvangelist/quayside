use std::{
    collections::VecDeque,
    path::Path,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use crate::engine::{
    Backend, cli,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

pub const EVENT_ENGINE: &str = "engine://event";
pub const EVENT_CONNECTION: &str = "engine://connection";

pub enum Signal {
    Started,
    Line { stderr: bool, text: String },
    Tick,
}

const TICK: Duration = Duration::from_millis(120);

/// Runs a long-lived command, delivering lines from stdout and stderr as they arrive plus a
/// periodic tick for batching. Cancelling the token kills the process.
pub async fn stream_lines<F>(exe: &Path, args: &[String], cancel: CancellationToken, on_signal: F) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    let started = crate::telemetry::start();
    let result = stream_lines_untimed(exe, args, cancel, on_signal).await;
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

async fn stream_lines_untimed<F>(exe: &Path, args: &[String], cancel: CancellationToken, mut on_signal: F) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    let mut child = cli::command(exe, args).spawn()?;
    on_signal(Signal::Started);
    let mut out = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
    let mut err = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
    let (mut out_done, mut err_done) = (false, false);
    let mut stderr_tail: VecDeque<String> = VecDeque::with_capacity(16);
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    while !(out_done && err_done) {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(EngineError::Cancelled);
            }
            line = out.next_line(), if !out_done => match line {
                Ok(Some(text)) => on_signal(Signal::Line { stderr: false, text }),
                _ => out_done = true,
            },
            line = err.next_line(), if !err_done => match line {
                Ok(Some(text)) => {
                    if stderr_tail.len() == 16 {
                        stderr_tail.pop_front();
                    }
                    stderr_tail.push_back(text.clone());
                    on_signal(Signal::Line { stderr: true, text });
                }
                _ => err_done = true,
            },
            _ = ticker.tick() => on_signal(Signal::Tick),
        }
    }
    on_signal(Signal::Tick);

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            return Err(EngineError::Cancelled);
        }
        status = child.wait() => status?,
    };
    if status.success() { Ok(()) } else { Err(cli::command_error(&Vec::from(stderr_tail).join("\n"), "")) }
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionChange {
    pub engine: EngineKind,
    pub generation: u64,
    pub connected: bool,
    pub reason: Option<String>,
}

/// Follows the engine's event stream for one generation, reconnecting with capped backoff.
pub fn watch_events(app: AppHandle, backend: Backend, generation: u64, cancel: CancellationToken) {
    tauri::async_runtime::spawn(async move {
        let mut backoff = 1u64;
        loop {
            let started = Instant::now();
            let args = backend.args_events();
            let result = stream_lines(&backend.exe, &args, cancel.clone(), |signal| match signal {
                Signal::Started => {
                    let _ = app.emit(EVENT_CONNECTION, ConnectionChange { engine: backend.kind, generation, connected: true, reason: None });
                }
                Signal::Line { stderr: false, text } => {
                    if let Some(event) = backend.parse_event(&text, generation) {
                        let _ = app.emit(EVENT_ENGINE, event);
                    }
                }
                _ => {}
            })
            .await;
            if cancel.is_cancelled() {
                return;
            }
            let reason = match result {
                Err(e) => e.to_string(),
                Ok(()) => "The engine closed its event stream.".to_string(),
            };
            let _ = app.emit(EVENT_CONNECTION, ConnectionChange { engine: backend.kind, generation, connected: false, reason: Some(reason) });
            if started.elapsed() > Duration::from_secs(30) {
                backoff = 1;
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_secs(backoff)) => {}
            }
            backoff = (backoff * 2).min(30);
        }
    });
}
