//! Which program holds a host port. Windows answers from its own socket tables
//! (`GetExtendedTcpTable` and `GetExtendedUdpTable`), with each program's name from a ToolHelp
//! snapshot, so it runs nothing and needs no administrator rights. macOS asks `lsof` and Linux
//! `ss`; both name only the current user's programs, so a port someone else's program holds shows
//! without a name.

use std::{collections::BTreeSet, sync::LazyLock};

use regex::Regex;
use serde::Serialize;

use super::Protocol;
use crate::engine::error::EngineResult;

/// The most ports one call asks about.
pub const MAX_PORTS: usize = 256;

#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
static SS_USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\("([^"]+)",pid=(\d+)"#).expect("ss users pattern"));

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub port: u16,
    pub protocol: Protocol,
    /// The address it listens on, as the OS reports it: `0.0.0.0`, `::`, `127.0.0.1`, or `*` for
    /// every address.
    pub address: String,
    pub pid: Option<u32>,
    /// The program's file name, such as `node.exe`, when the OS says.
    pub process: Option<String>,
    /// What Quayside knows the program to be.
    pub role: Option<Role>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// An engine's port forwarder: Docker Desktop's backend, WSL's relay, Podman's gvproxy,
    /// docker-proxy or rootlessport.
    Engine,
    /// `kubectl port-forward`.
    Kubectl,
    /// Windows itself: the System process, which holds ports for HTTP.sys and kernel services.
    System,
}

/// What Quayside knows a program to be, by its name.
pub fn role_of(process: &str) -> Option<Role> {
    let name = process.trim().to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    match name {
        "com.docker.backend"
        | "com.docker.vpnkit"
        | "com.docker.proxy"
        | "vpnkit"
        | "vpnkit-bridge"
        | "docker-proxy"
        | "wslrelay"
        | "wslservice"
        | "wslhost"
        | "gvproxy"
        | "win-sshproxy"
        | "rootlessport"
        | "rootlessport-child"
        | "slirp4netns"
        | "pasta"
        | "pasta.avx2"
        | "orbstack helper"
        | "limactl"
        | "container-apiserver"
        | "container-runtime-linux" => Some(Role::Engine),
        "kubectl" => Some(Role::Kubectl),
        "system" => Some(Role::System),
        _ => None,
    }
}

/// A listening TCP socket or a bound UDP one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Socket {
    pub protocol: Protocol,
    pub address: String,
    pub port: u16,
    pub pid: Option<u32>,
    pub process: Option<String>,
}

/// The programs listening on each of `ports`, sorted by port.
pub async fn owners(ports: &[u16]) -> EngineResult<Vec<Owner>> {
    let wanted: BTreeSet<u16> = ports.iter().copied().filter(|p| *p != 0).collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    Ok(keep(listening().await?, &wanted))
}

fn keep(sockets: Vec<Socket>, wanted: &BTreeSet<u16>) -> Vec<Owner> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<Owner> = sockets
        .into_iter()
        .filter(|s| wanted.contains(&s.port) && seen.insert((s.port, s.protocol, s.address.clone(), s.pid)))
        .map(|s| Owner { role: s.process.as_deref().and_then(role_of), port: s.port, protocol: s.protocol, address: s.address, pid: s.pid, process: s.process })
        .collect();
    out.sort_by(|a, b| (a.port, a.protocol, &a.address, a.pid).cmp(&(b.port, b.protocol, &b.address, b.pid)));
    out
}

#[cfg(windows)]
async fn listening() -> EngineResult<Vec<Socket>> {
    use crate::engine::error::EngineError;
    tokio::task::spawn_blocking(windows::listening)
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?
        .map_err(|e| EngineError::Io(format!("Couldn't read which programs hold ports: {e}")))
}

