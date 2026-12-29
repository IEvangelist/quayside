//! Reading a Bake definition, and running it with each target recorded in the build history, so
//! every target has its own steps, log and outcome there and can be run again on its own.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    builds::{BakeOrigin, BuildLog, BuildStatus},
    engine::{
        Backend, EnvVar,
        bake::{self, BakeDefinition, BakeProgress, BakeSource, BakeTarget, Route, RunOptions},
        build::{BuildProgress, BuildSpec, StepStatus},
        cli,
        error::{EngineError, EngineResult},
    },
    streams::{Signal, stream_lines_in},
};

/// Reading a definition runs Buildx a few times; a large one with remote contexts takes a while.
const READ_TIMEOUT: Duration = Duration::from_secs(90);

/// A docker CLI without Buildx says so in its own words; this says what to do.
fn explain(e: EngineError) -> EngineError {
    match e {
        EngineError::Command { message, detail } if message.contains("is not a docker command") || message.contains("unknown command") => {
            EngineError::Command {
                message: "Bake needs Buildx, the docker CLI's build plugin. Install Buildx where Docker Engine runs, then read the file again.".into(),
                detail: detail.or(Some(message)),
            }
        }
        other => other,
    }
}

fn unknown_flag(e: &EngineError) -> bool {
    matches!(e, EngineError::Command { message, .. } if message.to_lowercase().contains("unknown flag"))
}

/// Reads a definition: every target and group, the default group and the variables. Bake runs in
/// the definition's folder, so relative paths in it start there.
pub async fn read(backend: &Backend, source: &BakeSource) -> EngineResult<BakeDefinition> {
    let started = Instant::now();
    let (folder, files) = source.checked()?;
    let run = |args: Vec<String>| {
        let (folder, argv) = (folder.clone(), backend.argv(args));
        async move { cli::run_in(&backend.exe, &argv, &folder, READ_TIMEOUT).await }
    };
    // Naming targets makes `--print` print the names asked for as its `default` group, so the
    // real one comes from a `--print` of nothing, read alongside the list.
    let (listed, variables, default) =
        tokio::join!(run(backend.args_bake_list(&files)?), run(backend.args_bake_variables(&files)?), run(backend.args_bake_print(&files, &[])?));
    let mut notes = Vec::new();
    let listed = match listed {
        Ok(out) => bake::parse_list(&out)?,
        Err(e) if unknown_flag(&e) => {
            notes.push("This Buildx can't list every target, so Quayside shows the default group. Buildx 0.17 or later lists them all.".to_string());
            Vec::new()
        }
        Err(e) => return Err(explain(e)),
    };
    let default = match default {
        Ok(out) => Some(bake::parse_print(&out, &folder)?),
        // Without a default group, a definition's other targets are still worth showing.
        Err(e) if listed.is_empty() => return Err(explain(e)),
        Err(_) => None,
    };
    let names: Vec<String> = listed.iter().filter(|l| l.name != "default").map(|l| l.name.clone()).collect();
    let named = if names.is_empty() {
        bake::Printed::default()
    } else {
        bake::parse_print(&run(backend.args_bake_print(&files, &names)?).await.map_err(explain)?, &folder)?
    };
    let variables = variables.map(|out| bake::parse_variables(&out)).unwrap_or_default();
    let mut def = bake::definition(&folder, &files, &listed, named, default, variables);
    def.notes = notes;
    def.took_ms = started.elapsed().as_millis() as u64;
    Ok(def)
}

/// A run to start.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BakeRequest {
    pub source: BakeSource,
    /// Targets or groups; none builds the default group.
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub options: RunOptions,
}

/// What a run builds, dependencies first.
#[derive(Debug, Clone)]
pub struct Plan {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
    pub asked: Vec<String>,
    pub targets: Vec<BakeTarget>,
    pub options: RunOptions,
}

