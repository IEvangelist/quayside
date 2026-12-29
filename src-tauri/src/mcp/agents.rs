//! Adding Quayside to an agent's own MCP configuration, so the user doesn't have to paste a snippet.
//! Copilot CLI and Claude Desktop keep theirs in a JSON file Quayside edits: only the `quayside`
//! entry changes, everything else in the file is kept as it was, and a file that isn't valid JSON is
//! left alone. VS Code installs servers itself from a `vscode:mcp/install` link, so for VS Code this
//! only reads its user configuration to tell whether Quayside is already there.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tauri::{AppHandle, Manager};

use crate::{
    engine::error::{EngineError, EngineResult},
    persist,
};

const SERVER: &str = "quayside";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Agent {
    Vscode,
    Cli,
    Claude,
}

impl Agent {
    const ALL: [Agent; 3] = [Agent::Vscode, Agent::Cli, Agent::Claude];

    pub(super) fn label(self) -> &'static str {
        match self {
            Agent::Vscode => "VS Code",
            Agent::Cli => "Copilot CLI",
            Agent::Claude => "Claude Desktop",
        }
    }

    /// The key the agent keeps its servers under.
    fn servers_key(self) -> &'static str {
        match self {
            Agent::Vscode => "servers",
            Agent::Cli | Agent::Claude => "mcpServers",
        }
    }

    /// The fields Quayside sets in its entry; any others the user added stay.
    fn entry(self, command: &str, gateway: bool) -> Map<String, Value> {
        let mut entry = Map::new();
        match self {
            Agent::Vscode => _ = entry.insert("type".into(), json!("stdio")),
            Agent::Cli => _ = entry.insert("type".into(), json!("local")),
            Agent::Claude => {}
        }
        entry.insert("command".into(), json!(command));
        entry.insert("args".into(), args(gateway));
        if self == Agent::Cli {
            entry.insert("tools".into(), json!(["*"]));
        }
        entry
    }
}

/// What Quayside's entry runs: `quayside mcp`, with `--gateway` while the MCP gateway is on so the
/// agent gets the gateway's servers too.
pub fn args(gateway: bool) -> Value {
    if gateway { json!(["mcp", "--gateway"]) } else { json!(["mcp"]) }
}

/// Where Quayside is in an agent's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Added {
    /// No file, or no `quayside` entry in it.
    No,
    /// Added, running this copy of Quayside.
    Yes,
    /// Added, but running a different path (Quayside moved or was reinstalled elsewhere), or
    /// without `--gateway` while the MCP gateway is on.
    Outdated,
    /// The file isn't valid JSON, so Quayside doesn't touch it.
    Unreadable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetup {
    agent: Agent,
    /// The agent's settings folder exists, so it's probably installed. Nothing is run to check.
    installed: bool,
    /// For VS Code: VS Code Insiders' settings folder exists.
    insiders: bool,
    path: Option<String>,
    added: Added,
    /// The entry should run `mcp --gateway`: the MCP gateway is on.
    gateway: bool,
}

/// Where each agent keeps its settings, from the OS's per-user folders.
pub(super) struct Places {
    /// %APPDATA% on Windows, ~/Library/Application Support on macOS, ~/.config on Linux.
    config: Option<PathBuf>,
    pub(super) home: Option<PathBuf>,
}

impl Places {
    pub(super) fn of(app: &AppHandle) -> Self {
        Places { config: app.path().config_dir().ok(), home: app.path().home_dir().ok() }
    }

    /// The folder whose presence says the agent is installed.
    pub(super) fn folder(&self, agent: Agent) -> Option<PathBuf> {
        match agent {
            Agent::Vscode => self.config.as_ref().map(|c| c.join("Code")),
            Agent::Cli => std::env::var_os("COPILOT_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| self.home.as_ref().map(|h| h.join(".copilot"))),
            Agent::Claude => self.config.as_ref().map(|c| c.join("Claude")),
        }
    }

    fn file(&self, agent: Agent) -> Option<PathBuf> {
        let folder = self.folder(agent)?;
        Some(match agent {
            Agent::Vscode => folder.join("User").join("mcp.json"),
            Agent::Cli => folder.join("mcp-config.json"),
            Agent::Claude => folder.join("claude_desktop_config.json"),
        })
    }

    fn insiders(&self) -> bool {
        self.config.as_ref().is_some_and(|c| c.join("Code - Insiders").is_dir())
    }
}

fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

/// Whether the configuration text already runs `command` as Quayside's server.
pub fn added(text: Option<&str>, agent: Agent, command: &str, gateway: bool) -> Added {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return Added::No };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else { return Added::Unreadable };
    let Some(entry) = root.get(agent.servers_key()).and_then(|s| s.get(SERVER)) else { return Added::No };
    // `--gateway` does nothing while the gateway is off, so an entry with it still counts then.
    let given = entry.get("args");
    let args_ok = given == Some(&args(true)) || (!gateway && given == Some(&args(false)));
    let runs_this = entry.get("command").and_then(Value::as_str).is_some_and(|c| same_path(c, command)) && args_ok;
    if runs_this { Added::Yes } else { Added::Outdated }
}

