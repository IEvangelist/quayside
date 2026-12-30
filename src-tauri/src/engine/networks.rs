//! Networks: membership, connect and disconnect, and creating them with options. Members come from
//! container inspect, which every engine reports the same way, rather than from network inspect,
//! which Podman leaves out.
//!
//! Creating takes a [`NetworkSpec`] from the window or an agent, checks every field here (the
//! window checks as you type too, but isn't trusted), and turns it into the engine's own
//! `network create` arguments. What each engine can do is in [`create_support`]: WSL Containers
//! takes one subnet and bridge networks only, Podman alone sets DNS servers per network, Docker
//! Engine alone has Swarm's overlay networks, and Apple's containers pick their gateway themselves.

use std::{collections::BTreeSet, net::IpAddr};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    ACTION_TIMEOUT, Backend, EnvVar, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    model::{Capability, EngineKind, Support},
    strings,
    volumes::is_helper,
};
use crate::subnets::cidr::{self, Block, CidrError, Family};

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

/// What Remove Unused takes: custom networks no container is on, running or stopped. An engine's
/// own prune also takes a stopped container's network, which then can't start, and the parts of
/// Quayside's cluster stay even while nothing is on them, so a stopped cluster can start again.
pub fn unused<'a>(networks: &'a [super::model::Network], containers: &[super::model::Container]) -> Vec<&'a str> {
    let used: BTreeSet<&str> = containers.iter().flat_map(|c| c.networks.iter().map(String::as_str)).collect();
    networks.iter().filter(|n| !n.builtin && !n.origin.cluster && !used.contains(n.name.as_str())).map(|n| n.name.as_str()).collect()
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

/// `network connect` for `container` on `network`, answering to each of `aliases` there:
/// `--network-alias` on WSL Containers, `--alias` everywhere else.
pub fn args_connect(kind: EngineKind, network: &str, container: &str, aliases: &[&str]) -> EngineResult<Vec<String>> {
    let network = operand(network, "network")?;
    if fixed(&network) {
        return Err(EngineError::InvalidInput(format!("Containers join the {network} network only when they're created.")));
    }
    let mut args: Vec<String> = vec!["network".into(), "connect".into()];
    for alias in aliases.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        if !alias.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
            return Err(EngineError::InvalidInput("Aliases use letters, numbers, _ . and - only.".into()));
        }
        let flag = if kind == EngineKind::Wslc { "--network-alias" } else { "--alias" };
        args.extend([flag.into(), operand(alias, "alias")?]);
    }
    args.extend([network, operand(container, "container")?]);
    Ok(args)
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
        self.network_connect_as(network, container, alias.as_slice()).await
    }

    /// Joins `container` to `network`, answering to each of `aliases` there too.
    pub async fn network_connect_as(&self, network: &str, container: &str, aliases: &[&str]) -> EngineResult<()> {
        let args = args_connect(self.kind, network, container, aliases)?;
        self.run(args, ACTION_TIMEOUT).await.map(drop).map_err(|e| match &e {
            // Rootless Podman starts containers on pasta or slirp4netns unless given a network.
            EngineError::Command { message, .. } if message.contains("invalid network mode") => {
                let mode = message.split('"').nth(1).unwrap_or("its own networking");
                EngineError::InvalidInput(format!(
                    "{container} uses rootless Podman's {mode} networking, so it can only join {network} when it's created. Recreate it on {network}."
                ))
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

    /// Creates a network from `spec`, after checking every field. Returns the engine's ID for it.
    pub async fn create_network_with(&self, spec: &NetworkSpec) -> EngineResult<String> {
        let checked = check(spec, self.kind)?;
        match self.run(args_create(self.kind, &checked), ACTION_TIMEOUT).await {
            Ok(out) => Ok(out.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default().to_string()),
            Err(error) => Err(explain(error, self.kind, &checked)),
        }
    }

    /// The subnets every network on the engine uses, from network inspect (Podman's list has them).
    pub async fn network_subnets(&self) -> EngineResult<Vec<NetworkSubnet>> {
        let out = if self.kind == EngineKind::Podman {
            self.run(strings(&["network", "ls", "--format", "json"]), QUERY_TIMEOUT).await?
        } else {
            let names: Vec<String> = self.networks().await?.into_iter().map(|n| n.name).filter(|n| !fixed(n) && operand(n, "network").is_ok()).collect();
            if names.is_empty() {
                return Ok(Vec::new());
            }
            let mut args = strings(&["network", "inspect"]);
            args.extend(names);
            self.run(args, QUERY_TIMEOUT).await?
        };
        Ok(subnets_of(&out))
    }
}

/// One subnet of one network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkSubnet {
    pub network: String,
    pub block: Block,
}

/// Subnets from network inspect: Docker's shape (`IPAM.Config[].Subnet`, which WSL Containers and
/// Quayside's API for Apple's containers share) or Podman's (`subnets[].subnet`).
pub fn subnets_of(inspect: &str) -> Vec<NetworkSubnet> {
    let value: Value = serde_json::from_str(inspect.trim()).unwrap_or_default();
    let items = match value {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let mut out = Vec::new();
    for item in &items {
        let Some(network) = item.get("Name").or_else(|| item.get("name")).and_then(Value::as_str) else { continue };
        let docker = item.pointer("/IPAM/Config").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("Subnet"));
        let podman = item.get("subnets").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("subnet"));
        for subnet in docker.chain(podman).filter_map(Value::as_str) {
            if let Some(block) = cidr::parse_lenient(subnet) {
                out.push(NetworkSubnet { network: network.to_string(), block });
            }
        }
    }
    out
}

// ───────────── Creating ─────────────

/// A network's driver, by Docker's and Podman's name for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Driver {
    #[default]
    Bridge,
    Macvlan,
    Ipvlan,
    Overlay,
}

