//! The bridge on its own, against a stand-in relay, then joined to the relay's real link with
//! clients on loopback sockets and an echoing stand-in for Quayside's pipe.

use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::Arc,
    time::{Duration, Instant},
};

use quayside_wsl_relay::{
    http,
    link::Link,
    proto::{self, Kind},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// A stand-in for Quayside's pipe: sends every byte back.
fn echo() -> Dial {
    Dial::With(Arc::new(|| {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 1 << 16];
            while let Ok(n) = far.read(&mut buf).await {
                if n == 0 || far.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(near) as Box<dyn Connection>)
    }))
}

/// A stand-in that answers every connection like Docker's `/_ping`, then closes.
fn ping() -> Dial {
    Dial::With(Arc::new(|| {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 1024];
            let mut seen = Vec::new();
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match far.read(&mut buf).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let _ = far.write_all(b"HTTP/1.1 200 OK\r\nApi-Version: 1.47\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK").await;
        });
        Ok(Box::new(near) as Box<dyn Connection>)
    }))
}

/// A stand-in that reads until the input ends, then answers after `pause`, as `psql` does with a
/// script on its standard input.
fn answers_after_the_end(pause: Duration) -> Dial {
    Dial::With(Arc::new(move || {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut seen = Vec::new();
            if far.read_to_end(&mut seen).await.is_ok() {
                tokio::time::sleep(pause).await;
                let _ = far.write_all(format!("{} bytes, then the end", seen.len()).as_bytes()).await;
            }
        });
        Ok(Box::new(near) as Box<dyn Connection>)
    }))
}

/// The bridge with frames fed in and read out directly.
struct Harness {
    to_bridge: mpsc::UnboundedSender<Frame>,
    from_bridge: std::sync::mpsc::Receiver<Vec<u8>>,
}

impl Harness {
    fn new(dial: Dial) -> Self {
        let (to_bridge, incoming) = mpsc::unbounded_channel();
        let (out, from_bridge) = std::sync::mpsc::channel();
        tokio::spawn(serve(incoming, Out(out), dial));
        Self { to_bridge, from_bridge }
    }

    fn send(&self, kind: Kind, stream: u32, payload: &[u8]) {
        self.to_bridge.send(Frame { kind, stream, payload: payload.to_vec() }).unwrap();
    }

    /// The next frame, waiting a while for it.
    async fn next(&self) -> Option<(Kind, u32, Vec<u8>)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(frame) = self.from_bridge.try_recv() {
                let mut r = frame.as_slice();
                let mut payload = Vec::new();
                let header = proto::read_frame(&mut r, &mut payload).unwrap().unwrap();
                return Some((header.kind, header.stream, payload));
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        None
    }

    async fn nothing_for(&self, wait: Duration) -> bool {
        tokio::time::sleep(wait).await;
        self.from_bridge.try_recv().is_err()
    }

