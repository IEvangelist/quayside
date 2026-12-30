//! How the Docker API endpoint reaches the selected engine's own daemon.
//!
//! Every engine Quayside supports runs a Docker-compatible daemon somewhere: WSL Containers runs
//! `dockerd` inside its session VM, Docker Engine runs in a WSL distro or behind a context, and
//! Podman serves its compatible API on the machine's pipe. Quayside connects to it with the
//! engine's own `docker system dial-stdio` (a process whose stdin and stdout carry the
//! connection) or straight to Podman's pipe, so clients get the real API, BuildKit included.

use std::{
    io,
    path::PathBuf,
    pin::Pin,
    process::Stdio,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    process::{Child, ChildStdin, ChildStdout},
};

use crate::{
    engine::{
        Backend, QUERY_TIMEOUT,
        cli::{command, contain},
        error::{EngineError, EngineResult},
        model::EngineKind,
        strings,
    },
    locks::LockExt,
};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Stream = Box<dyn Io>;

/// Connections kept ready, so a client doesn't wait for a process to start and reach the daemon
/// (a quarter of a second to two seconds through WSL Containers' session).
const POOL_SIZE: usize = 2;
/// `dockerd` drops a connection that hasn't sent a request in five minutes; ready ones are
/// replaced before then.
const MAX_IDLE: Duration = Duration::from_secs(240);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// A process whose stdin and stdout carry the connection.
    Process { exe: PathBuf, args: Vec<String> },
    /// A named pipe (Windows) or Unix socket the engine serves itself.
    Socket(String),
}

impl Route {
    /// How the route reads in Settings and diagnostics.
    pub fn describe(&self) -> String {
        match self {
            Route::Process { exe, args } => {
                let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                format!("{name} {}", args.join(" "))
            }
            Route::Socket(path) => path.clone(),
        }
    }
}

/// The daemon behind an engine, and how to reach it.
pub async fn route_for(backend: &Backend) -> EngineResult<Route> {
    // A remote engine's own endpoint carries its connections over SSH (`engine::remote::forward`).
    if let Some(route) = crate::engine::remote::route_for(backend) {
        return route;
    }
    match backend.kind {
        EngineKind::Wslc => Ok(Route::Process { exe: backend.exe.clone(), args: strings(&["system", "session", "run", "docker", "system", "dial-stdio"]) }),
        // Through `wsl.exe -d <distro> --exec docker` when the CLI lives in a distro, or the
        // CLI's current context otherwise.
        EngineKind::Docker => Ok(Route::Process { exe: backend.exe.clone(), args: backend.argv(strings(&["system", "dial-stdio"])) }),
        EngineKind::Podman => {
            let out = backend.run(strings(&["info", "--format", "{{.Host.RemoteSocket.Path}}"]), QUERY_TIMEOUT).await?;
            podman_socket(&out).map(Route::Socket).ok_or_else(|| {
                EngineError::Unsupported("Podman isn't serving its Docker-compatible API. Start the machine, or on Linux run `systemctl --user enable --now podman.socket`.".into())
            })
        }
        // Quayside answers for Apple itself, on its own socket.
        EngineKind::Apple => Ok(Route::Socket(crate::engine::apple::socket_path().display().to_string())),
        // Docker's Windows engine serves its own pipe, which only this account and administrators
        // open, and each connection goes through only while the service's own process serves it.
        EngineKind::WindowsContainers => Ok(Route::Socket(crate::engine::windows::PIPE.to_string())),
    }
}

/// Podman's API address from `podman info`: `npipe:////./pipe/podman-machine-default` on
/// Windows, `unix:///run/user/1000/podman/podman.sock` or a bare path elsewhere.
pub fn podman_socket(info: &str) -> Option<String> {
    super::address::read(info)?.path()
}

/// A connection carried by a child process's stdin and stdout.
pub struct ProcessIo {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    started: Instant,
}

impl ProcessIo {
    fn spawn(exe: &std::path::Path, args: &[String]) -> io::Result<Self> {
        Self::from_command(command(exe, args))
    }

