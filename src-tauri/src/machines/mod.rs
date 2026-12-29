//! Linux machines and snapshots (docs/specs/w3-linux-machines.md, website/content/docs/machines.md).
//!
//! The Machines page lists the Linux machines on this computer and what Quayside can do with each:
//!
//! - `wsl`: WSL distros on Windows, from WSL's registry entries (`wsldoctor::inventory`, the same
//!   read Storage makes) and one `wsl --list --running`. Quayside creates them from pinned root
//!   file systems (`catalog`, `download`), starts, stops, duplicates and deletes them, opens a
//!   terminal or their files, and keeps snapshots of them (`snapshots`): `wsl --export` streamed
//!   through zstd into Quayside's data folder, restored as a new distro or in place.
//! - `podman`: Podman machines, started and stopped.
//! - `lima`: Lima instances on macOS and Linux, when `limactl` is there, with Lima's own snapshots
//!   on QEMU instances.
//! - `apple`: Apple's container machines (`container machine`) on a Mac.
//!
//! Every change is behind the `linux-machines` Labs flag, checked here, in MCP and in the CLI.
//! Distros and machines other programs run for themselves (Docker Desktop's, Quayside's Kubernetes
//! cluster) are listed with their actions off and the reason. A distro or machine Resource saver
//! stopped reads Resting, and Start wakes it through the saver.
//!
//! Nothing here polls or runs in the background: the page asks when it opens, every 15 seconds
//! while it shows, and after each change, which also sends `machines://changed`.

pub mod apple;
pub mod catalog;
pub mod download;
pub mod lima;
#[cfg(all(test, windows))]
mod live;
pub mod podman;
pub mod snapshots;
#[cfg(test)]
mod tests;
pub mod wsl;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    features::{self, FeatureId},
    locks::LockExt,
    saver::{Phase, RestingMachine},
    state::AppState,
    wsldoctor::{Ability, inventory::Known},
};

/// Sent after any change to a machine or its snapshots, so the page and Settings read again.
pub const EVENT: &str = "machines://changed";
/// Where Quayside keeps what it made and its snapshots' records.
pub const FILE: &str = "machines.json";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Wsl,
    Podman,
    Lima,
    Apple,
}

impl Provider {
    #[cfg(test)]
    pub const ALL: [Provider; 4] = [Provider::Wsl, Provider::Podman, Provider::Lima, Provider::Apple];

    pub fn id(self) -> &'static str {
        match self {
            Provider::Wsl => "wsl",
            Provider::Podman => "podman",
            Provider::Lima => "lima",
            Provider::Apple => "apple",
        }
    }

    /// What a machine of this kind is called: "WSL distro", "Lima instance".
    pub fn noun(self) -> &'static str {
        match self {
            Provider::Wsl => "WSL distro",
            Provider::Podman => "Podman machine",
            Provider::Lima => "Lima instance",
            Provider::Apple => "Apple container machine",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Wsl => "WSL distros",
            Provider::Podman => "Podman machines",
            Provider::Lima => "Lima instances",
            Provider::Apple => "Apple's container machines",
        }
    }
}

/// A machine's id across providers: `wsl/Ubuntu-24.04`.
pub fn machine_id(provider: Provider, name: &str) -> String {
    format!("{}/{name}", provider.id())
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MachineState {
    Running,
    Stopped,
    Starting,
    Stopping,
    /// Resource saver stopped it, and starts it again on demand.
    Resting,
    Waking,
    /// It can't start as it is: Lima's Broken, a WSL distro mid-install.
    Broken,
    Unknown,
}

/// Whose a machine is.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    /// Yours: Quayside may change it.
    You,
    /// Quayside's Kubernetes cluster.
    Kubernetes,
    /// Docker Desktop's own distro.
    DockerDesktop,
    /// Podman's machine, listed under WSL when Podman itself isn't installed.
    Podman,
    /// Another program's, such as Rancher Desktop's.
    Other,
}

/// What can be done with a machine, each with why not.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Abilities {
    pub start: Ability,
    pub stop: Ability,
    pub terminal: Ability,
    pub files: Ability,
    pub set_default: Ability,
    pub duplicate: Ability,
    pub delete: Ability,
    pub snapshot: Ability,
    pub restore: Ability,
}

