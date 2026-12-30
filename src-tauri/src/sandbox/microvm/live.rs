//! Live checks of microVM sandboxes on this PC's Windows Hypervisor Platform. Ignored by default:
//!
//! ```text
//! cargo test --lib -- --ignored microvm::live --test-threads=1
//! ```
//!
//! They download the pinned NVX runtime into a temporary data folder the first time (about 69 MB),
//! or use the one at `QUAYSIDE_MICROVM_RUNTIME` (a data folder that has it). They boot real VMs,
//! run commands in them, reach example.com through the egress proxy, share a folder, install an
//! agent's preset, measure boots, idle use and the flight recorder, and delete what they made. A PC
//! without Windows Hypervisor Platform skips them with a note, unless `QUAYSIDE_LIVE_STRICT` is set.
//! On a network that refuses registry.npmjs.org, `QUAYSIDE_LIVE_NPM_REGISTRY` names the registry
//! to install from, then the hosts it sends downloads to.
//!
//! Each VM runs `quayside-wsl-relay mux` as its command runner, so build the relay first, where
//! `mux::program` finds it from the test (or name it with `QUAYSIDE_WSL_RELAY`):
//!
//! ```text
//! $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = "rust-lld"
//! cargo build -p quayside-wsl-relay --profile relay --target x86_64-unknown-linux-musl
//! ```

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    engine::model::EngineKind,
    sandbox::{
        self as sbx, NewSandbox, Status,
        egress::{Access, Network},
        now_ms, presets,
    },
};

const TIMEOUT: Duration = Duration::from_secs(120);

