//! HTTPS inspection. Company networks often decrypt HTTPS at a proxy and sign it again with their
//! own certificate authority. Quayside reads the chain Docker Hub's registry presents through the
//! network settings in effect: a chain that doesn't end at a public root (Mozilla's list, which
//! browsers also use) means something on the network inspects HTTPS. When that authority isn't
//! trusted here, Settings offers to add the certificate at the top of the chain.

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use rustls::{
    CertificateError, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::Serialize;

use super::{Config, Purpose, certs::CertInfo};
use crate::locks::LockExt;

/// The registry Quayside checks: the one nearly every pull starts at.
pub const HOST: &str = "registry-1.docker.io";
/// How long a check's answer is kept before Settings checks again.
const FRESH: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// The chain ends at a public root: nothing in between.
    Public,
    /// A company authority signed it, and this computer trusts that authority.
    Trusted,
    /// A company authority signed it, and nothing here trusts it, so connections fail.
    Untrusted,
    /// The check couldn't finish; `detail` says why.
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub host: String,
    pub state: State,
    /// Who signed the top of the chain the network sent.
    pub issuer: Option<String>,
    /// The certificate at the top of that chain, which Add This Certificate adds.
    pub certificate: Option<CertInfo>,
    /// That certificate is already among the added ones.
    pub added: bool,
    pub detail: Option<String>,
    pub checked_ms: u64,
}

struct Last {
    at: Instant,
    generation: u64,
    inspection: Inspection,
    der: Option<Vec<u8>>,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// The last check under the settings in effect, or a new one when there's none from the last ten
/// minutes or `refresh` asks.
pub async fn current(refresh: bool) -> Inspection {
    let config = super::config();
    if !refresh
        && let Some(last) = LAST.lock_safe().as_ref()
        && last.generation == config.generation
        && last.at.elapsed() < FRESH
    {
        return last.inspection.clone();
    }
    let (inspection, der) = check(&config, HOST, None).await;
    *LAST.lock_safe() = Some(Last { at: Instant::now(), generation: config.generation, inspection: inspection.clone(), der });
    inspection
}

/// The certificate the last check offered, if `fingerprint` names it.
pub fn offered(fingerprint: &str) -> Option<Vec<u8>> {
    let last = LAST.lock_safe();
    let last = last.as_ref()?;
    (last.inspection.certificate.as_ref()?.fingerprint.eq_ignore_ascii_case(fingerprint)).then(|| last.der.clone()).flatten()
}

/// Remembers a check made elsewhere (the connection test), so Settings offers its certificate too.
pub fn remember(config: &Config, inspection: &Inspection, der: Option<Vec<u8>>) {
    *LAST.lock_safe() = Some(Last { at: Instant::now(), generation: config.generation, inspection: inspection.clone(), der });
}

pub(crate) fn provider() -> Arc<CryptoProvider> {
    CryptoProvider::get_default().cloned().unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// Mozilla's roots, as browsers and curl ship them.
pub(crate) fn public_roots() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut store = RootCertStore::empty();
            store.add_parsable_certificates(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned());
            Arc::new(store)
        })
        .clone()
}

type Seen = (Vec<CertificateDer<'static>>, Option<TlsError>);

/// Checks the chain with the verifier Quayside's clients use, and keeps what the server sent.
#[derive(Debug)]
struct Capture {
    inner: Arc<dyn ServerCertVerifier>,
    seen: Mutex<Option<Seen>>,
}

impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let result = self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now);
        let chain = std::iter::once(end_entity).chain(intermediates).map(|c| c.clone().into_owned()).collect();
        *self.seen.lock_safe() = Some((chain, result.as_ref().err().cloned()));
        result
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Connects to `host` (at `resolve` instead of its DNS address, for tests) under `config`, and
/// reads the chain it presents. Returns the answer and the offered certificate's DER.
pub async fn check(config: &Arc<Config>, host: &str, resolve: Option<std::net::SocketAddr>) -> (Inspection, Option<Vec<u8>>) {
    check_at(config, host, resolve.map_or(443, |a| a.port()), resolve).await
}

