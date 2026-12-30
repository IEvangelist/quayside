//! Live: an image whose tag moved since it was pulled is found, previewed, updated with the container
//! on it recreated, and rolled back, on every engine; and 100 tags are checked within the budget in
//! docs/performance.md. The tags are old alpine patch releases nothing else here uses, and any of
//! them already on the engine is left alone.

use std::time::Instant;

use tokio_util::sync::CancellationToken;

use super::{Status, apply, check, find_listed, preview, target, updates};
use crate::{
    engine::{Backend, EnvVar, ObjectType, RunSpec, VolumeSpec, model::EngineKind},
    live::{self, Made, on_every_engine, run, temp_dir},
};

/// Stands in for a pull from before the tag moved: `STALE` is tagged on this image. Both are
/// named in full, as Podman needs, and an update finds them by the short names engines list.
const OLDER: &str = "docker.io/library/alpine:3.17.2";
const STALE: &str = "docker.io/library/alpine:3.17.3";

/// A small image that declares `VOLUME /data`: redis:7-alpine as Docker Hub had it on 30 December
/// 2026, pinned so every run gets the same one.
const REDIS: &str = "docker.io/library/redis@sha256:7f7d30b7fdd09467bac58198a1f166dd69789d348d4fe859cccb20e0cf287fbe";

/// 100 alpine tags published on Docker Hub, oldest first, skipping `OLDER` and `STALE`.
const HUNDRED: &str = "3.10.0 3.10.1 3.10.2 3.10.3 3.10.4 3.10.5 3.10.6 3.10.7 3.10.8 3.10.9 \
    3.11.0 3.11.2 3.11.3 3.11.5 3.11.6 3.11.7 3.11.8 3.11.9 3.11.10 3.11.11 3.11.12 3.11.13 \
    3.12.0 3.12.1 3.12.2 3.12.3 3.12.4 3.12.5 3.12.6 3.12.7 3.12.8 3.12.9 3.12.10 3.12.11 3.12.12 \
    3.13.0 3.13.1 3.13.2 3.13.3 3.13.4 3.13.5 3.13.6 3.13.7 3.13.8 3.13.9 3.13.10 3.13.11 3.13.12 \
    3.14.0 3.14.1 3.14.2 3.14.3 3.14.4 3.14.5 3.14.6 3.14.7 3.14.8 3.14.9 3.14.10 \
    3.15.0 3.15.1 3.15.2 3.15.3 3.15.4 3.15.5 3.15.6 3.15.7 3.15.8 3.15.9 3.15.10 3.15.11 \
    3.16.0 3.16.1 3.16.2 3.16.3 3.16.4 3.16.5 3.16.6 3.16.7 3.16.8 3.16.9 \
    3.17.0 3.17.1 3.17.4 3.17.5 3.17.6 3.17.7 3.17.8 3.17.9 3.17.10 \
    3.18.0 3.18.2 3.18.3 3.18.4 3.18.5 3.18.6 3.18.7 3.18.8 3.18.9 3.18.10";

/// The budget for checking 100 images on broadband.
const HUNDRED_WITHIN_SECONDS: u64 = 20;

async fn release(b: &Backend) -> String {
    run(b, &["exec", &live::name(), "cat", "/etc/alpine-release"]).await.trim().to_string()
}

async fn marker(b: &Backend) -> String {
    run(b, &["exec", &live::name(), "cat", "/data/marker"]).await.trim().to_string()
}

async fn write_marker(b: &Backend, text: &str) {
    run(b, &["exec", &live::name(), "sh", "-c", &format!("echo {text} > /data/marker")]).await;
}

/// `reference` as the engine lists it, which is how the window names it.
async fn listed(b: &Backend, reference: &str) -> String {
    let found = find_listed(b.images().await.unwrap(), &target(reference).unwrap());
    found.unwrap_or_else(|| panic!("{reference} isn't listed on {}", b.kind.display_name())).0
}

/// The save points Quayside took of the container's data, by the names of their volumes.
async fn save_points(b: &Backend) -> Vec<String> {
    let volume = live::named("data");
    match crate::savepoints::list(b, &crate::savepoints::data_dir(), Some(volume.as_str())).await {
        Ok(view) => view.save_points.into_iter().map(|point| point.id).collect(),
        Err(_) => Vec::new(),
    }
}

async fn tidy(b: &Backend) {
    let _ = b.remove(ObjectType::Container, &live::name(), true).await;
    let _ = b.untag(STALE).await;
    for point in save_points(b).await {
        let _ = b.remove(ObjectType::Volume, &point, true).await;
    }
    let _ = b.remove(ObjectType::Volume, &live::named("data"), true).await;
}

