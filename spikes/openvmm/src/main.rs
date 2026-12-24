//! Boots an NVX Alpine guest on OpenVMM, runs one command in it and reports
//! cold boot time, host memory of the VMM process and the command round trip.
//!
//! Usage: openvmm-spike --root <extracted nvx release> [--runs N] [--memory 128M] [--cmd "uname -a"]
//!
//! The guest console is a virtio console that OpenVMM serves on a named pipe
//! (Windows) or Unix socket (Linux); this program connects to it, waits for the
//! boot banner, types the command into the guest's root shell and reads the
//! result back.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const BOOT_BANNER: &str = "NVX-GUEST-BOOT-OK";
const DONE_MARKER: &str = "__QS_DONE__";
const ECHOED_MARKER: &str = "__QS\"\"_DONE__";
const PROMPT: &str = "/ # ";
const TIMEOUT: Duration = Duration::from_secs(60);

struct Options {
    root: PathBuf,
    runs: usize,
    memory: String,
    cmd: String,
}

struct Run {
    boot: Duration,
    command: Duration,
    shutdown: Duration,
    exit_code: Option<i32>,
    memory_after_boot: Option<Memory>,
    memory_after_command: Option<Memory>,
    output: String,
}

#[derive(Clone, Copy)]
struct Memory {
    working_set: u64,
    private: u64,
}

fn main() {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            eprintln!("usage: openvmm-spike --root <nvx release dir> [--runs N] [--memory 128M] [--cmd \"uname -a\"]");
            std::process::exit(2);
        }
    };

    print_artifact_sizes(&options.root);

    let mut runs = Vec::new();
    for index in 1..=options.runs {
        match run_once(&options) {
            Ok(run) => {
                println!(
                    "run {index}: boot {} ms, command {} ms, shutdown {} ms, exit {:?}, working set after boot {}, after command {}, private {}",
                    run.boot.as_millis(),
                    run.command.as_millis(),
                    run.shutdown.as_millis(),
                    run.exit_code,
                    mib(run.memory_after_boot.map(|m| m.working_set)),
                    mib(run.memory_after_command.map(|m| m.working_set)),
                    mib(run.memory_after_command.map(|m| m.private)),
                );
                if index == 1 {
                    println!("--- guest output of `{}` ---", options.cmd);
                    println!("{}", run.output.trim_end());
                    println!("---");
                }
                runs.push(run);
            }
            Err(error) => {
                eprintln!("run {index} failed: {error}");
                std::process::exit(1);
            }
        }
    }

    let mut boots: Vec<u128> = runs.iter().map(|r| r.boot.as_millis()).collect();
    boots.sort_unstable();
    let mut sets: Vec<u64> = runs.iter().filter_map(|r| r.memory_after_command.map(|m| m.working_set)).collect();
    sets.sort_unstable();
    println!(
        "summary over {} runs: boot median {} ms (min {} ms, max {} ms); working set median {}",
        runs.len(),
        boots[boots.len() / 2],
        boots[0],
        boots[boots.len() - 1],
        mib(sets.get(sets.len() / 2).copied()),
    );
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut root = None;
    let mut runs = 5;
    let mut memory = "128M".to_owned();
    let mut cmd = "uname -sr; cat /etc/alpine-release; free -m".to_owned();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--root" => root = Some(PathBuf::from(value()?)),
            "--runs" => runs = value()?.parse().map_err(|_| "--runs takes a number".to_owned())?,
            "--memory" => memory = value()?,
            "--cmd" => cmd = value()?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let root = root.ok_or("--root is required")?;
    if runs == 0 {
        return Err("--runs must be at least 1".into());
    }
    Ok(Options { root, runs, memory, cmd })
}

fn openvmm_path(root: &Path) -> PathBuf {
    let name = if cfg!(windows) { "openvmm.exe" } else { "openvmm" };
    root.join("bin").join(name)
}

fn hypervisor() -> &'static str {
    if cfg!(windows) { "whp" } else { "kvm" }
}

fn print_artifact_sizes(root: &Path) {
    let files = [openvmm_path(root), root.join("guest").join("vmlinux"), root.join("guest").join("initramfs.cpio.gz")];
    let mut total = 0;
    for file in &files {
        let size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        total += size;
        println!("{}: {}", file.display(), mib(Some(size)));
    }
    println!("minimum runtime on disk: {}", mib(Some(total)));
}

fn run_once(options: &Options) -> io::Result<Run> {
    let name = format!("quayside-spike-{}-{}", std::process::id(), unique());
    let log = std::env::temp_dir().join(format!("{name}.log"));
    let mut command = Command::new(openvmm_path(&options.root));
    command
        .arg("--single-process")
        .arg("--machine")
        .arg("microvm")
        .arg("--processors")
        .arg("1")
        .arg("--hypervisor")
        .arg(hypervisor())
        .arg("--memory")
        .arg(&options.memory)
        .arg("--kernel")
        .arg(options.root.join("guest").join("vmlinux"))
        .arg("--initrd")
        .arg(options.root.join("guest").join("initramfs.cpio.gz"))
        .arg("--virtio-console")
        .arg(format!("listen={}", console_endpoint(&name)))
        .arg("--guest-crash-action")
        .arg("exit:196")
        .arg("--log-file")
        .arg(&log)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut command);

    let start = Instant::now();
    let child = Arc::new(Mutex::new(command.spawn()?));
    let pid = lock(&child).id();
    let finished = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let child = Arc::clone(&child);
        let finished = Arc::clone(&finished);
        // Console reads block, so a stuck guest is ended by killing the VMM,
        // which closes the console and fails the pending read.
        thread::spawn(move || {
            while start.elapsed() < TIMEOUT {
                if finished.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let _ = lock(&child).kill();
        })
    };

    let result = drive(options, &child, pid, &name, start);
    finished.store(true, Ordering::Relaxed);
    let _ = watchdog.join();
    if result.is_err() {
        let mut child = lock(&child);
        let _ = child.kill();
        let _ = child.wait();
        if let Ok(text) = std::fs::read_to_string(&log) {
            eprintln!("openvmm log (last 20 lines):");
            for line in text.lines().rev().take(20).collect::<Vec<_>>().iter().rev() {
                eprintln!("  {line}");
            }
        }
    }
    let _ = std::fs::remove_file(&log);
    result
}

