//! The Kubernetes app provider (docs/app-model.md#kubernetes): `kubectl` from PATH, against a
//! context the user picks. Discovery is two calls (the objects, and Warning events), mapped onto the
//! app model by `map`; actions, logs, terminals and port-forwards are in `actions`.

pub mod actions;
pub mod browse;
pub mod cluster;
pub mod convert;
pub mod helm;
pub mod k3d;
pub mod map;
pub mod metrics;
pub mod objects;
pub mod reach;
#[cfg(test)]
mod tests;
pub mod versions;
pub mod watch;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use crate::{
    appmodel::AppModel,
    engine::{
        QUERY_TIMEOUT,
        cli::{self, Captured, operand},
        error::{EngineError, EngineResult},
    },
    state::AppState,
};

pub use actions::{Forward, ForwardState, Forwards};

// ───────────── The model's Kubernetes parts ─────────────

/// Where a Kubernetes app lives and what else belongs to it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeInfo {
    /// `k8s/<namespace>/<name>`: how routes and tools name the app, distinct from any Compose app.
    pub id: String,
    pub context: String,
    pub namespace: String,
    /// What grouped its workloads: a label, Helm's release annotation, or `namespace`.
    pub grouped_by: String,
    pub services: Vec<KubeService>,
    pub claims: Vec<KubeClaim>,
    /// Warning events about its objects, newest first.
    pub events: Vec<KubeEvent>,
    pub forwards: Vec<Forward>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeService {
    pub name: String,
    /// ClusterIP, NodePort, LoadBalancer or ExternalName.
    pub kind: String,
    pub cluster_ip: Option<String>,
    pub ports: Vec<KubeServicePort>,
    /// The workloads it selects.
    pub workloads: Vec<String>,
    /// Load balancer addresses.
    pub external: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeServicePort {
    pub name: Option<String>,
    pub port: u16,
    /// The container port it reaches, when Quayside could tell.
    pub target_port: Option<u16>,
    pub node_port: Option<u16>,
    pub protocol: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeClaim {
    pub name: String,
    pub phase: Option<String>,
    pub capacity: Option<String>,
    pub storage_class: Option<String>,
    pub access_modes: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeEvent {
    pub object_kind: String,
    pub object_name: String,
    pub reason: String,
    pub message: String,
    pub count: u32,
    pub last_seen: Option<String>,
    pub warning: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodSummary {
    pub name: String,
    /// Pending, Running, Succeeded, Failed or Unknown.
    pub phase: String,
    /// Long-running containers (mains and sidecars) that are ready, of `containers`.
    pub ready: u32,
    pub containers: u32,
    pub restarts: u32,
    pub node: Option<String>,
    /// Why it's not running, when it isn't: a waiting reason or the scheduler's.
    pub reason: Option<String>,
}

pub fn app_id(namespace: &str, name: &str) -> String {
    format!("k8s/{namespace}/{name}")
}

/// `k8s/<namespace>/<name>` → the namespace and the app's name.
pub fn parse_app_id(id: &str) -> Option<(&str, &str)> {
    let (ns, name) = id.strip_prefix("k8s/")?.split_once('/')?;
    (!ns.is_empty() && !name.is_empty()).then_some((ns, name))
}

/// A workload's object name: `web`, or `web` for `web (statefulset)` when two kinds share it in an app.
pub fn object_name(workload: &str) -> &str {
    workload.split(" (").next().unwrap_or(workload)
}

// ───────────── kubectl ─────────────

/// kubectl from PATH, like a terminal would use, or else the copy Quayside downloaded on request.
pub fn locate() -> Option<PathBuf> {
    cli::find_executable("kubectl", &[]).or_else(|| TOOLS.get().map(|dir| dir.join(crate::security::exe_name("kubectl"))).filter(|p| p.is_file()))
}

static TOOLS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Where Quayside's own kubectl goes, beside its docker CLI.
pub fn set_tools_dir(dir: PathBuf) {
    let _ = TOOLS.set(dir);
}

pub fn not_set_up() -> EngineError {
    EngineError::Unsupported("Kubernetes isn't set up: Quayside needs kubectl and a context to use. Settings > Kubernetes can get kubectl and run a cluster.".into())
}

#[derive(Clone, Debug)]
pub struct Kubectl {
    pub exe: PathBuf,
    pub context: String,
    /// Flags before every command (tests point `--kubeconfig` at their own cluster).
    pub global: Vec<String>,
}

impl Kubectl {
    pub fn new(context: &str) -> EngineResult<Kubectl> {
        let exe = locate().ok_or_else(not_set_up)?;
        Ok(Kubectl { exe, context: operand(context, "context")?, global: Vec::new() })
    }

    pub fn argv<I: IntoIterator<Item = String>>(&self, rest: I) -> Vec<String> {
        let mut args = self.global.clone();
        args.extend(["--context".to_string(), self.context.clone()]);
        args.extend(rest);
        args
    }

    pub async fn capture<I: IntoIterator<Item = String>>(&self, rest: I, timeout: Duration) -> EngineResult<Captured> {
        match cli::capture(&self.exe, &self.argv(rest), timeout).await {
            // A question kubectl can't get an answer to in that long has no cluster answering it.
            Err(EngineError::Timeout(seconds)) if timeout <= QUERY_TIMEOUT => {
                Err(EngineError::unreachable(reach::Reach::timeout(), format!("kubectl didn't finish within {seconds} seconds.")))
            }
            other => other,
        }
    }

    pub async fn run<I: IntoIterator<Item = String>>(&self, rest: I, timeout: Duration) -> EngineResult<String> {
        let out = self.capture(rest, timeout).await?;
        if out.success { Ok(out.stdout) } else { Err(kube_error(&out.stderr, &out.stdout)) }
    }
}

pub(crate) fn args<const N: usize>(parts: [&str; N]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// `Error from server (Forbidden): pods is forbidden: User …` → what the API server said, as it said
/// it, so an RBAC denial reads as one.
fn clean_line(line: &str) -> String {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("Error from server") {
        let rest = rest.trim_start();
        return match rest.strip_prefix('(').and_then(|r| r.split_once("):")) {
            Some((_, after)) => after.trim(),
            None => rest.trim_start_matches(':').trim(),
        }
        .to_string();
    }
    capitalize(line.strip_prefix("error:").or_else(|| line.strip_prefix("Error:")).unwrap_or(line).trim())
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// klog's `E1220 11:02:03.456789 …` lines, which kubectl prints before the error it ends with.
fn is_klog(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() > 5 && matches!(b[0], b'I' | b'W' | b'E') && b[1..5].iter().all(u8::is_ascii_digit)
}

/// kubectl's error, readable: the first meaningful line, everything in the detail. `Warning:`
/// lines are left out unless they're all kubectl printed. When it couldn't reach the cluster at
/// all, the message says why in a sentence and kubectl's words stay in the detail.
pub fn kube_error(stderr: &str, stdout: &str) -> EngineError {
    let lines: Vec<&str> = stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty()).collect();
    let errors: Vec<&str> = lines.iter().copied().filter(|l| !l.starts_with("Warning:")).collect();
    let all = if errors.is_empty() { lines } else { errors };
    if let Some(reach) = reach::classify(&all.join("\n")) {
        let said: Vec<&str> = all.iter().copied().filter(|l| !is_klog(l)).collect();
        return EngineError::unreachable(reach, if said.is_empty() { all.join("\n") } else { said.join("\n") });
    }
    let first = all.iter().find(|l| !is_klog(l)).or(all.first());
    let Some(first) = first else {
        return EngineError::Command { message: "kubectl reported an error without details.".into(), detail: None };
    };
    EngineError::Command { message: clean_line(first), detail: (all.len() > 1).then(|| all.join("\n")) }
}

/// The denials in a partly successful `kubectl get`, each as the API server said it.
pub fn denials(stderr: &str) -> Vec<String> {
    stderr.lines().filter(|l| l.contains("(Forbidden)") || l.contains(" is forbidden: ")).map(clean_line).collect()
}

// ───────────── Settings ─────────────

/// The context and namespace the Apps page shows, saved as `kube.json`.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub context: Option<String>,
    /// One namespace, or every namespace when unset.
    pub namespace: Option<String>,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("kube.json")
}

pub fn settings(data_dir: &Path) -> Settings {
    crate::persist::load_json(&settings_path(data_dir)).unwrap_or_default()
}

// ───────────── Contexts ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeContext {
    pub name: String,
    pub cluster: Option<String>,
    /// The API server's address.
    pub server: Option<String>,
    /// The namespace kubectl uses for it by default.
    pub namespace: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KubeStatus {
    /// Where kubectl is, when it's on PATH.
    pub kubectl: Option<String>,
    pub version: Option<String>,
    pub contexts: Vec<KubeContext>,
    /// kubectl's own current context.
    pub current: Option<String>,
    /// The context Quayside shows, once picked.
    pub context: Option<String>,
    pub namespace: Option<String>,
    /// Why Kubernetes isn't set up, in a sentence.
    pub problem: Option<String>,
}

/// `kubectl config view -o json` → the contexts and kubectl's current one. Credentials aren't read.
pub fn parse_config(config: &Value) -> (Vec<KubeContext>, Option<String>) {
    let str_at = |v: &Value, p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
    let clusters = config.get("clusters").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut contexts: Vec<KubeContext> = config
        .get("contexts")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    let name = str_at(c, "/name")?;
                    let cluster = str_at(c, "/context/cluster");
                    let server = cluster
                        .as_deref()
                        .and_then(|cl| clusters.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(cl)))
                        .and_then(|x| str_at(x, "/cluster/server"));
                    Some(KubeContext { name, cluster, server, namespace: str_at(c, "/context/namespace") })
                })
                .collect()
        })
        .unwrap_or_default();
    contexts.sort_by(|a, b| a.name.cmp(&b.name));
    let current = str_at(config, "/current-context").filter(|c| !c.is_empty());
    (contexts, current)
}

