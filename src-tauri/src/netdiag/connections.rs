//! A container's live TCP connections, for its Network tab: who connects to it and what it
//! connects to. A helper joins the container's network namespace and stays for a couple of
//! minutes, and each look runs `cat /proc/net/tcp /proc/net/tcp6` in it with `exec`. Engines
//! don't tell the window about exec (`engine::changes_state`), so looking every few seconds
//! refreshes no lists. What was seen is kept in memory for the session, per container.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tauri::State;

use super::{
    facts::{ContainerFacts, Topology},
    topology,
    trace::{helper_args, probe_args, remove_args},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
        volumes::{HELPER_PREFIX, HELPER_PULL},
    },
    state::AppState,
};

/// How often the window looks while the tab is open.
pub const INTERVAL_SECS: u32 = 5;
/// A helper sleeps for `trace::HELPER_LIFETIME_SECS` (120 s); a new one takes over before that.
const HELPER_REFRESH: Duration = Duration::from_secs(100);
/// Names and addresses change rarely, so the engine is asked again only this often.
const TOPOLOGY_REFRESH: Duration = Duration::from_secs(60);
/// Sooner, when a look finds an address no container had.
const TOPOLOGY_RETRY: Duration = Duration::from_secs(15);
const LOOK_TIMEOUT: Duration = Duration::from_secs(15);
/// Peers not seen for a day are forgotten, and a container keeps at most this many.
const FORGET_MS: i64 = 24 * 60 * 60 * 1000;
const KEEP_PEERS: usize = 200;
/// A container nobody has looked at for this long is forgotten, with what was seen.
const FORGET_WATCH: Duration = Duration::from_secs(30 * 60);

const ESTABLISHED: u8 = 0x01;
const CLOSE: u8 = 0x07;
const LISTEN: u8 = 0x0A;

/// One row of `/proc/net/tcp` or `tcp6`.
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub local: IpAddr,
    pub local_port: u16,
    pub remote: IpAddr,
    pub remote_port: u16,
    pub state: u8,
}

/// Reads both tables, one after the other. IPv4 addresses in `tcp6` (`::ffff:a.b.c.d`) read as IPv4.
pub fn parse_tables(text: &str) -> Vec<Socket> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            if !fields.next()?.ends_with(':') {
                return None;
            }
            let (local, local_port) = endpoint(fields.next()?)?;
            let (remote, remote_port) = endpoint(fields.next()?)?;
            let state = u8::from_str_radix(fields.next()?, 16).ok()?;
            Some(Socket { local, local_port, remote, remote_port, state })
        })
        .collect()
}

/// `0100007F:1F90` is 127.0.0.1:8080: the kernel prints each 32-bit word of the address as a
/// number in its own byte order, which is little-endian on every processor Quayside runs on.
fn endpoint(text: &str) -> Option<(IpAddr, u16)> {
    let (addr, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    if !addr.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let word = |i: usize| u32::from_str_radix(&addr[i * 8..i * 8 + 8], 16).ok().map(u32::to_le_bytes);
    let ip = match addr.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(0)?)),
        32 => {
            let mut bytes = [0u8; 16];
            for i in 0..4 {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
            }
            let v6 = Ipv6Addr::from(bytes);
            v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4)
        }
        _ => return None,
    };
    Some((ip, port))
}

/// A connection from one look, from the container's side.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub incoming: bool,
    pub peer: IpAddr,
    /// The service's port: the container's own for incoming, the peer's for outgoing.
    pub port: u16,
    pub state: u8,
}

