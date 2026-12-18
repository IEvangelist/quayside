//! A one-time move from Quayside's earlier name, Berth. It runs before Tauri starts, so nothing has
//! created the new folders or opened the WebView yet. Moving the local folder carries the WebView
//! profile, and with it localStorage (boot.js renames those keys). Daily log files get the new
//! prefix, and a start-at-login entry under the old name is swapped for one under the new name.

use std::path::{Path, PathBuf};

const OLD_ID: &str = "dev.berth.app";
const NEW_ID: &str = "dev.quayside.app";
const OLD_NAME: &str = "Berth";

pub struct Outcome {
    /// The old name was set to start at login; the caller turns it on under the new name.
    pub autostart: bool,
}

pub fn run() -> Outcome {
    for base in bases() {
        let dir = base.join(NEW_ID);
        move_dir(&base.join(OLD_ID), &dir);
        rename_logs(&dir.join("logs"));
        rename_logs(&dir);
    }
    Outcome { autostart: take_old_autostart() }
}

/// The folders Tauri keeps per-app folders in on this platform (config, data, local data, logs).
fn bases() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut out: Vec<PathBuf> = if cfg!(windows) {
        [env("APPDATA"), env("LOCALAPPDATA")].into_iter().flatten().collect()
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| vec![h.join("Library/Application Support"), h.join("Library/Logs"), h.join("Library/Caches")]).unwrap_or_default()
    } else {
        let home = env("HOME");
        [
            env("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config"))),
            env("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local/share"))),
            env("XDG_CACHE_HOME").or_else(|| home.as_ref().map(|h| h.join(".cache"))),
        ]
        .into_iter()
        .flatten()
        .collect()
    };
    out.dedup();
    out
}

/// Moves `old` to `new`. When `new` already exists, moves only what it doesn't have yet. Falls back
/// to copying when a rename isn't possible, and never overwrites anything under the new name.
pub fn move_dir(old: &Path, new: &Path) -> bool {
    if !old.is_dir() {
        return false;
    }
    if !new.exists() {
        if let Some(parent) = new.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::rename(old, new).is_ok() {
            return true;
        }
        return copy_dir(old, new);
    }
    let mut moved = false;
    for entry in std::fs::read_dir(old).into_iter().flatten().flatten() {
        let target = new.join(entry.file_name());
        if target.exists() {
            continue;
        }
        moved |= std::fs::rename(entry.path(), &target).is_ok() || (entry.path().is_dir() && copy_dir(&entry.path(), &target)) || std::fs::copy(entry.path(), &target).is_ok();
    }
    // Only goes if everything moved; anything left behind stays put rather than being lost.
    let _ = std::fs::remove_dir(old);
    moved
}

fn copy_dir(from: &Path, to: &Path) -> bool {
    if std::fs::create_dir_all(to).is_err() {
        return false;
    }
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            let _ = std::fs::copy(entry.path(), &target);
        }
    }
    true
}

/// `berth-2026-12-01.jsonl` becomes `quayside-2026-12-01.jsonl`, so log retention and the
/// diagnostics bundle keep finding the history.
pub fn rename_logs(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("berth-").filter(|r| r.ends_with(".jsonl")) {
            let target = dir.join(format!("quayside-{rest}"));
            if !target.exists() {
                let _ = std::fs::rename(entry.path(), target);
            }
        }
    }
}

/// Removes the old name's start-at-login entry and reports whether there was one.
fn take_old_autostart() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let reg = |args: &[&str]| {
            std::process::Command::new("reg")
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        const APPROVED: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
        if !reg(&["query", RUN, "/v", OLD_NAME]) {
            return false;
        }
        reg(&["delete", RUN, "/v", OLD_NAME, "/f"]);
        reg(&["delete", APPROVED, "/v", OLD_NAME, "/f"]);
        true
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let entry = home.map(|h| {
            if cfg!(target_os = "macos") {
                h.join("Library/LaunchAgents").join(format!("{OLD_NAME}.plist"))
            } else {
                h.join(".config/autostart").join(format!("{OLD_NAME}.desktop"))
            }
        });
        entry.is_some_and(|p| std::fs::remove_file(p).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("quayside-migrate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn moves_the_old_folder_and_its_logs() {
        let root = scratch("move");
        let old = root.join(OLD_ID);
        std::fs::create_dir_all(old.join("logs")).unwrap();
        std::fs::write(old.join("apps.json"), "[]").unwrap();
        std::fs::write(old.join("logs").join("berth-2026-12-01.jsonl"), "{}").unwrap();
        let new = root.join(NEW_ID);
        assert!(move_dir(&old, &new));
        rename_logs(&new.join("logs"));
        assert!(!old.exists());
        assert!(new.join("apps.json").is_file());
        assert!(new.join("logs").join("quayside-2026-12-01.jsonl").is_file());
        assert!(!move_dir(&old, &new), "a second run has nothing to do");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn never_overwrites_what_the_new_folder_has() {
        let root = scratch("merge");
        let (old, new) = (root.join(OLD_ID), root.join(NEW_ID));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("settings.json"), "old").unwrap();
        std::fs::write(old.join("apps.json"), "old").unwrap();
        std::fs::write(new.join("settings.json"), "new").unwrap();
        assert!(move_dir(&old, &new));
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(new.join("apps.json")).unwrap(), "old");
        assert!(old.join("settings.json").exists(), "what couldn't move stays where it was");
        let _ = std::fs::remove_dir_all(&root);
    }
}
