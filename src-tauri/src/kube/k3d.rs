//! Quayside's cluster on Docker Engine or Podman: k3s in containers, made and run by a pinned k3d
//! (`dockertools`). It's the way to have Quayside's cluster on macOS and Linux, and on Windows for
//! anyone who'd rather not have a WSL distro for it. WSL Containers and Apple's containers can't
//! run the privileged containers k3s needs, and say so.
//!
//! k3d is given its settings as a config file rather than flags, so the cluster's join token never
//! sits on a command line Diagnostics records. Every port it publishes binds 127.0.0.1. The data of
//! each node lives in named volumes of Quayside's, so an upgrade can make the containers again on a
//! newer k3s and keep what the cluster stores.

use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use super::versions::{self, Release};
use crate::{
    dockertools::{self, Tool},
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::{ContainerState, EngineKind, Support},
        strings,
    },
};

/// The k3d cluster's name: its containers are `k3d-quayside-server-0` and so on.
pub const NAME: &str = "quayside";

/// The name Quayside's k3d cluster goes by: `quayside`, or the throwaway one a live test uses.
pub fn name() -> String {
    test_name().unwrap_or_else(|| NAME.to_string())
}

#[cfg(test)]
static TEST_NAME: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(test)]
fn test_name() -> Option<String> {
    TEST_NAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(not(test))]
fn test_name() -> Option<String> {
    None
}

/// Has the cluster code use `name` rather than `quayside`, so a live test never touches a real one.
#[cfg(test)]
pub fn use_name(name: Option<&str>) {
    *TEST_NAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = name.map(str::to_string);
}
pub const MAX_AGENTS: u8 = 2;
/// The most load balancer ports a cluster publishes.
pub const MAX_PORTS: usize = 8;
const CREATE_TIMEOUT: Duration = Duration::from_secs(600);
/// k3d's own helper images, pinned to the digests of the release Quayside runs.
pub(crate) const LOADBALANCER_IMAGE: &str = "ghcr.io/k3d-io/k3d-proxy:5.9.0@sha256:7be40abfeb6ac9a81d0d4157a7cbf3aacc68a64a1780ca2efb160f1aea915177";
pub(crate) const TOOLS_IMAGE: &str = "ghcr.io/k3d-io/k3d-tools:5.9.0@sha256:c57abce697e66feeb826922718738fe186b47779312d49d4e51e6fb9b8a6f34d";

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// A port the cluster's load balancer publishes: `127.0.0.1:<host>` on this computer reaches
/// `<cluster>` on the nodes, where Services of type LoadBalancer listen.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortMap {
    pub host: u16,
    pub cluster: u16,
}

/// Whether an engine can run Quayside's cluster in containers, and why not when it can't.
pub fn support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Podman => Support::Available,
        EngineKind::Wslc => Support::Unsupported {
            reason: "WSL Containers can't run the privileged containers k3s needs. Quayside's cluster can run in a WSL distro of its own instead, or in containers on Docker Engine or Podman.".into(),
        },
        EngineKind::Apple => {
            Support::Unsupported { reason: "Apple's containers can't run the privileged containers k3s needs. Choose Docker Engine or Podman to run Quayside's cluster.".into() }
        }
        EngineKind::WindowsContainers => Support::Unsupported {
            reason: "k3s runs in Linux containers, which Windows containers can't run. Choose Docker Engine or Podman to run Quayside's cluster, or its own WSL distro.".into(),
        },
    }
}

// ───────────── Reaching the engine ─────────────

/// How Quayside runs k3d against one engine's daemon.
#[derive(Clone, Debug, PartialEq)]
pub struct Runner {
    /// k3d itself, or `wsl.exe` for Docker Engine in a WSL distro.
    pub exe: PathBuf,
    /// Before k3d's own arguments: `-d <distro> --exec env … <k3d>` for a distro.
    pub prefix: Vec<String>,
    /// `DOCKER_HOST` and the rest, for a k3d on this computer.
    pub env: Vec<(String, String)>,
    pub engine: EngineKind,
    /// Podman without root: k3s's kubelet has to know it's in a user namespace.
    pub rootless: bool,
}

/// The pinned helper images, as k3d reads them from its environment.
fn image_env() -> Vec<(String, String)> {
    vec![("K3D_IMAGE_LOADBALANCER".into(), LOADBALANCER_IMAGE.into()), ("K3D_IMAGE_TOOLS".into(), TOOLS_IMAGE.into())]
}

/// `unix:///…` for a socket path, `npipe:////./pipe/…` for a Windows pipe: the form k3d, a Go
/// program, reads.
pub fn host_for_socket(path: &str) -> String {
    crate::dockerapi::address::host_for_path(path)
}

