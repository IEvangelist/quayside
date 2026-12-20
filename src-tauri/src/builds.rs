//! Build history. Every build Quayside runs is recorded with its settings, steps, outcome and full
//! log, so it can be reviewed later and run again. Records live in `<data>/builds/<id>.json`, with
//! the log beside them in `<id>.log`; only the newest `MAX_BUILDS` are kept.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        build::{BuildProgress, BuildSpec, StepStatus, now_ms},
        error::{EngineError, EngineResult},
        model::EngineKind,
        parse::strip_ansi,
    },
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
}

fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("builds")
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
}

impl BuildLog {
    pub fn start(data_dir: &Path, id: &str, engine: EngineKind, spec: &BuildSpec) -> EngineResult<Self> {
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
        };
        save(data_dir, &record).map_err(|e| EngineError::Io(format!("Couldn't record this build: {e}")))?;
        prune(data_dir);
        Ok(Self { data_dir: data_dir.to_path_buf(), record, log, last_save: Instant::now() })
    }

    pub fn line(&mut self, raw: &str) {
        let Some(file) = self.log.as_mut() else { return };
        let text = strip_ansi(raw);
        let text = text.trim_end_matches(['\r', '\n']);
        if self.record.log_bytes + text.len() as u64 > MAX_LOG_BYTES {
            let _ = writeln!(file, "… Quayside stopped recording this log at {} MB.", MAX_LOG_BYTES >> 20);
            self.log = None;
            return;
        }
        if writeln!(file, "{text}").is_ok() {
            self.record.log_bytes += text.len() as u64 + 1;
        }
    }

    pub fn progress(&mut self, progress: &BuildProgress) {
        self.record.progress = progress.clone();
        if self.last_save.elapsed() >= SAVE_EVERY {
            self.last_save = Instant::now();
            save_logged(&self.data_dir, &self.record);
        }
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
        if let Err(e) = result && !matches!(e, EngineError::Cancelled) {
            self.record.error = progress.error.clone().or_else(|| Some(e.to_string()));
        }
        if let Some(file) = self.log.as_mut() {
            let _ = file.flush();
        }
        save_logged(&self.data_dir, &self.record);
    }
}

/// Runs a build and records it in the history under `id`, reporting step-by-step progress as it
/// changes. Builds started from the Build dialog and by watch rebuilds both come through here, so
/// both show on the Builds page with their log. Failures report the build's own error.
pub async fn run(backend: &Backend, data_dir: &Path, id: &str, spec: &BuildSpec, token: CancellationToken, mut on_progress: impl FnMut(&BuildProgress)) -> EngineResult<()> {
    let args = backend.args_build(spec)?;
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
    images.into_iter().find(|i| names(i.repository.as_deref(), i.tag.as_deref(), tag)).map(|i| i.id)
}

fn read_all(data_dir: &Path) -> Vec<BuildRecord> {
    let Ok(entries) = fs::read_dir(dir(data_dir)) else { return Vec::new() };
    let mut records: Vec<BuildRecord> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| persist::load_json(&p))
        .collect();
    records.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
    records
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
}

const MAX_DOCKERFILE_BYTES: u64 = 1 << 20;

/// Reads a Dockerfile through one handle, so it can't grow between a size check and the read.
/// `None` means it's larger than `MAX_DOCKERFILE_BYTES`.
fn read_dockerfile(path: &Path) -> EngineResult<Option<String>> {
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|f| f.take(MAX_DOCKERFILE_BYTES + 1).read_to_end(&mut bytes)).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok((bytes.len() as u64 <= MAX_DOCKERFILE_BYTES).then(|| String::from_utf8_lossy(&bytes).into_owned()))
}

/// The Dockerfile a build used, read from the host. Only files named by a recorded build are
/// readable, so this can't be used to read anything else on disk.
pub fn dockerfile(record: &BuildRecord) -> EngineResult<Dockerfile> {
    let context = PathBuf::from(&record.spec.context);
    let candidates: Vec<PathBuf> = match record.spec.dockerfile.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(file) => {
            let file = PathBuf::from(file);
            vec![if file.is_absolute() { file } else { context.join(file) }]
        }
        None => ["Dockerfile", "Containerfile", "dockerfile"].iter().map(|n| context.join(n)).collect(),
    };
    let path = candidates.into_iter().find(|p| p.is_file()).ok_or_else(|| EngineError::InvalidInput("The Dockerfile is no longer where this build found it.".into()))?;
    let text = read_dockerfile(&path)?.ok_or_else(|| EngineError::InvalidInput("This Dockerfile is too large to show here.".into()))?;
    Ok(Dockerfile { path: path.to_string_lossy().into_owned(), text })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct BuildArgHint {
    pub key: String,
    pub value: Option<String>,
}

/// What a Dockerfile declares that a build can choose: named stages to target and build arguments.
#[derive(Debug, Serialize, Default, PartialEq)]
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
    pub info: DockerfileInfo,
}

const DOCKERFILE_NAMES: [&str; 3] = ["Dockerfile", "Containerfile", "dockerfile"];

pub fn resolve_drop(path: &Path) -> EngineResult<DropTarget> {
    let read = |file: &Path| -> EngineResult<String> {
        read_dockerfile(file)?.ok_or_else(|| EngineError::InvalidInput("That file is too large to be a Dockerfile.".into()))
    };
    if path.is_dir() {
        let file = DOCKERFILE_NAMES
            .iter()
            .map(|n| path.join(n))
            .find(|p| p.is_file())
            .ok_or_else(|| EngineError::InvalidInput(format!("There's no Dockerfile in {}. Drop the Dockerfile itself, or a folder that has one.", path.display())))?;
        return Ok(DropTarget { context: path.to_string_lossy().into_owned(), dockerfile: None, info: parse_dockerfile(&read(&file)?) });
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
    Ok(DropTarget { context, dockerfile: Some(path.to_string_lossy().into_owned()), info })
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
    removed
}

/// Keeps the newest `MAX_BUILDS` records.
fn prune(data_dir: &Path) {
    for old in read_all(data_dir).into_iter().skip(MAX_BUILDS) {
        remove_files(data_dir, &old.id);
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
