//! Runs engine commands inside a Windows pseudo-console. Engine CLIs block-buffer their output
//! when piped (a pull prints every line at exit), but stream live progress to a terminal.

use std::{
    io::{Read, Write},
    path::Path,
};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::engine::{
    cli,
    error::{EngineError, EngineResult},
};

/// Splits a terminal byte stream into logical lines. Carriage returns, line feeds and cursor
/// positioning all start a new line; every other escape sequence is dropped.
#[derive(Default)]
pub struct TerminalLines {
    current: String,
    escape: Option<String>,
}

impl TerminalLines {
    pub fn push(&mut self, chunk: &str, out: &mut Vec<String>) {
        for c in chunk.chars() {
            if let Some(seq) = self.escape.as_mut() {
                seq.push(c);
                let done = match seq.as_bytes() {
                    [b'['] | [b']'] => false,
                    [b'[', .., last] => (0x40..=0x7e).contains(last),
                    [b']', ..] => c == '\u{7}' || seq.ends_with("\u{1b}\\"),
                    _ => true,
                };
                if done {
                    let seq = self.escape.take().unwrap_or_default();
                    if seq.starts_with('[') && matches!(seq.chars().last(), Some('H' | 'f' | 'A' | 'B' | 'E' | 'F')) {
                        self.flush(out);
                    }
                }
                continue;
            }
            match c {
                '\u{1b}' => self.escape = Some(String::new()),
                '\r' | '\n' => self.flush(out),
                c if c.is_control() => {}
                c => self.current.push(c),
            }
        }
    }

    pub fn finish(&mut self, out: &mut Vec<String>) {
        self.flush(out);
    }

    fn flush(&mut self, out: &mut Vec<String>) {
        let line = self.current.trim_end();
        if !line.trim().is_empty() {
            out.push(line.to_string());
        }
        self.current.clear();
    }
}

const DSR_REQUEST: &[u8] = b"\x1b[6n";
const DSR_REPLY: &[u8] = b"\x1b[1;1R";
/// ConPTY also asks for the terminal's attributes (DA1) as it starts, and holds every byte of output
/// for about three seconds unless something answers, as xterm.js does in the Terminal tab.
const DA1_REQUEST: &[u8] = b"\x1b[c";
const DA1_REPLY: &[u8] = b"\x1b[?1;2c";

