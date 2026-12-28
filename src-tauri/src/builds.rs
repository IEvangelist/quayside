//! Build history. Every build Quayside runs is recorded with its settings, steps, outcome and full
//! log, so it can be reviewed later and run again. Records live in `<data>/builds/<id>.json`, with
//! the log beside them in `<id>.log`; only the newest `MAX_BUILDS` are kept. While a build runs,
//! viewers `follow` its log: what's in the file, then each line as it's written.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        build::{BuildProgress, BuildSpec, StepStatus, now_ms},
        error::{EngineError, EngineResult},
        model::EngineKind,
        parse::strip_ansi,
    },
    locks::LockExt,
    persist,
    streams::{Signal, stream_lines},
};

pub const MAX_BUILDS: usize = 100;
/// A runaway build can print gigabytes; past this the log keeps a note instead of more lines.
const MAX_LOG_BYTES: u64 = 20 << 20;
/// While a build runs, its record is rewritten at most this often so the UI can follow along.
const SAVE_EVERY: Duration = Duration::from_millis(750);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BuildStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// Quayside closed or crashed while the build was running.
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRecord {
    pub id: String,
    pub engine: EngineKind,
    pub spec: BuildSpec,
    pub status: BuildStatus,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub progress: BuildProgress,
    pub error: Option<String>,
    pub log_bytes: u64,
    /// The image a successful build made, as the engine lists it, so the next build of the same
    /// tag can be compared with it. Older records don't have it.
    #[serde(default)]
    pub image_id: Option<String>,
    /// Set when the build was one target of a Bake run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bake: Option<BakeOrigin>,
    /// BuildKit's own record of this build (`builder/node/id`), for its BuildKit history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buildkit_ref: Option<String>,
}

/// Where a Bake target's build came from, to run it again the same way.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BakeOrigin {
    /// The folder Bake ran in.
    pub folder: String,
    /// The definition files it read; empty for the folder's own.
    #[serde(default)]
    pub files: Vec<String>,
    /// This build's target.
    pub target: String,
    /// What the run was asked to build: targets or groups, or nothing for the default.
    #[serde(default)]
    pub asked: Vec<String>,
    /// The run this target was part of; every target of one run shares it.
    pub run: String,
    /// The Dockerfile, when the definition writes it inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dockerfile_inline: Option<String>,
    /// Every platform the target builds for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// The builder the run used, when one was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<String>,
}

fn dir(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "builds")
}

/// Build ids come from the frontend; keep them to UUID characters so they can't name other files.
fn checked(id: &str) -> EngineResult<&str> {
    if !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(id)
    } else {
        Err(EngineError::InvalidInput("That isn't a build Quayside knows about.".into()))
    }
}

fn save(data_dir: &Path, record: &BuildRecord) -> std::io::Result<()> {
    let json = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    persist::write_atomic(&dir(data_dir).join(format!("{}.json", record.id)), &json)
}

/// Saves a record whose build has already happened; a failure can only be logged.
fn save_logged(data_dir: &Path, record: &BuildRecord) {
    if let Err(e) = save(data_dir, record) {
        crate::telemetry::warn("save build", &record.id, &format!("Couldn't save the build record: {e}"));
    }
}

/// Records one build as it runs.
pub struct BuildLog {
    data_dir: PathBuf,
    record: BuildRecord,
    log: Option<fs::File>,
    last_save: Instant,
    /// Lines for viewers following the log while it's written.
    live: broadcast::Sender<Arc<LiveLine>>,
}

/// A line a running build wrote, and where it starts in the log file.
#[derive(Debug)]
struct LiveLine {
    start: u64,
    /// With its line break.
    text: String,
}

impl LiveLine {
    fn end(&self) -> u64 {
        self.start + self.text.len() as u64
    }
}

/// Builds running now, for `follow`. A build leaves when its `BuildLog` is dropped, which ends
/// every follower.
static LIVE: Mutex<BTreeMap<String, broadcast::Sender<Arc<LiveLine>>>> = Mutex::new(BTreeMap::new());
/// Lines a follower can fall behind by before it rereads the file instead.
const LIVE_LINES: usize = 1024;

impl BuildLog {
    pub fn start(data_dir: &Path, id: &str, engine: EngineKind, spec: &BuildSpec) -> EngineResult<Self> {
        Self::start_from(data_dir, id, engine, spec, None)
    }

