//! One Docker client connection: an HTTP/1.1 server whose requests go to the engine's daemon over
//! one upstream connection, with upgrades (attach, exec, BuildKit sessions) joined byte for byte.
//! Engine-specific handlers (`wslc`, `wsl`) see each request first and pass on what they don't
//! need to change.

use std::{collections::HashMap, convert::Infallible, sync::Arc};

use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Empty, Full, Limited, combinators::BoxBody};
use hyper::{body::Incoming, client::conn::http1::SendRequest, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use super::Target;

pub type Body = BoxBody<Bytes, hyper::Error>;

/// Request and response bodies Quayside reads itself (create requests, inspect results) are small;
/// anything bigger is refused rather than held in memory.
const MAX_JSON: usize = 16 << 20;

pub fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into()).map_err(|never| match never {}).boxed()
}

pub fn empty_body() -> Body {
    Empty::new().map_err(|never| match never {}).boxed()
}

pub fn json(status: StatusCode, value: &Value) -> Response<Body> {
    let mut response = Response::new(full(serde_json::to_vec(value).unwrap_or_default()));
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().expect("static header"));
    response
}

/// An error the way the Docker daemon words them, so clients print the message.
pub fn error(status: StatusCode, message: impl Into<String>) -> Response<Body> {
    json(status, &json!({ "message": message.into() }))
}

pub fn status(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(empty_body());
    *response.status_mut() = status;
    response
}

/// One client connection and its upstream connection to the daemon.
pub struct Conn {
    pub target: Result<Arc<Target>, String>,
    /// The WSL distro the client runs in, when it came through Quayside's WSL bridge.
    pub origin: Option<String>,
    /// A Docker client's connection to Quayside's endpoint: its requests wake a resting engine and
    /// keep it in use (Resource saver). Quayside's own connections do neither.
    client: bool,
    /// What the Tests page knows about the client: its test session and process.
    pub tests: crate::testsessions::Client,
    upstream: tokio::sync::Mutex<Option<SendRequest<Body>>>,
}

impl Conn {
    pub fn new(target: Result<Arc<Target>, String>) -> Arc<Self> {
        Self::from_distro(target, None)
    }

    pub fn from_distro(target: Result<Arc<Target>, String>, origin: Option<String>) -> Arc<Self> {
        Arc::new(Self { target, origin, client: false, tests: Default::default(), upstream: tokio::sync::Mutex::new(None) })
    }

    fn client(target: Result<Arc<Target>, String>, origin: Option<String>) -> Arc<Self> {
        Arc::new(Self { target, origin, client: true, tests: Default::default(), upstream: tokio::sync::Mutex::new(None) })
    }

    async fn ready_sender<'a>(&self, slot: &'a mut Option<SendRequest<Body>>) -> Result<&'a mut SendRequest<Body>, String> {
        let healthy = match slot.as_mut() {
            Some(sender) => sender.ready().await.is_ok(),
            None => false,
        };
        if !healthy {
            let target = self.target.as_ref().map_err(Clone::clone)?;
            let io = target.connect.take().await.map_err(|e| e.to_string())?;
            let (mut sender, connection) = hyper::client::conn::http1::Builder::new().handshake(TokioIo::new(io)).await.map_err(|e| e.to_string())?;
            tokio::spawn(async move {
                let _ = connection.with_upgrades().await;
            });
            sender.ready().await.map_err(|e| e.to_string())?;
            *slot = Some(sender);
        }
        Ok(slot.as_mut().expect("set above"))
    }

    /// Sends a request to the daemon. A `101 Switching Protocols` answer joins the client's
    /// upgraded connection to the daemon's, and that upstream connection isn't reused.
    pub async fn send(&self, req: Request<Body>, client_upgrade: Option<OnUpgrade>) -> Result<Response<Body>, String> {
        let mut slot = self.upstream.lock().await;
        let sender = self.ready_sender(&mut slot).await?;
        let mut response = sender.send_request(req).await.map_err(|e| e.to_string())?;
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            *slot = None;
            if let Some(client) = client_upgrade {
                let upstream = hyper::upgrade::on(&mut response);
                tokio::spawn(async move {
                    if let (Ok(client), Ok(upstream)) = (client.await, upstream.await) {
                        join(TokioIo::new(client), TokioIo::new(upstream)).await;
                    }
                });
            }
        }
        Ok(response.map(BodyExt::boxed))
    }

    /// Passes a client request on unchanged.
    pub async fn forward(&self, mut req: Request<Incoming>) -> Response<Body> {
        let upgrade = wants_upgrade(req.headers()).then(|| hyper::upgrade::on(&mut req));
        unreachable_engine(self.send(req.map(BodyExt::boxed), upgrade).await)
    }

    /// A request Quayside makes itself on this connection, answered as JSON.
    pub async fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<(StatusCode, Value), String> {
        let mut builder = Request::builder().method(method).uri(path).header(header::HOST, "docker");
        let body = match body {
            Some(v) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                full(serde_json::to_vec(v).unwrap_or_default())
            }
            None => empty_body(),
        };
        let req = builder.body(body).map_err(|e| e.to_string())?;
        let response = self.send(req, None).await?;
        let status = response.status();
        let bytes = read_limited(response.into_body()).await?;
        let value = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap_or(Value::Null) };
        Ok((status, value))
    }
}

