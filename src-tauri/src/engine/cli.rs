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
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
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
    let child = command(exe, args).spawn()?;
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| EngineError::Timeout(timeout.as_secs()))??;
    Ok(Captured {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    })
}

/// Runs a command and returns stdout, mapping a non-zero exit to a readable error.
pub async fn run(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<String> {
    let out = capture(exe, args, timeout).await?;
    if out.success {
        Ok(out.stdout)
    } else {
        Err(command_error(&out.stderr, &out.stdout))
    }
}

/// Picks the most useful line from CLI error output, skipping banners and boilerplate.
pub fn command_error(stderr: &str, stdout: &str) -> EngineError {
    fn meaningful(text: &str) -> Vec<&str> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .filter(|l| !l.starts_with("Copyright") && !l.starts_with("For privacy"))
            .collect()
    }
    let mut lines = meaningful(stderr);
    if lines.is_empty() {
        lines = meaningful(stdout);
    }
    let message = lines
        .first()
        .map(|l| l.trim_start_matches("Error:").trim_start_matches("Error").trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "The engine reported an error without details.".to_string());
    let detail = (lines.len() > 1).then(|| lines.join("\n"));
    EngineError::Command { message: capitalize(&message), detail }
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
    fn errors_skip_banners() {
        let e = command_error("Copyright (c) Microsoft\nError: no such container: abc\n", "");
        assert_eq!(e.to_string(), "No such container: abc");
    }
}
