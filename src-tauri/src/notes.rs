//! Short facts the user or an agent saved about an app ("db takes 40 s to start on this PC"), kept
//! per engine and Compose app name, or per Kubernetes app id. Assists and MCP prompts include them,
//! so every agent starts with what was learned before.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{
    ai::redact::{MASK, redact},
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

/// The longest note, in characters.
pub const MAX_TEXT: usize = 500;
/// The most notes one app keeps.
pub const MAX_NOTES: usize = 50;
const FILE: &str = "app-notes.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub text: String,
    /// The agent that saved it (its MCP client's name, or "Quayside AI"); `None` when the user did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub created_ms: u64,
}

impl Note {
    /// Who saved it, in words.
    pub fn by(&self) -> &str {
        self.agent.as_deref().unwrap_or("the user")
    }
}

/// Every app's notes, oldest first, by `key`.
type Store = BTreeMap<String, Vec<Note>>;

/// Serializes read-modify-write so two saves at once can't lose one.
static LOCK: Mutex<()> = Mutex::new(());

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

fn is_kube(app: &str) -> bool {
    app.starts_with("k8s/")
}

/// `docker/shop` for a Compose app; a Kubernetes app's id (`k8s/<namespace>/<name>`) as it is, on any engine.
fn key(engine: Option<EngineKind>, app: &str) -> EngineResult<String> {
    let app = app.trim();
    if app.is_empty() || app.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Give the app's name.".into()));
    }
    if is_kube(app) {
        return Ok(app.to_string());
    }
    let engine = engine.ok_or_else(|| EngineError::InvalidInput("Notes on a Compose app need its engine.".into()))?;
    let word = serde_json::to_value(engine).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    Ok(format!("{word}/{app}"))
}

fn load(data_dir: &Path) -> Store {
    crate::persist::load_json(&path(data_dir)).unwrap_or_default()
}

/// An app's notes, newest first. A name that can't be a key has none.
pub fn list(data_dir: &Path, engine: Option<EngineKind>, app: &str) -> Vec<Note> {
    let Ok(key) = key(engine, app) else { return Vec::new() };
    let _guard = LOCK.lock_safe();
    let mut notes = load(data_dir).remove(&key).unwrap_or_default();
    notes.reverse();
    notes
}

