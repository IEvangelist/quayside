//! Remote engines: Docker Engine or Podman on another computer, reached over SSH
//! (docs/specs/w2-remote-engines.md; for people, website/content/docs/engines.md#remote-engines).
//!
//! `EngineKind` stays as it is. A remote engine is a `Backend` whose location is a host:
//! `Backend::location` reads it from how the backend reaches the engine, through the table here.
//! Quayside makes every SSH connection itself, the way `ssh` describes (`ssh`), and never prompts.
//!
//! - Docker Engine: this computer's docker CLI talks to a pipe Quayside serves for the engine
//!   (`forward`), which carries each request over `ssh … docker system dial-stdio` and reuses
//!   connections. Builds, copies and terminals work as they do here.
//! - Podman: Podman's client can't reach a pipe on Windows, so its commands run on the host over SSH,
//!   each word quoted for the host's shell (`uri::quote`). The same kind of pipe serves Docker
//!   clients through `podman system dial-stdio`, and Quayside's own reads of lists and use go over
//!   its kept connections in Podman's API (`reads`), so polling doesn't sign in again each time.
//!
//! The Engines page's glances at a remote engine that isn't in use read it through its API over
//! connections of their own, kept while the glances go on (`reads`).
//!
//! For your own terminal, Quayside also makes a Docker context (`quayside-<name>`, host `ssh://…`)
//! or a Podman connection, and removes it with the engine (`contexts`).
//!
//! A port the engine publishes on its host can be forwarded to this computer's loopback addresses
//! over SSH, one port or every port of an app (`ports`, docs/specs/remote-ports.md).

pub mod check;
pub mod commands;
pub mod config;
pub mod contexts;
pub mod forward;
pub mod heartbeat;
pub mod info;
pub mod ports;
pub mod reads;
pub mod ssh;
pub mod uri;

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};

use super::{
    Backend,
    compose::{MountKind, Project},
    error::{EngineError, EngineResult},
    model::{Capability, EngineKind, Support},
};
use crate::locks::LockExt;

/// Which engine runs on the host.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum RemoteKind {
    Docker,
    Podman,
}

impl RemoteKind {
    pub fn engine(self) -> EngineKind {
        match self {
            RemoteKind::Docker => EngineKind::Docker,
            RemoteKind::Podman => EngineKind::Podman,
        }
    }

    /// The engine's CLI on the host.
    pub fn program(self) -> &'static str {
        match self {
            RemoteKind::Docker => "docker",
            RemoteKind::Podman => "podman",
        }
    }

    pub fn display_name(self) -> &'static str {
        self.engine().display_name()
    }
}

/// How ssh signs in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Identity {
    /// What ssh would use anyway: the agent, and keys from `~/.ssh/config` or its defaults.
    Agent,
    /// One key file, offered alone.
    Key { path: String },
}

/// A remote engine as Quayside keeps it, in `remote-engines.json` in its data folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEngine {
    /// Eight hex digits, for file and pipe names.
    pub id: String,
    pub name: String,
    pub kind: RemoteKind,
    /// A host name, an address, or an alias from `~/.ssh/config`.
    pub host: String,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    pub identity: Identity,
    /// Podman's API socket on the host, from `podman info`, for its Podman connection.
    #[serde(default)]
    pub socket: Option<String>,
    /// The Docker context or Podman connection Quayside made for your terminal, removed with the
    /// engine. None when it made none (or found one of that name it didn't make).
    #[serde(default)]
    pub terminal: Option<String>,
    #[serde(default)]
    pub added_ms: u64,
    /// Apps whose published ports Quayside keeps forwarded to this computer while the engine is
    /// in use (Forward This App's Ports, `ports`), by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_apps: Vec<String>,
    /// What its host's `info` said the last time a test read it, for the portability check. None
    /// until a test reads it (engines added before Quayside kept it have none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<info::HostFacts>,
}

impl RemoteEngine {
    /// `dev@build-box:2222`.
    pub fn label(&self) -> String {
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("{}{port}", uri::destination(self.user.as_deref(), &uri::url_host(&self.host)))
    }

