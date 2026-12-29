//! Live: a throwaway Alpine distro made from the pinned minirootfs, started and stopped,
//! snapshotted, restored in place and as a new distro, copied, kept to one snapshot and removed,
//! all through the Machines code. Ignored by default.
//!
//! ```text
//! cargo test --lib -- --ignored machines::live --test-threads=1 --nocapture
//! ```
//!
//! Every distro it makes is named `quayside-live-machine-<pid>…` and is unregistered at the end,
//! after a failure too. No other distro is touched, nothing runs `wsl --shutdown`, and nothing needs
//! an administrator. `QUAYSIDE_LIVE_STRICT=1` fails a run on a computer without WSL rather than
//! skipping it.

use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use super::{snapshots::Store, *};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PREFIX: &str = "quayside-live-machine-";

/// Where cargo builds, so the downloaded root file system is kept between runs.
fn target_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return dir.into();
    }
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "debug"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"))
}

/// The distros this test makes, unregistered when it ends however it ends.
struct Throwaways {
    wsl: PathBuf,
    names: Vec<String>,
    data: PathBuf,
}

impl Drop for Throwaways {
    fn drop(&mut self) {
        for name in self.names.iter().filter(|n| n.starts_with(PREFIX)) {
            let out = std::process::Command::new(&self.wsl).args(["--unregister", name]).creation_flags(CREATE_NO_WINDOW).output();
            eprintln!("unregistered {name}: {:?}", out.map(|o| o.status.code()));
        }
        // The download stays for the next run; what the distros and snapshots left goes.
        for dir in ["machines", "snapshots"] {
            let _ = std::fs::remove_dir_all(self.data.join(dir));
        }
        let _ = std::fs::remove_file(self.data.join(FILE));
    }
}

