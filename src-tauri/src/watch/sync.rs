//! Copying changes into a container: which files a rule takes, where each lands, and the archive
//! that carries them. Everything a batch copies goes in one tar streamed to the engine's `cp -`, and
//! everything it deletes goes in one `rm`, so a save that touches a thousand files is still two
//! engine calls (on WSL Containers, about 30 ms for one file and 55 ms for a thousand).

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io,
    path::{Component, Path, PathBuf},
};

use super::{
    Engine,
    ignore::{Patterns, always_skipped},
    plan::Change,
};
use crate::engine::{
    ACTION_TIMEOUT,
    error::{EngineError, EngineResult},
    files::container_path,
};

/// The most one sync copies. Beyond this, a rebuild (or a bind mount) is the better tool.
pub const MAX_SYNC_BYTES: u64 = 256 << 20;
/// The most files one sync copies, for the same reason.
pub const MAX_SYNC_FILES: usize = 50_000;

/// `path` under `root` as a slash-separated relative path (empty for the root itself), or `None`
/// when it's outside. Windows paths compare without regard to case, as the file system does.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let mut rest = path.components();
    for part in root.components() {
        let other = rest.next()?;
        if !same(part, other) {
            return None;
        }
    }
    Some(rest.map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

fn same(a: Component, b: Component) -> bool {
    if cfg!(windows) { a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) } else { a == b }
}

/// Where a path under a rule's root lands in the container: the target itself for the root (a
/// watched file maps onto its target), otherwise the same relative path under the target.
pub fn target_path(root: &Path, target: &str, path: &Path) -> Option<String> {
    let rel = relative(root, path)?;
    let joined = if rel.is_empty() { target.to_string() } else { format!("{}/{rel}", target.trim_end_matches('/')) };
    container_path(&joined).ok()
}

/// Which files under a rule's root count: not Git's or scratch files, not left out by the rule's
/// `ignore` or the build context's `.dockerignore`, and matching `include` when it's set.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub root: PathBuf,
    pub ignore: Patterns,
    pub include: Option<Patterns>,
    /// The build context and its `.dockerignore`, which applies to every rule of a built service.
    pub context: Option<(PathBuf, Patterns)>,
}

impl Filter {
    pub fn skips(&self, path: &Path, is_dir: bool) -> bool {
        let Some(rel) = relative(&self.root, path) else { return true };
        if rel.is_empty() {
            return false;
        }
        if always_skipped(&rel) || self.ignore.excludes(&rel) {
            return true;
        }
        // `include` names files; folders are walked so the files in them can match.
        if !is_dir && let Some(include) = &self.include && !include.excludes(&rel) {
            return true;
        }
        if let Some((context, patterns)) = &self.context
            && let Some(rel) = relative(context, path)
            && patterns.excludes(&rel)
        {
            return true;
        }
        false
    }

    /// Whether a skipped folder can be passed over whole, rather than looked through for files a
    /// `!` pattern brings back.
    fn prunes(&self) -> bool {
        !self.ignore.has_negations() && self.context.as_ref().is_none_or(|(_, p)| !p.has_negations())
    }
}

/// What one sync does in the container.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SyncPlan {
    /// Files to copy: where they are on this PC and where they land.
    pub copies: Vec<(PathBuf, String)>,
    /// Empty folders to create, so a new empty folder shows up too.
    pub folders: Vec<String>,
    /// Container paths whose originals are gone.
    pub deletes: Vec<String>,
    pub bytes: u64,
    /// Where copies land, so a file reported on its own and inside a new folder is copied once.
    seen: HashSet<String>,
}

impl SyncPlan {
    pub fn is_empty(&self) -> bool {
        self.copies.is_empty() && self.folders.is_empty() && self.deletes.is_empty()
    }

