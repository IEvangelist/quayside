//! Everything a launch decides before it touches the engine: a free name, free ports, generated
//! values, and the container or Compose file that runs them. All of it is checked here, so the
//! webview and agents can only ask, never dictate.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;

use super::{
    catalog::{self, Generate, Template},
    records::{self, LaunchPort},
};
use crate::engine::{
    Backend, EnvVar, HealthSpec, ObjectType, PortSpec, RunSpec, VolumeSpec,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

/// The label that marks a container or volume Quayside made from a template, with the template's id.
pub const LABEL_TEMPLATE: &str = "dev.quayside.template";
/// The label with the launch's id.
pub const LABEL_LAUNCH: &str = "dev.quayside.template.launch";
/// Where ports publish unless the person asks for every interface.
pub const LOOPBACK: &str = "127.0.0.1";
pub const EVERY_INTERFACE: &str = "0.0.0.0";
/// How far past its preferred port a port looks before asking the OS for any free one.
const PORT_SEARCH: u16 = 200;

/// Why `name` can't name a launch, if it can't. It has to work as a container name, a Compose app
/// name, the start of a volume name and a host name on every engine.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let ok = (1..=40).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    (!ok).then_some("Use up to 40 lowercase letters, digits and hyphens, starting with a letter or digit.")
}

/// The volumes a launch named `name` keeps its data in.
pub fn volume_names(t: &Template, name: &str) -> Vec<String> {
    if t.is_stack() {
        t.stack_text().map(catalog::stack_volumes).unwrap_or_default().iter().map(|k| format!("{name}_{k}")).collect()
    } else {
        t.volumes.iter().map(|v| format!("{name}-{}", v.id)).collect()
    }
}

/// What's already on the engine that a new launch mustn't collide with.
#[derive(Debug, Default, Clone)]
pub struct Taken {
    /// Container names, Compose apps and launches.
    pub names: BTreeSet<String>,
    pub volumes: BTreeSet<String>,
    /// Host ports the engine's containers publish.
    pub ports: BTreeSet<u16>,
}

impl Taken {
    pub async fn read(backend: &Backend, data_dir: &Path) -> EngineResult<Taken> {
        let (containers, volumes) = tokio::join!(backend.containers(), backend.volumes());
        let containers = containers?;
        let mut taken = Taken::default();
        for c in &containers {
            taken.names.insert(c.name.trim_start_matches('/').to_string());
            if let Some(project) = &c.compose_project {
                taken.names.insert(project.clone());
            }
            taken.ports.extend(c.ports.iter().filter_map(|p| p.host_port));
        }
        taken.volumes.extend(volumes?.into_iter().map(|v| v.name));
        taken.names.extend(records::load(data_dir).launches.into_iter().filter(|l| l.engine == backend.kind).map(|l| l.name));
        Ok(taken)
    }

    /// Why `name` is taken for `t`, if it is. Its volumes count: a new launch mustn't start on an
    /// old launch's data, which has someone else's passwords in it.
    pub fn name_problem(&self, t: &Template, name: &str) -> Option<String> {
        if let Some(problem) = name_problem(name) {
            return Some(problem.into());
        }
        if self.names.contains(name) {
            return Some(format!("{name} is already a container or app here. Choose another name."));
        }
        volume_names(t, name)
            .into_iter()
            .find(|v| self.volumes.contains(v))
            .map(|v| format!("A volume named {v} is already here, from an earlier launch. Choose another name, or remove that volume."))
    }

    /// The first free name: the template's id, then `<id>-2`, `<id>-3`…
    pub fn suggest(&self, t: &Template) -> String {
        std::iter::once(t.id.clone()).chain((2..).map(|n| format!("{}-{n}", t.id))).find(|n| self.name_problem(t, n).is_none()).unwrap_or_else(|| t.id.clone())
    }
}

