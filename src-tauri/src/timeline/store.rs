//! Timeline files: a JSON lines file per app and container, appended a line at a time, trimmed to
//! [`KEEP_BYTES`] once it passes [`CAP_BYTES`], and swept of entries older than [`RETENTION_MS`].
//! Only the writer thread changes them; readers take whole lines and skip any they can't parse.

use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{Actor, CAP_BYTES, Entry, KEEP_BYTES, Kind, RETENTION_MS, Subject};
use crate::{engine::model::EngineKind, persist};

/// Lines read past a page's limit, so an entry written after the ones around it (an action is
/// written when it ends, after the events it set off) still lands on the right page.
const SLACK: usize = 64;
/// Recording periods kept in `state.json`.
const MAX_PERIODS: usize = 50;

/// The folder an engine's timelines go in. A remote engine in use gets one of its own, so another
/// computer's Docker Engine doesn't share this computer's timelines.
pub fn engine_dir(engine: EngineKind) -> String {
    folder(engine, super::writer::remote_in_use().as_ref())
}

/// `engine_dir`, given the remote engine in use: its kind and id.
pub(super) fn folder(engine: EngineKind, remote: Option<&(EngineKind, String)>) -> String {
    match remote {
        Some((kind, id)) if *kind == engine => format!("remote-{}", stem(id)),
        _ => local_dir(engine).to_string(),
    }
}

fn local_dir(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
        EngineKind::WindowsContainers => "windows",
    }
}

/// A file name for an app or container: the name itself when it's plain lowercase, otherwise a hash
/// of it, so no name can leave the folder, collide with another by case, or hit a device name on
/// Windows.
pub fn stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let device = matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || ((lower.starts_with("com") || lower.starts_with("lpt")) && lower.len() == 4 && lower.as_bytes()[3].is_ascii_digit());
    let plain = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !device
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    if plain { name.to_string() } else { format!("~{:016x}", xxhash_rust::xxh3::xxh3_64(name.as_bytes())) }
}

/// Which entries to read: older than `before`, no older than `after`, newest first.
#[derive(Clone, Copy, Debug)]
pub struct Query {
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub limit: usize,
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// Newest first.
    pub entries: Vec<Entry>,
    /// Older entries are left to read.
    pub more: bool,
    /// The file's size.
    pub bytes: u64,
}

/// When recording was on: each time the flag went on, until it went off.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub periods: Vec<Period>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    pub from: i64,
    #[serde(default)]
    pub to: Option<i64>,
}

#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub bytes: u64,
    /// Timelines with anything in them.
    pub files: usize,
}

/// Just an entry's time, for filtering without reading the rest.
#[derive(Deserialize)]
struct At {
    #[serde(default)]
    at: i64,
}

fn at_of(line: &[u8]) -> Option<i64> {
    serde_json::from_slice::<At>(line).ok().map(|a| a.at).filter(|at| *at > 0)
}

fn blank(line: &[u8]) -> bool {
    line.iter().all(u8::is_ascii_whitespace)
}

/// Appends one line, then trims the file when it has passed the cap.
pub fn append(path: &Path, line: &[u8], now: i64) -> io::Result<()> {
    let open = || OpenOptions::new().create(true).append(true).open(path);
    let mut file = match open() {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            open()?
        }
        Err(e) => return Err(e),
    };
    // One write per line, so a reader sees a whole line or none of it.
    let mut buf = Vec::with_capacity(line.len() + 1);
    buf.extend_from_slice(line);
    buf.push(b'\n');
    file.write_all(&buf)?;
    let len = file.metadata()?.len();
    drop(file);
    if len > CAP_BYTES {
        compact(path, now, KEEP_BYTES)?;
    }
    Ok(())
}

/// Ends a file cut short (Quayside stopped mid-write) with a newline, so the next line starts clean.
pub fn mend(path: &Path) -> io::Result<()> {
    let mut file = match OpenOptions::new().read(true).append(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    if len == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(len - 1))?;
    let mut last = [0u8];
    file.read_exact(&mut last)?;
    if last[0] != b'\n' {
        file.write_all(b"\n")?;
    }
    Ok(())
}

/// Entries from a file, newest first, within the last [`RETENTION_MS`].
pub fn read(path: &Path, query: &Query, now: i64) -> io::Result<Page> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Page::default()),
        Err(e) => return Err(e),
    };
    let oldest = (now - RETENTION_MS).max(query.after.unwrap_or(i64::MIN));
    let before = query.before.unwrap_or(i64::MAX);
    let mut entries = Vec::new();
    for line in bytes.rsplit(|b| *b == b'\n').filter(|l| !blank(l)) {
        let Some(at) = at_of(line) else { continue };
        if at >= before || at < oldest {
            continue;
        }
        let Ok(entry) = serde_json::from_slice::<Entry>(line) else { continue };
        entries.push(entry);
        if entries.len() > query.limit + SLACK {
            break;
        }
    }
    // Stable, so entries at the same moment keep the order they were written in, newest first.
    entries.sort_by_key(|e| std::cmp::Reverse(e.at));
    let more = entries.len() > query.limit;
    entries.truncate(query.limit);
    Ok(Page { entries, more, bytes: bytes.len() as u64 })
}

