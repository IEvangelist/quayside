use std::time::Duration;

use super::{
    Detection, cli, field, json_records,
    model::*,
    parse::{health_from_status, label_value, parse_percent, parse_ports, parse_size, parse_size_pair, parse_time, parse_version, version_at_least},
    strings,
};

pub const MINIMUM_VERSION: &str = "2.9.3";
const INSTALL_URL: &str = "https://learn.microsoft.com/windows/wsl/wsl-container";

/// The version `detect` last found, for options that depend on it.
static VERSION: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// What WSL Containers `version` applies instead of restart `policy` when it can't apply it:
/// the policy to use (`None` leaves `--restart` off) and a note saying so. `--restart` arrived in
/// 3.0.5 with only `no` and `always`; 3.1 added `on-failure` and `unless-stopped`.
pub fn restart_fallback(policy: &str, version: Option<&str>) -> Option<(Option<&'static str>, String)> {
    let v = version?;
    match policy.split(':').next().unwrap_or_default() {
        "" | "no" => None,
        _ if !version_at_least(v, "3.0.5") => {
            Some((None, format!("WSL Containers {v} can't restart containers, so restart: {policy} was left off. WSL 3.1 or later supports it.")))
        }
        "always" => None,
        _ if !version_at_least(v, "3.1") => Some((
            Some("always"),
            format!("WSL Containers {v} only supports restart: always, so restart: {policy} became always. WSL 3.1 or later supports {policy}."),
        )),
        _ => None,
    }
}

/// [`restart_fallback`] for the WSL Containers found on this PC.
pub fn restart_fallback_here(policy: &str) -> Option<(Option<&'static str>, String)> {
    restart_fallback(policy, VERSION.read().unwrap_or_else(|e| e.into_inner()).as_deref())
}

pub async fn detect() -> Detection {
    let kind = EngineKind::Wslc;
    // WSL Containers is part of WSL, so it only ever exists on Windows.
    let found = if cfg!(windows) { cli::find_executable("wslc", &[r"C:\Program Files\WSL\wslc.exe"]) } else { None };
    let Some(exe) = found else {
        return Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() };
    };
    let version = cli::run(&exe, &strings(&["version"]), Duration::from_secs(15)).await.ok().and_then(|out| parse_version(&out));
    if version.is_some() {
        *VERSION.write().unwrap_or_else(|e| e.into_inner()) = version.clone();
    }
    let state = match &version {
        Some(v) if !version_at_least(v, MINIMUM_VERSION) => EngineState::Outdated { version: v.clone(), minimum: MINIMUM_VERSION.into() },
        _ => match cli::run(&exe, &strings(&["info", "--format", "json"]), Duration::from_secs(30)).await {
            Ok(_) => EngineState::Ready { version: version.clone().unwrap_or_else(|| "unknown".into()) },
            Err(e) => EngineState::Unreachable { version: version.clone(), reason: e.to_string() },
        },
    };
    Detection { kind, exe: Some(exe), prefix: Vec::new(), state, notes: Vec::new() }
}

fn optional(value: Option<String>) -> Option<String> {
    value.filter(|v| v != "<none>" && v != "N/A")
}

pub fn containers(out: &str) -> Vec<Container> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let labels = field(&r, "Labels").unwrap_or_default();
            Some(Container {
                id: field(&r, "ID")?,
                name: field(&r, "Names").map(|n| n.split(',').next().unwrap_or_default().trim_start_matches('/').to_string()).unwrap_or_default(),
                image: field(&r, "Image").unwrap_or_default(),
                command: field(&r, "Command").map(|c| c.trim_matches('"').to_string()),
                state: ContainerState::parse(&field(&r, "State").unwrap_or_default()),
                health: field(&r, "HealthStatus").and_then(|h| Health::parse(&h)).or_else(|| health_from_status(&field(&r, "Status").unwrap_or_default())),
                status: field(&r, "Status").unwrap_or_default(),
                created_at: field(&r, "CreatedAt").and_then(|t| parse_time(&t)),
                ports: parse_ports(&field(&r, "Ports").unwrap_or_default()),
                compose_project: label_value(&labels, "com.docker.compose.project"),
                compose_service: label_value(&labels, "com.docker.compose.service"),
                compose_dir: label_value(&labels, "com.docker.compose.project.working_dir"),
                compose_file: label_value(&labels, "com.docker.compose.project.config_files"),
                networks: field(&r, "Networks").map(|n| n.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
                devcontainer: DevLabels::from_labels(label_value(&labels, "devcontainer.local_folder"), label_value(&labels, "devcontainer.config_file")),
            })
        })
        .collect()
}

