//! Pods (`podman pod …`): containers that share a network namespace, so they reach each other on
//! `localhost` and publish their ports together through the pod's infra container.
//!
//! Podman can't move a container into a pod, so a pod made from containers gets a copy of each
//! (`engine::ops::source` reads every setting Duplicate copies) under the original's name. The
//! original is stopped and renamed `<name>-before-pod`, and kept until you remove it. If anything
//! fails, the copies and the pod are removed and the originals come back as they were.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{first, object_name, pods_support, require, text};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ContainerAction, ObjectType, QUERY_TIMEOUT, RunSpec,
        cli::operand,
        error::{EngineError, EngineResult},
        field, field_value, json_records,
        model::*,
        ops::{Source, source},
        parse::parse_time,
        strings,
    },
    timeline::{self, Actor, Expect, Target},
};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PodStatus {
    Created,
    Running,
    /// Some of its containers run and some don't.
    Degraded,
    Paused,
    Stopped,
    Exited,
    Dead,
    Error,
    Unknown,
}

impl PodStatus {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "created" => PodStatus::Created,
            "running" => PodStatus::Running,
            "degraded" => PodStatus::Degraded,
            "paused" => PodStatus::Paused,
            "stopped" => PodStatus::Stopped,
            "exited" => PodStatus::Exited,
            "dead" => PodStatus::Dead,
            "error" => PodStatus::Error,
            _ => PodStatus::Unknown,
        }
    }
}

/// One of a pod's containers.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodMember {
    pub id: String,
    pub name: String,
    pub state: ContainerState,
    /// The infra container, which holds the pod's namespaces and published ports and runs nothing of yours.
    pub infra: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pod {
    pub id: String,
    pub name: String,
    pub status: PodStatus,
    pub created_at: Option<i64>,
    pub infra_id: Option<String>,
    /// Its containers, yours first, the infra container last.
    pub members: Vec<PodMember>,
    pub networks: Vec<String>,
    pub labels: BTreeMap<String, String>,
}

/// A pod's `inspect`, besides what the list has.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodDetail {
    #[serde(flatten)]
    pub pod: Pod,
    /// What the pod publishes, through its infra container.
    pub ports: Vec<PortBinding>,
    /// The namespaces its containers share: `net`, `ipc`, `uts` and the like.
    pub shared: Vec<String>,
    /// What happens to the pod when its last container exits: `continue` or `stop`.
    pub exit_policy: Option<String>,
    pub restart_policy: Option<String>,
    pub hostname: Option<String>,
    pub cgroup: Option<String>,
    /// The command that made it, as Podman recorded it.
    pub create_command: Option<String>,
    pub dns: Vec<String>,
    pub hosts: Vec<String>,
}

pub(crate) fn same_id(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a == b || a.starts_with(b) || b.starts_with(a))
}