/// Runs a preview, an update or a roll back as the window's commands do: on one of the runtime's
/// workers, as you. The test's own frames aren't under it, so it gets the stack the app gives it.
async fn as_the_app<T: Send + 'static>(work: impl std::future::Future<Output = T> + Send + 'static) -> T {
    let you = crate::timeline::Scope::new(crate::timeline::Actor::You);
    tokio::spawn(crate::timeline::by(you, work)).await.unwrap()
}

on_every_engine!(live_update_and_roll_back, live_hundred_tags_within_the_budget, live_update_keeps_volume_and_settings);

/// What the recreate reads of the container now, as an update's preview does.
async fn as_recreated(b: &Backend, name: &str, image: &str) -> crate::engine::ops::Source {
    let id = b.containers().await.unwrap().into_iter().find(|c| c.name == name).map(|c| c.id).unwrap_or_else(|| panic!("{name} is gone"));
    b.recreate_source(&id, image).await.unwrap().1
}

async fn live_update_keeps_volume_and_settings(b: Backend) {
    let name = live::name();
    let network = live::named("net");
    // The tag the container runs, and the "new" one an update moves it to: the same image under
    // another name, so the update pulls nothing. Podman names a local tag localhost/….
    let tag = |t: &str| if b.kind == EngineKind::Podman { format!("localhost/{name}:{t}") } else { format!("{name}:{t}") };
    let (old, new) = (tag("old"), tag("new"));
    live::ensure_image(&b, REDIS).await;
    run(&b, &["tag", REDIS, &old]).await;
    run(&b, &["tag", REDIS, &new]).await;
    let image = b.inspect(ObjectType::Image, &old).await.unwrap()["Id"].as_str().unwrap().to_string();
    b.create_network(&network, false).await.unwrap();
    let spec = RunSpec {
        name: Some(name.clone()),
        image: old.clone(),
        hostname: Some("keeper".into()),
        labels: vec![EnvVar { key: "team".into(), value: "cache".into() }, EnvVar { key: "dev.quayside.live".into(), value: "kept".into() }],
        network: Some(network.clone()),
        network_aliases: vec!["cache".into()],
        ..Default::default()
    };
    b.run_container(&spec).await.unwrap();
    // redis's image declares /data, so the engine made an anonymous volume for it.
    let first = as_recreated(&b, &name, &image).await;
    let volume = first.mounts.iter().find(|m| m.target == "/data").map(|m| m.source.clone()).unwrap_or_default();
    assert!(crate::engine::origin::is_anonymous(&volume), "{:?}", first.mounts);
    live::made(Made::Volume(volume.clone()));
    run(&b, &["exec", &name, "sh", "-c", "echo before > /data/marker"]).await;

    for (step, to) in [("update", new.clone()), ("roll back", old.clone())] {
        let before = b.containers().await.unwrap().into_iter().find(|c| c.name == name).unwrap();
        let read = as_recreated(&b, &name, &image).await;
        assert!(read.omitted.is_empty(), "{step}: the preview lists nothing left out: {:?}", read.omitted);
        let (b2, image2, to2, was) = (b.clone(), image.clone(), to.clone(), before.clone());
        let (recreated, failed, lines) = as_the_app(async move {
            let mut lines = Vec::new();
            let mut log = |e: apply::UpdateEvent| {
                if let apply::UpdateEvent::Line { text } = e {
                    lines.push(text);
                }
            };
            let mut emit: &mut (dyn FnMut(apply::UpdateEvent) + Send) = &mut log;
            let done = Box::pin(apply::recreate(&b2, &[was], &image2, &to2, &CancellationToken::new(), &mut emit)).await;
            (done.names, done.failed, lines)
        })
        .await;
        assert_eq!(recreated, std::slice::from_ref(&name), "{step}: {failed:?} {lines:?}");
        let after = b.containers().await.unwrap().into_iter().find(|c| c.name == name).unwrap();
        assert_ne!(after.id, before.id, "{step}: a new container");
        assert!(after.image.ends_with(&format!("{name}:{}", to.rsplit(':').next().unwrap())), "{step}: on {to}, not {}", after.image);
        let read = as_recreated(&b, &name, &image).await;
        let mounted = read.mounts.iter().find(|m| m.target == "/data").map(|m| m.source.clone());
        assert_eq!(mounted.as_deref(), Some(volume.as_str()), "{step}: the same anonymous volume");
        assert_eq!(run(&b, &["exec", &name, "cat", "/data/marker"]).await.trim(), "before", "{step}: with the file in it");
        assert_eq!(run(&b, &["exec", &name, "hostname"]).await.trim(), "keeper", "{step}: its host name");
        let labels: Vec<(&str, &str)> = read.spec.labels.iter().map(|l| (l.key.as_str(), l.value.as_str())).collect();
        assert!(labels.contains(&("team", "cache")) && labels.contains(&("dev.quayside.live", "kept")), "{step}: its labels: {labels:?}");
        assert_eq!(read.spec.network.as_deref(), Some(network.as_str()), "{step}");
        assert!(read.spec.network_aliases.contains(&"cache".to_string()), "{step}: its alias: {:?}", read.spec.network_aliases);
    }
}

