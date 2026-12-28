//! Live tests for remote engines: an sshd container that runs an engine, published on 127.0.0.1
//! only, reached with a throwaway key and a known_hosts file in a temporary folder. Nothing here
//! reads or writes `~/.ssh`, your Docker contexts or Podman's connections, and the container and its
//! volumes go when the test ends, passed or not.
//!
//! ```text
//! cargo test --lib -- --ignored remote::live --test-threads=1     # every one this computer can run
//! cargo test --lib -- --ignored ::docker --test-threads=1          # with the rest of Docker's
//! ```
//!
//! Docker runs both kinds of host (Docker in Docker, and Podman in Podman's image); on Linux CI's
//! Podman job, Podman runs a Podman host. Each test prints its times; `QUAYSIDE_LIVE_BUDGETS=1`
//! holds them to the spec's budget.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{
    Identity, RemoteEngine, RemoteKind,
    check::{self, Draft, NextStep, StepStatus},
    commands, contexts, forward,
    heartbeat::{self, Echo},
    ssh::{self, Probe},
};
use crate::engine::{ACTION_TIMEOUT, Backend, ContainerAction, ObjectType, RunSpec, VolumeSpec, model::EngineKind};

/// docker:29-dind, pinned.
const DIND: &str = "docker.io/library/docker@sha256:2e5afaf0dca61bfd7da2939d4d446772b9fdcd2f9da0d18a4613d4a454dfb30c";
/// quay.io/podman/stable:v5, pinned.
const PODMAN: &str = "quay.io/podman/stable@sha256:f7a17ef911a2b9b866ada8a9426a07e29a6e4f8109ef8c0e0b7010c2541b4e49";
const ALPINE: &str = "docker.io/library/alpine:3.21";

/// The image with sshd added, built once and kept like a pulled image.
fn image(kind: RemoteKind) -> (&'static str, String) {
    match kind {
        RemoteKind::Docker => ("quayside-live-sshd-docker:1", format!("FROM {DIND}\nRUN apk add --no-cache openssh-server && ssh-keygen -A\n")),
        RemoteKind::Podman => ("quayside-live-sshd-podman:1", format!("FROM {PODMAN}\nRUN dnf -y install openssh-server && dnf clean all && ssh-keygen -A\n")),
    }
}

/// What the container runs: the key it accepts, the engine, then sshd in the foreground.
fn start_script(kind: RemoteKind) -> String {
    let engine = match kind {
        RemoteKind::Docker => "(DOCKER_TLS_CERTDIR= dockerd-entrypoint.sh dockerd > /var/log/engine.log 2>&1 &)",
        RemoteKind::Podman => "mkdir -p /run/podman && (podman system service --time=0 unix:///run/podman/podman.sock > /var/log/engine.log 2>&1 &)",
    };
    [
        "set -e",
        "mkdir -p /root/.ssh",
        "printf '%s\\n' \"$AUTHORIZED_KEY\" > /root/.ssh/authorized_keys",
        "chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys",
        // A locked root account (`!` in /etc/shadow) refuses keys too.
        "sed -i 's/^root:!/root:*/' /etc/shadow || true",
        "printf 'PermitRootLogin prohibit-password\\nPasswordAuthentication no\\n' >> /etc/ssh/sshd_config",
        engine,
        "exec /usr/sbin/sshd -D -e",
    ]
    .join("\n")
}

