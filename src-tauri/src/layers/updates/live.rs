//! Live: an image whose tag moved since it was pulled is found, previewed, updated with the container
//! on it recreated, and rolled back, on every engine; and 100 tags are checked within the budget in
//! docs/performance.md. The tags are old alpine patch releases nothing else here uses, and any of
//! them already on the engine is left alone.

use std::time::Instant;

use tokio_util::sync::CancellationToken;

use super::{Status, apply, check, find_listed, preview, target, updates};
use crate::{
    engine::{Backend, ObjectType, RunSpec},
    live::{on_every_engine, run, temp_dir},
};

/// Stands in for a pull from before the tag moved: `STALE` is tagged on this image. Both are
/// named in full, as Podman needs, and an update finds them by the short names engines list.
const OLDER: &str = "docker.io/library/alpine:3.17.2";
const STALE: &str = "docker.io/library/alpine:3.17.3";
const NAME: &str = "quayside-live-updates";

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
    run(b, &["exec", NAME, "cat", "/etc/alpine-release"]).await.trim().to_string()
}

/// `reference` as the engine lists it, which is how the window names it.
async fn listed(b: &Backend, reference: &str) -> String {
    let found = find_listed(b.images().await.unwrap(), &target(reference).unwrap());
    found.unwrap_or_else(|| panic!("{reference} isn't listed on {}", b.kind.display_name())).0
}

async fn tidy(b: &Backend) {
    let _ = b.remove(ObjectType::Container, NAME, true).await;
    let _ = b.untag(STALE).await;
}

on_every_engine!(live_update_and_roll_back, live_hundred_tags_within_the_budget);

async fn live_update_and_roll_back(b: Backend) {
    tidy(&b).await;
    run(&b, &["pull", OLDER]).await;
    run(&b, &["tag", OLDER, STALE]).await;
    b.run_container(&RunSpec { name: Some(NAME.into()), image: STALE.into(), command: Some("sleep 3600".into()), ..Default::default() }).await.unwrap();
    assert_eq!(release(&b).await, "3.17.2");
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
    assert_eq!(shown["images"][0]["containers"], serde_json::json!([NAME]), "{shown}");
    let missing = cli("docker.io/library/alpine:0.0.0-quayside").await.unwrap_err();
    assert_eq!(missing.exit_code(), crate::cli::exit::NOT_FOUND, "{missing:?}");

    let previewed = Box::pin(preview::preview(&b, &data, STALE, found.latest.as_deref(), &token, |_| {})).await.unwrap();
    assert_eq!(previewed.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [NAME]);
    assert!(previewed.layers.changed + previewed.layers.added >= 1, "{:?}", previewed.layers);
    assert!(previewed.layers.download_bytes > 1_000_000, "{:?}", previewed.layers);
    assert!(previewed.latest.created.is_some() && previewed.latest.digest == *found.latest.as_ref().unwrap());

    let started = Instant::now();
    let mut lines = Vec::new();
    let outcome = Box::pin(apply::update(&b, &data, STALE, found.latest.as_deref(), true, &token, &mut |e| {
        if let apply::UpdateEvent::Line { text } = e {
            lines.push(text);
        }
    }))
    .await
    .unwrap();
    eprintln!("updated in {:?}: {lines:#?}", started.elapsed());
    assert_eq!(outcome.reference, stale, "kept under the name the engine lists");
    assert_eq!(outcome.recreated, [NAME], "{lines:?}");
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(release(&b).await, "3.17.3", "the container runs the update");
    assert!(crate::pins::held(&outcome.previous_id).is_some(), "the replaced image is kept for a roll back");
    let after = check(&b, &data, Some(&[STALE.to_string()]), true, &token, |_| {}).await.unwrap();
    assert_eq!((after.checked, after.available), (1, 0), "up to date once updated");
    let shown = cli(&stale).await.unwrap();
    assert_eq!(shown["images"][0]["status"], "upToDate", "{shown}");
    assert!(shown["images"][0]["rollBackUntil"].is_string(), "the update can be rolled back: {shown}");

    let back = Box::pin(apply::roll_back(&b, &data, STALE, &token, &mut |_| {})).await.unwrap();
    assert_eq!(back.recreated, [NAME]);
    assert_eq!(release(&b).await, "3.17.2", "the container runs the previous image again");
    assert!(crate::pins::held(&outcome.previous_id).is_none(), "rolling back ends the hold");
    let rolled = updates(&data, b.kind).checks.into_iter().find(|c| c.reference == stale).unwrap();
    assert_eq!(rolled.status, Status::UpdateAvailable);
    assert!(updates(&data, b.kind).undoable.is_empty());

    tidy(&b).await;
    let _ = b.remove(ObjectType::Image, &outcome.image_id, true).await;
    let _ = b.remove(ObjectType::Image, OLDER, true).await;
    let _ = std::fs::remove_dir_all(&data);
}

async fn live_hundred_tags_within_the_budget(b: Backend) {
    run(&b, &["pull", OLDER]).await;
    let mut made = Vec::new();
    for tag in HUNDRED.split_whitespace().map(|t| format!("docker.io/library/alpine:{t}")) {
        // A tag someone pulled for real is checked as it is, and kept.
        if b.inspect(ObjectType::Image, &tag).await.is_err() {
            run(&b, &["tag", OLDER, &tag]).await;
            made.push(tag.clone());
        }
    }
    let refs: Vec<String> = HUNDRED.split_whitespace().map(|t| format!("docker.io/library/alpine:{t}")).collect();
    assert_eq!(refs.len(), 100);

    let data = temp_dir("updates-hundred");
    let started = Instant::now();
    let summary = check(&b, &data, Some(&refs), true, &CancellationToken::new(), |_| {}).await.unwrap();
    let took = started.elapsed();
    eprintln!("checked {} tags in {took:?}: {} with an update, {} couldn't be checked", summary.checked, summary.available, summary.problems);

    for tag in &made {
        let _ = b.untag(tag).await;
    }
    let _ = b.remove(ObjectType::Image, OLDER, true).await;
    let _ = std::fs::remove_dir_all(&data);
    assert_eq!(summary.checked, 100);
    assert_eq!(summary.problems, 0, "every tag is published");
    assert!(took.as_secs() < HUNDRED_WITHIN_SECONDS, "100 tags took {took:?}, over the {HUNDRED_WITHIN_SECONDS} s budget");
}
