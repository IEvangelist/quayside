//! Compose files in the timeline. A change on disk is noticed the next time Quayside reads the file
//! (its hash differs from the last one seen) and recorded with a diff, at the file's modified time;
//! an apply records the diff since the last apply. Both compare against copies Quayside keeps beside
//! the app's timeline with environment values and other secrets masked, so no secret is written there.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{
    Actor, Detail, Entry, Hashes, Kind, Subject, now_ms, recording,
    store::{Store, file_name},
    writer,
};
use crate::{
    ai::{
        fix::{self, DiffKind, DiffLine},
        redact,
    },
    engine::model::EngineKind,
    persist,
};

/// The largest compose file kept for diffing; past it, changes are recorded by hash alone.
const MAX_TEXT: usize = 256 << 10;
/// The most diff lines an entry keeps.
const MAX_DIFF: usize = 120;
/// Unchanged lines shown around each change.
const CONTEXT: usize = 2;

/// The compose file as Quayside last read it, and as it last applied it.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Snapshots {
    pub seen: Option<Snapshot>,
    pub applied: Option<Snapshot>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Of the file as written, secrets and all, so a change to a masked value still counts.
    pub hash: String,
    pub at: i64,
    #[serde(default)]
    pub file: String,
    /// The file with secrets masked; left out past [`MAX_TEXT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A capped diff of two masked versions of a file.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Diffed {
    pub lines: Vec<DiffLine>,
    /// Lines left out past the cap.
    pub cut: usize,
    /// The file changed but the masked versions read the same: only secrets changed.
    pub masked: bool,
}

/// A compose file with environment values and other secrets masked.
pub fn masked_compose(source: &str) -> String {
    redact::redact_compose_with_home(source, None).text
}

fn snapshot(file: &str, source: &str, at: i64) -> Snapshot {
    Snapshot { hash: fix::fingerprint(source), at, file: file.to_string(), text: (source.len() <= MAX_TEXT).then(|| masked_compose(source)) }
}

/// The diff between two masked versions, capped. `changed` says the files as written differ.
pub fn diffed(before: Option<&str>, after: Option<&str>, changed: bool) -> Diffed {
    let (Some(before), Some(after)) = (before, after) else { return Diffed::default() };
    let mut lines = fix::diff(before, after, CONTEXT);
    if !lines.iter().any(|l| matches!(l.kind, DiffKind::Add | DiffKind::Remove)) {
        return Diffed { masked: changed, ..Diffed::default() };
    }
    let cut = lines.len().saturating_sub(MAX_DIFF);
    lines.truncate(MAX_DIFF);
    Diffed { lines, cut, masked: false }
}

fn load(store: &Store, engine: EngineKind, app: &str) -> Snapshots {
    persist::load_json(&store.compose_path(engine, app)).unwrap_or_default()
}

fn save(store: &Store, engine: EngineKind, app: &str, snapshots: &Snapshots) {
    let path = store.compose_path(engine, app);
    if let Err(e) = persist::write_json(&path, snapshots) {
        crate::telemetry::warn("timeline", path.display(), &format!("Couldn't keep the compose file for the change timeline: {e}"));
    }
}

/// When a file last changed, in milliseconds.
pub fn modified(path: &Path) -> Option<i64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(at.as_millis() as i64)
}

/// Notices a change to an app's compose file since Quayside last read it, and records it with a
/// diff. `modified` is the file's modified time, when Quayside read it from disk.
pub fn seen(engine: EngineKind, app: &str, file: &str, source: &str, modified: Option<i64>) {
    if !recording() {
        return;
    }
    let (app, file, source) = (app.to_string(), file.to_string(), source.to_string());
    writer::run(move |store| {
        if let Some(entry) = seen_in(store, engine, &app, &file, &source, modified, now_ms()) {
            writer::append(engine, vec![Subject::App(app)], entry);
        }
    });
}

pub(super) fn seen_in(store: &Store, engine: EngineKind, app: &str, file: &str, source: &str, modified: Option<i64>, now: i64) -> Option<Entry> {
    let mut snapshots = load(store, engine, app);
    let hash = fix::fingerprint(source);
    let entry = match &snapshots.seen {
        Some(last) if last.hash == hash => return None,
        // The first look: nothing to compare with yet.
        None => None,
        Some(last) => {
            let current = snapshot(file, source, now);
            let diff = diffed(last.text.as_deref(), current.text.as_deref(), true);
            Some(Entry {
                at: modified.filter(|m| *m > last.at && *m <= now).unwrap_or(now),
                kind: Kind::Compose,
                by: Actor::Outside,
                title: format!("{} changed", file_name(file)),
                app: Some(app.to_string()),
                detail: Detail {
                    file: Some(file.to_string()),
                    hash: Some(Hashes { from: Some(last.hash.clone()), to: hash }),
                    diff: diff.lines,
                    diff_cut: diff.cut,
                    masked: diff.masked,
                    ..Detail::default()
                },
                ..Entry::default()
            })
        }
    };
    snapshots.seen = Some(snapshot(file, source, now));
    save(store, engine, app, &snapshots);
    entry
}

/// As an apply finishes: the diff since the last apply, and the hashes. The file becomes the last
/// applied and the last seen.
pub(super) fn applied_in(store: &Store, engine: EngineKind, app: &str, file: &str, source: &str, now: i64) -> (Diffed, Option<Hashes>) {
    let mut snapshots = load(store, engine, app);
    let current = snapshot(file, source, now);
    let (diff, hashes) = match &snapshots.applied {
        Some(last) if last.hash == current.hash => (Diffed::default(), None),
        Some(last) => (diffed(last.text.as_deref(), current.text.as_deref(), true), Some(Hashes { from: Some(last.hash.clone()), to: current.hash.clone() })),
        None => (Diffed::default(), None),
    };
    snapshots.applied = Some(current.clone());
    snapshots.seen = Some(current);
    save(store, engine, app, &snapshots);
    (diff, hashes)
}

/// After Quayside wrote the file itself: what's on disk now is known, so the next read doesn't
/// record it again as a change from outside.
pub(super) fn edited_in(store: &Store, engine: EngineKind, app: &str, file: &str, source: &str, now: i64) {
    let mut snapshots = load(store, engine, app);
    snapshots.seen = Some(snapshot(file, source, now));
    save(store, engine, app, &snapshots);
}

/// Whether a file is a compose file, by its name.
pub fn is_compose(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    name.contains("compose") && (name.ends_with(".yaml") || name.ends_with(".yml"))
}
