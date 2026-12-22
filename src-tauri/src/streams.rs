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

/// The longest line delivered whole; a longer one (a progress bar redrawn with `\r` and never a
/// newline) arrives in pieces this size, so it can't grow without bound.
const MAX_LINE: usize = 1 << 20;

/// Lines from a process's output. Unlike tokio's `Lines`, bytes that aren't UTF-8 are replaced
/// instead of ending the stream (which would leave the process blocked on a full pipe). Partial
/// lines are kept here between calls, so `next_line` is safe to cancel inside `select!`.
pub struct LossyLines<R> {
    reader: R,
    line: Vec<u8>,
}

impl<R: tokio::io::AsyncBufRead + Unpin> LossyLines<R> {
    pub fn new(reader: R) -> Self {
        Self { reader, line: Vec::new() }
    }

    pub async fn next_line(&mut self) -> std::io::Result<Option<String>> {
        loop {
            let available = self.reader.fill_buf().await?;
            if available.is_empty() {
                return Ok((!self.line.is_empty()).then(|| self.take()));
            }
            let room = MAX_LINE - self.line.len();
            let newline = available[..available.len().min(room)].iter().position(|&b| b == b'\n');
            let used = newline.map_or(available.len().min(room), |i| i + 1);
            self.line.extend_from_slice(&available[..used]);
            self.reader.consume(used);
            if newline.is_some() || self.line.len() >= MAX_LINE {
                return Ok(Some(self.take()));
            }
        }
    }

    fn take(&mut self) -> String {
        let mut line = std::mem::take(&mut self.line);
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        }
        String::from_utf8_lossy(&line).into_owned()
    }
}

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
    let mut out = LossyLines::new(BufReader::new(stdout));
    let mut err = LossyLines::new(BufReader::new(stderr));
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
                        crate::mcp::events::publish(&event);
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn all(bytes: &[u8], capacity: usize) -> Vec<String> {
        let mut lines = LossyLines::new(BufReader::with_capacity(capacity, bytes));
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            out.push(line);
        }
        out
    }

    #[tokio::test]
    async fn bytes_that_arent_utf8_dont_end_the_stream() {
        assert_eq!(all(b"caf\xe9\nnext\r\nlast", 4).await, ["caf\u{fffd}", "next", "last"]);
    }

    #[tokio::test]
    async fn a_line_without_an_end_arrives_in_pieces() {
        let long = vec![b'x'; MAX_LINE + 10];
        let lines = all(&long, 8192).await;
        assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), [MAX_LINE, 10]);
    }
}
