//! Apple's containers through Quayside's Docker API with the real `docker` CLI and Compose, on a
//! Mac with Apple's `container` installed and its services started:
//! `cargo test --lib -- --ignored dockerapi::apple::live --test-threads=1`.
//!
//! GitHub's macOS runners can't boot VMs, so there containers are created but never start; the
//! test checks that the reason comes back and skips what needs a running container. On a Mac
//! that boots them, everything runs.

use std::{path::PathBuf, process::Stdio, time::Duration};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    dockerapi::{Target, proxy},
    dockertools,
    engine::{Backend, model::EngineKind},
    mcp::pipe,
};

struct Docker {
    exe: PathBuf,
    host: String,
    config: PathBuf,
}

struct Out {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl Docker {
    async fn run(&self, args: &[&str]) -> Out {
        let mut command = tokio::process::Command::new(&self.exe);
        command.arg("--host").arg(&self.host).args(args).env("DOCKER_CONFIG", &self.config).stdin(Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(600), command.output()).await.expect("docker answered in time").expect("docker ran");
        let out = Out { ok: out.status.success(), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned() };
        eprintln!("docker {} -> {}\n{}{}", args.join(" "), if out.ok { "ok" } else { "FAILED" }, out.stdout.trim_end(), out.stderr.trim_end());
        out
    }

    async fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args).await;
        assert!(out.ok, "docker {}: {}", args.join(" "), out.stderr);
        out.stdout
    }

    fn backend(&self) -> Backend {
        Backend { kind: EngineKind::Apple, exe: self.exe.clone(), prefix: vec!["--host".into(), self.host.clone()] }
    }
}

/// Quayside's endpoint for Apple on a socket of its own, and the pinned docker CLI and Compose.
async fn endpoint() -> Option<Docker> {
    let Some(container) = crate::engine::apple::cli().filter(|_| EngineKind::HERE.contains(&EngineKind::Apple)) else {
        eprintln!("Apple's container CLI isn't installed; skipped");
        return None;
    };
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("live-docker-tools");
    if dockertools::cli_with_compose(&data).is_none() {
        dockertools::download(&data, &CancellationToken::new(), &mut |line| eprintln!("{line}")).await.expect("the docker CLI downloads");
    }
    let (exe, plugins) = dockertools::cli_with_compose(&data).expect("installed");
    let config = data.join("apple-live-config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("config.json"), serde_json::json!({"cliPluginsExtraDirs": [plugins]}).to_string()).unwrap();

    crate::engine::apple::set_data_dir(data);
    let detected = crate::engine::detect(EngineKind::Apple).await;
    assert!(detected.state.is_ready(), "Apple's containers are ready: {:?}", detected.state);

    let socket = pipe::private_path(&format!("apple-live-{}.sock", std::process::id()));
    let mut listener = pipe::Listener::bind_named(&socket.display().to_string()).await.unwrap();
    let target = Target::apple(container, 1);
    tokio::spawn(async move {
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve(stream, proxy::Conn::new(Ok(target.clone()))));
            }
        }
    });
    Some(Docker { exe, host: format!("unix://{}", socket.display()), config })
}