/// The Docker daemon a Docker Engine backend talks to: its `--host`, its `--context`'s endpoint,
/// or the CLI's current one.
async fn docker_host(backend: &Backend) -> EngineResult<String> {
    if let Some(at) = backend.prefix.iter().position(|a| a == "--host" || a == "-H")
        && let Some(host) = backend.prefix.get(at + 1)
    {
        return Ok(host.clone());
    }
    let mut args = strings(&["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]);
    if let Some(at) = backend.prefix.iter().position(|a| a == "--context")
        && let Some(name) = backend.prefix.get(at + 1)
    {
        args.push(name.clone());
    } else if let Ok(host) = std::env::var("DOCKER_HOST")
        && !host.trim().is_empty()
    {
        return Ok(host.trim().to_string());
    }
    let host = cli::run(&backend.exe, &args, QUERY_TIMEOUT).await?.trim().to_string();
    if host.is_empty() || host == "<no value>" {
        return Err(EngineError::Unsupported("Docker's CLI didn't say where its engine is, so k3d can't reach it.".into()));
    }
    Ok(host)
}

/// Podman's API socket and whether it runs rootless, from `podman info --format json`.
pub fn podman_api(info: &Value) -> Option<(String, bool)> {
    let path = info.pointer("/host/remoteSocket/path").and_then(Value::as_str)?;
    let socket = crate::dockerapi::upstream::podman_socket(path)?;
    let rootless = info.pointer("/host/security/rootless").and_then(Value::as_bool).unwrap_or(false);
    Some((host_for_socket(&socket), rootless))
}

/// The distro a WSL Docker Engine backend runs in: `-d <distro> --exec docker`.
fn wsl_distro(backend: &Backend) -> Option<&str> {
    let is_wsl = backend.exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("wsl"));
    match backend.prefix.as_slice() {
        [d, distro, ..] if is_wsl && d == "-d" => Some(distro),
        _ => None,
    }
}

/// k3d, ready to run against `backend`'s daemon, downloading the pinned k3d first when it's
/// missing.
pub async fn runner(backend: &Backend, data_dir: &Path, token: &CancellationToken, log: Log<'_>) -> EngineResult<Runner> {
    if let Support::Unsupported { reason } = support(backend.kind) {
        return Err(EngineError::Unsupported(reason));
    }
    if let Some(distro) = wsl_distro(backend) {
        let k3d = dockertools::ensure_kube_tool(data_dir, Tool::K3d, true, token, log).await?;
        // It runs inside the distro, where Quayside's own check of what it runs can't see it.
        crate::programs::check(&k3d).await?;
        let inside = cli::run(&backend.exe, &strings(&["-d", distro, "--exec", "wslpath", "-u", &k3d.display().to_string()]), QUERY_TIMEOUT).await?;
        let mut prefix = strings(&["-d", distro, "--exec", "env"]);
        prefix.extend(image_env().into_iter().map(|(k, v)| format!("{k}={v}")));
        prefix.push(inside.trim().to_string());
        return Ok(Runner { exe: backend.exe.clone(), prefix, env: Vec::new(), engine: backend.kind, rootless: false });
    }
    let (host, rootless) = match backend.kind {
        EngineKind::Podman => {
            let info: Value = serde_json::from_str(&backend.run(strings(&["info", "--format", "json"]), QUERY_TIMEOUT).await?).unwrap_or(Value::Null);
            podman_api(&info).ok_or_else(|| {
                EngineError::Unsupported(
                    "Podman isn't serving its Docker-compatible API, which k3d needs. On Linux, run systemctl --user enable --now podman.socket.".into(),
                )
            })?
        }
        _ => (docker_host(backend).await?, false),
    };
    // Whatever spelling the host came in (a DOCKER_HOST set for .NET, say), k3d gets Go's.
    let address = crate::dockerapi::address::parse(&host).map_err(|refused| EngineError::Unsupported(format!("k3d can't reach Docker Engine: {refused}")))?;
    if !address.is_local() {
        return Err(EngineError::Unsupported(format!(
            "Docker Engine is at {host}, on another computer, so the cluster's API server wouldn't be reachable here."
        )));
    }
    let host = address.url();
    let k3d = dockertools::ensure_kube_tool(data_dir, Tool::K3d, false, token, log).await?;
    crate::programs::check(&k3d).await?;
    let mut env = vec![("DOCKER_HOST".to_string(), host.clone())];
    if let Some(socket) = host.strip_prefix("unix://") {
        env.push(("DOCKER_SOCK".into(), socket.to_string()));
    }
    env.extend(image_env());
    Ok(Runner { exe: k3d, prefix: Vec::new(), env, engine: backend.kind, rootless })
}

/// Whether a k3d command may make, start, stop or remove containers: all but `version` and the
/// `list` or `get` of clusters, nodes and kubeconfigs.
fn changes(args: &[String]) -> bool {
    !(args.first().is_some_and(|a| a == "version") || args.get(1).is_some_and(|a| matches!(a.as_str(), "list" | "ls" | "get")))
}

impl Runner {
    fn argv(&self, args: &[String]) -> Vec<String> {
        let mut all = self.prefix.clone();
        all.extend(args.iter().cloned());
        all
    }

    fn command(&self, args: &[String]) -> tokio::process::Command {
        let mut cmd = cli::command(&self.exe, &self.argv(args));
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd
    }

    /// Runs k3d and returns what it printed, recorded like any engine call.
    pub async fn run(&self, args: &[String], timeout: Duration) -> EngineResult<String> {
        let _changing = changes(args).then(crate::engine::shared::Changing::every);
        let argv = self.argv(args);
        let started = crate::telemetry::start();
        let kind = crate::telemetry::CallKind::Command;
        let result = async { cli::finish(self.command(args).spawn()?, timeout, None).await }.await;
        match result {
            Ok(out) => {
                let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
                if out.status.success() {
                    crate::telemetry::process(kind, &self.exe, &argv, started, Ok(out.status.code()));
                    Ok(stdout)
                } else {
                    crate::telemetry::process_failed(kind, &self.exe, &argv, started, out.status.code(), &stderr, &stdout);
                    Err(k3d_error(&stderr, &stdout))
                }
            }
            Err(e) => {
                crate::telemetry::process(kind, &self.exe, &argv, started, Err(&e));
                Err(e)
            }
        }
    }

    /// Runs k3d, passing each line it prints to `log` as it comes. Cancelling stops it.
    pub async fn stream(&self, args: &[String], timeout: Duration, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        let _changing = changes(args).then(crate::engine::shared::Changing::every);
        let argv = self.argv(args);
        let started = crate::telemetry::start();
        let result = self.stream_untimed(args, timeout, token, log).await;
        crate::telemetry::process(crate::telemetry::CallKind::Command, &self.exe, &argv, started, result.as_ref().map(|_| None));
        result
    }

    async fn stream_untimed(&self, args: &[String], timeout: Duration, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        let mut cmd = self.command(args);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        cli::contain(&child);
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill().await;
            return Err(EngineError::Io("Quayside couldn't read k3d's output.".into()));
        };
        let (mut out, mut err) = (BufReader::new(stdout).lines(), BufReader::new(stderr).lines());
        let (mut out_done, mut err_done) = (false, false);
        let mut tail: Vec<String> = Vec::new();
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        while !(out_done && err_done) {
            let line = tokio::select! {
                () = token.cancelled() => {
                    let _ = child.kill().await;
                    return Err(EngineError::Cancelled);
                }
                () = &mut deadline => {
                    let _ = child.kill().await;
                    return Err(EngineError::Timeout(timeout.as_secs()));
                }
                line = out.next_line(), if !out_done => line.ok().flatten().or_else(|| { out_done = true; None }),
                line = err.next_line(), if !err_done => line.ok().flatten().or_else(|| { err_done = true; None }),
            };
            if let Some(line) = line.map(|l| clean_line(&l)).filter(|l| !l.is_empty()) {
                if tail.len() == 12 {
                    tail.remove(0);
                }
                tail.push(line.clone());
                log(line);
            }
        }
        let status = child.wait().await?;
        if status.success() { Ok(()) } else { Err(k3d_error(&tail.join("\n"), "")) }
    }
}