/// Characters that reorder or hide text, which a note shown to the user or an agent mustn't carry.
fn hides_text(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// The text to save: trimmed, plain, secrets masked. Refuses what's empty, too long or mostly secret.
pub fn clean(text: &str) -> EngineResult<String> {
    let text = text.replace("\r\n", "\n");
    let text = text.trim();
    if text.is_empty() {
        return Err(EngineError::InvalidInput("Write the note first.".into()));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(EngineError::InvalidInput(format!("A note can be at most {MAX_TEXT} characters.")));
    }
    if text.chars().any(|c| (c.is_control() && c != '\n') || hides_text(c)) {
        return Err(EngineError::InvalidInput("A note is plain text: no tabs, control characters or invisible characters.".into()));
    }
    let r = redact(text);
    let visible = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
    if r.count > 0 && visible(&r.text.replace(MASK, "")) * 2 < visible(text) {
        return Err(EngineError::InvalidInput("That note is mostly a secret, so Quayside won't save it. Notes go to AI assistants; keep secrets out of them.".into()));
    }
    Ok(r.text)
}

/// An agent's name as it's saved: one line, short.
fn agent_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !hides_text(*c)).take(60).collect();
    match name.trim() {
        "" => "An agent".into(),
        n => n.to_string(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn new_id(created_ms: u64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{created_ms:x}{:04x}", NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

/// Saves a note. `agent` is `None` for the user. Returns the note as saved, secrets masked.
pub fn add(data_dir: &Path, engine: Option<EngineKind>, app: &str, text: &str, agent: Option<&str>) -> EngineResult<Note> {
    let key = key(engine, app)?;
    let text = clean(text)?;
    let _guard = LOCK.lock_safe();
    let mut store = load(data_dir);
    let notes = store.entry(key).or_default();
    if notes.len() >= MAX_NOTES {
        return Err(EngineError::InvalidInput(format!("{} has {MAX_NOTES} notes, the most an app keeps. Delete one first.", app.trim())));
    }
    let created_ms = now_ms();
    let note = Note { id: new_id(created_ms), text, agent: agent.map(agent_name), created_ms };
    notes.push(note.clone());
    crate::persist::write_json(&path(data_dir), &store).map_err(|e| EngineError::Io(format!("Quayside couldn't save the note: {e}")))?;
    Ok(note)
}

/// Deletes one note; returns it, or `None` when it's already gone.
pub fn remove(data_dir: &Path, engine: Option<EngineKind>, app: &str, id: &str) -> EngineResult<Option<Note>> {
    let key = key(engine, app)?;
    let _guard = LOCK.lock_safe();
    let mut store = load(data_dir);
    let Some(notes) = store.get_mut(&key) else { return Ok(None) };
    let Some(at) = notes.iter().position(|n| n.id == id) else { return Ok(None) };
    let gone = notes.remove(at);
    if notes.is_empty() {
        store.remove(&key);
    }
    crate::persist::write_json(&path(data_dir), &store).map_err(|e| EngineError::Io(format!("Quayside couldn't delete the note: {e}")))?;
    Ok(Some(gone))
}

#[crate::telemetry::command]
pub fn app_notes(state: State<'_, AppState>, engine: EngineKind, app: String) -> Vec<Note> {
    list(&state.data_dir(), Some(engine), &app)
}

#[crate::telemetry::command]
pub fn app_note_add(state: State<'_, AppState>, engine: EngineKind, app: String, text: String) -> EngineResult<Note> {
    add(&state.data_dir(), Some(engine), &app, &text, None)
}

#[crate::telemetry::command]
pub fn app_note_delete(state: State<'_, AppState>, engine: EngineKind, app: String, id: String) -> EngineResult<()> {
    remove(&state.data_dir(), Some(engine), &app, &id).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn notes_are_kept_per_engine_and_app_newest_first() {
        let dir = temp("keys");
        add(&dir, Some(EngineKind::Docker), "shop", "db takes 40 s to start", None).unwrap();
        add(&dir, Some(EngineKind::Docker), "shop", "api needs the VPN", Some("Visual Studio Code")).unwrap();
        add(&dir, Some(EngineKind::Podman), "shop", "podman only", None).unwrap();
        add(&dir, None, "k8s/default/shop", "on the cluster", Some("Quayside AI")).unwrap();
        let docker = list(&dir, Some(EngineKind::Docker), "shop");
        assert_eq!(docker.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["api needs the VPN", "db takes 40 s to start"]);
        assert_eq!((docker[0].by(), docker[1].by()), ("Visual Studio Code", "the user"));
        assert_eq!(list(&dir, Some(EngineKind::Podman), "shop").len(), 1);
        assert!(list(&dir, Some(EngineKind::Wslc), "shop").is_empty());
        // A Kubernetes app's notes don't depend on the engine.
        assert_eq!(list(&dir, Some(EngineKind::Wslc), "k8s/default/shop")[0].text, "on the cluster");
        assert!(add(&dir, None, "shop", "x", None).is_err(), "a Compose app needs its engine");

        let id = docker[1].id.clone();
        assert_eq!(remove(&dir, Some(EngineKind::Docker), "shop", &id).unwrap().unwrap().text, "db takes 40 s to start");
        assert_eq!(remove(&dir, Some(EngineKind::Docker), "shop", &id).unwrap(), None);
        assert_eq!(list(&dir, Some(EngineKind::Docker), "shop").len(), 1);
        // Saved whole, with no temp files left behind.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_are_plain_short_capped_and_hide_secrets() {
        let dir = temp("rules");
        let saved = add(&dir, Some(EngineKind::Docker), "shop", "  the sandbox login is DB_PASSWORD=hunter2 for now\r\nask Sam  ", None).unwrap();
        assert_eq!(saved.text, "the sandbox login is DB_PASSWORD=[redacted] for now\nask Sam");
        assert!(!std::fs::read_to_string(dir.join(FILE)).unwrap().contains("hunter2"));
        assert!(add(&dir, Some(EngineKind::Docker), "shop", "ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD", None).unwrap_err().to_string().contains("mostly a secret"));
        assert!(add(&dir, Some(EngineKind::Docker), "shop", "   ", None).is_err());
        assert!(add(&dir, Some(EngineKind::Docker), "shop", &"x".repeat(MAX_TEXT + 1), None).is_err());
        assert!(add(&dir, Some(EngineKind::Docker), "shop", &"é".repeat(MAX_TEXT), None).is_ok(), "the limit counts characters");
        assert!(add(&dir, Some(EngineKind::Docker), "shop", "tab\there", None).is_err());
        assert!(add(&dir, Some(EngineKind::Docker), "shop", "safe\u{202E}txt.exe", None).is_err());
        let agent = add(&dir, Some(EngineKind::Docker), "shop", "ok", Some("Bad\u{1b}[31m agent")).unwrap();
        assert_eq!(agent.agent.as_deref(), Some("Bad[31m agent"));
        while list(&dir, Some(EngineKind::Docker), "shop").len() < MAX_NOTES {
            add(&dir, Some(EngineKind::Docker), "shop", "filler", None).unwrap();
        }
        assert!(add(&dir, Some(EngineKind::Docker), "shop", "one too many", None).unwrap_err().to_string().contains("Delete one first"));
        assert!(add(&dir, Some(EngineKind::Docker), "web", "another app has room", None).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
