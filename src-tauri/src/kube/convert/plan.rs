//! Checking a conversion against a cluster, then deploying exactly what was checked.
//!
//! A plan asks the cluster what applying would do: the objects as they are now, and as a
//! server-side dry run says they'd be, diffed object by object, plus the app's objects from an
//! earlier deploy that aren't in it any more. It's kept for a while under an id; deploying takes
//! the id, so what's applied is what was shown, never a newer reading of the compose file. Claims
//! are never deleted: their data goes only when you delete them yourself.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{Conversion, ImageHow, ImageNeed};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType, QUERY_TIMEOUT,
        build::BuildSpec,
        cli::{self, operand},
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    kube::{
        Kubectl,
        cluster::{self, Engines},
        helm::{self, Change, ObjectDiff},
        kube_error,
    },
    streams::{Signal, stream_lines},
};

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// How long a plan can be deployed after it's made.
pub const PLAN_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_PLANS: usize = 8;
/// How long deploying waits for workloads to be ready, in all.
const READY_WAIT: Duration = Duration::from_secs(180);
const FIELD_MANAGER: &str = "--field-manager=quayside";
/// Kinds an earlier deploy may have left that the app no longer has. Claims aren't among them.
const PRUNABLE: &str = "deployments.apps,statefulsets.apps,jobs.batch,services,configmaps,secrets,networkpolicies.networking.k8s.io";

/// How the cluster checked the objects.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Checked {
    /// A server-side dry run: validation, defaults and admission all applied.
    Server,
    /// The namespace doesn't exist yet, so nothing in it can be checked until it's made.
    Local,
}

/// An image the deploy gets to the cluster first.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageStep {
    #[serde(flatten)]
    pub need: ImageNeed,
    /// The engine doesn't have it yet, so it's built first.
    pub build_first: bool,
}

/// What deploying would do, before it does.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub app: String,
    pub context: String,
    pub namespace: String,
    pub objects: Vec<ObjectDiff>,
    pub checked: Checked,
    pub images: Vec<ImageStep>,
    /// Jobs that change: a Job can't, so deploying deletes and makes each again.
    pub replaces: Vec<String>,
    /// Workloads restarted after their images are copied in or pushed, so they run them.
    pub restarts: Vec<String>,
    pub summary: String,
}

struct Stored {
    made: Instant,
    plan: Plan,
    /// Every object, Secret values and all, in the order they're applied.
    manifest: String,
    prune: Vec<(String, String)>,
    builds: Vec<(String, BuildSpec)>,
    own: bool,
    engine: Option<EngineKind>,
}

static PLANS: Mutex<Vec<Stored>> = Mutex::new(Vec::new());

fn plans() -> std::sync::MutexGuard<'static, Vec<Stored>> {
    PLANS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Every object as one multi-document manifest, in apply order.
pub fn manifest(c: &Conversion) -> String {
    c.objects.iter().map(|o| oneyaml::to_string(&o.value).unwrap_or_default()).collect::<Vec<_>>().join("---\n")
}

fn json(out: &str) -> EngineResult<Value> {
    if out.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(out).map_err(|e| EngineError::Io(format!("kubectl's answer wasn't the JSON Quayside expected: {e}")))
}

/// The objects in a `kubectl … -o json` answer: a List's items, or the one object.
pub fn items(v: Value) -> Vec<Value> {
    match v {
        Value::Null => Vec::new(),
        Value::Object(ref m) if m.get("kind").and_then(Value::as_str) == Some("List") => m.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
        Value::Object(_) => vec![v],
        _ => Vec::new(),
    }
}

fn kind_name(v: &Value) -> (String, String) {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or_default().to_string();
    (s("/kind"), s("/metadata/name"))
}