impl Driver {
    pub fn name(self) -> &'static str {
        match self {
            Driver::Bridge => "bridge",
            Driver::Macvlan => "macvlan",
            Driver::Ipvlan => "ipvlan",
            Driver::Overlay => "overlay",
        }
    }

    /// The capability that says whether an engine has this driver. Every engine has bridge networks.
    fn feature(self) -> Option<&'static str> {
        match self {
            Driver::Bridge => None,
            Driver::Macvlan => Some(MACVLAN),
            Driver::Ipvlan => Some(IPVLAN),
            Driver::Overlay => Some(OVERLAY),
        }
    }

    /// Containers on it get addresses on the parent interface's network.
    fn on_the_lan(self) -> bool {
        matches!(self, Driver::Macvlan | Driver::Ipvlan)
    }
}

pub const MACVLAN: &str = "networks.create.macvlan";
pub const IPVLAN: &str = "networks.create.ipvlan";
pub const OVERLAY: &str = "networks.create.overlay";
/// A gateway and an IP range inside the subnet.
pub const GATEWAY: &str = "networks.create.gateway";
/// An IPv4 subnet and an IPv6 one on the same network.
pub const DUAL_STACK: &str = "networks.create.dualStack";
/// A network without IPv6.
pub const IPV4_ONLY: &str = "networks.create.ipv4Only";
pub const DNS: &str = "networks.create.dns";
pub const ATTACHABLE: &str = "networks.create.attachable";

const OS: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "this computer"
};
const WSLC_BRIDGE_ONLY: &str = "WSL Containers makes bridge networks only.";
const APPLE_ONE_KIND: &str = "Apple's containers have one kind of network, which works like a bridge.";
const WINDOWS_NAT_ONLY: &str = "Quayside makes NAT networks for Windows containers. Windows' transparent and l2bridge networks, which give containers addresses on your network, aren't in Quayside yet.";
const WINDOWS_IPV4: &str = "Windows' NAT networks for containers are IPv4 only.";
pub const PODMAN_ROOTLESS_LAN: &str = "Rootless Podman can't reach this computer's network interfaces, so containers can't get addresses on your network. Run Podman as root for macvlan and ipvlan networks.";

/// What creating a network can do on each engine, beyond a plain bridge network: these join the
/// engine's other capabilities, so the window disables what an engine can't do and says why.
pub fn create_support(kind: EngineKind) -> Vec<Capability> {
    let no = |reason: String| Support::Unsupported { reason };
    let on_linux = cfg!(target_os = "linux");
    let lan = match kind {
        EngineKind::Wslc => no(WSLC_BRIDGE_ONLY.into()),
        EngineKind::Apple => no(APPLE_ONE_KIND.into()),
        EngineKind::WindowsContainers => no(WINDOWS_NAT_ONLY.into()),
        EngineKind::Docker | EngineKind::Podman if on_linux => Support::Available,
        EngineKind::Docker => no(format!(
            "Docker Engine runs in a VM on {OS}, so containers on a macvlan or ipvlan network would get addresses on the VM's network rather than yours. Docker Engine on Linux makes them."
        )),
        EngineKind::Podman => no(format!(
            "Podman runs in a machine (a VM) on {OS}, so containers on a macvlan or ipvlan network would get addresses on the VM's network rather than yours. Podman on Linux makes them when it runs as root."
        )),
    };
    let overlay = match kind {
        EngineKind::Docker => Support::Available,
        EngineKind::Wslc => no(WSLC_BRIDGE_ONLY.into()),
        EngineKind::Podman => no("Overlay networks belong to Docker Swarm, which Podman doesn't have.".into()),
        EngineKind::Apple => no(APPLE_ONE_KIND.into()),
        EngineKind::WindowsContainers => no(WINDOWS_NAT_ONLY.into()),
    };
    let gateway = match kind {
        EngineKind::Apple => no("Apple's containers choose the gateway and each container's address themselves.".into()),
        _ => Support::Available,
    };
    let dual_stack = match kind {
        EngineKind::Wslc => no("WSL Containers takes one subnet per network, so with IPv6 on, it picks the IPv4 subnet itself.".into()),
        EngineKind::WindowsContainers => no(WINDOWS_IPV4.into()),
        _ => Support::Available,
    };
    let ipv4_only = match kind {
        EngineKind::Apple => no("Apple's containers give every network an IPv6 subnet as well.".into()),
        _ => Support::Available,
    };
    let dns = match kind {
        EngineKind::Podman => Support::Available,
        EngineKind::Apple => no("Apple's containers set DNS servers for each container rather than each network.".into()),
        other => no(format!("{} sets DNS servers for each container rather than each network.", other.display_name())),
    };
    let attachable = match kind {
        EngineKind::Docker => Support::Available,
        other => no(format!("Attachable is for Docker Swarm's overlay networks, which {} doesn't have.", other.display_name())),
    };
    vec![
        Capability { feature: MACVLAN, support: lan.clone() },
        Capability { feature: IPVLAN, support: lan },
        Capability { feature: OVERLAY, support: overlay },
        Capability { feature: GATEWAY, support: gateway },
        Capability { feature: DUAL_STACK, support: dual_stack },
        Capability { feature: IPV4_ONLY, support: ipv4_only },
        Capability { feature: DNS, support: dns },
        Capability { feature: ATTACHABLE, support: attachable },
    ]
}