pub fn images(out: &str) -> Vec<Image> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            Some(Image {
                id: field(&r, "ID")?,
                repository: optional(field(&r, "Repository")),
                tag: optional(field(&r, "Tag")),
                size_bytes: field(&r, "Size").and_then(|s| parse_size(&s)),
                created_at: field(&r, "CreatedAt").and_then(|t| parse_time(&t)),
                containers: field(&r, "Containers").and_then(|c| c.parse().ok()),
                pin: None,
                held: None,
            })
        })
        .collect()
}

pub fn volumes(out: &str) -> Vec<Volume> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let name = field(&r, "Name")?;
            let labels = field(&r, "Labels").unwrap_or_default();
            Some(Volume {
                origin: super::origin::from_labels(&name, |key| label_value(&labels, key)),
                name,
                driver: field(&r, "Driver").unwrap_or_else(|| "local".into()),
                mountpoint: optional(field(&r, "Mountpoint")),
                created_at: field(&r, "CreatedAt").and_then(|t| parse_time(&t)),
            })
        })
        .collect()
}

pub fn networks(out: &str) -> Vec<Network> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let name = field(&r, "Name")?;
            let labels = field(&r, "Labels").unwrap_or_default();
            Some(Network {
                id: field(&r, "ID").unwrap_or_default(),
                builtin: matches!(name.as_str(), "bridge" | "host" | "none"),
                origin: super::origin::from_labels(&name, |key| label_value(&labels, key)),
                name,
                driver: field(&r, "Driver").unwrap_or_default(),
                internal: field(&r, "Internal").as_deref() == Some("true"),
                ipv6: field(&r, "IPv6").as_deref() == Some("true"),
                created_at: field(&r, "CreatedAt").and_then(|t| parse_time(&t)),
            })
        })
        .collect()
}

