//! Every engine at once (docs/specs/w3-engine-overview.md; for people,
//! website/content/docs/engines.md#every-engine-at-once): a glance at each running engine, on this
//! computer or another one, for the Engines page and agents, and finding containers and images by
//! name on all of them.
//!
//! A glance is one list call (`ps --all`) and, while any container runs, one stats sample, read
//! side by side once a glance has seen containers running. The
//! window asks for one per running engine every 10 seconds, only while the Engines page shows. What
//! an engine takes on the drive is measured in the background, at most every five minutes, and its
//! last change comes from how a glance differs from the one before it, or from the containers' own
//! status text the first time.
//!
//! Nothing here starts an engine. Docker Engine in a WSL distro that isn't in use is asked only
//! while its distro runs, since `wsl -d` would start it: `wsl --list --running` is read before each
//! glance at a running distro, and a stopped one is believed for 30 seconds. The engine in use keeps
//! its distro running, so its distro is asked about only when it doesn't answer. An engine Resource
//! saver rests isn't asked; anything detection doesn't call ready isn't asked. A remote engine that
//! isn't in use is read through its own API over a `dial-stdio` connection kept while glances go on
//! (`remote::reads`), so a glance every 10 seconds doesn't sign in to the host each time; what the
//! API doesn't read, its disk, runs on the host over SSH, as everything does when the API doesn't
//! answer. None of it uses the endpoint Quayside opens for the engine in use.

pub mod commands;
#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    engine::{
        self, Backend, cli,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, ContainerStats, EngineKind, Health, Image},
        remote::{self, RemoteEngine, forward::Upstream, ssh},
    },
    locks::LockExt,
};

/// How long a disk measurement stands before a glance measures again.
const DISK_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a detection of an engine that isn't in use stands, so glances don't detect it each time.
const DETECTED_FOR: Duration = Duration::from_secs(60);
/// A glance older than this can't say when what changed since happened.
const FRESH_FOR_MS: u64 = 45_000;
/// The most containers a glance carries; the counts stay whole.
pub const MAX_CONTAINERS: usize = 2000;
/// The most tagged images one engine's search list carries.
pub const MAX_IMAGES: usize = 2000;
/// How long a remote engine gets to answer a glance, since ssh may wait on a host that's gone.
const REMOTE_LIMIT: Duration = Duration::from_secs(25);
/// How long a read of the running WSL distros says a distro is stopped.
const STOPPED_FOR: Duration = Duration::from_secs(30);
/// How long it says a distro runs: under the 8 seconds WSL leaves an idle distro running.
const RUNNING_FOR: Duration = Duration::from_secs(5);

// ───────────── What a glance is for ─────────────

/// The engine a glance is for: one on this computer, by kind, or a remote engine, by id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Here(EngineKind),
    Remote(String),
}

impl Target {
    /// From a command's arguments: exactly one of an engine kind and a remote engine's id.
    pub fn from_args(engine: Option<EngineKind>, remote: Option<String>) -> EngineResult<Target> {
        match (engine, remote) {
            (Some(kind), None) => Ok(Target::Here(kind)),
            (None, Some(id)) if valid_id(&id) => Ok(Target::Remote(id)),
            (None, Some(_)) => Err(EngineError::InvalidInput("That isn't a remote engine's id.".into())),
            _ => Err(EngineError::InvalidInput("Name one engine: an engine on this computer, or a remote engine.".into())),
        }
    }

    fn key(&self) -> String {
        match self {
            Target::Here(kind) => format!("here:{kind:?}"),
            Target::Remote(id) => format!("remote:{id}"),
        }
    }

    /// The engine's name, as the switcher shows it.
    pub fn name(&self) -> String {
        match self {
            Target::Here(kind) => kind.display_name().to_string(),
            Target::Remote(id) => remote::get(id).map_or_else(|| "The remote engine".to_string(), |e| e.name),
        }
    }
}

/// Remote engines' ids are eight hex digits (`remote::new_id`).
pub fn valid_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// ───────────── A glance ─────────────

/// Whether the engine was asked.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reach {
    /// It answered: the lists are what it has now.
    Answered,
    /// It's stopped, so Quayside didn't ask it; `why` says what's stopped.
    Stopped,
    /// Resource saver rests it, and asking would wake it.
    Resting,
}

/// A container as the Engines page shows it: enough to count, find, move and say what changed.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: ContainerState,
    pub health: Option<Health>,
    /// Its Compose app, from the engine's labels.
    pub app: Option<String>,
    pub status: String,
}

