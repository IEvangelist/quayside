//! Will this app run on that engine? Quayside checks an app's compose file, or a container's
//! settings, against what each engine does with them (`facts::FACTS`): settings an engine refuses,
//! restart policies, health checks, devices, privileged mode, network modes, port addresses, build
//! secrets and platforms, volume drivers, GPUs, the Docker socket that Testcontainers and others
//! mount, and Windows paths. Each finding has a verdict, what it means and what to change, and some
//! come with a fix Quayside can make to the compose file as a text edit (`fix`), or for a container,
//! a change Duplicate can make to a copy of it.
//!
//! Each remote engine (Docker Engine or Podman on another computer) gets a column after this
//! computer's engines: its kind's verdicts on Linux, worked out for the host from what the host's
//! `info` said when a connection test last read it (`engine::remote::info`), plus what only a remote
//! engine has: folders on this computer it can't reach, ports that open on the host, images that
//! don't come for the host's processor and builds Podman runs there.
//!
//! The check reads only the parsed project (or a container's `inspect`, which the caller already
//! has), the capabilities detection found, the remote engines' saved facts and the image platforms
//! someone looked up (`images`), so it makes no engine, SSH or network calls; a 200-service app
//! takes about 2 ms in a release build (`portability/check_200_services` in the benches).
//!
//! Most of a check is the same in every column, so it's done once: the uses of a fact that don't
//! depend on the engine, and a finding whose words don't name the engine or its host. Findings and
//! rows hold their services as places in one list of names, and a finding words only the eight
//! names and six sentences it shows, so a remote engine's column costs little more than reading
//! its own verdicts (`portability/check_200_services_with_2_remote_engines`).

pub mod facts;
pub mod fix;
pub mod images;
pub mod subject;

#[cfg(test)]
pub(crate) mod live;
#[cfg(test)]
mod tests;

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use tauri::State;

use crate::{
    engine::{
        ObjectType,
        compose::{self, Project},
        error::{EngineError, EngineResult},
        gpus::Gpus,
        model::{EngineKind, Support},
        remote::{RemoteEngine, info::HostFacts},
    },
    state::AppState,
};
use facts::{FACTS, Fact, Key, Os, Remote, Verdict, engine_os};
use subject::{Subject, SubjectKind};

/// One thing about an app or container on one engine.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// The setting it's about, as `facts::Key` spells it, or `left-out` for what Move leaves
    /// behind. Unique within an engine's report for a given verdict.
    pub key: &'static str,
    pub verdict: Verdict,
    /// The services (or the container, or the volumes) it's about.
    pub services: Services,
    pub title: String,
    pub detail: String,
    pub fix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Fixes Quayside can make to the compose file, by id (`fix::apply`), and what they do.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_title: Option<String>,
    /// For a container: the changes Duplicate makes to a copy of it for this finding (`loopback`,
    /// `drop:privileged`, `restart:always`), behind Duplicate with This Changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub duplicate: Vec<String>,
    /// The images it's about, for Check Images on an image-platform finding.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

/// The services (or the container, or the volumes) a finding or a row is about, as their places in
/// the check's list of names, so a finding about 200 services copies 200 numbers rather than 200
/// names. They serialize as the names, in order.
#[derive(Clone, Debug)]
pub struct Services {
    names: Arc<[String]>,
    at: Arc<[u32]>,
}

impl Services {
    fn new(names: &Arc<[String]>, at: Arc<[u32]>) -> Services {
        Services { names: names.clone(), at }
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        self.at.iter().map(|&i| self.names[i as usize].as_str())
    }
}

impl PartialEq for Services {
    fn eq(&self, other: &Services) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Serialize for Services {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub blockers: usize,
    pub issues: usize,
    pub unchecked: usize,
    pub notes: usize,
}

/// What the app's header chip says about an engine: the worst it found.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ready,
    Unchecked,
    Issues,
    Blockers,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineReport {
    /// The column: the engine's kind (`docker`), or `remote:<id>` for a remote engine.
    pub id: String,
    pub engine: EngineKind,
    /// Whether this computer can run the engine. A remote engine runs on another computer.
    pub here: bool,
    /// Which remote engine, for a remote engine's column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteColumn>,
    pub status: Status,
    pub counts: Counts,
    /// Most serious first.
    pub findings: Vec<Finding>,
    /// What holds for everything on this engine, such as where its facts come from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
}

/// A remote engine's column: which engine, and what its host is, when a test read it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteColumn {
    pub id: String,
    pub name: String,
    /// `dev@build-box:2222`.
    pub label: String,
    /// What the host's `info` said, in a few words: `linux/arm64, rootless, cgroup v2`. None until
    /// a connection test reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// One setting the subject uses, with each column's verdict on it, in `Report::columns`' order.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: &'static str,
    pub setting: String,
    pub services: Services,
    pub verdicts: Vec<Verdict>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub kind: SubjectKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Every engine Quayside supports, those this computer runs first, then each remote engine.
    pub engines: Vec<EngineReport>,
    /// The columns a row's verdicts are in: the engines that run Linux images in
    /// `facts::ENGINES`' order, then each remote engine (`remote:<id>`).
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
    /// How many settings each check looks at.
    pub checked: usize,
    pub took_us: u64,
}

impl Report {
    /// The report for an engine of this kind on this computer (or one like it), never a remote one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn engine(&self, engine: EngineKind) -> Option<&EngineReport> {
        self.engines.iter().find(|e| e.engine == engine && e.remote.is_none())
    }

    /// A column by its id: an engine's kind (`docker`), or `remote:<id>`.
    pub fn column(&self, id: &str) -> Option<&EngineReport> {
        self.engines.iter().find(|e| e.id == id)
    }
}

/// What detection found an engine can and can't do, as the window has it (`EngineInfo`).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Detected {
    pub kind: EngineKind,
    #[serde(default)]
    pub capabilities: Vec<DetectedCapability>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedCapability {
    pub feature: String,
    pub support: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// What WSL Containers does with a restart policy it can't apply: the policy it uses instead, if
/// any, and a sentence saying so (`engine::restart_fallback_here`).
pub type RestartFallback = fn(&str) -> Option<(Option<&'static str>, String)>;

/// A remote engine as the check sees it: its kind, its name and what its host's `info` said.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteTarget {
    pub id: String,
    pub name: String,
    /// `dev@build-box:2222`.
    pub label: String,
    /// The host as the engine was added with it, for addresses like `build-box:8080`.
    pub host: String,
    pub kind: EngineKind,
    pub facts: Option<HostFacts>,
}

impl RemoteTarget {
    pub fn of(engine: &RemoteEngine) -> RemoteTarget {
        RemoteTarget {
            id: engine.id.clone(),
            name: engine.name.clone(),
            label: engine.label(),
            host: crate::engine::remote::uri::url_host(&engine.host),
            kind: engine.kind.engine(),
            facts: engine.facts.clone(),
        }
    }

    /// Its column's id.
    pub fn column(&self) -> String {
        format!("remote:{}", self.id)
    }
}

/// What the checks know about this computer and its engines, besides the facts.
#[derive(Clone)]
pub struct Context {
    pub os: Os,
    /// This computer's processor, in OCI terms (`amd64`, `arm64`).
    pub arch: &'static str,
    pub wslc_restart: RestartFallback,
    /// For engines detection found: capability -> `None` when available, or why it isn't.
    pub detected: HashMap<EngineKind, HashMap<&'static str, Option<String>>>,
    /// Remote engines, a column each after this computer's engines.
    pub remotes: Vec<RemoteTarget>,
    /// The platforms (`linux/arm64`) each image comes in, by the reference an app or container
    /// names it by, as its registry listed them when someone looked (`images`).
    pub images: HashMap<String, Vec<String>>,
}

pub fn oci_arch(arch: &str) -> &'static str {
    match arch {
        "aarch64" | "arm64" | "arm64/v8" => "arm64",
        "x86" | "i686" | "386" => "386",
        "arm" | "arm/v7" | "arm/v6" => "arm",
        "riscv64" => "riscv64",
        "s390x" => "s390x",
        "ppc64le" => "ppc64le",
        _ => "amd64",
    }
}

/// A column of the report: an engine of a kind, here or on a computer like this one, or a remote
/// engine.
#[derive(Clone, Copy, Debug)]
pub enum Column<'a> {
    Engine(EngineKind),
    Remote(&'a RemoteTarget),
}

impl<'a> Column<'a> {
    pub fn kind(self) -> EngineKind {
        match self {
            Column::Engine(kind) => kind,
            Column::Remote(t) => t.kind,
        }
    }

    pub fn id(self) -> String {
        match self {
            Column::Engine(kind) => kind_id(kind),
            Column::Remote(t) => t.column(),
        }
    }

    fn remote(self) -> Option<&'a RemoteTarget> {
        match self {
            Column::Remote(t) => Some(t),
            Column::Engine(_) => None,
        }
    }
}

