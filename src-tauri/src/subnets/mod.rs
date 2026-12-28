//! The address space new networks come from: the subnets the active engine's networks and this
//! computer's routes already use (`network_space`), and Suggest a Free Subnet, the first private
//! block of a size that none of them touch (`network_suggest_subnet`).
//!
//! - `cidr`: blocks of either IP family, overlap, and the search for a free one.
//! - `routes`: this computer's routes, VPNs included, read from the OS.
//!
//! The create dialog reads the space once when it opens, so Suggest answers from what it read
//! (under a millisecond of work) unless that's more than a minute old. Creating a network forgets
//! it, since the new network's subnet is now taken.

pub mod cidr;
pub mod routes;

#[cfg(test)]
mod live;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::State;

use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
        networks::{NetworkSpec, NetworkSubnet},
    },
    locks::LockExt,
    state::AppState,
};
use cidr::{Block, Family, Pool};
use routes::Route;

/// Where Suggest a Free Subnet looks for IPv4 blocks, in order: first past the blocks Docker's
/// first networks, home routers and many company networks use (172.16 to 172.19, 192.168.0 to
/// 192.168.99, 10.0 to 10.99), then those, then each private range whole, for a block too big for
/// any one part.
pub const POOLS_V4: [Pool; 9] = [
    Pool::v4([172, 20, 0, 0], [172, 31, 255, 255]),
    Pool::v4([192, 168, 100, 0], [192, 168, 255, 255]),
    Pool::v4([10, 100, 0, 0], [10, 255, 255, 255]),
    Pool::v4([172, 16, 0, 0], [172, 19, 255, 255]),
    Pool::v4([192, 168, 0, 0], [192, 168, 99, 255]),
    Pool::v4([10, 0, 0, 0], [10, 99, 255, 255]),
    Pool::v4([172, 16, 0, 0], [172, 31, 255, 255]),
    Pool::v4([192, 168, 0, 0], [192, 168, 255, 255]),
    Pool::v4([10, 0, 0, 0], [10, 255, 255, 255]),
];

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Network,
    Route,
}

/// A subnet something here already uses.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Used {
    pub prefix: String,
    pub family: Family,
    pub source: Source,
    /// The network's name, or the interface the route goes through.
    pub name: String,
    /// The route's next hop, when it isn't on the interface's own network.
    pub gateway: Option<String>,
    /// The VPN the route goes through, by product when Quayside knows it.
    pub vpn: Option<String>,
    #[serde(skip)]
    pub block: Block,
}

/// An interface a macvlan or ipvlan network can sit on (`routes::Interface`, for the window).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostInterface {
    pub name: String,
    pub subnet: String,
    pub address: Option<String>,
    pub gateway: Option<String>,
    /// This computer's default route goes out through it.
    pub default: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub engine: EngineKind,
    pub used: Vec<Used>,
    pub interfaces: Vec<HostInterface>,
    /// How many of the engine's networks have a subnet.
    pub networks: usize,
    /// How many routes a new network should stay clear of.
    pub routes: usize,
    /// Why the engine's networks couldn't be read, when they couldn't.
    pub networks_problem: Option<String>,
    /// Why this computer's routes couldn't be read, when they couldn't.
    pub routes_problem: Option<String>,
    /// How long reading took, in milliseconds.
    pub ms: f64,
    /// When it was read, in milliseconds since 1970.
    pub read_ms: u64,
}

impl Space {
    fn blocks(&self, family: Family) -> Vec<Block> {
        self.used.iter().filter(|u| u.family == family).map(|u| u.block).collect()
    }

    /// The VPNs whose routes reach into the private ranges, each once.
    fn vpns(&self, family: Family) -> Vec<String> {
        let mut vpns: Vec<String> = self.used.iter().filter(|u| u.family == family && u.block.is_private()).filter_map(|u| u.vpn.clone()).collect();
        vpns.sort();
        vpns.dedup();
        vpns
    }
}

