//! The multiplexer a microVM sandbox runs (`quayside-wsl-relay mux`). NVX's guest agent runs one
//! workload at a time, without a terminal, so each microVM runs this one, and every command
//! Quayside starts in the sandbox runs beside it as a stream: an install, an agent's command, a
//! terminal with its own pseudo-terminal, or a connection to one of its ports. Quayside copies the
//! relay's binary into the VM when it boots, so the guest needs nothing of its own to run it.
//!
//! A frame is a type byte, a stream id and a length, all big-endian, then the payload. Quayside
//! sends `S` (start), `T` (connect to a port in the VM, its number as two bytes), `I` (input), `C`
//! (close input), `R` (resize), `K` (signal, or close a connection) and `Q` (quit); the multiplexer
//! sends `H` (hello), `O` and `E` (output and errors), `A` (input written), `X` (exit status, or a
//! connection closed) and `F` (couldn't start or connect). This module is the format both sides
//! share; `guest` is the multiplexer itself.

#[cfg(target_os = "linux")]
pub mod guest;

/// What the multiplexer says first.
pub const HELLO: &[u8] = b"quayside-mux 1";
/// The most a frame carries, both ways.
pub const MAX_PAYLOAD: usize = 64 << 10;
/// A frame's header: its type, its stream and its payload's length.
pub const HEADER: usize = 9;

/// One frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub payload: Vec<u8>,
}

pub fn encode(kind: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    push(&mut out, kind, id, payload);
    out
}

/// Adds a frame to `out`.
pub fn push(out: &mut Vec<u8>, kind: u8, id: u32, payload: &[u8]) {
    out.push(kind);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
}

/// Reads frames out of a stream of bytes as it arrives, however it's split.
pub struct Reader {
    pending: Vec<u8>,
    limit: usize,
}

impl Reader {
    /// A reader that refuses a frame whose payload is longer than `limit`.
    pub fn new(limit: usize) -> Reader {
        Reader { pending: Vec::new(), limit }
    }

    /// The frames these bytes complete, or the length of one past the limit, after which nothing
    /// that follows can be read.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, usize> {
        self.pending.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut at = 0;
        while self.pending.len() - at >= HEADER {
            let head = &self.pending[at..at + HEADER];
            let len = u32::from_be_bytes([head[5], head[6], head[7], head[8]]) as usize;
            if len > self.limit {
                return Err(len);
            }
            if self.pending.len() - at < HEADER + len {
                break;
            }
            let id = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
            frames.push(Frame { kind: head[0], id, payload: self.pending[at + HEADER..at + HEADER + len].to_vec() });
            at += HEADER + len;
        }
        self.pending.drain(..at);
        Ok(frames)
    }
}

/// A command to start, as an `S` frame carries it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// On a pseudo-terminal of this many columns and rows; on pipes otherwise.
    pub terminal: Option<(u16, u16)>,
    /// Keeps its input open for `I` frames; otherwise it reads nothing.
    pub stdin: bool,
    /// Where it starts; the multiplexer's own folder when empty.
    pub cwd: Vec<u8>,
    pub argv: Vec<Vec<u8>>,
    /// `NAME=value`, over the multiplexer's own environment.
    pub env: Vec<Vec<u8>>,
}

