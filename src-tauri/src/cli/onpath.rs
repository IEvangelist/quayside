//! Putting `quayside` on the PATH, so terminals find it (website/content/docs/command-line.md).
//!
//! The Windows installer adds the install folder's `bin`, which holds `quayside.cmd`, to the user's
//! PATH, and its uninstaller takes out exactly that entry; both run `quayside __path` from their
//! hooks (src-tauri/windows/hooks.nsh). Otherwise Settings > Command line adds it:
//!
//! - Windows: the install folder's `bin` on the user's PATH, or for a copy without one, a
//!   `quayside.cmd` Quayside writes in its data folder.
//! - macOS: a link at /usr/local/bin/quayside, with an administrator's password when that folder
//!   needs one.
//! - Linux: the .deb and .rpm install /usr/bin/quayside; an AppImage or any other copy gets a link
//!   in ~/.local/bin. A Flatpak can't reach the PATH outside its sandbox, so Settings shows the
//!   command to run instead.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    engine::error::{EngineError, EngineResult},
    persist,
    state::AppState,
};

/// What Settings changed, in the data folder.
const RECORD: &str = "cli.json";

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    /// The PATH folder or link Settings added, so it can say so and take it out again.
    #[serde(default)]
    pub added: Option<String>,
    /// Taken off the PATH in Settings, so the installer leaves it off when it updates Quayside.
    #[serde(default)]
    pub removed: bool,
}

pub fn load(data_dir: &Path) -> Record {
    persist::load_json(&data_dir.join(RECORD)).unwrap_or_default()
}

fn save(data_dir: &Path, record: &Record) -> EngineResult<()> {
    persist::write_json(&data_dir.join(RECORD), record).map_err(|e| EngineError::Io(format!("Couldn't save the command line's setting: {e}")))
}

/// What a new terminal finds as `quayside`.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Found {
    /// This Quayside.
    Ready,
    /// Another program called quayside comes first.
    Other,
    Missing,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AddedBy {
    Installer,
    Quayside,
    Package,
}

/// What Add to PATH does here.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// `folder` puts a folder on the user's PATH; `link` puts a link to Quayside in a folder that's on it.
    pub kind: &'static str,
    pub target: String,
    /// macOS asks for an administrator's password first.
    pub admin: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PathStatus {
    pub found: Found,
    /// What `quayside` runs in a new terminal.
    pub command: Option<String>,
    pub added_by: Option<AddedBy>,
    /// What Add to PATH would do, when Quayside can do it.
    pub add: Option<Plan>,
    pub can_remove: bool,
    /// What to type instead, when Quayside can't put itself on the PATH (a Flatpak).
    pub manual: Option<String>,
}

/// The first `name` in `dirs` that's a file, trying each of `extensions` in order as Windows does.
pub fn which(dirs: &[PathBuf], name: &str, extensions: &[String]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| extensions.iter().map(|ext| dir.join(format!("{name}{ext}"))).find(|p| p.is_file()))
}

#[cfg(windows)]
pub use self::windows::*;

#[cfg(windows)]
mod windows {
    use std::path::{Path, PathBuf};

    use super::{AddedBy, Found, PathStatus, Plan, Record, load, save, which};
    use crate::{
        dockertools::user_path,
        engine::error::{EngineError, EngineResult},
    };

    /// A path without the `\\?\` that canonicalizing adds, as PATH and people write it.
    fn plain(path: PathBuf) -> PathBuf {
        let text = path.display().to_string();
        match text.strip_prefix(r"\\?\") {
            Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
            _ => path,
        }
    }

    fn exe() -> EngineResult<PathBuf> {
        let exe = std::env::current_exe().map_err(|e| EngineError::Io(format!("Quayside couldn't find its own program: {e}")))?;
        Ok(plain(std::fs::canonicalize(&exe).unwrap_or(exe)))
    }

    fn same(a: &Path, b: &Path) -> bool {
        let norm = |p: &Path| p.display().to_string().trim_end_matches('\\').to_lowercase();
        norm(a) == norm(b)
    }

