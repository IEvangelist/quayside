use std::{
    collections::VecDeque,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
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

/// How many long-lived processes are running, so exit can wait for cancelled ones to be stopped.
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// Counts a long-lived process as running until dropped.
pub struct Live(());

pub fn live() -> Live {
    LIVE.fetch_add(1, Ordering::SeqCst);
    Live(())
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Blocks until every long-lived process has stopped, or `timeout` passes.
pub fn wait_idle(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while LIVE.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs a long-lived command, delivering lines from stdout and stderr as they arrive plus a
/// periodic tick for batching. Cancelling the token kills the process.
pub async fn stream_lines<F>(exe: &Path, args: &[String], cancel: CancellationToken, on_signal: F) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    let _live = live();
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
    cli::contain(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill().await;
        return Err(EngineError::Io("Quayside couldn't read the command's output.".into()));
    };
    on_signal(Signal::Started);
    let mut out = BufReader::new(stdout).lines();
    let mut err = BufReader::new(stderr).lines();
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
    /// The error's code (`sessionStuck`, `timeout`, ...), so the UI can offer the right fix.
    pub code: Option<&'static str>,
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
                    let _ = app.emit(EVENT_CONNECTION, ConnectionChange { engine: backend.kind, generation, connected: true, reason: None, code: None });
                }
                Signal::Line { stderr: false, text } => {
                    if let Some(event) = backend.parse_event(&text, generation) {
                        crate::watch::on_engine_event(&app, &event);
                        crate::insights::record(&event);
                        let _ = app.emit(EVENT_ENGINE, event);
                    }
                }
                _ => {}
            })
            .await;
            if cancel.is_cancelled() {
                return;
            }
            let (reason, code) = match result {
                Err(e) => (e.to_string(), Some(e.code())),
                Ok(()) => ("The engine closed its event stream.".to_string(), None),
            };
            let _ = app.emit(EVENT_CONNECTION, ConnectionChange { engine: backend.kind, generation, connected: false, reason: Some(reason), code });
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
