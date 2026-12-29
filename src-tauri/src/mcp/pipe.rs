//! The local channel between `quayside mcp` and the running app: a named pipe on Windows that only
//! the signed-in user can open, and a `0600` Unix socket in a private folder elsewhere. Nothing
//! listens on the network. The relay also checks that the pipe's server runs as the same user, and
//! on Windows at Medium integrity or higher, so neither another account nor a sandboxed program of
//! the user's own can stand in for Quayside.

/// Medium integrity, the level a signed-in user's programs run at.
#[cfg_attr(not(windows), allow(dead_code))]
const MEDIUM_INTEGRITY: u32 = 0x2000;

/// Whether a pipe server at integrity level `server` can be Quayside for a client at `client`: at
/// least Medium, or the client's own level when the client runs lower. A low-integrity program can
/// make a pipe by Quayside's name while Quayside isn't holding it; an elevated terminal still reaches
/// Quayside running normally.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn trusted_level(client: u32, server: u32) -> bool {
    server >= client.min(MEDIUM_INTEGRITY)
}

/// The pipe for one user, keeping debug builds apart from the installed app as their data is.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pipe_name(sid: &str, debug: bool) -> String {
    format!(r"\\.\pipe\quayside-mcp{}-{sid}", if debug { "-debug" } else { "" })
}

/// The command line's pipe to the app (`cli/server.rs`), beside the MCP server's and as private.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn control_pipe_name(sid: &str, debug: bool) -> String {
    format!(r"\\.\pipe\quayside-control{}-{sid}", if debug { "-debug" } else { "" })
}

/// A DACL granting the user full access and nobody else, not even administrators or SYSTEM.
/// `P` stops inherited entries from widening it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pipe_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

/// A string SID such as `S-1-5-21-…`; anything else would change what the pipe name or ACL means.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn valid_sid(sid: &str) -> bool {
    sid.len() <= 184 && sid.strip_prefix("S-").is_some_and(|rest| !rest.is_empty() && rest.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
}

#[cfg(windows)]
pub use self::windows::*;