/// Drops what the server keeps for itself, so a diff shows only what changes.
pub fn tidy(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        o.remove("status");
    }
    if let Some(meta) = v.get_mut("metadata").and_then(Value::as_object_mut) {
        for noisy in ["managedFields", "resourceVersion", "uid", "creationTimestamp", "generation", "selfLink"] {
            meta.remove(noisy);
        }
        if let Some(a) = meta.get_mut("annotations").and_then(Value::as_object_mut) {
            a.remove("kubectl.kubernetes.io/last-applied-configuration");
            a.remove("deployment.kubernetes.io/revision");
        }
        if meta.get("annotations").and_then(Value::as_object).is_some_and(|a| a.is_empty()) {
            meta.remove("annotations");
        }
    }
    if let Some(templates) = v.pointer_mut("/spec/volumeClaimTemplates").and_then(Value::as_array_mut) {
        for t in templates {
            if let Some(o) = t.as_object_mut() {
                o.remove("status");
            }
        }
    }
}

fn yaml_docs(objects: &[Value]) -> String {
    objects.iter().map(|o| oneyaml::to_string(o).unwrap_or_default()).collect::<Vec<_>>().join("---\n")
}

/// What a plan does, in a sentence: creates…, changes…, deletes…
pub fn summarize(objects: &[ObjectDiff]) -> String {
    let named =
        |change: Change| -> Vec<String> { objects.iter().filter(|o| o.change == change).map(|o| format!("{} {}", o.object.kind, o.object.name)).collect() };
    let mut parts = Vec::new();
    for (change, verb) in [(Change::Added, "creates"), (Change::Changed, "changes"), (Change::Removed, "deletes")] {
        let list = named(change);
        if !list.is_empty() {
            parts.push(format!("{verb} {}", super::names::and(&list)));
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

fn new_id() -> String {
    format!("plan-{:016x}", crate::telemetry::random_u64())
}

/// The kubectl that reaches the cluster: Quayside's own through a kubeconfig of its own, which
/// works whether or not your kubeconfig has its context; any other, or Quayside's when it can't
/// give one, by its context.
pub async fn kubectl_for(context: &str, own: bool, data_dir: &Path, engines: &dyn Engines) -> EngineResult<(Kubectl, Option<cluster::OwnKubeconfig>)> {
    if own && let Ok(kc) = cluster::own_kubeconfig(data_dir, engines).await {
        return Ok((kc.kubectl()?, Some(kc)));
    }
    Ok((Kubectl::new(context)?, None))
}

/// Asks the cluster what deploying `c` would do, and keeps the answer for `deploy`.
#[allow(clippy::too_many_arguments)]
pub async fn plan(
    k: &Kubectl,
    c: &Conversion,
    own: bool,
    backend: Option<&Backend>,
    builds: Vec<(String, BuildSpec)>,
    token: &CancellationToken,
) -> EngineResult<Plan> {
    let ns = operand(&c.namespace, "namespace")?;
    let manifest = manifest(c);
    let work = async {
        let exists = k.capture(vec!["get".into(), "namespace".into(), ns.clone(), "-o".into(), "name".into()], QUERY_TIMEOUT).await?.success;
        let before_out = cli::run_with_input(
            &k.exe,
            &k.argv(vec!["get".into(), "-f".into(), "-".into(), "-n".into(), ns.clone(), "-o".into(), "json".into(), "--ignore-not-found".into()]),
            manifest.as_bytes(),
            QUERY_TIMEOUT,
        )
        .await
        .map_err(clean)?;
        let mut before = items(json(&before_out)?);
        let mut prune = Vec::new();
        if exists {
            let selector = format!("app.kubernetes.io/part-of={},app.kubernetes.io/managed-by=quayside", c.app);
            let out = k
                .capture(vec!["get".into(), PRUNABLE.into(), "-n".into(), ns.clone(), "-l".into(), selector, "-o".into(), "json".into()], QUERY_TIMEOUT)
                .await?;
            if out.success {
                let wanted: BTreeSet<(String, String)> = c.objects.iter().map(|o| (o.kind.clone(), o.name.clone())).collect();
                for item in items(json(&out.stdout)?) {
                    let key = kind_name(&item);
                    if !wanted.contains(&key) && !before.iter().any(|b| kind_name(b) == key) {
                        prune.push(key);
                        before.push(item);
                    }
                }
            }
        }
        let rendered: Vec<Value> = c
            .objects
            .iter()
            .map(|o| {
                let mut v = serde_json::to_value(&o.value).unwrap_or(Value::Null);
                if o.kind != "Namespace"
                    && let Some(meta) = v.get_mut("metadata").and_then(Value::as_object_mut)
                {
                    meta.insert("namespace".into(), Value::String(ns.clone()));
                }
                v
            })
            .collect();
        let (checked, dry) = if exists {
            let args = vec![
                "apply".into(),
                "--server-side".into(),
                FIELD_MANAGER.into(),
                "--force-conflicts".into(),
                "--dry-run=server".into(),
                "-n".into(),
                ns.clone(),
                "-o".into(),
                "json".into(),
                "-f".into(),
                "-".into(),
            ];
            let out = cli::run_with_input(&k.exe, &k.argv(args), manifest.as_bytes(), ACTION_TIMEOUT).await.map_err(clean)?;
            (Checked::Server, items(json(&out)?))
        } else {
            (Checked::Local, Vec::new())
        };
        Ok::<_, EngineError>((before, dry, rendered, prune, checked))
    };
    let (mut before, mut dry, rendered, prune, checked) = tokio::select! {
        r = work => r?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    for v in before.iter_mut().chain(dry.iter_mut()) {
        tidy(v);
    }
    // An object that's there already shows what the server would make of it; a new one, as
    // Quayside wrote it, without the server's defaults.
    let after: Vec<Value> = rendered
        .iter()
        .map(|r| {
            let key = kind_name(r);
            if before.iter().any(|b| kind_name(b) == key) { dry.iter().find(|d| kind_name(d) == key).cloned().unwrap_or_else(|| r.clone()) } else { r.clone() }
        })
        .collect();
    let (b, a) = (yaml_docs(&before), yaml_docs(&after));
    let objects = tokio::task::spawn_blocking(move || helm::diff_manifests(&b, &a)).await.map_err(|e| EngineError::Io(e.to_string()))?;

    let mut images = Vec::new();
    for need in &c.images {
        let present = match backend {
            Some(b) => b.inspect(ObjectType::Image, &need.local).await.is_ok(),
            None => true,
        };
        let can_build = builds.iter().any(|(s, _)| *s == need.service);
        images.push(ImageStep { need: need.clone(), build_first: !present && can_build && need.how != ImageHow::AsIs });
    }
    let replaces: Vec<String> = objects.iter().filter(|o| o.object.kind == "Job" && o.change == Change::Changed).map(|o| o.object.name.clone()).collect();
    let moved: BTreeSet<&str> = c.images.iter().filter(|i| i.how != ImageHow::AsIs).map(|i| i.service.as_str()).collect();
    let restarts: Vec<String> = c
        .objects
        .iter()
        .filter(|o| matches!(o.kind.as_str(), "Deployment" | "StatefulSet") && o.services.iter().any(|s| moved.contains(s.as_str())))
        .filter(|o| objects.iter().any(|d| d.object.kind == o.kind && d.object.name == o.name && d.change == Change::Unchanged))
        .map(|o| format!("{}/{}", o.kind.to_ascii_lowercase(), o.name))
        .collect();
    let context = k.context.clone();
    let plan = Plan {
        id: new_id(),
        app: c.app.clone(),
        context: context.clone(),
        namespace: ns.clone(),
        summary: summarize(&objects),
        objects,
        checked,
        images,
        replaces,
        restarts,
    };
    let mut list = plans();
    list.retain(|s| s.made.elapsed() < PLAN_TTL);
    if list.len() >= MAX_PLANS {
        list.remove(0);
    }
    list.push(Stored { made: Instant::now(), plan: plan.clone(), manifest, prune, builds, own, engine: backend.map(|b| b.kind) });
    Ok(plan)
}

/// kubectl's own error, as it said it.
fn clean(e: EngineError) -> EngineError {
    match e {
        EngineError::Command { message, detail } => kube_error(&message, detail.as_deref().unwrap_or_default()),
        other => other,
    }
}

/// What deploying did.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Deployed {
    /// The app on Quayside's Apps page: `k8s/<namespace>/<app>`.
    pub app_id: String,
    pub context: String,
    pub namespace: String,
    /// Every workload became ready in time.
    pub ready: bool,
    /// Workloads still starting when deploying stopped waiting.
    pub waiting: Vec<String>,
}

/// Runs a kubectl command, its output into `log`, stopping when `token` is cancelled.
async fn stream(k: &Kubectl, rest: Vec<String>, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let mut stderr = Vec::new();
    let result = stream_lines(&k.exe, &k.argv(rest), token.clone(), |signal| {
        if let Signal::Line { stderr: is_err, text } = signal {
            if is_err {
                stderr.push(text.clone());
            }
            if !text.trim().is_empty() {
                log(text);
            }
        }
    })
    .await;
    match result {
        Err(EngineError::Command { .. }) => Err(kube_error(&stderr.join("\n"), "")),
        other => other,
    }
}

async fn stream_engine(backend: &Backend, args: Vec<String>, prefix: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let mut tail = Vec::new();
    let result = stream_lines(&backend.exe, &args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = crate::engine::parse::strip_ansi(&text).trim().to_string();
            if !line.is_empty() {
                tail.push(line.clone());
                if tail.len() > 20 {
                    tail.remove(0);
                }
                log(format!("{prefix} | {line}"));
            }
        }
    })
    .await;
    match result {
        Err(EngineError::Command { message, .. }) => Err(EngineError::Command { message: format!("{prefix}: {message}"), detail: Some(tail.join("\n")) }),
        other => other,
    }
}

/// The name containerd finds an image by: `docker.io/library/web:latest` for `web:latest`.
/// Podman names its own images `localhost/web`, which a pod asking for `web` wouldn't find.
pub fn qualified(image: &str) -> String {
    let path = image.split('@').next().unwrap_or(image);
    match path.split_once('/') {
        Some((first, _)) if first.contains('.') || first.contains(':') || first == "localhost" => image.to_string(),
        Some(_) => format!("docker.io/{image}"),
        None => format!("docker.io/library/{image}"),
    }
}

/// Why images built on `kind` can't go where the plan sends them: Quayside's own cluster runs Linux
/// containers, so images from Windows containers can only go to a registry.
pub(super) fn import_refusal(kind: EngineKind, moving: &[&ImageStep]) -> Option<&'static str> {
    (kind == EngineKind::WindowsContainers && moving.iter().any(|s| s.need.how == ImageHow::Import)).then_some(
        "Quayside's cluster runs Linux containers, so it can't run images built on Windows containers. Deploy from a Linux engine, or push the images to a registry for a cluster with Windows nodes.",
    )
}

