//! Test sessions: what the hook reads from Testcontainers' requests and answers, how sessions and
//! their containers' lanes come together, Keep Containers' holds and Ryuk, and stable ports.

use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    io,
    net::Ipv4Addr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

use super::{
    RECORDER,
    client::Process,
    hook::{self, Activity, From, Op},
    model::{Outcome, PortMap, ReadyBy, RemovedBy, Saved, StablePort, TestContainer},
    recorder::Recorder,
};
use crate::{
    dockerapi::{Cli, Connect, Handler, Target, proxy, upstream},
    engine::{error::EngineResult, model::EngineKind},
};

#[test]
fn every_library_names_itself_in_user_agent() {
    // Captured from Testcontainers 4.17.0 for .NET, 0.45.0 for Go and 12.2.3 for Node.js.
    let dotnet = hook::agent("Docker.DotNet, tc-dotnet/4.17.0+5edbe99a009d1d3bafaeec4ff4f45b85745b291f").unwrap();
    assert_eq!((dotnet.lang.as_str(), dotnet.version.as_deref()), ("dotnet", Some("4.17.0")));
    let go = hook::agent("tc-go/0.45.0").unwrap();
    assert_eq!((go.lang.as_str(), go.version.as_deref()), ("go", Some("0.45.0")));
    assert_eq!(hook::agent("tc-node/12.2.3").unwrap().lang, "node");
    assert_eq!(hook::agent("tc-java/1.21.3").unwrap().version.as_deref(), Some("1.21.3"));
    assert_eq!(hook::agent("tc-python/4.15.0 python-requests/2.32").unwrap().lang, "python");
    // Go's first probes go out before it sets its headers; the docker CLI isn't Testcontainers.
    assert_eq!(hook::agent("moby-client/v0.6.2 windows/amd64"), None);
    assert_eq!(hook::agent("Docker-Client/29.1.0 (windows)"), None);
    assert_eq!(hook::agent("tc-/1.0"), None);
    assert_eq!(hook::agent("tc-<script>/1"), None, "a language is letters and digits");
}

