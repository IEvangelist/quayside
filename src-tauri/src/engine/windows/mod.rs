//! Windows containers: Docker's own Windows engine (`dockerd.exe`), installed as a Windows service
//! of Quayside's own and driven with Docker's CLI. It listens on `\\.\pipe\quayside_windows_engine`
//! and never on `docker_engine`, keeps its images and containers in a folder of its own, and runs
//! beside the Linux engines, so moving between Linux and Windows containers in Quayside is a
//! switch of view, not a restart of the daemon in another mode.
//!
//! Setup (`setup`) checks this PC, downloads Docker's pinned Windows zip into Quayside's tools
//! folder and checks it, then, behind one administrator prompt, turns on Windows' Containers
//! feature (and Hyper-V, if asked), copies the engine into Program Files, where only
//! administrators can change it, and registers the service. The service starts only when Quayside
//! needs it, and your account may start and stop it and use its pipe, so nothing after setup asks
//! for administrator rights again.
//!
//! Every account on a PC shares pipe names, and the service rests stopped, so another account can
//! serve a pipe by the engine's name. Quayside trusts the pipe only while the service's own process
//! serves it, running as SYSTEM (`trusted_server`): detection, each connection of the Docker API
//! endpoint (`verify`) and Resource saver's wake all check, and anything else holding the name is
//! shown with who it is and sent nothing.

pub mod host;
pub mod images;
pub mod setup;

#[cfg(test)]
pub(crate) mod live;
#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{
    Detection, cli,
    error::{EngineError, EngineResult},
    model::*,
    strings,
};
use crate::features::FeatureId;

/// The service's name, which `sc.exe` and the Services app show.
pub const SERVICE: &str = "quayside-windows-engine";
/// What a stopped engine reads as.
pub const SERVICE_LABEL: &str = "Quayside's Windows engine service";
/// The pipe the engine listens on. Docker Desktop's is `docker_engine`, which this never takes.
pub const PIPE: &str = r"\\.\pipe\quayside_windows_engine";
/// The oldest engine version Quayside reads; setup installs a newer, pinned one.
pub const MINIMUM_VERSION: &str = "25.0.0";
/// What a stopped or missing engine says to do next.
pub const SETUP_REASON: &str = "Set up turns on Windows' Containers feature and installs Docker's Windows engine as a service.";
pub const RESTART_REASON: &str = "Restart Windows to finish turning on its Containers feature.";
/// Why BuildKit's features aren't there: Docker's Windows engine builds with its classic builder.
pub const CLASSIC_BUILDER: &str = "Docker's Windows engine builds with its classic builder, which has no BuildKit: no build secrets, other platforms, cache options, builders, Bake or build history.";
/// Its build cache is images, as the classic builder keeps it.
pub const CLASSIC_CACHE: &str = "Docker's Windows engine keeps cached build steps as images. Removing unused images clears them.";
/// Why browsing and copying volumes, save points and network traces don't run: each runs BusyBox.
pub const NO_LINUX_HELPER: &str = "Quayside does this with BusyBox, a small Linux image, which Windows containers can't run.";
/// How long the engine may take to answer after its service starts.
pub const START_LIMIT: Duration = Duration::from_secs(60);

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where Quayside keeps the engine's record and its copies of Docker's programs.
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

pub fn data_dir() -> Option<&'static Path> {
    DATA_DIR.get().map(PathBuf::as_path)
}

/// Whether Windows containers show in Quayside now: on Windows, with their Labs flag on.
pub fn listed() -> bool {
    cfg!(windows) && crate::features::enabled(FeatureId::WindowsContainers)
}

/// Refuses work for Windows containers while their flag is off, with what Labs says.
pub fn check_on() -> EngineResult<()> {
    if listed() { Ok(()) } else { Err(EngineError::Unsupported(crate::features::refusal(FeatureId::WindowsContainers))) }
}

/// Quayside's verified copies of Docker's Windows programs: `docker.exe`, which Quayside drives the
/// engine with, and the engine's own two, which setup copies into Program Files.
pub fn tools_dir(data_dir: &Path) -> PathBuf {
    crate::security::tools_dir(data_dir).join("windows-engine")
}

