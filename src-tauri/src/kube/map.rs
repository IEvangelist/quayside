//! Kubernetes objects onto the app model (docs/app-model.md#kubernetes). Pure functions over what
//! one `kubectl get … -o json` and one `kubectl get events -o json` returned, so tests pin the
//! mapping with real `kubectl` output.
//!
//! - **Apps**: workloads group by `app.kubernetes.io/part-of`, then `app.kubernetes.io/instance`,
//!   then Helm's `meta.helm.sh/release-name` annotation (on the workload or its pod template); the
//!   rest of a namespace's workloads form one app named after the namespace. Services and claims join
//!   the app of the workloads they select or mount and never make an app of their own.
//! - **Roles**: `spec.containers` hold the main container (the one `kubectl.kubernetes.io/default-container`
//!   names, else the first) and sidecars (the others); `initContainers` are init steps, or sidecars
//!   when `restartPolicy: Always`. A Job runs to completion, so all of its containers are init steps.
//! - **Status**: a container's state is its worst across the workload's pods, and the app is up when
//!   every main and sidecar is ready and every init step completed, as for Compose. Waiting reasons
//!   (`CrashLoopBackOff`, `ImagePullBackOff`, `OOMKilled`…) and Warning events explain the rest.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    Forward, ForwardState, KubeClaim, KubeEvent, KubeInfo, KubeService, KubeServicePort, PodSummary,
    objects::{Claim, ContainerSpec, ControllerStatus, Event, Kind, Meta, Objects, Pod, PodSpec, Service},
};
use crate::{
    appmodel::{AppContainer, AppModel, AppMount, AppStatus, AppVolume, Edge, EdgeKind, Endpoint, Phase, ProviderKind, Role, WatchSpec, Workload},
    engine::{
        compose::MountKind,
        model::{ContainerState, Health, PortBinding},
    },
};

pub const PART_OF: &str = "app.kubernetes.io/part-of";
pub const INSTANCE: &str = "app.kubernetes.io/instance";
pub const HELM_RELEASE: &str = "meta.helm.sh/release-name";
pub const DEFAULT_CONTAINER: &str = "kubectl.kubernetes.io/default-container";
/// What grouped a namespace's remaining workloads.
pub const BY_NAMESPACE: &str = "namespace";

/// Namespaces the cluster runs itself in, left out when listing every namespace.
pub const SYSTEM_NAMESPACES: &[&str] = &["kube-system", "kube-public", "kube-node-lease", "local-path-storage"];

/// Waiting reasons that won't clear by themselves.
const STUCK: &[&str] =
    &["ImagePullBackOff", "ErrImagePull", "ErrImageNeverPull", "InvalidImageName", "CreateContainerConfigError", "CreateContainerError", "RunContainerError"];

const COMPLETED: &str = "service_completed_successfully";

/// A Service and the app's workloads it selects, by index.
type Selecting<'a> = (&'a Service, Vec<usize>);

/// One workload while it's being mapped.
struct Wl<'a> {
    kind: Kind,
    meta: &'a Meta,
    template: &'a Meta,
    spec: &'a PodSpec,
    desired: u32,
    ready: Option<u32>,
    claim_templates: Vec<&'a str>,
    job: Option<&'a ControllerStatus>,
    pods: Vec<&'a Pod>,
    group: String,
    grouped_by: &'static str,
    /// Unique within its app.
    name: String,
}

/// What a container's status says, in one pod.
#[derive(Clone)]
struct Seen {
    state: ContainerState,
    health: Option<Health>,
    exit: Option<i64>,
    reason: Option<String>,
    message: Option<String>,
    pod: Option<String>,
    /// Which pod's status stands for the workload: the one that explains the most.
    severity: u8,
}

impl Seen {
    fn new(state: ContainerState, severity: u8) -> Seen {
        Seen { state, health: None, exit: None, reason: None, message: None, pod: None, severity }
    }

    fn because(mut self, reason: Option<&str>, message: Option<&str>) -> Seen {
        self.reason = reason.map(str::to_string);
        self.message = message.map(str::to_string).filter(|m| !m.is_empty());
        self
    }
}

fn group_of(meta: &Meta, template: Option<&Meta>) -> Option<(String, &'static str)> {
    for key in [PART_OF, INSTANCE] {
        let value = meta.labels.get(key).or_else(|| template.and_then(|t| t.labels.get(key)));
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            return Some((v.clone(), key));
        }
    }
    let release = meta.annotations.get(HELM_RELEASE).or_else(|| template.and_then(|t| t.annotations.get(HELM_RELEASE)));
    release.filter(|v| !v.is_empty()).map(|v| (v.clone(), HELM_RELEASE))
}