/// `check` for a registry on another port, such as a registry mirror at `harbor.contoso.com:8443`.
pub async fn check_at(config: &Arc<Config>, host: &str, port: u16, resolve: Option<std::net::SocketAddr>) -> (Inspection, Option<Vec<u8>>) {
    let checked_ms = crate::engine::build::now_ms();
    let failed = |detail: String| {
        (Inspection { host: host.to_string(), state: State::Failed, issuer: None, certificate: None, added: false, detail: Some(detail), checked_ms }, None)
    };
    let provider = provider();
    let roots: Vec<CertificateDer<'static>> = config.roots.iter().map(|der| CertificateDer::from(der.clone())).collect();
    let platform = if roots.is_empty() {
        rustls_platform_verifier::Verifier::new(provider.clone())
    } else {
        rustls_platform_verifier::Verifier::new_with_extra_roots(roots, provider.clone())
    };
    let platform = match platform {
        Ok(v) => v,
        Err(e) => return failed(format!("The system's certificate store couldn't be read: {e}")),
    };
    let capture = Arc::new(Capture { inner: Arc::new(platform), seen: Mutex::new(None) });
    let tls = match rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions() {
        Ok(builder) => {
            let mut tls = builder.dangerous().with_custom_certificate_verifier(capture.clone()).with_no_client_auth();
            tls.alpn_protocols = vec![b"http/1.1".to_vec()];
            tls
        }
        Err(e) => return failed(e.to_string()),
    };
    let mut builder = config.apply(Purpose::Api(Duration::from_secs(10)).builder(), false).tls_backend_preconfigured(tls).http1_only();
    if let Some(addr) = resolve {
        builder = builder.resolve(host, addr);
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => return failed(e.to_string()),
    };
    let sent = client.get(format!("https://{host}:{port}/v2/")).send().await;
    let seen = capture.seen.lock_safe().take();
    let Some((chain, error)) = seen else {
        let why = sent
            .err()
            .map(|e| super::probe::explain(&e, &super::route::Route::Direct, host).summary)
            .unwrap_or_else(|| "The server didn't present a certificate.".into());
        return failed(why);
    };
    classify(config, host, &chain, error, &provider, checked_ms)
}

