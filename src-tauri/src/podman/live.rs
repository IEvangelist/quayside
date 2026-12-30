//! Live checks for pods, Kubernetes YAML, Quadlet, secrets, checkpoint and the Ports page's look
//! inside a container (docs/specs/w2-podman-extras.md). Each runs on every engine like the rest of
//! the live suite: Podman does the work, and the other engines must refuse with their reason.
//!
//! ```text
//! cargo test --lib -- --ignored podman::live --test-threads=1
//! ```
//!
//! Everything they make is named `quayside-live-*` and removed again. The Quadlet test's unit is
//! removed from `Drop` too, so a failed assertion doesn't leave a service behind; it never touches
//! another unit. Ports publish on 127.0.0.1 only. `QUAYSIDE_LIVE_QUADLET=1` fails the Quadlet test
//! where systemd can't run units, rather than skipping it (live.yml sets it once the generator is
//! in place).

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{
    CHECKPOINT,
    checkpoint::CheckpointRequest,
    kube::{GenerateRequest, PlayRequest},
    pods::{PodAction, PodRequest, PodStatus},
    quadlet::{self, Host, InstallRequest, UnitAction},
    secrets::SecretMount,
};
use crate::{
    engine::{ACTION_TIMEOUT, Backend, EnvVar, ObjectType, PortSpec, RunSpec, error::EngineError, model::*},
    live::{ALPINE, NGINX, args, ensure_image, temp_dir},
    timeline::Actor,
};

crate::live::on_every_engine!(
    pods_from_containers,
    kube_play_and_generate,
    secrets_reach_containers,
    quadlet_units,
    checkpoint_or_its_reason,
    nothing_listens_inside
);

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

fn loopback(host: u16, container: u16) -> PortSpec {
    PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host), container_port: container, protocol: "tcp".into() }
}

fn sleeper(name: &str) -> RunSpec {
    RunSpec { name: Some(name.into()), image: ALPINE.into(), args: Some(args(&["sleep", "600"])), ..Default::default() }
}

