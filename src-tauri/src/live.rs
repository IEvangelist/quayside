//! Live checks that run the same workflow on every engine, so WSL Containers, Docker Engine and
//! Podman are held to one bar. Each test is generated once per engine and ignored by default:
//!
//! ```text
//! cargo test --lib -- --ignored ::docker --test-threads=1    # one engine
//! cargo test --lib -- --ignored live:: --test-threads=1      # every engine
//! ```
//!
//! Tests use their own `quayside-live-*` names and remove what they create. They pull small public
//! images (alpine, busybox, nginx, registry, postgres and redis) when they're missing. Keep one
//! thread per engine: prune and the Compose tests see everything on the engine.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        self, ACTION_TIMEOUT, Backend, ContainerAction, ObjectType, PruneTarget, RunSpec,
        build::{BuildSpec, StepStatus},
        compose,
        error::EngineError,
        images::ImageFileOp,
        model::*,
        parse::apply_pull_line,
        volumes::VolumeOp,
    },
    streams::{Signal, stream_lines},
};

pub const ALPINE: &str = "alpine:3.21";
pub const NGINX: &str = "nginx:1.29-alpine";
pub const REGISTRY: &str = "registry:2";

/// Generates `<test>::wslc`, `<test>::docker` and `<test>::podman` from `async fn <test>(Backend)`.
macro_rules! on_every_engine {
    ($($test:ident),* $(,)?) => {$(
        mod $test {
            #[tokio::test(flavor = "multi_thread")]
            #[ignore = "live: needs WSL Containers"]
            async fn wslc() {
                if let Some(b) = $crate::live::backend($crate::engine::model::EngineKind::Wslc).await {
                    super::$test(b).await
                }
            }
            #[tokio::test(flavor = "multi_thread")]
            #[ignore = "live: needs Docker Engine"]
            async fn docker() {
                if let Some(b) = $crate::live::backend($crate::engine::model::EngineKind::Docker).await {
                    super::$test(b).await
                }
            }
            #[tokio::test(flavor = "multi_thread")]
            #[ignore = "live: needs Podman"]
            async fn podman() {
                if let Some(b) = $crate::live::backend($crate::engine::model::EngineKind::Podman).await {
                    super::$test(b).await
                }
            }
        }
    )*};
}
pub(crate) use on_every_engine;

/// The engine, ready to use. An engine that isn't installed is skipped with a note, so the suite runs
/// on PCs with only some engines; set `QUAYSIDE_LIVE_STRICT=1` to fail instead. An installed engine
/// that isn't ready always fails, with the reason.
pub async fn backend(kind: EngineKind) -> Option<Backend> {
    let state_dir = std::env::temp_dir().join("quayside-live-state");
    let _ = std::fs::create_dir_all(&state_dir);
    engine::docker::set_state_dir(state_dir);
    let mut detection = engine::detect(kind).await;
    if let (EngineState::SetupRequired { .. }, Some(fresh)) = (&detection.state, detection.backend()) {
        // The same path as the app's Set Up button.
        eprintln!("setting up {}", kind.display_name());
        let setup = engine::cli::run(&fresh.exe, &fresh.args_setup().unwrap(), Duration::from_secs(1200)).await;
        assert!(setup.is_ok(), "couldn't set up {}: {setup:?}", kind.display_name());
        detection = engine::detect(kind).await;
    }
    if let (EngineState::Stopped { machine, .. }, Some(stopped)) = (&detection.state, detection.backend()) {
        // The same path as the app's Start button.
        eprintln!("starting {machine}");
        stopped.keep_alive();
        stopped.before_start().await.unwrap();
        let started = engine::cli::run(&stopped.exe, &stopped.args_start(machine).unwrap(), Duration::from_secs(300)).await;
        assert!(started.is_ok(), "couldn't start {machine}: {started:?}");
        detection = engine::detect(kind).await;
    }
    if matches!(detection.state, EngineState::Missing { .. }) && std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none() {
        eprintln!("skipped: {} isn't installed", kind.display_name());
        return None;
    }
    assert!(detection.state.is_ready(), "{} isn't ready: {:?}", kind.display_name(), detection.state);
    let backend = detection.backend().expect("a ready engine has an executable");
    backend.keep_alive();
    eprintln!("{} via {} {}", kind.display_name(), backend.exe.display(), backend.prefix.join(" "));
    Some(backend)
}

/// The test fixtures folder, `src-tauri/tests/fixtures`.
pub fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(path)
}

pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn args(items: &[&str]) -> Vec<String> {
    engine::strings(items)
}

/// Runs an engine command, panicking with the engine's error if it fails.
pub async fn run(b: &Backend, items: &[&str]) -> String {
    match b.run(args(items), ACTION_TIMEOUT).await {
        Ok(out) => out,
        Err(e) => panic!("{} {}: {e:?}", b.kind.display_name(), items.join(" ")),
    }
}

/// Pulls an image unless the engine already has it.
pub async fn ensure_image(b: &Backend, reference: &str) {
    if b.inspect(ObjectType::Image, reference).await.is_err() {
        run(b, &["pull", reference]).await;
    }
}

/// Removes a leftover container from an earlier failed run.
async fn clear(b: &Backend, name: &str) {
    let _ = b.remove(ObjectType::Container, name, true).await;
}

async fn container(b: &Backend, name: &str) -> Option<Container> {
    b.containers().await.unwrap().into_iter().find(|c| c.name == name)
}

/// Polls until `check` holds, or fails after `limit`.
async fn wait_for<F, Fut>(what: &str, limit: Duration, mut check: F)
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

