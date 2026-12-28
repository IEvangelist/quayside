//! This computer's routes, which a new network's subnet should stay clear of: a container network
//! that overlaps a route takes those addresses over, so containers (and, with a native engine, this
//! computer) can no longer reach what's behind them. VPNs add exactly these routes, often through
//! tables or interfaces the engine never sees, so they're read here, from the OS:
//!
//! - Windows: the IP Helper API (`GetIpForwardTable2`, with `GetIfTable2` naming each interface),
//!   so nothing runs and nothing needs administrator rights.
//! - Linux: `ip route show table all`, both families, so policy-routing VPNs (WireGuard's table
//!   51820, Tailscale's 52) count too.
//! - macOS: `netstat -rn`.

use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr},
};

use serde::Deserialize;

use super::cidr::{Block, Family, parse_lenient};

/// One route: where it leads, through which interface, and the VPN behind it, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub block: Block,
    pub gateway: Option<IpAddr>,
    pub interface: String,
    /// This computer's address on the route's network (`src` in Linux's table).
    pub source: Option<IpAddr>,
    /// The VPN the route goes through, by product when Quayside knows it, otherwise `VPN`.
    pub vpn: Option<String>,
}

const fn v4(a: u8, b: u8, c: u8, d: u8, len: u8) -> Block {
    Block { family: Family::Ipv4, start: u32::from_be_bytes([a, b, c, d]) as u128, len }
}

/// Addresses no network gets anyway, so their routes aren't worth avoiding or showing: "this"
/// network, loopback, link-local, multicast and above, and IPv6's loopback, link-local and
/// multicast.
const NEVER: [Block; 7] = [
    v4(0, 0, 0, 0, 8),
    v4(127, 0, 0, 0, 8),
    v4(169, 254, 0, 0, 16),
    v4(224, 0, 0, 0, 3),
    Block { family: Family::Ipv6, start: 1, len: 128 },
    Block { family: Family::Ipv6, start: 0xfe80 << 112, len: 10 },
    Block { family: Family::Ipv6, start: 0xff00 << 112, len: 8 },
];

/// Whether a new network should stay clear of `route`. Default routes, and the halves and quarters
/// full-tunnel VPNs install in their place (`0.0.0.0/1`, `128.0.0.0/1`, `2000::/3`), cover every
/// address, so avoiding them would leave nothing; anything from a /8 (IPv6: fc00::/7) down counts.
pub fn worth_avoiding(route: &Route) -> bool {
    let shortest = if route.block.family == Family::Ipv4 { 8 } else { 7 };
    route.block.len >= shortest && !NEVER.iter().any(|n| n.overlaps(route.block))
}

/// Routes worth avoiding, with what each interface's wider routes already cover dropped (Windows
/// lists every address and broadcast address of a network as routes of their own) and repeats
/// removed, ordered by address.
pub fn avoidable(routes: &[Route]) -> Vec<Route> {
    let kept: Vec<&Route> = routes.iter().filter(|r| worth_avoiding(r)).collect();
    let mut seen = BTreeSet::new();
    let mut out: Vec<Route> = kept
        .iter()
        .filter(|r| !kept.iter().any(|o| o.interface == r.interface && o.block != r.block && o.block.contains(r.block)))
        .filter(|r| seen.insert((r.block, r.interface.clone())))
        .map(|r| (*r).clone())
        .collect();
    out.sort_by(|a, b| (a.block, &a.interface).cmp(&(b.block, &b.interface)));
    out
}

/// A network interface a macvlan or ipvlan network can sit on: one with a directly connected IPv4
/// network that isn't a VPN or a bridge an engine or VM made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub subnet: Block,
    pub address: Option<IpAddr>,
    pub gateway: Option<IpAddr>,
    /// Whether this computer's default route goes out through it.
    pub default: bool,
}

/// Bridges and links that engines, VMs and Kubernetes make for themselves.
const VIRTUAL: [&str; 14] = ["lo", "docker", "br-", "veth", "virbr", "podman", "cni", "lxcbr", "lxdbr", "flannel", "cali", "kube", "vmnet", "bridge"];

