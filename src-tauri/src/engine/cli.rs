use std::{
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};

use super::error::{EngineError, EngineResult};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The most a command may print to stdout. Listings, inspects and file previews are far smaller.
pub const MAX_STDOUT_BYTES: usize = 64 << 20;
/// Only the end of stderr is kept: that's where the error is.
const STDERR_TAIL_BYTES: usize = 64 << 10;
/// How long to wait for a killed process to be reaped.
const REAP_TIMEOUT: Duration = Duration::from_secs(5);

/// Builds a child process that never shows a console window and dies with its owner. Tools that
/// make connections of their own (docker, kubectl, helm and the scanners) get Quayside's proxy
/// and added certificates through their environment (`http::tools`). A program Quayside downloaded
/// is checked as `programs` says before it runs: the async helpers below check it first and say
/// why one is refused; here, one found changed is deleted, so it can't start whoever builds this.
pub fn command(exe: &Path, args: &[String]) -> Command {
    let _ = crate::programs::check_blocking(exe);
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // wsl.exe writes UTF-16 unless asked for UTF-8.
    if exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("wsl")) {
        cmd.env("WSL_UTF8", "1");
    }
    crate::http::tools::apply(&mut cmd, exe);
    if let Some(host) = crate::dockerapi::address::inherited() {
        cmd.env("DOCKER_HOST", host);
    }
    #[cfg(windows)]
    {
        fail_without_asking();
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Has Windows return an error, rather than ask on the desktop, when a program can't start: a
/// damaged download brings up "Unsupported 16-Bit Application", and until someone closes it that
/// spawn, and every spawn after it, waits. Child processes inherit the setting.
#[cfg(windows)]
pub fn fail_without_asking() {
    use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SEM_FAILCRITICALERRORS, SetErrorMode};

    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: plain Win32 calls that read and set the process's error mode flags.
    ONCE.call_once(|| unsafe {
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS);
    });
}

/// Ties a long-lived child (an event stream, a followed log, a Docker API connection) to
/// Quayside's lifetime on Windows: it joins a job that Windows closes when Quayside exits, for any
/// reason, which ends it. `kill_on_drop` only covers an orderly shutdown. Other children, like
/// the updater's installer, aren't in the job.
#[cfg(windows)]
pub fn contain(child: &Child) {
    use std::sync::OnceLock;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| {
        // SAFETY: plain Win32 calls; the job handle is kept for the life of the process on purpose.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return 0;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
            job as usize
        }
    });
    if job != 0
        && let Some(handle) = child.raw_handle()
    {
        // SAFETY: both handles are valid; a failure only means the child isn't contained.
        unsafe { AssignProcessToJobObject(job as _, handle as _) };
    }
}

#[cfg(not(windows))]
pub fn contain(_child: &Child) {}

pub struct Captured {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

pub async fn capture(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<Captured> {
    capture_with_code(exe, args, timeout).await.map(|(captured, _)| captured)
}

/// `capture`, with the exit code when the process had one.
pub async fn capture_with_code(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<(Captured, Option<i32>)> {
    let started = crate::telemetry::start();
    let result = capture_untimed(exe, args, timeout).await;
    super::shared::ran(exe, args);
    let kind = crate::telemetry::CallKind::Command;
    match &result {
        Ok((captured, code)) if !captured.success => crate::telemetry::process_failed(kind, exe, args, started, *code, &captured.stderr, &captured.stdout),
        Ok((_, code)) => crate::telemetry::process(kind, exe, args, started, Ok(*code)),
        Err(e) => crate::telemetry::process(kind, exe, args, started, Err(e)),
    }
    result
}

pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: ExitStatus,
}

/// Feeds `input` to a spawned child's stdin (when piped), then collects its output, all within
/// `timeout`. Stdout is capped at `MAX_STDOUT_BYTES` and stderr keeps its tail. On a timeout or
/// an oversized output the child is killed and reaped.
pub async fn finish(child: Child, timeout: Duration, input: Option<&[u8]>) -> EngineResult<Output> {
    finish_capped(child, timeout, input, MAX_STDOUT_BYTES).await
}

async fn finish_capped(mut child: Child, timeout: Duration, input: Option<&[u8]>, stdout_cap: usize) -> EngineResult<Output> {
    let (stdout, stderr, stdin) = (child.stdout.take(), child.stderr.take(), child.stdin.take());
    let work = async {
        let write = async {
            if let (Some(mut pipe), Some(bytes)) = (stdin, input) {
                // A process that exits without reading its input reports that through its exit code.
                let _ = pipe.write_all(bytes).await;
            }
            Ok::<(), EngineError>(())
        };
        let (stdout, stderr, ()) = tokio::try_join!(read_capped(stdout, stdout_cap), read_tail(stderr, STDERR_TAIL_BYTES), write)?;
        let status = child.wait().await?;
        Ok::<_, EngineError>(Output { stdout, stderr, status })
    };
    let result = match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => Err(EngineError::Timeout(timeout.as_secs())),
    };
    if result.is_err() {
        let _ = tokio::time::timeout(REAP_TIMEOUT, child.kill()).await;
    }
    result
}

async fn read_capped(pipe: Option<impl AsyncRead + Unpin>, cap: usize) -> EngineResult<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(pipe) = pipe {
        // One byte past the cap tells "exactly at the cap" from "over it".
        pipe.take(cap as u64 + 1).read_to_end(&mut bytes).await?;
    }
    if bytes.len() > cap {
        return Err(EngineError::Io(format!("The command printed more than {} MB, so Quayside stopped it.", cap.div_ceil(1 << 20))));
    }
    Ok(bytes)
}