    /// Starts recording a build, noting the Bake run it belongs to.
    pub fn start_from(data_dir: &Path, id: &str, engine: EngineKind, spec: &BuildSpec, bake: Option<BakeOrigin>) -> EngineResult<Self> {
        let id = checked(id)?.to_string();
        let folder = dir(data_dir);
        let _ = fs::create_dir_all(&folder);
        let log = fs::File::create(folder.join(format!("{id}.log"))).ok();
        let record = BuildRecord {
            id,
            engine,
            spec: spec.clone(),
            status: BuildStatus::Running,
            started_ms: now_ms(),
            finished_ms: None,
            progress: BuildProgress::default(),
            error: None,
            log_bytes: 0,
            image_id: None,
            bake,
            buildkit_ref: None,
        };
        save(data_dir, &record).map_err(|e| EngineError::Io(format!("Couldn't record this build: {e}")))?;
        prune(data_dir);
        let (live, _) = broadcast::channel(LIVE_LINES);
        LIVE.lock_safe().insert(record.id.clone(), live.clone());
        Ok(Self { data_dir: data_dir.to_path_buf(), record, log, last_save: Instant::now(), live })
    }

    pub fn line(&mut self, raw: &str) {
        if self.log.is_none() {
            return;
        }
        let text = strip_ansi(raw);
        let text = text.trim_end_matches(['\r', '\n']);
        if self.record.log_bytes + text.len() as u64 > MAX_LOG_BYTES {
            self.write(&format!("… Quayside stopped recording this log at {} MB.", MAX_LOG_BYTES >> 20));
            self.log = None;
            return;
        }
        self.write(text);
    }

    /// Appends a line in one write, so a follower reading the file never sees half of it, and
    /// passes it on to followers.
    fn write(&mut self, text: &str) {
        let Some(file) = self.log.as_mut() else { return };
        let line = format!("{text}\n");
        if file.write_all(line.as_bytes()).is_ok() {
            let start = self.record.log_bytes;
            self.record.log_bytes += line.len() as u64;
            if self.live.receiver_count() > 0 {
                let _ = self.live.send(Arc::new(LiveLine { start, text: line }));
            }
        }
    }

    pub fn progress(&mut self, progress: &BuildProgress) {
        self.record.progress = progress.clone();
        if self.last_save.elapsed() >= SAVE_EVERY {
            self.last_save = Instant::now();
            save_logged(&self.data_dir, &self.record);
        }
    }

    /// BuildKit's own record of this build, once the run says which it is.
    pub fn note_buildkit_ref(&mut self, reference: Option<String>) {
        self.record.buildkit_ref = reference;
    }

    pub fn finish(mut self, progress: &BuildProgress, result: &EngineResult<()>, image_id: Option<String>) {
        self.record.progress = progress.clone();
        self.record.finished_ms = Some(now_ms());
        self.record.image_id = image_id;
        self.record.status = match result {
            Ok(()) => BuildStatus::Succeeded,
            Err(EngineError::Cancelled) => BuildStatus::Cancelled,
            Err(_) => BuildStatus::Failed,
        };
        // A build that stopped leaves no step running.
        if result.is_err() {
            self.record.progress.cancel_running();
        }
        if let Err(e) = result
            && !matches!(e, EngineError::Cancelled)
        {
            self.record.error = progress.error.clone().or_else(|| Some(e.to_string()));
        }
        if let Some(file) = self.log.as_mut() {
            let _ = file.flush();
        }
        save_logged(&self.data_dir, &self.record);
    }
}

impl Drop for BuildLog {
    fn drop(&mut self) {
        let mut live = LIVE.lock_safe();
        if live.get(&self.record.id).is_some_and(|tx| tx.same_channel(&self.live)) {
            live.remove(&self.record.id);
        }
    }
}

/// Runs a build and records it in the history under `id`, reporting step-by-step progress as it
/// changes. Builds started from the Build dialog and by watch rebuilds both come through here, so
/// both show on the Builds page with their log. Failures report the build's own error.
pub async fn run(backend: &Backend, data_dir: &Path, id: &str, spec: &BuildSpec, token: CancellationToken, mut on_progress: impl FnMut(&BuildProgress)) -> EngineResult<()> {
    let load = crate::engine::builders::keeps_images(backend, spec.builder.as_deref()).await;
    let args = backend.args_build_loading(spec, load)?;
    let mut history = BuildLog::start(data_dir, id, backend.kind, spec)?;
    let mut progress = BuildProgress::default();
    let mut received = false;
    let pty_result = crate::pty::stream_pty(&backend.exe, &args, token.clone(), |line| {
        received = true;
        history.line(&line);
        if progress.apply(&line) {
            history.progress(&progress);
            on_progress(&progress);
        }
    })
    .await;
    let result = match pty_result {
        Err(EngineError::Io(_)) if !received => {
            let mut dirty = false;
            stream_lines(&backend.exe, &args, token, |signal| match signal {
                Signal::Line { text, .. } => {
                    history.line(&text);
                    dirty |= progress.apply(&text);
                }
                Signal::Tick if dirty => {
                    history.progress(&progress);
                    on_progress(&progress);
                    dirty = false;
                }
                _ => {}
            })
            .await
        }
        other => other,
    };
    if result.is_ok() {
        progress.complete();
    }
    on_progress(&progress);
    let image_id = match &result {
        Ok(()) => built_image(backend, spec).await,
        Err(_) => None,
    };
    history.finish(&progress, &result, image_id);
    match (result, progress.error) {
        (Err(EngineError::Command { .. }), Some(message)) => {
            let detail = progress.steps.iter().find(|s| s.status == StepStatus::Failed).map(|s| format!("{}\n{}", s.instruction, s.output.join("\n")));
            Err(EngineError::Command { message, detail })
        }
        (other, _) => other,
    }
}

