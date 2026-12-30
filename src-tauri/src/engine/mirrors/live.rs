//! Live checks for registry mirrors (docs/specs/w1-registry-mirrors.md), generated per engine like
//! the rest of the live suite:
//!
//! ```text
//! cargo test --lib -- --ignored engine::mirrors::live --test-threads=1
//! ```
//!
//! The mirror always runs in the engine, never as a listener of Quayside's own: a `registry:2`
//! pull-through cache of Docker Hub, which logs every request it serves.

use std::time::{Duration, Instant};

use super::{Saved, SavedRegistry, Upstream, engines, parse_mirror};
use crate::{
    engine::{ACTION_TIMEOUT, Backend, EnvVar, ObjectType, PortSpec, RunSpec, VolumeSpec, model::EngineKind, proxy::engines::ApplyState},
    live::{args, ensure_image, run, temp_dir},
    locks::RwLockExt,
};

/// registry:2, pinned: the pull-through mirror.
const REGISTRY: &str = "docker.io/library/registry@sha256:a3d8aaa63ed8681a604f1dea0aa03f100d5895b6a58ace528858a7b332415373";
/// docker:29-dind, pinned: dockerd, to check settings with `dockerd --validate` and to pull
/// through a mirror Apply wrote.
const DIND: &str = "docker.io/library/docker@sha256:2e5afaf0dca61bfd7da2939d4d446772b9fdcd2f9da0d18a4613d4a454dfb30c";
/// buildpack-deps:noble-curl, pinned: Ubuntu 24.04, as Docker Engine's distro has it, without dockerd.
const UBUNTU: &str = "docker.io/library/buildpack-deps@sha256:02a8f5c7f6c0ffcc3241a0eb1680adead4a96b9ddec0917a1b0ec0642333f8c7";

/// Stands in for systemd in a container: records what it's asked.
const SYSTEMCTL: &str = "#!/bin/sh\necho \"$*\" >> /tmp/systemctl.log\nexit 0\n";

/// The name dockerd in Docker reaches the mirror by on their network.
const MIRROR_HOST: &str = "mirror";

crate::live::on_every_engine!(
    each_engine_says_where_it_pulls_from,
    quayside_reads_through_a_pull_through_mirror,
    daemon_json_apply_edits_checks_and_reloads,
    apply_has_docker_engine_pull_through_the_mirror,
    apply_has_podman_pull_through_the_mirror,
);

/// A host port for this engine, so a container left behind on one engine doesn't block another.
fn port(b: &Backend, base: u16) -> u16 {
    base + match b.kind {
        EngineKind::Wslc => 0,
        EngineKind::Docker => 100,
        EngineKind::Podman => 200,
        EngineKind::Apple => 300,
        EngineKind::WindowsContainers => 400,
    }
}

/// Removes containers with their anonymous volumes: registry:2 and docker:dind keep their data in one.
async fn clear(b: &Backend, names: &[&str]) {
    let remove = if b.kind == EngineKind::Wslc { "remove" } else { "rm" };
    for name in names {
        let _ = b.run(args(&[remove, "--force", "--volumes", name]), ACTION_TIMEOUT).await;
    }
}

fn mounted(dir: &std::path::Path) -> VolumeSpec {
    VolumeSpec { source: dir.display().to_string(), target: "/in".into(), read_only: true }
}

async fn sh(b: &Backend, name: &str, script: &str) -> String {
    run(b, &["exec", name, "sh", "-c", script]).await
}

/// Runs a script in the container that may fail, returning whether it did and what it said.
async fn try_sh(b: &Backend, name: &str, script: &str) -> Result<String, String> {
    b.run(args(&["exec", name, "sh", "-c", script]), ACTION_TIMEOUT).await.map_err(|e| format!("{e} {}", e.detail().unwrap_or_default()))
}

async fn logs(b: &Backend, name: &str) -> String {
    b.run(args(&["logs", name]), ACTION_TIMEOUT).await.unwrap_or_default()
}

