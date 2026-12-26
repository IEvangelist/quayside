//! Quayside's data folder: `.quayside` in your user profile (`.quayside-debug` for a debug build),
//! or the folder `QUAYSIDE_HOME` names. Versions before it kept everything in the app's config folder
//! (`%APPDATA%\dev.quayside.app` and its macOS and Linux equivalents); the first launch moves it here.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// Names a different data folder. It must be an absolute path.
pub const ENV: &str = "QUAYSIDE_HOME";
const NAME: &str = if cfg!(debug_assertions) { ".quayside-debug" } else { ".quayside" };

/// Stay in the old folder: the window-state plugin's own file, and Quayside's cluster, whose disk
/// WSL registered by path and whose saved location still points there.
const STAYS: [&str; 2] = [".window-state.json", "k3s"];

fn resolve(env: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(path) = env.filter(|v| !v.is_empty()).map(PathBuf::from) {
        if path.is_absolute() {
            return Some(path);
        }
        crate::telemetry::warn("data folder", path.display(), &format!("{ENV} must be an absolute path, so Quayside uses ~/{NAME}"));
    }
    home.map(|h| h.join(NAME))
}

/// The data folder, or `None` when there's no `QUAYSIDE_HOME` and no user profile to put it in.
pub fn dir() -> Option<PathBuf> {
    resolve(std::env::var_os(ENV), std::env::home_dir())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(from)?.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Moves one file or folder, copying when a rename can't (another drive, say). A failed copy leaves
/// the original and removes what it wrote.
fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if let Err(e) = copy_tree(from, to) {
        let _ = if to.is_dir() { fs::remove_dir_all(to) } else { fs::remove_file(to) };
        return Err(e);
    }
    if from.is_dir() { fs::remove_dir_all(from) } else { fs::remove_file(from) }
}

/// Moves what `old` holds into `new`, except what has to stay and anything `new` already has.
/// Returns the names it moved.
fn migrate(old: &Path, new: &Path) -> Vec<String> {
    let mut moved = Vec::new();
    if old == new {
        return moved;
    }
    let Ok(entries) = fs::read_dir(old) else { return moved };
    if let Err(e) = fs::create_dir_all(new) {
        crate::telemetry::warn("move data folder", new.display(), &e.to_string());
        return moved;
    }
    for entry in entries.flatten() {
        let name = entry.file_name();
        let target = new.join(&name);
        if STAYS.iter().any(|s| name == *s) || target.exists() {
            continue;
        }
        match move_entry(&entry.path(), &target) {
            Ok(()) => moved.push(name.to_string_lossy().into_owned()),
            Err(e) => crate::telemetry::warn("move data folder", entry.path().display(), &e.to_string()),
        }
    }
    moved
}

/// Finds the data folder and moves anything still in `old` (the app's config folder) into it.
/// Without a user profile, Quayside stays in `old`.
pub fn init(old: &Path) -> PathBuf {
    let Some(new) = dir() else { return old.to_path_buf() };
    let moved = migrate(old, &new);
    if !moved.is_empty() {
        crate::telemetry::event(
            crate::telemetry::Level::Info,
            "data.moved",
            format_args!("Moved Quayside's data from {} to {}", old.display(), new.display()),
            &[("quayside.moved", moved.join(","))],
        );
    }
    // Docker's plugin folder and your PATH named the tools where they were.
    if moved.iter().any(|n| n == "tools")
        && let Err(e) = crate::dockertools::follow_move(&old.join("tools"), &new.join("tools"))
    {
        crate::telemetry::warn("move data folder", "docker tools", &e.to_string());
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-home-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn quayside_home_overrides_the_profile_when_absolute() {
        let home = PathBuf::from(if cfg!(windows) { r"C:\Users\ana" } else { "/home/ana" });
        let custom = if cfg!(windows) { r"D:\quayside" } else { "/data/quayside" };
        assert_eq!(resolve(None, Some(home.clone())), Some(home.join(NAME)));
        assert_eq!(resolve(Some("".into()), Some(home.clone())), Some(home.join(NAME)), "an empty value is unset");
        assert_eq!(resolve(Some(custom.into()), Some(home.clone())), Some(PathBuf::from(custom)));
        assert_eq!(resolve(Some("relative".into()), Some(home.clone())), Some(home.join(NAME)), "a relative path is ignored");
        assert_eq!(resolve(None, None), None);
    }

    #[test]
    fn the_old_folder_moves_except_what_stays() {
        let dir = scratch("migrate");
        let (old, new) = (dir.join("dev.quayside.app"), dir.join(".quayside"));
        fs::create_dir_all(old.join("builds").join("x")).unwrap();
        fs::create_dir_all(old.join("k3s")).unwrap();
        fs::write(old.join("settings.json"), r#"{"engine":"docker"}"#).unwrap();
        fs::write(old.join("builds").join("x").join("log.txt"), "built").unwrap();
        fs::write(old.join("k3s").join("ext4.vhdx"), "disk").unwrap();
        fs::write(old.join(".window-state.json"), "{}").unwrap();
        fs::write(old.join("pins.json"), "old").unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("pins.json"), "new").unwrap();

        let mut moved = migrate(&old, &new);
        moved.sort();
        assert_eq!(moved, ["builds", "settings.json"]);
        assert_eq!(fs::read_to_string(new.join("settings.json")).unwrap(), r#"{"engine":"docker"}"#);
        assert_eq!(fs::read_to_string(new.join("builds").join("x").join("log.txt")).unwrap(), "built");
        assert!(!old.join("settings.json").exists() && !old.join("builds").exists());
        assert!(old.join("k3s").join("ext4.vhdx").exists(), "WSL's registered disk stays put");
        assert!(old.join(".window-state.json").exists(), "the window plugin's file stays with the plugin");
        assert_eq!(fs::read_to_string(new.join("pins.json")).unwrap(), "new", "what's already there wins");
        assert_eq!(fs::read_to_string(old.join("pins.json")).unwrap(), "old");
        assert!(migrate(&old, &new).is_empty(), "a second launch has nothing to move");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_moves_without_an_old_folder_or_onto_itself() {
        let dir = scratch("none");
        assert!(migrate(&dir.join("missing"), &dir.join("new")).is_empty());
        assert!(!dir.join("new").exists(), "no old folder, nothing made");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), "{}").unwrap();
        assert!(migrate(&dir, &dir).is_empty());
        assert!(dir.join("settings.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copying_takes_nested_files_and_a_missing_source_leaves_nothing() {
        let dir = scratch("copy");
        let from = dir.join("from");
        fs::create_dir_all(from.join("a")).unwrap();
        fs::write(from.join("a").join("f"), "x").unwrap();
        copy_tree(&from, &dir.join("to")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("to").join("a").join("f")).unwrap(), "x");
        assert!(move_entry(&dir.join("gone"), &dir.join("target")).is_err());
        assert!(!dir.join("target").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
