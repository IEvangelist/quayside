//! The dev container commands the window calls (`src/lib/devcontainers.ts`).

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State, ipc::Channel};

use super::{
    DevContainerApp, LABEL_CONFIG, LABEL_FOLDER, LABEL_METADATA,
    actions::{self, Op, Who},
    config, paths,
    tool::{self, Cli, JobEvent, Reach, Route},
    vscode::{self, OpenPlan},
};
use crate::{
    engine::{
        Backend, ObjectType,
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
    telemetry,
    terminal::{SHELL_PICKER, TerminalEvent, Terminals},
    timeline::Actor,
};

/// Every dev container on the engine, and in folders opened in Quayside.
pub async fn list(backend: &Backend, data_dir: &std::path::Path) -> EngineResult<Vec<DevContainerApp>> {
    let containers = crate::apps::containers(backend).await?;
    let remembered = super::remembered(data_dir);
    tokio::task::spawn_blocking(move || super::discover(&containers, &remembered)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// One dev container, by key.
pub async fn find(backend: &Backend, data_dir: &std::path::Path, key: &str) -> EngineResult<DevContainerApp> {
    list(backend, data_dir)
        .await?
        .into_iter()
        .find(|d| d.devcontainer.key == key)
        .ok_or_else(|| EngineError::InvalidInput("That dev container isn't here anymore.".into()))
}

#[crate::telemetry::command]
pub async fn devcontainers_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<DevContainerApp>> {
    list(&state.backend_for(engine)?, &state.data_dir()).await
}

/// Opens a folder (or its `.devcontainer`, or a devcontainer.json) as dev containers. Returns their keys.
#[crate::telemetry::command]
pub fn devcontainer_open_folder(state: State<'_, AppState>, path: String) -> EngineResult<Vec<String>> {
    super::open(&state.data_dir(), &path)
}

/// Takes a folder off the list. Its containers stay listed while they exist.
#[crate::telemetry::command]
pub fn devcontainer_forget(state: State<'_, AppState>, key: String) -> bool {
    super::forget(&state.data_dir(), &key)
}

/// A program Quayside found, and its version.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub path: String,
    pub version: Option<String>,
}

/// What Rebuild and Open in VS Code need, and whether they're here.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tools {
    /// The Dev Container CLI.
    pub cli: Option<Found>,
    /// Node.js, which installing the CLI with npm needs.
    pub node: Option<Found>,
    /// VS Code's command-line launcher.
    pub code: Option<Found>,
    /// How Rebuild reaches the engine.
    pub via: Option<String>,
    /// Why Rebuild can't reach the engine.
    pub blocked: Option<String>,
    pub install: &'static str,
}

/// Quayside's Docker API's `DOCKER_HOST` while it listens (on its own pipe, or the fallback while
/// another program holds that), and a docker CLI to use it with.
pub fn reach(app: &AppHandle, data_dir: &std::path::Path) -> Reach {
    let api = app.try_state::<crate::dockerapi::DockerApi>().and_then(|a| a.served()).map(|address| crate::dockerapi::docker_host(&address));
    let docker_cli = crate::dockertools::cli_path(data_dir).or_else(|| crate::engine::cli::find_executable("docker", &[]));
    Reach { api, docker_cli }
}

/// The CLI, and how it reaches the engine, or why Rebuild can't run.
pub fn rebuild_tools(backend: &Backend, reach: &Reach) -> EngineResult<(Cli, Route)> {
    let cli = tool::find()
        .ok_or_else(|| EngineError::Unsupported(format!("Rebuild uses the Dev Container CLI, which isn't installed. Install it with {}.", tool::INSTALL)))?;
    let route = tool::route(backend, reach).map_err(EngineError::Unsupported)?;
    Ok((cli, route))
}

#[crate::telemetry::command]
pub async fn devcontainer_tools(app: AppHandle, state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Tools> {
    let data_dir = state.data_dir();
    let cli = tool::find();
    let node = tool::node();
    let code = vscode::find_code();
    let (cli_version, node_version) = tokio::join!(
        async {
            match &cli {
                Some(c) => tool::version(&c.program, &c.prefix).await,
                None => None,
            }
        },
        async {
            match &node {
                Some(n) => tool::version(n, &[]).await,
                None => None,
            }
        }
    );
    let route = match state.backend_for(engine) {
        Ok(backend) => tool::route(&backend, &reach(&app, &data_dir)),
        Err(e) => Err(e.to_string()),
    };
    Ok(Tools {
        cli: cli.map(|c| Found { path: c.shown(), version: cli_version }),
        node: node.map(|n| Found { path: n.display().to_string(), version: node_version }),
        code: code.map(|c| Found { path: c.display().to_string(), version: None }),
        via: route.as_ref().ok().map(|r| r.via.clone()),
        blocked: route.err(),
        install: tool::INSTALL,
    })
}

fn checked_path(value: &str, what: &str) -> EngineResult<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) || !paths::is_absolute(value) {
        return Err(EngineError::InvalidInput(format!("That {what} isn't a full path.")));
    }
    Ok(value.to_string())
}