#[test]
fn session_ids_and_folders_are_checked() {
    assert_eq!(hook::session_id("93eeda7e-d9e6-4e4e-b870-110ba1f97e0c").as_deref(), Some("93eeda7e-d9e6-4e4e-b870-110ba1f97e0c"));
    assert!(hook::session_id(&"c5".repeat(32)).is_some(), "Go's are 64 hex digits");
    assert_eq!(hook::session_id("24aedf50a2ad").as_deref(), Some("24aedf50a2ad"), "Node.js's are 12");
    assert_eq!(hook::session_id("a b"), None);
    assert_eq!(hook::session_id(""), None);
    assert_eq!(hook::session_id(&"a".repeat(129)), None);
    assert_eq!(hook::folder_of(br"E:\src\orders\").as_deref(), Some(r"E:\src\orders"));
    assert_eq!(hook::folder_of("/home/me/code/café/".as_bytes()).as_deref(), Some("/home/me/code/café"));
    assert_eq!(hook::folder_of(b"  "), None);
    assert_eq!(hook::version_of("v0.45.0").as_deref(), Some("0.45.0"));
}

#[test]
fn requests_are_read_from_their_method_and_path() {
    let id = "af302f048c23bfe0ec767f7187c05bdbc48e6c1188439aef4d70765baeaaa0d4";
    let c = |m: Method, p: &str, q: Option<&str>| hook::classify(&m, p, q);
    assert_eq!(c(Method::POST, "/v1.56/containers/create", Some("name=pg")), Op::Create);
    assert_eq!(c(Method::POST, &format!("/v1.56/containers/{id}/start"), None), Op::Start(id.into()));
    assert_eq!(c(Method::GET, &format!("/v1.56/containers/{id}/json"), None), Op::Inspect(id.into()));
    assert_eq!(c(Method::GET, &format!("/containers/{id}/logs"), Some("follow=1&stdout=1")), Op::Logs { id: id.into(), follow: true });
    assert_eq!(c(Method::GET, &format!("/containers/{id}/logs"), Some("stdout=true")), Op::Logs { id: id.into(), follow: false });
    assert_eq!(c(Method::POST, &format!("/containers/{id}/exec"), None), Op::Exec(id.into()));
    assert_eq!(c(Method::PUT, &format!("/containers/{id}/archive"), Some("path=/tmp")), Op::Archive(id.into()));
    assert_eq!(c(Method::DELETE, &format!("/v1.44/containers/{id}"), Some("force=true&v=true")), Op::Remove(id.into()));
    assert_eq!(c(Method::POST, &format!("/containers/{id}/kill"), None), Op::Kill(id.into()));
    assert_eq!(c(Method::POST, &format!("/containers/{id}/stop"), Some("t=10")), Op::Stop(id.into()));
    let filters = "filters=%7B%22label%22%3A%5B%22org.testcontainers.sessionId%3Dabc123%22%5D%7D";
    assert_eq!(c(Method::POST, "/v1.44/containers/prune", Some(filters)), Op::Prune(Some("abc123".into())));
    assert_eq!(c(Method::POST, "/containers/prune", Some("filters=%7B%22label%22%3A%5B%22org.testcontainers%3Dtrue%22%5D%7D")), Op::Prune(None));
    for neutral in ["/_ping", "/v1.56/version", "/info", "/containers/json", "/images/postgres:17/json", "/exec/9f1/json"] {
        assert_eq!(c(Method::GET, neutral, None), Op::Neutral, "{neutral}");
    }
    assert_eq!(c(Method::POST, "/exec/9f1/start", None), Op::Neutral);
    assert_eq!(c(Method::POST, "/networks/create", None), Op::Other);
    assert_eq!(c(Method::POST, "/images/create", Some("fromImage=postgres")), Op::Other);
}

const INSPECT: &str = r#"{"Id":"5f0c7a1d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d","Name":"/sweet_turing","State":{"Status":"running","Running":true,"Health":{"Status":"healthy"}},"Config":{"Image":"postgres:17-alpine","Labels":{"org.testcontainers":"true","org.testcontainers.lang":"java","org.testcontainers.version":"1.21.3","org.testcontainers.sessionId":"93eeda7e-d9e6-4e4e-b870-110ba1f97e0c"}},"NetworkSettings":{"Ports":{"5432/tcp":[{"HostIp":"0.0.0.0","HostPort":"32818"},{"HostIp":"::","HostPort":"32818"}],"8080/tcp":null}}}"#;

#[test]
fn an_inspect_says_whose_container_it_is_and_where_its_ports_are() {
    let found = hook::inspected(INSPECT.as_bytes()).unwrap();
    assert_eq!(found.name.as_deref(), Some("sweet_turing"));
    assert_eq!(found.image.as_deref(), Some("postgres:17-alpine"));
    assert_eq!(found.session.as_deref(), Some("93eeda7e-d9e6-4e4e-b870-110ba1f97e0c"));
    assert_eq!((found.lang.as_deref(), found.version.as_deref()), (Some("java"), Some("1.21.3")));
    assert!(found.healthy && found.running && !found.ryuk);
    assert_eq!(found.ports.len(), 2);
    assert_eq!((found.ports[0].port, found.ports[0].host_port), (5432, Some(32818)), "one entry for 0.0.0.0 and ::");
    assert_eq!((found.ports[1].port, found.ports[1].host_port), (8080, None), "exposed, not published");

    // .NET and Node.js write session-id, and mark Ryuk with a label.
    let ryuk = r#"{"Id":"r1","Name":"/ryuk","Config":{"Image":"testcontainers/ryuk:0.14.0@sha256:7c1a","Labels":{"org.testcontainers.ryuk":"true","org.testcontainers.session-id":"24aedf50a2ad","org.testcontainers.lang":"node"}},"NetworkSettings":{"Ports":{"8080/tcp":[{"HostIp":"0.0.0.0","HostPort":"32801"}]}}}"#;
    let found = hook::inspected(ryuk.as_bytes()).unwrap();
    assert!(found.ryuk);
    assert_eq!(found.session.as_deref(), Some("24aedf50a2ad"));
    assert!(hook::is_ryuk("mirror.example:5000/testcontainers/ryuk:0.11.0"));
    assert!(!hook::is_ryuk("testcontainers/ryuk-evil"));
    assert_eq!(hook::inspected(b"not json"), None);
}

fn from(lang: &str) -> From {
    From { lang: Some(lang.into()), version: Some("1.0".into()), engine: Some(crate::engine::model::EngineKind::Docker), ..Default::default() }
}

#[test]
fn a_session_records_each_containers_lane_and_how_it_ended() {
    let rec = Recorder::leaked(false);
    let sid = "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c";
    let f = from("java");
    rec.touch(sid, &f, &Activity::Neutral, 1_000);
    rec.created(Some(sid), &f, "ryuk1", Some("ryuk"), 1_100);
    rec.started("ryuk1", 1_200);
    rec.inspected(Some(sid), &f, &hook::Inspected { id: "ryuk1".into(), ryuk: true, running: true, ..Default::default() }, 1_250);
    rec.created(Some(sid), &f, "pg1", None, 2_000);
    rec.started("pg1", 2_100);
    rec.touch(sid, &f, &Activity::Wait("pg1".into()), 2_400);
    rec.touch(sid, &f, &Activity::Wait("pg1".into()), 3_900);
    // The tests moved on: pg1 was ready when they last checked on it.
    rec.touch(sid, &f, &Activity::Move, 4_000);
    rec.removing("pg1");
    rec.removed("pg1", None, 9_000);
    let s = rec.session(sid).unwrap();
    let pg = s.containers.iter().find(|c| c.id == "pg1").unwrap();
    assert_eq!((pg.created, pg.started, pg.ready, pg.ready_by), (Some(2_000), Some(2_100), Some(3_900), Some(ReadyBy::Wait)));
    assert_eq!((pg.removed, pg.removed_by), (Some(9_000), Some(RemovedBy::Test)), "the tests had asked");
    assert_eq!(s.outcome, Outcome::Running, "Ryuk still runs, so the tests may too");
    // Ryuk leaves once it has cleaned up, which ends the session.
    rec.removed("ryuk1", None, 20_000);
    let s = rec.session(sid).unwrap();
    assert_eq!((s.ended, s.outcome), (Some(20_000), Outcome::Finished));
}

#[test]
fn what_ryuk_removes_is_cleaned_up_and_what_stays_is_left_behind() {
    let rec = Recorder::leaked(false);
    let f = from("go");
    rec.touch("s1", &f, &Activity::Neutral, 0);
    rec.created(Some("s1"), &f, "reaper", None, 10);
    rec.inspected(Some("s1"), &f, &hook::Inspected { id: "reaper".into(), ryuk: true, ..Default::default() }, 20);
    rec.created(Some("s1"), &f, "redis", None, 30);
    rec.started("redis", 40);
    // The process panicked; Ryuk removed redis, then itself.
    rec.removed("redis", None, 15_000);
    rec.removed("reaper", None, 15_100);
    let s = rec.session("s1").unwrap();
    assert_eq!(s.containers.iter().find(|c| c.id == "redis").unwrap().removed_by, Some(RemovedBy::Ryuk));
    assert_eq!(s.outcome, Outcome::CleanedUp);

    // Without Ryuk, a session ends when its process exits, and what it left stays.
    rec.touch("s2", &f, &Activity::Neutral, 100);
    rec.created(Some("s2"), &f, "kafka", None, 110);
    rec.started("kafka", 120);
    let present: HashSet<String> = ["kafka".to_string()].into();
    rec.found(&["s2".to_string()], &present, 900_000);
    let s = rec.session("s2").unwrap();
    assert_eq!(s.outcome, Outcome::LeftBehind, "quiet for 15 minutes with its container still there");
    assert!(s.ended.is_some());
}

#[test]
fn a_session_without_a_header_is_found_through_its_labels() {
    let rec = Recorder::leaked(false);
    let f = from("node");
    // Testcontainers for Node.js sends no x-tc-sid: its containers wait until an inspect names the session.
    rec.created(None, &f, "n1", None, 5);
    rec.started("n1", 6);
    assert!(rec.session("24aedf50a2ad").is_none());
    let found =
        hook::Inspected { id: "n1".into(), session: Some("24aedf50a2ad".into()), image: Some("nginx:1.29-alpine".into()), running: true, ..Default::default() };
    rec.inspected(found.session.as_deref(), &f, &found, 8);
    let s = rec.session("24aedf50a2ad").unwrap();
    assert_eq!((s.lang.as_deref(), s.started), (Some("node"), 5));
    let c = &s.containers[0];
    assert_eq!((c.created, c.started, c.image.as_deref()), (Some(5), Some(6), Some("nginx:1.29-alpine")));
    assert_eq!(rec.owner("n1").as_deref(), Some("24aedf50a2ad"));
}

#[test]
fn only_the_last_50_sessions_are_kept_and_running_ones_stay() {
    let rec = Recorder::leaked(false);
    let f = from("go");
    rec.touch("still-running", &f, &Activity::Neutral, 0);
    for i in 0..60 {
        let sid = format!("s{i}");
        rec.touch(&sid, &f, &Activity::Neutral, 10 + i);
        rec.found(std::slice::from_ref(&sid), &HashSet::new(), 10_000_000);
    }
    let saved = rec.saved();
    assert_eq!(saved.sessions.len(), super::MAX_SESSIONS);
    assert!(saved.sessions.iter().any(|s| s.id == "still-running"), "a running session outlives ended ones");
    assert_eq!(saved.sessions[0].id, "s59", "newest first");
}

#[test]
fn a_session_is_found_by_its_id_or_its_folder_newest_and_kept_first() {
    use super::{Lookup, SessionView, find, title};
    let session = |id: &str, folder: Option<&str>, held: usize| SessionView {
        id: id.into(),
        folder: folder.map(str::to_string),
        lang: Some("go".into()),
        held,
        ..Default::default()
    };
    let sessions = [
        session("93eeda7e-d9e6-4e4e-b870-110ba1f97e0c", Some(r"C:\Users\dev\src\orders"), 0),
        session("93eeda7f-0000-4e4e-b870-110ba1f97e0c", Some("/home/dev/src/orders/"), 2),
        session("c5c5c5c5c5c5", Some(r"C:\Users\dev\src\orders"), 0),
        session("24aedf50a2ad", None, 0),
    ];
    assert_eq!(find(&sessions, "24AEDF50A2AD").unwrap().id, "24aedf50a2ad", "a whole ID, in any case");
    assert_eq!(find(&sessions, "orders").unwrap().id, "93eeda7f-0000-4e4e-b870-110ba1f97e0c", "of a folder's runs, the kept one");
    assert_eq!(find(&sessions[2..], "Orders").unwrap().id, "c5c5c5c5c5c5", "else the newest");
    assert_eq!(find(&sessions, "c5c5").unwrap().id, "c5c5c5c5c5c5", "the start of an ID");
    assert_eq!(find(&sessions, "93eeda7").unwrap_err(), Lookup::Ambiguous(2));
    assert_eq!(find(&sessions, "c5c").unwrap_err(), Lookup::Missing, "fewer than 4 characters isn't an ID");
    assert_eq!(find(&sessions, "src").unwrap_err(), Lookup::Missing, "only a folder's last part names it");
    assert_eq!((title(&sessions[1]), title(&sessions[3])), ("orders".to_string(), "Go session 24aedf50".to_string()));
}

#[test]
fn a_session_ends_when_its_test_process_exits_without_ryuk() {
    let rec = Recorder::leaked(false);
    let f = from("python");
    rec.touch("py1", &f, &Activity::Neutral, 0);
    rec.created(Some("py1"), &f, "pg", None, 10);
    rec.started("pg", 20);
    rec.removing("pg");
    rec.removed("pg", None, 30);
    // A PID nothing runs as: the test process is gone.
    rec.add_process("py1", Process::fake(u32::MAX - 7));
    assert!(rec.tick(1_000).is_empty());
    let s = rec.session("py1").unwrap();
    assert_eq!((s.outcome, s.ended), (Outcome::Finished, Some(1_000)));
}

#[test]
fn a_stable_port_rule_matches_an_image_by_repository_and_tag() {
    use super::ports::{check, matches};
    assert!(matches("postgres", "postgres:17-alpine"));
    assert!(matches("postgres", "docker.io/library/postgres:16"));
    assert!(matches("postgres:17-alpine", "postgres:17-alpine@sha256:abc"));
    assert!(!matches("postgres:16", "postgres:17-alpine"));
    assert!(!matches("postgres", "bitnami/postgresql:17"));
    assert!(matches("ghcr.io/me/api", "ghcr.io/me/api:1.2"));
    assert!(!matches("", "postgres"));
    assert!(check("postgres", 5432, 15432).is_ok());
    assert!(check("post gres", 5432, 15432).is_err());
    assert!(check("postgres", 5432, 80).unwrap_err().contains("1024"));
    assert!(check("postgres", 0, 15432).is_err());
}

#[test]
fn ryuk_gets_both_labels_a_session_id_goes_by() {
    assert_eq!(super::keep::filters("abc"), "label=org.testcontainers.sessionId=abc\nlabel=org.testcontainers.session-id=abc\n");
}

#[test]
fn the_shipped_file_still_reads() {
    let saved: Saved = crate::persist::fixtures::load("v0.12.0/testcontainers.json");
    assert!(saved.record && saved.keep);
    assert_eq!(saved.stable_ports, vec![StablePort { image: "postgres".into(), container_port: 5432, host_port: 15432 }]);
    assert_eq!(saved.sessions.len(), 2);
    let java = &saved.sessions[0];
    assert_eq!((java.lang.as_deref(), java.outcome), (Some("java"), Outcome::Finished));
    let pg = &java.containers[1];
    assert_eq!((pg.ready_by, pg.removed_by, pg.ports[0].host_port), (Some(ReadyBy::Log), Some(RemovedBy::Test), Some(32818)));
    let left = &saved.sessions[1];
    assert_eq!((left.outcome, left.containers[0].approx), (Outcome::LeftBehind, false));
    // Loading keeps what's still there findable, so its events and removals land on it.
    let rec = Recorder::leaked(false);
    rec.load(saved);
    assert_eq!(rec.owner("9c1f6f02c7e04d2a8b31e5d4c7a60f1b2d3e4f5061728394a5b6c7d8e9f0a1b2").as_deref(), Some("5d2c4a1e-3b6f-4e8a-9c7d-0e1f2a3b4c5d"));
}

#[test]
fn a_container_keeps_the_trace_its_tests_created_it_in() {
    let saved: Saved = crate::persist::fixtures::load("v0.12.0/testcontainers-traced.json");
    let db = &saved.sessions[0].containers[0];
    assert_eq!((db.name.as_deref(), db.trace_id.as_deref()), (Some("orders-db"), Some("4bf92f3577b34da6a3ce929d0e0e4736")));
    let written = serde_json::to_value(db).unwrap();
    assert_eq!(written["traceId"], "4bf92f3577b34da6a3ce929d0e0e4736");
    assert!(serde_json::to_value(TestContainer::default()).unwrap().get("traceId").is_none(), "no trace, no field");
}

// ───────────── Through the proxy ─────────────

/// Answers like `dockerd` for the requests Testcontainers makes, keeping what it created.
#[derive(Default)]
struct Daemon {
    next: AtomicU64,
    made: Mutex<HashMap<String, Value>>,
}

async fn answer(daemon: Arc<Daemon>, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = proxy::api_path(req.uri().path()).to_string();
    let method = req.method().clone();
    let reply = |status: StatusCode, body: Value| {
        let mut r = Response::new(Full::new(Bytes::from(body.to_string())));
        *r.status_mut() = status;
        r.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        Ok(r)
    };
    let id = path.split('/').nth(2).unwrap_or_default().to_string();
    match (method, path.as_str()) {
        (Method::POST, "/containers/create") => {
            let body: Value = serde_json::from_slice(&req.into_body().collect().await.unwrap().to_bytes()).unwrap_or_default();
            let id = format!("{:064x}", 0xc0ffee_u64 + daemon.next.fetch_add(1, Ordering::Relaxed));
            daemon.made.lock().unwrap().insert(id.clone(), body);
            reply(StatusCode::CREATED, json!({ "Id": id, "Warnings": [] }))
        }
        (Method::POST, p) if p.ends_with("/start") => reply(StatusCode::NO_CONTENT, Value::Null),
        (Method::GET, p) if p.ends_with("/json") && p.starts_with("/containers/") => {
            let made = daemon.made.lock().unwrap().get(&id).cloned().unwrap_or_default();
            reply(
                StatusCode::OK,
                json!({
                    "Id": id,
                    "Name": "/eager_lamport",
                    "State": { "Running": true },
                    "Config": { "Image": made["Image"], "Labels": made["Labels"] },
                    "NetworkSettings": { "Ports": { "5432/tcp": [{ "HostIp": "0.0.0.0", "HostPort": "32818" }] } }
                }),
            )
        }
        (Method::DELETE, _) => {
            daemon.made.lock().unwrap().remove(&id);
            reply(StatusCode::NO_CONTENT, Value::Null)
        }
        _ => reply(StatusCode::NOT_FOUND, json!({ "message": "page not found" })),
    }
}

#[async_trait::async_trait]
impl Connect for Arc<Daemon> {
    async fn take(&self) -> io::Result<upstream::Stream> {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let daemon = self.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| answer(daemon.clone(), req));
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(theirs), service).await;
        });
        Ok(Box::new(ours))
    }
}

