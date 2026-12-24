//! A cloud link's settings: checking what the user typed, and writing it out as the files the
//! gateway reads. Nothing here talks to an engine, so all of it is tested without one.

use std::net::Ipv4Addr;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use crate::engine::{
    error::{EngineError, EngineResult},
    model::EngineKind,
};

/// WireGuard's default port, used when the endpoint doesn't give one.
pub const WIREGUARD_PORT: u16 = 51820;
/// Leaves room for WireGuard's own header inside a 1500-byte packet.
pub const WIREGUARD_MTU: u16 = 1420;
pub const MAX_ROUTES: usize = 32;
pub const MAX_DNS_SERVERS: usize = 4;
pub const MAX_DNS_DOMAINS: usize = 32;
pub const MAX_NAME: usize = 40;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    Wireguard,
    Ipsec,
}

impl Protocol {
    pub fn word(self) -> &'static str {
        match self {
            Protocol::Wireguard => "wireguard",
            Protocol::Ipsec => "ipsec",
        }
    }
}

/// Where the far end is. It only picks which setup guide and hints the page shows; the gateway is
/// the same for each.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Azure,
    Aws,
    Gcp,
    SelfHosted,
}

/// A saved link, as `cloud-networks.json` keeps it. No secrets: the WireGuard private key, a
/// WireGuard preshared key and the IPsec preshared key live in the OS credential store.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CloudLink {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    /// The container network the gateway joins. Containers on it reach the cloud.
    pub network: String,
    pub provider: Provider,
    pub protocol: Protocol,
    /// WireGuard: `host:port`. IPsec: the far gateway's public address.
    pub endpoint: String,
    /// The cloud's private address ranges, reached through the tunnel.
    pub remote_cidrs: Vec<String>,
    #[serde(default)]
    pub dns_servers: Vec<String>,
    #[serde(default)]
    pub dns_domains: Vec<String>,
    /// WireGuard: this side's address inside the tunnel, like `10.99.0.2/32`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_public_key: Option<String>,
    /// WireGuard: this side's public key, which the far side needs. Derived from the private key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// IPsec: how this side identifies itself, usually the public IP the cloud sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
    /// IPsec: how the far side identifies itself; the endpoint when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
    pub created_ms: u64,
}

/// What the page sends to save a link. Secrets are `None` to keep the saved one.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct LinkDraft {
    pub id: Option<String>,
    pub name: String,
    pub network: String,
    pub provider: Option<Provider>,
    pub protocol: Option<Protocol>,
    pub endpoint: String,
    #[serde(default)]
    pub remote_cidrs: Vec<String>,
    #[serde(default)]
    pub dns_servers: Vec<String>,
    #[serde(default)]
    pub dns_domains: Vec<String>,
    pub tunnel_address: Option<String>,
    pub peer_public_key: Option<String>,
    pub local_id: Option<String>,
    pub remote_id: Option<String>,
    /// WireGuard's optional preshared key. An empty string removes it.
    pub preshared_key: Option<String>,
    /// IPsec's preshared key.
    pub psk: Option<String>,
}

/// The secrets a gateway needs to start, read from the credential store.
#[derive(Default, Clone)]
pub struct Secrets {
    pub private_key: Option<String>,
    pub preshared_key: Option<String>,
    pub psk: Option<String>,
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// An IPv4 range in `a.b.c.d/n` form, moved to the start of its range.
pub fn cidr(input: &str) -> EngineResult<(Ipv4Addr, u8)> {
    let input = input.trim();
    let bad = || invalid(format!("“{input}” isn't an IPv4 range like 10.1.0.0/16."));
    let (ip, prefix) = input.split_once('/').ok_or_else(bad)?;
    let ip: Ipv4Addr = ip.parse().map_err(|_| bad())?;
    let prefix: u8 = prefix.parse().map_err(|_| bad())?;
    if prefix > 32 {
        return Err(bad());
    }
    Ok((Ipv4Addr::from(u32::from(ip) & mask(prefix)), prefix))
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) }
}

