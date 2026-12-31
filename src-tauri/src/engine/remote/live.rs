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
    ports,
    ssh::{self, Probe},
};
use crate::engine::{ACTION_TIMEOUT, Backend, ContainerAction, ObjectType, RunSpec, VolumeSpec, model::EngineKind};

/// docker:29-dind, pinned.
const DIND: &str = "docker.io/library/docker@sha256:2e5afaf0dca61bfd7da2939d4d446772b9fdcd2f9da0d18a4613d4a454dfb30c";
/// quay.io/podman/stable:v5, pinned.
const PODMAN: &str = "quay.io/podman/stable@sha256:f7a17ef911a2b9b866ada8a9426a07e29a6e4f8109ef8c0e0b7010c2541b4e49";
const ALPINE: &str = "docker.io/library/alpine:3.21";

/// The image with sshd added, built once and kept like a pulled image. `tc` puts the host a
/// measured distance away for the port forwarding tests.
fn image(kind: RemoteKind) -> (&'static str, String) {
    match kind {
        RemoteKind::Docker => ("quayside-live-sshd-docker:2", format!("FROM {DIND}\nRUN apk add --no-cache openssh-server iproute2-tc && ssh-keygen -A\n")),
        RemoteKind::Podman => {
            ("quayside-live-sshd-podman:2", format!("FROM {PODMAN}\nRUN dnf -y install openssh-server iproute-tc && dnf clean all && ssh-keygen -A\n"))
        }
    }
}

/// What the container runs: the keys it accepts (the second may not forward ports), the engine,
/// then sshd in the foreground, with forwarding on whatever the image's sshd_config says.
/// `own_namespaces` gives Podman's containers their own network and UTS namespaces, as on a host
/// that isn't itself a container: the image's containers.conf shares its container's, where a
/// container can't take a hostname or a `net.*` sysctl.
fn start_script(kind: RemoteKind, own_namespaces: bool) -> String {
    let engine = match kind {
        RemoteKind::Docker => "(DOCKER_TLS_CERTDIR= dockerd-entrypoint.sh dockerd > /var/log/engine.log 2>&1 &)",
        RemoteKind::Podman => "mkdir -p /run/podman && (podman system service --time=0 unix:///run/podman/podman.sock > /var/log/engine.log 2>&1 &)",
    };
    let mut lines = vec![
        "set -e",
        "mkdir -p /root/.ssh",
        "printf '%s\\n' \"$AUTHORIZED_KEY\" > /root/.ssh/authorized_keys",
        "printf 'no-port-forwarding %s\\n' \"$RESTRICTED_KEY\" >> /root/.ssh/authorized_keys",
        "chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys",
        // A locked root account (`!` in /etc/shadow) refuses keys too.
        "sed -i 's/^root:!/root:*/' /etc/shadow || true",
        "printf 'PermitRootLogin prohibit-password\\nPasswordAuthentication no\\n' >> /etc/ssh/sshd_config",
    ];
    if own_namespaces && kind == RemoteKind::Podman {
        lines.push("mkdir -p /etc/containers/containers.conf.d");
        lines.push("printf '[containers]\\nnetns=\"private\"\\nutsns=\"private\"\\n' > /etc/containers/containers.conf.d/99-quayside-live.conf");
    }
    lines.extend([
        engine,
        // Alpine's sshd_config turns forwarding off; the command line wins over the file. VERBOSE
        // logs each session, which `Host::sessions` counts.
        "exec /usr/sbin/sshd -D -e -o AllowTcpForwarding=yes -o LogLevel=VERBOSE",
    ]);
    lines.join("\n")
}

/// The sshd container, removed with its volumes when this goes out of scope.
struct Host {
    engine: Backend,
    name: String,
    port: u16,
    dir: PathBuf,
    key: PathBuf,
    /// A key the host accepts but won't forward ports for (`no-port-forwarding`).
    restricted: PathBuf,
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
fn make_key(dir: &Path, name: &str) -> PathBuf {
    let client = ssh::client().expect("an OpenSSH client");
    let keygen = ssh::tool(&client, "ssh-keygen").expect("ssh-keygen");
    let key = dir.join(name);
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
        Host::launch(engine, kind, false).await
    }

    /// A host whose Podman gives containers namespaces of their own, as a Linux host's does (see
    /// `start_script`).
    async fn with_own_namespaces(engine: Backend, kind: RemoteKind) -> Host {
        Host::launch(engine, kind, true).await
    }

