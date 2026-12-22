//! What each rule last acted on, so a file event whose content didn't change does nothing. Windows,
//! antivirus and indexers often report one save twice, a second or so apart; without this, a single
//! write to package.json rebuilt twice.
//!
//! A fingerprint is a file's size and modification time, with a fast hash (xxh3) of its content.
//! Size and time alone decide when they're trustworthy; the hash decides when the time differs (a
//! touch, or a tool restoring it) or is ambiguous: a time this close to when it was read could hide
//! a second write within the same clock tick, as Git's "racy clean" check guards against. Only
//! files are fingerprinted: deletions and new folders always count.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// A modification time read this soon after it was set isn't trusted on its own.
const RACY: Duration = Duration::from_secs(2);
/// Files larger than this are compared by size and time only.
const MAX_HASHED: u64 = 64 << 20;
/// Paths remembered at most; past this the memory starts over, which only costs a redundant action.
const MAX_ENTRIES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
    hash: Option<u64>,
    /// When this was read.
    seen: SystemTime,
}

/// Whether a file differs from `prev`, and the fingerprint to keep. `hash` is called only when the
/// size and time can't decide. Pure, with the clock passed in.
pub fn decide(prev: Option<&Fingerprint>, len: u64, modified: Option<SystemTime>, now: SystemTime, hash: &mut dyn FnMut() -> Option<u64>) -> (bool, Fingerprint) {
    let Some(prev) = prev.filter(|p| p.len == len) else {
        return (true, Fingerprint { len, modified, hash: hash(), seen: now });
    };
    let racy = prev.modified.is_none_or(|m| prev.seen.duration_since(m).map_or(true, |d| d < RACY));
    if modified.is_some() && modified == prev.modified && !racy {
        return (false, *prev);
    }
    let current = hash();
    let same = current.is_some() && current == prev.hash;
    (!same, Fingerprint { len, modified, hash: current, seen: now })
}

/// A changed path, read at most once however many rules look at it.
pub struct Probe<'a> {
    path: &'a Path,
    stat: Option<Option<(u64, Option<SystemTime>)>>,
    hash: Option<Option<u64>>,
}

impl<'a> Probe<'a> {
    pub fn new(path: &'a Path) -> Self {
        Self { path, stat: None, hash: None }
    }

    /// Size and modification time, for files only.
    fn stat(&mut self) -> Option<(u64, Option<SystemTime>)> {
        *self.stat.get_or_insert_with(|| std::fs::metadata(self.path).ok().filter(|m| m.is_file()).map(|m| (m.len(), m.modified().ok())))
    }

    fn hash(&mut self) -> Option<u64> {
        let path = self.path;
        let len = self.stat().map_or(u64::MAX, |(len, _)| len);
        *self.hash.get_or_insert_with(|| (len <= MAX_HASHED).then(|| blocking(|| std::fs::read(path).ok().map(|b| xxhash_rust::xxh3::xxh3_64(&b)))).flatten())
    }
}

/// Runs file reading that can take a while (up to `MAX_HASHED` bytes) without stalling the other
/// tasks on a multi-threaded runtime's worker. Elsewhere it just runs.
fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// Fingerprints by rule and path.
#[derive(Debug, Default)]
pub struct Fingerprints {
    map: HashMap<(usize, PathBuf), Fingerprint>,
}

impl Fingerprints {
    /// Whether the path's content differs from what `rule` last took, remembering it if so. A path
    /// that isn't a file (gone, or a folder) always counts.
    pub fn changed(&mut self, rule: usize, probe: &mut Probe, now: SystemTime) -> bool {
        let Some((len, modified)) = probe.stat() else {
            self.forget(rule, probe.path);
            return true;
        };
        let key = (rule, probe.path.to_path_buf());
        let (changed, next) = decide(self.map.get(&key), len, modified, now, &mut || probe.hash());
        if self.map.len() >= MAX_ENTRIES && !self.map.contains_key(&key) {
            self.map.clear();
        }
        self.map.insert(key, next);
        changed
    }

