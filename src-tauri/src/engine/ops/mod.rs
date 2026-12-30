//! Rename, duplicate, commit and export (docs/specs/w1-container-ops.md): what Quayside does with a
//! container besides running it.
//!
//! `wslc` 3.1 has `export` but no `rename` or `commit`, so those run on the `dockerd` in WSL
//! Containers' session (`wslc system session run docker …`), as renames through Quayside's Docker
//! API already do. Exports go there too: `wslc export` refuses a running container
//! (`WSLC_E_CONTAINER_IS_RUNNING`), and the daemon exported a stopped 169 MB container in 0.9 s
//! where `wslc export` took 2.6 s. Apple's containers use their name as their ID, so they can't be
//! renamed, and `container commit` takes no message or author and snapshots a running container
//! rather than pausing it.

pub mod commands;
mod created;
mod duplicate;
mod export;
#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::sync::LazyLock;

use serde::Deserialize;
use tokio_util::sync::CancellationToken;

pub use created::{Omitted, PlannedMount, Purpose, Source, read, source};
pub use duplicate::{DuplicatePlan, DuplicateRequest, MountMode, PlannedPort, VolumeChoice};
pub use export::{ExportProgress, export_path};

use super::{
    ACTION_TIMEOUT, Backend,
    cli::operand,
    error::{EngineError, EngineResult},
    hosts,
    model::*,
    parse::strip_ansi,
};
use crate::streams::{Signal, stream_lines};
use crate::timeline::{self, Actor, Expect, Target};

pub const RENAME: &str = "containers.rename";
pub const DUPLICATE: &str = "containers.duplicate";
pub const COMMIT: &str = "containers.commit";
/// A message and an author on the committed image, and pausing the container while it's written.
pub const COMMIT_DETAILS: &str = "containers.commitDetails";
pub const EXPORT: &str = "containers.export";

pub fn rename_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Apple => Support::Unsupported {
            reason: "Apple containers use their name as their ID, so it can't change. Duplicate the container with a new name instead.".into(),
        },
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman | EngineKind::WindowsContainers => Support::Available,
    }
}

pub fn commit_details_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Apple => Support::Unsupported {
            reason: "Apple containers keep no message or author with a committed image, and take a snapshot of a running container instead of pausing it."
                .into(),
        },
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman | EngineKind::WindowsContainers => Support::Available,
    }
}

/// Docker's Windows engine has no export: `docker export` refuses Windows containers.
pub fn export_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::WindowsContainers => Support::Unsupported {
            reason: "Docker's Windows engine can't export a container's files. Commit the container to an image and save that instead.".into(),
        },
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman | EngineKind::Apple => Support::Available,
    }
}

/// This feature's entries in `engine::capabilities`. Duplicate and commit work on every engine, and
/// export everywhere but Windows containers; they're listed so the UI reads one answer for each
/// action, and detection can override it.
pub fn capabilities(kind: EngineKind) -> Vec<Capability> {
    vec![
        Capability { feature: RENAME, support: rename_support(kind) },
        Capability { feature: DUPLICATE, support: Support::Available },
        Capability { feature: COMMIT, support: Support::Available },
        Capability { feature: COMMIT_DETAILS, support: commit_details_support(kind) },
        Capability { feature: EXPORT, support: export_support(kind) },
    ]
}

/// Refuses an action the engine can't do, with its reason.
fn require(support: Support) -> EngineResult<()> {
    match support {
        Support::Available => Ok(()),
        Support::Unsupported { reason } => Err(EngineError::Unsupported(reason)),
    }
}

/// A container name every engine takes: a letter or number first, then letters, numbers, `_`, `.`
/// and `-`, as Docker requires.
pub fn container_name(value: &str) -> EngineResult<String> {
    let name = value.trim();
    if name.is_empty() {
        return Err(EngineError::InvalidInput("Enter a name for the container.".into()));
    }
    let first = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    if !first || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput("Start the name with a letter or number, then use letters, numbers, _ . and - only.".into()));
    }
    if name.len() > 128 {
        return Err(EngineError::InvalidInput("Keep the name to 128 characters or fewer.".into()));
    }
    Ok(name.to_string())
}

