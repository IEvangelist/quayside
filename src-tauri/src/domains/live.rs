//! Local domains on a real engine: nginx published on 127.0.0.1, labelled as a Compose service with
//! a `dev.quayside.domain` label of its own, gets its names from the engine's own container list
//! and inspect output, and each name reaches nginx through the proxy, over HTTPS with the
//! certificate authority trusted in memory only and over plain HTTP. A second container, run from
//! an image committed from the first, carries the same labels from its image, and gets none of
//! them. The proxy listens on ports the system picks; nothing touches this computer's certificate
//! stores.
//!
//! ```text
//! cargo test --lib -- --ignored domains::live --test-threads=1
//! ```

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http::{Request, StatusCode, header};
use http_body_util::{BodyExt, Empty};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use super::{ca, label_in, names, proxy, read_labels};
use crate::{
    engine::{Backend, EnvVar, ObjectType, PortSpec, RunSpec, ops::CommitSpec},
    live::{NGINX, ensure_image, named, on_every_engine},
};

async fn clear(b: &Backend, containers: [&str; 2], image: &str) {
    for name in containers {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
    let _ = b.remove(ObjectType::Image, image, true).await;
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
    let (web_name, imposter_name, labelled) = (named("web"), named("imposter"), format!("{}:1", named("labelled")));
    clear(&b, [&web_name, &imposter_name], &labelled).await;
    ensure_image(&b, NGINX).await;
    let label = |key: &str, value: &str| EnvVar { key: key.into(), value: value.into() };
    let published = || vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: None, container_port: 80, protocol: "tcp".into() }];
    b.run_container(&RunSpec {
        name: Some(web_name.clone()),
        image: NGINX.into(),
        ports: published(),
        labels: vec![
            label("com.docker.compose.project", "quayside-live"),
            label("com.docker.compose.service", "web"),
            label(names::LABEL, "docs.quayside-live.localhost, *.docs.quayside-live.localhost"),
        ],
        ..Default::default()
    })
    .await
    .unwrap();
    // An image whose own labels say what the first container's said, as a third party's could.
    let mut quiet = |_: String| {};
    let commit = CommitSpec { reference: labelled.clone(), message: None, author: None, pause: false };
    b.commit(&web_name, &commit, CancellationToken::new(), &mut quiet).await.unwrap();
    b.run_container(&RunSpec { name: Some(imposter_name.clone()), image: labelled.clone(), ports: published(), ..Default::default() }).await.unwrap();

    // The names come from what the engine lists and inspects, as the app reads them.
    let containers = b.containers().await.unwrap();
    let id_of = |name: &str| containers.iter().find(|c| c.name == name).map(|c| c.id.clone()).unwrap_or_else(|| panic!("{name} isn't in {containers:?}"));
    let (web, imposter) = (id_of(&web_name), id_of(&imposter_name));
    let inspected = b.inspect(ObjectType::Container, &imposter).await.unwrap();
    assert!(label_in(&inspected).is_some(), "{}: the imposter has the label, from its image", b.kind.display_name());
    let images = Mutex::new(HashMap::new());
    let ours = read_labels(&b, &web, &images).await.expect("the container and its image are read");
    let theirs = read_labels(&b, &imposter, &images).await.expect("the container and its image are read");
    assert_eq!((ours.domain.is_some(), ours.compose, ours.ignored.len()), (true, true, 0), "{}: {ours:?}", b.kind.display_name());
    assert_eq!((theirs.domain.is_none(), theirs.compose, theirs.ignored.len()), (true, false, 3), "{}: {theirs:?}", b.kind.display_name());
    let known = names::Known { labels: HashMap::from([(web.clone(), ours), (imposter.clone(), theirs)]), stacks: HashMap::new() };
    let table = names::build(Some(b.kind), &containers, &known);
    let web_host = format!("{web_name}.localhost");
    for name in ["docs.quayside-live.localhost", "en.docs.quayside-live.localhost", "web.quayside-live.localhost", web_host.as_str()] {
        assert_eq!(table.lookup(name).map(|r| r.container.as_str()), Some(web_name.as_str()), "{name} in {:?}", table.routes);
    }
    assert_eq!(table.lookup(&format!("{imposter_name}.localhost")).map(|r| (r.app.clone(), r.source)), Some((None, names::Source::Container)));
    assert!(table.conflicts.is_empty(), "the image's labels claim nothing: {:?}", table.conflicts);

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
        let answer = get(https_port, "docs.quayside-live.localhost", Some(&authority)).await;
        if answer.as_ref().is_ok_and(|(status, _)| *status == StatusCode::OK) || started.elapsed() > Duration::from_secs(30) {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let (status, body) = answer.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Welcome to nginx!"), "{body}");
    let (status, body) = get(http_port, "en.docs.quayside-live.localhost", None).await.unwrap();
    assert!(status == StatusCode::OK && body.contains("Welcome to nginx!"), "a wildcard name over plain HTTP: {status} {body}");
    eprintln!(
        "{}: docs.quayside-live.localhost and en.docs.quayside-live.localhost reach {web_name} through ports {http_port} and {https_port}",
        b.kind.display_name()
    );

    cancel.cancel();
    clear(&b, [&web_name, &imposter_name], &labelled).await;
}

on_every_engine!(names_open_containers_over_https);
