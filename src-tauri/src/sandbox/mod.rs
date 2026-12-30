//! Sandboxes: a container with its own kernel (gVisor, Kata, libkrun or an Apple VM), no network
//! unless the user lists hosts, host folders only when named (read-only unless marked writable),
//! and a review of all of that before it first starts. One sandbox can be handed to an agent
//! through MCP, where it's the grant scope `sandbox:<id>` and the agent gets nothing else.
//!
//! The isolation comes from the engine Quayside already runs (docs/sandboxes.md, option 1). The
//! definitions, the review, the egress policy and the hand-off don't depend on that, so a
//! sandbox backed by a VM Quayside runs itself can use them unchanged.
//!
//! For coding agents (docs/specs/w3-sandboxes-v2.md): a sandbox can start from an agent preset or a
//! `devcontainer.json`, get keys from the credential store in its environment, open ports on
//! 127.0.0.1, run under CPU, memory, swap and process limits, keep snapshots of its disk, and record
//! what happens in it (`flight`, `recorder`), with a request to you when it tries a host it can't reach.

pub mod devcontainer;
pub mod egress;
pub mod flight;
pub mod isolation;
pub mod keys;
#[cfg(test)]
pub(crate) mod live;
pub mod microvm;
pub mod ports;
pub mod presets;
pub mod recorder;
pub mod snapshots;

use std::{
    path::{Component, Path},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

pub use self::{devcontainer::EnvPair, ports::Port, snapshots::Snapshot};
use self::{
    egress::Network,
    flight::{Event, Masker},
    isolation::{Isolation, IsolationKind},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ContainerAction, EnvVar, ObjectType, PULL_TIMEOUT, RunSpec, VolumeSpec, cli,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
        stoppable,
    },
    locks::LockExt,
    persist,
    state::AppState,
    streams::{Signal, stream_lines},
};

const FILE: &str = "sandboxes.json";
/// The label on a sandbox's container, and on its egress gateway.
pub const LABEL: &str = "dev.quayside.sandbox";
pub const LABEL_EGRESS: &str = "dev.quayside.sandbox-egress";
const MAX_SANDBOXES: usize = 100;
const MAX_SHARES: usize = 16;
const MAX_ENV: usize = 32;
const MAX_INSTALL: usize = 2_000;
/// The sandbox's first process: it waits, and exits as soon as it's asked to stop. Needs `/bin/sh`.
const KEEP_ALIVE: &str = "trap 'exit 0' TERM INT; while :; do sleep 3600 & wait $!; done";
/// Where an agent's MCP relay finds its hand-off key.
pub const KEY_ENV: &str = "QUAYSIDE_SANDBOX_KEY";
/// How long an install command may run.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long a devcontainer's Dockerfile may take to build.
const BUILD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Who did something, as the flight record names them.
pub const BY_YOU: &str = "You";
pub const BY_CLI: &str = "You, from the command line";
pub const BY_INSTALL: &str = "Quayside's install step";

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

// ───────────── What's saved ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    /// A folder on this computer.
    pub host: String,
    /// Where the sandbox sees it.
    pub target: String,
    /// Read-only unless the user said otherwise.
    #[serde(default)]
    pub writable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    /// SHA-256 of the key the agent holds. The key itself is shown once and never saved.
    pub key_sha256: String,
    /// Which agent's configuration it was made for: vscode, cli or claude.
    pub agent: String,
    pub since_ms: u64,
}

/// What a sandbox may use. Unset is the engine's default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// Swap on top of memory: 0 is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_mb: Option<u64>,
    /// The most processes it runs at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids: Option<u32>,
}

fn megabytes(mb: u64) -> String {
    if mb >= 1024 && mb.is_multiple_of(1024) { format!("{} GB", mb / 1024) } else { format!("{mb} MB") }
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        *self == Limits::default()
    }

    pub fn validate(&self, engine: EngineKind) -> EngineResult<()> {
        let bad = |m: &str| Err(EngineError::InvalidInput(m.into()));
        if self.cpus.is_some_and(|c| !(0.1..=256.0).contains(&c)) {
            return bad("CPUs run from 0.1 to 256.");
        }
        if self.memory_mb.is_some_and(|m| !(64..=1 << 20).contains(&m)) {
            return bad("Memory runs from 64 MB to 1 TB.");
        }
        if self.swap_mb.is_some() && self.memory_mb.is_none() {
            return bad("Set memory before swap: swap is counted on top of it.");
        }
        if self.swap_mb.is_some_and(|s| s > 1 << 20) {
            return bad("Swap can be at most 1 TB.");
        }
        if self.pids.is_some_and(|p| !(16..=4_194_304).contains(&p)) {
            return bad("Allow from 16 to 4,194,304 processes.");
        }
        if engine == EngineKind::Apple && (self.swap_mb.is_some() || self.pids.is_some()) {
            return Err(EngineError::Unsupported("Apple's containers take CPU and memory limits only.".into()));
        }
        Ok(())
    }

    fn apply(&self, spec: &mut RunSpec) {
        spec.cpus = self.cpus;
        spec.memory_bytes = self.memory_mb.map(|m| m << 20);
        spec.memory_swap_bytes = match (self.memory_mb, self.swap_mb) {
            (Some(memory), Some(swap)) => Some((memory + swap) << 20),
            _ => None,
        };
        spec.pids_limit = self.pids;
    }

    /// The limits in a sentence, for the review.
    pub fn sentence(&self) -> Option<String> {
        let mut uses = Vec::new();
        if let Some(cpus) = self.cpus {
            uses.push(format!("up to {} CPU{}", (cpus * 100.0).round() / 100.0, if cpus == 1.0 { "" } else { "s" }));
        }
        if let Some(memory) = self.memory_mb {
            let swap = match self.swap_mb {
                Some(0) => " with no swap".to_string(),
                Some(swap) => format!(" plus {} of swap", megabytes(swap)),
                None => String::new(),
            };
            uses.push(format!("{} of memory{swap}", megabytes(memory)));
        }
        let processes = self.pids.map(|p| format!("run at most {p} processes"));
        match (uses.is_empty(), processes) {
            (true, None) => None,
            (true, Some(p)) => Some(format!("It can {p}.")),
            (false, None) => Some(format!("It can use {}.", and_list(&uses))),
            (false, Some(p)) => Some(format!("It can use {}, and {p}.", and_list(&uses))),
        }
    }

    /// `update` arguments that put these limits on an existing container. An unset limit stays as it is.
    pub fn update_args(&self, container: &str) -> Vec<String> {
        let mut args = vec!["update".to_string()];
        if let Some(cpus) = self.cpus {
            args.extend(["--cpus".into(), format!("{}", (cpus * 1000.0).round() / 1000.0)]);
        }
        if let Some(memory) = self.memory_mb {
            args.extend(["--memory".into(), format!("{memory}m")]);
            if let Some(swap) = self.swap_mb {
                args.extend(["--memory-swap".into(), format!("{}m", memory + swap)]);
            }
        }
        if let Some(pids) = self.pids {
            args.extend(["--pids-limit".into(), pids.to_string()]);
        }
        args.push(container.to_string());
        args
    }
}

/// Where a sandbox made from a devcontainer.json came from, and the Dockerfile it builds, if any.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DevSource {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dockerfile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build_args: Vec<EnvPair>,
    /// SHA-256 of the Dockerfile that was reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Features it asked for, which weren't installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

/// A sandbox that runs an MCP server for the gateway (`crate::gateway`): its container's first
/// process is the server, with its input kept open for the gateway to attach to, and its keys come
/// from that server's own place in the credential store, so no other sandbox or server gets them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Serves {
    /// The gateway's id for the server.
    pub server: String,
    /// Replaces the image's entrypoint, when set (`npx`, `uvx`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    /// The command after the entrypoint. Empty, with no entrypoint, runs the image's own command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Why it runs on the engine's kernel rather than one of its own, when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sandbox {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub image: String,
    /// What `--runtime` gets. None for Apple's containers, which are VMs already.
    #[serde(default)]
    pub runtime: Option<String>,
    pub isolation: IsolationKind,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub shares: Vec<Share>,
    pub created_ms: u64,
    /// The policy the user approved on the review screen. Any other one needs reviewing again.
    #[serde(default)]
    pub approved: Option<String>,
    #[serde(default)]
    pub handoff: Option<Handoff>,
    /// The agent preset it started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Environment variables it gets from the credential store when its container is made. Only the
    /// names are kept here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// Ordinary environment variables, such as a devcontainer.json's containerEnv.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvPair>,
    /// Runs once inside it, after its first start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_ms: Option<u64>,
    /// Where its commands start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<Port>,
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
    /// Limits its running container couldn't take, which it gets before it next starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limits_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devcontainer: Option<DevSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshots: Vec<Snapshot>,
    /// The snapshot its container was last made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<String>,
    /// A microVM's disk, for a sandbox that runs in one Quayside starts itself (`microvm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vm: Option<microvm::VmSettings>,
    /// The MCP server it runs for the gateway, when it runs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serves: Option<Serves>,
}

impl Sandbox {
    /// It runs in a microVM Quayside starts itself, rather than on an engine.
    pub fn is_microvm(&self) -> bool {
        self.isolation == IsolationKind::MicroVm
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    sandboxes: Vec<Sandbox>,
}

/// Held for each read-modify-write of the file, never across an await.
static FILE_LOCK: Mutex<()> = Mutex::new(());

pub fn load(dir: &Path) -> Vec<Sandbox> {
    persist::load_json::<Saved>(&dir.join(FILE)).map(|s| s.sandboxes).unwrap_or_default()
}

/// Changes the saved sandboxes; nothing is written when `f` fails.
pub fn change<T>(dir: &Path, f: impl FnOnce(&mut Vec<Sandbox>) -> EngineResult<T>) -> EngineResult<T> {
    let _held = FILE_LOCK.lock_safe();
    let mut list = load(dir);
    let out = f(&mut list)?;
    persist::write_json(&dir.join(FILE), &Saved { sandboxes: list }).map_err(|e| EngineError::Io(format!("Couldn't save the sandboxes: {e}")))?;
    Ok(out)
}

/// Changes one saved sandbox, by id.
pub fn change_one<T>(dir: &Path, id: &str, f: impl FnOnce(&mut Sandbox) -> EngineResult<T>) -> EngineResult<T> {
    change(dir, |list| f(list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That sandbox was deleted.".into()))?))
}

/// A sandbox by its id or name.
pub fn find<'a>(list: &'a [Sandbox], query: &str) -> EngineResult<&'a Sandbox> {
    let query = query.trim();
    list.iter()
        .find(|s| s.id == query)
        .or_else(|| list.iter().find(|s| s.name.eq_ignore_ascii_case(query)))
        .ok_or_else(|| EngineError::InvalidInput(format!("There's no sandbox named {query}.")))
}

// ───────────── The policy and its review ─────────────

/// What a sandbox reaches beyond the first version's policy: keys from the credential store and a
/// Dockerfile built outside it. Null for a sandbox with neither, so a fingerprint from before them
/// reads the same.
fn wider(s: &Sandbox) -> Value {
    let mut extra = serde_json::Map::new();
    if !s.keys.is_empty() {
        let mut keys = s.keys.clone();
        keys.sort();
        extra.insert("keys".into(), serde_json::json!(keys));
    }
    if let Some(dev) = s.devcontainer.as_ref().filter(|d| d.dockerfile.is_some()) {
        extra.insert("build".into(), serde_json::json!([dev.dockerfile, dev.context, dev.sha256, dev.build_args]));
    }
    if let Some(serves) = &s.serves {
        let mut env = s.env.clone();
        env.sort_by(|a, b| a.key.cmp(&b.key));
        extra.insert("serves".into(), serde_json::json!([serves.server, serves.entrypoint, serves.args, env]));
    }
    if extra.is_empty() { Value::Null } else { Value::Object(extra) }
}

/// Everything the review screen shows, so approving one policy never approves another.
pub fn fingerprint(s: &Sandbox) -> String {
    let mut policy = serde_json::json!([s.engine, s.image, s.runtime, s.isolation, s.network, s.shares]);
    let extra = wider(s);
    if let (Value::Array(items), false) = (&mut policy, extra.is_null()) {
        items.push(extra);
    }
    Sha256::digest(policy.to_string().as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

pub fn needs_review(s: &Sandbox) -> bool {
    s.approved.as_deref() != Some(fingerprint(s).as_str())
}

/// What the sandbox can reach and change, in sentences, for the review screen and for agents.
pub fn reach(s: &Sandbox) -> Vec<String> {
    let engine = s.engine.display_name();
    let vm = s.is_microvm();
    let mut lines = vec![match (s.isolation, s.runtime.as_deref()) {
        (IsolationKind::MicroVm, _) => format!(
            "Runs in a microVM of its own on Windows Hypervisor Platform, with NVX's {} kernel and {}, apart from every container engine.",
            microvm::release::KERNEL,
            microvm::release::USERLAND
        ),
        (IsolationKind::AppleVm, _) => "Runs in its own VM with its own kernel, like every Apple container.".to_string(),
        (IsolationKind::Plain, _) => format!(
            "Runs on {engine}'s own kernel, like an ordinary container, with no kernel of its own: {}",
            s.serves.as_ref().and_then(|v| v.plain.as_deref()).unwrap_or("the engine offered no runtime that gives it one.")
        ),
        (kind, Some(runtime)) => format!("Runs on its own kernel through {} ({runtime}), not on {engine}'s.", kind.label()),
        (kind, None) => format!("Runs on its own kernel through {}.", kind.label()),
    }];
    lines.push(match &s.network {
        Network::Off if vm => "No network: its VM has no network device, so it can't reach the internet, this computer or anything else.".to_string(),
        Network::Off if s.engine == EngineKind::Apple => "No network: it's alone on a network of its own with no way out.".to_string(),
        Network::Off => "No network: it can't reach the internet, this computer or other containers.".to_string(),
        Network::Allow { hosts } if vm => format!(
            "Reaches only {} on ports 80 and 443, through Quayside's proxy on this computer. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; the VM has no other way out.",
            hosts.join(", ")
        ),
        Network::Allow { hosts } => format!(
            "Reaches only {} on ports 80 and 443, through Quayside's egress gateway. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; everything else is blocked.",
            hosts.join(", ")
        ),
    });
    if s.shares.is_empty() {
        lines.push("No folders from this computer.".into());
    }
    for share in &s.shares {
        lines.push(if share.writable {
            format!("Reads and changes {} as {}.", share.host, share.target)
        } else {
            format!("Reads {} as {} (read-only).", share.host, share.target)
        });
    }
    if !s.keys.is_empty() {
        lines.push(format!(
            "Gets {} from {} in its environment, for programs in it to use.",
            and_list(&s.keys),
            if cfg!(windows) {
                "Windows Credential Manager"
            } else if cfg!(target_os = "macos") {
                "your Keychain"
            } else {
                "your keyring"
            }
        ));
    }
    if let Some(dev) = s.devcontainer.as_ref()
        && let Some(dockerfile) = &dev.dockerfile
    {
        lines.push(format!("Before it first starts, {engine}'s builder builds {dockerfile} outside the sandbox, with the network open."));
    }
    if let Some(install) = s.install.as_deref().filter(|_| s.installed_ms.is_none()) {
        lines.push(format!("The first time it starts, runs {install} inside it."));
    }
    for p in &s.ports {
        lines.push(format!("Programs on this computer reach its port {} at 127.0.0.1:{}.", p.port, p.host_port));
    }
    if vm {
        let memory = microvm::memory_mb(&s.limits);
        let cpus = microvm::processors(&s.limits);
        let disk = s.vm.map_or(microvm::DEFAULT_DISK_GB, |v| v.disk_gb);
        lines.push(format!("It has {cpus} CPU{}, {} of memory and a {disk} GB disk of its own.", if cpus == 1 { "" } else { "s" }, megabytes(memory)));
    } else if let Some(limits) = s.limits.sentence() {
        lines.push(limits);
    }
    lines.push(match (&s.serves, &s.handoff) {
        (Some(_), _) => "Its first process is an MCP server. Agents reach it only through Quayside's MCP gateway, one tool call at a time, as you allow each tool.".into(),
        (None, Some(_)) => "One agent holds a key to it: it can start and stop it, run commands in it, open its ports and read its flight record, and nothing else in Quayside.".into(),
        (None, None) => "No agent has been given a key to it.".into(),
    });
    lines
}

/// A devcontainer.json to make the sandbox from.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewDevSource {
    /// The project folder, or the devcontainer.json itself.
    pub file: String,
}

/// A new sandbox as the user describes it.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewSandbox {
    pub name: String,
    pub image: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub shares: Vec<Share>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvPair>,
    #[serde(default)]
    pub install: Option<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub ports: Vec<ports::NewPort>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub devcontainer: Option<NewDevSource>,
    /// Run it in a microVM Quayside starts itself, instead of on the engine.
    #[serde(default)]
    pub microvm: Option<microvm::NewVm>,
    /// The devcontainer.json as Quayside read it, filled in before checking (never from the window).
    #[serde(skip)]
    pub plan: Option<devcontainer::Plan>,
    /// The MCP server it's made to run, filled in by the gateway (never from the window). With it,
    /// a sandbox may run on the engine's own kernel when nothing gives it one (`Serves::plain`).
    #[serde(skip)]
    pub serves: Option<Serves>,
}

impl NewSandbox {
    /// A sandbox with only the first version's settings.
    pub fn plain(name: &str, image: &str, runtime: Option<&str>, network: Network, shares: Vec<Share>) -> NewSandbox {
        NewSandbox {
            name: name.into(),
            image: image.into(),
            runtime: runtime.map(str::to_string),
            network,
            shares,
            preset: None,
            keys: Vec::new(),
            env: Vec::new(),
            install: None,
            workdir: None,
            ports: Vec::new(),
            limits: Limits::default(),
            devcontainer: None,
            microvm: None,
            plan: None,
            serves: None,
        }
    }
}

fn name_ok(name: &str) -> bool {
    (1..=40).contains(&name.chars().count())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || " _.-".contains(c))
}