fn unreachable_engine(result: Result<Response<Body>, String>) -> Response<Body> {
    result.unwrap_or_else(|e| error(StatusCode::BAD_GATEWAY, format!("Quayside couldn't reach the engine's API: {e}")))
}

/// Joins an upgraded client connection to the daemon's. Input that ends is passed on as a
/// half-close; when the daemon's output ends, the client's connection closes completely,
/// because a named pipe has no half-close and that's how clients on one see the end of a stream.
async fn join<C, U>(client: C, upstream: U)
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt;
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut upstream_read, mut upstream_write) = tokio::io::split(upstream);
    let input = async {
        let _ = tokio::io::copy(&mut client_read, &mut upstream_write).await;
        let _ = upstream_write.shutdown().await;
        std::future::pending::<()>().await
    };
    let output = async {
        let _ = tokio::io::copy(&mut upstream_read, &mut client_write).await;
        let _ = client_write.flush().await;
    };
    tokio::select! {
        () = output => {}
        () = input => {}
    }
}

/// Whether the client asks to take over the connection (attach, exec start, BuildKit's session).
pub fn wants_upgrade(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONNECTION).iter().filter_map(|v| v.to_str().ok()).any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")))
}

pub async fn read_limited<B>(body: B) -> Result<Bytes, String>
where
    B: hyper::body::Body,
    B::Error: std::fmt::Display + Send + Sync + 'static,
    Box<dyn std::error::Error + Send + Sync>: From<B::Error>,
{
    Limited::new(body, MAX_JSON).collect().await.map(|c| c.to_bytes()).map_err(|e| e.to_string())
}

/// Reads a client's JSON body; `Err` is the response to send back.
pub async fn read_json(body: Incoming) -> Result<Value, Response<Body>> {
    let bytes = read_limited(body).await.map_err(|e| error(StatusCode::BAD_REQUEST, format!("Quayside couldn't read the request: {e}")))?;
    if bytes.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_slice(&bytes).map_err(|e| error(StatusCode::BAD_REQUEST, format!("The request isn't valid JSON: {e}")))
}

/// Forwards a request and hands its JSON answer to `rewrite` before passing it back.
/// Forwards a request and reads a successful JSON answer; anything else comes back unchanged.
pub async fn forward_json(conn: &Conn, req: Request<Incoming>) -> Result<(http::response::Parts, Value), Response<Body>> {
    let response = conn.forward(req).await;
    let is_json = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"));
    if !response.status().is_success() || !is_json {
        return Err(response);
    }
    let (parts, body) = response.into_parts();
    let bytes = match read_limited(body).await {
        Ok(bytes) => bytes,
        Err(e) => return Err(error(StatusCode::BAD_GATEWAY, format!("The engine's answer couldn't be read: {e}"))),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => Ok((parts, value)),
        Err(_) => Err(Response::from_parts(parts, full(bytes))),
    }
}

/// A JSON answer with the engine's status and headers, and a new body.
pub fn json_parts(mut parts: http::response::Parts, value: &Value) -> Response<Body> {
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Response::from_parts(parts, full(serde_json::to_vec(value).unwrap_or_default()))
}

/// The path without its API version: `/v1.44/containers/json` → `/containers/json`.
pub fn api_path(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("/v")
        && let Some(slash) = rest.find('/')
        && slash > 0
        && rest[..slash].chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return &rest[slash..];
    }
    path
}

/// The path's segments, percent-decoded.
pub fn segments(path: &str) -> Vec<String> {
    api_path(path).trim_matches('/').split('/').filter(|s| !s.is_empty()).map(decode).collect()
}