/// An engine kind as the window and agents spell it: `wslc`, `docker`.
pub fn kind_id(kind: EngineKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl Context {
    pub fn here() -> Context {
        Context {
            os: Os::here(),
            arch: oci_arch(std::env::consts::ARCH),
            wslc_restart: crate::engine::restart_fallback_here,
            detected: HashMap::new(),
            remotes: Vec::new(),
            images: HashMap::new(),
        }
    }

    /// This computer with what detection found, every remote engine Quayside has, and the image
    /// platforms looked up so far: what the app's tab, a container's, Move and agents check against.
    pub fn everywhere(detected: &[Detected]) -> Context {
        Context::here().with_detected(detected).with_remotes(&crate::engine::remote::list()).with_images(images::known())
    }

    /// Adds what detection found, keeping only capabilities a fact follows. The window sends it,
    /// so anything else is ignored and reasons are cut to a sentence or two.
    pub fn with_detected(mut self, list: &[Detected]) -> Context {
        let followed: Vec<&'static str> = FACTS.iter().filter_map(|f| f.capability.map(|(c, _)| c)).collect();
        for d in list {
            let mut known = HashMap::new();
            for c in &d.capabilities {
                let Some(feature) = followed.iter().find(|f| **f == c.feature) else { continue };
                let reason = (c.support == "unsupported").then(|| {
                    let text: String = c.reason.as_deref().unwrap_or_default().chars().filter(|ch| !ch.is_control()).take(400).collect();
                    if text.trim().is_empty() { "Detection says this engine can't.".to_string() } else { text }
                });
                known.insert(*feature, reason);
            }
            self.detected.insert(d.kind, known);
        }
        self
    }

    /// Adds a column for each remote engine.
    pub fn with_remotes(mut self, engines: &[RemoteEngine]) -> Context {
        self.remotes = engines.iter().map(RemoteTarget::of).collect();
        self
    }

    pub fn with_images(mut self, images: HashMap<String, Vec<String>>) -> Context {
        self.images = images;
        self
    }

    /// Whether this computer can run the engine.
    pub fn here_runs(&self, engine: EngineKind) -> bool {
        match engine {
            EngineKind::Wslc | EngineKind::WindowsContainers => self.os == Os::Windows,
            EngineKind::Apple => self.os == Os::Mac && self.arch == "arm64",
            EngineKind::Docker | EngineKind::Podman => true,
        }
    }

    /// The processor an engine runs containers for.
    fn native(&self, engine: EngineKind) -> &'static str {
        if engine == EngineKind::Apple { "arm64" } else { self.arch }
    }

    /// The processor a column runs containers for: a remote engine's once a test read it.
    fn native_of(&self, column: Column) -> Option<String> {
        match column {
            Column::Engine(engine) => Some(self.native(engine).to_string()),
            Column::Remote(t) => t.facts.as_ref().map(|f| f.arch.clone()),
        }
    }

    /// A fact's verdict on a column: an engine's after what detection found, a remote engine's
    /// after what its host said.
    #[cfg(test)]
    pub fn cell(&self, fact: &Fact, column: Column) -> (Verdict, String) {
        let (verdict, why) = self.verdict_on(fact, column);
        (verdict, why.into_owned())
    }

    /// `cell`, with the engine's own sentence borrowed rather than copied.
    fn verdict_on(&self, fact: &Fact, column: Column) -> (Verdict, Cow<'static, str>) {
        match column {
            Column::Engine(engine) => self.engine_cell(fact, engine),
            Column::Remote(t) => remote_cell(fact, t),
        }
    }

    fn engine_cell(&self, fact: &Fact, engine: EngineKind) -> (Verdict, Cow<'static, str>) {
        let (verdict, why) = fact.cell(engine).on(engine_os(engine, self.os));
        if let Some((feature, refused)) = fact.capability
            && let Some(found) = self.detected.get(&engine).and_then(|caps| caps.get(feature))
        {
            return match found {
                Some(reason) => (refused, Cow::Owned(reason.clone())),
                None if verdict == Verdict::Unchecked => (Verdict::Works, Cow::Borrowed("Detection says this engine applies them.")),
                None => (verdict, Cow::Borrowed(why)),
            };
        }
        (verdict, Cow::Borrowed(why))
    }
}

/// Why a remote engine's row is Not checked until Quayside reads its host.
fn unread_why(t: &RemoteTarget) -> String {
    format!("Quayside hasn't read {}'s details since it was added; Test Connection reads them.", t.name)
}

/// What a remote engine says for a row it hasn't read its host for yet.
fn unread(t: &RemoteTarget) -> (Verdict, Cow<'static, str>) {
    (Verdict::Unchecked, unread_why(t).into())
}

/// A fact's verdict on a remote engine: its kind's on Linux, or worked out from its host's `info`.
fn remote_cell(fact: &Fact, t: &RemoteTarget) -> (Verdict, Cow<'static, str>) {
    let linux = |key: Key| {
        let (v, why) = facts::fact(key).cell(t.kind).on(Os::Linux);
        (v, Cow::Borrowed(why))
    };
    let name = &t.name;
    let podman = t.kind == EngineKind::Podman;
    match fact.remote {
        Remote::Linux => linux(fact.key),
        Remote::Always(v, why) => (v, why.replace("{host}", name).into()),
        Remote::Within(..) => (Verdict::Works, Cow::Borrowed("")),
        Remote::Host(_) => match fact.key {
            Key::Privileged => match &t.facts {
                Some(f) if f.rootless => (
                    Verdict::Note,
                    format!("{} on {name} is rootless, so a privileged container gets only the rights of the user it runs as.", t.kind.display_name()).into(),
                ),
                _ => (Verdict::Works, "Applied as written.".into()),
            },
            Key::DockerSocket if podman => (
                Verdict::Unchecked,
                format!("Podman answers Docker's API on a socket of its own; whether {name} has one at /var/run/docker.sock isn't checked.").into(),
            ),
            Key::DockerSocket => (Verdict::Note, format!("It's {name}'s own socket, so the container drives Docker Engine on {name}, not on this computer.").into()),
            Key::Platform => (Verdict::Unchecked, format!("It starts only if {name} emulates that processor (QEMU through binfmt_misc), which isn't checked.").into()),
            Key::ImagePlatform => match &t.facts {
                Some(f) => (
                    Verdict::Blocker,
                    format!(
                        "{name} runs {}, so such an image stops with exec format error there, unless {name} emulates its processor, which a Linux host does only once someone sets up QEMU.",
                        f.platform()
                    )
                    .into(),
                ),
                None => unread(t),
            },
            Key::BuildHere if podman => (Verdict::Blocker, format!("Podman on {name} builds on {name}, so it can't read a folder on this computer.").into()),
            Key::BuildHere => (Verdict::Works, format!("Docker Engine's CLI here sends the folder to {name}.").into()),
            Key::BuildPlatforms => (Verdict::Issue, format!("Quayside builds a compose service for {name}'s platform only.").into()),
            Key::GpuDevices | Key::Gpus => match t.facts.as_ref().map(HostFacts::gpus) {
                None => unread(t),
                Some(None) => (Verdict::Unchecked, format!("Podman's info doesn't list GPUs, so whether {name} has NVIDIA's CDI specs isn't checked.").into()),
                Some(Some(true)) => (Verdict::Works, format!("{name}'s docker info lists {}.", gpu_source(t)).into()),
                Some(Some(false)) => {
                    (Verdict::Blocker, format!("{name}'s docker info lists no NVIDIA runtime and no CDI device, so a container can't have a GPU there.").into())
                }
            },
            Key::Limits => match t.facts.as_ref().map(|f| f.limits) {
                None => unread(t),
                Some(None) => (Verdict::Unchecked, format!("{name}'s info didn't say whether it applies memory and CPU limits.").into()),
                Some(Some(true)) => (Verdict::Works, "Applied as written.".into()),
                Some(Some(false)) if podman => (Verdict::Blocker, format!("Podman on {name} has no memory or cpu cgroup controller, so it refuses limits.").into()),
                Some(Some(false)) => {
                    (Verdict::Issue, format!("Docker Engine on {name} has no memory or CPU limits from its kernel, so it starts containers without them.").into())
                }
            },
            other => linux(other),
        },
    }
}

/// What gives a remote engine's containers GPUs, as its info listed it.
fn gpu_source(t: &RemoteTarget) -> String {
    let Some(f) = &t.facts else { return String::new() };
    if f.runtimes.iter().any(|r| r == "nvidia") {
        "NVIDIA's runtime".into()
    } else {
        match f.cdi_devices.as_slice() {
            [one] => format!("the CDI device {one}"),
            many => format!("{} CDI devices", many.len()),
        }
    }
}

// ───────────── Checking ─────────────

/// The names findings and rows are about, which they hold as places in this list: the subject's
/// services (or the container), then the volumes whose drivers it checks, then the subject itself.
fn names_of(s: &Subject) -> Arc<[String]> {
    s.workloads.iter().map(|w| w.name.clone()).chain(s.volume_drivers.iter().map(|v| v.key.clone())).chain(std::iter::once(s.name.clone())).collect()
}

/// Where one fact touches the subject: a service (or a volume), as its place in the check's names,
/// and what it asks for, with a verdict of its own when the engine's general one doesn't fit, a
/// fix's id when there is one, and the change Duplicate makes to a copy of a container for it.
/// What it asks for and its image are borrowed from the subject where they can be.
struct Use<'s> {
    service: u32,
    what: Cow<'s, str>,
    /// A sentence every use in the column with one shares, made once.
    verdict: Option<(Verdict, Rc<str>)>,
    fix: Option<String>,
    duplicate: Option<Cow<'static, str>>,
    image: Option<&'s str>,
}