fn target_ok(target: &str) -> bool {
    let reserved = ["/proc", "/sys", "/dev"];
    target.starts_with('/')
        && target != "/"
        && !target.contains([':', '\\', '\0', ','])
        && !target.split('/').any(|part| part == "..")
        && !reserved.iter().any(|r| target == *r || target.starts_with(&format!("{r}/")))
}

/// Variables Quayside sets itself, which a sandbox's own can't replace.
fn reserved_env(name: &str) -> bool {
    egress::proxy_env().iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) || name == KEY_ENV
}

/// Checks a new sandbox against the engine, its verified runtimes and the folders on this computer.
pub fn validate(
    engine: EngineKind,
    new: NewSandbox,
    existing: &[Sandbox],
    verified: impl Fn(Option<&str>) -> bool,
    is_dir: impl Fn(&str) -> bool,
) -> EngineResult<Sandbox> {
    let name = new.name.trim().to_string();
    if !name_ok(&name) {
        return Err(EngineError::InvalidInput("Name the sandbox with up to 40 letters, numbers, spaces, _ . or -, starting with a letter or number.".into()));
    }
    if existing.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
        return Err(EngineError::InvalidInput(format!("There's already a sandbox named {name}.")));
    }
    if existing.len() >= MAX_SANDBOXES {
        return Err(EngineError::InvalidInput(format!("Quayside keeps at most {MAX_SANDBOXES} sandboxes. Delete one first.")));
    }
    let id = new_id()?;
    let vm = match new.microvm {
        Some(asked) => {
            if new.plan.is_some() || new.devcontainer.is_some() {
                return Err(EngineError::Unsupported(
                    "A microVM sandbox starts from NVX's Ubuntu image, so it can't use a devcontainer.json's image or Dockerfile. Make it on an engine instead.".into(),
                ));
            }
            Some(microvm::settings(asked)?)
        }
        None => None,
    };
    let built = new.plan.as_ref().and_then(|p| p.dockerfile.clone());
    let image = if vm.is_some() {
        microvm::image()
    } else if built.is_some() {
        format!("quayside-sbx-{id}:devcontainer")
    } else {
        crate::mcp::tools::image_reference(new.image.trim()).map_err(EngineError::InvalidInput)?
    };
    let runtime = new.runtime.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).filter(|_| vm.is_none());
    // An MCP server's sandbox may run on the engine's own kernel when the engine has nothing better.
    let plain_ok = new.serves.as_ref().is_some_and(|s| s.plain.is_some());
    let isolation = match (engine, runtime.as_deref()) {
        _ if vm.is_some() => IsolationKind::MicroVm,
        (EngineKind::Wslc | EngineKind::Docker | EngineKind::Podman, None) if plain_ok => IsolationKind::Plain,
        (EngineKind::Wslc, _) => return Err(EngineError::Unsupported(isolation::offer(engine, &[], &Default::default()).reason.unwrap_or_default())),
        (EngineKind::Apple, None) => IsolationKind::AppleVm,
        (EngineKind::Apple, Some(_)) => return Err(EngineError::InvalidInput("Apple containers are VMs already; there's no runtime to choose.".into())),
        (_, None) => return Err(EngineError::InvalidInput("Choose the runtime that gives the sandbox its own kernel.".into())),
        (_, Some(name)) => {
            let kind = IsolationKind::from_runtime(name)
                .ok_or_else(|| EngineError::InvalidInput(format!("{name} shares the engine's kernel, so it can't run a sandbox.")))?;
            cli::operand(name, "runtime")?;
            kind
        }
    };
    if vm.is_none() && isolation != IsolationKind::Plain && !verified(runtime.as_deref()) {
        return Err(EngineError::InvalidInput(format!(
            "Check {} on {} first, so Quayside knows it starts a container with its own kernel here.",
            runtime.as_deref().unwrap_or("isolation"),
            engine.display_name()
        )));
    }
    let network = egress::normalize(&new.network)?;
    if new.shares.len() > MAX_SHARES {
        return Err(EngineError::InvalidInput(format!("A sandbox can share at most {MAX_SHARES} folders.")));
    }
    let mut shares: Vec<Share> = Vec::new();
    for share in new.shares {
        let host = share.host.trim().to_string();
        let target = share.target.trim().trim_end_matches('/').to_string();
        let path = Path::new(&host);
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(EngineError::InvalidInput(format!("“{host}” isn't a full path to a folder on this computer.")));
        }
        if !is_dir(&host) {
            return Err(EngineError::InvalidInput(format!("There's no folder at {host}.")));
        }
        if !target_ok(&target) {
            return Err(EngineError::InvalidInput(format!(
                "“{target}” isn't a path the sandbox can use: give a full path like /work, outside /proc, /sys and /dev."
            )));
        }
        if vm.is_some()
            && let Some(problem) = microvm::target_problem(&target)
        {
            return Err(EngineError::InvalidInput(problem));
        }
        if shares.iter().any(|s| s.target == target) {
            return Err(EngineError::InvalidInput(format!("Two folders are shared at {target}.")));
        }
        shares.push(Share { host, target, writable: share.writable });
    }
    if vm.is_some()
        && let Some(problem) = microvm::overlap(&shares)
    {
        return Err(EngineError::InvalidInput(problem));
    }
    let preset = match new.preset.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(id) => Some(presets::preset(id).ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no agent preset named {id}.")))?.id.to_string()),
        None => None,
    };
    let mut keys: Vec<String> = Vec::new();
    for key in new.keys.iter().map(|k| k.trim()) {
        if !keys::name_ok(key) {
            return Err(EngineError::InvalidInput(format!("“{key}” isn't a key name like ANTHROPIC_API_KEY.")));
        }
        if reserved_env(key) {
            return Err(EngineError::InvalidInput(format!("Quayside sets {key} itself.")));
        }
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    if keys.len() > keys::MAX_KEYS {
        return Err(EngineError::InvalidInput(format!("A sandbox can get at most {} keys.", keys::MAX_KEYS)));
    }
    if !keys.is_empty() && engine == EngineKind::Apple && vm.is_none() {
        return Err(EngineError::Unsupported(keys::refusal(&Backend { kind: engine, exe: Default::default(), prefix: Vec::new() }).unwrap_or_default()));
    }
    if new.env.len() > MAX_ENV {
        return Err(EngineError::InvalidInput(format!("A sandbox can set at most {MAX_ENV} variables.")));
    }
    let mut env: Vec<EnvPair> = Vec::new();
    for var in new.env {
        let key = var.key.trim().to_string();
        let name_fine =
            !key.is_empty() && key.len() <= 255 && !key.starts_with(|c: char| c.is_ascii_digit()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !name_fine || var.value.contains(['\n', '\r', '\0']) {
            return Err(EngineError::InvalidInput(format!("“{key}” isn't a variable Quayside can set.")));
        }
        if reserved_env(&key) || keys.contains(&key) {
            return Err(EngineError::InvalidInput(format!("{key} is set another way already.")));
        }
        env.retain(|e| e.key != key);
        env.push(EnvPair { key, value: var.value });
    }
    let install = new.install.map(|i| i.trim().to_string()).filter(|i| !i.is_empty());
    if install.as_deref().is_some_and(|i| i.chars().count() > MAX_INSTALL || i.contains('\0')) {
        return Err(EngineError::InvalidInput(format!("Keep the install command under {MAX_INSTALL} characters.")));
    }
    let workdir = new.workdir.map(|w| w.trim().trim_end_matches('/').to_string()).filter(|w| !w.is_empty());
    if workdir.as_deref().is_some_and(|w| !target_ok(w)) {
        return Err(EngineError::InvalidInput("The folder commands start in is a full path like /workspace, outside /proc, /sys and /dev.".into()));
    }
    let ports = ports::checked(&new.ports)?;
    if !ports.is_empty()
        && vm.is_none()
        && let Some(reason) = ports::refusal(engine)
    {
        return Err(EngineError::Unsupported(reason));
    }
    if vm.is_some() {
        microvm::check_limits(&new.limits)?;
    } else {
        new.limits.validate(engine)?;
    }
    let devcontainer = new.plan.as_ref().map(|plan| DevSource {
        file: plan.file.clone(),
        dockerfile: plan.dockerfile.clone(),
        context: plan.context.clone(),
        build_args: plan.build_args.clone(),
        sha256: plan.dockerfile_sha256.clone(),
        features: plan.features.clone(),
    });
    Ok(Sandbox {
        id,
        name,
        engine,
        image,
        runtime,
        isolation,
        network,
        shares,
        created_ms: now_ms(),
        approved: None,
        handoff: None,
        preset,
        keys,
        env,
        install,
        installed_ms: None,
        workdir,
        ports,
        limits: new.limits,
        limits_pending: false,
        devcontainer,
        snapshots: Vec::new(),
        restored: None,
        vm,
        serves: new.serves,
    })
}

fn random_hex(bytes: usize) -> EngineResult<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn new_id() -> EngineResult<String> {
    random_hex(4)
}

// ───────────── Hand-off to an agent ─────────────

pub fn hash_key(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The sandbox a key opens. Any other key, a revoked one, or a deleted sandbox opens nothing.
pub fn holder(list: &[Sandbox], id: &str, key: &str) -> EngineResult<Sandbox> {
    let revoked = || {
        EngineError::InvalidInput(
            "This agent's access to the sandbox was revoked in Quayside, or the sandbox was deleted. Ask the user to hand it over again.".into(),
        )
    };
    let s = list.iter().find(|s| s.id == id).ok_or_else(revoked)?;
    match &s.handoff {
        Some(h) if same(&h.key_sha256, &hash_key(key)) => Ok(s.clone()),
        _ => Err(revoked()),
    }
}

/// Gives the sandbox a new key for `agent`, which replaces any earlier one. Returns the key, once.
pub fn hand_off(list: &mut [Sandbox], id: &str, agent: &str) -> EngineResult<String> {
    if !matches!(agent, "vscode" | "cli" | "claude") {
        return Err(EngineError::InvalidInput("Choose VS Code, Copilot CLI or Claude.".into()));
    }
    let s = list.iter_mut().find(|s| s.id == id).ok_or_else(|| EngineError::InvalidInput("That sandbox was deleted.".into()))?;
    if s.serves.is_some() {
        return Err(EngineError::InvalidInput(format!(
            "{} runs an MCP server, which agents reach through Quayside's MCP gateway, so it isn't handed to one.",
            s.name
        )));
    }
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("Review and start {} before handing it to an agent.", s.name)));
    }
    let key = random_hex(32)?;
    s.handoff = Some(Handoff { key_sha256: hash_key(&key), agent: agent.into(), since_ms: now_ms() });
    Ok(key)
}

// ───────────── On the engine ─────────────

pub fn container_name(id: &str) -> String {
    format!("quayside-sbx-{id}")
}

pub fn gateway_name(id: &str) -> String {
    format!("quayside-sbx-{id}-egress")
}

/// The sandbox's own network: internal, so it has no route out.
pub(crate) fn inner_network(id: &str) -> String {
    format!("quayside-sbx-{id}")
}

/// The gateway's way out, and where ports are published from.
pub(crate) fn outer_network(id: &str) -> String {
    format!("quayside-sbx-{id}-out")
}

fn hostname(name: &str) -> String {
    let host: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let host = host.trim_matches('-').chars().take(63).collect::<String>();
    if host.is_empty() { "sandbox".into() } else { host }
}

/// The image the sandbox's container is made from: the snapshot it was restored to, or its own.
pub fn base_image(s: &Sandbox) -> String {
    s.restored.as_ref().and_then(|id| s.snapshots.iter().find(|snap| &snap.id == id)).map(|snap| snap.image.clone()).unwrap_or_else(|| s.image.clone())
}

/// The sandbox's container. `keys` are the names whose values the engine's CLI gets in its
/// environment when the container is made.
pub fn sandbox_spec(s: &Sandbox, gateway_ip: Option<&str>, keys: &[String]) -> RunSpec {
    let allow = matches!(s.network, Network::Allow { .. });
    // Ports need a network to arrive on; without them and without hosts, there's none at all.
    let networked = allow || s.engine == EngineKind::Apple || !s.ports.is_empty();
    let network = if networked { inner_network(&s.id) } else { "none".into() };
    let mut env: Vec<EnvVar> = s.env.iter().map(|e| EnvVar { key: e.key.clone(), value: e.value.clone() }).collect();
    if allow {
        // WSL Containers writes the gateway's name into the hosts file only after the container
        // starts, too late for a server that reaches out as it starts, so it gets the address.
        let host = match (&s.serves, s.engine, gateway_ip) {
            (Some(_), EngineKind::Wslc, Some(ip)) => Some(ip),
            _ => None,
        };
        env.extend(egress::proxy_env().into_iter().map(|(key, value)| EnvVar {
            key,
            value: match host {
                Some(ip) => value.replace(egress::GATEWAY_HOST, ip),
                None => value,
            },
        }));
    }
    let mut spec = RunSpec {
        image: base_image(s),
        name: Some(container_name(&s.id)),
        volumes: s.shares.iter().map(|sh| VolumeSpec { source: sh.host.clone(), target: sh.target.clone(), read_only: !sh.writable }).collect(),
        labels: vec![EnvVar { key: LABEL.into(), value: s.id.clone() }],
        network: Some(network),
        hostname: Some(hostname(&s.name)),
        workdir: s.workdir.clone(),
        entrypoint: Some("/bin/sh".into()),
        args: Some(vec!["-c".into(), KEEP_ALIVE.into()]),
        runtime: s.runtime.clone(),
        env,
        env_from_host: keys.to_vec(),
        extra_hosts: gateway_ip.map(|ip| vec![(egress::GATEWAY_HOST.to_string(), ip.to_string())]).unwrap_or_default(),
        ..Default::default()
    };
    if let Some(serves) = &s.serves {
        // The server is the first process, with its input kept open for the gateway.
        spec.entrypoint = serves.entrypoint.clone();
        spec.args = (serves.entrypoint.is_some() || !serves.args.is_empty()).then(|| serves.args.clone());
        spec.interactive = true;
    }
    s.limits.apply(&mut spec);
    spec
}

