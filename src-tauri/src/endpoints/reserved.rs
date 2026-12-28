//! The TCP port ranges Windows keeps from every program. Hyper-V, WSL 2, Docker Desktop and
//! Windows Sandbox have Windows NAT (`winnat`) reserve blocks from the dynamic port range when they
//! start, so a port can look free (nothing listens there, and netstat shows nothing) and still
//! refuse every program that tries to listen on it. The blocks move each time Windows starts. An
//! administrator can reserve ranges too (`netsh int ipv4 add excludedportrange`); those are marked
//! `*`, and a program can still listen on a port in one, which is how a port is kept away from
//! Windows NAT.
//!
//! Read with `netsh` for IPv4 and IPv6, with the dynamic range, and kept for five minutes. Freeing
//! a range needs administrator rights, so Quayside shows the commands and never runs them.

use std::{sync::Mutex, time::Duration};

use serde::Serialize;
use tokio::time::Instant;

use crate::locks::LockExt;

/// How long ranges read once are reused.
pub const KEEP: Duration = Duration::from_secs(300);
/// How long a failed read is reused: long enough not to ask netsh on every check, short enough
/// that one slow moment isn't shown for five minutes.
const KEEP_FAILED: Duration = Duration::from_secs(30);

static CACHE: Mutex<Option<(Instant, Reserved)>> = Mutex::new(None);

fn kept_for(reserved: &Reserved) -> Duration {
    if reserved.problem.is_some() { KEEP_FAILED } else { KEEP }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub start: u16,
    pub end: u16,
    /// Reserved by an administrator (`*` in netsh's list) rather than by Windows NAT.
    pub administered: bool,
    pub ipv4: bool,
    pub ipv6: bool,
}

impl Range {
    pub fn holds(&self, port: u16) -> bool {
        self.start <= port && port <= self.end
    }
}

/// Windows' dynamic port range for TCP: the ports it lends to outgoing connections, and the ones
/// Windows NAT reserves its blocks from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Dynamic {
    pub start: u16,
    pub count: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Reserved {
    /// Windows reserves ports this way; other systems don't.
    pub supported: bool,
    pub ranges: Vec<Range>,
    pub dynamic: Option<Dynamic>,
    /// When they were read, in milliseconds since 1970.
    pub read_ms: u64,
    /// Why they couldn't be read.
    pub problem: Option<String>,
}

/// The range that keeps programs off `port`: one Windows NAT reserved. An administrator's range
/// doesn't, since a program can still listen there.
pub fn blocking(ranges: &[Range], port: u16) -> Option<&Range> {
    ranges.iter().find(|r| !r.administered && r.holds(port))
}

/// The reserved ranges, read again when `refresh` is set or the last read is over five minutes
/// old. Elsewhere than Windows, nothing.
pub async fn excluded(refresh: bool) -> Reserved {
    if !cfg!(windows) {
        return Reserved { supported: false, ranges: Vec::new(), dynamic: None, read_ms: crate::engine::build::now_ms(), problem: None };
    }
    if !refresh && let Some((_, reserved)) = CACHE.lock_safe().as_ref().filter(|(at, reserved)| at.elapsed() < kept_for(reserved)) {
        return reserved.clone();
    }
    let reserved = read().await;
    *CACHE.lock_safe() = Some((Instant::now(), reserved.clone()));
    reserved
}

#[cfg(windows)]
async fn read() -> Reserved {
    use crate::engine::cli;
    let netsh = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("System32").join("netsh.exe");
    let (v4_args, v6_args, dynamic_args) = (
        crate::engine::strings(&["int", "ipv4", "show", "excludedportrange", "protocol=tcp"]),
        crate::engine::strings(&["int", "ipv6", "show", "excludedportrange", "protocol=tcp"]),
        crate::engine::strings(&["int", "ipv4", "show", "dynamicport", "tcp"]),
    );
    let limit = Duration::from_secs(5);
    let (v4, v6, dynamic) =
        tokio::join!(cli::capture(&netsh, &v4_args, limit), cli::capture(&netsh, &v6_args, limit), cli::capture(&netsh, &dynamic_args, limit));
    let text = |r: &crate::engine::error::EngineResult<cli::Captured>| r.as_ref().ok().filter(|c| c.success).map(|c| c.stdout.clone());
    let problem = match (&v4, text(&v4)) {
        (_, Some(_)) => None,
        (Err(e), None) => Some(format!("netsh couldn't list the reserved ports: {e}")),
        (Ok(c), None) => Some(format!("netsh couldn't list the reserved ports: {}", c.stderr.trim())),
    };
    Reserved {
        supported: true,
        ranges: merge(&text(&v4).map(|t| parse_ranges(&t)).unwrap_or_default(), &text(&v6).map(|t| parse_ranges(&t)).unwrap_or_default()),
        dynamic: text(&dynamic).and_then(|t| parse_dynamic(&t)),
        read_ms: crate::engine::build::now_ms(),
        problem,
    }
}

#[cfg(not(windows))]
async fn read() -> Reserved {
    Reserved { supported: false, ranges: Vec::new(), dynamic: None, read_ms: crate::engine::build::now_ms(), problem: None }
}

