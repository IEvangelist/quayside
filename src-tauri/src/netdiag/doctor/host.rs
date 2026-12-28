//! What this computer says about the path out: its own name lookups and connections, its network
//! adapters and DNS servers, WSL's network settings, and the Hyper-V firewall in front of WSL's
//! VMs. Reading that firewall needs no administrator rights on current Windows; where Windows
//! won't say, the step says so and how to check by hand. Nothing here asks for elevation.

use std::{
    io,
    net::IpAddr,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::sync::Notify;

use super::checks::Answer;
use crate::{locks::LockExt, netdiag::trace::Connection};

/// Looks `host` up the way this computer's programs do (getaddrinfo), IPv4 first.
pub async fn lookup(host: &str, limit: Duration) -> Answer {
    let started = Instant::now();
    let found = tokio::time::timeout(limit, tokio::net::lookup_host((host, 443))).await;
    let elapsed_ms = Some(started.elapsed().as_millis() as u64);
    match found {
        Ok(Ok(found)) => {
            let mut all: Vec<IpAddr> = found.map(|a| a.ip()).collect();
            all.sort_by_key(IpAddr::is_ipv6);
            let mut addresses: Vec<String> = Vec::new();
            for ip in all.into_iter().map(|ip| ip.to_string()) {
                if !addresses.contains(&ip) {
                    addresses.push(ip);
                }
            }
            Answer { addresses, elapsed_ms, ..Answer::default() }
        }
        Ok(Err(e)) => Answer { error: Some(lookup_error(&e)), elapsed_ms, ..Answer::default() },
        Err(_) => {
            Answer { error: Some(format!("This computer's DNS server didn't answer within {} seconds.", limit.as_secs())), elapsed_ms, ..Answer::default() }
        }
    }
}

/// A failed lookup in words. Windows and glibc word these differently, so both are read.
pub fn lookup_error(e: &io::Error) -> String {
    let text = e.to_string().to_ascii_lowercase();
    if text.contains("11001") || text.contains("no such host") || text.contains("not known") || text.contains("nodename nor servname") {
        "The name doesn't exist.".into()
    } else if text.contains("11002") || text.contains("temporary") || text.contains("try again") {
        "The DNS server didn't answer.".into()
    } else {
        e.to_string()
    }
}

/// Opens a TCP connection from this computer and closes it.
pub async fn connect(host: &str, port: u16, limit: Duration) -> (Connection, u64) {
    let started = Instant::now();
    let result = tokio::time::timeout(limit, tokio::net::TcpStream::connect((host, port))).await;
    let connection = match result {
        Ok(Ok(_)) => Connection::Open,
        Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => Connection::Refused,
        Ok(Err(e)) if e.kind() == io::ErrorKind::TimedOut => Connection::TimedOut,
        Ok(Err(e)) => Connection::Error(e.to_string()),
        Err(_) => Connection::TimedOut,
    };
    (connection, started.elapsed().as_millis() as u64)
}

// ───────────── Adapters and DNS servers ─────────────

/// One of this computer's network adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// "Wi-Fi", "Ethernet 4".
    pub name: String,
    pub mtu: u32,
    pub up: bool,
    pub dns: Vec<String>,
    /// Lower is preferred.
    pub metric: u32,
    /// The VPN behind it, from its name, description and type (`subnets::routes::vpn_of`).
    pub vpn: Option<String>,
}

