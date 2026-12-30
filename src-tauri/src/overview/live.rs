//! A glance on every engine, live (`cargo test --lib -- --ignored overview::live --test-threads=1`,
//! or `::docker`, `::podman` or `::wslc` for one): what a glance sees as a container appears,
//! stops and goes, what it reads of the CPU and memory it uses, and finding its image.

use std::time::{Duration, Instant};

use super::*;
use crate::{
    engine::{ContainerAction, ObjectType, RunSpec},
    live::{ALPINE, ensure_image, on_every_engine},
};

on_every_engine!(glance_follows_a_container);

async fn glance_follows_a_container(b: Backend) {
    let name = crate::live::name();
    let name = name.as_str();
    let _ = b.remove(ObjectType::Container, name, true).await;
    ensure_image(&b, ALPINE).await;
    let data = std::env::temp_dir();
    let target = Target::Here(b.kind);

    let first = glance(Some(&b), &data, &target).await.unwrap();
    assert_eq!(first.reach, Reach::Answered, "{first:?}");
    assert!(!first.containers.iter().any(|c| c.name == name));

    b.run_container(&RunSpec { name: Some(name.into()), image: ALPINE.into(), command: Some("sleep 300".into()), ..Default::default() }).await.unwrap();
    let mut times = Vec::new();
    let started = glance(Some(&b), &data, &target).await.unwrap();
    times.push(started.took_ms);
    let seen = started.containers.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("{:?}", started.containers));
    assert_eq!(seen.state, ContainerState::Running);
    assert!(started.running >= 1 && started.total >= started.running, "{started:?}");
    assert!(started.memory_bytes.is_some_and(|m| m > 0), "running containers use memory: {started:?}");
    assert!(started.cpu_percent.is_some(), "{started:?}");
    let last = started.last.clone().unwrap();
    assert_eq!((last.name.as_str(), last.what, last.about), (name, Happened::Started, false), "{last:?}");
    // A few more while it runs, as the page reads every 10 seconds: stats now come beside the list.
    for _ in 0..5 {
        let again = glance(Some(&b), &data, &target).await.unwrap();
        assert!(again.cpu_percent.is_some() && again.memory_bytes.is_some_and(|m| m > 0), "{again:?}");
        times.push(again.took_ms);
    }

    b.container_action(name, ContainerAction::Stop).await.unwrap();
    let stopped = glance(Some(&b), &data, &target).await.unwrap();
    times.push(stopped.took_ms);
    let last = stopped.last.clone().unwrap();
    assert_eq!((last.name.as_str(), last.what), (name, Happened::Stopped), "{last:?}");

    let found = images(Some(&b), &data, &target).await.unwrap();
    assert!(found.iter().any(|t| t.reference.ends_with(ALPINE)), "{found:?}");

    b.remove(ObjectType::Container, name, true).await.unwrap();
    let removed = glance(Some(&b), &data, &target).await.unwrap();
    times.push(removed.took_ms);
    assert_eq!(removed.last.as_ref().map(|l| (l.name.as_str(), l.what)), Some((name, Happened::Removed)));

    // The disk is measured in the background after the first glance.
    let until = Instant::now() + Duration::from_secs(90);
    let mut disk = None;
    while Instant::now() < until {
        let now = glance(Some(&b), &data, &target).await.unwrap();
        times.push(now.took_ms);
        if now.disk.is_some() {
            disk = now.disk;
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    times.sort_unstable();
    let median = times[times.len() / 2];
    eprintln!("{}: glance median {median} ms over {} (slowest {} ms), disk {disk:?}", b.kind.display_name(), times.len(), times[times.len() - 1]);
    assert!(disk.is_some_and(|d| d.bytes > 0), "the disk was measured within 90 seconds");
    // A glance runs every 10 seconds per engine; it has to finish well inside that.
    assert!(median < 5_000, "median {median} ms");
}
