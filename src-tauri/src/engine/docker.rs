use std::{path::Path, time::Duration};

use serde_json::Value;

use super::{
    cli,
    model::*,
    parse::{parse_version, version_at_least},
    strings, Detection,
};

pub const MINIMUM_VERSION: &str = "24.0.0";
const INSTALL_URL: &str = "https://docs.docker.com/engine/install/";
pub const START_HINT: &str =
    "Start the Docker service where it's installed (for example, `sudo service docker start` in its WSL distro), then check again.";

/// Finds Docker Engine without Docker Desktop: first a `docker` CLI on Windows (talking to any
/// engine it's configured for), then the Docker CLI inside a running WSL distro. Stopped distros
/// are never started just to look.
pub async fn detect() -> Detection {
    let kind = EngineKind::Docker;
    let mut fallback: Option<Detection> = None;

    if let Some(exe) = cli::find_executable("docker", &[]) {
        if let Some(state) = probe(&exe, &[]).await {
            let detection = Detection { kind, exe: Some(exe), prefix: Vec::new(), state };
            if detection.state.is_ready() {
                return detection;
            }
            fallback = Some(detection);
        }
    }

    if let Some(wsl) = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]) {
        for distro in running_distros(&wsl).await {
            let prefix = strings(&["-d", &distro, "--exec", "docker"]);
            if let Some(state) = probe(&wsl, &prefix).await {
                let state = with_location(state, &distro);
                let detection = Detection { kind, exe: Some(wsl.clone()), prefix, state };
                if detection.state.is_ready() {
                    return detection;
                }
                fallback.get_or_insert(detection);
            }
        }
    }

    fallback.unwrap_or(Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() } })
}

async fn running_distros(wsl: &Path) -> Vec<String> {
    match cli::capture(wsl, &strings(&["--list", "--verbose"]), Duration::from_secs(15)).await {
        Ok(out) => parse_wsl_list(&out.stdout).into_iter().filter(|(_, running)| *running).map(|(name, _)| name).collect(),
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
/// at all (for example, a WSL distro without Docker installed).
async fn probe(exe: &Path, prefix: &[String]) -> Option<EngineState> {
    let mut args = prefix.to_vec();
    args.extend(strings(&["version", "--format", "{{json .}}"]));
    let out = cli::capture(exe, &args, Duration::from_secs(20)).await.ok()?;
    version_state(&out.stdout, &out.stderr)
}

pub fn version_state(stdout: &str, stderr: &str) -> Option<EngineState> {
    let json: Value = stdout.lines().find_map(|l| serde_json::from_str(l.trim()).ok())?;
    let client = json.pointer("/Client/Version").and_then(Value::as_str).map(str::to_string);
    let server = json.get("Server").filter(|s| !s.is_null());
    let Some(server) = server else {
        let reason = stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("The Docker daemon isn't reachable.")
            .to_string();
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
    fn lists_running_distros_and_skips_docker_desktop() {
        let raw = "  NAME                   STATE           VERSION\r\n* Ubuntu                 Running         2\r\n  Debian                 Stopped         2\r\n  docker-desktop         Running         2\r\n";
        let utf16_like: String = raw.chars().flat_map(|c| [c, '\0']).collect();
        assert_eq!(
            parse_wsl_list(&utf16_like),
            vec![("Ubuntu".to_string(), true), ("Debian".to_string(), false)]
        );
    }

    #[test]
    fn reads_server_version_or_explains_why_not() {
        let ready = r#"{"Client":{"Version":"29.1.0"},"Server":{"Platform":{"Name":"Docker Engine - Community"},"Version":"29.1.0"}}"#;
        assert_eq!(version_state(ready, ""), Some(EngineState::Ready { version: "29.1.0 (Docker Engine - Community)".into() }));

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
}
