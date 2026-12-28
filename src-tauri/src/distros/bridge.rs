//! `quayside.exe wsl-bridge`: the Windows end of a WSL distro's relay (`quayside-wsl-relay`).
//!
//! The relay starts it through WSL interop and speaks frames (`quayside_wsl_relay::proto`) on its
//! standard input and output; the bridge opens one connection to Quayside's Docker API pipe for each
//! stream, so a distro's Docker clients reach whichever engine is selected, with their calls in the
//! call log like any other client's. It opens no window, keeps nothing, and exits when the relay
//! closes its input.
//!
//! Standard input and output each get a thread of their own, so reading never waits on writing:
//! WSL interop carries both, and stalls when either end stops draining.
//!
//! When a client has sent everything and reads on, as `docker exec -i` does once its input ends, the
//! bridge passes that on as a zero-byte message: Quayside's pipe is in message mode, as dockerd's is,
//! and reads one as the end of the input.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, BufReader, BufWriter, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use quayside_wsl_relay::proto::{self, Kind};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{Notify, mpsc},
};
use tokio_util::sync::CancellationToken;

use crate::locks::LockExt;

pub const NOT_RUNNING: &str = "Quayside isn't running, or its Docker API is off. Open Quayside to use Docker from this distro.";

/// How long a stream whose client has sent everything waits for more of Quayside's answer, on a
/// pipe that can't pass the end of the input on.
const LINGER: Duration = Duration::from_secs(2);

/// `quayside wsl-bridge`, with the executable first.
pub fn requested<I: IntoIterator<Item = OsString>>(args: I) -> bool {
    args.into_iter().nth(1).is_some_and(|a| a == "wsl-bridge")
}

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub distro: Option<String>,
    /// Another of Quayside's pipes than its own: the live tests' private endpoint.
    pub pipe: Option<String>,
}

pub fn parse_args<I: IntoIterator<Item = OsString>>(args: I) -> Args {
    let args: Vec<String> = args.into_iter().skip(2).map(|a| a.to_string_lossy().into_owned()).collect();
    let value = |flag: &str| args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());
    Args { distro: value("--distro"), pipe: value("--pipe") }
}

/// Only Quayside's own Docker API pipes, so the bridge can't be pointed at another program's.
pub fn allowed_pipe(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.strip_prefix(r"\\.\pipe\quayside-docker").is_some_and(|rest| rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Runs the bridge until the relay closes its input; returns the exit code.
pub fn run() -> i32 {
    let args = parse_args(std::env::args_os());
    let pipes = match args.pipe {
        Some(pipe) if allowed_pipe(&pipe) => vec![pipe],
        Some(pipe) => {
            let _ = writeln!(io::stderr(), "quayside wsl-bridge: {pipe} isn't one of Quayside's pipes.");
            return 2;
        }
        None => crate::dockerapi::own_pipes(),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            let _ = writeln!(io::stderr(), "quayside wsl-bridge: couldn't start: {e}");
            return 1;
        }
    };
    let (frames_in, incoming) = mpsc::unbounded_channel();
    let (outgoing, frames_out) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader =
        std::thread::Builder::new().name("wsl-bridge-in".into()).spawn(move || read_input(BufReader::with_capacity(1 << 18, io::stdin().lock()), frames_in));
    let writer = std::thread::Builder::new()
        .name("wsl-bridge-out".into())
        .spawn(move || write_output(BufWriter::with_capacity(1 << 18, io::stdout().lock()), frames_out));
    if reader.is_err() || writer.is_err() {
        return 1;
    }
    runtime.block_on(serve(incoming, Out(outgoing), Dial::Pipe { names: pipes, distro: args.distro }));
    // The relay closed its end, so nothing still on its way to it can arrive.
    runtime.shutdown_timeout(std::time::Duration::from_millis(100));
    0
}

/// One frame from the relay.
pub struct Frame {
    pub kind: Kind,
    pub stream: u32,
    pub payload: Vec<u8>,
}

/// Reads frames until the input ends or breaks.
pub fn read_input(mut input: impl io::Read, frames: mpsc::UnboundedSender<Frame>) {
    let mut payload = Vec::new();
    while let Ok(Some(header)) = proto::read_frame(&mut input, &mut payload) {
        if frames.send(Frame { kind: header.kind, stream: header.stream, payload: std::mem::take(&mut payload) }).is_err() {
            return;
        }
    }
}

/// Writes frames as they come, flushing whenever none are waiting.
pub fn write_output(mut output: impl Write, frames: std::sync::mpsc::Receiver<Vec<u8>>) {
    while let Ok(frame) = frames.recv() {
        if output.write_all(&frame).is_err() {
            return;
        }
        while let Ok(frame) = frames.try_recv() {
            if output.write_all(&frame).is_err() {
                return;
            }
        }
        if output.flush().is_err() {
            return;
        }
    }
}

/// Frames for the relay, to the thread writing standard output.
#[derive(Clone)]
pub struct Out(pub std::sync::mpsc::Sender<Vec<u8>>);

impl Out {
    fn send(&self, kind: Kind, stream: u32, payload: &[u8]) {
        let mut frame = Vec::with_capacity(proto::HEADER_LEN + payload.len());
        proto::put(&mut frame, kind, stream, payload);
        let _ = self.0.send(frame);
    }
}

pub trait Connection: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Connection for T {}

type Connector = Arc<dyn Fn() -> io::Result<Box<dyn Connection>> + Send + Sync>;

/// How a stream tells Quayside that its client has sent everything, keeping the answer coming.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ending {
    /// A zero-byte message, on a pipe in message mode as Quayside's Docker API pipes are.
    #[cfg_attr(not(windows), allow(dead_code))]
    Message,
    /// Shutting down the writing half, on anything that has one: the tests' stand-ins.
    Shutdown,
    /// Nothing can say it, as on a byte pipe from an older Quayside still running: answers are
    /// passed on until Quayside closes the connection or goes quiet for a moment.
    Linger,
}

