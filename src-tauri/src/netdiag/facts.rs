//! The network facts diagnostics reason about, read from container, network and image inspect
//! output. Docker and WSL Containers share one shape; Podman's network inspect differs and is
//! read too.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::engine::{model::EngineKind, volumes::is_helper};

#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub network: String,
    pub ip: Option<String>,
    pub gateway: Option<String>,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub host_ip: Option<String>,
    pub host_port: u16,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContainerFacts {
    pub id: String,
    pub name: String,
    pub image: String,
    pub running: bool,
    pub network_mode: Option<String>,
    pub project: Option<String>,
    pub service: Option<String>,
    pub attachments: Vec<Attachment>,
    pub published: Vec<Published>,
    /// TCP ports the container or its image declares, published or not.
    pub exposed: BTreeSet<u16>,
    /// TCP ports the image itself declares with `EXPOSE`; publishing a port doesn't add to these.
    pub image_ports: BTreeSet<u16>,
    /// UDP ports the container or its image declares, published or not.
    pub udp_ports: BTreeSet<u16>,
    pub labels: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    /// Entrypoint and command, joined.
    pub command: Vec<String>,
}

impl ContainerFacts {
    pub fn networks(&self) -> impl Iterator<Item = &str> {
        self.attachments.iter().map(|a| a.network.as_str())
    }

    pub fn on(&self, network: &str) -> Option<&Attachment> {
        self.attachments.iter().find(|a| a.network == network)
    }

    /// The ports worth offering for a trace: declared and published container ports, TCP only.
    pub fn known_ports(&self) -> BTreeSet<u16> {
        let mut ports = self.exposed.clone();
        ports.extend(&self.image_ports);
        ports.extend(self.published.iter().filter(|p| p.protocol == "tcp").map(|p| p.container_port));
        ports
    }

    /// UDP ports it declares or publishes.
    pub fn known_udp_ports(&self) -> BTreeSet<u16> {
        let mut ports = self.udp_ports.clone();
        ports.extend(self.published.iter().filter(|p| p.protocol == "udp").map(|p| p.container_port));
        ports
    }

    /// The name people know it by: the Compose service, or the container name.
    pub fn label(&self) -> &str {
        self.service.as_deref().unwrap_or(&self.name)
    }

    /// Whether `host` names this container on `network`: its name, ID or an alias there.
    pub fn answers_to(&self, host: &str, network: &str) -> bool {
        let Some(attachment) = self.on(network) else { return false };
        let host = host.trim_end_matches('.');
        self.named(host) || attachment.aliases.iter().any(|alias| alias.eq_ignore_ascii_case(host))
    }

    fn named(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        host.eq_ignore_ascii_case(&self.name) || (host.len() >= 12 && self.id.starts_with(host))
    }

    /// Whether `host` names this container on any of its networks, or is its name.
    pub fn answers_anywhere(&self, host: &str) -> bool {
        self.named(host) || self.attachments.iter().any(|a| self.answers_to(host, &a.network))
    }