/// Docker's reference grammar for a name to commit to: lowercase path components joined by `.`,
/// `_`, `__` or dashes, an optional registry port, then an optional tag. No digest: a commit makes
/// the image, so it can't name one.
static REFERENCE: LazyLock<regex::Regex> = LazyLock::new(|| {
    let component = r"[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*";
    regex::Regex::new(&format!(r"^{component}(?::[0-9]{{1,5}})?(?:/{component})*(?::[A-Za-z0-9_][A-Za-z0-9_.-]{{0,127}})?$")).expect("a valid pattern")
});

/// The name a commit gives its image, checked.
pub fn commit_reference(value: &str) -> EngineResult<String> {
    let reference = value.trim();
    if reference.is_empty() {
        return Err(EngineError::InvalidInput("Enter a name for the image, like my-app:debug.".into()));
    }
    // The name without its tag; a colon followed by a path is a registry's port, not a tag.
    let name = reference.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(reference, |(name, _)| name);
    if name.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(EngineError::InvalidInput("Image names are lowercase. Only the tag after : can have capital letters.".into()));
    }
    if reference.len() > 255 || !REFERENCE.is_match(reference) {
        return Err(EngineError::InvalidInput("Use a name like my-app:debug or ghcr.io/you/app:1.0, with letters, numbers, . _ - and /.".into()));
    }
    Ok(reference.to_string())
}

/// What a commit writes besides the container's files.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommitSpec {
    /// The new image's name, like `web:debug`.
    pub reference: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    /// Pause the container while the image is written, so its files don't change halfway.
    #[serde(default = "pause_by_default")]
    pub pause: bool,
}

fn pause_by_default() -> bool {
    true
}

/// A commit message or author: free text in one argument, without control characters (a message
/// may have line breaks).
fn commit_text(value: Option<&str>, what: &str, max: usize, lines: bool) -> EngineResult<Option<String>> {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(None) };
    if text.chars().count() > max {
        return Err(EngineError::InvalidInput(format!("Keep the {what} to {max} characters or fewer.")));
    }
    let text = text.replace("\r\n", "\n");
    if text.chars().any(|c| c.is_control() && !(lines && (c == '\n' || c == '\t'))) {
        return Err(EngineError::InvalidInput(format!("The {what} can't contain control characters.")));
    }
    Ok(Some(text))
}

/// WSL Containers' session daemon, for the commands `wslc` doesn't have.
fn session_docker(args: Vec<String>) -> Vec<String> {
    let mut all = hosts::session(&["docker"]);
    all.extend(args);
    all
}

/// WSL Containers' own record of one container's ports and folders on this PC. A commit leaves it
/// out of the image: it describes that container, and in a pushed image it would carry folder paths
/// from this PC. A container made from the image gets a record of its own.
pub const WSLC_METADATA_LABEL: &str = "com.microsoft.wsl.container.metadata";

impl Backend {
    /// `rename`, or the session daemon's on WSL Containers.
    pub fn args_rename(&self, id: &str, name: &str) -> EngineResult<Vec<String>> {
        require(rename_support(self.kind))?;
        let args = vec!["rename".to_string(), operand(id, "container")?, container_name(name)?];
        Ok(if self.kind == EngineKind::Wslc { session_docker(args) } else { args })
    }

    /// Renames a container in place. It keeps its ID, settings and files, and keeps running.
    pub async fn rename(&self, id: &str, name: &str) -> EngineResult<()> {
        let args = self.args_rename(id, name)?;
        self.run(args, ACTION_TIMEOUT).await?;
        if self.kind == EngineKind::Wslc {
            // `wslc list` keeps showing a container's first name; see `wslc::stale_names`.
            super::note_renamed(id);
        }
        Ok(())
    }