    async fn launch(engine: Backend, kind: RemoteKind, own_namespaces: bool) -> Host {
        let dir = crate::live::temp_dir(&format!("remote-{}", kind.program()));
        let key = make_key(&dir, "id_live");
        let restricted = make_key(&dir, "id_live_restricted");
        let public = |key: &Path| std::fs::read_to_string(format!("{}.pub", key.display())).unwrap().trim().to_string();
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
        let env = format!("AUTHORIZED_KEY={}", public(&key));
        let restricted_env = format!("RESTRICTED_KEY={}", public(&restricted));
        let script = start_script(kind, own_namespaces);
        // From here on the container goes with `host`, however the test ends.
        let mut host = Host { engine: engine.clone(), name: name.clone(), port: 0, dir, key, restricted };
        run(
            &engine,
            &[
                "run",
                "--detach",
                "--privileged",
                "--name",
                &name,
                "--publish",
                "127.0.0.1::22",
                "--env",
                &env,
                "--env",
                &restricted_env,
                "--entrypoint",
                "sh",
                tag,
                "-c",
                &script,
            ],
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

    /// How many SSH sessions the host has started so far, from sshd's log (`-e` writes it to the
    /// container's output). Each command and each `dial-stdio` connection is one; on Windows, whose
    /// OpenSSH can't share a connection (`ControlMaster`), each is a sign-in as well.
    async fn sessions(&self) -> usize {
        let args = self.engine.argv(crate::engine::strings(&["logs", &self.name]));
        let out = crate::engine::cli::capture(&self.engine.exe, &args, ACTION_TIMEOUT).await.unwrap_or_else(|e| panic!("sshd's log: {e:?}"));
        [out.stdout, out.stderr].iter().map(|text| text.matches("Starting session:").count()).sum()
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
        forward_apps: Vec::new(),
        facts: None,
    };
    let started = Instant::now();
    let backend = commands::backend(&engine, &data).await.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(backend.remote().map(|r| r.id), Some(engine.id.clone()));
    backend.containers().await.unwrap_or_else(|e| panic!("the first list: {e:?}"));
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
    let list = backend.containers().await.unwrap_or_else(|e| panic!("the list after the run: {e:?}"));
    assert!(list.iter().any(|c| c.name == name), "{name} in {list:?}");

    // A minute on Containers: a list every 15 s and a stats sample every 3 s. Through the
    // endpoint's kept connections that's a session or two; as a command over SSH each, 24, and on
    // Windows each of those signs in. Each minute gives the containers its last sample read. The
    // lists are 15 s apart in a real minute, so here each one is fresh rather than shared.
    let minute = |b: Backend| async move {
        let mut sampled = Vec::new();
        for i in 0..20 {
            if i % 5 == 0 {
                let list = b.fresh_containers().await.unwrap_or_else(|e| panic!("a list: {e:?}"));
                assert!(list.iter().any(|c| c.state == crate::engine::model::ContainerState::Running), "the running container in {list:?}");
            }
            sampled = b.stats().await.unwrap_or_else(|e| panic!("a stats sample: {e:?}")).into_iter().map(|s| s.name).collect::<Vec<_>>();
        }
        sampled.sort();
        sampled
    };
    let before = host.sessions().await;
    let endpoint_read = minute(backend.clone()).await;
    let kept = host.sessions().await - before;
    let ssh_backend = crate::overview::by_ssh(&engine, &data).unwrap();
    let before = host.sessions().await;
    let commands_read = super::reads::by_commands(&engine.id, minute(ssh_backend.clone())).await;
    let each = host.sessions().await - before;
    eprintln!("SSH sessions for a minute's lists and stats: {kept} through the endpoint, {each} as commands over SSH");
    // The image's Podman makes containers without cgroups, so it reads no use for them; either way
    // its API reads what its command line does.
    assert_eq!(endpoint_read, commands_read, "the use read through the endpoint, and as commands");
    if each == 0 {
        eprintln!("sshd's log names no sessions, so they can't be counted here");
    } else {
        assert!(each >= 24, "{each} sessions for 24 commands");
        if kind == RemoteKind::Podman {
            assert!(kept <= 2, "{kept} sessions for a minute's lists and stats: reads aren't going over kept connections");
        }
    }

    // A minute on the Engines page, for an engine that isn't in use: six glances, through the
    // engine's API over connections of their own, read as the engine's command line reads them.
    let commands = super::reads::by_commands(&engine.id, ssh_backend.stats()).await.unwrap_or_else(|e| panic!("stats over SSH: {e:?}"));
    let memory = commands.iter().find(|s| s.name == name).map(|s| s.memory_used_bytes > 0);
    let glance = super::reads::glance_upstream(&engine, &data).unwrap().expect("an API to try");
    let before = host.sessions().await;
    for _ in 0..6 {
        let list = super::reads::glance_containers(&engine, &glance).await.unwrap_or_else(|e| panic!("a glance's list: {e:?}"));
        let running: Vec<&crate::engine::model::Container> = list.iter().filter(|c| c.state == crate::engine::model::ContainerState::Running).collect();
        assert!(running.iter().any(|c| c.name == name), "{name} running in {list:?}");
        let stats = super::reads::glance_stats(&engine, &glance, &running).await.unwrap_or_else(|e| panic!("a glance's stats: {e:?}"));
        let ours = stats.iter().find(|s| s.name == name).map(|s| s.memory_used_bytes > 0);
        assert_eq!(ours, memory, "{name}'s use as the command line reads it, {commands:?}, in {stats:?}");
    }
    let glanced = host.sessions().await - before;
    eprintln!("SSH sessions for a minute's glances at an engine not in use: {glanced}");
    assert!(glanced <= 1, "{glanced} sessions for six glances");
    glance.drain();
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

// ───────────── Ports forwarded to this computer ─────────────

/// docker.io/library/nginx:1.29-alpine, as Docker Hub served it; fully named, so Podman needs no
/// short-name lookup.
const NGINX: &str = "docker.io/library/nginx:1.29-alpine";

/// Reads one HTTP response from `stream`: the head, then the body its Content-Length gives.
async fn http_response(stream: &mut tokio::net::TcpStream, buf: &mut Vec<u8>) -> String {
    use tokio::io::AsyncReadExt;
    buf.clear();
    let mut chunk = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(20), stream.read(&mut chunk)).await.expect("an answer within 20 s").expect("reading the answer");
        assert!(n > 0, "the forward closed the connection: {}", String::from_utf8_lossy(buf));
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(buf).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)));
            if length.is_none_or(|length| body.len() >= length) {
                return text;
            }
        }
    }
}