    /// Forgets a path (and anything under it) for a rule, so its next event counts whatever it holds:
    /// after a deletion, or when the action that took it failed or was cancelled.
    pub fn forget(&mut self, rule: usize, path: &Path) {
        self.map.retain(|(r, p), _| !(*r == rule && p.starts_with(path)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::plan::{Change, Scheduler};
    use std::time::Instant;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
    }

    fn hash(h: u64) -> impl FnMut() -> Option<u64> {
        move || Some(h)
    }

    #[test]
    fn size_and_time_decide_unless_the_time_is_ambiguous() {
        let trusted = &mut || -> Option<u64> { panic!("size and time are enough here") };
        let (changed, first) = decide(None, 10, Some(at(0)), at(5), &mut hash(1));
        assert!(changed, "nothing taken yet");
        assert!(!decide(Some(&first), 10, Some(at(0)), at(9), trusted).0);
        assert!(decide(Some(&first), 11, Some(at(0)), at(9), &mut hash(1)).0, "a new size is a change");
        assert!(!decide(Some(&first), 10, Some(at(7)), at(9), &mut hash(1)).0, "touched, same content");
        assert!(decide(Some(&first), 10, Some(at(7)), at(9), &mut hash(2)).0, "same size, new content");

        // Read in the same moment it was written: a second write could share the time, so the content decides.
        let (_, racy) = decide(None, 10, Some(at(20)), at(20), &mut hash(1));
        assert!(decide(Some(&racy), 10, Some(at(20)), at(21), &mut hash(2)).0);
        let (changed, settled) = decide(Some(&racy), 10, Some(at(20)), at(23), &mut hash(1));
        assert!(!changed);
        assert!(!decide(Some(&settled), 10, Some(at(20)), at(30), trusted).0, "read well after the write, the time is trusted again");
    }

    #[test]
    fn a_save_reported_twice_runs_once() {
        let dir = std::env::temp_dir().join(format!("quayside-fingerprint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("package.json");
        let (t0, w0) = (Instant::now(), SystemTime::now());
        let mut prints = Fingerprints::default();
        let mut s = Scheduler::new(Duration::from_millis(400), Duration::from_secs(2));
        // Routes an event the way the session does: rebuild rule 1, only when the content changed.
        let event = |prints: &mut Fingerprints, s: &mut Scheduler, after_ms: u64| {
            if prints.changed(1, &mut Probe::new(&file), w0 + Duration::from_millis(after_ms)) {
                s.record("web", 1, file.clone(), Change::Path, true, t0 + Duration::from_millis(after_ms));
            }
        };

        std::fs::write(&file, r#"{"version":"1.0.1"}"#).unwrap();
        event(&mut prints, &mut s, 0);
        assert_eq!(s.take_due(t0 + Duration::from_millis(400)).len(), 1, "the save rebuilds");
        event(&mut prints, &mut s, 1000);
        assert_eq!(s.deadline(), None, "the second report of the same save is dropped");
        s.finish("web", crate::watch::plan::Outcome::Finished);

        std::fs::write(&file, r#"{"version":"1.0.2"}"#).unwrap();
        event(&mut prints, &mut s, 3000);
        assert_eq!(s.take_due(t0 + Duration::from_millis(3400)).len(), 1, "a real change still rebuilds");
        s.finish("web", crate::watch::plan::Outcome::Finished);

        std::fs::remove_file(&file).unwrap();
        event(&mut prints, &mut s, 5000);
        assert!(s.deadline().is_some(), "a deletion always counts");
        std::fs::write(&file, r#"{"version":"1.0.2"}"#).unwrap();
        assert!(prints.changed(1, &mut Probe::new(&file), w0 + Duration::from_millis(6000)), "and what comes back counts again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