/// Runs a command in a pseudo-console, delivering logical lines as they render.
pub async fn stream_pty<F>(exe: &Path, args: &[String], cancel: CancellationToken, on_line: F) -> EngineResult<()>
where
    F: FnMut(String),
{
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let result = async {
        crate::programs::check(exe).await?;
        stream_pty_untimed(exe, args, cancel, on_line).await
    }
    .await;
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

async fn stream_pty_untimed<F>(exe: &Path, args: &[String], cancel: CancellationToken, mut on_line: F) -> EngineResult<()>
where
    F: FnMut(String),
{
    let pty = native_pty_system().openpty(PtySize { rows: 50, cols: 240, pixel_width: 0, pixel_height: 0 }).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut command = CommandBuilder::new(exe);
    command.args(args);
    // In a Flatpak the program runs on the host (crate::flatpak), and it can only take this terminal
    // as its own, which carries Ctrl+C and size changes to it, if nothing in the sandbox has.
    command.set_controlling_tty(!crate::flatpak::active());
    let mut child = pty.slave.spawn_command(command).map_err(|e| EngineError::Io(e.to_string()))?;
    drop(pty.slave);
    let mut killer = child.clone_killer();
    let mut reader = pty.master.try_clone_reader().map_err(|e| EngineError::Io(e.to_string()))?;
    let mut writer = pty.master.take_writer().map_err(|e| EngineError::Io(e.to_string()))?;

    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let read_thread = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut lines = TerminalLines::default();
        let mut batch = Vec::new();
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            // ConPTY asks for the cursor position before it renders anything and waits for a reply.
            if buf[..n].windows(DSR_REQUEST.len()).any(|w| w == DSR_REQUEST) {
                let _ = writer.write_all(DSR_REPLY);
            }
            if buf[..n].windows(DA1_REQUEST.len()).any(|w| w == DA1_REQUEST) {
                let _ = writer.write_all(DA1_REPLY);
            }
            lines.push(&String::from_utf8_lossy(&buf[..n]), &mut batch);
            for line in batch.drain(..) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        }
        lines.finish(&mut batch);
        for line in batch {
            let _ = tx.send(line);
        }
    });
    let mut wait = tokio::task::spawn_blocking(move || child.wait());
    // ConPTY only reports end-of-file once the pseudo-console is closed, so close it as soon as the
    // process exits and then drain whatever output is still in flight.
    let mut master = Some(pty.master);
    let mut status = None;

    let mut tail: Vec<String> = Vec::new();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = killer.kill();
                drop(master.take());
                return Err(EngineError::Cancelled);
            }
            exited = &mut wait, if status.is_none() => {
                status = Some(exited.map_err(|e| EngineError::Io(e.to_string()))??);
                drop(master.take());
            }
            line = rx.recv() => match line {
                Some(line) => {
                    if tail.len() == 16 {
                        tail.remove(0);
                    }
                    tail.push(line.clone());
                    on_line(line);
                }
                None => break,
            },
        }
    }
    let status = match status {
        Some(status) => status,
        None => wait.await.map_err(|e| EngineError::Io(e.to_string()))??,
    };
    drop(master);
    let _ = tokio::task::spawn_blocking(move || read_thread.join()).await;
    if status.success() { Ok(()) } else { Err(cli::command_error(&tail.join("\n"), "")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_conpty_redraws_into_lines() {
        // Captured from `wslc pull node:24-alpine` under ConPTY.
        let chunks = [
            "\u{1b}[6n\u{1b}[?9001h\u{1b}[m\u{1b}]0;C:\\Program Files\\WSL\\wslc.EXE\u{7}\u{1b}[?25h",
            "24-alpine: Pulling from library/node\u{1b}[163X\r\n",
            "\u{1b}[?25l\u{1b}[4;1Hb2c0fd336fa5: Downloading [>   ] 15.79kB/1.262MB\u{1b}[125X\r\n83945018ef1d: Download comp",
            "lete\u{1b}[168X\u{1b}[6;1H\u{1b}[?25h",
        ];
        let mut lines = TerminalLines::default();
        let mut out = Vec::new();
        for chunk in chunks {
            lines.push(chunk, &mut out);
        }
        lines.finish(&mut out);
        assert_eq!(out, vec!["24-alpine: Pulling from library/node", "b2c0fd336fa5: Downloading [>   ] 15.79kB/1.262MB", "83945018ef1d: Download complete",]);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn conpty_output_isnt_held_back() {
        let cmd = std::env::var_os("ComSpec").map(std::path::PathBuf::from).unwrap_or_else(|| "cmd.exe".into());
        // Unanswered, ConPTY's request for the terminal's attributes holds all output for about 3 s, every
        // time. A busy PC slows a run too, but rarely three in a row, so the quickest of three is held to 2.5 s.
        let mut times = Vec::new();
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let mut lines = Vec::new();
            stream_pty(&cmd, &["/c".into(), "echo quayside".into()], CancellationToken::new(), |l| lines.push(l)).await.unwrap();
            times.push(started.elapsed());
            assert!(lines.iter().any(|l| l.contains("quayside")), "{lines:?}");
            if times[times.len() - 1] < std::time::Duration::from_millis(2500) {
                return;
            }
        }
        panic!("cmd /c echo took {times:?}");
    }

    crate::live::on_every_engine!(pty_command_completes_when_the_process_exits);

    async fn pty_command_completes_when_the_process_exits(backend: crate::engine::Backend) {
        let mut lines = Vec::new();
        let args = backend.argv(vec!["version".to_string()]);
        let result = tokio::time::timeout(std::time::Duration::from_secs(60), stream_pty(&backend.exe, &args, CancellationToken::new(), |l| lines.push(l)))
            .await
            .expect("stream_pty must finish once the process exits");
        assert!(result.is_ok(), "{result:?}");
        assert!(lines.iter().any(|l| l.chars().any(|c| c.is_ascii_digit()) && l.contains('.')), "a version number: {lines:?}");
    }
}