/// The main container: the one `kubectl.kubernetes.io/default-container` names, else the first.
fn main_container(wl: &Wl) -> Option<String> {
    let named = wl.template.annotations.get(DEFAULT_CONTAINER).or_else(|| wl.meta.annotations.get(DEFAULT_CONTAINER));
    named.filter(|n| wl.spec.containers.iter().any(|c| &&c.name == n)).cloned().or_else(|| wl.spec.containers.first().map(|c| c.name.clone()))
}

fn seen_in(pod: &Pod, spec: &ContainerSpec, init: bool, long_running: bool, unhealthy: bool) -> Seen {
    let at = |s: Seen| Seen { pod: Some(pod.metadata.name.clone()), ..s };
    let Some(status) = pod.status_of(&spec.name, init) else {
        return at(match pod.status.phase.as_deref() {
            Some("Succeeded") => Seen { exit: Some(0), ..Seen::new(ContainerState::Exited, 0).because(Some("Completed"), None) },
            Some("Failed") => Seen::new(ContainerState::Exited, 4).because(pod.status.reason.as_deref().or(Some("Failed")), pod.status.message.as_deref()),
            _ => match pod.unschedulable() {
                Some(c) => Seen::new(ContainerState::Created, 4).because(c.reason.as_deref().or(Some("Unschedulable")), c.message.as_deref()),
                None => Seen::new(ContainerState::Created, 1).because(Some("Pending"), None),
            },
        });
    };
    if status.state.running.is_some() {
        if !long_running || status.ready {
            let health = (long_running && spec.readiness_probe.is_some()).then_some(Health::Healthy);
            return at(Seen { health, ..Seen::new(ContainerState::Running, u8::from(!long_running)) });
        }
        let (health, severity) = if unhealthy { (Health::Unhealthy, 3) } else { (Health::Starting, 2) };
        return at(Seen { health: Some(health), ..Seen::new(ContainerState::Running, severity) });
    }
    if let Some(w) = &status.state.waiting {
        let last = status.last_state.terminated.as_ref();
        let exit = last.map(|t| t.exit_code);
        return at(match w.reason.as_deref() {
            Some("CrashLoopBackOff") => {
                let oom = last.and_then(|t| t.reason.as_deref()) == Some("OOMKilled");
                Seen {
                    exit,
                    ..Seen::new(ContainerState::Restarting, 5).because(Some(if oom { "OOMKilled" } else { "CrashLoopBackOff" }), w.message.as_deref())
                }
            }
            Some(r) if STUCK.contains(&r) => Seen::new(ContainerState::Created, 5).because(Some(r), w.message.as_deref()),
            reason => Seen::new(ContainerState::Created, 1).because(reason.or(Some("Waiting")), w.message.as_deref()),
        });
    }
    if let Some(t) = &status.state.terminated {
        let severity = match (t.exit_code, long_running) {
            (0, false) => 0,
            (0, true) => 3,
            _ => 4,
        };
        return at(Seen { exit: Some(t.exit_code), ..Seen::new(ContainerState::Exited, severity).because(t.reason.as_deref(), t.message.as_deref()) });
    }
    at(Seen::new(ContainerState::Created, 1))
}

/// Whether a Job finished, and how.
fn job_outcome(wl: &Wl) -> Option<Seen> {
    let status = wl.job?;
    let done = |kind: &str| status.conditions.iter().find(|c| c.kind == kind && c.status == "True");
    if let Some(c) = done("Complete").or(done("SuccessCriteriaMet")) {
        return Some(Seen { exit: Some(0), ..Seen::new(ContainerState::Exited, 0).because(Some("Completed"), c.message.as_deref()) });
    }
    if let Some(c) = done("Failed") {
        return Some(Seen::new(ContainerState::Exited, 4).because(c.reason.as_deref().or(Some("Failed")), c.message.as_deref()));
    }
    (wl.pods.is_empty() && status.succeeded.unwrap_or(0) >= wl.desired.max(1))
        .then(|| Seen { exit: Some(0), ..Seen::new(ContainerState::Exited, 0).because(Some("Completed"), None) })
}

