//! Compose projects: reading a compose file into a normalized project, and the labels and names
//! Compose uses, so apps Quayside starts look exactly like apps started by `docker compose`.
//!
//! Quayside covers the subset of the Compose Specification that apps use day to day. Anything it
//! doesn't apply is reported as a warning rather than silently ignored.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use oneyaml::{Mapping, Value as Yaml};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    EnvVar, compose_merge,
    error::{EngineError, EngineResult},
    files, split_command,
};

// ───────────── What a project was read from ─────────────

/// The files a project was read from, each with the SHA-256 of what was read, or None where a
/// file was looked for and wasn't there (an override file, `.env`), so one made later counts as a
/// change. A run that reads the same files with the same hashes reads the same project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs(BTreeMap<PathBuf, Option<String>>);

thread_local! {
    /// What the `recorded` call running on this thread has read so far.
    static READING: RefCell<Option<BTreeMap<PathBuf, Option<String>>>> = const { RefCell::new(None) };
}

impl Inputs {
    /// Notes a file read (its bytes) or looked for and missing (None), while `recorded` runs. It
    /// hashes nothing otherwise, so ordinary reads cost one thread-local check.
    pub fn note(path: &Path, bytes: Option<&[u8]>) {
        READING.with(|r| {
            if let Some(read) = r.borrow_mut().as_mut() {
                // A file read twice in one load (a stack's second parse) keeps its first reading.
                read.entry(path.to_path_buf()).or_insert_with(|| bytes.map(sha256));
            }
        });
    }

    /// Adds files read elsewhere, such as a dev container's devcontainer.json.
    pub fn add(&mut self, path: &Path, bytes: Option<&[u8]>) {
        self.0.insert(path.to_path_buf(), bytes.map(sha256));
    }

    /// Folds in another reading's files.
    pub fn extend(&mut self, other: Inputs) {
        for (path, hash) in other.0 {
            self.0.entry(path).or_insert(hash);
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.0.keys().map(PathBuf::as_path)
    }

    /// The first file that differs between this reading and `now`: changed, made or removed, and
    /// otherwise one read before and not now or now and not before (an env file a changed file no
    /// longer names, or newly names).
    pub fn changed(&self, now: &Inputs) -> Option<PathBuf> {
        let differs = self.0.iter().find(|(path, hash)| now.0.get(*path).is_some_and(|h| h != *hash)).map(|(p, _)| p.clone());
        differs.or_else(|| self.0.keys().find(|p| !now.0.contains_key(*p)).cloned()).or_else(|| now.0.keys().find(|p| !self.0.contains_key(*p)).cloned())
    }
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Runs `f`, which reads a project, and returns the files it read with their hashes.
pub fn recorded<T>(f: impl FnOnce() -> T) -> (T, Inputs) {
    let before = READING.with(|r| r.borrow_mut().replace(BTreeMap::new()));
    let value = f();
    let read = READING.with(|r| std::mem::replace(&mut *r.borrow_mut(), before)).unwrap_or_default();
    // A reading nested in another counts for both.
    READING.with(|r| {
        if let Some(outer) = r.borrow_mut().as_mut() {
            for (path, hash) in &read {
                outer.entry(path.clone()).or_insert_with(|| hash.clone());
            }
        }
    });
    (value, Inputs(read))
}

/// `std::fs::read_to_string` for a file a project is read from, noted by `recorded`.
pub fn read_input(path: impl AsRef<Path>) -> std::io::Result<String> {
    let path = path.as_ref();
    match std::fs::read(path) {
        Ok(bytes) => {
            Inputs::note(path, Some(&bytes));
            String::from_utf8(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }
        Err(e) => {
            Inputs::note(path, None);
            Err(e)
        }
    }
}

/// Whether a file a project may be read from is there, noted as looked for when it isn't.
pub fn input_exists(path: &Path) -> bool {
    let there = path.is_file();
    if !there {
        Inputs::note(path, None);
    }
    there
}

/// File names Compose looks for, in order.
pub const FILE_NAMES: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"];

pub const LABEL_PROJECT: &str = "com.docker.compose.project";
pub const LABEL_SERVICE: &str = "com.docker.compose.service";
pub const LABEL_WORKING_DIR: &str = "com.docker.compose.project.working_dir";
pub const LABEL_CONFIG_FILES: &str = "com.docker.compose.project.config_files";
pub const LABEL_CONFIG_HASH: &str = "com.docker.compose.config-hash";
pub const LABEL_NUMBER: &str = "com.docker.compose.container-number";
pub const LABEL_ONEOFF: &str = "com.docker.compose.oneoff";
pub const LABEL_NETWORK: &str = "com.docker.compose.network";
pub const LABEL_VOLUME: &str = "com.docker.compose.volume";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub name: String,
    pub dir: String,
    pub file: String,
    pub services: Vec<Service>,
    pub networks: Vec<NetworkDef>,
    pub volumes: Vec<VolumeDef>,
    /// Keys defined under the top-level `secrets:` and `configs:`.
    pub secrets: Vec<String>,
    pub configs: Vec<String>,
    /// Services left out because they belong to a profile.
    pub skipped: Vec<String>,
    /// Every profile a service names, and the ones turned on (`COMPOSE_PROFILES` or the app's choice).
    pub profiles: Vec<String>,
    pub active_profiles: Vec<String>,
    /// The compose file, then the override and `COMPOSE_FILE` files merged onto it, in order.
    pub files: Vec<String>,
    pub warnings: Vec<String>,
    /// The top-level `models:`, in file order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelDef>,
    /// The file as written, for showing it.
    pub source: String,
    /// Set when the file is in a linked git worktree and runs as a stack of its own (`crate::stacks`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<crate::stacks::Stack>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub image: Option<String>,
    pub build: Option<BuildDef>,
    pub command: Option<Vec<String>>,
    pub entrypoint: Option<Vec<String>>,
    pub environment: Vec<(String, String)>,
    pub ports: Vec<Port>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<ServiceNetwork>,
    pub depends_on: Vec<Dependency>,
    pub restart: Option<String>,
    pub container_name: Option<String>,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub labels: Vec<(String, String)>,
    pub healthcheck: Option<Healthcheck>,
    pub cpus: Option<String>,
    pub memory: Option<String>,
    #[serde(flatten)]
    pub extras: ServiceExtras,
    #[serde(flatten)]
    pub options: ServiceOptions,
}

/// The rest of what a service can set. Each field joins the config hash only when it's set, so
/// containers created before Quayside applied it aren't recreated.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceOptions {
    /// `extra_hosts`, `host-gateway` included.
    pub extra_hosts: Vec<(String, String)>,
    pub dns: Vec<String>,
    pub dns_search: Vec<String>,
    pub dns_opt: Vec<String>,
    pub cap_add: Vec<String>,
    pub cap_drop: Vec<String>,
    pub init: bool,
    pub privileged: bool,
    pub read_only: bool,
    pub security_opt: Vec<String>,
    pub sysctls: Vec<(String, String)>,
    pub devices: Vec<String>,
    /// `(name, soft, hard)`.
    pub ulimits: Vec<(String, i64, i64)>,
    pub stop_signal: Option<String>,
    /// Seconds, from `stop_grace_period`.
    pub stop_timeout: Option<u64>,
    pub shm_size: Option<String>,
    pub domainname: Option<String>,
    /// `gpus:`, or a GPU device reservation under `deploy`: every GPU, a count, or device IDs.
    pub gpus: super::gpus::Gpus,
    /// `driver: cdi` names CDI devices; anything else is NVIDIA's (Compose's default).
    pub gpu_driver: Option<super::gpus::GpuDriver>,
    /// `isolation`, for Windows containers: process or Hyper-V; unset or `default` is the engine's.
    pub isolation: Option<super::Isolation>,
    /// Mounted read-only at `/run/secrets/<name>` (or their target).
    pub secrets: Vec<FileMount>,
    /// Mounted read-only at `/<name>` (or their target).
    pub configs: Vec<FileMount>,
    // Not part of the container: never hashed.
    /// `always`, `never`, `missing`, `build` or `daily`/`weekly`.
    pub pull_policy: Option<String>,
    /// `deploy.replicas` or `scale`.
    pub replicas: Option<u32>,
    pub post_start: Vec<Hook>,
    pub pre_stop: Vec<Hook>,
    /// Dependencies with `required: false`: a missing one isn't an error.
    pub optional_deps: Vec<String>,
    /// Dependencies with `restart: true`: recreating them recreates this service.
    pub restart_with: Vec<String>,
}

impl Hash for ServiceOptions {
    fn hash<H: Hasher>(&self, state: &mut H) {
        fn some<T: Hash, H: Hasher>(state: &mut H, name: &str, value: &T, set: bool) {
            if set {
                name.hash(state);
                value.hash(state);
            }
        }
        let o = self;
        some(state, "extra_hosts", &o.extra_hosts, !o.extra_hosts.is_empty());
        some(state, "dns", &o.dns, !o.dns.is_empty());
        some(state, "dns_search", &o.dns_search, !o.dns_search.is_empty());
        some(state, "dns_opt", &o.dns_opt, !o.dns_opt.is_empty());
        some(state, "cap_add", &o.cap_add, !o.cap_add.is_empty());
        some(state, "cap_drop", &o.cap_drop, !o.cap_drop.is_empty());
        some(state, "init", &o.init, o.init);
        some(state, "privileged", &o.privileged, o.privileged);
        some(state, "read_only", &o.read_only, o.read_only);
        some(state, "security_opt", &o.security_opt, !o.security_opt.is_empty());
        some(state, "sysctls", &o.sysctls, !o.sysctls.is_empty());
        some(state, "devices", &o.devices, !o.devices.is_empty());
        some(state, "ulimits", &o.ulimits, !o.ulimits.is_empty());
        some(state, "stop_signal", &o.stop_signal, o.stop_signal.is_some());
        some(state, "stop_timeout", &o.stop_timeout, o.stop_timeout.is_some());
        some(state, "shm_size", &o.shm_size, o.shm_size.is_some());
        some(state, "domainname", &o.domainname, o.domainname.is_some());
        // `gpus: all` hashed as `true` before counts and device IDs were read; it still does, so
        // those containers aren't recreated.
        match &o.gpus {
            super::gpus::Gpus::None => {}
            super::gpus::Gpus::All if o.gpu_driver.is_none() => some(state, "gpus", &true, true),
            gpus => some(state, "gpus", &(gpus, o.gpu_driver), true),
        }
        some(state, "secrets", &o.secrets, !o.secrets.is_empty());
        some(state, "configs", &o.configs, !o.configs.is_empty());
        some(state, "isolation", &o.isolation, o.isolation.is_some());
    }
}

/// A secret or config, as a file mounted into the container.
#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct FileMount {
    pub name: String,
    /// A file on this PC (`file:`).
    pub file: Option<String>,
    /// The text itself (`environment:` or, for configs, `content:`); Quayside writes it to a file.
    #[serde(skip)]
    pub content: Option<String>,
    pub target: String,
}

/// A `post_start` or `pre_stop` command, run in the container with `exec`.
#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Hook {
    pub command: Vec<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub privileged: bool,
    pub environment: Vec<(String, String)>,
}

/// Settings read for roles and preflight. Only `network_mode` shapes the container, and it joins
/// the config hash only when set, so containers created before Quayside read these aren't recreated.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceExtras {
    /// `service:<name>`, `container:<name>`, `host`, `none` or `bridge`.
    pub network_mode: Option<String>,
    /// `platform:` as written, like `linux/arm64`, passed to the engine when it runs the service.
    pub platform: Option<String>,
    /// Names under the service's `secrets:` and `configs:` (the files are in `ServiceOptions`).
    pub secrets: Vec<String>,
    pub configs: Vec<String>,
    /// `env_file:` entries, resolved against the project folder.
    pub env_files: Vec<EnvFileRef>,
    /// `develop.watch` rules, in file order. Rules Quayside can't follow are left out and explained
    /// in `watch_issues` (and the project's warnings).
    pub watch: Vec<WatchRule>,
    pub watch_issues: Vec<String>,
    /// `expose:` ports, `(port, protocol)`: reachable from other containers, not published.
    pub expose: Vec<(u16, String)>,
    /// `build.secrets` by name, and `build.platforms`, read for the portability checks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub build_secrets: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub build_platforms: Vec<String>,
    /// `models:`: the top-level models the service uses, and the variables it reads them from. The
    /// variables Quayside sets for them join the config hash through `environment`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelBinding>,
}

