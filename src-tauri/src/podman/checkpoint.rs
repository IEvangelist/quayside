//! Checkpoint and restore with CRIU: a running container's memory and files saved to disk, and the
//! container brought back from that point later, or on another computer from an exported archive.
//! CRIU needs root, so this works with rootful Podman on Linux only; everywhere else the action
//! says why (`super::checkpoint_support` and the notes detection adds from `podman info`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{CHECKPOINT, checkpoint_support, notes, object_name, require};
use crate::{
    engine::{
        Backend, QUERY_TIMEOUT,
        cli::operand,
        error::{EngineError, EngineResult},
        parse::strip_ansi,
        strings,
    },
    streams::{Signal, stream_lines},
    timeline::{self, Actor, Expect, Target},
};

/// CRIU writes a container's whole memory; a large one takes a while.
const CHECKPOINT_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRequest {
    /// Keep the container running after its checkpoint is written.
    #[serde(default)]
    pub leave_running: bool,
    /// Also write the checkpoint to this archive (`.tar.gz`), to restore elsewhere.
    #[serde(default)]
    pub export: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RestoreRequest {
    /// Restore from an exported archive, as a new container, instead of the container's own checkpoint.
    #[serde(default)]
    pub import: Option<String>,
    /// The new container's name, for an import.
    #[serde(default)]
    pub name: Option<String>,
}

/// A checkpoint archive's path: absolute, ending `.tar.gz`, `.tar.zst` or `.tar`.
pub fn archive_path(path: &str, existing: bool) -> EngineResult<PathBuf> {
    let trimmed = path.trim();
    let path = PathBuf::from(trimmed);
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || !path.is_absolute()
        || path.components().any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(EngineError::InvalidInput("Choose the archive by its full path.".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if ![".tar.gz", ".tar.zst", ".tar"].iter().any(|e| lower.ends_with(e)) {
        return Err(EngineError::InvalidInput("Choose a file that ends in .tar.gz.".into()));
    }
    if existing && !path.is_file() {
        return Err(EngineError::InvalidInput(format!("{} isn't there anymore.", path.display())));
    }
    if !existing && !path.parent().is_some_and(Path::is_dir) {
        return Err(EngineError::InvalidInput("Choose a folder that exists.".into()));
    }
    Ok(path)
}

pub fn args_checkpoint(id: &str, request: &CheckpointRequest) -> EngineResult<Vec<String>> {
    let mut args = strings(&["container", "checkpoint"]);
    if request.leave_running {
        args.push("--leave-running".into());
    }
    if let Some(export) = request.export.as_deref().filter(|e| !e.trim().is_empty()) {
        args.push(format!("--export={}", archive_path(export, false)?.display()));
    }
    args.push(operand(id, "container")?);
    Ok(args)
}

pub fn args_restore(id: &str, request: &RestoreRequest) -> EngineResult<Vec<String>> {
    let mut args = strings(&["container", "restore"]);
    match request.import.as_deref().filter(|i| !i.trim().is_empty()) {
        Some(import) => {
            args.push(format!("--import={}", archive_path(import, true)?.display()));
            if let Some(name) = request.name.as_deref().filter(|n| !n.trim().is_empty()) {
                args.push(format!("--name={}", object_name(name, "container")?));
            }
        }
        None => args.push(operand(id, "container")?),
    }
    Ok(args)
}

impl Backend {
    /// Refuses before CRIU is asked, with the reason detection would give: rootless Podman, no
    /// CRIU, or Podman on another computer, where a checkpoint's file would land on its host.
    async fn checkpoint_ready(&self) -> EngineResult<()> {
        require(checkpoint_support(self.kind))?;
        if self.remote().is_some() {
            return Err(crate::engine::remote::refusal(self, CHECKPOINT)
                .unwrap_or_else(|| EngineError::Unsupported("Quayside checkpoints containers only with Podman on this computer.".into())));
        }
        let info = self.run(strings(&["info", "--format", "json"]), QUERY_TIMEOUT).await?;
        let info: Value = serde_json::from_str(info.trim()).unwrap_or_default();
        for note in notes(&info) {
            if note.feature == CHECKPOINT {
                require(note.support)?;
            }
        }
        Ok(())
    }

    /// Runs a checkpoint or restore, sending what Podman prints through `log`; Cancel stops it.
    /// Returns the last line it printed.
    async fn criu(&self, args: Vec<String>, token: CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<String> {
        let mut last = String::new();
        let argv = self.argv(args);
        let run = stream_lines(&self.exe, &argv, token, |signal| {
            if let Signal::Line { text, .. } = signal {
                let line = strip_ansi(&text).trim().to_string();
                if !line.is_empty() {
                    last.clone_from(&line);
                    log(line);
                }
            }
        });
        match tokio::time::timeout(CHECKPOINT_TIMEOUT, run).await {
            Ok(result) => result.map(|()| last),
            Err(_) => Err(EngineError::Timeout(CHECKPOINT_TIMEOUT.as_secs())),
        }
    }

    /// Checkpoints a container as `actor` asked; it stops unless `leave_running`.
    pub async fn checkpoint_as(
        &self,
        id: &str,
        request: &CheckpointRequest,
        token: CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<()> {
        let args = args_checkpoint(id, request)?;
        self.checkpoint_ready().await?;
        let acting = (!request.leave_running).then(|| timeline::acting(self.kind, Target::container(id, None), Expect::Stop, actor.clone()));
        let result = self.criu(args, token, log).await.map(drop);
        if let Err(e) = &result {
            timeline::action_failed(self.kind, id, None, "checkpoint", e, actor);
        }
        drop(acting);
        result
    }

    /// Restores a container from its checkpoint, or a new one from an archive, as `actor` asked.
    /// Returns the container's ID.
    pub async fn restore_as(
        &self,
        id: &str,
        request: &RestoreRequest,
        token: CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<String> {
        let args = args_restore(id, request)?;
        self.checkpoint_ready().await?;
        let target = match request.name.as_deref().filter(|_| request.import.is_some()) {
            Some(name) => Target::container("", Some(name)),
            None => Target::container(id, None),
        };
        let acting = timeline::acting(self.kind, target, Expect::Create, actor.clone());
        let result = self.criu(args, token, log).await;
        if let Err(e) = &result {
            timeline::action_failed(self.kind, id, None, "restore", e, actor);
        }
        drop(acting);
        result
    }
}