/// This computer's adapters, preferred first. Windows only; elsewhere, none.
pub fn adapters() -> Vec<Adapter> {
    #[cfg(windows)]
    {
        let mut found = windows::adapters().unwrap_or_default();
        found.sort_by_key(|a| (!a.up, a.metric));
        found
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// The DNS servers this computer asks, IPv4 first: from its adapters on Windows, from
/// `/etc/resolv.conf` elsewhere.
pub fn dns_servers(adapters: &[Adapter]) -> Vec<String> {
    let mut found: Vec<String> = if cfg!(windows) {
        adapters.iter().filter(|a| a.up).flat_map(|a| a.dns.iter().cloned()).collect()
    } else {
        std::fs::read_to_string("/etc/resolv.conf").map(|t| nameservers(&t)).unwrap_or_default()
    };
    // Windows lists fec0:0:0:ffff::1-3 on adapters without IPv6 DNS; they answer nothing.
    found.retain(|s| !s.to_ascii_lowercase().starts_with("fec0:0:0:ffff::"));
    found.sort_by_key(|s| s.contains(':'));
    found.dedup();
    let mut unique = Vec::new();
    for s in found {
        if !unique.contains(&s) {
            unique.push(s);
        }
    }
    unique
}

/// The `nameserver` lines of a resolv.conf.
pub fn nameservers(resolv: &str) -> Vec<String> {
    resolv
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .filter_map(|rest| rest.split_whitespace().next())
        .filter(|s| s.parse::<IpAddr>().is_ok())
        .map(str::to_string)
        .collect()
}

#[cfg(windows)]
mod windows {
    use std::{io, net::IpAddr, ptr};

    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{
            GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        },
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6},
    };

    use super::Adapter;

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_OPER_STATUS_UP: i32 = 1;

    fn text(wide: *const u16) -> String {
        if wide.is_null() {
            return String::new();
        }
        // SAFETY: the API gives NUL-terminated UTF-16 strings that live as long as its buffer.
        let len = (0..).take_while(|&i| unsafe { *wide.add(i) } != 0).count();
        // SAFETY: `len` characters before the NUL were just read.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(wide, len) })
    }

    fn address(sockaddr: *const SOCKADDR) -> Option<IpAddr> {
        if sockaddr.is_null() {
            return None;
        }
        // SAFETY: a SOCKET_ADDRESS from the API points at a SOCKADDR whose family says which
        // structure it really is; both are read unaligned from the API's buffer.
        unsafe {
            match ptr::read_unaligned(sockaddr).sa_family {
                AF_INET => Some(IpAddr::from(ptr::read_unaligned(sockaddr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes())),
                AF_INET6 => Some(IpAddr::from(ptr::read_unaligned(sockaddr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte)),
                _ => None,
            }
        }
    }

    pub fn adapters() -> io::Result<Vec<Adapter>> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
        let mut size: u32 = 16 << 10;
        let mut buf: Vec<u64> = Vec::new();
        let mut filled = false;
        for _ in 0..3 {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: `buf` holds `size` writable bytes, 8-aligned, as the API requires.
            let code = unsafe { GetAdaptersAddresses(AF_UNSPEC as u32, flags, ptr::null(), buf.as_mut_ptr().cast(), &mut size) };
            match code {
                0 => {
                    filled = true;
                    break;
                }
                ERROR_BUFFER_OVERFLOW => continue,
                // ERROR_NO_DATA: no adapters at all.
                232 => return Ok(Vec::new()),
                other => return Err(io::Error::from_raw_os_error(other as i32)),
            }
        }
        if !filled {
            return Err(io::Error::other("The adapter list kept growing."));
        }
        let mut found = Vec::new();
        let mut next = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !next.is_null() {
            // SAFETY: each entry is an IP_ADAPTER_ADDRESSES_LH in `buf`, linked through `Next`.
            let a = unsafe { ptr::read_unaligned(next) };
            next = a.Next;
            if a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let mut dns = Vec::new();
            let mut server = a.FirstDnsServerAddress;
            while !server.is_null() {
                // SAFETY: the DNS servers are a linked list inside `buf`.
                let s = unsafe { ptr::read_unaligned(server) };
                if let Some(ip) = address(s.Address.lpSockaddr) {
                    dns.push(ip.to_string());
                }
                server = s.Next;
            }
            let name = text(a.FriendlyName);
            let vpn = crate::subnets::routes::vpn_of(&name, &text(a.Description), Some(a.IfType));
            found.push(Adapter { name, mtu: a.Mtu, up: a.OperStatus == IF_OPER_STATUS_UP, dns, metric: a.Ipv4Metric, vpn });
        }
        Ok(found)
    }
}

// ───────────── WSL ─────────────

/// The network settings in `%USERPROFILE%\.wslconfig`. `None` is WSL's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WslConfig {
    pub path: Option<String>,
    pub found: bool,
    /// `nat`, `mirrored`, `virtioproxy` or `none`, lower case.
    pub networking_mode: Option<String>,
    pub dns_tunneling: Option<bool>,
    pub firewall: Option<bool>,
    pub auto_proxy: Option<bool>,
}

