//! The Microsoft Store's MSIX package (packaging/msix/AppxManifest.xml, docs/releasing.md).
//!
//! The Store installs updates, the manifest declares `quayside://` and the `quayside` execution
//! alias, and Windows starts the app at sign-in through the manifest's startup task rather than a
//! Run key. The install folder's path has the version in it, so anything that outlives this copy
//! (an agent's MCP config, a link handler, a WSL distro's relay) points at the execution alias
//! instead. Windows virtualizes the package's writes to AppData; `on_disk` keeps Quayside's own
//! folders there where Explorer can open them.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::engine::error::{EngineError, EngineResult};

/// The manifest's `StartupTask` TaskId.
#[cfg_attr(not(windows), allow(dead_code))]
const STARTUP_TASK: &str = "QuaysideStartup";

/// Whether this copy runs from an MSIX package. Worked out once.
pub fn active() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(packaged)
}

#[cfg(windows)]
fn packaged() -> bool {
    windows::ApplicationModel::Package::Current().is_ok()
}

#[cfg(not(windows))]
fn packaged() -> bool {
    false
}

/// `quayside.exe` as the manifest's execution alias puts it on the PATH. It stays put across
/// updates, where the package's own folder doesn't.
pub fn alias() -> Option<PathBuf> {
    if !active() {
        return None;
    }
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join(r"Microsoft\WindowsApps\quayside.exe"))
}

/// Whether a terminal started this copy through the package's `quayside` execution alias. The
/// alias is a console app, so Windows gives the process a console from the start; a launch from
/// Start, a link or the command line's own `start` never has one.
pub fn from_alias() -> bool {
    active() && has_console()
}

#[cfg(windows)]
fn has_console() -> bool {
    // SAFETY: takes no arguments and only reads this process's console.
    !unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() }.is_null()
}

#[cfg(not(windows))]
fn has_console() -> bool {
    false
}

/// Where `dir`, one of Quayside's own folders under AppData (its logs and cache), is on disk. The
/// package's writes are virtualized: a folder it creates directly under `%LOCALAPPDATA%` or
/// `%APPDATA%` goes to the package's private copy, which Quayside sees in its place but Explorer and
/// other programs don't. So a folder that isn't already in the real AppData goes straight to that
/// private copy, where it would have landed anyway, and a "Show in folder" opens a folder that's
/// there. A folder an installer's copy made earlier stays where it is.
pub fn on_disk(dir: PathBuf) -> PathBuf {
    if !active() {
        return dir;
    }
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    match (family_name(), var("LOCALAPPDATA"), var("APPDATA")) {
        (Some(family), Some(local), Some(roaming)) => private_for(&dir, &local, &roaming, &family, |p| p.exists()).unwrap_or(dir),
        _ => dir,
    }
}

/// `dir` in the package's private copy of AppData, unless the real AppData already has its
/// top folder. `None` for a folder outside AppData. Inside the package `exists` sees both copies,
/// so the private copy is asked first.
fn private_for(dir: &Path, local: &Path, roaming: &Path, family: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let (base, kind) = [(local, "Local"), (roaming, "Roaming")].into_iter().find(|(base, _)| dir.starts_with(base))?;
    let rest = dir.strip_prefix(base).ok()?;
    let top = rest.components().next()?;
    let cache = local.join("Packages").join(family).join("LocalCache").join(kind);
    if !exists(&cache.join(top)) && exists(&base.join(top)) {
        return None;
    }
    Some(cache.join(rest))
}

#[cfg(windows)]
fn family_name() -> Option<String> {
    windows::ApplicationModel::Package::Current().and_then(|p| p.Id()).and_then(|id| id.FamilyName()).ok().map(|n| n.to_string())
}

