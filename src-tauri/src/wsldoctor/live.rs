//! Live: WSL disk and memory on a throwaway Alpine distro. Ignored by default.
//!
//! ```text
//! cargo test --lib -- --ignored wsldoctor::live --test-threads=1 --nocapture
//! ```
//!
//! Each test imports a pinned, checksummed Alpine minirootfs as `quayside-live-wsld-*` and
//! unregisters it at the end, after a failure too. Nothing else is changed: other distros and WSL
//! Containers' session are only read (their sizes, `df` and memory), WSL never shuts down and
//! nothing asks for an administrator. The administrator step of Compact Now is a stand-in that
//! checks the disk was let go of; `elevate`'s unit tests pin the commands it runs.

use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use tokio_util::sync::CancellationToken;

use super::{
    Look, Owner, Role,
    actions::{self, Action, Fut, Host, Real, Situation, Step},
    breakdown, inventory, measure,
};
use crate::{
    engine::{datadisk, error::EngineResult},
    locks::LockExt,
};

const ALPINE_URL: &str = "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz";
const ALPINE_SHA256: &str = "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MIB: u64 = 1 << 20;

fn work() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    target.join("live-wsl")
}

fn wsl_exe() -> PathBuf {
    super::wsl_exe().expect("WSL is needed for these tests")
}

/// Runs wsl.exe without a window, returning stdout, or panicking with what it said.
fn wsl(args: &[&str]) -> String {
    let out = std::process::Command::new(wsl_exe()).args(args).env("WSL_UTF8", "1").creation_flags(CREATE_NO_WINDOW).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "wsl {args:?} failed: {text}{}", String::from_utf8_lossy(&out.stderr));
    text
}

/// A distro made for one test, unregistered when it's dropped, with any data disk it attached.
struct Throwaway {
    name: String,
    dir: PathBuf,
    attached: Mutex<Vec<PathBuf>>,
}