/// Waits until `check` holds, or fails after `limit` with `what`.
async fn wait_until<F, Fut>(what: &str, limit: Duration, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let started = Instant::now();
    while !check().await {
        assert!(started.elapsed() < limit, "timed out after {limit:?} waiting for {what}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A pull-through mirror of Docker Hub in the engine.
fn mirror_spec(name: &str) -> RunSpec {
    RunSpec {
        name: Some(name.into()),
        image: REGISTRY.into(),
        env: vec![EnvVar { key: "REGISTRY_PROXY_REMOTEURL".into(), value: "https://registry-1.docker.io".into() }],
        ..Default::default()
    }
}

fn hub_list(mirror: &str) -> Vec<Upstream> {
    vec![Upstream { upstream: "docker.io".into(), label: "Docker Hub".into(), mirrors: vec![parse_mirror(mirror).unwrap()], locked: false, source: None }]
}

/// Every engine's row, read the way Settings reads it: WSL Containers and a Docker Engine Quayside
/// doesn't run can't take mirrors from Quayside, and the second read within the minute is the kept one.
async fn each_engine_says_where_it_pulls_from(b: Backend) {
    let started = Instant::now();
    let row = engines::status(&b, true).await;
    eprintln!("{}: {:?}. {} (read in {:?})", row.name, row.state, row.summary, started.elapsed());
    assert_ne!(row.state, ApplyState::Failed, "{}", row.summary);
    match b.kind {
        EngineKind::Wslc => assert_eq!(row.state, ApplyState::Unsupported),
        EngineKind::Docker if !b.in_wsl() => assert!(row.state == ApplyState::ReadOnly && row.elsewhere.is_some(), "{row:?}"),
        EngineKind::Podman if crate::engine::podman::NATIVE => assert!(matches!(row.state, ApplyState::Applied | ApplyState::NotApplied), "{row:?}"),
        _ => {}
    }
    let started = Instant::now();
    assert_eq!(engines::status(&b, false).await, row);
    assert!(started.elapsed() < Duration::from_millis(50), "{:?}", started.elapsed());
}

/// Quayside's own reads go through a pull-through mirror in the engine, published on 127.0.0.1:
/// an image's index, manifest and config come from the mirror. With the mirror gone, reads fall
/// back to Docker Hub and skip it from then on.
async fn quayside_reads_through_a_pull_through_mirror(b: Backend) {
    ensure_image(&b, REGISTRY).await;
    let name = &crate::live::name();
    let host_port = port(&b, 23400);
    clear(&b, &[name]).await;
    let mut spec = mirror_spec(name);
    spec.ports = vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host_port), container_port: 5000, protocol: "tcp".into() }];
    b.run_container(&spec).await.unwrap();
    let address = format!("http://127.0.0.1:{host_port}");
    crate::live::http_get(&format!("{address}/v2/"), Duration::from_secs(60)).await;

    let before = super::SAVED.read_safe().clone();
    *super::SAVED.write_safe() = Some(Some(Saved { registries: vec![SavedRegistry { upstream: "docker.io".into(), mirrors: vec![address.clone()] }] }));
    let mirror = parse_mirror(&address).unwrap();
    let served = super::usage(&mirror).served;
    let started = Instant::now();
    let through = crate::layers::remote::resolve("alpine:3.21", Some("linux/amd64")).await;
    let took = started.elapsed();
    let mirror_log = logs(&b, name).await;
    let read = super::usage(&mirror).served - served;
    eprintln!("alpine:3.21 resolved through the mirror in {took:?}, {read} reads from it");

    clear(&b, &[name]).await;
    let started = Instant::now();
    let around = crate::layers::remote::resolve("alpine:3.21", Some("linux/amd64")).await;
    let fallback = started.elapsed();
    let skipped = !super::usable(&mirror);
    *super::SAVED.write_safe() = before;
    eprintln!("with the mirror gone, resolved from Docker Hub in {fallback:?}");

    let through = through.unwrap();
    assert!(read >= 3, "the index, the manifest and the config came from the mirror: {read}\n{mirror_log}");
    assert!(mirror_log.contains("/v2/library/alpine/manifests/3.21"), "{mirror_log}");
    assert_eq!(around.unwrap().digest, through.digest, "Docker Hub has the same image");
    assert!(skipped, "a mirror that's gone is skipped");
}

