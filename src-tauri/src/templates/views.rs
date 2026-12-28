//! A launch as the Templates page and agents see it: ports, values and connection strings, with every
//! secret masked. `reveal` fills them in, only when someone chooses Show or Copy.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{
    catalog,
    records::{Launch, LaunchKind},
};
use crate::engine::{
    error::{EngineError, EngineResult},
    model::EngineKind,
};

/// What a secret reads as until it's shown.
pub const MASK: &str = "••••••••";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LaunchView {
    pub id: String,
    pub template: String,
    pub template_name: String,
    pub icon: String,
    pub name: String,
    pub engine: EngineKind,
    pub kind: LaunchKind,
    pub container_id: Option<String>,
    pub bind: String,
    pub ports: Vec<PortShown>,
    pub volumes: Vec<String>,
    pub values: Vec<ValueShown>,
    pub connections: Vec<ConnectionShown>,
    /// Where Open in Browser goes.
    pub open: Option<OpenShown>,
    /// False when clients need no credentials.
    pub auth: bool,
    pub created_ms: u64,
    /// Whether it said it was ready, for the launch that just finished.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PortShown {
    pub id: String,
    pub label: String,
    pub host: u16,
    pub container: u16,
    pub protocol: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ValueShown {
    pub id: String,
    pub label: String,
    /// `None` for a secret.
    pub value: Option<String>,
    pub secret: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionShown {
    pub label: String,
    /// With its secrets masked.
    pub value: String,
    pub secret: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OpenShown {
    /// With any secret in it masked.
    pub url: String,
    pub secret: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Revealed {
    pub values: Vec<Shown>,
    pub connections: Vec<Shown>,
    pub open: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// A value's id, or a connection's label.
    pub key: String,
    pub value: String,
}

/// `{key}` for a launch, with each secret as `secret` says.
fn lookup<'a>(l: &'a Launch, secret: &'a dyn Fn(&str) -> String) -> impl Fn(&str) -> Option<String> + 'a {
    move |key: &str| {
        if key == "name" {
            return Some(l.name.clone());
        }
        if let Some(id) = key.strip_prefix("port.") {
            return l.ports.iter().find(|p| p.id == id).map(|p| p.host.to_string());
        }
        if l.secrets.iter().any(|s| s == key) {
            return Some(secret(key));
        }
        l.values.get(key).cloned()
    }
}

fn names_secret(l: &Launch, text: &str) -> bool {
    catalog::placeholders(text).iter().any(|k| l.secrets.contains(k))
}

pub fn launch_view(l: &Launch, ready: Option<bool>) -> LaunchView {
    let t = catalog::find(&l.template).ok();
    let mask = |_: &str| MASK.to_string();
    let look = lookup(l, &mask);
    let label_of = |id: &str| t.and_then(|t| t.value(id)).map(|v| v.label.clone()).unwrap_or_else(|| id.to_string());
    let mut values: Vec<ValueShown> = Vec::new();
    match t {
        Some(t) => {
            for v in &t.values {
                let secret = l.secrets.contains(&v.id);
                if secret || l.values.contains_key(&v.id) {
                    values.push(ValueShown {
                        id: v.id.clone(),
                        label: v.label.clone(),
                        value: if secret { None } else { l.values.get(&v.id).cloned() },
                        secret,
                    });
                }
            }
        }
        None => {
            values.extend(l.values.iter().map(|(k, v)| ValueShown { id: k.clone(), label: label_of(k), value: Some(v.clone()), secret: false }));
            values.extend(l.secrets.iter().map(|k| ValueShown { id: k.clone(), label: label_of(k), value: None, secret: true }));
        }
    }
    let connections = t
        .map(|t| {
            t.connections
                .iter()
                .filter_map(|c| {
                    catalog::render(&c.value, &look).ok().map(|value| ConnectionShown { label: c.label.clone(), value, secret: names_secret(l, &c.value) })
                })
                .collect()
        })
        .unwrap_or_default();
    let open = t.and_then(|t| t.open.as_ref()).and_then(|o| {
        let port = l.ports.iter().find(|p| p.id == o.port)?.host;
        let path = catalog::render(&o.path, &look).ok()?;
        Some(OpenShown { url: format!("http://localhost:{port}{path}"), secret: names_secret(l, &o.path) })
    });
    LaunchView {
        id: l.id.clone(),
        template: l.template.clone(),
        template_name: t.map(|t| t.name.clone()).unwrap_or_else(|| l.template.clone()),
        icon: t.map(|t| t.icon.clone()).unwrap_or_else(|| "layers".into()),
        name: l.name.clone(),
        engine: l.engine,
        kind: l.kind,
        container_id: l.container_id.clone(),
        bind: l.bind.clone(),
        ports: l
            .ports
            .iter()
            .map(|p| PortShown {
                id: p.id.clone(),
                label: t.and_then(|t| t.port(&p.id)).map(|tp| tp.label.clone()).unwrap_or_else(|| p.id.clone()),
                host: p.host,
                container: p.container,
                protocol: p.protocol.clone(),
            })
            .collect(),
        volumes: l.volumes.clone(),
        values,
        connections,
        open,
        auth: t.is_none_or(|t| t.auth),
        created_ms: l.created_ms,
        ready,
    }
}

/// A launch's values and connection strings in full, with its secrets from the credential store.
pub fn reveal(l: &Launch, secrets: &BTreeMap<String, String>) -> EngineResult<Revealed> {
    let missing: Vec<&String> = l.secrets.iter().filter(|s| !secrets.contains_key(*s)).collect();
    if !missing.is_empty() {
        return Err(EngineError::InvalidInput(format!(
            "{}'s {} isn't in the credential store any more. Remove the launch and launch it again.",
            l.name,
            missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        )));
    }
    let real = |key: &str| secrets.get(key).cloned().unwrap_or_default();
    let look = lookup(l, &real);
    let t = catalog::find(&l.template).ok();
    let mut values: Vec<Shown> = l.values.iter().map(|(k, v)| Shown { key: k.clone(), value: v.clone() }).collect();
    values.extend(l.secrets.iter().map(|k| Shown { key: k.clone(), value: real(k) }));
    let connections = t
        .map(|t| t.connections.iter().filter_map(|c| catalog::render(&c.value, &look).ok().map(|value| Shown { key: c.label.clone(), value })).collect())
        .unwrap_or_default();
    let open = t.and_then(|t| t.open.as_ref()).and_then(|o| {
        let port = l.ports.iter().find(|p| p.id == o.port)?.host;
        Some(format!("http://localhost:{port}{}", catalog::render(&o.path, &look).ok()?))
    });
    Ok(Revealed { values, connections, open })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::records::LaunchPort;

    fn postgres() -> Launch {
        Launch {
            id: "0123456789abcdef".into(),
            template: "postgres".into(),
            name: "pg-2".into(),
            engine: EngineKind::Docker,
            kind: LaunchKind::Container,
            container_id: Some("abc".into()),
            bind: "127.0.0.1".into(),
            ports: vec![LaunchPort { id: "postgres".into(), host: 5433, container: 5432, protocol: "tcp".into() }],
            volumes: vec!["pg-2-data".into()],
            values: BTreeMap::from([("user".to_string(), "postgres".to_string()), ("database".to_string(), "app".to_string())]),
            secrets: vec!["password".into()],
            created_ms: 1,
            file: None,
        }
    }

    #[test]
    fn secrets_stay_masked_until_revealed() {
        let view = launch_view(&postgres(), None);
        assert_eq!(view.template_name, "PostgreSQL");
        let url = &view.connections[0];
        assert_eq!(url.value, format!("postgresql://postgres:{MASK}@localhost:5433/app"));
        assert!(url.secret);
        let password = view.values.iter().find(|v| v.id == "password").unwrap();
        assert_eq!((password.value.as_deref(), password.secret), (None, true));
        let shown = reveal(&postgres(), &BTreeMap::from([("password".to_string(), "Real1Secret".to_string())])).unwrap();
        assert_eq!(shown.connections[0].value, "postgresql://postgres:Real1Secret@localhost:5433/app");
        assert!(shown.values.iter().any(|v| v.key == "password" && v.value == "Real1Secret"));
    }

    #[test]
    fn a_missing_secret_says_so() {
        let err = reveal(&postgres(), &BTreeMap::new()).unwrap_err().to_string();
        assert!(err.contains("credential store"), "{err}");
    }

    #[test]
    fn a_sign_in_link_is_masked_too() {
        let l = Launch {
            template: "aspire-dashboard".into(),
            name: "aspire".into(),
            ports: vec![
                LaunchPort { id: "ui".into(), host: 18888, container: 18888, protocol: "tcp".into() },
                LaunchPort { id: "otlp_grpc".into(), host: 4317, container: 18889, protocol: "tcp".into() },
                LaunchPort { id: "otlp_http".into(), host: 4318, container: 18890, protocol: "tcp".into() },
            ],
            values: BTreeMap::new(),
            secrets: vec!["token".into()],
            ..postgres()
        };
        let view = launch_view(&l, Some(true));
        let open = view.open.unwrap();
        assert_eq!(open.url, format!("http://localhost:18888/login?t={MASK}"));
        assert!(open.secret);
        assert_eq!(view.ready, Some(true));
        let shown = reveal(&l, &BTreeMap::from([("token".to_string(), "Tok3n".to_string())])).unwrap();
        assert_eq!(shown.open.as_deref(), Some("http://localhost:18888/login?t=Tok3n"));
    }

    #[test]
    fn a_launch_of_a_template_quayside_no_longer_has_still_shows() {
        let l = Launch { template: "retired".into(), ..postgres() };
        let view = launch_view(&l, None);
        assert_eq!(view.template_name, "retired");
        assert!(view.connections.is_empty());
        assert_eq!(view.ports[0].host, 5433);
    }
}
