//! Programs Quayside downloaded into its tools and AI folders, and whether they're still the ones
//! it downloaded (docs/specs/sec-review-4.md). Each download is checked against its pinned SHA-256,
//! or the one its release publishes, as it arrives, and Quayside records the SHA-256 of each
//! program it writes in `programs.json` in the config folder, not beside the program.
//!
//! A program in a protected folder (`places::is_protected`: only the user, SYSTEM and
//! administrators can change what's in it) runs without another look, since whoever could swap it
//! could change these records too. That's the usual case, and it costs nothing per run. When the
//! folder isn't protected (a drive without permissions, a share, a policy that kept Quayside from
//! setting its DACL), each program is hashed before its first run after Quayside starts. Callers
//! that arrive together share one hash, and the docker CLI's plugins, which it runs, are hashed
//! beside it, side by side. A folder of programs, such as the Copilot runtime, is checked whole,
//! and native code in it that Quayside didn't put there is refused. A copy downloaded before
//! Quayside kept these records is recorded the first time it's checked.
//!
//! A folder of programs that `places` closes up while Quayside starts, as on the first start after
//! an upgrade, was open until then: it counts as open until every program recorded in it has been
//! checked once, in the background. A program found changed, either way, is deleted, so the place
//! that downloads it offers to again, and refused with the reason until it's downloaded again.

use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

const FILE: &str = "programs.json";
/// The folders whose programs are checked, as `places` names them.
const ROOTS: [&str; 2] = ["tools", "ai"];
/// What a file in a folder of programs is when it's native code: a program, or a library one loads
/// by name, which a planted copy could stand in for.
const CODE: [&str; 5] = ["exe", "dll", "node", "so", "dylib"];

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Store {
    #[serde(default)]
    version: u32,
    /// Each program's SHA-256 and size, by its path under its folder: `tools/docker/docker.exe`.
    #[serde(default)]
    programs: BTreeMap<String, Recorded>,
    /// Programs found changed, by the same key, refused until they're downloaded again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    refused: BTreeMap<String, Refused>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Recorded {
    sha256: String,
    bytes: u64,
    recorded_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Refused {
    /// What Quayside says when something asks to run it.
    reason: String,
    detail: String,
    found_ms: u64,
}

/// What a check found for a file or folder, with the size and time it had then.
#[derive(Clone)]
struct Seen {
    stamp: (u64, Option<SystemTime>),
    verdict: Result<(), String>,
}

/// Serializes read-modify-write of `programs.json`.
static WRITE: Mutex<()> = Mutex::new(());
/// What this run of Quayside has hashed, by path, in folders that aren't protected.
static SEEN: Mutex<Option<HashMap<PathBuf, Seen>>> = Mutex::new(None);
/// The refusals in `programs.json`, read once a run and kept up to date as they change.
static REFUSED: Mutex<Option<BTreeMap<String, Refused>>> = Mutex::new(None);
/// Folders of programs known to be protected this run. Only a yes is kept: one that isn't is asked
/// again, since `places` may be closing it up meanwhile.
static PROTECTED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// Folders of programs `places` is closing up, which count as open until what's in them is checked.
static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// One lock per file or folder, so callers that arrive together, as the engine's first few
/// commands do when Quayside starts, hash it once between them.
static FLIGHTS: Mutex<Option<HashMap<PathBuf, Arc<Mutex<()>>>>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn load(config: &Path) -> Store {
    crate::persist::load_json(&config.join(FILE)).unwrap_or_default()
}

fn save(config: &Path, store: &Store) -> io::Result<()> {
    crate::persist::write_json(&config.join(FILE), store)
}

/// A file's SHA-256, read in pieces. Blocking.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// SHA-256 bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `tools/docker/docker.exe` for a file under one of `ROOTS`, wherever the data folder puts them.
/// Windows compares names without case, as its file system does.
fn key_of(config: &Path, file: &Path) -> Option<String> {
    ROOTS.iter().find_map(|root| {
        let base = crate::places::under(config, root);
        let rest = strip(file, &base)?;
        let parts: Vec<String> = rest.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        (!parts.is_empty()).then(|| format!("{root}/{}", parts.join("/")))
    })
}

fn strip(file: &Path, base: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        let (mut f, mut b) = (file.components(), base.components());
        loop {
            match (b.next(), f.clone().next()) {
                (None, _) => return Some(f.as_path().to_path_buf()),
                (Some(x), Some(y)) if x.as_os_str().to_string_lossy().eq_ignore_ascii_case(&y.as_os_str().to_string_lossy()) => {
                    f.next();
                }
                _ => return None,
            }
        }
    }
    file.strip_prefix(base).ok().map(Path::to_path_buf)
}