impl Abilities {
    /// Every action refused, for the same reason.
    pub fn none(reason: &str) -> Abilities {
        let no = || Ability::no(reason);
        Abilities { start: no(), stop: no(), terminal: no(), files: no(), set_default: no(), duplicate: no(), delete: no(), snapshot: no(), restore: no() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSummary {
    pub count: u32,
    pub bytes: u64,
    pub last_ms: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    /// `wsl/Ubuntu-24.04`.
    pub id: String,
    pub provider: Provider,
    pub name: String,
    pub state: MachineState,
    pub default: bool,
    /// WSL's version, 1 or 2.
    pub version: Option<u8>,
    /// Which Linux it runs, when Quayside knows: "Ubuntu 24.04.1 LTS".
    pub os: Option<String>,
    pub arch: Option<String>,
    pub cpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    /// What its disk takes on the drive now.
    pub disk_bytes: Option<u64>,
    /// How large its disk may grow.
    pub disk_limit_bytes: Option<u64>,
    /// Its disk's folder, or Lima's instance folder.
    pub path: Option<String>,
    pub owner: Owner,
    /// The engine Quayside uses that runs in it.
    pub engine: Option<EngineKind>,
    /// Docker inside it reaches Quayside: Settings > WSL distros has it turned on.
    pub docker: bool,
    /// The user a terminal opens as, when Quayside knows.
    pub user: Option<String>,
    pub created_ms: Option<u64>,
    /// Quayside made it, from `image`.
    pub image: Option<String>,
    pub snapshots: SnapshotSummary,
    /// Something worth saying about its state: Lima's message, why it rests.
    pub note: Option<String>,
    pub can: Abilities,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub provider: Provider,
    pub label: &'static str,
    pub available: bool,
    /// Why it isn't here: "Lima runs on macOS and Linux".
    pub reason: Option<String>,
    pub version: Option<String>,
    /// Whether Quayside can make machines with it here.
    pub create: Ability,
    /// Whether its machines have snapshots at all.
    pub snapshots: Ability,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub providers: Vec<ProviderView>,
    pub machines: Vec<Machine>,
    /// Where snapshots are kept, and what they take together.
    pub snapshots_dir: String,
    pub snapshots_bytes: u64,
    /// The user a new WSL distro gets unless you say otherwise: this computer's account name.
    pub suggested_user: String,
    /// How long the look took.
    pub took_ms: u64,
}

// ───────────── Timelines ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Running,
    Pass,
    Fail,
    Skip,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    pub title: String,
    pub status: StepStatus,
    pub summary: String,
    pub elapsed_ms: Option<u64>,
}

/// Bytes moved so far, and how many there are when that's known.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub bytes: u64,
    pub total: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: StepStatus,
    pub summary: String,
}

/// A long change as it goes: its steps, the bytes the current one moves, then the verdict.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub action: String,
    pub provider: Provider,
    /// The machine it made or changed.
    pub machine: String,
    pub started_ms: u64,
    pub steps: Vec<Step>,
    pub transfer: Option<Transfer>,
    pub verdict: Option<Verdict>,
}

pub type Reporter<'a> = &'a (dyn Fn(&Report) + Sync);

/// Builds a report step by step and sends it at each change, and at most every 100 ms for bytes.
pub struct Timeline<'a> {
    report: Report,
    send: Reporter<'a>,
    started: Option<Instant>,
    sent_bytes: Instant,
}

const TICK: Duration = Duration::from_millis(100);

impl<'a> Timeline<'a> {
    pub fn new(action: &str, provider: Provider, machine: &str, steps: &[(&str, &str)], send: Reporter<'a>) -> Self {
        let report = Report {
            action: action.into(),
            provider,
            machine: machine.into(),
            started_ms: now_ms(),
            steps: steps
                .iter()
                .map(|(id, title)| Step { id: (*id).into(), title: (*title).into(), status: StepStatus::Pending, summary: String::new(), elapsed_ms: None })
                .collect(),
            transfer: None,
            verdict: None,
        };
        send(&report);
        Timeline { report, send, started: None, sent_bytes: Instant::now() }
    }

    fn step(&mut self, id: &str) -> Option<&mut Step> {
        self.report.steps.iter_mut().find(|s| s.id == id)
    }

