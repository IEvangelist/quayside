//! Known networking mistakes, found from inspect data alone: no helper, no traffic.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};

use serde::Serialize;

use super::facts::{ContainerFacts, Published, Topology};
use crate::engine::model::EngineKind;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Problem,
    Warning,
    Note,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// Stable across refreshes, for keys and dismissals.
    pub id: String,
    pub kind: &'static str,
    pub severity: Severity,
    /// The containers it's about, by name.
    pub containers: Vec<String>,
    pub title: String,
    pub detail: String,
    pub fix: String,
    /// Config or a command that applies the fix, ready to copy.
    pub snippet: Option<String>,
}

pub fn cli_name(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::Wslc => "wslc",
        // Through Quayside's Docker API, which answers for Apple's containers, and Docker's own CLI
        // for its Windows engine.
        EngineKind::Docker | EngineKind::Apple | EngineKind::WindowsContainers => "docker",
        EngineKind::Podman => "podman",
    }
}

/// A host named inside a setting's value, like `db` in `postgres://u:p@db:5432/x`.
#[derive(Debug, Clone, PartialEq)]
pub struct HostRef {
    pub host: String,
    pub port: Option<u16>,
    /// Written as a URL (`scheme://…`), not a bare `host:port`.
    pub url: bool,
    /// Byte range of the host in the value, so a fix can replace just that.
    pub span: (usize, usize),
}

pub fn is_loopback(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost" || h.ends_with(".localhost") || h == "ip6-localhost" || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_wildcard(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "*" | "+" | "[::]")
}

fn plausible_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && (h.parse::<IpAddr>().is_ok()
            || (h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')) && h.chars().any(|c| c.is_ascii_alphabetic()) && !h.starts_with(['-', '.'])))
}

fn split_host_port(s: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = s.strip_prefix('[') {
        let end = rest.find(']')?;
        return Some((&rest[..end], rest[end + 1..].strip_prefix(':')));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h, Some(p))),
        _ => Some((s, None)),
    }
}

fn token_ref(token: &str, offset: usize) -> Option<HostRef> {
    if let Some(scheme_end) = token.find("://") {
        let scheme = &token[..scheme_end];
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) {
            return None;
        }
        let auth_start = scheme_end + 3;
        let rest = &token[auth_start..];
        let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
        let host_start = authority.rfind('@').map_or(0, |i| i + 1);
        let hostport = &authority[host_start..];
        let (host, port) = split_host_port(hostport)?;
        if !plausible_host(host) && !is_wildcard(host) {
            return None;
        }
        let begin = offset + auth_start + host_start + usize::from(hostport.starts_with('['));
        return Some(HostRef { host: host.to_string(), port: port.and_then(|p| p.parse().ok()), url: true, span: (begin, begin + host.len()) });
    }
    let (host, port) = split_host_port(token)?;
    let port: u16 = port?.parse().ok()?;
    if !plausible_host(host) {
        return None;
    }
    let begin = offset + usize::from(token.starts_with('['));
    Some(HostRef { host: host.to_string(), port: Some(port), url: false, span: (begin, begin + host.len()) })
}

