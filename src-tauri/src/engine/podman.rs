use std::time::Duration;

use serde_json::Value;

use super::{
    Detection, cli, field, field_value, json_records,
    model::*,
    parse::{health_from_status, parse_percent, parse_size, parse_size_pair, parse_time, parse_version, version_at_least},
    strings,
};

pub const MINIMUM_VERSION: &str = "5.0.0";
const INSTALL_URL: &str = if cfg!(windows) {
    "https://podman.io/docs/installation#windows"
} else if cfg!(target_os = "macos") {
    "https://podman.io/docs/installation#macos"
} else {
    "https://podman.io/docs/installation#installing-on-linux"
};
/// On Linux Podman runs containers itself, rootless by default; elsewhere it needs a machine (a VM).
pub const NATIVE: bool = cfg!(target_os = "linux");
const FALLBACKS: &[&str] = if cfg!(windows) {
    &[r"C:\Program Files\RedHat\Podman\podman.exe"]
} else if cfg!(target_os = "macos") {
    // The podman.io installer's location, then Homebrew's on Apple silicon and Intel.
    &["/opt/podman/bin/podman", "/opt/homebrew/bin/podman", "/usr/local/bin/podman"]
} else {
    &[]
};

pub async fn detect() -> Detection {
    let kind = EngineKind::Podman;
    let Some(exe) = cli::find_executable("podman", FALLBACKS) else {
        return Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() };
    };
    let (state, info) = detect_state(&exe).await;
    let notes = info.as_deref().map(notes).unwrap_or_default();
    Detection { kind, exe: Some(exe), prefix: Vec::new(), state, notes }
}

/// The machine's Podman version that added `update --restart`.
pub const UPDATE_RESTART_SINCE: &str = "5.1.0";

pub const ROOTLESS_LIMITS: &str = if NATIVE {
    "Rootless Podman has no memory or CPU cgroup controllers delegated to it here, so containers can't have memory or CPU limits. Delegate them through systemd (see Podman's rootless tutorial), or run Podman as root."
} else if cfg!(windows) {
    "This Podman machine runs rootless, and WSL gives it no cgroup controllers, so containers can't have memory or CPU limits and their memory isn't reported. Turn on Rootful in Settings > Engine to fix it."
} else {
    "This Podman machine runs rootless without memory or CPU cgroup controllers, so containers can't have memory or CPU limits. Turn on Rootful in Settings > Engine to fix it."
};

/// What this machine can't do, read from `podman info --format json`: limits need the memory and
/// cpu cgroup controllers (a rootless WSL machine has none), changing a restart policy in place
/// needs Podman 5.1 on the machine, and on Linux, rootless Podman can't give macvlan and ipvlan
/// networks a host interface.
pub fn notes(info: &str) -> Vec<Capability> {
    let value: Value = serde_json::from_str(info.trim()).unwrap_or_default();
    let mut notes = Vec::new();
    if let Some(controllers) = value.pointer("/host/cgroupControllers").and_then(Value::as_array) {
        let has = |c: &str| controllers.iter().any(|v| v.as_str() == Some(c));
        if !(has("memory") && has("cpu")) {
            notes.push(Capability { feature: "containers.limits", support: Support::Unsupported { reason: ROOTLESS_LIMITS.into() } });
        }
    }
    if let Some(server) = value.pointer("/version/Version").and_then(Value::as_str).and_then(parse_version)
        && !version_at_least(&server, UPDATE_RESTART_SINCE)
    {
        notes.push(Capability {
            feature: "containers.update",
            support: Support::Unsupported { reason: format!("Podman {server} can't change a restart policy in place, so Quayside recreates the container. Podman {UPDATE_RESTART_SINCE} and later can.") },
        });
    }
    if NATIVE && value.pointer("/host/security/rootless").and_then(Value::as_bool) == Some(true) {
        for feature in [super::networks::MACVLAN, super::networks::IPVLAN] {
            notes.push(Capability { feature, support: Support::Unsupported { reason: super::networks::PODMAN_ROOTLESS_LAN.into() } });
        }
    }
    notes.extend(crate::podman::notes(&value));
    notes
}