impl Start {
    /// The payload: flags, columns, rows, the folder, the arguments and the environment, each list
    /// counted in two bytes and each item measured in four. A command off a terminal says 80 by 24.
    pub fn encode(&self) -> Vec<u8> {
        let (cols, rows) = self.terminal.unwrap_or((80, 24));
        let mut out = vec![u8::from(self.terminal.is_some()) | (u8::from(self.stdin) << 1)];
        out.extend_from_slice(&cols.to_be_bytes());
        out.extend_from_slice(&rows.to_be_bytes());
        out.extend_from_slice(&(self.cwd.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.cwd);
        for list in [&self.argv, &self.env] {
            out.extend_from_slice(&(list.len() as u16).to_be_bytes());
            for item in list {
                out.extend_from_slice(&(item.len() as u32).to_be_bytes());
                out.extend_from_slice(item);
            }
        }
        out
    }

    /// The command a payload carries, or None when it ends early.
    pub fn decode(payload: &[u8]) -> Option<Start> {
        let mut at = 0;
        let mut take = |n: usize| {
            let part = payload.get(at..at + n)?;
            at += n;
            Some(part)
        };
        let flags = take(1)?[0];
        let cols = u16::from_be_bytes(take(2)?.try_into().ok()?);
        let rows = u16::from_be_bytes(take(2)?.try_into().ok()?);
        let cwd_len = u16::from_be_bytes(take(2)?.try_into().ok()?) as usize;
        let cwd = take(cwd_len)?.to_vec();
        let mut lists = [Vec::new(), Vec::new()];
        for list in &mut lists {
            let count = u16::from_be_bytes(take(2)?.try_into().ok()?);
            for _ in 0..count {
                let len = u32::from_be_bytes(take(4)?.try_into().ok()?) as usize;
                list.push(take(len)?.to_vec());
            }
        }
        let [argv, env] = lists;
        Some(Start { terminal: (flags & 1 != 0).then_some((cols, rows)), stdin: flags & 2 != 0, cwd, argv, env })
    }
}

/// The exit status an `X` frame carries, or -1 for one too short to.
pub fn status(payload: &[u8]) -> i32 {
    payload.get(..4).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_frame_carries_the_command_its_folder_and_environment() {
        let start = Start {
            terminal: Some((120, 30)),
            stdin: true,
            cwd: b"/workspace".to_vec(),
            argv: vec![b"/bin/sh".to_vec(), b"-c".to_vec(), b"echo hi".to_vec()],
            env: vec![b"ANTHROPIC_API_KEY=sk-1=2".to_vec()],
        };
        let p = start.encode();
        assert_eq!(p[0], 0b11, "a terminal, with input");
        assert_eq!(&p[1..5], &[0, 120, 0, 30]);
        assert_eq!(&p[5..7], &[0, 10]);
        assert_eq!(&p[7..17], b"/workspace");
        assert_eq!(&p[17..19], &[0, 3]);
        assert_eq!(&p[19..23], &[0, 0, 0, 7]);
        assert_eq!(&p[23..30], b"/bin/sh");
        assert!(p.ends_with(b"ANTHROPIC_API_KEY=sk-1=2"), "a value may hold =");
        assert_eq!(Start::decode(&p), Some(start.clone()), "the multiplexer reads what Quayside writes");
        let plain = Start { argv: vec![b"ls".to_vec()], ..Start::default() };
        assert_eq!(&plain.encode()[..5], &[0, 0, 80, 0, 24], "pipes, reading nothing, at 80 by 24");
        assert_eq!(Start::decode(&plain.encode()), Some(plain));
        let p = start.encode();
        assert!((0..p.len()).all(|n| Start::decode(&p[..n]).is_none()), "a payload cut short starts nothing");
    }

    #[test]
    fn frames_are_read_however_the_bytes_are_split() {
        let mut bytes = encode(b'H', 0, HELLO);
        bytes.extend(encode(b'O', 7, b"hello\n"));
        bytes.extend(encode(b'X', 7, &3i32.to_be_bytes()));
        let mut reader = Reader::new(MAX_PAYLOAD);
        let mut frames = Vec::new();
        for piece in bytes.chunks(5) {
            frames.extend(reader.push(piece).unwrap());
        }
        assert_eq!(frames.len(), 3);
        assert_eq!((frames[0].kind, frames[0].payload.as_slice()), (b'H', HELLO));
        assert_eq!((frames[1].kind, frames[1].id, frames[1].payload.as_slice()), (b'O', 7, &b"hello\n"[..]));
        assert_eq!(status(&frames[2].payload), 3);
        assert_eq!(status(&[0, 1]), -1);
        assert_eq!(Reader::new(MAX_PAYLOAD).push(&[b'O', 0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff]), Err(0xffff_ffff), "an impossible length");
    }
}