/// `tools` for `tools/docker/docker.exe`.
fn root_of(key: &str) -> &str {
    key.split('/').next().unwrap_or(key)
}

/// The path of `key` under `config`'s folders.
fn path_of(config: &Path, key: &str) -> PathBuf {
    let mut parts = key.split('/');
    let root = crate::places::under(config, parts.next().unwrap_or_default());
    parts.fold(root, |path, part| path.join(part))
}

fn is_docker(file: &Path) -> bool {
    file.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("docker"))
}

/// Records `file`, which Quayside just wrote from a checked download, with its SHA-256. A refusal
/// it had ends: this is the download it asked for.
pub fn record(file: &Path, sha256: &str) {
    let Some(config) = crate::places::config_dir() else { return };
    let Some(key) = key_of(&config, file) else { return };
    let bytes = std::fs::metadata(file).map(|m| m.len()).unwrap_or_default();
    {
        let _write = WRITE.lock_safe();
        let mut store = load(&config);
        store.version = 1;
        store.programs.insert(key.clone(), Recorded { sha256: sha256.to_ascii_lowercase(), bytes, recorded_ms: now_ms() });
        store.refused.remove(&key);
        if let Err(e) = save(&config, &store) {
            crate::telemetry::warn("Programs · record", file.display(), &format!("Quayside couldn't save {FILE}: {e}"));
        }
    }
    if let Some(known) = REFUSED.lock_safe().as_mut() {
        known.remove(&key);
    }
    forget_seen(file);
}

/// Records every file in `dir`, a folder of programs Quayside just unpacked from a checked
/// download, ending the refusals of what was there before. Blocking: it reads each file.
pub fn record_dir(dir: &Path) -> io::Result<()> {
    let Some(config) = crate::places::config_dir() else { return Ok(()) };
    let mut found = Vec::new();
    for file in files(dir)? {
        let Some(key) = key_of(&config, &file) else { continue };
        let bytes = std::fs::metadata(&file)?.len();
        found.push((key, Recorded { sha256: sha256_file(&file)?, bytes, recorded_ms: now_ms() }));
    }
    let under = key_of(&config, dir).map(|prefix| format!("{prefix}/"));
    {
        let _write = WRITE.lock_safe();
        let mut store = load(&config);
        store.version = 1;
        if let Some(under) = &under {
            store.programs.retain(|k, _| !k.starts_with(under));
            store.refused.retain(|k, _| !k.starts_with(under));
        }
        store.programs.extend(found);
        save(&config, &store)?;
    }
    if let (Some(under), Some(known)) = (&under, REFUSED.lock_safe().as_mut()) {
        known.retain(|k, _| !k.starts_with(under));
    }
    forget_seen(dir);
    Ok(())
}

fn forget_seen(path: &Path) {
    if let Some(seen) = SEEN.lock_safe().as_mut() {
        seen.retain(|p, _| !p.starts_with(path));
    }
}

/// Every file under `dir`, without following links.
fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                todo.push(entry.path());
            } else if kind.is_file() {
                out.push(entry.path());
            }
        }
    }
    out.sort();
    Ok(out)
}