/// The ports the container listens on, and its connections to other addresses. A connection to a
/// port it listens on came in; any other went out. Its connections to itself are left out.
pub fn classify(sockets: &[Socket]) -> (BTreeSet<u16>, Vec<Seen>) {
    let listening: BTreeSet<u16> = sockets.iter().filter(|s| s.state == LISTEN).map(|s| s.local_port).collect();
    let seen = sockets
        .iter()
        .filter(|s| s.state != LISTEN && s.state != CLOSE && s.remote_port != 0 && !s.remote.is_unspecified() && !s.remote.is_loopback())
        .map(|s| {
            if listening.contains(&s.local_port) {
                Seen { incoming: true, peer: s.remote, port: s.local_port, state: s.state }
            } else {
                Seen { incoming: false, peer: s.remote, port: s.remote_port, state: s.state }
            }
        })
        .collect();
    (listening, seen)
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TcpPhase {
    Open,
    Opening,
    Closing,
}

fn phase(state: u8) -> TcpPhase {
    match state {
        ESTABLISHED => TcpPhase::Open,
        0x02 | 0x03 => TcpPhase::Opening,
        _ => TcpPhase::Closing,
    }
}

/// The usual name of what answers at a port, when it has one.
pub fn protocol(port: u16) -> Option<&'static str> {
    Some(match port {
        21 => "ftp",
        22 => "ssh",
        25 | 587 => "smtp",
        53 => "dns",
        80 | 8080 | 8000 => "http",
        443 | 8443 => "https",
        389 => "ldap",
        1433 => "sqlserver",
        1521 => "oracle",
        1883 => "mqtt",
        2375 | 2376 => "docker",
        3306 => "mysql",
        4317 => "otlp-grpc",
        4318 => "otlp-http",
        5432 => "postgres",
        5672 => "amqp",
        6379 => "redis",
        6443 => "kubernetes",
        9042 => "cassandra",
        9092 => "kafka",
        9200 => "elasticsearch",
        11211 => "memcached",
        27017 => "mongodb",
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
struct Record {
    incoming: bool,
    peer: IpAddr,
    port: u16,
    first_ms: i64,
    last_ms: i64,
    /// How many looks saw it.
    looks: u32,
    /// Sockets in the latest look, and the furthest along of their states.
    now: u32,
    state: Option<u8>,
}

/// What the looks at one container have seen.
#[derive(Debug, Default)]
pub struct History {
    peers: Vec<Record>,
    first_ms: Option<i64>,
    last_ms: Option<i64>,
    listening: BTreeSet<u16>,
}

impl History {
    pub fn record(&mut self, now_ms: i64, listening: BTreeSet<u16>, seen: &[Seen]) {
        self.first_ms.get_or_insert(now_ms);
        self.last_ms = Some(now_ms);
        self.listening = listening;
        let mut grouped: BTreeMap<(bool, IpAddr, u16), (u32, u8)> = BTreeMap::new();
        for s in seen {
            let entry = grouped.entry((s.incoming, s.peer, s.port)).or_insert((0, s.state));
            entry.0 += 1;
            // An open socket says more than one opening or closing beside it.
            if s.state == ESTABLISHED || (entry.1 != ESTABLISHED && phase(s.state) == TcpPhase::Opening) {
                entry.1 = s.state;
            }
        }
        for r in &mut self.peers {
            r.now = 0;
            r.state = None;
        }
        for ((incoming, peer, port), (count, state)) in grouped {
            let record = match self.peers.iter_mut().find(|r| r.incoming == incoming && r.peer == peer && r.port == port) {
                Some(r) => r,
                None => {
                    self.peers.push(Record { incoming, peer, port, first_ms: now_ms, last_ms: now_ms, looks: 0, now: 0, state: None });
                    self.peers.last_mut().expect("just pushed")
                }
            };
            record.last_ms = now_ms;
            record.looks += 1;
            record.now = count;
            record.state = Some(state);
        }
        self.peers.retain(|r| now_ms - r.last_ms <= FORGET_MS);
        if self.peers.len() > KEEP_PEERS {
            self.peers.sort_by_key(|r| std::cmp::Reverse(r.last_ms));
            self.peers.truncate(KEEP_PEERS);
        }
    }

    fn peers(&self, name: impl Fn(IpAddr) -> PeerName) -> Vec<Peer> {
        let mut peers: Vec<Peer> = self
            .peers
            .iter()
            .map(|r| {
                let PeerName { kind, name, container_id } = name(r.peer);
                Peer {
                    direction: if r.incoming { Direction::In } else { Direction::Out },
                    kind,
                    name,
                    container_id,
                    address: r.peer.to_string(),
                    port: r.port,
                    protocol: protocol(r.port),
                    now: r.now,
                    phase: r.state.map(phase),
                    first_seen_ms: r.first_ms,
                    last_seen_ms: r.last_ms,
                    looks: r.looks,
                }
            })
            .collect();
        peers.sort_by(|a, b| {
            b.now.min(1).cmp(&a.now.min(1)).then(b.last_seen_ms.cmp(&a.last_seen_ms)).then(a.address.cmp(&b.address)).then(a.port.cmp(&b.port))
        });
        peers
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    In,
    Out,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PeerKind {
    /// Another container on this engine.
    Container,
    /// The engine's host, at a network's gateway: a published port, or a service on the host.
    Host,
    /// Anything else.
    Address,
}

struct PeerName {
    kind: PeerKind,
    name: Option<String>,
    container_id: Option<String>,
}

/// Names an address from what the engine knows.
fn name_peer(topo: &Topology, target: &ContainerFacts, ip: IpAddr) -> PeerName {
    let text = ip.to_string();
    if let Some(c) = topo.containers.iter().find(|c| c.id != target.id && c.ip_matches(&text)) {
        return PeerName { kind: PeerKind::Container, name: Some(c.name.clone()), container_id: Some(c.id.clone()) };
    }
    let gateway = |g: &Option<String>| g.as_deref() == Some(text.as_str());
    if target.attachments.iter().any(|a| gateway(&a.gateway)) || topo.networks.iter().any(|n| gateway(&n.gateway)) {
        return PeerName { kind: PeerKind::Host, name: None, container_id: None };
    }
    PeerName { kind: PeerKind::Address, name: None, container_id: None }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub direction: Direction,
    pub kind: PeerKind,
    pub name: Option<String>,
    pub container_id: Option<String>,
    pub address: String,
    pub port: u16,
    pub protocol: Option<&'static str>,
    /// Sockets open to it in the latest look; 0 once they've closed.
    pub now: u32,
    pub phase: Option<TcpPhase>,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub looks: u32,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Watching,
    Stopped,
    /// Network mode `none`.
    NetworkOff,
    /// Network mode `host`: its sockets are the engine host's.
    HostNetwork,
    /// The helper image isn't on the engine, and pulling it wasn't allowed yet.
    NeedsHelper,
    Unsupported,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsReport {
    pub status: Status,
    pub note: Option<String>,
    pub helper_image: String,
    pub interval_secs: u32,
    /// When the first and latest looks were.
    pub since_ms: Option<i64>,
    pub sampled_ms: Option<i64>,
    pub listening: Vec<u16>,
    pub peers: Vec<Peer>,
}

impl ConnectionsReport {
    fn with(status: Status, helper_image: &str) -> Self {
        ConnectionsReport {
            status,
            note: None,
            helper_image: helper_image.into(),
            interval_secs: INTERVAL_SECS,
            since_ms: None,
            sampled_ms: None,
            listening: Vec::new(),
            peers: Vec::new(),
        }
    }
}

// ───────────── Looking ─────────────

#[derive(Default)]
struct Watch {
    helper: Option<(String, Instant)>,
    topology: Option<(Instant, Topology)>,
    history: History,
    used: Option<Instant>,
}

type Shared = Arc<tokio::sync::Mutex<Watch>>;

static WATCHES: LazyLock<Mutex<HashMap<String, Shared>>> = LazyLock::new(Default::default);

/// One entry per engine and container. A remote engine of the same kind differs by its prefix.
fn key(backend: &Backend, id: &str) -> String {
    format!("{:?}|{}|{}", backend.kind, backend.prefix.join(" "), id)
}

fn watch(backend: &Backend, id: &str) -> Shared {
    let mut all = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, w| w.try_lock().map_or(true, |w| w.used.is_none_or(|t| t.elapsed() < FORGET_WATCH)));
    all.entry(key(backend, id)).or_default().clone()
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn helper_name() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{HELPER_PREFIX}conn-{:x}{:x}", nanos & 0xffff_ffff_ffff, NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

async fn remove_helper(backend: &Backend, name: &str) {
    if let Ok(args) = remove_args(backend.kind, name) {
        let _ = cli::capture(&backend.exe, &backend.argv(args), ACTION_TIMEOUT).await;
    }
}

async fn fresh_topology(w: &mut Watch, backend: &Backend, older_than: Duration) -> EngineResult<()> {
    if w.topology.as_ref().is_none_or(|(at, _)| at.elapsed() >= older_than) {
        w.topology = Some((Instant::now(), topology(backend).await?));
    }
    Ok(())
}

/// Starts a helper in the container's network, replacing one about to stop on its own. Returns
/// false when the helper image isn't there and pulling it wasn't allowed.
async fn ensure_helper(w: &mut Watch, backend: &Backend, target: &str, allow_pull: bool) -> EngineResult<bool> {
    if w.helper.as_ref().is_some_and(|(_, at)| at.elapsed() < HELPER_REFRESH) {
        return Ok(true);
    }
    let installed = backend.installed_helper_image().await?;
    if installed.is_none() && !allow_pull {
        return Ok(false);
    }
    let image = installed.unwrap_or_else(|| HELPER_PULL.into());
    if let Some((old, _)) = w.helper.take() {
        remove_helper(backend, &old).await;
    }
    let name = helper_name();
    let out = cli::capture(&backend.exe, &backend.argv(helper_args(backend.kind, &name, target, &image)?), ACTION_TIMEOUT).await?;
    if !out.success {
        remove_helper(backend, &name).await;
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    w.helper = Some((name, Instant::now()));
    Ok(true)
}

async fn read_tables(backend: &Backend, helper: &str) -> EngineResult<String> {
    let args = probe_args(helper, "cat /proc/net/tcp /proc/net/tcp6 2>/dev/null; true", &[])?;
    let out = cli::capture(&backend.exe, &backend.argv(args), LOOK_TIMEOUT).await?;
    if out.success { Ok(out.stdout) } else { Err(cli::command_error(&out.stderr, &out.stdout)) }
}

/// Looks at `id`'s connections once and returns everything seen since Quayside started looking.
pub async fn look(backend: &Backend, id: &str, allow_pull: bool) -> EngineResult<ConnectionsReport> {
    if backend.kind == EngineKind::WindowsContainers {
        let mut report = ConnectionsReport::with(Status::Unsupported, HELPER_PULL);
        report.note = Some(crate::engine::windows::NO_LINUX_HELPER.into());
        return Ok(report);
    }
    let shared = watch(backend, id);
    let mut w = shared.lock().await;
    w.used = Some(Instant::now());
    fresh_topology(&mut w, backend, TOPOLOGY_REFRESH).await?;
    if w.topology.as_ref().is_some_and(|(_, t)| t.find(id).is_none()) {
        fresh_topology(&mut w, backend, Duration::ZERO).await?;
    }
    let target =
        w.topology.as_ref().and_then(|(_, t)| t.find(id)).cloned().ok_or_else(|| EngineError::InvalidInput("That container no longer exists.".into()))?;

    let status = match target.network_mode.as_deref() {
        _ if !target.running => Some(Status::Stopped),
        Some("none") => Some(Status::NetworkOff),
        Some("host") => Some(Status::HostNetwork),
        _ => None,
    };
    if let Some(status) = status {
        if let Some((helper, _)) = w.helper.take() {
            remove_helper(backend, &helper).await;
        }
        let shown = report(&w, &target, status);
        // A restarted container gets a new address, so names are read again when it's back.
        w.topology = None;
        return Ok(shown);
    }

    if !ensure_helper(&mut w, backend, &target.id, allow_pull).await? {
        return Ok(report(&w, &target, Status::NeedsHelper));
    }
    let helper = w.helper.as_ref().map(|(h, _)| h.clone()).expect("ensured");
    let tables = match read_tables(backend, &helper).await {
        Ok(text) => text,
        Err(_) => {
            // The helper stopped (the container restarted, or the engine removed it); start another.
            w.helper = None;
            ensure_helper(&mut w, backend, &target.id, allow_pull).await?;
            let helper = w.helper.as_ref().map(|(h, _)| h.clone()).expect("ensured");
            read_tables(backend, &helper).await?
        }
    };
    let (listening, seen) = classify(&parse_tables(&tables));
    w.history.record(now_ms(), listening, &seen);

    let unknown = seen.iter().any(|s| {
        let topo = &w.topology.as_ref().expect("read above").1;
        name_peer(topo, &target, s.peer).kind == PeerKind::Address && is_private(s.peer)
    });
    if unknown {
        fresh_topology(&mut w, backend, TOPOLOGY_RETRY).await?;
    }
    Ok(report(&w, &target, Status::Watching))
}

/// Addresses a container on this engine could have.
fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn report(w: &Watch, target: &ContainerFacts, status: Status) -> ConnectionsReport {
    let mut report = ConnectionsReport::with(status, HELPER_PULL);
    report.since_ms = w.history.first_ms;
    report.sampled_ms = w.history.last_ms;
    report.listening = w.history.listening.iter().copied().collect();
    report.peers = match &w.topology {
        Some((_, topo)) => w.history.peers(|ip| name_peer(topo, target, ip)),
        None => w.history.peers(|_| PeerName { kind: PeerKind::Address, name: None, container_id: None }),
    };
    report
}

/// Removes the container's helper now, when its tab closes. What was seen is kept.
pub async fn stop(backend: &Backend, id: &str) {
    let shared = {
        let all = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(&key(backend, id)).cloned()
    };
    if let Some(shared) = shared {
        let mut w = shared.lock().await;
        if let Some((helper, _)) = w.helper.take() {
            remove_helper(backend, &helper).await;
        }
    }
}

#[crate::telemetry::command]
pub async fn container_connections(state: State<'_, AppState>, engine: EngineKind, id: String, allow_pull: bool) -> EngineResult<ConnectionsReport> {
    look(&state.backend_for(engine)?, &id, allow_pull).await
}

#[crate::telemetry::command]
pub async fn container_connections_stop(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<()> {
    stop(&state.backend_for(engine)?, &id).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netdiag::facts::{Attachment, NetworkFacts};

    /// `cat /proc/net/tcp /proc/net/tcp6` in an api container: it listens on 3000 (IPv4) and
    /// 8080 (IPv6), web at 172.20.0.4 has two requests open to 3000, one closing, and api has a
    /// connection open to postgres at 172.20.0.2 and one closing to an outside address on 443,
    /// plus one to itself on 127.0.0.1.
    const TABLES: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 19422 1 0000000000000000 100 0 0 10 0
   1: 030014AC:0BB8 040014AC:C350 01 00000000:00000000 00:00000000 00000000     0        0 19501 1 0000000000000000 20 4 30 10 -1
   2: 030014AC:0BB8 040014AC:C351 01 00000000:00000000 00:00000000 00000000     0        0 19502 1 0000000000000000 20 4 30 10 -1
   3: 030014AC:0BB8 040014AC:C352 06 00000000:00000000 03:00000F9F 00000000     0        0 0 3 0000000000000000
   4: 030014AC:9C40 020014AC:1538 01 00000000:00000000 00:00000000 00000000     0        0 19600 1 0000000000000000 20 4 30 10 -1
   5: 030014AC:9C41 2214D8AC:01BB 06 00000000:00000000 03:00000F9F 00000000     0        0 0 3 0000000000000000
   6: 0100007F:9C42 0100007F:0BB8 01 00000000:00000000 00:00000000 00000000     0        0 19700 1 0000000000000000 20 4 30 10 -1
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 19423 1 0000000000000000 100 0 0 10 0
   1: 0000000000000000FFFF0000030014AC:1F90 0000000000000000FFFF0000050014AC:D000 01 00000000:00000000 00:00000000 00000000     0        0 19800 1 0000000000000000 20 4 30 10 -1
";

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn reads_both_tables() {
        let sockets = parse_tables(TABLES);
        assert_eq!(sockets.len(), 9);
        assert_eq!(sockets[0], Socket { local: ip("0.0.0.0"), local_port: 3000, remote: ip("0.0.0.0"), remote_port: 0, state: LISTEN });
        assert_eq!((sockets[1].local, sockets[1].remote, sockets[1].remote_port), (ip("172.20.0.3"), ip("172.20.0.4"), 50000));
        assert_eq!((sockets[5].remote, sockets[5].remote_port), (ip("172.216.20.34"), 443));
        assert_eq!(sockets[7].local, ip("::"));
        assert_eq!((sockets[8].local, sockets[8].remote), (ip("172.20.0.3"), ip("172.20.0.5")), "IPv4 in tcp6 reads as IPv4");
        assert_eq!(endpoint("20010DB8000000000000000000000001:0050"), Some((ip("b80d:120::100:0"), 80)), "each word in its own byte order");
        assert!(parse_tables("garbage\n   0: ZZ:1 00:0 01\n").is_empty());
    }

    #[test]
    fn tells_incoming_from_outgoing() {
        let (listening, seen) = classify(&parse_tables(TABLES));
        assert_eq!(listening.into_iter().collect::<Vec<_>>(), [3000, 8080]);
        let incoming: Vec<_> = seen.iter().filter(|s| s.incoming).map(|s| (s.peer, s.port)).collect();
        assert_eq!(incoming, [(ip("172.20.0.4"), 3000), (ip("172.20.0.4"), 3000), (ip("172.20.0.4"), 3000), (ip("172.20.0.5"), 8080)]);
        let outgoing: Vec<_> = seen.iter().filter(|s| !s.incoming).map(|s| (s.peer, s.port)).collect();
        assert_eq!(outgoing, [(ip("172.20.0.2"), 5432), (ip("172.216.20.34"), 443)], "its connection to itself is left out");
    }

    fn container(id: &str, name: &str, ip: &str) -> ContainerFacts {
        ContainerFacts {
            id: id.into(),
            name: name.into(),
            running: true,
            attachments: vec![Attachment { network: "shop_default".into(), ip: Some(format!("{ip}/16")), gateway: Some("172.20.0.1".into()), aliases: vec![] }],
            ..Default::default()
        }
    }

    #[test]
    fn keeps_what_it_saw_and_names_each_peer() {
        let topo = Topology {
            kind: EngineKind::Docker,
            containers: vec![
                container("a1", "shop-api-1", "172.20.0.3"),
                container("w1", "shop-web-1", "172.20.0.4"),
                container("d1", "shop-db-1", "172.20.0.2"),
            ],
            networks: vec![NetworkFacts { name: "shop_default".into(), gateway: Some("172.20.0.1".into()), ..Default::default() }],
        };
        let api = topo.containers[0].clone();
        let mut history = History::default();
        let (listening, seen) = classify(&parse_tables(TABLES));
        history.record(1_000, listening.clone(), &seen);
        // The next look: web's requests are done, and this computer calls 3000 through a published port.
        let later = vec![
            Seen { incoming: false, peer: ip("172.20.0.2"), port: 5432, state: ESTABLISHED },
            Seen { incoming: true, peer: ip("172.20.0.1"), port: 3000, state: 0x03 },
        ];
        history.record(6_000, listening, &later);

        let peers = history.peers(|ip| name_peer(&topo, &api, ip));
        let row = |dir: Direction, address: &str, port: u16| peers.iter().find(|p| p.direction == dir && p.address == address && p.port == port).unwrap();

        let db = row(Direction::Out, "172.20.0.2", 5432);
        assert_eq!((db.kind, db.name.as_deref(), db.container_id.as_deref()), (PeerKind::Container, Some("shop-db-1"), Some("d1")));
        assert_eq!((db.now, db.phase, db.protocol, db.looks, db.first_seen_ms, db.last_seen_ms), (1, Some(TcpPhase::Open), Some("postgres"), 2, 1_000, 6_000));

        let web = row(Direction::In, "172.20.0.4", 3000);
        assert_eq!((web.name.as_deref(), web.now, web.phase, web.last_seen_ms), (Some("shop-web-1"), 0, None, 1_000), "closed since, and remembered");

        let host = row(Direction::In, "172.20.0.1", 3000);
        assert_eq!((host.kind, host.phase), (PeerKind::Host, Some(TcpPhase::Opening)));

        let outside = row(Direction::Out, "172.216.20.34", 443);
        assert_eq!((outside.kind, outside.protocol), (PeerKind::Address, Some("https")));

        assert_eq!(peers.iter().take_while(|p| p.now > 0).count(), 2, "open now comes first");
        assert_eq!(history.first_ms, Some(1_000));
    }

    #[test]
    fn counts_every_socket_and_prefers_the_open_one() {
        let mut history = History::default();
        let peer = ip("10.0.0.9");
        let seen = [0x06, ESTABLISHED, 0x06].map(|state| Seen { incoming: true, peer, port: 80, state });
        history.record(0, BTreeSet::from([80]), &seen);
        let peers = history.peers(|_| PeerName { kind: PeerKind::Address, name: None, container_id: None });
        assert_eq!((peers.len(), peers[0].now, peers[0].phase), (1, 3, Some(TcpPhase::Open)));
    }

    #[test]
    fn forgets_old_peers_and_keeps_a_bounded_list() {
        let mut history = History::default();
        let many: Vec<Seen> = (0..KEEP_PEERS as u16 + 50).map(|i| Seen { incoming: false, peer: ip("10.0.0.1"), port: 1000 + i, state: ESTABLISHED }).collect();
        history.record(0, BTreeSet::new(), &many);
        assert_eq!(history.peers.len(), KEEP_PEERS);
        history.record(FORGET_MS + 1, BTreeSet::new(), &[Seen { incoming: false, peer: ip("10.0.0.2"), port: 80, state: ESTABLISHED }]);
        assert_eq!(history.peers.len(), 1, "a day without a sighting forgets a peer");
    }

    crate::live::on_every_engine!(live_connections);

    /// A server listening on 7000 and a client holding a connection to it: each sees the other.
    async fn live_connections(b: Backend) {
        use crate::live::{ALPINE, ensure_image, named, run};
        ensure_image(&b, ALPINE).await;
        let (server, client) = (named("srv"), named("cli"));
        run(&b, &["run", "-d", "--name", &server, ALPINE, "sh", "-c", "sleep 3600 | nc -l -p 7000"]).await;

        let wait_for = |id: String, check: fn(&ConnectionsReport) -> bool| {
            let b = b.clone();
            async move {
                let mut last = None;
                for _ in 0..30 {
                    let report = look(&b, &id, true).await.unwrap();
                    if check(&report) {
                        return report;
                    }
                    last = Some(report);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                panic!("never saw it: {last:#?}");
            }
        };
        let listening = wait_for(server.clone(), |r| r.listening.contains(&7000)).await;
        assert_eq!(listening.status, Status::Watching);

        let topo = topology(&b).await.unwrap();
        let address = topo.find(&server).and_then(|c| c.attachments.iter().find_map(|a| a.ip.clone())).expect("the server has an address");
        let address = address.split('/').next().unwrap().to_string();
        run(&b, &["run", "-d", "--name", &client, ALPINE, "sh", "-c", &format!("sleep 3600 | nc {address} 7000")]).await;

        let to_server = wait_for(client.clone(), |r| r.peers.iter().any(|p| p.direction == Direction::Out && p.port == 7000 && p.now > 0)).await;
        let out = to_server.peers.iter().find(|p| p.port == 7000).unwrap();
        assert_eq!((out.kind, out.name.as_deref(), out.address.as_str()), (PeerKind::Container, Some(server.as_str()), address.as_str()), "{to_server:#?}");

        let from_client = wait_for(server.clone(), |r| r.peers.iter().any(|p| p.direction == Direction::In && p.port == 7000 && p.now > 0)).await;
        let inbound = from_client.peers.iter().find(|p| p.direction == Direction::In).unwrap();
        assert_eq!((inbound.kind, inbound.name.as_deref()), (PeerKind::Container, Some(client.as_str())), "{from_client:#?}");

        stop(&b, &server).await;
        stop(&b, &client).await;
        let left: Vec<String> = b.containers().await.unwrap().into_iter().map(|c| c.name).filter(|n| n.starts_with(&format!("{HELPER_PREFIX}conn-"))).collect();
        assert!(left.is_empty(), "helpers left behind: {left:?}");
    }
}
