//! The host's side of the multiplexer (`mux.pl`): NVX's guest agent runs one workload at a time,
//! without a terminal, so each microVM sandbox runs this one, and every command Quayside starts in
//! the sandbox runs beside it as a stream: an install, an agent's command, a terminal with its own
//! pseudo-terminal, or a connection to one of its ports.
//!
//! A frame is a type byte, a stream id and a length, all big-endian, then the payload. Quayside
//! sends `S` (start), `T` (connect to a port in the VM, its number as two bytes), `I` (input), `C`
//! (close input), `R` (resize), `K` (signal, or close a connection) and `Q` (quit); the multiplexer
//! sends `H` (hello), `O` and `E` (output and errors), `A` (input written), `X` (exit status, or a
//! connection closed) and `F` (couldn't start or connect).

use crate::engine::error::{EngineError, EngineResult};

/// The script, as perl takes it: in `-e` arguments of at most this many bytes, as the guest agent
/// takes at most 4 KiB per argument.
const SCRIPT: &str = include_str!("mux.pl");
const MAX_ARG: usize = 3_900;
/// The most a frame carries, both ways.
pub const MAX_PAYLOAD: usize = 64 << 10;
/// What the multiplexer says first.
pub const HELLO: &[u8] = b"quayside-mux 1";

/// The multiplexer's command line: `perl -e …` with the script split at line ends.
pub fn argv() -> Vec<String> {
    let script = SCRIPT.replace('\r', "");
    let mut argv = vec!["/usr/bin/perl".to_string()];
    let mut chunk = String::new();
    for line in script.lines() {
        if !chunk.is_empty() && chunk.len() + line.len() + 1 > MAX_ARG {
            argv.extend(["-e".into(), std::mem::take(&mut chunk)]);
        }
        chunk.push_str(line);
        chunk.push('\n');
    }
    if !chunk.is_empty() {
        argv.extend(["-e".into(), chunk]);
    }
    argv
}

/// One frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub payload: Vec<u8>,
}

pub fn encode(kind: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + payload.len());
    out.push(kind);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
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
        let (cols, rows) = self.terminal.map(|(c, r)| (c.clamp(10, 1000), r.clamp(2, 500))).unwrap_or((80, 24));
        let mut out = vec![u8::from(self.terminal.is_some()) | (u8::from(self.stdin) << 1)];
        out.extend_from_slice(&cols.to_be_bytes());
        out.extend_from_slice(&rows.to_be_bytes());
        out.extend_from_slice(&(self.cwd.len() as u16).to_be_bytes());
        out.extend_from_slice(self.cwd.as_bytes());
        out.extend_from_slice(&(self.argv.len() as u16).to_be_bytes());
        for arg in &self.argv {
            out.extend_from_slice(&(arg.len() as u32).to_be_bytes());
            out.extend_from_slice(arg.as_bytes());
        }
        out.extend_from_slice(&(self.env.len() as u16).to_be_bytes());
        for (key, value) in &self.env {
            let pair = format!("{key}={value}");
            out.extend_from_slice(&(pair.len() as u32).to_be_bytes());
            out.extend_from_slice(pair.as_bytes());
        }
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
#[derive(Default)]
pub struct Reader {
    pending: Vec<u8>,
}

impl Reader {
    pub fn push(&mut self, bytes: &[u8]) -> EngineResult<Vec<Frame>> {
        self.pending.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut at = 0;
        while self.pending.len() - at >= 9 {
            let head = &self.pending[at..at + 9];
            let len = u32::from_be_bytes([head[5], head[6], head[7], head[8]]) as usize;
            if len > MAX_PAYLOAD + 1024 {
                return Err(EngineError::Command {
                    message: "The sandbox's multiplexer sent something Quayside can't read.".into(),
                    detail: Some(format!("a frame of {len} bytes")),
                });
            }
            if self.pending.len() - at < 9 + len {
                break;
            }
            let id = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
            frames.push(Frame { kind: head[0], id, payload: self.pending[at + 9..at + 9 + len].to_vec() });
            at += 9 + len;
        }
        self.pending.drain(..at);
        Ok(frames)
    }
}

/// The exit status an `X` frame carries.
pub fn status(payload: &[u8]) -> i32 {
    payload.get(..4).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_goes_in_arguments_the_guest_agent_takes() {
        let argv = argv();
        assert_eq!(argv[0], "/usr/bin/perl");
        assert!(argv.len() <= 64, "the guest agent takes at most 64 arguments: {}", argv.len());
        assert!(argv.iter().all(|a| a.len() < 4096 && !a.contains('\0') && !a.contains('\r')));
        let script: String = argv.iter().skip(1).filter(|a| *a != "-e").cloned().collect();
        assert_eq!(script, SCRIPT.replace('\r', ""), "the pieces join back into the script");
        assert!(argv.iter().skip(1).step_by(2).all(|a| a == "-e"));
    }

    #[test]
    fn a_start_frame_carries_the_command_its_folder_and_environment() {
        let spawn = Spawn {
            argv: vec!["/bin/sh".into(), "-c".into(), "echo hi".into()],
            env: vec![("ANTHROPIC_API_KEY".into(), "sk-1=2".into())],
            cwd: "/workspace".into(),
            terminal: Some((120, 30)),
            stdin: true,
        };
        let p = spawn.payload().unwrap();
        assert_eq!(p[0], 0b11, "a terminal, with input");
        assert_eq!(&p[1..5], &[0, 120, 0, 30]);
        assert_eq!(&p[5..7], &[0, 10]);
        assert_eq!(&p[7..17], b"/workspace");
        assert_eq!(&p[17..19], &[0, 3]);
        assert_eq!(&p[19..23], &[0, 0, 0, 7]);
        assert_eq!(&p[23..30], b"/bin/sh");
        assert!(p.ends_with(b"ANTHROPIC_API_KEY=sk-1=2"), "a value may hold =");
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
        assert_eq!((frames[1].kind, frames[1].id, frames[1].payload.as_slice()), (b'O', 7, &b"hello\n"[..]));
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
