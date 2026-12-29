//! Live checks against Quayside's own Windows engine, ignored by default:
//!
//! ```text
//! cargo test --lib -- --ignored ::windows --test-threads=1
//! ```
//!
//! They use `quayside-windows-engine` on `\\.\pipe\quayside_windows_engine`, never Docker
//! Desktop's `docker_engine`, and need the `windows-containers` flag (Settings > Labs, or
//! `QUAYSIDE_FEATURES=windows-containers`). With `QUAYSIDE_LIVE_WINDOWS_SETUP=1` the first test to
//! run sets the engine up the way the app's Set Up button does, which asks Windows for
//! administrator rights: GitHub's `windows-latest` runner (`live.yml`, engine `windows`) gives them
//! without a prompt. Elsewhere they skip until you've set up Windows containers in Quayside.
//! `removes_the_engine_and_its_data` runs on its own, last, with `QUAYSIDE_LIVE_WINDOWS_REMOVE=1`.

use std::time::{Duration, Instant};

use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use super::{
    host::{self, FeatureState, HostFacts},
    images::{self, Fit},
    setup::{self, Lamp, StepId, Verdict},
    *,
};
use crate::engine::{Backend, Isolation, ObjectType, PULL_TIMEOUT, RunSpec, VolumeSpec};

static ENGINE: OnceCell<Option<Backend>> = OnceCell::const_new();

fn strict() -> bool {
    std::env::var_os("QUAYSIDE_LIVE_STRICT").is_some()
}

/// Skips, or fails under `QUAYSIDE_LIVE_STRICT`.
fn skip(why: &str) -> Option<Backend> {
    assert!(!strict(), "{why}");
    eprintln!("skipped: {why}");
    None
}

/// Quayside's Windows engine, set up (only with `QUAYSIDE_LIVE_WINDOWS_SETUP=1`) and started as the
/// app does, or None when a test should skip.
pub(crate) async fn engine() -> Option<Backend> {
    ENGINE.get_or_init(prepare).await.clone()
}

async fn prepare() -> Option<Backend> {
    if !cfg!(windows) {
        return skip("Windows containers run only on Windows");
    }
    if !listed() {
        return skip("turn on Windows containers in Settings > Labs, or set QUAYSIDE_FEATURES=windows-containers");
    }
    let dir = crate::home::dir().expect("a data folder");
    set_data_dir(dir.clone());
    let mut detection = detect().await;
    if matches!(detection.state, EngineState::SetupRequired { .. }) {
        if std::env::var_os("QUAYSIDE_LIVE_WINDOWS_SETUP").is_none() {
            return skip("Windows containers aren't set up here. Set them up in Quayside, or set QUAYSIDE_LIVE_WINDOWS_SETUP=1 to let this test do it");
        }
        let started = Instant::now();
        let status = setup::run_setup(&dir, "live-setup", false, &CancellationToken::new(), &mut |p| eprintln!("  setup: {}", p.line)).await;
        let status = status.expect("Set Up finishes");
        eprintln!("set up in {:.1} s: {:?}", started.elapsed().as_secs_f64(), status.verdict);
        if status.verdict == Verdict::Restart {
            return skip("Windows has to restart to finish turning on its Containers feature");
        }
        detection = detect().await;
    }
    if matches!(detection.state, EngineState::Stopped { .. }) {
        let started = Instant::now();
        start().await.expect("the service starts");
        eprintln!("started the service in {} ms", started.elapsed().as_millis());
        detection = detect().await;
    }
    assert!(detection.state.is_ready(), "Windows containers aren't ready: {:?}", detection.state);
    let backend = detection.backend().expect("a ready engine has a CLI");
    eprintln!("Windows containers via {} {}", backend.exe.display(), backend.prefix.join(" "));
    Some(backend)
}