/// What happened to a container.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Happened {
    Created,
    Started,
    Stopped,
    Paused,
    Restarting,
    Removed,
}

/// The latest change Quayside knows of on an engine.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// The container it happened to.
    pub name: String,
    pub what: Happened,
    pub at_ms: u64,
    /// Read from the container's status, such as "Up 3 hours", so it's as exact as the engine rounds.
    pub about: bool,
    /// How it exited, for a container that stopped or is restarting.
    pub exit_code: Option<i64>,
    /// Other changes the same glance saw.
    pub more: usize,
}

/// Where a disk measurement comes from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DiskSource {
    /// The engine's data on this computer's drive: its WSL distro, machine or session disks.
    Drive,
    /// What the engine counts for its images, containers, volumes and build cache (`system df`).
    Engine,
}

/// How much room an engine takes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub bytes: u64,
    pub source: DiskSource,
    /// What holds it, such as "WSL distro Ubuntu-24.04".
    pub detail: Option<String>,
    pub at_ms: u64,
}

/// One engine at a glance.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Glance {
    pub reach: Reach,
    /// Why it wasn't asked, when it wasn't.
    pub why: Option<String>,
    pub at_ms: u64,
    pub took_ms: u64,
    /// Its containers, Quayside's short-lived helpers left out, up to `MAX_CONTAINERS`.
    pub containers: Vec<Item>,
    pub running: usize,
    pub total: usize,
    /// The CPU its running containers use, added up as `stats` reads each one: 100 is one CPU.
    pub cpu_percent: Option<f64>,
    /// The memory its running containers use.
    pub memory_bytes: Option<u64>,
    pub disk: Option<Disk>,
    /// A disk measurement is under way.
    pub measuring: bool,
    pub last: Option<Change>,
    /// What this glance couldn't read, such as stats, without failing it.
    pub problem: Option<String>,
}

impl Glance {
    fn not_asked(reach: Reach, why: String, started: Instant) -> Glance {
        Glance {
            reach,
            why: Some(why),
            at_ms: now_ms(),
            took_ms: elapsed_ms(started),
            containers: Vec::new(),
            running: 0,
            total: 0,
            cpu_percent: None,
            memory_bytes: None,
            disk: None,
            measuring: false,
            last: None,
            problem: None,
        }
    }
}

fn now_ms() -> u64 {
    engine::build::now_ms()
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The containers a glance shows: everything but Quayside's own short-lived helpers.
pub fn items(list: &[Container]) -> Vec<Item> {
    list.iter()
        .filter(|c| !engine::volumes::is_helper(&c.name))
        .map(|c| Item {
            id: c.id.clone(),
            name: c.name.clone(),
            image: c.image.clone(),
            state: c.state,
            health: c.health,
            app: c.compose_project.clone(),
            status: c.status.clone(),
        })
        .collect()
}

/// What running containers use, added up: CPU as `stats` reads it (100 is one CPU), or none when
/// the engine gave no reading for any of them, and memory.
pub fn usage(stats: &[ContainerStats]) -> (Option<f64>, u64) {
    let readings: Vec<f64> = stats.iter().filter_map(|s| s.cpu_percent).filter(|c| c.is_finite() && *c >= 0.0).collect();
    let cpu = (!readings.is_empty()).then(|| readings.iter().sum::<f64>());
    (cpu, stats.iter().map(|s| s.memory_used_bytes).fold(0u64, u64::saturating_add))
}

// ───────────── What changed ─────────────

/// Seconds in a Docker or Podman duration: "3 hours", "About a minute", "Less than a second".
pub fn duration_secs(text: &str) -> Option<u64> {
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "less than a second" => return Some(0),
        "about a minute" | "a minute" => return Some(60),
        "about an hour" | "an hour" => return Some(3600),
        _ => {}
    }
    let mut words = lower.split_whitespace();
    let count: u64 = words.next()?.parse().ok()?;
    let unit = words.next()?;
    if words.next().is_some() {
        return None;
    }
    let seconds: u64 = match unit.strip_suffix('s').unwrap_or(unit) {
        "second" => 1,
        "minute" => 60,
        "hour" => 3600,
        "day" => 86_400,
        "week" => 7 * 86_400,
        "month" => 30 * 86_400,
        "year" => 365 * 86_400,
        _ => return None,
    };
    count.checked_mul(seconds)
}

fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    head.eq_ignore_ascii_case(word).then(|| &text[word.len()..])
}

fn strip_last_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let at = text.len().checked_sub(word.len())?;
    let tail = text.get(at..)?;
    tail.eq_ignore_ascii_case(word).then(|| &text[..at])
}

/// What a container's status says happened to it last, how many seconds ago, and its exit code:
/// "Up 3 hours (healthy)" started, "Exited (137) 5 minutes ago" stopped with 137, "Restarting (1)
/// 2 seconds ago". A paused container's time is when it started, not when it paused, so it says
/// nothing.
pub fn from_status(status: &str) -> Option<(Happened, u64, Option<i64>)> {
    let status = status.trim();
    if let Some(rest) = strip_word(status, "up ") {
        if rest.to_ascii_lowercase().contains("(paused)") {
            return None;
        }
        let time = rest.split(" (").next().unwrap_or(rest);
        return Some((Happened::Started, duration_secs(time)?, None));
    }
    for (word, what) in [("exited", Happened::Stopped), ("restarting", Happened::Restarting)] {
        let Some(rest) = strip_word(status, word) else { continue };
        let rest = rest.trim_start();
        let (code, rest) = match rest.strip_prefix('(') {
            Some(inner) => {
                let (code, after) = inner.split_once(')')?;
                (code.trim().parse::<i64>().ok(), after)
            }
            None => (None, rest),
        };
        let rest = rest.trim();
        let time = strip_last_word(rest, "ago").unwrap_or(rest);
        return Some((what, duration_secs(time)?, code));
    }
    None
}

/// An exit code from a status like "Exited (137) 2 minutes ago".
fn exit_code(status: &str) -> Option<i64> {
    match from_status(status) {
        Some((Happened::Stopped | Happened::Restarting, _, code)) => code,
        _ => None,
    }
}

/// The latest change the containers' own status text tells of, for the first glance at an engine.
/// `created` has each container's creation time in Unix seconds, where the engine gave it.
pub fn latest_from_status(items: &[Item], created: &HashMap<String, i64>, now_ms: u64) -> Option<Change> {
    items
        .iter()
        .filter_map(|item| {
            if item.state == ContainerState::Created {
                let at = created.get(&item.id).and_then(|s| u64::try_from(*s).ok())?.saturating_mul(1000);
                return Some((item, Happened::Created, at.min(now_ms), None));
            }
            let (what, secs, code) = from_status(&item.status)?;
            Some((item, what, now_ms.saturating_sub(secs.saturating_mul(1000)), code))
        })
        .max_by(|a, b| a.2.cmp(&b.2).then_with(|| b.0.name.cmp(&a.0.name)))
        .map(|(item, what, at_ms, exit_code)| Change { name: item.name.clone(), what, at_ms, about: true, exit_code, more: 0 })
}

/// Each container's name and state, by ID, as the last glance saw it.
pub type Seen = HashMap<String, (String, ContainerState)>;

pub fn seen(items: &[Item]) -> Seen {
    items.iter().map(|i| (i.id.clone(), (i.name.clone(), i.state))).collect()
}

/// What changed between two glances, most telling first: a container that stopped with an error,
/// one restarting, stopped, removed, started, created, then paused.
pub fn diff(before: &Seen, now: &[Item]) -> Vec<(String, Happened, Option<i64>)> {
    let mut changes = Vec::new();
    for item in now {
        let became = match before.get(&item.id) {
            None if item.state == ContainerState::Running => Some(Happened::Started),
            None => Some(Happened::Created),
            Some((_, was)) if *was == item.state => None,
            Some(_) => match item.state {
                ContainerState::Running => Some(Happened::Started),
                ContainerState::Exited | ContainerState::Dead => Some(Happened::Stopped),
                ContainerState::Paused => Some(Happened::Paused),
                ContainerState::Restarting => Some(Happened::Restarting),
                _ => None,
            },
        };
        if let Some(what) = became {
            let code = if matches!(what, Happened::Stopped | Happened::Restarting) { exit_code(&item.status) } else { None };
            changes.push((item.name.clone(), what, code));
        }
    }
    let ids: HashSet<&str> = now.iter().map(|i| i.id.as_str()).collect();
    for (id, (name, _)) in before {
        if !ids.contains(id.as_str()) {
            changes.push((name.clone(), Happened::Removed, None));
        }
    }
    let rank = |what: Happened, code: Option<i64>| match what {
        Happened::Stopped if code.is_some_and(|c| c != 0) => 0,
        Happened::Restarting => 1,
        Happened::Stopped => 2,
        Happened::Removed => 3,
        Happened::Started => 4,
        Happened::Created => 5,
        Happened::Paused => 6,
    };
    changes.sort_by(|a, b| rank(a.1, a.2).cmp(&rank(b.1, b.2)).then_with(|| a.0.cmp(&b.0)));
    changes
}

