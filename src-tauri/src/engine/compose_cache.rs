//! Compose files the Apps list has read, kept while nothing they were read from has changed, so
//! polling the list doesn't parse every app's files again. A file is the same while its path,
//! modification time and size are; so is one that was missing and still is. What a load depends
//! on besides its files (the Labs flags that make stacks, an app's chosen profiles, the stacks
//! Quayside records, and a stack's branch) must be the same too.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, SystemTime},
};

use super::{
    compose::{self, Project},
    error::EngineResult,
};
use crate::{locks::LockExt, stacks::Place};

/// A file changed less than this long before it was read may change again within the same second
/// without its time moving, so what was read from it isn't kept.
const SETTLED: Duration = Duration::from_secs(2);
/// Apps come and go; past this many files, the cache starts over.
const MOST: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp { modified: meta.modified().ok()?, len: meta.len() })
}

/// What a load depends on besides the files it reads.
#[derive(Clone, Debug, PartialEq)]
struct Context {
    place: Option<Place>,
    profiles: Vec<String>,
    /// The stacks Quayside keeps, which a compose file in a git worktree becomes one of.
    records: Option<Stamp>,
}

impl Context {
    fn now(file: &Path) -> Context {
        let place = Place::current();
        let records = place.as_ref().and_then(|p| stamp(&p.data_dir.join("apps.json")));
        Context { profiles: compose::chosen_profiles(file), place, records }
    }
}

struct Entry {
    context: Context,
    /// Every file the load read or looked for, the path asked for included.
    files: Vec<(PathBuf, Option<Stamp>)>,
    /// A stack's checkout when it was read: the branch it's on names it.
    branch: Option<(Option<String>, Option<String>)>,
    project: EngineResult<Project>,
}

static READ: LazyLock<Mutex<HashMap<PathBuf, Entry>>> = LazyLock::new(Default::default);

/// `compose::load`, answered from the last load of `file` while nothing it depends on has changed.
pub fn load(file: &Path) -> EngineResult<Project> {
    let context = Context::now(file);
    if let Some(project) = READ.lock_safe().get(file).filter(|e| e.context == context && unchanged(e)).map(|e| e.project.clone()) {
        return project;
    }
    let started = SystemTime::now();
    let (project, inputs) = compose::recorded(|| compose::load(file));
    let mut files: Vec<(PathBuf, Option<Stamp>)> = inputs.files().map(|p| (p.to_path_buf(), stamp(p))).collect();
    if !files.iter().any(|(p, _)| p == file) {
        files.push((file.to_path_buf(), stamp(file)));
    }
    let settled = files.iter().filter_map(|(_, s)| *s).all(|s| s.modified + SETTLED <= started);
    if settled {
        let branch = checkout_of(&project);
        let mut read = READ.lock_safe();
        if read.len() >= MOST {
            read.clear();
        }
        read.insert(file.to_path_buf(), Entry { context, files, branch, project: project.clone() });
    }
    project
}

fn unchanged(entry: &Entry) -> bool {
    entry.files.iter().all(|(path, was)| stamp(path) == *was) && checkout_of(&entry.project) == entry.branch
}

/// The branch a stack's worktree is on now; nothing for a project that isn't a stack.
fn checkout_of(project: &EngineResult<Project>) -> Option<(Option<String>, Option<String>)> {
    let project = project.as_ref().ok().filter(|p| p.stack.is_some())?;
    crate::stacks::git::find(Path::new(&project.dir)).map(|c| (c.branch, c.head))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A fresh folder with a compose file in it, written as if a while ago.
    fn app(tag: &str, compose: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-compose-cache-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("compose.yaml");
        write_old(&file, compose, 60);
        file
    }

    /// Writes `text` with a modification time `ago` seconds back, past the time a fresh write isn't trusted.
    fn write_old(path: &Path, text: &str, ago: u64) {
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
    }

    /// Loads through the cache, and the files the load read itself: none when the cache answered.
    fn load_reading(file: &Path) -> (Project, usize) {
        let (project, inputs) = compose::recorded(|| load(file));
        (project.unwrap(), inputs.files().count())
    }

    #[test]
    fn an_unchanged_compose_file_is_parsed_once() {
        let file = app("same", "services:\n  web:\n    image: nginx:1.27\n");
        let (first, read) = load_reading(&file);
        assert!(read > 0, "the first load reads the file");
        let (again, read) = load_reading(&file);
        assert_eq!((read, &again), (0, &first), "the second comes from the cache");
    }

    #[test]
    fn a_changed_file_or_one_made_since_is_read_again() {
        let file = app("changed", "services:\n  web:\n    image: nginx:1.27\n");
        load(&file).unwrap();
        write_old(&file, "services:\n  web:\n    image: nginx:1.28-alpine\n", 30);
        assert_eq!(load(&file).unwrap().services[0].image.as_deref(), Some("nginx:1.28-alpine"), "a new size and time");

        // `.env` wasn't there; now it is, and the file reads a variable from it.
        write_old(&file, "services:\n  web:\n    image: nginx:${TAG}\n", 20);
        let env = file.with_file_name(".env");
        write_old(&env, "TAG=1.29\n", 20);
        assert_eq!(load(&file).unwrap().services[0].image.as_deref(), Some("nginx:1.29"));
        write_old(&env, "TAG=1.30-slim\n", 10);
        assert_eq!(load(&file).unwrap().services[0].image.as_deref(), Some("nginx:1.30-slim"), "an input other than the compose file changed");

        let over = file.with_file_name("compose.override.yaml");
        write_old(&over, "services:\n  web:\n    image: nginx:2\n", 5);
        assert_eq!(load(&file).unwrap().services[0].image.as_deref(), Some("nginx:2"), "an override file made since joins it");
    }

    #[test]
    fn a_file_written_moments_ago_is_read_again_next_time() {
        let file = app("racy", "services:\n  web:\n    image: nginx:1.27\n");
        fs::write(&file, "services:\n  api:\n    image: nginx:1.27\n").unwrap();
        load(&file).unwrap();
        let (_, read) = load_reading(&file);
        assert!(read > 0, "a write in the same second as the read could hide a second one");
    }

    #[test]
    fn a_missing_file_is_noticed_when_it_appears() {
        let file = app("missing", "services: {}\n");
        let dir = file.parent().unwrap().to_path_buf();
        fs::remove_file(&file).unwrap();
        let ago = SystemTime::now() - Duration::from_secs(30);
        fs::File::open(&dir).and_then(|d| d.set_modified(ago)).ok();
        assert!(load(&dir).is_err());
        write_old(&file, "services:\n  web:\n    image: nginx:1.27\n", 10);
        assert_eq!(load(&dir).unwrap().services.len(), 1, "the folder's compose.yaml is read once it's there");
    }
}
