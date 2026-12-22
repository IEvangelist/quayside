//! Network checks against a compose file before anything runs: the same localhost, port, network
//! and Traefik findings as for running containers, from the services as the file describes them.

use std::collections::{BTreeSet, HashMap};

use super::{
    facts::{Attachment, ContainerFacts, ImagePorts, NetworkFacts, Published, Topology},
    findings::{self, Finding, Severity},
};
use crate::engine::{compose::Project, model::EngineKind};

/// Kinds preflight already checks against the file and this PC, with better context.
const COVERED: [&str; 2] = ["port-conflict", "port-in-use"];

/// The app as its compose file describes it. Each service stands in for its container, named by
/// the service so findings read the way the file does. `images` holds the ports each image on the
/// engine declares, by the reference the service runs.
pub fn topology(kind: EngineKind, project: &Project, images: &HashMap<String, ImagePorts>) -> Topology {
    let networks = project
        .networks
        .iter()
        .map(|n| NetworkFacts {
            name: n.name.clone(),
            driver: "bridge".into(),
            internal: n.internal,
            dns: true,
            gateway: None,
            project: (!n.external).then(|| project.name.clone()),
            compose_key: (!n.external).then(|| n.key.clone()),
        })
        .collect();
    let mut containers: Vec<ContainerFacts> = project
        .services
        .iter()
        .map(|s| {
            let image = project.image(s);
            let declared = images.get(&image).cloned().unwrap_or_default();
            let mut exposed = BTreeSet::new();
            let mut udp = declared.udp.clone();
            for p in &s.ports {
                match p.protocol.as_str() {
                    "udp" => udp.insert(p.container),
                    _ => exposed.insert(p.container),
                };
            }
            for (port, protocol) in &s.extras.expose {
                match protocol.as_str() {
                    "udp" => udp.insert(*port),
                    _ => exposed.insert(*port),
                };
            }
            let container = project.container_name(s);
            let mut attachments: Vec<Attachment> = s
                .networks
                .iter()
                .filter_map(|sn| {
                    let def = project.network(&sn.key)?;
                    let mut aliases: Vec<String> = sn.aliases.clone();
                    aliases.push(container.clone());
                    aliases.extend(s.hostname.clone());
                    aliases.sort();
                    aliases.dedup();
                    Some(Attachment { network: def.name.clone(), ip: None, gateway: None, aliases })
                })
                .collect();
            attachments.sort_by(|a, b| a.network.cmp(&b.network));
            ContainerFacts {
                id: format!("compose:{}", s.name),
                name: s.name.clone(),
                image,
                running: false,
                network_mode: s.extras.network_mode.clone(),
                project: Some(project.name.clone()),
                service: Some(s.name.clone()),
                attachments,
                published: s
                    .ports
                    .iter()
                    .filter_map(|p| Some(Published { host_ip: p.host_ip.clone().filter(|ip| !ip.is_empty()), host_port: p.host?, container_port: p.container, protocol: p.protocol.clone() }))
                    .collect(),
                exposed,
                image_ports: declared.tcp,
                udp_ports: udp,
                labels: s.labels.clone(),
                env: s.environment.clone(),
                command: s.entrypoint.iter().flatten().chain(s.command.iter().flatten()).cloned().collect(),
            }
        })
        .collect();
    // `network_mode: service:x` shares x's network, names and all.
    for i in 0..containers.len() {
        if let Some(host) = containers[i].network_mode.as_deref().and_then(|m| m.strip_prefix("service:")).map(str::to_string)
            && let Some(shared) = containers.iter().find(|c| c.name == host).map(|c| c.attachments.clone())
        {
            containers[i].attachments = shared.into_iter().map(|a| Attachment { aliases: Vec::new(), ..a }).collect();
        }
    }
    Topology { kind, containers, networks }
}

