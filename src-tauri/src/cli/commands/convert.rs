//! `quayside convert [app]`: an app's compose file as Kubernetes manifests, as Preview for
//! Kubernetes makes them (`kube::convert`): the parity report, and with `--out`, the Kustomize
//! folder, written after asking when it would replace a file. Converting reads files only, so it
//! runs in the command line's own process and Quayside needn't be running, unless the app is named
//! rather than its compose file. `--deploy` asks Quayside, which checks with the cluster first:
//! the diff is shown, and nothing is applied until it's agreed to.

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{
    Manager,
    ipc::{Channel, InvokeResponseBody},
};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    kube::convert::{
        self, Choices, Verdict, commands,
        folder::{self, SaveCheck},
    },
    state::AppState,
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "convert",
    summary: "Turn an app's compose file into Kubernetes manifests, and say what changes on the way",
    order: 49,
    args: &[
        Arg::optional("app", "An app's name, a compose file or a folder with one; the folder you're in unless you name another").complete(Complete::Files),
        Arg::value("out", Some('o'), "<folder>", "Save the manifests there as a Kustomize folder").complete(Complete::Files),
        Arg::value("choose", None, "<item=option,...>", "Answer the report's choices by the ids --json shows, like ports=load-balancer,networks=flat"),
        Arg::value("namespace", Some('n'), "<namespace>", "The namespace the objects go in; the app's name otherwise"),
        Arg::value("registry", None, "<registry>", "Where builds=push pushes built images, like ghcr.io/you"),
        Arg::value("context", None, "<context>", "The cluster the manifests are for: quayside for Quayside's own, or a kubectl context"),
        Arg::flag("deploy", None, "Deploy to --context: show what changes there, ask, then apply"),
        Arg::flag("yes", Some('y'), "Replace files in --out, or deploy, without asking"),
    ],
    run: Some(run),
    methods: &[
        Method { name: "convert.find", handler: find },
        Method { name: "convert.plan", handler: plan },
        Method { name: "convert.deploy", handler: deploy },
    ],
    examples: &[
        ("quayside convert", "What changes when the compose file in this folder becomes Kubernetes manifests"),
        ("quayside convert shop --out k8s", "Save the shop app's manifests in ./k8s, asking before replacing a file"),
        ("quayside convert --choose ports=load-balancer --out k8s -y", "Publish ports with a LoadBalancer, and write without asking"),
        ("quayside convert shop --deploy --context quayside", "Show what deploying to Quayside's cluster changes, ask, then deploy"),
    ],
    ..Command::EMPTY
};

/// `ports=load-balancer,networks=flat` as the report's picks.
pub fn picks(raw: Option<&str>) -> Result<std::collections::BTreeMap<String, String>, Failure> {
    let mut out = std::collections::BTreeMap::new();
    for pair in raw.unwrap_or_default().split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((item, option)) = pair.split_once('=').filter(|(i, o)| !i.trim().is_empty() && !o.trim().is_empty()) else {
            let shown: String = pair.chars().filter(|c| !c.is_control()).take(80).collect();
            return Err(Failure::usage(format!("{shown} isn't a choice. Write each as item=option, like ports=load-balancer.")));
        };
        out.insert(item.trim().to_string(), option.trim().to_string());
    }
    Ok(out)
}

/// The compose file to convert: a path that's there, or else an app the running Quayside knows.
fn source(ctx: &mut Ctx, named: Option<&str>) -> Result<String, Failure> {
    let raw = named.unwrap_or(".");
    let path = std::path::absolute(raw).map_err(|e| Failure::usage(format!("{} isn't a path Quayside can read: {e}", convert::shown(raw))))?;
    if path.exists() {
        return crate::engine::compose::find_file(&path).map(|f| f.display().to_string()).map_err(|e| Failure::not_found(e.to_string()));
    }
    if named.is_none() || raw.contains(['/', '\\']) {
        return Err(Failure::not_found(format!("There's no compose file at {}.", path.display())));
    }
    let found = ctx.call("convert.find", json!({ "name": raw }))?;
    found["file"].as_str().map(str::to_string).ok_or_else(|| Failure::not_found(format!("Quayside has no app named {}.", convert::shown(raw))))
}

