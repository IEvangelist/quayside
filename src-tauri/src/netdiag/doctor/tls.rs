//! TLS from wherever Quayside can get a byte stream: straight from this computer, through an HTTP
//! proxy's CONNECT tunnel, or from inside a container through `exec -i <helper> nc <host> <port>`,
//! whose stdin and stdout carry a connection the container itself opened. Quayside does the
//! handshake either way, so it reads the chain each side is sent and can compare them: a chain
//! that doesn't end at a public root (Mozilla's list) means something on that path re-signs HTTPS.
//!
//! The handshake accepts any certificate (signatures are still checked), so a chain nothing here
//! trusts can still be read and named. Nothing secret is sent over it: one GET without
//! credentials, to read the status line.

use std::{
    io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::Url;
use rustls::{
    CertificateError, DigitallySignedStruct, Error as TlsError, ProtocolVersion, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::TcpStream,
};

use crate::{
    http::{
        certs::{self, CertInfo},
        inspect,
    },
    locks::LockExt,
};

/// Why a handshake didn't finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Couldn't open the connection at all: who, and why.
    Connect(String),
    /// The connection opened, then the handshake didn't finish in time. Large packets going
    /// missing (a smaller MTU somewhere on the path) look like this.
    Stalled,
    /// The other end closed the connection during the handshake.
    Closed(Option<String>),
    /// The proxy wouldn't open a tunnel: its status line.
    Tunnel(String),
    /// The proxy asks for a sign-in.
    ProxyAuth,
    Error(String),
}

impl Failure {
    /// One sentence for a step's summary.
    pub fn describe(&self, host: &str) -> String {
        match self {
            Failure::Connect(why) => why.clone(),
            Failure::Stalled => format!("The connection to {host} opened, but the TLS handshake never finished"),
            Failure::Closed(_) => format!("{host} closed the connection during the TLS handshake"),
            Failure::Tunnel(status) => format!("The proxy wouldn't open a tunnel to {host}: {status}"),
            Failure::ProxyAuth => "The proxy asks for a sign-in".into(),
            Failure::Error(e) => format!("The TLS handshake with {host} failed: {e}"),
        }
    }
}

/// Whether a chain ends at a public root.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Anchor {
    /// One of Mozilla's roots, as browsers trust.
    Public,
    /// An authority that isn't public, such as a company's own.
    #[default]
    Private,
    /// The chain is broken some other way (expired, another name); why.
    Invalid(String),
}

/// What one handshake found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tls {
    /// What the server sent, leaf first.
    pub chain: Vec<CertInfo>,
    /// The certificate at the top of that chain, which Trust adds.
    pub top_der: Option<Vec<u8>>,
    pub version: Option<&'static str>,
    pub anchor: Anchor,
    /// Whether this computer trusts the chain (its store plus Quayside's added certificates).
    /// Only read for this computer's own handshakes.
    pub trusted_here: Option<Result<(), String>>,
    /// Bytes that came back, the TLS records included.
    pub bytes_in: u64,
    pub elapsed_ms: u64,
    pub failure: Option<Failure>,
    /// The status line of the answer to one GET sent after the handshake.
    pub status_line: Option<String>,
}

impl Tls {
    pub fn ok(&self) -> bool {
        self.failure.is_none() && !self.chain.is_empty()
    }

    /// Who signed the top of the chain: the authority it leads to.
    pub fn authority(&self) -> Option<String> {
        self.chain.last().map(|c| if c.self_signed { c.subject.clone() } else { c.issuer.clone() })
    }

    pub fn top(&self) -> Option<&CertInfo> {
        self.chain.last()
    }

    /// The HTTP status code in the answer, like 401.
    pub fn http_status(&self) -> Option<u16> {
        status_code(self.status_line.as_deref()?)
    }
}

/// `HTTP/1.1 401 Unauthorized` -> 401.
pub fn status_code(line: &str) -> Option<u16> {
    let mut words = line.split_whitespace();
    words.next().filter(|w| w.starts_with("HTTP/"))?;
    words.next()?.parse().ok()
}

/// `host:port`, with IPv6 addresses in brackets, as a request line and a Host header write it.
pub fn authority(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

fn version_name(v: ProtocolVersion) -> &'static str {
    match v {
        ProtocolVersion::TLSv1_3 => "TLS 1.3",
        ProtocolVersion::TLSv1_2 => "TLS 1.2",
        _ => "TLS",
    }
}

/// Keeps the chain the server sends and accepts it, still checking the handshake's signatures.
#[derive(Debug)]
struct Keep {
    provider: Arc<CryptoProvider>,
    seen: Mutex<Vec<CertificateDer<'static>>>,
}

