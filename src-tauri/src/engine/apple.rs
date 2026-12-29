//! Apple's `container` (github.com/apple/container), which runs each Linux container in its own
//! lightweight VM on a Mac with Apple silicon. It has no Docker daemon, so Quayside answers
//! Docker's API for it (`dockerapi::apple`) on a private socket and drives it there with its
//! pinned `docker` CLI: every screen works as it does on Docker Engine.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use serde_json::Value;

use super::{
    Detection, cli,
    error::{EngineError, EngineResult},
    model::*,
    parse::{parse_version, version_at_least},
    strings,
};

pub const MINIMUM_VERSION: &str = "1.8.0";
pub const INSTALL_URL: &str = "https://github.com/apple/container/releases";
/// What a stopped engine reads as: Apple's services, which `container system start` starts.
pub const SERVICES: &str = "Apple's container services";

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where Quayside keeps the `docker` CLI it drives Apple's containers with.
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

/// Apple's CLI, which its installer puts in `/usr/local/bin`.
pub fn cli() -> Option<PathBuf> {
    cli::find_executable("container", &["/usr/local/bin/container"])
}

/// Quayside's socket that answers for Apple's containers.
pub fn socket_path() -> PathBuf {
    let name = if cfg!(debug_assertions) { "apple-debug.sock" } else { "apple.sock" };
    #[cfg(unix)]
    {
        crate::mcp::pipe::private_path(name)
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(format!(r"\\.\pipe\quayside-{name}"))
    }
}

/// The `docker` arguments that reach Apple's containers through Quayside's socket.
pub fn docker_prefix() -> Vec<String> {
    vec!["--host".into(), crate::dockerapi::docker_host(&socket_path().display().to_string())]
}

fn docker_cli(data_dir: Option<&Path>) -> Option<PathBuf> {
    crate::dockertools::cli_path(data_dir?)
}

/// `container system status --format json`'s version, or `container --version`'s.
pub fn read_version(status: &str, version_text: &str) -> Option<String> {
    let from_status = serde_json::from_str::<Value>(status.trim())
        .ok()
        .and_then(|v| v.pointer("/server/version").or_else(|| v.pointer("/client/version")).and_then(Value::as_str).and_then(parse_version));
    from_status.or_else(|| parse_version(version_text))
}

/// The engine's state from what Apple's CLI printed, and whether Quayside has its `docker` CLI.
pub fn state(status: &str, version_text: &str, docker_ready: bool) -> EngineState {
    let Some(version) = read_version(status, version_text) else {
        return EngineState::Unreachable { version: None, reason: "Apple's container CLI didn't report its version.".into() };
    };
    if !version_at_least(&version, MINIMUM_VERSION) {
        return EngineState::Outdated { version, minimum: MINIMUM_VERSION.into() };
    }
    let running = serde_json::from_str::<Value>(status.trim())
        .ok()
        .and_then(|v| v.get("status").and_then(Value::as_str).map(|s| s.eq_ignore_ascii_case("running")))
        .unwrap_or(false);
    if !running {
        return EngineState::Stopped { version, machine: SERVICES.into() };
    }
    if !docker_ready {
        return EngineState::SetupRequired {
            version,
            reason: "Quayside drives Apple's containers with its own copy of the docker CLI. Set up downloads it (about 40 MB).".into(),
        };
    }
    EngineState::Ready { version }
}

pub async fn detect() -> Detection {
    let kind = EngineKind::Apple;
    let container = cli().filter(|_| EngineKind::HERE.contains(&kind));
    let Some(container) = container else {
        return Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() };
    };
    // Output of a failed command isn't read as status or version; the failure is the reason.
    let status = cli::capture(&container, &strings(&["system", "status", "--format", "json"]), Duration::from_secs(15))
        .await
        .ok()
        .filter(|c| c.success)
        .map(|c| c.stdout)
        .unwrap_or_default();
    let (version_text, version_error) = if read_version(&status, "").is_some() {
        (String::new(), None)
    } else {
        match cli::capture(&container, &strings(&["--version"]), Duration::from_secs(15)).await {
            Ok(c) if c.success => (c.stdout, None),
            Ok(c) => (String::new(), Some(cli::command_error(&c.stderr, &c.stdout).to_string())),
            Err(e) => (String::new(), Some(e.to_string())),
        }
    };
    let mut docker = docker_cli(DATA_DIR.get().map(PathBuf::as_path));
    // Quayside's docker CLI runs every command here, so it's checked, as `programs` says, before it
    // runs; one found changed is deleted, and Set up downloads it again.
    let mut changed = None;
    if let Some(cli) = &docker
        && let Err(e) = crate::programs::check(cli).await
    {
        changed = Some(e.to_string());
        docker = None;
    }
    let mut state = state(&status, &version_text, docker.is_some());
    if let (EngineState::Unreachable { reason, .. }, Some(error)) = (&mut state, version_error) {
        *reason = error;
    }
    if let (EngineState::SetupRequired { reason, .. }, Some(changed)) = (&mut state, changed) {
        *reason = changed;
    }
    // Until Quayside has its docker CLI, the backend is Apple's own CLI, which only starts and sets up.
    let (exe, prefix) = match docker {
        Some(docker) => (docker, docker_prefix()),
        None => (container, Vec::new()),
    };
    Detection { kind, exe: Some(exe), prefix, state, notes: Vec::new() }
}

/// Starts Apple's services, installing the Linux kernel they boot on first use.
pub fn start_command() -> EngineResult<(PathBuf, Vec<String>)> {
    let exe = cli().ok_or_else(|| EngineError::NotReady { engine: EngineKind::Apple.display_name().into(), detail: "Apple's container CLI isn't installed.".into() })?;
    Ok((exe, strings(&["system", "start", "--enable-kernel-install"])))
}

/// Stops and starts Apple's services. Running containers stop.
pub async fn restart() -> EngineResult<()> {
    let (exe, start) = start_command()?;
    let _ = cli::run(&exe, &strings(&["system", "stop"]), super::ACTION_TIMEOUT).await;
    cli::run(&exe, &start, super::ACTION_TIMEOUT).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = include_str!("../../tests/fixtures/apple-container/1.8.0/system-status.json");

    #[test]
    fn running_services_are_ready_once_quayside_has_its_docker_cli() {
        assert_eq!(state(STATUS, "", true), EngineState::Ready { version: "1.8.0".into() });
        assert!(matches!(state(STATUS, "", false), EngineState::SetupRequired { version, .. } if version == "1.8.0"));
    }

    #[test]
    fn stopped_services_offer_to_start_and_old_releases_say_what_is_needed() {
        let stopped = "Error: apiserver is not running";
        assert_eq!(state(stopped, "container CLI version 1.8.0 (build: release, commit: 762220b)", true), EngineState::Stopped { version: "1.8.0".into(), machine: SERVICES.into() });
        assert_eq!(state(stopped, "container CLI version 0.6.0 (build: release)", true), EngineState::Outdated { version: "0.6.0".into(), minimum: MINIMUM_VERSION.into() });
        assert!(matches!(state("", "", true), EngineState::Unreachable { .. }));
    }

    #[test]
    fn a_status_in_capitals_still_reads_as_running() {
        let status = STATUS.replace("\"running\"", "\"Running\"");
        assert_ne!(status, STATUS, "the fixture has a running status");
        assert_eq!(state(&status, "", true), EngineState::Ready { version: "1.8.0".into() });
    }
}
