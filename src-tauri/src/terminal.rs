//! Interactive container terminals: `exec -it` (or `kubectl exec -it` into a pod) inside a
//! pseudo-console, with input, resize and output streamed to the UI.

use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, ipc::Channel};

use crate::{
    engine::{
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

/// Prefer bash, fall back to sh; images without either report that clearly.
pub(crate) const SHELL_PICKER: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

struct Session {
    /// Tells this session apart from a later one that reused its id.
    serial: u64,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Default)]
pub struct Terminals(Mutex<HashMap<String, Session>>);

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

impl Terminals {
    /// Ends every session's process. Used on exit, so no shell outlives Quayside.
    pub fn kill_all(&self) {
        for (_, mut session) in self.0.lock_safe().drain() {
            let _ = session.killer.kill();
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalEvent {
    Data { data: String },
    Exit { code: Option<u32> },
}

/// Decodes UTF-8 across chunk boundaries so multi-byte characters are never split.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        match std::str::from_utf8(&self.pending) {
            Ok(text) => {
                let text = text.to_string();
                self.pending.clear();
                text
            }
            Err(e) if e.error_len().is_none() => {
                let valid = e.valid_up_to();
                let text = String::from_utf8_lossy(&self.pending[..valid]).into_owned();
                self.pending.drain(..valid);
                text
            }
            Err(_) => {
                let text = String::from_utf8_lossy(&self.pending).into_owned();
                self.pending.clear();
                text
            }
        }
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.clamp(2, 500), cols: cols.clamp(10, 1000), pixel_width: 0, pixel_height: 0 }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn terminal_open(
    app: AppHandle,
    state: State<'_, AppState>,
    terminals: State<'_, Terminals>,
    engine: EngineKind,
    id: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let id = operand(&id, "container")?;
    let args = backend.argv(vec!["exec".into(), "-it".into(), id, "sh".into(), "-c".into(), SHELL_PICKER.into()]);
    open_session(app, &terminals, &backend.exe, &args, session_id, cols, rows, on_event, || {})
}

/// Runs `exe` in a new pseudo-console registered as `session_id`, so `terminal_write`, `_resize`
/// and `_close` reach it. `on_exit` runs once the process has ended.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_session(
    app: AppHandle,
    terminals: &Terminals,
    exe: &Path,
    args: &[String],
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
    on_exit: impl FnOnce() + Send + 'static,
) -> EngineResult<()> {
    let pty = native_pty_system().openpty(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut command = CommandBuilder::new(exe);
    command.args(args);
    let mut child = pty.slave.spawn_command(command).map_err(|e| EngineError::Io(e.to_string()))?;
    drop(pty.slave);
    let killer = child.clone_killer();
    let mut reader_killer = child.clone_killer();
    let (mut reader, writer) = match (pty.master.try_clone_reader(), pty.master.take_writer()) {
        (Ok(reader), Ok(writer)) => (reader, writer),
        (Err(e), _) | (_, Err(e)) => {
            let _ = child.kill();
            return Err(EngineError::Io(e.to_string()));
        }
    };

    let output = on_event.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut decoder = Utf8Stream::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = decoder.push(&buf[..n]);
                    if !data.is_empty() && output.send(TerminalEvent::Data { data }).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                // A closed pseudo-console reads as a broken pipe on Windows: that's the normal end.
                Err(e) if e.kind() == ErrorKind::BrokenPipe => break,
                Err(e) => {
                    let _ = output.send(TerminalEvent::Data { data: format!("\r\n\x1b[31mQuayside lost this terminal's output: {e}\x1b[0m\r\n") });
                    // Without output the session is unusable; ending it reports the exit as usual.
                    let _ = reader_killer.kill();
                    break;
                }
            }
        }
    });

    let serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
    let replaced = terminals.0.lock_safe().insert(session_id.clone(), Session { serial, writer, master: pty.master, killer });
    if let Some(mut previous) = replaced {
        let _ = previous.killer.kill();
    }

    std::thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        // Dropping the session closes the pseudo-console, which lets the reader thread finish.
        let terminals = app.state::<Terminals>();
        let mut sessions = terminals.0.lock_safe();
        if sessions.get(&session_id).is_some_and(|s| s.serial == serial) {
            sessions.remove(&session_id);
        }
        drop(sessions);
        on_exit();
        let _ = on_event.send(TerminalEvent::Exit { code });
    });
    Ok(())
}

#[tauri::command]
pub fn terminal_write(terminals: State<'_, Terminals>, session_id: String, data: String) -> EngineResult<()> {
    let mut sessions = terminals.0.lock_safe();
    let session = sessions.get_mut(&session_id).ok_or_else(|| EngineError::InvalidInput("That terminal has closed.".into()))?;
    session.writer.write_all(data.as_bytes())?;
    session.writer.flush()?;
    Ok(())
}

#[tauri::command]
pub fn terminal_resize(terminals: State<'_, Terminals>, session_id: String, cols: u16, rows: u16) -> EngineResult<()> {
    if let Some(session) = terminals.0.lock_safe().get(&session_id) {
        session.master.resize(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
pub fn terminal_close(terminals: State<'_, Terminals>, session_id: String) {
    if let Some(mut session) = terminals.0.lock_safe().remove(&session_id) {
        let _ = session.killer.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_stream_never_splits_characters() {
        let mut s = Utf8Stream::default();
        let bytes = "héllo ✓".as_bytes();
        let split = bytes.iter().position(|&b| b == 0xE2).unwrap() + 1;
        let first = s.push(&bytes[..split]);
        let second = s.push(&bytes[split..]);
        assert_eq!(format!("{first}{second}"), "héllo ✓");
        assert!(!first.contains('\u{FFFD}'));
    }
}
