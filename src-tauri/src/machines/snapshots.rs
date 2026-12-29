//! Snapshots of machines, and what Quayside remembers about the machines it made, in
//! `machines.json`.
//!
//! A WSL snapshot is `wsl --export <distro> -` streamed through zstd into
//! `snapshots/wsl/<distro>/<id>.tar.zst` under Quayside's data folder (`places`), with the
//! distro's WSL version and default user beside it, since a tar carries neither. Restoring makes a
//! new distro from it, or replaces the distro's disk with it, keeping a snapshot of what was there
//! first unless asked not to. Lima keeps its own snapshots inside a QEMU instance's disk; Quayside
//! lists, takes, applies and deletes them with `limactl snapshot`. Each machine keeps its newest few
//! (5 unless Settings or the machine say otherwise), and older ones go when a new one is taken.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{KEEP_CHOICES, Look, Machine, MachineState, Provider, Report, RestoreMode, StepStatus, Timeline, shown, size_text};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
    wsldoctor::Ability,
};

/// Keeps a machine's newest five snapshots unless Settings or the machine say otherwise.
pub const KEEP: u32 = 5;
/// zstd's level for snapshots: about a third of a distro's size, faster than `wsl --export` reads.
pub const LEVEL: i32 = 3;
/// Bytes handed between a process and the compressor at a time.
const CHUNK: usize = 1 << 20;
/// How long a process that has finished its output may take to exit.
const EXIT: Duration = Duration::from_secs(120);
const MAX_NOTE: usize = 200;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// Someone asked for it.
    You,
    /// What was there before a restore in place.
    BeforeRestore,
    /// An agent asked for it.
    Agent,
}

fn you() -> Reason {
    Reason::You
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// When it was taken, as `20261228-142501`; Lima's tag for Lima's.
    pub id: String,
    /// The machine's id: `wsl/Ubuntu-24.04`.
    pub machine: String,
    pub provider: Provider,
    pub name: String,
    pub taken_ms: u64,
    /// Its file, under the snapshots folder.
    #[serde(default)]
    pub file: Option<String>,
    /// What the file takes, compressed.
    #[serde(default)]
    pub bytes: u64,
    /// What it holds, as the tar `wsl --export` wrote.
    #[serde(default)]
    pub tar_bytes: Option<u64>,
    #[serde(default)]
    pub took_ms: Option<u64>,
    #[serde(default)]
    pub note: Option<String>,
    /// WSL's version to import it as.
    #[serde(default)]
    pub version: Option<u8>,
    /// The user the distro started as (`DefaultUid`), which a tar doesn't carry.
    #[serde(default)]
    pub default_uid: Option<u32>,
    #[serde(default)]
    pub os: Option<String>,
    /// Docker inside it reached Quayside when it was taken.
    #[serde(default)]
    pub docker: bool,
    #[serde(default = "you")]
    pub reason: Reason,
}

/// A machine Quayside made.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    /// The catalog id it came from.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    pub created_ms: u64,
    /// The machine or snapshot it was copied from.
    #[serde(default)]
    pub from: Option<String>,
}

/// `machines.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    #[serde(default = "version")]
    pub version: u32,
    /// How many snapshots of each machine to keep, unless the machine says otherwise; 0 keeps all.
    #[serde(default)]
    pub keep_default: Option<u32>,
    /// Each machine's own choice, by id.
    #[serde(default)]
    pub keep: BTreeMap<String, u32>,
    #[serde(default)]
    pub made: BTreeMap<String, Made>,
    #[serde(default)]
    pub snapshots: Vec<Snapshot>,
}

fn version() -> u32 {
    1
}

impl Default for Store {
    fn default() -> Self {
        Store { version: 1, keep_default: None, keep: BTreeMap::new(), made: BTreeMap::new(), snapshots: Vec::new() }
    }
}

/// Serializes read-modify-write of `machines.json`.
static WRITE: Mutex<()> = Mutex::new(());

