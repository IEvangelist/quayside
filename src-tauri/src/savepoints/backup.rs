//! Backups to a folder, and imports from a file. A backup is the volume's tar stream from a helper,
//! compressed with zstd and, with a passphrase, encrypted with age, written as
//! `<volume>-<time>.tar.zst` (`.tar.zst.age` when encrypted) with `<volume>-<time>.json` beside
//! it: the manifest, with the archive's SHA-256 and the volume's labels. Imports read the same
//! files back (and the plain `.tar` files Export writes) into a new volume or over an existing one.

use std::{
    collections::BTreeMap,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

use super::{
    changed, copy,
    keys::{self, Vault},
    now_ms,
    pipeline::{self, CHUNK, ChannelReader, ChannelWriter, DEPTH, Decoded, Encoded},
    points::{self, Held, Take, bytes_text},
    store::{self, Backup, Destination, Hold, SavePoint, Trigger},
};
use crate::engine::{
    Backend, ObjectType, cli,
    error::{EngineError, EngineResult},
    model::EngineKind,
    volumes::volume_name,
};

pub const FORMAT: &str = "quayside.volume-backup";
/// The artifact type and layer media type of a backup, as the spec names it.
pub const MEDIA_TYPE: &str = "application/vnd.quayside.volume.v1.tar+zstd";
/// The same, encrypted with age.
pub const MEDIA_TYPE_AGE: &str = "application/vnd.quayside.volume.v1.tar+zstd+age";
/// The biggest manifest Quayside reads.
const MAX_MANIFEST: u64 = 1 << 20;

/// What's in a backup, written beside its archive.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// Always `quayside.volume-backup`.
    pub format: String,
    pub version: u32,
    pub volume: String,
    pub engine: EngineKind,
    pub created_ms: u64,
    /// The same time as RFC 3339, for people reading the file.
    pub created: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The archive's file name, in the same folder.
    pub archive: String,
    pub media_type: String,
    /// The archive's size and digest.
    pub bytes: u64,
    pub sha256: String,
    /// The tar stream's size before compression.
    pub tar_bytes: u64,
    pub encrypted: bool,
    /// The passphrase's id in the credential store of the PC that made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The schedule that made it, which may remove it once it's older than the ones it keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// The Quayside version that wrote it.
    pub quayside: String,
}

/// How a backup or import is going, sent every 100 ms.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    /// What's happening, in a few words: "Reading shop_pgdata".
    pub step: String,
    /// Bytes of the volume's tar stream so far.
    pub done_bytes: u64,
    /// The volume's size, when it was measured.
    pub total_bytes: Option<u64>,
}

pub type Report<'a> = &'a mut (dyn FnMut(Transfer) + Send);

/// One line for a transfer, for Activity: "Reading shop_pgdata · 34.2 MB of 61.3 MB".
pub fn transfer_line(p: &Transfer) -> String {
    match (p.done_bytes, p.total_bytes) {
        (0, _) => p.step.clone(),
        (done, Some(total)) => format!("{} · {} of {}", p.step, bytes_text(done.min(total)), bytes_text(total)),
        (done, None) => format!("{} · {}", p.step, bytes_text(done)),
    }
}

pub fn rfc3339(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_default()
}

fn stamp(ms: u64) -> String {
    copy::name_for("", ms, 0).trim_start_matches(copy::PREFIX).trim_start_matches('-').to_string()
}

fn io_error(e: io::Error) -> EngineError {
    match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::InvalidData => EngineError::InvalidInput(e.to_string()),
        _ => EngineError::Io(e.to_string()),
    }
}