fn strings_of(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn labels_of(value: Option<&Value>) -> BTreeMap<String, String> {
    value.and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default()
}

fn members(list: &[Value], infra: Option<&str>, name_key: &str, state_key: &str) -> Vec<PodMember> {
    let mut out: Vec<PodMember> = list
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|c| {
            let id = field(c, "Id")?;
            Some(PodMember {
                infra: infra.is_some_and(|i| same_id(i, &id)),
                name: field(c, name_key).or_else(|| field(c, "Name")).unwrap_or_else(|| id.chars().take(12).collect()),
                state: ContainerState::parse(&field(c, state_key).or_else(|| field(c, "State")).unwrap_or_default()),
                id,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.infra, &a.name).cmp(&(b.infra, &b.name)));
    out
}

/// `podman pod ps --format json`.
pub fn parse_pods(out: &str) -> Vec<Pod> {
    let mut pods: Vec<Pod> = json_records(out)
        .into_iter()
        .filter_map(|r| {
            let id = field(&r, "Id")?;
            let infra_id = field(&r, "InfraId");
            let members =
                field_value(&r, "Containers").and_then(Value::as_array).map(|list| members(list, infra_id.as_deref(), "Names", "Status")).unwrap_or_default();
            Some(Pod {
                name: field(&r, "Name").unwrap_or_else(|| id.chars().take(12).collect()),
                status: PodStatus::parse(&field(&r, "Status").unwrap_or_default()),
                created_at: field(&r, "Created").and_then(|t| parse_time(&t)),
                infra_id,
                members,
                networks: strings_of(field_value(&r, "Networks")),
                labels: labels_of(field_value(&r, "Labels")),
                id,
            })
        })
        .collect();
    pods.sort_by(|a, b| a.name.cmp(&b.name));
    pods
}

/// Published ports from a `PortBindings` map: `{"80/tcp": [{"HostIp": "", "HostPort": "8080"}]}`.
pub fn port_bindings(value: Option<&Value>) -> Vec<PortBinding> {
    let mut out = Vec::new();
    for (key, list) in value.and_then(Value::as_object).into_iter().flatten() {
        let (port, protocol) = key.split_once('/').unwrap_or((key.as_str(), "tcp"));
        let Ok(container_port) = port.parse::<u16>() else { continue };
        for binding in list.as_array().into_iter().flatten() {
            let host_port = binding.get("HostPort").and_then(Value::as_str).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p > 0);
            let host_ip = binding.get("HostIp").and_then(Value::as_str).map(str::trim).filter(|ip| !ip.is_empty()).map(str::to_string);
            out.push(PortBinding { host_ip, host_port, container_port, protocol: protocol.to_string() });
        }
    }
    out.sort_by(|a, b| (a.container_port, &a.protocol, a.host_port).cmp(&(b.container_port, &b.protocol, b.host_port)));
    out
}

/// `podman pod inspect`: an array of one since Podman 5, the object itself before.
pub fn parse_pod_inspect(out: &str) -> EngineResult<PodDetail> {
    let value: Value = serde_json::from_str(out.trim())
        .map_err(|e| EngineError::Command { message: "Podman described the pod in a form Quayside can't read.".into(), detail: Some(e.to_string()) })?;
    let v = first(value);
    let id = text(&v, "/Id").ok_or_else(|| EngineError::Command { message: "Podman didn't say which pod it described.".into(), detail: None })?.to_string();
    let infra_id = text(&v, "/InfraContainerID").map(str::to_string);
    let list = v.get("Containers").and_then(Value::as_array).map(|list| members(list, infra_id.as_deref(), "Name", "State")).unwrap_or_default();
    let command = strings_of(v.get("CreateCommand"));
    Ok(PodDetail {
        pod: Pod {
            name: text(&v, "/Name").map_or_else(|| id.chars().take(12).collect(), str::to_string),
            status: PodStatus::parse(text(&v, "/State").unwrap_or_default()),
            created_at: text(&v, "/Created").and_then(parse_time),
            infra_id,
            members: list,
            networks: strings_of(v.pointer("/InfraConfig/Networks")),
            labels: labels_of(v.get("Labels")),
            id,
        },
        ports: port_bindings(v.pointer("/InfraConfig/PortBindings")),
        shared: strings_of(v.get("SharedNamespaces")),
        exit_policy: text(&v, "/ExitPolicy").map(str::to_string),
        restart_policy: text(&v, "/RestartPolicy").map(str::to_string),
        hostname: text(&v, "/Hostname").map(str::to_string),
        cgroup: text(&v, "/CgroupPath").map(str::to_string),
        create_command: (!command.is_empty()).then(|| command.join(" ")),
        dns: strings_of(v.pointer("/InfraConfig/DNSServer")),
        hosts: strings_of(v.pointer("/InfraConfig/HostAdd")),
    })
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PodAction {
    Start,
    Stop,
    Restart,
    Pause,
    Unpause,
    Kill,
}

impl PodAction {
    pub fn verb(self) -> &'static str {
        match self {
            PodAction::Start => "start",
            PodAction::Stop => "stop",
            PodAction::Restart => "restart",
            PodAction::Pause => "pause",
            PodAction::Unpause => "unpause",
            PodAction::Kill => "kill",
        }
    }

    fn container_action(self) -> ContainerAction {
        match self {
            PodAction::Start => ContainerAction::Start,
            PodAction::Stop => ContainerAction::Stop,
            PodAction::Restart => ContainerAction::Restart,
            PodAction::Pause => ContainerAction::Pause,
            PodAction::Unpause => ContainerAction::Unpause,
            PodAction::Kill => ContainerAction::Kill,
        }
    }
}

pub fn args_action(name: &str, action: PodAction) -> EngineResult<Vec<String>> {
    Ok(vec!["pod".into(), action.verb().into(), operand(name, "pod")?])
}

/// `pod rm`, which removes the pod's containers with it. `force` stops running ones first.
pub fn args_remove(name: &str, force: bool) -> EngineResult<Vec<String>> {
    let mut args = strings(&["pod", "rm"]);
    if force {
        args.push("--force".into());
    }
    args.push(operand(name, "pod")?);
    Ok(args)
}

/// `--pod` for a container that joins one. Its ports and network are the pod's, so a spec that
/// sets its own is refused rather than half applied.
pub(crate) fn args_pod(kind: EngineKind, spec: &RunSpec, args: &mut Vec<String>) -> EngineResult<()> {
    let Some(pod) = spec.pod.as_deref().map(str::trim).filter(|p| !p.is_empty()) else { return Ok(()) };
    require(pods_support(kind))?;
    if !spec.ports.is_empty() {
        return Err(EngineError::InvalidInput("A container in a pod publishes ports through its pod. Publish them on the pod instead.".into()));
    }
    let network = spec.network.as_deref().map(str::trim).is_some_and(|n| !n.is_empty() && n != "default");
    if network || spec.hostname.is_some() || !spec.network_aliases.is_empty() || !spec.dns.is_empty() || !spec.extra_hosts.is_empty() {
        return Err(EngineError::InvalidInput(
            "A container in a pod uses its pod's network, so its network, host name, DNS servers and hosts are the pod's.".into(),
        ));
    }
    args.extend(["--pod".into(), object_name(pod, "pod")?]);
    Ok(())
}

// ───────────── A pod made from containers ─────────────

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PodRequest {
    pub name: String,
    /// The containers to put in it, by ID or name.
    pub containers: Vec<String>,
}

/// A port the pod publishes, and the container it came from.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPodPort {
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: String,
    pub from: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedMember {
    pub id: String,
    /// The copy in the pod keeps the container's name.
    pub name: String,
    pub image: String,
    pub running: bool,
    /// What the original is renamed to while it's kept.
    pub kept_as: String,
}

/// What making the pod will do, read before anything changes.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodPlan {
    pub name: String,
    pub members: Vec<PlannedMember>,
    pub ports: Vec<PlannedPodPort>,
    pub networks: Vec<String>,
    pub hostname: Option<String>,
    pub dns: Vec<String>,
    pub dns_search: Vec<String>,
    pub dns_options: Vec<String>,
    /// `host:address` entries for the pod's hosts file.
    pub hosts: Vec<String>,
    /// Why it can't be made as asked. Nothing runs while there's one.
    pub problems: Vec<String>,
    /// What changes besides the new pod, and what the copies leave out.
    pub notes: Vec<String>,
    /// Whether the pod starts once made: when any of the containers was running.
    pub start: bool,
}