impl Store {
    pub fn load(data_dir: &Path) -> Store {
        crate::persist::load_json(&data_dir.join(super::FILE)).unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> EngineResult<()> {
        crate::persist::write_json(&data_dir.join(super::FILE), self).map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", super::FILE)))
    }

    /// Changes the store under the write lock and saves it.
    pub fn update<T>(data_dir: &Path, change: impl FnOnce(&mut Store) -> T) -> EngineResult<T> {
        let _write = WRITE.lock_safe();
        let mut store = Store::load(data_dir);
        let out = change(&mut store);
        store.save(data_dir)?;
        Ok(out)
    }

    pub fn keep_default(&self) -> u32 {
        self.keep_default.unwrap_or(KEEP)
    }

    pub fn keep_of(&self, machine: &str) -> u32 {
        self.keep.get(machine).copied().unwrap_or_else(|| self.keep_default())
    }

    /// A machine's snapshots, newest first.
    pub fn of(&self, machine: &str) -> Vec<Snapshot> {
        let mut list: Vec<Snapshot> = self.snapshots.iter().filter(|s| s.machine == machine).cloned().collect();
        list.sort_by(|a, b| b.taken_ms.cmp(&a.taken_ms).then_with(|| b.id.cmp(&a.id)));
        list
    }

    pub fn summary(&self, machine: &str) -> super::SnapshotSummary {
        let list: Vec<&Snapshot> = self.snapshots.iter().filter(|s| s.machine == machine).collect();
        super::SnapshotSummary { count: list.len() as u32, bytes: list.iter().map(|s| s.bytes).sum(), last_ms: list.iter().map(|s| s.taken_ms).max() }
    }

    /// Drops a machine's snapshots past the newest `keep` (all of them stay with 0), returning
    /// those it dropped so their files can go.
    pub fn prune(&mut self, machine: &str, keep: u32) -> Vec<Snapshot> {
        if keep == 0 {
            return Vec::new();
        }
        let newest: Vec<String> = self.of(machine).into_iter().take(keep as usize).map(|s| s.id).collect();
        let (kept, dropped): (Vec<Snapshot>, Vec<Snapshot>) =
            std::mem::take(&mut self.snapshots).into_iter().partition(|s| s.machine != machine || newest.contains(&s.id));
        self.snapshots = kept;
        dropped
    }
}

/// A snapshot's id from when it was taken, `20261228-142501`, with `-2` and on when two share a second.
pub fn new_id(taken_ms: u64, taken: &[String]) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp((taken_ms / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let base = format!("{:04}{:02}{:02}-{:02}{:02}{:02}", at.year(), u8::from(at.month()), at.day(), at.hour(), at.minute(), at.second());
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A snapshot's id from the window: the shape `new_id` makes, or a Lima tag.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with(['-', '.']) && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn check_note(note: Option<String>) -> EngineResult<Option<String>> {
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    match note {
        Some(n) if n.chars().count() > MAX_NOTE => Err(EngineError::InvalidInput(format!("Keep the note under {MAX_NOTE} characters."))),
        Some(n) if n.chars().any(char::is_control) => Err(EngineError::InvalidInput("A note is one line of text.".into())),
        other => Ok(other),
    }
}

/// A snapshot's file, under the snapshots folder.
pub fn file_of(dir: &Path, snapshot: &Snapshot) -> Option<PathBuf> {
    let file = snapshot.file.as_deref()?;
    // Written by Quayside as `wsl/<distro>/<id>.tar.zst`, but the store is a file on disk: nothing
    // outside the folder is ever read. Each part is a plain name on every OS, so a store means the
    // same wherever it's read: `\` and `:` never pass, even where they aren't separators.
    let plain = |part: &str| !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0']);
    let relative = Path::new(file);
    if !file.split('/').all(plain) || relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    Some(dir.join(relative))
}

pub fn remove_file(dir: &Path, snapshot: &Snapshot) {
    if let Some(path) = file_of(dir, snapshot) {
        let _ = std::fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            // The distro's folder goes with its last snapshot.
            let _ = std::fs::remove_dir(parent);
        }
    }
}

/// A machine's snapshots as its page shows them.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotList {
    pub machine: String,
    pub provider: Provider,
    pub name: String,
    pub snapshots: Vec<Snapshot>,
    pub keep: u32,
    /// The machine follows Settings' choice.
    pub keep_default: bool,
    pub bytes: u64,
    pub folder: Option<String>,
    pub running: bool,
    pub can_take: Ability,
    pub can_restore: Ability,
    /// Restoring as a new machine, which only WSL does.
    pub can_restore_new: Ability,
}