/// Deploys a plan: images first, then the objects as one server-side apply, then whatever the
/// app no longer has, then a wait for its workloads.
pub async fn deploy(id: &str, data_dir: &Path, engines: &dyn Engines, token: &CancellationToken, log: Log<'_>) -> EngineResult<Deployed> {
    let (plan, manifest, prune, builds, own, engine) = {
        let list = plans();
        let s = list
            .iter()
            .find(|s| s.plan.id == id)
            .ok_or_else(|| EngineError::InvalidInput("That preview isn't here any more. Check with the cluster again, then deploy.".into()))?;
        if s.made.elapsed() >= PLAN_TTL {
            return Err(EngineError::InvalidInput("That preview is more than 15 minutes old. Check with the cluster again, then deploy.".into()));
        }
        (s.plan.clone(), s.manifest.clone(), s.prune.clone(), s.builds.clone(), s.own, s.engine)
    };
    let (k, _kc) = kubectl_for(&plan.context, own, data_dir, engines).await?;
    let ns = plan.namespace.clone();

    let moving: Vec<&ImageStep> = plan.images.iter().filter(|i| i.need.how != ImageHow::AsIs).collect();
    if !moving.is_empty() {
        let kind = engine.or_else(|| engines.active()).ok_or_else(|| EngineError::InvalidInput("Choose an engine first: the images come from it.".into()))?;
        if let Some(why) = import_refusal(kind, &moving) {
            return Err(EngineError::Unsupported(why.into()));
        }
        let backend = engines.backend(kind).ok_or(EngineError::NoEngine)?;
        for step in moving {
            if token.is_cancelled() {
                return Err(EngineError::Cancelled);
            }
            let local = &step.need.local;
            if backend.inspect(ObjectType::Image, local).await.is_err() {
                let spec = builds.iter().find(|(s, _)| *s == step.need.service).map(|(_, b)| b.clone()).ok_or_else(|| {
                    EngineError::InvalidInput(format!(
                        "{local} isn't on {} and Quayside can't build it. Build or pull it, then deploy again.",
                        backend.kind.display_name()
                    ))
                })?;
                log(format!("{} | building {local}", step.need.service));
                stream_engine(&backend, backend.args_build(&spec)?, &step.need.service, token, log).await?;
            }
            match step.need.how {
                ImageHow::Import => {
                    let name = qualified(local);
                    if name != *local {
                        backend.tag_image(local, &name).await?;
                    }
                    cluster::load_image_any(data_dir, engines, &backend, &name, token, log).await?;
                }
                ImageHow::Push => {
                    if step.need.image != *local {
                        backend.tag_image(local, &step.need.image).await?;
                    }
                    log(format!("Pushing {}…", step.need.image));
                    stream_engine(&backend, backend.args_push(&step.need.image)?, &step.need.service, token, log).await?;
                }
                ImageHow::AsIs => {}
            }
        }
    }

    for job in &plan.replaces {
        log(format!("Job {job} can't change, so Quayside deletes it and makes it again."));
        stream(
            &k,
            vec!["delete".into(), format!("job/{}", operand(job, "name")?), "-n".into(), ns.clone(), "--wait=true".into(), "--timeout=60s".into()],
            token,
            log,
        )
        .await?;
    }

    log(format!(
        "Applying {} to {} in {ns}…",
        super::names::count(plan.objects.iter().filter(|o| o.change != Change::Removed).count(), "object", "objects"),
        plan.context
    ));
    let apply = k.argv(vec![
        "apply".into(),
        "--server-side".into(),
        FIELD_MANAGER.into(),
        "--force-conflicts".into(),
        "-n".into(),
        ns.clone(),
        "-f".into(),
        "-".into(),
    ]);
    let applied = tokio::select! {
        r = cli::run_with_input(&k.exe, &apply, manifest.as_bytes(), ACTION_TIMEOUT * 2) => r.map_err(clean)?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    for line in applied.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }

    for (kind, name) in &prune {
        let resource = match kind.as_str() {
            "Deployment" => "deployment",
            "StatefulSet" => "statefulset",
            "Job" => "job",
            "Service" => "service",
            "ConfigMap" => "configmap",
            "Secret" => "secret",
            "NetworkPolicy" => "networkpolicy",
            _ => continue,
        };
        stream(&k, vec!["delete".into(), format!("{resource}/{}", operand(name, "name")?), "-n".into(), ns.clone(), "--wait=false".into()], token, log).await?;
    }
    for target in &plan.restarts {
        log(format!("Restarting {target} so it runs the new image"));
        stream(&k, vec!["rollout".into(), "restart".into(), target.clone(), "-n".into(), ns.clone()], token, log).await?;
    }

    let mut waiting = Vec::new();
    let started = Instant::now();
    let workloads: Vec<String> = plan
        .objects
        .iter()
        .filter(|o| matches!(o.object.kind.as_str(), "Deployment" | "StatefulSet") && o.change != Change::Removed)
        .map(|o| format!("{}/{}", o.object.kind.to_ascii_lowercase(), o.object.name))
        .collect();
    for w in workloads {
        let left = READY_WAIT.saturating_sub(started.elapsed()).as_secs().max(5);
        let result = stream(&k, vec!["rollout".into(), "status".into(), w.clone(), "-n".into(), ns.clone(), format!("--timeout={left}s")], token, log).await;
        match result {
            Ok(()) => {}
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(e) => {
                log(format!("{w} isn't ready yet: {e}"));
                waiting.push(w);
            }
        }
    }
    Ok(Deployed { app_id: crate::kube::app_id(&ns, &plan.app), context: plan.context.clone(), namespace: ns, ready: waiting.is_empty(), waiting })
}
