//! Stacks for agents (`crate::stacks`): a path in a git worktree names that worktree's stack, so an
//! agent working in a worktree starts and reads its own copy of the app, never the main checkout's.
//! `start_app` takes such a path, and `get_stack` says where a worktree's stack listens.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{AppAction, AppOp, Consent, Ctx, Spec, Stop, app_plan, ask, preflight_note, run_app_op, spoofs};
use crate::{
    engine::compose::{self, Project},
    features::FeatureId,
    stacks::{self, Stack, apply::port_vars},
};

/// An app's name never holds a slash or a backslash; a path does.
pub(super) fn is_path(app: &str) -> bool {
    app.contains(['/', '\\'])
}

/// The compose file a path names: the file itself, its folder's compose.yaml, or the nearest one in
/// the folders above it, up to the top of its worktree or repository.
pub(super) fn compose_file(path: &str) -> Result<PathBuf, Stop> {
    let raw = path.trim();
    if raw.chars().any(|c| c.is_control() || spoofs(c)) || !Path::new(raw).is_absolute() {
        return Err(Stop::Invalid("Give a full path: the compose file, or a folder in the worktree.".into()));
    }
    let start = Path::new(raw);
    if !crate::mounts::may_touch(raw) || !start.exists() {
        return Err(Stop::Invalid(format!("{raw} isn't a file or folder on this computer.")));
    }
    let top = stacks::git::find(start).map(|c| c.root);
    let mut at = Some(start);
    while let Some(here) = at {
        if let Ok(file) = compose::find_file(here) {
            return Ok(file);
        }
        if top.as_deref().is_none_or(|t| here == t) {
            break;
        }
        at = here.parent();
    }
    Err(Stop::Invalid(format!("There's no compose.yaml in {raw} or the folders above it in its worktree.")))
}

/// The project at `file`, as its stack when it's one: with this connection's data folder and flags.
fn load(ctx: &Ctx, file: &Path) -> Result<Project, Stop> {
    let place = stacks::Place::at(&ctx.host.data_dir(), ctx.host.feature(FeatureId::ParallelStacks));
    Ok(compose::load_at(file, Some(&place))?)
}

/// `web on 127.0.0.1:43000, api on 127.0.0.1:43080`.
fn ports_text(stack: &Stack) -> String {
    stack.ports.iter().map(|p| format!("{} on 127.0.0.1:{}", p.service, p.host)).collect::<Vec<_>>().join(", ")
}

/// start_app with a path: the app in that folder, as its worktree's stack when Parallel stacks
/// makes one. Opening it is part of starting it, so the user is asked once.
pub(super) async fn start_at(ctx: &Ctx, spec: &Spec, path: &str, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let file = compose_file(path)?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let project = load(ctx, &file)?;
    let model = crate::appmodel::build(&project.name, Some(&project), &[], false);
    let (action, title, mut detail, verb, done) = app_plan("start_app", &model, false, on)?;
    match &project.stack {
        Some(stack) if !stack.ports.is_empty() => {
            detail.push_str(&format!(" It's the stack for the worktree {} of {}, on its own ports: {}.", stack.branch, stack.repo_name, ports_text(stack)))
        }
        Some(stack) => detail.push_str(&format!(" It's the stack for the worktree {} of {}.", stack.branch, stack.repo_name)),
        None if stacks::git::find(Path::new(&project.dir)).is_some_and(|c| c.linked()) => detail.push_str(&format!(
            " Its folder is a git worktree, but Parallel stacks is off in Quayside, so it runs as {}, the name its file gives, with the ports the file gives.",
            project.name
        )),
        None => {}
    }
    detail.push_str(&preflight_note(&backend, &project.file).await);
    ask(ctx, spec, engine, title, detail, consent).await?;
    crate::apps::remember(&ctx.host.data_dir(), engine, &project);
    let op = AppOp { action, name: project.name.clone(), file: Some(project.file.clone()), remove_volumes: false };
    let mut reply = run_app_op(ctx, spec, engine, op, verb, done).await?;
    // Read again: a port another program held may have moved as it started.
    if action == AppAction::Up
        && let Ok(Some(stack)) = load(ctx, &file).map(|p| p.stack)
        && !stack.ports.is_empty()
    {
        reply.push_str(&format!(" Its ports: {}. Use the app name {} with the other tools.", ports_text(&stack), project.name));
    }
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StackArgs {
    path: String,
}

/// The stack a worktree runs as: its app's name, where each service listens, the variables its
/// services get, and how much of it runs.
pub(super) async fn get_stack(ctx: &Ctx, a: StackArgs) -> Result<Value, Stop> {
    let file = compose_file(&a.path)?;
    let project = load(ctx, &file)?;
    let Some(stack) = &project.stack else {
        return Err(Stop::Invalid(format!("{} isn't in a linked git worktree, so it runs as {} with the ports its file gives.", file.display(), project.name)));
    };
    let state = match ctx.host.backend() {
        Ok(backend) => crate::apps::containers(&backend).await.ok().map(|all| {
            let live: Vec<&crate::engine::model::Container> = all.iter().filter(|c| c.compose_project.as_deref() == Some(project.name.as_str())).collect();
            let model = crate::appmodel::build(&project.name, Some(&project), &live, false);
            json!({ "phase": model.status.phase, "running": model.running, "services": model.workloads.len() })
        }),
        Err(_) => None,
    };
    Ok(json!({
        "app": project.name,
        "file": project.file,
        "repository": stack.repo_name,
        "repositoryPath": stack.repo,
        "worktree": stack.worktree,
        "branch": stack.branch,
        "ports": stack.ports.iter().map(|p| json!({ "service": p.service, "containerPort": p.container, "protocol": p.protocol, "fileAsks": p.requested, "address": format!("127.0.0.1:{}", p.host) })).collect::<Vec<_>>(),
        "variables": port_vars(&stack.ports).into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        "domains": stack.domains,
        "state": state,
    }))
}
