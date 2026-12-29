//! What save points do on the engine. A save point is a volume of its own, named
//! `quayside-sp-<volume>-<time>` and labelled with the volume it copies, so lists hide it and
//! `volume prune` leaves it alone. Copies run in a short-lived helper from the pinned BusyBox debug
//! shells use (`engine::debug::Toolbox::Busybox`), with `cp -a`, which keeps owners, permissions,
//! times, hard links, symbolic links and special files. BusyBox copies no extended attributes, so
//! the helper counts the files that had some and the save point says so.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType,
        cli::operand,
        debug::{Toolbox, ensure_toolbox},
        error::{EngineError, EngineResult},
        model::{EngineKind, Volume},
        volumes::HELPER_PREFIX,
    },
    locks::LockExt,
    storage::Drive,
};

/// Names every save point volume starts with.
pub const PREFIX: &str = "quayside-sp-";
/// Marks a save point volume, with the name of the volume it copies.
pub const LABEL: &str = "dev.quayside.savepoint";
const HELPER_LABEL: &str = "dev.quayside.helper=savepoint";
/// The longest a volume name gets: engines refuse longer ones on some file systems.
const MAX_NAME: usize = 200;

/// Whether a volume is a save point, which lists hide.
pub fn is_save_point(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// The hidden volume for a save point of `volume` taken at `at_ms`, such as
/// `quayside-sp-shop_pgdata-20261228-151402`. `n` tells apart two taken in the same second.
pub fn name_for(volume: &str, at_ms: u64, n: u32) -> String {
    let stamp = time::OffsetDateTime::from_unix_timestamp((at_ms / 1000) as i64)
        .ok()
        .and_then(|t| t.format(time::macros::format_description!("[year][month][day]-[hour][minute][second]")).ok())
        .unwrap_or_else(|| (at_ms / 1000).to_string());
    let suffix = if n > 0 { format!("-{stamp}-{n}") } else { format!("-{stamp}") };
    let room = MAX_NAME.saturating_sub(PREFIX.len() + suffix.len());
    let volume: String = volume.chars().take(room).collect();
    format!("{PREFIX}{volume}{suffix}")
}

/// `-YYYYMMDD-HHMMSS` at the end of `text`, where it starts.
fn stamp_at(text: &str) -> Option<usize> {
    let cut = text.len().checked_sub(16)?;
    let stamp = text.get(cut..)?.as_bytes();
    let digits = stamp.iter().enumerate().all(|(i, b)| if i == 0 || i == 9 { *b == b'-' } else { b.is_ascii_digit() });
    digits.then_some(cut)
}

/// The volume a save point copies, read from its name when its record and label are both gone:
/// `<volume>-YYYYMMDD-HHMMSS`, maybe followed by `-n`.
pub fn volume_from_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix(PREFIX)?;
    let base = match rest.rsplit_once('-') {
        Some((head, n)) if (1..=4).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()) && stamp_at(head).is_some() => head,
        _ => rest,
    };
    let cut = stamp_at(base)?;
    (cut > 0).then(|| base[..cut].to_string())
}