/// The configuration with Quayside's entry added or updated and everything else unchanged, or why
/// the file can't be edited.
pub fn merge(text: Option<&str>, agent: Agent, command: &str, gateway: bool) -> Result<String, String> {
    let mut root = match text.filter(|t| !t.trim().is_empty()) {
        None => Map::new(),
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(root)) => root,
            Ok(_) => return Err("it doesn't hold a JSON object".into()),
            Err(e) => return Err(format!("it isn't valid JSON ({e})")),
        },
    };
    let key = agent.servers_key();
    let servers = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else { return Err(format!("its \"{key}\" isn't a JSON object")) };
    match servers.get_mut(SERVER) {
        Some(Value::Object(entry)) => entry.extend(agent.entry(command, gateway)),
        _ => _ = servers.insert(SERVER.into(), Value::Object(agent.entry(command, gateway))),
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Adds or updates Quayside in the file, creating it (and its folder) if needed. The first time
/// Quayside changes an existing file it keeps a copy beside it as `<name>.quayside.bak`.
pub fn write(path: &Path, agent: Agent, command: &str, gateway: bool) -> Result<(), String> {
    let before = read(path).map_err(|e| format!("Quayside couldn't read {}: {e}", path.display()))?;
    let after = merge(before.as_deref(), agent, command, gateway).map_err(|why| format!("Quayside didn't change {} because {why}. Fix or remove the file, then try again.", path.display()))?;
    if before.as_deref() == Some(after.as_str()) {
        return Ok(());
    }
    if let Some(before) = &before {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let backup = path.with_file_name(format!("{name}.quayside.bak"));
        if !backup.exists() {
            persist::write_atomic(&backup, before.as_bytes()).map_err(|e| format!("Quayside couldn't back up {}: {e}", path.display()))?;
        }
    }
    persist::write_atomic(path, after.as_bytes()).map_err(|e| format!("Quayside couldn't save {}: {e}", path.display()))
}

fn command() -> EngineResult<String> {
    super::own_command().ok_or_else(|| EngineError::Io("Quayside couldn't find its own program.".into()))
}

fn setup(places: &Places, agent: Agent, command: &str, gateway: bool) -> AgentSetup {
    let path = places.file(agent);
    let added = match &path {
        Some(path) => match read(path) {
            Ok(text) => added(text.as_deref(), agent, command, gateway),
            Err(_) => Added::Unreadable,
        },
        None => Added::No,
    };
    AgentSetup {
        agent,
        installed: places.folder(agent).is_some_and(|f| f.is_dir()),
        insiders: agent == Agent::Vscode && places.insiders(),
        path: path.map(|p| p.display().to_string()),
        added,
        gateway,
    }
}

/// Each agent: whether it looks installed, and whether Quayside is in its configuration.
#[crate::telemetry::command]
pub fn mcp_agent_setups(app: AppHandle) -> EngineResult<Vec<AgentSetup>> {
    let (places, command, gateway) = (Places::of(&app), command()?, crate::gateway::on());
    Ok(Agent::ALL.iter().map(|&a| setup(&places, a, &command, gateway)).collect())
}

/// Adds Quayside to Copilot CLI's or Claude Desktop's configuration, or points it at this copy.
#[crate::telemetry::command]
pub fn mcp_add_to_agent(app: AppHandle, agent: Agent) -> EngineResult<AgentSetup> {
    if agent == Agent::Vscode {
        return Err(EngineError::InvalidInput("VS Code adds MCP servers itself. Use Add to VS Code instead.".into()));
    }
    let (places, command, gateway) = (Places::of(&app), command()?, crate::gateway::on());
    let path = places.file(agent).ok_or_else(|| EngineError::Io(format!("Quayside couldn't find where {} keeps its settings.", agent.label())))?;
    write(&path, agent, &command, gateway).map_err(EngineError::Io)?;
    Ok(setup(&places, agent, &command, gateway))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Program Files\Quayside\quayside.exe";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-agents-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn adding_keeps_every_other_server_and_setting_in_order() {
        let before = r#"{"theme":"dark","mcpServers":{"github":{"command":"gh","args":["mcp"]},"quayside":{"command":"old.exe","args":["mcp"],"env":{"A":"1"}}},"zzz":[1,2]}"#;
        let after: Value = serde_json::from_str(&merge(Some(before), Agent::Claude, EXE, false).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["zzz"], json!([1, 2]));
        assert_eq!(after["mcpServers"]["github"], json!({"command": "gh", "args": ["mcp"]}));
        assert_eq!(after["mcpServers"]["quayside"], json!({"command": EXE, "args": ["mcp"], "env": {"A": "1"}}));
        let keys: Vec<_> = after.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["theme", "mcpServers", "zzz"]);
    }

    #[test]
    fn each_agent_gets_its_own_shape() {
        let cli: Value = serde_json::from_str(&merge(None, Agent::Cli, EXE, false).unwrap()).unwrap();
        assert_eq!(cli, json!({"mcpServers": {"quayside": {"type": "local", "command": EXE, "args": ["mcp"], "tools": ["*"]}}}));
        let claude: Value = serde_json::from_str(&merge(Some("  \n"), Agent::Claude, EXE, false).unwrap()).unwrap();
        assert_eq!(claude, json!({"mcpServers": {"quayside": {"command": EXE, "args": ["mcp"]}}}));
    }

    #[test]
    fn files_that_arent_a_json_object_are_refused() {
        assert!(merge(Some("{ \"mcpServers\": "), Agent::Cli, EXE, false).unwrap_err().contains("isn't valid JSON"));
        assert!(merge(Some("[]"), Agent::Cli, EXE, false).is_err());
        assert!(merge(Some(r#"{"mcpServers":[]}"#), Agent::Cli, EXE, false).unwrap_err().contains("mcpServers"));
    }

    #[test]
    fn tells_added_from_outdated() {
        let ours = merge(None, Agent::Vscode, EXE, false).unwrap();
        assert_eq!(added(Some(&ours), Agent::Vscode, EXE, false), Added::Yes);
        assert_eq!(added(Some(&ours), Agent::Vscode, r"D:\elsewhere\quayside.exe", false), Added::Outdated);
        assert_eq!(added(Some(&ours), Agent::Cli, EXE, false), Added::No);
        assert_eq!(added(None, Agent::Cli, EXE, false), Added::No);
        assert_eq!(added(Some("// comment\n{}"), Agent::Vscode, EXE, false), Added::Unreadable);
    }

    #[test]
    fn with_the_gateway_on_the_entry_runs_mcp_gateway() {
        let cli: Value = serde_json::from_str(&merge(None, Agent::Cli, EXE, true).unwrap()).unwrap();
        assert_eq!(cli["mcpServers"]["quayside"]["args"], json!(["mcp", "--gateway"]));
        let without = merge(None, Agent::Cli, EXE, false).unwrap();
        assert_eq!(added(Some(&without), Agent::Cli, EXE, true), Added::Outdated, "turning the gateway on asks to update it");
        let with = merge(Some(&without), Agent::Cli, EXE, true).unwrap();
        assert_eq!(added(Some(&with), Agent::Cli, EXE, true), Added::Yes);
        assert_eq!(added(Some(&with), Agent::Cli, EXE, false), Added::Yes, "and turning it off again doesn't");
    }

    #[test]
    fn writes_create_the_file_update_it_and_back_up_the_original_once() {
        let dir = temp("write");
        let path = dir.join("nested").join("mcp-config.json");
        write(&path, Agent::Cli, "first.exe", false).unwrap();
        assert_eq!(added(read(&path).unwrap().as_deref(), Agent::Cli, "first.exe", false), Added::Yes);
        assert!(!path.with_file_name("mcp-config.json.quayside.bak").exists());

        let original = read(&path).unwrap().unwrap();
        write(&path, Agent::Cli, "second.exe", false).unwrap();
        write(&path, Agent::Cli, "third.exe", false).unwrap();
        assert_eq!(added(read(&path).unwrap().as_deref(), Agent::Cli, "third.exe", false), Added::Yes);
        assert_eq!(fs::read_to_string(path.with_file_name("mcp-config.json.quayside.bak")).unwrap(), original);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_files_are_left_exactly_as_they_were() {
        let dir = temp("invalid");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude_desktop_config.json");
        fs::write(&path, "{ broken").unwrap();
        let err = write(&path, Agent::Claude, EXE, false).unwrap_err();
        assert!(err.contains("didn't change") && err.contains("isn't valid JSON"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
