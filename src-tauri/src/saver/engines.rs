//! How each engine rests and wakes, or why it doesn't:
//!
//! - Docker Engine in a WSL distro: Quayside lets the distro go, then stops it with
//!   `wsl --terminate`, but only when nothing else runs in it, such as a terminal or an editor's
//!   server. Waking starts the distro and the Docker service, as Start does.
//! - A Podman machine: `podman machine stop` and `podman machine start`.
//! - Apple's containers: `container system stop` and `container system start`.
//! - Windows containers: Quayside's Windows engine service stops and starts, which setup let your
//!   account do without an administrator.
//! - WSL Containers stops its own session after `idleTimeout` seconds without use. Quayside only
//!   lets go of it (its event stream and ready Docker API connections), so that timeout can run.
//! - Docker Engine behind a context, native Docker and Podman on Linux, and remote engines don't
//!   rest: something else runs them.

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::AppHandle;

use crate::engine::{
    ACTION_TIMEOUT, Backend, cli,
    error::{EngineError, EngineResult},
    model::EngineKind,
    strings,
};

/// WSL Containers' own default, from its settings documentation.
pub const WSLC_IDLE_SECONDS: u32 = 30;
/// How long waking may take before Quayside gives up on it.
pub const WAKE_LIMIT: Duration = Duration::from_secs(60);
/// What waking should take, from the spec: a WSL distro and a Podman machine or Apple's services.
pub const DISTRO_BUDGET: Duration = Duration::from_secs(5);
pub const MACHINE_BUDGET: Duration = Duration::from_secs(15);
/// Windows containers' service starts its daemon on Windows itself, with no VM to boot.
pub const SERVICE_BUDGET: Duration = Duration::from_secs(10);

/// How an engine rests, or why it doesn't.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Plan {
    /// Docker Engine in this WSL distro.
    Distro { distro: String },
    /// A Podman machine.
    Machine,
    /// Apple's container services.
    Apple,
    /// Quayside's Windows engine service.
    Service,
    /// WSL Containers, which stops its session after this many seconds once Quayside lets go.
    Release { idle_seconds: u32 },
    /// Never rests, and why.
    Never { reason: String },
}

impl Plan {
    pub fn rests(&self) -> bool {
        !matches!(self, Plan::Never { .. })
    }

    /// What resting does, in a few words, for Settings and the docs.
    pub fn how(&self) -> String {
        match self {
            Plan::Distro { distro } if distro.is_empty() => "Stops its WSL distro when nothing else runs in it".into(),
            Plan::Distro { distro } => format!("Stops its WSL distro, {distro}, when nothing else runs in it"),
            Plan::Machine => "Stops the Podman machine".into(),
            Plan::Apple => "Stops Apple's container services".into(),
            Plan::Service => "Stops Quayside's Windows engine service, which your account may start again without an administrator".into(),
            Plan::Release { idle_seconds } => format!("Lets go of its session, which WSL Containers stops after {} idle", seconds_text(*idle_seconds)),
            Plan::Never { reason } => reason.clone(),
        }
    }

    /// What waking should take at most.
    pub fn budget(&self) -> Option<Duration> {
        match self {
            Plan::Distro { .. } => Some(DISTRO_BUDGET),
            Plan::Machine | Plan::Apple => Some(MACHINE_BUDGET),
            Plan::Service => Some(SERVICE_BUDGET),
            Plan::Release { .. } | Plan::Never { .. } => None,
        }
    }
}

