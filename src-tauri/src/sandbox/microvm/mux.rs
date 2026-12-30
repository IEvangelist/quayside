//! The host's side of the multiplexer each microVM sandbox runs (`quayside-wsl-relay mux`, whose
//! frames `quayside_wsl_relay::mux` defines): NVX's guest agent runs one workload at a time,
//! without a terminal, so each VM runs the multiplexer, and every command Quayside starts in the
//! sandbox runs beside it as a stream: an install, an agent's command, a terminal with its own
//! pseudo-terminal, or a connection to one of its ports.
//!
//! The multiplexer is the relay Quayside ships for WSL distros, a static Linux program of about
//! 600 KB. NVX's init switches into the Ubuntu image before any workload starts, so nothing in the
//! initramfs reaches one; instead, as a VM boots, a first workload writes the program from its
//! standard input into the VM's /dev/shm (`install_argv`), and the multiplexer runs from there.
//! Until 0.13.0 it was a Perl script run by Ubuntu's Perl, which held about 5 MB more of the
//! guest's memory (docs/performance.md, "microVM sandboxes").
//!
//! Quayside sends `S` (start), `T` (connect to a port in the VM, its number as two bytes), `I`
//! (input), `C` (close input), `R` (resize), `K` (signal, or close a connection) and `Q` (quit);
//! the multiplexer sends `H` (hello), `O` and `E` (output and errors), `A` (input written), `X`
//! (exit status, or a connection closed) and `F` (couldn't start or connect).

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

// The Windows host and the tests use all of these; other systems build the module without running it.
#[cfg_attr(not(windows), allow(unused_imports))]
pub use quayside_wsl_relay::mux::{Frame, HELLO, MAX_PAYLOAD, encode, status};
use quayside_wsl_relay::mux::{Reader as Frames, Start};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

/// Where the multiplexer runs from in the VM: memory, made afresh each boot, that the workloads'
/// account can write and run programs from.
pub const GUEST_PATH: &str = "/dev/shm/quayside-mux";

/// The workload that puts the multiplexer in place: its bytes arrive on standard input, and only
/// the workloads' account may read, change or run the copy. It runs Ubuntu's static busybox, whose
/// `cat` and `chmod` read about 2 MB of the image. Ubuntu's own are uutils' multicall program,
/// which keeps about 11 MB more of it in the guest's memory.
pub fn install_argv() -> Vec<String> {
    ["/usr/bin/busybox", "sh", "-c", "umask 077 && /usr/bin/busybox cat > \"$0\" && /usr/bin/busybox chmod 700 \"$0\"", GUEST_PATH].map(String::from).to_vec()
}

/// The multiplexer's command line, once it's in place.
pub fn argv() -> Vec<String> {
    vec![GUEST_PATH.into(), "mux".into()]
}

const MISSING: &str = "This build of Quayside doesn't carry quayside-wsl-relay, which runs a microVM sandbox's commands. Install Quayside again, or for a development build make it with: cargo build -p quayside-wsl-relay --profile relay --target x86_64-unknown-linux-musl";

/// The multiplexer's program, the relay this build of Quayside carries, read once a session.
pub fn program() -> EngineResult<Arc<Vec<u8>>> {
    static READ: Mutex<Option<Arc<Vec<u8>>>> = Mutex::new(None);
    if let Some(bytes) = READ.lock_safe().clone() {
        return Ok(bytes);
    }
    let path = located().ok_or_else(|| EngineError::Unsupported(MISSING.into()))?;
    let bytes = std::fs::read(&path).map_err(|e| EngineError::Io(format!("Couldn't read {}: {e}", path.display())))?;
    if !bytes.starts_with(b"\x7fELF") {
        return Err(EngineError::Io(format!("{} isn't a Linux program.", path.display())));
    }
    let bytes = Arc::new(bytes);
    *READ.lock_safe() = Some(bytes.clone());
    Ok(bytes)
}