/// What Quayside remembers of an engine between glances.
#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub at_ms: u64,
    pub seen: Seen,
    pub last: Option<Change>,
}

/// The memory after a glance: changes since a recent glance are dated now, and with no recent
/// glance, the latest the containers' status tells of stands in, unless what was known is later.
pub fn next_memory(before: Option<&Memory>, items: &[Item], created: &HashMap<String, i64>, now_ms: u64) -> Memory {
    let recent = before.filter(|m| now_ms.saturating_sub(m.at_ms) <= FRESH_FOR_MS);
    let last = match recent {
        Some(memory) => {
            let changes = diff(&memory.seen, items);
            match changes.first() {
                Some((name, what, exit_code)) => {
                    Some(Change { name: name.clone(), what: *what, at_ms: now_ms, about: false, exit_code: *exit_code, more: changes.len() - 1 })
                }
                None => memory.last.clone(),
            }
        }
        None => {
            let read = latest_from_status(items, created, now_ms);
            let known = before.and_then(|m| m.last.clone());
            match (read, known) {
                (Some(read), Some(known)) => Some(if known.at_ms > read.at_ms { known } else { read }),
                (read, known) => read.or(known),
            }
        }
    };
    Memory { at_ms: now_ms, seen: seen(items), last }
}

static MEMORY: Mutex<Option<HashMap<String, Memory>>> = Mutex::new(None);

/// Whether the last glance at an engine saw a container running.
fn ran_last(key: &str) -> bool {
    MEMORY.lock_safe().as_ref().and_then(|m| m.get(key)).is_some_and(|m| m.seen.values().any(|(_, state)| *state == ContainerState::Running))
}

fn remember(key: &str, items: &[Item], created: &HashMap<String, i64>) -> Option<Change> {
    let mut guard = MEMORY.lock_safe();
    let memories = guard.get_or_insert_with(HashMap::new);
    let next = next_memory(memories.get(key), items, created, now_ms());
    let last = next.last.clone();
    memories.insert(key.to_string(), next);
    last
}

// ───────────── Disk ─────────────

struct Measured {
    disk: Option<Disk>,
    at: Option<Instant>,
    measuring: bool,
}

static DISKS: Mutex<Option<HashMap<String, Measured>>> = Mutex::new(None);

/// Whether to measure now: never measured, or longer ago than `every`, and not measuring already.
pub fn disk_due(at: Option<Instant>, measuring: bool, now: Instant, every: Duration) -> bool {
    !measuring && at.is_none_or(|at| now.saturating_duration_since(at) >= every)
}

/// The engine's last disk measurement, starting another in the background when one is due.
fn disk_of(key: &str, backend: &Backend, local: bool) -> (Option<Disk>, bool) {
    let mut guard = DISKS.lock_safe();
    let disks = guard.get_or_insert_with(HashMap::new);
    let entry = disks.entry(key.to_string()).or_insert(Measured { disk: None, at: None, measuring: false });
    if disk_due(entry.at, entry.measuring, Instant::now(), DISK_EVERY) {
        entry.measuring = true;
        let (key, backend) = (key.to_string(), backend.clone());
        tauri::async_runtime::spawn(crate::telemetry::propagate(async move {
            let disk = measure(&backend, local).await;
            let mut guard = DISKS.lock_safe();
            if let Some(entry) = guard.get_or_insert_with(HashMap::new).get_mut(&key) {
                entry.disk = disk.or(entry.disk.take());
                entry.at = Some(Instant::now());
                entry.measuring = false;
            }
        }));
    }
    (entry.disk.clone(), entry.measuring)
}