fn is_config_name(path: &str) -> bool {
    let name = paths::basename(path).to_ascii_lowercase();
    name == "devcontainer.json" || name == ".devcontainer.json"
}

/// Opens a dev container in VS Code with `code --folder-uri`; VS Code builds it first when it
/// doesn't exist. Returns what it ran.
#[crate::telemetry::command]
pub fn devcontainer_open_vscode(folder: String, config: String, workspace: String) -> EngineResult<OpenPlan> {
    let folder = checked_path(&folder, "folder")?;
    let config = checked_path(&config, "devcontainer.json")?;
    if !is_config_name(&config) {
        return Err(EngineError::InvalidInput("Open a devcontainer.json.".into()));
    }
    let workspace = workspace.trim();
    if !workspace.starts_with('/') || workspace.len() > 1024 || workspace.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("The folder inside the container has to be a full path, like /workspaces/app.".into()));
    }
    let plan = vscode::plan(&folder, &config, workspace, vscode::find_code().as_deref());
    let result = vscode::open(&plan);
    telemetry::outcome("devcontainer.open", "Open in VS Code", &[("devcontainer.uri", plan.uri.clone())], &result);
    result.map(|()| plan)
}

/// A devcontainer.json's text, for its tab. Only files with that name are read.
#[crate::telemetry::command]
pub fn devcontainer_config_text(path: String) -> EngineResult<String> {
    config_text(&path)
}

fn config_text(path: &str) -> EngineResult<String> {
    let path = checked_path(path, "devcontainer.json")?;
    if !is_config_name(&path) || !crate::mounts::may_touch(&path) {
        return Err(EngineError::InvalidInput("Quayside only reads devcontainer.json files here.".into()));
    }
    let meta = std::fs::metadata(&path).map_err(|e| EngineError::Io(format!("Quayside couldn't read {path}: {e}")))?;
    if meta.len() > 1 << 20 {
        return Err(EngineError::InvalidInput("That devcontainer.json is larger than 1 MB.".into()));
    }
    let bytes = std::fs::read(&path)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Start, Stop, Remove or Rebuild a dev container, as an Activity job: steps and output arrive on
/// `on_event`, and Cancel stops it.
#[crate::telemetry::command]
pub async fn devcontainer_job(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: EngineKind,
    op: Op,
    job_id: String,
    on_event: Channel<JobEvent>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let key = operand(&op.key, "dev container")?;
    let dev = find(&backend, &data_dir, &key).await?;
    let tools = if op.action == actions::Action::Rebuild { Some(rebuild_tools(&backend, &reach(&app, &data_dir))?) } else { None };
    if tools.is_some() {
        // Rebuild removes the container before it makes the new one, so the folder is remembered
        // first: it stays listed meanwhile, and after a failure, ready to try again.
        super::remember(&data_dir, &dev.devcontainer.folder, &dev.devcontainer.config_file);
    }
    let token = state.start_job(&job_id)?;
    let mut send = |event: JobEvent| {
        let _ = on_event.send(event);
    };
    let result = actions::run(&backend, &dev, &op, Who { actor: Actor::You, tool: None }, tools.as_ref().map(|(c, r)| (c, r)), None, &token, &mut send).await;
    state.finish_job(&job_id);
    let verb = format!("{:?}", op.action).to_lowercase();
    telemetry::outcome("devcontainer.action", format_args!("{verb} {}", dev.app.name), &[("action", verb.clone())], &result);
    result.map(drop)
}

/// Who a dev container's terminal runs as, and where it starts, from the container's own labels:
/// the last `remoteUser` (or `containerUser`) its merged configuration sets, and its workspace folder.
pub fn shell_for(inspect: &Value) -> (Option<String>, String) {
    let inspect = match inspect {
        Value::Array(items) => items.first().unwrap_or(&Value::Null),
        other => other,
    };
    let label = |key: &str| inspect.pointer("/Config/Labels").and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string);
    let metadata: Vec<Value> = match label(LABEL_METADATA).and_then(|m| serde_json::from_str::<Value>(&m).ok()) {
        Some(Value::Array(entries)) => entries,
        Some(one @ Value::Object(_)) => vec![one],
        _ => Vec::new(),
    };
    let last = |key: &str| metadata.iter().rev().find_map(|e| e.get(key).and_then(Value::as_str).map(str::to_string));
    let user = last("remoteUser")
        .or_else(|| last("containerUser"))
        .filter(|u| !u.is_empty() && !u.starts_with('-') && u.chars().all(|c| c.is_ascii_alphanumeric() || "_.-@:".contains(c)));
    let workspace = match label(LABEL_FOLDER) {
        Some(folder) => {
            let config_file = label(LABEL_CONFIG).unwrap_or_else(|| super::default_config(&folder));
            let read = match config::read(&config_file, &folder) {
                config::Read::Config(c) => Some(*c),
                _ => None,
            };
            config::workspace_folder(read.as_ref(), &folder)
        }
        None => "/".into(),
    };
    (user, workspace)
}