fn lamp(v: Verdict) -> Tone {
    match v {
        Verdict::Check => Tone::Warn,
        Verdict::Changed => Tone::Info,
        Verdict::LeftOut => Tone::Off,
        Verdict::Kept => Tone::Ok,
    }
}

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let file = source(ctx, parsed.positional("app"))?;
    let choices = Choices {
        namespace: parsed.value("namespace").map(str::to_string),
        picks: picks(parsed.value("choose"))?,
        registry: parsed.value("registry").map(str::to_string),
    };
    let context = parsed.value("context").map(str::to_string);
    let deploying = parsed.flag("deploy");
    if deploying && context.is_none() {
        return Err(Failure::usage("--deploy needs --context: quayside for Quayside's own cluster, or one of kubectl's contexts."));
    }
    let (project, facts) = commands::load(&file, &choices).map_err(Failure::from)?;
    let target = convert::Target { context: context.clone(), own: context.as_deref() == Some(crate::kube::cluster::CONTEXT) };
    let c = convert::convert(&project, &commands::DiskFiles, &facts, &target, &choices).map_err(Failure::usage)?;
    let unknown: Vec<&String> = choices.picks.keys().filter(|id| !c.report.iter().any(|i| &i.id == *id)).collect();
    if let Some(id) = unknown.first() {
        let ids: Vec<&str> = c.report.iter().filter(|i| !i.options.is_empty()).map(|i| i.id.as_str()).collect();
        return Err(Failure::usage(format!("The report has no choice {}.", convert::shown(id))).with_hint(format!("Its choices: {}.", ids.join(", "))));
    }
    let mut out = json!({ "conversion": c, "saved": null, "deployed": null });
    if !ctx.json {
        report(ctx, &c);
    }

    if let Some(raw) = parsed.value("out") {
        let at = std::path::absolute(raw).map_err(|e| Failure::usage(format!("{} isn't a path: {e}", convert::shown(raw))))?;
        let at = folder::check_folder(&at.display().to_string()).map_err(Failure::usage)?;
        let check: SaveCheck = folder::check(&at, &c.files);
        if !check.replaces.is_empty() && !parsed.flag("yes") {
            let question = format!("Replace {} in {}?", convert::and(&check.replaces), at.display());
            if !ctx.confirm(&question, "--yes")? {
                return Err(Failure::declined("Nothing was written."));
            }
        }
        let saved = folder::save(&at, &c.files, true).map_err(|e| Failure::failed(format!("Quayside couldn't write the folder: {e}")))?;
        if !ctx.json {
            let line = ctx.out.lamp(
                Tone::Ok,
                &format!("Saved {} in {}.", if saved.written.is_empty() { "nothing new".into() } else { convert::and(&saved.written) }, saved.folder),
            );
            ctx.out.say(line);
            ctx.out.tell(format!("Apply it with kubectl apply -k {}", saved.folder));
        }
        out["saved"] = serde_json::to_value(&saved).unwrap_or_default();
    }

    if deploying {
        let context = context.unwrap_or_default();
        if !ctx.json {
            ctx.out.tell(format!("Checking with {context} what deploying changes…"));
        }
        let plan = ctx.call("convert.plan", json!({ "file": file, "choices": choices, "context": context }))?;
        if !ctx.json {
            show_plan(ctx, &plan);
        }
        let (app, on, ns) = (
            plan["app"].as_str().unwrap_or_default().to_string(),
            plan["context"].as_str().unwrap_or_default().to_string(),
            plan["namespace"].as_str().unwrap_or_default().to_string(),
        );
        if !parsed.flag("yes") && !ctx.confirm(&format!("Deploy {app} to {on} in {ns}?"), "--yes")? {
            return Err(Failure::declined("Nothing was deployed."));
        }
        let json_mode = ctx.json;
        let deployed = ctx.follow("convert.deploy", json!({ "planId": plan["id"] }), |o, note| {
            if !json_mode && let Some(line) = note["line"].as_str() {
                o.tell(format!("  {line}"));
            }
        })?;
        if !ctx.json {
            let ready = deployed["ready"].as_bool().unwrap_or(false);
            let id = deployed["appId"].as_str().unwrap_or_default();
            let line = if ready {
                ctx.out.lamp(Tone::Ok, &format!("Deployed {app} to {on}. It's on Quayside's Apps page as {id}."))
            } else {
                let waiting: Vec<String> = deployed["waiting"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                ctx.out.lamp(Tone::Warn, &format!("Deployed {app} to {on}, but {} isn't ready yet. Quayside's Apps page shows why.", convert::and(&waiting)))
            };
            ctx.out.say(line);
        }
        out["plan"] = plan;
        out["deployed"] = deployed;
    }
    if ctx.json {
        ctx.out.json(&out);
    }
    Ok(exit::OK)
}

/// The report: a line for the app, then each item with its lamp, why, and the choice made.
fn report(ctx: &mut Ctx, c: &convert::Conversion) {
    let s = &c.summary;
    ctx.out.say(format!(
        "{} in the {} namespace: {} objects. {} to check, {} that change, {} left out, {} kept.",
        c.app, c.namespace, s.objects, s.check, s.changed, s.left_out, s.kept
    ));
    for i in &c.report {
        let lamp = ctx.out.lamp(lamp(i.verdict), i.verdict.word());
        ctx.out.say(format!("\n{lamp}  {}", i.title));
        ctx.out.say(format!("  {}", i.detail));
        if !i.options.is_empty() {
            let options: Vec<String> = i
                .options
                .iter()
                .map(|o| {
                    let mark = if i.chosen.as_deref() == Some(o.id.as_str()) { "*" } else { " " };
                    format!("{mark}{}", o.id)
                })
                .collect();
            ctx.out.say(format!("  --choose {}=<{}>", i.id, options.join("|").replace(' ', "")));
        }
    }
    ctx.out.say("\nObjects:");
    for f in c.files.iter().filter(|f| !f.objects.is_empty()) {
        let list: Vec<String> = f.objects.iter().map(|o| format!("{} {}", o.kind, o.name)).collect();
        ctx.out.say(format!("  {}: {}", f.path, list.join(", ")));
    }
}