/// A model a service uses (Compose's service-level `models:`), in short syntax (`- llm`) or long
/// syntax with the variables' names.
#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct ModelBinding {
    /// The model's key under the top-level `models:`.
    pub key: String,
    /// The variable that gets the model's address: `<KEY>_URL` unless set.
    pub endpoint_var: Option<String>,
    /// The variable that gets the model's name: `<KEY>_MODEL` unless set.
    pub model_var: Option<String>,
}

impl ModelBinding {
    /// The variables Compose sets: `LLM_URL` and `LLM_MODEL` for `llm`, `EMBEDDING_MODEL_URL` for
    /// `embedding-model`, or the ones the long syntax names.
    pub fn variables(&self) -> (String, String) {
        let prefix = self.key.to_ascii_uppercase().replace('-', "_");
        (self.endpoint_var.clone().unwrap_or_else(|| format!("{prefix}_URL")), self.model_var.clone().unwrap_or_else(|| format!("{prefix}_MODEL")))
    }
}

/// A model the app needs (Compose's top-level `models:`), which the platform provides: Docker
/// Model Runner pulls and serves it, or Quayside runs it in Ollama (`crate::models::compose`).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelDef {
    pub key: String,
    /// The OCI artifact to pull: `ai/smollm2`, `hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF`.
    pub model: String,
    pub context_size: Option<u64>,
    /// Flags for Model Runner's inference engine.
    pub runtime_flags: Vec<String>,
    /// `x-ollama-model`: the name Ollama's library gives it, when Quayside serves it with Ollama
    /// and can't tell from `model`.
    pub ollama: Option<String>,
}

/// What a `develop.watch` rule does when a file under its path changes.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WatchAction {
    /// Copy the change into the running container.
    #[serde(rename = "sync")]
    Sync,
    /// Rebuild the service's image and recreate its container.
    #[serde(rename = "rebuild")]
    Rebuild,
    /// Restart the container, copying nothing.
    #[serde(rename = "restart")]
    Restart,
    #[serde(rename = "sync+restart")]
    SyncRestart,
    /// Copy, then run a command in the container.
    #[serde(rename = "sync+exec")]
    SyncExec,
}

impl WatchAction {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "sync" => Self::Sync,
            "rebuild" => Self::Rebuild,
            "restart" => Self::Restart,
            "sync+restart" => Self::SyncRestart,
            "sync+exec" => Self::SyncExec,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Rebuild => "rebuild",
            Self::Restart => "restart",
            Self::SyncRestart => "sync+restart",
            Self::SyncExec => "sync+exec",
        }
    }

    /// Whether the rule copies files into the container, and so needs a `target`.
    pub fn syncs(self) -> bool {
        matches!(self, Self::Sync | Self::SyncRestart | Self::SyncExec)
    }
}

/// One `develop.watch` entry, with its path resolved on this PC.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchRule {
    pub action: WatchAction,
    /// An absolute folder or file on this PC.
    pub path: String,
    /// Where `path` lands in the container (an absolute path); set for the sync actions.
    pub target: Option<String>,
    /// `.dockerignore`-style patterns, relative to `path`.
    pub ignore: Vec<String>,
    /// When set, only matching files count; relative to `path` too.
    pub include: Vec<String>,
    /// Copy everything under `path` when watching starts, not just what changes after.
    pub initial_sync: bool,
    pub exec: Option<WatchExec>,
}

/// The command a `sync+exec` rule runs after copying.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchExec {
    pub command: Vec<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub environment: Vec<(String, String)>,
}