/// A data folder with the runtime in it, or None when this PC can't run microVMs.
async fn data_dir(name: &str) -> Option<PathBuf> {
    // The Labs flag, as QUAYSIDE_FEATURES turns it on, set before anything reads the flags.
    if std::env::var_os(crate::features::ENV).is_none() {
        // SAFETY: set before these tests start anything that reads the environment.
        unsafe { std::env::set_var(crate::features::ENV, "microvm-sandboxes") };
    }
    assert!(
        crate::features::enabled(crate::features::FeatureId::MicrovmSandboxes),
        "run these on their own, with {} unset or naming microvm-sandboxes: cargo test --lib -- --ignored microvm::live --test-threads=1",
        crate::features::ENV
    );
    if whp::state().state != whp::State::Ready {
        assert!(std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none(), "Windows Hypervisor Platform isn't ready: {:?}", whp::state());
        eprintln!("skipped: Windows Hypervisor Platform isn't ready here");
        return None;
    }
    let dir = crate::live::temp_dir(&format!("microvm-{name}"));
    let shared = std::env::var_os("QUAYSIDE_MICROVM_RUNTIME").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("quayside-live-microvm-runtime"));
    if release::installed(&shared).is_none() {
        let started = Instant::now();
        release::install(&shared, &CancellationToken::new(), &mut |line| eprintln!("{line}")).await.expect("the runtime downloads and checks out");
        eprintln!("downloaded the runtime in {:.1} s", started.elapsed().as_secs_f64());
    }
    // Each test's data folder points at the shared runtime, so it downloads once.
    let runtime = release::dir(&shared);
    let link = release::dir(&dir);
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    copy_tree(&runtime, &link);
    Some(dir)
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else if std::fs::hard_link(entry.path(), &target).is_err() {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A reviewed microVM sandbox, saved in `dir`.
fn made(dir: &Path, name: &str, change: impl FnOnce(&mut NewSandbox)) -> Sandbox {
    let mut new = NewSandbox::plain(name, "", None, Network::Off, Vec::new());
    new.microvm = Some(NewVm { disk_gb: Some(4) });
    change(&mut new);
    sbx::change(dir, |list| {
        let mut s = sbx::validate(EngineKind::Docker, new, list, |_| false, |p| Path::new(p).is_dir())?;
        s.approved = Some(sbx::fingerprint(&s));
        list.push(s.clone());
        Ok(s)
    })
    .unwrap()
}

async fn boot(dir: &Path, s: &Sandbox) -> Duration {
    let started = Instant::now();
    sbx::start_on(None, dir, s, sbx::BY_YOU, &|_| {}, &CancellationToken::new()).await.unwrap_or_else(|e| panic!("{} didn't start: {e:?}", s.name));
    started.elapsed()
}

async fn run(s: &Sandbox, script: &str) -> (String, i32) {
    let (out, code) = exec(s, &[], &["/bin/sh".into(), "-c".into(), script.into()], None, TIMEOUT).await.unwrap_or_else(|e| panic!("{script}: {e:?}"));
    (format!("{}{}", out.stdout, out.stderr), code.unwrap_or(-1))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform"]
async fn a_microvm_boots_runs_commands_keeps_its_disk_and_is_deleted() {
    let Some(dir) = data_dir("lifecycle").await else { return };
    let folder = crate::live::temp_dir("microvm-share");
    std::fs::write(folder.join("hello.txt"), "from the host").unwrap();
    let s = made(&dir, "live-microvm", |n| {
        n.shares = vec![sbx::Share { host: folder.display().to_string(), target: "/work".into(), writable: false }];
        n.env = vec![sbx::EnvPair { key: "GREETING".into(), value: "ahoy".into() }];
    });
    assert_eq!(status(&dir, &s), Status::NotCreated);

    // The first start makes its disk, then boots.
    let first = boot(&dir, &s).await;
    eprintln!("first start, with the disk made: {:.0} ms", first.as_secs_f64() * 1000.0);
    assert_eq!(status(&dir, &s), Status::Running);
    let used = disk_bytes(&disk_path(&dir, &s.id)).unwrap();
    assert!(used < 200 << 20, "a new disk takes little room: {used} bytes");

    // Commands run as the guest's account with the sandbox's variables, and see its own kernel.
    let (out, code) = run(&s, "echo $GREETING; id -u; uname -r; cat /etc/os-release | grep VERSION_ID").await;
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("ahoy") && out.contains("1000") && out.contains("7.3.7") && out.contains("26.04"), "{out}");
    let (out, code) = run(&s, "exit 7").await;
    assert_eq!(code, 7, "{out}");

    // The shared folder is there and read-only.
    let (out, code) = run(&s, "cat /work/hello.txt; touch /work/new 2>&1; echo status=$?").await;
    assert_eq!(code, 0);
    assert!(out.contains("from the host") && !out.contains("status=0"), "{out}");
    assert!(!folder.join("new").exists());

    // A terminal of its own size, which the Perl multiplexer before 0.13.1 died opening, and the
    // commands after it still run.
    let (_live, _, mut events) = spawn_in(&s, &[], vec!["/bin/sh".into(), "-c".into(), "stty size; tty".into()], None, Some((100, 40)), false).unwrap();
    let mut shown = Vec::new();
    let code = loop {
        match tokio::time::timeout(TIMEOUT, events.recv()).await.expect("the terminal ends") {
            Some(vm::StreamEvent::Out(data)) => shown.extend(data),
            Some(vm::StreamEvent::Exit(code)) => break code,
            Some(vm::StreamEvent::Failed(why)) => panic!("no terminal: {why}"),
            Some(_) => {}
            None => panic!("the multiplexer went away"),
        }
    };
    let shown = String::from_utf8_lossy(&shown);
    assert!(code == 0 && shown.contains("40 100") && shown.contains("/dev/pts/"), "{code}: {shown}");
    let (out, code) = run(&s, "echo still here").await;
    assert!(code == 0 && out.contains("still here"), "{out}");

    // No network at all with the network off.
    let (out, _) = run(&s, "ls /sys/class/net").await;
    assert!(!out.contains("eth"), "no network device: {out}");

    // Big output arrives whole, and stdin-free commands end.
    let (out, code) = run(&s, "head -c 3000000 /dev/zero | tr '\\0' x").await;
    assert_eq!((code, out.len()), (0, 1 << 20), "exec keeps the last MB of each stream");

    // What's written to its disk stays across a restart.
    run(&s, "echo kept > $HOME/kept.txt").await;
    let stopped = Instant::now();
    stop(&s).await.unwrap();
    eprintln!("stop: {:.0} ms", stopped.elapsed().as_secs_f64() * 1000.0);
    assert_eq!(status(&dir, &s), Status::Stopped);
    let second = boot(&dir, &s).await;
    eprintln!("second start: {:.0} ms", second.as_secs_f64() * 1000.0);
    let (out, _) = run(&s, "cat $HOME/kept.txt; findmnt -no FSTYPE /").await;
    assert!(out.contains("kept"), "the disk kept its files: {out}");

    // A snapshot is a copy of the disk, taken while it's off.
    assert!(snapshot_take(&dir, &s, 1, &CancellationToken::new()).await.is_err(), "not while it runs");
    stop(&s).await.unwrap();
    let (file, bytes) = snapshot_take(&dir, &s, 1, &CancellationToken::new()).await.unwrap();
    assert!(bytes < used + (64 << 20), "the snapshot copies what's written: {bytes}");
    boot(&dir, &s).await;
    run(&s, "rm $HOME/kept.txt").await;
    stop(&s).await.unwrap();
    snapshot_restore(&dir, &s, &file).await.unwrap();
    boot(&dir, &s).await;
    let (out, _) = run(&s, "cat $HOME/kept.txt").await;
    assert!(out.contains("kept"), "restoring brings the file back: {out}");

    // Deleting it removes its disk and snapshots.
    remove(&dir, &s).await.unwrap();
    assert!(!sandbox_dir(&dir, &s.id).exists());
    assert_eq!(status(&dir, &s), Status::NotCreated);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&folder);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform and the internet"]
async fn a_microvm_reaches_only_its_hosts_through_the_proxy() {
    let Some(dir) = data_dir("egress").await else { return };
    let s = made(&dir, "live-microvm-egress", |n| n.network = Network::Allow { hosts: vec!["example.com".into()] });
    boot(&dir, &s).await;
    let mut accesses = take_accesses(&s.id).expect("the proxy's requests wait for the recorder");
    let fetch = |url: &str| format!("busybox wget -q -T 20 -O /dev/null {url} 2>&1; echo status=$?");

    let (out, _) = run(&s, &fetch("https://example.com/")).await;
    assert!(out.contains("status=0"), "a listed host answers: {out}");
    let (out, _) = run(&s, &fetch("http://example.com/")).await;
    assert!(out.contains("status=0"), "over plain HTTP too: {out}");
    let (out, _) = run(&s, &fetch("https://pypi.org/")).await;
    assert!(!out.contains("status=0"), "an unlisted host doesn't: {out}");
    // Programs that ignore the proxy have no way out: the VM's only route is to the proxy.
    let (out, _) = run(&s, "nc -w 5 -z 93.184.215.14 443 2>&1; echo status=$?").await;
    assert!(!out.contains("status=0"), "no direct connections: {out}");

    let mut seen: Vec<Access> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while seen.len() < 3 && Instant::now() < deadline {
        if let Ok(Some(a)) = tokio::time::timeout(Duration::from_millis(500), accesses.recv()).await {
            seen.push(a);
        }
    }
    assert!(seen.iter().any(|a| a.host == "example.com" && a.allowed), "{seen:?}");
    assert!(seen.iter().any(|a| a.host == "pypi.org" && !a.allowed), "{seen:?}");

    // A host allowed later is reached without a restart.
    let mut wider = s.clone();
    wider.network = Network::Allow { hosts: vec!["example.com".into(), "pypi.org".into()] };
    reload(&wider, &[]);
    let (out, _) = run(&s, &fetch("https://pypi.org/")).await;
    assert!(out.contains("status=0"), "allowed after a reload: {out}");

    remove(&dir, &s).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform"]
async fn a_microvm_opens_its_ports_on_loopback_and_takes_its_writes_to_a_writable_folder() {
    let Some(dir) = data_dir("ports").await else { return };
    let folder = crate::live::temp_dir("microvm-writable");
    let host_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let s = made(&dir, "live-microvm-ports", |n| {
        n.shares = vec![sbx::Share { host: folder.display().to_string(), target: "/workspace".into(), writable: true }];
        n.ports = vec![sbx::ports::NewPort { port: 8080, host_port: Some(host_port) }];
    });
    boot(&dir, &s).await;
    assert!(port_open(&s.id, 8080));

    run(&s, "echo written-in-the-vm > /workspace/out.txt").await;
    assert_eq!(std::fs::read_to_string(folder.join("out.txt")).unwrap().trim(), "written-in-the-vm");

    // A one-line server in the VM answers at 127.0.0.1 on this computer.
    let server = s.clone();
    let serving = tokio::spawn(async move {
        let _ =
            exec(&server, &[], &["/bin/sh".into(), "-c".into(), "printf 'HTTP/1.0 200 OK\\r\\n\\r\\nfrom the vm' | nc -l -p 8080 -q 1".into()], None, TIMEOUT)
                .await;
    });
    let mut body = String::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !body.contains("from the vm") && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Ok(mut stream) = tokio::net::TcpStream::connect(("127.0.0.1", host_port)).await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let _ = stream.write_all(b"GET / HTTP/1.0\r\n\r\n").await;
            let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut body)).await;
        }
    }
    assert!(body.contains("from the vm"), "{body:?}");
    serving.abort();

    // Closing the port stops it answering; the listener on this computer goes.
    close_port(&s, 8080);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!port_open(&s.id, 8080));
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", host_port)).await.is_err());

    remove(&dir, &s).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&folder);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform and the internet"]
