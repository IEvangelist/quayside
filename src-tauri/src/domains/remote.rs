//! Names for a remote engine's containers (docs/specs/remote-ports.md). Its ports are on its host,
//! so a name opens a container's port through that port's forward here
//! (`engine::remote::ports`). Names land on containers as they would on this computer's engines,
//! whether their ports are forwarded or not, so forwarding one never moves a name to another
//! container. A name whose port isn't forwarded waits in the list, with the port to forward.

use std::net::{Ipv4Addr, SocketAddr};

use serde::Serialize;

use super::names::{self, Route, Table};
use crate::{
    endpoints::Protocol,
    engine::{
        model::{Container, EngineKind},
        remote::ports::{Forward, ForwardState, same_container},
    },
};

/// A name waiting for its container's port to be forwarded here.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub name: String,
    pub container_id: String,
    pub container: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub container_port: u16,
}

/// The routes for a remote engine's containers, each to its port's forward here, and the names
/// that wait for one.
pub fn table(engine: EngineKind, list: &[Container], known: &names::Known, forwards: &[Forward]) -> (Table, Vec<Waiting>) {
    // Each published TCP port as though it were on this computer's loopback, so names land where
    // they would on an engine here. The address is replaced below, or the name waits.
    let seen: Vec<Container> = list
        .iter()
        .map(|c| {
            let mut c = c.clone();
            for p in c.ports.iter_mut().filter(|p| p.host_port.is_some() && Protocol::parse(&p.protocol) == Some(Protocol::Tcp)) {
                p.host_ip = Some(Ipv4Addr::LOCALHOST.to_string());
            }
            c
        })
        .collect();
    let mut waiting = Vec::new();
    let table = names::build(Some(engine), &seen, known).keep(|mut route: Route| {
        let forward = forwards.iter().find(|f| {
            f.container_port == route.container_port
                && same_container(&f.container_id, &route.container_id)
                && f.local_port != 0
                && f.state != ForwardState::Failed
        });
        match forward {
            Some(f) => {
                route.host_port = f.local_port;
                route.upstream = SocketAddr::from((Ipv4Addr::LOCALHOST, f.local_port));
                Some(route)
            }
            None => {
                waiting.push(Waiting {
                    name: route.name,
                    container_id: route.container_id,
                    container: route.container,
                    app: route.app,
                    service: route.service,
                    container_port: route.container_port,
                });
                None
            }
        }
    });
    (table, waiting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::model::{ContainerState, PortBinding};

    fn container(id: &str, name: &str, ports: &[(u16, u16, &str)], app: Option<(&str, &str)>) -> Container {
        Container {
            id: id.into(),
            name: name.into(),
            image: "nginx:1.29-alpine".into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: "Up".into(),
            created_at: None,
            ports: ports
                .iter()
                .map(|&(host, container, protocol)| PortBinding {
                    host_ip: Some("0.0.0.0".into()),
                    host_port: Some(host),
                    container_port: container,
                    protocol: protocol.into(),
                })
                .collect(),
            compose_project: app.map(|a| a.0.into()),
            compose_service: app.map(|a| a.1.into()),
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    /// Every container read, with its Compose labels as its own.
    fn read(list: &[Container]) -> names::Known {
        let labels = list.iter().map(|c| (c.id.clone(), names::Labels { compose: c.compose_project.is_some(), ..Default::default() })).collect();
        names::Known { labels, ..Default::default() }
    }

    fn forward(container_id: &str, container_port: u16, local_port: u16, state: ForwardState) -> Forward {
        Forward {
            id: crate::engine::remote::ports::forward_id(container_id, container_port),
            engine: "e0000001".into(),
            container_id: container_id.get(..12).unwrap_or(container_id).into(),
            container: String::new(),
            app: None,
            service: None,
            container_port,
            host_ip: Some("0.0.0.0".into()),
            host_port: container_port,
            host: "build-box".into(),
            local_port,
            moved: None,
            ipv6: false,
            state,
            problem: None,
            by_app: false,
            started_ms: 0,
            restarts: 0,
            ready_ms: None,
        }
    }

    #[test]
    fn names_open_forwarded_ports_and_wait_for_the_rest() {
        let web = "aaaaaaaaaaaa1111";
        let list = vec![
            container(web, "shop-web-1", &[(8080, 80, "tcp")], Some(("shop", "web"))),
            container("bbbbbbbbbbbb2222", "aspire-dashboard", &[(18888, 18888, "tcp")], None),
            container("cccccccccccc3333", "dns", &[(5353, 53, "udp")], None),
        ];
        let forwards = [forward(web, 80, 8081, ForwardState::Listening)];
        let (table, waiting) = table(EngineKind::Docker, &list, &read(&list), &forwards);

        let route = table.lookup("web.shop.localhost").expect("a forwarded port has its name");
        assert_eq!((route.host_port, route.upstream.to_string()), (8081, "127.0.0.1:8081".to_string()), "through the forward, not the host's port");
        assert!(table.lookup("shop-web-1.localhost").is_some());
        assert!(table.lookup("aspire-dashboard.localhost").is_none());
        assert_eq!(
            waiting.iter().map(|w| (w.name.as_str(), w.container.as_str(), w.container_port)).collect::<Vec<_>>(),
            [("aspire-dashboard.localhost", "aspire-dashboard", 18888)],
            "a UDP port gets no name to wait for"
        );
    }

    #[test]
    fn a_forward_that_failed_or_has_no_port_yet_leaves_its_names_waiting() {
        let web = "aaaaaaaaaaaa1111";
        let list = vec![container(web, "shop-web-1", &[(8080, 80, "tcp")], Some(("shop", "web")))];
        for forward in [forward(web, 80, 8081, ForwardState::Failed), forward(web, 80, 0, ForwardState::Starting)] {
            let (table, waiting) = table(EngineKind::Docker, &list, &read(&list), &[forward]);
            assert!(table.routes.is_empty());
            assert_eq!(waiting.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["shop-web-1.localhost", "web.shop.localhost"]);
        }
        let reconnecting = forward(web, 80, 8081, ForwardState::Reconnecting { attempt: 1, retry_ms: 1000 });
        let (table, _) = table(EngineKind::Docker, &list, &read(&list), &[reconnecting]);
        assert_eq!(table.lookup("web.shop.localhost").map(|r| r.host_port), Some(8081), "a name stays while its forward reconnects");
    }
}