pub fn interfaces(routes: &[Route]) -> Vec<Interface> {
    let mut out: Vec<Interface> = Vec::new();
    for r in routes {
        let virtual_link = VIRTUAL.iter().any(|p| r.interface.to_ascii_lowercase().starts_with(p));
        if r.block.family != Family::Ipv4
            || r.gateway.is_some()
            || !(8..=30).contains(&r.block.len)
            || r.vpn.is_some()
            || r.interface.is_empty()
            || virtual_link
            || !worth_avoiding(r)
        {
            continue;
        }
        if out.iter().any(|i| i.name == r.interface && i.subnet == r.block) {
            continue;
        }
        let gateway = routes
            .iter()
            .find(|d| d.block.len == 0 && d.block.family == Family::Ipv4 && d.interface == r.interface && d.gateway.is_some_and(|g| r.block.holds(g)));
        out.push(Interface {
            name: r.interface.clone(),
            subnet: r.block,
            address: r.source,
            gateway: gateway.and_then(|d| d.gateway),
            default: gateway.is_some(),
        });
    }
    out.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| a.name.cmp(&b.name)));
    out
}

/// VPN products by what their interfaces are called or say they are, lowercase.
const PRODUCTS: [(&str, &str); 34] = [
    ("anyconnect", "Cisco AnyConnect"),
    ("cisco secure client", "Cisco Secure Client"),
    ("cscotun", "Cisco AnyConnect"),
    ("globalprotect", "GlobalProtect"),
    ("pangp", "GlobalProtect"),
    ("gpd", "GlobalProtect"),
    ("forti", "FortiClient"),
    ("wireguard", "WireGuard"),
    ("tailscale", "Tailscale"),
    ("zerotier", "ZeroTier"),
    ("zt", "ZeroTier"),
    ("openvpn", "OpenVPN"),
    ("tap-windows", "OpenVPN"),
    ("nordlynx", "NordVPN"),
    ("nordvpn", "NordVPN"),
    ("proton", "Proton VPN"),
    ("mullvad", "Mullvad"),
    ("zscaler", "Zscaler"),
    ("cloudflare warp", "Cloudflare WARP"),
    ("warp", "Cloudflare WARP"),
    ("netskope", "Netskope"),
    ("pulse secure", "Pulse Secure"),
    ("ivanti", "Ivanti Secure Access"),
    ("juniper", "Juniper"),
    ("check point", "Check Point"),
    ("sonicwall", "SonicWall"),
    ("watchguard", "WatchGuard"),
    ("netbird", "NetBird"),
    ("nebula", "Nebula"),
    ("hamachi", "Hamachi"),
    ("expressvpn", "ExpressVPN"),
    ("surfshark", "Surfshark"),
    ("windscribe", "Windscribe"),
    ("wg", "WireGuard"),
];

/// Interface names (Linux and macOS) that are tunnels, whatever made them.
const TUNNELS: [&str; 6] = ["tun", "tap", "utun", "ppp", "ipsec", "vti"];

/// IPv6 transition tunnels Windows makes for itself, which aren't VPNs.
const TRANSITION: [&str; 4] = ["teredo", "6to4", "isatap", "ip-https"];

/// The VPN behind an interface: its product when the name or description says, or `VPN` for a
/// tunnel Quayside can't name. Windows passes the interface's description and type (23 is PPP,
/// 131 a tunnel).
pub fn vpn_of(name: &str, description: &str, if_type: Option<u32>) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let description = description.to_ascii_lowercase();
    if TRANSITION.iter().any(|t| description.contains(t) || name.contains(t)) {
        return None;
    }
    // Short names only match at the start of an interface's name (wg0, zt5u4y, gpd0), never
    // inside a description.
    let product = PRODUCTS
        .iter()
        .find(|(key, _)| if key.len() <= 4 { name.starts_with(key) && !name.contains(' ') } else { name.contains(key) || description.contains(key) });
    if let Some((_, product)) = product {
        return Some((*product).to_string());
    }
    let tunnel = (TUNNELS.iter().any(|t| name.starts_with(t)) && !name.contains(' ')) || matches!(if_type, Some(23 | 131));
    (tunnel || description.contains("vpn") || name.contains("vpn")).then(|| "VPN".to_string())
}