/// A container, read for copying into a pod.
#[derive(Clone, Debug, Default)]
pub(crate) struct Member {
    pub id: String,
    pub pod: Option<String>,
    pub infra: bool,
    /// `HostConfig.NetworkMode`: `host` and `container:<id>` can't move into a pod.
    pub mode: String,
    pub source: Source,
}

/// `<name>-before-pod`, or `-2` and on, whichever no container has.
pub fn kept_name(name: &str, taken: &HashSet<String>) -> String {
    (1..=999)
        .map(|n| if n == 1 { format!("{name}-before-pod") } else { format!("{name}-before-pod-{n}") })
        .find(|n| !taken.contains(n))
        .unwrap_or_else(|| format!("{name}-before-pod-{}", taken.len() + 1))
}

fn push_new<T: PartialEq + Clone>(list: &mut Vec<T>, items: &[T]) {
    for item in items {
        if !list.contains(item) {
            list.push(item.clone());
        }
    }
}

/// The plan for a pod named `name` from `members`, given the pods and containers the engine has.
pub(crate) fn plan(name: &str, members: &[Member], pods: &[Pod], containers: &[Container]) -> PodPlan {
    let mut plan = PodPlan { name: name.to_string(), ..PodPlan::default() };
    if pods.iter().any(|p| p.name == name) {
        plan.problems.push(format!("A pod named {name} already exists. Choose another name."));
    }
    if members.is_empty() {
        plan.problems.push("Choose at least one container for the pod.".into());
    }
    let mut taken: HashSet<String> = containers.iter().map(|c| c.name.clone()).collect();
    let mut hostnames: Vec<String> = Vec::new();
    for m in members {
        let n = &m.source.name;
        if m.infra {
            plan.problems.push(format!("{n} holds a pod's namespaces. Choose the containers that run your app."));
            continue;
        }
        if let Some(pod) = &m.pod {
            plan.problems.push(format!("{n} is already in pod {pod}. Podman can't move a container from one pod to another."));
            continue;
        }
        if m.mode == "host" || m.mode.starts_with("container:") || m.mode.starts_with("ns:") {
            let whose = if m.mode == "host" { "the computer's network" } else { "another container's network" };
            plan.problems.push(format!("{n} uses {whose}, which it can't keep in a pod: a pod's containers share the pod's network."));
            continue;
        }
        let spec = &m.source.spec;
        for p in &spec.ports {
            if let Some(other) = plan.ports.iter().find(|q| q.container_port == p.container_port && q.protocol == p.protocol) {
                plan.problems.push(format!(
                    "{} and {n} both publish port {}/{}. A pod's containers share one network, so only one of them can listen on it.",
                    other.from, p.container_port, p.protocol
                ));
            } else if let Some(other) =
                plan.ports.iter().find(|q| p.host_port.is_some() && q.host_port == p.host_port && q.protocol == p.protocol && q.host_ip == p.host_ip)
            {
                plan.problems.push(format!("{} and {n} both publish host port {}.", other.from, p.host_port.unwrap_or_default()));
            } else {
                plan.ports.push(PlannedPodPort {
                    host_ip: p.host_ip.clone(),
                    host_port: p.host_port,
                    container_port: p.container_port,
                    protocol: p.protocol.clone(),
                    from: n.clone(),
                });
            }
        }
        let networks: Vec<String> = spec.network.iter().chain(&m.source.networks).cloned().collect();
        push_new(&mut plan.networks, &networks);
        if let Some(hostname) = &spec.hostname
            && !hostnames.contains(hostname)
        {
            hostnames.push(hostname.clone());
        }
        push_new(&mut plan.dns, &spec.dns);
        push_new(&mut plan.dns_search, &spec.dns_search);
        push_new(&mut plan.dns_options, &spec.dns_options);
        let hosts: Vec<String> = spec.extra_hosts.iter().map(|(h, ip)| format!("{h}:{ip}")).collect();
        push_new(&mut plan.hosts, &hosts);
        let kept_as = kept_name(n, &taken);
        taken.insert(kept_as.clone());
        plan.members.push(PlannedMember { id: m.id.clone(), name: n.clone(), image: spec.image.clone(), running: m.source.running, kept_as });
        plan.notes.extend(m.source.left_out.iter().map(|note| format!("{n}: {note}")));
    }
    match hostnames.as_slice() {
        [one] => plan.hostname = Some(one.clone()),
        [] => {}
        many => plan.notes.push(format!("The containers have different host names ({}), so the pod uses its own name.", many.join(", "))),
    }
    plan.start = plan.members.iter().any(|m| m.running);
    if !plan.members.is_empty() {
        plan.notes.insert(
            0,
            "Podman can't move a container into a pod, so Quayside copies each one in with its settings and name, and keeps the original, stopped, under a new name. Remove the originals once the pod works."
                .into(),
        );
    }
    plan
}

