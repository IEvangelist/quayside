//! Snapshots of machines, and what Quayside remembers about the machines it made, in
//! `machines.json`.
//!
//! A WSL snapshot is `wsl --export <distro> -` streamed through zstd into
//! `snapshots/wsl/<distro>/<id>.tar.zst` under Quayside's data folder (`places`), with the
//! distro's WSL version and default user beside it, since a tar carries neither. Restoring makes a
//! new distro from it, or replaces the distro's disk with it, keeping a snapshot of what was there
//! first unless asked not to. Lima keeps its own snapshots inside a QEMU instance's disk; Quayside
//! lists, takes, applies and deletes them with `limactl snapshot`. Each machine keeps its newest few
//! (5 unless Settings or the machine say otherwise), and older ones go when a new one is taken; a
//! snapshot an agent takes only ever pushes out snapshots agents took.
//!
//! A WSL snapshot's SHA-256 is taken as it's written and kept in `machines.json`, in the private
//! config folder rather than beside the file, and restoring checks the file against it as it
//! streams into `wsl --import`: the end of the stream waits for the check, so a file that changed
//! since it was taken is never imported whole.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
    /// Its file's SHA-256, taken as the file was written. Restoring checks the file against it; a
    /// snapshot taken before Quayside kept one has none.
    #[serde(default)]
    pub sha256: Option<String>,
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

    /// Adds a new snapshot and drops what it pushes out past what its machine keeps: the oldest
    /// of any for one you took, and only ones agents took for an agent's (`agent_pushes_out`).
    /// Returns what it dropped and how many it kept past the count because they're yours.
    pub fn add(&mut self, snapshot: Snapshot) -> (u32, Vec<Snapshot>, u32) {
        let (machine, reason) = (snapshot.machine.clone(), snapshot.reason);
        let keep = self.keep_of(&machine);
        if reason != Reason::Agent {
            self.snapshots.push(snapshot);
            return (keep, self.prune(&machine, keep), 0);
        }
        let (out, over) = agent_pushes_out(&self.of(&machine), keep);
        let (kept, dropped): (Vec<Snapshot>, Vec<Snapshot>) =
            std::mem::take(&mut self.snapshots).into_iter().partition(|s| s.machine != machine || !out.iter().any(|o| o.id == s.id));
        self.snapshots = kept;
        self.snapshots.push(snapshot);
        (keep, dropped, over)
    }
}

/// What one more snapshot an agent takes pushes out of `list`, a machine's snapshots that count
/// toward the newest `keep` it keeps: only snapshots agents took, oldest first, never one you took
/// or one kept before a restore. Also how many it keeps past `keep` because they aren't an agent's.
pub fn agent_pushes_out(list: &[Snapshot], keep: u32) -> (Vec<Snapshot>, u32) {
    if keep == 0 {
        return (Vec::new(), 0);
    }
    let excess = (list.len() + 1).saturating_sub(keep as usize);
    let mut agents: Vec<&Snapshot> = list.iter().filter(|s| s.reason == Reason::Agent).collect();
    agents.sort_by(|a, b| a.taken_ms.cmp(&b.taken_ms).then_with(|| a.id.cmp(&b.id)));
    let out: Vec<Snapshot> = agents.into_iter().take(excess).cloned().collect();
    let over = (excess - out.len()) as u32;
    (out, over)
}

/// "12 December", or "12 December 2025" in another year: the day a snapshot was taken, in UTC as
/// its id is.
pub fn day_text(taken_ms: u64, now_ms: u64) -> String {
    let at = |ms: u64| time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let (taken, now) = (at(taken_ms), at(now_ms));
    if taken.year() == now.year() { format!("{} {}", taken.day(), taken.month()) } else { format!("{} {} {}", taken.day(), taken.month(), taken.year()) }
}

