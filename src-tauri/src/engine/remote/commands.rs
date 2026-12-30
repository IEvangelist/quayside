//! Remote engines' commands: the list the switcher, Settings and the Welcome page show, the host and
//! key pickers, the connection test, trusting a host key, adding, removing and using an engine.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, ipc::Channel};

use super::{
    RemoteEngine, RemoteKind, RemoteRef,
    check::{self, Checked, Draft, Report},
    config::{self, SshHost},
    contexts, forward,
    heartbeat::{self, Latency},
    info::HostFacts,
    ports,
    ssh::{self, KeyFile, Mode, Target},
    uri,
};
use crate::{
    engine::{
        Backend, Detection,
        error::{EngineError, EngineResult},
        model::{EngineInfo, EngineState},
    },
    locks::LockExt,
    state::{ActiveEngine, AppState},
};

/// How long a remote engine's last check stands before the switcher checks it again.
const CHECKED_FOR: u64 = 60_000;

/// A remote engine as the switcher, Settings and the Welcome page show it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    #[serde(flatten)]
    pub engine: RemoteEngine,
    /// `dev@build-box:2222`.
    pub label: String,
    /// Its state and what it can't do from here, in the shape local engines have.
    pub info: EngineInfo,
    pub latency: Option<Latency>,
    /// When its state was last read, or none when it hasn't been since Quayside started.
    pub checked_ms: Option<u64>,
    /// Its state is being read now; the new one follows as `STATE_EVENT`.
    pub checking: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SshClient {
    pub path: Option<String>,
    pub version: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub engines: Vec<RemoteView>,
    /// The remote engine in use, by id.
    pub active: Option<String>,
    pub ssh: SshClient,
    /// The docker CLI Quayside drives remote Docker engines with, when this computer has one.
    pub docker_cli: Option<String>,
}

static STATES: Mutex<Option<HashMap<String, (EngineState, u64)>>> = Mutex::new(None);
static CLIENT: Mutex<Option<SshClient>> = Mutex::new(None);
/// The engines whose state is being read now.
static CHECKING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the window hears as each remote engine's check ends: its `RemoteView`.
pub const STATE_EVENT: &str = "remote://state";

fn now_ms() -> u64 {
    crate::engine::build::now_ms()
}

fn set_state(id: &str, state: EngineState) {
    STATES.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), (state, now_ms()));
}

fn state_of(id: &str) -> Option<(EngineState, u64)> {
    STATES.lock_safe().as_ref().and_then(|m| m.get(id).cloned())
}

fn checking(id: &str) -> bool {
    CHECKING.lock_safe().iter().any(|c| c == id)
}

/// The docker CLI for remote Docker engines: one on the PATH (or Docker Desktop's), else the one
/// Quayside downloads in Settings > Engines > Docker tools.
pub fn docker_cli(data_dir: &Path) -> Option<PathBuf> {
    let desktop = r"C:\Program Files\Docker\Docker\resources\bin\docker.exe";
    let fallbacks: &[&str] = if cfg!(windows) { &[desktop] } else { &["/usr/local/bin/docker", "/opt/homebrew/bin/docker"] };
    crate::engine::cli::find_executable("docker", fallbacks).or_else(|| crate::dockertools::cli_path(data_dir))
}

async fn client() -> SshClient {
    if let Some(known) = CLIENT.lock_safe().clone().filter(|c| c.path.is_some()) {
        return known;
    }
    let path = ssh::client();
    let version = match &path {
        Some(p) => ssh::version(p).await,
        None => None,
    };
    let found = SshClient { path: path.map(|p| p.display().to_string()), version };
    *CLIENT.lock_safe() = Some(found.clone());
    found
}

fn info(engine: &RemoteEngine, state: EngineState, executable: Option<String>) -> EngineInfo {
    let detection = Detection { kind: engine.kind.engine(), exe: None, prefix: Vec::new(), state, notes: super::notes(engine) };
    EngineInfo { executable, ..detection.info() }
}

fn view(engine: RemoteEngine, active: Option<&str>) -> RemoteView {
    let (state, checked_ms) = match state_of(&engine.id) {
        Some((state, at)) => (state, Some(at)),
        None => (EngineState::Unreachable { version: None, reason: "Not checked yet.".into() }, None),
    };
    let state = if active == Some(engine.id.as_str()) && !state.is_ready() { EngineState::Ready { version: String::new() } } else { state };
    RemoteView {
        label: engine.label(),
        info: info(&engine, state, Some(engine.url())),
        latency: heartbeat::last(&engine.id),
        checked_ms,
        checking: checking(&engine.id),
        engine,
    }
}