/// `pod create` for a plan: the pod takes over the containers' ports and network settings.
pub fn args_create(plan: &PodPlan) -> EngineResult<Vec<String>> {
    let mut args = vec!["pod".to_string(), "create".into(), "--name".into(), object_name(&plan.name, "pod")?];
    for p in &plan.ports {
        if !matches!(p.protocol.as_str(), "tcp" | "udp") {
            return Err(EngineError::InvalidInput("Ports use tcp or udp.".into()));
        }
        let mapping = match (p.host_ip.as_deref(), p.host_port) {
            (Some(ip), host) => {
                if !ip.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
                    return Err(EngineError::InvalidInput(format!("“{ip}” isn't an IP address.")));
                }
                let ip = if ip.contains(':') { format!("[{ip}]") } else { ip.to_string() };
                format!("{ip}:{}:{}/{}", host.map(|h| h.to_string()).unwrap_or_default(), p.container_port, p.protocol)
            }
            (None, Some(host)) => format!("{host}:{}/{}", p.container_port, p.protocol),
            (None, None) => format!("{}/{}", p.container_port, p.protocol),
        };
        args.extend(["--publish".into(), mapping]);
    }
    for (flag, values) in [
        ("--network", &plan.networks),
        ("--dns", &plan.dns),
        ("--dns-search", &plan.dns_search),
        ("--dns-option", &plan.dns_options),
        ("--add-host", &plan.hosts),
    ] {
        for value in values {
            args.extend([flag.into(), operand(value, "value")?]);
        }
    }
    if let Some(hostname) = &plan.hostname {
        args.extend(["--hostname".into(), operand(hostname, "host name")?]);
    }
    Ok(args)
}