/// Where this build keeps the relay: `QUAYSIDE_WSL_RELAY` for development, the copy installed
/// beside Quayside, where Tauri puts its resources on Windows, or a build of it in the target
/// folder of a development build or test (on Windows, with
/// `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`).
fn located() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("QUAYSIDE_WSL_RELAY").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let bundled = dir.join("wsl-relay").join("quayside-wsl-relay");
    if bundled.is_file() {
        return Some(bundled);
    }
    dir.ancestors().take(6).map(|up| up.join("x86_64-unknown-linux-musl").join("relay").join("quayside-wsl-relay")).find(|p| p.is_file())
}

/// Input to a stream, split into frames of at most `MAX_PAYLOAD`.
pub fn input(id: u32, data: &[u8]) -> Vec<u8> {
    data.chunks(MAX_PAYLOAD).flat_map(|chunk| encode(b'I', id, chunk)).collect()
}

/// A command to start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spawn {
    pub argv: Vec<String>,
    /// `NAME=value`, over the multiplexer's own environment.
    pub env: Vec<(String, String)>,
    /// Where it starts; the home folder when empty.
    pub cwd: String,
    /// On a pseudo-terminal of this many columns and rows.
    pub terminal: Option<(u16, u16)>,
    /// Keeps its input open for `I` frames; otherwise it reads nothing.
    pub stdin: bool,
}

impl Spawn {
    #[cfg(test)]
    pub fn new(argv: Vec<String>) -> Spawn {
        Spawn { argv, ..Spawn::default() }
    }

    /// The `S` frame's payload: flags, columns, rows, the folder, the arguments and the environment.
    pub fn payload(&self) -> EngineResult<Vec<u8>> {
        let too_big = || EngineError::InvalidInput("That command is too long to run in the sandbox.".into());
        if self.argv.is_empty() || self.argv.len() > u16::MAX as usize || self.env.len() > u16::MAX as usize || self.cwd.len() > u16::MAX as usize {
            return Err(too_big());
        }
        if self.argv.iter().chain(std::iter::once(&self.cwd)).any(|a| a.contains('\0'))
            || self.env.iter().any(|(k, v)| k.is_empty() || k.contains(['=', '\0']) || v.contains('\0'))
        {
            return Err(EngineError::InvalidInput("A command can't hold a NUL character, and a variable's name can't hold =.".into()));
        }
        let start = Start {
            terminal: self.terminal.map(|(c, r)| (c.clamp(10, 1000), r.clamp(2, 500))),
            stdin: self.stdin,
            cwd: self.cwd.as_bytes().to_vec(),
            argv: self.argv.iter().map(|a| a.as_bytes().to_vec()).collect(),
            env: self.env.iter().map(|(key, value)| format!("{key}={value}").into_bytes()).collect(),
        };
        let out = start.encode();
        if out.len() > MAX_PAYLOAD {
            return Err(too_big());
        }
        Ok(out)
    }
}

pub fn resize(id: u32, cols: u16, rows: u16) -> Vec<u8> {
    let mut payload = cols.clamp(10, 1000).to_be_bytes().to_vec();
    payload.extend_from_slice(&rows.clamp(2, 500).to_be_bytes());
    encode(b'R', id, &payload)
}

/// SIGTERM, or SIGKILL with `force`, to the stream's whole process group.
pub fn signal(id: u32, force: bool) -> Vec<u8> {
    encode(b'K', id, &[if force { 9 } else { 15 }])
}

/// Reads frames out of the multiplexer's output as it arrives, however it's split.
pub struct Reader(Frames);

impl Default for Reader {
    fn default() -> Reader {
        Reader(Frames::new(MAX_PAYLOAD + 1024))
    }
}

