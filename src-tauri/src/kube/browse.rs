//! The cluster browser: every kind the API server serves (custom resources included), each
//! object's YAML, `describe` and events, editing with a server-side dry run shown as a diff before
//! anything changes, deleting, and Helm releases read from Helm's own Secrets. All through kubectl,
//! against a context.

use std::io::Read;

use serde::Serialize;
use serde_json::Value;

use super::{Kubectl, KubeEvent, args, kube_error, objects};
use crate::{
    ai::fix::{DiffLine, diff},
    engine::{
        ACTION_TIMEOUT, QUERY_TIMEOUT,
        cli::{self, operand},
        error::{EngineError, EngineResult},
    },
};

// ───────────── Kinds ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceKind {
    /// What kubectl takes: `deployments.apps`, or `pods` for the core group.
    pub resource: String,
    pub kind: String,
    pub api_version: String,
    pub namespaced: bool,
    pub short_names: Vec<String>,
    /// Workloads, Network, Config, Storage, Access, Cluster or Custom resources.
    pub category: &'static str,
    pub can_delete: bool,
    pub can_update: bool,
}

const WORKLOADS: &[&str] = &["pods", "deployments", "statefulsets", "daemonsets", "replicasets", "jobs", "cronjobs", "horizontalpodautoscalers", "poddisruptionbudgets"];
const NETWORK: &[&str] = &["services", "endpoints", "endpointslices", "ingresses", "ingressclasses", "networkpolicies"];
const CONFIG: &[&str] = &["configmaps", "secrets", "serviceaccounts", "limitranges", "resourcequotas"];
const STORAGE: &[&str] = &["persistentvolumeclaims", "persistentvolumes", "storageclasses", "volumeattachments", "csidrivers", "csinodes", "csistoragecapacities", "volumeattributesclasses"];
const ACCESS: &[&str] = &["roles", "rolebindings", "clusterroles", "clusterrolebindings"];

/// API groups Kubernetes itself serves; anything else is a custom resource.
fn builtin_group(group: &str) -> bool {
    group.is_empty() || !group.contains('.') || group.ends_with(".k8s.io")
}

fn category(name: &str, group: &str) -> &'static str {
    if !builtin_group(group) {
        return "Custom resources";
    }
    for (list, label) in [(WORKLOADS, "Workloads"), (NETWORK, "Network"), (CONFIG, "Config"), (STORAGE, "Storage"), (ACCESS, "Access")] {
        if list.contains(&name) {
            return label;
        }
    }
    "Cluster"
}

/// `kubectl api-resources -o wide`, read by its header's columns (SHORTNAMES is often empty).
/// Only kinds that can be listed are kept. Output without the expected header is an error, not
/// an empty catalog.
pub fn parse_api_resources(text: &str) -> Result<Vec<ResourceKind>, String> {
    let mut lines = text.lines().skip_while(|l| l.trim().is_empty());
    let Some(header) = lines.next() else { return Ok(Vec::new()) };
    let col = |name: &str| header.find(name);
    let (Some(short), Some(version), Some(namespaced), Some(kind), Some(verbs_at)) =
        (col("SHORTNAMES"), col("APIVERSION"), col("NAMESPACED"), col("KIND"), col("VERBS"))
    else {
        return Err(format!("kubectl listed its API resources in a form Quayside can't read: {}", header.chars().take(200).collect::<String>()));
    };
    let field = |line: &str, from: usize, to: Option<usize>| -> String {
        let end = to.unwrap_or(line.len()).min(line.len());
        line.get(from.min(end)..end).unwrap_or_default().trim().to_string()
    };
    let categories = col("CATEGORIES");
    let mut out: Vec<ResourceKind> = lines
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let name = field(line, 0, Some(short));
            let api_version = field(line, version, Some(namespaced));
            let verbs = field(line, verbs_at, categories);
            let verbs: Vec<&str> = verbs.trim_matches(['[', ']']).split([' ', ',']).filter(|v| !v.is_empty()).collect();
            if name.is_empty() || !verbs.contains(&"list") || !verbs.contains(&"get") {
                return None;
            }
            let group = api_version.rsplit_once('/').map(|(g, _)| g.to_string()).unwrap_or_default();
            Some(ResourceKind {
                resource: if group.is_empty() { name.clone() } else { format!("{name}.{group}") },
                kind: field(line, kind, Some(verbs_at)),
                namespaced: field(line, namespaced, Some(kind)) == "true",
                short_names: field(line, short, Some(version)).split(',').filter(|s| !s.is_empty()).map(str::to_string).collect(),
                category: category(&name, &group),
                can_delete: verbs.contains(&"delete"),
                can_update: verbs.contains(&"update"),
                api_version,
            })
        })
        .collect();
    out.sort_by(|a, b| a.category.cmp(b.category).then(a.kind.cmp(&b.kind)));
    Ok(out)
}