async fn live_update_and_roll_back(b: Backend) {
    // The container, and its data, which an update takes a save point of before replacing it.
    let (name, volume): (&str, &str) = (&live::name(), &live::named("data"));
    // An alpine tag someone pulled for real stays: OLDER isn't removed, and STALE, which the test
    // moves onto OLDER's image, is pulled again at the end. The ones the test pulls go however it ends.
    let had_older = b.inspect(ObjectType::Image, OLDER).await.is_ok();
    let had_stale = b.inspect(ObjectType::Image, STALE).await.is_ok();
    for (had, image) in [(had_older, OLDER), (had_stale, STALE)] {
        if !had {
            live::made(Made::Image(image.into()));
        }
    }
    tidy(&b).await;
    run(&b, &["pull", OLDER]).await;
    run(&b, &["tag", OLDER, STALE]).await;
    b.create_volume(volume).await.unwrap();
    let data_mount = VolumeSpec { source: volume.into(), target: "/data".into(), read_only: false };
    let spec = RunSpec { name: Some(name.into()), image: STALE.into(), command: Some("sleep 3600".into()), volumes: vec![data_mount], ..Default::default() };
    b.run_container(&spec).await.unwrap();
    assert_eq!(release(&b).await, "3.17.2");
    write_marker(&b, "before").await;
    let stale = listed(&b, STALE).await;

    let data = temp_dir("updates");
    let token = CancellationToken::new();
    let mut events = Vec::new();
    let summary = check(&b, &data, Some(&[STALE.to_string()]), true, &token, |e| events.push(e)).await.unwrap();
    assert_eq!((summary.checked, summary.available, summary.problems), (1, 1, 0), "{events:?}");
    let found = updates(&data, b.kind).checks.into_iter().find(|c| c.reference == stale).unwrap();
    assert_eq!(found.status, Status::UpdateAvailable, "{found:?}");
    assert!(found.published.is_some(), "Docker Hub says when the tag was pushed: {found:?}");
    let cli = |reference: &str| crate::cli::commands::images::report(&b, &data, Some(reference.to_string()), false, &token, |_| {});
    let shown = cli(&stale).await.unwrap();
    assert_eq!(shown["images"][0]["status"], "updateAvailable", "quayside images updates: {shown}");
    assert_eq!(shown["images"][0]["containers"], serde_json::json!([name]), "{shown}");
    let missing = cli("docker.io/library/alpine:0.0.0-quayside").await.unwrap_err();
    assert_eq!(missing.exit_code(), crate::cli::exit::NOT_FOUND, "{missing:?}");

    let (b2, data2, token2, latest) = (b.clone(), data.clone(), token.clone(), found.latest.clone());
    let previewed = as_the_app(async move { preview::preview(&b2, &data2, STALE, latest.as_deref(), &token2, |_| {}).await }).await.unwrap();
    assert_eq!(previewed.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [name]);
    assert!(previewed.layers.changed + previewed.layers.added >= 1, "{:?}", previewed.layers);
    assert!(previewed.layers.download_bytes > 1_000_000, "{:?}", previewed.layers);
    assert!(previewed.latest.created.is_some() && previewed.latest.digest == *found.latest.as_ref().unwrap());

    let started = Instant::now();
    let (b2, data2, token2, latest) = (b.clone(), data.clone(), token.clone(), found.latest.clone());
    let (outcome, lines) = as_the_app(async move {
        let mut lines = Vec::new();
        let outcome = apply::update(&b2, &data2, STALE, latest.as_deref(), true, &token2, &mut |e| {
            if let apply::UpdateEvent::Line { text } = e {
                lines.push(text);
            }
        })
        .await;
        (outcome, lines)
    })
    .await;
    let outcome = outcome.unwrap();
    if !had_stale {
        live::made(Made::Image(outcome.image_id.clone()));
    }
    // Quayside names its save points: they go with the rest, however the test ends.
    save_points(&b).await.into_iter().for_each(|point| live::made(Made::Volume(point)));
    eprintln!("updated in {:?}: {lines:#?}", started.elapsed());
    assert_eq!(outcome.reference, stale, "kept under the name the engine lists");
    assert_eq!(outcome.recreated, [name], "{lines:?}");
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(release(&b).await, "3.17.3", "the container runs the update");
    assert!(crate::pins::held(&outcome.previous_id).is_some(), "the replaced image is kept for a roll back");
    let saved = updates(&data, b.kind).undoable.first().and_then(|a| a.saved.clone());
    assert_eq!(saved.map(|s| s.volumes), Some(vec![volume.to_string()]), "a save point of its volume came first: {lines:?}");
    assert!(outcome.save_point.as_deref().is_some_and(|s| s.contains(volume)), "{:?}", outcome.save_point);
    assert_eq!(marker(&b).await, "before", "the data stays with the container");
    write_marker(&b, "after").await;
    let after = check(&b, &data, Some(&[STALE.to_string()]), true, &token, |_| {}).await.unwrap();
    assert_eq!((after.checked, after.available), (1, 0), "up to date once updated");
    let shown = cli(&stale).await.unwrap();
    assert_eq!(shown["images"][0]["status"], "upToDate", "{shown}");
    assert!(shown["images"][0]["rollBackUntil"].is_string(), "the update can be rolled back: {shown}");

    let (b2, data2, token2) = (b.clone(), data.clone(), token.clone());
    let (back, lines) = as_the_app(async move {
        let mut lines = Vec::new();
        let back = apply::roll_back(&b2, &data2, STALE, true, &token2, &mut |e| {
            if let apply::UpdateEvent::Line { text } = e {
                lines.push(text);
            }
        })
        .await;
        (back, lines)
    })
    .await;
    let back = back.unwrap();
    save_points(&b).await.into_iter().for_each(|point| live::made(Made::Volume(point)));
    assert_eq!(back.recreated, [name]);
    assert_eq!(back.restored, [volume], "{lines:?}");
    assert_eq!(release(&b).await, "3.17.2", "the container runs the previous image again");
    assert_eq!(marker(&b).await, "before", "and the data from before the update");
    assert!(crate::pins::held(&outcome.previous_id).is_none(), "rolling back ends the hold");
    let rolled = updates(&data, b.kind).checks.into_iter().find(|c| c.reference == stale).unwrap();
    assert_eq!(rolled.status, Status::UpdateAvailable);
    assert!(updates(&data, b.kind).undoable.is_empty());

    tidy(&b).await;
    if had_stale {
        run(&b, &["pull", STALE]).await;
    } else {
        let _ = b.remove(ObjectType::Image, &outcome.image_id, true).await;
    }
    if !had_older {
        let _ = b.remove(ObjectType::Image, OLDER, true).await;
    }
    let _ = std::fs::remove_dir_all(&data);
}