/// Whether `repository:tag` from an image list names `reference` (`app` means `app:latest`).
fn names(repository: Option<&str>, tag: Option<&str>, reference: &str) -> bool {
    let bare = |r: &str| r.strip_suffix(":latest").map(str::to_string).unwrap_or_else(|| r.to_string());
    let listed = format!("{}:{}", repository.unwrap_or_default(), tag.unwrap_or("latest"));
    bare(&listed) == bare(reference)
}

/// The ID of the image a build just tagged.
async fn built_image(backend: &Backend, spec: &BuildSpec) -> Option<String> {
    let tag = spec.tags.first()?;
    let images = backend.images().await.ok()?;
    image_tagged(&images, tag)
}

/// The image in a list that `tag` names.
pub(crate) fn image_tagged(images: &[crate::engine::model::Image], tag: &str) -> Option<String> {
    images.iter().find(|i| names(i.repository.as_deref(), i.tag.as_deref(), tag)).map(|i| i.id.clone())
}

/// Every record, newest first, each known by its file's name: an id inside the file is never
/// trusted to name what gets deleted.
fn read_all(data_dir: &Path) -> Vec<BuildRecord> {
    let Ok(entries) = fs::read_dir(dir(data_dir)) else { return Vec::new() };
    let mut records: Vec<BuildRecord> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let id = checked(p.file_stem()?.to_str()?).ok()?.to_string();
            let record: BuildRecord = persist::load_json(&p)?;
            Some(BuildRecord { id, ..record })
        })
        .collect();
    records.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
    records
}

/// Logs with no record beside them, left by a build whose record went. One written in the last
/// minute may belong to a build that's just starting, so it stays.
fn orphan_logs(data_dir: &Path) -> Vec<String> {
    let folder = dir(data_dir);
    let Ok(entries) = fs::read_dir(&folder) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .filter(|p| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age >= Duration::from_secs(60))))
        .filter_map(|p| checked(p.file_stem()?.to_str()?).ok().map(str::to_string))
        .filter(|id| !folder.join(format!("{id}.json")).exists())
        .collect()
}

/// Newest first. A record still marked running whose job is gone was cut short by Quayside exiting.
pub fn list(data_dir: &Path, engine: Option<EngineKind>, is_live: impl Fn(&str) -> bool) -> Vec<BuildRecord> {
    let mut records = read_all(data_dir);
    records.retain(|r| engine.is_none_or(|e| r.engine == e));
    for r in records.iter_mut().filter(|r| r.status == BuildStatus::Running && !is_live(&r.id)) {
        r.status = BuildStatus::Interrupted;
        r.finished_ms.get_or_insert(r.started_ms);
        save_logged(data_dir, r);
    }
    records
}

pub fn get(data_dir: &Path, id: &str, is_live: impl Fn(&str) -> bool) -> EngineResult<BuildRecord> {
    let id = checked(id)?;
    let mut record: BuildRecord =
        persist::load_json(&dir(data_dir).join(format!("{id}.json"))).ok_or_else(|| EngineError::InvalidInput("This build is no longer in the history.".into()))?;
    if record.status == BuildStatus::Running && !is_live(id) {
        record.status = BuildStatus::Interrupted;
        record.finished_ms.get_or_insert(record.started_ms);
        save_logged(data_dir, &record);
    }
    Ok(record)
}

/// Part of a build log, from the byte offset asked for up to `next`, where the following read starts.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogChunk {
    pub text: String,
    pub next: u64,
}

const LOG_CHUNK: u64 = 4 * 1024 * 1024;