impl Hash for ServiceExtras {
    fn hash<H: Hasher>(&self, state: &mut H) {
        if let Some(mode) = &self.network_mode {
            mode.hash(state);
        }
        if let Some(platform) = &self.platform {
            ("platform", platform).hash(state);
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvFileRef {
    pub path: String,
    pub required: bool,
}

/// Something `parse` refuses, or that Compose fills with an empty string. A lenient parse collects
/// these instead of stopping, so preflight can explain each one.
#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    /// `${NAME:?message}` or `${NAME?message}` with no value.
    RequiredVariable { name: String, message: String, service: Option<String> },
    /// `${NAME}` or `$NAME` with no value and no default: Compose uses an empty string.
    UnsetVariable { name: String, service: Option<String> },
    MissingEnvFile { service: String, path: String },
    UndefinedNetwork { service: String, key: String },
    UndefinedVolume { service: String, key: String },
    UnknownDependency { service: String, dependency: String },
    /// A service's secret or config (`kind`) that isn't defined at the top level.
    UndefinedReference { service: String, kind: &'static str, name: String },
    /// Anything else that stops the app from starting, said plainly, with what to change.
    Invalid { service: Option<String>, message: String, fix: String },
}

impl Issue {
    /// What strict parsing reports for this issue; `None` when it isn't an error there.
    fn strict_error(&self) -> Option<EngineError> {
        Some(invalid(match self {
            Issue::RequiredVariable { name, message, .. } => {
                if message.is_empty() {
                    format!("{name} must be set to start this app.")
                } else {
                    format!("{name}: {message}")
                }
            }
            Issue::UnsetVariable { .. } => return None,
            Issue::MissingEnvFile { service, path } => format!("The {service} service's env_file {path} doesn't exist."),
            Issue::UndefinedNetwork { service, key } => format!("The {service} service uses the {key} network, which isn't defined under networks:."),
            Issue::UndefinedVolume { service, key } => format!("The {service} service mounts the {key} volume, which isn't defined under volumes:."),
            Issue::UnknownDependency { service, dependency } => format!("{service} depends on {dependency}, which isn't a service in this file."),
            Issue::UndefinedReference { service, kind, name } => format!("{service} uses the {kind} {name}, which isn't defined under {kind}s:."),
            Issue::Invalid { message, fix, .. } => format!("{message} {fix}"),
        }))
    }
}

/// Collects issues, or turns the first error into a failure when parsing strictly.
struct Issues {
    lenient: bool,
    list: Vec<Issue>,
}

impl Issues {
    fn push(&mut self, issue: Issue) -> EngineResult<()> {
        if !self.lenient && let Some(e) = issue.strict_error() {
            return Err(e);
        }
        if !self.list.contains(&issue) {
            self.list.push(issue);
        }
        Ok(())
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct BuildDef {
    pub context: String,
    pub dockerfile: Option<String>,
    pub args: Vec<(String, String)>,
    pub target: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    pub host_ip: Option<String>,
    pub host: Option<u16>,
    pub container: u16,
    pub protocol: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum MountKind {
    Bind,
    Volume,
    Tmpfs,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Mount {
    pub kind: MountKind,
    /// A host path for binds, a project volume key for volumes, none for anonymous volumes.
    pub source: Option<String>,
    pub target: String,
    pub read_only: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct ServiceNetwork {
    pub key: String,
    pub aliases: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub service: String,
    /// `service_started`, `service_healthy` or `service_completed_successfully`.
    pub condition: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Healthcheck {
    pub disable: bool,
    /// The shell command to run (CMD forms are joined).
    pub test: Option<String>,
    pub interval: Option<String>,
    pub timeout: Option<String>,
    pub retries: Option<u32>,
    pub start_period: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDef {
    pub key: String,
    pub name: String,
    pub external: bool,
    pub internal: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeDef {
    pub key: String,
    pub name: String,
    pub external: bool,
    /// `driver:` and the keys under `driver_opts:`. Quayside creates every volume as a plain one,
    /// so these only feed the portability checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub driver_opts: Vec<String>,
}

/// Service keys Quayside applies. Others are reported.
const SUPPORTED: &[&str] = &[
    "image",
    "build",
    "command",
    "entrypoint",
    "environment",
    "env_file",
    "ports",
    "volumes",
    "networks",
    "depends_on",
    "restart",
    "container_name",
    "hostname",
    "user",
    "working_dir",
    "labels",
    "healthcheck",
    "profiles",
    "deploy",
    "expose",
    "stdin_open",
    "tty",
    "network_mode",
    "develop",
    "extends",
    "secrets",
    "configs",
    "extra_hosts",
    "dns",
    "dns_search",
    "dns_opt",
    "cap_add",
    "cap_drop",
    "init",
    "privileged",
    "read_only",
    "security_opt",
    "sysctls",
    "devices",
    "ulimits",
    "stop_signal",
    "stop_grace_period",
    "shm_size",
    "domainname",
    "gpus",
    "pull_policy",
    "platform",
    "post_start",
    "pre_stop",
    "scale",
    "mem_limit",
    "cpus",
    "tmpfs",
    "models",
    "isolation",
];

/// Profiles chosen for each app (by compose file) in Quayside, on top of `COMPOSE_PROFILES`, and the
/// file they're saved in.
type ProfileChoices = Option<(PathBuf, BTreeMap<String, Vec<String>>)>;
static PROFILES: std::sync::Mutex<ProfileChoices> = std::sync::Mutex::new(None);

fn profiles_lock() -> std::sync::MutexGuard<'static, ProfileChoices> {
    PROFILES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Loads the profiles chosen in earlier sessions from `compose-profiles.json` in `config_dir`.
pub fn init_profiles(config_dir: &Path) {
    let path = config_dir.join("compose-profiles.json");
    let saved = crate::persist::load_json::<BTreeMap<String, Vec<String>>>(&path).unwrap_or_default();
    *profiles_lock() = Some((path, saved));
}

/// The profiles chosen in Quayside for this compose file.
pub fn chosen_profiles(file: &Path) -> Vec<String> {
    profiles_lock().as_ref().and_then(|(_, map)| map.get(&file.to_string_lossy().to_string()).cloned()).unwrap_or_default()
}

/// Chooses the profiles to turn on for this compose file, and saves the choice.
pub fn choose_profiles(file: &Path, profiles: Vec<String>) -> std::io::Result<()> {
    let mut guard = profiles_lock();
    let Some((path, map)) = guard.as_mut() else { return Ok(()) };
    let key = file.to_string_lossy().to_string();
    if profiles.is_empty() {
        map.remove(&key);
    } else {
        map.insert(key, profiles);
    }
    crate::persist::write_json(path, map)
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// The compose file for a path: the file itself, or the first standard name in a folder.
pub fn find_file(path: &Path) -> EngineResult<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if path.is_dir() {
        return FILE_NAMES
            .iter()
            .map(|n| path.join(n))
            .find(|p| p.is_file())
            .ok_or_else(|| invalid(format!("There's no compose.yaml in {}. Choose the compose file itself, or a folder that has one.", path.display())));
    }
    Err(invalid(format!("{} doesn't exist anymore.", path.display())))
}

/// Compose project names are lowercase letters, digits, dashes and underscores.
pub fn project_name(raw: &str) -> String {
    let name: String = raw.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let name = name.trim_start_matches(['-', '_']).to_string();
    if name.is_empty() { "app".into() } else { name }
}

/// Reads `KEY=value` lines, as in `.env` and `env_file`.
pub fn parse_env_file(text: &str) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let value = if value.len() >= 2 && ((value.starts_with('"') && value.ends_with('"')) || (value.starts_with('\'') && value.ends_with('\''))) {
            value[1..value.len() - 1].to_string()
        } else {
            value.split(" #").next().unwrap_or(value).trim().to_string()
        };
        vars.push((key.trim().to_string(), value));
    }
    vars
}

/// `${VAR}`, `${VAR:-default}`, `${VAR-default}`, `${VAR:?message}`, `$VAR` and `$$`.
pub fn interpolate(input: &str, vars: &HashMap<String, String>) -> EngineResult<String> {
    let mut issues = Issues { lenient: false, list: Vec::new() };
    interpolate_with(input, &mut Interp { vars, service: None, issues: &mut issues })
}

/// Interpolation state: which service is being read, and where unset variables are reported.
struct Interp<'a> {
    vars: &'a HashMap<String, String>,
    service: Option<String>,
    issues: &'a mut Issues,
}

fn interpolate_with(input: &str, ctx: &mut Interp) -> EngineResult<String> {
    let vars = ctx.vars;
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            Some('$') => {
                out.push('$');
                i += 2;
            }
            Some('{') => {
                let end = chars[i + 2..].iter().position(|c| *c == '}').map(|p| p + i + 2).ok_or_else(|| invalid(format!("“{input}” has an unclosed ${{.")))?;
                let body: String = chars[i + 2..end].iter().collect();
                out.push_str(&expand(&body, ctx)?);
                i = end + 1;
            }
            Some(c) if c.is_ascii_alphabetic() || *c == '_' => {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let name: String = chars[start..end].iter().collect();
                match vars.get(&name) {
                    Some(v) => out.push_str(v),
                    None => ctx.issues.push(Issue::UnsetVariable { name, service: ctx.service.clone() })?,
                }
                i = end;
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    Ok(out)
}

fn expand(body: &str, ctx: &mut Interp) -> EngineResult<String> {
    let split = body.find([':', '-', '?', '+']);
    let (name, op) = match split {
        Some(at) => body.split_at(at),
        None => (body, ""),
    };
    let value = ctx.vars.get(name);
    let set = value.is_some();
    let non_empty = value.is_some_and(|v| !v.is_empty());
    let current = value.cloned().unwrap_or_default();
    Ok(if let Some(default) = op.strip_prefix(":-") {
        if non_empty { current } else { default.to_string() }
    } else if let Some(default) = op.strip_prefix('-') {
        if set { current } else { default.to_string() }
    } else if let Some(message) = op.strip_prefix(":?").or_else(|| op.strip_prefix('?')) {
        if non_empty || (set && !op.starts_with(':')) {
            current
        } else {
            ctx.issues.push(Issue::RequiredVariable { name: name.to_string(), message: message.to_string(), service: ctx.service.clone() })?;
            String::new()
        }
    } else if let Some(alt) = op.strip_prefix(":+") {
        if non_empty { alt.to_string() } else { String::new() }
    } else if let Some(alt) = op.strip_prefix('+') {
        if set { alt.to_string() } else { String::new() }
    } else {
        if !set {
            ctx.issues.push(Issue::UnsetVariable { name: name.to_string(), service: ctx.service.clone() })?;
        }
        current
    })
}

fn interpolate_tree(value: &mut Yaml, ctx: &mut Interp) -> EngineResult<()> {
    match value {
        Yaml::String(s) => *s = interpolate_with(s, ctx)?,
        Yaml::Sequence(items) => {
            for item in items {
                interpolate_tree(item, ctx)?;
            }
        }
        Yaml::Mapping(map) => {
            for (_, v) in map.iter_mut() {
                interpolate_tree(v, ctx)?;
            }
        }
        Yaml::Tagged(tagged) => interpolate_tree(&mut tagged.value, ctx)?,
        _ => {}
    }
    Ok(())
}

/// Interpolates the whole file, noting which service each unset variable belongs to.
fn interpolate_root(root: &mut Yaml, ctx: &mut Interp) -> EngineResult<()> {
    let Yaml::Mapping(map) = root else { return interpolate_tree(root, ctx) };
    for (key, value) in map.iter_mut() {
        match (key.as_str(), value) {
            (Some("services"), Yaml::Mapping(services)) => {
                for (name, service) in services.iter_mut() {
                    ctx.service = scalar(name);
                    interpolate_tree(service, ctx)?;
                }
                ctx.service = None;
            }
            (_, other) => interpolate_tree(other, ctx)?,
        }
    }
    Ok(())
}

/// A scalar as text: numbers and booleans included, so `PORT: 80` works.
fn scalar(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn get<'a>(map: &'a Mapping, key: &str) -> Option<&'a Yaml> {
    map.get(&Yaml::String(key.into())).filter(|v| !v.is_null())
}

fn text(map: &Mapping, key: &str) -> Option<String> {
    get(map, key).and_then(scalar).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn strings(v: &Yaml) -> Vec<String> {
    match v {
        Yaml::Sequence(items) => items.iter().filter_map(scalar).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// `command:` as a list, or a string split like a shell would.
fn command(v: Option<&Yaml>) -> EngineResult<Option<Vec<String>>> {
    Ok(match v {
        None => None,
        Some(seq @ Yaml::Sequence(_)) => Some(strings(seq)),
        Some(other) => scalar(other).map(|s| split_command(&s)).transpose()?,
    })
}

/// `environment:` and `labels:` accept a list of `KEY=value` or a map.
fn pairs(v: Option<&Yaml>, from_shell: &HashMap<String, String>) -> Vec<(String, String)> {
    match v {
        Some(Yaml::Sequence(items)) => items
            .iter()
            .filter_map(scalar)
            .filter_map(|item| match item.split_once('=') {
                Some((k, v)) => Some((k.trim().to_string(), v.to_string())),
                // `- KEY` takes the value from the shell, and is dropped when it isn't set.
                None => from_shell.get(item.trim()).map(|v| (item.trim().to_string(), v.clone())),
            })
            .collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let k = scalar(k)?;
                match scalar(v) {
                    Some(v) => Some((k, v)),
                    None if v.is_null() => from_shell.get(&k).map(|v| (k.clone(), v.clone())),
                    None => None,
                }
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A path from a compose file, absolute against `dir`.
pub(crate) fn resolve(dir: &Path, raw: &str) -> PathBuf {
    PathBuf::from(resolve_path(dir, raw))
}

fn resolve_path(dir: &Path, raw: &str) -> String {
    // `/var/run/docker.sock` names a path on the engine's Linux host; on Windows, cleaning it
    // would turn it into `\var\run\docker.sock`, which the engine rejects.
    if raw.starts_with('/') {
        return clean_posix(raw);
    }
    let path = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        std::env::home_dir().map(|h| h.join(rest)).unwrap_or_else(|| PathBuf::from(raw))
    } else {
        let p = PathBuf::from(raw);
        if p.is_absolute() { p } else { dir.join(p) }
    };
    clean(&path)
}

/// `clean` for an absolute Linux path, keeping its forward slashes on every OS.
fn clean_posix(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Folds `.` and `..` without touching the disk, so missing folders still read well.
fn clean(path: &Path) -> String {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// `"8080:80"`, `"127.0.0.1:8080:80/udp"`, `"80"`, or the long form.
fn ports(v: Option<&Yaml>, service: &str, warnings: &mut Vec<String>) -> Vec<Port> {
    let mut out = Vec::new();
    let Some(Yaml::Sequence(items)) = v else { return out };
    for item in items {
        if let Yaml::Mapping(m) = item {
            let container = text(m, "target").and_then(|t| t.parse().ok());
            let host = text(m, "published").and_then(|p| p.parse().ok());
            match container {
                Some(container) => out.push(Port {
                    host_ip: text(m, "host_ip"),
                    host,
                    container,
                    protocol: text(m, "protocol").unwrap_or_else(|| "tcp".into()),
                }),
                None => warnings.push(format!("{service}: a port entry has no target, so it was skipped.")),
            }
            continue;
        }
        let Some(raw) = scalar(item) else { continue };
        let (spec, protocol) = raw.split_once('/').map(|(s, p)| (s.to_string(), p.to_string())).unwrap_or((raw.clone(), "tcp".into()));
        let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
        let parsed = match parts.as_slice() {
            [c] => c.parse().ok().map(|c| Port { host_ip: None, host: None, container: c, protocol: protocol.clone() }),
            [c, h] => c.parse().ok().map(|c| Port { host_ip: None, host: h.parse().ok(), container: c, protocol: protocol.clone() }),
            [c, h, ip] => c.parse().ok().map(|c| Port { host_ip: Some(ip.trim_matches(['[', ']']).to_string()), host: h.parse().ok(), container: c, protocol: protocol.clone() }),
            _ => None,
        };
        match parsed {
            Some(p) => out.push(p),
            None => warnings.push(format!("{service}: Quayside can't publish “{raw}” (port ranges aren't supported yet).")),
        }
    }
    out
}

/// `"./data:/data:ro"`, `"db-data:/var/lib/db"`, `"/cache"`, or the long form.
fn mounts(v: Option<&Yaml>, dir: &Path, service: &str, warnings: &mut Vec<String>) -> Vec<Mount> {
    let mut out = Vec::new();
    let Some(Yaml::Sequence(items)) = v else { return out };
    let is_path = |s: &str| s.starts_with('.') || s.starts_with('/') || s.starts_with('~') || s.contains('\\') || s.as_bytes().get(1) == Some(&b':');
    for item in items {
        if let Yaml::Mapping(m) = item {
            let kind = match text(m, "type").as_deref() {
                Some("bind") => MountKind::Bind,
                Some("tmpfs") => MountKind::Tmpfs,
                Some("volume") | None => MountKind::Volume,
                Some(other) => {
                    warnings.push(format!("{service}: {other} mounts aren't supported, so one was skipped."));
                    continue;
                }
            };
            let Some(target) = text(m, "target") else { continue };
            let source = text(m, "source").map(|s| if kind == MountKind::Bind { resolve_path(dir, &s) } else { s });
            let read_only = get(m, "read_only").and_then(Yaml::as_bool).unwrap_or(false);
            out.push(Mount { kind, source, target, read_only });
            continue;
        }
        let Some(raw) = scalar(item) else { continue };
        // A Windows drive letter's colon isn't a separator: C:\data:/data.
        let (source, rest) = match raw.as_bytes() {
            [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => match raw[2..].split_once(':') {
                Some((s, r)) => (Some(format!("{}{}", &raw[..2], s)), r.to_string()),
                None => (None, raw.clone()),
            },
            _ => match raw.split_once(':') {
                Some((s, r)) => (Some(s.to_string()), r.to_string()),
                None => (None, raw.clone()),
            },
        };
        let (target, mode) = rest.split_once(':').map(|(t, m)| (t.to_string(), m.to_string())).unwrap_or((rest, String::new()));
        let read_only = mode.split(',').any(|m| m == "ro");
        out.push(match source {
            Some(s) if is_path(&s) => Mount { kind: MountKind::Bind, source: Some(resolve_path(dir, &s)), target, read_only },
            Some(s) => Mount { kind: MountKind::Volume, source: Some(s), target, read_only },
            None => Mount { kind: MountKind::Volume, source: None, target, read_only },
        });
    }
    out
}

fn service_networks(v: Option<&Yaml>) -> Vec<ServiceNetwork> {
    match v {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).map(|key| ServiceNetwork { key, aliases: Vec::new() }).collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let key = scalar(k)?;
                let aliases = match v {
                    Yaml::Mapping(m) => get(m, "aliases").map(strings).unwrap_or_default(),
                    _ => Vec::new(),
                };
                Some(ServiceNetwork { key, aliases })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn depends_on(v: Option<&Yaml>) -> Vec<Dependency> {
    match v {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).map(|service| Dependency { service, condition: "service_started".into() }).collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let service = scalar(k)?;
                let condition = match v {
                    Yaml::Mapping(m) => text(m, "condition"),
                    _ => None,
                }
                .unwrap_or_else(|| "service_started".into());
                Some(Dependency { service, condition })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn healthcheck(v: Option<&Yaml>) -> Option<Healthcheck> {
    let Some(Yaml::Mapping(m)) = v else { return None };
    let disable = get(m, "disable").and_then(Yaml::as_bool).unwrap_or(false);
    let test = match get(m, "test") {
        Some(Yaml::Sequence(items)) => {
            let parts: Vec<String> = items.iter().filter_map(scalar).collect();
            match parts.split_first() {
                Some((first, _)) if first == "NONE" => {
                    return Some(Healthcheck { disable: true, test: None, interval: None, timeout: None, retries: None, start_period: None });
                }
                Some((first, rest)) if first == "CMD-SHELL" => Some(rest.join(" ")),
                Some((first, rest)) if first == "CMD" => Some(rest.iter().map(|a| if a.contains(char::is_whitespace) { format!("'{a}'") } else { a.clone() }).collect::<Vec<_>>().join(" ")),
                Some(_) => Some(parts.join(" ")),
                None => None,
            }
        }
        Some(other) => scalar(other),
        None => None,
    };
    Some(Healthcheck {
        disable,
        test,
        interval: text(m, "interval"),
        timeout: text(m, "timeout"),
        retries: text(m, "retries").and_then(|r| r.parse().ok()),
        start_period: text(m, "start_period"),
    })
}

/// `develop.watch`: which files to follow while developing, and what to do when they change. A rule
/// Quayside can't follow is left out, with one plain sentence saying why.
fn develop_watch(v: Option<&Yaml>, dir: &Path, service: &str, has_build: bool) -> (Vec<WatchRule>, Vec<String>) {
    let (mut rules, mut problems) = (Vec::new(), Vec::new());
    let Some(Yaml::Mapping(develop)) = v else { return (rules, problems) };
    let items = match get(develop, "watch") {
        Some(Yaml::Sequence(items)) => items,
        Some(_) => {
            problems.push(format!("{service}: develop.watch should be a list of rules, so it's ignored."));
            return (rules, problems);
        }
        None => return (rules, problems),
    };
    for (i, item) in items.iter().enumerate() {
        let n = i + 1;
        let Yaml::Mapping(m) = item else {
            problems.push(format!("{service}: watch rule {n} isn't a mapping, so it's skipped."));
            continue;
        };
        let Some(path) = text(m, "path") else {
            problems.push(format!("{service}: watch rule {n} has no path, so it's skipped."));
            continue;
        };
        let action = match text(m, "action") {
            Some(raw) => match WatchAction::parse(&raw) {
                Some(a) => a,
                None => {
                    problems.push(format!("{service}: watch rule {n} has the action “{raw}”, which isn't sync, rebuild, restart, sync+restart or sync+exec, so it's skipped."));
                    continue;
                }
            },
            None => {
                problems.push(format!("{service}: watch rule {n} ({path}) has no action, so it's skipped."));
                continue;
            }
        };
        let target = text(m, "target");
        if action.syncs() {
            match target.as_deref() {
                None => {
                    problems.push(format!("{service}: watch rule {n} ({path}) needs a target to {} into, so it's skipped.", action.as_str()));
                    continue;
                }
                Some(t) if !t.starts_with('/') => {
                    problems.push(format!("{service}: watch rule {n}'s target “{t}” isn't an absolute path in the container (like /app/src), so it's skipped."));
                    continue;
                }
                _ => {}
            }
        }
        if action == WatchAction::Rebuild && !has_build {
            problems.push(format!("{service}: watch rule {n} ({path}) rebuilds, but the service has no build section, so it's skipped."));
            continue;
        }
        let exec = match get(m, "exec") {
            Some(Yaml::Mapping(e)) => command(get(e, "command")).ok().flatten().filter(|c| !c.is_empty()).map(|command| WatchExec {
                command,
                user: text(e, "user"),
                working_dir: text(e, "working_dir"),
                environment: pairs(get(e, "environment"), &HashMap::new()),
            }),
            _ => None,
        };
        if action == WatchAction::SyncExec && exec.is_none() {
            problems.push(format!("{service}: watch rule {n} ({path}) is sync+exec but has no exec.command, so it's skipped."));
            continue;
        }
        rules.push(WatchRule {
            action,
            path: resolve_path(dir, &path),
            target: target.filter(|_| action.syncs()).map(|t| files::container_path(&t).unwrap_or(t)),
            ignore: get(m, "ignore").map(strings).unwrap_or_default(),
            include: get(m, "include").map(strings).unwrap_or_default(),
            initial_sync: get(m, "initial_sync").and_then(Yaml::as_bool).unwrap_or(false),
            exec: exec.filter(|_| action == WatchAction::SyncExec),
        });
    }
    (rules, problems)
}

/// Where a top-level secret or config comes from.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    File(String),
    Text(String),
    External,
    /// `environment:` names a variable that isn't set.
    Unset(String),
}

/// Top-level `secrets:` and `configs:`.
#[derive(Default)]
struct Sources {
    secrets: BTreeMap<String, Source>,
    configs: BTreeMap<String, Source>,
}

fn sources(v: Option<&Yaml>, dir: &Path, vars: &HashMap<String, String>, configs: bool) -> BTreeMap<String, Source> {
    let mut out = BTreeMap::new();
    let Some(Yaml::Mapping(map)) = v else { return out };
    for (k, def) in map {
        let Some(name) = scalar(k) else { continue };
        let source = match def {
            Yaml::Mapping(m) if get(m, "external").is_some_and(|e| e.as_bool().unwrap_or(true)) => Source::External,
            Yaml::Mapping(m) => match (text(m, "file"), text(m, "environment"), get(m, "content").and_then(scalar)) {
                (Some(file), _, _) => Source::File(resolve_path(dir, &file)),
                (None, Some(var), _) => vars.get(&var).map(|v| Source::Text(v.clone())).unwrap_or(Source::Unset(var)),
                (None, None, Some(content)) if configs => Source::Text(content),
                _ => Source::Unset(String::new()),
            },
            _ => Source::Unset(String::new()),
        };
        out.insert(name, source);
    }
    out
}

/// A service's `secrets:` or `configs:` as files to mount.
fn file_mounts(v: Option<&Yaml>, defs: &BTreeMap<String, Source>, secrets: bool, service: &str, issues: &mut Issues) -> EngineResult<Vec<FileMount>> {
    let kind = if secrets { "secret" } else { "config" };
    let section = if secrets { "secrets" } else { "configs" };
    let refs: Vec<(String, Option<String>)> = match v {
        Some(Yaml::Sequence(items)) => items
            .iter()
            .filter_map(|i| match i {
                Yaml::Mapping(m) => text(m, "source").map(|s| (s, text(m, "target"))),
                other => scalar(other).map(|s| (s, None)),
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for (name, target) in refs {
        let invalid = |message: String, fix: String| Issue::Invalid { service: Some(service.to_string()), message, fix };
        let (file, content) = match defs.get(&name) {
            Some(Source::File(f)) => (Some(f.clone()), None),
            Some(Source::Text(t)) => (None, Some(t.clone())),
            Some(Source::External) => {
                issues.push(invalid(format!("The {kind} {name} is external, which only Docker Swarm provides."), format!("Give it a file: under {section}:.")))?;
                continue;
            }
            Some(Source::Unset(var)) if !var.is_empty() => {
                issues.push(invalid(format!("The {kind} {name} reads the {var} variable, which isn't set."), format!("Set {var} in .env or your environment.")))?;
                continue;
            }
            Some(Source::Unset(_)) => {
                issues.push(invalid(format!("The {kind} {name} has no file:{}.", if secrets { " or environment:" } else { ", environment: or content:" }), "Say where its value comes from.".into()))?;
                continue;
            }
            None => {
                issues.push(Issue::UndefinedReference { service: service.to_string(), kind, name })?;
                continue;
            }
        };
        let target = match target {
            Some(t) if t.starts_with('/') => t,
            Some(t) if secrets => format!("/run/secrets/{t}"),
            Some(t) => format!("/{t}"),
            None if secrets => format!("/run/secrets/{name}"),
            None => format!("/{name}"),
        };
        out.push(FileMount { name, file, content, target });
    }
    Ok(out)
}

/// A Compose duration (`1m30s`, `10s`, `500ms`) in whole seconds, rounded up.
pub fn duration_secs(raw: &str) -> Option<u64> {
    let mut total_ms: u64 = 0;
    let mut number = String::new();
    let mut chars = raw.trim().chars().peekable();
    if raw.trim().chars().all(|c| c.is_ascii_digit()) {
        return raw.trim().parse().ok();
    }
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        let mut unit = c.to_string();
        while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            unit.push(chars.next()?);
        }
        let n: f64 = number.parse().ok()?;
        number.clear();
        let ms = match unit.as_str() {
            "h" => n * 3_600_000.0,
            "m" => n * 60_000.0,
            "s" => n * 1000.0,
            "ms" => n,
            "us" | "µs" => n / 1000.0,
            _ => return None,
        };
        total_ms += ms.ceil() as u64;
    }
    if !number.is_empty() {
        return None;
    }
    Some(total_ms.div_ceil(1000))
}

fn hooks(v: Option<&Yaml>) -> EngineResult<Vec<Hook>> {
    let Some(Yaml::Sequence(items)) = v else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for item in items {
        let Yaml::Mapping(m) = item else { continue };
        let Some(command) = command(get(m, "command"))?.filter(|c| !c.is_empty()) else { continue };
        out.push(Hook {
            command,
            user: text(m, "user"),
            working_dir: text(m, "working_dir"),
            privileged: get(m, "privileged").and_then(Yaml::as_bool).unwrap_or(false),
            environment: pairs(get(m, "environment"), &HashMap::new()),
        });
    }
    Ok(out)
}

/// One `gpus:` entry or `deploy` device reservation, when it asks for GPUs: every GPU (`count:
/// all`, or no count), a count, or `device_ids`. `gpus:` entries are GPUs whatever they name;
/// reservations need `capabilities: [gpu]`, or NVIDIA's or CDI's driver.
fn gpu_entry(m: &Mapping, listed_as_gpu: bool) -> Option<(super::gpus::Gpus, Option<super::gpus::GpuDriver>)> {
    use super::gpus::{GpuDriver, Gpus};
    let driver = text(m, "driver");
    let cdi = driver.as_deref() == Some("cdi");
    let gpu = listed_as_gpu || cdi || driver.as_deref() == Some("nvidia") || get(m, "capabilities").map(strings).unwrap_or_default().iter().any(|c| c == "gpu");
    if !gpu {
        return None;
    }
    let ids = get(m, "device_ids").map(strings).unwrap_or_default();
    let gpus = if !ids.is_empty() {
        Gpus::Devices(ids)
    } else {
        match text(m, "count").as_deref().map(str::trim) {
            None | Some("all") | Some("-1") => Gpus::All,
            Some(n) => n.parse::<u32>().ok().filter(|n| *n > 0).map_or(Gpus::All, Gpus::Count),
        }
    };
    Some((gpus, cdi.then_some(GpuDriver::Cdi)))
}

/// Everything in `ServiceOptions`, from a service's keys.
fn parse_options(name: &str, map: &Mapping, sources: &Sources, warnings: &mut Vec<String>, issues: &mut Issues) -> EngineResult<ServiceOptions> {
    let list = |key: &str| get(map, key).map(strings).unwrap_or_default();
    let flag = |key: &str| get(map, key).and_then(Yaml::as_bool).unwrap_or(false);
    let extra_hosts = match get(map, "extra_hosts") {
        Some(Yaml::Mapping(m)) => m.iter().filter_map(|(k, v)| Some((scalar(k)?, strings(v).into_iter().next()?))).collect(),
        Some(other) => strings(other)
            .into_iter()
            .filter_map(|e| e.split_once('=').or_else(|| e.split_once(':')).map(|(h, ip)| (h.trim().to_string(), ip.trim().trim_matches(['[', ']']).to_string())))
            .collect(),
        None => Vec::new(),
    };
    let ulimits = match get(map, "ulimits") {
        Some(Yaml::Mapping(m)) => m
            .iter()
            .filter_map(|(k, v)| {
                let name = scalar(k)?;
                match v {
                    Yaml::Mapping(l) => Some((name, text(l, "soft")?.parse().ok()?, text(l, "hard")?.parse().ok()?)),
                    other => {
                        let n: i64 = scalar(other)?.parse().ok()?;
                        Some((name, n, n))
                    }
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let stop_timeout = match text(map, "stop_grace_period") {
        Some(raw) => match duration_secs(&raw) {
            Some(secs) => Some(secs),
            None => {
                warnings.push(format!("{name}: stop_grace_period “{raw}” isn't a duration like 30s or 1m30s, so it's ignored."));
                None
            }
        },
        None => None,
    };
    let mut replicas = text(map, "scale").and_then(|s| s.parse().ok());
    let mut gpus = match get(map, "gpus") {
        Some(Yaml::Sequence(entries)) => entries.iter().find_map(|e| match e {
            Yaml::Mapping(m) => gpu_entry(m, true),
            _ => None,
        }),
        Some(other) => strings(other).iter().any(|g| g == "all").then_some((super::gpus::Gpus::All, None)),
        None => None,
    };
    if let Some(Yaml::Mapping(deploy)) = get(map, "deploy") {
        if let Some(n) = text(deploy, "replicas").and_then(|r| r.parse().ok()) {
            replicas = Some(n);
        }
        if let Some(Yaml::Mapping(resources)) = get(deploy, "resources")
            && let Some(Yaml::Mapping(reservations)) = get(resources, "reservations")
            && let Some(Yaml::Sequence(devices)) = get(reservations, "devices")
            && gpus.is_none()
        {
            gpus = devices.iter().find_map(|d| match d {
                Yaml::Mapping(m) => gpu_entry(m, false),
                _ => None,
            });
        }
    }
    let (gpus, gpu_driver) = gpus.unwrap_or_default();
    let pull_policy = text(map, "pull_policy");
    if let Some(p) = &pull_policy
        && !matches!(p.as_str(), "always" | "never" | "missing" | "if_not_present" | "build" | "daily" | "weekly")
        && !p.starts_with("every_")
    {
        warnings.push(format!("{name}: pull_policy “{p}” isn't one Compose knows, so missing images are pulled."));
    }
    let (mut optional_deps, mut restart_with) = (Vec::new(), Vec::new());
    if let Some(Yaml::Mapping(deps)) = get(map, "depends_on") {
        for (k, v) in deps {
            let (Some(dep), Yaml::Mapping(m)) = (scalar(k), v) else { continue };
            if get(m, "required").and_then(Yaml::as_bool) == Some(false) {
                optional_deps.push(dep.clone());
            }
            if get(m, "restart").and_then(Yaml::as_bool) == Some(true) {
                restart_with.push(dep);
            }
        }
    }
    let sysctls = pairs(get(map, "sysctls"), &HashMap::new());
    let isolation = match text(map, "isolation").as_deref().map(str::trim) {
        None | Some("" | "default") => None,
        Some("process") => Some(super::Isolation::Process),
        Some("hyperv") => Some(super::Isolation::Hyperv),
        Some(other) => {
            warnings.push(format!("{name}: isolation “{other}” isn't process, hyperv or default, so it's ignored."));
            None
        }
    };
    Ok(ServiceOptions {
        extra_hosts,
        dns: list("dns"),
        dns_search: list("dns_search"),
        dns_opt: list("dns_opt"),
        cap_add: list("cap_add"),
        cap_drop: list("cap_drop"),
        init: flag("init"),
        privileged: flag("privileged"),
        read_only: flag("read_only"),
        security_opt: list("security_opt"),
        sysctls,
        devices: match get(map, "devices") {
            Some(Yaml::Sequence(items)) => items
                .iter()
                .filter_map(|d| match d {
                    Yaml::Mapping(m) => text(m, "source").map(|s| match (text(m, "target"), text(m, "permissions")) {
                        (Some(t), Some(p)) => format!("{s}:{t}:{p}"),
                        (Some(t), None) => format!("{s}:{t}"),
                        _ => s,
                    }),
                    other => scalar(other),
                })
                .collect(),
            _ => Vec::new(),
        },
        ulimits,
        stop_signal: text(map, "stop_signal"),
        stop_timeout,
        shm_size: text(map, "shm_size"),
        domainname: text(map, "domainname"),
        gpus,
        gpu_driver,
        isolation,
        secrets: file_mounts(get(map, "secrets"), &sources.secrets, true, name, issues)?,
        configs: file_mounts(get(map, "configs"), &sources.configs, false, name, issues)?,
        pull_policy,
        replicas,
        post_start: hooks(get(map, "post_start"))?,
        pre_stop: hooks(get(map, "pre_stop"))?,
        optional_deps,
        restart_with,
    })
}

fn parse_service(name: &str, map: &Mapping, dir: &Path, vars: &HashMap<String, String>, sources: &Sources, warnings: &mut Vec<String>, issues: &mut Issues) -> EngineResult<Service> {
    for (key, _) in map {
        if let Some(key) = key.as_str() && !SUPPORTED.contains(&key) {
            warnings.push(format!("{name}: Quayside doesn't apply “{key}” yet, so it's ignored."));
        }
    }
    let build = match get(map, "build") {
        Some(Yaml::Mapping(b)) => Some(BuildDef {
            context: resolve_path(dir, &text(b, "context").unwrap_or_else(|| ".".into())),
            dockerfile: text(b, "dockerfile"),
            args: pairs(get(b, "args"), vars),
            target: text(b, "target"),
        }),
        Some(other) => scalar(other).map(|c| BuildDef { context: resolve_path(dir, &c), dockerfile: None, args: Vec::new(), target: None }),
        None => None,
    };
    let (build_secrets, build_platforms) = match get(map, "build") {
        Some(Yaml::Mapping(b)) => {
            let secrets = match get(b, "secrets") {
                Some(Yaml::Sequence(items)) => items
                    .iter()
                    .filter_map(|i| match i {
                        Yaml::Mapping(m) => text(m, "source"),
                        other => scalar(other),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            (secrets, get(b, "platforms").map(strings).unwrap_or_default())
        }
        _ => (Vec::new(), Vec::new()),
    };
    let image = text(map, "image");
    if image.is_none() && build.is_none() {
        return Err(invalid(format!("The {name} service needs an image or a build section.")));
    }

    // env_file first, then environment, which wins.
    let mut environment: Vec<(String, String)> = Vec::new();
    let env_files = match get(map, "env_file") {
        Some(Yaml::Sequence(items)) => items
            .iter()
            .filter_map(|i| match i {
                Yaml::Mapping(m) => text(m, "path").map(|p| (p, get(m, "required").and_then(Yaml::as_bool).unwrap_or(true))),
                other => scalar(other).map(|p| (p, true)),
            })
            .collect(),
        Some(other) => scalar(other).map(|p| vec![(p, true)]).unwrap_or_default(),
        None => Vec::new(),
    };
    let mut env_refs = Vec::new();
    for (file, required) in env_files {
        let path = resolve_path(dir, &file);
        match read_input(&path) {
            Ok(text) => environment.extend(parse_env_file(&text)),
            Err(_) if !required => {}
            Err(_) => issues.push(Issue::MissingEnvFile { service: name.to_string(), path: path.clone() })?,
        }
        env_refs.push(EnvFileRef { path, required });
    }
    for (k, v) in pairs(get(map, "environment"), vars) {
        environment.retain(|(key, _)| *key != k);
        environment.push((k, v));
    }

    let (mut cpus, mut memory) = (None, None);
    if let Some(Yaml::Mapping(deploy)) = get(map, "deploy") {
        if let Some(Yaml::Mapping(resources)) = get(deploy, "resources") && let Some(Yaml::Mapping(limits)) = get(resources, "limits") {
            cpus = text(limits, "cpus");
            memory = text(limits, "memory");
        }
        for (key, _) in deploy {
            if key.as_str().is_some_and(|k| !matches!(k, "resources" | "replicas")) {
                warnings.push(format!("{name}: only deploy.replicas and deploy.resources apply outside Swarm; the rest of deploy is ignored."));
                break;
            }
        }
    }
    // The keys Compose had before deploy.resources.
    cpus = cpus.or_else(|| text(map, "cpus"));
    memory = memory.or_else(|| text(map, "mem_limit"));

    let restart = text(map, "restart").map(|r| r.split(':').next().unwrap_or("no").to_string());
    if let Some(r) = &restart && !matches!(r.as_str(), "no" | "always" | "on-failure" | "unless-stopped") {
        return Err(invalid(format!("The {name} service's restart policy “{r}” isn't one Compose knows.")));
    }

    let network_mode = text(map, "network_mode");
    if network_mode.is_some() && get(map, "networks").is_some() {
        issues.push(Issue::Invalid {
            service: Some(name.to_string()),
            message: format!("The {name} service sets both network_mode and networks, and Compose allows only one."),
            fix: "Keep network_mode to share another service's network, or networks to join your own.".into(),
        })?;
    }
    // Long-form secrets and configs name their source as `source:`.
    let refs = |key: &str| -> Vec<String> {
        match get(map, key) {
            Some(Yaml::Sequence(items)) => items
                .iter()
                .filter_map(|i| match i {
                    Yaml::Mapping(m) => text(m, "source"),
                    other => scalar(other),
                })
                .collect(),
            _ => Vec::new(),
        }
    };

    let mut mounts = mounts(get(map, "volumes"), dir, name, warnings);
    if let Some(tmpfs) = get(map, "tmpfs") {
        for target in strings(tmpfs) {
            mounts.push(Mount { kind: MountKind::Tmpfs, source: None, target, read_only: false });
        }
    }
    let options = parse_options(name, map, sources, warnings, issues)?;
    let (mut watch, mut watch_issues) = develop_watch(get(map, "develop"), dir, name, build.is_some());
    // As Compose does: a folder that's already bind-mounted shows changes in the container by itself.
    watch.retain(|rule| {
        let mounted = mounts.iter().any(|m| m.kind == MountKind::Bind && m.source.as_deref().is_some_and(|s| Path::new(s).eq(Path::new(&rule.path))));
        if mounted && rule.action.syncs() {
            watch_issues.push(format!("{name}: {} is already mounted into the container, so its watch rule isn't needed and is skipped.", rule.path));
        }
        !(mounted && rule.action.syncs())
    });
    warnings.extend(watch_issues.iter().cloned());

    Ok(Service {
        name: name.to_string(),
        image,
        build,
        command: command(get(map, "command"))?,
        entrypoint: command(get(map, "entrypoint"))?,
        environment,
        ports: ports(get(map, "ports"), name, warnings),
        mounts,
        networks: if network_mode.is_some() { Vec::new() } else { service_networks(get(map, "networks")) },
        depends_on: depends_on(get(map, "depends_on")),
        restart,
        container_name: text(map, "container_name"),
        hostname: text(map, "hostname"),
        user: text(map, "user"),
        working_dir: text(map, "working_dir"),
        labels: pairs(get(map, "labels"), &HashMap::new()),
        healthcheck: healthcheck(get(map, "healthcheck")),
        cpus,
        memory,
        extras: ServiceExtras {
            network_mode,
            platform: text(map, "platform"),
            secrets: refs("secrets"),
            configs: refs("configs"),
            env_files: env_refs,
            watch,
            watch_issues,
            expose: expose(get(map, "expose")),
            build_secrets,
            build_platforms,
            models: model_bindings(get(map, "models")),
        },
        options,
    })
}

/// A service's `models:`: a list of keys, or keys mapped to the variables they set.
fn model_bindings(v: Option<&Yaml>) -> Vec<ModelBinding> {
    let binding = |key: String, m: Option<&Mapping>| ModelBinding {
        key,
        endpoint_var: m.and_then(|m| text(m, "endpoint_var")),
        model_var: m.and_then(|m| text(m, "model_var")),
    };
    match v {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(scalar).map(|k| binding(k, None)).collect(),
        Some(Yaml::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let key = scalar(k)?;
                Some(binding(key, if let Yaml::Mapping(m) = v { Some(m) } else { None }))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The top-level `models:`. A model without `model:` has nothing to pull.
fn model_defs(v: Option<&Yaml>, issues: &mut Issues) -> EngineResult<Vec<ModelDef>> {
    let mut out = Vec::new();
    let Some(Yaml::Mapping(map)) = v else { return Ok(out) };
    for (k, v) in map {
        let Some(key) = scalar(k) else { continue };
        let m = if let Yaml::Mapping(m) = v { Some(m) } else { None };
        let Some(model) = m.and_then(|m| text(m, "model")).filter(|s| !s.trim().is_empty()) else {
            issues.push(Issue::Invalid {
                service: None,
                message: format!("The {key} model doesn't say which model to pull."),
                fix: format!("Give it one, such as model: ai/smollm2, under models: {key}:."),
            })?;
            continue;
        };
        out.push(ModelDef {
            key,
            model: model.trim().to_string(),
            context_size: m.and_then(|m| get(m, "context_size")).and_then(scalar).and_then(|s| s.trim().parse().ok()),
            runtime_flags: m.and_then(|m| get(m, "runtime_flags")).map(strings).unwrap_or_default(),
            ollama: m.and_then(|m| text(m, "x-ollama-model")).filter(|s| !s.trim().is_empty()),
        });
    }
    Ok(out)
}

/// `expose: ["3000", "53/udp", 8080]`. Ranges are left out: they only matter to the checks.
fn expose(v: Option<&Yaml>) -> Vec<(u16, String)> {
    let Some(Yaml::Sequence(items)) = v else { return Vec::new() };
    items
        .iter()
        .filter_map(scalar)
        .filter_map(|raw| {
            let (port, protocol) = raw.split_once('/').map(|(p, proto)| (p.to_string(), proto.to_ascii_lowercase())).unwrap_or((raw.clone(), "tcp".into()));
            Some((port.trim().parse().ok()?, protocol))
        })
        .collect()
}

/// Variables for interpolation: `.env` beside the compose file, overridden by the environment.
/// A stack launched from Templates also gets its passwords from the credential store.
pub fn variables(dir: &Path) -> HashMap<String, String> {
    let mut vars: HashMap<String, String> = read_input(dir.join(".env")).map(|t| parse_env_file(&t).into_iter().collect()).unwrap_or_default();
    vars.extend(std::env::vars());
    vars.extend(crate::templates::stack_variables(dir));
    vars
}

/// The project name when the file doesn't set one: its folder, except that `aspire publish`
/// writes into `aspire-output` (or a folder under it), so those take the AppHost folder's name.
fn default_name(dir: &Path) -> String {
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut at = dir;
    for _ in 0..2 {
        if named(at).eq_ignore_ascii_case("aspire-output") {
            return at.parent().map(named).unwrap_or_default();
        }
        match at.parent() {
            Some(p) => at = p,
            None => break,
        }
    }
    named(dir)
}

/// Reads and normalizes a compose file. One in a linked git worktree comes back as its stack, when
/// it has one or Parallel stacks makes one (`crate::stacks`).
pub fn load(file: &Path) -> EngineResult<Project> {
    load_at(file, crate::stacks::Place::current().as_ref())
}

/// `load`, with stacks kept at `place`; none reads the file as it's written.
pub fn load_at(file: &Path, place: Option<&crate::stacks::Place>) -> EngineResult<Project> {
    let (text, file, dir) = read(file)?;
    let vars = variables(&dir);
    let project = parse(&text, &file, &dir, &vars)?;
    Ok(crate::stacks::adopt(place, project, |extra| parse(&text, &file, &dir, &with(&vars, extra))))
}

/// Reads a compose file for preflight: problems `load` refuses come back as issues instead.
pub fn load_lenient(file: &Path) -> EngineResult<(Project, Vec<Issue>)> {
    let (text, file, dir) = read(file)?;
    let vars = variables(&dir);
    let (project, issues) = parse_lenient(&text, &file, &dir, &vars)?;
    let mut issues = Some(issues);
    let project = crate::stacks::adopt(crate::stacks::Place::current().as_ref(), project, |extra| {
        let (again, found) = parse_lenient(&text, &file, &dir, &with(&vars, extra))?;
        issues = Some(found);
        Ok(again)
    });
    Ok((project, issues.unwrap_or_default()))
}

fn with(vars: &HashMap<String, String>, extra: &[(String, String)]) -> HashMap<String, String> {
    let mut all = vars.clone();
    all.extend(extra.iter().cloned());
    all
}

fn read(file: &Path) -> EngineResult<(String, PathBuf, PathBuf)> {
    let file = find_file(file)?;
    let text = read_input(&file).map_err(|e| invalid(format!("Quayside couldn't read {}: {e}", file.display())))?;
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok((text, file, dir))
}

pub fn parse(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>) -> EngineResult<Project> {
    parse_with(source, file, dir, vars, false).map(|(p, _)| p)
}

pub fn parse_lenient(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>) -> EngineResult<(Project, Vec<Issue>)> {
    parse_with(source, file, dir, vars, true)
}

/// Reads one compose file of a project into YAML, interpolated with `vars`.
fn read_part(path: &Path, vars: &HashMap<String, String>, issues: &mut Issues) -> EngineResult<Mapping> {
    let text = read_input(path).map_err(|e| invalid(format!("Quayside couldn't read {}: {e}", path.display())))?;
    let mut value: Yaml =
        oneyaml::from_str_with(&text, &oneyaml::Compat::serde_yaml()).map_err(|e| invalid(format!("{} isn't valid YAML: {e}", path.display())))?;
    interpolate_root(&mut value, &mut Interp { vars, service: None, issues })?;
    match value {
        Yaml::Mapping(m) => Ok(m),
        Yaml::Null => Ok(Mapping::new()),
        _ => Err(invalid(format!("{} doesn't start with a mapping.", path.display()))),
    }
}

/// The files merged onto `file`: those after it in `COMPOSE_FILE` when `.env` lists it first,
/// otherwise the standard override file beside it.
fn extra_files(file: &Path, dir: &Path, vars: &HashMap<String, String>) -> Vec<PathBuf> {
    if let Some(list) = vars.get("COMPOSE_FILE").filter(|l| !l.trim().is_empty()) {
        let separator = vars.get("COMPOSE_PATH_SEPARATOR").and_then(|s| s.chars().next()).unwrap_or(if cfg!(windows) { ';' } else { ':' });
        let files: Vec<PathBuf> = list.split(separator).map(str::trim).filter(|f| !f.is_empty()).map(|f| resolve(dir, f)).collect();
        if files.first().is_some_and(|first| first == file) {
            return files[1..].to_vec();
        }
    }
    compose_merge::override_for(file).into_iter().collect()
}

fn parse_with(source: &str, file: &Path, dir: &Path, vars: &HashMap<String, String>, lenient: bool) -> EngineResult<(Project, Vec<Issue>)> {
    let mut issues = Issues { lenient, list: Vec::new() };
    let mut root: Yaml = oneyaml::from_str_with(source, &oneyaml::Compat::serde_yaml()).map_err(|e| invalid(format!("{} isn't valid YAML: {e}", file.file_name().unwrap_or_default().to_string_lossy())))?;
    interpolate_root(&mut root, &mut Interp { vars, service: None, issues: &mut issues })?;
    let Yaml::Mapping(mut root) = root else { return Err(invalid("A compose file starts with a services: section.")) };
    let mut warnings = Vec::new();

    let mut files = vec![file.to_string_lossy().into_owned()];
    for extra in extra_files(file, dir, vars) {
        let part = read_part(&extra, vars, &mut issues)?;
        root = compose_merge::merge_files(root, part);
        files.push(extra.to_string_lossy().into_owned());
    }
    for include in compose_merge::includes(&root, dir) {
        let mut inc_vars = variables(&include.project_dir);
        for env in &include.env_files {
            if let Ok(text) = read_input(env) {
                inc_vars.extend(parse_env_file(&text));
            }
        }
        let mut merged = Mapping::new();
        for part in &include.files {
            let mut doc = read_part(part, &inc_vars, &mut issues)?;
            compose_merge::absolutize(&mut doc, &include.project_dir);
            merged = compose_merge::merge_files(merged, doc);
        }
        for conflict in compose_merge::merge_include(&mut root, merged, include.files.first().map(PathBuf::as_path).unwrap_or(dir)) {
            issues.push(Issue::Invalid { service: None, message: conflict, fix: "Rename one of the services, or remove one definition.".into() })?;
        }
    }
    root.remove(&Yaml::String("include".into()));
    if let Some(Yaml::Mapping(services)) = root.get_mut(&Yaml::String("services".into())) {
        let mut load_other = |path: &Path| -> Result<Mapping, String> {
            let other_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let mut scratch = Issues { lenient: true, list: Vec::new() };
            let mut doc = read_part(path, &variables(&other_dir), &mut scratch).map_err(|e| e.to_string())?;
            compose_merge::absolutize(&mut doc, &other_dir);
            match doc.remove(&Yaml::String("services".into())) {
                Some(Yaml::Mapping(services)) => Ok(services),
                _ => Err(format!("{} has no services.", path.display())),
            }
        };
        if let Err(message) = compose_merge::apply_extends(services, &mut load_other) {
            issues.push(Issue::Invalid { service: None, message, fix: "Point extends: at a service that exists, without a loop.".into() })?;
        }
    }

    let name = project_name(&text(&root, "name").unwrap_or_else(|| default_name(dir)));
    for (key, _) in &root {
        if let Some(key) = key.as_str()
            && !matches!(key, "name" | "services" | "networks" | "volumes" | "version" | "secrets" | "configs" | "models")
            && !key.starts_with("x-")
        {
            warnings.push(format!("Quayside doesn't apply the top-level “{key}” section yet."));
        }
    }
    let sources = Sources { secrets: sources(get(&root, "secrets"), dir, vars, false), configs: sources(get(&root, "configs"), dir, vars, true) };
    let mut active_profiles: Vec<String> = vars.get("COMPOSE_PROFILES").map(|p| p.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    for chosen in chosen_profiles(file) {
        if !active_profiles.contains(&chosen) {
            active_profiles.push(chosen);
        }
    }

    let Some(Yaml::Mapping(services_map)) = get(&root, "services") else {
        return Err(invalid("This compose file has no services."));
    };
    let mut services = Vec::new();
    let mut skipped = Vec::new();
    let mut profiles: Vec<String> = Vec::new();
    for (key, value) in services_map {
        let Some(service_name) = scalar(key) else { continue };
        let Yaml::Mapping(map) = value else { return Err(invalid(format!("The {service_name} service is empty."))) };
        let own = get(map, "profiles").map(strings).unwrap_or_default();
        for p in &own {
            if !profiles.contains(p) {
                profiles.push(p.clone());
            }
        }
        if !own.is_empty() && !own.iter().any(|p| active_profiles.contains(p) || active_profiles.iter().any(|a| a == "*")) {
            skipped.push(service_name);
            continue;
        }
        services.push(parse_service(&service_name, map, dir, vars, &sources, &mut warnings, &mut issues)?);
    }
    profiles.sort();
    active_profiles.retain(|p| p == "*" || profiles.contains(p));
    if services.is_empty() {
        return Err(invalid("Every service in this file belongs to a profile that isn't turned on, so there's nothing to start."));
    }

    let mut networks: Vec<NetworkDef> = definitions(get(&root, "networks"))
        .into_iter()
        .map(|(key, def)| NetworkDef {
            name: def.name.unwrap_or_else(|| if def.external { key.clone() } else { format!("{name}_{key}") }),
            external: def.external,
            internal: def.internal,
            key,
        })
        .collect();
    // Services without networks join the project's default network, as do services that name it.
    // A service with network_mode uses another's network (or none), so it joins nothing itself.
    let joins = |s: &Service| s.extras.network_mode.is_none();
    let wants_default = services.iter().any(|s| joins(s) && (s.networks.is_empty() || s.networks.iter().any(|n| n.key == "default")));
    if wants_default && !networks.iter().any(|n| n.key == "default") {
        networks.push(NetworkDef { key: "default".into(), name: format!("{name}_default"), external: false, internal: false });
    }
    for service in &mut services {
        if service.networks.is_empty() && joins(service) {
            service.networks.push(ServiceNetwork { key: "default".into(), aliases: Vec::new() });
        }
        let mut undefined = Vec::new();
        for net in &service.networks {
            if !networks.iter().any(|n| n.key == net.key) {
                issues.push(Issue::UndefinedNetwork { service: service.name.clone(), key: net.key.clone() })?;
                undefined.push(net.key.clone());
            }
        }
        service.networks.retain(|n| !undefined.contains(&n.key));
    }

    let volumes: Vec<VolumeDef> = definitions(get(&root, "volumes"))
        .into_iter()
        .map(|(key, def)| VolumeDef {
            name: def.name.unwrap_or_else(|| if def.external { key.clone() } else { format!("{name}_{key}") }),
            external: def.external,
            driver: def.driver,
            driver_opts: def.driver_opts,
            key,
        })
        .collect();
    for service in &services {
        for m in service.mounts.iter().filter(|m| m.kind == MountKind::Volume) {
            if let Some(source) = &m.source && !volumes.iter().any(|v| &v.key == source) {
                issues.push(Issue::UndefinedVolume { service: service.name.clone(), key: source.clone() })?;
            }
        }
    }

    // Dependencies on services that aren't in the file are dropped once reported, so the rest still orders.
    let known: Vec<String> = services.iter().map(|s| s.name.clone()).collect();
    for service in &mut services {
        let mut unknown = Vec::new();
        for dep in &service.depends_on {
            if !known.contains(&dep.service) {
                if !service.options.optional_deps.contains(&dep.service) {
                    issues.push(Issue::UnknownDependency { service: service.name.clone(), dependency: dep.service.clone() })?;
                }
                unknown.push(dep.service.clone());
            }
        }
        service.depends_on.retain(|d| !unknown.contains(&d.service));
        if let Some(target) = service.network_service().map(str::to_string) {
            if target == service.name || !known.contains(&target) {
                issues.push(Issue::Invalid {
                    service: Some(service.name.clone()),
                    message: format!("{} shares the network of {target} (network_mode: service:{target}), which isn't another service in this file.", service.name),
                    fix: format!("Name the service whose network {} should share.", service.name),
                })?;
                service.extras.network_mode = None;
            } else if !service.ports.is_empty() {
                issues.push(Issue::Invalid {
                    service: Some(service.name.clone()),
                    message: format!("{} shares {target}'s network, so it can't publish ports of its own.", service.name),
                    fix: format!("Move its ports: to {target}."),
                })?;
            }
        }
    }

    let models = model_defs(get(&root, "models"), &mut issues)?;
    let declared: Vec<String> = match get(&root, "models") {
        Some(Yaml::Mapping(map)) => map.iter().filter_map(|(k, _)| scalar(k)).collect(),
        _ => Vec::new(),
    };
    for service in &services {
        for binding in service.extras.models.iter().filter(|b| !declared.contains(&b.key)) {
            issues.push(Issue::Invalid {
                service: Some(service.name.clone()),
                message: format!("{} uses the {} model, which isn't defined under models:.", service.name, binding.key),
                fix: format!("Add {} under the top-level models: section, or take it out of {}'s models.", binding.key, service.name),
            })?;
        }
    }

    let project = Project {
        name,
        dir: dir.to_string_lossy().into_owned(),
        file: file.to_string_lossy().into_owned(),
        services,
        networks,
        volumes,
        secrets: definitions(get(&root, "secrets")).into_keys().collect(),
        configs: definitions(get(&root, "configs")).into_keys().collect(),
        skipped,
        profiles,
        active_profiles,
        files,
        warnings,
        models,
        source: source.to_string(),
        stack: None,
    };
    if let Err(e) = order(&project) {
        issues.push(Issue::Invalid { service: None, message: e.to_string(), fix: "Remove one depends_on entry from the loop.".into() })?;
    }
    Ok((project, issues.list))
}
struct Definition {
    name: Option<String>,
    external: bool,
    internal: bool,
    driver: Option<String>,
    driver_opts: Vec<String>,
}

fn definitions(v: Option<&Yaml>) -> BTreeMap<String, Definition> {
    let mut out = BTreeMap::new();
    let Some(Yaml::Mapping(map)) = v else { return out };
    for (k, v) in map {
        let Some(key) = scalar(k) else { continue };
        let def = match v {
            Yaml::Mapping(m) => Definition {
                name: text(m, "name"),
                external: get(m, "external").map(|e| e.as_bool().unwrap_or(true)).unwrap_or(false),
                internal: get(m, "internal").and_then(Yaml::as_bool).unwrap_or(false),
                driver: text(m, "driver"),
                driver_opts: match get(m, "driver_opts") {
                    Some(Yaml::Mapping(opts)) => opts.iter().filter_map(|(k, _)| scalar(k)).collect(),
                    _ => Vec::new(),
                },
            },
            _ => Definition { name: None, external: false, internal: false, driver: None, driver_opts: Vec::new() },
        };
        out.insert(key, def);
    }
    out
}

/// Services in start order: everything a service depends on comes before it.
pub fn order(project: &Project) -> EngineResult<Vec<&Service>> {
    let by_name: HashMap<&str, &Service> = project.services.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut done: Vec<&Service> = Vec::new();
    let mut visiting: Vec<&str> = Vec::new();
    fn visit<'a>(s: &'a Service, by_name: &HashMap<&str, &'a Service>, done: &mut Vec<&'a Service>, visiting: &mut Vec<&'a str>) -> EngineResult<()> {
        if done.iter().any(|d| d.name == s.name) {
            return Ok(());
        }
        if visiting.contains(&s.name.as_str()) {
            return Err(EngineError::InvalidInput(format!("The services depend on each other in a loop: {} → {}.", visiting.join(" → "), s.name)));
        }
        visiting.push(&s.name);
        for dep in s.depends_on.iter().map(|d| d.service.as_str()).chain(s.network_service()) {
            let target = by_name.get(dep).ok_or_else(|| EngineError::InvalidInput(format!("{} depends on {dep}, which isn't a service in this file.", s.name)))?;
            visit(target, by_name, done, visiting)?;
        }
        visiting.pop();
        done.push(s);
        Ok(())
    }
    for s in &project.services {
        visit(s, &by_name, &mut done, &mut visiting)?;
    }
    Ok(done)
}

impl Service {
    /// The service whose network this one shares (`network_mode: service:<name>`).
    pub fn network_service(&self) -> Option<&str> {
        self.extras.network_mode.as_deref()?.strip_prefix("service:").map(str::trim)
    }
}

impl Project {
    pub fn container_name(&self, service: &Service) -> String {
        service.container_name.clone().unwrap_or_else(|| format!("{}-{}-1", self.name, service.name))
    }

    /// The container for replica `n` (from 1) of a service.
    pub fn replica_name(&self, service: &Service, n: u32) -> String {
        if n == 1 { self.container_name(service) } else { format!("{}-{}-{n}", self.name, service.name) }
    }

    /// The image a service runs: its own, or the one Compose names for a build.
    pub fn image(&self, service: &Service) -> String {
        service.image.clone().unwrap_or_else(|| format!("{}-{}", self.name, service.name))
    }

    pub fn network(&self, key: &str) -> Option<&NetworkDef> {
        self.networks.iter().find(|n| n.key == key)
    }

    pub fn volume(&self, key: &str) -> Option<&VolumeDef> {
        self.volumes.iter().find(|v| v.key == key)
    }

    pub fn service(&self, name: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.name == name)
    }

    /// A fingerprint of everything that shapes a service's container. When it changes, the
    /// container is recreated; when it doesn't, an existing container is reused.
    pub fn config_hash(&self, service: &Service) -> String {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        service.hash(&mut h);
        self.image(service).hash(&mut h);
        for n in &service.networks {
            self.network(&n.key).map(|d| &d.name).hash(&mut h);
        }
        // Every service in a stack hears every port it has (`apps::run_spec`), so a port that moves
        // changes each one's hash, and each is recreated with the new value.
        if let Some(stack) = &self.stack {
            stack.ports.hash(&mut h);
        }
        format!("{:016x}", h.finish())
    }

    /// The labels Compose puts on a service's container.
    pub fn labels(&self, service: &Service) -> Vec<EnvVar> {
        let mut labels: Vec<EnvVar> = service.labels.iter().map(|(k, v)| EnvVar { key: k.clone(), value: v.clone() }).collect();
        for (key, value) in [
            (LABEL_PROJECT, self.name.clone()),
            (LABEL_SERVICE, service.name.clone()),
            (LABEL_WORKING_DIR, self.dir.clone()),
            (LABEL_CONFIG_FILES, if self.files.is_empty() { self.file.clone() } else { self.files.join(",") }),
            (LABEL_CONFIG_HASH, self.config_hash(service)),
            (LABEL_NUMBER, "1".into()),
            (LABEL_ONEOFF, "False".into()),
        ] {
            labels.push(EnvVar { key: key.into(), value });
        }
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(text: &str, vars: &[(&str, &str)]) -> EngineResult<Project> {
        let vars = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        parse(text, Path::new(&crate::engine::native(r"C:\src\shop\compose.yaml")), Path::new(&crate::engine::native(r"C:\src\shop")), &vars)
    }

    #[test]
    fn linux_bind_sources_keep_their_slashes() {
        let dir = Path::new(&crate::engine::native(r"C:\src\shop")).to_path_buf();
        assert_eq!(resolve_path(&dir, "/var/run/docker.sock"), "/var/run/docker.sock");
        assert_eq!(resolve_path(&dir, "/etc/./x/../localtime"), "/etc/localtime");
    }

    #[test]
    fn interpolates_like_compose() {
        let vars: HashMap<String, String> = [("TAG".into(), "8".into()), ("EMPTY".into(), String::new())].into();
        assert_eq!(interpolate("redis:${TAG}", &vars).unwrap(), "redis:8");
        assert_eq!(interpolate("${MISSING:-alpine}", &vars).unwrap(), "alpine");
        assert_eq!(interpolate("${EMPTY:-x}|${EMPTY-x}", &vars).unwrap(), "x|");
        assert_eq!(interpolate("$TAG and $$HOME", &vars).unwrap(), "8 and $HOME");
        assert!(interpolate("${PASSWORD:?set a password}", &vars).unwrap_err().to_string().contains("set a password"));
    }

    #[test]
    fn reads_a_typical_app() {
        let p = parse_str(
            r#"
name: Shop
services:
  web:
    build: ./web
    ports: ["8080:80", "127.0.0.1:9229:9229/tcp"]
    environment:
      API_URL: http://api:5000
      DEBUG: true
    depends_on:
      api:
        condition: service_healthy
  api:
    image: shop/api:${TAG:-latest}
    command: ["dotnet", "Api.dll"]
    volumes: ["./config:/config:ro", "data:/var/lib/api", "/tmp/cache"]
    networks: [back]
    healthcheck:
      test: ["CMD-SHELL", "curl -f http://localhost:5000/health"]
      interval: 10s
    deploy: { resources: { limits: { cpus: "0.5", memory: 512M } } }
  tools:
    image: alpine
    profiles: [debug]
networks:
  back: {}
volumes:
  data:
"#,
            &[],
        )
        .unwrap();
        assert_eq!(p.name, "shop");
        assert_eq!(p.skipped, ["tools"]);
        let web = &p.services.iter().find(|s| s.name == "web").unwrap();
        assert_eq!(web.build.as_ref().unwrap().context, crate::engine::native(r"C:\src\shop\web"));
        assert_eq!(web.ports[1], Port { host_ip: Some("127.0.0.1".into()), host: Some(9229), container: 9229, protocol: "tcp".into() });
        assert!(web.environment.contains(&("DEBUG".into(), "true".into())));
        assert_eq!(web.networks[0].key, "default");
        assert_eq!(p.image(web), "shop-web");
        let api = &p.services.iter().find(|s| s.name == "api").unwrap();
        assert_eq!(api.image.as_deref(), Some("shop/api:latest"));
        assert_eq!(api.mounts[0], Mount { kind: MountKind::Bind, source: Some(crate::engine::native(r"C:\src\shop\config")), target: "/config".into(), read_only: true });
        assert_eq!(api.mounts[1].kind, MountKind::Volume);
        assert_eq!(api.mounts[2], Mount { kind: MountKind::Volume, source: None, target: "/tmp/cache".into(), read_only: false });
        assert_eq!(api.healthcheck.as_ref().unwrap().test.as_deref(), Some("curl -f http://localhost:5000/health"));
        assert_eq!((api.cpus.as_deref(), api.memory.as_deref()), (Some("0.5"), Some("512M")));
        assert_eq!(p.network("back").unwrap().name, "shop_back");
        assert_eq!(p.volume("data").unwrap().name, "shop_data");
        let names: Vec<&str> = order(&p).unwrap().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["api", "web"]);
        assert_eq!(p.container_name(web), "shop-web-1");
        assert!(p.labels(web).iter().any(|l| l.key == LABEL_PROJECT && l.value == "shop"));
    }

    #[test]
    fn reports_problems_plainly() {
        assert!(parse_str("services:\n  a:\n    image: x\n    depends_on: [b]\n  b:\n    image: y\n    depends_on: [a]\n", &[]).unwrap_err().to_string().contains("loop"));
        assert!(parse_str("services:\n  a:\n    environment: {}\n", &[]).unwrap_err().to_string().contains("needs an image"));
        assert!(parse_str("services:\n  a:\n    image: x\n    volumes: [missing:/data]\n", &[]).unwrap_err().to_string().contains("isn't defined"));
        let p = parse_str("services:\n  a:\n    image: x\n    logging:\n      driver: syslog\nmodels: {}\nplugins: {}\n", &[]).unwrap();
        assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
        assert!(p.warnings.iter().any(|w| w.contains("“plugins”")) && !p.warnings.iter().any(|w| w.contains("models")), "{:?}", p.warnings);
    }

    #[test]
    fn options_secrets_and_configs_are_read() {
        let p = parse_str(
            r#"
services:
  api:
    image: api
    extra_hosts: ["host.docker.internal:host-gateway", "db.local=10.0.0.2"]
    dns: 1.1.1.1
    cap_add: [NET_ADMIN]
    init: true
    read_only: true
    sysctls: { net.core.somaxconn: 1024 }
    ulimits:
      nofile: { soft: 1024, hard: 2048 }
      nproc: 512
    stop_signal: SIGINT
    stop_grace_period: 1m30s
    shm_size: 256m
    pull_policy: always
    deploy:
      replicas: 2
      resources:
        reservations:
          devices: [{ capabilities: [gpu] }]
    secrets: [db_password, { source: api_key, target: key.txt }]
    configs: [{ source: app_config, target: /etc/app.json }, motd]
    post_start: [{ command: ["sh", "-c", "echo up"], user: root }]
    depends_on:
      cache: { condition: service_started, required: false }
secrets:
  db_password: { file: ./secrets/db.txt }
  api_key: { environment: API_KEY }
configs:
  app_config: { content: '{"debug": true}' }
  motd: { file: ./motd }
"#,
            &[("API_KEY", "s3cr3t")],
        )
        .unwrap();
        let o = &p.services[0].options;
        assert_eq!(o.extra_hosts, [("host.docker.internal".to_string(), "host-gateway".to_string()), ("db.local".to_string(), "10.0.0.2".to_string())]);
        assert_eq!((o.dns.clone(), o.cap_add.clone(), o.init, o.read_only), (vec!["1.1.1.1".to_string()], vec!["NET_ADMIN".to_string()], true, true));
        assert_eq!(o.sysctls, [("net.core.somaxconn".to_string(), "1024".to_string())]);
        assert_eq!(o.ulimits, [("nofile".to_string(), 1024, 2048), ("nproc".to_string(), 512, 512)]);
        assert_eq!((o.stop_signal.as_deref(), o.stop_timeout, o.shm_size.as_deref()), (Some("SIGINT"), Some(90), Some("256m")));
        assert_eq!((o.pull_policy.as_deref(), o.replicas, &o.gpus, o.gpu_driver), (Some("always"), Some(2), &crate::engine::gpus::Gpus::All, None));
        assert_eq!(o.optional_deps, ["cache"], "cache isn't in the file, but it isn't required, so the strict parse passed");
        assert_eq!(o.secrets[0].target, "/run/secrets/db_password");
        assert!(o.secrets[0].file.as_deref().unwrap().ends_with(&crate::engine::native(r"shop\secrets\db.txt")));
        assert_eq!((o.secrets[1].target.as_str(), o.secrets[1].content.as_deref()), ("/run/secrets/key.txt", Some("s3cr3t")));
        assert_eq!((o.configs[0].target.as_str(), o.configs[0].content.as_deref()), ("/etc/app.json", Some(r#"{"debug": true}"#)));
        assert_eq!(o.configs[1].target, "/motd");
        assert_eq!(o.post_start[0].command, ["sh", "-c", "echo up"]);
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);

        let missing = parse_str("services:\n  a:\n    image: x\n    secrets: [nope]\n", &[]).unwrap_err().to_string();
        assert!(missing.contains("isn't defined under secrets"), "{missing}");
        let unset = parse_str("services:\n  a:\n    image: x\n    secrets: [k]\nsecrets:\n  k: { environment: NOT_SET }\n", &[]).unwrap_err().to_string();
        assert!(unset.contains("NOT_SET"), "{unset}");
    }

    #[test]
    fn new_options_only_change_the_hash_when_set() {
        let plain = parse_str("services:\n  web:\n    image: nginx\n", &[]).unwrap();
        let with_policy = parse_str("services:\n  web:\n    image: nginx\n    pull_policy: always\n    post_start: [{ command: [\"true\"] }]\n", &[]).unwrap();
        assert_eq!(plain.config_hash(&plain.services[0]), with_policy.config_hash(&with_policy.services[0]), "neither changes the container");
        let hosts = parse_str("services:\n  web:\n    image: nginx\n    extra_hosts: [\"a:1.2.3.4\"]\n", &[]).unwrap();
        assert_ne!(plain.config_hash(&plain.services[0]), hosts.config_hash(&hosts.services[0]));
    }

    #[test]
    fn gpus_keep_their_count_devices_and_driver() {
        use crate::engine::gpus::{GpuDriver, Gpus};
        let read = |yaml: &str| {
            let p = parse_str(&format!("services:\n  ai:\n    image: ollama/ollama\n{yaml}"), &[]).unwrap();
            (p.services[0].options.gpus.clone(), p.services[0].options.gpu_driver)
        };
        assert_eq!(read("    gpus: all\n"), (Gpus::All, None));
        assert_eq!(read("    gpus:\n      - driver: nvidia\n        count: 2\n"), (Gpus::Count(2), None));
        assert_eq!(read("    gpus:\n      - device_ids: [\"0\", \"3\"]\n        capabilities: [gpu]\n"), (Gpus::Devices(vec!["0".into(), "3".into()]), None));
        assert_eq!(
            read("    gpus:\n      - driver: cdi\n        device_ids: [nvidia.com/gpu=all]\n"),
            (Gpus::Devices(vec!["nvidia.com/gpu=all".into()]), Some(GpuDriver::Cdi))
        );
        let reservation = "    deploy:\n      resources:\n        reservations:\n          devices:\n            - driver: nvidia\n              count: 1\n              capabilities: [gpu]\n";
        assert_eq!(read(reservation), (Gpus::Count(1), None));
        assert_eq!(
            read("    deploy:\n      resources:\n        reservations:\n          devices: [{ driver: nvidia, count: all, capabilities: [gpu] }]\n"),
            (Gpus::All, None)
        );
        assert_eq!(
            read("    deploy:\n      resources:\n        reservations:\n          devices: [{ capabilities: [tpu] }]\n"),
            (Gpus::None, None),
            "only GPU reservations"
        );
        assert_eq!(read(""), (Gpus::None, None));
    }

    #[test]
    fn an_app_with_every_gpu_keeps_its_old_hash() {
        // `gpus: all` hashed as the boolean `true` before counts and device IDs were read; the
        // same value keeps those containers from being recreated after an update.
        let p = parse_str("services:\n  ai:\n    image: ollama/ollama\n    gpus: all\n", &[]).unwrap();
        let mut ours = std::collections::hash_map::DefaultHasher::new();
        p.services[0].options.hash(&mut ours);
        let mut theirs = std::collections::hash_map::DefaultHasher::new();
        "gpus".hash(&mut theirs);
        true.hash(&mut theirs);
        assert_eq!(ours.finish(), theirs.finish());
        let two = parse_str("services:\n  ai:\n    image: ollama/ollama\n    gpus:\n      - count: 2\n", &[]).unwrap();
        assert_ne!(p.config_hash(&p.services[0]), two.config_hash(&two.services[0]), "a count is a change");
    }

    #[test]
    fn profiles_follow_compose_profiles() {
        let file = "services:\n  web:\n    image: web\n  debug:\n    image: busybox\n    profiles: [debug]\n  tools:\n    image: tools\n    profiles: [tools, debug]\n";
        let off = parse_str(file, &[]).unwrap();
        assert_eq!((off.skipped.clone(), off.profiles.clone(), off.active_profiles.clone()), (vec!["debug".to_string(), "tools".to_string()], vec!["debug".to_string(), "tools".to_string()], vec![]));
        let on = parse_str(file, &[("COMPOSE_PROFILES", "debug")]).unwrap();
        assert_eq!(on.services.len(), 3);
        assert_eq!(on.active_profiles, ["debug"]);
        assert_eq!(parse_str(file, &[("COMPOSE_PROFILES", "*")]).unwrap().services.len(), 3);
    }

    #[test]
    fn durations_read_like_compose() {
        assert_eq!(duration_secs("10s"), Some(10));
        assert_eq!(duration_secs("1m30s"), Some(90));
        assert_eq!(duration_secs("1500ms"), Some(2));
        assert_eq!(duration_secs("2h"), Some(7200));
        assert_eq!(duration_secs("15"), Some(15));
        assert_eq!(duration_secs("soon"), None);
    }

    #[test]
    fn override_and_included_files_join_the_project() {
        let dir = std::env::temp_dir().join(format!("quayside-compose-merge-{}", std::process::id()));
        let db = dir.join("db");
        std::fs::create_dir_all(&db).unwrap();
        std::fs::write(dir.join("compose.yaml"), "name: shop\ninclude: [./db/compose.yaml]\nservices:\n  web:\n    image: web:1\n    environment: [MODE=prod]\n    depends_on: [db]\n").unwrap();
        std::fs::write(dir.join("compose.override.yaml"), "services:\n  web:\n    environment:\n      MODE: dev\n    ports: [\"8080:80\"]\n").unwrap();
        std::fs::write(db.join("compose.yaml"), "services:\n  db:\n    image: postgres:${PG:-17}\n    volumes: [\"./init:/docker-entrypoint-initdb.d\"]\n").unwrap();
        std::fs::write(db.join(".env"), "PG=16\n").unwrap();
        let p = load(&dir.join("compose.yaml")).unwrap();
        let web = p.service("web").unwrap();
        assert!(web.environment.contains(&("MODE".into(), "dev".into())));
        assert_eq!(web.ports.len(), 1);
        let db_service = p.service("db").unwrap();
        assert_eq!(db_service.image.as_deref(), Some("postgres:16"), "the included project reads its own .env");
        assert_eq!(db_service.mounts[0].source.as_deref().map(Path::new), Some(db.join("init").as_path()));
        assert_eq!(p.files.len(), 2);
        assert!(p.labels(web).iter().any(|l| l.key == LABEL_CONFIG_FILES && l.value.contains(',')));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_changes_with_config() {
        let a = parse_str("services:\n  web:\n    image: nginx\n", &[]).unwrap();
        let b = parse_str("services:\n  web:\n    image: nginx\n    ports: [\"80:80\"]\n", &[]).unwrap();
        assert_eq!(a.config_hash(&a.services[0]), parse_str("services:\n  web:\n    image: nginx\n", &[]).unwrap().config_hash(&a.services[0]));
        assert_ne!(a.config_hash(&a.services[0]), b.config_hash(&b.services[0]));
    }

    #[test]
    fn reads_develop_watch() {
        let p = parse_str(
            r#"
services:
  web:
    build: ./web
    volumes: ["./web/static:/app/static"]
    develop:
      watch:
        - action: sync
          path: ./web/src
          target: /app/src/./
          ignore: [node_modules/, "*.tmp"]
          initial_sync: true
        - action: rebuild
          path: ./web/package.json
        - action: sync+exec
          path: ./web/styles
          target: /app/styles
          exec:
            command: npm run css
            user: node
        - action: sync
          path: ./web/static
          target: /app/static
        - action: sync
          path: ${SRC:-./web/lib}
          target: lib
        - action: teleport
          path: ./web
        - action: sync+exec
          path: ./web/x
          target: /x
  db:
    image: postgres
    develop:
      watch:
        - action: rebuild
          path: ./db
"#,
            &[],
        )
        .unwrap();
        let web = p.service("web").unwrap();
        let rules = &web.extras.watch;
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].action, WatchAction::Sync);
        assert_eq!(rules[0].path, crate::engine::native(r"C:\src\shop\web\src"));
        assert_eq!(rules[0].target.as_deref(), Some("/app/src"));
        assert_eq!(rules[0].ignore, ["node_modules/", "*.tmp"]);
        assert!(rules[0].initial_sync);
        assert_eq!(rules[1].action, WatchAction::Rebuild);
        assert_eq!(rules[1].target, None);
        assert_eq!(rules[2].exec.as_ref().unwrap().command, ["npm", "run", "css"]);
        assert_eq!(rules[2].exec.as_ref().unwrap().user.as_deref(), Some("node"));
        let issues = web.extras.watch_issues.join("\n");
        assert!(issues.contains("already mounted"), "{issues}");
        assert!(issues.contains("“lib” isn't an absolute path"), "{issues}");
        assert!(issues.contains("“teleport”"), "{issues}");
        assert!(issues.contains("no exec.command"), "{issues}");
        assert!(p.service("db").unwrap().extras.watch_issues[0].contains("no build section"));
        // Every skipped rule is also a warning on the app; develop itself isn't.
        assert_eq!(p.warnings.len(), 5);
        // Watch rules don't change what the container is, so they never recreate it.
        let plain = parse_str("services:\n  web:\n    build: ./web\n    volumes: [\"./web/static:/app/static\"]\n", &[]).unwrap();
        assert_eq!(p.config_hash(web), plain.config_hash(&plain.services[0]));
    }

    #[test]
    fn env_files_and_names() {
        assert_eq!(parse_env_file("# c\nA=1\nexport B=\"two words\"\nC=3 # note\n"), [("A".into(), "1".into()), ("B".into(), "two words".into()), ("C".into(), "3".into())]);
        assert_eq!(project_name("My App!"), "myapp");
    }
    #[test]
    fn aspire_output_takes_the_apphost_name() {
        use std::path::Path;
        assert_eq!(super::default_name(Path::new("C:/src/shop/aspire-output")), "shop");
        assert_eq!(super::default_name(Path::new("C:/src/shop/aspire-output/compose")), "shop");
        assert_eq!(super::default_name(Path::new("C:/src/shop")), "shop");
    }
}