pub async fn http_get(url: &str, limit: Duration) -> (u16, String) {
    let started = Instant::now();
    loop {
        match reqwest::get(url).await {
            Ok(response) => {
                let status = response.status().as_u16();
                return (status, response.text().await.unwrap_or_default());
            }
            Err(e) if started.elapsed() > limit => panic!("{url}: {e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
}

/// A host port for this engine. Engines share Windows' ports, and a container left behind by a
/// failed run on one engine mustn't block the same test on another.
fn port(b: &Backend, base: u16) -> u16 {
    base + match b.kind {
        EngineKind::Wslc => 0,
        EngineKind::Docker => 100,
        EngineKind::Podman => 200,
        EngineKind::Apple => 300,
        EngineKind::WindowsContainers => 400,
    }
}

fn spec(name: &str, image: &str, command: &str) -> RunSpec {
    RunSpec { name: Some(name.into()), image: image.into(), command: Some(command.into()), ..Default::default() }
}

on_every_engine!(
    lifecycle,
    labels_and_health,
    logs,
    events,
    pull_progress,
    volumes_and_networks,
    ports_bind_mounts_and_dns,
    exec_detached,
    interactive_exec,
    files,
    recreate,
    restart_policy,
    image_history_and_tag,
    registry_push,
    save_load_import,
    build,
    disk_usage,
    volume_tools,
    network_tools,
    prune,
    compose_app,
    versions,
    data_moves_and_comes_back,
    outside_cli,
    outside_compose,
    build_options_and_outside_cache,
    build_secrets_and_platform,
    compose_options,
);

/// The Compose runner applies an override file, profiles, secrets, configs, extra_hosts, a
/// post_start hook and replicas, and scales back down, the same on every engine.
async fn compose_options(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("compose-options");
    std::fs::write(dir.join("token.txt"), "t0ken").unwrap();
    let main = format!(
        "name: quayside-live-options\nservices:\n  web:\n    image: {ALPINE}\n    command: [\"sleep\", \"3600\"]\n    extra_hosts: [\"db.local:10.9.8.7\"]\n    secrets: [token]\n    configs: [{{ source: site, target: /etc/site.conf }}]\n    post_start: [{{ command: [\"sh\", \"-c\", \"echo hooked > /tmp/hook\"] }}]\n    stop_grace_period: 2s\n  worker:\n    image: {ALPINE}\n    command: [\"sleep\", \"3600\"]\n    scale: 2\n  debug:\n    image: {ALPINE}\n    command: [\"sleep\", \"3600\"]\n    profiles: [debug]\nsecrets:\n  token: {{ file: ./token.txt }}\nconfigs:\n  site: {{ content: \"port=80\" }}\n"
    );
    let file = dir.join("compose.yaml");
    std::fs::write(&file, &main).unwrap();
    std::fs::write(dir.join("compose.override.yaml"), "services:\n  web:\n    environment:\n      FROM_OVERRIDE: \"yes\"\n").unwrap();
    compose::init_profiles(&dir);
    let project = compose::load(&file).unwrap();
    assert_eq!(project.files.len(), 2, "the override file is merged: {:?}", project.files);
    assert_eq!(project.skipped, ["debug"]);
    let name = project.name.clone();
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = crate::apps::down(&b, &name, Some(&project), true, &token, &mut log).await;
    let in_app = |all: Vec<Container>| {
        let mut names: Vec<String> = all.into_iter().filter(|c| c.compose_project.as_deref() == Some(name.as_str()) && c.state == ContainerState::Running).map(|c| c.name).collect();
        names.sort();
        names
    };

    crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();
    let web = format!("{name}-web-1");
    assert_eq!(in_app(b.containers().await.unwrap()), [web.clone(), format!("{name}-worker-1"), format!("{name}-worker-2")]);
    let read = |path: &'static str| {
        let (b, web) = (b.clone(), web.clone());
        async move { b.run(args(&["exec", &web, "cat", path]), ACTION_TIMEOUT).await.unwrap_or_default() }
    };
    assert_eq!(read("/run/secrets/token").await, "t0ken");
    assert_eq!(read("/etc/site.conf").await, "port=80");
    assert_eq!(read("/tmp/hook").await.trim(), "hooked", "the post_start hook ran");
    assert!(run(&b, &["exec", &web, "env"]).await.contains("FROM_OVERRIDE=yes"));
    wait_for("db.local in /etc/hosts", Duration::from_secs(20), || async { read("/etc/hosts").await.contains("10.9.8.7\tdb.local") || read("/etc/hosts").await.contains("10.9.8.7 db.local") }).await;
    if b.kind == EngineKind::Wslc {
        assert!(read("/etc/hosts").await.contains("host.docker.internal"), "Quayside writes host.docker.internal on WSL Containers");
    }

    // A profile turned on starts its service; a smaller scale removes the extra replica.
    compose::choose_profiles(&file, vec!["debug".into()]).unwrap();
    std::fs::write(&file, main.replace("scale: 2", "scale: 1")).unwrap();
    let changed = compose::load(&file).unwrap();
    assert_eq!(changed.active_profiles, ["debug"]);
    crate::apps::up(&b, &changed, false, &token, &mut log).await.unwrap();
    assert_eq!(in_app(b.containers().await.unwrap()), [format!("{name}-debug-1"), web.clone(), format!("{name}-worker-1")]);
    compose::choose_profiles(&file, Vec::new()).unwrap();

    crate::apps::down(&b, &name, Some(&changed), true, &token, &mut log).await.unwrap();
    assert!(in_app(b.containers().await.unwrap()).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Moves the engine's data into `QUAYSIDE_LIVE_MOVE_TO` and back where it was, the way Storage's
/// Move… does, and checks the engine answers with the same containers each time. Moving copies the
/// engine's whole disk, so it runs only when that folder is given.
async fn data_moves_and_comes_back(b: Backend) {
    let Some(to) = std::env::var_os("QUAYSIDE_LIVE_MOVE_TO").map(PathBuf::from) else {
        eprintln!("skipped: set QUAYSIDE_LIVE_MOVE_TO to a folder on another drive to move engine data");
        return;
    };
    let before = b.data_location().await;
    eprintln!("{before:?}");
    assert_eq!(before.support, engine::model::Support::Available, "{before:?}");
    let home = before.path.clone().expect("where the data is");
    let names = |list: Vec<engine::model::Container>| {
        let mut n: Vec<String> = list.into_iter().map(|c| c.name).collect();
        n.sort();
        n
    };
    let containers = names(b.containers().await.unwrap());
    let mut log = |line: String| eprintln!("{line}");

    let to = to.join(format!("{:?}-{}", b.kind, std::process::id()).to_lowercase());
    b.move_data(&to, &mut log).await.unwrap();
    let moved = b.data_location().await;
    assert!(moved.path.as_deref().is_some_and(|p| p.starts_with(&to)), "{moved:?}");
    assert_eq!(names(b.containers().await.unwrap()), containers, "the same containers, from the new folder");

    match b.kind {
        EngineKind::Wslc => b.move_data(home.parent().and_then(Path::parent).unwrap(), &mut log).await.unwrap(),
        _ => {
            let distro = b.distro().await.unwrap();
            if b.kind == EngineKind::Podman {
                let _ = b.run(args(&["machine", "stop", &distro]), engine::ACTION_TIMEOUT).await;
            }
            let wsl = engine::cli::find_executable("wsl", &[]).unwrap();
            engine::wsl::release(&wsl, &distro).await;
            let _ = std::fs::remove_dir(&home);
            engine::location::move_distro(&distro, &home, &mut log).await.unwrap();
            if b.kind == EngineKind::Podman {
                b.run(args(&["machine", "start", &distro]), engine::ACTION_TIMEOUT).await.unwrap();
            }
        }
    }
    assert_eq!(b.data_location().await.path.as_deref(), Some(home.as_path()), "back where it was");
    assert_eq!(names(b.containers().await.unwrap()), containers);
    let _ = std::fs::remove_dir_all(&to);
}

/// Installed and released versions, read the same way Settings reads them.
async fn versions(b: Backend) {
    let detection = engine::detect(b.kind).await;
    let dir = temp_dir("versions");
    let v = engine::versions::versions(&dir, &detection, true).await;
    eprintln!("{v:#?}");
    assert!(v.client.is_some(), "the CLI's version is known");
    if b.kind != EngineKind::Wslc {
        assert!(v.server.is_some(), "the engine's own version is known");
    }
    if v.check_error.is_some() && github_api_spent().await {
        eprintln!("skipped the release check: this address has used its anonymous GitHub API calls for the hour");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert!(v.check_error.is_none(), "{:?}", v.check_error);
    let latest = v.latest.as_ref().expect("releases were read");
    assert!(engine::parse::version_at_least(&latest.version, engine::minimum_version(b.kind)));
    let cached = engine::versions::versions(&dir, &detection, false).await;
    assert_eq!(cached.checked_at, v.checked_at, "a second check within a day uses the cache");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether this address has no anonymous GitHub API calls left this hour. GitHub allows 60, and CI
/// runners share their addresses. Asking costs none of them.
async fn github_api_spent() -> bool {
    let Ok(client) = engine::versions::http() else { return false };
    let Ok(response) = client.get("https://api.github.com/rate_limit").header("Accept", "application/vnd.github+json").send().await else { return false };
    let Ok(text) = response.text().await else { return false };
    let limits: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    eprintln!("GitHub API calls left: {}", limits["resources"]["core"]["remaining"]);
    limits["resources"]["core"]["remaining"].as_u64() == Some(0)
}

/// The update jobs change what's installed on this PC, so they run only with `QUAYSIDE_LIVE_UPDATES=1`.
fn updates_allowed() -> bool {
    let allowed = std::env::var_os("QUAYSIDE_LIVE_UPDATES").is_some();
    if !allowed {
        eprintln!("skipped: set QUAYSIDE_LIVE_UPDATES=1 to run engine updates");
    }
    allowed
}

/// Updates Podman within its major version through the in-app job. Windows asks for permission.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: updates Podman on this PC, with a permission prompt"]
async fn podman_update_job() {
    if !updates_allowed() {
        return;
    }
    let detection = engine::detect(EngineKind::Podman).await;
    let dir = temp_dir("podman-update");
    let before = engine::versions::versions(&dir, &detection, true).await;
    let Some(target) = before.advice.iter().find(|a| a.kind == engine::versions::AdviceKind::UpdateAvailable).map(|a| a.to.clone()) else {
        eprintln!("Podman is current in its major version: {:?}", before.client);
        return;
    };
    let mut lines = Vec::new();
    let mut log = |line: String| lines.push(line);
    let result = engine::install::run(&dir, &detection, engine::versions::InstallAction::Update, None, &CancellationToken::new(), &mut log).await;
    eprintln!("{}", lines.join("\n"));
    result.unwrap();
    let after = engine::versions::installed(&engine::detect(EngineKind::Podman).await).await;
    assert_eq!(after.0.as_deref(), Some(target.as_str()), "the CLI is at the version offered");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Moves the storefront app (with a row in its database), a standalone container built on a
/// local-only image, and its volume from one engine to another, then checks they arrived.
async fn move_between(from: EngineKind, to: EngineKind) {
    let (Some(src), Some(dst)) = (backend(from).await, backend(to).await) else { return };
    let project = compose::load(&fixture("storefront/compose.yaml")).unwrap();
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let (name, volume, image) = ("quayside-live-move", "quayside-live-move-data", "quayside-live/moved:1");
    for b in [&src, &dst] {
        let _ = crate::apps::down(b, &project.name, Some(&project), true, &token, &mut log).await;
        clear(b, name).await;
        let _ = b.remove(ObjectType::Volume, volume, true).await;
        let _ = b.remove(ObjectType::Image, image, true).await;
    }

    crate::apps::up(&src, &project, false, &token, &mut log).await.unwrap();
    wait_for("db healthy", Duration::from_secs(90), || async { container(&src, "storefront-db-1").await.is_some_and(|c| c.health == Some(Health::Healthy)) }).await;
    run(&src, &["exec", "storefront-db-1", "psql", "-U", "shop", "-d", "shop", "-c", "create table moved(x int); insert into moved values (42);"]).await;
    ensure_image(&src, ALPINE).await;
    src.tag_image(ALPINE, image).await.unwrap();
    src.create_volume(volume).await.unwrap();
    let host_port = port(&src, 18500);
    src.run_container(&RunSpec {
        volumes: vec![engine::VolumeSpec { source: volume.into(), target: "/data".into(), read_only: false }],
        env: vec![engine::EnvVar { key: "MODE".into(), value: "moved".into() }],
        ports: vec![engine::PortSpec { host_ip: None, host_port: Some(host_port), container_port: 80, protocol: "tcp".into() }],
        restart: Some("unless-stopped".into()),
        ..spec(name, image, "sleep 600")
    })
    .await
    .unwrap();
    run(&src, &["exec", name, "sh", "-c", "echo kept > /data/file"]).await;

    let request = crate::migrate::MoveRequest { source: from, target: to, source_remote: None, target_remote: None, apps: vec!["storefront".into()], containers: vec![name.into()], volumes: vec![], images: vec![] };
    let started = Instant::now();
    let report = crate::migrate::run(&request, None, &token, &|p| {
        if let Some(line) = &p.line {
            eprintln!("  {line}");
        }
    })
    .await
    .unwrap();
    eprintln!("moved in {:?}: {:#?}", started.elapsed(), report.items);
    assert!(report.items.iter().all(|i| i.status == crate::migrate::ItemStatus::Done), "{:#?}", report.items);
    assert!(report.items.iter().any(|i| i.name == volume) && report.items.iter().any(|i| i.name == "storefront_db-data"), "volumes came along");

    wait_for("api healthy on the target", Duration::from_secs(90), || async { container(&dst, "storefront-api-1").await.is_some_and(|c| c.health == Some(Health::Healthy)) }).await;
    wait_for("db healthy on the target", Duration::from_secs(90), || async { container(&dst, "storefront-db-1").await.is_some_and(|c| c.health == Some(Health::Healthy)) }).await;
    assert_eq!(run(&dst, &["exec", "storefront-db-1", "psql", "-U", "shop", "-d", "shop", "-tAc", "select x from moved"]).await.trim(), "42", "the database's data moved");
    let (status, body) = http_get("http://localhost:18088/api/health", Duration::from_secs(30)).await;
    assert_eq!((status, body.trim()), (200, r#"{"ok":true}"#));

    let moved = container(&dst, name).await.expect("the container moved");
    assert_eq!(moved.state, ContainerState::Running);
    assert_eq!(moved.ports.first().and_then(|p| p.host_port), Some(host_port));
    assert_eq!(run(&dst, &["exec", name, "cat", "/data/file"]).await.trim(), "kept");
    assert_eq!(run(&dst, &["exec", name, "printenv", "MODE"]).await.trim(), "moved");
    let inspect = dst.inspect(ObjectType::Container, name).await.unwrap();
    assert_eq!(inspect.pointer("/HostConfig/RestartPolicy/Name").and_then(|v| v.as_str()), Some("unless-stopped"));
    assert!(dst.inspect(ObjectType::Image, image).await.is_ok(), "the local-only image moved");

    assert!(src.containers().await.unwrap().iter().filter(|c| c.compose_project.as_deref() == Some("storefront") || c.name == name).all(|c| c.state != ContainerState::Running), "the source is stopped, not removed");
    assert!(container(&src, name).await.is_some());

    for b in [&src, &dst] {
        let _ = crate::apps::down(b, &project.name, Some(&project), true, &token, &mut log).await;
        clear(b, name).await;
        let _ = b.remove(ObjectType::Volume, volume, true).await;
        let _ = b.remove(ObjectType::Image, image, true).await;
    }
}

/// Moves the storefront app, a container on a local-only image and its volume from Docker Engine to
/// Podman, then checks they arrived and the originals were stopped, not removed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine and Podman"]
async fn move_docker_to_podman() {
    move_between(EngineKind::Docker, EngineKind::Podman).await;
}

/// The same move the other way, from Podman to Docker Engine.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine and Podman"]
async fn move_podman_to_docker() {
    move_between(EngineKind::Podman, EngineKind::Docker).await;
}

/// Docker Engine's WSL distro stays up while it's held, and goes idle once released.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine in a WSL distro"]
async fn docker_distro_hold() {
    let Some(b) = backend(EngineKind::Docker).await else { return };
    let Some(distro) = engine::wsl::distro_of(&b.prefix).map(str::to_string) else { return };
    let held = |b: Backend, distro: String| async move {
        let out = engine::cli::capture(&b.exe, &args(&["-d", &distro, "-u", "root", "--exec", "flock", "-n", "/run/quayside-hold.lock", "true"]), ACTION_TIMEOUT).await.unwrap();
        !out.success
    };
    wait_for("the hold", Duration::from_secs(30), || held(b.clone(), distro.clone())).await;
    // A second hold finds the lock taken and exits, so holding twice is harmless.
    b.keep_alive();
    tokio::time::sleep(Duration::from_secs(3)).await;
    engine::wsl::release(&b.exe, &distro).await;
    wait_for("the release", Duration::from_secs(30), || async { !held(b.clone(), distro.clone()).await }).await;
    b.keep_alive();
    wait_for("the hold again", Duration::from_secs(30), || held(b.clone(), distro.clone())).await;
}

/// Runs the Docker Engine update job in its distro: an upgrade to whatever Docker's repository has.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: updates Docker Engine inside its WSL distro"]
async fn docker_update_job() {
    if !updates_allowed() {
        return;
    }
    let Some(b) = backend(EngineKind::Docker).await else { return };
    let detection = engine::detect(EngineKind::Docker).await;
    assert!(!detection.prefix.is_empty(), "Docker Engine in WSL: {:?}", b.exe);
    let dir = temp_dir("docker-update");
    let mut lines = Vec::new();
    let mut log = |line: String| lines.push(line);
    engine::install::run(&dir, &detection, engine::versions::InstallAction::Update, None, &CancellationToken::new(), &mut log).await.unwrap();
    eprintln!("{}", lines.join("\n"));
    assert!(engine::detect(EngineKind::Docker).await.state.is_ready(), "running again after the update");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs a container with a published port and finds it listed, inspected and in the stats, then
/// pauses it where the engine can, and restarts, stops, starts, kills and removes it.
async fn lifecycle(b: Backend) {
    let name = "quayside-live-lifecycle";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    let id = b
        .run_container(&RunSpec {
            ports: vec![engine::PortSpec { host_ip: None, host_port: Some(port(&b, 18000)), container_port: 80, protocol: "tcp".into() }],
            ..spec(name, ALPINE, "sleep 300")
        })
        .await
        .unwrap();
    assert!(!id.is_empty());

    let c = container(&b, name).await.expect("listed");
    assert_eq!(c.state, ContainerState::Running);
    assert_eq!(c.ports.first().and_then(|p| p.host_port), Some(port(&b, 18000)), "{:?}", c.ports);
    assert_eq!(c.image.rsplit('/').next(), Some(ALPINE), "{}", c.image);
    assert!(c.created_at.is_some());
    let images = b.images().await.unwrap();
    assert!(images.iter().any(|i| i.repository.as_deref().is_some_and(|r| r.ends_with("alpine")) && i.tag.as_deref() == Some("3.21")), "{images:?}");
    assert!(b.networks().await.unwrap().iter().any(|n| n.builtin));
    wait_for("stats", Duration::from_secs(20), || async { b.stats().await.unwrap().iter().any(|s| s.name == name && s.memory_used_bytes > 0 && s.pids > 0) }).await;
    let inspect = b.inspect(ObjectType::Container, name).await.unwrap();
    assert_eq!(inspect["Name"].as_str().map(|n| n.trim_start_matches('/')), Some(name));

    let pause = engine::capabilities(b.kind).into_iter().find(|c| c.feature == "containers.pause").unwrap().support;
    if pause == Support::Available {
        b.container_action(name, ContainerAction::Pause).await.unwrap();
        assert_eq!(container(&b, name).await.unwrap().state, ContainerState::Paused);
        b.container_action(name, ContainerAction::Unpause).await.unwrap();
        assert_eq!(container(&b, name).await.unwrap().state, ContainerState::Running);
    } else {
        assert!(matches!(b.container_action(name, ContainerAction::Pause).await, Err(EngineError::Unsupported(_))));
    }

    b.container_action(name, ContainerAction::Restart).await.unwrap();
    assert_eq!(container(&b, name).await.unwrap().state, ContainerState::Running);
    b.container_action(name, ContainerAction::Stop).await.unwrap();
    assert_eq!(container(&b, name).await.unwrap().state, ContainerState::Exited);
    b.container_action(name, ContainerAction::Start).await.unwrap();
    b.container_action(name, ContainerAction::Kill).await.unwrap();
    wait_for("killed", Duration::from_secs(20), || async { container(&b, name).await.unwrap().state == ContainerState::Exited }).await;

    b.remove(ObjectType::Container, name, false).await.unwrap();
    assert!(container(&b, name).await.is_none());
}

/// Compose labels on a container read back as its app and service, and its health check goes from
/// starting to healthy.
async fn labels_and_health(b: Backend) {
    let name = "quayside-live-health";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&RunSpec {
        labels: vec![
            engine::EnvVar { key: "com.docker.compose.project".into(), value: "liveapp".into() },
            engine::EnvVar { key: "com.docker.compose.service".into(), value: "probe".into() },
        ],
        health: Some(engine::HealthSpec { command: Some("test -f /tmp/ready".into()), interval: Some("1s".into()), retries: Some(30), ..Default::default() }),
        ..spec(name, ALPINE, "sh -c 'sleep 3; touch /tmp/ready; sleep 300'")
    })
    .await
    .unwrap();
    let c = container(&b, name).await.unwrap();
    assert_eq!((c.compose_project.as_deref(), c.compose_service.as_deref()), (Some("liveapp"), Some("probe")));
    assert_eq!(c.health, Some(Health::Starting), "{}", c.status);
    wait_for("healthy", Duration::from_secs(60), || async { container(&b, name).await.unwrap().health == Some(Health::Healthy) }).await;
    clear(&b, name).await;
}

async fn logs(b: Backend) {
    let name = "quayside-live-logs";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&spec(name, ALPINE, "sh -c 'echo to-stdout; echo to-stderr >&2; sleep 1; echo later; sleep 300'")).await.unwrap();

    let token = CancellationToken::new();
    let stop = token.clone();
    let mut lines: Vec<engine::model::LogLine> = Vec::new();
    let mut streams = [engine::logs::LogStream::default(), engine::logs::LogStream::default()];
    let follow_args = b.args_logs(name, 100).unwrap();
    let follow = stream_lines(&b.exe, &follow_args, token, |signal| match signal {
        Signal::Line { stderr, text } => streams[usize::from(stderr)].push(if stderr { "stderr" } else { "stdout" }, &text, &mut lines),
        Signal::Tick => {
            streams.iter_mut().for_each(|s| s.tick(&mut lines));
            if lines.iter().any(|l| l.text == "later") {
                stop.cancel();
            }
        }
        _ => {}
    });
    let result = tokio::time::timeout(Duration::from_secs(30), follow).await.expect("logs follow until cancelled");
    assert!(matches!(result, Err(EngineError::Cancelled)), "{result:?}");
    let find = |text: &str| lines.iter().find(|l| l.text == text).unwrap_or_else(|| panic!("{text} in {lines:?}"));
    assert_eq!(find("to-stdout").stream, "stdout");
    assert_eq!(find("to-stderr").stream, "stderr");
    assert!(find("later").timestamp.is_some(), "timestamps are read");
    clear(&b, name).await;
}

/// The engine's event stream reports a new container's start, with its type and time, within 30
/// seconds.
async fn events(b: Backend) {
    let name = "quayside-live-events";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    let token = CancellationToken::new();
    let stop = token.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let watcher = b.clone();
    let watch = tokio::spawn(async move {
        let args = watcher.args_events();
        stream_lines(&watcher.exe, &args, token, |signal| {
            if let Signal::Line { stderr: false, text } = signal
                && let Some(event) = watcher.parse_event(&text, 1)
            {
                let _ = tx.send(event);
            }
        })
        .await
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    b.run_container(&spec(name, ALPINE, "sleep 300")).await.unwrap();
    let mut seen = Vec::new();
    let found = tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(event) = rx.recv().await {
            seen.push(event.clone());
            if event.action == "start" && event.name.as_deref() == Some(name) {
                return event;
            }
        }
        panic!("the event stream ended: {seen:?}");
    })
    .await
    .unwrap_or_else(|_| panic!("no start event: {seen:?}"));
    assert_eq!(found.object_type, "container");
    assert!(found.time.is_some());
    stop.cancel();
    let _ = watch.await;
    clear(&b, name).await;
}

async fn pull_progress(b: Backend) {
    let image = "busybox:1.36";
    let _ = b.remove(ObjectType::Image, image, true).await;
    let mut progress = PullProgress::default();
    let mut updates = 0;
    let mut lines = Vec::new();
    crate::pty::stream_pty(&b.exe, &b.args_pull(image).unwrap(), CancellationToken::new(), |line| {
        lines.push(line.clone());
        if apply_pull_line(&mut progress, &line) {
            updates += 1;
        }
    })
    .await
    .unwrap_or_else(|e| panic!("{e:?}: {lines:#?}"));
    eprintln!("{} lines, {updates} progress updates: {progress:?}", lines.len());
    assert!(updates > 0, "{lines:#?}");
    assert!(!progress.layers.is_empty(), "{lines:#?}");
    assert!(b.inspect(ObjectType::Image, image).await.is_ok());
    b.remove(ObjectType::Image, image, true).await.unwrap();
}

async fn volumes_and_networks(b: Backend) {
    let (volume, network) = ("quayside-live-vol", "quayside-live-net");
    let _ = b.remove(ObjectType::Volume, volume, true).await;
    let _ = b.remove(ObjectType::Network, network, true).await;
    b.create_volume(volume).await.unwrap();
    let v = b.volumes().await.unwrap().into_iter().find(|v| v.name == volume).expect("volume listed");
    // WSL Containers names its volume driver `guest`.
    assert_eq!(v.driver, if b.kind == EngineKind::Wslc { "guest" } else { "local" });
    assert!(b.inspect(ObjectType::Volume, volume).await.is_ok());
    b.create_network(network, true).await.unwrap();
    let n = b.networks().await.unwrap().into_iter().find(|n| n.name == network).expect("network listed");
    assert!(n.internal && !n.builtin, "{n:?}");
    assert!(b.inspect(ObjectType::Network, network).await.is_ok());
    b.remove(ObjectType::Volume, volume, false).await.unwrap();
    b.remove(ObjectType::Network, network, false).await.unwrap();
    assert!(!b.volumes().await.unwrap().iter().any(|v| v.name == volume));
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name == network));
}

async fn ports_bind_mounts_and_dns(b: Backend) {
    let name = "quayside-live-web";
    clear(&b, name).await;
    ensure_image(&b, NGINX).await;
    let dir = temp_dir("bind");
    std::fs::write(dir.join("index.html"), "hello from windows").unwrap();
    b.run_container(&RunSpec {
        ports: vec![
            engine::PortSpec { host_ip: None, host_port: Some(port(&b, 18001)), container_port: 80, protocol: "tcp".into() },
            engine::PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(port(&b, 18002)), container_port: 80, protocol: "tcp".into() },
        ],
        volumes: vec![engine::VolumeSpec { source: dir.display().to_string(), target: "/usr/share/nginx/html".into(), read_only: true }],
        ..spec(name, NGINX, "")
    })
    .await
    .unwrap();
    for url in [format!("http://localhost:{}/", port(&b, 18001)), format!("http://127.0.0.1:{}/", port(&b, 18002))] {
        let (status, body) = http_get(&url, Duration::from_secs(30)).await;
        assert_eq!((status, body.trim()), (200, "hello from windows"), "{url}");
    }
    let dns = run(&b, &["exec", name, "nslookup", "github.com"]).await;
    assert!(dns.contains("Address"), "{dns}");
    clear(&b, name).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// `exec -d` returns at once instead of waiting for the process. WSL Containers 3.1 waits, so on
/// that engine the test records what happened rather than failing.
async fn exec_detached(b: Backend) {
    let name = "quayside-live-exec";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&spec(name, ALPINE, "sleep 300")).await.unwrap();
    let started = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(15), b.run(args(&["exec", "-d", name, "sleep", "60"]), ACTION_TIMEOUT)).await;
    eprintln!("exec -d: {result:?} after {:?}", started.elapsed());
    if b.kind == EngineKind::Wslc {
        // WSL Containers 3.1 waits for the process; recorded in docs/compatibility.md.
        eprintln!("WSL Containers returned: {}", result.is_ok());
    } else {
        assert!(result.expect("exec -d returns promptly").is_ok());
    }
    clear(&b, name).await;
}

/// Opens an interactive shell the way the terminal does, types into it and reads the exit code.
/// Opens `argv` in a 100x30 pseudo-console, waits for a shell prompt, then types `echo marker-$((6*7));
/// stty size; exit 7`. Returns what the terminal showed and the exit code.
pub async fn drive_shell(exe: PathBuf, argv: Vec<String>) -> (String, Option<u32>) {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::{Read, Write};

    tokio::task::spawn_blocking(move || {
        let pty = native_pty_system().openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut command = CommandBuilder::new(&exe);
        command.args(&argv);
        let mut child = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().unwrap();
        let mut writer = pty.master.take_writer().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(String::from_utf8_lossy(&buf[..n]).into_owned()).is_err() {
                    break;
                }
            }
        });
        let mut seen = String::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut typed = false;
        while Instant::now() < deadline {
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) {
                if chunk.contains("\u{1b}[6n") {
                    let _ = writer.write_all(b"\x1b[1;1R");
                }
                seen.push_str(&chunk);
            }
            if !typed && (seen.contains('#') || seen.contains('$')) {
                writer.write_all(b"echo marker-$((6*7)); stty size; exit 7\r").unwrap();
                typed = true;
            }
            if let Ok(Some(status)) = child.try_wait() {
                return (seen, Some(status.exit_code()));
            }
        }
        let _ = child.kill();
        (seen, None)
    })
    .await
    .unwrap()
}