impl WslConfig {
    pub fn mode(&self) -> &str {
        self.networking_mode.as_deref().unwrap_or("nat")
    }
}

/// Reads `.wslconfig`'s `[wsl2]` section, and `[experimental]`, where WSL 2.0 kept the same keys.
pub fn parse_wslconfig(text: &str) -> WslConfig {
    let mut config = WslConfig { found: true, ..WslConfig::default() };
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        if section != "wsl2" && section != "experimental" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.split(['#', ';']).next().unwrap_or_default().trim().trim_matches('"').to_ascii_lowercase();
        let flag = || match value.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        };
        // [wsl2] wins over [experimental] when both set a key.
        let primary = section == "wsl2";
        match key.trim().to_ascii_lowercase().as_str() {
            "networkingmode" if primary || config.networking_mode.is_none() => config.networking_mode = Some(value.clone()),
            "dnstunneling" if primary || config.dns_tunneling.is_none() => config.dns_tunneling = flag(),
            "firewall" if primary || config.firewall.is_none() => config.firewall = flag(),
            "autoproxy" if primary || config.auto_proxy.is_none() => config.auto_proxy = flag(),
            _ => {}
        }
    }
    config
}

pub fn wslconfig_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").filter(|p| !p.is_empty()).map(|p| PathBuf::from(p).join(".wslconfig"))
}

pub async fn read_wslconfig() -> WslConfig {
    let Some(path) = wslconfig_path() else { return WslConfig::default() };
    let shown = Some(path.display().to_string());
    match tokio::fs::read_to_string(&path).await {
        Ok(text) => WslConfig { path: shown, ..parse_wslconfig(&text) },
        Err(_) => WslConfig { path: shown, ..WslConfig::default() },
    }
}

// ───────────── The Hyper-V firewall ─────────────

/// The ID WSL's VMs carry in the Hyper-V firewall.
pub const WSL_VM_CREATOR: &str = "{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}";

/// What to run in PowerShell to see it yourself.
pub const FIREWALL_COMMAND: &str = "Get-NetFirewallHyperVVMSetting -PolicyStore ActiveStore -Name '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}'";