async fn clear(b: &Backend, names: &[&str]) {
    for name in names {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
}

async fn find(b: &Backend, name: &str) -> Option<Container> {
    b.containers().await.unwrap().into_iter().find(|c| c.name == name)
}

fn unsupported<T: std::fmt::Debug>(what: &str, result: Result<T, EngineError>) {
    match result {
        Err(EngineError::Unsupported(reason)) => eprintln!("  {what}: {reason}"),
        other => panic!("{what} should be refused with a reason, but got {other:?}"),
    }
}

/// A pod made from two running containers takes over their ports, keeps the originals stopped
/// under new names, and starts, stops, restarts and goes away as one.
async fn pods_from_containers(b: Backend) {
    if b.kind != EngineKind::Podman {
        unsupported("pods", b.pods().await);
        unsupported("a pod's plan", b.pod_plan(&PodRequest { name: "x".into(), containers: vec!["y".into()] }).await);
        return;
    }
    ensure_image(&b, ALPINE).await;
    // A pod's name is its host name too, so it stays under 63 characters.
    let (pod, web, worker) = (crate::live::name(), crate::live::named("web"), crate::live::named("worker"));
    let (pod, web, worker) = (pod.as_str(), web.as_str(), worker.as_str());
    let kept = [format!("{web}-before-pod"), format!("{worker}-before-pod")];
    let _ = b.pod_remove_as(pod, true, Actor::You).await;
    clear(&b, &[web, worker, &kept[0], &kept[1]]).await;
    let host = port(&b, 18760);
    b.run_container(&RunSpec { ports: vec![loopback(host, 8080)], ..sleeper(web) }).await.unwrap();
    b.run_container(&RunSpec { env: vec![EnvVar { key: "ROLE".into(), value: "worker".into() }], ..sleeper(worker) }).await.unwrap();

    let request = PodRequest { name: pod.into(), containers: vec![web.into(), worker.into()] };
    let plan = b.pod_plan(&request).await.unwrap();
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    assert_eq!(plan.ports.iter().map(|p| (p.host_port, p.container_port)).collect::<Vec<_>>(), [(Some(host), 8080)]);
    assert_eq!(plan.members.iter().map(|m| m.kept_as.as_str()).collect::<Vec<_>>(), [kept[0].as_str(), kept[1].as_str()]);

    let started = Instant::now();
    let mut lines = Vec::new();
    let id = b.pod_create_as(&request, &CancellationToken::new(), &mut |l| lines.push(l), Actor::You).await.unwrap();
    eprintln!("  made {pod} ({id}) in {:?}: {lines:?}", started.elapsed());
    let listed = b.pods().await.unwrap().into_iter().find(|p| p.name == pod).expect("the pod is listed");
    assert_eq!(listed.status, PodStatus::Running, "{listed:?}");
    let names: Vec<&str> = listed.members.iter().filter(|m| !m.infra).map(|m| m.name.as_str()).collect();
    assert_eq!(names, [web, worker], "its copies keep the containers' names");
    assert!(listed.members.iter().any(|m| m.infra), "Podman adds an infra container");
    for original in &kept {
        let c = find(&b, original).await.expect("the original is kept");
        assert_ne!(c.state, ContainerState::Running, "{original} is stopped");
    }
    let detail = b.pod(pod).await.unwrap();
    assert!(detail.ports.iter().any(|p| p.host_port == Some(host) && p.container_port == 8080), "{:?}", detail.ports);
    assert!(detail.shared.iter().any(|n| n == "net"), "{:?}", detail.shared);
    let copy = b.inspect(ObjectType::Container, worker).await.unwrap();
    assert!(copy["Config"]["Env"].as_array().unwrap().iter().any(|e| e == "ROLE=worker"), "the copy keeps its settings");

    b.pod_action_as(pod, PodAction::Stop, Actor::You).await.unwrap();
    let stopped = b.pods().await.unwrap().into_iter().find(|p| p.name == pod).unwrap();
    assert!(matches!(stopped.status, PodStatus::Exited | PodStatus::Stopped), "{:?}", stopped.status);
    b.pod_action_as(pod, PodAction::Start, Actor::You).await.unwrap();
    b.pod_action_as(pod, PodAction::Restart, Actor::You).await.unwrap();
    assert_eq!(b.pods().await.unwrap().into_iter().find(|p| p.name == pod).unwrap().status, PodStatus::Running);

    // A pod's name is its own: a second one by that name is refused before anything changes.
    let again = b.pod_plan(&PodRequest { name: pod.into(), containers: vec![kept[0].clone()] }).await.unwrap();
    assert!(again.problems.iter().any(|p| p.contains("already exists")), "{:?}", again.problems);

    b.pod_remove_as(pod, true, Actor::You).await.unwrap();
    assert!(b.pods().await.unwrap().iter().all(|p| p.name != pod));
    assert!(find(&b, web).await.is_none(), "removing the pod removes its containers");
    clear(&b, &[&kept[0], &kept[1]]).await;
}

/// The plan reads what playing makes; play makes it, Replace makes it again, and generate writes
/// it back out as YAML.
async fn kube_play_and_generate(b: Backend) {
    // The pod's name is its host name too, so it stays under 63 characters.
    let pod = crate::live::name();
    let yaml_for = |host: u16| {
        format!(
            "apiVersion: v1\nkind: Pod\nmetadata:\n  name: {pod}\nspec:\n  containers:\n    - name: web\n      image: docker.io/library/{ALPINE}\n      command: [\"sleep\", \"600\"]\n      ports:\n        - containerPort: 8080\n          hostPort: {host}\n          hostIP: 127.0.0.1\n"
        )
    };
    if b.kind != EngineKind::Podman {
        unsupported("kube plan", b.kube_plan(&yaml_for(1), false).await);
        unsupported("kube generate", b.kube_generate(&GenerateRequest { names: vec!["x".into()], ..Default::default() }).await);
        return;
    }
    ensure_image(&b, ALPINE).await;
    let pod = pod.as_str();
    let web_name = format!("{pod}-web");
    let _ = b.pod_remove_as(pod, true, Actor::You).await;
    let yaml = yaml_for(port(&b, 18770));
    let plan = b.kube_plan(&yaml, false).await.unwrap();
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    assert_eq!(plan.pods.iter().flat_map(|p| p.containers.iter().map(|c| c.name.as_str())).collect::<Vec<_>>(), [web_name.as_str()]);

    let scratch = temp_dir("kube-play");
    let request = PlayRequest { yaml: yaml.clone(), replace: false, start: true };
    let started = Instant::now();
    let mut lines = Vec::new();
    let made = b.kube_play_as(&request, &scratch, CancellationToken::new(), &mut |l| lines.push(l), Actor::You).await.unwrap();
    eprintln!("  played in {:?}: {made:?} {lines:?}", started.elapsed());
    assert_eq!(made, [pod]);
    assert!(std::fs::read_dir(&scratch).unwrap().next().is_none(), "the YAML's file is removed once Podman has read it");
    let web = find(&b, &web_name).await.expect("Podman names the container <pod>-<container>");
    assert_eq!(web.state, ContainerState::Running);

    let exists = b.kube_plan(&yaml, false).await.unwrap();
    assert!(exists.problems.iter().any(|p| p.contains("already exists")), "{:?}", exists.problems);
    let replaced = b.kube_plan(&yaml, true).await.unwrap();
    assert!(replaced.problems.is_empty(), "Replace frees its own port: {:?}", replaced.problems);
    b.kube_play_as(&PlayRequest { replace: true, ..request }, &scratch, CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap();
    let again = find(&b, &web_name).await.expect("made again");
    assert_ne!(again.id, web.id, "Replace makes a new container");

    let generate = GenerateRequest { names: vec![pod.into()], service: true, kind: None };
    let generated = b.kube_generate(&generate).await.unwrap();
    assert!(generated.contains("kind: Pod") && generated.contains("kind: Service") && generated.contains(pod), "{generated}");
    let saved = scratch.join(format!("{pod}.yaml"));
    b.kube_save(&generate, &saved.display().to_string()).await.unwrap();
    assert!(super::kube::read_file(&saved.display().to_string()).await.unwrap().contains(pod), "the saved file reads back to play");

    b.pod_remove_as(pod, true, Actor::You).await.unwrap();
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Kubernetes YAML played in Quayside pulls only from registries the organization allows, and with
/// signed images required its pods start only once each image checks out; one that doesn't leaves
/// nothing behind. One thread, so the policy each part puts in effect holds where the play runs.
mod kube_play_holds_to_the_policy {
    #[tokio::test]
    #[ignore = "live: needs Podman"]
    async fn podman() {
        if let Some(b) = crate::live::backend(crate::engine::model::EngineKind::Podman).await {
            super::kube_play_holds_to_the_policy(b).await
        }
    }
}

async fn kube_play_holds_to_the_policy(b: Backend) {
    ensure_image(&b, ALPINE).await;
    let scratch = temp_dir("kube-policy");
    let play = |pod: &str, image: &str| PlayRequest {
        yaml: format!(
            "apiVersion: v1\nkind: Pod\nmetadata:\n  name: {pod}\nspec:\n  containers:\n    - name: web\n      image: {image}\n      imagePullPolicy: Always\n      command: [\"sleep\", \"600\"]\n"
        ),
        replace: false,
        start: true,
    };

    let pulled = "quayside-live-kube-pull";
    let _ = b.pod_remove_as(pulled, true, Actor::You).await;
    {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "allow": ["ghcr.io/quayside-nowhere"] } }));
        let _windows = crate::org::allow::testing::set(None);
        let err = b
            .kube_play_as(&play(pulled, &format!("docker.io/library/{ALPINE}")), &scratch, CancellationToken::new(), &mut |_| {}, Actor::You)
            .await
            .unwrap_err();
        assert!(matches!(&err, EngineError::Blocked(m) if m.contains("docker.io")), "{err:?}");
    }
    assert!(!b.pods().await.unwrap().iter().any(|p| p.name == pulled), "nothing was made");

    // An image committed here has no registry signature, so its pod is made, checked and removed.
    let (source, unsigned, pod) = ("quayside-live-kube-commit", "localhost/quayside-live-unsigned:1", "quayside-live-kube-signed");
    clear(&b, &[source]).await;
    let _ = b.pod_remove_as(pod, true, Actor::You).await;
    b.run(args(&["create", "--name", source, ALPINE]), ACTION_TIMEOUT).await.unwrap();
    b.run(args(&["commit", source, unsigned]), ACTION_TIMEOUT).await.unwrap();
    {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "requireSigned": true } }));
        let mut request = play(pod, unsigned);
        request.yaml = request.yaml.replace("imagePullPolicy: Always", "imagePullPolicy: Never");
        let err = b.kube_play_as(&request, &scratch, CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap_err();
        assert!(matches!(&err, EngineError::Blocked(m) if m.contains("registries.requireSigned")), "{err:?}");
    }
    assert!(!b.pods().await.unwrap().iter().any(|p| p.name == pod), "the pod it made stopped is removed");
    assert!(find(&b, &format!("{pod}-web")).await.is_none(), "and its container");
    clear(&b, &[source]).await;
    let _ = b.remove(ObjectType::Image, unsigned, true).await;
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Kubernetes YAML is read as Podman reads it: what security review 5 played past the check is
/// named setting by setting (and so refused for an agent), and Podman plays the YAML Quayside read,
/// a merge key and fields in other cases included.
mod kube_play_reads_yaml_as_podman_does {
    #[tokio::test]
    #[ignore = "live: needs Podman"]
    async fn podman() {
        if let Some(b) = crate::live::backend(crate::engine::model::EngineKind::Podman).await {
            super::kube_play_reads_yaml_as_podman_does(b).await
        }
    }
}