struct NoCli;

#[async_trait::async_trait]
impl Cli for NoCli {
    async fn run(&self, _: Vec<String>) -> EngineResult<String> {
        Ok(String::new())
    }
}

fn target(daemon: Arc<Daemon>) -> Arc<Target> {
    // Apple's engine with the plain handler: every request goes straight to the stand-in.
    Arc::new(Target {
        kind: EngineKind::Apple,
        generation: 1,
        handler: Handler::Pass,
        cli: Arc::new(NoCli),
        connect: Arc::new(daemon),
        session: Default::default(),
        route: "test".into(),
    })
}

/// A Testcontainers client: its connection to the endpoint, and the task that drives it.
struct Tests {
    sid: String,
    sender: hyper::client::conn::http1::SendRequest<Full<Bytes>>,
    driver: tokio::task::JoinHandle<()>,
    /// The W3C trace context its requests carry, as a test with tracing on sends.
    traceparent: Option<String>,
}

impl Tests {
    async fn connect(target: Arc<Target>, sid: &str) -> Tests {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        tokio::spawn(proxy::serve_client(theirs, Ok(target)));
        let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(ours)).await.unwrap();
        let driver = tokio::spawn(async move {
            let _ = connection.await;
        });
        Tests { sid: sid.to_string(), sender, driver, traceparent: None }
    }

    async fn send(&mut self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "docker")
            .header(header::USER_AGENT, "tc-go/0.45.0")
            .header("x-tc-sid", &self.sid)
            .header("x-tc-pp", r"E:\src\orders\");
        if let Some(traceparent) = &self.traceparent {
            req = req.header("traceparent", traceparent);
        }
        let req = req.body(Full::new(body.map(|b| Bytes::from(b.to_string())).unwrap_or_default())).unwrap();
        self.sender.ready().await.unwrap();
        let response = self.sender.send_request(req).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn run(&mut self, image: &str) -> String {
        let labels = json!({ "org.testcontainers": "true", "org.testcontainers.lang": "go", "org.testcontainers.sessionId": self.sid });
        let (status, made) = self.send(Method::POST, "/v1.44/containers/create?name=pg-1", Some(json!({ "Image": image, "Labels": labels }))).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let id = made["Id"].as_str().unwrap().to_string();
        assert_eq!(self.send(Method::POST, &format!("/v1.44/containers/{id}/start"), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(self.send(Method::GET, &format!("/v1.44/containers/{id}/json"), None).await.0, StatusCode::OK);
        id
    }
}

async fn until(what: &str, check: impl FnMut() -> bool) {
    until_or(what, check, String::new).await;
}

/// Waits up to 10 s, by the clock: a busy CI runner (macOS's has three cores for the whole suite)
/// can take seconds to run a task Quayside spawned. On a timeout, `state` says why.
async fn until_or(what: &str, mut check: impl FnMut() -> bool, state: impl Fn() -> String) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if check() {
        return;
    }
    panic!("timed out waiting until {what} {}", state());
}

/// A port nothing listens on, from 20000 to 29999: below every OS's range for ephemeral ports, so
/// another test binding port 0 can't be handed it between this check and the forward's bind.
fn free_stable_port() -> u16 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seed = u64::from(std::process::id()) * 7_919 + super::now_ms().unsigned_abs();
    loop {
        let port = 20_000 + ((seed + NEXT.fetch_add(1, Ordering::Relaxed) * 104_729) % 10_000) as u16;
        if std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

/// Each stable port binding as `container: state (reason)`, for a timeout's message.
fn bindings(rec: &Recorder, session: &str) -> String {
    let detail = rec.detail(session, 0);
    let list: Vec<String> =
        detail.iter().flat_map(|d| &d.bindings).map(|b| format!("{}: {} ({})", b.container, b.state, b.reason.as_deref().unwrap_or("-"))).collect();
    format!("[{}]", list.join(", "))
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}-{:x}", std::process::id(), super::now_ms())
}

/// Everything that needs the app's own recorder, in one test so nothing else flips its switches meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_the_proxy_sessions_are_recorded_and_keep_containers_holds_their_removals() {
    let daemon = Arc::new(Daemon::default());
    let target = target(daemon.clone());

    // Recording off: the hook reads nothing at all.
    RECORDER.set_record(false);
    let quiet = hook::Client::default();
    let req = Request::builder().uri("/v1.44/containers/json").header(header::USER_AGENT, "tc-go/0.45.0").body(()).unwrap();
    assert!(hook::seen(&quiet, None, None, &req).is_none());
    RECORDER.set_record(true);

    // A session's lane: created, started, ready when the tests moved on, removed by the tests. The
    // tests run with tracing on, so the lane keeps the trace its container was created in.
    let mut tests = Tests::connect(target.clone(), &unique("record")).await;
    tests.traceparent = Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".into());
    let id = tests.run("postgres:17-alpine").await;
    assert_eq!(tests.send(Method::POST, "/v1.44/networks/create", Some(json!({ "Name": "n" }))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(tests.send(Method::DELETE, &format!("/v1.44/containers/{id}?force=1&v=1"), None).await.0, StatusCode::NO_CONTENT);
    let detail = RECORDER.detail(&tests.sid, super::now_ms()).unwrap();
    assert_eq!(
        (detail.summary.lang.as_deref(), detail.summary.version.as_deref(), detail.summary.folder.as_deref()),
        (Some("go"), Some("0.45.0"), Some(r"E:\src\orders"))
    );
    let lane = &detail.lanes[0];
    assert_eq!((lane.name.as_deref(), lane.image.as_deref()), (Some("eager_lamport"), Some("postgres:17-alpine")));
    assert!(lane.created.is_some() && lane.started.is_some(), "{lane:?}");
    assert_eq!(lane.ready_by, Some(ReadyBy::Wait));
    assert_eq!(lane.removed_by, Some(RemovedBy::Test));
    assert_eq!(lane.ports, vec![PortMap { port: 5432, protocol: "tcp".into(), host_port: Some(32818) }]);
    assert_eq!(lane.trace_id.as_deref(), Some("4bf92f3577b34da6a3ce929d0e0e4736"));
    assert!(detail.summary.requests >= 5);

    // Keep Containers: a removal waits for Release, and another session's requests don't wait on it.
    RECORDER.set_labs(true);
    RECORDER.set_keep(true);
    let mut a = Tests::connect(target.clone(), &unique("a")).await;
    let mut b = Tests::connect(target.clone(), &unique("b")).await;
    let a1 = a.run("redis:8").await;
    let b1 = b.run("redis:8").await;
    assert_eq!(RECORDER.detail(&a.sid, 0).unwrap().lanes[0].trace_id, None, "a run without tracing has no trace to show");
    let (a_sid, b_sid) = (a.sid.clone(), b.sid.clone());
    let a_remove = tokio::spawn(async move { a.send(Method::DELETE, &format!("/v1.44/containers/{a1}?force=1"), None).await.0 });
    until("a's removal is held", || RECORDER.detail(&a_sid, 0).is_some_and(|d| d.holds.len() == 1 && d.holds[0].waiting)).await;
    let started = std::time::Instant::now();
    assert_eq!(b.send(Method::GET, &format!("/v1.44/containers/{b1}/json"), None).await.0, StatusCode::OK);
    assert!(started.elapsed() < Duration::from_secs(2), "b's request didn't wait on a's hold");
    let b_remove = tokio::spawn(async move { b.send(Method::DELETE, &format!("/v1.44/containers/{b1}"), None).await.0 });
    until("b's removal is held too", || RECORDER.view(0).held == 2).await;
    assert!(daemon.made.lock().unwrap().len() >= 2, "nothing was removed while held");
    // Releasing a lets only a's removal go.
    RECORDER.release(Some(&a_sid));
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), a_remove).await.unwrap().unwrap(), StatusCode::NO_CONTENT);
    assert!(!b_remove.is_finished());
    assert_eq!(RECORDER.detail(&b_sid, 0).unwrap().holds.len(), 1);
    // Turning Keep Containers off lets the rest go.
    RECORDER.set_keep(false);
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), b_remove).await.unwrap().unwrap(), StatusCode::NO_CONTENT);
    assert_eq!(RECORDER.view(0).held, 0);

    // A held removal whose tests stop waiting stays held, for Release to carry out.
    RECORDER.set_keep(true);
    let mut c = Tests::connect(target.clone(), &unique("c")).await;
    let c1 = c.run("kafka:4").await;
    let c_sid = c.sid.clone();
    let driver = c.driver.abort_handle();
    let c_remove = tokio::spawn(async move { c.send(Method::DELETE, &format!("/v1.44/containers/{c1}"), None).await });
    until("c's removal is held", || RECORDER.detail(&c_sid, 0).is_some_and(|d| d.holds.len() == 1)).await;
    c_remove.abort();
    driver.abort();
    until("c's tests stopped waiting", || RECORDER.detail(&c_sid, 0).is_some_and(|d| d.holds.first().is_some_and(|h| !h.waiting))).await;
    assert_eq!(RECORDER.release(Some(&c_sid)), 1);
    assert_eq!(RECORDER.detail(&c_sid, 0).unwrap().holds.len(), 0);
    assert!(RECORDER.detail(&c_sid, 0).unwrap().summary.released);
    RECORDER.set_keep(false);
    RECORDER.set_labs(false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keep_containers_holds_ryuk_with_a_connection_of_its_own_until_release() {
    // A stand-in Ryuk: acknowledges each filter line, and says when its client goes.
    let ryuk = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = ryuk.local_addr().unwrap().port();
    let (lines_tx, mut lines_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let (stream, _) = ryuk.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read).lines();
        while let Ok(Some(line)) = read.next_line().await {
            let _ = lines_tx.send(line);
            let _ = write.write_all(b"ACK\n").await;
        }
        let _ = lines_tx.send("closed".into());
    });
    let rec = Recorder::leaked(true);
    let f = from("java");
    rec.touch("kept", &f, &Activity::Neutral, 0);
    rec.created(Some("kept"), &f, "ryuk", None, 1);
    let ports = vec![PortMap { port: 8080, protocol: "tcp".into(), host_port: Some(port) }];
    rec.inspected(Some("kept"), &f, &hook::Inspected { id: "ryuk".into(), ryuk: true, running: true, ports, ..Default::default() }, 2);
    assert_eq!(lines_rx.recv().await.unwrap(), "label=org.testcontainers.sessionId=kept");
    assert_eq!(lines_rx.recv().await.unwrap(), "label=org.testcontainers.session-id=kept");
    until("Ryuk is held", || rec.view(0).sessions[0].ryuk_held).await;
    rec.release(Some("kept"));
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), lines_rx.recv()).await.unwrap().unwrap(), "closed", "Release closes Quayside's connection to Ryuk");
    until("Ryuk is let go", || !rec.view(0).sessions[0].ryuk_held).await;
}

