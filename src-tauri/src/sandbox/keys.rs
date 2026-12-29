//! Keys an agent reads from its environment, such as `ANTHROPIC_API_KEY`. The value lives only in
//! the OS credential store (`ai::secrets`), saved once under `Quayside/sandbox-keys/<NAME>` and shared
//! by every sandbox that names it. A sandbox's record keeps the names alone. When its container is
//! made, each name goes on the engine's command line as `--env NAME` and its value in that one
//! process's environment, where the engine's CLI reads it: never in an argument, a file Quayside
//! writes, a log or an image.

use std::process::Stdio;

use serde::Serialize;

use crate::{
    ai::secrets,
    engine::{
        Backend, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
};

const PREFIX: &str = "sandbox-keys/";
/// The most keys one sandbox gets.
pub const MAX_KEYS: usize = 8;
const MAX_VALUE: usize = 16 << 10;

/// A name an environment variable can have, as agents spell their keys.
pub fn name_ok(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn checked(name: &str) -> EngineResult<&str> {
    if name_ok(name) { Ok(name) } else { Err(EngineError::InvalidInput(format!("“{name}” isn't a key name like ANTHROPIC_API_KEY."))) }
}

pub fn saved(name: &str) -> bool {
    name_ok(name) && secrets::get_named(&format!("{PREFIX}{name}")).ok().flatten().is_some_and(|v| !v.is_empty())
}

/// Whether each key is saved, as last read. Keys change only through `set` and `delete`, so the
/// Sandboxes page, which lists every few seconds, reads the credential store once per key.
static SAVED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, bool>>> = std::sync::LazyLock::new(Default::default);

pub fn saved_cached(name: &str) -> bool {
    use crate::locks::LockExt;
    if let Some(known) = SAVED.lock_safe().get(name) {
        return *known;
    }
    // Tests never read the credential store.
    let now = !cfg!(test) && saved(name);
    SAVED.lock_safe().insert(name.to_string(), now);
    now
}

fn remember(name: &str, saved: bool) {
    use crate::locks::LockExt;
    SAVED.lock_safe().insert(name.to_string(), saved);
}

pub fn set(name: &str, value: &str) -> EngineResult<()> {
    let name = checked(name)?;
    let value = value.trim();
    if value.is_empty() {
        return Err(EngineError::InvalidInput(format!("Paste the value of {name}.")));
    }
    if value.len() > MAX_VALUE || value.chars().any(|c| c.is_control()) {
        return Err(EngineError::InvalidInput(format!("That doesn't look like a value for {name}: it's one line, without control characters.")));
    }
    secrets::set_named(&format!("{PREFIX}{name}"), value).map_err(|e| EngineError::Io(format!("Couldn't save {name} in the credential store: {e}")))?;
    remember(name, true);
    Ok(())
}

pub fn delete(name: &str) -> EngineResult<()> {
    let name = checked(name)?;
    secrets::delete_named(&format!("{PREFIX}{name}")).map_err(|e| EngineError::Io(format!("Couldn't remove {name} from the credential store: {e}")))?;
    remember(name, false);
    Ok(())
}

/// The values of the keys that are saved, by name. Missing ones are left out: the agent can still
/// ask you to sign in.
pub fn values(names: &[String]) -> Vec<(String, String)> {
    values_in(PREFIX, names)
}

/// `values`, from another place in the credential store than the shared one: an MCP server's own
/// (`crate::gateway::secrets`), which no other sandbox or server reads.
pub fn values_in(prefix: &str, names: &[String]) -> Vec<(String, String)> {
    if cfg!(test) || names.is_empty() {
        return Vec::new();
    }
    names
        .iter()
        .filter(|n| name_ok(n))
        .filter_map(|n| secrets::get_named(&format!("{prefix}{n}")).ok().flatten().filter(|v| !v.is_empty()).map(|v| (n.clone(), v)))
        .collect()
}

/// Why keys can't reach a sandbox on this engine, if they can't.
pub fn refusal(backend: &Backend) -> Option<String> {
    if backend.remote().is_some() {
        return Some(
            "Keys stay on this computer, so Quayside doesn't pass them to an engine on another one. Sign the agent in inside the sandbox instead.".into(),
        );
    }
    if backend.kind == EngineKind::Apple {
        return Some("Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't pass keys to them. Sign the agent in inside the sandbox instead.".into());
    }
    None
}

/// `WSLENV` that also carries these names into a WSL distro, where Docker Engine's CLI may run.
pub fn wslenv(current: Option<&str>, values: &[(String, String)]) -> String {
    let mut parts: Vec<String> = current.unwrap_or_default().split(':').filter(|p| !p.is_empty()).map(str::to_string).collect();
    for (name, _) in values {
        let entry = format!("{name}/u");
        if !parts.iter().any(|p| p.split('/').next() == Some(name.as_str())) {
            parts.push(entry);
        }
    }
    parts.join(":")
}

/// The environment a child engine command gets for these keys: the values, and `WSLENV` naming
/// them when the engine's CLI runs in a WSL distro.
pub fn child_env(backend: &Backend, values: &[(String, String)]) -> Vec<(String, String)> {
    let mut env = values.to_vec();
    if !values.is_empty() && backend.exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("wsl")) {
        env.push(("WSLENV".into(), wslenv(std::env::var("WSLENV").ok().as_deref(), values)));
    }
    env
}

/// Runs an engine command with the keys in its environment, and returns its output.
pub async fn run_with(backend: &Backend, args: Vec<String>, values: &[(String, String)], timeout: std::time::Duration) -> EngineResult<String> {
    let argv = backend.argv(args);
    let started = crate::telemetry::start();
    let result = async {
        let mut command = cli::command(&backend.exe, &argv);
        command.stdin(Stdio::null());
        for (name, value) in child_env(backend, values) {
            command.env(name, value);
        }
        cli::finish(command.spawn()?, timeout, None).await
    }
    .await;
    // The call log gets the arguments, which hold names only.
    let kind = crate::telemetry::CallKind::Command;
    match result {
        Ok(output) => {
            let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr));
            if output.status.success() {
                crate::telemetry::process(kind, &backend.exe, &argv, started, Ok(output.status.code()));
                Ok(stdout)
            } else {
                crate::telemetry::process_failed(kind, &backend.exe, &argv, started, output.status.code(), &stderr, &stdout);
                Err(cli::command_error(&stderr, &stdout))
            }
        }
        Err(e) => {
            crate::telemetry::process(kind, &backend.exe, &argv, started, Err(&e));
            Err(e)
        }
    }
}

