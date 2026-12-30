//! One microVM on Windows Hypervisor Platform, through NVX's library: OpenVMM boots NVX's kernel
//! and a copy of its Alpine initramfs with only what a sandbox's boot runs (`release`), whose init
//! (nvx-init) layers the read-only Ubuntu image over the sandbox's own ext4 disk and serves NVX's
//! guest agent on the VM's control console, a named pipe that the library reads and writes with
//! overlapped I/O.
//!
//! The guest agent runs one workload at a time, so each VM runs Quayside's multiplexer (`mux`) as
//! that workload and every command as a stream beside it. A first workload copies the multiplexer
//! into the VM's memory from its standard input (`install`). One thread per VM owns the agent: it
//! sends what Quayside queues and hands each stream its output, polling the console every 4 ms
//! while anything is happening and every 40 ms when nothing has for a second.

use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use nvx::host::{
    agent::{Agent, AgentErrorKind, Environment, ExecEvent, Workload, boot_command_line, compatibility},
    config::{Boot, ConsoleAttachment, LayeredRoot, NetworkConfig, RootConfig, UpperConfig, VmConfig},
    filesystem::{Bind, ExportChild, ExportPlan, Owner},
    network::{NetworkPolicy, NetworkProxy, ProxyScheme},
    runtime::{ArtifactIdentity, Hypervisor, LaunchOptions, Runtime, RuntimeIdentity},
    vm::{self as nvxvm, Launched, VmDir},
};
use nvx::protocol::root::{Journal, OverlayMode, RootImage};
use nvx::protocol::view::{MachineIdMode, View};
use nvx::uuid::Uuid;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, TerminateProcess},
    },
};

use super::{
    mux,
    release::{self, Role},
};
use crate::engine::error::{EngineError, EngineResult};

/// The account workloads run as in the guest, which nvx-init makes at boot: `nvx`, with `/tmp`
/// as its home.
pub const UID: u32 = 1000;
pub const HOME: &str = "/tmp";
/// Where the guest reaches the egress proxy: its gateway.
pub const GATEWAY: &str = "10.0.0.1";
const BOOT_TIMEOUT: Duration = Duration::from_secs(90);
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_GRACE: Duration = Duration::from_secs(5);
/// How often the driver polls the console while busy, and once a second has passed quietly.
const BUSY_POLL: Duration = Duration::from_millis(4);
const IDLE_POLL: Duration = Duration::from_millis(40);
const QUIET: Duration = Duration::from_secs(1);

/// A host folder the guest sees at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    /// A plain drive path, without `\\?\`.
    pub host: PathBuf,
    pub target: String,
    pub writable: bool,
    /// One file, shared alone.
    pub file: bool,
}

/// Everything one boot needs.
#[derive(Clone, Debug)]
pub struct Plan {
    pub data_dir: PathBuf,
    /// The VM's own folder for OpenVMM's log and outcome report, made fresh each boot.
    pub vm_dir: PathBuf,
    /// The ext4 disk the root's writes go to; without one, they go to memory.
    pub disk: Option<PathBuf>,
    pub processors: u32,
    pub memory_mib: u64,
    pub hostname: String,
    /// The egress proxy's port on 127.0.0.1, for a VM with a network.
    pub proxy_port: Option<u16>,
    pub shares: Vec<Shared>,
}

/// What a stream says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Out(Vec<u8>),
    Err(Vec<u8>),
    /// The multiplexer wrote this many bytes of input to the program.
    Written(u32),
    Exit(i32),
    /// It couldn't start, or the VM went away.
    Failed(String),
}

enum Cmd {
    Spawn { id: u32, frame: Vec<u8>, events: UnboundedSender<StreamEvent> },
    Frame(Vec<u8>),
    Forget(u32),
    Stop(mpsc::Sender<()>),
}

/// A running VM's driver: how Quayside starts streams in it and stops it.
#[derive(Clone)]
pub struct Driver {
    tx: mpsc::Sender<Cmd>,
    next: Arc<AtomicU32>,
    alive: Arc<AtomicBool>,
    pub pid: u32,
}

