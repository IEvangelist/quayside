//! Live checks for proxies and certificates inside engines and containers
//! (docs/specs/w1-proxy-engines.md), generated per engine like the rest of the live suite:
//!
//! ```text
//! cargo test --lib -- --ignored engine::proxy::live --test-threads=1
//! ```
//!
//! The test proxy runs in the engine, never on this computer: a CONNECT proxy in a container that
//! prints each request it tunnels.

use std::time::{Duration, Instant};

use reqwest::Url;

use super::{
    LOOPBACK, Proxies,
    containers::{self, Additions},
    engines::{self, ApplyState, Wanted},
};
use crate::{
    engine::{ACTION_TIMEOUT, Backend, EnvVar, ObjectType, PortSpec, RunSpec, VolumeSpec, model::EngineKind},
    http::{
        Config, certs,
        settings::{Locks, Mode, NetworkSettings},
    },
    live::{ALPINE, args, ensure_image, run, temp_dir},
};

/// python:3.13-alpine, pinned: the test proxy, and the client that goes through it.
const PYTHON: &str = "docker.io/library/python@sha256:2dafa4c95926379dcc636436837cce19e084c7c42cf65f141e011529febca06e";
/// buildpack-deps:noble-curl, pinned: Ubuntu 24.04 with `update-ca-certificates`, as Docker Engine's distro has it.
const UBUNTU: &str = "docker.io/library/buildpack-deps@sha256:02a8f5c7f6c0ffcc3241a0eb1680adead4a96b9ddec0917a1b0ec0642333f8c7";
/// fedora:43, pinned: `update-ca-trust`, as Podman machines and Fedora distros have it.
const FEDORA: &str = "docker.io/library/fedora@sha256:f01112b9a1f1d0504ad962d9adfa401425033f8ab067e0a821904ebdde5b8ca5";

const PROXY_PY: &str = r#"import socket, sys, threading