/// The word after `key` in a line of `ip route`: `via 10.0.0.1`, `dev wg0`, `src 10.0.0.2`.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn word_after<'a>(words: &[&'a str], key: &str) -> Option<&'a str> {
    let at = words.iter().position(|w| *w == key)?;
    let next = words.get(at + 1)?;
    // `via inet6 fe80::1` names the next hop's family first.
    if matches!(*next, "inet" | "inet6") { words.get(at + 2).copied() } else { Some(*next) }
}

/// `ip route show table all` (`ip -4` or `ip -6`, so `default` has a family). Only unicast routes
/// count: local, broadcast, multicast, throw and the like don't take addresses.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
pub fn parse_ip_route(text: &str, family: Family) -> Vec<Route> {
    const TYPES: [&str; 10] = ["unicast", "local", "broadcast", "multicast", "throw", "unreachable", "prohibit", "blackhole", "nat", "anycast"];
    let mut out: Vec<Route> = Vec::new();
    let mut multipath = false;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        // A multipath route continues on indented `nexthop` lines; the first names its interface.
        if line.starts_with(char::is_whitespace) {
            if let (true, Some(last)) = (multipath, out.last_mut())
                && last.interface.is_empty()
                && let Some(dev) = word_after(&words, "dev")
            {
                last.interface = dev.to_string();
                last.gateway = word_after(&words, "via").and_then(parse_lenient).map(|g| g.first());
                last.vpn = vpn_of(dev, "", None);
            }
            continue;
        }
        multipath = false;
        let Some(&first) = words.first() else { continue };
        let (kind, rest) = if TYPES.contains(&first) { (first, &words[1..]) } else { ("unicast", &words[..]) };
        if kind != "unicast" {
            continue;
        }
        let Some(&prefix) = rest.first() else { continue };
        let block = if prefix == "default" {
            Block { family, start: 0, len: 0 }
        } else {
            match parse_lenient(prefix) {
                Some(b) if b.family == family => b,
                _ => continue,
            }
        };
        let interface = word_after(rest, "dev").unwrap_or_default().to_string();
        multipath = interface.is_empty();
        out.push(Route {
            block,
            gateway: word_after(rest, "via").and_then(parse_lenient).map(|g| g.first()),
            vpn: vpn_of(&interface, "", None),
            interface,
            source: word_after(rest, "src").and_then(|s| s.parse().ok()),
        });
    }
    out
}

/// macOS writes IPv4 destinations short: `10.8` is 10.8.0.0/16, `192.168.1` a /24, and
/// `10.8.0/24` pads to 10.8.0.0/24.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn netstat_destination(text: &str) -> Option<Block> {
    if text == "default" {
        return None;
    }
    if text.contains(':') {
        return parse_lenient(text);
    }
    let (addr, len) = match text.split_once('/') {
        Some((a, l)) => (a, Some(l.parse::<u8>().ok()?)),
        None => (text, None),
    };
    let octets: Vec<u8> = addr.split('.').map(|o| o.parse().ok()).collect::<Option<Vec<u8>>>()?;
    if octets.is_empty() || octets.len() > 4 {
        return None;
    }
    let mut full = [0u8; 4];
    full[..octets.len()].copy_from_slice(&octets);
    let len = len.unwrap_or(8 * octets.len() as u8);
    (len <= 32).then(|| Block::around(IpAddr::V4(Ipv4Addr::from(full)), len))
}