/// k3d's log line without its level and time: `INFO[0002] Creating node 'k3d-quayside-server-0'`
/// becomes `Creating node 'k3d-quayside-server-0'`.
pub fn clean_line(line: &str) -> String {
    let line = crate::engine::parse::strip_ansi(line.trim());
    let rest = ["INFO", "WARN", "ERRO", "FATA", "DEBU"].iter().find_map(|level| line.strip_prefix(level)).map(|rest| {
        let rest = rest.trim_start();
        match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            Some((_, after)) => after.trim().to_string(),
            None => rest.to_string(),
        }
    });
    rest.unwrap_or(line).trim().to_string()
}

/// k3d's error: its last ERRO or FATA line, with the rest as detail.
pub fn k3d_error(stderr: &str, stdout: &str) -> EngineError {
    let lines: Vec<&str> = stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty()).collect();
    let worst = lines.iter().rev().find(|l| l.starts_with("FATA") || l.starts_with("ERRO")).or(lines.last());
    match worst {
        Some(line) => {
            let message = clean_line(line);
            let message = if message.is_empty() { "k3d stopped with an error.".into() } else { message };
            EngineError::Command { message, detail: (lines.len() > 1).then(|| lines.join("\n")) }
        }
        None => EngineError::Command { message: "k3d stopped with an error and printed no reason.".into(), detail: None },
    }
}

// ───────────── The cluster's settings ─────────────

/// What a k3d cluster is made with.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: String,
    pub release: &'static Release,
    pub agents: u8,
    /// The API server's port on 127.0.0.1.
    pub api_port: u16,
    pub ports: Vec<PortMap>,
    pub rootless: bool,
}

impl Spec {
    pub fn nodes(&self) -> Vec<String> {
        let mut nodes = vec![format!("k3d-{}-server-0", self.name)];
        nodes.extend((0..self.agents).map(|i| format!("k3d-{}-agent-{i}", self.name)));
        nodes
    }

    /// The volumes that keep each node's data: k3s's state and the node's identity.
    pub fn volumes(&self) -> Vec<(String, &'static str, String)> {
        let mut out = Vec::new();
        let mut add = |role: &str, filter: String| {
            out.push((format!("k3d-{}-{role}-data", self.name), "/var/lib/rancher/k3s", filter.clone()));
            out.push((format!("k3d-{}-{role}-node", self.name), "/etc/rancher/node", filter));
        };
        add("server-0", "server:0".into());
        for i in 0..self.agents {
            add(&format!("agent-{i}"), format!("agent:{i}"));
        }
        out
    }

    pub fn volume_names(&self) -> Vec<String> {
        self.volumes().into_iter().map(|(name, ..)| name).collect()
    }

    /// The containers k3d makes: the nodes, then the load balancer in front of them.
    pub fn containers(&self) -> Vec<String> {
        let mut all = self.nodes();
        all.push(format!("k3d-{}-serverlb", self.name));
        all
    }
}

/// The names checked before anything is made: k3d's own rules and Kubernetes'.
pub fn check_name(name: &str) -> EngineResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.ends_with('-');
    if ok { Ok(()) } else { Err(EngineError::InvalidInput(format!("{name} can't name a cluster: use up to 32 lowercase letters, digits and hyphens."))) }
}

pub fn check_ports(api_port: u16, ports: &[PortMap]) -> EngineResult<()> {
    if ports.len() > MAX_PORTS {
        return Err(EngineError::InvalidInput(format!("A cluster publishes up to {MAX_PORTS} ports.")));
    }
    let mut seen = vec![api_port];
    for p in ports {
        if p.host == 0 || p.cluster == 0 {
            return Err(EngineError::InvalidInput("Ports run from 1 to 65535.".into()));
        }
        if seen.contains(&p.host) {
            return Err(EngineError::InvalidInput(format!("Port {} is used twice.", p.host)));
        }
        seen.push(p.host);
    }
    Ok(())
}

/// k3d's config file for `spec`: everything `k3d cluster create` takes, the join token included
/// when the cluster is being made again on the same data.
pub fn config(spec: &Spec, token: Option<&str>) -> EngineResult<String> {
    let mut k3s_args =
        vec![json!({ "arg": "--disable=traefik", "nodeFilters": ["server:*"] }), json!({ "arg": "--disable=metrics-server", "nodeFilters": ["server:*"] })];
    if spec.rootless {
        k3s_args.push(json!({ "arg": "--kubelet-arg=feature-gates=KubeletInUserNamespace=true", "nodeFilters": ["server:*", "agent:*"] }));
    }
    let mut config = json!({
        "apiVersion": "k3d.io/v1alpha5",
        "kind": "Simple",
        "metadata": { "name": spec.name },
        "servers": 1,
        "agents": spec.agents,
        "kubeAPI": { "hostIP": "127.0.0.1", "hostPort": spec.api_port.to_string() },
        "image": versions::image(spec.release),
        "volumes": spec.volumes().into_iter().map(|(name, path, filter)| json!({ "volume": format!("{name}:{path}"), "nodeFilters": [filter] })).collect::<Vec<_>>(),
        "ports": spec.ports.iter().map(|p| json!({ "port": format!("127.0.0.1:{}:{}", p.host, p.cluster), "nodeFilters": ["loadbalancer"] })).collect::<Vec<_>>(),
        "options": {
            "k3d": { "wait": true, "timeout": "300s", "disableLoadbalancer": false },
            "k3s": { "extraArgs": k3s_args },
            "kubeconfig": { "updateDefaultKubeconfig": false, "switchCurrentContext": false },
        },
    });
    if let Some(token) = token {
        config["token"] = json!(token);
    }
    oneyaml::to_string(&config).map_err(|e| EngineError::Io(e.to_string()))
}

/// A config file only this run uses, deleted when it's dropped.
struct ConfigFile(PathBuf);