/// The docker CLI Quayside drives the engine with, once setup has fetched it.
pub fn cli_path(data_dir: &Path) -> Option<PathBuf> {
    Some(tools_dir(data_dir).join("docker.exe")).filter(|p| p.is_file())
}

fn known_folder(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(fallback))
}

/// Where the service's programs live: under Program Files, which only administrators can change.
/// A service that runs as SYSTEM must never run a program your own account could replace.
pub fn program_dir() -> PathBuf {
    known_folder("ProgramFiles", r"C:\Program Files").join("Quayside Windows Engine")
}

/// Where the engine keeps its images, containers and volumes. Docker Desktop's Windows engine
/// keeps its own in `C:\ProgramData\docker`, which this never touches.
pub fn data_root() -> PathBuf {
    known_folder("ProgramData", r"C:\ProgramData").join("Quayside Windows Engine")
}

/// The `docker` arguments that reach the engine.
pub fn docker_prefix() -> Vec<String> {
    vec!["--host".into(), crate::dockerapi::docker_host(PIPE)]
}

/// What setup did, kept in the data folder as `windows-engine.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    /// The engine version setup installed.
    pub version: String,
    /// The SHA-256 of the `dockerd.exe` it copied into Program Files.
    pub dockerd_sha256: String,
    pub program_dir: String,
    pub data_root: String,
    /// The account given the engine's pipe and the right to start and stop it.
    pub account: String,
    /// Setup turned on a Windows feature that needs a restart, which hadn't happened yet.
    pub restart_pending: bool,
    /// Setup turned on Hyper-V too.
    pub hyperv: bool,
    /// When setup finished, in Unix seconds.
    pub installed_at: u64,
}

pub const RECORD_FILE: &str = "windows-engine.json";

impl Record {
    pub fn load(data_dir: &Path) -> Record {
        crate::persist::load_json(&data_dir.join(RECORD_FILE)).unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> EngineResult<()> {
        crate::persist::write_json(&data_dir.join(RECORD_FILE), self)
            .map_err(|e| EngineError::Io(format!("Quayside couldn't save the Windows engine's record: {e}")))
    }

    pub fn installed(&self) -> bool {
        !self.version.is_empty()
    }
}

/// Whether Windows still has a restart waiting from servicing: its Component Based Servicing
/// `RebootPending` key, which anyone can read.
#[cfg(windows)]
pub fn reboot_pending() -> bool {
    windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending").is_ok()
}

#[cfg(not(windows))]
pub fn reboot_pending() -> bool {
    false
}

/// Whether the service is registered, from its key in the registry: no process, no rights needed.
#[cfg(windows)]
pub fn registered() -> bool {
    windows_registry::LOCAL_MACHINE.open(format!(r"SYSTEM\CurrentControlSet\Services\{SERVICE}")).and_then(|k| k.get_u32("Start")).is_ok()
}

#[cfg(not(windows))]
pub fn registered() -> bool {
    false
}

/// Whether the engine's pipe is there, and whether this account may open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pipe {
    /// Served by the engine's service: its own process, running as SYSTEM or an administrator.
    Open,
    Missing,
    /// It's there, but this account may not use it: another account set the engine up.
    Denied,
    /// Something other than the engine's service holds the name, said as a sentence starts ("Another
    /// account on this computer (PC\eve)"). Every account on a PC shares pipe names, so another
    /// can serve this one while the service rests and receive what Docker clients send; Quayside
    /// sends it nothing.
    Taken(String),
}

/// Who may serve the engine's pipe: its service's process (`service`, as Windows' service manager
/// says, while it runs), running as SYSTEM, which its token's user says when this account may read
/// it, or the pipe's owner (SYSTEM, or the Administrators group for an elevated administrator)
/// when it may not.
pub fn trusted_server(server: Option<u32>, service: Option<u32>, user: Option<&str>, owner: Option<&str>) -> bool {
    let elevated = |sid: &str| sid == "S-1-5-18" || sid == "S-1-5-32-544";
    matches!((server, service), (Some(s), Some(p)) if s == p && p != 0) && (user.is_some_and(elevated) || owner.is_some_and(elevated))
}

