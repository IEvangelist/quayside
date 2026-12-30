use std::{
    collections::VecDeque,
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
    stream_lines_fed(exe, args, None, cancel, on_signal).await
}

/// `stream_lines` with `input` written to the command's stdin, for content that can't go in a
/// file the command reads, such as YAML for an engine on another computer.
pub async fn stream_lines_fed<F>(exe: &Path, args: &[String], input: Option<Vec<u8>>, cancel: CancellationToken, on_signal: F) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    let _live = live();
    let started = crate::telemetry::start();
    let result = stream_lines_untimed(exe, args, None, input, cancel, on_signal).await;
    crate::engine::shared::ran(exe, args);
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

/// `stream_lines`, run in `cwd`.
pub async fn stream_lines_in<F>(exe: &Path, args: &[String], cwd: &Path, cancel: CancellationToken, on_signal: F) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    let _live = live();
    let started = crate::telemetry::start();
    let result = stream_lines_untimed(exe, args, Some(cwd), None, cancel, on_signal).await;
    crate::engine::shared::ran(exe, args);
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

async fn stream_lines_untimed<F>(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    input: Option<Vec<u8>>,
    cancel: CancellationToken,
    mut on_signal: F,
) -> EngineResult<()>
where
    F: FnMut(Signal),
{
    crate::programs::check(exe).await?;
    let mut command = cli::command(exe, args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn()?;
    cli::contain(&child);
    if let (Some(mut pipe), Some(bytes)) = (child.stdin.take(), input) {
        // Written beside the reads, so a command that prints before it has read everything can't
        // stall on a full pipe. One that exits without reading says so through its exit code.
        tokio::spawn(async move {
            let _ = pipe.write_all(&bytes).await;
        });
    }
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill().await;
        return Err(EngineError::Io("Quayside couldn't read the command's output.".into()));
    };
    on_signal(Signal::Started);
    let mut out = LossyLines::new(BufReader::new(stdout));
    let mut err = LossyLines::new(BufReader::new(stderr));
    let (mut out_done, mut err_done) = (false, false);
    let mut stderr_tail: VecDeque<String> = VecDeque::with_capacity(16);
    // Some tools, wsl.exe among them, print their errors on stdout.
    let mut stdout_tail: VecDeque<String> = VecDeque::with_capacity(16);
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    while !(out_done && err_done) {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(EngineError::Cancelled);
            }
            line = out.next_line(), if !out_done => match line {
                Ok(Some(text)) => {
                    if stdout_tail.len() == 16 {
                        stdout_tail.pop_front();
                    }
                    stdout_tail.push_back(text.clone());
                    on_signal(Signal::Line { stderr: false, text });
                }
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
    if status.success() { Ok(()) } else { Err(exit_error(exe, status.code(), &Vec::from(stderr_tail).join("\n"), &Vec::from(stdout_tail).join("\n"))) }
}

/// The error a failed command printed, or, when it printed nothing useful, which command failed
/// and how it exited. Stderr comes first; a stream's stdout is mostly progress, so only its last
/// line is taken as the reason.
pub fn exit_error(exe: &Path, code: Option<i32>, stderr: &str, stdout: &str) -> EngineError {
    let no_details = |e: &EngineError| matches!(e, EngineError::Command { message, detail: None } if message == cli::NO_DETAILS);
    let error = cli::command_error(&stderr.replace('\0', ""), "");
    if !no_details(&error) {
        return error;
    }
    let stdout = stdout.replace('\0', "");
    let lines = cli::meaningful_lines(&stdout);
    if let Some(last) = lines.last() {
        let error = cli::command_error(last, "");
        if let EngineError::Command { message, .. } = error {
            return EngineError::Command { message, detail: (lines.len() > 1).then(|| lines.join("\n")) };
        }
    }
    let name = exe.file_stem().map_or_else(|| exe.display().to_string(), |s| s.to_string_lossy().into_owned());
    let message = match code {
        Some(code) => format!("{name} exited with code {code} and printed no reason."),
        None => format!("{name} stopped before it finished and printed no reason."),
    };
    EngineError::Command { message, detail: None }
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
        let mut first = true;
        loop {
            let started = Instant::now();
            let args = backend.args_events();
            let result = stream_lines(&backend.exe, &args, cancel.clone(), |signal| match signal {
                Signal::Started => {
                    // What changed while the stream was down sent no event, so a list from then is too old.
                    if !std::mem::take(&mut first) {
                        crate::engine::shared::changed(&backend);
                    }
                    crate::engine::debug::on_connected(&app, &backend);
                    crate::timeline::following(backend.kind);
                    crate::logalerts::on_connected(&backend);
                    crate::sandbox::recorder::on_connected();
                    let _ = app.emit(EVENT_CONNECTION, ConnectionChange { engine: backend.kind, generation, connected: true, reason: None, code: None });
                }
                Signal::Line { stderr: false, text } => {
                    if let Some(event) = backend.parse_event(&text, generation) {
                        crate::engine::shared::changed(&backend);
                        crate::saver::on_engine_event(&event);
                        crate::watch::on_engine_event(&app, &event);
                        crate::cloudnet::on_engine_event(&app, &event);
                        crate::engine::debug::on_engine_event(&app, &event);
                        crate::insights::record(&event);
                        crate::energy::on_engine_event(&backend, &event);
                        crate::otel::on_engine_event(&event);
                        crate::mcp::events::publish(&event);
                        crate::timeline::on_engine_event(&backend, &event);
                        crate::logalerts::on_engine_event(&event);
                        crate::sandbox::recorder::on_engine_event(&event);
                        crate::testsessions::on_engine_event(&event);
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

    #[test]
    fn a_failed_stream_always_says_why() {
        let wsl = Path::new("wsl.exe");
        let message = |e: EngineError| match e {
            EngineError::Command { message, .. } => message,
            other => panic!("{other:?}"),
        };
        // wsl.exe prints its own errors on stdout; this one once surfaced as "without details".
        let stdout = "Installing Docker Engine…\nThere is no distribution with the supplied name.\nError code: Wsl/Service/WSL_E_DISTRO_NOT_FOUND";
        assert_eq!(message(exit_error(wsl, Some(-1), "", stdout)), "There is no distribution with the supplied name.");
        assert_eq!(
            message(exit_error(wsl, Some(1), "E: Unable to locate package docker-ce", "Reading package lists...")),
            "E: Unable to locate package docker-ce"
        );
        assert_eq!(message(exit_error(wsl, Some(5), "", "")), "wsl exited with code 5 and printed no reason.");
        assert_eq!(message(exit_error(wsl, None, "\0\n", "")), "wsl stopped before it finished and printed no reason.");
    }

    #[tokio::test]
    async fn a_line_without_an_end_arrives_in_pieces() {
        let long = vec![b'x'; MAX_LINE + 10];
        let lines = all(&long, 8192).await;
        assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), [MAX_LINE, 10]);
    }
}
