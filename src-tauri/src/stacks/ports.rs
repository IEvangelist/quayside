//! Host ports for stacks. Each stack gets a block of 100 ports between 40000 and 48999, picked from
//! its repository and worktree, and each port keeps the last two digits it asked for where it can:
//! web's 3000 becomes 43000 and api's 8080 becomes 43080 in the stack whose block starts at 43000.
//! What a stack was given is kept in `apps.json`, so it keeps its ports across restarts, and a port
//! another stack was given is never handed out again. The same repository, worktree and compose file
//! always get the same ports.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub const FIRST: u16 = 40_000;
pub const BLOCK: u16 = 100;
pub const BLOCKS: u16 = 90;
const SPAN: u16 = BLOCK * BLOCKS;

/// One published host port of a stack: where it is in the compose file, the port the file asks for
/// and the port the stack publishes it on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct PortMap {
    pub service: String,
    /// The port inside the container.
    pub container: u16,
    pub protocol: String,
    /// Which of the service's ports with this container port and protocol it is, from 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub nth: u16,
    /// The host port the compose file asks for.
    pub requested: u16,
    /// The host port the stack publishes it on.
    pub host: u16,
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

impl PortMap {
    pub fn slot(&self) -> Slot<'_> {
        (&self.service, self.container, &self.protocol, self.nth)
    }
}

/// A published port's place in a compose file: service, container port, protocol and which one.
pub type Slot<'a> = (&'a str, u16, &'a str, u16);

/// A port the compose file publishes on a fixed host port, that the stack needs one for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub service: String,
    pub container: u16,
    pub protocol: String,
    pub nth: u16,
    pub requested: u16,
}

impl Want {
    fn slot(&self) -> Slot<'_> {
        (&self.service, self.container, &self.protocol, self.nth)
    }
}

/// FNV-1a: the same on every build and platform, which std's hasher doesn't promise.
fn fnv1a(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The block a repository's worktree tries first.
pub fn home_block(repo_key: &str, worktree: &str) -> u16 {
    (fnv1a(repo_key.bytes().chain([0]).chain(worktree.bytes())) % u64::from(BLOCKS)) as u16
}

pub fn block_start(block: u16) -> u16 {
    FIRST + (block % BLOCKS) * BLOCK
}

/// The block a port is in, when it's in the stacks' range.
pub fn block_of(port: u16) -> Option<u16> {
    (FIRST..FIRST + SPAN).contains(&port).then(|| (port - FIRST) / BLOCK)
}

/// The block a stack uses: the one its kept ports are in, else the first one from its home block
/// that holds none of another stack's ports.
pub fn pick_block(home: u16, kept: &[u16], others: &BTreeSet<u16>) -> u16 {
    if let Some(block) = kept.iter().find_map(|p| block_of(*p)) {
        return block;
    }
    let claimed: BTreeSet<u16> = others.iter().filter_map(|p| block_of(*p)).collect();
    (0..BLOCKS).map(|i| (home + i) % BLOCKS).find(|b| !claimed.contains(b)).unwrap_or(home % BLOCKS)
}

/// A free port for `requested` in `block`: the one ending in the same two digits, else the next
/// free one in the block, else the next free one anywhere in the range.
pub fn place(requested: u16, block: u16, used: &BTreeSet<u16>, busy: &dyn Fn(u16) -> bool) -> Option<u16> {
    let start = block_start(block);
    let free = |p: &u16| !used.contains(p) && !busy(*p);
    let offset = requested % BLOCK;
    (0..BLOCK).map(|i| start + (offset + i) % BLOCK).find(free).or_else(|| (0..SPAN).map(|i| FIRST + (start - FIRST + BLOCK + i) % SPAN).find(free))
}

/// A host port for every port in `wants`. One the stack was given before keeps it; the rest are
/// placed in the stack's block, in a fixed order, so reordering the file doesn't move them.
/// The result follows `wants`' order.
pub fn allocate(home: u16, kept: &[PortMap], wants: &[Want], others: &BTreeSet<u16>) -> Vec<PortMap> {
    let kept_for = |w: &Want| kept.iter().find(|k| k.slot() == w.slot());
    let keeping: Vec<u16> = wants.iter().filter_map(|w| kept_for(w).map(|k| k.host)).collect();
    let block = pick_block(home, &keeping, others);
    let mut used: BTreeSet<u16> = others.iter().copied().chain(keeping.iter().copied()).collect();
    let mut given: Vec<Option<u16>> = wants.iter().map(|w| kept_for(w).map(|k| k.host)).collect();
    let mut order: Vec<usize> = (0..wants.len()).filter(|i| given[*i].is_none()).collect();
    order.sort_by(|a, b| wants[*a].slot().cmp(&wants[*b].slot()));
    for i in order {
        if let Some(port) = place(wants[i].requested, block, &used, &|_| false) {
            used.insert(port);
            given[i] = Some(port);
        }
    }
    wants
        .iter()
        .zip(given)
        .filter_map(|(w, host)| {
            Some(PortMap { service: w.service.clone(), container: w.container, protocol: w.protocol.clone(), nth: w.nth, requested: w.requested, host: host? })
        })
        .collect()
}

/// A port that moved because something else had it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub service: String,
    pub from: u16,
    pub to: u16,
}