/// Works out what a run builds: the targets asked for, groups expanded, and every target they
/// build on.
pub async fn plan(backend: &Backend, request: &BakeRequest) -> EngineResult<Plan> {
    let (folder, files) = request.source.checked()?;
    let asked: Vec<String> = request.targets.iter().map(|t| bake::checked_name(t)).collect::<EngineResult<_>>()?;
    let args = backend.argv(backend.args_bake_print(&files, &asked)?);
    let out = cli::run_in(&backend.exe, &args, &folder, READ_TIMEOUT).await.map_err(explain)?;
    let def = bake::definition(&folder, &files, &[], bake::parse_print(&out, &folder)?, None, Vec::new());
    let everything: Vec<String> = def.targets.iter().map(|t| t.name.clone()).collect();
    let targets: Vec<BakeTarget> = bake::run_order(&def, &everything).iter().filter_map(|n| def.targets.iter().find(|t| &t.name == n).cloned()).collect();
    if targets.is_empty() {
        return Err(EngineError::InvalidInput("Bake found nothing to build there.".into()));
    }
    Ok(Plan { folder, files, asked, targets, options: request.options.clone() })
}

/// One target's part of a run.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TargetRun {
    pub name: String,
    /// Its record in the build history.
    pub build: String,
    pub status: BuildStatus,
    pub progress: BuildProgress,
}

/// A run's progress, sent as it changes and once more when it ends.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub run: String,
    pub targets: Vec<TargetRun>,
    /// An error no target owns, such as a definition Bake couldn't read.
    pub error: Option<String>,
    pub finished: bool,
}

/// The settings a target's record keeps: what the definition gave it, as the Builds page shows
/// a build's settings.
fn spec_of(t: &BakeTarget, options: &RunOptions) -> BuildSpec {
    BuildSpec {
        context: t.context_path.clone().unwrap_or_else(|| t.context.clone()),
        dockerfile: t.dockerfile_path.clone(),
        tags: t.tags.clone(),
        build_args: t.args.iter().filter_map(|a| Some(EnvVar { key: a.key.clone(), value: a.value.clone()? })).collect(),
        target: t.stage.clone(),
        no_cache: options.no_cache || t.no_cache,
        pull: options.pull || t.pull,
        secrets: Vec::new(),
        platform: (t.platforms.len() == 1).then(|| t.platforms[0].clone()),
        builder: options.builder.clone().filter(|b| !b.trim().is_empty()),
        cache_from: Vec::new(),
        cache_to: None,
    }
}

fn finished_cleanly(p: &BuildProgress) -> bool {
    !p.steps.is_empty() && p.steps.iter().all(|s| matches!(s.status, StepStatus::Done | StepStatus::Cached))
}