impl Driver {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Starts a command; its output, input acknowledgements and exit arrive on the receiver.
    pub fn spawn(&self, spawn: &mux::Spawn) -> EngineResult<(u32, UnboundedReceiver<StreamEvent>)> {
        self.open(|id| Ok(mux::encode(b'S', id, &spawn.payload()?)))
    }

    /// Opens a connection to `port` inside the VM, as a stream: what it's sent goes to the port's
    /// program, what that sends comes back as output, and it exits when that program closes it.
    pub fn connect(&self, port: u16) -> EngineResult<(u32, UnboundedReceiver<StreamEvent>)> {
        self.open(|id| Ok(mux::encode(b'T', id, &port.to_be_bytes())))
    }

    fn open(&self, frame: impl FnOnce(u32) -> EngineResult<Vec<u8>>) -> EngineResult<(u32, UnboundedReceiver<StreamEvent>)> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let frame = frame(id)?;
        let (events, rx) = unbounded_channel();
        self.tx.send(Cmd::Spawn { id, frame, events }).map_err(|_| gone())?;
        Ok((id, rx))
    }

    pub fn send(&self, frame: Vec<u8>) -> EngineResult<()> {
        self.tx.send(Cmd::Frame(frame)).map_err(|_| gone())
    }

    /// Stops sending a stream's events, as its reader has gone.
    pub fn forget(&self, id: u32) {
        let _ = self.tx.send(Cmd::Frame(mux::signal(id, true)));
        let _ = self.tx.send(Cmd::Forget(id));
    }

    /// Stops the VM: its commands end, then the guest agent shuts it down, and OpenVMM is ended
    /// if it hasn't exited after a grace period. Returns once it has.
    pub fn stop(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Cmd::Stop(tx)).is_ok() {
            let _ = rx.recv_timeout(STOP_GRACE * 4);
        }
    }
}

fn gone() -> EngineError {
    EngineError::InvalidInput("The sandbox stopped.".into())
}

fn nvx_error(what: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: format!("The microVM {what}."), detail: Some(e.to_string()) }
}

/// The runtime NVX's library launches, from the installed release: its OpenVMM and kernel, and the
/// initramfs Quayside makes from NVX's for sandboxes.
fn runtime(data_dir: &Path) -> EngineResult<Runtime> {
    let id = |pin: &release::Pinned| ArtifactIdentity::sha256(pin.sha256).map_err(|e| nvx_error("runtime isn't one Quayside can name", e));
    Ok(Runtime {
        openvmm: release::path_of(data_dir, Role::Vmm),
        kernel: release::path_of(data_dir, Role::Kernel),
        initramfs: release::sandbox_initramfs_path(data_dir),
        identity: RuntimeIdentity::new(
            id(release::file(Role::Vmm))?,
            id(release::file(Role::Kernel))?,
            id(&release::SANDBOX_INITRAMFS)?,
            compatibility().map_err(|e| nvx_error("runtime isn't compatible", e))?,
        ),
        hypervisor: Hypervisor::Whp,
        cpu_profile: None,
        windows_breakaway: false,
        options: LaunchOptions::default(),
    })
}

/// The export of a VM's shares: one child per folder or file, each bound at its target.
pub fn export(shares: &[Shared]) -> Option<ExportPlan> {
    if shares.is_empty() {
        return None;
    }
    Some(ExportPlan {
        children: shares
            .iter()
            .map(|s| ExportChild { root: s.host.clone(), file: s.file, writable: s.writable, denied: Vec::new(), allowed: Vec::new(), write: Vec::new() })
            .collect(),
        binds: shares.iter().enumerate().map(|(i, s)| Bind { child: i, source: String::new(), target: s.target.clone(), read_only: !s.writable }).collect(),
        owner: Owner::Vmm,
    })
}