#[cfg(target_os = "macos")]
async fn listening() -> EngineResult<Vec<Socket>> {
    use crate::engine::{cli, error::EngineError};
    let lsof = cli::find_executable("lsof", &["/usr/sbin/lsof"])
        .ok_or_else(|| EngineError::Io("lsof isn't on this Mac, so Quayside can't tell which program holds a port.".into()))?;
    let args = crate::engine::strings(&["+c", "0", "-nP", "-iTCP", "-sTCP:LISTEN", "-iUDP", "-FpcPn"]);
    // lsof exits with 1 when nothing matched, which isn't a failure here.
    let out = cli::capture(&lsof, &args, std::time::Duration::from_secs(5)).await?;
    Ok(parse_lsof(&out.stdout))
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn listening() -> EngineResult<Vec<Socket>> {
    use crate::engine::{cli, error::EngineError};
    let ss = cli::find_executable("ss", &["/usr/sbin/ss", "/usr/bin/ss", "/sbin/ss", "/bin/ss"])
        .ok_or_else(|| EngineError::Io("ss (from iproute2) isn't installed, so Quayside can't tell which program holds a port.".into()))?;
    let out = cli::capture(&ss, &crate::engine::strings(&["-H", "-tuln", "-p"]), std::time::Duration::from_secs(5)).await?;
    Ok(parse_ss(&out.stdout))
}

/// `127.0.0.1:3000`, `[::1]:3000`, `*:8080` or `127.0.0.53%lo:53` as an address and a port.
#[cfg_attr(windows, allow(dead_code))]
fn host_port(text: &str) -> Option<(String, u16)> {
    let (host, port) = text.trim().rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let host = host.split('%').next().unwrap_or(host).trim_matches(['[', ']']);
    (!host.is_empty()).then(|| (host.to_string(), port))
}

/// `lsof -FpcPn`: a `p` line per process, its `c` command, then each file's `P` protocol and `n`
/// address. Connected UDP sockets (`n…->…`) aren't listening.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_lsof(text: &str) -> Vec<Socket> {
    let mut out = Vec::new();
    let (mut pid, mut process, mut protocol) = (None, None, None);
    for line in text.lines() {
        let mut chars = line.chars();
        let Some(tag) = chars.next() else { continue };
        let value = chars.as_str();
        match tag {
            'p' => {
                pid = value.trim().parse().ok();
                process = None;
                protocol = None;
            }
            'c' => process = Some(value.trim().to_string()).filter(|p| !p.is_empty()),
            'f' => protocol = None,
            'P' => protocol = Protocol::parse(value).filter(|_| !value.trim().is_empty()),
            'n' if !value.contains("->") => {
                if let (Some(protocol), Some((address, port))) = (protocol, host_port(value)) {
                    out.push(Socket { protocol, address, port, pid, process: process.clone() });
                }
            }
            _ => {}
        }
    }
    out
}

/// `ss -H -tuln -p`: netid, state, the queues, the local and peer addresses, then the programs.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
pub fn parse_ss(text: &str) -> Vec<Socket> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 {
            continue;
        }
        let (Some(protocol), Some((address, port))) = (Protocol::parse(fields[0]).filter(|_| !fields[0].is_empty()), host_port(fields[4])) else { continue };
        let users = fields[6..].join(" ");
        let user = SS_USER.captures(&users);
        out.push(Socket {
            protocol,
            address,
            port,
            pid: user.as_ref().and_then(|c| c.get(2)).and_then(|p| p.as_str().parse().ok()),
            process: user.as_ref().and_then(|c| c.get(1)).map(|p| p.as_str().to_string()),
        });
    }
    out
}

