//! The Dockerfile editor's commands: checks and fixes on the editor's text rather than the file,
//! and saving it (docs/specs/dockerfile-editor.md, "The editor"). A check as you type runs the same
//! parser and rules as a check of the file, with the build folder's facts kept for a few seconds
//! so typing never walks the folder again.

use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;

use super::{
    Check, FileChange, FixSource, changes, check_file, checked, context, context::ContextFacts, context_of, dockerfile::parse, dockerfile_name, joined, plan,
};
use crate::{
    ai::fix::fingerprint,
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

/// The most text the editor checks, fixes or saves: 1 MiB, the most a Dockerfile file can be.
pub const MAX_TEXT: usize = 1 << 20;
/// How long a build folder's facts are reused while someone types.
const FACTS_FOR: Duration = Duration::from_secs(15);
/// How many build folders' facts are kept at once.
const FACTS_KEPT: usize = 16;

/// A build folder's facts by folder and Dockerfile. `context::gather` reads up to a few thousand
/// entries, which is fine once but not on every pause in typing.
pub struct FactsCache {
    entries: Mutex<HashMap<(PathBuf, PathBuf), (Instant, ContextFacts)>>,
    keep_for: Duration,
    walks: AtomicUsize,
}

impl FactsCache {
    pub fn new(keep_for: Duration) -> Self {
        Self { entries: Mutex::new(HashMap::new()), keep_for, walks: AtomicUsize::new(0) }
    }

    /// The facts for `context` and `dockerfile`: the kept ones while they're fresh, or a new walk.
    pub fn facts(&self, context: &Path, dockerfile: &Path) -> ContextFacts {
        let key = (context.to_path_buf(), dockerfile.to_path_buf());
        if let Some((at, facts)) = self.entries.lock_safe().get(&key)
            && at.elapsed() < self.keep_for
        {
            return facts.clone();
        }
        self.walk(context, dockerfile)
    }

    /// Walks the folder and keeps what it found.
    pub fn walk(&self, context: &Path, dockerfile: &Path) -> ContextFacts {
        self.walks.fetch_add(1, Ordering::Relaxed);
        let facts = context::gather(context, dockerfile);
        let mut entries = self.entries.lock_safe();
        entries.retain(|_, (at, _)| at.elapsed() < self.keep_for);
        if entries.len() >= FACTS_KEPT
            && let Some(oldest) = entries.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone())
        {
            entries.remove(&oldest);
        }
        entries.insert((context.to_path_buf(), dockerfile.to_path_buf()), (Instant::now(), facts.clone()));
        facts
    }

    /// Drops what's kept for `context` and `dockerfile`, after a save or a fix changed the folder.
    pub fn forget(&self, context: &Path, dockerfile: &Path) {
        self.entries.lock_safe().remove(&(context.to_path_buf(), dockerfile.to_path_buf()));
    }

    /// How many times this cache has walked a folder.
    pub fn walks(&self) -> usize {
        self.walks.load(Ordering::Relaxed)
    }
}

/// The facts every check of a file and of the editor's text shares.
pub static FACTS: LazyLock<FactsCache> = LazyLock::new(|| FactsCache::new(FACTS_FOR));

