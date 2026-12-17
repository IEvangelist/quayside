use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::process::Command;

use super::error::{EngineError, EngineResult};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Builds a child process that never shows a console window and dies with its owner.
pub fn command(exe: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub struct Captured {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

pub async fn capture(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<Captured> {
    let started = crate::telemetry::start();
    let result = capture_untimed(exe, args, timeout).await;
    let kind = crate::telemetry::CallKind::Command;
    match &result {
        Ok((captured, _)) if !captured.success => crate::telemetry::process(kind, exe, args, started, Err(&command_error(&captured.stderr, &captured.stdout))),
        Ok((_, code)) => crate::telemetry::process(kind, exe, args, started, Ok(*code)),
        Err(e) => crate::telemetry::process(kind, exe, args, started, Err(e)),
    }
    result.map(|(captured, _)| captured)
}

async fn capture_untimed(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<(Captured, Option<i32>)> {
    let child = command(exe, args).spawn()?;
    let output = tokio::time::timeout(timeout, child.wait_with_output()).await.map_err(|_| EngineError::Timeout(timeout.as_secs()))??;
    Ok((
        Captured {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            success: output.status.success(),
        },
        output.status.code(),
    ))
}

/// Runs a command and returns stdout as raw bytes (file contents, images), recorded like any call.
pub async fn run_bytes(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<Vec<u8>> {
    let started = crate::telemetry::start();
    let result = async {
        let child = command(exe, args).spawn()?;
        let output = tokio::time::timeout(timeout, child.wait_with_output()).await.map_err(|_| EngineError::Timeout(timeout.as_secs()))??;
        if output.status.success() { Ok((output.stdout, output.status.code())) } else { Err(command_error(&String::from_utf8_lossy(&output.stderr), "")) }
    }
    .await;
    let kind = crate::telemetry::CallKind::Command;
    match &result {
        Ok((_, code)) => crate::telemetry::process(kind, exe, args, started, Ok(*code)),
        Err(e) => crate::telemetry::process(kind, exe, args, started, Err(e)),
    }
    result.map(|(bytes, _)| bytes)
}

/// Runs a command and returns stdout, mapping a non-zero exit to a readable error.
pub async fn run(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<String> {
    let out = capture(exe, args, timeout).await?;
    if out.success { Ok(out.stdout) } else { Err(command_error(&out.stderr, &out.stdout)) }
}

/// Picks the most useful line from CLI error output, skipping banners and boilerplate.
pub fn command_error(stderr: &str, stdout: &str) -> EngineError {
    fn meaningful(text: &str) -> Vec<&str> {
        text.lines().map(str::trim).filter(|l| !l.is_empty()).filter(|l| !is_noise(l)).collect()
    }
    let mut lines = meaningful(stderr);
    if lines.is_empty() {
        lines = meaningful(stdout);
    }
    let message = lines
        .first()
        .map(|l| plain_error(l.trim_start_matches("Error:").trim_start_matches("Error").trim()))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "The engine reported an error without details.".to_string());
    let detail = (lines.len() > 1).then(|| lines.join("\n"));
    EngineError::Command { message: capitalize(&message), detail }
}

/// Banners, warnings and footers that engines print around the actual error.
fn is_noise(line: &str) -> bool {
    let lower = line.to_lowercase();
    line.starts_with("Copyright")
        || line.starts_with("For privacy")
        || lower.starts_with("warning")
        || lower.starts_with("error code:")
        || lower.starts_with("if this error was unexpected")
        || lower.contains("does not support swap limit")
}

/// The message WSL gives when its container session is wedged; a restart clears it.
pub const STUCK_SESSION: &str = "The engine's session is stuck. Restarting the engine usually fixes it.";

/// Runtime errors arrive as a chain of `layer: layer: cause`; people need the cause.
fn plain_error(line: &str) -> String {
    if line.contains("not in the correct state to perform the requested operation") || line.contains("ERROR_INVALID_STATE") {
        return STUCK_SESSION.to_string();
    }
    if let Some(rest) = line.split("exec: \"").nth(1) {
        if let Some((command, tail)) = rest.split_once('"') {
            if tail.contains("not found") {
                return format!("The command \"{command}\" wasn't found in the image.");
            }
            if tail.contains("permission denied") {
                return format!("The command \"{command}\" isn't executable in the image.");
            }
        }
    }
    let line = line.trim_end_matches(": unknown");
    match line.rsplit_once("error during container init: ") {
        Some((_, cause)) => cause.to_string(),
        None => line.to_string(),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Finds an executable on PATH, then in the provided well-known locations.
pub fn find_executable(name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    let file = format!("{name}.exe");
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join(&file))
        .chain(fallbacks.iter().map(PathBuf::from))
        .find(|p| p.is_file())
}

/// Validates a user- or UI-supplied operand so it can't be interpreted as a CLI flag.
pub fn operand(value: &str, what: &str) -> EngineResult<String> {
    let v = value.trim();
    if v.is_empty() {
        return Err(EngineError::InvalidInput(format!("Enter a {what}.")));
    }
    if v.starts_with('-') {
        return Err(EngineError::InvalidInput(format!("A {what} can't start with a hyphen.")));
    }
    if v.len() > 512 || v.chars().any(|c| c.is_control()) {
        return Err(EngineError::InvalidInput(format!("That {what} isn't valid.")));
    }
    Ok(v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operands_reject_flag_injection() {
        assert!(operand("--privileged", "container").is_err());
        assert!(operand("  ", "container").is_err());
        assert!(operand("a\nb", "container").is_err());
        assert_eq!(operand(" web-1 ", "container").unwrap(), "web-1");
    }

    #[test]
    fn a_stuck_wsl_session_reads_as_plain_language() {
        let stderr = "The group or resource is not in the correct state to perform the requested operation. \nError code: ERROR_INVALID_STATE\nIf this error was unexpected, please consider searching for existing issues";
        assert_eq!(command_error(stderr, "").to_string(), STUCK_SESSION);
    }

    #[test]
    fn errors_skip_banners() {
        let e = command_error("Copyright (c) Microsoft\nError: no such container: abc\n", "");
        assert_eq!(e.to_string(), "No such container: abc");
    }

    #[test]
    fn errors_skip_warnings_and_explain_runtime_failures() {
        let stderr = "wsl: Your kernel does not support swap limit capabilities or the cgroup is not mounted. Memory limited without swap.\nfailed to create task for container: failed to create shim task: OCI runtime create failed: runc create failed: unable to start container process: error during container init: exec: \"nope\": executable file not found in $PATH: unknown\nError code: E_INVALIDARG\nIf this error was unexpected, please consider searching for existing issues";
        assert_eq!(command_error(stderr, "").to_string(), "The command \"nope\" wasn't found in the image.");
        let mount = "Error response from daemon: failed to create task: error during container init: error mounting \"/x\" to rootfs: no such file: unknown";
        assert_eq!(command_error(mount, "").to_string(), "Error mounting \"/x\" to rootfs: no such file");
    }
}