pub async fn kinds(k: &Kubectl) -> EngineResult<Vec<ResourceKind>> {
    // Partial output still lists what it could reach, when one API group is down.
    let out = k.capture(args(["api-resources", "-o", "wide"]), QUERY_TIMEOUT).await?;
    let list = match parse_api_resources(&out.stdout) {
        Ok(list) => list,
        Err(_) if !out.success => Vec::new(),
        Err(message) => return Err(EngineError::Command { message, detail: None }),
    };
    if list.is_empty() && !out.success {
        return Err(kube_error(&out.stderr, &out.stdout));
    }
    Ok(list)
}

// ───────────── Objects ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRow {
    pub name: String,
    pub namespace: Option<String>,
    /// RFC 3339.
    pub created: Option<String>,
    /// A word on how it is: Running, Bound, Ready, Active, Complete…
    pub status: Option<String>,
    /// Whether that word means all's well, for the lamp.
    pub healthy: Option<bool>,
    /// The detail kubectl would show in its own columns: "2/3 ready", "ClusterIP 10.43.0.10".
    pub detail: Option<String>,
}

fn text(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer).and_then(|x| match x {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    })
}

fn number(v: &Value, pointer: &str) -> Option<u64> {
    v.pointer(pointer).and_then(Value::as_u64)
}

/// The status of a condition (`Ready`, `Available`…), when the object reports it.
fn condition(v: &Value, kind: &str) -> Option<bool> {
    v.pointer("/status/conditions")?.as_array()?.iter().find(|c| c.get("type").and_then(Value::as_str) == Some(kind)).and_then(|c| c.get("status")).and_then(Value::as_str).map(|s| s == "True")
}

/// One object as a row: the status and detail kubectl's own table would show, for the kinds whose
/// shape Quayside knows, and the Ready or Available condition for the rest.
pub fn row(item: &Value) -> ObjectRow {
    let kind = text(item, "/kind").unwrap_or_default();
    let mut r = ObjectRow {
        name: text(item, "/metadata/name").unwrap_or_default(),
        namespace: text(item, "/metadata/namespace"),
        created: text(item, "/metadata/creationTimestamp"),
        status: None,
        healthy: None,
        detail: None,
    };
    let ready = |ready: u64, want: u64| (Some(format!("{ready}/{want} ready")), Some(ready >= want));
    match kind.as_str() {
        "Pod" => {
            let phase = text(item, "/status/phase");
            let waiting = item.pointer("/status/containerStatuses").and_then(Value::as_array).and_then(|cs| cs.iter().find_map(|c| text(c, "/state/waiting/reason")));
            r.healthy = Some(matches!(phase.as_deref(), Some("Running" | "Succeeded")) && waiting.is_none());
            r.status = waiting.or(phase);
            let restarts: u64 = item.pointer("/status/containerStatuses").and_then(Value::as_array).map(|cs| cs.iter().filter_map(|c| number(c, "/restartCount")).sum()).unwrap_or(0);
            r.detail = Some(format!("{}{}", text(item, "/spec/nodeName").map(|n| format!("on {n}")).unwrap_or_default(), if restarts > 0 { format!(", {restarts} restarts") } else { String::new() }))
                .filter(|d| !d.is_empty());
        }
        "Deployment" | "StatefulSet" | "ReplicaSet" => {
            let want = number(item, "/spec/replicas").unwrap_or(1);
            let have = number(item, "/status/readyReplicas").unwrap_or(0);
            (r.detail, r.healthy) = ready(have, want);
            r.status = Some(if want == 0 { "Scaled to 0".into() } else if have >= want { "Ready".into() } else { "Progressing".into() });
        }
        "DaemonSet" => {
            let want = number(item, "/status/desiredNumberScheduled").unwrap_or(0);
            let have = number(item, "/status/numberReady").unwrap_or(0);
            (r.detail, r.healthy) = ready(have, want);
            r.status = Some(if have >= want { "Ready".into() } else { "Progressing".into() });
        }
        "Job" => {
            let done = condition(item, "Complete") == Some(true);
            let failed = condition(item, "Failed") == Some(true);
            r.status = Some(if done { "Complete" } else if failed { "Failed" } else { "Running" }.into());
            r.healthy = Some(!failed);
            r.detail = Some(format!("{}/{} succeeded", number(item, "/status/succeeded").unwrap_or(0), number(item, "/spec/completions").unwrap_or(1)));
        }
        "CronJob" => {
            r.status = Some(if item.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true) { "Suspended" } else { "Scheduled" }.into());
            r.detail = text(item, "/spec/schedule");
        }
        "Service" => {
            r.detail = Some(format!("{} {}", text(item, "/spec/type").unwrap_or_else(|| "ClusterIP".into()), text(item, "/spec/clusterIP").unwrap_or_default()).trim().to_string());
        }
        "Node" => {
            let ok = condition(item, "Ready");
            r.status = ok.map(|ok| if ok { "Ready" } else { "NotReady" }.into());
            r.healthy = ok;
            r.detail = text(item, "/status/nodeInfo/kubeletVersion");
        }
        "PersistentVolumeClaim" | "PersistentVolume" | "Namespace" => {
            r.status = text(item, "/status/phase");
            r.healthy = r.status.as_deref().map(|p| matches!(p, "Bound" | "Active" | "Available"));
            r.detail = text(item, "/spec/resources/requests/storage").or_else(|| text(item, "/spec/capacity/storage"));
        }
        "Event" => {
            r.status = text(item, "/type");
            r.healthy = r.status.as_deref().map(|t| t == "Normal");
            r.detail = Some(format!("{}: {}", text(item, "/reason").unwrap_or_default(), text(item, "/message").unwrap_or_default().trim()));
        }
        _ => {
            let ok = condition(item, "Ready").or_else(|| condition(item, "Available")).or_else(|| condition(item, "Established"));
            r.status = ok.map(|ok| if ok { "Ready" } else { "Not ready" }.into());
            r.healthy = ok;
        }
    }
    r
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ObjectList {
    pub rows: Vec<ObjectRow>,
    /// What the account isn't allowed to list, as the API server said it.
    pub warnings: Vec<String>,
}

