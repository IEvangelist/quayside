//! Preflight: what will stop an app from starting, or make it misbehave, found from its compose file
//! and the engine before anything runs. Findings use network diagnostics' shape (severity, what it
//! means, a concrete fix and a snippet), and every check is a pure function over gathered facts.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::{
    appmodel::{Role, roles},
    engine::{
        Backend, QUERY_TIMEOUT, cli,
        compose::{self, Issue, MountKind, Project, Service},
        error::EngineResult,
        gpus::{GpuDriver, Gpus},
        model::{ContainerState, EngineKind},
    },
    host::gpu::engines::{EngineGpus, GpuApi},
    netdiag::{
        facts::ImagePorts,
        findings::{Finding, Severity, cli_name},
        image_key,
    },
    state::AppState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PathFacts {
    pub exists: bool,
    pub is_dir: bool,
    /// A folder with nothing in it.
    pub empty: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImageFacts {
    pub arch: Option<String>,
    /// The image defines its own HEALTHCHECK.
    pub healthcheck: bool,
    /// Ports the image declares with `EXPOSE`.
    pub ports: ImagePorts,
}

/// What preflight knows about this PC and the engine, gathered once so the checks stay pure.
#[derive(Debug, Clone)]
pub struct Facts {
    pub engine: EngineKind,
    /// The architecture the engine runs, in OCI terms (`amd64`, `arm64`).
    pub engine_arch: String,
    /// Bind sources on this PC; paths that only exist inside the engine aren't here.
    pub paths: HashMap<String, PathFacts>,
    /// Host ports already taken, with the container holding each when it's on the engine.
    pub ports_in_use: BTreeMap<u16, Option<String>>,
    /// The program holding a taken port that no container holds, such as `node.exe (PID 4120)`.
    pub holders: BTreeMap<u16, String>,
    /// The port ranges Windows reserved (empty elsewhere).
    pub reserved: Vec<crate::endpoints::reserved::Range>,
    /// Images that are already on the engine, by the reference the service runs.
    pub images: HashMap<String, ImageFacts>,
    /// Networks and volumes on the engine, when they could be listed.
    pub networks: Option<BTreeSet<String>>,
    pub volumes: Option<BTreeSet<String>>,
    /// What the engine can do with this computer's GPUs, read only when a service asks for one.
    pub gpus: Option<EngineGpus>,
    /// Local models is on in Labs, read only when the app declares models.
    pub models_on: bool,
    /// Docker Model Runner, when it's running on the engine and the app declares models.
    pub model_runner: Option<crate::models::runner::Status>,
}

impl Facts {
    pub fn new(engine: EngineKind) -> Self {
        Facts {
            engine,
            engine_arch: oci_arch(std::env::consts::ARCH).to_string(),
            paths: HashMap::new(),
            ports_in_use: BTreeMap::new(),
            holders: BTreeMap::new(),
            reserved: Vec::new(),
            images: HashMap::new(),
            networks: None,
            volumes: None,
            gpus: None,
            models_on: false,
            model_runner: None,
        }
    }
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Preflight {
    /// Most serious first. Problems stop the app from starting as written.
    pub findings: Vec<Finding>,
    pub checked_ms: u64,
}

fn oci_arch(arch: &str) -> &str {
    match arch {
        "x86_64" | "x86-64" | "x64" => "amd64",
        "aarch64" | "arm64/v8" => "arm64",
        other => other,
    }
}

fn finding(kind: &'static str, key: &str, severity: Severity, services: &[&str], title: String) -> Finding {
    Finding {
        id: format!("preflight:{kind}:{key}"),
        kind,
        severity,
        containers: services.iter().map(|s| s.to_string()).collect(),
        title,
        detail: String::new(),
        fix: String::new(),
        snippet: None,
    }
}

trait Explain {
    fn explain(self, detail: String, fix: String, snippet: Option<String>) -> Finding;
}

impl Explain for Finding {
    fn explain(mut self, detail: String, fix: String, snippet: Option<String>) -> Finding {
        self.detail = detail;
        self.fix = fix;
        self.snippet = snippet;
        self
    }
}

/// A path as the compose file would write it: `./data` under the project folder, absolute otherwise.
fn shown(project: &Project, path: &str) -> String {
    match Path::new(path).strip_prefix(&project.dir) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!("./{}", rel.to_string_lossy().replace('\\', "/")),
        Ok(_) => ".".into(),
        Err(_) => path.to_string(),
    }
}

/// `nginx.conf`, `app.json`: a last segment with a short extension. Dotfolders like `.config` don't count.
pub fn looks_like_file(path: &str) -> bool {
    let last = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    match last.rsplit_once('.') {
        Some((stem, ext)) => !stem.is_empty() && (1..=8).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && !ext.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

pub fn is_windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')) || path.starts_with(r"\\")
}

/// The OS whose folders a bind crosses into the engine's Linux VM from: Windows with WSL-based
/// engines, and macOS, where every engine runs in a VM. Linux engines read the host's folders directly.
const HOST_OS: &str = if cfg!(target_os = "macos") { "macOS" } else { "Windows" };

/// Whether a bind source sits on the host outside the engine's VM.
fn crosses_into_vm(src: &str) -> bool {
    if cfg!(target_os = "macos") { src.starts_with('/') } else { is_windows_path(src) }
}

/// Folders that see heavy I/O: dependency trees, build output and database files.
const HEAVY: &[&str] = &["node_modules", ".venv", "venv", "vendor", ".gradle", ".m2", ".next", "/var/lib/postgresql/data", "/var/lib/mysql", "/data/db"];

fn heavy(target: &str) -> bool {
    let t = target.trim_end_matches('/');
    HEAVY.iter().any(|h| if h.starts_with('/') { t == *h } else { t.ends_with(&format!("/{h}")) })
}

fn who(services: &[&str]) -> String {
    match services {
        [] => "The compose file".into(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Every check, most serious first.
pub fn check(project: &Project, issues: &[Issue], facts: &Facts) -> Vec<Finding> {
    let mut out = Vec::new();
    variables(issues, &mut out);
    parse_issues(project, issues, &mut out);
    binds(project, facts, &mut out);
    ports(project, facts, &mut out);
    health_gates(project, facts, &mut out);
    platforms(project, facts, &mut out);
    options(project, facts, &mut out);
    gpus(project, facts, &mut out);
    models(project, facts, &mut out);
    externals(project, facts, &mut out);
    network(project, facts, &mut out);
    out.sort_by(|a, b| a.severity.cmp(&b.severity).then_with(|| a.title.cmp(&b.title)));
    out
}

/// Network diagnostics' static checks, run against the file: settings that point at localhost,
/// names a service can't reach, port mismatches and Traefik labels.
fn network(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let ports: HashMap<String, ImagePorts> = facts.images.iter().map(|(r, i)| (r.clone(), i.ports.clone())).collect();
    out.extend(crate::netdiag::compose::check(facts.engine, project, &ports));
}

/// The file itself can't be read, so nothing else can be checked.
pub fn unreadable(message: &str) -> Finding {
    finding("unreadable", "file", Severity::Problem, &[], "Quayside can't read the compose file".into()).explain(
        message.to_string(),
        "Fix the file, then check again.".into(),
        None,
    )
}

fn variables(issues: &[Issue], out: &mut Vec<Finding>) {
    let mut required: BTreeMap<&str, (Vec<&str>, &str)> = BTreeMap::new();
    let mut unset: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for issue in issues {
        match issue {
            Issue::RequiredVariable { name, message, service } => {
                let entry = required.entry(name).or_insert((Vec::new(), message));
                entry.0.extend(service.as_deref());
            }
            Issue::UnsetVariable { name, service } => unset.entry(name).or_default().extend(service.as_deref()),
            _ => {}
        }
    }
    for (name, (mut services, message)) in required {
        services.dedup();
        let said = if message.is_empty() { String::new() } else { format!(" (“{message}”)") };
        out.push(finding("missing-variable", name, Severity::Problem, &services, format!("{name} isn't set")).explain(
            format!("{} requires it{said}. Without a value, the app can't start.", who(&services)),
            "Add it to the .env file beside the compose file, or set it in Windows and reopen Quayside.".into(),
            Some(format!("{name}=")),
        ));
    }
    for (name, mut services) in unset.into_iter().filter(|(n, _)| !issues.iter().any(|i| matches!(i, Issue::RequiredVariable { name, .. } if name == n))) {
        services.dedup();
        out.push(finding("unset-variable", name, Severity::Warning, &services, format!("{name} isn't set, so it's empty")).explain(
            format!("{} uses ${{{name}}}, which has no value and no default. Compose fills in an empty string, which tends to break settings quietly.", who(&services)),
            format!("Set it in the .env file beside the compose file, or give it a default where it's used: ${{{name}:-value}}."),
            Some(format!("{name}=")),
        ));
    }
}

fn parse_issues(project: &Project, issues: &[Issue], out: &mut Vec<Finding>) {
    for issue in issues {
        out.push(match issue {
            Issue::RequiredVariable { .. } | Issue::UnsetVariable { .. } => continue,
            Issue::MissingEnvFile { service, path } => {
                let path = shown(project, path);
                finding("missing-env-file", &format!("{service}:{path}"), Severity::Problem, &[service], format!("{service}'s env file is missing")).explain(
                    format!("{path} doesn't exist, and Compose won't start {service} without it."),
                    format!("Create the file, or mark it optional so {service} starts without it."),
                    Some(format!("env_file:\n  - path: {path}\n    required: false")),
                )
            }
            Issue::UndefinedNetwork { service, key } => {
                finding("undefined-network", &format!("{service}:{key}"), Severity::Problem, &[service], format!("{service} uses the {key} network, which isn't defined")).explain(
                    "Every network a service joins has to be listed under the top-level networks: section.".into(),
                    format!("Define it, or remove it from {service}."),
                    Some(format!("networks:\n  {key}: {{}}")),
                )
            }
            Issue::UndefinedVolume { service, key } => {
                finding("undefined-volume", &format!("{service}:{key}"), Severity::Problem, &[service], format!("{service} mounts the {key} volume, which isn't defined")).explain(
                    "Named volumes have to be listed under the top-level volumes: section. A source that starts with ./ or / is a folder on this PC instead.".into(),
                    "Define it, or write the source as a path if you meant a folder.".into(),
                    Some(format!("volumes:\n  {key}: {{}}")),
                )
            }
            Issue::UndefinedReference { service, kind, name } => {
                let read = if *kind == "secret" { "/run/secrets/" } else { "/" };
                finding("undefined-reference", &format!("{service}:{kind}:{name}"), Severity::Problem, &[service], format!("{service} uses the {kind} {name}, which isn't defined")).explain(
                    format!("docker compose and Quayside refuse a file like this: {service} reads {read}{name}, and nothing says where its contents come from."),
                    format!("Define it under the top-level {kind}s: section."),
                    Some(format!("{kind}s:\n  {name}:\n    file: ./{name}.txt")),
                )
            }
            Issue::UnknownDependency { service, dependency } => {
                let detail = if project.skipped.contains(dependency) {
                    format!("{dependency} belongs to a profile Quayside skips, so nothing would start it for {service} to wait on.")
                } else {
                    format!("There's no {dependency} service in this file, so nothing starts before {service}.")
                };
                finding("unknown-dependency", &format!("{service}:{dependency}"), Severity::Problem, &[service], format!("{service} depends on {dependency}, which isn't a service")).explain(
                    detail,
                    format!("Add {dependency}, or remove it from {service}'s depends_on."),
                    None,
                )
            }
            Issue::Invalid { service, message, fix } => {
                let services: Vec<&str> = service.as_deref().into_iter().collect();
                let title = match service {
                    Some(s) => format!("{s} can't start as written"),
                    None => "The app can't start as written".into(),
                };
                finding("invalid", message, Severity::Problem, &services, title).explain(message.clone(), fix.clone(), None)
            }
        });
    }
}

fn binds(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let engine = facts.engine.display_name();
    for s in &project.services {
        let name = s.name.as_str();
        let mut crossing = Vec::new();
        for m in s.mounts.iter().filter(|m| m.kind == MountKind::Bind) {
            let Some(src) = m.source.as_deref() else { continue };
            let Some(f) = facts.paths.get(src) else { continue };
            let path = shown(project, src);
            let key = format!("{name}:{}", m.target);
            let file_like = looks_like_file(&m.target) || looks_like_file(src);
            if !f.exists && file_like {
                out.push(finding("missing-file-source", &key, Severity::Problem, &[name], format!("{path} doesn't exist, so it mounts as a folder")).explain(
                    format!(
                        "{name} expects a file at {}, but there's nothing at {path}. {engine} creates an empty folder there instead, so the program finds a folder where its file should be, and the folder stays behind.",
                        m.target
                    ),
                    "Create the file before starting, or correct the path.".into(),
                    Some(if cfg!(windows) { format!("New-Item -ItemType File -Force -Path \"{src}\"") } else { format!("touch \"{src}\"") }),
                ));
            } else if !f.exists {
                let (severity, consequence) = if facts.engine == EngineKind::Podman {
                    (Severity::Problem, format!("Podman won't create it, so {name} won't start."))
                } else {
                    (Severity::Warning, format!("{engine} creates it as an empty folder, so {name} starts with nothing in {}.", m.target))
                };
                out.push(finding("missing-folder-source", &key, severity, &[name], format!("{path} doesn't exist yet")).explain(
                    format!("{name} mounts {path} at {}. {consequence}", m.target),
                    "Create the folder with what the service expects in it, or use a named volume if only the container needs the data.".into(),
                    Some(if cfg!(windows) { format!("New-Item -ItemType Directory -Force -Path \"{src}\"") } else { format!("mkdir -p \"{src}\"") }),
                ));
            } else if f.is_dir && f.empty && looks_like_file(&m.target) {
                out.push(finding("folder-instead-of-file", &key, Severity::Problem, &[name], format!("{path} is an empty folder, not a file")).explain(
                    format!("{name} expects a file at {}, but {path} is an empty folder, usually one an engine created when the file was missing.", m.target),
                    "Delete the empty folder and put the file there.".into(),
                    Some(if cfg!(windows) { format!("Remove-Item \"{src}\"\nNew-Item -ItemType File -Path \"{src}\"") } else { format!("rmdir \"{src}\"\ntouch \"{src}\"") }),
                ));
            }
            if crosses_into_vm(src) && !m.read_only && !file_like && !(f.exists && !f.is_dir) {
                crossing.push(m);
            }
        }
        if crossing.is_empty() {
            continue;
        }
        let first = crossing.iter().find(|m| heavy(&m.target)).copied();
        let listed = crossing.iter().map(|m| format!("{} → {}", shown(project, m.source.as_deref().unwrap_or_default()), m.target)).collect::<Vec<_>>().join(", ");
        let note = match first {
            Some(m) => {
                let segment = m.target.trim_end_matches('/').rsplit('/').next().unwrap_or("data").trim_start_matches('.');
                let volume: String = format!("{name}-{segment}").chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
                finding("slow-bind", name, Severity::Note, &[name], format!("{} on a {HOST_OS} folder will be slow", m.target)).explain(
                    format!(
                        "{name} mounts {listed} from {HOST_OS}. Each file access crosses from {engine}'s Linux VM into {HOST_OS}, which is slow for folders with many small files or constant writes."
                    ),
                    format!("Keep {} in a named volume inside the engine, and bind only the code you edit.", m.target),
                    Some(format!("services:\n  {name}:\n    volumes:\n      - {volume}:{}\nvolumes:\n  {volume}: {{}}", m.target)),
                )
            }
            None => finding("windows-bind", name, Severity::Note, &[name], format!("{name}'s folders cross into the engine's VM")).explain(
                format!("{name} mounts {listed} from {HOST_OS}. That's fine for code and config you edit, but heavy I/O (dependencies, databases, build output) is much slower than in a named volume."),
                "If one of these folders fills up with installed packages or data, move it to a named volume.".into(),
                None,
            ),
        };
        out.push(note);
    }
}

/// Whether two host addresses can both hold the same port.
fn overlaps(a: Option<&str>, b: Option<&str>) -> bool {
    let wild = |ip: Option<&str>| matches!(ip, None | Some("" | "0.0.0.0" | "::"));
    wild(a) || wild(b) || a == b
}

/// The command that names the program on a port, for when Quayside couldn't.
fn who_listens(port: u16) -> String {
    if cfg!(windows) {
        format!("netstat -ano | findstr :{port} shows its process ID")
    } else if cfg!(target_os = "macos") {
        format!("lsof -nP -iTCP:{port} -sTCP:LISTEN names it")
    } else {
        format!("ss -tlnp 'sport = :{port}' names it")
    }
}

fn ports(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let declared: BTreeSet<u16> = project.services.iter().flat_map(|s| s.ports.iter().filter_map(|p| p.host)).collect();
    let reserved = |port: u16| crate::endpoints::reserved::blocking(&facts.reserved, port);
    let free_after = |port: u16| {
        (port.saturating_add(1)..=u16::MAX).find(|p| !declared.contains(p) && !facts.ports_in_use.contains_key(p) && reserved(*p).is_none()).unwrap_or(port)
    };
    let snippet = |container: u16, host: u16| format!("ports:\n  - \"{host}:{container}\"");

    let mut by_port: BTreeMap<(u16, &str), Vec<(&Service, &compose::Port)>> = BTreeMap::new();
    for s in &project.services {
        for p in &s.ports {
            if let Some(host) = p.host {
                by_port.entry((host, p.protocol.as_str())).or_default().push((s, p));
            }
        }
    }
    for ((port, protocol), users) in &by_port {
        let clash = users.iter().enumerate().find_map(|(i, a)| users[i + 1..].iter().find(|b| overlaps(a.1.host_ip.as_deref(), b.1.host_ip.as_deref())).map(|b| (a, b)));
        if let Some(((first, _), (second, p))) = clash {
            let title = if first.name == second.name {
                format!("{} publishes port {port} twice", first.name)
            } else {
                format!("{} and {} both publish port {port}", first.name, second.name)
            };
            let free = free_after(*port);
            out.push(finding("port-twice", &format!("{port}/{protocol}"), Severity::Problem, &[&first.name, &second.name], title).explain(
                format!("A host port can belong to one container at a time, so {} can't start.", second.name),
                format!("Publish {} on another port, like {free}.", second.name),
                Some(snippet(p.container, free)),
            ));
        }
        if *protocol != "tcp" {
            continue;
        }
        if let Some(range) = reserved(*port) {
            let (s, p) = users[0];
            let free = free_after(*port);
            let span = if range.start == range.end { format!("port {}", range.start) } else { format!("ports {} to {}", range.start, range.end) };
            out.push(finding("port-reserved", &port.to_string(), Severity::Problem, &[&s.name], format!("Windows reserved port {port}")).explain(
                format!(
                    "Windows set aside {span} for the network Hyper-V, WSL and Docker share, so no program can listen on {port}, though nothing shows as using it. {} can't start.",
                    s.name
                ),
                format!(
                    "Publish {} on another port, like {free}. Restarting Windows NAT as an administrator (net stop winnat, then net start winnat) frees the range; Quayside doesn't run it for you.",
                    s.name
                ),
                Some(snippet(p.container, free)),
            ));
            continue;
        }
        if let Some(holder) = facts.ports_in_use.get(port) {
            let (s, p) = users[0];
            let free = free_after(*port);
            let (detail, fix) = match (holder, facts.holders.get(port)) {
                (Some(c), _) => (
                    format!("{} publishes {port}, but the container {c} already holds it, so {} can't start.", s.name, s.name),
                    format!("Stop {c}, or publish {} on another port, like {free}.", s.name),
                ),
                (None, Some(program)) => (
                    format!("{} publishes {port}, but {program} is already listening there, so {} can't start.", s.name, s.name),
                    format!("Close {program}, or publish {} on another port, like {free}.", s.name),
                ),
                (None, None) => (
                    format!("{} publishes {port}, but something on this PC is already listening there, so {} can't start.", s.name, s.name),
                    format!("Close the program using it ({}), or publish {} on another port, like {free}.", who_listens(*port), s.name),
                ),
            };
            out.push(finding("port-in-use", &port.to_string(), Severity::Problem, &[&s.name], format!("Port {port} is already in use")).explain(detail, fix, Some(snippet(p.container, free))));
        }
    }
}

fn health_gates(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let roles = roles(project);
    for s in &project.services {
        for d in &s.depends_on {
            let Some(dep) = project.service(&d.service) else { continue };
            let own = dep.healthcheck.as_ref();
            let disabled = own.is_some_and(|h| h.disable);
            let image = facts.images.get(&project.image(dep)).map(|i| i.healthcheck);
            let checked = !disabled && (own.is_some() || image == Some(true));
            let key = format!("{}:{}", s.name, dep.name);
            if d.condition == "service_started" && checked && roles.get(&dep.name).is_none_or(|r| r.0 == Role::Main) {
                out.push(finding("start-before-ready", &key, Severity::Warning, &[&s.name, &dep.name], format!("{} may start before {} is ready", s.name, dep.name)).explain(
                    format!(
                        "{} waits only for {} to start, but {} has a health check. Until it passes, {} may refuse connections, so {} can fail on its first tries.",
                        s.name, dep.name, dep.name, dep.name, s.name
                    ),
                    format!("Make {} wait until {} is healthy.", s.name, dep.name),
                    Some(format!("depends_on:\n  {}:\n    condition: service_healthy", dep.name)),
                ));
            } else if d.condition == "service_healthy" && (disabled || (own.is_none() && image == Some(false))) {
                out.push(finding("no-health-check", &key, Severity::Problem, &[&s.name, &dep.name], format!("{} has no health check to wait for", dep.name)).explain(
                    format!(
                        "{} waits for {} to be healthy, but {}, so it never reports healthy and {} never starts.",
                        s.name,
                        dep.name,
                        if disabled { "its health check is turned off".to_string() } else { format!("neither the compose file nor {}'s image defines a health check", dep.name) },
                        s.name
                    ),
                    format!("Give {} a health check, or have {} wait only for it to start.", dep.name, s.name),
                    Some(format!("depends_on:\n  {}:\n    condition: service_started", dep.name)),
                ));
            }
        }
    }
}

fn platforms(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let engine = facts.engine.display_name();
    let arch = facts.engine_arch.as_str();
    let mut seen = BTreeSet::new();
    for s in &project.services {
        let image = project.image(s);
        if let Some(found) = facts.images.get(&image).and_then(|i| i.arch.as_deref()).map(oci_arch)
            && found != arch
            && seen.insert(image.clone())
        {
            out.push(finding("image-platform", &image, Severity::Warning, &[&s.name], format!("{}'s image is built for {found}", s.name)).explain(
                format!("{engine} runs {arch} containers, and {image} is {found}. It fails with “exec format error” unless the engine emulates {found}."),
                format!("Pull or build an {arch} variant of {image}; most official images include one."),
                None,
            ));
        }
        if let Some(wanted) = s.extras.platform.as_deref()
            && let Some(want) = wanted.split('/').nth(1).map(oci_arch)
            && want != arch
        {
            let (severity, detail, fix) = if facts.engine == EngineKind::Wslc {
                (
                    Severity::Problem,
                    format!("{engine} runs {arch} containers only, so it can't start {}.", s.name),
                    format!("Remove platform: to use the {arch} image, or switch to Docker Engine or Podman with {want} emulation set up."),
                )
            } else {
                (
                    Severity::Warning,
                    format!("{engine} runs {arch} containers. {} starts only if the engine emulates {want} (QEMU through binfmt_misc).", s.name),
                    format!("Remove platform: to use the {arch} image, or set up {want} emulation for {engine}."),
                )
            };
            out.push(finding("platform-setting", &s.name, severity, &[&s.name], format!("{} asks for {wanted}", s.name)).explain(detail, fix, None));
        }
    }
}

/// Settings an engine can't apply, and replica counts that can't work as written.
fn options(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    for s in &project.services {
        let o = &s.options;
        if facts.engine == EngineKind::Wslc {
            let unsupported: Vec<&str> = [
                ("privileged", o.privileged),
                ("init", o.init),
                ("read_only", o.read_only),
                ("security_opt", !o.security_opt.is_empty()),
                ("sysctls", !o.sysctls.is_empty()),
                ("devices", !o.devices.is_empty()),
                ("a privileged hook", o.post_start.iter().chain(&o.pre_stop).any(|h| h.privileged)),
            ]
            .into_iter()
            .filter_map(|(key, set)| set.then_some(key))
            .collect();
            if !unsupported.is_empty() {
                let list = who(&unsupported);
                out.push(finding("engine-option", &s.name, Severity::Problem, &[&s.name], format!("WSL Containers can't apply {}'s {list}", s.name)).explain(
                    format!("WSL Containers has no way to set {list} on a container, so Quayside won't start {} rather than run it without them.", s.name),
                    "Remove them if the service works without them, or switch to Docker Engine or Podman, which apply all of them.".into(),
                    None,
                ));
            }
        }
        let replicas = o.replicas.unwrap_or(1);
        if replicas > 1 {
            let fixed = s.ports.iter().find(|p| p.host.is_some());
            if s.container_name.is_some() || fixed.is_some() {
                let why = match fixed {
                    Some(p) => format!("host port {} can belong to only one of them", p.host.unwrap_or_default()),
                    None => "container_name gives every replica the same name".into(),
                };
                out.push(finding("replicas", &s.name, Severity::Problem, &[&s.name], format!("{} can't run {replicas} replicas", s.name)).explain(
                    format!("It asks for {replicas} containers, but {why}."),
                    match fixed {
                        Some(p) => format!("Publish only the container port ({}) so each replica gets its own host port, or run one replica.", p.container),
                        None => "Remove container_name, or run one replica.".into(),
                    },
                    None,
                ));
            }
        }
    }
}

/// Services that ask for GPUs the engine can't give them, or can give only another way.
fn gpus(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let Some(status) = &facts.gpus else { return };
    let engine = status.name.as_str();
    for s in project.services.iter().filter(|s| s.options.gpus != Gpus::None) {
        let (name, o) = (s.name.as_str(), &s.options);
        if !status.all {
            let step = status.checklist.iter().find(|c| c.done != Some(true));
            out.push(finding("gpu", name, Severity::Problem, &[name], format!("{engine} can't give {name} a GPU")).explain(
                format!("{name} asks for GPUs. {}", status.summary),
                step.map_or_else(
                    || "Settings > Engines > GPUs says what this engine needs. Remove the GPU request to run the service on the CPU.".into(),
                    |c| c.title.clone(),
                ),
                step.and_then(|c| c.command.clone()),
            ));
            continue;
        }
        if facts.engine == EngineKind::Wslc {
            match &o.gpus {
                Gpus::Devices(ids) => {
                    out.push(finding("gpu-choice", name, Severity::Problem, &[name], format!("WSL Containers can't give {name} only some GPUs")).explain(
                        format!("{name} asks for GPU {}, and WSL Containers gives a container every GPU or none.", ids.join(", ")),
                        "Ask for every GPU (count: all), then pick one inside the container, for example with CUDA_VISIBLE_DEVICES.".into(),
                        None,
                    ));
                    continue;
                }
                Gpus::Count(n) => out.push(finding("gpu-choice", name, Severity::Note, &[name], format!("WSL Containers gives {name} every GPU")).explain(
                    format!("{name} asks for {n}, and WSL Containers gives a container every GPU or none."),
                    "Pick GPUs inside the container if it matters, for example with CUDA_VISIBLE_DEVICES.".into(),
                    None,
                )),
                _ => {}
            }
        }
        let wants_cuda = !matches!(o.gpu_driver, Some(GpuDriver::Directx | GpuDriver::Dri));
        if !wants_cuda || status.apis.contains(&GpuApi::Cuda) {
            continue;
        }
        if facts.engine == EngineKind::Wslc {
            out.push(finding("gpu-cuda", name, Severity::Warning, &[name], format!("{name} gets DirectX 12, not CUDA")).explain(
                format!("WSL Containers gives {name} this computer's GPUs through DirectX 12. There's no NVIDIA GPU, so an app built for CUDA runs on the CPU or stops."),
                "Apps built on DirectML, Direct3D 12 or Mesa's d3d12 driver use the GPU as it is. For CUDA, run the app on a computer with an NVIDIA GPU.".into(),
                None,
            ));
        } else {
            let directx = status.apis.contains(&GpuApi::Directx);
            out.push(finding("gpu-cuda", name, Severity::Problem, &[name], format!("{name} asks for an NVIDIA GPU, and {engine} has none")).explain(
                format!("Compose asks {engine} for NVIDIA GPUs, and this computer has none, so {name} won't start. {}", status.summary),
                if directx {
                    format!("{engine} can give {name} this computer's GPU through DirectX 12 instead, for apps built on DirectML or Direct3D 12: replace the GPU request with the device and WSL's libraries.")
                } else {
                    "Remove the GPU request to run the service on the CPU, or run it on a computer with an NVIDIA GPU.".into()
                },
                directx.then(|| "devices:\n  - /dev/dxg\nvolumes:\n  - /usr/lib/wsl:/usr/lib/wsl:ro".to_string()),
            ));
        }
    }
}

/// The models the file declares (Compose `models:`): who provides them here, or why nothing will.
fn models(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    if project.models.is_empty() {
        return;
    }
    let users: Vec<&str> = project.services.iter().filter(|s| !s.extras.models.is_empty()).map(|s| s.name.as_str()).collect();
    if !facts.models_on {
        out.push(finding("models-off", "local-models", Severity::Problem, &users, "Quayside provides models only while Local models is on".into()).explain(
            format!("{} uses models the file declares under models:, and Quayside pulls and serves them only with Local models on in Labs. Without them, {} gets no address to send requests to.", who(&users), if users.len() == 1 { "it" } else { "each" }),
            "Turn on Local models in Settings > Labs, then start the app again.".into(),
            None,
        ));
        return;
    }
    match crate::models::compose::plan(project, facts.model_runner.as_ref(), None) {
        Err(why) => out.push(finding("models-ollama", "names", Severity::Problem, &users, "Ollama can't serve a model this app declares".into()).explain(
            why,
            "Name the model Ollama should pull with x-ollama-model under its models: entry, or run the app on an engine with Docker Model Runner.".into(),
            Some("x-ollama-model: llama3.2:1b".into()),
        )),
        Ok(plan) => {
            let title = match &plan.provider {
                crate::models::compose::Provider::ModelRunner { .. } => "Docker Model Runner serves this app's models".to_string(),
                crate::models::compose::Provider::Ollama { service, .. } => format!("The {service} service serves this app's models with Ollama"),
            };
            let names: Vec<String> = plan.models.iter().map(|m| format!("{} ({})", m.key, m.name)).collect();
            let detail = std::iter::once(format!("Quayside pulls {} before the services that use them start.", names.join(", ")))
                .chain(plan.notes.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ");
            out.push(finding("models", "provider", Severity::Note, &users, title).explain(detail, "Nothing to do.".into(), None));
        }
    }
}

fn externals(project: &Project, facts: &Facts, out: &mut Vec<Finding>) {
    let cli = cli_name(facts.engine);
    if let Some(existing) = &facts.networks {
        for n in project.networks.iter().filter(|n| n.external && !existing.contains(&n.name)) {
            let users: Vec<&str> = project.services.iter().filter(|s| s.networks.iter().any(|sn| sn.key == n.key)).map(|s| s.name.as_str()).collect();
            if users.is_empty() {
                continue;
            }
            out.push(finding("missing-external-network", &n.name, Severity::Problem, &users, format!("The external network {} doesn't exist", n.name)).explain(
                format!("It's marked external, so Quayside doesn't create it, and {} can't join it.", who(&users)),
                "Create it first.".into(),
                Some(format!("{cli} network create {}", n.name)),
            ));
        }
    }
    if let Some(existing) = &facts.volumes {
        for v in project.volumes.iter().filter(|v| v.external && !existing.contains(&v.name)) {
            let users: Vec<&str> = project
                .services
                .iter()
                .filter(|s| s.mounts.iter().any(|m| m.kind == MountKind::Volume && m.source.as_deref() == Some(v.key.as_str())))
                .map(|s| s.name.as_str())
                .collect();
            out.push(finding("missing-external-volume", &v.name, Severity::Problem, &users, format!("The external volume {} doesn't exist", v.name)).explain(
                format!("It's marked external, so Quayside doesn't create it, and {} can't mount it.", who(&users)),
                "Create it first, or restore it from a backup.".into(),
                Some(format!("{cli} volume create {}", v.name)),
            ));
        }
    }
}

// ───────────── Gathering ─────────────

fn path_facts(path: &str) -> PathFacts {
    match std::fs::metadata(path) {
        Ok(meta) => PathFacts {
            exists: true,
            is_dir: meta.is_dir(),
            empty: meta.is_dir() && std::fs::read_dir(path).map(|mut d| d.next().is_none()).unwrap_or(false),
        },
        Err(_) => PathFacts::default(),
    }
}

/// Images on the engine, by reference: architecture and whether they bring a health check.
fn image_facts(json: &str) -> HashMap<String, ImageFacts> {
    let items = match serde_json::from_str::<Value>(json.trim()) {
        Ok(Value::Array(items)) => items,
        Ok(other) => vec![other],
        Err(_) => Vec::new(),
    };
    let mut out = HashMap::new();
    for i in &items {
        let test = i.pointer("/Config/Healthcheck/Test").and_then(Value::as_array);
        let mut ports = ImagePorts::default();
        for key in i.pointer("/Config/ExposedPorts").and_then(Value::as_object).into_iter().flat_map(|m| m.keys()) {
            let (port, proto) = key.split_once('/').unwrap_or((key, "tcp"));
            if let Ok(port) = port.parse() {
                match proto {
                    "udp" => ports.udp.insert(port),
                    _ => ports.tcp.insert(port),
                };
            }
        }
        let facts = ImageFacts {
            arch: i.get("Architecture").and_then(Value::as_str).filter(|a| !a.is_empty()).map(str::to_string),
            healthcheck: test.is_some_and(|t| !t.is_empty() && t[0].as_str() != Some("NONE")),
            ports,
        };
        for tag in i.get("RepoTags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            out.insert(image_key(tag), facts.clone());
        }
    }
    out
}

/// Reads what the checks need from this PC and the engine. Anything that can't be read is left
/// out, so its checks stay quiet rather than guess.
pub async fn gather(backend: &Backend, project: &Project) -> Facts {
    crate::telemetry::step("preflight.facts", &project.name, gather_facts(backend, project)).await
}

async fn gather_facts(backend: &Backend, project: &Project) -> Facts {
    let mut facts = Facts::new(backend.kind);
    for m in project.services.iter().flat_map(|s| &s.mounts).filter(|m| m.kind == MountKind::Bind) {
        if let Some(src) = m.source.as_deref().filter(|s| Path::new(s).is_absolute() && crate::mounts::may_touch(s)) {
            facts.paths.insert(src.to_string(), path_facts(src));
        }
    }

    let (containers, networks, volumes) = tokio::join!(backend.containers(), backend.networks(), backend.volumes());
    facts.networks = networks.ok().map(|n| n.into_iter().map(|n| n.name).collect());
    facts.volumes = volumes.ok().map(|v| v.into_iter().map(|v| v.name).collect());
    if project.services.iter().any(|s| s.options.gpus != Gpus::None) {
        facts.gpus = Some(crate::host::gpu::engines::for_backend(backend).await);
    }
    if !project.models.is_empty() {
        facts.models_on = crate::features::enabled(crate::features::FeatureId::LocalModels);
        if facts.models_on {
            facts.model_runner = crate::models::compose::runner_status(backend).await;
        }
    }
    let containers = containers.unwrap_or_default();
    let running = containers.iter().filter(|c| c.state == ContainerState::Running);
    let own: BTreeSet<u16> = running.clone().filter(|c| c.compose_project.as_deref() == Some(&project.name)).flat_map(|c| c.ports.iter().filter_map(|p| p.host_port)).collect();
    for c in running.filter(|c| c.compose_project.as_deref() != Some(&project.name)) {
        for port in c.ports.iter().filter_map(|p| p.host_port) {
            facts.ports_in_use.insert(port, Some(c.name.clone()));
        }
    }
    let candidates: Vec<u16> = project
        .services
        .iter()
        .flat_map(|s| s.ports.iter().filter(|p| p.protocol == "tcp").filter_map(|p| p.host))
        .filter(|p| !own.contains(p) && !facts.ports_in_use.contains_key(p))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(32)
        .collect();
    if !candidates.is_empty() {
        let busy: Vec<u16> = tauri::async_runtime::spawn_blocking(move || {
            candidates.into_iter().filter(|p| TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], *p)), Duration::from_millis(150)).is_ok()).collect()
        })
        .await
        .unwrap_or_default();
        if !busy.is_empty()
            && let Ok(owners) = crate::endpoints::owners::owners(&busy).await
        {
            for o in owners.into_iter().filter(|o| o.protocol == crate::endpoints::Protocol::Tcp) {
                if let Some(process) = o.process {
                    facts.holders.entry(o.port).or_insert_with(|| o.pid.map(|pid| format!("{process} (PID {pid})")).unwrap_or(process));
                }
            }
        }
        facts.ports_in_use.extend(busy.into_iter().map(|p| (p, None)));
    }
    facts.reserved = crate::endpoints::reserved::excluded(false).await.ranges;

    let refs: BTreeSet<String> = project.services.iter().map(|s| project.image(s)).collect();
    let mut args: Vec<String> = if backend.kind == EngineKind::Podman { vec!["image".into(), "inspect".into()] } else { vec!["inspect".into(), "--type".into(), "image".into()] };
    args.extend(refs.iter().filter(|r| !r.starts_with('-')).cloned());
    // Missing images make the command fail, but it still prints the ones it found.
    if let Ok(out) = cli::capture(&backend.exe, &backend.argv(args), QUERY_TIMEOUT).await {
        let known = image_facts(&out.stdout);
        for r in refs {
            if let Some(f) = known.get(&image_key(&r)) {
                facts.images.insert(r, f.clone());
            }
        }
    }
    facts
}

/// Loads the file leniently, gathers facts and runs every check.
pub async fn run(backend: &Backend, file: &Path) -> Preflight {
    if !crate::mounts::may_touch(&file.to_string_lossy()) {
        return Preflight { findings: vec![unreadable("Quayside doesn't open compose files on network shares.")], checked_ms: crate::engine::build::now_ms() };
    }
    let findings = match compose::load_lenient(file) {
        Ok((project, issues)) => {
            let facts = gather(backend, &project).await;
            check(&project, &issues, &facts)
        }
        Err(e) => vec![unreadable(&e.to_string())],
    };
    Preflight { findings, checked_ms: crate::engine::build::now_ms() }
}

/// Checks an app's compose file against this PC and the engine before it starts.
#[crate::telemetry::command]
pub async fn app_preflight(state: State<'_, AppState>, engine: EngineKind, file: String) -> EngineResult<Preflight> {
    let backend = state.backend_for(engine)?;
    Ok(run(&backend, Path::new(&file)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lenient(yaml: &str, vars: &[(&str, &str)]) -> (Project, Vec<Issue>) {
        let vars = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        compose::parse_lenient(yaml, Path::new(&crate::engine::native(r"C:\shop\compose.yaml")), Path::new(&crate::engine::native(r"C:\shop")), &vars).unwrap()
    }

    fn kinds(f: &[Finding]) -> Vec<&str> {
        f.iter().map(|f| f.kind).collect()
    }

    fn facts() -> Facts {
        let mut f = Facts::new(EngineKind::Wslc);
        f.engine_arch = "amd64".into();
        f
    }

    fn run_checks(yaml: &str, vars: &[(&str, &str)], facts: &Facts) -> Vec<Finding> {
        let (p, issues) = lenient(yaml, vars);
        check(&p, &issues, facts)
    }

    #[test]
    fn required_and_unset_variables() {
        let f = run_checks(
            "services:\n  db:\n    image: postgres\n    environment:\n      POSTGRES_PASSWORD: ${DB_PASSWORD:?set a password}\n      API: ${API_KEY}\n      MODE: ${MODE:-dev}\n",
            &[],
            &facts(),
        );
        assert_eq!(kinds(&f), ["missing-variable", "unset-variable"]);
        assert_eq!(f[0].severity, Severity::Problem);
        assert!(f[0].detail.contains("db requires it (“set a password”)"));
        assert_eq!(f[0].snippet.as_deref(), Some("DB_PASSWORD="));
        assert_eq!(f[1].title, "API_KEY isn't set, so it's empty");
        // Strict parsing still refuses the required one.
        assert!(compose::parse("services:\n  db:\n    image: x\n    environment: [\"A=${A:?}\"]\n", Path::new("c.yaml"), Path::new("."), &HashMap::new()).is_err());
    }

    #[test]
    fn missing_env_files_and_undefined_names() {
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    env_file: ./missing.env\n    networks: [back]\n    volumes: [\"cache:/cache\"]\n    depends_on: [tools]\n  tools:\n    image: alpine\n    profiles: [debug]\n",
            &[],
            &facts(),
        );
        let mut k = kinds(&f);
        k.sort();
        assert_eq!(k, ["missing-env-file", "undefined-network", "undefined-volume", "unknown-dependency"]);
        let env = f.iter().find(|f| f.kind == "missing-env-file").unwrap();
        assert!(env.detail.starts_with("./missing.env doesn't exist"));
        assert!(env.snippet.as_deref().unwrap().contains("required: false"));
        assert!(f.iter().find(|f| f.kind == "unknown-dependency").unwrap().detail.contains("profile"));
    }

    #[test]
    fn bind_sources() {
        let mut facts = facts();
        let native = crate::engine::native;
        facts.paths.insert(native(r"C:\shop\nginx.conf"), PathFacts::default());
        facts.paths.insert(native(r"C:\shop\data"), PathFacts::default());
        facts.paths.insert(native(r"C:\shop\site.conf"), PathFacts { exists: true, is_dir: true, empty: true });
        facts.paths.insert(native(r"C:\shop\src"), PathFacts { exists: true, is_dir: true, empty: false });
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    volumes:\n      - ./nginx.conf:/etc/nginx/nginx.conf:ro\n      - ./data:/data\n      - ./site.conf:/etc/nginx/conf.d/site.conf:ro\n      - ./src:/app\n      - ./src/node_modules:/app/node_modules\n      - /var/run/docker.sock:/var/run/docker.sock\n",
            &[],
            &facts,
        );
        // Windows and macOS folders cross into the engine's VM; Linux binds are local.
        let crossing: &[&str] = if cfg!(any(windows, target_os = "macos")) { &["windows-bind"] } else { &[] };
        assert_eq!(kinds(&f), [&["missing-file-source", "folder-instead-of-file", "missing-folder-source"], crossing].concat());
        assert!(f[0].detail.contains("creates an empty folder"));
        assert_eq!(f[2].severity, Severity::Warning);

        // node_modules on a host folder outside the VM is called out as slow, with a named volume to copy.
        facts.paths.insert(native(r"C:\shop\src\node_modules"), PathFacts { exists: true, is_dir: true, empty: false });
        let f = run_checks("services:\n  web:\n    image: node\n    volumes: [\"./src:/app\", \"./src/node_modules:/app/node_modules\"]\n", &[], &facts);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(kinds(&f), ["slow-bind"]);
            assert!(f[0].title.contains(&format!("on a {HOST_OS} folder")), "{}", f[0].title);
            assert!(f[0].snippet.as_deref().unwrap().contains("web-node_modules:/app/node_modules"));
        } else {
            assert!(f.is_empty());
        }

        // Podman refuses missing folders outright.
        facts.engine = EngineKind::Podman;
        let f = run_checks("services:\n  web:\n    image: nginx\n    volumes: [\"./data:/data:ro\"]\n", &[], &facts);
        assert_eq!((f[0].kind, f[0].severity), ("missing-folder-source", Severity::Problem));
    }

    #[test]
    fn port_conflicts() {
        let mut facts = facts();
        facts.ports_in_use.insert(18081, Some("storefront-web-1".into()));
        facts.ports_in_use.insert(5432, None);
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    ports: [\"8080:80\", \"18081:80\"]\n  admin:\n    image: nginx\n    ports: [\"8080:80\"]\n  db:\n    image: postgres\n    ports: [\"127.0.0.1:5432:5432\"]\n  dns:\n    image: coredns\n    ports: [\"127.0.0.1:53:53/udp\", \"127.0.0.2:53:53/udp\"]\n",
            &[],
            &facts,
        );
        assert_eq!(kinds(&f), ["port-in-use", "port-in-use", "port-twice"]);
        assert!(f.iter().any(|f| f.detail.contains("the container storefront-web-1 already holds it")));
        assert!(f.iter().any(|f| f.detail.contains("something on this PC")));
        let twice = &f[2];
        assert_eq!(twice.title, "web and admin both publish port 8080");
        assert_eq!(twice.snippet.as_deref(), Some("ports:\n  - \"8081:80\""));
    }

    #[test]
    fn ports_windows_reserved_and_programs_named_by_their_process() {
        use crate::endpoints::reserved::Range;
        let mut facts = facts();
        facts.reserved = vec![
            Range { start: 2980, end: 3079, administered: false, ipv4: true, ipv6: true },
            Range { start: 50000, end: 50059, administered: true, ipv4: true, ipv6: true },
        ];
        facts.ports_in_use.insert(5432, None);
        facts.holders.insert(5432, "postgres.exe (PID 4120)".into());
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    ports: [\"3000:80\"]\n  grpc:\n    image: api\n    ports: [\"50051:50051\"]\n  db:\n    image: postgres\n    ports: [\"5432:5432\"]\n",
            &[],
            &facts,
        );
        assert_eq!(kinds(&f), ["port-in-use", "port-reserved"], "an administrator's range doesn't keep grpc off 50051");
        assert!(f[0].detail.contains("postgres.exe (PID 4120) is already listening there"), "{}", f[0].detail);
        assert!(f[0].fix.starts_with("Close postgres.exe (PID 4120)"), "{}", f[0].fix);
        let reserved = &f[1];
        assert_eq!(reserved.title, "Windows reserved port 3000");
        assert!(reserved.detail.contains("ports 2980 to 3079"), "{}", reserved.detail);
        assert_eq!(reserved.snippet.as_deref(), Some("ports:\n  - \"3080:80\""), "the suggestion skips the reserved range");
    }

    #[test]
    fn health_gated_dependencies() {
        let mut facts = facts();
        facts.images.insert("redis".into(), ImageFacts { arch: Some("amd64".into()), healthcheck: false, ..Default::default() });
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    depends_on: [db]\n  api:\n    image: api\n    depends_on: { cache: { condition: service_healthy } }\n  db:\n    image: postgres\n    healthcheck: { test: [\"CMD\", \"pg_isready\"] }\n  cache:\n    image: redis\n",
            &[],
            &facts,
        );
        assert_eq!(kinds(&f), ["no-health-check", "start-before-ready"]);
        assert!(f[1].snippet.as_deref().unwrap().contains("condition: service_healthy"));
        assert_eq!(f[1].containers, ["web", "db"]);
    }

    #[test]
    fn platforms_and_references() {
        let mut facts = facts();
        facts.images.insert("arm/thing".into(), ImageFacts { arch: Some("arm64".into()), healthcheck: false, ..Default::default() });
        let f = run_checks(
            "services:\n  a:\n    image: arm/thing\n    secrets: [db_password]\n    configs: [{ source: site }]\n  b:\n    image: x\n    platform: linux/arm64\nsecrets:\n  other: { file: ./o.txt }\n",
            &[],
            &facts,
        );
        assert_eq!(kinds(&f), ["undefined-reference", "undefined-reference", "platform-setting", "image-platform"]);
        assert!(f[3].detail.contains("exec format error"));
        assert_eq!(f[2].severity, Severity::Problem, "WSL Containers can't run another architecture at all");
    }

    #[test]
    fn options_wsl_containers_cant_apply_and_replicas_that_cant_work() {
        let yaml = "services:\n  a:\n    image: x\n    privileged: true\n    sysctls: { net.core.somaxconn: 1024 }\n  b:\n    image: x\n    scale: 2\n    ports: [\"8080:80\"]\n  c:\n    image: x\n    deploy: { replicas: 3 }\n    ports: [\"80\"]\n";
        let f = run_checks(yaml, &[], &facts());
        assert_eq!(kinds(&f), ["engine-option", "replicas"]);
        assert!(f[0].title.contains("privileged and sysctls"), "{}", f[0].title);
        assert!(f[1].fix.contains("container port (80)"), "{}", f[1].fix);
        let mut docker = facts();
        docker.engine = EngineKind::Docker;
        assert_eq!(kinds(&run_checks(yaml, &[], &docker)), ["replicas"], "Docker Engine applies them all");
    }

    #[test]
    fn external_resources_and_invalid_sidecars() {
        let mut facts = facts();
        facts.networks = Some(BTreeSet::new());
        facts.volumes = Some(BTreeSet::from(["kept".to_string()]));
        let f = run_checks(
            "services:\n  web:\n    image: nginx\n    networks: [shared]\n    volumes: [\"kept:/k\", \"gone:/g\"]\n  proxy:\n    image: envoy\n    network_mode: service:web\n    ports: [\"9901:9901\"]\nnetworks:\n  shared: { external: true }\nvolumes:\n  kept: { external: true }\n  gone: { external: true }\n",
            &[],
            &facts,
        );
        assert_eq!(kinds(&f), ["missing-external-network", "missing-external-volume", "invalid"]);
        assert_eq!(f[0].snippet.as_deref(), Some("wslc network create shared"));
        assert!(f[2].detail.contains("can't publish ports"));
    }

    #[test]
    fn network_checks_run_against_the_file() {
        let mut facts = facts();
        facts.images.insert("nginx".into(), ImageFacts { ports: ImagePorts { tcp: BTreeSet::from([80]), ..Default::default() }, ..Default::default() });
        let f = run_checks("services:\n  web:\n    image: nginx\n    ports: [\"8080:3000\"]\n  api:\n    image: api\n    environment:\n      DB: postgres://localhost:5432/x\n", &[], &facts);
        assert_eq!(kinds(&f), ["localhost-reference", "port-mismatch"]);
        assert!(f.iter().all(|f| f.severity == Severity::Warning), "they don't stop the app from starting");
    }

    #[test]
    fn reads_image_facts() {
        let facts = image_facts(r#"[{"RepoTags":["postgres:17-alpine"],"Architecture":"amd64","Config":{"Healthcheck":{"Test":["CMD-SHELL","pg_isready"]},"ExposedPorts":{"5432/tcp":{}}}},{"RepoTags":["docker.io/library/redis:8"],"Architecture":"arm64","Config":{"Healthcheck":{"Test":["NONE"]}}}]"#);
        let postgres = ImageFacts { arch: Some("amd64".into()), healthcheck: true, ports: ImagePorts { tcp: BTreeSet::from([5432]), ..Default::default() } };
        assert_eq!(facts[&image_key("postgres:17-alpine")], postgres);
        assert_eq!(facts[&image_key("redis:8")], ImageFacts { arch: Some("arm64".into()), healthcheck: false, ..Default::default() });
    }

    #[test]
    fn file_shapes() {
        assert!(looks_like_file("/etc/nginx/nginx.conf"));
        assert!(looks_like_file(r"C:\app\appsettings.json"));
        assert!(!looks_like_file("/var/lib/postgresql/data"));
        assert!(!looks_like_file("/home/app/.config"));
        assert!(!looks_like_file("/opt/v1.2"));
        assert!(is_windows_path(r"C:\src") && !is_windows_path("/var/run"));
    }

    #[test]
    fn models_are_explained_before_the_app_starts() {
        let yaml = "services:\n  web:\n    image: web\n    models: [llm]\nmodels:\n  llm:\n    model: ai/smollm2:360M-Q4_K_M\n";
        let off = run_checks(yaml, &[], &facts());
        assert_eq!((kinds(&off), off[0].severity), (vec!["models-off"], Severity::Problem));
        assert!(off[0].fix.contains("Settings > Labs"), "{}", off[0].fix);
        let mut on = facts();
        on.models_on = true;
        let ollama = run_checks(yaml, &[], &on);
        assert_eq!((kinds(&ollama), ollama[0].severity), (vec!["models"], Severity::Note));
        assert_eq!(ollama[0].title, "The ollama service serves this app's models with Ollama");
        assert!(ollama[0].detail.contains("llm (smollm2:360m)"), "{}", ollama[0].detail);
        let custom = run_checks("services:\n  web:\n    image: web\n    models: [llm]\nmodels:\n  llm:\n    model: myorg/model:v2\n", &[], &on);
        assert_eq!((kinds(&custom), custom[0].severity), (vec!["models-ollama"], Severity::Problem));
        on.model_runner = crate::models::runner::status(r#"{"running":true,"endpoint":"http://model-runner.docker.internal/v1/"}"#);
        let runner = run_checks(yaml, &[], &on);
        assert_eq!(runner[0].title, "Docker Model Runner serves this app's models");
        assert!(run_checks("services:\n  web:\n    image: web\n", &[], &facts()).is_empty(), "nothing for an app without models");
    }

    #[test]
    fn gpu_requests_an_engine_cant_meet() {
        use crate::host::gpu::{
            Gpu, GpuHost, Vendor,
            engines::{EngineFacts, Os, readiness},
        };
        let gpu = |vendor, name: &str, index| Gpu {
            id: name.into(),
            vendor,
            name: name.into(),
            memory_bytes: None,
            shared_bytes: None,
            driver: None,
            integrated: vendor != Vendor::Nvidia,
            index,
            uuid: None,
        };
        let amd = GpuHost { gpus: vec![gpu(Vendor::Amd, "AMD Radeon(TM) 860M Graphics", None)], ..GpuHost::default() };
        let nvidia =
            GpuHost { gpus: vec![gpu(Vendor::Nvidia, "NVIDIA GeForce RTX 4090", Some(0))], cuda: Some("13.0".into()), wsl_cuda: true, ..GpuHost::default() };
        let running = EngineFacts { running: true, ..EngineFacts::default() };
        let on = |kind, os, host: &GpuHost, facts: &EngineFacts| {
            let mut f = facts_for(kind);
            f.gpus = Some(readiness(kind, os, host, facts));
            f
        };
        let nvidia_ask = "services:\n  llm:\n    image: ollama/ollama\n    deploy:\n      resources:\n        reservations:\n          devices:\n            - driver: nvidia\n              count: all\n              capabilities: [gpu]\n";

        // Docker Desktop on this AMD PC: Compose's NVIDIA request fails, and DirectX is the way in.
        let desktop = EngineFacts { desktop: true, wsl: true, runtimes: vec!["nvidia".into(), "runc".into()], ..running.clone() };
        let f = run_checks(nvidia_ask, &[], &on(EngineKind::Docker, Os::Windows, &amd, &desktop));
        assert_eq!((kinds(&f), f[0].severity), (vec!["gpu-cuda"], Severity::Problem));
        assert_eq!(f[0].title, "llm asks for an NVIDIA GPU, and Docker Desktop has none");
        assert!(f[0].snippet.as_deref().unwrap().contains("/dev/dxg"), "{:?}", f[0].snippet);

        // WSL Containers gives DirectX, so CUDA apps are warned; counts become every GPU, and lists can't work.
        let wslc = on(EngineKind::Wslc, Os::Windows, &amd, &running);
        let f = run_checks("services:\n  llm:\n    image: ollama/ollama\n    gpus: all\n", &[], &wslc);
        assert_eq!((kinds(&f), f[0].severity), (vec!["gpu-cuda"], Severity::Warning));
        let f = run_checks(&nvidia_ask.replace("count: all", "count: 1"), &[], &wslc);
        assert_eq!(kinds(&f), ["gpu-cuda", "gpu-choice"]);
        let f = run_checks(&nvidia_ask.replace("count: all", "device_ids: [\"1\"]"), &[], &wslc);
        assert_eq!((kinds(&f), f[0].severity), (vec!["gpu-choice"], Severity::Problem));

        // With CUDA in WSL there's nothing to say, and Docker Engine without NVIDIA's toolkit says how to add it.
        assert!(run_checks(nvidia_ask, &[], &on(EngineKind::Wslc, Os::Windows, &nvidia, &running)).is_empty());
        let f = run_checks(nvidia_ask, &[], &on(EngineKind::Docker, Os::Linux, &nvidia, &running));
        assert_eq!((kinds(&f), f[0].severity), (vec!["gpu"], Severity::Problem));
        assert_eq!(f[0].fix, "Install NVIDIA's container toolkit");
        let f = run_checks(nvidia_ask, &[], &on(EngineKind::Apple, Os::Mac, &amd, &running));
        assert_eq!(kinds(&f), ["gpu"]);

        // Unread readiness stays quiet, and a DirectX request on Docker Desktop is what it can do.
        assert!(run_checks(nvidia_ask, &[], &facts_for(EngineKind::Docker)).is_empty());
        let dxg = "services:\n  ml:\n    image: x\n    devices: [/dev/dxg]\n";
        assert!(run_checks(dxg, &[], &on(EngineKind::Docker, Os::Windows, &amd, &desktop)).is_empty());
    }

    fn facts_for(kind: EngineKind) -> Facts {
        let mut f = facts();
        f.engine = kind;
        f
    }
}
