//! Frames between the relay in a distro and `quayside.exe wsl-bridge` on Windows.
//!
//! A frame is a 9-byte header (kind, stream, payload length; big-endian) and its payload. The relay
//! opens a stream for each client connection, and then either side sends data, credit, an end or a
//! reset on it. A side may have at most `WINDOW` bytes of a stream's data in flight before the other
//! hands back credit, so one slow client never holds up the others sharing the bridge.
//!
//! The relay may send data on a stream right after opening it, before the bridge has reached
//! Quayside; that saves a round trip on every connection.

use std::io::{self, Read, Write};

/// Bumped for any change the other side can't read. Both sides send it in `Hello`.
pub const VERSION: u16 = 1;
pub const MAGIC: &[u8; 4] = b"QSWR";
pub const HEADER_LEN: usize = 9;
/// The most data one frame carries.
pub const MAX_DATA: usize = 64 << 10;
/// The most any other frame carries (a reset's message, the hello).
pub const MAX_CONTROL: usize = 4 << 10;
/// Unacknowledged data a side may have in flight on one stream.
pub const WINDOW: u32 = 1 << 20;

/// What the bridge writes first on each connection to Quayside's Docker API pipe, so Quayside knows
/// which WSL distro the client runs in: a zero byte, which no HTTP request starts with, then `QSWD`,
/// then the distro's name, its length first.
pub const ORIGIN_MAGIC: &[u8; 5] = b"\0QSWD";

/// The preamble for `distro`; none for a name that's empty or too long to carry.
pub fn origin(distro: &str) -> Option<Vec<u8>> {
    let len = u8::try_from(distro.len()).ok().filter(|&n| n > 0)?;
    let mut out = ORIGIN_MAGIC.to_vec();
    out.push(len);
    out.extend_from_slice(distro.as_bytes());
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Stream 0. `MAGIC`, `VERSION` and who's speaking. Each side sends one first.
    Hello = 1,
    /// Relay to bridge: a client connected; open a connection to Quayside for it.
    Open = 2,
    Data = 3,
    /// The sender wrote this many more of the stream's bytes on, so the other side may send them.
    Window = 4,
    /// The sender has no more data for the stream.
    Fin = 5,
    /// The stream is over, with a message when it failed before anything was answered.
    Reset = 6,
}

impl Kind {
    pub fn from_u8(byte: u8) -> Option<Kind> {
        Some(match byte {
            1 => Kind::Hello,
            2 => Kind::Open,
            3 => Kind::Data,
            4 => Kind::Window,
            5 => Kind::Fin,
            6 => Kind::Reset,
            _ => return None,
        })
    }