/// What the engine takes: its data on this computer's drive where Quayside can read the size, as
/// Storage does, else what the engine counts for its images, containers, volumes and build cache.
async fn measure(backend: &Backend, local: bool) -> Option<Disk> {
    if local {
        let place = backend.data_location().await;
        if let Some(bytes) = place.size_bytes.filter(|b| *b > 0) {
            return Some(Disk { bytes, source: DiskSource::Drive, detail: Some(place.detail), at_ms: now_ms() });
        }
    }
    let usage = backend.disk_usage().await.ok()?;
    let sizes: Vec<u64> = usage.categories.iter().filter_map(|c| c.size_bytes).collect();
    (!sizes.is_empty()).then(|| Disk { bytes: sizes.iter().fold(0u64, |a, b| a.saturating_add(*b)), source: DiskSource::Engine, detail: None, at_ms: now_ms() })
}

// ───────────── Reaching an engine ─────────────

/// How a glance reaches the engine now, or why it won't ask it.
enum Reached {
    /// `in_use` is the engine in use on this computer, whose distro (if it has one) is asked about
    /// only when the engine doesn't answer.
    Backend {
        backend: Backend,
        local: bool,
        in_use: bool,
    },
    /// A remote engine that isn't in use, read through its own API over connections kept while
    /// glances go on (`remote::reads`); `backend` runs on the host what the API doesn't read.
    Api {
        api: Box<Api>,
        backend: Backend,
    },
    Stopped(String),
    Resting(String),
}

/// A remote engine that isn't in use, and the connections its glances go over.
struct Api {
    engine: RemoteEngine,
    upstream: Arc<Upstream>,
}

static DETECTED: Mutex<Option<HashMap<EngineKind, (Backend, Instant)>>> = Mutex::new(None);

fn detected(kind: EngineKind) -> Option<Backend> {
    DETECTED.lock_safe().as_ref().and_then(|m| m.get(&kind)).filter(|(_, at)| at.elapsed() < DETECTED_FOR).map(|(b, _)| b.clone())
}

fn forget(kind: EngineKind) {
    if let Some(map) = DETECTED.lock_safe().as_mut() {
        map.remove(&kind);
    }
}

/// An engine on this computer that isn't in use: its backend when detection calls it ready, kept
/// for a minute, else why not.
async fn here(kind: EngineKind) -> Result<Backend, String> {
    if let Some(backend) = detected(kind) {
        return Ok(backend);
    }
    let detection = engine::detect(kind).await;
    if !detection.state.is_ready() {
        return Err(detection.state.summary());
    }
    let backend = detection.backend().ok_or_else(|| "It isn't installed.".to_string())?;
    DETECTED.lock_safe().get_or_insert_with(HashMap::new).insert(kind, (backend.clone(), Instant::now()));
    Ok(backend)
}

/// Why Docker Engine in a WSL distro won't be asked: its distro isn't running, and `wsl -d` would
/// start it. None for an engine reached any other way. Unless `fresh`, a recent read of the running
/// distros answers (`running_answer`).
async fn distro_stopped(backend: &Backend, fresh: bool) -> Option<String> {
    let distro = engine::wsl::distro_of(&backend.prefix)?;
    let stopped = || format!("Its WSL distro, {distro}, is stopped.");
    if !fresh && let Some(running) = running_answer(RUNNING.lock_safe().as_ref(), distro, Instant::now()) {
        return (!running).then(stopped);
    }
    let Some(wsl) = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]) else {
        return Some("WSL isn't available, so Quayside can't reach its distro.".into());
    };
    match cli::capture(&wsl, &engine::strings(&["--list", "--running", "--quiet"]), Duration::from_secs(15)).await {
        // With nothing running, wsl.exe prints a sentence, and fails, instead of names.
        Ok(out) => {
            let running = if out.success { engine::docker::parse_wsl_names(&out.stdout) } else { Vec::new() };
            let here = running.iter().any(|name| name.eq_ignore_ascii_case(distro));
            *RUNNING.lock_safe() = Some((Instant::now(), running));
            (!here).then(stopped)
        }
        Err(e) => Some(format!("Quayside couldn't tell whether {distro} runs: {e}")),
    }
}

/// The last `wsl --list --running`, and when it was read.
static RUNNING: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

/// What a read of the running distros says of `distro` while it stands: that it's stopped, for
/// `STOPPED_FOR`, or that it runs, for `RUNNING_FOR`, which is shorter than WSL takes to stop an
/// idle distro, since asking one that has stopped would start it again.
pub fn running_answer(read: Option<&(Instant, Vec<String>)>, distro: &str, now: Instant) -> Option<bool> {
    let (at, running) = read?;
    let runs = running.iter().any(|name| name.eq_ignore_ascii_case(distro));
    let stands = if runs { RUNNING_FOR } else { STOPPED_FOR };
    (now.saturating_duration_since(*at) < stands).then_some(runs)
}