fn too_large(text: &str) -> EngineResult<()> {
    if text.len() > MAX_TEXT {
        return Err(EngineError::InvalidInput("This is over 1 MB, more than a Dockerfile can be.".into()));
    }
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Whether the editor may check, fix or save `path`: a full path in a folder that exists, named
/// like a Dockerfile, or a file that's already there and reads as one. A link counts by the file
/// it leads to.
fn editable(path: &Path) -> EngineResult<()> {
    if !path.is_absolute() {
        return Err(EngineError::InvalidInput(format!("Quayside needs the Dockerfile's full path, not {}.", path.display())));
    }
    match path.parent() {
        Some(dir) if dir.is_dir() => {}
        _ => return Err(EngineError::InvalidInput(format!("There's no folder for {}.", path.display()))),
    }
    let name = file_name(path).to_ascii_lowercase();
    if dockerfile_name(path) && !name.ends_with(".dockerignore") && !path.is_symlink() {
        return Ok(());
    }
    if path.is_file() {
        let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if target != path && dockerfile_name(&target) && !file_name(&target).to_ascii_lowercase().ends_with(".dockerignore") {
            return Ok(());
        }
        // Reads it, and refuses it unless it's named like a Dockerfile or parses as one.
        return super::read_dockerfile(&target).map(|_| ());
    }
    Err(EngineError::InvalidInput(format!(
        "{} isn't a Dockerfile's name. Use Dockerfile or Containerfile, or a name like Dockerfile.dev or api.Dockerfile.",
        file_name(path)
    )))
}

/// Checks the editor's text with the rules a check of the file runs.
pub fn check_text(text: &str, path: &Path, context: Option<&str>) -> EngineResult<Check> {
    check_text_in(&FACTS, text, path, context)
}

fn check_text_in(cache: &FactsCache, text: &str, path: &Path, context: Option<&str>) -> EngineResult<Check> {
    too_large(text)?;
    editable(path)?;
    let context = context_of(path, context)?;
    let ctx = cache.facts(&context, path);
    Ok(checked(path, &context, text.to_string(), &parse(text), &ctx))
}

/// Fixes made to the editor's text.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextFix {
    /// The editor's text with the fixes made.
    pub text: String,
    /// The changes as diffs: the Dockerfile's text, then its .dockerignore when a fix changes that.
    pub files: Vec<FileChange>,
    pub applied: Vec<String>,
    /// Fixes that no longer apply, with why.
    pub skipped: Vec<String>,
    /// Whether Quayside wrote the .dockerignore, which it does only when asked to.
    pub wrote_ignore: bool,
}

/// Makes `fixes` in the editor's text, with `plan` as fixes to the file use it. The Dockerfile on
/// disk doesn't change; with `write_ignore`, the .dockerignore change a fix makes is written.
pub fn fix_text(text: &str, path: &Path, context: Option<&str>, fixes: &[String], write_ignore: bool) -> EngineResult<TextFix> {
    fix_text_in(&FACTS, text, path, context, fixes, write_ignore)
}

fn fix_text_in(cache: &FactsCache, text: &str, path: &Path, context: Option<&str>, fixes: &[String], write_ignore: bool) -> EngineResult<TextFix> {
    too_large(text)?;
    editable(path)?;
    let context = context_of(path, context)?;
    let ctx = cache.facts(&context, path);
    let p = plan(FixSource { path, context: context.clone(), text: text.to_string(), parsed: parse(text), ctx }, fixes)?;
    let files = changes(path, &p);
    let mut wrote_ignore = false;
    if write_ignore && let Some(ignore) = &p.ignore_after {
        crate::persist::write_atomic(&p.ignore_path, ignore.text().as_bytes())
            .map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", p.ignore_path.display())))?;
        cache.forget(&context, path);
        wrote_ignore = true;
    }
    Ok(TextFix { text: p.after.text(), files, applied: p.applied, skipped: p.skipped, wrote_ignore })
}

/// What saving did.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Saved {
    /// Written; the check of the file as it is now.
    Saved { check: Box<Check> },
    /// The file changed on disk since the editor read it, or isn't there any more, so nothing was
    /// written. What's there now, for Compare and Reload From Disk.
    Conflict { text: Option<String>, fingerprint: Option<String> },
}

/// The file's bytes, up to one past the most a Dockerfile can be; `None` when there's no file.
fn read_now(path: &Path) -> EngineResult<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display()))),
    };
    let mut bytes = Vec::new();
    file.take(MAX_TEXT as u64 + 1).read_to_end(&mut bytes).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", path.display())))?;
    Ok(Some(bytes))
}

/// Saves `text` as the Dockerfile at `path`, written whole so nothing reads half a file, unless it
/// changed on disk since the editor read it (`expected` is the fingerprint it read). `overwrite`
/// writes over a change. An empty `expected` means the editor expects no file there.
pub fn save(path: &Path, context: Option<&str>, text: &str, expected: &str, overwrite: bool) -> EngineResult<Saved> {
    save_in(&FACTS, path, context, text, expected, overwrite)
}