/// A container across every pod of its workload: the pod that explains the most stands for all.
/// With no pod to stand for it (a finished Job, a workload scaled to 0), the workload does.
fn seen_across(wl: &Wl, spec: &ContainerSpec, init: bool, long_running: bool, unhealthy: &HashSet<&str>) -> Option<Seen> {
    let itself = || Some(format!("{}/{}", wl.kind.resource(), wl.meta.name));
    if let Some(outcome) = job_outcome(wl) {
        return Some(Seen { pod: wl.pods.first().map(|p| p.metadata.name.clone()).or_else(itself), ..outcome });
    }
    let mut worst: Option<Seen> = None;
    for pod in &wl.pods {
        let s = seen_in(pod, spec, init, long_running, unhealthy.contains(pod.metadata.name.as_str()));
        if worst.as_ref().is_none_or(|w| s.severity > w.severity) {
            worst = Some(s);
        }
    }
    worst.or_else(|| {
        (wl.desired == 0 && wl.kind != Kind::Job).then(|| Seen { pod: itself(), ..Seen::new(ContainerState::Exited, 0).because(Some("Scaled to 0"), None) })
    })
}

fn protocol(p: Option<&str>) -> String {
    p.unwrap_or("TCP").to_ascii_lowercase()
}

/// Where each of a container's volume mounts comes from: claims, `emptyDir`, `hostPath`. Config
/// maps, secrets and projected volumes aren't data, so they're left out.
fn mounts(wl: &Wl, spec: &ContainerSpec, claims: &[&Claim]) -> Vec<AppMount> {
    spec.volume_mounts
        .iter()
        .filter_map(|m| {
            let mount = |kind, source: Option<String>| AppMount {
                kind,
                volume: (kind == MountKind::Volume).then(|| source.clone()).flatten(),
                source,
                target: m.mount_path.clone(),
                read_only: m.read_only,
            };
            match wl.spec.volumes.iter().find(|v| v.name == m.name) {
                Some(v) if v.persistent_volume_claim.is_some() => {
                    Some(mount(MountKind::Volume, v.persistent_volume_claim.as_ref().map(|c| c.claim_name.clone())))
                }
                Some(v) if v.empty_dir.as_ref().is_some_and(|e| e.medium.as_deref() == Some("Memory")) => Some(mount(MountKind::Tmpfs, None)),
                Some(v) if v.empty_dir.is_some() => Some(mount(MountKind::Volume, None)),
                Some(v) if v.host_path.is_some() => Some(mount(MountKind::Bind, v.host_path.as_ref().map(|h| h.path.clone()))),
                Some(_) => None,
                // A StatefulSet's claim template: each pod gets `<template>-<statefulset>-<ordinal>`.
                None if wl.claim_templates.contains(&m.name.as_str()) => {
                    let prefix = format!("{}-{}-", m.name, wl.meta.name);
                    let first = claims.iter().map(|c| c.metadata.name.as_str()).filter(|n| n.starts_with(&prefix)).min().map(str::to_string);
                    Some(mount(MountKind::Volume, Some(first.unwrap_or_else(|| format!("{prefix}0")))))
                }
                None => None,
            }
        })
        .collect()
}

/// The claims a workload's pods mount, by name.
fn claims_of<'c>(wl: &Wl, claims: &[&'c Claim]) -> Vec<&'c Claim> {
    let mut named: HashSet<&str> = wl.spec.volumes.iter().filter_map(|v| v.persistent_volume_claim.as_ref().map(|c| c.claim_name.as_str())).collect();
    for pod in &wl.pods {
        named.extend(pod.spec.volumes.iter().filter_map(|v| v.persistent_volume_claim.as_ref().map(|c| c.claim_name.as_str())));
    }
    let templated = |name: &str| {
        wl.claim_templates.iter().any(|t| {
            name.strip_prefix(&format!("{t}-{}-", wl.meta.name)).is_some_and(|ordinal| !ordinal.is_empty() && ordinal.bytes().all(|b| b.is_ascii_digit()))
        })
    };
    claims
        .iter()
        .copied()
        .filter(|c| c.metadata.namespace == wl.meta.namespace && (named.contains(c.metadata.name.as_str()) || templated(&c.metadata.name)))
        .collect()
}

fn selects(service: &Service, wl: &Wl) -> bool {
    let labels = &wl.template.labels;
    service.metadata.namespace == wl.meta.namespace && !service.spec.selector.is_empty() && service.spec.selector.iter().all(|(k, v)| labels.get(k) == Some(v))
}

/// A Service port's target as a container port number: a number, a named container port, or the port itself.
fn target_port(port: &super::objects::ServicePort, spec: &PodSpec) -> u16 {
    match &port.target_port {
        Some(serde_json::Value::Number(n)) => n.as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(port.port),
        Some(serde_json::Value::String(name)) => spec
            .containers
            .iter()
            .chain(&spec.init_containers)
            .flat_map(|c| &c.ports)
            .find(|p| p.name.as_deref() == Some(name))
            .map(|p| p.container_port)
            .unwrap_or(port.port),
        _ => port.port,
    }
}

