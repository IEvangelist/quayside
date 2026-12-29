//! Which name opens which container port. Every running container that publishes a web port on
//! this computer gets `<container>.localhost`; a service in a Compose app also gets
//! `<service>.<project>.localhost`; and a `dev.quayside.domain` label adds names of its own, such
//! as `docs.web.localhost`, `*.web.localhost` for every name under it, or `api.web.localhost:3000`
//! for one port of several. When two containers want one name, an app's service name beats a
//! container's name, which beats a label, and the first by name wins a tie: the first replica of a
//! service, say.
//!
//! A label names hosts only in its container's own space: under its app's name
//! (`<project>.localhost`), its stack's when Parallel stacks made it, or its own container name.
//! And only labels the container set count: an image's labels are anyone's to write, so a
//! `dev.quayside.domain` or Compose label with the value its image gives is ignored (`own_labels`).

use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::engine::model::{Container, ContainerState, EngineKind};

/// Every name ends with this, and only names that do are routed, signed or answered for.
pub const SUFFIX: &str = ".localhost";
/// The label that adds names of its own: one or more, separated by commas or spaces.
pub const LABEL: &str = "dev.quayside.domain";
/// Compose's labels naming the app and the service a container runs.
const COMPOSE_PROJECT: &str = "com.docker.compose.project";
const COMPOSE_SERVICE: &str = "com.docker.compose.service";
/// The most names one label may add.
const MAX_LABEL_NAMES: usize = 8;
/// The most routes a table holds; far more than any engine runs.
const MAX_ROUTES: usize = 2000;
/// A whole name, as DNS allows.
const MAX_NAME: usize = 253;

/// Container ports that usually serve a web page, best first. A container that publishes one of
/// these gets its names on it.
const WEB: &[u16] =
    &[80, 8080, 3000, 5173, 4200, 8000, 5000, 8888, 18888, 8081, 4000, 3001, 9000, 1313, 4321, 5500, 8501, 7860, 8025, 9001, 15672, 5601, 16686, 9090, 8983];
/// Container ports that don't serve a web page: databases, brokers, TLS and gRPC. They're never
/// picked on their own; a label can still name one.
const NOT_WEB: &[u16] = &[
    22, 25, 53, 110, 143, 443, 465, 587, 993, 995, 1433, 1521, 1883, 2181, 2375, 2376, 3306, 4222, 4317, 5432, 5671, 5672, 6379, 6380, 7000, 7001, 8443, 9042,
    9092, 9093, 9300, 11211, 26257, 27017, 27018, 50051, 61616,
];

/// Where a name comes from, strongest first.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Service,
    Container,
    Label,
}

/// One name and the container port it opens.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    /// `web.shop.localhost`, or `*.docs.localhost` for every name under `docs.localhost`.
    pub name: String,
    pub source: Source,
    pub container_id: String,
    pub container: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub container_port: u16,
    pub host_port: u16,
    /// The loopback address the proxy sends its requests to, such as `127.0.0.1:8080`.
    pub upstream: SocketAddr,
}

/// A name two containers wanted, and which one has it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub name: String,
    /// The container that didn't get it.
    pub container: String,
    /// The container that has it.
    pub kept_for: String,
}

/// A `dev.quayside.domain` label Quayside couldn't use, and why.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub container: String,
    pub text: String,
}

/// Every route for one engine's containers, with what got in the way.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub engine: Option<EngineKind>,
    /// Sorted by name.
    pub routes: Vec<Route>,
    pub conflicts: Vec<Conflict>,
    pub problems: Vec<Problem>,
    exact: HashMap<String, usize>,
    /// `.docs.localhost` for `*.docs.localhost`, longest first.
    wildcards: Vec<(String, usize)>,
}

impl Table {
    /// The route for a host name, lowercase and without a port: the name itself, else the nearest
    /// wildcard above it.
    pub fn lookup(&self, host: &str) -> Option<&Route> {
        if let Some(&at) = self.exact.get(host) {
            return self.routes.get(at);
        }
        self.wildcards.iter().find(|(suffix, _)| host.ends_with(suffix.as_str()) && host.len() > suffix.len()).and_then(|(_, at)| self.routes.get(*at))
    }

