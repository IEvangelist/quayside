use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

use age::secrecy::SecretString;
use serde_json::json;

use super::{
    backup::{self, Manifest},
    copy,
    keys::{self, Memory, Vault},
    oci, pipeline,
    points::{self, beyond_keep, bytes_text, make_room, reserve, room_problem},
    schedule::{next_after, soonest},
    store::{self, Every, GB, Hold, SavePoint, Saved, Schedule, Settings, Trigger},
};
use crate::engine::model::EngineKind;

fn point(id: &str, volume: &str, created_ms: u64, bytes: u64, trigger: Trigger) -> SavePoint {
    SavePoint {
        id: id.into(),
        engine: EngineKind::Docker,
        volume: volume.into(),
        created_ms,
        size_bytes: Some(bytes),
        trigger,
        group: None,
        app: None,
        hold: Hold::Running,
        held: Vec::new(),
        labels: BTreeMap::new(),
        xattr_files: 0,
        took_ms: 0,
        restored_ms: None,
        note: None,
    }
}

fn apply(app: &str) -> Trigger {
    Trigger::ApplyChanges { app: app.into() }
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-savepoints-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn save_point_names_say_what_they_copy_and_when() {
    // 2026-12-28 15:14:02 UTC
    let at = 1_798_470_842_000;
    assert_eq!(copy::name_for("shop_pgdata", at, 0), "quayside-sp-shop_pgdata-20261228-151402");
    assert_eq!(copy::name_for("shop_pgdata", at, 2), "quayside-sp-shop_pgdata-20261228-151402-2");
    for volume in ["shop_pgdata", "a-1", "data-20261228-151402", "x.y-z"] {
        for n in [0, 3] {
            let name = copy::name_for(volume, at, n);
            assert!(copy::is_save_point(&name));
            assert_eq!(copy::volume_from_name(&name).as_deref(), Some(volume), "{name}");
        }
    }
    assert_eq!(copy::volume_from_name("quayside-sp-oops"), None);
    assert_eq!(copy::volume_from_name("shop_pgdata"), None);
    let long = "v".repeat(400);
    assert!(copy::name_for(&long, at, 0).len() <= 200);
}

#[test]
fn only_named_volumes_get_save_points() {
    let inspect = json!({ "Mounts": [
        { "Type": "volume", "Name": "shop_pgdata", "Destination": "/var/lib/postgresql/data" },
        { "Type": "volume", "Name": "9f3c1e2d7a5b48d0b6e4c2a1f8d7e6c5b4a39281706f5e4d3c2b1a0f9e8d7c6b", "Destination": "/tmp" },
        { "Type": "bind", "Source": "C:\\src", "Destination": "/src" },
        { "Type": "volume", "Name": "quayside-sp-shop_pgdata-20261228-151402", "Destination": "/sp" },
        { "Type": "volume", "Name": "shop_pgdata", "Destination": "/again" }
    ]});
    assert_eq!(copy::named_volumes(&inspect), ["shop_pgdata"]);
    assert!(copy::named_volumes(&json!({})).is_empty());
}

#[test]
fn reads_what_busybox_says_about_a_volume_and_a_copy() {
    let measured = copy::parse_measure(
        "61464\t/v\nFilesystem           1024-blocks    Used Available Capacity Mounted on\n/dev/sdd             1055762868  39886796 962172368   4% /v\n",
    )
    .unwrap();
    assert_eq!(measured.bytes, 61464 * 1024);
    assert_eq!(measured.total, Some(1_055_762_868 * 1024));
    assert_eq!(measured.free, Some(962_172_368 * 1024));
    // A df that printed nothing still gives the size.
    assert_eq!(copy::parse_measure("8\t/v\n").unwrap().free, None);
    assert_eq!(copy::parse_measure("du: can't open\n"), None);

    assert_eq!(copy::parse_copied("61464\t/to\n3\n"), Some(copy::Copied { bytes: 61464 * 1024, xattr_files: 3 }));
    assert_eq!(copy::parse_copied("4\t/to\n0\n").unwrap().xattr_files, 0);
    assert_eq!(copy::parse_copied("4\t/to\n").unwrap().xattr_files, 0);
}

#[test]
fn copies_leave_room_on_the_engine_and_on_this_pc() {
    assert_eq!(reserve(10 * GB), 2 * GB, "at least 2 GB");
    assert_eq!(reserve(100 * GB), 5 * GB, "5% of the disk");
    assert_eq!(reserve(2000 * GB), 10 * GB, "at most 10 GB");
    assert_eq!(room_problem(GB, Some((50 * GB, 100 * GB)), Some((40 * GB, 500 * GB, "C:\\"))), None);
    let engine = room_problem(GB, Some((5 * GB, 100 * GB)), None).unwrap();
    assert!(engine.starts_with("The engine's disk has 5.0 GB free"), "{engine}");
    let host = room_problem(3 * GB, Some((900 * GB, 1000 * GB)), Some((12 * GB, 500 * GB, "C:\\"))).unwrap();
    assert!(host.starts_with("C:\\ has 12.0 GB free") && host.contains("10.0 GB"), "{host}");
    assert_eq!(room_problem(GB, None, None), None, "unknown room isn't a reason to refuse");
}

#[test]
fn automatic_save_points_keep_the_newest_few_per_volume() {
    let points = vec![
        point("a1", "a", 1, 10, apply("shop")),
        point("a2", "a", 2, 10, apply("shop")),
        point("a3", "a", 3, 10, apply("shop")),
        point("a4", "a", 4, 10, apply("shop")),
        point("am", "a", 0, 10, Trigger::Manual),
        point("b1", "b", 5, 10, apply("shop")),
    ];
    assert_eq!(beyond_keep(&points, 2), ["a2", "a1"]);
    assert!(beyond_keep(&points, 5).is_empty());
}

#[test]
fn room_under_the_cap_comes_from_the_oldest_automatic_save_points() {
    let points = vec![
        point("a1", "a", 1, 3, apply("shop")),
        point("a2", "a", 2, 3, apply("shop")),
        point("b1", "b", 3, 3, apply("shop")),
        point("m1", "c", 0, 3, Trigger::Manual),
    ];
    assert_eq!(make_room(&points, 20, 4), Some(Vec::new()), "fits as it is");
    assert_eq!(make_room(&points, 14, 4), Some(vec!["a1".to_string()]));
    // a2 and b1 are their volumes' newest, and m1 was taken by hand.
    assert_eq!(make_room(&points, 10, 4), None);
}

#[test]
fn triggers_say_whether_the_limits_apply_and_what_came_next() {
    assert!(!Trigger::Manual.automatic());
    assert!(!Trigger::Found.automatic());
    assert!(apply("shop").automatic());
    assert!(Trigger::Restore { from: "x".into() }.automatic());
    assert_eq!(apply("shop").before(), "before Apply Changes to shop");
    assert_eq!(Trigger::Agent { app: "shop".into(), client: "Copilot".into() }.before(), "before Copilot changed shop");
    let json = serde_json::to_value(Trigger::ImageUpdate { image: "postgres:17".into() }).unwrap();
    assert_eq!(json, json!({ "kind": "imageUpdate", "image": "postgres:17" }));
}

#[test]
fn settings_start_safe_and_stay_in_range() {
    let s = Settings::default();
    assert!(s.automatic);
    assert_eq!((s.keep, s.max_total_bytes, s.max_volume_bytes), (3, 10 * GB, GB));
    let wild = Settings { automatic: true, keep: 0, max_total_bytes: 1, max_volume_bytes: u64::MAX }.clamped();
    assert_eq!((wild.keep, wild.max_total_bytes, wild.max_volume_bytes), (1, GB / 2, 500 * GB));
    // A file from before a setting existed takes the default for it.
    let partial: Settings = serde_json::from_value(json!({ "keep": 5 })).unwrap();
    assert!(partial.automatic && partial.keep == 5 && partial.max_volume_bytes == GB);
}

#[test]
fn sizes_read_the_way_the_rest_of_quayside_writes_them() {
    assert_eq!(bytes_text(512), "512 B");
    assert_eq!(bytes_text(61_300_000), "61.3 MB");
    assert_eq!(bytes_text(1_000_000_000), "1.0 GB");
    assert_eq!(bytes_text(250_000_000_000), "250 GB");
}

#[test]
fn backups_round_trip_compressed_and_encrypted() {
    let tar: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let (plain, file) = pipeline::encode(&tar[..], Vec::new(), None, |_| {}).unwrap();
    assert_eq!(plain.tar_bytes, tar.len() as u64);
    assert_eq!(plain.bytes, file.len() as u64);
    assert!(pipeline::is_zstd(&file) && file.len() < tar.len());
    assert_eq!(plain.sha256, format!("sha256:{}", pipeline::hex(&<sha2::Sha256 as sha2::Digest>::digest(&file))));
    let mut out = Vec::new();
    let decoded = pipeline::decode(&file[..], &mut out, None, |_| {}).unwrap();
    assert_eq!(out, tar);
    assert_eq!((decoded.bytes, decoded.sha256.as_str()), (plain.bytes, plain.sha256.as_str()));

    let secret = || Some(SecretString::from("correct horse battery".to_string()));
    let (sealed, file) = pipeline::encode_with(&tar[..], Vec::new(), secret(), 10, |_| {}).unwrap();
    assert!(pipeline::is_age(&file));
    let mut out = Vec::new();
    let opened = pipeline::decode(&file[..], &mut out, secret(), |_| {}).unwrap();
    assert_eq!(out, tar);
    assert_eq!(opened.sha256, sealed.sha256);

    let wrong = pipeline::decode(&file[..], &mut Vec::new(), Some(SecretString::from("not the one".to_string())), |_| {}).unwrap_err();
    assert_eq!(wrong.to_string(), "The passphrase doesn't open this backup.");
    let missing = pipeline::decode(&file[..], &mut Vec::new(), None, |_| {}).unwrap_err();
    assert!(missing.to_string().contains("Enter its passphrase"));

    // Export's plain tar files import as they are.
    let mut out = Vec::new();
    pipeline::decode(&b"plain tar bytes"[..], &mut out, None, |_| {}).unwrap();
    assert_eq!(out, b"plain tar bytes");
}

#[test]
fn channels_carry_a_stream_between_threads() {
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(2);
    let reader = std::thread::spawn(move || {
        let mut all = Vec::new();
        pipeline::ChannelReader::new(rx).read_to_end(&mut all).map(|_| all)
    });
    for chunk in [b"abc".to_vec(), b"def".to_vec()] {
        tx.blocking_send(Ok(chunk)).unwrap();
    }
    drop(tx);
    assert_eq!(reader.join().unwrap().unwrap(), b"abcdef");

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let writer = std::thread::spawn(move || {
        let mut w = pipeline::ChannelWriter::new(tx);
        w.write_all(&vec![7u8; pipeline::CHUNK + 10])?;
        w.flush()
    });
    writer.join().unwrap().unwrap();
    let mut total = 0;
    while let Ok(chunk) = rx.try_recv() {
        total += chunk.len();
    }
    assert_eq!(total, pipeline::CHUNK + 10);
}

#[test]
fn backup_files_are_named_for_the_volume_and_never_overwrite() {
    let dir = temp("names");
    let at = 1_798_459_200_000;
    let (archive, manifest) = backup::file_names(&dir, "shop_pgdata", at, false);
    assert_eq!((archive.as_str(), manifest.as_str()), ("shop_pgdata-20261228-120000.tar.zst", "shop_pgdata-20261228-120000.json"));
    std::fs::write(dir.join(&archive), b"x").unwrap();
    let (again, _) = backup::file_names(&dir, "shop_pgdata", at, true);
    assert_eq!(again, "shop_pgdata-20261228-120000-1.tar.zst.age");
    let _ = std::fs::remove_dir_all(&dir);
}

fn manifest(archive: &str, schedule: Option<&str>, created_ms: u64) -> Manifest {
    Manifest {
        format: backup::FORMAT.into(),
        version: 1,
        volume: "data".into(),
        engine: EngineKind::Docker,
        created_ms,
        created: backup::rfc3339(created_ms),
        labels: BTreeMap::new(),
        archive: archive.into(),
        media_type: backup::MEDIA_TYPE.into(),
        bytes: 1,
        sha256: "sha256:00".into(),
        tar_bytes: 1,
        encrypted: false,
        key: None,
        schedule: schedule.map(str::to_string),
        quayside: "0.12.0".into(),
    }
}

#[test]
fn a_schedule_removes_only_its_own_older_backups() {
    let dir = temp("rotate");
    for (i, schedule) in [(1, Some("s1")), (2, Some("s1")), (3, Some("s1")), (4, Some("other")), (5, None)] {
        let archive = format!("data-{i}.tar.zst");
        std::fs::write(dir.join(&archive), b"x").unwrap();
        crate::persist::write_json(&dir.join(format!("data-{i}.json")), &manifest(&archive, schedule, i)).unwrap();
    }
    std::fs::write(dir.join("notes.json"), br#"{"format":"something else"}"#).unwrap();
    assert_eq!(backup::rotate(&dir, "s1", 2), ["data-1.tar.zst"]);
    let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left.len(), 9, "{left:?}");
    assert!(!left.contains(&"data-1.json".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_manifest_cant_point_outside_its_folder() {
    let dir = temp("escape");
    for (i, archive) in ["../secret.tar", "C:\\Windows\\x.tar", "sub/x.tar", ".."].iter().enumerate() {
        let path = dir.join(format!("m{i}.json"));
        crate::persist::write_json(&path, &manifest(archive, None, 1)).unwrap();
        assert!(backup::read_manifest(&path).is_none(), "{archive}");
    }
    let path = dir.join("ok.json");
    crate::persist::write_json(&path, &manifest("data.tar.zst", None, 1)).unwrap();
    assert!(backup::read_manifest(&path).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn imports_find_the_manifest_beside_an_archive_and_see_through_its_name() {
    let dir = temp("inspect");
    let vault = Memory::default();
    let (_, file) = pipeline::encode_with(&b"tar"[..], Vec::new(), Some(SecretString::from("a long passphrase".to_string())), 10, |_| {}).unwrap();
    std::fs::write(dir.join("shop_pgdata-20261228-120000.tar.zst.age"), &file).unwrap();
    let mut m = manifest("shop_pgdata-20261228-120000.tar.zst.age", None, 1);
    m.volume = "shop_pgdata".into();
    m.encrypted = true;
    m.key = Some("0123456789abcdef".into());
    crate::persist::write_json(&dir.join("shop_pgdata-20261228-120000.json"), &m).unwrap();
    let found = backup::inspect_file(&vault, &dir.join("shop_pgdata-20261228-120000.tar.zst.age").display().to_string()).unwrap();
    assert_eq!((found.format.as_str(), found.encrypted, found.key_known, found.volume.as_deref()), ("age", true, false, Some("shop_pgdata")));
    vault.set("0123456789abcdef", "a long passphrase").unwrap();
    let by_manifest = backup::inspect_file(&vault, &dir.join("shop_pgdata-20261228-120000.json").display().to_string()).unwrap();
    assert!(by_manifest.key_known && by_manifest.archive.ends_with(".tar.zst.age"));

    std::fs::write(dir.join("old-export.tar"), b"tar").unwrap();
    let export = backup::inspect_file(&vault, &dir.join("old-export.tar").display().to_string()).unwrap();
    assert_eq!((export.format.as_str(), export.volume.as_deref(), export.manifest.is_none()), ("tar", Some("old-export"), true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn passphrases_live_in_the_vault_and_only_their_ids_in_the_state_file() {
    let dir = temp("keys");
    let vault = Memory::default();
    assert!(keys::remember(&dir, &vault, "data", "short").is_err());
    let id = keys::remember(&dir, &vault, "data", "a long passphrase").unwrap();
    assert!(keys::valid_id(&id));
    assert!(keys::passphrase(&vault, &id).unwrap().is_some());
    assert_eq!(keys::latest_for(&dir, "data"), Some(id.clone()));
    let file = std::fs::read_to_string(dir.join("savepoints.json")).unwrap();
    assert!(file.contains(&id) && !file.contains("a long passphrase"));

    store::update(&dir, |s| s.schedules.push(schedule("s1", Some(&id)))).unwrap();
    assert!(keys::forget(&dir, &vault, &id).unwrap_err().to_string().contains("Remove the schedule"));
    store::update(&dir, |s| s.schedules.clear()).unwrap();
    keys::forget(&dir, &vault, &id).unwrap();
    assert!(keys::passphrase(&vault, &id).unwrap().is_none());
    assert!(store::load(&dir).keys.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

fn schedule(id: &str, key: Option<&str>) -> Schedule {
    Schedule {
        id: id.into(),
        engine: EngineKind::Docker,
        volume: "data".into(),
        folder: "D:\\Backups".into(),
        every: Every::Day,
        keep: 7,
        key: key.map(str::to_string),
        stop: false,
        enabled: true,
        created_ms: 0,
        next_ms: 0,
        last: None,
    }
}

#[test]
fn schedules_run_a_period_on_or_from_now_when_they_fell_behind() {
    let day = Every::Day.ms();
    assert_eq!(next_after(1_000, 1_500, Every::Day), 1_000 + day);
    assert_eq!(next_after(1_000, 1_000 + 3 * day, Every::Day), 1_000 + 4 * day, "a PC that slept through three");
    assert_eq!(Every::Week.ms(), 7 * day);
    let mut later = schedule("a", None);
    later.next_ms = 50;
    let mut sooner = schedule("b", None);
    sooner.next_ms = 20;
    sooner.enabled = false;
    assert_eq!(soonest(&[later.clone(), sooner]), Some(50), "an off schedule doesn't count");
    assert_eq!(soonest(&[]), None);
}

#[test]
fn registry_backups_are_artifacts_with_the_volume_in_their_annotations() {
    let labels = BTreeMap::from([("com.docker.compose.project".to_string(), "shop".to_string())]);
    let facts = oci::Facts { volume: "shop_pgdata", created_ms: 1_798_459_200_000, tar_bytes: 62_100_000, labels: &labels, key: Some("9f3c1e2d7a5b48d0") };
    let m = serde_json::to_value(oci::manifest("sha256:ab", 18_400_000, true, &facts)).unwrap();
    assert_eq!(m["mediaType"], oci::MANIFEST_TYPE);
    assert_eq!(m["artifactType"], backup::MEDIA_TYPE);
    assert_eq!(m["config"], json!({ "mediaType": oci::EMPTY_TYPE, "digest": oci::EMPTY_DIGEST, "size": 2, "data": "e30=" }));
    assert_eq!(m["layers"][0]["mediaType"], backup::MEDIA_TYPE_AGE);
    assert_eq!(m["layers"][0]["annotations"][oci::ANNOTATION_TITLE], "shop_pgdata.tar.zst.age");
    assert_eq!(m["annotations"][oci::ANNOTATION_VOLUME], "shop_pgdata");
    assert_eq!(m["annotations"][oci::ANNOTATION_CREATED], "2026-12-28T12:00:00Z");
    assert_eq!(m["annotations"][oci::ANNOTATION_KEY], "9f3c1e2d7a5b48d0");
    let plain = serde_json::to_value(oci::manifest("sha256:ab", 1, false, &oci::Facts { key: None, ..facts })).unwrap();
    assert_eq!(plain["layers"][0]["mediaType"], backup::MEDIA_TYPE);
    assert!(plain["annotations"].get(oci::ANNOTATION_KEY).is_none());
    // The empty config's digest is the digest of `{}`.
    assert_eq!(format!("sha256:{}", pipeline::hex(&<sha2::Sha256 as sha2::Digest>::digest(b"{}"))), oci::EMPTY_DIGEST);
}

#[test]
fn a_repository_without_a_tag_gets_one_from_the_volume_and_time() {
    let at = 1_798_459_200_000;
    let image = oci::target("127.0.0.1:5101/backups", "shop_pgdata", at).unwrap();
    assert_eq!((image.api.as_str(), image.repository.as_str(), image.reference.as_str()), ("127.0.0.1:5101", "backups", "shop_pgdata-20261228-120000"));
    assert_eq!(oci::display(&image), "127.0.0.1:5101/backups:shop_pgdata-20261228-120000");
    assert_eq!(oci::target("ghcr.io/me/backups:nightly", "x", at).unwrap().reference, "nightly");
    assert!(oci::target(&format!("ghcr.io/me/backups@sha256:{}", "a".repeat(64)), "x", at).is_err());
    assert_eq!(oci::display(&oci::target("me/backups:v1", "x", at).unwrap()), "me/backups:v1");
}

#[test]
fn the_state_file_keeps_a_bounded_history() {
    let dir = temp("history");
    store::update(&dir, |s| {
        for i in 0..(store::MAX_HISTORY as u64 + 20) {
            s.backups.push(store::Backup {
                id: i.to_string(),
                engine: EngineKind::Docker,
                volume: "data".into(),
                created_ms: i,
                destination: store::Destination::Folder { file: format!("D:\\{i}.tar.zst") },
                bytes: 1,
                tar_bytes: 1,
                encrypted: false,
                schedule: None,
                took_ms: 0,
            });
        }
    })
    .unwrap();
    let saved = store::load(&dir);
    assert_eq!(saved.backups.len(), store::MAX_HISTORY);
    assert_eq!(saved.backups[0].created_ms, store::MAX_HISTORY as u64 + 19, "newest first");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reads_the_save_points_and_schedules_0_12_0_wrote() {
    let saved: Saved = crate::persist::fixtures::load("v0.12.0/savepoints.json");
    assert_eq!(saved.settings, Settings::default());
    assert_eq!(saved.save_points.len(), 3);
    let first = &saved.save_points[0];
    assert_eq!((first.trigger.clone(), first.hold, first.group.as_deref()), (apply("shop"), Hold::Stopped, Some("g19b6a1c2f50a1b2")));
    assert_eq!(saved.save_points[1].note.as_deref(), Some("Before the orders migration"));
    assert_eq!(saved.save_points[2].trigger, Trigger::Restore { from: "quayside-sp-scratch-home-20261226-120000".into() });
    let schedule = &saved.schedules[0];
    assert_eq!((schedule.every, schedule.keep, schedule.key.as_deref()), (Every::Day, 7, Some("9f3c1e2d7a5b48d0")));
    assert_eq!(schedule.last.as_ref().map(|l| l.status), Some(store::RunStatus::Done));
    assert!(matches!(&saved.backups[1].destination, store::Destination::Registry { reference, .. } if reference.starts_with("ghcr.io/")));
    assert_eq!(saved.keys[0].volume, "shop_pgdata");
}

#[test]
fn reads_the_backup_manifest_0_12_0_wrote() {
    let m: Manifest = crate::persist::fixtures::load("v0.12.0/backup-manifest.json");
    assert_eq!((m.format.as_str(), m.version, m.volume.as_str()), (backup::FORMAT, 1, "shop_pgdata"));
    assert!(m.encrypted && m.media_type == backup::MEDIA_TYPE_AGE);
    assert_eq!(m.schedule.as_deref(), Some("s4f1c2a9b7e3d"));
}

#[tokio::test]
async fn outside_apply_changes_a_recreate_takes_nothing() {
    let backend = crate::engine::Backend { kind: EngineKind::Docker, exe: std::env::temp_dir().join("quayside-no-such-engine"), prefix: Vec::new() };
    let inspect = json!({ "State": { "Running": true }, "Mounts": [{ "Type": "volume", "Name": "data" }] });
    assert!(super::before_recreate(&backend, Some(&inspect), "web", &Default::default()).await.is_empty());
}

#[test]
fn taken_and_skipped_read_as_log_lines() {
    let taken = super::Taken {
        taken: vec![point("quayside-sp-data-20261228-120000", "data", 1, 1, apply("shop"))],
        skipped: vec![super::Skip { volume: "big".into(), reason: "big holds 3.2 GB, more than the 1.0 GB limit for automatic save points.".into() }],
    };
    assert_eq!(
        taken.lines(),
        [
            "save point of data taken: quayside-sp-data-20261228-120000",
            "no save point of big: big holds 3.2 GB, more than the 1.0 GB limit for automatic save points."
        ]
    );
    assert_eq!(taken.summary().as_deref(), Some("Save point of data taken (quayside-sp-data-20261228-120000)."));
    let _ = points::Take { trigger: &Trigger::Manual, group: None, app: None, hold: Hold::Running, held: &[], note: None };
}