    /// `%NAME%` replaced by the environment's value, as Windows expands a PATH entry.
    pub fn expand(entry: &str) -> String {
        let mut out = String::new();
        let mut rest = entry;
        while let Some(start) = rest.find('%') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            match after.find('%') {
                Some(end) if end > 0 => {
                    let name = &after[..end];
                    match std::env::var(name) {
                        Ok(value) => out.push_str(&value),
                        Err(_) => out.push_str(&rest[start..start + end + 2]),
                    }
                    rest = &after[end + 1..];
                }
                _ => {
                    out.push('%');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    fn machine_path() -> String {
        windows_registry::LOCAL_MACHINE
            .open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
            .and_then(|k| k.get_string("Path"))
            .unwrap_or_default()
    }

    /// The folders a new terminal searches: the system's PATH, then the user's.
    fn new_terminal(user: &str) -> Vec<PathBuf> {
        [machine_path(), user.to_string()]
            .iter()
            .flat_map(|p| p.split(';').map(str::trim).filter(|e| !e.is_empty()).map(|e| PathBuf::from(expand(e))).collect::<Vec<_>>())
            .collect()
    }

    fn extensions() -> Vec<String> {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(str::to_lowercase).collect()
    }

    fn read_user() -> EngineResult<String> {
        user_path::read().map_err(|e| EngineError::Io(format!("Couldn't read your PATH: {e}")))
    }

    fn write_user(value: &str) -> EngineResult<()> {
        user_path::write(value).map_err(|e| EngineError::Io(format!("Couldn't update your PATH: {e}")))
    }

    /// Whether the user's PATH has `dir`, however it's written there.
    fn has(user: &str, dir: &Path) -> bool {
        user.split(';').any(|e| !e.trim().is_empty() && same(Path::new(&expand(e.trim())), dir))
    }

    /// The user's PATH with `dir` added at the end or taken out, compared as Windows would. Adding
    /// keeps a trailing `;` where there was one, so taking the entry out again gives back the PATH
    /// as it was, byte for byte.
    fn change(user: &str, dir: &Path, add: bool) -> Option<String> {
        let text = dir.display().to_string();
        match (add, has(user, dir)) {
            (true, false) if user.is_empty() => Some(text),
            (true, false) if user.ends_with(';') => Some(format!("{user}{text};")),
            (true, false) => Some(format!("{user};{text}")),
            (false, true) => Some(user.split(';').filter(|e| e.trim().is_empty() || !same(Path::new(&expand(e.trim())), dir)).collect::<Vec<_>>().join(";")),
            _ => None,
        }
    }

    /// The install folder's `bin`, which the installers fill with `quayside.cmd`.
    fn install_bin(exe: &Path) -> PathBuf {
        exe.parent().map(|d| d.join("bin")).unwrap_or_default()
    }

    /// A shim for a copy of Quayside that has none beside it.
    pub fn shim(exe: &Path) -> String {
        let exe = exe.display().to_string().replace('%', "%%");
        format!(
            "@echo off\r\nrem Runs Quayside's command line from a terminal. Settings > Command line wrote this for\r\nrem {exe}.\r\nsetlocal\r\nset QUAYSIDE_CLI=1\r\n\"{exe}\" %*\r\nexit /b %ERRORLEVEL%\r\n"
        )
    }

    pub fn status(data_dir: &Path) -> EngineResult<PathStatus> {
        // The Store's package puts `quayside` on the PATH with its execution alias, which you can
        // turn off in Settings > Apps > Advanced app settings > App execution aliases.
        if let Some(alias) = crate::msix::alias() {
            let on = alias.is_file();
            return Ok(PathStatus {
                found: if on { Found::Ready } else { Found::Missing },
                command: on.then(|| alias.display().to_string()),
                added_by: Some(AddedBy::Package),
                add: None,
                can_remove: false,
                manual: None,
            });
        }
        let exe = exe()?;
        let (ibin, dbin) = (install_bin(&exe), data_dir.join("bin"));
        let user = read_user()?;
        let record = load(data_dir);
        let found = which(&new_terminal(&user), "quayside", &extensions());
        let ours = found.as_deref().and_then(|p| p.parent()).filter(|d| same(d, &ibin) || same(d, &dbin));
        let (state, added_by) = match (&found, ours) {
            (Some(_), Some(dir)) => {
                let by_settings = record.added.as_deref().is_some_and(|a| same(Path::new(a), dir));
                (Found::Ready, Some(if by_settings || same(dir, &dbin) { AddedBy::Quayside } else { AddedBy::Installer }))
            }
            (Some(_), None) => (Found::Other, None),
            (None, _) => (Found::Missing, None),
        };
        let target = if ibin.join("quayside.cmd").is_file() { ibin.clone() } else { dbin.clone() };
        Ok(PathStatus {
            found: state,
            command: found.map(|p| p.display().to_string()),
            added_by,
            add: (state == Found::Missing).then(|| Plan { kind: "folder", target: target.display().to_string(), admin: false }),
            can_remove: state == Found::Ready && (has(&user, &ibin) || has(&user, &dbin)),
            manual: None,
        })
    }

    pub fn add(data_dir: &Path) -> EngineResult<()> {
        let exe = exe()?;
        let ibin = install_bin(&exe);
        let dir = if ibin.join("quayside.cmd").is_file() {
            ibin
        } else {
            let dir = data_dir.join("bin");
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("quayside.cmd"), shim(&exe))?;
            dir
        };
        if let Some(next) = change(&read_user()?, &dir, true) {
            write_user(&next)?;
        }
        save(data_dir, &Record { added: Some(dir.display().to_string()), removed: false })
    }

    pub fn remove(data_dir: &Path) -> EngineResult<()> {
        let exe = exe()?;
        let dbin = data_dir.join("bin");
        let mut user = read_user()?;
        let mut changed = false;
        for dir in [install_bin(&exe), dbin.clone()] {
            if let Some(next) = change(&user, &dir, false) {
                user = next;
                changed = true;
            }
        }
        if changed {
            write_user(&user)?;
        }
        let ours = dbin.join("quayside.cmd");
        if ours.is_file() {
            std::fs::remove_file(&ours)?;
            let _ = std::fs::remove_dir(&dbin);
        }
        save(data_dir, &Record { added: None, removed: true })
    }

    /// The installer's half: adds the install folder's `bin` to the user's PATH after installing
    /// (unless the user took it off in Settings), and takes exactly that entry out when uninstalling.
    pub fn installer(add: bool, data_dir: Option<&Path>) -> EngineResult<()> {
        let exe = exe()?;
        let ibin = install_bin(&exe);
        if !ibin.join("quayside.cmd").is_file() {
            return Err(EngineError::Unsupported(format!("{} has no quayside.cmd.", ibin.display())));
        }
        if add && data_dir.is_some_and(|d| load(d).removed) {
            return Ok(());
        }
        match change(&read_user()?, &ibin, add) {
            Some(next) => write_user(&next),
            None => Ok(()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn entries_are_compared_as_windows_reads_them() {
            let local = std::env::var("LOCALAPPDATA").unwrap();
            let bin = PathBuf::from(format!(r"{local}\Quayside\bin"));
            let user = r"%LOCALAPPDATA%\Quayside\bin\;C:\Tools";
            assert!(has(user, &bin), "an entry written with a variable and a trailing slash");
            assert_eq!(change(user, &bin, true), None, "added once");
            assert_eq!(change(user, &bin, false).as_deref(), Some(r"C:\Tools"), "taken out whatever its spelling");
            assert_eq!(change(r"C:\Tools;;C:\Other", &bin, false), None, "nothing else is touched when it isn't there");
            assert_eq!(expand("%NOT_A_VARIABLE_QUAYSIDE%\\x;50%"), "%NOT_A_VARIABLE_QUAYSIDE%\\x;50%");
        }

        #[test]
        fn taking_the_entry_out_gives_back_the_path_as_it_was() {
            let bin = PathBuf::from(r"C:\Users\dev\AppData\Local\Quayside\bin");
            for before in ["", r"C:\Tools", r"C:\Tools;", r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;", r"C:\A;;C:\B"] {
                let added = change(before, &bin, true).unwrap();
                assert!(has(&added, &bin), "{before:?} -> {added:?}");
                assert_eq!(change(&added, &bin, false).as_deref(), Some(before), "{added:?}");
            }
            assert_eq!(change(r"C:\Tools", &bin, true).unwrap(), r"C:\Tools;C:\Users\dev\AppData\Local\Quayside\bin");
        }

        #[test]
        fn a_shim_runs_its_quayside_and_passes_its_exit_code() {
            let text = shim(Path::new(r"D:\Apps\Quay%side\quayside.exe"));
            assert!(text.contains("set QUAYSIDE_CLI=1\r\n\"D:\\Apps\\Quay%%side\\quayside.exe\" %*\r\nexit /b %ERRORLEVEL%"), "{text}");
        }

        #[test]
        fn the_shipped_shim_matches_what_settings_writes() {
            let shipped = include_str!("../../windows/quayside.cmd");
            assert!(
                shipped.contains("set QUAYSIDE_CLI=1") && shipped.contains("\"%~dp0..\\quayside.exe\" %*") && shipped.contains("exit /b %ERRORLEVEL%"),
                "{shipped}"
            );
        }
    }
}

#[cfg(unix)]
pub use self::unix::*;

#[cfg(unix)]
mod unix {
    use std::path::{Path, PathBuf};

    use super::{AddedBy, Found, PathStatus, Plan, Record, load, save, which};
    use crate::engine::error::{EngineError, EngineResult};

    /// What `quayside` should run: the AppImage file rather than its mount, which goes away.
    fn program() -> EngineResult<PathBuf> {
        if let Some(image) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
            return Ok(image);
        }
        let exe = std::env::current_exe().map_err(|e| EngineError::Io(format!("Quayside couldn't find its own program: {e}")))?;
        Ok(std::fs::canonicalize(&exe).unwrap_or(exe))
    }

    /// Where Add to PATH puts its link.
    fn link() -> PathBuf {
        if cfg!(target_os = "macos") {
            PathBuf::from("/usr/local/bin/quayside")
        } else {
            std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/bin/quayside")
        }
    }

    fn writable(dir: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
    }

    fn resolves_to(path: &Path, program: &Path) -> bool {
        std::fs::canonicalize(path).is_ok_and(|p| p == program)
    }

    /// Installed by the .deb or .rpm, which puts Quayside at /usr/bin/quayside.
    fn packaged(program: &Path) -> bool {
        cfg!(target_os = "linux") && program.starts_with("/usr/")
    }

    pub fn status(data_dir: &Path) -> EngineResult<PathStatus> {
        if crate::flatpak::active() {
            let id = crate::flatpak::info().map_or("io.github.ievangelist.Quayside", |f| f.app_id.as_str());
            return Ok(PathStatus {
                found: Found::Missing,
                command: None,
                added_by: None,
                add: None,
                can_remove: false,
                manual: Some(format!("flatpak run {id}")),
            });
        }
        let program = program()?;
        let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        let found = which(&dirs, "quayside", &[String::new()]);
        let link = link();
        let record = load(data_dir);
        let ready = found.as_deref().is_some_and(|f| resolves_to(f, &program));
        let added_by = match &found {
            Some(_) if packaged(&program) && ready => Some(AddedBy::Package),
            Some(f) if ready && (f == &link || record.added.as_deref() == Some(&*f.display().to_string())) => Some(AddedBy::Quayside),
            _ => None,
        };
        let state = match (&found, ready) {
            (Some(_), true) => Found::Ready,
            (Some(_), false) => Found::Other,
            (None, _) => Found::Missing,
        };
        let folder = link.parent().map(Path::to_path_buf).unwrap_or_default();
        let admin = cfg!(target_os = "macos") && !writable(&folder) && (folder.exists() || !writable(Path::new("/usr/local")));
        Ok(PathStatus {
            found: state,
            command: found.map(|p| p.display().to_string()),
            added_by,
            add: (state == Found::Missing && !packaged(&program)).then(|| Plan { kind: "link", target: link.display().to_string(), admin }),
            can_remove: resolves_to(&link, &program) && std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()),
            manual: None,
        })
    }

    /// Runs `script` as an administrator through macOS's password dialog.
    #[cfg(target_os = "macos")]
    fn as_admin(script: &str) -> EngineResult<()> {
        let apple = format!("do shell script \"{}\" with administrator privileges", script.replace('\\', "\\\\").replace('"', "\\\""));
        let out = std::process::Command::new("/usr/bin/osascript").args(["-e", &apple]).output()?;
        if out.status.success() {
            return Ok(());
        }
        let error = String::from_utf8_lossy(&out.stderr);
        if error.contains("-128") {
            return Err(EngineError::Cancelled);
        }
        Err(EngineError::Command { message: "macOS didn't let Quayside change /usr/local/bin.".into(), detail: Some(error.trim().to_string()) })
    }

    /// One word for a POSIX shell, quoted.
    #[cfg(target_os = "macos")]
    fn quoted(path: &Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
    }

    pub fn add(data_dir: &Path) -> EngineResult<()> {
        let program = program()?;
        let link = link();
        let folder = link.parent().map(Path::to_path_buf).unwrap_or_default();
        if std::fs::create_dir_all(&folder).is_ok() && writable(&folder) {
            if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
                std::fs::remove_file(&link)?;
            }
            std::os::unix::fs::symlink(&program, &link)?;
        } else {
            #[cfg(target_os = "macos")]
            as_admin(&format!("/bin/mkdir -p {} && /bin/ln -sfn {} {}", quoted(&folder), quoted(&program), quoted(&link)))?;
            #[cfg(not(target_os = "macos"))]
            return Err(EngineError::Io(format!("Quayside can't write to {}.", folder.display())));
        }
        save(data_dir, &Record { added: Some(link.display().to_string()), removed: false })
    }

    pub fn remove(data_dir: &Path) -> EngineResult<()> {
        let program = program()?;
        let link = link();
        if !resolves_to(&link, &program) {
            return Err(EngineError::InvalidInput(format!("{} isn't Quayside's link, so Quayside left it alone.", link.display())));
        }
        let folder = link.parent().map(Path::to_path_buf).unwrap_or_default();
        if writable(&folder) {
            std::fs::remove_file(&link)?;
        } else {
            #[cfg(target_os = "macos")]
            as_admin(&format!("/bin/rm {}", quoted(&link)))?;
            #[cfg(not(target_os = "macos"))]
            return Err(EngineError::Io(format!("Quayside can't write to {}.", folder.display())));
        }
        save(data_dir, &Record { added: None, removed: true })
    }

    /// Only the Windows installer changes the PATH; packages install /usr/bin/quayside themselves.
    pub fn installer(_add: bool, _data_dir: Option<&Path>) -> EngineResult<()> {
        Err(EngineError::Unsupported("Only the Windows installer puts quayside on the PATH.".into()))
    }
}

#[crate::telemetry::command]
pub fn cli_path_status(state: tauri::State<'_, AppState>) -> EngineResult<PathStatus> {
    status(&state.data_dir())
}

/// Adds `quayside` to the PATH or takes it off. On a Mac this can wait on the password dialog, so
/// it runs off the async workers.
#[crate::telemetry::command]
pub async fn cli_path_set(state: tauri::State<'_, AppState>, add: bool) -> EngineResult<PathStatus> {
    let dir = state.data_dir();
    let result = tokio::task::spawn_blocking(move || if add { self::add(&dir) } else { remove(&dir) })
        .await
        .map_err(|e| EngineError::Io(format!("Quayside couldn't change the PATH: {e}")))
        .and_then(|r| r);
    let what = if add { "Put quayside on the PATH" } else { "Take quayside off the PATH" };
    crate::telemetry::outcome("cli.path", what, &[], &result);
    result?;
    status(&state.data_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_record_settings_wrote_in_0_12_0() {
        let record: Record = serde_json::from_str(include_str!("../../tests/fixtures/v0.12.0/cli.json")).unwrap();
        assert!(record.removed);
        assert_eq!(record.added, None);
        assert_eq!(serde_json::from_str::<Record>("{}").unwrap(), Record::default(), "a record from before has nothing in it");
    }

    #[test]
    fn which_takes_the_first_folder_and_extension_that_has_it() {
        let root = std::env::temp_dir().join(format!("quayside-which-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("quayside.cmd"), "").unwrap();
        std::fs::write(b.join("quayside.exe"), "").unwrap();
        let exts = [".com".to_string(), ".exe".to_string(), ".cmd".to_string()];
        assert_eq!(which(&[a.clone(), b.clone()], "quayside", &exts), Some(b.join("quayside.exe")), "in PATHEXT's order");
        std::fs::write(a.join("quayside.cmd"), "").unwrap();
        assert_eq!(which(&[a.clone(), b.clone()], "quayside", &exts), Some(a.join("quayside.cmd")), "the first folder wins");
        assert_eq!(which(&[root.join("missing")], "quayside", &exts), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