fn stamp(meta: &std::fs::Metadata) -> (u64, Option<SystemTime>) {
    (meta.len(), meta.modified().ok())
}

/// The cached verdict for `path`, if this run checked it at the same size and time.
fn cached(path: &Path, stamp: (u64, Option<SystemTime>)) -> Option<Result<(), String>> {
    SEEN.lock_safe().as_ref()?.get(path).filter(|s| s.stamp == stamp).map(|s| s.verdict.clone())
}

fn remember(path: &Path, stamp: (u64, Option<SystemTime>), verdict: &Result<(), String>) {
    SEEN.lock_safe().get_or_insert_with(HashMap::new).insert(path.to_path_buf(), Seen { stamp, verdict: verdict.clone() });
}

fn flight(path: &Path) -> Arc<Mutex<()>> {
    FLIGHTS.lock_safe().get_or_insert_with(HashMap::new).entry(path.to_path_buf()).or_default().clone()
}

/// What a refused program says, and its detail.
fn refused(message: String, detail: String) -> EngineError {
    EngineError::Command { message, detail: Some(detail) }
}

fn changed_text(key: &str) -> String {
    let name = key.rsplit('/').next().unwrap_or(key);
    format!("{name} changed since Quayside downloaded it, so Quayside deleted it rather than run it. Download it again.")
}

/// Refuses `key` until it's downloaded again, saying `reason`.
fn refuse(config: &Path, key: &str, reason: String, detail: String) {
    let refusal = Refused { reason, detail, found_ms: now_ms() };
    {
        let _write = WRITE.lock_safe();
        let mut store = load(config);
        store.version = 1;
        store.refused.insert(key.to_string(), refusal.clone());
        if let Err(e) = save(config, &store) {
            crate::telemetry::warn("Programs · refuse", key, &format!("Quayside couldn't save {FILE}: {e}"));
        }
    }
    if let Some(known) = REFUSED.lock_safe().as_mut() {
        known.insert(key.to_string(), refusal);
    }
    crate::telemetry::warn("Programs · changed", key, "It changed since Quayside downloaded it, so Quayside deleted it.");
}

/// The refusal of a key `matches`, from what this run knows, reading `programs.json` the first time.
fn refusal(config: &Path, matches: impl Fn(&str) -> bool) -> Option<EngineError> {
    let mut known = REFUSED.lock_safe();
    known.get_or_insert_with(|| load(config).refused).iter().find(|(k, _)| matches(k)).map(|(_, r)| refused(r.reason.clone(), r.detail.clone()))
}

/// Keys `key` stands for: itself, and for the docker CLI, its plugins.
fn covers(key: &str, docker: bool) -> impl Fn(&str) -> bool + '_ {
    let plugins = key.rsplit_once('/').map(|(dir, _)| format!("{dir}/cli-plugins/"));
    move |k| k == key || (docker && plugins.as_deref().is_some_and(|p| k.starts_with(p)))
}

/// Whether the folder of programs `root` names is protected now, as the module says.
fn protected(config: &Path, root: &str) -> bool {
    let dir = crate::places::under(config, root);
    if HELD.lock_safe().contains(&dir) {
        return false;
    }
    if PROTECTED.lock_safe().contains(&dir) {
        return true;
    }
    let yes = crate::places::is_protected(&dir);
    if yes {
        PROTECTED.lock_safe().push(dir);
    }
    yes
}

/// The verdict from what this run knows already, without touching the disk; None when it takes a
/// look, so the caller should go to the blocking pool.
fn known(config: &Path, key: &str, docker: bool) -> Option<EngineResult<()>> {
    let refusals = REFUSED.lock_safe();
    let matches = covers(key, docker);
    if let Some((_, r)) = refusals.as_ref()?.iter().find(|(k, _)| matches(k)) {
        return Some(Err(refused(r.reason.clone(), r.detail.clone())));
    }
    drop(refusals);
    let dir = crate::places::under(config, root_of(key));
    (!HELD.lock_safe().contains(&dir) && PROTECTED.lock_safe().contains(&dir)).then_some(Ok(()))
}