/// Runs a plan, recording target `plan.targets[i]` as build `ids[i]`. Progress goes to
/// `on_progress` in batches; each target's log takes the lines about it and the lines about the
/// whole run.
pub async fn execute(
    backend: &Backend,
    data_dir: &Path,
    run_id: &str,
    plan: &Plan,
    ids: &[String],
    token: CancellationToken,
    mut on_progress: impl FnMut(&RunReport),
) -> EngineResult<RunReport> {
    let names: Vec<String> = plan.targets.iter().map(|t| t.name.clone()).collect();
    for target in &plan.targets {
        crate::org::allow::check_bake_target(backend.kind, target)?;
    }
    let load = crate::engine::builders::keeps_images(backend, plan.options.builder.as_deref()).await;
    let metadata = std::env::temp_dir().join(format!("quayside-bake-{run_id}.json"));
    let _ = std::fs::remove_file(&metadata);
    let args = backend.argv(backend.args_bake_run(&plan.files, &plan.asked, &plan.options, load, &metadata)?);

    let mut logs: Vec<BuildLog> = Vec::with_capacity(plan.targets.len());
    for (t, id) in plan.targets.iter().zip(ids) {
        let origin = BakeOrigin {
            folder: plan.folder.to_string_lossy().into_owned(),
            files: plan.files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
            target: t.name.clone(),
            asked: plan.asked.clone(),
            run: run_id.to_string(),
            dockerfile_inline: t.dockerfile_inline.clone(),
            platforms: t.platforms.clone(),
            builder: plan.options.builder.clone().filter(|b| !b.trim().is_empty()),
        };
        logs.push(BuildLog::start_from(data_dir, id, backend.kind, &spec_of(t, &plan.options), Some(origin))?);
    }

    let mut progress = BakeProgress::new(&names);
    let mut dirty = vec![false; names.len()];
    let mut report = RunReport {
        run: run_id.to_string(),
        targets: names
            .iter()
            .zip(ids)
            .map(|(name, id)| TargetRun { name: name.clone(), build: id.clone(), status: BuildStatus::Running, progress: BuildProgress::default() })
            .collect(),
        error: None,
        finished: false,
    };
    on_progress(&report);
    let result = stream_lines_in(&backend.exe, &args, &plan.folder, token, |signal| match signal {
        Signal::Line { text, .. } => {
            let (route, changed) = progress.apply(&text);
            match route {
                Route::Target(t) => {
                    logs[t].line(&text);
                    dirty[t] |= changed;
                }
                Route::All => {
                    for log in logs.iter_mut() {
                        log.line(&text);
                    }
                    if changed {
                        dirty.iter_mut().for_each(|d| *d = true);
                    }
                }
            }
        }
        Signal::Tick if dirty.contains(&true) => {
            for (i, d) in dirty.iter_mut().enumerate().filter(|(_, d)| **d) {
                logs[i].progress(&progress.targets[i]);
                report.targets[i].progress = progress.targets[i].clone();
                *d = false;
            }
            report.error = progress.error.clone();
            on_progress(&report);
        }
        _ => {}
    })
    .await;

    let results = bake::parse_metadata(&std::fs::read_to_string(&metadata).unwrap_or_default());
    let _ = std::fs::remove_file(&metadata);
    let outcomes: Vec<EngineResult<()>> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let p = &progress.targets[i];
            match &result {
                Ok(()) => Ok(()),
                Err(EngineError::Cancelled) => Err(EngineError::Cancelled),
                Err(e) if progress.failed.contains(&i) || p.error.is_some() => {
                    Err(EngineError::Command { message: p.error.clone().unwrap_or_else(|| e.to_string()), detail: None })
                }
                // It finished before another target failed.
                Err(_) if results.contains_key(name) || progress.exported(i) || finished_cleanly(p) => Ok(()),
                // Nothing names a target: the run itself failed.
                Err(e) if progress.failed.is_empty() => {
                    Err(EngineError::Command { message: progress.error.clone().unwrap_or_else(|| e.to_string()), detail: None })
                }
                // Bake stopped it when another target failed.
                Err(_) => Err(EngineError::Cancelled),
            }
        })
        .collect();
    let images = if outcomes.iter().any(Result::is_ok) { backend.images().await.ok() } else { None };
    for ((i, log), outcome) in logs.into_iter().enumerate().zip(&outcomes) {
        let mut shown = progress.targets[i].clone();
        if outcome.is_ok() {
            shown.complete();
        } else {
            shown.cancel_running();
        }
        let mut log = log;
        log.note_buildkit_ref(results.get(&names[i]).and_then(|r| r.buildkit_ref.clone()));
        let image_id = match (outcome, &images) {
            (Ok(()), Some(images)) => plan.targets[i].tags.first().and_then(|tag| crate::builds::image_tagged(images, tag)),
            _ => None,
        };
        log.finish(&shown, outcome, image_id);
        report.targets[i].status = match outcome {
            Ok(()) => BuildStatus::Succeeded,
            Err(EngineError::Cancelled) => BuildStatus::Cancelled,
            Err(_) => BuildStatus::Failed,
        };
        report.targets[i].progress = shown;
    }
    report.error = progress.error.clone();
    report.finished = true;
    on_progress(&report);
    match result {
        Ok(()) => Ok(report),
        Err(EngineError::Cancelled) => Err(EngineError::Cancelled),
        Err(e) => {
            let failed: Vec<String> = report.targets.iter().filter(|t| t.status == BuildStatus::Failed).map(|t| t.name.clone()).collect();
            let first = report.targets.iter().find(|t| t.status == BuildStatus::Failed).and_then(|t| t.progress.error.clone());
            let message = match (failed.as_slice(), first) {
                ([one], Some(why)) => format!("{one} failed: {why}"),
                ([], _) => report.error.clone().unwrap_or_else(|| e.to_string()),
                (many, _) => format!("{} failed.", crate::engine::bake::list_words(many)),
            };
            Err(EngineError::Command { message, detail: e.detail().map(str::to_string) })
        }
    }
}
