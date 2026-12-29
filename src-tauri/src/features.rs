//! Labs: features that change the system, need administrator rights, open a listener or run in the
//! background ship behind a flag, off until someone turns it on in Settings > Labs. Managed
//! settings can turn a flag on or off and lock it, or hide it (`policy.rs`), and
//! `QUAYSIDE_FEATURES` turns flags on for CI smoke runs and performance runs.
//!
//! Backend work a flag covers checks [`enabled`]. A feature's MCP tools are listed only while it's
//! on and refuse calls with [`refusal`] otherwise; its CLI subcommands do the same.
//!
//! Every flag is defined here with what turning it on changes. A flag stays out of Labs, the docs
//! and `QUAYSIDE_FEATURES=all` until its feature lands and sets `shipped`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, RwLock},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::{LockExt, RwLockExt},
    persist,
    policy::{self, Policy, Rule},
    telemetry::{Health, HealthCheck},
};

/// Sent to the window with the new list whenever a flag, the policy or the environment changes one.
pub const EVENT: &str = "features-changed";
/// Turns flags on while Quayside runs: `all` for every shipped flag, or a list of ids.
pub const ENV: &str = "QUAYSIDE_FEATURES";
const FILE: &str = "features.json";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum FeatureId {
    ResourceSaver,
    LocalDomains,
    McpGateway,
    MicrovmSandboxes,
    WindowsContainers,
    UsbDevices,
    ParallelStacks,
    ChangeTimeline,
    LogAlerts,
    TestcontainersControl,
    LocalModels,
    Energy,
    LinuxMachines,
    QuaysideExtensions,
    PreviewLanguages,
    OrgReporting,
}

impl FeatureId {
    pub const ALL: [FeatureId; 16] = [
        FeatureId::ResourceSaver,
        FeatureId::LocalDomains,
        FeatureId::McpGateway,
        FeatureId::MicrovmSandboxes,
        FeatureId::WindowsContainers,
        FeatureId::UsbDevices,
        FeatureId::ParallelStacks,
        FeatureId::ChangeTimeline,
        FeatureId::LogAlerts,
        FeatureId::TestcontainersControl,
        FeatureId::LocalModels,
        FeatureId::Energy,
        FeatureId::LinuxMachines,
        FeatureId::QuaysideExtensions,
        FeatureId::PreviewLanguages,
        FeatureId::OrgReporting,
    ];

    /// The id as `features.json`, policies and `QUAYSIDE_FEATURES` write it.
    pub fn as_str(self) -> &'static str {
        match self {
            FeatureId::ResourceSaver => "resource-saver",
            FeatureId::LocalDomains => "local-domains",
            FeatureId::McpGateway => "mcp-gateway",
            FeatureId::MicrovmSandboxes => "microvm-sandboxes",
            FeatureId::WindowsContainers => "windows-containers",
            FeatureId::UsbDevices => "usb-devices",
            FeatureId::ParallelStacks => "parallel-stacks",
            FeatureId::ChangeTimeline => "change-timeline",
            FeatureId::LogAlerts => "log-alerts",
            FeatureId::TestcontainersControl => "testcontainers-control",
            FeatureId::LocalModels => "local-models",
            FeatureId::Energy => "energy",
            FeatureId::LinuxMachines => "linux-machines",
            FeatureId::QuaysideExtensions => "quayside-extensions",
            FeatureId::PreviewLanguages => "preview-languages",
            FeatureId::OrgReporting => "org-reporting",
        }
    }

    pub fn parse(name: &str) -> Option<FeatureId> {
        Self::ALL.into_iter().find(|id| id.as_str() == name)
    }
}

/// The kind of change a flag makes, which picks its icon in Labs.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EffectKind {
    Listens,
    Downloads,
    Installs,
    Admin,
    Background,
    Changes,
    Writes,
    Sends,
}

/// One thing turning a flag on changes, in a few words.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effect {
    pub kind: EffectKind,
    pub text: &'static str,
}

const fn fx(kind: EffectKind, text: &'static str) -> Effect {
    Effect { kind, text }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    fn name(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Macos => "macOS",
            Os::Linux => "Linux",
        }
    }
}

