//! Sandboxes on a real engine, end to end: the boot check, the container on its own kernel, a
//! read-only folder, the egress gateway allowing one host and nothing else, a restart, and removal.
//! An engine with no isolating runtime is skipped with its reason, unless `QUAYSIDE_LIVE_GVISOR=1`
//! says gVisor was installed for the run (`.github/workflows/live.yml`), when that's a failure.
//!
//! `agent_sandbox` runs what a sandbox for a coding agent adds on every engine that can run one:
//! on its checked isolating runtime when it has one, and on its own runtime otherwise, so Docker
//! Desktop and rootless Podman run it too. `recorder_cpu` measures the flight recorder against its
//! budget, on WSL Containers too.
//!
//! ```text
//! cargo test --lib -- --ignored sandbox::live --test-threads=1
//! ```

use std::{
    io::Read,
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use super::{
    egress::Network,
    flight::Event,
    isolation,
    recorder::{self, Answer, Sink},
    snapshots, *,
};
use crate::live::{Made, ensure_image, made, named, on_every_engine, temp_dir};

/// An image with `sh`, `curl`, `nc`, `tar` and `printenv`, running as a user that isn't root.
const CURL: &str = "docker.io/curlimages/curl:8.11.1";
const KEY: &str = "QUAYSIDE_LIVE_KEY";
const SECRET: &str = "s3cret-live-value";

/// Registers what the sandbox makes on the engine, named from its id rather than the test, to go
/// when the test ends however it ends: its container, gateway, port forwarders and networks.
fn made_for(s: &Sandbox) {
    made(Made::Container(container_name(&s.id)));
    made(Made::Container(gateway_name(&s.id)));
    for p in &s.ports {
        made(Made::Container(ports::forwarder_name(&s.id, p.port)));
    }
    made(Made::Network(inner_network(&s.id)));
    made(Made::Network(outer_network(&s.id)));
}

async fn sh(b: &Backend, s: &Sandbox, script: &str) -> (bool, String) {
    let (out, _) = exec(b, s, &["sh".into(), "-c".into(), script.into()], None, Duration::from_secs(60)).await.result.unwrap();
    (out.success, format!("{}{}", out.stdout, out.stderr).trim().to_string())
}

fn code(url: &str, extra: &str) -> String {
    format!("curl -s -o /dev/null -m 15 -w '%{{http_code}}' {extra} {url}")
}

/// Fails unless `check` holds within `secs`, naming what didn't happen.
async fn until(what: &str, secs: u64, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !check() {
        assert!(Instant::now() < deadline, "{what} didn't happen within {secs} s");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Retries a request until it answers `want`, as the gateway takes a moment to reload its list.
async fn answers(b: &Backend, s: &Sandbox, url: &str, want: &str, why: &str) {
    let mut last = String::new();
    for _ in 0..20 {
        last = sh(b, s, &code(url, "")).await.1;
        if last == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("{url} answered {last}, not {want}: {why}");
}

fn gvisor_expected() -> bool {
    std::env::var_os("QUAYSIDE_LIVE_GVISOR").is_some()
}

/// A start the engine refused for a reason the user can fix, such as rootless Podman mapping too few
/// user IDs for the gateway's image, skips with that reason, unless `QUAYSIDE_LIVE_STRICT` asks for
/// every engine to run it. Anything else fails.
fn skip_or_fail(e: EngineError) {
    if matches!(e, EngineError::Unsupported(_)) && std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none() {
        eprintln!("skipped: {e}");
        return;
    }
    panic!("the sandbox didn't start: {e}");
}

/// The isolating runtime this engine has checked here, or why there's none.
async fn checked_runtime(b: &Backend) -> Result<(Option<String>, isolation::Check), String> {
    let offered = isolation::isolation(b).await.unwrap();
    let Some(runtime) = offered.runtimes.first().cloned() else {
        return Err(offered.reason.unwrap_or_else(|| "it offers no isolating runtime".into()));
    };
    let check = isolation::boot_check(b, runtime.name.as_deref()).await.unwrap();
    eprintln!("{}", check.message);
    if check.ok { Ok((runtime.name, check)) } else { Err("the runtime didn't isolate here".into()) }
}

async fn end_to_end(b: Backend) {
    let (runtime, check) = match checked_runtime(&b).await {
        Ok(found) => found,
        Err(why) => {
            assert!(!gvisor_expected() || b.kind != EngineKind::Docker, "gVisor was installed for this run, but {why}");
            eprintln!("skipped: {why}");
            return;
        }
    };
    ensure_image(&b, CURL).await;
    let folder = temp_dir("sandbox-share");
    std::fs::write(folder.join("hello.txt"), "from the host").unwrap();
    let new = |name: &str, network: Network| {
        NewSandbox::plain(name, CURL, runtime.as_deref(), network, vec![Share { host: folder.display().to_string(), target: "/work".into(), writable: false }])
    };
    let verified = |r: Option<&str>| isolation::verified(b.kind, r).is_some();
    let mut open =
        validate(b.kind, new(&named("open"), Network::Allow { hosts: vec!["example.com".into()] }), &[], verified, |p| Path::new(p).is_dir()).unwrap();
    let mut closed = validate(b.kind, new(&named("closed"), Network::Off), &[], verified, |p| Path::new(p).is_dir()).unwrap();
    made_for(&open);
    made_for(&closed);
    assert!(start(&b, &open).await.unwrap_err().to_string().contains("hasn't been reviewed"), "nothing starts before its review");
    open.approved = Some(fingerprint(&open));
    closed.approved = Some(fingerprint(&closed));

    start(&b, &open).await.unwrap();
    start(&b, &closed).await.unwrap();
    let result = async {
        let (_, kernel) = sh(&b, &open, "uname -r").await;
        assert_eq!(Some(kernel.as_str()), check.kernel.as_deref(), "the sandbox runs on the checked kernel");
        assert_eq!(sh(&b, &open, "cat /work/hello.txt").await, (true, "from the host".into()));
        assert!(!sh(&b, &open, "echo x > /work/new").await.0, "the folder is read-only");
        assert!(!folder.join("new").exists());

        assert_eq!(sh(&b, &open, &code("https://example.com", "")).await.1, "200", "a listed host answers");
        assert_eq!(sh(&b, &open, &code("https://github.com", "")).await.1, "000", "an unlisted one doesn't");
        assert_eq!(sh(&b, &open, &code("https://example.com:8443", "")).await.1, "000", "nor another port");
        assert_eq!(sh(&b, &open, &code("https://example.com", "--noproxy '*'")).await.1, "000", "and nothing gets around the gateway");
        assert_eq!(sh(&b, &closed, &code("https://example.com", "")).await.1, "000", "no network means none");

        stop(&b, &open).await.unwrap();
        assert_eq!(status_of(&open, b.kind, &b.containers().await.unwrap()), Status::Stopped);
        start(&b, &open).await.unwrap();
        assert_eq!(sh(&b, &open, &code("https://example.com", "")).await.1, "200", "the gateway comes back where the sandbox expects it");
    }
    .await;
    remove(&b, &open).await.unwrap();
    remove(&b, &closed).await.unwrap();
    let left = b.containers().await.unwrap();
    assert!(!left.iter().any(|c| c.name.contains(&open.id) || c.name.contains(&closed.id)), "nothing is left behind");
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name.contains(&open.id)));
    let _ = std::fs::remove_dir_all(&folder);
    result
}

/// What the recorder writes, kept for the test to read, with the sandbox as saved in `dir`.
#[derive(Clone)]
struct Collect {
    events: Arc<Mutex<Vec<Event>>>,
    dir: PathBuf,
}

impl Sink for Collect {
    fn batch(&mut self, _sandbox: &str, events: &[Event]) {
        self.events.lock().unwrap().extend_from_slice(events);
    }

    fn current(&self, id: &str) -> Option<Sandbox> {
        load(&self.dir).into_iter().find(|s| s.id == id)
    }
}

impl Collect {
    fn any(&self, f: impl Fn(&Event) -> bool) -> bool {
        self.events.lock().unwrap().iter().any(f)
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// What a program on this computer reads from 127.0.0.1:`port`, or nothing yet.
async fn read_port(port: u16) -> String {
    tokio::task::spawn_blocking(move || {
        let Ok(mut stream) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)) else { return String::new() };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let mut text = String::new();
        let _ = stream.read_to_string(&mut text);
        text
    })
    .await
    .unwrap_or_default()
}

/// A sandbox for an agent, kept to a temp folder: its project at /workspace, read-write, an install
/// step, a key, a port and limits.
fn agent(b: &Backend, runtime: Option<String>, folder: &Path, host_port: u16) -> Sandbox {
    let mut s = Sandbox {
        id: new_id().unwrap(),
        name: named("agent"),
        engine: b.kind,
        image: CURL.into(),
        runtime,
        isolation: IsolationKind::Gvisor,
        network: Network::Allow { hosts: vec!["example.com".into()] },
        shares: vec![Share { host: folder.display().to_string(), target: "/workspace".into(), writable: true }],
        created_ms: now_ms(),
        approved: None,
        handoff: None,
        preset: None,
        keys: vec![KEY.into()],
        env: Vec::new(),
        install: Some(format!("echo key=${KEY}; touch /tmp/installed")),
        installed_ms: None,
        workdir: Some("/workspace".into()),
        ports: vec![Port { port: 8000, host_port }],
        limits: Limits { cpus: Some(1.0), memory_mb: Some(256), swap_mb: Some(0), pids: Some(128) },
        limits_pending: false,
        devcontainer: None,
        snapshots: Vec::new(),
        restored: None,
        vm: None,
        serves: None,
    };
    s.approved = Some(fingerprint(&s));
    s
}

async fn agent_sandbox(b: Backend) {
    if let Some(reason) = ports::refusal(b.kind) {
        eprintln!("skipped: {reason}");
        return;
    }
    let runtime = match checked_runtime(&b).await {
        Ok((runtime, _)) => runtime,
        Err(why) => {
            assert!(!gvisor_expected() || b.kind != EngineKind::Docker, "gVisor was installed for this run, but {why}");
            eprintln!("{why}, so this runs on the engine's own runtime");
            None
        }
    };
    eprintln!("runtime: {}", runtime.as_deref().unwrap_or("the engine's own"));
    ensure_image(&b, CURL).await;
    let folder = temp_dir("sandbox-agent-work");
    // The image's user isn't root, and the project folder is shared read-write.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    let dir = temp_dir("sandbox-agent-data");
    let host_port = free_port();
    let mut s = agent(&b, runtime, &folder, host_port);
    made_for(&s);
    change(&dir, |list| {
        list.push(s.clone());
        Ok(())
    })
    .unwrap();
    let keys = vec![(KEY.to_string(), SECRET.to_string())];
    let steps = Mutex::new(Vec::<Step>::new());
    let cancel = CancellationToken::new();
    if let Err(e) = bring_up(&b, &s, &keys, &|step: Step| steps.lock().unwrap().push(step), &cancel).await {
        let _ = remove(&b, &s).await;
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(&dir);
        skip_or_fail(e);
        return;
    }
    let ran: Vec<StepKind> = steps.lock().unwrap().iter().filter(|s| s.state == StepState::Done).map(|s| s.step).collect();
    assert_eq!(ran, [StepKind::Gateway, StepKind::Container, StepKind::Ports], "each stage of the start is reported");

    let sink = Collect { events: Arc::default(), dir: dir.clone() };
    let token = CancellationToken::new();
    let recording = tokio::spawn(recorder::record(b.clone(), s.clone(), 0, sink.clone(), token.clone()));
    let name = container_name(&s.id);

    let result = async {
        // The key arrives by name, from this process's environment and nowhere else.
        assert_eq!(sh(&b, &s, &format!("printenv {KEY}")).await, (true, SECRET.into()));
        let inspect = b.inspect(ObjectType::Container, &name).await.unwrap();
        let host = &inspect["HostConfig"];
        assert_eq!(host["Memory"].as_u64(), Some(256 << 20), "memory: {host}");
        assert_eq!(host["MemorySwap"].as_u64(), Some(256 << 20), "no swap on top: {host}");
        assert_eq!(host["PidsLimit"].as_u64(), Some(128), "processes: {host}");
        assert_eq!(host["NanoCpus"].as_u64(), Some(1_000_000_000), "CPUs: {host}");

        // A port on 127.0.0.1 reaches a program listening in the sandbox.
        sh(&b, &s, "nohup nc -lk -p 8000 -e echo hello-from-the-sandbox > /dev/null 2>&1 &").await;
        let mut heard = String::new();
        for _ in 0..40 {
            heard = read_port(host_port).await;
            if heard.contains("hello-from-the-sandbox") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(heard.contains("hello-from-the-sandbox"), "127.0.0.1:{host_port} answered {heard:?}");

        // The gateway's log becomes the record, and a refused host becomes a request.
        answers(&b, &s, "https://example.com", "200", "a listed host answers").await;
        assert_eq!(sh(&b, &s, &code("https://pypi.org", "")).await.1, "000", "an unlisted host doesn't");
        until("the refused request is recorded", 30, || sink.any(|e| matches!(e, Event::Egress { host, allowed: false, .. } if host == "pypi.org"))).await;
        assert!(sink.any(|e| matches!(e, Event::Egress { host, allowed: true, .. } if host == "example.com")), "allowed requests are recorded too");
        assert!(recorder::requests().iter().any(|r| r.sandbox == s.id && r.host == "pypi.org"), "pypi.org waits for an answer");

        // Allow Once lets the next request through, then the host is refused again.
        recorder::answer(Some(&b), &dir, &s, "pypi.org", Answer::Once, BY_YOU).await.unwrap();
        answers(&b, &s, "https://pypi.org", "200", "allowed once, without a restart").await;
        until("the allowance is used up", 30, || recorder::allowed_once(&s.id).is_empty()).await;
        answers(&b, &s, "https://pypi.org", "000", "an allowance lasts for one request").await;

        // Always adds it to what the sandbox reaches, and keeps its approval.
        recorder::answer(Some(&b), &dir, &s, "pypi.org", Answer::Always, BY_YOU).await.unwrap();
        let saved = load(&dir).into_iter().find(|x| x.id == s.id).unwrap();
        assert!(matches!(&saved.network, Network::Allow { hosts } if hosts.contains(&"pypi.org".to_string())));
        assert!(!needs_review(&saved), "a host you allowed doesn't need another review");
        answers(&b, &s, "https://pypi.org", "200", "always means always").await;
        s = saved;

        // Files the agent changes in the project folder are recorded, by name.
        sh(&b, &s, "echo from-the-agent > /workspace/agent-notes.txt").await;
        assert_eq!(std::fs::read_to_string(folder.join("agent-notes.txt")).unwrap().trim(), "from-the-agent");
        until("the change to agent-notes.txt is recorded", 30, || {
            sink.any(|e| matches!(e, Event::Files { paths, .. } if paths.iter().any(|p| p == "agent-notes.txt")))
        })
        .await;
        until("a CPU and memory sample is recorded", 30, || sink.any(|e| matches!(e, Event::Sample { .. }))).await;
        assert_eq!(recorder::read_through_commands(&s.id), None, "the recorder reads through the engine's API");

        // The install step runs inside it with its key, and the record never holds the key.
        run_install(Some(&b), &dir, &s, s.install.as_deref().unwrap(), &keys, &|_| {}, &cancel).await.unwrap();
        let record = flight::read(&dir, &s.id);
        let install = record.iter().find_map(|e| match e {
            Event::Command { by, exit_code, output, .. } if by == BY_INSTALL => Some((*exit_code, output.clone().unwrap_or_default())),
            _ => None,
        });
        let (exit, output) = install.expect("the install step is in the flight record");
        assert_eq!(exit, Some(0));
        assert!(output.contains("key=") && !output.contains(SECRET), "the key is masked: {output}");
        assert!(load(&dir).into_iter().any(|x| x.id == s.id && x.installed_ms.is_some()), "it runs once");

        // A snapshot keeps the sandbox's own disk, and restoring it makes the container again from it.
        sh(&b, &s, "echo before > /tmp/marker").await;
        let reference = snapshots::image_ref(&s.id, 1);
        made(Made::Image(reference.clone()));
        snapshots::take(&b, &s, &base_image(&s), &reference, &cancel, |_| {}).await.unwrap();
        sh(&b, &s, "echo after > /tmp/marker").await;
        s = change_one(&dir, &s.id, |saved| {
            saved.snapshots.push(snapshots::Snapshot { id: "1".into(), image: reference.clone(), note: String::new(), created_ms: now_ms(), size_bytes: None });
            saved.restored = Some("1".into());
            Ok(saved.clone())
        })
        .unwrap();
        b.remove(ObjectType::Container, &name, true).await.unwrap();
        start_with(&b, &dir, &s, BY_YOU, &|_| {}, &cancel).await.unwrap();
        assert_eq!(sh(&b, &s, "cat /tmp/marker").await.1, "before", "the disk is as it was");
        assert_eq!(sh(&b, &s, "id -un").await.1, "curl_user", "the snapshot keeps the image's user");
        assert_eq!(sh(&b, &s, "cat /workspace/agent-notes.txt").await.1, "from-the-agent", "the project folder isn't in the snapshot; it stays shared");

        // New limits: the running container takes them, or gets them before it next starts.
        let roomier = Limits { memory_mb: Some(384), ..s.limits };
        let live = b.run(roomier.update_args(&name), ACTION_TIMEOUT).await;
        eprintln!("a running container's limits change: {}", if live.is_ok() { "at once" } else { "at its next start" });
        s = change_one(&dir, &s.id, |saved| {
            saved.limits = roomier;
            saved.limits_pending = live.is_err();
            Ok(saved.clone())
        })
        .unwrap();
        if live.is_err() {
            stop(&b, &s).await.unwrap();
            start_with(&b, &dir, &s, BY_YOU, &|_| {}, &cancel).await.unwrap();
        }
        let memory = b.inspect(ObjectType::Container, &name).await.unwrap()["HostConfig"]["Memory"].as_u64();
        assert_eq!(memory, Some(384 << 20), "the new memory limit is on its container");
    }
    .await;
    token.cancel();
    let _ = recording.await;
    remove(&b, &s).await.unwrap();
    let left = b.containers().await.unwrap();
    assert!(!left.iter().any(|c| c.name.contains(&s.id)), "nothing is left behind: the sandbox, its gateway and its port");
    assert!(!b.networks().await.unwrap().iter().any(|n| n.name.contains(&s.id)));
    assert!(b.inspect(ObjectType::Image, &snapshots::image_ref(&s.id, 1)).await.is_err(), "its snapshots go with it");
    let _ = std::fs::remove_dir_all(&folder);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// CPU time used so far by this process and the processes it starts.
#[cfg(windows)]
pub(crate) struct CpuMeter(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job object's handle works from any thread, and the meter only queries it.
#[cfg(windows)]
unsafe impl Send for CpuMeter {}
#[cfg(windows)]
unsafe impl Sync for CpuMeter {}

#[cfg(windows)]
impl CpuMeter {
    pub(crate) fn new() -> CpuMeter {
        use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
        // SAFETY: plain Win32 calls; the job has no limits and lives as long as the test process.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            assert!(!job.is_null(), "no job object: {}", std::io::Error::last_os_error());
            assert!(AssignProcessToJobObject(job, GetCurrentProcess()) != 0, "couldn't measure: {}", std::io::Error::last_os_error());
            CpuMeter(job)
        }
    }

    fn accounting(&self) -> windows_sys::Win32::System::JobObjects::JOBOBJECT_BASIC_ACCOUNTING_INFORMATION {
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: the buffer is the size the call is told it is.
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let size = size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32;
            assert!(
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size,
                    std::ptr::null_mut()
                ) != 0
            );
            info
        }
    }

    pub(crate) fn used(&self) -> Duration {
        let info = self.accounting();
        Duration::from_nanos((info.TotalUserTime + info.TotalKernelTime) as u64 * 100)
    }

    /// How many processes have run so far: this one, and every one it started since.
    fn processes(&self) -> Option<u32> {
        Some(self.accounting().TotalProcesses)
    }

    /// CPU time used so far by this process alone.
    pub(crate) fn own(&self) -> Duration {
        use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};
        let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: each pointer is to a FILETIME the call fills.
        assert!(unsafe { GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user) } != 0);
        let ticks = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100)
    }
}

