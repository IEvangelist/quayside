//! Will this app run on that engine? Quayside checks an app's compose file, or a container's
//! settings, against what each engine does with them (`facts::FACTS`): settings an engine refuses,
//! restart policies, health checks, devices, privileged mode, network modes, port addresses, build
//! secrets and platforms, volume drivers, GPUs, the Docker socket that Testcontainers and others
//! mount, and Windows paths. Each finding has a verdict, what it means and what to change, and some
//! come with a fix Quayside can make to the compose file as a text edit (`fix`).
//!
//! The check reads only the parsed project (or a container's `inspect`, which the caller already
//! has) and the capabilities detection found, so it makes no engine calls; a 200-service app takes
//! about 2 ms in a release build (`portability/check_200_services` in the benches).

pub mod facts;
pub mod fix;
pub mod subject;

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Instant,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::{
    compose::{self, Project},
    error::{EngineError, EngineResult},
    gpus::Gpus,
    model::{EngineKind, Support},
};
use facts::{FACTS, Fact, Key, Os, Verdict, engine_os};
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
    pub services: Vec<String>,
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
    pub engine: EngineKind,
    /// Whether this computer can run the engine.
    pub here: bool,
    pub status: Status,
    pub counts: Counts,
    /// Most serious first.
    pub findings: Vec<Finding>,
    /// What holds for everything on this engine, such as where its facts come from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
}

/// One setting the subject uses, with each engine's verdict on it, in `facts::ENGINES`' order.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: &'static str,
    pub setting: String,
    pub services: Vec<String>,
    pub verdicts: Vec<Verdict>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub kind: SubjectKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Every engine Quayside supports, those this computer runs first.
    pub engines: Vec<EngineReport>,
    pub rows: Vec<Row>,
    /// How many settings each check looks at.
    pub checked: usize,
    pub took_us: u64,
}

