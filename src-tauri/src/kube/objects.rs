//! The parts of Kubernetes objects Quayside reads, as `kubectl get -o json` writes them. Every field
//! is optional, so an object from an older or newer cluster still reads.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub name: String,
    pub namespace: String,
    pub uid: String,
    pub labels: BTreeMap<String, String>,
    pub annotations: BTreeMap<String, String>,
    pub owner_references: Vec<OwnerRef>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct OwnerRef {
    pub kind: String,
    pub name: String,
    pub uid: String,
    pub controller: bool,
}

impl Meta {
    /// The object that manages this one, when there is one.
    pub fn controller(&self) -> Option<&OwnerRef> {
        self.owner_references.iter().find(|o| o.controller).or_else(|| self.owner_references.first())
    }
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PodSpec {
    pub containers: Vec<ContainerSpec>,
    pub init_containers: Vec<ContainerSpec>,
    pub volumes: Vec<PodVolume>,
    pub node_name: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ContainerSpec {
    pub name: String,
    pub image: Option<String>,
    pub ports: Vec<ContainerPort>,
    pub volume_mounts: Vec<VolumeMount>,
    /// `Always` on an init container makes it a native sidecar (Kubernetes 1.28+).
    pub restart_policy: Option<String>,
    pub readiness_probe: Option<Value>,
    pub liveness_probe: Option<Value>,
    pub startup_probe: Option<Value>,
}

impl ContainerSpec {
    pub fn probed(&self) -> bool {
        self.readiness_probe.is_some() || self.liveness_probe.is_some() || self.startup_probe.is_some()
    }
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ContainerPort {
    pub container_port: u16,
    pub name: Option<String>,
    pub protocol: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct VolumeMount {
    pub name: String,
    pub mount_path: String,
    pub read_only: bool,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PodVolume {
    pub name: String,
    pub persistent_volume_claim: Option<ClaimSource>,
    pub empty_dir: Option<EmptyDir>,
    pub host_path: Option<HostPath>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaimSource {
    pub claim_name: String,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct EmptyDir {
    pub medium: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct HostPath {
    pub path: String,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Template {
    pub metadata: Meta,
    pub spec: PodSpec,
}

/// A Deployment, StatefulSet, DaemonSet, ReplicaSet or Job.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Controller {
    pub metadata: Meta,
    pub spec: ControllerSpec,
    pub status: ControllerStatus,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ControllerSpec {
    pub replicas: Option<u32>,
    pub template: Template,
    pub volume_claim_templates: Vec<ClaimTemplate>,
    pub completions: Option<u32>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaimTemplate {
    pub metadata: Meta,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ControllerStatus {
    pub replicas: Option<u32>,
    pub ready_replicas: Option<u32>,
    pub number_ready: Option<u32>,
    pub desired_number_scheduled: Option<u32>,
    pub succeeded: Option<u32>,
    pub failed: Option<u32>,
    pub conditions: Vec<Condition>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Condition {
    #[serde(rename = "type")]
    pub kind: String,
    pub status: String,
    pub reason: Option<String>,
    pub message: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Pod {
    pub metadata: Meta,
    pub spec: PodSpec,
    pub status: PodStatus,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PodStatus {
    pub phase: Option<String>,
    pub conditions: Vec<Condition>,
    pub container_statuses: Vec<ContainerStatus>,
    pub init_container_statuses: Vec<ContainerStatus>,
    pub reason: Option<String>,
    pub message: Option<String>,
}

impl Pod {
    pub fn status_of(&self, container: &str, init: bool) -> Option<&ContainerStatus> {
        let list = if init { &self.status.init_container_statuses } else { &self.status.container_statuses };
        list.iter().find(|s| s.name == container)
    }

    /// Why the scheduler hasn't placed it, when it hasn't.
    pub fn unschedulable(&self) -> Option<&Condition> {
        self.status.conditions.iter().find(|c| c.kind == "PodScheduled" && c.status == "False")
    }
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ContainerStatus {
    pub name: String,
    pub ready: bool,
    pub restart_count: u32,
    pub image: Option<String>,
    /// The instance running now, or the last one: a restart makes a new one.
    #[serde(rename = "containerID")]
    pub container_id: Option<String>,
    pub state: ContainerStateK,
    pub last_state: ContainerStateK,
}

/// Exactly one of these is set, by the kubelet.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ContainerStateK {
    pub running: Option<Value>,
    pub waiting: Option<Waiting>,
    pub terminated: Option<Terminated>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Waiting {
    pub reason: Option<String>,
    pub message: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Terminated {
    pub exit_code: i64,
    pub reason: Option<String>,
    pub message: Option<String>,
    #[serde(rename = "containerID")]
    pub container_id: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Service {
    pub metadata: Meta,
    pub spec: ServiceSpec,
    pub status: ServiceStatus,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceSpec {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub selector: BTreeMap<String, String>,
    pub ports: Vec<ServicePort>,
    #[serde(rename = "clusterIP")]
    pub cluster_ip: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ServicePort {
    pub name: Option<String>,
    pub port: u16,
    /// A number, or the name of a container port.
    pub target_port: Option<Value>,
    pub node_port: Option<u16>,
    pub protocol: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceStatus {
    pub load_balancer: LoadBalancer,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct LoadBalancer {
    pub ingress: Vec<Ingress>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Ingress {
    pub ip: Option<String>,
    pub hostname: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Claim {
    pub metadata: Meta,
    pub spec: ClaimSpec,
    pub status: ClaimStatus,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaimSpec {
    pub storage_class_name: Option<String>,
    pub access_modes: Vec<String>,
    pub resources: Resources,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Resources {
    pub requests: BTreeMap<String, String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaimStatus {
    pub phase: Option<String>,
    pub capacity: BTreeMap<String, String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Event {
    pub involved_object: ObjectRef,
    pub reason: Option<String>,
    pub message: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub count: Option<u32>,
    pub first_timestamp: Option<String>,
    pub last_timestamp: Option<String>,
    pub event_time: Option<String>,
    pub series: Option<EventSeries>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct EventSeries {
    pub count: Option<u32>,
    pub last_observed_time: Option<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ObjectRef {
    pub kind: String,
    pub name: String,
    pub namespace: String,
}

impl Event {
    /// When it last happened, as RFC 3339; events from different API versions keep it in different fields.
    pub fn last_seen(&self) -> Option<&str> {
        self.series
            .as_ref()
            .and_then(|s| s.last_observed_time.as_deref())
            .or(self.last_timestamp.as_deref())
            .or(self.event_time.as_deref())
            .or(self.first_timestamp.as_deref())
    }

    pub fn times(&self) -> u32 {
        self.series.as_ref().and_then(|s| s.count).or(self.count).unwrap_or(1)
    }
}

/// The workload kinds Quayside lists as an app's workloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Deployment,
    StatefulSet,
    DaemonSet,
    Job,
    Pod,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Deployment, Kind::StatefulSet, Kind::DaemonSet, Kind::Job, Kind::Pod];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Deployment => "Deployment",
            Kind::StatefulSet => "StatefulSet",
            Kind::DaemonSet => "DaemonSet",
            Kind::Job => "Job",
            Kind::Pod => "Pod",
        }
    }

    pub fn parse(kind: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(kind))
    }

    /// What `kubectl` calls it on the command line (`deployment/web`).
    pub fn resource(self) -> &'static str {
        match self {
            Kind::Deployment => "deployment",
            Kind::StatefulSet => "statefulset",
            Kind::DaemonSet => "daemonset",
            Kind::Job => "job",
            Kind::Pod => "pod",
        }
    }

    pub fn restartable(self) -> bool {
        matches!(self, Kind::Deployment | Kind::StatefulSet | Kind::DaemonSet)
    }

    pub fn scalable(self) -> bool {
        matches!(self, Kind::Deployment | Kind::StatefulSet)
    }
}

/// Everything one `kubectl get … -o json` returned, by kind.
#[derive(Default, Debug)]
pub struct Objects {
    pub controllers: Vec<(Kind, Controller)>,
    pub replica_sets: Vec<Controller>,
    pub pods: Vec<Pod>,
    pub services: Vec<Service>,
    pub claims: Vec<Claim>,
}

impl Objects {
    /// Reads a `List`; items Quayside doesn't read, or can't, are skipped.
    pub fn from_list(list: &Value) -> Objects {
        let mut out = Objects::default();
        let items = list.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for item in items {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or_default();
            let item = item.clone();
            match kind {
                "ReplicaSet" => out.replica_sets.extend(serde_json::from_value(item).ok()),
                "Pod" => out.pods.extend(serde_json::from_value(item).ok()),
                "Service" => out.services.extend(serde_json::from_value(item).ok()),
                "PersistentVolumeClaim" => out.claims.extend(serde_json::from_value(item).ok()),
                other => {
                    if let Some(k) = Kind::parse(other).filter(|k| *k != Kind::Pod)
                        && let Ok(c) = serde_json::from_value(item)
                    {
                        out.controllers.push((k, c));
                    }
                }
            }
        }
        out
    }
}

/// Reads an event `List`.
pub fn events_from_list(list: &Value) -> Vec<Event> {
    list.get("items").and_then(Value::as_array).map(|items| items.iter().filter_map(|i| serde_json::from_value(i.clone()).ok()).collect()).unwrap_or_default()
}
