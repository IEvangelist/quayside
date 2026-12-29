//! The reverse proxy behind local names. It listens on this computer's loopback addresses only,
//! 127.0.0.1 and [::1], and sends each request to the container port its name routes to, on
//! loopback too, so it never forwards anywhere else.
//!
//! - HTTP on port 80, else 8080. Once this computer trusts the certificate authority, it answers
//!   with a redirect to HTTPS; before that it proxies, so names work either way.
//! - HTTPS on port 443, else 8443, with a certificate for each name made as it's asked for (SNI).
//!   HTTP/2 and HTTP/1.1 both, by ALPN. gRPC (HTTP/2 with an `application/grpc` body) goes to the
//!   container as HTTP/2 too; everything else goes as HTTP/1.1, which every dev server speaks.
//! - WebSockets and other HTTP/1.1 upgrades join byte for byte.
//!
//! A port counts as taken unless both loopback addresses take it: a browser that tries ::1 first
//! would reach whatever else holds [::1]:80. Where IPv6 loopback doesn't exist, 127.0.0.1 alone is
//! enough, since browsers don't try ::1 there. Nothing here runs a timer while idle.

use std::{
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Request, Response, StatusCode, Version, header};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::conn::auto,
};
use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpSocket},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;

use super::{
    ca,
    names::{self, Route, Table},
};
use crate::locks::RwLockExt;

pub type Body = BoxBody<Bytes, hyper::Error>;

/// How long a client has to finish its TLS handshake, and to send a request's headers.
const HANDSHAKE: Duration = Duration::from_secs(10);
const HEADERS: Duration = Duration::from_secs(30);
/// How long a container gets to accept a connection.
const CONNECT: Duration = Duration::from_secs(3);
/// The most connections served at once; past that, new ones are closed.
const MAX_CONNECTIONS: usize = 1024;
/// The most connections to one container kept open between requests.
const IDLE_PER_CONTAINER: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }
}

/// What every request reads: the routes, the certificate authority and where things listen. The
/// routes are swapped whole when they change.
pub struct Shared {
    table: RwLock<Arc<Table>>,
    pub resolver: Arc<ca::Resolver>,
    redirect: AtomicBool,
    http_port: AtomicU16,
    https_port: AtomicU16,
    /// Called when a name isn't known or its container doesn't answer, so the routes are read again.
    on_miss: Box<dyn Fn() + Send + Sync>,
    h1: Client<HttpConnector, Body>,
    h2c: Client<HttpConnector, Body>,
    /// Requests passed to containers since the proxy started.
    pub forwarded: AtomicU64,
}

impl Shared {
    pub fn new(resolver: Arc<ca::Resolver>, on_miss: Box<dyn Fn() + Send + Sync>) -> Arc<Shared> {
        let mut connector = HttpConnector::new();
        connector.set_nodelay(true);
        connector.set_connect_timeout(Some(CONNECT));
        // No idle timer: a container closes the connections it's done with, and a request that
        // finds one closed is sent again on a new one.
        let h1 = Client::builder(TokioExecutor::new())
            .set_host(false)
            .pool_idle_timeout(None::<Duration>)
            .pool_max_idle_per_host(IDLE_PER_CONTAINER)
            .build(connector.clone());
        let h2c = Client::builder(TokioExecutor::new()).http2_only(true).set_host(false).pool_idle_timeout(None::<Duration>).build(connector);
        Arc::new(Shared {
            table: RwLock::new(Arc::new(Table::default())),
            resolver,
            redirect: AtomicBool::new(false),
            http_port: AtomicU16::new(0),
            https_port: AtomicU16::new(0),
            on_miss,
            h1,
            h2c,
            forwarded: AtomicU64::new(0),
        })
    }

    pub fn table(&self) -> Arc<Table> {
        self.table.read_safe().clone()
    }

    pub fn set_table(&self, table: Table) {
        *self.table.write_safe() = Arc::new(table);
    }

    /// Plain HTTP answers with a redirect to HTTPS while this is on.
    pub fn set_redirect(&self, on: bool) {
        self.redirect.store(on, Ordering::Relaxed);
    }

    pub fn redirects(&self) -> bool {
        self.redirect.load(Ordering::Relaxed) && self.https_port.load(Ordering::Relaxed) != 0
    }

    pub fn set_ports(&self, http: Option<u16>, https: Option<u16>) {
        self.http_port.store(http.unwrap_or(0), Ordering::Relaxed);
        self.https_port.store(https.unwrap_or(0), Ordering::Relaxed);
    }