async fn read_tail(pipe: Option<impl AsyncRead + Unpin>, keep: usize) -> EngineResult<Vec<u8>> {
    let mut tail = Vec::new();
    let Some(mut pipe) = pipe else { return Ok(tail) };
    let mut chunk = [0u8; 8192];
    loop {
        let n = pipe.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        tail.extend_from_slice(&chunk[..n]);
        if tail.len() > keep * 2 {
            tail.drain(..tail.len() - keep);
        }
    }
    if tail.len() > keep {
        tail.drain(..tail.len() - keep);
    }
    Ok(tail)
}

async fn capture_untimed(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<(Captured, Option<i32>)> {
    crate::programs::check(exe).await?;
    let output = finish(command(exe, args).spawn()?, timeout, None).await?;
    Ok((
        Captured {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            success: output.status.success(),
        },
        output.status.code(),
    ))
}

/// The most the first line may hold to be read as a PID.
const PID_LINE: u64 = 24;

/// A PID as a shell's `echo $$` says it. PID 1 is the container's own first process, never a
/// command's, and isn't taken: signalling `-1` would reach every process.
pub fn pid_of(line: &[u8]) -> Option<u32> {
    std::str::from_utf8(line).ok()?.trim().parse::<u32>().ok().filter(|pid| *pid > 1)
}

/// `capture_with_code` for a process whose first line of output is a PID: a command started
/// through `sh -c 'echo $$; exec "$@"'` (`engine::stoppable`). The output comes back without that
/// line, and the PID with it as soon as it was said, even when the time limit cut the process short.
pub async fn capture_with_pid(exe: &Path, args: &[String], timeout: Duration) -> (Option<u32>, EngineResult<(Captured, Option<i32>)>) {
    let started = crate::telemetry::start();
    let mut pid = None;
    let result = capture_pid_untimed(exe, args, timeout, &mut pid).await;
    let kind = crate::telemetry::CallKind::Command;
    match &result {
        Ok((captured, code)) if !captured.success => crate::telemetry::process_failed(kind, exe, args, started, *code, &captured.stderr, &captured.stdout),
        Ok((_, code)) => crate::telemetry::process(kind, exe, args, started, Ok(*code)),
        Err(e) => crate::telemetry::process(kind, exe, args, started, Err(e)),
    }
    (pid, result)
}

async fn capture_pid_untimed(exe: &Path, args: &[String], timeout: Duration, pid: &mut Option<u32>) -> EngineResult<(Captured, Option<i32>)> {
    crate::programs::check(exe).await?;
    let mut child = command(exe, args).spawn()?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let work = async {
        let out = async {
            let mut bytes = Vec::new();
            if let Some(pipe) = stdout {
                let mut pipe = tokio::io::BufReader::new(pipe);
                (&mut pipe).take(PID_LINE).read_until(b'\n', &mut bytes).await?;
                if let Some(said) = pid_of(&bytes) {
                    *pid = Some(said);
                    bytes.clear();
                }
                // One byte past the cap tells "exactly at the cap" from "over it".
                let left = (MAX_STDOUT_BYTES + 1).saturating_sub(bytes.len());
                (&mut pipe).take(left as u64).read_to_end(&mut bytes).await?;
            }
            if bytes.len() > MAX_STDOUT_BYTES {
                return Err(EngineError::Io(format!("The command printed more than {} MB, so Quayside stopped it.", MAX_STDOUT_BYTES.div_ceil(1 << 20))));
            }
            Ok(bytes)
        };
        let (stdout, stderr) = tokio::try_join!(out, read_tail(stderr, STDERR_TAIL_BYTES))?;
        let status = child.wait().await?;
        Ok::<_, EngineError>(Output { stdout, stderr, status })
    };
    let result = match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => Err(EngineError::Timeout(timeout.as_secs())),
    };
    if result.is_err() {
        let _ = tokio::time::timeout(REAP_TIMEOUT, child.kill()).await;
    }
    let output = result?;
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
        crate::programs::check(exe).await?;
        finish(command(exe, args).spawn()?, timeout, None).await
    }
    .await;
    super::shared::ran(exe, args);
    let kind = crate::telemetry::CallKind::Command;
    match result {
        Ok(output) if output.status.success() => {
            crate::telemetry::process(kind, exe, args, started, Ok(output.status.code()));
            Ok(output.stdout)
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            crate::telemetry::process_failed(kind, exe, args, started, output.status.code(), &stderr, "");
            Err(command_error(&stderr, ""))
        }
        Err(e) => {
            crate::telemetry::process(kind, exe, args, started, Err(&e));
            Err(e)
        }
    }
}