    /// The names, for a page that lists them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.routes.iter().map(|r| r.name.as_str())
    }

    /// Changes whenever what the table routes, or reports, changes.
    pub fn signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.engine.map(|e| e as u8).hash(&mut hasher);
        for r in &self.routes {
            (&r.name, &r.container_id, &r.container, r.container_port, r.host_port, r.upstream).hash(&mut hasher);
        }
        for c in &self.conflicts {
            (&c.name, &c.container).hash(&mut hasher);
        }
        for p in &self.problems {
            (&p.container, &p.text).hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// A piece of a generated name: lowercase letters, digits and hyphens, at most 63 of them. Compose
/// names (`my_app`) and container names (`web.1`) keep their words, joined with hyphens.
pub fn dns_label(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if matches!(c, '-' | '_' | '.' | ' ') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(63).collect();
    let out = out.trim_end_matches('-');
    (!out.is_empty()).then(|| out.to_string())
}

fn valid_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// A name someone wrote, such as a label's value, checked and made whole: lowercase, ending in
/// `.localhost` (added when it's missing), with at least one name before it. `*.` in front is a
/// wildcard when `wildcard` allows it.
pub fn normalize(text: &str, wildcard: bool) -> Result<String, String> {
    let shown: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    let mut name = text.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return Err("A name can't be empty.".into());
    }
    if name == "localhost" {
        return Err("localhost itself is this computer. Give a name under it, such as web.localhost.".into());
    }
    if !name.ends_with(SUFFIX) {
        name.push_str(SUFFIX);
    }
    let (star, rest) = match name.strip_prefix("*.") {
        Some(rest) if wildcard => (true, rest),
        Some(_) => return Err(format!("{shown} has a wildcard, which only a label can give.")),
        None => (false, name.as_str()),
    };
    if rest == "localhost" {
        return Err(format!("{shown} would take every .localhost name. Put a name before it, such as *.docs.localhost."));
    }
    if rest.len() > MAX_NAME || !rest.split('.').all(valid_label) {
        return Err(format!("{shown} isn't a name: use letters, digits and hyphens between dots, at most 63 to a part."));
    }
    Ok(if star { format!("*.{rest}") } else { rest.to_string() })
}

/// Whether Quayside routes and signs `host`: a valid name under `.localhost`, or `localhost` itself.
pub fn is_local(host: &str) -> bool {
    host == "localhost" || (host.ends_with(SUFFIX) && normalize(host, false).is_ok_and(|n| n == host))
}

/// One name from a label, and the container port it asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub port: Option<u16>,
}

/// What a container's labels say once its image's are taken out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labels {
    /// Its own `dev.quayside.domain`.
    pub domain: Option<String>,
    /// Its Compose project and service are its own, so it's a service in an app.
    pub compose: bool,
    /// Labels its image set, which count for nothing.
    pub ignored: Vec<&'static str>,
}

/// A container's labels without the ones its image set. A container has its image's labels with
/// its own laid over them, so a label with the image's value came from the image: Compose's
/// `labels:` and `docker run --label` count, a Dockerfile's `LABEL` doesn't.
pub fn own_labels(container: &Map<String, Value>, image: &Map<String, Value>) -> Labels {
    fn own<'a>(container: &'a Map<String, Value>, image: &Map<String, Value>, key: &'static str, ignored: &mut Vec<&'static str>) -> Option<&'a str> {
        let value = container.get(key).and_then(Value::as_str)?;
        if image.get(key).and_then(Value::as_str) == Some(value) {
            ignored.push(key);
            return None;
        }
        Some(value)
    }
    let mut ignored = Vec::new();
    let domain = own(container, image, LABEL, &mut ignored).map(|v| v.chars().take(1024).collect());
    let project = own(container, image, COMPOSE_PROJECT, &mut ignored);
    let service = own(container, image, COMPOSE_SERVICE, &mut ignored);
    Labels { domain, compose: project.is_some() && service.is_some(), ignored }
}

/// What Quayside read about the containers besides their list: each one's labels, by ID, for the
/// ones it has inspected, and the space Parallel stacks names each of its stacks under, by project.
/// A container that isn't in `labels` gets only its container's name until it's read.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub labels: HashMap<String, Labels>,
    /// `feature-cart.shop.localhost` for the stack `shop-feature-cart`.
    pub stacks: HashMap<String, String>,
}

/// Whether `name` (a wildcard too) is `space` or under it.
fn within(name: &str, space: &str) -> bool {
    let name = name.strip_prefix("*.").unwrap_or(name);
    name == space || name.strip_suffix(space).is_some_and(|rest| rest.ends_with('.'))
}