/// `netstat -rn` on macOS: an Internet section and an Internet6 one, each with its own header.
/// Cloned host entries (flag `W`: the ARP and neighbor cache) aren't routes anyone added.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_netstat(text: &str) -> Vec<Route> {
    let mut out = Vec::new();
    let mut family = None;
    let mut columns: Vec<&str> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.first().copied() {
            None => continue,
            Some("Internet:") => {
                family = Some(Family::Ipv4);
                continue;
            }
            Some("Internet6:") => {
                family = Some(Family::Ipv6);
                continue;
            }
            Some("Destination") => {
                columns = words;
                continue;
            }
            _ => {}
        }
        let (Some(family), false) = (family, columns.is_empty()) else { continue };
        let column = |name: &str| columns.iter().position(|c| *c == name).and_then(|i| words.get(i)).copied();
        let (Some(destination), Some(flags)) = (column("Destination"), column("Flags")) else { continue };
        if flags.contains('W') {
            continue;
        }
        let block = if destination == "default" { Some(Block { family, start: 0, len: 0 }) } else { netstat_destination(destination) };
        let Some(block) = block.filter(|b| b.family == family) else { continue };
        let interface = column("Netif").unwrap_or_default().to_string();
        out.push(Route {
            block,
            gateway: column("Gateway").and_then(|g| g.split('%').next()).and_then(|g| g.parse().ok()).filter(|g: &IpAddr| !g.is_unspecified()),
            vpn: vpn_of(&interface, "", None),
            interface,
            source: None,
        });
    }
    out
}

/// One row of Windows' route table, as `GetIpForwardTable2` gives it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WinRow {
    pub prefix: String,
    pub next_hop: String,
    pub interface: u32,
}

/// One of Windows' network interfaces, as `GetIfTable2` gives it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WinInterface {
    pub index: u32,
    pub alias: String,
    pub description: String,
    /// `IF_TYPE_*`: 6 is Ethernet, 23 PPP, 24 loopback, 53 a virtual adapter, 71 Wi-Fi, 131 a tunnel.
    pub if_type: u32,
}

/// Windows' rows as routes, each named by its interface's alias.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn from_windows(rows: &[WinRow], interfaces: &[WinInterface]) -> Vec<Route> {
    rows.iter()
        .filter_map(|row| {
            let block = parse_lenient(&row.prefix)?;
            let interface = interfaces.iter().find(|i| i.index == row.interface);
            let (alias, description, if_type) = interface.map_or(("", "", None), |i| (i.alias.as_str(), i.description.as_str(), Some(i.if_type)));
            Some(Route {
                block,
                gateway: parse_lenient(&row.next_hop).map(|g| g.first()).filter(|g| !g.is_unspecified()),
                interface: if alias.is_empty() { format!("Interface {}", row.interface) } else { alias.to_string() },
                source: None,
                vpn: vpn_of(alias, description, if_type),
            })
        })
        .collect()
}

/// Every route on this computer, IPv4 and IPv6.
pub async fn read() -> Result<Vec<Route>, String> {
    read_here().await
}

#[cfg(windows)]
async fn read_here() -> Result<Vec<Route>, String> {
    let read = tokio::task::spawn_blocking(windows::read).await.map_err(|e| e.to_string())?;
    let (rows, interfaces) = read.map_err(|e| format!("Windows didn't list its routes: {e}"))?;
    Ok(from_windows(&rows, &interfaces))
}

#[cfg(target_os = "macos")]
async fn read_here() -> Result<Vec<Route>, String> {
    use crate::engine::cli;
    let netstat = cli::find_executable("netstat", &["/usr/sbin/netstat"]).ok_or("netstat isn't on this Mac, so Quayside can't read its routes.")?;
    let out = cli::capture(&netstat, &crate::engine::strings(&["-rn"]), std::time::Duration::from_secs(5)).await.map_err(|e| e.to_string())?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout).to_string());
    }
    Ok(parse_netstat(&out.stdout))
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn read_here() -> Result<Vec<Route>, String> {
    use crate::engine::cli;
    let ip = cli::find_executable("ip", &["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip", "/bin/ip"])
        .ok_or("ip (from iproute2) isn't installed, so Quayside can't read this computer's routes.")?;
    let table = |family: &'static str| {
        let ip = ip.clone();
        async move { cli::capture(&ip, &crate::engine::strings(&[family, "route", "show", "table", "all"]), std::time::Duration::from_secs(5)).await }
    };
    let (v4, v6) = tokio::join!(table("-4"), table("-6"));
    let v4 = v4.map_err(|e| e.to_string())?;
    if !v4.success {
        return Err(cli::command_error(&v4.stderr, &v4.stdout).to_string());
    }
    let mut routes = parse_ip_route(&v4.stdout, Family::Ipv4);
    // A kernel without IPv6 still has IPv4 routes worth reading.
    if let Ok(v6) = v6.as_ref().map(|o| &o.stdout) {
        routes.extend(parse_ip_route(v6, Family::Ipv6));
    }
    Ok(routes)
}