/// Whether nothing on this computer listens on `port` on 127.0.0.1. Only loopback is tried: a
/// listener on every interface would set off the Windows Firewall prompt.
pub fn port_free(port: u16, protocol: &str) -> bool {
    match protocol {
        "udp" => std::net::UdpSocket::bind((LOOPBACK, port)).is_ok(),
        _ => std::net::TcpListener::bind((LOOPBACK, port)).is_ok(),
    }
}

/// A port the OS says is free right now.
fn any_free_port(protocol: &str) -> Option<u16> {
    match protocol {
        "udp" => std::net::UdpSocket::bind((LOOPBACK, 0)).and_then(|s| s.local_addr()).map(|a| a.port()).ok(),
        _ => std::net::TcpListener::bind((LOOPBACK, 0)).and_then(|l| l.local_addr()).map(|a| a.port()).ok(),
    }
}

/// The host port for each of `t`'s ports: the one asked for, checked, or its preferred port, or the
/// next one up that's free and isn't another template's usual port.
pub fn pick_ports(t: &Template, asked: &BTreeMap<String, u16>, taken: &Taken, free: &dyn Fn(u16, &str) -> bool) -> Result<Vec<LaunchPort>, String> {
    if let Some(unknown) = asked.keys().find(|id| t.port(id).is_none()) {
        return Err(format!("{} has no port named {}.", t.name, catalog::visible(unknown)));
    }
    let usual: BTreeSet<u16> = catalog::catalog().map(|c| c.templates.iter().flat_map(|t| t.ports.iter().map(|p| p.preferred)).collect()).unwrap_or_default();
    let mut chosen: Vec<LaunchPort> = Vec::new();
    let in_use = |port: u16, chosen: &[LaunchPort]| taken.ports.contains(&port) || chosen.iter().any(|c| c.host == port);
    // Ports asked for first, so a picked one never takes a port someone typed.
    let mut picked: BTreeMap<&str, u16> = BTreeMap::new();
    for p in &t.ports {
        if let Some(&port) = asked.get(&p.id) {
            if port < 1024 {
                return Err(format!("Port {port} needs administrator rights. Use 1024 or above."));
            }
            if picked.values().any(|&x| x == port) {
                return Err(format!("Port {port} is asked for twice."));
            }
            if taken.ports.contains(&port) || !free(port, &p.protocol) {
                return Err(format!("Port {port} is in use. Choose another, or leave it empty for Quayside to pick one."));
            }
            picked.insert(&p.id, port);
        }
    }
    for p in &t.ports {
        let host = match picked.get(p.id.as_str()) {
            Some(&port) => port,
            None => {
                let mine = |port: u16| picked.values().any(|&x| x == port);
                let mut candidates =
                    std::iter::once(p.preferred).chain((1..=PORT_SEARCH).filter_map(|n| p.preferred.checked_add(n)).filter(|port| !usual.contains(port)));
                candidates
                    .find(|&port| !mine(port) && !in_use(port, &chosen) && free(port, &p.protocol))
                    .or_else(|| any_free_port(&p.protocol).filter(|&port| !mine(port) && !in_use(port, &chosen)))
                    .ok_or_else(|| format!("Quayside found no free port for {}.", p.label))?
            }
        };
        chosen.push(LaunchPort { id: p.id.clone(), host, container: p.container.for_host(host), protocol: p.protocol.clone() });
    }
    Ok(chosen)
}

// ───────────── Values ─────────────

const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const UPPER_DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The longest value a person can type in, such as an auth token.
const MAX_INPUT: usize = 512;

fn random(len: usize) -> EngineResult<Vec<u8>> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(bytes)
}

/// `len` characters from `alphabet`, each equally likely.
fn random_text(alphabet: &[u8], len: usize) -> EngineResult<String> {
    // Bytes at or past the largest multiple of the alphabet's size would favor its first characters.
    let limit = 256 - 256 % alphabet.len();
    let mut out = String::with_capacity(len);
    while out.len() < len {
        for b in random(len * 2)? {
            if (b as usize) < limit && out.len() < len {
                out.push(alphabet[b as usize % alphabet.len()] as char);
            }
        }
    }
    Ok(out)
}

