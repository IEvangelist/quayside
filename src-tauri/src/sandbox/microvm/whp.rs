//! Windows Hypervisor Platform, which OpenVMM runs microVMs on. It's an optional Windows feature:
//! turning it on takes administrator rights and a restart, so Quayside says so first, asks, and
//! runs DISM through Windows' own permission prompt. Nothing here runs without that click.

use serde::Serialize;

use crate::engine::error::{EngineError, EngineResult};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// The hypervisor is running and a VM can start.
    Ready,
    /// The feature isn't turned on.
    Off,
    /// The feature is on, but no hypervisor runs yet: Windows needs a restart, or virtualization is
    /// off in the PC's firmware.
    Restart,
    /// Not Windows.
    #[cfg_attr(windows, allow(dead_code))]
    Unsupported,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hypervisor {
    pub state: State,
    /// What Windows said, when it isn't ready.
    pub detail: Option<String>,
}

/// The feature's name, as DISM and Windows Features call it.
pub const FEATURE: &str = "HypervisorPlatform";

/// What a non-elevated PowerShell runs to turn the feature on: it starts DISM through Windows'
/// permission prompt, hidden, waits for it, and exits with its exit code, or 1223 when the prompt
/// is declined. DISM exits 3010 when Windows needs a restart to finish.
pub fn enable_args() -> Vec<String> {
    let script = format!(
        "try {{ $p = Start-Process -FilePath \"$env:SystemRoot\\System32\\dism.exe\" -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '/Online','/Enable-Feature','/FeatureName:{FEATURE}','/All','/NoRestart','/Quiet'; exit $p.ExitCode }} catch {{ if ($_.Exception.NativeErrorCode -eq 1223) {{ exit 1223 }}; exit 1 }}"
    );
    ["-NoProfile", "-NonInteractive", "-Command", &script].iter().map(|s| s.to_string()).collect()
}

/// What turning it on ended with: whether Windows needs a restart.
pub fn enable_outcome(code: i32) -> EngineResult<bool> {
    match code {
        0 => Ok(false),
        3010 | 1641 => Ok(true),
        1223 => Err(EngineError::Cancelled),
        code => Err(EngineError::Command {
            message: "Windows didn't turn on Windows Hypervisor Platform.".into(),
            detail: Some(format!("DISM exited with {code}. Turn it on in Windows Features (Turn Windows features on or off) instead.")),
        }),
    }
}

#[cfg(windows)]
fn dll_present() -> bool {
    let root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    root.join("System32").join("WinHvPlatform.dll").is_file()
}

/// Where the hypervisor stands now. Cheap: it loads WinHvPlatform.dll and asks it.
pub fn state() -> Hypervisor {
    #[cfg(windows)]
    {
        if !dll_present() {
            return Hypervisor { state: State::Off, detail: None };
        }
        match nvx::host::runtime::probe_hypervisor(nvx::host::runtime::Hypervisor::Whp) {
            Ok(()) => Hypervisor { state: State::Ready, detail: None },
            Err(e) => Hypervisor { state: State::Restart, detail: Some(e.to_string()) },
        }
    }
    #[cfg(not(windows))]
    Hypervisor {
        state: State::Unsupported,
        detail: Some("microVM sandboxes run on Windows only. On macOS and Linux, sandboxes use the engine's own isolation.".into()),
    }
}

/// Turns the feature on, after Windows asks for administrator rights. Returns whether a restart is
/// needed. Only ever run from an explicit, confirmed click.
pub async fn enable() -> EngineResult<bool> {
    if !cfg!(windows) {
        return Err(EngineError::Unsupported("Windows Hypervisor Platform is a Windows feature.".into()));
    }
    let powershell = crate::engine::cli::find_executable("powershell", &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"])
        .ok_or_else(|| EngineError::Unsupported("Windows PowerShell isn't available.".into()))?;
    let output =
        crate::engine::cli::finish(crate::engine::cli::command(&powershell, &enable_args()).spawn()?, std::time::Duration::from_secs(20 * 60), None).await?;
    enable_outcome(output.status.code().unwrap_or(-1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_it_on_runs_exactly_dism_enable_feature_through_the_permission_prompt() {
        let args = enable_args();
        assert_eq!(&args[..3], ["-NoProfile", "-NonInteractive", "-Command"]);
        let script = &args[3];
        assert!(script.contains(r#"-FilePath "$env:SystemRoot\System32\dism.exe" -Verb RunAs -Wait -PassThru -WindowStyle Hidden"#), "{script}");
        assert!(script.contains("-ArgumentList '/Online','/Enable-Feature','/FeatureName:HypervisorPlatform','/All','/NoRestart','/Quiet'"), "{script}");
        assert!(script.contains("exit $p.ExitCode") && script.contains("NativeErrorCode -eq 1223"), "a declined prompt is told apart: {script}");
        assert!(!script.contains("Restart-Computer") && !script.contains("shutdown"), "Quayside never restarts Windows on its own");
        assert_eq!(args.len(), 4);
    }

    #[test]
    fn dism_says_whether_windows_needs_a_restart_and_a_declined_prompt_changes_nothing() {
        assert!(!enable_outcome(0).unwrap(), "done without a restart");
        assert!(enable_outcome(3010).unwrap(), "Windows needs a restart to finish");
        assert!(matches!(enable_outcome(1223), Err(EngineError::Cancelled)));
        assert!(enable_outcome(87).unwrap_err().to_string().contains("didn't turn on"));
    }

    #[test]
    fn the_state_is_read_without_changing_anything() {
        let state = state();
        if cfg!(windows) {
            assert_ne!(state.state, State::Unsupported);
        } else {
            assert_eq!(state.state, State::Unsupported);
        }
    }
}