impl<'s> Use<'s> {
    fn new(service: usize, what: impl Into<Cow<'s, str>>) -> Use<'s> {
        Use { service: service as u32, what: what.into(), verdict: None, fix: None, duplicate: None, image: None }
    }
}

/// The most names a list gives before it counts the rest: a finding about 200 services names the
/// first few, so it stays readable and quick to write.
const MOST_NAMED: usize = 8;

/// The most sentences a finding gives about what its services ask for before it counts the rest.
const MOST_SAID: usize = 6;

/// `web`, `web and api`, `web, api and db`; past `MOST_NAMED`, `a, b, … g and 193 more`. Reads
/// only the names it shows, so a list of 200 needs only its first few.
fn who<'a>(len: usize, nth: impl Fn(usize) -> &'a str) -> String {
    let joined = |count: usize| {
        let mut out = String::new();
        for i in 0..count {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(nth(i));
        }
        out
    };
    match len {
        0 => "The app".into(),
        1 => nth(0).to_string(),
        many if many > MOST_NAMED => format!("{} and {} more", joined(MOST_NAMED - 1), many - (MOST_NAMED - 1)),
        many => format!("{} and {}", joined(many - 1), nth(many - 1)),
    }
}

/// `who` for services by their places in the check's names.
fn who_of(services: &[u32], names: &[String]) -> String {
    who(services.len(), |i| names[services[i] as usize].as_str())
}

/// The first few of a list, made only as far as a sentence names them, and how many there are.
#[derive(Default)]
struct Few {
    shown: Vec<String>,
    total: usize,
}

impl Few {
    fn add(&mut self, make: impl FnOnce() -> String) {
        if self.shown.len() < MOST_NAMED {
            self.shown.push(make());
        }
        self.total += 1;
    }

    fn who(&self) -> String {
        who(self.total, |i| self.shown[i].as_str())
    }
}

/// A list as one phrase, `a, b`, borrowed when it's one item.
fn joined(list: &[String]) -> Cow<'_, str> {
    match list {
        [one] => Cow::Borrowed(one.as_str()),
        many => Cow::Owned(many.join(", ")),
    }
}

/// A sentence every use of a fact in a column shares: made the first time a use needs it.
fn once(slot: &mut Option<Rc<str>>, make: impl FnOnce() -> String) -> Rc<str> {
    slot.get_or_insert_with(|| make().into()).clone()
}

fn agree<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

/// Whether a `platform` asks for `arch`: its processor, or the whole platform when it isn't Linux.
fn arch_is(platform: &str, arch: &str) -> bool {
    let mut parts = platform.trim().split('/');
    match (parts.next(), parts.next()) {
        (Some("linux"), Some(own)) => oci_arch(own) == arch,
        _ => platform == arch,
    }
}

fn is_socket(path: &str) -> bool {
    let p = path.replace('\\', "/");
    p.ends_with("/docker.sock") || p == "/var/run/docker.sock" || p == "/run/docker.sock"
}

/// The rows only a remote engine has.
fn remote_only(key: Key) -> bool {
    matches!(key, Key::LocalBind | Key::PortsOnHost | Key::ImagePlatform | Key::BuildHere)
}

/// Whether a fact's row can show in a column: a remote engine's own rows only in its column, and
/// none a remote engine folds into another row in its.
fn shows(fact: &Fact, column: Column) -> bool {
    let remote = column.remote().is_some();
    !(remote_only(fact.key) && !remote) && !(remote && matches!(fact.remote, Remote::Within(..)))
}

/// Facts whose uses are the same in every column, so a check finds them once for all its columns.
/// The others depend on the engine (Sysctls, Hostname and Restart read its cell), on the processor
/// (Platform, BuildPlatforms, ImagePlatform), or on the host's name (PortsOnHost, WindowsPath's fix).
fn same_in_every_column(key: Key) -> bool {
    !matches!(key, Key::Sysctls | Key::Restart | Key::Hostname | Key::WindowsPath | Key::PortsOnHost | Key::Platform | Key::ImagePlatform | Key::BuildPlatforms)
}

/// Whether a finding's words depend on nothing about its column but its verdict, why, and whether
/// it's a remote engine's, so a check makes it once and copies it to the other columns with the
/// same. The others name the engine, as Restart and Build secrets do, or the remote engine's host.
fn same_finding_everywhere(key: Key, remote: bool) -> bool {
    match key {
        Key::Privileged
        | Key::Init
        | Key::ReadOnly
        | Key::SecurityOpt
        | Key::Sysctls
        | Key::PrivilegedHook
        | Key::Healthcheck
        | Key::HealthGate
        | Key::NetworkNone
        | Key::NetworkShared
        | Key::Hostname
        | Key::AnonymousVolume
        | Key::PortDefault
        | Key::VolumeDriver
        | Key::FractionalCpus
        | Key::ExtraHosts
        | Key::Files
        | Key::Names => true,
        Key::Devices | Key::NetworkHost | Key::WindowsPath | Key::Platform | Key::BuildPlatforms | Key::Gpus | Key::Limits => !remote,
        _ => false,
    }
}

/// A published port as the remote engine's host opens it: `build-box:8080`, `127.0.0.1:5432`.
fn opened_at(port: &(Option<String>, Option<u16>, u16, String), host: &str) -> String {
    let (ip, host_port, container, _) = port;
    match (ip.as_deref(), host_port) {
        (None, Some(p)) => format!("{host}:{p}"),
        (Some(ip), Some(p)) if ip.contains(':') => format!("[{ip}]:{p}"),
        (Some(ip), Some(p)) => format!("{ip}:{p}"),
        (None, None) => format!("{host} on a port the engine picks for {container}"),
        (Some(ip), None) if ip.contains(':') => format!("[{ip}] on a port the engine picks for {container}"),
        (Some(ip), None) => format!("{ip} on a port the engine picks for {container}"),
    }
}

fn loopback(ip: Option<&str>) -> bool {
    ip.is_some_and(|ip| ip.starts_with("127.") || ip == "::1")
}

