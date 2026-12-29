//! Ports a sandbox opens to this computer, on 127.0.0.1 only. The sandbox stays on its internal
//! network with no way out; each port gets a small forwarder next to it, like the egress gateway:
//! BusyBox `nc`, pinned by digest, on the sandbox's network and on a network the engine can publish
//! from, passing each connection from 127.0.0.1:<host port> to the sandbox's port. The forwarder
//! only ever connects to the sandbox, so it's no way out either.

use serde::{Deserialize, Serialize};

use super::{Sandbox, container_name, ensure_image, ensure_network, inner_network, outer_network};
use crate::engine::{
    ACTION_TIMEOUT, Backend, ContainerAction, EnvVar, ObjectType, PortSpec, RunSpec,
    error::{EngineError, EngineResult},
    model::{Container, ContainerState, EngineKind},
};

/// BusyBox 1.37, pinned by digest: its `nc` listens and runs a second `nc` for each connection.
pub const FORWARDER_IMAGE: &str = "docker.io/library/busybox:1.37@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
/// The label on a port's forwarder, with the sandbox's id.
pub const LABEL_PORT: &str = "dev.quayside.sandbox-port";
pub const MAX_PORTS: usize = 16;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    /// The port the program in the sandbox listens on.
    pub port: u16,
    /// Where it answers on this computer, at 127.0.0.1.
    pub host_port: u16,
}

/// A port as the user asks for it: the host port is the same one unless they pick another.
#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewPort {
    pub port: u16,
    #[serde(default)]
    pub host_port: Option<u16>,
}

/// Why this engine can't open a sandbox's ports, if it can't.
pub fn refusal(engine: EngineKind) -> Option<String> {
    match engine {
        EngineKind::Docker | EngineKind::Podman => None,
        EngineKind::Apple => Some(
            "Apple's containers each run in a VM with an address of its own, so Quayside doesn't open ports to them. Reach the sandbox at its address instead."
                .into(),
        ),
        EngineKind::Wslc => Some("WSL Containers can't run sandboxes.".into()),
        EngineKind::WindowsContainers => Some("Windows containers can't run sandboxes, which run Linux images.".into()),
    }
}

/// Checks a list of ports: each from 1 to 65535, none twice inside or out.
pub fn checked(asked: &[NewPort]) -> EngineResult<Vec<Port>> {
    if asked.len() > MAX_PORTS {
        return Err(EngineError::InvalidInput(format!("A sandbox can open at most {MAX_PORTS} ports.")));
    }
    let mut ports: Vec<Port> = Vec::new();
    for p in asked {
        let host_port = p.host_port.unwrap_or(p.port);
        if p.port == 0 || host_port == 0 {
            return Err(EngineError::InvalidInput("Port numbers run from 1 to 65535.".into()));
        }
        if ports.iter().any(|q| q.port == p.port) {
            return Err(EngineError::InvalidInput(format!("Port {} is listed twice.", p.port)));
        }
        if ports.iter().any(|q| q.host_port == host_port) {
            return Err(EngineError::InvalidInput(format!("Two ports would answer at 127.0.0.1:{host_port}.")));
        }
        ports.push(Port { port: p.port, host_port });
    }
    Ok(ports)
}

pub fn forwarder_name(id: &str, port: u16) -> String {
    format!("quayside-sbx-{id}-port-{port}")
}

/// Whether a container is one of a sandbox's port forwarders.
pub fn forwards_for(id: &str, container: &str) -> bool {
    container.strip_prefix(&format!("quayside-sbx-{id}-port-")).is_some_and(|port| port.parse::<u16>().is_ok())
}

/// A port's forwarder: published on 127.0.0.1 from the sandbox's way-out network, joined to its
/// internal network before it starts, so it can reach the sandbox by name.
pub fn forwarder_spec(s: &Sandbox, p: Port) -> RunSpec {
    RunSpec {
        image: FORWARDER_IMAGE.into(),
        name: Some(forwarder_name(&s.id, p.port)),
        labels: vec![EnvVar { key: LABEL_PORT.into(), value: s.id.clone() }],
        network: Some(outer_network(&s.id)),
        ports: vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(p.host_port), container_port: p.port, protocol: "tcp".into() }],
        entrypoint: Some("nc".into()),
        args: Some(vec!["-lk".into(), "-p".into(), p.port.to_string(), "-e".into(), "nc".into(), container_name(&s.id), p.port.to_string()]),
        ..Default::default()
    }
}