fn pod_summary(pod: &Pod) -> PodSummary {
    let sidecars: HashSet<&str> = pod.spec.init_containers.iter().filter(|c| c.restart_policy.as_deref() == Some("Always")).map(|c| c.name.as_str()).collect();
    let long: Vec<_> =
        pod.status.container_statuses.iter().chain(pod.status.init_container_statuses.iter().filter(|s| sidecars.contains(s.name.as_str()))).collect();
    let waiting = pod
        .status
        .init_container_statuses
        .iter()
        .chain(&pod.status.container_statuses)
        .find_map(|s| s.state.waiting.as_ref().and_then(|w| w.reason.clone()).filter(|r| r != "PodInitializing"));
    PodSummary {
        name: pod.metadata.name.clone(),
        phase: pod.status.phase.clone().unwrap_or_else(|| "Pending".into()),
        ready: long.iter().filter(|s| s.ready).count() as u32,
        containers: (pod.spec.containers.len() + sidecars.len()) as u32,
        restarts: pod.status.container_statuses.iter().chain(&pod.status.init_container_statuses).map(|s| s.restart_count).sum(),
        node: pod.spec.node_name.clone(),
        reason: waiting.or_else(|| pod.unschedulable().and_then(|c| c.reason.clone())).or_else(|| pod.status.reason.clone()),
    }
}

pub(crate) fn event_view(e: &Event) -> KubeEvent {
    KubeEvent {
        object_kind: e.involved_object.kind.clone(),
        object_name: e.involved_object.name.clone(),
        reason: e.reason.clone().unwrap_or_default(),
        message: e.message.clone().unwrap_or_default().trim().to_string(),
        count: e.times(),
        last_seen: e.last_seen().map(str::to_string),
        warning: e.kind.as_deref() != Some("Normal"),
    }
}

