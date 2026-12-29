//! CPU and memory from the metrics API (`metrics.k8s.io`): what each node and pod uses now, for the
//! cluster browser's Nodes and Pods and for an app's workloads. The window asks every 15 seconds,
//! and only while one of those is on screen.
//!
//! The metrics API needs metrics-server in the cluster. Quayside's own cluster runs one when its
//! Metrics setting is on: the manifest below, the upstream release with k3s's tolerations, applied
//! with kubectl and labeled as Quayside's, so turning it off deletes only what Quayside put there.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{Kubectl, args, kube_error};
use crate::{
    engine::{
        ACTION_TIMEOUT, QUERY_TIMEOUT,
        cli::{self, operand},
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
};

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

// ───────────── Quantities ─────────────

/// A CPU quantity in millicores: `123456789n` (metrics-server's nanocores) is 123.46, `250m` is
/// 250, `2` is 2000.
pub fn cpu_millis(q: &str) -> Option<f64> {
    let q = q.trim();
    let (number, scale) = match q.char_indices().last()? {
        (i, 'n') => (&q[..i], 1e-6),
        (i, 'u') => (&q[..i], 1e-3),
        (i, 'm') => (&q[..i], 1.0),
        (i, 'k') => (&q[..i], 1e6),
        _ => (q, 1000.0),
    };
    let n: f64 = number.parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n * scale)
}

/// A memory quantity in bytes: `123456Ki`, `1Gi`, `100M`, `1e3` or a plain number.
pub fn bytes(q: &str) -> Option<u64> {
    let q = q.trim();
    const SUFFIXES: &[(&str, f64)] = &[
        ("Ki", 1024.0),
        ("Mi", 1048576.0),
        ("Gi", 1073741824.0),
        ("Ti", 1099511627776.0),
        ("Pi", 1125899906842624.0),
        ("Ei", 1152921504606846976.0),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
        ("m", 1e-3),
    ];
    let (number, scale) = SUFFIXES.iter().find_map(|(s, f)| q.strip_suffix(s).map(|n| (n, *f))).unwrap_or((q, 1.0));
    let n: f64 = number.parse().ok()?;
    (n.is_finite() && n >= 0.0).then(|| (n * scale).round() as u64)
}