fn active_remote(state: &AppState) -> Option<String> {
    state.active().and_then(|a| a.remote).map(|r| r.id)
}

/// Every remote engine as last read, for agents (`mcp::tools::remote`).
pub(crate) fn views(active: Option<&str>) -> Vec<RemoteView> {
    super::list().into_iter().map(|e| view(e, active)).collect()
}

/// A saved engine's connection, checked as a test reads it.
pub(crate) fn checked_of(engine: &RemoteEngine) -> Checked {
    checked(engine)
}

async fn overview(state: &AppState) -> Overview {
    let active = active_remote(state);
    let engines = super::list().into_iter().map(|e| view(e, active.as_deref())).collect();
    Overview { engines, active, ssh: client().await, docker_cli: docker_cli(&state.data_dir()).map(|p| p.display().to_string()) }
}

#[crate::telemetry::command]
pub async fn remote_engines(state: State<'_, AppState>) -> EngineResult<Overview> {
    Ok(overview(&state).await)
}

/// Reads each remote engine's state over SSH, all at once, unless it was read in the last minute.
/// The engine in use isn't asked: it answered when it was chosen, and its event stream says when
/// it stops. The answer comes at once, with the states known; each engine's new state follows as
/// `STATE_EVENT` when its own check ends, so one host that doesn't answer holds back no other card.
#[crate::telemetry::command]
pub async fn remote_engines_check(app: AppHandle, state: State<'_, AppState>, force: bool) -> EngineResult<Overview> {
    drop(start_checks(&app, &state, force));
    Ok(overview(&state).await)
}

/// `remote_engines_check` for the command line, which answers once every check has ended.
pub async fn check_and_wait(app: &AppHandle, state: &AppState, force: bool) -> Overview {
    for check in start_checks(app, state, force) {
        let _ = check.await;
    }
    overview(state).await
}

/// Starts reading each engine that's due, unless an earlier check is reading it already: its state
/// follows from that one.
fn start_checks(app: &AppHandle, state: &AppState, force: bool) -> Vec<tokio::task::JoinHandle<()>> {
    let active = active_remote(state);
    let data = state.data_dir();
    let mut checks = Vec::new();
    for engine in super::list() {
        if active.as_deref() == Some(engine.id.as_str()) {
            continue;
        }
        if !force && state_of(&engine.id).is_some_and(|(_, at)| now_ms().saturating_sub(at) < CHECKED_FOR) {
            continue;
        }
        {
            let mut checking = CHECKING.lock_safe();
            if checking.contains(&engine.id) {
                continue;
            }
            checking.push(engine.id.clone());
        }
        let (app, data) = (app.clone(), data.clone());
        checks.push(tokio::spawn(crate::telemetry::propagate(async move {
            let read = probe_state(&engine, &data).await;
            set_state(&engine.id, read);
            CHECKING.lock_safe().retain(|c| c != &engine.id);
            let active = app.try_state::<AppState>().and_then(|s| active_remote(&s));
            let _ = app.emit(STATE_EVENT, view(engine, active.as_deref()));
        })));
    }
    checks
}

fn checked(engine: &RemoteEngine) -> Checked {
    Checked {
        name: engine.name.clone(),
        kind: engine.kind,
        host: engine.host.clone(),
        user: engine.user.clone(),
        port: engine.port,
        identity: engine.identity.clone(),
    }
}

pub(super) fn target_of(engine: &RemoteEngine, data: &Path) -> EngineResult<Target> {
    let ssh = ssh::client().ok_or_else(|| EngineError::NotReady { engine: engine.name.clone(), detail: no_client() })?;
    if let Some(key) = engine.key().filter(|k| !k.is_file()) {
        return Err(EngineError::InvalidInput(format!("The key file {} is gone. Edit {} to choose another.", key.display(), engine.name)));
    }
    Ok(checked(engine).target(ssh, data))
}

fn no_client() -> String {
    if cfg!(windows) {
        "Windows' OpenSSH Client isn't installed. Turn it on in Settings > System > Optional features.".into()
    } else {
        "There's no ssh command on this computer. Install the OpenSSH client.".into()
    }
}