async fn kube_play_reads_yaml_as_podman_does(b: Backend) {
    ensure_image(&b, ALPINE).await;
    // Planned only: nothing here is played.
    let review = format!(
        "kind: Pod\nmetadata:\n  name: quayside-live-review\n  annotations: {{io.podman.annotations.volumes-from/tool: other, seccomp.security.alpha.kubernetes.io/pod: unconfined}}\nSpec:\n  HostNetwork: true\n  Containers:\n    - &tool\n      Name: tool\n      Image: docker.io/library/{ALPINE}\n      SecurityContext: {{Privileged: true}}\n      Resources: {{Limits: {{podman.io/device=/dev/sda: 1}}}}\n    - {{<<: *tool, Name: copy}}\n---\nkind: PersistentVolumeClaim\nmetadata:\n  name: quayside-live-review\n  annotations: {{volume.podman.io/type: none, volume.podman.io/device: /, volume.podman.io/mount-options: bind}}\n"
    );
    let plan = b.kube_plan(&review, false).await.unwrap();
    let said = plan.host.join("\n");
    for setting in [
        "sets hostNetwork: true",
        "Container tool in Pod quayside-live-review sets privileged: true",
        "Container copy in Pod quayside-live-review sets privileged: true",
        "the host's device /dev/sda",
        "io.podman.annotations.volumes-from/tool",
        "seccomp.security.alpha.kubernetes.io/pod: unconfined",
        "volume.podman.io/device: /",
        "volume.podman.io/type: none",
        "volume.podman.io/mount-options: bind",
    ] {
        assert!(said.contains(setting), "missing {setting:?} in:\n{said}");
    }

    let pod = "quayside-live-kube-merge";
    let _ = b.pod_remove_as(pod, true, Actor::You).await;
    let yaml = format!(
        "apiVersion: v1\nKind: Pod\nmetadata:\n  name: {pod}\nspec:\n  Containers:\n    - &web\n      name: web\n      Image: docker.io/library/{ALPINE}\n      Command: [\"sleep\", \"600\"]\n      Env: [{{name: FROM, value: anchor}}]\n    - <<: *web\n      name: second\n"
    );
    let plan = b.kube_plan(&yaml, false).await.unwrap();
    assert!(plan.host.is_empty() && plan.problems.is_empty(), "{:?} {:?}", plan.host, plan.problems);
    let scratch = temp_dir("kube-merge");
    let request = PlayRequest { yaml, replace: false, start: true };
    let made = b.kube_play_as(&request, &scratch, CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap();
    assert_eq!(made, [pod]);
    let second = b.inspect(ObjectType::Container, &format!("{pod}-second")).await.expect("the merged container is made");
    assert!(second["Config"]["Env"].as_array().unwrap().iter().any(|e| e == "FROM=anchor"), "it has what the merge gave it: {second}");
    b.pod_remove_as(pod, true, Actor::You).await.unwrap();
    let _ = std::fs::remove_dir_all(&scratch);
}

/// A secret's value reaches a container as a file and as a variable, and goes when it's removed.
async fn secrets_reach_containers(b: Backend) {
    let (name, user) = (crate::live::named("secret"), crate::live::named("user"));
    let (name, user) = (name.as_str(), user.as_str());
    let mount = SecretMount { name: name.into(), ..Default::default() };
    if b.kind != EngineKind::Podman {
        unsupported("secrets", b.secrets().await);
        unsupported("a container with a secret", b.run_container(&RunSpec { secrets: vec![mount], ..sleeper(user) }).await);
        return;
    }
    ensure_image(&b, ALPINE).await;
    clear(&b, &[user]).await;
    // The guard doesn't list secrets, so this one is registered by name.
    crate::live::claim(&b, crate::live::Made::Secret(name.into())).await;
    let value = "live-value-9c41e";
    b.secret_create(name, value).await.unwrap();
    let listed = b.secrets().await.unwrap();
    assert!(listed.iter().any(|s| s.name == name), "{listed:?}");
    let mounts = vec![mount, SecretMount { name: name.into(), env: true, target: Some("LIVE_SECRET".into()) }];
    let spec = RunSpec {
        secrets: mounts,
        args: Some(args(&["sh", "-c", &format!("cat /run/secrets/{name}; echo; echo \"$LIVE_SECRET\"; sleep 600")])),
        ..sleeper(user)
    };
    b.run_container(&spec).await.unwrap();
    let started = Instant::now();
    let logs = loop {
        let out = b.run(args(&["logs", user]), ACTION_TIMEOUT).await.unwrap();
        if out.matches(value).count() >= 2 || started.elapsed() > Duration::from_secs(30) {
            break out;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert_eq!(logs.matches(value).count(), 2, "the file and the variable: {logs}");
    clear(&b, &[user]).await;
    b.secret_remove(name).await.unwrap();
    assert!(b.secrets().await.unwrap().iter().all(|s| s.name != name));
}

/// Takes the live test's unit away however the test ends: stops its service, deletes its file,
/// reloads systemd and removes its containers, synchronously from `Drop`.
struct UnitGuard {
    backend: Backend,
    host: Host,
    file: String,
    service: String,
    containers: Vec<String>,
}

impl Drop for UnitGuard {
    fn drop(&mut self) {
        let run = |argv: Vec<String>, through_engine: bool| {
            let (exe, all) = if through_engine { (self.backend.exe.clone(), self.backend.argv(argv)) } else { ("sh".into(), argv) };
            let mut command = std::process::Command::new(exe);
            command.args(all);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000);
            }
            let _ = command.output();
        };
        let machine = matches!(self.host, Host::Machine { .. });
        let scope = self.host.scope();
        for (script, values) in [
            (quadlet::SYSTEMCTL, vec![scope, "stop", self.service.as_str()]),
            (quadlet::REMOVE, vec![scope, self.file.as_str()]),
            (quadlet::SYSTEMCTL, vec![scope, "daemon-reload"]),
        ] {
            if let Ok(argv) = quadlet::script_args(&self.host, script, &values) {
                run(argv, machine);
            }
        }
        for c in &self.containers {
            run(args(&["rm", "--force", c]), true);
        }
    }
}

/// A running container becomes a systemd service with the same settings and name, which starts,
/// stops and goes away with its unit.
async fn quadlet_units(b: Backend) {
    if b.kind != EngineKind::Podman {
        unsupported("Quadlet", b.quadlet_status(true).await);
        return;
    }
    let status = b.quadlet_status(true).await.unwrap();
    if let Support::Unsupported { reason } = &status.support {
        assert!(std::env::var_os("QUAYSIDE_LIVE_QUADLET").is_none(), "Quadlet should run here: {reason}");
        eprintln!("  skipped: {reason}");
        unsupported("installing a unit", b.quadlet_preview("x", true).await);
        return;
    }
    eprintln!("  units in {:?} {:?}", status.dir, status.host);
    ensure_image(&b, ALPINE).await;
    let name = crate::live::name();
    let name = name.as_str();
    let (file, service, kept) = (format!("{name}.container"), format!("{name}.service"), format!("{name}-before-quadlet"));
    let host = status.host.clone().unwrap();
    let _guard = UnitGuard { backend: b.clone(), host, file: file.clone(), service: service.clone(), containers: vec![name.into(), kept.clone()] };
    clear(&b, &[name, &kept]).await;
    let greeting = "hello \"there\" $HOME 100%";
    let original = b.run_container(&RunSpec { env: vec![EnvVar { key: "GREETING".into(), value: greeting.into() }], ..sleeper(name) }).await.unwrap();

    let preview = b.quadlet_preview(name, false).await.unwrap();
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    assert_eq!((preview.file.as_str(), preview.service.as_str()), (file.as_str(), service.as_str()));
    assert!(preview.text.contains(&format!("ContainerName={name}")), "{}", preview.text);

    let started = Instant::now();
    let mut lines = Vec::new();
    b.quadlet_install_as(
        &InstallRequest { container: name.into(), replace: true, at_login: false },
        &CancellationToken::new(),
        &mut |l| lines.push(l),
        Actor::You,
    )
    .await
    .unwrap();
    eprintln!("  installed in {:?}: {lines:?}", started.elapsed());
    let unit = b.quadlet_units().await.unwrap().units.into_iter().find(|u| u.file == file).expect("the unit is listed");
    assert_eq!((unit.state.active.as_str(), unit.by_quayside, unit.at_login), ("active", true, false), "{unit:?}");
    let running = find(&b, name).await.expect("systemd runs the unit's container under the name");
    assert_ne!(running.id, original, "a new container from the unit");
    let env = b.inspect(ObjectType::Container, name).await.unwrap()["Config"]["Env"].clone();
    assert!(env.as_array().unwrap().iter().any(|e| e.as_str() == Some(&format!("GREETING={greeting}"))), "quotes, $ and % survive the unit: {env}");
    assert!(find(&b, &kept).await.is_some_and(|c| c.state != ContainerState::Running), "the original is kept, stopped");

    b.quadlet_action_as(&file, UnitAction::Stop, Actor::You).await.unwrap();
    let stopped = b.quadlet_units().await.unwrap().units.into_iter().find(|u| u.file == file).unwrap();
    assert_ne!(stopped.state.active, "active", "{stopped:?}");
    b.quadlet_action_as(&file, UnitAction::Start, Actor::You).await.unwrap();
    b.quadlet_remove_as(&file, Actor::You).await.unwrap();
    assert!(b.quadlet_units().await.unwrap().units.iter().all(|u| u.file != file), "the file is gone");
}

/// Checkpoint and restore where CRIU can; everywhere else the reason detection gives.
async fn checkpoint_or_its_reason(b: Backend) {
    let name = crate::live::name();
    let name = name.as_str();
    let request = CheckpointRequest::default();
    let detected = crate::engine::detect(b.kind).await.info().capabilities.into_iter().find(|c| c.feature == CHECKPOINT).map(|c| c.support);
    if let Some(Support::Unsupported { reason }) = detected {
        match b.checkpoint_as(name, &request, CancellationToken::new(), &mut |_| {}, Actor::You).await {
            Err(EngineError::Unsupported(r)) => assert_eq!(r, reason, "the action says what detection said"),
            other => panic!("checkpoint should be refused with {reason:?}, but got {other:?}"),
        }
        eprintln!("  checkpoint: {reason}");
        return;
    }
    ensure_image(&b, ALPINE).await;
    clear(&b, &[name]).await;
    b.run_container(&sleeper(name)).await.unwrap();
    b.checkpoint_as(name, &request, CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap();
    assert_ne!(find(&b, name).await.unwrap().state, ContainerState::Running);
    b.restore_as(name, &Default::default(), CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap();
    assert_eq!(find(&b, name).await.unwrap().state, ContainerState::Running);
    clear(&b, &[name]).await;
}

/// The Ports page's look inside: nothing listens in a sleeping container, nginx listens on 80.
async fn nothing_listens_inside(b: Backend) {
    if b.kind != EngineKind::Podman {
        unsupported("looking inside", crate::endpoints::inside::inside(&b, &["x".into()]).await);
        return;
    }
    ensure_image(&b, ALPINE).await;
    ensure_image(&b, NGINX).await;
    let (quiet, web) = (crate::live::named("quiet"), crate::live::named("web"));
    let (quiet, web) = (quiet.as_str(), web.as_str());
    clear(&b, &[quiet, web]).await;
    let quiet_id = b.run_container(&RunSpec { ports: vec![loopback(port(&b, 18780), 9)], ..sleeper(quiet) }).await.unwrap();
    let web_port = port(&b, 18781);
    let web_id =
        b.run_container(&RunSpec { name: Some(web.into()), image: NGINX.into(), ports: vec![loopback(web_port, 80)], ..Default::default() }).await.unwrap();
    // nginx answers once it listens; only then is the answer inside worth checking (it's kept a minute).
    crate::live::http_get(&format!("http://127.0.0.1:{web_port}/"), Duration::from_secs(60)).await;
    let found = crate::endpoints::inside::inside(&b, &[quiet_id.clone(), web_id.clone()]).await.unwrap();
    eprintln!("  inside: {found:?}");
    assert_eq!(found[0].listening.as_deref(), Some(&[][..]), "nothing listens in the sleeping container");
    assert!(found[1].listening.as_ref().is_some_and(|l| l.contains(&80)), "nginx listens on 80");
    clear(&b, &[quiet, web]).await;
}