/// A container's published port: answers each read with `tag` and what it read, so a test can
/// tell which container a connection reached.
async fn tagged_echo(tag: u8) -> u16 {
    let published = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = published.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = published.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                while let Ok(n) = stream.read(&mut buf).await {
                    let mut reply = vec![tag];
                    reply.extend_from_slice(&buf[..n]);
                    if n == 0 || stream.write_all(&reply).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// Sends `text` on `conn` and returns the reply: the tag of the container it reached, then `text`.
async fn ask(conn: &mut TcpStream, text: &[u8]) -> Vec<u8> {
    conn.write_all(text).await.unwrap();
    let mut back = vec![0u8; text.len() + 1];
    conn.read_exact(&mut back).await.unwrap();
    back
}

/// A running test container of `image` in `session`, publishing `port` on `target`.
fn runs(rec: &'static Recorder, session: &str, id: &str, image: &str, port: u16, target: u16) {
    let f = from("dotnet");
    rec.touch(session, &f, &Activity::Neutral, 0);
    rec.created(Some(session), &f, id, Some(id), 1);
    rec.started(id, 2);
    let ports = vec![PortMap { port, protocol: "tcp".into(), host_port: Some(target) }];
    rec.inspected(Some(session), &f, &hook::Inspected { id: id.into(), image: Some(image.into()), running: true, ports, ..Default::default() }, 3);
}

fn listening(rec: &Recorder, session: &str, container: &str) -> bool {
    rec.detail(session, 0).unwrap().bindings.iter().any(|b| b.container == container && b.state == "listening")
}

/// The case B4 found: a database tool stays connected to the stable port while the next run's
/// container takes the port over. Rebinding failed then on macOS, which keeps the port busy while
/// the connection lives; now the listener stays, and only where new connections go changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stable_port_forwards_to_the_containers_random_port_while_it_runs() {
    let (a, b) = (tagged_echo(b'a').await, tagged_echo(b'b').await);
    let stable = free_stable_port();
    let rec = Recorder::leaked(true);
    rec.set_stable(vec![StablePort { image: "postgres".into(), container_port: 5432, host_port: stable }]);
    runs(rec, "db", "pg-a", "postgres:17-alpine", 5432, a);
    runs(rec, "db", "pg-b", "postgres:17-alpine", 5432, b);
    until_or("the stable port listens", || listening(rec, "db", "pg-a"), || bindings(rec, "db")).await;
    let detail = rec.detail("db", 0).unwrap();
    let second = detail.bindings.iter().find(|b| b.container == "pg-b").unwrap();
    assert_eq!((second.state, second.reason.as_deref()), ("failed", Some(format!("{stable} is already forwarded to pg-a.").as_str())));
    let mut tool = TcpStream::connect((Ipv4Addr::LOCALHOST, stable)).await.unwrap();
    assert_eq!(ask(&mut tool, b"SELECT 1").await, b"aSELECT 1");

    // pg-a goes with the tool still connected: pg-b takes the port over at once, the connection
    // already open finishes on pg-a, and new ones reach pg-b.
    rec.removed("pg-a", None, 10);
    until_or("pg-b listens instead", || listening(rec, "db", "pg-b"), || bindings(rec, "db")).await;
    assert_eq!(ask(&mut tool, b"SELECT 2").await, b"aSELECT 2", "the open connection stays where it was going");
    let mut next = TcpStream::connect((Ipv4Addr::LOCALHOST, stable)).await.unwrap();
    assert_eq!(ask(&mut next, b"SELECT 3").await, b"bSELECT 3");

    // Once no container wants it, the port is let go, with the connections through it.
    rec.removed("pg-b", None, 11);
    until("nothing listens", || rec.detail("db", 0).unwrap().bindings.is_empty()).await;
    let mut rest = [0u8; 8];
    let ended = tokio::time::timeout(Duration::from_secs(10), tool.read(&mut rest)).await.expect("the connection ends with its port");
    assert!(matches!(ended, Ok(0) | Err(_)), "{ended:?}");
}

/// The next run's container listens on the stable port again after the last run's went and the
/// tool connected to it hung up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_runs_container_listens_on_the_stable_port_again() {
    let (first, second) = (tagged_echo(b'1').await, tagged_echo(b'2').await);
    let stable = free_stable_port();
    let rec = Recorder::leaked(true);
    rec.set_stable(vec![StablePort { image: "postgres".into(), container_port: 5432, host_port: stable }]);
    runs(rec, "run-1", "pg-1", "postgres:17", 5432, first);
    until_or("the first run's container listens", || listening(rec, "run-1", "pg-1"), || bindings(rec, "run-1")).await;
    let mut tool = TcpStream::connect((Ipv4Addr::LOCALHOST, stable)).await.unwrap();
    assert_eq!(ask(&mut tool, b"SELECT 1").await, b"1SELECT 1");
    drop(tool);
    rec.removed("pg-1", None, 10);
    until("nothing listens", || rec.detail("run-1", 0).unwrap().bindings.is_empty()).await;

    runs(rec, "run-2", "pg-2", "postgres:17", 5432, second);
    until_or("the next run's container listens", || listening(rec, "run-2", "pg-2"), || bindings(rec, "run-2")).await;
    let mut tool = TcpStream::connect((Ipv4Addr::LOCALHOST, stable)).await.unwrap();
    assert_eq!(ask(&mut tool, b"SELECT 2").await, b"2SELECT 2");
    rec.removed("pg-2", None, 11);
    until("nothing listens", || rec.detail("run-2", 0).unwrap().bindings.is_empty()).await;
}