/// Moves each port `taken` says another program holds (by port and protocol) to a free one, in the
/// same block where it can, and leaves every other port where it is. `others` are ports other
/// stacks have.
pub fn settle(ports: &mut [PortMap], others: &BTreeSet<u16>, taken: &dyn Fn(u16, &str) -> bool) -> Vec<Moved> {
    let block = pick_block(0, &ports.iter().map(|p| p.host).collect::<Vec<_>>(), others);
    let mut used: BTreeSet<u16> = others.iter().copied().chain(ports.iter().map(|p| p.host)).collect();
    let mut moved = Vec::new();
    for port in ports.iter_mut() {
        if !taken(port.host, &port.protocol) {
            continue;
        }
        let protocol = port.protocol.clone();
        let Some(to) = place(port.requested, block, &used, &|p| taken(p, &protocol)) else { continue };
        used.insert(to);
        moved.push(Moved { service: port.service.clone(), from: port.host, to });
        port.host = to;
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(service: &str, container: u16, requested: u16) -> Want {
        Want { service: service.into(), container, protocol: "tcp".into(), nth: 0, requested }
    }

    fn shop() -> Vec<Want> {
        vec![want("web", 80, 3000), want("api", 8080, 8080), want("db", 5432, 5432)]
    }

    fn hosts(ports: &[PortMap]) -> Vec<u16> {
        ports.iter().map(|p| p.host).collect()
    }

    #[test]
    fn ports_keep_their_last_two_digits_in_the_stacks_block() {
        let ports = allocate(3, &[], &shop(), &BTreeSet::new());
        assert_eq!(hosts(&ports), [40_300, 40_380, 40_332]);
        assert_eq!(ports[0], PortMap { service: "web".into(), container: 80, protocol: "tcp".into(), nth: 0, requested: 3000, host: 40_300 });
        // Two ports ending in the same digits: the first in a fixed order gets them, the next the port after.
        let ports = allocate(3, &[], &[want("web", 80, 3000), want("admin", 81, 8000)], &BTreeSet::new());
        assert_eq!(hosts(&ports), [40_301, 40_300], "admin comes before web, whatever order the file lists them in");
    }

    #[test]
    fn the_same_worktree_gets_the_same_ports_and_kept_ones_never_move() {
        let home = home_block("c:\\src\\shop", "feature-x");
        assert_eq!(home, home_block("c:\\src\\shop", "feature-x"));
        assert!(home < BLOCKS);
        let first = allocate(home, &[], &shop(), &BTreeSet::new());
        assert_eq!(allocate(home, &[], &shop(), &BTreeSet::new()), first, "deterministic");
        // Kept ports stay even where a fresh allocation would pick others, and a new port joins their block.
        let mut kept = first.clone();
        kept[1].host = block_start(block_of(kept[1].host).unwrap()) + 7;
        let mut wants = shop();
        wants.push(want("cache", 6379, 6379));
        let again = allocate(home, &kept, &wants, &BTreeSet::new());
        assert_eq!(&hosts(&again)[..3], &hosts(&kept)[..]);
        assert_eq!(again[3].host, block_start(block_of(kept[0].host).unwrap()) + 79);
    }

    /// Two worktrees whose home blocks are the same never share a port: the second takes the next
    /// block that holds none of the first one's ports.
    #[test]
    fn two_worktrees_never_collide() {
        let repo = "c:\\src\\shop";
        let a = "feature-a";
        let b = (0..10_000)
            .map(|i| format!("feature-{i}"))
            .find(|w| w != a && home_block(repo, w) == home_block(repo, a))
            .expect("a worktree with the same home block");
        let first = allocate(home_block(repo, a), &[], &shop(), &BTreeSet::new());
        let others: BTreeSet<u16> = hosts(&first).into_iter().collect();
        let second = allocate(home_block(repo, &b), &[], &shop(), &others);
        assert!(hosts(&second).iter().all(|p| !others.contains(p)), "{second:?} against {others:?}");
        assert_ne!(block_of(second[0].host), block_of(first[0].host));
        assert_eq!(second[0].host % BLOCK, 0, "and keeps the last two digits in its own block");
    }

    #[test]
    fn a_taken_port_moves_only_that_one() {
        let mut ports = allocate(10, &[], &shop(), &BTreeSet::new());
        let before = ports.clone();
        let busy = ports[1].host;
        let moved = settle(&mut ports, &BTreeSet::new(), &|p, _| p == busy);
        assert_eq!(moved, [Moved { service: "api".into(), from: busy, to: busy + 1 }]);
        assert_eq!((ports[0].host, ports[2].host), (before[0].host, before[2].host));
        assert_eq!(block_of(ports[1].host), block_of(before[1].host), "it stays in the stack's block");
        // Nothing taken, nothing moves; a UDP listener doesn't take a TCP port.
        assert!(settle(&mut ports, &BTreeSet::new(), &|_, _| false).is_empty());
        assert!(settle(&mut ports, &BTreeSet::new(), &|_, proto| proto == "udp").is_empty());
    }

    #[test]
    fn a_full_block_spills_into_the_next_free_port_in_the_range() {
        let others: BTreeSet<u16> = (block_start(5)..block_start(5) + BLOCK).filter(|p| *p != block_start(5) + 50).collect();
        let used: BTreeSet<u16> = others.iter().copied().chain([block_start(5) + 50]).collect();
        assert_eq!(place(3000, 5, &used, &|_| false), Some(block_start(6)));
        assert_eq!(place(3000, 89, &BTreeSet::new(), &|p| p >= block_start(89)), Some(FIRST), "wraps to the start of the range");
        assert_eq!(block_of(39_999), None);
        assert_eq!(block_of(48_999), Some(89));
        assert_eq!(block_of(49_000), None);
    }
}
