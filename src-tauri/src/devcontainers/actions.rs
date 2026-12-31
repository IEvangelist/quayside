//! What a dev container's buttons do: Start, Stop and Remove on its containers, and Rebuild through
//! the Dev Container CLI (`tool`). Each is credited in the change timeline to whoever asked, as Apply
//! Changes is: the engine events it sets off are theirs and fold under one entry. A Compose dev
//! container acts through the Compose runner, so it's recorded as that app's start, stop or removal.

use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use super::{
    DevContainerApp,
    tool::{self, Cli, JobEvent, Route, Tracker},
};
use crate::{
    apps::AppAction,
    engine::{
        Backend, ContainerAction, ObjectType,
        error::{EngineError, EngineResult},
        model::ContainerState,
    },
    timeline::{self, Actor, DevAction, Expect, Kind, Scope, Target},
};

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Remove,
    Rebuild,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Op {
    pub action: Action,
    /// The dev container's key (`super::key`).
    pub key: String,
    /// Rebuild: build the image without the cache.
    #[serde(default)]
    pub no_cache: bool,
}

/// Who asked: you in the window, or an agent through a tool.
pub struct Who {
    pub actor: Actor,
    pub tool: Option<String>,
}

fn check(token: &CancellationToken) -> EngineResult<()> {
    if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

/// Runs an action on a dev container, its output through `on_event`. Rebuild needs the CLI and its
/// route to the engine (`tool::route`). An agent's rebuild (`checked`, what its request was checked
/// against: `config::read_checked`) reads devcontainer.json and the files it names again just before
/// the CLI does, and refuses when any changed. Returns a sentence saying what happened.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    backend: &Backend,
    dev: &DevContainerApp,
    op: &Op,
    who: Who,
    rebuild: Option<(&Cli, &Route)>,
    checked: Option<&crate::engine::compose::Inputs>,
    token: &CancellationToken,
    on_event: &mut (dyn FnMut(JobEvent) + Send),
) -> EngineResult<String> {
    let info = &dev.devcontainer;
    let name = dev.app.name.as_str();
    let engine = backend.kind;
    if op.action == Action::Rebuild {
        let (cli, route) = rebuild.ok_or_else(|| EngineError::Unsupported("Rebuild needs the Dev Container CLI.".into()))?;
        if info.problem.is_some() || info.config_missing {
            return Err(EngineError::InvalidInput(format!("Fix {name}'s devcontainer.json first: the Dev Container CLI can't build from it as it is.")));
        }
        if let Some(checked) = checked {
            let (_, now) = super::config::read_checked(&info.config_file, &info.folder);
            if let Some(changed) = checked.changed(&now) {
                return Err(EngineError::InvalidInput(format!(
                    "{} changed after {name}'s rebuild was checked, so Quayside didn't run it. Ask again to see what it does now.",
                    changed.display()
                )));
            }
        }
        let target = tool::Target { folder: &info.folder, config: &info.config_file, has_container: dev.has_container() };
        let args = tool::up_args(cli, route, &target, op.no_cache);
        let mut tracker = Tracker::new(tool::plan(info.config.as_ref(), target.has_container));
        let acting = timeline::acting(engine, Target::app(&info.timeline_app), Expect::Recreate, who.actor.clone());
        let result = tool::run(backend, cli, route, args, &mut tracker, token, on_event).await;
        // The container it left, by name, for the timeline.
        let left = match &result {
            Ok(Some(id)) => crate::apps::containers(backend).await.ok().and_then(|all| all.into_iter().find(|c| timeline::same_id(&c.id, id)).map(|c| c.name)),
            _ => None,
        };
        let action = DevAction {
            app: &info.timeline_app,
            kind: Kind::Rebuild,
            done: "Rebuilt the dev container",
            failed: "Couldn't rebuild the dev container",
            container: left.as_deref(),
            tool: who.tool.as_deref(),
        };
        timeline::dev_container_done(engine, action, &acting, result.as_ref().err());
        drop(acting);
        return result.map(|_| format!("Rebuilt {name}."));
    }

    let mut log = |line: String| on_event(JobEvent::Log { lines: vec![line] });
    if let Some(project) = &info.compose_project {
        let app_action = match op.action {
            Action::Start => AppAction::Start,
            Action::Stop => AppAction::Stop,
            _ => AppAction::Down,
        };
        let scope = Scope { tool: who.tool.clone(), ..Scope::new(who.actor.clone()) };
        let work: std::pin::Pin<Box<dyn Future<Output = EngineResult<()>> + Send + '_>> = if app_action == AppAction::Down {
            Box::pin(crate::apps::down(backend, project, None, false, token, &mut log))
        } else {
            Box::pin(crate::apps::lifecycle(backend, project, None, app_action, token, &mut log))
        };
        timeline::app_op(engine, project, app_action, false, scope, work).await?;
    } else {
        let (expect, done, failed) = match op.action {
            Action::Start => (Expect::Start, "Started the dev container", "Couldn't start the dev container"),
            Action::Stop => (Expect::Stop, "Stopped the dev container", "Couldn't stop the dev container"),
            _ => (Expect::Remove, "Removed the dev container", "Couldn't remove the dev container"),
        };
        let containers = dev.containers();
        if containers.is_empty() {
            return Err(EngineError::InvalidInput(format!("{name} has no container yet. Open it in VS Code, or Rebuild, to create one.")));
        }
        let acting = timeline::acting(engine, Target::app(&info.timeline_app), expect, who.actor.clone());
        let mut result = Ok(());
        for (id, container, state) in &containers {
            if let Err(e) = check(token) {
                result = Err(e);
                break;
            }
            let running = *state == Some(ContainerState::Running);
            let step = match op.action {
                Action::Start if !running => backend.container_action(id, ContainerAction::Start).await.map(|()| "started"),
                Action::Stop if running => backend.container_action(id, ContainerAction::Stop).await.map(|()| "stopped"),
                Action::Remove => backend.remove(ObjectType::Container, id, true).await.map(|()| "removed"),
                _ => continue,
            };
            match step {
                Ok(word) => log(format!("{container} | {word}")),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let action =
            DevAction { app: &info.timeline_app, kind: Kind::Action, done, failed, container: containers.first().map(|c| c.1), tool: who.tool.as_deref() };
        timeline::dev_container_done(engine, action, &acting, result.as_ref().err());
        drop(acting);
        result?;
    }
    Ok(match op.action {
        Action::Start => format!("Started {name}."),
        Action::Stop => format!("Stopped {name}."),
        _ => format!("Removed {name}'s containers. Its folder and devcontainer.json stay, and Rebuild creates it again."),
    })
}