fn scope(namespace: Option<&str>) -> EngineResult<Vec<String>> {
    Ok(match namespace {
        Some(ns) => vec!["-n".into(), operand(ns, "namespace")?],
        None => vec!["--all-namespaces".into()],
    })
}

pub async fn list(k: &Kubectl, resource: &str, namespace: Option<&str>) -> EngineResult<ObjectList> {
    let mut rest = vec!["get".to_string(), operand(resource, "resource")?, "-o".into(), "json".into()];
    rest.extend(scope(namespace)?);
    let out = k.capture(rest, QUERY_TIMEOUT).await?;
    object_list(&out.stdout, &out.stderr, out.success)
}

/// `kubectl get -o json`'s list. A failed `get` can still print what it reached; then its error
/// is kept as a warning, so a partial list never reads as the whole one.
pub fn object_list(stdout: &str, stderr: &str, success: bool) -> EngineResult<ObjectList> {
    let v: Value = match serde_json::from_str(stdout) {
        Ok(v) => v,
        Err(_) if !success => return Err(kube_error(stderr, stdout)),
        Err(e) => return Err(EngineError::Io(format!("kubectl's output wasn't JSON: {e}"))),
    };
    let Some(items) = v.get("items").and_then(Value::as_array) else {
        return Err(if success { EngineError::Io("kubectl's list had no items in it.".into()) } else { kube_error(stderr, "") });
    };
    let mut rows: Vec<ObjectRow> = items.iter().map(row).collect();
    rows.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    let mut warnings = super::denials(stderr);
    if !success && warnings.is_empty() {
        warnings.push(kube_error(stderr, "").to_string());
    }
    Ok(ObjectList { rows, warnings })
}

fn target(resource: &str, namespace: Option<&str>, name: &str) -> EngineResult<Vec<String>> {
    let mut rest = vec![format!("{}/{}", operand(resource, "resource")?, operand(name, "name")?)];
    if let Some(ns) = namespace {
        rest.extend(["-n".into(), operand(ns, "namespace")?]);
    }
    Ok(rest)
}

/// Drops what the server keeps for itself, so YAML shows what you'd write.
fn tidy(v: &mut Value) {
    if let Some(meta) = v.get_mut("metadata").and_then(Value::as_object_mut) {
        meta.remove("managedFields");
    }
}

/// What `kubectl apply` last applied, kept on the object.
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

