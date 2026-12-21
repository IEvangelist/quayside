//! Live: real extensions from Docker Hub on WSL Containers, through a private Docker API endpoint.
//! Ignored by default; it downloads the pinned docker CLI into `target/` once.
//!
//! `cargo test --lib -- --ignored extensions::live --test-threads=1`

use std::{path::Path, time::Duration};

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    DockerCli, Extension,
    calls::{self, Call, ServiceRequest, StreamEvent, Target},
    commit, prepare, remove, server,
};
use crate::{dockerapi::live, engine::Backend};

fn log(line: String) {
    eprintln!("  {line}");
}

async fn install(backend: &Backend, data: &Path, address: &str, image: &str) -> Extension {
    let token = CancellationToken::new();
    let prepared = prepare(backend, data, image, &token, &mut log).await.expect("prepares");
    eprintln!("{image}: {:?}", prepared.permissions);
    commit(DockerCli::at(data, address), data, &prepared.extension.id, &token, &mut log).await.expect("installs")
}

async fn page(ext: &Extension, path: &str) -> String {
    let port = server::port(&live::tools_dir()).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().resolve(&format!("{}.localhost", ext.id), ([127, 0, 0, 1], port).into()).build().unwrap();
    let res = client.get(server::url(&ext.id, port, path)).send().await.expect("the UI server answers");
    assert!(res.status().is_success(), "{path}: {}", res.status());
    res.text().await.unwrap()
}

/// A UI-only extension: its files, the `ddClient` shim, `docker.cli.exec` (plain and streamed)
/// and the Docker API's lists.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WSL Containers; pulls docker/disk-usage-extension"]
async fn live_ui_extension() {
    let Some((backend, address)) = live::private_endpoint().await else { return };
    live::tools().await;
    let data = live::tools_dir();
    let ext = install(&backend, &data, &address, "docker/disk-usage-extension:0.2.9").await;
    assert!(ext.backend.is_none());
    let ui = ext.ui.clone().expect("a UI");
    assert!(!ui.external);

    let html = page(&ext, &ui.src).await;
    assert!(html.contains("/__quayside/ddclient.js"), "the shim goes in first");
    let shim = page(&ext, "__quayside/ddclient.js").await;
    assert!(shim.contains("const EXTENSION") && shim.contains(&ext.id));

    let docker = || DockerCli::at(&data, &address);
    let df = calls::exec(docker, &data, &ext, &Call { target: Target::Docker, cmd: "system".into(), args: vec!["df".into(), "--format".into(), "\"{{json .}}\"".into()] }).await.unwrap();
    assert_eq!(df.code, 0, "{}", df.stderr);
    assert!(df.stdout.contains("\"Type\""), "{}", df.stdout);

    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = lines.clone();
    calls::exec_stream(docker, &data, &ext, &Call { target: Target::Docker, cmd: "version".into(), args: vec!["--format".into(), "\"{{.Server.Version}}\"".into()] }, CancellationToken::new(), move |e| {
        seen.lock().unwrap().push(e);
    })
    .await
    .unwrap();
    let lines = std::mem::take(&mut *lines.lock().unwrap());
    assert!(matches!(lines.last(), Some(StreamEvent::Close(0))), "{lines:?}");
    assert!(lines.iter().any(|e| matches!(e, StreamEvent::Stdout(v) if !v.is_empty())));

    let containers = calls::api_get(&address, &calls::list_path("containers", &json!({ "all": true })).unwrap()).await.unwrap();
    assert!(containers.is_array());
    let images = calls::api_get(&address, &calls::list_path("images", &json!({})).unwrap()).await.unwrap();
    assert!(images.as_array().unwrap().iter().any(|i| i.to_string().contains("disk-usage-extension")), "the extension's image is listed");

    remove(DockerCli::at(&data, &address), &backend, &data, &ext.id, &mut log).await.unwrap();
    assert!(!super::dir(&data, &ext.id).exists());
}

/// A Compose backend that mounts the daemon's socket and serves `ddClient.extension.vm.service`
/// on its guest-services socket, through the bridge.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WSL Containers; pulls docker/volumes-backup-extension"]
async fn live_backend_extension() {
    let Some((backend, address)) = live::private_endpoint().await else { return };
    live::tools().await;
    let data = live::tools_dir();
    let ext = install(&backend, &data, &address, "docker/volumes-backup-extension:1.1.10").await;
    let spec = ext.backend.clone().expect("a backend");
    assert_eq!(spec.socket.as_deref(), Some("ext.sock"));
    assert!(spec.bridge_port.is_none(), "nothing is published on this PC");

    // The backend answers through the bridge once it's listening.
    let mut answer = Err(crate::engine::error::EngineError::Timeout(0));
    for _ in 0..60 {
        answer = calls::service(&DockerCli::at(&data, &address).unwrap(), &ext, &ServiceRequest { method: "GET".into(), url: "/volumes".into(), data: None, headers: None }).await;
        if answer.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let volumes = answer.expect("the backend answers through the bridge");
    eprintln!("/volumes: {volumes}");
    assert!(volumes.is_object() || volumes.is_array(), "{volumes}");

    // `vm.cli.exec` runs in the backend's container.
    let out = calls::exec(|| DockerCli::at(&data, &address), &data, &ext, &Call { target: Target::Vm, cmd: "ls".into(), args: vec!["/run/guest-services".into()] }).await.unwrap();
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("ext.sock"), "{}", out.stdout);

    remove(DockerCli::at(&data, &address), &backend, &data, &ext.id, &mut log).await.unwrap();
    let left = backend.containers().await.unwrap();
    assert!(!left.iter().any(|c| c.compose_project.as_deref() == Some(super::project(&ext.id).as_str())), "the backend is gone");
    // Images its backend pulled for itself.
    for image in ["busybox:latest", "felipecruz/alpine-tar-zstd:latest", "justincormack/nsenter1:latest"] {
        let _ = backend.remove(crate::engine::ObjectType::Image, image, false).await;
    }
}