    pub fn extend(&mut self, other: SyncPlan) {
        for (source, dest) in other.copies {
            if self.seen.insert(dest.clone()) {
                self.copies.push((source, dest));
            }
        }
        self.folders.extend(other.folders);
        self.deletes.extend(other.deletes);
        self.bytes += other.bytes;
    }
}

/// Works out what a rule's changed paths mean now: files that exist are copied, folders that
/// appeared are copied whole, and anything gone is deleted. A folder that only reports a change
/// (its children changed) needs nothing of its own.
pub fn plan(filter: &Filter, target: &str, changes: &BTreeMap<PathBuf, Change>) -> EngineResult<SyncPlan> {
    let mut plan = SyncPlan::default();
    let canonical_root = std::fs::canonicalize(&filter.root).ok();
    // Links could point anywhere on this PC, so they're not followed, nor is a path reached through
    // a linked folder under the root (inotify reports those).
    let stays_in = |path: &Path| match (&canonical_root, std::fs::canonicalize(path)) {
        (Some(root), Ok(real)) => relative(root, &real).is_some(),
        (Some(_), Err(_)) => false,
        (None, _) => true,
    };
    for (path, change) in changes {
        let Some(dest) = target_path(&filter.root, target, path) else { continue };
        match std::fs::symlink_metadata(path) {
            Ok(meta) if !(meta.is_dir() || meta.is_file()) || !stays_in(path) => {}
            Ok(meta) if meta.is_dir() => {
                if *change == Change::Tree {
                    walk(filter, path, &dest, &mut plan)?;
                }
            }
            Ok(meta) => add_file(&mut plan, path, dest, meta.len())?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => plan.deletes.push(dest),
            Err(e) => return Err(EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display()))),
        }
    }
    tidy(&mut plan.deletes);
    Ok(plan)
}

/// Sorts deletions and drops any inside a folder that's deleted too, since it takes what's in it.
pub fn tidy(deletes: &mut Vec<String>) {
    deletes.sort();
    deletes.dedup();
    let folders: Vec<String> = deletes.clone();
    deletes.retain(|d| !folders.iter().any(|f| inside(d, f)));
}

/// Whether container path `path` is somewhere under folder `folder`.
fn inside(path: &str, folder: &str) -> bool {
    path.len() > folder.len() && path.starts_with(folder) && path.as_bytes()[folder.len()] == b'/'
}

/// What a rule has put in the container (files, and the empty folders it created), so a full
/// re-sync can tell what was deleted while the watcher wasn't reporting. Windows drops events when
/// a burst overflows its buffer; the re-sync that follows copies everything, and this finds what's
/// gone. Paths are container paths, as they land.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Synced(BTreeSet<String>);

impl Synced {
    /// What was synced before but a full walk of the rule (`walked`) no longer found. A path the
    /// walk found something under stays: a folder that was empty and has files in it now. Folders
    /// below `target` that held only vanished paths are gone too, so they're deleted rather than
    /// left behind empty; `target` itself never is.
    pub fn vanished(&self, walked: &SyncPlan, target: &str) -> Vec<String> {
        let found: BTreeSet<&str> = walked.copies.iter().map(|(_, d)| d.as_str()).chain(walked.folders.iter().map(String::as_str)).collect();
        let holds = |p: &str| {
            let under = format!("{}/", p.trim_end_matches('/'));
            found.contains(p) || found.range(under.as_str()..).next().is_some_and(|f| f.starts_with(&under))
        };
        let target = target.trim_end_matches('/');
        let mut gone: BTreeSet<String> = BTreeSet::new();
        for p in self.0.iter().filter(|p| !holds(p)) {
            gone.insert(p.clone());
            let mut folder = p.as_str();
            while let Some((parent, _)) = folder.rsplit_once('/') {
                if !inside(parent, target) || holds(parent) {
                    break;
                }
                gone.insert(parent.to_string());
                folder = parent;
            }
        }
        gone.into_iter().collect()
    }