    pub fn max_len(self) -> usize {
        if self == Kind::Data { MAX_DATA } else { MAX_CONTROL }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub stream: u32,
    pub len: u32,
}

pub fn encode(kind: Kind, stream: u32, len: usize) -> [u8; HEADER_LEN] {
    let mut head = [0u8; HEADER_LEN];
    head[0] = kind as u8;
    head[1..5].copy_from_slice(&stream.to_be_bytes());
    head[5..9].copy_from_slice(&(len as u32).to_be_bytes());
    head
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn decode(head: &[u8; HEADER_LEN]) -> io::Result<Header> {
    let kind = Kind::from_u8(head[0]).ok_or_else(|| invalid(format!("unknown frame kind {}", head[0])))?;
    let stream = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    let len = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
    if len as usize > kind.max_len() {
        return Err(invalid(format!("a {kind:?} frame of {len} bytes is over the limit")));
    }
    Ok(Header { kind, stream, len })
}

/// Appends a whole frame to `out`, so it goes out in one write.
pub fn put(out: &mut Vec<u8>, kind: Kind, stream: u32, payload: &[u8]) {
    debug_assert!(payload.len() <= kind.max_len());
    out.extend_from_slice(&encode(kind, stream, payload.len()));
    out.extend_from_slice(payload);
}

pub fn write_frame<W: Write>(w: &mut W, kind: Kind, stream: u32, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(HEADER_LEN + payload.len());
    put(&mut frame, kind, stream, payload);
    w.write_all(&frame)
}

/// Reads one frame into `payload`. `None` when the input ends cleanly between frames.
pub fn read_frame<R: Read>(r: &mut R, payload: &mut Vec<u8>) -> io::Result<Option<Header>> {
    let mut head = [0u8; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        match r.read(&mut head[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let header = decode(&head)?;
    payload.clear();
    payload.resize(header.len as usize, 0);
    r.read_exact(payload)?;
    Ok(Some(header))
}

/// `Hello`'s payload: who's speaking, such as "quayside 0.12.0" or "quayside-wsl-relay 0.1.0".
pub fn hello(agent: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(6 + agent.len());
    payload.extend_from_slice(MAGIC);
    payload.extend_from_slice(&VERSION.to_be_bytes());
    let agent = agent.as_bytes();
    payload.extend_from_slice(&agent[..agent.len().min(MAX_CONTROL - 6)]);
    payload
}

/// The protocol version and agent in a `Hello`, or `None` when it isn't one.
pub fn parse_hello(payload: &[u8]) -> Option<(u16, String)> {
    let rest = payload.strip_prefix(MAGIC.as_slice())?;
    let version = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]);
    Some((version, String::from_utf8_lossy(&rest[2..]).into_owned()))
}

pub fn window(credit: u32) -> [u8; 4] {
    credit.to_be_bytes()
}

pub fn parse_window(payload: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(payload.try_into().ok()?))
}

/// A reset's message, cut to fit a frame on a character boundary.
pub fn reset_message(message: &str) -> &[u8] {
    let mut end = message.len().min(MAX_CONTROL);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    &message.as_bytes()[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_a_round_trip() {
        let mut wire = Vec::new();
        write_frame(&mut wire, Kind::Open, 7, &[]).unwrap();
        write_frame(&mut wire, Kind::Data, 7, b"GET /_ping HTTP/1.1\r\n\r\n").unwrap();
        write_frame(&mut wire, Kind::Window, 7, &window(65536)).unwrap();
        write_frame(&mut wire, Kind::Data, u32::MAX, &vec![0xAB; MAX_DATA]).unwrap();
        let mut r = wire.as_slice();
        let mut payload = Vec::new();
        assert_eq!(read_frame(&mut r, &mut payload).unwrap(), Some(Header { kind: Kind::Open, stream: 7, len: 0 }));
        assert_eq!(read_frame(&mut r, &mut payload).unwrap().unwrap().kind, Kind::Data);
        assert_eq!(payload, b"GET /_ping HTTP/1.1\r\n\r\n");
        assert_eq!(read_frame(&mut r, &mut payload).unwrap().unwrap().kind, Kind::Window);
        assert_eq!(parse_window(&payload), Some(65536));
        let big = read_frame(&mut r, &mut payload).unwrap().unwrap();
        assert_eq!((big.stream, big.len as usize), (u32::MAX, MAX_DATA));
        assert!(payload.iter().all(|&b| b == 0xAB));
        assert_eq!(read_frame(&mut r, &mut payload).unwrap(), None, "a clean end between frames");
    }

    #[test]
    fn a_frame_cut_short_is_an_error() {
        let mut wire = Vec::new();
        write_frame(&mut wire, Kind::Data, 1, b"hello").unwrap();
        for cut in 1..wire.len() {
            let mut r = &wire[..cut];
            let err = read_frame(&mut r, &mut Vec::new()).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "cut at {cut}");
        }
    }

    #[test]
    fn unknown_or_oversized_frames_are_refused() {
        let mut head = encode(Kind::Data, 1, 0);
        head[0] = 42;
        assert_eq!(decode(&head).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(decode(&encode(Kind::Data, 1, MAX_DATA + 1)).is_err());
        assert!(decode(&encode(Kind::Reset, 1, MAX_CONTROL + 1)).is_err(), "only data frames are big");
        assert!(decode(&encode(Kind::Reset, 1, MAX_CONTROL)).is_ok());
    }

    #[test]
    fn hellos_carry_the_version_and_agent() {
        assert_eq!(parse_hello(&hello("quayside 0.12.0")), Some((VERSION, "quayside 0.12.0".into())));
        assert_eq!(parse_hello(b"HTTP/1.1 200 OK"), None, "not a hello");
        assert_eq!(parse_hello(b"QSWR"), None);
        assert_eq!(parse_hello(&hello(&"x".repeat(10_000))).unwrap().1.len(), MAX_CONTROL - 6, "fits a frame");
    }

    #[test]
    fn reset_messages_fit_a_frame_on_a_character_boundary() {
        assert_eq!(reset_message("short"), b"short");
        let long = "é".repeat(MAX_CONTROL);
        let cut = reset_message(&long);
        assert!(cut.len() <= MAX_CONTROL && std::str::from_utf8(cut).is_ok());
        assert_eq!(parse_window(&[0, 0, 1]), None);
    }
}