pub fn generate(kind: Generate) -> EngineResult<String> {
    match kind {
        Generate::Password => loop {
            let candidate = random_text(ALNUM, 24)?;
            let has = |f: fn(&char) -> bool| candidate.chars().any(|c| f(&c));
            // Three kinds of character meet SQL Server's password rules, the strictest here.
            if has(char::is_ascii_uppercase) && has(char::is_ascii_lowercase) && has(char::is_ascii_digit) {
                return Ok(candidate);
            }
        },
        Generate::Secret => random_text(ALNUM, 40),
        Generate::AccessKey => random_text(UPPER_DIGITS, 20),
        Generate::ClusterId => Ok(URL_SAFE_NO_PAD.encode(random(16)?)),
    }
}

/// Every value `t` names: its fixed ones, fresh generated ones and the ones typed in.
pub fn values(t: &Template, inputs: &BTreeMap<String, String>) -> EngineResult<BTreeMap<String, String>> {
    if let Some(unknown) = inputs.keys().find(|id| t.value(id).is_none_or(|v| v.input.is_none())) {
        return Err(EngineError::InvalidInput(format!("{} doesn't take {}.", t.name, catalog::visible(unknown))));
    }
    let mut out = BTreeMap::new();
    for v in &t.values {
        let value = if let Some(fixed) = &v.value {
            fixed.clone()
        } else if let Some(kind) = v.generate {
            generate(kind)?
        } else {
            let typed = inputs.get(&v.id).map(|s| s.trim()).unwrap_or_default();
            if typed.is_empty() {
                return Err(EngineError::InvalidInput(format!("Enter the {}.", v.label.to_lowercase())));
            }
            if typed.len() > MAX_INPUT || typed.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(EngineError::InvalidInput(format!(
                    "The {} can't have spaces or line breaks, or be longer than {MAX_INPUT} characters.",
                    v.label.to_lowercase()
                )));
            }
            typed.to_string()
        };
        out.insert(v.id.clone(), value);
    }
    Ok(out)
}

/// What `{key}` means for this launch.
pub fn lookup<'a>(name: &'a str, values: &'a BTreeMap<String, String>, ports: &'a [LaunchPort]) -> impl Fn(&str) -> Option<String> + 'a {
    move |key: &str| {
        if key == "name" {
            return Some(name.to_string());
        }
        if let Some(id) = key.strip_prefix("port.") {
            return ports.iter().find(|p| p.id == id).map(|p| p.host.to_string());
        }
        values.get(key).cloned()
    }
}

fn rendered(text: &str, look: &dyn Fn(&str) -> Option<String>) -> EngineResult<String> {
    catalog::render(text, look).map_err(|e| EngineError::Io(format!("The template is broken: {e}")))
}

/// The container a single-image template runs as.
pub fn run_spec(
    t: &Template,
    name: &str,
    launch: &str,
    values: &BTreeMap<String, String>,
    ports: &[LaunchPort],
    bind: &str,
    keep_data: bool,
) -> EngineResult<RunSpec> {
    let image = t.image.clone().ok_or_else(|| EngineError::InvalidInput(format!("{} runs as an app, not a container.", t.name)))?;
    let look = lookup(name, values, ports);
    let mut env = Vec::new();
    for (key, value) in &t.env {
        env.push(EnvVar { key: key.clone(), value: rendered(value, &look)? });
    }
    if let Some(a) = &t.accept
        && let Some(key) = &a.env
    {
        env.push(EnvVar { key: key.clone(), value: a.value.clone() });
    }
    let args = match &t.command {
        Some(command) => Some(command.iter().map(|a| rendered(a, &look)).collect::<EngineResult<Vec<_>>>()?),
        None => None,
    };
    let volumes = if keep_data {
        t.volumes.iter().map(|v| VolumeSpec { source: format!("{name}-{}", v.id), target: v.target.clone(), read_only: false }).collect()
    } else {
        Vec::new()
    };
    Ok(RunSpec {
        image,
        name: Some(name.to_string()),
        ports: ports
            .iter()
            .map(|p| PortSpec { host_ip: Some(bind.to_string()), host_port: Some(p.host), container_port: p.container, protocol: p.protocol.clone() })
            .collect(),
        env,
        volumes,
        args,
        hostname: t.hostname.as_deref().map(|h| rendered(h, &look)).transpose()?,
        labels: labels(t, launch),
        health: t.health.as_ref().map(|h| HealthSpec {
            disable: false,
            command: Some(h.command.clone()),
            interval: Some(h.interval.clone()),
            timeout: Some(h.timeout.clone()),
            retries: Some(h.retries),
            start_period: Some(h.start_period.clone()),
        }),
        ..Default::default()
    })
}