    /// The address that opens `name`: HTTPS once this computer trusts the authority, else HTTP,
    /// with the port when it isn't the usual one.
    pub fn url(&self, name: &str) -> Option<String> {
        url_for(name, self.redirects(), self.http_port.load(Ordering::Relaxed), self.https_port.load(Ordering::Relaxed))
    }
}

/// The address that opens `name` with these ports, preferring HTTPS when `https` says so. None
/// when nothing listens for the scheme it would need.
pub fn url_for(name: &str, https: bool, http_port: u16, https_port: u16) -> Option<String> {
    let name = name.strip_prefix("*.").unwrap_or(name);
    match (https, http_port, https_port) {
        (true, _, 443) | (false, 0, 443) => Some(format!("https://{name}/")),
        (true, _, port) | (false, 0, port) if port != 0 => Some(format!("https://{name}:{port}/")),
        (_, 80, _) => Some(format!("http://{name}/")),
        (_, 0, _) => None,
        (_, port, _) => Some(format!("http://{name}:{port}/")),
    }
}

// ───────────── Listening ─────────────

/// Why a port wasn't used.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Taken {
    /// Another program listens on it.
    InUse,
    /// Another program listens on it at [::1], where browsers try first.
    InUseIpv6,
    /// The system doesn't let Quayside listen there: Linux keeps ports below 1024 for programs
    /// given the right, and Windows refuses ports it reserved.
    NotAllowed,
    Failed,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub port: u16,
    pub taken: Taken,
    /// The system's own words.
    pub detail: String,
}

/// One listener's sockets: the port on 127.0.0.1, and on [::1] where IPv6 loopback exists.
pub struct Pair {
    pub port: u16,
    v4: TcpListener,
    v6: Option<TcpListener>,
}

impl Pair {
    pub fn ipv6(&self) -> bool {
        self.v6.is_some()
    }
}

/// Listens on one address, refusing a port any other socket already has, even one listening on
/// every interface (`SO_EXCLUSIVEADDRUSE` on Windows, where the default would share it).
fn bind_one(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = if addr.is_ipv4() { TcpSocket::new_v4()? } else { TcpSocket::new_v6()? };
    #[cfg(windows)]
    exclusive(&socket)?;
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    socket.listen(1024)
}

