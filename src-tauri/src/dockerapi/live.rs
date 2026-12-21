//! Live: the unmodified `docker` CLI, Buildx and Docker Compose against Quayside's endpoint on WSL
//! Containers. Ignored by default; it downloads the pinned CLI into `target/` once.
//!
//! `cargo test --lib -- --ignored dockerapi::live --test-threads=1`

use std::{path::PathBuf, sync::Arc, time::Duration};

use tokio_util::sync::CancellationToken;

use super::{Target, docker_host, proxy};
use crate::{
    dockertools,
    engine::{
        self, Backend, cli,
        model::{EngineKind, EngineState},
    },
    mcp::pipe,
};

const WEB_PORT: u16 = 18990;
const COMPOSE_PORT: u16 = 18991;

struct Docker {
    exe: PathBuf,
    env: Vec<(String, String)>,
    cwd: PathBuf,
}

impl Docker {
    async fn run(&self, args: &[&str]) -> (bool, String) {
        eprintln!("$ docker {}", args.join(" "));
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut cmd = cli::command(&self.exe, &args);
        cmd.current_dir(&self.cwd);
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        let out = tokio::time::timeout(Duration::from_secs(120), cmd.output()).await.expect("docker timed out").expect("docker ran");
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    async fn ok(&self, args: &[&str]) -> String {
        let (ok, text) = self.run(args).await;
        assert!(ok, "docker {} failed:\n{text}", args.join(" "));
        text
    }
}

async fn http_get(port: u16, path: &str) -> Option<String> {
    for _ in 0..40 {
        if let Ok(response) = reqwest::get(format!("http://127.0.0.1:{port}{path}")).await
            && response.status().is_success()
        {
            return response.text().await.ok();
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    None
}

pub(crate) async fn tools() -> (PathBuf, PathBuf) {
    let data = tools_dir();
    if dockertools::installed_cli(&data).is_none() {
        dockertools::download(&data, &CancellationToken::new(), &mut |line| eprintln!("{line}")).await.expect("the docker CLI downloads");
    }
    dockertools::installed_cli(&data).expect("installed")
}

/// Serves `\\.\pipe\quayside-docker-dev` on WSL Containers for `QUAYSIDE_LIVE_SERVE_SECS` seconds
/// (default 600), for trying clients by hand while working on the endpoint.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "serves until it times out"]
async fn live_serve() {
    let detected = engine::detect(EngineKind::Wslc).await;
    let Some(exe) = detected.exe.clone() else { return };
    let backend = Backend { kind: EngineKind::Wslc, exe, prefix: Vec::new() };
    let (target, _pool) = Target::new(backend, 1).await.unwrap();
    let mut listener = pipe::Listener::bind_named(r"\\.\pipe\quayside-docker-dev").await.unwrap();
    let secs = std::env::var("QUAYSIDE_LIVE_SERVE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(600);
    let serve = async move {
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve(stream, proxy::Conn::new(Ok::<Arc<Target>, String>(target.clone()))));
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(secs), serve).await;
}

/// Quayside's endpoint on a private pipe for WSL Containers, serving until the test ends.
pub(crate) async fn private_endpoint() -> Option<(Backend, String)> {
    let detected = engine::detect(EngineKind::Wslc).await;
    let (Some(exe), EngineState::Ready { .. }) = (detected.exe.clone(), &detected.state) else {
        eprintln!("WSL Containers isn't ready here; skipped");
        return None;
    };
    let backend = Backend { kind: EngineKind::Wslc, exe, prefix: Vec::new() };
    let (target, pool) = Target::new(backend.clone(), 1).await.unwrap();
    let address = format!(r"\\.\pipe\quayside-docker-live-{}-{}", std::process::id(), rand_suffix());
    let mut listener = pipe::Listener::bind_named(&address).await.unwrap();
    tokio::spawn(async move {
        let _pool = pool;
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve(stream, proxy::Conn::new(Ok::<Arc<Target>, String>(target.clone()))));
            }
        }
    });
    Some((backend, address))
}

/// The pinned docker CLI and Compose, downloaded into `target/live-docker-tools` once.
pub(crate) fn tools_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("live-docker-tools")
}