/// Where a stream's connection goes: Quayside's pipe, or a test's own server.
#[derive(Clone)]
pub enum Dial {
    /// Quayside's pipes, tried in order, and the distro the relay runs in, which each connection
    /// names first.
    Pipe { names: Vec<String>, distro: Option<String> },
    #[cfg_attr(not(test), allow(dead_code))]
    With(Connector),
}

impl Dial {
    async fn connect(&self) -> Result<(Box<dyn Connection>, Ending), String> {
        match self {
            #[cfg(windows)]
            Dial::Pipe { names, distro } => {
                // The first that is Quayside's: its fallback, while another program holds its own name.
                let mut failure: Option<io::Error> = None;
                for name in names {
                    let mut pipe = match crate::mcp::pipe::connect_named(name).await {
                        Ok(pipe) => pipe,
                        Err(e) => {
                            // A pipe that isn't there says the least; any other reason is kept.
                            if failure.as_ref().is_none_or(|f| f.kind() == io::ErrorKind::NotFound) {
                                failure = Some(e);
                            }
                            continue;
                        }
                    };
                    let messages = pipe.info().is_ok_and(|info| matches!(info.mode, tokio::net::windows::named_pipe::PipeMode::Message));
                    // Quayside reads the client's distro from the connection's first bytes, to mount
                    // its folders.
                    if let Some(preamble) = distro.as_deref().and_then(proto::origin) {
                        pipe.write_all(&preamble).await.map_err(|e| format!("Quayside's Docker API didn't answer: {e}"))?;
                    }
                    return Ok((Box::new(pipe), if messages { Ending::Message } else { Ending::Linger }));
                }
                Err(match failure {
                    Some(e) if e.kind() == io::ErrorKind::PermissionDenied => format!("Quayside's Docker API pipe isn't safe to use: {e}"),
                    Some(e) if e.kind() != io::ErrorKind::NotFound => format!("Quayside's Docker API didn't answer: {e}"),
                    _ => NOT_RUNNING.into(),
                })
            }
            #[cfg(not(windows))]
            Dial::Pipe { .. } => Err("The WSL bridge runs on Windows only.".into()),
            Dial::With(connect) => connect().map(|c| (c, Ending::Shutdown)).map_err(|e| e.to_string()),
        }
    }
}

/// Credit the relay has granted for a stream's data.
#[derive(Default)]
struct Credit {
    available: AtomicU32,
    changed: Notify,
}

impl Credit {
    fn give(&self, n: u32) {
        // The relay only hands back what it was sent, so this stays within the window.
        self.available.fetch_add(n, Ordering::AcqRel);
        self.changed.notify_one();
    }

    /// Takes up to `want` bytes of credit, waiting for some.
    async fn take(&self, want: usize) -> usize {
        loop {
            let notified = self.changed.notified();
            let available = self.available.load(Ordering::Acquire);
            if available > 0 {
                let n = (available as usize).min(want) as u32;
                if self.available.compare_exchange(available, available - n, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                    return n as usize;
                }
                continue;
            }
            notified.await;
        }
    }
}

struct StreamHandle {
    /// `None` once the client has nothing more to send.
    inbox: Option<mpsc::UnboundedSender<Vec<u8>>>,
    credit: Arc<Credit>,
    cancel: CancellationToken,
}

type Streams = Arc<Mutex<HashMap<u32, StreamHandle>>>;