fn classify(
    config: &Config,
    host: &str,
    chain: &[CertificateDer<'static>],
    error: Option<TlsError>,
    provider: &Arc<CryptoProvider>,
    checked_ms: u64,
) -> (Inspection, Option<Vec<u8>>) {
    let base = |state, detail: Option<String>| Inspection { host: host.to_string(), state, issuer: None, certificate: None, added: false, detail, checked_ms };
    let (Some(leaf), Some(top)) = (chain.first(), chain.last()) else { return (base(State::Failed, Some("The server sent no certificate.".into())), None) };
    let public = WebPkiServerVerifier::builder_with_provider(public_roots(), provider.clone())
        .build()
        .ok()
        .zip(ServerName::try_from(host.to_string()).ok())
        .is_some_and(|(verifier, name)| verifier.verify_server_cert(leaf, &chain[1..], &name, &[], UnixTime::now()).is_ok());
    let state = match (&error, public) {
        (None, true) => State::Public,
        (None, false) => State::Trusted,
        // Platforms name an unknown authority differently (macOS calls it "not trusted"), so ask
        // the question Add This Certificate answers: would trusting the top of the chain do?
        (Some(TlsError::InvalidCertificate(CertificateError::UnknownIssuer | CertificateError::Other(_))), false)
            if trusting_top_fixes(host, chain, provider) =>
        {
            State::Untrusted
        }
        (Some(e), _) => return (base(State::Failed, Some(format!("{host}'s certificate didn't check out: {e}."))), None),
    };
    if state == State::Public {
        return (base(State::Public, None), None);
    }
    let top_der = top.as_ref().to_vec();
    let info = super::certs::read(&top_der).ok();
    let issuer = info.as_ref().map(|i| if i.self_signed { i.subject.clone() } else { i.issuer.clone() });
    let added = info.as_ref().is_some_and(|i| config.roots.iter().any(|r| super::certs::fingerprint(r) == i.fingerprint));
    (Inspection { host: host.to_string(), state, issuer, certificate: info, added, detail: None, checked_ms }, Some(top_der))
}

/// Whether the chain checks out for `host` once the certificate at its top is trusted: nothing
/// else is wrong with it, such as the name or the dates.
fn trusting_top_fixes(host: &str, chain: &[CertificateDer<'static>], provider: &Arc<CryptoProvider>) -> bool {
    let (Some(leaf), Some(top)) = (chain.first(), chain.last()) else { return false };
    let mut roots = RootCertStore::empty();
    if roots.add(top.clone()).is_err() {
        return false;
    }
    WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .ok()
        .zip(ServerName::try_from(host.to_string()).ok())
        .is_some_and(|(verifier, name)| verifier.verify_server_cert(leaf, &chain[1..], &name, &[], UnixTime::now()).is_ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::SocketAddr;

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::http::{
        certs::tests::root_and_leaf,
        settings::{Locks, Mode, NetworkSettings},
    };

    /// An HTTPS server on 127.0.0.1 for `host` that sends its certificate and the root that signed
    /// it, like a company proxy re-signing traffic, and answers every request with 401.
    pub(crate) async fn tls_server(host: &str) -> (SocketAddr, Vec<u8>) {
        let (root, _, leaf, leaf_key) = root_and_leaf("Contoso TLS Inspection Root", host);
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into();
        let server = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf.der().clone(), root.der().clone()], key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                    let mut buf = [0u8; 4096];
                    let _ = tls.read(&mut buf).await;
                    let _ = tls.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                    let _ = tls.shutdown().await;
                });
            }
        });
        (addr, root.der().to_vec())
    }

    fn config(roots: Vec<Vec<u8>>) -> Arc<Config> {
        let settings = NetworkSettings { mode: Mode::Off, ..Default::default() };
        Arc::new(Config::new(settings, None, Locks::default(), roots, None, &|_| None))
    }

    #[tokio::test]
    async fn an_unknown_company_root_is_untrusted_and_offered() {
        let (addr, root) = tls_server("registry.test").await;
        let (inspection, der) = check(&config(Vec::new()), "registry.test", Some(addr)).await;
        assert_eq!(inspection.state, State::Untrusted, "{inspection:?}");
        assert_eq!(inspection.issuer.as_deref(), Some("Contoso TLS Inspection Root"));
        assert_eq!(der.as_deref(), Some(root.as_slice()));
        assert!(!inspection.added);
    }

    #[tokio::test]
    async fn an_added_root_is_trusted_but_still_not_public() {
        let (addr, root) = tls_server("registry.test").await;
        let (inspection, _) = check(&config(vec![root]), "registry.test", Some(addr)).await;
        assert_eq!(inspection.state, State::Trusted, "{inspection:?}");
        assert!(inspection.added);
    }

    #[tokio::test]
    async fn quaysides_clients_trust_an_added_root_and_nothing_else_new() {
        let (addr, root) = tls_server("registry.test").await;
        let get = |roots: Vec<Vec<u8>>| async move {
            let client = config(roots).apply(Purpose::Api(Duration::from_secs(5)).builder(), false).resolve("registry.test", addr).build().unwrap();
            client.get(format!("https://registry.test:{}/v2/", addr.port())).send().await
        };
        let refused = get(Vec::new()).await.unwrap_err();
        assert!(format!("{refused:?}").contains("InvalidCertificate"), "{refused:?}");
        assert_eq!(get(vec![root]).await.unwrap().status(), 401);
    }

    #[test]
    fn an_authority_macos_calls_not_trusted_is_untrusted_when_trusting_it_would_do() {
        let (root, _, leaf, _) = root_and_leaf("Contoso TLS Inspection Root", "registry.test");
        let chain = vec![leaf.der().clone(), root.der().clone()];
        // How rustls-platform-verifier passes on macOS's errSecNotTrusted.
        let not_trusted = || {
            let message = std::io::Error::other("“Contoso TLS Inspection Root” certificate is not trusted: -67843");
            Some(TlsError::InvalidCertificate(CertificateError::Other(rustls::OtherError(Arc::new(message)))))
        };
        let (inspection, der) = classify(&config(Vec::new()), "registry.test", &chain, not_trusted(), &provider(), 0);
        assert_eq!(inspection.state, State::Untrusted, "{inspection:?}");
        assert_eq!(der.as_deref(), Some(root.der().as_ref()));
        // Trusting the root wouldn't fix a certificate for another name.
        let (inspection, der) = classify(&config(Vec::new()), "other.test", &chain, not_trusted(), &provider(), 0);
        assert_eq!(inspection.state, State::Failed, "{inspection:?}");
        assert!(der.is_none());
    }

    #[tokio::test]
    async fn nothing_listening_is_a_failed_check() {
        let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let (inspection, der) = check(&config(Vec::new()), "registry.test", Some(addr)).await;
        assert_eq!(inspection.state, State::Failed);
        assert!(inspection.detail.is_some());
        assert!(der.is_none());
    }
}
