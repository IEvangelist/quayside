//! The port a forward listens on here: the host's own port when it's free on this computer's
//! loopback addresses, else the next free one above it. A port is free when no program listens on
//! it at any address (the OS's socket tables say, `endpoints::owners`) and both loopback addresses
//! take it. A port the system keeps from programs below 1024 moves up by 8000: 80 to 8080, 443 to
//! 8443, as people already expect.

use std::{
    io::ErrorKind,
    net::{Ipv4Addr, Ipv6Addr, TcpListener},
    sync::OnceLock,
};

use serde::Serialize;

/// The most ports tried for one forward. Windows reserves ports in blocks of up to a few hundred.
pub const MAX_TRIES: usize = 256;
/// How far a port the system keeps from programs moves: 80 to 8080.
const PRIVILEGED_STEP: u16 = 8000;

/// Why a forward listens on another port than the host's.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Moved {
    /// Another program listens on it here.
    Taken,
    /// Another of Quayside's forwards has it.
    Forwarded,
    /// The system keeps it from programs: Windows reserved it, or it's below 1024 on Linux.
    Reserved,
}

/// Whether this computer can listen on IPv6's loopback, `[::1]`.
pub fn ipv6_loopback() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok())
}

/// What binding the port on each loopback address says, right now.
fn bind(port: u16, ipv6: bool) -> Option<Moved> {
    let why = |e: std::io::Error| if e.kind() == ErrorKind::PermissionDenied { Moved::Reserved } else { Moved::Taken };
    if let Err(e) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        return Some(why(e));
    }
    if ipv6 && let Err(e) = TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
        return Some(why(e));
    }
    None
}

/// The ports `choose` may try for `wanted`, in order, for asking the OS who holds them in one go.
pub fn candidates(wanted: u16) -> Vec<u16> {
    let mut out: Vec<u16> = (wanted..=u16::MAX).take(MAX_TRIES).collect();
    if wanted < 1024 {
        out.truncate(MAX_TRIES / 2);
        out.extend((wanted + PRIVILEGED_STEP..=u16::MAX).take(MAX_TRIES / 2));
    }
    out
}

/// Picks the port for a forward of the host's `wanted` port: `wanted` when it's free, else the
/// next free one above it. `ours` are other forwards' ports and `held` the ports programs listen
/// on, at any address. Returns the port and why it isn't `wanted`.
pub fn choose(wanted: u16, ours: &[u16], held: &[u16], ipv6: bool) -> Option<(u16, Option<Moved>)> {
    choose_with(wanted, ours, held, |port| bind(port, ipv6))
}

fn choose_with(wanted: u16, ours: &[u16], held: &[u16], mut bind: impl FnMut(u16) -> Option<Moved>) -> Option<(u16, Option<Moved>)> {
    if wanted == 0 {
        return None;
    }
    let mut first = None;
    let mut port = wanted;
    for _ in 0..MAX_TRIES {
        let why = if ours.contains(&port) {
            Some(Moved::Forwarded)
        } else if held.contains(&port) {
            Some(Moved::Taken)
        } else {
            bind(port)
        };
        let Some(why) = why else { return Some((port, first)) };
        first.get_or_insert(why);
        port = if why == Moved::Reserved && port < 1024 { port + PRIVILEGED_STEP } else { port.checked_add(1)? };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_port_when_its_free_and_the_next_free_one_when_it_isnt() {
        let free = |_| None;
        assert_eq!(choose_with(8080, &[], &[], free), Some((8080, None)));
        assert_eq!(choose_with(8080, &[], &[8080, 8081], free), Some((8082, Some(Moved::Taken))), "programs listening at any address count");
        assert_eq!(choose_with(8080, &[8080], &[], free), Some((8081, Some(Moved::Forwarded))));
        assert_eq!(choose_with(8080, &[8081], &[8080], free), Some((8082, Some(Moved::Taken))), "the reason is the host's own port's");
        let reserved = |port: u16| (port < 1024 || (50000..50100).contains(&port)).then_some(Moved::Reserved);
        assert_eq!(choose_with(80, &[], &[], reserved), Some((8080, Some(Moved::Reserved))), "80 becomes 8080");
        assert_eq!(choose_with(443, &[], &[8443], reserved), Some((8444, Some(Moved::Reserved))));
        assert_eq!(choose_with(50010, &[], &[], reserved), Some((50100, Some(Moved::Reserved))), "past a range Windows reserved");
        assert_eq!(choose_with(65535, &[], &[65535], free), None, "nothing above the last port");
        assert_eq!(choose_with(0, &[], &[], free), None);
        assert_eq!(choose_with(9000, &[], &[], |_| Some(Moved::Taken)), None, "gives up rather than scan every port");
    }

    #[test]
    fn a_port_a_program_listens_on_here_is_taken() {
        let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let (chosen, moved) = choose(port, &[], &[], false).unwrap();
        assert!(chosen > port, "{chosen} after {port}");
        assert_eq!(moved, Some(Moved::Taken));
        drop(held);
        assert_eq!(choose(port, &[], &[], false), Some((port, None)), "free again once it's let go");
    }

    #[test]
    fn candidates_cover_the_tries_in_order() {
        let list = candidates(8080);
        assert_eq!(list.len(), MAX_TRIES);
        assert_eq!((list[0], list[1]), (8080, 8081));
        let low = candidates(80);
        assert_eq!(low.len(), MAX_TRIES);
        assert!(low.contains(&80) && low.contains(&8080));
        assert_eq!(candidates(65530), [65530, 65531, 65532, 65533, 65534, 65535], "the last ports, once each");
    }
}