/// Each place a fact touches the subject, as `column` sees it, whether or not the row shows there
/// (`shows`).
fn uses_in<'s>(fact: &Fact, s: &'s Subject, column: Column, ctx: &Context) -> Vec<Use<'s>> {
    let key = fact.key;
    let remote = column.remote();
    let engine = column.kind();
    let os = match column {
        Column::Engine(engine) => engine_os(engine, ctx.os),
        Column::Remote(_) => Os::Linux,
    };
    let native = ctx.native_of(column);
    let native_platform = native.as_ref().filter(|_| key == Key::BuildPlatforms).map(|native| format!("linux/{native}"));
    // The sentence the uses with a verdict of their own share in this column, such as why a remote
    // engine's host isn't read yet: one per fact, made once rather than once a service.
    let mut why: Option<Rc<str>> = None;
    let mut out = Vec::new();
    let per_workload = !matches!(key, Key::VolumeDriver | Key::Names);
    for (i, w) in s.workloads.iter().enumerate().filter(|_| per_workload) {
        match key {
            Key::Privileged if w.privileged => {
                let mut u = Use::new(i, "privileged: true");
                u.duplicate = Some("drop:privileged".into());
                out.push(u)
            }
            Key::Init if w.init => {
                let mut u = Use::new(i, "init: true");
                u.duplicate = Some("drop:init".into());
                out.push(u)
            }
            Key::ReadOnly if w.read_only => {
                let mut u = Use::new(i, "read_only: true");
                u.duplicate = Some("drop:readOnly".into());
                out.push(u)
            }
            Key::SecurityOpt if !w.security_opt.is_empty() => {
                let mut u = Use::new(i, format!("security_opt: {}", w.security_opt.join(", ")));
                u.duplicate = Some("drop:securityOpt".into());
                out.push(u)
            }
            Key::Sysctls if !w.sysctls.is_empty() => {
                let mut u = Use::new(i, format!("sysctls: {}", w.sysctls.join(", ")));
                u.duplicate = Some("drop:sysctls".into());
                out.push(u)
            }
            Key::Sysctls if w.sysctls_unread && fact.cell(engine).on(os).0 != Verdict::Works => {
                let mut u = Use::new(i, "");
                u.verdict = Some((
                    Verdict::Unchecked,
                    once(&mut why, || {
                        "Podman doesn't report a container's kernel parameters, and this one wasn't made from Podman's command line, so whether it sets any isn't checked.".into()
                    }),
                ));
                out.push(u);
            }
            Key::Devices if !w.devices.is_empty() => {
                let mut u = Use::new(i, joined(&w.devices));
                u.duplicate = Some("drop:devices".into());
                out.push(u)
            }
            Key::PrivilegedHook if w.privileged_hook => out.push(Use::new(i, "")),
            Key::Restart => {
                if let Some(policy) = &w.restart {
                    let mut u = Use::new(i, format!("restart: {policy}"));
                    if engine == EngineKind::Wslc && remote.is_none() {
                        let fallback = (ctx.wslc_restart)(policy);
                        u.duplicate = fallback.as_ref().and_then(|(instead, _)| instead.map(|p| Cow::Owned(format!("restart:{p}"))));
                        u.verdict = fallback.map(|(_, note)| (Verdict::Issue, Rc::from(note)));
                    }
                    out.push(u);
                }
            }
            Key::Healthcheck if w.healthcheck => out.push(Use::new(i, "")),
            Key::HealthGate if !w.waits_healthy.is_empty() => {
                let mut waited: Vec<&str> = w.waits_healthy.iter().map(String::as_str).collect();
                waited.sort_unstable();
                out.push(Use::new(i, who(waited.len(), |n| waited[n])));
            }
            Key::NetworkHost if w.network_mode.as_deref() == Some("host") => out.push(Use::new(i, "network_mode: host")),
            Key::NetworkNone if w.network_mode.as_deref() == Some("none") => out.push(Use::new(i, "network_mode: none")),
            Key::NetworkShared => {
                if let Some(mode) = w.network_mode.as_deref().filter(|m| m.starts_with("service:") || m.starts_with("container:")) {
                    out.push(Use::new(i, format!("network_mode: {mode}")));
                }
            }
            Key::Hostname => {
                if let Some(host) = &w.hostname {
                    out.push(Use::new(i, format!("hostname: {host}")));
                } else if w.hostname_unread && fact.cell(engine).on(os).0 != Verdict::Works {
                    let mut u = Use::new(i, "");
                    u.verdict = Some((
                        Verdict::Unchecked,
                        once(&mut why, || {
                            "Its details don't include a host name (WSL Containers doesn't report one), so whether it sets one isn't checked.".into()
                        }),
                    ));
                    out.push(u);
                }
            }
            Key::AnonymousVolume if !w.anonymous.is_empty() => out.push(Use::new(i, joined(&w.anonymous))),
            Key::DockerSocket if w.binds.iter().any(|(source, target)| is_socket(source) || is_socket(target)) => out.push(Use::new(i, "/var/run/docker.sock")),
            Key::WindowsPath => {
                for (n, (raw, _, inside)) in w.windows_binds.iter().enumerate() {
                    let mut u = Use::new(i, raw.as_str());
                    // A relative path is a folder on this computer too, so it's no fix for a remote engine.
                    u.fix = (*inside && remote.is_none()).then(|| format!("relative:{}:{n}", w.name));
                    out.push(u);
                }
            }
            Key::LocalBind if !w.local_binds.is_empty() => out.push(Use::new(i, joined(&w.local_binds))),
            Key::PortDefault if !w.open_ports.is_empty() => {
                let ports: Vec<String> = w.open_ports.iter().map(|(host, container, _)| host.unwrap_or(*container).to_string()).collect();
                let mut u = Use::new(i, ports.join(", "));
                u.fix = s.file.as_ref().map(|_| format!("loopback:{}", w.name));
                u.duplicate = Some("loopback".into());
                out.push(u);
            }
            Key::PortsOnHost if !w.ports.is_empty() => {
                let host = remote.map(|t| t.host.as_str()).unwrap_or("localhost");
                let at = match w.ports.as_slice() {
                    [one] => opened_at(one, host),
                    many => many.iter().map(|p| opened_at(p, host)).collect::<Vec<_>>().join(", "),
                };
                out.push(Use::new(i, at));
            }
            Key::Platform => {
                if let Some(platform) = w.platform.as_deref() {
                    match &native {
                        Some(native) if !arch_is(platform, native) => out.push(Use::new(i, format!("platform: {platform}"))),
                        Some(_) => {}
                        None => {
                            let mut u = Use::new(i, format!("platform: {platform}"));
                            u.verdict = remote.map(|t| (Verdict::Unchecked, once(&mut why, || unread_why(t))));
                            out.push(u);
                        }
                    }
                }
            }
            Key::ImagePlatform => {
                let (Some(t), Some(image)) = (remote, w.image.as_deref()) else { continue };
                match &t.facts {
                    // An image that runs on this computer runs on a host with its processor.
                    Some(f) if f.arch == ctx.arch => {}
                    Some(f) => match ctx.images.get(image) {
                        Some(platforms) if platforms.iter().any(|p| arch_is(p, &f.arch)) => {}
                        Some(platforms) => {
                            let mut u = Use::new(i, format!("{image} ({})", platforms.join(", ")));
                            u.image = Some(image);
                            out.push(u);
                        }
                        None => {
                            let mut u = Use::new(i, image);
                            u.image = Some(image);
                            u.verdict = Some((
                                Verdict::Unchecked,
                                once(&mut why, || {
                                    format!(
                                        "{} runs {}, and this computer {}; whether each image comes for {} isn't checked until Check Images asks its registry.",
                                        t.name,
                                        f.platform(),
                                        ctx.arch,
                                        f.arch
                                    )
                                }),
                            ));
                            out.push(u);
                        }
                    },
                    None => {
                        let mut u = Use::new(i, image);
                        u.verdict = Some((Verdict::Unchecked, once(&mut why, || unread_why(t))));
                        u.image = Some(image);
                        out.push(u);
                    }
                }
            }
            Key::BuildHere if w.builds => out.push(Use::new(i, "")),
            Key::BuildSecrets if !w.build_secrets.is_empty() => out.push(Use::new(i, joined(&w.build_secrets))),
            Key::BuildPlatforms if !w.build_platforms.is_empty() => match &native_platform {
                Some(native) => {
                    if w.build_platforms.iter().any(|p| p.trim() != native) {
                        out.push(Use::new(i, joined(&w.build_platforms)));
                    }
                }
                None => {
                    let mut u = Use::new(i, joined(&w.build_platforms));
                    u.verdict = remote.map(|t| (Verdict::Unchecked, once(&mut why, || unread_why(t))));
                    out.push(u);
                }
            },
            Key::GpuDevices if matches!(w.gpus, Gpus::Devices(_)) => out.push(Use::new(i, "")),
            Key::Gpus if matches!(w.gpus, Gpus::All | Gpus::Count(_)) => out.push(Use::new(i, "")),
            Key::Limits if w.limits => out.push(Use::new(i, "")),
            Key::FractionalCpus => {
                if let Some(cpus) = w.cpus.filter(|c| c.fract() > f64::EPSILON) {
                    out.push(Use::new(i, format!("cpus: {cpus}")));
                }
            }
            Key::ExtraHosts if w.extra_hosts => out.push(Use::new(i, "")),
            Key::Files if w.files => out.push(Use::new(i, "")),
            _ => {}
        }
    }
    match key {
        Key::VolumeDriver => {
            for (j, v) in s.volume_drivers.iter().enumerate() {
                let what = match (&v.driver, v.options.is_empty()) {
                    (Some(d), true) => format!("driver: {d}"),
                    (Some(d), false) => format!("driver: {d} with driver_opts"),
                    (None, _) => "driver_opts".to_string(),
                };
                out.push(Use::new(s.workloads.len() + j, what));
            }
        }
        Key::Names if s.kind == SubjectKind::App => {
            let mut members: HashMap<&str, Vec<usize>> = HashMap::new();
            for (i, w) in s.workloads.iter().enumerate() {
                for n in &w.networks {
                    members.entry(n.as_str()).or_default().push(i);
                }
            }
            let mut shared = vec![false; s.workloads.len()];
            for i in members.into_values().filter(|m| m.len() > 1).flatten() {
                shared[i] = true;
            }
            for (i, _) in shared.iter().enumerate().filter(|(_, shares)| **shares) {
                out.push(Use::new(i, ""));
            }
        }
        _ => {}
    }
    out
}

/// The fix that takes a setting out of a service, as `fix` names it.
fn removal(key: Key, service: &str) -> Option<String> {
    let field = match key {
        Key::Privileged => "privileged",
        Key::Init => "init",
        Key::ReadOnly => "read_only",
        Key::SecurityOpt => "security_opt",
        Key::Sysctls => "sysctls",
        Key::Devices => "devices",
        Key::Platform => "platform",
        _ => return None,
    };
    Some(format!("remove:{service}:{field}"))
}

/// The engines where a fact applies as written, for "or run the app on …".
fn alternatives(fact: &Fact, ctx: &Context) -> String {
    let names: Vec<&str> = facts::ENGINES.iter().filter(|e| ctx.engine_cell(fact, **e).0 == Verdict::Works).map(|e| e.display_name()).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// What the services that ask for the same thing say about it, ahead of the engine's sentence.
fn said(key: Key, svcs: &[u32], names: &[String], what: &str) -> Option<String> {
    if what.is_empty() {
        return None;
    }
    let (who, n) = (who_of(svcs, names), svcs.len());
    Some(match key {
        Key::SecurityOpt | Key::Sysctls | Key::Restart | Key::Hostname | Key::NetworkShared | Key::Platform | Key::FractionalCpus => {
            format!("{who} {} {what}.", agree(n, "sets", "set"))
        }
        Key::Devices => format!("{who} {} in {what}.", agree(n, "passes", "pass")),
        Key::HealthGate => format!("{who} {} for {what} to be healthy.", agree(n, "waits", "wait")),
        Key::AnonymousVolume => format!("{who} {} {what} in one.", agree(n, "keeps", "keep")),
        Key::DockerSocket | Key::WindowsPath | Key::LocalBind => format!("{who} {} {what}.", agree(n, "mounts", "mount")),
        Key::PortDefault | Key::PortsOnHost => format!("{who} {} {what}.", agree(n, "publishes", "publish")),
        Key::ImagePlatform => format!("{who} {} {what}.", agree(n, "runs", "run")),
        Key::BuildSecrets => format!("{who} {} with {what}.", agree(n, "builds", "build")),
        Key::BuildPlatforms => format!("{who} {} for {what}.", agree(n, "builds", "build")),
        Key::VolumeDriver if n == 1 => format!("The {who} volume sets {what}."),
        Key::VolumeDriver => format!("The {who} volumes set {what}."),
        _ => return None,
    })
}

/// One check's subject, what it knows, and the names its findings and rows hold places in.
struct Check<'s> {
    s: &'s Subject,
    ctx: &'s Context,
    names: Arc<[String]>,
}

