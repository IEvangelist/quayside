//! Where Quayside keeps its bulky data: build history, scanners, the AI runtime, downloads, the
//! image layer cache, SBOMs and microVM sandboxes. By default they sit in Quayside's data folder
//! (`home`), the layer cache in the app's cache folder; choosing a data folder puts them all under it
//! instead. The choice lives in `storage.json` beside the settings.

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
};

use serde::{Deserialize, Serialize};

use crate::locks::RwLockExt;

/// The folders that move with the data folder, by name.
pub const FOLDERS: [&str; 7] = ["builds", "tools", "ai", "downloads", "layers", "sboms", "microvm"];
const FILE: &str = "storage.json";

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Stored {
    data_folder: Option<PathBuf>,
}

struct Places {
    config_dir: PathBuf,
    cache_dir: PathBuf,
    folder: Option<PathBuf>,
}

static PLACES: RwLock<Option<Places>> = RwLock::new(None);

fn load(config_dir: &Path) -> Option<PathBuf> {
    crate::persist::load_json::<Stored>(&config_dir.join(FILE)).and_then(|s| s.data_folder)
}

fn save(config_dir: &Path, folder: Option<&Path>) -> std::io::Result<()> {
    crate::persist::write_json(&config_dir.join(FILE), &Stored { data_folder: folder.map(Path::to_path_buf) })
}

/// Where `name` lives with `folder` chosen, or under `default_parent` without one.
fn resolve(folder: Option<&Path>, default_parent: &Path, name: &str) -> PathBuf {
    folder.map(|f| f.join(name)).unwrap_or_else(|| default_parent.join(name))
}

/// Reads the chosen data folder, if any. Until this runs (in tests, say) every folder is at its default.
pub fn init(config_dir: PathBuf, cache_dir: PathBuf) {
    let folder = load(&config_dir);
    *PLACES.write_safe() = Some(Places { config_dir, cache_dir, folder });
}

/// The chosen data folder, or `None` for Quayside's own app folders.
pub fn folder() -> Option<PathBuf> {
    PLACES.read_safe().as_ref().and_then(|p| p.folder.clone())
}

/// Where `name` lives: under the chosen data folder, or under `default_parent`.
pub fn under(default_parent: &Path, name: &str) -> PathBuf {
    resolve(folder().as_deref(), default_parent, name)
}

/// Where each of `FOLDERS` would be with `folder` chosen (`None` for the defaults).
pub fn current(folder: Option<&Path>) -> Vec<(&'static str, PathBuf)> {
    let places = PLACES.read_safe();
    let Some(p) = places.as_ref() else { return Vec::new() };
    FOLDERS
        .iter()
        .map(|name| {
            let default_parent = if *name == "layers" { &p.cache_dir } else { &p.config_dir };
            (*name, resolve(folder, default_parent, name))
        })
        .collect()
}

/// Saves and applies a new data folder (`None` goes back to the defaults).
pub fn set(folder: Option<PathBuf>) -> std::io::Result<()> {
    let mut places = PLACES.write_safe();
    let Some(p) = places.as_mut() else { return Ok(()) };
    save(&p.config_dir, folder.as_deref())?;
    p.folder = folder;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_the_chosen_data_folder() {
        let dir = std::env::temp_dir().join(format!("quayside-places-{}", std::process::id()));
        let config = dir.join("config");
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(load(&config), None);
        let chosen = dir.join("D-drive");
        save(&config, Some(&chosen)).unwrap();
        assert_eq!(load(&config).as_deref(), Some(chosen.as_path()), "the choice survives a restart");
        assert_eq!(resolve(Some(&chosen), &config, "tools"), chosen.join("tools"));
        assert_eq!(resolve(None, &config, "tools"), config.join("tools"));
        save(&config, None).unwrap();
        assert_eq!(load(&config), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
