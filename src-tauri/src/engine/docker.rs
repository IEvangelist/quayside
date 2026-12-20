use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Detection, cli,
    model::*,
    parse::{parse_version, version_at_least},
    strings,
};

pub const MINIMUM_VERSION: &str = "24.0.0";
const INSTALL_URL: &str = "https://docs.docker.com/engine/install/";
pub const START_HINT: &str = "Start the Docker service where it's installed (for example, `sudo service docker start` in its WSL distro), then check again.";
/// Starts dockerd in a distro, whether it runs systemd or SysV init.
pub const START_SCRIPT: &str = "systemctl start docker 2>/dev/null || service docker start";

static STATE_DIR: OnceLock<PathBuf> = OnceLock::new();
const REMEMBERED_FILE: &str = "docker-wsl.json";

/// Where Quayside remembers the WSL distro Docker Engine was last found in.
pub fn set_state_dir(dir: PathBuf) {
    let _ = STATE_DIR.set(dir);
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Remembered {
    pub distro: String,
    pub version: String,
}

fn remembered() -> Option<Remembered> {
    crate::persist::load_json(&STATE_DIR.get()?.join(REMEMBERED_FILE))
}

fn remember(distro: &str, version: &str) {
    if let Some(dir) = STATE_DIR.get() {
        let value = Remembered { distro: distro.into(), version: version.into() };
        if remembered().as_ref() != Some(&value) {
            let _ = crate::persist::write_json(&dir.join(REMEMBERED_FILE), &value);
        }
    }
}

/// Finds Docker Engine without Docker Desktop: first a `docker` CLI on Windows (talking to any
/// engine it's configured for), then the Docker CLI inside a running WSL distro. Stopped distros
/// are never started just to look: the distro Docker was last found in reads as stopped, with a
/// Start action, so its containers come back with one click.
pub async fn detect() -> Detection {
    let kind = EngineKind::Docker;
    let mut fallback: Option<Detection> = None;

    if let Some(exe) = cli::find_executable("docker", &[]) && let Some((state, _)) = probe(&exe, &[]).await {
        let detection = Detection { kind, exe: Some(exe), prefix: Vec::new(), state, notes: Vec::new() };
        if detection.state.is_ready() {
            return detection;
        }
        fallback = Some(detection);
    }

    if let Some(wsl) = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]) {
        let distros = list_distros(&wsl).await;
        for (distro, _) in distros.iter().filter(|(_, running)| *running) {
            let prefix = strings(&["-d", distro, "--exec", "docker"]);
            if let Some((state, server)) = probe(&wsl, &prefix).await {
                if let (EngineState::Ready { .. }, Some(server)) = (&state, server) {
                    remember(distro, &server);
                }
                let state = with_location(state, distro);
                let detection = Detection { kind, exe: Some(wsl.clone()), prefix, state, notes: Vec::new() };
                if detection.state.is_ready() {
                    return detection;
                }
                fallback.get_or_insert(detection);
            }
        }
        if let Some(stopped) = stopped_remembered(&wsl, &distros, remembered()) {
            // A known distro beats a Windows CLI pointed at an engine that isn't running.
            if fallback.as_ref().is_none_or(|f| f.prefix.is_empty()) {
                return stopped;
            }
        }
    }

    fallback.unwrap_or(Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() })
}

/// The remembered distro as a stopped Docker Engine, when it still exists and isn't running.
pub fn stopped_remembered(wsl: &Path, distros: &[(String, bool)], remembered: Option<Remembered>) -> Option<Detection> {
    let r = remembered?;
    distros.iter().any(|(name, running)| *name == r.distro && !running).then(|| Detection {
        kind: EngineKind::Docker,
        exe: Some(wsl.to_path_buf()),
        prefix: strings(&["-d", &r.distro, "--exec", "docker"]),
        state: EngineState::Stopped { version: r.version, machine: r.distro },
        notes: Vec::new(),
    })
}

/// Arguments that start a stopped distro and dockerd inside it, as root.
pub fn start_args(distro: &str) -> Vec<String> {
    strings(&["-d", distro, "-u", "root", "--exec", "sh", "-c", START_SCRIPT])
}

async fn list_distros(wsl: &Path) -> Vec<(String, bool)> {
    match cli::capture(wsl, &strings(&["--list", "--verbose"]), Duration::from_secs(15)).await {
        Ok(out) => parse_wsl_list(&out.stdout),
        Err(_) => Vec::new(),
    }
}

/// Parses `wsl --list --verbose`, which Windows writes as UTF-16 (seen here with interleaved NULs).
pub fn parse_wsl_list(text: &str) -> Vec<(String, bool)> {
    text.replace('\0', "")
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.trim_start_matches(['*', ' ']).split_whitespace();
            let name = cols.next()?.to_string();
            let state = cols.next()?;
            // Docker Desktop's own utility distros aren't a standalone Docker Engine.
            (!name.starts_with("docker-desktop")).then(|| (name, state.eq_ignore_ascii_case("Running")))
        })
        .collect()
}