async fn read_all(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes).await;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Streams the tar of `volume` out of a helper, through [`pipeline::encode`] into `sink` on a
/// blocking thread. `on_bytes` hears the tar bytes read so far, every 100 ms.
pub async fn read_volume<W: Write + Send + 'static>(
    backend: &Backend,
    volume: &str,
    sink: W,
    passphrase: Option<SecretString>,
    token: &CancellationToken,
    on_bytes: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<(Encoded, W)> {
    let volume = volume_name(volume)?;
    let name = copy::helper_name();
    let argv = backend.argv(copy::helper_args(&name, &[format!("{volume}:/volume:ro")], &["tar", "-cf", "-", "-C", "/volume", "."]));
    let started = crate::telemetry::start();
    let mut child = cli::command(&backend.exe, &argv).spawn()?;
    cli::contain(&child);
    let mut stdout = child.stdout.take().ok_or_else(|| EngineError::Io("Quayside couldn't read the helper's output.".into()))?;
    let stderr = tokio::spawn(read_all(child.stderr.take()));
    let (tx, rx) = mpsc::channel::<io::Result<Vec<u8>>>(DEPTH);
    let read = Arc::new(AtomicU64::new(0));
    let counter = read.clone();
    let encoder = tokio::task::spawn_blocking(move || pipeline::encode(ChannelReader::new(rx), sink, passphrase, |n| counter.store(n, Ordering::Relaxed)));
    // Feeds the encoder until the helper's output ends, or the encoder stops taking it.
    let feed = async move {
        let mut buf = vec![0u8; CHUNK];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) => return Ok(true),
                Ok(n) => {
                    if tx.send(Ok(buf[..n].to_vec())).await.is_err() {
                        return Ok(false);
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(io::Error::new(e.kind(), e.to_string()))).await;
                    return Err(e);
                }
            }
        }
    };
    tokio::pin!(feed);
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    let fed = loop {
        tokio::select! {
            fed = &mut feed => break fed,
            _ = ticker.tick() => on_bytes(read.load(Ordering::Relaxed)),
            () = token.cancelled() => {
                let _ = child.kill().await;
                let _ = backend.remove(ObjectType::Container, &name, true).await;
                return Err(EngineError::Cancelled);
            }
        }
    };
    if !matches!(fed, Ok(true)) {
        let _ = child.kill().await;
    }
    let status = child.wait().await?;
    let errors = stderr.await.unwrap_or_default();
    let encoded = encoder.await.map_err(|e| EngineError::Io(e.to_string()))?;
    let result = match (status.success(), fed, encoded) {
        (_, _, Err(e)) if !matches!(e.kind(), io::ErrorKind::BrokenPipe) => Err(io_error(e)),
        (false, _, _) => Err(cli::command_error(&errors, "")),
        (_, Err(e), _) => Err(EngineError::Io(e.to_string())),
        (true, Ok(_), Ok(done)) => Ok(done),
        (true, Ok(_), Err(e)) => Err(io_error(e)),
    };
    if result.is_err() {
        let _ = backend.remove(ObjectType::Container, &name, true).await;
    }
    crate::telemetry::process(crate::telemetry::CallKind::Stream, &backend.exe, &argv, started, result.as_ref().map(|_| Some(0)));
    let (encoded, sink) = result?;
    on_bytes(encoded.tar_bytes);
    Ok((encoded, sink))
}

