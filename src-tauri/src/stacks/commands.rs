//! The window's commands for stacks: the Compose override that runs one from a terminal, and
//! removing one with everything it made.

use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, State, ipc::Channel};

use crate::{
    apps::AppAction,
    engine::{
        compose,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverrideFile {
    /// Where the override was written.
    pub path: String,
    /// The `docker compose` command that runs the stack from a terminal.
    pub command: String,
}

/// A name from the window, cut short and without control characters, to repeat in a message.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// Writes a stack's Compose override into Quayside's data folder and returns the `docker compose`
/// command that runs the stack the way Quayside does.
#[crate::telemetry::command]
pub fn stack_override(state: State<'_, AppState>, file: String) -> EngineResult<OverrideFile> {
    write_override(&state.data_dir(), Path::new(file.trim()), compose::load)
}

pub fn write_override(data_dir: &Path, file: &Path, load: impl FnOnce(&Path) -> EngineResult<compose::Project>) -> EngineResult<OverrideFile> {
    if !file.is_absolute() {
        return Err(EngineError::InvalidInput("Give the compose file's full path.".into()));
    }
    let project = load(file)?;
    let text = super::apply::override_yaml(&project).ok_or_else(|| {
        EngineError::InvalidInput(format!("{} isn't a stack: its compose file isn't in a git worktree, or Parallel stacks is off.", project.name))
    })?;
    let path = super::override_path(data_dir, &project.name);
    crate::persist::write_atomic(&path, text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", path.display())))?;
    let path = path.to_string_lossy().into_owned();
    Ok(OverrideFile { command: super::apply::compose_command(&project, &path), path })
}

/// Removes a stack and everything it made, its volumes and their data included, even after its
/// worktree is gone; then forgets it, with its ports and its Compose override.
#[crate::telemetry::command]
pub async fn stack_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: EngineKind,
    name: String,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    let data_dir = state.data_dir();
    let name = name.trim().to_string();
    let found = super::recorded(&data_dir)
        .into_iter()
        .find(|r| r.engine == engine && r.name == name)
        .ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no stack named {} on {}.", shown(&name), engine.display_name())))?;
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    crate::watch::before_app_action(&app, engine, &name, AppAction::Down);
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    // With its worktree gone, what it made comes from its record (`stacks::leftovers`).
    let project = compose::load(Path::new(&found.file)).ok().filter(|p| p.name == name);
    let scope = crate::timeline::Scope::new(crate::timeline::Actor::You);
    let work = crate::apps::down(&backend, &name, project.as_ref(), true, &token, &mut log);
    let result = crate::timeline::app_op(engine, &name, AppAction::Down, true, scope, work).await;
    state.finish_job(&job_id);
    result?;
    crate::apps::forget(&data_dir, engine, &name);
    let _ = std::fs::remove_file(super::override_path(&data_dir, &name));
    Ok(())
}