/// The hosts the gateway allows now: the sandbox's own, and any allowed once.
pub fn gateway_hosts(s: &Sandbox, extra: &[String]) -> Vec<String> {
    let mut hosts = match &s.network {
        Network::Allow { hosts } => hosts.clone(),
        Network::Off => Vec::new(),
    };
    for host in extra {
        if !hosts.contains(host) {
            hosts.push(host.clone());
        }
    }
    hosts
}

/// The egress gateway's container, created on its way-out network.
pub fn gateway_spec(s: &Sandbox) -> EngineResult<Option<RunSpec>> {
    let Network::Allow { hosts } = &s.network else { return Ok(None) };
    Ok(Some(RunSpec {
        image: egress::GATEWAY_IMAGE.into(),
        name: Some(gateway_name(&s.id)),
        labels: vec![EnvVar { key: LABEL_EGRESS.into(), value: s.id.clone() }],
        network: Some(outer_network(&s.id)),
        entrypoint: Some("/bin/sh".into()),
        args: Some(egress::gateway_args(&egress::squid_config(hosts)?)),
        ..Default::default()
    }))
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Stopped,
    /// Approved or not, it has no container yet.
    NotCreated,
    /// It belongs to an engine Quayside isn't using right now.
    OtherEngine,
}

pub fn status_of(s: &Sandbox, active: EngineKind, containers: &[Container]) -> Status {
    if s.engine != active {
        return Status::OtherEngine;
    }
    match containers.iter().find(|c| c.name == container_name(&s.id)) {
        Some(c) if c.state == ContainerState::Running => Status::Running,
        Some(_) => Status::Stopped,
        None => Status::NotCreated,
    }
}

fn engine_of(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    if backend.kind != s.engine {
        return Err(EngineError::InvalidInput(format!(
            "{} is on {}. Switch Quayside to {} to use it.",
            s.name,
            s.engine.display_name(),
            s.engine.display_name()
        )));
    }
    Ok(())
}

pub(crate) async fn ensure_network(backend: &Backend, name: &str, internal: bool) -> EngineResult<()> {
    if !backend.networks().await?.iter().any(|n| n.name == name) {
        backend.create_network(name, internal).await?;
    }
    Ok(())
}

pub(crate) async fn ensure_image(backend: &Backend, image: &str) -> EngineResult<()> {
    if backend.inspect(ObjectType::Image, image).await.is_err() {
        crate::org::allow::enforce(backend.kind, image)?;
        backend.run(vec!["pull".into(), cli::operand(image, "image")?], PULL_TIMEOUT).await.map_err(|e| unpack_refusal(image, e))?;
    }
    Ok(())
}

/// Rootless Podman maps 65,536 user IDs unless told more, and can't unpack an image with files owned
/// by a user past them, such as Canonical's Squid, the egress gateway's image, whose user is 584792.
fn unpack_refusal(image: &str, e: EngineError) -> EngineError {
    let short = matches!(&e, EngineError::Command { message, detail } if message.contains("insufficient UIDs or GIDs") || detail.as_deref().is_some_and(|d| d.contains("insufficient UIDs or GIDs")));
    if !short {
        return e;
    }
    EngineError::Unsupported(format!(
        "Podman can't unpack {image}: it has files owned by a user ID past the ones your account maps. Map more in /etc/subuid and /etc/subgid, such as yourname:100000:1000000, then run podman system migrate."
    ))
}

/// The gateway's address on the sandbox's network, from container inspect.
pub fn address_on(inspect: &Value, network: &str) -> Option<String> {
    inspect.pointer("/NetworkSettings/Networks")?.get(network)?.get("IPAddress")?.as_str().filter(|ip| !ip.is_empty()).map(str::to_string)
}

/// Whether the sandbox's hosts file still points at the gateway's address.
pub fn points_at(inspect: &Value, ip: &str) -> bool {
    let want = format!("{}:{ip}", egress::GATEWAY_HOST);
    inspect.pointer("/HostConfig/ExtraHosts").and_then(Value::as_array).is_some_and(|hosts| hosts.iter().any(|h| h.as_str() == Some(want.as_str())))
}

/// `points_at`, or for a container that reaches the gateway by its address (an MCP server's on WSL
/// Containers, which keeps its hosts in a label), whether its proxy variables or that label still name it.
pub fn reaches_gateway(inspect: &Value, ip: &str) -> bool {
    let proxy = format!("HTTPS_PROXY=http://{ip}:{}", egress::GATEWAY_PORT);
    let labelled = inspect.pointer("/Config/Labels").and_then(|labels| labels.get(crate::engine::hosts::LABEL_HOSTS)).and_then(Value::as_str);
    points_at(inspect, ip)
        || inspect.pointer("/Config/Env").and_then(Value::as_array).is_some_and(|env| env.iter().any(|e| e.as_str() == Some(proxy.as_str())))
        || crate::engine::hosts::from_label(labelled).iter().any(|(host, at)| host == egress::GATEWAY_HOST && at == ip)
}

/// Gives a running gateway a new list without restarting it.
pub async fn reload_gateway(backend: &Backend, s: &Sandbox, extra: &[String]) -> EngineResult<()> {
    let hosts = gateway_hosts(s, extra);
    if hosts.is_empty() {
        return Ok(());
    }
    let mut args = vec!["exec".to_string(), gateway_name(&s.id)];
    args.extend(egress::reload_args(&egress::squid_config(&hosts)?));
    backend.run(args, ACTION_TIMEOUT).await.map(drop)
}

/// Starts the gateway (making it first, and its networks) and returns its address. A gateway that
/// was already there gets the sandbox's list again, which may have grown since it was made.
async fn start_gateway(backend: &Backend, s: &Sandbox, containers: &[Container]) -> EngineResult<Option<String>> {
    let Some(spec) = gateway_spec(s)? else {
        if s.engine == EngineKind::Apple || !s.ports.is_empty() {
            ensure_network(backend, &inner_network(&s.id), true).await?;
        }
        return Ok(None);
    };
    let (inner, outer, name) = (inner_network(&s.id), outer_network(&s.id), gateway_name(&s.id));
    ensure_network(backend, &inner, true).await?;
    ensure_network(backend, &outer, false).await?;
    match containers.iter().find(|c| c.name == name) {
        None => {
            ensure_image(backend, egress::GATEWAY_IMAGE).await?;
            backend.run(backend.args_spec(&spec, false)?, ACTION_TIMEOUT).await?;
            backend.network_connect(&inner, &name, None).await?;
            backend.container_action(&name, ContainerAction::Start).await?;
        }
        Some(c) => {
            if c.state != ContainerState::Running {
                backend.container_action(&name, ContainerAction::Start).await?;
            }
            reload_gateway(backend, s, &recorder::allowed_once(&s.id)).await?;
        }
    }
    let inspect = backend.inspect(ObjectType::Container, &name).await?;
    address_on(&inspect, &inner)
        .map(Some)
        .ok_or_else(|| EngineError::Command { message: "The sandbox's egress gateway started without an address.".into(), detail: None })
}

/// One stage of starting a sandbox, for the window's step timeline and the command line.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    Build,
    Pull,
    /// A microVM sandbox's disk, made the first time it starts.
    #[cfg_attr(not(windows), allow(dead_code))]
    Disk,
    Gateway,
    Container,
    Ports,
    Install,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepState {
    Running,
    Done,
    Failed,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub step: StepKind,
    pub state: StepState,
    /// A line of output while it runs, or why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Step {
    fn new(step: StepKind, state: StepState) -> Step {
        Step { step, state, text: None }
    }

    pub(crate) fn line(step: StepKind, text: String) -> Step {
        Step { step, state: StepState::Running, text: Some(text) }
    }
}

pub(crate) type Progress<'a> = &'a (dyn Fn(Step) + Send + Sync);

/// Runs `work` as one step, telling `progress` it started and how it ended.
pub(crate) async fn step<T>(progress: Progress<'_>, kind: StepKind, work: impl std::future::Future<Output = EngineResult<T>>) -> EngineResult<T> {
    progress(Step::new(kind, StepState::Running));
    let result = work.await;
    progress(match &result {
        Ok(_) => Step::new(kind, StepState::Done),
        Err(e) => Step { step: kind, state: StepState::Failed, text: Some(e.to_string()) },
    });
    result
}

/// Streams an engine command's output as a step's lines, within `timeout`.
async fn streamed(
    backend: &Backend,
    args: Vec<String>,
    kind: StepKind,
    progress: Progress<'_>,
    cancel: &CancellationToken,
    timeout: Duration,
) -> EngineResult<Vec<String>> {
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let argv = backend.argv(args);
    let run = stream_lines(&backend.exe, &argv, cancel.child_token(), |signal| {
        if let Signal::Line { text, .. } = signal {
            let text = text.trim_end().to_string();
            if !text.is_empty() {
                progress(Step::line(kind, text.clone()));
                if tail.len() == 40 {
                    tail.pop_front();
                }
                tail.push_back(text);
            }
        }
    });
    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(())) => Ok(tail.into()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(EngineError::Timeout(timeout.as_secs())),
    }
}

/// `build` arguments for a devcontainer's Dockerfile.
pub fn build_args(backend: &Backend, s: &Sandbox, dev: &DevSource) -> EngineResult<Vec<String>> {
    let (Some(dockerfile), Some(context)) = (&dev.dockerfile, &dev.context) else {
        return Err(EngineError::InvalidInput("This sandbox has no Dockerfile to build.".into()));
    };
    let mut args = vec!["build".to_string()];
    if backend.kind == EngineKind::Docker {
        args.extend(["--progress".into(), "plain".into()]);
    }
    args.extend(["-f".into(), backend.engine_path(dockerfile.clone())?, "-t".into(), s.image.clone()]);
    for arg in &dev.build_args {
        if !keys::name_ok(&arg.key.to_ascii_uppercase()) || arg.value.contains(['\n', '\0']) {
            return Err(EngineError::InvalidInput(format!("The build argument {} can't be passed on.", arg.key)));
        }
        args.extend(["--build-arg".into(), format!("{}={}", arg.key, arg.value)]);
    }
    args.push("--".into());
    args.push(backend.engine_path(context.clone())?);
    Ok(args)
}

/// Gets the gateway, the image, the container and its ports going.
async fn bring_up(backend: &Backend, s: &Sandbox, keys: &[(String, String)], progress: Progress<'_>, cancel: &CancellationToken) -> EngineResult<()> {
    let containers = backend.containers().await?;
    let name = container_name(&s.id);
    let existing = containers.iter().find(|c| c.name == name).cloned();
    if existing.is_none() {
        let image = base_image(s);
        // Pulls and builds go through the organization's registry list, as Quayside's own do.
        if let Some(dev) = s.devcontainer.as_ref().filter(|d| d.dockerfile.is_some() && s.restored.is_none()) {
            if backend.inspect(ObjectType::Image, &image).await.is_err() {
                let args = build_args(backend, s, dev)?;
                let given: Vec<(String, String)> = dev.build_args.iter().map(|a| (a.key.clone(), a.value.clone())).collect();
                let dockerfile = dev.dockerfile.clone().unwrap_or_default();
                step(progress, StepKind::Build, async {
                    crate::org::allow::check_dockerfile_at(backend.kind, Path::new(&dockerfile), &given)?;
                    streamed(backend, args, StepKind::Build, progress, cancel, BUILD_TIMEOUT).await
                })
                .await?;
            }
        } else if backend.inspect(ObjectType::Image, &image).await.is_err() {
            let args = vec!["pull".to_string(), cli::operand(&image, "image")?];
            step(progress, StepKind::Pull, async {
                crate::org::allow::enforce(backend.kind, &image)?;
                streamed(backend, args, StepKind::Pull, progress, cancel, PULL_TIMEOUT).await
            })
            .await?;
        }
    }
    let ip = if matches!(s.network, Network::Allow { .. }) {
        step(progress, StepKind::Gateway, start_gateway(backend, s, &containers)).await?
    } else {
        start_gateway(backend, s, &containers).await?
    };
    step(progress, StepKind::Container, async {
        // An MCP server's container is made, not started: the gateway starts it attached to its
        // input and output (`crate::gateway::launch`).
        let serving = s.serves.is_some();
        let create = |spec: &RunSpec| if serving { backend.args_spec(spec, false) } else { backend.args_run(spec) };
        let names: Vec<String> = keys.iter().map(|(n, _)| n.clone()).collect();
        match &existing {
            None => {
                let spec = sandbox_spec(s, ip.as_deref(), &names);
                // Its image's signature, when the organization requires one, as any start checks it.
                crate::org::signed::before_start(backend, &spec.image).await?;
                keys::run_with(backend, create(&spec)?, keys, ACTION_TIMEOUT).await?;
                if !serving {
                    crate::engine::hosts::write_soon(backend, &name);
                }
            }
            Some(c) => {
                if let Some(ip) = &ip
                    && !reaches_gateway(&backend.inspect(ObjectType::Container, &name).await?, ip)
                {
                    if !serving {
                        return Err(EngineError::Command {
                            message: format!(
                                "{}'s egress gateway came back on a new address ({ip}), so the sandbox can't reach it. Delete the sandbox and make it again.",
                                s.name
                            ),
                            detail: None,
                        });
                    }
                    // A server keeps nothing it needs in its container, so it's made again.
                    backend.remove(ObjectType::Container, &name, true).await?;
                    keys::run_with(backend, create(&sandbox_spec(s, Some(ip), &names))?, keys, ACTION_TIMEOUT).await?;
                    return Ok(());
                }
                if c.state != ContainerState::Running {
                    if s.limits_pending && !s.limits.is_empty() {
                        backend.run(s.limits.update_args(&name), ACTION_TIMEOUT).await?;
                    }
                    if !serving {
                        backend.container_action(&name, ContainerAction::Start).await?;
                    }
                }
            }
        }
        Ok(())
    })
    .await?;
    if !s.ports.is_empty() {
        step(progress, StepKind::Ports, async {
            let containers = backend.containers().await?;
            for p in &s.ports {
                ports::open(backend, s, *p, &containers).await?;
            }
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// Starts a reviewed sandbox, creating its container (and gateway) the first time. Keys come from
/// the credential store; nothing is recorded and no install runs (`start_with` does both).
#[cfg(test)]
pub async fn start(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("{} hasn't been reviewed. Review it on Quayside's Sandboxes page first.", s.name)));
    }
    bring_up(backend, s, &keys::values(&s.keys), &|_| {}, &CancellationToken::new()).await
}

/// How a start went beyond the sandbox itself running.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    /// Why the install step didn't finish, when it ran and didn't.
    pub install_error: Option<String>,
}

/// The values of a sandbox's keys: an MCP server's sandbox reads its server's own, and any other
/// the shared ones.
pub fn key_values(s: &Sandbox) -> Vec<(String, String)> {
    match &s.serves {
        Some(serves) => keys::values_in(&crate::gateway::secrets::env_prefix(&serves.server), &s.keys),
        None => keys::values(&s.keys),
    }
}

/// Gets an MCP server's sandbox ready for the gateway: its image, its egress gateway and its
/// container, made with its keys but not started. The gateway starts it attached to the server's
/// input and output (`crate::gateway::launch`).
pub async fn prepare_server(backend: &Backend, s: &Sandbox, progress: Progress<'_>, cancel: &CancellationToken) -> EngineResult<()> {
    engine_of(backend, s)?;
    if s.serves.is_none() {
        return Err(EngineError::InvalidInput(format!("{} doesn't run an MCP server.", s.name)));
    }
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("{} changed since you added it. Review it again on its MCP server's page.", s.name)));
    }
    if !s.keys.is_empty()
        && let Some(reason) = keys::refusal(backend)
    {
        return Err(EngineError::Unsupported(reason));
    }
    bring_up(backend, s, &key_values(s), progress, cancel).await
}