fn contains((net, prefix): (Ipv4Addr, u8), ip: Ipv4Addr) -> bool {
    u32::from(ip) & mask(prefix) == u32::from(net)
}

pub fn overlaps(a: (Ipv4Addr, u8), b: (Ipv4Addr, u8)) -> bool {
    let shorter = a.1.min(b.1);
    u32::from(a.0) & mask(shorter) == u32::from(b.0) & mask(shorter)
}

fn show((ip, prefix): (Ipv4Addr, u8)) -> String {
    format!("{ip}/{prefix}")
}

/// A host name or IP address: letters, digits, dots and hyphens.
fn host(input: &str, what: &str) -> EngineResult<String> {
    let host = input.trim().trim_end_matches('.').to_ascii_lowercase();
    let label_ok =
        |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if host.is_empty() || host.len() > 253 || !host.split('.').all(label_ok) {
        return Err(invalid(format!("Enter {what} as a host name or IPv4 address.")));
    }
    Ok(host)
}

fn wireguard_key(input: &str, what: &str) -> EngineResult<String> {
    let key = input.trim();
    match STANDARD.decode(key) {
        Ok(bytes) if bytes.len() == 32 => Ok(key.to_string()),
        _ => Err(invalid(format!("{what} is 44 characters of base64, as WireGuard's tools print it."))),
    }
}

/// A WireGuard key pair, base64 like `wg genkey` and `wg pubkey` print them.
pub fn generate_key() -> EngineResult<(String, String)> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| EngineError::Io(format!("Quayside couldn't make a key: {e}")))?;
    let secret = x25519_dalek::StaticSecret::from(bytes);
    let public = x25519_dalek::PublicKey::from(&secret);
    Ok((STANDARD.encode(secret.to_bytes()), STANDARD.encode(public.as_bytes())))
}

pub fn public_key_of(private: &str) -> EngineResult<String> {
    let bytes: [u8; 32] = STANDARD
        .decode(private.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| invalid("The saved private key is damaged. Delete the link and add it again."))?;
    let secret = x25519_dalek::StaticSecret::from(bytes);
    Ok(STANDARD.encode(x25519_dalek::PublicKey::from(&secret).as_bytes()))
}