/// The uses a finding is about: all of a fact's, or a group of them with one verdict.
#[derive(Clone, Copy)]
enum Uses<'a, 's> {
    All(&'a [Use<'s>]),
    Group(&'a [&'a Use<'s>]),
}

impl<'a, 's> Uses<'a, 's> {
    fn each(self) -> impl Iterator<Item = &'a Use<'s>> {
        let (all, group): (&[Use], &[&Use]) = match self {
            Uses::All(all) => (all, &[]),
            Uses::Group(group) => (&[], group),
        };
        all.iter().chain(group.iter().copied())
    }

    fn len(self) -> usize {
        match self {
            Uses::All(all) => all.len(),
            Uses::Group(group) => group.len(),
        }
    }
}

/// What a finding says that depends only on its uses, never on its column: its services, their
/// names in a sentence, and what the first few ask for, with how many more do the same. A check
/// makes it once for a fact whose uses are the same everywhere, for every column that finds it.
struct Gist {
    services: Arc<[u32]>,
    who: String,
    /// The sentences about what they ask for, ahead of the engine's own.
    said: Option<String>,
}

fn gist(c: &Check, key: Key, uses: Uses) -> Gist {
    let mut services: Vec<u32> = uses.each().map(|u| u.service).collect();
    services.dedup();
    let who = who_of(&services, &c.names);
    // Services that ask for the same thing say so in one sentence. A list runs in the file's
    // order, so a service that asks twice does so in a row. The first few things asked for are
    // said; the rest are only counted, so a finding about 200 services stays readable and is made
    // without wording what it doesn't show.
    let mut asked: Vec<(&str, Vec<u32>)> = Vec::with_capacity(MOST_SAID);
    let mut more = 0;
    // What the service whose uses come now asked for past those few, each counted once.
    let (mut asker, mut asks): (Option<u32>, Vec<&str>) = (None, Vec::new());
    for u in uses.each() {
        if let Some((_, svcs)) = asked.iter_mut().find(|(what, _)| *what == u.what) {
            if svcs.last() != Some(&u.service) {
                svcs.push(u.service);
            }
        } else if asked.len() < MOST_SAID {
            asked.push((&u.what, vec![u.service]));
        } else {
            if asker != Some(u.service) {
                asker = Some(u.service);
                asks.clear();
            }
            if !asks.contains(&&*u.what) {
                asks.push(&u.what);
                more += 1;
            }
        }
    }
    let mut lead: Vec<String> = asked.iter().filter_map(|(what, svcs)| said(key, svcs, &c.names, what)).collect();
    if more > 0 && !lead.is_empty() {
        let unit = match (key, more) {
            (Key::VolumeDriver, 1) => "volume does",
            (Key::VolumeDriver, _) => "volumes do",
            (_, 1) => "service does",
            _ => "services do",
        };
        lead.push(format!("{more} more {unit} the same."));
    }
    Gist { services: services.into(), who, said: (!lead.is_empty()).then(|| lead.join(" ")) }
}

