//! The endpoint end to end, in memory: a Docker client on one side, a stand-in daemon and a
//! recording engine CLI on the other.

use std::{
    convert::Infallible,
    io,
    sync::{Arc, Mutex},
};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{Cli, Connect, Handler, Target, proxy, upstream::Stream, wslc};
use crate::engine::{error::EngineResult, model::EngineKind};

const META: &str = r#"{"V1":{"Ports":[{"BindingAddress":"127.0.0.1","ContainerPort":80,"HostPort":18080,"Protocol":6,"VmPort":20002}],"Volumes":[]}}"#;

/// Answers like `dockerd`, and remembers what it was asked.
#[derive(Default)]
struct Daemon {
    seen: Mutex<Vec<String>>,
    /// The `traceparent` and `tracestate` headers each request reached it with.
    trace: Mutex<Vec<(Option<String>, Option<String>)>>,
}

async fn daemon(state: Arc<Daemon>, mut req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = proxy::api_path(req.uri().path()).to_string();
    state.seen.lock().unwrap().push(format!("{} {path}", req.method()));
    let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    state.trace.lock().unwrap().push((header("traceparent"), header("tracestate")));
    let ok = |status: StatusCode, body: Value| {
        let mut r = Response::new(Full::new(Bytes::from(body.to_string())));
        *r.status_mut() = status;
        r.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        Ok(r)
    };
    match (req.method().clone(), path.as_str()) {
        (Method::GET, "/_ping") => {
            let mut r = Response::new(Full::new(Bytes::from_static(b"OK")));
            r.headers_mut().insert("Api-Version", "1.44".parse().unwrap());
            Ok(r)
        }
        (Method::GET, "/containers/json") => ok(
            StatusCode::OK,
            json!([{"Id": "abc", "Labels": {"com.microsoft.wsl.container.metadata": META}, "Ports": [{"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 20002, "Type": "tcp"}]}]),
        ),
        (Method::GET, p) if p.starts_with("/containers/") && p.ends_with("/json") => ok(
            StatusCode::OK,
            json!({
                "Id": "abc",
                "Image": "sha256:feed",
                "HostsPath": "/var/lib/docker/containers/abc/hosts",
                "Config": {"Image": "app:dev", "Labels": {"dev.quayside.extra-hosts": r#"[["api.local","10.0.0.5"],["me","host-gateway"]]"#}}
            }),
        ),
        // Built here, so no registry digest.
        (Method::GET, "/images/sha256:feed/json") => ok(StatusCode::OK, json!({"Id": "sha256:feed", "RepoTags": ["app:dev"], "RepoDigests": []})),
        (Method::GET, "/libpod/pods/shop/json") => {
            ok(StatusCode::OK, json!({"Name": "shop", "InfraContainerID": "infra", "Containers": [{"Id": "infra"}, {"Id": "abc"}]}))
        }
        (Method::POST, "/build") => {
            let received = req.into_body().collect().await.map(|b| b.to_bytes().len()).unwrap_or_default();
            ok(StatusCode::OK, json!({"received": received}))
        }
        (Method::POST, "/volumes/create") => ok(StatusCode::CREATED, json!({"Name": "v"})),
        (Method::PUT, p) if p.ends_with("/archive") => ok(StatusCode::OK, json!({})),
        (Method::POST, p) if p.ends_with("/attach") => {
            let upgrade = hyper::upgrade::on(&mut req);
            tokio::spawn(async move {
                if let Ok(io) = upgrade.await {
                    let mut io = TokioIo::new(io);
                    let mut buf = [0u8; 5];
                    if io.read_exact(&mut buf).await.is_ok() {
                        let _ = io.write_all(&buf).await;
                    }
                }
            });
            let mut r = Response::new(Full::new(Bytes::new()));
            *r.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
            r.headers_mut().insert(header::CONNECTION, "Upgrade".parse().unwrap());
            r.headers_mut().insert(header::UPGRADE, "tcp".parse().unwrap());
            Ok(r)
        }
        _ => ok(StatusCode::NOT_FOUND, json!({"message": "page not found"})),
    }
}

#[async_trait::async_trait]
impl Connect for Arc<Daemon> {
    async fn take(&self) -> io::Result<Stream> {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let state = self.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| daemon(state.clone(), req));
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(theirs), service).with_upgrades().await;
        });
        Ok(Box::new(ours))
    }
}

/// Records engine commands and answers them.
#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<Vec<String>>>,
}

#[async_trait::async_trait]
impl Cli for Recorder {
    async fn run(&self, args: Vec<String>) -> EngineResult<String> {
        self.calls.lock().unwrap().push(args.clone());
        Ok(match args.first().map(String::as_str) {
            Some("create") => "Status: ok\nabc123\n".into(),
            Some("system") if args.iter().any(|a| a.contains("loopback0")) => {
                "3: loopback0    inet 169.254.73.250/28 brd 169.254.73.255 scope global loopback0\n".into()
            }
            _ => String::new(),
        })
    }
}

fn target(handler: Handler, daemon: Arc<Daemon>, cli: Arc<Recorder>) -> Arc<Target> {
    Arc::new(Target { kind: EngineKind::Wslc, generation: 1, handler, cli, connect: Arc::new(daemon), session: wslc::Session::default(), route: "test".into() })
}

/// A client connection to the endpoint.
async fn client(target: Result<Arc<Target>, String>) -> hyper::client::conn::http1::SendRequest<Full<Bytes>> {
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    tokio::spawn(proxy::serve_client(theirs, target));
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(ours)).await.unwrap();
    tokio::spawn(async move {
        let _ = connection.with_upgrades().await;
    });
    sender
}

/// A client connection from a WSL distro, opened as `quayside wsl-bridge` opens one.
async fn client_in(distro: &str, target: Result<Arc<Target>, String>) -> hyper::client::conn::http1::SendRequest<Full<Bytes>> {
    let (mut ours, theirs) = tokio::io::duplex(1 << 16);
    tokio::spawn(proxy::serve_client(theirs, target));
    ours.write_all(&quayside_wsl_relay::proto::origin(distro).unwrap()).await.unwrap();
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(ours)).await.unwrap();
    tokio::spawn(async move {
        let _ = connection.with_upgrades().await;
    });
    sender
}