    pub fn run(&mut self, id: &str) {
        self.started = Some(Instant::now());
        self.report.transfer = None;
        if let Some(s) = self.step(id) {
            s.status = StepStatus::Running;
        }
        (self.send)(&self.report);
    }

    fn finish(&mut self, id: &str, status: StepStatus, summary: impl Into<String>) {
        let elapsed = self.started.take().map(|s| s.elapsed().as_millis() as u64);
        self.report.transfer = None;
        if let Some(s) = self.step(id) {
            s.status = status;
            s.summary = summary.into();
            s.elapsed_ms = elapsed.or(s.elapsed_ms);
        }
        (self.send)(&self.report);
    }

    pub fn pass(&mut self, id: &str, summary: impl Into<String>) {
        self.finish(id, StepStatus::Pass, summary);
    }

    pub fn fail(&mut self, id: &str, summary: impl Into<String>) {
        self.finish(id, StepStatus::Fail, summary);
    }

    /// A step there was nothing to do for, and why.
    pub fn skip(&mut self, id: &str, summary: impl Into<String>) {
        self.finish(id, StepStatus::Skip, summary);
    }

    pub fn bytes(&mut self, bytes: u64, total: Option<u64>) {
        self.report.transfer = Some(Transfer { bytes, total });
        if self.sent_bytes.elapsed() >= TICK {
            self.sent_bytes = Instant::now();
            (self.send)(&self.report);
        }
    }

    /// The running step's latest line of output, sent at most every 100 ms.
    pub fn say(&mut self, id: &str, line: &str) {
        let line: String = line.trim().chars().filter(|c| !c.is_control()).take(200).collect();
        if line.is_empty() {
            return;
        }
        if let Some(s) = self.step(id) {
            s.summary = line;
        }
        if self.sent_bytes.elapsed() >= TICK {
            self.sent_bytes = Instant::now();
            (self.send)(&self.report);
        }
    }

    /// The running step, failed with the error, and the verdict saying so.
    pub fn failed(&mut self, error: &EngineError) -> Report {
        let running = self.report.steps.iter().find(|s| s.status == StepStatus::Running).map(|s| s.id.clone());
        let cancelled = matches!(error, EngineError::Cancelled);
        if let Some(id) = running {
            if cancelled {
                self.finish(&id, StepStatus::Skip, "Cancelled");
            } else {
                self.fail(&id, error.to_string());
            }
        }
        for s in self.report.steps.iter_mut().filter(|s| s.status == StepStatus::Pending) {
            s.status = StepStatus::Skip;
        }
        let summary = if cancelled { "Cancelled. Quayside undid what it had started.".to_string() } else { error.to_string() };
        self.verdict(if cancelled { StepStatus::Skip } else { StepStatus::Fail }, summary)
    }

    pub fn verdict(&mut self, status: StepStatus, summary: impl Into<String>) -> Report {
        for s in self.report.steps.iter_mut().filter(|s| s.status == StepStatus::Pending) {
            s.status = StepStatus::Skip;
        }
        self.report.transfer = None;
        self.report.verdict = Some(Verdict { status, summary: summary.into() });
        (self.send)(&self.report);
        self.report.clone()
    }
}

// ───────────── What a look needs ─────────────

/// What listing and changing machines needs from the rest of Quayside.
#[derive(Clone, Debug)]
pub struct Look {
    pub data_dir: PathBuf,
    pub wsl: Option<PathBuf>,
    pub podman: Option<PathBuf>,
    pub limactl: Option<PathBuf>,
    pub container: Option<PathBuf>,
    /// The distro Docker Engine runs in.
    pub known: Known,
    /// The engine in use.
    pub active: Option<EngineKind>,
    /// The Podman machine the engine in use reaches, when Quayside was told which.
    pub podman_machine: Option<String>,
    /// What Resource saver rests now.
    pub resting: Option<RestingMachine>,
}

impl Look {
    pub fn here(state: &AppState) -> Look {
        Look::with(state.data_dir(), state.active_backend().as_ref())
    }

