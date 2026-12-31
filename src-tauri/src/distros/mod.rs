//! Docker inside your WSL distros (docs/specs/w1-wsl-integration.md, website/content/docs/wsl-integration.md).
//!
//! Turning a distro on copies `quayside-wsl-relay` into it, starts it from a systemd user unit or
//! the shell profile, and creates the `quayside` Docker context, so Docker clients in the distro
//! reach the engine selected in Quayside. The relay listens on `~/.quayside/docker.sock` and carries
//! each connection over one `quayside.exe wsl-bridge` (`bridge`) to Quayside's Docker API pipe.
//! Every change is recorded in `wsl-integration.json` (`changes`), so turning a distro off undoes
//! exactly those changes. Nothing here polls: the page asks when it opens, and the relay and bridge
//! sit idle until a client connects.

pub mod bridge;
pub mod changes;
pub mod fastpath;
pub mod folders;
#[cfg(all(test, windows))]
mod live;
pub mod plan;
pub mod wsl;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use self::{
    changes::{Change, Distro, DistroRecord, Options, Record, Start},
    plan::{Plan, Shipped},
    wsl::{As, Probe},
};
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    state::AppState,
};

/// Sent when a distro is turned on or off, so the page and the fast path follow.
pub const EVENT: &str = "wsl-distros://changed";

pub fn relay_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" }
}

/// The relay Quayside copies into distros, read once.
pub struct Relay {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

impl Relay {
    pub fn read(path: &Path) -> EngineResult<Relay> {
        let bytes = std::fs::read(path).map_err(|e| EngineError::Io(format!("Couldn't read the relay at {}: {e}", path.display())))?;
        let sha256 = changes::sha256_hex(&bytes);
        Ok(Relay { bytes, sha256 })
    }
}

/// Where this build keeps the relay: `QUAYSIDE_WSL_RELAY` for development, the copy installed with
/// the app, or a build of it beside a development build of Quayside.
fn relay_path(app: &AppHandle) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("QUAYSIDE_WSL_RELAY").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(path);
    }
    if let Ok(dir) = app.path().resource_dir() {
        let bundled = dir.join("wsl-relay").join("quayside-wsl-relay");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let target = std::env::current_exe().ok()?.parent()?.parent()?.to_path_buf();
    let built = target.join(format!("{}-unknown-linux-musl", relay_arch())).join("relay").join("quayside-wsl-relay");
    built.is_file().then_some(built)
}

static RELAY: Mutex<Option<Arc<Relay>>> = Mutex::new(None);

fn relay(app: &AppHandle) -> EngineResult<Arc<Relay>> {
    if let Some(relay) = RELAY.lock_safe().clone() {
        return Ok(relay);
    }
    let path = relay_path(app).ok_or_else(|| EngineError::Unsupported(NO_RELAY.into()))?;
    let relay = Arc::new(Relay::read(&path)?);
    *RELAY.lock_safe() = Some(relay.clone());
    Ok(relay)
}

const NO_RELAY: &str = "This build of Quayside doesn't include the relay for WSL distros.";
const ELSEWHERE: &str = "WSL is on Windows only, so Docker inside WSL distros is too.";
const NO_WSL: &str = "WSL isn't installed. Run wsl --install in PowerShell, then come back.";

/// What every operation on a distro needs.
pub struct Ctx {
    pub wsl: PathBuf,
    pub data_dir: PathBuf,
    /// `quayside.exe`, which the relay starts as its bridge.
    pub quayside: PathBuf,
    pub relay: Arc<Relay>,
    /// Another of Quayside's pipes for the bridge: the live tests' private endpoint.
    pub pipe: Option<String>,
}

impl Ctx {
    fn new(app: &AppHandle, data_dir: PathBuf) -> EngineResult<Ctx> {
        if !cfg!(windows) {
            return Err(EngineError::Unsupported(ELSEWHERE.into()));
        }
        let wsl = wsl::exe().ok_or_else(|| EngineError::Unsupported(NO_WSL.into()))?;
        // The Store's package runs from a folder named for its version, so a distro's relay starts
        // the bridge through the execution alias, which updates keep.
        let quayside = match crate::msix::alias() {
            Some(alias) => alias,
            None => std::env::current_exe().map_err(|e| EngineError::Io(e.to_string()))?,
        };
        Ok(Ctx { wsl, data_dir, quayside, relay: relay(app)?, pipe: None })
    }

    fn shipped(&self) -> Shipped<'_> {
        Shipped { quayside: self.quayside.to_str().unwrap_or_default(), relay_bytes: self.relay.bytes.len(), relay_arch: relay_arch() }
    }

    fn distro<'a>(&'a self, name: &'a str) -> Distro<'a> {
        Distro { wsl: &self.wsl, name }
    }
}

/// One change to a distro at a time.
static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Busy(String);

