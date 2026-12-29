//! The process at the other end of a Docker client connection: which one it is, and whether it's
//! still running, so a session without Ryuk ends when its test process does. Read once per
//! connection and checked every few seconds while sessions run, with no engine call.

/// A process, with when it started, so a PID Windows hands to a new process isn't mistaken for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    started: Option<u64>,
}

impl Process {
    /// The process with this PID now; none when it's already gone.
    pub fn of(pid: u32) -> Option<Process> {
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let started = os::started(pid)?;
        Some(Process { pid, started })
    }

    /// Whether it still runs: the PID is taken, by the same process.
    pub fn alive(&self) -> bool {
        os::started(self.pid).is_some_and(|started| self.started.is_none() || started == self.started)
    }

    /// The folder its tests run in, for the libraries that don't send one: the process's working
    /// directory, read once per connection. Windows and Linux; `None` elsewhere or when it can't
    /// be read.
    pub fn folder(&self) -> Option<String> {
        project_folder(&os::cwd(self.pid)?)
    }

    #[cfg(test)]
    pub fn fake(pid: u32) -> Process {
        Process { pid, started: Some(1) }
    }
}

/// The PID of a client connected to Quayside's pipe or socket.
pub fn peer_pid(stream: &crate::mcp::pipe::ServerStream) -> Option<u32> {
    os::peer_pid(stream)
}

/// The project a test process's working directory means: `C:\src\orders` for
/// `C:\src\orders\bin\Debug\net9.0`, where `dotnet test` runs its test host, and any other folder
/// as it is.
pub fn project_folder(cwd: &str) -> Option<String> {
    let path = cwd.trim().trim_end_matches(['\\', '/']);
    let parts: Vec<&str> = path.split(['\\', '/']).collect();
    // `bin\<configuration>\<framework>`, and a runtime's folder under that.
    let output = |after: usize| {
        parts.len() > after + 1
            && parts[parts.len() - 1 - after].eq_ignore_ascii_case("bin")
            && parts[parts.len() + 1 - after].to_ascii_lowercase().starts_with("net")
    };
    let drop = [2, 3].into_iter().find(|&after| output(after)).map_or(0, |after| after + 1);
    let keep = parts[..parts.len() - drop].iter().map(|p| p.len() + 1).sum::<usize>().saturating_sub(1);
    let folder = &path[..keep];
    (!folder.is_empty() && folder.chars().count() <= 1024 && !folder.chars().any(char::is_control)).then(|| folder.to_string())
}

#[cfg(windows)]
mod os {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};

    use windows_sys::{
        Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation},
        Win32::{
            Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE},
            System::{
                Diagnostics::Debug::ReadProcessMemory,
                Pipes::GetNamedPipeClientProcessId,
                Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ},
            },
        },
    };

    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful OpenProcess and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// When the process started, while it runs; `Some(None)` when Windows won't say when.
    pub fn started(pid: u32) -> Option<Option<u64>> {
        // SAFETY: opening with query-only rights; the handle is closed by `Owned`.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return None;
        }
        let process = Owned(process);
        let mut code = 0u32;
        // SAFETY: `process` is a valid handle with query rights and `code` is a valid out pointer.
        if unsafe { GetExitCodeProcess(process.0, &mut code) } == 0 || code != STILL_ACTIVE as u32 {
            return None;
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: the four out pointers are valid FILETIMEs for the call.
        let ok = unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
        Some(ok.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)))
    }

    pub fn peer_pid(stream: &tokio::net::windows::named_pipe::NamedPipeServer) -> Option<u32> {
        let mut pid = 0u32;
        // SAFETY: the handle belongs to `stream`, which is alive for the call.
        let ok = unsafe { GetNamedPipeClientProcessId(stream.as_raw_handle() as HANDLE, &mut pid) } != 0;
        (ok && pid != 0).then_some(pid)
    }

    /// Reads `into.len()` bytes at `at` in another process.
    #[cfg(target_pointer_width = "64")]
    fn read(process: HANDLE, at: usize, into: &mut [u8]) -> Option<()> {
        let mut done = 0usize;
        // SAFETY: `into` is valid for writes of its length; Windows checks the address in the
        // other process and fails the call rather than reading past what's mapped.
        let ok = unsafe { ReadProcessMemory(process, at as *const c_void, into.as_mut_ptr().cast(), into.len(), &mut done) } != 0;
        (ok && done == into.len()).then_some(())
    }

    /// A process's working directory, from its parameters block, as Process Explorer reads it:
    /// `PEB.ProcessParameters`, then `RTL_USER_PROCESS_PARAMETERS.CurrentDirectory.DosPath`.
    #[cfg(target_pointer_width = "64")]
    pub fn cwd(pid: u32) -> Option<String> {
        const PARAMETERS: usize = 0x20;
        const CURRENT_DIRECTORY: usize = 0x38;
        const MAX_BYTES: usize = 2 * 1024 * 2;
        // SAFETY: opening with query and read rights only; the handle is closed by `Owned`.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
        if process.is_null() {
            return None;
        }
        let process = Owned(process);
        // PROCESS_BASIC_INFORMATION: six pointer-sized fields, the PEB's address second.
        let mut basic = [0usize; 6];
        // SAFETY: `basic` is valid for writes of the size passed.
        let status = unsafe {
            NtQueryInformationProcess(process.0, ProcessBasicInformation, basic.as_mut_ptr().cast(), size_of_val(&basic) as u32, std::ptr::null_mut())
        };
        if status < 0 || basic[1] == 0 {
            return None;
        }
        let mut pointer = [0u8; 8];
        read(process.0, basic[1] + PARAMETERS, &mut pointer)?;
        let parameters = usize::from_le_bytes(pointer);
        // UNICODE_STRING: its length in bytes, then its buffer's address at 8.
        let mut text = [0u8; 16];
        read(process.0, parameters.checked_add(CURRENT_DIRECTORY)?, &mut text)?;
        let length = usize::from(u16::from_le_bytes([text[0], text[1]]));
        let buffer = usize::from_le_bytes(text[8..].try_into().ok()?);
        if length == 0 || length > MAX_BYTES || length % 2 != 0 || buffer == 0 {
            return None;
        }
        let mut bytes = vec![0u8; length];
        read(process.0, buffer, &mut bytes)?;
        let wide: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
        String::from_utf16(&wide).ok()
    }

    #[cfg(not(target_pointer_width = "64"))]
    pub fn cwd(_pid: u32) -> Option<String> {
        None
    }
}

