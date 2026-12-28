//! The kubernetes toolset: Helm releases and the metrics API, in the context the user picked on
//! Quayside's Apps page. Reading releases needs no helm: they come from the Secrets Helm keeps.
//! helm_upgrade and helm_rollback show the user what the rendered manifests would change, from a
//! dry run, and always ask first.

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use super::{Consent, Ctx, Job, Spec, Stop, ToolFuture, ask_with, boxed, operand, parse, refused, render};
use crate::{
    ai::fix::{DiffKind, DiffLine},
    engine::model::EngineKind,
    kube::{
        self,
        helm::{self, Change, ObjectDiff},
        metrics::{self, Scope},
    },
    mcp::confirm,
};

/// The most diff lines a confirmation shows; the rest are counted.
const MAX_PROMPT_LINES: usize = 400;
const DEFAULT_TOP: u32 = 20;
const MAX_TOP: u32 = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListArgs {
    namespace: Option<String>,
}

/// Picks one of this toolset's tools. Like `dispatch`, it builds each tool's future in a frame of
/// its own and boxes it, so the frame that picks holds no tool's future.
pub(super) fn call<'a>(ctx: &'a Ctx, spec: &'a Spec, name: &str, args: Value, consent: &'a mut Option<Consent>) -> ToolFuture<'a> {
    match name {
        "helm_list" => boxed(move || async move { helm_list(ctx, parse(args)?).await.map(render) }),
        "helm_history" => boxed(move || async move { helm_history(ctx, parse(args)?).await.map(render) }),
        "get_metrics" => boxed(move || async move { get_metrics(ctx, parse(args)?).await.map(render) }),
        "helm_upgrade" => boxed(move || async move { helm_upgrade(ctx, spec, parse(args)?, consent).await }),
        "helm_rollback" => boxed(move || async move { helm_rollback(ctx, spec, parse(args)?, consent).await }),
        _ => refused(Stop::Invalid(format!("Quayside has no tool named {name}."))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReleaseArgs {
    release: String,
    namespace: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetricsArgs {
    namespace: Option<String>,
    top: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpgradeArgs {
    release: String,
    namespace: String,
    chart: String,
    version: Option<String>,
    values: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RollbackArgs {
    release: String,
    namespace: String,
    revision: u32,
}

fn selected(ctx: &Ctx) -> Result<kube::Kubectl, Stop> {
    Ok(kube::selected(&ctx.host.data_dir())?.kubectl)
}

pub(super) async fn helm_list(ctx: &Ctx, a: ListArgs) -> Result<Value, Stop> {
    let k = selected(ctx)?;
    let ns = a.namespace.as_deref().map(|n| operand(n, "namespace")).transpose()?;
    let releases = kube::browse::helm_releases(&k, ns.as_deref()).await?;
    Ok(json!({ "context": k.context, "releases": releases }))
}

pub(super) async fn helm_history(ctx: &Ctx, a: ReleaseArgs) -> Result<Value, Stop> {
    let k = selected(ctx)?;
    let d = helm::release(&k, &a.namespace, &a.release, None).await?;
    let values: Value = oneyaml::from_str(&d.values).unwrap_or(Value::Null);
    Ok(json!({
        "context": k.context,
        "release": d.name,
        "namespace": d.namespace,
        "current": d.revision,
        "history": d.history,
        "values": values,
        "objects": d.objects,
        "notes": d.notes,
    }))
}

/// `187m of 8000m (2%)`, or just the use when the node's share isn't known.
fn share(used: f64, of: Option<f64>, unit: impl Fn(f64) -> String) -> String {
    match of.filter(|o| *o > 0.0) {
        Some(of) => format!("{} of {} ({:.0}%)", unit(used), unit(of), used / of * 100.0),
        None => unit(used),
    }
}

fn mib(bytes: f64) -> String {
    format!("{:.0} MiB", bytes / 1048576.0)
}

pub(super) async fn get_metrics(ctx: &Ctx, a: MetricsArgs) -> Result<Value, Stop> {
    let k = selected(ctx)?;
    let ns = a.namespace.as_deref().map(|n| operand(n, "namespace")).transpose()?;
    let top = a.top.unwrap_or(DEFAULT_TOP).clamp(1, MAX_TOP) as usize;
    let m = metrics::read(&k, ns.as_deref(), Scope::All).await?;
    if !m.available {
        return Ok(json!({
            "context": k.context,
            "available": false,
            "reason": m.reason,
            "note": "Quayside's own cluster runs metrics-server when the user turns on Metrics in Settings > Kubernetes. Other clusters need it installed.",
        }));
    }
    let nodes: Vec<Value> = m
        .nodes
        .iter()
        .map(|n| {
            json!({
                "node": n.name,
                "cpu": share(n.cpu_millis, n.cpu_allocatable_millis, |v| format!("{v:.0}m")),
                "memory": share(n.memory_bytes as f64, n.memory_allocatable_bytes.map(|b| b as f64), mib),
            })
        })
        .collect();
    let mut pods = m.pods.clone();
    pods.sort_by(|a, b| b.cpu_millis.total_cmp(&a.cpu_millis).then(b.memory_bytes.cmp(&a.memory_bytes)));
    let omitted = pods.len().saturating_sub(top);
    let pods: Vec<Value> = pods
        .iter()
        .take(top)
        .map(|p| json!({ "namespace": p.namespace, "pod": p.name, "cpu": format!("{:.0}m", p.cpu_millis), "memory": mib(p.memory_bytes as f64), "containers": p.containers.len() }))
        .collect();
    Ok(json!({ "context": k.context, "available": true, "at": m.at, "nodes": nodes, "pods": pods, "podsOmitted": omitted }))
}

/// What a change does to each object, in a sentence: changes StatefulSet redis-replicas, adds…
pub fn summarize(objects: &[ObjectDiff]) -> String {
    let named =
        |change: Change| -> Vec<String> { objects.iter().filter(|o| o.change == change).map(|o| format!("{} {}", o.object.kind, o.object.name)).collect() };
    let mut parts = Vec::new();
    for (change, verb) in [(Change::Changed, "changes"), (Change::Added, "adds"), (Change::Removed, "removes")] {
        let list = named(change);
        if !list.is_empty() {
            parts.push(format!("{verb} {}", list.join(", ")));
        }
    }
    let unchanged = objects.iter().filter(|o| o.change == Change::Unchanged).count();
    if parts.is_empty() {
        return "changes nothing in the cluster".into();
    }
    let mut said = parts.join("; ");
    if unchanged > 0 {
        said.push_str(&if unchanged == 1 { "; 1 other object stays as it is".to_string() } else { format!("; {unchanged} other objects stay as they are") });
    }
    said
}

/// Every changed object's diff as one, each under a line naming it, within the prompt's limit.
pub fn prompt_diff(objects: &[ObjectDiff]) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    let mut left = 0;
    for o in objects.iter().filter(|o| o.change != Change::Unchanged) {
        let word = match o.change {
            Change::Added => "added",
            Change::Removed => "removed",
            _ => "changed",
        };
        let header = DiffLine { kind: DiffKind::Context, old: None, new: None, text: format!("# {} {} ({word})", o.object.kind, o.object.name) };
        for line in std::iter::once(&header).chain(o.lines.iter()) {
            if lines.len() < MAX_PROMPT_LINES {
                lines.push(line.clone());
            } else {
                left += 1;
            }
        }
    }
    if left > 0 {
        lines.push(DiffLine { kind: DiffKind::Gap, old: None, new: None, text: format!("{left} more lines") });
    }
    lines
}

pub(super) async fn helm_upgrade(ctx: &Ctx, spec: &Spec, a: UpgradeArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let k = selected(ctx)?;
    let data_dir = ctx.host.data_dir();
    let helm = helm::Helm::new(&data_dir, Some(&k.context)).await?;
    let current = helm::release(&k, &a.namespace, &a.release, None).await?;
    let values = match a.values {
        Some(map) => oneyaml::to_string(&Value::Object(map)).map_err(|e| Stop::Invalid(format!("The values couldn't be written as YAML: {e}")))?,
        None => current.values.clone(),
    };
    let request = helm::ChangeRequest {
        namespace: current.namespace.clone(),
        release: current.name.clone(),
        chart: a.chart,
        version: a.version,
        values,
        create_namespace: false,
    };
    (ctx.progress)(format!("Rendering the upgrade of {} with a dry run on {}", current.name, k.context)).await;
    let preview = helm::preview_upgrade(&helm, &k, &request, &CancellationToken::new()).await?;
    let (release, ns, on) = (current.name.clone(), current.namespace.clone(), k.context.clone());
    let to = format!("{} {}", preview.chart.as_deref().unwrap_or("its chart"), preview.chart_version.as_deref().unwrap_or_default()).trim().to_string();
    let from = format!("{} {}", current.revision.chart.as_deref().unwrap_or_default(), current.revision.chart_version.as_deref().unwrap_or_default())
        .trim()
        .to_string();
    let detail = format!(
        "Upgrades {release} in {ns} on the context {on} from {from} to {to}{}: it {}. Kept values come from revision {}.",
        preview.app_version.as_deref().map(|v| format!(" (app {v})")).unwrap_or_default(),
        summarize(&preview.objects),
        current.revision.revision,
    );
    let engine = ctx.host.active().unwrap_or(EngineKind::Wslc);
    ask_with(ctx, spec, engine, &confirm::kube_scope(&on), format!("Upgrade {release} to {to}?"), detail, Some(prompt_diff(&preview.objects)), consent).await?;
    let job = Job::start(ctx, engine, "task", format!("Upgrade {release}"), format!("Upgraded {release}"))?;
    let mut log = job.logger();
    let result = helm::upgrade(&helm, &request, &job.token, &mut log).await;
    job.finish(&result);
    let revision = result?;
    Ok(format!("Upgraded {release} in {ns} on {on} to {to}, revision {revision}. helm_history shows it, and get_app or list_apps how its pods are doing."))
}

pub(super) async fn helm_rollback(ctx: &Ctx, spec: &Spec, a: RollbackArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let k = selected(ctx)?;
    let helm = helm::Helm::new(&ctx.host.data_dir(), Some(&k.context)).await?;
    let preview = helm::preview_rollback(&k, &a.namespace, &a.release, a.revision).await?;
    let (release, ns, on) = (helm::release_name(&a.release)?, helm::namespace(&a.namespace)?, k.context.clone());
    let detail = format!(
        "Rolls {release} in {ns} on the context {on} back to revision {} ({} {}), as revision {}: it {}.",
        a.revision,
        preview.chart.as_deref().unwrap_or_default(),
        preview.chart_version.as_deref().unwrap_or_default(),
        preview.revision.unwrap_or_default(),
        summarize(&preview.objects),
    );
    let engine = ctx.host.active().unwrap_or(EngineKind::Wslc);
    ask_with(
        ctx,
        spec,
        engine,
        &confirm::kube_scope(&on),
        format!("Roll {release} back to revision {}?", a.revision),
        detail,
        Some(prompt_diff(&preview.objects)),
        consent,
    )
    .await?;
    let job = Job::start(ctx, engine, "task", format!("Roll back {release}"), format!("Rolled back {release}"))?;
    let mut log = job.logger();
    let result = helm::rollback(&helm, &k, &ns, &release, a.revision, &job.token, &mut log).await;
    job.finish(&result);
    let now = result?;
    Ok(format!("Rolled {release} in {ns} on {on} back to revision {}; it's now at revision {now}.", a.revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kube::helm::{ManifestObject, diff_manifests};

    fn object(kind: &str, name: &str, change: Change) -> ObjectDiff {
        ObjectDiff {
            object: ManifestObject { kind: kind.into(), name: name.into(), namespace: None, source: None },
            change,
            added: 0,
            removed: 0,
            lines: Vec::new(),
        }
    }

    #[test]
    fn a_change_reads_as_a_sentence_about_its_objects() {
        let objects = [
            object("StatefulSet", "redis-replicas", Change::Changed),
            object("NetworkPolicy", "redis", Change::Added),
            object("ConfigMap", "redis-configuration", Change::Removed),
            object("Service", "redis-master", Change::Unchanged),
        ];
        assert_eq!(
            summarize(&objects),
            "changes StatefulSet redis-replicas; adds NetworkPolicy redis; removes ConfigMap redis-configuration; 1 other object stays as it is"
        );
        assert_eq!(summarize(&[object("Service", "x", Change::Unchanged)]), "changes nothing in the cluster");
    }

    #[test]
    fn the_prompt_shows_each_changed_object_under_its_name_within_a_limit() {
        let before = std::fs::read_to_string(crate::persist::fixtures::path("helm/redis-manifest.yaml")).unwrap();
        let after = std::fs::read_to_string(crate::persist::fixtures::path("helm/redis-manifest-upgraded.yaml")).unwrap();
        let lines = prompt_diff(&diff_manifests(&before, &after));
        let headers: Vec<&str> = lines.iter().filter(|l| l.text.starts_with("# ") && l.old.is_none() && l.new.is_none()).map(|l| l.text.as_str()).collect();
        assert_eq!(
            headers,
            [
                "# Secret redis (changed)",
                "# StatefulSet redis-replicas (changed)",
                "# NetworkPolicy redis (added)",
                "# ConfigMap redis-configuration (removed)"
            ]
        );
        assert!(!lines.iter().any(|l| l.text.contains("aHVudGVyMg")), "a Secret's values stay hidden");
        let big: Vec<ObjectDiff> = (0..300)
            .map(|i| ObjectDiff {
                lines: vec![DiffLine { kind: DiffKind::Add, old: None, new: Some(1), text: "x".into() }],
                ..object("ConfigMap", &format!("c{i}"), Change::Added)
            })
            .collect();
        let capped = prompt_diff(&big);
        assert_eq!(capped.len(), MAX_PROMPT_LINES + 1);
        assert_eq!(capped.last().unwrap().text, "200 more lines");
    }
}