/// The files a run of `file` loads: the program, and for the docker CLI, the plugins beside it.
fn loaded_with(file: &Path) -> Vec<PathBuf> {
    let mut out = vec![file.to_path_buf()];
    if is_docker(file)
        && let Some(dir) = file.parent().map(|d| d.join("cli-plugins"))
        && let Ok(plugins) = files(&dir)
    {
        out.extend(plugins);
    }
    out
}

/// Checks a program Quayside downloaded before it runs, as the module says. Anything that isn't
/// under the tools or AI folders passes at once, and so does one in a protected folder. In one that
/// isn't, the first check of each file this run hashes it: run it off the async workers, as
/// `check` does. Files not checked yet are hashed side by side.
pub fn check_blocking(file: &Path) -> EngineResult<()> {
    let Some(config) = crate::places::config_dir() else { return Ok(()) };
    let Some(key) = key_of(&config, file) else { return Ok(()) };
    if let Some(refusal) = refusal(&config, covers(&key, is_docker(file))) {
        return Err(refusal);
    }
    if protected(&config, root_of(&key)) {
        return Ok(());
    }
    let mut todo = Vec::new();
    for f in loaded_with(file) {
        let Some(key) = key_of(&config, &f) else { continue };
        match std::fs::metadata(&f).ok().filter(std::fs::Metadata::is_file).and_then(|m| cached(&f, stamp(&m))) {
            Some(verdict) => verdict.map_err(|m| refused(m, f.display().to_string()))?,
            None => todo.push((f, key)),
        }
    }
    match todo.as_slice() {
        [] => Ok(()),
        [(f, key)] => check_file(&config, f, key),
        many => std::thread::scope(|s| {
            let config = config.as_path();
            let running: Vec<_> = many.iter().map(|(f, key)| s.spawn(move || check_file(config, f, key))).collect();
            running.into_iter().try_for_each(|r| r.join().unwrap_or_else(|_| Err(EngineError::Io("Quayside couldn't check a program it downloaded.".into()))))
        }),
    }
}