async fn a_preset_installs_node_and_its_agent_through_the_proxy() {
    let Some(dir) = data_dir("preset").await else { return };
    let p = presets::preset("claude-code").unwrap();
    // A network that refuses registry.npmjs.org, as some company networks do, can name the registry
    // this computer's npm uses instead (`npm config get registry`), then any hosts it sends
    // downloads to, separated by spaces.
    let registry = std::env::var("QUAYSIDE_LIVE_NPM_REGISTRY").unwrap_or_default();
    let mut registry = registry.split_whitespace().map(str::to_string);
    let (registry, downloads): (Option<String>, Vec<String>) = (registry.next().filter(|r| r.starts_with("https://")), registry.collect());
    let s = made(&dir, "live-microvm-agent", |n| {
        let mut hosts: Vec<String> = p.hosts.iter().chain(presets::MICROVM_HOSTS).map(|h| h.to_string()).collect();
        let mut install = presets::microvm_install(p).unwrap();
        if let Some(registry) = &registry {
            hosts.extend(registry["https://".len()..].split(['/', ':']).next().map(str::to_string));
            hosts.extend(downloads.iter().cloned());
            install = format!("export npm_config_registry='{registry}'; {install}");
        }
        n.network = Network::Allow { hosts };
        n.preset = Some(p.id.into());
        n.install = Some(install);
    });
    let lines = Mutex::new(Vec::new());
    let progress = |step: sbx::Step| {
        if let Some(text) = step.text {
            lines.lock().unwrap().push(text);
        }
    };
    let started = sbx::start_on(None, &dir, &s, sbx::BY_YOU, &progress, &CancellationToken::new()).await.unwrap();
    assert_eq!(started.install_error, None, "{:?}", lines.lock().unwrap());
    let saved = sbx::load(&dir).into_iter().find(|x| x.id == s.id).unwrap();
    assert!(saved.installed_ms.is_some(), "the install is recorded");
    let (out, code) = run(&saved, "node --version && claude --version").await;
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("v{}", presets::MICROVM_NODE.0)), "{out}");
    remove(&dir, &s).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The budgets in docs/performance.md, "microVM sandboxes": the median cold boot, from starting