fn request(method: Method, path: &str, body: Option<Value>) -> Request<Full<Bytes>> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "docker")
        .body(Full::new(body.map(|b| Bytes::from(b.to_string())).unwrap_or_default()))
        .unwrap()
}

async fn json_of(response: Response<Incoming>) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn requests_pass_through_to_the_daemon() {
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let response = client.send_request(request(Method::GET, "/v1.44/_ping", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["Api-Version"], "1.44");
    assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), "OK");
    // The same client connection keeps working.
    client.ready().await.unwrap();
    let response = client.send_request(request(Method::GET, "/v1.44/networks", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(daemon.seen.lock().unwrap().as_slice(), ["GET /_ping", "GET /networks"]);
}

#[tokio::test]
async fn attach_upgrades_join_client_and_daemon() {
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon, Arc::default()))).await;
    let mut req = request(Method::POST, "/v1.44/containers/abc/attach?stream=1&stdin=1", None);
    req.headers_mut().insert(header::CONNECTION, "Upgrade".parse().unwrap());
    req.headers_mut().insert(header::UPGRADE, "tcp".parse().unwrap());
    let response = client.send_request(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    let mut io = TokioIo::new(hyper::upgrade::on(response).await.unwrap());
    io.write_all(b"hello").await.unwrap();
    let mut echoed = [0u8; 5];
    io.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"hello");
}