#[cfg(windows)]
mod windows {
    use std::{
        io,
        net::{IpAddr, Ipv4Addr, Ipv6Addr},
        ptr,
    };

    use windows_sys::Win32::{
        Foundation::NO_ERROR,
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, GetIpForwardTable2, MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2},
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_INET},
    };

    use super::{WinInterface, WinRow};

    /// Every IPv4 and IPv6 route, and the interfaces they go through.
    pub fn read() -> io::Result<(Vec<WinRow>, Vec<WinInterface>)> {
        let mut routes: *mut MIB_IPFORWARD_TABLE2 = ptr::null_mut();
        // SAFETY: on success the API points `routes` at a table it allocated, freed below.
        let code = unsafe { GetIpForwardTable2(AF_UNSPEC, &mut routes) };
        if code != NO_ERROR {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        // SAFETY: the table holds `NumEntries` rows from `Table` on, and stays allocated until the
        // FreeMibTable below; the rows are copied out before that.
        let rows: Vec<WinRow> = unsafe { entries::<MIB_IPFORWARD_ROW2>(ptr::addr_of!((*routes).Table).cast(), (*routes).NumEntries) }
            .iter()
            .filter_map(|row| {
                let prefix = sockaddr(&row.DestinationPrefix.Prefix)?;
                Some(WinRow {
                    prefix: format!("{prefix}/{}", row.DestinationPrefix.PrefixLength),
                    next_hop: sockaddr(&row.NextHop)?.to_string(),
                    interface: row.InterfaceIndex,
                })
            })
            .collect();
        // SAFETY: the table GetIpForwardTable2 allocated, freed once.
        unsafe { FreeMibTable(routes as *const core::ffi::c_void) };

        let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
        // SAFETY: as above, for the interface table.
        let code = unsafe { GetIfTable2(&mut table) };
        if code != NO_ERROR {
            // Routes without names still say where they lead.
            return Ok((rows, Vec::new()));
        }
        // SAFETY: as for the routes: `NumEntries` rows from `Table` on, copied before the free.
        let interfaces: Vec<WinInterface> = unsafe { entries::<MIB_IF_ROW2>(ptr::addr_of!((*table).Table).cast(), (*table).NumEntries) }
            .iter()
            .map(|i| WinInterface { index: i.InterfaceIndex, alias: text(&i.Alias), description: text(&i.Description), if_type: i.Type })
            .collect();
        // SAFETY: the table GetIfTable2 allocated, freed once.
        unsafe { FreeMibTable(table as *const core::ffi::c_void) };
        Ok((rows, interfaces))
    }

    /// `count` rows starting at `first`.
    ///
    /// # Safety
    /// `first` must point at `count` initialized rows that outlive the returned slice.
    unsafe fn entries<'a, R>(first: *const R, count: u32) -> &'a [R] {
        if first.is_null() || count == 0 {
            return &[];
        }
        // SAFETY: the caller's promise.
        unsafe { std::slice::from_raw_parts(first, count as usize) }
    }

    fn sockaddr(addr: &SOCKADDR_INET) -> Option<IpAddr> {
        // SAFETY: `si_family` overlays both members' family field, and says which one is set.
        unsafe {
            match addr.si_family {
                AF_INET => Some(IpAddr::V4(Ipv4Addr::from(addr.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()))),
                AF_INET6 => Some(IpAddr::V6(Ipv6Addr::from(addr.Ipv6.sin6_addr.u.Byte))),
                _ => None,
            }
        }
    }

    fn text(wide: &[u16]) -> String {
        let len = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subnets::cidr::parse;

    /// `ip -4 route show table all` and `ip -6 route show table all` on a Linux laptop with Docker,
    /// WireGuard (table 51820) and Tailscale (table 52); `netstat -rn` on a Mac with Apple's
    /// containers, a WireGuard tunnel and Tailscale; and Windows' route and interface tables, as
    /// `GetIpForwardTable2` and `GetIfTable2` give them, on a PC with WSL, Hyper-V, GlobalProtect
    /// and Tailscale.
    const IP4: &str = include_str!("../../tests/fixtures/routes/ip-route-4.txt");
    const IP6: &str = include_str!("../../tests/fixtures/routes/ip-route-6.txt");
    const NETSTAT: &str = include_str!("../../tests/fixtures/routes/netstat-rn.txt");
    const WINDOWS: &str = include_str!("../../tests/fixtures/routes/windows.json");

    #[derive(Deserialize)]
    struct WindowsFixture {
        routes: Vec<WinRow>,
        interfaces: Vec<WinInterface>,
    }

    fn windows() -> Vec<Route> {
        let fixture: WindowsFixture = serde_json::from_str(WINDOWS).unwrap();
        from_windows(&fixture.routes, &fixture.interfaces)
    }

    /// What `avoidable` keeps, as `prefix interface (vpn)` lines.
    fn shown(routes: &[Route]) -> Vec<String> {
        avoidable(routes).iter().map(|r| format!("{} {}{}", r.block, r.interface, r.vpn.as_deref().map(|v| format!(" ({v})")).unwrap_or_default())).collect()
    }

    #[test]
    fn linux_routes_include_vpn_tables_and_skip_local_and_broadcast_entries() {
        let mut routes = parse_ip_route(IP4, Family::Ipv4);
        routes.extend(parse_ip_route(IP6, Family::Ipv6));
        assert_eq!(
            shown(&routes),
            [
                "10.8.0.0/24 wg0 (WireGuard)",
                "10.20.0.0/16 wg0 (WireGuard)",
                "10.30.0.0/16 wg0 (WireGuard)",
                "100.64.0.0/10 tailscale0 (Tailscale)",
                "172.17.0.0/16 docker0",
                "172.18.0.0/16 br-5e1f2a3b4c5d",
                "192.168.1.0/24 wlp2s0",
                "fd7a:115c:a1e0::/48 tailscale0 (Tailscale)",
                "fdaa:bbcc:ddee::/64 wlp2s0",
            ]
        );
        let default = routes.iter().find(|r| r.block.len == 0 && r.block.family == Family::Ipv4 && r.interface == "wlp2s0").unwrap();
        assert_eq!(default.gateway, Some("192.168.1.1".parse().unwrap()));
        let lan = routes.iter().find(|r| r.block == parse("192.168.1.0/24").unwrap()).unwrap();
        assert_eq!(lan.source, Some("192.168.1.20".parse().unwrap()));
    }

    #[test]
    fn linux_offers_the_lan_interface_as_a_parent_and_not_bridges_or_tunnels() {
        let routes = parse_ip_route(IP4, Family::Ipv4);
        assert_eq!(
            interfaces(&routes),
            [Interface {
                name: "wlp2s0".into(),
                subnet: parse("192.168.1.0/24").unwrap(),
                address: Some("192.168.1.20".parse().unwrap()),
                gateway: Some("192.168.1.1".parse().unwrap()),
                default: true,
            }]
        );
    }

    #[test]
    fn mac_routes_read_short_destinations_and_skip_cloned_hosts() {
        let routes = parse_netstat(NETSTAT);
        assert_eq!(
            shown(&routes),
            ["10.8.0.0/24 utun4 (VPN)", "100.64.0.0/10 utun5 (VPN)", "192.168.1.0/24 en0", "192.168.64.0/24 bridge100", "fd7a:115c:a1e0::/48 utun5 (VPN)",]
        );
        assert!(
            routes.iter().all(|r| r.block != parse("192.168.1.1/32").unwrap() || r.interface != "en0" || r.gateway.is_none()),
            "the router's ARP entry isn't a route"
        );
        let default = routes.iter().find(|r| r.block.len == 0 && r.block.family == Family::Ipv4).unwrap();
        assert_eq!((default.gateway, default.interface.as_str()), (Some("192.168.1.1".parse().unwrap()), "en0"));
        assert_eq!(netstat_destination("127"), Some(parse("127.0.0.0/8").unwrap()));
        assert_eq!(netstat_destination("169.254"), Some(parse("169.254.0.0/16").unwrap()));
        assert_eq!(netstat_destination("10.8.0/24"), Some(parse("10.8.0.0/24").unwrap()));
        assert_eq!(netstat_destination("link#14"), None);
    }

    #[test]
    fn windows_routes_name_their_interfaces_and_vpns() {
        assert_eq!(
            shown(&windows()),
            [
                "10.0.0.0/8 Ethernet 3 (GlobalProtect)",
                "100.64.0.0/10 Tailscale (Tailscale)",
                "172.19.0.0/20 vEthernet (WSL (Hyper-V firewall))",
                "172.21.32.0/20 vEthernet (Default Switch)",
                "192.168.1.0/24 Wi-Fi",
                "2001::/32 Teredo Tunneling Pseudo-Interface",
                "fd7a:115c:a1e0::/48 Tailscale (Tailscale)",
            ]
        );
    }

    #[test]
    fn vpns_are_named_by_product_or_by_being_tunnels() {
        assert_eq!(
            vpn_of("Ethernet 4", "Cisco AnyConnect Secure Mobility Client Virtual Miniport Adapter for Windows x64", Some(6)).as_deref(),
            Some("Cisco AnyConnect")
        );
        assert_eq!(vpn_of("Local Area Connection", "TAP-Windows Adapter V9", Some(6)).as_deref(), Some("OpenVPN"));
        assert_eq!(vpn_of("Company", "WAN Miniport (IKEv2)", Some(23)).as_deref(), Some("VPN"));
        assert_eq!(vpn_of("Teredo Tunneling Pseudo-Interface", "Teredo Tunneling Pseudo-Interface", Some(131)), None);
        assert_eq!(vpn_of("Wi-Fi", "Intel(R) Wi-Fi 6E AX211 160MHz", Some(71)), None);
        assert_eq!(vpn_of("vEthernet (WSL (Hyper-V firewall))", "Hyper-V Virtual Ethernet Adapter", Some(6)), None);
        assert_eq!(vpn_of("wg0", "", None).as_deref(), Some("WireGuard"));
        assert_eq!(vpn_of("cscotun0", "", None).as_deref(), Some("Cisco AnyConnect"));
        assert_eq!(vpn_of("tun0", "", None).as_deref(), Some("VPN"));
        assert_eq!(vpn_of("eth0", "", None), None);
        assert_eq!(vpn_of("wlp2s0", "", None), None);
        assert_eq!(vpn_of("ztabcdef12", "", None).as_deref(), Some("ZeroTier"));
    }

    #[test]
    fn defaults_and_full_tunnel_halves_are_never_avoided() {
        let route = |prefix: &str| Route { block: parse(prefix).unwrap(), gateway: None, interface: "tun0".into(), source: None, vpn: Some("VPN".into()) };
        for prefix in ["0.0.0.0/0", "0.0.0.0/1", "128.0.0.0/1", "::/0", "2000::/3", "127.0.0.0/8", "224.0.0.0/4", "255.255.255.255/32", "fe80::/64", "ff00::/8"]
        {
            assert!(!worth_avoiding(&route(prefix)), "{prefix}");
        }
        for prefix in ["10.0.0.0/8", "172.16.0.0/12", "100.64.0.0/10", "8.8.8.8/32", "fd00::/8"] {
            assert!(worth_avoiding(&route(prefix)), "{prefix}");
        }
    }

    /// Reads this computer's real routes: Windows' API, or `ip` and `netstat` on CI's Linux and
    /// macOS runners.
    #[tokio::test]
    async fn this_computer_has_routes() {
        let started = std::time::Instant::now();
        let routes = match read().await {
            Ok(routes) => routes,
            Err(e) if !cfg!(windows) => return eprintln!("skipped: {e}"),
            Err(e) => panic!("{e}"),
        };
        let took = started.elapsed().as_secs_f64() * 1e3;
        eprintln!("{} routes, {} worth avoiding, read in {took:.1} ms: {:?}", routes.len(), avoidable(&routes).len(), shown(&routes));
        assert!(!routes.is_empty());
        assert!(avoidable(&routes).iter().all(|r| r.block.len > 0 && !r.block.first().is_loopback()));
    }
}
