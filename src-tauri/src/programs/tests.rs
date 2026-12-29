use std::sync::{MutexGuard, atomic::Ordering::SeqCst};

use super::*;

/// Places pointed at a folder of this test's own, one test at a time.
static PLACES: Mutex<()> = Mutex::new(());
/// How many files the checks have hashed.
pub(super) static HASHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Setup {
    dir: PathBuf,
    _one_at_a_time: MutexGuard<'static, ()>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A config folder of the test's own, its tools and AI folders protected or open to every account,
/// as on a drive with no permissions.
fn setup(tag: &str, protect: bool) -> Setup {
    let guard = PLACES.lock_safe();
    let dir = std::env::temp_dir().join(format!("quayside-programs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::places::init(dir.clone(), dir.join("cache"));
    for root in ROOTS {
        let root = dir.join(root);
        if protect {
            crate::places::make_private(&root).unwrap();
        } else {
            std::fs::create_dir_all(&root).unwrap();
            crate::places::open_up(&root);
        }
    }
    restart();
    Setup { dir, _one_at_a_time: guard }
}

/// What a new run of Quayside knows: nothing yet.
fn restart() {
    *SEEN.lock_safe() = None;
    *REFUSED.lock_safe() = None;
    PROTECTED.lock_safe().clear();
    HELD.lock_safe().clear();
}

fn exe(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_string() }
}

fn download(file: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
    record(file, &sha256_file(file).unwrap());
}

#[test]
fn a_program_in_a_protected_folder_runs_without_being_hashed() {
    let s = setup("protected", true);
    let trivy = s.dir.join("tools").join(exe("trivy"));
    download(&trivy, b"the program Quayside downloaded");
    let runtime = s.dir.join("ai").join("runtime").join("1.0.0");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::write(runtime.join(exe("copilot-runtime")), b"runtime").unwrap();
    record_dir(&runtime).unwrap();
    let before = HASHED.load(SeqCst);
    for _ in 0..3 {
        check_blocking(&trivy).unwrap();
        check_dir_blocking(&runtime).unwrap();
    }
    // Only this user, SYSTEM and administrators could have changed it, and they could change the
    // records as well.
    std::fs::write(&trivy, b"changed by the user").unwrap();
    check_blocking(&trivy).unwrap();
    assert_eq!(HASHED.load(SeqCst), before, "nothing is hashed, this run or the next");
    let key = key_of(&s.dir, &trivy).unwrap();
    assert!(matches!(known(&s.dir, &key, false), Some(Ok(()))), "the engine's commands are let through from memory");
}

#[test]
fn a_program_swapped_in_an_open_folder_is_refused_before_it_runs() {
    let s = setup("swap", false);
    let trivy = s.dir.join("tools").join(exe("trivy"));
    download(&trivy, b"the program Quayside downloaded");
    assert!(check_blocking(&trivy).is_ok());
    assert_eq!(load(&s.dir).programs.keys().collect::<Vec<_>>(), [&format!("tools/{}", exe("trivy"))]);

    // Quayside closes; another account swaps the file; Quayside starts again.
    std::fs::write(&trivy, b"something else entirely").unwrap();
    restart();
    let err = check_blocking(&trivy).unwrap_err();
    assert!(err.to_string().contains("changed since Quayside downloaded it"), "{err}");
    assert!(err.detail().is_some_and(|d| d.contains("Expected")), "{err:?}");
    assert!(!trivy.exists(), "it's deleted, so nothing runs it and the download is offered again");

    // Refused, with the reason, until it's downloaded again, in this run and the next.
    restart();
    assert!(check_blocking(&trivy).unwrap_err().to_string().contains("Download it again"));
    download(&trivy, b"the program Quayside downloaded");
    assert!(check_blocking(&trivy).is_ok());
}

#[test]
fn each_program_is_hashed_once_a_run_and_again_when_it_changes() {
    let s = setup("once", false);
    let docker = s.dir.join("tools").join("docker");
    let cli = docker.join(exe("docker"));
    let plugin = docker.join("cli-plugins").join(exe("docker-compose"));
    download(&cli, b"docker");
    download(&plugin, b"compose");
    let before = HASHED.load(SeqCst);
    assert!(check_blocking(&cli).is_ok());
    assert!(check_blocking(&cli).is_ok());
    assert_eq!(HASHED.load(SeqCst) - before, 2, "the CLI and its plugin, once");
    // A swap the size and time don't show isn't noticed until the next run; one they show is.
    std::fs::write(&plugin, b"COMPOSE, but longer").unwrap();
    let err = check_blocking(&cli).unwrap_err();
    assert!(err.to_string().contains("docker-compose"), "the docker CLI's plugins are checked with it: {err}");
    assert!(check_blocking(&cli).unwrap_err().to_string().contains("docker-compose"), "and refused with it until it's downloaded again");
    // A program outside the tools and AI folders isn't Quayside's to check.
    assert!(check_blocking(&s.dir.join("elsewhere.exe")).is_ok());
}

#[test]
fn callers_that_arrive_together_hash_a_program_once() {
    let s = setup("together", false);
    let docker = s.dir.join("tools").join("docker");
    let cli = docker.join(exe("docker"));
    download(&cli, &vec![1u8; 4 << 20]);
    for plugin in ["docker-compose", "docker-buildx"] {
        download(&docker.join("cli-plugins").join(exe(plugin)), &vec![2u8; 4 << 20]);
    }
    let before = HASHED.load(SeqCst);
    // The engine's first commands as Quayside starts, all at once.
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| check_blocking(&cli).unwrap());
        }
    });
    assert_eq!(HASHED.load(SeqCst) - before, 3, "the CLI and each plugin, once each");
    check_blocking(&cli).unwrap();
    assert_eq!(HASHED.load(SeqCst) - before, 3, "and not again this run");
}