/// Reads the build log from byte `from`, so a running build's log can be followed without
/// re-sending what the viewer already has. A chunk ends on a line break when there's more to come,
/// and never inside a UTF-8 character.
pub fn log(data_dir: &Path, id: &str, from: u64) -> EngineResult<LogChunk> {
    use std::io::{Read, Seek, SeekFrom};
    let id = checked(id)?;
    let Ok(mut file) = fs::File::open(dir(data_dir).join(format!("{id}.log"))) else {
        return Ok(LogChunk { text: String::new(), next: 0 });
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    // A log that shrank was replaced; start over.
    let from = if from > len { 0 } else { from };
    file.seek(SeekFrom::Start(from)).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut bytes = Vec::new();
    file.take(LOG_CHUNK).read_to_end(&mut bytes).map_err(|e| EngineError::Io(e.to_string()))?;
    let more = from + (bytes.len() as u64) < len;
    let mut end = match std::str::from_utf8(&bytes) {
        Ok(_) => bytes.len(),
        Err(e) => e.valid_up_to(),
    };
    if more && let Some(newline) = bytes[..end].iter().rposition(|&b| b == b'\n') {
        end = newline + 1;
    }
    bytes.truncate(end);
    let next = from + end as u64;
    Ok(LogChunk { text: String::from_utf8(bytes).unwrap_or_default(), next })
}

/// How long a follower gathers lines before sending them, so a fast build sends a few batches a
/// second rather than a message per line.
const FOLLOW_BATCH: Duration = Duration::from_millis(100);
const FOLLOW_BATCH_BYTES: usize = 256 * 1024;

/// Follows a build's log from byte `from`: what's there now (always sent, even if empty, so the
/// viewer knows it's caught up), then each line as the build writes it, until the build ends or
/// `token` is cancelled. A build that isn't running sends what's there and returns.
pub async fn follow(data_dir: &Path, id: &str, from: u64, token: CancellationToken, mut send: impl FnMut(LogChunk)) -> EngineResult<()> {
    let id = checked(id)?;
    // Listen before reading, so nothing written in between is missed.
    let live = LIVE.lock_safe().get(id).map(|tx| tx.subscribe());
    let mut next = catch_up(data_dir, id, from, true, &mut send)?;
    let Some(mut live) = live else { return Ok(()) };
    let mut batch = String::new();
    let mut flush_at = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = token.cancelled() => return Ok(()),
            _ = tokio::time::sleep_until(flush_at), if !batch.is_empty() => send(LogChunk { text: std::mem::take(&mut batch), next }),
            line = live.recv() => match line {
                Ok(line) if line.end() <= next => {}
                Ok(line) if line.start <= next => {
                    if batch.is_empty() {
                        flush_at = tokio::time::Instant::now() + FOLLOW_BATCH;
                    }
                    batch.push_str(line.text.get((next - line.start) as usize..).unwrap_or(&line.text));
                    next = line.end();
                    if batch.len() >= FOLLOW_BATCH_BYTES {
                        send(LogChunk { text: std::mem::take(&mut batch), next });
                    }
                }
                // Lines were missed (this follower fell behind): the file has them.
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    if !batch.is_empty() {
                        send(LogChunk { text: std::mem::take(&mut batch), next });
                    }
                    next = catch_up(data_dir, id, next, false, &mut send)?;
                }
                Err(broadcast::error::RecvError::Closed) => {
                    if !batch.is_empty() {
                        send(LogChunk { text: std::mem::take(&mut batch), next });
                    }
                    catch_up(data_dir, id, next, false, &mut send)?;
                    return Ok(());
                }
            },
        }
    }
}

/// Sends the log from `from` to its end, in chunks; returns where the next read starts.
fn catch_up(data_dir: &Path, id: &str, mut from: u64, always: bool, send: &mut impl FnMut(LogChunk)) -> EngineResult<u64> {
    let mut first = always;
    loop {
        let chunk = log(data_dir, id, from)?;
        let next = chunk.next;
        let more = !chunk.text.is_empty() && next != from;
        if more || first {
            send(chunk);
        }
        first = false;
        if !more {
            return Ok(next);
        }
        from = next;
    }
}

fn remove_files(data_dir: &Path, id: &str) {
    let folder = dir(data_dir);
    let _ = fs::remove_file(folder.join(format!("{id}.json")));
    let _ = fs::remove_file(folder.join(format!("{id}.log")));
}

pub fn delete(data_dir: &Path, id: &str) -> EngineResult<()> {
    remove_files(data_dir, checked(id)?);
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Dockerfile {
    pub path: String,
    pub text: String,
    /// Written inline in a Bake definition, so `path` names the definition rather than a Dockerfile.
    pub inline: bool,
}

const MAX_DOCKERFILE_BYTES: u64 = 1 << 20;

/// Reads a Dockerfile through one handle, so it can't grow between a size check and the read.
/// `None` means it's larger than `MAX_DOCKERFILE_BYTES`.
pub(crate) fn read_dockerfile(path: &Path) -> EngineResult<Option<String>> {
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|f| f.take(MAX_DOCKERFILE_BYTES + 1).read_to_end(&mut bytes)).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok((bytes.len() as u64 <= MAX_DOCKERFILE_BYTES).then(|| String::from_utf8_lossy(&bytes).into_owned()))
}