/// Starts a reviewed sandbox all the way: it builds a devcontainer's Dockerfile the first time,
/// passes its keys, opens its ports, runs its install command once, and records who started it.
pub async fn start_with(backend: &Backend, dir: &Path, s: &Sandbox, by: &str, progress: Progress<'_>, cancel: &CancellationToken) -> EngineResult<Started> {
    engine_of(backend, s)?;
    if s.serves.is_some() {
        return Err(EngineError::InvalidInput(format!(
            "{} runs an MCP server, which starts when an agent first uses it. Start it from MCP servers on the AI page instead.",
            s.name
        )));
    }
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("{} hasn't been reviewed. Review it on Quayside's Sandboxes page first.", s.name)));
    }
    if let Some(dev) = &s.devcontainer
        && let (Some(dockerfile), Some(reviewed)) = (&dev.dockerfile, &dev.sha256)
        && s.restored.is_none()
        && backend.inspect(ObjectType::Image, &s.image).await.is_err()
        && devcontainer::sha256_of(Path::new(dockerfile)).as_ref() != Some(reviewed)
    {
        let now = devcontainer::sha256_of(Path::new(dockerfile));
        change_one(dir, &s.id, |saved| {
            if let Some(d) = saved.devcontainer.as_mut() {
                d.sha256 = now;
            }
            Ok(())
        })?;
        return Err(EngineError::InvalidInput(format!("{dockerfile} changed since you approved {}. Review it again before it's built.", s.name)));
    }
    if !s.keys.is_empty()
        && let Some(reason) = keys::refusal(backend)
    {
        return Err(EngineError::Unsupported(reason));
    }
    let values = keys::values(&s.keys);
    bring_up(backend, s, &values, progress, cancel).await?;
    if s.limits_pending {
        change_one(dir, &s.id, |saved| {
            saved.limits_pending = false;
            Ok(())
        })?;
    }
    note(dir, &s.id, by, "Started it");
    recorder::changed();
    let mut started = Started::default();
    if let Some(install) = s.install.as_deref().filter(|_| s.installed_ms.is_none())
        && let Err(e) = run_install(Some(backend), dir, s, install, &values, progress, cancel).await
    {
        started.install_error = Some(e.to_string());
    }
    Ok(started)
}

/// Runs the sandbox's install command inside it, records it, and marks it installed when it works.
pub async fn run_install(
    backend: Option<&Backend>,
    dir: &Path,
    s: &Sandbox,
    install: &str,
    keys: &[(String, String)],
    progress: Progress<'_>,
    cancel: &CancellationToken,
) -> EngineResult<()> {
    let command = vec!["sh".to_string(), "-c".to_string(), install.to_string()];
    let began = Instant::now();
    let at_ms = now_ms();
    let result = if s.is_microvm() {
        step(progress, StepKind::Install, microvm::streamed(s, keys, install, StepKind::Install, progress, cancel, INSTALL_TIMEOUT)).await
    } else {
        let backend = needs(backend)?;
        step(progress, StepKind::Install, streamed(backend, exec_args(s, &command, None), StepKind::Install, progress, cancel, INSTALL_TIMEOUT)).await
    };
    let masker = Masker::new(keys.iter().map(|(_, v)| v.clone()));
    let (exit_code, output) = match &result {
        Ok(tail) => (Some(0), flight::output_tail(&masker, &tail.join("\n"), "")),
        Err(e) => (None, Some(masker.text(&e.to_string()))),
    };
    let event =
        Event::Command { at_ms, by: BY_INSTALL.into(), command: masker.text(install), exit_code, duration_ms: began.elapsed().as_millis() as u64, output };
    let _ = flight::append(dir, &s.id, &[event]);
    result?;
    change_one(dir, &s.id, |saved| {
        saved.installed_ms = Some(now_ms());
        Ok(())
    })
}

/// Stops the sandbox, its gateway and its ports. Its files stay on its disk.
pub async fn stop(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    let containers = backend.containers().await?;
    let mut names = vec![container_name(&s.id), gateway_name(&s.id)];
    names.extend(ports::forwarders(s, &containers).iter().map(|c| c.name.clone()));
    for name in names {
        if containers.iter().any(|c| c.name == name && c.state == ContainerState::Running) {
            backend.container_action(&name, ContainerAction::Stop).await?;
        }
    }
    recorder::changed();
    Ok(())
}

/// Deletes the sandbox's container, gateway, ports, snapshots and networks, with everything on its disk.
pub async fn remove(backend: &Backend, s: &Sandbox) -> EngineResult<()> {
    engine_of(backend, s)?;
    let containers = backend.containers().await?;
    let mut names = vec![container_name(&s.id), gateway_name(&s.id)];
    names.extend(ports::forwarders(s, &containers).iter().map(|c| c.name.clone()));
    for name in names {
        if containers.iter().any(|c| c.name == name) {
            backend.remove(ObjectType::Container, &name, true).await?;
        }
    }
    for snap in &s.snapshots {
        let _ = backend.untag(&snap.image).await;
    }
    if s.devcontainer.as_ref().is_some_and(|d| d.dockerfile.is_some()) {
        let _ = backend.untag(&s.image).await;
    }
    let networks = backend.networks().await?;
    for name in [inner_network(&s.id), outer_network(&s.id)] {
        if networks.iter().any(|n| n.name == name) {
            backend.remove(ObjectType::Network, &name, false).await?;
        }
    }
    recorder::forget(&s.id);
    Ok(())
}

/// `exec` arguments for one command in a sandbox. Without a folder, it starts in the sandbox's own.
pub fn exec_args(s: &Sandbox, command: &[String], workdir: Option<&str>) -> Vec<String> {
    let mut args = vec!["exec".to_string()];
    if let Some(w) = workdir.or(s.workdir.as_deref()) {
        args.extend(["-w".into(), w.into()]);
    }
    args.push(container_name(&s.id));
    args.extend(command.iter().cloned());
    args
}

/// Runs one command in a sandbox's container, within `timeout`; past it, the command is stopped in
/// the container too (`engine::stoppable`). Without a folder, it starts in the sandbox's own.
pub async fn exec(backend: &Backend, s: &Sandbox, command: &[String], workdir: Option<&str>, timeout: Duration) -> stoppable::Ran {
    if let Err(e) = engine_of(backend, s) {
        return stoppable::Ran::waited(Err(e));
    }
    let container = container_name(&s.id);
    let target = stoppable::Target { container: &container, user: None, workdir: workdir.or(s.workdir.as_deref()) };
    stoppable::run(backend, &target, command, timeout).await
}

// ───────────── On the engine or in a microVM ─────────────

/// The engine's backend, for a sandbox on an engine; a microVM sandbox runs without one.
fn needs(backend: Option<&Backend>) -> EngineResult<&Backend> {
    backend.ok_or(EngineError::NoEngine)
}

/// Starts a reviewed sandbox all the way, on its engine or in its microVM: as `start_with`, with
/// its disk made, its proxy started and its VM booted for a microVM.
pub async fn start_on(
    backend: Option<&Backend>,
    dir: &Path,
    s: &Sandbox,
    by: &str,
    progress: Progress<'_>,
    cancel: &CancellationToken,
) -> EngineResult<Started> {
    if !s.is_microvm() {
        return start_with(needs(backend)?, dir, s, by, progress, cancel).await;
    }
    if needs_review(s) {
        return Err(EngineError::InvalidInput(format!("{} hasn't been reviewed. Review it on Quayside's Sandboxes page first.", s.name)));
    }
    microvm::start(dir, s, progress, cancel).await?;
    if s.limits_pending {
        change_one(dir, &s.id, |saved| {
            saved.limits_pending = false;
            Ok(())
        })?;
    }
    note(dir, &s.id, by, "Started it");
    let mut started = Started::default();
    if let Some(install) = s.install.as_deref().filter(|_| s.installed_ms.is_none()) {
        let names = s.keys.clone();
        let values = tokio::task::spawn_blocking(move || keys::values(&names)).await.unwrap_or_default();
        if let Err(e) = run_install(backend, dir, s, install, &values, progress, cancel).await {
            started.install_error = Some(e.to_string());
        }
    }
    Ok(started)
}

pub async fn stop_on(backend: Option<&Backend>, s: &Sandbox) -> EngineResult<()> {
    if s.is_microvm() { microvm::stop(s).await } else { stop(needs(backend)?, s).await }
}

pub async fn remove_on(backend: Option<&Backend>, dir: &Path, s: &Sandbox) -> EngineResult<()> {
    if s.is_microvm() { microvm::remove(dir, s).await } else { remove(needs(backend)?, s).await }
}

/// Runs one command in a running sandbox, which its time limit stops. A microVM's command gets the
/// sandbox's keys in its environment, as a container got them when it was made.
pub async fn exec_on(backend: Option<&Backend>, s: &Sandbox, command: &[String], workdir: Option<&str>, timeout: Duration) -> stoppable::Ran {
    if !s.is_microvm() {
        return match needs(backend) {
            Ok(backend) => exec(backend, s, command, workdir, timeout).await,
            Err(e) => stoppable::Ran::waited(Err(e)),
        };
    }
    let names = s.keys.clone();
    let values = tokio::task::spawn_blocking(move || keys::values(&names)).await.unwrap_or_default();
    let result = microvm::exec(s, &values, command, workdir, timeout).await;
    // A microVM's command ends when nothing follows it any more (`microvm::exec_following`).
    let stopped = matches!(result, Err(EngineError::Timeout(_)));
    stoppable::Ran { result, stopped }
}

/// Where a sandbox stands, from the engine's containers or its microVM.
pub fn status_on(dir: &Path, s: &Sandbox, active: Option<EngineKind>, containers: &[Container]) -> Status {
    match (s.is_microvm(), active) {
        (true, _) => microvm::status(dir, s),
        (false, Some(active)) => status_of(s, active, containers),
        (false, None) => Status::OtherEngine,
    }
}

/// Gives the egress gateway, or a microVM's proxy, the sandbox's hosts and those allowed once.
pub async fn reload_on(backend: Option<&Backend>, s: &Sandbox, extra: &[String]) -> EngineResult<()> {
    if s.is_microvm() {
        microvm::reload(s, extra);
        Ok(())
    } else {
        reload_gateway(needs(backend)?, s, extra).await
    }
}

/// Opens a port of a sandbox on 127.0.0.1, at once if it's running, on its engine or in its microVM.
pub async fn expose_on(backend: Option<&Backend>, dir: &Path, s: &Sandbox, asked: ports::NewPort, by: &str) -> EngineResult<Port> {
    if !s.is_microvm() {
        return expose(needs(backend)?, dir, s, asked, by).await;
    }
    let mut wanted: Vec<ports::NewPort> =
        s.ports.iter().filter(|p| p.port != asked.port).map(|p| ports::NewPort { port: p.port, host_port: Some(p.host_port) }).collect();
    wanted.push(asked);
    let port = *ports::checked(&wanted)?.last().ok_or_else(|| EngineError::InvalidInput("Give a port.".into()))?;
    microvm::expose(s, port).await?;
    change_one(dir, &s.id, |saved| {
        saved.ports.retain(|p| p.port != port.port);
        saved.ports.push(port);
        saved.ports.sort_by_key(|p| p.port);
        Ok(())
    })?;
    note(dir, &s.id, by, &format!("Opened port {} at 127.0.0.1:{}", port.port, port.host_port));
    Ok(port)
}

pub async fn unexpose_on(backend: Option<&Backend>, dir: &Path, s: &Sandbox, port: u16, by: &str) -> EngineResult<()> {
    if !s.is_microvm() {
        return unexpose(needs(backend)?, dir, s, port, by).await;
    }
    microvm::close_port(s, port);
    change_one(dir, &s.id, |saved| {
        saved.ports.retain(|p| p.port != port);
        Ok(())
    })?;
    note(dir, &s.id, by, &format!("Closed port {port}"));
    Ok(())
}

/// One word of a command as it's shown, quoted when it has to be.
pub fn shown_word(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c)) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// One command that ran in a sandbox, for its flight record.
pub struct Ran<'a> {
    pub by: &'a str,
    pub command: &'a [String],
    pub exit_code: Option<i32>,
    pub began: Instant,
    pub stdout: &'a str,
    pub stderr: &'a str,
}

/// Records a command that ran in the sandbox, masked.
pub fn record_command(dir: &Path, s: &Sandbox, ran: Ran<'_>) {
    let masker = Masker::new(key_values(s).into_iter().map(|(_, v)| v));
    let shown = ran.command.iter().map(|w| shown_word(w)).collect::<Vec<_>>().join(" ");
    let elapsed = ran.began.elapsed().as_millis() as u64;
    let event = Event::Command {
        at_ms: now_ms().saturating_sub(elapsed),
        by: ran.by.into(),
        command: masker.text(&shown),
        exit_code: ran.exit_code,
        duration_ms: elapsed,
        output: flight::output_tail(&masker, ran.stdout, ran.stderr),
    };
    if let Err(e) = flight::append(dir, &s.id, &[event]) {
        crate::telemetry::warn("record a sandbox command", &s.name, &format!("Couldn't write the flight record: {e}"));
    }
}

/// Records something that happened to the sandbox.
pub fn note(dir: &Path, id: &str, by: &str, text: &str) {
    let _ = flight::append(dir, id, &[Event::note(by, text)]);
}

// ───────────── What the Sandboxes page reads ─────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub agent: String,
    pub since_ms: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct KeyView {
    pub name: String,
    pub saved: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PortView {
    pub port: u16,
    pub host_port: u16,
    /// Its forwarder is running.
    pub open: bool,
}

/// What this engine can't do for sandboxes, each with its reason.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Unsupported {
    pub ports: Option<String>,
    pub snapshots: Option<String>,
    pub keys: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub image: String,
    pub runtime: Option<String>,
    pub isolation: IsolationKind,
    pub network: Network,
    pub shares: Vec<Share>,
    pub created_ms: u64,
    pub container: String,
    pub status: Status,
    pub needs_review: bool,
    pub fingerprint: String,
    pub reach: Vec<String>,
    pub agent: Option<AgentView>,
    pub preset: Option<String>,
    /// The command that runs its agent, from its preset.
    pub command: Option<String>,
    pub keys: Vec<KeyView>,
    pub env: Vec<EnvPair>,
    pub install: Option<String>,
    pub installed: bool,
    pub workdir: Option<String>,
    pub ports: Vec<PortView>,
    pub limits: Limits,
    /// Its running container couldn't take its limits, so it gets them before it next starts.
    pub limits_pending: bool,
    pub devcontainer: Option<DevSource>,
    pub snapshots: Vec<Snapshot>,
    pub restored: Option<String>,
    /// Its flight recorder is following it now.
    pub recording: bool,
    pub unsupported: Unsupported,
    /// Its microVM: CPUs, memory, disk and last boot, for a sandbox that runs in one.
    pub vm: Option<microvm::VmView>,
    /// The MCP server it runs for the gateway, by the gateway's id, when it runs one.
    pub server: Option<String>,
}