    /// A look with Quayside's data folder and the engine in use, for MCP and the command line too.
    pub fn with(data_dir: PathBuf, backend: Option<&crate::engine::Backend>) -> Look {
        let wsl = crate::wsldoctor::Look::with(backend);
        let podman_machine = backend
            .filter(|b| b.kind == EngineKind::Podman)
            .and_then(|b| crate::saver::connection_of(&b.prefix).map(|c| c.trim_end_matches("-root").to_string()));
        Look {
            data_dir,
            wsl: if cfg!(windows) { wsl.wsl } else { None },
            podman: if crate::engine::PODMAN_NATIVE { None } else { podman::exe() },
            limactl: if cfg!(windows) { None } else { lima::exe() },
            container: if EngineKind::HERE.contains(&EngineKind::Apple) { crate::engine::apple::cli() } else { None },
            known: wsl.known,
            active: backend.map(|b| b.kind),
            podman_machine,
            resting: crate::saver::resting_machine(),
        }
    }

    /// Where Quayside keeps machines it made, snapshots and downloads.
    pub fn machines_dir(&self) -> PathBuf {
        crate::places::under(&self.data_dir, "machines")
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        crate::places::under(&self.data_dir, "snapshots")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        crate::places::under(&self.data_dir, "downloads").join("machines")
    }

    /// The saver's phase for this machine, when it rests it.
    pub fn rest_of(&self, engine: EngineKind, name: &str) -> Option<Phase> {
        self.resting.as_ref().filter(|r| r.engine == engine && r.machine.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(name))).map(|r| r.phase)
    }
}

/// A machine state for the saver's phase.
pub fn rested(phase: Phase) -> MachineState {
    match phase {
        Phase::Awake => MachineState::Running,
        Phase::Stopping => MachineState::Stopping,
        Phase::Resting => MachineState::Resting,
        Phase::Waking => MachineState::Waking,
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// Bytes as Quayside's window shows them: 1 GB is 1000 MB.
pub fn size_text(bytes: u64) -> String {
    crate::saver::bytes_text(bytes)
}

/// A machine name every provider accepts: letters, digits, dots, dashes and underscores, starting
/// with a letter or digit, at most 63 characters.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.len() <= 63
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !name.ends_with('.')
}

pub fn check_name(name: &str) -> EngineResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(EngineError::InvalidInput("Give the machine a name.".into()));
    }
    if !valid_name(name) {
        return Err(EngineError::InvalidInput(
            "Use letters, digits, dots, dashes and underscores, starting with a letter or digit, up to 63 characters.".into(),
        ));
    }
    Ok(name.to_string())
}

/// A Linux user name: lowercase letters, digits, dashes and underscores, starting with a letter
/// or underscore. Not root, which every distro has.
pub fn valid_user(user: &str) -> bool {
    let mut chars = user.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && user.len() <= 32
        && user.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && user != "root"
}

/// A user name from this computer's account name, for the create dialog: `Jane Doe` -> `janedoe`.
pub fn suggested_user() -> String {
    let raw = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default();
    let cleaned: String =
        raw.to_ascii_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_').take(32).collect();
    let cleaned = cleaned.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-').to_string();
    if valid_user(&cleaned) { cleaned } else { "dev".into() }
}

// ───────────── Listing ─────────────

/// Every machine here, with what each provider can do.
pub async fn overview(look: &Look) -> Overview {
    let started = Instant::now();
    let store = snapshots::Store::load(&look.data_dir);
    let (wsl, podman, lima, apple) = tokio::join!(wsl::list(look, &store), podman::list(look, &store), lima::list(look, &store), apple::list(look, &store));
    let mut providers = Vec::new();
    let mut machines = Vec::new();
    for (view, list) in [wsl, podman, lima, apple] {
        providers.push(view);
        machines.extend(list);
    }
    // Podman's machines on WSL are distros too; they're listed once, as Podman's.
    let podmans: HashSet<String> =
        machines.iter().filter(|m| m.provider == Provider::Podman).map(|m| podman::distro_name(&m.name).to_ascii_lowercase()).collect();
    machines.retain(|m| !(m.provider == Provider::Wsl && m.owner == Owner::Podman && podmans.contains(&m.name.to_ascii_lowercase())));
    let snapshots_dir = look.snapshots_dir();
    Overview {
        providers,
        machines,
        snapshots_dir: snapshots_dir.display().to_string(),
        snapshots_bytes: store.snapshots.iter().map(|s| s.bytes).sum(),
        suggested_user: suggested_user(),
        took_ms: started.elapsed().as_millis() as u64,
    }
}

