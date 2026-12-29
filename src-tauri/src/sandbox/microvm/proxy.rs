//! A microVM sandbox's way out: an HTTP proxy on 127.0.0.1 that lets through only the hosts on the
//! sandbox's list, as the container gateway (Squid) does. The VM's network is proxy-only (NVX's
//! `NetworkPolicy::proxy_only`): OpenVMM relays the guest's connections to its gateway's port to
//! this proxy's port on host loopback and drops everything else, so a program that ignores the
//! proxy has no way out at all.
//!
//! Like the gateway, it takes ports 80 and 443 only, and 443 only for tunnels (`CONNECT`). It also
//! answers `GET https://…`, which BusyBox's `wget` sends a proxy instead of a tunnel, by opening the
//! TLS connection itself and checking the server's certificate as Quayside's own downloads do.
//!
//! The proxy runs on this computer, so it never connects to this computer: a listed name that
//! resolves to a loopback address is refused, and one that resolves to a private, link-local or
//! shared address is refused unless the list names that address or its range.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc::UnboundedSender},
};
use tokio_util::sync::CancellationToken;

use crate::{
    locks::RwLockExt,
    sandbox::{egress, now_ms},
};

/// The most bytes a request's head may take.
const MAX_HEAD: usize = 16 << 10;
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Connections open at once, per sandbox.
const MAX_CONNECTIONS: usize = 256;

/// What the proxy lets through, beyond the list of hosts.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// The one port a tunnel may go to.
    pub tunnel_port: u16,
    /// The one port a plain HTTP request may go to.
    pub http_port: u16,
    /// Whether loopback addresses may be reached; only tests, whose servers listen there.
    pub loopback: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { tunnel_port: 443, http_port: 80, loopback: false }
    }
}

struct Shared {
    hosts: RwLock<Vec<String>>,
    rules: Rules,
    events: UnboundedSender<egress::Access>,
    sent: AtomicU64,
    received: AtomicU64,
}

/// A running proxy. It stops with the token it was started with: its sandbox's.
#[derive(Clone)]
pub struct Proxy {
    port: u16,
    shared: Arc<Shared>,
}

impl Proxy {
    /// Listens on a free port of 127.0.0.1 for `hosts`, and reports each request to `events`.
    pub async fn start(hosts: Vec<String>, rules: Rules, events: UnboundedSender<egress::Access>, token: CancellationToken) -> std::io::Result<Proxy> {
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared { hosts: RwLock::new(hosts), rules, events, sent: AtomicU64::new(0), received: AtomicU64::new(0) });
        let proxy = Proxy { port, shared: shared.clone() };
        tokio::spawn(accept(listener, shared, token));
        Ok(proxy)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Takes a new list, for the next request; tunnels already open stay open.
    pub fn set_hosts(&self, hosts: Vec<String>) {
        *self.shared.hosts.write_safe() = hosts;
    }

    /// Bytes sent from the sandbox and received into it so far.
    pub fn bytes(&self) -> (u64, u64) {
        (self.shared.sent.load(Ordering::Relaxed), self.shared.received.load(Ordering::Relaxed))
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>, token: CancellationToken) {
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let (stream, _) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(pair) => pair,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            () = token.cancelled() => return,
        };
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let (shared, token) = (shared.clone(), token.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = serve(stream, &shared) => {}
                () = token.cancelled() => {}
            }
            drop(permit);
        });
    }
}

/// Where a request goes and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `CONNECT host:port`.
    Tunnel { host: String, port: u16 },
    /// An absolute URL: the scheme's port unless it names another, and the path to ask for.
    Http { host: String, port: u16, path: String, tls: bool },
}

impl Target {
    fn host(&self) -> &str {
        match self {
            Target::Tunnel { host, .. } | Target::Http { host, .. } => host,
        }
    }

    fn port(&self) -> u16 {
        match self {
            Target::Tunnel { port, .. } | Target::Http { port, .. } => *port,
        }
    }
}

