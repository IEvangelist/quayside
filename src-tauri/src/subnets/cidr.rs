//! Subnet math for creating networks: CIDR blocks of either IP family, whether two overlap, and the
//! first block of a size that nothing in use touches. Addresses are numbers (`u128`, IPv4 in the low
//! 32 bits), so a block is its first address and its prefix length.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Ipv4,
    Ipv6,
}

impl Family {
    pub fn bits(self) -> u8 {
        match self {
            Family::Ipv4 => 32,
            Family::Ipv6 => 128,
        }
    }

    pub fn of(addr: IpAddr) -> Family {
        if addr.is_ipv4() { Family::Ipv4 } else { Family::Ipv6 }
    }
}

/// The host part of a block of `len`: its size less one.
fn host_mask(family: Family, len: u8) -> u128 {
    let host = family.bits().saturating_sub(len);
    if host >= 128 { u128::MAX } else { (1u128 << host) - 1 }
}

fn number(addr: IpAddr) -> u128 {
    match addr {
        IpAddr::V4(a) => u32::from(a) as u128,
        IpAddr::V6(a) => u128::from(a),
    }
}

fn address(family: Family, n: u128) -> IpAddr {
    match family {
        Family::Ipv4 => IpAddr::V4(Ipv4Addr::from(n as u32)),
        Family::Ipv6 => IpAddr::V6(Ipv6Addr::from(n)),
    }
}

/// A CIDR block, such as `10.20.0.0/24`. `start` has no host bits set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Block {
    pub family: Family,
    pub start: u128,
    pub len: u8,
}

impl Block {
    /// The block of `len` that holds `addr`, its host bits cleared.
    pub fn around(addr: IpAddr, len: u8) -> Block {
        let family = Family::of(addr);
        let len = len.min(family.bits());
        Block { family, start: number(addr) & !host_mask(family, len), len }
    }

    pub fn end(self) -> u128 {
        self.start | host_mask(self.family, self.len)
    }

    pub fn first(self) -> IpAddr {
        address(self.family, self.start)
    }

    pub fn last(self) -> IpAddr {
        address(self.family, self.end())
    }

    /// The `n`th address in the block, counting the first as 0.
    pub fn nth(self, n: u128) -> Option<IpAddr> {
        self.start.checked_add(n).filter(|a| *a <= self.end()).map(|a| address(self.family, a))
    }

    pub fn overlaps(self, other: Block) -> bool {
        self.family == other.family && self.start <= other.end() && other.start <= self.end()
    }

    pub fn contains(self, other: Block) -> bool {
        self.family == other.family && self.len <= other.len && self.start <= other.start && other.end() <= self.end()
    }

    pub fn holds(self, addr: IpAddr) -> bool {
        Family::of(addr) == self.family && (self.start..=self.end()).contains(&number(addr))
    }

    /// The gateway engines give a subnet unless told otherwise: the address after the network's own.
    pub fn first_host(self) -> Option<IpAddr> {
        if self.end() - self.start < 2 { None } else { self.nth(1) }
    }

    /// In the ranges set aside for private networks: 10/8, 172.16/12 and 192.168/16, or IPv6's
    /// unique local fc00::/7.
    pub fn is_private(self) -> bool {
        PRIVATE.iter().any(|p| p.contains(self))
    }
}

impl fmt::Display for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.first(), self.len)
    }
}

const fn v4(a: u8, b: u8, c: u8, d: u8) -> u128 {
    u32::from_be_bytes([a, b, c, d]) as u128
}

/// 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16 and fc00::/7.
pub const PRIVATE: [Block; 4] = [
    Block { family: Family::Ipv4, start: v4(10, 0, 0, 0), len: 8 },
    Block { family: Family::Ipv4, start: v4(172, 16, 0, 0), len: 12 },
    Block { family: Family::Ipv4, start: v4(192, 168, 0, 0), len: 16 },
    Block { family: Family::Ipv6, start: 0xfc00 << 112, len: 7 },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CidrError {
    /// Not an address followed by `/` and a prefix length.
    Format,
    /// Has bits set after the prefix: `10.0.0.5/24` means the block `10.0.0.0/24`.
    HostBits(Block),
}

/// `10.20.0.0/24` or `fd00:1::/64`. The prefix length is required.
pub fn parse(text: &str) -> Result<Block, CidrError> {
    let text = text.trim();
    let (addr, len) = text.split_once('/').ok_or(CidrError::Format)?;
    let addr: IpAddr = addr.parse().map_err(|_| CidrError::Format)?;
    let parsed: u8 = len.parse().map_err(|_| CidrError::Format)?;
    // No leading zeros or plus signs: `/024` isn't a prefix length anyone means.
    if parsed > Family::of(addr).bits() || parsed.to_string() != len {
        return Err(CidrError::Format);
    }
    let block = Block::around(addr, parsed);
    if block.start != number(addr) {
        return Err(CidrError::HostBits(block));
    }
    Ok(block)
}

/// A block the way route tables print them: with or without a prefix length (a host when it has
/// none), and with an IPv6 zone (`%eth0`) dropped. Host bits are cleared rather than refused.
pub fn parse_lenient(text: &str) -> Option<Block> {
    let text = text.trim();
    let (addr, len) = match text.split_once('/') {
        Some((a, l)) => (a, Some(l.parse::<u8>().ok()?)),
        None => (text, None),
    };
    let addr: IpAddr = addr.split('%').next()?.parse().ok()?;
    let len = len.unwrap_or(Family::of(addr).bits());
    (len <= Family::of(addr).bits()).then(|| Block::around(addr, len))
}

/// Addresses to look for free blocks in, first to last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    pub family: Family,
    pub first: u128,
    pub last: u128,
}