/// OpenVMM to the guest agent answering, and what an idle VM's process holds of this computer's
/// memory with a plain sandbox's 1 GB, with 2 GB and with an agent's 4 GB, the guest's RAM included.
const BOOT_BUDGET_MS: u64 = 1000;
const IDLE_BUDGET_1GB: u64 = 90 << 20;
const IDLE_BUDGET_2GB: u64 = 110 << 20;
const IDLE_BUDGET_4GB: u64 = 160 << 20;

/// Times nine boots of three plain VMs, then measures them idle, and a 2 GB and an agent's 4 GB one
/// alone, printing this computer's own CPU load beside the boots. A busy PC skews both, so the
/// budgets hold only with `QUAYSIDE_LIVE_BUDGETS` set.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform"]
async fn idle_microvms_boot_fast_and_take_little_of_this_computer() {
    let Some(dir) = data_dir("budget").await else { return };
    // A session's first start checks the runtime, and the first after an install makes a sandbox's
    // initramfs, which the data folder here doesn't have yet.
    for check in ["making a sandbox's initramfs", "once it's there"] {
        let at = Instant::now();
        release::verify(&dir).unwrap();
        eprintln!("checking the runtime, {check}: {} ms", at.elapsed().as_millis());
    }
    let mut boots = Vec::new();
    let mut made_ones = Vec::new();
    for i in 0..3 {
        let s = made(&dir, &format!("live-microvm-budget-{i}"), |_| {});
        // The first start makes the disk; boots are timed from the second.
        boot(&dir, &s).await;
        stop(&s).await.unwrap();
        made_ones.push(s);
    }
    let mut sized = Vec::new();
    for (mb, budget) in [(2048, IDLE_BUDGET_2GB), (4096, IDLE_BUDGET_4GB)] {
        let s = made(&dir, &format!("live-microvm-budget-{mb}"), |n| n.limits.memory_mb = Some(mb));
        boot(&dir, &s).await;
        stop(&s).await.unwrap();
        sized.push((s, mb, budget));
    }
    let load = system_times();
    for _ in 0..3 {
        for s in &made_ones {
            let took = boot(&dir, s).await;
            let booted = live(&s.id).unwrap().boot_ms;
            boots.push((took.as_millis() as u64, booted));
            stop(s).await.unwrap();
        }
    }
    let busy = busy_since(load);
    let mut to_agent: Vec<u64> = boots.iter().map(|b| b.1).collect();
    to_agent.sort_unstable();
    let mut whole: Vec<u64> = boots.iter().map(|b| b.0).collect();
    whole.sort_unstable();
    let median = to_agent[to_agent.len() / 2];
    eprintln!(
        "cold boot to the guest agent, ms: median {median} (min {}, max {}), with this computer's CPU {busy:.0}% busy",
        to_agent[0],
        to_agent[to_agent.len() - 1]
    );
    eprintln!("start to running, ms: median {} (min {}, max {})", whole[whole.len() / 2], whole[0], whole[whole.len() - 1]);
    // What a start takes besides the boot: its disk and proxy before it, and once the guest agent
    // answers, copying in the multiplexer and starting it.
    let mut besides: Vec<u64> = boots.iter().map(|b| b.0.saturating_sub(b.1)).collect();
    besides.sort_unstable();
    eprintln!("start to running besides the boot, ms: median {} (min {}, max {})", besides[besides.len() / 2], besides[0], besides[besides.len() - 1]);

    // Idle: three running, then what each VM process holds of this computer's memory.
    for s in &made_ones {
        boot(&dir, s).await;
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
    let limit = memory_mb(&Limits::default()) << 20;
    for s in &made_ones {
        let _ = sample(&s.id, limit);
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    let mut idle = Vec::new();
    for s in &made_ones {
        let pid = live(&s.id).unwrap().pid;
        let Some(Event::Sample { cpu_pct, .. }) = sample(&s.id, limit) else { panic!("no sample") };
        eprintln!("{}, {} MB: {}; CPU {cpu_pct}% idle", s.name, limit >> 20, held(pid));
        idle.push((vm::usage(pid).unwrap().1, memory_mb(&Limits::default()), IDLE_BUDGET_1GB));
    }
    // The guest's own account: when its kernel ran /init, the memory it set aside, and where what
    // it has used since went, the multiplexer's copy in /dev/shm included.
    let (guest, _) = run(&made_ones[0], "dmesg | grep -E 'Memory:|Run /init'; grep -E '^(MemTotal|MemFree|Cached|Shmem|AnonPages):' /proc/meminfo").await;
    eprintln!("{}", guest.trim());
    // What Quayside itself spends on them while they idle: each VM's driver and nothing else.
    let (cpu, from) = (own_cpu(), Instant::now());
    tokio::time::sleep(Duration::from_secs(15)).await;
    eprintln!("Quayside's own CPU with {} idle microVMs: {:.2}% of one core", made_ones.len(), share(own_cpu() - cpu, from.elapsed()));
    for s in &made_ones {
        remove(&dir, s).await.unwrap();
    }

    // 2 GB, still a choice, and an agent's 4 GB, which reaches past the 4 GB address, where Linux
    // would make a 64 MB bounce buffer: each alone.
    for (s, mb, budget) in &sized {
        boot(&dir, s).await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        let pid = live(&s.id).unwrap().pid;
        eprintln!("{}, {mb} MB: {}", s.name, held(pid));
        idle.push((vm::usage(pid).unwrap().1, *mb, *budget));
        remove(&dir, s).await.unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);

    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(median < BOOT_BUDGET_MS, "a cold boot's median took {median} ms; its budget is {BOOT_BUDGET_MS} ms");
        for (working, mb, budget) in idle {
            assert!(working < budget, "an idle {mb} MB microVM holds {} MB; its budget is {} MB", working >> 20, budget >> 20);
        }
    }
}

/// What a VM's process holds of this computer's memory, in words: its working set, and how much
/// of it is the guest's RAM, OpenVMM's program files, which every VM shares, and its own memory,
/// the private working set Task Manager shows.
fn held(pid: u32) -> String {
    let (_, working, private) = vm::usage(pid).unwrap();
    let (guest, files, own) = resident(pid);
    let mb = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    format!(
        "working set {:.1} MB: the guest's RAM {:.1} MB, OpenVMM's program files {:.1} MB, its own {:.1} MB (private working set {:.1} MB)",
        mb(working),
        mb(guest),
        mb(files),
        mb(own),
        mb(private)
    )
}

/// CPU time this process has used so far.
fn own_cpu() -> Duration {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: each pointer is to a FILETIME the call fills.
    assert!(unsafe { GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user) } != 0);
    let ticks = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100)
}