/// The Dockerfile a build used, read from the host. Only files named by a recorded build are
/// readable, so this can't be used to read anything else on disk. A Bake target with an inline
/// Dockerfile has it in its record.
pub fn dockerfile(record: &BuildRecord) -> EngineResult<Dockerfile> {
    if let Some(bake) = &record.bake
        && let Some(text) = &bake.dockerfile_inline
    {
        let file = bake.files.first().map_or_else(|| PathBuf::from(&bake.folder).join("docker-bake.hcl"), PathBuf::from);
        return Ok(Dockerfile { path: file.to_string_lossy().into_owned(), text: text.clone(), inline: true });
    }
    let context = PathBuf::from(&record.spec.context);
    let candidates: Vec<PathBuf> = match record.spec.dockerfile.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(file) => {
            let file = PathBuf::from(file);
            vec![if file.is_absolute() { file } else { context.join(file) }]
        }
        None => ["Dockerfile", "Containerfile", "dockerfile"].iter().map(|n| context.join(n)).collect(),
    };
    let path = candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| EngineError::InvalidInput("The Dockerfile is no longer where this build found it.".into()))?;
    let text = read_dockerfile(&path)?.ok_or_else(|| EngineError::InvalidInput("This Dockerfile is too large to show here.".into()))?;
    Ok(Dockerfile { path: path.to_string_lossy().into_owned(), text, inline: false })
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BuildArgHint {
    pub key: String,
    pub value: Option<String>,
}

/// What a Dockerfile declares that a build can choose: named stages to target and build arguments.
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct DockerfileInfo {
    pub stages: Vec<String>,
    pub args: Vec<BuildArgHint>,
    pub from_count: usize,
}

pub fn parse_dockerfile(text: &str) -> DockerfileInfo {
    let mut info = DockerfileInfo::default();
    let mut logical = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('#') && logical.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_suffix('\\') {
            logical.push_str(rest);
            logical.push(' ');
            continue;
        }
        logical.push_str(line);
        let statement = std::mem::take(&mut logical);
        let mut words = statement.split_whitespace();
        let Some(keyword) = words.next() else { continue };
        match keyword.to_ascii_uppercase().as_str() {
            "FROM" => {
                info.from_count += 1;
                let rest: Vec<&str> = words.filter(|w| !w.starts_with("--")).collect();
                if let [_, as_kw, name, ..] = rest.as_slice() && as_kw.eq_ignore_ascii_case("as") && !info.stages.iter().any(|s| s == name) {
                    info.stages.push((*name).to_string());
                }
            }
            "ARG" => {
                for decl in words {
                    let (key, value) = match decl.split_once('=') {
                        Some((k, v)) => (k, Some(v.trim_matches('"').to_string())),
                        None => (decl, None),
                    };
                    if !key.is_empty() && !info.args.iter().any(|a| a.key == key) {
                        info.args.push(BuildArgHint { key: key.to_string(), value });
                    }
                }
            }
            _ => {}
        }
    }
    info
}

/// A file or folder dropped onto Quayside, resolved into what a build needs.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropTarget {
    pub context: String,
    /// Set when a specific file was dropped; otherwise the folder's own Dockerfile is used.
    pub dockerfile: Option<String>,
    /// The Dockerfile itself, either way.
    pub file: String,
    pub info: DockerfileInfo,
}

const DOCKERFILE_NAMES: [&str; 3] = ["Dockerfile", "Containerfile", "dockerfile"];

pub fn resolve_drop(path: &Path) -> EngineResult<DropTarget> {
    let read = |file: &Path| -> EngineResult<String> {
        read_dockerfile(file)?.ok_or_else(|| EngineError::InvalidInput("That file is too large to be a Dockerfile.".into()))
    };
    if path.is_dir() {
        let file = DOCKERFILE_NAMES.iter().map(|n| path.join(n)).find(|p| p.is_file()).ok_or_else(|| {
            EngineError::InvalidInput(format!("There's no Dockerfile in {}. Drop the Dockerfile itself, or a folder that has one.", path.display()))
        })?;
        return Ok(DropTarget {
            context: path.to_string_lossy().into_owned(),
            dockerfile: None,
            info: parse_dockerfile(&read(&file)?),
            file: file.to_string_lossy().into_owned(),
        });
    }
    if !path.is_file() {
        return Err(EngineError::InvalidInput("Quayside can't read what was dropped.".into()));
    }
    let info = parse_dockerfile(&read(path)?);
    if info.from_count == 0 {
        return Err(EngineError::InvalidInput(format!(
            "{} doesn't look like a Dockerfile: it has no FROM line.",
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        )));
    }
    let context = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(DropTarget { context, dockerfile: Some(path.to_string_lossy().into_owned()), file: path.to_string_lossy().into_owned(), info })
}

/// Clears finished builds, leaving running ones alone. Returns how many were removed.
pub fn clear(data_dir: &Path, engine: Option<EngineKind>, is_live: impl Fn(&str) -> bool) -> usize {
    let mut removed = 0;
    for r in read_all(data_dir) {
        if engine.is_none_or(|e| r.engine == e) && !is_live(&r.id) {
            remove_files(data_dir, &r.id);
            removed += 1;
        }
    }
    for id in orphan_logs(data_dir).iter().filter(|id| !is_live(id)) {
        remove_files(data_dir, id);
    }
    removed
}

