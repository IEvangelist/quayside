//! The recorder against a stand-in for an engine's API on this computer, a named pipe on Windows
//! and a Unix socket elsewhere, as Docker's own are: following the gateway again after its log
//! breaks off mid-line, the engine's commands standing in when nothing answers, the first
//! readings of a sandbox's use, and an MCP server's sandbox read only after a call.

use std::{
    convert::Infallible,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http::{Request, Response, header};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{
    body::{Frame, Incoming},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
};
use tokio_util::sync::CancellationToken;

use super::{Heard, api, api::tests::frame, follow_gateway, read_through_commands, record_when_used, sample, used};
use crate::{
    dockerapi::upstream::Route,
    engine::{Backend, model::EngineKind},
    sandbox::{Sandbox, egress::Network, flight::Event, tests::sample as sandbox},
};

type Body = BoxBody<Bytes, Infallible>;
/// Answers the stand-in's `n`th request, counting from 1.
type Answer = Arc<dyn Fn(&Request<Incoming>, usize) -> Response<Body> + Send + Sync>;

/// A stand-in engine API, answering each request with `answer`. Returns the way to it, as Podman's
/// socket is reached, and the path and query of every request it was sent. (`Way::Direct` refuses
/// a pipe this process serves, which a stand-in in a test is.)
fn stand_in(name: &str, answer: Answer) -> (api::Way, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let address = address(name);
    listen(&address, answer, seen.clone());
    (api::Way::Upstream(Route::Socket(address)), seen)
}

#[cfg(windows)]
fn address(name: &str) -> String {
    format!(r"\\.\pipe\quayside-test-recorder-{name}-{}", std::process::id())
}

#[cfg(unix)]
fn address(name: &str) -> String {
    std::env::temp_dir().join(format!("quayside-test-recorder-{name}-{}.sock", std::process::id())).display().to_string()
}

#[cfg(windows)]
fn listen(address: &str, answer: Answer, seen: Arc<Mutex<Vec<String>>>) {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut server = ServerOptions::new().first_pipe_instance(true).create(address).unwrap();
    let address = address.to_string();
    tokio::spawn(async move {
        while server.connect().await.is_ok() {
            let connected = std::mem::replace(&mut server, ServerOptions::new().create(&address).unwrap());
            tokio::spawn(serve(connected, answer.clone(), seen.clone()));
        }
    });
}

#[cfg(unix)]
fn listen(address: &str, answer: Answer, seen: Arc<Mutex<Vec<String>>>) {
    let _ = std::fs::remove_file(address);
    let listener = tokio::net::UnixListener::bind(address).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, answer.clone(), seen.clone()));
        }
    });
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(io: S, answer: Answer, seen: Arc<Mutex<Vec<String>>>) {
    let service = service_fn(move |req: Request<Incoming>| {
        let n = {
            let mut seen = seen.lock().unwrap();
            seen.push(req.uri().to_string());
            seen.len()
        };
        let reply = answer(&req, n);
        async move { Ok::<_, Infallible>(reply) }
    });
    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(io), service).await;
}

fn reply(content_type: &str, body: Body) -> Response<Body> {
    Response::builder().header(header::CONTENT_TYPE, content_type).body(body).unwrap()
}

fn full(bytes: Vec<u8>) -> Body {
    Full::new(Bytes::from(bytes)).boxed()
}

/// A body that sends its bytes and then stays open, as a followed log does while nothing happens.
struct StaysOpen(Option<Bytes>);

impl hyper::body::Body for StaysOpen {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        match self.0.take() {
            Some(bytes) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            None => Poll::Pending,
        }
    }
}

const MULTIPLEXED: &str = "application/vnd.docker.multiplexed-stream";

fn docker(exe: &str, prefix: &[&str]) -> Backend {
    Backend { kind: EngineKind::Docker, exe: exe.into(), prefix: prefix.iter().map(|s| s.to_string()).collect() }
}

fn open(id: &str) -> Sandbox {
    Sandbox { id: id.into(), network: Network::Allow { hosts: vec!["github.com".into()] }, ..sandbox() }
}

/// The hosts of the requests heard within `secs`, once `count` have come.
async fn hosts(rx: &mut UnboundedReceiver<Heard>, count: usize, secs: u64) -> Vec<String> {
    let mut hosts = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    while hosts.len() < count {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(Heard::Access(a))) => hosts.push(a.host),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    hosts
}

const A: &str = "1798491581.100      5 172.20.0.3 TCP_TUNNEL/200 4096 CONNECT github.com:443 - HIER_DIRECT/140.82.112.3 -";
const B: &str = "1798491582.200      7 172.20.0.3 TCP_DENIED/403 1559 CONNECT pypi.org:443 - HIER_NONE/- text/html";
const C: &str = "1798491583.300     11 172.20.0.3 TCP_TUNNEL/200 5120 CONNECT registry.npmjs.org:443 - HIER_DIRECT/104.16.0.35 -";
const D: &str = "1798491583.900      9 172.20.0.3 TCP_TUNNEL/200 2048 CONNECT api.anthropic.com:443 - HIER_DIRECT/160.79.104.10 -";
const E: &str = "1798491585.000      3 172.20.0.3 TCP_TUNNEL/200 1024 CONNECT objects.githubusercontent.com:443 - HIER_DIRECT/185.199.108.133 -";