fn finding(c: &Check, fact: &Fact, verdict: Verdict, why: &str, uses: Uses, gist: &Gist, column: Column) -> Finding {
    let (s, ctx, names) = (c.s, c.ctx, &c.names);
    let key = fact.key;
    let engine = column.kind();
    let remote = column.remote();
    let host = remote.map_or("", |t| t.name.as_str());
    let name = |i: u32| names[i as usize].as_str();
    let services = &gist.services;
    let n = services.len();
    let who = gist.who.as_str();
    let unit = if s.kind == SubjectKind::App { "the app" } else { "it" };
    let alternatives = alternatives(fact, ctx);
    let or_elsewhere = if alternatives.is_empty() { String::new() } else { format!(", or run {unit} on {alternatives}") };
    let blocker = verdict == Verdict::Blocker;
    // A remote engine Quayside hasn't read the host of yet: testing it settles the row.
    let unread = remote.is_some_and(|t| t.facts.is_none()) && verdict == Verdict::Unchecked && matches!(fact.remote, Remote::Host(_));
    let first: &str = uses.each().next().map_or("", |u| &u.what);
    let mut snippet = None;
    let (title, fix) = match key {
        Key::Privileged => (format!("{who} {} privileged", agree(n, "runs", "run")), format!("Remove privileged: true if {who} {} without it{or_elsewhere}.", agree(n, "works", "work"))),
        Key::Init => (format!("{who} {} for an init process", agree(n, "asks", "ask")), format!("Remove init: true; most programs run fine as a container's first process{or_elsewhere}.")),
        Key::ReadOnly => (format!("{who} {} a read-only root filesystem", agree(n, "has", "have")), format!("Remove read_only: true{or_elsewhere}.")),
        Key::SecurityOpt => (
            format!("{who} {} security options", agree(n, "sets", "set")),
            if blocker { format!("Remove security_opt if {who} {} without it{or_elsewhere}.", agree(n, "works", "work")) } else { "Keep it for the engines that apply it.".into() },
        ),
        Key::Sysctls if verdict == Verdict::Unchecked => (format!("{who}'s kernel parameters aren't known"), format!("If {who} {} sysctls, remove them{or_elsewhere}.", agree(n, "sets", "set"))),
        Key::Sysctls => (format!("{who} {} kernel parameters", agree(n, "sets", "set")), format!("Remove sysctls if {who} {} without them{or_elsewhere}.", agree(n, "works", "work"))),
        Key::Devices => (
            format!("{who} {} in devices", agree(n, "passes", "pass")),
            if blocker {
                format!("Remove the devices{or_elsewhere}.")
            } else if remote.is_some() {
                format!("Make sure each device exists on {host}.")
            } else {
                "Make sure each device exists where the engine runs.".into()
            },
        ),
        Key::PrivilegedHook => (
            format!("{who} {} a privileged hook", agree(n, "runs", "run")),
            if blocker { format!("Take privileged: true off the post_start or pre_stop hook{or_elsewhere}.") } else { format!("Check that the hook runs once {who} {}.", agree(n, "starts", "start")) },
        ),
        Key::Restart => (
            format!("{who} {} a restart policy", agree(n, "sets", "set")),
            if engine == EngineKind::Wslc { "Update WSL to 3.1 or later, which applies every policy.".into() } else { format!("Start {who} again yourself after {} {}{or_elsewhere}.", agree(n, "it", "they"), agree(n, "stops", "stop")) },
        ),
        Key::Healthcheck => (
            format!("{who} {} a health check", agree(n, "has", "have")),
            "Keep it for the engines that run it, and on this one check the service by its logs or its port instead.".into(),
        ),
        Key::HealthGate => {
            let mut waited: Vec<&str> = services.iter().filter_map(|&i| s.workloads.get(i as usize)).flat_map(|w| w.waits_healthy.iter().map(String::as_str)).collect();
            waited.sort_unstable();
            waited.dedup();
            snippet = Some(format!("depends_on:\n{}", waited.iter().map(|d| format!("  {d}:\n    condition: service_started")).collect::<Vec<_>>().join("\n")));
            let them = self::who(waited.len(), |i| waited[i]);
            (format!("{who} {} for {them} to be healthy", agree(n, "waits", "wait")), format!("Have {who} wait for {them} to start instead{or_elsewhere}."))
        }
        Key::NetworkHost => (
            format!("{who} {} the host network", agree(n, "uses", "use")),
            if blocker {
                format!("Publish the ports {who} {} instead{or_elsewhere}.", agree(n, "needs", "need"))
            } else if remote.is_some() {
                format!("Publish the ports {who} {} instead, so only those open on {host}.", agree(n, "needs", "need"))
            } else {
                format!("Publish the ports {who} {} instead, so they open on this computer.", agree(n, "needs", "need"))
            },
        ),
        Key::NetworkNone => (format!("{who} {} without a network", agree(n, "runs", "run")), if blocker { format!("Give {who} a network{or_elsewhere}.") } else { format!("Check that {who} {}.", agree(n, "starts", "start")) }),
        Key::NetworkShared => (
            format!("{who} {} another container's network", agree(n, "shares", "share")),
            format!("Give {who} a network of {} own and reach the other service by name{or_elsewhere}.", agree(n, "its", "their")),
        ),
        Key::Hostname if verdict == Verdict::Unchecked => (format!("{who}'s host name isn't known"), "If it sets one, reach it by its container name instead.".into()),
        Key::Hostname => (format!("{who} {} a host name", agree(n, "sets", "set")), format!("Reach {who} by {} service name instead.", agree(n, "its", "their"))),
        Key::AnonymousVolume => {
            snippet = Some(format!("volumes:\n  - data:{}", first.split(", ").next().unwrap_or("/data")));
            (format!("{who} {} data in an anonymous volume", agree(n, "keeps", "keep")), "Give it a named volume to keep the data.".into())
        }
        Key::DockerSocket => (
            format!("{who} {} the Docker socket", agree(n, "mounts", "mount")),
            match (engine, verdict, remote) {
                (EngineKind::Wslc, _, _) => "Start it with docker compose through Quayside's Docker API (Settings > Docker API), which mounts the Docker socket inside WSL Containers' VM instead, or run it on Docker Engine.".into(),
                (_, Verdict::Note, Some(_)) => format!("Keep it if {who} should manage the containers on {host}; from there {} can't reach the engines on this computer.", agree(n, "it", "they")),
                (_, Verdict::Issue, _) => format!("Make sure {who} {} DOCKER_HOST; Testcontainers and the docker CLI do.", agree(n, "reads", "read")),
                _ => format!("Check that {who} {} Docker's API once {} running.", agree(n, "reaches", "reach"), agree(n, "it's", "they're")),
            },
        ),
        Key::WindowsPath => (
            format!("{who} {} a Windows folder", agree(n, "mounts", "mount")),
            if remote.is_some() {
                format!("Use a named volume, or a folder on {host} like /srv/app.")
            } else if uses.each().any(|u| u.fix.is_some()) {
                "Write the path relative to the compose file, like ./data, which works on every engine.".into()
            } else {
                "Use a named volume, or a path relative to the compose file, like ./data.".into()
            },
        ),
        Key::LocalBind if n == 1 => (format!("{who} mounts {first} from this computer"), format!("Use a named volume, or a folder on {host} like /srv/app.")),
        Key::LocalBind => (format!("{who} mount folders on this computer"), format!("Use a named volume, or a folder on {host} like /srv/app.")),
        Key::PortDefault => {
            // The sentence names the first few ports and counts the rest.
            let mut ports: Vec<&str> = Vec::with_capacity(MOST_NAMED);
            let mut m = 0;
            for port in uses.each().flat_map(|u| u.what.split(", ")) {
                if ports.len() < MOST_NAMED {
                    ports.push(port);
                }
                m += 1;
            }
            let first_port = services.first().and_then(|&i| s.workloads.get(i as usize)).and_then(|w| w.open_ports.first());
            snippet = first_port.map(|(h, c, _)| format!("ports:\n  - \"127.0.0.1:{}:{c}\"", h.unwrap_or(*c)));
            (
                format!("{who} {} ports without an address", agree(n, "publishes", "publish")),
                format!(
                    "Publish {} {} on 127.0.0.1, so {} on this computer only, on every engine.",
                    agree(m, "port", "ports"),
                    self::who(m, |i| ports[i]),
                    agree(m, "it opens", "they open")
                ),
            )
        }
        Key::PortsOnHost => {
            let at = remote.map_or("localhost", |t| t.host.as_str());
            // Each list is worded only as far as the fix names it.
            let (mut reachable, mut kept) = (Few::default(), Few::default());
            for port in services.iter().filter_map(|&i| s.workloads.get(i as usize)).flat_map(|w| &w.ports) {
                let list = if loopback(port.0.as_deref()) { &mut kept } else { &mut reachable };
                list.add(|| opened_at(port, at));
            }
            // Forward to This Computer (the Ports page) brings any of them to localhost here.
            let mut fix = match reachable.total {
                0 => String::new(),
                1 => format!("Open it at {}, or use Forward to This Computer on the Ports page to open it at localhost.", reachable.shown[0]),
                _ => format!("Open them at {}, or use Forward to This Computer on the Ports page to open them at localhost.", reachable.who()),
            };
            if kept.total > 0 {
                let lead = if fix.is_empty() { "" } else { " " };
                let m = kept.total;
                fix.push_str(&format!(
                    "{lead}{} {} on {host}'s own loopback, which only {host} reaches; Forward to This Computer on the Ports page brings {} here.",
                    kept.who(),
                    agree(m, "opens", "open"),
                    agree(m, "it", "them"),
                ));
            }
            (format!("{who} {} ports on {host}", agree(n, "publishes", "publish")), fix)
        }
        Key::Platform => (
            format!("{who} {} {first}", agree(n, "asks", "ask")),
            if blocker {
                "Remove platform: to run the image for this processor, which most images include.".into()
            } else if unread {
                format!("Test Connection reads {host}'s processor.")
            } else {
                "Check that the engine emulates it, or remove platform: to run the image for its own processor.".into()
            },
        ),
        Key::ImagePlatform => {
            let arch = remote.and_then(|t| t.facts.as_ref()).map_or("", |f| f.arch.as_str());
            if unread {
                (format!("Whether {who}'s {} {host} isn't known", agree(uses.len(), "image runs on", "images run on")), format!("Test Connection reads {host}'s processor."))
            } else if verdict == Verdict::Unchecked {
                (
                    format!("Whether {who}'s {} for {arch} isn't known", agree(uses.len(), "image comes", "images come")),
                    format!("Check Images asks each registry which processors its image comes for, or run docker manifest inspect on {host}."),
                )
            } else {
                (
                    format!("{who} {} an image without linux/{arch}", agree(n, "runs", "run")),
                    format!("Use an image that comes for linux/{arch}, build it on {host}, or set up emulation there: docker run --privileged --rm tonistiigi/binfmt --install all."),
                )
            }
        }
        Key::BuildHere => (
            format!("{who} {} from a folder on this computer", agree(n, "builds", "build")),
            if blocker { format!("Build {who} here and push the image to a registry {host} pulls from, or use Docker Engine on {host}.") } else { String::new() },
        ),
        Key::BuildSecrets => (
            format!("{who} {} with secrets", agree(n, "builds", "build")),
            if matches!(crate::engine::build::secrets_support(engine), Support::Available) {
                format!("Build {who} in Builds with {} secrets first; starting the app then uses the image it finds.", agree(n, "its", "their"))
            } else {
                format!("Build {who} on an engine that takes build secrets, such as WSL Containers or Docker Engine.")
            },
        ),
        Key::BuildPlatforms if unread => (format!("{who} {} for {first}", agree(n, "builds", "build")), format!("Test Connection reads {host}'s platform.")),
        Key::BuildPlatforms => (format!("{who} {} for {first}", agree(n, "builds", "build")), "Build the other platforms in Builds, on an engine that builds for them.".into()),
        Key::VolumeDriver => {
            snippet = Some(format!("volumes:\n  {}:\n    external: true", services.first().map_or("", |&i| name(i))));
            (
                format!("{} {} a volume driver", if n == 1 { format!("The {who} volume") } else { format!("The {who} volumes") }, agree(n, "uses", "use")),
                "Create the volume with its driver yourself, then mark it external: true so Quayside uses it as it is.".into(),
            )
        }
        Key::GpuDevices | Key::Gpus if remote.is_some() => (
            if key == Key::Gpus { format!("{who} {} for GPUs", agree(n, "asks", "ask")) } else { format!("{who} {} for particular GPUs", agree(n, "asks", "ask")) },
            if unread {
                format!("Test Connection reads which GPUs {host} offers.")
            } else if blocker {
                format!("Install NVIDIA's Container Toolkit on {host} and run sudo nvidia-ctk runtime configure --runtime=docker, then test the engine again; or remove the GPU request to run on the CPU.")
            } else if verdict == Verdict::Unchecked {
                format!("Check that {host} has NVIDIA's CDI specs: sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml.")
            } else {
                String::new()
            },
        ),
        Key::GpuDevices => (
            format!("{who} {} for particular GPUs", agree(n, "asks", "ask")),
            if engine == EngineKind::Wslc {
                "Ask for every GPU (count: all), then pick one inside the container, for example with CUDA_VISIBLE_DEVICES.".into()
            } else if blocker {
                format!("Remove the GPU request to run on the CPU{or_elsewhere}.")
            } else {
                "Settings > Engines > GPUs shows what this engine can give.".into()
            },
        ),
        Key::Gpus => (
            format!("{who} {} for GPUs", agree(n, "asks", "ask")),
            if blocker { format!("Remove the GPU request to run on the CPU{or_elsewhere}.") } else { "Settings > Engines > GPUs shows what this engine can give.".into() },
        ),
        Key::Limits if remote.is_some() => (
            format!("{who} {} memory or CPU limits", agree(n, "has", "have")),
            if unread {
                format!("Test Connection reads whether {host} applies them.")
            } else if blocker {
                format!("Delegate the cpu and memory cgroup controllers to the user Podman runs as on {host} (Podman's rootless tutorial says how), run Podman as root there, or remove the limits.")
            } else {
                format!("Turn on the memory and cpu cgroup controllers on {host}, or remove the limits.")
            },
        ),
        Key::Limits => (
            format!("{who} {} memory or CPU limits", agree(n, "has", "have")),
            if blocker { "Turn on Rootful in Settings > Engines, or remove the limits.".into() } else { "If Podman refuses them, turn on Rootful in Settings > Engines.".into() },
        ),
        Key::FractionalCpus => (format!("{who} {} for part of a CPU", agree(n, "asks", "ask")), "Ask for whole CPUs to get the same on every engine.".into()),
        Key::ExtraHosts => (format!("{who} {} host names", agree(n, "adds", "add")), "Restart it from Quayside rather than with the engine's own CLI, so the names come back.".into()),
        Key::Files => (format!("{who} {} secrets or configs", agree(n, "gets", "get")), "Check that the image has tar; distroless images don't.".into()),
        Key::Names => (
            "Services find each other by name".into(),
            "Set up a DNS domain for Apple's containers, as Apple's networking guide describes: a [dns] domain in ~/.config/container/config.toml, then sudo container system dns create.".into(),
        ),
    };
    let detail = match (key, &gist.said) {
        (Key::Names, _) => format!("{who} reach each other by service name. {why}"),
        (_, None) => why.to_string(),
        (_, Some(said)) => format!("{said} {why}"),
    };
    let fixes: Vec<String> = if s.file.is_none() {
        Vec::new()
    } else {
        match key {
            Key::WindowsPath if blocker => uses.each().filter_map(|u| u.fix.clone()).collect(),
            Key::PortDefault => uses.each().filter_map(|u| u.fix.clone()).collect(),
            _ if blocker && remote.is_none() => services.iter().filter_map(|&i| removal(key, name(i))).collect(),
            _ => Vec::new(),
        }
    };
    let fix_title = (!fixes.is_empty()).then(|| match key {
        Key::WindowsPath => format!("Write {} relative to the compose file", agree(fixes.len(), "the path", "the paths")),
        Key::PortDefault if n == 1 => format!("Publish {who}'s ports on 127.0.0.1"),
        Key::PortDefault => format!("Publish the ports of {who} on 127.0.0.1"),
        _ => format!("Remove {} from {who}", first_setting(key, first)),
    });
    // Duplicate copies a container on the engine it's on, so a copy without a setting another
    // engine refuses, or with its ports on 127.0.0.1, is one Duplicate away.
    let mut duplicate: Vec<String> = Vec::new();
    if s.duplicable && (blocker || key == Key::PortDefault || key == Key::Restart && verdict == Verdict::Issue) {
        for change in uses.each().filter_map(|u| u.duplicate.as_deref()) {
            if !duplicate.iter().any(|d| d == change) {
                duplicate.push(change.to_string());
            }
        }
    }
    // Each image once, in the file's order.
    let mut images: Vec<String> = Vec::new();
    if key == Key::ImagePlatform {
        let mut seen: HashSet<&str> = HashSet::with_capacity(uses.len());
        for image in uses.each().filter_map(|u| u.image) {
            if seen.insert(image) {
                images.push(image.to_string());
            }
        }
    }
    Finding { key: key.id(), verdict, services: Services::new(names, services.clone()), title, detail, fix, snippet, fixes, fix_title, duplicate, images }
}