impl Busy {
    fn claim(distro: &str) -> EngineResult<Busy> {
        let mut busy = BUSY.lock_safe();
        if !busy.get_or_insert_with(HashSet::new).insert(distro.to_string()) {
            return Err(EngineError::InvalidInput(format!("Quayside is already working on {distro}. Wait for it to finish.")));
        }
        Ok(Busy(distro.to_string()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(busy) = BUSY.lock_safe().as_mut() {
            busy.remove(&self.0);
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

// ───────────── Timelines ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Running,
    Pass,
    Warn,
    Fail,
    Skip,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub root: bool,
    pub status: StepStatus,
    pub summary: String,
    pub elapsed_ms: Option<u64>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    TurnOn,
    TurnOff,
    Test,
}

/// What the person can do about a verdict, with a button for it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Fix {
    /// Turn the distro on again, which updates the relay.
    Update,
    /// Turn on Quayside's Docker API.
    DockerApi,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: StepStatus,
    pub summary: String,
    pub fix: Option<String>,
    pub action: Option<Fix>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub action: Action,
    pub distro: String,
    pub started_ms: u64,
    pub steps: Vec<Step>,
    pub verdict: Option<Verdict>,
}

type Send<'a> = &'a (dyn Fn(&Report) + Sync);

struct Timeline<'a> {
    report: Report,
    send: Send<'a>,
    started: Option<Instant>,
}

impl<'a> Timeline<'a> {
    fn new(action: Action, distro: &str, steps: Vec<Step>, send: Send<'a>) -> Self {
        let report = Report { action, distro: distro.to_string(), started_ms: now_ms(), steps, verdict: None };
        send(&report);
        Self { report, send, started: None }
    }

    fn step(id: &str, title: &str, detail: Option<String>, root: bool) -> Step {
        Step { id: id.into(), title: title.into(), detail, root, status: StepStatus::Pending, summary: String::new(), elapsed_ms: None }
    }

    fn begin(&mut self, i: usize) {
        self.started = Some(Instant::now());
        self.report.steps[i].status = StepStatus::Running;
        (self.send)(&self.report);
    }

    fn end(&mut self, i: usize, status: StepStatus, summary: impl Into<String>) {
        let step = &mut self.report.steps[i];
        step.status = status;
        step.summary = summary.into();
        step.elapsed_ms = self.started.take().map(|s| s.elapsed().as_millis() as u64);
        (self.send)(&self.report);
    }

    fn verdict(mut self, status: StepStatus, summary: impl Into<String>, fix: Option<String>, action: Option<Fix>) -> Report {
        // Steps that never ran.
        for step in &mut self.report.steps {
            if step.status == StepStatus::Pending {
                step.status = StepStatus::Skip;
            }
        }
        self.report.verdict = Some(Verdict { status, summary: summary.into(), fix, action });
        (self.send)(&self.report);
        self.report
    }
}

// ───────────── What the page shows ─────────────

/// What the relay in a distro says about itself (`quayside-wsl-relay status`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RelayStatus {
    pub version: String,
    pub running: bool,
    pub answers: bool,
    pub started_ms: Option<u64>,
    pub last_connection_ms: Option<u64>,
    pub fast_path: bool,
    pub interop: bool,
    pub bridge_found: bool,
    pub last_log: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DistroView {
    pub name: String,
    pub default: bool,
    pub version: u8,
    pub running: bool,
    pub enabled: bool,
    pub enabled_at_ms: Option<u64>,
    pub start: Option<Start>,
    pub options: Option<Options>,
    pub relay: Option<RelayStatus>,
    /// Quayside ships a different relay, or moved, since this distro was turned on.
    pub outdated: bool,
    /// Why the relay's status couldn't be read.
    pub problem: Option<String>,
    /// What turning it off undoes, in sentences.
    pub changes: Vec<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// Why distros can't be turned on here, when they can't.
    pub unavailable: Option<String>,
    /// The engine selected in Quayside, by name.
    pub engine: Option<String>,
    /// The distro whose Docker Engine every distro reaches directly, while it's the engine.
    pub fast_path: Option<String>,
    pub distros: Vec<DistroView>,
    /// Distros that are turned on in Quayside's record but that WSL no longer has.
    pub missing: Vec<String>,
}

async fn relay_status(ctx: &Ctx, distro: &str, home: &str) -> Result<RelayStatus, String> {
    let ran = ctx.distro(distro).relay(home, "status").await.map_err(|e| e.to_string())?;
    if !ran.ok() {
        return Err(format!("The relay didn't answer: {}", ran.error()));
    }
    serde_json::from_str(ran.stdout.trim()).map_err(|e| format!("The relay's answer couldn't be read: {e}"))
}

/// Every distro, with what Quayside knows about each. Asks the relay in running distros that are
/// turned on; stopped distros stay stopped.
pub async fn overview(ctx: &Ctx, engine: Option<String>) -> EngineResult<Overview> {
    let (listed, running) = wsl::list(&ctx.wsl).await?;
    let record = Record::load(&ctx.data_dir);
    let quayside = ctx.quayside.display().to_string();
    let mut statuses = tokio::task::JoinSet::new();
    for item in listed.iter().filter(|l| running.contains(&l.name)) {
        if let Some(r) = record.distros.get(&item.name) {
            let (wsl, name, home) = (ctx.wsl.clone(), item.name.clone(), r.home.clone());
            statuses.spawn(async move {
                let distro = Distro { wsl: &wsl, name: &name };
                let status = match distro.relay(&home, "status").await {
                    Ok(ran) if ran.ok() => {
                        serde_json::from_str::<RelayStatus>(ran.stdout.trim()).map_err(|e| format!("The relay's answer couldn't be read: {e}"))
                    }
                    Ok(ran) => Err(format!("The relay didn't answer: {}", ran.error())),
                    Err(e) => Err(e.to_string()),
                };
                (name, status)
            });
        }
    }
    let mut found = std::collections::HashMap::new();
    while let Some(Ok((name, status))) = statuses.join_next().await {
        found.insert(name, status);
    }
    let distros = listed
        .iter()
        .filter(|l| !wsl::utility(&l.name))
        .map(|l| {
            let r = record.distros.get(&l.name);
            let status = found.remove(&l.name);
            DistroView {
                name: l.name.clone(),
                default: l.default,
                version: l.version,
                running: running.contains(&l.name),
                enabled: r.is_some(),
                enabled_at_ms: r.map(|r| r.enabled_at_ms),
                start: r.map(|r| r.start),
                options: r.map(|r| r.options),
                outdated: r.is_some_and(|r| r.relay_sha256 != ctx.relay.sha256 || (!r.quayside.is_empty() && r.quayside != quayside)),
                problem: status.as_ref().and_then(|s| s.as_ref().err().cloned()),
                relay: status.and_then(Result::ok),
                changes: r.map(|r| r.changes.iter().map(Change::describe).collect()).unwrap_or_default(),
            }
        })
        .collect();
    let missing = record.distros.keys().filter(|name| !listed.iter().any(|l| &l.name == *name)).cloned().collect();
    Ok(Overview { unavailable: None, engine, fast_path: fastpath::shared(), distros, missing })
}

/// Checks that `name` is a distro that can be turned on, and says whether it's running.
async fn known(ctx: &Ctx, name: &str) -> EngineResult<bool> {
    if !wsl::valid_name(name) || wsl::utility(name) {
        return Err(EngineError::InvalidInput(format!("{name} isn't a distro Quayside can set up.")));
    }
    let (listed, running) = wsl::list(&ctx.wsl).await?;
    if !listed.iter().any(|l| l.name == name) {
        return Err(EngineError::InvalidInput(format!("WSL has no distro called {name}.")));
    }
    Ok(running.iter().any(|r| r == name))
}

pub async fn make_plan(ctx: &Ctx, name: &str, options: Options) -> EngineResult<(Plan, Probe)> {
    known(ctx, name).await?;
    let probe = wsl::probe(&ctx.wsl, name, &ctx.quayside).await?;
    Ok((plan::plan(name, &probe, options, &ctx.shipped()), probe))
}

// ───────────── Turning a distro on ─────────────

fn path_of(change: &Change) -> Option<&str> {
    match change {
        Change::Dir { path, .. }
        | Change::File { path, .. }
        | Change::Block { path, .. }
        | Change::Link { path, .. }
        | Change::CurrentContext { path, .. }
        | Change::BootCommand { path, .. } => Some(path),
        Change::Relay => None,
    }
}

/// Adds a change, keeping what an earlier turn-on recorded about the state before Quayside.
fn add(record: &mut DistroRecord, change: Change) {
    let same = |c: &Change| std::mem::discriminant(c) == std::mem::discriminant(&change) && path_of(c) == path_of(&change);
    match record.changes.iter_mut().find(|c| same(c)) {
        Some(existing) => {
            *existing = match (existing.clone(), change) {
                (Change::File { previous, .. }, Change::File { path, sha256, root, .. }) => Change::File { path, sha256, previous, root },
                (Change::Block { created, .. }, Change::Block { path, .. }) => Change::Block { path, created },
                (Change::CurrentContext { previous, created, .. }, Change::CurrentContext { path, .. }) => Change::CurrentContext { path, previous, created },
                (old, _) => old,
            };
        }
        None => record.changes.push(change),
    }
}

fn add_dirs(record: &mut DistroRecord, made: Vec<String>, root: bool) {
    for change in changes::made_dirs(made, root) {
        add(record, change);
    }
}

fn save(ctx: &Ctx, name: &str, record: Option<&DistroRecord>) -> EngineResult<()> {
    let mut all = Record::load(&ctx.data_dir);
    match record {
        Some(r) => all.distros.insert(name.to_string(), r.clone()),
        None => all.distros.remove(name),
    };
    all.save(&ctx.data_dir)
}

/// Writes a file Quayside owns, keeping what was there first when it wasn't Quayside's.
async fn write_owned(d: &Distro<'_>, record: &mut DistroRecord, root: bool, path: &str, mode: &str, contents: &[u8]) -> EngineResult<()> {
    let before = d.read(root, path).await?;
    let previous = before.filter(|text| !text.contains("Quayside"));
    let made = d.write(root, path, mode, contents, "any").await?;
    add_dirs(record, made, root);
    add(record, Change::File { path: path.into(), sha256: changes::sha256_hex(contents), previous, root });
    Ok(())
}

/// Puts Quayside's lines in the shell profile, or writes fish's own file.
async fn write_profile(d: &Distro<'_>, record: &mut DistroRecord, probe: &Probe, start: bool, docker_host: bool) -> EngineResult<String> {
    let home = &probe.home;
    let (profile, fish) = plan::profile_path(probe);
    if fish {
        write_owned(d, record, false, &profile, "644", changes::fish_script(home, start, docker_host).as_bytes()).await?;
        return Ok(format!("Wrote {profile}"));
    }
    write_owned(d, record, false, &format!("{home}/.quayside/env.sh"), "644", changes::env_script(home, start, docker_host).as_bytes()).await?;
    let before = d.read(false, &profile).await?;
    let text = before.clone().unwrap_or_default();
    let with = changes::with_block(&text, &changes::profile_block());
    if with != text {
        let expect = before.as_ref().map_or_else(|| "absent".to_string(), |t| changes::sha256_hex(t.as_bytes()));
        let made = d.write(false, &profile, if before.is_some() { "keep" } else { "644" }, with.as_bytes(), &expect).await?;
        add_dirs(record, made, false);
    }
    add(record, Change::Block { path: profile.clone(), created: before.is_none() });
    Ok(format!("Added Quayside's lines to {profile}"))
}

/// What `quayside-wsl-relay check` prints.
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Check {
    ok: bool,
    first_ms: Option<u64>,
    warm_ms: Option<u64>,
    version: Option<String>,
    error: Option<String>,
}

/// The engine's name and version from Docker's `/version`, such as "Docker Engine 25.0.3 (API 1.44)".
fn engine_line(version: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(version).ok()?;
    let number = v.get("Version")?.as_str()?;
    let name = v.pointer("/Platform/Name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).unwrap_or("Docker Engine");
    let api = v.get("ApiVersion").and_then(|a| a.as_str()).map(|a| format!(" (API {a})")).unwrap_or_default();
    Some(format!("{name} {number}{api}"))
}

/// A Docker-style error body's message, or the text as it is.
fn message_of(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v.get("message")?.as_str().map(str::to_string)).unwrap_or_else(|| text.trim().to_string())
}

async fn check(d: &Distro<'_>, home: &str) -> Result<String, String> {
    let ran = d.relay(home, "check").await.map_err(|e| e.to_string())?;
    let check: Check = serde_json::from_str(ran.stdout.trim()).unwrap_or_default();
    if check.ok {
        let engine = check.version.as_deref().and_then(engine_line).unwrap_or_else(|| "The engine".into());
        let ms = check.warm_ms.or(check.first_ms).unwrap_or_default();
        Ok(format!("{engine} answered in {ms} ms through Quayside"))
    } else {
        Err(check.error.as_deref().map(message_of).unwrap_or_else(|| ran.error()))
    }
}

async fn run_step(ctx: &Ctx, d: &Distro<'_>, probe: &Probe, plan: &Plan, id: &str, record: &mut DistroRecord) -> EngineResult<(StepStatus, String)> {
    let home = &probe.home;
    let pass = |s: String| Ok((StepStatus::Pass, s));
    match id {
        "relay" => {
            let path = format!("{home}/{}", quayside_wsl_relay::paths::BIN);
            let fresh = probe.relay.as_deref() != Some(ctx.relay.sha256.as_str());
            if fresh {
                let made = d.write(false, &path, "755", &ctx.relay.bytes, "any").await?;
                add_dirs(record, made, false);
            }
            add(record, Change::File { path, sha256: ctx.relay.sha256.clone(), previous: None, root: false });
            pass(if fresh { format!("Copied to {home}/.quayside/bin") } else { "Already there".into() })
        }
        "conf" => {
            let bridge = probe.bridge.clone().unwrap_or_default();
            if !quayside_wsl_relay::conf::valid_value(&bridge) || !quayside_wsl_relay::conf::valid_value(&plan.distro) {
                return Err(EngineError::InvalidInput(format!("{bridge} can't go in the relay's settings.")));
            }
            let conf = quayside_wsl_relay::conf::Conf { bridge: bridge.clone(), distro: plan.distro.clone(), pipe: ctx.pipe.clone(), ..Default::default() };
            write_owned(d, record, false, &format!("{home}/{}", quayside_wsl_relay::paths::CONF), "600", quayside_wsl_relay::conf::format(&conf).as_bytes())
                .await?;
            pass(format!("It starts {bridge}"))
        }
        "start" => match plan.start {
            Start::Systemd => {
                let unit = format!("{home}/.config/systemd/user/{}", changes::UNIT);
                write_owned(d, record, false, &unit, "644", changes::unit_file().as_bytes()).await?;
                let wants = format!("{home}/.config/systemd/user/default.target.wants/{}", changes::UNIT);
                let made = d.link(false, &wants, &unit).await?;
                add_dirs(record, made, false);
                add(record, Change::Link { path: wants, target: unit, root: false });
                pass("Added a systemd user unit".into())
            }
            Start::Profile => pass(write_profile(d, record, probe, true, plan.options.docker_host).await?),
        },
        "dockerHost" => match plan.start {
            Start::Systemd => pass(write_profile(d, record, probe, false, true).await?),
            Start::Profile => pass(format!("New shells get DOCKER_HOST={}", changes::docker_host(home))),
        },
        "run" => {
            // A relay from before runs the old copy until it restarts.
            if probe.relay.as_deref().is_some_and(|sha| sha != ctx.relay.sha256) {
                let _ = d.relay(home, "stop").await;
            }
            let ran = match plan.start {
                Start::Systemd => wsl::script(&ctx.wsl, d.name, As::User, changes::START_UNIT, &[], None).await?,
                Start::Profile => d.relay(home, "start").await?,
            };
            if !ran.ok() {
                return Err(EngineError::Command { message: format!("The relay didn't start: {}", ran.error()), detail: None });
            }
            add(record, Change::Relay);
            let how = if ran.stdout.contains("systemd") { " under systemd" } else { "" };
            pass(format!("Listening on {}{how}", changes::socket(home)))
        }
        "context" => {
            write_owned(d, record, false, &changes::context_meta_path(home), "644", changes::context_meta(home).as_bytes()).await?;
            pass(format!("docker --context quayside reaches {}", changes::docker_host(home)))
        }
        "currentContext" => {
            let path = format!("{home}/.docker/config.json");
            let before = d.read(false, &path).await?;
            let config = match &before {
                Some(text) => Some(
                    serde_json::from_str::<serde_json::Value>(text)
                        .map_err(|_| EngineError::InvalidInput(format!("{path} isn't valid JSON, so Quayside left it alone.")))?,
                ),
                None => None,
            };
            let previous = config.as_ref().and_then(|c| c.get("currentContext")).and_then(|c| c.as_str()).map(str::to_string).filter(|c| c != changes::CONTEXT);
            let next = crate::dockerapi::with_current_context(config, Some(changes::CONTEXT));
            let body = format!("{}\n", serde_json::to_string_pretty(&next).unwrap_or_default());
            let (mode, expect) = match &before {
                Some(text) => ("keep", changes::sha256_hex(text.as_bytes())),
                None => ("600", "absent".to_string()),
            };
            let made = d.write(false, &path, mode, body.as_bytes(), &expect).await?;
            add_dirs(record, made, false);
            add(record, Change::CurrentContext { path, previous: previous.clone(), created: before.is_none() });
            pass(match previous {
                Some(p) => format!("docker uses quayside now, in place of {p}"),
                None => "docker uses quayside now".into(),
            })
        }
        "rootSocket" => {
            let socket = changes::socket(home);
            add(record, Change::Link { path: "/var/run/docker.sock".into(), target: socket.clone(), root: true });
            d.link(true, "/var/run/docker.sock", &socket).await?;
            match plan.start {
                Start::Systemd => write_owned(d, record, true, "/etc/tmpfiles.d/quayside-docker.conf", "644", changes::tmpfiles_conf(home).as_bytes()).await?,
                Start::Profile => {
                    let path = "/etc/wsl.conf";
                    let before = d.read(true, path).await?;
                    let text = before.clone().unwrap_or_default();
                    let command = changes::boot_command(home);
                    let with = changes::with_boot_command(&text, &command).map_err(EngineError::InvalidInput)?;
                    let expect = before.as_ref().map_or_else(|| "absent".to_string(), |t| changes::sha256_hex(t.as_bytes()));
                    d.write(true, path, if before.is_some() { "keep" } else { "644" }, with.as_bytes(), &expect).await?;
                    add(record, Change::BootCommand { path: path.into(), command });
                }
            }
            pass(format!("/var/run/docker.sock links to {socket}"))
        }
        "check" => match check(d, home).await {
            Ok(line) => pass(line),
            Err(e) => Ok((StepStatus::Warn, e)),
        },
        other => Err(EngineError::InvalidInput(format!("Unknown step {other}"))),
    }
}

/// Undoes `changes`, newest first. Returns notes about anything left as it was, and errors.
async fn undo_all(ctx: &Ctx, name: &str, record: &DistroRecord, changes: &[Change]) -> (Vec<String>, Vec<String>) {
    let d = ctx.distro(name);
    let (mut notes, mut errors) = (Vec::new(), Vec::new());
    for change in changes.iter().rev() {
        match changes::undo(&d, record, change).await {
            Ok(Some(note)) => notes.push(note),
            Ok(None) => {}
            Err(e) => errors.push(e.to_string()),
        }
    }
    (notes, errors)
}

/// Turns Docker on in a distro, step by step. A step that fails undoes the steps before it.
pub async fn enable(ctx: &Ctx, name: &str, wanted: Options, cancel: &CancellationToken, send: Send<'_>) -> EngineResult<Report> {
    let _busy = Busy::claim(name)?;
    let (plan, probe) = make_plan(ctx, name, wanted).await?;
    if let Some(reason) = &plan.blocked {
        return Err(EngineError::Unsupported(reason.clone()));
    }
    let steps = plan.steps.iter().map(|s| Timeline::step(s.id, &s.title, Some(s.detail.clone()), s.root)).collect();
    let mut timeline = Timeline::new(Action::TurnOn, name, steps, send);
    let before = Record::load(&ctx.data_dir).distros.get(name).cloned();
    let mut record = DistroRecord {
        enabled_at_ms: before.as_ref().map_or_else(now_ms, |b| b.enabled_at_ms),
        user: probe.user.clone(),
        home: probe.home.clone(),
        start: plan.start,
        options: plan.options,
        relay_sha256: ctx.relay.sha256.clone(),
        bridge: probe.bridge.clone().unwrap_or_default(),
        quayside: ctx.quayside.display().to_string(),
        changes: before.as_ref().map(|b| b.changes.clone()).unwrap_or_default(),
    };
    let kept = record.changes.len();
    let d = ctx.distro(name);
    for (i, step) in plan.steps.iter().enumerate() {
        if cancel.is_cancelled() {
            let added: Vec<Change> = record.changes[kept..].to_vec();
            undo_all(ctx, name, &record, &added).await;
            save(ctx, name, before.as_ref())?;
            return Err(EngineError::Cancelled);
        }
        timeline.begin(i);
        let result = run_step(ctx, &d, &probe, &plan, step.id, &mut record).await;
        save(ctx, name, Some(&record))?;
        match result {
            Ok((status, summary)) => timeline.end(i, status, summary),
            Err(e) => {
                timeline.end(i, StepStatus::Fail, e.to_string());
                // Back to how it was: only this run's changes go.
                let added: Vec<Change> = record.changes[kept..].to_vec();
                let (_, errors) = undo_all(ctx, name, &record, &added).await;
                save(ctx, name, before.as_ref())?;
                let fix = (!errors.is_empty()).then(|| format!("Some changes couldn't be undone: {}", errors.join(" ")));
                return Ok(timeline.verdict(StepStatus::Fail, format!("{name} is as it was: {e}"), fix, None));
            }
        }
    }
    let warned = timeline.report.steps.iter().find(|s| s.status == StepStatus::Warn).map(|s| s.summary.clone());
    Ok(match warned {
        Some(why) => {
            let api_off = why.contains("Docker API is off");
            let fix = api_off.then(|| "Turn on Quayside's Docker API in Settings > Docker API.".to_string());
            timeline.verdict(StepStatus::Warn, format!("Set up, but Docker didn't answer: {why}"), fix, api_off.then_some(Fix::DockerApi))
        }
        None => timeline.verdict(StepStatus::Pass, format!("Docker in {name} reaches the engine selected in Quayside."), None, None),
    })
}

// ───────────── Turning a distro off ─────────────

/// The timeline's groups, so undoing a dozen files reads as a few steps. They run in this order,
/// which keeps every folder until what's in it has gone, and stops the relay before its files go.
const GROUPS: [(&str, &str); 7] = [
    ("relay", "Stop the relay"),
    ("currentContext", "Put back the current Docker context"),
    ("context", "Remove the quayside Docker context"),
    ("profile", "Remove Quayside's lines from the shell profile"),
    ("rootSocket", "Remove /var/run/docker.sock"),
    ("unit", "Remove the systemd user unit"),
    ("files", "Remove the relay and its files"),
];

fn group_of(change: &Change) -> &'static str {
    match change {
        Change::Relay => "relay",
        Change::CurrentContext { .. } => "currentContext",
        Change::Block { .. } => "profile",
        Change::BootCommand { .. } => "rootSocket",
        Change::Link { path, .. } | Change::File { path, .. } | Change::Dir { path, .. } => {
            if path.contains("/.docker") {
                "context"
            } else if path.contains("/systemd/") {
                "unit"
            } else if change.root() {
                "rootSocket"
            } else if path.ends_with("/conf.d/quayside.fish") || path.ends_with("/env.sh") {
                "profile"
            } else {
                "files"
            }
        }
    }
}

pub async fn disable(ctx: &Ctx, name: &str, cancel: &CancellationToken, send: Send<'_>) -> EngineResult<Report> {
    let _busy = Busy::claim(name)?;
    let record =
        Record::load(&ctx.data_dir).distros.get(name).cloned().ok_or_else(|| EngineError::InvalidInput(format!("Docker in {name} isn't turned on.")))?;
    let (listed, _) = wsl::list(&ctx.wsl).await?;
    if !listed.iter().any(|l| l.name == name) {
        save(ctx, name, None)?;
        let timeline = Timeline::new(Action::TurnOff, name, Vec::new(), send);
        return Ok(timeline.verdict(StepStatus::Pass, format!("WSL no longer has {name}, so there was nothing left to undo."), None, None));
    }
    // Newest first within each group.
    let ordered: Vec<&Change> = record.changes.iter().rev().collect();
    let groups: Vec<(&str, &str)> = GROUPS.into_iter().filter(|(id, _)| ordered.iter().any(|c| group_of(c) == *id)).collect();
    let steps = groups.iter().map(|(id, title)| Timeline::step(id, title, None, *id == "rootSocket")).collect();
    let mut timeline = Timeline::new(Action::TurnOff, name, steps, send);
    let d = ctx.distro(name);
    let (mut notes, mut errors) = (Vec::new(), Vec::new());
    let mut remaining = record.clone();
    for (i, (id, _)) in groups.iter().enumerate() {
        if cancel.is_cancelled() {
            save(ctx, name, Some(&remaining))?;
            return Err(EngineError::Cancelled);
        }
        timeline.begin(i);
        let (mut step_notes, mut step_errors) = (Vec::new(), Vec::new());
        for change in ordered.iter().filter(|c| group_of(c) == *id) {
            match changes::undo(&d, &record, change).await {
                Ok(note) => {
                    step_notes.extend(note);
                    remaining.changes.retain(|c| c != *change);
                }
                Err(e) => step_errors.push(e.to_string()),
            }
        }
        save(ctx, name, Some(&remaining))?;
        if !step_errors.is_empty() {
            timeline.end(i, StepStatus::Fail, step_errors.join(" "));
        } else if let Some(note) = step_notes.first() {
            timeline.end(i, StepStatus::Warn, note.clone());
        } else {
            timeline.end(i, StepStatus::Pass, "Done");
        }
        notes.extend(step_notes);
        errors.extend(step_errors);
    }
    if errors.is_empty() {
        save(ctx, name, None)?;
        let fix = (!notes.is_empty()).then(|| notes.join(" "));
        Ok(timeline.verdict(StepStatus::Pass, format!("Docker in {name} no longer reaches Quayside, and what Quayside changed there is undone."), fix, None))
    } else {
        Ok(timeline.verdict(
            StepStatus::Fail,
            format!("Some of what Quayside changed in {name} is still there: {}", errors.join(" ")),
            Some("Turn it off again to try once more.".into()),
            None,
        ))
    }
}

// ───────────── Test ─────────────

/// What a failed test suggests when the relay is broken; its button turns the distro on again.
const SET_UP_AGAIN: &str = "Setting it up again copies the relay afresh and keeps your choices.";

/// Checks a turned-on distro from the distro's side, step by step.
pub async fn test(ctx: &Ctx, name: &str, cancel: &CancellationToken, send: Send<'_>) -> EngineResult<Report> {
    let _busy = Busy::claim(name)?;
    let record = Record::load(&ctx.data_dir).distros.get(name).cloned();
    let steps = vec![
        Timeline::step("distro", "Distro running", None, false),
        Timeline::step("interop", "WSL interop", None, false),
        Timeline::step("relay", "Relay", None, false),
        Timeline::step("quayside", "Docker through Quayside", None, false),
        Timeline::step("docker", "docker CLI", None, false),
    ];
    let mut timeline = Timeline::new(Action::Test, name, steps, send);
    let Some(record) = record else {
        return Ok(timeline.verdict(StepStatus::Fail, format!("Docker in {name} isn't turned on."), Some("Turn it on first.".into()), None));
    };
    let d = ctx.distro(name);

    timeline.begin(0);
    let was_running = known(ctx, name).await?;
    let probe = match wsl::probe(&ctx.wsl, name, &ctx.quayside).await {
        Ok(probe) => probe,
        Err(e) => {
            timeline.end(0, StepStatus::Fail, e.to_string());
            return Ok(timeline.verdict(StepStatus::Fail, format!("Quayside couldn't start {name}."), None, None));
        }
    };
    let took = timeline.started.map(|s| s.elapsed().as_millis()).unwrap_or_default();
    timeline.end(0, StepStatus::Pass, if was_running { "Running".to_string() } else { format!("Started it in {:.1} s", took as f64 / 1000.0) });

    timeline.begin(1);
    if let Some(problem) = probe.interop_problem() {
        timeline.end(1, StepStatus::Fail, problem.clone());
        return Ok(timeline.verdict(StepStatus::Fail, problem, None, None));
    }
    timeline.end(1, StepStatus::Pass, "Windows programs can run");
    if cancel.is_cancelled() {
        return Err(EngineError::Cancelled);
    }

    timeline.begin(2);
    let outdated = probe.relay.as_deref() != Some(ctx.relay.sha256.as_str()) || probe.bridge.as_deref() != Some(record.bridge.as_str());
    let mut started = false;
    let mut status = relay_status(ctx, name, &record.home).await;
    if status.as_ref().is_ok_and(|s| !s.running) {
        let start = match record.start {
            Start::Systemd => wsl::script(&ctx.wsl, name, As::User, changes::START_UNIT, &[], None).await,
            Start::Profile => d.relay(&record.home, "start").await,
        };
        if start.is_ok_and(|r| r.ok()) {
            started = true;
            status = relay_status(ctx, name, &record.home).await;
        }
    }
    match &status {
        Ok(s) if s.running && outdated => timeline.end(2, StepStatus::Warn, "Running, but Quayside has a newer relay or moved since this distro was turned on"),
        Ok(s) if s.running => timeline.end(2, StepStatus::Pass, if started { "It wasn't running, so Quayside started it" } else { "Running" }),
        Ok(s) => {
            let why = s.last_log.clone().unwrap_or_else(|| "It didn't start.".into());
            timeline.end(2, StepStatus::Fail, why.clone());
            return Ok(timeline.verdict(StepStatus::Fail, format!("The relay in {name} isn't running: {why}"), Some(SET_UP_AGAIN.into()), Some(Fix::Update)));
        }
        Err(e) => {
            timeline.end(2, StepStatus::Fail, e.clone());
            return Ok(timeline.verdict(StepStatus::Fail, format!("The relay in {name} didn't answer."), Some(SET_UP_AGAIN.into()), Some(Fix::Update)));
        }
    }

    timeline.begin(3);
    match check(&d, &record.home).await {
        Ok(line) => timeline.end(3, StepStatus::Pass, line),
        Err(e) => {
            timeline.end(3, StepStatus::Fail, e.clone());
            let api_off = e.contains("Docker API is off");
            let fix = api_off.then(|| "Turn on Quayside's Docker API in Settings > Docker API.".to_string());
            return Ok(timeline.verdict(StepStatus::Fail, format!("Docker in {name} couldn't reach Quayside: {e}"), fix, api_off.then_some(Fix::DockerApi)));
        }
    }

    timeline.begin(4);
    let (status, summary) = match &probe.docker {
        None => {
            (StepStatus::Warn, format!("Not installed. Clients like Testcontainers work without it; for docker itself, run {}.", probe.docker_cli_install()))
        }
        Some(docker) => match wsl::exec(
            &ctx.wsl,
            name,
            As::User,
            &[docker, "--context", changes::CONTEXT, "version", "--format", "{{.Server.Version}}"],
            None,
            wsl::TIMEOUT,
        )
        .await
        {
            Ok(ran) if ran.ok() => (StepStatus::Pass, format!("docker version reports {}", ran.stdout.trim())),
            Ok(ran) => (StepStatus::Fail, ran.error()),
            Err(e) => (StepStatus::Fail, e.to_string()),
        },
    };
    timeline.end(4, status, summary.clone());
    Ok(if status == StepStatus::Fail {
        timeline.verdict(StepStatus::Fail, format!("The relay works, but docker in {name} failed: {summary}"), None, None)
    } else if outdated {
        timeline.verdict(
            StepStatus::Warn,
            format!("Docker in {name} works, and Quayside has a newer relay for it."),
            Some("Update it to keep it in step with Quayside.".into()),
            Some(Fix::Update),
        )
    } else {
        timeline.verdict(StepStatus::Pass, format!("Docker in {name} reaches the engine selected in Quayside."), None, None)
    })
}

// ───────────── Commands ─────────────

fn ctx(app: &AppHandle, state: &AppState) -> EngineResult<Ctx> {
    Ctx::new(app, state.data_dir())
}

fn engine_name(state: &AppState) -> Option<String> {
    state.active().map(|a| a.kind.display_name().to_string())
}

/// Called when the engine changes: shares Docker Engine's socket while it's the engine and a
/// distro is turned on (`fastpath`).
pub fn engine_changed(app: &AppHandle, backend: &crate::engine::Backend) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let any_on = !Record::load(&state.data_dir()).distros.is_empty();
    fastpath::follow(Some(backend.clone()), any_on);
}