/// A label's names, and what was wrong with the rest.
pub fn parse_label(value: &str) -> (Vec<Wanted>, Vec<String>) {
    let mut wanted = Vec::new();
    let mut problems = Vec::new();
    for item in value.split([',', ' ', ';']).map(str::trim).filter(|s| !s.is_empty()) {
        if wanted.len() == MAX_LABEL_NAMES {
            problems.push(format!("A label can give at most {MAX_LABEL_NAMES} names, so the rest are left out."));
            break;
        }
        let (name, port) = match item.rsplit_once(':') {
            Some((name, port)) => match port.parse::<u16>() {
                Ok(port) if port > 0 => (name, Some(port)),
                _ => {
                    problems.push(format!("{} has a port that isn't one.", item.chars().filter(|c| !c.is_control()).take(80).collect::<String>()));
                    continue;
                }
            },
            None => (item, None),
        };
        match normalize(name, true) {
            Ok(name) if !wanted.iter().any(|w: &Wanted| w.name == name) => wanted.push(Wanted { name, port }),
            Ok(_) => {}
            Err(e) => problems.push(e),
        }
    }
    (wanted, problems)
}

/// A published TCP port this computer can reach over loopback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reachable {
    container_port: u16,
    host_port: u16,
    upstream: SocketAddr,
}

fn reachable(c: &Container) -> Vec<Reachable> {
    let mut out: Vec<Reachable> = Vec::new();
    for p in &c.ports {
        let (Some(host_port), Some(crate::endpoints::Protocol::Tcp)) = (p.host_port.filter(|p| *p != 0), crate::endpoints::Protocol::parse(&p.protocol)) else {
            continue;
        };
        let (_, _, check) = crate::endpoints::address(p.host_ip.as_deref(), host_port);
        let Some(upstream) = check.and_then(|c| c.parse::<SocketAddr>().ok()) else { continue };
        // One binding per address family is one port; IPv4 answers first.
        match out.iter_mut().find(|r| r.container_port == p.container_port) {
            Some(r) if r.upstream.is_ipv6() && upstream.is_ipv4() => *r = Reachable { container_port: p.container_port, host_port, upstream },
            Some(_) => {}
            None => out.push(Reachable { container_port: p.container_port, host_port, upstream }),
        }
    }
    out
}

/// The port a container's names open: the one that looks most like a web page. None when every
/// port it publishes is a database, a broker or TLS.
fn web_port(ports: &[Reachable]) -> Option<Reachable> {
    ports
        .iter()
        .filter(|p| !NOT_WEB.contains(&p.container_port))
        .min_by_key(|p| WEB.iter().position(|w| *w == p.container_port).map_or(1000 + u32::from(p.container_port), |i| i as u32))
        .copied()
}

struct Claim {
    name: String,
    source: Source,
    container: usize,
    port: Reachable,
}

/// What a problem says about labels a container's image set.
fn ignored_text(keys: &[&str]) -> String {
    let mut text = Vec::new();
    if keys.contains(&LABEL) {
        text.push(format!("Its image sets {LABEL}, which only counts when the container sets it: in Compose's labels or with docker run --label."));
    }
    if keys.iter().any(|k| *k != LABEL) {
        text.push("Its image sets Compose's labels, which only count when Compose sets them, so it gets no service name.".to_string());
    }
    text.join(" ")
}

/// What a problem says about a label's name outside its container's spaces.
fn outside_text(name: &str, spaces: &[String]) -> String {
    match spaces {
        [] => format!("{LABEL}: This container's name can't be part of a host name, so its label names nothing and {name} was left out."),
        _ => format!("{LABEL}: A label can only name hosts under {}, so {name} was left out.", spaces.join(" or ")),
    }
}