    /// Takes in a sync that landed: what it copied and created is there now, and what it deleted
    /// (with everything in it) isn't.
    pub fn record(&mut self, plan: &SyncPlan) {
        for gone in &plan.deletes {
            self.0.remove(gone);
            let under = format!("{}/", gone.trim_end_matches('/'));
            let inner: Vec<String> = self.0.range(under.clone()..).take_while(|p| p.starts_with(&under)).cloned().collect();
            for p in inner {
                self.0.remove(&p);
            }
        }
        self.0.extend(plan.copies.iter().map(|(_, d)| d.clone()));
        self.0.extend(plan.folders.iter().cloned());
    }
}

fn add_file(plan: &mut SyncPlan, path: &Path, dest: String, len: u64) -> EngineResult<()> {
    if !plan.seen.insert(dest.clone()) {
        return Ok(());
    }
    plan.bytes += len;
    plan.copies.push((path.to_path_buf(), dest));
    if plan.bytes > MAX_SYNC_BYTES || plan.copies.len() > MAX_SYNC_FILES {
        return Err(EngineError::InvalidInput(format!(
            "That's more than {} files or {} MB to copy at once, so Quayside didn't. Use a rebuild rule (or a bind mount) for folders this big.",
            MAX_SYNC_FILES,
            MAX_SYNC_BYTES >> 20
        )));
    }
    Ok(())
}

fn walk(filter: &Filter, dir: &Path, dest: &str, plan: &mut SyncPlan) -> EngineResult<()> {
    let entries = std::fs::read_dir(dir).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", dir.display())))?;
    let mut any = false;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        let child = format!("{}/{}", dest.trim_end_matches('/'), entry.file_name().to_string_lossy());
        if kind.is_dir() {
            if filter.skips(&path, true) && filter.prunes() {
                continue;
            }
            any = true;
            walk(filter, &path, &child, plan)?;
        } else if kind.is_file() && !filter.skips(&path, false) {
            any = true;
            add_file(plan, &path, child, entry.metadata().map(|m| m.len()).unwrap_or(0))?;
        }
    }
    if !any && !filter.skips(dir, true) {
        plan.folders.push(dest.to_string());
    }
    Ok(())
}

/// The tar `cp -` extracts at the container's root. Folders aren't written (except empty new ones),
/// so the container's own folders keep their owners and permissions. Scripts that start with `#!`
/// stay runnable, since Windows files carry no execute bit.
pub fn archive(plan: &SyncPlan) -> io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::with_capacity(plan.bytes as usize + plan.copies.len() * 1024));
    for folder in &plan.folders {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_mode(0o755);
        header.set_size(0);
        header.set_mtime(now_secs());
        builder.append_data(&mut header, format!("{}/", folder.trim_start_matches('/')), io::empty())?;
    }
    for (source, dest) in &plan.copies {
        let bytes = match std::fs::read(source) {
            Ok(bytes) => bytes,
            // Gone since the plan was made: the change that removed it brings its own sync.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let mtime = std::fs::metadata(source).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or_else(now_secs, |d| d.as_secs());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(if bytes.starts_with(b"#!") { 0o755 } else { 0o644 });
        header.set_size(bytes.len() as u64);
        header.set_mtime(mtime);
        builder.append_data(&mut header, dest.trim_start_matches('/'), bytes.as_slice())?;
    }
    builder.into_inner()
}

fn now_secs() -> u64 {
    crate::engine::build::now_ms() / 1000
}

/// The most paths one `rm` names, keeping the command line well inside Windows' limit.
const RM_BATCH: usize = 200;