fn changed(app: &AppHandle, state: &AppState) {
    let any_on = !Record::load(&state.data_dir()).distros.is_empty();
    let backend = state.active().and_then(|a| state.backend_for(a.kind).ok());
    fastpath::follow(backend, any_on);
    let _ = app.emit(EVENT, ());
}

#[crate::telemetry::command]
pub async fn wsl_distros(app: AppHandle, state: State<'_, AppState>) -> EngineResult<Overview> {
    match ctx(&app, &state) {
        Ok(ctx) => overview(&ctx, engine_name(&state)).await,
        Err(EngineError::Unsupported(reason)) => Ok(Overview { unavailable: Some(reason), ..Default::default() }),
        Err(e) => Err(e),
    }
}

/// What turning `name` on would change, after a look inside it.
#[crate::telemetry::command]
pub async fn wsl_distro_plan(app: AppHandle, state: State<'_, AppState>, name: String, options: Options) -> EngineResult<Plan> {
    let ctx = ctx(&app, &state)?;
    Ok(make_plan(&ctx, &name, options).await?.0)
}

#[crate::telemetry::command]
pub async fn wsl_distro_enable(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    options: Options,
    job_id: String,
    on_report: Channel<Report>,
) -> EngineResult<Report> {
    let ctx = ctx(&app, &state)?;
    let token = state.start_job(&job_id)?;
    let send = move |report: &Report| {
        let _ = on_report.send(report.clone());
    };
    let result = enable(&ctx, &name, options, &token, &send).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("wsl.distro.enabled", format_args!("Docker in {name} turned on"), &[("quayside.wsl.distro", name.clone())], &result);
    changed(&app, &state);
    result
}

