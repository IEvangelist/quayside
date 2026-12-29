//! Snapshots of a sandbox's disk. gVisor keeps a container's changes in its own overlay, where the
//! engine's `commit` can't see them, so a snapshot is read from inside: `tar` in the sandbox, its
//! output piped into the engine's `import` as an image, `quayside-sbx-<id>:snap-<n>`. The image gets
//! the environment, working directory and user of the image the sandbox started from, never its
//! container's environment, which holds the keys it was given. Shared folders, `/proc`, `/sys` and
//! `/dev` stay out. Restoring makes the sandbox's container again from the snapshot.

use std::{process::Stdio, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{Sandbox, container_name};
use crate::engine::{
    Backend, ObjectType, cli,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

pub const LABEL_SNAPSHOT: &str = "dev.quayside.sandbox-snapshot";
/// The most snapshots one sandbox keeps.
pub const MAX_SNAPSHOTS: usize = 20;
const MAX_NOTE: usize = 120;
/// How often progress is reported while the disk is copied.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// The longest a snapshot may take.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    /// The image that holds it.
    pub image: String,
    #[serde(default)]
    pub note: String,
    pub created_ms: u64,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

/// Why this engine can't take snapshots, if it can't.
pub fn refusal(engine: EngineKind) -> Option<String> {
    match engine {
        EngineKind::Docker | EngineKind::Podman => None,
        EngineKind::Apple => Some("Apple's containers can't import an image from a sandbox's files yet, so they have no snapshots.".into()),
        EngineKind::Wslc => Some("WSL Containers can't run sandboxes.".into()),
        EngineKind::WindowsContainers => Some("Windows containers can't run sandboxes, which run Linux images.".into()),
    }
}

pub fn image_ref(id: &str, n: u32) -> String {
    format!("quayside-sbx-{id}:snap-{n}")
}

/// The next snapshot's number: one past the highest so far.
pub fn next_number(s: &Sandbox) -> u32 {
    s.snapshots.iter().filter_map(|snap| snap.id.parse::<u32>().ok()).max().unwrap_or(0) + 1
}

pub fn note_ok(note: &str) -> EngineResult<String> {
    let note = note.trim();
    if note.chars().count() > MAX_NOTE || note.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput(format!("Keep the note to one line of up to {MAX_NOTE} characters.")));
    }
    Ok(note.to_string())
}

/// `exec` arguments for `tar` of the sandbox's own files, read as its root so nothing is left out.
pub fn tar_args(s: &Sandbox) -> Vec<String> {
    let mut args: Vec<String> = ["exec", "--user", "0", &container_name(&s.id), "tar", "-c", "-f", "-", "-C", "/"].iter().map(|a| a.to_string()).collect();
    let mut skip: Vec<String> = ["proc", "sys", "dev"].iter().map(|d| format!("./{d}")).collect();
    skip.extend(s.shares.iter().map(|sh| format!(".{}", sh.target)));
    for path in skip {
        args.extend(["--exclude".into(), path]);
    }
    args.push(".".into());
    args
}

/// A Dockerfile value in double quotes, as `--change` reads it.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$"))
}

/// `--change` instructions that give the snapshot its base image's settings. `keys` are left out
/// even if an image somehow set one.
pub fn changes(base: &Value, sandbox_id: &str, keys: &[String]) -> Vec<String> {
    let config = base.get("Config").or_else(|| base.get("config"));
    let name_ok =
        |n: &str| !n.is_empty() && n.len() <= 255 && !n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut out = Vec::new();
    for entry in config.and_then(|c| c.get("Env")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if let Some((name, value)) = entry.split_once('=')
            && name_ok(name)
            && !keys.iter().any(|k| k == name)
            && !value.contains(['\n', '\r'])
        {
            out.push(format!("ENV {name}={}", quoted(value)));
        }
    }
    if let Some(dir) = config.and_then(|c| c.get("WorkingDir")).and_then(Value::as_str).filter(|d| d.starts_with('/') && !d.contains(['\n', '"'])) {
        out.push(format!("WORKDIR {dir}"));
    }
    if let Some(user) = config
        .and_then(|c| c.get("User"))
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_alphanumeric() || "_-:.".contains(c)))
    {
        out.push(format!("USER {user}"));
    }
    out.push(format!("LABEL {LABEL_SNAPSHOT}={sandbox_id}"));
    out
}