/// Streams `source` through [`pipeline::decode`] into a helper that unpacks it into `volume`.
pub async fn write_volume<R: Read + Send + 'static>(
    backend: &Backend,
    volume: &str,
    source: R,
    passphrase: Option<SecretString>,
    token: &CancellationToken,
    on_bytes: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<Decoded> {
    let volume = volume_name(volume)?;
    let name = copy::helper_name();
    let mut args = copy::helper_args(&name, &[format!("{volume}:/volume")], &["tar", "-xf", "-", "-C", "/volume"]);
    args.insert(2, "--interactive".into());
    let argv = backend.argv(args);
    let started = crate::telemetry::start();
    let mut child = cli::command(&backend.exe, &argv).stdin(Stdio::piped()).spawn()?;
    cli::contain(&child);
    let mut stdin = child.stdin.take().ok_or_else(|| EngineError::Io("Quayside couldn't write to the helper.".into()))?;
    let stderr = tokio::spawn(read_all(child.stderr.take()));
    let stdout = tokio::spawn(read_all(child.stdout.take()));
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(DEPTH);
    let written = Arc::new(AtomicU64::new(0));
    let counter = written.clone();
    let decoder = tokio::task::spawn_blocking(move || {
        let mut out = ChannelWriter::new(tx);
        let decoded = pipeline::decode(source, &mut out, passphrase, |n| counter.store(n, Ordering::Relaxed))?;
        out.flush()?;
        Ok::<_, io::Error>(decoded)
    });
    let feed = async move {
        while let Some(chunk) = rx.recv().await {
            stdin.write_all(&chunk).await?;
        }
        stdin.shutdown().await?;
        drop(stdin);
        Ok::<(), io::Error>(())
    };
    tokio::pin!(feed);
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    let fed = loop {
        tokio::select! {
            fed = &mut feed => break fed,
            _ = ticker.tick() => on_bytes(written.load(Ordering::Relaxed)),
            () = token.cancelled() => {
                let _ = child.kill().await;
                let _ = backend.remove(ObjectType::Container, &name, true).await;
                return Err(EngineError::Cancelled);
            }
        }
    };
    let status = child.wait().await?;
    let (errors, output) = (stderr.await.unwrap_or_default(), stdout.await.unwrap_or_default());
    let decoded = decoder.await.map_err(|e| EngineError::Io(e.to_string()))?;
    let result = match (decoded, status.success(), fed) {
        (Err(e), _, _) if !matches!(e.kind(), io::ErrorKind::BrokenPipe) => Err(io_error(e)),
        (_, false, _) => Err(cli::command_error(&errors, &output)),
        (Ok(d), true, Ok(())) => Ok(d),
        (_, true, Err(e)) => Err(EngineError::Io(format!("The helper stopped taking the backup: {e}"))),
        (Err(e), true, _) => Err(io_error(e)),
    };
    if result.is_err() {
        let _ = backend.remove(ObjectType::Container, &name, true).await;
    }
    crate::telemetry::process(crate::telemetry::CallKind::Stream, &backend.exe, &argv, started, result.as_ref().map(|_| Some(0)));
    let decoded = result?;
    on_bytes(decoded.tar_bytes);
    Ok(decoded)
}

// ───────────── To a folder ─────────────

/// A folder backups can go to: absolute, and there.
pub fn folder(path: &str) -> EngineResult<PathBuf> {
    let path = PathBuf::from(path.trim());
    if !path.is_absolute() {
        return Err(EngineError::InvalidInput("Choose a folder by its full path, like D:\\Backups.".into()));
    }
    if !path.is_dir() {
        return Err(EngineError::InvalidInput(format!("{} isn't a folder Quayside can reach. Choose another, or connect the drive it's on.", path.display())));
    }
    Ok(path)
}

/// The archive and manifest names for a backup of `volume` at `at_ms`, free in `folder`.
pub fn file_names(folder: &Path, volume: &str, at_ms: u64, encrypted: bool) -> (String, String) {
    let ext = if encrypted { "tar.zst.age" } else { "tar.zst" };
    let mut n = 0;
    loop {
        let base = if n == 0 { format!("{volume}-{}", stamp(at_ms)) } else { format!("{volume}-{}-{n}", stamp(at_ms)) };
        let (archive, manifest) = (format!("{base}.{ext}"), format!("{base}.json"));
        let taken = [format!("{base}.tar.zst"), format!("{base}.tar.zst.age"), manifest.clone()].iter().any(|name| folder.join(name).exists());
        if !taken {
            return (archive, manifest);
        }
        n += 1;
    }
}

/// A passphrase for a backup: the secret, and its id in the credential store when it's kept there.
pub struct Passphrase {
    pub key: Option<String>,
    pub secret: SecretString,
}