pub fn seconds_text(seconds: u32) -> String {
    match seconds {
        1 => "1 second".into(),
        s if s < 120 => format!("{s} seconds"),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// WSL Containers' `idleTimeout` from its settings file, or its default.
pub fn wslc_idle_seconds() -> u32 {
    crate::engine::resources::wslc_settings_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| crate::engine::resources::read_wslc_settings(&text).idle_seconds)
        .filter(|s| *s > 0)
        .unwrap_or(WSLC_IDLE_SECONDS)
}

/// How the engine `backend` reaches rests.
pub fn plan(backend: &Backend) -> Plan {
    if let Some(remote) = backend.remote() {
        return Plan::Never { reason: format!("{} runs on {}, which looks after it", remote.name, remote.host) };
    }
    match backend.kind {
        EngineKind::Wslc => Plan::Release { idle_seconds: wslc_idle_seconds() },
        EngineKind::Docker => match crate::engine::wsl::distro_of(&backend.prefix) {
            Some(distro) => Plan::Distro { distro: distro.to_string() },
            None => Plan::Never { reason: docker_elsewhere().into() },
        },
        EngineKind::Podman if crate::engine::PODMAN_NATIVE => {
            Plan::Never { reason: "Podman runs containers directly on this computer, with no machine to stop".into() }
        }
        EngineKind::Podman => Plan::Machine,
        EngineKind::Apple => Plan::Apple,
        EngineKind::WindowsContainers => Plan::Service,
    }
}

/// How an engine of this kind rests here, before Quayside has found it.
pub fn plan_for_kind(kind: EngineKind) -> Plan {
    match kind {
        EngineKind::Wslc => Plan::Release { idle_seconds: wslc_idle_seconds() },
        EngineKind::Docker if cfg!(windows) => Plan::Distro { distro: String::new() },
        EngineKind::Docker => Plan::Never { reason: docker_elsewhere().into() },
        EngineKind::Podman if crate::engine::PODMAN_NATIVE => {
            Plan::Never { reason: "Podman runs containers directly on this computer, with no machine to stop".into() }
        }
        EngineKind::Podman => Plan::Machine,
        EngineKind::Apple => Plan::Apple,
        EngineKind::WindowsContainers => Plan::Service,
    }
}

const fn docker_elsewhere() -> &'static str {
    if cfg!(windows) {
        "This Docker Engine runs outside a WSL distro, in Docker Desktop or behind a docker context, which looks after it"
    } else if cfg!(target_os = "macos") {
        "Docker Engine runs in Colima, Docker Desktop or OrbStack, which stop it themselves"
    } else {
        "Docker Engine runs as a service on this computer"
    }
}

/// What resting did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rested {
    /// Memory the engine's processes held just before it stopped, when Quayside could read it.
    pub freed_bytes: Option<u64>,
    /// The Podman machine it stopped, which waking starts again.
    pub machine: Option<String>,
}

/// Why an engine didn't rest this time, when nothing went wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct Skip(pub String);

/// Reads how many WSL sessions run something in a distro, and the memory its processes hold. WSL
/// runs each session under a relay process named `Relay(<pid>)`, the probe's own included. A relay
/// also adopts a daemon its session started, so one whose only children are `dockerd` belongs to
/// Docker Engine started without systemd (`service docker start`), after its `wsl.exe` exited; it
/// isn't counted. Any other child, such as a shell or a program left running with `nohup`, is.
pub const PROBE: &str = r#"p=$(getconf PAGESIZE 2>/dev/null || echo 4096); m=0; relays=" "; busy=" "
for d in /proc/[0-9]*; do
  read -r c 2>/dev/null < "$d/comm" || continue
  read -r _ r _ 2>/dev/null < "$d/statm" && m=$((m+r))
  pp=0; while read -r k v _; do [ "$k" = PPid: ] && { pp=$v; break; }; done 2>/dev/null < "$d/status"
  case "$c" in Relay\(*) relays="$relays${d#/proc/} ";; dockerd) ;; *) busy="$busy$pp ";; esac
done
s=0; for r in $relays; do case "$busy" in *" $r "*) s=$((s+1));; esac; done
echo "$s $((m*p))""#;

/// The memory the processes of a Podman machine or Apple's VM hold, in bytes.
const MEMORY: &str = r#"p=$(getconf PAGESIZE 2>/dev/null || echo 4096); m=0
for d in /proc/[0-9]*; do read -r _ r _ 2>/dev/null < "$d/statm" && m=$((m+r)); done
echo "$((m*p))""#;

/// `PROBE`'s answer: sessions other than the probe's own, and bytes.
pub fn read_probe(out: &str) -> Option<(u32, u64)> {
    let line = out.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let mut parts = line.split_whitespace();
    let sessions: u32 = parts.next()?.parse().ok()?;
    let bytes: u64 = parts.next()?.parse().ok()?;
    // Zero relays means WSL names them differently here, so nothing can be told about the others.
    (sessions > 0).then(|| (sessions - 1, bytes))
}

fn as_root(distro: &str, script: &str) -> Vec<String> {
    strings(&["-d", distro, "-u", "root", "--exec", "sh", "-c", script])
}

async fn probe_distro(wsl: &std::path::Path, distro: &str) -> EngineResult<(u32, u64)> {
    let out = cli::capture(wsl, &as_root(distro, PROBE), Duration::from_secs(20)).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    read_probe(&out.stdout).ok_or_else(|| EngineError::Io(format!("Quayside couldn't tell what else runs in {distro}.")))
}