pub fn import_args(changes: &[String], reference: &str) -> Vec<String> {
    let mut args = vec!["import".to_string()];
    for change in changes {
        args.extend(["--change".into(), change.clone()]);
    }
    args.extend(["-".into(), reference.into()]);
    args
}

/// Whether `tar` finished well enough: GNU tar exits 1 when a file changed while it was read,
/// which a running sandbox does all the time.
pub fn tar_ok(code: Option<i32>) -> bool {
    matches!(code, Some(0 | 1))
}

/// Reads a pipe to its end, keeping the last 64 KB, so the process writing it never blocks.
async fn drain(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let mut tail: Vec<u8> = Vec::new();
    if let Some(mut pipe) = pipe {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            tail.extend_from_slice(&chunk[..n]);
            if tail.len() > 128 << 10 {
                tail.drain(..tail.len() - (64 << 10));
            }
        }
    }
    String::from_utf8_lossy(&tail).into_owned()
}

/// Copies the sandbox's files into a new image, reporting the bytes copied so far.
pub async fn take(backend: &Backend, s: &Sandbox, base_image: &str, reference: &str, cancel: &CancellationToken, progress: impl Fn(u64)) -> EngineResult<()> {
    if let Some(reason) = refusal(backend.kind) {
        return Err(EngineError::Unsupported(reason));
    }
    let base = backend.inspect(ObjectType::Image, base_image).await?;
    let tar_argv = backend.argv(tar_args(s));
    let import_argv = backend.argv(import_args(&changes(&base, &s.id, &s.keys), reference));
    let started = crate::telemetry::start();
    let mut tar = cli::command(&backend.exe, &tar_argv).spawn()?;
    cli::contain(&tar);
    let mut import = {
        let mut command = cli::command(&backend.exe, &import_argv);
        command.stdin(Stdio::piped());
        command.spawn()?
    };
    cli::contain(&import);
    let (Some(mut from), Some(mut to)) = (tar.stdout.take(), import.stdin.take()) else {
        let _ = tar.kill().await;
        let _ = import.kill().await;
        return Err(EngineError::Io("Quayside couldn't connect the copy's two halves.".into()));
    };
    let tar_err = tokio::spawn(drain(tar.stderr.take()));
    let import_out = tokio::spawn(drain(import.stdout.take()));
    let import_err = tokio::spawn(drain(import.stderr.take()));
    let copy = async {
        let mut buf = vec![0u8; 256 << 10];
        let (mut copied, mut told) = (0u64, std::time::Instant::now());
        loop {
            let n = from.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            to.write_all(&buf[..n]).await?;
            copied += n as u64;
            if told.elapsed() >= PROGRESS_EVERY {
                progress(copied);
                told = std::time::Instant::now();
            }
        }
        to.shutdown().await?;
        drop(to);
        progress(copied);
        Ok::<u64, EngineError>(copied)
    };
    let copied = tokio::select! {
        _ = cancel.cancelled() => Err(EngineError::Cancelled),
        result = tokio::time::timeout(TIMEOUT, copy) => result.unwrap_or(Err(EngineError::Timeout(TIMEOUT.as_secs()))),
    };
    let kind = crate::telemetry::CallKind::Stream;
    if let Err(e) = copied {
        let _ = tar.kill().await;
        let _ = import.kill().await;
        crate::telemetry::process(kind, &backend.exe, &tar_argv, started, Err(&e));
        // An import cut short may still leave a tag; it's removed so a retry starts clean.
        let _ = backend.untag(reference).await;
        return Err(e);
    }
    let tar_status = tar.wait().await?;
    let import_status = match tokio::time::timeout(Duration::from_secs(300), import.wait()).await {
        Ok(status) => status?,
        Err(_) => {
            let _ = import.kill().await;
            return Err(EngineError::Timeout(300));
        }
    };
    let tar_stderr = tar_err.await.unwrap_or_default();
    let (_, import_stderr) = (import_out.await.unwrap_or_default(), import_err.await.unwrap_or_default());
    crate::telemetry::process(kind, &backend.exe, &tar_argv, started, Ok(tar_status.code()));
    if !import_status.success() {
        crate::telemetry::process_failed(kind, &backend.exe, &import_argv, started, import_status.code(), &import_stderr, "");
        return Err(cli::command_error(&import_stderr, ""));
    }
    crate::telemetry::process(kind, &backend.exe, &import_argv, started, Ok(import_status.code()));
    if !tar_ok(tar_status.code()) {
        let _ = backend.untag(reference).await;
        return Err(match cli::command_error(&tar_stderr, "") {
            EngineError::Command { message, detail } => EngineError::Command { message: format!("The sandbox's files couldn't be read: {message}"), detail },
            other => other,
        });
    }
    Ok(())
}