/// A remote engine that isn't in use, reached the way the switcher checks it: its commands run on
/// the host over SSH, without the endpoint Quayside opens for the engine in use.
pub fn by_ssh(engine: &RemoteEngine, data_dir: &Path) -> EngineResult<Backend> {
    let client =
        ssh::client().ok_or_else(|| EngineError::NotReady { engine: engine.name.clone(), detail: "There's no SSH client on this computer.".into() })?;
    if let Some(key) = engine.key().filter(|k| !k.is_file()) {
        return Err(EngineError::InvalidInput(format!("The key file {} is gone. Edit {} to choose another.", key.display(), engine.name)));
    }
    let target = remote::commands::checked_of(engine).target(client, data_dir);
    let prefix = target.command(ssh::Mode::Normal, &[engine.kind.program().to_string()], false);
    Ok(Backend { kind: engine.kind.engine(), exe: target.ssh, prefix })
}

async fn reach(active: Option<&Backend>, data_dir: &Path, target: &Target) -> EngineResult<Reached> {
    match target {
        Target::Here(kind) => {
            if !engine::shown_here().any(|k| k == *kind) {
                return Err(EngineError::Unsupported(format!("{} doesn't run on this computer.", kind.display_name())));
            }
            if *kind == EngineKind::WindowsContainers {
                engine::windows::check_on()?;
            }
            let in_use = active.filter(|b| b.kind == *kind && b.remote().is_none()).cloned();
            if in_use.is_some() && crate::saver::resting(*kind) {
                return Ok(Reached::Resting(format!("Resource saver rests {} while it's idle, and asking would wake it.", kind.display_name())));
            }
            // The engine in use keeps its distro running (`engine::wsl::keep_alive`) and the window
            // reads it all the time, so its distro is asked about only when it doesn't answer.
            let (backend, is_in_use) = match in_use {
                Some(backend) => (backend, true),
                None => match here(*kind).await {
                    Ok(backend) => (backend, false),
                    Err(why) => return Ok(Reached::Stopped(why)),
                },
            };
            if !is_in_use && let Some(why) = distro_stopped(&backend, false).await {
                forget(*kind);
                return Ok(Reached::Stopped(why));
            }
            Ok(Reached::Backend { backend, local: true, in_use: is_in_use })
        }
        Target::Remote(id) => {
            let engine = remote::get(id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
            if let Some(backend) = active.filter(|b| b.remote().is_some_and(|r| r.id == *id)) {
                return Ok(Reached::Backend { backend: backend.clone(), local: false, in_use: true });
            }
            let backend = by_ssh(&engine, data_dir)?;
            match remote::reads::glance_upstream(&engine, data_dir)? {
                Some(upstream) => Ok(Reached::Api { api: Box::new(Api { engine, upstream }), backend }),
                None => Ok(Reached::Backend { backend, local: false, in_use: false }),
            }
        }
    }
}

/// A remote engine gets `REMOTE_LIMIT` to answer; engines on this computer have the CLI's own timeouts.
async fn limited<T>(target: &Target, fut: impl std::future::Future<Output = EngineResult<T>>) -> EngineResult<T> {
    match target {
        Target::Remote(_) => tokio::time::timeout(REMOTE_LIMIT, fut).await.unwrap_or(Err(EngineError::Timeout(REMOTE_LIMIT.as_secs()))),
        Target::Here(_) => fut.await,
    }
}

/// A glance's containers: through a remote engine's API when it has one, else from the backend,
/// as also when the API doesn't answer.
async fn listed(backend: &Backend, api: Option<&Api>) -> EngineResult<Vec<Container>> {
    if let Some(api) = api {
        match remote::reads::glance_containers(&api.engine, &api.upstream).await {
            Ok(list) => return Ok(list),
            Err(remote::reads::ApiError::Engine(e)) => return Err(e),
            Err(remote::reads::ApiError::Unreachable(_)) => {}
        }
    }
    backend.containers().await
}

/// What a glance's running containers use, read the same way as its list.
async fn used(backend: &Backend, api: Option<&Api>, running: &[&Container]) -> EngineResult<Vec<ContainerStats>> {
    if let Some(api) = api {
        match remote::reads::glance_stats(&api.engine, &api.upstream, running).await {
            Ok(stats) => return Ok(stats),
            Err(remote::reads::ApiError::Engine(e)) => return Err(e),
            Err(remote::reads::ApiError::Unreachable(_)) => {}
        }
    }
    backend.stats().await
}

/// One engine at a glance: its containers, what the running ones use, the room it takes and its
/// last change. `active` is the engine in use, whose own backend a glance at it uses.
pub fn glance<'a>(active: Option<&'a Backend>, data_dir: &'a Path, target: &'a Target) -> impl std::future::Future<Output = EngineResult<Glance>> + 'a {
    crate::telemetry::work("overview.glance", target.name(), glance_now(active, data_dir, target))
}