/// The engine's state, from its version over SSH.
async fn probe_state(engine: &RemoteEngine, data: &Path) -> EngineState {
    let target = match target_of(engine, data) {
        Ok(target) => target,
        Err(e) => return EngineState::Unreachable { version: None, reason: e.to_string() },
    };
    let words: Vec<&str> = match engine.kind {
        RemoteKind::Docker => vec!["docker", "version", "--format", "{{json .}}"],
        RemoteKind::Podman => vec!["podman", "version", "--format", "json"],
    };
    match tokio::time::timeout(Duration::from_secs(20), target.run(&words, ssh::QUICK)).await {
        Err(_) => EngineState::Unreachable { version: None, reason: format!("{} didn't answer within 20 seconds.", engine.name) },
        Ok(Err(failure)) => EngineState::Unreachable { version: None, reason: failure.message(&engine.name) },
        Ok(Ok(out)) => match check::read_version(engine.kind, &out.stdout, &out.stderr, engine.user.as_deref()) {
            Ok(version) => EngineState::Ready { version },
            Err((reason, _)) => EngineState::Unreachable { version: None, reason },
        },
    }
}

/// Aliases from `~/.ssh/config`, for the host picker.
#[crate::telemetry::command]
pub async fn remote_ssh_hosts() -> Vec<SshHost> {
    tokio::task::spawn_blocking(config::hosts).await.unwrap_or_default()
}