/// The size of a snapshot's image, from inspect.
pub fn size_of(inspect: &Value) -> Option<u64> {
    inspect.get("Size").or_else(|| inspect.get("size")).and_then(Value::as_u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{Share, tests::sample};

    #[test]
    fn tar_reads_the_sandbox_without_its_shared_folders_or_kernel_files() {
        let mut s = sample();
        s.shares = vec![Share { host: "C:\\src\\shop".into(), target: "/workspace".into(), writable: true }];
        let args = tar_args(&s);
        assert_eq!(&args[..10], ["exec", "--user", "0", &container_name(&s.id), "tar", "-c", "-f", "-", "-C", "/"]);
        for skipped in ["./proc", "./sys", "./dev", "./workspace"] {
            assert!(args.windows(2).any(|w| w == ["--exclude", skipped]), "{skipped}: {args:?}");
        }
        assert_eq!(args.last().map(String::as_str), Some("."));
        assert!(tar_ok(Some(0)) && tar_ok(Some(1)) && !tar_ok(Some(2)) && !tar_ok(None));
    }

    #[test]
    fn a_snapshot_keeps_its_images_settings_but_never_a_key() {
        let base = serde_json::json!({ "Config": {
            "Env": ["PATH=/usr/local/bin:/usr/bin", "NODE_VERSION=22.12.0", "ANTHROPIC_API_KEY=sk-leaked", "QUOTE=a \"b\" $c", "bad name=x"],
            "WorkingDir": "/app",
            "User": "node"
        }});
        let changes = changes(&base, "1a2b3c4d", &["ANTHROPIC_API_KEY".to_string()]);
        assert_eq!(changes[0], "ENV PATH=\"/usr/local/bin:/usr/bin\"");
        assert!(changes.contains(&"ENV NODE_VERSION=\"22.12.0\"".to_string()));
        assert!(changes.contains(&"ENV QUOTE=\"a \\\"b\\\" \\$c\"".to_string()), "{changes:?}");
        assert!(!changes.iter().any(|c| c.contains("sk-leaked")), "{changes:?}");
        assert!(!changes.iter().any(|c| c.contains("bad name")));
        assert!(changes.contains(&"WORKDIR /app".to_string()) && changes.contains(&"USER node".to_string()));
        assert_eq!(changes.last().map(String::as_str), Some("LABEL dev.quayside.sandbox-snapshot=1a2b3c4d"));
        let args = import_args(&changes, &image_ref("1a2b3c4d", 3));
        assert_eq!(args[0], "import");
        assert_eq!(&args[args.len() - 2..], ["-", "quayside-sbx-1a2b3c4d:snap-3"]);
        assert_eq!(changes_of_nothing(), vec!["LABEL dev.quayside.sandbox-snapshot=x".to_string()]);
    }

    fn changes_of_nothing() -> Vec<String> {
        changes(&serde_json::json!({}), "x", &[])
    }

    #[test]
    fn snapshots_are_numbered_and_noted_in_one_line() {
        let mut s = sample();
        assert_eq!(next_number(&s), 1);
        s.snapshots = vec![
            Snapshot { id: "1".into(), image: image_ref(&s.id, 1), note: String::new(), created_ms: 1, size_bytes: None },
            Snapshot { id: "4".into(), image: image_ref(&s.id, 4), note: String::new(), created_ms: 2, size_bytes: None },
        ];
        assert_eq!(next_number(&s), 5);
        assert_eq!(note_ok("  before the refactor ").unwrap(), "before the refactor");
        assert!(note_ok("two\nlines").is_err());
        assert!(note_ok(&"x".repeat(121)).is_err());
        assert_eq!(size_of(&serde_json::json!({ "Size": 12345 })), Some(12345));
        assert!(refusal(EngineKind::Apple).is_some() && refusal(EngineKind::Docker).is_none());
    }
}