/// Deletes what's gone, then copies the rest, in as few engine calls as the plan allows.
pub async fn apply(backend: &impl Engine, container: &str, plan: &SyncPlan, archive: Vec<u8>) -> EngineResult<()> {
    for chunk in plan.deletes.chunks(RM_BATCH) {
        let mut args: Vec<String> = vec!["exec".into(), container.into(), "rm".into(), "-rf".into(), "--".into()];
        args.extend(chunk.iter().filter(|p| p.as_str() != "/").cloned());
        backend.run(args, ACTION_TIMEOUT).await.map_err(|e| match e {
            EngineError::Command { message, .. } if message.contains("\"rm\"") => {
                EngineError::Unsupported("The image has no rm command, so files deleted here stay in the container until it's rebuilt.".into())
            }
            other => other,
        })?;
    }
    if !plan.copies.is_empty() || !plan.folders.is_empty() {
        backend.copy_archive(container, archive).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::fake::{Call, FakeEngine};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quayside-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn host_paths_map_onto_the_target() {
        let at = |p: &str| PathBuf::from(crate::engine::native(p));
        let root = &at(r"C:\src\shop\web\public");
        assert_eq!(target_path(root, "/app/public", &at(r"C:\src\shop\web\public\css\site.css")).as_deref(), Some("/app/public/css/site.css"));
        assert_eq!(target_path(root, "/app/public/", &at(r"C:\src\shop\web\public")).as_deref(), Some("/app/public"));
        assert_eq!(target_path(root, "/", &at(r"C:\src\shop\web\public\a b.txt")).as_deref(), Some("/a b.txt"));
        assert_eq!(target_path(root, "/app", &at(r"C:\src\shop\api\x.js")), None, "outside the rule");
        if cfg!(windows) {
            assert_eq!(relative(root, Path::new(r"c:\SRC\shop\web\public\x.js")).as_deref(), Some("x.js"));
        }
        // A watched file maps onto its target exactly.
        let file = &at(r"C:\src\shop\web\server.js");
        assert_eq!(target_path(file, "/app/server.js", file).as_deref(), Some("/app/server.js"));
    }

    #[test]
    fn plans_copies_deletions_and_new_folders() {
        let root = temp("plan");
        std::fs::create_dir_all(root.join("css")).unwrap();
        std::fs::create_dir_all(root.join("new/deep")).unwrap();
        std::fs::create_dir_all(root.join("new/empty")).unwrap();
        std::fs::create_dir_all(root.join("new/node_modules/x")).unwrap();
        std::fs::write(root.join("index.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(root.join("css/site.css"), "body{}").unwrap();
        std::fs::write(root.join("new/deep/a.js"), "a").unwrap();
        std::fs::write(root.join("new/deep/.a.js.swp"), "swap").unwrap();
        std::fs::write(root.join("new/node_modules/x/i.js"), "x").unwrap();
        std::fs::write(root.join("new/skip.tmp"), "t").unwrap();
        std::fs::write(root.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
        let filter = Filter { root: root.clone(), ignore: Patterns::new(["**/*.tmp", "new/node_modules"]), include: None, context: None };
        let changes: BTreeMap<PathBuf, Change> = [
            (root.join("index.html"), Change::Path),
            (root.join("css"), Change::Path),
            (root.join("new"), Change::Tree),
            (root.join("new/deep/a.js"), Change::Path),
            (root.join("run.sh"), Change::Path),
            (root.join("gone.txt"), Change::Path),
            (root.join("old"), Change::Path),
            (root.join("old/child.txt"), Change::Path),
        ]
        .into();
        let plan = plan(&filter, "/app/public", &changes).unwrap();
        let mut dests: Vec<&str> = plan.copies.iter().map(|(_, d)| d.as_str()).collect();
        dests.sort();
        assert_eq!(dests, ["/app/public/index.html", "/app/public/new/deep/a.js", "/app/public/run.sh"], "a folder that only changed copies nothing; a file in a new folder is copied once");
        assert_eq!(plan.folders, ["/app/public/new/empty"]);
        assert_eq!(plan.deletes, ["/app/public/gone.txt", "/app/public/old"], "a deleted folder covers its children");

        let tar = archive(&plan).unwrap();
        let mut entries = tar::Archive::new(tar.as_slice());
        let mut seen = BTreeMap::new();
        for entry in entries.entries().unwrap() {
            let entry = entry.unwrap();
            seen.insert(entry.path().unwrap().to_string_lossy().into_owned(), entry.header().mode().unwrap());
        }
        assert_eq!(seen["app/public/run.sh"], 0o755, "scripts stay runnable");
        assert_eq!(seen["app/public/index.html"], 0o644);
        assert!(seen.contains_key("app/public/new/empty/") || seen.contains_key("app/public/new/empty"));
        assert!(!seen.keys().any(|k| k == "app/public/" || k == "app/public"), "the container's own folders are left alone");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_reached_through_a_linked_folder_stay_put() {
        let base = temp("linked");
        let (root, outside) = (base.join("root"), base.join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "s").unwrap();
        std::fs::write(root.join("mine.txt"), "m").unwrap();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&outside, root.join("link"));
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside, root.join("link"));
        if linked.is_err() {
            eprintln!("skipped: this account can't make symlinks");
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        let filter = Filter { root: root.clone(), ..Default::default() };
        let changes: BTreeMap<PathBuf, Change> = [(root.join("link").join("secret.txt"), Change::Path), (root.join("mine.txt"), Change::Path)].into();
        let plan = plan(&filter, "/app", &changes).unwrap();
        assert_eq!(plan.copies.iter().map(|(_, d)| d.as_str()).collect::<Vec<_>>(), ["/app/mine.txt"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn filters_combine_dockerignore_rule_patterns_and_include() {
        let context = PathBuf::from(crate::engine::native(r"C:\src\web"));
        let filter = Filter {
            root: context.join("src"),
            ignore: Patterns::new(["*.test.js"]),
            include: Some(Patterns::new(["**/*.js", "**/*.css"])),
            context: Some((context.clone(), Patterns::new(["src/generated", "**/*.map"]))),
        };
        let at = |p: &str| context.join(crate::engine::native(p));
        assert!(!filter.skips(&at(r"src\app.js"), false));
        assert!(filter.skips(&at(r"src\app.test.js"), false), "the rule's ignore, relative to its path");
        assert!(filter.skips(&at(r"src\generated\api.js"), false), ".dockerignore, relative to the build context");
        assert!(filter.skips(&at(r"src\app.js.map"), false));
        assert!(filter.skips(&at(r"src\notes.md"), false), "not included");
        assert!(!filter.skips(&at(r"src\components"), true), "folders are walked for included files");
        assert!(filter.skips(&at(r"src\.git\HEAD"), false));
        assert!(filter.skips(&at(r"other\x.js"), false), "outside the rule");
    }

    #[test]
    fn a_full_resync_finds_what_was_deleted_meanwhile() {
        let root = temp("synced");
        std::fs::create_dir_all(root.join("gone/deep")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("index.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(root.join("old.css"), "a{}").unwrap();
        std::fs::write(root.join("gone/a.js"), "a").unwrap();
        std::fs::write(root.join("gone/deep/b.js"), "b").unwrap();
        let filter = Filter { root: root.clone(), ignore: Patterns::new(["*.tmp"]), include: None, context: None };
        let walk = || plan(&filter, "/app", &[(root.clone(), Change::Tree)].into()).unwrap();

        let mut synced = Synced::default();
        let first = walk();
        assert!(synced.vanished(&first, "/app").is_empty(), "nothing synced yet, so nothing to compare with");
        synced.record(&first);

        std::fs::remove_file(root.join("old.css")).unwrap();
        std::fs::remove_dir_all(root.join("gone")).unwrap();
        std::fs::write(root.join("empty/now.js"), "n").unwrap();
        std::fs::write(root.join("new.js"), "n").unwrap();
        std::fs::write(root.join("scratch.tmp"), "t").unwrap();
        let mut second = walk();
        let gone = synced.vanished(&second, "/app");
        assert_eq!(gone, ["/app/gone", "/app/gone/a.js", "/app/gone/deep", "/app/gone/deep/b.js", "/app/old.css"], "a folder that has files now isn't gone");
        second.deletes.extend(gone);
        tidy(&mut second.deletes);
        assert_eq!(second.deletes, ["/app/gone", "/app/old.css"], "the emptied folder goes, with what was in it");
        synced.record(&second);
        assert!(synced.vanished(&walk(), "/app").is_empty(), "what's deleted is forgotten");

        // A sync that deletes a folder forgets everything that was in it, and the target stays.
        let mut cleared = SyncPlan { deletes: vec!["/app/empty".into()], ..Default::default() };
        synced.record(&cleared);
        cleared.deletes.clear();
        assert_eq!(synced.vanished(&cleared, "/app/"), ["/app/index.html", "/app/new.js"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deletions_inside_a_deleted_folder_are_dropped() {
        let mut deletes: Vec<String> = ["/app/b", "/app/a/x", "/app/a", "/app/ab", "/app/a/y/z", "/app/b"].map(String::from).into();
        tidy(&mut deletes);
        assert_eq!(deletes, ["/app/a", "/app/ab", "/app/b"]);
    }

    #[tokio::test]
    async fn apply_deletes_in_batches_then_copies_one_archive() {
        let root = temp("apply");
        std::fs::write(root.join("index.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(root.join("run.sh"), "#!/bin/sh\n").unwrap();
        let mut plan = SyncPlan { folders: vec!["/app/new".into()], ..Default::default() };
        for name in ["index.html", "run.sh", "vanished.txt"] {
            add_file(&mut plan, &root.join(name), format!("/app/{name}"), 0).unwrap();
        }
        plan.deletes = (0..450).map(|i| format!("/app/old/{i:03}")).chain(["/".to_string()]).collect();
        tidy(&mut plan.deletes);
        let tar = archive(&plan).unwrap();
        let engine = FakeEngine::default();
        apply(&engine, "c1", &plan, tar.clone()).await.unwrap();

        let batches = engine.removed();
        assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [199, 200, 51], "the container's root is never named");
        assert_eq!(batches[0][0], "/app/old/000");
        assert_eq!(batches[2][50], "/app/old/449");
        let calls = engine.calls();
        assert!(matches!(&calls[0], Call::Run(args) if args[..5] == ["exec", "c1", "rm", "-rf", "--"]));
        assert_eq!(calls.last(), Some(&Call::Archive { container: "c1".into(), archive: tar }), "one archive, after the deletions");

        let entries = engine.copied().remove(0);
        assert_eq!(entries.keys().collect::<Vec<_>>(), ["app/index.html", "app/new", "app/run.sh"], "a file gone since the plan is left out");
        assert_eq!(entries["app/index.html"].bytes, b"<h1>hi</h1>");
        assert_eq!(entries["app/index.html"].mode, 0o644);
        assert_eq!(entries["app/run.sh"].mode, 0o755);
        assert!(entries["app/new"].dir);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn apply_says_when_the_image_has_no_rm() {
        let engine = FakeEngine::default();
        engine.fail_when("rm", "OCI runtime exec failed: exec: \"rm\": executable file not found in $PATH");
        let plan = SyncPlan { deletes: vec!["/app/old.css".into()], ..Default::default() };
        let err = apply(&engine, "c1", &plan, Vec::new()).await.unwrap_err();
        assert!(matches!(err, EngineError::Unsupported(_)), "{err:?}");
        assert_eq!(engine.calls().len(), 1, "nothing to copy, so no archive");

        let plan = SyncPlan { deletes: vec!["/app/old.css".into()], ..Default::default() };
        engine.fail_when("rm", "No such container: c1");
        assert!(matches!(apply(&engine, "c1", &plan, Vec::new()).await, Err(EngineError::Command { .. })), "other failures stay as they are");
    }
}