/// An anonymous volume's name: 64 hex digits. Save points skip them, since recreating a container
/// gives it a new one anyway.
pub fn is_anonymous(name: &str) -> bool {
    name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// The named volumes a container mounts, from its `inspect`.
pub fn named_volumes(inspect: &Value) -> Vec<String> {
    let mut names: Vec<String> = inspect
        .get("Mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("Type").and_then(Value::as_str) == Some("volume"))
        .filter_map(|m| m.get("Name").and_then(Value::as_str))
        .filter(|n| !is_anonymous(n) && !is_save_point(n))
        .map(str::to_string)
        .collect();
    names.dedup();
    names
}

/// Every volume on the engine, save points included.
pub async fn all_volumes(backend: &Backend) -> EngineResult<Vec<Volume>> {
    backend.all_volumes().await
}

/// A volume's labels, or `None` when there's no such volume.
pub async fn labels(backend: &Backend, volume: &str) -> EngineResult<Option<BTreeMap<String, String>>> {
    match backend.inspect(ObjectType::Volume, volume).await {
        Ok(info) => Ok(Some(
            info.get("Labels")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default(),
        )),
        Err(EngineError::Command { message, detail }) => {
            let text = format!("{message} {}", detail.unwrap_or_default()).to_lowercase();
            if text.contains("no such volume") || text.contains("not found") || text.contains("no such object") || text.contains("does not exist") {
                Ok(None)
            } else {
                Err(EngineError::Command { message: format!("Quayside couldn't read the volume {volume}."), detail: Some(text) })
            }
        }
        Err(e) => Err(e),
    }
}

/// Makes a save point's volume, labelled with the volume it copies.
pub async fn create(backend: &Backend, name: &str, of: &str) -> EngineResult<()> {
    let name = operand(name, "volume")?;
    backend.run(vec!["volume".into(), "create".into(), "--label".into(), format!("{LABEL}={of}"), name], ACTION_TIMEOUT).await.map(drop)
}

/// Makes a volume again, with the labels it had, before a save point is restored into it.
pub async fn recreate(backend: &Backend, name: &str, labels: &BTreeMap<String, String>) -> EngineResult<()> {
    let mut args = vec!["volume".to_string(), "create".to_string()];
    for (k, v) in labels {
        args.extend(["--label".into(), format!("{k}={v}")]);
    }
    args.push(operand(name, "volume")?);
    backend.run(args, ACTION_TIMEOUT).await.map(drop)
}

/// Removes a volume, treating one that's already gone as removed.
pub async fn remove(backend: &Backend, name: &str) -> EngineResult<()> {
    match backend.remove(ObjectType::Volume, name, false).await {
        Ok(()) => Ok(()),
        Err(EngineError::Command { message, detail }) => {
            let text = format!("{message} {}", detail.clone().unwrap_or_default()).to_lowercase();
            if text.contains("no such volume") || text.contains("not found") || text.contains("no such object") || text.contains("does not exist") {
                Ok(())
            } else {
                Err(EngineError::Command { message, detail })
            }
        }
        Err(e) => Err(e),
    }
}

/// The pinned BusyBox, pulled when the engine doesn't have it (about 2 MB).
pub async fn helper_image(backend: &Backend, token: &CancellationToken, status: &mut (dyn FnMut(String) + Send)) -> EngineResult<&'static str> {
    ensure_toolbox(backend, Toolbox::Busybox, token, status).await?;
    Ok(Toolbox::Busybox.image())
}

pub(super) fn helper_name() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{HELPER_PREFIX}sp-{:x}{:x}{n:x}", super::now_ms(), std::process::id())
}

/// The arguments for a helper that mounts `mounts` and runs `command`.
pub fn helper_args(name: &str, mounts: &[String], command: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = vec!["run".into(), "--rm".into(), "--name".into(), name.into(), "--label".into(), HELPER_LABEL.into()];
    for m in mounts {
        args.extend(["--volume".into(), m.clone()]);
    }
    args.push(Toolbox::Busybox.image().into());
    args.extend(command.iter().map(|s| s.to_string()));
    args
}

/// Runs the helper, removing it when the work is cancelled or times out so nothing keeps copying.
async fn helper(backend: &Backend, mounts: &[String], command: &[&str], token: &CancellationToken, timeout: Duration) -> EngineResult<String> {
    let name = helper_name();
    let args = helper_args(&name, mounts, command);
    let result = tokio::select! {
        r = backend.run(args, timeout) => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    if result.is_err() {
        let _ = backend.remove(ObjectType::Container, &name, true).await;
    }
    result
}

/// How long a copy of `bytes` may take: two minutes, and a minute more for every 600 MB.
pub fn copy_timeout(bytes: u64) -> Duration {
    ACTION_TIMEOUT + Duration::from_secs(bytes / (10 << 20))
}

/// The bytes in a volume and the room where the engine keeps volumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub bytes: u64,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

/// `du -sk` then `df -Pk` of the same folder.
pub fn parse_measure(out: &str) -> Option<Measured> {
    let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
    let bytes = lines.next()?.split_whitespace().next()?.parse::<u64>().ok()? * 1024;
    let df = lines.rfind(|l| !l.starts_with("Filesystem"));
    let fields: Vec<&str> = df.map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let kb = |i: usize| fields.get(i).and_then(|f| f.parse::<u64>().ok()).map(|k| k * 1024);
    Some(Measured { bytes, total: kb(1), free: kb(3) })
}

pub async fn measure(backend: &Backend, volume: &str, token: &CancellationToken) -> EngineResult<Measured> {
    let volume = operand(volume, "volume")?;
    let out = helper(backend, &[format!("{volume}:/v:ro")], &["sh", "-c", "du -sk /v; df -Pk /v"], token, ACTION_TIMEOUT).await?;
    parse_measure(&out).ok_or_else(|| EngineError::Command { message: format!("Quayside couldn't measure {volume}."), detail: Some(out) })
}

/// What a copy left in the save point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copied {
    pub bytes: u64,
    pub xattr_files: u64,
}