/// Nano Server built for this PC's Windows, which runs with process isolation.
fn nanoserver(h: &HostFacts) -> Option<String> {
    let tag = match h.build {
        b if b >= 26100 => "ltsc2025",
        b if b == 20348 || b >= 22000 => "ltsc2022",
        17763 => "1809",
        _ => return None,
    };
    let image = format!("mcr.microsoft.com/windows/nanoserver:{tag}");
    let build = images::build_from_tag(tag);
    assert_eq!(images::fit(h, "windows", None, build).0, Fit::Process, "{image} on build {}", h.build);
    Some(image)
}

async fn pulled(b: &Backend, image: &str) {
    if b.inspect(ObjectType::Image, image).await.is_ok() {
        return;
    }
    let started = Instant::now();
    b.run(strings(&["pull", image]), PULL_TIMEOUT).await.unwrap_or_else(|e| panic!("pull {image}: {e:?}"));
    eprintln!("pulled {image} in {:.1} s", started.elapsed().as_secs_f64());
}

/// Runs each `docker` command when it drops, however the test ends: a container a failed test
/// leaves running would keep Resource saver's test from resting the engine.
struct Afterwards(Backend, Vec<Vec<&'static str>>);

impl Drop for Afterwards {
    fn drop(&mut self) {
        for args in &self.1 {
            let _ = std::process::Command::new(&self.0.exe).args(&self.0.prefix).args(args).output();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside"]
async fn the_timeline_reads_ready_on_its_own_pipe() {
    let Some(b) = engine().await else { return };
    let started = Instant::now();
    let status = setup::status(true).await.unwrap();
    eprintln!("the setup page's status, probe included, took {} ms", started.elapsed().as_millis());
    assert!(matches!(status.verdict, Verdict::Ready { .. }), "{:?}", status.verdict);
    for step in status.steps.iter().filter(|s| s.id != StepId::Hyperv) {
        assert_eq!(step.lamp, Lamp::Ok, "{}: {}", step.title, step.result);
    }
    assert_eq!(pipe().await, Pipe::Open, "this account may use the engine's pipe, served by the service as SYSTEM");
    assert!(service_pid().is_some(), "the service manager names the service's process");
    // The Docker API endpoint's route checks each connection, and the service passes.
    let route = crate::dockerapi::upstream::route_for(&b).await.unwrap();
    let connected = crate::dockerapi::upstream::connect(&route).await;
    assert!(connected.is_ok(), "the real service passes the pipe check: {:?}", connected.err());
    let os = b.run(strings(&["version", "--format", "{{.Server.Os}}"]), Duration::from_secs(30)).await.unwrap();
    assert_eq!(os.trim(), "windows");
    let started = Instant::now();
    assert!(detect().await.state.is_ready());
    eprintln!("detection took {} ms", started.elapsed().as_millis());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside"]
async fn runs_nano_server_with_process_isolation() {
    let Some(b) = engine().await else { return };
    let facts = host::facts();
    let Some(image) = nanoserver(&facts) else {
        eprintln!("skipped: Microsoft publishes no Nano Server for build {}", facts.build);
        return;
    };
    pulled(&b, &image).await;
    let name = "quayside-live-windows-ping";
    let volume = "quayside-live-windows-data";
    let _after = Afterwards(b.clone(), vec![vec!["rm", "-f", name], vec!["volume", "rm", "-f", volume]]);
    let _ = b.remove(ObjectType::Container, name, true).await;
    let spec = RunSpec {
        name: Some(name.into()),
        image: image.clone(),
        command: Some("ping -t localhost".into()),
        isolation: Some(Isolation::Process),
        volumes: vec![VolumeSpec { source: volume.into(), target: r"C:\data".into(), read_only: false }],
        ..RunSpec::default()
    };
    let started = Instant::now();
    let id = b.run_container(&spec).await.unwrap();
    eprintln!("started {name} in {} ms", started.elapsed().as_millis());

    let inspect = b.inspect(ObjectType::Container, &id).await.unwrap();
    assert_eq!(inspect["HostConfig"]["Isolation"].as_str(), Some("process"), "{}", inspect["HostConfig"]);
    // Nano Server runs commands as ContainerUser, which may not write to a volume's folder.
    let wrote = b
        .run(
            strings(&["exec", "-u", "ContainerAdministrator", name, "cmd", "/c", r"echo hello> C:\data\hello.txt && type C:\data\hello.txt"]),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    assert!(wrote.contains("hello"), "{wrote}");

    let image_id = b.inspect(ObjectType::Image, &image).await.unwrap()["Id"].as_str().unwrap().to_string();
    let read = images::images_os(&b, &facts, std::slice::from_ref(&image_id)).await.unwrap();
    assert_eq!(read[&image_id].fit, Fit::Process, "{:?}", read[&image_id]);

    // Energy estimates count the engine and what each container runs, found under its agent.
    let procs = tokio::task::spawn_blocking(crate::energy::probe::look).await.unwrap().procs;
    let ours = |stem: &str| procs.iter().any(|p| p.name.to_ascii_lowercase().starts_with(stem) && p.engines == [EngineKind::WindowsContainers]);
    assert!(ours("dockerd"), "{procs:?}");
    assert!(ours("cexecsvc") && ours("ping"), "a process-isolated container's processes sit on Windows itself: {procs:?}");

    let logs = b.run(strings(&["logs", "--tail", "5", name]), Duration::from_secs(30)).await.unwrap();
    assert!(logs.contains("::1") || logs.contains("127.0.0.1") || logs.to_lowercase().contains("reply"), "{logs}");
    b.remove(ObjectType::Container, name, true).await.unwrap();
    let _ = b.remove(ObjectType::Volume, volume, true).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside"]
async fn makes_nat_networks() {
    let Some(b) = engine().await else { return };
    use crate::engine::networks::{NetworkSpec, args_create, check};
    let name = "quayside-live-windows-net";
    let _after = Afterwards(b.clone(), vec![vec!["network", "rm", name]]);
    let _ = b.remove(ObjectType::Network, name, true).await;
    let checked = check(&NetworkSpec { name: name.into(), ..NetworkSpec::default() }, EngineKind::WindowsContainers).unwrap();
    b.run(args_create(EngineKind::WindowsContainers, &checked), Duration::from_secs(120)).await.unwrap();
    let driver = b.run(strings(&["network", "inspect", "--format", "{{.Driver}}", name]), Duration::from_secs(30)).await.unwrap();
    assert_eq!(driver.trim(), "nat");
    b.remove(ObjectType::Network, name, true).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside"]
async fn finds_containers_by_name_on_a_network_of_their_own() {
    let Some(b) = engine().await else { return };
    let facts = host::facts();
    let Some(image) = nanoserver(&facts) else { return };
    pulled(&b, &image).await;
    use crate::engine::networks::{NetworkSpec, args_create, check};
    let (network, server, client) = ("quayside-live-windows-dns", "quayside-live-windows-server", "quayside-live-windows-client");
    let _after = Afterwards(b.clone(), vec![vec!["rm", "-f", server], vec!["rm", "-f", client], vec!["network", "rm", network]]);
    for container in [server, client] {
        let _ = b.remove(ObjectType::Container, container, true).await;
    }
    let _ = b.remove(ObjectType::Network, network, true).await;
    let checked = check(&NetworkSpec { name: network.into(), ..NetworkSpec::default() }, EngineKind::WindowsContainers).unwrap();
    b.run(args_create(EngineKind::WindowsContainers, &checked), Duration::from_secs(120)).await.unwrap();
    for container in [server, client] {
        let spec = RunSpec {
            name: Some(container.into()),
            image: image.clone(),
            command: Some("ping -t localhost".into()),
            network: Some(network.into()),
            isolation: Some(Isolation::Process),
            ..RunSpec::default()
        };
        b.run_container(&spec).await.unwrap();
    }
    // ping looks the name up first, and says where it's pinging even when nothing answers.
    let started = Instant::now();
    let pinged = b.run(strings(&["exec", client, "cmd", "/c", &format!("ping -n 1 {server} & exit /b 0")]), Duration::from_secs(60)).await.unwrap();
    eprintln!("found {server} by name in {} ms", started.elapsed().as_millis());
    assert!(pinged.contains(&format!("Pinging {server}")), "{pinged}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside, and Hyper-V"]
async fn runs_hyperv_isolation_when_hyperv_is_on() {
    let Some(b) = engine().await else { return };
    let probe = host::probe(true).await.unwrap();
    if probe.hyperv != FeatureState::On {
        eprintln!("skipped: Hyper-V is {:?} here, so containers use process isolation only", probe.hyperv);
        return;
    }
    let facts = host::facts();
    let Some(image) = nanoserver(&facts) else { return };
    pulled(&b, &image).await;
    let name = "quayside-live-windows-hyperv";
    let _after = Afterwards(b.clone(), vec![vec!["rm", "-f", name]]);
    let _ = b.remove(ObjectType::Container, name, true).await;
    let spec = RunSpec { name: Some(name.into()), image, command: Some("cmd /c ver".into()), isolation: Some(Isolation::Hyperv), ..RunSpec::default() };
    let started = Instant::now();
    b.run_container(&spec).await.unwrap();
    let exit = b.run(strings(&["wait", name]), Duration::from_secs(300)).await.unwrap();
    eprintln!("a Hyper-V isolated container ran in {:.1} s", started.elapsed().as_secs_f64());
    assert_eq!(exit.trim(), "0");
    let inspect = b.inspect(ObjectType::Container, name).await.unwrap();
    assert_eq!(inspect["HostConfig"]["Isolation"].as_str(), Some("hyperv"));
    let logs = b.run(strings(&["logs", name]), Duration::from_secs(30)).await.unwrap();
    assert!(logs.contains("Microsoft Windows"), "{logs}");
    b.remove(ObjectType::Container, name, true).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: removes Quayside's Windows engine; set QUAYSIDE_LIVE_WINDOWS_REMOVE=1"]
async fn removes_the_engine_and_its_data() {
    if std::env::var_os("QUAYSIDE_LIVE_WINDOWS_REMOVE").is_none() {
        eprintln!("skipped: set QUAYSIDE_LIVE_WINDOWS_REMOVE=1 to let this test remove Quayside's Windows engine");
        return;
    }
    let Some(_) = engine().await else { return };
    let dir = data_dir().expect("set by engine()").to_path_buf();
    let started = Instant::now();
    let status = setup::run_remove(&dir, "live-remove", true, &CancellationToken::new(), &mut |p| eprintln!("  remove: {}", p.line)).await.unwrap();
    eprintln!("removed in {:.1} s", started.elapsed().as_secs_f64());
    assert_eq!(status.verdict, Verdict::Setup);
    assert!(!registered(), "the service is gone");
    assert_eq!(pipe().await, Pipe::Missing);
    assert!(!program_dir().exists(), "{} is gone", program_dir().display());
    assert!(!tools_dir(&dir).exists() && !dir.join(RECORD_FILE).exists());
    assert!(matches!(detect().await.state, EngineState::SetupRequired { .. }));
    assert!(status.notes.is_empty(), "setup made the data root, so removal trusts and deletes it: {:?}", status.notes);
    assert!(!data_root().exists(), "{} is gone", data_root().display());
}

// ───────────── The data root ─────────────

/// Folders of a test's own in ProgramData, standing in for the data root and what it may point
/// to, deleted when the test ends with whatever was moved aside next to them.
struct Scratch(Vec<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for path in &self.0 {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
            let parent = path.parent().unwrap_or(path);
            for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with(&name) {
                    remove_tree(&entry.path());
                }
            }
        }
    }
}

/// `rd /s /q`, which deletes a junction inside the tree rather than what it points to.
#[cfg(windows)]
fn remove_tree(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd.exe").args(["/d", "/c"]).raw_arg(format!(r#"rd /s /q "{}""#, path.display())).output();
}

#[cfg(not(windows))]
fn remove_tree(_: &Path) {}

/// Paths in ProgramData for a data root test, or None when this account can't make the changes
/// the administrator step makes without a prompt: `windows-latest` can.
fn scratch(names: &[&str]) -> Option<(Scratch, Vec<PathBuf>)> {
    if !cfg!(windows) {
        skip("the data root is Windows'");
        return None;
    }
    if std::env::var_os("QUAYSIDE_LIVE_WINDOWS_SETUP").is_none() {
        skip("the data root's checks make folders as an administrator; set QUAYSIDE_LIVE_WINDOWS_SETUP=1 where this account has those rights without a prompt");
        return None;
    }
    let base = data_root().parent().expect("ProgramData").to_path_buf();
    let paths: Vec<PathBuf> = names.iter().map(|n| base.join(format!("quayside-live-{n}-{}", std::process::id()))).collect();
    let scratch = Scratch(paths.clone());
    drop(Scratch(paths.clone()));
    Some((scratch, paths))
}

/// Runs the data root's part of setup (`claim`) or removal on `root` in this process's Windows
/// PowerShell, as the administrator step would.
async fn root_step(claim: bool, root: &Path) -> setup::Ended {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let markers = crate::live::temp_dir(&format!("root-step-{}", RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let script = setup::root_script(claim, root, &markers).unwrap();
    let mut args = strings(&["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand"]);
    args.push(crate::wsldoctor::elevate::encoded(&script));
    let out = cli::command(&crate::wsldoctor::elevate::powershell().unwrap(), &args).output().await.unwrap();
    let ended = setup::Ended::read(&markers, out.status.code());
    let _ = std::fs::remove_dir_all(&markers);
    assert_eq!(ended.result.as_deref(), Some("done"), "{ended:?}\n{}", String::from_utf8_lossy(&out.stderr));
    ended
}

/// Runs `line` in cmd.exe as written: its quotes go to cmd untouched, where Rust's own quoting
/// would escape them as `\"`, which cmd doesn't read.
#[cfg(windows)]
fn shell(line: &str) {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd.exe").args(["/d", "/c"]).raw_arg(line).output().unwrap();
    assert!(out.status.success(), "{line}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[cfg(not(windows))]
fn shell(line: &str) {
    unreachable!("{line}: the data root's tests run only on Windows");
}

/// The account name Windows gives `sid`, as the administrator step's check names it.
fn account_of(sid: &str) -> String {
    let script = format!("(New-Object System.Security.Principal.SecurityIdentifier '{sid}').Translate([System.Security.Principal.NTAccount]).Value");
    let out = std::process::Command::new(crate::wsldoctor::elevate::powershell().unwrap())
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[cfg(windows)]
fn is_link(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
}

#[cfg(not(windows))]
fn is_link(_: &Path) -> bool {
    false
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: makes folders in ProgramData as an administrator"]
async fn a_data_root_others_could_change_or_a_link_is_moved_aside_and_replaced() {
    let Some((_scratch, paths)) = scratch(&["root", "target"]) else { return };
    let (root, target) = (&paths[0], &paths[1]);

    // Made by setup: kept as it is the next time.
    let made = root_step(true, root).await;
    assert!(made.moved.is_empty(), "{made:?}");
    assert_eq!(std::fs::read_to_string(root.join(r"config\daemon.json")).unwrap(), "{}");
    assert!(root_step(true, root).await.moved.is_empty(), "the folder setup made passes its own check");

    // An extra entry, for an account other than SYSTEM and Administrators (Users): moved aside,
    // kept with what's in it, and replaced.
    std::fs::write(root.join("planted.txt"), "planted").unwrap();
    std::fs::write(root.join(r"config\daemon.json"), r#"{"hosts":["tcp://0.0.0.0:2375"]}"#).unwrap();
    shell(&format!(r#"icacls "{}" /grant *S-1-5-32-545:(OI)(CI)M"#, root.display()));
    let users = account_of("S-1-5-32-545");
    let ended = root_step(true, root).await;
    assert_eq!(ended.moved.len(), 1, "{ended:?}");
    let (from, to, why) = &ended.moved[0];
    assert_eq!(Path::new(from), root.as_path());
    assert_eq!(why, &format!("entry {users}"));
    assert!(to.starts_with(&format!("{}.moved-", root.display())), "{to}");
    assert_eq!(std::fs::read_to_string(Path::new(to).join("planted.txt")).unwrap(), "planted", "kept for you to look through");
    assert!(!root.join("planted.txt").exists(), "a new folder");
    assert_eq!(std::fs::read_to_string(root.join(r"config\daemon.json")).unwrap(), "{}", "written fresh");
    assert!(ended.notes()[0].contains(&format!("its permissions let {users} in")), "{:?}", ended.notes());

    // Made first by anyone: ProgramData's own entries let Users in.
    shell(&format!(r#"rd /s /q "{}""#, root.display()));
    std::fs::create_dir(root).unwrap();
    let ended = root_step(true, root).await;
    assert_eq!(ended.moved.len(), 1, "{ended:?}");
    assert!(ended.moved[0].2.starts_with("entry ") || ended.moved[0].2.starts_with("owner "), "{ended:?}");

    // A junction to another folder: the junction itself is moved aside, and nothing is written
    // into what it points to.
    shell(&format!(r#"rd /s /q "{}""#, root.display()));
    std::fs::create_dir(target).unwrap();
    std::fs::write(target.join("keep.txt"), "keep").unwrap();
    shell(&format!(r#"mklink /J "{}" "{}""#, root.display(), target.display()));
    let ended = root_step(true, root).await;
    assert_eq!(ended.moved.len(), 1, "{ended:?}");
    assert_eq!(ended.moved[0].2, "link");
    assert!(is_link(Path::new(&ended.moved[0].1)), "the junction moved, not its target");
    assert!(!is_link(root) && root.join(r"config\daemon.json").is_file(), "a real folder now");
    assert_eq!(std::fs::read_to_string(target.join("keep.txt")).unwrap(), "keep");
    assert!(!target.join("config").exists(), "nothing written through the junction");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: makes folders in ProgramData as an administrator"]
async fn removing_the_data_root_leaves_a_junctions_target_and_a_folder_others_could_change() {
    let Some((_scratch, paths)) = scratch(&["remove", "elsewhere", "theirs"]) else { return };
    let (root, target, theirs) = (&paths[0], &paths[1], &paths[2]);
    assert!(root_step(true, root).await.moved.is_empty());
    std::fs::create_dir_all(root.join(r"image\layer")).unwrap();
    std::fs::write(root.join(r"image\layer\file.txt"), "layer").unwrap();
    std::fs::create_dir(target).unwrap();
    std::fs::write(target.join("keep.txt"), "keep").unwrap();
    shell(&format!(r#"mklink /J "{}" "{}""#, root.join("link").display(), target.display()));

    let ended = root_step(false, root).await;
    assert_eq!((&ended.left, &ended.kept), (&None, &None), "{ended:?}");
    assert!(!root.exists(), "{} is gone", root.display());
    assert_eq!(std::fs::read_to_string(target.join("keep.txt")).unwrap(), "keep", "the junction's target is untouched");

    // A data root setup didn't make is left as it is, and said.
    std::fs::create_dir(theirs).unwrap();
    std::fs::write(theirs.join("theirs.txt"), "theirs").unwrap();
    let ended = root_step(false, theirs).await;
    let (kept, why) = ended.kept.clone().expect("left, with why");
    assert_eq!(Path::new(&kept), theirs.as_path());
    assert!(why.starts_with("entry ") || why.starts_with("owner "), "{why}");
    assert!(theirs.join("theirs.txt").is_file());
    assert!(ended.notes()[0].starts_with(&format!("Quayside didn't delete {}", theirs.display())), "{:?}", ended.notes());
}