#[tokio::test]
async fn without_an_engine_every_request_says_why() {
    let mut client = client(Err("Quayside has no container engine selected.".into())).await;
    let response = client.send_request(request(Method::GET, "/_ping", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_of(response).await["message"], "Quayside has no container engine selected.");
}

/// Counts the requests that said they may have changed the engine.
#[derive(Default)]
struct Changes(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl Cli for Changes {
    async fn run(&self, _: Vec<String>) -> EngineResult<String> {
        Ok(String::new())
    }

    fn changed(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A client's request that may change the engine ends the reuse of Quayside's container list
/// (`engine::shared`), so the window's next list shows what it did; reading changes nothing.
#[tokio::test]
async fn a_request_that_may_change_the_engine_ends_the_lists_reuse_and_a_read_does_not() {
    let changes = Arc::new(Changes::default());
    let count = || changes.0.load(std::sync::atomic::Ordering::SeqCst);
    let target = Arc::new(Target {
        kind: EngineKind::Wslc,
        generation: 1,
        handler: Handler::Pass,
        cli: changes.clone(),
        connect: Arc::new(Arc::new(Daemon::default())),
        session: wslc::Session::default(),
        route: "test".into(),
    });
    let mut client = client(Ok(target)).await;
    for path in ["/v1.44/_ping", "/v1.44/containers/json"] {
        client.ready().await.unwrap();
        client.send_request(request(Method::GET, path, None)).await.unwrap();
    }
    assert_eq!(count(), 0);
    client.ready().await.unwrap();
    let response = client.send_request(request(Method::POST, "/v1.44/volumes/create", Some(json!({"Name": "v"})))).await.unwrap();
    assert_eq!((response.status(), count()), (StatusCode::CREATED, 1));
}

// ───────────── A client's trace context ─────────────

/// Runs each engine command as a step of Quayside's own work, as the real CLI's calls record, so a
/// test sees where in a trace the work a request caused lands.
struct Steps;

#[async_trait::async_trait]
impl Cli for Steps {
    async fn run(&self, args: Vec<String>) -> EngineResult<String> {
        crate::telemetry::step(&format!("probe {}", args.join(" ")), "", async {}).await;
        Ok(if args.first().map(String::as_str) == Some("create") { "Status: ok\nabc123\n".into() } else { String::new() })
    }
}

/// Quayside's recorded calls in one trace.
fn in_trace(trace: &str) -> Vec<crate::telemetry::Call> {
    crate::telemetry::since(0).into_iter().filter(|c| c.trace.as_ref().is_some_and(|t| t.trace_id == trace)).collect()
}

/// Through the whole endpoint: a request whose client sent its W3C `traceparent` is a span in the
/// client's trace under the client's span, and the engine command it caused sits under that.
#[tokio::test]
async fn a_clients_traceparent_puts_its_request_and_what_it_caused_in_the_clients_trace() {
    const TRACE: &str = "5a1c2d3e4f5061728394a5b6c7d8e9f0";
    const CALLER: &str = "1122334455667788";
    let target = Arc::new(Target {
        kind: EngineKind::Wslc,
        generation: 1,
        handler: Handler::Wslc,
        cli: Arc::new(Steps),
        connect: Arc::new(Arc::new(Daemon::default())),
        session: wslc::Session::default(),
        route: "test".into(),
    });
    let mut client = client(Ok(target)).await;
    let mut req = request(Method::POST, "/v1.44/containers/create?name=traced", Some(json!({"Image": "nginx:1.29"})));
    req.headers_mut().insert("traceparent", format!("00-{TRACE}-{CALLER}-01").parse().unwrap());
    assert_eq!(client.send_request(req).await.unwrap().status(), StatusCode::CREATED);
    let calls = in_trace(TRACE);
    let request = calls.iter().find(|c| c.kind == crate::telemetry::CallKind::DockerApi).expect("the request is in the client's trace");
    let ids = request.trace.clone().unwrap();
    assert_eq!((request.detail.as_str(), ids.parent_id.as_deref()), ("POST /containers/create", Some(CALLER)), "under the client's span");
    let caused = calls.iter().find(|c| c.operation.starts_with("probe create")).expect("the wslc create it ran is in that trace too");
    assert_eq!(caused.trace.as_ref().and_then(|t| t.parent_id.as_deref()), Some(ids.span_id.as_str()), "under the request");
}

/// A missing or malformed `traceparent` (uppercase, all zeros, not one at all) is ignored: the
/// request starts a trace of its own, with no parent.
#[tokio::test]
async fn a_request_without_a_valid_traceparent_starts_a_trace_of_its_own() {
    let mut client = client(Ok(target(Handler::Pass, Arc::new(Daemon::default()), Arc::default()))).await;
    let tag = format!("{:016x}", crate::telemetry::random_u64());
    let sent = [
        None,
        Some("00-5A1C2D3E4F5061728394A5B6C7D8E9F1-1122334455667788-01"),
        Some("00-00000000000000000000000000000000-1122334455667788-01"),
        Some("00-5a1c2d3e4f5061728394a5b6c7d8e9f1-1122334455667788"),
        Some("not a traceparent"),
    ];
    for (n, header) in sent.into_iter().enumerate() {
        let mut req = request(Method::GET, &format!("/v1.44/volumes/own-{tag}-{n}"), None);
        if let Some(header) = header {
            req.headers_mut().insert("traceparent", header.parse().unwrap());
        }
        client.ready().await.unwrap();
        let response = client.send_request(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        response.into_body().collect().await.unwrap();
        let call = crate::telemetry::since(0).into_iter().rev().find(|c| c.detail.ends_with(&format!("own-{tag}-{n}"))).expect("recorded");
        let ids = call.trace.unwrap();
        assert!(ids.parent_id.is_none() && !ids.trace_id.eq_ignore_ascii_case("5a1c2d3e4f5061728394a5b6c7d8e9f1"), "{header:?}: {ids:?}");
    }
}

/// The trace headers reach the engine as the client sent them: `tracestate` passes along with the
/// `traceparent` it goes with.
#[tokio::test]
async fn the_trace_headers_reach_the_engine_as_they_came() {
    const TRACEPARENT: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
    const TRACESTATE: &str = "congo=t61rcWkgMzE,rojo=00f067aa0ba902b7";
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let mut req = request(Method::GET, "/v1.44/_ping", None);
    req.headers_mut().insert("traceparent", TRACEPARENT.parse().unwrap());
    req.headers_mut().insert("tracestate", TRACESTATE.parse().unwrap());
    assert_eq!(client.send_request(req).await.unwrap().status(), StatusCode::OK);
    assert_eq!(daemon.trace.lock().unwrap().as_slice(), [(Some(TRACEPARENT.to_string()), Some(TRACESTATE.to_string()))]);
}

#[tokio::test]
async fn wslc_creates_through_wslc_and_joins_extra_networks() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client(Ok(target(Handler::Wslc, daemon.clone(), cli.clone()))).await;
    let body = json!({
        "Image": "nginx:1.29", "Cmd": null,
        "HostConfig": {"NetworkMode": "shop_front", "LogConfig": {"Type": "syslog"}},
        "NetworkingConfig": {"EndpointsConfig": {"shop_front": {"Aliases": ["web"]}, "shop_back": {"Aliases": ["web"]}}}
    });
    let response = client.send_request(request(Method::POST, "/v1.44/containers/create?name=shop-web-1", Some(body))).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let created = json_of(response).await;
    assert_eq!(created["Id"], "abc123");
    assert_eq!(created["Warnings"].as_array().map(Vec::len), Some(1));
    let calls = cli.calls.lock().unwrap().clone();
    assert_eq!(calls[0][..5], ["create", "--pull", "never", "--name", "shop-web-1"]);
    assert!(calls[0].windows(2).any(|w| w == ["--network", "shop_front"]));
    assert_eq!(calls[1], ["network", "connect", "--network-alias", "web", "shop_back", "abc123"]);
    assert!(daemon.seen.lock().unwrap().is_empty(), "nothing reached the daemon");
}

#[tokio::test]
async fn a_client_in_a_wsl_distro_mounts_its_folders_through_windows_on_wsl_containers() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client_in("Ubuntu-24.04", Ok(target(Handler::Wslc, daemon, cli.clone()))).await;
    let body = json!({"Image": "nginx:1.29", "HostConfig": {"Binds": ["/home/dev/shop/web:/usr/share/nginx/html:ro", "/mnt/c/Users/dev/notes:/notes"]}});
    let response = client.send_request(request(Method::POST, "/v1.44/containers/create?name=shop-web-1", Some(body))).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let create = cli.calls.lock().unwrap()[0].clone();
    assert!(create.windows(2).any(|w| w == ["--volume", r"\\wsl.localhost\Ubuntu-24.04\home\dev\shop\web:/usr/share/nginx/html:ro"]), "{create:?}");
    assert!(create.windows(2).any(|w| w == ["--volume", r"C:\Users\dev\notes:/notes"]), "{create:?}");
}

#[tokio::test]
async fn an_engine_that_cant_reach_a_distros_folders_refuses_the_mount() {
    let daemon = Arc::new(Daemon::default());
    let podman = Arc::new(Target {
        kind: EngineKind::Podman,
        generation: 1,
        handler: Handler::Pass,
        cli: Arc::new(Recorder::default()),
        connect: Arc::new(daemon.clone()),
        session: wslc::Session::default(),
        route: "test".into(),
    });
    let mut client = client_in("Ubuntu-24.04", Ok(podman)).await;
    let body = json!({"Image": "nginx:1.29", "HostConfig": {"Binds": ["/home/dev/shop/web:/usr/share/nginx/html"]}});
    let response = client.send_request(request(Method::POST, "/containers/create", Some(body))).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(json_of(response).await["message"].as_str().unwrap().starts_with("Quayside can't mount folders from Ubuntu-24.04 into containers on Podman."));
    assert!(daemon.seen.lock().unwrap().is_empty(), "nothing reached the engine");
}

#[tokio::test]
async fn wslc_refusals_are_400s_with_the_reason() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client(Ok(target(Handler::Wslc, daemon, cli.clone()))).await;
    let response =
        client.send_request(request(Method::POST, "/containers/create", Some(json!({"Image": "x", "HostConfig": {"Privileged": true}})))).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(json_of(response).await["message"].as_str().unwrap().contains("privileged"));
    assert!(cli.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn wslc_starts_through_wslc_then_writes_hosts() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client(Ok(target(Handler::Wslc, daemon.clone(), cli.clone()))).await;
    let response = client.send_request(request(Method::POST, "/v1.44/containers/abc/start", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let calls = cli.calls.lock().unwrap().clone();
    assert_eq!(calls[0], ["start", "abc"]);
    let hosts = calls.last().unwrap();
    assert_eq!(hosts[..3], ["system", "session", "run"]);
    let tail: Vec<&str> = hosts.iter().rev().take(4).rev().map(String::as_str).collect();
    assert_eq!(tail, ["/var/lib/docker/containers/abc/hosts", "169.254.73.254\thost.docker.internal", "10.0.0.5\tapi.local", "169.254.73.254\tme"]);
    assert_eq!(daemon.seen.lock().unwrap().as_slice(), ["GET /containers/abc/json"]);
}

#[tokio::test]
async fn wslc_stop_kill_and_remove_carry_their_options() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client(Ok(target(Handler::Wslc, daemon, cli.clone()))).await;
    for (method, path) in
        [(Method::POST, "/containers/abc/stop?t=3"), (Method::POST, "/containers/abc/kill?signal=SIGINT"), (Method::DELETE, "/containers/abc?force=1&v=1")]
    {
        client.ready().await.unwrap();
        let response = client.send_request(request(method, path, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
    client.ready().await.unwrap();
    let response = client.send_request(request(Method::POST, "/containers/abc/pause", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let calls = cli.calls.lock().unwrap().clone();
    assert_eq!(calls, [vec!["stop", "--time", "3", "abc"], vec!["kill", "--signal", "SIGINT", "abc"], vec!["remove", "--force", "--volumes", "abc"]]);
}

#[tokio::test]
async fn wslc_lists_show_ports_on_this_pc() {
    let (daemon, cli) = (Arc::new(Daemon::default()), Arc::new(Recorder::default()));
    let mut client = client(Ok(target(Handler::Wslc, daemon, cli))).await;
    let response = client.send_request(request(Method::GET, "/v1.44/containers/json?all=1", None)).await.unwrap();
    assert_eq!(json_of(response).await[0]["Ports"], json!([{"IP": "127.0.0.1", "PrivatePort": 80, "PublicPort": 18080, "Type": "tcp"}]));
}

#[tokio::test]
async fn vm_sockets_mount_through_a_volume_and_a_symlink() {
    struct VmCli(Recorder);
    #[async_trait::async_trait]
    impl Cli for VmCli {
        async fn run(&self, args: Vec<String>) -> EngineResult<String> {
            if args.iter().any(|a| a.contains("echo dir")) {
                self.0.calls.lock().unwrap().push(args);
                return Ok("socket\n".into());
            }
            self.0.run(args).await
        }
    }
    let daemon = Arc::new(Daemon::default());
    let cli = Arc::new(VmCli(Recorder::default()));
    let target = Arc::new(Target {
        kind: EngineKind::Wslc,
        generation: 1,
        handler: Handler::Wslc,
        cli: cli.clone(),
        connect: Arc::new(daemon.clone()),
        session: wslc::Session::default(),
        route: "test".into(),
    });
    let mut client = client(Ok(target)).await;
    let body = json!({"Image": "testcontainers/ryuk:0.11.0", "HostConfig": {"Binds": ["//var/run/docker.sock:/var/run/docker.sock:rw"]}});
    let response = client.send_request(request(Method::POST, "/containers/create", Some(body))).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(json_of(response).await["Warnings"], json!([]), "a socket stays writable, so nothing to warn about");
    let bind = super::translate::VmBind { source: "/var/run/docker.sock".into(), target: "/var/run/docker.sock".into(), read_only: false };
    let calls = cli.0.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c[..2] == ["volume", "create"] && c.last() == Some(&bind.volume())), "the volume is WSL Containers' own");
    let create = calls.iter().find(|c| c.first().map(String::as_str) == Some("create")).unwrap();
    assert!(create.windows(2).any(|w| w[0] == "--volume" && w[1] == format!("{}:/run/quayside-vm/{}", bind.volume(), bind.hash())));
    assert!(create.windows(2).any(|w| w[0] == "--label" && w[1].starts_with("dev.quayside.vm-binds=")));
    assert!(calls.iter().any(|c| c.iter().any(|a| a.contains("mount --bind"))), "the socket is bind-mounted in the VM");
    assert_eq!(daemon.seen.lock().unwrap().as_slice(), ["PUT /containers/abc123/archive"]);
}

fn tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, name, *data).unwrap();
    }
    builder.into_inner().unwrap()
}

fn build(context: Vec<u8>) -> Request<Full<Bytes>> {
    Request::builder()
        .method(Method::POST)
        .uri("/v1.44/build?t=app")
        .header(header::HOST, "docker")
        .header(header::CONTENT_TYPE, "application/x-tar")
        .body(Full::new(Bytes::from(context)))
        .unwrap()
}

#[tokio::test]
async fn registries_the_policy_leaves_out_are_refused_with_the_reason_before_the_engine_sees_them() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com", "ghcr.io/contoso"] } }));
    let _windows = crate::org::allow::testing::set(None);
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let refused = [
        (request(Method::POST, "/v1.44/images/create?fromImage=redis&tag=7", None), "docker.io"),
        (request(Method::POST, "/v1.44/images/ghcr.io/other/app/push?tag=1", None), "ghcr.io/other/app"),
        (build(tar(&[("app.js", b"console.log(1)"), ("Dockerfile", b"FROM mcr.microsoft.com/dotnet/sdk:9.0 AS sdk\nFROM redis:7\n")])), "docker.io"),
    ];
    for (req, registry) in refused {
        let path = req.uri().to_string();
        client.ready().await.unwrap();
        let response = client.send_request(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
        assert!(message.ends_with(&format!("Your organization doesn't allow images from {registry} (registries.allow).")), "{path}: {message}");
        assert!(!message.contains("ghcr.io/contoso"), "a refusal never shows the whole list: {message}");
    }
    assert!(daemon.seen.lock().unwrap().is_empty(), "nothing refused reached the engine");

    // What's allowed goes on whole, the part read to find the Dockerfile included.
    let allowed = tar(&[("Dockerfile", b"FROM mcr.microsoft.com/dotnet/sdk:9.0\n"), ("big.bin", &[7u8; 300_000])]);
    let size = allowed.len();
    client.ready().await.unwrap();
    let response = client.send_request(build(allowed)).await.unwrap();
    assert_eq!(json_of(response).await["received"], size);
    client.ready().await.unwrap();
    client.send_request(request(Method::POST, "/v1.44/images/create?fromImage=mcr.microsoft.com/dotnet/sdk&tag=9.0", None)).await.unwrap();
    assert_eq!(daemon.seen.lock().unwrap().as_slice(), ["POST /build", "POST /images/create"]);
}

#[tokio::test]
async fn a_container_from_an_unsigned_image_doesnt_start_when_signatures_are_required() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "requireSigned": true } }));
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let response = client.send_request(request(Method::POST, "/v1.44/containers/abc/start", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("registries.requireSigned") && message.contains("app:dev"), "{message}");
    assert!(!daemon.seen.lock().unwrap().iter().any(|s| s.ends_with("/start")), "the start never reached the engine");
}

