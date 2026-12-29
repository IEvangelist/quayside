//! Parsers, arguments and plans for Podman's own features, against the shapes Podman 5 prints
//! (`tests/fixtures/podman`). `live.rs` runs the same paths against Podman itself.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    checkpoint::{self, CheckpointRequest, RestoreRequest},
    kube::{self, Existing, GenerateRequest, KubeObject},
    pods::{self, Member, Pod, PodAction, PodMember, PodStatus},
    quadlet::{self, Host, QuadletList, QuadletUnit},
    secrets::{self, SecretMount},
    *,
};
use crate::{
    engine::{Backend, PortSpec, RunSpec, error::EngineError, ops::source, parse::parse_time, strings},
    live::fixture,
    timeline::Actor,
};

fn read(path: &str) -> String {
    std::fs::read_to_string(fixture(path)).unwrap()
}

fn backend(kind: EngineKind) -> Backend {
    Backend { kind, exe: "no-such-engine.exe".into(), prefix: Vec::new() }
}

fn reason(support: Support) -> String {
    match support {
        Support::Unsupported { reason } => reason,
        Support::Available => String::new(),
    }
}

fn container(id: &str, name: &str, ports: &[(u16, u16)]) -> Container {
    Container {
        id: id.into(),
        name: name.into(),
        image: "nginx".into(),
        command: None,
        state: ContainerState::Running,
        health: None,
        status: "Up 2 minutes".into(),
        created_at: None,
        ports: ports.iter().map(|(h, c)| PortBinding { host_ip: None, host_port: Some(*h), container_port: *c, protocol: "tcp".into() }).collect(),
        compose_project: None,
        compose_service: None,
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

fn pod(name: &str, members: &[&str]) -> Pod {
    Pod {
        id: format!("{name}-id"),
        name: name.into(),
        status: PodStatus::Running,
        created_at: None,
        infra_id: None,
        members: members.iter().map(|id| PodMember { id: id.to_string(), name: id.to_string(), state: ContainerState::Running, infra: false }).collect(),
        networks: Vec::new(),
        labels: BTreeMap::new(),
    }
}

/// A running container publishing `ports`, read as a pod's copy of it would be.
fn member(name: &str, ports: &[(u16, u16)]) -> Member {
    let bindings: serde_json::Map<String, Value> =
        ports.iter().map(|(host, c)| (format!("{c}/tcp"), json!([{ "HostIp": "", "HostPort": host.to_string() }]))).collect();
    let c = json!({
        "Id": format!("id-{name}"),
        "Name": name,
        "State": { "Running": true },
        "Config": { "Image": format!("docker.io/library/{name}:1") },
        "HostConfig": { "NetworkMode": "bridge", "PortBindings": bindings },
        "NetworkSettings": { "Networks": {} }
    });
    Member { id: format!("id-{name}"), pod: None, infra: false, mode: "bridge".into(), source: source(&c, None, EngineKind::Podman).unwrap() }
}

#[test]
fn only_podman_has_its_features() {
    for kind in [EngineKind::Wslc, EngineKind::Docker, EngineKind::Apple] {
        for c in capabilities(kind) {
            assert!(matches!(&c.support, Support::Unsupported { reason } if !reason.is_empty()), "{kind:?} {}", c.feature);
        }
    }
    let podman: Vec<&str> = capabilities(EngineKind::Podman).into_iter().filter(|c| c.support != Support::Available).map(|c| c.feature).collect();
    assert_eq!(podman, if NATIVE { vec![] } else { vec![CHECKPOINT] }, "a Podman machine has no CRIU");
    assert!(reason(secrets_support(EngineKind::Docker)).contains("Swarm"));
    assert!(reason(pods_support(EngineKind::Wslc)).starts_with("WSL Containers has no pods"));
    let all = crate::engine::capabilities(EngineKind::Podman);
    for feature in [PODS, KUBE_PLAY, KUBE_GENERATE, QUADLET, SECRETS, CHECKPOINT] {
        assert!(all.iter().any(|c| c.feature == feature), "engine::capabilities lists {feature}");
    }
}

#[test]
fn checkpoint_notes_come_from_podman_info() {
    let rootless = json!({ "host": { "security": { "rootless": true } } });
    let rootful = json!({ "host": { "security": { "rootless": false } } });
    let notes = |info: &Value, criu: bool| notes_with(info, || criu).into_iter().map(|n| (n.feature, reason(n.support))).collect::<Vec<_>>();
    if NATIVE {
        assert_eq!(notes(&rootless, true), [(CHECKPOINT, CHECKPOINT_ROOTLESS.to_string())]);
        assert_eq!(notes(&rootful, false), [(CHECKPOINT, CHECKPOINT_NO_CRIU.to_string())]);
        assert!(notes(&rootful, true).is_empty());
    } else {
        assert!(notes(&rootless, false).is_empty(), "the machine's own reason stands");
    }
    assert!(notes(&json!({}), false).is_empty(), "an unknown answer makes no claim");
}

#[test]
fn names_podman_takes() {
    assert_eq!(object_name(" shop ", "pod").unwrap(), "shop");
    for bad in ["", "-shop", "a b", "a/b", "ä", ".hidden"] {
        assert!(object_name(bad, "pod").is_err(), "{bad}");
    }
    assert!(object_name(&"a".repeat(129), "pod").is_err());
}

#[test]
fn pods_list_from_podman_5() {
    let list = pods::parse_pods(&read("podman/pod-ps-5.json"));
    assert_eq!(list.iter().map(|p| (p.name.as_str(), p.status)).collect::<Vec<_>>(), [("batch", PodStatus::Created), ("shop", PodStatus::Degraded)]);
    let shop = &list[1];
    let members: Vec<_> = shop.members.iter().map(|m| (m.name.as_str(), m.state, m.infra)).collect();
    assert_eq!(
        members,
        [("shop-api", ContainerState::Exited, false), ("shop-web", ContainerState::Running, false), ("1c2d3e4f5a6b-infra", ContainerState::Running, true)],
        "the infra container last"
    );
    assert_eq!(shop.created_at, parse_time("2026-12-27T15:41:12Z"));
    assert_eq!(shop.networks, ["podman"]);
    assert_eq!(list[0].labels.get("app").map(String::as_str), Some("batch"));
    assert!(list[0].members[0].infra && list[0].members[0].state == ContainerState::Created);
    assert!(pods::parse_pods("[]").is_empty() && pods::parse_pods("").is_empty());
}

#[test]
fn a_pods_inspect_gives_its_ports_and_namespaces() {
    let text = read("podman/pod-inspect-5.json");
    let d = pods::parse_pod_inspect(&text).unwrap();
    assert_eq!((d.pod.name.as_str(), d.pod.status), ("shop", PodStatus::Degraded));
    let ports: Vec<_> = d.ports.iter().map(|p| (p.host_ip.as_deref(), p.host_port, p.container_port)).collect();
    assert_eq!(ports, [(None, Some(8080), 80), (Some("127.0.0.1"), Some(19090), 9090)]);
    assert_eq!(d.shared, ["ipc", "net", "uts"]);
    assert_eq!(d.exit_policy.as_deref(), Some("continue"));
    assert_eq!((d.dns.as_slice(), d.hosts.as_slice()), (&["1.1.1.1".to_string()][..], &["api.local:10.0.0.5".to_string()][..]));
    assert!(d.create_command.as_deref().is_some_and(|c| c.starts_with("podman pod create --name shop")));
    assert_eq!(d.pod.members.last().map(|m| m.infra), Some(true));
    // Before Podman 5, inspect gave the object itself rather than an array of one.
    let object = serde_json::from_str::<Value>(&text).unwrap()[0].to_string();
    assert_eq!(pods::parse_pod_inspect(&object).unwrap(), d);
    assert!(pods::parse_pod_inspect("not json").is_err());
}

#[test]
fn pod_actions_take_a_name_and_never_an_option() {
    assert_eq!(pods::args_action("shop", PodAction::Unpause).unwrap(), strings(&["pod", "unpause", "shop"]));
    assert_eq!(pods::args_remove("shop", true).unwrap(), strings(&["pod", "rm", "--force", "shop"]));
    assert_eq!(pods::args_remove("shop", false).unwrap(), strings(&["pod", "rm", "shop"]));
    assert!(pods::args_action("--all", PodAction::Stop).is_err());
}

#[test]
fn a_container_joins_a_pod_on_podman_only() {
    let spec = RunSpec { image: "alpine".into(), pod: Some("shop".into()), ..Default::default() };
    assert!(backend(EngineKind::Podman).args_spec(&spec, false).unwrap().windows(2).any(|w| w == ["--pod", "shop"]));
    assert!(matches!(backend(EngineKind::Docker).args_spec(&spec, false), Err(EngineError::Unsupported(r)) if r.contains("no pods")));
    let port = PortSpec { host_ip: None, host_port: Some(8080), container_port: 80, protocol: "tcp".into() };
    let published = RunSpec { ports: vec![port], ..spec.clone() };
    assert!(matches!(backend(EngineKind::Podman).args_spec(&published, false), Err(EngineError::InvalidInput(m)) if m.contains("through its pod")));
    let networked = RunSpec { network: Some("backend".into()), ..spec };
    assert!(backend(EngineKind::Podman).args_spec(&networked, false).is_err());
}

#[test]
fn a_pod_from_containers_is_planned_before_anything_changes() {
    let containers = [container("id-web", "web", &[(8080, 80)]), container("id-api", "api", &[(3000, 3000)]), container("id-old", "web-before-pod", &[])];
    let plan = pods::plan("shop", &[member("web", &[(8080, 80)]), member("api", &[(3000, 3000)])], &[], &containers);
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    let ports: Vec<_> = plan.ports.iter().map(|p| (p.host_port, p.container_port, p.from.as_str())).collect();
    assert_eq!(ports, [(Some(8080), 80, "web"), (Some(3000), 3000, "api")], "the pod publishes what its containers did");
    let kept: Vec<_> = plan.members.iter().map(|m| (m.name.as_str(), m.kept_as.as_str())).collect();
    assert_eq!(kept, [("web", "web-before-pod-2"), ("api", "api-before-pod")], "a kept name no container has");
    assert!(plan.start, "a running container's pod starts");
    assert!(plan.notes[0].contains("copies each one in"), "{:?}", plan.notes);
    assert_eq!(pods::args_create(&plan).unwrap(), strings(&["pod", "create", "--name", "shop", "--publish", "8080:80/tcp", "--publish", "3000:3000/tcp"]));

    // Two containers can't listen on one port in a shared network, or publish one host port.
    let clash = pods::plan("shop", &[member("a", &[(8080, 80)]), member("b", &[(8081, 80)])], &[], &[]);
    assert!(clash.problems.iter().any(|p| p.starts_with("a and b both publish port 80/tcp")), "{:?}", clash.problems);
    let host = pods::plan("shop", &[member("a", &[(8080, 80)]), member("b", &[(8080, 81)])], &[], &[]);
    assert!(host.problems.iter().any(|p| p == "a and b both publish host port 8080."), "{:?}", host.problems);

    let mut in_pod = member("c", &[]);
    in_pod.pod = Some("other".into());
    let mut infra = member("d-infra", &[]);
    infra.infra = true;
    let mut on_host = member("e", &[]);
    on_host.mode = "host".into();
    let refused = pods::plan("shop", &[in_pod, infra, on_host], &[pod("shop", &[])], &[]);
    assert_eq!(refused.problems.len(), 4, "{:?}", refused.problems);
    assert!(refused.problems[0].starts_with("A pod named shop already exists"));
    assert!(refused.members.is_empty() && refused.notes.is_empty());
    assert!(pods::plan("shop", &[], &[], &[]).problems.iter().any(|p| p.contains("at least one container")));
}

#[test]
fn a_containers_copy_in_a_pod_uses_the_pods_network() {
    let mut read = member("web", &[(8080, 80)]).source;
    read.spec.network = Some("backend".into());
    read.spec.hostname = Some("web.local".into());
    read.spec.dns = vec!["1.1.1.1".into()];
    read.spec.extra_hosts = vec![("api.local".into(), "10.0.0.5".into())];
    let spec = pods::member_spec(&read, "web", "shop");
    assert!(spec.ports.is_empty() && spec.network.is_none() && spec.hostname.is_none() && spec.dns.is_empty() && spec.extra_hosts.is_empty());
    assert_eq!((spec.name.as_deref(), spec.pod.as_deref()), (Some("web"), Some("shop")));
    let args = backend(EngineKind::Podman).args_spec(&spec, false).unwrap();
    assert_eq!(&args[..3], ["create", "--name", "web"]);
    assert!(args.windows(2).any(|w| w == ["--pod", "shop"]), "{args:?}");
}

#[test]
fn kube_yaml_splits_into_its_objects() {
    let docs = kube::objects("kind: Pod\nmetadata: {name: a}\n---\n# only a comment\n---   \nkind: Pod\nmetadata: {name: b}\n...\n").unwrap();
    assert_eq!(docs.len(), 2, "the comment-only document is left out");
    // A document can start on its marker's line, as yaml.v3 reads it; it isn't dropped.
    let inline = kube::objects("kind: Pod\nmetadata: {name: a}\n--- {kind: Pod, metadata: {name: hidden}}\n").unwrap();
    assert_eq!(inline.iter().filter_map(|o| o.pointer("/metadata/name")).collect::<Vec<_>>(), ["a", "hidden"]);
    let list = kube::objects("kind: List\nitems:\n  - kind: Pod\n    metadata: {name: a}\n  - kind: Pod\n    metadata: {name: b}\n").unwrap();
    assert_eq!(list.len(), 2, "a List's items");
    let broken = kube::objects("kind: Pod\n---\nkind: [unclosed\n").unwrap_err();
    assert!(matches!(&broken, EngineError::InvalidInput(m) if m.starts_with("Document 2 isn't YAML")), "{broken:?}");
    assert!(matches!(kube::objects("- just\n- a list\n"), Err(EngineError::InvalidInput(m)) if m.contains("isn't a Kubernetes object")));
    assert!(kube::objects(&"x".repeat(kube::MAX_YAML + 1)).is_err());
}

/// The YAML security review 5 played past the check: fields in other cases, a merge key, a
/// document on its marker's line, a claim that binds the host's root, a device asked for as a
/// resource, and the annotations Podman and the runtime act on.
const REVIEW: &str = r#"apiVersion: v1
kind: Pod
x-shared: &shared
  HostNetwork: true
  SecurityContext: {SeccompProfile: {Type: Localhost, LocalhostProfile: lax.json}}
metadata:
  name: review
  annotations:
    io.podman.annotations.volumes-from/tool: host-mounter
    seccomp.security.alpha.kubernetes.io/pod: unconfined
    container.apparmor.security.beta.kubernetes.io/tool: unconfined
    run.oci.hooks.stdout: /etc/cron.d/quayside
    io.podman.annotations.label/tool: disable
spec:
  <<: *shared
  Volumes:
    - Name: root
      HostPath: {path: /}
  Containers:
    - Name: tool
      Image: docker.io/library/alpine:3.21
      SecurityContext: {Privileged: true, ProcMount: Unmasked}
      Resources:
        Limits:
          podman.io/device=/dev/sda: 1
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: hostroot
  annotations:
    volume.podman.io/type: none
    volume.podman.io/device: /
    volume.podman.io/mount-options: bind
    volume.podman.io/import-source: /etc/shadow
spec: {accessModes: [ReadWriteOnce]}
--- {apiVersion: v1, kind: Pod, metadata: {name: hidden}, spec: {hostIPC: true, containers: [{name: x, image: "docker.io/library/alpine:3.21"}]}}
"#;

fn nothing_there() -> (HashSet<String>, HashSet<String>) {
    (HashSet::new(), HashSet::new())
}

#[test]
fn yaml_is_read_as_podman_reads_it_and_every_way_in_is_named() {
    let (none, no_names) = nothing_there();
    let existing = Existing { pods: &[], volumes: &none, secrets: &no_names, containers: &[], images: &none, elsewhere: None };
    let found = kube::objects(REVIEW).unwrap();
    let plan = kube::plan(&found, false, &existing);
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    let said = plan.host.join("\n");
    for expected in [
        "Pod review sets hostNetwork: true, which puts it on the host's network instead of its own.",
        "Pod review mounts the host folder / as root (hostPath).",
        "Pod review uses the seccomp profile lax.json from the computer Podman runs on (seccompProfile: Localhost).",
        "Container tool in Pod review sets privileged: true, which gives it the host's devices and every capability.",
        "Container tool in Pod review sets procMount: Unmasked",
        "Container tool in Pod review gets the host's device /dev/sda (resources: podman.io/device=/dev/sda).",
        "Pod review gives container tool the volumes of host-mounter, with any host folders they mount (io.podman.annotations.volumes-from/tool).",
        "Pod review sets seccomp.security.alpha.kubernetes.io/pod: unconfined, which lifts the limits on the system calls its containers make.",
        "Pod review sets container.apparmor.security.beta.kubernetes.io/tool: unconfined, which lifts AppArmor's limits on that container.",
        "Pod review sets run.oci.hooks.stdout, which the container runtime acts on outside the containers.",
        "Pod review sets io.podman.annotations.label/tool: disable, which changes how SELinux confines container tool.",
        "PersistentVolumeClaim hostroot sets volume.podman.io/device: /, which mounts that from the computer Podman runs on as the volume.",
        "PersistentVolumeClaim hostroot sets volume.podman.io/type: none",
        "PersistentVolumeClaim hostroot sets volume.podman.io/mount-options: bind",
        "PersistentVolumeClaim hostroot imports /etc/shadow, a file on the computer Podman runs on, into the volume (volume.podman.io/import-source).",
        "Pod hidden sets hostIPC: true, which shares the host's shared memory with it.",
    ] {
        assert!(said.contains(expected), "missing {expected:?} in:\n{said}");
    }
    assert_eq!(plan.pods.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["review", "hidden"]);

    // A plain pod still plays, and a tmpfs claim reaches nothing.
    let plain = "apiVersion: v1\nkind: Pod\nmetadata: {name: plain}\nspec:\n  containers:\n    - name: web\n      image: nginx\n      ports: [{containerPort: 80, hostPort: 8080, hostIP: 127.0.0.1}]\n---\nkind: PersistentVolumeClaim\nmetadata:\n  name: scratch\n  annotations: {volume.podman.io/type: tmpfs, volume.podman.io/device: tmpfs, volume.podman.io/mount-options: size=64m}\n";
    let plain = kube::plan(&kube::objects(plain).unwrap(), false, &existing);
    assert!(plain.host.is_empty() && plain.problems.is_empty(), "{:?} {:?}", plain.host, plain.problems);

    // Each runtime annotation, the Kelvin sign Go folds to a k, and an image from the host's files.
    let more = "kind: Pod\nmetadata:\n  name: more\n  annotations: {org.systemd.property.DeviceAllow: \"/dev/sda rwm\", io.containers.trace-syscall: \"of:/etc/x\", io.podman.annotations.userns: \"ns:/proc/1/ns/user\", io.podman.annotations.device-cgroup-rule/x: \"b *:* rwm\"}\n  labels: {PODMAN_SYSTEMD_UNIT: sshd.service}\nspec:\n  hostNetwor\u{212A}: true\n  containers:\n    - {name: x, image: \"docker-archive:/home/me/x.tar\", resources: {requests: {nvidia.com/gpu=all: 1, cpu: 1}}}\n";
    let more = kube::plan(&kube::objects(more).unwrap(), false, &existing).host.join("\n");
    for expected in [
        "Pod more sets hostNetwork: true",
        "Pod more sets org.systemd.property.DeviceAllow, a systemd setting",
        "Pod more sets io.containers.trace-syscall, which writes a file",
        "Pod more joins the user namespace ns:/proc/1/ns/user",
        "Pod more lets container x use the host's devices b *:* rwm",
        "Pod more names the systemd unit sshd.service in the label PODMAN_SYSTEMD_UNIT",
        "Container x in Pod more takes its image from docker-archive:/home/me/x.tar, files on the computer Podman runs on",
        "Container x in Pod more gets the host's device nvidia.com/gpu=all",
    ] {
        assert!(more.contains(expected), "missing {expected:?} in:\n{more}");
    }
    assert!(!more.contains("cpu"), "cpu is a resource, not a device: {more}");
}

#[test]
fn podman_plays_the_yaml_quayside_read() {
    let found = kube::objects(REVIEW).unwrap();
    let played = kube::yaml_of(&found);
    assert!(!played.contains("<<") && !played.contains("HostNetwork"), "{played}");
    assert!(played.contains("\"hostNetwork\": true") && played.contains("\"privileged\": true"), "merged and named as Kubernetes names them:\n{played}");
    assert_eq!(kube::objects(&played).unwrap(), found, "Podman's copy reads back as what was checked");

    // A character libyaml would take for a line break is escaped, so it reads back the same.
    let odd = kube::objects("kind: Pod\nmetadata: {name: a, annotations: {note: \"one\u{2028}two\u{85}three\"}}\n").unwrap();
    let played = kube::yaml_of(&odd);
    assert!(played.contains("one\\u2028two\\u0085three") && !played.contains('\u{2028}'), "{played}");
    assert_eq!(kube::objects(&played).unwrap(), odd);

    // Numbers as yaml.v3 reads them: 0644 is octal, as Kubernetes files mean it.
    let mode = kube::objects("kind: Pod\nmetadata: {name: a}\nspec: {volumes: [{name: c, configMap: {name: c, defaultMode: 0644}}]}\n").unwrap();
    assert_eq!(mode[0].pointer("/spec/volumes/0/configMap/defaultMode"), Some(&json!(420)));
}

#[test]
fn a_field_written_twice_in_any_case_is_refused() {
    let err = kube::objects("kind: Pod\nmetadata: {name: a}\nspec: {hostNetwork: false, HostNetwork: true, containers: []}\n").unwrap_err();
    assert!(matches!(&err, EngineError::InvalidInput(m) if m.contains("writes hostNetwork twice") && m.contains("HostNetwork")), "{err:?}");
    // Labels and annotations are data: keys that differ only in case are two of them.
    assert!(kube::objects("kind: Pod\nmetadata: {name: a, labels: {App: x, app: y}}\n").is_ok());
    // An exact repeat is refused as yaml.v3 refuses it.
    assert!(kube::objects("kind: Pod\nkind: Pod\n").is_err());
}

#[test]
fn a_kube_plan_says_what_playing_makes() {
    let objects = kube::objects(&read("podman/kube-shop.yaml")).unwrap();
    let pods = [pod("shop", &["id-web"])];
    let volumes: HashSet<String> = ["shop-data".to_string()].into();
    let secrets: HashSet<String> = ["shop-db".to_string()].into();
    let containers = [container("id-web", "web", &[(8080, 80)])];
    let images: HashSet<String> = ["nginx:1.29-alpine".to_string()].into();
    let existing =
        Existing { pods: &pods, volumes: &volumes, secrets: &secrets, containers: &containers, images: &images, elsewhere: Some("inside the Podman machine") };
    let plan = kube::plan(&objects, false, &existing);
    assert_eq!(plan.documents, 7, "the comment-only document is left out");
    let made: Vec<_> = plan.pods.iter().map(|p| (p.name.as_str(), p.kind.as_str(), p.exists)).collect();
    assert_eq!(made, [("shop", "Pod", true), ("worker-pod", "Deployment", false)]);
    assert_eq!(plan.pods[0].containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["shop-web", "shop-api"]);
    let worker: Vec<_> = plan.pods[1].containers.iter().map(|c| (c.name.as_str(), c.init)).collect();
    assert_eq!(worker, [("worker-pod-migrate", true), ("worker-pod-worker", false)]);
    assert_eq!((plan.pods[1].ports[0].host_port, plan.pods[1].ports[0].protocol.as_str()), (9000, "udp"));
    assert_eq!(plan.volumes, [KubeObject { name: "shop-data".into(), exists: true }]);
    assert_eq!(plan.secrets, [KubeObject { name: "shop-db".into(), exists: true }]);
    assert_eq!(plan.config_maps, ["shop-settings"]);
    assert_eq!(plan.pulls, ["shop-api:latest", "ghcr.io/example/worker:2.1"], "nginx is on the engine already");
    assert_eq!(plan.skipped.len(), 2, "the Service and the Ingress: {:?}", plan.skipped);
    assert!(plan.warnings.iter().any(|w| w.contains("asks for 3 replicas")));
    assert!(plan.warnings.iter().any(|w| w.contains("mounts /srv/site, a folder inside the Podman machine, not on this computer")), "{:?}", plan.warnings);
    let here = kube::plan(&objects, false, &Existing { elsewhere: None, ..existing });
    assert!(!here.warnings.iter().any(|w| w.contains("/srv/site")), "a hostPath on this computer is where it says");
    let remote = kube::plan(&objects, false, &Existing { elsewhere: Some("on build-01.lab"), ..existing });
    assert!(remote.warnings.iter().any(|w| w.contains("a folder on build-01.lab")), "{:?}", remote.warnings);
    let problem = |text: &str| plan.problems.iter().any(|p| p.contains(text));
    assert!(problem("A pod named shop already exists"), "{:?}", plan.problems);
    assert!(problem("A secret named shop-db already exists"));
    assert!(problem("Host port 8080 is already published by web"));
    assert_eq!(plan.pods[0].ports[0].taken_by.as_deref(), Some("web"));

    // Replace removes the old pod first, so its own port is free again.
    let replaced = kube::plan(&objects, true, &existing);
    assert!(replaced.problems.is_empty(), "{:?}", replaced.problems);
    assert_eq!(replaced.pods[0].ports[0].taken_by, None);

    let (none, no_names) = (HashSet::new(), HashSet::new());
    let empty = Existing { pods: &[], volumes: &none, secrets: &no_names, containers: &[], images: &none, elsewhere: None };
    let nothing = kube::plan(&kube::objects("kind: Service\nmetadata: {name: a}\n").unwrap(), false, &empty);
    assert!(nothing.problems.iter().any(|p| p.contains("has no Pod, Deployment")));
    let unnamed = kube::plan(&kube::objects("kind: Pod\nspec: {}\n").unwrap(), false, &empty);
    assert!(unnamed.problems.iter().any(|p| p.contains("no metadata.name")));
    // The shop publishes its ports on every address and mounts a host folder.
    assert_eq!(plan.host.len(), 3, "{:?}", plan.host);
    assert!(plan.host[0].starts_with("Pod shop mounts the host folder /srv/site as site (hostPath)"), "{:?}", plan.host);
}

#[test]
fn yaml_that_reaches_past_its_containers_is_named_setting_by_setting() {
    let yaml = r#"
kind: Pod
metadata: {name: probe}
spec:
  hostNetwork: true
  hostPID: true
  hostIPC: "true"
  securityContext:
    seccompProfile: {type: Unconfined}
  volumes:
    - name: engine
      hostPath: {path: /var/run/docker.sock}
  containers:
    - name: tool
      image: alpine:3.21
      imagePullPolicy: Always
      securityContext:
        privileged: true
        allowPrivilegeEscalation: true
        capabilities: {add: [NET_ADMIN, SYS_ADMIN]}
      ports:
        - {containerPort: 80, hostPort: 8080}
        - {containerPort: 81, hostPort: 8081, hostIP: 127.0.0.1}
        - {containerPort: 82, hostPort: 8082, hostIP: 0.0.0.0}
        - {containerPort: 83, hostPort: 8083, hostIP: 192.168.1.5}
        - {containerPort: 84, hostPort: 8084, hostIP: "::1"}
"#;
    let (none, no_names) = (HashSet::new(), HashSet::new());
    let images: HashSet<String> = ["alpine:3.21".to_string()].into();
    let existing = Existing { pods: &[], volumes: &none, secrets: &no_names, containers: &[], images: &images, elsewhere: None };
    let plan = kube::plan(&kube::objects(yaml).unwrap(), false, &existing);
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    let said = plan.host.join("\n");
    for expected in [
        "Pod probe sets hostNetwork: true, which puts it on the host's network instead of its own.",
        "Pod probe sets hostPID: true, which lets it see and signal the host's processes.",
        "Pod probe sets hostIPC: true, which shares the host's shared memory with it.",
        "Pod probe mounts the host folder /var/run/docker.sock as engine (hostPath).",
        "Pod probe sets seccompProfile: Unconfined",
        "Container tool in Pod probe sets privileged: true, which gives it the host's devices and every capability.",
        "Container tool in Pod probe sets allowPrivilegeEscalation: true",
        "Container tool in Pod probe adds the capabilities NET_ADMIN, SYS_ADMIN (capabilities.add).",
        "Container tool in Pod probe publishes host port 8080 on every address",
        "Container tool in Pod probe publishes host port 8082 on every address",
        "Container tool in Pod probe publishes host port 8083 on 192.168.1.5",
    ] {
        assert!(said.contains(expected), "missing {expected:?} in:\n{said}");
    }
    assert_eq!(plan.host.len(), 11, "loopback ports and nothing else: {said}");
    assert_eq!(plan.pulls, ["alpine:3.21"], "pulled every time, though the engine has it");
    assert_eq!(kube::images(&kube::objects(yaml).unwrap()), [("alpine:3.21".to_string(), true)]);

    let safe = "kind: Deployment\nmetadata: {name: web}\nspec:\n  template:\n    spec:\n      containers:\n        - name: web\n          image: nginx\n          securityContext: {privileged: false, allowPrivilegeEscalation: false, capabilities: {drop: [ALL]}}\n          ports: [{containerPort: 80, hostPort: 8080, hostIP: 127.0.0.1}]\n";
    assert!(kube::plan(&kube::objects(safe).unwrap(), false, &existing).host.is_empty());
}

#[test]
fn kube_arguments_and_paths() {
    let request = GenerateRequest { names: vec!["shop".into()], service: true, kind: Some("deployment".into()) };
    assert_eq!(kube::args_generate(&request).unwrap(), strings(&["kube", "generate", "--service", "--type", "deployment", "shop"]));
    assert!(kube::args_generate(&GenerateRequest::default()).is_err());
    assert!(kube::args_generate(&GenerateRequest { names: vec!["x".into()], kind: Some("cronjob".into()), ..Default::default() }).is_err());
    assert!(kube::args_generate(&GenerateRequest { names: vec!["--all".into()], ..Default::default() }).is_err());
    let file = std::env::temp_dir().join("shop.yaml");
    let mut expected = strings(&["kube", "play", "--replace", "--start=false"]);
    expected.push(file.display().to_string());
    assert_eq!(kube::args_play(&file, true, false, false), expected);
    assert_eq!(kube::args_play(&file, false, true, false).len(), 3);
    assert_eq!(kube::args_play(std::path::Path::new("-"), false, true, false), strings(&["kube", "play", "-"]), "Podman over SSH reads the YAML on stdin");
    assert_eq!(
        kube::args_play(std::path::Path::new("-"), false, true, true),
        strings(&["kube", "play", "--build=false", "-"]),
        "Podman's own client never builds from a folder named after an image"
    );

    let dir = std::env::temp_dir();
    assert!(kube::yaml_path("shop.yaml", false).is_err(), "a relative path");
    assert!(kube::yaml_path(&dir.join("shop.txt").display().to_string(), false).is_err());
    assert!(kube::yaml_path(&dir.join("no-such-folder-here").join("shop.yaml").display().to_string(), false).is_err());
    assert!(kube::yaml_path(&dir.join("shop.YML").display().to_string(), false).is_ok());
    assert!(kube::yaml_path(&dir.join("no-such-file.yaml").display().to_string(), true).is_err());
}

#[tokio::test]
async fn a_kubeconfig_isnt_read_as_yaml_to_play() {
    let dir = std::env::temp_dir().join(format!("quayside-kube-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.yaml");
    std::fs::write(&config, "apiVersion: v1\nkind: Config\nusers:\n- name: me\n  user: {token: abc}\n").unwrap();
    let refused = kube::read_file(&config.display().to_string()).await.unwrap_err();
    assert!(refused.to_string().contains("kubeconfig"), "{refused}");
    let pod = dir.join("pod.yml");
    std::fs::write(&pod, "kind: Pod\nmetadata: {name: a}\n").unwrap();
    assert!(kube::read_file(&pod.display().to_string()).await.unwrap().contains("kind: Pod"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn secrets_list_in_either_shape() {
    let list = secrets::parse_secrets(&read("podman/secret-ls-5.json"));
    assert_eq!(list.iter().map(|s| (s.name.as_str(), s.driver.as_str())).collect::<Vec<_>>(), [("api-token", "pass"), ("shop-db-password", "file")]);
    assert_eq!(list[1].created_at, parse_time("2026-12-26T20:03:51Z"));
    assert_eq!(list[1].labels.get("app").map(String::as_str), Some("shop"));
    // What `secret ls --format '{{json .}}'` prints: a line each, its times in words.
    let now = 1_798_000_000;
    let lines = "{\"ID\":\"0b7a\",\"Name\":\"shop-db-password\",\"Driver\":\"file\",\"CreatedAt\":\"3 hours ago\",\"UpdatedAt\":\"About a minute ago\"}\n{\"ID\":\"91fe\",\"Name\":\"api-token\",\"Driver\":\"file\",\"CreatedAt\":\"Less than a second ago\",\"UpdatedAt\":\"2 weeks ago\"}\n";
    let flat = secrets::parse_secrets_at(lines, now);
    assert_eq!(
        flat.iter().map(|s| (s.name.as_str(), s.created_at)).collect::<Vec<_>>(),
        [("api-token", Some(now)), ("shop-db-password", Some(now - 3 * 3600))]
    );
    assert_eq!((flat[0].updated_at, flat[1].updated_at), (Some(now - 14 * 86_400), Some(now - 60)));
    assert_eq!(secrets::parse_secrets_at("{\"Name\":\"x\",\"CreatedAt\":\"soon\"}", now)[0].created_at, None, "words it doesn't know");
    assert!(secrets::parse_secrets("json\njson\n").is_empty(), "what --format json printed");
}

#[test]
fn a_secret_reaches_a_container_as_a_file_or_a_variable() {
    let mut args = Vec::new();
    let mounts = [
        SecretMount { name: "db".into(), ..Default::default() },
        SecretMount { name: "api-token".into(), env: true, target: Some("API_TOKEN".into()) },
        SecretMount { name: "tls".into(), target: Some("/etc/tls/key.pem".into()), ..Default::default() },
    ];
    secrets::args_secrets(EngineKind::Podman, &mounts, &mut args).unwrap();
    assert_eq!(args, strings(&["--secret", "db", "--secret", "api-token,type=env,target=API_TOKEN", "--secret", "tls,type=mount,target=/etc/tls/key.pem"]));
    let refused = |m: SecretMount| secrets::args_secrets(EngineKind::Podman, &[m], &mut Vec::new()).unwrap_err().to_string();
    assert!(refused(SecretMount { name: "api-token".into(), env: true, target: None }).contains("isn't a variable name"), "a - in the name");
    assert!(refused(SecretMount { name: "db".into(), target: Some("/x,type=env".into()), ..Default::default() }).contains("isn't a file path"));
    let on_docker = secrets::args_secrets(EngineKind::Docker, &mounts[..1], &mut Vec::new());
    assert!(matches!(on_docker, Err(EngineError::Unsupported(r)) if r.contains("Swarm")));
    let spec = RunSpec { image: "alpine".into(), secrets: mounts[..1].to_vec(), ..Default::default() };
    assert!(backend(EngineKind::Podman).args_spec(&spec, true).unwrap().windows(2).any(|w| w == ["--secret", "db"]));
}

#[test]
fn a_secrets_value_is_checked_and_scrubbed() {
    assert_eq!(secrets::args_create("db").unwrap(), strings(&["secret", "create", "db", "-"]), "the value never goes in an argument");
    assert!(secrets::check_value("").is_err());
    assert!(secrets::check_value(&"x".repeat(secrets::MAX_VALUE + 1)).is_err());
    let key = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----\n";
    assert_eq!(secrets::scrub("Error: bad key MIIEvQIBADANBgkqhkiG9w0BAQEFAASC", key), "Error: bad key ••••", "a line of a key on its own");
    assert_eq!(secrets::scrub("value hunter2 rejected", "hunter2"), "value •••• rejected");
    assert_eq!(secrets::scrub("Error: no", "  "), "Error: no", "a blank value has nothing to take out");
}

/// A stand-in for Podman that prints its stdin to stdout and stderr, then exits with `code`: a
/// secret's value put anywhere but stdin, or let through from what Podman printed, would show.
fn echoing(code: i32) -> Backend {
    #[cfg(windows)]
    let (exe, prefix) = (
        "powershell.exe",
        vec![
            "-NoProfile".to_string(),
            "-NonInteractive".into(),
            "-Command".into(),
            format!("$v = [Console]::In.ReadToEnd(); [Console]::Out.Write($v); [Console]::Error.Write('Error: ' + $v); exit {code} #"),
        ],
    );
    #[cfg(not(windows))]
    let (exe, prefix) = ("sh", vec!["-c".to_string(), format!("v=$(cat); printf %s \"$v\"; printf 'Error: %s' \"$v\" >&2; exit {code}"), "podman".into()]);
    Backend { kind: EngineKind::Podman, exe: exe.into(), prefix }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secrets_value_goes_to_stdin_and_nowhere_else() {
    let value = "correct-horse-battery-staple-7f3a";
    let before = crate::telemetry::since(0).last().map_or(0, |c| c.id);
    let failed = echoing(1).secret_create("shop-db", value).await.unwrap_err();
    let shown = format!("{failed} {}", failed.detail().unwrap_or_default());
    assert!(!shown.contains(value), "{shown}");
    assert!(shown.contains("••••"), "Podman's own words come through with the value taken out: {shown}");
    let made = echoing(0).secret_create("shop-db", value).await.unwrap();
    assert!(!made.contains(value), "{made}");
    let log = serde_json::to_string(&crate::telemetry::since(before)).unwrap();
    assert!(log.contains("secret create shop-db"), "both calls are in the call log: {log}");
    assert!(!log.contains(value), "{log}");
}

/// Podman over SSH reads the YAML to play on stdin: a streamed command gets all of it, and the
/// call log has the command without the YAML.
#[tokio::test(flavor = "multi_thread")]
async fn a_streamed_command_reads_the_yaml_on_stdin() {
    let yaml = "apiVersion: v1\nkind: Pod\nmetadata:\n  name: shop-from-stdin\n";
    let before = crate::telemetry::since(0).last().map_or(0, |c| c.id);
    let b = echoing(0);
    let mut lines = Vec::new();
    crate::streams::stream_lines_fed(&b.exe, &b.argv(Vec::new()), Some(yaml.as_bytes().to_vec()), CancellationToken::new(), |signal| {
        if let crate::streams::Signal::Line { stderr: false, text } = signal {
            lines.push(text);
        }
    })
    .await
    .unwrap();
    assert_eq!(lines.join("\n").trim_end(), yaml.trim_end(), "every line arrives");
    let log = serde_json::to_string(&crate::telemetry::since(before)).unwrap();
    assert!(!log.contains("shop-from-stdin"), "{log}");
}

#[test]
fn quadlet_scripts_take_their_values_as_arguments() {
    for script in [quadlet::STATUS, quadlet::LIST, quadlet::WRITE, quadlet::REMOVE, quadlet::SYSTEMCTL, quadlet::JOURNAL, quadlet::DRYRUN] {
        assert!(!script.contains('\''), "a machine's shell reads each script single-quoted: {script}");
    }
    let local = quadlet::script_args(&Host::Local { system: false }, quadlet::SYSTEMCTL, &["user", "start", "web.service"]).unwrap();
    assert_eq!(local, ["-c", quadlet::SYSTEMCTL, "quayside", "user", "start", "web.service"]);
    let rootful =
        quadlet::script_args(&Host::Machine { name: "podman-machine-default".into(), system: true }, quadlet::REMOVE, &["system", "web.container"]).unwrap();
    assert_eq!(rootful[..3], ["machine", "ssh", "podman-machine-default"]);
    assert_eq!(rootful[3], format!("sudo sh -c '{}' quayside 'system' 'web.container'", quadlet::REMOVE));
    let machine = Host::Machine { name: "m".into(), system: false };
    assert!(quadlet::script_args(&machine, quadlet::LIST, &["user"]).unwrap()[3].starts_with("sh -c '"), "no sudo for the machine user's units");
    for bad in ["a b", "x'y", "$(reboot)", "a;b", "a\"b", ""] {
        assert!(quadlet::script_args(&machine, quadlet::REMOVE, &["user", bad]).is_err(), "{bad}");
    }
}

#[test]
fn quadlet_status_says_why_units_cant_run() {
    let user = Host::Local { system: false };
    let ok = quadlet::parse_status(
        "systemd=1\ndir=/home/you/.config/containers/systemd\nmanager=degraded\ngenerator=/usr/lib/systemd/user-generators/podman-user-generator\n",
        &user,
    );
    assert_eq!((ok.support, ok.scope.as_str(), ok.dir.as_deref()), (Support::Available, "user", Some("/home/you/.config/containers/systemd")));
    let why = |out: &str, host: &Host| reason(quadlet::parse_status(out, host).support);
    assert!(why("systemd=0\n", &user).starts_with("systemd isn't running on this computer"));
    assert!(why("systemd=1\nmanager=\n", &user).contains("user manager isn't running"));
    assert!(why("systemd=1\nmanager=offline\ngenerator=/x\n", &user).contains("loginctl enable-linger"));
    let machine = Host::Machine { name: "podman-machine-default".into(), system: true };
    assert!(why("systemd=1\nmanager=running\n", &machine).contains("generator isn't set up for systemd in the Podman machine podman-machine-default"));
    assert!(why("systemd=1\nmanager=stopping\ngenerator=/x\n", &machine).contains("isn't ready"));
}

#[test]
fn quadlet_units_list_with_their_services() {
    let list = quadlet::parse_list(&read("podman/quadlet-list.txt"));
    assert_eq!(list.dir, "/home/you/.config/containers/systemd");
    let rows: Vec<_> = list.units.iter().map(|u| (u.file.as_str(), u.kind.as_str(), u.service.as_str(), u.state.active.as_str())).collect();
    assert_eq!(
        rows,
        [
            ("cache.container", "container", "cache.service", "active"),
            ("db.volume", "volume", "db-volume.service", "inactive"),
            ("web.container", "container", "web.service", "inactive")
        ]
    );
    let cache = &list.units[0];
    assert!(cache.by_quayside && cache.at_login);
    assert_eq!((cache.container.as_deref(), cache.ports.as_slice()), (Some("cache"), &["127.0.0.1:6379:6379/tcp".to_string()][..]));
    assert_eq!(cache.state.since.as_deref(), Some("Sun 2026-12-27 09:52:10 CST"));
    assert!(cache.text.ends_with("WantedBy=default.target"), "{:?}", cache.text);
    let web = &list.units[2];
    assert_eq!((web.container.as_deref(), web.state.load.as_str(), web.at_login, web.by_quayside), (Some("systemd-web"), "not-found", false, false));
    assert_eq!(web.description.as_deref(), Some("The shop's web front end"));
    assert_eq!(list.units[1].state.since, None, "n/a is no time");
    assert_eq!(quadlet::parse_list("dir=/etc/containers/systemd\n"), QuadletList { dir: "/etc/containers/systemd".into(), units: vec![] });
}

#[test]
fn quadlet_names_services_as_systemd_does() {
    let pairs = [
        ("web.container", "web.service"),
        ("shop.pod", "shop-pod.service"),
        ("db.volume", "db-volume.service"),
        ("app.kube", "app.service"),
        ("edge.network", "edge-network.service"),
    ];
    for (file, service) in pairs {
        assert_eq!(quadlet::service_of(file).as_deref(), Some(service));
    }
    assert_eq!(quadlet::service_of("web.service"), None);
    assert!(quadlet::unit_file("web.container").is_ok());
    for bad in ["../web.container", "web.service", ".web.container", "we b.container", "web"] {
        assert!(quadlet::unit_file(bad).is_err(), "{bad}");
    }
    assert_eq!(quadlet::kept_name("web", &HashSet::from(["web-before-quadlet".to_string()])), "web-before-quadlet-2");
}

/// A Podman container as `podman inspect` describes it, with a value systemd would otherwise expand.
fn cache_inspect() -> (Value, Value) {
    let c = json!({
        "Id": "c0ffee1234567890c0ffee1234567890c0ffee1234567890c0ffee1234567890",
        "Name": "cache",
        "ImageName": "docker.io/library/redis:8-alpine",
        "Image": "7f1b9e0c2d3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c",
        "OCIRuntime": "crun",
        "State": { "Running": true },
        "Pod": "",
        "Config": {
            "Hostname": "c0ffee123456",
            "Env": ["PATH=/usr/bin", "container=podman", "HOSTNAME=c0ffee123456", "GREETING=hello \"world\" $HOME 100%"],
            "Cmd": ["redis-server", "--save", "60 1"],
            "Entrypoint": ["docker-entrypoint.sh"],
            "Image": "docker.io/library/redis:8-alpine",
            "Labels": { "team": "data" },
            "StopTimeout": 10,
            "Secrets": [{ "Name": "cache-password", "ID": "4e1f", "UID": 0, "GID": 0, "Mode": 292 }]
        },
        "HostConfig": {
            "NetworkMode": "bridge",
            "PortBindings": { "6379/tcp": [{ "HostIp": "127.0.0.1", "HostPort": "6379" }] },
            "RestartPolicy": { "Name": "always", "MaximumRetryCount": 0 },
            "Memory": 268435456,
            "NanoCpus": 500000000
        },
        "Mounts": [{ "Type": "volume", "Name": "cache-data", "Destination": "/data", "RW": true }],
        "NetworkSettings": { "Networks": { "podman": { "Aliases": [] } } }
    });
    let image = json!({
        "Id": "7f1b9e0c2d3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c",
        "Config": { "Env": ["PATH=/usr/bin"], "Cmd": ["redis-server"], "Entrypoint": ["docker-entrypoint.sh"] }
    });
    (c, image)
}

#[test]
fn a_container_becomes_a_quadlet_unit() {
    let (c, image) = cache_inspect();
    let read = source(&c, Some(&image), EngineKind::Podman).unwrap();
    assert_eq!(read.spec.secrets, [SecretMount { name: "cache-password".into(), ..Default::default() }], "inspect's secrets come along");
    let (text, left_out) = quadlet::container_unit(&read, EngineKind::Podman, false, true, "2026-12-28");
    let expected = r#"# Written by Quayside from the container cache on 2026-12-28.
[Unit]
Description=cache

[Container]
ContainerName=cache
Image=docker.io/library/redis:8-alpine
PublishPort=127.0.0.1:6379:6379/tcp
Volume=cache-data:/data
Environment="GREETING=hello \"world\" $$HOME 100%%"
Label=team=data
Exec=redis-server --save "60 1"
Secret=cache-password
PodmanArgs=--cpus=0.5 --memory=256m

[Service]
Restart=always
TimeoutStartSec=900

[Install]
WantedBy=default.target
"#;
    assert_eq!(text, expected);
    assert!(left_out.is_empty(), "{left_out:?}");
    let (system, _) = quadlet::container_unit(&read, EngineKind::Podman, true, true, "2026-12-28");
    assert!(system.ends_with("WantedBy=multi-user.target\n"));
    let (by_hand, _) = quadlet::container_unit(&read, EngineKind::Podman, false, false, "2026-12-28");
    assert!(!by_hand.contains("[Install]"), "a unit that doesn't start at login has no WantedBy");
    assert_eq!(quadlet::word("plain"), "plain");
    assert_eq!(quadlet::word("a\tb\\c\n"), "\"a\\tb\\\\c\\n\"");
}

#[test]
fn a_pods_container_isnt_written_as_a_unit_of_its_own() {
    let (c, image) = cache_inspect();
    let read = source(&c, Some(&image), EngineKind::Podman).unwrap();
    let host = Host::Local { system: false };
    let in_pod = quadlet::preview(&read, "c0ffee", Some("shop"), EngineKind::Podman, &host, "/d".into(), &QuadletList::default(), true, "2026-12-28");
    assert!(in_pod.problems[0].contains("is in the pod shop"), "{:?}", in_pod.problems);
    let list = QuadletList { dir: "/d".into(), units: vec![QuadletUnit { file: "cache.container".into(), ..Default::default() }] };
    let shown = quadlet::preview(&read, "c0ffee", None, EngineKind::Podman, &host, "/d".into(), &list, true, "2026-12-28");
    assert!(shown.problems.is_empty() && shown.exists && shown.running);
    assert_eq!((shown.file.as_str(), shown.service.as_str(), shown.container.as_str()), ("cache.container", "cache.service", "cache"));
}

#[test]
fn checkpoint_arguments_and_archives() {
    let dir = std::env::temp_dir();
    let archive = dir.join("web.tar.gz");
    let args = checkpoint::args_checkpoint("web", &CheckpointRequest { leave_running: true, export: Some(archive.display().to_string()) }).unwrap();
    assert_eq!(args, vec!["container".to_string(), "checkpoint".into(), "--leave-running".into(), format!("--export={}", archive.display()), "web".into()]);
    assert!(checkpoint::args_checkpoint("web", &CheckpointRequest { export: Some("web.tar.gz".into()), ..Default::default() }).is_err(), "a relative path");
    assert!(checkpoint::args_checkpoint("web", &CheckpointRequest { export: Some(dir.join("web.zip").display().to_string()), ..Default::default() }).is_err());
    assert_eq!(checkpoint::args_restore("web", &RestoreRequest::default()).unwrap(), strings(&["container", "restore", "web"]));
    let missing = RestoreRequest { import: Some(dir.join("no-such-checkpoint.tar.gz").display().to_string()), name: None };
    assert!(checkpoint::args_restore("web", &missing).is_err(), "an import needs its archive");
}

#[tokio::test]
async fn checkpoint_is_refused_with_its_reason_off_podman() {
    let refused =
        backend(EngineKind::Docker).checkpoint_as("web", &CheckpointRequest::default(), CancellationToken::new(), &mut |_| {}, Actor::You).await.unwrap_err();
    assert!(matches!(&refused, EngineError::Unsupported(r) if r.contains("rootful Podman on Linux")), "{refused:?}");
}