/// Serves streams until the relay's input ends.
pub async fn serve(mut incoming: mpsc::UnboundedReceiver<Frame>, out: Out, dial: Dial) {
    out.send(Kind::Hello, 0, &proto::hello(concat!("quayside ", env!("CARGO_PKG_VERSION"))));
    let streams: Streams = Arc::default();
    while let Some(frame) = incoming.recv().await {
        let id = frame.stream;
        match frame.kind {
            Kind::Open => {
                let (inbox, queued) = mpsc::unbounded_channel();
                let credit = Arc::new(Credit::default());
                credit.give(proto::WINDOW);
                let cancel = CancellationToken::new();
                streams.lock_safe().insert(id, StreamHandle { inbox: Some(inbox), credit: credit.clone(), cancel: cancel.clone() });
                let (out, dial, streams) = (out.clone(), dial.clone(), streams.clone());
                tokio::spawn(async move {
                    tokio::select! {
                        () = carry(id, &dial, queued, &credit, &out) => {}
                        () = cancel.cancelled() => {}
                    }
                    streams.lock_safe().remove(&id);
                });
            }
            Kind::Data => {
                if let Some(inbox) = streams.lock_safe().get(&id).and_then(|s| s.inbox.as_ref()) {
                    let _ = inbox.send(frame.payload);
                }
            }
            Kind::Window => {
                if let (Some(stream), Some(n)) = (streams.lock_safe().get(&id), proto::parse_window(&frame.payload)) {
                    stream.credit.give(n);
                }
            }
            // The client has nothing more to send: what's queued goes to Quayside, then the end
            // of the input, and Quayside's answer keeps coming.
            Kind::Fin => {
                if let Some(stream) = streams.lock_safe().get_mut(&id) {
                    stream.inbox = None;
                }
            }
            Kind::Reset => {
                if let Some(stream) = streams.lock_safe().remove(&id) {
                    stream.cancel.cancel();
                }
            }
            Kind::Hello => {
                if let Some((version, agent)) = proto::parse_hello(&frame.payload)
                    && version != proto::VERSION
                {
                    let _ = writeln!(io::stderr(), "quayside wsl-bridge: {agent} speaks protocol {version}, and this bridge speaks {}.", proto::VERSION);
                }
            }
        }
    }
    for (_, stream) in streams.lock_safe().drain() {
        stream.cancel.cancel();
    }
}

/// One stream: a connection to Quayside, with the relay's data written to it and its answers sent
/// back, each within the other side's credit.
async fn carry(id: u32, dial: &Dial, mut queued: mpsc::UnboundedReceiver<Vec<u8>>, credit: &Credit, out: &Out) {
    let (connection, ending) = match dial.connect().await {
        Ok(connected) => connected,
        Err(message) => {
            out.send(Kind::Reset, id, proto::reset_message(&message));
            return;
        }
    };
    let (mut from_quayside, mut to_quayside) = tokio::io::split(connection);
    let started = tokio::time::Instant::now();
    // When Quayside last sent something, in milliseconds since the stream started.
    let heard = AtomicU64::new(0);
    let input = async {
        let mut owed = 0u32;
        while let Some(chunk) = queued.recv().await {
            to_quayside.write_all(&chunk).await?;
            owed += chunk.len() as u32;
            if owed >= proto::WINDOW / 4 || queued.is_empty() {
                out.send(Kind::Window, id, &proto::window(owed));
                owed = 0;
            }
        }
        to_quayside.flush().await?;
        match ending {
            Ending::Message => to_quayside.write(&[]).await.map(drop),
            Ending::Shutdown => to_quayside.shutdown().await,
            Ending::Linger => Ok(()),
        }
    };
    let output = async {
        let mut buf = vec![0u8; proto::MAX_DATA];
        loop {
            let n = from_quayside.read(&mut buf).await?;
            if n == 0 {
                return Ok::<(), io::Error>(());
            }
            let mut sent = 0;
            while sent < n {
                let allowed = credit.take(n - sent).await;
                out.send(Kind::Data, id, &buf[sent..sent + allowed]);
                sent += allowed;
                heard.store(started.elapsed().as_millis() as u64, Ordering::Release);
            }
        }
    };
    tokio::pin!(input, output);
    let ended = tokio::select! {
        result = &mut output => result,
        result = &mut input => match result {
            Err(e) => Err(e),
            // Quayside heard that the input ended, and its answer comes until it closes.
            Ok(()) if ending != Ending::Linger => (&mut output).await,
            // The client has sent everything and may still be reading, and this pipe can't say
            // so: Quayside's answers keep coming until it closes the connection or goes quiet.
            Ok(()) => {
                let ended_input = started.elapsed().as_millis() as u64;
                loop {
                    let last = heard.load(Ordering::Acquire).max(ended_input);
                    let quiet = started + Duration::from_millis(last) + LINGER;
                    tokio::select! {
                        result = &mut output => break result,
                        () = tokio::time::sleep_until(quiet) => {
                            if heard.load(Ordering::Acquire).max(ended_input) == last {
                                break Ok(());
                            }
                        }
                    }
                }
            }
        },
    };
    match ended {
        Ok(()) => out.send(Kind::Fin, id, &[]),
        Err(_) => out.send(Kind::Reset, id, &[]),
    }
}

#[cfg(test)]
mod tests;