    /// A connection over a prepared command's stdin and stdout, such as `docker exec -i … socat
    /// STDIO UNIX-CONNECT:…` into a container's socket.
    pub fn from_command(mut cmd: tokio::process::Command) -> io::Result<Self> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        contain(&child);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err(io::Error::other("The engine's connection process has no pipes."));
        };
        Ok(Self { child: Some(child), stdin: Some(stdin), stdout, started: Instant::now() })
    }

    fn usable(&mut self) -> bool {
        self.started.elapsed() < MAX_IDLE && self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}

/// Ends the connection the way a client would: closing stdin lets `dial-stdio` close its end and
/// exit. Killing it outright can leave its half inside WSL Containers' VM running. The wait for it
/// to exit runs on the async runtime when there is one, so busy clients don't start a thread per
/// connection.
impl Drop for ProcessIo {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let Some(mut child) = self.child.take() else { return };
        const GRACE: Duration = Duration::from_secs(3);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
            });
            return;
        }
        std::thread::spawn(move || {
            let deadline = Instant::now() + GRACE;
            while Instant::now() < deadline {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.start_kill();
        });
    }
}

impl AsyncRead for ProcessIo {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProcessIo {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.stdin.as_mut() {
            Some(stdin) => Pin::new(stdin).poll_write(cx, buf),
            None => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.stdin.as_mut() {
            Some(stdin) => Pin::new(stdin).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    /// Ends input by closing the child's stdin. Tokio's `ChildStdin::poll_shutdown` doesn't close
    /// the pipe on Windows, so a client's end of input (`echo hi | docker exec -i c cat`) would never
    /// reach the container; dropping the handle does.
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(stdin) = self.stdin.as_mut() {
            std::task::ready!(Pin::new(stdin).poll_flush(cx))?;
        }
        self.stdin = None;
        Poll::Ready(Ok(()))
    }
}

/// A named pipe's client end, waiting up to 5 seconds while the pipe is busy. A connection to Quayside's
/// Windows engine's pipe, whose name every account on the PC shares, goes through only while the
/// engine's own service serves it (`engine::windows::verify`); otherwise it's refused and nothing is sent.
#[cfg(windows)]
pub async fn open_pipe(path: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = Instant::now() + Duration::from_secs(5);
    let pipe = loop {
        match ClientOptions::new().open(path) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(e) => return Err(e),
        }
    };
    if crate::engine::windows::is_engine_pipe(path) {
        crate::engine::windows::verify(&pipe).map_err(|why| io::Error::new(io::ErrorKind::PermissionDenied, why))?;
    }
    Ok(pipe)
}

#[cfg(windows)]
async fn open_socket(path: &str) -> io::Result<Stream> {
    Ok(Box::new(open_pipe(path).await?))
}

#[cfg(unix)]
async fn open_socket(path: &str) -> io::Result<Stream> {
    Ok(Box::new(tokio::net::UnixStream::connect(path).await?))
}

/// One connection on `route` that its caller keeps, rather than one from a pool: each of the
/// flight recorder's streams (`sandbox::recorder::api`). On a process route it's a process of its
/// own for as long as it's kept.
pub async fn connect(route: &Route) -> io::Result<Stream> {
    match route {
        Route::Socket(path) => open_socket(path).await,
        Route::Process { exe, args } => Ok(Box::new(ProcessIo::spawn(exe, args)?)),
    }
}

/// Connections to one engine's daemon, a few kept ready when each costs a process. None are made
/// ready until a client first connects: most sessions never have one.
pub struct Pool {
    route: Route,
    idle: Mutex<Vec<ProcessIo>>,
    /// Set once the engine is no longer the target: a client still holding the old target gets an
    /// error and reconnects, instead of starting the old engine's processes again.
    closed: AtomicBool,
    /// Set while the engine rests: no connections wait ready, since each one's process would hold
    /// a WSL distro or session up. Clients still connect once it wakes.
    resting: AtomicBool,
    /// Set by the first client's connection; from then on connections wait ready for the next.
    warm: AtomicBool,
    /// A refill is starting processes, so another one at the same moment doesn't start more.
    refilling: AtomicBool,
    /// Itself, for a refill that runs after `take` has answered.
    me: Weak<Pool>,
}

impl Pool {
    pub fn new(route: Route) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            route,
            idle: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            resting: AtomicBool::new(false),
            warm: AtomicBool::new(false),
            refilling: AtomicBool::new(false),
            me: me.clone(),
        })
    }

    /// A connection to the daemon: a ready one when there is one, else a new one. The first one
    /// warms the pool, so the next client finds one ready.
    pub async fn take(&self) -> io::Result<Stream> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Quayside switched engines. Connect again to reach the engine now in use."));
        }
        match &self.route {
            Route::Socket(path) => open_socket(path).await,
            Route::Process { exe, args } => {
                let ready = {
                    let mut idle = self.idle.lock_safe();
                    let mut found = None;
                    while let Some(mut io) = idle.pop() {
                        if io.usable() {
                            found = Some(io);
                            break;
                        }
                    }
                    found
                };
                let io = match ready {
                    Some(io) => io,
                    None => ProcessIo::spawn(exe, args)?,
                };
                self.warm.store(true, Ordering::Release);
                self.refill_soon();
                Ok(Box::new(io))
            }
        }
    }

    /// `refill` after the caller has its answer.
    fn refill_soon(&self) {
        match self.me.upgrade() {
            Some(pool) if tokio::runtime::Handle::try_current().is_ok() => drop(tokio::task::spawn_blocking(move || pool.refill())),
            _ => self.refill(),
        }
    }

    /// Tops the ready connections back up, replacing ones that are about to be dropped. Their
    /// processes start outside the lock, so a client taking one never waits for them.
    pub fn refill(&self) {
        let Route::Process { exe, args } = &self.route else { return };
        if self.refilling.swap(true, Ordering::AcqRel) {
            return;
        }
        let wanted = {
            let mut idle = self.idle.lock_safe();
            if self.closed.load(Ordering::Acquire) || self.resting.load(Ordering::Acquire) {
                0
            } else {
                idle.retain_mut(ProcessIo::usable);
                POOL_SIZE.saturating_sub(idle.len())
            }
        };
        let mut started = Vec::with_capacity(wanted);
        for _ in 0..wanted {
            match ProcessIo::spawn(exe, args) {
                Ok(io) => started.push(io),
                Err(e) => {
                    crate::telemetry::warn("Docker API · connect", self.route.describe(), &e.to_string());
                    break;
                }
            }
        }
        {
            let mut idle = self.idle.lock_safe();
            // Drained or resting meanwhile: these end as they're dropped, below.
            if !self.closed.load(Ordering::Acquire) && !self.resting.load(Ordering::Acquire) {
                idle.append(&mut started);
            }
        }
        drop(started);
        self.refilling.store(false, Ordering::Release);
    }

    /// Ends the ready connections (their processes exit when dropped) and refuses new ones.
    pub fn drain(&self) {
        let mut idle = self.idle.lock_safe();
        self.closed.store(true, Ordering::Release);
        idle.clear();
    }

    /// While the engine rests, ends the ready connections and keeps none ready; once it's awake,
    /// readies them again if a client has connected.
    pub fn rest(&self, resting: bool) {
        self.resting.store(resting, Ordering::Release);
        if resting {
            self.idle.lock_safe().clear();
        } else if self.warm.load(Ordering::Acquire) {
            self.refill_soon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podman_addresses_read_as_pipe_or_socket() {
        assert_eq!(podman_socket("npipe:////./pipe/podman-machine-default\n").as_deref(), Some(r"\\.\pipe\podman-machine-default"));
        assert_eq!(podman_socket("unix:///run/user/1000/podman/podman.sock").as_deref(), Some("/run/user/1000/podman/podman.sock"));
        assert_eq!(podman_socket("/run/podman/podman.sock").as_deref(), Some("/run/podman/podman.sock"));
        assert_eq!(podman_socket("<no value>"), None);
        assert_eq!(podman_socket(""), None);
        // The same pipe written as .NET's Docker client writes it.
        assert_eq!(podman_socket("npipe://./pipe/podman-machine-default").as_deref(), Some(r"\\.\pipe\podman-machine-default"));
        assert_eq!(podman_socket("npipe://build-box/pipe/podman-machine-default"), None, "a pipe on another computer");
    }

    #[tokio::test]
    async fn shutting_down_ends_the_processs_input() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // sort prints only once its input ends, so it answers only if shutdown closes stdin.
        let sort = if cfg!(windows) { PathBuf::from(r"C:\Windows\System32\sort.exe") } else { PathBuf::from("sort") };
        let mut io = ProcessIo::spawn(&sort, &[]).unwrap();
        io.write_all(b"bravo\r\nalpha\r\n").await.unwrap();
        io.shutdown().await.unwrap();
        let mut out = String::new();
        tokio::time::timeout(Duration::from_secs(10), io.read_to_string(&mut out)).await.expect("the process never saw the end of its input").unwrap();
        assert_eq!(out.lines().collect::<Vec<_>>(), ["alpha", "bravo"]);
    }

    #[tokio::test]
    async fn a_drained_pool_refuses_new_connections() {
        let pool = Pool::new(Route::Process { exe: "quayside-no-such-program".into(), args: Vec::new() });
        pool.drain();
        let Err(e) = pool.take().await else { panic!("a drained pool connected") };
        assert_eq!(e.kind(), io::ErrorKind::ConnectionAborted, "refused before trying to start anything: {e}");
        pool.refill();
        assert!(pool.idle.lock_safe().is_empty());
    }

    #[tokio::test]
    async fn connections_wait_ready_only_once_a_client_has_connected_and_never_while_the_engine_rests() {
        // Each ready connection is a process that would hold a WSL distro or session up.
        let sort = if cfg!(windows) { PathBuf::from(r"C:\Windows\System32\sort.exe") } else { PathBuf::from("sort") };
        let pool = Pool::new(Route::Process { exe: sort, args: Vec::new() });
        pool.rest(false);
        assert!(pool.idle.lock_safe().is_empty(), "selecting or waking an engine no client has used starts nothing");
        let first = pool.take().await.unwrap();
        ready(&pool).await;
        pool.rest(true);
        assert!(pool.idle.lock_safe().is_empty());
        pool.refill();
        assert!(pool.idle.lock_safe().is_empty(), "nothing is readied while it rests");
        pool.rest(false);
        ready(&pool).await;
        drop(first);
        pool.drain();
    }

    /// Waits for a refill running in the background to have `POOL_SIZE` connections ready.
    async fn ready(pool: &Pool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while pool.idle.lock_safe().len() < POOL_SIZE {
            assert!(Instant::now() < deadline, "the pool never readied {POOL_SIZE} connections");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(pool.idle.lock_safe().len(), POOL_SIZE);
    }

    #[tokio::test]
    async fn routes_follow_the_engine() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert_eq!(
            route_for(&wslc).await.unwrap(),
            Route::Process { exe: "wslc.exe".into(), args: strings(&["system", "session", "run", "docker", "system", "dial-stdio"]) }
        );
        let docker = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        assert_eq!(route_for(&docker).await.unwrap(), Route::Process { exe: "wsl.exe".into(), args: strings(&["-d", "Ubuntu", "--exec", "docker", "system", "dial-stdio"]) });
        let windows = Backend { kind: EngineKind::WindowsContainers, exe: "docker.exe".into(), prefix: crate::engine::windows::docker_prefix() };
        assert_eq!(route_for(&windows).await.unwrap(), Route::Socket(r"\\.\pipe\quayside_windows_engine".into()), "never Docker Desktop's docker_engine");
    }
}
