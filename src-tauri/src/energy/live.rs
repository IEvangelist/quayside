//! Energy estimates against real engines: a container that keeps a CPU busy shows up in its
//! engine's processes, read the way the sampler reads them, with no administrator.
//!
//! ```text
//! cargo test --lib -- --ignored energy::live --test-threads=1
//! ```

use std::time::{Duration, Instant, SystemTime};

use super::{probe, sampler::Sampler};
use crate::{
    engine::{Backend, ObjectType},
    features::Here,
    live::{ALPINE, ensure_image, run},
};

crate::live::on_every_engine!(a_busy_container_shows_in_its_engines_processes);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

async fn look() -> (probe::Look, Duration) {
    let started = Instant::now();
    let look = tokio::task::spawn_blocking(probe::look).await.unwrap();
    (look, started.elapsed())
}

async fn a_busy_container_shows_in_its_engines_processes(b: Backend) {
    let name = "quayside-live-energy";
    let _ = b.remove(ObjectType::Container, name, true).await;
    ensure_image(&b, ALPINE).await;
    run(&b, &["run", "-d", "--name", name, ALPINE, "sh", "-c", "while :; do :; done"]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    let mut sampler = Sampler::new(Here::NOW.os, probe::cpus());
    let (first, first_took) = look().await;
    sampler.step(now_ms(), first, |_| Some(false));
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (second, second_took) = look().await;
    let at = now_ms();
    sampler.step(at, second, |_| Some(false));
    let _ = b.remove(ObjectType::Container, name, true).await;

    let view = sampler.view(true, 10, at, 300_000);
    let engine =
        view.engines.iter().find(|e| e.engine == b.kind).unwrap_or_else(|| panic!("no processes of {} found: {:?}", b.kind.display_name(), view.engines));
    eprintln!(
        "{}: {} at {:.2} CPUs, {:.2} W, {:?}; the computer at {:.2} CPUs of {}; looks took {} and {} ms",
        b.kind.display_name(),
        engine.label,
        engine.cpu,
        engine.watts,
        view.source,
        view.host_busy.unwrap_or_default(),
        view.device.cpus,
        first_took.as_millis(),
        second_took.as_millis()
    );
    // A busy loop wants a whole CPU; on a busy test PC it gets less, but never next to nothing.
    assert!(engine.cpu >= 0.3, "{} read {:.2} CPUs while a container kept one busy", engine.label, engine.cpu);
    assert!(engine.watts > 0.0 && engine.watts_per_cpu > 0.0);
    assert!(view.host_busy.is_some_and(|busy| busy >= engine.cpu * 0.5), "the computer was at least as busy as the engine");
}