/// Backs `volume` up into `folder`. With `stop`, the containers using it stop while it's read.
#[allow(clippy::too_many_arguments)]
pub async fn to_folder(
    backend: &Backend,
    data_dir: &Path,
    volume: &str,
    folder: &Path,
    passphrase: Option<Passphrase>,
    stop: bool,
    schedule: Option<&str>,
    token: &CancellationToken,
    report: Report<'_>,
) -> EngineResult<(Backup, Manifest)> {
    let volume = volume_name(volume)?;
    let labels = copy::labels(backend, &volume).await?.ok_or_else(|| EngineError::InvalidInput(format!("There's no volume named {volume}.")))?;
    copy::helper_image(backend, token, &mut |line| report(Transfer { step: line, ..Default::default() })).await?;
    report(Transfer { step: format!("Measuring {volume}"), ..Default::default() });
    let total = copy::measure(backend, &volume, token).await.ok().map(|m| m.bytes);
    let at = now_ms();
    let (archive, manifest_name) = file_names(folder, &volume, at, passphrase.is_some());
    let part = folder.join(format!("{archive}.part"));
    let file = std::fs::File::create(&part).map_err(|e| EngineError::Io(format!("Quayside couldn't write to {}: {e}", folder.display())))?;
    let held =
        Held::take(backend, if stop { Hold::Stopped } else { Hold::Running }, points::users(backend, std::slice::from_ref(&volume)).await?, &mut |step| {
            report(Transfer { step, ..Default::default() })
        })
        .await;
    let held = match held {
        Ok(held) => held,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    let started = Instant::now();
    let step = format!("Reading {volume}");
    let encrypted = passphrase.is_some();
    let (key, secret) = passphrase.map(|p| (p.key, Some(p.secret))).unwrap_or((None, None));
    let result = read_volume(backend, &volume, BufWriter::with_capacity(CHUNK, file), secret, token, &mut |done| {
        report(Transfer { step: step.clone(), done_bytes: done, total_bytes: total })
    })
    .await;
    held.release(&mut |step| report(Transfer { step, ..Default::default() })).await;
    let finished = result.and_then(|(encoded, writer)| {
        let file = writer.into_inner().map_err(|e| EngineError::Io(e.to_string()))?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&part, folder.join(&archive))?;
        Ok(encoded)
    });
    let encoded = match finished {
        Ok(encoded) => encoded,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    let manifest = Manifest {
        format: FORMAT.into(),
        version: 1,
        volume: volume.clone(),
        engine: backend.kind,
        created_ms: at,
        created: rfc3339(at),
        labels,
        archive: archive.clone(),
        media_type: if encrypted { MEDIA_TYPE_AGE } else { MEDIA_TYPE }.into(),
        bytes: encoded.bytes,
        sha256: encoded.sha256.clone(),
        tar_bytes: encoded.tar_bytes,
        encrypted,
        key,
        schedule: schedule.map(str::to_string),
        quayside: env!("CARGO_PKG_VERSION").into(),
    };
    crate::persist::write_json(&folder.join(&manifest_name), &manifest)
        .map_err(|e| EngineError::Io(format!("The backup is written, but its manifest isn't: {e}")))?;
    let backup = Backup {
        id: manifest_name.trim_end_matches(".json").to_string(),
        engine: backend.kind,
        volume,
        created_ms: at,
        destination: Destination::Folder { file: folder.join(&archive).display().to_string() },
        bytes: encoded.bytes,
        tar_bytes: encoded.tar_bytes,
        encrypted: manifest.encrypted,
        schedule: manifest.schedule.clone(),
        took_ms: started.elapsed().as_millis() as u64,
    };
    store::update(data_dir, |s| s.backups.push(backup.clone()))?;
    changed(backend.kind);
    Ok((backup, manifest))
}

/// Reads a manifest, if `path` is one Quayside wrote.
pub fn read_manifest(path: &Path) -> Option<Manifest> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_MANIFEST {
        return None;
    }
    let manifest: Manifest = serde_json::from_reader(io::BufReader::new(file)).ok()?;
    (manifest.format == FORMAT && plain_file_name(&manifest.archive)).then_some(manifest)
}