fn refuse_unless(kind: EngineKind, feature: &str) -> EngineResult<()> {
    match create_support(kind).into_iter().find(|c| c.feature == feature).map(|c| c.support) {
        Some(Support::Unsupported { reason }) => Err(EngineError::Unsupported(reason)),
        _ => Ok(()),
    }
}

/// A network to create, as the window or an agent describes it. Empty fields leave the choice to
/// the engine.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkSpec {
    pub name: String,
    #[serde(default)]
    pub driver: Driver,
    /// IPv4, such as `172.20.0.0/24`.
    #[serde(default)]
    pub subnet: Option<String>,
    #[serde(default)]
    pub gateway: Option<String>,
    /// The part of the subnet containers get addresses from.
    #[serde(default)]
    pub ip_range: Option<String>,
    #[serde(default)]
    pub ipv6: bool,
    #[serde(default)]
    pub ipv6_subnet: Option<String>,
    #[serde(default)]
    pub dns: Vec<String>,
    #[serde(default)]
    pub internal: bool,
    #[serde(default)]
    pub attachable: bool,
    #[serde(default)]
    pub labels: Vec<EnvVar>,
    /// The host interface a macvlan or ipvlan network sits on.
    #[serde(default)]
    pub parent: Option<String>,
}

/// A spec that passed every check, in the engine's terms.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub name: String,
    pub driver: Driver,
    pub subnet: Option<Block>,
    pub gateway: Option<IpAddr>,
    pub ip_range: Option<Block>,
    pub ipv6: bool,
    pub ipv6_subnet: Option<Block>,
    pub dns: Vec<IpAddr>,
    pub internal: bool,
    pub attachable: bool,
    pub labels: Vec<(String, String)>,
    pub parent: Option<String>,
}

/// Containers read at most three name servers from resolv.conf (glibc's MAXNS, and musl's).
pub const MAX_DNS: usize = 3;
pub const MAX_LABELS: usize = 64;