/// Rests the engine. Its event stream and ready connections are already let go.
pub async fn rest(backend: &Backend, plan: &Plan) -> EngineResult<Result<Rested, Skip>> {
    match plan {
        Plan::Never { reason } => Ok(Err(Skip(format!("{reason}, so it doesn't rest.")))),
        Plan::Release { .. } => Ok(Ok(Rested::default())),
        Plan::Distro { distro } => rest_distro(backend, distro).await,
        Plan::Machine => {
            let name = match machine_in_use(backend).await? {
                Ok(name) => name,
                Err(skip) => return Ok(Err(skip)),
            };
            let freed = machine_memory(backend, &name).await;
            backend.run(strings(&["machine", "stop", &name]), ACTION_TIMEOUT).await?;
            Ok(Ok(Rested { freed_bytes: freed, machine: Some(name) }))
        }
        Plan::Apple => {
            let exe = crate::engine::apple::cli().ok_or_else(|| EngineError::Unsupported("Apple's container CLI isn't installed.".into()))?;
            cli::run(&exe, &strings(&["system", "stop"]), ACTION_TIMEOUT).await?;
            Ok(Ok(Rested::default()))
        }
        Plan::Service => {
            crate::engine::windows::stop().await?;
            Ok(Ok(Rested::default()))
        }
    }
}

async fn rest_distro(backend: &Backend, distro: &str) -> EngineResult<Result<Rested, Skip>> {
    crate::engine::wsl::release(&backend.exe, distro).await;
    // The event stream and ready connections Quayside just closed take a moment to leave.
    let (mut others, mut bytes) = probe_distro(&backend.exe, distro).await?;
    if others > 0 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        (others, bytes) = probe_distro(&backend.exe, distro).await?;
    }
    if others > 0 {
        backend.keep_alive();
        let what = if others == 1 { "another program runs" } else { "other programs run" };
        return Ok(Err(Skip(format!("Quayside left {distro} running because {what} in it, such as a terminal. Docker Engine rests once they close."))));
    }
    let out = cli::capture(&backend.exe, &strings(&["--terminate", distro]), Duration::from_secs(30)).await?;
    if !out.success {
        backend.keep_alive();
        return Err(crate::streams::exit_error(&backend.exe, None, &out.stderr, &out.stdout));
    }
    crate::distros::fastpath::forget(distro);
    Ok(Ok(Rested { freed_bytes: Some(bytes), machine: None }))
}

/// The connection a backend's commands name with `--connection`, as Podman's do when Quayside
/// is told which machine to use.
pub fn connection_of(prefix: &[String]) -> Option<&str> {
    prefix.windows(2).find(|w| w[0] == "--connection" || w[0] == "-c").map(|w| w[1].as_str())
}

/// The machine Quayside's commands reach: the one its connection names, or the only one running.
/// With more than one running, Podman's default connection decides, and Quayside doesn't guess.
async fn machine_in_use(backend: &Backend) -> EngineResult<Result<String, Skip>> {
    if let Some(connection) = connection_of(&backend.prefix) {
        return Ok(Ok(connection.trim_end_matches("-root").to_string()));
    }
    let out = backend.run(strings(&["machine", "list", "--format", "json"]), Duration::from_secs(30)).await?;
    let running: Vec<String> = crate::engine::podman_machines(&out).map_err(EngineError::Io)?.into_iter().filter(|m| m.running).map(|m| m.name).collect();
    match running.as_slice() {
        [] => Err(EngineError::Io("No Podman machine is running.".into())),
        [one] => Ok(Ok(one.clone())),
        _ => Ok(Err(Skip(format!("Podman runs {} machines, so Quayside can't tell which one it uses and left them all running.", running.len())))),
    }
}

async fn machine_memory(backend: &Backend, name: &str) -> Option<u64> {
    let out = backend.run(strings(&["machine", "ssh", name, "sh", "-c", MEMORY]), Duration::from_secs(20)).await.ok()?;
    out.lines().map(str::trim).rfind(|l| !l.is_empty())?.parse().ok()
}

/// Wakes the engine and waits until it answers. `machine` is the Podman machine resting stopped.
/// Exit code of `wake_script` when the distro keeps its data on a disk of its own, which WSL has to
/// attach before Docker Engine can start.
const NEEDS_DISK: i32 = 75;
/// Printed after the container list, so an empty list reads apart from one that wasn't read.
const LISTED: &str = "quayside-listed";