fn trimmed(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// Checks a draft and returns the link it describes (without id, key or creation time) plus the
/// secrets it changes. `has_psk` says whether an IPsec key is already saved for it.
pub fn check(draft: &LinkDraft, engine: EngineKind, has_psk: bool) -> EngineResult<CloudLink> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(invalid("Give the link a name."));
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(invalid(format!("A name is one line of at most {MAX_NAME} characters.")));
    }
    let network = draft.network.trim();
    if network.is_empty() {
        return Err(invalid("Choose the container network the gateway joins."));
    }
    if matches!(network, "host" | "none") || network.starts_with('-') || !network.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(invalid(format!("The gateway can't join the {network} network. Choose a bridge network.")));
    }
    let protocol = draft.protocol.ok_or_else(|| invalid("Choose WireGuard or IPsec."))?;
    let provider = draft.provider.unwrap_or(Provider::SelfHosted);

    let mut remote: Vec<(Ipv4Addr, u8)> = Vec::new();
    for c in draft.remote_cidrs.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        let range = cidr(c)?;
        if range.1 == 0 {
            return Err(invalid("Route the cloud's private ranges, not 0.0.0.0/0: all traffic through the tunnel would cut the gateway off from it."));
        }
        if !remote.contains(&range) {
            remote.push(range);
        }
    }
    if remote.is_empty() {
        return Err(invalid("Add at least one cloud address range, like 10.1.0.0/16."));
    }
    if remote.len() > MAX_ROUTES {
        return Err(invalid(format!("A link routes at most {MAX_ROUTES} ranges.")));
    }
    for (i, a) in remote.iter().enumerate() {
        if let Some(b) = remote[i + 1..].iter().find(|b| overlaps(*a, **b)) {
            return Err(invalid(format!("{} and {} overlap. Keep the larger one.", show(*a), show(*b))));
        }
    }

    let mut dns_servers: Vec<String> = Vec::new();
    for s in draft.dns_servers.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let ip: Ipv4Addr = s.parse().map_err(|_| invalid(format!("“{s}” isn't an IPv4 address.")))?;
        if !remote.iter().any(|r| contains(*r, ip)) {
            return Err(invalid(format!("The DNS server {ip} isn't in a range the tunnel routes, so the gateway can't reach it. Add its range.")));
        }
        if !dns_servers.contains(&ip.to_string()) {
            dns_servers.push(ip.to_string());
        }
    }
    if dns_servers.len() > MAX_DNS_SERVERS {
        return Err(invalid(format!("Use at most {MAX_DNS_SERVERS} DNS servers.")));
    }
    let mut dns_domains: Vec<String> = Vec::new();
    for d in draft.dns_domains.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        let d = host(d, "each DNS domain").map_err(|_| invalid(format!("“{d}” isn't a domain like privatelink.database.windows.net.")))?;
        if !dns_domains.contains(&d) {
            dns_domains.push(d);
        }
    }
    if dns_domains.len() > MAX_DNS_DOMAINS {
        return Err(invalid(format!("Use at most {MAX_DNS_DOMAINS} DNS domains.")));
    }
    if dns_servers.is_empty() != dns_domains.is_empty() {
        return Err(invalid("Private DNS needs both a DNS server in the cloud and the domains to send it, or neither."));
    }

    let mut link = CloudLink {
        id: String::new(),
        name: name.to_string(),
        engine,
        network: network.to_string(),
        provider,
        protocol,
        endpoint: String::new(),
        remote_cidrs: remote.iter().map(|r| show(*r)).collect(),
        dns_servers,
        dns_domains,
        tunnel_address: None,
        peer_public_key: None,
        public_key: None,
        local_id: None,
        remote_id: None,
        created_ms: 0,
    };
    match protocol {
        Protocol::Wireguard => {
            link.endpoint = wireguard_endpoint(&draft.endpoint)?;
            let address = trimmed(&draft.tunnel_address).ok_or_else(|| invalid("Enter this side's tunnel address, like 10.99.0.2/32."))?;
            let (ip, prefix) = address.split_once('/').unwrap_or((address, "32"));
            let ip: Ipv4Addr = ip.trim().parse().map_err(|_| invalid(format!("“{address}” isn't a tunnel address like 10.99.0.2/32.")))?;
            let prefix: u8 =
                prefix.trim().parse().ok().filter(|p| (8..=32).contains(p)).ok_or_else(|| invalid("A tunnel address's prefix runs from /8 to /32."))?;
            if remote.iter().any(|r| contains(*r, ip)) {
                return Err(invalid(format!("The tunnel address {ip} is inside a range the tunnel routes. Pick one outside them.")));
            }
            link.tunnel_address = Some(format!("{ip}/{prefix}"));
            let peer = trimmed(&draft.peer_public_key).ok_or_else(|| invalid("Paste the far side's WireGuard public key."))?;
            link.peer_public_key = Some(wireguard_key(peer, "The peer's public key")?);
            if let Some(psk) = trimmed(&draft.preshared_key) {
                wireguard_key(psk, "A preshared key")?;
            }
        }
        Protocol::Ipsec => {
            link.endpoint = host(&draft.endpoint, "the cloud VPN gateway's public address")?;
            let local = trimmed(&draft.local_id).ok_or_else(|| invalid("Enter this site's public IP address, as the cloud knows it."))?;
            link.local_id = Some(host(local, "this site's ID")?);
            link.remote_id = trimmed(&draft.remote_id).map(|r| host(r, "the cloud's ID")).transpose()?;
            match trimmed(&draft.psk) {
                Some(psk) => {
                    if !(8..=128).contains(&psk.len()) || !psk.chars().all(|c| c.is_ascii_graphic()) {
                        return Err(invalid("The shared key is 8 to 128 letters, digits or symbols, with no spaces."));
                    }
                }
                None if !has_psk => return Err(invalid("Enter the shared key you set on the cloud's VPN connection.")),
                None => {}
            }
        }
    }
    Ok(link)
}