async fn glance_now(active: Option<&Backend>, data_dir: &Path, target: &Target) -> EngineResult<Glance> {
    let started = Instant::now();
    let (backend, local, in_use, api) = match reach(active, data_dir, target).await? {
        Reached::Stopped(why) => return Ok(Glance::not_asked(Reach::Stopped, why, started)),
        Reached::Resting(why) => return Ok(Glance::not_asked(Reach::Resting, why, started)),
        Reached::Backend { backend, local, in_use } => (backend, local, in_use, None),
        Reached::Api { api, backend } => (backend, false, false, Some(*api)),
    };
    let key = target.key();
    // Stats is the slow call, since it samples CPU over about a second, so while containers run
    // it's read beside the list rather than after it. An engine that ran nothing last time is
    // listed first, and asked for stats only when something runs now. Through an engine's API
    // both are quick, and Docker's readings need the list first.
    let (list, early) = if ran_last(&key) && api.is_none() {
        let (list, stats) = tokio::join!(limited(target, backend.containers()), limited(target, backend.stats()));
        (list, Some(stats))
    } else {
        (limited(target, listed(&backend, api.as_ref())).await, None)
    };
    let list = match list {
        Ok(list) => list,
        Err(e) => {
            if let Target::Here(kind) = target {
                forget(*kind);
            }
            // The engine in use wasn't checked first: a stopped distro is why it didn't answer.
            if in_use && let Some(why) = distro_stopped(&backend, true).await {
                return Ok(Glance::not_asked(Reach::Stopped, why, started));
            }
            return Err(e);
        }
    };
    let all = items(&list);
    let running = all.iter().filter(|i| i.state == ContainerState::Running).count();
    let (cpu_percent, memory_bytes, problem) = if running == 0 {
        (Some(0.0), Some(0), None)
    } else {
        let stats = match early {
            Some(stats) => stats,
            None => {
                let up: Vec<&Container> = list.iter().filter(|c| c.state == ContainerState::Running).collect();
                limited(target, used(&backend, api.as_ref(), &up)).await
            }
        };
        match stats {
            Ok(stats) => {
                let (cpu, memory) = usage(&stats);
                (cpu, Some(memory), None)
            }
            Err(e) => (None, None, Some(format!("Quayside couldn't read what its containers use: {e}"))),
        }
    };
    let created: HashMap<String, i64> = list.iter().filter_map(|c| c.created_at.map(|at| (c.id.clone(), at))).collect();
    let last = remember(&key, &all, &created);
    let (disk, measuring) = disk_of(&key, &backend, local);
    let total = all.len();
    let mut containers = all;
    containers.truncate(MAX_CONTAINERS);
    Ok(Glance {
        reach: Reach::Answered,
        why: None,
        at_ms: now_ms(),
        took_ms: elapsed_ms(started),
        containers,
        running,
        total,
        cpu_percent,
        memory_bytes,
        disk,
        measuring,
        last,
        problem,
    })
}

// ───────────── Images, for finding one ─────────────

/// A tagged image, as a search across engines shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tagged {
    /// Docker's spelling: `postgres:17`, not `docker.io/library/postgres:17`.
    pub reference: String,
    /// The first 12 characters of its ID.
    pub id: String,
    pub size_bytes: Option<u64>,
}

/// Docker's spelling of an image name, so the same image reads the same on every engine:
/// `docker.io/library/redis:8` is `redis:8`, and `docker.io/grafana/grafana:12` is `grafana/grafana:12`.
pub fn spelled(reference: &str) -> String {
    let r = reference.strip_prefix("docker.io/").unwrap_or(reference);
    r.strip_prefix("library/").unwrap_or(r).to_string()
}

