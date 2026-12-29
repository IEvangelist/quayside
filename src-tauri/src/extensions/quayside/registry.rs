//! Which Quayside extensions are installed, where their files are and what each was granted:
//! `quayside-extensions/registry.json` in the data folder. It's kept in memory once read, since
//! the bridge looks an extension up on every call.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use serde::{Deserialize, Serialize};

use super::manifest::{self, Manifest, Problem};
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    persist,
};

/// The folder in the data folder that holds the registry, installed files and staging.
pub const DIR: &str = "quayside-extensions";
const FILE: &str = "registry.json";

/// Where an extension came from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Source {
    /// Dev mode: served from this folder, and read again when it changes.
    Folder { path: String },
    /// Copied out of this image when it was installed.
    Image {
        image: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub manifest: Manifest,
    pub source: Source,
    /// The permissions the user allowed: the manifest's when they reviewed it.
    pub granted: Vec<String>,
    pub enabled: bool,
    pub installed_ms: u64,
    pub updated_ms: u64,
    /// A newer manifest from its folder that asks for more than `granted`, waiting for review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Manifest>,
}

impl Installed {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn dev(&self) -> bool {
        matches!(self.source, Source::Folder { .. })
    }

    /// The folder its files are served from.
    pub fn root(&self, data_dir: &Path) -> PathBuf {
        match &self.source {
            Source::Folder { path } => PathBuf::from(path),
            Source::Image { .. } => files(data_dir, &self.manifest.id),
        }
    }

    pub fn has(&self, permission: &str) -> bool {
        self.granted.iter().any(|g| g == permission)
    }

    /// The hosts it may fetch from.
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        manifest::hosts_of(&self.granted)
    }

    /// Permissions `manifest` asks for that it hasn't been granted.
    pub fn more(&self, manifest: &Manifest) -> Vec<String> {
        manifest.permissions.iter().filter(|p| !self.has(p)).cloned().collect()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    #[serde(default = "first")]
    pub version: u32,
    #[serde(default)]
    pub extensions: Vec<Installed>,
}

fn first() -> u32 {
    1
}

impl Default for Registry {
    fn default() -> Self {
        Registry { version: first(), extensions: Vec::new() }
    }
}