pub async fn list(look: &Look, machine: &Machine) -> EngineResult<SnapshotList> {
    let store = Store::load(&look.data_dir);
    let snapshots = match machine.provider {
        Provider::Wsl => store.of(&machine.id),
        Provider::Lima if machine.can.snapshot.available || machine.can.restore.available => super::lima::snapshots(look, machine).await?,
        _ => Vec::new(),
    };
    let new = match machine.provider {
        Provider::Wsl => machine.can.restore.clone(),
        _ => Ability::no(format!("{} restore in place only.", machine.provider.label())),
    };
    Ok(SnapshotList {
        machine: machine.id.clone(),
        provider: machine.provider,
        name: machine.name.clone(),
        bytes: snapshots.iter().map(|s| s.bytes).sum(),
        keep: store.keep_of(&machine.id),
        keep_default: !store.keep.contains_key(&machine.id),
        folder: (machine.provider == Provider::Wsl).then(|| look.snapshots_dir().join("wsl").join(&machine.name).display().to_string()),
        running: machine.state == MachineState::Running,
        can_take: machine.can.snapshot.clone(),
        can_restore: machine.can.restore.clone(),
        can_restore_new: new,
        snapshots,
    })
}

pub async fn set_keep(look: &Look, machine: &Machine, keep: u32) -> EngineResult<()> {
    if !KEEP_CHOICES.contains(&keep) {
        return Err(EngineError::InvalidInput("Keep 1, 3, 5 or 10 snapshots, or all of them.".into()));
    }
    let dropped = Store::update(&look.data_dir, |store| {
        store.keep.insert(machine.id.clone(), keep);
        store.prune(&machine.id, keep)
    })?;
    for s in &dropped {
        remove_file(&look.snapshots_dir(), s);
    }
    if machine.provider == Provider::Lima {
        super::lima::prune(look, machine, keep).await?;
    }
    Ok(())
}

pub async fn remove(look: &Look, machine: &Machine, id: &str) -> EngineResult<()> {
    if !valid_id(id) {
        return Err(EngineError::InvalidInput("That isn't a snapshot's id.".into()));
    }
    let _busy = super::Busy::claim(machine.provider, &machine.name)?;
    match machine.provider {
        Provider::Lima => super::lima::snapshot_delete(look, machine, id).await,
        _ => {
            let gone = Store::update(&look.data_dir, |store| {
                let found = store.snapshots.iter().position(|s| s.machine == machine.id && s.id == id);
                found.map(|i| store.snapshots.remove(i))
            })?;
            let gone = gone.ok_or_else(|| EngineError::InvalidInput(format!("{} has no snapshot {id}.", shown(&machine.name))))?;
            remove_file(&look.snapshots_dir(), &gone);
            Ok(())
        }
    }
}

/// Takes a snapshot, stopping the machine meanwhile when asked and starting it again after.
pub async fn take(
    look: &Look,
    machine: &Machine,
    note: Option<String>,
    stop: bool,
    reason: Reason,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    match machine.provider {
        Provider::Wsl => super::wsl::snapshot(look, machine, note, stop, reason, token, send).await,
        Provider::Lima => super::lima::snapshot_take(look, machine, note, token, send).await,
        _ => Err(EngineError::Unsupported(machine.can.snapshot.reason.clone().unwrap_or_default())),
    }
}

pub async fn restore(
    look: &Look,
    machine: &Machine,
    id: &str,
    mode: RestoreMode,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    if !valid_id(id) {
        return Err(EngineError::InvalidInput("That isn't a snapshot's id.".into()));
    }
    match machine.provider {
        Provider::Wsl => {
            let snapshot = Store::load(&look.data_dir)
                .of(&machine.id)
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(|| EngineError::InvalidInput(format!("{} has no snapshot {id}.", shown(&machine.name))))?;
            super::wsl::restore(look, machine, &snapshot, mode, token, send).await
        }
        Provider::Lima => match mode {
            RestoreMode::InPlace { .. } => super::lima::snapshot_apply(look, machine, id, token, send).await,
            RestoreMode::New { .. } => Err(EngineError::Unsupported("Lima restores a snapshot into the instance it came from.".into())),
        },
        _ => Err(EngineError::Unsupported(machine.can.restore.reason.clone().unwrap_or_default())),
    }
}

/// Records a new snapshot and drops the oldest past what the machine keeps.
pub fn record(look: &Look, snapshot: Snapshot) -> EngineResult<(u32, Vec<Snapshot>)> {
    let machine = snapshot.machine.clone();
    let (keep, dropped) = Store::update(&look.data_dir, |store| {
        store.snapshots.push(snapshot);
        let keep = store.keep_of(&machine);
        (keep, store.prune(&machine, keep))
    })?;
    for s in &dropped {
        remove_file(&look.snapshots_dir(), s);
    }
    Ok((keep, dropped))
}