/// What a client is told when something else holds the engine's pipe name.
pub fn taken_reason(who: &str) -> String {
    format!(
        "{who} holds {PIPE}, the pipe Quayside's Windows engine listens on, so Quayside sends it nothing. Close that program or sign that account out, then start the engine."
    )
}

/// Whether `path` names the engine's pipe, however its slashes and case are written.
pub fn is_engine_pipe(path: &str) -> bool {
    path.replace('/', "\\").eq_ignore_ascii_case(PIPE)
}

/// The service's process while it runs, from Windows' service manager. Setup lets this account
/// read the service's status.
#[cfg(windows)]
pub fn service_pid() -> Option<u32> {
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS,
        SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
    };
    let name: Vec<u16> = SERVICE.encode_utf16().chain(Some(0)).collect();
    // SAFETY: null names the local computer's active database; the handle is closed below.
    let manager = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return None;
    }
    // SAFETY: OpenServiceW takes the open manager and a NUL-terminated name; the handle is closed below.
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_STATUS) };
    // SAFETY: SERVICE_STATUS_PROCESS is plain integers, for which all zeros is a valid value.
    let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut needed = 0u32;
    // SAFETY: `status` is a SERVICE_STATUS_PROCESS and its size is the size passed.
    let ok = !service.is_null()
        && unsafe {
            QueryServiceStatusEx(
                service,
                SC_STATUS_PROCESS_INFO,
                (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
                size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            )
        } != 0;
    // SAFETY: each handle came from a successful Open* call and is closed once.
    unsafe {
        if !service.is_null() {
            CloseServiceHandle(service);
        }
        CloseServiceHandle(manager);
    }
    (ok && status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0).then_some(status.dwProcessId)
}

#[cfg(not(windows))]
pub fn service_pid() -> Option<u32> {
    None
}

/// Checks who serves a connection to the engine's pipe, through the connection itself: the
/// service's own process, as `trusted_server` says, or the error names who holds it and nothing
/// is sent.
#[cfg(windows)]
pub fn verify(client: &tokio::net::windows::named_pipe::NamedPipeClient) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    let server = crate::mcp::pipe::server_of(client.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE);
    judge(server).map_err(|who| taken_reason(&who))
}

/// Whether the engine's service serves this pipe, or who does instead.
#[cfg(windows)]
fn judge(server: crate::mcp::pipe::PipeServer) -> Result<(), String> {
    let user = server.pid.and_then(|pid| crate::mcp::pipe::sid_of_pid(pid).ok());
    if trusted_server(server.pid, service_pid(), user.as_deref(), server.owner.as_deref()) {
        return Ok(());
    }
    use crate::dockerapi::holder;
    let me = holder::Me::current().unwrap_or(holder::Me { user: String::new(), pid: std::process::id(), level: 0 });
    let who = match server.pid {
        Some(pid) if pid == me.pid => "Quayside itself".to_string(),
        pid => holder::describe(&holder::Windows, &me, pid, server.owner).who(),
    };
    Err(who)
}

/// Opens the pipe as a client and closes it again, without sending anything, and checks who
/// serves it (`trusted_server`).
pub async fn pipe() -> Pipe {
    pipe_named(PIPE).await
}

/// `pipe` for a pipe by `name`: the engine's, or a stand-in's in tests.
pub async fn pipe_named(name: &str) -> Pipe {
    #[cfg(windows)]
    {
        let name = name.to_string();
        let peeked = tokio::task::spawn_blocking(move || match crate::mcp::pipe::peek(&name) {
            Ok(server) => match judge(server) {
                Ok(()) => Pipe::Open,
                Err(who) => Pipe::Taken(who),
            },
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Pipe::Denied,
            Err(_) => Pipe::Missing,
        })
        .await;
        peeked.unwrap_or(Pipe::Missing)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Pipe::Missing
    }
}