    /// `ssh://dev@build-box:2222`, with Podman's socket path for a Podman connection.
    pub fn url(&self) -> String {
        let path = if self.kind == RemoteKind::Podman { self.socket.as_deref() } else { None };
        uri::ssh_url(self.user.as_deref(), &self.host, self.port, path)
    }

    pub fn key(&self) -> Option<PathBuf> {
        match &self.identity {
            Identity::Key { path } => Some(PathBuf::from(path)),
            Identity::Agent => None,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    version: u32,
    engines: Vec<RemoteEngine>,
}

const FILE: &str = "remote-engines.json";
const VERSION: u32 = 1;

static DATA: OnceLock<PathBuf> = OnceLock::new();
/// Held for each read, change and write of the file, so two changes can't lose one.
static SAVING: Mutex<()> = Mutex::new(());

/// Where Quayside keeps remote engines: its data folder.
pub fn init(data_dir: &Path) {
    let _ = DATA.set(data_dir.to_path_buf());
}

pub fn data_dir() -> PathBuf {
    DATA.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("quayside-remote"))
}

/// Quayside's own known_hosts: the host keys people trusted in Quayside.
pub fn known_hosts(data_dir: &Path) -> PathBuf {
    data_dir.join("remote").join("known_hosts")
}

/// Where a probe writes a new host key before anyone trusts it.
pub fn scratch_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("remote").join("probe")
}

pub fn load_from(dir: &Path) -> Vec<RemoteEngine> {
    crate::persist::load_json::<Saved>(&dir.join(FILE)).map(|s| s.engines).unwrap_or_default()
}

fn save_to(dir: &Path, engines: &[RemoteEngine]) -> EngineResult<()> {
    let saved = Saved { version: VERSION, engines: engines.to_vec() };
    crate::persist::write_json(&dir.join(FILE), &saved).map_err(|e| EngineError::Io(format!("Quayside couldn't save its remote engines: {e}")))
}

pub fn list() -> Vec<RemoteEngine> {
    load_from(&data_dir())
}

pub fn get(id: &str) -> Option<RemoteEngine> {
    list().into_iter().find(|e| e.id == id)
}

/// Adds an engine, or replaces the one with its id. Names are unique.
pub fn save(engine: RemoteEngine) -> EngineResult<()> {
    let _saving = SAVING.lock_safe();
    let dir = data_dir();
    let mut engines = load_from(&dir);
    if engines.iter().any(|e| e.id != engine.id && e.name.eq_ignore_ascii_case(&engine.name)) {
        return Err(EngineError::InvalidInput(format!("There's already a remote engine called {}. Choose another name.", engine.name)));
    }
    match engines.iter_mut().find(|e| e.id == engine.id) {
        Some(existing) => *existing = engine,
        None => engines.push(engine),
    }
    save_to(&dir, &engines)
}

pub fn forget(id: &str) -> EngineResult<()> {
    let _saving = SAVING.lock_safe();
    let dir = data_dir();
    let mut engines = load_from(&dir);
    engines.retain(|e| e.id != id);
    save_to(&dir, &engines)
}

/// Changes the saved engine `id` in place, and returns it as saved.
pub fn update(id: &str, change: impl FnOnce(&mut RemoteEngine)) -> EngineResult<RemoteEngine> {
    let _saving = SAVING.lock_safe();
    let dir = data_dir();
    let mut engines = load_from(&dir);
    let engine = engines.iter_mut().find(|e| e.id == id).ok_or_else(|| EngineError::InvalidInput("That remote engine is gone.".into()))?;
    change(engine);
    let saved = engine.clone();
    save_to(&dir, &engines)?;
    Ok(saved)
}

/// Keeps what a test read of an engine's host, changing nothing else about it. False when the
/// engine is gone.
pub fn set_facts(id: &str, facts: Option<info::HostFacts>) -> EngineResult<bool> {
    let _saving = SAVING.lock_safe();
    let dir = data_dir();
    let mut engines = load_from(&dir);
    let Some(engine) = engines.iter_mut().find(|e| e.id == id) else { return Ok(false) };
    engine.facts = facts;
    save_to(&dir, &engines).map(|()| true)
}