async fn detect_state(exe: &std::path::Path) -> (EngineState, Option<String>) {
    let version = match cli::run(exe, &strings(&["--version"]), Duration::from_secs(15)).await {
        Ok(out) => parse_version(&out),
        Err(e) => {
            return (EngineState::Unreachable { version: None, reason: e.to_string() }, None);
        }
    };
    let Some(version) = version else {
        return (EngineState::Unreachable { version: None, reason: "Podman didn't report its version.".into() }, None);
    };
    if !version_at_least(&version, MINIMUM_VERSION) {
        return (EngineState::Outdated { version, minimum: MINIMUM_VERSION.into() }, None);
    }
    if NATIVE {
        return match cli::run(exe, &strings(&["info", "--format", "json"]), Duration::from_secs(30)).await {
            Ok(info) => (EngineState::Ready { version }, Some(info)),
            Err(e) => (EngineState::Unreachable { version: Some(version), reason: e.to_string() }, None),
        };
    }
    let machines = match cli::run(exe, &strings(&["machine", "list", "--format", "json"]), Duration::from_secs(30)).await.map(|out| machines(&out)) {
        Ok(Ok(machines)) => machines,
        Ok(Err(reason)) => return (EngineState::Unreachable { version: Some(version), reason }, None),
        Err(e) => {
            return (EngineState::Unreachable { version: Some(version), reason: e.to_string() }, None);
        }
    };
    let Some(machine) = machines.iter().find(|m| m.running).or_else(|| machines.iter().find(|m| m.default)).or(machines.first()) else {
        return (EngineState::SetupRequired { version, reason: "Podman needs a machine to run Linux containers.".into() }, None);
    };
    if !machine.running {
        return (EngineState::Stopped { version, machine: machine.name.clone() }, None);
    }
    match cli::run(exe, &strings(&["info", "--format", "json"]), Duration::from_secs(30)).await {
        Ok(info) => (EngineState::Ready { version }, Some(info)),
        Err(e) => (EngineState::Unreachable { version: Some(version), reason: e.to_string() }, None),
    }
}

#[derive(Debug, PartialEq)]
pub struct Machine {
    pub name: String,
    pub running: bool,
    pub default: bool,
}

/// `podman machine list --format json`. Output it can't read is an error: read as no machines,
/// Quayside would offer to create one when there already is one.
pub fn machines(out: &str) -> Result<Vec<Machine>, String> {
    let out = out.trim();
    if out.is_empty() || out == "[]" {
        return Ok(Vec::new());
    }
    let unreadable = || format!("Podman listed its machines in a form Quayside can't read: {}", out.chars().take(200).collect::<String>());
    let records = json_records(out);
    if records.is_empty() {
        return Err(unreadable());
    }
    let yes = |r: &serde_json::Map<String, Value>, key: &str| field(r, key).map(|v| v.eq_ignore_ascii_case("true"));
    records
        .iter()
        .map(|r| {
            Some(Machine {
                name: field(r, "Name")?.trim_end_matches('*').to_string(),
                running: yes(r, "Running")?,
                default: yes(r, "Default").unwrap_or(false),
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(unreadable)
}

fn strings_of(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn label(r: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    field_value(r, "Labels").and_then(Value::as_object).and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string)
}

fn ports(value: Option<&Value>) -> Vec<PortBinding> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in items.iter().filter_map(Value::as_object) {
        let container_port = field(p, "container_port").and_then(|v| v.parse::<u16>().ok());
        let Some(container_port) = container_port else {
            continue;
        };
        let host_port = field(p, "host_port").and_then(|v| v.parse::<u16>().ok()).filter(|p| *p != 0);
        let range = field(p, "range").and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).clamp(1, 64);
        for offset in 0..range {
            out.push(PortBinding {
                host_ip: field(p, "host_ip"),
                host_port: host_port.map(|h| h.saturating_add(offset)),
                container_port: container_port.saturating_add(offset),
                protocol: field(p, "protocol").unwrap_or_else(|| "tcp".into()),
            });
        }
    }
    out
}

fn unix_or_text_time(r: &serde_json::Map<String, Value>, number_key: &str, text_key: &str) -> Option<i64> {
    match field(r, number_key).and_then(|t| t.parse::<i64>().ok()) {
        Some(t) => Some(t).filter(|t| *t > 0),
        None => field(r, text_key).and_then(|t| parse_time(&t)),
    }
}

/// The pod each container is in, by container ID, from the same `podman ps --pod --format json`
/// the containers come from (its `PodName`, which Podman fills in only with `--pod`, and `IsInfra`
/// for the container that holds a pod's namespaces). Containers outside a pod aren't listed.
pub fn pods_of(out: &str) -> std::collections::HashMap<String, PodOf> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let pod = field(&r, "PodName")?;
            Some((field(&r, "Id")?, PodOf { pod, infra: field(&r, "IsInfra").is_some_and(|v| v.eq_ignore_ascii_case("true")) }))
        })
        .collect()
}