#[cfg(windows)]
fn exclusive(socket: &TcpSocket) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOCKET, SOL_SOCKET, setsockopt};
    let on: i32 = 1;
    // SAFETY: the socket is open for the length of the call, and `on` is a live i32 whose size is passed.
    let failed = unsafe { setsockopt(socket.as_raw_socket() as SOCKET, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&on as *const i32).cast(), 4) } != 0;
    if failed { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// IPv6 is off, or this computer has no ::1.
fn no_ipv6(e: &io::Error) -> bool {
    const EAFNOSUPPORT: [i32; 3] = [97, 47, 10047];
    e.kind() == io::ErrorKind::AddrNotAvailable || e.raw_os_error().is_some_and(|code| EAFNOSUPPORT.contains(&code))
}

fn taken(e: &io::Error) -> Taken {
    match e.kind() {
        io::ErrorKind::AddrInUse => Taken::InUse,
        io::ErrorKind::PermissionDenied => Taken::NotAllowed,
        _ => Taken::Failed,
    }
}

/// Takes the first of `ports` that both loopback addresses can listen on. 0 is any free port.
pub fn bind_pair(ports: &[u16]) -> (Option<Pair>, Vec<Skipped>) {
    let mut skipped = Vec::new();
    for &wanted in ports {
        let v4 = match bind_one(SocketAddr::from((Ipv4Addr::LOCALHOST, wanted))) {
            Ok(l) => l,
            Err(e) => {
                skipped.push(Skipped { port: wanted, taken: taken(&e), detail: e.to_string() });
                continue;
            }
        };
        let Ok(port) = v4.local_addr().map(|a| a.port()) else { continue };
        let v6 = match bind_one(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
            Ok(l) => Some(l),
            Err(e) if no_ipv6(&e) => None,
            // 127.0.0.1 took it, so the system allows the port: something else has [::1].
            Err(e) => {
                skipped.push(Skipped { port, taken: Taken::InUseIpv6, detail: e.to_string() });
                continue;
            }
        };
        return (Some(Pair { port, v4, v6 }), skipped);
    }
    (None, skipped)
}

/// The rustls settings for the HTTPS listener: each name's certificate from `resolver`, and
/// HTTP/2 or HTTP/1.1 by ALPN.
pub fn tls_config(resolver: Arc<ca::Resolver>) -> Result<Arc<rustls::ServerConfig>, String> {
    let mut config = rustls::ServerConfig::builder_with_provider(crate::http::inspect::provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Serves `pair` until `cancel`: plain HTTP, or HTTPS with `tls`.
pub fn serve(pair: Pair, shared: Arc<Shared>, tls: Option<Arc<rustls::ServerConfig>>, cancel: CancellationToken) {
    let scheme = if tls.is_some() { Scheme::Https } else { Scheme::Http };
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    for listener in std::iter::once(pair.v4).chain(pair.v6) {
        tokio::spawn(accept_loop(listener, scheme, shared.clone(), acceptor.clone(), limit.clone(), cancel.clone()));
    }
}

async fn accept_loop(
    listener: TcpListener,
    scheme: Scheme,
    shared: Arc<Shared>,
    tls: Option<tokio_rustls::TlsAcceptor>,
    limit: Arc<Semaphore>,
    cancel: CancellationToken,
) {
    loop {
        let (stream, peer) = tokio::select! {
            () = cancel.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                // Out of sockets or a connection reset before it was taken: the next one may do.
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let Ok(permit) = limit.clone().try_acquire_owned() else { continue };
        let _ = stream.set_nodelay(true);
        let (shared, tls, cancel) = (shared.clone(), tls.clone(), cancel.clone());
        tokio::spawn(async move {
            let _permit = permit;
            match tls {
                Some(acceptor) => {
                    if let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(stream)).await {
                        connection(stream, peer, scheme, shared, cancel).await;
                    }
                }
                None => connection(stream, peer, scheme, shared, cancel).await,
            }
        });
    }
}

async fn connection<S>(io: S, peer: SocketAddr, scheme: Scheme, shared: Arc<Shared>, cancel: CancellationToken)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |req: Request<Incoming>| {
        let shared = shared.clone();
        async move { Ok::<_, Infallible>(handle(&shared, scheme, peer, req).await) }
    });
    let mut builder = auto::Builder::new(TokioExecutor::new());
    builder.http1().timer(TokioTimer::new()).header_read_timeout(HEADERS);
    let served = builder.serve_connection_with_upgrades(TokioIo::new(io), service);
    tokio::select! {
        _ = served => {}
        () = cancel.cancelled() => {}
    }
}

// ───────────── Requests ─────────────

/// The host a request is for, lowercase, without its port or a trailing dot.
fn host_of(req: &Request<Incoming>) -> Option<String> {
    let host = match req.uri().host() {
        Some(host) => host.to_string(),
        None => {
            let value = req.headers().get(header::HOST)?.to_str().ok()?;
            value.parse::<http::uri::Authority>().ok()?.host().to_string()
        }
    };
    Some(host.trim_end_matches('.').to_ascii_lowercase())
}

/// Whether `host` means this computer itself: `localhost` or an IP address.
fn is_self(host: &str) -> bool {
    host == "localhost" || host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
}

async fn handle(shared: &Shared, scheme: Scheme, peer: SocketAddr, req: Request<Incoming>) -> Response<Body> {
    let Some(host) = host_of(&req).filter(|h| !h.is_empty()) else { return index(shared) };
    if is_self(&host) {
        return index(shared);
    }
    if !names::is_local(&host) {
        // A page on the internet can point a name of its own at 127.0.0.1; only .localhost names route.
        return page(
            StatusCode::MISDIRECTED_REQUEST,
            &format!("{} isn't a local name", escape(&host)),
            "<p>Quayside answers only for names under <code>.localhost</code>.</p>",
        );
    }
    if scheme == Scheme::Http && shared.redirects() {
        return redirect(shared, &host, &req);
    }
    let table = shared.table();
    match table.lookup(&host).cloned() {
        Some(route) => forward(shared, scheme, peer, &host, route, req).await,
        None => {
            (shared.on_miss)();
            not_found(shared, &host, &table)
        }
    }
}

fn redirect(shared: &Shared, host: &str, req: &Request<Incoming>) -> Response<Body> {
    let port = shared.https_port.load(Ordering::Relaxed);
    let at = if port == 443 { String::new() } else { format!(":{port}") };
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    let location = format!("https://{host}{at}{path}");
    let mut response = Response::new(empty());
    // Temporary, so a browser doesn't keep it once the ports or the trust change.
    *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Headers that belong to one connection, not to the message, plus any the `Connection` header names.
const HOP_BY_HOP: [&str; 8] =
    ["connection", "keep-alive", "proxy-connection", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding"];

fn strip_hop_by_hop(headers: &mut HeaderMap, upgrading: bool) {
    let named: Vec<String> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty() && t != "upgrade")
        .collect();
    let keep_trailers = headers.get(header::TE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("trailers"));
    for name in HOP_BY_HOP.iter().copied().chain(named.iter().map(String::as_str)) {
        if upgrading && name == "connection" {
            continue;
        }
        if name == "te" && keep_trailers {
            continue;
        }
        headers.remove(name);
    }
    if upgrading {
        headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    } else {
        headers.remove(header::UPGRADE);
    }
}

fn wants_upgrade(req: &Request<Incoming>) -> bool {
    req.version() == Version::HTTP_11
        && req.headers().contains_key(header::UPGRADE)
        && req
            .headers()
            .get_all(header::CONNECTION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")))
}

async fn forward(shared: &Shared, scheme: Scheme, peer: SocketAddr, host: &str, route: Route, mut req: Request<Incoming>) -> Response<Body> {
    let upgrading = wants_upgrade(&req);
    let client_upgrade = upgrading.then(|| hyper::upgrade::on(&mut req));
    let grpc = req.version() == Version::HTTP_2
        && req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/grpc"));
    let (mut parts, body) = req.into_parts();
    // What the browser asked for, port and all: a dev server builds its own links from it.
    let asked = parts
        .headers
        .get(header::HOST)
        .cloned()
        .or_else(|| parts.uri.authority().and_then(|a| HeaderValue::from_str(a.as_str()).ok()))
        .unwrap_or_else(|| HeaderValue::from_str(host).unwrap_or(HeaderValue::from_static("localhost")));
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    parts.uri = match format!("http://{}{path}", route.upstream).parse() {
        Ok(uri) => uri,
        Err(_) => return page(StatusCode::BAD_REQUEST, "That address isn't one Quayside can pass on", ""),
    };
    parts.version = if grpc { Version::HTTP_2 } else { Version::HTTP_11 };
    strip_hop_by_hop(&mut parts.headers, upgrading);
    if grpc {
        parts.headers.remove(header::HOST);
    } else {
        parts.headers.insert(header::HOST, asked.clone());
    }
    let forwarded_for = match parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        Some(before) => format!("{before}, {}", peer.ip()),
        None => peer.ip().to_string(),
    };
    if let Ok(value) = HeaderValue::from_str(&forwarded_for) {
        parts.headers.insert("x-forwarded-for", value);
    }
    parts.headers.insert("x-forwarded-proto", HeaderValue::from_static(scheme.as_str()));
    parts.headers.insert("x-forwarded-host", asked);
    let client = if grpc { &shared.h2c } else { &shared.h1 };
    shared.forwarded.fetch_add(1, Ordering::Relaxed);
    let mut response = match client.request(Request::from_parts(parts, body.boxed())).await {
        Ok(response) => response,
        Err(e) => {
            (shared.on_miss)();
            return unreachable(host, &route, &e);
        }
    };
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        if let Some(client_upgrade) = client_upgrade {
            let upstream = hyper::upgrade::on(&mut response);
            tokio::spawn(async move {
                if let (Ok(client), Ok(upstream)) = (client_upgrade.await, upstream.await) {
                    let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(client), &mut TokioIo::new(upstream)).await;
                }
            });
        }
        return response.map(BodyExt::boxed);
    }
    strip_hop_by_hop(response.headers_mut(), false);
    response.map(BodyExt::boxed)
}