impl ServerCertVerifier for Keep {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        *self.seen.lock_safe() = std::iter::once(end_entity).chain(intermediates).map(|c| c.clone().into_owned()).collect();
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Counts the bytes read through a stream.
struct Counting<S> {
    inner: S,
    bytes: Arc<AtomicU64>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Counting<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let result = Pin::new(&mut this.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &result {
            this.bytes.fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counting<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// Asks a proxy already connected on `stream` for a tunnel to `host:port`. The answer's header is
/// read a byte at a time, so nothing of the handshake that follows is taken with it.
pub async fn tunnel<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, host: &str, port: u16, sign_in: Option<(&str, &str)>) -> Result<(), Failure> {
    let target = authority(host, port);
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nUser-Agent: {}\r\n", crate::http::USER_AGENT);
    if let Some((user, password)) = sign_in {
        request.push_str(&format!("Proxy-Authorization: Basic {}\r\n", STANDARD.encode(format!("{user}:{password}"))));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.map_err(|e| Failure::Closed(Some(e.to_string())))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 << 10 {
            return Err(Failure::Error("The proxy's answer was too long.".into()));
        }
        match stream.read(&mut byte).await {
            Ok(0) => return Err(Failure::Closed(None)),
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(Failure::Closed(Some(e.to_string()))),
        }
    }
    let status = String::from_utf8_lossy(&head).lines().next().unwrap_or_default().trim().to_string();
    match status.split_whitespace().nth(1) {
        Some("200") => Ok(()),
        Some("407") => Err(Failure::ProxyAuth),
        _ => Err(Failure::Tunnel(status)),
    }
}

/// Whether the chain ends at a public root.
fn anchor(chain: &[CertificateDer<'static>], host: &str, provider: &Arc<CryptoProvider>) -> Anchor {
    let (Some(leaf), Ok(name)) = (chain.first(), ServerName::try_from(host.to_string())) else { return Anchor::Private };
    let Ok(verifier) = WebPkiServerVerifier::builder_with_provider(inspect::public_roots(), provider.clone()).build() else { return Anchor::Private };
    match verifier.verify_server_cert(leaf, &chain[1..], &name, &[], UnixTime::now()) {
        Ok(_) => Anchor::Public,
        Err(TlsError::InvalidCertificate(CertificateError::UnknownIssuer)) => Anchor::Private,
        Err(e) => Anchor::Invalid(e.to_string()),
    }
}

/// Whether this computer's store, with Quayside's added certificates, trusts the chain.
fn trusted_here(chain: &[CertificateDer<'static>], host: &str, provider: &Arc<CryptoProvider>, roots: Vec<Vec<u8>>) -> Result<(), String> {
    let (Some(leaf), Ok(name)) = (chain.first(), ServerName::try_from(host.to_string())) else { return Err("The server sent no certificate.".into()) };
    let roots: Vec<CertificateDer<'static>> = roots.into_iter().map(CertificateDer::from).collect();
    let verifier = if roots.is_empty() {
        rustls_platform_verifier::Verifier::new(provider.clone())
    } else {
        rustls_platform_verifier::Verifier::new_with_extra_roots(roots, provider.clone())
    }
    .map_err(|e| e.to_string())?;
    verifier.verify_server_cert(leaf, &chain[1..], &name, &[], UnixTime::now()).map(drop).map_err(|e| e.to_string())
}

/// A certificate as Settings shows it, even when it can't be read as a root.
fn info(der: &[u8]) -> CertInfo {
    certs::read(der).unwrap_or_else(|_| CertInfo {
        fingerprint: certs::fingerprint(der),
        subject: "a certificate Quayside couldn't read".into(),
        issuer: String::new(),
        not_before_ms: 0,
        not_after_ms: 0,
        self_signed: false,
        managed: false,
    })
}

fn closed(e: &io::Error) -> Failure {
    match e.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted | io::ErrorKind::BrokenPipe => Failure::Closed(None),
        _ => Failure::Error(e.to_string()),
    }
}

/// The Host header for `host` on `port`.
fn host_header(host: &str, port: u16) -> String {
    match (port, host.contains(':')) {
        (443, true) => format!("[{host}]"),
        (443, false) => host.to_string(),
        _ => authority(host, port),
    }
}

/// Handshakes with `host` over `stream` within `limit`, keeps the chain, then sends one GET for
/// `path` (to `port`, for the Host header) and reads the status line. With `roots`, it also checks
/// whether this computer trusts the chain.
pub async fn handshake<S>(stream: S, host: &str, port: u16, path: &str, limit: Duration, roots: Option<Vec<Vec<u8>>>) -> Tls
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let started = Instant::now();
    let provider = inspect::provider();
    let keep = Arc::new(Keep { provider: provider.clone(), seen: Mutex::new(Vec::new()) });
    let mut config = match rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions() {
        Ok(builder) => builder.dangerous().with_custom_certificate_verifier(keep.clone()).with_no_client_auth(),
        Err(e) => return Tls { failure: Some(Failure::Error(e.to_string())), ..Tls::default() },
    };
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let Ok(name) = ServerName::try_from(host.to_string()) else {
        return Tls { failure: Some(Failure::Error(format!("{host} isn't a name TLS can check."))), ..Tls::default() };
    };
    let bytes = Arc::new(AtomicU64::new(0));
    let counted = Counting { inner: stream, bytes: bytes.clone() };
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let mut out = Tls::default();
    match tokio::time::timeout(limit, connector.connect(name, counted)).await {
        Err(_) => out.failure = Some(Failure::Stalled),
        Ok(Err(e)) => out.failure = Some(closed(&e)),
        Ok(Ok(mut tls)) => {
            out.version = tls.get_ref().1.protocol_version().map(version_name);
            let request = format!(
                "GET {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
                host_header(host, port),
                crate::http::USER_AGENT
            );
            let left = limit.saturating_sub(started.elapsed()).clamp(Duration::from_millis(500), Duration::from_secs(3));
            let answer = async {
                tls.write_all(request.as_bytes()).await.ok()?;
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.contains(&b'\n') && head.len() < 8 << 10 {
                    let n = tls.read(&mut buf).await.ok()?;
                    if n == 0 {
                        break;
                    }
                    head.extend_from_slice(&buf[..n]);
                }
                String::from_utf8_lossy(&head).lines().next().map(|l| l.trim().to_string()).filter(|l| l.starts_with("HTTP/"))
            };
            out.status_line = tokio::time::timeout(left, answer).await.ok().flatten();
        }
    }
    out.bytes_in = bytes.load(Ordering::Relaxed);
    let chain = keep.seen.lock_safe().clone();
    if !chain.is_empty() {
        out.chain = chain.iter().map(|c| info(c)).collect();
        out.top_der = chain.last().map(|c| c.as_ref().to_vec());
        let host = host.to_string();
        // The system's verifier can take a moment (Windows builds the chain itself), so it runs
        // off the async workers.
        let checked = tokio::task::spawn_blocking(move || {
            let anchor = anchor(&chain, &host, &provider);
            let trusted = roots.map(|roots| trusted_here(&chain, &host, &provider, roots));
            (anchor, trusted)
        });
        if let Ok(Ok((anchor, trusted))) = tokio::time::timeout(Duration::from_secs(3), checked).await {
            out.anchor = anchor;
            out.trusted_here = trusted;
        }
    }
    out.elapsed_ms = started.elapsed().as_millis() as u64;
    out
}

/// Connects from this computer as Quayside's own connections do, through `proxy` when there is
/// one, then handshakes. `roots` are Quayside's added certificates.
pub async fn from_here(host: &str, port: u16, path: &str, proxy: Option<&Url>, sign_in: Option<(String, String)>, roots: Vec<Vec<u8>>, limit: Duration) -> Tls {
    let started = Instant::now();
    let failed = |failure: Failure| Tls { failure: Some(failure), elapsed_ms: started.elapsed().as_millis() as u64, ..Tls::default() };
    let (connect_host, connect_port) = match proxy {
        Some(p) if p.scheme() != "http" => {
            return failed(Failure::Error(format!("Quayside checks TLS through http:// proxies; {} is {}://.", crate::http::route::host_port(p), p.scheme())));
        }
        Some(p) => (p.host_str().unwrap_or_default().trim_matches(['[', ']']).to_string(), p.port_or_known_default().unwrap_or(80)),
        None => (host.to_string(), port),
    };
    let through = proxy.is_some().then(|| authority(&connect_host, connect_port));
    let mut stream = match tokio::time::timeout(limit, TcpStream::connect((connect_host.as_str(), connect_port))).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            let what = through.as_ref().map(|p| format!("the proxy at {p}")).unwrap_or_else(|| authority(host, port));
            return failed(Failure::Connect(format!("Couldn't connect to {what}: {e}")));
        }
        Err(_) => {
            let what = through.as_ref().map(|p| format!("The proxy at {p}")).unwrap_or_else(|| authority(host, port));
            return failed(Failure::Connect(format!("{what} didn't answer within {} seconds", limit.as_secs())));
        }
    };
    if proxy.is_some() {
        let left = limit.saturating_sub(started.elapsed());
        let sign_in = sign_in.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
        match tokio::time::timeout(left, tunnel(&mut stream, host, port, sign_in)).await {
            Ok(Ok(())) => {}
            Ok(Err(failure)) => return failed(failure),
            Err(_) => return failed(Failure::Stalled),
        }
    }
    let mut tls = handshake(stream, host, port, path, limit.saturating_sub(started.elapsed()).max(Duration::from_millis(500)), Some(roots)).await;
    tls.elapsed_ms = started.elapsed().as_millis() as u64;
    tls
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;
    use crate::http::{inspect::tests::tls_server, probe::tests::test_proxy};

