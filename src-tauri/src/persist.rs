//! Quayside's own state files. Writes replace a file whole or not at all, so a crash or full disk
//! never leaves half a file; a file that can't be read is set aside and logged rather than
//! silently replaced by defaults.

use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Serialize, de::DeserializeOwned};

/// Writes `bytes` to a synced sibling temp file, then renames it over `path`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_whole(path, bytes, true)
}

/// `write_atomic` without waiting for the disk, for caches Quayside can rebuild. Syncing a small
/// file right after a large unsynced one can wait for the disk to take them both, which on a busy
/// disk takes longer than writing them did.
pub fn write_cache(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_whole(path, bytes, false)
}

fn write_whole(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{} isn't a file path.", path.display())))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(format!(".{}.{}-{}.tmp", name.to_string_lossy(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        replace(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Renames over `to`, retrying briefly: on Windows a reader or antivirus scanner holding the old
/// file open makes the replace fail for a moment.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(20 * attempt));
            }
            other => return other,
        }
    }
}

/// `write_atomic` for a value as indented JSON.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value).map_err(io::Error::other)?)
}

/// Reads a JSON state file. Missing is `None`; a file that doesn't parse is renamed to
/// `<name>.corrupt-<unix-seconds>`, logged, and also reads as `None` so defaults take over. A read
/// that fails for another reason (antivirus or a sync client holding it) is retried briefly first.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let mut attempt = 0;
    let bytes = loop {
        match fs::read(path) {
            Ok(bytes) => break bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(_) if attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(20 * attempt));
            }
            Err(e) => {
                crate::telemetry::warn("read state", path.display(), &format!("Couldn't read {}: {e}", path.display()));
                return None;
            }
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(e) => {
            let kept = quarantine(path);
            let note = match &kept {
                Ok(to) => format!("{} was unreadable ({e}), so Quayside moved it to {} and started fresh.", path.display(), to.display()),
                Err(why) => format!("{} was unreadable ({e}) and couldn't be moved aside: {why}", path.display()),
            };
            crate::telemetry::warn("read state", path.display(), &note);
            None
        }
    }
}

fn quarantine(path: &Path) -> io::Result<std::path::PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
    let to = path.with_file_name(format!("{name}.corrupt-{stamp}"));
    fs::rename(path, &to)?;
    Ok(to)
}

/// State files as released versions of Quayside wrote them (`src-tauri/tests/fixtures/<version>/`),
/// so a change to a persisted type that would make an upgrade lose the user's state fails a test.
/// Every persisted type gets one when it ships.
#[cfg(test)]
pub mod fixtures {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    use serde::de::DeserializeOwned;

    pub fn path(fixture: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(fixture)
    }

    /// A fresh folder holding copies of shipped files, each `(fixture, name Quayside saves it as)`.
    pub fn state_dir(files: &[(&str, &str)]) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("quayside-fixtures-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for (fixture, name) in files {
            let to = dir.join(name);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(path(fixture), to).unwrap();
        }
        dir
    }

    /// Fails if Quayside set anything in `dir` aside as unreadable.
    pub fn assert_none_quarantined(dir: &Path) {
        let set_aside: Vec<_> = walk(dir).into_iter().filter(|p| p.to_string_lossy().contains(".corrupt-")).collect();
        assert!(set_aside.is_empty(), "these no longer read: {set_aside:?}");
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir).into_iter().flatten().flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] }).collect()
    }

    /// Reads one shipped file through `load_json`, the way Quayside does, and checks it wasn't set aside.
    pub fn load<T: DeserializeOwned>(fixture: &str) -> T {
        let name = Path::new(fixture).file_name().unwrap().to_string_lossy().into_owned();
        let dir = state_dir(&[(fixture, &name)]);
        let value = super::load_json(&dir.join(&name));
        assert_none_quarantined(&dir);
        let _ = fs::remove_dir_all(&dir);
        value.unwrap_or_else(|| panic!("{fixture} no longer reads"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-persist-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn atomic_writes_replace_the_whole_file_and_leave_no_temp_files() {
        let dir = temp("write");
        let path = dir.join("state.json");
        write_atomic(&path, b"a much longer first version").unwrap();
        write_json(&path, &vec![1, 2]).unwrap();
        assert_eq!(load_json::<Vec<u8>>(&path), Some(vec![1, 2]));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_files_are_kept_aside_and_missing_ones_are_just_absent() {
        let dir = temp("corrupt");
        let path = dir.join("settings.json");
        assert_eq!(load_json::<Vec<u8>>(&path), None);
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load_json::<Vec<u8>>(&path), None);
        assert!(!path.exists());
        let kept: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].starts_with("settings.json.corrupt-"));
        assert_eq!(fs::read(dir.join(&kept[0])).unwrap(), b"{ not json");
        let _ = fs::remove_dir_all(&dir);
    }
}