async fn live_hundred_tags_within_the_budget(b: Backend) {
    // OLDER someone pulled for real stays; the test's own pull of it goes when it ends.
    if b.inspect(ObjectType::Image, OLDER).await.is_err() {
        live::made(Made::Image(OLDER.into()));
    }
    run(&b, &["pull", OLDER]).await;
    let older = b.inspect(ObjectType::Image, OLDER).await.ok().and_then(|i| i["Id"].as_str().map(str::to_string));
    for tag in HUNDRED.split_whitespace().map(|t| format!("docker.io/library/alpine:{t}")) {
        match b.inspect(ObjectType::Image, &tag).await {
            // A tag someone pulled for real is checked as it is, and kept. One on OLDER's image is
            // the test's own, left by a run that was stopped.
            Ok(found) if older.is_none() || found["Id"].as_str() != older.as_deref() => continue,
            Ok(_) => {}
            Err(_) => {
                run(&b, &["tag", OLDER, &tag]).await;
            }
        }
        // Untagged when the test ends, however it ends.
        live::made(Made::Image(tag));
    }
    let refs: Vec<String> = HUNDRED.split_whitespace().map(|t| format!("docker.io/library/alpine:{t}")).collect();
    assert_eq!(refs.len(), 100);

    let data = temp_dir("updates-hundred");
    let started = Instant::now();
    let summary = check(&b, &data, Some(&refs), true, &CancellationToken::new(), |_| {}).await.unwrap();
    let took = started.elapsed();
    eprintln!("checked {} tags in {took:?}: {} with an update, {} couldn't be checked", summary.checked, summary.available, summary.problems);

    let _ = std::fs::remove_dir_all(&data);
    assert_eq!(summary.checked, 100);
    assert_eq!(summary.problems, 0, "every tag is published");
    assert!(took.as_secs() < HUNDRED_WITHIN_SECONDS, "100 tags took {took:?}, over the {HUNDRED_WITHIN_SECONDS} s budget");
}