/// Where Quayside runs: the OS, and the engines it can run there.
#[derive(Clone, Copy, Debug)]
pub struct Here {
    pub os: Os,
    pub engines: &'static [EngineKind],
}

impl Here {
    pub const NOW: Here = Here {
        os: if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        },
        engines: EngineKind::HERE,
    };
}

/// A flag and what turning it on changes.
#[derive(Clone, Copy)]
pub struct Meta {
    pub id: FeatureId,
    pub title: &'static str,
    pub summary: &'static str,
    pub effects: &'static [Effect],
    /// The OSes it runs on; empty for every one.
    pub os: &'static [Os],
    /// Engines it needs one of; empty for any.
    pub engines: &'static [EngineKind],
    /// A policy key it can't work without, and what Labs says when it's missing.
    pub needs_policy: Option<(&'static str, &'static str)>,
    /// Its docs page, with an anchor when it's a section.
    pub docs: &'static str,
    /// Turning it on or off takes effect when Quayside restarts.
    pub restart: bool,
    /// Its feature has landed, so it shows in Labs.
    pub shipped: bool,
}

use EffectKind::*;

/// Every flag, in `FeatureId` order. A feature fills in its entry as it lands.
pub const CATALOG: [Meta; 16] = [
    Meta {
        id: FeatureId::ResourceSaver,
        title: "Resource saver",
        summary: "Stops an engine after it sits idle and starts it again when a container, the Docker API or Quayside needs it.",
        effects: &[fx(Background, "Watches for idle engines in the background"), fx(Changes, "Stops idle engines and starts them on demand")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "engines#resource-saver",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::LocalDomains,
        title: "Local domains and HTTPS",
        summary: "Opens containers at names such as web.shop.localhost over HTTPS, with a certificate authority that signs only .localhost names.",
        effects: &[
            fx(Listens, "Listens on 127.0.0.1 and ::1, ports 80 and 443"),
            fx(Writes, "Keeps a certificate authority's key in the credential store"),
            fx(Installs, "Adds it to your trusted roots once you choose Trust"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "local-domains",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::McpGateway,
        title: "MCP gateway",
        summary: "Runs MCP servers from the MCP Registry in sandboxes and offers their tools to agents through Quayside, each tool off, asking first or allowed.",
        effects: &[
            fx(Downloads, "Pulls an image for each server you add, and its package the first time it starts"),
            fx(Background, "Runs a server in its sandbox while agents use it, and stops it when it sits idle"),
            fx(Sends, "Searches the MCP Registry when you look for a server"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "mcp-gateway",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::MicrovmSandboxes,
        title: "microVM sandboxes",
        summary: "Runs each sandbox in its own small virtual machine on Windows.",
        effects: &[
            fx(Downloads, "Downloads a pinned VM runtime of about 69 MB from GitHub"),
            fx(Admin, "Asks for administrator rights to turn on Windows Hypervisor Platform"),
        ],
        os: &[Os::Windows],
        engines: &[],
        needs_policy: None,
        docs: "sandboxes#microvms-on-windows",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::WindowsContainers,
        title: "Windows containers",
        summary: "Runs Windows containers beside your Linux engine, with Docker's Windows engine as a service of Quayside's own.",
        effects: &[
            fx(Downloads, "Downloads Docker's Windows engine, about 52 MB"),
            fx(Installs, "Installs it as a Windows service that starts only when Quayside needs it"),
            fx(Admin, "Asks for administrator rights once, to turn on Windows' Containers feature and install the service"),
        ],
        os: &[Os::Windows],
        engines: &[],
        needs_policy: None,
        docs: "engines#windows-containers",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::UsbDevices,
        title: "USB devices",
        summary: "Gives containers this computer's USB and serial devices: on Windows through usbipd-win and WSL, on Linux directly.",
        effects: &[fx(Installs, "Installs usbipd-win on Windows"), fx(Admin, "Asks for administrator rights once to share a device")],
        os: &[Os::Windows, Os::Linux],
        engines: &[],
        needs_policy: None,
        docs: "usb-devices",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::ParallelStacks,
        title: "Parallel stacks",
        summary: "Gives Compose files in git worktrees their own project names and host ports, so branches run side by side.",
        effects: &[fx(Changes, "Renames worktree projects and moves their host ports")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "apps#parallel-stacks",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::ChangeTimeline,
        title: "Change timeline",
        summary: "Records engine events and Quayside's own actions, so apps and containers show what changed, when and who did it.",
        effects: &[
            fx(Writes, "Keeps up to 5 MB per app or container in Quayside's data folder, for 30 days"),
            fx(Background, "Follows engine events in the background"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "app-details#timeline",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::LogAlerts,
        title: "Log alert rules",
        summary: "Checks the logs of the containers your rules name and notifies you when a rule fires.",
        effects: &[fx(Background, "Follows the logs your rules name in the background"), fx(Sends, "Calls a rule's webhook over HTTPS when it fires")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "container-details#alert-rules",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::TestcontainersControl,
        title: "Keep test containers and stable ports",
        summary: "Holds back removals from test runs so you can look inside, and gives containers fixed loopback ports you pick.",
        effects: &[fx(Changes, "Holds back removals from test runs until you release them"), fx(Listens, "Listens on loopback ports you pick")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "testcontainers",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::LocalModels,
        title: "Local models",
        summary: "Finds the model servers on this computer, pulls the models you choose and provides the models compose files declare.",
        effects: &[
            fx(Downloads, "Pulls the models you choose, and the ones a compose file declares"),
            fx(Changes, "Runs Ollama in a container for apps with models, where Docker Model Runner isn't running"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "local-models",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::Energy,
        title: "Energy estimates",
        summary: "Estimates the power engines and containers use from their CPU time and a power model of this computer.",
        effects: &[fx(Background, "Samples power and CPU use every 10 seconds on battery")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "container-details#energy",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::LinuxMachines,
        title: "Linux machines",
        summary: "Lists the Linux machines on this computer, and makes, copies, snapshots and removes WSL distros, Lima instances and Apple's container machines.",
        effects: &[
            fx(Downloads, "Downloads a pinned root file system for each new machine"),
            fx(Changes, "Creates, starts, stops and removes Linux machines"),
            fx(Writes, "Keeps snapshots in Quayside's data folder"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "machines",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::QuaysideExtensions,
        title: "Quayside extensions",
        summary: "Runs extensions built for Quayside, each with only the permissions you grant it, and lets you build your own from a folder.",
        effects: &[
            fx(Downloads, "Pulls the extension images you install"),
            fx(Listens, "Serves extension pages on 127.0.0.1 and [::1]"),
            fx(Changes, "Runs their code in an isolated frame"),
        ],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "extension-api",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::PreviewLanguages,
        title: "Preview languages",
        summary: "Lists machine-translated languages under Appearance before native speakers have checked them, with a pseudo-locale that shows where longer text gets cut off.",
        effects: &[fx(Changes, "Shows machine-translated languages and the pseudo-locale under Appearance")],
        os: &[],
        engines: &[],
        needs_policy: None,
        docs: "settings#language",
        restart: false,
        shipped: true,
    },
    Meta {
        id: FeatureId::OrgReporting,
        title: "Organization reporting",
        summary: "Sends a summary of this Quayside to your organization's collector at the endpoint its policy names.",
        effects: &[
            fx(Sends, "Sends Quayside's version, engines and vulnerability totals to your organization"),
            fx(Background, "Sends on the schedule your organization's policy sets"),
        ],
        os: &[],
        engines: &[],
        needs_policy: Some(("reporting.endpoint", "Needs a collector from your organization's policy")),
        docs: "managed-settings#organization-reporting",
        restart: false,
        shipped: true,
    },
];

pub fn meta(id: FeatureId) -> &'static Meta {
    &CATALOG[id as usize]
}

// ───────────── State ─────────────

/// What `features.json` holds.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// Flags the user turned on, by id. Ids this version doesn't know are kept for one that does.
    #[serde(default)]
    pub on: BTreeSet<String>,
    /// Flags the user has turned on before, so turning one on again doesn't ask first.
    #[serde(default)]
    pub confirmed: BTreeSet<String>,
}

/// `QUAYSIDE_FEATURES`, read once when Quayside starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Env {
    raw: Option<String>,
    all: bool,
    named: BTreeSet<FeatureId>,
    unknown: Vec<String>,
}

impl Env {
    pub fn parse(raw: Option<&str>) -> Env {
        let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else { return Env::default() };
        let mut env = Env { raw: Some(raw.to_string()), ..Env::default() };
        for name in raw.split([',', ';', ' ']).map(str::trim).filter(|n| !n.is_empty()) {
            let lower = name.to_ascii_lowercase();
            match FeatureId::parse(&lower) {
                _ if lower == "all" => env.all = true,
                Some(id) => {
                    env.named.insert(id);
                }
                None => env.unknown.push(name.chars().filter(|c| !c.is_control()).take(40).collect()),
            }
        }
        env
    }

    /// `all` turns on every shipped flag; naming one turns it on even before it ships, for the
    /// people building it.
    fn turns_on(&self, meta: &Meta) -> bool {
        (self.all && meta.shipped) || self.named.contains(&meta.id)
    }
}

/// Who holds a flag where it is.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "by", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Lock {
    /// An organization's policy, and where it is.
    Policy { rule: Rule, source: String },
    /// `QUAYSIDE_FEATURES`, as set.
    Environment { value: String },
}

/// One flag as Labs shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Feature {
    pub id: FeatureId,
    pub title: &'static str,
    pub summary: &'static str,
    pub effects: &'static [Effect],
    pub docs: &'static str,
    pub restart: bool,
    pub shipped: bool,
    /// On, after the policy, `QUAYSIDE_FEATURES` and where Quayside runs have had their say.
    pub on: bool,
    /// What applies now: for a flag that needs a restart, what it was when Quayside started.
    pub active: bool,
    /// Left out of Labs by policy.
    pub hidden: bool,
    pub lock: Option<Lock>,
    pub available: bool,
    /// Why it isn't available: "Windows only".
    pub reason: Option<String>,
    pub confirmed: bool,
}

/// Why a flag can't run here, if it can't.
fn unavailable(meta: &Meta, policy: &Policy, here: Here) -> Option<String> {
    if !meta.os.is_empty() && !meta.os.contains(&here.os) {
        let names: Vec<&str> = meta.os.iter().map(|o| o.name()).collect();
        return Some(format!("{} only", names.join(" and ")));
    }
    if !meta.engines.is_empty() && !meta.engines.iter().any(|e| here.engines.contains(e)) {
        let names: Vec<&str> = meta.engines.iter().map(|e| e.display_name()).collect();
        return Some(format!("Needs {}", names.join(" or ")));
    }
    match meta.needs_policy {
        Some((key, reason)) if !policy.has(key) => Some(reason.to_string()),
        _ => None,
    }
}

/// A flag after the policy, `QUAYSIDE_FEATURES` and the user's choice, in that order.
fn evaluate(meta: &Meta, store: &Store, policy: &Policy, env: &Env, here: Here) -> Feature {
    let reason = unavailable(meta, policy, here);
    let rule = policy.rule(meta.id.as_str());
    let (on, lock) = match rule {
        Some((Rule::On, source)) if meta.shipped => (true, Some(Lock::Policy { rule: Rule::On, source: source.to_string() })),
        Some((rule @ (Rule::Off | Rule::Hidden), source)) => (false, Some(Lock::Policy { rule, source: source.to_string() })),
        _ if env.turns_on(meta) => (true, Some(Lock::Environment { value: env.raw.clone().unwrap_or_default() })),
        _ => (meta.shipped && store.on.contains(meta.id.as_str()), None),
    };
    let on = on && reason.is_none();
    Feature {
        id: meta.id,
        title: meta.title,
        summary: meta.summary,
        effects: meta.effects,
        docs: meta.docs,
        restart: meta.restart,
        shipped: meta.shipped,
        on,
        active: on,
        hidden: matches!(rule, Some((Rule::Hidden, _))),
        lock,
        available: reason.is_none(),
        reason,
        confirmed: store.confirmed.contains(meta.id.as_str()),
    }
}

/// Refuses a change Labs can't make, saying why.
fn check_change(feature: &Feature, on: bool) -> EngineResult<()> {
    let title = feature.title;
    if !feature.shipped {
        return Err(EngineError::InvalidInput(format!("{title} isn't in Labs yet.")));
    }
    match &feature.lock {
        Some(Lock::Policy { .. }) => return Err(EngineError::InvalidInput(format!("Your organization manages {title}, so it can't be changed here."))),
        Some(Lock::Environment { .. }) => {
            return Err(EngineError::InvalidInput(format!("{ENV} turns {title} on while Quayside runs. Start Quayside without it to change this.")));
        }
        None => {}
    }
    match &feature.reason {
        Some(reason) if on => Err(EngineError::InvalidInput(format!("{title} can't run here: {reason}."))),
        _ => Ok(()),
    }
}

fn apply(store: &mut Store, id: FeatureId, on: bool) {
    if on {
        store.on.insert(id.as_str().to_string());
        store.confirmed.insert(id.as_str().to_string());
    } else {
        store.on.remove(id.as_str());
    }
}

struct State {
    path: Option<PathBuf>,
    store: Store,
    env: Env,
    /// What each flag that needs a restart was when Quayside started; it holds until the next start.
    started: BTreeMap<FeatureId, bool>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);
/// Serializes read-modify-write of `features.json`, so two changes at once can't lose one.
static WRITE: Mutex<()> = Mutex::new(());
/// Counts changes, for MCP connections that list a feature's tools.
static CHANGES: LazyLock<tokio::sync::watch::Sender<u64>> = LazyLock::new(|| tokio::sync::watch::channel(0).0);

fn load(path: Option<PathBuf>) -> State {
    let store = path.as_deref().and_then(persist::load_json::<Store>).unwrap_or_default();
    let env = Env::parse(std::env::var(ENV).ok().as_deref());
    let policy = policy::current();
    let started = CATALOG.iter().filter(|m| m.restart).map(|m| (m.id, evaluate(m, &store, &policy, &env, Here::NOW).on)).collect();
    State { path, store, env, started }
}

/// Reads `features.json` from the data folder, and `QUAYSIDE_FEATURES`.
pub fn init(data_dir: &Path) {
    let state = load(Some(data_dir.join(FILE)));
    if let Some(raw) = &state.env.raw {
        crate::telemetry::event(crate::telemetry::Level::Info, "labs.environment", format_args!("{ENV}={raw}"), &[]);
    }
    *STATE.write_safe() = Some(state);
}

/// Runs `f` on the state, reading it from the data folder first when nothing has: the MCP relay
/// and CLI subcommands run outside the app.
fn with<T>(f: impl FnOnce(&State) -> T) -> T {
    if let Some(state) = STATE.read_safe().as_ref() {
        return f(state);
    }
    let state = load(crate::home::dir().map(|dir| dir.join(FILE)));
    let mut guard = STATE.write_safe();
    f(guard.get_or_insert(state))
}

fn listed(state: &State, policy: &Policy) -> Vec<Feature> {
    CATALOG
        .iter()
        .map(|meta| {
            let mut feature = evaluate(meta, &state.store, policy, &state.env, Here::NOW);
            if let Some(&was) = state.started.get(&meta.id) {
                feature.active = was;
            }
            feature
        })
        .collect()
}

/// Every flag, shipped or not, as it stands.
pub fn list() -> Vec<Feature> {
    let policy = policy::current();
    with(|state| listed(state, &policy))
}

/// Whether backend work behind `id` runs now.
pub fn enabled(id: FeatureId) -> bool {
    let policy = policy::current();
    with(|state| match state.started.get(&id) {
        Some(&was) => was,
        None => evaluate(meta(id), &state.store, &policy, &state.env, Here::NOW).on,
    })
}

/// The ids of the flags on now, for get_engines.
pub fn enabled_ids() -> Vec<&'static str> {
    list().into_iter().filter(|f| f.active).map(|f| f.id.as_str()).collect()
}

/// What an MCP tool or CLI subcommand of a feature that's off says instead of running.
pub fn refusal(id: FeatureId) -> String {
    let feature = list().into_iter().find(|f| f.id == id);
    let Some(feature) = feature else { return String::new() };
    let title = feature.title;
    match (&feature.lock, &feature.reason) {
        (Some(Lock::Policy { rule: Rule::Off | Rule::Hidden, .. }), _) => format!("Your organization turned off {title} in Quayside, so this isn't available."),
        (_, Some(reason)) => format!("{title} can't run here: {reason}."),
        _ if feature.on && !feature.active => format!("{title} turns on when Quayside restarts. Ask the user to restart Quayside."),
        _ => format!("{title} is off. The user can turn it on in Quayside under Settings > Labs."),
    }
}

/// Every flag, and `QUAYSIDE_FEATURES` when it's set.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub features: Vec<Feature>,
    pub environment: Option<Environment>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub value: String,
    /// Names in it that aren't flags.
    pub unknown: Vec<String>,
}

pub fn view() -> View {
    let policy = policy::current();
    with(|state| View {
        features: listed(state, &policy),
        environment: state.env.raw.clone().map(|value| Environment { value, unknown: state.env.unknown.clone() }),
    })
}

/// Tells the window and connected agents that flags changed.
pub fn changed(app: &AppHandle) {
    let _ = app.emit(EVENT, view());
    CHANGES.send_modify(|n| *n = n.wrapping_add(1));
}

/// Wakes on every change to the flags, for an MCP connection to recheck its tool list.
pub fn subscribe() -> tokio::sync::watch::Receiver<u64> {
    CHANGES.subscribe()
}

fn set(id: &str, on: bool) -> EngineResult<&'static str> {
    let id = FeatureId::parse(id).ok_or_else(|| {
        let shown: String = id.chars().filter(|c| !c.is_control()).take(40).collect();
        EngineError::InvalidInput(format!("Quayside has no Labs feature named {shown}."))
    })?;
    let _write = WRITE.lock_safe();
    let policy = policy::current();
    let (feature, mut store, path) = with(|state| (evaluate(meta(id), &state.store, &policy, &state.env, Here::NOW), state.store.clone(), state.path.clone()));
    check_change(&feature, on)?;
    apply(&mut store, id, on);
    if let Some(path) = &path {
        persist::write_json(path, &store).map_err(|e| EngineError::Io(format!("Quayside couldn't save Labs: {e}")))?;
    }
    if let Some(state) = STATE.write_safe().as_mut() {
        state.store = store;
    }
    Ok(feature.title)
}

#[crate::telemetry::command]
pub fn features_list() -> View {
    view()
}

/// Turns a flag on or off. The first time it goes on, the window has already shown what it changes.
#[crate::telemetry::command]
pub fn features_set(app: AppHandle, id: String, on: bool) -> EngineResult<View> {
    let result = set(&id, on);
    let what = format!("Turn {} {}", if on { "on" } else { "off" }, result.as_ref().map_or(id.as_str(), |title| *title));
    crate::telemetry::outcome("labs.changed", what, &[("quayside.feature", id.chars().take(40).collect())], &result);
    result?;
    changed(&app);
    Ok(view())
}

/// What Diagnostics says while `QUAYSIDE_FEATURES` is set.
pub fn health_checks() -> Vec<HealthCheck> {
    let env = with(|state| state.env.clone());
    let Some(raw) = env.raw.clone() else { return Vec::new() };
    let on: Vec<&str> = CATALOG.iter().filter(|m| env.turns_on(m)).map(|m| m.title).collect();
    let mut summary = match on.as_slice() {
        [] => format!("{ENV} is set but turns no Labs feature on."),
        [one] => format!("{ENV} turns on {one} while Quayside runs."),
        [rest @ .., last] => format!("{ENV} turns on {} and {last} while Quayside runs.", rest.join(", ")),
    };
    if !env.unknown.is_empty() {
        summary.push_str(&format!(" Quayside has no Labs feature named {}.", env.unknown.join(" or ")));
    }
    vec![HealthCheck {
        id: "labs-environment".into(),
        label: "Labs".into(),
        status: if env.unknown.is_empty() { Health::Info } else { Health::Warn },
        summary,
        detail: Some(format!("{ENV}={raw}")),
        duration_ms: None,
    }]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const WINDOWS: Here = Here { os: Os::Windows, engines: &[EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman] };
    const MAC: Here = Here { os: Os::Macos, engines: &[EngineKind::Docker, EngineKind::Podman, EngineKind::Apple] };

    /// A shipped copy of a flag, for flags that haven't shipped yet.
    fn shipped(id: FeatureId) -> Meta {
        Meta { shipped: true, ..*meta(id) }
    }

    /// A copy of a flag before it shipped, for the rules about those, whichever flags have shipped.
    fn unshipped(id: FeatureId) -> Meta {
        Meta { shipped: false, ..*meta(id) }
    }

    fn policy(value: serde_json::Value) -> Policy {
        policy::from_value("policy.json", value)
    }

    #[test]
    fn the_catalog_is_in_id_order_and_ids_match_serde() {
        for (i, id) in FeatureId::ALL.into_iter().enumerate() {
            assert_eq!(id as usize, i);
            assert_eq!(CATALOG[i].id, id);
            assert_eq!(serde_json::to_value(id).unwrap(), json!(id.as_str()));
            assert_eq!(FeatureId::parse(id.as_str()), Some(id));
            let m = meta(id);
            assert!(!m.title.is_empty() && m.summary.ends_with('.') && !m.effects.is_empty() && !m.docs.is_empty(), "{}", id.as_str());
            assert!(m.effects.iter().all(|e| !e.text.ends_with('.')), "{}: effects are a few words, not sentences", id.as_str());
        }
        assert_eq!(FeatureId::parse("Energy"), None, "ids are lowercase");
    }

    #[test]
    fn every_flag_starts_off() {
        let none = Policy::default();
        for meta in &CATALOG {
            let feature = evaluate(meta, &Store::default(), &none, &Env::default(), WINDOWS);
            assert!(!feature.on && !feature.active && feature.lock.is_none() && !feature.confirmed, "{}", meta.id.as_str());
        }
        let energy = shipped(FeatureId::Energy);
        assert!(!evaluate(&energy, &Store::default(), &none, &Env::default(), WINDOWS).on, "shipped flags start off too");
    }

    #[test]
    fn a_choice_turns_a_shipped_flag_on_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("quayside-features-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE);
        let mut store = Store::default();
        apply(&mut store, FeatureId::Energy, true);
        persist::write_json(&path, &store).unwrap();
        let read: Store = persist::load_json(&path).unwrap();
        assert_eq!(read, store);
        let energy = shipped(FeatureId::Energy);
        let feature = evaluate(&energy, &read, &Policy::default(), &Env::default(), WINDOWS);
        assert!(feature.on && feature.confirmed);

        apply(&mut store, FeatureId::Energy, false);
        let feature = evaluate(&energy, &store, &Policy::default(), &Env::default(), WINDOWS);
        assert!(!feature.on && feature.confirmed, "turning it off keeps it confirmed, so on again doesn't ask");
        assert!(
            !evaluate(&unshipped(FeatureId::Energy), &read, &Policy::default(), &Env::default(), WINDOWS).on,
            "a choice can't turn on a flag that hasn't shipped"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_policy_beats_the_users_choice_and_says_where_it_is() {
        let energy = shipped(FeatureId::Energy);
        let mut chosen = Store::default();
        apply(&mut chosen, FeatureId::Energy, true);
        let off = policy(json!({ "features": { "energy": "off" } }));
        let feature = evaluate(&energy, &chosen, &off, &Env::default(), WINDOWS);
        assert!(!feature.on && !feature.hidden);
        assert!(matches!(&feature.lock, Some(Lock::Policy { rule: Rule::Off, source }) if source.ends_with(".json")));
        assert!(check_change(&feature, true).unwrap_err().to_string().contains("Your organization manages Energy estimates"));
        assert!(check_change(&feature, false).is_err(), "a lock holds both ways");

        let on = policy(json!({ "features": { "energy": "on" } }));
        let feature = evaluate(&energy, &Store::default(), &on, &Env::default(), WINDOWS);
        assert!(feature.on && matches!(feature.lock, Some(Lock::Policy { rule: Rule::On, .. })));
        assert!(
            !evaluate(&unshipped(FeatureId::Energy), &Store::default(), &on, &Env::default(), WINDOWS).on,
            "a policy can't turn on a flag that hasn't shipped"
        );

        let hidden = policy(json!({ "features": { "energy": "hidden" } }));
        let feature = evaluate(&energy, &chosen, &hidden, &Env::default(), WINDOWS);
        assert!(!feature.on && feature.hidden);
        let all = Env::parse(Some("all"));
        assert!(!evaluate(&energy, &chosen, &off, &all, WINDOWS).on, "the policy beats QUAYSIDE_FEATURES too");
    }

    #[test]
    fn quayside_features_turns_shipped_flags_on_and_names_unshipped_ones() {
        let all = Env::parse(Some("all"));
        let energy = shipped(FeatureId::Energy);
        let feature = evaluate(&energy, &Store::default(), &Policy::default(), &all, WINDOWS);
        assert!(feature.on && matches!(&feature.lock, Some(Lock::Environment { value }) if value == "all"));
        assert!(check_change(&feature, false).unwrap_err().to_string().contains("QUAYSIDE_FEATURES turns Energy estimates on"));
        assert!(!evaluate(&unshipped(FeatureId::Energy), &Store::default(), &Policy::default(), &all, WINDOWS).on, "all leaves flags that haven't shipped off");

        let named = Env::parse(Some(" energy, Local-Models ;warp-drive "));
        assert!(
            evaluate(&unshipped(FeatureId::Energy), &Store::default(), &Policy::default(), &named, WINDOWS).on,
            "naming a flag turns it on before it ships"
        );
        assert!(evaluate(meta(FeatureId::LocalModels), &Store::default(), &Policy::default(), &named, WINDOWS).on);
        assert!(!evaluate(meta(FeatureId::UsbDevices), &Store::default(), &Policy::default(), &named, WINDOWS).on);
        assert_eq!(named.unknown, ["warp-drive"]);
        assert_eq!(Env::parse(Some("  ")), Env::default());
        assert_eq!(Env::parse(None), Env::default());
    }

    #[test]
    fn a_flag_says_why_it_cant_run_here() {
        let containers = shipped(FeatureId::WindowsContainers);
        let feature = evaluate(&containers, &Store::default(), &Policy::default(), &Env::default(), MAC);
        assert_eq!((feature.available, feature.reason.as_deref()), (false, Some("Windows only")));
        assert!(check_change(&feature, true).unwrap_err().to_string().contains("can't run here: Windows only"));
        assert!(check_change(&feature, false).is_ok(), "turning off is always fine");
        assert!(!evaluate(&containers, &Store::default(), &Policy::default(), &Env::parse(Some("windows-containers")), MAC).on);
        assert!(evaluate(&containers, &Store::default(), &Policy::default(), &Env::default(), WINDOWS).available);
        let usb = shipped(FeatureId::UsbDevices);
        assert_eq!(evaluate(&usb, &Store::default(), &Policy::default(), &Env::default(), MAC).reason.as_deref(), Some("Windows and Linux only"));

        let reporting = shipped(FeatureId::OrgReporting);
        let feature = evaluate(&reporting, &Store::default(), &Policy::default(), &Env::default(), WINDOWS);
        assert_eq!(feature.reason.as_deref(), Some("Needs a collector from your organization's policy"));
        let collector = policy(json!({ "reporting": { "endpoint": "https://collector.contoso.com" } }));
        assert!(evaluate(&reporting, &Store::default(), &collector, &Env::default(), WINDOWS).available);

        let apple_only = Meta { engines: &[EngineKind::Apple], ..shipped(FeatureId::Energy) };
        assert_eq!(evaluate(&apple_only, &Store::default(), &Policy::default(), &Env::default(), WINDOWS).reason.as_deref(), Some("Needs Apple Containers"));
        assert!(evaluate(&apple_only, &Store::default(), &Policy::default(), &Env::default(), MAC).available);
    }

    #[test]
    fn labs_refuses_flags_that_havent_shipped() {
        let feature = evaluate(&unshipped(FeatureId::Energy), &Store::default(), &Policy::default(), &Env::default(), WINDOWS);
        assert_eq!(check_change(&feature, true).unwrap_err().to_string(), "Energy estimates isn't in Labs yet.");
    }

    #[test]
    fn the_shipped_features_file_still_reads() {
        let store: Store = persist::fixtures::load("v0.12.0/features.json");
        assert_eq!(store.on.iter().collect::<Vec<_>>(), ["energy", "resource-saver"]);
        assert!(store.confirmed.contains("local-domains"));
        let unknown: Store = serde_json::from_str(r#"{ "on": ["warp-drive"], "later": true }"#).unwrap();
        assert!(unknown.on.contains("warp-drive"), "ids from a newer Quayside are kept");
    }
}
