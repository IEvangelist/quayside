//! Keeps a WSL distro running while Docker Engine inside it is the engine in use. WSL stops an
//! idle distro a few seconds after its last `wsl.exe` process exits, and that stops dockerd and
//! every container with it, even under systemd.
//!
//! The hold is a `sleep` inside the distro that owns a lock in `/run`, so whether a distro is
//! held is a question `flock` answers with its exit code. It outlives Quayside on purpose:
//! containers keep running while Quayside restarts or updates, as they would with Docker's
//! service. Switching to another engine releases it; `/run` empties when the distro stops.

use std::{path::Path, time::Duration};

use super::cli;

const LOCK: &str = "/run/quayside-hold.lock";
const PID: &str = "/run/quayside-hold.pid";

fn hold_script() -> String {
    format!("echo $$ > {PID}; exec flock -n {LOCK} sleep infinity")
}

/// Exits 0 when nothing holds the lock, 1 while a hold does.
fn free_script() -> String {
    format!("flock -n {LOCK} true")
}

fn release_script() -> String {
    format!("flock -n {LOCK} true || kill \"$(cat {PID})\"")
}

fn as_root(distro: &str, script: String) -> Vec<String> {
    ["-d", distro, "-u", "root", "--exec", "sh", "-c"].iter().map(|s| s.to_string()).chain([script]).collect()
}

/// Holds `distro` up unless something already does. Runs in the background so callers on the UI
/// path don't wait for WSL.
pub fn keep_alive(wsl: &Path, distro: &str) {
    let (wsl, distro) = (wsl.to_path_buf(), distro.to_string());
    tokio::spawn(async move {
        let free = cli::capture(&wsl, &as_root(&distro, free_script()), Duration::from_secs(30)).await;
        if free.is_ok_and(|out| !out.success) {
            return;
        }
        if let Err(e) = spawn_detached(&wsl, &as_root(&distro, hold_script())) {
            crate::telemetry::warn("wsl keep-alive", &distro, &format!("Couldn't keep the distro running: {e}"));
        }
    });
}

/// Windows command-line quoting for one argument, as `CommandLineToArgvW` reads it back.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Starts a hidden process that inherits none of Quayside's handles, so it can outlive Quayside
/// without holding its pipes open. (`std::process::Command` always lets children inherit.)
#[cfg(windows)]
fn spawn_detached(exe: &Path, args: &[String]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW},
    };
    let line = std::iter::once(quote_arg(&exe.to_string_lossy())).chain(args.iter().map(|a| quote_arg(a))).collect::<Vec<_>>().join(" ");
    let mut wide: Vec<u16> = std::ffi::OsStr::new(&line).encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: zeroed structs are valid inputs; `wide` is NUL-terminated and outlives the call.
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            std::ptr::null(),
            wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
            std::ptr::null(),
            std::ptr::null(),
            &startup,
            &mut info,
        );
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
    }
    Ok(())
}

#[cfg(not(windows))]
fn spawn_detached(exe: &Path, args: &[String]) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
}

/// Lets `distro` go idle again.
pub async fn release(wsl: &Path, distro: &str) {
    let _ = cli::capture(wsl, &as_root(distro, release_script()), Duration::from_secs(30)).await;
}

/// The distro a `-d <distro> --exec ...` prefix runs in.
pub fn distro_of(prefix: &[String]) -> Option<&str> {
    prefix.windows(2).find(|w| w[0] == "-d").map(|w| w[1].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_distro_in_a_prefix() {
        let prefix: Vec<String> = ["-d", "Ubuntu-24.04", "--exec", "docker"].iter().map(|s| s.to_string()).collect();
        assert_eq!(distro_of(&prefix), Some("Ubuntu-24.04"));
        assert_eq!(distro_of(&[]), None);
    }

    #[test]
    fn arguments_survive_windows_quoting() {
        assert_eq!(quote_arg("root"), "root");
        assert_eq!(quote_arg("echo $$ > /run/x; exec sleep infinity"), "\"echo $$ > /run/x; exec sleep infinity\"");
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r"C:\Program Files\x\"), r#""C:\Program Files\x\\""#);
        assert_eq!(quote_arg(""), "\"\"");
    }

    #[test]
    fn holds_run_as_root_under_one_lock() {
        let args = as_root("Ubuntu-24.04", hold_script());
        assert_eq!(args[..6], ["-d", "Ubuntu-24.04", "-u", "root", "--exec", "sh"]);
        assert!(args[7].contains("flock -n /run/quayside-hold.lock sleep infinity"));
        assert!(release_script().starts_with("flock -n /run/quayside-hold.lock true ||"), "only a held lock is released");
    }
}