/// Runs a command with `input` on its stdin and returns stdout, recorded like any call.
pub async fn run_with_input(exe: &Path, args: &[String], input: &[u8], timeout: Duration) -> EngineResult<String> {
    let started = crate::telemetry::start();
    let result = async {
        crate::programs::check(exe).await?;
        let mut cmd = command(exe, args);
        cmd.stdin(Stdio::piped());
        finish(cmd.spawn()?, timeout, Some(input)).await
    }
    .await;
    super::shared::ran(exe, args);
    let kind = crate::telemetry::CallKind::Command;
    match result {
        Ok(output) => {
            let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr));
            if output.status.success() {
                crate::telemetry::process(kind, exe, args, started, Ok(output.status.code()));
                Ok(stdout)
            } else {
                crate::telemetry::process_failed(kind, exe, args, started, output.status.code(), &stderr, &stdout);
                Err(command_error(&stderr, &stdout))
            }
        }
        Err(e) => {
            crate::telemetry::process(kind, exe, args, started, Err(&e));
            Err(e)
        }
    }
}

/// Runs a command in `cwd` and returns stdout, recorded like any call. For tools that read paths
/// relative to where they run, like Bake's definitions.
pub async fn run_in(exe: &Path, args: &[String], cwd: &Path, timeout: Duration) -> EngineResult<String> {
    let started = crate::telemetry::start();
    let result = async {
        crate::programs::check(exe).await?;
        let mut cmd = command(exe, args);
        cmd.current_dir(cwd);
        finish(cmd.spawn()?, timeout, None).await
    }
    .await;
    super::shared::ran(exe, args);
    let kind = crate::telemetry::CallKind::Command;
    match result {
        Ok(output) => {
            let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr));
            if output.status.success() {
                crate::telemetry::process(kind, exe, args, started, Ok(output.status.code()));
                Ok(stdout)
            } else {
                crate::telemetry::process_failed(kind, exe, args, started, output.status.code(), &stderr, &stdout);
                Err(command_error(&stderr, &stdout))
            }
        }
        Err(e) => {
            crate::telemetry::process(kind, exe, args, started, Err(&e));
            Err(e)
        }
    }
}

/// Runs a command and returns stdout, mapping a non-zero exit to a readable error.
pub async fn run(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<String> {
    let out = capture(exe, args, timeout).await?;
    if out.success { Ok(out.stdout) } else { Err(command_error(&out.stderr, &out.stdout)) }
}

/// What `command_error` says when a command printed nothing it could use.
pub const NO_DETAILS: &str = "The engine reported an error without details.";

/// Output lines worth showing: not blank, not a banner or footer.
pub fn meaningful_lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).filter(|l| !is_noise(l)).collect()
}