/// The setting a removal takes out, as the file writes it.
fn first_setting(key: Key, what: &str) -> String {
    match key {
        Key::Privileged => "privileged: true".into(),
        Key::Init => "init: true".into(),
        Key::ReadOnly => "read_only: true".into(),
        Key::SecurityOpt => "security_opt".into(),
        Key::Sysctls => "sysctls".into(),
        Key::Devices => "devices".into(),
        Key::Platform => what.to_string(),
        _ => what.to_string(),
    }
}

fn caveat(column: Column, ctx: &Context) -> Option<String> {
    let engine = match column {
        Column::Engine(engine) => engine,
        Column::Remote(t) => {
            let program = if t.kind == EngineKind::Podman { "podman" } else { "docker" };
            return Some(match &t.facts {
                Some(f) => format!("From {}'s {program} info: {}.", t.name, f.summary()),
                None => format!(
                    "Quayside hasn't read {}'s details since it was added, so what depends on its processor, limits or GPUs says Not checked. Test Connection reads them.",
                    t.name
                ),
            });
        }
    };
    let mut parts = Vec::new();
    if !ctx.here_runs(engine) {
        parts.push(match engine {
            EngineKind::Wslc => "WSL Containers runs on Windows only, so this is what a Windows PC would find.",
            EngineKind::Apple => "Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find.",
            _ => "This computer can't run this engine.",
        });
    }
    if engine == EngineKind::Apple {
        parts.push("Quayside's facts about Apple's containers come from its own code and GitHub's macOS runner, which can't start them; they haven't run on a Mac that boots VMs yet.");
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The services in a fact's uses, each once, in the file's order.
fn services_of(list: &[Use]) -> Vec<u32> {
    let mut services: Vec<u32> = list.iter().map(|u| u.service).collect();
    services.dedup();
    services
}

/// Whether a workload could touch a fact whose uses depend on the column, so a check needn't look
/// for one in any column when none could.
fn may_use(key: Key, w: &subject::Workload) -> bool {
    match key {
        Key::Sysctls => !w.sysctls.is_empty() || w.sysctls_unread,
        Key::Restart => w.restart.is_some(),
        Key::Hostname => w.hostname.is_some() || w.hostname_unread,
        Key::WindowsPath => !w.windows_binds.is_empty(),
        Key::PortsOnHost => !w.ports.is_empty(),
        Key::Platform => w.platform.is_some(),
        Key::ImagePlatform => w.image.is_some(),
        Key::BuildPlatforms => !w.build_platforms.is_empty(),
        _ => true,
    }
}

/// The uses of a fact that are the same in every column it shows in, found once for all of them.
struct Shared<'s> {
    uses: Vec<Use<'s>>,
    /// Whether any use has a verdict of its own. When none has, each column's verdict covers them all.
    own: bool,
    services: Arc<[u32]>,
}

/// What a check makes once for every column: each fact's gist, for a finding about all of its
/// uses, and findings whose words depend on nothing but their verdict and why and whether the
/// column is a remote engine's (`same_finding_everywhere`), by the fact's place in `FACTS`.
struct Made {
    gists: Vec<Option<Rc<Gist>>>,
    findings: Vec<(usize, Verdict, bool, String, Finding)>,
}

/// A fact a column found the subject uses: the fact's place in `FACTS`, the column's worst verdict
/// on it, and the services that use it, when they aren't the same in every column.
type Seen = (usize, Verdict, Option<Vec<u32>>);

fn engine_report(c: &Check, column: Column, shared: &[Option<Shared>], wanted: &[bool], made: &mut Made) -> (EngineReport, Vec<Seen>) {
    let (s, ctx) = (c.s, c.ctx);
    let remote = column.remote().is_some();
    let mut findings = Vec::new();
    let mut seen = Vec::new();
    for (i, fact) in FACTS.iter().enumerate() {
        if !shows(fact, column) || !wanted[i] {
            continue;
        }
        let own_uses;
        let (list, same, own): (&[Use], bool, bool) = match shared.get(i) {
            Some(Some(found)) => (&found.uses, true, found.own),
            _ => {
                own_uses = uses_in(fact, s, column, ctx);
                let own = own_uses.iter().any(|u| u.verdict.is_some());
                (&own_uses, false, own)
            }
        };
        if list.is_empty() {
            continue;
        }
        let (verdict, why) = ctx.verdict_on(fact, column);
        if !own {
            // Every use takes the column's verdict: one group, and no finding where it works.
            seen.push((i, verdict, (!same).then(|| services_of(list))));
            if verdict == Verdict::Works {
                continue;
            }
            let copies = same && same_finding_everywhere(fact.key, remote);
            if copies && let Some((.., finding)) = made.findings.iter().find(|(at, v, r, w, _)| *at == i && *v == verdict && *r == remote && *w == why) {
                findings.push(finding.clone());
                continue;
            }
            let gist = match same {
                true => made.gists[i].get_or_insert_with(|| Rc::new(gist(c, fact.key, Uses::All(list)))).clone(),
                false => Rc::new(gist(c, fact.key, Uses::All(list))),
            };
            let one = finding(c, fact, verdict, &why, Uses::All(list), &gist, column);
            if copies {
                made.findings.push((i, verdict, remote, why.into_owned(), one.clone()));
            }
            findings.push(one);
            continue;
        }
        let mut groups: Vec<(Verdict, &str, Vec<&Use>)> = Vec::new();
        for u in list {
            let (v, w) = u.verdict.as_ref().map_or((verdict, &*why), |(v, w)| (*v, &**w));
            match groups.iter_mut().find(|(gv, gw, _)| *gv == v && *gw == w) {
                Some((_, _, members)) => members.push(u),
                None => groups.push((v, w, vec![u])),
            }
        }
        let worst = groups.iter().map(|(v, _, _)| *v).min().unwrap_or(Verdict::Works);
        seen.push((i, worst, (!same).then(|| services_of(list))));
        for (v, why, members) in groups.into_iter().filter(|(v, _, _)| *v != Verdict::Works) {
            let gist = gist(c, fact.key, Uses::Group(&members));
            findings.push(finding(c, fact, v, why, Uses::Group(&members), &gist, column));
        }
    }
    if !s.uncarried.is_empty() {
        let list = s.uncarried.join(", ");
        findings.push(Finding {
            key: "left-out",
            verdict: Verdict::Issue,
            services: Services::new(&c.names, Arc::from([(c.names.len() - 1) as u32])),
            title: format!("Move leaves out some of {}'s settings", s.name),
            detail: format!("Move recreates {} from its ports, environment, mounts, command, restart policy, limits, labels, health check and networks, so it leaves out {list}.", s.name),
            fix: format!("Set {list} again after the move, with Edit… on its page, if {} still needs {}.", s.name, agree(s.uncarried.len(), "it", "them")),
            snippet: None,
            fixes: Vec::new(),
            fix_title: None,
            duplicate: Vec::new(),
            images: Vec::new(),
        });
    }
    // Most serious first; one verdict keeps the table's order, which is the order they're made in.
    findings.sort_by_key(|f| f.verdict);
    let mut counts = Counts::default();
    for f in &findings {
        match f.verdict {
            Verdict::Blocker => counts.blockers += 1,
            Verdict::Issue => counts.issues += 1,
            Verdict::Unchecked => counts.unchecked += 1,
            Verdict::Note => counts.notes += 1,
            Verdict::Works => {}
        }
    }
    let status = if counts.blockers > 0 {
        Status::Blockers
    } else if counts.issues > 0 {
        Status::Issues
    } else if counts.unchecked > 0 {
        Status::Unchecked
    } else {
        Status::Ready
    };
    let remote = column.remote().map(|t| RemoteColumn {
        id: t.id.clone(),
        name: t.name.clone(),
        label: t.label.clone(),
        summary: t.facts.as_ref().map(HostFacts::summary),
    });
    let here = match column {
        Column::Engine(engine) => ctx.here_runs(engine),
        Column::Remote(_) => false,
    };
    (EngineReport { id: column.id(), engine: column.kind(), here, remote, status, counts, findings, caveat: caveat(column, ctx) }, seen)
}

/// A row of the table as each engine's report adds to it: the services that use the setting, in
/// the file's order, and each column's verdict, in `Report::columns`' order.
struct RowSoFar {
    services: Vec<u32>,
    /// Whether each of the check's names is in `services` already.
    named: Vec<bool>,
    verdicts: Vec<Verdict>,
}

/// Checks an app or container against every engine that runs Linux images, and each remote engine.
pub fn check(s: &Subject, ctx: &Context) -> Report {
    let started = Instant::now();
    let c = Check { s, ctx, names: names_of(s) };
    let mut here: Vec<EngineKind> = facts::ENGINES.to_vec();
    here.sort_by_key(|e| !ctx.here_runs(*e));
    // Each column, with its place in `order`, where a row keeps its verdict.
    let columns: Vec<(Column, usize)> = here
        .into_iter()
        .map(|engine| (Column::Engine(engine), facts::ENGINES.iter().position(|e| *e == engine).unwrap_or_default()))
        .chain(ctx.remotes.iter().enumerate().map(|(j, t)| (Column::Remote(t), facts::ENGINES.len() + j)))
        .collect();
    let order: Vec<String> = facts::ENGINES.iter().map(|e| kind_id(*e)).chain(ctx.remotes.iter().map(RemoteTarget::column)).collect();
    let mut reports = Vec::new();
    // A row for each fact some column found, by the fact's place in `FACTS`.
    let mut rows: Vec<Option<RowSoFar>> = (0..FACTS.len()).map(|_| None).collect();
    // Most uses are the same in every column, so they're found once, not once a column. Published
    // ports read the same on every remote engine too, unless one without an address opens on the
    // engine's host.
    let any = columns.first().map_or(Column::Engine(EngineKind::Docker), |(column, _)| *column);
    let addressed = s.workloads.iter().flat_map(|w| &w.ports).all(|p| p.0.is_some());
    let shared: Vec<Option<Shared>> = FACTS
        .iter()
        .map(|f| {
            let column = match (f.key, ctx.remotes.first()) {
                (Key::PortsOnHost, Some(t)) if addressed => Column::Remote(t),
                _ if same_in_every_column(f.key) => any,
                _ => return None,
            };
            let uses = uses_in(f, s, column, ctx);
            Some(Shared { own: uses.iter().any(|u| u.verdict.is_some()), services: services_of(&uses).into(), uses })
        })
        .collect();
    let wanted: Vec<bool> = FACTS.iter().zip(&shared).map(|(f, found)| found.is_some() || s.workloads.iter().any(|w| may_use(f.key, w))).collect();
    let mut made = Made { gists: (0..FACTS.len()).map(|_| None).collect(), findings: Vec::new() };
    for (column, at) in columns {
        let (report, seen) = engine_report(&c, column, &shared, &wanted, &mut made);
        for (i, verdict, services) in seen {
            let row = rows[i].get_or_insert_with(|| {
                let services = shared[i].as_ref().map(|found| found.services.to_vec()).unwrap_or_default();
                let mut named = vec![false; c.names.len()];
                for &svc in &services {
                    named[svc as usize] = true;
                }
                RowSoFar { services, named, verdicts: vec![Verdict::Works; order.len()] }
            });
            row.verdicts[at] = verdict;
            for svc in services.into_iter().flatten() {
                if !row.named[svc as usize] {
                    row.named[svc as usize] = true;
                    row.services.push(svc);
                }
            }
        }
        reports.push(report);
    }
    let rows = rows
        .into_iter()
        .enumerate()
        .filter_map(|(i, r)| {
            r.map(|r| Row {
                key: FACTS[i].key.id(),
                setting: FACTS[i].setting.replace('`', ""),
                services: Services::new(&c.names, r.services.into()),
                verdicts: r.verdicts,
            })
        })
        .collect();
    Report {
        kind: s.kind,
        name: s.name.clone(),
        file: s.file.clone(),
        engines: reports,
        columns: order,
        rows,
        checked: FACTS.len(),
        took_us: started.elapsed().as_micros() as u64,
    }
}

/// Checks a compose project the caller already loaded.
pub fn project(project: &Project, ctx: &Context) -> Report {
    check(&subject::from_project(project), ctx)
}

/// Reads an app's compose file leniently, as preflight does, and checks it.
pub fn app(file: &Path, ctx: &Context) -> EngineResult<Report> {
    if !crate::mounts::may_touch(&file.to_string_lossy()) {
        return Err(EngineError::InvalidInput("Quayside doesn't open compose files on network shares.".into()));
    }
    let (project, _) = compose::load_lenient(file)?;
    Ok(self::project(&project, ctx))
}

/// Checks a container from its `inspect`, for running it elsewhere as it is (`moving` false), or
/// for Move, which recreates it without some settings.
pub fn container(inspect: &Value, ctx: &Context, moving: bool) -> Report {
    let inspect = match inspect {
        Value::Array(items) if items.len() == 1 => &items[0],
        other => other,
    };
    check(&if moving { subject::moving(inspect) } else { subject::container(inspect) }, ctx)
}

/// A report as agents and scripts read it (`get_portability`, `quayside check --json`): each
/// engine's status and findings, without the table or the fixes' ids. `only` is one column's id.
pub fn brief(report: &Report, only: Option<&str>) -> Value {
    let engines: Vec<Value> = report
        .engines
        .iter()
        .filter(|e| only.is_none_or(|id| id == e.id))
        .map(|e| {
            let findings: Vec<Value> = e
                .findings
                .iter()
                .map(|f| {
                    let mut one = serde_json::json!({ "verdict": f.verdict, "title": f.title, "detail": f.detail, "fix": f.fix });
                    if let Some(snippet) = &f.snippet {
                        one["snippet"] = snippet.clone().into();
                    }
                    one
                })
                .collect();
            let name = e.remote.as_ref().map_or_else(|| e.engine.display_name().to_string(), |r| r.name.clone());
            let mut one = serde_json::json!({ "engine": e.engine, "name": name, "here": e.here, "status": e.status, "counts": e.counts, "findings": findings });
            if let Some(remote) = &e.remote {
                one["remote"] = serde_json::json!({ "name": remote.name, "host": remote.label });
            }
            if let Some(caveat) = &e.caveat {
                one["caveat"] = caveat.clone().into();
            }
            one
        })
        .collect();
    let mut out = serde_json::json!({ "kind": report.kind, "name": report.name, "engines": engines });
    if let Some(file) = &report.file {
        out["file"] = file.clone().into();
    }
    out
}

/// The column an engine's word names: an engine's id (`docker`), or a remote engine's name or id,
/// in any case. Windows containers run Windows images only, so they have none.
pub fn column_named(word: &str, remotes: &[RemoteEngine]) -> Result<String, String> {
    let word = word.trim();
    if let Some(kind) = EngineKind::ALL.into_iter().find(|k| kind_id(*k).eq_ignore_ascii_case(word)) {
        return match kind {
            EngineKind::WindowsContainers => Err("Portability compares the engines that run Linux images. Windows containers run Windows images only.".into()),
            kind => Ok(kind_id(kind)),
        };
    }
    match remotes.iter().find(|e| e.name.eq_ignore_ascii_case(word) || e.id == word) {
        Some(remote) => Ok(format!("remote:{}", remote.id)),
        None => {
            let shown: String = word.chars().filter(|c| !c.is_control()).take(40).collect();
            let names: Vec<&str> = remotes.iter().map(|e| e.name.as_str()).collect();
            Err(if names.is_empty() {
                format!("{shown} isn't an engine. Use wslc, docker, podman or apple.")
            } else {
                format!("{shown} isn't an engine. Use wslc, docker, podman or apple, or a remote engine: {}.", names.join(", "))
            })
        }
    }
}

// ───────────── Commands ─────────────

/// Checks an app's compose file against every engine and each remote engine. Reads the file only;
/// it asks no engine.
#[crate::telemetry::command]
pub fn app_portability(file: String, detected: Option<Vec<Detected>>) -> EngineResult<Report> {
    app(Path::new(&file), &Context::everywhere(&detected.unwrap_or_default()))
}

/// A container's Portability tab: its `inspect`, checked against every engine and each remote
/// engine, as it is. One engine call, made when the tab opens.
#[crate::telemetry::command]
pub async fn container_portability(state: State<'_, AppState>, engine: EngineKind, id: String, detected: Option<Vec<Detected>>) -> EngineResult<Report> {
    let id = crate::engine::cli::operand(&id, "container")?;
    let backend = state.backend_for(engine)?;
    let inspect = backend.inspect(ObjectType::Container, &id).await?;
    let ctx = Context::everywhere(&detected.unwrap_or_default());
    Ok(container(&inspect, &ctx, false))
}
