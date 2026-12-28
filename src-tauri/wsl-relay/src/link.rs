//! The relay's side of the protocol: client connections in, streams over one bridge out.
//!
//! Blocking, with a thread for each direction: a relay serves a handful of Docker clients at once,
//! and threads keep the binary small and the flow easy to follow. One thread reads the bridge's
//! frames and hands each stream its data; every client has a thread reading from it and one
//! writing to it.

use std::{
    collections::{HashMap, VecDeque},
    io::{self, BufReader, Read, Write},
    net::Shutdown,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};

use crate::{
    http,
    proto::{self, Kind},
};

/// Each connection thread copies through one 64 KiB buffer, so it needs little stack.
const STACK: usize = 256 << 10;
/// How long a connection that's over may take to close before the relay closes it.
const LINGER: Duration = Duration::from_secs(5);

pub const BRIDGE_STOPPED: &str =
    "Quayside's bridge stopped. Run the command again; if it fails the same way, open Quayside and use Test in Settings > WSL distros.";

/// A client connection: a socket that can be read and written from two threads at once.
pub trait Conn: Read + Write + Send + Sized + 'static {
    fn try_clone(&self) -> io::Result<Self>;
    fn shutdown(&self, how: Shutdown) -> io::Result<()>;
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;

    /// After a read found the end: whether the client closed the connection outright, rather than
    /// only its sending side.
    fn peer_gone(&self) -> bool {
        false
    }
}

impl Conn for std::net::TcpStream {
    fn try_clone(&self) -> io::Result<Self> {
        std::net::TcpStream::try_clone(self)
    }

    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        std::net::TcpStream::shutdown(self, how)
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        std::net::TcpStream::set_read_timeout(self, timeout)
    }
}