/// CPU time as a share of one core over `wall`, in percent.
fn share(cpu: Duration, wall: Duration) -> f64 {
    cpu.as_secs_f64() / wall.as_secs_f64() * 100.0
}

#[derive(Clone, Default)]
struct Collect(std::sync::Arc<Mutex<Vec<Event>>>);

impl sbx::recorder::Sink for Collect {
    fn batch(&mut self, _: &str, events: &[Event]) {
        self.0.lock().unwrap().extend_from_slice(events);
    }
}

/// CPU time the calling thread has used so far.
fn thread_cpu() -> Duration {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: each pointer is to a FILETIME the call fills.
    assert!(unsafe { GetThreadTimes(GetCurrentThread(), created, exited, kernel, user) } != 0);
    let ticks = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100)
}

/// The flight recorder's cost on a busy microVM, under the load `recorder_cpu` puts on an engine's
/// sandbox (docs/performance.md): four loops of requests, half of them refused, and files changing
/// in a writable folder, for a minute. Nothing outside Quayside follows a microVM, and the proxy's
/// own work is most of what Quayside spends on it, so the recording runs on a thread of its own,
/// every task of it, and its cost is that thread's CPU. The folder watcher's own thread isn't in
/// it. A busy PC skews it, so its 2% budget holds only with `QUAYSIDE_LIVE_BUDGETS` set.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform and the internet"]
async fn recording_a_busy_microvm_costs_little() {
    let Some(dir) = data_dir("recorder").await else { return };
    let folder = crate::live::temp_dir("microvm-busy");
    let s = made(&dir, "live-microvm-busy", |n| {
        n.network = Network::Allow { hosts: vec!["example.com".into()] };
        n.shares = vec![sbx::Share { host: folder.display().to_string(), target: "/work".into(), writable: true }];
    });
    boot(&dir, &s).await;
    let fetch = |url: &str| format!("busybox wget -q -T 10 -O /dev/null {url} 2>/dev/null");
    let busy = format!(
        "for n in 1 2 3 4; do (while true; do {}; {}; echo $n > /work/busy-$n; done) & done; wait",
        fetch("https://example.com/"),
        fetch("https://pypi.org/")
    );
    let load = {
        let s = s.clone();
        tokio::spawn(async move { exec(&s, &[], &["/bin/sh".into(), "-c".into(), busy], None, Duration::from_secs(600)).await })
    };
    tokio::time::sleep(Duration::from_secs(5)).await;

    let sink = Collect::default();
    let token = CancellationToken::new();
    let since = now_ms();
    let (cpu, from) = (own_cpu(), Instant::now());
    let recording = {
        let (s, sink, token) = (s.clone(), sink.clone(), token.clone());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let started = thread_cpu();
            runtime.block_on(sbx::recorder::record_on(sbx::recorder::Follow::MicroVm, s, 0, sink, token));
            thread_cpu() - started
        })
    };
    tokio::time::sleep(Duration::from_secs(60)).await;
    token.cancel();
    let recorder = tokio::task::spawn_blocking(move || recording.join().unwrap()).await.unwrap();
    let wall = from.elapsed();
    let process = share(own_cpu() - cpu, wall);
    load.abort();

    let events = sink.0.lock().unwrap().clone();
    let requests = events.iter().filter(|e| matches!(e, Event::Egress { .. }) && e.at_ms() >= since).count();
    let files: u32 = events.iter().map(|e| if let Event::Files { created, changed, .. } = e { created + changed } else { 0 }).sum();
    let cost = share(recorder, wall);
    let line = format!(
        "The flight recorder on a microVM followed {requests} requests ({:.0} a second) and {files} file changes in {:.0} s with {cost:.3}% of one core, {:.1} µs a request. Quayside's whole process, the proxy relaying those requests and the VM's driver included, used {process:.2}%.",
        requests as f64 / wall.as_secs_f64(),
        wall.as_secs_f64(),
        recorder.as_secs_f64() * 1e6 / requests.max(1) as f64,
    );
    {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
    }
    remove(&dir, &s).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&folder);
    assert!(requests >= 60, "the sandbox kept its proxy busy: {requests} requests");
    assert!(files > 0, "the recording saw the folder change");
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(cost < 2.0, "recording cost {cost:.2}% of one core; its budget is 2%");
    }
}

