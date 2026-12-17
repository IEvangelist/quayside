//! Interactive container terminals: `exec -it` inside a pseudo-console, with input, resize and
//! output streamed to the UI.

use std::{
    collections::HashMap,
    io::{Read, Write},
    sync::Mutex,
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
    state::AppState,
};

/// Prefer bash, fall back to sh; images without either report that clearly.
const SHELL_PICKER: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

struct Session {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Default)]
pub struct Terminals(Mutex<HashMap<String, Session>>);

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

    let pty = native_pty_system().openpty(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut command = CommandBuilder::new(&backend.exe);
    command.args(&args);
    let mut child = pty.slave.spawn_command(command).map_err(|e| EngineError::Io(e.to_string()))?;
    drop(pty.slave);
    let killer = child.clone_killer();
    let mut reader = pty.master.try_clone_reader().map_err(|e| EngineError::Io(e.to_string()))?;
    let writer = pty.master.take_writer().map_err(|e| EngineError::Io(e.to_string()))?;

    let output = on_event.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut decoder = Utf8Stream::default();
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let data = decoder.push(&buf[..n]);
            if !data.is_empty() && output.send(TerminalEvent::Data { data }).is_err() {
                break;
            }
        }
    });

    terminals.0.lock().unwrap().insert(session_id.clone(), Session { writer, master: pty.master, killer });

    std::thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        // Dropping the session closes the pseudo-console, which lets the reader thread finish.
        app.state::<Terminals>().0.lock().unwrap().remove(&session_id);
        let _ = on_event.send(TerminalEvent::Exit { code });
    });
    Ok(())
}

#[tauri::command]
pub fn terminal_write(terminals: State<'_, Terminals>, session_id: String, data: String) -> EngineResult<()> {
    let mut sessions = terminals.0.lock().unwrap();
    let session = sessions.get_mut(&session_id).ok_or_else(|| EngineError::InvalidInput("That terminal has closed.".into()))?;
    session.writer.write_all(data.as_bytes())?;
    session.writer.flush()?;
    Ok(())
}

#[tauri::command]
pub fn terminal_resize(terminals: State<'_, Terminals>, session_id: String, cols: u16, rows: u16) -> EngineResult<()> {
    if let Some(session) = terminals.0.lock().unwrap().get(&session_id) {
        session.master.resize(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
pub fn terminal_close(terminals: State<'_, Terminals>, session_id: String) {
    if let Some(mut session) = terminals.0.lock().unwrap().remove(&session_id) {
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