/// What deploying changes, object by object, with each one's diff, as the window shows it.
fn show_plan(ctx: &mut Ctx, p: &Value) {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    ctx.out.say(format!("\nDeploying to {} in {} {}.", s(&p["context"]), s(&p["namespace"]), s(&p["summary"])));
    if p["checked"] == "local" {
        ctx.out.say(format!("The {} namespace isn't there yet, so the cluster checks the objects when they're made.", s(&p["namespace"])));
    }
    for step in p["images"].as_array().into_iter().flatten() {
        let how = match step["how"].as_str() {
            Some("import") => "copied into Quayside's cluster",
            Some("push") => "pushed",
            _ => continue,
        };
        ctx.out.say(format!("  {} is {how}{}.", s(&step["image"]), if step["buildFirst"] == true { ", after it's built" } else { "" }));
    }
    for o in p["objects"].as_array().into_iter().flatten().filter(|o| o["change"] != "unchanged") {
        let word = match o["change"].as_str() {
            Some("added") => "creates",
            Some("removed") => "deletes",
            _ => "changes",
        };
        ctx.out.say(format!("\n{word} {} {}", s(&o["kind"]), s(&o["name"])));
        for line in o["lines"].as_array().into_iter().flatten() {
            let text = s(&line["text"]);
            ctx.out.say(match line["kind"].as_str() {
                Some("add") => format!("  + {text}"),
                Some("remove") => format!("  - {text}"),
                Some("gap") => "  …".to_string(),
                _ => format!("    {text}"),
            });
        }
    }
}

// ───────────── In the app ─────────────

#[derive(Deserialize)]
struct FindParams {
    name: String,
}

/// An app's compose file, by the app's name on the engine in use.
fn find(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: FindParams = req.params()?;
        let (kind, backend) = req.engine().await?;
        let containers = crate::apps::containers(&backend).await?;
        let apps = crate::apps::summarize(&containers, &req.state().data_dir(), kind);
        let app = apps
            .into_iter()
            .find(|a| a.name == params.name)
            .ok_or_else(|| Failure::not_found(format!("There's no app named {} on {}.", convert::shown(&params.name), kind.display_name())))?;
        let file = app
            .file
            .filter(|f| crate::mounts::may_touch(f))
            .ok_or_else(|| Failure::not_found(format!("Quayside doesn't know {}'s compose file. Name the file instead.", app.name)))?;
        Ok(json!({ "file": file }))
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanParams {
    file: String,
    choices: Choices,
    context: String,
}

fn plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: PlanParams = req.params()?;
        let engine = req.engine().await.ok().map(|(kind, _)| kind);
        let id = format!("cli-convert-plan-{:016x}", crate::telemetry::random_u64());
        let (app, cancel, job) = (req.app.clone(), req.cancel.clone(), id.clone());
        let hang_up = tauri::async_runtime::spawn(async move {
            cancel.cancelled().await;
            app.state::<AppState>().cancel_job(&job);
        });
        let planned = commands::kube_convert_plan(req.state(), engine, params.file, params.choices, params.context, id, Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(planned?).unwrap_or_default())
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeployParams {
    plan_id: String,
}

fn deploy(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: DeployParams = req.params()?;
        let id = format!("cli-convert-deploy-{:016x}", crate::telemetry::random_u64());
        let (app, cancel, job) = (req.app.clone(), req.cancel.clone(), id.clone());
        let hang_up = tauri::async_runtime::spawn(async move {
            cancel.cancelled().await;
            app.state::<AppState>().cancel_job(&job);
        });
        let notes = req.notes.clone();
        let lines = Channel::new(move |body| {
            if let InvokeResponseBody::Json(text) = body
                && let Ok(line) = serde_json::from_str::<String>(&text)
            {
                notes.send(json!({ "line": line }));
            }
            Ok(())
        });
        let done = commands::kube_convert_deploy(req.state(), params.plan_id, id, lines, Caller::current()).await;
        hang_up.abort();
        Ok(serde_json::to_value(done?).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_item_equals_option() {
        let p = picks(Some("ports=load-balancer, networks=flat")).unwrap();
        assert_eq!(p.get("ports").map(String::as_str), Some("load-balancer"));
        assert_eq!(p.get("networks").map(String::as_str), Some("flat"));
        assert!(picks(Some("ports")).is_err());
        assert!(picks(Some("=flat")).is_err());
        assert!(picks(None).unwrap().is_empty());
    }

    #[test]
    fn a_folder_without_a_compose_file_is_not_found() {
        let dir = std::env::temp_dir().join(format!("quayside-convert-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut ctx, _, _) = Ctx::test("unused", "");
        let failure = source(&mut ctx, Some(&dir.display().to_string())).unwrap_err();
        assert_eq!(failure.exit_code(), exit::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