/// Names as Docker shows them: Podman's `docker.io/library/redis` is `redis`, and
/// `docker.io/team/app` is `team/app`. Podman finds local images by those names too.
pub fn short_name(reference: &str) -> String {
    let r = reference.strip_prefix("docker.io/").unwrap_or(reference);
    r.strip_prefix("library/").unwrap_or(r).to_string()
}

pub fn containers(out: &str) -> Vec<Container> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let status = field(&r, "Status").unwrap_or_default();
            let command = strings_of(field_value(&r, "Command"));
            Some(Container {
                id: field(&r, "Id")?,
                name: strings_of(field_value(&r, "Names")).into_iter().next().unwrap_or_default(),
                image: short_name(&field(&r, "Image").unwrap_or_default()),
                command: (!command.is_empty()).then(|| command.join(" ")),
                state: ContainerState::parse(&field(&r, "State").unwrap_or_default()),
                health: health_from_status(&status),
                status,
                created_at: unix_or_text_time(&r, "Created", "CreatedAt"),
                ports: ports(field_value(&r, "Ports")),
                compose_project: label(&r, "com.docker.compose.project"),
                compose_service: label(&r, "com.docker.compose.service"),
                compose_dir: label(&r, "com.docker.compose.project.working_dir"),
                compose_file: label(&r, "com.docker.compose.project.config_files"),
                networks: strings_of(field_value(&r, "Networks")),
                devcontainer: DevLabels::from_labels(label(&r, "devcontainer.local_folder"), label(&r, "devcontainer.config_file")),
            })
        })
        .collect()
}

/// Podman's JSON has a record per tag, each also carrying every name the image has (`Names`), so
/// each image is listed once per name, as Docker lists it: by the record's own `Repository` and
/// `Tag`, or from `Names` where an older Podman doesn't give them.
pub fn images(out: &str) -> Vec<Image> {
    let mut listed = std::collections::HashSet::new();
    let mut list = Vec::new();
    for r in json_records(out) {
        let Some(id) = field(&r, "Id") else { continue };
        let names: Vec<Option<String>> = match field(&r, "Repository") {
            Some(repo) if repo == "<none>" => vec![None],
            Some(repo) => vec![Some(match field(&r, "Tag").filter(|t| t != "<none>") {
                Some(tag) => format!("{repo}:{tag}"),
                None => repo,
            })],
            None => {
                let names = strings_of(field_value(&r, "Names"));
                if names.is_empty() { vec![None] } else { names.into_iter().map(Some).collect() }
            }
        };
        for name in names.into_iter().map(|n| n.map(|n| short_name(&n))) {
            if !listed.insert((id.clone(), name.clone())) {
                continue;
            }
            let (repository, tag) = match name.as_deref().map(split_reference) {
                Some((repo, tag)) => (Some(repo), tag),
                None => (None, None),
            };
            list.push(Image {
                id: id.clone(),
                repository,
                tag,
                size_bytes: field(&r, "Size").and_then(|s| s.parse().ok().or_else(|| parse_size(&s))),
                created_at: unix_or_text_time(&r, "Created", "CreatedAt"),
                containers: field(&r, "Containers").and_then(|c| c.parse().ok()),
                pin: None,
                held: None,
            });
        }
    }
    list
}