/// Every URL host and `host:port` in a value. Comma-separated lists (brokers, seeds) each count.
pub fn host_refs(value: &str) -> Vec<HostRef> {
    let mut refs = Vec::new();
    let mut start = None;
    for (i, ch) in value.char_indices().chain(std::iter::once((value.len(), ' '))) {
        if ch.is_whitespace() || matches!(ch, ',' | ';' | '"' | '\'' | '(' | ')' | '<' | '>') {
            if let Some(s) = start.take()
                && let Some(r) = token_ref(&value[s..i], s)
            {
                refs.push(r);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    refs
}

fn upper(key: &str) -> String {
    key.to_ascii_uppercase()
}

/// Settings that tell a server where to listen rather than where to connect.
fn bind_key(key: &str) -> bool {
    let k = upper(key);
    matches!(k.as_str(), "HOST" | "URLS" | "ASPNETCORE_URLS" | "SERVER_HOST" | "LISTEN_HOST") || k.contains("BIND") || k.contains("LISTEN")
}

/// Settings whose bare value (no port, no scheme) is a host name.
fn address_key(key: &str) -> bool {
    let k = upper(key);
    k != "HOSTNAME" && ["HOST", "HOSTNAME", "ADDR", "ADDRESS", "SERVER", "SERVERS", "ENDPOINT", "URL", "URI", "DSN", "BROKER", "BROKERS"].iter().any(|s| k.ends_with(s))
}

fn skip_key(key: &str) -> bool {
    let k = upper(key);
    matches!(k.as_str(), "PATH" | "HOME" | "HOSTNAME" | "NO_PROXY" | "TERM" | "LANG") || k.contains("VERSION") || k.contains("IMAGE") || k.ends_with("_HASH")
}

/// The hosts a setting refers to, including a bare host for address-like keys (`DB_HOST=localhost`).
fn refs_in(key: &str, value: &str) -> Vec<HostRef> {
    let mut refs = host_refs(value);
    let bare = value.trim();
    if refs.is_empty() && address_key(key) && plausible_host(bare) {
        let begin = value.find(bare).unwrap_or(0);
        refs.push(HostRef { host: bare.to_string(), port: None, url: false, span: (begin, begin + bare.len()) });
    }
    refs
}

fn replace_span(value: &str, span: (usize, usize), with: &str) -> String {
    format!("{}{with}{}", &value[..span.0], &value[span.1..])
}

fn list(items: impl IntoIterator<Item = impl ToString>) -> String {
    let items: Vec<String> = items.into_iter().map(|i| i.to_string()).collect();
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{} and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

/// How to put `c` on `network`: a compose edit when both belong to the same app, else a command.
pub fn join_snippet(topo: &Topology, c: &ContainerFacts, network: &str) -> String {
    let net = topo.network(network);
    match (c.service.as_deref(), net.and_then(|n| n.compose_key.as_deref())) {
        (Some(service), Some(key)) if net.and_then(|n| n.project.as_deref()) == c.project.as_deref() && c.project.is_some() => {
            let mut keys: Vec<&str> = c.networks().filter_map(|n| topo.network(n).and_then(|f| f.compose_key.as_deref())).collect();
            keys.push(key);
            format!("services:\n  {service}:\n    networks: [{}]", keys.join(", "))
        }
        _ => format!("{} network connect {network} {}", cli_name(topo.kind), c.name),
    }
}

#[allow(clippy::too_many_arguments)]
fn finding(kind: &'static str, severity: Severity, containers: &[&ContainerFacts], key: &str, title: String, detail: String, fix: String, snippet: Option<String>) -> Finding {
    let names: Vec<String> = containers.iter().map(|c| c.name.clone()).collect();
    Finding { id: format!("{kind}:{}:{key}", names.join("+")), kind, severity, containers: names, title, detail, fix, snippet }
}

/// Containers `c` can reach by name that declare `port`, preferring its own app.
fn peer_with_port<'a>(topo: &'a Topology, c: &ContainerFacts, port: u16) -> Option<&'a ContainerFacts> {
    let mut peers: Vec<&ContainerFacts> = topo
        .containers
        .iter()
        .filter(|p| p.id != c.id && p.known_ports().contains(&port) && p.networks().any(|n| c.on(n).is_some() && topo.dns_on(n)))
        .collect();
    peers.sort_by_key(|p| (p.project != c.project, p.name.clone()));
    peers.first().copied()
}

fn env_checks(topo: &Topology, c: &ContainerFacts, out: &mut Vec<Finding>) {
    let shares_namespace = c.network_mode.as_deref().is_some_and(|m| m.starts_with("container:") || m.starts_with("service:"));
    let only_internal = !c.attachments.is_empty() && c.networks().all(|n| topo.internal(n));
    let mut external_reported = false;
    for (key, value) in &c.env {
        if skip_key(key) {
            continue;
        }
        for r in refs_in(key, value) {
            let known = !topo.by_name_anywhere(&r.host, c.project.as_deref()).is_empty();
            if !r.url && !(is_loopback(&r.host) || address_key(key) || known) {
                continue;
            }
            if is_loopback(&r.host) {
                if shares_namespace {
                    continue;
                }
                if bind_key(key) {
                    let fixed = replace_span(value, r.span, "0.0.0.0");
                    out.push(finding(
                        "loopback-bind",
                        Severity::Warning,
                        &[c],
                        key,
                        format!("{} may listen on {} only", c.label(), r.host),
                        format!("{key}={value} tells the server to listen on the loopback address, so other containers and published ports can't reach it."),
                        "Listen on all addresses instead.".into(),
                        Some(format!("{key}={fixed}")),
                    ));
                    continue;
                }
                if r.port.is_some_and(|p| c.known_ports().contains(&p)) {
                    continue;
                }
                let peer = r.port.and_then(|p| peer_with_port(topo, c, p));
                let (fix, snippet) = match peer {
                    Some(p) => {
                        let fixed = replace_span(value, r.span, p.label());
                        (format!("Use {}'s name instead; it listens on port {}.", p.label(), r.port.unwrap_or_default()), Some(format!("{key}={fixed}")))
                    }
                    None => ("Use the other service's container or service name instead of localhost.".into(), None),
                };
                out.push(finding(
                    "localhost-reference",
                    Severity::Warning,
                    &[c],
                    key,
                    format!("{key} points at {}", r.host),
                    format!("Inside a container, {} is the container itself, so {} is calling itself rather than another service.", r.host, c.label()),
                    fix,
                    snippet,
                ));
                continue;
            }
            if is_wildcard(&r.host) || r.host.parse::<IpAddr>().is_ok() {
                continue;
            }
            let reachable = topo.by_name_from(c, &r.host);
            if let Some((target, _)) = reachable.first() {
                let ports = target.known_ports();
                if let Some(port) = r.port.filter(|p| !ports.is_empty() && !ports.contains(p)) {
                    out.push(finding(
                        "reference-port",
                        Severity::Warning,
                        &[c],
                        key,
                        format!("{key} uses port {port}, but {} listens on {}", target.label(), list(&ports)),
                        format!("{} declares port {} and not {port}, so the connection will likely be refused.", target.label(), list(&ports)),
                        format!("Use port {} instead.", ports.iter().next().copied().unwrap_or_default()),
                        None,
                    ));
                }
                continue;
            }
            if let Some(target) = topo.by_name_anywhere(&r.host, c.project.as_deref()).into_iter().find(|t| t.id != c.id) {
                let shared = topo.shared(c, target);
                if !shared.is_empty() {
                    out.push(finding(
                        "no-dns",
                        Severity::Problem,
                        &[c, target],
                        key,
                        format!("{key} points at {}, which can't be found by name", r.host),
                        format!(
                            "{} and {} share only {}, and the engine's default network doesn't give containers names.",
                            c.label(),
                            target.label(),
                            list(&shared)
                        ),
                        "Put both on a network you create; containers there can find each other by name.".into(),
                        Some(format!("{cli} network create app-net\n{cli} network connect app-net {}\n{cli} network connect app-net {}", c.name, target.name, cli = cli_name(topo.kind))),
                    ));
                } else {
                    let join: Vec<&str> = target.networks().filter(|n| topo.dns_on(n)).collect();
                    let first = join.first().copied().unwrap_or_default();
                    out.push(finding(
                        "not-shared",
                        Severity::Problem,
                        &[c, target],
                        key,
                        format!("{key} points at {}, which {} can't reach", r.host, c.label()),
                        format!(
                            "{} is on {}, and {} isn't on any of them, so the name doesn't resolve.",
                            target.label(),
                            list(join.iter().map(|n| topo.describe_network(n))),
                            c.label()
                        ),
                        format!("Connect {} to {}.", c.label(), topo.describe_network(first)),
                        (!first.is_empty()).then(|| join_snippet(topo, c, first)),
                    ));
                }
                continue;
            }
            if !r.host.contains('.') && r.url {
                out.push(finding(
                    "unknown-host",
                    Severity::Warning,
                    &[c],
                    key,
                    format!("{key} points at {}, which no container answers to", r.host),
                    format!("No container on {}'s networks is named {} or uses it as an alias.", c.label(), r.host),
                    "Check the name, or start the service that should answer to it.".into(),
                    None,
                ));
                continue;
            }
            if r.host.contains('.') && only_internal && !external_reported {
                external_reported = true;
                out.push(finding(
                    "internal-egress",
                    Severity::Warning,
                    &[c],
                    key,
                    format!("{} can't reach {}", c.label(), r.host),
                    format!(
                        "{key} points outside, but {} is only on internal {}, which have no route to the internet.",
                        c.label(),
                        if c.attachments.len() == 1 { "network" } else { "networks" }
                    ),
                    "Connect it to a network that isn't internal as well, or set internal: false.".into(),
                    None,
                ));
            }
        }
    }
}

/// Environment settings that name the port a server listens on.
fn listen_port(key: &str, value: &str) -> Option<u16> {
    let k = upper(key);
    if matches!(k.as_str(), "PORT" | "HTTP_PORT" | "SERVER_PORT" | "APP_PORT" | "ASPNETCORE_HTTP_PORTS") {
        return value.split([',', ';']).next()?.trim().parse().ok();
    }
    if bind_key(key) {
        return host_refs(value).first().and_then(|r| r.port);
    }
    None
}

fn port_checks(topo: &Topology, c: &ContainerFacts, out: &mut Vec<Finding>) {
    let tcp: Vec<&Published> = c.published.iter().filter(|p| p.protocol == "tcp").collect();
    let mut seen = BTreeSet::new();
    for p in &tcp {
        if !seen.insert(p.container_port) {
            continue;
        }
        if !c.image_ports.is_empty() && !c.image_ports.contains(&p.container_port) {
            let want = c.image_ports.iter().next().copied().unwrap_or_default();
            out.push(finding(
                "port-mismatch",
                Severity::Warning,
                &[c],
                &p.container_port.to_string(),
                format!("Port {} goes to {}, but the image listens on {}", p.host_port, p.container_port, list(&c.image_ports)),
                format!(
                    "{} publishes {}:{}, and {} declares {} {}. Requests to localhost:{} will be refused unless the app listens on {}.",
                    c.label(),
                    p.host_port,
                    p.container_port,
                    c.image,
                    if c.image_ports.len() == 1 { "port" } else { "ports" },
                    list(&c.image_ports),
                    p.host_port,
                    p.container_port
                ),
                format!("Publish {}:{want} instead.", p.host_port),
                Some(format!("ports:\n  - \"{}:{want}\"", p.host_port)),
            ));
        }
    }
    if let Some((key, port)) = c.env.iter().find_map(|(k, v)| listen_port(k, v).map(|p| (k, p)))
        && !tcp.is_empty()
        && !tcp.iter().any(|p| p.container_port == port)
        && !c.image_ports.contains(&tcp[0].container_port)
    {
        let p = tcp[0];
        out.push(finding(
            "env-port-mismatch",
            Severity::Warning,
            &[c],
            key,
            format!("{} listens on {port}, but port {} goes to {}", c.label(), p.host_port, p.container_port),
            format!("{key} sets the server's port to {port}, while {} publishes {}:{}.", c.label(), p.host_port, p.container_port),
            format!("Publish {}:{port} instead.", p.host_port),
            Some(format!("ports:\n  - \"{}:{port}\"", p.host_port)),
        ));
    }
    if !tcp.is_empty() && !c.attachments.is_empty() && c.networks().all(|n| topo.internal(n)) {
        out.push(finding(
            "internal-published",
            Severity::Warning,
            &[c],
            "ports",
            format!("{}'s published ports aren't reachable", c.label()),
            format!("{} is only on internal networks, and engines don't publish ports for those.", c.label()),
            "Connect it to a network that isn't internal as well.".into(),
            None,
        ));
    }
}

fn overlaps(a: Option<&str>, b: Option<&str>) -> bool {
    let any = |ip: Option<&str>| ip.is_none_or(|ip| ip.is_empty() || is_wildcard(ip));
    any(a) || any(b) || a == b
}

/// Containers publishing one host port, with the host address each binds.
type PortUsers<'a> = Vec<(&'a ContainerFacts, Option<&'a str>)>;

fn conflict_checks(topo: &Topology, in_use: &BTreeSet<u16>, out: &mut Vec<Finding>) {
    let mut by_port: BTreeMap<(u16, &str), PortUsers> = BTreeMap::new();
    for c in &topo.containers {
        for p in &c.published {
            let entry = by_port.entry((p.host_port, p.protocol.as_str())).or_default();
            if !entry.iter().any(|(x, ip)| x.id == c.id && *ip == p.host_ip.as_deref()) {
                entry.push((c, p.host_ip.as_deref()));
            }
        }
    }
    for ((port, protocol), users) in &by_port {
        for (i, (a, a_ip)) in users.iter().enumerate() {
            for (b, b_ip) in users.iter().skip(i + 1) {
                if a.id == b.id || !overlaps(*a_ip, *b_ip) || (a.running && b.running) {
                    continue;
                }
                let suffix = if *protocol == "tcp" { String::new() } else { format!("/{protocol}") };
                out.push(finding(
                    "port-conflict",
                    Severity::Warning,
                    &[*a, *b],
                    &format!("{port}{suffix}"),
                    format!("{} and {} both publish port {port}{suffix}", a.label(), b.label()),
                    "Only one container can use a host port at a time, so whichever starts second will fail.".into(),
                    format!("Change the host port of one of them, like {}:{port}.", port.saturating_add(1)),
                    None,
                ));
            }
        }
        if *protocol == "tcp" && in_use.contains(port) && !users.iter().any(|(c, _)| c.running) {
            for (c, _) in users {
                out.push(finding(
                    "port-in-use",
                    Severity::Warning,
                    &[*c],
                    &port.to_string(),
                    format!("Port {port} is already in use on this PC"),
                    format!("Another program is listening on localhost:{port}, so {} can't publish it when it starts.", c.label()),
                    "Stop the other program, or publish a different host port.".into(),
                    None,
                ));
            }
        }
    }
}

fn alias_checks(topo: &Topology, out: &mut Vec<Finding>) {
    for network in &topo.networks {
        if !network.dns {
            continue;
        }
        let mut names: BTreeMap<String, Vec<&ContainerFacts>> = BTreeMap::new();
        for c in topo.containers.iter().filter(|c| c.on(&network.name).is_some()) {
            let attachment = c.on(&network.name).expect("filtered");
            let own: BTreeSet<String> = attachment
                .aliases
                .iter()
                .filter(|a| !(a.len() >= 12 && c.id.starts_with(a.as_str())))
                .map(|a| a.to_ascii_lowercase())
                .chain([c.name.to_ascii_lowercase()])
                .collect();
            for name in own {
                names.entry(name).or_default().push(c);
            }
        }
        for (name, holders) in names {
            // Replicas of one Compose service share its name on purpose.
            let groups: BTreeSet<(Option<&str>, Option<&str>, &str)> = holders
                .iter()
                .map(|c| if c.service.is_some() { (c.project.as_deref(), c.service.as_deref(), "") } else { (None, None, c.id.as_str()) })
                .collect();
            if groups.len() < 2 {
                continue;
            }
            out.push(finding(
                "duplicate-alias",
                Severity::Warning,
                &holders,
                &format!("{}:{name}", network.name),
                format!("{} containers answer to {name}", holders.len()),
                format!("On {}, {} all answer to {name}, so lookups alternate between them.", topo.describe_network(&network.name), list(holders.iter().map(|c| c.label()))),
                "Give each one a different alias, or take the name off the ones that shouldn't have it.".into(),
                None,
            ));
        }
    }
}

/// Every known-failure finding across the engine, most serious first. `in_use` holds host ports
/// something outside the engine is already listening on.
pub fn check(topo: &Topology, in_use: &BTreeSet<u16>) -> Vec<Finding> {
    let mut out = Vec::new();
    for c in &topo.containers {
        env_checks(topo, c, &mut out);
        port_checks(topo, c, &mut out);
    }
    conflict_checks(topo, in_use, &mut out);
    alias_checks(topo, &mut out);
    super::traefik::check(topo, &mut out);
    let mut seen = BTreeSet::new();
    out.retain(|f| seen.insert(f.id.clone()));
    out.sort_by(|a, b| a.severity.cmp(&b.severity).then_with(|| a.containers.cmp(&b.containers)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netdiag::facts::{Attachment, tests::storefront};

    fn kinds(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|f| f.kind).collect()
    }

    fn with_env(topo: &mut Topology, name: &str, key: &str, value: &str) {
        topo.containers.iter_mut().find(|c| c.name == name).unwrap().env.push((key.into(), value.into()));
    }

    #[test]
    fn host_refs_find_urls_lists_and_bare_hosts() {
        let refs = host_refs("postgres://shop:demo@localhost:5432/shop");
        assert_eq!(refs, [HostRef { host: "localhost".into(), port: Some(5432), url: true, span: (21, 30) }]);
        let brokers = host_refs("kafka-1:9092,kafka-2:9092");
        assert_eq!(brokers.iter().map(|r| r.host.as_str()).collect::<Vec<_>>(), ["kafka-1", "kafka-2"]);
        assert_eq!(host_refs("http://[::1]:8080/x")[0].host, "::1");
        assert!(host_refs("node:22-alpine").is_empty());
        assert!(host_refs("12:30").is_empty());
        assert_eq!(refs_in("DB_HOST", "localhost")[0].host, "localhost");
        assert!(refs_in("GREETING", "localhost").is_empty());
    }

    #[test]
    fn the_storefront_demo_is_clean() {
        assert!(check(&storefront(), &BTreeSet::new()).is_empty());
    }

    #[test]
    fn localhost_database_url_suggests_the_service_name() {
        let mut t = storefront();
        with_env(&mut t, "storefront-api-1", "DATABASE_URL", "postgres://shop:demo@localhost:5432/shop");
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["localhost-reference"]);
        assert_eq!(f[0].snippet.as_deref(), Some("DATABASE_URL=postgres://shop:demo@db:5432/shop"));
        assert_eq!(f[0].containers, ["storefront-api-1"]);
    }

    #[test]
    fn loopback_bind_settings_are_flagged_but_wildcards_are_not() {
        let mut t = storefront();
        with_env(&mut t, "storefront-api-1", "HOST", "127.0.0.1");
        with_env(&mut t, "storefront-web-1", "ASPNETCORE_URLS", "http://+:80");
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["loopback-bind"]);
        assert_eq!(f[0].snippet.as_deref(), Some("HOST=0.0.0.0"));
    }

    #[test]
    fn references_across_unshared_networks_name_the_network_to_join() {
        let mut t = storefront();
        with_env(&mut t, "storefront-web-1", "API_URL", "http://db:5432");
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["not-shared"]);
        assert!(f[0].fix.contains("storefront_backend (Compose network “backend”)"));
        assert_eq!(f[0].snippet.as_deref(), Some("services:\n  web:\n    networks: [frontend, backend]"));
    }

    #[test]
    fn default_bridge_gives_no_names() {
        let mut t = storefront();
        for c in t.containers.iter_mut().filter(|c| c.name == "storefront-web-1" || c.name == "storefront-cache-1") {
            c.attachments.push(Attachment { network: "bridge".into(), ip: None, gateway: None, aliases: vec![] });
        }
        with_env(&mut t, "storefront-web-1", "REDIS", "redis://storefront-cache-1:6379");
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["no-dns"]);
        assert!(f[0].snippet.as_deref().unwrap().starts_with("wslc network create"));
    }

    #[test]
    fn wrong_ports_are_flagged() {
        let mut t = storefront();
        with_env(&mut t, "storefront-api-1", "DATABASE_URL", "postgres://db:5433/shop");
        let web = t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap();
        web.published[0].container_port = 8080;
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["reference-port", "port-mismatch"]);
        assert_eq!(f[1].snippet.as_deref(), Some("ports:\n  - \"18081:80\""));

        let mut t = storefront();
        with_env(&mut t, "storefront-api-1", "PORT", "3000");
        assert_eq!(kinds(&check(&t, &BTreeSet::new())), ["env-port-mismatch"]);
    }

    #[test]
    fn host_port_conflicts_and_ports_in_use() {
        let mut t = storefront();
        let mut old = t.find("storefront-web-1").unwrap().clone();
        old.id = "cc33".into();
        old.name = "old-web".into();
        old.service = None;
        old.project = None;
        old.running = false;
        old.attachments.clear();
        old.published[0].host_ip = None;
        old.published[0].host_port = 18081;
        t.containers.push(old);
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["port-conflict"]);

        t.containers.last_mut().unwrap().published[0].host_port = 9999;
        assert_eq!(kinds(&check(&t, &BTreeSet::from([9999]))), ["port-in-use"]);
    }

    #[test]
    fn internal_networks_block_the_internet_and_publishing() {
        let mut t = storefront();
        t.networks.iter_mut().find(|n| n.name == "storefront_backend").unwrap().internal = true;
        with_env(&mut t, "storefront-db-1", "BACKUP_URL", "https://backups.example.com/upload");
        let db = t.containers.iter_mut().find(|c| c.name == "storefront-db-1").unwrap();
        db.published.push(Published { host_ip: None, host_port: 15432, container_port: 5432, protocol: "tcp".into() });
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["internal-egress", "internal-published"]);
    }

    #[test]
    fn duplicate_aliases_but_not_replicas() {
        let mut t = storefront();
        let cache = t.containers.iter_mut().find(|c| c.name == "storefront-cache-1").unwrap();
        cache.attachments[0].aliases.push("db".into());
        let f = check(&t, &BTreeSet::new());
        assert_eq!(kinds(&f), ["duplicate-alias"]);
        assert_eq!(f[0].containers.len(), 2);

        let mut t = storefront();
        let mut replica = t.find("storefront-db-1").unwrap().clone();
        replica.id = "dd44".into();
        replica.name = "storefront-db-2".into();
        t.containers.push(replica);
        assert!(check(&t, &BTreeSet::new()).is_empty());
    }
}