/// Boots two microVMs, prints their processes' ids and waits, for
/// `microvms_end_with_the_process_that_started_them` to end it. Does nothing run on its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: a helper that the next test runs in a process of its own"]
async fn two_microvms_in_a_process_to_end() {
    if std::env::var_os(HELPER).is_none() {
        return;
    }
    let Some(dir) = data_dir("orphans").await else { return };
    let mut pids = Vec::new();
    for name in ["live-microvm-orphan-a", "live-microvm-orphan-b"] {
        let s = made(&dir, name, |_| {});
        boot(&dir, &s).await;
        pids.push(live(&s.id).unwrap().pid);
    }
    {
        use std::io::Write;
        println!("PIDS {} {}", pids[0], pids[1]);
        let _ = std::io::stdout().flush();
    }
    tokio::time::sleep(Duration::from_secs(300)).await;
}

const HELPER: &str = "QUAYSIDE_LIVE_MICROVM_HELPER";

/// Every VM ends with the process that started it, however that ends: each sits in a job of its
/// own that closes with the process. One job for all of them took only the first VM, and the
/// rest outlived a crash.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows Hypervisor Platform"]
async fn microvms_end_with_the_process_that_started_them() {
    use std::io::BufRead;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let Some(dir) = data_dir("orphans-check").await else { return };
    let _ = std::fs::remove_dir_all(&dir);
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "sandbox::microvm::live::two_microvms_in_a_process_to_end", "--nocapture", "--test-threads=1"])
        .env(HELPER, "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let stdout = helper.stdout.take().unwrap();
    // libtest prints "test <name> ... " before the test runs, so its output joins that line.
    let pids = tokio::task::spawn_blocking(move || {
        std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.split_once("PIDS ").map(|(_, p)| p.split_whitespace().filter_map(|n| n.parse::<u32>().ok()).collect::<Vec<_>>()))
    })
    .await
    .unwrap()
    .expect("the helper started two microVMs");
    assert_eq!(pids.len(), 2);
    let helper_pid = helper.id();
    helper.kill().unwrap();
    let _ = helper.wait();
    for pid in pids {
        // SAFETY: plain Win32 calls; the handle is closed after.
        let ended = unsafe {
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            process.is_null() || {
                let ended = WaitForSingleObject(process, 15_000) == WAIT_OBJECT_0;
                CloseHandle(process);
                ended
            }
        };
        assert!(ended, "OpenVMM {pid} outlived the process that started it");
    }
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("quayside-live-microvm-orphans-{helper_pid}")));
}