/// `GET /` at `address`, over a connection of its own.
async fn fetch(address: std::net::SocketAddr) -> String {
    use tokio::io::AsyncWriteExt;
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap_or_else(|e| panic!("connecting to {address}: {e}"));
    stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await.unwrap();
    http_response(&mut stream, &mut Vec::new()).await
}

/// `count` requests, one after another on one connection, each timed to its whole answer.
async fn timed_requests(address: std::net::SocketAddr, count: usize) -> Vec<Duration> {
    use tokio::io::AsyncWriteExt;
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut buf = Vec::new();
    let mut times = Vec::with_capacity(count);
    for _ in 0..count {
        let started = Instant::now();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        let answer = http_response(&mut stream, &mut buf).await;
        times.push(started.elapsed());
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }
    times
}

/// Whether this computer can listen on `port` at 127.0.0.1: nothing holds it anymore.
fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
}

async fn settle(id: &str, settling: &mut tokio::sync::watch::Receiver<bool>) -> ports::Forward {
    let _ = tokio::time::timeout(ports::SETTLE, settling.wait_for(|done| *done)).await;
    ports::forwards().get(id).unwrap_or_else(|| panic!("forward {id} is gone"))
}

async fn until(what: &str, limit: Duration, check: impl Fn() -> bool) {
    let deadline = Instant::now() + limit;
    while !check() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// nginx in the remote engine, published on the host's loopback only, forwarded here: fetched from
/// this computer at both loopback addresses, timed against the SSH round trip, and gone once its
/// container stops. Then a host 50 ms away, switching engines, a port nothing listens on, and a key
/// the host won't forward ports for.
async fn ports_over_ssh(host_engine: Backend, kind: RemoteKind) {
    let host = Host::start(host_engine, kind).await;
    let data = host.dir.join("data");
    let checked = host.draft(kind).check().unwrap();
    let target = checked.target(ssh::client().unwrap(), &data);
    host.wait(&target, kind).await;
    let Ok(Probe::New(lines)) = ssh::probe(&target, &super::scratch_dir(&data)).await else { panic!("the host offers a key nothing trusts yet") };
    let fingerprint = lines.iter().find_map(|l| ssh::known_hosts_key(l)).unwrap().fingerprint;
    ssh::trust(&super::known_hosts(&data), &lines, &fingerprint).unwrap();

    let engine = RemoteEngine {
        id: super::new_id(&[]),
        name: format!("live-fwd-{}", kind.program()),
        kind,
        host: "127.0.0.1".into(),
        user: Some("root".into()),
        port: Some(host.port),
        identity: checked.identity.clone(),
        socket: None,
        terminal: None,
        added_ms: 0,
        forward_apps: Vec::new(),
        facts: None,
    };
    let backend = commands::backend(&engine, &data).await.unwrap_or_else(|e| panic!("{e:?}"));
    let place = backend.remote().expect("a remote engine");
    ports::forwards().set_engine(place.clone(), Vec::new());
    ports::forwards().set_lister(ports::lister_of(backend.clone()));
    let session = ports::session_of(&engine, place.clone(), &data).unwrap();
    assert_eq!(ports::forwards().check_config(&session).await, Ok(()), "an SSH config that opens forwards of its own would stop every forward");

    // The engine's events, as Quayside follows them: a container that stops takes its forwards.
    let stream_cancel = CancellationToken::new();
    let events = backend.clone();
    let stop = stream_cancel.clone();
    let follower = tokio::spawn(async move {
        let args = events.args_events();
        crate::streams::stream_lines(&events.exe, &args, stop, |signal| {
            if let crate::streams::Signal::Line { stderr: false, text } = signal
                && let Some(event) = events.parse_event(&text, 1)
            {
                crate::mcp::events::publish(&event);
            }
        })
        .await
    });

    let name = format!("quayside-live-web-{}", std::process::id());
    let _ = backend.remove(ObjectType::Container, &name, true).await;
    // The remote engine pulls nginx afresh each run: on a busy runner that alone can outlast a run's timeout.
    if let Err(e) = backend.run(crate::engine::strings(&["pull", NGINX]), Duration::from_secs(600)).await {
        panic!("pulling {NGINX} on the remote engine: {e:?}");
    }
    // The Podman image's containers.conf puts containers on the host's network, which drops --publish.
    run(&backend, &["run", "--detach", "--name", &name, "--network", "bridge", "--publish", "127.0.0.1::80", NGINX]).await;
    let web_spec = |list: &[crate::engine::model::Container]| {
        let web = list.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("{name} isn't listed"));
        let specs = ports::specs(web, Some(80));
        assert_eq!(specs.len(), 1, "{specs:?} from {:?}", web.ports);
        assert!(specs[0].remote.starts_with("127.0.0.1:"), "published on the host's loopback only: {specs:?}");
        specs[0].clone()
    };
    let spec = web_spec(&backend.containers().await.unwrap());

    // Forward it, and fetch it from here.
    let started = Instant::now();
    let (id, mut settling) = ports::forwards().start(&session, spec.clone(), false, Ok(())).unwrap();
    let forward = settle(&id, &mut settling).await;
    let took = started.elapsed();
    assert_eq!(forward.state, ports::ForwardState::Listening, "{forward:#?}");
    eprintln!("forwarded {} to localhost:{} ({:?}), ssh listening after {:?} ms", spec.remote, forward.local_port, forward.moved, forward.ready_ms);
    budget("forwarding a port on a host here", took, Duration::from_secs(2));
    let local = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, forward.local_port));
    let page = fetch(local).await;
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Welcome to nginx!"), "{page}");
    if forward.ipv6 {
        let page = fetch(std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, forward.local_port))).await;
        assert!(page.contains("Welcome to nginx!"), "[::1] answers too: {page}");
    }
    let held = crate::endpoints::owners::owners(&[forward.local_port]).await.unwrap();
    assert!(!held.is_empty(), "ssh holds the port");
    for owner in &held {
        let address = owner.address.trim_matches(['[', ']']);
        assert!(address == "127.0.0.1" || address == "::1", "a forward listens on loopback only, not {}", owner.address);
    }
    // What the connection through it found clears once a request gets through.
    until("the first connection got through", Duration::from_secs(10), || ports::forwards().get(&id).is_some_and(|f| f.problem.is_none())).await;

    // A request through the forward, against the SSH round trip it rides on.
    let (mut echo, _) = Echo::open(&target).await.unwrap();
    let echoes = echo.sample(21).await.unwrap();
    let requests = timed_requests(local, 21).await;
    let (echo_ms, request_us) = (heartbeat::median(&echoes).unwrap(), median_us(&requests));
    let echo_us = median_us(&echoes);
    eprintln!("through the forward: median request {request_us} µs, SSH echo {echo_us} µs ({echo_ms} ms), added {} µs", request_us.saturating_sub(echo_us));
    budget("added to a request through a forward", Duration::from_micros(request_us.saturating_sub(echo_us)), Duration::from_millis(1));

    // The container stops: its forward goes, and its ssh with it.
    backend.container_action(&name, ContainerAction::Kill).await.unwrap();
    until("the forward goes with its container", Duration::from_secs(60), || ports::forwards().get(&id).is_none()).await;
    until("its ssh lets the port go", Duration::from_secs(10), || port_free(forward.local_port)).await;

    // Started again, and the host 50 ms away: forwarding still listens within 2 s.
    backend.container_action(&name, ContainerAction::Start).await.unwrap();
    let spec = web_spec(&backend.containers().await.unwrap());
    let delayed = host.engine.run(crate::engine::strings(&["exec", &host.name, "sh", "-c", &netem("add", " netem delay 50ms")]), ACTION_TIMEOUT).await;
    match delayed {
        Ok(_) => {
            let (mut echo, _) = Echo::open(&target).await.unwrap();
            let rtt = heartbeat::median(&echo.sample(5).await.unwrap()).unwrap();
            let started = Instant::now();
            let (id, mut settling) = ports::forwards().start(&session, spec.clone(), false, Ok(())).unwrap();
            let forward = settle(&id, &mut settling).await;
            let took = started.elapsed();
            assert_eq!(forward.state, ports::ForwardState::Listening, "{forward:#?}");
            eprintln!("host {rtt} ms away: listening after {took:?}");
            budget("forwarding a port on a host 50 ms away", took, Duration::from_secs(2));
            let _ = host.engine.run(crate::engine::strings(&["exec", &host.name, "sh", "-c", &netem("del", "")]), ACTION_TIMEOUT).await;
            assert!(fetch(std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, forward.local_port))).await.contains("Welcome to nginx!"));
        }
        Err(e) => {
            eprintln!("tc couldn't delay the host here ({e}), so forwarding at 50 ms wasn't timed");
            let (_, mut settling) = ports::forwards().start(&session, spec.clone(), false, Ok(())).unwrap();
            assert_eq!(settle(&spec.id(), &mut settling).await.state, ports::ForwardState::Listening);
        }
    }

    // Another engine in use: every forward stops.
    let port = ports::forwards().get(&spec.id()).unwrap().local_port;
    ports::engine_changed(&engine.id);
    assert!(ports::forwards().overview().forwards.is_empty());
    until("switching engines lets the port go", Duration::from_secs(10), || port_free(port)).await;

    // A port on the host where nothing listens: it forwards, and says so.
    ports::forwards().set_engine(place.clone(), Vec::new());
    let nothing = ports::Spec {
        container_id: "0000000000aa".into(),
        container: "nothing".into(),
        app: None,
        service: None,
        container_port: 1,
        host_ip: Some("127.0.0.1".into()),
        // A port free here, for the forward's own; the host's side goes to its port 1.
        host_port: std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port(),
        remote: "127.0.0.1:1".into(),
    };
    let (id, mut settling) = ports::forwards().start(&session, nothing, false, Ok(())).unwrap();
    assert_eq!(settle(&id, &mut settling).await.state, ports::ForwardState::Listening);
    until("the knock finds nothing listening", Duration::from_secs(10), || {
        ports::forwards().get(&id).is_some_and(|f| f.problem.as_ref().is_some_and(|p| p.code == "nothingListens"))
    })
    .await;
    ports::forwards().stop(&id);

    // A key the host won't forward ports for: refused, with what to change.
    let restricted = RemoteEngine { identity: Identity::Key { path: host.restricted.display().to_string() }, ..engine.clone() };
    let session = ports::session_of(&restricted, place.clone(), &data).unwrap();
    let (id, mut settling) = ports::forwards().start(&session, spec.clone(), false, Ok(())).unwrap();
    let refused = settle(&id, &mut settling).await;
    assert_eq!(refused.state, ports::ForwardState::Failed, "{refused:#?}");
    let problem = refused.problem.expect("why");
    assert_eq!(problem.code, "refused");
    assert!(problem.message.contains("refused the forward"), "{}", problem.message);
    assert!(problem.fix.as_deref().is_some_and(|f| f.contains("AllowTcpForwarding yes") && f.contains("no-port-forwarding")));

    ports::engine_changed(&engine.id);
    stream_cancel.cancel();
    let _ = follower.await;
    let _ = backend.remove(ObjectType::Container, &name, true).await;
    forward::stop(&engine.id);
    super::unplace(&engine.id);
}

