//! The Bake tools. Agents read a Bake definition's targets, groups and variables, and bake targets
//! after the user allows it. Each target joins the build history and shows on the Builds page, as
//! a run from the Bake page does. Variable values and build arguments go through the same masking
//! as every tool result, so a token passed in from the environment stays hidden.

use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{Consent, Ctx, Job, Spec, Stop, ask, still_active, visible};
use crate::{
    buildkit::run::{self, BakeRequest, RunReport},
    builds::BuildStatus,
    engine::{
        bake::{self, BakeDefinition, BakeSource, RunOptions},
        model::Support,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BakeArgs {
    path: String,
    targets: Option<Vec<String>>,
    no_cache: Option<bool>,
}

/// A Bake file, or a folder Bake reads its own files in, as an absolute path.
fn source_of(path: &str) -> Result<BakeSource, Stop> {
    let raw = path.trim();
    if raw.chars().any(char::is_control) || !Path::new(raw).is_absolute() {
        return Err(Stop::Invalid("Give the full path of a docker-bake.hcl, docker-bake.json or Compose file, or of the folder it's in.".into()));
    }
    let p = Path::new(raw);
    if p.is_dir() {
        return Ok(BakeSource { folder: raw.to_string(), files: Vec::new() });
    }
    match p.parent().filter(|_| p.is_file()) {
        Some(folder) => Ok(BakeSource { folder: folder.to_string_lossy().into_owned(), files: vec![raw.to_string()] }),
        None => Err(Stop::Invalid(format!("Nothing's at {}.", visible(raw)))),
    }
}

fn supported(engine: crate::engine::model::EngineKind) -> Result<(), Stop> {
    match bake::bake_support(engine) {
        Support::Unsupported { reason } => Err(Stop::Invalid(reason)),
        Support::Available => Ok(()),
    }
}

fn definition_json(d: &BakeDefinition) -> Value {
    let targets: Vec<Value> = d
        .targets
        .iter()
        .map(|t| {
            let args: BTreeMap<&str, &str> = t.args.iter().map(|a| (a.key.as_str(), a.value.as_deref().unwrap_or(""))).collect();
            json!({
                "name": t.name,
                "description": t.description,
                "context": t.context,
                "dockerfile": if t.dockerfile_inline.is_some() { Some("(inline)".to_string()) } else { t.dockerfile.clone() },
                "stage": t.stage,
                "tags": t.tags,
                "platforms": t.platforms,
                "builds_on": t.depends_on,
                "args": args,
                "groups": t.groups,
            })
        })
        .collect();
    let groups: BTreeMap<&str, &Vec<String>> = d.groups.iter().map(|g| (g.name.as_str(), &g.targets)).collect();
    let variables: BTreeMap<&str, &str> = d.variables.iter().map(|v| (v.name.as_str(), v.value.as_deref().unwrap_or(""))).collect();
    json!({ "folder": d.folder, "files": d.files, "default": d.default_targets, "targets": targets, "groups": groups, "variables": variables, "notes": d.notes })
}

pub(super) async fn list_targets(ctx: &Ctx, a: ReadArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    supported(backend.kind)?;
    let def = run::read(&backend, &source_of(&a.path)?).await?;
    Ok(definition_json(&def))
}

/// One line for the Activity panel per target that finishes.
fn finished_lines(before: &[(String, BuildStatus)], report: &RunReport) -> Vec<String> {
    report
        .targets
        .iter()
        .filter(|t| t.status != BuildStatus::Running && !before.contains(&(t.name.clone(), t.status)))
        .map(|t| match (&t.progress.error, t.status) {
            (Some(why), _) => format!("{} failed: {why}", t.name),
            (None, BuildStatus::Succeeded) => format!("{} built", t.name),
            (None, BuildStatus::Failed) => format!("{} failed", t.name),
            (None, BuildStatus::Cancelled) => format!("{} stopped", t.name),
            (None, _) => format!("{} cut short", t.name),
        })
        .collect()
}

pub(super) async fn bake_targets(ctx: &Ctx, spec: &Spec, a: BakeArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    supported(engine)?;
    let request = BakeRequest {
        source: source_of(&a.path)?,
        targets: a.targets.unwrap_or_default().iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
        options: RunOptions { builder: None, no_cache: a.no_cache.unwrap_or(false), pull: false },
    };
    let plan = run::plan(&backend, &request).await?;
    let names: Vec<String> = plan.targets.iter().map(|t| t.name.clone()).collect();
    let what = if request.targets.is_empty() { "the default group".to_string() } else { bake::list_words(&request.targets) };
    let tags: Vec<&str> = plan.targets.iter().flat_map(|t| t.tags.iter().map(String::as_str)).collect();
    let detail = format!(
        "Builds {} on {on} with docker buildx bake, in {}. Each target shows on the Builds page and joins its history.{}",
        bake::list_words(&names),
        plan.folder.display(),
        if tags.is_empty() {
            String::new()
        } else {
            format!(" Images tagged {} are replaced.", bake::list_words(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>()))
        }
    );
    ask(ctx, spec, engine, format!("Bake {what}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;

    let job = Job::start(ctx, engine, "task", format!("Bake {what}"), format!("Baked {what}"))?;
    let ids: Vec<String> = (0..plan.targets.len()).map(|i| format!("{}-{i}", job.id)).collect();
    // Each target's build is a job too, so the Builds page shows it running, and stopping any of
    // them stops the run, as with a run from the Bake page.
    let done = CancellationToken::new();
    for id in &ids {
        if let Ok(own) = ctx.host.start_job(id) {
            let (run, done) = (job.token.clone(), done.clone());
            tokio::spawn(async move {
                tokio::select! {
                    _ = own.cancelled() => run.cancel(),
                    _ = done.cancelled() => {}
                }
            });
        }
    }
    let mut log = job.logger();
    let mut seen: Vec<(String, BuildStatus)> = Vec::new();
    let result = run::execute(&backend, &ctx.host.data_dir(), &job.id, &plan, &ids, job.token.clone(), |report| {
        for line in finished_lines(&seen, report) {
            log(line);
        }
        seen = report.targets.iter().map(|t| (t.name.clone(), t.status)).collect();
    })
    .await;
    done.cancel();
    for id in &ids {
        ctx.host.finish_job(id);
    }
    job.finish(&result);
    let report = result?;
    let steps: usize = report.targets.iter().map(|t| t.progress.steps.len()).sum();
    let cached: usize = report.targets.iter().map(|t| t.progress.steps.iter().filter(|s| s.status == crate::engine::build::StepStatus::Cached).count()).sum();
    let builds: Vec<String> = report.targets.iter().map(|t| format!("{} (build {})", t.name, t.build)).collect();
    Ok(format!(
        "Baked {} on {on}; {cached} of {steps} steps came from the cache. In the build history: {}. get_build reads each one's steps and log.",
        bake::list_words(&names),
        builds.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_an_absolute_file_or_folder() {
        assert!(matches!(source_of("docker-bake.hcl"), Err(Stop::Invalid(_))), "a relative path is refused");
        let dir = std::env::temp_dir().join(format!("quayside-mcp-bake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("docker-bake.hcl");
        std::fs::write(&file, "target \"app\" {}\n").unwrap();
        let folder = source_of(&dir.display().to_string()).ok().unwrap();
        assert!(folder.files.is_empty() && folder.folder == dir.display().to_string());
        let one = source_of(&file.display().to_string()).ok().unwrap();
        assert_eq!(one.files, [file.display().to_string()]);
        assert!(matches!(source_of(&dir.join("missing.hcl").display().to_string()), Err(Stop::Invalid(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn variables_and_arguments_are_keyed_so_secrets_are_masked() {
        let def = BakeDefinition {
            folder: "C:\\src\\shop".into(),
            files: Vec::new(),
            targets: Vec::new(),
            groups: Vec::new(),
            variables: vec![
                bake::BakeVariable { name: "NPM_TOKEN".into(), value: Some("npm_abcdefghijklmnopqrstuvwxyz0123456789".into()), description: None },
                bake::BakeVariable { name: "TAG".into(), value: Some("2.4.0".into()), description: None },
            ],
            default_targets: Vec::new(),
            notes: Vec::new(),
            took_ms: 0,
        };
        let mut value = definition_json(&def);
        crate::mcp::redact::json(&mut value);
        assert_eq!(value["variables"]["NPM_TOKEN"], crate::mcp::redact::MASK);
        assert_eq!(value["variables"]["TAG"], "2.4.0");
    }
}