/// A terminal in a dev container as you'd have it in VS Code: as its remote user, in its workspace
/// folder (or the user's home, when that folder isn't there).
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn devcontainer_terminal_open(
    app: AppHandle,
    state: State<'_, AppState>,
    terminals: State<'_, Terminals>,
    engine: EngineKind,
    id: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> EngineResult<()> {
    let backend = state.backend_for(engine)?;
    let id = operand(&id, "container")?;
    let inspect = backend.inspect(ObjectType::Container, &id).await?;
    let (user, workspace) = shell_for(&inspect);
    let mut args: Vec<String> = vec!["exec".into(), "-it".into()];
    if let Some(user) = user {
        args.extend(["--user".into(), user]);
    }
    if !workspace.chars().any(char::is_control) {
        args.extend(["--env".into(), format!("QUAYSIDE_WORKSPACE={workspace}")]);
    }
    args.extend([id, "sh".into(), "-c".into(), format!("cd \"$QUAYSIDE_WORKSPACE\" 2>/dev/null; {SHELL_PICKER}")]);
    crate::terminal::open_session(app, &terminals, &backend.exe, &backend.argv(args), session_id, cols, rows, on_event, || {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_runs_as_the_last_remote_user_the_metadata_sets() {
        let inspect = serde_json::json!([{
            "Config": { "Labels": {
                "devcontainer.local_folder": "/nonexistent/quayside/shop",
                "devcontainer.metadata": r#"[{"id":"ghcr.io/devcontainers/features/common-utils:2"},{"remoteUser":"vscode"},{"containerUser":"root","remoteUser":"node"}]"#
            } }
        }]);
        assert_eq!(shell_for(&inspect), (Some("node".into()), "/workspaces/shop".into()));
        let odd = serde_json::json!({ "Config": { "Labels": { "devcontainer.metadata": r#"[{"remoteUser":"--privileged"}]"# } } });
        assert_eq!(shell_for(&odd), (None, "/".into()), "a user that reads as a flag is left out");
    }

    #[test]
    fn only_devcontainer_json_files_and_full_paths() {
        assert!(is_config_name(r"c:\src\shop\.devcontainer\devcontainer.json") && is_config_name("/x/.devcontainer.json"));
        assert!(checked_path("relative/devcontainer.json", "x").is_err());
        assert!(checked_path("/x/devcontainer.json\n", "x").is_ok(), "a trailing newline is trimmed");
        let other = std::env::temp_dir().join(format!("quayside-devc-hosts-{}", std::process::id()));
        std::fs::write(&other, "127.0.0.1 localhost").unwrap();
        assert!(matches!(config_text(&other.to_string_lossy()), Err(EngineError::InvalidInput(_))), "any other file is refused, even one that's there");
        let dir = std::env::temp_dir().join(format!("quayside-devc-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("devcontainer.json"), "{ \"image\": \"alpine\" }").unwrap();
        assert_eq!(config_text(&dir.join("devcontainer.json").to_string_lossy()).unwrap(), "{ \"image\": \"alpine\" }");
        let _ = std::fs::remove_file(&other);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