/// A file name with no folder in it, so a manifest can't point outside its own folder.
fn plain_file_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

/// The backups a schedule wrote to `folder`, newest first: each manifest and its archive.
pub fn written_by(folder: &Path, schedule: &str) -> Vec<(PathBuf, PathBuf, u64)> {
    let mut found: Vec<(PathBuf, PathBuf, u64)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let m = read_manifest(&p)?;
            (m.schedule.as_deref() == Some(schedule)).then(|| (p.clone(), folder.join(&m.archive), m.created_ms))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.2));
    found
}

/// Removes what a schedule wrote beyond the newest `keep`. Returns the archives removed.
pub fn rotate(folder: &Path, schedule: &str, keep: u32) -> Vec<String> {
    let mut removed = Vec::new();
    for (manifest, archive, _) in written_by(folder, schedule).into_iter().skip(keep as usize) {
        if std::fs::remove_file(&archive).is_ok() || !archive.exists() {
            let _ = std::fs::remove_file(&manifest);
            removed.push(archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        }
    }
    removed
}

// ───────────── Importing ─────────────

/// A backup file, as the Import dialog shows it before anything is read into a volume.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub archive: String,
    pub manifest: Option<Manifest>,
    /// The volume it came from: the manifest's, or the file's name without its time and extension.
    pub volume: Option<String>,
    pub bytes: u64,
    pub encrypted: bool,
    /// The credential store has its passphrase, so it opens without typing one.
    pub key_known: bool,
    /// What's in it: `tar` (from Export), `zstd`, or `age`.
    pub format: String,
}

/// The archive and manifest for a path that names either.
fn archive_of(path: &Path) -> EngineResult<(PathBuf, Option<Manifest>)> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    if name.ends_with(".json") {
        let manifest = read_manifest(path).ok_or_else(|| EngineError::InvalidInput(format!("{name} isn't a backup manifest Quayside wrote.")))?;
        return Ok((dir.join(&manifest.archive), Some(manifest)));
    }
    let stem = ["tar.zst.age", "tar.zst", "tar"].iter().find_map(|ext| name.strip_suffix(&format!(".{ext}"))).unwrap_or(&name);
    let manifest = read_manifest(&dir.join(format!("{stem}.json"))).filter(|m| m.archive == name);
    Ok((path.to_path_buf(), manifest))
}

/// The volume a backup's file name says it came from: `shop_pgdata-20261228-151402.tar.zst`.
fn volume_from_file(name: &str) -> Option<String> {
    let stem = ["tar.zst.age", "tar.zst", "tar"].iter().find_map(|ext| name.strip_suffix(&format!(".{ext}")))?;
    copy::volume_from_name(&format!("{}{stem}", copy::PREFIX)).or_else(|| Some(stem.to_string())).filter(|v| volume_name(v).is_ok())
}

pub fn inspect_file(vault: &dyn Vault, path: &str) -> EngineResult<Found> {
    let (archive, manifest) = archive_of(Path::new(path.trim()))?;
    let mut file = std::fs::File::open(&archive).map_err(|e| EngineError::InvalidInput(format!("Quayside couldn't open {}: {e}", archive.display())))?;
    let bytes = file.metadata()?.len();
    let mut start = [0u8; 32];
    let n = file.read(&mut start)?;
    let format = if pipeline::is_age(&start[..n]) {
        "age"
    } else if pipeline::is_zstd(&start[..n]) {
        "zstd"
    } else {
        "tar"
    };
    let key_known = manifest.as_ref().and_then(|m| m.key.as_deref()).is_some_and(|k| keys::passphrase(vault, k).ok().flatten().is_some());
    let file_name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Found {
        volume: manifest.as_ref().map(|m| m.volume.clone()).or_else(|| volume_from_file(&file_name)),
        archive: archive.display().to_string(),
        manifest,
        bytes,
        encrypted: format == "age",
        key_known,
        format: format.into(),
    })
}