// ───────────── Measuring ─────────────

/// Busy and total CPU time of this computer so far, in 100 ns ticks, over all its processors.
fn system_times() -> (u64, u64) {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 3];
    let [idle, kernel, user] = &mut t;
    // SAFETY: each pointer is to a FILETIME the call fills.
    assert!(unsafe { GetSystemTimes(idle, kernel, user) } != 0);
    let ticks = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let (idle, total) = (ticks(&t[0]), ticks(&t[1]) + ticks(&t[2]));
    (total - idle, total)
}

/// The share of this computer's CPU that was busy since `from`, in percent.
fn busy_since(from: (u64, u64)) -> f64 {
    let now = system_times();
    (now.0 - from.0) as f64 / (now.1 - from.1).max(1) as f64 * 100.0
}

/// A VM process's resident memory by kind, in bytes: the guest's RAM (shared pages of a section
/// no file backs), mapped files (OpenVMM's program and its DLLs), and its own private pages.
fn resident(pid: u32) -> (u64, u64, u64) {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{K32GetMappedFileNameW, K32QueryWorkingSet},
            Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
        },
    };
    // SAFETY: plain Win32 calls on a handle closed at the end; each buffer is the size it's said to be.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        assert!(!process.is_null(), "can't open OpenVMM {pid}");
        // The count of pages, then a word for each: its address from bit 12, and bit 8 if it's shareable.
        let mut buf: Vec<usize> = vec![0; 1 << 16];
        while K32QueryWorkingSet(process, buf.as_mut_ptr().cast(), (buf.len() * size_of::<usize>()) as u32) == 0 {
            let need = buf[0] + 4096;
            buf.resize(need.max(buf.len() * 2), 0);
        }
        let mut pages: Vec<usize> = buf[1..=buf[0]].to_vec();
        pages.sort_unstable_by_key(|page| page >> 12);
        let shared = |page: usize| page & 0x100 != 0;
        let (mut guest, mut files, mut private) = (0u64, 0u64, 0u64);
        let mut i = 0;
        while i < pages.len() {
            let mut j = i + 1;
            while j < pages.len() && pages[j] >> 12 == (pages[j - 1] >> 12) + 1 && shared(pages[j]) == shared(pages[i]) {
                j += 1;
            }
            let bytes = ((j - i) as u64) << 12;
            if !shared(pages[i]) {
                private += bytes;
            } else {
                let mut name = [0u16; 512];
                let address = ((pages[i] >> 12) << 12) as *const core::ffi::c_void;
                if K32GetMappedFileNameW(process, address, name.as_mut_ptr(), name.len() as u32) == 0 {
                    guest += bytes;
                } else {
                    files += bytes;
                }
            }
            i = j;
        }
        CloseHandle(process);
        (guest, files, private)
    }
}