/// The sshd container, removed with its volumes when this goes out of scope.
struct Host {
    engine: Backend,
    name: String,
    port: u16,
    dir: PathBuf,
    key: PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let args = self.engine.argv(crate::engine::strings(&["rm", "--force", "--volumes", &self.name]));
        let _ = std::process::Command::new(&self.engine.exe).args(args).output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn run(b: &Backend, args: &[&str]) -> String {
    match b.run(crate::engine::strings(args), ACTION_TIMEOUT).await {
        Ok(out) => out,
        Err(e) => panic!("{} {}: {e:?}", b.kind.display_name(), args.join(" ")),
    }
}

/// A throwaway key in `dir`, readable by this account alone (Windows' OpenSSH refuses one others can read).
fn make_key(dir: &Path) -> PathBuf {
    let client = ssh::client().expect("an OpenSSH client");
    let keygen = ssh::tool(&client, "ssh-keygen").expect("ssh-keygen");
    let key = dir.join("id_live");
    let out = std::process::Command::new(keygen).args(["-q", "-t", "ed25519", "-N", "", "-C", "quayside-live", "-f"]).arg(&key).output().unwrap();
    assert!(out.status.success(), "ssh-keygen: {}", String::from_utf8_lossy(&out.stderr));
    if cfg!(windows) {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let _ = std::process::Command::new("icacls").arg(&key).args(["/inheritance:r", "/grant:r", &format!("{user}:F")]).output();
    }
    key
}

impl Host {
    async fn start(engine: Backend, kind: RemoteKind) -> Host {
        let dir = crate::live::temp_dir(&format!("remote-{}", kind.program()));
        let key = make_key(&dir);
        let public = std::fs::read_to_string(format!("{}.pub", key.display())).unwrap();
        let (tag, dockerfile) = image(kind);
        if engine.inspect(ObjectType::Image, tag).await.is_err() {
            let started = Instant::now();
            engine
                .run_input(crate::engine::strings(&["build", "--tag", tag, "-"]), dockerfile.as_bytes(), Duration::from_secs(1800))
                .await
                .unwrap_or_else(|e| panic!("building {tag}: {e:?}"));
            eprintln!("built {tag} in {:?}", started.elapsed());
        }
        let name = format!("quayside-live-sshd-{}-{}", kind.program(), std::process::id());
        let _ = engine.remove(ObjectType::Container, &name, true).await;
        let env = format!("AUTHORIZED_KEY={}", public.trim());
        let script = start_script(kind);
        // From here on the container goes with `host`, however the test ends.
        let mut host = Host { engine: engine.clone(), name: name.clone(), port: 0, dir, key };
        run(
            &engine,
            &["run", "--detach", "--privileged", "--name", &name, "--publish", "127.0.0.1::22", "--env", &env, "--entrypoint", "sh", tag, "-c", &script],
        )
        .await;
        let published = run(&engine, &["port", &name, "22/tcp"]).await;
        host.port = published
            .lines()
            .find_map(|l| l.trim().rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()))
            .unwrap_or_else(|| panic!("no published port: {published}"));
        host
    }

    fn draft(&self, kind: RemoteKind) -> Draft {
        Draft {
            name: format!("live-{}", kind.program()),
            kind,
            host: "127.0.0.1".into(),
            user: Some("root".into()),
            port: Some(self.port as u32),
            identity: Identity::Key { path: self.key.display().to_string() },
        }
    }