/// Where an import goes.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Into {
    /// A new volume by this name.
    New { name: String },
    /// Over an existing volume, keeping a save point of what's there first when `keep` is set.
    Replace { volume: String, keep: bool },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub volume: String,
    pub tar_bytes: u64,
    /// The archive matched the digest its manifest records.
    pub verified: bool,
    pub kept: Option<SavePoint>,
}

/// A prepared target: the volume, the containers held, and the save point kept of it.
pub struct Prepared<'a> {
    pub volume: String,
    created: bool,
    held: Option<Held<'a>>,
    pub kept: Option<SavePoint>,
}

/// Makes or empties the target volume for an import from `from` (a file name or reference).
#[allow(clippy::too_many_arguments)]
pub async fn prepare<'a>(
    backend: &'a Backend,
    data_dir: &Path,
    into: &Into,
    labels: &BTreeMap<String, String>,
    original: Option<&str>,
    from: &str,
    token: &CancellationToken,
    progress: points::Progress<'_>,
) -> EngineResult<Prepared<'a>> {
    match into {
        Into::New { name } => {
            let name = volume_name(name)?;
            if copy::is_save_point(&name) {
                return Err(EngineError::InvalidInput("Save point names are Quayside's own. Choose another name.".into()));
            }
            if copy::labels(backend, &name).await?.is_some() {
                return Err(EngineError::InvalidInput(format!("A volume named {name} already exists. Import over it, or choose another name.")));
            }
            // The volume's own labels (an app's, say) only come along when it keeps its name.
            let keep_labels = if original == Some(name.as_str()) { labels.clone() } else { BTreeMap::new() };
            copy::recreate(backend, &name, &keep_labels).await?;
            Ok(Prepared { volume: name, created: true, held: None, kept: None })
        }
        Into::Replace { volume, keep } => {
            let volume = volume_name(volume)?;
            if copy::labels(backend, &volume).await?.is_none() {
                return Err(EngineError::InvalidInput(format!("There's no volume named {volume}.")));
            }
            copy::helper_image(backend, token, &mut *progress).await?;
            let held = Held::take(backend, Hold::Stopped, points::users(backend, std::slice::from_ref(&volume)).await?, &mut *progress).await?;
            let names = held.names();
            let mut kept = None;
            if *keep {
                let trigger = Trigger::Import { from: from.to_string() };
                let take = Take { trigger: &trigger, group: None, app: None, hold: Hold::Stopped, held: &names, note: None };
                let host = copy::host_drive(backend).await;
                match points::take_one(backend, data_dir, &volume, &take, host.as_ref(), token, &mut *progress).await {
                    Ok(point) => kept = Some(point),
                    Err(e) => {
                        held.release(&mut *progress).await;
                        return Err(match e {
                            EngineError::Cancelled => EngineError::Cancelled,
                            e => EngineError::InvalidInput(format!(
                                "Quayside couldn't keep a save point of what's in {volume} now, so it imported nothing. {e} To import without one, turn off Keep a save point of what's there now."
                            )),
                        });
                    }
                }
            }
            progress(format!("Emptying {volume}"));
            if let Err(e) = copy::clear(backend, &volume, token).await {
                held.release(&mut *progress).await;
                return Err(e);
            }
            Ok(Prepared { volume, created: false, held: Some(held), kept })
        }
    }
}