async fn interactive_exec(b: Backend) {
    let name = "quayside-live-tty";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&spec(name, ALPINE, "sleep 300")).await.unwrap();
    let argv = b.argv(args(&["exec", "-it", name, "sh", "-c", crate::terminal::SHELL_PICKER]));
    let (output, code) = drive_shell(b.exe.clone(), argv).await;
    assert!(output.contains("marker-42"), "{output}");
    assert!(output.contains("30 100"), "the shell sees the terminal size: {output}");
    assert_eq!(code, Some(7), "{output}");
    clear(&b, name).await;
}

async fn files(b: Backend) {
    let name = "quayside-live-files";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&spec(name, ALPINE, "sleep 300")).await.unwrap();
    let etc = b.list_files(name, "/etc").await.unwrap();
    assert!(etc.iter().any(|f| f.name == "hostname" && !f.is_dir), "{etc:?}");
    assert!(b.read_file(name, "/etc/alpine-release", 64).await.unwrap().starts_with(b"3.21"));

    let dir = temp_dir("files");
    std::fs::create_dir_all(dir.join("up/sub")).unwrap();
    std::fs::write(dir.join("up/sub/a.txt"), "uploaded").unwrap();
    b.copy_to(name, &dir.join("up").display().to_string(), "/tmp").await.unwrap();
    assert_eq!(b.read_file(name, "/tmp/up/sub/a.txt", 64).await.unwrap(), b"uploaded");

    let down = dir.join("down");
    std::fs::create_dir_all(&down).unwrap();
    b.copy_from(name, "/etc/alpine-release", &down.join("release.txt").display().to_string(), false).await.unwrap();
    assert!(std::fs::read_to_string(down.join("release.txt")).unwrap().starts_with("3.21"));
    b.copy_from(name, "/tmp/up", &down.display().to_string(), true).await.unwrap();
    assert_eq!(std::fs::read_to_string(down.join("up/sub/a.txt")).unwrap(), "uploaded");

    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    tar.append_data(&mut header, "srv/new/b.txt", &b"tar!"[..]).unwrap();
    b.copy_archive(name, tar.into_inner().unwrap()).await.unwrap();
    assert_eq!(b.read_file(name, "/srv/new/b.txt", 64).await.unwrap(), b"tar!");

    b.delete_file(name, "/tmp/up").await.unwrap();
    assert!(b.list_files(name, "/tmp/up").await.is_err());
    assert!(b.delete_file(name, "/").await.is_err());
    clear(&b, name).await;
    let _ = std::fs::remove_dir_all(&dir);
}

