//! Live checks for rename, duplicate, commit and export (docs/specs/w1-container-ops.md),
//! generated per engine like the rest of the live suite:
//!
//! ```text
//! cargo test --lib -- --ignored engine::ops::live --test-threads=1
//! ```
//!
//! Ports publish on 127.0.0.1 only, so nothing here listens where the network could reach it.

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{CommitSpec, DuplicateRequest, ExportProgress, MountMode, VolumeChoice, duplicate::PortChoice, export, export_path};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, EnvVar, ObjectType, PortSpec, RunSpec, VolumeSpec,
        error::EngineError,
        gpus::{GpuDriver, Gpus},
        model::*,
    },
    live::{self, ALPINE, args, ensure_image, temp_dir},
};

crate::live::on_every_engine!(rename_commit_and_export, duplicate_with_free_ports_and_volumes, duplicate_keeps_gpus);

/// A host port for this engine, as `live::port` picks them, so engines' leftovers never collide.
fn port(b: &Backend, base: u16) -> u16 {
    base + match b.kind {
        EngineKind::Wslc => 0,
        EngineKind::Docker => 100,
        EngineKind::Podman => 200,
        EngineKind::Apple => 300,
        EngineKind::WindowsContainers => 400,
    }
}

async fn clear(b: &Backend, names: &[&str]) {
    for name in names {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
}

async fn find(b: &Backend, id: &str) -> Option<Container> {
    b.containers().await.unwrap().into_iter().find(|c| c.id == id || c.id.starts_with(id) || id.starts_with(&c.id))
}

/// Rename keeps the container running under its new name; commit makes an image with its files, a
/// message and an author; export streams its files as a tar, and Cancel leaves no file behind.
async fn rename_commit_and_export(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let (name, renamed, image): (&str, &str, &str) = (&live::name(), &live::named("renamed"), &format!("{}:committed", live::name()));
    clear(&b, &[name, renamed]).await;
    let _ = b.remove(ObjectType::Image, image, true).await;
    let id = b
        .run_container(&RunSpec {
            name: Some(name.into()),
            image: ALPINE.into(),
            args: Some(args(&["sh", "-c", "echo hello > /hello.txt; sleep 300"])),
            ..Default::default()
        })
        .await
        .unwrap();

    b.rename(&id, renamed).await.unwrap();
    let listed = find(&b, &id).await.expect("the renamed container is listed");
    assert_eq!(listed.name, renamed, "the list shows the new name");
    assert_eq!(listed.state, ContainerState::Running, "renaming doesn't stop it");
    b.container_action(&id, crate::engine::ContainerAction::Restart).await.unwrap();

    let spec = CommitSpec { reference: image.into(), message: Some("Saved by the live suite".into()), author: Some("Quayside".into()), pause: true };
    let mut lines = Vec::new();
    let started = Instant::now();
    let image_id = b.commit(&id, &spec, CancellationToken::new(), &mut |l| lines.push(l)).await.unwrap();
    eprintln!("  committed in {:?}: {image_id}", started.elapsed());
    let info = b.inspect(ObjectType::Image, image).await.unwrap();
    assert_eq!(info["Comment"], "Saved by the live suite", "{info}");
    assert_eq!(info["Author"], "Quayside");
    if b.kind == EngineKind::Wslc {
        let labels = &info["Config"]["Labels"];
        assert!(labels.get(super::WSLC_METADATA_LABEL).is_none_or(|v| v == ""), "WSL Containers' record stays out of the image: {labels}");
    }
    assert_eq!(find(&b, &id).await.unwrap().state, ContainerState::Running, "it runs again after the pause");
    let read = b.run(args(&["run", "--rm", image, "cat", "/hello.txt"]), ACTION_TIMEOUT).await.unwrap();
    assert_eq!(read.trim(), "hello", "the image has the container's files");

    // 64 MB more, so the export below measures the stream rather than starting a process.
    b.run(args(&["exec", &id, "sh", "-c", "head -c 67108864 /dev/zero > /big"]), ACTION_TIMEOUT).await.unwrap();
    let dir = temp_dir("ops-export");
    let tar = dir.join("ops.tar");
    let path = export_path(&tar.display().to_string()).unwrap();
    let mut seen: Vec<ExportProgress> = Vec::new();
    let started = Instant::now();
    let bytes = export::export(&b, &id, &path, &CancellationToken::new(), &mut |p| seen.push(p)).await.unwrap();
    let took = started.elapsed();
    eprintln!(
        "  exported {bytes} bytes in {took:?} ({:.0} MB/s), estimated {:?}",
        bytes as f64 / 1e6 / took.as_secs_f64().max(0.001),
        seen.last().and_then(|p| p.total)
    );
    assert_eq!(std::fs::metadata(&tar).unwrap().len(), bytes);
    assert_eq!(seen.last().unwrap().bytes, bytes);
    assert!(!super::export::partial_of(&tar).exists());
    let mut archive = tar::Archive::new(std::fs::File::open(&tar).unwrap());
    let names: Vec<String> = archive.entries().unwrap().filter_map(|e| e.ok()?.path().ok().map(|p| p.display().to_string())).collect();
    assert!(names.iter().any(|n| n.trim_start_matches("./") == "hello.txt"), "{} entries, no hello.txt", names.len());
    assert!(bytes > 64 << 20, "the 64 MB file is in it: {bytes} bytes");
    if b.kind == EngineKind::Podman {
        assert!(seen.first().is_some_and(|p| p.total.is_some()), "Podman's size is read before its export starts: {:?}", seen.first());
    }
    if let Some(size) = b.args_export_size(&id).unwrap() {
        // An export that ends before the engine reports the size doesn't wait for it, so ask here too.
        let asked = Instant::now();
        let out = b.run(size, ACTION_TIMEOUT).await.unwrap();
        let total: u64 = out.trim().parse().unwrap_or_else(|_| panic!("the engine reported the container's size: {out:?}"));
        eprintln!("  measured {total} bytes in {:?}", asked.elapsed());
        assert!(bytes as f64 > total as f64 * 0.8 && (bytes as f64) < total as f64 * 1.3, "{bytes} bytes against an estimate of {total}");
    }

    // Cancel stops the engine's export and leaves neither file. It comes with the first progress,
    // before any bytes, so a small export can't finish first.
    let cancelled = dir.join("cancelled.tar");
    let token = CancellationToken::new();
    let stop = token.clone();
    let result = export::export(&b, &id, &cancelled, &token, &mut |_| stop.cancel()).await;
    assert!(matches!(result, Err(EngineError::Cancelled)), "{result:?}");
    assert!(!cancelled.exists() && !super::export::partial_of(&cancelled).exists());

    clear(&b, &[renamed]).await;
    let _ = b.remove(ObjectType::Image, image, true).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// The copy keeps the original's settings and port address on the next free host port; its volume
/// is a copy of the original's or a new empty one, as asked.
async fn duplicate_with_free_ports_and_volumes(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let (name, copy, empty): (&str, &str, &str) = (&live::name(), &live::named("copy"), &live::named("empty"));
    let (volume, copied, fresh): (&str, &str, &str) = (&live::named("data"), &live::named("copy-data"), &live::named("empty-data"));
    let another: &str = &live::named("another");
    clear(&b, &[name, copy, empty]).await;
    for v in [volume, copied, fresh] {
        let _ = b.remove(ObjectType::Volume, v, true).await;
    }
    let host_port = port(&b, 18500);
    b.create_volume(volume).await.unwrap();
    b.run_container(&RunSpec {
        name: Some(name.into()),
        image: ALPINE.into(),
        args: Some(args(&["sleep", "300"])),
        ports: vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host_port), container_port: 80, protocol: "tcp".into() }],
        env: vec![EnvVar { key: "MODE".into(), value: "live".into() }],
        labels: vec![EnvVar { key: "dev.example.team".into(), value: "ops".into() }],
        volumes: vec![VolumeSpec { source: volume.into(), target: "/data".into(), read_only: false }],
        tmpfs: vec!["/scratch".into()],
        restart: Some("unless-stopped".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    // Written after the start, so a copy running the same command doesn't write it too.
    let started = Instant::now();
    while b.run(args(&["exec", name, "sh", "-c", "echo original > /data/who"]), ACTION_TIMEOUT).await.is_err() {
        assert!(started.elapsed() < Duration::from_secs(30), "{name} never ran");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let plan = b.duplicate_plan(name).await.unwrap();
    assert_eq!(plan.name, copy);
    assert!(plan.running);
    let planned = &plan.ports[0];
    assert_eq!((planned.host_ip.as_deref(), planned.host_port), (Some("127.0.0.1"), Some(host_port)));
    let suggested = planned.suggested.expect("a free port near the original's");
    assert!(suggested > host_port, "{suggested}");
    let mount = plan.mounts.iter().find(|m| m.target == "/data").unwrap();
    assert_eq!((mount.source.as_str(), mount.new_name.as_deref()), (volume, Some(copied)));

    let mut log = Vec::new();
    let request = |copy: &str, mode: MountMode, new: &str, port: Option<u16>| DuplicateRequest {
        name: copy.into(),
        ports: vec![PortChoice { container_port: 80, protocol: "tcp".into(), host_port: port }],
        volumes: vec![VolumeChoice { target: "/data".into(), mode, name: Some(new.into()) }],
        start: true,
        changes: Default::default(),
    };
    let started = Instant::now();
    let copy_id = b
        .duplicate(name, &request(copy, MountMode::Copy, copied, Some(suggested)), &CancellationToken::new(), &mut |l| {
            log.push(format!("{:.1}s {l}", started.elapsed().as_secs_f64()))
        })
        .await
        .unwrap();
    eprintln!("  duplicated in {:?}: {log:#?}", started.elapsed());
    let made = find(&b, if copy_id.is_empty() { copy } else { &copy_id }).await.unwrap_or_else(|| panic!("{copy} is listed"));
    assert_eq!(made.name, copy);
    assert_eq!(made.state, ContainerState::Running);
    let published: Vec<(Option<u16>, Option<String>)> = made.ports.iter().map(|p| (p.host_port, p.host_ip.clone())).collect();
    assert!(published.iter().any(|(p, ip)| *p == Some(suggested) && ip.as_deref().is_none_or(|ip| ip == "127.0.0.1")), "{published:?}");
    let read = |container: &str, command: &'static [&'static str]| {
        let (b, container) = (b.clone(), container.to_string());
        async move { b.run(args(&[&["exec", container.as_str()][..], command].concat()), ACTION_TIMEOUT).await.unwrap_or_default() }
    };
    assert_eq!(read(copy, &["cat", "/data/who"]).await.trim(), "original", "the copy's volume has the original's files");
    assert!(read(copy, &["env"]).await.lines().any(|l| l == "MODE=live"));
    let info = b.inspect(ObjectType::Container, copy).await.unwrap();
    assert_eq!(info["Config"]["Labels"]["dev.example.team"], "ops", "{}", info["Config"]["Labels"]);
    assert_eq!(read(copy, &["sh", "-c", "mount | grep -c ' /scratch '"]).await.trim(), "1", "the memory mount comes along");
    // Writing in the copy leaves the original's volume alone.
    read(copy, &["sh", "-c", "echo copy > /data/who"]).await;
    assert_eq!(read(name, &["cat", "/data/who"]).await.trim(), "original");

    b.duplicate(name, &request(empty, MountMode::Empty, fresh, None), &CancellationToken::new(), &mut |_| {}).await.unwrap();
    assert!(read(empty, &["ls", "/data"]).await.trim().is_empty(), "an empty volume of its own");
    assert!(b.duplicate(name, &request(empty, MountMode::Empty, another, None), &CancellationToken::new(), &mut |_| {}).await.is_err(), "the name is taken");
    assert!(b.volumes().await.unwrap().iter().all(|v| v.name != another), "a refused copy makes no volume");

    clear(&b, &[name, copy, empty]).await;
    for v in [volume, copied, fresh] {
        let _ = b.remove(ObjectType::Volume, v, true).await;
    }
}

/// A copy of a container with GPUs asks for them too. Skipped where this engine can't start a
/// container with GPUs, as on GitHub's runners.
async fn duplicate_keeps_gpus(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let (name, copy): (&str, &str) = (&live::name(), &live::named("copy"));
    clear(&b, &[name, copy]).await;
    let mut spec = RunSpec { name: Some(name.into()), image: ALPINE.into(), args: Some(args(&["sleep", "300"])), gpus: Gpus::All, ..Default::default() };
    let mut started = b.run_container(&spec).await;
    if started.is_err() && b.kind == EngineKind::Docker {
        // Without NVIDIA's toolkit, Docker Desktop gives DirectX 12, as the Run dialog offers there.
        clear(&b, &[name]).await;
        spec.gpu_driver = Some(GpuDriver::Directx);
        started = b.run_container(&spec).await;
    }
    if let Err(e) = started {
        eprintln!("skipped: no GPUs for containers here: {e}");
        clear(&b, &[name]).await;
        return;
    }
    let plan = b.duplicate_plan(name).await.unwrap();
    assert!(plan.kept.iter().any(|k| k.key == "gpus"), "the plan lists the GPUs: {:?}", plan.kept);
    let request = DuplicateRequest { name: copy.into(), ports: Vec::new(), volumes: Vec::new(), start: false, changes: Default::default() };
    b.duplicate(name, &request, &CancellationToken::new(), &mut |_| {}).await.unwrap();
    let copied = b.duplicate_plan(copy).await.unwrap();
    assert!(copied.kept.iter().any(|k| k.key == "gpus"), "the copy asks for GPUs too: {:?}", copied.kept);
    if b.kind != EngineKind::Wslc {
        let info = b.inspect(ObjectType::Container, copy).await.unwrap();
        let count = |list: &serde_json::Value, key: &str, value: &str| list.as_array().map_or(0, |items| items.iter().filter(|i| i[key] == value).count());
        let (dxg, libs) = (count(&info["HostConfig"]["Devices"], "PathOnHost", "/dev/dxg"), count(&info["Mounts"], "Destination", "/usr/lib/wsl"));
        assert!(dxg <= 1 && libs <= 1, "each GPU device and library folder once: {} {}", info["HostConfig"]["Devices"], info["Mounts"]);
    }
    clear(&b, &[name, copy]).await;
}