/// One machine, read again.
pub async fn find(look: &Look, provider: Provider, name: &str) -> EngineResult<Machine> {
    let store = snapshots::Store::load(&look.data_dir);
    let list = match provider {
        Provider::Wsl => wsl::list(look, &store).await.1,
        Provider::Podman => podman::list(look, &store).await.1,
        Provider::Lima => lima::list(look, &store).await.1,
        Provider::Apple => apple::list(look, &store).await.1,
    };
    list.into_iter()
        .find(|m| m.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| EngineError::InvalidInput(format!("There's no {} called {}.", provider.noun(), shown(name))))
}

/// A name as an error message may show it.
pub fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// A machine by its id (`wsl/Ubuntu-24.04`) or, when only one has it, its name, for agents and
/// the command line.
pub fn resolve(machines: &[Machine], wanted: &str) -> EngineResult<Machine> {
    let wanted = wanted.trim();
    if let Some(m) = machines.iter().find(|m| m.id.eq_ignore_ascii_case(wanted)) {
        return Ok(m.clone());
    }
    let named: Vec<&Machine> = machines.iter().filter(|m| m.name.eq_ignore_ascii_case(wanted)).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(EngineError::InvalidInput(format!("There's no machine called {}.", shown(wanted)))),
        many => Err(EngineError::InvalidInput(format!(
            "More than one machine is called {}: say which, as {}.",
            shown(wanted),
            many.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(" or ")
        ))),
    }
}

/// Refuses an action `can` says no to.
pub fn allowed(ability: &Ability) -> EngineResult<()> {
    if ability.available { Ok(()) } else { Err(EngineError::Unsupported(ability.reason.clone().unwrap_or_else(|| "Quayside can't do that here.".into()))) }
}

// ───────────── One change at a time ─────────────

static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Holds a machine while a change runs on it; another change waits its turn by failing fast.
#[derive(Debug)]
pub struct Busy(String);

impl Busy {
    pub fn claim(provider: Provider, name: &str) -> EngineResult<Busy> {
        let id = machine_id(provider, &name.to_ascii_lowercase());
        let mut busy = BUSY.lock_safe();
        if !busy.get_or_insert_with(HashSet::new).insert(id.clone()) {
            return Err(EngineError::InvalidInput(format!("Quayside is already working on {}. Wait for it to finish.", shown(name))));
        }
        Ok(Busy(id))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(busy) = BUSY.lock_safe().as_mut() {
            busy.remove(&self.0);
        }
    }
}

// ───────────── Requests ─────────────

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Stop,
    SetDefault,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRequest {
    pub provider: Provider,
    /// A catalog id: `ubuntu-24.04`.
    pub image: String,
    pub name: String,
    /// The user to make, for WSL; none keeps root.
    #[serde(default)]
    pub user: Option<String>,
    /// A folder for a WSL distro's disk instead of Quayside's.
    #[serde(default)]
    pub location: Option<String>,
}

/// What creating a machine will do, before anything does.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CreatePlan {
    pub provider: Provider,
    pub name: String,
    pub image: String,
    pub title: String,
    pub location: Option<String>,
    pub user: Option<String>,
    /// What it downloads, when it isn't downloaded already.
    pub download_bytes: Option<u64>,
    pub source: String,
    pub sha256: Option<String>,
    pub steps: Vec<PlanStep>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub detail: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "mode", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum RestoreMode {
    /// A new machine from the snapshot, beside the one it came from.
    New { name: String },
    /// The machine's disk replaced by the snapshot, keeping a snapshot of what's there first.
    InPlace { keep_current: bool },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// How many snapshots of each machine to keep, unless a machine says otherwise; 0 keeps all.
    pub keep: u32,
    pub snapshots_dir: String,
    pub snapshots_bytes: u64,
    pub snapshots: u32,
}

pub const KEEP_CHOICES: [u32; 5] = [1, 3, 5, 10, 0];

// ───────────── Commands ─────────────

fn require_on() -> EngineResult<()> {
    if features::enabled(FeatureId::LinuxMachines) { Ok(()) } else { Err(EngineError::Unsupported(features::refusal(FeatureId::LinuxMachines))) }
}