/// Asks the Docker CLI for client and server versions. Returns `None` when there's no Docker CLI
/// at all (for example, a WSL distro without Docker installed); otherwise the state and the
/// server's own version number, when it answered.
async fn probe(exe: &Path, prefix: &[String]) -> Option<(EngineState, Option<String>)> {
    let mut args = prefix.to_vec();
    args.extend(strings(&["version", "--format", "{{json .}}"]));
    let out = cli::capture(exe, &args, Duration::from_secs(20)).await.ok()?;
    let state = version_state(&out.stdout, &out.stderr)?;
    Some((state, server_version(&out.stdout)))
}

fn version_json(stdout: &str) -> Option<Value> {
    stdout.lines().find_map(|l| serde_json::from_str(l.trim()).ok())
}

/// The server's version from `docker version --format {{json .}}`.
pub fn server_version(stdout: &str) -> Option<String> {
    version_json(stdout)?.pointer("/Server/Version").and_then(Value::as_str).and_then(parse_version)
}

pub fn version_state(stdout: &str, stderr: &str) -> Option<EngineState> {
    let json = version_json(stdout)?;
    let client = json.pointer("/Client/Version").and_then(Value::as_str).map(str::to_string);
    let server = json.get("Server").filter(|s| !s.is_null());
    let Some(server) = server else {
        let reason = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("The Docker daemon isn't reachable.").to_string();
        return Some(EngineState::Unreachable { version: client, reason });
    };
    let version = server.get("Version").and_then(Value::as_str).and_then(parse_version)?;
    if !version_at_least(&version, MINIMUM_VERSION) {
        return Some(EngineState::Outdated { version, minimum: MINIMUM_VERSION.into() });
    }
    let platform = server.pointer("/Platform/Name").and_then(Value::as_str).filter(|p| !p.is_empty());
    Some(EngineState::Ready { version: platform.map_or(version.clone(), |p| format!("{version} ({p})")) })
}

fn with_location(state: EngineState, distro: &str) -> EngineState {
    match state {
        EngineState::Ready { version } => EngineState::Ready { version: format!("{version} in {distro}") },
        EngineState::Unreachable { version, reason } => EngineState::Unreachable { version, reason: format!("{reason} ({distro})") },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distro_remembered_by_0_2_0_still_loads() {
        let r: Remembered = crate::persist::fixtures::load("v0.2.0/docker-wsl.json");
        assert_eq!(r, Remembered { distro: "Ubuntu-24.04".into(), version: "29.1.0".into() });
    }

    #[test]
    fn lists_running_distros_and_skips_docker_desktop() {
        let raw = "  NAME                   STATE           VERSION\r\n* Ubuntu                 Running         2\r\n  Debian                 Stopped         2\r\n  docker-desktop         Running         2\r\n";
        let utf16_like: String = raw.chars().flat_map(|c| [c, '\0']).collect();
        assert_eq!(parse_wsl_list(&utf16_like), vec![("Ubuntu".to_string(), true), ("Debian".to_string(), false)]);
    }

    #[test]
    fn reads_server_version_or_explains_why_not() {
        let ready = r#"{"Client":{"Version":"29.1.0"},"Server":{"Platform":{"Name":"Docker Engine - Community"},"Version":"29.1.0"}}"#;
        assert_eq!(version_state(ready, ""), Some(EngineState::Ready { version: "29.1.0 (Docker Engine - Community)".into() }));
        assert_eq!(server_version(ready).as_deref(), Some("29.1.0"));

        let down = r#"{"Client":{"Version":"29.1.0"},"Server":null}"#;
        let stderr = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?\n";
        assert!(matches!(
            version_state(down, stderr),
            Some(EngineState::Unreachable { version: Some(v), reason }) if v == "29.1.0" && reason.starts_with("Cannot connect")
        ));

        let old = r#"{"Client":{"Version":"20.10.24"},"Server":{"Version":"20.10.24"}}"#;
        assert!(matches!(version_state(old, ""), Some(EngineState::Outdated { .. })));

        assert_eq!(version_state("", "execvpe(docker) failed: No such file or directory"), None);
    }

    #[test]
    fn a_remembered_distro_that_stopped_reads_as_stopped() {
        let wsl = Path::new("wsl.exe");
        let known = Some(Remembered { distro: "Ubuntu-24.04".into(), version: "29.1.0".into() });
        let stopped = stopped_remembered(wsl, &[("Ubuntu-24.04".into(), false)], known.clone()).unwrap();
        assert_eq!(stopped.state, EngineState::Stopped { version: "29.1.0".into(), machine: "Ubuntu-24.04".into() });
        assert_eq!(stopped.prefix, ["-d", "Ubuntu-24.04", "--exec", "docker"]);
        assert!(stopped_remembered(wsl, &[("Ubuntu-24.04".into(), true)], known.clone()).is_none(), "running distros are probed instead");
        assert!(stopped_remembered(wsl, &[("Debian".into(), false)], known).is_none(), "a removed distro is forgotten");
        assert_eq!(start_args("Ubuntu-24.04")[..4], ["-d", "Ubuntu-24.04", "-u", "root"]);
    }
}
