//! Live checks for save points and backups (docs/specs/w2-volume-backups.md), generated per engine
//! like the rest of the live suite:
//!
//! ```text
//! cargo test --lib -- --ignored savepoints::live --test-threads=1
//! ```
//!
//! Each test names its volumes and containers from the test (`live::named`), and removes every
//! volume, save point, container and file it made. Save points are hidden volumes Quayside names
//! itself, so each test registers the ones it takes, to go when it ends however it ends. The
//! registry runs in the engine, published on 127.0.0.1.

use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

use age::secrecy::SecretString;
use tokio_util::sync::CancellationToken;

use super::{
    Trigger, backup, copy,
    oci::{self, Descriptor},
    points::{self, Target},
    store::{self, Hold},
};
use crate::{
    engine::{Backend, ObjectType, compose, debug::Toolbox, model::EngineKind},
    live::{args, named, run, temp_dir},
};

/// registry:2, pinned: where registry backups go in these tests.
const REGISTRY: &str = "docker.io/library/registry@sha256:a3d8aaa63ed8681a604f1dea0aa03f100d5895b6a58ace528858a7b332415373";

crate::live::on_every_engine!(
    save_points_keep_owners_and_links_and_restore_in_place,
    apply_changes_takes_a_save_point_before_it_recreates,
    an_app_save_point_holds_the_app_while_it_copies,
    backups_go_to_a_folder_and_come_back,
    backups_go_to_a_registry_and_come_back,
    a_gigabyte_save_point_is_quick,
);

/// Registers every save point of the test's volumes to go when the test ends, after a step that may
/// have taken one: Quayside names them `quayside-sp-<volume>-<time>`, which the test's name alone
/// doesn't find.
async fn register_save_points(b: &Backend) {
    let ours = format!("{}{}-", copy::PREFIX, crate::live::name());
    for v in copy::all_volumes(b).await.unwrap_or_default() {
        if v.name.starts_with(&ours) {
            crate::live::made(crate::live::Made::Volume(v.name));
        }
    }
}

/// A host port for this engine, so something left behind on one doesn't block another.
fn port(b: &Backend, base: u16) -> u16 {
    base + match b.kind {
        EngineKind::Wslc => 0,
        EngineKind::Docker => 10,
        EngineKind::Podman => 20,
        EngineKind::Apple => 30,
        EngineKind::WindowsContainers => 40,
    }
}

async fn busybox(b: &Backend) {
    copy::helper_image(b, &CancellationToken::new(), &mut |_| {}).await.unwrap();
}

/// Runs a script in a throwaway BusyBox with `volume` at /v.
async fn sh(b: &Backend, volume: &str, script: &str) -> String {
    run(b, &["run", "--rm", "--volume", &format!("{volume}:/v"), Toolbox::Busybox.image(), "sh", "-c", script]).await
}