/// Splits `registry:5000/ns/app:1.2` into `("registry:5000/ns/app", Some("1.2"))`.
fn split_reference(reference: &str) -> (String, Option<String>) {
    let name_start = reference.rfind('/').map_or(0, |i| i + 1);
    match reference[name_start..].rfind(':') {
        Some(colon) => {
            let at = name_start + colon;
            (reference[..at].to_string(), Some(reference[at + 1..].to_string()))
        }
        None => (reference.to_string(), None),
    }
}

pub fn volumes(out: &str) -> Vec<Volume> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let name = field(&r, "Name")?;
            Some(Volume {
                origin: super::origin::from_labels(&name, |key| label(&r, key)),
                name,
                driver: field(&r, "Driver").unwrap_or_else(|| "local".into()),
                mountpoint: field(&r, "Mountpoint"),
                created_at: field(&r, "CreatedAt").and_then(|t| parse_time(&t)),
            })
        })
        .collect()
}

pub fn networks(out: &str) -> Vec<Network> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let name = field(&r, "name")?;
            Some(Network {
                id: field(&r, "id").unwrap_or_default(),
                builtin: name == "podman",
                origin: super::origin::from_labels(&name, |key| label(&r, key)),
                name,
                driver: field(&r, "driver").unwrap_or_default(),
                internal: field(&r, "internal").as_deref() == Some("true"),
                ipv6: field(&r, "ipv6_enabled").as_deref() == Some("true"),
                created_at: field(&r, "created").and_then(|t| parse_time(&t)),
            })
        })
        .collect()
}

