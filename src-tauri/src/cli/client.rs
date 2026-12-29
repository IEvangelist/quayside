//! The terminal's end of the command line: `Ctx` carries the terminal, the options every command
//! takes and the connection to the running app, which it starts when it isn't running.

use std::{
    io::{BufRead, IsTerminal},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use super::{
    Failure, Out, SHIM_ENV,
    protocol::{self, Incoming},
    server::read_line,
};
use crate::mcp::pipe;

/// How long the command line waits for a Quayside it started to open its control channel. The
/// install checks hold a first start to 30 seconds; this leaves room for a slow disk.
const START_WAIT: Duration = Duration::from_secs(90);
/// The most of one answer the command line reads.
const MAX_ANSWER: usize = 64 << 20;

#[cfg(windows)]
type Stream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type Stream = tokio::net::UnixStream;

pub struct Ctx {
    pub out: Out,
    /// `--json`: print JSON rather than text.
    pub json: bool,
    /// `--no-launch`: fail rather than start Quayside.
    pub no_launch: bool,
    /// The command being run, such as `quayside ps`, for messages.
    pub what: String,
    /// Typed through the `quayside.cmd` shim, so `quayside` alone opens the app.
    pub shim: bool,
    /// Someone can answer a question: standard input is a terminal.
    pub interactive: bool,
    input: Box<dyn BufRead + Send>,
    /// The control channel, when it isn't this user's usual one (tests).
    address: Option<String>,
    /// Whether a command may start Quayside. Tests never do.
    may_start: bool,
}

fn runtime() -> Result<tokio::runtime::Runtime, Failure> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| Failure::failed(format!("The command line couldn't start: {e}")))
}

fn not_running(no_launch: bool) -> Failure {
    let failure = Failure::not_running("Quayside isn't running.");
    if no_launch {
        failure.with_hint("Start Quayside, or leave out --no-launch to have the command line start it.")
    } else {
        failure.with_hint("Start Quayside, then try again.")
    }
}

/// The running app's control channel, or `None` when nothing is listening there.
async fn connect(address: &str) -> Result<Option<Stream>, Failure> {
    match pipe::connect_named(address).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(Failure::failed(format!("Quayside's command line channel isn't safe to use: {e}"))),
        Err(_) => Ok(None),
    }
}

/// Sends one request and reads notes until the answer. The write half stays open until then: the
/// app takes it closing as the command being stopped.
pub(super) async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    what: &str,
    method: &str,
    params: Value,
    mut on_note: impl FnMut(Value),
) -> Result<Value, Failure> {
    let answer = converse(stream, what, method, params, |note| {
        on_note(note);
        None
    })
    .await?;
    match answer {
        Ended::Answer(value) => Ok(value),
        Ended::HungUp(_) => Err(Failure::interrupted()),
    }
}

/// How a conversation with the app ended.
pub enum Ended {
    Answer(Value),
    /// The command line hung up first, with this exit code.
    HungUp(i32),
}

/// `exchange`, except that `on_note` can end it early by returning an exit code: the command line
/// then hangs up, which the app takes as the command being done with what it asked for.
pub(super) async fn converse<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    what: &str,
    method: &str,
    params: Value,
    mut on_note: impl FnMut(Value) -> Option<i32>,
) -> Result<Ended, Failure> {
    let (read, mut write) = tokio::io::split(stream);
    let lost = |e: std::io::Error| Failure::failed(format!("The connection to Quayside broke: {e}"));
    write.write_all(protocol::request(1, method, &params).as_bytes()).await.map_err(lost)?;
    write.flush().await.map_err(lost)?;
    let mut reader = BufReader::new(read);
    loop {
        let Some(line) = read_line(&mut reader, MAX_ANSWER).await.map_err(lost)? else {
            return Err(
                Failure::failed("Quayside closed the connection before it answered.").with_hint("It may have quit. Check that it's running, then try again.")
            );
        };
        match protocol::read_incoming(&line, what)? {
            Incoming::Note(note) => {
                if let Some(code) = on_note(note) {
                    return Ok(Ended::HungUp(code));
                }
            }
            Incoming::Answer(result) => return result.map(Ended::Answer),
        }
    }
}