#[cfg(unix)]
impl Conn for std::os::unix::net::UnixStream {
    fn try_clone(&self) -> io::Result<Self> {
        std::os::unix::net::UnixStream::try_clone(self)
    }

    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        std::os::unix::net::UnixStream::shutdown(self, how)
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        std::os::unix::net::UnixStream::set_read_timeout(self, timeout)
    }

    /// A Unix socket whose peer closed outright reports a hang-up; one that only shut its
    /// sending side doesn't.
    fn peer_gone(&self) -> bool {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd { fd: self.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and a zero timeout, so nothing waits.
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        ready > 0 && fd.revents & libc::POLLHUP != 0
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Inbox {
    chunks: VecDeque<Vec<u8>>,
    fin: bool,
    reset: Option<String>,
    /// Data arrived, so a failure can no longer be answered with an HTTP error.
    answered: bool,
}

#[derive(Default)]
struct Credit {
    available: u32,
    over: bool,
}

enum Event {
    /// A chunk for the client, and whether it was the last one waiting.
    Data(Vec<u8>, bool),
    Fin,
    Reset {
        message: String,
        answered: bool,
    },
}

/// One client connection's stream.
struct Stream {
    credit: Mutex<Credit>,
    credit_cv: Condvar,
    inbox: Mutex<Inbox>,
    inbox_cv: Condvar,
}

impl Stream {
    fn new() -> Self {
        Self {
            credit: Mutex::new(Credit { available: proto::WINDOW, over: false }),
            credit_cv: Condvar::new(),
            inbox: Mutex::default(),
            inbox_cv: Condvar::new(),
        }
    }

    /// Takes up to `want` bytes of credit, waiting for some. `None` once the stream is over.
    fn take(&self, want: usize) -> Option<usize> {
        let mut credit = lock(&self.credit);
        loop {
            if credit.over {
                return None;
            }
            if credit.available > 0 {
                let n = (credit.available as usize).min(want);
                credit.available -= n as u32;
                return Some(n);
            }
            credit = self.credit_cv.wait(credit).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn give(&self, n: u32) {
        let mut credit = lock(&self.credit);
        credit.available = credit.available.saturating_add(n);
        self.credit_cv.notify_all();
    }

    fn over(&self) -> bool {
        lock(&self.credit).over
    }

    fn end_credit(&self) {
        lock(&self.credit).over = true;
        self.credit_cv.notify_all();
    }

    fn push(&self, chunk: Vec<u8>) {
        let mut inbox = lock(&self.inbox);
        if inbox.reset.is_none() && !inbox.fin {
            inbox.answered = true;
            inbox.chunks.push_back(chunk);
            self.inbox_cv.notify_all();
        }
    }

    fn finish(&self) {
        lock(&self.inbox).fin = true;
        self.inbox_cv.notify_all();
    }

    fn reset(&self, message: String) {
        lock(&self.inbox).reset.get_or_insert(message);
        self.inbox_cv.notify_all();
        self.end_credit();
    }

    /// The next thing to do for the client: data first, then the end or the failure.
    fn next(&self) -> Event {
        let mut inbox = lock(&self.inbox);
        loop {
            if let Some(chunk) = inbox.chunks.pop_front() {
                return Event::Data(chunk, inbox.chunks.is_empty());
            }
            if let Some(message) = &inbox.reset {
                return Event::Reset { message: message.clone(), answered: inbox.answered };
            }
            if inbox.fin {
                return Event::Fin;
            }
            inbox = self.inbox_cv.wait(inbox).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[derive(Default)]
struct Out {
    writer: Option<Box<dyn Write + Send>>,
    buf: Vec<u8>,
}

/// One running bridge and the streams it carries.
pub struct Link {
    out: Mutex<Out>,
    streams: Mutex<HashMap<u32, Arc<Stream>>>,
    /// Signalled when a stream ends or the link dies.
    changed: Condvar,
    next: AtomicU32,
    dead: AtomicBool,
    failure: Mutex<Option<String>>,
    peer: Mutex<Option<String>>,
}

impl Link {
    /// Says hello on `writer` (the bridge's standard input) and starts reading `reader` (its
    /// standard output). `agent` names the relay in the hello.
    pub fn start(writer: impl Write + Send + 'static, reader: impl Read + Send + 'static, agent: &str) -> io::Result<Arc<Link>> {
        let link = Arc::new(Link {
            out: Mutex::new(Out { writer: Some(Box::new(writer)), buf: Vec::with_capacity(proto::HEADER_LEN + proto::MAX_DATA) }),
            streams: Mutex::default(),
            changed: Condvar::new(),
            next: AtomicU32::new(1),
            dead: AtomicBool::new(false),
            failure: Mutex::default(),
            peer: Mutex::default(),
        });
        link.send(Kind::Hello, 0, &proto::hello(agent));
        let reading = link.clone();
        thread::Builder::new().name("bridge-reader".into()).stack_size(STACK).spawn(move || reading.read_loop(reader))?;
        Ok(link)
    }

    pub fn alive(&self) -> bool {
        !self.dead.load(Ordering::Acquire)
    }

    /// Why the link died.
    pub fn failure(&self) -> String {
        lock(&self.failure).clone().unwrap_or_else(|| BRIDGE_STOPPED.to_string())
    }

    /// The bridge's hello, such as "quayside 0.12.0", once it has arrived.
    pub fn peer(&self) -> Option<String> {
        lock(&self.peer).clone()
    }

    pub fn streams(&self) -> usize {
        lock(&self.streams).len()
    }

    /// Writes one frame to the bridge. False when the bridge can't be written to anymore.
    fn send(&self, kind: Kind, stream: u32, payload: &[u8]) -> bool {
        let mut out = lock(&self.out);
        let Out { writer, buf } = &mut *out;
        let Some(w) = writer.as_mut() else { return false };
        buf.clear();
        proto::put(buf, kind, stream, payload);
        if w.write_all(buf).and_then(|()| w.flush()).is_ok() {
            return true;
        }
        *writer = None;
        drop(out);
        self.die(BRIDGE_STOPPED.to_string());
        false
    }

    fn read_loop(self: Arc<Self>, reader: impl Read) {
        let mut reader = BufReader::with_capacity(2 * (proto::HEADER_LEN + proto::MAX_DATA), reader);
        let mut payload = Vec::new();
        let reason = loop {
            match proto::read_frame(&mut reader, &mut payload) {
                Ok(Some(header)) => {
                    if let Err(reason) = self.dispatch(header, &mut payload) {
                        break reason;
                    }
                }
                Ok(None) => break BRIDGE_STOPPED.to_string(),
                Err(e) => break format!("Quayside's bridge sent something the relay can't read ({e}). Open Quayside to update the relay in this distro."),
            }
        };
        self.die(reason);
    }

    fn dispatch(&self, header: proto::Header, payload: &mut Vec<u8>) -> Result<(), String> {
        let stream = || lock(&self.streams).get(&header.stream).cloned();
        match header.kind {
            Kind::Hello => {
                let (version, agent) =
                    proto::parse_hello(payload).ok_or("Quayside's bridge didn't say hello. Open Quayside to update the relay in this distro.")?;
                if version != proto::VERSION {
                    return Err(format!(
                        "This distro's relay speaks version {} of Quayside's protocol and {agent} speaks version {version}. Open Quayside to update the relay.",
                        proto::VERSION
                    ));
                }
                *lock(&self.peer) = Some(agent);
            }
            Kind::Data => {
                if let Some(s) = stream() {
                    s.push(std::mem::take(payload));
                }
            }
            Kind::Window => {
                if let (Some(s), Some(n)) = (stream(), proto::parse_window(payload)) {
                    s.give(n);
                }
            }
            Kind::Fin => {
                if let Some(s) = stream() {
                    s.finish();
                }
            }
            Kind::Reset => {
                if let Some(s) = stream() {
                    s.reset(String::from_utf8_lossy(payload).into_owned());
                }
            }
            // Only the relay opens streams.
            Kind::Open => {}
        }
        Ok(())
    }

    /// Ends every stream with `reason` and closes the bridge's input, which makes it exit.
    fn die(&self, reason: String) {
        {
            let mut failure = lock(&self.failure);
            if failure.is_some() {
                return;
            }
            *failure = Some(reason.clone());
        }
        self.dead.store(true, Ordering::Release);
        lock(&self.out).writer = None;
        let streams = lock(&self.streams);
        for stream in streams.values() {
            stream.reset(reason.clone());
        }
        self.changed.notify_all();
    }

    /// Ends the link on purpose: the bridge sees its input close and exits.
    pub fn close(&self) {
        self.die("The relay closed its bridge to Quayside.".into());
    }

    /// Serves one client connection until it ends.
    pub fn serve<C: Conn>(self: &Arc<Self>, client: C) {
        if !self.alive() {
            refuse(client, &self.failure());
            return;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let stream = Arc::new(Stream::new());
        lock(&self.streams).insert(id, stream.clone());
        // A link that died just now has reset the streams it knew, which may not include this one.
        if !self.alive() {
            stream.reset(self.failure());
        } else {
            self.send(Kind::Open, id, &[]);
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let up = client.try_clone().ok().and_then(|reader| {
            let (link, s) = (self.clone(), stream.clone());
            let pump = move || {
                let _done = done_tx;
                link.pump_up(id, &s, reader);
            };
            thread::Builder::new().name(format!("client-{id}")).stack_size(STACK).spawn(pump).ok()
        });
        if up.is_none() {
            self.abort(id, &stream);
        }
        let mut client = client;
        self.pump_down(id, &stream, &mut client);
        // The client has everything; it closes on its own, or is closed after a moment.
        if let Some(up) = up {
            if done_rx.recv_timeout(LINGER).is_err() {
                let _ = client.shutdown(Shutdown::Read);
            }
            let _ = up.join();
        }
        drop(client);
        let mut streams = lock(&self.streams);
        streams.remove(&id);
        self.changed.notify_all();
    }

    /// Ends a stream from this side: the bridge drops its connection to Quayside.
    fn abort(&self, id: u32, stream: &Stream) {
        if !stream.over() {
            self.send(Kind::Reset, id, &[]);
        }
        stream.reset(String::new());
    }

    /// The client's bytes, out to the bridge as fast as the stream's credit allows. Once the
    /// stream is over, whatever the client still sends is read and dropped, so the connection
    /// closes cleanly and the client reads everything it was sent.
    fn pump_up<C: Conn>(&self, id: u32, stream: &Stream, mut client: C) {
        let mut buf = vec![0u8; proto::MAX_DATA];
        let mut forwarding = true;
        loop {
            let n = match client.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    if forwarding {
                        self.abort(id, stream);
                    }
                    return;
                }
            };
            let mut sent = 0;
            while forwarding && sent < n {
                match stream.take(n - sent) {
                    Some(allowed) if self.send(Kind::Data, id, &buf[sent..sent + allowed]) => sent += allowed,
                    _ => forwarding = false,
                }
            }
        }
        if forwarding && !stream.over() {
            // A client that's gone needs nothing more; one that only finished sending still reads.
            if client.peer_gone() {
                self.abort(id, stream);
            } else {
                self.send(Kind::Fin, id, &[]);
            }
        }
    }

    /// The bridge's bytes, in to the client, handing credit back as they're written. Ends with the
    /// client's side closed for writing, so it sees the end.
    fn pump_down<C: Conn>(&self, id: u32, stream: &Stream, client: &mut C) {
        let mut owed = 0u32;
        loop {
            match stream.next() {
                Event::Data(chunk, drained) => {
                    if client.write_all(&chunk).is_err() {
                        self.abort(id, stream);
                        break;
                    }
                    owed += chunk.len() as u32;
                    if owed >= proto::WINDOW / 4 || drained {
                        self.send(Kind::Window, id, &proto::window(owed));
                        owed = 0;
                    }
                }
                Event::Fin => break,
                Event::Reset { message, answered } => {
                    if !answered && !message.is_empty() {
                        let _ = client.write_all(&http::error_response(&message));
                    }
                    break;
                }
            }
        }
        let _ = client.flush();
        let _ = client.shutdown(Shutdown::Write);
        stream.end_credit();
    }

    /// Waits until the link has carried no streams for `idle`: true then, false once it dies.
    pub fn wait_idle(&self, idle: Duration) -> bool {
        let mut streams = lock(&self.streams);
        loop {
            if !self.alive() {
                return false;
            }
            if streams.is_empty() {
                let (guard, waited) = self.changed.wait_timeout(streams, idle).unwrap_or_else(|e| e.into_inner());
                streams = guard;
                if waited.timed_out() && streams.is_empty() {
                    return self.alive();
                }
            } else {
                streams = self.changed.wait(streams).unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

/// Answers a client the relay can't serve with the reason, as the daemon would, then lets it close.
pub fn refuse<C: Conn>(mut client: C, message: &str) {
    let _ = client.write_all(&http::error_response(message));
    let _ = client.flush();
    let _ = client.shutdown(Shutdown::Write);
    // Read what the client sent, so closing doesn't throw away the answer it hasn't read yet.
    let _ = client.set_read_timeout(Some(LINGER));
    let deadline = std::time::Instant::now() + LINGER;
    let mut buf = [0u8; 16 << 10];
    while std::time::Instant::now() < deadline && matches!(client.read(&mut buf), Ok(n) if n > 0) {}
}

#[cfg(test)]
mod tests;