// ───────────── Reading ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodeUsage {
    pub name: String,
    pub cpu_millis: f64,
    pub memory_bytes: u64,
    /// What the node offers pods (its allocatable), for a share.
    pub cpu_allocatable_millis: Option<f64>,
    pub memory_allocatable_bytes: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContainerUsage {
    pub name: String,
    pub cpu_millis: f64,
    pub memory_bytes: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodUsage {
    pub namespace: String,
    pub name: String,
    pub cpu_millis: f64,
    pub memory_bytes: u64,
    pub containers: Vec<ContainerUsage>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    /// Whether the metrics API answered. When it didn't, `reason` says why.
    pub available: bool,
    pub reason: Option<String>,
    pub nodes: Vec<NodeUsage>,
    pub pods: Vec<PodUsage>,
    /// When metrics-server took the readings, RFC 3339.
    pub at: Option<String>,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    Nodes,
    Pods,
    All,
}

/// `NodeMetricsList` → each node's usage. Allocatable comes from the nodes themselves.
pub fn parse_nodes(list: &Value, allocatable: &Allocatable) -> Vec<NodeUsage> {
    let mut out: Vec<NodeUsage> = items(list)
        .filter_map(|item| {
            let name = item.pointer("/metadata/name")?.as_str()?.to_string();
            let cpu = item.pointer("/usage/cpu").and_then(Value::as_str).and_then(cpu_millis).unwrap_or(0.0);
            let memory = item.pointer("/usage/memory").and_then(Value::as_str).and_then(bytes).unwrap_or(0);
            let (cpu_allocatable_millis, memory_allocatable_bytes) = allocatable.get(&name).copied().unwrap_or((None, None));
            Some(NodeUsage { name, cpu_millis: cpu, memory_bytes: memory, cpu_allocatable_millis, memory_allocatable_bytes })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// `PodMetricsList` → each pod's usage, the sum of its containers'.
pub fn parse_pods(list: &Value) -> Vec<PodUsage> {
    let mut out: Vec<PodUsage> = items(list)
        .filter_map(|item| {
            let name = item.pointer("/metadata/name")?.as_str()?.to_string();
            let namespace = item.pointer("/metadata/namespace").and_then(Value::as_str).unwrap_or_default().to_string();
            let containers: Vec<ContainerUsage> = item
                .get("containers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    Some(ContainerUsage {
                        name: c.get("name")?.as_str()?.to_string(),
                        cpu_millis: c.pointer("/usage/cpu").and_then(Value::as_str).and_then(cpu_millis).unwrap_or(0.0),
                        memory_bytes: c.pointer("/usage/memory").and_then(Value::as_str).and_then(bytes).unwrap_or(0),
                    })
                })
                .collect();
            Some(PodUsage {
                namespace,
                name,
                cpu_millis: containers.iter().map(|c| c.cpu_millis).sum(),
                memory_bytes: containers.iter().map(|c| c.memory_bytes).sum(),
                containers,
            })
        })
        .collect();
    out.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    out
}

/// Each node's allocatable CPU (millicores) and memory (bytes), by node name.
pub type Allocatable = HashMap<String, (Option<f64>, Option<u64>)>;

/// `kubectl get nodes -o json` → what each node offers pods.
pub fn parse_allocatable(list: &Value) -> Allocatable {
    items(list)
        .filter_map(|item| {
            let name = item.pointer("/metadata/name")?.as_str()?.to_string();
            let cpu = item.pointer("/status/allocatable/cpu").and_then(Value::as_str).and_then(cpu_millis);
            let memory = item.pointer("/status/allocatable/memory").and_then(Value::as_str).and_then(bytes);
            Some((name, (cpu, memory)))
        })
        .collect()
}

fn items(list: &Value) -> impl Iterator<Item = &Value> {
    list.get("items").and_then(Value::as_array).into_iter().flatten()
}

/// The newest reading's time in a metrics list.
fn newest(list: &Value) -> Option<String> {
    items(list).filter_map(|i| i.get("timestamp").and_then(Value::as_str)).max().map(str::to_string)
}

/// Why the metrics API didn't answer, in a sentence, when kubectl's error says it isn't there or
/// isn't ready. Other errors (no access, no cluster) stay errors.
pub fn unavailable(error: &str) -> Option<String> {
    let e = error.to_lowercase();
    if e.contains("could not find the requested resource") || e.contains("notfound") || e.contains("404") {
        return Some("The cluster doesn't serve the metrics API, which needs metrics-server.".into());
    }
    if e.contains("serviceunavailable") || e.contains("unable to handle the request") || e.contains("503") || e.contains("no metrics known") {
        return Some("metrics-server isn't answering yet. Its first readings take about a minute.".into());
    }
    None
}

/// Allocatable changes only when a node does, so it's read once a minute per context at most.
static ALLOCATABLE: Mutex<Vec<(String, Instant, Allocatable)>> = Mutex::new(Vec::new());
const ALLOCATABLE_TTL: Duration = Duration::from_secs(60);

async fn allocatable(k: &Kubectl) -> Allocatable {
    if let Some((.., found)) = ALLOCATABLE.lock_safe().iter().find(|(ctx, at, _)| *ctx == k.context && at.elapsed() < ALLOCATABLE_TTL) {
        return found.clone();
    }
    let read = match k.run(args(["get", "nodes", "-o", "json"]), QUERY_TIMEOUT).await.ok().and_then(|out| serde_json::from_str::<Value>(&out).ok()) {
        Some(list) => parse_allocatable(&list),
        None => return HashMap::new(),
    };
    let mut cache = ALLOCATABLE.lock_safe();
    cache.retain(|(ctx, ..)| *ctx != k.context);
    cache.push((k.context.clone(), Instant::now(), read.clone()));
    read
}

async fn raw(k: &Kubectl, path: &str) -> Result<Value, EngineError> {
    let out = k.capture(vec!["get".into(), "--raw".into(), path.into()], QUERY_TIMEOUT).await?;
    if !out.success {
        return Err(kube_error(&out.stderr, &out.stdout));
    }
    serde_json::from_str(&out.stdout).map_err(|e| EngineError::Io(format!("The metrics API's answer wasn't JSON: {e}")))
}

/// What nodes and pods use now: every node's, and every pod's in `namespace` (or in all).
pub async fn read(k: &Kubectl, namespace: Option<&str>, scope: Scope) -> EngineResult<Metrics> {
    let pods_path = match namespace {
        Some(ns) => format!("/apis/metrics.k8s.io/v1beta1/namespaces/{}/pods", operand(ns, "namespace")?),
        None => "/apis/metrics.k8s.io/v1beta1/pods".to_string(),
    };
    let want_nodes = matches!(scope, Scope::Nodes | Scope::All);
    let want_pods = matches!(scope, Scope::Pods | Scope::All);
    let nodes = async {
        if !want_nodes {
            return Ok(None);
        }
        let (list, alloc) = tokio::join!(raw(k, "/apis/metrics.k8s.io/v1beta1/nodes"), allocatable(k));
        list.map(|l| Some((l, alloc)))
    };
    let pods = async { if want_pods { raw(k, &pods_path).await.map(Some) } else { Ok(None) } };
    let (nodes, pods) = tokio::join!(nodes, pods);
    let not_served = |e: EngineError| -> EngineResult<Metrics> {
        match unavailable(&format!("{e} {}", e.detail().unwrap_or_default())) {
            Some(reason) => Ok(Metrics { available: false, reason: Some(reason), nodes: Vec::new(), pods: Vec::new(), at: None }),
            None => Err(e),
        }
    };
    let nodes = match nodes {
        Ok(nodes) => nodes,
        Err(e) => return not_served(e),
    };
    let pods = match pods {
        Ok(pods) => pods,
        Err(e) => return not_served(e),
    };
    let mut metrics = Metrics { available: true, reason: None, nodes: Vec::new(), pods: Vec::new(), at: None };
    if let Some((list, alloc)) = &nodes {
        metrics.nodes = parse_nodes(list, alloc);
        metrics.at = newest(list);
    }
    if let Some(list) = &pods {
        metrics.pods = parse_pods(list);
        metrics.at = metrics.at.take().max(newest(list));
    }
    Ok(metrics)
}

// ───────────── metrics-server ─────────────

pub const METRICS_SERVER_VERSION: &str = "v0.9.2";
pub(crate) const IMAGE: &str = "registry.k8s.io/metrics-server/metrics-server:v0.9.2@sha256:4d9d1c00911c693b5c17f5306c76955822a9c4b822ae6e8d37ff6829b5eadbd1";
const MANAGED_BY: &str = "app.kubernetes.io/managed-by: quayside";

/// metrics-server's own manifest (its release's `components.yaml`) with k3s's tolerations and
/// requests, every object labeled as Quayside's.
pub fn manifest() -> String {
    let labels = format!("    k8s-app: metrics-server\n    {MANAGED_BY}\n");
    let docs = [
        format!("apiVersion: v1\nkind: ServiceAccount\nmetadata:\n  name: metrics-server\n  namespace: kube-system\n  labels:\n{labels}"),
        format!(
            "apiVersion: rbac.authorization.k8s.io/v1\nkind: ClusterRole\nmetadata:\n  name: system:aggregated-metrics-reader\n  labels:\n{labels}    rbac.authorization.k8s.io/aggregate-to-admin: \"true\"\n    rbac.authorization.k8s.io/aggregate-to-edit: \"true\"\n    rbac.authorization.k8s.io/aggregate-to-view: \"true\"\nrules:\n- apiGroups: [\"metrics.k8s.io\"]\n  resources: [\"pods\", \"nodes\"]\n  verbs: [\"get\", \"list\", \"watch\"]\n"
        ),
        format!(
            "apiVersion: rbac.authorization.k8s.io/v1\nkind: ClusterRole\nmetadata:\n  name: system:metrics-server\n  labels:\n{labels}rules:\n- apiGroups: [\"\"]\n  resources: [\"nodes/metrics\"]\n  verbs: [\"get\"]\n- apiGroups: [\"\"]\n  resources: [\"pods\", \"nodes\"]\n  verbs: [\"get\", \"list\", \"watch\"]\n"
        ),
        format!(
            "apiVersion: rbac.authorization.k8s.io/v1\nkind: RoleBinding\nmetadata:\n  name: metrics-server-auth-reader\n  namespace: kube-system\n  labels:\n{labels}roleRef:\n  apiGroup: rbac.authorization.k8s.io\n  kind: Role\n  name: extension-apiserver-authentication-reader\nsubjects:\n- kind: ServiceAccount\n  name: metrics-server\n  namespace: kube-system\n"
        ),
        format!(
            "apiVersion: rbac.authorization.k8s.io/v1\nkind: ClusterRoleBinding\nmetadata:\n  name: metrics-server:system:auth-delegator\n  labels:\n{labels}roleRef:\n  apiGroup: rbac.authorization.k8s.io\n  kind: ClusterRole\n  name: system:auth-delegator\nsubjects:\n- kind: ServiceAccount\n  name: metrics-server\n  namespace: kube-system\n"
        ),
        format!(
            "apiVersion: rbac.authorization.k8s.io/v1\nkind: ClusterRoleBinding\nmetadata:\n  name: system:metrics-server\n  labels:\n{labels}roleRef:\n  apiGroup: rbac.authorization.k8s.io\n  kind: ClusterRole\n  name: system:metrics-server\nsubjects:\n- kind: ServiceAccount\n  name: metrics-server\n  namespace: kube-system\n"
        ),
        format!(
            "apiVersion: v1\nkind: Service\nmetadata:\n  name: metrics-server\n  namespace: kube-system\n  labels:\n{labels}spec:\n  ports:\n  - name: https\n    port: 443\n    protocol: TCP\n    targetPort: https\n    appProtocol: https\n  selector:\n    k8s-app: metrics-server\n"
        ),
        format!(
            "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: metrics-server\n  namespace: kube-system\n  labels:\n{labels}spec:\n  revisionHistoryLimit: 0\n  selector:\n    matchLabels:\n      k8s-app: metrics-server\n  strategy:\n    rollingUpdate:\n      maxUnavailable: 1\n  template:\n    metadata:\n      labels:\n        k8s-app: metrics-server\n    spec:\n      priorityClassName: system-node-critical\n      serviceAccountName: metrics-server\n      tolerations:\n      - key: CriticalAddonsOnly\n        operator: Exists\n      - key: node-role.kubernetes.io/control-plane\n        operator: Exists\n        effect: NoSchedule\n      nodeSelector:\n        kubernetes.io/os: linux\n      volumes:\n      - name: tmp-dir\n        emptyDir: {{}}\n      containers:\n      - name: metrics-server\n        image: {IMAGE}\n        imagePullPolicy: IfNotPresent\n        args:\n        - --cert-dir=/tmp\n        - --secure-port=10250\n        - --kubelet-preferred-address-types=InternalIP,ExternalIP,Hostname\n        - --kubelet-use-node-status-port\n        - --metric-resolution=15s\n        ports:\n        - name: https\n          containerPort: 10250\n          protocol: TCP\n        readinessProbe:\n          httpGet:\n            path: /readyz\n            port: https\n            scheme: HTTPS\n          periodSeconds: 2\n          failureThreshold: 3\n        livenessProbe:\n          httpGet:\n            path: /livez\n            port: https\n            scheme: HTTPS\n          initialDelaySeconds: 60\n          periodSeconds: 10\n        resources:\n          requests:\n            cpu: 100m\n            memory: 70Mi\n        securityContext:\n          readOnlyRootFilesystem: true\n          runAsNonRoot: true\n          runAsUser: 1000\n          allowPrivilegeEscalation: false\n          capabilities:\n            drop: [\"ALL\"]\n          seccompProfile:\n            type: RuntimeDefault\n        volumeMounts:\n        - name: tmp-dir\n          mountPath: /tmp\n"
        ),
        format!(
            "apiVersion: apiregistration.k8s.io/v1\nkind: APIService\nmetadata:\n  name: v1beta1.metrics.k8s.io\n  labels:\n{labels}spec:\n  group: metrics.k8s.io\n  version: v1beta1\n  groupPriorityMinimum: 100\n  versionPriority: 100\n  insecureSkipTLSVerify: true\n  service:\n    name: metrics-server\n    namespace: kube-system\n"
        ),
    ];
    docs.join("---\n")
}

/// Who runs metrics-server in a cluster.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Server {
    /// None runs.
    Missing,
    /// The one Quayside applied.
    Quayside,
    /// One someone else installed, which Quayside leaves alone.
    Other,
}

