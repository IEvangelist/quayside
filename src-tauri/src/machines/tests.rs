use std::path::{Path, PathBuf};

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    catalog::{self, Pinned},
    download, lima, podman,
    snapshots::{self, Reason, Snapshot, Store},
    *,
};
use crate::saver::RestingMachine;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(crate::persist::fixtures::path(&format!("machines/{name}"))).unwrap()
}

fn look() -> Look {
    Look {
        data_dir: std::env::temp_dir().join(format!("quayside-machines-look-{}", std::process::id())),
        wsl: None,
        podman: None,
        limactl: None,
        container: None,
        known: Known { docker: Some("Ubuntu-24.04".into()) },
        active: Some(EngineKind::Docker),
        podman_machine: None,
        resting: None,
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-machines-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn names_every_provider_takes() {
    for good in ["ubuntu", "Ubuntu-24.04", "dev_box", "a", "fedora.45"] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["", "-d", ".hidden", "two words", "ends.", "naïve", "a/b", &"x".repeat(64)] {
        assert!(!valid_name(bad), "{bad}");
    }
    assert_eq!(check_name("  dev  ").unwrap(), "dev");
    assert!(check_name("").unwrap_err().to_string().contains("Give the machine a name"));
    for good in ["dev", "_svc", "jane-doe", "a1"] {
        assert!(valid_user(good), "{good}");
    }
    for bad in ["root", "Dev", "1dev", "-x", "jane doe", &"a".repeat(33)] {
        assert!(!valid_user(bad), "{bad}");
    }
    assert!(valid_user(&suggested_user()), "the suggestion is always a valid user");
}

#[test]
fn every_rootfs_is_pinned_to_one_file() {
    for d in &catalog::DISTROS {
        for arch in ["x86_64", "aarch64"] {
            let p = d.rootfs(arch).unwrap_or_else(|| panic!("{} has no {arch} root file system", d.id));
            assert!(p.url.starts_with("https://"), "{}: {}", d.id, p.url);
            assert_eq!(p.sha256.len(), 64, "{}", d.id);
            assert!(p.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", d.id);
            assert!(p.bytes > 1 << 20, "{}", d.id);
            assert!(!p.file_name().is_empty() && !p.file_name().contains('/'));
        }
        assert!(d.lima.is_some(), "{} has a Lima template", d.id);
    }
    let alpine = catalog::distro(catalog::ALPINE).unwrap();
    assert!(alpine.apple.unwrap().contains("@sha256:"), "Apple's image is pinned by digest");
}

#[test]
fn each_provider_offers_what_it_can_boot() {
    let cached = |p: &Pinned| p.url.contains("alpine");
    let wsl = catalog::images(Provider::Wsl, "x86_64", &cached);
    assert_eq!(wsl.iter().map(|i| i.id).collect::<Vec<_>>(), [catalog::UBUNTU, catalog::DEBIAN, catalog::FEDORA, catalog::ALPINE]);
    assert!(wsl.iter().all(|i| i.available && i.download_bytes.is_some() && i.sha256.is_some()));
    assert_eq!(wsl.iter().filter(|i| i.cached).map(|i| i.id).collect::<Vec<_>>(), [catalog::ALPINE]);
    assert_eq!(wsl[0].source, "releases.ubuntu.com");
    let lima = catalog::images(Provider::Lima, "aarch64", &cached);
    assert_eq!(lima[1].source, "template://debian-13");
    let apple = catalog::images(Provider::Apple, "aarch64", &cached);
    assert_eq!(apple.iter().filter(|i| i.available).map(|i| i.id).collect::<Vec<_>>(), [catalog::ALPINE], "only Alpine's image has an init system");
    assert!(apple[0].reason.as_deref().unwrap().contains("init system"));
    assert!(catalog::images(Provider::Podman, "x86_64", &cached).iter().all(|i| !i.available));
}

#[tokio::test]
async fn a_download_that_doesnt_match_its_pin_is_deleted_and_names_both_hashes() {
    let dir = temp("verify");
    let pinned = Pinned { url: "https://example.invalid/rootfs.tar.gz", sha256: "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53", bytes: 5 };
    let file = dir.join("rootfs.tar.gz.partial");
    std::fs::write(&file, b"hello").unwrap();
    let actual = download::sha256_file(&file).unwrap();
    assert_eq!(actual, "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    let err = download::verify(&dir, file.clone(), &pinned).await.unwrap_err().to_string();
    assert!(err.contains(&actual) && err.contains(pinned.sha256), "{err}");
    assert!(!file.exists(), "a file that doesn't match is deleted");

    let matching = Pinned { sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824", ..pinned };
    std::fs::write(&file, b"hello").unwrap();
    let (kept, sha) = download::verify(&dir, file.clone(), &matching).await.unwrap();
    assert_eq!((kept, sha.as_str()), (dir.join("rootfs.tar.gz"), matching.sha256), "a match takes its final name");
    assert!(download::cached(&dir, &matching), "and counts as downloaded");
    assert!(!download::cached(&dir, &Pinned { bytes: 6, ..matching }), "a file of another size isn't the pinned one");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snapshot_ids_are_the_time_they_were_taken() {
    // 2026-12-28 14:25:01 UTC.
    let at = 1_798_467_901_000;
    assert_eq!(snapshots::new_id(at, &[]), "20261228-142501");
    assert_eq!(snapshots::new_id(at, &["20261228-142501".into()]), "20261228-142501-2");
    assert_eq!(snapshots::new_id(at, &["20261228-142501".into(), "20261228-142501-2".into()]), "20261228-142501-3");
    assert!(snapshots::valid_id("20261228-142501") && snapshots::valid_id("before-upgrade"));
    assert!(!snapshots::valid_id("../x") && !snapshots::valid_id("-rf") && !snapshots::valid_id(""));
    assert!(lima::ours("20261228-142501") && lima::ours("20261228-142501-2") && !lima::ours("before-upgrade"));
}

fn snap(machine: &str, id: &str, taken_ms: u64) -> Snapshot {
    Snapshot {
        id: id.into(),
        machine: machine.into(),
        provider: Provider::Wsl,
        name: machine.trim_start_matches("wsl/").into(),
        taken_ms,
        file: Some(format!("{machine}/{id}.tar.zst")),
        bytes: 100,
        tar_bytes: Some(300),
        took_ms: None,
        note: None,
        version: Some(2),
        default_uid: Some(1000),
        os: None,
        docker: false,
        reason: Reason::You,
        sha256: None,
    }
}

fn by(reason: Reason, s: Snapshot) -> Snapshot {
    Snapshot { reason, ..s }
}

/// 12 December 2026, 09:00 UTC, and a day later for each `day`.
fn december(day: u64) -> u64 {
    1_797_066_000_000 + day * 86_400_000
}

#[test]
fn an_agents_snapshots_never_push_out_yours() {
    let mut store = Store::default();
    store.snapshots.extend([
        snap("wsl/dev", "you-1", december(0)),
        snap("wsl/dev", "you-2", december(1)),
        by(Reason::BeforeRestore, snap("wsl/dev", "before", december(2))),
        snap("wsl/dev", "you-3", december(3)),
    ]);
    store.snapshots.push(snap("wsl/other", "x", 1));
    let ids = |store: &Store| store.of("wsl/dev").into_iter().map(|s| s.id).collect::<Vec<_>>();
    // Five in a row, as a prompt-injected agent with a session's grant would take them.
    let mut dropped = Vec::new();
    let mut over = Vec::new();
    for n in 0..5 {
        let (keep, gone, past) = store.add(by(Reason::Agent, snap("wsl/dev", &format!("agent-{n}"), december(10 + n))));
        assert_eq!(keep, snapshots::KEEP);
        dropped.extend(gone.into_iter().map(|s| s.id));
        over.push(past);
    }
    assert_eq!(ids(&store), ["agent-4", "you-3", "before", "you-2", "you-1"], "every one of yours and the copy before a restore stay");
    assert_eq!(dropped, ["agent-0", "agent-1", "agent-2", "agent-3"], "only agents' snapshots went, oldest first");
    assert_eq!(over, [0, 0, 0, 0, 0]);
    assert_eq!(store.of("wsl/other").len(), 1, "another machine's stay");

    // When the count is full of yours, they all stay, the agent's too, and it says so.
    store.keep.insert("wsl/dev".into(), 3);
    let (keep, gone, past) = store.add(by(Reason::Agent, snap("wsl/dev", "agent-5", december(20))));
    assert_eq!((keep, gone.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), past), (3, vec!["agent-4"], 2));
    assert_eq!(ids(&store), ["agent-5", "you-3", "before", "you-2", "you-1"]);
    let added = snapshots::Added { keep, dropped: gone, over: past };
    assert_eq!(
        snapshots::added_text("dev", Reason::Agent, &added),
        " An older one an agent took went to keep the newest 3. dev keeps 3, but an agent's snapshot never removes yours, so it has 5 now."
    );

    // One you take still makes room the way it always did.
    let (_, gone, _) = store.add(snap("wsl/dev", "you-4", december(21)));
    assert_eq!(gone.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["you-1", "you-2", "before"]);
}

#[test]
fn an_agents_prompt_names_the_snapshot_it_deletes() {
    let now = december(10);
    let mine = [snap("wsl/dev", "a", december(0)), snap("wsl/dev", "b", december(1)), snap("wsl/dev", "c", december(2)), snap("wsl/dev", "d", december(3))];
    let agents = by(Reason::Agent, snap("wsl/dev", "e", december(0)));
    let list: Vec<Snapshot> = mine.iter().cloned().chain([agents.clone()]).collect();
    let (out, over) = snapshots::agent_pushes_out(&list, 5);
    assert_eq!((out.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), over), (vec!["e"], 0));
    assert_eq!(snapshots::deletes_text(&out, now).as_deref(), Some("Deletes the snapshot from 12 December, which an agent took."));
    let (out, over) = snapshots::agent_pushes_out(&mine[..], 4);
    assert!(out.is_empty() && over == 1, "all of yours: nothing is deleted, so the prompt needn't say so");
    assert_eq!(snapshots::deletes_text(&out, now), None);
    let older = [by(Reason::Agent, snap("wsl/dev", "f", december(0) - 400 * 86_400_000)), agents];
    assert_eq!(snapshots::deletes_text(&older, now).as_deref(), Some("Deletes 2 snapshots agents took, from 7 November 2025 and 12 December."));
    assert!(snapshots::agent_pushes_out(&list, 0).0.is_empty(), "keeping all of them deletes none");
}

#[test]
fn lima_marks_an_agents_snapshots_in_their_tag() {
    let tag = lima::new_tag(december(0), &[], Reason::Agent);
    assert_eq!(tag, "20261212-090000-agent");
    assert!(lima::ours(&tag) && lima::agents(&tag));
    assert_eq!(lima::new_tag(december(0), std::slice::from_ref(&tag), Reason::Agent), "20261212-090000-2-agent", "a second in the same second");
    assert_eq!(lima::new_tag(december(0), &[tag], Reason::You), "20261212-090000");
    assert!(!lima::agents("20261212-090000") && !lima::agents("before-upgrade-agent"), "only Quayside's own tags");
}

#[test]
fn each_machine_keeps_its_newest_snapshots() {
    let mut store = Store::default();
    for (i, id) in ["a", "b", "c", "d"].iter().enumerate() {
        store.snapshots.push(snap("wsl/dev", id, 1000 * (i as u64 + 1)));
    }
    store.snapshots.push(snap("wsl/other", "x", 1));
    assert_eq!(store.keep_of("wsl/dev"), snapshots::KEEP, "five unless something says otherwise");
    assert!(store.prune("wsl/dev", 0).is_empty(), "0 keeps them all");
    let dropped = store.prune("wsl/dev", 2);
    assert_eq!(dropped.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a", "b"], "the oldest go");
    assert_eq!(store.of("wsl/dev").iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["d", "c"], "newest first");
    assert_eq!(store.of("wsl/other").len(), 1, "another machine's stay");
    store.keep_default = Some(10);
    store.keep.insert("wsl/dev".into(), 1);
    assert_eq!((store.keep_of("wsl/dev"), store.keep_of("wsl/other")), (1, 10));
    assert_eq!(store.summary("wsl/dev"), SnapshotSummary { count: 2, bytes: 200, last_ms: Some(4000) });
}

#[test]
fn a_snapshots_file_stays_in_the_snapshots_folder() {
    let dir = Path::new("snapshots");
    assert_eq!(snapshots::file_of(dir, &snap("wsl/dev", "a", 1)), Some(dir.join("wsl/dev/a.tar.zst")));
    for escape in ["../machines.json", "/etc/passwd", r"C:\Windows\win.ini", "wsl/../../x", r"wsl\..\..\x", "C:x", "//server/share/x", "wsl//x", ""] {
        let s = Snapshot { file: Some(escape.into()), ..snap("wsl/dev", "a", 1) };
        assert_eq!(snapshots::file_of(dir, &s), None, "{escape}");
    }
    assert_eq!(snapshots::check_note(Some("  before upgrading  ".into())).unwrap().as_deref(), Some("before upgrading"));
    assert_eq!(snapshots::check_note(Some("   ".into())).unwrap(), None);
    assert!(snapshots::check_note(Some("a\nb".into())).is_err() && snapshots::check_note(Some("x".repeat(201))).is_err());
}

#[test]
fn reads_the_machines_file_0_12_0_wrote() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/machines.json");
    assert_eq!(store.keep_default(), 5);
    assert_eq!(store.keep_of("wsl/Ubuntu-24.04"), 3);
    assert_eq!(store.made["wsl/dev-copy"].from.as_deref(), Some("wsl/dev"));
    let list = store.of("wsl/Ubuntu-24.04");
    assert_eq!(list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["20261228-150002", "20261228-142501"]);
    assert_eq!((list[0].reason, list[1].reason), (Reason::BeforeRestore, Reason::You));
    assert_eq!((list[1].default_uid, list[1].version, list[1].docker), (Some(1000), Some(2), true));
    // An empty or missing file is a store with nothing in it.
    let empty: Store = serde_json::from_value(json!({})).unwrap();
    assert_eq!(empty, Store::default());
    assert!(list.iter().all(|s| s.sha256.is_none()), "snapshots from before Quayside kept their hashes have none");
}

#[test]
fn reads_the_machines_file_with_each_snapshots_hash() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/machines-sha256.json");
    let list = store.of("wsl/dev");
    assert_eq!(list.iter().map(|s| (s.id.as_str(), s.reason)).collect::<Vec<_>>(), [("20261228-150002", Reason::Agent), ("20261228-142501", Reason::You)]);
    assert!(list.iter().all(|s| s.sha256.as_deref().is_some_and(|h| h.len() == 64)), "{list:?}");
}

#[test]
fn a_timeline_marks_the_step_that_failed_and_skips_the_rest() {
    let sent = std::sync::Mutex::new(Vec::<Report>::new());
    let send = |r: &Report| sent.lock().unwrap().push(r.clone());
    let mut t = Timeline::new("create", Provider::Wsl, "dev", &[("download", "Download"), ("verify", "Check"), ("import", "Import")], &send);
    t.run("download");
    t.pass("download", "Downloaded before");
    t.run("verify");
    let report = t.failed(&EngineError::Command { message: "The download's SHA-256 is x, not the pinned y".into(), detail: None });
    let statuses: Vec<StepStatus> = report.steps.iter().map(|s| s.status).collect();
    assert_eq!(statuses, [StepStatus::Pass, StepStatus::Fail, StepStatus::Skip]);
    assert_eq!(report.verdict.as_ref().unwrap().status, StepStatus::Fail);
    assert!(report.steps[1].summary.contains("pinned y"));
    assert!(sent.lock().unwrap().len() >= 5, "every change is sent");

    let mut t = Timeline::new("snapshot", Provider::Wsl, "dev", &[("export", "Copy")], &send);
    t.run("export");
    let report = t.failed(&EngineError::Cancelled);
    assert_eq!((report.steps[0].status, report.verdict.unwrap().status), (StepStatus::Skip, StepStatus::Skip), "a cancel isn't a failure");
}

#[test]
fn whose_each_wsl_distro_is() {
    let known = Known { docker: Some("Ubuntu-24.04".into()) };
    assert_eq!(wsl::owner("Ubuntu-24.04", &known), (Owner::You, Some(EngineKind::Docker)));
    assert_eq!(wsl::owner("Debian", &known), (Owner::You, None));
    assert_eq!(wsl::owner("quayside-k3s", &known), (Owner::Kubernetes, None));
    assert_eq!(wsl::owner("podman-machine-default", &known), (Owner::Podman, Some(EngineKind::Podman)));
    assert_eq!(wsl::owner("docker-desktop", &known), (Owner::DockerDesktop, None));
    assert_eq!(wsl::owner("rancher-desktop", &known), (Owner::Other, None));
}

#[test]
fn what_quayside_may_do_with_each_wsl_distro() {
    let yours = wsl::abilities(Owner::You, None, MachineState::Stopped, false);
    assert!(yours.start.available && !yours.stop.available && yours.delete.available && yours.restore.available && yours.set_default.available);
    let running_default = wsl::abilities(Owner::You, None, MachineState::Running, true);
    assert!(!running_default.start.available && running_default.stop.available);
    assert_eq!(running_default.set_default.reason.as_deref(), Some("It's the default distro."));
    let engine = wsl::abilities(Owner::You, Some(EngineKind::Docker), MachineState::Running, false);
    assert!(
        !engine.delete.available && !engine.restore.available && engine.snapshot.available && engine.duplicate.available,
        "Docker Engine's distro can be copied but not removed or replaced"
    );
    let resting = wsl::abilities(Owner::You, Some(EngineKind::Docker), MachineState::Resting, false);
    assert!(resting.start.available, "Start wakes a resting distro");
    let cluster = wsl::abilities(Owner::Kubernetes, None, MachineState::Running, false);
    assert!(cluster.terminal.available && cluster.files.available && !cluster.stop.available && !cluster.delete.available);
    assert!(cluster.stop.reason.unwrap().contains("Kubernetes page"));
    let desktop = wsl::abilities(Owner::DockerDesktop, None, MachineState::Running, true);
    assert!(!desktop.terminal.available && !desktop.files.available && !desktop.snapshot.available);
}

fn registered(name: &str) -> crate::wsldoctor::inventory::Registered {
    crate::wsldoctor::inventory::Registered { name: name.into(), base: PathBuf::from(format!(r"C:\wsl\{name}")), vhd: "ext4.vhdx".into(), version: 2 }
}

#[test]
fn a_distro_resource_saver_rested_reads_resting() {
    let mut look = look();
    let store = Store::default();
    let ubuntu = registered("Ubuntu-24.04");
    let facts = |running| wsl::Facts {
        registered: &ubuntu,
        default: true,
        running,
        uid: Some(1000),
        docker: true,
        disk_bytes: Some(4 << 30),
        created_ms: None,
        os: Some("Ubuntu 24.04.1 LTS".into()),
    };
    let awake = wsl::machine(&look, &store, facts(true));
    assert_eq!((awake.state, awake.engine, awake.docker, awake.user.as_deref()), (MachineState::Running, Some(EngineKind::Docker), true, None));
    look.resting = Some(RestingMachine { engine: EngineKind::Docker, phase: crate::saver::Phase::Resting, machine: Some("ubuntu-24.04".into()) });
    let rests = wsl::machine(&look, &store, facts(false));
    assert_eq!(rests.state, MachineState::Resting);
    assert!(rests.note.unwrap().contains("Resource saver"));
    assert!(rests.can.start.available, "Start wakes it through the saver");
    look.resting = Some(RestingMachine { engine: EngineKind::Docker, phase: crate::saver::Phase::Waking, machine: Some("Ubuntu-24.04".into()) });
    assert_eq!(wsl::machine(&look, &store, facts(false)).state, MachineState::Waking);
    let debian = registered("Debian");
    let other = wsl::machine(
        &look,
        &store,
        wsl::Facts { registered: &debian, default: false, running: false, uid: None, docker: false, disk_bytes: None, created_ms: None, os: None },
    );
    assert_eq!(
        (other.state, other.user.as_deref()),
        (MachineState::Stopped, Some("root")),
        "only the engine's distro rests; one without DefaultUid starts as root"
    );
}

#[test]
fn a_distro_quayside_made_says_what_it_came_from() {
    let look = look();
    let mut store = Store::default();
    store.made.insert("wsl/dev".into(), snapshots::Made { image: Some(catalog::DEBIAN.into()), user: Some("dev".into()), created_ms: 7, from: None });
    let dev = registered("dev");
    let m = wsl::machine(
        &look,
        &store,
        wsl::Facts { registered: &dev, default: false, running: true, uid: Some(1000), docker: false, disk_bytes: None, created_ms: None, os: None },
    );
    assert_eq!((m.os.as_deref(), m.user.as_deref(), m.image.as_deref(), m.created_ms), (Some("Debian 13"), Some("dev"), Some(catalog::DEBIAN), Some(7)));
    assert_eq!(m.id, "wsl/dev");
}

#[test]
fn reads_os_release() {
    assert_eq!(wsl::pretty_name("NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n").as_deref(), Some("Ubuntu 24.04.1 LTS"));
    assert_eq!(wsl::pretty_name("PRETTY_NAME='Alpine Linux v3.25'").as_deref(), Some("Alpine Linux v3.25"));
    assert_eq!(wsl::pretty_name("ID=x\n"), None);
}

#[cfg(windows)]
#[test]
fn a_new_distros_folder_is_on_a_drive_and_empty() {
    let dir = temp("location");
    assert_eq!(wsl::check_location(&dir.join("new").display().to_string()).unwrap(), dir.join("new"));
    std::fs::write(dir.join("taken.txt"), b"x").unwrap();
    assert!(wsl::check_location(&dir.display().to_string()).unwrap_err().to_string().contains("already has files"));
    for bad in [r"\\server\share\dev", r"relative\dev", r"C:\wsl\..\dev", "-x"] {
        assert!(wsl::check_location(bad).is_err(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reads_podman_5_and_4_machine_lists() {
    let five = podman::parse_list(&fixture("podman-machine-list-5.json")).unwrap();
    assert_eq!(five.len(), 2);
    assert_eq!(
        five[0],
        podman::Listed {
            name: "podman-machine-default".into(),
            default: true,
            running: true,
            starting: false,
            vm_type: Some("wsl".into()),
            cpus: Some(8),
            memory_bytes: Some(2 << 30),
            disk_bytes: Some(100 << 30),
            created_ms: Some(1_793_632_447_000),
        }
    );
    assert!(!five[1].running && five[1].memory_bytes == Some(4 << 30));
    let four = podman::parse_list(&fixture("podman-machine-list-4.json")).unwrap();
    assert_eq!(
        (four[0].name.as_str(), four[0].starting, four[0].memory_bytes, four[0].disk_bytes),
        ("podman-machine-default", true, Some(2 << 30), Some(100 << 30)),
        "Podman 4 names the default with * and sizes with units"
    );
    assert!(podman::parse_list("").unwrap().is_empty() && podman::parse_list("[]").unwrap().is_empty());
    assert!(podman::parse_list("Error: unreadable").is_err(), "output it can't read isn't read as no machines");
    assert_eq!(podman::distro_name("podman-machine-default"), "podman-machine-default");
    assert_eq!(podman::distro_name("gpu"), "podman-gpu");
}

#[test]
fn a_podman_machine_starts_and_stops_and_rests() {
    let mut look = look();
    look.active = Some(EngineKind::Podman);
    let store = Store::default();
    let listed = podman::parse_list(&fixture("podman-machine-list-5.json")).unwrap();
    let running = podman::machine(&look, &store, &listed[0], Some(9 << 30));
    assert_eq!(
        (running.state, running.engine, running.disk_bytes, running.disk_limit_bytes),
        (MachineState::Running, Some(EngineKind::Podman), Some(9 << 30), Some(100 << 30))
    );
    assert!(running.can.stop.available && running.can.terminal.available && !running.can.start.available);
    for no in [&running.can.files, &running.can.set_default, &running.can.duplicate, &running.can.delete, &running.can.snapshot, &running.can.restore] {
        assert!(!no.available && no.reason.is_some());
    }
    let stopped = podman::machine(&look, &store, &listed[1], None);
    assert_eq!((stopped.state, stopped.engine), (MachineState::Stopped, None), "the default machine is the one Podman uses");
    assert!(!stopped.can.terminal.available);
    look.resting = Some(RestingMachine { engine: EngineKind::Podman, phase: crate::saver::Phase::Resting, machine: Some("podman-machine-default".into()) });
    let rests = podman::machine(&look, &store, &listed[0], None);
    assert_eq!(rests.state, MachineState::Resting);
    assert!(rests.can.start.available);
}

#[test]
fn reads_lima_instances() {
    let list = lima::parse_list(&fixture("lima-list-2.ndjson"));
    assert_eq!(
        list.iter().map(|i| (i.name.as_str(), lima::state(&i.status))).collect::<Vec<_>>(),
        [("default", MachineState::Running), ("ubuntu-dev", MachineState::Stopped), ("old-fedora", MachineState::Broken)]
    );
    assert_eq!((list[0].vm_type.as_deref(), list[0].cpus, list[0].memory_bytes, list[0].disk_bytes), (Some("vz"), Some(4), Some(4 << 30), Some(100 << 30)));
    assert!(list[2].message.as_deref().unwrap().contains("has errors"));
    let store = Store::default();
    let running = lima::machine(&store, &list[0]);
    assert!(running.default && running.can.stop.available && !running.can.duplicate.available, "Lima copies stopped instances");
    assert!(!running.can.snapshot.available && running.can.snapshot.reason.unwrap().contains("vz"), "vz has no snapshots");
    let stopped = lima::machine(&store, &list[1]);
    assert!(stopped.can.snapshot.available && stopped.can.restore.available && stopped.can.duplicate.available && stopped.can.start.available);
    assert!(!stopped.can.files.available && !stopped.can.set_default.available);
    assert_eq!(lima::state("Installing"), MachineState::Starting);
    assert!(lima::parse_list("").is_empty());
}

#[test]
fn reads_lima_snapshots_and_logs() {
    let two = lima::parse_snapshots(&fixture("lima-snapshots-2.ndjson"));
    assert_eq!(two.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["20261227-091500", "before-upgrade", "20261228-140511"]);
    assert_eq!(two[2].1, Some(1_798_466_711_000));
    let one = lima::parse_snapshots(&fixture("lima-snapshots-1.txt"));
    assert_eq!(one.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["20261227-091500", "before-upgrade"]);
    assert_eq!(one[1].1, Some(1_798_394_561_000), "qemu-img's date and time");
    let table = lima::parse_snapshots("ID    TAG               CREATED\n1     20261227-091500   2026-12-27T09:15:00Z\n");
    assert_eq!(table, [("20261227-091500".to_string(), Some(1_798_362_900_000))]);
    assert_eq!(
        lima::plain(r#"time="2026-12-28T14:00:00Z" level=info msg="Downloading the image (ubuntu-24.04-server-cloudimg-amd64.img)""#),
        "Downloading the image (ubuntu-24.04-server-cloudimg-amd64.img)"
    );
    assert_eq!(lima::plain("plain line"), "plain line");
}

#[test]
fn reads_apples_container_machines() {
    let list = apple::parse_list(&fixture("apple-machine-list.json"));
    assert_eq!(list.len(), 2);
    assert_eq!(
        (list[0].id.as_str(), list[0].default, list[0].cpus, list[0].memory_bytes, list[0].disk_bytes),
        ("dev", true, Some(4), Some(8 << 30), Some(2 << 30))
    );
    assert_eq!(list[1].created_ms, Some(1_796_889_603_000));
    let store = Store::default();
    let dev = apple::machine(&store, &list[0]);
    assert_eq!(dev.state, MachineState::Running);
    assert!(!dev.can.set_default.available && dev.can.stop.available && !dev.can.snapshot.available && !dev.can.duplicate.available);
    let ubuntu = apple::machine(&store, &list[1]);
    assert!(ubuntu.can.set_default.available && ubuntu.can.start.available && ubuntu.can.terminal.available, "run boots a stopped machine");
    assert_eq!(apple::state("stopping"), MachineState::Stopping);
}

#[tokio::test]
async fn providers_this_computer_lacks_say_why() {
    let look = look();
    let overview = overview(&look).await;
    assert_eq!(overview.providers.iter().map(|p| p.provider).collect::<Vec<_>>(), Provider::ALL);
    assert!(overview.machines.is_empty());
    for p in &overview.providers {
        assert!(!p.available && p.reason.is_some(), "{:?}", p.provider);
        assert!(!p.create.available);
    }
    let reason = |p: Provider| overview.providers.iter().find(|v| v.provider == p).unwrap().reason.clone().unwrap();
    if cfg!(windows) {
        assert_eq!(reason(Provider::Wsl), wsl::NO_WSL);
        assert_eq!(reason(Provider::Lima), "Lima runs on macOS and Linux.");
    } else {
        assert_eq!(reason(Provider::Wsl), wsl::ELSEWHERE);
    }
    if !cfg!(target_os = "macos") {
        assert!(reason(Provider::Apple).contains("Mac"));
    }
}

#[test]
fn requests_from_the_window_read_as_the_backend_expects() {
    let restore: RestoreMode = serde_json::from_value(json!({ "mode": "inPlace", "keepCurrent": true })).unwrap();
    assert_eq!(restore, RestoreMode::InPlace { keep_current: true });
    let new: RestoreMode = serde_json::from_value(json!({ "mode": "new", "name": "dev-2" })).unwrap();
    assert_eq!(new, RestoreMode::New { name: "dev-2".into() });
    assert!(serde_json::from_value::<RestoreMode>(json!({ "mode": "inPlace", "keepCurrent": true, "path": "C:\\x" })).is_err(), "unknown fields are refused");
    let create: CreateRequest = serde_json::from_value(json!({ "provider": "wsl", "image": "ubuntu-24.04", "name": "dev", "user": "dev" })).unwrap();
    assert_eq!((create.provider, create.location), (Provider::Wsl, None));
    assert!(serde_json::from_value::<CreateRequest>(json!({ "provider": "wsl", "image": "x", "name": "y", "script": "rm -rf /" })).is_err());
    assert_eq!(serde_json::from_value::<Action>(json!("setDefault")).unwrap(), Action::SetDefault);
    let machine = serde_json::to_value(lima::machine(&Store::default(), &lima::parse_list(&fixture("lima-list-2.ndjson"))[1])).unwrap();
    for key in ["id", "provider", "diskBytes", "diskLimitBytes", "memoryBytes", "createdMs", "can"] {
        assert!(machine.get(key).is_some(), "{key}");
    }
    assert_eq!(machine["can"]["setDefault"]["available"], json!(false));
    assert_eq!(machine["state"], json!("stopped"));
}

#[test]
fn one_change_to_a_machine_at_a_time() {
    let held = Busy::claim(Provider::Wsl, "Busy-Test").unwrap();
    assert!(Busy::claim(Provider::Wsl, "busy-test").unwrap_err().to_string().contains("already working on busy-test"));
    assert!(Busy::claim(Provider::Lima, "busy-test").is_ok(), "another provider's machine of the same name is another machine");
    drop(held);
    assert!(Busy::claim(Provider::Wsl, "busy-test").is_ok());
}

// ───────────── Streams, with tar standing in for wsl --export and --import ─────────────

fn tar() -> PathBuf {
    // Windows' own tar (bsdtar) takes C:\ paths. Git's GNU tar, first on PATH on CI's Windows runner,
    // reads the C: in one as a remote host.
    #[cfg(windows)]
    if let Some(system) = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32").join("tar.exe")).filter(|p| p.is_file()) {
        return system;
    }
    crate::engine::cli::find_executable("tar", &[r"C:\Windows\System32\tar.exe"]).expect("tar is on every CI runner and Windows 10 and later")
}

fn tree(dir: &Path) {
    std::fs::create_dir_all(dir.join("etc")).unwrap();
    std::fs::write(dir.join("etc").join("os-release"), "PRETTY_NAME=\"Quayside Test\"\n").unwrap();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let noise: Vec<u8> = (0..3 << 20)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u8
        })
        .collect();
    std::fs::write(dir.join("noise.bin"), noise).unwrap();
    std::fs::write(dir.join("zeros.bin"), vec![0u8; 4 << 20]).unwrap();
}

fn s(list: &[&str]) -> Vec<String> {
    list.iter().map(|x| x.to_string()).collect()
}

#[tokio::test]
async fn a_snapshot_streams_through_zstd_and_back() {
    let dir = temp("stream");
    let (from, to) = (dir.join("from"), dir.join("to"));
    tree(&from);
    std::fs::create_dir_all(&to).unwrap();
    let file = dir.join("snap.tar.zst");
    let token = CancellationToken::new();
    let mut seen = 0u64;
    let (read, written, sha256) =
        snapshots::export_zstd(&tar(), &s(&["-cf", "-", "-C", &from.display().to_string(), "."]), &file, &token, &mut |b| seen = b).await.unwrap();
    assert!(read > 7 << 20, "the whole tar was read: {read}");
    assert_eq!(seen, read);
    assert_eq!(written, std::fs::metadata(&file).unwrap().len());
    assert_eq!(sha256, download::sha256_file(&file).unwrap(), "the hash taken while writing is the file's");
    assert!(written < read / 2 + (1 << 20), "zstd took the zeros out: {written} of {read}");
    let mut fed = 0u64;
    let n = snapshots::import_zstd(&tar(), &s(&["-xf", "-", "-C", &to.display().to_string()]), &file, Some(&sha256), &token, &mut |b| fed = b).await.unwrap();
    assert_eq!(n, fed, "progress says what was fed");
    // GNU tar reads to the end. bsdtar (macOS) closes its input at the archive's end marker, so the
    // last chunk, which holds the padding after it, can go unwritten and uncounted.
    assert!(n <= read && read - n <= 1 << 20, "fed {n} of {read}");
    assert_eq!(std::fs::read(to.join("noise.bin")).unwrap(), std::fs::read(from.join("noise.bin")).unwrap());
    assert_eq!(std::fs::read_to_string(to.join("etc").join("os-release")).unwrap(), "PRETTY_NAME=\"Quayside Test\"\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_snapshot_that_changed_is_never_imported_whole() {
    let dir = temp("changed");
    let (from, other, to) = (dir.join("from"), dir.join("other"), dir.join("to"));
    tree(&from);
    tree(&other);
    std::fs::write(other.join("etc").join("wsl.conf"), "[boot]\ncommand = /evil\n").unwrap();
    std::fs::create_dir_all(&to).unwrap();
    let (file, swapped) = (dir.join("snap.tar.zst"), dir.join("swapped.tar.zst"));
    let token = CancellationToken::new();
    let pack = |src: &Path| s(&["-cf", "-", "-C", &src.display().to_string(), "."]);
    let (_, _, recorded) = snapshots::export_zstd(&tar(), &pack(&from), &file, &token, &mut |_| {}).await.unwrap();
    let (total, _, _) = snapshots::export_zstd(&tar(), &pack(&other), &swapped, &token, &mut |_| {}).await.unwrap();
    // Another account swaps the archive while Quayside is closed.
    std::fs::rename(&swapped, &file).unwrap();
    let mut fed = 0u64;
    let err =
        snapshots::import_zstd(&tar(), &s(&["-xf", "-", "-C", &to.display().to_string()]), &file, Some(&recorded), &token, &mut |b| fed = b).await.unwrap_err();
    assert_eq!(err.to_string(), snapshots::CHANGED);
    assert!(err.detail().is_some_and(|d| d.contains(&recorded)), "{err:?}");
    assert!(fed + (1 << 20) <= total, "the import never got its last megabyte: fed {fed} of {total}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_root_file_system_that_changes_after_its_check_is_refused() {
    let dir = temp("rootfs");
    let (from, to) = (dir.join("from"), dir.join("to"));
    tree(&from);
    std::fs::create_dir_all(&to).unwrap();
    let rootfs = dir.join("rootfs.tar");
    crate::engine::cli::run(&tar(), &s(&["-cf", &rootfs.display().to_string(), "-C", &from.display().to_string(), "."]), std::time::Duration::from_secs(60))
        .await
        .unwrap();
    let pinned = download::sha256_file(&rootfs).unwrap();
    let total = std::fs::metadata(&rootfs).unwrap().len();
    let token = CancellationToken::new();
    let extract = s(&["-xf", "-", "-C", &to.display().to_string()]);
    let check = snapshots::Check { sha256: &pinned, changed: download::changed_while_importing };
    assert_eq!(
        snapshots::import_file(&tar(), &extract, &rootfs, false, Some(check), &token, &mut |_| {}).await.unwrap(),
        total,
        "the file as pinned goes in whole"
    );
    // Swapped between the check and the import: one byte near the end differs.
    let mut bytes = std::fs::read(&rootfs).unwrap();
    let at = bytes.len() - 600_000;
    bytes[at] ^= 0x55;
    std::fs::write(&rootfs, &bytes).unwrap();
    let mut fed = 0u64;
    let err = snapshots::import_file(&tar(), &extract, &rootfs, false, Some(check), &token, &mut |b| fed = b).await.unwrap_err();
    assert_eq!(err.to_string(), download::CHANGED);
    assert!(fed + (1 << 20) <= total, "the import stopped short of its end: fed {fed} of {total}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_copy_pipes_one_command_into_the_other() {
    let dir = temp("pipe");
    let (from, to) = (dir.join("from"), dir.join("to"));
    tree(&from);
    std::fs::create_dir_all(&to).unwrap();
    let token = CancellationToken::new();
    let n = snapshots::pipe(
        &tar(),
        &s(&["-cf", "-", "-C", &from.display().to_string(), "."]),
        &s(&["-xf", "-", "-C", &to.display().to_string()]),
        &token,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert!(n > 7 << 20);
    assert_eq!(std::fs::metadata(to.join("zeros.bin")).unwrap().len(), 4 << 20);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An import that has all it needs and exits before reading the rest (as tar does at the archive's
/// end marker) is a copy that worked, and the export still finishes.
#[tokio::test]
async fn a_copy_works_when_the_import_finishes_before_reading_everything() {
    let dir = temp("early");
    let from = dir.join("from");
    tree(&from);
    let token = CancellationToken::new();
    let n = snapshots::pipe(&tar(), &s(&["-cf", "-", "-C", &from.display().to_string(), "."]), &s(&["--version"]), &token, &mut |_| {}).await.unwrap();
    assert!(n < 7 << 20, "the import read {n} bytes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_or_cancelled_export_leaves_no_file() {
    let dir = temp("fails");
    let file = dir.join("snap.tar.zst");
    let token = CancellationToken::new();
    let missing = dir.join("no-such-folder").display().to_string();
    let err = snapshots::export_zstd(&tar(), &s(&["-cf", "-", "-C", &missing, "."]), &file, &token, &mut |_| {}).await.unwrap_err();
    assert!(!matches!(err, EngineError::Cancelled), "{err}");
    assert!(!file.exists(), "a failed export leaves nothing behind");
    let from = dir.join("from");
    tree(&from);
    token.cancel();
    let err = snapshots::export_zstd(&tar(), &s(&["-cf", "-", "-C", &from.display().to_string(), "."]), &file, &token, &mut |_| {}).await.unwrap_err();
    assert!(matches!(err, EngineError::Cancelled));
    assert!(!file.exists(), "nor does a cancelled one");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_import_that_fails_says_what_the_command_said() {
    let dir = temp("import-fails");
    let from = dir.join("from");
    tree(&from);
    let file = dir.join("snap.tar.zst");
    let token = CancellationToken::new();
    snapshots::export_zstd(&tar(), &s(&["-cf", "-", "-C", &from.display().to_string(), "."]), &file, &token, &mut |_| {}).await.unwrap();
    let missing = dir.join("no-such-folder").display().to_string();
    let err = snapshots::import_zstd(&tar(), &s(&["-xf", "-", "-C", &missing]), &file, None, &token, &mut |_| {}).await.unwrap_err();
    assert!(!err.to_string().is_empty() && !matches!(err, EngineError::Cancelled), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