impl Registry {
    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.extensions.iter().find(|e| e.id() == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Installed> {
        self.extensions.iter_mut().find(|e| e.id() == id)
    }

    /// Adds an extension, or replaces the one with its id.
    pub fn put(&mut self, installed: Installed) {
        match self.extensions.iter_mut().find(|e| e.id() == installed.id()) {
            Some(slot) => *slot = installed,
            None => self.extensions.push(installed),
        }
        self.extensions.sort_by(|a, b| a.manifest.name.to_lowercase().cmp(&b.manifest.name.to_lowercase()).then_with(|| a.id().cmp(b.id())));
    }

    pub fn remove(&mut self, id: &str) -> Option<Installed> {
        let at = self.extensions.iter().position(|e| e.id() == id)?;
        Some(self.extensions.remove(at))
    }
}

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// Where an extension installed from an image keeps its files.
pub fn files(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join("installed").join(id)
}

/// Where an image's files wait while the user reviews them.
pub fn staging(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join(".staging").join(id)
}

/// What was reviewed, kept beside the staged files until it's installed or discarded.
pub fn staged_record(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join(".staging").join(format!("{id}.json"))
}

/// Where Quayside writes the Compose override for an extension's backend, outside its own folder.
pub fn backend_dir(data_dir: &Path, id: &str) -> PathBuf {
    root(data_dir).join("backends").join(id)
}

static CACHE: LazyLock<Mutex<BTreeMap<PathBuf, Registry>>> = LazyLock::new(Default::default);
/// Serializes read-modify-write, so two changes at once can't lose one.
static WRITE: Mutex<()> = Mutex::new(());
/// Counts changes: installs, removals, grants, and problems found in a dev folder.
static CHANGES: LazyLock<tokio::sync::watch::Sender<u64>> = LazyLock::new(|| tokio::sync::watch::channel(0).0);
/// What's wrong with each dev folder's manifest right now, by id. Not saved: it's read again.
static PROBLEMS: LazyLock<Mutex<BTreeMap<String, Vec<Problem>>>> = LazyLock::new(Default::default);

fn file(data_dir: &Path) -> PathBuf {
    root(data_dir).join(FILE)
}

/// Every installed extension, from memory once read.
pub fn read(data_dir: &Path) -> Registry {
    let path = file(data_dir);
    if let Some(registry) = CACHE.lock_safe().get(&path) {
        return registry.clone();
    }
    let loaded: Registry = persist::load_json(&path).unwrap_or_default();
    CACHE.lock_safe().entry(path).or_insert(loaded).clone()
}

/// One installed extension.
pub fn find(data_dir: &Path, id: &str) -> Option<Installed> {
    let path = file(data_dir);
    if let Some(registry) = CACHE.lock_safe().get(&path) {
        return registry.get(id).cloned();
    }
    read(data_dir).get(id).cloned()
}

/// Changes the registry and saves it, under one lock.
pub fn change<T>(data_dir: &Path, f: impl FnOnce(&mut Registry) -> EngineResult<T>) -> EngineResult<T> {
    let _write = WRITE.lock_safe();
    let path = file(data_dir);
    let mut next = read(data_dir);
    let out = f(&mut next)?;
    persist::write_json(&path, &next).map_err(|e| EngineError::Io(format!("Quayside couldn't save its extensions: {e}")))?;
    CACHE.lock_safe().insert(path, next);
    changed();
    Ok(out)
}

/// Saves one extension, as tests set the registry up.
#[cfg(test)]
pub fn put(data_dir: &Path, installed: Installed) {
    change(data_dir, |r| {
        r.put(installed);
        Ok(())
    })
    .unwrap();
}

/// Tells whoever follows the registry (MCP connections, the dev folder watcher) that it changed.
pub fn changed() {
    CHANGES.send_modify(|n| *n = n.wrapping_add(1));
}

pub fn subscribe() -> tokio::sync::watch::Receiver<u64> {
    CHANGES.subscribe()
}

/// What's wrong with a dev folder's manifest now, if anything.
pub fn problems(id: &str) -> Vec<Problem> {
    PROBLEMS.lock_safe().get(id).cloned().unwrap_or_default()
}

/// Records what's wrong with a dev folder's manifest, or that nothing is. True when that changed.
pub fn set_problems(id: &str, problems: Vec<Problem>) -> bool {
    let mut all = PROBLEMS.lock_safe();
    let before = all.get(id).cloned().unwrap_or_default();
    if before == problems {
        return false;
    }
    if problems.is_empty() {
        all.remove(id);
    } else {
        all.insert(id.to_string(), problems);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_registry_still_reads() {
        let registry: Registry = persist::fixtures::load("v0.12.0/quayside-extensions.json");
        assert_eq!(registry.version, 1);
        assert_eq!(registry.extensions.len(), 2);
        let hello = registry.get("hello").unwrap();
        assert!(hello.dev() && hello.enabled && hello.pending.is_some());
        assert_eq!(hello.more(hello.pending.as_ref().unwrap()), ["containers:act"]);
        assert_eq!(hello.hosts().collect::<Vec<_>>(), ["api.github.com"]);
        let lens = registry.get("log-lens").unwrap();
        assert!(!lens.dev() && !lens.enabled);
        assert!(matches!(&lens.source, Source::Image { digest: Some(d), .. } if d.starts_with("sha256:")));
        assert_eq!(lens.root(Path::new("/data")), Path::new("/data").join(DIR).join("installed").join("log-lens"));
    }

    #[test]
    fn changes_are_saved_and_kept_in_order() {
        let dir = std::env::temp_dir().join(format!("quayside-qext-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shipped: Registry = persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let seen = subscribe();
        for e in shipped.extensions.iter().rev() {
            put(&dir, e.clone());
        }
        assert!(seen.has_changed().unwrap(), "followers hear of it");
        let names: Vec<String> = read(&dir).extensions.iter().map(|e| e.manifest.name.clone()).collect();
        assert_eq!(names, ["Hello", "Log Lens"], "kept by name");
        CACHE.lock_safe().clear();
        assert_eq!(read(&dir), shipped, "what was saved reads back");
        assert!(change(&dir, |r| Ok(r.remove("hello").is_some())).unwrap());
        assert!(find(&dir, "hello").is_none() && find(&dir, "log-lens").is_some());
        assert!(change(&dir, |_| Err::<(), _>(EngineError::InvalidInput("no".into()))).is_err());
        assert!(find(&dir, "log-lens").is_some(), "a failed change saves nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn problems_are_kept_until_the_folder_reads_again() {
        assert!(set_problems("probe-test", vec![Problem { path: "id".into(), message: "x".into() }]));
        assert!(!set_problems("probe-test", vec![Problem { path: "id".into(), message: "x".into() }]), "the same problems change nothing");
        assert_eq!(problems("probe-test").len(), 1);
        assert!(set_problems("probe-test", Vec::new()));
        assert!(problems("probe-test").is_empty());
    }
}