pub async fn status(data_dir: &Path) -> KubeStatus {
    let saved = settings(data_dir);
    let mut status =
        KubeStatus { kubectl: None, version: None, contexts: Vec::new(), current: None, context: None, namespace: saved.namespace.clone(), problem: None };
    let Some(exe) = locate() else {
        status.problem = Some("Quayside works with Kubernetes through kubectl, and it isn't on PATH.".into());
        return status;
    };
    status.kubectl = Some(exe.display().to_string());
    let version = cli::capture(&exe, &args(["version", "--client", "-o", "json"]), Duration::from_secs(10)).await;
    status.version = version
        .ok()
        .and_then(|o| serde_json::from_str::<Value>(&o.stdout).ok())
        .and_then(|v| v.pointer("/clientVersion/gitVersion").and_then(Value::as_str).map(str::to_string));
    match cli::capture(&exe, &args(["config", "view", "-o", "json"]), Duration::from_secs(10)).await {
        Ok(out) if out.success => {
            let config: Value = serde_json::from_str(&out.stdout).unwrap_or(Value::Null);
            (status.contexts, status.current) = parse_config(&config);
        }
        Ok(out) => status.problem = Some(format!("kubectl couldn't read its configuration: {}", kube_error(&out.stderr, &out.stdout))),
        Err(e) => status.problem = Some(format!("kubectl couldn't read its configuration: {e}")),
    }
    if status.problem.is_none() && status.contexts.is_empty() {
        status.problem = Some("kubectl has no contexts yet, so there's no cluster to show.".into());
    }
    status.context = saved.context.filter(|c| status.contexts.iter().any(|x| &x.name == c));
    status
}