impl Report {
    pub fn engine(&self, engine: EngineKind) -> Option<&EngineReport> {
        self.engines.iter().find(|e| e.engine == engine)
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

/// What the checks know about this computer and its engines, besides the facts.
#[derive(Clone)]
pub struct Context {
    pub os: Os,
    /// This computer's processor, in OCI terms (`amd64`, `arm64`).
    pub arch: &'static str,
    pub wslc_restart: RestartFallback,
    /// For engines detection found: capability -> `None` when available, or why it isn't.
    pub detected: HashMap<EngineKind, HashMap<&'static str, Option<String>>>,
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

impl Context {
    pub fn here() -> Context {
        Context { os: Os::here(), arch: oci_arch(std::env::consts::ARCH), wslc_restart: crate::engine::restart_fallback_here, detected: HashMap::new() }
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

    /// A fact's verdict on an engine, after what detection found.
    pub fn cell(&self, fact: &Fact, engine: EngineKind) -> (Verdict, String) {
        let (verdict, why) = fact.cell(engine).on(engine_os(engine, self.os));
        if let Some((feature, refused)) = fact.capability
            && let Some(found) = self.detected.get(&engine).and_then(|caps| caps.get(feature))
        {
            return match found {
                Some(reason) => (refused, reason.clone()),
                None if verdict == Verdict::Unchecked => (Verdict::Works, "Detection says this engine applies them.".into()),
                None => (verdict, why.into()),
            };
        }
        (verdict, why.into())
    }
}

// ───────────── Checking ─────────────

/// Where one fact touches the subject: a service (or a volume) and what it asks for, with a
/// verdict of its own when the engine's general one doesn't fit, and a fix's id when there is one.
struct Use {
    service: String,
    what: String,
    verdict: Option<(Verdict, String)>,
    fix: Option<String>,
}

impl Use {
    fn new(service: &str, what: impl Into<String>) -> Use {
        Use { service: service.to_string(), what: what.into(), verdict: None, fix: None }
    }
}

/// `web`, `web and api`, `web, api and db`.
pub fn who(names: &[String]) -> String {
    match names {
        [] => "The app".into(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn agree<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

/// The processor a `platform` asks for, or the whole platform when it isn't Linux.
fn arch_of(platform: &str) -> String {
    let mut parts = platform.trim().split('/');
    match (parts.next(), parts.next()) {
        (Some("linux"), Some(arch)) => oci_arch(arch).to_string(),
        _ => platform.to_string(),
    }
}

fn is_socket(path: &str) -> bool {
    let p = path.replace('\\', "/");
    p.ends_with("/docker.sock") || p == "/var/run/docker.sock" || p == "/run/docker.sock"
}

/// Each place a fact touches the subject on one engine.
fn uses(key: Key, s: &Subject, engine: EngineKind, ctx: &Context) -> Vec<Use> {
    let mut out = Vec::new();
    for w in &s.workloads {
        let name = w.name.as_str();
        match key {
            Key::Privileged if w.privileged => out.push(Use::new(name, "privileged: true")),
            Key::Init if w.init => out.push(Use::new(name, "init: true")),
            Key::ReadOnly if w.read_only => out.push(Use::new(name, "read_only: true")),
            Key::SecurityOpt if !w.security_opt.is_empty() => out.push(Use::new(name, format!("security_opt: {}", w.security_opt.join(", ")))),
            Key::Sysctls if !w.sysctls.is_empty() => out.push(Use::new(name, format!("sysctls: {}", w.sysctls.join(", ")))),
            Key::Sysctls if w.sysctls_unread && facts::fact(Key::Sysctls).cell(engine).on(engine_os(engine, ctx.os)).0 != Verdict::Works => {
                let mut u = Use::new(name, "");
                u.verdict = Some((Verdict::Unchecked, "Podman doesn't report a container's kernel parameters, so whether it sets any isn't checked.".into()));
                out.push(u);
            }
            Key::Devices if !w.devices.is_empty() => out.push(Use::new(name, w.devices.join(", "))),
            Key::PrivilegedHook if w.privileged_hook => out.push(Use::new(name, "")),
            Key::Restart => {
                if let Some(policy) = &w.restart {
                    let mut u = Use::new(name, format!("restart: {policy}"));
                    if engine == EngineKind::Wslc {
                        u.verdict = (ctx.wslc_restart)(policy).map(|(_, note)| (Verdict::Issue, note));
                    }
                    out.push(u);
                }
            }
            Key::Healthcheck if w.healthcheck => out.push(Use::new(name, "")),
            Key::HealthGate if !w.waits_healthy.is_empty() => {
                let mut waited = w.waits_healthy.clone();
                waited.sort();
                out.push(Use::new(name, who(&waited)));
            }
            Key::NetworkHost if w.network_mode.as_deref() == Some("host") => out.push(Use::new(name, "network_mode: host")),
            Key::NetworkNone if w.network_mode.as_deref() == Some("none") => out.push(Use::new(name, "network_mode: none")),
            Key::NetworkShared => {
                if let Some(mode) = w.network_mode.as_deref().filter(|m| m.starts_with("service:") || m.starts_with("container:")) {
                    out.push(Use::new(name, format!("network_mode: {mode}")));
                }
            }
            Key::Hostname => {
                if let Some(host) = &w.hostname {
                    out.push(Use::new(name, format!("hostname: {host}")));
                } else if w.hostname_unread && facts::fact(Key::Hostname).cell(engine).on(engine_os(engine, ctx.os)).0 != Verdict::Works {
                    let mut u = Use::new(name, "");
                    u.verdict = Some((
                        Verdict::Unchecked,
                        "Its details don't include a host name (WSL Containers doesn't report one), so whether it sets one isn't checked.".into(),
                    ));
                    out.push(u);
                }
            }
            Key::AnonymousVolume if !w.anonymous.is_empty() => out.push(Use::new(name, w.anonymous.join(", "))),
            Key::DockerSocket if w.binds.iter().any(|(source, target)| is_socket(source) || is_socket(target)) => {
                out.push(Use::new(name, "/var/run/docker.sock"))
            }
            Key::WindowsPath => {
                for (n, (raw, _, inside)) in w.windows_binds.iter().enumerate() {
                    let mut u = Use::new(name, raw.clone());
                    u.fix = inside.then(|| format!("relative:{name}:{n}"));
                    out.push(u);
                }
            }
            Key::PortDefault if !w.open_ports.is_empty() => {
                let ports: Vec<String> = w.open_ports.iter().map(|(host, container, _)| host.unwrap_or(*container).to_string()).collect();
                let mut u = Use::new(name, ports.join(", "));
                u.fix = s.file.as_ref().map(|_| format!("loopback:{name}"));
                out.push(u);
            }
            Key::Platform => {
                if let Some(platform) = w.platform.as_deref().filter(|p| arch_of(p) != ctx.native(engine)) {
                    out.push(Use::new(name, format!("platform: {platform}")));
                }
            }
            Key::BuildSecrets if !w.build_secrets.is_empty() => out.push(Use::new(name, w.build_secrets.join(", "))),
            Key::BuildPlatforms => {
                let native = format!("linux/{}", ctx.native(engine));
                if w.build_platforms.iter().any(|p| p.trim() != native) {
                    out.push(Use::new(name, w.build_platforms.join(", ")));
                }
            }
            Key::GpuDevices if matches!(w.gpus, Gpus::Devices(_)) => out.push(Use::new(name, "")),
            Key::Gpus if matches!(w.gpus, Gpus::All | Gpus::Count(_)) => out.push(Use::new(name, "")),
            Key::Limits if w.limits => out.push(Use::new(name, "")),
            Key::FractionalCpus => {
                if let Some(cpus) = w.cpus.filter(|c| c.fract() > f64::EPSILON) {
                    out.push(Use::new(name, format!("cpus: {cpus}")));
                }
            }
            Key::ExtraHosts if w.extra_hosts => out.push(Use::new(name, "")),
            Key::Files if w.files => out.push(Use::new(name, "")),
            _ => {}
        }
    }
    match key {
        Key::VolumeDriver => {
            for v in &s.volume_drivers {
                let what = match (&v.driver, v.options.is_empty()) {
                    (Some(d), true) => format!("driver: {d}"),
                    (Some(d), false) => format!("driver: {d} with driver_opts"),
                    (None, _) => "driver_opts".to_string(),
                };
                out.push(Use::new(&v.key, what));
            }
        }
        Key::Names if s.kind == SubjectKind::App => {
            let mut members: HashMap<&str, Vec<&str>> = HashMap::new();
            for w in &s.workloads {
                for n in &w.networks {
                    members.entry(n.as_str()).or_default().push(w.name.as_str());
                }
            }
            let shared: HashSet<&str> = members.into_values().filter(|m| m.len() > 1).flatten().collect();
            for w in s.workloads.iter().filter(|w| shared.contains(w.name.as_str())) {
                out.push(Use::new(&w.name, ""));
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
    let names: Vec<&str> = facts::ENGINES.iter().filter(|e| ctx.cell(fact, **e).0 == Verdict::Works).map(|e| e.display_name()).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// What one use says about itself, ahead of the engine's sentence.
/// What the services that ask for the same thing say about it, ahead of the engine's sentence.
fn said(key: Key, svcs: &[String], what: &str) -> Option<String> {
    if what.is_empty() {
        return None;
    }
    let (who, n) = (who(svcs), svcs.len());
    Some(match key {
        Key::SecurityOpt | Key::Sysctls | Key::Restart | Key::Hostname | Key::NetworkShared | Key::Platform | Key::FractionalCpus => {
            format!("{who} {} {what}.", agree(n, "sets", "set"))
        }
        Key::Devices => format!("{who} {} in {what}.", agree(n, "passes", "pass")),
        Key::HealthGate => format!("{who} {} for {what} to be healthy.", agree(n, "waits", "wait")),
        Key::AnonymousVolume => format!("{who} {} {what} in one.", agree(n, "keeps", "keep")),
        Key::DockerSocket | Key::WindowsPath => format!("{who} {} {what}.", agree(n, "mounts", "mount")),
        Key::PortDefault => format!("{who} {} {what}.", agree(n, "publishes", "publish")),
        Key::BuildSecrets => format!("{who} {} with {what}.", agree(n, "builds", "build")),
        Key::BuildPlatforms => format!("{who} {} for {what}.", agree(n, "builds", "build")),
        Key::VolumeDriver if n == 1 => format!("The {who} volume sets {what}."),
        Key::VolumeDriver => format!("The {who} volumes set {what}."),
        _ => return None,
    })
}

fn finding(key: Key, verdict: Verdict, why: &str, list: &[&Use], engine: EngineKind, s: &Subject, ctx: &Context) -> Finding {
    let mut services: Vec<String> = list.iter().map(|u| u.service.clone()).collect();
    services.dedup();
    let n = services.len();
    let who = who(&services);
    let unit = if s.kind == SubjectKind::App { "the app" } else { "it" };
    let alternatives = alternatives(facts::fact(key), ctx);
    let or_elsewhere = if alternatives.is_empty() { String::new() } else { format!(", or run {unit} on {alternatives}") };
    let blocker = verdict == Verdict::Blocker;
    let first = list.first().map(|u| u.what.clone()).unwrap_or_default();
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
            if blocker { format!("Remove the devices{or_elsewhere}.") } else { "Make sure each device exists where the engine runs.".into() },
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
            let named: HashSet<&str> = services.iter().map(String::as_str).collect();
            let mut waited: Vec<String> = s.workloads.iter().filter(|w| named.contains(w.name.as_str())).flat_map(|w| w.waits_healthy.clone()).collect();
            waited.sort();
            waited.dedup();
            snippet = Some(format!("depends_on:\n{}", waited.iter().map(|d| format!("  {d}:\n    condition: service_started")).collect::<Vec<_>>().join("\n")));
            (
                format!("{who} {} for {} to be healthy", agree(n, "waits", "wait"), self::who(&waited)),
                format!("Have {who} wait for {} to start instead{or_elsewhere}.", self::who(&waited)),
            )
        }
        Key::NetworkHost => (
            format!("{who} {} the host network", agree(n, "uses", "use")),
            if blocker { format!("Publish the ports {who} {} instead{or_elsewhere}.", agree(n, "needs", "need")) } else { format!("Publish the ports {who} {} instead, so they open on this computer.", agree(n, "needs", "need")) },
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
            match (engine, verdict) {
                (EngineKind::Wslc, _) => "Start it with docker compose through Quayside's Docker API (Settings > Docker API), which mounts the Docker socket inside WSL Containers' VM instead, or run it on Docker Engine.".into(),
                (_, Verdict::Issue) => format!("Make sure {who} {} DOCKER_HOST; Testcontainers and the docker CLI do.", agree(n, "reads", "read")),
                _ => format!("Check that {who} {} Docker's API once {} running.", agree(n, "reaches", "reach"), agree(n, "it's", "they're")),
            },
        ),
        Key::WindowsPath => (
            format!("{who} {} a Windows folder", agree(n, "mounts", "mount")),
            if list.iter().any(|u| u.fix.is_some()) {
                "Write the path relative to the compose file, like ./data, which works on every engine.".into()
            } else {
                "Use a named volume, or a path relative to the compose file, like ./data.".into()
            },
        ),
        Key::PortDefault => {
            let ports: Vec<String> = list.iter().flat_map(|u| u.what.split(", ").map(str::to_string)).collect();
            let first_port = services.first().and_then(|first| s.workloads.iter().find(|w| &w.name == first)).and_then(|w| w.open_ports.first());
            snippet = first_port.map(|(h, c, _)| format!("ports:\n  - \"127.0.0.1:{}:{c}\"", h.unwrap_or(*c)));
            let m = ports.len();
            (
                format!("{who} {} ports without an address", agree(n, "publishes", "publish")),
                format!("Publish {} {} on 127.0.0.1, so {} on this computer only, on every engine.", agree(m, "port", "ports"), self::who(&ports), agree(m, "it opens", "they open")),
            )
        }
        Key::Platform => (
            format!("{who} {} {first}", agree(n, "asks", "ask")),
            if blocker { "Remove platform: to run the image for this processor, which most images include.".into() } else { "Check that the engine emulates it, or remove platform: to run the image for its own processor.".into() },
        ),
        Key::BuildSecrets => (
            format!("{who} {} with secrets", agree(n, "builds", "build")),
            if matches!(crate::engine::build::secrets_support(engine), Support::Available) {
                format!("Build {who} in Builds with {} secrets first; starting the app then uses the image it finds.", agree(n, "its", "their"))
            } else {
                format!("Build {who} on an engine that takes build secrets, such as WSL Containers or Docker Engine.")
            },
        ),
        Key::BuildPlatforms => (format!("{who} {} for {first}", agree(n, "builds", "build")), "Build the other platforms in Builds, on an engine that builds for them.".into()),
        Key::VolumeDriver => {
            snippet = Some(format!("volumes:\n  {}:\n    external: true", services.first().cloned().unwrap_or_default()));
            (
                format!("{} {} a volume driver", if n == 1 { format!("The {who} volume") } else { format!("The {who} volumes") }, agree(n, "uses", "use")),
                "Create the volume with its driver yourself, then mark it external: true so Quayside uses it as it is.".into(),
            )
        }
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
    // Services that ask for the same thing say so in one sentence. A list runs in the file's
    // order, so a service that asks twice does so in a row.
    let mut asked: Vec<(&str, Vec<String>)> = Vec::new();
    for u in list {
        match asked.iter_mut().find(|(what, _)| *what == u.what) {
            Some((_, svcs)) if svcs.last() != Some(&u.service) => svcs.push(u.service.clone()),
            Some(_) => {}
            None => asked.push((&u.what, vec![u.service.clone()])),
        }
    }
    let lead: Vec<String> = asked.iter().filter_map(|(what, svcs)| said(key, svcs, what)).collect();
    let detail = match key {
        Key::Names => format!("{who} reach each other by service name. {why}"),
        _ if lead.is_empty() => why.to_string(),
        _ => format!("{} {why}", lead.join(" ")),
    };
    let fixes: Vec<String> = if s.file.is_none() {
        Vec::new()
    } else {
        match key {
            Key::WindowsPath if blocker => list.iter().filter_map(|u| u.fix.clone()).collect(),
            Key::PortDefault => list.iter().filter_map(|u| u.fix.clone()).collect(),
            _ if blocker => services.iter().filter_map(|svc| removal(key, svc)).collect(),
            _ => Vec::new(),
        }
    };
    let fix_title = (!fixes.is_empty()).then(|| match key {
        Key::WindowsPath => format!("Write {} relative to the compose file", agree(fixes.len(), "the path", "the paths")),
        Key::PortDefault if n == 1 => format!("Publish {who}'s ports on 127.0.0.1"),
        Key::PortDefault => format!("Publish the ports of {who} on 127.0.0.1"),
        _ => format!("Remove {} from {who}", first_setting(key, &first)),
    });
    Finding { key: key.id(), verdict, services, title, detail, fix, snippet, fixes, fix_title }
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

fn caveat(engine: EngineKind, ctx: &Context) -> Option<String> {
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

fn engine_report(s: &Subject, engine: EngineKind, ctx: &Context) -> (EngineReport, Vec<(Key, Verdict, Vec<String>)>) {
    let mut findings = Vec::new();
    let mut seen = Vec::new();
    for fact in FACTS {
        let list = uses(fact.key, s, engine, ctx);
        if list.is_empty() {
            continue;
        }
        let (verdict, why) = ctx.cell(fact, engine);
        let mut groups: Vec<(Verdict, &str, Vec<&Use>)> = Vec::new();
        for u in &list {
            let (v, w) = u.verdict.as_ref().map_or((verdict, why.as_str()), |(v, w)| (*v, w.as_str()));
            match groups.iter_mut().find(|(gv, gw, _)| *gv == v && *gw == w) {
                Some((_, _, members)) => members.push(u),
                None => groups.push((v, w, vec![u])),
            }
        }
        let worst = groups.iter().map(|(v, _, _)| *v).min().unwrap_or(Verdict::Works);
        let mut services: Vec<String> = list.iter().map(|u| u.service.clone()).collect();
        services.dedup();
        seen.push((fact.key, worst, services));
        for (v, why, members) in groups.into_iter().filter(|(v, _, _)| *v != Verdict::Works) {
            findings.push(finding(fact.key, v, why, &members, engine, s, ctx));
        }
    }
    if !s.uncarried.is_empty() {
        let list = s.uncarried.join(", ");
        findings.push(Finding {
            key: "left-out",
            verdict: Verdict::Issue,
            services: vec![s.name.clone()],
            title: format!("Move leaves out some of {}'s settings", s.name),
            detail: format!("Move recreates {} from its ports, environment, mounts, command, restart policy, limits, labels, health check and networks, so it leaves out {list}.", s.name),
            fix: format!("Set {list} again after the move, with Edit… on its page, if {} still needs {}.", s.name, agree(s.uncarried.len(), "it", "them")),
            snippet: None,
            fixes: Vec::new(),
            fix_title: None,
        });
    }
    // Most serious first; one verdict keeps the table's order.
    let order = |key: &str| FACTS.iter().position(|f| f.key.id() == key).unwrap_or(FACTS.len());
    findings.sort_by(|a, b| a.verdict.cmp(&b.verdict).then_with(|| order(a.key).cmp(&order(b.key))));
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
    (EngineReport { engine, here: ctx.here_runs(engine), status, counts, findings, caveat: caveat(engine, ctx) }, seen)
}

/// A row of the table as each engine's report adds to it: the services that use the setting, in
/// the file's order, and each engine's verdict.
struct RowSoFar {
    key: Key,
    services: Vec<String>,
    named: HashSet<String>,
    verdicts: HashMap<EngineKind, Verdict>,
}

/// Checks an app or container against every engine that runs Linux images.
pub fn check(s: &Subject, ctx: &Context) -> Report {
    let started = Instant::now();
    let mut engines: Vec<EngineKind> = facts::ENGINES.to_vec();
    engines.sort_by_key(|e| !ctx.here_runs(*e));
    let mut reports = Vec::new();
    let mut rows: Vec<RowSoFar> = Vec::new();
    for engine in engines {
        let (report, seen) = engine_report(s, engine, ctx);
        for (key, verdict, services) in seen {
            match rows.iter_mut().find(|r| r.key == key) {
                Some(row) => {
                    row.verdicts.insert(engine, verdict);
                    for svc in services {
                        if !row.named.contains(svc.as_str()) {
                            row.named.insert(svc.clone());
                            row.services.push(svc);
                        }
                    }
                }
                None => rows.push(RowSoFar { key, named: services.iter().cloned().collect(), services, verdicts: HashMap::from([(engine, verdict)]) }),
            }
        }
        reports.push(report);
    }
    rows.sort_by_key(|r| FACTS.iter().position(|f| f.key == r.key));
    let rows = rows
        .into_iter()
        .map(|r| Row {
            key: r.key.id(),
            setting: facts::fact(r.key).setting.replace('`', ""),
            services: r.services,
            verdicts: facts::ENGINES.iter().map(|e| r.verdicts.get(e).copied().unwrap_or(Verdict::Works)).collect(),
        })
        .collect();
    Report {
        kind: s.kind,
        name: s.name.clone(),
        file: s.file.clone(),
        engines: reports,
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
/// engine's status and findings, without the table or the fixes' ids.
pub fn brief(report: &Report, engine: Option<EngineKind>) -> Value {
    let engines: Vec<Value> = report
        .engines
        .iter()
        .filter(|e| engine.is_none_or(|k| k == e.engine))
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
            let mut one = serde_json::json!({ "engine": e.engine, "name": e.engine.display_name(), "here": e.here, "status": e.status, "counts": e.counts, "findings": findings });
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

// ───────────── Commands ─────────────

/// Checks an app's compose file against every engine. Reads the file only; it asks no engine.
#[crate::telemetry::command]
pub fn app_portability(file: String, detected: Option<Vec<Detected>>) -> EngineResult<Report> {
    let ctx = Context::here().with_detected(&detected.unwrap_or_default());
    app(Path::new(&file), &ctx)
}