/// `tc qdisc <verb>` on the interface the host's default route uses: `eth0` on Docker's bridge,
/// another name where Podman's network names it after the runner's own.
fn netem(verb: &str, rest: &str) -> String {
    format!("tc qdisc {verb} dev \"$(ip -o route show default | awk '{{for (i = 1; i < NF; i++) if ($i == \"dev\") {{ print $(i + 1); exit }}}}')\" root{rest}")
}

fn median_us(samples: &[Duration]) -> u64 {
    let mut us: Vec<u64> = samples.iter().map(|d| d.as_micros() as u64).collect();
    us.sort_unstable();
    us.get(us.len() / 2).copied().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_forwards_a_remote_docker_engines_port() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        ports_over_ssh(engine, RemoteKind::Docker).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_forwards_a_remote_podman_engines_port() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        ports_over_ssh(engine, RemoteKind::Podman).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Podman to run an sshd container"]
async fn podman_forwards_a_remote_podman_engines_port() {
    if let Some(engine) = crate::live::backend(EngineKind::Podman).await {
        ports_over_ssh(engine, RemoteKind::Podman).await;
    }
}

// ───────────── Portability and Move across SSH (docs/specs/portability-remote.md) ─────────────

/// A host Quayside trusts and has tested: the engine as it's saved, with what the test read of its
/// host, and its backend through the endpoint.
async fn tested(host: &Host, kind: RemoteKind, data: &Path) -> (RemoteEngine, Backend) {
    let checked = host.draft(kind).check().unwrap();
    let target = checked.target(ssh::client().unwrap(), data);
    host.wait(&target, kind).await;
    let Ok(Probe::New(lines)) = ssh::probe(&target, &super::scratch_dir(data)).await else { panic!("the host offers a new key") };
    let key = lines.first().and_then(|l| ssh::known_hosts_key(l)).expect("its key");
    ssh::trust(&super::known_hosts(data), &lines, &key.fingerprint).unwrap();
    let started = Instant::now();
    let report = check::run(&checked, data, &CancellationToken::new(), &mut |_| {}).await;
    assert!(matches!(report.verdict.as_ref().map(|v| v.status), Some(StepStatus::Pass | StepStatus::Warn)), "{report:#?}");
    let facts = report.facts.clone().unwrap_or_else(|| panic!("the version step reads the host's info: {report:#?}"));
    eprintln!("{} host read in {:?}: {} ({:?})", kind.program(), started.elapsed(), facts.summary(), facts);
    assert_eq!(facts.os, "linux");
    assert_eq!(facts.arch, crate::portability::oci_arch(std::env::consts::ARCH), "the host runs on this computer's processor");
    assert!(facts.limits.is_some() && facts.cgroup.is_some(), "{facts:?}");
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
        forward_apps: Vec::new(),
        facts: Some(facts),
    };
    let backend = commands::backend(&engine, data).await.unwrap_or_else(|e| panic!("{e:?}"));
    (engine, backend)
}