impl Pool {
    pub const fn v4(first: [u8; 4], last: [u8; 4]) -> Pool {
        Pool { family: Family::Ipv4, first: u32::from_be_bytes(first) as u128, last: u32::from_be_bytes(last) as u128 }
    }

    pub fn of(block: Block) -> Pool {
        Pool { family: block.family, first: block.start, last: block.end() }
    }
}

/// `used` as sorted spans that don't touch each other, for one family.
fn spans(used: &[Block], family: Family) -> Vec<(u128, u128)> {
    let mut spans: Vec<(u128, u128)> = used.iter().filter(|b| b.family == family).map(|b| (b.start, b.end())).collect();
    spans.sort_unstable();
    let mut merged: Vec<(u128, u128)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1.saturating_add(1) => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// The first block of `len` inside one of `pools`, in their order, that overlaps nothing in `used`.
/// Each overlap skips past everything it covers, so this takes a few steps per used block, not one
/// per candidate.
pub fn first_free(pools: &[Pool], len: u8, used: &[Block]) -> Option<Block> {
    let family = pools.first()?.family;
    if len > family.bits() {
        return None;
    }
    let mask = host_mask(family, len);
    let taken = spans(used, family);
    for pool in pools.iter().filter(|p| p.family == family) {
        let Some(mut at) = pool.first.checked_add(mask).map(|a| a & !mask) else { continue };
        while let Some(end) = at.checked_add(mask) {
            if end > pool.last {
                break;
            }
            let next = taken.partition_point(|span| span.1 < at);
            match taken.get(next) {
                Some(&(start, stop)) if start <= end => match stop.checked_add(1).and_then(|n| n.checked_add(mask)).map(|n| n & !mask) {
                    Some(after) => at = after,
                    None => break,
                },
                _ => return Some(Block { family, start: at, len }),
            }
        }
    }
    None
}

/// A unique local /48 (RFC 4193): fd00::/8 with 40 random bits as its global ID.
pub fn unique_local(random: u64) -> Block {
    Block { family: Family::Ipv6, start: (0xfd_u128 << 120) | (((random & 0xff_ffff_ffff) as u128) << 80), len: 48 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(text: &str) -> Block {
        parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"))
    }

    #[test]
    fn parses_both_families_and_prints_them_back() {
        for text in ["10.20.0.0/24", "172.16.0.0/12", "0.0.0.0/0", "192.168.1.7/32", "fd00:1:2::/64", "::/0", "fe80::/10"] {
            assert_eq!(b(text).to_string(), text);
        }
        assert_eq!(b(" fd00:0001:0002:0000::/64 ").to_string(), "fd00:1:2::/64");
    }

    #[test]
    fn refuses_what_isnt_a_block_and_names_the_block_meant() {
        for text in [
            "10.20.0.0",
            "10.20.0/24",
            "10.20.0.0/33",
            "10.20.0.0/",
            "10.20.0.0/024",
            "10.20.0.0/+8",
            "fd00::/129",
            "/24",
            "host/24",
            "10.0.0.256/24",
            "010.0.0.0/8",
        ] {
            assert_eq!(parse(text), Err(CidrError::Format), "{text}");
        }
        assert_eq!(parse("10.231.9.5/24"), Err(CidrError::HostBits(b("10.231.9.0/24"))));
        assert_eq!(parse("fd00:1:2::9/64"), Err(CidrError::HostBits(b("fd00:1:2::/64"))));
    }

    #[test]
    fn overlap_and_containment_need_the_same_family() {
        let wide = b("10.0.0.0/8");
        let narrow = b("10.20.0.0/24");
        assert!(wide.overlaps(narrow) && narrow.overlaps(wide));
        assert!(wide.contains(narrow) && !narrow.contains(wide));
        assert!(!b("10.20.1.0/24").overlaps(narrow));
        assert!(b("10.20.0.255/32").overlaps(narrow), "the last address counts");
        assert!(!b("10.20.1.0/32").overlaps(narrow), "the first address after doesn't");
        assert!(!b("::/0").overlaps(wide), "IPv6's default route covers no IPv4 block");
        assert!(b("::/0").overlaps(b("fd00::/64")));
        assert!(narrow.holds("10.20.0.9".parse().unwrap()) && !narrow.holds("10.20.1.9".parse().unwrap()));
    }

    #[test]
    fn hosts_and_privacy() {
        let net = b("172.22.0.0/24");
        assert_eq!(net.first_host(), Some("172.22.0.1".parse().unwrap()));
        assert_eq!(net.last(), "172.22.0.255".parse::<IpAddr>().unwrap());
        assert_eq!(b("10.0.0.0/31").first_host(), None);
        assert!(net.is_private() && b("fd12:3456:789a::/48").is_private());
        assert!(!b("8.8.8.0/24").is_private() && !b("2001:db8::/32").is_private());
        assert!(!b("172.15.0.0/16").is_private() && !b("172.32.0.0/16").is_private());
    }

    #[test]
    fn lenient_parsing_reads_route_table_shapes() {
        assert_eq!(parse_lenient("10.8.0.1"), Some(b("10.8.0.1/32")));
        assert_eq!(parse_lenient("10.8.0.9/24"), Some(b("10.8.0.0/24")));
        assert_eq!(parse_lenient("fe80::1%lo0"), Some(b("fe80::1/128")));
        assert_eq!(parse_lenient("default"), None);
        assert_eq!(parse_lenient("10.8.0.0/40"), None);
    }

    #[test]
    fn first_free_skips_everything_in_use() {
        let pools = [Pool::v4([172, 20, 0, 0], [172, 31, 255, 255])];
        assert_eq!(first_free(&pools, 24, &[]), Some(b("172.20.0.0/24")));
        let used = [b("172.20.0.0/16"), b("172.21.0.0/24"), b("172.21.1.128/25"), b("172.21.2.7/32")];
        assert_eq!(first_free(&pools, 24, &used), Some(b("172.21.3.0/24")));
        assert_eq!(first_free(&pools, 16, &used), Some(b("172.22.0.0/16")));
        // A route that covers the whole pool sends the search to the next one.
        let next = [pools[0], Pool::v4([192, 168, 100, 0], [192, 168, 255, 255])];
        assert_eq!(first_free(&next, 24, &[b("172.16.0.0/12")]), Some(b("192.168.100.0/24")));
        assert_eq!(first_free(&pools, 24, &[b("172.16.0.0/12")]), None);
        // IPv6 blocks and the default route don't get in an IPv4 search's way.
        assert_eq!(first_free(&pools, 24, &[b("::/0"), b("fd00::/8")]), Some(b("172.20.0.0/24")));
    }

    #[test]
    fn first_free_aligns_to_the_block_size_and_stays_inside_the_pool() {
        let odd = [Pool::v4([10, 0, 0, 3], [10, 0, 1, 255])];
        assert_eq!(first_free(&odd, 24, &[]), Some(b("10.0.1.0/24")));
        assert_eq!(first_free(&odd, 23, &[]), None, "10.0.0.0/23 starts before the pool");
        let top = Block { family: Family::Ipv6, start: u128::MAX - 255, len: 120 };
        assert_eq!(first_free(&[Pool::of(top)], 120, &[]), Some(top));
        assert_eq!(first_free(&[Pool::of(top)], 120, &[top]), None, "no overflow past the top");
    }

    #[test]
    fn unique_local_blocks_keep_the_fd_prefix_and_forty_random_bits() {
        let ula = unique_local(0x12_3456_789a);
        assert_eq!(ula.to_string(), "fd12:3456:789a::/48");
        assert_eq!(unique_local(u64::MAX).to_string(), "fdff:ffff:ffff::/48");
        let first = first_free(&[Pool::of(ula)], 64, &[b("fd12:3456:789a::/64")]).unwrap();
        assert_eq!(first.to_string(), "fd12:3456:789a:1::/64");
    }

    /// Finding a block among thousands in use stays well under a millisecond. The test holds the
    /// median of 21 runs, so a busy test machine doesn't decide it.
    #[test]
    fn a_search_among_two_thousand_used_blocks_is_quick() {
        let pools = [Pool::v4([172, 20, 0, 0], [172, 31, 255, 255]), Pool::v4([10, 0, 0, 0], [10, 255, 255, 255])];
        let used: Vec<Block> = (0..2000u128).map(|i| Block { family: Family::Ipv4, start: v4(172, 20, 0, 0) + i * 256, len: 24 }).collect();
        let mut times: Vec<std::time::Duration> = (0..21)
            .map(|_| {
                let started = std::time::Instant::now();
                let found = first_free(&pools, 24, std::hint::black_box(&used));
                assert_eq!(found, Some(b("172.27.208.0/24")));
                started.elapsed()
            })
            .collect();
        times.sort();
        eprintln!("first_free over 2,000 used blocks: median {:?}, slowest {:?}", times[10], times[20]);
        assert!(times[10] < std::time::Duration::from_millis(5), "median {:?}", times[10]);
    }
}