async fn recreate(b: Backend) {
    let (name, volume) = ("quayside-live-recreate", "quayside-live-recreate-data");
    clear(&b, name).await;
    let _ = b.remove(ObjectType::Volume, volume, true).await;
    ensure_image(&b, ALPINE).await;
    let before = RunSpec {
        volumes: vec![engine::VolumeSpec { source: volume.into(), target: "/data".into(), read_only: false }],
        env: vec![engine::EnvVar { key: "MODE".into(), value: "one".into() }],
        ..spec(name, ALPINE, "sleep 300")
    };
    b.run_container(&before).await.unwrap();
    run(&b, &["exec", name, "sh", "-c", "echo kept > /data/file"]).await;

    let after = RunSpec { env: vec![engine::EnvVar { key: "MODE".into(), value: "two".into() }], ..before.clone() };
    let id = b.recreate_container(name, &after, &before, true, |_| {}).await.unwrap();
    assert!(!id.is_empty());
    assert_eq!(run(&b, &["exec", name, "cat", "/data/file"]).await.trim(), "kept", "named volumes survive");
    assert_eq!(run(&b, &["exec", name, "printenv", "MODE"]).await.trim(), "two");

    let broken = RunSpec { image: "quayside-live-missing:nope".into(), ..after.clone() };
    let failed = b.recreate_container(name, &broken, &after, true, |_| {}).await;
    assert!(matches!(&failed, Err(EngineError::Command { .. })), "{failed:?}");
    assert_eq!(run(&b, &["exec", name, "printenv", "MODE"]).await.trim(), "two", "rolled back");
    clear(&b, name).await;
    let _ = b.remove(ObjectType::Volume, volume, true).await;
}