/// A new engine's id: eight hex digits no other engine has.
pub fn new_id(taken: &[RemoteEngine]) -> String {
    loop {
        let id = format!("{:08x}", crate::telemetry::random_u64() as u32);
        if !taken.iter().any(|e| e.id == id) {
            return id;
        }
    }
}

// ───────────── Where a backend's engine runs ─────────────

/// A remote engine as the rest of Quayside sees it: on the active engine, in events and in the UI.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRef {
    pub id: String,
    pub name: String,
    /// The host's name or address as a browser reaches it, for port links: the HostName an alias
    /// in `~/.ssh/config` stands for.
    pub host: String,
}

/// Where an engine runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Here,
    Remote(RemoteRef),
}

/// The backends built for remote engines, by their prefix, which is unique to each.
static PLACES: Mutex<Vec<(Vec<String>, RemoteRef)>> = Mutex::new(Vec::new());

/// Notes that backends with `prefix` reach the remote engine `place`.
pub fn place(prefix: &[String], remote: RemoteRef) {
    let mut places = PLACES.lock_safe();
    places.retain(|(p, r)| p != prefix && r.id != remote.id);
    places.push((prefix.to_vec(), remote));
}

/// Forgets a remote engine's backends.
pub fn unplace(id: &str) {
    PLACES.lock_safe().retain(|(_, r)| r.id != id);
}

pub fn location_of(prefix: &[String]) -> Location {
    if prefix.is_empty() {
        return Location::Here;
    }
    PLACES.lock_safe().iter().find(|(p, _)| p == prefix).map_or(Location::Here, |(_, r)| Location::Remote(r.clone()))
}

/// Whether two backends reach the same engine: the same kind, on the same computer. Docker Engine
/// here and Docker Engine on another computer are two engines, with containers of their own.
pub fn same_engine(a: &Backend, b: &Backend) -> bool {
    a.kind == b.kind && a.remote().map(|r| r.id) == b.remote().map(|r| r.id)
}

/// Whether a backend runs its engine's commands on the host itself, through `ssh` (Podman).
pub fn over_ssh(backend: &Backend) -> bool {
    backend.exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("ssh"))
}

/// An SSH backend's full argument list: its prefix, then each word quoted for the host's shell.
/// Interactive commands (`exec -it`, `run -it`) get a terminal on the host too.
pub fn ssh_argv(prefix: &[String], args: Vec<String>) -> Vec<String> {
    let interactive = matches!(args.first().map(String::as_str), Some("exec" | "run"))
        && args.iter().skip(1).take_while(|a| a.starts_with('-')).any(|a| matches!(a.as_str(), "-it" | "-ti" | "-t" | "--tty"));
    prefix.iter().map(|p| if interactive && p == "-T" { "-tt".to_string() } else { p.clone() }).chain(args.iter().map(|a| uri::quote(a))).collect()
}

/// What a remote engine can't do because it isn't on this computer. These override the engine's
/// usual capabilities (`Detection::notes`).
pub fn notes(engine: &RemoteEngine) -> Vec<Capability> {
    let name = &engine.name;
    let host = &engine.host;
    let no = |feature: &'static str, reason: String| Capability { feature, support: Support::Unsupported { reason } };
    let mut notes = vec![
        no("mounts.local", format!("Folders on this computer don't reach {name}. Use a named volume, or a folder on {host} like /srv/app.")),
        no("engine.data", format!("{name} keeps its images and volumes on {host}. Move them there with the engine's own settings.")),
        no("engine.resources", format!("{name} gets its CPU and memory from {host}. Set them there.")),
        no("engine.restart", format!("Restart the engine on {host}, for example with sudo systemctl restart {}.", engine.kind.program())),
        no("stats.energy", format!("{name} runs on another computer, so Quayside can't estimate the energy its containers use.")),
    ];
    if engine.kind == RemoteKind::Podman {
        let why = format!("Podman on {name} runs its commands on {host}, so files on this computer don't reach it.");
        notes.push(no("builds.context", format!("{why} Build there, or use Docker Engine on {host}.")));
        notes.push(no("files.local", format!("{why} Copy files with Docker Engine on {host}, or with scp.")));
        notes.push(no("containers.debug.copy", why));
        notes.push(no(
            crate::podman::QUADLET,
            format!("Quayside writes systemd units only for Podman on this computer or in its machine. On {host}, put the unit in ~/.config/containers/systemd yourself."),
        ));
        notes.push(no(
            crate::podman::CHECKPOINT,
            format!("Quayside checkpoints containers only with Podman on this computer. On {host}, run podman container checkpoint yourself."),
        ));
    }
    notes
}

