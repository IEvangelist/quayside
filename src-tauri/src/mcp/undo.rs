//! Undo for the files agents change with edit_app_file. Before Quayside writes a file it keeps what
//! was there (or that nothing was) in `<data>/mcp/undo/`, with the sha256 of what it wrote. An undo
//! puts the old text back, or deletes a file the edit created, only while the file still holds
//! exactly what Quayside wrote, so nothing anyone changed since is lost.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    persist,
    security::sha256_hex,
};

/// How many changes are kept; older ones are dropped.
pub const KEEP: usize = 50;
/// The most a kept copy may hold. edit_app_file only edits files up to its own smaller cap.
const MAX_SNAPSHOT: usize = 1 << 20;

/// One reader or writer of the list at a time, so an undo can't race an edit.
static LOCK: Mutex<()> = Mutex::new(());

/// A change Quayside made for an agent, newest last in the list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEdit {
    pub id: String,
    pub at_ms: u64,
    /// The agent that asked, as its MCP client names itself, or Quayside's own assistant.
    pub client: String,
    pub engine: EngineKind,
    /// The app's name, or the build's image.
    pub owner: String,
    /// The build's id, for a build's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub path: PathBuf,
    /// The path as the agent gave it: relative to the app's or build's folder.
    pub shown: String,
    /// The change created the file, so undoing it deletes the file.
    pub created: bool,
    /// The sha256 of what Quayside wrote.
    pub written: String,
}

/// Whether a change can still be undone.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    /// The file still holds what Quayside wrote.
    Unchanged,
    /// Something changed it since.
    Changed,
    /// It no longer exists.
    Missing,
}

/// A change as the AI page lists it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEditView {
    #[serde(flatten)]
    pub edit: FileEdit,
    /// The full path, as Explorer shows it.
    pub location: String,
    pub state: FileState,
}

/// What an edit is about to change, before it's kept.
pub struct NewEdit<'a> {
    pub client: &'a str,
    pub engine: EngineKind,
    pub owner: &'a str,
    pub build: Option<&'a str>,
    pub path: &'a Path,
    pub shown: &'a str,
}

/// A change checked and ready to undo: the file as it is, and what goes back.
#[derive(Debug)]
pub struct Restore {
    pub edit: FileEdit,
    pub current: String,
    /// None: the change created the file, so it's deleted.
    pub previous: Option<String>,
}

fn folder(data: &Path) -> PathBuf {
    data.join("mcp").join("undo")
}

fn index(data: &Path) -> PathBuf {
    folder(data).join("index.json")
}

/// Ids are generated here, but the list is a file on disk, so one is checked before it names a file.
fn snapshot(data: &Path, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| folder(data).join(format!("{id}.before")))
}

fn load(data: &Path) -> Vec<FileEdit> {
    persist::load_json(&index(data)).unwrap_or_default()
}

