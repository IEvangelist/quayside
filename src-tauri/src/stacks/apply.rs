//! A compose project as its stack: its name, networks, volumes and container names, its host ports,
//! the variables that tell services where the others listen (which `apps::run_spec` gives each
//! container, so reading the file doesn't copy them into every service), and the same changes
//! written as a Compose override file, so `docker compose` runs the stack the way Quayside does.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

use super::{
    Domain, Stack,
    ports::{PortMap, Slot, Want},
};
use crate::engine::compose::{Port, Project, Service};

/// The worktree a stack's containers come from.
pub const LABEL_WORKTREE: &str = "dev.quayside.worktree";
/// The name local domains routes to a container (docs/specs/w3-local-domains.md).
pub const LABEL_DOMAIN: &str = "dev.quayside.domain";
/// Where a stack publishes a port the file gives no address: this computer only.
pub const LOOPBACK: &str = "127.0.0.1";
/// What the variables that tell services their ports start with.
pub const PORT_VAR: &str = "QUAYSIDE_PORT_";

/// What a stack makes of a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub name: String,
    /// The project name the compose file gives.
    pub base: String,
    /// The branch as part of a name: `feature/cart` is `feature-cart`.
    pub slug: String,
    pub repo: String,
    pub repo_name: String,
    pub worktree: String,
    /// The branch checked out now.
    pub branch: String,
    /// The branch the stack's names come from: the one it was made on.
    pub named_for: String,
    /// In the order the file lists them.
    pub ports: Vec<PortMap>,
    /// Local domains is on: each service gets a name under `.localhost`.
    pub domains: bool,
}

/// Each published port with a fixed host port, in the order the file lists them, with which of the
/// service's ports with the same container port and protocol it is.
pub fn wants(project: &Project) -> Vec<Want> {
    let mut out = Vec::new();
    for s in &project.services {
        each_fixed(s, |nth, p| {
            out.push(Want { service: s.name.clone(), container: p.container, protocol: p.protocol.clone(), nth, requested: p.host.unwrap_or_default() })
        });
    }
    out
}

fn each_fixed(s: &Service, mut f: impl FnMut(u16, &Port)) {
    let mut seen: Vec<(u16, &str)> = Vec::new();
    for p in s.ports.iter().filter(|p| p.host.is_some()) {
        let nth = seen.iter().filter(|(c, proto)| *c == p.container && *proto == p.protocol).count() as u16;
        seen.push((p.container, &p.protocol));
        f(nth, p);
    }
}

/// A service's name as an environment variable's: `web-ui` is `WEB_UI`.
fn upper(service: &str) -> String {
    service.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect()
}

/// The variables every service in a stack gets, which its compose file can use too: each service's
/// first published port as `QUAYSIDE_PORT_<SERVICE>`, and each port as
/// `QUAYSIDE_PORT_<SERVICE>_<CONTAINER PORT>`, with `_UDP` after a UDP one.
pub fn port_vars(ports: &[PortMap]) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut firsts = HashSet::new();
    for p in ports.iter().filter(|p| p.nth == 0) {
        let first = format!("{PORT_VAR}{}", upper(&p.service));
        let udp = if p.protocol.eq_ignore_ascii_case("udp") { "_UDP" } else { "" };
        vars.push((format!("{first}_{}{udp}", p.container), p.host.to_string()));
        if firsts.insert(first.clone()) {
            vars.push((first, p.host.to_string()));
        }
    }
    vars.sort();
    vars.dedup_by(|a, b| a.0 == b.0);
    vars
}

/// A part of a `.localhost` name: lowercase letters, digits and dashes.
fn label(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() { "x".into() } else { out.chars().take(63).collect::<String>().trim_end_matches('-').to_string() }
}

/// `<service>.<branch>.<project>.localhost`, the name local domains gives a stack's service.
pub fn domain_name(service: &str, slug: &str, base: &str) -> String {
    format!("{}.{}", label(service), domain_space(slug, base))
}

/// `<branch>.<project>.localhost`, which a stack's services are named under. A label there counts
/// for a stack's containers, though it's under the app it came from rather than its own project.
pub fn domain_space(slug: &str, base: &str) -> String {
    format!("{}.{}.localhost", label(slug), label(base))
}

/// The project with the stack's changes made.
pub fn apply(mut project: Project, plan: &Plan) -> Project {
    project.name = plan.name.clone();
    for n in project.networks.iter_mut().filter(|n| !n.external) {
        n.name = format!("{}_{}", plan.name, n.key);
    }
    for v in project.volumes.iter_mut().filter(|v| !v.external) {
        v.name = format!("{}_{}", plan.name, v.key);
    }
    let renamed: Vec<(String, String)> =
        project.services.iter().filter_map(|s| s.container_name.as_ref().map(|c| (c.clone(), format!("{c}-{}", plan.slug)))).collect();
    let host_of: HashMap<Slot<'_>, u16> = plan.ports.iter().map(|m| (m.slot(), m.host)).collect();
    let mut domains = Vec::new();
    for s in &mut project.services {
        if let Some((_, new)) = s.container_name.as_ref().and_then(|c| renamed.iter().find(|(old, _)| old == c)) {
            s.container_name = Some(new.clone());
        }
        let shared =
            s.extras.network_mode.as_deref().and_then(|m| m.strip_prefix("container:")).map(str::trim).and_then(|c| renamed.iter().find(|(old, _)| old == c));
        if let Some((_, new)) = shared {
            s.extras.network_mode = Some(format!("container:{new}"));
        }
        let mut hosts = Vec::new();
        each_fixed(s, |nth, p| hosts.push(host_of.get(&(s.name.as_str(), p.container, p.protocol.as_str(), nth)).copied()));
        for (p, host) in s.ports.iter_mut().filter(|p| p.host.is_some()).zip(hosts) {
            if let Some(host) = host {
                p.host = Some(host);
                p.host_ip.get_or_insert_with(|| LOOPBACK.to_string());
            }
        }
        if !s.labels.iter().any(|(k, _)| k == LABEL_WORKTREE) {
            s.labels.push((LABEL_WORKTREE.into(), plan.worktree.clone()));
        }
        if plan.domains && s.ports.iter().any(|p| p.host.is_some()) {
            let name = domain_name(&s.name, &plan.slug, &plan.base);
            if !s.labels.iter().any(|(k, _)| k == LABEL_DOMAIN) {
                s.labels.push((LABEL_DOMAIN.into(), name.clone()));
            }
            domains.push(Domain { service: s.name.clone(), name });
        }
    }
    project.stack = Some(Stack {
        base: plan.base.clone(),
        repo: plan.repo.clone(),
        repo_name: plan.repo_name.clone(),
        worktree: plan.worktree.clone(),
        branch: plan.branch.clone(),
        ports: plan.ports.clone(),
        domains,
        missing: false,
        named_for: plan.named_for.clone(),
    });
    project
}