    /// `commit` with the message, author and pause the engine takes. Every value is its own
    /// argument (`--message=…`), so nothing in it is read as another option.
    pub fn args_commit(&self, id: &str, spec: &CommitSpec) -> EngineResult<Vec<String>> {
        let id = operand(id, "container")?;
        let reference = commit_reference(&spec.reference)?;
        let message = commit_text(spec.message.as_deref(), "message", 1000, true)?;
        let author = commit_text(spec.author.as_deref(), "author", 200, false)?;
        if self.kind == EngineKind::Apple {
            if message.is_some() || author.is_some() {
                require(commit_details_support(self.kind))?;
            }
            return Ok(vec!["commit".into(), id, reference]);
        }
        let mut args = vec!["commit".to_string(), format!("--pause={}", spec.pause)];
        if let Some(message) = message {
            args.push(format!("--message={message}"));
            // Podman's default OCI format has no field for a message; Docker's format keeps it.
            if self.kind == EngineKind::Podman {
                args.push("--format=docker".into());
            }
        }
        if let Some(author) = author {
            args.push(format!("--author={author}"));
        }
        if self.kind == EngineKind::Wslc {
            args.push(format!("--change=LABEL {WSLC_METADATA_LABEL}="));
        }
        args.extend([id, reference]);
        Ok(if self.kind == EngineKind::Wslc { session_docker(args) } else { args })
    }

    /// Saves a container's files as a new image and returns the image's ID. Podman prints what it
    /// copies as it goes; that comes through `log`.
    pub async fn commit(&self, id: &str, spec: &CommitSpec, token: CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<String> {
        let args = self.argv(self.args_commit(id, spec)?);
        let mut last = String::new();
        stream_lines(&self.exe, &args, token, |signal| {
            if let Signal::Line { text, .. } = signal {
                let line = strip_ansi(&text).trim().to_string();
                if !line.is_empty() {
                    last.clone_from(&line);
                    log(line);
                }
            }
        })
        .await
        .map_err(|e| commit_error(e, spec.pause))?;
        Ok(image_id(&last))
    }

    /// [`rename`](Self::rename) as `actor` asked for it, on the change timeline: the engine's rename
    /// event is theirs, and a rename that fails says why. WSL Containers' events leave a rename out,
    /// so the timeline gets an entry of its own there.
    pub async fn rename_as(&self, id: &str, name: &str, actor: Actor) -> EngineResult<()> {
        let acting = timeline::acting(self.kind, Target::container(id, None), Expect::Rename, actor.clone());
        let result = self.rename(id, name).await;
        match &result {
            Ok(()) => timeline::renamed(self.kind, id, name, actor),
            Err(e) => timeline::action_failed(self.kind, id, None, "rename", e, actor),
        }
        drop(acting);
        result
    }

    /// [`commit`](Self::commit) as `actor` asked for it: the pause and resume it sets off are theirs on
    /// the change timeline, and a commit that fails says why.
    pub async fn commit_as(
        &self,
        id: &str,
        spec: &CommitSpec,
        token: CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<String> {
        let acting = timeline::acting(self.kind, Target::container(id, None), Expect::Commit, actor.clone());
        let result = self.commit(id, spec, token, log).await;
        if let Err(e) = &result {
            timeline::action_failed(self.kind, id, None, "commit", e, actor);
        }
        drop(acting);
        result
    }
}

/// The ID a commit printed last: `sha256:<hex>` from Docker, bare hex from Podman.
pub fn image_id(last_line: &str) -> String {
    let line = last_line.trim();
    let hex = line.trim_start_matches("sha256:");
    if hex.len() >= 12 && hex.bytes().all(|b| b.is_ascii_hexdigit()) { line.to_string() } else { String::new() }
}

/// A commit that couldn't pause the container says to try without pausing.
fn commit_error(error: EngineError, paused: bool) -> EngineError {
    match error {
        // Docker's Windows engine refuses to commit a running container, paused or not.
        EngineError::Command { message, detail } if message.to_ascii_lowercase().contains("does not support commit of a running container") => {
            EngineError::Command {
                message: format!("Windows containers can't be committed while they run. Stop the container, then commit it. ({message})"),
                detail,
            }
        }
        EngineError::Command { message, detail } if paused && message.to_ascii_lowercase().contains("pause") => {
            EngineError::Command { message: format!("The engine couldn't pause the container to commit it. Commit it without pausing. ({message})"), detail }
        }
        other => other,
    }
}
