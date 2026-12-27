//! Which hosts skip the proxy: the bypass list in Manual mode, `NO_PROXY`, and the exceptions in
//! the system's proxy settings. One reader takes all of them, since Windows (`*.corp;10.*;<local>`),
//! curl (`.corp,10.0.0.0/8`) and macOS (`*.local, 169.254/16`) each write them a little differently.

use std::net::IpAddr;

/// A parsed bypass list. Loopback addresses never go through a proxy whatever it says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bypass {
    rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq)]
enum Rule {
    /// `*`: every host.
    All,
    /// `<local>`: names without a dot, such as `buildserver`.
    Plain,
    /// `example.com`, `.example.com` or `*.example.com`: the domain and every name under it.
    Domain(String),
    /// A pattern with `*` elsewhere, such as `*.corp.*`.
    Glob(String),
    /// An address or a network: `10.1.2.3`, `10.0.0.0/8`, `10.*`, `fd00::/8`.
    Net(IpAddr, u8),
    /// Any of the above for one port only: `example.com:8443`.
    Port(Box<Rule>, u16),
}

/// The longest bypass list Quayside keeps, in characters. Corporate lists run to a few hundred.
pub const MAX_LEN: usize = 8192;

/// Chrome's way of saying loopback goes through the proxy too. Quayside never sends it there, so
/// the entry is accepted and does nothing.
const NO_LOOPBACK: &str = "<-loopback>";

impl Bypass {
    /// Reads a list separated by commas, semicolons, spaces or new lines. Entries it can't read
    /// are left out; `invalid` names them for the settings form.
    pub fn parse(list: &str) -> Self {
        Self { rules: entries(list).filter_map(rule).collect() }
    }

    /// The entries in `list` that aren't a host, domain, address or network.
    pub fn invalid(list: &str) -> Vec<String> {
        entries(list).filter(|e| !e.eq_ignore_ascii_case(NO_LOOPBACK) && rule(e).is_none()).map(str::to_string).collect()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Whether a request to `host` (a name or an address, IPv6 with or without brackets) on `port`
    /// skips the proxy.
    pub fn matches(&self, host: &str, port: Option<u16>) -> bool {
        let host = normalize(host);
        let ip = host.parse::<IpAddr>().ok();
        self.rules.iter().any(|r| r.matches(&host, ip, port))
    }
}

impl Rule {
    fn matches(&self, host: &str, ip: Option<IpAddr>, port: Option<u16>) -> bool {
        match self {
            Rule::All => true,
            Rule::Plain => ip.is_none() && !host.contains('.'),
            Rule::Domain(d) => ip.is_none() && (host == d || host.strip_suffix(d.as_str()).is_some_and(|rest| rest.ends_with('.'))),
            Rule::Glob(pattern) => glob(pattern, host),
            Rule::Net(net, bits) => ip.is_some_and(|ip| in_network(ip, *net, *bits)),
            Rule::Port(rule, p) => port == Some(*p) && rule.matches(host, ip, port),
        }
    }
}

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).map(str::trim).filter(|e| !e.is_empty())
}

/// Lowercase, without a trailing dot or IPv6 brackets.
fn normalize(host: &str) -> String {
    let host = host.trim().trim_end_matches('.');
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    host.to_ascii_lowercase()
}

fn rule(entry: &str) -> Option<Rule> {
    let entry = entry.trim().to_ascii_lowercase();
    // A scheme in front (`http://example.com`) is ignored: the list applies to every scheme.
    let entry = entry.split_once("://").map_or(entry.as_str(), |(_, rest)| rest).trim_end_matches('/');
    match entry {
        "" | NO_LOOPBACK => return None,
        "*" => return Some(Rule::All),
        "<local>" => return Some(Rule::Plain),
        _ => {}
    }
    if let Some((host, port)) = split_port(entry) {
        return Some(Rule::Port(Box::new(host_rule(host)?), port));
    }
    host_rule(entry)
}

/// `host:port`, but not an IPv6 address, whose colons aren't a port.
fn split_port(entry: &str) -> Option<(&str, u16)> {
    if let Some(rest) = entry.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        return after.strip_prefix(':').and_then(|p| p.parse().ok()).map(|port| (host, port));
    }
    let (host, port) = entry.rsplit_once(':')?;
    if host.contains(':') {
        return None;
    }
    Some((host, port.parse().ok()?))
}

fn host_rule(entry: &str) -> Option<Rule> {
    let entry = normalize(entry);
    if let Some((addr, bits)) = entry.split_once('/') {
        return network(addr, bits.parse().ok()?);
    }
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Some(Rule::Net(ip, if ip.is_ipv4() { 32 } else { 128 }));
    }
    if let Some(net) = ipv4_wildcard(&entry) {
        return Some(net);
    }
    let domain = entry.strip_prefix("*.").or_else(|| entry.strip_prefix('.')).unwrap_or(&entry);
    if domain.contains('*') {
        return valid_name(&domain.replace('*', "a")).then(|| Rule::Glob(entry.clone()));
    }
    valid_name(domain).then(|| Rule::Domain(domain.to_string()))
}