fn drive(options: &Options, child: &Mutex<Child>, pid: u32, name: &str, start: Instant) -> io::Result<Run> {
    let mut console = Console::new(open_console(name, start)?);

    console.read_until(BOOT_BANNER)?;
    let boot = start.elapsed();
    console.read_until(PROMPT)?;
    let memory_after_boot = process_memory(pid);

    // The shell echoes what we type, so split the marker with quotes: only the
    // command's real output contains it joined.
    let command_start = Instant::now();
    console.send(&format!("{}; echo {ECHOED_MARKER} $?", options.cmd.replace('\n', " ")))?;
    let output = console.read_until(DONE_MARKER)?;
    let command = command_start.elapsed();
    console.read_until(PROMPT)?;
    let memory_after_command = process_memory(pid);

    let shutdown_start = Instant::now();
    console.send("/sbin/nvx-exit 0")?;
    let exit_code = wait_exit(child, shutdown_start)?;
    Ok(Run {
        boot,
        command,
        shutdown: shutdown_start.elapsed(),
        exit_code,
        memory_after_boot,
        memory_after_command,
        output: output.lines().filter(|line| !line.contains(ECHOED_MARKER)).collect::<Vec<_>>().join("\n"),
    })
}

/// The guest console, driven turn by turn from one thread. OpenVMM serves a
/// single pipe instance, and a synchronous Windows pipe handle serializes reads
/// and writes, so a reader thread would block every write.
struct Console<S> {
    stream: S,
    pending: String,
}

impl<S: Read + Write> Console<S> {
    fn new(stream: S) -> Self {
        Self { stream, pending: String::new() }
    }

    /// Reads until `needle` appears and returns everything before it.
    fn read_until(&mut self, needle: &str) -> io::Result<String> {
        let mut buffer = [0u8; 4096];
        loop {
            if let Some(at) = self.pending.find(needle) {
                let before = self.pending[..at].to_owned();
                self.pending.drain(..at + needle.len());
                return Ok(before);
            }
            let read = self.stream.read(&mut buffer)?;
            if read == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("guest console closed before {needle:?}")));
            }
            self.pending.push_str(&String::from_utf8_lossy(&buffer[..read]).replace('\r', ""));
        }
    }

    fn send(&mut self, line: &str) -> io::Result<()> {
        self.stream.write_all(line.as_bytes())?;
        self.stream.write_all(b"\n")?;
        self.stream.flush()
    }
}

fn unique() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default()
}

fn lock(child: &Mutex<Child>) -> std::sync::MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(windows)]
fn console_endpoint(name: &str) -> String {
    format!("//./pipe/openvmm-microvm-{name}")
}

#[cfg(not(windows))]
fn console_endpoint(name: &str) -> String {
    std::env::temp_dir().join(format!("{name}.sock")).display().to_string()
}

#[cfg(windows)]
fn open_console(name: &str, start: Instant) -> io::Result<std::fs::File> {
    let path = format!(r"\\.\pipe\openvmm-microvm-{name}");
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(file) => return Ok(file),
            Err(_) if start.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(2)),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(not(windows))]
fn open_console(name: &str, start: Instant) -> io::Result<std::os::unix::net::UnixStream> {
    let path = console_endpoint(name);
    loop {
        match std::os::unix::net::UnixStream::connect(&path) {
            Ok(stream) => return Ok(stream),
            Err(_) if start.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(2)),
            Err(error) => return Err(error),
        }
    }
}

fn wait_exit(child: &Mutex<Child>, since: Instant) -> io::Result<Option<i32>> {
    loop {
        if let Some(status) = lock(child).try_wait()? {
            return Ok(status.code());
        }
        if since.elapsed() > TIMEOUT {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "openvmm did not exit"));
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_: &mut Command) {}

/// Working set and private bytes of the VMM process. On WHP and KVM the guest's
/// RAM is mapped from this process, so this is the host cost of one sandbox.
#[cfg(windows)]
fn process_memory(pid: u32) -> Option<Memory> {
    let mut command = Command::new("powershell");
    command.arg("-NoProfile").arg("-Command").arg(format!("$p = Get-Process -Id {pid}; \"$($p.WorkingSet64) $($p.PrivateMemorySize64)\""));
    hide_window(&mut command);
    let output = command.output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split_whitespace().map(|f| f.parse::<u64>().ok());
    Some(Memory { working_set: fields.next()??, private: fields.next()?? })
}

#[cfg(not(windows))]
fn process_memory(pid: u32) -> Option<Memory> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |name: &str| status.lines().find(|line| line.starts_with(name))?.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kib| kib * 1024);
    Some(Memory { working_set: field("VmRSS:")?, private: field("RssAnon:")? })
}

fn mib(bytes: Option<u64>) -> String {
    match bytes {
        Some(bytes) => format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0)),
        None => "n/a".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn requires_root() {
        assert!(parse_args(args(&[])).is_err());
    }

    #[test]
    fn rejects_zero_runs_and_unknown_flags() {
        assert!(parse_args(args(&["--root", "x", "--runs", "0"])).is_err());
        assert!(parse_args(args(&["--root", "x", "--bogus"])).is_err());
        assert!(parse_args(args(&["--root"])).is_err());
    }
}
