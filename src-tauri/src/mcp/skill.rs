//! Quayside's agent skill: a SKILL.md that tells an agent how to use Quayside's MCP server well,
//! installed as `quayside` in the personal skills folder VS Code and the Copilot CLI read
//! (~/.copilot/skills). Quayside keeps a hash of what it wrote, so it can tell an older copy it may
//! update from one the user changed, which it replaces only when the user presses Update.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use super::agents::{Agent, Places};
use crate::{
    engine::error::{EngineError, EngineResult},
    persist,
    state::AppState,
};

pub const SKILL: &str = include_str!("../../skills/quayside/SKILL.md");
const NAME: &str = "quayside";
const FILE: &str = "SKILL.md";
/// The hash of what Quayside last wrote to each SKILL.md, by path, in Quayside's data folder.
const RECORD: &str = "agent-skills.json";

/// The agents that read skills from a folder Quayside can write to.
const AGENTS: [Agent; 2] = [Agent::Vscode, Agent::Cli];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Installed {
    No,
    /// This version of Quayside's skill.
    Yes,
    /// An older version Quayside wrote, unchanged since.
    Outdated,
    /// A SKILL.md Quayside didn't write, or one changed since it did.
    Modified,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSetup {
    agent: Agent,
    path: Option<String>,
    installed: Installed,
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Where the SKILL.md at a path stands, given the hash Quayside recorded when it last wrote it.
pub fn installed(current: Option<&str>, recorded: Option<&str>) -> Installed {
    match current {
        None => Installed::No,
        Some(text) if text == SKILL => Installed::Yes,
        Some(text) if recorded == Some(digest(text).as_str()) => Installed::Outdated,
        Some(_) => Installed::Modified,
    }
}

/// The folder an agent reads personal skills from.
fn skills_dir(places: &Places, agent: Agent) -> Option<PathBuf> {
    match agent {
        Agent::Vscode => places.home.as_ref().map(|h| h.join(".copilot").join("skills")),
        Agent::Cli => places.folder(Agent::Cli).map(|f| f.join("skills")),
        Agent::Claude => None,
    }
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn recorded(record: &Path, file: &Path) -> Option<String> {
    persist::load_json::<BTreeMap<String, String>>(record)?.remove(&file.display().to_string())
}

/// Writes the skill's folder. A new folder appears whole: it's written beside its final name, then
/// renamed into place, so an agent never loads half of it.
fn write_skill(folder: &Path, file: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return persist::write_atomic(file, SKILL.as_bytes());
    }
    let parent = folder.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no skills folder"))?;
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".{NAME}-{}.tmp", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let result = (|| {
        fs::create_dir(&staging)?;
        persist::write_atomic(&staging.join(FILE), SKILL.as_bytes())?;
        fs::rename(&staging, folder)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

/// Puts this version of the skill in `dir/quayside`. A SKILL.md the user changed is replaced only
/// with `replace`, and their copy is kept beside it as `SKILL.md.quayside.bak`.
pub fn install(dir: &Path, record: &Path, replace: bool) -> Result<(), String> {
    let folder = dir.join(NAME);
    let file = folder.join(FILE);
    let current = read(&file).map_err(|e| format!("Quayside couldn't read {}: {e}", file.display()))?;
    match installed(current.as_deref(), recorded(record, &file).as_deref()) {
        Installed::Yes => {}
        Installed::Modified if !replace => return Err(format!("{} changed since Quayside wrote it, so Quayside left it alone.", file.display())),
        state => {
            if let (Installed::Modified, Some(text)) = (state, &current) {
                persist::write_atomic(&folder.join(format!("{FILE}.quayside.bak")), text.as_bytes())
                    .map_err(|e| format!("Quayside couldn't back up {}: {e}", file.display()))?;
            }
            write_skill(&folder, &file).map_err(|e| format!("Quayside couldn't save {}: {e}", file.display()))?;
        }
    }
    let mut hashes = persist::load_json::<BTreeMap<String, String>>(record).unwrap_or_default();
    hashes.insert(file.display().to_string(), digest(SKILL));
    persist::write_json(record, &hashes).map_err(|e| format!("Quayside saved the skill but couldn't note that it did: {e}"))
}

fn setup(places: &Places, record: &Path, agent: Agent) -> SkillSetup {
    let file = skills_dir(places, agent).map(|d| d.join(NAME).join(FILE));
    let installed = match &file {
        Some(f) => match read(f) {
            Ok(text) => installed(text.as_deref(), recorded(record, f).as_deref()),
            Err(_) => Installed::Modified,
        },
        None => Installed::No,
    };
    SkillSetup { agent, path: file.map(|f| f.display().to_string()), installed }
}

fn record(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().data_dir().join(RECORD)
}

/// For each agent that reads skills from a folder: where Quayside's skill goes and whether it's there.
#[crate::telemetry::command]
pub fn mcp_skill_setups(app: AppHandle) -> Vec<SkillSetup> {
    let (places, record) = (Places::of(&app), record(&app));
    AGENTS.iter().map(|&a| setup(&places, &record, a)).collect()
}

/// Adds Quayside's skill for an agent, or updates it. `replace` lets it overwrite a SKILL.md the user changed.
#[crate::telemetry::command]
pub fn mcp_add_skill(app: AppHandle, agent: Agent, replace: bool) -> EngineResult<SkillSetup> {
    let (places, record) = (Places::of(&app), record(&app));
    let dir = skills_dir(&places, agent)
        .ok_or_else(|| EngineError::InvalidInput(format!("{} doesn't read skills from a folder Quayside can add to.", agent.label())))?;
    install(&dir, &record, replace).map_err(EngineError::Io)?;
    Ok(setup(&places, &record, agent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-skill-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_skill_is_small_and_named_for_its_folder() {
        assert!(SKILL.len() < 4096, "{} bytes", SKILL.len());
        let front = SKILL.trim_start().strip_prefix("---").and_then(|rest| rest.split("\n---").next()).unwrap();
        assert!(front.lines().any(|l| l.trim() == format!("name: {NAME}")));
        let description = front.lines().find_map(|l| l.trim().strip_prefix("description: ")).unwrap();
        assert!(!description.is_empty() && description.len() <= 1024);
    }

    #[test]
    fn tells_current_outdated_and_changed_copies_apart() {
        let old = "---\nname: quayside\n---\nOld text.\n";
        assert_eq!(installed(None, None), Installed::No);
        assert_eq!(installed(Some(SKILL), None), Installed::Yes);
        assert_eq!(installed(Some(old), Some(&digest(old))), Installed::Outdated);
        assert_eq!(installed(Some(old), None), Installed::Modified);
        assert_eq!(installed(Some("edited"), Some(&digest(old))), Installed::Modified);
    }

    #[test]
    fn installs_updates_and_replaces_changes_only_when_asked() {
        let dir = temp("install");
        let record = dir.join("data").join(RECORD);
        let skills = dir.join("skills");
        let file = skills.join(NAME).join(FILE);

        install(&skills, &record, false).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
        assert_eq!(fs::read_dir(&skills).unwrap().count(), 1, "the staging folder is gone");

        // An older copy Quayside wrote updates without asking.
        let old = "---\nname: quayside\n---\nOld text.\n";
        fs::write(&file, old).unwrap();
        persist::write_json(&record, &BTreeMap::from([(file.display().to_string(), digest(old))])).unwrap();
        assert_eq!(installed(Some(old), recorded(&record, &file).as_deref()), Installed::Outdated);
        install(&skills, &record, false).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);

        // A copy the user edited stays until they ask, then is kept as a backup.
        fs::write(&file, "my notes").unwrap();
        assert!(install(&skills, &record, false).unwrap_err().contains("left it alone"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "my notes");
        install(&skills, &record, true).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
        assert_eq!(fs::read_to_string(file.with_file_name("SKILL.md.quayside.bak")).unwrap(), "my notes");
        let _ = fs::remove_dir_all(&dir);
    }
}