#[cfg(not(windows))]
fn family_name() -> Option<String> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::private_for;

    const FAMILY: &str = "DavidPine.Quayside_5cdy9yqhwgc1t";

    fn place(dir: &str, existing: &[&str]) -> Option<PathBuf> {
        let (local, roaming) = (Path::new(r"C:\Users\ana\AppData\Local"), Path::new(r"C:\Users\ana\AppData\Roaming"));
        private_for(Path::new(dir), local, roaming, FAMILY, |p| existing.iter().any(|e| Path::new(e) == p))
    }

    #[test]
    fn a_new_folder_goes_to_the_private_copy_where_explorer_can_open_it() {
        let private = r"C:\Users\ana\AppData\Local\Packages\DavidPine.Quayside_5cdy9yqhwgc1t\LocalCache\Local\dev.quayside.app\logs";
        assert_eq!(place(r"C:\Users\ana\AppData\Local\dev.quayside.app\logs", &[]), Some(PathBuf::from(private)));
        let roaming = r"C:\Users\ana\AppData\Local\Packages\DavidPine.Quayside_5cdy9yqhwgc1t\LocalCache\Roaming\dev.quayside.app";
        assert_eq!(place(r"C:\Users\ana\AppData\Roaming\dev.quayside.app", &[]), Some(PathBuf::from(roaming)));
    }

    #[test]
    fn an_installers_folder_stays_put_and_the_private_copy_wins_when_both_are_there() {
        let real = r"C:\Users\ana\AppData\Local\dev.quayside.app";
        assert_eq!(place(r"C:\Users\ana\AppData\Local\dev.quayside.app\logs", &[real]), None);
        let private = r"C:\Users\ana\AppData\Local\Packages\DavidPine.Quayside_5cdy9yqhwgc1t\LocalCache\Local\dev.quayside.app";
        assert_eq!(place(r"C:\Users\ana\AppData\Local\dev.quayside.app\logs", &[real, private]), Some(PathBuf::from(private).join("logs")));
    }

    #[test]
    fn folders_outside_appdata_are_left_alone() {
        assert_eq!(place(r"C:\Users\ana\.quayside", &[]), None);
        assert_eq!(place(r"C:\Users\ana\AppData\Local", &[]), None, "AppData itself has no folder of Quayside's");
    }
}

/// Whether Windows started this copy at sign-in. A startup task can't pass `--minimized`, so this
/// asks how the app was activated.
pub fn started_at_sign_in() -> bool {
    static AT_SIGN_IN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AT_SIGN_IN.get_or_init(|| active() && activated_by_startup_task())
}

#[cfg(windows)]
fn activated_by_startup_task() -> bool {
    use windows::ApplicationModel::{Activation::ActivationKind, AppInstance};
    AppInstance::GetActivatedEventArgs().and_then(|args| args.Kind()).is_ok_and(|kind| kind == ActivationKind::StartupTask)
}

#[cfg(not(windows))]
fn activated_by_startup_task() -> bool {
    false
}

/// Start at sign-in in the package, as Settings shows it. Windows keeps the state: you can also
/// turn it off in Task Manager's Startup apps, and an organization can set it by policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum SignIn {
    On,
    Off,
    /// Turned off in Task Manager or Settings > Apps > Startup. Only you can turn it on there.
    OffByUser,
    /// Set by an organization's policy, on or off; Quayside can't change it.
    OnByPolicy,
    OffByPolicy,
}

#[cfg(windows)]
mod startup {
    use windows::{
        ApplicationModel::{StartupTask, StartupTaskState},
        core::HSTRING,
    };

    use super::{STARTUP_TASK, SignIn};
    use crate::engine::error::{EngineError, EngineResult};

    fn failed(e: windows::core::Error) -> EngineError {
        EngineError::Io(format!("Windows couldn't change whether Quayside starts when you sign in: {}", e.message()))
    }

    fn task() -> EngineResult<StartupTask> {
        StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK)).and_then(|op| op.join()).map_err(failed)
    }

    fn sign_in(state: StartupTaskState) -> SignIn {
        match state {
            StartupTaskState::Enabled => SignIn::On,
            StartupTaskState::DisabledByUser => SignIn::OffByUser,
            StartupTaskState::EnabledByPolicy => SignIn::OnByPolicy,
            StartupTaskState::DisabledByPolicy => SignIn::OffByPolicy,
            _ => SignIn::Off,
        }
    }

    pub fn get() -> EngineResult<SignIn> {
        task()?.State().map(sign_in).map_err(failed)
    }

    pub fn set(enabled: bool) -> EngineResult<SignIn> {
        let task = task()?;
        if enabled {
            task.RequestEnableAsync().and_then(|op| op.join()).map(sign_in).map_err(failed)
        } else {
            task.Disable().map_err(failed)?;
            task.State().map(sign_in).map_err(failed)
        }
    }
}

fn not_packaged() -> EngineError {
    EngineError::Unsupported("Only the Microsoft Store's copy of Quayside starts at sign-in through Windows' startup task.".into())
}

/// Whether Windows starts the package at sign-in.
#[crate::telemetry::command]
pub async fn msix_startup() -> EngineResult<SignIn> {
    if !active() {
        return Err(not_packaged());
    }
    #[cfg(windows)]
    return tokio::task::spawn_blocking(startup::get).await.map_err(|e| EngineError::Io(e.to_string()))?;
    #[cfg(not(windows))]
    Err(not_packaged())
}

/// Asks Windows to start the package at sign-in, or to stop. Turning it on again after you turned
/// it off in Task Manager does nothing: Windows leaves that to you.
#[crate::telemetry::command]
pub async fn msix_startup_set(enabled: bool) -> EngineResult<SignIn> {
    if !active() {
        return Err(not_packaged());
    }
    #[cfg(windows)]
    return tokio::task::spawn_blocking(move || startup::set(enabled)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err(not_packaged())
    }
}