/// Keeps the newest `MAX_BUILDS` records, and drops logs whose record is gone.
fn prune(data_dir: &Path) {
    for old in read_all(data_dir).into_iter().skip(MAX_BUILDS) {
        remove_files(data_dir, &old.id);
    }
    let live: Vec<String> = LIVE.lock_safe().keys().cloned().collect();
    for id in orphan_logs(data_dir).iter().filter(|id| !live.contains(id)) {
        remove_files(data_dir, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_build_history_written_by_0_1_0() {
        let record: BuildRecord = serde_json::from_str(include_str!("../tests/fixtures/v0.1.0/build.json")).unwrap();
        assert_eq!(record.status, BuildStatus::Failed);
        assert_eq!(record.progress.steps.len(), 3);
        assert!(record.bake.is_none() && record.buildkit_ref.is_none() && record.spec.cache_from.is_empty());
    }

    #[test]
    fn reads_bake_targets_and_cache_options_written_by_0_12_0() {
        let bake: BuildRecord = serde_json::from_str(include_str!("../tests/fixtures/v0.12.0/build-bake.json")).unwrap();
        let origin = bake.bake.as_ref().unwrap();
        assert_eq!(
            (origin.target.as_str(), origin.asked.as_slice(), origin.builder.as_deref()),
            ("web", ["default".to_string()].as_slice(), Some("multiarch"))
        );
        assert_eq!(origin.platforms, ["linux/amd64", "linux/arm64"]);
        assert_eq!(bake.status, BuildStatus::Cancelled);
        assert_eq!(bake.progress.steps[2].status, StepStatus::Cancelled);
        assert_eq!(bake.buildkit_ref.as_deref(), Some("multiarch/multiarch0/dz6arto36xff9835mn9qt9icl"));

        let cached: BuildRecord = serde_json::from_str(include_str!("../tests/fixtures/v0.12.0/build-cache.json")).unwrap();
        use crate::engine::build::CacheKind;
        assert_eq!(cached.spec.builder.as_deref(), Some("multiarch"));
        assert_eq!(cached.spec.cache_from.iter().map(|c| c.kind).collect::<Vec<_>>(), [CacheKind::Local, CacheKind::Registry]);
        assert!(cached.spec.cache_to.as_ref().is_some_and(|c| c.kind == CacheKind::Local && c.all_stages));
        // Written back, a record keeps what it read.
        let again: BuildRecord = serde_json::from_value(serde_json::to_value(&cached).unwrap()).unwrap();
        assert_eq!(again.spec.cache_from, cached.spec.cache_from);
    }

    #[test]
    fn a_bake_target_shows_its_inline_dockerfile() {
        let data = temp("inline");
        let origin = BakeOrigin {
            folder: "C:\\src\\shop".into(),
            files: vec!["C:\\src\\shop\\docker-bake.hcl".into()],
            target: "base".into(),
            run: "run-1".into(),
            dockerfile_inline: Some("FROM alpine:3.21\nRUN echo base > /base".into()),
            ..Default::default()
        };
        let log = BuildLog::start_from(&data, "base-1", EngineKind::Docker, &BuildSpec { context: "C:\\src\\shop".into(), ..Default::default() }, Some(origin))
            .unwrap();
        let file = dockerfile(&log.record).unwrap();
        assert!(file.inline && file.path.ends_with("docker-bake.hcl"));
        assert_eq!(file.text, "FROM alpine:3.21\nRUN echo base > /base");
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_stopped_build_leaves_no_step_running() {
        let data = temp("stopped");
        let log = BuildLog::start(&data, "stop-1", EngineKind::Docker, &BuildSpec::default()).unwrap();
        let mut progress = BuildProgress::default();
        progress.apply("#6 [1/1] RUN sleep 60");
        log.finish(&progress, &Err(EngineError::Cancelled), None);
        let record = get(&data, "stop-1", |_| false).unwrap();
        assert_eq!((record.status, record.progress.steps[0].status), (BuildStatus::Cancelled, StepStatus::Cancelled));
        let _ = fs::remove_dir_all(&data);
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quayside-builds-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn records_logs_and_outcomes() {
        let data = temp("outcomes");
        let spec = BuildSpec { context: "C:\\app".into(), tags: vec!["app:dev".into()], ..Default::default() };
        let mut log = BuildLog::start(&data, "a-1", EngineKind::Wslc, &spec).unwrap();
        log.line("\x1b[32m[1/1] RUN echo hi\x1b[0m\r\n");
        log.finish(&BuildProgress::default(), &Err(EngineError::Command { message: "boom".into(), detail: None }), None);

        let all = list(&data, Some(EngineKind::Wslc), |_| false);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].status, BuildStatus::Failed);
        assert_eq!(all[0].error.as_deref(), Some("boom"));
        assert_eq!(super::log(&data, "a-1", 0).unwrap().text, "[1/1] RUN echo hi\n");
        assert!(list(&data, Some(EngineKind::Podman), |_| false).is_empty());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn log_reads_continue_where_the_last_one_ended() {
        let data = temp("follow");
        fs::create_dir_all(dir(&data)).unwrap();
        let path = dir(&data).join("f-1.log");
        // "é" is two bytes; the file ends halfway through it, as a log can while it's being written.
        fs::write(&path, b"one\ntwo \xc3").unwrap();
        let first = super::log(&data, "f-1", 0).unwrap();
        assert_eq!(first.text, "one\ntwo ");
        fs::write(&path, "one\ntwo é\nthree\n").unwrap();
        let second = super::log(&data, "f-1", first.next).unwrap();
        assert_eq!(second.text, "é\nthree\n");
        assert_eq!(super::log(&data, "f-1", second.next).unwrap().text, "");
        // A log that got shorter was replaced, so reading starts over.
        fs::write(&path, "new\n").unwrap();
        assert_eq!(super::log(&data, "f-1", second.next).unwrap().text, "new\n");
        let _ = fs::remove_dir_all(&data);
    }

    /// Follows a build in the background, collecting what it sends.
    fn follower(data: &Path, id: &str, from: u64) -> (tokio::task::JoinHandle<EngineResult<()>>, tokio::sync::mpsc::UnboundedReceiver<LogChunk>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (data, id) = (data.to_path_buf(), id.to_string());
        let task = tokio::spawn(async move {
            follow(&data, &id, from, CancellationToken::new(), |chunk| {
                let _ = tx.send(chunk);
            })
            .await
        });
        (task, rx)
    }

    async fn rest(task: tokio::task::JoinHandle<EngineResult<()>>, mut rx: tokio::sync::mpsc::UnboundedReceiver<LogChunk>) -> Vec<LogChunk> {
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("the follower ends with the build").unwrap().unwrap();
        let mut chunks = Vec::new();
        while let Ok(chunk) = rx.try_recv() {
            chunks.push(chunk);
        }
        chunks
    }

    #[tokio::test]
    async fn following_streams_each_line_as_the_build_writes_it() {
        let data = temp("stream");
        let mut build = BuildLog::start(&data, "stream-1", EngineKind::Docker, &BuildSpec::default()).unwrap();
        build.line("one\r\n");
        let (task, mut rx) = follower(&data, "stream-1", 0);
        let first = rx.recv().await.unwrap();
        assert_eq!((first.text.as_str(), first.next), ("one\n", 4), "what's there already");

        build.line("\x1b[31mtwo é\x1b[0m");
        let second = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("sent while the build runs").unwrap();
        assert_eq!(second.text, "two é\n");
        assert_eq!(second.next, build.record.log_bytes);

        build.line("three");
        build.finish(&BuildProgress::default(), &Ok(()), None);
        let text: String = rest(task, rx).await.into_iter().map(|c| c.text).collect();
        assert_eq!(text, "three\n", "and the rest when it ends");
        let _ = fs::remove_dir_all(&data);
    }

    #[tokio::test]
    async fn a_follower_that_falls_behind_rereads_the_file() {
        let data = temp("lagged");
        let mut build = BuildLog::start(&data, "lagged-1", EngineKind::Docker, &BuildSpec::default()).unwrap();
        let (task, mut rx) = follower(&data, "lagged-1", 0);
        assert_eq!(rx.recv().await.unwrap().text, "", "caught up with an empty log");
        // Nothing yields here, so the follower can't keep up.
        let lines: Vec<String> = (0..LIVE_LINES * 3).map(|i| format!("step {i}")).collect();
        for line in &lines {
            build.line(line);
        }
        tokio::task::yield_now().await;
        build.line("last");
        build.finish(&BuildProgress::default(), &Ok(()), None);
        let chunks = rest(task, rx).await;
        let text: String = chunks.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(text, format!("{}\nlast\n", lines.join("\n")), "every line once, in order");
        assert!(chunks.windows(2).all(|w| w[0].next <= w[1].next));
        let _ = fs::remove_dir_all(&data);
    }

    #[tokio::test]
    async fn following_a_finished_build_sends_its_log_and_returns() {
        let data = temp("finished");
        let mut build = BuildLog::start(&data, "done-1", EngineKind::Docker, &BuildSpec::default()).unwrap();
        build.line("one");
        build.line("two");
        build.finish(&BuildProgress::default(), &Ok(()), None);
        let (task, rx) = follower(&data, "done-1", 4);
        let chunks = rest(task, rx).await;
        assert_eq!(chunks.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["two\n"], "from where the viewer left off");

        let (task, rx) = follower(&data, "never-ran", 0);
        assert_eq!(rest(task, rx).await.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), [""]);
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn orphaned_runs_become_interrupted_and_clear_skips_live_ones() {
        let data = temp("orphans");
        BuildLog::start(&data, "live", EngineKind::Docker, &BuildSpec::default()).unwrap();
        BuildLog::start(&data, "gone", EngineKind::Docker, &BuildSpec::default()).unwrap();
        let all = list(&data, None, |id| id == "live");
        let status = |id: &str| all.iter().find(|r| r.id == id).unwrap().status;
        assert_eq!(status("live"), BuildStatus::Running);
        assert_eq!(status("gone"), BuildStatus::Interrupted);
        assert_eq!(clear(&data, None, |id| id == "live"), 1);
        assert_eq!(list(&data, None, |id| id == "live").len(), 1);
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn clearing_trusts_file_names_and_sweeps_stray_logs() {
        let data = temp("names");
        let folder = dir(&data);
        let _ = fs::create_dir_all(&folder);
        let decoy = data.join("settings.json");
        fs::write(&decoy, "{}").unwrap();
        BuildLog::start(&data, "real", EngineKind::Docker, &BuildSpec::default()).unwrap();
        let text = fs::read_to_string(folder.join("real.json")).unwrap().replace("\"real\"", "\"../settings\"");
        fs::write(folder.join("real.json"), text).unwrap();
        assert_eq!(list(&data, None, |_| false).iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["real"]);
        let stray = folder.join("stray.log");
        fs::write(&stray, "old").unwrap();
        fs::File::options().write(true).open(&stray).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
        fs::write(folder.join("fresh.log"), "starting").unwrap();
        assert_eq!(clear(&data, None, |_| false), 1);
        assert!(decoy.exists() && !folder.join("real.json").exists() && !folder.join("real.log").exists());
        assert!(!stray.exists() && folder.join("fresh.log").exists(), "an old stray log goes; one just written may be a build starting");
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn reads_the_dockerfile_a_build_used() {
        let data = temp("dockerfile");
        let context = data.join("ctx");
        fs::create_dir_all(&context).unwrap();
        fs::write(context.join("Dockerfile"), "FROM alpine\n").unwrap();
        let record = BuildLog::start(&data, "df", EngineKind::Wslc, &BuildSpec { context: context.to_string_lossy().into(), ..Default::default() }).unwrap().record.clone();
        assert_eq!(dockerfile(&record).unwrap().text, "FROM alpine\n");
        let custom = BuildRecord { spec: BuildSpec { dockerfile: Some("missing.Dockerfile".into()), ..record.spec.clone() }, ..record };
        assert!(dockerfile(&custom).is_err());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn parses_stages_and_args() {
        let info = parse_dockerfile(
            "# syntax=docker/dockerfile:1\nARG BASE=alpine:3.20\nFROM --platform=$BUILDPLATFORM golang:1.23 AS build\nARG VERSION \\\n  COMMIT=\"abc\"\nRUN go build\nFROM ${BASE} as runtime\nCOPY --from=build /app /app\n",
        );
        assert_eq!(info.stages, ["build", "runtime"]);
        assert_eq!(
            info.args,
            [
                BuildArgHint { key: "BASE".into(), value: Some("alpine:3.20".into()) },
                BuildArgHint { key: "VERSION".into(), value: None },
                BuildArgHint { key: "COMMIT".into(), value: Some("abc".into()) },
            ]
        );
        assert_eq!(info.from_count, 2);
    }

    #[test]
    fn resolves_dropped_files_and_folders() {
        let data = temp("drop");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("Dockerfile"), "FROM alpine AS base\n").unwrap();
        fs::write(data.join("notes.txt"), "hello").unwrap();
        let folder = resolve_drop(&data).unwrap();
        assert_eq!(folder.dockerfile, None);
        assert_eq!(folder.info.stages, ["base"]);
        let file = resolve_drop(&data.join("Dockerfile")).unwrap();
        assert_eq!(file.context, data.to_string_lossy());
        assert!(resolve_drop(&data.join("notes.txt")).is_err());
        let empty = data.join("empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(resolve_drop(&empty).is_err());
        let huge = data.join("Huge.Dockerfile");
        fs::write(&huge, vec![b'#'; MAX_DOCKERFILE_BYTES as usize + 1]).unwrap();
        assert!(matches!(resolve_drop(&huge), Err(EngineError::InvalidInput(m)) if m.contains("too large")));
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn rejects_path_like_ids() {
        assert!(checked("../settings").is_err());
        assert!(checked("").is_err());
        assert!(checked("0f8e-11aa").is_ok());
    }

    #[test]
    fn successful_builds_remember_their_image() {
        let data = temp("image");
        let log = BuildLog::start(&data, "ok-1", EngineKind::Wslc, &BuildSpec { tags: vec!["app:dev".into()], ..Default::default() }).unwrap();
        log.finish(&BuildProgress::default(), &Ok(()), Some("sha256:abc".into()));
        assert_eq!(get(&data, "ok-1", |_| false).unwrap().image_id.as_deref(), Some("sha256:abc"));
        let _ = fs::remove_dir_all(&data);
        assert!(names(Some("app"), Some("latest"), "app") && names(Some("app"), Some("dev"), "app:dev") && !names(Some("app"), Some("dev"), "app"));
        assert!(names(Some("ghcr.io/o/app"), None, "ghcr.io/o/app:latest"));
    }
}