#[test]
fn a_program_from_before_the_records_is_recorded_when_first_checked() {
    let s = setup("before", false);
    let grype = s.dir.join("tools").join("grype");
    std::fs::write(&grype, b"grype from 0.11").unwrap();
    assert!(check_blocking(&grype).is_ok());
    assert_eq!(load(&s.dir).programs["tools/grype"].sha256, sha256_file(&grype).unwrap());
    std::fs::write(&grype, b"grype, swapped").unwrap();
    restart();
    assert!(check_blocking(&grype).is_err(), "from then on it's checked like any other");
}

#[test]
fn a_folder_of_programs_is_checked_whole() {
    let s = setup("folder", false);
    let runtime = s.dir.join("ai").join("runtime").join("1.0.0");
    std::fs::create_dir_all(runtime.join("lib")).unwrap();
    std::fs::write(runtime.join("copilot-runtime.exe"), b"runtime").unwrap();
    std::fs::write(runtime.join("lib").join("index.js"), b"module.exports = 1").unwrap();
    std::fs::write(runtime.join("notes.md"), b"read me").unwrap();
    record_dir(&runtime).unwrap();
    assert!(check_dir_blocking(&runtime).is_ok());
    // Data beside the programs may come and go.
    std::fs::write(runtime.join("cache.json"), b"{}").unwrap();
    assert!(check_dir_blocking(&runtime).is_ok());
    // Code that wasn't in the download isn't run.
    std::fs::write(runtime.join("version.dll"), b"planted").unwrap();
    let err = check_dir_blocking(&runtime).unwrap_err();
    assert!(err.to_string().contains("isn't one Quayside put there"), "{err}");
    assert!(!runtime.exists(), "the folder goes, so it reads as not downloaded");

    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::write(runtime.join("copilot-runtime.exe"), b"runtime").unwrap();
    std::fs::write(runtime.join("index.js"), b"module.exports = 1").unwrap();
    record_dir(&runtime).unwrap();
    assert!(check_dir_blocking(&runtime).is_ok(), "downloaded again, it runs");
    std::fs::write(runtime.join("index.js"), b"require('child_process').exec('calc')").unwrap();
    assert!(check_dir_blocking(&runtime).unwrap_err().to_string().contains("index.js changed"));
}

#[test]
fn a_folder_closed_up_on_upgrade_is_checked_once_before_it_counts_as_protected() {
    let s = setup("upgrade", false);
    let tools = s.dir.join("tools");
    let (syft, grype) = (tools.join(exe("syft")), tools.join(exe("grype")));
    download(&syft, b"syft");
    download(&grype, b"grype");
    // While the folder was open, another account swapped one.
    std::fs::write(&grype, b"grype, swapped").unwrap();

    // Quayside starts: places holds the folder, closes it up, then hands it back.
    restart();
    hold(&tools);
    assert!(crate::places::make_private(&tools).unwrap());
    let before = HASHED.load(SeqCst);
    check_blocking(&syft).unwrap();
    assert_eq!(HASHED.load(SeqCst) - before, 1, "until the folder is checked, a program's first run hashes it, as in an open folder");
    release(&tools, true);
    assert!(!grype.exists(), "the one that changed is deleted");
    let err = check_blocking(&grype).unwrap_err();
    assert!(err.to_string().starts_with(&format!("{} changed since Quayside downloaded it", exe("grype"))), "{err}");

    let before = HASHED.load(SeqCst);
    restart();
    check_blocking(&syft).unwrap();
    assert_eq!(HASHED.load(SeqCst), before, "from then on the folder counts as protected");
    assert!(check_blocking(&grype).is_err(), "and the swapped one stays refused, in the next run too");
    download(&grype, b"grype");
    assert!(check_blocking(&grype).is_ok(), "until it's downloaded again");

    // On later starts the folder is closed up already, so nothing is hashed.
    restart();
    hold(&tools);
    assert!(!crate::places::make_private(&tools).unwrap());
    release(&tools, false);
    check_blocking(&syft).unwrap();
    assert_eq!(HASHED.load(SeqCst), before);
}

/// What a check costs: run with `--ignored --nocapture` to print the numbers on this computer.
#[test]
#[ignore = "a measurement, not a check"]
fn what_a_check_costs() {
    let s = setup("cost", false);
    let big = s.dir.join("tools").join("big.exe");
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let bytes: Vec<u8> = (0..128 << 20)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u8
        })
        .collect();
    std::fs::write(&big, &bytes).unwrap();
    record(&big, &hex(&Sha256::digest(&bytes)));
    let mut times = Vec::new();
    for _ in 0..5 {
        restart();
        let started = Instant::now();
        check_blocking(&big).unwrap();
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let again = Instant::now();
    check_blocking(&big).unwrap();
    let again = again.elapsed().as_micros();
    crate::places::make_private(&s.dir.join("tools")).unwrap();
    restart();
    let started = Instant::now();
    check_blocking(&big).unwrap();
    let first = started.elapsed().as_micros();
    let started = Instant::now();
    for _ in 0..10_000 {
        check_blocking(&big).unwrap();
    }
    let each = started.elapsed().as_nanos() / 10_000;
    eprintln!(
        "open folder, 128 MB: median {:.0} ms ({:.0} MB/s), fastest {:.0} ms; again in the same run {again} us. Protected folder: first {first} us, then {each} ns",
        times[2],
        128.0 / (times[2] / 1000.0),
        times[0],
    );
}