fn given(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// A subnet field: a block of `family` that starts at its first address. `noun` names the field in
/// messages: subnet, IP range or IPv6 subnet.
fn subnet_field(text: &str, family: Family, example: &str, noun: &str) -> EngineResult<Block> {
    let article = if noun.starts_with('I') { "An" } else { "A" };
    match cidr::parse(text) {
        Ok(block) if block.family == family => Ok(block),
        Ok(_) if noun == "subnet" => Err(invalid("That's an IPv6 subnet. Turn on IPv6 and enter it as the IPv6 subnet.")),
        Ok(_) if family == Family::Ipv4 => Err(invalid(format!("Enter an IPv4 range, like {example}."))),
        Ok(_) => Err(invalid("That's an IPv4 subnet. Enter it as the subnet.")),
        Err(CidrError::HostBits(block)) if block.family == family => Err(invalid(format!("{article} {noun} starts at its first address: use {block}."))),
        Err(_) => Err(invalid(format!("Enter the {noun} as an address and a prefix length, like {example}."))),
    }
}

/// Label names: letters, digits, `.`, `_`, `/` and `-`, starting with a letter or digit, as in
/// `com.example.team` or `app.kubernetes.io/name`.
fn label_name(key: &str) -> bool {
    key.len() <= 128 && key.starts_with(|c: char| c.is_ascii_alphanumeric()) && key.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

/// Linux interface names: up to 15 characters (IFNAMSIZ less its terminator).
fn interface_name(name: &str) -> bool {
    (1..=15).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// Checks every field of `spec` for `kind`, and says what to change when something won't work.
pub fn check(spec: &NetworkSpec, kind: EngineKind) -> EngineResult<Checked> {
    let name = operand(&spec.name, "network name")?;
    if name.len() > 255 || !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(invalid("Network names start with a letter or number, then use letters, numbers, _ . or - only."));
    }
    if let Some(feature) = spec.driver.feature() {
        refuse_unless(kind, feature)?;
    }

    let subnet = given(&spec.subnet).map(|s| subnet_field(s, Family::Ipv4, "172.20.0.0/24", "subnet")).transpose()?;
    if let Some(s) = subnet
        && !(8..=30).contains(&s.len)
    {
        return Err(invalid("Use a subnet from /8 to /30. A /24 has room for 253 containers."));
    }
    let (gateway_text, range_text) = (given(&spec.gateway), given(&spec.ip_range));
    if gateway_text.is_some() || range_text.is_some() {
        refuse_unless(kind, GATEWAY)?;
    }
    let gateway = match (gateway_text, subnet) {
        (None, _) => None,
        (Some(_), None) => return Err(invalid("Set a subnet first: the gateway is an address inside it.")),
        (Some(text), Some(subnet)) => {
            let gateway: IpAddr = text.parse().ok().filter(IpAddr::is_ipv4).ok_or_else(|| invalid("Enter the gateway as an IPv4 address, like 172.20.0.1."))?;
            if !subnet.holds(gateway) {
                return Err(invalid(format!("The gateway has to be inside {subnet}.")));
            }
            if gateway == subnet.first() {
                return Err(invalid(format!("{gateway} is the subnet's own address. Use one after it, like {}.", subnet.nth(1).unwrap_or(gateway))));
            }
            if gateway == subnet.last() {
                return Err(invalid(format!("{gateway} is the subnet's broadcast address. Use one before it.")));
            }
            Some(gateway)
        }
    };
    let ip_range = match (range_text, subnet) {
        (None, _) => None,
        (Some(_), None) => return Err(invalid("Set a subnet first: the IP range is part of it.")),
        (Some(text), Some(subnet)) => {
            let range = subnet_field(text, Family::Ipv4, "172.20.0.128/25", "IP range")?;
            if !subnet.contains(range) {
                return Err(invalid(format!("The IP range has to be inside {subnet}.")));
            }
            Some(range)
        }
    };

    let ipv6_text = given(&spec.ipv6_subnet);
    if ipv6_text.is_some() && !spec.ipv6 {
        return Err(invalid("Turn on IPv6 to give the network an IPv6 subnet."));
    }
    if kind == EngineKind::WindowsContainers && spec.ipv6 {
        return Err(EngineError::Unsupported(WINDOWS_IPV4.into()));
    }
    let ipv6_subnet = ipv6_text.map(|s| subnet_field(s, Family::Ipv6, "fd00:1::/64", "IPv6 subnet")).transpose()?;
    if let Some(s) = ipv6_subnet
        && !(32..=124).contains(&s.len)
    {
        return Err(invalid("Use an IPv6 subnet from /32 to /124. Most networks use a /64."));
    }
    if spec.ipv6 && subnet.is_some() {
        refuse_unless(kind, DUAL_STACK)?;
    }
    if kind == EngineKind::Wslc && spec.ipv6 && ipv6_subnet.is_none() {
        return Err(invalid("WSL Containers needs an IPv6 subnet for an IPv6 network. Enter one, or use Suggest."));
    }

    let mut dns = Vec::new();
    let servers: Vec<&str> = spec.dns.iter().map(|d| d.trim()).filter(|d| !d.is_empty()).collect();
    if !servers.is_empty() {
        refuse_unless(kind, DNS)?;
    }
    if servers.len() > MAX_DNS {
        return Err(invalid(format!("Containers use at most {MAX_DNS} DNS servers.")));
    }
    for server in servers {
        dns.push(server.parse::<IpAddr>().map_err(|_| invalid(format!("{server} isn't an IP address. DNS servers are addresses, like 1.1.1.1.")))?);
    }

    if spec.attachable {
        refuse_unless(kind, ATTACHABLE)?;
        if spec.driver != Driver::Overlay {
            return Err(invalid("Only overlay networks take Attachable: containers join the other kinds without it."));
        }
    }

    if spec.labels.len() > MAX_LABELS {
        return Err(invalid(format!("Add at most {MAX_LABELS} labels.")));
    }
    let mut seen = BTreeSet::new();
    let mut labels = Vec::new();
    for EnvVar { key, value } in &spec.labels {
        let key = key.trim();
        if key.is_empty() {
            return Err(invalid("Give every label a name."));
        }
        if !label_name(key) {
            return Err(invalid(format!("{key} can't be a label name. Label names use letters, numbers, . _ / and -, starting with a letter or number.")));
        }
        if value.len() > 1024 || value.chars().any(char::is_control) {
            return Err(invalid(format!("{key}'s value has to be one line of up to 1,024 characters.")));
        }
        if !seen.insert(key.to_string()) {
            return Err(invalid(format!("{key} is there twice. Give each label a name of its own.")));
        }
        labels.push((key.to_string(), value.clone()));
    }

    let parent = match given(&spec.parent) {
        None => None,
        Some(_) if !spec.driver.on_the_lan() => return Err(invalid("Only macvlan and ipvlan networks have a parent interface.")),
        Some(p) if !interface_name(p) => return Err(invalid("Interface names are up to 15 letters, numbers, _ . or -, like eth0.")),
        Some(p) => Some(p.to_string()),
    };

    Ok(Checked {
        name,
        driver: spec.driver,
        subnet,
        gateway,
        ip_range,
        ipv6: spec.ipv6,
        ipv6_subnet,
        dns,
        internal: spec.internal,
        attachable: spec.attachable,
        labels,
        parent,
    })
}

/// `network create` for a checked spec. Podman pairs each gateway and IP range with a subnet by
/// their order, so the IPv4 subnet's come straight after it and the IPv6 subnet last.
pub fn args_create(kind: EngineKind, c: &Checked) -> Vec<String> {
    let mut args = strings(&["network", "create"]);
    // Docker's CLI asks for a bridge network unless told otherwise, and Windows has none: its
    // plain network is NAT.
    if kind == EngineKind::WindowsContainers {
        args.extend(["--driver".into(), "nat".into()]);
    } else if c.driver != Driver::Bridge {
        args.extend(["--driver".into(), c.driver.name().into()]);
    }
    if let Some(subnet) = c.subnet {
        args.extend(["--subnet".into(), subnet.to_string()]);
    }
    if let Some(gateway) = c.gateway {
        args.extend(["--gateway".into(), gateway.to_string()]);
    }
    if let Some(range) = c.ip_range {
        args.extend(["--ip-range".into(), range.to_string()]);
    }
    if c.ipv6 {
        args.push("--ipv6".into());
    }
    if let Some(subnet) = c.ipv6_subnet {
        args.extend(["--subnet".into(), subnet.to_string()]);
    }
    if kind == EngineKind::Podman {
        for server in &c.dns {
            args.extend(["--dns".into(), server.to_string()]);
        }
    }
    if c.internal {
        args.push("--internal".into());
    }
    if c.attachable {
        args.push("--attachable".into());
    }
    for (key, value) in &c.labels {
        args.extend(["--label".into(), format!("{key}={value}")]);
    }
    if let Some(parent) = &c.parent {
        args.extend(["-o".into(), format!("parent={parent}")]);
    }
    args.push(c.name.clone());
    args
}

/// An engine's refusal, said so the person creating the network knows what to change. The
/// engine's own words stay in the detail.
pub fn explain(error: EngineError, kind: EngineKind, c: &Checked) -> EngineError {
    let EngineError::Command { message, detail } = error else { return error };
    let lower = message.to_ascii_lowercase();
    let subnets: Vec<String> = c.subnet.iter().chain(c.ipv6_subnet.iter()).map(Block::to_string).collect();
    let friendly = if lower.contains("overlaps with") || lower.contains("already used on the host or by another config") {
        let what = if subnets.is_empty() { "the subnet the engine picked".to_string() } else { subnets.join(" or ") };
        format!("Another network already uses addresses in {what}. Suggest a Free Subnet finds one nothing uses.")
    } else if lower.contains("non-overlapping ipv6 address pool") {
        format!("{} found no IPv6 subnet to give this network. Enter one, or use Suggest under IPv6.", kind.display_name())
    } else if lower.contains("already exists") || lower.contains("name already used") {
        format!("There's already a network named {}.", c.name)
    } else if lower.contains("not a swarm manager") {
        "Overlay networks need a Docker Swarm, and this Docker Engine doesn't manage one. Run docker swarm init to start one.".to_string()
    } else if let Some(parent) = c
        .parent
        .as_deref()
        .filter(|_| lower.contains("parent") && (lower.contains("not found") || lower.contains("does not exist") || lower.contains("no such")))
    {
        format!("There's no network interface named {parent} where {} runs.", kind.display_name())
    } else {
        return EngineError::Command { message, detail };
    };
    EngineError::Command { message: friendly, detail: Some(detail.map_or(message.clone(), |d| format!("{message}\n{d}"))) }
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

    fn spec(name: &str) -> NetworkSpec {
        NetworkSpec { name: name.into(), ..Default::default() }
    }

    fn label(key: &str, value: &str) -> EnvVar {
        EnvVar { key: key.into(), value: value.into() }
    }

    fn refusal(spec: &NetworkSpec, kind: EngineKind) -> String {
        match check(spec, kind) {
            Err(e) => e.to_string(),
            Ok(c) => panic!("{c:?} passed"),
        }
    }

    #[test]
    fn a_full_spec_becomes_the_engines_arguments_with_each_gateway_after_its_subnet() {
        let full = NetworkSpec {
            subnet: Some(" 172.22.0.0/24 ".into()),
            gateway: Some("172.22.0.1".into()),
            ip_range: Some("172.22.0.128/25".into()),
            ipv6: true,
            ipv6_subnet: Some("fd12:3456:789a::/64".into()),
            internal: true,
            labels: vec![label("com.example.team", "payments"), label("app.kubernetes.io/name", "")],
            ..spec("backend")
        };
        let checked = check(&full, EngineKind::Docker).unwrap();
        assert_eq!(
            args_create(EngineKind::Docker, &checked),
            [
                "network",
                "create",
                "--subnet",
                "172.22.0.0/24",
                "--gateway",
                "172.22.0.1",
                "--ip-range",
                "172.22.0.128/25",
                "--ipv6",
                "--subnet",
                "fd12:3456:789a::/64",
                "--internal",
                "--label",
                "com.example.team=payments",
                "--label",
                "app.kubernetes.io/name=",
                "backend"
            ]
        );
        assert_eq!(args_create(EngineKind::Wslc, &check(&spec("plain"), EngineKind::Wslc).unwrap()), ["network", "create", "plain"]);
    }

    #[test]
    fn podman_alone_sets_dns_servers_per_network() {
        let with_dns = NetworkSpec { dns: vec!["1.1.1.1".into(), " 2606:4700:4700::1111 ".into(), "".into()], ..spec("lookups") };
        let checked = check(&with_dns, EngineKind::Podman).unwrap();
        assert_eq!(args_create(EngineKind::Podman, &checked), ["network", "create", "--dns", "1.1.1.1", "--dns", "2606:4700:4700::1111", "lookups"]);
        for kind in [EngineKind::Docker, EngineKind::Wslc, EngineKind::Apple] {
            assert!(refusal(&with_dns, kind).contains("for each container rather than each network"), "{kind:?}");
        }
        let four = NetworkSpec { dns: vec!["1.1.1.1".into(), "1.0.0.1".into(), "9.9.9.9".into(), "8.8.8.8".into()], ..spec("lookups") };
        assert_eq!(refusal(&four, EngineKind::Podman), "Containers use at most 3 DNS servers.");
        let name = NetworkSpec { dns: vec!["dns.example".into()], ..spec("lookups") };
        assert_eq!(refusal(&name, EngineKind::Podman), "dns.example isn't an IP address. DNS servers are addresses, like 1.1.1.1.");
    }

    #[test]
    fn wsl_containers_takes_one_subnet_and_bridge_networks_only() {
        let dual = NetworkSpec { subnet: Some("10.231.7.0/24".into()), ipv6: true, ipv6_subnet: Some("fd00:231:7::/64".into()), ..spec("dual") };
        assert!(refusal(&dual, EngineKind::Wslc).starts_with("WSL Containers takes one subnet per network"));
        assert!(check(&dual, EngineKind::Docker).is_ok() && check(&dual, EngineKind::Podman).is_ok());
        let v6_only = NetworkSpec { ipv6: true, ipv6_subnet: Some("fd00:231:7::/64".into()), ..spec("v6") };
        assert_eq!(
            args_create(EngineKind::Wslc, &check(&v6_only, EngineKind::Wslc).unwrap()),
            ["network", "create", "--ipv6", "--subnet", "fd00:231:7::/64", "v6"]
        );
        let no_v6_subnet = NetworkSpec { ipv6: true, ..spec("v6") };
        assert!(refusal(&no_v6_subnet, EngineKind::Wslc).starts_with("WSL Containers needs an IPv6 subnet"));
        assert!(check(&no_v6_subnet, EngineKind::Docker).is_ok(), "Docker Engine picks one");
        for driver in [Driver::Macvlan, Driver::Ipvlan, Driver::Overlay] {
            assert_eq!(refusal(&NetworkSpec { driver, ..spec("lan") }, EngineKind::Wslc), "WSL Containers makes bridge networks only.");
        }
    }

    #[test]
    fn each_engine_says_which_drivers_and_options_it_has() {
        let support = |kind: EngineKind, feature: &str| create_support(kind).into_iter().find(|c| c.feature == feature).map(|c| c.support).unwrap();
        let available = |kind: EngineKind, feature: &str| matches!(support(kind, feature), Support::Available);
        // macvlan and ipvlan need the engine on this computer's own network, which only Linux has.
        for kind in [EngineKind::Docker, EngineKind::Podman] {
            assert_eq!(available(kind, MACVLAN), cfg!(target_os = "linux"), "{kind:?}");
            assert_eq!(available(kind, IPVLAN), cfg!(target_os = "linux"), "{kind:?}");
        }
        assert!(available(EngineKind::Docker, OVERLAY) && available(EngineKind::Docker, ATTACHABLE) && available(EngineKind::Podman, DNS));
        for kind in [EngineKind::Wslc, EngineKind::Podman, EngineKind::Apple] {
            assert!(!available(kind, OVERLAY) && !available(kind, ATTACHABLE), "{kind:?}");
        }
        assert!(!available(EngineKind::Apple, GATEWAY) && !available(EngineKind::Apple, IPV4_ONLY) && !available(EngineKind::Wslc, DUAL_STACK));
        let gateway = NetworkSpec { subnet: Some("10.5.0.0/24".into()), gateway: Some("10.5.0.1".into()), ..spec("routed") };
        assert!(refusal(&gateway, EngineKind::Apple).starts_with("Apple's containers choose the gateway"));
        // Apple's containers give a network IPv6 whatever's asked, so leaving it off isn't refused.
        assert!(check(&spec("plain"), EngineKind::Apple).is_ok());
    }

    #[test]
    fn fields_that_cant_work_say_what_to_use_instead() {
        let with = |f: fn(&mut NetworkSpec)| {
            let mut s = spec("backend");
            f(&mut s);
            refusal(&s, EngineKind::Docker)
        };
        assert_eq!(with(|s| s.subnet = Some("10.231.9.5/24".into())), "A subnet starts at its first address: use 10.231.9.0/24.");
        assert_eq!(with(|s| s.subnet = Some("10.231.9.0".into())), "Enter the subnet as an address and a prefix length, like 172.20.0.0/24.");
        assert_eq!(with(|s| s.subnet = Some("fd00::/64".into())), "That's an IPv6 subnet. Turn on IPv6 and enter it as the IPv6 subnet.");
        assert_eq!(with(|s| s.subnet = Some("10.0.0.0/31".into())), "Use a subnet from /8 to /30. A /24 has room for 253 containers.");
        assert_eq!(with(|s| s.gateway = Some("10.5.0.1".into())), "Set a subnet first: the gateway is an address inside it.");
        let in_subnet = |gateway: &'static str| {
            refusal(&NetworkSpec { subnet: Some("10.5.0.0/24".into()), gateway: Some(gateway.into()), ..spec("backend") }, EngineKind::Docker)
        };
        assert_eq!(in_subnet("10.6.0.1"), "The gateway has to be inside 10.5.0.0/24.");
        assert_eq!(in_subnet("10.5.0.0"), "10.5.0.0 is the subnet's own address. Use one after it, like 10.5.0.1.");
        assert_eq!(in_subnet("10.5.0.255"), "10.5.0.255 is the subnet's broadcast address. Use one before it.");
        assert_eq!(in_subnet("fd00::1"), "Enter the gateway as an IPv4 address, like 172.20.0.1.");
        let range =
            |r: &'static str| refusal(&NetworkSpec { subnet: Some("10.5.0.0/24".into()), ip_range: Some(r.into()), ..spec("backend") }, EngineKind::Docker);
        assert_eq!(range("10.5.1.0/25"), "The IP range has to be inside 10.5.0.0/24.");
        assert_eq!(range("10.5.0.130/25"), "An IP range starts at its first address: use 10.5.0.128/25.");
        assert_eq!(with(|s| s.ipv6_subnet = Some("fd00::/64".into())), "Turn on IPv6 to give the network an IPv6 subnet.");
        assert_eq!(
            with(|s| {
                s.ipv6 = true;
                s.ipv6_subnet = Some("fd00::1/64".into());
            }),
            "An IPv6 subnet starts at its first address: use fd00::/64."
        );
        assert_eq!(
            with(|s| {
                s.ipv6 = true;
                s.ipv6_subnet = Some("10.0.0.0/24".into());
            }),
            "That's an IPv4 subnet. Enter it as the subnet."
        );
        assert_eq!(with(|s| s.attachable = true), "Only overlay networks take Attachable: containers join the other kinds without it.");
        assert_eq!(with(|s| s.parent = Some("eth0".into())), "Only macvlan and ipvlan networks have a parent interface.");
        assert_eq!(with(|s| s.name = "-x".into()), "A network name can't start with a hyphen.");
        assert_eq!(with(|s| s.name = "web app".into()), "Network names start with a letter or number, then use letters, numbers, _ . or - only.");
        assert_eq!(with(|s| s.labels = vec![label("", "x")]), "Give every label a name.");
        assert_eq!(
            with(|s| s.labels = vec![label("--team", "x")]),
            "--team can't be a label name. Label names use letters, numbers, . _ / and -, starting with a letter or number."
        );
        assert_eq!(with(|s| s.labels = vec![label("team", "a\nb")]), "team's value has to be one line of up to 1,024 characters.");
        assert_eq!(with(|s| s.labels = vec![label("team", "a"), label("team", "b")]), "team is there twice. Give each label a name of its own.");
    }

    #[test]
    fn overlay_networks_can_be_attachable_and_lan_networks_take_a_parent() {
        let overlay = NetworkSpec { driver: Driver::Overlay, attachable: true, ..spec("mesh") };
        assert_eq!(
            args_create(EngineKind::Docker, &check(&overlay, EngineKind::Docker).unwrap()),
            ["network", "create", "--driver", "overlay", "--attachable", "mesh"]
        );
        let lan = NetworkSpec {
            driver: Driver::Macvlan,
            subnet: Some("192.168.1.0/24".into()),
            gateway: Some("192.168.1.1".into()),
            ip_range: Some("192.168.1.224/27".into()),
            parent: Some("eth0".into()),
            ..spec("lan")
        };
        match check(&lan, EngineKind::Docker) {
            Ok(checked) => assert_eq!(
                args_create(EngineKind::Docker, &checked),
                [
                    "network",
                    "create",
                    "--driver",
                    "macvlan",
                    "--subnet",
                    "192.168.1.0/24",
                    "--gateway",
                    "192.168.1.1",
                    "--ip-range",
                    "192.168.1.224/27",
                    "-o",
                    "parent=eth0",
                    "lan"
                ]
            ),
            Err(e) => assert!(!cfg!(target_os = "linux") && e.to_string().contains("runs in a VM"), "{e}"),
        }
        let bad_parent = NetworkSpec { driver: Driver::Macvlan, parent: Some("eth0;reboot".into()), ..spec("lan") };
        if cfg!(target_os = "linux") {
            assert_eq!(refusal(&bad_parent, EngineKind::Docker), "Interface names are up to 15 letters, numbers, _ . or -, like eth0.");
        }
    }

    #[test]
    fn engine_refusals_are_said_plainly_with_the_engines_words_kept() {
        let checked = check(&NetworkSpec { subnet: Some("172.22.0.0/24".into()), parent: None, ..spec("backend") }, EngineKind::Docker).unwrap();
        let command = |message: &str| EngineError::Command { message: message.into(), detail: None };
        let said = |message: &str, kind| explain(command(message), kind, &checked);
        let overlap = said("Error response from daemon: invalid pool request: Pool overlaps with other one on this address space", EngineKind::Docker);
        assert_eq!(overlap.to_string(), "Another network already uses addresses in 172.22.0.0/24. Suggest a Free Subnet finds one nothing uses.");
        assert_eq!(overlap.detail(), Some("Error response from daemon: invalid pool request: Pool overlaps with other one on this address space"));
        assert_eq!(said("Error: subnet 172.22.0.0/24 is already used on the host or by another config", EngineKind::Podman).to_string(), overlap.to_string());
        assert_eq!(
            said("could not find an available, non-overlapping IPv6 address pool among the defaults to assign to the network", EngineKind::Wslc).to_string(),
            "WSL Containers found no IPv6 subnet to give this network. Enter one, or use Suggest under IPv6."
        );
        assert_eq!(
            said("Error response from daemon: network with name backend already exists", EngineKind::Docker).to_string(),
            "There's already a network named backend."
        );
        assert_eq!(
            said("Error: network name backend already used: network already exists", EngineKind::Podman).to_string(),
            "There's already a network named backend."
        );
        assert!(said("Error response from daemon: This node is not a swarm manager.", EngineKind::Docker).to_string().contains("docker swarm init"));
        assert_eq!(said("something else entirely", EngineKind::Docker).to_string(), "something else entirely");
        assert!(matches!(explain(EngineError::Timeout(120), EngineKind::Docker, &checked), EngineError::Timeout(120)));
    }

    /// `wslc network inspect bridge` from WSL Containers 3.1.0, a dual-stack network from Docker
    /// Engine 29.10.2, and `podman network ls --format json`.
    #[test]
    fn subnets_come_from_either_inspect_shape() {
        let docker = r#"[{"Name":"bridge","IPAM":{"Driver":"default","Options":{},"Config":[{"Gateway":"172.17.0.1","Subnet":"172.17.0.0/16"}]}},
            {"Name":"dual","IPAM":{"Config":[{"Subnet":"10.231.7.0/24","IPRange":"10.231.7.128/25","Gateway":"10.231.7.1"},{"Subnet":"fd00:231:7::/64","Gateway":"fd00:231:7::1"}]}},
            {"Name":"host","IPAM":{"Config":null}}]"#;
        let podman = r#"[{"name":"podman","id":"2f25","driver":"bridge","subnets":[{"subnet":"10.88.0.0/16","gateway":"10.88.0.1"}],"ipv6_enabled":false},
            {"name":"lan","driver":"macvlan","subnets":[{"subnet":"192.168.1.0/24","gateway":"192.168.1.1","lease_range":{"start_ip":"192.168.1.224"}}]}]"#;
        let shown = |out: &str| subnets_of(out).iter().map(|s| format!("{} {}", s.network, s.block)).collect::<Vec<_>>();
        assert_eq!(shown(docker), ["bridge 172.17.0.0/16", "dual 10.231.7.0/24", "dual fd00:231:7::/64"]);
        assert_eq!(shown(podman), ["podman 10.88.0.0/16", "lan 192.168.1.0/24"]);
        assert!(subnets_of("").is_empty() && subnets_of("not json").is_empty());
    }
}