fn shorten(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

/// Every app in what `kubectl` returned. `forwards` are this context's port-forwards.
pub fn apps(objects: &Objects, events: &[Event], context: &str, forwards: &[Forward], hide_system: bool) -> Vec<AppModel> {
    let shown = |ns: &str| !(hide_system && SYSTEM_NAMESPACES.contains(&ns));

    // ReplicaSets belong to Deployments; their pods belong to the Deployment.
    let mut rs_owner: HashMap<(&str, &str), &str> = HashMap::new();
    for rs in &objects.replica_sets {
        if let Some(o) = rs.metadata.controller().filter(|o| o.kind == "Deployment") {
            rs_owner.insert((rs.metadata.namespace.as_str(), rs.metadata.name.as_str()), o.name.as_str());
        }
    }

    let mut wls: Vec<Wl> = Vec::new();
    for (kind, c) in objects.controllers.iter().filter(|(_, c)| shown(&c.metadata.namespace)) {
        // Jobs a CronJob made come and go; the CronJob isn't an app's workload here.
        if *kind == Kind::Job && c.metadata.controller().is_some_and(|o| o.kind == "CronJob") {
            continue;
        }
        let desired = match kind {
            Kind::DaemonSet => c.status.desired_number_scheduled.unwrap_or(0),
            Kind::Job => c.spec.completions.unwrap_or(1),
            _ => c.spec.replicas.unwrap_or(1),
        };
        let ready = match kind {
            Kind::DaemonSet => c.status.number_ready,
            Kind::Job => c.status.succeeded,
            _ => Some(c.status.ready_replicas.unwrap_or(0)),
        };
        let (group, grouped_by) = group_of(&c.metadata, Some(&c.spec.template.metadata)).unwrap_or_else(|| (c.metadata.namespace.clone(), BY_NAMESPACE));
        wls.push(Wl {
            kind: *kind,
            meta: &c.metadata,
            template: &c.spec.template.metadata,
            spec: &c.spec.template.spec,
            desired,
            ready,
            claim_templates: c.spec.volume_claim_templates.iter().map(|t| t.metadata.name.as_str()).collect(),
            job: (*kind == Kind::Job).then_some(&c.status),
            pods: Vec::new(),
            group,
            grouped_by,
            name: c.metadata.name.clone(),
        });
    }
    for pod in objects.pods.iter().filter(|p| shown(&p.metadata.namespace)) {
        let ns = pod.metadata.namespace.as_str();
        let owner = pod.metadata.controller();
        let target = owner.and_then(|o| match o.kind.as_str() {
            "ReplicaSet" => rs_owner.get(&(ns, o.name.as_str())).map(|d| (Kind::Deployment, *d)),
            k => Kind::parse(k).filter(|k| *k != Kind::Pod).map(|k| (k, o.name.as_str())),
        });
        let found = target.and_then(|(kind, name)| wls.iter_mut().find(|w| w.kind == kind && w.meta.namespace == ns && w.meta.name == name));
        match found {
            Some(w) => w.pods.push(pod),
            // A Job a CronJob made, whose Job was skipped above.
            None if owner.is_some_and(|o| o.kind == "Job") => {}
            None => {
                let (group, grouped_by) = group_of(&pod.metadata, None).unwrap_or_else(|| (ns.to_string(), BY_NAMESPACE));
                let running = pod.status.phase.as_deref() != Some("Succeeded") && pod.status.phase.as_deref() != Some("Failed");
                wls.push(Wl {
                    kind: Kind::Pod,
                    meta: &pod.metadata,
                    template: &pod.metadata,
                    spec: &pod.spec,
                    desired: 1,
                    ready: Some(u32::from(running && pod.status.container_statuses.iter().all(|s| s.ready) && !pod.status.container_statuses.is_empty())),
                    claim_templates: Vec::new(),
                    job: None,
                    pods: vec![pod],
                    group,
                    grouped_by,
                    name: pod.metadata.name.clone(),
                });
            }
        }
    }

    // Two kinds with one name in an app tell themselves apart by kind.
    let mut seen_names: HashMap<(String, String, String), usize> = HashMap::new();
    for w in &wls {
        *seen_names.entry((w.meta.namespace.clone(), w.group.clone(), w.meta.name.clone())).or_default() += 1;
    }
    for w in &mut wls {
        if seen_names[&(w.meta.namespace.clone(), w.group.clone(), w.meta.name.clone())] > 1 {
            w.name = format!("{} ({})", w.meta.name, w.kind.resource());
        }
    }

    let mut groups: BTreeMap<(String, String), Vec<Wl>> = BTreeMap::new();
    for w in wls {
        groups.entry((w.meta.namespace.clone(), w.group.clone())).or_default().push(w);
    }
    for list in groups.values_mut() {
        list.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let unhealthy: HashSet<&str> = events
        .iter()
        .filter(|e| e.involved_object.kind == "Pod" && e.reason.as_deref() == Some("Unhealthy"))
        .map(|e| e.involved_object.name.as_str())
        .collect();
    let mut services_by_app: HashMap<(String, String), Vec<Selecting>> = HashMap::new();
    for s in objects.services.iter().filter(|s| shown(&s.metadata.namespace)) {
        let ns = s.metadata.namespace.clone();
        let hit = groups.iter().find_map(|(key, list)| {
            let matched: Vec<usize> = list.iter().enumerate().filter(|(_, w)| selects(s, w)).map(|(i, _)| i).collect();
            (!matched.is_empty()).then(|| (key.clone(), matched))
        });
        let placed = hit.or_else(|| group_of(&s.metadata, None).map(|(g, _)| (ns.clone(), g)).filter(|k| groups.contains_key(k)).map(|k| (k, Vec::new())));
        if let Some((key, matched)) = placed {
            services_by_app.entry(key).or_default().push((s, matched));
        }
    }

    let claims: Vec<&Claim> = objects.claims.iter().filter(|c| shown(&c.metadata.namespace)).collect();
    groups
        .into_iter()
        .map(|((ns, group), list)| {
            let services = services_by_app.remove(&(ns.clone(), group.clone())).unwrap_or_default();
            let app_forwards: Vec<&Forward> = forwards.iter().filter(|f| f.namespace == ns).collect();
            build(&ns, &group, &list, &services, &claims, events, context, &app_forwards, &unhealthy)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build(
    ns: &str,
    group: &str,
    wls: &[Wl],
    services: &[Selecting],
    all_claims: &[&Claim],
    events: &[Event],
    context: &str,
    forwards: &[&Forward],
    unhealthy: &HashSet<&str>,
) -> AppModel {
    let mut workloads = Vec::new();
    let mut edges = Vec::new();
    let mut endpoints = Vec::new();
    let mut seen_by: HashMap<String, Seen> = HashMap::new();
    let mut app_claims: Vec<&Claim> = Vec::new();

    for (index, wl) in wls.iter().enumerate() {
        let main = main_container(wl);
        let display = |c: &str| if Some(c) == main.as_deref() { wl.name.clone() } else { format!("{}/{c}", wl.name) };
        let job = wl.kind == Kind::Job;
        let wl_claims = claims_of(wl, all_claims);
        for c in &wl_claims {
            if !app_claims.iter().any(|x| x.metadata.name == c.metadata.name) {
                app_claims.push(c);
            }
        }

        // Port-forwards to this workload: through a Service that selects it, or straight to one of its pods.
        let mut forwarded: Vec<(u16, &Forward)> = Vec::new();
        for f in forwards.iter().filter(|f| f.state == ForwardState::Running) {
            if let Some(pod) = f.target.strip_prefix("pod/") {
                if wl.pods.iter().any(|p| p.metadata.name == pod) {
                    forwarded.push((f.remote_port, f));
                }
            } else if let Some(svc) = f.target.strip_prefix("service/")
                && let Some((s, _)) = services.iter().find(|(s, matched)| s.metadata.name == svc && matched.contains(&index))
                && let Some(p) = s.spec.ports.iter().find(|p| p.port == f.remote_port)
            {
                forwarded.push((target_port(p, wl.spec), f));
            }
        }

        let mut containers = Vec::new();
        let classic_inits: Vec<&ContainerSpec> = wl.spec.init_containers.iter().filter(|c| c.restart_policy.as_deref() != Some("Always")).collect();
        let specs = wl.spec.init_containers.iter().map(|c| (c, true)).chain(wl.spec.containers.iter().map(|c| (c, false)));
        for (spec, init) in specs {
            let native_sidecar = init && spec.restart_policy.as_deref() == Some("Always");
            let is_main = !init && Some(spec.name.as_str()) == main.as_deref();
            let (role, sidecar_of) = if job || (init && !native_sidecar) {
                (Role::Init, None)
            } else if is_main {
                (Role::Main, None)
            } else {
                (Role::Sidecar, main.as_ref().map(|m| display(m)))
            };
            let long_running = role != Role::Init;
            let seen = seen_across(wl, spec, init, long_running, unhealthy);
            let restarts: u32 = wl.pods.iter().filter_map(|p| p.status_of(&spec.name, init)).map(|s| s.restart_count).sum();
            let mut ports: Vec<PortBinding> = spec
                .ports
                .iter()
                .map(|p| PortBinding { host_ip: None, host_port: None, container_port: p.container_port, protocol: protocol(p.protocol.as_deref()) })
                .collect();
            for (port, f) in &forwarded {
                let Some(local) = f.local_port else { continue };
                if let Some(b) = ports.iter_mut().find(|b| b.container_port == *port && b.host_port.is_none()) {
                    b.host_ip = Some("127.0.0.1".into());
                    b.host_port = Some(local);
                } else if is_main && !wl.spec.containers.iter().chain(&wl.spec.init_containers).any(|c| c.ports.iter().any(|p| p.container_port == *port)) {
                    ports.push(PortBinding { host_ip: Some("127.0.0.1".into()), host_port: Some(local), container_port: *port, protocol: "tcp".into() });
                }
            }
            let name = display(&spec.name);
            let container = AppContainer {
                name: name.clone(),
                role,
                sidecar_of: sidecar_of.clone(),
                container_id: seen.as_ref().and_then(|s| s.pod.clone()),
                container_name: Some(spec.name.clone()),
                image: spec.image.clone(),
                build: false,
                state: seen.as_ref().map(|s| s.state),
                health: seen.as_ref().and_then(|s| s.health),
                healthcheck: spec.probed(),
                exit_code: seen.as_ref().and_then(|s| s.exit),
                ports,
                networks: Vec::new(),
                mounts: mounts(wl, spec, all_claims),
                reason: seen.as_ref().and_then(|s| s.reason.clone()),
                restarts: (!wl.pods.is_empty()).then_some(restarts),
            };
            if let Some(s) = seen {
                seen_by.insert(name.clone(), s);
            }
            if let Some(main) = sidecar_of {
                edges.push(Edge { from: main, to: name, kind: EdgeKind::SharesNetwork, condition: None });
            }
            containers.push(container);
        }
        // Classic init containers run one after another, then the rest start.
        let main_display = main.as_deref().map(display);
        for (i, init) in classic_inits.iter().enumerate() {
            let next = classic_inits.get(i + 1).map(|n| display(&n.name)).or_else(|| main_display.clone());
            if let Some(next) = next {
                edges.push(Edge { from: display(&init.name), to: next, kind: EdgeKind::DependsOn, condition: Some(COMPLETED.into()) });
            }
        }
        if let Some(main) = &main_display {
            for c in &wl_claims {
                edges.push(Edge { from: main.clone(), to: c.metadata.name.clone(), kind: EdgeKind::Volume, condition: None });
            }
            for (port, f) in &forwarded {
                if let Some(local) = f.local_port {
                    endpoints.push(Endpoint {
                        workload: wl.name.clone(),
                        host_ip: Some("127.0.0.1".into()),
                        host_port: local,
                        container_port: *port,
                        protocol: "tcp".into(),
                    });
                }
            }
        }
        workloads.push(Workload {
            name: wl.name.clone(),
            replicas: wl.desired,
            containers,
            kind: Some(wl.kind.name().to_string()),
            ready: wl.ready,
            pods: wl.pods.iter().map(|p| pod_summary(p)).collect(),
        });
    }

    let mut kube_services = Vec::new();
    for (s, matched) in services {
        let names: Vec<String> = matched.iter().map(|i| wls[*i].name.clone()).collect();
        let external: Vec<String> = s.status.load_balancer.ingress.iter().filter_map(|i| i.ip.clone().or_else(|| i.hostname.clone())).collect();
        let spec_for = matched.first().map(|i| wls[*i].spec);
        let ports: Vec<KubeServicePort> = s
            .spec
            .ports
            .iter()
            .map(|p| KubeServicePort {
                name: p.name.clone(),
                port: p.port,
                target_port: spec_for.map(|spec| target_port(p, spec)),
                node_port: p.node_port,
                protocol: protocol(p.protocol.as_deref()),
            })
            .collect();
        if let (Some(first), Some(host)) = (names.first(), external.first()) {
            for p in &ports {
                endpoints.push(Endpoint {
                    workload: first.clone(),
                    host_ip: Some(host.clone()),
                    host_port: p.port,
                    container_port: p.target_port.unwrap_or(p.port),
                    protocol: p.protocol.clone(),
                });
            }
        }
        kube_services.push(KubeService {
            name: s.metadata.name.clone(),
            kind: s.spec.kind.clone().unwrap_or_else(|| "ClusterIP".into()),
            cluster_ip: s.spec.cluster_ip.clone().filter(|ip| ip != "None"),
            ports,
            workloads: names,
            external,
        });
    }
    kube_services.sort_by(|a, b| a.name.cmp(&b.name));
    app_claims.sort_by(|a, b| a.metadata.name.cmp(&b.metadata.name));

    // Events about anything in the app, newest first.
    let mut objects: HashSet<(&str, &str)> = HashSet::new();
    for wl in wls {
        objects.insert((wl.kind.name(), wl.meta.name.as_str()));
        for p in &wl.pods {
            objects.insert(("Pod", p.metadata.name.as_str()));
            if let Some(o) = p.metadata.controller().filter(|o| o.kind == "ReplicaSet") {
                objects.insert(("ReplicaSet", o.name.as_str()));
            }
        }
    }
    for (s, _) in services {
        objects.insert(("Service", s.metadata.name.as_str()));
    }
    for c in &app_claims {
        objects.insert(("PersistentVolumeClaim", c.metadata.name.as_str()));
    }
    let mut app_events: Vec<&Event> = events
        .iter()
        .filter(|e| e.involved_object.namespace == ns && objects.contains(&(e.involved_object.kind.as_str(), e.involved_object.name.as_str())))
        .collect();
    app_events.sort_by(|a, b| b.last_seen().cmp(&a.last_seen()));
    let mut kept: Vec<KubeEvent> = Vec::new();
    for e in app_events {
        let view = event_view(e);
        if !kept.iter().any(|k| k.object_name == view.object_name && k.reason == view.reason && k.message == view.message) {
            kept.push(view);
        }
        if kept.len() == 25 {
            break;
        }
    }

    let all: Vec<&AppContainer> = workloads.iter().flat_map(|w| &w.containers).collect();
    let running = all.iter().filter(|c| c.state == Some(ContainerState::Running)).count();
    let status = explain(crate::appmodel::status(&all, false), &all, &seen_by, wls, &kept);

    AppModel {
        name: group.to_string(),
        provider: ProviderKind::Kubernetes,
        file: None,
        dir: None,
        workloads,
        networks: Vec::new(),
        volumes: app_claims.iter().map(|c| AppVolume { key: c.metadata.name.clone(), name: c.metadata.name.clone(), external: false }).collect(),
        endpoints,
        edges,
        status,
        running,
        opened_ms: None,
        missing: false,
        watch: WatchSpec::default(),
        models: Vec::new(),
        kube: Some(KubeInfo {
            id: super::app_id(ns, group),
            context: context.to_string(),
            namespace: ns.to_string(),
            grouped_by: wls.first().map(|w| w.grouped_by).unwrap_or(BY_NAMESPACE).to_string(),
            services: kube_services,
            claims: app_claims
                .iter()
                .map(|c| KubeClaim {
                    name: c.metadata.name.clone(),
                    phase: c.status.phase.clone(),
                    capacity: c.status.capacity.get("storage").or_else(|| c.spec.resources.requests.get("storage")).cloned(),
                    storage_class: c.spec.storage_class_name.clone(),
                    access_modes: c.spec.access_modes.clone(),
                })
                .collect(),
            events: kept,
            forwards: forwards.iter().map(|f| (*f).clone()).collect(),
        }),
        git: None,
        stack: None,
    }
}

/// The latest event about a pod that explains it, by reason.
fn pod_event<'e>(events: &'e [KubeEvent], pod: Option<&str>, reasons: &[&str]) -> Option<&'e KubeEvent> {
    let pod = pod?;
    events.iter().find(|e| e.object_kind == "Pod" && e.object_name == pod && reasons.contains(&e.reason.as_str()))
}

/// The app model's status rule, with what Kubernetes says about why: stuck containers, crash loops,
/// pods the scheduler can't place and failing probes.
fn explain(mut status: AppStatus, all: &[&AppContainer], seen: &HashMap<String, Seen>, wls: &[Wl], events: &[KubeEvent]) -> AppStatus {
    let worst = all
        .iter()
        .rev()
        .filter_map(|c| seen.get(&c.name).map(|s| (*c, s)))
        .filter(|(_, s)| s.severity >= 4)
        .max_by_key(|(c, s)| (s.severity, c.role == Role::Init));
    if let Some((c, s)) = worst {
        let name = &c.name;
        let restarts = c.restarts.unwrap_or(0);
        let times = if restarts == 1 { "once".to_string() } else { format!("{restarts} times") };
        let reason = s.reason.as_deref().unwrap_or_default();
        let detail = match reason {
            "ImagePullBackOff" | "ErrImagePull" | "ErrImageNeverPull" | "InvalidImageName" => {
                let why = pod_event(events, s.pod.as_deref(), &["Failed"]).map(|e| e.message.clone()).or_else(|| s.message.clone());
                format!(
                    "{name} can't pull its image {}{}",
                    c.image.as_deref().unwrap_or_default(),
                    why.map(|w| format!(": {}", shorten(&w, 220))).unwrap_or_else(|| ".".into())
                )
            }
            "CrashLoopBackOff" => {
                format!("{name} keeps crashing: it exited with code {} and restarted {times}.", s.exit.map(|x| x.to_string()).unwrap_or_else(|| "?".into()))
            }
            "OOMKilled" => format!("{name} ran out of memory (OOMKilled) and restarted {times}."),
            "Unschedulable" => {
                let why = pod_event(events, s.pod.as_deref(), &["FailedScheduling"]).map(|e| e.message.clone()).or_else(|| s.message.clone());
                format!("{name} can't be scheduled{}", why.map(|w| format!(": {}", shorten(&w, 220))).unwrap_or_else(|| ".".into()))
            }
            "CreateContainerConfigError" | "CreateContainerError" | "RunContainerError" => {
                format!("{name} can't start: {}", shorten(s.message.as_deref().unwrap_or(reason), 220))
            }
            _ if c.role == Role::Init => {
                let job = wls.iter().any(|w| w.kind == Kind::Job && w.name == *name);
                match (s.exit, job) {
                    (Some(code), true) => format!("{name} failed with exit code {code}."),
                    (Some(code), false) => format!("{name} exited with code {code}, so the containers after it didn't start."),
                    (None, _) => format!("{name} failed{}", s.message.as_deref().map(|m| format!(": {}", shorten(m, 220))).unwrap_or_else(|| ".".into())),
                }
            }
            _ => format!("{name} stopped{}", s.exit.map(|x| format!(" with exit code {x}")).unwrap_or_default()),
        };
        status.detail = Some(detail);
        status.phase = if reason == "Unschedulable" {
            if status.phase == Phase::Up { Phase::Up } else { Phase::Partial }
        } else if c.role == Role::Init {
            Phase::Failed
        } else {
            Phase::Unhealthy
        };
        return status;
    }
    if let Some(c) = all.iter().find(|c| c.health == Some(Health::Unhealthy)) {
        let probe = pod_event(events, c.container_id.as_deref(), &["Unhealthy"]);
        status.detail = Some(match probe {
            Some(e) => format!("{} isn't ready: {}", c.name, shorten(&e.message, 220)),
            None => format!("{} isn't ready.", c.name),
        });
        return status;
    }
    match status.phase {
        // Pods still being created aren't stopped.
        Phase::Stopped if all.iter().any(|c| c.role != Role::Init && c.state == Some(ContainerState::Created)) => status.phase = Phase::Starting,
        Phase::Stopped if wls.iter().all(|w| w.kind == Kind::Job || w.desired == 0) => status.detail = Some("Scaled to 0.".into()),
        _ => {}
    }
    status
}