/// Tells the window something changed, and Resource saver that Quayside was busy.
pub fn changed(app: &AppHandle) {
    let _ = app.emit(EVENT, ());
}

fn look(state: &AppState) -> Look {
    Look::here(state)
}

/// Runs a long change as a job the Activity panel can cancel, sending its report as it goes.
async fn job<F, Fut>(state: &AppState, job_id: &str, on_report: Channel<Report>, work: F) -> EngineResult<Report>
where
    F: FnOnce(CancellationToken, Arc<dyn Fn(&Report) + Send + Sync>) -> Fut,
    Fut: std::future::Future<Output = EngineResult<Report>>,
{
    let token = state.start_job(job_id)?;
    let send: Arc<dyn Fn(&Report) + Send + Sync> = Arc::new(move |r: &Report| drop(on_report.send(r.clone())));
    let result = work(token, send).await;
    state.finish_job(job_id);
    result
}

#[crate::telemetry::command]
pub async fn machines_list(state: State<'_, AppState>) -> EngineResult<Overview> {
    require_on()?;
    let look = look(&state);
    Ok(crate::telemetry::step("machines.list", "Read every Linux machine", overview(&look)).await)
}

#[crate::telemetry::command]
pub fn machine_images(state: State<'_, AppState>, provider: Provider) -> EngineResult<Vec<catalog::Image>> {
    require_on()?;
    let look = look(&state);
    let dir = look.downloads_dir();
    Ok(catalog::images(provider, catalog::arch(), &|p| download::cached(&dir, p)))
}

#[crate::telemetry::command]
pub async fn machine_create_plan(state: State<'_, AppState>, request: CreateRequest) -> EngineResult<CreatePlan> {
    require_on()?;
    let look = look(&state);
    create_plan(&look, &request).await
}

pub async fn create_plan(look: &Look, request: &CreateRequest) -> EngineResult<CreatePlan> {
    match request.provider {
        Provider::Wsl => wsl::create_plan(look, request).await,
        Provider::Lima => lima::create_plan(look, request).await,
        Provider::Apple => apple::create_plan(look, request).await,
        Provider::Podman => Err(EngineError::Unsupported(podman::NO_CREATE.into())),
    }
}

#[crate::telemetry::command]
pub async fn machine_create(
    app: AppHandle,
    state: State<'_, AppState>,
    request: CreateRequest,
    job_id: String,
    on_report: Channel<Report>,
) -> EngineResult<Report> {
    require_on()?;
    let look = look(&state);
    let plan = create_plan(&look, &request).await?;
    let id = machine_id(request.provider, &plan.name);
    let _busy = Busy::claim(request.provider, &plan.name)?;
    let result = job(&state, &job_id, on_report, |token, send| async move {
        match request.provider {
            Provider::Wsl => wsl::create(&look, &plan, &token, &*send).await,
            Provider::Lima => lima::create(&look, &plan, &token, &*send).await,
            Provider::Apple => apple::create(&look, &plan, &token, &*send).await,
            Provider::Podman => Err(EngineError::Unsupported(podman::NO_CREATE.into())),
        }
    })
    .await;
    crate::telemetry::outcome("machine.created", format_args!("Create {id}"), &[("quayside.machine", id.clone())], &result);
    changed(&app);
    result
}

/// Starts, stops or makes a machine the default, and returns the page as it is after.
pub async fn act(look: &Look, provider: Provider, name: &str, action: Action) -> EngineResult<Machine> {
    let machine = find(look, provider, name).await?;
    let _busy = Busy::claim(provider, &machine.name)?;
    match action {
        Action::Start => allowed(&machine.can.start)?,
        Action::Stop => allowed(&machine.can.stop)?,
        Action::SetDefault => allowed(&machine.can.set_default)?,
    }
    // A machine Resource saver rests wakes through it, so the saver knows it's awake.
    if action == Action::Start
        && matches!(machine.state, MachineState::Resting | MachineState::Waking | MachineState::Stopping)
        && let Some(engine) = machine.engine.or(look.resting.as_ref().map(|r| r.engine))
    {
        crate::saver::commands::wake(engine, crate::saver::Waker::Quayside).await?;
        return find(look, provider, name).await;
    }
    match provider {
        Provider::Wsl => wsl::act(look, &machine, action).await?,
        Provider::Podman => podman::act(look, &machine, action).await?,
        Provider::Lima => lima::act(look, &machine, action).await?,
        Provider::Apple => apple::act(look, &machine, action).await?,
    }
    find(look, provider, name).await
}