def pipe(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    finally:
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

def handle(client):
    try:
        head = b""
        while b"\r\n\r\n" not in head:
            data = client.recv(4096)
            if not data:
                return
            head += data
        line = head.split(b"\r\n")[0].decode("latin-1")
        print(line, flush=True)
        method, target, _ = line.split(" ", 2)
        if method != "CONNECT":
            client.sendall(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n")
            return
        host, port = target.rsplit(":", 1)
        upstream = socket.create_connection((host, int(port)), timeout=30)
        client.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
        threading.Thread(target=pipe, args=(upstream, client), daemon=True).start()
        pipe(client, upstream)
    except Exception as e:
        print("error", e, flush=True)

server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("0.0.0.0", 3128))
server.listen(64)
print("listening", flush=True)
while True:
    conn, _ = server.accept()
    threading.Thread(target=handle, args=(conn,), daemon=True).start()
"#;

const CLIENT_PY: &str = r#"import sys, urllib.error, urllib.request
try:
    print("status", urllib.request.urlopen(sys.argv[1], timeout=60).status)
except urllib.error.HTTPError as e:
    print("status", e.code)
"#;

/// Stands in for systemd in a container: records what it's asked and gives dockerd a process id.
const SYSTEMCTL: &str = "#!/bin/sh\necho \"$*\" >> /tmp/systemctl.log\ncase \"$*\" in *\"show -p MainPID --value docker\"*) echo 4242 ;; esac\nexit 0\n";

crate::live::on_every_engine!(
    each_engine_says_what_it_pulls_through,
    new_containers_get_the_proxy_and_the_bundle,
    a_container_reaches_https_through_the_proxy,
    apply_scripts_write_read_and_remove,
    pulls_go_through_the_proxy_apply_writes,
);

/// Each engine's row, read from the engine the way Settings reads it: WSL Containers is Not
/// supported, a Docker Engine Quayside doesn't run says where to change it, and Podman on Linux
/// compares its own file. A second read within the minute is the kept one.
async fn each_engine_says_what_it_pulls_through(b: Backend) {
    let started = Instant::now();
    let row = engines::status(&b, true).await;
    let read = started.elapsed();
    eprintln!("{}: {:?}. {} (read in {read:?})", row.name, row.state, row.summary);
    assert_ne!(row.state, ApplyState::Failed, "{}", row.summary);
    match b.kind {
        EngineKind::Wslc => assert_eq!(row.state, ApplyState::Unsupported),
        EngineKind::Docker if !b.in_wsl() => assert!(row.state == ApplyState::ReadOnly && row.elsewhere.is_some(), "{row:?}"),
        EngineKind::Podman if crate::engine::podman::NATIVE => assert!(matches!(row.state, ApplyState::Applied | ApplyState::NotApplied), "{row:?}"),
        _ => {}
    }
    let started = Instant::now();
    assert_eq!(engines::status(&b, false).await, row);
    let kept = started.elapsed();
    eprintln!("read again within the minute in {kept:?}");
    assert!(kept < Duration::from_millis(50), "{kept:?}");
}

fn url(text: &str) -> Option<Url> {
    Some(Url::parse(text).unwrap())
}

async fn clear(b: &Backend, names: &[&str]) {
    for name in names {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
}

/// Waits until a container's log has `text`.
async fn wait_for_log(b: &Backend, name: &str, text: &str, limit: Duration) -> String {
    let started = Instant::now();
    loop {
        let logs = b.run(args(&["logs", name]), ACTION_TIMEOUT).await.unwrap_or_default();
        if logs.contains(text) {
            return logs;
        }
        assert!(started.elapsed() < limit, "{name}'s log never said {text:?} in {limit:?}:\n{logs}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn mounted(dir: &std::path::Path) -> VolumeSpec {
    VolumeSpec { source: dir.display().to_string(), target: "/in".into(), read_only: true }
}

/// A container gets the proxy and the bundle, read-only, keeps the variables it sets, and sees the
/// bundle change after it started.
async fn new_containers_get_the_proxy_and_the_bundle(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let name: &str = &crate::live::name();
    clear(&b, &[name]).await;
    let dir = temp_dir("container-certificates");
    let (root, ..) = certs::tests::root_and_leaf("Quayside Live Root", "registry.test");
    let pem = certs::pem(root.der());
    let bundle = dir.join(containers::BUNDLE_NAME);
    crate::persist::write_atomic(&bundle, format!("# this computer's roots\n{pem}").as_bytes()).unwrap();
    let proxies =
        Proxies { http: url("http://proxy.quayside.test:3128"), https: url("http://proxy.quayside.test:3128"), no_proxy: format!("{LOOPBACK},.contoso.com") };
    let additions = Additions { proxy: containers::variables_for(&proxies), certificates: Some(dir.clone()) };
    let mut spec = RunSpec {
        name: Some(name.into()),
        image: ALPINE.into(),
        command: Some("sleep 600".into()),
        env: vec![EnvVar { key: "https_proxy".into(), value: "http://mine.quayside.test:1".into() }],
        ..Default::default()
    };
    containers::add_to_spec_with(&mut spec, &additions, true, containers::host_name(b.kind, b.in_wsl()), &[]);
    b.run_container(&spec).await.unwrap();

    let env = run(&b, &["exec", name, "env"]).await;
    let has = |line: &str| env.lines().any(|l| l.trim() == line);
    assert!(has("HTTP_PROXY=http://proxy.quayside.test:3128") && has("http_proxy=http://proxy.quayside.test:3128"), "{env}");
    assert!(has("https_proxy=http://mine.quayside.test:1") && !env.contains("HTTPS_PROXY="), "what the container sets wins, in both cases:\n{env}");
    assert!(has("NO_PROXY=localhost,127.0.0.1,::1,.contoso.com,host.docker.internal,host.containers.internal,host.wslc.internal"), "{env}");
    for var in containers::CERT_VARS {
        assert!(has(&format!("{var}={}", containers::BUNDLE_PATH)), "{var}:\n{env}");
    }
    assert!(run(&b, &["exec", name, "cat", containers::BUNDLE_PATH]).await.contains(pem.trim()));
    let write = b.run(args(&["exec", name, "sh", "-c", "echo x > /etc/ssl/quayside/x"]), ACTION_TIMEOUT).await;
    assert!(write.is_err(), "the bundle's folder is read-only in the container");

    // Quayside rewrites the bundle the way it does when a certificate is removed; the container
    // made earlier sees the new one.
    crate::persist::write_atomic(&bundle, b"# certificate removed\n").unwrap();
    let started = Instant::now();
    loop {
        let now = run(&b, &["exec", name, "cat", containers::BUNDLE_PATH]).await;
        if now.contains("# certificate removed") {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "the running container still sees the old bundle:\n{now}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    clear(&b, &[name]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A container given the proxy by `add_to_spec_with` reaches an HTTPS registry through it: the
/// proxy, in the same engine, logs the tunnel.
async fn a_container_reaches_https_through_the_proxy(b: Backend) {
    ensure_image(&b, PYTHON).await;
    // The client reaches the proxy by name, and a host name takes 63 characters at most: the test's
    // own name is longer, so the proxy has a short one of its own.
    let proxy: &str = &format!("quayside-live-https-proxy-{:?}", b.kind).to_lowercase();
    crate::live::claim(&b, crate::live::Made::Container(proxy.into())).await;
    let (net, client): (&str, &str) = (&crate::live::named("net"), &crate::live::named("client"));
    clear(&b, &[client, proxy]).await;
    let _ = b.remove(ObjectType::Network, net, true).await;
    let dir = temp_dir("https-proxy");
    std::fs::write(dir.join("proxy.py"), PROXY_PY).unwrap();
    std::fs::write(dir.join("client.py"), CLIENT_PY).unwrap();
    run(&b, &["network", "create", net]).await;
    b.run_container(&RunSpec {
        name: Some(proxy.into()),
        image: PYTHON.into(),
        command: Some("python -u /in/proxy.py".into()),
        network: Some(net.into()),
        volumes: vec![mounted(&dir)],
        ..Default::default()
    })
    .await
    .unwrap();
    wait_for_log(&b, proxy, "listening", Duration::from_secs(60)).await;

    let address = format!("http://{proxy}:3128");
    let additions =
        Additions { proxy: containers::variables_for(&Proxies { http: url(&address), https: url(&address), no_proxy: LOOPBACK.into() }), certificates: None };
    let mut spec = RunSpec {
        name: Some(client.into()),
        image: PYTHON.into(),
        command: Some("sleep 600".into()),
        network: Some(net.into()),
        volumes: vec![mounted(&dir)],
        ..Default::default()
    };
    containers::add_to_spec_with(&mut spec, &additions, true, containers::host_name(b.kind, b.in_wsl()), &[]);
    b.run_container(&spec).await.unwrap();

    let answer = run(&b, &["exec", client, "python", "/in/client.py", "https://registry-1.docker.io/v2/"]).await;
    let logs = wait_for_log(&b, proxy, "CONNECT registry-1.docker.io:443", Duration::from_secs(10)).await;
    clear(&b, &[client, proxy]).await;
    let _ = b.remove(ObjectType::Network, net, true).await;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(answer.contains("status 401") || answer.contains("status 200"), "the registry answered through the proxy: {answer}\n{logs}");
}

/// What Apply sends to Docker Engine's distro and to a Podman machine, as it would arrive, with the
/// proxy's sign-in and one added certificate.
fn wanted() -> (Wanted, String) {
    let settings = NetworkSettings { mode: Mode::Manual, http_proxy: "proxy.contoso.com:8080".into(), username: "build".into(), ..Default::default() };
    let config = Config::new(settings, Some("p@ss w0rd".into()), Locks::default(), Vec::new(), None, &|_| None);
    let (root, ..) = certs::tests::root_and_leaf("Quayside Live Root", "registry.test");
    let cert = certs::Cert { der: root.der().to_vec(), info: certs::read(root.der()).unwrap() };
    let fingerprint = cert.info.fingerprint.clone();
    (Wanted::from_config(&config, &[cert]), fingerprint)
}

/// Runs a shell command in the container as root.
async fn sh(b: &Backend, name: &str, script: &str) -> String {
    run(b, &["exec", name, "sh", "-c", script]).await
}

/// A distro family's trust store: where Quayside's certificates go, and the bundle its tool builds.
struct TrustStore {
    image: &'static str,
    distro: &'static str,
    /// Lists the certificates Quayside added.
    list: &'static str,
    bundle: &'static str,
}

/// Ubuntu, where Quayside installs Docker Engine, then Fedora.
const TRUST_STORES: [TrustStore; 2] = [
    TrustStore {
        image: UBUNTU,
        distro: "Ubuntu-24.04",
        list: "ls /usr/local/share/ca-certificates/quayside 2>/dev/null || true",
        bundle: "/etc/ssl/certs/ca-certificates.crt",
    },
    TrustStore { image: FEDORA, distro: "Fedora", list: "ls /etc/pki/ca-trust/source/anchors", bundle: "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem" },
];

/// A container from `image` with the scripts at /in and a stand-in systemctl, to run them as root.
async fn script_box(b: &Backend, image: &str, dir: &std::path::Path) -> String {
    let name = crate::live::name();
    clear(b, &[&name]).await;
    ensure_image(b, image).await;
    b.run_container(&RunSpec {
        name: Some(name.clone()),
        image: image.into(),
        command: Some("sleep 600".into()),
        volumes: vec![mounted(dir)],
        ..Default::default()
    })
    .await
    .unwrap();
    sh(b, &name, "cp /in/systemctl /usr/local/bin/systemctl && chmod 755 /usr/local/bin/systemctl && mkdir -p /run/systemd/system").await;
    name
}

/// The scripts Apply runs as root in Docker Engine's distro and a Podman machine, run as root in
/// Ubuntu and Fedora containers with a stand-in systemctl: what they write, what reading it back
/// says, and that applying nothing takes it all out.
async fn apply_scripts_write_read_and_remove(b: Backend) {
    let (wanted, fingerprint) = wanted();
    let docker = engines::docker_files(&wanted);
    let empty = engines::docker_files(&Wanted::default());
    let podman = engines::podman_machine_files(&wanted);
    let dir = temp_dir("apply-scripts");
    for (file, bytes) in [
        ("docker.tar", docker.archive().unwrap()),
        ("empty.tar", empty.archive().unwrap()),
        ("podman.tar", podman.archive().unwrap()),
        ("docker-apply.sh", engines::DOCKER_APPLY.as_bytes().to_vec()),
        ("docker-read.sh", engines::DOCKER_READ.as_bytes().to_vec()),
        ("docker-restart.sh", engines::DOCKER_RESTART.as_bytes().to_vec()),
        ("podman-apply.sh", engines::PODMAN_APPLY.as_bytes().to_vec()),
        ("podman-read.sh", engines::PODMAN_READ.as_bytes().to_vec()),
        ("systemctl", SYSTEMCTL.as_bytes().to_vec()),
    ] {
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    let first_line = wanted.certs[0].pem.lines().nth(1).unwrap().to_string();

    // Docker Engine: applied without restarting, then restarted, then everything taken out again.
    for store in &TRUST_STORES {
        let name: &str = &script_box(&b, store.image, &dir).await;
        let which = store.distro;
        let row = |facts: &str| engines::docker_in_wsl_state(which, &engines::parse_docker_facts(facts), &wanted, &docker);
        sh(&b, name, &format!("sh /in/docker-apply.sh keep {} < /in/docker.tar", docker.digest())).await;
        assert_eq!(sh(&b, name, "stat -c '%a %U' /etc/quayside/proxy.env").await.trim(), "600 root", "{which}: only root reads the sign-in");
        assert!(sh(&b, name, "cat /etc/quayside/proxy.env").await.contains("HTTPS_PROXY=http://build:p%40ss%20w0rd@proxy.contoso.com:8080"), "{which}");
        assert!(sh(&b, name, &format!("cat {}", engines::DOCKER_DROP_IN)).await.contains("EnvironmentFile=-/etc/quayside/proxy.env"), "{which}");
        assert!(sh(&b, name, store.list).await.contains(&fingerprint), "{which}: the certificate is added");
        assert!(sh(&b, name, &format!("cat {}", store.bundle)).await.contains(&first_line), "{which}: the trust store took the certificate in");
        let log = sh(&b, name, "cat /tmp/systemctl.log").await;
        assert!(log.contains("daemon-reload") && !log.contains("restart docker"), "{which}: {log}");
        let waiting = row(&sh(&b, name, "sh /in/docker-read.sh").await);
        assert_eq!((waiting.state, waiting.certificates), (ApplyState::NeedsRestart, Some(1)), "{which}: {}", waiting.summary);
        sh(&b, name, &format!("sh /in/docker-restart.sh {}", docker.digest())).await;
        assert!(sh(&b, name, "cat /tmp/systemctl.log").await.contains("restart docker"), "{which}");
        assert_eq!(row(&sh(&b, name, "sh /in/docker-read.sh").await).state, ApplyState::Applied, "{which}");

        sh(&b, name, &format!("sh /in/docker-apply.sh restart {} < /in/empty.tar", empty.digest())).await;
        let files = sh(&b, name, &format!("test ! -e /etc/quayside/proxy.env && test ! -e {} && echo gone || true", engines::DOCKER_DROP_IN)).await;
        assert_eq!(files.trim(), "gone", "{which}: the proxy files are gone");
        assert!(!sh(&b, name, store.list).await.contains(&fingerprint), "{which}: the certificate is gone");
        assert!(!sh(&b, name, &format!("cat {}", store.bundle)).await.contains(&first_line), "{which}: the trust store let it go");
        let cleared = engines::parse_docker_facts(&sh(&b, name, "sh /in/docker-read.sh").await);
        assert_eq!((cleared.certs, cleared.stamp.digest.as_deref()), (0, Some(empty.digest().as_str())), "{which}");
        clear(&b, &[name]).await;
    }

    // A Podman machine: its conf, readable by root and its user's group, and the trust store.
    let name: &str = &script_box(&b, FEDORA, &dir).await;
    sh(&b, name, &format!("sh /in/podman-apply.sh {} < /in/podman.tar", podman.digest())).await;
    assert_eq!(sh(&b, name, &format!("stat -c '%a %g' {}", engines::PODMAN_CONF)).await.trim(), "640 0");
    let conf = sh(&b, name, &format!("cat {}", engines::PODMAN_CONF)).await;
    assert!(conf.contains("\"HTTPS_PROXY=http://build:p%40ss%20w0rd@proxy.contoso.com:8080\"") && conf.contains("{append = true}"), "{conf}");
    let facts = engines::parse_docker_facts(&sh(&b, name, "sh /in/podman-read.sh").await);
    let machine = engines::podman_machine_state("live", &facts.stamp, facts.certs, &wanted, &podman);
    assert_eq!((machine.state, machine.certificates), (ApplyState::Applied, Some(1)), "{}", machine.summary);
    clear(&b, &[name]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Podman on Linux pulls through the proxy Apply writes into its `containers.conf.d`. The proxy
/// runs in Podman, published on 127.0.0.1, and logs the registry's tunnel.
async fn pulls_go_through_the_proxy_apply_writes(b: Backend) {
    if b.kind != EngineKind::Podman || !crate::engine::podman::NATIVE {
        eprintln!("skipped: Apply writes a pull proxy here only for Podman on Linux; this is {}", b.kind.display_name());
        return;
    }
    ensure_image(&b, PYTHON).await;
    let (proxy, port, image): (&str, u16, &str) = (&crate::live::name(), 23328, "docker.io/library/hello-world:latest");
    // Removed to watch it pull through the proxy; one this engine had before is left pulled.
    let had_image = b.inspect(ObjectType::Image, image).await.is_ok();
    clear(&b, &[proxy]).await;
    let dir = temp_dir("pull-proxy");
    std::fs::write(dir.join("proxy.py"), PROXY_PY).unwrap();
    b.run_container(&RunSpec {
        name: Some(proxy.into()),
        image: PYTHON.into(),
        command: Some("python -u /in/proxy.py".into()),
        ports: vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(port), container_port: 3128, protocol: "tcp".into() }],
        volumes: vec![mounted(&dir)],
        ..Default::default()
    })
    .await
    .unwrap();
    wait_for_log(&b, proxy, "listening", Duration::from_secs(60)).await;

    let path = engines::native_conf_path().expect("a home folder");
    let before = std::fs::read_to_string(&path).ok();
    let config = Config::new(
        NetworkSettings { mode: Mode::Manual, http_proxy: format!("127.0.0.1:{port}"), ..Default::default() },
        None,
        Locks::default(),
        Vec::new(),
        None,
        &|_| None,
    );
    let wanted = Wanted::from_config(&config, &[]);
    engines::apply_native(&wanted).await.unwrap();
    let state = engines::podman_native_state(&path, std::fs::read_to_string(&path).ok().as_deref(), &wanted).state;
    let _ = b.remove(ObjectType::Image, image, true).await;
    let pulled = b.run(args(&["pull", image]), Duration::from_secs(300)).await;
    let logs = b.run(args(&["logs", proxy]), ACTION_TIMEOUT).await.unwrap_or_default();

    match before {
        Some(text) => std::fs::write(&path, text).unwrap(),
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    if !had_image {
        let _ = b.remove(ObjectType::Image, image, true).await;
    }
    clear(&b, &[proxy]).await;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(state, ApplyState::Applied);
    pulled.unwrap();
    assert!(logs.contains("CONNECT registry-1.docker.io:443"), "the pull went through the proxy:\n{logs}");
}