#[cfg(windows)]
mod windows {
    use std::{
        ffi::{OsString, c_void},
        io,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
        path::PathBuf,
        time::{Duration, Instant},
    };

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, PipeMode, ServerOptions};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_SUCCESS, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, GetSecurityInfo, SDDL_REVISION_1,
                SE_KERNEL_OBJECT,
            },
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
            SECURITY_ATTRIBUTES, SID_NAME_USE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenIntegrityLevel, TokenUser,
        },
        Storage::FileSystem::{CreateFileW, OPEN_EXISTING, SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT},
        System::{
            Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId, WaitNamedPipeW},
            Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
    };

    use super::{control_pipe_name, pipe_name, pipe_sddl, trusted_level, valid_sid};

    pub type ServerStream = NamedPipeServer;

    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful Open* call and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn wide_to_string(ptr: *const u16) -> String {
        // SAFETY: `ptr` is a NUL-terminated string returned by the OS.
        unsafe {
            let len = (0..).take_while(|&i| *ptr.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
    }

    /// The user SID of a process, as a string.
    fn process_sid(process: HANDLE) -> io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `process` is a valid process handle and `token` receives a new handle on success.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Owned(token);
        let mut len = 0u32;
        // SAFETY: a null buffer of size 0 only asks for the size needed.
        unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64s keep the buffer aligned for TOKEN_USER.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `len` bytes.
        if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above filled `buf` with a TOKEN_USER.
        let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid };
        // SAFETY: `sid` points into `buf`, which is alive.
        unsafe { sid_string(sid) }
    }

    /// A SID as text, such as `S-1-5-21-…`.
    ///
    /// # Safety
    /// `sid` must point to a valid SID for the duration of the call.
    unsafe fn sid_string(sid: PSID) -> io::Result<String> {
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: the caller passes a valid SID; `text` is freed with LocalFree below.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let out = wide_to_string(text);
        // SAFETY: allocated by ConvertSidToStringSidW.
        unsafe { LocalFree(text.cast()) };
        Ok(out)
    }

    pub fn current_user_sid() -> io::Result<String> {
        // SAFETY: the pseudo handle for the current process needs no closing.
        process_sid(unsafe { GetCurrentProcess() })
    }

    /// A process's integrity level: its mandatory label's last RID, such as 0x1000 for Low and
    /// 0x2000 for Medium.
    fn process_integrity(process: HANDLE) -> io::Result<u32> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `process` is a valid process handle and `token` receives a new handle on success.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Owned(token);
        let mut len = 0u32;
        // SAFETY: a null buffer of size 0 only asks for the size needed.
        unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, std::ptr::null_mut(), 0, &mut len) };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64s keep the buffer aligned for TOKEN_MANDATORY_LABEL.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `len` bytes.
        if unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above filled `buf` with a TOKEN_MANDATORY_LABEL whose SID points into it.
        let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid };
        // SAFETY: `sid` is a valid SID in `buf`, which is alive for both calls.
        let count = unsafe { *GetSidSubAuthorityCount(sid) };
        if count == 0 {
            return Err(io::Error::other("The process's integrity label has no level."));
        }
        // SAFETY: the index is within the SID's sub-authorities.
        Ok(unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
    }

    /// A process's integrity level, such as 0x1000 for Low and 0x2000 for Medium.
    pub(crate) fn integrity_of_pid(pid: u32) -> io::Result<u32> {
        // SAFETY: opening with query-only rights; the handle is closed by `Owned`.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = Owned(process);
        process_integrity(process.0)
    }

    /// The user SID a process runs as. Another account's processes can't be opened from here.
    pub(crate) fn sid_of_pid(pid: u32) -> io::Result<String> {
        // SAFETY: opening with query-only rights; the handle is closed by `Owned`.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = Owned(process);
        process_sid(process.0)
    }

    /// This process's integrity level.
    pub(crate) fn current_integrity() -> io::Result<u32> {
        // SAFETY: the pseudo handle for the current process needs no closing.
        process_integrity(unsafe { GetCurrentProcess() })
    }

    /// The program a process runs, as a full path.
    pub(crate) fn image_of_pid(pid: u32) -> io::Result<PathBuf> {
        // SAFETY: opening with query-only rights; the handle is closed by `Owned`.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = Owned(process);
        // Room for the longest path Windows has.
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` UTF-16 units; the call writes at most that many and sets `len`.
        if unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        buf.truncate(len as usize);
        Ok(PathBuf::from(OsString::from_wide(&buf)))
    }

    /// `DOMAIN\name` for a SID, when Windows can name it. Naming a domain account can wait on the
    /// network, so call this off the async runtime.
    pub(crate) fn account_name(sid: &str) -> Option<String> {
        if !valid_sid(sid) {
            return None;
        }
        let wide: Vec<u16> = sid.encode_utf16().chain(Some(0)).collect();
        let mut psid: PSID = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated; `psid` receives a LocalAlloc'd SID, freed below.
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut psid) } == 0 {
            return None;
        }
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
        let mut kind: SID_NAME_USE = 0;
        // SAFETY: `psid` is a valid SID and each buffer holds the length passed with it.
        let ok = unsafe { LookupAccountSidW(std::ptr::null(), psid, name.as_mut_ptr(), &mut name_len, domain.as_mut_ptr(), &mut domain_len, &mut kind) } != 0;
        // SAFETY: allocated by ConvertStringSidToSidW.
        unsafe { LocalFree(psid) };
        if !ok {
            return None;
        }
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        let domain = String::from_utf16_lossy(&domain[..domain_len as usize]);
        Some(if domain.is_empty() { name } else { format!(r"{domain}\{name}") })
    }

    /// Who serves a pipe, as `peek` reads it.
    #[derive(Debug, Clone, Default, PartialEq)]
    pub(crate) struct PipeServer {
        /// The server's process ID.
        pub pid: Option<u32>,
        /// The SID that owns the pipe: its creator.
        pub owner: Option<String>,
    }

    /// Opens a pipe as a client, sends nothing and closes it again, reading which process serves
    /// it and who owns it. `SECURITY_ANONYMOUS` keeps the server from identifying or impersonating
    /// Quayside. `NotFound` means nothing has the name; `PermissionDenied`, a pipe this user can't
    /// open.
    pub(crate) fn peek(name: &str) -> io::Result<PipeServer> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let open = || {
            // SAFETY: `wide` is NUL-terminated; a valid handle is closed by `Owned` below.
            unsafe {
                CreateFileW(wide.as_ptr(), GENERIC_READ, 0, std::ptr::null(), OPEN_EXISTING, SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS, std::ptr::null_mut())
            }
        };
        let mut handle = open();
        if handle == INVALID_HANDLE_VALUE && io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_BUSY as i32) {
            // Every instance is serving a client; wait for one, as a Docker client would.
            // SAFETY: `wide` is NUL-terminated.
            unsafe { WaitNamedPipeW(wide.as_ptr(), 2_000) };
            handle = open();
        }
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let pipe = Owned(handle);
        Ok(server_of(pipe.0))
    }

    /// Which process serves a pipe and who owns it, through a client handle to it: the connection
    /// itself, so it's the server that will answer it, not one found by connecting again.
    pub(crate) fn server_of(handle: HANDLE) -> PipeServer {
        let mut pid = 0u32;
        // SAFETY: the caller's handle is a client end of the pipe and stays open while this runs.
        let pid = (unsafe { GetNamedPipeServerProcessId(handle, &mut pid) } != 0).then_some(pid);
        PipeServer { pid, owner: owner_of(handle) }
    }

    /// The SID that owns a kernel object, through a handle opened with `READ_CONTROL`.
    fn owner_of(handle: HANDLE) -> Option<String> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `handle` is open; on success `owner` points into `sd`, which is freed below.
        let status = unsafe {
            GetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        // SAFETY: `owner` points into `sd`, still allocated here.
        let text = (status == ERROR_SUCCESS && !owner.is_null()).then(|| unsafe { sid_string(owner) }.ok()).flatten();
        if !sd.is_null() {
            // SAFETY: allocated by GetSecurityInfo.
            unsafe { LocalFree(sd) };
        }
        text
    }

    fn user_sid() -> io::Result<String> {
        let sid = current_user_sid()?;
        if !valid_sid(&sid) {
            return Err(io::Error::other(format!("Unexpected user SID {sid}")));
        }
        Ok(sid)
    }

    /// Where the running app listens for this user.
    pub fn address() -> io::Result<String> {
        Ok(pipe_name(&user_sid()?, cfg!(debug_assertions)))
    }

    /// Where the running app takes `quayside` commands from this user.
    pub fn control_address() -> io::Result<String> {
        Ok(control_pipe_name(&user_sid()?, cfg!(debug_assertions)))
    }

    struct Descriptor(PSECURITY_DESCRIPTOR);

    // SAFETY: the descriptor is immutable once built and only read by CreateNamedPipe.
    unsafe impl Send for Descriptor {}
    unsafe impl Sync for Descriptor {}

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(self.0) };
        }
    }

    fn descriptor(sddl: &str) -> io::Result<Descriptor> {
        let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor on success.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }

    /// The app's end: one pipe instance always waiting, each limited to the current user.
    pub struct Listener {
        name: String,
        sid: String,
        descriptor: Descriptor,
        mode: PipeMode,
        next: NamedPipeServer,
    }

    impl Listener {
        /// Creates the first instance. Failing when the name already exists means another program
        /// got there first, and Quayside won't share it.
        pub async fn bind() -> io::Result<Self> {
            Self::bind_named(&address()?).await
        }

        pub async fn bind_named(name: &str) -> io::Result<Self> {
            Self::bind_mode(name, PipeMode::Byte, 10).await
        }

        /// A pipe in message mode, as dockerd's is: a client ends its input and still reads the
        /// answer by sending a zero-byte message, which reads here as the end of the input.
        pub async fn bind_messages(name: &str) -> io::Result<Self> {
            Self::bind_mode(name, PipeMode::Message, 10).await
        }

        /// `bind_messages` in one attempt, without waiting for a pipe that may still be closing:
        /// for checking again whether a name another program held is free.
        pub(crate) async fn try_bind_messages(name: &str) -> io::Result<Self> {
            Self::bind_mode(name, PipeMode::Message, 0).await
        }

        async fn bind_mode(name: &str, mode: PipeMode, retries: u32) -> io::Result<Self> {
            let sid = user_sid()?;
            let name = name.to_string();
            let descriptor = descriptor(&pipe_sddl(&sid))?;
            // A pipe from a moment ago may still be closing after the server was turned off and on.
            let mut attempt = 0;
            let next = loop {
                match create(&name, &descriptor, true, mode) {
                    Ok(pipe) => break pipe,
                    Err(_) if attempt < retries => {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Err(e) => return Err(e),
                }
            };
            Ok(Self { name, sid, descriptor, mode, next })
        }

        /// The next client, or `None` when one connected but was turned away (or left at once).
        /// An error means no further instance could be created.
        pub async fn accept(&mut self) -> io::Result<Option<NamedPipeServer>> {
            let result = self.next.connect().await;
            let connected = std::mem::replace(&mut self.next, create(&self.name, &self.descriptor, false, self.mode)?);
            if result.is_err() {
                return Ok(None);
            }
            let mut pid = 0u32;
            // SAFETY: the handle belongs to `connected`, which is alive.
            let ok = unsafe { GetNamedPipeClientProcessId(connected.as_raw_handle() as HANDLE, &mut pid) } != 0;
            // The DACL already limits the pipe to this user; this turns away anything that's
            // positively someone else. An elevated agent's token can't always be read from here,
            // and that isn't a reason to refuse it.
            if !ok || sid_of_pid(pid).is_ok_and(|sid| sid != self.sid) {
                crate::telemetry::warn("Pipe · connect", &self.name, "Turned away a client running as a different user.");
                return Ok(None);
            }
            Ok(Some(connected))
        }
    }

    fn create(name: &str, descriptor: &Descriptor, first: bool, mode: PipeMode) -> io::Result<NamedPipeServer> {
        let mut attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor.0, bInheritHandle: 0 };
        // SAFETY: `attributes` and the descriptor it points to outlive the call.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .pipe_mode(mode)
                .create_with_security_attributes_raw(name, (&mut attributes as *mut SECURITY_ATTRIBUTES).cast::<c_void>())
        }
    }

    /// The `quayside mcp` end. Checks that the pipe really belongs to this user's Quayside.
    pub async fn connect() -> io::Result<NamedPipeClient> {
        connect_named(&address()?).await
    }

    pub async fn connect_named(name: &str) -> io::Result<NamedPipeClient> {
        let sid = user_sid()?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let client = loop {
            match ClientOptions::new().open(name) {
                Ok(client) => break client,
                // Every instance is busy for a moment while the app makes the next one.
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        };
        let mut pid = 0u32;
        // SAFETY: the handle belongs to `client`, which is alive.
        let ok = unsafe { GetNamedPipeServerProcessId(client.as_raw_handle() as HANDLE, &mut pid) } != 0;
        if !ok || sid_of_pid(pid)? != sid {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "The pipe doesn't belong to Quayside running as you."));
        }
        let level = current_integrity()?;
        if !trusted_level(level, integrity_of_pid(pid)?) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "The pipe belongs to a sandboxed program, not to Quayside."));
        }
        Ok(client)
    }
}

#[cfg(unix)]
pub use self::unix::*;

#[cfg(unix)]
mod unix {
    use std::{
        io,
        os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
    };

    use tokio::net::{UnixListener, UnixStream};

    pub type ServerStream = UnixStream;

    fn uid() -> u32 {
        // SAFETY: getuid has no preconditions and can't fail.
        unsafe { libc::getuid() }
    }

    /// A private folder for the socket: the user's runtime folder where there is one. A Flatpak
    /// gives each of its instances a runtime folder of its own, so there it's the one they share,
    /// where `quayside mcp` (another instance) finds it.
    fn dir() -> PathBuf {
        let base = crate::flatpak::shared_runtime_dir()
            .map(PathBuf::into_os_string)
            .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
            .or_else(|| std::env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join(format!("quayside-{}", uid()))
    }

    fn socket() -> PathBuf {
        dir().join(if cfg!(debug_assertions) { "mcp-debug.sock" } else { "mcp.sock" })
    }

    /// Another socket in the same private folder, such as the Docker API's.
    pub fn private_path(name: &str) -> PathBuf {
        dir().join(name)
    }

    pub fn address() -> io::Result<String> {
        Ok(socket().display().to_string())
    }

    /// Where the running app takes `quayside` commands from this user.
    pub fn control_address() -> io::Result<String> {
        Ok(private_path(if cfg!(debug_assertions) { "control-debug.sock" } else { "control.sock" }).display().to_string())
    }

    fn denied(message: String) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, message)
    }

    /// The socket's folder has to be this user's and closed to everyone else: in a shared folder
    /// such as `/tmp`, another account could have made it first to stand in for Quayside. The app
    /// creates it (or closes up one of its own); `quayside mcp` only checks.
    fn private_dir(dir: &Path, create: bool) -> io::Result<()> {
        if create {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() || meta.uid() != uid() {
            return Err(denied(format!("{} doesn't belong to you.", dir.display())));
        }
        if meta.mode() & 0o077 != 0 {
            if !create {
                return Err(denied(format!("{} is open to other users.", dir.display())));
            }
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// Whether the other end of a connection runs as this user.
    fn same_user(stream: &UnixStream) -> bool {
        stream.peer_cred().is_ok_and(|peer| peer.uid() == uid())
    }

    pub struct Listener {
        inner: UnixListener,
        path: PathBuf,
    }

    impl Listener {
        pub async fn bind() -> io::Result<Self> {
            Self::bind_named(&address()?).await
        }

        pub async fn bind_named(path: &str) -> io::Result<Self> {
            let path = PathBuf::from(path);
            private_dir(path.parent().ok_or_else(|| io::Error::other("The socket needs a folder."))?, true)?;
            if UnixStream::connect(&path).await.is_ok() {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "Another Quayside is already listening."));
            }
            let _ = std::fs::remove_file(&path);
            let inner = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self { inner, path })
        }

        /// The same as `bind_named`: a socket carries the end of a client's input by itself.
        pub async fn bind_messages(path: &str) -> io::Result<Self> {
            Self::bind_named(path).await
        }

        /// The next client, or `None` when one connected but was turned away.
        pub async fn accept(&mut self) -> io::Result<Option<UnixStream>> {
            loop {
                let (stream, _) = match self.inner.accept().await {
                    Ok(accepted) => accepted,
                    Err(_) => {
                        // Out of file descriptors fails every accept at once; pausing keeps that
                        // from spinning a core until some close.
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        return Ok(None);
                    }
                };
                // The folder and the socket's mode already keep other users out; this turns away
                // anything that's positively someone else, such as root's processes.
                match stream.peer_cred() {
                    Ok(peer) if peer.uid() == uid() => return Ok(Some(stream)),
                    Ok(_) => {
                        crate::telemetry::warn("Pipe · connect", self.path.display().to_string(), "Turned away a client running as a different user.");
                        return Ok(None);
                    }
                    // Gone already, like another Quayside checking whether this one listens: macOS
                    // can't read a closed peer's credentials, so there's nobody to turn away.
                    Err(_) => continue,
                }
            }
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// The `quayside mcp` end. Checks that the socket really belongs to this user's Quayside.
    pub async fn connect() -> io::Result<UnixStream> {
        connect_named(&address()?).await
    }

    pub async fn connect_named(path: &str) -> io::Result<UnixStream> {
        let path = Path::new(path);
        if let Some(dir) = path.parent() {
            private_dir(dir, false)?;
        }
        let stream = UnixStream::connect(path).await?;
        if !same_user(&stream) {
            return Err(denied("The socket doesn't belong to Quayside running as you.".into()));
        }
        Ok(stream)
    }
}

/// A channel of its own for one test, so tests never meet the app's.
#[cfg(test)]
pub fn test_address(tag: &str) -> String {
    #[cfg(windows)]
    {
        pipe_name(&format!("{}-{tag}-{}", current_user_sid().unwrap(), std::process::id()), true).replace("-debug-", "-test-")
    }
    #[cfg(unix)]
    {
        std::env::temp_dir().join(format!("quayside-test-{}", std::process::id())).join(format!("{tag}.sock")).display().to_string()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipes_are_per_user_and_per_build() {
        let sid = "S-1-5-21-1004336348-1177238915-682003330-512";
        assert_eq!(pipe_name(sid, false), r"\\.\pipe\quayside-mcp-S-1-5-21-1004336348-1177238915-682003330-512");
        assert_eq!(pipe_name(sid, true), r"\\.\pipe\quayside-mcp-debug-S-1-5-21-1004336348-1177238915-682003330-512");
        assert_eq!(control_pipe_name(sid, false), r"\\.\pipe\quayside-control-S-1-5-21-1004336348-1177238915-682003330-512");
        assert_eq!(control_pipe_name(sid, true), r"\\.\pipe\quayside-control-debug-S-1-5-21-1004336348-1177238915-682003330-512");
    }

    #[test]
    fn only_the_user_is_granted_access() {
        assert_eq!(pipe_sddl("S-1-5-21-1-2-3-1001"), "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)");
    }

    #[test]
    fn sids_are_checked_before_use() {
        assert!(valid_sid("S-1-5-21-1004336348-1177238915-682003330-512"));
        assert!(!valid_sid("S-1-5-21-1;(A;;GA;;;WD)"), "no SDDL injection");
        assert!(!valid_sid(r"S-1-5\..\x"));
        assert!(!valid_sid("S-"));
        assert!(!valid_sid("S-1--5"));
        assert!(!valid_sid("WD"));
    }

    #[test]
    fn a_pipe_server_below_medium_integrity_isnt_quayside() {
        let (low, medium, high) = (0x1000, 0x2000, 0x3000);
        assert!(trusted_level(medium, medium));
        assert!(trusted_level(high, medium), "an elevated terminal reaches Quayside running normally");
        assert!(!trusted_level(medium, low), "a sandboxed program can't stand in for Quayside");
        assert!(!trusted_level(high, low));
        assert!(trusted_level(low, low), "a low-integrity client can reach its own level");
    }

    #[cfg(windows)]
    #[test]
    fn the_current_user_has_a_sid() {
        assert!(valid_sid(&current_user_sid().unwrap()));
        assert!(address().unwrap().starts_with(r"\\.\pipe\quayside-mcp"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_second_server_cant_take_the_pipe_and_the_user_can_connect() {
        let name = format!(r"\\.\pipe\quayside-mcp-test-{}", std::process::id());
        let mut first = Listener::bind_named(&name).await.unwrap();
        assert!(Listener::bind_named(&name).await.is_err(), "a squatter must not create the same pipe");
        let (client, accepted) = tokio::join!(connect_named(&name), first.accept());
        assert!(client.is_ok(), "the user's own client connects: {:?}", client.err());
        assert!(accepted.unwrap().is_some(), "and the server accepts it");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_message_pipe_hears_the_end_of_a_clients_input_and_still_answers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let name = format!(r"\\.\pipe\quayside-docker-test-messages-{}", std::process::id());
        let mut listener = Listener::bind_messages(&name).await.unwrap();
        let (client, accepted) = tokio::join!(connect_named(&name), listener.accept());
        let (mut client, mut server) = (client.unwrap(), accepted.unwrap().unwrap());
        // More than one read holds, then the end: a zero-byte message, as go-winio's CloseWrite sends.
        let sent: Vec<u8> = (0..300 << 10).map(|i: usize| i as u8).collect();
        let write = async {
            client.write_all(&sent).await.unwrap();
            assert_eq!(client.write(&[]).await.unwrap(), 0);
        };
        let mut got = Vec::new();
        let read = server.read_to_end(&mut got);
        let ((), read) = tokio::join!(write, read);
        read.unwrap();
        assert!(got == sent, "every byte in order, then the end ({} of {} bytes)", got.len(), sent.len());
        server.write_all(b"answer").await.unwrap();
        let mut answer = [0u8; 6];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"answer", "the client reads on after ending its input");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_socket_is_private_and_serves_its_own_user() {
        use std::os::unix::fs::PermissionsExt;

        let path = std::env::temp_dir().join(format!("quayside-pipe-test-{}", std::process::id())).join("mcp.sock").display().to_string();
        let dir = std::path::Path::new(&path).parent().unwrap().to_path_buf();
        let mut listener = Listener::bind_named(&path).await.unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(std::path::Path::new(&path)), 0o600, "only the user can open the socket");
        assert_eq!(mode(&dir), 0o700, "in a folder only the user can enter");
        assert!(matches!(Listener::bind_named(&path).await, Err(e) if e.kind() == std::io::ErrorKind::AddrInUse), "a second server can't take it");
        let (client, accepted) = tokio::join!(connect_named(&path), listener.accept());
        assert!(client.is_ok(), "the user's own client connects: {:?}", client.err());
        assert!(accepted.unwrap().is_some(), "and the server accepts it");
        drop(listener);
        assert!(!std::path::Path::new(&path).exists(), "the socket goes with the server");

        // A folder others can enter isn't trusted by the client, and the server closes it up.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(connect_named(&path).await, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied));
        let listener = Listener::bind_named(&path).await.unwrap();
        assert_eq!(mode(&dir), 0o700);
        drop(listener);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