/// `netsh int ipv4 show excludedportrange protocol=tcp`: rows of a start and an end port, with `*`
/// after an administrator's. Every other line (the headers, in the system's language) is skipped.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_ranges(text: &str) -> Vec<(u16, u16, bool)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let start: u16 = words.next()?.parse().ok()?;
            let end: u16 = words.next()?.parse().ok()?;
            (start <= end).then_some((start, end, words.next() == Some("*")))
        })
        .collect()
}

/// IPv4's and IPv6's lists as one, each range saying which it's in.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn merge(v4: &[(u16, u16, bool)], v6: &[(u16, u16, bool)]) -> Vec<Range> {
    let mut out: Vec<Range> = v4.iter().map(|&(start, end, administered)| Range { start, end, administered, ipv4: true, ipv6: false }).collect();
    for &(start, end, administered) in v6 {
        match out.iter_mut().find(|r| r.start == start && r.end == end) {
            Some(same) => {
                same.ipv6 = true;
                same.administered |= administered;
            }
            None => out.push(Range { start, end, administered, ipv4: false, ipv6: true }),
        }
    }
    out.sort_by_key(|r| (r.start, r.end));
    out
}

/// `netsh int ipv4 show dynamicport tcp`: the first and second `label : number` lines are the start
/// port and how many ports follow, whatever the labels' language.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_dynamic(text: &str) -> Option<Dynamic> {
    let mut numbers = text.lines().filter_map(|line| line.split_once(':')).filter_map(|(_, value)| value.trim().parse::<u32>().ok());
    let start = u16::try_from(numbers.next()?).ok()?;
    let count = numbers.next()?;
    Some(Dynamic { start, count })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Read on Windows 11 (English), 2026-12-27, and the shape German Windows prints.
    const IPV4: &str = include_str!("../../tests/fixtures/endpoints/netsh-ipv4.txt");
    const IPV6: &str = include_str!("../../tests/fixtures/endpoints/netsh-ipv6.txt");
    const DYNAMIC: &str = include_str!("../../tests/fixtures/endpoints/netsh-dynamic.txt");
    const IPV4_DE: &str = include_str!("../../tests/fixtures/endpoints/netsh-ipv4-de.txt");
    const DYNAMIC_DE: &str = include_str!("../../tests/fixtures/endpoints/netsh-dynamic-de.txt");

    #[test]
    fn netsh_ranges_read_in_any_language() {
        let v4 = parse_ranges(IPV4);
        assert_eq!(v4.len(), 13);
        assert_eq!(v4[0], (49696, 49795, false));
        assert_eq!(v4[2], (50000, 50059, true), "an administrator's range is marked");
        assert_eq!(parse_ranges(IPV4_DE), [(1025, 1124, false), (2869, 2869, false), (2980, 3079, false), (5357, 5357, false), (50000, 50059, true)]);
        assert_eq!(parse_dynamic(DYNAMIC), Some(Dynamic { start: 49152, count: 16384 }));
        assert_eq!(parse_dynamic(DYNAMIC_DE), Some(Dynamic { start: 1025, count: 64510 }));
        assert_eq!(parse_dynamic("Protocol tcp Dynamic Port Range\n"), None);
    }

    #[test]
    fn both_families_merge_and_only_windows_nat_blocks_a_port() {
        let ranges = merge(&parse_ranges(IPV4), &parse_ranges(IPV6));
        assert_eq!(ranges.len(), 13);
        assert!(ranges.iter().all(|r| r.ipv4 && r.ipv6));
        let only_v6 = merge(&[(3000, 3099, false)], &[(3000, 3099, false), (4000, 4000, false)]);
        assert_eq!(only_v6[1], Range { start: 4000, end: 4000, administered: false, ipv4: false, ipv6: true });

        let german = merge(&parse_ranges(IPV4_DE), &[]);
        assert_eq!(blocking(&german, 3000).map(|r| (r.start, r.end)), Some((2980, 3079)));
        assert_eq!(blocking(&german, 50051), None, "a program can still listen in an administrator's range");
        assert_eq!(blocking(&german, 8080), None);
    }

    #[tokio::test]
    async fn reads_are_kept_for_five_minutes() {
        let first = excluded(false).await;
        assert_eq!(first.supported, cfg!(windows));
        assert_eq!(excluded(false).await.read_ms, first.read_ms, "the second read comes from the cache");
    }

    #[test]
    fn a_failed_read_is_kept_only_briefly() {
        let good = Reserved { supported: true, ranges: Vec::new(), dynamic: None, read_ms: 0, problem: None };
        let failed = Reserved { problem: Some("netsh couldn't list the reserved ports: it didn't answer in time".into()), ..good.clone() };
        assert_eq!(kept_for(&good), KEEP);
        assert_eq!(kept_for(&failed), KEEP_FAILED);
    }

    // This PC's real ranges. Ignored because netsh can take longer than its 5 s limit while the
    // whole suite runs at once, as it does in CI; run it by hand on Windows.
    #[tokio::test]
    #[ignore]
    async fn live_netsh_lists_the_reserved_ranges() {
        let reserved = excluded(true).await;
        if cfg!(windows) {
            assert!(reserved.problem.is_none(), "{:?}", reserved.problem);
            assert!(reserved.dynamic.is_some());
        }
    }
}