async fn restart_policy(b: Backend) {
    let name = "quayside-live-restart";
    clear(&b, name).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&spec(name, ALPINE, "sleep 300")).await.unwrap();
    match engine::update_support(b.kind) {
        Support::Available => {
            b.update_restart(name, "unless-stopped").await.unwrap();
            let inspect = b.inspect(ObjectType::Container, name).await.unwrap();
            assert_eq!(inspect.pointer("/HostConfig/RestartPolicy/Name").and_then(|v| v.as_str()), Some("unless-stopped"), "{inspect:#}");
        }
        Support::Unsupported { .. } => assert!(matches!(b.update_restart(name, "always").await, Err(EngineError::Unsupported(_)))),
    }
    clear(&b, name).await;
}

async fn image_history_and_tag(b: Backend) {
    ensure_image(&b, ALPINE).await;
    match engine::images::history_support(b.kind) {
        Support::Available => {
            let history = b.image_history(ALPINE).await.unwrap();
            assert!(history.iter().any(|h| h.created_by.contains("ADD") || h.created_by.contains("CMD")), "{history:?}");
        }
        Support::Unsupported { .. } => assert!(b.image_history(ALPINE).await.is_err()),
    }
    let tag = "quayside-live/tagged:1";
    b.tag_image(ALPINE, tag).await.unwrap();
    assert!(b.images().await.unwrap().iter().any(|i| i.repository.as_deref().is_some_and(|r| r.ends_with("quayside-live/tagged")) && i.tag.as_deref() == Some("1")));
    b.remove(ObjectType::Image, tag, false).await.unwrap();
    assert!(b.inspect(ObjectType::Image, ALPINE).await.is_ok(), "removing a tag keeps the image");
}

async fn registry_push(b: Backend) {
    let name = "quayside-live-registry";
    clear(&b, name).await;
    ensure_image(&b, REGISTRY).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&RunSpec {
        ports: vec![engine::PortSpec { host_ip: None, host_port: Some(port(&b, 15000)), container_port: 5000, protocol: "tcp".into() }],
        ..spec(name, REGISTRY, "")
    })
    .await
    .unwrap();
    let registry = format!("localhost:{}", port(&b, 15000));
    http_get(&format!("http://{registry}/v2/"), Duration::from_secs(30)).await;
    let target = &format!("{registry}/quayside/alpine:live");
    b.tag_image(ALPINE, target).await.unwrap();
    let mut progress = PullProgress::default();
    let mut lines = Vec::new();
    crate::pty::stream_pty(&b.exe, &b.args_push(target).unwrap(), CancellationToken::new(), |line| {
        apply_pull_line(&mut progress, &line);
        lines.push(line);
    })
    .await
    .unwrap_or_else(|e| panic!("{e:?}: {lines:#?}"));
    let (status, tags) = http_get(&format!("http://{registry}/v2/quayside/alpine/tags/list"), Duration::from_secs(10)).await;
    assert_eq!(status, 200);
    assert!(tags.contains("live"), "{tags}");

    let rejected = b.login("ghcr.io", "quayside-live", "not-a-token").await;
    assert!(matches!(&rejected, Err(EngineError::InvalidInput(_))), "a rejected token reads as bad input: {rejected:?}");
    let _ = b.remove(ObjectType::Image, target, false).await;
    clear(&b, name).await;
}