/// `check_blocking`, settled at once from what this run knows when it can, and on the blocking pool
/// when it takes a look, so hashing a large program holds no async worker.
pub async fn check(file: &Path) -> EngineResult<()> {
    let Some(config) = crate::places::config_dir() else { return Ok(()) };
    let Some(key) = key_of(&config, file) else { return Ok(()) };
    if let Some(verdict) = known(&config, &key, is_docker(file)) {
        return verdict;
    }
    let file = file.to_path_buf();
    tokio::task::spawn_blocking(move || check_blocking(&file)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

fn check_file(config: &Path, file: &Path, key: &str) -> EngineResult<()> {
    // One that isn't there can't run; whatever runs it says so.
    let Some(meta) = std::fs::metadata(file).ok().filter(|m| m.is_file()) else { return Ok(()) };
    let stamp = stamp(&meta);
    let one = flight(file);
    let _one = one.lock_safe();
    if let Some(verdict) = cached(file, stamp) {
        return verdict.map_err(|m| refused(m, file.display().to_string()));
    }
    let started = Instant::now();
    #[cfg(test)]
    tests::HASHED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let actual = sha256_file(file).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", file.display())))?;
    let verdict = {
        let _write = WRITE.lock_safe();
        let mut store = load(config);
        match store.programs.get(key) {
            Some(r) if r.sha256.eq_ignore_ascii_case(&actual) => Ok(()),
            Some(r) => Err((changed_text(key), format!("{}\nExpected {}\nGot      {actual}", file.display(), r.sha256))),
            None => {
                store.version = 1;
                store.programs.insert(key.to_string(), Recorded { sha256: actual.clone(), bytes: meta.len(), recorded_ms: now_ms() });
                let _ = save(config, &store);
                crate::telemetry::event(
                    crate::telemetry::Level::Info,
                    "programs.recorded",
                    format_args!("Recorded {key}, downloaded before Quayside kept records"),
                    &[],
                );
                Ok(())
            }
        }
    };
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "programs.checked",
        format_args!("Checked {key}: {} MB in {} ms", meta.len() >> 20, started.elapsed().as_millis()),
        &[],
    );
    let verdict = verdict.map_err(|(message, detail)| {
        let _ = std::fs::remove_file(file);
        refuse(config, key, message.clone(), detail.clone());
        refused(message, detail)
    });
    remember(file, stamp, &verdict.as_ref().map(|_| ()).map_err(|e| e.to_string()));
    verdict
}

/// Checks a folder of programs before one of them runs. In a protected folder that's only its
/// refusals; otherwise every file Quayside recorded in it is hashed, and it may hold no code
/// Quayside didn't put there. A folder that doesn't match is deleted, so it reads as not
/// downloaded. Blocking the first time, as `check_blocking` is.
pub fn check_dir_blocking(dir: &Path) -> EngineResult<()> {
    let Some(config) = crate::places::config_dir() else { return Ok(()) };
    let Some(prefix) = key_of(&config, dir) else { return Ok(()) };
    let under = format!("{prefix}/");
    if let Some(refusal) = refusal(&config, |k| k.starts_with(&under)) {
        let _ = std::fs::remove_dir_all(dir);
        return Err(refusal);
    }
    if protected(&config, root_of(&prefix)) {
        return Ok(());
    }
    let one = flight(dir);
    let _one = one.lock_safe();
    let list = files(dir).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", dir.display())))?;
    let metas: Vec<std::fs::Metadata> = list.iter().filter_map(|f| std::fs::metadata(f).ok()).collect();
    let stamp = (metas.iter().map(std::fs::Metadata::len).sum::<u64>() ^ list.len() as u64, metas.iter().filter_map(|m| m.modified().ok()).max());
    if let Some(verdict) = cached(dir, stamp) {
        return verdict.map_err(|m| refused(m, dir.display().to_string()));
    }
    let recorded: BTreeMap<String, Recorded> = load(&config).programs.into_iter().filter(|(k, _)| k.starts_with(&under)).collect();
    if recorded.is_empty() {
        // Downloaded before Quayside kept records: what's there now is what it checks from now on.
        record_dir(dir).map_err(|e| EngineError::Io(format!("Quayside couldn't record {}: {e}", dir.display())))?;
        remember(dir, stamp, &Ok(()));
        return Ok(());
    }
    let started = Instant::now();
    let mut problem: Option<(String, String, String)> = None;
    for file in &list {
        let Some(key) = key_of(&config, file) else { continue };
        match recorded.get(&key) {
            Some(r) => {
                #[cfg(test)]
                tests::HASHED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let actual = sha256_file(file).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", file.display())))?;
                if !actual.eq_ignore_ascii_case(&r.sha256) {
                    problem = Some((key.clone(), format!("{key} changed"), format!("{}\nExpected {}\nGot      {actual}", file.display(), r.sha256)));
                    break;
                }
            }
            None if file.extension().is_some_and(|x| CODE.iter().any(|c| x.eq_ignore_ascii_case(c))) => {
                problem = Some((key.clone(), format!("{key} isn't one Quayside put there"), file.display().to_string()));
                break;
            }
            None => {}
        }
    }
    if problem.is_none()
        && let Some(missing) = recorded.keys().find(|k| !list.iter().any(|f| key_of(&config, f).as_deref() == Some(k.as_str())))
    {
        problem = Some((missing.clone(), format!("{missing} is missing"), dir.display().to_string()));
    }
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "programs.checked",
        format_args!("Checked {prefix}: {} files, {} MB in {} ms", list.len(), stamp.0 >> 20, started.elapsed().as_millis()),
        &[],
    );
    let verdict = match problem {
        None => Ok(()),
        Some((key, what, detail)) => {
            let _ = std::fs::remove_dir_all(dir);
            let message = format!(
                "Quayside's copy of {prefix} changed since Quayside downloaded it ({what}), so Quayside deleted it rather than run it. Download it again."
            );
            refuse(&config, &key, message.clone(), detail.clone());
            Err(refused(message, detail))
        }
    };
    remember(dir, stamp, &verdict.as_ref().map(|_| ()).map_err(|e| e.to_string()));
    verdict
}

