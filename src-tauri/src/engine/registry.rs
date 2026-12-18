//! Registry sign-in. Passwords and tokens go to the engine over stdin and are stored by the
//! engine's own credential store; Quayside only remembers which servers you signed in to.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use super::{
    ACTION_TIMEOUT, Backend,
    cli::{command, command_error, operand},
    error::{EngineError, EngineResult},
    model::EngineKind,
};

pub const DOCKER_HUB: &str = "docker.io";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    pub engine: EngineKind,
    pub server: String,
    pub username: String,
    /// Where Quayside learned about the sign-in: `quayside` for its own, `docker-config` for Docker's.
    pub source: String,
}

/// Normalizes what people type (`https://ghcr.io/`, `index.docker.io/v1/`) to a host.
pub fn normalize_server(input: &str) -> EngineResult<String> {
    let s = input.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    let s = s.split('/').next().unwrap_or_default().to_lowercase();
    let s = match s.as_str() {
        "" | "docker.io" | "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => DOCKER_HUB.to_string(),
        _ => s,
    };
    if !s.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return Err(EngineError::InvalidInput("Enter a registry host, like ghcr.io or myregistry.azurecr.io.".into()));
    }
    operand(&s, "registry")
}

fn store_path(dir: &Path) -> PathBuf {
    dir.join("registries.json")
}

pub fn load(dir: &Path) -> Vec<Registry> {
    let list: Vec<Registry> = std::fs::read_to_string(store_path(dir)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    // Sign-ins saved under Quayside's earlier name, Berth, are Quayside's own.
    list.into_iter().map(|r| if r.source == "berth" { Registry { source: "quayside".into(), ..r } } else { r }).collect()
}

fn save(dir: &Path, list: &[Registry]) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(json) = serde_json::to_string_pretty(list) {
        if let Ok(mut f) = std::fs::File::create(store_path(dir)) {
            let _ = f.write_all(json.as_bytes());
        }
    }
}

pub fn remember(dir: &Path, entry: Registry) {
    let mut list = load(dir);
    list.retain(|r| !(r.engine == entry.engine && r.server == entry.server));
    list.push(entry);
    save(dir, &list);
}

pub fn forget(dir: &Path, engine: EngineKind, server: &str) {
    let mut list = load(dir);
    list.retain(|r| !(r.engine == engine && r.server == server));
    save(dir, &list);
}

/// Servers in Docker's own config, so sign-ins made with the `docker` CLI show up too.
pub fn docker_config_servers(config: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(config).unwrap_or_default();
    let mut servers: Vec<String> =
        value.get("auths").and_then(|a| a.as_object()).map(|auths| auths.keys().filter_map(|k| normalize_server(k).ok()).collect()).unwrap_or_default();
    servers.sort();
    servers.dedup();
    servers
}

impl Backend {
    fn login_args(&self, server: &str, username: &str) -> Vec<String> {
        let mut args: Vec<String> = if self.kind == EngineKind::Wslc { vec!["registry".into(), "login".into()] } else { vec!["login".into()] };
        args.extend(["--username".into(), username.into(), "--password-stdin".into()]);
        if server != DOCKER_HUB {
            args.push(server.into());
        }
        self.argv(args)
    }

    pub async fn login(&self, server: &str, username: &str, secret: &str) -> EngineResult<String> {
        let server = normalize_server(server)?;
        let username = operand(username, "username")?;
        if secret.is_empty() || secret.contains('\n') {
            return Err(EngineError::InvalidInput("Enter a password or access token.".into()));
        }
        let args = self.login_args(&server, &username);
        let started = crate::telemetry::start();
        let mut child = command(&self.exe, &args).stdin(Stdio::piped()).spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(secret.as_bytes()).await?;
            drop(stdin);
        }
        let output = tokio::time::timeout(ACTION_TIMEOUT, child.wait_with_output()).await.map_err(|_| EngineError::Timeout(ACTION_TIMEOUT.as_secs()))??;
        let kind = crate::telemetry::CallKind::Command;
        if output.status.success() {
            crate::telemetry::process(kind, &self.exe, &args, started, Ok(output.status.code()));
        } else {
            let failure = command_error(&String::from_utf8_lossy(&output.stderr), &String::from_utf8_lossy(&output.stdout));
            crate::telemetry::process(kind, &self.exe, &args, started, Err(&failure));
        }
        if output.status.success() {
            Ok(server)
        } else {
            let err = command_error(&String::from_utf8_lossy(&output.stderr), &String::from_utf8_lossy(&output.stdout));
            let text = err.to_string().to_lowercase();
            Err(if text.contains("unauthorized") || text.contains("incorrect") || text.contains("denied") || text.contains("401") {
                EngineError::InvalidInput(format!("{server} didn't accept that username and password or token."))
            } else {
                err
            })
        }
    }

    pub async fn logout(&self, server: &str) -> EngineResult<String> {
        let server = normalize_server(server)?;
        let mut args: Vec<String> = if self.kind == EngineKind::Wslc { vec!["registry".into(), "logout".into()] } else { vec!["logout".into()] };
        if server != DOCKER_HUB {
            args.push(server.clone());
        }
        self.run(args, ACTION_TIMEOUT).await?;
        Ok(server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_normalize_to_hosts() {
        assert_eq!(normalize_server("https://index.docker.io/v1/").unwrap(), "docker.io");
        assert_eq!(normalize_server("").unwrap(), "docker.io");
        assert_eq!(normalize_server("GHCR.io/").unwrap(), "ghcr.io");
        assert_eq!(normalize_server("localhost:5000").unwrap(), "localhost:5000");
        assert!(normalize_server("bad host").is_err());
        assert!(normalize_server("-x").is_err());
    }

    #[test]
    fn login_passes_the_secret_on_stdin_only() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let args = wslc.login_args("ghcr.io", "me");
        assert_eq!(args, ["registry", "login", "--username", "me", "--password-stdin", "ghcr.io"]);
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        assert_eq!(docker.login_args(DOCKER_HUB, "me"), ["login", "--username", "me", "--password-stdin"]);
    }

    #[test]
    fn docker_config_lists_auth_servers() {
        let config = r#"{"auths":{"https://index.docker.io/v1/":{},"ghcr.io":{"auth":"x"}},"credsStore":"desktop"}"#;
        assert_eq!(docker_config_servers(config), ["docker.io", "ghcr.io"]);
    }
}