/// The routes for one engine's containers, with what Quayside read about them besides their list.
pub fn build(engine: Option<EngineKind>, containers: &[Container], known: &Known) -> Table {
    let unread = Labels::default();
    let mut claims: Vec<Claim> = Vec::new();
    let mut problems = Vec::new();
    // Each container's app and service, when its Compose labels are its own, and the spaces its
    // label may name hosts in.
    let mut apps: Vec<Option<(&str, &str)>> = vec![None; containers.len()];
    let mut spaces: Vec<Vec<String>> = vec![Vec::new(); containers.len()];
    for (i, c) in containers.iter().enumerate() {
        if c.state != ContainerState::Running {
            continue;
        }
        let labels = known.labels.get(&c.id).unwrap_or(&unread);
        apps[i] = c.compose_project.as_deref().zip(c.compose_service.as_deref()).filter(|_| labels.compose);
        if !labels.ignored.is_empty() {
            problems.push(Problem { container: c.name.clone(), text: ignored_text(&labels.ignored) });
        }
        if let Some((project, _)) = apps[i] {
            spaces[i].extend(dns_label(project).map(|p| format!("{p}{SUFFIX}")));
            spaces[i].extend(known.stacks.get(project).cloned());
        }
        spaces[i].extend(dns_label(&c.name).map(|n| format!("{n}{SUFFIX}")));
        let ports = reachable(c);
        let web = web_port(&ports);
        if let Some(value) = &labels.domain {
            let (wanted, bad) = parse_label(value);
            problems.extend(bad.into_iter().map(|text| Problem { container: c.name.clone(), text: format!("{LABEL}: {text}") }));
            for w in wanted {
                let port = match w.port {
                    Some(port) => match ports.iter().find(|p| p.container_port == port) {
                        Some(p) => *p,
                        None => {
                            problems.push(Problem {
                                container: c.name.clone(),
                                text: format!("{LABEL}: {} names port {port}, which {} doesn't publish on this computer.", w.name, c.name),
                            });
                            continue;
                        }
                    },
                    None => match web.or_else(|| ports.first().copied()) {
                        Some(p) => p,
                        None => {
                            problems.push(Problem { container: c.name.clone(), text: format!("{LABEL}: {} publishes no port on this computer.", c.name) });
                            break;
                        }
                    },
                };
                claims.push(Claim { name: w.name, source: Source::Label, container: i, port });
            }
        }
        let Some(port) = web else { continue };
        if let Some((project, service)) = apps[i].and_then(|(p, s)| dns_label(p).zip(dns_label(s))) {
            let name = format!("{service}.{project}{SUFFIX}");
            if name.len() <= MAX_NAME {
                claims.push(Claim { name, source: Source::Service, container: i, port });
            }
        }
        if let Some(name) = dns_label(&c.name) {
            claims.push(Claim { name: format!("{name}{SUFFIX}"), source: Source::Container, container: i, port });
        }
    }
    claims.sort_by(|a, b| (a.source, natural(&containers[a.container].name)).cmp(&(b.source, natural(&containers[b.container].name))));

    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    let mut routes: Vec<Route> = Vec::new();
    let mut conflicts = Vec::new();
    for claim in claims {
        let c = &containers[claim.container];
        let app = apps[claim.container];
        let outside = claim.source == Source::Label && !spaces[claim.container].iter().any(|s| within(&claim.name, s));
        // A name another container generates is a conflict, whatever the label's space; one only
        // another label wants is first this label's problem.
        if let Some(&at) = taken.get(&claim.name)
            && !(outside && routes[at].source == Source::Label)
        {
            let holder = &routes[at];
            // A service's other replicas want its name too; that's no conflict.
            let replica = claim.source == Source::Service
                && holder.source == Source::Service
                && holder.app.as_deref() == app.map(|a| a.0)
                && holder.service.as_deref() == app.map(|a| a.1);
            if !replica && holder.container_id != c.id {
                conflicts.push(Conflict { name: claim.name, container: c.name.clone(), kept_for: holder.container.clone() });
            }
            continue;
        }
        if outside {
            problems.push(Problem { container: c.name.clone(), text: outside_text(&claim.name, &spaces[claim.container]) });
            continue;
        }
        if routes.len() == MAX_ROUTES {
            break;
        }
        taken.insert(claim.name.clone(), routes.len());
        routes.push(Route {
            name: claim.name,
            source: claim.source,
            container_id: c.id.clone(),
            container: c.name.clone(),
            app: app.map(|a| a.0.to_string()),
            service: app.map(|a| a.1.to_string()),
            container_port: claim.port.container_port,
            host_port: claim.port.host_port,
            upstream: claim.port.upstream,
        });
    }
    routes.sort_by(|a, b| a.name.cmp(&b.name));
    let (exact, wildcards) = index(&routes);
    Table { engine, routes, conflicts, problems, exact, wildcards }
}

/// Where each name is in `routes`: exact names, and wildcards longest first.
fn index(routes: &[Route]) -> (HashMap<String, usize>, Vec<(String, usize)>) {
    let exact = routes.iter().enumerate().filter(|(_, r)| !r.name.starts_with("*.")).map(|(i, r)| (r.name.clone(), i)).collect();
    let mut wildcards: Vec<(String, usize)> = routes.iter().enumerate().filter_map(|(i, r)| r.name.strip_prefix('*').map(|s| (s.to_string(), i))).collect();
    wildcards.sort_by_key(|w| std::cmp::Reverse(w.0.len()));
    (exact, wildcards)
}

