//! Live checks against an installed engine. Run with `cargo test -- --ignored`.
use quayside_lib::engine::{
    self, ContainerAction, ObjectType,
    model::{ContainerState, EngineKind},
};

#[tokio::test]
#[ignore = "requires WSL Containers"]
async fn wslc_round_trip() {
    let detection = engine::detect(EngineKind::Wslc).await;
    assert!(detection.state.is_ready(), "{:?}", detection.state);
    let backend = detection.backend().unwrap();

    let name = "quayside-live-test";
    let _ = backend.remove(ObjectType::Container, name, true).await;
    let created = engine::cli::run(
        &backend.exe,
        &engine::strings(&["run", "-d", "--name", name, "-p", "18099:80", "alpine:3.21", "sleep", "300"]),
        engine::ACTION_TIMEOUT,
    )
    .await;
    assert!(created.is_ok(), "{created:?}");

    let containers = backend.containers().await.unwrap();
    let c = containers.iter().find(|c| c.name == name).expect("container listed");
    assert_eq!(c.state, ContainerState::Running);
    assert_eq!(c.ports.first().and_then(|p| p.host_port), Some(18099));
    assert!(backend.images().await.unwrap().iter().any(|i| i.repository.as_deref() == Some("alpine")));
    assert!(backend.networks().await.unwrap().iter().any(|n| n.name == "bridge" && n.builtin));
    assert!(backend.stats().await.unwrap().iter().any(|s| s.name == name && s.memory_used_bytes > 0));
    assert_eq!(backend.inspect(ObjectType::Container, name).await.unwrap()["Name"], "/quayside-live-test");

    backend.container_action(name, ContainerAction::Stop).await.unwrap();
    let stopped = backend.containers().await.unwrap();
    assert_eq!(stopped.iter().find(|c| c.name == name).unwrap().state, ContainerState::Exited);
    assert!(backend.container_action(name, ContainerAction::Pause).await.is_err());

    backend.remove(ObjectType::Container, name, false).await.unwrap();
    assert!(!backend.containers().await.unwrap().iter().any(|c| c.name == name));
}
