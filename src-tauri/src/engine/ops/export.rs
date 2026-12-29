//! Export Filesystem: a container's files as one tar, streamed from the engine's `export` into the
//! file the user picked, with progress every 100 ms and Cancel. The tar goes to `<file>.partial`
//! first and takes its name once it's complete, so a cancelled or failed export leaves nothing
//! behind, and an existing file is only replaced by a finished one.

use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::session_docker;
use crate::engine::{
    Backend, cli,
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
    strings,
};

/// How often progress goes to the window.
const TICK: Duration = Duration::from_millis(100);
/// How long the engine may take to measure the container: it walks every file.
const SIZE_TIMEOUT: Duration = Duration::from_secs(120);
const CHUNK: usize = 256 << 10;
/// Only the end of stderr is kept: that's where the error is.
const STDERR_TAIL: usize = 64 << 10;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub bytes: u64,
    /// The container's files on disk (`SizeRootFs`), which the tar comes within a few percent of;
    /// `None` until the engine says, or where it can't.
    pub total: Option<u64>,
}

/// Where an export may be written: a `.tar` file at an absolute path on this PC, in a folder that
/// exists. The path comes from a save dialog, but the webview isn't trusted, so this can't become a
/// general file writer. A network share is refused: writing there signs Windows in to that host.
pub fn export_path(raw: &str) -> EngineResult<PathBuf> {
    let raw = raw.trim();
    let path = PathBuf::from(raw);
    if raw.is_empty() || !path.is_absolute() {
        return Err(EngineError::InvalidInput("Choose where to save the export.".into()));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) || raw.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("That isn't a path Quayside can save to.".into()));
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")) {
        return Err(EngineError::InvalidInput("Exports are saved as .tar files.".into()));
    }
    if !crate::mounts::may_touch(raw) {
        return Err(EngineError::InvalidInput("Quayside doesn't write exports to network shares. Choose a folder on this PC.".into()));
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(EngineError::InvalidInput("That folder doesn't exist. Choose another.".into()));
    }
    if path.is_dir() {
        return Err(EngineError::InvalidInput("That's a folder. Choose a file name ending in .tar.".into()));
    }
    Ok(path)
}

/// The file an export writes until it's complete.
pub fn partial_of(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(".partial");
    PathBuf::from(name)
}

impl Backend {
    /// `export` to stdout: the session daemon's on WSL Containers.
    pub fn args_export(&self, id: &str) -> EngineResult<Vec<String>> {
        if let Support::Unsupported { reason } = super::export_support(self.kind) {
            return Err(EngineError::Unsupported(reason));
        }
        let args = vec!["export".to_string(), cli::operand(id, "container")?];
        Ok(if self.kind == EngineKind::Wslc { session_docker(args) } else { args })
    }

    /// `inspect --size` for the container's files on disk, where the engine reports it.
    pub fn args_export_size(&self, id: &str) -> EngineResult<Option<Vec<String>>> {
        let id = cli::operand(id, "container")?;
        let format = "{{.SizeRootFs}}";
        Ok(match self.kind {
            EngineKind::Docker => Some(strings(&["inspect", "--type", "container", "--size", "--format", format, &id])),
            EngineKind::Podman => Some(strings(&["container", "inspect", "--size", "--format", format, &id])),
            EngineKind::Wslc => Some(session_docker(strings(&["inspect", "--type", "container", "--size", "--format", format, &id]))),
            // Quayside's Docker API for Apple's containers reports no sizes; Docker's Windows engine
            // doesn't export at all.
            EngineKind::Apple | EngineKind::WindowsContainers => None,
        })
    }
}