fn wireguard_endpoint(input: &str) -> EngineResult<String> {
    let input = input.trim();
    if input.is_empty() {
        return Err(invalid("Enter the far side's endpoint, like vpn.example.com:51820."));
    }
    let (h, port) = match input.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| invalid(format!("“{p}” isn't a port number.")))?),
        None => (input, WIREGUARD_PORT),
    };
    Ok(format!("{}:{port}", host(h, "the endpoint")?))
}

/// `wg setconf`'s file: this side's key, then the one peer.
pub fn wireguard_conf(link: &CloudLink, secrets: &Secrets) -> EngineResult<String> {
    let private = secrets
        .private_key
        .as_deref()
        .ok_or_else(|| invalid("This link's private key is missing from the credential store. Delete the link and add it again."))?;
    let peer = link.peer_public_key.as_deref().ok_or_else(|| invalid("This link has no peer public key."))?;
    let mut text = format!("[Interface]\nPrivateKey = {private}\n\n[Peer]\nPublicKey = {peer}\n");
    if let Some(psk) = secrets.preshared_key.as_deref().filter(|k| !k.is_empty()) {
        text.push_str(&format!("PresharedKey = {psk}\n"));
    }
    text.push_str(&format!("Endpoint = {}\nAllowedIPs = {}\nPersistentKeepalive = 25\n", link.endpoint, link.remote_cidrs.join(", ")));
    Ok(text)
}

/// strongSwan's `swanctl.conf`: one IKEv2 connection with a preshared key, started from this side
/// and always UDP-encapsulated, because the gateway sits behind the engine's NAT and usually a
/// router's too. `local_ts` is the container network's subnet.
pub fn swanctl_conf(link: &CloudLink, local_ts: &str, secrets: &Secrets) -> EngineResult<String> {
    let psk =
        secrets.psk.as_deref().ok_or_else(|| invalid("This link's shared key is missing from the credential store. Edit the link and enter it again."))?;
    let local_id = link.local_id.as_deref().ok_or_else(|| invalid("This link has no local ID."))?;
    let remote_id = link.remote_id.as_deref().unwrap_or(&link.endpoint);
    // `0s` is base64, so no character in the key can end the value early.
    let secret = format!("0s{}", STANDARD.encode(psk));
    Ok(format!(
        "connections {{
  quayside {{
    version = 2
    local_addrs = %any
    remote_addrs = {endpoint}
    encap = yes
    proposals = aes256-sha256-modp2048,aes256gcm16-prfsha256-modp2048,aes256-sha256-modp1024,default
    dpd_delay = 30s
    local {{
      auth = psk
      id = {local_id}
    }}
    remote {{
      auth = psk
      id = {remote_id}
    }}
    children {{
      quayside {{
        local_ts = {local_ts}
        remote_ts = {remote}
        esp_proposals = aes256-sha256-modp2048,aes256gcm16-modp2048,aes256-sha256,aes256gcm16,default
        start_action = start
        dpd_action = restart
        close_action = start
      }}
    }}
  }}
}}
secrets {{
  ike-quayside {{
    id-local = {local_id}
    id-remote = {remote_id}
    secret = {secret}
  }}
}}
",
        endpoint = link.endpoint,
        remote = link.remote_cidrs.join(","),
    ))
}

/// The settings the gateway script sources. Every value was checked by `check`, and none is secret.
pub fn shell_config(link: &CloudLink) -> String {
    let quote = |items: &[String]| format!("'{}'", items.join(" "));
    format!(
        "PROTOCOL={}\nTUNNEL_ADDRESS='{}'\nMTU={WIREGUARD_MTU}\nROUTES={}\nDNS_SERVERS={}\nDNS_DOMAINS={}\n",
        link.protocol.word(),
        link.tunnel_address.as_deref().unwrap_or_default(),
        quote(&link.remote_cidrs),
        quote(&link.dns_servers),
        quote(&link.dns_domains),
    )
}