// ───────────── Pages ─────────────

fn empty() -> Body {
    Full::new(Bytes::new()).map_err(|never| match never {}).boxed()
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:3rem auto;max-width:42rem;padding:0 1.5rem;color:#1f2328;background:#fff}\
h1{font-size:1.375rem;margin:0 0 1rem}code,a.name{font-family:ui-monospace,Cascadia Mono,monospace}ul{padding-left:1.25rem}li{margin:.25rem 0}\
a{color:#0b57d0}p.small{color:#59636e;font-size:13px}@media (prefers-color-scheme:dark){body{color:#e6edf3;background:#111418}a{color:#7cb3ff}p.small{color:#9aa4ae}}";

/// A small page a browser shows: the title, and `body` as HTML already escaped.
fn page(status: StatusCode, title: &str, body: &str) -> Response<Body> {
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title><style>{STYLE}</style></head><body><h1>{title}</h1>{body}<p class=\"small\">Quayside local domains</p></body></html>"
    );
    let mut response = Response::new(Full::new(Bytes::from(html)).map_err(|never| match never {}).boxed());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'"));
    response
}

/// The names as a list of links, each with where it goes.
fn listing(shared: &Shared, table: &Table) -> String {
    if table.routes.is_empty() {
        return "<p>No container has a name yet. A running container that publishes a web port gets one: <code>&lt;service&gt;.&lt;app&gt;.localhost</code> for a service in an app, <code>&lt;container&gt;.localhost</code> for any container, and the names in a <code>dev.quayside.domain</code> label.</p>".into();
    }
    let items: String = table
        .routes
        .iter()
        .map(|r| {
            let name = escape(&r.name);
            let to = format!("{}, port {}", escape(&r.container), r.container_port);
            match shared.url(&r.name).filter(|_| !r.name.starts_with("*.")) {
                Some(url) => format!("<li><a class=\"name\" href=\"{}\">{name}</a> goes to {to}</li>", escape(&url)),
                None => format!("<li><code>{name}</code> goes to {to}</li>"),
            }
        })
        .collect();
    format!("<ul>{items}</ul>")
}

fn index(shared: &Shared) -> Response<Body> {
    let table = shared.table();
    page(StatusCode::OK, "Quayside local domains", &format!("<p>Each name opens a container on this computer.</p>{}", listing(shared, &table)))
}

fn not_found(shared: &Shared, host: &str, table: &Table) -> Response<Body> {
    let others = if table.routes.is_empty() { listing(shared, table) } else { format!("<p>These names do:</p>{}", listing(shared, table)) };
    page(StatusCode::NOT_FOUND, &format!("No container answers to {}", escape(host)), &others)
}

fn unreachable(host: &str, route: &Route, e: &hyper_util::client::legacy::Error) -> Response<Body> {
    let refused = e.is_connect();
    let body = format!(
        "<p>{} goes to <code>{}</code>, port {}, at <code>localhost:{}</code>, and {}</p><p>If it's starting, try again in a moment. Its logs in Quayside say what it's doing.</p>",
        escape(host),
        escape(&route.container),
        route.container_port,
        route.host_port,
        if refused { "nothing accepted the connection." } else { "the connection closed before an answer came." }
    );
    page(StatusCode::BAD_GATEWAY, &format!("{} isn't answering", escape(&route.container)), &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_prefer_https_once_trusted_and_name_unusual_ports() {
        assert_eq!(url_for("web.shop.localhost", true, 80, 443).as_deref(), Some("https://web.shop.localhost/"));
        assert_eq!(url_for("web.shop.localhost", false, 80, 443).as_deref(), Some("http://web.shop.localhost/"));
        assert_eq!(url_for("web.shop.localhost", false, 8080, 8443).as_deref(), Some("http://web.shop.localhost:8080/"));
        assert_eq!(url_for("web.shop.localhost", true, 8080, 8443).as_deref(), Some("https://web.shop.localhost:8443/"));
        assert_eq!(url_for("web.shop.localhost", false, 0, 443).as_deref(), Some("https://web.shop.localhost/"), "only HTTPS listens");
        assert_eq!(url_for("*.docs.localhost", false, 80, 0).as_deref(), Some("http://docs.localhost/"));
        assert_eq!(url_for("web.localhost", false, 0, 0), None);
    }

    #[test]
    fn connection_headers_stay_with_their_connection() {
        let mut headers = HeaderMap::new();
        for (k, v) in [
            ("connection", "keep-alive, x-private"),
            ("keep-alive", "timeout=5"),
            ("x-private", "1"),
            ("te", "trailers"),
            ("upgrade", "h2c"),
            ("accept", "*/*"),
        ] {
            headers.append(k, HeaderValue::from_static(v));
        }
        strip_hop_by_hop(&mut headers, false);
        let mut left: Vec<&str> = headers.keys().map(|k| k.as_str()).collect();
        left.sort_unstable();
        assert_eq!(left, ["accept", "te"], "te: trailers stays for gRPC");

        let mut upgrade = HeaderMap::new();
        upgrade.insert("connection", HeaderValue::from_static("Upgrade"));
        upgrade.insert("upgrade", HeaderValue::from_static("websocket"));
        upgrade.insert("sec-websocket-key", HeaderValue::from_static("x"));
        strip_hop_by_hop(&mut upgrade, true);
        assert_eq!(upgrade.get("connection").unwrap(), "upgrade");
        assert_eq!(upgrade.get("upgrade").unwrap(), "websocket");
    }

    #[test]
    fn pages_escape_what_containers_name() {
        assert_eq!(escape("<script>\"x\"&'y'"), "&lt;script&gt;&quot;x&quot;&amp;&#39;y&#39;");
        assert!(is_self("localhost") && is_self("127.0.0.1") && is_self("[::1]") && is_self("::1"));
        assert!(!is_self("web.localhost"));
    }
}