/// "Took 812 MB from 2.1 GB in 41 s".
pub fn took_text(bytes: u64, tar: u64, took: Duration) -> String {
    format!("{} from {} in {}", size_text(bytes), size_text(tar), seconds(took))
}

pub fn seconds(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 { format!("{s:.1} s") } else { format!("{:.0} s", s) }
}

/// The verdict a finished snapshot gets.
pub fn taken_verdict(timeline: &mut Timeline<'_>, name: &str, snapshot: &Snapshot, dropped: usize) -> Report {
    let mut summary = format!("Took a snapshot of {name}: {}.", size_text(snapshot.bytes));
    if dropped > 0 {
        summary.push_str(&format!(" {} older {} went to keep the newest.", dropped, if dropped == 1 { "one" } else { "ones" }));
    }
    timeline.verdict(StepStatus::Pass, summary)
}

// ───────────── Streams ─────────────

/// The end of what a process printed, for its error.
async fn tail(reader: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let Some(mut reader) = reader else { return String::new() };
    let mut kept: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    while let Ok(n) = reader.read(&mut buf).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 64 << 10 {
            kept.drain(..kept.len() - (64 << 10));
        }
    }
    String::from_utf8_lossy(&kept).replace('\0', "")
}

async fn exited(child: &mut tokio::process::Child, exe: &Path, out: String, err: String) -> EngineResult<()> {
    let status = tokio::time::timeout(EXIT, child.wait()).await.map_err(|_| EngineError::Timeout(EXIT.as_secs()))??;
    if status.success() { Ok(()) } else { Err(crate::streams::exit_error(exe, status.code(), &err, &out)) }
}

/// Streams a command's output (`wsl --export <distro> -`) through zstd into `to`, reporting the bytes
/// read. Returns the bytes it read and the file's size. A failed or cancelled run leaves no file.
pub async fn export_zstd(
    exe: &Path,
    args: &[String],
    to: &Path,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<(u64, u64)> {
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let result = export_zstd_untimed(exe, args, to, token, progress).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(to).await;
    }
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

async fn export_zstd_untimed(
    exe: &Path,
    args: &[String],
    to: &Path,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<(u64, u64)> {
    if let Some(parent) = to.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| EngineError::Io(format!("Quayside couldn't make {}: {e}", parent.display())))?;
    }
    let mut child = cli::command(exe, args).spawn()?;
    cli::contain(&child);
    let mut stdout = child.stdout.take().ok_or_else(|| EngineError::Io("Quayside couldn't read the export.".into()))?;
    let errors = tokio::spawn(tail(child.stderr.take()));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
    let path = to.to_path_buf();
    let writer = tokio::task::spawn_blocking(move || -> std::io::Result<u64> {
        let file = std::fs::File::create(&path)?;
        let mut zstd = zstd::stream::write::Encoder::new(std::io::BufWriter::with_capacity(CHUNK, file), LEVEL)?;
        while let Some(chunk) = rx.blocking_recv() {
            zstd.write_all(&chunk)?;
        }
        zstd.finish()?.flush()?;
        Ok(std::fs::metadata(&path)?.len())
    });
    let mut read = 0u64;
    let mut out_tail: Vec<u8> = Vec::new();
    loop {
        let mut chunk = vec![0u8; CHUNK];
        let n = tokio::select! {
            () = token.cancelled() => {
                let _ = child.kill().await;
                drop(tx);
                let _ = writer.await;
                return Err(EngineError::Cancelled);
            }
            n = stdout.read(&mut chunk) => n?,
        };
        if n == 0 {
            break;
        }
        chunk.truncate(n);
        read += n as u64;
        // What a failing export prints goes to stdout on some WSL versions; keep its start.
        if out_tail.len() < 4096 {
            out_tail.extend_from_slice(&chunk[..n.min(4096 - out_tail.len())]);
        }
        if tx.send(chunk).await.is_err() {
            break;
        }
        progress(read);
    }
    drop(tx);
    let written = writer.await.map_err(|e| EngineError::Io(e.to_string()))?;
    let err = errors.await.unwrap_or_default();
    // A tar starts with a header: printable text there is an error message, not a file system.
    let out = if read < 4096 { String::from_utf8_lossy(&out_tail).replace('\0', "") } else { String::new() };
    exited(&mut child, exe, out, err).await?;
    let written = written.map_err(|e| EngineError::Io(format!("Quayside couldn't write the snapshot: {e}")))?;
    if read == 0 {
        return Err(EngineError::Command { message: "The export was empty.".into(), detail: None });
    }
    Ok((read, written))
}