/// Writes container `id`'s files to `path` as a tar and returns its size. `progress` hears how far
/// it's got every 100 ms, and once more at the end.
pub async fn export(
    backend: &Backend,
    id: &str,
    path: &Path,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(ExportProgress) + Send),
) -> EngineResult<u64> {
    let _live = crate::streams::live();
    let args = backend.argv(backend.args_export(id)?);
    let size = backend.args_export_size(id)?.map(|a| backend.argv(a));
    let partial = partial_of(path);
    let started = crate::telemetry::start();
    // Podman holds a container's lock for the whole export and `inspect` waits for it, so the size
    // there comes first. Elsewhere it's read alongside, and the export doesn't wait for it.
    let (size, total) = if backend.kind == EngineKind::Podman {
        tokio::select! {
            _ = token.cancelled() => return Err(EngineError::Cancelled),
            total = measure(&backend.exe, size) => (None, total),
        }
    } else {
        (size, None)
    };
    let result = stream(backend, &args, size, total, path, token, progress).await;
    crate::telemetry::process(crate::telemetry::CallKind::Stream, &backend.exe, &args, started, result.as_ref().map(|_| None));
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}

async fn measure(exe: &Path, size: Option<Vec<String>>) -> Option<u64> {
    let out = cli::run(exe, &size?, SIZE_TIMEOUT).await.ok()?;
    out.trim().parse::<u64>().ok().filter(|n| *n > 0)
}

async fn stream(
    backend: &Backend,
    args: &[String],
    size: Option<Vec<String>>,
    total: Option<u64>,
    path: &Path,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(ExportProgress) + Send),
) -> EngineResult<u64> {
    let partial = partial_of(path);
    let file = tokio::fs::File::create(&partial).await.map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", path.display())))?;
    let mut out = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut child = cli::command(&backend.exe, args).spawn()?;
    cli::contain(&child);
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill().await;
        return Err(EngineError::Io("Quayside couldn't read the engine's output.".into()));
    };
    // Stderr drains beside stdout, so a chatty engine can't block on a full pipe.
    let errors = tokio::spawn(async move {
        let mut tail = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > STDERR_TAIL {
                tail.drain(..tail.len() - STDERR_TAIL);
            }
        }
        String::from_utf8_lossy(&tail).into_owned()
    });

    let mut sized = size.is_none();
    let measured = measure(&backend.exe, size);
    let mut measured = std::pin::pin!(measured);
    let mut status = ExportProgress { bytes: 0, total };
    let mut sent = Instant::now();
    let mut buf = vec![0u8; CHUNK];
    progress(status);
    loop {
        tokio::select! {
            biased;
            _ = token.cancelled() => {
                let _ = child.kill().await;
                return Err(EngineError::Cancelled);
            }
            total = &mut measured, if !sized => {
                sized = true;
                status.total = total;
                progress(status);
            }
            read = stdout.read(&mut buf) => match read {
                Ok(0) => break,
                Ok(n) => {
                    out.write_all(&buf[..n]).await.map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", path.display())))?;
                    status.bytes += n as u64;
                    if sent.elapsed() >= TICK {
                        sent = Instant::now();
                        progress(status);
                    }
                }
                Err(e) => {
                    let _ = child.kill().await;
                    return Err(EngineError::Io(format!("Quayside couldn't read the export: {e}")));
                }
            },
        }
    }
    let exit = tokio::select! {
        _ = token.cancelled() => {
            let _ = child.kill().await;
            return Err(EngineError::Cancelled);
        }
        exit = child.wait() => exit?,
    };
    let stderr = errors.await.unwrap_or_default();
    if !exit.success() {
        return Err(cli::command_error(&stderr, ""));
    }
    if status.bytes == 0 {
        return Err(EngineError::Command {
            message: "The engine exported nothing.".into(),
            detail: (!stderr.trim().is_empty()).then(|| stderr.trim().to_string()),
        });
    }
    out.flush().await?;
    let file = out.into_inner();
    file.sync_all().await?;
    drop(file);
    tokio::fs::rename(&partial, path).await.map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", path.display())))?;
    progress(status);
    Ok(status.bytes)
}
