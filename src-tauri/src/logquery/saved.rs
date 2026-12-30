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

/// Whose queries, or what an alert rule watches: an app (a Compose project, or a Kubernetes app's
/// id), a container or a Podman pod by name, or a dev container by its folder and devcontainer.json.
/// Kept as `{ "kind": "app", "name": "shop" }`, as it always has been.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Scope {
    App {
        name: String,
    },
    Container {
        name: String,
    },
    Pod {
        name: String,
    },
    /// Named by the labels its containers carry (`devcontainer.local_folder` and
    /// `devcontainer.config_file`), so it's the same dev container after a rebuild makes a new
    /// container. `name` is what the Apps list calls it, and `key` its id there
    /// (`crate::devcontainers::key`), both worked out from the folder and configuration.
    DevContainer {
        name: String,
        folder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<String>,
        #[serde(default)]
        key: String,
    },
}

impl Default for Scope {
    fn default() -> Self {
        Scope::App { name: String::new() }
    }
}

const MAX_PATH: usize = 4096;

impl Scope {
    #[cfg(test)]
    pub fn app(name: impl Into<String>) -> Scope {
        Scope::App { name: name.into() }
    }

    #[cfg(test)]
    pub fn container(name: impl Into<String>) -> Scope {
        Scope::Container { name: name.into() }
    }

    pub fn name(&self) -> &str {
        match self {
            Scope::App { name } | Scope::Container { name } | Scope::Pod { name } | Scope::DevContainer { name, .. } => name,
        }
    }

    /// A Kubernetes app's namespace and name, from its id (`k8s/<namespace>/<name>`).
    pub fn kube_app(&self) -> Option<(&str, &str)> {
        match self {
            Scope::App { name } => crate::kube::parse_app_id(name),
            _ => None,
        }
    }

    /// What a person calls it: a Kubernetes app by its own name rather than its id.
    pub fn label(&self) -> &str {
        self.kube_app().map_or(self.name(), |(_, name)| name)
    }

    /// The scope as it's kept: trimmed, and refused when it can't be a name or a dev container's
    /// folder isn't a path.
    pub fn checked(&self) -> EngineResult<Scope> {
        let name = self.name().trim();
        if name.is_empty() || name.chars().count() > 256 || name.chars().any(char::is_control) {
            return Err(EngineError::InvalidInput("Give the app's or container's name.".into()));
        }
        let name = name.to_string();
        Ok(match self {
            Scope::App { .. } => Scope::App { name },
            Scope::Container { .. } => Scope::Container { name },
            Scope::Pod { .. } => Scope::Pod { name },
            Scope::DevContainer { folder, config, key, .. } => {
                let path = |p: &str| {
                    let p = p.trim();
                    (!p.is_empty() && p.chars().count() <= MAX_PATH && !p.chars().any(char::is_control)).then(|| p.to_string())
                };
                let folder = path(folder).ok_or_else(|| EngineError::InvalidInput("Give the dev container's folder.".into()))?;
                let config = match config.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                    Some(c) => Some(path(c).ok_or_else(|| EngineError::InvalidInput("That devcontainer.json isn't a path Quayside can use.".into()))?),
                    None => None,
                };
                Scope::DevContainer { name, folder, config, key: key.clone() }
            }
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
    let (name, query) = entry(name, query)?;
    {
        let _guard = LOCK.lock_safe();
        let mut store = load(data_dir);
        store.version = VERSION;
        let created_ms = now_ms();
        if let Some(same) = store.queries.iter_mut().find(|q| q.scope == scope && q.name.eq_ignore_ascii_case(&name)) {
            same.query = query;
            same.name = name;
            same.created_ms = created_ms;
        } else {
            if store.queries.iter().filter(|q| q.scope == scope).count() >= MAX_PER_SCOPE {
                return Err(full(&scope));
            }
            store.queries.push(Saved { id: new_id(created_ms), scope: scope.clone(), name, query, created_ms });
        }
        write(data_dir, &store)?;
    }
    Ok(list(data_dir, &scope))
}

/// A name and query as they're kept: the name trimmed, without control characters and at most
/// `MAX_NAME` long, and a query that reads.
fn entry(name: &str, query: &str) -> EngineResult<(String, String)> {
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
    Ok((name, query.to_string()))
}

fn full(scope: &Scope) -> EngineError {
    EngineError::InvalidInput(format!("{} has {MAX_PER_SCOPE} saved queries, the most it keeps. Remove one first.", scope.name()))
}

/// Puts back a query removed a moment ago (Undo) with its id and time, so it's where it was in the
/// list. What the window sends is checked as a new query is. Putting back one that's there already
/// changes nothing; one saved again under its name since, or a scope that's full, stays as it is.
pub fn restore(data_dir: &Path, removed: &Saved) -> EngineResult<Vec<Saved>> {
    let scope = removed.scope.checked()?;
    let (name, query) = entry(&removed.name, &removed.query)?;
    let id = removed.id.as_str();
    if id.is_empty() || id.len() > 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(EngineError::InvalidInput("That isn't a saved query's id.".into()));
    }
    if removed.created_ms <= 0 {
        return Err(EngineError::InvalidInput("That saved query has no time it was saved.".into()));
    }
    {
        let _guard = LOCK.lock_safe();
        let mut store = load(data_dir);
        if !store.queries.iter().any(|q| q.id == id) {
            if store.queries.iter().any(|q| q.scope == scope && q.name.eq_ignore_ascii_case(&name)) {
                return Err(EngineError::InvalidInput(format!("{name} was saved again since, so the one you removed can't come back.")));
            }
            if store.queries.iter().filter(|q| q.scope == scope).count() >= MAX_PER_SCOPE {
                return Err(full(&scope));
            }
            store.version = VERSION;
            store.queries.push(Saved { id: id.to_string(), scope: scope.clone(), name, query, created_ms: removed.created_ms });
            write(data_dir, &store)?;
        }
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