    #[tokio::test]
    async fn a_company_authority_is_read_and_named() {
        let (server, root) = tls_server("registry.test").await;
        let tcp = TcpStream::connect(server).await.unwrap();
        let tls = handshake(tcp, "registry.test", server.port(), "/v2/", Duration::from_secs(5), Some(Vec::new())).await;
        assert!(tls.ok(), "{tls:?}");
        assert_eq!(tls.chain.len(), 2);
        assert_eq!(tls.authority().as_deref(), Some("Contoso TLS Inspection Root"));
        assert_eq!(tls.anchor, Anchor::Private);
        assert!(matches!(tls.trusted_here, Some(Err(_))), "nothing here trusts it yet: {:?}", tls.trusted_here);
        assert_eq!(tls.top_der.as_deref(), Some(root.as_slice()));
        assert_eq!(tls.http_status(), Some(401));
        assert!(tls.bytes_in > 500, "the server's certificates came back: {}", tls.bytes_in);

        let tcp = TcpStream::connect(server).await.unwrap();
        let trusted = handshake(tcp, "registry.test", server.port(), "/", Duration::from_secs(5), Some(vec![root])).await;
        assert_eq!(trusted.trusted_here, Some(Ok(())), "an added root is trusted here");
    }

    #[tokio::test]
    async fn tunnels_go_through_a_proxy_with_its_sign_in() {
        let (server, root) = tls_server("registry.test").await;
        let (proxy, tunnels, seen) = test_proxy(server, None).await;
        let url = Url::parse(&format!("http://{proxy}")).unwrap();
        let tls = from_here("registry.test", 443, "/v2/", Some(&url), None, vec![root.clone()], Duration::from_secs(5)).await;
        assert!(tls.ok(), "{tls:?}");
        assert_eq!(tunnels.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().unwrap()[0], "CONNECT registry.test:443 HTTP/1.1");

        // base64("alice:s3cret")
        let (guarded, _, _) = test_proxy(server, Some("YWxpY2U6czNjcmV0")).await;
        let url = Url::parse(&format!("http://{guarded}")).unwrap();
        let refused = from_here("registry.test", 443, "/", Some(&url), None, Vec::new(), Duration::from_secs(5)).await;
        assert_eq!(refused.failure, Some(Failure::ProxyAuth));
        let signed_in = from_here("registry.test", 443, "/", Some(&url), Some(("alice".into(), "s3cret".into())), Vec::new(), Duration::from_secs(5)).await;
        assert!(signed_in.ok(), "{signed_in:?}");
    }

