use std::path::PathBuf;

use super::*;
use crate::engine::{RunSpec, VolumeSpec};

fn build_box() -> RemoteRef {
    RemoteRef { id: "3f9a0c1e".into(), name: "build-box".into(), host: "10.0.0.7".into() }
}

#[test]
fn the_remote_engines_file_as_it_shipped_still_loads() {
    let dir = crate::persist::fixtures::state_dir(&[("v0.12.0/remote-engines.json", "remote-engines.json")]);
    let engines = load_from(&dir);
    crate::persist::fixtures::assert_none_quarantined(&dir);
    assert_eq!(engines.len(), 2);
    let docker = &engines[0];
    assert_eq!((docker.id.as_str(), docker.name.as_str(), docker.kind), ("3f9a0c1e", "build-box", RemoteKind::Docker));
    assert_eq!(docker.identity, Identity::Key { path: r"C:\Users\dev\.ssh\id_build".into() });
    assert_eq!(docker.label(), "dev@build-box:2222");
    assert_eq!(docker.url(), "ssh://dev@build-box:2222");
    assert_eq!(docker.terminal.as_deref(), Some("quayside-build-box"));
    let podman = &engines[1];
    assert_eq!(podman.identity, Identity::Agent);
    assert_eq!(podman.url(), "ssh://gpu.lab.example/run/user/1000/podman/podman.sock", "a Podman connection carries the socket");
    assert!(engines.iter().all(|e| e.forward_apps.is_empty()), "0.12.0 kept no app's ports forwarded");
    assert!(engines.iter().all(|e| e.facts.is_none()), "engines saved before Quayside kept their host's info have none");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_remote_engines_file_with_its_hosts_facts_loads() {
    let dir = crate::persist::fixtures::state_dir(&[("v0.12.1/remote-engines-facts.json", "remote-engines.json")]);
    let engines = load_from(&dir);
    crate::persist::fixtures::assert_none_quarantined(&dir);
    assert_eq!(engines[0].forward_apps, ["shop"], "the ports it forwards stay with the facts");
    let docker = engines[0].facts.clone().expect("build-box's facts");
    assert_eq!((docker.platform().as_str(), docker.limits, docker.gpus()), ("linux/arm64", Some(true), Some(false)));
    let podman = engines[1].facts.clone().expect("gpu-lab's facts");
    assert!(podman.rootless);
    assert_eq!(podman.gpus(), None, "Podman's info doesn't list GPUs");
    // Saving it again keeps them, and changing them leaves the rest as it was.
    save_to(&dir, &engines).unwrap();
    assert_eq!(load_from(&dir), engines);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_test_keeps_its_hosts_facts_with_the_engine() {
    let dir = std::env::temp_dir().join(format!("quayside-remote-facts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _ = DATA.set(dir.clone());
    let data = data_dir();
    let mut engines = load_from(&data);
    let id = new_id(&engines);
    engines.push(RemoteEngine {
        id: id.clone(),
        name: format!("facts-{id}"),
        kind: RemoteKind::Docker,
        host: "build-box".into(),
        user: None,
        port: None,
        identity: Identity::Agent,
        socket: None,
        terminal: Some("quayside-build-box".into()),
        added_ms: 5,
        forward_apps: Vec::new(),
        facts: None,
    });
    save_to(&data, &engines).unwrap();
    let facts = info::HostFacts { os: "linux".into(), arch: "arm64".into(), ..Default::default() };
    assert!(set_facts(&id, Some(facts.clone())).unwrap());
    let saved = get(&id).unwrap();
    assert_eq!(saved.facts, Some(facts));
    assert_eq!((saved.terminal.as_deref(), saved.added_ms), (Some("quayside-build-box"), 5), "nothing else changes");
    assert!(!set_facts("gone0000", None).unwrap(), "an engine that's gone");
    forget(&id).unwrap();
}

#[test]
fn saving_keeps_names_unique_and_round_trips() {
    let dir = std::env::temp_dir().join(format!("quayside-remote-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let engine = RemoteEngine {
        id: "0000aaaa".into(),
        name: "build-box".into(),
        kind: RemoteKind::Docker,
        host: "build-box".into(),
        user: None,
        port: None,
        identity: Identity::Agent,
        socket: None,
        terminal: None,
        added_ms: 1,
        forward_apps: vec!["shop".into()],
        facts: None,
    };
    save_to(&dir, std::slice::from_ref(&engine)).unwrap();
    assert_eq!(load_from(&dir), vec![engine.clone()]);
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
    assert_eq!(written["version"], 1);
    assert_eq!(written["engines"][0]["forwardApps"], serde_json::json!(["shop"]));
    assert_eq!(new_id(&[engine]).len(), 8);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_backend_knows_where_its_engine_runs() {
    let prefix = vec!["--host".to_string(), "npipe:////./pipe/quayside-remote-3f9a0c1e".to_string()];
    let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: prefix.clone() };
    assert_eq!(backend.location(), Location::Here, "nothing placed it yet");
    place(&prefix, build_box());
    assert_eq!(backend.remote(), Some(build_box()));
    let local = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
    assert_eq!(local.location(), Location::Here);
    assert!(!crate::engine::proxy::containers::folders_reach(&backend), "folders here don't reach another computer");
    unplace("3f9a0c1e");
    assert_eq!(backend.location(), Location::Here);
}

#[test]
fn docker_engine_on_another_computer_is_another_engine() {
    let prefix = vec!["--host".to_string(), "npipe:////./pipe/quayside-remote-7a7a7a7a".to_string()];
    place(&prefix, RemoteRef { id: "7a7a7a7a".into(), name: "ci-box".into(), host: "ci-box.lan".into() });
    let remote = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix };
    let local = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
    let in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: crate::engine::strings(&["-d", "Ubuntu", "--exec", "docker"]) };
    // Switching between them ends Watch, which follows one engine's containers (`AppState::activate`).
    assert!(!same_engine(&local, &remote));
    assert!(same_engine(&remote, &remote.clone()), "reconnecting to it is the same engine");
    assert!(same_engine(&local, &in_wsl), "Docker Engine on this computer, however it's reached");
    unplace("7a7a7a7a");
}

#[test]
fn commands_over_ssh_are_quoted_and_get_a_terminal_when_interactive() {
    let prefix: Vec<String> = ["-o", "BatchMode=yes", "-T", "--", "dev@build-box", "podman"].iter().map(|s| s.to_string()).collect();
    let podman = Backend {
        kind: EngineKind::Podman,
        exe: PathBuf::from(if cfg!(windows) { r"C:\Windows\System32\OpenSSH\ssh.exe" } else { "/usr/bin/ssh" }),
        prefix: prefix.clone(),
    };
    assert!(over_ssh(&podman));
    assert_eq!(
        podman.argv(crate::engine::strings(&["ps", "--all", "--format", "json"])),
        ["-o", "BatchMode=yes", "-T", "--", "dev@build-box", "podman", "ps", "--all", "--format", "json"]
    );
    let env = podman
        .args_run(&RunSpec {
            image: "redis:8".into(),
            env: vec![crate::engine::EnvVar { key: "MODE".into(), value: "a b; rm -rf /".into() }],
            ..Default::default()
        })
        .unwrap();
    let argv = podman.argv(env);
    assert!(argv.contains(&"'MODE=a b; rm -rf /'".to_string()), "{argv:?}");
    let shell = podman.argv(crate::engine::strings(&["exec", "-it", "web", "sh", "-c", "exec bash || exec sh"]));
    assert!(shell.contains(&"-tt".to_string()) && !shell.contains(&"-T".to_string()), "{shell:?}");
    assert!(shell.ends_with(&["'exec bash || exec sh'".to_string()]));
    let quiet = podman.argv(crate::engine::strings(&["exec", "web", "cat", "-t", "/x"]));
    assert!(quiet.contains(&"-T".to_string()), "-t after the container is the command's own flag");
}

#[test]
fn ssh_backends_cant_take_paths_on_this_computer() {
    let prefix: Vec<String> = ["-T", "--", "dev@gpu-lab", "podman"].iter().map(|s| s.to_string()).collect();
    let podman = Backend { kind: EngineKind::Podman, exe: PathBuf::from("ssh"), prefix };
    assert!(matches!(podman.engine_path(r"C:\Users\dev\app".into()), Err(EngineError::Unsupported(_))));
}

#[test]
fn remote_bind_mounts_are_named_volumes_or_folders_on_the_host() {
    let remote = build_box();
    assert_eq!(mount_source(&remote, "pgdata".into()).unwrap(), "pgdata");
    assert_eq!(mount_source(&remote, "/srv/app".into()).unwrap(), "/srv/app");
    assert_eq!(mount_source(&remote, "/var/run/docker.sock".into()).unwrap(), "/var/run/docker.sock");
    for local in [r"C:\Users\dev\app", "./data", r"\\server\share", "//server/share", "~/app", "relative/dir"] {
        let refused = mount_source(&remote, local.into());
        assert!(matches!(&refused, Err(EngineError::InvalidInput(m)) if m.contains("build-box can't reach")), "{local}: {refused:?}");
    }
    // A Run on a remote Docker engine maps the source through the same check.
    let prefix = vec!["--host".to_string(), "npipe:////./pipe/quayside-remote-5e5e5e5e".to_string()];
    place(&prefix, RemoteRef { id: "5e5e5e5e".into(), name: "edge".into(), host: "edge.lan".into() });
    let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix };
    let spec = |source: &str| RunSpec {
        image: "nginx".into(),
        volumes: vec![VolumeSpec { source: source.into(), target: "/data".into(), read_only: false }],
        ..Default::default()
    };
    assert!(docker.args_run(&spec("/srv/www")).unwrap().contains(&"/srv/www:/data".to_string()));
    assert!(docker.args_run(&spec(r"C:\site")).is_err());
    unplace("5e5e5e5e");
}

#[test]
fn compose_bind_mounts_from_this_computer_are_refused_on_a_remote_engine() {
    let dir = PathBuf::from(if cfg!(windows) { r"C:\src\shop" } else { "/home/dev/src/shop" });
    let parse = |yaml: &str| crate::engine::compose::parse(yaml, &dir.join("compose.yaml"), &dir, &Default::default()).unwrap();
    let project = parse("services:\n  web:\n    image: nginx\n    volumes:\n      - ./site:/usr/share/nginx/html\n");
    let refused = check_project_mounts(&build_box(), &project);
    assert!(matches!(&refused, Err(EngineError::Unsupported(m)) if m.starts_with("web mounts") && m.contains("build-box can't reach")), "{refused:?}");
    let host_paths = parse(
        "services:\n  agent:\n    image: alpine\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n      - data:/data\nvolumes:\n  data: {}\n",
    );
    assert!(check_project_mounts(&build_box(), &host_paths).is_ok(), "a path on the host and a named volume");
}

#[test]
fn remote_engines_say_what_they_cant_do_from_here() {
    let engine = RemoteEngine {
        id: "77c2b9d0".into(),
        name: "gpu-lab".into(),
        kind: RemoteKind::Podman,
        host: "gpu.lab.example".into(),
        user: None,
        port: None,
        identity: Identity::Agent,
        socket: None,
        terminal: None,
        added_ms: 0,
        forward_apps: Vec::new(),
        facts: None,
    };
    let notes = notes(&engine);
    let unsupported = |feature: &str| notes.iter().any(|c| c.feature == feature && matches!(c.support, Support::Unsupported { .. }));
    for feature in [
        "mounts.local",
        "engine.data",
        "engine.resources",
        "engine.restart",
        "builds.context",
        "files.local",
        "containers.debug.copy",
        "quadlet",
        "containers.checkpoint",
    ] {
        assert!(unsupported(feature), "{feature}");
    }
    let docker = notes_for(RemoteKind::Docker);
    assert!(!docker.iter().any(|c| c.feature == "builds.context"), "Docker builds go through this computer's CLI");
    let info = crate::engine::Detection {
        kind: EngineKind::Podman,
        exe: None,
        prefix: Vec::new(),
        state: crate::engine::model::EngineState::Ready { version: "5.4.2".into() },
        notes,
    }
    .info();
    assert!(info.capabilities.iter().any(|c| c.feature == "containers.pause"), "the engine's own capabilities stay");
}

fn notes_for(kind: RemoteKind) -> Vec<Capability> {
    notes(&RemoteEngine {
        id: "x".into(),
        name: "n".into(),
        kind,
        host: "h".into(),
        user: None,
        port: None,
        identity: Identity::Agent,
        socket: None,
        terminal: None,
        added_ms: 0,
        forward_apps: Vec::new(),
        facts: None,
    })
}