#[crate::telemetry::command]
pub async fn machine_action(app: AppHandle, state: State<'_, AppState>, provider: Provider, name: String, action: Action) -> EngineResult<Machine> {
    require_on()?;
    let look = look(&state);
    let result = act(&look, provider, &name, action).await;
    crate::telemetry::outcome("machine.action", format_args!("{action:?} {}", shown(&name)), &[("quayside.machine", machine_id(provider, &name))], &result);
    changed(&app);
    result
}

/// The program and arguments that open a shell in a machine.
pub fn shell(look: &Look, machine: &Machine) -> EngineResult<(PathBuf, Vec<String>)> {
    allowed(&machine.can.terminal)?;
    match machine.provider {
        Provider::Wsl => wsl::shell(look, &machine.name),
        Provider::Podman => podman::shell(look, &machine.name),
        Provider::Lima => lima::shell(look, &machine.name),
        Provider::Apple => apple::shell(look, &machine.name),
    }
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn machine_terminal_open(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<crate::terminal::TerminalEvent>,
) -> EngineResult<()> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    let (exe, args) = shell(&look, &machine)?;
    let terminals = app.state::<crate::terminal::Terminals>();
    crate::terminal::open_session(app.clone(), &terminals, &exe, &args, session_id, cols, rows, on_event, || {})
}

/// Where a machine's files are, for the file manager.
pub fn files_path(machine: &Machine) -> EngineResult<String> {
    allowed(&machine.can.files)?;
    match machine.provider {
        Provider::Wsl => Ok(wsl::files_path(&machine.name)),
        _ => Err(EngineError::Unsupported("Quayside opens the files of WSL distros only.".into())),
    }
}

#[crate::telemetry::command]
pub async fn machine_files(app: AppHandle, state: State<'_, AppState>, provider: Provider, name: String) -> EngineResult<String> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    let path = files_path(&machine)?;
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_path(&path, None::<&str>).map_err(|e| EngineError::Io(format!("Quayside couldn't open {path}: {e}")))?;
    Ok(path)
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn machine_duplicate(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    to: String,
    stop: bool,
    job_id: String,
    on_report: Channel<Report>,
) -> EngineResult<Report> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    allowed(&machine.can.duplicate)?;
    let to = check_name(&to)?;
    let _busy = Busy::claim(provider, &machine.name)?;
    let _busy_to = Busy::claim(provider, &to)?;
    let result = job(&state, &job_id, on_report, |token, send| async move {
        match provider {
            Provider::Wsl => wsl::duplicate(&look, &machine, &to, stop, &token, &*send).await,
            Provider::Lima => lima::duplicate(&look, &machine, &to, &token, &*send).await,
            _ => Err(EngineError::Unsupported(machine.can.duplicate.reason.clone().unwrap_or_default())),
        }
    })
    .await;
    crate::telemetry::outcome("machine.duplicated", format_args!("Duplicate {}", shown(&name)), &[("quayside.machine", machine_id(provider, &name))], &result);
    changed(&app);
    result
}

/// Deletes a machine and its disk, and its snapshots when asked.
pub async fn delete(look: &Look, provider: Provider, name: &str, with_snapshots: bool) -> EngineResult<()> {
    let machine = find(look, provider, name).await?;
    allowed(&machine.can.delete)?;
    let _busy = Busy::claim(provider, &machine.name)?;
    match provider {
        Provider::Wsl => wsl::delete(look, &machine).await?,
        Provider::Lima => lima::delete(look, &machine).await?,
        Provider::Apple => apple::delete(look, &machine).await?,
        Provider::Podman => return Err(EngineError::Unsupported(podman::NO_CREATE.into())),
    }
    let mut store = snapshots::Store::load(&look.data_dir);
    store.made.remove(&machine.id);
    if with_snapshots {
        for s in store.snapshots.iter().filter(|s| s.machine == machine.id) {
            snapshots::remove_file(&look.snapshots_dir(), s);
        }
        store.snapshots.retain(|s| s.machine != machine.id);
        store.keep.remove(&machine.id);
    }
    store.save(&look.data_dir)
}