/// The ways around the screen a security review found, each refused before the engine sees it.
#[tokio::test]
async fn requests_that_read_one_way_to_quayside_and_another_to_the_engine_are_refused() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
    let _windows = crate::org::allow::testing::set(None);
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let form = Request::builder()
        .method(Method::POST)
        .uri("/v1.44/images/create?fromImage=mcr.microsoft.com/dotnet/sdk&tag=9.0")
        .header(header::HOST, "docker")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Full::new(Bytes::from_static(b"fromImage=redis")))
        .unwrap();
    let mut symlinked = tar::Header::new_gnu();
    symlinked.set_entry_type(tar::EntryType::Symlink);
    symlinked.set_size(0);
    let mut link = tar::Builder::new(Vec::new());
    link.append_link(&mut symlinked, "Dockerfile", "elsewhere/Dockerfile").unwrap();
    let remote = Request::builder()
        .method(Method::POST)
        .uri("/v1.44/build?remote=https%3A%2F%2Fgithub.com%2Fa%2Fb.git")
        .header(header::HOST, "docker")
        .body(Full::new(Bytes::new()))
        .unwrap();
    let refused = [
        (request(Method::POST, "/v1.44/images%2Fcreate?fromImage=redis&tag=7", None), "encoded / or \\"),
        (request(Method::POST, "/v1.44/images/create?fromImage=redis&tag=7&fromImage=mcr.microsoft.com/dotnet/sdk", None), "gives fromImage more than once"),
        (request(Method::POST, "/v1.44/images/create?fromImage=redis&fromSrc=-", None), "docker.io"),
        (form, "form"),
        (request(Method::POST, "/v4.0.0/libpod/images/pull?reference=docker.io/library/redis:7", None), "docker.io"),
        (request(Method::POST, "/v4.0.0/libpod/images/app/push?destination=ghcr.io/other/app", None), "ghcr.io"),
        (build(link.into_inner().unwrap()), "Dockerfile in the build context is a link"),
        (build(b"BZh91AY&SY\x00\x00\x00\x00".to_vec()), "compressed with bzip2"),
        (build(tar(&[("app.js", b"1")])), "didn't find Dockerfile"),
        (remote, "github.com"),
    ];
    for (req, said) in refused {
        let path = req.uri().to_string();
        client.ready().await.unwrap();
        let response = client.send_request(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
        assert!(message.contains(said), "{path}: {message}");
    }
    assert!(daemon.seen.lock().unwrap().is_empty(), "nothing refused reached the engine");

    // A second Dockerfile after the one checked ends the context there, so the engine never builds it.
    let twice = tar(&[("Dockerfile", b"FROM mcr.microsoft.com/dotnet/sdk:9.0\n"), ("big.bin", &[7u8; 300_000]), ("Dockerfile", b"FROM redis:7\n")]);
    let size = twice.len();
    client.ready().await.unwrap();
    if let Ok(response) = client.send_request(build(twice)).await {
        let status = response.status();
        let received = json_of(response).await["received"].as_u64();
        assert!(status != StatusCode::OK || received != Some(size as u64), "the whole context reached the engine: {status} {received:?}");
    }
}

