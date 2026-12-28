//! Saved queries, per app or per container (`log-queries.json` in the data folder). An app's are
//! shared by its merged logs and every one of its containers' Logs tabs. They don't depend on the
//! engine: an app is the same project wherever it runs.

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};

use super::{eval, now_ms};
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

pub const FILE: &str = "log-queries.json";
/// The most queries one app or container keeps.
pub const MAX_PER_SCOPE: usize = 50;
const MAX_NAME: usize = 60;
const VERSION: u32 = 1;

/// Whose queries: an app (a Compose project, or a Kubernetes app's id) or a container, by name.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(tag = "kind", content = "name", rename_all = "camelCase")]
pub enum Scope {
    App(String),
    Container(String),
}

impl Default for Scope {
    fn default() -> Self {
        Scope::App(String::new())
    }
}

impl Scope {
    pub fn name(&self) -> &str {
        match self {
            Scope::App(n) | Scope::Container(n) => n,
        }
    }

    /// The scope as it's kept: trimmed, and refused when it can't be a name.
    pub fn checked(&self) -> EngineResult<Scope> {
        let name = self.name().trim();
        if name.is_empty() || name.chars().count() > 256 || name.chars().any(char::is_control) {
            return Err(EngineError::InvalidInput("Give the app's or container's name.".into()));
        }
        Ok(match self {
            Scope::App(_) => Scope::App(name.to_string()),
            Scope::Container(_) => Scope::Container(name.to_string()),
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub id: String,
    pub scope: Scope,
    pub name: String,
    pub query: String,
    pub created_ms: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub version: u32,
    pub queries: Vec<Saved>,
}

/// Serializes read-modify-write so two saves at once can't lose one.
static LOCK: Mutex<()> = Mutex::new(());

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

fn load(data_dir: &Path) -> Store {
    crate::persist::load_json(&path(data_dir)).unwrap_or_default()
}

fn write(data_dir: &Path, store: &Store) -> EngineResult<()> {
    crate::persist::write_json(&path(data_dir), store).map_err(|e| EngineError::Io(format!("Quayside couldn't save the query: {e}")))
}

fn new_id(created_ms: i64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{created_ms:x}{:04x}", NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

/// An app's or container's saved queries, newest first.
pub fn list(data_dir: &Path, scope: &Scope) -> Vec<Saved> {
    let Ok(scope) = scope.checked() else { return Vec::new() };
    let _guard = LOCK.lock_safe();
    let mut out: Vec<Saved> = load(data_dir).queries.into_iter().filter(|q| q.scope == scope).collect();
    out.sort_by_key(|q| std::cmp::Reverse(q.created_ms));
    out
}

/// Saves a query under a name. Saving a name the scope already has replaces that query.
pub fn add(data_dir: &Path, scope: &Scope, name: &str, query: &str) -> EngineResult<Vec<Saved>> {
    let scope = scope.checked()?;
    let name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if name.is_empty() {
        return Err(EngineError::InvalidInput("Name the query.".into()));
    }
    if name.chars().count() > MAX_NAME {
        return Err(EngineError::InvalidInput(format!("A name can be up to {MAX_NAME} characters.")));
    }
    let query = query.trim();
    match eval::compile(query, now_ms()) {
        Ok(Some(_)) => {}
        Ok(None) => return Err(EngineError::InvalidInput("Write a query to save.".into())),
        Err(e) => return Err(EngineError::InvalidInput(format!("The query doesn't read: {e}"))),
    }
    {
        let _guard = LOCK.lock_safe();
        let mut store = load(data_dir);
        store.version = VERSION;
        let created_ms = now_ms();
        if let Some(same) = store.queries.iter_mut().find(|q| q.scope == scope && q.name.eq_ignore_ascii_case(&name)) {
            same.query = query.to_string();
            same.name = name;
            same.created_ms = created_ms;
        } else {
            if store.queries.iter().filter(|q| q.scope == scope).count() >= MAX_PER_SCOPE {
                return Err(EngineError::InvalidInput(format!("{} has {MAX_PER_SCOPE} saved queries, the most it keeps. Remove one first.", scope.name())));
            }
            store.queries.push(Saved { id: new_id(created_ms), scope: scope.clone(), name, query: query.to_string(), created_ms });
        }
        write(data_dir, &store)?;
    }
    Ok(list(data_dir, &scope))
}

/// Removes a saved query, and returns what its scope has left.
pub fn remove(data_dir: &Path, scope: &Scope, id: &str) -> EngineResult<Vec<Saved>> {
    let scope = scope.checked()?;
    {
        let _guard = LOCK.lock_safe();
        let mut store = load(data_dir);
        let before = store.queries.len();
        store.queries.retain(|q| !(q.id == id && q.scope == scope));
        if store.queries.len() != before {
            write(data_dir, &store)?;
        }
    }
    Ok(list(data_dir, &scope))
}