pub fn stats(out: &str) -> Vec<ContainerStats> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let (memory_used_bytes, memory_limit_bytes) = parse_size_pair(&field(&r, "MemUsage").unwrap_or_default());
            let (net_rx_bytes, net_tx_bytes) = parse_size_pair(&field(&r, "NetIO").unwrap_or_default());
            let (block_read_bytes, block_write_bytes) = parse_size_pair(&field(&r, "BlockIO").unwrap_or_default());
            Some(ContainerStats {
                id: field(&r, "ID")?,
                name: field(&r, "Name").unwrap_or_default(),
                cpu_percent: parse_percent(&field(&r, "CPUPerc").unwrap_or_default()),
                memory_used_bytes,
                memory_limit_bytes,
                net_rx_bytes,
                net_tx_bytes,
                block_read_bytes,
                block_write_bytes,
                pids: field(&r, "PIDs").and_then(|p| p.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

/// Containers renamed through Quayside or its Docker API, by the name or ID the rename used. `wslc
/// list` keeps showing a container's first name after a rename on the daemon, so these are kept in
/// `RENAMED_FILE` in Quayside's data folder until the container is gone.
static RENAMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static RENAMED_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
pub const RENAMED_FILE: &str = "wslc-renamed.json";

/// What `RENAMED_FILE` holds.
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Renamed {
    #[serde(default)]
    pub renamed: Vec<String>,
}

fn renamed() -> std::sync::MutexGuard<'static, Vec<String>> {
    RENAMED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Loads the renames remembered in Quayside's data folder, at startup.
pub fn remember_renames(data_dir: &std::path::Path) {
    let path = data_dir.join(RENAMED_FILE);
    let saved = crate::persist::load_json::<Renamed>(&path).unwrap_or_default();
    let mut list = renamed();
    for reference in saved.renamed {
        if !list.contains(&reference) {
            list.push(reference);
        }
    }
    let _ = RENAMED_PATH.set(path);
}

fn save(list: &[String]) {
    if let Some(path) = RENAMED_PATH.get()
        && let Err(e) = crate::persist::write_json(path, &Renamed { renamed: list.to_vec() })
    {
        crate::telemetry::warn("WSL Containers · renames", path.display(), &e.to_string());
    }
}

pub fn note_renamed(reference: &str) {
    let mut list = renamed();
    if !list.iter().any(|r| r == reference) {
        list.push(reference.to_string());
        save(&list);
    }
}

/// Whether a rename's reference names `c`: its listed (first) name, or its ID.
fn names(reference: &str, c: &Container) -> bool {
    reference == c.name || (reference.len() >= 12 && c.id.starts_with(reference))
}

/// Drops the renames that no longer name a container in `list`, and says whether any went.
fn keep_present(renames: &mut Vec<String>, list: &[Container]) -> bool {
    let before = renames.len();
    renames.retain(|r| list.iter().any(|c| names(r, c)));
    renames.len() != before
}

/// Forgets renames whose container no longer exists, given every container `wslc list` shows.
pub fn forget_gone(list: &[Container]) {
    let mut kept = renamed();
    if keep_present(&mut kept, list) {
        save(&kept);
    }
}

/// IDs whose listed name may be out of date: renamed through the API, or still carrying the
/// temporary name Compose creates a replacement under (`<12 hex digits>_<name>`) before renaming it.
pub fn stale_names(list: &[Container]) -> Vec<String> {
    let renamed = renamed().clone();
    let compose_temp = |name: &str| name.split_once('_').is_some_and(|(prefix, rest)| prefix.len() == 12 && prefix.bytes().all(|b| b.is_ascii_hexdigit()) && !rest.is_empty());
    list.iter().filter(|c| compose_temp(&c.name) || renamed.iter().any(|r| names(r, c))).map(|c| c.id.clone()).collect()
}

/// `(ID, name)` from `wslc inspect --type container`, which reads the daemon's current name.
pub fn inspected_names(out: &str) -> Vec<(String, String)> {
    json_records(out).into_iter().filter_map(|r| Some((field(&r, "Id")?, field(&r, "Name")?.trim_start_matches('/').to_string()))).collect()
}

/// Parses a Docker-format event line; shared by WSL Containers and Docker Engine.
pub fn event(engine: EngineKind, line: &str, generation: u64) -> Option<EngineEvent> {
    let r = json_records(line).into_iter().next()?;
    let actor = r.get("Actor").and_then(|a| a.as_object());
    let id = actor.and_then(|a| field(a, "ID")).or_else(|| field(&r, "id"))?;
    let attributes = actor.and_then(|a| a.get("Attributes")).and_then(|a| a.as_object());
    let attr = |key: &str| attributes.and_then(|a| field(a, key));
    let action = field(&r, "Action").or_else(|| field(&r, "status")).unwrap_or_default();
    let details = EventDetails {
        project: attr("com.docker.compose.project").or_else(|| attr("io.podman.compose.project")),
        service: attr("com.docker.compose.service").or_else(|| attr("io.podman.compose.service")),
        image: attr("image").or_else(|| field(&r, "from")),
        exit_code: attr("exitCode").and_then(|c| c.trim().parse().ok()),
        health: action.strip_prefix("health_status:").map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).or_else(|| attr("healthStatus")),
        old_name: attr("oldName").map(|n| n.trim_start_matches('/').to_string()),
        time_ms: field(&r, "timeNano").and_then(|t| t.parse::<i128>().ok()).and_then(|nanos| i64::try_from(nanos / 1_000_000).ok()),
        devcontainer: attr("devcontainer.local_folder").map(|folder| crate::devcontainers::timeline_app(&folder, attr("devcontainer.config_file").as_deref())),
    };
    Some(EngineEvent {
        engine,
        generation,
        object_type: field(&r, "Type").unwrap_or_default(),
        action,
        id,
        name: attr("name"),
        time: field(&r, "time").and_then(|t| t.parse().ok()),
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTAINERS: &str = r#"{"Command":"\"sh -c 'echo hi'\"","CreatedAt":"2026-12-16 13:53:24 -0600 CST","HealthStatus":"healthy","ID":"5fff471dbb7e","Image":"alpine:3.21","Labels":"com.microsoft.wsl.container.metadata={\"V1\":{\"Flags\":0}},com.docker.compose.project=shop,com.docker.compose.service=web","LocalVolumes":"0","Mounts":"","Names":"quayside-spike-1","Networks":"bridge","Platform":{"architecture":"amd64","os":"linux"},"Ports":"127.0.0.1:18080->80/tcp","RunningFor":"8 hours ago","Size":"0B","State":"running","Status":"Up 8 hours"}
{"Command":"\"dotnet app.dll\"","CreatedAt":"2026-12-16 13:53:24 -0600 CST","HealthStatus":"","ID":"9a0b537bbd25","Image":"redis","Labels":"","Names":"cache","Ports":"","State":"exited","Status":"Exited (0) 2 minutes ago"}"#;

    #[test]
    fn restart_policies_fall_back_on_older_wsl() {
        let to = |policy: &str, v: &str| restart_fallback(policy, Some(v)).map(|(p, _)| p);
        assert_eq!(to("unless-stopped", "3.0.5.0"), Some(Some("always")));
        assert_eq!(to("on-failure:3", "3.0.5.0"), Some(Some("always")));
        assert_eq!(to("always", "3.0.5.0"), None);
        assert_eq!(to("always", "3.0.4.0"), Some(None), "no --restart before 3.0.5");
        assert_eq!(to("no", "2.9.3"), None);
        assert_eq!(to("unless-stopped", "3.1.0.0"), None);
        assert_eq!(restart_fallback("unless-stopped", None), None, "unknown version: pass it through");
    }

    #[test]
    fn renamed_containers_get_their_current_names() {
        let list = containers(
            r#"{"ID":"fa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8","Names":"6e47575e70a9_shop-web-1","State":"created","Labels":""}
{"ID":"aa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8","Names":"shop_db","State":"running","Labels":""}
{"ID":"bb07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8","Names":"old-name","State":"running","Labels":""}"#,
        );
        assert_eq!(stale_names(&list), ["fa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8"], "Compose's temporary name, not an ordinary underscore");
        note_renamed("old-name");
        assert_eq!(stale_names(&list).len(), 2);
        let out = r#"[{"Id": "fa07580d0ad4", "Name": "/shop-web-1"}, {"Id": "bb07580d0ad4", "Name": "/new-name"}]"#;
        assert_eq!(inspected_names(out), [("fa07580d0ad4".to_string(), "shop-web-1".to_string()), ("bb07580d0ad4".to_string(), "new-name".to_string())]);
    }

    #[test]
    fn renames_are_remembered_until_their_container_is_gone() {
        // As 0.12.0 writes it, so a rename still shows after Quayside restarts.
        let saved: Renamed = crate::persist::load_json(&crate::live::fixture("v0.12.0/wslc-renamed.json")).unwrap();
        assert_eq!(saved.renamed, ["fa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8", "old-name"]);
        let list =
            containers(r#"{"ID":"fa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8","Names":"first-name","State":"running","Labels":""}"#);
        let mut renames = saved.renamed;
        assert!(keep_present(&mut renames, &list), "old-name's container is gone");
        assert_eq!(renames, ["fa07580d0ad4595a86e8e7f92f3819292c5d10626ed6c84b286f34c05448d3c8"]);
        assert!(!keep_present(&mut renames, &list), "nothing else to forget, so nothing is written");
        assert!(keep_present(&mut renames, &[]));
        assert!(renames.is_empty());
    }

    #[test]
    fn parses_real_container_rows() {
        let c = containers(CONTAINERS);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "quayside-spike-1");
        assert_eq!(c[0].state, ContainerState::Running);
        assert_eq!(c[0].health, Some(Health::Healthy));
        assert_eq!(c[0].ports[0].host_port, Some(18080));
        assert_eq!(c[0].compose_project.as_deref(), Some("shop"));
        assert_eq!(c[0].compose_service.as_deref(), Some("web"));
        assert_eq!(c[0].networks, ["bridge"]);
        assert_eq!(c[0].command.as_deref(), Some("sh -c 'echo hi'"));
        assert_eq!(c[1].state, ContainerState::Exited);
        assert_eq!(c[1].health, None);
        assert!(c[1].compose_project.is_none());
    }

    #[test]
    fn parses_real_image_volume_network_and_stats_rows() {
        let i = images(
            r#"{"Containers":"1","CreatedAt":"2026-12-09 13:51:58 -0600 CST","CreatedSince":"7 days ago","Digest":"<none>","ID":"7d05ab3d2b0f","Repository":"redis","SharedSize":"N/A","Size":"276MB","Tag":"<none>","UniqueSize":"N/A"}"#,
        );
        assert_eq!((i[0].size_bytes, i[0].tag.clone(), i[0].containers), (Some(276_000_000), None, Some(1)));

        let v = volumes(
            r#"{"Availability":"N/A","Driver":"guest","Group":"N/A","Labels":"","Links":"N/A","Mountpoint":"/var/lib/docker/volumes/data/_data","Name":"data","Scope":"local","Size":"N/A","Status":"N/A"}"#,
        );
        assert_eq!((v[0].name.as_str(), v[0].driver.as_str()), ("data", "guest"));

        let n = networks(
            r#"{"CreatedAt":"2026-12-16 19:52:05.267017214 +0000 UTC","Driver":"bridge","ID":"e662746c798c","IPv4":"true","IPv6":"false","Internal":"false","Labels":"","Name":"bridge","Scope":"local"}"#,
        );
        assert!(n[0].builtin && !n[0].internal && !n[0].ipv6);

        let s = stats(
            r#"{"BlockIO":"0B / 0B","CPUPerc":"0.06%","ID":"5fff","MemPerc":"0.01%","MemUsage":"2MiB / 1GiB","Name":"web","NetIO":"516B / 0B","PIDs":2}"#,
        );
        assert_eq!((s[0].cpu_percent, s[0].memory_used_bytes, s[0].pids, s[0].net_rx_bytes), (Some(0.06), 2 * 1024 * 1024, 2, 516));
    }

    #[test]
    fn parses_docker_engine_rows_with_health_in_status() {
        // `docker ps --all --no-trunc --format '{{json .}}'` has no HealthStatus field.
        let c = containers(
            r#"{"Command":"\"docker-entrypoint.sh redis-server\"","CreatedAt":"2026-12-16 13:53:24 -0600 CST","ID":"4f2c9d1e8a7b","Image":"redis:8","Labels":"com.docker.compose.project=shop,com.docker.compose.service=cache","LocalVolumes":"1","Mounts":"data","Names":"shop-cache-1","Networks":"shop_default","Ports":"0.0.0.0:6379->6379/tcp, [::]:6379->6379/tcp","RunningFor":"3 minutes ago","Size":"0B","State":"running","Status":"Up 3 minutes (healthy)"}"#,
        );
        assert_eq!(c[0].health, Some(Health::Healthy));
        assert_eq!(c[0].ports.len(), 1);
        let e = event(EngineKind::Docker, r#"{"status":"start","id":"4f2c","from":"redis:8","Type":"container","Action":"start","Actor":{"ID":"4f2c","Attributes":{"name":"shop-cache-1"}},"scope":"local","time":1797480585,"timeNano":1797480585816243463}"#, 3).unwrap();
        assert_eq!((e.engine, e.action.as_str()), (EngineKind::Docker, "start"));
    }

    #[test]
    fn parses_real_events() {
        let e = event(EngineKind::Wslc, r#"{"Action":"die","Actor":{"Attributes":{"exitCode":"137","image":"alpine:3.21","name":"quayside-spike-1"},"ID":"5fff471dbb7e"},"Type":"container","from":"alpine:3.21","id":"5fff471dbb7e","scope":"local","status":"die","time":1797480585,"timeNano":1797480585816243463}"#, 7).unwrap();
        assert_eq!(
            (e.object_type.as_str(), e.action.as_str(), e.name.as_deref(), e.generation, e.time),
            ("container", "die", Some("quayside-spike-1"), 7, Some(1797480585))
        );
        assert!(event(EngineKind::Wslc, "not json", 1).is_none());
    }
}