/// Quayside's endpoint on a private pipe for WSL Containers, and a docker CLI pointed at it.
async fn endpoint() -> Option<(Backend, Docker, PathBuf)> {
    let (backend, address) = private_endpoint().await?;
    let (cli, plugins) = tools().await;
    let work = std::env::temp_dir().join(format!("quayside-docker-live-{}-{}", std::process::id(), rand_suffix()));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("config.json"), serde_json::json!({ "cliPluginsExtraDirs": [plugins] }).to_string()).unwrap();
    let docker = Docker {
        exe: cli,
        env: vec![("DOCKER_HOST".into(), docker_host(&address)), ("DOCKER_CONFIG".into(), work.display().to_string()), ("NO_COLOR".into(), "1".into())],
        cwd: work.clone(),
    };
    Some((backend, docker, work))
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() % 1_000_000).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WSL Containers; downloads the docker CLI once"]
async fn live_docker_cli_and_compose_on_wslc() {
    let Some((backend, docker, work)) = endpoint().await else { return };
    let _ = docker.run(&["rm", "-f", "qs-live-web", "qs-live-sock"]).await;

    // The server is WSL Containers' own daemon.
    let version = docker.ok(&["version", "--format", "{{.Server.Version}} {{.Server.APIVersion}}"]).await;
    assert!(version.contains("1.4"), "{version}");

    // `docker run` creates through wslc, attaches on the daemon, starts through wslc and removes.
    let out = docker.ok(&["run", "--rm", "busybox:1.37", "echo", "hello-from-wslc"]).await;
    assert!(out.contains("hello-from-wslc"), "{out}");

    // A published port reaches Windows, and every client sees this PC's port.
    docker.ok(&["run", "-d", "--name", "qs-live-web", "-p", &format!("127.0.0.1:{WEB_PORT}:80"), "-e", "GREETING=hi", "busybox:1.37", "httpd", "-f", "-p", "80", "-h", "/etc"]).await;
    assert!(http_get(WEB_PORT, "/hostname").await.is_some(), "the published port answers from Windows");
    assert!(docker.ok(&["port", "qs-live-web"]).await.contains(&format!("127.0.0.1:{WEB_PORT}")));
    assert!(docker.ok(&["ps", "--filter", "name=qs-live-web", "--format", "{{.Ports}}"]).await.contains(&format!("127.0.0.1:{WEB_PORT}->80/tcp")));
    assert!(backend.containers().await.unwrap().iter().any(|c| c.name == "qs-live-web"), "Quayside's own list shows it");

    // exec, the environment and host.docker.internal.
    let out = docker.ok(&["exec", "qs-live-web", "sh", "-c", "echo $GREETING; grep host.docker.internal /etc/hosts"]).await;
    assert!(out.contains("hi") && out.contains("host.docker.internal"), "{out}");

    // Copy both ways.
    std::fs::write(work.join("in.txt"), "copied-in").unwrap();
    docker.ok(&["cp", "in.txt", "qs-live-web:/tmp/in.txt"]).await;
    docker.ok(&["cp", "qs-live-web:/tmp/in.txt", "out.txt"]).await;
    assert_eq!(std::fs::read_to_string(work.join("out.txt")).unwrap(), "copied-in");

    // Stop and start again through wslc: the port comes back.
    docker.ok(&["stop", "-t", "1", "qs-live-web"]).await;
    docker.ok(&["start", "qs-live-web"]).await;
    assert!(http_get(WEB_PORT, "/hostname").await.is_some(), "the port answers after a restart");
    docker.ok(&["rm", "-f", "qs-live-web"]).await;

    // BuildKit through Buildx, then the built image runs.
    std::fs::write(work.join("Dockerfile"), "FROM busybox:1.37\nRUN echo built-by-buildkit > /built\n").unwrap();
    docker.ok(&["build", "-q", "-t", "qs-live-build:1", "."]).await;
    assert!(docker.ok(&["run", "--rm", "qs-live-build:1", "cat", "/built"]).await.contains("built-by-buildkit"));
    docker.ok(&["rmi", "qs-live-build:1"]).await;

    // The daemon's socket inside a container, as Testcontainers' Ryuk and extensions mount it.
    let out = docker.ok(&["run", "--rm", "--name", "qs-live-sock", "-v", "//var/run/docker.sock:/var/run/docker.sock", "busybox:1.37", "sh", "-c", "test -S /var/run/docker.sock && echo socket-ok"]).await;
    assert!(out.contains("socket-ok"), "{out}");

    // Volumes and networks go straight to the daemon, and WSL Containers lists them.
    docker.ok(&["volume", "create", "qs-live-vol"]).await;
    docker.ok(&["network", "create", "qs-live-net"]).await;
    assert!(backend.volumes().await.unwrap().iter().any(|v| v.name == "qs-live-vol"));
    docker.ok(&["volume", "rm", "qs-live-vol"]).await;
    docker.ok(&["network", "rm", "qs-live-net"]).await;

    // Docker Compose: networks, a named volume, a folder from this PC, a health-gated dependency,
    // a published port and extra_hosts.
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("docker-api").join("compose.yaml");
    let file = fixture.display().to_string();
    let _ = docker.run(&["compose", "-f", &file, "down", "-v"]).await;
    docker.ok(&["compose", "-f", &file, "up", "-d", "--wait"]).await;
    assert_eq!(http_get(COMPOSE_PORT, "/index.html").await.as_deref().map(str::trim), Some("quayside-compose-ok"));
    let ps = docker.ok(&["compose", "-f", &file, "ps", "--format", "{{.Service}} {{.State}}"]).await;
    assert!(ps.contains("db running") && ps.contains("web running"), "{ps}");
    let hosts = docker.ok(&["compose", "-f", &file, "exec", "web", "cat", "/etc/hosts"]).await;
    assert!(hosts.contains("gw.local"), "{hosts}");
    let listed = backend.containers().await.unwrap();
    assert!(listed.iter().filter(|c| c.compose_project.as_deref() == Some("qs-api-live")).count() == 2, "Quayside sees the Compose app");
    docker.ok(&["compose", "-f", &file, "down", "-v"]).await;
    assert!(!backend.containers().await.unwrap().iter().any(|c| c.compose_project.as_deref() == Some("qs-api-live")));

    let _ = std::fs::remove_dir_all(&work);
}

