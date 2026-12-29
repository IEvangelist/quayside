//! The convert toolset: an app's compose file as Kubernetes manifests, with what changes on the
//! way (`kube::convert`), and deploying them. convert_to_kubernetes keeps what it converted, with
//! the agent's choices, under a deploy_id, so deploy_to_kubernetes deploys what the agent was
//! shown. Deploying checks with the cluster first and shows the user the diff, object by object;
//! it's marked destructive, since a deploy can delete what the app no longer has, so it asks every
//! time.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{Consent, Ctx, Host, Job, Spec, Stop, ToolFuture, ask_with, boxed, find_app, kubernetes::prompt_diff, operand, parse, refused, render};
use crate::{
    engine::{Backend, model::EngineKind},
    kube::{
        cluster::Engines,
        convert::{self, Choices, commands, plan},
    },
    mcp::confirm,
};

/// The most objects whose YAML a conversion returns.
const MAX_YAML: usize = 40;
/// Conversions kept for deploy_to_kubernetes, at most, for as long as a plan is kept.
const MAX_DRAFTS: usize = 16;

pub(super) fn call<'a>(ctx: &'a Ctx, spec: &'a Spec, name: &str, args: Value, consent: &'a mut Option<Consent>) -> ToolFuture<'a> {
    match name {
        "convert_to_kubernetes" => boxed(move || async move { convert_app(ctx, parse(args)?).await.map(render) }),
        "deploy_to_kubernetes" => boxed(move || async move { deploy(ctx, spec, parse(args)?, consent).await }),
        _ => refused(Stop::Invalid(format!("Quayside has no tool named {name}."))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConvertArgs {
    app: String,
    context: Option<String>,
    namespace: Option<String>,
    choices: Option<BTreeMap<String, String>>,
    registry: Option<String>,
    yaml: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeployArgs {
    deploy_id: String,
}

/// A conversion an agent was shown, for a context, kept so deploying it deploys the same thing.
#[derive(Clone)]
struct Draft {
    id: String,
    made: Instant,
    app: String,
    file: String,
    choices: Choices,
    context: String,
}

static DRAFTS: Mutex<Vec<Draft>> = Mutex::new(Vec::new());

fn drafts() -> std::sync::MutexGuard<'static, Vec<Draft>> {
    DRAFTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn keep(app: &str, file: &str, choices: &Choices, context: &str) -> String {
    let id = format!("convert-{:016x}", crate::telemetry::random_u64());
    let mut list = drafts();
    list.retain(|d| d.made.elapsed() < plan::PLAN_TTL);
    if list.len() >= MAX_DRAFTS {
        list.remove(0);
    }
    list.push(Draft { id: id.clone(), made: Instant::now(), app: app.into(), file: file.into(), choices: choices.clone(), context: context.into() });
    id
}

fn draft(id: &str) -> Result<Draft, Stop> {
    drafts().iter().find(|d| d.id == id && d.made.elapsed() < plan::PLAN_TTL).cloned().ok_or_else(|| {
        Stop::Invalid("That deploy_id isn't here any more: a conversion is kept for 15 minutes. Call convert_to_kubernetes with a context again.".into())
    })
}

/// The engine the agent's app is on, as the cluster code asks for engines.
struct HostEngines(Arc<dyn Host>);

impl Engines for HostEngines {
    fn active(&self) -> Option<EngineKind> {
        self.0.active()
    }

    fn backend(&self, kind: EngineKind) -> Option<Backend> {
        self.0.backend().ok().filter(|b| b.kind == kind)
    }
}

/// An app's compose file, by its name on the active engine.
async fn source(ctx: &Ctx, backend: &Backend, app: &str) -> Result<(String, String), Stop> {
    let model = find_app(ctx, backend, app).await?;
    let file = model
        .file
        .filter(|f| crate::mounts::may_touch(f))
        .ok_or_else(|| Stop::Invalid(format!("Quayside doesn't know where {}'s compose file is, so it can't convert it.", model.name)))?;
    Ok((model.name, file))
}

fn choices(namespace: Option<String>, picks: Option<BTreeMap<String, String>>, registry: Option<String>) -> Choices {
    Choices { namespace, picks: picks.unwrap_or_default(), registry }
}

pub(super) async fn convert_app(ctx: &Ctx, a: ConvertArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let (name, file) = source(ctx, &backend, &a.app).await?;
    let context = a.context.as_deref().map(|c| operand(c, "context")).transpose()?;
    let choices = choices(a.namespace, a.choices, a.registry);
    let (c, _) = commands::convert_file(Some(&backend), &file, &choices, context.as_deref()).await?;
    let deploy_id = context.as_deref().map(|ctx_name| keep(&name, &file, &choices, ctx_name));
    let with_yaml = a.yaml.unwrap_or(false);
    let report: Vec<Value> = c
        .report
        .iter()
        .map(|i| {
            let options: Vec<&str> = i.options.iter().filter(|o| o.unavailable.is_none()).map(|o| o.id.as_str()).collect();
            json!({ "id": i.id, "lamp": i.verdict, "title": i.title, "detail": i.detail, "options": options, "chosen": i.chosen })
        })
        .collect();
    let objects: Vec<Value> = c
        .objects
        .iter()
        .enumerate()
        .map(|(n, o)| {
            if with_yaml && n < MAX_YAML {
                json!({ "kind": o.kind, "name": o.name, "file": o.file, "yaml": o.yaml })
            } else {
                json!({ "kind": o.kind, "name": o.name, "file": o.file })
            }
        })
        .collect();
    Ok(json!({
        "app": c.app,
        "namespace": c.namespace,
        "context": c.context,
        "summary": c.summary,
        "report": report,
        "objects": objects,
        "images": c.images,
        "deploy_id": deploy_id,
        "next": if deploy_id.is_some() {
            "Pass choices as {id: option} to change what an item picks, then deploy_to_kubernetes with this deploy_id, which shows the user what changes first. The user can also save the folder from Preview for Kubernetes, or with quayside convert --out."
        } else {
            "Pass choices as {id: option} to change what an item picks, and a context (kubectl's, or quayside) for a deploy_id to deploy with. The user can also save the folder from Preview for Kubernetes, or with quayside convert --out."
        },
    }))
}

pub(super) async fn deploy(ctx: &Ctx, spec: &Spec, a: DeployArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let Draft { app: name, file, choices, context, .. } = draft(a.deploy_id.trim())?;
    if !crate::mounts::may_touch(&file) {
        return Err(Stop::Invalid(format!("Quayside can't read {name}'s compose file any more.")));
    }
    let backend = ctx.host.backend()?;
    let engine = backend.kind;
    (ctx.progress)(format!("Converting {name} and checking it with a dry run on {context}")).await;
    let (c, project) = commands::convert_file(Some(&backend), &file, &choices, Some(&context)).await?;
    let engines = HostEngines(ctx.host.clone());
    let data_dir = ctx.host.data_dir();
    let p = commands::plan_for(&data_dir, &engines, Some(&backend), &c, &project, &context, &CancellationToken::new()).await?;
    let images: Vec<String> = p
        .images
        .iter()
        .filter(|i| i.need.how != convert::ImageHow::AsIs)
        .map(|i| format!("{}{}", i.need.image, if i.build_first { " (built first)" } else { "" }))
        .collect();
    let checks: Vec<String> = c.report.iter().filter(|i| i.verdict == convert::Verdict::Check).map(|i| i.title.clone()).collect();
    let mut detail = format!("Deploys {name} to the namespace {} on the context {context}: it {}.", p.namespace, p.summary);
    if !images.is_empty() {
        detail.push_str(&format!(" Images that reach the cluster first: {}.", convert::and(&images)));
    }
    if !checks.is_empty() {
        detail.push_str(&format!(" Worth a look first: {}.", convert::and(&checks)));
    }
    if p.checked == plan::Checked::Local {
        detail.push_str(&format!(" The {} namespace isn't there yet, so the cluster checks the objects when they're made.", p.namespace));
    }
    ask_with(ctx, spec, engine, &confirm::kube_scope(&context), format!("Deploy {name} to {context}?"), detail, Some(prompt_diff(&p.objects)), consent).await?;
    let job = Job::start(ctx, engine, "task", format!("Deploy {name} to {context}"), format!("Deployed {name} to {context}"))?;
    let mut log = job.logger();
    let result = Box::pin(plan::deploy(&p.id, &data_dir, &engines, &job.token, &mut log)).await;
    job.finish(&result);
    let d = result?;
    Ok(if d.ready {
        format!("Deployed {name} to {} in {}. get_app with {} shows its pods.", d.context, d.namespace, d.app_id)
    } else {
        format!("Deployed {name} to {} in {}, but {} isn't ready yet. get_app with {} shows why.", d.context, d.namespace, convert::and(&d.waiting), d.app_id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deploy_id_deploys_the_conversion_the_agent_saw() {
        let picks = BTreeMap::from([("ports".to_string(), "load-balancer".to_string())]);
        let choices = Choices { namespace: Some("staging".into()), picks, registry: None };
        let id = keep("shop", r"C:\src\shop\compose.yaml", &choices, "quayside");
        let Ok(d) = draft(&id) else { panic!("the conversion is kept under its deploy_id") };
        assert_eq!((d.app.as_str(), d.file.as_str(), d.context.as_str()), ("shop", r"C:\src\shop\compose.yaml", "quayside"));
        assert_eq!(d.choices, choices);
        assert!(matches!(draft("convert-0000000000000000"), Err(Stop::Invalid(why)) if why.contains("convert_to_kubernetes")));
    }
}