/// A Secret's values, replaced by how long each is, unless `reveal`. `kubectl apply` keeps the
/// whole Secret, values and all, in an annotation; that goes too.
fn mask_secret(v: &mut Value) {
    if let Some(annotations) = v.pointer_mut("/metadata/annotations").and_then(Value::as_object_mut)
        && let Some(applied) = annotations.get_mut(LAST_APPLIED)
    {
        let len = applied.as_str().map_or(0, str::len);
        *applied = Value::String(format!("<hidden, {len} bytes>"));
    }
    for key in ["data", "stringData"] {
        if let Some(map) = v.get_mut(key).and_then(Value::as_object_mut) {
            for value in map.values_mut() {
                let len = match value.as_str() {
                    Some(s) if key == "data" => crate::layers::remote::decode_base64(s).map_or(0, |b| b.len()),
                    Some(s) => s.len(),
                    None => 0,
                };
                *value = Value::String(format!("<hidden, {len} bytes>"));
            }
        }
    }
}

fn to_yaml(v: &Value) -> EngineResult<String> {
    oneyaml::to_string(v).map_err(|e| EngineError::Io(e.to_string()))
}

/// The object as YAML. A Secret's values stay hidden unless `reveal`.
pub async fn yaml(k: &Kubectl, resource: &str, namespace: Option<&str>, name: &str, reveal: bool) -> EngineResult<String> {
    let mut rest = vec!["get".to_string()];
    rest.extend(target(resource, namespace, name)?);
    rest.extend(["-o".into(), "json".into()]);
    let mut v: Value = serde_json::from_str(&k.run(rest, QUERY_TIMEOUT).await?).map_err(|e| EngineError::Io(e.to_string()))?;
    tidy(&mut v);
    if v.get("kind").and_then(Value::as_str) == Some("Secret") && !reveal {
        mask_secret(&mut v);
    }
    to_yaml(&v)
}

pub async fn describe(k: &Kubectl, resource: &str, namespace: Option<&str>, name: &str) -> EngineResult<String> {
    let mut rest = vec!["describe".to_string()];
    rest.extend(target(resource, namespace, name)?);
    k.run(rest, QUERY_TIMEOUT).await
}

/// Events about one object, newest first.
pub async fn events(k: &Kubectl, namespace: Option<&str>, kind: &str, name: &str) -> EngineResult<Vec<KubeEvent>> {
    let selector = format!("involvedObject.kind={},involvedObject.name={}", operand(kind, "kind")?, operand(name, "name")?);
    let mut rest = vec!["get".to_string(), "events".into(), "--field-selector".into(), selector, "-o".into(), "json".into()];
    rest.extend(scope(namespace)?);
    let v: Value = serde_json::from_str(&k.run(rest, QUERY_TIMEOUT).await?).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut list: Vec<KubeEvent> = objects::events_from_list(&v).iter().map(super::map::event_view).collect();
    list.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    Ok(list)
}

/// Refuses YAML that still has a Secret's hidden values in it, which would overwrite the real ones.
fn check_edit(yaml: &str) -> EngineResult<()> {
    if yaml.contains("<hidden, ") {
        return Err(EngineError::InvalidInput("The YAML still has hidden Secret values in it. Show the values before editing a Secret.".into()));
    }
    Ok(())
}

/// What replacing the object with `yaml` would change, from a server-side dry run: the server's
/// defaults, validation and admission all apply, and nothing is stored.
pub async fn preview(k: &Kubectl, yaml: &str) -> EngineResult<Vec<DiffLine>> {
    check_edit(yaml)?;
    let mut edited: Value = oneyaml::from_str(yaml).map_err(|e| EngineError::InvalidInput(format!("That isn't valid YAML: {e}")))?;
    let (kind, name) = (text(&edited, "/kind").unwrap_or_default(), text(&edited, "/metadata/name").unwrap_or_default());
    if kind.is_empty() || name.is_empty() {
        return Err(EngineError::InvalidInput("The YAML needs a kind and metadata.name.".into()));
    }
    let namespace = text(&edited, "/metadata/namespace");
    let api = text(&edited, "/apiVersion").unwrap_or_default();
    let resource = match api.rsplit_once('/') {
        Some((group, _)) => format!("{kind}.{group}"),
        None => kind.clone(),
    };
    let mut current = vec!["get".to_string()];
    current.extend(target(&resource, namespace.as_deref(), &name)?);
    current.extend(["-o".into(), "json".into()]);
    let mut before: Value = serde_json::from_str(&k.run(current, QUERY_TIMEOUT).await?).map_err(|e| EngineError::Io(e.to_string()))?;
    tidy(&mut edited);
    let dry = cli::run_with_input(&k.exe, &k.argv(args(["replace", "--dry-run=server", "-o", "json", "-f", "-"])), to_yaml(&edited)?.as_bytes(), ACTION_TIMEOUT)
        .await
        .map_err(|e| match e {
            EngineError::Command { message, detail } => EngineError::Command { message: super::clean_line(&message), detail },
            other => other,
        })?;
    let mut after: Value = serde_json::from_str(&dry).map_err(|e| EngineError::Io(e.to_string()))?;
    for v in [&mut before, &mut after] {
        tidy(v);
        if let Some(meta) = v.get_mut("metadata").and_then(Value::as_object_mut) {
            for noisy in ["resourceVersion", "generation"] {
                meta.remove(noisy);
            }
        }
        if kind == "Secret" {
            mask_secret(v);
        }
    }
    Ok(diff(&to_yaml(&before)?, &to_yaml(&after)?, 3))
}