pub fn labels(t: &Template, launch: &str) -> Vec<EnvVar> {
    vec![EnvVar { key: LABEL_TEMPLATE.into(), value: t.id.clone() }, EnvVar { key: LABEL_LAUNCH.into(), value: launch.to_string() }]
}

/// A stack's Compose file and `.env` for one launch, and every variable the file reads (secrets
/// included) for reading it now. Secrets stay out of `.env`.
pub struct StackFiles {
    pub compose: String,
    pub env: String,
    pub variables: HashMap<String, String>,
}

pub fn stack_files(t: &Template, name: &str, values: &BTreeMap<String, String>, ports: &[LaunchPort], bind: &str) -> EngineResult<StackFiles> {
    let text = t.stack_text().ok_or_else(|| EngineError::InvalidInput(format!("{} runs as a container, not an app.", t.name)))?;
    let mut plain: Vec<(String, String)> = vec![("QS_NAME".into(), name.to_string()), ("QS_BIND".into(), bind.to_string())];
    plain.extend(ports.iter().map(|p| (catalog::stack_port_var(&p.id), p.host.to_string())));
    if let Some(a) = &t.accept {
        plain.push(("QS_ACCEPT".into(), a.value.clone()));
    }
    let mut variables: HashMap<String, String> = plain.iter().cloned().collect();
    for v in &t.values {
        let Some(value) = values.get(&v.id) else { continue };
        variables.insert(catalog::stack_var(&v.id), value.clone());
        if !v.secret {
            plain.push((catalog::stack_var(&v.id), value.clone()));
        }
    }
    let mut env = String::from("# Written by Quayside for this launch. Its passwords are in the credential store, not here.\n");
    for (key, value) in &plain {
        env.push_str(&format!("{key}={value}\n"));
    }
    Ok(StackFiles { compose: format!("name: {name}\n{text}"), env, variables })
}

// ───────────── What the Launch dialog shows first ─────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub template: String,
    pub engine: EngineKind,
    /// A free name to start from.
    pub name: String,
    pub ports: Vec<PlannedPort>,
    /// The volumes a launch with the suggested name keeps its data in.
    pub volumes: Vec<String>,
    /// Images it would download, as people read them; empty when the engine has them all.
    pub downloads: Vec<String>,
    /// When its licenses were accepted on this computer, if they were.
    pub accepted_ms: Option<u64>,
    /// Names the engine already uses, and its volumes, so the dialog can say so as someone types.
    pub taken: Vec<String>,
    pub taken_volumes: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPort {
    pub id: String,
    pub label: String,
    pub host: u16,
    pub container: u16,
    pub preferred: u16,
    pub protocol: String,
}