/// `host:port`, with an IPv6 address in brackets. The host comes back lowercase and without a
/// trailing dot or brackets.
fn authority(text: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let text = text.rsplit_once('@').map_or(text, |(_, a)| a);
    let (host, port) = if let Some(v6) = text.strip_prefix('[') {
        let (host, rest) = v6.split_once(']')?;
        (host, rest.strip_prefix(':'))
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let port = match port {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0)?,
        None => default_port?,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let ok = !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:_".contains(c));
    ok.then_some((host, port))
}

/// Reads a request line: its method and where it goes.
pub fn target(line: &str) -> Option<(String, Target)> {
    let mut parts = line.split(' ');
    let (method, uri, version) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !version.starts_with("HTTP/1.") || method.is_empty() || !method.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    if method == "CONNECT" {
        let (host, port) = authority(uri, None)?;
        return Some((method.into(), Target::Tunnel { host, port }));
    }
    let (tls, rest) = match uri.strip_prefix("http://") {
        Some(rest) => (false, rest),
        None => (true, uri.strip_prefix("https://")?),
    };
    let (auth, path) = match rest.find(['/', '?']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = authority(auth, Some(if tls { 443 } else { 80 }))?;
    let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
    Some((method.into(), Target::Http { host, port, path, tls }))
}

/// Why the proxy refuses a request, if it does, before it looks the host up.
pub fn refusal(target: &Target, hosts: &[String], rules: Rules) -> Option<String> {
    let host = target.host();
    let allowed_port = match target {
        Target::Tunnel { .. } => rules.tunnel_port,
        Target::Http { tls: true, .. } => rules.tunnel_port,
        Target::Http { tls: false, .. } => rules.http_port,
    };
    if target.port() != allowed_port {
        return Some(format!(
            "Quayside lets a sandbox reach ports {} and {} only, and {} only for HTTPS.",
            rules.http_port, rules.tunnel_port, rules.tunnel_port
        ));
    }
    if !egress::allows_host(hosts, host) {
        return Some(format!("{host} isn't on this sandbox's list of hosts, so Quayside refused it."));
    }
    None
}

/// Whether the proxy may connect to `ip` for a sandbox with these hosts.
pub fn reachable(ip: IpAddr, hosts: &[String], rules: Rules) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    if ip.is_unspecified() || (ip.is_loopback() && !rules.loopback) {
        return false;
    }
    let local = match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_link_local() || v4.is_broadcast() || v4.is_multicast() || o[0] == 0 || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || v6.is_multicast()
        }
    };
    !local || ip.is_loopback() || egress::allows_host(hosts, &ip.to_string())
}

/// Reads up to the end of the request's head, keeping whatever came after it.
async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8(buf[..end + 4].to_vec()).ok()?;
            return Some((head, buf[end + 4..].to_vec()));
        }
        if buf.len() >= MAX_HEAD {
            return None;
        }
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// The head a server gets for an absolute-form request: the path alone, without the proxy's own
/// headers, and closing the connection after one answer.
pub fn forwarded_head(head: &str, method: &str, path: &str) -> String {
    let mut lines = head.split("\r\n");
    let version = lines.next().and_then(|l| l.rsplit(' ').next()).unwrap_or("HTTP/1.1");
    let mut out = format!("{method} {path} {version}\r\n");
    for line in lines.filter(|l| !l.is_empty()) {
        let name = line.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
        if !matches!(name.as_str(), "proxy-connection" | "proxy-authorization" | "connection" | "keep-alive") {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str("Connection: close\r\n\r\n");
    out
}

fn answer(status: &str, text: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}\n", text.len() + 1)
        .into_bytes()
}

fn status_of(code: &str) -> u16 {
    code.split(' ').next().and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// Looks the host up and connects to the first address it may reach.
async fn connect(host: &str, port: u16, hosts: &[String], rules: Rules) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = match tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port))).await {
        Ok(Ok(addrs)) => addrs.collect(),
        Ok(Err(e)) => return Err(format!("Quayside couldn't look up {host}: {e}")),
        Err(_) => return Err(format!("Looking up {host} took too long.")),
    };
    let usable: Vec<SocketAddr> = addrs.iter().copied().filter(|a| reachable(a.ip(), hosts, rules)).collect();
    if usable.is_empty() {
        return Err(if addrs.is_empty() {
            format!("{host} has no address.")
        } else {
            format!("{host} is an address on this computer or its network, which a sandbox reaches only when its list names that address.")
        });
    }
    let mut last = String::new();
    for addr in usable {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "it didn't answer in time".into(),
        }
    }
    Err(format!("Couldn't connect to {host}: {last}"))
}