pub fn view(dir: &Path, s: &Sandbox, status: Status, containers: &[Container], backend: Option<&Backend>) -> View {
    let vm = s.is_microvm();
    let open = |p: &Port| {
        if vm {
            microvm::port_open(&s.id, p.port)
        } else {
            containers.iter().any(|c| c.name == ports::forwarder_name(&s.id, p.port) && c.state == ContainerState::Running)
        }
    };
    let own = Backend { kind: s.engine, exe: Default::default(), prefix: Vec::new() };
    let unsupported = if vm {
        Unsupported::default()
    } else {
        Unsupported { ports: ports::refusal(s.engine), snapshots: snapshots::refusal(s.engine), keys: keys::refusal(backend.unwrap_or(&own)) }
    };
    View {
        id: s.id.clone(),
        name: s.name.clone(),
        engine: s.engine,
        image: s.image.clone(),
        runtime: s.runtime.clone(),
        isolation: s.isolation,
        network: s.network.clone(),
        shares: s.shares.clone(),
        created_ms: s.created_ms,
        container: container_name(&s.id),
        status,
        needs_review: needs_review(s),
        fingerprint: fingerprint(s),
        reach: reach(s),
        agent: s.handoff.as_ref().map(|h| AgentView { agent: h.agent.clone(), since_ms: h.since_ms }),
        preset: s.preset.clone(),
        command: s.preset.as_deref().and_then(presets::preset).map(|p| p.command.to_string()),
        keys: s
            .keys
            .iter()
            .map(|k| KeyView {
                name: k.clone(),
                saved: match &s.serves {
                    Some(serves) => crate::gateway::secrets::env_saved(&serves.server, k),
                    None => keys::saved_cached(k),
                },
            })
            .collect(),
        env: s.env.clone(),
        install: s.install.clone(),
        installed: s.installed_ms.is_some(),
        workdir: s.workdir.clone(),
        ports: s.ports.iter().map(|p| PortView { port: p.port, host_port: p.host_port, open: open(p) }).collect(),
        limits: s.limits,
        limits_pending: s.limits_pending,
        devcontainer: s.devcontainer.clone(),
        snapshots: s.snapshots.clone(),
        restored: s.restored.clone(),
        recording: recorder::recording(&s.id),
        unsupported,
        vm: vm.then(|| microvm::view(dir, s)),
        server: s.serves.as_ref().map(|v| v.server.clone()),
    }
}

/// Views of every sandbox: an engine's statuses come from its containers, read only when one of
/// its sandboxes is on it, and a microVM's from Quayside's own. A list of microVM sandboxes alone
/// needs no engine.
async fn views(state: &AppState, engine: EngineKind, dir: &Path, list: &[Sandbox]) -> EngineResult<Vec<View>> {
    let backend = if list.iter().any(|s| !s.is_microvm()) { Some(state.backend_for(engine)?) } else { state.backend_for(engine).ok() };
    let containers = match &backend {
        Some(b) if list.iter().any(|s| !s.is_microvm() && s.engine == b.kind) => b.containers().await?,
        _ => Vec::new(),
    };
    let active = backend.as_ref().map(|b| b.kind);
    Ok(list.iter().map(|s| view(dir, s, status_on(dir, s, active, &containers), &containers, backend.as_ref())).collect())
}

async fn one(state: &AppState, engine: EngineKind, dir: &Path, id: &str) -> EngineResult<View> {
    let s = find(&load(dir), id)?.clone();
    if s.is_microvm() {
        let backend = state.backend_for(engine).ok();
        return Ok(view(dir, &s, microvm::status(dir, &s), &[], backend.as_ref()));
    }
    let backend = state.backend_for(engine)?;
    let containers = backend.containers().await?;
    Ok(view(dir, &s, status_of(&s, backend.kind, &containers), &containers, Some(&backend)))
}

/// One sandbox as the Sandboxes page shows it, for callers outside the window. A microVM sandbox
/// needs no backend.
pub async fn view_of(backend: Option<&Backend>, dir: &Path, id: &str) -> EngineResult<View> {
    let s = find(&load(dir), id)?.clone();
    if s.is_microvm() {
        return Ok(view(dir, &s, microvm::status(dir, &s), &[], backend));
    }
    let backend = needs(backend)?;
    let containers = backend.containers().await?;
    Ok(view(dir, &s, status_of(&s, backend.kind, &containers), &containers, Some(backend)))
}

/// The engine's backend for a sandbox on an engine; a microVM sandbox needs none.
fn backend_for(state: &AppState, engine: EngineKind, s: &Sandbox) -> EngineResult<Option<Backend>> {
    if s.is_microvm() { Ok(None) } else { state.backend_for(engine).map(Some) }
}

