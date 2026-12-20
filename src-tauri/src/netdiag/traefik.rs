//! Traefik's Docker provider routes from container labels. These checks read the same labels and
//! compare them with the ports and networks the containers really have.

use std::collections::BTreeSet;

use super::{
    facts::{ContainerFacts, Topology},
    findings::{Finding, Severity, join_snippet},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Router {
    pub name: String,
    /// `http`, `tcp` or `udp`.
    pub protocol: String,
    pub rule: Option<String>,
    pub service: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    pub name: String,
    pub protocol: String,
    /// `loadbalancer.server.port` as written.
    pub port: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Labels {
    /// `traefik.enable`, when set.
    pub enabled: Option<bool>,
    /// `traefik.docker.network`: the network Traefik should use to reach the container.
    pub network: Option<String>,
    pub routers: Vec<Router>,
    pub services: Vec<Service>,
}

impl Labels {
    pub fn is_empty(&self) -> bool {
        self.routers.is_empty() && self.services.is_empty()
    }
}

/// Reads `traefik.*` labels. Traefik treats label keys case-insensitively, and so does this.
pub fn parse(labels: &[(String, String)]) -> Labels {
    let mut out = Labels::default();
    for (key, value) in labels {
        let key = key.to_ascii_lowercase();
        let Some(rest) = key.strip_prefix("traefik.") else { continue };
        let value = value.trim();
        match rest {
            "enable" => out.enabled = Some(value.eq_ignore_ascii_case("true")),
            "docker.network" | "swarm.network" => out.network = Some(value.to_string()),
            _ => {}
        }
        let parts: Vec<&str> = rest.splitn(4, '.').collect();
        let [protocol @ ("http" | "tcp" | "udp"), kind, name, prop] = parts[..] else { continue };
        match kind {
            "routers" => {
                let router = match out.routers.iter_mut().position(|r| r.name == name && r.protocol == protocol) {
                    Some(i) => &mut out.routers[i],
                    None => {
                        out.routers.push(Router { name: name.into(), protocol: protocol.into(), rule: None, service: None });
                        out.routers.last_mut().expect("just pushed")
                    }
                };
                match prop {
                    "rule" => router.rule = Some(value.to_string()),
                    "service" => router.service = Some(value.to_string()),
                    _ => {}
                }
            }
            "services" => {
                let service = match out.services.iter_mut().position(|s| s.name == name && s.protocol == protocol) {
                    Some(i) => &mut out.services[i],
                    None => {
                        out.services.push(Service { name: name.into(), protocol: protocol.into(), port: None });
                        out.services.last_mut().expect("just pushed")
                    }
                };
                if prop == "loadbalancer.server.port" {
                    service.port = Some(value.to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a container runs Traefik itself.
pub fn is_traefik(c: &ContainerFacts) -> bool {
    let image = c.image.to_ascii_lowercase();
    image.rsplit('/').next().unwrap_or(&image).starts_with("traefik") || c.command.first().is_some_and(|cmd| cmd.ends_with("traefik"))
}

/// The hosts a rule matches, like `shop.localhost` in ``Host(`shop.localhost`)``.
pub fn rule_hosts(rule: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut rest = rule;
    while let Some(at) = rest.find("Host(") {
        let inside = &rest[at + 5..];
        let end = inside.find(')').unwrap_or(inside.len());
        hosts.extend(inside[..end].split(',').map(|h| h.trim().trim_matches(['`', '"', '\'']).to_string()).filter(|h| !h.is_empty()));
        rest = &inside[end..];
    }
    hosts
}

fn list(ports: &BTreeSet<u16>) -> String {
    ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
}

/// What one container's labels route, in a sentence, for the overview.
pub fn summary(labels: &Labels, c: &ContainerFacts) -> String {
    let routes: Vec<String> = labels
        .routers
        .iter()
        .map(|r| {
            let hosts = r.rule.as_deref().map(rule_hosts).unwrap_or_default();
            let to = r.service.clone().or_else(|| labels.services.first().map(|s| s.name.clone())).unwrap_or_else(|| c.label().to_string());
            if hosts.is_empty() { format!("{} → {to}", r.name) } else { format!("{} → {to}", hosts.join(", ")) }
        })
        .collect();
    routes.join("; ")
}

/// Checks every container with Traefik labels against the containers and networks around it.
pub fn check(topo: &Topology, out: &mut Vec<Finding>) {
    let proxies: Vec<&ContainerFacts> = topo.containers.iter().filter(|c| is_traefik(c)).collect();
    let labeled: Vec<(&ContainerFacts, Labels)> =
        topo.containers.iter().map(|c| (c, parse(&c.labels))).filter(|(c, l)| !l.is_empty() && l.enabled != Some(false) && !is_traefik(c)).collect();
    let defined: BTreeSet<(String, String)> = labeled.iter().flat_map(|(_, l)| l.services.iter().map(|s| (s.protocol.clone(), s.name.clone()))).collect();

    for (c, labels) in &labeled {
        let mut make = |kind: &'static str, severity, key: &str, title: String, detail: String, fix: String, snippet: Option<String>, others: Vec<String>| {
            let mut containers = vec![c.name.clone()];
            containers.extend(others);
            out.push(Finding { id: format!("{kind}:{}:{key}", c.name), kind, severity, containers, title, detail, fix, snippet });
        };
        let label = c.label();
        for s in &labels.services {
            let known = if s.protocol == "udp" { c.known_udp_ports() } else { c.known_ports() };
            let Some(port) = s.port.as_deref().and_then(|p| p.parse::<u16>().ok()) else { continue };
            if known.is_empty() || known.contains(&port) {
                continue;
            }
            let want = known.iter().next().copied().unwrap_or_default();
            make(
                "traefik-port",
                Severity::Warning,
                &s.name,
                format!("Traefik sends {} to port {port}, but {label} listens on {}", s.name, list(&known)),
                format!("traefik.{}.services.{}.loadbalancer.server.port is {port}, and {label} declares {}, so Traefik will likely answer 502 Bad Gateway.", s.protocol, s.name, list(&known)),
                format!("Use port {want} instead."),
                Some(format!("traefik.{}.services.{}.loadbalancer.server.port={want}", s.protocol, s.name)),
                vec![],
            );
        }
        let has_port = labels.services.iter().any(|s| s.port.is_some());
        let http_routers = labels.routers.iter().any(|r| r.protocol == "http");
        if http_routers && !has_port {
            let known = c.known_ports();
            let svc = labels.services.first().map(|s| s.name.clone()).unwrap_or_else(|| label.to_string());
            if known.is_empty() {
                make(
                    "traefik-no-port",
                    Severity::Problem,
                    "port",
                    format!("Traefik can't tell which port {label} uses"),
                    format!("{label} has Traefik routers but doesn't expose a port, so Traefik skips it with “port is missing” and its routes answer 404."),
                    "Tell Traefik the port the app listens on.".into(),
                    Some(format!("traefik.http.services.{svc}.loadbalancer.server.port=80")),
                    vec![],
                );
            } else if known.len() > 1 {
                let first = known.iter().next().copied().unwrap_or_default();
                make(
                    "traefik-many-ports",
                    Severity::Warning,
                    "port",
                    format!("Traefik has to guess which of {label}'s ports to use"),
                    format!("{label} exposes {}, and no label says which one serves the routes. Traefik picks one on its own, which may not be the app.", list(&known)),
                    "Set the port explicitly.".into(),
                    Some(format!("traefik.http.services.{svc}.loadbalancer.server.port={first}")),
                    vec![],
                );
            }
        }
        for r in &labels.routers {
            let same: Vec<&Service> = labels.services.iter().filter(|s| s.protocol == r.protocol).collect();
            match r.service.as_deref() {
                Some(name) if !name.contains('@') && !defined.contains(&(r.protocol.clone(), name.to_string())) => make(
                    "traefik-unknown-service",
                    Severity::Problem,
                    &r.name,
                    format!("Router {} sends to {name}, which no container defines", r.name),
                    format!("traefik.{}.routers.{}.service names {name}, but no traefik.{}.services.{name}.* label exists, so Traefik drops the router and its requests answer 404.", r.protocol, r.name, r.protocol),
                    match same.first() {
                        Some(s) => format!("Point the router at {}.", s.name),
                        None => format!("Define the {name} service, or point the router at one that exists."),
                    },
                    same.first().map(|s| format!("traefik.{}.routers.{}.service={}", r.protocol, r.name, s.name)),
                    vec![],
                ),
                None if same.len() > 1 => make(
                    "traefik-ambiguous-service",
                    Severity::Problem,
                    &r.name,
                    format!("Router {} doesn't say which service to use", r.name),
                    format!("{label} defines {} services ({}), so Traefik can't pick one for router {} and drops it.", same.len(), same.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "), r.name),
                    "Name the service on the router.".into(),
                    Some(format!("traefik.{}.routers.{}.service={}", r.protocol, r.name, same[0].name)),
                    vec![],
                ),
                _ => {}
            }
        }

        // Networks: only when Traefik itself runs here, so its networks are known.
        let mut proxies_here = proxies.clone();
        proxies_here.sort_by_key(|p| (p.project != c.project, !p.running, p.name.clone()));
        let Some(proxy) = proxies_here.first() else { continue };
        let shared = topo.shared(c, proxy);
        if shared.is_empty() {
            let join: Vec<&str> = proxy.networks().filter(|n| topo.dns_on(n)).collect();
            let first = join.first().copied().unwrap_or_default();
            make(
                "traefik-unreachable",
                Severity::Problem,
                "network",
                format!("Traefik can't reach {label}"),
                format!(
                    "{} is on {}, and {label} isn't on any of them, so Traefik has no route to it and answers 504 Gateway Timeout.",
                    proxy.label(),
                    if join.is_empty() { "no network it shares".into() } else { join.iter().map(|n| topo.describe_network(n)).collect::<Vec<_>>().join(", ") }
                ),
                if first.is_empty() { format!("Put {label} and Traefik on the same network.") } else { format!("Connect {label} to {}.", topo.describe_network(first)) },
                (!first.is_empty()).then(|| join_snippet(topo, c, first)),
                vec![proxy.name.clone()],
            );
            continue;
        }
        match labels.network.as_deref() {
            Some(wanted) if !c.networks().any(|n| n == wanted || topo.network(n).and_then(|f| f.compose_key.as_deref()) == Some(wanted)) => make(
                "traefik-network",
                Severity::Warning,
                "network",
                format!("traefik.docker.network names {wanted}, which {label} isn't on"),
                format!("{label} is on {}, so Traefik ignores the label and picks one of those itself.", c.networks().collect::<Vec<_>>().join(", ")),
                format!("Use the network {label} shares with Traefik: {}.", shared[0]),
                Some(format!("traefik.docker.network={}", shared[0])),
                vec![proxy.name.clone()],
            ),
            None if c.attachments.len() > shared.len() => make(
                "traefik-network-choice",
                Severity::Warning,
                "network",
                format!("Traefik may pick a network it can't use for {label}"),
                format!(
                    "{label} is on {}, but only {} is shared with {}. Without traefik.docker.network, Traefik may send to an address on the other network and time out.",
                    c.networks().collect::<Vec<_>>().join(", "),
                    shared.join(", "),
                    proxy.label()
                ),
                "Tell Traefik which network to use.".into(),
                Some(format!("traefik.docker.network={}", shared[0])),
                vec![proxy.name.clone()],
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netdiag::facts::{Attachment, NetworkFacts, tests::storefront};

    fn labels(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_routers_services_and_options() {
        let l = parse(&labels(&[
            ("traefik.enable", "true"),
            ("traefik.http.routers.shop.rule", "Host(`shop.localhost`) || Host(`www.shop.localhost`)"),
            ("traefik.http.routers.shop.service", "shop-svc"),
            ("traefik.http.routers.shop.entrypoints", "web"),
            ("Traefik.HTTP.Services.shop-svc.LoadBalancer.Server.Port", "8080"),
            ("traefik.tcp.routers.db.rule", "HostSNI(`*`)"),
            ("traefik.docker.network", "proxy"),
            ("com.docker.compose.service", "web"),
        ]));
        assert_eq!(l.enabled, Some(true));
        assert_eq!(l.network.as_deref(), Some("proxy"));
        assert_eq!(l.routers.len(), 2);
        assert_eq!(l.routers[0], Router { name: "shop".into(), protocol: "http".into(), rule: l.routers[0].rule.clone(), service: Some("shop-svc".into()) });
        assert_eq!(l.services, [Service { name: "shop-svc".into(), protocol: "http".into(), port: Some("8080".into()) }]);
        assert_eq!(rule_hosts(l.routers[0].rule.as_deref().unwrap()), ["shop.localhost", "www.shop.localhost"]);
        assert!(parse(&labels(&[("com.example", "x")])).is_empty());
    }

    /// The storefront demo with Traefik in front of `web` on the frontend network.
    fn with_traefik(web_labels: &[(&str, &str)]) -> Topology {
        let mut t = storefront();
        let mut proxy = t.find("storefront-web-1").unwrap().clone();
        proxy.id = "tr01".into();
        proxy.name = "storefront-proxy-1".into();
        proxy.service = Some("proxy".into());
        proxy.image = "traefik:v3.3".into();
        proxy.image_ports.clear();
        t.containers.push(proxy);
        t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap().labels = labels(web_labels);
        t
    }

    fn kinds(t: &Topology) -> Vec<&'static str> {
        let mut out = Vec::new();
        check(t, &mut out);
        out.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn a_matching_port_and_shared_network_are_fine() {
        let t = with_traefik(&[("traefik.http.routers.web.rule", "Host(`shop.localhost`)"), ("traefik.http.services.web.loadbalancer.server.port", "80")]);
        assert!(kinds(&t).is_empty());
        let web = t.find("storefront-web-1").unwrap();
        assert_eq!(summary(&parse(&web.labels), web), "shop.localhost → web");
    }

    #[test]
    fn wrong_or_missing_ports() {
        let t = with_traefik(&[("traefik.http.routers.web.rule", "Host(`shop.localhost`)"), ("traefik.http.services.web.loadbalancer.server.port", "8080")]);
        let mut out = Vec::new();
        check(&t, &mut out);
        assert_eq!(out[0].kind, "traefik-port");
        assert_eq!(out[0].snippet.as_deref(), Some("traefik.http.services.web.loadbalancer.server.port=80"));

        let mut t = with_traefik(&[("traefik.http.routers.web.rule", "Host(`shop.localhost`)")]);
        t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap().image_ports = BTreeSet::from([80, 443]);
        assert_eq!(kinds(&t), ["traefik-many-ports"]);
        let web = t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap();
        web.image_ports.clear();
        web.exposed.clear();
        web.published.clear();
        assert_eq!(kinds(&t), ["traefik-no-port"]);
    }

    #[test]
    fn routers_must_name_services_that_exist() {
        let t = with_traefik(&[("traefik.http.routers.web.service", "webapp"), ("traefik.http.services.web.loadbalancer.server.port", "80")]);
        let mut out = Vec::new();
        check(&t, &mut out);
        assert_eq!(out.iter().map(|f| f.kind).collect::<Vec<_>>(), ["traefik-unknown-service"]);
        assert_eq!(out[0].snippet.as_deref(), Some("traefik.http.routers.web.service=web"));
        let internal = with_traefik(&[("traefik.http.routers.dash.service", "api@internal"), ("traefik.http.services.web.loadbalancer.server.port", "80")]);
        assert!(kinds(&internal).is_empty());
        let two = with_traefik(&[
            ("traefik.http.routers.web.rule", "Host(`a`)"),
            ("traefik.http.services.a.loadbalancer.server.port", "80"),
            ("traefik.http.services.b.loadbalancer.server.port", "80"),
        ]);
        assert_eq!(kinds(&two), ["traefik-ambiguous-service"]);
        assert!(kinds(&with_traefik(&[("traefik.enable", "false"), ("traefik.http.routers.web.service", "nope")])).is_empty());
    }

    #[test]
    fn traefik_needs_a_network_it_shares() {
        let mut t = with_traefik(&[("traefik.http.services.web.loadbalancer.server.port", "80")]);
        let proxy = t.containers.iter_mut().find(|c| c.name == "storefront-proxy-1").unwrap();
        proxy.attachments = vec![Attachment { network: "storefront_edge".into(), ip: None, gateway: None, aliases: vec![] }];
        t.networks.push(NetworkFacts { name: "storefront_edge".into(), driver: "bridge".into(), dns: true, project: Some("storefront".into()), compose_key: Some("edge".into()), ..Default::default() });
        let mut out = Vec::new();
        check(&t, &mut out);
        assert_eq!(out[0].kind, "traefik-unreachable");
        assert_eq!(out[0].snippet.as_deref(), Some("services:\n  web:\n    networks: [frontend, edge]"));

        // Two networks, one shared: Traefik should be told which.
        let mut t = with_traefik(&[("traefik.http.services.web.loadbalancer.server.port", "80")]);
        let web = t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap();
        web.attachments.push(Attachment { network: "storefront_backend".into(), ip: None, gateway: None, aliases: vec![] });
        assert_eq!(kinds(&t), ["traefik-network-choice"]);
        let web = t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap();
        web.labels.push(("traefik.docker.network".into(), "storefront_frontend".into()));
        assert!(kinds(&t).is_empty());
        let web = t.containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap();
        web.labels.last_mut().unwrap().1 = "proxy".into();
        assert_eq!(kinds(&t), ["traefik-network"]);
    }
}