// ───────────── Discovery ─────────────

/// Every kind discovery reads, in one call.
pub const KINDS: &str = "deployments.apps,statefulsets.apps,daemonsets.apps,replicasets.apps,jobs.batch,pods,services,persistentvolumeclaims";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct KubeApps {
    pub context: String,
    pub namespace: Option<String>,
    pub apps: Vec<AppModel>,
    /// What the account isn't allowed to list, as the API server said it.
    pub warnings: Vec<String>,
}

fn scope(namespace: Option<&str>) -> EngineResult<Vec<String>> {
    Ok(match namespace {
        Some(ns) => vec!["-n".into(), operand(ns, "namespace")?],
        None => vec!["--all-namespaces".into()],
    })
}

/// A `kubectl get -o json` that may have been partly denied: what it listed, and the denials.
fn listed(out: &Captured) -> EngineResult<(Value, Vec<String>)> {
    match serde_json::from_str::<Value>(&out.stdout) {
        Ok(v) if v.get("items").is_some() => Ok((v, denials(&out.stderr))),
        _ if !out.success => Err(kube_error(&out.stderr, &out.stdout)),
        _ => Err(EngineError::Io("kubectl's output wasn't the JSON Quayside expected.".into())),
    }
}

/// Every app in one namespace, or in every namespace but the cluster's own.
pub async fn discover(k: &Kubectl, namespace: Option<&str>, forwards: &[Forward]) -> EngineResult<KubeApps> {
    let scope = scope(namespace)?;
    let get = |what: Vec<String>| {
        let mut rest = vec!["get".to_string()];
        rest.extend(what);
        rest.extend(["-o".into(), "json".into()]);
        rest.extend(scope.clone());
        k.capture(rest, QUERY_TIMEOUT)
    };
    let (objects, events) = tokio::join!(get(vec![KINDS.into()]), get(vec!["events".into(), "--field-selector".into(), "type=Warning".into()]));
    let (list, mut warnings) = listed(&objects?)?;
    let events = match events.and_then(|e| listed(&e)) {
        Ok((v, denied)) => {
            warnings.extend(denied);
            objects::events_from_list(&v)
        }
        Err(e) => {
            warnings.push(e.to_string());
            Vec::new()
        }
    };
    let forwards: Vec<Forward> = forwards.iter().filter(|f| f.context == k.context).cloned().collect();
    let apps = map::apps(&objects::Objects::from_list(&list), &events, &k.context, &forwards, namespace.is_none());
    Ok(KubeApps { context: k.context.clone(), namespace: namespace.map(str::to_string), apps, warnings })
}