impl ConfigFile {
    fn write(text: &str) -> EngineResult<ConfigFile> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("quayside-k3d-{}-{nanos:x}-{}.yaml", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        crate::persist::write_atomic(&path, text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(ConfigFile(path))
    }
}

impl Drop for ConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The path k3d reads the config from: inside the distro for a WSL Docker Engine.
async fn config_path(runner: &Runner, file: &ConfigFile) -> EngineResult<String> {
    if runner.prefix.first().is_some_and(|a| a == "-d")
        && let Some(distro) = runner.prefix.get(1)
    {
        let inside = cli::run(&runner.exe, &strings(&["-d", distro, "--exec", "wslpath", "-u", &file.0.display().to_string()]), QUERY_TIMEOUT).await?;
        return Ok(inside.trim().to_string());
    }
    Ok(file.0.display().to_string())
}

// ───────────── Making, starting and stopping ─────────────

/// Makes the volumes the nodes keep their data in, labeled as Quayside's. Upgrades and resets keep
/// them, so ones that exist are fine: Docker hands back the volume, but Podman refuses.
async fn make_volumes(backend: &Backend, spec: &Spec) -> EngineResult<()> {
    for name in spec.volume_names() {
        let label = format!("dev.quayside.cluster={}", spec.name);
        let out = cli::capture(&backend.exe, &backend.argv(strings(&["volume", "create", "--label", &label, &name])), ACTION_TIMEOUT).await?;
        if !out.success && !format!("{}{}", out.stderr, out.stdout).to_lowercase().contains("already exists") {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
    }
    Ok(())
}

/// Deletes the cluster's data volumes. Ones already gone are fine.
pub async fn remove_volumes(backend: &Backend, name: &str, agents: u8) -> EngineResult<()> {
    let spec_names =
        Spec { name: name.into(), release: &versions::RELEASES[0], agents: agents.max(MAX_AGENTS), api_port: 0, ports: Vec::new(), rootless: false }
            .volume_names();
    for volume in spec_names {
        let out = cli::capture(&backend.exe, &backend.argv(strings(&["volume", "rm", "-f", &volume])), ACTION_TIMEOUT).await?;
        let said = format!("{}{}", out.stderr, out.stdout).to_lowercase();
        if !out.success && !said.contains("no such volume") && !said.contains("no volume with name") {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
    }
    Ok(())
}

/// Creates the cluster from `spec`, with `token` when it's made again on data that has one.
pub async fn create(runner: &Runner, backend: &Backend, spec: &Spec, token: Option<&str>, cancel: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    check_name(&spec.name)?;
    check_ports(spec.api_port, &spec.ports)?;
    if spec.agents > MAX_AGENTS {
        return Err(EngineError::InvalidInput(format!("A cluster has up to {MAX_AGENTS} agents.")));
    }
    make_volumes(backend, spec).await?;
    let file = ConfigFile::write(&config(spec, token)?)?;
    let path = config_path(runner, &file).await?;
    runner.stream(&strings(&["cluster", "create", "--config", &path]), CREATE_TIMEOUT, cancel, log).await
}

/// A cluster as `k3d cluster list -o json` lists it.
#[derive(Debug, PartialEq)]
pub struct Listed {
    pub token: Option<String>,
    pub servers_running: u32,
    pub agents: u32,
    pub agents_running: u32,
}

pub fn parse_list(json: &str, name: &str) -> Option<Listed> {
    let list: Value = serde_json::from_str(json).ok()?;
    let c = list.as_array()?.iter().find(|c| c.get("name").and_then(Value::as_str) == Some(name))?;
    let count = |key: &str| c.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
    Some(Listed {
        token: c.get("token").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string),
        servers_running: count("serversRunning"),
        agents: count("agentsCount"),
        agents_running: count("agentsRunning"),
    })
}

pub async fn list(runner: &Runner, name: &str) -> EngineResult<Option<Listed>> {
    let out = runner.run(&strings(&["cluster", "list", "-o", "json"]), QUERY_TIMEOUT).await?;
    Ok(parse_list(&out, name))
}

pub async fn start(runner: &Runner, name: &str, cancel: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    runner.stream(&strings(&["cluster", "start", name, "--wait", "--timeout", "240s"]), Duration::from_secs(300), cancel, log).await
}

/// Starts a stopped cluster's containers through the engine, servers first, then the agents and
/// the load balancer, for Podman. The caller then waits for the nodes to be Ready.
///
/// Each stopped node is pinned to the address it was made with first (`pin_steps`). Podman gives a
/// container a new address each time it starts, and k3s stops as it starts when the address its
/// node has in the cluster isn't one of the container's ("failed to find interface with specified
/// node ip"), so Podman's restart policy started it again on yet another address, over and over,
/// and the load balancer kept dialing an address that was gone. `k3d cluster start` meets the same
/// loop and gives up on it when a node's log stream ends.
pub async fn start_containers(backend: &Backend, spec: &Spec) -> EngineResult<()> {
    pin_nodes(backend, spec).await?;
    for container in spec.nodes().into_iter().chain([format!("k3d-{}-serverlb", spec.name)]) {
        backend.run(strings(&["start", &container]), ACTION_TIMEOUT).await?;
    }
    Ok(())
}

/// The address a node keeps on Podman in a network of `subnet`: the one k3d's cluster gave it.
/// Podman hands out a new network's addresses in the order containers start, after the gateway,
/// and k3d starts its tools node first, then the servers, then the agents, so the server was made
/// on the subnet's third address and each agent on the next. None for a subnet too small to hold
/// it.
pub fn node_address(subnet: &str, index: usize) -> Option<Ipv4Addr> {
    let (base, bits) = subnet.split_once('/')?;
    let base: Ipv4Addr = base.parse().ok()?;
    let bits: u32 = bits.parse().ok().filter(|b| (8..=30).contains(b))?;
    let size = 1u32 << (32 - bits);
    let network = u32::from(base) & !(size - 1);
    let address = network.checked_add(3)?.checked_add(u32::try_from(index).ok()?)?;
    (address < network + size - 1).then(|| Ipv4Addr::from(address))
}

/// The engine commands that pin each of `nodes` that isn't in `running` to its `node_address`,
/// in the order the nodes come, so a node has the same address every time it starts: off the
/// network (which fails when it isn't on it), then on it again at that address.
pub fn pin_steps(network: &str, subnet: &str, nodes: &[String], running: &[String]) -> Vec<RepairStep> {
    let mut steps = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let Some(address) = node_address(subnet, index).filter(|_| !running.contains(node)) else { continue };
        steps.push(RepairStep { args: strings(&["network", "disconnect", "--force", network, node]), may_fail: true });
        steps.push(RepairStep { args: strings(&["network", "connect", "--ip", &address.to_string(), network, node]), may_fail: false });
    }
    steps
}

/// Pins the cluster's stopped nodes to their addresses (`pin_steps`). When Podman can't say what the
/// network's IPv4 subnet is or which containers run, the nodes start as they are; a node whose
/// address another container holds goes back on the network on whatever address Podman gives it.
async fn pin_nodes(backend: &Backend, spec: &Spec) -> EngineResult<()> {
    let network = network_name(&spec.name);
    let subnets = backend.run(strings(&["network", "inspect", "--format", "{{range .Subnets}}{{.Subnet}} {{end}}", &network]), QUERY_TIMEOUT).await;
    let Some(subnet) = subnets.as_deref().unwrap_or_default().split_whitespace().find(|s| s.contains('.')).map(str::to_string) else { return Ok(()) };
    let Ok(containers) = backend.containers().await else { return Ok(()) };
    let running: Vec<String> =
        containers.into_iter().filter(|c| matches!(c.state, ContainerState::Running)).map(|c| c.name.trim_start_matches('/').to_string()).collect();
    for step in pin_steps(&network, &subnet, &spec.nodes(), &running) {
        let out = cli::capture(&backend.exe, &backend.argv(step.args.clone()), ACTION_TIMEOUT).await?;
        if !out.success
            && !step.may_fail
            && let Some(node) = step.args.last()
        {
            backend.run(strings(&["network", "connect", &network, node]), ACTION_TIMEOUT).await?;
        }
    }
    Ok(())
}

pub async fn stop(runner: &Runner, name: &str) -> EngineResult<()> {
    runner.run(&strings(&["cluster", "stop", name]), ACTION_TIMEOUT).await.map(drop)
}

/// Deletes the cluster's containers and network. Its data volumes stay for `remove_volumes`.
pub async fn delete(runner: &Runner, name: &str, cancel: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    runner.stream(&strings(&["cluster", "delete", name]), Duration::from_secs(300), cancel, log).await
}

/// The cluster's kubeconfig, as k3d writes it.
pub async fn kubeconfig(runner: &Runner, name: &str) -> EngineResult<String> {
    runner.run(&strings(&["kubeconfig", "get", name]), QUERY_TIMEOUT).await
}

/// The platform k3s's nodes run: the engine's, which is this computer's.
pub fn node_platform() -> &'static str {
    if std::env::consts::ARCH == "aarch64" { "linux/arm64" } else { "linux/amd64" }
}