#[cfg(windows)]
mod windows {
    use std::{
        collections::HashMap,
        io,
        net::{Ipv4Addr, Ipv6Addr},
        ptr,
    };

    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, INVALID_HANDLE_VALUE, NO_ERROR},
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID,
            TCP_TABLE_OWNER_PID_LISTENER, UDP_TABLE_OWNER_PID,
        },
        Networking::WinSock::{AF_INET, AF_INET6},
        System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
    };

    use super::{Protocol, Socket};

    /// Every listening TCP socket and bound UDP socket, with the program that owns each.
    pub fn listening() -> io::Result<Vec<Socket>> {
        let socket =
            |protocol, address: String, port: u32, pid: u32| Socket { protocol, address, port: u16::from_be(port as u16), pid: Some(pid), process: None };
        let mut sockets = Vec::new();
        // SAFETY (each fetch): `buf` is null or holds `size` writable bytes, as the API requires.
        for row in table::<MIB_TCPROW_OWNER_PID>(|buf, size| unsafe { GetExtendedTcpTable(buf, size, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_LISTENER, 0) })? {
            sockets.push(socket(Protocol::Tcp, Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(), row.dwLocalPort, row.dwOwningPid));
        }
        for row in table::<MIB_TCP6ROW_OWNER_PID>(|buf, size| unsafe { GetExtendedTcpTable(buf, size, 0, AF_INET6 as u32, TCP_TABLE_OWNER_PID_LISTENER, 0) })? {
            sockets.push(socket(Protocol::Tcp, Ipv6Addr::from(row.ucLocalAddr).to_string(), row.dwLocalPort, row.dwOwningPid));
        }
        for row in table::<MIB_UDPROW_OWNER_PID>(|buf, size| unsafe { GetExtendedUdpTable(buf, size, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0) })? {
            sockets.push(socket(Protocol::Udp, Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(), row.dwLocalPort, row.dwOwningPid));
        }
        for row in table::<MIB_UDP6ROW_OWNER_PID>(|buf, size| unsafe { GetExtendedUdpTable(buf, size, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0) })? {
            sockets.push(socket(Protocol::Udp, Ipv6Addr::from(row.ucLocalAddr).to_string(), row.dwLocalPort, row.dwOwningPid));
        }
        let names = process_names();
        for s in &mut sockets {
            s.process = s.pid.and_then(|pid| names.get(&pid).cloned());
        }
        Ok(sockets)
    }

    /// Reads one of the socket tables, growing the buffer until it fits: a count, then the rows.
    fn table<R: Copy>(fetch: impl Fn(*mut core::ffi::c_void, *mut u32) -> u32) -> io::Result<Vec<R>> {
        let mut size: u32 = 0;
        // u64s keep the buffer aligned for any row.
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..8 {
            let out = if buf.is_empty() { ptr::null_mut() } else { buf.as_mut_ptr().cast() };
            match fetch(out, &mut size) {
                NO_ERROR if buf.is_empty() => return Ok(Vec::new()),
                NO_ERROR => return Ok(rows(&buf)),
                ERROR_INSUFFICIENT_BUFFER => {
                    buf = vec![0u64; (size as usize).div_ceil(8) + 1];
                    size = u32::try_from(buf.len() * 8).unwrap_or(u32::MAX);
                }
                code => return Err(io::Error::from_raw_os_error(code as i32)),
            }
        }
        Err(io::Error::other("the socket table kept growing while Quayside read it"))
    }

    /// The rows after a table's count, as many as the count says and the buffer holds.
    fn rows<R: Copy>(buf: &[u64]) -> Vec<R> {
        let bytes = buf.len() * 8;
        // The rows follow the count at their own alignment.
        let offset = 4usize.max(align_of::<R>());
        if bytes < offset {
            return Vec::new();
        }
        // SAFETY: the buffer holds at least the four bytes of the count.
        let count = unsafe { ptr::read_unaligned(buf.as_ptr().cast::<u32>()) } as usize;
        let fits = (bytes - offset) / size_of::<R>();
        let base = buf.as_ptr().cast::<u8>();
        (0..count.min(fits))
            // SAFETY: row `i` lies inside the buffer, which the API filled with rows of type `R`.
            .map(|i| unsafe { ptr::read_unaligned(base.add(offset + i * size_of::<R>()).cast::<R>()) })
            .collect()
    }

    /// Every running program's file name, by process ID.
    fn process_names() -> HashMap<u32, String> {
        let mut names = HashMap::new();
        // SAFETY: takes a snapshot of the process list; the handle is closed below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return names;
        }
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        // SAFETY: `snapshot` is open and `entry` says its own size, as the API requires.
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            names.insert(entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..len]));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        // SAFETY: the snapshot handle from CreateToolhelp32Snapshot, closed once.
        unsafe { CloseHandle(snapshot) };
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `lsof +c 0 -nP -iTCP -sTCP:LISTEN -iUDP -FpcPn` on macOS, and `ss -H -tuln -p` on Linux.
    const LSOF: &str = include_str!("../../tests/fixtures/endpoints/lsof.txt");
    const SS: &str = include_str!("../../tests/fixtures/endpoints/ss.txt");

    fn socket(protocol: Protocol, address: &str, port: u16, pid: Option<u32>, process: Option<&str>) -> Socket {
        Socket { protocol, address: address.into(), port, pid, process: process.map(str::to_string) }
    }

    #[test]
    fn lsof_names_each_listening_program() {
        assert_eq!(
            parse_lsof(LSOF),
            [
                socket(Protocol::Tcp, "*", 8080, Some(612), Some("OrbStack Helper")),
                socket(Protocol::Tcp, "::", 8080, Some(612), Some("OrbStack Helper")),
                socket(Protocol::Tcp, "127.0.0.1", 3000, Some(3301), Some("node")),
                socket(Protocol::Tcp, "::1", 3000, Some(3301), Some("node")),
                socket(Protocol::Udp, "*", 5353, Some(88), Some("mDNSResponder")),
                socket(Protocol::Tcp, "127.0.0.1", 5432, Some(501), Some("com.docker.backend")),
            ]
        );
    }

    #[test]
    fn ss_names_the_programs_it_may_see() {
        assert_eq!(
            parse_ss(SS),
            [
                socket(Protocol::Tcp, "0.0.0.0", 8080, Some(2211), Some("docker-proxy")),
                socket(Protocol::Tcp, "::", 8080, Some(2218), Some("docker-proxy")),
                socket(Protocol::Tcp, "127.0.0.1", 3000, Some(4812), Some("node")),
                socket(Protocol::Tcp, "127.0.0.53", 53, None, None),
                socket(Protocol::Udp, "0.0.0.0", 5353, Some(901), Some("avahi-daemon")),
                socket(Protocol::Tcp, "*", 9090, Some(5120), Some("rootlessport")),
                socket(Protocol::Tcp, "fe80::1", 22, None, None),
            ]
        );
    }

    #[test]
    fn owners_keep_the_ports_asked_about_once_each_with_what_they_are() {
        let found = keep(parse_ss(SS), &BTreeSet::from([8080, 3000, 1234]));
        let shown: Vec<(u16, &str, Option<&str>, Option<Role>)> = found.iter().map(|o| (o.port, o.address.as_str(), o.process.as_deref(), o.role)).collect();
        assert_eq!(
            shown,
            [
                (3000, "127.0.0.1", Some("node"), None),
                (8080, "0.0.0.0", Some("docker-proxy"), Some(Role::Engine)),
                (8080, "::", Some("docker-proxy"), Some(Role::Engine))
            ]
        );
        assert_eq!(role_of("wslrelay.exe"), Some(Role::Engine));
        assert_eq!(role_of("com.docker.backend.exe"), Some(Role::Engine));
        assert_eq!(role_of("kubectl.exe"), Some(Role::Kubectl));
        assert_eq!(role_of("System"), Some(Role::System));
        assert_eq!(role_of("node.exe"), None);
    }

    /// A port this test listens on, found with this test's own process ID. Linux and macOS name it
    /// with `ss` and `lsof`, which CI's runners have.
    #[tokio::test]
    async fn a_listening_port_is_found_with_its_program() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let found = match owners(&[port]).await {
            Ok(found) => found,
            Err(e) if !cfg!(windows) => return eprintln!("skipped: {e}"),
            Err(e) => panic!("{e}"),
        };
        let mine = found.iter().find(|o| o.protocol == Protocol::Tcp && o.address == "127.0.0.1").unwrap_or_else(|| panic!("{found:?}"));
        assert_eq!(mine.pid, Some(std::process::id()));
        assert!(mine.process.as_deref().is_some_and(|p| p.starts_with("quayside")), "{mine:?}");
        drop(listener);
    }
}