#[cfg(unix)]
pub(crate) struct CpuMeter;

#[cfg(unix)]
impl CpuMeter {
    pub(crate) fn new() -> CpuMeter {
        CpuMeter
    }

    pub(crate) fn used(&self) -> Duration {
        Self::of(libc::RUSAGE_SELF) + Self::of(libc::RUSAGE_CHILDREN)
    }

    /// CPU time used so far by this process alone.
    pub(crate) fn own(&self) -> Duration {
        Self::of(libc::RUSAGE_SELF)
    }

    /// Not kept here.
    fn processes(&self) -> Option<u32> {
        None
    }

    fn of(who: libc::c_int) -> Duration {
        // SAFETY: getrusage fills the struct it's given.
        let usage = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::getrusage(who, &mut usage);
            usage
        };
        let time = |t: libc::timeval| Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64);
        time(usage.ru_utime) + time(usage.ru_stime)
    }
}

/// The flight recorder's budget (docs/performance.md): following a busy sandbox for a minute costs
/// Quayside under 2% of one core, any process it starts included, and starts no process for a
/// sample. A busy PC or runner skews the share, so it's held only with `QUAYSIDE_LIVE_BUDGETS` set,
/// as the other live budgets are; otherwise it's printed, and on CI it goes in the run's summary.
/// WSL Containers can't run a sandbox, but it runs this one on its own runtime, so the recorder's
/// way to its daemon is measured too.
async fn recorder_cpu(b: Backend) {
    if b.kind == EngineKind::Apple {
        eprintln!("skipped: {}", ports::refusal(b.kind).unwrap_or_default());
        return;
    }
    ensure_image(&b, CURL).await;
    let folder = temp_dir("sandbox-cpu-work");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    let dir = temp_dir("sandbox-cpu-data");
    let mut s = agent(&b, None, &folder, free_port());
    s.name = named("busy");
    s.ports.clear();
    s.keys.clear();
    if b.kind == EngineKind::Wslc {
        // `wslc run` takes no swap or process limit.
        (s.limits.swap_mb, s.limits.pids) = (None, None);
    }
    s.approved = Some(fingerprint(&s));
    made_for(&s);
    let cancel = CancellationToken::new();
    if let Err(e) = bring_up(&b, &s, &[], &|_| {}, &cancel).await {
        let _ = remove(&b, &s).await;
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(&dir);
        skip_or_fail(e);
        return;
    }
    // Four loops of requests, half of them refused, and files changing in the project folder.
    let busy = "for n in 1 2 3 4; do (while true; do curl -s -o /dev/null -m 10 https://example.com; curl -s -o /dev/null -m 10 https://pypi.org; echo $n > /workspace/busy-$n; done) & done";
    sh(&b, &s, &format!("nohup sh -c '{busy}' > /dev/null 2>&1 &")).await;

    let way = recorder::api::way(&b).await.map(|w| w.to_string()).unwrap_or_else(|e| e.to_string());
    let meter = CpuMeter::new();
    let (before, own_before, processes_before) = (meter.used(), meter.own(), meter.processes());
    let started = Instant::now();
    let sink = Collect { events: Arc::default(), dir: dir.clone() };
    let token = CancellationToken::new();
    let recording = tokio::spawn(recorder::record(b.clone(), s.clone(), 0, sink.clone(), token.clone()));
    tokio::time::sleep(Duration::from_secs(60)).await;
    token.cancel();
    let _ = recording.await;
    let (used, own) = (meter.used() - before, meter.own() - own_before);
    let processes = meter.processes().zip(processes_before).map(|(after, before)| after - before);
    let wall = started.elapsed();
    let pct = |d: Duration| d.as_secs_f64() / wall.as_secs_f64() * 100.0;
    let share = pct(used);
    let (requests, samples) = {
        let events = sink.events.lock().unwrap();
        (events.iter().filter(|e| matches!(e, Event::Egress { .. })).count(), events.iter().filter(|e| matches!(e, Event::Sample { .. })).count())
    };
    let through = recorder::read_through_commands(&s.id);
    let line = format!(
        "The flight recorder on {:?} followed {requests} requests and took {samples} samples in {:.0} s with {share:.2}% of one core: {:.2}% in this process and {:.2}% in the {} it started. It read through {}.",
        b.kind,
        wall.as_secs_f64(),
        pct(own),
        pct(used.saturating_sub(own)),
        processes.map_or("processes".to_string(), |n| format!("{n} processes")),
        through.as_ref().map_or_else(|| format!("the engine's API, at {way}"), |why| format!("the engine's commands, since {why}")),
    );
    // Straight to stderr, past the test harness's capture, so a passing run's log has it, and into
    // the run's summary on CI.
    {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
        if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY")
            && let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(summary)
        {
            let _ = writeln!(file, "{line}\n");
        }
    }
    remove(&b, &s).await.unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(requests >= 60, "the sandbox kept its gateway busy: {requests} requests");
    assert!(samples >= 3, "a sample every 15 seconds: {samples}");
    assert_eq!(through, None, "the recorder reads through the engine's API");
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(share < 2.0, "the recorder used {share:.2}% of one core; its budget is 2%");
        // One for each stream on a route that's a process, and none for a sample. On Windows, each
        // console program comes with the console host Windows starts for it.
        let per_program = if cfg!(windows) { 2 } else { 1 };
        assert!(processes.is_none_or(|n| n <= 2 * per_program), "the recorder started {processes:?} processes");
    }
}