/// A YAML double-quoted string.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A mapping key, quoted unless it's a plain name.
fn key(text: &str) -> String {
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if plain { text.to_string() } else { quoted(text) }
}

/// A port as Compose's short syntax writes it: `127.0.0.1:43000:80`, `[::1]:43000:80/udp`, `80`.
pub fn port_spec(p: &Port) -> String {
    let ip = p.host_ip.as_deref().map(|ip| if ip.contains(':') { format!("[{ip}]") } else { ip.to_string() });
    let proto = if p.protocol.eq_ignore_ascii_case("tcp") { String::new() } else { format!("/{}", p.protocol) };
    match (ip, p.host) {
        (Some(ip), Some(host)) => format!("{ip}:{host}:{}{proto}", p.container),
        (Some(ip), None) => format!("{ip}::{}{proto}", p.container),
        (None, Some(host)) => format!("{host}:{}{proto}", p.container),
        (None, None) => format!("{}{proto}", p.container),
    }
}

/// The stack's changes as a Compose override file, for a project `apply` made: merged after the
/// app's own files, it gives `docker compose` (2.24 or later, for `!override`) the stack's name,
/// ports, variables, labels, container names and network and volume names.
pub fn override_yaml(project: &Project) -> Option<String> {
    let stack = project.stack.as_ref()?;
    let mut out = String::new();
    let _ = writeln!(out, "# Quayside's stack for the worktree {} of {} ({}).", stack.branch, stack.repo_name, stack.worktree);
    out.push_str("# Merge it after the app's own compose files. !override needs Docker Compose 2.24 or later.\n");
    let _ = writeln!(out, "name: {}", quoted(&project.name));
    out.push_str("services:\n");
    let vars = port_vars(&stack.ports);
    for s in &project.services {
        let _ = writeln!(out, "  {}:", key(&s.name));
        if let Some(name) = &s.container_name {
            let _ = writeln!(out, "    container_name: {}", quoted(name));
        }
        if let Some(mode) = s.extras.network_mode.as_deref().filter(|m| m.starts_with("container:")) {
            let _ = writeln!(out, "    network_mode: {}", quoted(mode));
        }
        if stack.ports.iter().any(|m| m.service == s.name) {
            out.push_str("    ports: !override\n");
            for p in &s.ports {
                let _ = writeln!(out, "      - {}", quoted(&port_spec(p)));
            }
        }
        // A variable the file sets itself keeps the file's value, as it does when Quayside runs it.
        let heard: Vec<&(String, String)> = vars.iter().filter(|(k, _)| !s.environment.iter().any(|(own, _)| own == k)).collect();
        if !heard.is_empty() {
            out.push_str("    environment:\n");
            for (k, v) in heard {
                let _ = writeln!(out, "      {k}: {}", quoted(v));
            }
        }
        out.push_str("    labels:\n");
        for (k, v) in s.labels.iter().filter(|(k, _)| k == LABEL_WORKTREE || k == LABEL_DOMAIN) {
            let _ = writeln!(out, "      {k}: {}", quoted(v));
        }
    }
    for (section, items) in [
        ("networks", project.networks.iter().filter(|n| !n.external).map(|n| (&n.key, &n.name)).collect::<Vec<_>>()),
        ("volumes", project.volumes.iter().filter(|v| !v.external).map(|v| (&v.key, &v.name)).collect()),
    ] {
        if items.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{section}:");
        for (k, name) in items {
            let _ = writeln!(out, "  {}:\n    name: {}", key(k), quoted(name));
        }
    }
    Some(out)
}

/// A path for a command line, in double quotes when it has a space or a quote in it.
fn arg(text: &str) -> String {
    if text.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') { format!("\"{}\"", text.replace('"', "\\\"")) } else { text.to_string() }
}

/// The `docker compose` command that runs a stack from a terminal: the app's own files, then the
/// stack's override.
pub fn compose_command(project: &Project, override_file: &str) -> String {
    let files: Vec<&str> = if project.files.is_empty() { vec![project.file.as_str()] } else { project.files.iter().map(String::as_str).collect() };
    let mut command = format!("docker compose -p {}", project.name);
    for f in files.into_iter().chain([override_file]) {
        let _ = write!(command, " -f {}", arg(f));
    }
    command.push_str(" up -d");
    command
}