/// Boots the distro, starts Docker Engine and lists its containers in one call, since each `wsl.exe`
/// call costs about half a second. Start's own errors stay on stderr.
fn wake_script() -> String {
    format!(
        "[ -f {conf} ] && exit {NEEDS_DISK}; ({start}) >/dev/null || exit 1; docker ps --all --no-trunc --format '{{{{json .}}}}' 2>/dev/null && echo {LISTED}; exit 0",
        conf = crate::engine::datadisk::CONF,
        start = crate::engine::docker::START_SCRIPT,
    )
}

/// The containers `wake_script` listed as running, paused or restarting, if it got to list them.
pub fn listed(stdout: &str) -> Option<Vec<String>> {
    let end = stdout.lines().position(|l| l.trim() == LISTED)?;
    let list: String = stdout.lines().take(end).collect::<Vec<_>>().join("\n");
    Some(in_use(crate::engine::docker_style_containers(&list)))
}

fn in_use(list: Vec<crate::engine::model::Container>) -> Vec<String> {
    use crate::engine::model::ContainerState;
    list.into_iter().filter(|c| matches!(c.state, ContainerState::Running | ContainerState::Paused | ContainerState::Restarting)).map(|c| c.id).collect()
}

/// Starts the engine again and returns the containers running then, when starting it listed them.
pub async fn wake(app: Option<&AppHandle>, backend: &Backend, plan: &Plan, machine: Option<&str>) -> EngineResult<Option<Vec<String>>> {
    match plan {
        Plan::Never { .. } | Plan::Release { .. } => Ok(None),
        Plan::Distro { distro } => {
            let (out, code) = cli::capture_with_code(&backend.exe, &as_root(distro, &wake_script()), ACTION_TIMEOUT).await?;
            let listed = if code == Some(NEEDS_DISK) {
                backend.before_start().await?;
                let out = cli::capture(&backend.exe, &crate::engine::docker::start_args(distro), ACTION_TIMEOUT).await?;
                if !out.success {
                    return Err(crate::streams::exit_error(&backend.exe, None, &out.stderr, &out.stdout));
                }
                None
            } else if !out.success {
                return Err(crate::streams::exit_error(&backend.exe, None, &out.stderr, &out.stdout));
            } else {
                listed(&out.stdout)
            };
            backend.keep_alive();
            let running = match listed {
                Some(running) => running,
                None => answers(backend).await?,
            };
            if let Some(app) = app {
                crate::distros::engine_changed(app, backend);
            }
            Ok(Some(running))
        }
        Plan::Machine => {
            let name = match machine {
                Some(name) => name.to_string(),
                None => stopped_machine(backend).await?,
            };
            if let Err(e) = backend.run(strings(&["machine", "start", &name]), ACTION_TIMEOUT).await
                && !e.to_string().contains("already running")
            {
                return Err(e);
            }
            answers(backend).await.map(Some)
        }
        Plan::Apple => {
            let (exe, args) = crate::engine::apple::start_command()?;
            cli::run(&exe, &args, ACTION_TIMEOUT).await?;
            answers(backend).await.map(Some)
        }
        Plan::Service => {
            crate::engine::windows::start().await?;
            answers(backend).await.map(Some)
        }
    }
}

/// The machine to start when Quayside doesn't know which one rested: the one its connection names,
/// or the default.
async fn stopped_machine(backend: &Backend) -> EngineResult<String> {
    if let Some(connection) = connection_of(&backend.prefix) {
        return Ok(connection.trim_end_matches("-root").to_string());
    }
    let out = backend.run(strings(&["machine", "list", "--format", "json"]), Duration::from_secs(30)).await?;
    let machines = crate::engine::podman_machines(&out).map_err(EngineError::Io)?;
    let pick = machines.iter().find(|m| m.running).or_else(|| machines.iter().find(|m| m.default)).or(machines.first());
    pick.map(|m| m.name.clone()).ok_or_else(|| EngineError::Io("Podman has no machine to start.".into()))
}

/// Waits until the engine lists its containers, for up to 30 seconds.
async fn answers(backend: &Backend) -> EngineResult<Vec<String>> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match running(backend).await {
            Ok(running) => return Ok(running),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    }
}

/// The containers using the engine now: running, paused or restarting.
pub async fn running(backend: &Backend) -> EngineResult<Vec<String>> {
    Ok(in_use(backend.containers().await?))
}
