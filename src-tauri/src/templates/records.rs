//! What Quayside remembers about the templates it launched: `templates.json` in its data folder, and
//! each launch's secret values in the OS credential store, never in a file.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};

use crate::{
    ai::secrets,
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    persist,
};

pub const FILE: &str = "templates.json";
/// Where each stack launch keeps its Compose file: `<data>/templates/<launch id>/compose.yaml`.
pub const FOLDER: &str = "templates";

/// Serializes changes to `templates.json`.
static LOCK: Mutex<()> = Mutex::new(());
static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Remembers Quayside's data folder, so Compose can tell a stack launched from a template.
pub fn init(data_dir: &Path) {
    let _ = ROOT.set(data_dir.join(FOLDER));
}

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    #[serde(default)]
    pub launches: Vec<Launch>,
    /// Templates whose licenses someone accepted on this computer, with when (Unix milliseconds).
    #[serde(default)]
    pub accepted: BTreeMap<String, u64>,
}

/// One launch of a template: a container, or an app for a stack.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    /// 16 hex digits; also names its entry in the credential store.
    pub id: String,
    pub template: String,
    pub name: String,
    pub engine: EngineKind,
    pub kind: LaunchKind,
    /// The container's ID when Quayside started it, so a renamed container is still found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// The address its ports publish on: 127.0.0.1, or 0.0.0.0 for every interface.
    pub bind: String,
    pub ports: Vec<LaunchPort>,
    /// Volumes it keeps its data in.
    #[serde(default)]
    pub volumes: Vec<String>,
    /// Values that aren't secret, by id.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// Ids of the values kept in the credential store.
    #[serde(default)]
    pub secrets: Vec<String>,
    pub created_ms: u64,
    /// The Compose file Quayside wrote for a stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LaunchKind {
    Container,
    App,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPort {
    pub id: String,
    pub host: u16,
    pub container: u16,
    pub protocol: String,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Saved {
    persist::load_json(&path(data_dir)).unwrap_or_default()
}

/// Reads, changes and saves `templates.json` as one step.
pub fn update<T>(data_dir: &Path, change: impl FnOnce(&mut Saved) -> T) -> EngineResult<T> {
    let _guard = LOCK.lock_safe();
    let mut saved = load(data_dir);
    let out = change(&mut saved);
    persist::write_json(&path(data_dir), &saved).map_err(|e| EngineError::Io(format!("Quayside couldn't save its list of launched templates: {e}")))?;
    Ok(out)
}

/// A launch's folder in the data folder, for a stack's Compose file.
pub fn launch_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(FOLDER).join(id)
}

/// A launch id: 16 lowercase hex digits.
pub fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

// ───────────── Secret values ─────────────

/// Where a launch's secret values live.
pub trait Secrets: Send + Sync {
    /// Its values by id; empty when it has none.
    fn read(&self, launch: &str) -> EngineResult<BTreeMap<String, String>>;
    fn write(&self, launch: &str, values: &BTreeMap<String, String>) -> EngineResult<()>;
    fn forget(&self, launch: &str) -> EngineResult<()>;
}

/// The OS credential store: one entry per launch, `Quayside/templates/<id>`, holding its secret
/// values as JSON. Reads are kept in memory, since Compose reads a stack's file on every refresh
/// of the Apps page.
pub struct Keyring;

fn cache() -> &'static Mutex<HashMap<String, BTreeMap<String, String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, BTreeMap<String, String>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn entry(launch: &str) -> String {
    format!("templates/{launch}")
}

fn store_error(e: std::io::Error) -> EngineError {
    EngineError::Io(format!("Quayside couldn't use the credential store: {e}"))
}

impl Secrets for Keyring {
    fn read(&self, launch: &str) -> EngineResult<BTreeMap<String, String>> {
        if let Some(values) = cache().lock_safe().get(launch) {
            return Ok(values.clone());
        }
        let values = match secrets::get_named(&entry(launch)).map_err(store_error)? {
            Some(text) => serde_json::from_str(&text)
                .map_err(|_| EngineError::Io("The credential store's entry for this launch isn't Quayside's. Remove the launch and launch it again.".into()))?,
            None => BTreeMap::new(),
        };
        cache().lock_safe().insert(launch.to_string(), values.clone());
        Ok(values)
    }