impl Ctx {
    pub fn real() -> Ctx {
        Ctx {
            out: Out::real(),
            json: false,
            no_launch: false,
            what: "quayside".into(),
            shim: std::env::var_os(SHIM_ENV).is_some_and(|v| v == "1"),
            interactive: std::io::stdin().is_terminal(),
            input: Box::new(std::io::BufReader::new(std::io::stdin())),
            address: None,
            may_start: true,
        }
    }

    /// A context for tests: output in memory, `answers` as what's typed at questions, and the
    /// control channel at `address`. It never starts Quayside.
    #[cfg(test)]
    pub fn test(address: &str, answers: &'static str) -> (Ctx, super::term::Captured, super::term::Captured) {
        let (out, stdout, stderr) = Out::memory();
        let ctx = Ctx {
            out,
            json: false,
            no_launch: false,
            what: "quayside".into(),
            shim: false,
            interactive: !answers.is_empty(),
            input: Box::new(std::io::Cursor::new(answers.as_bytes())),
            address: Some(address.into()),
            may_start: false,
        };
        (ctx, stdout, stderr)
    }

    fn address(&self) -> Result<String, Failure> {
        match &self.address {
            Some(address) => Ok(address.clone()),
            None => pipe::control_address().map_err(|e| Failure::failed(format!("Quayside couldn't work out where its command line connects: {e}"))),
        }
    }

    /// Asks the running app, starting Quayside first when it isn't running (unless `--no-launch`).
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        self.follow(method, params, |_, _| {})
    }

    /// The same, handing each note that comes before the answer to `on_note`.
    pub fn follow(&mut self, method: &str, params: Value, mut on_note: impl FnMut(&mut Out, Value)) -> Result<Value, Failure> {
        let runtime = runtime()?;
        let address = self.address()?;
        let stream = match runtime.block_on(connect(&address))? {
            Some(stream) => stream,
            None if self.no_launch => return Err(not_running(true)),
            None => runtime.block_on(self.start(&address, false))?,
        };
        let what = self.what.clone();
        let out = &mut self.out;
        runtime.block_on(exchange(stream, &what, method, params, |note| on_note(out, note)))
    }

    /// `follow`, except that `on_note` can end the request by returning an exit code. The command
    /// line then hangs up, which tells the app it's done with what it asked for, such as a shell
    /// the app got ready for it.
    pub fn session(&mut self, method: &str, params: Value, mut on_note: impl FnMut(&mut Out, Value) -> Option<i32>) -> Result<Ended, Failure> {
        let runtime = runtime()?;
        let address = self.address()?;
        let stream = match runtime.block_on(connect(&address))? {
            Some(stream) => stream,
            None if self.no_launch => return Err(not_running(true)),
            None => runtime.block_on(self.start(&address, false))?,
        };
        let what = self.what.clone();
        let out = &mut self.out;
        runtime.block_on(converse(stream, &what, method, params, |note| on_note(out, note)))
    }

    /// Asks the app only if it's running, within `wait`: `None` when it isn't. Status and
    /// completion use this, so they never start Quayside.
    pub fn ask(&mut self, method: &str, params: Value, wait: Duration) -> Result<Option<Value>, Failure> {
        let runtime = runtime()?;
        let address = self.address()?;
        let what = self.what.clone();
        runtime.block_on(async {
            let Some(stream) = connect(&address).await? else { return Ok(None) };
            match tokio::time::timeout(wait, exchange(stream, &what, method, params, |_| {})).await {
                Ok(answer) => answer.map(Some),
                Err(_) => Err(Failure::failed(format!("Quayside didn't answer within {} seconds.", wait.as_secs().max(1)))),
            }
        })
    }

    /// Whether Quayside is running, without starting it.
    pub fn running(&self) -> Result<bool, Failure> {
        let address = self.address()?;
        Ok(runtime()?.block_on(connect(&address))?.is_some())
    }

    /// Starts Quayside, with its window open when `visible`, and waits until it answers.
    pub fn start_app(&mut self, visible: bool) -> Result<(), Failure> {
        let runtime = runtime()?;
        let address = self.address()?;
        runtime.block_on(self.start(&address, visible)).map(drop)
    }

    async fn start(&mut self, address: &str, visible: bool) -> Result<Stream, Failure> {
        if !self.may_start {
            return Err(not_running(false));
        }
        // A copy that's still starting opens its channel in a moment; one that never will is older
        // than the command line.
        let mut child = if launch::already_running() {
            None
        } else {
            if self.out.err_tty && !self.json {
                self.out.tell("Starting Quayside…");
            }
            Some(launch::start(visible)?)
        };
        let started = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(stream) = connect(address).await? {
                return Ok(stream);
            }
            let handed_off = match &mut child {
                None => started.elapsed() > Duration::from_secs(15),
                // It gave the launch to a copy that was already running and isn't listening.
                Some(Some(process)) => process.exited() && started.elapsed() > Duration::from_secs(5),
                Some(None) => false,
            };
            if handed_off {
                return Err(Failure::not_running("Quayside is running, but it isn't taking commands.")
                    .with_hint("It may be a version from before the command line. Quit it from its icon in the notification area, then try again."));
            }
            if started.elapsed() > START_WAIT {
                return Err(Failure::not_running(format!("Quayside didn't answer within {} seconds of starting.", START_WAIT.as_secs()))
                    .with_hint("Check that its window or notification area icon appeared, then try again."));
            }
        }
    }

    /// Asks a yes-or-no question at the terminal; no is the default. Without a terminal to ask in,
    /// it says which option skips the question.
    pub fn confirm(&mut self, question: &str, yes: &str) -> Result<bool, Failure> {
        if !self.interactive {
            return Err(Failure::usage(format!("There's no terminal to answer a question in. Add {yes} to go ahead without one.")));
        }
        self.out.prompt(&format!("{question} [y/N] "));
        let mut answer = String::new();
        if self.input.read_line(&mut answer).is_err() {
            return Ok(false);
        }
        Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
    }
}