    pub fn ip_matches(&self, ip: &str) -> bool {
        self.attachments.iter().any(|a| a.ip.as_deref().map(strip_prefix_len) == Some(ip))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetworkFacts {
    pub name: String,
    pub driver: String,
    pub internal: bool,
    /// Whether containers on it can find each other by name.
    pub dns: bool,
    pub gateway: Option<String>,
    pub project: Option<String>,
    /// The network's key in its compose file, like `backend` for `shop_backend`.
    pub compose_key: Option<String>,
}

/// The engine's own default network, which gives containers no names on Docker-style engines.
pub fn is_default_network(kind: EngineKind, name: &str) -> bool {
    match kind {
        EngineKind::Podman => name == "podman",
        EngineKind::WindowsContainers => name == "nat",
        EngineKind::Wslc | EngineKind::Docker | EngineKind::Apple => name == "bridge",
    }
}

fn items(json: &str) -> Vec<Value> {
    match serde_json::from_str::<Value>(json.trim()) {
        Ok(Value::Array(items)) => items,
        Ok(Value::Null) | Err(_) => Vec::new(),
        Ok(other) => vec![other],
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

pub fn strip_prefix_len(ip: &str) -> &str {
    ip.split('/').next().unwrap_or(ip)
}

/// `"8080/tcp"` → `(8080, "tcp")`.
fn port_key(key: &str) -> Option<(u16, String)> {
    let (port, proto) = key.split_once('/').unwrap_or((key, "tcp"));
    Some((port.trim().parse().ok()?, proto.trim().to_ascii_lowercase()))
}

/// Reads a Docker-shaped `{"80/tcp": [{"HostIp": "...", "HostPort": "8080"}]}` map.
fn port_map(v: Option<&Value>, exposed: &mut BTreeSet<u16>, udp: &mut BTreeSet<u16>, published: &mut Vec<Published>) {
    let Some(Value::Object(map)) = v else { return };
    for (key, bindings) in map {
        let Some((port, protocol)) = port_key(key) else { continue };
        match protocol.as_str() {
            "tcp" => exposed.insert(port),
            "udp" => udp.insert(port),
            _ => false,
        };
        for b in bindings.as_array().into_iter().flatten() {
            let host_port = b.get("HostPort").and_then(|p| p.as_str().and_then(|s| s.parse().ok()).or_else(|| p.as_u64().and_then(|n| u16::try_from(n).ok())));
            if let Some(host_port) = host_port.filter(|p| *p > 0) {
                let entry = Published { host_ip: text(b.get("HostIp")), host_port, container_port: port, protocol: protocol.clone() };
                if !published.contains(&entry) {
                    published.push(entry);
                }
            }
        }
    }
}

fn label(c: &Value, key: &str) -> Option<String> {
    text(c.pointer("/Config/Labels").and_then(|l| l.get(key))).or_else(|| text(c.get("Labels").and_then(|l| l.get(key))))
}

/// Every container in a (multi-object) container inspect, skipping Quayside's own helpers.
pub fn containers_from_inspect(json: &str) -> Vec<ContainerFacts> {
    items(json)
        .iter()
        .map(|c| {
            let mut exposed = BTreeSet::new();
            let mut udp = BTreeSet::new();
            let mut published = Vec::new();
            if let Some(Value::Object(ports)) = c.pointer("/Config/ExposedPorts") {
                for (n, p) in ports.keys().filter_map(|k| port_key(k)) {
                    match p.as_str() {
                        "tcp" => exposed.insert(n),
                        "udp" => udp.insert(n),
                        _ => false,
                    };
                }
            }
            port_map(c.pointer("/NetworkSettings/Ports"), &mut exposed, &mut udp, &mut published);
            port_map(c.get("Ports").filter(|p| p.is_object()), &mut exposed, &mut udp, &mut published);
            port_map(c.pointer("/HostConfig/PortBindings"), &mut exposed, &mut udp, &mut published);
            let mut labels: Vec<(String, String)> = c
                .pointer("/Config/Labels")
                .or_else(|| c.get("Labels"))
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default();
            labels.sort();
            let mut attachments: Vec<Attachment> = match c.pointer("/NetworkSettings/Networks") {
                Some(Value::Object(networks)) => networks
                    .iter()
                    .map(|(name, n)| Attachment {
                        network: name.clone(),
                        ip: text(n.get("IPAddress")),
                        gateway: text(n.get("Gateway")),
                        aliases: strings(n.get("Aliases")).into_iter().chain(strings(n.get("DNSNames"))).collect::<BTreeSet<_>>().into_iter().collect(),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            attachments.sort_by(|a, b| a.network.cmp(&b.network));
            let env = strings(c.pointer("/Config/Env"))
                .into_iter()
                .map(|line| match line.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None => (line, String::new()),
                })
                .collect();
            let command = strings(c.pointer("/Config/Entrypoint")).into_iter().chain(strings(c.pointer("/Config/Cmd"))).collect();
            ContainerFacts {
                id: text(c.get("Id")).unwrap_or_default(),
                name: text(c.get("Name")).unwrap_or_default().trim_start_matches('/').to_string(),
                image: text(c.pointer("/Config/Image")).or_else(|| text(c.get("ImageName"))).or_else(|| text(c.get("Image"))).unwrap_or_default(),
                running: c.pointer("/State/Running").and_then(Value::as_bool).unwrap_or(false),
                network_mode: text(c.pointer("/HostConfig/NetworkMode")),
                project: label(c, "com.docker.compose.project"),
                service: label(c, "com.docker.compose.service"),
                attachments,
                published,
                exposed,
                image_ports: BTreeSet::new(),
                udp_ports: udp,
                labels,
                env,
                command,
            }
        })
        .filter(|c| !c.name.is_empty() && !is_helper(&c.name))
        .collect()
}

/// Ports an image declares with `EXPOSE`, split by protocol.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImagePorts {
    pub tcp: BTreeSet<u16>,
    pub udp: BTreeSet<u16>,
}

/// The ports each image declares with `EXPOSE`, keyed by every name the image goes by.
pub fn image_exposed(json: &str) -> Vec<(Vec<String>, ImagePorts)> {
    items(json)
        .iter()
        .map(|i| {
            let mut ports = ImagePorts::default();
            if let Some(Value::Object(map)) = i.pointer("/Config/ExposedPorts") {
                for (n, p) in map.keys().filter_map(|k| port_key(k)) {
                    match p.as_str() {
                        "tcp" => ports.tcp.insert(n),
                        "udp" => ports.udp.insert(n),
                        _ => false,
                    };
                }
            }
            (strings(i.get("RepoTags")).into_iter().chain(text(i.get("Id"))).collect(), ports)
        })
        .collect()
}

/// Networks from a (multi-object) network inspect, in Docker's or Podman's shape.
pub fn networks_from_inspect(kind: EngineKind, json: &str) -> Vec<NetworkFacts> {
    items(json)
        .iter()
        .filter_map(|n| {
            let name = text(n.get("Name")).or_else(|| text(n.get("name")))?;
            let labels = n.get("Labels").or_else(|| n.get("labels"));
            let label = |key: &str| text(labels.and_then(|l| l.get(key)));
            let driver = text(n.get("Driver")).or_else(|| text(n.get("driver"))).unwrap_or_else(|| "bridge".into());
            let gateway = n
                .pointer("/IPAM/Config")
                .and_then(Value::as_array)
                .and_then(|c| c.iter().find_map(|x| text(x.get("Gateway"))))
                .or_else(|| n.get("subnets").and_then(Value::as_array).and_then(|s| s.iter().find_map(|x| text(x.get("gateway")))));
            let internal = n.get("Internal").or_else(|| n.get("internal")).and_then(Value::as_bool).unwrap_or(false);
            // Docker-style engines give every user-defined network an embedded DNS server; Podman
            // reports it per network, and its default network has it turned off.
            let dns = match n.get("dns_enabled").and_then(Value::as_bool) {
                Some(enabled) => enabled,
                None => !is_default_network(kind, &name) && !matches!(driver.as_str(), "host" | "null" | "none"),
            };
            Some(NetworkFacts { project: label("com.docker.compose.project"), compose_key: label("com.docker.compose.network"), name, driver, internal, dns, gateway })
        })
        .collect()
}

/// Everything diagnostics know about the engine's containers and networks at one moment.
#[derive(Debug, Clone)]
pub struct Topology {
    pub kind: EngineKind,
    pub containers: Vec<ContainerFacts>,
    pub networks: Vec<NetworkFacts>,
}

impl Topology {
    pub fn network(&self, name: &str) -> Option<&NetworkFacts> {
        self.networks.iter().find(|n| n.name == name)
    }

    /// Whether containers on `network` can find each other by name.
    pub fn dns_on(&self, network: &str) -> bool {
        self.network(network).map_or(!is_default_network(self.kind, network) && !matches!(network, "host" | "none"), |n| n.dns)
    }

    pub fn internal(&self, network: &str) -> bool {
        self.network(network).is_some_and(|n| n.internal)
    }

    /// A container by ID, ID prefix or name, as the UI and users refer to them.
    pub fn find(&self, needle: &str) -> Option<&ContainerFacts> {
        let needle = needle.trim().trim_start_matches('/');
        if needle.is_empty() {
            return None;
        }
        self.containers
            .iter()
            .find(|c| c.id == needle || c.name == needle)
            .or_else(|| self.containers.iter().find(|c| needle.len() >= 4 && needle.chars().all(|ch| ch.is_ascii_hexdigit()) && c.id.starts_with(needle)))
    }

    pub fn shared(&self, a: &ContainerFacts, b: &ContainerFacts) -> Vec<String> {
        a.networks().filter(|n| b.on(n).is_some()).map(str::to_string).collect()
    }

    /// Containers `from` can find as `host` through the engine's DNS, with the network they share.
    pub fn by_name_from<'a>(&'a self, from: &ContainerFacts, host: &str) -> Vec<(&'a ContainerFacts, String)> {
        let mut found = Vec::new();
        for network in from.networks().filter(|n| self.dns_on(n)) {
            for c in self.containers.iter().filter(|c| c.id != from.id && c.answers_to(host, network)) {
                if !found.iter().any(|(f, _): &(&ContainerFacts, String)| f.id == c.id) {
                    found.push((c, network.to_string()));
                }
            }
        }
        found
    }

    /// Containers that answer to `host` on any network, with those in `project` first.
    pub fn by_name_anywhere<'a>(&'a self, host: &str, project: Option<&str>) -> Vec<&'a ContainerFacts> {
        let host = host.trim_end_matches('.');
        let mut found: Vec<&ContainerFacts> =
            self.containers.iter().filter(|c| c.answers_anywhere(host) || (c.service.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(host)))).collect();
        found.sort_by_key(|c| (c.project.as_deref() != project || project.is_none(), !c.running, c.name.clone()));
        found
    }

    /// A network's name, with its Compose key when it has one: `shop_backend (Compose network “backend”)`.
    pub fn describe_network(&self, name: &str) -> String {
        match self.network(name).and_then(|n| n.compose_key.as_deref()) {
            Some(key) if key != name => format!("{name} (Compose network “{key}”)"),
            _ => name.to_string(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Trimmed from real `wslc inspect --type container` output for the storefront demo.
    pub const STOREFRONT: &str = r#"[
      {"Id":"df64d501cae3ed8a","Name":"/storefront-api-1","State":{"Running":true},
       "Config":{"Image":"node:22-alpine","Env":["DATABASE_URL=postgres://shop:demo@db:5432/shop","REDIS_URL=redis://cache:6379","PATH=/usr/bin"],
         "Labels":{"com.docker.compose.project":"storefront","com.docker.compose.service":"api"},"Cmd":["node","-e","..."]},
       "HostConfig":{"NetworkMode":"storefront_frontend"},
       "NetworkSettings":{"Networks":{
         "storefront_backend":{"Aliases":["api","df64d501cae3"],"Gateway":"172.21.0.1","IPAddress":"172.21.0.4","IPPrefixLen":16},
         "storefront_frontend":{"Aliases":["api","df64d501cae3"],"Gateway":"172.22.0.1","IPAddress":"172.22.0.2","IPPrefixLen":16}}},
       "Ports":{"8080/tcp":[{"HostIp":"127.0.0.1","HostPort":"18080"}]}},
      {"Id":"230dbc4a1798","Name":"/storefront-db-1","State":{"Running":true},
       "Config":{"Image":"postgres:17-alpine","Env":["POSTGRES_USER=shop"],"Labels":{"com.docker.compose.project":"storefront","com.docker.compose.service":"db"}},
       "NetworkSettings":{"Networks":{"storefront_backend":{"Aliases":["db","230dbc4a1798"],"Gateway":"172.21.0.1","IPAddress":"172.21.0.2"}}},
       "Ports":{}},
      {"Id":"75627a739dba","Name":"/storefront-cache-1","State":{"Running":true},
       "Config":{"Image":"redis:8-alpine","Labels":{"com.docker.compose.project":"storefront","com.docker.compose.service":"cache"}},
       "NetworkSettings":{"Networks":{"storefront_backend":{"Aliases":["cache"],"IPAddress":"172.21.0.3"}}}},
      {"Id":"aa11","Name":"/storefront-web-1","State":{"Running":true},
       "Config":{"Image":"nginx:1.29-alpine","Labels":{"com.docker.compose.project":"storefront","com.docker.compose.service":"web"}},
       "NetworkSettings":{"Networks":{"storefront_frontend":{"Aliases":["web"],"IPAddress":"172.22.0.3"}}},
       "Ports":{"80/tcp":[{"HostIp":"127.0.0.1","HostPort":"18081"}]}},
      {"Id":"bb22","Name":"/quayside-helper-1","State":{"Running":true},"Config":{"Image":"busybox:1.37"}}
    ]"#;

    #[test]
    fn container_facts_come_from_inspect() {
        let c = containers_from_inspect(STOREFRONT);
        assert_eq!(c.len(), 4, "helpers are skipped");
        let api = &c[0];
        assert_eq!(api.name, "storefront-api-1");
        assert_eq!(api.label(), "api");
        assert_eq!(api.project.as_deref(), Some("storefront"));
        assert_eq!(api.networks().collect::<Vec<_>>(), ["storefront_backend", "storefront_frontend"]);
        assert_eq!(api.published, [Published { host_ip: Some("127.0.0.1".into()), host_port: 18080, container_port: 8080, protocol: "tcp".into() }]);
        assert_eq!(api.known_ports().into_iter().collect::<Vec<_>>(), [8080]);
        assert!(api.answers_to("api", "storefront_backend"));
        assert!(api.answers_to("storefront-api-1", "storefront_frontend"));
        assert!(!api.answers_to("storefront-api-1", "bridge"), "only on its own networks");
        assert!(!c[1].answers_to("api", "storefront_backend"));
        assert!(api.ip_matches("172.21.0.4"));
        assert_eq!(api.env[0], ("DATABASE_URL".into(), "postgres://shop:demo@db:5432/shop".into()));
    }

    #[test]
    fn docker_shaped_ports_and_stopped_bindings_are_read() {
        let json = r#"{"Id":"x","Name":"/app","State":{"Running":false},"Config":{"ExposedPorts":{"3000/tcp":{},"53/udp":{}}},
            "HostConfig":{"PortBindings":{"80/tcp":[{"HostIp":"","HostPort":"8080"}]}},"NetworkSettings":{"Ports":{}}}"#;
        let c = &containers_from_inspect(json)[0];
        assert_eq!(c.exposed.iter().copied().collect::<Vec<_>>(), [80, 3000]);
        assert_eq!(c.known_udp_ports().into_iter().collect::<Vec<_>>(), [53]);
        assert_eq!(c.published[0].host_port, 8080);
        assert_eq!(c.published[0].container_port, 80);
        assert_eq!(c.published[0].host_ip, None);
    }

    #[test]
    fn networks_read_in_docker_and_podman_shapes() {
        let docker = r#"[{"Name":"storefront_backend","Driver":"bridge","Internal":false,"IPAM":{"Config":[{"Gateway":"172.21.0.1","Subnet":"172.21.0.0/16"}]},
            "Labels":{"com.docker.compose.network":"backend","com.docker.compose.project":"storefront"}},{"Name":"bridge","Driver":"bridge"}]"#;
        let n = networks_from_inspect(EngineKind::Wslc, docker);
        assert_eq!(n[0].compose_key.as_deref(), Some("backend"));
        assert_eq!(n[0].gateway.as_deref(), Some("172.21.0.1"));
        assert!(n[0].dns && !n[1].dns, "the default bridge has no container DNS");

        let podman = r#"[{"name":"podman","driver":"bridge","dns_enabled":false,"internal":false,"subnets":[{"subnet":"10.88.0.0/16","gateway":"10.88.0.1"}]},
            {"name":"shop_db","driver":"bridge","dns_enabled":true,"internal":true,"subnets":[{"subnet":"10.89.0.0/24","gateway":"10.89.0.1"}],"labels":{"com.docker.compose.network":"db"}}]"#;
        let n = networks_from_inspect(EngineKind::Podman, podman);
        assert!(!n[0].dns && n[1].dns && n[1].internal);
        assert_eq!(n[1].gateway.as_deref(), Some("10.89.0.1"));
        assert_eq!(n[1].compose_key.as_deref(), Some("db"));
    }

    pub const STOREFRONT_NETWORKS: &str = r#"[
      {"Name":"storefront_backend","Driver":"bridge","Internal":false,"IPAM":{"Config":[{"Gateway":"172.21.0.1"}]},"Labels":{"com.docker.compose.network":"backend","com.docker.compose.project":"storefront"}},
      {"Name":"storefront_frontend","Driver":"bridge","Internal":false,"IPAM":{"Config":[{"Gateway":"172.22.0.1"}]},"Labels":{"com.docker.compose.network":"frontend","com.docker.compose.project":"storefront"}},
      {"Name":"bridge","Driver":"bridge","Internal":false}
    ]"#;

    pub fn storefront() -> Topology {
        let mut containers = containers_from_inspect(STOREFRONT);
        containers.iter_mut().find(|c| c.name == "storefront-db-1").unwrap().image_ports.insert(5432);
        containers.iter_mut().find(|c| c.name == "storefront-web-1").unwrap().image_ports.insert(80);
        Topology { kind: EngineKind::Wslc, containers, networks: networks_from_inspect(EngineKind::Wslc, STOREFRONT_NETWORKS) }
    }

    #[test]
    fn names_resolve_only_across_shared_dns_networks() {
        let t = storefront();
        let web = t.find("storefront-web-1").unwrap();
        let api = t.find("storefront-api-1").unwrap();
        assert_eq!(t.by_name_from(api, "db").len(), 1);
        assert!(t.by_name_from(web, "db").is_empty(), "web isn't on backend");
        assert_eq!(t.by_name_anywhere("db", Some("storefront"))[0].name, "storefront-db-1");
        assert_eq!(t.shared(web, api), ["storefront_frontend"]);
        assert_eq!(t.describe_network("storefront_backend"), "storefront_backend (Compose network “backend”)");
        assert!(t.find("230dbc4a").is_some());
        assert!(!t.dns_on("bridge"));
    }

    #[test]
    fn image_exposed_ports_split_by_protocol() {
        let json = r#"[{"Id":"sha256:1","RepoTags":["nginx:1.29-alpine"],"Config":{"ExposedPorts":{"80/tcp":{},"53/udp":{}}}}]"#;
        let images = image_exposed(json);
        assert!(images[0].0.contains(&"nginx:1.29-alpine".to_string()));
        assert_eq!(images[0].1.tcp.iter().copied().collect::<Vec<_>>(), [80]);
        assert_eq!(images[0].1.udp.iter().copied().collect::<Vec<_>>(), [53]);
    }
}