/// The facts hold on a remote engine's column: every case goes as the column says, from what the
/// connection test read of its host.
async fn remote_portability_holds(host_engine: Backend, kind: RemoteKind) {
    let host = Host::with_own_namespaces(host_engine, kind).await;
    let data = host.dir.join("data");
    let (engine, backend) = tested(&host, kind, &data).await;
    let target = crate::portability::RemoteTarget::of(&engine);
    let ctx = crate::portability::Context { remotes: vec![target.clone()], ..crate::portability::Context::here() };
    // A check with the remote column asks the remote engine nothing: it reads the saved facts.
    let column = crate::portability::Column::Remote(&target);
    let name = format!("{} on its remote host", kind.program());
    crate::portability::live::facts_hold(&backend, &name, &ctx, |key| ctx.cell(crate::portability::facts::fact(key), column)).await;
    forward::stop(&engine.id);
    super::unplace(&engine.id);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_hosts_remote_portability_for_docker() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        remote_portability_holds(engine, RemoteKind::Docker).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_hosts_remote_portability_for_podman() {
    if let Some(engine) = crate::live::backend(EngineKind::Docker).await {
        remote_portability_holds(engine, RemoteKind::Podman).await;
    }
}

/// What's in the volume, read by a container that mounts it.
async fn contents(b: &Backend, volume: &str) -> String {
    let mount = format!("{volume}:/data:ro");
    run(b, &["run", "--rm", "--volume", &mount, ALPINE, "sh", "-c", "cat /data/greeting /data/nested/file"]).await
}

/// Move takes a container and its named volume to a remote engine over SSH, and back, with the
/// volume's files as they were.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Docker Engine to run an sshd container"]
async fn docker_moves_a_container_to_a_remote_engine_and_back() {
    let Some(here) = crate::live::backend(EngineKind::Docker).await else { return };
    let host = Host::start(here.clone(), RemoteKind::Docker).await;
    let data = host.dir.join("data");
    let (engine, remote) = tested(&host, RemoteKind::Docker, &data).await;
    crate::live::ensure_image(&here, ALPINE).await;

    let name = format!("quayside-live-move-{}", std::process::id());
    let volume = format!("{name}-data");
    let clean = |b: Backend| {
        let (name, volume) = (name.clone(), volume.clone());
        async move {
            let _ = b.remove(ObjectType::Container, &name, true).await;
            let _ = b.remove(ObjectType::Volume, &volume, true).await;
        }
    };
    clean(here.clone()).await;
    here.create_volume(&volume).await.unwrap();
    let mount = format!("{volume}:/data");
    run(
        &here,
        &[
            "run",
            "--rm",
            "--volume",
            &mount,
            ALPINE,
            "sh",
            "-c",
            "echo 'over SSH and back' > /data/greeting && mkdir /data/nested && echo kept > /data/nested/file",
        ],
    )
    .await;
    let spec = RunSpec {
        image: ALPINE.into(),
        name: Some(name.clone()),
        args: Some(vec!["sleep".into(), "600".into()]),
        volumes: vec![VolumeSpec { source: volume.clone(), target: "/data".into(), read_only: false }],
        ..Default::default()
    };
    here.run_container(&spec).await.unwrap();
    let expected = contents(&here, &volume).await;

    let request = crate::migrate::MoveRequest {
        source: EngineKind::Docker,
        target: EngineKind::Docker,
        source_remote: None,
        target_remote: Some(engine.id.clone()),
        apps: Vec::new(),
        containers: vec![name.clone()],
        volumes: Vec::new(),
        images: Vec::new(),
    };
    let cancel = CancellationToken::new();
    let check = |progress: &crate::migrate::MoveProgress, way: &str| {
        for item in &progress.items {
            eprintln!("  {way}: {:?} {} {:?} {}", item.kind, item.name, item.status, item.detail.as_deref().unwrap_or_default());
        }
        assert!(progress.items.iter().any(|i| i.name == volume), "{way}: the volume came along");
        assert!(progress.items.iter().all(|i| i.status == crate::migrate::ItemStatus::Done), "{way}: {progress:#?}");
    };
    let started = Instant::now();
    let there = crate::migrate::run_between(&here, &remote, &request, &cancel, &|_| {}).await.unwrap_or_else(|e| panic!("to the remote engine: {e:?}"));
    eprintln!("moved to the remote engine in {:?}", started.elapsed());
    check(&there, "there");
    assert!(remote.containers().await.unwrap().iter().any(|c| c.name == name), "the container is on the remote engine");
    assert_eq!(contents(&remote, &volume).await, expected, "the volume's files crossed SSH as they were");

    // Gone from here, so coming back makes them again rather than skipping them.
    clean(here.clone()).await;
    let back = crate::migrate::MoveRequest { source_remote: Some(engine.id.clone()), target_remote: None, ..request };
    let started = Instant::now();
    let returned = crate::migrate::run_between(&remote, &here, &back, &cancel, &|_| {}).await.unwrap_or_else(|e| panic!("back from the remote engine: {e:?}"));
    eprintln!("moved back in {:?}", started.elapsed());
    check(&returned, "back");
    assert!(here.containers().await.unwrap().iter().any(|c| c.name == name), "the container is back on this computer");
    assert_eq!(contents(&here, &volume).await, expected, "and its volume with it");

    clean(here.clone()).await;
    clean(remote.clone()).await;
    forward::stop(&engine.id);
    super::unplace(&engine.id);
}
