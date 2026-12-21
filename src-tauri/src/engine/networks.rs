//! Network membership, connect and disconnect. Members come from container inspect, which every
//! engine reports the same way, rather than from network inspect, which Podman leaves out.

use serde::Serialize;
use serde_json::Value;

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    model::EngineKind,
    volumes::is_helper,
};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMember {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub ip: Option<String>,
    pub mac: Option<String>,
    pub aliases: Vec<String>,
}

pub fn members_of(inspect: &str, network: &str) -> Vec<NetworkMember> {
    let value: Value = serde_json::from_str(inspect.trim()).unwrap_or_default();
    let items = match value {
        Value::Array(items) => items,
        other => vec![other],
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let mut members: Vec<NetworkMember> = items
        .iter()
        .filter_map(|c| {
            let n = c.pointer("/NetworkSettings/Networks")?.get(network)?;
            let name = c.get("Name").and_then(Value::as_str).unwrap_or_default().trim_start_matches('/').to_string();
            let prefix = n.get("IPPrefixLen").and_then(Value::as_u64).filter(|p| *p > 0);
            Some(NetworkMember {
                id: c.get("Id").and_then(Value::as_str).unwrap_or_default().to_string(),
                running: c.pointer("/State/Running").and_then(Value::as_bool).unwrap_or(false),
                ip: text(n.get("IPAddress")).map(|ip| prefix.map_or(ip.clone(), |p| format!("{ip}/{p}"))),
                mac: text(n.get("MacAddress")),
                aliases: n
                    .get("Aliases")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
                name,
            })
        })
        .filter(|m| !is_helper(&m.name))
        .collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));
    members
}

/// Networks that containers can't be attached to or detached from by name.
fn fixed(network: &str) -> bool {
    matches!(network, "host" | "none")
}

impl Backend {
    pub async fn network_members(&self, network: &str) -> EngineResult<Vec<NetworkMember>> {
        let network = operand(network, "network")?;
        let ids: Vec<String> = self.containers().await?.into_iter().map(|c| c.id).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = if self.kind == EngineKind::Podman {
            vec!["container".into(), "inspect".into()]
        } else {
            vec!["inspect".into(), "--type".into(), "container".into()]
        };
        args.extend(ids);
        Ok(members_of(&self.run(args, QUERY_TIMEOUT).await?, &network))
    }

    pub async fn network_connect(&self, network: &str, container: &str, alias: Option<&str>) -> EngineResult<()> {
        let network = operand(network, "network")?;
        if fixed(&network) {
            return Err(EngineError::InvalidInput(format!("Containers join the {network} network only when they're created.")));
        }
        let mut args: Vec<String> = vec!["network".into(), "connect".into()];
        if let Some(alias) = alias.map(str::trim).filter(|a| !a.is_empty()) {
            if !alias.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
                return Err(EngineError::InvalidInput("Aliases use letters, numbers, _ . and - only.".into()));
            }
            let flag = if self.kind == EngineKind::Wslc { "--network-alias" } else { "--alias" };
            args.extend([flag.into(), operand(alias, "alias")?]);
        }
        let container = operand(container, "container")?;
        args.extend([network.clone(), container.clone()]);
        self.run(args, ACTION_TIMEOUT).await.map(drop).map_err(|e| match &e {
            // Rootless Podman starts containers on pasta or slirp4netns unless given a network.
            EngineError::Command { message, .. } if message.contains("invalid network mode") => {
                let mode = message.split('"').nth(1).unwrap_or("its own networking");
                EngineError::InvalidInput(format!("{container} uses rootless Podman's {mode} networking, so it can only join {network} when it's created. Recreate it on {network}."))
            }
            _ => e,
        })
    }

    pub async fn network_disconnect(&self, network: &str, container: &str) -> EngineResult<()> {
        let network = operand(network, "network")?;
        if fixed(&network) {
            return Err(EngineError::InvalidInput(format!("Containers leave the {network} network only when they're recreated.")));
        }
        self.run(vec!["network".into(), "disconnect".into(), network, operand(container, "container")?], ACTION_TIMEOUT).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_come_from_container_inspect() {
        let inspect = r#"[{"Id":"a","Name":"/web","State":{"Running":true},"NetworkSettings":{"Networks":{"backend":{"IPAddress":"10.0.0.2","IPPrefixLen":24,"MacAddress":"02:42","Aliases":["api"]},"bridge":{}}}},
            {"Id":"b","Name":"/db","State":{"Running":false},"NetworkSettings":{"Networks":{"bridge":{"IPAddress":""}}}}]"#;
        let m = members_of(inspect, "backend");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].name, "web");
        assert_eq!(m[0].ip.as_deref(), Some("10.0.0.2/24"));
        assert_eq!(m[0].aliases, ["api"]);
        let bridge = members_of(inspect, "bridge");
        assert_eq!(bridge.len(), 2);
        assert_eq!(bridge.iter().find(|x| x.name == "db").unwrap().ip, None);
    }
}
