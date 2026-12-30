//! Network Doctor against real engines: example.com from a new container and from a running one,
//! an address that never answers and a name that doesn't exist, then a cancelled run. Every run
//! must remove its helpers. Times are printed, and held to the spec's budget (a full run under
//! 15 seconds, no step over 5) when `QUAYSIDE_LIVE_BUDGETS` is set.

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{
    checks::{DoctorReport, DoctorRequest, id},
    run,
};
use crate::{
    engine::{Backend, error::EngineError},
    netdiag::trace::StepStatus,
};

const BUSYBOX: &str = "docker.io/library/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";

fn show(report: &DoctorReport, took: Duration) {
    eprintln!("{} -> {} in {took:?}", report.source_label, report.target);
    for s in &report.steps {
        eprintln!("  {:<16} {:?} {:?}: {} | {}", s.id, s.elapsed_ms, s.status, s.summary, s.explanation.as_deref().unwrap_or_default());
    }
    eprintln!("  => {:?}\n", report.verdict);
}

/// The spec's budget, held only with `QUAYSIDE_LIVE_BUDGETS` set: a busy PC or CI runner slows
/// every engine call. The probe's own step can include a pull, so it's left out.
fn budget(report: &DoctorReport, took: Duration) {
    let verdict = Duration::from_millis(report.elapsed_ms.unwrap_or_default());
    let slowest = report.steps.iter().filter(|s| s.id != id::PROBE).filter_map(|s| s.elapsed_ms.map(|ms| (ms, s.id))).max();
    eprintln!("budget: verdict in {verdict:?}, run with clean-up in {took:?} (budget 15 s); slowest step {slowest:?} (budget 5 s)");
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(took < Duration::from_secs(15), "a full run in under 15 s, not {took:?}");
        if let Some((ms, step)) = slowest {
            assert!(ms <= 5_500, "{step} took {ms} ms");
        }
    }
}

async fn doctor(backend: &Backend, source: Option<&str>, target: &str) -> (DoctorReport, Duration) {
    let request = DoctorRequest { source: source.map(str::to_string), target: Some(target.into()), allow_pull: true };
    let began = Instant::now();
    let report = run(backend, request, CancellationToken::new(), &|_| {}).await.unwrap();
    let took = began.elapsed();
    show(&report, took);
    (report, took)
}

fn step<'a>(report: &'a DoctorReport, id: &str) -> &'a super::checks::DoctorStep {
    report.steps.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no step {id}"))
}

async fn no_helpers_left(backend: &Backend) {
    let left = backend.containers().await.unwrap();
    assert!(
        !left.iter().any(|c| c.name.starts_with("quayside-helper-doctor")),
        "every helper is removed: {:?}",
        left.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
}

crate::live::on_every_engine!(live_network_doctor);

async fn live_network_doctor(backend: Backend) {
    // Reaching example.com from a new container: every step finishes, TLS chains end at a public root.
    let (open, took) = doctor(&backend, None, "example.com").await;
    assert!(open.steps.iter().all(|s| !matches!(s.status, StepStatus::Pending | StepStatus::Running)), "every step finished");
    assert_eq!(step(&open, id::PROBE).status, StepStatus::Pass);
    assert_eq!(step(&open, id::CONTAINER_DNS).status, StepStatus::Pass);
    assert_eq!(step(&open, id::CONTAINER_TCP).status, StepStatus::Pass);
    assert_eq!(step(&open, id::CONTAINER_TLS).status, StepStatus::Pass, "{:?}", step(&open, id::CONTAINER_TLS));
    assert_eq!(step(&open, id::TARGET).status, StepStatus::Pass);
    assert_ne!(open.verdict.as_ref().map(|v| v.status), Some(StepStatus::Fail), "{:?}", open.verdict);
    budget(&open, took);
    no_helpers_left(&backend).await;

    // From a running container, through its own network namespace.
    let source = crate::live::name();
    let source = source.as_str();
    let rm = if backend.kind == crate::engine::model::EngineKind::Wslc { "remove" } else { "rm" };
    let _ = backend.run(crate::live::args(&[rm, "--force", source]), Duration::from_secs(60)).await;
    crate::live::run(&backend, &["run", "--detach", "--name", source, BUSYBOX, "sleep", "300"]).await;
    let (joined, _) = doctor(&backend, Some(source), "https://example.com/").await;
    assert_eq!(joined.source.as_deref(), Some(source));
    assert!(step(&joined, id::PROBE).summary.contains(source), "{:?}", step(&joined, id::PROBE));
    assert_eq!(step(&joined, id::CONTAINER_TLS).status, StepStatus::Pass);
    let _ = backend.run(crate::live::args(&[rm, "--force", source]), Duration::from_secs(60)).await;

    // An address nothing answers: no lookups, the connections time out within their limits and
    // the run fails at the target.
    let (silent, took) = doctor(&backend, None, "10.255.255.1:443").await;
    assert_eq!(silent.verdict.as_ref().map(|v| (v.status, v.hop)), Some((StepStatus::Fail, Some(super::checks::Hop::Target))), "{:?}", silent.verdict);
    assert_eq!(step(&silent, id::HOST_DNS).status, StepStatus::Skipped);
    assert_eq!(step(&silent, id::CONTAINER_TCP).status, StepStatus::Fail);
    assert_eq!(step(&silent, id::CONTAINER_TLS).status, StepStatus::Skipped);
    budget(&silent, took);

    // A name that doesn't exist anywhere.
    let (missing, _) = doctor(&backend, None, "quayside-doctor.invalid").await;
    assert_eq!(step(&missing, id::HOST_DNS).status, StepStatus::Fail);
    assert_eq!(missing.verdict.as_ref().map(|v| v.status), Some(StepStatus::Fail));
    no_helpers_left(&backend).await;

    // Cancelling mid-run stops it and still removes the probe.
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let probe_started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = probe_started.clone();
    tokio::spawn(async move {
        let began = Instant::now();
        while !seen.load(std::sync::atomic::Ordering::SeqCst) && began.elapsed() < Duration::from_secs(30) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        stop.cancel();
    });
    let request = DoctorRequest { source: None, target: Some("10.255.255.1:443".into()), allow_pull: false };
    let watched = probe_started.clone();
    let cancelled = run(&backend, request, cancel, &move |r: &DoctorReport| {
        if r.steps.iter().any(|s| s.id == id::PROBE && s.status == StepStatus::Pass) {
            watched.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    })
    .await;
    assert!(matches!(cancelled, Err(EngineError::Cancelled)), "{cancelled:?}");
    no_helpers_left(&backend).await;
}