    /// Waits for sshd and the engine inside to answer. It reads the host key into a known_hosts of
    /// its own, so the test proper still meets the key as unknown.
    async fn wait(&self, target: &ssh::Target, kind: RemoteKind) {
        let deadline = Instant::now() + Duration::from_secs(240);
        let scratch = self.dir.join("wait");
        let mut waiting = target.clone();
        waiting.known_hosts = vec![scratch.join("known_hosts")];
        loop {
            if let Ok(Probe::New(lines)) = ssh::probe(&waiting, &scratch).await
                && let Some(key) = lines.first().and_then(|l| ssh::known_hosts_key(l))
            {
                let _ = ssh::trust(&scratch.join("known_hosts"), &lines, &key.fingerprint);
            }
            if let Ok(out) = waiting.run(&[kind.program(), "info"], ssh::QUICK).await
                && out.success
            {
                return;
            }
            if Instant::now() > deadline {
                let logs = run(&self.engine, &["logs", "--tail", "40", &self.name]).await;
                panic!("sshd or {} in {} didn't come up:\n{logs}", kind.program(), self.name);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

fn budget(what: &str, took: Duration, limit: Duration) {
    eprintln!("{what}: {took:?} (budget {limit:?})");
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(took <= limit, "{what} took {took:?}, over its {limit:?} budget");
    }
}

/// The whole journey on one host: the connection test stops at an unknown host key, trusting it
/// lets the test pass, then Quayside uses the engine as it would any other.
async fn remote_over_ssh(host_engine: Backend, kind: RemoteKind) {
    let host = Host::start(host_engine, kind).await;
    let data = host.dir.join("data");
    let draft = host.draft(kind);
    let checked = draft.check().unwrap();
    let target = checked.target(ssh::client().unwrap(), &data);
    host.wait(&target, kind).await;
    let cancel = CancellationToken::new();

    // Nothing trusts the host yet: the test says so with the key's fingerprint, and records nothing.
    let started = Instant::now();
    let report = check::run(&checked, &data, &cancel, &mut |_| {}).await;
    let connect = report.steps.iter().find(|s| s.id == "connect").unwrap();
    assert_eq!(connect.status, StepStatus::Fail, "{report:#?}");
    assert_eq!(report.verdict.as_ref().and_then(|v| v.next), Some(NextStep::Trust), "{report:#?}");
    let offered = report.host_key.clone().expect("the key the host offered");
    assert!(offered.key.fingerprint.starts_with("SHA256:"));
    assert!(!super::known_hosts(&data).exists(), "an unknown key is never recorded without a person trusting it");
    budget("test to the host key", started.elapsed(), Duration::from_secs(10));

    // Trusting it, as remote_engine_trust does: the host is asked again, and only that key goes in.
    let Ok(Probe::New(lines)) = ssh::probe(&target, &super::scratch_dir(&data)).await else { panic!("the host still offers a new key") };
    ssh::trust(&super::known_hosts(&data), &lines, &offered.key.fingerprint).unwrap();

    let started = Instant::now();
    let mut steps_seen = 0;
    let report = check::run(&checked, &data, &cancel, &mut |r| steps_seen = r.steps.iter().filter(|s| s.status != StepStatus::Pending).count()).await;
    let took = started.elapsed();
    for step in &report.steps {
        eprintln!("  {:>8} {:<16} {:>6} ms  {}", format!("{:?}", step.status), step.title, step.elapsed_ms.unwrap_or_default(), step.summary);
    }
    let verdict = report.verdict.clone().unwrap();
    assert!(matches!(verdict.status, StepStatus::Pass | StepStatus::Warn), "{report:#?}");
    assert_eq!(steps_seen, 6);
    assert!(report.version.is_some());
    assert!(report.latency_ms.is_some());
    for step in report.steps.iter().filter(|s| s.id != "client") {
        assert_eq!(step.status, StepStatus::Pass, "{step:#?}");
    }
    if kind == RemoteKind::Podman {
        assert_eq!(report.socket.as_deref(), Some("/run/podman/podman.sock"), "the socket the Podman connection names");
    }
    budget("connection test", took, Duration::from_secs(15));

    // The engine in use.
    let engine = RemoteEngine {
        id: super::new_id(&[]),
        name: checked.name.clone(),
        kind,
        host: "127.0.0.1".into(),
        user: Some("root".into()),
        port: Some(host.port),
        identity: checked.identity.clone(),
        socket: report.socket.clone(),
        terminal: None,
        added_ms: 0,
    };
    let started = Instant::now();
    let backend = commands::backend(&engine, &data).await.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(backend.remote().map(|r| r.id), Some(engine.id.clone()));
    assert!(backend.containers().await.is_ok());
    budget("connect and list", started.elapsed(), Duration::from_secs(10));

    // Docker clients reach it through Quayside's Docker API, by its endpoint.
    let route = super::route_for(&backend).expect("a remote engine's route").unwrap();
    assert_eq!(route, crate::dockerapi::upstream::Route::Socket(forward::address(&engine.id)));
    let (pinged, api) = forward::running(&engine.id).unwrap().upstream.warm().await.unwrap_or_else(|e| panic!("the endpoint's ping: {e}"));
    eprintln!("ping through the endpoint: {pinged:?}, API {api:?}");

    let name = format!("quayside-live-remote-{}", std::process::id());
    let _ = backend.remove(ObjectType::Container, &name, true).await;
    let spec = RunSpec { image: ALPINE.into(), name: Some(name.clone()), command: Some("sleep 600".into()), ..Default::default() };
    backend.run_container(&spec).await.unwrap_or_else(|e| panic!("run on the remote engine: {e:?}"));
    assert!(backend.containers().await.unwrap().iter().any(|c| c.name == name));
    let echoed = run(&backend, &["exec", &name, "echo", "it's here"]).await;
    assert_eq!(echoed.trim(), "it's here", "words reach the container as they were");
    // A folder on this computer can't be mounted there.
    let local = RunSpec {
        image: ALPINE.into(),
        volumes: vec![VolumeSpec { source: host.dir.display().to_string(), target: "/x".into(), read_only: false }],
        ..Default::default()
    };
    assert!(backend.args_run(&local).is_err() || !cfg!(windows), "a Windows folder never reaches the host");

    // One long-lived event stream follows the engine; stopping the container shows up on it.
    let stream_cancel = CancellationToken::new();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let events = backend.clone();
    let stop = stream_cancel.clone();
    let follower = tokio::spawn(async move {
        let args = events.args_events();
        crate::streams::stream_lines(&events.exe, &args, stop, |signal| {
            if let crate::streams::Signal::Line { stderr: false, text } = signal
                && let Some(event) = events.parse_event(&text, 1)
            {
                let _ = tx.send(event);
            }
        })
        .await
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let started = Instant::now();
    // Kill rather than stop: `sleep` as a container's first process ignores SIGTERM, and a stop
    // would time the engine's 10-second grace instead of the stream.
    backend.container_action(&name, ContainerAction::Kill).await.unwrap();
    let seen = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(event) = rx.recv().await {
            if event.object_type == "container" && matches!(event.action.as_str(), "die" | "stop" | "died" | "kill") {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(seen, "the kill reached the event stream");
    budget("kill seen on the event stream", started.elapsed(), Duration::from_secs(5));
    stream_cancel.cancel();
    let _ = follower.await;

    if kind == RemoteKind::Docker {
        // Ten refreshes go over the connections the endpoint keeps, not ten SSH sign-ins.
        for _ in 0..10 {
            backend.containers().await.unwrap();
        }
        let sessions = run(&host.engine, &["exec", &host.name, "sh", "-c", "ps -o args | grep -c '[d]ial-stdio' || true"]).await;
        let sessions: u32 = sessions.trim().parse().unwrap_or(0);
        eprintln!("dial-stdio sessions after 10 refreshes: {sessions}");
        assert!(sessions <= 4, "{sessions} sessions for 10 refreshes: connections aren't reused");

        // Your terminal's Docker context, in a Docker settings folder of the test's own.
        let config = host.dir.join("docker-config");
        let context = contexts::terminal_name(&engine.name);
        assert_eq!(contexts::add_docker_context(&config, &context, &engine.url(), &engine.name), Ok(true));
        let inspected = std::process::Command::new(&backend.exe)
            .arg("--config")
            .arg(&config)
            .args(["context", "inspect", &context, "--format", "{{.Endpoints.docker.Host}}"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&inspected.stdout).trim(), engine.url());
        contexts::remove_docker_context(&config, &context).unwrap();
    }
    if kind == RemoteKind::Podman
        && let Some(podman) = crate::engine::cli::find_executable("podman", &[])
    {
        // Your terminal's Podman connection, in Podman settings of the test's own.
        let home = host.dir.join("podman-config");
        let env = vec![
            ("PODMAN_CONNECTIONS_CONF".to_string(), home.join("podman-connections.json").display().to_string()),
            ("XDG_CONFIG_HOME".to_string(), home.display().to_string()),
            ("APPDATA".to_string(), home.display().to_string()),
        ];
        let context = contexts::terminal_name(&engine.name);
        assert_eq!(contexts::add_podman_connection(&podman, &context, &engine.url(), &env).await, Ok(true));
        assert_eq!(contexts::add_podman_connection(&podman, &context, &engine.url(), &env).await, Ok(false), "one by that name stays");
        contexts::remove_podman_connection(&podman, &context, &env).await.unwrap();
    }

    // Round trips through the echo the latency lamp uses.
    let (mut echo, opened) = Echo::open(&target).await.unwrap();
    let samples = echo.sample(5).await.unwrap();
    let median = heartbeat::median(&samples).unwrap();
    eprintln!("echo: opened in {opened:?}, round trips {samples:?}, median {median} ms");
    budget("echo round trip", Duration::from_millis(median.into()), Duration::from_millis(150));

    let _ = backend.remove(ObjectType::Container, &name, true).await;
    forward::stop(&engine.id);
    super::unplace(&engine.id);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_hosts_a_remote_docker_engine() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        remote_over_ssh(engine, RemoteKind::Docker).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_hosts_a_remote_podman_engine() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        remote_over_ssh(engine, RemoteKind::Podman).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Podman to run an sshd container"]
async fn podman_hosts_a_remote_podman_engine() {
    if let Some(engine) = crate::live::backend(EngineKind::Podman).await {
        remote_over_ssh(engine, RemoteKind::Podman).await;
    }
}