/// Replaces the object with `yaml`. Its resourceVersion makes the server refuse if the object
/// changed since it was read.
pub async fn replace(k: &Kubectl, yaml: &str) -> EngineResult<String> {
    check_edit(yaml)?;
    cli::run_with_input(&k.exe, &k.argv(args(["replace", "-f", "-"])), yaml.as_bytes(), ACTION_TIMEOUT).await.map(|out| out.trim().to_string())
}

pub async fn delete(k: &Kubectl, resource: &str, namespace: Option<&str>, name: &str) -> EngineResult<String> {
    let mut rest = vec!["delete".to_string()];
    rest.extend(target(resource, namespace, name)?);
    rest.push("--wait=false".into());
    k.run(rest, ACTION_TIMEOUT).await.map(|out| out.trim().to_string())
}

// ───────────── Helm ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HelmRelease {
    pub name: String,
    pub namespace: String,
    pub revision: u32,
    /// deployed, failed, pending-install…
    pub status: String,
    pub chart: Option<String>,
    pub chart_version: Option<String>,
    pub app_version: Option<String>,
    pub updated: Option<String>,
}

/// Helm 3 keeps each revision in a Secret: base64 (Kubernetes) of base64 (Helm) of gzipped JSON.
pub fn decode_release(data: &str) -> Option<Value> {
    let helm = crate::layers::remote::decode_base64(data)?;
    let gz = crate::layers::remote::decode_base64(std::str::from_utf8(&helm).ok()?)?;
    let mut json = String::new();
    flate2::read::GzDecoder::new(gz.as_slice()).read_to_string(&mut json).ok()?;
    serde_json::from_str(&json).ok()
}

/// The latest revision of each release, from Helm's Secrets (`owner=helm`).
pub fn releases(list: &Value) -> Vec<HelmRelease> {
    let mut out: Vec<HelmRelease> = Vec::new();
    for item in list.get("items").and_then(Value::as_array).into_iter().flatten() {
        let label = |k: &str| item.pointer(&format!("/metadata/labels/{k}")).and_then(Value::as_str).map(str::to_string);
        let (Some(name), Some(revision)) = (label("name"), label("version").and_then(|v| v.parse::<u32>().ok())) else { continue };
        let namespace = text(item, "/metadata/namespace").unwrap_or_default();
        if out.iter().any(|r| r.name == name && r.namespace == namespace && r.revision >= revision) {
            continue;
        }
        let release = item.pointer("/data/release").and_then(Value::as_str).and_then(decode_release);
        let r = HelmRelease {
            status: label("status").unwrap_or_default(),
            chart: release.as_ref().and_then(|v| text(v, "/chart/metadata/name")),
            chart_version: release.as_ref().and_then(|v| text(v, "/chart/metadata/version")),
            app_version: release.as_ref().and_then(|v| text(v, "/chart/metadata/appVersion")),
            updated: release.as_ref().and_then(|v| text(v, "/info/last_deployed")).or_else(|| text(item, "/metadata/creationTimestamp")),
            name,
            namespace,
            revision,
        };
        out.retain(|x| !(x.name == r.name && x.namespace == r.namespace));
        out.push(r);
    }
    out.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    out
}