/// `10.0.0.0/8`, and macOS's short form `169.254/16`.
fn network(addr: &str, bits: u8) -> Option<Rule> {
    let ip = addr.parse::<IpAddr>().ok().or_else(|| {
        let parts: Vec<&str> = addr.split('.').collect();
        (parts.len() < 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())).then(|| {
            let mut octets = [0u8; 4];
            for (i, p) in parts.iter().enumerate() {
                octets[i] = p.parse().unwrap_or(0);
            }
            IpAddr::from(octets)
        })
    })?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    (bits <= max).then_some(Rule::Net(ip, bits))
}

/// Windows' `10.*` and `192.168.*.*`.
fn ipv4_wildcard(entry: &str) -> Option<Rule> {
    let parts: Vec<&str> = entry.split('.').collect();
    let first_star = parts.iter().position(|p| *p == "*")?;
    if parts.len() > 4 || first_star == 0 || parts[first_star..].iter().any(|p| *p != "*") {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, p) in parts[..first_star].iter().enumerate() {
        octets[i] = p.parse().ok()?;
    }
    Some(Rule::Net(IpAddr::from(octets), (first_star * 8) as u8))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| !label.is_empty() && label.len() <= 63 && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

fn in_network(ip: IpAddr, net: IpAddr, bits: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(ip), IpAddr::V4(net)) => {
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - u32::from(bits)) };
            u32::from(ip) & mask == u32::from(net) & mask
        }
        (IpAddr::V6(ip), IpAddr::V6(net)) => {
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - u32::from(bits)) };
            u128::from(ip) & mask == u128::from(net) & mask
        }
        // An IPv4 address written as IPv6 (`::ffff:10.1.2.3`) still matches an IPv4 network.
        (IpAddr::V6(ip), IpAddr::V4(_)) => ip.to_ipv4_mapped().is_some_and(|v4| in_network(IpAddr::V4(v4), net, bits)),
        _ => false,
    }
}

/// `*` matches any run of characters, including none.
fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return pattern == text;
    }
    if !text.starts_with(first) || !text[first.len()..].ends_with(last) || text.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

/// Addresses on this computer, which never go through a proxy, whatever the settings say:
/// `localhost` and names under it, 127.0.0.0/8, `::1` and the unspecified addresses.
pub fn is_loopback(host: &str) -> bool {
    let host = normalize(host);
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_match_themselves_and_names_under_them() {
        let list = Bypass::parse("example.com, .corp.contoso.com; *.internal");
        for host in ["example.com", "www.example.com", "EXAMPLE.COM.", "corp.contoso.com", "build.corp.contoso.com", "git.internal"] {
            assert!(list.matches(host, None), "{host}");
        }
        for host in ["notexample.com", "example.com.evil.net", "contoso.com", "internal.net"] {
            assert!(!list.matches(host, None), "{host}");
        }
    }

    #[test]
    fn windows_lists_with_local_and_wildcards() {
        let list = Bypass::parse("*.contoso.com;10.*;192.168.*.*;<local>;build-*.lab");
        assert!(list.matches("intranet", None));
        assert!(!list.matches("intranet.contoso.net", None));
        assert!(list.matches("10.20.30.40", None));
        assert!(!list.matches("11.0.0.1", None));
        assert!(list.matches("192.168.1.9", None));
        assert!(!list.matches("192.169.1.9", None));
        assert!(list.matches("build-42.lab", None));
        assert!(!list.matches("test-42.lab", None));
        // A bare address isn't a "local" name, even though it has no letters.
        assert!(!Bypass::parse("<local>").matches("10.1.1.1", None));
    }

    #[test]
    fn networks_ports_and_ipv6() {
        let list = Bypass::parse("172.16.0.0/12 fd00::/8 169.254/16 example.com:8443 [::2]:9000");
        assert!(list.matches("172.31.255.1", None));
        assert!(!list.matches("172.32.0.1", None));
        assert!(list.matches("[fd12::1]", None));
        assert!(list.matches("::ffff:172.16.0.5", None));
        assert!(list.matches("169.254.3.4", None));
        assert!(list.matches("example.com", Some(8443)));
        assert!(!list.matches("example.com", Some(443)));
        assert!(list.matches("::2", Some(9000)));
        assert!(Bypass::parse("*").matches("anything.example", Some(1)));
    }

    #[test]
    fn unreadable_entries_are_named_and_skipped() {
        assert_eq!(Bypass::invalid("example.com, 10.0.0.0/40, ex ample, *.ok.net, bad_host!"), vec!["10.0.0.0/40", "bad_host!"]);
        assert!(Bypass::parse("<-loopback>, , ;").is_empty());
        assert!(Bypass::invalid("<-loopback> http://example.com/").is_empty());
    }

    #[test]
    fn loopback_is_always_local() {
        for host in ["localhost", "LOCALHOST.", "api.localhost", "127.0.0.1", "127.8.9.10", "::1", "[::1]", "0.0.0.0", "::ffff:127.0.0.1"] {
            assert!(is_loopback(host), "{host}");
        }
        for host in ["localhost.example.com", "10.0.0.1", "::2", "example.com"] {
            assert!(!is_loopback(host), "{host}");
        }
    }
}