fn save(data: &Path, edits: &[FileEdit]) -> Result<(), String> {
    persist::write_json(&index(data), edits).map_err(|e| format!("Quayside couldn't save its list of changes: {e}"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn display(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// The file's text now, or what stands in the way of undoing.
fn current(edit: &FileEdit) -> Result<String, FileState> {
    match fs::read(&edit.path) {
        Ok(bytes) if sha256_hex(&bytes) == edit.written => String::from_utf8(bytes).map_err(|_| FileState::Changed),
        Ok(_) => Err(FileState::Changed),
        Err(_) if !edit.path.exists() => Err(FileState::Missing),
        Err(_) => Err(FileState::Changed),
    }
}

fn state(edit: &FileEdit) -> FileState {
    current(edit).err().unwrap_or(FileState::Unchanged)
}

/// Keeps what a file holds now (`before`, or None when it doesn't exist yet) before Quayside writes
/// `text` there. Returns the change's id; if the write then fails, `discard` it.
pub fn keep(data: &Path, new: NewEdit, before: Option<&str>, text: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if before.is_some_and(|b| b.len() > MAX_SNAPSHOT) {
        return Err(format!("{} is too large for Quayside to keep a copy to undo with, so it didn't change it.", new.shown));
    }
    let _guard = LOCK.lock_safe();
    let at_ms = now_ms();
    let id = format!("{at_ms:x}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let kept = |e: String| format!("Quayside couldn't keep a copy of {} to undo with, so it didn't change it: {e}", new.shown);
    if let Some(before) = before {
        let file = snapshot(data, &id).ok_or_else(|| kept("bad id".into()))?;
        persist::write_atomic(&file, before.as_bytes()).map_err(|e| kept(e.to_string()))?;
    }
    let mut edits = load(data);
    edits.push(FileEdit {
        id: id.clone(),
        at_ms,
        client: new.client.to_string(),
        engine: new.engine,
        owner: new.owner.to_string(),
        build: new.build.map(str::to_string),
        path: new.path.to_path_buf(),
        shown: new.shown.to_string(),
        created: before.is_none(),
        written: sha256_hex(text.as_bytes()),
    });
    let dropped = edits.len().saturating_sub(KEEP);
    let old: Vec<FileEdit> = edits.drain(..dropped).collect();
    if let Err(e) = save(data, &edits) {
        if let Some(file) = snapshot(data, &id) {
            let _ = fs::remove_file(file);
        }
        return Err(kept(e));
    }
    for e in old {
        if let Some(file) = snapshot(data, &e.id) {
            let _ = fs::remove_file(file);
        }
    }
    Ok(id)
}

/// Forgets a change: its write failed, or it was undone.
fn forget(data: &Path, id: &str) {
    let mut edits = load(data);
    let len = edits.len();
    edits.retain(|e| e.id != id);
    if edits.len() != len {
        let _ = save(data, &edits);
    }
    if let Some(file) = snapshot(data, id) {
        let _ = fs::remove_file(file);
    }
}

/// Forgets a change whose write didn't happen.
pub fn discard(data: &Path, id: &str) {
    let _guard = LOCK.lock_safe();
    forget(data, id);
}

/// Every kept change, newest first, with whether it can still be undone.
pub fn list(data: &Path) -> Vec<FileEditView> {
    let _guard = LOCK.lock_safe();
    load(data).into_iter().rev().map(|edit| FileEditView { location: display(&edit.path), state: state(&edit), edit }).collect()
}

/// The newest kept change to a file.
pub fn latest(data: &Path, path: &Path) -> Option<FileEdit> {
    let _guard = LOCK.lock_safe();
    load(data).into_iter().rev().find(|e| e.path == path)
}

fn check(data: &Path, id: &str) -> Result<Restore, String> {
    let edit = load(data).into_iter().find(|e| e.id == id).ok_or("Quayside no longer has that change, so it can't undo it.")?;
    let current = current(&edit).map_err(|state| match state {
        FileState::Missing if edit.created => format!("{} was already deleted, so there's nothing to undo.", edit.shown),
        FileState::Missing => format!("{} no longer exists, so Quayside left it alone.", edit.shown),
        _ => format!("{} has changed since {} edited it, so Quayside left it as it is.", edit.shown, edit.client),
    })?;
    let previous = if edit.created {
        None
    } else {
        let file = snapshot(data, &edit.id).ok_or("Quayside's copy of that change is damaged, so it can't undo it.")?;
        let bytes = fs::read(file).map_err(|e| format!("Quayside couldn't read its copy of {}: {e}", edit.shown))?;
        Some(String::from_utf8(bytes).map_err(|_| format!("Quayside's copy of {} isn't text, so it can't undo the change.", edit.shown))?)
    };
    Ok(Restore { edit, current, previous })
}

/// Reads what undoing a change would do, without doing it.
pub fn prepare(data: &Path, id: &str) -> Result<Restore, String> {
    let _guard = LOCK.lock_safe();
    check(data, id)
}

/// Undoes a prepared change, checking again that the file still holds what Quayside wrote.
pub fn apply(data: &Path, restore: &Restore) -> Result<(), String> {
    let _guard = LOCK.lock_safe();
    let edit = &restore.edit;
    let now = check(data, &edit.id)?;
    if now.current != restore.current {
        return Err(format!("{} changed while the user was deciding, so Quayside left it as it is.", edit.shown));
    }
    match &now.previous {
        Some(previous) => persist::write_atomic(&edit.path, previous.as_bytes()).map_err(|e| format!("Quayside couldn't save {}: {e}", edit.shown))?,
        None => fs::remove_file(&edit.path).map_err(|e| format!("Quayside couldn't delete {}: {e}", edit.shown))?,
    }
    forget(data, &edit.id);
    Ok(())
}

/// Undoes one change right away.
pub fn undo(data: &Path, id: &str) -> Result<FileEdit, String> {
    let restore = prepare(data, id)?;
    apply(data, &restore)?;
    Ok(restore.edit)
}

/// The changes agents made to app files, newest first.
#[crate::telemetry::command]
pub fn mcp_file_edits(state: tauri::State<'_, crate::state::AppState>) -> Vec<FileEditView> {
    list(&state.data_dir())
}

/// Undoes one change. The user clicked Undo Change, so nothing more is asked.
#[crate::telemetry::command]
pub fn mcp_undo_file_edit(state: tauri::State<'_, crate::state::AppState>, id: String) -> EngineResult<FileEdit> {
    undo(&state.data_dir(), &id).map_err(EngineError::InvalidInput)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-undo-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn new<'a>(path: &'a Path, shown: &'a str) -> NewEdit<'a> {
        NewEdit { client: "Copilot", engine: EngineKind::Docker, owner: "shop", build: None, path, shown }
    }

    /// What edit_app_file does: keep, then write.
    fn edit(data: &Path, path: &Path, text: &str) -> String {
        let before = fs::read_to_string(path).ok();
        let id = keep(data, new(path, "compose.yaml"), before.as_deref(), text).unwrap();
        fs::write(path, text).unwrap();
        id
    }

    #[test]
    fn undo_puts_back_what_was_there() {
        let dir = temp("restore");
        let path = dir.join("compose.yaml");
        fs::write(&path, "services:\n  web:\n    image: nginx\n").unwrap();
        let id = edit(&dir, &path, "services:\n  web:\n    image: caddy\n");
        let listed = list(&dir);
        assert_eq!((listed.len(), listed[0].state, listed[0].edit.client.as_str()), (1, FileState::Unchanged, "Copilot"));
        assert!(!listed[0].location.starts_with(r"\\?\"));
        assert_eq!(undo(&dir, &id).unwrap().shown, "compose.yaml");
        assert_eq!(fs::read_to_string(&path).unwrap(), "services:\n  web:\n    image: nginx\n");
        assert!(list(&dir).is_empty(), "an undone change leaves the list");
        assert!(undo(&dir, &id).unwrap_err().contains("no longer has"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_refuses_once_the_file_changed() {
        let dir = temp("changed");
        let path = dir.join("compose.yaml");
        fs::write(&path, "a\n").unwrap();
        let id = edit(&dir, &path, "b\n");
        fs::write(&path, "b\nc\n").unwrap();
        assert_eq!(list(&dir)[0].state, FileState::Changed);
        assert!(undo(&dir, &id).unwrap_err().contains("has changed since Copilot edited it"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "b\nc\n", "the newer text stays");

        let restore = {
            fs::write(&path, "b\n").unwrap();
            prepare(&dir, &id).unwrap()
        };
        fs::write(&path, "b\nd\n").unwrap();
        assert!(apply(&dir, &restore).unwrap_err().contains("has changed since"), "checked again right before writing");
        fs::remove_file(&path).unwrap();
        assert_eq!(list(&dir)[0].state, FileState::Missing);
        assert!(undo(&dir, &id).unwrap_err().contains("no longer exists"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undoing_a_created_file_deletes_it() {
        let dir = temp("created");
        let path = dir.join(".dockerignore");
        let id = keep(&dir, new(&path, ".dockerignore"), None, "node_modules\n").unwrap();
        fs::write(&path, "node_modules\n").unwrap();
        assert!(list(&dir)[0].edit.created);
        undo(&dir, &id).unwrap();
        assert!(!path.exists());

        let id = keep(&dir, new(&path, ".dockerignore"), None, "node_modules\n").unwrap();
        fs::write(&path, "node_modules\n.git\n").unwrap();
        assert!(undo(&dir, &id).is_err() && path.exists(), "a file changed since isn't deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_newest_changes_are_kept() {
        let dir = temp("prune");
        let path = dir.join("Dockerfile");
        fs::write(&path, "FROM alpine\n").unwrap();
        let ids: Vec<String> = (0..KEEP + 3).map(|i| edit(&dir, &path, &format!("FROM alpine:3.{i}\n"))).collect();
        let listed = list(&dir);
        assert_eq!(listed.len(), KEEP);
        assert_eq!(listed[0].edit.id, ids[ids.len() - 1], "newest first");
        assert_eq!(listed[KEEP - 1].edit.id, ids[3]);
        let kept = fs::read_dir(folder(&dir)).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "before")).count();
        assert_eq!(kept, KEEP, "dropped changes' copies are deleted");
        assert_eq!(latest(&dir, &path).map(|e| e.id), ids.last().cloned());

        // Undoing the newest makes the one before it undoable, back to the first kept.
        undo(&dir, &ids[ids.len() - 1]).unwrap();
        assert_eq!(list(&dir)[0].state, FileState::Unchanged);
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("FROM alpine:3.{}\n", KEEP + 1));

        discard(&dir, &ids[ids.len() - 2]);
        assert_eq!(list(&dir).len(), KEEP - 2);
        assert!(keep(&dir, new(&path, "Dockerfile"), Some(&"x".repeat(MAX_SNAPSHOT + 1)), "y").unwrap_err().contains("too large"));
        let _ = fs::remove_dir_all(&dir);
    }
}