/// From `kubectl get deployment metrics-server -n kube-system -o json --ignore-not-found`.
pub fn server_of(deployment: &str) -> Server {
    match serde_json::from_str::<Value>(deployment.trim()) {
        Ok(v) if v.get("kind").and_then(Value::as_str) == Some("Deployment") => {
            if v.pointer("/metadata/labels/app.kubernetes.io~1managed-by").and_then(Value::as_str) == Some("quayside") {
                Server::Quayside
            } else {
                Server::Other
            }
        }
        _ => Server::Missing,
    }
}

pub async fn server(k: &Kubectl) -> EngineResult<Server> {
    let out = k.run(args(["get", "deployment", "metrics-server", "-n", "kube-system", "-o", "json", "--ignore-not-found"]), QUERY_TIMEOUT).await?;
    Ok(server_of(&out))
}

/// Applies Quayside's metrics-server and waits for the metrics API to answer.
pub async fn turn_on(k: &Kubectl, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if server(k).await? == Server::Other {
        log("metrics-server is already running in the cluster, installed outside Quayside".into());
        return Ok(());
    }
    log(format!("Applying metrics-server {METRICS_SERVER_VERSION} in kube-system…"));
    let out = cli::run_with_input(&k.exe, &k.argv(args(["apply", "-f", "-"])), manifest().as_bytes(), ACTION_TIMEOUT).await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    log("Waiting for its first readings…".into());
    let started = Instant::now();
    loop {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if let Ok(m) = read(k, None, Scope::Nodes).await
            && m.available
            && !m.nodes.is_empty()
        {
            log(format!("metrics.k8s.io answers, with readings for {} node{}", m.nodes.len(), if m.nodes.len() == 1 { "" } else { "s" }));
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(180) {
            return Err(EngineError::Command {
                message: "metrics-server started but the metrics API didn't answer within 3 minutes.".into(),
                detail: Some("kubectl -n kube-system describe deployment metrics-server shows why.".into()),
            });
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// Deletes the metrics-server Quayside applied. One installed some other way is left alone.
pub async fn turn_off(k: &Kubectl, log: Log<'_>) -> EngineResult<()> {
    if server(k).await? == Server::Other {
        return Err(EngineError::InvalidInput("The metrics-server in this cluster wasn't installed by Quayside, so Quayside leaves it alone.".into()));
    }
    let out =
        cli::run_with_input(&k.exe, &k.argv(args(["delete", "--ignore-not-found", "--wait=false", "-f", "-"])), manifest().as_bytes(), ACTION_TIMEOUT).await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    Ok(())
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub async fn kube_metrics(context: String, namespace: Option<String>, scope: Scope) -> EngineResult<Metrics> {
    read(&Kubectl::new(&context)?, namespace.as_deref(), scope).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quantities_read_as_kubernetes_writes_them() {
        assert_eq!(cpu_millis("250m"), Some(250.0));
        assert_eq!(cpu_millis("2"), Some(2000.0));
        assert_eq!(cpu_millis("0.5"), Some(500.0));
        assert!((cpu_millis("123456789n").unwrap() - 123.456789).abs() < 1e-9);
        assert!((cpu_millis("1500u").unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(cpu_millis(""), None);
        assert_eq!(cpu_millis("-1"), None);
        assert_eq!(cpu_millis("lots"), None);
        assert_eq!(bytes("123456Ki"), Some(126_418_944));
        assert_eq!(bytes("1Gi"), Some(1 << 30));
        assert_eq!(bytes("100M"), Some(100_000_000));
        assert_eq!(bytes("1e3"), Some(1000));
        assert_eq!(bytes("2048"), Some(2048));
        assert_eq!(bytes("1500m"), Some(2), "a thousandth of a byte, rounded");
        assert_eq!(bytes("Gi"), None);
    }

    #[test]
    fn readings_add_up_per_pod_and_carry_each_nodes_share() {
        let nodes = json!({ "kind": "NodeMetricsList", "items": [
            { "metadata": { "name": "k3d-quayside-server-0" }, "timestamp": "2026-12-28T10:00:05Z", "window": "20.04s", "usage": { "cpu": "187654321n", "memory": "1048576Ki" } },
            { "metadata": { "name": "k3d-quayside-agent-0" }, "timestamp": "2026-12-28T10:00:07Z", "window": "20.04s", "usage": { "cpu": "54321000n", "memory": "524288Ki" } },
        ] });
        let alloc = parse_allocatable(
            &json!({ "items": [{ "metadata": { "name": "k3d-quayside-server-0" }, "status": { "allocatable": { "cpu": "8", "memory": "16318412Ki" } } }] }),
        );
        let parsed = parse_nodes(&nodes, &alloc);
        assert_eq!(parsed.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["k3d-quayside-agent-0", "k3d-quayside-server-0"]);
        let server = &parsed[1];
        assert!((server.cpu_millis - 187.654321).abs() < 1e-6);
        assert_eq!((server.memory_bytes, server.cpu_allocatable_millis, server.memory_allocatable_bytes), (1 << 30, Some(8000.0), Some(16_710_053_888)));
        assert_eq!(parsed[0].cpu_allocatable_millis, None, "a node the list didn't have");
        assert_eq!(newest(&nodes).as_deref(), Some("2026-12-28T10:00:07Z"));

        let pods = json!({ "items": [
            { "metadata": { "name": "web-7d9f8c6b5-x2k4q", "namespace": "shop" }, "containers": [
                { "name": "web", "usage": { "cpu": "3m", "memory": "12Mi" } },
                { "name": "metrics", "usage": { "cpu": "1m", "memory": "8Mi" } },
            ] },
            { "metadata": { "name": "api-1", "namespace": "payments" }, "containers": [{ "name": "api", "usage": { "cpu": "0", "memory": "0" } }] },
        ] });
        let parsed = parse_pods(&pods);
        assert_eq!((parsed[0].namespace.as_str(), parsed[1].name.as_str()), ("payments", "web-7d9f8c6b5-x2k4q"));
        assert_eq!((parsed[1].cpu_millis, parsed[1].memory_bytes, parsed[1].containers.len()), (4.0, 20 << 20, 2));
    }

    #[test]
    fn a_cluster_without_metrics_server_says_so_rather_than_failing() {
        assert!(unavailable("Error from server (NotFound): the server could not find the requested resource").unwrap().contains("metrics-server"));
        assert!(
            unavailable("Error from server (ServiceUnavailable): the server is currently unable to handle the request").unwrap().contains("about a minute")
        );
        assert_eq!(unavailable("Error from server (Forbidden): nodes.metrics.k8s.io is forbidden"), None, "a denial stays an error");
        assert_eq!(unavailable("Unable to connect to the server: dial tcp 127.0.0.1:6443"), None);
    }

    #[test]
    fn quaysides_metrics_server_is_labeled_and_pinned() {
        let text = manifest();
        let docs: Vec<Value> = text.split("---\n").map(|d| oneyaml::from_str(d).unwrap()).collect();
        assert_eq!(docs.len(), 9);
        for d in &docs {
            assert_eq!(d.pointer("/metadata/labels/app.kubernetes.io~1managed-by").and_then(Value::as_str), Some("quayside"), "{d}");
        }
        let deployment = docs.iter().find(|d| d["kind"] == "Deployment").unwrap();
        assert_eq!(deployment.pointer("/spec/template/spec/containers/0/image").and_then(Value::as_str), Some(IMAGE));
        assert!(IMAGE.contains("@sha256:"));
        let tolerations = deployment.pointer("/spec/template/spec/tolerations").and_then(Value::as_array).unwrap();
        assert!(tolerations.iter().any(|t| t["key"] == "node-role.kubernetes.io/control-plane"));
        assert!(docs.iter().any(|d| d["kind"] == "APIService" && d.pointer("/spec/service/name") == Some(&json!("metrics-server"))));
    }

    #[test]
    fn quayside_turns_off_only_its_own_metrics_server() {
        assert_eq!(server_of(""), Server::Missing);
        assert_eq!(server_of(r#"{"kind":"Deployment","metadata":{"labels":{"app.kubernetes.io/managed-by":"quayside"}}}"#), Server::Quayside);
        assert_eq!(server_of(r#"{"kind":"Deployment","metadata":{"labels":{"app.kubernetes.io/managed-by":"Helm"}}}"#), Server::Other);
    }
}