/// `save`'s arguments for one image. Only the nodes' own platform is saved: an engine that stores
/// images with containerd (Docker Desktop's image store) otherwise writes an index naming other
/// platforms' content without including it, which ctr refuses.
pub fn save_args(kind: EngineKind, image: &str, platform: Option<&str>) -> Vec<String> {
    let mut args = strings(&["save"]);
    if let (EngineKind::Docker, Some(platform)) = (kind, platform) {
        args.extend(strings(&["--platform", platform]));
    }
    args.push(image.to_string());
    args
}

/// Copies an image from the engine into every node's containerd, so pods use it without a
/// registry (with `imagePullPolicy: IfNotPresent` or `Never`).
pub async fn import_image(backend: &Backend, nodes: &[String], image: &str, cancel: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let image = cli::operand(image, "image")?;
    for node in nodes {
        log(format!("Importing {image} into {node}…"));
        let into = strings(&["exec", "-i", node, "ctr", "-n", "k8s.io", "images", "import", "-"]);
        let saved = crate::migrate::pipe(backend, save_args(backend.kind, &image, Some(node_platform())), backend, into.clone(), cancel).await;
        match saved {
            // Docker Engine before 28 can't save one platform; its images hold only their own.
            Err(EngineError::Command { message, .. }) if message.contains("unknown flag") || message.contains("--platform") => {
                crate::migrate::pipe(backend, save_args(backend.kind, &image, None), backend, into, cancel).await?;
            }
            other => other?,
        }
    }
    Ok(())
}

// ───────────── What the engine shows ─────────────

/// How the cluster's containers are, from the engine's container list.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Containers {
    /// Its server isn't there.
    Missing,
    Stopped,
    /// The server and load balancer run.
    Running,
    /// Some run and some don't.
    Partial,
}

pub fn containers_state(list: &[(String, ContainerState)], name: &str) -> Containers {
    let prefix = format!("k3d-{name}-");
    let ours: Vec<&(String, ContainerState)> = list.iter().filter(|(n, _)| n.trim_start_matches('/').starts_with(&prefix)).collect();
    let server = format!("{prefix}server-0");
    if !ours.iter().any(|(n, _)| n.trim_start_matches('/') == server) {
        return Containers::Missing;
    }
    let running = |state: &ContainerState| matches!(state, ContainerState::Running);
    let up = ours.iter().filter(|(_, s)| running(s)).count();
    if up == ours.len() {
        Containers::Running
    } else if up == 0 {
        Containers::Stopped
    } else {
        Containers::Partial
    }
}

/// The engine's containers by name and state, from `Backend::containers`.
pub async fn listed(backend: &Backend) -> EngineResult<Vec<(String, ContainerState)>> {
    Ok(backend.containers().await?.into_iter().map(|c| (c.name, c.state)).collect())
}

pub async fn containers(backend: &Backend, name: &str) -> EngineResult<Containers> {
    Ok(containers_state(&listed(backend).await?, name))
}

// ───────────── What's gone, and making the network again ─────────────

/// The network k3d makes for a cluster and connects its containers to: `k3d-quayside`.
pub fn network_name(name: &str) -> String {
    format!("k3d-{name}")
}

/// `network create`'s arguments for the network as k3d 5.9.0 makes it (its
/// `pkg/runtimes/docker/network.go`): a bridge labeled `app=k3d`, with no subnet of its own. Docker
/// Engine also gets the masquerade option k3d sets; Podman's bridge masquerades anyway and refuses
/// Docker's name for it.
pub fn network_create_args(kind: EngineKind, name: &str) -> Vec<String> {
    let mut args = strings(&["network", "create", "--driver", "bridge", "--label", "app=k3d"]);
    if kind != EngineKind::Podman {
        args.extend(strings(&["--opt", "com.docker.network.bridge.enable_ip_masquerade=true"]));
    }
    args.push(network_name(name));
    args
}

/// What's gone of what k3d and Quayside made for a cluster.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Missing {
    pub containers: Vec<String>,
    pub volumes: Vec<String>,
    pub network: bool,
}