/// The engine's state from what Quayside knows without starting anything: the PC, setup's record,
/// the service's registration, its pipe, and the engine's answer to `docker version` when the pipe
/// is open.
pub fn state(record: &Record, registered: bool, has_cli: bool, restart_waiting: bool, pipe: Pipe, version: Option<(&str, &str)>) -> EngineState {
    let pinned = crate::dockertools::windows_engine_version().to_string();
    let installed = if record.version.is_empty() { pinned.clone() } else { record.version.clone() };
    if record.restart_pending && restart_waiting {
        return EngineState::SetupRequired { version: installed, reason: RESTART_REASON.into() };
    }
    if !registered || !has_cli {
        return EngineState::SetupRequired { version: pinned, reason: SETUP_REASON.into() };
    }
    match pipe {
        Pipe::Missing => EngineState::Stopped { version: installed, machine: SERVICE_LABEL.into() },
        Pipe::Denied => EngineState::Unreachable {
            version: Some(installed),
            reason: "The Windows engine belongs to another account on this PC. Set it up again from this account to use it here.".into(),
        },
        Pipe::Taken(who) => EngineState::Unreachable { version: Some(installed), reason: taken_reason(&who) },
        Pipe::Open => match version.and_then(|(stdout, stderr)| super::docker::version_state(stdout, stderr)) {
            Some(EngineState::Ready { version }) => EngineState::Ready { version },
            Some(other) => other,
            None => EngineState::Unreachable { version: Some(installed), reason: "Docker's Windows engine didn't report its version.".into() },
        },
    }
}

pub async fn detect() -> Detection {
    let kind = EngineKind::WindowsContainers;
    let without = |state| Detection { kind, exe: None, prefix: Vec::new(), state, notes: Vec::new() };
    if !listed() {
        return without(EngineState::Unreachable { version: None, reason: crate::features::refusal(FeatureId::WindowsContainers) });
    }
    if let Some(reason) = host::blocker(&host::facts()) {
        return without(EngineState::Unreachable { version: None, reason });
    }
    let Some(dir) = data_dir() else {
        return without(EngineState::Unreachable { version: None, reason: "Quayside's data folder isn't set.".into() });
    };
    let record = Record::load(dir);
    let cli = cli_path(dir);
    let registered = registered();
    let mut pipe = Pipe::Missing;
    let mut answer = None;
    if registered && cli.is_some() {
        pipe = self::pipe().await;
        if let (Pipe::Open, Some(exe)) = (&pipe, cli.as_ref()) {
            let mut args = docker_prefix();
            args.extend(strings(&["version", "--format", "{{json .}}"]));
            answer = cli::capture(exe, &args, Duration::from_secs(20)).await.ok().map(|o| (o.stdout, o.stderr));
        }
    }
    let state = state(&record, registered, cli.is_some(), reboot_pending(), pipe, answer.as_ref().map(|(o, e)| (o.as_str(), e.as_str())));
    // A restart came and went: the record stops saying one is needed.
    if record.restart_pending && !matches!(&state, EngineState::SetupRequired { reason, .. } if reason == RESTART_REASON) {
        let _ = Record { restart_pending: false, ..record.clone() }.save(dir);
    }
    match cli {
        Some(exe) if registered => Detection { kind, exe: Some(exe), prefix: docker_prefix(), state, notes: Vec::new() },
        _ => without(state),
    }
}

/// `sc.exe`, which starts and stops services and says how through its exit code.
fn sc() -> EngineResult<PathBuf> {
    cli::find_executable("sc", &[r"C:\Windows\System32\sc.exe"]).ok_or_else(|| EngineError::Unsupported("Windows' sc.exe isn't available.".into()))
}