impl Prepared<'_> {
    /// After the import: on failure, removes a volume it made or puts back what it kept; then
    /// starts what it stopped.
    pub async fn finish(self, backend: &Backend, failed: bool, token: &CancellationToken, progress: points::Progress<'_>) -> Option<String> {
        let mut note = None;
        if failed {
            if self.created {
                let _ = copy::remove(backend, &self.volume).await;
            } else if let Some(kept) = &self.kept {
                progress(format!("Putting {} back", self.volume));
                note = Some(match copy::replace(backend, &kept.id, &self.volume, kept.size_bytes.unwrap_or(0), token).await {
                    Ok(()) => format!("Quayside put back what was in {} before.", self.volume),
                    Err(_) => format!("What was in {} before is in the save point {}.", self.volume, kept.id),
                });
            }
        }
        if let Some(held) = &self.held {
            held.release(&mut *progress).await;
        }
        note
    }
}

/// Reads a backup file into a volume.
#[allow(clippy::too_many_arguments)]
pub async fn import_file(
    backend: &Backend,
    data_dir: &Path,
    vault: &dyn Vault,
    path: &str,
    into: &Into,
    passphrase: Option<SecretString>,
    token: &CancellationToken,
    report: Report<'_>,
) -> EngineResult<Imported> {
    let found = inspect_file(vault, path)?;
    let secret = match (found.encrypted, passphrase) {
        (false, _) => None,
        (true, Some(typed)) => Some(typed),
        (true, None) => match found.manifest.as_ref().and_then(|m| m.key.as_deref()) {
            Some(key) => keys::passphrase(vault, key)?,
            None => None,
        },
    };
    if found.encrypted && secret.is_none() {
        return Err(EngineError::InvalidInput("This backup is encrypted. Enter its passphrase.".into()));
    }
    let labels = found.manifest.as_ref().map(|m| m.labels.clone()).unwrap_or_default();
    let file_name = Path::new(&found.archive).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let prepared =
        prepare(backend, data_dir, into, &labels, found.volume.as_deref(), &file_name, token, &mut |step| report(Transfer { step, ..Default::default() }))
            .await?;
    let source = std::fs::File::open(&found.archive)?;
    let step = format!("Reading {file_name} into {}", prepared.volume);
    let total = found.manifest.as_ref().map(|m| m.tar_bytes);
    let result = write_volume(backend, &prepared.volume, source, secret, token, &mut |done| {
        report(Transfer { step: step.clone(), done_bytes: done, total_bytes: total })
    })
    .await
    .and_then(|decoded| match &found.manifest {
        Some(m) if m.sha256 != decoded.sha256 || m.bytes != decoded.bytes => Err(EngineError::InvalidInput(format!(
            "{file_name} doesn't match its manifest ({} read, {} expected), so it may be damaged.",
            bytes_text(decoded.bytes),
            bytes_text(m.bytes)
        ))),
        Some(_) => Ok((decoded, true)),
        None => Ok((decoded, false)),
    });
    let (volume, kept) = (prepared.volume.clone(), prepared.kept.clone());
    let note = prepared.finish(backend, result.is_err(), token, &mut |step| report(Transfer { step, ..Default::default() })).await;
    changed(backend.kind);
    match result {
        Ok((decoded, verified)) => Ok(Imported { volume, tar_bytes: decoded.tar_bytes, verified, kept }),
        Err(e) => Err(with_note(e, note)),
    }
}

/// Adds what happened to the volume to an import's error.
pub fn with_note(e: EngineError, note: Option<String>) -> EngineError {
    match (e, note) {
        (e, None) => e,
        (EngineError::Cancelled, Some(_)) => EngineError::Cancelled,
        (EngineError::InvalidInput(m), Some(n)) => EngineError::InvalidInput(format!("{m} {n}")),
        (EngineError::Command { message, detail }, Some(n)) => EngineError::Command { message: format!("{message} {n}"), detail },
        (e, Some(n)) => EngineError::Command { message: format!("{e} {n}"), detail: None },
    }
}