    fn write(&self, launch: &str, values: &BTreeMap<String, String>) -> EngineResult<()> {
        let text = serde_json::to_string(values).map_err(|e| EngineError::Io(e.to_string()))?;
        secrets::set_named(&entry(launch), &text).map_err(store_error)?;
        cache().lock_safe().insert(launch.to_string(), values.clone());
        Ok(())
    }

    fn forget(&self, launch: &str) -> EngineResult<()> {
        cache().lock_safe().remove(launch);
        secrets::delete_named(&entry(launch)).map_err(store_error)
    }
}

/// Secret values kept in memory: the live tests use these, where the CI runners have no credential store.
#[cfg(test)]
#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, BTreeMap<String, String>>>);

#[cfg(test)]
impl Secrets for Memory {
    fn read(&self, launch: &str) -> EngineResult<BTreeMap<String, String>> {
        Ok(self.0.lock_safe().get(launch).cloned().unwrap_or_default())
    }

    fn write(&self, launch: &str, values: &BTreeMap<String, String>) -> EngineResult<()> {
        self.0.lock_safe().insert(launch.to_string(), values.clone());
        Ok(())
    }

    fn forget(&self, launch: &str) -> EngineResult<()> {
        self.0.lock_safe().remove(launch);
        Ok(())
    }
}

/// The secret values of a stack Quayside launched from a template, as the `QS_` variables its Compose
/// file reads them by, when `dir` is that launch's folder. Compose adds these to the variables it
/// interpolates with (`engine::compose::variables`), so the passwords never sit in a file and
/// starting the app later from the Apps page still has them. Anything else gets nothing.
pub fn stack_variables(dir: &Path) -> Vec<(String, String)> {
    let Some(root) = ROOT.get() else { return Vec::new() };
    variables_under(root, dir, &Keyring)
}

fn variables_under(root: &Path, dir: &Path, store: &dyn Secrets) -> Vec<(String, String)> {
    let inside = dir.parent().is_some_and(|parent| same_path(parent, root));
    let Some(id) = dir.file_name().and_then(|n| n.to_str()).filter(|id| inside && valid_id(id)) else { return Vec::new() };
    // A missing entry leaves the stack's `${QS_…:?}` to say what's missing.
    store.read(id).map(|values| values.into_iter().map(|(k, v)| (super::catalog::stack_var(&k), v)).collect()).unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_launches_quayside_0_12_0_saved() {
        let saved: Saved = persist::fixtures::load("v0.12.0/templates.json");
        assert_eq!(saved.launches.len(), 2);
        let pg = &saved.launches[0];
        assert_eq!((pg.template.as_str(), pg.name.as_str(), pg.kind, pg.engine), ("postgres", "postgres", LaunchKind::Container, EngineKind::Docker));
        assert_eq!(pg.ports, [LaunchPort { id: "postgres".into(), host: 5432, container: 5432, protocol: "tcp".into() }]);
        assert_eq!(pg.values.get("user").map(String::as_str), Some("postgres"));
        assert_eq!(pg.secrets, ["password"]);
        assert!(pg.container_id.is_some());
        let stack = &saved.launches[1];
        assert_eq!((stack.kind, stack.file.is_some()), (LaunchKind::App, true));
        assert!(saved.accepted.contains_key("sqlserver"));
    }

    #[test]
    fn a_stack_folder_reads_its_launchs_secrets_and_nothing_else_does() {
        let root = std::env::temp_dir().join(format!("quayside-templates-vars-{}", std::process::id()));
        let store = Memory::default();
        store.write("0123456789abcdef", &BTreeMap::from([("password".to_string(), "s3cret".to_string())])).unwrap();
        let vars = variables_under(&root, &root.join("0123456789abcdef"), &store);
        assert_eq!(vars, [("QS_PASSWORD".to_string(), "s3cret".to_string())]);
        assert!(variables_under(&root, &root.join("not-a-launch"), &store).is_empty());
        assert!(variables_under(&root, &std::env::temp_dir().join("0123456789abcdef"), &store).is_empty(), "only Quayside's own folder");
        assert!(variables_under(&root, &root.join("fedcba9876543210"), &store).is_empty());
    }

    #[test]
    fn launch_ids_are_hex() {
        assert!(valid_id("0123456789abcdef"));
        assert!(!valid_id("0123456789ABCDEF"));
        assert!(!valid_id("../../etc/passwd"));
        assert!(!valid_id("0123"));
    }
}