impl Table {
    /// The routes `keep` returns, as it returns them, with the same conflicts and problems: a
    /// remote engine's names, each sent to its port's forward here (`remote`).
    pub fn keep(self, keep: impl FnMut(Route) -> Option<Route>) -> Table {
        let routes: Vec<Route> = self.routes.into_iter().filter_map(keep).collect();
        let (exact, wildcards) = index(&routes);
        Table { engine: self.engine, routes, conflicts: self.conflicts, problems: self.problems, exact, wildcards }
    }
}

/// Sorts `web-10` after `web-2`, so the first replica is the one with the lowest number.
fn natural(name: &str) -> Vec<(String, u64)> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut digits = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                parts.push((std::mem::take(&mut text), digits.parse().unwrap_or(u64::MAX)));
                digits.clear();
            }
            text.push(c);
        }
    }
    parts.push((text, if digits.is_empty() { 0 } else { digits.parse().unwrap_or(u64::MAX) }));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::model::PortBinding;

    fn port(ip: Option<&str>, host: u16, container: u16) -> PortBinding {
        PortBinding { host_ip: ip.map(str::to_string), host_port: Some(host), container_port: container, protocol: "tcp".into() }
    }

    pub(crate) fn container(id: &str, name: &str, ports: Vec<PortBinding>, app: Option<(&str, &str)>) -> Container {
        Container {
            id: id.into(),
            name: name.into(),
            image: "nginx:1.29-alpine".into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: "Up".into(),
            created_at: None,
            ports,
            compose_project: app.map(|a| a.0.into()),
            compose_service: app.map(|a| a.1.into()),
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    fn names(table: &Table) -> Vec<(&str, &str, u16)> {
        table.routes.iter().map(|r| (r.name.as_str(), r.container.as_str(), r.container_port)).collect()
    }

    /// Every container read, with the Compose labels it has as its own and `domains` as the
    /// `dev.quayside.domain` labels it set itself, by ID.
    pub(crate) fn read(list: &[Container], domains: &[(&str, &str)]) -> Known {
        let labels = list
            .iter()
            .map(|c| {
                let domain = domains.iter().find(|(id, _)| *id == c.id).map(|(_, v)| v.to_string());
                (c.id.clone(), Labels { domain, compose: c.compose_project.is_some(), ignored: Vec::new() })
            })
            .collect();
        Known { labels, stacks: HashMap::new() }
    }

    fn texts(table: &Table) -> Vec<String> {
        table.problems.iter().map(|p| format!("{}: {}", p.container, p.text)).collect()
    }

    #[test]
    fn services_and_containers_get_names_on_their_web_port() {
        let list = vec![
            container("a1", "shop-web-1", vec![port(Some("0.0.0.0"), 8080, 80)], Some(("shop", "web"))),
            container("a2", "shop-api-1", vec![port(None, 3000, 3000)], Some(("shop", "api"))),
            container("a3", "shop-db-1", vec![port(Some("127.0.0.1"), 15432, 5432)], Some(("shop", "db"))),
            container("a4", "aspire-dashboard", vec![port(Some("0.0.0.0"), 18888, 18888), port(Some("0.0.0.0"), 4317, 18889)], None),
            container("a5", "lan-only", vec![port(Some("192.168.1.20"), 9000, 80)], None),
        ];
        let table = build(Some(EngineKind::Docker), &list, &read(&list, &[]));
        assert_eq!(
            names(&table),
            [
                ("api.shop.localhost", "shop-api-1", 3000),
                ("aspire-dashboard.localhost", "aspire-dashboard", 18888),
                ("shop-api-1.localhost", "shop-api-1", 3000),
                ("shop-web-1.localhost", "shop-web-1", 80),
                ("web.shop.localhost", "shop-web-1", 80),
            ],
            "a database's port and a port on another address get no name"
        );
        let web = table.lookup("web.shop.localhost").unwrap();
        assert_eq!((web.host_port, web.upstream.to_string(), web.source), (8080, "127.0.0.1:8080".to_string(), Source::Service));
        assert_eq!((web.app.as_deref(), web.service.as_deref()), (Some("shop"), Some("web")));
        assert!(table.lookup("db.shop.localhost").is_none() && table.lookup("shop.localhost").is_none());

        let unread = build(Some(EngineKind::Docker), &list, &Known::default());
        assert!(unread.lookup("web.shop.localhost").is_none(), "a service's name waits until Quayside has read its labels");
        assert_eq!(unread.lookup("shop-web-1.localhost").map(|r| r.app.clone()), Some(None), "its container's name doesn't");
    }

    #[test]
    fn a_label_adds_names_wildcards_and_picks_a_port() {
        let list = vec![
            container("d1", "docs", vec![port(Some("127.0.0.1"), 4000, 4000), port(Some("127.0.0.1"), 35729, 35729)], None),
            container("g1", "grpc", vec![port(None, 50051, 50051)], None),
        ];
        let known = read(&list, &[("d1", "docs, *.docs.localhost, reload.docs.localhost:35729, nope.docs:99, -bad-"), ("g1", "rates.grpc:50051")]);
        let table = build(None, &list, &known);
        assert_eq!(
            names(&table),
            [
                ("*.docs.localhost", "docs", 4000),
                ("docs.localhost", "docs", 4000),
                ("rates.grpc.localhost", "grpc", 50051),
                ("reload.docs.localhost", "docs", 35729),
            ],
            "the gRPC port is never picked on its own, but a label can name it"
        );
        assert_eq!(table.lookup("en.docs.localhost").unwrap().name, "*.docs.localhost");
        assert_eq!(table.lookup("a.b.docs.localhost").unwrap().name, "*.docs.localhost");
        assert_eq!(table.lookup("reload.docs.localhost").unwrap().name, "reload.docs.localhost", "an exact name beats a wildcard");
        assert!(table.lookup("otherdocs.localhost").is_none());
        let problems = texts(&table);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("nope.docs.localhost names port 99, which docs doesn't publish")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("-bad-")), "{problems:?}");
    }

    #[test]
    fn services_beat_containers_beat_labels_and_replicas_dont_conflict() {
        let list = vec![
            container("w2", "shop-web-2", vec![port(None, 8082, 80)], Some(("shop", "web"))),
            container("w10", "shop-web-10", vec![port(None, 8090, 80)], Some(("shop", "web"))),
            container("w1", "shop-web-1", vec![port(None, 8081, 80)], Some(("shop", "web"))),
            container("x", "imposter", vec![port(None, 9999, 80)], None),
            container("y", "web.shop", vec![port(None, 7777, 80)], None),
        ];
        let table = build(None, &list, &read(&list, &[("x", "shop-web-1.localhost, web.shop.localhost")]));
        assert_eq!(table.lookup("web.shop.localhost").unwrap().container, "shop-web-1", "the first replica, counting 10 after 2");
        assert_eq!(table.lookup("shop-web-2.localhost").unwrap().container, "shop-web-2");
        assert_eq!(table.lookup("shop-web-1.localhost").unwrap().container, "shop-web-1", "a container's own name beats a label");
        assert_eq!(table.lookup("web-shop.localhost").unwrap().container, "web.shop", "dots in a container's name become hyphens");
        assert_eq!(
            table.conflicts,
            vec![
                Conflict { name: "shop-web-1.localhost".into(), container: "imposter".into(), kept_for: "shop-web-1".into() },
                Conflict { name: "web.shop.localhost".into(), container: "imposter".into(), kept_for: "shop-web-1".into() },
            ],
            "a label asking for a name another container has is a conflict, and replicas wanting their service's name aren't"
        );
    }

    #[test]
    fn a_label_cant_take_another_apps_names() {
        // The review's attack: an image that publishes a port and labels itself with the shop app's names.
        let list = vec![
            container("w1", "shop-web-1", vec![port(None, 8081, 80)], Some(("shop", "web"))),
            container("x", "imposter", vec![port(None, 9999, 80)], None),
        ];
        let attack = "web.shop.localhost,*.shop.localhost,x.shop.localhost";
        let table = build(None, &list, &read(&list, &[("x", attack)]));
        assert_eq!(table.lookup("web.shop.localhost").unwrap().container, "shop-web-1");
        assert!(table.lookup("x.shop.localhost").is_none() && table.lookup("anything.shop.localhost").is_none(), "{:?}", table.routes);
        assert_eq!(table.conflicts, vec![Conflict { name: "web.shop.localhost".into(), container: "imposter".into(), kept_for: "shop-web-1".into() }]);
        assert_eq!(
            texts(&table),
            [
                "imposter: dev.quayside.domain: A label can only name hosts under imposter.localhost, so *.shop.localhost was left out.",
                "imposter: dev.quayside.domain: A label can only name hosts under imposter.localhost, so x.shop.localhost was left out.",
            ]
        );

        // Set by the image, the label counts for nothing at all.
        let labels = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect::<Map<String, Value>>();
        let image = labels(&[(LABEL, attack)]);
        let own = own_labels(&image, &image);
        assert_eq!(own, Labels { domain: None, compose: false, ignored: vec![LABEL] });
        let known = Known { labels: HashMap::from([("x".to_string(), own), ("w1".to_string(), read(&list, &[]).labels["w1"].clone())]), ..Known::default() };
        let table = build(None, &list, &known);
        assert!(table.conflicts.is_empty() && table.routes.iter().all(|r| r.source != Source::Label), "{:?}", table.routes);
        assert_eq!(
            texts(&table),
            ["imposter: Its image sets dev.quayside.domain, which only counts when the container sets it: in Compose's labels or with docker run --label."]
        );
    }

    #[test]
    fn a_label_names_hosts_in_its_own_app() {
        let list = vec![
            container("w1", "shop-web-1", vec![port(None, 8081, 80)], Some(("shop", "web"))),
            container("a1", "shop-api-1", vec![port(None, 3000, 3000)], Some(("shop", "api"))),
        ];
        let table = build(None, &list, &read(&list, &[("w1", "shop.localhost, docs.shop.localhost, *.shop.localhost, admin.shop-web-1.localhost")]));
        for (name, container) in [
            ("shop.localhost", "shop-web-1"),
            ("docs.shop.localhost", "shop-web-1"),
            ("other.shop.localhost", "shop-web-1"),
            ("admin.shop-web-1.localhost", "shop-web-1"),
            ("api.shop.localhost", "shop-api-1"),
        ] {
            assert_eq!(table.lookup(name).map(|r| r.container.as_str()), Some(container), "{name}");
        }
        assert!(table.conflicts.is_empty() && table.problems.is_empty(), "{:?} {:?}", table.conflicts, table.problems);
        assert_eq!(table.lookup("docs.shop.localhost").map(|r| (r.app.as_deref(), r.service.as_deref())), Some((Some("shop"), Some("web"))));
    }

    #[test]
    fn a_stack_names_its_services_under_the_app_it_came_from() {
        let list = vec![container("s1", "shop-feature-cart-web-1", vec![port(None, 18081, 80)], Some(("shop-feature-cart", "web")))];
        let mut known = read(&list, &[("s1", "web.feature-cart.shop.localhost")]);
        let refused = build(None, &list, &known);
        assert!(refused.lookup("web.feature-cart.shop.localhost").is_none(), "an app that isn't a stack stays in its own space");
        known.stacks.insert("shop-feature-cart".into(), "feature-cart.shop.localhost".into());
        let table = build(None, &list, &known);
        assert_eq!(table.lookup("web.feature-cart.shop.localhost").map(|r| r.container.as_str()), Some("shop-feature-cart-web-1"));
        assert!(table.problems.is_empty(), "{:?}", table.problems);
    }

    #[test]
    fn only_labels_the_container_set_count() {
        let labels = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect::<Map<String, Value>>();
        let compose = [(COMPOSE_PROJECT, "shop"), (COMPOSE_SERVICE, "web")];
        // A Compose file's label on an image that has none.
        let from_compose = own_labels(&labels(&[compose[0], compose[1], (LABEL, "docs.shop.localhost")]), &labels(&[("maintainer", "x")]));
        assert_eq!(from_compose, Labels { domain: Some("docs.shop.localhost".into()), compose: true, ignored: Vec::new() });
        // `docker run --label` over the image's own value is the container's.
        let over = own_labels(&labels(&[(LABEL, "mine.localhost")]), &labels(&[(LABEL, "theirs.localhost")]));
        assert_eq!((over.domain.as_deref(), over.ignored.as_slice()), (Some("mine.localhost"), &[][..]));
        // An image that sets Compose's labels says it's the shop app's web service; it isn't.
        let forged = own_labels(&labels(&compose), &labels(&compose));
        assert_eq!(forged, Labels { domain: None, compose: false, ignored: vec![COMPOSE_PROJECT, COMPOSE_SERVICE] });
        let half = own_labels(&labels(&compose), &labels(&[compose[1]]));
        assert!(!half.compose, "both have to be the container's own");
        assert_eq!(own_labels(&Map::new(), &Map::new()), Labels::default());
    }

    #[test]
    fn a_forged_replica_gets_no_service_name() {
        let list = vec![
            container("w1", "shop-web-1", vec![port(None, 8081, 80)], Some(("shop", "web"))),
            // Sorts before shop-web-1, so as a replica it would have had the service's name.
            container("f", "aaa", vec![port(None, 9999, 80)], Some(("shop", "web"))),
        ];
        let mut known = read(&list, &[]);
        known.labels.insert("f".into(), Labels { domain: None, compose: false, ignored: vec![COMPOSE_PROJECT, COMPOSE_SERVICE] });
        let table = build(None, &list, &known);
        assert_eq!(table.lookup("web.shop.localhost").unwrap().container, "shop-web-1");
        let forged = table.lookup("aaa.localhost").unwrap();
        assert_eq!((forged.source, forged.app.as_deref(), forged.service.as_deref()), (Source::Container, None, None), "it isn't shown as part of the app");
        assert!(table.conflicts.is_empty());
        assert_eq!(texts(&table), ["aaa: Its image sets Compose's labels, which only count when Compose sets them, so it gets no service name."]);
    }

    #[test]
    fn stopped_containers_and_unreachable_ports_get_nothing() {
        let mut stopped = container("s", "stopped", vec![port(None, 8080, 80)], None);
        stopped.state = ContainerState::Exited;
        let udp = Container {
            ports: vec![PortBinding { host_ip: None, host_port: Some(53), container_port: 53, protocol: "udp".into() }],
            ..container("u", "dns", vec![], None)
        };
        let unpublished = Container {
            ports: vec![PortBinding { host_ip: None, host_port: None, container_port: 80, protocol: "tcp".into() }],
            ..container("n", "n", vec![], None)
        };
        let table = build(None, &[stopped, udp, unpublished], &Known::default());
        assert!(table.routes.is_empty(), "{:?}", table.routes);
    }

    #[test]
    fn ipv6_only_ports_route_over_ipv6_and_ipv4_wins_when_both() {
        let list = vec![
            container("v6", "six", vec![port(Some("::1"), 8080, 80)], None),
            container("both", "both", vec![port(Some("::"), 8081, 80), port(Some("0.0.0.0"), 8081, 80)], None),
        ];
        let table = build(None, &list, &Known::default());
        assert_eq!(table.lookup("six.localhost").unwrap().upstream.to_string(), "[::1]:8080");
        assert_eq!(table.lookup("both.localhost").unwrap().upstream.to_string(), "127.0.0.1:8081");
    }

    #[test]
    fn names_are_checked_and_made_whole() {
        assert_eq!(normalize("Docs", false).unwrap(), "docs.localhost");
        assert_eq!(normalize("api.shop.localhost.", false).unwrap(), "api.shop.localhost");
        assert_eq!(normalize("*.docs", true).unwrap(), "*.docs.localhost");
        assert!(normalize("*.docs", false).unwrap_err().contains("only a label"));
        assert!(normalize("*.localhost", true).unwrap_err().contains("every .localhost name"));
        assert!(normalize("localhost", false).is_err());
        assert!(normalize("", false).is_err());
        assert!(normalize("under_score", false).unwrap_err().contains("isn't a name"));
        assert!(normalize(&format!("{}.x", "a".repeat(64)), false).is_err(), "63 to a part");
        assert_eq!(normalize("evil.com", false).unwrap(), "evil.com.localhost", "a real domain only ever becomes a name under .localhost");
        assert!(is_local("web.shop.localhost") && is_local("localhost"));
        assert!(!is_local("example.com") && !is_local("web.localhost.example.com") && !is_local("WEB.localhost") && !is_local("a..localhost"));
    }

    #[test]
    fn generated_pieces_keep_their_words() {
        assert_eq!(dns_label("my_app").as_deref(), Some("my-app"));
        assert_eq!(dns_label("Web.1").as_deref(), Some("web-1"));
        assert_eq!(dns_label("__x__").as_deref(), Some("x"));
        assert_eq!(dns_label("ünïcode").as_deref(), Some("ncode"));
        assert_eq!(dns_label("___"), None);
        assert_eq!(dns_label(&"a".repeat(80)).map(|s| s.len()), Some(63));
    }

    #[test]
    fn a_label_gives_at_most_eight_names() {
        let value = (0..12).map(|i| format!("n{i}")).collect::<Vec<_>>().join(",");
        let (wanted, problems) = parse_label(&value);
        assert_eq!(wanted.len(), 8);
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn the_signature_follows_what_routes() {
        let a = build(None, &[container("a", "a", vec![port(None, 8080, 80)], None)], &Known::default());
        let b = build(None, &[container("a", "a", vec![port(None, 8081, 80)], None)], &Known::default());
        assert_eq!(a.signature(), build(None, &[container("a", "a", vec![port(None, 8080, 80)], None)], &Known::default()).signature());
        assert_ne!(a.signature(), b.signature(), "a new host port is a change");
    }
}