impl Reader {
    pub fn push(&mut self, bytes: &[u8]) -> EngineResult<Vec<Frame>> {
        self.0.push(bytes).map_err(|len| EngineError::Command {
            message: "The sandbox's multiplexer sent something Quayside can't read.".into(),
            detail: Some(format!("a frame of {len} bytes")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_multiplexer_is_copied_in_by_a_workload_the_guest_agent_takes() {
        let install = install_argv();
        assert!(install.len() <= 64 && install.iter().all(|a| !a.is_empty() && a.len() < 4096 && !a.contains('\0')), "{install:?}");
        assert!(install[0].starts_with('/'), "the guest agent runs a program by its full path");
        assert_eq!(install.last().map(String::as_str), Some(GUEST_PATH), "the shell's $0, where the copy goes");
        let script = &install[install.len() - 2];
        assert!(script.contains("umask 077") && script.contains("chmod 700"), "only the workloads' account can use it");
        // Ubuntu's own cat and chmod are uutils', which keeps 11 MB more of the image in memory.
        assert!(script.split("&&").skip(1).all(|step| step.trim().starts_with("/usr/bin/busybox ")), "cat and chmod are busybox's: {script}");
        assert_eq!(argv(), [GUEST_PATH, "mux"]);
    }

    #[test]
    fn a_start_frame_carries_the_command_its_folder_and_environment() {
        let spawn = Spawn {
            argv: vec!["/bin/sh".into(), "-c".into(), "echo hi".into()],
            env: vec![("ANTHROPIC_API_KEY".into(), "sk-1=2".into())],
            cwd: "/workspace".into(),
            terminal: Some((5000, 1)),
            stdin: true,
        };
        let p = spawn.payload().unwrap();
        let start = Start::decode(&p).unwrap();
        assert_eq!(start.terminal, Some((1000, 2)), "sizes are clamped");
        assert!(start.stdin);
        assert_eq!(start.argv, [&b"/bin/sh"[..], b"-c", b"echo hi"]);
        assert_eq!(start.env, [&b"ANTHROPIC_API_KEY=sk-1=2"[..]], "a value may hold =");
        assert_eq!(start.cwd, b"/workspace");
        assert_eq!(Spawn::new(vec!["ls".into()]).payload().unwrap()[0], 0, "pipes, reading nothing");
        assert!(Spawn::new(Vec::new()).payload().is_err());
        assert!(Spawn { env: vec![("A=B".into(), "c".into())], ..Spawn::new(vec!["ls".into()]) }.payload().is_err());
        assert!(Spawn::new(vec!["a\0b".into()]).payload().is_err());
        assert!(Spawn::new(vec!["x".repeat(MAX_PAYLOAD)]).payload().is_err());
    }

    #[test]
    fn frames_are_read_however_the_output_is_split() {
        let mut bytes = encode(b'H', 0, HELLO);
        bytes.extend(encode(b'O', 7, b"hello\n"));
        bytes.extend(encode(b'X', 7, &3i32.to_be_bytes()));
        let mut reader = Reader::default();
        let mut frames = Vec::new();
        for piece in bytes.chunks(5) {
            frames.extend(reader.push(piece).unwrap());
        }
        assert_eq!(frames.len(), 3);
        assert_eq!((frames[0].kind, frames[0].payload.as_slice()), (b'H', HELLO));
        assert_eq!(status(&frames[2].payload), 3);
        assert!(Reader::default().push(&[b'O', 0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff]).is_err(), "an impossible length");
        let big = vec![b'x'; MAX_PAYLOAD * 2 + 5];
        let frames = Reader::default().push(&input(3, &big)).unwrap();
        assert_eq!(frames.len(), 3, "input splits into frames the multiplexer reads");
        assert!(frames.iter().all(|f| f.kind == b'I' && f.id == 3 && f.payload.len() <= MAX_PAYLOAD));
        assert_eq!(resize(1, 5, 1), encode(b'R', 1, &[0, 10, 0, 2]), "sizes are clamped");
        assert_eq!(signal(2, true), encode(b'K', 2, &[9]));
    }
}