#[cfg(unix)]
mod os {
    /// When the process started (Linux reads it from /proc), while it runs.
    pub fn started(pid: u32) -> Option<Option<u64>> {
        let pid = libc::pid_t::try_from(pid).ok()?;
        // SAFETY: signal 0 only checks that the process exists and may be signalled.
        let exists = unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        if !exists {
            return None;
        }
        Some(start_time(pid))
    }

    #[cfg(target_os = "linux")]
    fn start_time(pid: libc::pid_t) -> Option<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The command can hold spaces and parentheses; fields resume after the last `)`.
        let rest = &stat[stat.rfind(')')? + 1..];
        rest.split_whitespace().nth(19)?.parse().ok()
    }

    #[cfg(not(target_os = "linux"))]
    fn start_time(_pid: libc::pid_t) -> Option<u64> {
        None
    }

    pub fn peer_pid(stream: &tokio::net::UnixStream) -> Option<u32> {
        let pid = stream.peer_cred().ok()?.pid()?;
        u32::try_from(pid).ok().filter(|p| *p != 0)
    }

    #[cfg(target_os = "linux")]
    pub fn cwd(pid: u32) -> Option<String> {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok().map(|p| p.to_string_lossy().into_owned())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn cwd(_pid: u32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that waits half a minute, unless it's killed first.
    fn sleeper() -> std::process::Command {
        let mut command = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" });
        if cfg!(windows) {
            command.args(["-n", "30", "127.0.0.1"]);
        } else {
            command.arg("30");
        }
        command.stdout(std::process::Stdio::null());
        command
    }

    #[test]
    fn a_running_process_is_alive_and_one_that_exited_is_not() {
        let mut child = sleeper().spawn().unwrap();
        let process = Process::of(child.id()).expect("it runs");
        assert!(process.alive());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!process.alive(), "gone once it exits");
        assert!(Process::of(std::process::id()).is_none(), "Quayside is never a test process");
    }

    #[test]
    fn a_test_process_names_its_project_by_where_it_runs() {
        assert_eq!(project_folder(r"C:\src\orders\bin\Debug\net9.0\").as_deref(), Some(r"C:\src\orders"));
        assert_eq!(project_folder(r"C:\src\orders\bin\Release\net8.0-windows\win-x64").as_deref(), Some(r"C:\src\orders"), "with a runtime");
        assert_eq!(project_folder("/home/dev/src/orders/bin/Debug/net9.0").as_deref(), Some("/home/dev/src/orders"));
        assert_eq!(project_folder(r"C:\bin\src\orders").as_deref(), Some(r"C:\bin\src\orders"), "a bin that isn't .NET's output stays");
        assert_eq!(project_folder(r"C:\src\catalog-api\").as_deref(), Some(r"C:\src\catalog-api"));
        assert_eq!(project_folder("/"), None);

        if cfg!(any(windows, target_os = "linux")) {
            let project = std::env::temp_dir().join(format!("quayside-cwd-{}", std::process::id())).join("orders");
            let output = project.join("bin").join("Debug").join("net9.0");
            std::fs::create_dir_all(&output).unwrap();
            let mut child = sleeper().current_dir(&output).spawn().unwrap();
            let folder = Process::of(child.id()).and_then(|p| p.folder());
            child.kill().unwrap();
            child.wait().unwrap();
            let expected = if cfg!(windows) { project.clone() } else { project.canonicalize().unwrap() };
            let _ = std::fs::remove_dir_all(project.parent().unwrap());
            assert_eq!(folder.as_deref().map(std::path::Path::new), Some(expected.as_path()), "read from the running process");
        }
    }
}