#[crate::telemetry::command]
pub async fn wsl_distro_disable(app: AppHandle, state: State<'_, AppState>, name: String, job_id: String, on_report: Channel<Report>) -> EngineResult<Report> {
    let ctx = ctx(&app, &state)?;
    let token = state.start_job(&job_id)?;
    let send = move |report: &Report| {
        let _ = on_report.send(report.clone());
    };
    let result = disable(&ctx, &name, &token, &send).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("wsl.distro.disabled", format_args!("Docker in {name} turned off"), &[("quayside.wsl.distro", name.clone())], &result);
    changed(&app, &state);
    result
}

#[crate::telemetry::command]
pub async fn wsl_distro_test(app: AppHandle, state: State<'_, AppState>, name: String, job_id: String, on_report: Channel<Report>) -> EngineResult<Report> {
    let ctx = ctx(&app, &state)?;
    let token = state.start_job(&job_id)?;
    let send = move |report: &Report| {
        let _ = on_report.send(report.clone());
    };
    let result = test(&ctx, &name, &token, &send).await;
    state.finish_job(&job_id);
    result
}

/// Drops the record of a distro WSL no longer has.
#[crate::telemetry::command]
pub async fn wsl_distro_forget(app: AppHandle, state: State<'_, AppState>, name: String) -> EngineResult<Overview> {
    let ctx = ctx(&app, &state)?;
    let (listed, _) = wsl::list(&ctx.wsl).await?;
    if listed.iter().any(|l| l.name == name) {
        return Err(EngineError::InvalidInput(format!("WSL still has {name}. Turn it off instead, which undoes what Quayside changed.")));
    }
    save(&ctx, &name, None)?;
    changed(&app, &state);
    overview(&ctx, engine_name(&state)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> DistroRecord {
        DistroRecord {
            enabled_at_ms: 1,
            user: "dev".into(),
            home: "/home/dev".into(),
            start: Start::Profile,
            options: Options::default(),
            relay_sha256: "a".repeat(64),
            bridge: "/mnt/c/q/quayside.exe".into(),
            quayside: r"C:\q\quayside.exe".into(),
            changes: Vec::new(),
        }
    }

    #[test]
    fn turning_on_again_keeps_what_was_there_before_quayside() {
        let mut r = record();
        let meta = "/home/dev/.docker/contexts/meta/x/meta.json";
        add(&mut r, Change::File { path: meta.into(), sha256: "1".into(), previous: Some("theirs".into()), root: false });
        add(&mut r, Change::Block { path: "/home/dev/.bashrc".into(), created: false });
        add(&mut r, Change::CurrentContext { path: "/home/dev/.docker/config.json".into(), previous: Some("default".into()), created: false });
        add(&mut r, Change::Relay);
        // The second time round, Quayside's own files look like what was there before.
        add(&mut r, Change::File { path: meta.into(), sha256: "2".into(), previous: None, root: false });
        add(&mut r, Change::Block { path: "/home/dev/.bashrc".into(), created: true });
        add(&mut r, Change::CurrentContext { path: "/home/dev/.docker/config.json".into(), previous: None, created: true });
        add(&mut r, Change::Relay);
        assert_eq!(r.changes.len(), 4, "{:#?}", r.changes);
        assert_eq!(r.changes[0], Change::File { path: meta.into(), sha256: "2".into(), previous: Some("theirs".into()), root: false });
        assert_eq!(r.changes[1], Change::Block { path: "/home/dev/.bashrc".into(), created: false });
        assert_eq!(r.changes[2], Change::CurrentContext { path: "/home/dev/.docker/config.json".into(), previous: Some("default".into()), created: false });
    }

    #[test]
    fn turning_off_reads_as_a_few_steps_in_a_safe_order() {
        let file = |path: &str, root| Change::File { path: path.into(), sha256: "x".into(), previous: None, root };
        let changes = [
            Change::Dir { path: "/home/dev/.quayside".into(), root: false },
            file("/home/dev/.quayside/bin/quayside-wsl-relay", false),
            file("/home/dev/.quayside/env.sh", false),
            Change::Block { path: "/home/dev/.bashrc".into(), created: false },
            file("/home/dev/.config/systemd/user/quayside-wsl-relay.service", false),
            Change::Relay,
            Change::Dir { path: "/home/dev/.docker".into(), root: false },
            file("/home/dev/.docker/contexts/meta/x/meta.json", false),
            Change::Link { path: "/var/run/docker.sock".into(), target: "/home/dev/.quayside/docker.sock".into(), root: true },
            file("/etc/tmpfiles.d/quayside-docker.conf", true),
        ];
        let groups: Vec<&str> = changes.iter().map(group_of).collect();
        assert_eq!(groups, ["files", "files", "profile", "profile", "unit", "relay", "context", "context", "rootSocket", "rootSocket"]);
        let order: Vec<&str> = GROUPS.iter().map(|(id, _)| *id).collect();
        let at = |id| order.iter().position(|g| *g == id).unwrap();
        assert!(at("relay") < at("files") && at("relay") < at("unit"), "the relay stops before its files and unit go");
        assert!(at("profile") < at("files"), "env.sh goes before ~/.quayside");
        assert!(at("currentContext") < at("context"), "config.json goes before ~/.docker");
    }

    #[test]
    fn reads_the_engine_from_dockers_version() {
        let version = r#"{"Platform":{"Name":""},"Version":"25.0.3","ApiVersion":"1.44","Os":"linux"}"#;
        assert_eq!(engine_line(version).as_deref(), Some("Docker Engine 25.0.3 (API 1.44)"));
        let desktop = r#"{"Platform":{"Name":"Docker Desktop 4.50.0 (209931)"},"Version":"29.0.1","ApiVersion":"1.52"}"#;
        assert_eq!(engine_line(desktop).as_deref(), Some("Docker Desktop 4.50.0 (209931) 29.0.1 (API 1.52)"));
        assert_eq!(engine_line("not json"), None);
        assert_eq!(message_of(r#"{"message":"Quayside isn't running"}"#), "Quayside isn't running");
        assert_eq!(message_of("plain words\n"), "plain words");
    }

    #[test]
    fn one_change_to_a_distro_at_a_time() {
        let first = Busy::claim("test-busy-Ubuntu").unwrap();
        assert!(Busy::claim("test-busy-Ubuntu").is_err());
        assert!(Busy::claim("test-busy-Debian").is_ok());
        drop(first);
        assert!(Busy::claim("test-busy-Ubuntu").is_ok());
    }
}