#[tokio::test]
async fn a_log_that_breaks_off_mid_line_is_followed_again_and_every_request_comes_once_in_order() {
    let answer: Answer = Arc::new(move |_, n| {
        let line = |stream, text: &str| frame(stream, &format!("{text}\n"));
        if n == 1 {
            // The gateway's log, its own line on stderr, and then the connection goes partway through D.
            let body = [
                line(1, A),
                line(2, "2026/12/28 20:59:46| Accepting HTTP Socket connections at conn16 local=[::]:3128"),
                line(1, B),
                line(1, C),
                frame(1, &D[..40]),
            ]
            .concat();
            let mut response = reply(MULTIPLEXED, full(body));
            response.headers_mut().insert(header::CONNECTION, "close".parse().unwrap());
            return response;
        }
        // Followed again from C's second: C again, then D whole and E, and the log waits for more.
        reply(MULTIPLEXED, StaysOpen(Some(Bytes::from([line(1, C), line(1, D), line(1, E)].concat()))).boxed())
    });
    let (way, seen) = stand_in("follow-again", answer);
    let s = open("followagain1");
    let (tx, mut rx) = unbounded_channel();
    let token = CancellationToken::new();
    let follow = tokio::spawn(follow_gateway(docker("docker", &[]), s.clone(), 1_798_491_580_000, Some(way), tx, token.clone()));

    let heard = hosts(&mut rx, 5, 20).await;
    assert_eq!(heard, ["github.com", "pypi.org", "registry.npmjs.org", "api.anthropic.com", "objects.githubusercontent.com"]);
    assert!(hosts(&mut rx, 1, 1).await.is_empty(), "nothing is heard twice");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(
        seen[0].starts_with("/containers/quayside-sbx-followagain1-egress/logs?follow=1&stdout=1&stderr=1") && seen[0].ends_with("&since=1798491580"),
        "{}",
        seen[0]
    );
    assert!(seen[1].ends_with("&since=1798491583"), "followed again from the last request's second: {}", seen[1]);
    assert_eq!(read_through_commands(&s.id), None);
    token.cancel();
    follow.await.unwrap();
}

#[tokio::test]
async fn when_nothing_answers_the_engines_commands_stand_in_and_say_why() {
    let s = open("fallback01");
    // Nothing listens here, as when Podman isn't serving its API.
    let way = api::Way::Direct(address("refused"));
    // The engine's `logs --follow` stands in: a command that prints one line of the gateway's log.
    let line = "1798491581.784 0 172.20.0.3 TCP_DENIED/403 1559 CONNECT pypi.org:443 - HIER_NONE/- text/html";
    #[cfg(windows)]
    let backend = {
        let mut prefix = vec!["/d", "/c", "echo"];
        prefix.extend(line.split(' '));
        prefix.extend(["&", "rem"]);
        docker(r"C:\Windows\System32\cmd.exe", &prefix)
    };
    #[cfg(unix)]
    let backend = docker("/bin/sh", &["-c", &format!("echo '{line}'"), "sh"]);
    let (tx, mut rx) = unbounded_channel();
    let token = CancellationToken::new();
    let follow = tokio::spawn(follow_gateway(backend, s.clone(), 0, Some(way), tx, token.clone()));
    assert_eq!(hosts(&mut rx, 1, 20).await, ["pypi.org"]);
    let why = read_through_commands(&s.id).expect("the recording says it reads through the commands");
    assert!(why.contains("couldn't connect") && why.contains("quayside-test-recorder-refused"), "{why}");
    token.cancel();
    follow.await.unwrap();
    super::forget(&s.id);
    assert_eq!(read_through_commands(&s.id), None);
}

/// A one-shot reading as Docker answers it: no `precpu_stats` to measure against.
fn reading(cpu_ns: u64, system_ns: u64) -> String {
    serde_json::json!({
        "read": "2026-12-29T10:00:00Z",
        "pids_stats": { "current": 7 },
        "cpu_stats": { "cpu_usage": { "total_usage": cpu_ns }, "system_cpu_usage": system_ns, "online_cpus": 4 },
        "precpu_stats": { "cpu_usage": { "total_usage": 0 }, "throttling_data": {} },
        "memory_stats": { "usage": 100 << 20, "stats": { "inactive_file": 20 << 20 }, "limit": 256 << 20 },
        "networks": { "eth0": { "rx_bytes": 1000, "tx_bytes": 2000 }, "eth1": { "rx_bytes": 5, "tx_bytes": 6 } }
    })
    .to_string()
}