/// The Kubernetes app provider: a kubectl context and the namespace it shows, or every namespace.
/// It meets the Compose provider at the app model rather than at `AppProvider`, whose discovery
/// reads an engine's containers; this one asks the cluster.
pub struct KubernetesProvider {
    pub kubectl: Kubectl,
    pub namespace: Option<String>,
}

impl KubernetesProvider {
    pub async fn discover(&self, forwards: &[Forward]) -> EngineResult<KubeApps> {
        discover(&self.kubectl, self.namespace.as_deref(), forwards).await
    }

    pub async fn act(&self, op: &actions::KubeOp, token: &tokio_util::sync::CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        actions::run(&self.kubectl, op, token, log).await
    }
}

/// The saved context, ready to use, or why Kubernetes isn't set up.
pub fn selected(data_dir: &Path) -> EngineResult<KubernetesProvider> {
    let saved = settings(data_dir);
    let context = saved.context.clone().ok_or_else(not_set_up)?;
    Ok(KubernetesProvider { kubectl: Kubectl::new(&context)?, namespace: saved.namespace })
}

/// One app in the saved context, by its id (`k8s/<namespace>/<name>`).
pub async fn find_app(data_dir: &Path, id: &str, forwards: &[Forward]) -> EngineResult<(Kubectl, AppModel)> {
    let (ns, name) =
        parse_app_id(id).ok_or_else(|| EngineError::InvalidInput(format!("{id} isn't a Kubernetes app id; they look like k8s/<namespace>/<name>.")))?;
    let provider = KubernetesProvider { namespace: Some(ns.to_string()), ..selected(data_dir)? };
    let found = provider.discover(forwards).await?;
    let k = provider.kubectl;
    let app = found
        .apps
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| EngineError::InvalidInput(format!("There's no Kubernetes app {name} in {ns} on {}.", k.context)))?;
    Ok((k, app))
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub async fn kube_status(state: State<'_, AppState>) -> EngineResult<KubeStatus> {
    Ok(status(&state.data_dir()).await)
}

/// Remembers the context and namespace the Apps page shows.
#[crate::telemetry::command]
pub fn kube_select(state: State<'_, AppState>, context: Option<String>, namespace: Option<String>) -> EngineResult<()> {
    let context = context.map(|c| operand(&c, "context")).transpose()?;
    let namespace = namespace.map(|n| operand(&n, "namespace")).transpose()?;
    let path = settings_path(&state.data_dir());
    crate::persist::write_json(&path, &Settings { context, namespace })
        .map_err(|e| EngineError::Io(format!("Quayside couldn't save the Kubernetes context: {e}")))?;
    // Alert rules on Kubernetes apps follow them in this context.
    crate::logalerts::kube_changed();
    Ok(())
}

#[crate::telemetry::command]
pub async fn kube_namespaces(context: String) -> EngineResult<Vec<String>> {
    let k = Kubectl::new(&context)?;
    let out = k.run(args(["get", "namespaces", "-o", "json"]), QUERY_TIMEOUT).await?;
    let v: Value = serde_json::from_str(&out).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut names: Vec<String> = v
        .get("items")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|i| i.pointer("/metadata/name").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    names.sort();
    Ok(names)
}

#[crate::telemetry::command]
pub async fn kube_apps(forwards: State<'_, Forwards>, context: String, namespace: Option<String>) -> EngineResult<KubeApps> {
    let provider = KubernetesProvider { kubectl: Kubectl::new(&context)?, namespace };
    provider.discover(&forwards.list()).await
}