#[crate::telemetry::command]
pub async fn sandbox_isolation(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Isolation> {
    isolation::isolation(&state.backend_for(engine)?).await
}

/// Starts a container with the runtime and one without, and compares their kernels.
#[crate::telemetry::command]
pub async fn sandbox_check(state: State<'_, AppState>, engine: EngineKind, runtime: Option<String>) -> EngineResult<Isolation> {
    let backend = state.backend_for(engine)?;
    isolation::boot_check(&backend, runtime.as_deref()).await?;
    isolation::isolation(&backend).await
}

#[crate::telemetry::command]
pub async fn sandboxes_list(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Vec<View>> {
    let dir = state.data_dir();
    views(&state, engine, &dir, &load(&dir)).await
}

/// Reads a devcontainer.json into a new sandbox, when one is given.
fn with_plan(mut sandbox: NewSandbox) -> EngineResult<NewSandbox> {
    if let Some(dev) = &sandbox.devcontainer {
        sandbox.plan = Some(devcontainer::read(Path::new(dev.file.trim()))?);
    }
    Ok(sandbox)
}

/// Saves a new sandbox. Nothing runs until the user approves its review.
#[crate::telemetry::command]
pub async fn sandbox_create(state: State<'_, AppState>, engine: EngineKind, sandbox: NewSandbox) -> EngineResult<View> {
    let dir = state.data_dir();
    if sandbox.microvm.is_some() {
        if let Some(reason) = microvm_refusal(&dir).await {
            return Err(EngineError::Unsupported(reason));
        }
        let made = change(&dir, |list| {
            let s = validate(engine, sandbox, list, |_| false, |path| Path::new(path).is_dir())?;
            list.push(s.clone());
            Ok(s)
        })?;
        note(&dir, &made.id, BY_YOU, "Made it");
        return one(&state, engine, &dir, &made.id).await;
    }
    let backend = state.backend_for(engine)?;
    let sandbox = tokio::task::spawn_blocking(move || with_plan(sandbox)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    if !sandbox.keys.is_empty()
        && let Some(reason) = keys::refusal(&backend)
    {
        return Err(EngineError::Unsupported(reason));
    }
    let made = change(&dir, |list| {
        let s = validate(engine, sandbox, list, |runtime| isolation::verified(engine, runtime).is_some(), |path| Path::new(path).is_dir())?;
        list.push(s.clone());
        Ok(s)
    })?;
    note(&dir, &made.id, BY_YOU, "Made it");
    let containers = backend.containers().await?;
    Ok(view(&dir, &made, status_of(&made, engine, &containers), &containers, Some(&backend)))
}

/// Why a microVM sandbox can't be made or started here: the flag, the OS, the hypervisor or the runtime.
async fn microvm_refusal(dir: &Path) -> Option<String> {
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || microvm::refusal(&dir)).await.unwrap_or_else(|e| Some(e.to_string()))
}

/// Records the approval of a review, but only if that's still the sandbox's policy.
pub fn approve(dir: &Path, id: &str, reviewed: &str) -> EngineResult<()> {
    change_one(dir, id, |s| {
        if fingerprint(s) != reviewed {
            return Err(EngineError::InvalidInput("The sandbox changed after you reviewed it. Review it again.".into()));
        }
        s.approved = Some(reviewed.to_string());
        Ok(())
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedView {
    pub sandbox: View,
    pub install_error: Option<String>,
}

/// Starts a sandbox. With `approve`, the fingerprint of the review the user just read, it records
/// their approval first, and only if that's still the sandbox's policy. Each stage goes to
/// `on_progress`, and `job_id` can cancel a build or an install.
#[crate::telemetry::command]
pub async fn sandbox_start(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    approve: Option<String>,
    job_id: String,
    on_progress: Channel<Step>,
) -> EngineResult<StartedView> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    if let Some(reviewed) = approve {
        self::approve(&dir, &id, &reviewed)?;
    }
    let s = find(&load(&dir), &id)?.clone();
    let cancel = state.start_job(&job_id)?;
    let progress = move |s: Step| {
        let _ = on_progress.send(s);
    };
    let result = start_on(backend.as_ref(), &dir, &s, BY_YOU, &progress, &cancel).await;
    state.finish_job(&job_id);
    let started = result?;
    Ok(StartedView { sandbox: one(&state, engine, &dir, &id).await?, install_error: started.install_error })
}

/// Runs a sandbox's install command again, after it failed.
#[crate::telemetry::command]
pub async fn sandbox_install(state: State<'_, AppState>, engine: EngineKind, id: String, job_id: String, on_progress: Channel<Step>) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    if let Some(b) = &backend {
        engine_of(b, &s)?;
    }
    let install = s.install.clone().ok_or_else(|| EngineError::InvalidInput(format!("{} has no install command.", s.name)))?;
    let running = match &backend {
        Some(b) => status_of(&s, engine, &b.containers().await?) == Status::Running,
        None => microvm::running(&s.id),
    };
    if !running {
        return Err(EngineError::InvalidInput(format!("Start {} first.", s.name)));
    }
    let cancel = state.start_job(&job_id)?;
    let progress = move |s: Step| {
        let _ = on_progress.send(s);
    };
    let values = {
        let s = s.clone();
        tokio::task::spawn_blocking(move || key_values(&s)).await.unwrap_or_default()
    };
    let result = run_install(backend.as_ref(), &dir, &s, &install, &values, &progress, &cancel).await;
    state.finish_job(&job_id);
    result?;
    one(&state, engine, &dir, &id).await
}

#[crate::telemetry::command]
pub async fn sandbox_stop(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    stop_on(backend.as_ref(), &s).await?;
    note(&dir, &s.id, BY_YOU, "Stopped it");
    one(&state, engine, &dir, &id).await
}

/// Deletes the sandbox, its disk, its gateway and any agent's access to it.
#[crate::telemetry::command]
pub async fn sandbox_remove(app: AppHandle, state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<()> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    if s.serves.is_some() {
        return Err(EngineError::InvalidInput(format!(
            "{} runs an MCP server. Remove the server from MCP servers on the AI page, which deletes its sandbox too.",
            s.name
        )));
    }
    let backend = backend_for(&state, engine, &s)?;
    remove_on(backend.as_ref(), &dir, &s).await?;
    change(&dir, |list| {
        list.retain(|x| x.id != s.id);
        Ok(())
    })?;
    flight::remove(&dir, &s.id);
    crate::mcp::forget_scope(&app, &crate::mcp::confirm::sandbox_scope(&s.id));
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandOff {
    /// Shown once, for the agent's configuration.
    pub key: String,
    pub sandbox: View,
}

/// Gives one agent a key to this sandbox, replacing any earlier key, and lets changes inside it run
/// without asking unless the user already chose a policy for it.
#[crate::telemetry::command]
pub async fn sandbox_hand_off(app: AppHandle, state: State<'_, AppState>, engine: EngineKind, id: String, agent: String) -> EngineResult<HandOff> {
    let dir = state.data_dir();
    backend_for(&state, engine, find(&load(&dir), &id)?)?;
    let key = change(&dir, |list| hand_off(list, &id, &agent))?;
    crate::mcp::allow_changes_unless_set(&app, &crate::mcp::confirm::sandbox_scope(&id))?;
    note(&dir, &id, BY_YOU, "Handed it to an agent");
    Ok(HandOff { key, sandbox: one(&state, engine, &dir, &id).await? })
}

/// Ends the agent's access: its next call is refused.
#[crate::telemetry::command]
pub async fn sandbox_revoke(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<View> {
    let dir = state.data_dir();
    change_one(&dir, &id, |s| {
        s.handoff = None;
        Ok(())
    })?;
    note(&dir, &id, BY_YOU, "Revoked the agent's key");
    one(&state, engine, &dir, &id).await
}

// ───────────── Presets, devcontainers and keys ─────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetView {
    #[serde(flatten)]
    pub preset: presets::Preset,
    /// Each key it reads, and whether it's saved.
    pub saved: Vec<KeyView>,
    /// How it installs in a microVM sandbox, and the hosts that needs; none when it can't.
    pub microvm_install: Option<String>,
    pub microvm_hosts: &'static [&'static str],
}

/// The agent presets, with which of their keys are saved.
#[crate::telemetry::command]
pub async fn sandbox_presets() -> EngineResult<Vec<PresetView>> {
    tokio::task::spawn_blocking(|| {
        presets::PRESETS
            .iter()
            .map(|p| PresetView {
                preset: *p,
                saved: p.keys.iter().map(|k| KeyView { name: (*k).to_string(), saved: keys::saved_cached(k) }).collect(),
                microvm_install: presets::microvm_install(p),
                microvm_hosts: presets::MICROVM_HOSTS,
            })
            .collect()
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}

/// What a sandbox made from this folder's devcontainer.json would get.
#[crate::telemetry::command]
pub async fn sandbox_devcontainer_read(path: String) -> EngineResult<devcontainer::Plan> {
    tokio::task::spawn_blocking(move || devcontainer::read(Path::new(path.trim()))).await.map_err(|e| EngineError::Io(e.to_string()))?
}

/// Every key a preset or a sandbox names, whether it's saved, and who gets it.
#[crate::telemetry::command]
pub async fn sandbox_keys(state: State<'_, AppState>) -> EngineResult<Vec<keys::KeyStatus>> {
    let list = load(&state.data_dir());
    tokio::task::spawn_blocking(move || {
        let mut names: Vec<String> = presets::PRESETS.iter().flat_map(|p| p.keys.iter().map(|k| k.to_string())).collect();
        names.extend(list.iter().flat_map(|s| s.keys.iter().cloned()));
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|name| keys::KeyStatus {
                saved: keys::saved_cached(&name),
                used_by: list.iter().filter(|s| s.keys.contains(&name)).map(|s| s.name.clone()).collect(),
                name,
            })
            .collect()
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}

/// Saves a key's value in the credential store. Sandboxes get it the next time their container is made.
#[crate::telemetry::command]
pub async fn sandbox_key_set(name: String, value: String) -> EngineResult<()> {
    tokio::task::spawn_blocking(move || keys::set(&name, &value)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

#[crate::telemetry::command]
pub async fn sandbox_key_delete(name: String) -> EngineResult<()> {
    tokio::task::spawn_blocking(move || keys::delete(&name)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

// ───────────── Ports, limits and snapshots ─────────────

/// Opens a port of the sandbox on 127.0.0.1, at once if it's running.
pub async fn expose(backend: &Backend, dir: &Path, s: &Sandbox, asked: ports::NewPort, by: &str) -> EngineResult<Port> {
    engine_of(backend, s)?;
    if let Some(reason) = ports::refusal(backend.kind) {
        return Err(EngineError::Unsupported(reason));
    }
    let containers = backend.containers().await?;
    if containers.iter().any(|c| c.name == container_name(&s.id))
        && ports::without_network(&backend.inspect(ObjectType::Container, &container_name(&s.id)).await?)
    {
        return Err(EngineError::InvalidInput(format!(
            "{} was made with no network at all, so nothing can reach it. Ports for a sandbox without a network are set when it's made.",
            s.name
        )));
    }
    let mut wanted: Vec<ports::NewPort> =
        s.ports.iter().filter(|p| p.port != asked.port).map(|p| ports::NewPort { port: p.port, host_port: Some(p.host_port) }).collect();
    wanted.push(asked);
    let port = *ports::checked(&wanted)?.last().ok_or_else(|| EngineError::InvalidInput("Give a port.".into()))?;
    if let Some(old) = s.ports.iter().find(|p| p.port == port.port && p.host_port != port.host_port) {
        ports::close(backend, s, old.port, &containers).await?;
    }
    if status_of(s, backend.kind, &containers) == Status::Running {
        let containers = backend.containers().await?;
        ports::open(backend, s, port, &containers).await?;
    }
    change_one(dir, &s.id, |saved| {
        saved.ports.retain(|p| p.port != port.port);
        saved.ports.push(port);
        saved.ports.sort_by_key(|p| p.port);
        Ok(())
    })?;
    note(dir, &s.id, by, &format!("Opened port {} at 127.0.0.1:{}", port.port, port.host_port));
    Ok(port)
}

pub async fn unexpose(backend: &Backend, dir: &Path, s: &Sandbox, port: u16, by: &str) -> EngineResult<()> {
    engine_of(backend, s)?;
    let containers = backend.containers().await?;
    ports::close(backend, s, port, &containers).await?;
    change_one(dir, &s.id, |saved| {
        saved.ports.retain(|p| p.port != port);
        Ok(())
    })?;
    note(dir, &s.id, by, &format!("Closed port {port}"));
    Ok(())
}

#[crate::telemetry::command]
pub async fn sandbox_expose(state: State<'_, AppState>, engine: EngineKind, id: String, port: u16, host_port: Option<u16>) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    expose_on(backend.as_ref(), &dir, &s, ports::NewPort { port, host_port }, BY_YOU).await?;
    one(&state, engine, &dir, &id).await
}

#[crate::telemetry::command]
pub async fn sandbox_unexpose(state: State<'_, AppState>, engine: EngineKind, id: String, port: u16) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    unexpose_on(backend.as_ref(), &dir, &s, port, BY_YOU).await?;
    one(&state, engine, &dir, &id).await
}

/// Changes a microVM sandbox's CPUs and memory, which its VM takes when it next starts.
fn vm_limits_set(dir: &Path, s: &Sandbox, limits: Limits) -> EngineResult<()> {
    microvm::check_limits(&limits)?;
    let pending = microvm::running(&s.id);
    change_one(dir, &s.id, |saved| {
        saved.limits = limits;
        saved.limits_pending = pending;
        Ok(())
    })?;
    let (cpus, memory) = (microvm::processors(&limits), megabytes(microvm::memory_mb(&limits)));
    let sentence = format!("Gave it {cpus} CPU{} and {memory} of memory.", if cpus == 1 { "" } else { "s" });
    note(dir, &s.id, BY_YOU, &if pending { format!("{sentence} It takes them when it next starts.") } else { sentence });
    Ok(())
}

/// Changes a sandbox's limits. An existing container takes them through `update`; a running one
/// whose runtime can't change them live gets them before it next starts.
#[crate::telemetry::command]
pub async fn sandbox_limits_set(state: State<'_, AppState>, engine: EngineKind, id: String, limits: Limits) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    if s.is_microvm() {
        vm_limits_set(&dir, &s, limits)?;
        return one(&state, engine, &dir, &id).await;
    }
    let backend = state.backend_for(engine)?;
    engine_of(&backend, &s)?;
    limits.validate(engine)?;
    if engine == EngineKind::Apple {
        return Err(EngineError::Unsupported("Apple's containers can't change their limits once they're made.".into()));
    }
    let containers = backend.containers().await?;
    let container = containers.iter().find(|c| c.name == container_name(&s.id));
    let mut pending = false;
    if let Some(c) = container
        && !limits.is_empty()
        && let Err(e) = backend.run(limits.update_args(&c.name), ACTION_TIMEOUT).await
    {
        if c.state != ContainerState::Running {
            return Err(e);
        }
        pending = true;
    }
    change_one(&dir, &id, |saved| {
        saved.limits = limits;
        saved.limits_pending = pending;
        Ok(())
    })?;
    let sentence = limits.sentence().unwrap_or_else(|| "Cleared its limits".into());
    note(&dir, &id, BY_YOU, &if pending { format!("{sentence} It takes them when it next starts.") } else { sentence });
    one(&state, engine, &dir, &id).await
}

/// Takes a snapshot of a running sandbox's disk, or a stopped microVM's.
#[crate::telemetry::command]
pub async fn sandbox_snapshot_take(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    note: String,
    job_id: String,
    on_progress: Channel<u64>,
) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let note_text = snapshots::note_ok(&note)?;
    if s.snapshots.len() >= snapshots::MAX_SNAPSHOTS {
        return Err(EngineError::InvalidInput(format!("{} has {} snapshots already. Delete one first.", s.name, snapshots::MAX_SNAPSHOTS)));
    }
    let number = snapshots::next_number(&s);
    if s.is_microvm() {
        let cancel = state.start_job(&job_id)?;
        let result = microvm::snapshot_take(&dir, &s, number, &cancel).await;
        state.finish_job(&job_id);
        let (file, size) = result?;
        let _ = on_progress.send(size);
        change_one(&dir, &id, |saved| {
            saved.snapshots.push(Snapshot {
                id: number.to_string(),
                image: file.clone(),
                note: note_text.clone(),
                created_ms: now_ms(),
                size_bytes: Some(size),
            });
            Ok(())
        })?;
        self::note(&dir, &id, BY_YOU, &format!("Took snapshot {number}"));
        return one(&state, engine, &dir, &id).await;
    }
    let backend = state.backend_for(engine)?;
    engine_of(&backend, &s)?;
    if status_of(&s, engine, &backend.containers().await?) != Status::Running {
        return Err(EngineError::InvalidInput(format!("Start {} first: a snapshot is read from inside it.", s.name)));
    }
    let reference = snapshots::image_ref(&s.id, number);
    let cancel = state.start_job(&job_id)?;
    let result = snapshots::take(&backend, &s, &base_image(&s), &reference, &cancel, |bytes| {
        let _ = on_progress.send(bytes);
    })
    .await;
    state.finish_job(&job_id);
    result?;
    let size = backend.inspect(ObjectType::Image, &reference).await.ok().as_ref().and_then(snapshots::size_of);
    change_one(&dir, &id, |saved| {
        saved.snapshots.push(Snapshot { id: number.to_string(), image: reference.clone(), note: note_text.clone(), created_ms: now_ms(), size_bytes: size });
        Ok(())
    })?;
    self::note(&dir, &id, BY_YOU, &format!("Took snapshot {number}"));
    one(&state, engine, &dir, &id).await
}

/// Makes the sandbox's container again from a snapshot, or puts a microVM's disk back as it was,
/// and starts it. What changed on its disk since is lost.
#[crate::telemetry::command]
pub async fn sandbox_snapshot_restore(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    snapshot: String,
    job_id: String,
    on_progress: Channel<Step>,
) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let snap = s.snapshots.iter().find(|x| x.id == snapshot).cloned().ok_or_else(|| EngineError::InvalidInput("That snapshot was deleted.".into()))?;
    let backend = backend_for(&state, engine, &s)?;
    if let Some(backend) = &backend {
        engine_of(backend, &s)?;
        if let Some(reason) = snapshots::refusal(engine) {
            return Err(EngineError::Unsupported(reason));
        }
        let containers = backend.containers().await?;
        if containers.iter().any(|c| c.name == container_name(&s.id)) {
            backend.remove(ObjectType::Container, &container_name(&s.id), true).await?;
        }
    } else {
        microvm::snapshot_restore(&dir, &s, &snap.image).await?;
    }
    let restored = change_one(&dir, &id, |saved| {
        saved.restored = Some(snap.id.clone());
        Ok(saved.clone())
    })?;
    note(&dir, &id, BY_YOU, &format!("Restored snapshot {}", snap.id));
    let cancel = state.start_job(&job_id)?;
    let progress = move |s: Step| {
        let _ = on_progress.send(s);
    };
    let result = start_on(backend.as_ref(), &dir, &restored, BY_YOU, &progress, &cancel).await;
    state.finish_job(&job_id);
    result?;
    one(&state, engine, &dir, &id).await
}

#[crate::telemetry::command]
pub async fn sandbox_snapshot_delete(state: State<'_, AppState>, engine: EngineKind, id: String, snapshot: String) -> EngineResult<View> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let snap = s.snapshots.iter().find(|x| x.id == snapshot).cloned().ok_or_else(|| EngineError::InvalidInput("That snapshot was deleted.".into()))?;
    if s.is_microvm() {
        microvm::snapshot_delete(&dir, &s, &snap.image);
    } else {
        let backend = state.backend_for(engine)?;
        engine_of(&backend, &s)?;
        if s.restored.as_deref() == Some(snap.id.as_str()) && backend.containers().await?.iter().any(|c| c.name == container_name(&s.id)) {
            return Err(EngineError::InvalidInput(format!("{} runs from this snapshot. Restore another one first, or delete the sandbox.", s.name)));
        }
        let _ = backend.untag(&snap.image).await;
    }
    change_one(&dir, &id, |saved| {
        saved.snapshots.retain(|x| x.id != snap.id);
        if saved.restored.as_deref() == Some(snap.id.as_str()) {
            saved.restored = None;
        }
        Ok(())
    })?;
    note(&dir, &id, BY_YOU, &format!("Deleted snapshot {}", snap.id));
    one(&state, engine, &dir, &id).await
}

// ───────────── The flight record ─────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightView {
    pub events: Vec<Event>,
    pub summary: flight::Summary,
    pub recording: bool,
    /// Events older than these were left out.
    pub truncated: bool,
}

/// How many of the newest events the window gets at once, as Settings > Sandboxes sets it; the
/// exports have them all.
const FLIGHT_PAGE: (usize, usize, usize) = (500, 2_000, 50_000);

/// What the flight recorder has for a sandbox: its newest `limit` events. It reads the data folder, not the engine.
#[crate::telemetry::command]
pub async fn sandbox_flight(state: State<'_, AppState>, id: String, limit: Option<usize>) -> EngineResult<FlightView> {
    let dir = state.data_dir();
    find(&load(&dir), &id)?;
    let recording = recorder::recording(&id);
    let page = limit.map_or(FLIGHT_PAGE.1, |n| n.clamp(FLIGHT_PAGE.0, FLIGHT_PAGE.2));
    tokio::task::spawn_blocking(move || {
        let events = flight::read(&dir, &id);
        let summary = flight::summarize(&events);
        let truncated = events.len() > page;
        let events = events[events.len().saturating_sub(page)..].to_vec();
        FlightView { events, summary, recording, truncated }
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}

/// Sets how large each sandbox's flight record may grow, from Settings > Sandboxes.
#[crate::telemetry::command]
pub async fn sandbox_flight_set_limit(state: State<'_, AppState>, max_mb: u64) -> EngineResult<()> {
    let dir = state.data_dir();
    tokio::task::spawn_blocking(move || flight::set_limit(&dir, max_mb)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// A sandbox's flight record as JSON or Markdown.
pub fn export_text(dir: &Path, s: &Sandbox, markdown: bool) -> String {
    let events = flight::read(dir, &s.id);
    let kernel = match &s.runtime {
        Some(runtime) => format!("{} ({runtime})", s.isolation.label()),
        None => s.isolation.label().to_string(),
    };
    let about = flight::About { name: &s.name, id: &s.id, engine: s.engine.display_name(), image: &s.image, kernel: &kernel };
    if markdown {
        flight::export_markdown(&about, &events)
    } else {
        serde_json::to_string_pretty(&flight::export_json(&about, &events, now_ms())).unwrap_or_default()
    }
}

/// Writes a sandbox's flight record to a file the user chose.
#[crate::telemetry::command]
pub async fn sandbox_flight_export(state: State<'_, AppState>, id: String, format: String, destination: String) -> EngineResult<()> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let markdown = match format.as_str() {
        "markdown" => true,
        "json" => false,
        _ => return Err(EngineError::InvalidInput("Export as json or markdown.".into())),
    };
    let path = std::path::PathBuf::from(destination.trim());
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) || path.file_name().is_none() {
        return Err(EngineError::InvalidInput("Choose where to save it, as a full path.".into()));
    }
    tokio::task::spawn_blocking(move || {
        let text = export_text(&dir, &s, markdown);
        std::fs::write(&path, text).map_err(|e| EngineError::Io(format!("Couldn't write {}: {e}", path.display())))
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
}

// ───────────── Egress requests ─────────────

/// Hosts sandboxes tried to reach and couldn't, waiting for an answer.
#[crate::telemetry::command]
pub fn sandbox_egress_requests() -> Vec<recorder::EgressRequest> {
    recorder::requests()
}

/// Answers a sandbox's request for a host: once, always for that sandbox, or no.
#[crate::telemetry::command]
pub async fn sandbox_egress_answer(
    state: State<'_, AppState>,
    engine: EngineKind,
    id: String,
    host: String,
    answer: recorder::Answer,
) -> EngineResult<Vec<recorder::EgressRequest>> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    if let Some(b) = &backend {
        engine_of(b, &s)?;
    }
    recorder::answer(backend.as_ref(), &dir, &s, &host, answer, BY_YOU).await?;
    Ok(recorder::requests())
}

// ───────────── A terminal in the sandbox ─────────────

/// Opens a terminal in a running sandbox, in its folder, running its agent first when asked.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn sandbox_terminal_open(
    app: AppHandle,
    state: State<'_, AppState>,
    terminals: State<'_, crate::terminal::Terminals>,
    engine: EngineKind,
    id: String,
    session_id: String,
    cols: u16,
    rows: u16,
    agent: bool,
    on_event: Channel<crate::terminal::TerminalEvent>,
) -> EngineResult<()> {
    let dir = state.data_dir();
    let s = find(&load(&dir), &id)?.clone();
    let backend = backend_for(&state, engine, &s)?;
    if let Some(b) = &backend {
        engine_of(b, &s)?;
    }
    let command = agent.then(|| s.preset.as_deref().and_then(presets::preset).map(|p| p.command)).flatten();
    if agent && command.is_none() {
        return Err(EngineError::InvalidInput(format!("{} has no agent to run.", s.name)));
    }
    // The agent's command comes from Quayside's own presets, never from the window.
    let script = match command {
        Some(program) => format!("{program}; {}", crate::terminal::SHELL_PICKER),
        None => crate::terminal::SHELL_PICKER.to_string(),
    };
    // The keys saved now: a key saved or replaced since the container was made reaches the agent
    // this way. An MCP server's sandbox gets its server's own, as when it was made.
    let values = if backend.as_ref().is_none_or(|b| keys::refusal(b).is_none()) {
        let s = s.clone();
        tokio::task::spawn_blocking(move || key_values(&s)).await.unwrap_or_default()
    } else {
        Vec::new()
    };
    let what = command.map_or_else(|| "Opened a terminal".to_string(), |c| format!("Opened a terminal running {c}"));
    let (closed_dir, closed_id) = (dir.clone(), s.id.clone());
    let closed = move || {
        note(&closed_dir, &closed_id, BY_YOU, "Closed the terminal");
    };
    let Some(backend) = backend else {
        microvm::terminal(app, &terminals, &s, &values, &script, session_id, cols, rows, on_event, closed)?;
        note(&dir, &s.id, BY_YOU, &what);
        return Ok(());
    };
    let mut args = vec!["exec".to_string(), "-it".to_string()];
    for (name, _) in &values {
        args.extend(["--env".into(), name.clone()]);
    }
    if let Some(w) = &s.workdir {
        args.extend(["-w".into(), w.clone()]);
    }
    args.extend([container_name(&s.id), "sh".into(), "-c".into(), script]);
    let argv = backend.argv(args);
    note(&dir, &s.id, BY_YOU, &what);
    crate::terminal::open_session_with(app, &terminals, &backend.exe, &argv, &keys::child_env(&backend, &values), session_id, cols, rows, on_event, closed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn folder() -> String {
        std::env::temp_dir().display().to_string()
    }

    fn new(name: &str) -> NewSandbox {
        NewSandbox::plain(name, "ubuntu:24.04", Some("runsc"), Network::Off, Vec::new())
    }

    fn make(engine: EngineKind, n: NewSandbox) -> EngineResult<Sandbox> {
        validate(engine, n, &[], |_| true, |p| Path::new(p).is_dir())
    }

    /// A reviewed Docker sandbox, for other modules' tests.
    pub(crate) fn sample() -> Sandbox {
        let mut s = make(EngineKind::Docker, new("web dev")).unwrap();
        s.approved = Some(fingerprint(&s));
        s
    }

    #[test]
    fn a_new_sandbox_needs_a_verified_runtime_that_isolates() {
        let s = make(EngineKind::Docker, new("web dev")).unwrap();
        assert_eq!((s.isolation, s.runtime.as_deref(), s.id.len()), (IsolationKind::Gvisor, Some("runsc"), 8));
        assert!(needs_review(&s), "nothing runs before the review");
        assert!(s.image.contains("ubuntu:24.04"));

        let unchecked = validate(EngineKind::Docker, new("a"), &[], |_| false, |_| true).unwrap_err().to_string();
        assert!(unchecked.contains("Check runsc"), "{unchecked}");
        assert!(
            make(EngineKind::Docker, NewSandbox { runtime: Some("runc".into()), ..new("a") }).unwrap_err().to_string().contains("shares the engine's kernel")
        );
        assert!(make(EngineKind::Docker, NewSandbox { runtime: None, ..new("a") }).is_err());
        assert!(matches!(make(EngineKind::Wslc, new("a")), Err(EngineError::Unsupported(r)) if r.contains("WSL Containers")));
        let apple = make(EngineKind::Apple, NewSandbox { runtime: None, ..new("a") }).unwrap();
        assert_eq!((apple.isolation, apple.runtime), (IsolationKind::AppleVm, None));
        assert!(make(EngineKind::Apple, new("a")).is_err(), "Apple has no runtime flag");
    }

    fn server_sandbox(engine: EngineKind) -> Sandbox {
        let serves = Serves {
            server: "1a2b3c4d".into(),
            entrypoint: Some("npx".into()),
            args: vec!["-y".into(), "pkg@1.0.0".into()],
            plain: Some("Nothing gives it a kernel of its own.".into()),
        };
        let n =
            NewSandbox { runtime: None, network: Network::Allow { hosts: vec!["registry.npmjs.org".into()] }, serves: Some(serves), ..new("mcp everything") };
        validate(engine, n, &[], |_| false, |_| true).unwrap()
    }

    #[test]
    fn an_mcp_servers_sandbox_runs_the_server_first_and_may_share_the_kernel() {
        let s = server_sandbox(EngineKind::Wslc);
        assert_eq!(
            (s.isolation, s.runtime.as_deref()),
            (IsolationKind::Plain, None),
            "WSL Containers has no isolating runtime, so the server gets a plain container"
        );
        assert!(reach(&s)[0].contains("Nothing gives it a kernel of its own."), "the review says why");
        assert!(reach(&s).last().unwrap().contains("MCP gateway"));
        let spec = sandbox_spec(&s, Some("10.89.0.2"), &[]);
        assert_eq!(
            (spec.entrypoint.as_deref(), spec.args.clone(), spec.interactive),
            (Some("npx"), Some(vec!["-y".to_string(), "pkg@1.0.0".to_string()]), true)
        );
        assert!(
            spec.env.iter().any(|e| e.key == "HTTPS_PROXY" && e.value == "http://10.89.0.2:3128"),
            "WSL Containers gets the gateway by address: {:?}",
            spec.env
        );
        assert!(spec.env.iter().any(|e| e.key == "NODE_USE_ENV_PROXY" && e.value == "1"));
        let docker = server_sandbox(EngineKind::Docker);
        assert!(
            sandbox_spec(&docker, Some("10.89.0.2"), &[]).env.iter().any(|e| e.key == "HTTPS_PROXY" && e.value.contains(egress::GATEWAY_HOST)),
            "elsewhere, by name"
        );
        let image_own = Sandbox { serves: Some(Serves { entrypoint: None, args: Vec::new(), ..s.serves.clone().unwrap() }), ..s.clone() };
        assert_eq!(
            (sandbox_spec(&image_own, None, &[]).entrypoint, sandbox_spec(&image_own, None, &[]).args),
            (None, None),
            "an image's own entrypoint and command"
        );
        let mut changed = s.clone();
        changed.serves.as_mut().unwrap().args.push("--extra".into());
        assert_ne!(fingerprint(&s), fingerprint(&changed), "approving one command never approves another");
        let mut list = vec![s.clone()];
        assert!(hand_off(&mut list, &s.id, "vscode").unwrap_err().to_string().contains("MCP gateway"));
        assert!(make(EngineKind::Wslc, new("a")).is_err(), "other sandboxes still need a kernel of their own");
        let inspect = serde_json::json!({ "Config": { "Env": ["HTTPS_PROXY=http://10.89.0.2:3128"] } });
        assert!(reaches_gateway(&inspect, "10.89.0.2") && !reaches_gateway(&inspect, "10.89.0.3"));
    }

    #[test]
    fn names_images_and_folders_are_checked() {
        let existing = vec![make(EngineKind::Docker, new("Web")).unwrap()];
        assert!(validate(EngineKind::Docker, new("web"), &existing, |_| true, |_| true).unwrap_err().to_string().contains("already"));
        for bad in ["", " ", "-x", "a/b", &"x".repeat(41)] {
            assert!(make(EngineKind::Docker, new(bad)).is_err(), "{bad:?}");
        }
        assert!(make(EngineKind::Docker, NewSandbox { image: "--privileged".into(), ..new("a") }).is_err());

        let share = |host: &str, target: &str| NewSandbox { shares: vec![Share { host: host.into(), target: target.into(), writable: false }], ..new("a") };
        let s = make(EngineKind::Docker, share(&folder(), "/work/")).unwrap();
        assert_eq!(s.shares, vec![Share { host: folder(), target: "/work".into(), writable: false }], "read-only unless marked");
        assert!(make(EngineKind::Docker, share("relative/path", "/work")).is_err());
        assert!(make(EngineKind::Docker, share(&format!("{}{}..{}x", folder(), std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR), "/work")).is_err());
        assert!(
            make(EngineKind::Docker, share(&std::env::temp_dir().join("quayside-no-such-folder").display().to_string(), "/work"))
                .unwrap_err()
                .to_string()
                .contains("no folder")
        );
        for target in ["work", "/", "/proc", "/sys/fs", "/dev", "/a/../etc", "/a:b", "C:\\x"] {
            assert!(make(EngineKind::Docker, share(&folder(), target)).is_err(), "{target}");
        }
        let twice = NewSandbox {
            shares: vec![Share { host: folder(), target: "/w".into(), writable: false }, Share { host: folder(), target: "/w".into(), writable: true }],
            ..new("a")
        };
        assert!(make(EngineKind::Docker, twice).unwrap_err().to_string().contains("Two folders"));
    }

    #[test]
    fn an_agent_sandbox_gets_its_preset_keys_ports_limits_and_install() {
        let p = presets::preset("claude-code").unwrap();
        let agent = NewSandbox {
            preset: Some("claude-code".into()),
            network: Network::Allow { hosts: p.hosts.iter().map(|h| h.to_string()).collect() },
            keys: vec!["ANTHROPIC_API_KEY".into(), "ANTHROPIC_API_KEY".into()],
            env: vec![EnvPair { key: "NODE_ENV".into(), value: "development".into() }],
            install: Some(format!("  {}  ", p.install)),
            workdir: Some("/workspace/".into()),
            ports: vec![ports::NewPort { port: 3000, host_port: None }],
            limits: p.limits,
            shares: vec![Share { host: folder(), target: presets::WORKSPACE.into(), writable: true }],
            ..new("claude")
        };
        let s = make(EngineKind::Docker, agent.clone()).unwrap();
        assert_eq!((s.preset.as_deref(), s.keys.clone(), s.install.as_deref()), (Some("claude-code"), vec!["ANTHROPIC_API_KEY".to_string()], Some(p.install)));
        assert_eq!((s.workdir.as_deref(), s.ports.clone()), (Some("/workspace"), vec![Port { port: 3000, host_port: 3000 }]));

        assert!(make(EngineKind::Docker, NewSandbox { preset: Some("cursor".into()), ..agent.clone() }).unwrap_err().to_string().contains("no agent preset"));
        assert!(make(EngineKind::Docker, NewSandbox { keys: vec!["lower".into()], ..agent.clone() }).is_err());
        assert!(
            make(EngineKind::Docker, NewSandbox { keys: vec!["HTTPS_PROXY".into()], ..agent.clone() }).unwrap_err().to_string().contains("sets HTTPS_PROXY")
        );
        assert!(make(EngineKind::Docker, NewSandbox { keys: (0..9).map(|i| format!("KEY_{i}")).collect(), ..agent.clone() }).is_err());
        assert!(make(EngineKind::Docker, NewSandbox { env: vec![EnvPair { key: "ANTHROPIC_API_KEY".into(), value: "x".into() }], ..agent.clone() }).is_err());
        assert!(make(EngineKind::Docker, NewSandbox { env: vec![EnvPair { key: "A".into(), value: "two\nlines".into() }], ..agent.clone() }).is_err());
        assert!(make(EngineKind::Docker, NewSandbox { install: Some("x".repeat(MAX_INSTALL + 1)), ..agent.clone() }).is_err());
        assert!(make(EngineKind::Docker, NewSandbox { workdir: Some("relative".into()), ..agent.clone() }).is_err());
        assert!(
            make(EngineKind::Docker, NewSandbox { limits: Limits { swap_mb: Some(0), ..Limits::default() }, ..agent.clone() })
                .unwrap_err()
                .to_string()
                .contains("Set memory before swap")
        );
        let apple = NewSandbox { runtime: None, keys: Vec::new(), limits: Limits::default(), ..agent.clone() };
        assert!(matches!(make(EngineKind::Apple, apple.clone()), Err(EngineError::Unsupported(r)) if r.contains("Apple")), "Apple has no forwarders");
        assert!(matches!(make(EngineKind::Apple, NewSandbox { ports: Vec::new(), keys: vec!["GH_TOKEN".into()], ..apple }), Err(EngineError::Unsupported(_))));
    }

    #[test]
    fn approving_one_policy_never_approves_another() {
        let mut s = make(EngineKind::Docker, new("a")).unwrap();
        s.approved = Some(fingerprint(&s));
        assert!(!needs_review(&s));
        let mut wider = s.clone();
        wider.network = Network::Allow { hosts: vec!["github.com".into()] };
        assert!(needs_review(&wider), "a new host needs a new review");
        let mut writable = s.clone();
        writable.shares = vec![Share { host: folder(), target: "/w".into(), writable: true }];
        assert!(needs_review(&writable));
        let mut handed = s.clone();
        handed.handoff = Some(Handoff { key_sha256: "x".into(), agent: "cli".into(), since_ms: 1 });
        assert!(!needs_review(&handed), "handing it to an agent doesn't change what it can reach");
        let mut keyed = s.clone();
        keyed.keys = vec!["GH_TOKEN".into()];
        assert!(needs_review(&keyed), "a key it gets is part of what it can reach");
        let mut built = s.clone();
        built.devcontainer = Some(DevSource {
            file: "f".into(),
            dockerfile: Some("D".into()),
            context: Some(".".into()),
            build_args: Vec::new(),
            sha256: Some("1".into()),
            features: Vec::new(),
        });
        assert!(needs_review(&built), "a Dockerfile built outside it needs a review");
        let mut changed_dockerfile = built.clone();
        changed_dockerfile.approved = Some(fingerprint(&built));
        changed_dockerfile.devcontainer.as_mut().unwrap().sha256 = Some("2".into());
        assert!(needs_review(&changed_dockerfile), "so does a changed one");
        let mut roomy = s.clone();
        roomy.ports = vec![Port { port: 80, host_port: 8080 }];
        roomy.limits = Limits { cpus: Some(2.0), ..Limits::default() };
        roomy.install = Some("npm i".into());
        roomy.snapshots = vec![Snapshot { id: "1".into(), image: "x".into(), note: String::new(), created_ms: 1, size_bytes: None }];
        assert!(!needs_review(&roomy), "ports, limits, an install step and snapshots don't widen what it reaches");
    }

    #[test]
    fn the_review_names_everything_it_can_reach() {
        let mut s = make(EngineKind::Docker, new("a")).unwrap();
        let off = reach(&s);
        assert!(off[0].contains("gVisor (runsc)") && off[0].contains("not on Docker Engine's"), "{off:?}");
        assert!(off[1].starts_with("No network"));
        assert!(off.iter().any(|l| l == "No folders from this computer."));
        s.network = Network::Allow { hosts: vec!["github.com".into(), "*.npmjs.org".into()] };
        s.shares = vec![Share { host: folder(), target: "/src".into(), writable: false }, Share { host: folder(), target: "/out".into(), writable: true }];
        let open = reach(&s);
        assert!(open[1].contains("github.com, *.npmjs.org") && open[1].contains("ports 80 and 443"), "{open:?}");
        assert!(open.iter().any(|l| l.starts_with("Reads ") && l.contains("/src (read-only)")));
        assert!(open.iter().any(|l| l.starts_with("Reads and changes") && l.contains("/out")));

        s.keys = vec!["ANTHROPIC_API_KEY".into(), "OPENAI_API_KEY".into()];
        s.install = Some("npm install -g @anthropic-ai/claude-code".into());
        s.ports = vec![Port { port: 3000, host_port: 13000 }];
        s.limits = Limits { cpus: Some(2.0), memory_mb: Some(4096), swap_mb: Some(0), pids: Some(2048) };
        let agent = reach(&s);
        assert!(agent.iter().any(|l| l.starts_with("Gets ANTHROPIC_API_KEY and OPENAI_API_KEY from ")), "{agent:?}");
        assert!(agent.iter().any(|l| l == "The first time it starts, runs npm install -g @anthropic-ai/claude-code inside it."));
        assert!(agent.iter().any(|l| l == "Programs on this computer reach its port 3000 at 127.0.0.1:13000."));
        assert!(agent.iter().any(|l| l == "It can use up to 2 CPUs and 4 GB of memory with no swap, and run at most 2048 processes."), "{agent:?}");
        s.installed_ms = Some(1);
        assert!(!reach(&s).iter().any(|l| l.contains("first time")), "an install that ran isn't promised again");
        assert_eq!(
            Limits { memory_mb: Some(512), swap_mb: Some(1024), ..Limits::default() }.sentence().as_deref(),
            Some("It can use 512 MB of memory plus 1 GB of swap.")
        );
        assert_eq!(Limits { pids: Some(64), ..Limits::default() }.sentence().as_deref(), Some("It can run at most 64 processes."));
        assert_eq!(Limits::default().sentence(), None);
    }

    #[test]
    fn a_key_opens_one_sandbox_until_it_is_revoked_or_replaced() {
        let mut list = vec![make(EngineKind::Docker, new("a")).unwrap(), make(EngineKind::Docker, new("b")).unwrap()];
        let (a, b) = (list[0].id.clone(), list[1].id.clone());
        assert!(hand_off(&mut list, &a, "cli").unwrap_err().to_string().contains("Review"), "only a reviewed sandbox is handed over");
        for s in &mut list {
            s.approved = Some(fingerprint(s));
        }
        assert!(hand_off(&mut list, &a, "cursor").is_err());
        let key = hand_off(&mut list, &a, "cli").unwrap();
        assert_eq!(key.len(), 64);
        assert!(!serde_json::to_string(&list).unwrap().contains(&key), "the key itself is never saved");
        assert_eq!(holder(&list, &a, &key).unwrap().id, a);
        assert!(holder(&list, &b, &key).is_err(), "it opens no other sandbox");
        assert!(holder(&list, &a, "guess").is_err());
        let newer = hand_off(&mut list, &a, "vscode").unwrap();
        assert!(holder(&list, &a, &key).is_err(), "a new key replaces the old one");
        assert!(holder(&list, &a, &newer).is_ok());
        list[0].handoff = None;
        assert!(holder(&list, &a, &newer).unwrap_err().to_string().contains("revoked"));
    }

    #[test]
    fn the_container_gets_its_runtime_network_folders_and_gateway() {
        let mut s = make(EngineKind::Docker, new("Web Dev")).unwrap();
        s.shares = vec![Share { host: folder(), target: "/src".into(), writable: false }];
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = backend.args_run(&sandbox_spec(&s, None, &[])).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--runtime", "runsc"]) && has(&["--network", "none"]) && has(&["--hostname", "web-dev"]), "{args:?}");
        assert!(has(&["--volume", &format!("{}:/src:ro", folder())]));
        assert!(has(&["--label", &format!("{LABEL}={}", s.id)]));
        assert!(!args.iter().any(|a| a.contains("PROXY")), "no proxy without a network");
        assert_eq!(gateway_spec(&s).unwrap().map(|g| g.name), None, "no gateway either");

        s.network = Network::Allow { hosts: vec!["github.com".into()] };
        let args = backend.args_run(&sandbox_spec(&s, Some("172.22.0.2"), &[])).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--network", &inner_network(&s.id)]) && has(&["--add-host", "quayside-egress:172.22.0.2"]), "{args:?}");
        assert!(has(&["--env", "HTTPS_PROXY=http://quayside-egress:3128"]));
        let gateway = backend.args_spec(&gateway_spec(&s).unwrap().unwrap(), false).unwrap();
        assert_eq!(gateway[0], "create");
        assert!(gateway.windows(2).any(|w| w == ["--network", outer_network(&s.id).as_str()]));
        assert!(gateway.iter().any(|a| a == "acl allowed_domains dstdomain -n github.com"), "{gateway:?}");
        assert!(!gateway.iter().any(|a| a == "--runtime"), "the gateway runs outside the sandbox's kernel");

        let apple = Sandbox { engine: EngineKind::Apple, runtime: None, isolation: IsolationKind::AppleVm, network: Network::Off, ..s.clone() };
        assert_eq!(sandbox_spec(&apple, None, &[]).network, Some(inner_network(&s.id)), "Apple's containers get an internal network of their own");
    }

    #[test]
    fn keys_limits_ports_and_its_folder_reach_the_container_but_no_key_value_does() {
        let mut s = make(EngineKind::Docker, new("agent")).unwrap();
        s.keys = vec!["ANTHROPIC_API_KEY".into()];
        s.env = vec![EnvPair { key: "NODE_ENV".into(), value: "development".into() }];
        s.workdir = Some("/workspace".into());
        s.limits = Limits { cpus: Some(1.5), memory_mb: Some(2048), swap_mb: Some(512), pids: Some(256) };
        s.ports = vec![Port { port: 3000, host_port: 3000 }];
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = backend.args_run(&sandbox_spec(&s, None, &s.keys.clone())).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--env", "ANTHROPIC_API_KEY"]), "the key goes by name: {args:?}");
        assert!(has(&["--env", "NODE_ENV=development"]));
        assert!(has(&["--cpus", "1.5"]) && has(&["--memory", "2048m"]) && has(&["--memory-swap", "2560m"]) && has(&["--pids-limit", "256"]), "{args:?}");
        assert!(has(&["--workdir", "/workspace"]));
        assert!(has(&["--network", &inner_network(&s.id)]), "ports need a network to arrive on, even with the network off");
        assert!(!has(&["--env", "HTTPS_PROXY=http://quayside-egress:3128"]), "and it still has no way out");
        assert_eq!(exec_args(&s, &["ls".into()], None), ["exec", "-w", "/workspace", &container_name(&s.id), "ls"]);
        assert_eq!(s.limits.update_args("c"), ["update", "--cpus", "1.5", "--memory", "2048m", "--memory-swap", "2560m", "--pids-limit", "256", "c"]);
        s.restored = Some("2".into());
        s.snapshots = vec![Snapshot { id: "2".into(), image: snapshots::image_ref(&s.id, 2), note: String::new(), created_ms: 1, size_bytes: None }];
        assert_eq!(sandbox_spec(&s, None, &[]).image, snapshots::image_ref(&s.id, 2), "a restored sandbox is made from its snapshot");
    }

    #[test]
    fn a_devcontainer_dockerfile_builds_inside_its_context() {
        let mut s = sample();
        s.image = format!("quayside-sbx-{}:devcontainer", s.id);
        let dev = DevSource {
            file: "/p/.devcontainer/devcontainer.json".into(),
            dockerfile: Some("/p/.devcontainer/Dockerfile".into()),
            context: Some("/p".into()),
            build_args: vec![EnvPair { key: "VARIANT".into(), value: "24".into() }],
            sha256: Some("x".into()),
            features: Vec::new(),
        };
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = build_args(&backend, &s, &dev).unwrap();
        assert_eq!(args, ["build", "--progress", "plain", "-f", "/p/.devcontainer/Dockerfile", "-t", &s.image, "--build-arg", "VARIANT=24", "--", "/p"]);
        let podman = Backend { kind: EngineKind::Podman, exe: "podman".into(), prefix: Vec::new() };
        assert!(!build_args(&podman, &s, &dev).unwrap().contains(&"--progress".to_string()));
    }

    #[test]
    fn the_gateway_address_and_the_sandbox_hosts_entry_are_read_from_inspect() {
        let gw: Value = serde_json::json!({ "NetworkSettings": { "Networks": { "quayside-sbx-1a2b3c4d": { "IPAddress": "172.22.0.2" }, "quayside-sbx-1a2b3c4d-out": { "IPAddress": "172.23.0.2" } } } });
        assert_eq!(address_on(&gw, "quayside-sbx-1a2b3c4d").as_deref(), Some("172.22.0.2"));
        assert_eq!(address_on(&gw, "bridge"), None);
        let sbx: Value = serde_json::json!({ "HostConfig": { "ExtraHosts": ["quayside-egress:172.22.0.2"] } });
        assert!(points_at(&sbx, "172.22.0.2"));
        assert!(!points_at(&sbx, "172.22.0.3"));
        assert!(!points_at(&serde_json::json!({}), "172.22.0.2"));
        let s = Sandbox { network: Network::Allow { hosts: vec!["github.com".into()] }, ..sample() };
        assert_eq!(gateway_hosts(&s, &["pypi.org".into(), "github.com".into()]), ["github.com", "pypi.org"]);
    }

    #[test]
    fn status_follows_the_container_on_the_active_engine() {
        let s = make(EngineKind::Docker, new("a")).unwrap();
        let c = |state| Container {
            id: "1".into(),
            name: container_name(&s.id),
            image: "ubuntu".into(),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        };
        assert_eq!(status_of(&s, EngineKind::Docker, &[]), Status::NotCreated);
        assert_eq!(status_of(&s, EngineKind::Docker, &[c(ContainerState::Running)]), Status::Running);
        assert_eq!(status_of(&s, EngineKind::Docker, &[c(ContainerState::Exited)]), Status::Stopped);
        assert_eq!(status_of(&s, EngineKind::Podman, &[c(ContainerState::Running)]), Status::OtherEngine);
        assert_eq!(exec_args(&s, &["sh".into(), "-c".into(), "ls".into()], Some("/work")), ["exec", "-w", "/work", &container_name(&s.id), "sh", "-c", "ls"]);
        let mut forwarder = c(ContainerState::Running);
        forwarder.name = ports::forwarder_name(&s.id, 3000);
        let mut with_port = s.clone();
        with_port.ports = vec![Port { port: 3000, host_port: 3000 }, Port { port: 4000, host_port: 4000 }];
        let shown = view(&std::env::temp_dir(), &with_port, Status::Running, &[forwarder], None);
        assert_eq!(shown.ports.iter().map(|p| (p.port, p.open)).collect::<Vec<_>>(), [(3000, true), (4000, false)]);
    }

    #[test]
    fn reads_sandboxes_saved_by_0_9_0() {
        let saved: Saved = persist::fixtures::load("v0.9.0/sandboxes.json");
        assert_eq!(saved.sandboxes.len(), 2);
        let web = find(&saved.sandboxes, "web-dev").unwrap();
        assert_eq!((web.engine, web.runtime.as_deref(), web.isolation), (EngineKind::Docker, Some("runsc"), IsolationKind::Gvisor));
        assert_eq!(web.network, Network::Allow { hosts: vec!["github.com".into(), "*.npmjs.org".into()] });
        assert!(web.handoff.is_some());
        assert_eq!(web.approved.as_deref(), Some(fingerprint(web).as_str()), "the fingerprint of a reviewed policy never changes");
        let mac = find(&saved.sandboxes, "scratch").unwrap();
        assert_eq!((mac.isolation, mac.network.clone(), mac.approved.clone()), (IsolationKind::AppleVm, Network::Off, None));
        assert!(web.keys.is_empty() && web.ports.is_empty() && web.limits.is_empty() && web.snapshots.is_empty());
    }

    #[test]
    fn reads_agent_sandboxes_saved_by_0_12_0() {
        let saved: Saved = persist::fixtures::load("v0.12.0/sandboxes.json");
        let claude = find(&saved.sandboxes, "claude-shop").unwrap();
        assert_eq!((claude.preset.as_deref(), claude.keys.as_slice()), (Some("claude-code"), ["ANTHROPIC_API_KEY".to_string()].as_slice()));
        assert_eq!(claude.ports, vec![Port { port: 5173, host_port: 5173 }]);
        assert_eq!(claude.limits, Limits { cpus: None, memory_mb: Some(4096), swap_mb: Some(0), pids: Some(2048) });
        assert_eq!((claude.workdir.as_deref(), claude.installed_ms), (Some("/workspace"), Some(1798491700000)));
        assert_eq!(claude.snapshots.len(), 1);
        assert_eq!(claude.approved.as_deref(), Some(fingerprint(claude).as_str()), "a fingerprint with keys never changes either");
        let dev = find(&saved.sandboxes, "api-devcontainer").unwrap();
        let source = dev.devcontainer.as_ref().unwrap();
        assert_eq!((source.dockerfile.as_deref(), source.features.len()), (Some("C:\\src\\api\\.devcontainer\\Dockerfile"), 1));
        assert_eq!(dev.approved.as_deref(), Some(fingerprint(dev).as_str()));
        assert_eq!(dev.env, vec![EnvPair { key: "NODE_ENV".into(), value: "development".into() }]);
    }

    #[test]
    fn reads_microvm_sandboxes_saved_by_0_12_0() {
        let saved: Saved = persist::fixtures::load("v0.12.0/sandboxes-microvm.json");
        let review = find(&saved.sandboxes, "pr-review").unwrap();
        assert!(review.is_microvm() && review.runtime.is_none());
        assert_eq!((review.vm, review.limits.cpus, review.limits.memory_mb), (Some(microvm::VmSettings { disk_gb: 32 }), Some(4.0), Some(4096)));
        assert_eq!(review.approved.as_deref(), Some(fingerprint(review).as_str()), "a reviewed microVM's fingerprint never changes");
        let claude = find(&saved.sandboxes, "claude-vm").unwrap();
        assert_eq!((claude.preset.as_deref(), claude.vm, claude.limits_pending), (Some("claude-code"), Some(microvm::VmSettings { disk_gb: 16 }), true));
        assert_eq!(claude.snapshots[0].image, "snapshot-1.ext4", "a microVM's snapshot is a copy of its disk");
        assert_eq!(claude.approved.as_deref(), Some(fingerprint(claude).as_str()));
        assert!(claude.handoff.is_some() && claude.install.as_deref().is_some_and(|i| i.contains("nodejs.org")));
    }

    fn vm(name: &str) -> NewSandbox {
        NewSandbox { microvm: Some(microvm::NewVm::default()), ..NewSandbox::plain(name, "", Some("runsc"), Network::Off, Vec::new()) }
    }

    #[test]
    fn a_microvm_sandbox_runs_nvxs_ubuntu_with_whole_cpus_and_a_disk_of_its_own() {
        // A microVM needs no verified runtime: it brings its own kernel.
        let s = validate(EngineKind::Wslc, vm("pr"), &[], |_| false, |p| Path::new(p).is_dir()).unwrap();
        assert!(s.is_microvm() && s.runtime.is_none() && s.image.starts_with("nvx/ubuntu:26.04.1@"), "{s:?}");
        assert_eq!(s.vm, Some(microvm::VmSettings { disk_gb: microvm::DEFAULT_DISK_GB }));
        assert!(needs_review(&s), "nothing runs before the review");

        let make = |n: NewSandbox| validate(EngineKind::Docker, n, &[], |_| false, |p| Path::new(p).is_dir());
        assert!(make(NewSandbox { image: "--privileged".into(), ..vm("a") }).is_ok(), "the image isn't asked for, so nothing typed there runs");
        assert!(make(NewSandbox { limits: Limits { cpus: Some(3.0), ..Limits::default() }, ..vm("a") }).unwrap_err().to_string().contains("1, 2, 4 or 8"));
        assert!(matches!(make(NewSandbox { limits: Limits { pids: Some(64), ..Limits::default() }, ..vm("a") }), Err(EngineError::Unsupported(_))));
        assert!(make(NewSandbox { microvm: Some(microvm::NewVm { disk_gb: Some(1000) }), ..vm("a") }).is_err());
        let dev = NewSandbox { devcontainer: Some(NewDevSource { file: folder() }), ..vm("a") };
        assert!(matches!(make(dev), Err(EngineError::Unsupported(r)) if r.contains("devcontainer.json")));

        let share = |target: &str| NewSandbox { shares: vec![Share { host: folder(), target: target.into(), writable: false }], ..vm("a") };
        assert!(make(share("/work")).is_ok());
        assert!(make(share("/etc")).unwrap_err().to_string().contains("microVM's own system"));
        let nested = NewSandbox {
            shares: vec![
                Share { host: folder(), target: "/a".into(), writable: false },
                Share { host: std::env::temp_dir().join(".").display().to_string(), target: "/b".into(), writable: false },
            ],
            ..vm("a")
        };
        assert!(make(nested).is_err(), "one VM can't share a folder twice");

        // Keys and ports work in a microVM on any engine, Apple's included.
        let apple = validate(
            EngineKind::Apple,
            NewSandbox { keys: vec!["GH_TOKEN".into()], ports: vec![ports::NewPort { port: 3000, host_port: None }], ..vm("b") },
            &[],
            |_| false,
            |_| true,
        );
        assert!(apple.is_ok(), "{apple:?}");
    }

    #[test]
    fn a_microvms_review_names_its_kernel_proxy_and_machine() {
        let mut s = validate(EngineKind::Docker, vm("pr"), &[], |_| false, |_| true).unwrap();
        let off = reach(&s);
        assert!(
            off[0].contains("microVM of its own") && off[0].contains(microvm::release::KERNEL) && off[0].contains("apart from every container engine"),
            "{off:?}"
        );
        assert!(off[1].contains("no network device"), "{off:?}");
        assert!(off.iter().any(|l| l == "It has 2 CPUs, 1 GB of memory and a 16 GB disk of its own."), "{off:?}");
        s.network = Network::Allow { hosts: vec!["github.com".into()] };
        s.limits = Limits { cpus: Some(1.0), memory_mb: Some(512), ..Limits::default() };
        s.vm = Some(microvm::VmSettings { disk_gb: 4 });
        let open = reach(&s);
        assert!(open[1].contains("github.com") && open[1].contains("Quayside's proxy on this computer"), "{open:?}");
        assert!(open.iter().any(|l| l == "It has 1 CPU, 512 MB of memory and a 4 GB disk of its own."), "{open:?}");

        // Its disk size, CPUs and memory don't widen what it reaches; its network does.
        let mut approved = s.clone();
        approved.approved = Some(fingerprint(&approved));
        let mut bigger = approved.clone();
        bigger.vm = Some(microvm::VmSettings { disk_gb: 64 });
        bigger.limits = Limits { cpus: Some(8.0), memory_mb: Some(16384), ..Limits::default() };
        assert!(!needs_review(&bigger));
        let mut wider = approved.clone();
        wider.network = Network::Allow { hosts: vec!["github.com".into(), "pypi.org".into()] };
        assert!(needs_review(&wider));
    }

    #[test]
    fn rootless_podman_short_of_user_ids_says_how_to_map_more() {
        let podman = EngineError::Command {
            message: "Unable to copy from source docker://ubuntu/squid@sha256:ce85: unpacking failed (error: exit status 1; output: potentially insufficient UIDs or GIDs available in user namespace (requested 584792:584792 for /run))".into(),
            detail: None,
        };
        let said = unpack_refusal(egress::GATEWAY_IMAGE, podman).to_string();
        assert!(said.contains("/etc/subuid") && said.contains("podman system migrate"), "{said}");
        let other = unpack_refusal("alpine:3.21", EngineError::Command { message: "manifest unknown".into(), detail: None });
        assert!(matches!(other, EngineError::Command { message, .. } if message == "manifest unknown"), "other failures stay as they were");
    }
}
