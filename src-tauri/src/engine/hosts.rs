//! `host.docker.internal` and `extra_hosts` on WSL Containers, which resolves neither: Quayside
//! writes them into a container's hosts file inside WSL Containers' VM after each start. The
//! Docker API endpoint and Quayside's own starts both use this.

use std::time::{Duration, Instant};

use super::{Backend, QUERY_TIMEOUT, model::EngineKind, strings};

/// Where `extra_hosts` are kept on the container, so every start can write them again.
pub const LABEL_HOSTS: &str = "dev.quayside.extra-hosts";
pub const HOST_GATEWAY: &str = "host-gateway";

/// Appends each line to the file (`$1`) unless it's already there.
pub const SCRIPT: &str = r#"f=$1; shift; for l in "$@"; do grep -qxF "$l" "$f" || printf '%s\n' "$l" >> "$f"; done"#;
/// Prints the VM's mirrored loopback link and default route, for `host_gateway`.
pub const PROBE: &str = "ip -4 -o addr show dev loopback0 2>/dev/null; ip -4 route show default 2>/dev/null";

/// Mirrored networking gives the VM a `loopback0` link whose last address is this PC (it reaches
/// services bound to 127.0.0.1 too). Without it (NAT), the default gateway is this PC.
pub fn host_gateway(out: &str) -> Option<String> {
    for line in out.lines() {
        if line.contains("loopback0")
            && let Some(brd) = line.split_whitespace().skip_while(|w| *w != "brd").nth(1)
            && let Ok(addr) = brd.parse::<std::net::Ipv4Addr>()
        {
            return Some(std::net::Ipv4Addr::from(u32::from(addr) - 1).to_string());
        }
    }
    out.lines().find_map(|line| line.strip_prefix("default via ").and_then(|rest| rest.split_whitespace().next()).filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()).map(str::to_string))
}

/// The hosts-file lines for a container: `host.docker.internal`, then its `extra_hosts`.
pub fn lines(gateway: Option<&str>, extra: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(gw) = gateway {
        out.push(format!("{gw}\thost.docker.internal"));
    }
    for (name, ip) in extra {
        match (ip.as_str(), gateway) {
            (HOST_GATEWAY, Some(gw)) => out.push(format!("{gw}\t{name}")),
            (HOST_GATEWAY, None) => {}
            _ => out.push(format!("{ip}\t{name}")),
        }
    }
    out
}

/// `extra_hosts` as the label keeps them.
pub fn label_value(extra: &[(String, String)]) -> String {
    serde_json::to_string(extra).unwrap_or_default()
}

pub fn from_label(value: Option<&str>) -> Vec<(String, String)> {
    value.and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default()
}

pub fn session(args: &[&str]) -> Vec<String> {
    let mut all = strings(&["system", "session", "run"]);
    all.extend(args.iter().map(|s| s.to_string()));
    all
}

/// The probed gateway and when. Only an answer is kept, and only briefly: WSL's NAT gateway
/// changes when WSL restarts, and a failed probe shouldn't stick.
static GATEWAY: std::sync::Mutex<Option<(String, Instant)>> = std::sync::Mutex::new(None);
const GATEWAY_TTL: Duration = Duration::from_secs(60);

async fn gateway(backend: &Backend) -> Option<String> {
    let cached = GATEWAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if let Some((gw, _)) = cached.filter(|(_, at)| at.elapsed() < GATEWAY_TTL) {
        return Some(gw);
    }
    let gw = backend.run(session(&["sh", "-c", PROBE]), QUERY_TIMEOUT).await.ok().and_then(|out| host_gateway(&out))?;
    *GATEWAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((gw.clone(), Instant::now()));
    Some(gw)
}

/// Writes a container's hosts lines, for one Quayside started on WSL Containers.
pub async fn write(backend: &Backend, id: &str) {
    if backend.kind != EngineKind::Wslc {
        return;
    }
    let Ok(info) = backend.inspect(super::ObjectType::Container, id).await else { return };
    let Some(full_id) = info.get("Id").and_then(|v| v.as_str()).filter(|i| i.len() == 64 && i.bytes().all(|b| b.is_ascii_hexdigit())) else { return };
    let extra = from_label(info.pointer("/Config/Labels").and_then(|l| l.get(LABEL_HOSTS)).and_then(|v| v.as_str()));
    let gateway = gateway(backend).await;
    let lines = lines(gateway.as_deref(), &extra);
    if lines.is_empty() {
        return;
    }
    let path = format!("/var/lib/docker/containers/{full_id}/hosts");
    let mut args = session(&["sh", "-c", SCRIPT, "sh", &path]);
    args.extend(lines);
    if let Err(e) = backend.run(args, QUERY_TIMEOUT).await {
        crate::telemetry::warn("WSL Containers · hosts", &path, &e.to_string());
    }
}

/// `write`, without holding up the start that called it.
pub fn write_soon(backend: &Backend, id: &str) {
    if backend.kind != EngineKind::Wslc || id.is_empty() {
        return;
    }
    let (backend, id) = (backend.clone(), id.to_string());
    tokio::spawn(crate::telemetry::propagate(async move { write(&backend, &id).await }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gateway_comes_from_mirrored_loopback_or_the_default_route() {
        let mirrored = "3: loopback0    inet 169.254.73.250/28 brd 169.254.73.255 scope global loopback0\\       valid_lft forever\ndefault via 192.168.0.1 dev eth0\n";
        assert_eq!(host_gateway(mirrored).as_deref(), Some("169.254.73.254"));
        assert_eq!(host_gateway("default via 172.22.16.1 dev eth0\n").as_deref(), Some("172.22.16.1"));
        assert_eq!(host_gateway(""), None);
    }

    #[test]
    fn lines_resolve_host_gateway() {
        let extra = vec![("api.local".to_string(), "10.0.0.5".to_string()), ("me".to_string(), HOST_GATEWAY.to_string())];
        assert_eq!(lines(Some("169.254.73.254"), &extra), ["169.254.73.254\thost.docker.internal", "10.0.0.5\tapi.local", "169.254.73.254\tme"]);
        assert_eq!(lines(None, &extra), ["10.0.0.5\tapi.local"]);
        assert_eq!(from_label(Some(&label_value(&extra))), extra);
    }
}
