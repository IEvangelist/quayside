//! Sandboxes on a real engine, end to end: the boot check, the container on its own kernel, a
//! read-only folder, the egress gateway allowing one host and nothing else, a restart, and removal.
//! An engine with no isolating runtime is skipped with its reason.
//!
//! ```text
//! cargo test --lib -- --ignored sandbox::live --test-threads=1
//! ```

use std::time::Duration;

use super::{egress::Network, isolation, *};
use crate::live::{ensure_image, on_every_engine, temp_dir};

/// An image with `sh` and `curl`, to try the network from inside.
const CURL: &str = "docker.io/curlimages/curl:8.11.1";

async fn sh(b: &Backend, s: &Sandbox, script: &str) -> (bool, String) {
    let (out, _) = exec(b, s, &["sh".into(), "-c".into(), script.into()], None, Duration::from_secs(60)).await.unwrap();
    (out.success, format!("{}{}", out.stdout, out.stderr).trim().to_string())
}

async fn end_to_end(b: Backend) {
    let offered = isolation::isolation(&b).await.unwrap();
    let Some(runtime) = offered.runtimes.first().cloned() else {
        eprintln!("skipped: {}", offered.reason.unwrap_or_default());
        return;
    };
    let check = isolation::boot_check(&b, runtime.name.as_deref()).await.unwrap();
    eprintln!("{}", check.message);
    if !check.ok {
        eprintln!("skipped: the runtime didn't isolate here");
        return;
    }
    ensure_image(&b, CURL).await;
    let folder = temp_dir("sandbox-share");
    std::fs::write(folder.join("hello.txt"), "from the host").unwrap();
    let new = |name: &str, network: Network| NewSandbox {
        name: name.into(),
        image: CURL.into(),
        runtime: runtime.name.clone(),
        network,
        shares: vec![Share { host: folder.display().to_string(), target: "/work".into(), writable: false }],
    };
    let verified = |r: Option<&str>| isolation::verified(b.kind, r).is_some();
    let mut open =
        validate(b.kind, new("quayside-live-open", Network::Allow { hosts: vec!["example.com".into()] }), &[], verified, |p| Path::new(p).is_dir()).unwrap();
    let mut closed = validate(b.kind, new("quayside-live-closed", Network::Off), &[], verified, |p| Path::new(p).is_dir()).unwrap();
    assert!(start(&b, &open).await.unwrap_err().to_string().contains("hasn't been reviewed"), "nothing starts before its review");
    open.approved = Some(fingerprint(&open));
    closed.approved = Some(fingerprint(&closed));

    start(&b, &open).await.unwrap();
    start(&b, &closed).await.unwrap();
    let result = async {
        let (_, kernel) = sh(&b, &open, "uname -r").await;
        assert_eq!(Some(kernel.as_str()), check.kernel.as_deref(), "the sandbox runs on the checked kernel");
        assert_eq!(sh(&b, &open, "cat /work/hello.txt").await, (true, "from the host".into()));
        assert!(!sh(&b, &open, "echo x > /work/new").await.0, "the folder is read-only");
        assert!(!folder.join("new").exists());

        let code = |url: &str, extra: &str| format!("curl -s -o /dev/null -m 15 -w '%{{http_code}}' {extra} {url}");
        assert_eq!(sh(&b, &open, &code("https://example.com", "")).await.1, "200", "a listed host answers");
        assert_eq!(sh(&b, &open, &code("https://github.com", "")).await.1, "000", "an unlisted one doesn't");
        assert_eq!(sh(&b, &open, &code("https://example.com:8443", "")).await.1, "000", "nor another port");
        assert_eq!(sh(&b, &open, &code("https://example.com", "--noproxy '*'")).await.1, "000", "and nothing gets around the gateway");
        assert_eq!(sh(&b, &closed, &code("https://example.com", "")).await.1, "000", "no network means none");

        stop(&b, &open).await.unwrap();
        assert_eq!(status_of(&open, b.kind, &b.containers().await.unwrap()), Status::Stopped);
        start(&b, &open).await.unwrap();
        assert_eq!(sh(&b, &open, &code("https://example.com", "")).await.1, "200", "the gateway comes back where the sandbox expects it");
    }
    .await;
    remove(&b, &open).await.unwrap();
    remove(&b, &closed).await.unwrap();
    let left = b.containers().await.unwrap();
    assert!(!left.iter().any(|c| c.name.contains(&open.id) || c.name.contains(&closed.id)), "nothing is left behind");
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name.contains(&open.id)));
    let _ = std::fs::remove_dir_all(&folder);
    result
}

on_every_engine!(end_to_end);
