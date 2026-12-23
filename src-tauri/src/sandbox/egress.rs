//! A sandbox's network policy. Off means no network at all. An allowlist puts the sandbox on an
//! internal network with one other member, an egress gateway (Squid) that Quayside configures to
//! reach only the listed hosts, on ports 80 and 443. The gateway runs outside the sandbox's kernel,
//! and the internal network has no route out, so a program in the sandbox can't skip it.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::engine::error::{EngineError, EngineResult};

/// Canonical's Squid image, pinned by digest so the gateway is the image that was reviewed.
pub const GATEWAY_IMAGE: &str = "docker.io/ubuntu/squid:7.2-26.04_stable@sha256:ce85cbfd7261f87b3679b2972e65e275cbf32676219b3bd01ba4039f1fb6fd44";
/// The name the sandbox reaches the gateway by. It's in the sandbox's hosts file, because gVisor's
/// network stack can't use the engine's built-in DNS.
pub const GATEWAY_HOST: &str = "quayside-egress";
pub const GATEWAY_PORT: u16 = 3128;
pub const MAX_HOSTS: usize = 64;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Network {
    #[default]
    Off,
    /// Only these hosts: `example.com`, `*.example.com` (it and every subdomain), an address or a CIDR range.
    Allow { hosts: Vec<String> },
}

/// One allowed destination, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    Domain(String),
    /// A domain and every name under it.
    Wildcard(String),
    /// An address or range, as `a.b.c.d/n`.
    Range(String),
}