/// Private keys in `~/.ssh`, for the key picker, and a key file someone chose.
#[crate::telemetry::command]
pub async fn remote_ssh_keys(path: Option<String>) -> EngineResult<Vec<KeyFile>> {
    tokio::task::spawn_blocking(move || match path {
        Some(path) => {
            let path = PathBuf::from(path.trim());
            if !path.is_absolute() || !path.is_file() {
                return Err(EngineError::InvalidInput(format!("There's no file at {}.", path.display())));
            }
            Ok(vec![ssh::inspect_key(&path)])
        }
        None => Ok(config::ssh_dir().map(|d| ssh::keys(&d)).unwrap_or_default()),
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
}

/// The connection test, streamed: each step as it resolves, then the verdict. What the host's
/// `info` said is kept with every saved engine this connection reaches, and for adding a new one.
#[crate::telemetry::command]
pub async fn remote_engine_test(state: State<'_, AppState>, draft: Draft, job_id: String, on_report: Channel<Report>) -> EngineResult<Report> {
    let checked = draft.check()?;
    let token = state.start_job(&job_id)?;
    let data = state.data_dir();
    let mut send = |report: &Report| drop(on_report.send(report.clone()));
    let report = check::run(&checked, &data, &token, &mut send).await;
    state.finish_job(&job_id);
    keep_facts(&checked, &report);
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "remote.tested",
        format_args!("Tested {}", checked.name),
        &[
            ("quayside.engine", checked.kind.display_name().into()),
            ("outcome", report.verdict.as_ref().map(|v| format!("{:?}", v.status).to_lowercase()).unwrap_or_default()),
        ],
    );
    Ok(report)
}

/// What the last tests read of each host's `info`, by the connection they tested, so adding the
/// engine keeps what its test found instead of asking the host again.
static TESTED: Mutex<Vec<(Checked, HostFacts)>> = Mutex::new(Vec::new());
const TESTED_KEPT: usize = 8;

/// Keeps what a test read of the host's `info`: with every saved engine this connection reaches,
/// and for adding a new one.
pub(crate) fn keep_facts(checked: &Checked, report: &Report) {
    let Some(facts) = &report.facts else { return };
    remember_tested(checked, facts);
    for saved in super::list().into_iter().filter(|e| same_connection(&checked_of(e), checked)) {
        if let Err(e) = super::set_facts(&saved.id, Some(facts.clone())) {
            crate::telemetry::warn("Remote engine · facts", &saved.name, &e.to_string());
        }
    }
}

/// Whether two drafts reach the same engine the same way, whatever they're called.
fn same_connection(a: &Checked, b: &Checked) -> bool {
    a.kind == b.kind && a.host.eq_ignore_ascii_case(&b.host) && a.user == b.user && a.port == b.port && a.identity == b.identity
}

fn remember_tested(checked: &Checked, facts: &HostFacts) {
    let mut tested = TESTED.lock_safe();
    tested.retain(|(c, _)| !same_connection(c, checked));
    tested.push((checked.clone(), facts.clone()));
    if tested.len() > TESTED_KEPT {
        tested.remove(0);
    }
}

/// The facts a test of this connection read, or those the engine being changed has when its
/// connection stays the same.
fn facts_for(checked: &Checked, previous: Option<&RemoteEngine>) -> Option<HostFacts> {
    let tested = TESTED.lock_safe().iter().rev().find(|(c, _)| same_connection(c, checked)).map(|(_, f)| f.clone());
    tested.or_else(|| previous.filter(|p| same_connection(&checked_of(p), checked)).and_then(|p| p.facts.clone()))
}

/// Records the host key with this fingerprint in Quayside's own known_hosts, after asking the host
/// for its key again: only the key the person saw is trusted.
#[crate::telemetry::command]
pub async fn remote_engine_trust(state: State<'_, AppState>, draft: Draft, fingerprint: String) -> EngineResult<ssh::HostKey> {
    let checked = draft.check()?;
    let data = state.data_dir();
    let client = ssh::client().ok_or_else(|| EngineError::NotReady { engine: checked.name.clone(), detail: no_client() })?;
    let target = checked.target(client, &data);
    let lines = match ssh::probe(&target, &super::scratch_dir(&data)).await {
        Ok(ssh::Probe::New(lines)) => lines,
        Ok(ssh::Probe::Known) => return Err(EngineError::InvalidInput(format!("{} is trusted already. Test again.", checked.name))),
        Err(failure) => return Err(EngineError::Command { message: failure.message(&checked.name), detail: failure.fix(target.key.as_deref()) }),
    };
    let known = super::known_hosts(&data);
    let result = tokio::task::spawn_blocking(move || ssh::trust(&known, &lines, &fingerprint)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    let trusted = result.map_err(EngineError::InvalidInput);
    crate::telemetry::outcome("remote.host_trusted", format_args!("Trust {}'s host key", checked.name), &[], &trusted);
    trusted
}

/// Saves a tested engine (a new one, or changes to `id`), makes its Docker context or Podman
/// connection for your terminal, and switches to it when `use_now` says so.
#[crate::telemetry::command]
pub async fn remote_engine_add(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: Draft,
    id: Option<String>,
    socket: Option<String>,
    use_now: bool,
) -> EngineResult<Overview> {
    let checked = draft.check()?;
    let socket = socket.map(|s| uri::remote_path(&s)).transpose()?;
    let existing = super::list();
    let previous = match &id {
        Some(id) => Some(existing.iter().find(|e| &e.id == id).cloned().ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?),
        None => None,
    };
    if existing.iter().any(|e| Some(&e.id) != id.as_ref() && e.name.eq_ignore_ascii_case(&checked.name)) {
        return Err(EngineError::InvalidInput(format!("There's already a remote engine called {}. Choose another name.", checked.name)));
    }
    if let Some(previous) = &previous
        && active_remote(&state).as_deref() == Some(previous.id.as_str())
    {
        return Err(EngineError::InvalidInput(format!("{} is the engine in use. Switch to another engine, then change it.", previous.name)));
    }
    let mut engine = RemoteEngine {
        id: previous.as_ref().map(|p| p.id.clone()).unwrap_or_else(|| super::new_id(&existing)),
        name: checked.name.clone(),
        kind: checked.kind,
        host: checked.host.clone(),
        user: checked.user.clone(),
        port: checked.port,
        identity: checked.identity.clone(),
        socket: socket.or_else(|| previous.as_ref().and_then(|p| p.socket.clone())),
        terminal: None,
        added_ms: previous.as_ref().map(|p| p.added_ms).unwrap_or_else(now_ms),
        forward_apps: previous.as_ref().map(|p| p.forward_apps.clone()).unwrap_or_default(),
        facts: facts_for(&checked, previous.as_ref()),
    };
    // A changed engine's old context goes first, so a rename doesn't leave one behind.
    if let Some(previous) = &previous {
        remove_terminal(previous).await;
    }
    super::save(engine.clone())?;
    engine.terminal = add_terminal(&engine).await;
    super::save(engine.clone())?;
    set_state(&engine.id, EngineState::Ready { version: String::new() });
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "remote.added",
        format_args!("Added {}", engine.name),
        &[("quayside.engine", engine.kind.display_name().into())],
    );
    if use_now {
        select(&app, &state, &engine).await?;
    }
    Ok(overview(&state).await)
}

const PODMAN_FALLBACKS: &[&str] = &[r"C:\Program Files\RedHat\Podman\podman.exe", "/opt/podman/bin/podman"];

/// Makes the Docker context or Podman connection for your terminal; its name when Quayside made it.
async fn add_terminal(engine: &RemoteEngine) -> Option<String> {
    let name = contexts::terminal_name(&engine.name);
    let made = match engine.kind {
        RemoteKind::Docker => {
            let config = crate::dockerapi::docker_config_dir()?;
            contexts::add_docker_context(&config, &name, &engine.url(), &engine.name)
        }
        RemoteKind::Podman => {
            let podman = crate::engine::cli::find_executable("podman", PODMAN_FALLBACKS)?;
            contexts::add_podman_connection(&podman, &name, &engine.url(), &[]).await
        }
    };
    match made {
        Ok(true) => Some(name),
        Ok(false) => None,
        Err(e) => {
            crate::telemetry::warn("Remote engine · terminal", &engine.name, &e);
            None
        }
    }
}

async fn remove_terminal(engine: &RemoteEngine) {
    let Some(name) = &engine.terminal else { return };
    let result = match engine.kind {
        RemoteKind::Docker => match crate::dockerapi::docker_config_dir() {
            Some(config) => contexts::remove_docker_context(&config, name),
            None => Ok(()),
        },
        RemoteKind::Podman => match crate::engine::cli::find_executable("podman", PODMAN_FALLBACKS) {
            Some(podman) => contexts::remove_podman_connection(&podman, name, &[]).await,
            None => Ok(()),
        },
    };
    if let Err(e) = result {
        crate::telemetry::warn("Remote engine · terminal", &engine.name, &e);
    }
}

/// Removes a remote engine, with the context or connection Quayside made for it. The engine in
/// use can't be removed: switch to another first.
#[crate::telemetry::command]
pub async fn remote_engine_remove(state: State<'_, AppState>, id: String) -> EngineResult<Overview> {
    let engine = super::get(&id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
    if active_remote(&state).as_deref() == Some(id.as_str()) {
        return Err(EngineError::InvalidInput(format!("{} is the engine in use. Switch to another engine, then remove it.", engine.name)));
    }
    remove_terminal(&engine).await;
    forward::stop(&id);
    heartbeat::stop(&id);
    super::unplace(&id);
    if let Ok(target) = target_of(&engine, &state.data_dir()) {
        close_shared(&target).await;
    }
    super::forget(&id)?;
    STATES.lock_safe().as_mut().map(|m| m.remove(&id));
    crate::telemetry::event(crate::telemetry::Level::Info, "remote.removed", format_args!("Removed {}", engine.name), &[]);
    Ok(overview(&state).await)
}

/// Ends a shared SSH connection (macOS and Linux), rather than leaving it to time out.
async fn close_shared(target: &Target) {
    if target.control.is_none() {
        return;
    }
    let mut args = target.options(Mode::Normal);
    args.extend(["-O".into(), "exit".into(), "--".into(), target.destination()]);
    let _ = crate::engine::cli::capture(&target.ssh, &args, Duration::from_secs(10)).await;
}

/// Switches to a remote engine.
#[crate::telemetry::command]
pub async fn remote_engine_select(app: AppHandle, state: State<'_, AppState>, id: String) -> EngineResult<ActiveEngine> {
    let engine = super::get(&id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
    select_recorded(&app, &state, &engine).await
}

/// Switches to `engine` and records the outcome, for the window and for `quayside engine use`.
pub async fn select_recorded(app: &AppHandle, state: &AppState, engine: &RemoteEngine) -> EngineResult<ActiveEngine> {
    let result = select(app, state, engine).await;
    crate::telemetry::outcome("engine.selected", format_args!("Use {}", engine.name), &[("quayside.engine", engine.kind.display_name().into())], &result);
    result
}

/// The backend for a remote engine, with its endpoint serving. Docker Engine needs this
/// computer's docker CLI; Podman's commands run on the host.
pub async fn backend(engine: &RemoteEngine, data: &Path) -> EngineResult<Backend> {
    let target = target_of(engine, data)?;
    let host_name = check::resolve_host(&target).await.unwrap_or_else(|| engine.host.clone());
    let place = RemoteRef { id: engine.id.clone(), name: engine.name.clone(), host: host_name };
    let program = engine.kind.program();
    let dial: Vec<String> = [program, "system", "dial-stdio"].iter().map(|w| w.to_string()).collect();
    let dial = target.command(Mode::Normal, &dial, false);
    let started = forward::start(&engine.id, forward::address(&engine.id), target.ssh.clone(), dial, &engine.name).await;
    let backend = match engine.kind {
        RemoteKind::Docker => {
            let docker = docker_cli(data).ok_or_else(|| EngineError::NotReady {
                engine: engine.name.clone(),
                detail: "Quayside drives Docker Engine on another computer with this computer's docker CLI, and there isn't one. Install Docker tools in Settings > Engines, then try again.".into(),
            })?;
            let forwarder = started.map_err(|e| EngineError::Io(format!("Quayside couldn't open the endpoint for {}: {e}", engine.name)))?;
            if let Err(e) = forwarder.upstream.warm().await {
                forward::stop(&engine.id);
                let reason = match target.run(&["true"], ssh::QUICK).await {
                    Err(failure) => failure.message(&engine.name),
                    Ok(_) => format!("docker system dial-stdio on {} didn't answer: {e}", engine.name),
                };
                return Err(EngineError::NotReady { engine: engine.name.clone(), detail: reason });
            }
            Backend { kind: engine.kind.engine(), exe: docker, prefix: vec!["--host".into(), forwarder.docker_host()] }
        }
        RemoteKind::Podman => {
            if let Err(e) = &started {
                crate::telemetry::warn("Remote engine · listen", &engine.name, &e.to_string());
            }
            let mut prefix = target.options(Mode::Normal);
            prefix.extend(["-T".into(), "--".into(), target.destination(), program.into()]);
            Backend { kind: engine.kind.engine(), exe: target.ssh.clone(), prefix }
        }
    };
    super::place(&backend.prefix, place);
    Ok(backend)
}

/// Switches to `engine` once it answers, then follows its latency.
async fn select(app: &AppHandle, state: &AppState, engine: &RemoteEngine) -> EngineResult<ActiveEngine> {
    let data = state.data_dir();
    let backend = match backend(engine, &data).await {
        Ok(backend) => backend,
        Err(e) => {
            set_state(&engine.id, EngineState::Unreachable { version: None, reason: e.detail().map(str::to_string).unwrap_or_else(|| e.to_string()) });
            return Err(e);
        }
    };
    if let Err(e) = backend.containers().await {
        forward::stop(&engine.id);
        let reason = e.detail().map(|d| format!("{e} {d}")).unwrap_or_else(|| e.to_string());
        set_state(&engine.id, EngineState::Unreachable { version: None, reason: reason.clone() });
        return Err(EngineError::NotReady { engine: engine.name.clone(), detail: reason });
    }
    let active = state.activate(app, backend);
    let version = state_of(&engine.id).and_then(|(s, _)| match s {
        EngineState::Ready { version } => Some(version),
        _ => None,
    });
    set_state(&engine.id, EngineState::Ready { version: version.unwrap_or_default() });
    if let Ok(target) = target_of(engine, &data) {
        heartbeat::start(app.clone(), engine.id.clone(), target);
    }
    // The apps whose ports this engine keeps forwarded get them again.
    ports::engine_ready(app, engine, &active);
    Ok(active)
}

/// At startup, the remote engine chosen last time, when it answers. When it doesn't, no engine is
/// chosen, and the Welcome page shows it with the reason.
pub async fn restore(app: &AppHandle, state: &AppState, id: &str) -> Option<ActiveEngine> {
    let engine = super::get(id)?;
    select(app, state, &engine).await.ok()
}

/// Called whenever the engine in use changes: a remote engine that isn't in use anymore stops its
/// endpoint, readings and port forwards.
pub fn activated(previous: Option<&Backend>, next: &Backend) {
    let Some(previous) = previous.filter(|p| p.prefix != next.prefix) else { return };
    if let super::Location::Remote(remote) = previous.location() {
        forward::stop(&remote.id);
        heartbeat::stop(&remote.id);
        ports::engine_changed(&remote.id);
    }
}

/// On exit: endpoints, readings and port forwards stop.
pub fn shut_down() {
    forward::stop_all();
    heartbeat::stop_all();
    ports::stop_all();
}