/// What Apply runs as root in Docker Engine's distro, run as root in a container: `daemon.json`
/// gains `registry-mirrors` and keeps everything else, `dockerd --validate` checks it first and
/// turns away settings dockerd wouldn't start with, a file that changed after Quayside read it is
/// left alone, and taking the mirrors out leaves the rest.
async fn daemon_json_apply_edits_checks_and_reloads(b: Backend) {
    let dir = temp_dir("mirror-scripts");
    for (file, bytes) in [
        ("docker-read.sh", engines::DOCKER_READ),
        ("docker-apply.sh", engines::DOCKER_APPLY),
        ("docker-reload.sh", engines::DOCKER_RELOAD),
        ("systemctl", SYSTEMCTL),
    ] {
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    let original = "{\n  \"log-driver\": \"json-file\",\n  \"insecure-registries\": [\"10.0.0.5:5000\"]\n}\n";
    let list = hub_list("https://mirror.gcr.io");
    for (image, validates) in [(DIND, true), (UBUNTU, false)] {
        let name = &crate::live::name();
        clear(&b, &[name]).await;
        ensure_image(&b, image).await;
        b.run_container(&RunSpec {
            name: Some(name.into()),
            image: image.into(),
            entrypoint: Some("sleep".into()),
            args: Some(vec!["600".into()]),
            volumes: vec![mounted(&dir)],
            ..Default::default()
        })
        .await
        .unwrap();
        sh(&b, name, "cp /in/systemctl /usr/local/bin/systemctl && chmod 755 /usr/local/bin/systemctl && mkdir -p /run/systemd/system /etc/docker").await;
        std::fs::write(dir.join("original.json"), original).unwrap();
        sh(&b, name, "cp /in/original.json /etc/docker/daemon.json").await;

        let facts = engines::parse_docker_facts(&sh(&b, name, "sh /in/docker-read.sh").await);
        assert_eq!((facts.dockerd, facts.content.as_deref()), (validates, Some(original)), "{image}");
        let row = engines::docker_in_wsl_state("live", &facts, &list);
        assert_eq!(row.state, ApplyState::NotApplied, "{image}: {}", row.summary);
        let want = vec!["https://mirror.gcr.io".to_string()];
        let after = engines::daemon_json_after(facts.content.as_deref(), &want).unwrap();
        std::fs::write(dir.join("after.json"), &after).unwrap();
        let sha = facts.sha.clone().unwrap();
        let stamp = engines::stamp(&want);

        // Read, then changed by someone else: Apply leaves it alone.
        let stale = try_sh(&b, name, &format!("sh /in/docker-apply.sh /etc/docker/daemon.json {} {stamp} < /in/after.json", "0".repeat(64))).await;
        assert!(stale.as_ref().is_err_and(|e| e.contains("changed after Quayside read it")), "{image}: {stale:?}");
        assert_eq!(sh(&b, name, "cat /etc/docker/daemon.json").await, original);

        let applied = sh(&b, name, &format!("sh /in/docker-apply.sh /etc/docker/daemon.json {sha} {stamp} < /in/after.json")).await;
        assert!(applied.contains("reloaded=systemd"), "{image}: {applied}");
        assert_eq!(sh(&b, name, "cat /etc/docker/daemon.json").await, after, "{image}");
        assert!(
            after.starts_with("{\n  \"log-driver\": \"json-file\",\n  \"insecure-registries\": [\"10.0.0.5:5000\"],\n  \"registry-mirrors\": ["),
            "{after}"
        );
        assert_eq!(sh(&b, name, "cat /etc/quayside/daemon.json.before-mirrors").await, original, "{image}: the file before is kept");
        assert!(sh(&b, name, "cat /tmp/systemctl.log").await.contains("reload docker"), "{image}");
        let written = engines::parse_docker_facts(&sh(&b, name, "sh /in/docker-read.sh").await);
        assert_eq!(written.stamp.as_deref(), Some(stamp.as_str()));
        let waiting = engines::docker_in_wsl_state("live", &written, &list);
        assert_eq!(waiting.state, ApplyState::NeedsRestart, "{image}: no dockerd runs here to read it: {}", waiting.summary);

        if validates {
            std::fs::write(dir.join("bad.json"), "{\"registry-mirrors\": [\"ftp://mirror.contoso.com\"]}\n").unwrap();
            let sha = written.sha.clone().unwrap();
            let refused = try_sh(&b, name, &format!("sh /in/docker-apply.sh /etc/docker/daemon.json {sha} {stamp} < /in/bad.json")).await;
            assert!(refused.as_ref().is_err_and(|e| e.contains("Docker Engine won't take these settings") && e.contains("ftp")), "{refused:?}");
            assert_eq!(sh(&b, name, "cat /etc/docker/daemon.json").await, after, "settings dockerd won't take are never written");
        }

        // Taking the mirrors out keeps the rest.
        let cleared = engines::daemon_json_after(written.content.as_deref(), &[]).unwrap();
        std::fs::write(dir.join("cleared.json"), &cleared).unwrap();
        sh(&b, name, &format!("sh /in/docker-apply.sh /etc/docker/daemon.json {} {} < /in/cleared.json", written.sha.unwrap(), engines::stamp(&[]))).await;
        assert_eq!(sh(&b, name, "cat /etc/docker/daemon.json").await, original, "{image}");
        clear(&b, &[name]).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real thing, where the engine can run Docker in Docker: dockerd starts without mirrors, Apply
/// writes `daemon.json` and reloads it, `docker info` shows the mirror without a restart, and a pull
/// goes through the mirror, which logs it.
async fn apply_has_docker_engine_pull_through_the_mirror(b: Backend) {
    if b.kind != EngineKind::Docker {
        eprintln!("skipped: needs privileged Docker in Docker; this is {}", b.kind.display_name());
        return;
    }
    ensure_image(&b, REGISTRY).await;
    ensure_image(&b, DIND).await;
    let (net, mirror, dind) = (crate::live::named("net"), crate::live::named("mirror"), crate::live::named("dind"));
    clear(&b, &[&dind, &mirror]).await;
    let _ = b.remove(ObjectType::Network, &net, true).await;
    let dir = temp_dir("mirror-dind");
    for (file, bytes) in [("docker-read.sh", engines::DOCKER_READ), ("docker-apply.sh", engines::DOCKER_APPLY)] {
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    run(&b, &["network", "create", &net]).await;
    let mut spec = mirror_spec(&mirror);
    spec.network = Some(net.clone());
    // dockerd looks the mirror up as a host name, which can't be as long as the container's name.
    spec.network_aliases = vec![MIRROR_HOST.into()];
    b.run_container(&spec).await.unwrap();
    let volume = format!("{}:/in:ro", dir.display());
    run(&b, &["run", "-d", "--privileged", "--name", &dind, "--network", &net, "-v", &volume, DIND, "dockerd", "--host=unix:///var/run/docker.sock"]).await;
    wait_until("dockerd in Docker", Duration::from_secs(90), || async { b.run(args(&["exec", &dind, "docker", "info"]), ACTION_TIMEOUT).await.is_ok() }).await;

    let list = hub_list(&format!("http://{MIRROR_HOST}:5000"));
    let facts = engines::parse_docker_facts(&sh(&b, &dind, "sh /in/docker-read.sh").await);
    let row = engines::docker_in_wsl_state("dind", &facts, &list);
    assert_eq!(row.state, ApplyState::NotApplied, "{}", row.summary);
    let want = vec![format!("http://{MIRROR_HOST}:5000")];
    std::fs::write(dir.join("after.json"), engines::daemon_json_after(facts.content.as_deref(), &want).unwrap()).unwrap();
    let sha = facts.sha.clone().unwrap_or_else(|| "none".into());
    let applied = sh(&b, &dind, &format!("sh /in/docker-apply.sh {} {sha} {} < /in/after.json", facts.file, engines::stamp(&want))).await;
    assert!(applied.contains("reloaded=signal"), "{applied}");
    let started = Instant::now();
    wait_until("dockerd to reload its mirrors", Duration::from_secs(15), || async {
        let info = b.run(args(&["exec", &dind, "docker", "info", "--format", "{{json .RegistryConfig.Mirrors}}"]), ACTION_TIMEOUT).await.unwrap_or_default();
        info.contains(&format!("{MIRROR_HOST}:5000"))
    })
    .await;
    eprintln!("dockerd took the mirror {:?} after Apply, without a restart", started.elapsed());
    let reread = engines::parse_docker_facts(&sh(&b, &dind, "sh /in/docker-read.sh").await);
    assert_eq!(engines::docker_in_wsl_state("dind", &reread, &list).state, ApplyState::Applied);

    let pulled = b.run(args(&["exec", &dind, "docker", "pull", "hello-world:latest"]), Duration::from_secs(300)).await;
    let mirror_log = logs(&b, &mirror).await;
    clear(&b, &[&dind, &mirror]).await;
    let _ = b.remove(ObjectType::Network, &net, true).await;
    let _ = std::fs::remove_dir_all(&dir);
    pulled.unwrap();
    assert!(mirror_log.contains("/v2/library/hello-world/manifests/latest"), "the pull went through the mirror:\n{mirror_log}");
}

/// Podman on Linux pulls through the mirror Apply writes into its `registries.conf.d`. The mirror
/// runs in Podman, published on 127.0.0.1, and logs the pull.
async fn apply_has_podman_pull_through_the_mirror(b: Backend) {
    if b.kind != EngineKind::Podman || !crate::engine::podman::NATIVE {
        eprintln!("skipped: Apply writes mirrors for a pull here only for Podman on Linux; this is {}", b.kind.display_name());
        return;
    }
    ensure_image(&b, REGISTRY).await;
    let (name, image) = (&crate::live::name(), "docker.io/library/hello-world:latest");
    let host_port = port(&b, 23410);
    clear(&b, &[name]).await;
    let mut spec = mirror_spec(name);
    spec.ports = vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host_port), container_port: 5000, protocol: "tcp".into() }];
    b.run_container(&spec).await.unwrap();
    let address = format!("127.0.0.1:{host_port}");
    crate::live::http_get(&format!("http://{address}/v2/"), Duration::from_secs(60)).await;

    let path = engines::native_conf_path().expect("a home folder");
    let file_before = std::fs::read_to_string(&path).ok();
    let list_before = super::SAVED.read_safe().clone();
    *super::SAVED.write_safe() = Some(Some(Saved { registries: vec![SavedRegistry { upstream: "docker.io".into(), mirrors: vec![address.clone()] }] }));
    let applied = engines::apply(&b).await;
    let conf = std::fs::read_to_string(&path).unwrap_or_default();
    // Removed to watch it come through the mirror; one that was here before is left pulled.
    let had = b.inspect(ObjectType::Image, image).await.is_ok();
    let _ = b.remove(ObjectType::Image, image, true).await;
    let pulled = b.run(args(&["pull", image]), Duration::from_secs(300)).await;
    let mirror_log = logs(&b, name).await;

    *super::SAVED.write_safe() = list_before;
    match file_before {
        Some(text) => std::fs::write(&path, text).unwrap(),
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    if !had {
        let _ = b.remove(ObjectType::Image, image, true).await;
    } else if pulled.is_err() {
        let _ = b.run(args(&["pull", image]), Duration::from_secs(300)).await;
    }
    clear(&b, &[name]).await;
    let row = applied.unwrap();
    assert_eq!(row.state, ApplyState::Applied, "{}", row.summary);
    assert!(conf.contains(&format!("location = \"{address}\"\ninsecure = true")), "{conf}");
    pulled.unwrap();
    assert!(mirror_log.contains("/v2/library/hello-world/manifests/latest"), "the pull went through the mirror:\n{mirror_log}");
}