/// Feeds a zstd file, decompressed, to a command's input (`wsl --import <distro> <folder> -`),
/// reporting the bytes fed. Returns how many.
pub async fn import_zstd(exe: &Path, args: &[String], from: &Path, token: &CancellationToken, progress: &mut (dyn FnMut(u64) + Send)) -> EngineResult<u64> {
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let path = from.to_path_buf();
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(8);
    let reader = tokio::task::spawn_blocking(move || {
        let run = || -> std::io::Result<()> {
            let mut zstd = zstd::stream::read::Decoder::new(std::fs::File::open(&path)?)?;
            loop {
                let mut chunk = vec![0u8; CHUNK];
                let n = zstd.read(&mut chunk)?;
                if n == 0 {
                    return Ok(());
                }
                chunk.truncate(n);
                if tx.blocking_send(Ok(chunk)).is_err() {
                    return Ok(());
                }
            }
        };
        if let Err(e) = run() {
            let _ = tx.blocking_send(Err(e));
        }
    });
    let result = feed(exe, args, rx, token, progress).await;
    let _ = reader.await;
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

/// Pipes one command's output into another's input (`wsl --export a -` into `wsl --import b … -`).
pub async fn pipe(
    exe: &Path,
    from_args: &[String],
    to_args: &[String],
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<u64> {
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let mut source = cli::command(exe, from_args).spawn()?;
    cli::contain(&source);
    let mut stdout = source.stdout.take().ok_or_else(|| EngineError::Io("Quayside couldn't read the export.".into()))?;
    let errors = tokio::spawn(tail(source.stderr.take()));
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(8);
    let pump = tokio::spawn(async move {
        loop {
            let mut chunk = vec![0u8; CHUNK];
            match stdout.read(&mut chunk).await {
                Ok(0) => return,
                Ok(n) => {
                    chunk.truncate(n);
                    if tx.send(Ok(chunk)).await.is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    return;
                }
            }
        }
    });
    let fed = feed(exe, to_args, rx, token, progress).await;
    if fed.is_err() {
        let _ = source.kill().await;
    }
    pump.abort();
    let err = errors.await.unwrap_or_default();
    let exported = if fed.is_ok() { exited(&mut source, exe, String::new(), err).await } else { Ok(()) };
    let result = fed.and_then(|n| exported.map(|()| n));
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, to_args, started, result.as_ref().map(|_| None));
    result
}

/// Writes what arrives on `rx` to a new command's input, then waits for it to finish.
async fn feed(
    exe: &Path,
    args: &[String],
    mut rx: tokio::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<u64> {
    let mut command = cli::command(exe, args);
    command.stdin(Stdio::piped());
    let mut child = command.spawn()?;
    cli::contain(&child);
    let mut stdin = child.stdin.take().ok_or_else(|| EngineError::Io("Quayside couldn't write to the import.".into()))?;
    let outputs = tokio::spawn(tail(child.stdout.take()));
    let errors = tokio::spawn(tail(child.stderr.take()));
    let mut fed = 0u64;
    let mut broke = None;
    loop {
        let chunk = tokio::select! {
            () = token.cancelled() => {
                let _ = child.kill().await;
                return Err(EngineError::Cancelled);
            }
            chunk = rx.recv() => chunk,
        };
        let chunk = match chunk {
            None => break,
            Some(Err(e)) => {
                let _ = child.kill().await;
                return Err(EngineError::Io(format!("Quayside couldn't read the snapshot: {e}")));
            }
            Some(Ok(chunk)) => chunk,
        };
        let wrote = tokio::select! {
            () = token.cancelled() => {
                let _ = child.kill().await;
                return Err(EngineError::Cancelled);
            }
            wrote = stdin.write_all(&chunk) => wrote,
        };
        if let Err(e) = wrote {
            // The command stopped reading, which means it failed: its own words say why.
            broke = Some(e);
            break;
        }
        fed += chunk.len() as u64;
        progress(fed);
    }
    drop(stdin);
    let out = outputs.await.unwrap_or_default();
    let err = errors.await.unwrap_or_default();
    exited(&mut child, exe, out, err).await?;
    if let Some(e) = broke {
        return Err(EngineError::Io(format!("The import stopped reading: {e}")));
    }
    Ok(fed)
}