fn save_in(cache: &FactsCache, path: &Path, context: Option<&str>, text: &str, expected: &str, overwrite: bool) -> EngineResult<Saved> {
    too_large(text)?;
    editable(path)?;
    let context_dir = context_of(path, context)?;
    let now = read_now(path)?;
    if let Some(bytes) = &now
        && bytes.len() <= MAX_TEXT
        && std::str::from_utf8(bytes).is_err()
    {
        return Err(EngineError::InvalidInput(format!(
            "{} isn't UTF-8 text, so saving it from the editor would change characters Quayside can't read.",
            file_name(path)
        )));
    }
    if !overwrite {
        let there = now.as_deref().filter(|b| b.len() <= MAX_TEXT).map(|b| String::from_utf8_lossy(b).into_owned());
        let changed = match (&now, &there) {
            (Some(_), Some(t)) => fingerprint(t) != expected,
            (Some(_), None) => true,
            (None, _) => !expected.is_empty(),
        };
        if changed {
            return Ok(Saved::Conflict { fingerprint: there.as_deref().map(fingerprint), text: there });
        }
    }
    // Through a link, the file it leads to changes, as an editor saving it in place would.
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    crate::persist::write_atomic(&target, text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", path.display())))?;
    cache.forget(&context_dir, path);
    Ok(Saved::Saved { check: Box::new(check_file(path, context)?) })
}

// ───────────── Commands ─────────────

/// Checks the editor's text, as `craft_dockerfile_check` checks the file.
#[crate::telemetry::command]
pub async fn craft_dockerfile_check_text(text: String, path: String, context: Option<String>) -> EngineResult<Check> {
    joined(tauri::async_runtime::spawn_blocking(move || check_text(&text, Path::new(&path), context.as_deref())).await)
}

/// Makes fixes in the editor's text and returns the new text with the changes as diffs. With
/// `write_ignore`, writes the .dockerignore change a fix makes, which the person has seen.
#[crate::telemetry::command]
pub async fn craft_dockerfile_fix_text(text: String, path: String, context: Option<String>, fixes: Vec<String>, write_ignore: bool) -> EngineResult<TextFix> {
    joined(tauri::async_runtime::spawn_blocking(move || fix_text(&text, Path::new(&path), context.as_deref(), &fixes, write_ignore)).await)
}

/// Saves the editor's text, unless the file changed on disk since it was read and `overwrite` is off.
#[crate::telemetry::command]
pub async fn craft_dockerfile_save(path: String, context: Option<String>, text: String, expected: String, overwrite: bool) -> EngineResult<Saved> {
    let result = joined(tauri::async_runtime::spawn_blocking(move || save(Path::new(&path), context.as_deref(), &text, &expected, overwrite)).await);
    let what = match &result {
        Ok(Saved::Conflict { .. }) => "Save a Dockerfile that changed on disk",
        _ => "Save a Dockerfile",
    };
    crate::telemetry::outcome("dockerfile.saved", what, &[("quayside.overwrite", overwrite.to_string())], &result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-craft-editor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const NODE: &str = "# syntax=docker/dockerfile:1\nFROM node:22\nWORKDIR app\nCOPY . .\nRUN npm install\nCMD npm start\n";

    #[test]
    fn a_check_of_the_text_is_a_check_of_the_file() {
        let dir = temp("same");
        let file = dir.join("Dockerfile");
        fs::write(&file, NODE).unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        let cache = FactsCache::new(Duration::from_secs(60));
        assert_eq!(check_text_in(&cache, NODE, &file, None).unwrap(), check_file(&file, None).unwrap());
        let crlf = NODE.replace('\n', "\r\n");
        fs::write(&file, &crlf).unwrap();
        assert_eq!(check_text_in(&cache, &crlf, &file, None).unwrap(), check_file(&file, None).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn typing_walks_the_build_folder_once() {
        let dir = temp("walks");
        let file = dir.join("Dockerfile");
        fs::write(&file, NODE).unwrap();
        let cache = FactsCache::new(Duration::from_secs(60));
        for n in 0..20 {
            check_text_in(&cache, &format!("{NODE}EXPOSE {}\n", 3000 + n), &file, None).unwrap();
        }
        assert_eq!(cache.walks(), 1, "only the first check reads the folder");
        fix_text_in(&cache, NODE, &file, None, &["shell-form-cmd:6".into()], false).unwrap();
        assert_eq!(cache.walks(), 1, "a fix in the editor uses the kept facts too");
        save_in(&cache, &file, None, NODE, &fingerprint(NODE), false).unwrap();
        check_text_in(&cache, NODE, &file, None).unwrap();
        assert_eq!(cache.walks(), 2, "saving drops the kept facts");
        let stale = FactsCache::new(Duration::ZERO);
        check_text_in(&stale, NODE, &file, None).unwrap();
        check_text_in(&stale, NODE, &file, None).unwrap();
        assert_eq!(stale.walks(), 2, "facts past their time are read again");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_kept_facts_follow_a_new_dockerignore() {
        let dir = temp("ignore");
        let file = dir.join("Dockerfile");
        fs::write(&file, "FROM node:22\nCOPY . .\n").unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        let cache = FactsCache::new(Duration::from_secs(60));
        let text = "FROM node:22\nCOPY . .\nUSER node\n";
        let check = check_text_in(&cache, text, &file, None).unwrap();
        let id = check.findings.iter().find(|f| f.rule == "no-dockerignore").expect("no .dockerignore yet").id.clone();
        let looked = fix_text_in(&cache, text, &file, None, std::slice::from_ref(&id), false).unwrap();
        assert!(!looked.wrote_ignore && looked.files.iter().any(|f| f.created), "{looked:?}");
        assert!(!dir.join(".dockerignore").exists(), "nothing's written until the person confirms it");
        let made = fix_text_in(&cache, text, &file, None, &[id], true).unwrap();
        assert!(made.wrote_ignore);
        assert_eq!(made.text, text, "the Dockerfile's text doesn't change");
        assert!(fs::read_to_string(dir.join(".dockerignore")).unwrap().lines().any(|l| l == "node_modules"));
        let after = check_text_in(&cache, text, &file, None).unwrap();
        assert!(!after.findings.iter().any(|f| f.rule == "no-dockerignore"), "the next check sees the new file");
        assert_eq!(fs::read_to_string(&file).unwrap(), "FROM node:22\nCOPY . .\n", "the Dockerfile itself is left alone");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixes_to_the_text_match_fixes_to_the_file() {
        let dir = temp("fixes");
        let file = dir.join("Dockerfile");
        fs::write(&file, NODE).unwrap();
        let check = check_file(&file, None).unwrap();
        let ids: Vec<String> = check.findings.iter().filter(|f| f.fixable && f.rule != "no-dockerignore").map(|f| f.id.clone()).collect();
        assert!(ids.len() >= 3, "{ids:?}");
        let cache = FactsCache::new(Duration::from_secs(60));
        let in_editor = fix_text_in(&cache, NODE, &file, None, &ids, false).unwrap();
        let preview = super::super::preview(&file, None, &check.fingerprint, &ids).unwrap();
        assert_eq!((&in_editor.files, &in_editor.applied, &in_editor.skipped), (&preview.files, &preview.applied, &preview.skipped));
        let on_disk = super::super::apply(&file, None, &check.fingerprint, &ids).unwrap();
        assert_eq!(in_editor.text, on_disk.text);
        let base = fix_text_in(&cache, NODE, &file, None, &["base:2:node:22-slim".into()], false).unwrap();
        assert!(base.text.contains("FROM node:22-slim\n"), "{}", base.text);
        assert!(fix_text_in(&cache, NODE, &file, None, &[], false).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_refuses_what_isnt_a_dockerfile() {
        let dir = temp("refuse");
        let ok = |p: &Path| save_in(&FactsCache::new(Duration::ZERO), p, None, NODE, "", false);
        assert!(ok(Path::new("Dockerfile")).is_err(), "a relative path");
        assert!(ok(&dir.join("missing").join("Dockerfile")).is_err(), "a folder that isn't there");
        assert!(ok(&dir.join("notes.txt")).is_err(), "a name that isn't a Dockerfile's");
        assert!(ok(&dir.join("Dockerfile.dockerignore")).is_err(), "an ignore file named for a Dockerfile");
        fs::write(dir.join("settings.json"), "{\"a\": 1}\n").unwrap();
        assert!(ok(&dir.join("settings.json")).is_err(), "a file that's there but isn't a Dockerfile");
        assert_eq!(fs::read_to_string(dir.join("settings.json")).unwrap(), "{\"a\": 1}\n");
        let big = format!("FROM scratch\n{}", "# padding\n".repeat(MAX_TEXT / 10 + 1));
        assert!(save_in(&FactsCache::new(Duration::ZERO), &dir.join("Dockerfile"), None, &big, "", false).is_err(), "more than 1 MiB");
        fs::write(dir.join("build.df"), "FROM alpine\n").unwrap();
        let fp = fingerprint("FROM alpine\n");
        assert!(
            matches!(save_in(&FactsCache::new(Duration::ZERO), &dir.join("build.df"), None, "FROM alpine:3\n", &fp, false), Ok(Saved::Saved { .. })),
            "a file that parses as a Dockerfile, whatever its name"
        );
        for name in ["Dockerfile", "Containerfile", "api.Dockerfile", "web.dockerfile", "Dockerfile.dev", "Containerfile.prod"] {
            assert!(matches!(ok(&dir.join(name)), Ok(Saved::Saved { .. })), "{name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_over_a_change_on_disk_is_a_conflict() {
        let dir = temp("conflict");
        let file = dir.join("Dockerfile");
        fs::write(&file, NODE).unwrap();
        let read = fingerprint(NODE);
        let theirs = format!("{NODE}EXPOSE 3000\n");
        fs::write(&file, &theirs).unwrap();
        let cache = FactsCache::new(Duration::ZERO);
        let mine = NODE.replace("CMD npm start", "CMD [\"npm\", \"start\"]");
        match save_in(&cache, &file, None, &mine, &read, false).unwrap() {
            Saved::Conflict { text, fingerprint: fp } => {
                assert_eq!(text.as_deref(), Some(theirs.as_str()));
                assert_eq!(fp, Some(fingerprint(&theirs)));
            }
            other => panic!("expected a conflict, got {other:?}"),
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), theirs, "nothing was written");
        let Saved::Saved { check } = save_in(&cache, &file, None, &mine, &read, true).unwrap() else { panic!("overwrite saves") };
        assert_eq!(check.text, mine);
        assert_eq!(check.fingerprint, fingerprint(&mine));
        fs::remove_file(&file).unwrap();
        assert!(
            matches!(save_in(&cache, &file, None, &mine, &check.fingerprint, false).unwrap(), Saved::Conflict { text: None, .. }),
            "a file deleted meanwhile"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_writes_the_text_as_it_is() {
        let dir = temp("endings");
        let file = dir.join("Dockerfile");
        let crlf = "FROM alpine\r\nRUN echo hi\r\n";
        fs::write(&file, crlf).unwrap();
        let cache = FactsCache::new(Duration::ZERO);
        let changed = "FROM alpine\r\nRUN echo hello\r\n";
        save_in(&cache, &file, None, changed, &fingerprint(crlf), false).unwrap();
        assert_eq!(fs::read(&file).unwrap(), changed.as_bytes(), "CRLF stays CRLF");
        let bare = "FROM alpine\nRUN echo hello";
        save_in(&cache, &file, None, bare, &fingerprint(changed), false).unwrap();
        assert_eq!(fs::read(&file).unwrap(), bare.as_bytes(), "no final newline is added");
        fs::write(&file, b"FROM alpine\nLABEL who=\"\xe9\"\n").unwrap();
        let latin = String::from_utf8_lossy(b"FROM alpine\nLABEL who=\"\xe9\"\n").into_owned();
        assert!(save_in(&cache, &file, None, "FROM alpine\n", &fingerprint(&latin), false).is_err(), "a file that isn't UTF-8 isn't saved over");
        let _ = fs::remove_dir_all(&dir);
    }
}