    #[tokio::test]
    async fn silence_after_connecting_is_a_stall_and_a_hang_up_is_closed() {
        let quiet = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let quiet_addr = quiet.local_addr().unwrap();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = quiet.accept().await {
                held.push(s);
            }
        });
        let tcp = TcpStream::connect(quiet_addr).await.unwrap();
        let stalled = handshake(tcp, "registry.test", 443, "/", Duration::from_millis(300), None).await;
        assert_eq!(stalled.failure, Some(Failure::Stalled));
        assert!(stalled.chain.is_empty());

        let rude = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rude_addr = rude.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = rude.accept().await {
                drop(s);
            }
        });
        let tcp = TcpStream::connect(rude_addr).await.unwrap();
        let closed = handshake(tcp, "registry.test", 443, "/", Duration::from_secs(5), None).await;
        assert!(matches!(closed.failure, Some(Failure::Closed(_))), "{closed:?}");

        let refused = from_here("127.0.0.1", 9, "/", None, None, Vec::new(), Duration::from_secs(2)).await;
        assert!(matches!(refused.failure, Some(Failure::Connect(_))), "{refused:?}");
    }

    #[test]
    fn status_lines_and_authorities_read_plainly() {
        assert_eq!(status_code("HTTP/1.1 401 Unauthorized"), Some(401));
        assert_eq!(status_code("HTTP/2 200"), Some(200));
        assert_eq!(status_code("SSH-2.0-OpenSSH"), None);
        assert_eq!(authority("::1", 443), "[::1]:443");
        assert_eq!(authority("example.com", 8443), "example.com:8443");
        assert_eq!(host_header("example.com", 443), "example.com");
        assert_eq!(host_header("example.com", 8443), "example.com:8443");
        assert_eq!(Failure::Stalled.describe("example.com"), "The connection to example.com opened, but the TLS handshake never finished");
    }
}