impl Drop for Throwaway {
    fn drop(&mut self) {
        for disk in self.attached.lock_safe().drain(..) {
            let _ = std::process::Command::new(wsl_exe()).args(["--unmount", &disk.display().to_string()]).creation_flags(CREATE_NO_WINDOW).output();
        }
        let out = std::process::Command::new(wsl_exe()).args(["--unregister", &self.name]).creation_flags(CREATE_NO_WINDOW).output();
        eprintln!("unregistered {}: {:?}", self.name, out.map(|o| o.status));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn throwaway(test: &str) -> Throwaway {
    let work = work();
    std::fs::create_dir_all(&work).unwrap();
    let tarball = work.join("alpine-minirootfs-3.25.1-x86_64.tar.gz");
    if !tarball.exists() {
        let bytes = reqwest::get(ALPINE_URL).await.unwrap().error_for_status().unwrap().bytes().await.unwrap();
        std::fs::write(&tarball, &bytes).unwrap();
    }
    assert_eq!(crate::distros::changes::sha256_hex(&std::fs::read(&tarball).unwrap()), ALPINE_SHA256, "the Alpine minirootfs isn't the pinned one");
    let name = format!("quayside-live-wsld-{test}-{}", std::process::id());
    let dir = work.join(&name);
    let distro = Throwaway { name: name.clone(), dir: dir.clone(), attached: Mutex::new(Vec::new()) };
    wsl(&["--import", &name, &dir.display().to_string(), &tarball.display().to_string(), "--version", "2"]);
    distro
}

fn locked(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(path).is_err()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: imports a throwaway WSL distro"]
async fn breakdown_reads_a_throwaway_distro_within_its_budget() {
    let distro = throwaway("look").await;
    // Something written and deleted, so the disk holds more than its files.
    wsl(&["-d", &distro.name, "-u", "root", "--exec", "sh", "-c", "dd if=/dev/urandom of=/big bs=1M count=64 2>/dev/null && sync && rm /big && sync"]);
    let look = Look {
        wsl: super::wsl_exe(),
        wslc: super::wslc_exe(),
        known: inventory::Known::default(),
        wslconfig: std::env::temp_dir().join("quayside-live-no.wslconfig"),
        // Only the throwaway is looked inside; every other distro is only sized from outside.
        probe_only: Some(vec![distro.name.clone()]),
        disks_only: None,
    };
    // From outside first, as the page shows it at once: it starts no process.
    let started = Instant::now();
    let outside = breakdown(&look, false).await.unwrap();
    let quick = started.elapsed();
    let started = Instant::now();
    let b = breakdown(&look, true).await.unwrap();
    let took = started.elapsed();
    let again = breakdown(&look, false).await.unwrap();
    eprintln!(
        "breakdown: {} disks, {} VMs; from outside in {} ms, with the looks inside in {} ms",
        b.disks.len(),
        b.vms.len(),
        quick.as_millis(),
        took.as_millis()
    );
    for d in &b.disks {
        eprintln!("  {:<40} {:>8} MB on the drive, used {:?} MB, running {}", d.id, d.on_disk_bytes / MIB, d.used_bytes.map(|u| u / MIB), d.running);
    }
    assert!(quick.as_millis() < 2000, "the breakdown shows within 2 s; it took {} ms", quick.as_millis());
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(took.as_millis() < 2000, "on a quiet PC the looks inside finish within 2 s too; they took {} ms", took.as_millis());
    }
    assert_eq!(outside.disks.len(), b.disks.len(), "the quick look lists every disk");
    assert!(!outside.inside && b.inside && outside.vms.iter().all(|v| v.inside.is_none()), "the quick look goes inside nothing");
    let again_mine = again.disks.iter().find(|d| d.distro.as_deref() == Some(distro.name.as_str())).unwrap();
    assert!(again_mine.running && again_mine.used_bytes.is_some(), "a quick look after one inside keeps what it read");
    let mine = b.disks.iter().find(|d| d.distro.as_deref() == Some(distro.name.as_str())).expect("the throwaway's disk is listed");
    assert_eq!((mine.owner, mine.role, mine.managed, mine.running), (Owner::Distro, Role::System, false, true));
    assert!(mine.used_bytes.is_some_and(|u| u > 0), "df ran inside it");
    assert!(mine.on_disk_bytes >= 64 * MIB, "the deleted file's blocks are still in the file: {} MB", mine.on_disk_bytes / MIB);
    assert!(!mine.compact.available && !mine.manual.is_empty(), "your own distro gets the steps to run, not a button");
    let vm = b.vms.iter().find(|v| v.id == "wsl").expect("the WSL VM");
    assert!(vm.held_bytes.is_some_and(|h| h > 0), "vmmemWSL's working set reads without an administrator");
    let row = vm.distros.iter().find(|d| d.name == distro.name).expect("the throwaway runs in it");
    assert!(row.used_bytes.is_some_and(|u| u > 0), "its own memory, from its cgroup");
    assert!(vm.inside.is_some(), "the VM's memory, from /proc/meminfo");
    let others_probed = vm.distros.iter().filter(|d| d.name != distro.name && d.used_bytes.is_some()).count();
    assert_eq!(others_probed, 0, "no other distro was looked inside");
}

/// A host that runs everything for real except the administrator step, which only checks the disk
/// is free, as `Optimize-VHD` and diskpart need it.
struct NoAdmin {
    real: Real,
    distro: String,
    disk: PathBuf,
    free_when_compacting: Mutex<Option<bool>>,
    log: Mutex<Vec<String>>,
}

impl Host for NoAdmin {
    fn step<'a>(&'a self, step: &'a Step) -> Fut<'a, EngineResult<Option<String>>> {
        Box::pin(async move {
            self.log.lock_safe().push(format!("{step:?}"));
            match step {
                Step::Approve(_) => Ok(None),
                Step::Compact => {
                    *self.free_when_compacting.lock_safe() = Some(!locked(&self.disk));
                    Ok(None)
                }
                // The throwaway has no Docker Engine to start: putting its data disk back is the test.
                Step::StartDocker(d) if *d == self.distro => datadisk::attach_for(d).await.map(|()| None),
                _ => self.real.step(step).await,
            }
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: imports a throwaway WSL distro and attaches a data disk to it"]
async fn compacting_a_data_disk_lets_go_of_it_without_stopping_wsl() {
    let distro = throwaway("compact").await;
    let wsl_path = wsl_exe();
    let disk = distro.dir.join(datadisk::FILE_NAME);
    datadisk::create_vhdx(&disk, 2 << 30).unwrap();
    let before = wsl(&["-d", &distro.name, "-u", "root", "--exec", "ls", "/sys/block"]);
    wsl(&["--mount", "--vhd", &disk.display().to_string(), "--bare"]);
    distro.attached.lock_safe().push(disk.clone());
    let after = wsl(&["-d", &distro.name, "-u", "root", "--exec", "ls", "/sys/block"]);
    let added = datadisk::added_disk(&datadisk::disks(&before), &datadisk::disks(&after)).expect("one new disk");
    // WSL's system distro has mkfs.ext4; the Alpine throwaway doesn't.
    wsl(&["--system", "-d", &distro.name, "-u", "root", "--exec", "mkfs.ext4", "-q", "-F", &format!("/dev/{added}")]);
    let uuid = wsl(&["--system", "-d", &distro.name, "-u", "root", "--exec", "blkid", "-s", "UUID", "-o", "value", &format!("/dev/{added}")]);
    // Mounted and described the way Quayside sets up an engine's data disk, then filled and emptied.
    let conf = datadisk::Conf { uuid: uuid.trim().to_string(), vhdx: disk.clone(), dirs: vec!["/var/lib/quayside-live".into()] };
    let setup = format!(
        "mkdir -p /etc/quayside /mnt/quayside-data && printf '%s' \"$1\" > {} && mount /dev/{added} /mnt/quayside-data && dd if=/dev/urandom of=/mnt/quayside-data/big bs=1M count=128 2>/dev/null && sync && rm /mnt/quayside-data/big && sync",
        datadisk::CONF
    );
    wsl(&["-d", &distro.name, "-u", "root", "--exec", "sh", "-c", &setup, "sh", &conf.render()]);
    let grown = measure::file_size(&disk).unwrap().on_disk;
    eprintln!("data disk: {} MB on the drive after writing and deleting 128 MB", grown / MIB);
    assert!(grown >= 128 * MIB);

    // Compact Now's plan for an engine's data disk, with the throwaway as its distro.
    let as_engine = super::Disk {
        id: "docker:data".into(),
        owner: Owner::Docker,
        role: Role::Data,
        label: "Docker Engine".into(),
        distro: Some(distro.name.clone()),
        path: disk.display().to_string(),
        on_disk_bytes: grown,
        length_bytes: grown,
        sparse: false,
        running: true,
        used_bytes: Some(0),
        limit_bytes: None,
        used_at_ms: None,
        reclaimable_bytes: None,
        managed: true,
        compact: super::Ability::yes(),
        make_sparse: super::Ability::no("data disk"),
        manual: Vec::new(),
    };
    let at = Situation { running: super::running(&wsl_path).await, sessions: Vec::new(), docker: Some(distro.name.clone()), tool: "Optimize-VHD".into() };
    assert!(!at.running.is_empty());
    let steps = actions::steps(&as_engine, Action::Compact, &at).unwrap();
    assert!(!steps.iter().any(|s| matches!(s, Step::Shutdown(_))), "a data disk is let go of without shutting WSL down");
    let token = CancellationToken::new();
    let said: Arc<Mutex<Vec<String>>> = Arc::default();
    let log: Arc<dyn Fn(String) + Send + Sync> = {
        let said = said.clone();
        Arc::new(move |line: String| said.lock_safe().push(line))
    };
    let host = Arc::new(NoAdmin {
        real: Real::new(wsl_path.clone(), std::env::temp_dir(), distro.dir.join("markers"), token.clone(), log.clone()),
        distro: distro.name.clone(),
        disk: disk.clone(),
        free_when_compacting: Mutex::new(None),
        log: Mutex::new(Vec::new()),
    });
    let started = Instant::now();
    let result = actions::execute(host.clone(), &steps, log.as_ref(), &token).await;
    eprintln!("ran {:?} in {} ms", host.log.lock_safe(), started.elapsed().as_millis());
    result.unwrap();
    assert_eq!(*host.free_when_compacting.lock_safe(), Some(true), "WSL let go of the data disk before the administrator step");
    assert!(locked(&disk), "it's attached again after");
    let running_now = super::running(&wsl_path).await;
    for other in at.running.iter().filter(|d| **d != distro.name) {
        assert!(running_now.contains(other), "{other} kept running");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: imports a throwaway WSL distro"]
async fn make_sparse_reports_what_wsl_answers() {
    let distro = throwaway("sparse").await;
    wsl(&["-d", &distro.name, "--exec", "true"]);
    wsl(&["--terminate", &distro.name]);
    let disk = distro.dir.join("ext4.vhdx");
    let token = CancellationToken::new();
    let real = Real::new(wsl_exe(), std::env::temp_dir(), distro.dir.join("markers"), token, Arc::new(|_| {}));
    // Without shutting WSL down, as Make Sparse's plan would first.
    let others = super::running(&wsl_exe()).await;
    match real.step(&Step::SetSparse(distro.name.clone())).await {
        Ok(note) => {
            eprintln!("WSL made it sparse: {note:?}");
            assert!(measure::file_size(&disk).unwrap().sparse, "the file is sparse now");
        }
        Err(e) => {
            eprintln!("WSL said: {e}\n{:?}", e.detail());
            assert!(!others.is_empty(), "with nothing running, WSL had no reason to hold the disk");
            assert!(e.to_string().starts_with(&format!("WSL still has {}'s disk open", distro.name)), "{e}");
            assert!(!measure::file_size(&disk).unwrap().sparse);
        }
    }
}
