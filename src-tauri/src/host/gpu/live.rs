//! Live GPU checks (docs/specs/w1-gpu.md), generated per engine like the rest of the live suite and
//! run by hand:
//!
//! ```text
//! cargo test --lib -- --ignored host::gpu::live --test-threads=1
//! ```
//!
//! DirectX 12 runs on any Windows PC with a GPU, through WSL Containers, Docker in WSL and Podman
//! machines. The NVIDIA checks skip on a computer without an NVIDIA GPU, as CI's runners are; run
//! them on one that has.

use super::{
    check,
    engines::{self, CUDA_IMAGE, CheckPlan, GpuApi, Os},
    parse_list,
};
use crate::{
    engine::{
        Backend, ObjectType, RunSpec,
        gpus::{self, Gpus},
    },
    live::{ALPINE, ensure_image, run},
    netdiag::trace::StepStatus,
};

crate::live::on_every_engine!(directx_reaches_containers, nvidia_smi_runs_in_a_container, check_gpu_says_what_works);

/// Detection on this computer: what it finds, and that it's quick without NVIDIA's driver
/// (`nvidia-smi` starts slower than DXGI answers, and runs alongside it).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: reads this computer's GPUs"]
async fn detection_finds_this_computers_gpus_quickly() {
    let host = super::detect().await;
    eprintln!("found in {} ms: {:#?}", host.elapsed_ms, host.gpus);
    for note in &host.notes {
        eprintln!("note: {note}");
    }
    if !host.has_nvidia() {
        assert!(host.elapsed_ms < 200, "detection took {} ms; the budget is 200", host.elapsed_ms);
    }
    if cfg!(windows) {
        assert!(!host.gpus.is_empty(), "DXGI lists every GPU Windows has a driver for");
        assert!(host.gpus.iter().all(|g| !g.name.is_empty() && g.driver.is_some()), "{:?}", host.gpus);
    }
    let sample = super::sample(&[]).await.unwrap();
    if host.has_nvidia() {
        assert!(!sample.gpus.is_empty(), "nvidia-smi reads every NVIDIA GPU");
    } else {
        assert!(sample.unavailable.is_some() && sample.gpus.is_empty());
    }
}

/// A container given every GPU the way the Run dialog's All gives it gets WSL's DirectX 12 device
/// and Direct3D 12 libraries, and Quayside knows it has GPUs.
async fn directx_reaches_containers(b: Backend) {
    let host = super::host().await;
    let status = engines::readiness(b.kind, Os::HERE, &host, &engines::gather(&b, &host).await);
    if !status.apis.contains(&GpuApi::Directx) {
        eprintln!("skipped: {} ({:?})", status.summary, status.state);
        return;
    }
    ensure_image(&b, ALPINE).await;
    let name = crate::live::name();
    let _ = b.remove(ObjectType::Container, &name, true).await;
    let spec = RunSpec {
        image: ALPINE.into(),
        name: Some(name.clone()),
        gpus: Gpus::All,
        gpu_driver: status.driver,
        args: Some(vec!["sleep".into(), "120".into()]),
        ..Default::default()
    };
    eprintln!("{}: {}", b.kind.display_name(), b.args_run(&spec).unwrap().join(" "));
    let id = b.run_container(&spec).await.unwrap();
    let device = run(&b, &["exec", &id, "ls", "-l", "/dev/dxg"]).await;
    let libs = run(&b, &["exec", &id, "ls", "/usr/lib/wsl/lib"]).await;
    eprintln!("{device}{libs}");
    assert!(device.trim_start().starts_with('c') && device.contains("/dev/dxg"), "{device}");
    assert!(libs.contains("libd3d12.so") && libs.contains("libdxcore.so"), "{libs}");
    let full = b.inspect(ObjectType::Container, &id).await.unwrap().get("Id").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
    let found = b.container_gpus(std::slice::from_ref(&full)).await.unwrap();
    assert_eq!(found.len(), 1, "Quayside sees the container's GPUs: {found:?}");
    assert_eq!(found[0].gpus, Gpus::All);
    b.remove(ObjectType::Container, &name, true).await.unwrap();
}

/// `nvidia-smi` in the pinned CUDA image, given every GPU the engine's way.
async fn nvidia_smi_runs_in_a_container(b: Backend) {
    let host = super::host().await;
    if !host.has_nvidia() {
        eprintln!("skipped: this computer has no NVIDIA GPU");
        return;
    }
    let status = engines::readiness(b.kind, Os::HERE, &host, &engines::gather(&b, &host).await);
    if !status.apis.contains(&GpuApi::Cuda) {
        eprintln!("skipped: {} ({:?})", status.summary, status.state);
        return;
    }
    ensure_image(&b, CUDA_IMAGE).await;
    // Named from the test: if the call times out with it still running, it goes with the rest.
    let mut args = vec!["run".to_string(), "--rm".into(), "--name".into(), crate::live::name()];
    args.extend(gpus::args(b.kind, &Gpus::All, status.driver).unwrap());
    args.extend(["--env".into(), "NVIDIA_DISABLE_REQUIRE=1".into(), CUDA_IMAGE.into(), "sh".into(), "-c".into(), check::CUDA_SCRIPT.into()]);
    let out = b.run(args, crate::engine::ACTION_TIMEOUT).await.unwrap();
    eprintln!("{out}");
    assert_eq!(parse_list(&out).len(), host.nvidia().count(), "the container sees every NVIDIA GPU");
}

/// Check GPU from start to end: DirectX on a PC without NVIDIA (nothing pulled), CUDA with one.
async fn check_gpu_says_what_works(b: Backend) {
    let host = super::host().await;
    let status = engines::readiness(b.kind, Os::HERE, &host, &engines::gather(&b, &host).await);
    let report = check::run(Some(&b), &host, &status, host.has_nvidia(), tokio_util::sync::CancellationToken::new(), |_| {}).await.unwrap();
    for step in &report.steps {
        eprintln!("{:?} {}: {}", step.status, step.title, step.summary);
    }
    let verdict = report.verdict.expect("a verdict");
    eprintln!("{:?}: {}", verdict.status, verdict.summary);
    if !host.has_nvidia() {
        assert!(report.steps.iter().all(|s| s.id != "pull" && s.id != "run"), "nothing to pull without an NVIDIA GPU");
    }
    match status.check {
        CheckPlan::Directx => assert_eq!(verdict.status, StepStatus::Pass, "{}", verdict.summary),
        CheckPlan::Cuda { .. } if status.apis.contains(&GpuApi::Cuda) => assert_ne!(verdict.status, StepStatus::Fail, "{}", verdict.summary),
        _ => {}
    }
}