/// What's gone of `spec`'s cluster, from the names of the engine's containers, volumes and networks.
pub fn missing(spec: &Spec, containers: &[String], volumes: &[String], networks: &[String]) -> Missing {
    let has = |list: &[String], name: &str| list.iter().any(|n| n.trim_start_matches('/') == name);
    Missing {
        containers: spec.containers().into_iter().filter(|c| !has(containers, c)).collect(),
        volumes: spec.volume_names().into_iter().filter(|v| !has(volumes, v)).collect(),
        network: !has(networks, &network_name(&spec.name)),
    }
}

/// How the cluster's containers are and, when they aren't all running, what's gone of it.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Inventory {
    pub containers: Containers,
    /// The cluster's containers the engine has, by name.
    pub present: Vec<String>,
    pub missing: Missing,
}

/// The cluster's containers and what's gone of it. A running cluster's network and volumes can't
/// be removed, so only one that isn't running is asked about them: two more calls to the engine.
pub async fn inventory(backend: &Backend, spec: &Spec) -> EngineResult<Inventory> {
    let (containers, present) = found_in(&listed(backend).await?, spec);
    if containers == Containers::Running {
        return Ok(Inventory { containers, present, missing: Missing::default() });
    }
    let missing = missing_now(backend, spec, &present).await?;
    Ok(Inventory { containers, present, missing })
}

/// How the cluster's containers are, and which of them the engine has, by name, from its container list.
pub fn found_in(list: &[(String, ContainerState)], spec: &Spec) -> (Containers, Vec<String>) {
    let containers = containers_state(list, &spec.name);
    // k3d's helper, when one was left behind, is on the network too.
    let ours: Vec<String> = spec.containers().into_iter().chain([format!("k3d-{}-tools", spec.name)]).collect();
    let mut present: Vec<String> = list.iter().map(|(n, _)| n.trim_start_matches('/').to_string()).filter(|n| ours.contains(n)).collect();
    present.sort();
    (containers, present)
}

/// What's gone of the cluster, given the containers of it the engine has: its volumes and networks
/// are asked for, two calls to the engine.
pub async fn missing_now(backend: &Backend, spec: &Spec, present: &[String]) -> EngineResult<Missing> {
    let (volumes, networks) = tokio::join!(backend.all_volumes(), backend.networks());
    let volumes: Vec<String> = volumes?.into_iter().map(|v| v.name).collect();
    let networks: Vec<String> = networks?.into_iter().map(|n| n.name).collect();
    Ok(missing(spec, present, &volumes, &networks))
}

/// One engine command of a repair, and whether its failure is expected and harmless.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct RepairStep {
    pub args: Vec<String>,
    pub may_fail: bool,
}

/// The engine commands that make the cluster's network again as k3d made it and put `containers`
/// on it. Docker Engine remembers a container's network by its ID, so each container is
/// disconnected from the one that's gone (which may fail: it isn't connected to the new one) and
/// connected to the new one. Podman remembers it by name and finds the new one itself.
pub fn repair_steps(kind: EngineKind, name: &str, containers: &[String]) -> Vec<RepairStep> {
    let network = network_name(name);
    let mut steps = vec![RepairStep { args: network_create_args(kind, name), may_fail: false }];
    if kind != EngineKind::Podman {
        for container in containers {
            steps.push(RepairStep { args: strings(&["network", "disconnect", "--force", &network, container]), may_fail: true });
            steps.push(RepairStep { args: strings(&["network", "connect", &network, container]), may_fail: false });
        }
    }
    steps
}