pub async fn helm_releases(k: &Kubectl, namespace: Option<&str>) -> EngineResult<Vec<HelmRelease>> {
    let mut rest = args(["get", "secrets", "-l", "owner=helm", "-o", "json"]);
    rest.extend(scope(namespace)?);
    let v: Value = serde_json::from_str(&k.run(rest, QUERY_TIMEOUT).await?).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok(releases(&v))
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub async fn kube_kinds(context: String) -> EngineResult<Vec<ResourceKind>> {
    kinds(&Kubectl::new(&context)?).await
}

#[crate::telemetry::command]
pub async fn kube_objects(context: String, resource: String, namespace: Option<String>) -> EngineResult<ObjectList> {
    list(&Kubectl::new(&context)?, &resource, namespace.as_deref()).await
}

#[crate::telemetry::command]
pub async fn kube_object_yaml(context: String, resource: String, namespace: Option<String>, name: String, reveal: bool) -> EngineResult<String> {
    yaml(&Kubectl::new(&context)?, &resource, namespace.as_deref(), &name, reveal).await
}

#[crate::telemetry::command]
pub async fn kube_object_describe(context: String, resource: String, namespace: Option<String>, name: String) -> EngineResult<String> {
    describe(&Kubectl::new(&context)?, &resource, namespace.as_deref(), &name).await
}

#[crate::telemetry::command]
pub async fn kube_object_events(context: String, namespace: Option<String>, kind: String, name: String) -> EngineResult<Vec<KubeEvent>> {
    events(&Kubectl::new(&context)?, namespace.as_deref(), &kind, &name).await
}

#[crate::telemetry::command]
pub async fn kube_object_preview(context: String, yaml: String) -> EngineResult<Vec<DiffLine>> {
    preview(&Kubectl::new(&context)?, &yaml).await
}

#[crate::telemetry::command]
pub async fn kube_object_replace(context: String, yaml: String) -> EngineResult<String> {
    replace(&Kubectl::new(&context)?, &yaml).await
}

#[crate::telemetry::command]
pub async fn kube_object_delete(context: String, resource: String, namespace: Option<String>, name: String) -> EngineResult<String> {
    delete(&Kubectl::new(&context)?, &resource, namespace.as_deref(), &name).await
}

#[crate::telemetry::command]
pub async fn kube_helm_releases(context: String, namespace: Option<String>) -> EngineResult<Vec<HelmRelease>> {
    helm_releases(&Kubectl::new(&context)?, namespace.as_deref()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const API_RESOURCES: &str = "NAME                              SHORTNAMES   APIVERSION                        NAMESPACED   KIND                             VERBS                                                        CATEGORIES
bindings                                       v1                                true         Binding                          [create]
configmaps                        cm           v1                                true         ConfigMap                        [create delete deletecollection get list patch update watch]
nodes                             no           v1                                false        Node                             [create delete deletecollection get list patch update watch]
pods                              po           v1                                true         Pod                              [create delete deletecollection get list patch update watch]   all
deployments                       deploy       apps/v1                           true         Deployment                       [create delete deletecollection get list patch update watch]   all
clusterroles                                   rbac.authorization.k8s.io/v1      false        ClusterRole                      [create delete deletecollection get list patch update watch]
helmcharts                                     helm.cattle.io/v1                 true         HelmChart                        [delete deletecollection get list patch create update watch]
";

    #[test]
    fn api_resources_become_kinds_kubectl_can_list() {
        let kinds = parse_api_resources(API_RESOURCES).unwrap();
        let names: Vec<(&str, &str, bool, &str)> = kinds.iter().map(|k| (k.resource.as_str(), k.kind.as_str(), k.namespaced, k.category)).collect();
        assert_eq!(
            names,
            [
                ("clusterroles.rbac.authorization.k8s.io", "ClusterRole", false, "Access"),
                ("nodes", "Node", false, "Cluster"),
                ("configmaps", "ConfigMap", true, "Config"),
                ("helmcharts.helm.cattle.io", "HelmChart", true, "Custom resources"),
                ("deployments.apps", "Deployment", true, "Workloads"),
                ("pods", "Pod", true, "Workloads"),
            ],
            "bindings can't be listed, so they're left out"
        );
        assert_eq!(kinds.iter().find(|k| k.kind == "Pod").unwrap().short_names, ["po"]);
        assert!(kinds.iter().all(|k| k.can_delete && k.can_update));
        // kubectl 1.37 writes verbs with commas and no brackets.
        let newer = "NAME          SHORTNAMES   APIVERSION   NAMESPACED   KIND          VERBS                                CATEGORIES\nbindings                   v1           true         Binding       create                               \nconfigmaps    cm           v1           true         ConfigMap     create,delete,get,list,patch,update   \n";
        assert_eq!(parse_api_resources(newer).unwrap().iter().map(|k| k.kind.as_str()).collect::<Vec<_>>(), ["ConfigMap"]);
    }

    #[test]
    fn api_resources_without_their_header_are_an_error_not_an_empty_catalog() {
        assert_eq!(parse_api_resources("").unwrap(), vec![]);
        assert!(parse_api_resources("Usage:\n  kubectl api-resources [flags] [options]\n").is_err());
        assert!(parse_api_resources("{\"kind\":\"APIResourceList\",\"resources\":[]}").is_err(), "a JSON answer, from a kubectl that changed its default");
    }

    #[test]
    fn a_partial_list_keeps_the_reason_it_stopped() {
        let one = r#"{"items":[{"kind":"Pod","metadata":{"name":"web","namespace":"shop"}}]}"#;
        let list = object_list(one, "", true).unwrap();
        assert_eq!((list.rows.len(), list.warnings.len()), (1, 0));
        let cut = object_list(one, "error: an error on the server (\"\") has prevented the request from succeeding (get pods)", false).unwrap();
        assert_eq!(cut.rows.len(), 1);
        assert!(cut.warnings[0].starts_with("An error on the server"), "{:?}", cut.warnings);
        let denied = object_list(
            one,
            "Error from server (Forbidden): pods is forbidden: User \"dev\" cannot list resource \"pods\" in namespace \"kube-system\"",
            false,
        )
        .unwrap();
        assert_eq!(denied.warnings.len(), 1, "a denial is its own warning, not repeated");
        assert!(object_list("{}", "", true).is_err(), "no items isn't an empty list");
    }

    #[test]
    fn rows_show_what_kubectls_own_table_would() {
        let pod = json!({ "kind": "Pod", "metadata": { "name": "web-1", "namespace": "shop", "creationTimestamp": "2026-12-20T10:00:00Z" }, "spec": { "nodeName": "quayside" },
            "status": { "phase": "Running", "containerStatuses": [{ "restartCount": 2, "state": { "waiting": { "reason": "CrashLoopBackOff" } } }] } });
        let r = row(&pod);
        assert_eq!((r.status.as_deref(), r.healthy, r.detail.as_deref()), (Some("CrashLoopBackOff"), Some(false), Some("on quayside, 2 restarts")));
        let deploy = json!({ "kind": "Deployment", "metadata": { "name": "web" }, "spec": { "replicas": 3 }, "status": { "readyReplicas": 2 } });
        let r = row(&deploy);
        assert_eq!((r.status.as_deref(), r.detail.as_deref(), r.healthy), (Some("Progressing"), Some("2/3 ready"), Some(false)));
        let node = json!({ "kind": "Node", "metadata": { "name": "quayside" }, "status": { "conditions": [{ "type": "Ready", "status": "True" }], "nodeInfo": { "kubeletVersion": "v1.37.4+k3s1" } } });
        assert_eq!(row(&node).status.as_deref(), Some("Ready"));
        let custom = json!({ "kind": "Certificate", "metadata": { "name": "tls" }, "status": { "conditions": [{ "type": "Ready", "status": "False" }] } });
        assert_eq!((row(&custom).status.as_deref(), row(&custom).healthy), (Some("Not ready"), Some(false)));
    }

    #[test]
    fn secret_values_stay_hidden_and_cant_be_written_back() {
        let mut s = json!({ "kind": "Secret", "data": { "password": "aHVudGVyMg==" }, "metadata": { "managedFields": [{}] } });
        tidy(&mut s);
        mask_secret(&mut s);
        assert_eq!(s["data"]["password"], "<hidden, 7 bytes>");
        assert!(s["metadata"].get("managedFields").is_none());
        assert!(check_edit(&to_yaml(&s).unwrap()).is_err());

        let applied = r#"{"apiVersion":"v1","data":{"password":"aHVudGVyMg=="},"kind":"Secret"}"#;
        let mut s = json!({ "kind": "Secret", "metadata": { "annotations": { (LAST_APPLIED): applied, "team": "shop" } } });
        mask_secret(&mut s);
        let shown = to_yaml(&s).unwrap();
        assert!(!shown.contains("aHVudGVyMg"), "{shown}");
        assert_eq!(s["metadata"]["annotations"]["team"], "shop");
        assert!(check_edit(&shown).is_err());
    }

    #[test]
    fn helm_releases_come_from_their_latest_secret() {
        use std::io::Write;
        let release = json!({ "chart": { "metadata": { "name": "redis", "version": "21.2.0", "appVersion": "8.0.2" } }, "info": { "last_deployed": "2026-12-20T09:00:00Z" } });
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(release.to_string().as_bytes()).unwrap();
        let b64 = |bytes: &[u8]| {
            const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for chunk in bytes.chunks(3) {
                let n = chunk.iter().fold(0u32, |acc, b| (acc << 8) | *b as u32) << (8 * (3 - chunk.len()));
                for i in 0..4 {
                    out.push(if i <= chunk.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
                }
            }
            out
        };
        let data = b64(b64(&gz.finish().unwrap()).as_bytes());
        let secret = |version: &str, status: &str| json!({ "metadata": { "namespace": "cache", "labels": { "name": "redis", "version": version, "status": status, "owner": "helm" } }, "data": { "release": data } });
        let list = json!({ "items": [secret("1", "superseded"), secret("2", "deployed")] });
        let found = releases(&list);
        assert_eq!(found.len(), 1);
        let r = &found[0];
        assert_eq!((r.name.as_str(), r.revision, r.status.as_str()), ("redis", 2, "deployed"));
        assert_eq!((r.chart.as_deref(), r.chart_version.as_deref(), r.app_version.as_deref()), (Some("redis"), Some("21.2.0"), Some("8.0.2")));
        assert_eq!(r.updated.as_deref(), Some("2026-12-20T09:00:00Z"));
    }

    /// The browser against a throwaway cluster (the same variables as kube::tests::live): kinds,
    /// a ConfigMap listed, shown, previewed and changed, a Secret whose values stay hidden, and
    /// deleting. Works in a namespace of its own and deletes it.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a throwaway cluster: QUAYSIDE_TEST_KUBECTL, QUAYSIDE_TEST_KUBECONFIG and QUAYSIDE_TEST_CONTEXT"]
    async fn live_browse() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let k = Kubectl { exe: var("QUAYSIDE_TEST_KUBECTL").into(), context: var("QUAYSIDE_TEST_CONTEXT"), global: vec!["--kubeconfig".into(), var("QUAYSIDE_TEST_KUBECONFIG")] };
        let ns = format!("qs-browse-{}", crate::engine::build::now_ms() % 1_000_000);
        k.run(args(["create", "namespace", &ns]), QUERY_TIMEOUT).await.unwrap();
        let all = kinds(&k).await.unwrap();
        for wanted in ["deployments.apps", "nodes", "configmaps", "customresourcedefinitions.apiextensions.k8s.io"] {
            assert!(all.iter().any(|x| x.resource == wanted), "{wanted} in {:?}", all.iter().map(|x| &x.resource).collect::<Vec<_>>());
        }
        assert!(list(&k, "nodes", None).await.unwrap().rows.iter().all(|r| r.status.as_deref() == Some("Ready")));

        k.run(args(["create", "configmap", "demo", "--from-literal=greeting=hello", "-n", &ns]), QUERY_TIMEOUT).await.unwrap();
        let rows = list(&k, "configmaps", Some(&ns)).await.unwrap().rows;
        assert!(rows.iter().any(|r| r.name == "demo" && r.namespace.as_deref() == Some(ns.as_str())), "{rows:?}");
        let shown = yaml(&k, "configmaps", Some(&ns), "demo", false).await.unwrap();
        assert!(shown.contains("greeting: hello") && !shown.contains("managedFields"), "{shown}");
        let edited = shown.replace("greeting: hello", "greeting: bonjour");
        let change = preview(&k, &edited).await.unwrap();
        assert!(change.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Remove && l.text.contains("hello")), "{change:?}");
        assert!(change.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Add && l.text.contains("bonjour")), "{change:?}");
        assert!(yaml(&k, "configmaps", Some(&ns), "demo", false).await.unwrap().contains("hello"), "a preview stores nothing");
        replace(&k, &edited).await.unwrap();
        assert!(yaml(&k, "configmaps", Some(&ns), "demo", false).await.unwrap().contains("greeting: bonjour"));
        assert!(replace(&k, &edited).await.is_err(), "the resourceVersion it was read at is stale now");
        assert!(describe(&k, "configmaps", Some(&ns), "demo").await.unwrap().contains("bonjour"));

        k.run(args(["create", "secret", "generic", "login", "--from-literal=password=hunter2", "-n", &ns]), QUERY_TIMEOUT).await.unwrap();
        let hidden = yaml(&k, "secrets", Some(&ns), "login", false).await.unwrap();
        assert!(hidden.contains("<hidden, 7 bytes>") && !hidden.contains("aHVudGVyMg"), "{hidden}");
        assert!(preview(&k, &hidden).await.is_err(), "hidden values can't be written back");
        assert!(yaml(&k, "secrets", Some(&ns), "login", true).await.unwrap().contains("aHVudGVyMg"));
        assert!(helm_releases(&k, Some(&ns)).await.unwrap().is_empty());
        // k3s installs its own charts with Helm, so its releases decode like any other.
        if let Some(r) = helm_releases(&k, Some("kube-system")).await.unwrap().first() {
            assert!(r.chart.is_some() && r.revision >= 1 && !r.status.is_empty(), "{r:?}");
        }

        delete(&k, "configmaps", Some(&ns), "demo").await.unwrap();
        k.run(args(["delete", "namespace", &ns, "--wait=false"]), QUERY_TIMEOUT).await.unwrap();
    }
}