/// Each tagged image once, by its spelled reference, sorted, up to `MAX_IMAGES`.
pub fn tagged(images: &[Image]) -> Vec<Tagged> {
    let named = |s: &Option<String>| s.as_deref().map(str::trim).filter(|v| !v.is_empty() && *v != "<none>").map(str::to_string);
    let mut list: Vec<Tagged> = images
        .iter()
        .filter_map(|i| {
            let repository = named(&i.repository)?;
            let reference = match named(&i.tag) {
                Some(tag) => format!("{repository}:{tag}"),
                None => repository,
            };
            Some(Tagged { reference: spelled(&reference), id: i.id.trim_start_matches("sha256:").chars().take(12).collect(), size_bytes: i.size_bytes })
        })
        .collect();
    list.sort_by(|a, b| a.reference.cmp(&b.reference));
    list.dedup_by(|a, b| a.reference == b.reference);
    list.truncate(MAX_IMAGES);
    list
}

/// One engine's tagged images, for a search. An engine that's stopped or resting isn't asked.
pub async fn images(active: Option<&Backend>, data_dir: &Path, target: &Target) -> EngineResult<Vec<Tagged>> {
    let name = target.name();
    let backend = match reach(active, data_dir, target).await? {
        Reached::Backend { backend, .. } | Reached::Api { backend, .. } => backend,
        Reached::Stopped(why) | Reached::Resting(why) => return Err(EngineError::NotReady { engine: name, detail: why }),
    };
    let list = limited(target, backend.images()).await?;
    Ok(tagged(&list))
}

// ───────────── Every engine, for agents ─────────────

/// One engine an overview covers, with how to glance at it, or why not.
#[derive(Clone, Debug)]
pub struct Listed {
    pub name: String,
    pub kind: EngineKind,
    /// `dev@build-box`, for an engine on another computer.
    pub host: Option<String>,
    pub in_use: bool,
    pub target: Option<Target>,
    /// Why it isn't glanced at, when it isn't.
    pub why: Option<String>,
}

/// Every engine: this computer's, ready or with the reason it isn't, then every remote engine.
pub async fn every(active: Option<&Backend>) -> Vec<Listed> {
    let active_here = active.filter(|b| b.remote().is_none()).map(|b| b.kind);
    let active_remote = active.and_then(Backend::remote).map(|r| r.id);
    let mut list: Vec<Listed> = engine::detect_here()
        .await
        .into_iter()
        .map(|d| {
            let ready = d.state.is_ready() || active_here == Some(d.kind);
            Listed {
                name: d.kind.display_name().to_string(),
                kind: d.kind,
                host: None,
                in_use: active_here == Some(d.kind),
                target: ready.then_some(Target::Here(d.kind)),
                why: (!ready).then(|| d.state.summary()),
            }
        })
        .collect();
    list.extend(remote::list().into_iter().map(|e| Listed {
        in_use: active_remote.as_deref() == Some(e.id.as_str()),
        host: Some(e.label()),
        kind: e.kind.engine(),
        name: e.name,
        target: Some(Target::Remote(e.id)),
        why: None,
    }));
    list
}

/// Words for a last change, for agents: "shop-db-1 stopped with exit code 137, about 4 minutes ago".
pub fn change_text(change: &Change, now_ms: u64) -> String {
    let what = match (change.what, change.exit_code) {
        (Happened::Stopped, Some(code)) if code != 0 => format!("stopped with exit code {code}"),
        (Happened::Created, _) => "was created".into(),
        (Happened::Started, _) => "started".into(),
        (Happened::Stopped, _) => "stopped".into(),
        (Happened::Paused, _) => "was paused".into(),
        (Happened::Restarting, _) => "is restarting".into(),
        (Happened::Removed, _) => "was removed".into(),
    };
    let ago = now_ms.saturating_sub(change.at_ms) / 1000;
    let when = match ago {
        0..60 => "just now".to_string(),
        60..3600 => format!("{}{} ago", if change.about { "about " } else { "" }, plural(ago / 60, "minute")),
        3600..86_400 => format!("{}{} ago", if change.about { "about " } else { "" }, plural(ago / 3600, "hour")),
        _ => format!("{}{} ago", if change.about { "about " } else { "" }, plural(ago / 86_400, "day")),
    };
    let more = match change.more {
        0 => String::new(),
        1 => " (and 1 more change)".into(),
        n => format!(" (and {n} more changes)"),
    };
    format!("{} {what}, {when}{more}", change.name)
}

fn plural(n: u64, unit: &str) -> String {
    if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") }
}