/// A port another program holds: the forward says so, keeps trying while the container wants the
/// port, and listens once the program lets go. Before, it failed for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stable_port_another_program_holds_listens_once_it_lets_go() {
    let target = tagged_echo(b'r').await;
    let stable = free_stable_port();
    let other = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, stable)).unwrap();
    let rec = Recorder::leaked(true);
    rec.set_stable(vec![StablePort { image: "redis".into(), container_port: 6379, host_port: stable }]);
    runs(rec, "cache", "redis-a", "redis:8-alpine", 6379, target);
    runs(rec, "cache", "redis-b", "redis:8-alpine", 6379, target);
    let refused = format!("Another program listens on 127.0.0.1:{stable}.");
    let say = |container: &str| rec.detail("cache", 0).unwrap().bindings.into_iter().find(|b| b.container == container).and_then(|b| b.reason);
    until_or("both say why", || say("redis-a").as_deref() == Some(refused.as_str()) && say("redis-b") == say("redis-a"), || bindings(rec, "cache")).await;
    drop(other);
    until_or("redis-a listens once the port is free", || listening(rec, "cache", "redis-a"), || bindings(rec, "cache")).await;
    assert_eq!(say("redis-b"), Some(format!("{stable} is already forwarded to redis-a.")));
    let mut conn = TcpStream::connect((Ipv4Addr::LOCALHOST, stable)).await.unwrap();
    assert_eq!(ask(&mut conn, b"PING").await, b"rPING");
    rec.removed("redis-a", None, 10);
    rec.removed("redis-b", None, 11);
    until("nothing listens", || rec.detail("cache", 0).unwrap().bindings.is_empty()).await;
}