/// A restart starts a container as a start does, and libpod's starts and pod starts are checked too.
#[tokio::test]
async fn restarts_and_podmans_own_starts_are_checked_for_a_signature() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "requireSigned": true } }));
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    for path in
        ["/v1.44/containers/abc/restart", "/v4.0.0/libpod/containers/abc/start", "/v4.0.0/libpod/containers/abc/restart", "/v4.0.0/libpod/pods/shop/start"]
    {
        client.ready().await.unwrap();
        let response = client.send_request(request(Method::POST, path, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
        assert!(message.contains("registries.requireSigned") && message.contains("app:dev"), "{path}: {message}");
    }
    client.ready().await.unwrap();
    let response = client.send_request(request(Method::POST, "/v1.44/containers/abc%2Fx/start", None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN, "an encoded / in a start's path");
    assert!(!daemon.seen.lock().unwrap().iter().any(|s| s.ends_with("/start") || s.ends_with("/restart")), "no start reached the engine");
}

/// libpod's Kubernetes play: an image it would pull is checked against the registry list.
#[tokio::test]
async fn kubernetes_yaml_played_through_the_api_pulls_only_from_allowed_registries() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
    let _windows = crate::org::allow::testing::set(None);
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let play = |image: &str| {
        Request::builder()
            .method(Method::POST)
            .uri("/v4.0.0/libpod/play/kube")
            .header(header::HOST, "docker")
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Full::new(Bytes::from(format!("kind: Pod\nmetadata: {{name: p}}\nspec:\n  containers:\n    - name: c\n      image: {image}\n"))))
            .unwrap()
    };
    let response = client.send_request(play("redis:7")).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("doesn't allow images from docker.io"), "{message}");
    client.ready().await.unwrap();
    client.send_request(play("mcr.microsoft.com/dotnet/runtime:9.0")).await.unwrap();
    assert!(daemon.seen.lock().unwrap().iter().any(|s| s == "POST /libpod/play/kube"), "an allowed one goes on: {:?}", daemon.seen.lock().unwrap());
}