fn json(text: &str) -> Value {
    serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

async fn clean(docker: &Docker) {
    docker.run(&["rm", "-f", "quayside-live-web"]).await;
    docker.run(&["network", "rm", "quayside-live-net"]).await;
    docker.run(&["volume", "rm", "quayside-live-vol"]).await;
    docker.run(&["rmi", "quayside-live/alpine:1"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs Apple's container"]
async fn live_apple_containers() {
    let Some(docker) = endpoint().await else { return };
    clean(&docker).await;
    let backend = docker.backend();

    let version = json(&docker.ok(&["version", "--format", "{{json .}}"]).await);
    assert_eq!(version["Server"]["ApiVersion"], "1.44");
    assert!(version["Server"]["Version"].as_str().is_some_and(|v| !v.is_empty()));
    docker.ok(&["info"]).await;

    docker.ok(&["pull", "alpine:3.21"]).await;
    assert!(backend.images().await.unwrap().iter().any(|i| i.repository.as_deref() == Some("alpine") && i.tag.as_deref() == Some("3.21")), "the pulled image is listed");
    let image = json(&docker.ok(&["image", "inspect", "alpine:3.21"]).await);
    assert_eq!(image[0]["Architecture"], "arm64");
    docker.ok(&["history", "alpine:3.21"]).await;
    docker.ok(&["tag", "alpine:3.21", "quayside-live/alpine:1"]).await;
    assert!(backend.images().await.unwrap().iter().any(|i| i.repository.as_deref() == Some("quayside-live/alpine")));

    docker.ok(&["network", "create", "--label", "dev.quayside.live=1", "quayside-live-net"]).await;
    assert!(backend.networks().await.unwrap().iter().any(|n| n.name == "quayside-live-net"));
    assert!(backend.networks().await.unwrap().iter().any(|n| n.name == "bridge"), "Apple's default network reads as bridge");
    let network = json(&docker.ok(&["network", "inspect", "quayside-live-net"]).await);
    assert_eq!(network[0]["Labels"]["dev.quayside.live"], "1");
    assert!(network[0]["IPAM"]["Config"][0]["Subnet"].as_str().is_some_and(|s| s.contains('/')));
    docker.ok(&["volume", "create", "quayside-live-vol"]).await;
    assert!(backend.volumes().await.unwrap().iter().any(|v| v.name == "quayside-live-vol"));
    assert_eq!(json(&docker.ok(&["volume", "inspect", "quayside-live-vol"]).await)[0]["Name"], "quayside-live-vol");

    // Quayside's screens refresh from the event stream; Apple's has none, so Quayside polls.
    let mut events = tokio::process::Command::new(&docker.exe);
    events
        .args(["--host", docker.host.as_str(), "events", "--format", "{{json .}}", "--filter", "label=dev.quayside.live=1"])
        .env("DOCKER_CONFIG", &docker.config)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let mut events = events.spawn().unwrap();
    let mut lines = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(events.stdout.take().unwrap()));
    tokio::time::sleep(Duration::from_secs(2)).await;

    docker
        .ok(&["create", "--name", "quayside-live-web", "--network", "quayside-live-net", "-p", "127.0.0.1::80", "-v", "quayside-live-vol:/data", "--label", "dev.quayside.live=1", "-e", "A=1", "alpine:3.21", "sleep", "300"])
        .await;
    let created = tokio::time::timeout(Duration::from_secs(15), async {
        while let Ok(Some(line)) = lines.next_line().await {
            let event = json(&line);
            if event["Action"] == "create" && event["Actor"]["Attributes"]["name"] == "quayside-live-web" {
                return true;
            }
        }
        false
    })
    .await;
    assert!(matches!(created, Ok(true)), "docker events reports the create");
    let _ = events.kill().await;
    // Fresh lists: this backend reads through the endpoint with the docker CLI, while the endpoint's
    // writes end the shared list's reuse for the backend that runs Apple's CLI (`engine::shared`).
    let listed = backend.fresh_containers().await.unwrap();
    let web = listed.iter().find(|c| c.name == "quayside-live-web").expect("the created container is listed");
    assert_eq!(web.state, crate::engine::model::ContainerState::Created);
    let inspect = json(&docker.ok(&["inspect", "quayside-live-web"]).await);
    assert_eq!(inspect[0]["Config"]["Cmd"], serde_json::json!(["sleep", "300"]));
    assert!(inspect[0]["Config"]["Env"].as_array().unwrap().iter().any(|e| e == "A=1"));
    let port = inspect[0]["HostConfig"]["PortBindings"]["80/tcp"][0]["HostPort"].as_str().unwrap_or_default().to_string();
    assert!(port.parse::<u16>().is_ok_and(|p| p > 0), "a free port was published: {port}");
    assert_eq!(docker.ok(&["ps", "-a", "--filter", "label=dev.quayside.live=1", "--format", "{{.Names}}"]).await.trim(), "quayside-live-web");
    docker.ok(&["system", "df"]).await;

    let started = docker.run(&["start", "quayside-live-web"]).await;
    if started.ok {
        running(&docker).await;
    } else {
        assert!(started.stderr.contains("Virtualization is not available"), "start failed for another reason: {}", started.stderr);
        eprintln!("This Mac can't boot Apple's VMs, so containers weren't started.");
    }

    docker.ok(&["rm", "-f", "quayside-live-web"]).await;
    assert!(!backend.fresh_containers().await.unwrap().iter().any(|c| c.name == "quayside-live-web"));
    docker.ok(&["network", "rm", "quayside-live-net"]).await;
    docker.ok(&["volume", "rm", "quayside-live-vol"]).await;
    docker.ok(&["rmi", "quayside-live/alpine:1"]).await;

    compose(&docker, started.ok).await;
}

/// What needs a running container.
async fn running(docker: &Docker) {
    assert_eq!(docker.ok(&["exec", "quayside-live-web", "sh", "-c", "echo $A"]).await.trim(), "1");
    let failed = docker.run(&["exec", "quayside-live-web", "sh", "-c", "exit 3"]).await;
    assert!(!failed.ok, "an exec's exit code comes back");
    let dir = std::env::temp_dir().join(format!("quayside-apple-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hello.txt");
    std::fs::write(&file, "from the Mac").unwrap();
    docker.ok(&["cp", &file.display().to_string(), "quayside-live-web:/tmp/"]).await;
    assert_eq!(docker.ok(&["exec", "quayside-live-web", "cat", "/tmp/hello.txt"]).await, "from the Mac");
    docker.ok(&["cp", "quayside-live-web:/etc/hostname", &dir.display().to_string()]).await;
    assert!(dir.join("hostname").is_file());
    let _ = std::fs::remove_dir_all(&dir);
    docker.ok(&["stats", "--no-stream", "quayside-live-web"]).await;
    docker.ok(&["logs", "quayside-live-web"]).await;
    assert_eq!(docker.ok(&["run", "--rm", "alpine:3.21", "echo", "hello"]).await.trim(), "hello");
    docker.ok(&["stop", "-t", "1", "quayside-live-web"]).await;
}

/// Compose creates its project's network, volume and containers; on a Mac that boots VMs it also
/// brings the app up.
async fn compose(docker: &Docker, boots: bool) {
    let dir = std::env::temp_dir().join(format!("quayside-apple-compose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("compose.yaml");
    std::fs::write(
        &file,
        "name: quayside-live\nservices:\n  web:\n    image: alpine:3.21\n    command: [\"sleep\", \"300\"]\n    ports: [\"127.0.0.1::80\"]\n    volumes: [\"data:/data\"]\n  worker:\n    image: alpine:3.21\n    command: [\"sleep\", \"300\"]\n    depends_on: [web]\nvolumes:\n  data: {}\n",
    )
    .unwrap();
    let file = file.display().to_string();
    let compose = |args: &[&str]| -> Vec<String> { ["compose", "-f", file.as_str()].iter().chain(args).map(|s| s.to_string()).collect() };
    let run = |args: Vec<String>| async move { docker.ok(&args.iter().map(String::as_str).collect::<Vec<_>>()).await };
    run(compose(&["down", "-v"])).await;
    if boots {
        run(compose(&["up", "-d"])).await;
    } else {
        run(compose(&["create"])).await;
    }
    let names = run(compose(&["ps", "-a", "--format", "{{.Name}}"])).await;
    let mut names: Vec<&str> = names.lines().collect();
    names.sort();
    assert_eq!(names, ["quayside-live-web-1", "quayside-live-worker-1"]);
    assert!(docker.ok(&["network", "ls", "--format", "{{.Name}}"]).await.lines().any(|n| n == "quayside-live_default"));
    run(compose(&["down", "-v"])).await;
    assert!(!docker.ok(&["ps", "-a", "--format", "{{.Names}}"]).await.contains("quayside-live-"));
    let _ = std::fs::remove_dir_all(&dir);
}