/// What an agent's prompt says the snapshot it asks for deletes, when it deletes any.
pub fn deletes_text(out: &[Snapshot], now_ms: u64) -> Option<String> {
    let mut days: Vec<String> = Vec::new();
    for s in out {
        let day = day_text(s.taken_ms, now_ms);
        if !days.contains(&day) {
            days.push(day);
        }
    }
    let days = match days.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some(match out.len() {
        1 => format!("Deletes the snapshot from {days}, which an agent took."),
        n => format!("Deletes {n} snapshots agents took, from {days}."),
    })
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
        Provider::Lima => super::lima::snapshot_take(look, machine, note, reason, token, send).await,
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

/// What adding a snapshot did to its machine's others.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Added {
    /// How many the machine keeps.
    pub keep: u32,
    pub dropped: Vec<Snapshot>,
    /// How many it has past `keep`, because an agent's snapshot never removes yours.
    pub over: u32,
}

/// Records a new snapshot and drops what it pushes out past what the machine keeps.
pub fn record(look: &Look, snapshot: Snapshot) -> EngineResult<Added> {
    let (keep, dropped, over) = Store::update(&look.data_dir, |store| store.add(snapshot))?;
    for s in &dropped {
        remove_file(&look.snapshots_dir(), s);
    }
    Ok(Added { keep, dropped, over })
}

/// What one more snapshot an agent takes of `machine` would delete, for the prompt that asks for
/// it, and how many it would keep past the count.
pub async fn agent_plan(look: &Look, machine: &Machine) -> EngineResult<(Vec<Snapshot>, u32)> {
    match machine.provider {
        Provider::Lima => {
            let keep = Store::load(&look.data_dir).keep_of(&machine.id);
            let ours: Vec<Snapshot> = super::lima::snapshots(look, machine).await?.into_iter().filter(|s| super::lima::ours(&s.id)).collect();
            Ok(agent_pushes_out(&ours, keep))
        }
        _ => {
            let store = Store::load(&look.data_dir);
            Ok(agent_pushes_out(&store.of(&machine.id), store.keep_of(&machine.id)))
        }
    }
}

/// "Took 812 MB from 2.1 GB in 41 s".
pub fn took_text(bytes: u64, tar: u64, took: Duration) -> String {
    format!("{} from {} in {}", size_text(bytes), size_text(tar), seconds(took))
}

pub fn seconds(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 { format!("{s:.1} s") } else { format!("{:.0} s", s) }
}

/// What a new snapshot did to the others, after the sentence saying it was taken.
pub fn added_text(name: &str, reason: Reason, added: &Added) -> String {
    let mut text = String::new();
    let dropped = added.dropped.len();
    match (dropped, reason) {
        (0, _) => {}
        (1, Reason::Agent) => text.push_str(&format!(" An older one an agent took went to keep the newest {}.", added.keep)),
        (n, Reason::Agent) => text.push_str(&format!(" {n} older ones agents took went to keep the newest {}.", added.keep)),
        (n, _) => text.push_str(&format!(" {} older {} went to keep the newest.", n, if n == 1 { "one" } else { "ones" })),
    }
    if added.over > 0 {
        text.push_str(&format!(" {name} keeps {}, but an agent's snapshot never removes yours, so it has {} now.", added.keep, added.keep + added.over));
    }
    text
}