/// The first IPv4 subnet in a network's inspect output, from Docker's `IPAM.Config` or Podman's
/// `subnets`.
pub fn network_subnet(inspect: &serde_json::Value) -> Option<String> {
    let docker = inspect.pointer("/IPAM/Config").and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.get("Subnet"));
    let podman = inspect.get("subnets").and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.get("subnet"));
    docker.chain(podman).filter_map(|s| s.as_str()).find_map(|s| cidr(s).ok()).map(show)
}

/// What the gateway says about itself: its status line, then for WireGuard the peer's last
/// handshake and transfer, or for IPsec `swanctl --list-sas`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub status: String,
    pub handshake_unix: Option<u64>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
    pub established: bool,
}

pub const REPORT_SCRIPT: &str = "cat /run/quayside/status 2>/dev/null; echo @@; if [ -e /sys/class/net/wg0 ]; then wg show wg0 latest-handshakes; wg show wg0 transfer; elif command -v swanctl >/dev/null; then swanctl --list-sas 2>/dev/null; fi";

pub fn parse_report(out: &str, protocol: Protocol) -> Report {
    let (status, rest) = out.split_once("@@").unwrap_or((out, ""));
    let mut report = Report { status: status.trim().to_string(), ..Report::default() };
    match protocol {
        Protocol::Wireguard => {
            for line in rest.lines() {
                let fields: Vec<&str> = line.split_whitespace().collect();
                match fields[..] {
                    [_, when] => report.handshake_unix = when.parse().ok().filter(|t| *t > 0),
                    [_, rx, tx] => (report.rx_bytes, report.tx_bytes) = (rx.parse().ok(), tx.parse().ok()),
                    _ => {}
                }
            }
        }
        Protocol::Ipsec => {
            report.established = rest.contains("ESTABLISHED") && rest.contains("INSTALLED");
            let bytes = |line: &str| line.split(',').find_map(|p| p.trim().strip_suffix(" bytes").and_then(|n| n.trim().parse::<u64>().ok()));
            for line in rest.lines().map(str::trim) {
                if line.starts_with("in ") {
                    report.rx_bytes = bytes(line).map(|b| b + report.rx_bytes.unwrap_or(0));
                } else if line.starts_with("out ") {
                    report.tx_bytes = bytes(line).map(|b| b + report.tx_bytes.unwrap_or(0));
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER: &str = "/LkxjUCXo8nxp34eWmuWjewJ8vyMmWnZlqPVSThhx1A=";

    fn wireguard() -> LinkDraft {
        LinkDraft {
            name: " Azure dev ".into(),
            network: "shop_default".into(),
            provider: Some(Provider::Azure),
            protocol: Some(Protocol::Wireguard),
            endpoint: "relay.example.com".into(),
            remote_cidrs: vec!["10.1.2.3/16".into(), " ".into(), "10.1.0.0/16".into(), "172.16.4.0/24".into()],
            dns_servers: vec!["10.1.0.4".into()],
            dns_domains: vec!["privatelink.database.windows.net.".into(), "Internal.Example".into()],
            tunnel_address: Some("10.99.0.2".into()),
            peer_public_key: Some(PEER.into()),
            ..LinkDraft::default()
        }
    }

    fn ipsec() -> LinkDraft {
        LinkDraft {
            name: "AWS".into(),
            network: "backend".into(),
            protocol: Some(Protocol::Ipsec),
            provider: Some(Provider::Aws),
            endpoint: "3.120.10.20".into(),
            remote_cidrs: vec!["10.20.0.0/16".into()],
            local_id: Some("203.0.113.7".into()),
            psk: Some("s3cr\"et}key=".into()),
            ..LinkDraft::default()
        }
    }

    fn error(draft: &LinkDraft) -> String {
        check(draft, EngineKind::Docker, false).unwrap_err().to_string()
    }

    #[test]
    fn a_wireguard_draft_is_tidied_and_checked() {
        let link = check(&wireguard(), EngineKind::Wslc, false).unwrap();
        assert_eq!(link.name, "Azure dev");
        assert_eq!(link.endpoint, "relay.example.com:51820");
        assert_eq!(link.remote_cidrs, ["10.1.0.0/16", "172.16.4.0/24"]);
        assert_eq!(link.dns_domains, ["privatelink.database.windows.net", "internal.example"]);
        assert_eq!(link.tunnel_address.as_deref(), Some("10.99.0.2/32"));

        let mut d = wireguard();
        d.remote_cidrs.push("10.1.200.0/24".into());
        assert!(error(&d).contains("overlap"));
        let mut d = wireguard();
        d.remote_cidrs = vec!["0.0.0.0/0".into()];
        assert!(error(&d).contains("not 0.0.0.0/0"));
        let mut d = wireguard();
        d.dns_servers = vec!["8.8.8.8".into()];
        assert!(error(&d).contains("isn't in a range the tunnel routes"));
        let mut d = wireguard();
        d.dns_domains.clear();
        assert!(error(&d).contains("or neither"));
        let mut d = wireguard();
        d.tunnel_address = Some("10.1.0.9/32".into());
        assert!(error(&d).contains("inside a range"));
        let mut d = wireguard();
        d.peer_public_key = Some("not-a-key".into());
        assert!(error(&d).contains("base64"));
        let mut d = wireguard();
        d.endpoint = "relay.example.com:0".into();
        assert!(error(&d).contains("port"));
        let mut d = wireguard();
        d.endpoint = "relay;rm -rf /".into();
        assert!(error(&d).contains("host name"));
        let mut d = wireguard();
        d.network = "host".into();
        assert!(error(&d).contains("can't join"));
        let mut d = wireguard();
        d.dns_domains = vec!["bad domain".into()];
        assert!(error(&d).contains("isn't a domain"));
    }

    #[test]
    fn an_ipsec_draft_needs_an_id_and_a_shared_key_once() {
        let link = check(&ipsec(), EngineKind::Podman, false).unwrap();
        assert_eq!((link.endpoint.as_str(), link.local_id.as_deref(), link.remote_id.as_deref()), ("3.120.10.20", Some("203.0.113.7"), None));
        let mut d = ipsec();
        d.psk = None;
        assert!(error(&d).contains("shared key"));
        assert!(check(&d, EngineKind::Docker, true).is_ok(), "an edit keeps the saved key");
        d.psk = Some("short".into());
        assert!(check(&d, EngineKind::Docker, true).is_err());
        let mut d = ipsec();
        d.local_id = None;
        assert!(error(&d).contains("public IP"));
    }

    #[test]
    fn keys_pair_up_like_wg_genkey_and_pubkey() {
        // RFC 7748 section 6.1: Alice's private and public keys.
        let private = STANDARD.encode(hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"));
        assert_eq!(STANDARD.decode(public_key_of(&private).unwrap()).unwrap(), hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"));
        let (private, public) = generate_key().unwrap();
        assert_eq!(public_key_of(&private).unwrap(), public);
        assert_ne!(generate_key().unwrap().0, private);
        assert!(public_key_of("short").is_err());
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_gateway_files_carry_exactly_the_checked_settings() {
        let link = check(&wireguard(), EngineKind::Docker, false).unwrap();
        let secrets = Secrets { private_key: Some("PRIVATE".into()), preshared_key: Some("PSK".into()), psk: None };
        let conf = wireguard_conf(&link, &secrets).unwrap();
        assert_eq!(
            conf,
            format!(
                "[Interface]\nPrivateKey = PRIVATE\n\n[Peer]\nPublicKey = {PEER}\nPresharedKey = PSK\nEndpoint = relay.example.com:51820\nAllowedIPs = 10.1.0.0/16, 172.16.4.0/24\nPersistentKeepalive = 25\n"
            )
        );
        assert!(wireguard_conf(&link, &Secrets::default()).is_err());
        assert_eq!(
            shell_config(&link),
            "PROTOCOL=wireguard\nTUNNEL_ADDRESS='10.99.0.2/32'\nMTU=1420\nROUTES='10.1.0.0/16 172.16.4.0/24'\nDNS_SERVERS='10.1.0.4'\nDNS_DOMAINS='privatelink.database.windows.net internal.example'\n"
        );

        let link = check(&ipsec(), EngineKind::Docker, false).unwrap();
        let conf = swanctl_conf(&link, "172.18.0.0/16", &Secrets { psk: Some("s3cr\"et}key=".into()), ..Secrets::default() }).unwrap();
        assert!(conf.contains("remote_addrs = 3.120.10.20\n"));
        assert!(conf.contains("local_ts = 172.18.0.0/16\n        remote_ts = 10.20.0.0/16\n"));
        assert!(conf.contains("id = 203.0.113.7\n") && conf.contains("id-remote = 3.120.10.20\n"));
        assert!(conf.contains(&format!("secret = 0s{}\n", STANDARD.encode("s3cr\"et}key="))));
        assert!(!conf.contains("s3cr"), "the key never appears as text that could end the value");
    }

    #[test]
    fn subnets_come_from_docker_and_podman_inspect() {
        let docker = serde_json::json!({"IPAM": {"Config": [{"Subnet": "fd00::/64"}, {"Subnet": "172.31.10.0/24", "Gateway": "172.31.10.1"}]}});
        assert_eq!(network_subnet(&docker).as_deref(), Some("172.31.10.0/24"));
        let podman = serde_json::json!({"name": "shop", "subnets": [{"subnet": "10.89.0.0/24", "gateway": "10.89.0.1"}]});
        assert_eq!(network_subnet(&podman).as_deref(), Some("10.89.0.0/24"));
        assert_eq!(network_subnet(&serde_json::json!({})), None);
    }

    #[test]
    fn reports_read_wireguard_and_strongswan_output() {
        let wg = "up\n@@\n/LkxjUCXo8nxp34eWmuWjewJ8vyMmWnZlqPVSThhx1A=\t1798054729\n/LkxjUCXo8nxp34eWmuWjewJ8vyMmWnZlqPVSThhx1A=\t1052\t1160\n";
        assert_eq!(
            parse_report(wg, Protocol::Wireguard),
            Report { status: "up".into(), handshake_unix: Some(1798054729), rx_bytes: Some(1052), tx_bytes: Some(1160), established: false }
        );
        let never = "up\n@@\nKEY=\t0\nKEY=\t0\t148\n";
        assert_eq!(parse_report(never, Protocol::Wireguard).handshake_unix, None);
        // swanctl --list-sas from strongSwan 5.9.14, run against a second gateway.
        let sas = "up\n@@\nquayside: #1, ESTABLISHED, IKEv2, 02827db6123fe8f4_i* 6b890cebbb800619_r
  local  '172.31.10.5' @ 172.31.10.5[4500]
  remote '172.31.10.6' @ 172.31.10.6[4500]
  AES_CBC-256/HMAC_SHA2_256_128/PRF_HMAC_SHA2_256/MODP_2048
  established 5s ago, rekeying in 13416s
  quayside: #1, reqid 1, INSTALLED, TUNNEL, ESP:AES_CBC-256/HMAC_SHA2_256_128
    installed 5s ago, rekeying in 3341s, expires in 3955s
    in  ccd32953,    546 bytes,     6 packets,     0s ago
    out ca22f388,    465 bytes,     7 packets,     0s ago
    local  172.31.10.0/24
    remote 172.31.20.0/24
";
        let r = parse_report(sas, Protocol::Ipsec);
        assert!(r.established);
        assert_eq!((r.rx_bytes, r.tx_bytes), (Some(546), Some(465)));
        let failed = parse_report("failed: strongSwan didn't start.\n@@\n", Protocol::Ipsec);
        assert_eq!((failed.status.as_str(), failed.established), ("failed: strongSwan didn't start.", false));
    }
}
