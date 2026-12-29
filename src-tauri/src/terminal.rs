//! Interactive container terminals: `exec -it` (or `kubectl exec -it` into a pod) inside a
//! pseudo-console, with input, resize and output streamed to the UI.

use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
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

/// The same in a Windows container, for `cmd /S /C`: PowerShell 7, then Windows PowerShell, then
/// cmd itself (Nano Server has only cmd). `& exit` ends the picker however the shell exits.
pub(crate) const WINDOWS_SHELL_PICKER: &str =
    "(where /q pwsh.exe) && (pwsh.exe -NoLogo & exit) || (where /q powershell.exe) && (powershell.exe -NoLogo & exit) || cmd.exe";

/// What `exec -it` runs for a terminal on an engine.
pub(crate) fn shell_args(kind: EngineKind) -> Vec<String> {
    if kind == EngineKind::WindowsContainers {
        vec!["cmd.exe".into(), "/S".into(), "/C".into(), WINDOWS_SHELL_PICKER.into()]
    } else {
        vec!["sh".into(), "-c".into(), SHELL_PICKER.into()]
    }
}

struct Session {
    /// Tells this session apart from a later one that reused its id.
    serial: u64,
    /// Feeds the session's writer thread, so a pseudo-console that stops reading input never
    /// blocks the caller, the other sessions or closing this one.
    input: SyncSender<Vec<u8>>,
    control: Box<dyn Control>,
}

/// How a session is resized and ended: a pseudo-console on this computer, or a terminal a
/// microVM sandbox runs for Quayside (`sandbox::microvm`).
pub(crate) trait Control: Send {
    fn resize(&self, cols: u16, rows: u16) -> EngineResult<()>;
    fn kill(&mut self);
}

/// A pseudo-console and the process on it. Dropping it closes the pseudo-console.
struct Pty {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

impl Control for Pty {
    fn resize(&self, cols: u16, rows: u16) -> EngineResult<()> {
        self.master.resize(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))
    }

    fn kill(&mut self) {
        let _ = self.killer.kill();
    }
}

#[derive(Default)]
pub struct Terminals(Mutex<HashMap<String, Session>>);

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

impl Terminals {
    /// Ends every session's process. Used on exit, so no shell outlives Quayside.
    pub fn kill_all(&self) {
        let sessions: Vec<Session> = self.0.lock_safe().drain().map(|(_, s)| s).collect();
        for mut session in sessions {
            session.control.kill();
        }
    }

    /// Ends the session registered as `session_id` if it's still the one numbered `serial`.
    fn end(&self, session_id: &str, serial: u64) {
        let mut sessions = self.0.lock_safe();
        let session = if sessions.get(session_id).is_some_and(|s| s.serial == serial) { sessions.remove(session_id) } else { None };
        drop(sessions);
        if let Some(mut session) = session {
            session.control.kill();
        }
    }

    /// Registers a session whose output someone else reads, ending any it replaces. Returns its serial.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn register(&self, session_id: String, input: SyncSender<Vec<u8>>, control: Box<dyn Control>) -> u64 {
        let serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
        let replaced = self.0.lock_safe().insert(session_id, Session { serial, input, control });
        if let Some(mut previous) = replaced {
            previous.control.kill();
        }
        serial
    }

    /// Forgets a session that has ended on its own, if it's still the one numbered `serial`.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn forget(&self, session_id: &str, serial: u64) {
        let mut sessions = self.0.lock_safe();
        let ended = if sessions.get(session_id).is_some_and(|s| s.serial == serial) { sessions.remove(session_id) } else { None };
        drop(sessions);
        drop(ended);
    }
}

/// Inputs queued for a session before it counts as not accepting input.
const INPUT_QUEUE: usize = 256;

/// A terminal session's output. `Status` says what the session is doing before its shell starts,
/// such as pulling a debug toolbox.
#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalEvent {
    Data { data: String },
    Exit { code: Option<u32> },
    Status { text: String },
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

#[crate::telemetry::command]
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
    let mut args = vec!["exec".to_string(), "-it".into(), id];
    args.extend(shell_args(backend.kind));
    let args = backend.argv(args);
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
    open_session_with(app, terminals, exe, args, &[], session_id, cols, rows, on_event, on_exit)
}

/// `open_session`, with `env` set on that one process: values that mustn't be on its command line.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_session_with(
    app: AppHandle,
    terminals: &Terminals,
    exe: &Path,
    args: &[String],
    env: &[(String, String)],
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
    on_exit: impl FnOnce() + Send + 'static,
) -> EngineResult<()> {
    crate::programs::check_blocking(exe)?;
    let pty = native_pty_system().openpty(size(cols, rows)).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut command = CommandBuilder::new(exe);
    command.args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    // Docker Desktop's CLI prints "What's next" suggestions after a command fails; in a terminal
    // they'd read as the shell's own output.
    command.env("DOCKER_CLI_HINTS", "false");
    // In a Flatpak the program runs on the host (crate::flatpak), and it can only take this terminal
    // as its own, which carries Ctrl+C and size changes to it, if nothing in the sandbox has.
    command.set_controlling_tty(!crate::flatpak::active());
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

    let serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
    let (input, queued) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    std::thread::spawn(move || {
        let mut writer = writer;
        for bytes in queued {
            if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                break;
            }
        }
    });

    let output = on_event.clone();
    let (reader_app, reader_session) = (app.clone(), session_id.clone());
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut decoder = Utf8Stream::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = decoder.push(&buf[..n]);
                    if !data.is_empty() && output.send(TerminalEvent::Data { data }).is_err() {
                        // The page that opened this terminal is gone: nobody will close it, and
                        // unread output would leave the process stuck on a full pseudo-console.
                        let _ = reader_killer.kill();
                        reader_app.state::<Terminals>().end(&reader_session, serial);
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

    let replaced = terminals.0.lock_safe().insert(session_id.clone(), Session { serial, input, control: Box::new(Pty { master: pty.master, killer }) });
    if let Some(mut previous) = replaced {
        previous.control.kill();
    }

    std::thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        // Dropping the session closes the pseudo-console, which lets the reader thread finish.
        let terminals = app.state::<Terminals>();
        let mut sessions = terminals.0.lock_safe();
        let ended = if sessions.get(&session_id).is_some_and(|s| s.serial == serial) { sessions.remove(&session_id) } else { None };
        drop(sessions);
        drop(ended);
        on_exit();
        let _ = on_event.send(TerminalEvent::Exit { code });
    });
    Ok(())
}

#[crate::telemetry::command(main_thread)]
pub fn terminal_write(terminals: State<'_, Terminals>, session_id: String, data: String) -> EngineResult<()> {
    let closed = || EngineError::InvalidInput("That terminal has closed.".into());
    let input = terminals.0.lock_safe().get(&session_id).map(|s| s.input.clone()).ok_or_else(closed)?;
    match input.try_send(data.into_bytes()) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => Err(EngineError::Io("This terminal isn't accepting input right now.".into())),
        Err(TrySendError::Disconnected(_)) => Err(closed()),
    }
}

#[crate::telemetry::command(main_thread)]
pub fn terminal_resize(terminals: State<'_, Terminals>, session_id: String, cols: u16, rows: u16) -> EngineResult<()> {
    if let Some(session) = terminals.0.lock_safe().get(&session_id) {
        session.control.resize(cols, rows)?;
    }
    Ok(())
}

#[crate::telemetry::command(main_thread)]
pub fn terminal_close(terminals: State<'_, Terminals>, session_id: String) {
    let session = terminals.0.lock_safe().remove(&session_id);
    if let Some(mut session) = session {
        session.control.kill();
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