pub async fn plan(backend: &Backend, data_dir: &Path, t: &Template) -> EngineResult<Plan> {
    let taken = Taken::read(backend, data_dir).await?;
    let name = taken.suggest(t);
    let ports = pick_ports(t, &BTreeMap::new(), &taken, &port_free).map_err(EngineError::InvalidInput)?;
    let mut downloads = Vec::new();
    for image in t.images() {
        if backend.inspect(ObjectType::Image, &image).await.is_err() {
            downloads.push(catalog::display_image(&image));
        }
    }
    Ok(Plan {
        template: t.id.clone(),
        engine: backend.kind,
        volumes: volume_names(t, &name),
        name,
        ports: ports
            .iter()
            .filter_map(|p| {
                t.port(&p.id).map(|tp| PlannedPort {
                    id: p.id.clone(),
                    label: tp.label.clone(),
                    host: p.host,
                    container: p.container,
                    preferred: tp.preferred,
                    protocol: p.protocol.clone(),
                })
            })
            .collect(),
        downloads,
        accepted_ms: records::load(data_dir).accepted.get(&t.id).copied(),
        taken: taken.names.into_iter().collect(),
        taken_volumes: taken.volumes.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::catalog::find;

    fn ports_of(chosen: &[LaunchPort]) -> Vec<(&str, u16, u16)> {
        chosen.iter().map(|p| (p.id.as_str(), p.host, p.container)).collect()
    }

    #[test]
    fn names_work_as_containers_apps_volumes_and_host_names() {
        for good in ["postgres", "pg-2", "a", "0db"] {
            assert_eq!(name_problem(good), None, "{good}");
        }
        for bad in ["", "Postgres", "pg_2", "-pg", "pg-", "pg 2", "../pg", &"a".repeat(41)] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn suggests_the_next_free_name_and_counts_leftover_volumes() {
        let pg = find("postgres").unwrap();
        let mut taken = Taken::default();
        assert_eq!(taken.suggest(pg), "postgres");
        taken.names.insert("postgres".into());
        assert_eq!(taken.suggest(pg), "postgres-2");
        taken.volumes.insert("postgres-2-data".into());
        assert_eq!(taken.suggest(pg), "postgres-3", "postgres-2's data volume is still here");
        assert!(taken.name_problem(pg, "postgres-2").unwrap().contains("postgres-2-data"));
        let stack = find("postgres-pgadmin").unwrap();
        taken.volumes.insert("postgres-pgadmin_pgadmin".into());
        assert_eq!(taken.suggest(stack), "postgres-pgadmin-2");
    }

    #[test]
    fn picks_the_usual_port_then_the_next_free_one() {
        let pg = find("postgres").unwrap();
        let none = BTreeMap::new();
        let all_free = |_: u16, _: &str| true;
        assert_eq!(ports_of(&pick_ports(pg, &none, &Taken::default(), &all_free).unwrap()), [("postgres", 5432, 5432)]);
        let taken = Taken { ports: BTreeSet::from([5432]), ..Default::default() };
        assert_eq!(ports_of(&pick_ports(pg, &none, &taken, &all_free).unwrap()), [("postgres", 5433, 5432)]);
        let busy_here = |port: u16, _: &str| port != 5432 && port != 5433;
        assert_eq!(ports_of(&pick_ports(pg, &none, &Taken::default(), &busy_here).unwrap()), [("postgres", 5434, 5432)]);
    }

    #[test]
    fn a_second_tracing_backend_skips_the_other_otlp_port() {
        let jaeger = find("jaeger").unwrap();
        let taken = Taken { ports: BTreeSet::from([16686, 4317, 4318]), ..Default::default() };
        let chosen = pick_ports(jaeger, &BTreeMap::new(), &taken, &|_: u16, _: &str| true).unwrap();
        let gr = chosen.iter().find(|p| p.id == "otlp_grpc").unwrap().host;
        let http = chosen.iter().find(|p| p.id == "otlp_http").unwrap().host;
        assert_ne!(gr, 4318, "4318 is OTLP over HTTP's usual port");
        assert_ne!(gr, http);
    }

    #[test]
    fn a_port_asked_for_is_checked_and_kept() {
        let pg = find("postgres").unwrap();
        let free = |port: u16, _: &str| port != 6000;
        let asked = BTreeMap::from([("postgres".to_string(), 15432)]);
        assert_eq!(ports_of(&pick_ports(pg, &asked, &Taken::default(), &free).unwrap()), [("postgres", 15432, 5432)]);
        let asked = BTreeMap::from([("postgres".to_string(), 6000)]);
        assert!(pick_ports(pg, &asked, &Taken::default(), &free).unwrap_err().contains("in use"));
        let asked = BTreeMap::from([("postgres".to_string(), 80)]);
        assert!(pick_ports(pg, &asked, &Taken::default(), &free).unwrap_err().contains("administrator"));
        let asked = BTreeMap::from([("web".to_string(), 8080)]);
        assert!(pick_ports(pg, &asked, &Taken::default(), &free).unwrap_err().contains("no port named"));
    }

    #[test]
    fn cosmos_listens_on_the_port_it_publishes() {
        let cosmos = find("cosmosdb").unwrap();
        let taken = Taken { ports: BTreeSet::from([8081]), ..Default::default() };
        let chosen = pick_ports(cosmos, &BTreeMap::new(), &taken, &|_: u16, _: &str| true).unwrap();
        let gateway = chosen.iter().find(|p| p.id == "gateway").unwrap();
        assert_eq!(gateway.host, gateway.container);
        let spec = run_spec(cosmos, "cosmosdb", "0123456789abcdef", &BTreeMap::new(), &chosen, LOOPBACK, true).unwrap();
        assert!(spec.env.iter().any(|e| e.key == "PORT" && e.value == gateway.host.to_string()));
    }

    #[test]
    fn generated_values_are_fresh_and_meet_their_rules() {
        let a = generate(Generate::Password).unwrap();
        let b = generate(Generate::Password).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 24);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        assert!(a.chars().any(|c| c.is_ascii_uppercase()) && a.chars().any(|c| c.is_ascii_lowercase()) && a.chars().any(|c| c.is_ascii_digit()));
        assert_eq!(generate(Generate::Secret).unwrap().len(), 40);
        let key = generate(Generate::AccessKey).unwrap();
        assert!(key.len() == 20 && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        let id = generate(Generate::ClusterId).unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&id).unwrap().len(), 16);
    }

    #[test]
    fn typed_values_are_required_and_checked() {
        let ls = find("localstack").unwrap();
        assert!(values(ls, &BTreeMap::new()).unwrap_err().to_string().contains("Enter the auth token"));
        let spaced = BTreeMap::from([("token".to_string(), "ls-abc def".to_string())]);
        assert!(values(ls, &spaced).is_err());
        let ok = BTreeMap::from([("token".to_string(), " ls-abc123 ".to_string())]);
        assert_eq!(values(ls, &ok).unwrap().get("token").map(String::as_str), Some("ls-abc123"));
        let pg = find("postgres").unwrap();
        let extra = BTreeMap::from([("password".to_string(), "mine".to_string())]);
        assert!(values(pg, &extra).is_err(), "a generated password isn't typed in");
    }

    #[test]
    fn the_container_publishes_on_loopback_with_its_values_and_labels() {
        let pg = find("postgres").unwrap();
        let mut vals = values(pg, &BTreeMap::new()).unwrap();
        vals.insert("password".into(), "Secret1".into());
        let ports = vec![LaunchPort { id: "postgres".into(), host: 5433, container: 5432, protocol: "tcp".into() }];
        let spec = run_spec(pg, "pg-2", "0123456789abcdef", &vals, &ports, LOOPBACK, true).unwrap();
        assert!(spec.image.contains("@sha256:"));
        assert_eq!(spec.name.as_deref(), Some("pg-2"));
        assert_eq!((spec.ports[0].host_ip.as_deref(), spec.ports[0].host_port, spec.ports[0].container_port), (Some("127.0.0.1"), Some(5433), 5432));
        assert!(spec.env.iter().any(|e| e.key == "POSTGRES_PASSWORD" && e.value == "Secret1"));
        assert_eq!(spec.volumes[0].source, "pg-2-data");
        assert!(spec.labels.iter().any(|l| l.key == LABEL_LAUNCH && l.value == "0123456789abcdef"));
        assert!(spec.health.as_ref().is_some_and(|h| h.command.as_deref().unwrap_or_default().contains("pg_isready")));
        let backend = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        assert!(backend.args_run(&spec).unwrap().contains(&"127.0.0.1:5433:5432/tcp".to_string()));
        let without_data = run_spec(pg, "pg-2", "0123456789abcdef", &vals, &ports, EVERY_INTERFACE, false).unwrap();
        assert!(without_data.volumes.is_empty());
        assert_eq!(without_data.ports[0].host_ip.as_deref(), Some("0.0.0.0"));
    }

    #[test]
    fn a_license_variable_is_set_only_through_the_template() {
        let sql = find("sqlserver").unwrap();
        let mut vals = values(sql, &BTreeMap::new()).unwrap();
        vals.insert("password".into(), "Secret1".into());
        let ports = vec![LaunchPort { id: "sqlserver".into(), host: 1433, container: 1433, protocol: "tcp".into() }];
        let spec = run_spec(sql, "sqlserver", "0123456789abcdef", &vals, &ports, LOOPBACK, true).unwrap();
        assert!(spec.env.iter().any(|e| e.key == "ACCEPT_EULA" && e.value == "Y"));
    }

    #[test]
    fn a_stacks_files_keep_its_secrets_out_of_env() {
        let stack = find("postgres-pgadmin").unwrap();
        let mut vals = values(stack, &BTreeMap::new()).unwrap();
        vals.insert("password".into(), "DbSecret1".into());
        vals.insert("pgadmin_password".into(), "AdminSecret1".into());
        let ports = vec![
            LaunchPort { id: "postgres".into(), host: 5433, container: 5432, protocol: "tcp".into() },
            LaunchPort { id: "pgadmin".into(), host: 5050, container: 80, protocol: "tcp".into() },
        ];
        let files = stack_files(stack, "pg-admin", &vals, &ports, LOOPBACK).unwrap();
        assert!(files.compose.starts_with("name: pg-admin\n"));
        assert!(files.env.contains("QS_POSTGRES_PORT=5433\n") && files.env.contains("QS_BIND=127.0.0.1\n") && files.env.contains("QS_USER=postgres\n"));
        assert!(!files.env.contains("DbSecret1") && !files.env.contains("AdminSecret1"));
        assert_eq!(files.variables.get("QS_PASSWORD").map(String::as_str), Some("DbSecret1"));
        let dir = std::env::temp_dir();
        let project = crate::engine::compose::parse(&files.compose, &dir.join("compose.yaml"), &dir, &files.variables).unwrap();
        assert_eq!(project.name, "pg-admin");
        let db = project.service("postgres").unwrap();
        assert!(db.environment.contains(&("POSTGRES_PASSWORD".to_string(), "DbSecret1".to_string())));
        assert_eq!(db.ports[0].host, Some(5433));
        assert_eq!(db.ports[0].host_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(volume_names(stack, "pg-admin"), ["pg-admin_data", "pg-admin_pgadmin"]);
    }

    #[test]
    fn a_stack_read_without_its_secrets_says_so() {
        let stack = find("postgres-pgadmin").unwrap();
        let vals = values(stack, &BTreeMap::new()).unwrap();
        let ports = vec![
            LaunchPort { id: "postgres".into(), host: 5432, container: 5432, protocol: "tcp".into() },
            LaunchPort { id: "pgadmin".into(), host: 5050, container: 80, protocol: "tcp".into() },
        ];
        let mut files = stack_files(stack, "pg", &vals, &ports, LOOPBACK).unwrap();
        files.variables.remove("QS_PASSWORD");
        let dir = std::env::temp_dir();
        let err = crate::engine::compose::parse(&files.compose, &dir.join("compose.yaml"), &dir, &files.variables).unwrap_err();
        assert!(err.to_string().contains("credential store"), "{err}");
    }
}