/// `check_dir_blocking`, settled at once when this run knows the folder is protected and nothing in
/// it is refused, and on the blocking pool otherwise.
pub async fn check_dir(dir: &Path) -> EngineResult<()> {
    if clear_from_memory(dir) {
        return Ok(());
    }
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || check_dir_blocking(&dir)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

/// Whether this run knows `dir` is in a protected folder with nothing in it refused, or isn't
/// one of Quayside's at all.
fn clear_from_memory(dir: &Path) -> bool {
    let Some(config) = crate::places::config_dir() else { return true };
    let Some(prefix) = key_of(&config, dir) else { return true };
    let under = format!("{prefix}/");
    let clear = REFUSED.lock_safe().as_ref().is_some_and(|known| !known.keys().any(|k| k.starts_with(&under)));
    let root = crate::places::under(&config, root_of(&prefix));
    clear && !HELD.lock_safe().contains(&root) && PROTECTED.lock_safe().contains(&root)
}

/// `places` is about to close up `dir`, which was there already: while it does, the programs in
/// it, if it's a folder of them, count as open.
pub fn hold(dir: &Path) {
    if dir.file_name().is_some_and(|name| ROOTS.iter().any(|root| name == *root)) {
        HELD.lock_safe().push(dir.to_path_buf());
    }
}

/// `places` is done with `dir`. When it closed it up just now (`changed`), it was open until then,
/// so every program recorded in it is checked once before the folder counts as protected. Blocking:
/// `places` calls it on a thread of its own.
pub fn release(dir: &Path, changed: bool) {
    if !HELD.lock_safe().iter().any(|held| held == dir) {
        return;
    }
    if changed {
        verify(dir);
    }
    HELD.lock_safe().retain(|held| held != dir);
}

/// Hashes every program recorded under `dir`, one of `ROOTS`, deleting and refusing the ones that
/// changed. A program Quayside downloaded before it kept records has nothing to check against.
fn verify(dir: &Path) {
    let Some(config) = crate::places::config_dir() else { return };
    let Some(root) = dir.file_name().and_then(|name| name.to_str()) else { return };
    let started = Instant::now();
    let recorded: Vec<(String, Recorded)> = load(&config).programs.into_iter().filter(|(key, _)| root_of(key) == root).collect();
    let (mut checked, mut bytes, mut changed) = (0usize, 0u64, 0usize);
    for (key, r) in recorded {
        let file = path_of(&config, &key);
        let Ok(actual) = sha256_file(&file) else { continue };
        checked += 1;
        bytes += r.bytes;
        if !actual.eq_ignore_ascii_case(&r.sha256) {
            changed += 1;
            let _ = std::fs::remove_file(&file);
            refuse(&config, &key, changed_text(&key), format!("{}\nExpected {}\nGot      {actual}", file.display(), r.sha256));
        }
    }
    forget_seen(dir);
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "programs.verified",
        format_args!(
            "Checked {checked} programs in {} after closing it up, {} MB in {} ms; {changed} changed",
            dir.display(),
            bytes >> 20,
            started.elapsed().as_millis()
        ),
        &[],
    );
}

#[cfg(test)]
mod tests;