/// The Docker API endpoint's route to a remote engine: the engine's own endpoint (`forward`), which
/// carries connections over SSH. `None` for an engine on this computer.
pub fn route_for(backend: &Backend) -> Option<EngineResult<crate::dockerapi::upstream::Route>> {
    let place = backend.remote()?;
    Some(match forward::running(&place.id) {
        Some(endpoint) => Ok(crate::dockerapi::upstream::Route::Socket(endpoint.address.clone())),
        None => Err(EngineError::Unsupported(format!(
            "Quayside's endpoint for {} isn't running, so Docker clients can't reach it. Choose it again in Quayside.",
            place.name
        ))),
    })
}

/// Why `feature` is unsupported on a remote engine, from `notes`.
pub fn refusal(backend: &Backend, feature: &str) -> Option<EngineError> {
    let Location::Remote(remote) = backend.location() else { return None };
    let engine = get(&remote.id)?;
    notes(&engine).into_iter().find(|c| c.feature == feature).and_then(|c| match c.support {
        Support::Unsupported { reason } => Some(EngineError::Unsupported(reason)),
        Support::Available => None,
    })
}

/// Paths on this computer can't reach an engine whose commands run on its host.
pub fn local_files_refusal(backend: &Backend) -> EngineError {
    refusal(backend, "files.local")
        .unwrap_or_else(|| EngineError::Unsupported("This engine runs on another computer, so files on this one don't reach it.".into()))
}

/// A volume's source on a remote engine: a named volume, or an absolute path on the host. A path
/// on this computer (`C:\…`, `\\server\…`, `./data`) can't be mounted there.
pub fn mount_source(remote: &RemoteRef, source: String) -> EngineResult<String> {
    let named = !source.contains(['/', '\\', ':']) && !source.starts_with(['.', '~']);
    if named || source.starts_with('/') && !source.starts_with("//") {
        return Ok(source);
    }
    Err(EngineError::InvalidInput(format!(
        "\"{source}\" is a folder on this computer, which {} can't reach. Use a named volume, or a folder on {} like /srv/app.",
        remote.name, remote.host
    )))
}

/// Whether a bind's source is a folder on this computer rather than a path on a remote engine's
/// host: a relative or Windows path, a network share, or one inside the app's folder (`dir`) or
/// your home folder. Compose resolves `./data` against the compose file's folder here, so that's
/// this computer's too. Absolute paths elsewhere are paths on the host.
pub fn local_source(source: &str, dir: Option<&str>, home: Option<&Path>) -> bool {
    let path = Path::new(source);
    !source.starts_with('/')
        || source.starts_with("//")
        || dir.is_some_and(|dir| !dir.is_empty() && (path.starts_with(dir) || source.starts_with(dir)))
        || home.is_some_and(|h| path.starts_with(h))
}

/// Compose resolves `./data` against the compose file's folder on this computer, so on a remote
/// engine a bind mount from there, or from your home folder, would mount an empty folder on the
/// host. That's refused with the reason; absolute paths elsewhere are paths on the host.
pub fn check_project_mounts(remote: &RemoteRef, project: &Project) -> EngineResult<()> {
    let home = config::home();
    for service in &project.services {
        for mount in service.mounts.iter().filter(|m| m.kind == MountKind::Bind) {
            let Some(source) = mount.source.as_deref() else { continue };
            if local_source(source, Some(&project.dir), home.as_deref()) {
                return Err(EngineError::Unsupported(format!(
                    "{} mounts {source} from this computer, which {} can't reach. Use a named volume, or a folder on {}.",
                    service.name, remote.name, remote.host
                )));
            }
        }
    }
    Ok(())
}
