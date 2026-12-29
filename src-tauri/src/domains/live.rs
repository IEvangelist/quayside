//! Local domains on a real engine: nginx published on 127.0.0.1 with a `dev.quayside.domain` label
//! gets its names from the engine's own container list and inspect output, and each name reaches
//! nginx through the proxy, over HTTPS with the certificate authority trusted in memory only and
//! over plain HTTP. The proxy listens on ports the system picks; nothing touches this computer's
//! certificate stores.
//!
//! ```text
//! cargo test --lib -- --ignored domains::live --test-threads=1
//! ```

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use http::{Request, StatusCode, header};
use http_body_util::{BodyExt, Empty};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use super::{ca, label_in, names, proxy};
use crate::{
    engine::{Backend, EnvVar, ObjectType, PortSpec, RunSpec},
    live::{NGINX, ensure_image, on_every_engine},
};

const WEB: &str = "quayside-live-domains-web";

async fn clear(b: &Backend) {
    let _ = b.remove(ObjectType::Container, WEB, true).await;
}

/// `GET /` for `host` on `port`, over TLS trusting only `authority` when it's given.
async fn get(port: u16, host: &str, authority: Option<&ca::Authority>) -> Result<(StatusCode, String), String> {
    let stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).await.map_err(|e| e.to_string())?;
    let req = Request::builder().uri("/").header(header::HOST, host).body(Empty::<Bytes>::new()).map_err(|e| e.to_string())?;
    let response = match authority {
        Some(authority) => {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(authority.der().clone()).map_err(|e| e.to_string())?;
            let config = rustls::ClientConfig::builder_with_provider(crate::http::inspect::provider())
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth();
            let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
            let tls = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream).await.map_err(|e| e.to_string())?;
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await.map_err(|e| e.to_string())?;
            tokio::spawn(connection);
            sender.send_request(req).await.map_err(|e| e.to_string())?
        }
        None => {
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
            tokio::spawn(connection);
            sender.send_request(req).await.map_err(|e| e.to_string())?
        }
    };
    let status = response.status();
    let body = response.into_body().collect().await.map_err(|e| e.to_string())?.to_bytes();
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

async fn names_open_containers_over_https(b: Backend) {
    clear(&b).await;
    ensure_image(&b, NGINX).await;
    b.run_container(&RunSpec {
        name: Some(WEB.into()),
        image: NGINX.into(),
        ports: vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: None, container_port: 80, protocol: "tcp".into() }],
        labels: vec![EnvVar { key: names::LABEL.into(), value: "docs.localhost, *.docs.localhost".into() }],
        ..Default::default()
    })
    .await
    .unwrap();

    // The names come from what the engine lists and inspects, as the app reads them.
    let containers = b.containers().await.unwrap();
    let web = containers.iter().find(|c| c.name == WEB).unwrap_or_else(|| panic!("{WEB} isn't in {containers:?}"));
    let inspected = b.inspect(ObjectType::Container, &web.id).await.unwrap();
    let label = label_in(&inspected);
    assert_eq!(label.as_deref(), Some("docs.localhost, *.docs.localhost"), "{}", b.kind.display_name());
    let table = names::build(Some(b.kind), &containers, &HashMap::from([(web.id.clone(), label.unwrap())]));
    for name in ["docs.localhost", "en.docs.localhost", "quayside-live-domains-web.localhost"] {
        assert_eq!(table.lookup(name).map(|r| r.container.as_str()), Some(WEB), "{name} in {:?}", table.routes);
    }

    let shared = proxy::Shared::new(Arc::new(ca::Resolver::default()), Box::new(|| {}));
    shared.set_table(table);
    let (authority, _) = ca::tests::authority_now();
    let authority = Arc::new(authority);
    shared.resolver.set(Some(authority.clone()));
    let cancel = CancellationToken::new();
    let http = proxy::bind_pair(&[0]).0.expect("a free port");
    let https = proxy::bind_pair(&[0]).0.expect("a free port");
    let (http_port, https_port) = (http.port, https.port);
    proxy::serve(http, shared.clone(), None, cancel.clone());
    proxy::serve(https, shared.clone(), Some(proxy::tls_config(shared.resolver.clone()).unwrap()), cancel.clone());

    // nginx takes a moment to start listening.
    let started = Instant::now();
    let answer = loop {
        let answer = get(https_port, "docs.localhost", Some(&authority)).await;
        if answer.as_ref().is_ok_and(|(status, _)| *status == StatusCode::OK) || started.elapsed() > Duration::from_secs(30) {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let (status, body) = answer.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Welcome to nginx!"), "{body}");
    let (status, body) = get(http_port, "en.docs.localhost", None).await.unwrap();
    assert!(status == StatusCode::OK && body.contains("Welcome to nginx!"), "a wildcard name over plain HTTP: {status} {body}");
    eprintln!("{}: docs.localhost and en.docs.localhost reach {WEB} through ports {http_port} and {https_port}", b.kind.display_name());

    cancel.cancel();
    clear(&b).await;
}

on_every_engine!(names_open_containers_over_https);