fn tls_config() -> Option<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let provider = crate::http::inspect::provider();
            let roots: Vec<rustls::pki_types::CertificateDer<'static>> = crate::http::config().roots.iter().cloned().map(Into::into).collect();
            let verifier = if roots.is_empty() {
                rustls_platform_verifier::Verifier::new(provider.clone())
            } else {
                rustls_platform_verifier::Verifier::new_with_extra_roots(roots, provider.clone())
            }
            .ok()?;
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .ok()?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth();
            Some(Arc::new(config))
        })
        .clone()
}

/// Copies both ways until either side closes, counting what passed, with `sent` already sent on
/// the sandbox's behalf (a request's head, or what came in with it).
async fn splice<A, B>(client: &mut A, server: &mut B, shared: &Shared, sent: u64) -> u64
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let (up, down) = tokio::io::copy_bidirectional(client, server).await.unwrap_or((0, 0));
    shared.sent.fetch_add(up + sent, Ordering::Relaxed);
    shared.received.fetch_add(down, Ordering::Relaxed);
    up + down + sent
}

/// Relays one request's exchange: the rest of what the sandbox sends (a body) goes up, and the
/// answer comes back until the server closes. The sandbox closing its side early, as busybox's wget
/// does for https, isn't passed on: a TLS server takes that as the end and answers nothing.
async fn exchange<A, B>(client: A, server: B, shared: &Shared, sent: u64) -> u64
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut server_read, mut server_write) = tokio::io::split(server);
    let up = async {
        let n = tokio::io::copy(&mut client_read, &mut server_write).await.unwrap_or(0);
        let _ = server_write.flush().await;
        n
    };
    let down = async {
        let n = tokio::io::copy(&mut server_read, &mut client_write).await.unwrap_or(0);
        let _ = client_write.shutdown().await;
        n
    };
    tokio::pin!(up, down);
    let (mut up_bytes, mut up_done) = (0, false);
    let down_bytes = loop {
        tokio::select! {
            n = &mut down => break n,
            n = &mut up, if !up_done => {
                up_bytes = n;
                up_done = true;
            }
        }
    };
    shared.sent.fetch_add(up_bytes + sent, Ordering::Relaxed);
    shared.received.fetch_add(down_bytes, Ordering::Relaxed);
    up_bytes + down_bytes + sent
}