/// A container's copy for the pod: the same settings and name, with the pod's network.
pub(crate) fn member_spec(source: &Source, name: &str, pod: &str) -> RunSpec {
    let mut spec = source.spec.clone();
    spec.name = Some(name.to_string());
    spec.pod = Some(pod.to_string());
    spec.ports.clear();
    spec.network = None;
    spec.network_aliases.clear();
    spec.hostname = None;
    spec.domainname = None;
    spec.dns.clear();
    spec.dns_search.clear();
    spec.dns_options.clear();
    spec.extra_hosts.clear();
    spec
}

/// What making a pod has done so far, to undo it if a later step fails.
#[derive(Default)]
struct Made {
    pod: bool,
    stopped: Vec<String>,
    /// Originals renamed, with the names they had.
    renamed: Vec<(String, String)>,
    copies: Vec<String>,
}

impl Backend {
    pub async fn pods(&self) -> EngineResult<Vec<Pod>> {
        require(pods_support(self.kind))?;
        let out = self.run(strings(&["pod", "ps", "--format", "json"]), QUERY_TIMEOUT).await?;
        Ok(parse_pods(&out))
    }

    pub async fn pod(&self, name: &str) -> EngineResult<PodDetail> {
        require(pods_support(self.kind))?;
        let out = self.run(vec!["pod".into(), "inspect".into(), operand(name, "pod")?], QUERY_TIMEOUT).await?;
        parse_pod_inspect(&out)
    }