/// A stable port passes to the next container the moment the one holding it goes, every time: the
/// listener stays, and only where it forwards changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stable_port_passes_straight_to_the_next_container() {
    let stable = free_stable_port();
    let rec = Recorder::leaked(true);
    rec.set_stable(vec![StablePort { image: "redis".into(), container_port: 6379, host_port: stable }]);
    let f = from("java");
    rec.touch("run", &f, &Activity::Neutral, 0);
    let ids: Vec<String> = (0..10).map(|i| format!("redis-{i}")).collect();
    for id in &ids {
        rec.created(Some("run"), &f, id, Some(id.as_str()), 1);
        rec.started(id, 2);
        let ports = vec![PortMap { port: 6379, protocol: "tcp".into(), host_port: Some(40_000) }];
        rec.inspected(
            Some("run"),
            &f,
            &hook::Inspected { id: id.clone(), image: Some("redis:8-alpine".into()), running: true, ports, ..Default::default() },
            3,
        );
    }
    for (at, id) in (10..).zip(&ids) {
        until_or(
            &format!("{id} listens"),
            || rec.detail("run", 0).unwrap().bindings.iter().any(|b| &b.container == id && b.state == "listening"),
            || bindings(rec, "run"),
        )
        .await;
        rec.removed(id, None, at);
    }
    until("nothing listens", || rec.detail("run", 0).unwrap().bindings.is_empty()).await;
}