pub fn stats(out: &str) -> Vec<ContainerStats> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let (memory_used_bytes, memory_limit_bytes) = parse_size_pair(&field(&r, "mem_usage").unwrap_or_default());
            let (net_rx_bytes, net_tx_bytes) = parse_size_pair(&field(&r, "net_io").unwrap_or_default());
            let (block_read_bytes, block_write_bytes) = parse_size_pair(&field(&r, "block_io").unwrap_or_default());
            Some(ContainerStats {
                id: field(&r, "id")?,
                name: field(&r, "name").unwrap_or_default(),
                cpu_percent: parse_percent(&field(&r, "cpu_percent").unwrap_or_default()),
                memory_used_bytes,
                memory_limit_bytes,
                net_rx_bytes,
                net_tx_bytes,
                block_read_bytes,
                block_write_bytes,
                pids: field(&r, "pids").and_then(|p| p.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

pub fn event(line: &str, generation: u64) -> Option<EngineEvent> {
    let r = json_records(line).into_iter().next()?;
    let attributes = r.get("Attributes").and_then(|a| a.as_object());
    let attr = |key: &str| attributes.and_then(|a| field(a, key));
    let details = EventDetails {
        project: attr("com.docker.compose.project").or_else(|| attr("io.podman.compose.project")),
        service: attr("com.docker.compose.service").or_else(|| attr("io.podman.compose.service")),
        image: field(&r, "Image").or_else(|| attr("image")),
        exit_code: field(&r, "ContainerExitCode").and_then(|c| c.trim().parse().ok()),
        health: field(&r, "HealthStatus"),
        old_name: None,
        time_ms: field(&r, "timeNano")
            .and_then(|t| t.parse::<i128>().ok())
            .and_then(|nanos| i64::try_from(nanos / 1_000_000).ok())
            .or_else(|| field(&r, "Time").and_then(|t| super::parse::parse_rfc3339(&t)).and_then(|t| i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok())),
        devcontainer: attr("devcontainer.local_folder").map(|folder| crate::devcontainers::timeline_app(&folder, attr("devcontainer.config_file").as_deref())),
    };
    Some(EngineEvent {
        engine: EngineKind::Podman,
        generation,
        object_type: field(&r, "Type").unwrap_or_default(),
        action: field(&r, "Status").unwrap_or_default(),
        id: field(&r, "ID").or_else(|| field(&r, "Name"))?,
        name: field(&r, "Name"),
        time: field(&r, "Time").and_then(|t| t.parse::<i64>().ok().or_else(|| parse_time(&t))),
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_notes_come_from_podman_info() {
        // Checkpoint's notes depend on whether CRIU is installed here; `podman::tests` checks them.
        let notes = |info: &str| notes(info).into_iter().filter(|n| n.feature != crate::podman::CHECKPOINT).collect::<Vec<_>>();
        let rootless = notes(r#"{"host":{"cgroupControllers":[],"security":{"rootless":true}},"version":{"Version":"5.8.11"}}"#);
        // On Linux, rootless Podman can't put containers on the LAN either; elsewhere no engine in a
        // VM can, so there's nothing more to note.
        let lan: &[&str] = if NATIVE { &["networks.create.macvlan", "networks.create.ipvlan"] } else { &[] };
        assert_eq!(rootless.iter().map(|n| n.feature).collect::<Vec<_>>(), [&["containers.limits"][..], lan].concat());
        assert!(notes(r#"{"host":{"cgroupControllers":["cpuset","cpu","io","memory","pids"]},"version":{"Version":"5.1.0"}}"#).is_empty());
        let rootful = notes(r#"{"host":{"cgroupControllers":["cpu","memory"],"security":{"rootless":false}},"version":{"Version":"5.6.2"}}"#);
        assert!(rootful.is_empty(), "{rootful:?}");
        let old = notes(r#"{"host":{"cgroupControllers":["cpu","memory"]},"version":{"Version":"5.0.3"}}"#);
        assert_eq!(old.iter().map(|n| n.feature).collect::<Vec<_>>(), ["containers.update"]);
        assert!(notes("not json").is_empty(), "unknown means no claim");
    }

    #[test]
    fn parses_documented_container_shape() {
        let c = containers(
            r#"[{"Command":["sh","-c","sleep 1"],"Created":1797450804,"Id":"abc123","Image":"docker.io/library/alpine:3.21","Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"db"},"Names":["shop-db-1"],"Ports":[{"host_ip":"","container_port":5432,"host_port":15432,"range":1,"protocol":"tcp"}],"State":"running","Status":"Up 2 minutes (healthy)"},{"Command":null,"Id":"def456","Image":"redis","Labels":null,"Names":["cache"],"Ports":null,"State":"exited","Status":"Exited (0) 1 minute ago"}]"#,
        );
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].name.as_str(), c[0].health, c[0].created_at), ("shop-db-1", Some(Health::Healthy), Some(1797450804)));
        assert_eq!((c[0].ports[0].host_port, c[0].ports[0].host_ip.clone()), (Some(15432), None));
        assert_eq!(c[0].compose_service.as_deref(), Some("db"));
        assert_eq!(c[0].command.as_deref(), Some("sh -c sleep 1"));
        assert_eq!(c[0].image, "alpine:3.21");
        assert!(c[1].ports.is_empty() && c[1].compose_project.is_none() && c[1].command.is_none());
    }

    #[test]
    fn splits_references_with_registry_ports() {
        assert_eq!(split_reference("localhost:5000/team/app:1.2"), ("localhost:5000/team/app".into(), Some("1.2".into())));
        assert_eq!(split_reference("localhost:5000/team/app"), ("localhost:5000/team/app".into(), None));
        let i = images(r#"[{"Id":"sha256:1","Names":["docker.io/library/alpine:3.21"],"Size":7800000,"Created":1797450804,"Containers":0}]"#);
        assert_eq!((i[0].repository.as_deref(), i[0].tag.as_deref(), i[0].size_bytes), (Some("alpine"), Some("3.21"), Some(7_800_000)), "named as Docker shows it");
        let short: Vec<String> = ["docker.io/library/alpine:3.21", "docker.io/team/app:1", "quay.io/org/app:2", "localhost:5000/app"].iter().map(|r| short_name(r)).collect();
        assert_eq!(short, ["alpine:3.21", "team/app:1", "quay.io/org/app:2", "localhost:5000/app"]);
    }

    #[test]
    fn lists_an_image_once_per_tag_as_docker_does() {
        let names = r#""Names":["docker.io/library/alpine:3.17.3","docker.io/library/alpine:3.17.2"]"#;
        let listed = |out: &str| images(out).into_iter().map(|i| (i.id, i.repository, i.tag)).collect::<Vec<_>>();
        let both = vec![
            ("sha256:1".to_string(), Some("alpine".to_string()), Some("3.17.3".to_string())),
            ("sha256:1".into(), Some("alpine".into()), Some("3.17.2".into())),
        ];
        let per_tag = format!(
            r#"[{{"Id":"sha256:1",{names},"Repository":"docker.io/library/alpine","Tag":"3.17.3"}},{{"Id":"sha256:1",{names},"Repository":"docker.io/library/alpine","Tag":"3.17.2"}},{{"Id":"sha256:2","Repository":"<none>","Tag":"<none>"}}]"#
        );
        let mut expected = both.clone();
        expected.push(("sha256:2".into(), None, None));
        assert_eq!(listed(&per_tag), expected, "a record per tag, each with every name");
        let older = format!(r#"[{{"Id":"sha256:1",{names}}},{{"Id":"sha256:1",{names}}}]"#);
        assert_eq!(listed(&older), both, "without Repository and Tag, the names are the tags");
    }

    #[test]
    fn parses_machines_networks_stats_and_events() {
        let m = machines(r#"[{"Name":"podman-machine-default*","Default":true,"Running":false}]"#).unwrap();
        assert_eq!(m, vec![Machine { name: "podman-machine-default".into(), running: false, default: true }]);

        let n = networks(r#"[{"name":"podman","id":"2f25","driver":"bridge","created":"2026-12-16T19:52:05Z","ipv6_enabled":false,"internal":false}]"#);
        assert!(n[0].builtin);

        let s = stats(r#"[{"id":"abc","name":"web","cpu_percent":"1.50%","mem_usage":"1.2MB / 2.06GB","net_io":"1kB / 2kB","block_io":"0B / 0B","pids":"3"}]"#);
        assert_eq!((s[0].cpu_percent, s[0].memory_used_bytes, s[0].pids), (Some(1.5), 1_200_000, 3));

        let e = event(r#"{"ID":"abc","Image":"alpine","Name":"web","Status":"start","Time":"2026-12-17T04:09:20Z","Type":"container"}"#, 2).unwrap();
        assert_eq!((e.action.as_str(), e.time), ("start", Some(1797480560)));
    }

    #[test]
    fn machines_quayside_cant_read_are_not_taken_as_none() {
        assert_eq!(machines("").unwrap(), vec![]);
        assert_eq!(machines("[]\n").unwrap(), vec![], "no machines is a real answer");
        let capital = machines(r#"[{"name":"dev","running":"True"}]"#).unwrap();
        assert_eq!(capital, vec![Machine { name: "dev".into(), running: true, default: false }]);
        // Each of these would otherwise offer `machine init` beside a machine that exists.
        assert!(machines("NAME  VM TYPE  LAST UP\npodman-machine-default  wsl  Currently running").is_err(), "a table");
        assert!(machines(r#"[{"Name":"dev","State":"running"}]"#).is_err(), "no Running field");
        assert!(machines(r#"[{"Running":true}]"#).is_err(), "no name");
    }
}