    /// Starts, stops, restarts, pauses, resumes or kills a pod's containers, as `actor` asked: the
    /// engine events it sets off are theirs on the change timeline.
    pub async fn pod_action_as(&self, name: &str, action: PodAction, actor: Actor) -> EngineResult<()> {
        let args = args_action(name, action)?;
        let detail = self.pod(name).await?;
        let expect = Expect::of(action.container_action());
        let yours: Vec<&PodMember> = detail.pod.members.iter().filter(|m| !m.infra).collect();
        // Starting a pod starts its containers, so each image is checked as a container's start is.
        if matches!(action, PodAction::Start | PodAction::Restart) {
            for m in &yours {
                crate::org::signed::before_start_container(self, &m.id).await?;
            }
        }
        let acting: Vec<_> = yours.iter().map(|m| timeline::acting(self.kind, Target::container(&m.id, Some(&m.name)), expect, actor.clone())).collect();
        let result = self.run(args, ACTION_TIMEOUT).await.map(drop);
        if let Err(e) = &result {
            let verb = format!("{} the pod {}", Expect::verb(action.container_action()), detail.pod.name);
            for m in &yours {
                timeline::action_failed(self.kind, &m.id, Some(&m.name), &verb, e, actor.clone());
            }
        }
        drop(acting);
        result
    }

    /// Removes a pod and its containers. Volumes and images stay.
    pub async fn pod_remove_as(&self, name: &str, force: bool, actor: Actor) -> EngineResult<()> {
        let args = args_remove(name, force)?;
        let detail = self.pod(name).await?;
        let yours: Vec<&PodMember> = detail.pod.members.iter().filter(|m| !m.infra).collect();
        let acting: Vec<_> =
            yours.iter().map(|m| timeline::acting(self.kind, Target::container(&m.id, Some(&m.name)), Expect::Remove, actor.clone())).collect();
        let result = self.run(args, ACTION_TIMEOUT).await.map(drop);
        if let Err(e) = &result {
            let verb = format!("remove the pod {}", detail.pod.name);
            for m in &yours {
                timeline::action_failed(self.kind, &m.id, Some(&m.name), &verb, e, actor.clone());
            }
        }
        drop(acting);
        result
    }

    /// A container as a pod's copy of it needs it: every setting, and whether it's in a pod already.
    async fn pod_member(&self, id: &str) -> EngineResult<Member> {
        let c = self.inspect(ObjectType::Container, id).await?;
        let reference = text(&c, "/Config/Image").or_else(|| text(&c, "/ImageName")).unwrap_or_default().to_string();
        let image = if reference.is_empty() { None } else { self.inspect(ObjectType::Image, &reference).await.ok() };
        let read = source(&c, image.as_ref(), self.kind)?;
        Ok(Member {
            id: text(&c, "/Id").unwrap_or(id).to_string(),
            pod: text(&c, "/Pod").map(str::to_string),
            infra: c.get("IsInfra").and_then(Value::as_bool).unwrap_or(false),
            mode: text(&c, "/HostConfig/NetworkMode").unwrap_or_default().to_string(),
            source: read,
        })
    }

    async fn pod_plan_with(&self, request: &PodRequest) -> EngineResult<(PodPlan, Vec<Member>)> {
        require(pods_support(self.kind))?;
        let name = object_name(&request.name, "pod")?;
        let mut ids: Vec<String> = Vec::new();
        for c in &request.containers {
            let c = operand(c, "container")?;
            if !ids.contains(&c) {
                ids.push(c);
            }
        }
        if ids.len() > 32 {
            return Err(EngineError::InvalidInput("Make a pod from 32 containers or fewer.".into()));
        }
        let (pods, containers) = tokio::try_join!(self.pods(), self.containers())?;
        let mut members = Vec::new();
        for id in &ids {
            members.push(self.pod_member(id).await?);
        }
        let plan = plan(&name, &members, &pods, &containers);
        Ok((plan, members))
    }