fn domain_ok(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= 253
        && labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && labels.last().is_some_and(|tld| tld.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Reads one entry the user typed.
pub fn parse_host(entry: &str) -> EngineResult<Host> {
    let entry = entry.trim().trim_end_matches('.').to_ascii_lowercase();
    let bad = || EngineError::InvalidInput(format!("“{entry}” isn't a host name, *.domain, address or address range."));
    if let Some(rest) = entry.strip_prefix("*.") {
        return if domain_ok(rest) { Ok(Host::Wildcard(rest.to_string())) } else { Err(bad()) };
    }
    if let Some((addr, prefix)) = entry.split_once('/') {
        let ip: IpAddr = addr.parse().map_err(|_| bad())?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        let bits: u8 = prefix.parse().map_err(|_| bad())?;
        if bits > max || (bits == 0) {
            return Err(EngineError::InvalidInput(format!("“{entry}” would allow every address. List the hosts the sandbox needs.")));
        }
        return Ok(Host::Range(format!("{ip}/{bits}")));
    }
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Ok(Host::Range(format!("{ip}/{}", if ip.is_ipv4() { 32 } else { 128 })));
    }
    if domain_ok(&entry) { Ok(Host::Domain(entry)) } else { Err(bad()) }
}

/// The checked policy as it's saved: entries trimmed, lowercased, in order, without repeats.
pub fn normalize(network: &Network) -> EngineResult<Network> {
    let Network::Allow { hosts } = network else { return Ok(Network::Off) };
    let hosts: Vec<&str> = hosts.iter().map(|h| h.trim()).filter(|h| !h.is_empty()).collect();
    if hosts.is_empty() {
        return Err(EngineError::InvalidInput("List at least one host the sandbox may reach, or turn its network off.".into()));
    }
    if hosts.len() > MAX_HOSTS {
        return Err(EngineError::InvalidInput(format!("A sandbox can list at most {MAX_HOSTS} hosts.")));
    }
    let mut out: Vec<String> = Vec::new();
    for entry in hosts {
        let shown = match parse_host(entry)? {
            Host::Domain(d) => d,
            Host::Wildcard(d) => format!("*.{d}"),
            Host::Range(r) => r,
        };
        if !out.contains(&shown) {
            out.push(shown);
        }
    }
    Ok(Network::Allow { hosts: out })
}

fn covered(domain: &str, by: &str) -> bool {
    domain == by || domain.ends_with(&format!(".{by}"))
}

/// The gateway's Squid configuration, one directive per line: listed hosts only, ports 80 and 443
/// only (and only 443 for tunnels), nothing cached, and no headers that name the sandbox.
pub fn squid_config(hosts: &[String]) -> EngineResult<Vec<String>> {
    let parsed: Vec<Host> = hosts.iter().map(|h| parse_host(h)).collect::<EngineResult<_>>()?;
    let wildcards: Vec<&str> = parsed.iter().filter_map(|h| if let Host::Wildcard(d) = h { Some(d.as_str()) } else { None }).collect();
    // Squid refuses a list where one entry covers another.
    let mut domains: Vec<String> = Vec::new();
    for host in &parsed {
        match host {
            Host::Domain(d) if !wildcards.iter().any(|w| covered(d, w)) => domains.push(d.clone()),
            Host::Wildcard(d) if !wildcards.iter().any(|w| *w != d && covered(d, w)) => domains.push(format!(".{d}")),
            _ => {}
        }
    }
    domains.dedup();
    let ranges: Vec<&str> = parsed.iter().filter_map(|h| if let Host::Range(r) = h { Some(r.as_str()) } else { None }).collect();
    let mut lines: Vec<String> = [
        &format!("http_port {GATEWAY_PORT}") as &str,
        "pid_filename none",
        "cache deny all",
        "access_log stdio:/dev/stdout",
        "cache_log /dev/stderr",
        "coredump_dir /tmp",
        "shutdown_lifetime 1 seconds",
        "via off",
        "forwarded_for delete",
        "acl safe_ports port 80 443",
        "acl tls_ports port 443",
        "acl CONNECT method CONNECT",
        "http_access deny !safe_ports",
        "http_access deny CONNECT !tls_ports",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !domains.is_empty() {
        lines.push(format!("acl allowed_domains dstdomain {}", domains.join(" ")));
        lines.push("http_access allow allowed_domains".into());
    }
    if !ranges.is_empty() {
        lines.push(format!("acl allowed_addresses dst {}", ranges.join(" ")));
        lines.push("http_access allow allowed_addresses".into());
    }
    lines.push("http_access deny all".into());
    Ok(lines)
}

/// The gateway's command: write the configuration its arguments carry, then run Squid in the
/// foreground. The image has a shell but no other tools.
pub fn gateway_args(config: &[String]) -> Vec<String> {
    let mut args =
        vec!["-c".to_string(), "printf '%s\\n' \"$@\" > /tmp/squid.conf && exec /usr/sbin/squid-gnutls -N -f /tmp/squid.conf".to_string(), "sh".to_string()];
    args.extend(config.iter().cloned());
    args
}

/// The proxy settings a sandbox's programs read.
pub fn proxy_env() -> Vec<(String, String)> {
    let url = format!("http://{GATEWAY_HOST}:{GATEWAY_PORT}");
    let no = "localhost,127.0.0.1,::1".to_string();
    vec![
        ("HTTP_PROXY".into(), url.clone()),
        ("HTTPS_PROXY".into(), url.clone()),
        ("http_proxy".into(), url.clone()),
        ("https_proxy".into(), url),
        ("NO_PROXY".into(), no.clone()),
        ("no_proxy".into(), no),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_names_wildcards_or_addresses() {
        assert_eq!(parse_host(" GitHub.com. ").unwrap(), Host::Domain("github.com".into()));
        assert_eq!(parse_host("*.npmjs.org").unwrap(), Host::Wildcard("npmjs.org".into()));
        assert_eq!(parse_host("140.82.112.0/20").unwrap(), Host::Range("140.82.112.0/20".into()));
        assert_eq!(parse_host("1.1.1.1").unwrap(), Host::Range("1.1.1.1/32".into()));
        assert_eq!(parse_host("2606:4700::1111").unwrap(), Host::Range("2606:4700::1111/128".into()));
        for bad in
            ["", "*", "*.com.", "localhost", "exa mple.com", "-a.com", "a..com", "http://a.com", "a.com:443", "10.0.0.0/33", "1.2.3", "*.*.a.com", "a.com;evil"]
        {
            assert!(parse_host(bad).is_err(), "{bad:?} is refused");
        }
        assert!(parse_host("0.0.0.0/0").unwrap_err().to_string().contains("every address"));
        assert!(parse_host("::/0").is_err());
    }

    #[test]
    fn policies_are_saved_clean_and_an_empty_list_is_refused() {
        let typed = Network::Allow { hosts: vec!["Example.com".into(), " ".into(), "example.com".into(), "*.pypi.org".into()] };
        assert_eq!(normalize(&typed).unwrap(), Network::Allow { hosts: vec!["example.com".into(), "*.pypi.org".into()] });
        assert!(normalize(&Network::Allow { hosts: vec![" ".into()] }).unwrap_err().to_string().contains("turn its network off"));
        assert_eq!(normalize(&Network::Off).unwrap(), Network::Off);
        let many = Network::Allow { hosts: (0..65).map(|i| format!("h{i}.example.com")).collect() };
        assert!(normalize(&many).is_err());
    }

    #[test]
    fn the_gateway_allows_only_the_list_on_web_ports() {
        let hosts = ["example.com", "www.pypi.org", "*.pypi.org", "*.files.pypi.org", "1.1.1.1/32"].map(String::from);
        let config = squid_config(&hosts).unwrap();
        assert!(config.contains(&"acl allowed_domains dstdomain example.com .pypi.org".to_string()), "{config:?}");
        assert!(config.contains(&"acl allowed_addresses dst 1.1.1.1/32".to_string()));
        assert!(config.contains(&"http_access deny CONNECT !tls_ports".to_string()));
        assert_eq!(config.last().map(String::as_str), Some("http_access deny all"), "anything not listed is refused");
        let deny = config.iter().position(|l| l == "http_access deny !safe_ports").unwrap();
        let allow = config.iter().position(|l| l == "http_access allow allowed_domains").unwrap();
        assert!(deny < allow, "the port rule comes before any allow");
        assert!(config.iter().all(|l| !l.contains('\n')), "one directive per argument");
        assert!(!squid_config(&["10.0.0.0/8".into()]).unwrap().iter().any(|l| l.contains("dstdomain")));
    }

    #[test]
    fn the_gateway_writes_its_config_from_arguments_without_a_shell_string() {
        let args = gateway_args(&["http_port 3128".into(), "http_access deny all".into()]);
        assert_eq!(args[0], "-c");
        assert!(args[1].contains("\"$@\"") && args[1].contains("squid-gnutls -N"));
        assert_eq!(&args[2..], ["sh", "http_port 3128", "http_access deny all"]);
        assert!(GATEWAY_IMAGE.contains("@sha256:"), "the gateway image is pinned");
        assert!(proxy_env().iter().any(|(k, v)| k == "HTTPS_PROXY" && v == "http://quayside-egress:3128"));
    }
}