/// The VM's configuration for a plan.
pub fn config(data_dir: &Path, plan: &Plan) -> EngineResult<VmConfig> {
    let uuid = Uuid::parse(release::DISTRO_UUID).ok_or_else(|| nvx_error("image has no filesystem UUID", release::DISTRO_UUID))?;
    let upper = match &plan.disk {
        Some(path) => UpperConfig::Scratch { path: path.clone(), journal: Journal::Allowed },
        None => UpperConfig::Ram { max_memory_percent: UpperConfig::DEFAULT_MAX_MEMORY_PERCENT },
    };
    let config = VmConfig {
        processors: plan.processors,
        memory_mib: plan.memory_mib,
        root: RootConfig::Layered(LayeredRoot {
            image: release::path_of(data_dir, Role::Distro),
            format: RootImage::erofs(Some(uuid)),
            gpt_first_partition_bound: None,
            upper,
            overlay: OverlayMode::TrustedLowers,
        }),
        view: View { hostname: plan.hostname.as_bytes().to_vec(), machine_id: MachineIdMode::Generated },
        network: plan
            .proxy_port
            .map(|port| NetworkConfig { guest_network: None, policy: NetworkPolicy::proxy_only(NetworkProxy::new(port).with_scheme(ProxyScheme::Http)) }),
        filesystem: export(&plan.shares),
        console: ConsoleAttachment::Disconnected,
        // Each byte the kernel writes to its console costs an exit to OpenVMM; errors still print.
        boot: Some(Boot { command_line: boot_line()?, memory_capacity_mib: None, capture: None }),
    };
    config.check().map_err(|e| EngineError::InvalidInput(format!("The microVM can't start with these settings: {e}")))?;
    Ok(config)
}

/// The guest's own part of the kernel command line: the workload's account, a quiet console, and a
/// bounce buffer of 256 KB rather than 64 MB. A VM of more than 3 GB has RAM past the 4 GB
/// address, as OpenVMM puts what's above 3 GB past its MMIO hole, so Linux makes that buffer and
/// zeroes it at boot, though the VM's virtio devices take 64-bit addresses and never bounce
/// (docs/performance.md, "microVM sandboxes").
fn boot_line() -> EngineResult<String> {
    let line = boot_command_line(UID, UID, true).map_err(|e| nvx_error("account isn't valid", e))?;
    Ok(format!("{line} quiet swiotlb=128"))
}

// ───────────── The job that ends every VM with Quayside ─────────────

/// A job that ends one VM's process once Quayside closes its handle, which Windows does when
/// Quayside ends, however it ends. NVX starts OpenVMM detached, in a job named after its log
/// that doesn't end it, so each VM joins one of these as well. Each VM gets its own: a process
/// already in a job joins another only while that one is empty, which then nests in its job.
struct Job(HANDLE);
// SAFETY: a job handle can be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is this job's own and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Puts a VM's process in a job of its own that ends it with Quayside, or None when Windows
/// refuses.
fn own(pid: u32) -> Option<Job> {
    let process = open(pid, PROCESS_SET_QUOTA | PROCESS_TERMINATE)?;
    // SAFETY: plain Win32 calls on valid handles; the structure is the size the call is told it
    // is, and the process handle is closed after.
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let job = (!handle.is_null()).then_some(Job(handle));
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        let owned = job.filter(|job| {
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0
                && AssignProcessToJobObject(job.0, process) != 0
        });
        CloseHandle(process);
        owned
    }
}

fn open(pid: u32, access: u32) -> Option<HANDLE> {
    // SAFETY: OpenProcess has no memory-safety preconditions.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    (!handle.is_null()).then_some(handle)
}

/// Ends a VM's process at once, as a cancelled start does.
pub fn kill(pid: u32) {
    if let Some(process) = open(pid, PROCESS_TERMINATE) {
        // SAFETY: the handle is valid and closed after.
        unsafe {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}

/// CPU time the VM's process has used, and its working set and private working set in bytes.
pub fn usage(pid: u32) -> Option<(Duration, u64, u64)> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    // SAFETY: each pointer is to memory the call fills, of the size it's told.
    let ok = unsafe {
        let [created, exited, kernel, user] = &mut times;
        let timed = GetProcessTimes(process, created, exited, kernel, user) != 0;
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let measured = GetProcessMemoryInfo(process, (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), counters.cb) != 0;
        CloseHandle(process);
        timed && measured
    };
    let ticks = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    ok.then(|| (Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100), counters.WorkingSetSize as u64, counters.PrivateWorkingSetSize as u64))
}

// ───────────── Booting ─────────────

/// Ends the VM's process if the start is cancelled or takes too long, while the boot waits on it.
struct Watchdog {
    done: Arc<AtomicBool>,
}