/// The hook's cost per request, on the path every Docker client takes: under 0.5 ms (spec). Tests'
/// requests carry a W3C `traceparent`, as they do from a test with tracing on, and a create's is read.
#[test]
fn the_hook_adds_well_under_half_a_millisecond_per_request() {
    let client = hook::Client::default();
    let other = hook::Client::default();
    let sid = unique("perf");
    let tc = |method: Method, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::USER_AGENT, "Docker.DotNet, tc-dotnet/4.17.0")
            .header("x-tc-sid", &sid)
            .header("traceparent", "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01")
            .body(())
            .unwrap()
    };
    let cli = Request::builder().uri("/v1.44/containers/json").header(header::USER_AGENT, "Docker-Client/29.1.0 (windows)").body(()).unwrap();
    let inspect = tc(Method::GET, "/v1.44/containers/5f0c7a1d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d/json");
    let exec = tc(Method::POST, "/v1.44/containers/5f0c7a1d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d/exec");
    let create = tc(Method::POST, "/v1.44/containers/create?name=perf");
    let from = From { lang: Some("dotnet".into()), ..Default::default() };
    let mut samples = Vec::with_capacity(3_000);
    for i in 0..3_000 {
        let started = std::time::Instant::now();
        match i % 4 {
            // A docker CLI request: the hook only reads its headers.
            0 => drop(std::hint::black_box(hook::seen(&other, None, None, &cli))),
            // An inspect from the tests, and its answer read.
            1 => {
                drop(std::hint::black_box(hook::seen(&client, None, None, &inspect)));
                let found = hook::inspected(INSPECT.as_bytes()).unwrap();
                RECORDER.inspected(Some(&sid), &from, &found, super::now_ms());
            }
            // A create, whose trace the container keeps.
            2 => drop(std::hint::black_box(hook::seen(&client, None, None, &create))),
            _ => drop(std::hint::black_box(hook::seen(&client, None, None, &exec))),
        }
        samples.push(started.elapsed());
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    let p95 = samples[samples.len() * 95 / 100];
    eprintln!("hook per request: median {median:?}, p95 {p95:?}");
    // The median holds while cargo runs every other test beside this one.
    assert!(median < Duration::from_micros(500), "median {median:?}");
}