async fn file_job(b: &Backend, op: ImageFileOp) -> Vec<String> {
    let mut lines = Vec::new();
    stream_lines(&b.exe, &b.args_file_op(&op).unwrap(), CancellationToken::new(), |signal| {
        if let Signal::Line { text, .. } = signal {
            lines.push(text);
        }
    })
    .await
    .unwrap_or_else(|e| panic!("{op:?}: {e:?} {lines:?}"));
    lines
}

async fn save_load_import(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("archives");
    let saved = dir.join("alpine.tar");
    file_job(&b, ImageFileOp::Save { references: vec![ALPINE.into()], path: saved.display().to_string() }).await;
    assert!(std::fs::metadata(&saved).unwrap().len() > 1 << 20);
    let loaded = file_job(&b, ImageFileOp::Load { path: saved.display().to_string() }).await;
    eprintln!("load: {loaded:?}");

    let name = "quayside-live-export";
    clear(&b, name).await;
    run(&b, &["create", "--name", name, ALPINE, "true"]).await;
    let rootfs = dir.join("rootfs.tar");
    let out = if !b.in_wsl() { rootfs.display().to_string() } else { engine::wsl_path(&rootfs.display().to_string()) };
    run(&b, &["export", "--output", &out, name]).await;
    clear(&b, name).await;
    let reference = "quayside-live/imported:1";
    file_job(&b, ImageFileOp::Import { path: rootfs.display().to_string(), reference: Some(reference.into()) }).await;
    assert!(b.inspect(ObjectType::Image, reference).await.is_ok());
    b.remove(ObjectType::Image, reference, true).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

async fn build(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("build");
    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN echo built > /built.txt\nCOPY hello.txt /hello.txt\nCMD [\"cat\", \"/hello.txt\"]\n")).unwrap();
    std::fs::write(dir.join("hello.txt"), "hi").unwrap();
    let data = dir.join("data");
    let tag = "quayside-live/built:1";
    let spec = BuildSpec { context: dir.display().to_string(), tags: vec![tag.into()], ..Default::default() };
    let mut last = None;
    crate::builds::run(&b, &data, "live-1", &spec, CancellationToken::new(), |p| last = Some(p.clone())).await.unwrap();
    let first = last.take().unwrap();
    eprintln!("first: {:#?}", first.steps.iter().map(|s| (&s.instruction, s.status)).collect::<Vec<_>>());
    assert!(first.steps.iter().any(|s| s.instruction.contains("RUN echo built")), "{first:#?}");
    assert!(first.steps.iter().all(|s| matches!(s.status, StepStatus::Done | StepStatus::Cached)), "{first:#?}");
    assert_eq!(run(&b, &["run", "--rm", tag]).await.trim(), "hi");

    crate::builds::run(&b, &data, "live-2", &spec, CancellationToken::new(), |p| last = Some(p.clone())).await.unwrap();
    let again = last.take().unwrap();
    let run_step = again.steps.iter().find(|s| s.instruction.contains("RUN echo built")).unwrap_or_else(|| panic!("{again:#?}"));
    assert_eq!(run_step.status, StepStatus::Cached, "{again:#?}");

    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN echo about to fail && exit 3\n")).unwrap();
    let failed = crate::builds::run(&b, &data, "live-3", &spec, CancellationToken::new(), |p| last = Some(p.clone())).await;
    assert!(failed.is_err());
    let progress = last.unwrap();
    assert!(progress.steps.iter().any(|s| s.status == StepStatus::Failed), "{progress:#?}");
    assert!(progress.error.is_some(), "{progress:#?}");
    assert_eq!(crate::builds::get(&data, "live-3", |_| false).unwrap().status, crate::builds::BuildStatus::Failed);
    let _ = b.remove(ObjectType::Image, tag, true).await;
    let _ = std::fs::remove_dir_all(&dir);
}

async fn disk_usage(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let usage = b.disk_usage().await.unwrap();
    eprintln!("{usage:#?}");
    let images = usage.categories.iter().find(|c| c.kind == engine::disk::UsageKind::Images).expect("images");
    assert!(images.count > 0 && images.size_bytes.unwrap_or(0) > 0, "{usage:#?}");
    assert!(usage.categories.iter().any(|c| c.kind == engine::disk::UsageKind::Containers));
    assert!(usage.categories.iter().any(|c| c.kind == engine::disk::UsageKind::Volumes));
}

async fn volume_job(b: &Backend, op: VolumeOp) {
    let mut lines = Vec::new();
    stream_lines(&b.exe, &b.args_volume_op(&op).await.unwrap(), CancellationToken::new(), |signal| {
        if let Signal::Line { text, .. } = signal {
            lines.push(text);
        }
    })
    .await
    .unwrap_or_else(|e| panic!("{op:?}: {e:?} {lines:?}"));
}

async fn volume_tools(b: Backend) {
    let (volume, copy, user) = ("quayside-live-tools", "quayside-live-tools-copy", "quayside-live-tools-user");
    clear(&b, user).await;
    for v in [volume, copy] {
        let _ = b.remove(ObjectType::Volume, v, true).await;
    }
    b.create_volume(volume).await.unwrap();
    let dir = temp_dir("volume");
    std::fs::create_dir_all(dir.join("seed")).unwrap();
    std::fs::write(dir.join("seed/notes.txt"), "in a volume").unwrap();
    b.volume_copy_to(volume, &dir.join("seed").display().to_string(), "/").await.unwrap();
    let listed = b.volume_files(volume, "/seed").await.unwrap();
    assert!(listed.iter().any(|f| f.name == "notes.txt"), "{listed:?}");
    assert_eq!(b.volume_read_file(volume, "/seed/notes.txt", 100).await.unwrap(), b"in a volume");
    assert!(b.volume_size(volume).await.unwrap() > 0);
    b.volume_copy_from(volume, "/seed/notes.txt", &dir.join("back.txt").display().to_string(), false).await.unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("back.txt")).unwrap(), "in a volume");

    b.create_volume(copy).await.unwrap();
    volume_job(&b, VolumeOp::Clone { volume: volume.into(), target: copy.into() }).await;
    assert_eq!(b.volume_read_file(copy, "/seed/notes.txt", 100).await.unwrap(), b"in a volume");
    let archive = dir.join("backup.tar");
    volume_job(&b, VolumeOp::Export { volume: volume.into(), path: archive.display().to_string() }).await;
    assert!(std::fs::metadata(&archive).unwrap().len() > 0);
    b.volume_delete_file(copy, "/seed").await.unwrap();
    assert!(b.volume_files(copy, "/seed").await.is_err());
    volume_job(&b, VolumeOp::Import { volume: copy.into(), path: archive.display().to_string() }).await;
    assert_eq!(b.volume_read_file(copy, "/seed/notes.txt", 100).await.unwrap(), b"in a volume");

    b.run_container(&RunSpec { volumes: vec![engine::VolumeSpec { source: volume.into(), target: "/data".into(), read_only: true }], ..spec(user, ALPINE, "sleep 300") })
        .await
        .unwrap();
    let users = b.volume_users(volume).await.unwrap();
    assert_eq!(users.iter().map(|u| (u.name.as_str(), u.destination.as_str(), u.read_only)).collect::<Vec<_>>(), [(user, "/data", true)]);
    assert!(!b.containers().await.unwrap().iter().any(|c| engine::volumes::is_helper(&c.name)), "no helper left behind");
    clear(&b, user).await;
    for v in [volume, copy] {
        let _ = b.remove(ObjectType::Volume, v, true).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

async fn network_tools(b: Backend) {
    let (network, name) = ("quayside-live-members", "quayside-live-member");
    clear(&b, name).await;
    let _ = b.remove(ObjectType::Network, network, true).await;
    ensure_image(&b, ALPINE).await;
    b.create_network(network, false).await.unwrap();
    // Rootless Podman's default (pasta) can't join a network later; its bridge network can.
    let first = (b.kind == EngineKind::Podman).then(|| "podman".to_string());
    b.run_container(&RunSpec { network: first, ..spec(name, ALPINE, "sleep 300") }).await.unwrap();
    b.network_connect(network, name, Some("friendly")).await.unwrap();
    let members = b.network_members(network).await.unwrap();
    let member = members.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{members:?}"));
    assert!(member.aliases.iter().any(|a| a == "friendly"), "{member:?}");
    assert!(member.ip.as_deref().is_some_and(|ip| !ip.is_empty()), "{member:?}");
    let resolved = run(&b, &["exec", name, "getent", "hosts", "friendly"]).await;
    assert!(!resolved.trim().is_empty(), "the alias resolves on the network");
    b.network_disconnect(network, name).await.unwrap();
    assert!(!b.network_members(network).await.unwrap().iter().any(|m| m.name == name));
    clear(&b, name).await;
    let _ = b.remove(ObjectType::Network, network, true).await;
}

async fn prune(b: Backend) {
    let network = "quayside-live-prune";
    let _ = b.remove(ObjectType::Network, network, true).await;
    b.create_network(network, false).await.unwrap();
    b.prune(PruneTarget::Networks).await.unwrap();
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name == network), "unused networks are pruned");
    b.prune(PruneTarget::DanglingImages).await.unwrap();
    let stopped = "quayside-live-prune-c";
    clear(&b, stopped).await;
    ensure_image(&b, ALPINE).await;
    run(&b, &["create", "--name", stopped, ALPINE, "true"]).await;
    b.prune(PruneTarget::Containers).await.unwrap();
    assert!(container(&b, stopped).await.is_none(), "stopped containers are pruned");
    match b.prune(PruneTarget::BuildCache).await {
        Ok(_) => {}
        Err(EngineError::Unsupported(reason)) => eprintln!("build cache: {reason}"),
        Err(e) => panic!("{e:?}"),
    }
}