/// The Compose CLI and Quayside's own Compose runner manage each other's apps on WSL Containers,
/// as `live::outside_compose` checks on Docker Engine and Podman.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WSL Containers; downloads the docker CLI once"]
async fn live_compose_interop_on_wslc() {
    use crate::{apps, engine::compose, engine::model::ContainerState};
    let Some((b, docker, work)) = endpoint().await else { return };
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("interop").join("compose.yaml");
    let project = compose::load(&file).unwrap();
    let name = project.name.clone();
    let path = file.display().to_string();
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let in_app = |all: Vec<crate::engine::model::Container>| all.into_iter().filter(|c| c.compose_project.as_deref() == Some(name.as_str())).collect::<Vec<_>>();
    let _ = docker.run(&["compose", "-f", &path, "down", "-v", "--remove-orphans"]).await;
    let _ = apps::down(&b, &name, Some(&project), true, &token, &mut log).await;

    // Started by the Compose CLI; Quayside lists it, stops and starts it, and removes it.
    docker.ok(&["compose", "-f", &path, "up", "-d"]).await;
    let theirs = in_app(b.containers().await.unwrap());
    assert_eq!(theirs.len(), 2, "{theirs:#?}");
    assert!(theirs.iter().all(|c| c.state == ContainerState::Running), "{theirs:#?}");
    for action in [apps::AppAction::Stop, apps::AppAction::Start] {
        apps::lifecycle(&b, &name, Some(&project), action, &token, &mut log).await.unwrap();
        let want = if action == apps::AppAction::Stop { ContainerState::Exited } else { ContainerState::Running };
        assert!(in_app(b.containers().await.unwrap()).iter().all(|c| c.state == want), "{action:?}");
    }
    apps::down(&b, &name, Some(&project), true, &token, &mut log).await.unwrap();
    assert!(in_app(b.containers().await.unwrap()).is_empty());

    // Started by Quayside; the Compose CLI lists it and takes it down.
    apps::up(&b, &project, false, &token, &mut log).await.unwrap();
    let ps = docker.ok(&["compose", "-f", &path, "ps", "--format", "{{.Service}} {{.State}}"]).await;
    assert!(ps.contains("db running") && ps.contains("web running"), "{ps}");
    // Compose recreates under a temporary name, then renames; Quayside shows the final names.
    docker.ok(&["compose", "-f", &path, "up", "-d", "--force-recreate"]).await;
    let mut names: Vec<String> = in_app(b.containers().await.unwrap()).into_iter().map(|c| c.name).collect();
    names.sort();
    assert_eq!(names, [format!("{name}-db-1"), format!("{name}-web-1")]);
    docker.ok(&["compose", "-f", &path, "down", "-v"]).await;
    assert!(in_app(b.containers().await.unwrap()).is_empty(), "Compose removed Quayside's containers");
    assert!(!b.volumes().await.unwrap().iter().any(|v| v.name.starts_with(&name)), "and its volume");
    let _ = std::fs::remove_dir_all(&work);
}

/// Testcontainers for .NET (`samples/testcontainers`) against Quayside's endpoint on WSL
/// Containers: the Redis and PostgreSQL modules, random host ports, wait strategies, exec, copy,
/// logs, networks with aliases, bind mounts, a Dockerfile build, host ports and Ryuk's clean-up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WSL Containers and the .NET SDK"]
async fn live_testcontainers_dotnet() {
    let Some(dotnet) = cli::find_executable("dotnet", &[]) else {
        eprintln!("skipped: the .NET SDK isn't installed");
        return;
    };
    let Some((_backend, address)) = private_endpoint().await else { return };
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("testcontainers");
    // Docker.DotNet takes `npipe://./pipe/name`, not the docker CLI's `npipe:////./pipe/name`.
    let host = if cfg!(windows) { format!("npipe://./pipe/{}", address.rsplit('\\').next().unwrap_or_default()) } else { docker_host(&address) };
    let mut cmd = cli::command(&dotnet, &["run".to_string(), "--project".into(), project.display().to_string()]);
    cmd.env("DOCKER_HOST", host).env("DOTNET_CLI_TELEMETRY_OPTOUT", "1");
    let out = tokio::time::timeout(Duration::from_secs(900), cmd.output()).await.expect("Testcontainers finished in 15 minutes").expect("dotnet ran");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    eprintln!("{text}");
    assert!(out.status.success() && text.contains("7 of 7 passed"), "Testcontainers failed against Quayside's endpoint");
}