/// Keeps the newest entries of the last [`RETENTION_MS`] that fit in `keep` bytes, and removes the
/// file when none are left.
pub fn compact(path: &Path, now: i64, keep: u64) -> io::Result<()> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let oldest = now - RETENTION_MS;
    let mut kept: Vec<&[u8]> = Vec::new();
    let mut size = 0u64;
    for line in bytes.rsplit(|b| *b == b'\n').filter(|l| !blank(l)) {
        if at_of(line).is_none_or(|at| at < oldest) {
            continue;
        }
        let len = line.len() as u64 + 1;
        if size + len > keep {
            break;
        }
        size += len;
        kept.push(line);
    }
    if kept.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut out = Vec::with_capacity(size as usize);
    for line in kept.iter().rev() {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    persist::write_atomic(path, &out)
}

/// The time of a file's first entry, read without reading the rest.
fn first_at(path: &Path) -> Option<i64> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(256 << 10));
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        if let Some(at) = at_of(&line) {
            return Some(at);
        }
    }
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Every timeline file and compose snapshot under the root.
fn files(root: &Path) -> Vec<(PathBuf, fs::Metadata)> {
    let mut out = Vec::new();
    for engine in fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
        for kind in ["apps", "containers"] {
            for file in fs::read_dir(engine.path().join(kind)).into_iter().flatten().flatten() {
                if let Ok(meta) = file.metadata()
                    && meta.is_file()
                {
                    out.push((file.path(), meta));
                }
            }
        }
    }
    out
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Store {
        Store { root }
    }

    pub fn path(&self, engine: EngineKind, subject: &Subject) -> PathBuf {
        self.path_in(&engine_dir(engine), subject)
    }

    /// `path` in a folder from `engine_dir`.
    pub fn path_in(&self, folder: &str, subject: &Subject) -> PathBuf {
        let (dir, name) = match subject {
            Subject::App(n) => ("apps", n),
            Subject::Container(n) => ("containers", n),
        };
        self.root.join(folder).join(dir).join(format!("{}.jsonl", stem(name)))
    }

    /// Where an app's last-seen and last-applied compose files are kept, for the next diff.
    pub fn compose_path(&self, engine: EngineKind, app: &str) -> PathBuf {
        self.root.join(engine_dir(engine)).join("apps").join(format!("{}.compose.json", stem(app)))
    }

    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    pub fn state(&self) -> State {
        persist::load_json(&self.state_path()).unwrap_or_default()
    }

    /// Opens a recording period when recording starts, and closes it when it stops.
    pub fn mark(&self, on: bool, now: i64) {
        let mut state = self.state();
        let open = state.periods.last().is_some_and(|p| p.to.is_none());
        match (on, open) {
            (true, false) => state.periods.push(Period { from: now, to: None }),
            (false, true) => {
                if let Some(last) = state.periods.last_mut() {
                    last.to = Some(now);
                }
            }
            _ => return,
        }
        let extra = state.periods.len().saturating_sub(MAX_PERIODS);
        state.periods.drain(..extra);
        if let Err(e) = persist::write_json(&self.state_path(), &state) {
            crate::telemetry::warn("timeline", self.root.display(), &format!("Couldn't save when the change timeline recorded: {e}"));
        }
    }

    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        for (path, meta) in files(&self.root) {
            usage.bytes += meta.len();
            if path.extension().is_some_and(|e| e == "jsonl") && meta.len() > 0 {
                usage.files += 1;
            }
        }
        usage
    }

    /// Deletes everything recorded. Returns the bytes freed.
    pub fn clear_all(&self) -> io::Result<u64> {
        let freed = self.usage().bytes;
        match fs::remove_dir_all(&self.root) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(freed),
        }
    }

    /// Deletes one timeline, and an app's compose snapshots with it.
    pub fn clear(&self, engine: EngineKind, subject: &Subject) -> io::Result<u64> {
        let mut paths = vec![self.path(engine, subject)];
        if let Subject::App(name) = subject {
            paths.push(self.compose_path(engine, name));
        }
        let mut freed = 0;
        for path in paths {
            let len = fs::metadata(&path).map(|m| m.len()).unwrap_or_default();
            match fs::remove_file(&path) {
                Ok(()) => freed += len,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(freed)
    }

    /// Drops entries older than [`RETENTION_MS`]: whole files nothing has touched since, and the
    /// old start of the rest.
    pub fn sweep(&self, now: i64) {
        let oldest = now - RETENTION_MS;
        for (path, meta) in files(&self.root) {
            let result = if modified_ms(&meta) < oldest {
                fs::remove_file(&path)
            } else if path.extension().is_some_and(|e| e == "jsonl") && first_at(&path).is_some_and(|at| at < oldest) {
                compact(&path, now, KEEP_BYTES)
            } else {
                Ok(())
            };
            if let Err(e) = result {
                crate::telemetry::warn("timeline", path.display(), &format!("Couldn't drop old timeline entries: {e}"));
            }
        }
    }
}

/// A time as the assistant and agents read it.
pub fn utc(at: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(at) * 1_000_000)
        .ok()
        .and_then(|t| t.format(time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC")).ok())
        .unwrap_or_default()
}

/// A time of day to the millisecond, in UTC, as engines stamp log lines.
pub fn clock(at: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(at) * 1_000_000)
        .ok()
        .and_then(|t| t.format(time::macros::format_description!("[hour]:[minute]:[second].[subsecond digits:3]")).ok())
        .unwrap_or_default()
}

/// One entry in a line: when, what, who, and the detail that matters.
pub fn describe(entry: &Entry) -> String {
    let mut line = utc(entry.at);
    let what = match (&entry.service, &entry.container) {
        (Some(service), _) => format!("{service}: {}", entry.title),
        (None, Some(container)) if entry.kind != Kind::Compose => format!("{container}: {}", entry.title),
        _ => entry.title.clone(),
    };
    line.push_str(" · ");
    line.push_str(&what);
    let by = if entry.kind.is_event() && entry.by == Actor::Engine { String::new() } else { entry.by.by() };
    if !by.is_empty() {
        line.push_str(&format!(", {by}"));
    }
    let d = &entry.detail;
    for image in &d.images {
        line.push_str(&format!(" · {} {} -> {}", image.reference, short(&image.from), short(&image.to)));
    }
    for s in &d.scaled {
        line.push_str(&format!(" · {} {} -> {}", s.service, s.from, s.to));
    }
    if !d.diff.is_empty() {
        let added = d.diff.iter().filter(|l| l.kind == crate::ai::fix::DiffKind::Add).count();
        let removed = d.diff.iter().filter(|l| l.kind == crate::ai::fix::DiffKind::Remove).count();
        line.push_str(&format!(" · {} +{added} -{removed}", d.file.as_deref().map(file_name).unwrap_or("file")));
    }
    if !d.settings.is_empty() {
        line.push_str(&format!(" · changed {}", d.settings.iter().map(|s| s.setting.to_lowercase()).collect::<Vec<_>>().join(", ")));
    }
    if let Some(error) = &d.error {
        line.push_str(&format!(" · {}", error.lines().next().unwrap_or_default()));
    }
    line
}

/// A short image ID: `sha256:3f2a9c0b1d4e…` reads as `3f2a9c0b1d4e`.
pub fn short(id: &str) -> &str {
    let id = id.trim_start_matches("sha256:");
    id.get(..12).unwrap_or(id)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What an agent reads: the entries of the last `hours`, newest first, a line each, and whether
/// older ones were left out.
pub fn for_agent(engine: EngineKind, subject: &Subject, hours: u32, limit: usize) -> io::Result<(Vec<String>, bool)> {
    let Some(root) = super::writer::root() else { return Ok((Vec::new(), false)) };
    let now = super::now_ms();
    let page = read(&Store::new(root).path(engine, subject), &Query { before: None, after: Some(now - i64::from(hours) * 3_600_000), limit }, now)?;
    Ok((page.entries.iter().map(describe).collect(), page.more))
}

/// Lines about an app or container for the assistant: the newest, or those around a moment.
/// Empty while the change timeline is off.
pub fn evidence(engine: EngineKind, subject: &Subject, around: Option<i64>, max: usize) -> Vec<String> {
    if !super::recording() {
        return Vec::new();
    }
    let Some(root) = super::writer::root() else { return Vec::new() };
    let path = Store::new(root).path(engine, subject);
    // A moment's own minute and the half hour before it, when changes that broke it are most likely.
    let query = match around {
        Some(at) => Query { before: Some(at + 15 * 60_000), after: Some(at - 30 * 60_000), limit: max },
        None => Query { before: None, after: Some(super::now_ms() - 24 * 60 * 60_000), limit: max },
    };
    read(&path, &query, super::now_ms()).map(|page| page.entries.iter().map(describe).collect()).unwrap_or_default()
}