/// Reads the settings and the outbound Block rules WSL's VMs get, with errors as markers so their
/// wording doesn't depend on the system's language.
const FIREWALL_SCRIPT: &str = r#"try {
  $s = Get-NetFirewallHyperVVMSetting -PolicyStore ActiveStore -Name '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -ErrorAction Stop
  $r = @(Get-NetFirewallHyperVRule -PolicyStore ActiveStore -VMCreatorId '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -ErrorAction SilentlyContinue)
  $blocked = @($r | Where-Object { "$($_.Direction)" -eq 'Outbound' -and "$($_.Action)" -eq 'Block' -and "$($_.Enabled)" -eq 'True' } | ForEach-Object { "$($_.DisplayName)" })
  [pscustomobject]@{ Enabled = "$($s.Enabled)"; Inbound = "$($s.DefaultInboundAction)"; Outbound = "$($s.DefaultOutboundAction)"; Loopback = "$($s.LoopbackEnabled)"; Rules = $r.Count; BlockedOut = $blocked } | ConvertTo-Json -Compress
} catch [System.Management.Automation.CommandNotFoundException] {
  '@@ absent'
} catch {
  '@@ error ' + $_.FullyQualifiedErrorId + ' ' + $_.Exception.HResult + ' ' + $_.Exception.Message
}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firewall {
    pub enabled: Option<bool>,
    /// `Block`, `Allow` or `NotConfigured`.
    pub inbound: String,
    pub outbound: String,
    pub loopback: Option<bool>,
    pub rules: u32,
    /// Outbound rules that block, by name.
    pub blocked_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirewallRead {
    Read(Firewall),
    /// This Windows has no Hyper-V firewall, or WSL isn't behind it.
    Absent,
    /// Windows wouldn't say; why.
    Unreadable(String),
}

fn gpo_bool(v: Option<&Value>) -> Option<bool> {
    match v.and_then(Value::as_str)?.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Reads the script's output.
pub fn parse_firewall(out: &str) -> FirewallRead {
    let out = out.trim();
    if out.starts_with("@@ absent") {
        return FirewallRead::Absent;
    }
    if let Some(error) = out.strip_prefix("@@ error") {
        let lower = error.to_ascii_lowercase();
        if lower.contains("notfound") {
            return FirewallRead::Absent;
        }
        let why = if lower.contains("-2147024891")
            || lower.contains("0x80070005")
            || lower.contains("error 5,")
            || lower.contains("mi result 2,")
            || lower.contains("access")
        {
            "Windows shows the Hyper-V firewall's settings only to administrators here."
        } else {
            "Windows couldn't read the Hyper-V firewall's settings."
        };
        return FirewallRead::Unreadable(why.into());
    }
    let Ok(v) = serde_json::from_str::<Value>(out.lines().last().unwrap_or_default()) else {
        return FirewallRead::Unreadable("Windows couldn't read the Hyper-V firewall's settings.".into());
    };
    let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("NotConfigured").to_string();
    let blocked_out = match v.get("BlockedOut") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    FirewallRead::Read(Firewall {
        enabled: gpo_bool(v.get("Enabled")),
        inbound: text("Inbound"),
        outbound: text("Outbound"),
        loopback: gpo_bool(v.get("Loopback")),
        rules: v.get("Rules").and_then(Value::as_u64).unwrap_or(0) as u32,
        blocked_out,
    })
}

/// A read is kept for ten minutes (a failed one for one), since PowerShell takes seconds to load
/// the firewall's module and the settings rarely change.
static FIREWALL: Mutex<Option<(Instant, FirewallRead)>> = Mutex::new(None);
static READING: AtomicBool = AtomicBool::new(false);
static READ: Notify = Notify::const_new();

fn cached() -> Option<FirewallRead> {
    let kept = FIREWALL.lock_safe();
    let (at, read) = kept.as_ref()?;
    let keep = if matches!(read, FirewallRead::Unreadable(_)) { Duration::from_secs(60) } else { Duration::from_secs(600) };
    (at.elapsed() < keep).then(|| read.clone())
}

/// Starts reading the firewall in the background unless a fresh answer is kept or a read is
/// already running, so it overlaps the rest of the doctor's checks.
pub fn start_firewall_read() {
    if !cfg!(windows) || cached().is_some() || READING.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async {
        let read = read_firewall().await;
        *FIREWALL.lock_safe() = Some((Instant::now(), read));
        READING.store(false, Ordering::SeqCst);
        READ.notify_waiters();
    });
}

/// The firewall's settings, waiting at most `limit` for a read under way. `None` when it's still
/// reading; the answer is kept for the next run.
pub async fn firewall(limit: Duration) -> Option<FirewallRead> {
    if !cfg!(windows) {
        return Some(FirewallRead::Absent);
    }
    start_firewall_read();
    let deadline = Instant::now() + limit;
    loop {
        let notified = READ.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Some(read) = cached() {
            return Some(read);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || tokio::time::timeout(left, notified).await.is_err() {
            return cached();
        }
    }
}

async fn read_firewall() -> FirewallRead {
    let shell = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let args: Vec<String> =
        ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", FIREWALL_SCRIPT].iter().map(|s| s.to_string()).collect();
    match crate::engine::cli::capture(&shell, &args, Duration::from_secs(30)).await {
        Ok(out) if !out.stdout.trim().is_empty() => parse_firewall(&out.stdout),
        Ok(_) => FirewallRead::Unreadable("Windows couldn't read the Hyper-V firewall's settings.".into()),
        Err(e) => FirewallRead::Unreadable(format!("Windows couldn't read the Hyper-V firewall's settings: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wslconfig_reads_both_sections_and_wsl2_wins() {
        let config = parse_wslconfig(
            "# mine\n[wsl2]\nmemory=8GB\nnetworkingMode = Mirrored ; comment\ndnsTunneling=false\n\n[experimental]\nautoProxy=false\nnetworkingMode=nat\n[other]\nfirewall=false\n",
        );
        assert!(config.found);
        assert_eq!(config.mode(), "mirrored");
        assert_eq!(config.dns_tunneling, Some(false));
        assert_eq!(config.auto_proxy, Some(false), "WSL 2.0 kept it under [experimental]");
        assert_eq!(config.firewall, None, "only [wsl2] and [experimental] count");
        assert_eq!(WslConfig::default().mode(), "nat");
    }

    #[test]
    fn firewall_answers_read_in_any_language() {
        // From this PC, Windows 11, not elevated.
        let read = parse_firewall(r#"{"Enabled":"True","Inbound":"Block","Outbound":"Allow","Loopback":"True","Rules":10,"BlockedOut":[]}"#);
        let FirewallRead::Read(f) = read else { panic!("{read:?}") };
        assert_eq!((f.enabled, f.inbound.as_str(), f.outbound.as_str(), f.loopback, f.rules), (Some(true), "Block", "Allow", Some(true), 10));
        let FirewallRead::Read(one) =
            parse_firewall(r#"{"Enabled":"True","Inbound":"Block","Outbound":"Block","Loopback":"True","Rules":3,"BlockedOut":"Corp egress"}"#)
        else {
            panic!()
        };
        assert_eq!(one.blocked_out, ["Corp egress"], "PowerShell 5.1 writes one item without its array");
        assert_eq!(parse_firewall("@@ absent"), FirewallRead::Absent);
        assert_eq!(
            parse_firewall("@@ error CmdletizationQuery_NotFound_Name,Get-NetFirewallHyperVVMSetting -2146233088 Keine Objekte gefunden"),
            FirewallRead::Absent
        );
        assert!(
            matches!(parse_firewall("@@ error Windows System Error 5,Get-NetFirewallHyperVVMSetting -2147024891 Zugriff verweigert"), FirewallRead::Unreadable(w) if w.contains("administrators"))
        );
        assert!(matches!(parse_firewall("garbage"), FirewallRead::Unreadable(_)));
    }

    #[test]
    fn nameservers_and_dns_servers_read_plainly() {
        assert_eq!(nameservers("# x\nnameserver 10.255.255.254\nnameserver fd00::1\nnameserver bogus\nsearch corp\n"), ["10.255.255.254", "fd00::1"]);
        if cfg!(windows) {
            let adapter =
                |dns: &[&str], up| Adapter { name: "a".into(), mtu: 1500, up, dns: dns.iter().map(|s| s.to_string()).collect(), metric: 1, vpn: None };
            let found = dns_servers(&[
                adapter(&["fec0:0:0:ffff::1", "2001:db8::53", "10.0.0.53"], true),
                adapter(&["10.0.0.53", "192.168.1.1"], true),
                adapter(&["8.8.8.8"], false),
            ]);
            assert_eq!(found, ["10.0.0.53", "192.168.1.1", "2001:db8::53"]);
        }
    }

    #[test]
    fn lookup_errors_read_on_every_system() {
        assert_eq!(lookup_error(&io::Error::other("No such host is known. (os error 11001)")), "The name doesn't exist.");
        assert_eq!(lookup_error(&io::Error::other("failed to lookup address information: Name or service not known")), "The name doesn't exist.");
        assert_eq!(
            lookup_error(&io::Error::other("failed to lookup address information: Temporary failure in name resolution")),
            "The DNS server didn't answer."
        );
    }

    #[tokio::test]
    async fn this_computer_resolves_and_connects() {
        let local = lookup("localhost", Duration::from_secs(5)).await;
        assert!(local.addresses.iter().any(|a| a == "127.0.0.1" || a == "::1"), "{local:?}");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(connect("127.0.0.1", port, Duration::from_secs(5)).await.0, Connection::Open);
        drop(listener);
        assert!(matches!(connect("127.0.0.1", port, Duration::from_secs(5)).await.0, Connection::Refused | Connection::TimedOut));
    }

    #[cfg(windows)]
    #[test]
    fn windows_lists_its_adapters() {
        let found = adapters();
        assert!(found.iter().all(|a| !a.name.is_empty()), "{found:?}");
    }
}