/// The space from what was read: every network's subnets, then the routes worth avoiding that
/// aren't one of those networks already (a native engine's bridges are routes too).
pub fn build(engine: EngineKind, subnets: Result<Vec<NetworkSubnet>, String>, routes: Result<Vec<Route>, String>) -> Space {
    let (subnets, networks_problem) = match subnets {
        Ok(s) => (s, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let (routes, routes_problem) = match routes {
        Ok(r) => (r, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let mut used: Vec<Used> = subnets
        .iter()
        .map(|s| Used {
            prefix: s.block.to_string(),
            family: s.block.family,
            source: Source::Network,
            name: s.network.clone(),
            gateway: None,
            vpn: None,
            block: s.block,
        })
        .collect();
    let avoid = routes::avoidable(&routes);
    let route_count = avoid.len();
    for r in avoid {
        if subnets.iter().any(|s| s.block == r.block) {
            continue;
        }
        used.push(Used {
            prefix: r.block.to_string(),
            family: r.block.family,
            source: Source::Route,
            name: r.interface,
            gateway: r.gateway.map(|g| g.to_string()),
            vpn: r.vpn,
            block: r.block,
        });
    }
    used.sort_by(|a, b| (a.block, a.source == Source::Route, &a.name).cmp(&(b.block, b.source == Source::Route, &b.name)));
    let interfaces = routes::interfaces(&routes)
        .into_iter()
        .map(|i| HostInterface {
            name: i.name,
            subnet: i.subnet.to_string(),
            address: i.address.map(|a| a.to_string()),
            gateway: i.gateway.map(|g| g.to_string()),
            default: i.default,
        })
        .collect();
    let networks = subnets.iter().map(|s| s.network.as_str()).collect::<std::collections::BTreeSet<_>>().len();
    Space { engine, networks, routes: route_count, used, interfaces, networks_problem, routes_problem, ms: 0.0, read_ms: 0 }
}

/// The last space read, for one engine (its kind and launcher prefix).
type Cached = (EngineKind, Vec<String>, Instant, Arc<Space>);
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// The space for `backend`, read again unless the last read is younger than `max_age`. Also says
/// whether it read now.
pub async fn space(backend: &Backend, max_age: Duration) -> (Arc<Space>, bool) {
    let cached = CACHE.lock_safe().clone();
    if let Some((kind, prefix, at, space)) = cached
        && kind == backend.kind
        && prefix == backend.prefix
        && at.elapsed() <= max_age
    {
        return (space, false);
    }
    let started = Instant::now();
    let (subnets, routes) = tokio::join!(backend.network_subnets(), routes::read());
    let mut space = build(backend.kind, subnets.map_err(|e| e.to_string()), routes);
    space.ms = started.elapsed().as_secs_f64() * 1000.0;
    space.read_ms = now_ms();
    let space = Arc::new(space);
    *CACHE.lock_safe() = Some((backend.kind, backend.prefix.clone(), Instant::now(), space.clone()));
    (space, true)
}

/// Forgets the last space read, after a network is created or removed.
pub fn forget() {
    *CACHE.lock_safe() = None;
}

/// Suggest a Free Subnet's answer.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub subnet: String,
    pub family: Family,
    /// The address engines make the gateway unless told otherwise.
    pub gateway: Option<String>,
    /// How many networks and routes it stayed clear of.
    pub networks: usize,
    pub routes: usize,
    /// The VPNs whose routes it stayed clear of.
    pub vpns: Vec<String>,
    /// How long the whole answer took, in milliseconds, reading included when `fresh`.
    pub ms: f64,
    /// Whether it read the networks and routes for this answer, rather than using what the dialog
    /// read when it opened.
    pub fresh: bool,
}

/// The default size, and the sizes Suggest picks between: a /24 (253 containers) for IPv4, a /64
/// for IPv6.
fn size(family: Family, len: Option<u8>) -> EngineResult<u8> {
    match (family, len) {
        (Family::Ipv4, None) => Ok(24),
        (Family::Ipv6, None) => Ok(64),
        (Family::Ipv4, Some(len)) if (8..=30).contains(&len) => Ok(len),
        (Family::Ipv6, Some(len)) if (48..=124).contains(&len) => Ok(len),
        (Family::Ipv4, Some(_)) => Err(EngineError::InvalidInput("Suggest picks a subnet from /8 to /30.".into())),
        (Family::Ipv6, Some(_)) => Err(EngineError::InvalidInput("Suggest picks an IPv6 subnet from /48 to /124.".into())),
    }
}

/// The first free block of `len` in `space`: IPv4 from [`POOLS_V4`], IPv6 from a random unique
/// local /48 (RFC 4193 picks its 40 bits at random, so two networks rarely collide).
pub fn suggest(space: &Space, family: Family, len: Option<u8>, mut random: impl FnMut() -> u64) -> EngineResult<Block> {
    let len = size(family, len)?;
    let used = space.blocks(family);
    let found = match family {
        Family::Ipv4 => cidr::first_free(&POOLS_V4, len, &used),
        Family::Ipv6 => (0..8).find_map(|_| cidr::first_free(&[Pool::of(cidr::unique_local(random()))], len, &used)),
    };
    found.ok_or_else(|| {
        EngineError::InvalidInput(match family {
            Family::Ipv4 => format!("No private /{len} is free here: networks and routes cover them all. Enter a subnet yourself."),
            Family::Ipv6 => "Every unique local IPv6 block Quayside tried is taken. Enter one yourself.".into(),
        })
    })
}

fn random() -> u64 {
    let mut bytes = [0u8; 8];
    // Without randomness the time still spreads networks apart.
    if getrandom::fill(&mut bytes).is_err() {
        return now_ms().wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    u64::from_le_bytes(bytes)
}

/// Suggest a Free Subnet against `backend`, reading the space when the last read is older than
/// `max_age`.
pub async fn suggest_for(backend: &Backend, family: Family, len: Option<u8>, max_age: Duration) -> EngineResult<Suggestion> {
    let started = Instant::now();
    let (space, fresh) = space(backend, max_age).await;
    let block = suggest(&space, family, len, random)?;
    Ok(Suggestion {
        subnet: block.to_string(),
        family,
        gateway: block.first_host().map(|g| g.to_string()),
        networks: space.networks,
        routes: space.routes,
        vpns: space.vpns(family),
        ms: started.elapsed().as_secs_f64() * 1000.0,
        fresh,
    })
}

/// What's in use on the active engine and this computer, for the create dialog. Read again when
/// the last read is more than 5 seconds old.
#[crate::telemetry::command]
pub async fn network_space(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Space> {
    let backend = state.backend_for(engine)?;
    let (space, _) = crate::telemetry::step("network.space", engine.display_name(), space(&backend, Duration::from_secs(5))).await;
    Ok((*space).clone())
}

/// Suggest a Free Subnet: a free `family` block of `prefix` (a /24, or a /64 for IPv6, when it's
/// not given), from what the dialog read when it opened, or read now when that's over a minute old.
#[crate::telemetry::command]
pub async fn network_suggest_subnet(state: State<'_, AppState>, engine: EngineKind, family: Family, prefix: Option<u8>) -> EngineResult<Suggestion> {
    let backend = state.backend_for(engine)?;
    crate::telemetry::work("network.suggest", engine.display_name(), suggest_for(&backend, family, prefix, Duration::from_secs(60))).await
}

/// Creates a network with the options the dialog set. Returns its ID.
#[crate::telemetry::command]
pub async fn network_create(state: State<'_, AppState>, engine: EngineKind, spec: NetworkSpec) -> EngineResult<String> {
    let result = state.backend_for(engine)?.create_network_with(&spec).await;
    if result.is_ok() {
        forget();
    }
    crate::telemetry::outcome(
        "network.created",
        format_args!("Create network {}", spec.name),
        &[
            ("network.driver", spec.driver.name().to_string()),
            ("network.subnet", spec.subnet.clone().unwrap_or_default()),
            ("quayside.engine", engine.display_name().into()),
        ],
        &result,
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subnets::cidr::parse;

    fn route(prefix: &str, interface: &str, vpn: Option<&str>) -> Route {
        Route { block: parse(prefix).unwrap(), gateway: None, interface: interface.into(), source: None, vpn: vpn.map(str::to_string) }
    }

    fn network(name: &str, prefix: &str) -> NetworkSubnet {
        NetworkSubnet { network: name.into(), block: parse(prefix).unwrap() }
    }

    /// A Windows PC with WSL Containers' networks, a WSL switch on 172.19.0.0/20, and a company VPN
    /// that routes all of 172.16.0.0/12 except what's on this PC.
    fn crowded() -> Space {
        build(
            EngineKind::Wslc,
            Ok(vec![network("bridge", "172.17.0.0/16"), network("shop_frontend", "172.20.0.0/16"), network("shop_backend", "172.21.0.0/16")]),
            Ok(vec![
                route("0.0.0.0/0", "Wi-Fi", None),
                route("172.19.0.0/20", "vEthernet (WSL (Hyper-V firewall))", None),
                route("172.22.0.0/15", "Ethernet 3", Some("GlobalProtect")),
                route("172.24.0.0/13", "Ethernet 3", Some("GlobalProtect")),
                route("192.168.1.0/24", "Wi-Fi", None),
                route("172.17.0.0/16", "vEthernet (WSL)", None),
            ]),
        )
    }

    #[test]
    fn the_space_lists_networks_then_routes_without_repeating_a_bridge() {
        let space = crowded();
        let shown: Vec<String> = space.used.iter().map(|u| format!("{} {:?} {}", u.prefix, u.source, u.name)).collect();
        assert_eq!(
            shown,
            [
                "172.17.0.0/16 Network bridge",
                "172.19.0.0/20 Route vEthernet (WSL (Hyper-V firewall))",
                "172.20.0.0/16 Network shop_frontend",
                "172.21.0.0/16 Network shop_backend",
                "172.22.0.0/15 Route Ethernet 3",
                "172.24.0.0/13 Route Ethernet 3",
                "192.168.1.0/24 Route Wi-Fi",
            ]
        );
        assert_eq!((space.networks, space.routes), (3, 5));
        assert_eq!(space.vpns(Family::Ipv4), ["GlobalProtect"]);
    }

    #[test]
    fn suggestions_skip_networks_routes_and_vpns() {
        let space = crowded();
        // 172.20 to 172.31 is taken by networks and the VPN, so the next pool's first block it is.
        assert_eq!(suggest(&space, Family::Ipv4, None, || 0).unwrap(), parse("192.168.100.0/24").unwrap());
        // A /16 can't start inside 192.168.100 to 192.168.255, so the 10.100 pool gives one.
        assert_eq!(suggest(&space, Family::Ipv4, Some(16), || 0).unwrap(), parse("10.100.0.0/16").unwrap());
        let empty = build(EngineKind::Docker, Ok(vec![]), Ok(vec![]));
        assert_eq!(suggest(&empty, Family::Ipv4, Some(20), || 0).unwrap(), parse("172.20.0.0/20").unwrap());
        assert_eq!(suggest(&empty, Family::Ipv4, Some(8), || 0).unwrap(), parse("10.0.0.0/8").unwrap(), "a block too big for any part takes a whole range");
        assert_eq!(suggest(&empty, Family::Ipv4, Some(31), || 0).unwrap_err().to_string(), "Suggest picks a subnet from /8 to /30.");
    }

    #[test]
    fn ipv6_suggestions_are_random_unique_local_blocks_clear_of_what_is_used() {
        let space = build(
            EngineKind::Docker,
            Ok(vec![network("dual", "fd12:3456:789a::/64")]),
            Ok(vec![route("fd7a:115c:a1e0::/48", "tailscale0", Some("Tailscale"))]),
        );
        let mut ids = [0x7a_115c_a1e0_u64, 0x12_3456_789a].into_iter();
        // The first random /48 is Tailscale's, so the next one is used, past the network in it.
        assert_eq!(suggest(&space, Family::Ipv6, None, || ids.next().unwrap()).unwrap(), parse("fd12:3456:789a:1::/64").unwrap());
        assert_eq!(suggest(&space, Family::Ipv6, Some(32), || 1).unwrap_err().to_string(), "Suggest picks an IPv6 subnet from /48 to /124.");
    }

    #[test]
    fn nothing_free_says_what_to_try() {
        let full = build(
            EngineKind::Docker,
            Ok(vec![]),
            Ok(vec![route("10.0.0.0/8", "tun0", Some("VPN")), route("172.16.0.0/12", "tun0", Some("VPN")), route("192.168.0.0/16", "tun0", Some("VPN"))]),
        );
        assert_eq!(
            suggest(&full, Family::Ipv4, None, || 0).unwrap_err().to_string(),
            "No private /24 is free here: networks and routes cover them all. Enter a subnet yourself."
        );
    }

    #[test]
    fn a_failed_read_still_leaves_the_other_half() {
        let space = build(EngineKind::Podman, Err("Podman's machine isn't running.".into()), Ok(vec![route("192.168.1.0/24", "en0", None)]));
        assert_eq!(space.networks_problem.as_deref(), Some("Podman's machine isn't running."));
        assert_eq!(space.used.len(), 1);
        assert_eq!(suggest(&space, Family::Ipv4, None, || 0).unwrap(), parse("172.20.0.0/24").unwrap());
    }

    /// The dialog reads the space when it opens; Suggest then answers from it without asking the
    /// engine again. Timed over the PC-sized space in `crowded`, as the median of 21 runs.
    #[test]
    fn suggesting_from_a_read_space_takes_well_under_a_millisecond() {
        let space = crowded();
        let mut times: Vec<Duration> = (0..21)
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(suggest(&space, Family::Ipv4, None, || 0).unwrap());
                started.elapsed()
            })
            .collect();
        times.sort();
        eprintln!("suggest from a read space: median {:?}", times[10]);
        assert!(times[10] < Duration::from_millis(1), "median {:?}", times[10]);
    }
}