/// `cp -a`, then `du -sk` of the copy, then how many files had extended attributes.
const COPY: &str = "cp -a /from/. /to/ && du -sk /to && (find /from -exec getfattr -h -d {} + 2>/dev/null | grep -c '^# file:' || true)";

pub fn parse_copied(out: &str) -> Option<Copied> {
    let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
    let bytes = lines.next()?.split_whitespace().next()?.parse::<u64>().ok()? * 1024;
    let xattr_files = lines.next().and_then(|l| l.parse::<u64>().ok()).unwrap_or(0);
    Some(Copied { bytes, xattr_files })
}

/// Copies everything in `from` into the empty volume `to`.
pub async fn copy(backend: &Backend, from: &str, to: &str, bytes_hint: u64, token: &CancellationToken) -> EngineResult<Copied> {
    let (from, to) = (operand(from, "volume")?, operand(to, "volume")?);
    let out = helper(backend, &[format!("{from}:/from:ro"), format!("{to}:/to")], &["sh", "-c", COPY], token, copy_timeout(bytes_hint)).await?;
    parse_copied(&out).ok_or_else(|| EngineError::Command { message: format!("Quayside couldn't tell whether {from} copied."), detail: Some(out) })
}

/// Replaces everything in `to` with what's in the save point `from`.
pub async fn replace(backend: &Backend, from: &str, to: &str, bytes_hint: u64, token: &CancellationToken) -> EngineResult<()> {
    let (from, to) = (operand(from, "volume")?, operand(to, "volume")?);
    let script = "find /to -mindepth 1 -maxdepth 1 -exec rm -rf {} + && cp -a /from/. /to/";
    helper(backend, &[format!("{from}:/from:ro"), format!("{to}:/to")], &["sh", "-c", script], token, copy_timeout(bytes_hint)).await.map(drop)
}

/// Empties a volume, for an import that replaces what's in it.
pub async fn clear(backend: &Backend, volume: &str, token: &CancellationToken) -> EngineResult<()> {
    let volume = operand(volume, "volume")?;
    helper(backend, &[format!("{volume}:/to")], &["sh", "-c", "find /to -mindepth 1 -maxdepth 1 -exec rm -rf {} +"], token, ACTION_TIMEOUT).await.map(drop)
}

// ───────────── Room on this PC ─────────────

/// Where the engine's disk lives on this PC, best known: a WSL distro's folder, WSL Containers'
/// sessions, or the usual place for each engine. `None` when there's no telling.
async fn disk_dir(backend: &Backend) -> Option<PathBuf> {
    let home = || std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        return match backend.kind {
            EngineKind::Wslc => Some(crate::engine::location::wslc_base()),
            EngineKind::Docker | EngineKind::Podman => {
                let distro = backend.distro().await;
                let found = match distro {
                    Some(d) => crate::engine::location::wsl_distros().await.ok().and_then(|mut all| all.remove(&d)),
                    None => None,
                };
                found.or_else(|| local.map(|l| l.join("Docker")))
            }
            EngineKind::Apple => None,
            EngineKind::WindowsContainers => Some(crate::engine::windows::data_root()),
        };
    }
    match backend.kind {
        EngineKind::Docker if cfg!(target_os = "linux") => Some(PathBuf::from("/var/lib/docker")),
        EngineKind::Podman if cfg!(target_os = "linux") => home().map(|h| h.join(".local/share/containers")),
        _ => home(),
    }
}

/// Where each engine's disk was found, kept for ten minutes: the engine, its launcher prefix,
/// when it was looked up, and the folder.
type Kept = Vec<(EngineKind, Vec<String>, Instant, Option<PathBuf>)>;

/// Free space on the drive holding the engine's disk, kept for ten minutes per engine.
pub async fn host_drive(backend: &Backend) -> Option<Drive> {
    static KEPT: Mutex<Kept> = Mutex::new(Vec::new());
    let kept = KEPT
        .lock_safe()
        .iter()
        .find(|(k, p, at, _)| *k == backend.kind && *p == backend.prefix && at.elapsed() < Duration::from_secs(600))
        .map(|(_, _, _, dir)| dir.clone());
    let dir = match kept {
        Some(dir) => dir,
        None => {
            let dir = disk_dir(backend).await;
            let mut all = KEPT.lock_safe();
            all.retain(|(k, p, _, _)| !(*k == backend.kind && *p == backend.prefix));
            all.push((backend.kind, backend.prefix.clone(), Instant::now(), dir.clone()));
            dir
        }
    };
    let dir = dir?;
    tokio::task::spawn_blocking(move || crate::storage::drive_space(&dir)).await.ok().flatten()
}
