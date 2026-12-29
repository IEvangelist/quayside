//! Which name opens which container port. Every running container that publishes a web port on
//! this computer gets `<container>.localhost`; a service in a Compose app also gets
//! `<service>.<project>.localhost`; and a `dev.quayside.domain` label adds names of its own, such
//! as `docs.localhost`, `*.docs.localhost` for every name under it, or `api.localhost:3000` for one
//! port of several. When two containers want one name, a label beats an app's service name, which
//! beats a container's name, and the first by name wins a tie: the first replica of a service, say.

use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
};

use serde::Serialize;

use crate::engine::model::{Container, ContainerState, EngineKind};

/// Every name ends with this, and only names that do are routed, signed or answered for.
pub const SUFFIX: &str = ".localhost";
/// The label that adds names of its own: one or more, separated by commas or spaces.
pub const LABEL: &str = "dev.quayside.domain";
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
    Label,
    Service,
    Container,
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

/// The routes for one engine's containers. `labels` holds each container's `dev.quayside.domain`
/// label, by its ID, for the containers that have one.
pub fn build(engine: Option<EngineKind>, containers: &[Container], labels: &HashMap<String, String>) -> Table {
    let mut claims: Vec<Claim> = Vec::new();
    let mut problems = Vec::new();
    for (i, c) in containers.iter().enumerate() {
        if c.state != ContainerState::Running {
            continue;
        }
        let ports = reachable(c);
        let web = web_port(&ports);
        if let Some(value) = labels.get(&c.id) {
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
        if let (Some(project), Some(service)) = (c.compose_project.as_deref().and_then(dns_label), c.compose_service.as_deref().and_then(dns_label)) {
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
        if let Some(&at) = taken.get(&claim.name) {
            let holder = &routes[at];
            // A service's other replicas want its name too; that's no conflict.
            let replica =
                claim.source == Source::Service && holder.source == Source::Service && holder.app == c.compose_project && holder.service == c.compose_service;
            if !replica && holder.container_id != c.id {
                conflicts.push(Conflict { name: claim.name, container: c.name.clone(), kept_for: holder.container.clone() });
            }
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
            app: c.compose_project.clone().filter(|_| c.compose_service.is_some()),
            service: c.compose_service.clone().filter(|_| c.compose_project.is_some()),
            container_port: claim.port.container_port,
            host_port: claim.port.host_port,
            upstream: claim.port.upstream,
        });
    }
    routes.sort_by(|a, b| a.name.cmp(&b.name));
    let exact = routes.iter().enumerate().filter(|(_, r)| !r.name.starts_with("*.")).map(|(i, r)| (r.name.clone(), i)).collect();
    let mut wildcards: Vec<(String, usize)> = routes.iter().enumerate().filter_map(|(i, r)| r.name.strip_prefix('*').map(|s| (s.to_string(), i))).collect();
    wildcards.sort_by_key(|w| std::cmp::Reverse(w.0.len()));
    Table { engine, routes, conflicts, problems, exact, wildcards }
}

impl Table {
    /// No routes, for `engine`.
    pub fn empty(engine: Option<EngineKind>) -> Table {
        Table { engine, ..Table::default() }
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

    #[test]
    fn services_and_containers_get_names_on_their_web_port() {
        let list = vec![
            container("a1", "shop-web-1", vec![port(Some("0.0.0.0"), 8080, 80)], Some(("shop", "web"))),
            container("a2", "shop-api-1", vec![port(None, 3000, 3000)], Some(("shop", "api"))),
            container("a3", "shop-db-1", vec![port(Some("127.0.0.1"), 15432, 5432)], Some(("shop", "db"))),
            container("a4", "aspire-dashboard", vec![port(Some("0.0.0.0"), 18888, 18888), port(Some("0.0.0.0"), 4317, 18889)], None),
            container("a5", "lan-only", vec![port(Some("192.168.1.20"), 9000, 80)], None),
        ];
        let table = build(Some(EngineKind::Docker), &list, &HashMap::new());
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
    }

    #[test]
    fn a_label_adds_names_wildcards_and_picks_a_port() {
        let list = vec![
            container("d1", "docs", vec![port(Some("127.0.0.1"), 4000, 4000), port(Some("127.0.0.1"), 35729, 35729)], None),
            container("g1", "grpc", vec![port(None, 50051, 50051)], None),
        ];
        let labels = HashMap::from([
            ("d1".to_string(), "docs, *.docs.localhost, reload.localhost:35729, nope:99, -bad-".to_string()),
            ("g1".to_string(), "rates:50051".to_string()),
        ]);
        let table = build(None, &list, &labels);
        assert_eq!(
            names(&table),
            [("*.docs.localhost", "docs", 4000), ("docs.localhost", "docs", 4000), ("rates.localhost", "grpc", 50051), ("reload.localhost", "docs", 35729),],
            "the gRPC port is never picked on its own, but a label can name it"
        );
        assert_eq!(table.lookup("en.docs.localhost").unwrap().name, "*.docs.localhost");
        assert_eq!(table.lookup("a.b.docs.localhost").unwrap().name, "*.docs.localhost");
        assert_eq!(table.lookup("docs.localhost").unwrap().name, "docs.localhost", "an exact name beats a wildcard");
        assert!(table.lookup("otherdocs.localhost").is_none());
        let problems: Vec<&str> = table.problems.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("nope.localhost names port 99, which docs doesn't publish")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("-bad-")), "{problems:?}");
    }

    #[test]
    fn labels_beat_services_beat_containers_and_replicas_dont_conflict() {
        let list = vec![
            container("w2", "shop-web-2", vec![port(None, 8082, 80)], Some(("shop", "web"))),
            container("w10", "shop-web-10", vec![port(None, 8090, 80)], Some(("shop", "web"))),
            container("w1", "shop-web-1", vec![port(None, 8081, 80)], Some(("shop", "web"))),
            container("x", "imposter", vec![port(None, 9999, 80)], None),
            container("y", "web.shop", vec![port(None, 7777, 80)], None),
        ];
        let labels = HashMap::from([("x".to_string(), "shop-web-1.localhost".to_string())]);
        let table = build(None, &list, &labels);
        assert_eq!(table.lookup("web.shop.localhost").unwrap().container, "shop-web-1", "the first replica, counting 10 after 2");
        assert_eq!(table.lookup("shop-web-2.localhost").unwrap().container, "shop-web-2");
        assert_eq!(table.lookup("shop-web-1.localhost").unwrap().container, "imposter", "a label beats a container's own name");
        assert_eq!(table.lookup("web-shop.localhost").unwrap().container, "web.shop", "dots in a container's name become hyphens");
        assert_eq!(
            table.conflicts,
            vec![Conflict { name: "shop-web-1.localhost".into(), container: "shop-web-1".into(), kept_for: "imposter".into() }],
            "replicas wanting their service's name aren't conflicts"
        );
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
        let table = build(None, &[stopped, udp, unpublished], &HashMap::new());
        assert!(table.routes.is_empty(), "{:?}", table.routes);
    }

    #[test]
    fn ipv6_only_ports_route_over_ipv6_and_ipv4_wins_when_both() {
        let list = vec![
            container("v6", "six", vec![port(Some("::1"), 8080, 80)], None),
            container("both", "both", vec![port(Some("::"), 8081, 80), port(Some("0.0.0.0"), 8081, 80)], None),
        ];
        let table = build(None, &list, &HashMap::new());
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
        let a = build(None, &[container("a", "a", vec![port(None, 8080, 80)], None)], &HashMap::new());
        let b = build(None, &[container("a", "a", vec![port(None, 8081, 80)], None)], &HashMap::new());
        assert_eq!(a.signature(), build(None, &[container("a", "a", vec![port(None, 8080, 80)], None)], &HashMap::new()).signature());
        assert_ne!(a.signature(), b.signature(), "a new host port is a change");
    }
}