/// A key's name and whether its value is saved, for the UI.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub name: String,
    pub saved: bool,
    /// The sandboxes that get it.
    pub used_by: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_are_environment_variable_names() {
        for good in ["ANTHROPIC_API_KEY", "GH_TOKEN", "_X", "A1"] {
            assert!(name_ok(good), "{good}");
        }
        for bad in ["", "anthropic_api_key", "1KEY", "KEY-NAME", "KEY NAME", "KEY=1", &"K".repeat(65)] {
            assert!(!name_ok(bad), "{bad:?}");
        }
        assert!(set("bad name", "x").is_err());
        assert!(set("GH_TOKEN", "  ").unwrap_err().to_string().contains("Paste"));
        assert!(set("GH_TOKEN", "line\nbreak").is_err());
    }

    #[test]
    fn values_go_in_the_environment_and_only_names_in_arguments() {
        let values = vec![("ANTHROPIC_API_KEY".to_string(), "sk-ant-secret".to_string())];
        assert_eq!(wslenv(None, &values), "ANTHROPIC_API_KEY/u");
        assert_eq!(wslenv(Some("USERPROFILE/p:"), &values), "USERPROFILE/p:ANTHROPIC_API_KEY/u");
        assert_eq!(wslenv(Some("ANTHROPIC_API_KEY/u"), &values), "ANTHROPIC_API_KEY/u", "not listed twice");
        assert_eq!(values_of_nothing(), Vec::<(String, String)>::new());
    }

    /// No names, no credential store.
    fn values_of_nothing() -> Vec<(String, String)> {
        values(&[])
    }

    #[test]
    fn a_wsl_engine_gets_its_keys_named_in_wslenv_and_others_get_them_alone() {
        let values = vec![("GH_TOKEN".to_string(), "ghp-secret".to_string())];
        let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        assert_eq!(child_env(&docker, &values), values);
        let wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: Vec::new() };
        let env = child_env(&wsl, &values);
        assert_eq!(env[0], values[0]);
        assert!(env.iter().any(|(k, v)| k == "WSLENV" && v.split(':').any(|p| p == "GH_TOKEN/u")), "{env:?}");
        assert!(child_env(&wsl, &[]).is_empty(), "no keys, nothing added");
    }

    #[test]
    fn remote_and_apple_engines_get_no_keys() {
        let local = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        assert_eq!(refusal(&local), None);
        let apple = Backend { kind: EngineKind::Apple, exe: "docker".into(), prefix: Vec::new() };
        assert!(refusal(&apple).unwrap().contains("Apple"));
    }
}