/// A container keeping one core busy reads as about one core through the engine's API, measured
/// from one reading to the next as the recorder measures it, whatever CPU count and host time the
/// engine reports. The engine's own documents are printed, to refresh the recorded ones the
/// recorder's readings are checked against (`tests/fixtures/sandbox-recorder`).
async fn busy_core(b: Backend) {
    if b.kind == EngineKind::Apple {
        eprintln!("skipped: Quayside answers Apple's stats itself, from Apple's CLI");
        return;
    }
    ensure_image(&b, CURL).await;
    let name = crate::live::name();
    let name = name.as_str();
    let _ = b.remove(ObjectType::Container, name, true).await;
    let run = ["run", "-d", "--name", name, "--cpus", "1", "--entrypoint", "/bin/sh", CURL, "-c", "while :; do :; done"];
    b.run(run.map(String::from).to_vec(), ACTION_TIMEOUT).await.unwrap();
    let result = async {
        let way = recorder::api::way(&b).await.unwrap();
        let mut conn = recorder::api::Conn::new(way.clone());
        tokio::time::sleep(Duration::from_secs(2)).await;
        let one_shot = || {
            let way = way.clone();
            async move { (recorder::api::stats_text(&mut recorder::api::Conn::new(way), name, false).await.unwrap().remove(0), now_ms()) }
        };
        let (first, first_ms) = one_shot().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (second, second_ms) = one_shot().await;
        let streamed = recorder::api::stats_text(&mut conn, name, true).await.unwrap();
        // Straight to stderr, past the test harness's capture, so a passing run's log has them.
        use std::io::Write;
        let mut stderr = std::io::stderr();
        for (kind, doc) in
            [("one-shot-1", &first), ("one-shot-2", &second)].into_iter().chain(streamed.iter().enumerate().map(|(n, d)| (["stream-1", "stream-2"][n], d)))
        {
            let _ = writeln!(stderr, "{:?} stats-{kind}: {doc}", b.kind);
        }
        let read = |doc: &str| serde_json::from_str::<recorder::api::Stats>(doc).unwrap();
        let (_, before) = read(&first).read(first_ms, None);
        let (used, _) = read(&second).read(second_ms, Some(&before));
        let cpu = used.cpu_pct.expect("a reading measured against the one before has its CPU");
        let _ = writeln!(stderr, "A container keeping one core busy read as {cpu:.1}% of one core on {:?}, through {way}.", b.kind);
        // About 100%. A busy host can make an engine's VM count its own time short, and Docker Desktop
        // read 155% on a PC kept at 100% by builds; a wrong CPU count would read 16 times off.
        assert!((30.0..400.0).contains(&cpu), "a busy core read as {cpu:.1}%: {used:?}");
        assert!(used.memory_bytes > 0 && used.pids.is_some(), "{used:?}");
        assert_eq!(streamed.len(), 2);
    }
    .await;
    let _ = b.remove(ObjectType::Container, name, true).await;
    result
}

on_every_engine!(end_to_end, agent_sandbox, recorder_cpu, busy_core);
