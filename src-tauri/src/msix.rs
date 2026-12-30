//! The Microsoft Store's MSIX package (packaging/msix/AppxManifest.xml, docs/releasing.md).
//!
//! The package doesn't virtualize writes to AppData or HKCU, so Quayside keeps the data folder and
//! settings an installer's copy uses. What differs: the Store installs updates, the manifest
//! declares `quayside://` and the `quayside` execution alias, and Windows starts the app at sign-in
//! through the manifest's startup task rather than a Run key. The install folder's path has the
//! version in it, so anything that outlives this copy (an agent's MCP config, a link handler)
//! points at the execution alias instead.

use std::path::PathBuf;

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