/// What `sc.exe start` or `sc.exe stop` exited with, as the outcome. Its exit code is the Windows
/// error, which reads the same in every language.
pub fn service_outcome(start: bool, code: Option<i32>, output: &str) -> EngineResult<()> {
    match code {
        Some(0) => Ok(()),
        // Already running, or already stopped.
        Some(1056) if start => Ok(()),
        Some(1062) if !start => Ok(()),
        Some(5) => Err(EngineError::Command {
            message: format!(
                "Windows didn't let your account {} the engine's service. Set up Windows containers again to give it that right.",
                if start { "start" } else { "stop" }
            ),
            detail: Some(output.trim().to_string()).filter(|d| !d.is_empty()),
        }),
        Some(1058) => Err(EngineError::Command {
            message: "The engine's service is turned off in Windows' Services app. Turn it back on there, or set it up again.".into(),
            detail: None,
        }),
        Some(1060) => Err(EngineError::NotReady { engine: EngineKind::WindowsContainers.display_name().into(), detail: SETUP_REASON.into() }),
        code => Err(EngineError::Command {
            message: format!("Windows couldn't {} the engine's service.", if start { "start" } else { "stop" }),
            detail: Some(format!("sc.exe exited with {}. {}", code.map_or_else(|| "no code".to_string(), |c| c.to_string()), output.trim())),
        }),
    }
}

/// Starts the service and waits until the engine answers on its pipe. Something else holding the
/// pipe's name keeps the engine from starting, so that's said at once, and nothing is sent to it.
pub async fn start() -> EngineResult<()> {
    if let Pipe::Taken(who) = pipe().await {
        return Err(EngineError::NotReady { engine: EngineKind::WindowsContainers.display_name().into(), detail: taken_reason(&who) });
    }
    let (out, code) = cli::capture_with_code(&sc()?, &strings(&["start", SERVICE]), Duration::from_secs(30)).await?;
    service_outcome(true, code, &format!("{}\n{}", out.stdout, out.stderr))?;
    wait_until_answers(START_LIMIT).await
}

/// Stops the service; its running containers stop with it. Done once its process has gone.
pub async fn stop() -> EngineResult<()> {
    let (out, code) = cli::capture_with_code(&sc()?, &strings(&["stop", SERVICE]), Duration::from_secs(30)).await?;
    service_outcome(false, code, &format!("{}\n{}", out.stdout, out.stderr))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while service_pid().is_some() || pipe().await == Pipe::Open {
        if Instant::now() > deadline {
            return Err(EngineError::Timeout(60));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(())
}

/// Stops and starts the service again.
pub async fn restart() -> EngineResult<()> {
    stop().await?;
    start().await
}

/// Waits until the engine answers `docker version` on its pipe. Something else holding the pipe's
/// name ends the wait at once, with who it is.
pub async fn wait_until_answers(limit: Duration) -> EngineResult<()> {
    let deadline = Instant::now() + limit;
    loop {
        if let Pipe::Taken(who) = pipe().await {
            return Err(EngineError::NotReady { engine: EngineKind::WindowsContainers.display_name().into(), detail: taken_reason(&who) });
        }
        let detection = detect().await;
        match &detection.state {
            EngineState::Ready { .. } => return Ok(()),
            _ if Instant::now() > deadline => {
                return Err(EngineError::NotReady {
                    engine: EngineKind::WindowsContainers.display_name().into(),
                    detail: format!(
                        "The engine's service started but didn't answer within {} seconds. Windows' Event Viewer lists what it said under Windows Logs > Application, source {SERVICE}.",
                        limit.as_secs()
                    ),
                });
            }
            _ => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
}

/// What Windows containers can't do that the Linux engines can, said once here for every screen.
pub fn unsupported(feature: &str) -> Option<&'static str> {
    Some(match feature {
        "containers.pause" => "Windows containers pause only with Hyper-V isolation, and Quayside pauses none of them yet. Stop the container instead.",
        "builds.cache" => CLASSIC_CACHE,
        "builds.secrets"
        | "builds.platforms"
        | "builds.builders"
        | "builds.bake"
        | "builds.history"
        | "builds.cache.local"
        | "builds.cache.registry"
        | "builds.cache.inline" => CLASSIC_BUILDER,
        "containers.debug.toolbox" => "The debug toolbox is a Linux image, so it can't join a Windows container's processes.",
        "containers.debug.copy" => {
            "Copy In adds BusyBox, a Linux program, which can't run in a Windows container. Windows images have cmd or PowerShell already."
        }
        _ => return None,
    })
}