fn wsl_out(wsl: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new(wsl).args(args).env("WSL_UTF8", "1").creation_flags(CREATE_NO_WINDOW).output().unwrap();
    assert!(out.status.success(), "wsl {args:?} failed: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn mb_per_s(bytes: u64, ms: u64) -> f64 {
    bytes as f64 / 1e6 / (ms.max(1) as f64 / 1000.0)
}

fn print(report: &Report) {
    for s in &report.steps {
        eprintln!("  {:?} {}: {} ({:?} ms)", s.status, s.title, s.summary, s.elapsed_ms);
    }
    if let Some(v) = &report.verdict {
        eprintln!("  => {:?}: {}", v.status, v.summary);
    }
}

fn passed(report: &Report) {
    print(report);
    assert_eq!(report.verdict.as_ref().map(|v| v.status), Some(StepStatus::Pass));
    assert!(report.steps.iter().all(|s| matches!(s.status, StepStatus::Pass | StepStatus::Skip)), "{report:?}");
}

/// The run's report, or a panic that shows its last timeline first, so a failure names its step.
fn ok(result: EngineResult<Report>, reports: &Mutex<Vec<Report>>) -> Report {
    match result {
        Ok(report) => report,
        Err(e) => {
            if let Some(last) = reports.lock().unwrap().last() {
                print(last);
            }
            panic!("{e:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn throwaway_alpine_round_trip() {
    let Some(wsl) = crate::wsldoctor::wsl_exe() else {
        assert!(std::env::var("QUAYSIDE_LIVE_STRICT").is_err(), "WSL isn't installed here");
        eprintln!("WSL isn't installed here; skipped");
        return;
    };
    let data = target_dir().join("live-machines");
    std::fs::create_dir_all(&data).unwrap();
    let name = format!("{PREFIX}{}", std::process::id());
    let (copy, dup) = (format!("{name}-copy"), format!("{name}-dup"));
    let _guard = Throwaways { wsl: wsl.clone(), names: vec![name.clone(), copy.clone(), dup.clone()], data: data.clone() };
    let look = Look {
        data_dir: data.clone(),
        wsl: Some(wsl.clone()),
        podman: None,
        limactl: None,
        container: None,
        known: Known::default(),
        active: None,
        podman_machine: None,
        resting: None,
    };
    let reports = Mutex::new(Vec::<Report>::new());
    let send = |r: &Report| reports.lock().unwrap().push(r.clone());
    let token = CancellationToken::new();

    // Made from the pinned minirootfs, checked against its SHA-256, with a user of its own.
    let request = CreateRequest { provider: Provider::Wsl, image: catalog::ALPINE.into(), name: name.clone(), user: Some("live".into()), location: None };
    let plan = wsl::create_plan(&look, &request).await.unwrap();
    assert_eq!(plan.location.as_deref(), Some(look.machines_dir().join("wsl").join(&name).display().to_string().as_str()));
    let started = Instant::now();
    let made = ok(wsl::create(&look, &plan, &token, &send).await, &reports);
    passed(&made);
    eprintln!("created {name} in {} ms", started.elapsed().as_millis());
    assert_eq!(wsl_out(&wsl, &["-d", &name, "--exec", "id", "-un"]), "live", "it starts as the user Quayside made");
    assert!(wsl::create_plan(&look, &request).await.unwrap_err().to_string().contains("already has a distro"), "a name that's taken is refused");

    // Something to snapshot: a marker, and 96 MB of which a third doesn't compress.
    wsl_out(
        &wsl,
        &[
            "-d",
            &name,
            "-u",
            "root",
            "--exec",
            "sh",
            "-c",
            "echo one > /root/marker; dd if=/dev/urandom of=/root/noise bs=1M count=32 2>/dev/null; dd if=/dev/zero of=/root/zeros bs=1M count=64 2>/dev/null; sync",
        ],
    );

    // Listed with what Quayside knows of it, quickly, starting nothing.
    let mut times = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let overview = overview(&look).await;
        times.push(started.elapsed().as_millis() as u64);
        let m = overview.machines.iter().find(|m| m.name == name).expect("the new distro is listed");
        assert_eq!((m.owner, m.image.as_deref(), m.user.as_deref(), m.version), (Owner::You, Some(catalog::ALPINE), Some("live"), Some(2)));
        assert!(m.disk_bytes.unwrap_or(0) > 0, "its disk's size is read from the file");
    }
    times.sort_unstable();
    eprintln!("listing machines: median {} ms, slowest {} ms", times[2], times[4]);
    assert!(times[2] < 1500, "listing took {times:?} ms");

    // Stop and Start.
    act(&look, Provider::Wsl, &name, Action::Stop).await.unwrap();
    assert_eq!(find(&look, Provider::Wsl, &name).await.unwrap().state, MachineState::Stopped);
    let m = act(&look, Provider::Wsl, &name, Action::Start).await.unwrap();
    assert_eq!(m.state, MachineState::Running);

    // A snapshot, stopping it meanwhile and starting it again after.
    let m = find(&look, Provider::Wsl, &name).await.unwrap();
    let taken = ok(snapshots::take(&look, &m, Some("live".into()), true, snapshots::Reason::You, &token, &send).await, &reports);
    passed(&taken);
    let store = Store::load(&data);
    let first = store.of(&m.id).into_iter().next().expect("the snapshot is recorded");
    let file = snapshots::file_of(&look.snapshots_dir(), &first).unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().len(), first.bytes);
    assert!(first.tar_bytes.unwrap() > 96 << 20 && first.bytes < first.tar_bytes.unwrap() / 2, "{first:?}");
    assert_eq!((first.default_uid, first.version, first.note.as_deref()), (Some(1000), Some(2), Some("live")));
    eprintln!(
        "snapshot: {} MB into {} MB in {} ms, {:.0} MB/s",
        first.tar_bytes.unwrap() / 1_000_000,
        first.bytes / 1_000_000,
        first.took_ms.unwrap(),
        mb_per_s(first.tar_bytes.unwrap(), first.took_ms.unwrap())
    );
    assert_eq!(find(&look, Provider::Wsl, &name).await.unwrap().state, MachineState::Running, "it runs again after");

    // Restored in place, keeping what was there first.
    wsl_out(&wsl, &["-d", &name, "-u", "root", "--exec", "sh", "-c", "echo two > /root/marker"]);
    let m = find(&look, Provider::Wsl, &name).await.unwrap();
    let started = Instant::now();
    let back = ok(snapshots::restore(&look, &m, &first.id, RestoreMode::InPlace { keep_current: true }, &token, &send).await, &reports);
    passed(&back);
    let took = started.elapsed().as_millis() as u64;
    eprintln!("restore in place (with a snapshot of what was there): {took} ms");
    assert_eq!(wsl_out(&wsl, &["-d", &name, "-u", "root", "--exec", "cat", "/root/marker"]), "one");
    assert_eq!(wsl_out(&wsl, &["-d", &name, "--exec", "id", "-un"]), "live", "it starts as the snapshot's user again");
    let kept = Store::load(&data).of(&m.id);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].reason, snapshots::Reason::BeforeRestore);

    // Restored as a new distro.
    let started = Instant::now();
    let new = ok(snapshots::restore(&look, &m, &first.id, RestoreMode::New { name: copy.clone() }, &token, &send).await, &reports);
    passed(&new);
    let took = started.elapsed().as_millis() as u64;
    eprintln!("restore as new: {} MB in {took} ms, {:.0} MB/s", first.tar_bytes.unwrap() / 1_000_000, mb_per_s(first.tar_bytes.unwrap(), took));
    assert_eq!(wsl_out(&wsl, &["-d", &copy, "-u", "root", "--exec", "cat", "/root/marker"]), "one");
    assert_eq!(wsl_out(&wsl, &["-d", &copy, "--exec", "id", "-un"]), "live");

    // Copied, running.
    let m = find(&look, Provider::Wsl, &name).await.unwrap();
    let started = Instant::now();
    let copied = ok(wsl::duplicate(&look, &m, &dup, false, &token, &send).await, &reports);
    passed(&copied);
    eprintln!("duplicate: {} ms", started.elapsed().as_millis());
    assert_eq!(wsl_out(&wsl, &["-d", &dup, "-u", "root", "--exec", "cat", "/root/marker"]), "one");
    assert_eq!(Store::load(&data).made[&machine_id(Provider::Wsl, &dup)].from.as_deref(), Some(m.id.as_str()));

    // A cancelled snapshot leaves nothing behind.
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(snapshots::take(&look, &m, None, false, snapshots::Reason::You, &cancelled, &send).await, Err(EngineError::Cancelled)));
    assert_eq!(Store::load(&data).of(&m.id).len(), 2);

    // Keeping one drops the older snapshot and its file.
    snapshots::set_keep(&look, &m, 1).await.unwrap();
    let left = Store::load(&data).of(&m.id);
    assert_eq!(left.len(), 1);
    assert!(!file.exists(), "the dropped snapshot's file is gone");

    // Deleted, with its snapshots.
    for gone in [&dup, &copy] {
        delete(&look, Provider::Wsl, gone, false).await.unwrap();
    }
    delete(&look, Provider::Wsl, &name, true).await.unwrap();
    let lxss = crate::wsldoctor::inventory::lxss();
    assert!(lxss.distros.iter().all(|d| !d.name.starts_with(&name)), "every throwaway distro is gone");
    assert!(Store::load(&data).snapshots.is_empty());
    assert!(!look.machines_dir().join("wsl").join(&name).exists(), "the folder Quayside made goes with it");
    tokio::time::sleep(Duration::from_millis(100)).await;
}