    /// What making a pod from these containers will do.
    pub async fn pod_plan(&self, request: &PodRequest) -> EngineResult<PodPlan> {
        Ok(self.pod_plan_with(request).await?.0)
    }

    /// Makes the pod, copies each container into it and keeps the originals, stopped and renamed,
    /// as `actor` asked. Returns the pod's ID. If any step fails, everything goes back as it was.
    pub async fn pod_create_as(
        &self,
        request: &PodRequest,
        token: &CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<String> {
        let (plan, members) = self.pod_plan_with(request).await?;
        if !plan.problems.is_empty() {
            return Err(EngineError::InvalidInput(plan.problems.join(" ")));
        }
        let mut acting = Vec::new();
        for m in &plan.members {
            acting.push(timeline::acting(self.kind, Target::container(&m.id, None), Expect::Recreate, actor.clone()));
            acting.push(timeline::acting(self.kind, Target::container("", Some(&m.name)), Expect::Create, actor.clone()));
        }
        let mut made = Made::default();
        let result = self.make_pod(&plan, &members, token, log, &mut made).await;
        if let Err(e) = &result {
            log("Putting the containers back as they were…".into());
            self.unmake_pod(&plan.name, &made).await;
            let verb = format!("move into the pod {}", plan.name);
            for m in &plan.members {
                timeline::action_failed(self.kind, &m.id, Some(&m.name), &verb, e, actor.clone());
            }
        }
        drop(acting);
        result
    }

    async fn make_pod(
        &self,
        plan: &PodPlan,
        members: &[Member],
        token: &CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        made: &mut Made,
    ) -> EngineResult<String> {
        let cancelled = || if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) };
        log(format!("Creating the pod {}…", plan.name));
        let out = self.run(args_create(plan)?, ACTION_TIMEOUT).await?;
        made.pod = true;
        let pod_id = out.lines().last().unwrap_or_default().trim().to_string();
        for (planned, member) in plan.members.iter().zip(members) {
            cancelled()?;
            if planned.running {
                log(format!("Stopping {}…", planned.name));
                self.run(vec!["stop".into(), planned.id.clone()], ACTION_TIMEOUT).await?;
                made.stopped.push(planned.id.clone());
            }
            self.run(vec!["rename".into(), planned.id.clone(), planned.kept_as.clone()], ACTION_TIMEOUT).await?;
            made.renamed.push((planned.id.clone(), planned.name.clone()));
            log(format!("Kept the original as {}", planned.kept_as));
            log(format!("Copying {} into the pod…", planned.name));
            let spec = member_spec(&member.source, &planned.name, &plan.name);
            let out = self.run(self.args_spec(&spec, false)?, ACTION_TIMEOUT).await?;
            made.copies.push(out.lines().last().unwrap_or_default().trim().to_string());
        }
        if plan.start {
            cancelled()?;
            log(format!("Starting the pod {}…", plan.name));
            self.run(vec!["pod".into(), "start".into(), plan.name.clone()], ACTION_TIMEOUT).await?;
        }
        let count = plan.members.len();
        log(format!("Made the pod {} with {count} container{}", plan.name, if count == 1 { "" } else { "s" }));
        Ok(pod_id)
    }

    /// Undoes what `make_pod` did, newest first. Each step is tried whatever happened to the last.
    async fn unmake_pod(&self, pod: &str, made: &Made) {
        for id in made.copies.iter().rev().filter(|id| !id.is_empty()) {
            let _ = self.remove(ObjectType::Container, id, true).await;
        }
        if made.pod
            && let Ok(args) = args_remove(pod, true)
        {
            let _ = self.run(args, ACTION_TIMEOUT).await;
        }
        for (id, name) in made.renamed.iter().rev() {
            let _ = self.run(vec!["rename".into(), id.clone(), name.clone()], ACTION_TIMEOUT).await;
        }
        for id in &made.stopped {
            let _ = self.run(vec!["start".into(), id.clone()], ACTION_TIMEOUT).await;
        }
    }
}
