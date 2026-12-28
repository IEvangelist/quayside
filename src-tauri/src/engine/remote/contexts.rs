//! For your own terminal: a Docker context or a Podman connection named `quayside-<name>` that
//! reaches a remote engine the way you'd reach it yourself, through `ssh://` with your SSH config and
//! agent. Quayside's own calls don't use them (see the module docs). Each goes with its engine, and
//! only when Quayside made it: one by that name that someone else made is left alone.
//!
//! Neither connects to the host: the Docker context is a file Quayside writes, and the Podman
//! connection comes from `podman context create`, which only edits Podman's settings (`podman system
//! connection add` would connect through Podman's own SSH client, which records unknown host keys
//! without asking).

use std::{path::Path, time::Duration};

use serde_json::{Value, json};

use crate::engine::cli;

/// What Quayside names an engine's context or connection.
pub fn terminal_name(name: &str) -> String {
    format!("quayside-{name}")
}

/// The description that marks a Docker context as Quayside's.
const MARK: &str = "Made by Quayside for the remote engine";

fn meta(name: &str, url: &str, engine: &str) -> Value {
    json!({
        "Name": name,
        "Metadata": { "Description": format!("{MARK} {engine}") },
        "Endpoints": { "docker": { "Host": url, "SkipTLSVerify": false } }
    })
}

fn ours(meta: &Value) -> bool {
    meta.pointer("/Metadata/Description").and_then(Value::as_str).is_some_and(|d| d.starts_with(MARK))
}

/// Writes the Docker context in `config` (Docker's settings folder). `Ok(false)` when a context by
/// that name exists that Quayside didn't make, which stays as it is.
pub fn add_docker_context(config: &Path, name: &str, url: &str, engine: &str) -> Result<bool, String> {
    let path = crate::dockerapi::context_meta_path(config, name);
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(existing) = serde_json::from_str::<Value>(&text)
        && !ours(&existing)
    {
        return Ok(false);
    }
    crate::persist::write_json(&path, &meta(name, url, engine))
        .map_err(|e| format!("Quayside couldn't write the Docker context in {}: {e}", config.display()))?;
    Ok(true)
}

/// Removes the Docker context if Quayside made it, and stops it being the current context.
pub fn remove_docker_context(config: &Path, name: &str) -> Result<(), String> {
    let path = crate::dockerapi::context_meta_path(config, name);
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    if !serde_json::from_str::<Value>(&text).is_ok_and(|m| ours(&m)) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("Quayside couldn't remove the Docker context {name}: {e}"))?;
    }
    let file = config.join("config.json");
    if let Ok(text) = std::fs::read_to_string(&file)
        && let Ok(mut settings) = serde_json::from_str::<Value>(&text)
        && settings.get("currentContext").and_then(Value::as_str) == Some(name)
        && let Some(map) = settings.as_object_mut()
    {
        map.remove("currentContext");
        crate::persist::write_json(&file, &settings).map_err(|e| format!("Quayside couldn't update {}: {e}", file.display()))?;
    }
    Ok(())
}

async fn podman(exe: &Path, args: &[&str], env: &[(String, String)]) -> Result<cli::Captured, String> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let mut cmd = cli::command(exe, &args);
    for (key, value) in env {
        cmd.env(key, value);
    }
    let output = cli::finish(cmd.spawn().map_err(|e| e.to_string())?, Duration::from_secs(30), None).await.map_err(|e| e.to_string())?;
    Ok(cli::Captured {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    })
}

/// The names of Podman's connections, from `podman system connection list`.
pub fn connection_names(json: &str) -> Vec<String> {
    crate::engine::json_records(json).iter().filter_map(|r| crate::engine::field(r, "Name")).collect()
}

/// Adds the Podman connection with this computer's podman CLI. `env` points Podman's settings
/// elsewhere in tests. `Ok(false)` when one by that name exists already.
pub async fn add_podman_connection(exe: &Path, name: &str, url: &str, env: &[(String, String)]) -> Result<bool, String> {
    let listed = podman(exe, &["system", "connection", "list", "--format", "json"], env).await?;
    if connection_names(&listed.stdout).iter().any(|n| n == name) {
        return Ok(false);
    }
    let host = format!("host={url}");
    let out = podman(exe, &["context", "create", name, "--docker", &host], env).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout).to_string());
    }
    Ok(true)
}

pub async fn remove_podman_connection(exe: &Path, name: &str, env: &[(String, String)]) -> Result<(), String> {
    let out = podman(exe, &["system", "connection", "remove", name], env).await?;
    if out.success || out.stderr.to_lowercase().contains("not found") || out.stderr.to_lowercase().contains("does not exist") {
        Ok(())
    } else {
        Err(cli::command_error(&out.stderr, &out.stdout).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_contexts_are_written_once_and_removed_only_when_ours() {
        let config = std::env::temp_dir().join(format!("quayside-contexts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&config);
        assert_eq!(add_docker_context(&config, "quayside-build-box", "ssh://dev@build-box:2222", "build-box"), Ok(true));
        let path = crate::dockerapi::context_meta_path(&config, "quayside-build-box");
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written.pointer("/Endpoints/docker/Host").and_then(Value::as_str), Some("ssh://dev@build-box:2222"));
        assert_eq!(written["Name"], "quayside-build-box");

        // Someone's own context by the same name stays theirs.
        let theirs = crate::dockerapi::context_meta_path(&config, "quayside-gpu");
        crate::persist::write_json(&theirs, &json!({ "Name": "quayside-gpu", "Metadata": {}, "Endpoints": { "docker": { "Host": "tcp://gpu:2376" } } }))
            .unwrap();
        assert_eq!(add_docker_context(&config, "quayside-gpu", "ssh://gpu", "gpu"), Ok(false));
        remove_docker_context(&config, "quayside-gpu").unwrap();
        assert!(theirs.exists(), "not Quayside's to remove");

        // Removing ours also stops it being the current context, and leaves the rest of config.json.
        crate::persist::write_json(&config.join("config.json"), &json!({ "currentContext": "quayside-build-box", "auths": {} })).unwrap();
        remove_docker_context(&config, "quayside-build-box").unwrap();
        assert!(!path.exists());
        let settings: Value = serde_json::from_str(&std::fs::read_to_string(config.join("config.json")).unwrap()).unwrap();
        assert_eq!(settings, json!({ "auths": {} }));
        remove_docker_context(&config, "quayside-build-box").unwrap();
        let _ = std::fs::remove_dir_all(&config);
    }

    #[test]
    fn podman_connection_names_read_from_its_list() {
        let json = r#"[{"Name":"podman-machine-default","URI":"ssh://user@127.0.0.1:52134/run/user/1000/podman/podman.sock","Identity":"C:\\Users\\dev\\.local\\share\\containers\\podman\\machine\\machine","IsMachine":true,"Default":true,"ReadWrite":true},{"Name":"quayside-build-box","URI":"ssh://dev@build-box/run/user/1000/podman/podman.sock","Identity":"","IsMachine":false,"Default":false,"ReadWrite":true}]"#;
        assert_eq!(connection_names(json), ["podman-machine-default", "quayside-build-box"]);
        assert!(connection_names("").is_empty());
    }
}