/// The verdict a finished snapshot gets.
pub fn taken_verdict(timeline: &mut Timeline<'_>, name: &str, snapshot: &Snapshot, added: &Added) -> Report {
    let summary = format!("Took a snapshot of {name}: {}.{}", size_text(snapshot.bytes), added_text(name, snapshot.reason, added));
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

/// A writer that hashes what goes through it, so a snapshot's SHA-256 is taken while it's written.
struct HashWrite<W: Write> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> Write for HashWrite<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A reader that hashes what it reads, so a file is checked as it streams into an import.
struct HashRead<R: Read> {
    inner: R,
    hasher: Sha256,
}

impl<R: Read> Read for HashRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

fn hex(hasher: Sha256) -> String {
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Streams a command's output (`wsl --export <distro> -`) through zstd into `to`, reporting the bytes
/// read. Returns the bytes it read, the file's size and its SHA-256, taken as it was written. A
/// failed or cancelled run leaves no file.
pub async fn export_zstd(
    exe: &Path,
    args: &[String],
    to: &Path,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<(u64, u64, String)> {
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
) -> EngineResult<(u64, u64, String)> {
    if let Some(parent) = to.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| EngineError::Io(format!("Quayside couldn't make {}: {e}", parent.display())))?;
    }
    let mut child = cli::command(exe, args).spawn()?;
    cli::contain(&child);
    let mut stdout = child.stdout.take().ok_or_else(|| EngineError::Io("Quayside couldn't read the export.".into()))?;
    let errors = tokio::spawn(tail(child.stderr.take()));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
    let path = to.to_path_buf();
    let writer = tokio::task::spawn_blocking(move || -> std::io::Result<(u64, String)> {
        let file = HashWrite { inner: std::fs::File::create(&path)?, hasher: Sha256::new() };
        let mut zstd = zstd::stream::write::Encoder::new(std::io::BufWriter::with_capacity(CHUNK, file), LEVEL)?;
        while let Some(chunk) = rx.blocking_recv() {
            zstd.write_all(&chunk)?;
        }
        let file = zstd.finish()?.into_inner().map_err(|e| e.into_error())?;
        Ok((std::fs::metadata(&path)?.len(), hex(file.hasher)))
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
    let (written, sha256) = written.map_err(|e| EngineError::Io(format!("Quayside couldn't write the snapshot: {e}")))?;
    if read == 0 {
        return Err(EngineError::Command { message: "The export was empty.".into(), detail: None });
    }
    Ok((read, written, sha256))
}

/// What a file streamed into an import must hash to, and the error for one that doesn't, given
/// what it should be and what it is.
#[derive(Clone, Copy)]
pub struct Check<'a> {
    pub sha256: &'a str,
    pub changed: fn(&str, &str) -> EngineError,
}

/// What restoring a snapshot that changed since it was taken says.
pub const CHANGED: &str = "This snapshot changed since Quayside took it, so Quayside didn't restore it. Take a new one, or restore another.";

/// The error for a snapshot whose SHA-256 isn't the one recorded when it was taken.
pub fn snapshot_changed(expected: &str, actual: &str) -> EngineError {
    EngineError::Command { message: CHANGED.into(), detail: Some(format!("Expected {expected}\nGot      {actual}")) }
}

/// The bytes of a stream held back from an import until the file's hash is checked: an import that
/// stops short of its end can't finish, so a file that changed is never imported whole.
const HOLD: usize = 1 << 20;

/// A `Check` the reading thread owns.
type Expect = (String, fn(&str, &str) -> EngineError);

/// Reads `path` into `tx` for an import, through zstd when `zstd` is set, hashing the file as it
/// goes. The last `HOLD` bytes go only once the hash matches `check`; when it doesn't, an error
/// goes instead. Runs on the blocking pool.
fn stream_file(path: &Path, zstd: bool, check: Option<Expect>, tx: &tokio::sync::mpsc::Sender<EngineResult<Vec<u8>>>) -> EngineResult<()> {
    let unreadable = |e: std::io::Error| EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display()));
    let mut file = HashRead { inner: std::fs::File::open(path).map_err(unreadable)?, hasher: Sha256::new() };
    let mut held: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let mut held_bytes = 0usize;
    {
        let mut source: Box<dyn Read + '_> =
            if zstd { Box::new(zstd::stream::read::Decoder::new(&mut file).map_err(unreadable)?) } else { Box::new(&mut file) };
        loop {
            let mut chunk = vec![0u8; CHUNK];
            let n = source.read(&mut chunk).map_err(unreadable)?;
            if n == 0 {
                break;
            }
            chunk.truncate(n);
            held_bytes += n;
            held.push_back(chunk);
            while held.front().is_some_and(|front| held_bytes - front.len() >= HOLD) {
                let Some(front) = held.pop_front() else { break };
                held_bytes -= front.len();
                if tx.blocking_send(Ok(front)).is_err() {
                    return Ok(());
                }
            }
        }
    }
    // Anything after the compressed data is part of the file too.
    std::io::copy(&mut file, &mut std::io::sink()).map_err(unreadable)?;
    if let Some((expected, changed)) = check {
        let actual = hex(file.hasher);
        if !actual.eq_ignore_ascii_case(&expected) {
            return Err(changed(&expected, &actual));
        }
    }
    for chunk in held {
        if tx.blocking_send(Ok(chunk)).is_err() {
            break;
        }
    }
    Ok(())
}