/// The storefront demo through Quayside's own Compose runner: up, health, the app's address from
/// Windows, a change applied, stop, start, restart and down.
async fn compose_app(b: Backend) {
    let file = fixture("storefront/compose.yaml");
    let project = compose::load(&file).unwrap();
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = crate::apps::down(&b, &project.name, Some(&project), true, &token, &mut log).await;
    let started = Instant::now();
    crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();
    eprintln!("up in {:?}", started.elapsed());

    let in_app = |all: Vec<Container>| all.into_iter().filter(|c| c.compose_project.as_deref() == Some("storefront")).collect::<Vec<_>>();
    let containers = in_app(b.containers().await.unwrap());
    assert_eq!(containers.len(), 5, "{containers:#?}");
    assert!(containers.iter().all(|c| c.state == ContainerState::Running), "{containers:#?}");
    let api = containers.iter().find(|c| c.compose_service.as_deref() == Some("api")).unwrap();
    assert_eq!(api.networks.len(), 2, "{api:?}");
    wait_for("api healthy", Duration::from_secs(90), || async {
        in_app(b.containers().await.unwrap()).iter().any(|c| c.compose_service.as_deref() == Some("api") && c.health == Some(Health::Healthy))
    })
    .await;
    let (status, body) = http_get("http://localhost:18088/api/health", Duration::from_secs(30)).await;
    assert_eq!((status, body.trim()), (200, r#"{"ok":true}"#), "nginx proxies to the api");

    let models = crate::apps::summarize(&b.containers().await.unwrap(), &temp_dir("apps"), b.kind);
    assert!(models.iter().any(|m| m.name == "storefront"), "the app is listed");

    let mut changed = project.clone();
    if let Some(worker) = changed.services.iter_mut().find(|s| s.name == "worker") {
        worker.environment.push(("CHANGED".into(), "yes".into()));
    }
    let fresh = crate::apps::recreate(&b, &changed, &["worker".to_string()], &token, &mut log).await.unwrap();
    assert_eq!(fresh, ["worker"]);
    assert_eq!(run(&b, &["exec", "storefront-worker-1", "printenv", "CHANGED"]).await.trim(), "yes");

    for action in [crate::apps::AppAction::Stop, crate::apps::AppAction::Start, crate::apps::AppAction::Restart] {
        crate::apps::lifecycle(&b, "storefront", Some(&changed), action, &token, &mut log).await.unwrap();
        let expected = if action == crate::apps::AppAction::Stop { ContainerState::Exited } else { ContainerState::Running };
        let states: Vec<_> = in_app(b.containers().await.unwrap()).into_iter().map(|c| (c.name, c.state)).collect();
        assert!(states.iter().all(|(_, s)| *s == expected), "{action:?}: {states:?}");
    }

    crate::apps::down(&b, "storefront", Some(&changed), true, &token, &mut log).await.unwrap();
    assert!(in_app(b.containers().await.unwrap()).is_empty());
    assert!(!b.volumes().await.unwrap().iter().any(|v| v.name == "storefront_db-data"), "down removes the app's volumes when asked");
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name.starts_with("storefront_")));
}

/// When WSL Containers can't start a session, the failure is traced to what on this PC causes it
/// (a WSL plug-in, and the PC's name), the way the engine list shows it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs WSL Containers"]
async fn wslc_failure_names_its_cause() {
    let Some(b) = engine::detect(EngineKind::Wslc).await.backend() else { return };
    let Err(e) = b.containers().await else {
        eprintln!("WSL Containers works on this PC; nothing to diagnose");
        return;
    };
    let probe = crate::host::probe().await;
    eprintln!("{e}\n{probe:#?}");
    let blocker = crate::host::diagnose(&probe, &e.to_string());
    eprintln!("{blocker:#?}");
    let failure = crate::commands::failure_of(e.to_string()).await;
    assert_eq!(failure.blocker, blocker);
    if let Some(blocker) = blocker {
        assert_eq!(failure.reason, blocker.explain());
    }
}

/// Events from the engine, as Quayside's event stream reads them, until the token is cancelled.
fn watch_events(b: &Backend) -> (CancellationToken, tokio::sync::mpsc::UnboundedReceiver<engine::model::EngineEvent>) {
    let token = CancellationToken::new();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let (watcher, stop) = (b.clone(), token.clone());
    tokio::spawn(async move {
        let args = watcher.args_events();
        stream_lines(&watcher.exe, &args, stop, |signal| {
            if let Signal::Line { stderr: false, text } = signal
                && let Some(event) = watcher.parse_event(&text, 1)
            {
                let _ = tx.send(event);
            }
        })
        .await
    });
    (token, rx)
}

/// Waits for an event about `name` that `matches` accepts.
async fn event_for(rx: &mut tokio::sync::mpsc::UnboundedReceiver<engine::model::EngineEvent>, name: &str, matches: impl Fn(&str) -> bool) -> engine::model::EngineEvent {
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(event) = rx.recv().await {
            if event.name.as_deref() == Some(name) && matches(&event.action) {
                return event;
            }
            seen.push((event.action, event.name));
        }
        panic!("the event stream ended: {seen:?}");
    })
    .await
    .unwrap_or_else(|_| panic!("no matching event for {name}: {seen:?}"))
}

/// Containers, volumes and networks made with the engine's own CLI, not through Quayside, show up
/// in Quayside's lists and event stream, and their removal does too.
async fn outside_cli(b: Backend) {
    let (name, vol, net) = ("quayside-live-outside", "quayside-live-outside-vol", "quayside-live-outside-net");
    clear(&b, name).await;
    let _ = b.remove(ObjectType::Volume, vol, true).await;
    let _ = b.remove(ObjectType::Network, net, true).await;
    ensure_image(&b, ALPINE).await;
    let (stop, mut rx) = watch_events(&b);
    tokio::time::sleep(Duration::from_secs(2)).await;

    run(&b, &["volume", "create", vol]).await;
    run(&b, &["network", "create", net]).await;
    let mount = format!("{vol}:/data");
    run(&b, &["run", "-d", "--name", name, "--network", net, "-v", &mount, ALPINE, "sleep", "300"]).await;
    event_for(&mut rx, name, |a| a == "start").await;
    let c = container(&b, name).await.expect("a container started outside Quayside is listed");
    assert_eq!(c.state, ContainerState::Running);
    assert!(c.networks.iter().any(|n| n == net), "{c:?}");
    assert!(b.volumes().await.unwrap().iter().any(|v| v.name == vol));
    assert!(b.networks().await.unwrap().iter().any(|n| n.name == net));

    run(&b, &["rm", "-f", name]).await;
    event_for(&mut rx, name, |a| a != "start").await;
    wait_for("the removed container to leave the list", Duration::from_secs(20), || async { container(&b, name).await.is_none() }).await;
    run(&b, &["volume", "rm", vol]).await;
    run(&b, &["network", "rm", net]).await;
    assert!(!b.volumes().await.unwrap().iter().any(|v| v.name == vol));
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name == net));
    stop.cancel();
}

/// The compose services `ps --format json` lists, from either its array or its one-object-per-line output.
fn compose_ps(out: &str) -> Vec<(String, String)> {
    let values: Vec<serde_json::Value> = match serde_json::from_str::<serde_json::Value>(out.trim()) {
        Ok(serde_json::Value::Array(items)) => items,
        Ok(one) => vec![one],
        Err(_) => out.lines().filter_map(|l| serde_json::from_str(l).ok()).collect(),
    };
    let mut services: Vec<(String, String)> =
        values.iter().map(|v| (v["Service"].as_str().unwrap_or_default().to_string(), v["State"].as_str().unwrap_or_default().to_lowercase())).collect();
    services.sort();
    services
}