    /// Sends `input` on a new stream and ends it, then collects the answer until the bridge ends
    /// the stream too.
    async fn ask(&self, stream: u32, input: &[u8]) -> String {
        self.send(Kind::Open, stream, &[]);
        self.send(Kind::Data, stream, input);
        self.send(Kind::Fin, stream, &[]);
        let mut answer = Vec::new();
        loop {
            match self.next().await.expect("the bridge ends the stream") {
                (Kind::Window, s, _) if s == stream => {}
                (Kind::Data, s, data) if s == stream => answer.extend(data),
                (Kind::Fin, s, _) if s == stream => return String::from_utf8(answer).unwrap(),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn only_the_bridge_subcommand_runs_it() {
    let args = |list: &[&str]| list.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    assert!(requested(args(&[r"C:\Program Files\Quayside\quayside.exe", "wsl-bridge", "--distro", "Ubuntu"])));
    assert!(!requested(args(&["quayside", "mcp"])) && !requested(args(&["quayside"])) && !requested(args(&["wsl-bridge"])));
    assert_eq!(
        parse_args(args(&["quayside", "wsl-bridge", "--distro", "Ubuntu-24.04", "--pipe", r"\\.\pipe\quayside-docker-live-1"])),
        Args { distro: Some("Ubuntu-24.04".into()), pipe: Some(r"\\.\pipe\quayside-docker-live-1".into()) }
    );
    assert!(
        allowed_pipe(r"\\.\pipe\quayside-docker") && allowed_pipe(r"\\.\pipe\quayside-docker-debug") && allowed_pipe(r"\\.\PIPE\Quayside-Docker-live-12-34")
    );
    assert!(!allowed_pipe(r"\\.\pipe\docker_engine") && !allowed_pipe(r"\\.\pipe\quayside-mcp-S-1-5") && !allowed_pipe(r"\\.\pipe\quayside-docker\..\x"));
}

#[tokio::test]
async fn says_hello_then_carries_a_stream_both_ways() {
    let h = Harness::new(echo());
    let (kind, stream, payload) = h.next().await.unwrap();
    assert_eq!((kind, stream), (Kind::Hello, 0));
    assert!(proto::parse_hello(&payload).unwrap().1.starts_with("quayside "));
    h.send(Kind::Open, 1, &[]);
    h.send(Kind::Data, 1, b"hello, bridge");
    let mut echoed = Vec::new();
    let mut credit_back = 0;
    while echoed.len() < 13 {
        match h.next().await.unwrap() {
            (Kind::Data, 1, data) => echoed.extend(data),
            (Kind::Window, 1, n) => credit_back += proto::parse_window(&n).unwrap(),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(echoed, b"hello, bridge");
    h.send(Kind::Fin, 1, &[]);
    loop {
        match h.next().await.unwrap() {
            (Kind::Window, 1, n) => credit_back += proto::parse_window(&n).unwrap(),
            (Kind::Fin, 1, _) => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(credit_back, 13, "every byte written to Quayside is credited back");
}

#[tokio::test]
async fn a_stream_quayside_doesnt_answer_is_reset_with_the_reason() {
    let h = Harness::new(Dial::With(Arc::new(|| Err(std::io::Error::new(std::io::ErrorKind::NotFound, NOT_RUNNING)))));
    h.next().await.unwrap();
    h.send(Kind::Open, 4, &[]);
    h.send(Kind::Data, 4, b"GET /_ping HTTP/1.1\r\n\r\n");
    let (kind, stream, message) = h.next().await.unwrap();
    assert_eq!((kind, stream), (Kind::Reset, 4));
    assert_eq!(String::from_utf8(message).unwrap(), NOT_RUNNING);
    h.send(Kind::Data, 4, b"late");
    assert!(h.nothing_for(Duration::from_millis(100)).await, "a reset stream is gone");
}

#[tokio::test]
async fn the_end_of_the_input_reaches_quayside_and_a_slow_answer_still_comes_back() {
    // Quiet for longer than a pipe without an end of input would wait.
    let h = Harness::new(answers_after_the_end(LINGER + Duration::from_millis(500)));
    h.next().await.unwrap();
    assert_eq!(h.ask(3, b"SELECT 1;").await, "9 bytes, then the end");
}

/// A stand-in for Quayside's Docker API on a real pipe of its own: reads until the input ends,
/// then answers. `messages` picks the pipe's mode.
#[cfg(windows)]
async fn pipe_answering_after_the_end(tag: &str, messages: bool) -> String {
    let name = format!(r"\\.\pipe\quayside-docker-test-bridge-{tag}-{}", std::process::id());
    let mut listener =
        if messages { crate::mcp::pipe::Listener::bind_messages(&name).await } else { crate::mcp::pipe::Listener::bind_named(&name).await }.unwrap();
    tokio::spawn(async move {
        while let Ok(accepted) = listener.accept().await {
            let Some(mut pipe) = accepted else { continue };
            tokio::spawn(async move {
                if messages {
                    let mut seen = Vec::new();
                    if pipe.read_to_end(&mut seen).await.is_ok() {
                        let _ = pipe.write_all(format!("{} bytes, then the end", seen.len()).as_bytes()).await;
                    }
                } else {
                    // A byte pipe never hears the end: answer what came, and keep the pipe open.
                    let mut buf = [0u8; 64];
                    if let Ok(n) = pipe.read(&mut buf).await {
                        let _ = pipe.write_all(format!("{n} bytes").as_bytes()).await;
                    }
                    std::future::pending::<()>().await;
                }
            });
        }
    });
    name
}

#[cfg(windows)]
#[tokio::test]
async fn on_quaysides_pipe_the_end_of_the_input_is_a_zero_byte_message() {
    let h = Harness::new(Dial::Pipe { names: vec![pipe_answering_after_the_end("messages", true).await], distro: None });
    h.next().await.unwrap();
    assert_eq!(h.ask(5, b"SELECT 1;").await, "9 bytes, then the end");
}

#[cfg(windows)]
#[tokio::test]
async fn a_fallback_that_isnt_there_is_passed_over_for_quaysides_own_pipe() {
    let missing = format!(r"\\.\pipe\quayside-docker-test-bridge-gone-{}", std::process::id());
    let h = Harness::new(Dial::Pipe { names: vec![missing.clone(), pipe_answering_after_the_end("after-gone", true).await], distro: None });
    h.next().await.unwrap();
    assert_eq!(h.ask(8, b"SELECT 1;").await, "9 bytes, then the end");

    let nowhere = Harness::new(Dial::Pipe { names: vec![missing], distro: None });
    nowhere.next().await.unwrap();
    nowhere.send(Kind::Open, 9, &[]);
    nowhere.send(Kind::Data, 9, b"GET /_ping HTTP/1.1\r\n\r\n");
    let (kind, stream, message) = nowhere.next().await.unwrap();
    assert_eq!((kind, stream, String::from_utf8(message).unwrap()), (Kind::Reset, 9, NOT_RUNNING.to_string()));
}

#[cfg(windows)]
#[tokio::test]
async fn on_a_byte_pipe_the_answer_comes_until_quayside_goes_quiet() {
    let h = Harness::new(Dial::Pipe { names: vec![pipe_answering_after_the_end("bytes", false).await], distro: None });
    h.next().await.unwrap();
    let started = Instant::now();
    assert_eq!(h.ask(6, b"SELECT 1;").await, "9 bytes");
    assert!(started.elapsed() >= LINGER, "the stream waited for Quayside to go quiet");
}

#[cfg(windows)]
#[tokio::test]
async fn each_connection_to_quaysides_pipe_names_the_distro_first() {
    let name = format!(r"\\.\pipe\quayside-docker-test-bridge-origin-{}", std::process::id());
    let mut listener = crate::mcp::pipe::Listener::bind_messages(&name).await.unwrap();
    let h = Harness::new(Dial::Pipe { names: vec![name], distro: Some("Ubuntu-24.04".into()) });
    h.next().await.unwrap();
    h.send(Kind::Open, 7, &[]);
    h.send(Kind::Data, 7, b"GET /_ping HTTP/1.1\r\n\r\n");
    let mut pipe = listener.accept().await.unwrap().unwrap();
    assert!(matches!(crate::dockerapi::proxy::opening(&mut pipe).await, crate::dockerapi::proxy::Opening::Distro(d) if d == "Ubuntu-24.04"));
    let mut request = [0u8; 4];
    pipe.read_exact(&mut request).await.unwrap();
    assert_eq!(&request, b"GET ", "the client's own bytes follow");
}

#[tokio::test]
async fn never_sends_more_than_the_relay_has_credited() {
    let h = Harness::new(echo());
    h.next().await.unwrap();
    h.send(Kind::Open, 2, &[]);
    // Twice the window in, in frame-sized pieces, with credit handed back for none of the echo.
    let chunk = vec![7u8; proto::MAX_DATA];
    for _ in 0..(2 * proto::WINDOW as usize / proto::MAX_DATA) {
        h.send(Kind::Data, 2, &chunk);
    }
    let mut echoed = 0usize;
    while let Some((kind, _, data)) = h.next().await {
        if kind == Kind::Data {
            echoed += data.len();
        }
        if echoed >= proto::WINDOW as usize && h.nothing_for(Duration::from_millis(200)).await {
            break;
        }
    }
    assert_eq!(echoed, proto::WINDOW as usize, "the bridge stops at the window");
    h.send(Kind::Window, 2, &proto::window(proto::WINDOW));
    let mut more = 0usize;
    while more < proto::WINDOW as usize {
        if let (Kind::Data, _, data) = h.next().await.unwrap() {
            more += data.len();
        }
    }
    assert_eq!(more, proto::WINDOW as usize, "and goes on once credited");
}

#[tokio::test]
async fn a_reset_from_the_relay_closes_quaysides_connection() {
    let closed = Arc::new(tokio::sync::Notify::new());
    let seen = closed.clone();
    let dial = Dial::With(Arc::new(move || {
        let (near, mut far) = tokio::io::duplex(1024);
        let seen = seen.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            while let Ok(n) = far.read(&mut buf).await {
                if n == 0 {
                    break;
                }
            }
            seen.notify_one();
        });
        Ok(Box::new(near) as Box<dyn Connection>)
    }));
    let h = Harness::new(dial);
    h.next().await.unwrap();
    h.send(Kind::Open, 9, &[]);
    h.send(Kind::Data, 9, b"partial");
    // Credit back for the data means it reached Quayside's connection.
    assert_eq!(h.next().await.map(|(kind, stream, _)| (kind, stream)), Some((Kind::Window, 9)));
    h.send(Kind::Reset, 9, &[]);
    tokio::time::timeout(Duration::from_secs(5), closed.notified()).await.expect("the connection to Quayside closed");
}

/// The relay's link and the bridge joined by two in-process pipes.
fn joined(dial: Dial) -> (Arc<Link>, tokio::runtime::Runtime) {
    let (relay_reads, bridge_writes) = std::io::pipe().unwrap();
    let (bridge_reads, relay_writes) = std::io::pipe().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (frames_in, incoming) = mpsc::unbounded_channel();
    let (outgoing, frames_out) = std::sync::mpsc::channel();
    std::thread::spawn(move || read_input(std::io::BufReader::new(bridge_reads), frames_in));
    std::thread::spawn(move || write_output(std::io::BufWriter::new(bridge_writes), frames_out));
    runtime.spawn(serve(incoming, Out(outgoing), dial));
    (Link::start(relay_writes, relay_reads, "quayside-wsl-relay test").unwrap(), runtime)
}

fn client(link: &Arc<Link>) -> TcpStream {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (served, _) = listener.accept().unwrap();
    let link = link.clone();
    std::thread::spawn(move || link.serve(served));
    client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    client
}

#[test]
fn many_clients_share_the_relay_and_bridge_with_every_byte_intact() {
    let (link, _runtime) = joined(echo());
    let started = Instant::now();
    let clients: Vec<_> = (0..8u8)
        .map(|seed| {
            let mut c = client(&link);
            let data: Vec<u8> = (0..4 << 20).map(|i: usize| (i as u8).wrapping_mul(13).wrapping_add(seed)).collect();
            std::thread::spawn(move || {
                let mut writer = c.try_clone().unwrap();
                let sent = data.clone();
                let send = std::thread::spawn(move || {
                    writer.write_all(&sent).unwrap();
                    writer.shutdown(Shutdown::Write).unwrap();
                });
                let mut back = Vec::new();
                c.read_to_end(&mut back).unwrap();
                send.join().unwrap();
                back == data
            })
        })
        .collect();
    for c in clients {
        assert!(c.join().unwrap(), "a stream came back changed");
    }
    let secs = started.elapsed().as_secs_f64();
    eprintln!("8 x 4 MiB each way in {secs:.2} s ({:.0} MB/s through both)", 64.0 * 1.048_576 / secs);
}

/// The budget is for a typical stream: a timer or another round trip in the path would slow every
/// stream. A machine busy with other builds or tests stretches every time here too, so the budget
/// is held only with `QUAYSIDE_LIVE_BUDGETS` set, as engine::debug's live budgets are, and the times
/// are always printed. `distros::live` holds it through WSL's interop against a baseline.
#[test]
fn a_new_stream_answers_in_well_under_ten_milliseconds() {
    let (link, _runtime) = joined(ping());
    let mut times = Vec::new();
    for _ in 0..200 {
        let started = Instant::now();
        let mut c = client(&link);
        let response = http::get(&mut c, "/_ping").unwrap();
        times.push(started.elapsed());
        assert_eq!((response.status, response.body.as_slice()), (200, b"OK".as_slice()));
    }
    times.sort();
    let (median, p95) = (times[times.len() / 2], times[times.len() * 95 / 100]);
    eprintln!("a new stream's /_ping: median {median:?}, p95 {p95:?}");
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(median < Duration::from_millis(10), "median {median:?}, p95 {p95:?}");
    }
}