/// Feeds a file to a command's input (`wsl --import <distro> <folder> -`), decompressed from zstd
/// when `zstd` is set, reporting the bytes fed. With `check`, the file is hashed as it streams, and a
/// file that doesn't match stops the import before its end. Returns how many bytes it fed.
pub async fn import_file(
    exe: &Path,
    args: &[String],
    from: &Path,
    zstd: bool,
    check: Option<Check<'_>>,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<u64> {
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let path = from.to_path_buf();
    let check = check.map(|c| (c.sha256.to_string(), c.changed));
    let (tx, rx) = tokio::sync::mpsc::channel::<EngineResult<Vec<u8>>>(8);
    let reader = tokio::task::spawn_blocking(move || {
        if let Err(e) = stream_file(&path, zstd, check, &tx) {
            let _ = tx.blocking_send(Err(e));
        }
    });
    let result = feed(exe, args, rx, token, progress).await;
    let _ = reader.await;
    crate::telemetry::process(crate::telemetry::CallKind::Stream, exe, args, started, result.as_ref().map(|_| None));
    result
}

/// Feeds a zstd file, decompressed, to a command's input, as `import_file` does: a snapshot,
/// checked against the SHA-256 recorded when it was taken when there is one.
pub async fn import_zstd(
    exe: &Path,
    args: &[String],
    from: &Path,
    sha256: Option<&str>,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64) + Send),
) -> EngineResult<u64> {
    import_file(exe, args, from, true, sha256.map(|sha256| Check { sha256, changed: snapshot_changed }), token, progress).await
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
    let (tx, rx) = tokio::sync::mpsc::channel::<EngineResult<Vec<u8>>>(8);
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
                    let _ = tx.send(Err(EngineError::Io(format!("Quayside couldn't read the export: {e}")))).await;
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

/// Writes what arrives on `rx` to a new command's input, then waits for it to finish. An error on
/// `rx` stops the command before its input ends.
async fn feed(
    exe: &Path,
    args: &[String],
    mut rx: tokio::sync::mpsc::Receiver<EngineResult<Vec<u8>>>,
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
    let mut broke = false;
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
                return Err(e);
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
        if wrote.is_err() {
            // The command stopped reading. Its exit says whether it failed (in its own words) or
            // had all it needed, as tar does at an archive's end marker, before the padding after it.
            broke = true;
            break;
        }
        fed += chunk.len() as u64;
        progress(fed);
    }
    drop(stdin);
    let out = outputs.await.unwrap_or_default();
    let err = errors.await.unwrap_or_default();
    exited(&mut child, exe, out, err).await?;
    if broke {
        // It succeeded: what's left goes nowhere, so the export can finish rather than fail on a
        // closed pipe.
        loop {
            let chunk = tokio::select! {
                () = token.cancelled() => return Err(EngineError::Cancelled),
                chunk = rx.recv() => chunk,
            };
            match chunk {
                None => break,
                Some(Err(e)) => return Err(e),
                Some(Ok(_)) => {}
            }
        }
    }
    Ok(fed)
}