/// Whether the sandbox's container has no network at all, so nothing can reach it.
pub fn without_network(inspect: &serde_json::Value) -> bool {
    inspect.pointer("/HostConfig/NetworkMode").and_then(serde_json::Value::as_str) == Some("none")
}

/// Opens one port: makes its forwarder the first time, then starts it.
pub async fn open(backend: &Backend, s: &Sandbox, p: Port, containers: &[Container]) -> EngineResult<()> {
    if let Some(reason) = refusal(backend.kind) {
        return Err(EngineError::Unsupported(reason));
    }
    let name = forwarder_name(&s.id, p.port);
    match containers.iter().find(|c| c.name == name) {
        None => {
            ensure_network(backend, &inner_network(&s.id), true).await?;
            ensure_network(backend, &outer_network(&s.id), false).await?;
            ensure_image(backend, FORWARDER_IMAGE).await?;
            backend.run(backend.args_spec(&forwarder_spec(s, p), false)?, ACTION_TIMEOUT).await?;
            backend.network_connect(&inner_network(&s.id), &name, None).await?;
            backend.container_action(&name, ContainerAction::Start).await
        }
        Some(c) if c.state != ContainerState::Running => backend.container_action(&name, ContainerAction::Start).await,
        Some(_) => Ok(()),
    }
}

/// Closes one port, removing its forwarder.
pub async fn close(backend: &Backend, s: &Sandbox, port: u16, containers: &[Container]) -> EngineResult<()> {
    let name = forwarder_name(&s.id, port);
    if containers.iter().any(|c| c.name == name) {
        backend.remove(ObjectType::Container, &name, true).await?;
    }
    Ok(())
}

/// The forwarders of a sandbox, by the containers the engine lists.
pub fn forwarders<'a>(s: &Sandbox, containers: &'a [Container]) -> Vec<&'a Container> {
    containers.iter().filter(|c| forwards_for(&s.id, &c.name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::tests::sample;

    #[test]
    fn ports_are_checked_and_default_to_the_same_number() {
        let asked = [NewPort { port: 3000, host_port: None }, NewPort { port: 5173, host_port: Some(15173) }];
        assert_eq!(checked(&asked).unwrap(), vec![Port { port: 3000, host_port: 3000 }, Port { port: 5173, host_port: 15173 }]);
        assert!(checked(&[NewPort { port: 0, host_port: None }]).is_err());
        assert!(checked(&[NewPort { port: 80, host_port: None }, NewPort { port: 80, host_port: Some(81) }]).unwrap_err().to_string().contains("twice"));
        assert!(
            checked(&[NewPort { port: 80, host_port: Some(9000) }, NewPort { port: 81, host_port: Some(9000) }])
                .unwrap_err()
                .to_string()
                .contains("127.0.0.1:9000")
        );
        let many: Vec<NewPort> = (1..=17).map(|p| NewPort { port: p, host_port: None }).collect();
        assert!(checked(&many).is_err());
        assert!(refusal(EngineKind::Apple).is_some() && refusal(EngineKind::Podman).is_none());
    }

    #[test]
    fn a_forwarder_publishes_on_loopback_and_reaches_only_its_sandbox() {
        let s = sample();
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        let args = backend.args_spec(&forwarder_spec(&s, Port { port: 3000, host_port: 13000 }), false).unwrap();
        let has = |pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
        assert_eq!(args[0], "create");
        assert!(has(&["--publish", "127.0.0.1:13000:3000/tcp"]), "{args:?}");
        assert!(has(&["--network", &outer_network(&s.id)]));
        assert!(has(&["--entrypoint", "nc"]));
        assert!(args.ends_with(&["-lk".into(), "-p".into(), "3000".into(), "-e".into(), "nc".into(), container_name(&s.id), "3000".into()]), "{args:?}");
        assert!(!args.iter().any(|a| a == "--runtime"), "the forwarder runs outside the sandbox's kernel");
        assert!(FORWARDER_IMAGE.contains("@sha256:"));
        assert!(without_network(&serde_json::json!({ "HostConfig": { "NetworkMode": "none" } })));
        assert!(!without_network(&serde_json::json!({ "HostConfig": { "NetworkMode": "quayside-sbx-1a2b3c4d" } })));
    }
}