#[crate::telemetry::command]
pub async fn machine_delete(app: AppHandle, state: State<'_, AppState>, provider: Provider, name: String, snapshots: bool) -> EngineResult<Overview> {
    require_on()?;
    let look = look(&state);
    let result = delete(&look, provider, &name, snapshots).await;
    crate::telemetry::outcome("machine.deleted", format_args!("Delete {}", shown(&name)), &[("quayside.machine", machine_id(provider, &name))], &result);
    changed(&app);
    result?;
    Ok(overview(&look).await)
}

#[crate::telemetry::command]
pub async fn machine_snapshots(state: State<'_, AppState>, provider: Provider, name: String) -> EngineResult<snapshots::SnapshotList> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    snapshots::list(&look, &machine).await
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn machine_snapshot_take(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    note: Option<String>,
    stop: bool,
    job_id: String,
    on_report: Channel<Report>,
) -> EngineResult<Report> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    allowed(&machine.can.snapshot)?;
    let note = snapshots::check_note(note)?;
    let _busy = Busy::claim(provider, &machine.name)?;
    let result =
        job(
            &state,
            &job_id,
            on_report,
            |token, send| async move { snapshots::take(&look, &machine, note, stop, snapshots::Reason::You, &token, &*send).await },
        )
        .await;
    crate::telemetry::outcome("machine.snapshot", format_args!("Snapshot {}", shown(&name)), &[("quayside.machine", machine_id(provider, &name))], &result);
    changed(&app);
    result
}

#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn machine_snapshot_restore(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    snapshot: String,
    mode: RestoreMode,
    job_id: String,
    on_report: Channel<Report>,
) -> EngineResult<Report> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    allowed(&machine.can.restore)?;
    let _busy = Busy::claim(provider, &machine.name)?;
    let result = job(&state, &job_id, on_report, |token, send| async move { snapshots::restore(&look, &machine, &snapshot, mode, &token, &*send).await }).await;
    crate::telemetry::outcome("machine.restored", format_args!("Restore {}", shown(&name)), &[("quayside.machine", machine_id(provider, &name))], &result);
    changed(&app);
    result
}

#[crate::telemetry::command]
pub async fn machine_snapshot_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    snapshot: String,
) -> EngineResult<snapshots::SnapshotList> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    let result = snapshots::remove(&look, &machine, &snapshot).await;
    crate::telemetry::outcome(
        "machine.snapshot.removed",
        format_args!("Remove a snapshot of {}", shown(&name)),
        &[("quayside.machine", machine.id.clone())],
        &result,
    );
    changed(&app);
    result?;
    snapshots::list(&look, &machine).await
}

#[crate::telemetry::command]
pub async fn machine_snapshot_keep(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    name: String,
    keep: u32,
) -> EngineResult<snapshots::SnapshotList> {
    require_on()?;
    let look = look(&state);
    let machine = find(&look, provider, &name).await?;
    snapshots::set_keep(&look, &machine, keep).await?;
    changed(&app);
    snapshots::list(&look, &machine).await
}

pub fn settings(data_dir: &Path) -> Settings {
    let store = snapshots::Store::load(data_dir);
    Settings {
        keep: store.keep_default(),
        snapshots_dir: crate::places::under(data_dir, "snapshots").display().to_string(),
        snapshots_bytes: store.snapshots.iter().map(|s| s.bytes).sum(),
        snapshots: store.snapshots.len() as u32,
    }
}

#[crate::telemetry::command]
pub fn machines_settings(state: State<'_, AppState>) -> Settings {
    settings(&state.data_dir())
}

#[crate::telemetry::command]
pub fn machines_settings_set(app: AppHandle, state: State<'_, AppState>, keep: u32) -> EngineResult<Settings> {
    require_on()?;
    if !KEEP_CHOICES.contains(&keep) {
        return Err(EngineError::InvalidInput("Keep 1, 3, 5 or 10 snapshots of each machine, or all of them.".into()));
    }
    let data_dir = state.data_dir();
    let mut store = snapshots::Store::load(&data_dir);
    store.keep_default = Some(keep);
    store.save(&data_dir)?;
    changed(&app);
    Ok(settings(&data_dir))
}