pub fn query(req_query: Option<&str>) -> HashMap<String, String> {
    req_query
        .unwrap_or_default()
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// Every value of a key that may repeat, like a build's `t=a&t=b`.
pub fn query_all(req_query: Option<&str>, key: &str) -> Vec<String> {
    req_query
        .unwrap_or_default()
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(k, _)| decode(k) == key)
        .map(|(_, v)| decode(v))
        .filter(|v| !v.is_empty())
        .collect()
}

fn decode(raw: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => match (bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
                (Some(hi), Some(lo)) => {
                    out.push(hi << 4 | lo);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Truthy query values the way the daemon reads them (`1`, `true`, `True`).
pub fn flag(query: &HashMap<String, String>, key: &str) -> bool {
    query.get(key).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// A stable name for a request in Diagnostics, with names and IDs replaced.
pub fn operation(method: &Method, path: &str) -> String {
    let segs: Vec<&str> = api_path(path).trim_matches('/').split('/').collect();
    let shape = match segs.as_slice() {
        ["containers" | "networks" | "volumes" | "exec", id, rest @ ..] if !matches!(*id, "json" | "create" | "prune") => {
            format!("/{}/{{id}}{}", segs[0], rest.iter().map(|s| format!("/{s}")).collect::<String>())
        }
        ["images", "json" | "create" | "load" | "search" | "prune" | "get"] => format!("/images/{}", segs[1]),
        ["images", .., last @ ("json" | "history" | "push" | "tag" | "get")] if segs.len() > 2 => format!("/images/{{name}}/{last}"),
        ["images", _, ..] if *method == Method::DELETE => "/images/{name}".into(),
        ["distribution", .., "json"] => "/distribution/{name}/json".into(),
        _ => format!("/{}", segs.join("/")),
    };
    format!("{method} {shape}")
}

/// Serves one client connection until it closes.
pub async fn serve<S>(stream: S, conn: Arc<Conn>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |req: Request<Incoming>| {
        let conn = conn.clone();
        async move { Ok::<_, Infallible>(handle(conn, req).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).with_upgrades().await;
}

/// How a client connection opens.
pub enum Opening {
    /// With the WSL bridge's preamble, naming the distro the client runs in.
    Distro(String),
    /// Straight into a request, whose first byte was read to tell.
    Request(u8),
    /// Closed, or a preamble that isn't one.
    Closed,
}

/// Reads how a connection opens (`quayside_wsl_relay::proto::ORIGIN_MAGIC`).
pub async fn opening<S: AsyncRead + Unpin>(stream: &mut S) -> Opening {
    use tokio::io::AsyncReadExt;
    let mut first = [0u8; 1];
    match stream.read(&mut first).await {
        Ok(1) if first[0] == quayside_wsl_relay::proto::ORIGIN_MAGIC[0] => {}
        Ok(1) => return Opening::Request(first[0]),
        _ => return Opening::Closed,
    }
    let mut head = [0u8; 5];
    if stream.read_exact(&mut head).await.is_err() || head[..4] != quayside_wsl_relay::proto::ORIGIN_MAGIC[1..] {
        return Opening::Closed;
    }
    let mut name = vec![0u8; usize::from(head[4])];
    if stream.read_exact(&mut name).await.is_err() {
        return Opening::Closed;
    }
    match String::from_utf8(name) {
        Ok(name) if crate::distros::wsl::valid_name(&name) => Opening::Distro(name),
        _ => Opening::Closed,
    }
}

/// Serves a connection to Quayside's pipe, which the WSL bridge opens with the client's distro.
#[cfg(test)]
pub async fn serve_client<S>(stream: S, target: Result<Arc<Target>, String>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_client_from(stream, target, None).await
}

/// `serve_client` for a client whose process Quayside knows, for the Tests page.
pub async fn serve_client_from<S>(mut stream: S, target: Result<Arc<Target>, String>, pid: Option<u32>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    use tokio::io::AsyncReadExt;
    match opening(&mut stream).await {
        Opening::Distro(distro) => serve(stream, Conn::client(target, Some(distro))).await,
        // The byte read to tell goes back in front of the rest.
        Opening::Request(first) => {
            let conn = Conn::client(target, None);
            conn.tests.set_pid(pid);
            let (reader, writer) = tokio::io::split(stream);
            serve(tokio::io::join(std::io::Cursor::new([first]).chain(reader), writer), conn).await;
        }
        Opening::Closed => {}
    }
}

/// A response body that keeps the engine in use until it's all sent, or the client goes.
struct Held {
    body: Body,
    _busy: crate::saver::Busy,
}

impl hyper::body::Body for Held {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, hyper::Error>>> {
        hyper::body::Body::poll_frame(std::pin::Pin::new(&mut self.body), cx)
    }

    fn is_end_stream(&self) -> bool {
        hyper::body::Body::is_end_stream(&self.body)
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        hyper::body::Body::size_hint(&self.body)
    }
}

/// Resource saver's part in a client's request: it wakes a resting engine, waiting up to 30
/// seconds, and keeps the engine in use until the answer is sent. Following events doesn't keep it
/// in use: editors and other tools follow them for hours, only to hear about changes. With the
/// saver off this holds nothing.
async fn awake_for<B>(req: &Request<B>) -> Result<Option<crate::saver::Busy>, Response<Body>> {
    if !crate::saver::on() {
        return Ok(None);
    }
    if crate::saver::resting_now() {
        let client = req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).and_then(crate::saver::client_from_agent);
        if let Err(why) = crate::saver::wake_for(crate::saver::Waker::Client(client), crate::saver::CLIENT_WAIT).await {
            return Err(error(StatusCode::SERVICE_UNAVAILABLE, why));
        }
    }
    if api_path(req.uri().path()) == "/events" {
        crate::saver::touch();
        return Ok(None);
    }
    Ok(crate::saver::request())
}

/// The W3C trace context header a client's tracing library adds, such as OpenTelemetry's.
const TRACEPARENT: &str = "traceparent";

async fn handle(conn: Arc<Conn>, req: Request<Incoming>) -> Response<Body> {
    // A request carrying the client's trace context is a span in that trace, under the client's
    // span, so a collector shows it, and the engine commands it causes, inside the test or program
    // that sent it. A missing or malformed header starts a trace of its own. The headers reach the
    // engine as they came, `tracestate` included.
    let scope = crate::telemetry::Scope::continuing(req.headers().get(TRACEPARENT).and_then(|v| v.to_str().ok()));
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    // Boxed, so the connection's future holds a pointer to the request's work rather than all of it.
    let (response, busy) = scope.run(Box::pin(answer(&conn, req))).await;
    super::record(&scope, &method, &path, response.status());
    if !matches!(method, Method::GET | Method::HEAD)
        && let Ok(target) = &conn.target
    {
        target.cli.changed();
    }
    match busy {
        Some(busy) => response.map(|body| Held { body, _busy: busy }.boxed()),
        None => response,
    }
}

/// Everything one request does, inside its scope: the policy's screen, waking a resting engine,
/// the Tests page's hook, and the engine's answer. Also returns what keeps the engine in use.
async fn answer(conn: &Conn, req: Request<Incoming>) -> (Response<Body>, Option<crate::saver::Busy>) {
    use crate::org::dockerapi::Screened;
    // The organization's policy sees each request first, so one it refuses never wakes a resting
    // engine: registries it leaves out (`org::dockerapi`). Then Resource saver wakes the engine.
    let screened = match conn.target.as_ref() {
        Ok(target) => crate::org::dockerapi::screen(target.kind, req).await,
        Err(_) => Screened::Pass(req),
    };
    let busy = match &screened {
        Screened::Pass(req) if conn.client => awake_for(req).await,
        Screened::Send(req) if conn.client => awake_for(req).await,
        _ => Ok(None),
    };
    let busy = match busy {
        Ok(busy) => busy,
        Err(refused) => return (refused, None),
    };
    // Testcontainers' requests, for the Tests page: read before the engine sees them, and held back
    // while Keep Containers keeps their session. One the policy refused never reaches the engine.
    let engine = conn.target.as_ref().ok().map(|t| t.kind);
    let seen = match &screened {
        Screened::Pass(req) => crate::testsessions::seen(&conn.tests, conn.origin.as_deref(), engine, req),
        Screened::Send(req) => crate::testsessions::seen(&conn.tests, conn.origin.as_deref(), engine, req),
        Screened::Answer(_) => None,
    };
    if let Some(seen) = &seen {
        seen.hold().await;
    }
    let response = match conn.target.clone() {
        Err(reason) => error(StatusCode::SERVICE_UNAVAILABLE, reason),
        Ok(target) => match screened {
            Screened::Answer(refused) => refused,
            Screened::Send(read) => unreachable_engine(conn.send(read, None).await),
            // Images the policy requires to be signed are checked once the engine is awake
            // to say which image a container runs.
            Screened::Pass(req) => match crate::org::dockerapi::screen_start(conn, target.kind, req).await {
                Screened::Answer(refused) => refused,
                Screened::Send(read) => unreachable_engine(conn.send(read, None).await),
                Screened::Pass(req) => match target.handler {
                    super::Handler::Wslc => super::wslc::handle(conn, &target, req).await,
                    super::Handler::DockerInWsl => super::wsl::handle(conn, req, true).await,
                    super::Handler::Apple => super::apple::handle(&target, req).await,
                    super::Handler::Pass if target.kind == crate::engine::model::EngineKind::Docker => super::wsl::handle(conn, req, false).await,
                    super::Handler::Pass if target.kind == crate::engine::model::EngineKind::Podman => super::podman::handle(conn, req).await,
                    super::Handler::Pass => conn.forward(req).await,
                },
            },
        },
    };
    let response = match seen {
        Some(seen) => seen.done(&conn.tests, response).await,
        None => response,
    };
    (response, busy)
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn a_connection_opens_with_the_bridges_distro_or_straight_into_a_request() {
        let (mut client, mut server) = tokio::io::duplex(256);
        client.write_all(&quayside_wsl_relay::proto::origin("Ubuntu-24.04").unwrap()).await.unwrap();
        client.write_all(b"GET /_ping HTTP/1.1\r\n").await.unwrap();
        assert!(matches!(opening(&mut server).await, Opening::Distro(d) if d == "Ubuntu-24.04"));
        let mut rest = [0u8; 4];
        server.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"GET ", "the request follows untouched");

        let (mut client, mut server) = tokio::io::duplex(256);
        client.write_all(b"GET /_ping").await.unwrap();
        assert!(matches!(opening(&mut server).await, Opening::Request(b'G')));

        // A name that reads as an option isn't a distro's.
        let (mut client, mut server) = tokio::io::duplex(256);
        client.write_all(b"\0QSWD\x04-all").await.unwrap();
        assert!(matches!(opening(&mut server).await, Opening::Closed));
        let (mut client, mut server) = tokio::io::duplex(256);
        client.write_all(b"\0HTTP").await.unwrap();
        drop(client);
        assert!(matches!(opening(&mut server).await, Opening::Closed));
    }

    #[test]
    fn versions_come_off_the_path() {
        assert_eq!(api_path("/v1.44/containers/json"), "/containers/json");
        assert_eq!(api_path("/v1.51/_ping"), "/_ping");
        assert_eq!(api_path("/_ping"), "/_ping");
        assert_eq!(api_path("/volumes/v1/x"), "/volumes/v1/x");
        assert_eq!(segments("/v1.44/images/docker.io%2Flibrary%2Fnginx/json"), vec!["images", "docker.io/library/nginx", "json"]);
    }

    #[test]
    fn queries_decode() {
        let q = query(Some("name=web-1&filters=%7B%22label%22%3A%5B%22a%3Db%22%5D%7D&force=1&t=10"));
        assert_eq!(q["name"], "web-1");
        assert_eq!(q["filters"], r#"{"label":["a=b"]}"#);
        assert!(flag(&q, "force"));
        assert!(!flag(&q, "v"));
        assert_eq!(query(Some("a=%")).get("a").map(String::as_str), Some("%"));
    }

    #[test]
    fn operations_hide_names() {
        assert_eq!(operation(&Method::POST, "/v1.44/containers/abc123/start"), "POST /containers/{id}/start");
        assert_eq!(operation(&Method::GET, "/v1.44/containers/json"), "GET /containers/json");
        assert_eq!(operation(&Method::POST, "/v1.44/containers/create"), "POST /containers/create");
        assert_eq!(operation(&Method::GET, "/v1.44/images/ghcr.io/me/app:1/json"), "GET /images/{name}/json");
        assert_eq!(operation(&Method::POST, "/v1.44/images/create"), "POST /images/create");
        assert_eq!(operation(&Method::DELETE, "/v1.44/images/nginx:1"), "DELETE /images/{name}");
        assert_eq!(operation(&Method::POST, "/v1.44/exec/9f/start"), "POST /exec/{id}/start");
    }

    #[test]
    fn upgrades_are_recognized() {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONNECTION, "keep-alive, Upgrade".parse().unwrap());
        assert!(wants_upgrade(&headers));
        headers.insert(header::CONNECTION, "close".parse().unwrap());
        assert!(!wants_upgrade(&headers));
    }
}