/// Picks the most useful line from CLI error output, skipping banners and boilerplate.
pub fn command_error(stderr: &str, stdout: &str) -> EngineError {
    let meaningful = meaningful_lines;
    if wsl_error_code(stderr) == Some("ERROR_INVALID_STATE") {
        return EngineError::SessionStuck;
    }
    let mut lines = meaningful(stderr);
    if lines.is_empty() {
        lines = meaningful(stdout);
    }
    // NVIDIA's container toolkit buries its reason at the end of a runtime chain.
    if let Some(message) = super::gpus::explain_failure(stderr) {
        return EngineError::Command { message, detail: Some(lines.join("\n")).filter(|d| !d.is_empty()) };
    }
    // A failure that printed only warnings: they're better than nothing.
    if lines.is_empty() {
        lines = stderr.lines().map(str::trim).filter(|l| l.to_lowercase().starts_with("warning")).collect();
    }
    // Progress often comes first (`#0 building with "default" instance`); the error says so.
    let message = lines
        .iter()
        .find(|l| reads_as_error(l))
        .or(lines.first())
        .map(|l| plain_error(l.trim_start_matches("ERROR:").trim_start_matches("Error:").trim_start_matches("Error").trim()))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| NO_DETAILS.to_string());
    let detail = (lines.len() > 1).then(|| lines.join("\n"));
    EngineError::Command { message: capitalize(&message), detail }
}

/// The code WSL prints on its own `Error code: <code>` line.
pub fn wsl_error_code(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.trim().strip_prefix("Error code:")).map(str::trim).filter(|c| !c.is_empty())
}