/// Starting Quayside from a terminal, detached from it, so closing the terminal leaves it running.
mod launch {
    #[cfg(unix)]
    use std::process::{Child, Command, Stdio};

    use super::super::Failure;
    use crate::tray::MINIMIZED_FLAG;

    /// On Windows, a Quayside that's running holds the single-instance plugin's mutex, so starting
    /// another copy would only hand the launch to it.
    #[cfg(windows)]
    pub fn already_running() -> bool {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::OpenMutexW};
        let identifier = if cfg!(debug_assertions) { "dev.quayside.debug" } else { "dev.quayside.app" };
        let name: Vec<u16> = format!("{identifier}-sim").encode_utf16().chain(Some(0)).collect();
        const SYNCHRONIZE: u32 = 0x0010_0000;
        // SAFETY: opens a named mutex by a NUL-terminated name and closes the handle it gets.
        unsafe {
            let handle = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
            !handle.is_null() && CloseHandle(handle) != 0
        }
    }

    #[cfg(not(windows))]
    pub fn already_running() -> bool {
        false
    }

    fn failed(e: std::io::Error) -> Failure {
        Failure::not_running(format!("The command line couldn't start Quayside: {e}"))
    }

    /// The process the command line started, while it waits for it to answer.
    pub struct Launched {
        #[cfg(windows)]
        process: windows_sys::Win32::Foundation::HANDLE,
        #[cfg(unix)]
        child: Child,
    }

    impl Launched {
        /// Whether it has already exited, as it does when it hands the launch to a running copy.
        pub fn exited(&mut self) -> bool {
            #[cfg(windows)]
            {
                use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
                // SAFETY: the handle is open until `drop`.
                unsafe { WaitForSingleObject(self.process, 0) == WAIT_OBJECT_0 }
            }
            #[cfg(unix)]
            {
                matches!(self.child.try_wait(), Ok(Some(_)))
            }
        }
    }

    #[cfg(windows)]
    impl Drop for Launched {
        fn drop(&mut self) {
            // SAFETY: CreateProcessW gave this handle, and it's closed once.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.process) };
        }
    }

    /// Starts Quayside hidden in the notification area, or with its window when `visible`.
    /// Returns the process when there's one to watch.
    pub fn start(visible: bool) -> Result<Option<Launched>, Failure> {
        let exe = std::env::current_exe().map_err(failed)?;
        let args: &[&str] = if visible { &[] } else { &[MINIMIZED_FLAG] };
        #[cfg(windows)]
        {
            spawn_windows(&exe, args).map(Some).map_err(failed)
        }
        #[cfg(unix)]
        {
            spawn_unix(exe, args)
        }
    }

    /// The environment without `QUAYSIDE_CLI`, which would make Quayside started with no
    /// arguments run the command line again, as a Windows environment block.
    #[cfg(windows)]
    pub fn environment() -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        let mut vars: Vec<(std::ffi::OsString, std::ffi::OsString)> =
            std::env::vars_os().filter(|(k, _)| !k.eq_ignore_ascii_case(super::super::SHIM_ENV)).collect();
        // Windows wants the block sorted by name, without regard to case.
        vars.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in vars {
            block.extend(k.encode_wide());
            block.push(u16::from(b'='));
            block.extend(v.encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    /// CreateProcessW without handle inheritance: a process started with std's `Command` would get
    /// every handle the terminal gave the command line, its pipes among them, and keep a script
    /// that reads them (`$list = quayside ps`) waiting for as long as Quayside runs.
    #[cfg(windows)]
    fn spawn_windows(exe: &std::path::Path, args: &[&str]) -> std::io::Result<Launched> {
        use std::os::windows::ffi::OsStrExt;

        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION,
                STARTUPINFOW,
            },
        };
        let program: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut line = format!("\"{}\"", exe.display());
        for arg in args {
            line.push(' ');
            line.push_str(arg);
        }
        let mut line: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
        let environment = environment();
        // Not the terminal's folder, which Windows would then keep from being deleted.
        let dir: Option<Vec<u16>> = exe.parent().map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());
        let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_UNICODE_ENVIRONMENT;
        // Out of the terminal's job when it allows that, so closing the terminal doesn't end Quayside.
        for flags in [base | CREATE_BREAKAWAY_FROM_JOB, base] {
            // SAFETY: plain data for CreateProcessW to fill in.
            let (startup, mut info): (STARTUPINFOW, PROCESS_INFORMATION) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
            let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..startup };
            // SAFETY: every string is NUL-terminated and outlives the call, and `line` is writable
            // as CreateProcessW requires. No handles are inherited.
            let ok = unsafe {
                CreateProcessW(
                    program.as_ptr(),
                    line.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    flags,
                    environment.as_ptr().cast(),
                    dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                    &startup,
                    &mut info,
                )
            };
            if ok != 0 {
                // SAFETY: the thread handle isn't needed; the process handle is kept to watch it.
                unsafe { CloseHandle(info.hThread) };
                return Ok(Launched { process: info.hProcess });
            }
        }
        Err(std::io::Error::last_os_error())
    }

    #[cfg(unix)]
    fn spawn_unix(exe: std::path::PathBuf, args: &[&str]) -> Result<Option<Launched>, Failure> {
        #[cfg(target_os = "macos")]
        if let Some(bundle) = exe.ancestors().find(|p| p.extension().is_some_and(|x| x == "app")) {
            // Through Launch Services, as the Dock starts it.
            let mut open = Command::new("/usr/bin/open");
            if !args.is_empty() {
                open.arg("-g");
            }
            open.arg("-a").arg(bundle);
            if !args.is_empty() {
                open.arg("--args").args(args);
            }
            let status = open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(failed)?;
            return if status.success() { Ok(None) } else { Err(Failure::not_running("macOS couldn't open Quayside.")) };
        }
        #[cfg(target_os = "linux")]
        if crate::flatpak::active() {
            // From inside the sandbox, the host starts the Flatpak as its launcher would.
            let launcher = crate::flatpak::launcher().ok_or_else(|| Failure::not_running("Start Quayside from your desktop, then try again."))?;
            Command::new("flatpak-spawn")
                .arg("--host")
                .arg(launcher)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(failed)?;
            return Ok(None);
        }
        use std::os::unix::process::CommandExt;
        // An AppImage runs from a mount that goes away with this process; start the file itself.
        let program = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from).filter(|p| p.is_file()).unwrap_or(exe);
        let mut command = Command::new(&program);
        command.args(args).env_remove(super::super::SHIM_ENV).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(dir) = program.parent() {
            command.current_dir(dir);
        }
        // SAFETY: setsid is async-signal-safe; it gives Quayside a session of its own, away from
        // the terminal's hangup.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        command.spawn().map(|child| Some(Launched { child })).map_err(failed)
    }
}