/// What's in a volume: each path with its owner, mode, size, link count and target, sorted.
async fn listing(b: &Backend, volume: &str) -> String {
    let out = sh(
        b,
        volume,
        "cd /v && find . -mindepth 1 | sort | while read f; do stat -c '%n %u:%g %a %s %h' \"$f\"; if [ -L \"$f\" ]; then readlink \"$f\"; fi; done",
    )
    .await;
    out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Files with owners, modes, a hard link, a symbolic link and an empty folder.
async fn fill(b: &Backend, volume: &str) {
    sh(b, volume, "cd /v && mkdir -p d e && echo hello > d/a && ln d/a d/hard && ln -s a d/sym && chown 999:998 d/a && chmod 640 d/a && chown 70:70 e && chmod 1777 e && head -c 300000 /dev/urandom > blob").await;
}

async fn clean(b: &Backend, dir: &Path, volumes: &[&str]) {
    let points: Vec<String> = copy::all_volumes(b)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|v| v.name)
        .filter(|n| copy::is_save_point(n) && volumes.iter().any(|v| n.starts_with(&format!("{}{v}-", copy::PREFIX))))
        .collect();
    for p in points {
        let _ = copy::remove(b, &p).await;
    }
    for v in volumes {
        let _ = b.remove(ObjectType::Volume, v, true).await;
    }
    // On Windows a virus scanner can hold a file it just saw for a moment, which leaves the folder
    // behind, so the removal is tried again for a few seconds.
    for _ in 0..20 {
        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A save point keeps owners, permissions, hard and symbolic links; lists hide it; a restore
/// stops the container using the volume, keeps a save point of what was there, puts the data back
/// and starts it again; deleting removes the hidden volume.
async fn save_points_keep_owners_and_links_and_restore_in_place(b: Backend) {
    busybox(&b).await;
    let dir = temp_dir(&format!("sp-restore-{:?}", b.kind));
    let (volume, user) = (named("data"), named("user"));
    let _ = b.remove(ObjectType::Container, &user, true).await;
    clean(&b, &dir, &[&volume]).await;
    let _ = std::fs::create_dir_all(&dir);
    b.create_volume(&volume).await.unwrap();
    fill(&b, &volume).await;
    let before = listing(&b, &volume).await;
    assert!(before.contains("./d/hard 999:998 640 6 2") && before.contains("./d/sym") && before.contains("./e 70:70 1777"), "{before}");
    run(&b, &["run", "--detach", "--name", &user, "--volume", &format!("{volume}:/data"), Toolbox::Busybox.image(), "sleep", "3600"]).await;

    let token = CancellationToken::new();
    let started = Instant::now();
    let point = points::take_manual(&b, &dir, &volume, Hold::Stopped, Some("live"), &token, &mut |l| eprintln!("  {l}")).await.unwrap();
    eprintln!("took {} in {:?}", point.id, started.elapsed());
    register_save_points(&b).await;
    assert!(copy::is_save_point(&point.id));
    assert_eq!(point.held, std::slice::from_ref(&user));
    assert!(point.size_bytes.unwrap() >= 300_000);
    assert!(b.containers().await.unwrap().iter().any(|c| c.name == user && c.state == crate::engine::model::ContainerState::Running), "the user runs again");
    assert_eq!(listing(&b, &point.id).await, before, "the copy keeps owners, modes and links");
    assert!(!b.volumes().await.unwrap().iter().any(|v| v.name == point.id), "lists hide save points");
    let view = points::list(&b, &dir, Some(&volume)).await.unwrap();
    assert_eq!(view.save_points.len(), 1);
    assert_eq!(view.save_points[0].note.as_deref(), Some("live"));

    sh(&b, &volume, "rm -rf /v/d && echo changed > /v/new").await;
    let plan = points::plan(&b, &dir, &Target::One { id: point.id.clone() }).await.unwrap();
    assert_eq!(plan.stops, std::slice::from_ref(&user));
    let restored = points::restore(&b, &dir, &Target::One { id: point.id.clone() }, true, &token, &mut |l| eprintln!("  {l}")).await.unwrap();
    register_save_points(&b).await;
    assert_eq!(restored.restarted, std::slice::from_ref(&user));
    assert_eq!(restored.kept.len(), 1, "a save point of what was there before");
    assert_eq!(listing(&b, &volume).await, before);
    assert_eq!(sh(&b, &restored.kept[0].id, "cat /v/new").await.trim(), "changed");
    assert!(store::load(&dir).save_points.iter().any(|p| p.id == point.id && p.restored_ms.is_some()));

    // A save point of a volume that's gone makes it again.
    b.remove(ObjectType::Container, &user, true).await.unwrap();
    b.remove(ObjectType::Volume, &volume, false).await.unwrap();
    points::restore(&b, &dir, &Target::One { id: point.id.clone() }, true, &token, &mut |_| {}).await.unwrap();
    register_save_points(&b).await;
    assert_eq!(listing(&b, &volume).await, before);

    let ids: Vec<String> = points::list(&b, &dir, None).await.unwrap().save_points.iter().filter(|p| p.volume == volume).map(|p| p.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    points::delete(&b, &dir, &ids).await.unwrap();
    assert!(!copy::all_volumes(&b).await.unwrap().iter().any(|v| ids.contains(&v.name)));
    assert!(points::delete(&b, &dir, std::slice::from_ref(&volume)).await.is_err(), "only save points can be deleted here");
    clean(&b, &dir, &[&volume]).await;
}

/// Apply Changes recreates a service whose settings changed: inside `guarding`, the volume it
/// mounts gets a save point first, in one group; outside it, nothing is taken.
async fn apply_changes_takes_a_save_point_before_it_recreates(b: Backend) {
    busybox(&b).await;
    let dir = temp_dir(&format!("sp-apply-{:?}", b.kind));
    let app = named("app");
    let file = dir.join("compose.yaml");
    let compose_text = |greeting: &str| {
        format!(
            "name: {app}\nservices:\n  db:\n    image: {}\n    command: [\"sh\", \"-c\", \"echo $$GREETING > /data/hello; sleep 3600\"]\n    environment:\n      GREETING: {greeting}\n    volumes: [\"data:/data\"]\nvolumes:\n  data: {{}}\n",
            Toolbox::Busybox.image()
        )
    };
    std::fs::write(&file, compose_text("one")).unwrap();
    let project = compose::load(&file).unwrap();
    let volume = format!("{app}_data");
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = crate::apps::down(&b, &app, Some(&project), true, &token, &mut log).await;
    clean(&b, &dir.join("state"), &[&volume]).await;
    crate::apps::up(&b, &project, false, &token, &mut log).await.unwrap();

    std::fs::write(&file, compose_text("two")).unwrap();
    let changed = compose::load(&file).unwrap();
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    // `before` reads the state folder Quayside was given; the tests give it this one.
    let taken = super::points::automatic(&b, &state, &Trigger::ApplyChanges { app: app.clone() }, std::slice::from_ref(&volume), "g-live", &token).await;
    register_save_points(&b).await;
    assert_eq!(taken.taken.len(), 1, "{:?}", taken.skipped);
    assert_eq!(taken.taken[0].group.as_deref(), Some("g-live"));
    assert_eq!(taken.taken[0].app.as_deref(), Some(app.as_str()), "the app comes from the volume's Compose labels");
    crate::apps::up(&b, &changed, false, &token, &mut log).await.unwrap();
    // Unguarded, Apply Changes took nothing more.
    assert_eq!(points::list(&b, &state, Some(&volume)).await.unwrap().save_points.len(), 1);
    // Guarded, it does, before the container goes.
    std::fs::write(&file, compose_text("three")).unwrap();
    let again = compose::load(&file).unwrap();
    let mut lines = Vec::new();
    let mut keep = |line: String| lines.push(line);
    super::guarding(b.kind, Trigger::ApplyChanges { app: app.clone() }, crate::apps::up(&b, &again, false, &token, &mut keep)).await.unwrap();
    register_save_points(&b).await;
    assert!(lines.iter().any(|l| l.contains("save point of") || l.contains("no save point of")), "{lines:?}");

    crate::apps::down(&b, &app, Some(&again), true, &token, &mut log).await.unwrap();
    for p in points::list(&b, &state, None).await.unwrap().save_points.iter().filter(|p| p.volume == volume) {
        let _ = copy::remove(&b, &p.id).await;
    }
    clean(&b, &dir, &[&volume]).await;
}

/// An app's save point copies every volume its containers mount, in one group, and puts the
/// containers back as they were: stopped and started, or paused and resumed where the engine can.
async fn an_app_save_point_holds_the_app_while_it_copies(b: Backend) {
    busybox(&b).await;
    let dir = temp_dir(&format!("sp-app-{:?}", b.kind));
    let app = named("pair");
    let (one, two) = (format!("{app}_one"), format!("{app}_two"));
    let containers = [format!("{app}-a-1"), format!("{app}-b-1")];
    for c in &containers {
        let _ = b.remove(ObjectType::Container, c, true).await;
    }
    clean(&b, &dir, &[&one, &two]).await;
    let _ = std::fs::create_dir_all(&dir);
    for (c, v, service) in [(&containers[0], &one, "a"), (&containers[1], &two, "b")] {
        b.create_volume(v).await.unwrap();
        sh(&b, v, &format!("echo {v} > /v/name")).await;
        run(
            &b,
            &[
                "run",
                "--detach",
                "--name",
                c,
                "--label",
                &format!("com.docker.compose.project={app}"),
                "--label",
                &format!("com.docker.compose.service={service}"),
                "--volume",
                &format!("{v}:/data"),
                Toolbox::Busybox.image(),
                "sleep",
                "3600",
            ],
        )
        .await;
    }
    let token = CancellationToken::new();
    let can_pause = !matches!(b.kind, EngineKind::Wslc | EngineKind::Apple);
    let hold = if can_pause { Hold::Paused } else { Hold::Stopped };
    let taken = points::take_app(&b, &dir, &app, hold, &token, &mut |l| eprintln!("  {l}")).await.unwrap();
    register_save_points(&b).await;
    assert_eq!(taken.taken.len(), 2, "{:?}", taken.skipped);
    let group = taken.taken[0].group.clone().unwrap();
    assert!(taken.taken.iter().all(|p| p.group.as_deref() == Some(group.as_str()) && p.hold == hold && p.held.len() == 2));
    let running =
        b.containers().await.unwrap().into_iter().filter(|c| containers.contains(&c.name) && c.state == crate::engine::model::ContainerState::Running).count();
    assert_eq!(running, 2, "both run again");
    if !can_pause {
        let refused = points::take_app(&b, &dir, &app, Hold::Paused, &token, &mut |_| {}).await;
        assert!(matches!(refused, Err(crate::engine::error::EngineError::Unsupported(_))), "{refused:?}");
    }

    sh(&b, &one, "echo changed > /v/name").await;
    sh(&b, &two, "echo changed > /v/name").await;
    points::restore(&b, &dir, &Target::Group { group }, false, &token, &mut |_| {}).await.unwrap();
    assert_eq!(sh(&b, &one, "cat /v/name").await.trim(), one);
    assert_eq!(sh(&b, &two, "cat /v/name").await.trim(), two);
    for c in &containers {
        let _ = b.remove(ObjectType::Container, c, true).await;
    }
    clean(&b, &dir, &[&one, &two]).await;
}

/// A backup to a folder writes the archive and its manifest; it imports into a new volume with
/// the same files, encrypted or not; a wrong passphrase imports nothing and leaves no volume; an
/// import over a volume keeps a save point of what was there.
async fn backups_go_to_a_folder_and_come_back(b: Backend) {
    busybox(&b).await;
    let dir = temp_dir(&format!("sp-folder-{:?}", b.kind));
    let state = dir.join("state");
    let out = dir.join("out");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let (volume, back, sealed) = (named("src"), named("back"), named("sealed"));
    clean(&b, &dir.join("none"), &[&volume, &back, &sealed]).await;
    b.create_volume(&volume).await.unwrap();
    fill(&b, &volume).await;
    let before = listing(&b, &volume).await;
    let token = CancellationToken::new();

    let started = Instant::now();
    let (made, manifest) = backup::to_folder(&b, &state, &volume, &out, None, false, None, &token, &mut |_| {}).await.unwrap();
    eprintln!("backed up {} ({} bytes of tar into {}) in {:?}", volume, manifest.tar_bytes, manifest.bytes, started.elapsed());
    let archive = out.join(&manifest.archive);
    assert!(archive.is_file() && !out.join(format!("{}.part", manifest.archive)).exists());
    assert_eq!(std::fs::metadata(&archive).unwrap().len(), manifest.bytes);
    assert!(backup::read_manifest(&out.join(format!("{}.json", made.id))).is_some());
    let imported = backup::import_file(
        &b,
        &state,
        &super::keys::Memory::default(),
        &archive.display().to_string(),
        &backup::Into::New { name: back.clone() },
        None,
        &token,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert!(imported.verified);
    assert_eq!(listing(&b, &back).await, before, "the import has the same files, owners and links");

    let secret = || SecretString::from("a long passphrase".to_string());
    let passphrase = backup::Passphrase { key: Some("0123456789abcdef".into()), secret: secret() };
    let (_, manifest) = backup::to_folder(&b, &state, &volume, &out, Some(passphrase), false, Some("s-live"), &token, &mut |_| {}).await.unwrap();
    assert!(manifest.encrypted && manifest.archive.ends_with(".tar.zst.age"));
    let archive = out.join(&manifest.archive).display().to_string();
    let vault = super::keys::Memory::default();
    let wrong = backup::import_file(
        &b,
        &state,
        &vault,
        &archive,
        &backup::Into::New { name: sealed.clone() },
        Some(SecretString::from("not this one".to_string())),
        &token,
        &mut |_| {},
    )
    .await;
    assert!(wrong.unwrap_err().to_string().contains("passphrase doesn't open"));
    assert!(copy::labels(&b, &sealed).await.unwrap().is_none(), "a failed import leaves no volume behind");
    use super::keys::Vault;
    vault.set("0123456789abcdef", "a long passphrase").unwrap();
    backup::import_file(&b, &state, &vault, &archive, &backup::Into::New { name: sealed.clone() }, None, &token, &mut |_| {}).await.unwrap();
    assert_eq!(listing(&b, &sealed).await, before, "the passphrase from the vault opens it");

    sh(&b, &back, "echo extra > /v/extra").await;
    let over = backup::import_file(&b, &state, &vault, &archive, &backup::Into::Replace { volume: back.clone(), keep: true }, None, &token, &mut |_| {})
        .await
        .unwrap();
    register_save_points(&b).await;
    assert_eq!(listing(&b, &back).await, before, "an import over a volume replaces what's there");
    let kept = over.kept.expect("a save point of what was there");
    assert_eq!(sh(&b, &kept.id, "cat /v/extra").await.trim(), "extra");
    assert_eq!(backup::rotate(&out, "s-live", 1).len(), 0, "one backup from this schedule, kept");
    let _ = copy::remove(&b, &kept.id).await;
    clean(&b, &dir, &[&volume, &back, &sealed]).await;
}

/// A backup to a registry in the engine, published on 127.0.0.1, is an artifact with the archive
/// as its layer; it imports into a new volume with the same files, checked against its digest.
async fn backups_go_to_a_registry_and_come_back(b: Backend) {
    busybox(&b).await;
    crate::live::ensure_image(&b, REGISTRY).await;
    let dir = temp_dir(&format!("sp-registry-{:?}", b.kind));
    let registry = named("registry");
    let (volume, back) = (named("pushed"), named("pulled"));
    let _ = b.remove(ObjectType::Container, &registry, true).await;
    clean(&b, &dir.join("none"), &[&volume, &back]).await;
    let port = port(&b, 5180);
    let store = format!("{registry}-store");
    let _ = b.remove(ObjectType::Volume, &store, true).await;
    run(
        &b,
        &["run", "--detach", "--name", &registry, "--publish", &format!("127.0.0.1:{port}:5000"), "--volume", &format!("{store}:/var/lib/registry"), REGISTRY],
    )
    .await;
    let base = format!("127.0.0.1:{port}");
    // The registry answers once it's up.
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let ready = Instant::now();
    while !matches!(http.get(format!("http://{base}/v2/")).send().await, Ok(r) if r.status().is_success()) {
        assert!(ready.elapsed() < Duration::from_secs(60), "the registry didn't answer on {base}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    b.create_volume(&volume).await.unwrap();
    fill(&b, &volume).await;
    let before = listing(&b, &volume).await;
    let token = CancellationToken::new();

    assert!(oci::probe(&format!("{base}/backups"), &volume).await.unwrap().contains("lets Quayside write"));
    let started = Instant::now();
    let made = oci::push(&b, &dir, &volume, &format!("{base}/backups"), None, false, &token, &mut |_| {}).await.unwrap();
    eprintln!("pushed {volume} in {:?}", started.elapsed());
    let crate::savepoints::store::Destination::Registry { reference, digest } = &made.destination else { panic!("{made:?}") };
    assert!(reference.starts_with(&format!("{base}/backups:{volume}-")) && digest.starts_with("sha256:"));
    let remote = oci::inspect(&super::keys::Memory::default(), reference).await.unwrap();
    assert_eq!((remote.volume.as_deref(), remote.encrypted, remote.bytes), (Some(volume.as_str()), false, made.bytes));
    let layer: &Descriptor = remote.layer.as_ref().unwrap();
    assert_eq!(layer.media_type, backup::MEDIA_TYPE);

    let imported =
        oci::import(&b, &dir, &super::keys::Memory::default(), reference, &backup::Into::New { name: back.clone() }, None, &token, &mut |_| {}).await.unwrap();
    assert!(imported.verified);
    assert_eq!(listing(&b, &back).await, before);
    let labels: BTreeMap<String, String> = copy::labels(&b, &back).await.unwrap().unwrap();
    assert!(!labels.contains_key(copy::LABEL), "an imported volume isn't a save point");

    let _ = b.remove(ObjectType::Container, &registry, true).await;
    clean(&b, &dir, &[&volume, &back, &store]).await;
}

/// The spec's budget: a save point of a 1 GB volume in under 20 seconds on an SSD.
async fn a_gigabyte_save_point_is_quick(b: Backend) {
    busybox(&b).await;
    let dir = temp_dir(&format!("sp-gigabyte-{:?}", b.kind));
    let volume = named("gigabyte");
    clean(&b, &dir.join("none"), &[&volume]).await;
    b.create_volume(&volume).await.unwrap();
    // 1,000 files of 1 MB, from /dev/urandom so nothing about them is cheap to copy.
    let made = Instant::now();
    b.run(
        args(&[
            "run",
            "--rm",
            "--volume",
            &format!("{volume}:/v"),
            Toolbox::Busybox.image(),
            "sh",
            "-c",
            "i=0; while [ $i -lt 1000 ]; do head -c 1000000 /dev/urandom > /v/f$i; i=$((i+1)); done; sync",
        ]),
        Duration::from_secs(600),
    )
    .await
    .unwrap();
    eprintln!("wrote 1 GB in {:?}", made.elapsed());
    let token = CancellationToken::new();
    let started = Instant::now();
    let point = points::take_manual(&b, &dir, &volume, Hold::Running, None, &token, &mut |l| eprintln!("  {:>6} ms  {l}", started.elapsed().as_millis()))
        .await
        .unwrap();
    let took = started.elapsed();
    register_save_points(&b).await;
    let started = Instant::now();
    points::restore(&b, &dir, &Target::One { id: point.id.clone() }, false, &token, &mut |_| {}).await.unwrap();
    let restored = started.elapsed();
    eprintln!(
        "{}: a save point of {} took {took:?} (the copy alone {} ms); restoring it took {restored:?}",
        b.kind.display_name(),
        points::bytes_text(point.size_bytes.unwrap_or(0)),
        point.took_ms
    );
    assert!(point.size_bytes.unwrap() >= 1_000_000_000);
    // On a busy PC or a shared runner every engine call slows down, so the budget holds only with
    // QUAYSIDE_LIVE_BUDGETS set; otherwise the time is printed.
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(took < Duration::from_secs(20), "a 1 GB save point in under 20 s, not {took:?}");
    }
    let _ = copy::remove(&b, &point.id).await;
    clean(&b, &dir, &[&volume]).await;
}