/// An app started with the outside Compose CLI (`docker compose`, or `podman compose` with its
/// provider) is an app Quayside can stop, start and remove, and an app Quayside started is one
/// Compose finds and removes. Both name networks and volumes the same way.
async fn outside_compose(b: Backend) {
    if b.kind == EngineKind::Wslc {
        eprintln!("skipped: WSL Containers has no Compose CLI; Quayside's runner is the only one");
        return;
    }
    let file = fixture("interop/compose.yaml");
    let project = compose::load(&file).unwrap();
    let name = project.name.clone();
    let path = match b.kind {
        EngineKind::Docker if engine::wsl::distro_of(&b.prefix).is_some() => engine::wsl_path(&file.display().to_string()),
        _ => file.display().to_string(),
    };
    let compose_cmd = |rest: &[&str]| -> Vec<String> { ["compose", "-f", &path, "-p", &name].iter().chain(rest).map(|s| s.to_string()).collect() };
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = b.run(compose_cmd(&["down", "-v", "--remove-orphans"]), ACTION_TIMEOUT).await;
    let _ = crate::apps::down(&b, &name, Some(&project), true, &token, &mut log).await;
    ensure_image(&b, ALPINE).await;
    let in_app = |all: Vec<Container>| all.into_iter().filter(|c| c.compose_project.as_deref() == Some(name.as_str())).collect::<Vec<_>>();
    let resources = || async {
        let mut nets: Vec<String> = b.networks().await.unwrap().into_iter().map(|n| n.name).filter(|n| n.starts_with(&name)).collect();
        let mut vols: Vec<String> = b.volumes().await.unwrap().into_iter().map(|v| v.name).filter(|v| v.starts_with(&name)).collect();
        nets.sort();
        vols.sort();
        (nets, vols)
    };
    let expected = (vec![format!("{name}_back"), format!("{name}_front")], vec![format!("{name}_data")]);

    b.run(compose_cmd(&["up", "-d"]), ACTION_TIMEOUT).await.unwrap();
    let all = b.containers().await.unwrap();
    let theirs = in_app(all.clone());
    assert_eq!(theirs.len(), 2, "{theirs:#?}");
    assert!(theirs.iter().all(|c| c.state == ContainerState::Running), "{theirs:#?}");
    assert_eq!(resources().await, expected, "Compose's names");
    let app = crate::apps::summarize(&all, &temp_dir("interop-apps"), b.kind).into_iter().find(|m| m.name == name).expect("listed as an app");
    assert_eq!(app.file.as_deref().map(Path::new), Some(file.as_path()), "the app knows its compose file");
    for action in [crate::apps::AppAction::Stop, crate::apps::AppAction::Start] {
        crate::apps::lifecycle(&b, &name, Some(&project), action, &token, &mut log).await.unwrap();
        let want = if action == crate::apps::AppAction::Stop { ContainerState::Exited } else { ContainerState::Running };
        assert!(in_app(b.containers().await.unwrap()).iter().all(|c| c.state == want), "{action:?}");
    }
    crate::apps::down(&b, &name, Some(&project), true, &token, &mut log).await.unwrap();
    assert!(in_app(b.containers().await.unwrap()).is_empty());
    assert_eq!(resources().await, (vec![], vec![]), "Quayside removed Compose's networks and volume");

    crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();
    assert_eq!(resources().await, expected, "Quayside's names match Compose's");
    let ps = compose_ps(&b.run(compose_cmd(&["ps", "--format", "json"]), ACTION_TIMEOUT).await.unwrap());
    assert_eq!(ps, [("db".to_string(), "running".to_string()), ("web".to_string(), "running".to_string())], "Compose finds Quayside's containers");
    b.run(compose_cmd(&["down", "-v"]), ACTION_TIMEOUT).await.unwrap();
    assert!(in_app(b.containers().await.unwrap()).is_empty(), "Compose removed Quayside's containers");
    assert_eq!(resources().await, (vec![], vec![]));
}

/// A build with a target stage and build arguments gives the image the CLI would, and the Builds
/// page reports steps the outside CLI already built as cached.
async fn build_options_and_outside_cache(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("build-options");
    let stamp = std::process::id().to_string();
    std::fs::write(
        dir.join("Dockerfile"),
        format!("FROM {ALPINE} AS base\nARG GREETING=default\nRUN echo \"$GREETING {stamp}\" > /greeting\nFROM base AS final\nRUN echo final-stage > /final\n"),
    )
    .unwrap();
    let data = dir.join("data");
    let (ours, theirs) = ("quayside-live/options:ours", "quayside-live/options:theirs");
    let spec = BuildSpec {
        context: dir.display().to_string(),
        tags: vec![ours.into()],
        target: Some("base".into()),
        build_args: vec![engine::EnvVar { key: "GREETING".into(), value: "hello".into() }],
        ..Default::default()
    };

    let context = match engine::wsl::distro_of(&b.prefix) {
        Some(_) => engine::wsl_path(&dir.display().to_string()),
        None => dir.display().to_string(),
    };
    run(&b, &["build", "--target", "base", "--build-arg", "GREETING=hello", "-t", theirs, &context]).await;

    let mut last = None;
    crate::builds::run(&b, &data, "options-1", &spec, CancellationToken::new(), |p| last = Some(p.clone())).await.unwrap();
    let progress = last.take().unwrap();
    eprintln!("{:#?}", progress.steps.iter().map(|s| (&s.instruction, s.status)).collect::<Vec<_>>());
    assert!(!progress.steps.iter().any(|s| s.instruction.contains("final-stage")), "the stage after the target isn't built: {progress:#?}");
    let greeting = progress.steps.iter().find(|s| s.instruction.contains("/greeting")).unwrap_or_else(|| panic!("{progress:#?}"));
    assert_eq!(greeting.status, StepStatus::Cached, "the outside build's cache is reused and shown as cached");
    assert_eq!(run(&b, &["run", "--rm", ours, "cat", "/greeting"]).await.trim(), format!("hello {stamp}"));
    assert_eq!(run(&b, &["run", "--rm", theirs, "cat", "/greeting"]).await.trim(), format!("hello {stamp}"));
    assert!(b.run(args(&["run", "--rm", ours, "cat", "/final"]), ACTION_TIMEOUT).await.is_err(), "no final stage in the image");
    for tag in [ours, theirs] {
        let _ = b.remove(ObjectType::Image, tag, true).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A build reads a secret from a file without the value landing in the image or the build
/// record, and builds for another platform, where the engine can.
async fn build_secrets_and_platform(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("build-secrets");
    let data = dir.join("data");
    std::fs::write(dir.join("token.txt"), "s3cret-value").unwrap();
    // BuildKit leaves secrets out of its cache key, so the step is unique to this run.
    let stamp = std::process::id();
    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN --mount=type=secret,id=token,required=true echo {stamp} > /stamp && wc -c < /run/secrets/token > /token-length\n")).unwrap();
    let tag = "quayside-live/secret:1";
    let spec = BuildSpec {
        context: dir.display().to_string(),
        tags: vec![tag.into()],
        secrets: vec![engine::build::BuildSecret { id: "token".into(), file: dir.join("token.txt").display().to_string() }],
        ..Default::default()
    };
    let mut last = None;
    let built = crate::builds::run(&b, &data, "secret-1", &spec, CancellationToken::new(), |p| last = Some(p.clone())).await;
    match engine::build::secrets_support(b.kind) {
        Support::Available => {
            built.unwrap();
            assert_eq!(run(&b, &["run", "--rm", tag, "cat", "/token-length"]).await.trim(), "12");
            let record = std::fs::read_to_string(crate::places::under(&data, "builds").join("secret-1.json")).unwrap();
            assert!(!record.contains("s3cret-value"), "the build record keeps the path, not the value");
            let _ = b.remove(ObjectType::Image, tag, true).await;
        }
        Support::Unsupported { .. } => assert!(matches!(built, Err(EngineError::Unsupported(_))), "{built:?}"),
    }

    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nCOPY token.txt /copied\n")).unwrap();
    let tag = "quayside-live/arm:1";
    let spec = BuildSpec { context: dir.display().to_string(), tags: vec![tag.into()], platform: Some("linux/arm64".into()), ..Default::default() };
    let built = crate::builds::run(&b, &data, "platform-1", &spec, CancellationToken::new(), |_| {}).await;
    match engine::build::platforms_support(b.kind) {
        Support::Available => {
            built.unwrap();
            let inspect = b.inspect(ObjectType::Image, tag).await.unwrap();
            assert_eq!(inspect["Architecture"].as_str(), Some("arm64"), "{inspect}");
            let _ = b.remove(ObjectType::Image, tag, true).await;
            // Podman's build retagged the local base image as its arm64 variant; get the native one back.
            if b.kind == EngineKind::Podman {
                run(&b, &["pull", ALPINE]).await;
            }
        }
        Support::Unsupported { .. } => assert!(matches!(built, Err(EngineError::Unsupported(_))), "{built:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