async fn serve(mut client: TcpStream, shared: &Shared) {
    let began = Instant::now();
    let at_ms = now_ms();
    let Ok(Some((head, early))) = tokio::time::timeout(HEAD_TIMEOUT, read_head(&mut client)).await else { return };
    let line = head.lines().next().unwrap_or_default();
    let Some((method, target)) = target(line) else {
        let _ = client.write_all(&answer("400 Bad Request", "Quayside's sandbox proxy takes CONNECT host:443 and absolute http:// and https:// URLs.")).await;
        return;
    };
    let hosts = shared.hosts.read_safe().clone();
    let record = |status: u16, allowed: bool, bytes: u64| {
        let _ = shared.events.send(egress::Access {
            at_ms,
            duration_ms: began.elapsed().as_millis() as u64,
            allowed,
            status,
            bytes,
            method: method.clone(),
            host: target.host().to_string(),
            port: Some(target.port()),
        });
    };
    if let Some(why) = refusal(&target, &hosts, shared.rules) {
        let _ = client.write_all(&answer("403 Forbidden", &why)).await;
        record(403, false, 0);
        return;
    }
    let mut server = match connect(target.host(), target.port(), &hosts, shared.rules).await {
        Ok(server) => server,
        Err(why) => {
            let refused = why.contains("which a sandbox reaches only");
            let status = if refused { "403 Forbidden" } else { "502 Bad Gateway" };
            let _ = client.write_all(&answer(status, &why)).await;
            record(status_of(status), !refused, 0);
            return;
        }
    };
    let _ = server.set_nodelay(true);
    let _ = client.set_nodelay(true);
    match &target {
        Target::Tunnel { .. } => {
            if client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.is_err() {
                return;
            }
            if !early.is_empty() && server.write_all(&early).await.is_err() {
                return;
            }
            let bytes = splice(&mut client, &mut server, shared, early.len() as u64).await;
            record(200, true, bytes);
        }
        Target::Http { host, path, tls, .. } => {
            let mut request = forwarded_head(&head, &method, path).into_bytes();
            request.extend_from_slice(&early);
            if *tls {
                let (Some(config), Ok(name)) = (tls_config(), rustls::pki_types::ServerName::try_from(host.clone())) else {
                    let _ = client.write_all(&answer("502 Bad Gateway", &format!("Quayside couldn't check {host}'s certificate."))).await;
                    record(502, true, 0);
                    return;
                };
                let mut secure = match tokio::time::timeout(CONNECT_TIMEOUT, tokio_rustls::TlsConnector::from(config).connect(name, server)).await {
                    Ok(Ok(secure)) => secure,
                    Ok(Err(e)) => {
                        let _ = client.write_all(&answer("502 Bad Gateway", &format!("{host}'s certificate isn't one this computer trusts: {e}"))).await;
                        record(502, true, 0);
                        return;
                    }
                    Err(_) => {
                        let _ = client.write_all(&answer("504 Gateway Timeout", &format!("{host} didn't finish its TLS handshake in time."))).await;
                        record(504, true, 0);
                        return;
                    }
                };
                if secure.write_all(&request).await.is_err() {
                    return;
                }
                let bytes = exchange(client, secure, shared, request.len() as u64).await;
                record(200, true, bytes);
            } else {
                if server.write_all(&request).await.is_err() {
                    return;
                }
                let bytes = exchange(client, server, shared, request.len() as u64).await;
                record(200, true, bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn requests_name_their_target_as_a_tunnel_or_an_absolute_url() {
        assert_eq!(target("CONNECT GitHub.com.:443 HTTP/1.1"), Some(("CONNECT".into(), Target::Tunnel { host: "github.com".into(), port: 443 })));
        assert_eq!(target("CONNECT [2606:4700::1111]:443 HTTP/1.1").unwrap().1, Target::Tunnel { host: "2606:4700::1111".into(), port: 443 });
        assert_eq!(
            target("GET http://example.com/a?b=1 HTTP/1.1").unwrap().1,
            Target::Http { host: "example.com".into(), port: 80, path: "/a?b=1".into(), tls: false }
        );
        assert_eq!(target("GET https://nodejs.org HTTP/1.1").unwrap().1, Target::Http { host: "nodejs.org".into(), port: 443, path: "/".into(), tls: true });
        assert_eq!(
            target("HEAD http://example.com?x HTTP/1.0").unwrap().1,
            Target::Http { host: "example.com".into(), port: 80, path: "/?x".into(), tls: false }
        );
        for bad in [
            "GET / HTTP/1.1",
            "CONNECT github.com HTTP/1.1",
            "CONNECT a.com:0 HTTP/1.1",
            "get http://a.com/ HTTP/1.1",
            "GET ftp://a.com/ HTTP/1.1",
            "GET http://a.com/ SPDY",
            "GET http://a b/ HTTP/1.1",
        ] {
            assert_eq!(target(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_listed_hosts_on_web_ports_get_through() {
        let hosts = ["github.com", "*.npmjs.org", "140.82.112.0/20"].map(String::from);
        let rules = Rules::default();
        let tunnel = |host: &str, port| Target::Tunnel { host: host.into(), port };
        assert_eq!(refusal(&tunnel("github.com", 443), &hosts, rules), None);
        assert_eq!(refusal(&tunnel("registry.npmjs.org", 443), &hosts, rules), None);
        assert!(refusal(&tunnel("github.com", 22), &hosts, rules).unwrap().contains("ports 80 and 443"));
        assert!(refusal(&tunnel("pypi.org", 443), &hosts, rules).unwrap().contains("isn't on this sandbox's list"));
        let http = |host: &str, port, tls| Target::Http { host: host.into(), port, path: "/".into(), tls };
        assert_eq!(refusal(&http("github.com", 80, false), &hosts, rules), None);
        assert!(refusal(&http("github.com", 443, false), &hosts, rules).is_some(), "plain HTTP on 443 isn't a tunnel");
        assert_eq!(refusal(&http("github.com", 443, true), &hosts, rules), None);
        assert_eq!(refusal(&tunnel("140.82.113.4", 443), &hosts, rules), None);
    }

    #[test]
    fn the_proxy_never_reaches_this_computer_and_its_network_only_when_listed() {
        let none: Vec<String> = Vec::new();
        let rules = Rules::default();
        for ip in ["127.0.0.1", "127.8.9.1", "::1", "0.0.0.0", "::ffff:127.0.0.1"] {
            assert!(!reachable(ip.parse().unwrap(), &["127.0.0.0/8".into(), "::1".into()], rules), "{ip}");
        }
        for ip in ["10.1.2.3", "192.168.1.10", "172.20.0.2", "169.254.169.254", "100.100.1.1", "fd00::1", "fe80::1"] {
            assert!(!reachable(ip.parse().unwrap(), &none, rules), "{ip} isn't reached by a name alone");
        }
        assert!(reachable("192.168.1.10".parse().unwrap(), &["192.168.1.0/24".into()], rules), "a listed range is reached");
        assert!(reachable("140.82.113.4".parse().unwrap(), &none, rules));
        assert!(reachable("2606:4700::1111".parse().unwrap(), &none, rules));
    }

    #[test]
    fn an_absolute_request_reaches_the_server_with_its_path_and_without_proxy_headers() {
        let head =
            "GET http://example.com/x HTTP/1.1\r\nHost: example.com\r\nProxy-Connection: keep-alive\r\nConnection: keep-alive\r\nUser-Agent: Wget\r\n\r\n";
        let out = forwarded_head(head, "GET", "/x");
        assert!(out.starts_with("GET /x HTTP/1.1\r\nHost: example.com\r\n"), "{out}");
        assert!(!out.to_ascii_lowercase().contains("proxy-connection") && !out.contains("keep-alive"), "{out}");
        assert!(out.ends_with("User-Agent: Wget\r\nConnection: close\r\n\r\n"), "{out}");
    }

    async fn ask(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut out)).await;
        String::from_utf8_lossy(&out).into_owned()
    }

    #[tokio::test]
    async fn a_listed_host_gets_a_tunnel_and_an_answer_and_others_are_recorded_as_refused() {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = server.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let asked = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string();
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{asked}", asked.len()).as_bytes()).await;
                });
            }
        });
        let (tx, mut rx) = unbounded_channel();
        let token = CancellationToken::new();
        let rules = Rules { tunnel_port: server_port, http_port: server_port, loopback: true };
        let proxy = Proxy::start(vec!["127.0.0.1".into()], rules, tx, token.clone()).await.unwrap();

        let plain = ask(proxy.port(), &format!("GET http://127.0.0.1:{server_port}/hello?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")).await;
        assert!(plain.ends_with("GET /hello?x=1 HTTP/1.1"), "the server got the path alone: {plain}");

        let mut tunnel = TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
        tunnel.write_all(format!("CONNECT 127.0.0.1:{server_port} HTTP/1.1\r\n\r\nGET /through HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), tunnel.read_to_end(&mut out)).await;
        // A tunnel is recorded when it ends, as the gateway's log does: both sides closed.
        drop(tunnel);
        let out = String::from_utf8_lossy(&out);
        assert!(out.starts_with("HTTP/1.1 200 Connection established\r\n\r\nHTTP/1.1 200 OK") && out.ends_with("GET /through HTTP/1.1"), "{out}");

        let refused = ask(proxy.port(), &format!("CONNECT evil.example:{server_port} HTTP/1.1\r\n\r\n")).await;
        assert!(refused.starts_with("HTTP/1.1 403") && refused.contains("isn't on this sandbox's list"), "{refused}");
        let bad = ask(proxy.port(), "GET / HTTP/1.1\r\n\r\n").await;
        assert!(bad.starts_with("HTTP/1.1 400"), "{bad}");

        let mut seen = Vec::new();
        while seen.len() < 3 {
            seen.push(tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap());
        }
        assert!(seen.iter().any(|a| a.allowed && a.method == "GET" && a.status == 200 && a.bytes > 0));
        assert!(seen.iter().any(|a| a.allowed && a.method == "CONNECT" && a.host == "127.0.0.1"));
        assert!(seen.iter().any(|a| !a.allowed && a.status == 403 && a.host == "evil.example" && a.port == Some(server_port)));
        assert!(proxy.bytes().0 > 0 && proxy.bytes().1 > 0);

        proxy.set_hosts(Vec::new());
        let now_refused = ask(proxy.port(), &format!("CONNECT 127.0.0.1:{server_port} HTTP/1.1\r\n\r\n")).await;
        assert!(now_refused.starts_with("HTTP/1.1 403"), "a new list applies to the next request: {now_refused}");
        token.cancel();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(TcpStream::connect(("127.0.0.1", proxy.port())).await.is_err() || ask(proxy.port(), "x\r\n\r\n").await.is_empty(), "stopped");
    }

    #[tokio::test]
    async fn a_request_whose_sender_closes_its_side_still_gets_its_answer() {
        // A server that answers nothing once the other side has closed, as a TLS one does on close_notify.
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = server.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = s.read(&mut buf).await;
            if let Ok(Ok(0)) = tokio::time::timeout(Duration::from_millis(300), s.read(&mut buf)).await {
                return;
            }
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
        });
        let (tx, _rx) = unbounded_channel();
        let token = CancellationToken::new();
        let rules = Rules { tunnel_port: server_port, http_port: server_port, loopback: true };
        let proxy = Proxy::start(vec!["127.0.0.1".into()], rules, tx, token.clone()).await.unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
        stream.write_all(format!("GET http://127.0.0.1:{server_port}/ HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).await.unwrap();
        // busybox's wget closes its side after an https request.
        stream.shutdown().await.unwrap();
        let mut out = String::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut out)).await;
        assert!(out.ends_with("\r\n\r\nok"), "{out:?}");
        token.cancel();
    }

    #[tokio::test]
    async fn a_listed_loopback_address_is_still_refused_outside_tests() {
        let (tx, mut rx) = unbounded_channel();
        let token = CancellationToken::new();
        let proxy = Proxy::start(vec!["127.0.0.1".into()], Rules::default(), tx, token.clone()).await.unwrap();
        let out = ask(proxy.port(), "CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 403") && out.contains("this computer"), "{out}");
        let access = rx.recv().await.unwrap();
        assert!(!access.allowed);
        token.cancel();
    }
}