/// A line that starts the way CLIs start their errors: `Error:`, `ERROR:`, `error:`, `fatal:`,
/// apt's `E:`, or a `failed to …` chain.
fn reads_as_error(line: &str) -> bool {
    let lower = line.to_lowercase();
    ["error", "fatal", "e: ", "failed", "unable to", "cannot "].iter().any(|p| lower.starts_with(p))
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

/// Runtime errors arrive as a chain of `layer: layer: cause`; people need the cause.
fn plain_error(line: &str) -> String {
    if let Some(rest) = line.split("exec: \"").nth(1) && let Some((command, tail)) = rest.split_once('"') {
        if tail.contains("not found") {
            return format!("The command \"{command}\" wasn't found in the image.");
        }
        if tail.contains("permission denied") {
            return format!("The command \"{command}\" isn't executable in the image.");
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

/// Finds an executable on PATH, then in the provided well-known locations. Inside a Flatpak the
/// program is the host's, run through a script (`crate::flatpak`).
pub fn find_executable(name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    if crate::flatpak::active() {
        return crate::flatpak::host_program(name, fallbacks);
    }
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join(&file))
        .chain(fallbacks.iter().map(PathBuf::from))
        .find(|p| is_executable(p))
}

/// Apps opened from the Dock, Finder or a desktop launcher get a minimal PATH, without the folders
/// where Homebrew, Colima, OrbStack, Podman, Docker's credential helpers and the user's own tools
/// live. This adds the usual ones that exist, so engine CLIs and the helpers they run are found
/// as they are in a terminal. Call it first thing in `main`, before any thread starts.
pub fn complete_path() {
    #[cfg(unix)]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut usual: Vec<PathBuf> = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "/opt/podman/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin", "/snap/bin"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        if let Some(home) = home {
            usual.extend([".local/bin", ".orbstack/bin", ".rd/bin", ".docker/bin", ".aspire/bin", "bin"].map(|d| home.join(d)));
        }
        usual.retain(|d| d.is_dir());
        if let Some(path) = completed_path(&std::env::var_os("PATH").unwrap_or_default(), &usual) {
            // SAFETY: `main` calls this before it starts any thread, so nothing reads the
            // environment concurrently.
            unsafe { std::env::set_var("PATH", path) };
        }
    }
}

/// `current` with the folders in `usual` it lacks added at the end, or `None` when it has them all.
#[cfg_attr(not(unix), allow(dead_code))]
fn completed_path(current: &std::ffi::OsStr, usual: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(current).collect();
    let missing: Vec<PathBuf> = usual.iter().filter(|d| !dirs.contains(d)).cloned().collect();
    if missing.is_empty() {
        return None;
    }
    dirs.extend(missing);
    std::env::join_paths(dirs).ok()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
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

    fn shell(script: &str) -> Command {
        #[cfg(windows)]
        let (exe, args) = ("cmd", vec!["/C".to_string(), script.to_string()]);
        #[cfg(not(windows))]
        let (exe, args) = ("sh", vec!["-c".to_string(), script.to_string()]);
        command(Path::new(exe), &args)
    }

    #[tokio::test]
    async fn output_past_the_cap_stops_the_command() {
        let child = shell("echo 0123456789012345678901234567890123456789").spawn().unwrap();
        let result = finish_capped(child, Duration::from_secs(30), None, 16).await;
        assert!(matches!(result, Err(EngineError::Io(m)) if m.contains("more than")));
        let child = shell("echo hi").spawn().unwrap();
        let output = finish_capped(child, Duration::from_secs(30), None, 16).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hi");
    }

    #[tokio::test]
    async fn stderr_keeps_only_its_tail() {
        let tail = read_tail(Some(&b"0123456789"[..]), 4).await.unwrap();
        assert_eq!(tail, b"6789");
    }

    // On a desktop, a program Windows can't start used to bring up a dialog that held this spawn
    // and every later one until someone closed it. CI has no desktop to show it on, so the error
    // mode is checked too.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_program_windows_cant_start_fails_without_a_dialog() {
        use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SEM_FAILCRITICALERRORS};

        let dir = std::env::temp_dir().join(format!("quayside-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("broken.exe");
        std::fs::write(&exe, "not a program").unwrap();
        assert!(run(&exe, &[], Duration::from_secs(10)).await.is_err());
        // SAFETY: reads the process's error mode flags.
        assert_ne!(unsafe { GetErrorMode() } & SEM_FAILCRITICALERRORS, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_path_gains_only_the_usual_folders_it_lacks() {
        let usual = [PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/bin")];
        assert_eq!(completed_path("/usr/bin:/bin".as_ref(), &usual).unwrap(), "/usr/bin:/bin:/opt/homebrew/bin");
        assert_eq!(completed_path("/opt/homebrew/bin:/usr/bin".as_ref(), &usual), None);
    }

    #[test]
    fn operands_reject_flag_injection() {
        assert!(operand("--privileged", "container").is_err());
        assert!(operand("  ", "container").is_err());
        assert!(operand("a\nb", "container").is_err());
        assert_eq!(operand(" web-1 ", "container").unwrap(), "web-1");
    }

    #[test]
    fn a_stuck_wsl_session_is_told_by_its_error_code() {
        let stderr = "The group or resource is not in the correct state to perform the requested operation. \nError code: ERROR_INVALID_STATE\nIf this error was unexpected, please consider searching for existing issues";
        assert!(matches!(command_error(stderr, ""), EngineError::SessionStuck));
        let other = "A fatal error was returned by plugin 'DefenderforEndpointPlug-in'\nError code: E_UNEXPECTED";
        assert_eq!(wsl_error_code(other), Some("E_UNEXPECTED"));
        assert!(matches!(command_error(other, ""), EngineError::Command { .. }), "other WSL errors pass through as the engine said them");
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

    #[test]
    fn the_error_line_wins_over_progress_before_it() {
        let build = "#0 building with \"default\" instance using docker driver\n#1 [internal] load build definition from Dockerfile\nERROR: failed to solve: failed to read dockerfile: open Dockerfile: no such file or directory";
        assert_eq!(command_error(build, "").to_string(), "Failed to solve: failed to read dockerfile: open Dockerfile: no such file or directory");
        let apt = "Reading package lists...\nE: Unable to locate package docker-ce";
        assert_eq!(command_error(apt, "").to_string(), "E: Unable to locate package docker-ce");
        assert_eq!(
            command_error("The group or resource is busy.\nTry again.", "").to_string(),
            "The group or resource is busy.",
            "no error marker: the first line"
        );
    }

    #[test]
    fn a_failure_that_printed_only_warnings_shows_them() {
        let e = command_error("WARNING: The requested image's platform (linux/arm64) does not match the detected host platform (linux/amd64)", "");
        assert!(e.to_string().contains("does not match the detected host platform"), "{e}");
    }
}