/// Makes the cluster's network again and connects `containers` to it (`repair_steps`). A network
/// of that name that's there already is fine.
pub async fn make_network(backend: &Backend, name: &str, containers: &[String]) -> EngineResult<()> {
    let containers = containers.iter().map(|c| cli::operand(c, "container")).collect::<EngineResult<Vec<_>>>()?;
    for step in repair_steps(backend.kind, name, &containers) {
        let out = cli::capture(&backend.exe, &backend.argv(step.args), ACTION_TIMEOUT).await?;
        if !out.success && !step.may_fail && !format!("{}{}", out.stderr, out.stdout).to_lowercase().contains("already exists") {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(agents: u8) -> Spec {
        Spec {
            name: NAME.into(),
            release: versions::find("v1.36.8+k3s1").unwrap(),
            agents,
            api_port: 16443,
            ports: vec![PortMap { host: 8080, cluster: 80 }],
            rootless: false,
        }
    }

    #[test]
    fn images_are_saved_for_the_nodes_platform_on_docker() {
        assert_eq!(save_args(EngineKind::Docker, "web:dev", Some("linux/amd64")), strings(&["save", "--platform", "linux/amd64", "web:dev"]));
        assert_eq!(save_args(EngineKind::Docker, "web:dev", None), strings(&["save", "web:dev"]), "an older Docker Engine");
        assert_eq!(save_args(EngineKind::Podman, "web:dev", Some("linux/amd64")), strings(&["save", "web:dev"]), "Podman saves its own platform");
        assert!(matches!(node_platform(), "linux/amd64" | "linux/arm64"));
    }

    #[test]
    fn commands_that_make_or_remove_nodes_end_the_shared_container_lists_reuse() {
        for read in [&["version"][..], &["cluster", "list", "-o", "json"], &["node", "ls"], &["kubeconfig", "get", NAME]] {
            assert!(!changes(&strings(read)), "{read:?}");
        }
        for change in [&["cluster", "create", NAME][..], &["cluster", "stop", NAME], &["cluster", "delete", NAME], &["image", "import", "web:dev"]] {
            assert!(changes(&strings(change)), "{change:?}");
        }
    }

    #[test]
    fn engines_that_cant_run_privileged_containers_say_so() {
        assert_eq!(support(EngineKind::Docker), Support::Available);
        assert_eq!(support(EngineKind::Podman), Support::Available);
        for kind in [EngineKind::Wslc, EngineKind::Apple] {
            let Support::Unsupported { reason } = support(kind) else { panic!("{kind:?} runs k3d") };
            assert!(reason.contains("privileged containers"), "{reason}");
        }
    }

    #[test]
    fn every_port_k3d_publishes_binds_loopback() {
        let text = config(&spec(2), None).unwrap();
        let v: Value = oneyaml::from_str(&text).unwrap();
        assert_eq!(v["kubeAPI"]["hostIP"], "127.0.0.1");
        assert_eq!(v["kubeAPI"]["hostPort"], "16443");
        assert_eq!(v["ports"][0]["port"], "127.0.0.1:8080:80");
        assert_eq!(v["ports"][0]["nodeFilters"][0], "loadbalancer");
        assert!(!text.contains("0.0.0.0"), "{text}");
        assert_eq!((v["servers"].as_u64(), v["agents"].as_u64()), (Some(1), Some(2)));
        assert_eq!(v["image"], "docker.io/rancher/k3s:v1.36.8-k3s1@sha256:be6b5f16c4979560eb7a6450470bff646e84e7c1f00d6cfc473c6c0894b2a834");
        let args: Vec<&str> = v["options"]["k3s"]["extraArgs"].as_array().unwrap().iter().map(|a| a["arg"].as_str().unwrap()).collect();
        assert_eq!(args, ["--disable=traefik", "--disable=metrics-server"], "Quayside runs metrics-server itself when it's on");
        assert_eq!(v["options"]["kubeconfig"]["updateDefaultKubeconfig"], false, "Quayside adds its own context");
        assert!(v.get("token").is_none());
    }

    #[test]
    fn each_node_keeps_its_data_and_identity_in_volumes() {
        let s = spec(1);
        assert_eq!(s.nodes(), ["k3d-quayside-server-0", "k3d-quayside-agent-0"]);
        let v: Value = oneyaml::from_str(&config(&s, Some("K10secret::server:abc")).unwrap()).unwrap();
        let volumes: Vec<(&str, &str)> =
            v["volumes"].as_array().unwrap().iter().map(|x| (x["volume"].as_str().unwrap(), x["nodeFilters"][0].as_str().unwrap())).collect();
        assert_eq!(
            volumes,
            [
                ("k3d-quayside-server-0-data:/var/lib/rancher/k3s", "server:0"),
                ("k3d-quayside-server-0-node:/etc/rancher/node", "server:0"),
                ("k3d-quayside-agent-0-data:/var/lib/rancher/k3s", "agent:0"),
                ("k3d-quayside-agent-0-node:/etc/rancher/node", "agent:0"),
            ]
        );
        assert_eq!(v["token"], "K10secret::server:abc", "made again on the same data, with its token");
    }

    #[test]
    fn rootless_podman_tells_the_kubelet_its_in_a_user_namespace() {
        let v: Value = oneyaml::from_str(&config(&Spec { rootless: true, ..spec(0) }, None).unwrap()).unwrap();
        let last = &v["options"]["k3s"]["extraArgs"][2];
        assert_eq!(last["arg"], "--kubelet-arg=feature-gates=KubeletInUserNamespace=true");
        assert_eq!(last["nodeFilters"], json!(["server:*", "agent:*"]));
    }

    #[test]
    fn names_and_ports_are_checked_before_anything_is_made() {
        assert!(check_name("quayside").is_ok() && check_name("quayside-live-42").is_ok());
        for bad in ["", "Quayside", "-x", "x-", "a b", "--config", &"a".repeat(33)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert!(check_ports(6443, &[PortMap { host: 8080, cluster: 80 }]).is_ok());
        assert!(check_ports(6443, &[PortMap { host: 6443, cluster: 80 }]).is_err(), "the API server's port");
        assert!(check_ports(6443, &[PortMap { host: 8080, cluster: 80 }, PortMap { host: 8080, cluster: 443 }]).is_err());
        assert!(check_ports(6443, &[PortMap { host: 0, cluster: 80 }]).is_err());
        assert!(check_ports(6443, &[PortMap { host: 1, cluster: 1 }; MAX_PORTS + 1]).is_err());
    }

    #[test]
    fn engines_are_reached_where_they_are() {
        assert_eq!(host_for_socket(r"\\.\pipe\podman-machine-default"), "npipe:////./pipe/podman-machine-default");
        assert_eq!(host_for_socket("/run/user/1000/podman/podman.sock"), "unix:///run/user/1000/podman/podman.sock");
        assert_eq!(host_for_socket("npipe:////./pipe/dockerDesktopLinuxEngine"), "npipe:////./pipe/dockerDesktopLinuxEngine");
        assert_eq!(host_for_socket("npipe://./pipe/docker_engine"), "npipe:////./pipe/docker_engine", "k3d reads Go's form, not .NET's");
        // An engine publishes ports here when it's at a pipe, a socket, or TCP on loopback; a
        // remote engine's ports would be out of kubectl's reach.
        let is_local = |host: &str| crate::dockerapi::address::read(host).is_some_and(|a| a.is_local());
        for local in
            ["npipe:////./pipe/dockerDesktopLinuxEngine", "unix:///var/run/docker.sock", "tcp://127.0.0.1:2375", "tcp://localhost:2375", "tcp://[::1]:2375"]
        {
            assert!(is_local(local), "{local}");
        }
        for remote in ["ssh://me@build-box", "tcp://10.0.0.4:2376", "tcp://docker.internal:2375", "npipe://build-box/pipe/docker_engine"] {
            assert!(!is_local(remote), "{remote}");
        }
        let info = json!({ "host": { "remoteSocket": { "path": "unix:///run/user/1001/podman/podman.sock" }, "security": { "rootless": true } } });
        assert_eq!(podman_api(&info), Some(("unix:///run/user/1001/podman/podman.sock".into(), true)));
        let machine = json!({ "host": { "remoteSocket": { "path": "npipe:////./pipe/podman-machine-default" }, "security": { "rootless": false } } });
        assert_eq!(podman_api(&machine), Some(("npipe:////./pipe/podman-machine-default".into(), false)));
        assert_eq!(podman_api(&json!({})), None);
        let distro = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        assert_eq!(wsl_distro(&distro), Some("Ubuntu"));
        assert_eq!(wsl_distro(&Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: strings(&["--context", "colima"]) }), None);
    }

    #[test]
    fn k3d_lines_read_without_their_level_and_time() {
        assert_eq!(clean_line("INFO[0002] Creating node 'k3d-quayside-server-0'"), "Creating node 'k3d-quayside-server-0'");
        assert_eq!(clean_line("\u{1b}[36mINFO\u{1b}[0m[0012] Cluster 'quayside' created successfully!"), "Cluster 'quayside' created successfully!");
        assert_eq!(clean_line("plain"), "plain");
        let e = k3d_error("INFO[0000] Prep: Network\nERRO[0003] Failed Cluster Creation: port 6443 is already allocated\nINFO[0003] Deleting cluster", "");
        assert_eq!(e.to_string(), "Failed Cluster Creation: port 6443 is already allocated");
    }

    #[test]
    fn k3d_lists_the_token_and_what_runs() {
        let out = r#"[{"name":"quayside","network":{"name":"k3d-quayside"},"token":"abc123","serversCount":1,"serversRunning":1,"agentsCount":2,"agentsRunning":1,"hasLoadbalancer":true},{"name":"other","token":"x"}]"#;
        assert_eq!(parse_list(out, "quayside"), Some(Listed { token: Some("abc123".into()), servers_running: 1, agents: 2, agents_running: 1 }));
        assert_eq!(parse_list(out, "missing"), None);
        assert_eq!(parse_list("not json", "quayside"), None);
    }

    #[test]
    fn the_engines_list_says_how_the_cluster_is() {
        let c = |name: &str, state: ContainerState| (name.to_string(), state);
        let up = [c("k3d-quayside-server-0", ContainerState::Running), c("k3d-quayside-serverlb", ContainerState::Running), c("web", ContainerState::Exited)];
        assert_eq!(containers_state(&up, NAME), Containers::Running);
        let down = [c("k3d-quayside-server-0", ContainerState::Exited), c("k3d-quayside-serverlb", ContainerState::Exited)];
        assert_eq!(containers_state(&down, NAME), Containers::Stopped);
        let half = [c("k3d-quayside-server-0", ContainerState::Running), c("k3d-quayside-agent-0", ContainerState::Exited)];
        assert_eq!(containers_state(&half, NAME), Containers::Partial);
        assert_eq!(containers_state(&[c("k3d-other-server-0", ContainerState::Running)], NAME), Containers::Missing);
    }

    #[test]
    fn repair_makes_the_network_as_k3d_makes_it() {
        assert_eq!(
            network_create_args(EngineKind::Docker, NAME),
            strings(&[
                "network",
                "create",
                "--driver",
                "bridge",
                "--label",
                "app=k3d",
                "--opt",
                "com.docker.network.bridge.enable_ip_masquerade=true",
                "k3d-quayside"
            ])
        );
        let podman = network_create_args(EngineKind::Podman, "quayside-live-7");
        assert_eq!(
            podman,
            strings(&["network", "create", "--driver", "bridge", "--label", "app=k3d", "k3d-quayside-live-7"]),
            "Podman refuses Docker's option"
        );
        assert_eq!(spec(1).containers(), ["k3d-quayside-server-0", "k3d-quayside-agent-0", "k3d-quayside-serverlb"]);

        // Docker Engine holds each container's network by ID: off the old one, onto the new one.
        let present = strings(&["k3d-quayside-server-0", "k3d-quayside-serverlb"]);
        let docker = repair_steps(EngineKind::Docker, NAME, &present);
        let said: Vec<(String, bool)> = docker.iter().map(|s| (s.args.join(" "), s.may_fail)).collect();
        assert_eq!(
            said,
            [
                (network_create_args(EngineKind::Docker, NAME).join(" "), false),
                ("network disconnect --force k3d-quayside k3d-quayside-server-0".into(), true),
                ("network connect k3d-quayside k3d-quayside-server-0".into(), false),
                ("network disconnect --force k3d-quayside k3d-quayside-serverlb".into(), true),
                ("network connect k3d-quayside k3d-quayside-serverlb".into(), false),
            ]
        );
        assert_eq!(repair_steps(EngineKind::Podman, NAME, &present).len(), 1, "Podman finds a network by its name");
    }

    #[test]
    fn whats_gone_of_a_stopped_cluster_is_named() {
        let s = spec(1);
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let containers = names(&["/k3d-quayside-server-0", "k3d-quayside-agent-0", "k3d-quayside-serverlb"]);
        let volumes = s.volume_names();
        let networks = names(&["bridge", "k3d-quayside", "host"]);
        assert_eq!(missing(&s, &containers, &volumes, &networks), Missing::default(), "nothing's gone");

        // `docker network prune` takes a stopped cluster's network and nothing else.
        let pruned = missing(&s, &containers, &volumes, &names(&["bridge", "host"]));
        assert_eq!(pruned, Missing { containers: vec![], volumes: vec![], network: true });

        // `docker volume rm` of a volume a container no longer holds, or Podman's `volume rm -f`.
        let volume = missing(&s, &containers[1..], &volumes[2..], &networks);
        assert_eq!(volume.containers, ["k3d-quayside-server-0"]);
        assert_eq!(volume.volumes, ["k3d-quayside-server-0-data", "k3d-quayside-server-0-node"]);
        assert!(!volume.network);
    }

    /// On Podman a node got a new address each time it started, and k3s stopped as it started when
    /// its node's address in the cluster wasn't the container's, so a stopped cluster never came back.
    #[test]
    fn a_node_starts_on_the_same_address_every_time() {
        let nodes = spec(2).nodes();
        let steps = |running: &[String]| -> Vec<(String, bool)> {
            pin_steps("k3d-quayside", "10.89.0.0/24", &nodes, running).iter().map(|s| (s.args.join(" "), s.may_fail)).collect()
        };
        let first = steps(&[]);
        assert_eq!(
            first,
            [
                ("network disconnect --force k3d-quayside k3d-quayside-server-0".into(), true),
                ("network connect --ip 10.89.0.3 k3d-quayside k3d-quayside-server-0".into(), false),
                ("network disconnect --force k3d-quayside k3d-quayside-agent-0".into(), true),
                ("network connect --ip 10.89.0.4 k3d-quayside k3d-quayside-agent-0".into(), false),
                ("network disconnect --force k3d-quayside k3d-quayside-agent-1".into(), true),
                ("network connect --ip 10.89.0.5 k3d-quayside k3d-quayside-agent-1".into(), false),
            ],
            "the addresses k3d made them on: its tools node took .2"
        );
        assert_eq!(steps(&[]), first, "the next start pins them to the same addresses");

        // A node that runs keeps its address and its connection; the others keep theirs.
        let partial = steps(&["k3d-quayside-server-0".into()]);
        assert_eq!(partial, first[2..], "agent-0 still gets .4");

        assert_eq!(node_address("10.88.0.0/16", 1), Some(Ipv4Addr::new(10, 88, 0, 4)));
        assert_eq!(node_address("10.89.7.130/24", 0), Some(Ipv4Addr::new(10, 89, 7, 3)), "the subnet's, whatever address names it");
        assert_eq!(node_address("10.89.0.0/30", 0), None, "no room before the broadcast address");
        assert_eq!(node_address("fd00::/64", 0), None);
        assert!(pin_steps("k3d-quayside", "not a subnet", &nodes, &[]).is_empty(), "left on whatever address Podman gives");
    }
}