/// Docker's plugin pulls, upgrades and pushes, and Swarm's service creates and updates, reach a
/// registry, so they follow the registry list as pulls do.
#[tokio::test]
async fn plugin_pulls_and_swarm_services_reach_only_allowed_registries() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
    let _windows = crate::org::allow::testing::set(None);
    let daemon = Arc::new(Daemon::default());
    let mut client = client(Ok(target(Handler::Pass, daemon.clone(), Arc::default()))).await;
    let service = |path: &str, spec: &str| {
        Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::HOST, "docker")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(spec.to_string())))
            .unwrap()
    };
    let refused = [
        (request(Method::POST, "/v1.44/plugins/pull?remote=evil.io/team/plugin:1&name=plugin", Some(json!([]))), "evil.io"),
        (request(Method::POST, "/v1.44/plugins/vieux/sshfs:latest/upgrade?remote=vieux/sshfs:next", Some(json!([]))), "docker.io"),
        (request(Method::POST, "/v1.44/plugins/ghcr.io/team/plugin:1/push", None), "ghcr.io"),
        (service("/v1.44/services/create", r#"{"Name":"web","TaskTemplate":{"ContainerSpec":{"Image":"redis:7"}}}"#), "docker.io"),
        (service("/v1.44/services/web/update?version=3", r#"{"taskTemplate":{"containerSpec":{"image":"evil.io/x:1"}}}"#), "evil.io"),
        (
            service("/v1.44/services/create", r#"{"TaskTemplate":{"ContainerSpec":{"Image":"mcr.microsoft.com/dotnet/runtime:9.0","image":"redis:7"}}}"#),
            "docker.io",
        ),
        (service("/v1.44/services/create", r#"{"TaskTemplate":{"Runtime":"plugin","PluginSpec":{"Name":"p","Remote":"evil.io/p:1"}}}"#), "evil.io"),
        (service("/v1.44/services/create", r#"{"TaskTemplate":"#), "couldn't read this request's spec"),
    ];
    for (req, said) in refused {
        let path = req.uri().to_string();
        client.ready().await.unwrap();
        let response = client.send_request(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let message = json_of(response).await["message"].as_str().unwrap_or_default().to_string();
        assert!(message.contains(said), "{path}: {message}");
    }
    assert!(daemon.seen.lock().unwrap().is_empty(), "nothing refused reached the engine");

    client.ready().await.unwrap();
    client
        .send_request(service("/v1.44/services/create", r#"{"TaskTemplate":{"ContainerSpec":{"Image":"mcr.microsoft.com/dotnet/runtime:9.0"}}}"#))
        .await
        .unwrap();
    client.ready().await.unwrap();
    client.send_request(request(Method::POST, "/v1.44/plugins/pull?remote=mcr.microsoft.com/team/plugin:1", Some(json!([])))).await.unwrap();
    assert_eq!(daemon.seen.lock().unwrap().as_slice(), ["POST /services/create", "POST /plugins/pull"], "allowed ones go on");
}

#[test]
fn contexts_live_where_docker_looks_for_them() {
    let path = super::context_meta_path(std::path::Path::new("/home/me/.docker"), "quayside");
    let digest = path.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(digest.len(), 64);
    assert_eq!(super::context_meta("quayside", "npipe:////./pipe/quayside-docker")["Endpoints"]["docker"]["Host"], "npipe:////./pipe/quayside-docker");
    let config = super::with_current_context(Some(json!({"auths": {"ghcr.io": {}}, "currentContext": "default"})), Some("quayside"));
    assert_eq!(config, json!({"auths": {"ghcr.io": {}}, "currentContext": "quayside"}));
    assert_eq!(super::with_current_context(Some(config), None), json!({"auths": {"ghcr.io": {}}}));
    assert_eq!(
        super::docker_host(r"\\.\pipe\quayside-docker"),
        if cfg!(windows) { "npipe:////./pipe/quayside-docker" } else { r"unix://\\.\pipe\quayside-docker" }
    );
}

/// This process holds a pipe under a test name, standing in for another program of the user's.
/// A second bind reads its holder from Windows as this user's, serves on the fallback and keeps it
/// across a restart, and once the name is free takes it back; the context follows what Quayside
/// holds each time.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_taken_pipe_is_read_from_windows_and_the_context_follows_what_quayside_holds() {
    use super::{
        Own, bind_own, context_meta, context_meta_path, docker_host,
        holder::{self, Holder, Me, Windows},
    };
    let tag = format!("{}-{}", std::process::id(), holder::new_suffix().unwrap());
    let primary = format!(r"\\.\pipe\quayside-docker-test-held-{tag}");
    let mut held = crate::mcp::pipe::Listener::bind_messages(&primary).await.unwrap();
    // Taking connections as they come, as a program serving the pipe would, so every look finds one free.
    let squatter = tokio::spawn(async move { while held.accept().await.is_ok() {} });
    let me = Me::current().unwrap();
    let elsewhere = Me { pid: 0, ..me.clone() };

    // To this process, a pipe it holds itself is its own, still closing: nobody else's.
    assert_eq!(holder::identify(&Windows, &me, &primary), None);
    // To another, it's a program of this user's, served by this process.
    let found = holder::identify(&Windows, &elsewhere, &primary).unwrap();
    assert!(matches!(found.holder, Holder::Yours { program: Some(_) }), "{found:?}");
    assert_eq!(found.pid, Some(std::process::id()));

    let data = std::env::temp_dir().join(format!("quayside-held-{tag}"));
    let meta = context_meta_path(&data.join("docker"), "quayside");
    crate::persist::write_json(&meta, &context_meta("quayside", &docker_host(&primary))).unwrap();
    let host = || serde_json::from_slice::<Value>(&std::fs::read(&meta).unwrap()).unwrap()["Endpoints"]["docker"]["Host"].as_str().unwrap().to_string();
    let bind = || bind_own(&primary, &data, Arc::new(Windows), Arc::new(elsewhere.clone()));

    let Own::Listening { listener, address: fallback, taken: Some(taken) } = bind().await else { panic!("Quayside should serve on the fallback") };
    assert!(matches!(taken.holder, Holder::Yours { .. }), "{taken:?}");
    assert_ne!(fallback, primary);
    assert_eq!(holder::identify(&Windows, &me, &fallback), None, "this process holds the fallback");
    assert!(holder::follow_context(&meta, &docker_host(&fallback), &docker_host(&primary)).unwrap());
    assert_eq!(host(), docker_host(&fallback));

    // Started again while the name is still taken: the same fallback, so DOCKER_HOST values stay right.
    drop(listener);
    let Own::Listening { listener, address, .. } = bind().await else { panic!("the fallback again") };
    assert_eq!(address, fallback);
    assert!(!holder::follow_context(&meta, &docker_host(&address), &docker_host(&primary)).unwrap(), "already there");

    // Once the name is free, Quayside takes it, and the context follows it back.
    squatter.abort();
    let _ = squatter.await;
    drop(listener);
    let Own::Listening { address, taken: None, .. } = bind().await else { panic!("Quayside should have its own name back") };
    assert_eq!(address, primary);
    assert!(holder::follow_context(&meta, &docker_host(&address), &docker_host(&primary)).unwrap());
    assert_eq!(host(), docker_host(&primary));
    let _ = std::fs::remove_dir_all(&data);
}

crate::live::on_every_engine!(the_screen_reads_requests_as_the_engine_does);

/// Live: Quayside's Docker API on each engine, under a registry list with signatures required.
/// What the screen and the engine would read differently is refused before the engine sees it, a
/// restart of a container whose image has no registry digest is refused, and other requests still
/// reach the engine. The policy is per thread in tests, so the endpoint and its client run on a
/// thread of their own.
async fn the_screen_reads_requests_as_the_engine_does(b: crate::engine::Backend) {
    use crate::{
        engine::{ObjectType, RunSpec, ops::CommitSpec},
        live::{ALPINE, args, ensure_image},
    };
    let kind = b.kind;
    let (source, unsigned, user) = (crate::live::named("source"), format!("{}:1", crate::live::named("unsigned")), crate::live::name());
    let sleeper = |name: &str, image: &str| RunSpec { name: Some(name.into()), image: image.into(), args: Some(args(&["sleep", "600"])), ..Default::default() };
    for name in [&user, &source] {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
    ensure_image(&b, ALPINE).await;
    b.run_container(&sleeper(&source, ALPINE)).await.unwrap();
    let commit = CommitSpec { reference: unsigned.clone(), message: None, author: None, pause: true };
    b.commit(&source, &commit, tokio_util::sync::CancellationToken::new(), &mut |_| {}).await.unwrap();
    b.run_container(&sleeper(&user, &unsigned)).await.unwrap();
    let inspect = b.inspect_images(std::slice::from_ref(&unsigned)).await.unwrap();
    let digested = !crate::org::signed::repo_digests(&inspect[0]).is_empty();
    let (backend, container) = (b.clone(), user.clone());
    let outcome = std::thread::spawn(move || {
        const LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["ghcr.io/contoso"], "requireSigned": true } }));
            let _windows = crate::org::allow::testing::set(None);
            let (target, _pool) = Target::new(backend, 1).await.expect("the endpoint reaches the engine");
            let mut client = client(Ok(target)).await;
            let response = tokio::time::timeout(LIMIT, client.send_request(request(Method::GET, "/_ping", None))).await.expect("_ping answers").unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{kind:?}: a request the policy allows reaches the engine");
            // Read to the end, so the connection is free for the next request.
            tokio::time::timeout(LIMIT, response.into_body().collect()).await.expect("_ping's body ends").unwrap();
            let mut refused = vec![
                (request(Method::POST, "/v1.44/images%2Fcreate?fromImage=docker.io/library/alpine&tag=3.21", None), "encoded / or \\"),
                (
                    request(Method::POST, "/v1.44/images/create?fromImage=ghcr.io/contoso/app&tag=1&fromImage=docker.io/library/alpine", None),
                    "gives fromImage more than once",
                ),
                (request(Method::POST, &format!("/v1.44/containers/{container}%2Frestart"), None), "encoded / or \\"),
                (build(b"BZh91AY&SY\x00\x00\x00\x00".to_vec()), "compressed with bzip2"),
            ];
            if digested {
                // Its digest would go to cosign, which this test doesn't download.
                eprintln!("{kind:?} gives an image committed here a digest; the restart check is in the unit tests");
            } else {
                refused.push((request(Method::POST, &format!("/v1.44/containers/{container}/restart"), None), "registries.requireSigned"));
            }
            for (req, said) in refused {
                let path = req.uri().to_string();
                tokio::time::timeout(LIMIT, client.ready()).await.unwrap_or_else(|_| panic!("{kind:?} {path}: the connection stayed busy")).unwrap();
                let response = tokio::time::timeout(LIMIT, client.send_request(req)).await.unwrap_or_else(|_| panic!("{kind:?} {path}: no answer")).unwrap();
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{kind:?} {path}");
                let message =
                    tokio::time::timeout(LIMIT, json_of(response)).await.unwrap_or_else(|_| panic!("{kind:?} {path}: the answer didn't end"))["message"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                assert!(message.contains(said), "{kind:?} {path}: {message}");
                eprintln!("{kind:?} {path}: refused");
            }
        });
        // The endpoint's tasks hold the engine's connections; they go with the runtime, without waiting on them.
        runtime.shutdown_timeout(std::time::Duration::from_secs(10));
    })
    .join();
    for name in [&user, &source] {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
    let _ = b.remove(ObjectType::Image, &unsigned, true).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