/// Network findings for a compose file, shaped for preflight: nothing here stops the app from
/// starting, so problems are reported as warnings.
pub fn check(kind: EngineKind, project: &Project, images: &HashMap<String, ImagePorts>) -> Vec<Finding> {
    let topo = topology(kind, project, images);
    findings::check(&topo, &BTreeSet::new())
        .into_iter()
        .filter(|f| !COVERED.contains(&f.kind))
        .map(|f| Finding { id: format!("preflight:net:{}", f.id), severity: if f.severity == Severity::Problem { Severity::Warning } else { f.severity }, ..f })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::engine::compose;

    const FIXTURE: &str = include_str!("../../tests/fixtures/netdiag-static/compose.yaml");

    fn project(yaml: &str) -> Project {
        compose::parse_lenient(yaml, Path::new(r"C:\shop\compose.yaml"), Path::new(r"C:\shop"), &HashMap::new()).unwrap().0
    }

    fn kinds(f: &[Finding]) -> Vec<&'static str> {
        f.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn services_become_containers_on_their_networks() {
        let p = project(FIXTURE);
        let t = topology(EngineKind::Docker, &p, &HashMap::new());
        let api = t.find("api").unwrap();
        assert_eq!(api.networks().collect::<Vec<_>>(), ["shop_backend", "shop_frontend"]);
        assert!(api.answers_to("api", "shop_backend") && api.answers_to("shop-api-1", "shop_backend"));
        assert_eq!(api.published[0].host_port, 8080);
        assert_eq!(t.describe_network("shop_backend"), "shop_backend (Compose network “backend”)");
        let sidecar = t.find("metrics").unwrap();
        assert_eq!(sidecar.networks().collect::<Vec<_>>(), api.networks().collect::<Vec<_>>(), "network_mode: service:api shares api's networks");
        assert!(t.find("dns").unwrap().known_udp_ports().contains(&53));
    }

    #[test]
    fn the_fixture_finds_localhost_ports_networks_and_traefik() {
        let p = project(FIXTURE);
        let images = HashMap::from([("nginx:1.29-alpine".to_string(), ImagePorts { tcp: BTreeSet::from([80]), udp: BTreeSet::new() })]);
        let f = check(EngineKind::Docker, &p, &images);
        let mut found = kinds(&f);
        found.sort();
        assert_eq!(found, ["localhost-reference", "not-shared", "port-mismatch", "reference-port", "traefik-port"], "{f:#?}");
        assert!(f.iter().all(|f| f.id.starts_with("preflight:net:") && f.severity != Severity::Problem));
        let local = f.iter().find(|f| f.kind == "localhost-reference").unwrap();
        assert_eq!(local.containers, ["api"]);
        assert_eq!(local.snippet.as_deref(), Some("CACHE_URL=redis://cache:6379"));
        let unshared = f.iter().find(|f| f.kind == "not-shared").unwrap();
        assert_eq!(unshared.snippet.as_deref(), Some("services:\n  web:\n    networks: [frontend, backend]"));
        assert_eq!(f.iter().find(|f| f.kind == "port-mismatch").unwrap().snippet.as_deref(), Some("ports:\n  - \"8081:80\""));
    }

    #[test]
    fn a_clean_file_has_no_findings() {
        let p = project(
            "name: blog\nservices:\n  web:\n    image: nginx\n    ports: [\"8080:80\"]\n    environment:\n      API: http://api:3000\n  api:\n    image: node\n    ports: [\"3000:3000\"]\n    environment:\n      DB: postgres://db:5432/blog\n  db:\n    image: postgres\n",
        );
        assert!(check(EngineKind::Wslc, &p, &HashMap::new()).is_empty());
    }

    #[test]
    fn exposed_ports_count_as_ports_a_service_listens_on() {
        let yaml = "name: blog\nservices:\n  web:\n    image: nginx\n    environment:\n      API: http://api:9000\n  api:\n    image: node\n    ports: [\"8080:8080\"]\n    expose: [\"9000\", \"53/udp\"]\n";
        let p = project(yaml);
        assert_eq!(p.services.iter().find(|s| s.name == "api").unwrap().extras.expose, [(9000, "tcp".to_string()), (53, "udp".to_string())]);
        assert!(check(EngineKind::Wslc, &p, &HashMap::new()).is_empty(), "9000 is exposed, so web's reference is fine");
        let unexposed = project(&yaml.replace("    expose: [\"9000\", \"53/udp\"]\n", ""));
        assert_eq!(kinds(&check(EngineKind::Wslc, &unexposed, &HashMap::new())), ["reference-port"]);
    }
}