impl Watchdog {
    fn new(pid: u32, cancel: CancellationToken, limit: Duration) -> Watchdog {
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            while !flag.load(Ordering::SeqCst) {
                if cancel.is_cancelled() || started.elapsed() > limit {
                    kill(pid);
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Watchdog { done }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

/// A VM that has booted and whose guest agent answered.
struct Up {
    launched: Launched,
    agent: Agent,
    boot: Duration,
    /// Ends the VM if Quayside does, and if a start fails partway.
    _job: Option<Job>,
}

fn up(plan: &Plan, cancel: &CancellationToken) -> EngineResult<Up> {
    let runtime = runtime(&plan.data_dir)?;
    let config = config(&plan.data_dir, plan)?;
    let _ = fs::remove_dir_all(&plan.vm_dir);
    nvxvm::create_private_dir(&plan.vm_dir).map_err(|e| nvx_error("folder couldn't be made", e))?;
    let dir = VmDir::open(&plan.vm_dir).map_err(|e| nvx_error("folder couldn't be opened", e))?;
    let started = Instant::now();
    let prepared = nvxvm::create(&runtime, &config, None, &dir).map_err(|e| nvx_error("couldn't be prepared", e))?;
    let launched = nvxvm::spawn(prepared).map_err(|e| nvx_error("didn't start", e))?;
    let pid = launched.process.reference().pid;
    let job = own(pid);
    if job.is_none() {
        crate::telemetry::warn(
            "start a microVM",
            &plan.hostname,
            "Windows didn't put its process in a job that ends it with Quayside, so it could outlive a crash.",
        );
    }
    let watchdog = Watchdog::new(pid, cancel.clone(), BOOT_TIMEOUT);
    let failed = |what: &str, e: &dyn std::fmt::Display| {
        if cancel.is_cancelled() {
            return EngineError::Cancelled;
        }
        let log = fs::read_to_string(plan.vm_dir.join("openvmm.log"))
            .ok()
            .map(|t| t.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
        EngineError::Command {
            message: format!("The microVM {what}."),
            detail: Some(match log {
                Some(log) if !log.is_empty() => format!("{e}\n{log}"),
                _ => e.to_string(),
            }),
        }
    };
    let connection = launched.connect(Instant::now() + BOOT_TIMEOUT).map_err(|e| failed("didn't boot", &e))?;
    let mut agent = Agent::new(connection);
    agent.ping(Instant::now() + STEP_TIMEOUT).map_err(|e| failed("guest agent didn't answer", &e))?;
    let table = config.mapping_table();
    if !table.is_empty() {
        agent.map_host_paths(&table, Instant::now() + STEP_TIMEOUT).map_err(|e| failed("couldn't share its folders", &e))?;
    }
    drop(watchdog);
    Ok(Up { launched, agent, boot: started.elapsed(), _job: job })
}

fn shut_down(launched: &Launched, agent: &mut Agent) {
    let grace = Instant::now() + STOP_GRACE;
    let _ = nvxvm::stop(&launched.process, &launched.outputs, |deadline| agent.stop(deadline).is_ok(), grace, grace + STOP_GRACE);
}

/// What a start reports once the VM is ready for commands.
pub struct Started {
    pub driver: Driver,
    pub boot: Duration,
}

/// Boots a VM and starts its multiplexer with `env`, then leaves a thread driving it. `on_end` runs
/// once the VM has gone, however it went, with why when it wasn't asked to.
pub fn start(plan: Plan, env: Vec<(String, String)>, cancel: CancellationToken, on_end: Box<dyn FnOnce(Option<String>) + Send>) -> EngineResult<Started> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<EngineResult<Started>>(1);
    let (tx, rx) = mpsc::channel::<Cmd>();
    std::thread::Builder::new()
        .name("quayside-microvm".into())
        .spawn(move || {
            let program = match mux::program() {
                Ok(program) => program,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    on_end(None);
                    return;
                }
            };
            let mut up = match up(&plan, &cancel) {
                Ok(up) => up,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    on_end(None);
                    return;
                }
            };
            let pid = up.launched.process.reference().pid;
            let alive = Arc::new(AtomicBool::new(true));
            let driver = Driver { tx, next: Arc::new(AtomicU32::new(1)), alive: alive.clone(), pid };
            let (reason, stopped) = drive(&mut up, &program, &env, &cancel, rx, Some((ready_tx, driver)));
            shut_down(&up.launched, &mut up.agent);
            alive.store(false, Ordering::SeqCst);
            on_end(reason);
            if let Some(stopped) = stopped {
                let _ = stopped.send(());
            }
        })
        .map_err(|e| EngineError::Io(format!("Couldn't start the microVM's thread: {e}")))?;
    ready_rx.recv().unwrap_or_else(|_| Err(EngineError::Io("The microVM's thread ended before it started.".into())))
}

/// Copies the multiplexer into the VM: one workload that writes what it reads to the multiplexer's
/// place in /dev/shm (`mux::install_argv`), sent as fast as the guest agent takes it.
fn install(up: &mut Up, program: &[u8], cancel: &CancellationToken) -> EngineResult<()> {
    let failed = |e: &dyn std::fmt::Display| nvx_error("couldn't copy in Quayside's command runner", e);
    let deadline = Instant::now() + STEP_TIMEOUT;
    let mut workload = Workload::new(mux::install_argv());
    workload.cwd = Some(HOME.into());
    let mut exec = up.agent.exec(&workload, deadline).map_err(|e| failed(&e))?;
    let (mut sent, mut closed, mut said) = (0, false, Vec::new());
    loop {
        if cancel.is_cancelled() {
            let _ = exec.cancel(Instant::now() + STEP_TIMEOUT);
            return Err(EngineError::Cancelled);
        }
        if sent < program.len() {
            let n = exec.send_stdin(&program[sent..], deadline).map_err(|e| failed(&e))?;
            sent += n;
            // Until 64 KiB wait unacknowledged, it takes more at once.
            if n > 0 {
                continue;
            }
        } else if !closed {
            exec.close_stdin(deadline).map_err(|e| failed(&e))?;
            closed = true;
        }
        match exec.next_event(Some(deadline)) {
            Ok(ExecEvent::Exit { status: 0, .. }) => return Ok(()),
            Ok(ExecEvent::Exit { status, .. }) => return Err(failed(&format!("It exited with {status}: {}", String::from_utf8_lossy(&said).trim()))),
            Ok(ExecEvent::Rejected { category, .. }) => return Err(failed(&category)),
            Ok(ExecEvent::Stdout(data) | ExecEvent::Stderr(data)) => said.extend(data),
            Ok(_) => {}
            Err(e) => return Err(failed(&e)),
        }
    }
}

/// Runs the multiplexer and its streams until a stop, the VM going away, or `cancel` before it's
/// ready. Returns why it ended, when it wasn't asked to, and who asked.
fn drive(
    up: &mut Up,
    program: &[u8],
    env: &[(String, String)],
    cancel: &CancellationToken,
    rx: mpsc::Receiver<Cmd>,
    mut ready: Option<(mpsc::SyncSender<EngineResult<Started>>, Driver)>,
) -> (Option<String>, Option<mpsc::Sender<()>>) {
    let fail = |ready: &mut Option<(mpsc::SyncSender<EngineResult<Started>>, Driver)>, e: EngineError| {
        if let Some((tx, _)) = ready.take() {
            let _ = tx.send(Err(e));
        }
    };
    if let Err(e) = install(up, program, cancel) {
        fail(&mut ready, e);
        return (None, None);
    }
    let mut workload = Workload::new(mux::argv());
    workload.cwd = Some(HOME.into());
    workload.environment = Environment::Layered(env.to_vec());
    let mut exec = match up.agent.exec(&workload, Instant::now() + STEP_TIMEOUT) {
        Ok(exec) => exec,
        Err(e) => {
            fail(&mut ready, nvx_error("couldn't run Quayside's command runner", e));
            return (None, None);
        }
    };
    let mut reader = mux::Reader::default();
    let mut streams: HashMap<u32, UnboundedSender<StreamEvent>> = HashMap::new();
    let mut out: VecDeque<u8> = VecDeque::new();
    let mut busy = Instant::now();
    let hello_by = Instant::now() + STEP_TIMEOUT;
    let mut reason: Option<String> = None;
    let mut stopped: Option<mpsc::Sender<()>> = None;
    'run: loop {
        if ready.is_some() && (cancel.is_cancelled() || Instant::now() > hello_by) {
            fail(
                &mut ready,
                if cancel.is_cancelled() { EngineError::Cancelled } else { nvx_error("command runner didn't start", "no greeting in 30 seconds") },
            );
            break;
        }
        loop {
            match rx.try_recv() {
                Ok(Cmd::Spawn { id, frame, events }) => {
                    streams.insert(id, events);
                    out.extend(frame);
                }
                Ok(Cmd::Frame(frame)) => out.extend(frame),
                Ok(Cmd::Forget(id)) => {
                    streams.remove(&id);
                }
                Ok(Cmd::Stop(tx)) => {
                    stopped = Some(tx);
                    break 'run;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) if ready.is_none() => break 'run,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
            busy = Instant::now();
        }
        let mut blocked = false;
        while !out.is_empty() {
            let front = out.as_slices().0;
            let take = front.len().min(mux::MAX_PAYLOAD);
            match exec.send_stdin(&front[..take], Instant::now() + STEP_TIMEOUT) {
                Ok(0) => {
                    blocked = true;
                    break;
                }
                Ok(n) => {
                    out.drain(..n);
                }
                Err(e) => {
                    reason = Some(format!("Quayside lost the sandbox's command runner: {e}"));
                    break 'run;
                }
            }
        }
        let wait = if blocked {
            Duration::from_millis(1)
        } else if busy.elapsed() > QUIET {
            IDLE_POLL
        } else {
            BUSY_POLL
        };
        match exec.next_event(Some(Instant::now() + wait)) {
            Ok(ExecEvent::Stdout(data)) => {
                busy = Instant::now();
                let frames = match reader.push(&data) {
                    Ok(frames) => frames,
                    Err(e) => {
                        reason = Some(e.to_string());
                        break;
                    }
                };
                for frame in frames {
                    let event = match frame.kind {
                        b'H' if frame.payload != mux::HELLO => {
                            fail(&mut ready, nvx_error("command runner isn't the one Quayside expects", String::from_utf8_lossy(&frame.payload)));
                            break 'run;
                        }
                        b'H' => {
                            if let Some((tx, driver)) = ready.take() {
                                let _ = tx.send(Ok(Started { driver, boot: up.boot }));
                            }
                            continue;
                        }
                        b'O' => StreamEvent::Out(frame.payload),
                        b'E' => StreamEvent::Err(frame.payload),
                        b'A' => StreamEvent::Written(mux::status(&frame.payload) as u32),
                        b'X' => StreamEvent::Exit(mux::status(&frame.payload)),
                        b'F' => StreamEvent::Failed(String::from_utf8_lossy(&frame.payload).into_owned()),
                        _ => continue,
                    };
                    let ends = matches!(event, StreamEvent::Exit(_) | StreamEvent::Failed(_));
                    let delivered = streams.get(&frame.id).is_some_and(|s| s.send(event).is_ok());
                    if ends || !delivered {
                        if !delivered && !ends && streams.remove(&frame.id).is_some() {
                            out.extend(mux::signal(frame.id, true));
                        }
                        streams.remove(&frame.id);
                    }
                }
            }
            Ok(ExecEvent::Stderr(data)) => {
                crate::telemetry::warn("run a microVM sandbox's commands", "mux", String::from_utf8_lossy(&data).trim());
            }
            Ok(ExecEvent::Exit { status, .. }) => {
                reason = Some(format!("The sandbox's command runner ended with status {status}."));
                break;
            }
            Ok(ExecEvent::Rejected { category, .. }) => {
                fail(&mut ready, nvx_error("refused Quayside's command runner", &category));
                reason = Some(category);
                break;
            }
            Ok(_) => {}
            Err(e) if e.kind() == AgentErrorKind::TimedOut => {}
            Err(e) => {
                fail(&mut ready, nvx_error("stopped answering", &e));
                reason = Some(format!("The microVM stopped answering: {e}"));
                break;
            }
        }
    }
    for (_, stream) in streams.drain() {
        let _ = stream.send(StreamEvent::Failed(reason.clone().unwrap_or_else(|| "The sandbox stopped.".into())));
    }
    if ready.is_some() {
        fail(&mut ready, nvx_error("stopped before it was ready", reason.as_deref().unwrap_or("it was stopped")));
    }
    let _ = exec.send_stdin(&mux::encode(b'Q', 0, &[]), Instant::now() + Duration::from_millis(200));
    drop(exec);
    (if stopped.is_some() { None } else { reason }, stopped)
}

/// Boots a VM, runs one command in it without the multiplexer, and stops it. Returns its status
/// and what it wrote.
pub fn run_once(plan: &Plan, argv: Vec<String>, timeout: Duration, cancel: &CancellationToken) -> EngineResult<(i32, String)> {
    let mut up = up(plan, cancel)?;
    let result = (|| {
        let mut workload = Workload::new(argv);
        workload.timeout = Some(timeout);
        workload.cwd = Some(HOME.into());
        let mut exec = up.agent.exec(&workload, Instant::now() + STEP_TIMEOUT).map_err(|e| nvx_error("couldn't run a command", e))?;
        let deadline = Instant::now() + timeout + STEP_TIMEOUT;
        let mut output = Vec::new();
        loop {
            if cancel.is_cancelled() {
                let _ = exec.cancel(Instant::now() + STEP_TIMEOUT);
                return Err(EngineError::Cancelled);
            }
            match exec.next_event(Some((Instant::now() + Duration::from_millis(200)).min(deadline))) {
                Ok(ExecEvent::Stdout(data) | ExecEvent::Stderr(data)) => output.extend(data),
                Ok(ExecEvent::Exit { status, .. }) => return Ok((status, String::from_utf8_lossy(&output).into_owned())),
                Ok(ExecEvent::Rejected { category, .. }) => return Err(nvx_error("refused a command", category)),
                Ok(_) => {}
                Err(e) if e.kind() == AgentErrorKind::TimedOut && Instant::now() < deadline => {}
                Err(e) => return Err(nvx_error("stopped answering", e)),
            }
        }
    })();
    shut_down(&up.launched, &mut up.agent);
    result
}

// ───────────── Disks ─────────────

/// Makes an empty sparse file of `length` bytes.
pub fn sparse_file(path: &Path, length: u64) -> io::Result<()> {
    crate::sparse::create(path, length)
}

/// Copies a sparse file's data, keeping its holes. Returns the bytes copied.
pub fn sparse_copy(from: &Path, to: &Path, cancel: &CancellationToken) -> EngineResult<u64> {
    match crate::sparse::copy(from, to, &|| cancel.is_cancelled(), &mut |_| {}) {
        Ok(copied) => Ok(copied),
        Err(e) => {
            let _ = fs::remove_file(to);
            Err(if e.kind() == io::ErrorKind::Interrupted { EngineError::Cancelled } else { EngineError::Io(format!("Couldn't copy the sandbox's disk: {e}")) })
        }
    }
}

/// The bytes a sparse file holds on disk.
pub fn used_bytes(path: &Path) -> Option<u64> {
    crate::sparse::used_bytes(path)
}

/// The `mke2fs` command that makes a sandbox's disk, run as the guest's account on the file shared
/// at `target`. Inode tables and the journal are left for the kernel to initialize as it goes, so
/// the file stays small, and no blocks are reserved for root, which no workload is.
pub fn mkfs_argv(target: &str) -> Vec<String> {
    ["/usr/sbin/mke2fs", "-F", "-q", "-t", "ext4", "-m", "0", "-L", "quayside", "-E", "lazy_itable_init=1,lazy_journal_init=1,nodiscard,root_owner=0:0", target]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Makes a sandbox's disk: an empty sparse file of `gib` GiB, formatted as ext4 by `mke2fs` in a
/// short-lived VM that keeps its own writes in memory and sees only that one file.
pub fn make_disk(data_dir: &Path, disk: &Path, gib: u32, work: &Path, cancel: &CancellationToken) -> EngineResult<()> {
    let part = disk.with_extension("ext4.part");
    let io = |e: io::Error| EngineError::Io(format!("Couldn't make the sandbox's disk: {e}"));
    fs::create_dir_all(work).map_err(io)?;
    sparse_file(&part, u64::from(gib) << 30).map_err(io)?;
    let target = "/mnt/quayside-disk.ext4";
    let plan = Plan {
        data_dir: data_dir.to_path_buf(),
        vm_dir: work.join("prepare"),
        disk: None,
        processors: 1,
        memory_mib: 512,
        hostname: "quayside-disk".into(),
        proxy_port: None,
        shares: vec![Shared { host: part.clone(), target: target.into(), writable: true, file: true }],
    };
    let result = run_once(&plan, mkfs_argv(target), Duration::from_secs(120), cancel);
    let _ = fs::remove_dir_all(work.join("prepare"));
    match result {
        Ok((0, _)) => fs::rename(&part, disk).map_err(io),
        Ok((status, output)) => {
            let _ = fs::remove_file(&part);
            Err(EngineError::Command {
                message: "mke2fs couldn't make the sandbox's disk.".into(),
                detail: Some(format!("It exited with {status}: {}", output.trim())),
            })
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};

    use super::*;

    #[test]
    fn a_disk_is_made_by_mke2fs_without_reserved_blocks_or_eager_writes() {
        let argv = mkfs_argv("/mnt/d.ext4");
        assert_eq!(argv[0], "/usr/sbin/mke2fs");
        assert!(argv.windows(2).any(|w| w == ["-m", "0"]) && argv.windows(2).any(|w| w == ["-t", "ext4"]));
        assert!(argv.iter().any(|a| a.contains("lazy_itable_init=1") && a.contains("lazy_journal_init=1")));
        assert_eq!(argv.last().map(String::as_str), Some("/mnt/d.ext4"));
    }

    #[test]
    fn a_vm_without_shares_exports_nothing_and_each_share_binds_at_its_target() {
        assert!(export(&[]).is_none());
        let shares = [
            Shared { host: r"C:\work\src".into(), target: "/workspace".into(), writable: true, file: false },
            Shared { host: r"D:\data".into(), target: "/data".into(), writable: false, file: false },
        ];
        let plan = export(&shares).unwrap();
        assert_eq!(plan.children.len(), 2);
        assert!(plan.children[0].writable && !plan.children[1].writable);
        assert_eq!((plan.binds[1].child, plan.binds[1].target.as_str(), plan.binds[1].read_only), (1, "/data", true));
        assert!(plan.binds.iter().all(|b| b.source.is_empty()));
    }

    #[test]
    fn a_vm_boots_quiet_with_a_small_bounce_buffer_and_nvx_takes_the_line() {
        let plan = Plan {
            data_dir: r"C:\data".into(),
            vm_dir: r"C:\data\vm".into(),
            disk: Some(r"C:\data\disk.ext4".into()),
            processors: 2,
            memory_mib: 4096,
            hostname: "agent".into(),
            proxy_port: Some(40_000),
            shares: vec![Shared { host: r"C:\work".into(), target: "/workspace".into(), writable: true, file: false }],
        };
        let line = config(&plan.data_dir, &plan).unwrap().kernel_command_line().unwrap();
        let tokens: Vec<&str> = line.split(' ').collect();
        assert!(tokens.contains(&"quiet") && tokens.contains(&"swiotlb=128"), "{line}");
    }

    #[test]
    fn a_cancelled_disk_copy_leaves_nothing_behind() {
        let dir = crate::live::temp_dir("microvm-sparse");
        let (from, to) = (dir.join("disk.ext4"), dir.join("copy.ext4"));
        sparse_file(&from, 64 << 20).unwrap();
        {
            let mut f = fs::OpenOptions::new().write(true).open(&from).unwrap();
            f.seek(SeekFrom::Start(32 << 20)).unwrap();
            f.write_all(b"superblock").unwrap();
        }
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(sparse_copy(&from, &to, &cancel), Err(EngineError::Cancelled)));
        assert!(!to.exists(), "the partial copy is removed");
        assert!(sparse_copy(&from, &to, &CancellationToken::new()).unwrap() < 8 << 20);
        let _ = fs::remove_dir_all(&dir);
    }
}