#[tokio::test]
async fn the_first_sample_comes_a_second_after_the_first_reading_with_its_cpu_since_then() {
    let answer: Answer = Arc::new(|_, n| {
        // A quarter of a second of CPU in the second between readings, on a host with 4 CPUs.
        let (cpu, system) = if n == 1 { (1_000_000_000, 10_000_000_000_000) } else { (1_250_000_000, 10_004_000_000_000) };
        reply("application/json", full(reading(cpu, system).into_bytes()))
    });
    let (way, seen) = stand_in("samples", answer);
    let s = open("samples01");
    let (tx, mut rx) = unbounded_channel();
    let token = CancellationToken::new();
    let started = Instant::now();
    let sampling = tokio::spawn(sample(docker("docker", &[]), s.clone(), Some(way), tx, token.clone()));
    let heard = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("a sample within seconds, not at the next tick");
    let Some(Heard::Sample(Event::Sample { cpu_pct, memory_bytes, memory_limit_bytes, pids, net_in_bytes, net_out_bytes, .. })) = heard else {
        panic!("a sample")
    };
    assert!(started.elapsed() >= Duration::from_millis(900), "the second reading waits a second after the first");
    assert!((cpu_pct - 25.0).abs() < 1e-9, "{cpu_pct}");
    assert_eq!((memory_bytes, memory_limit_bytes, pids, net_in_bytes, net_out_bytes), (80 << 20, Some(256 << 20), Some(7), 1005, 2006));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen, ["/containers/quayside-sbx-samples01/stats?stream=0&one-shot=1"; 2]);
    assert_eq!(read_through_commands(&s.id), None);
    token.cancel();
    sampling.await.unwrap();
}

#[tokio::test]
async fn an_mcp_servers_sandbox_is_read_once_after_a_call_and_never_followed() {
    let answer: Answer = Arc::new(|request, n| {
        if request.uri().path().ends_with("/logs") {
            return reply(MULTIPLEXED, full([frame(1, &format!("{A}\n")), frame(1, &format!("{C}\n"))].concat()));
        }
        // The read comes first, then two readings a second apart: a quarter of a second of CPU between them.
        let (cpu, system) = if n == 2 { (1_000_000_000, 10_000_000_000_000) } else { (1_250_000_000, 10_004_000_000_000) };
        reply("application/json", full(reading(cpu, system).into_bytes()))
    });
    let (way, seen) = stand_in("server-reads", answer);
    let serves = crate::sandbox::Serves { server: "5c1d9e02".into(), entrypoint: None, args: Vec::new(), plain: None };
    let s = Sandbox { serves: Some(serves), ..open("srvapi01") };
    let (tx, mut rx) = unbounded_channel();
    let token = CancellationToken::new();
    let recording = tokio::spawn(record_when_used(docker("docker", &[]), s.clone(), 0, Some(way), tx, token.clone()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(seen.lock().unwrap().is_empty(), "nothing is asked while the server is idle");

    used(&s.id);
    let mut heard = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while heard.len() < 3
        && let Ok(Some(h)) = tokio::time::timeout_at(deadline, rx.recv()).await
    {
        heard.push(h);
    }
    let hosts_heard: Vec<String> = heard.iter().filter_map(|h| if let Heard::Access(a) = h { Some(a.host.clone()) } else { None }).collect();
    assert_eq!(hosts_heard, ["github.com", "registry.npmjs.org"]);
    assert!(heard.iter().any(|h| matches!(h, Heard::Sample(Event::Sample { cpu_pct, .. }) if (cpu_pct - 25.0).abs() < 1e-9)), "a sample with its CPU");
    let asked = seen.lock().unwrap().clone();
    assert_eq!(asked[0], "/containers/quayside-sbx-srvapi01-egress/logs?follow=0&stdout=1&stderr=1", "read once, from the log's start");
    assert_eq!(asked[1..], ["/containers/quayside-sbx-srvapi01/stats?stream=0&one-shot=1"; 2]);

    token.cancel();
    recording.await.unwrap();
    let asked = seen.lock().unwrap().clone();
    assert_eq!(asked.len(), 4, "{asked:?}");
    assert!(asked[3].contains("follow=0") && asked[3].ends_with("&since=1798491583"), "read once more as it stops: {}", asked[3]);
    assert!(hosts(&mut rx, 1, 1).await.is_empty(), "nothing is heard twice");
    assert_eq!(read_through_commands(&s.id), None);
    super::forget(&s.id);
}

/// Quayside's endpoint serves `\\.\pipe\docker_engine` where nothing else does. Read directly, a
/// pipe this process serves is refused, so the endpoint's hooks never see the recorder's reads.
#[cfg(windows)]
#[tokio::test]
async fn a_pipe_this_process_serves_is_never_read_directly() {
    let answer: Answer = Arc::new(|_, _| reply("application/json", full(reading(1_000, 2_000).into_bytes())));
    let (way, seen) = stand_in("own-pipe", answer);
    let refused = api::stats(&mut api::Conn::new(api::Way::Direct(address("own-pipe"))), "quayside-sbx-own").await.unwrap_err();
    assert!(matches!(&refused, api::ApiError::Unreachable(why) if why.contains("Quayside's own Docker API endpoint")), "{refused}");
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent to it");
    assert!(api::stats(&mut api::Conn::new(way), "quayside-sbx-own").await.is_ok(), "the same pipe answers the way an engine's own socket is reached");
}
