//! Network Doctor's pure half (docs/specs/w2-network-doctor.md): the report's shape, the scripts
//! its probes run, what their output says, and the verdict with its fixes. Nothing here runs a
//! command; `super` runs them and fills in `Facts`.

use std::net::IpAddr;

use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::{
    host::{Adapter, Firewall, FirewallRead, WslConfig},
    tls::{Anchor, Failure, Tls},
};
use crate::{
    engine::{
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
        proxy::engines::{ApplyState, EngineNetwork},
        volumes::HELPER_PREFIX,
    },
    http::certs::CertInfo,
    netdiag::{
        findings::{cli_name, is_loopback},
        trace::{Connection, Evidence, HELPER_LABEL, HELPER_LIFETIME_SECS, ProbeOutput, StepStatus, parse_target},
    },
    subnets::{cidr::parse_lenient, routes::Route},
};

/// What the doctor checks when nothing else is named: the registry nearly every pull starts at.
pub const DEFAULT_TARGET: &str = "registry-1.docker.io";
/// No step waits longer than this for an answer.
pub const STEP_LIMIT_SECS: u64 = 5;
/// How long a TCP connect from a container waits.
pub const CONNECT_WAIT_SECS: u32 = 3;
/// Do-not-fragment ping payloads, largest first. With 28 bytes of headers they are the path MTUs
/// people meet: 1500 (Ethernet), 1492 (PPPoE), 1480, 1460, 1420 (WireGuard), 1400 (many VPN
/// clients), 1380, 1350, 1300, 1200 and 576.
pub const MTU_SIZES: [u32; 11] = [1472, 1464, 1452, 1432, 1392, 1372, 1352, 1322, 1272, 1172, 548];
/// How the pinned BusyBox reads in commands people copy.
pub const BUSYBOX_SHOWN: &str = "busybox:1.37";

/// Where along the way out a step looks.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Hop {
    Container,
    Engine,
    Host,
    Proxy,
    Target,
}

pub mod id {
    pub const PROBE: &str = "probe";
    pub const CONTAINER_DNS: &str = "containerDns";
    pub const CONTAINER_PROXY: &str = "containerProxy";
    pub const CONTAINER_TCP: &str = "containerTcp";
    pub const CONTAINER_TLS: &str = "containerTls";
    pub const CONTAINER_MTU: &str = "containerMtu";
    pub const ENGINE_DNS: &str = "engineDns";
    pub const ENGINE_PROXY: &str = "engineProxy";
    pub const HOST_DNS: &str = "hostDns";
    pub const HOST_TCP: &str = "hostTcp";
    pub const HOST_TLS: &str = "hostTls";
    pub const WSL: &str = "wsl";
    pub const ROUTES: &str = "routes";
    pub const PORTS: &str = "ports";
    pub const PROXY: &str = "proxy";
    pub const TARGET: &str = "target";
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoctorStep {
    pub id: &'static str,
    pub hop: Hop,
    pub title: String,
    pub status: StepStatus,
    /// One line: what was found.
    pub summary: String,
    /// What it means, in plain words.
    pub explanation: Option<String>,
    pub evidence: Vec<Evidence>,
    pub elapsed_ms: Option<u64>,
}

impl DoctorStep {
    pub fn pending(id: &'static str, hop: Hop, title: impl Into<String>) -> Self {
        DoctorStep {
            id,
            hop,
            title: title.into(),
            status: StepStatus::Pending,
            summary: String::new(),
            explanation: None,
            evidence: Vec::new(),
            elapsed_ms: None,
        }
    }
}

/// One hop of the path strip: its name and how it went.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HopView {
    pub hop: Hop,
    pub label: String,
    pub status: StepStatus,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FixKind {
    /// Apply Quayside's proxy to the engine (Settings > Network > Engines).
    ApplyProxy,
    /// Turn on Pass the proxy to new containers.
    PassProxy,
    /// Add the certificate, apply it to the engine and turn on Trust added certificates in new
    /// containers.
    TrustCertificate,
    /// Give a network a subnet clear of the routes it overlaps.
    ChangeSubnet,
    /// Point the engine or the container at DNS servers that answer.
    SetDns,
    /// Free a port range Windows reserved (the Ports page shows how).
    FreePort,
    /// A step to run yourself.
    Manual,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub kind: FixKind,
    pub title: String,
    pub detail: String,
    /// Config or commands to copy.
    pub snippet: Option<String>,
    pub engine: Option<EngineKind>,
    /// For `TrustCertificate`: the certificate at the top of the chain.
    pub certificate: Option<CertInfo>,
    /// For `ChangeSubnet`: the network to move.
    pub network: Option<String>,
    /// For `ChangeSubnet`: a subnet Suggest a Free Subnet found free.
    pub subnet: Option<String>,
    /// For `ChangeSubnet`: the blocks a new subnet must stay clear of.
    pub avoid: Vec<String>,
    /// Where in Quayside the fix lives.
    pub href: Option<String>,
}

impl Fix {
    fn new(kind: FixKind, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Fix {
            kind,
            title: title.into(),
            detail: detail.into(),
            snippet: None,
            engine: None,
            certificate: None,
            network: None,
            subnet: None,
            avoid: Vec::new(),
            href: None,
        }
    }

    fn snippet(mut self, snippet: impl Into<String>) -> Self {
        self.snippet = Some(snippet.into());
        self
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoctorVerdict {
    pub status: StepStatus,
    pub summary: String,
    /// The first hop where the way out breaks.
    pub hop: Option<Hop>,
    pub fixes: Vec<Fix>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub engine: EngineKind,
    /// The container it starts from, by name; none for a new container.
    pub source: Option<String>,
    pub source_label: String,
    /// What was asked for, as typed.
    pub target: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub url: String,
    pub helper_image: String,
    /// The proxy Quayside uses for the target, `proxy.contoso.com:8080`.
    pub proxy: Option<String>,
    pub hops: Vec<HopView>,
    pub started_ms: i64,
    pub elapsed_ms: Option<u64>,
    pub steps: Vec<DoctorStep>,
    pub verdict: Option<DoctorVerdict>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct DoctorRequest {
    /// The running container to start from, by ID or name; none starts a new container on the
    /// engine's default network, as `run` would.
    #[serde(default)]
    pub source: Option<String>,
    /// A host, `host:port` or an `http(s)://` URL. Docker Hub's registry when left out.
    #[serde(default)]
    pub target: Option<String>,
    /// The user agreed to pull the pinned BusyBox if the engine doesn't have it.
    #[serde(default)]
    pub allow_pull: bool,
}

// ───────────── The target ─────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub shown: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// The host is an IP address, so there's nothing to look up.
    pub literal: bool,
    /// What the target step requests.
    pub url: String,
    /// The path and query sent after the handshakes.
    pub path: String,
}

/// Reads a host, `host:port` or URL to check the way out to.
pub fn target(input: Option<&str>) -> EngineResult<Target> {
    let shown = input.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(DEFAULT_TARGET).to_string();
    let spec = parse_target(&shown)?;
    if spec.udp.is_some() {
        return Err(EngineError::InvalidInput("Network Doctor checks TCP: enter a host, host:port or URL without /udp or /tcp.".into()));
    }
    if is_loopback(&spec.host) {
        return Err(EngineError::InvalidInput(
            "Network Doctor checks the way out of this computer. For something on this computer, trace a request to it from a container instead.".into(),
        ));
    }
    let tls = spec.https || (spec.url.is_none() && spec.port != Some(80));
    let port = spec.port.unwrap_or(if tls { 443 } else { 80 });
    let bracketed = if spec.host.contains(':') { format!("[{}]", spec.host) } else { spec.host.clone() };
    let default_port = if tls { 443 } else { 80 };
    let base = format!("{}://{bracketed}{}/", if tls { "https" } else { "http" }, if port == default_port { String::new() } else { format!(":{port}") });
    let (url, path) = match spec.url.as_deref().and_then(|u| Url::parse(u).ok()) {
        Some(u) => {
            let path = match u.query() {
                Some(q) => format!("{}?{q}", u.path()),
                None => u.path().to_string(),
            };
            (u.to_string(), if path.is_empty() { "/".into() } else { path })
        }
        None => (base, "/".into()),
    };
    Ok(Target { shown, literal: spec.host.parse::<IpAddr>().is_ok(), host: spec.host, port, tls, url, path })
}

// ───────────── Commands ─────────────

fn helper_name(name: &str) -> EngineResult<String> {
    let name = operand(name, "helper name")?;
    if !name.starts_with(HELPER_PREFIX) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a Quayside helper name.".into()));
    }
    Ok(name)
}

fn container_ref(container: &str) -> EngineResult<String> {
    let id = operand(container, "container")?;
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a container name or ID.".into()));
    }
    Ok(id)
}

/// Starts the probe: in `source`'s network namespace, or a new container on the engine's default
/// network. It sleeps until removed; `--rm` and the sleep's end clean it up if Quayside can't.
pub fn probe_args(name: &str, source: Option<&str>, image: &str) -> EngineResult<Vec<String>> {
    let mut args: Vec<String> = ["run", "--detach", "--rm", "--name"].iter().map(|s| s.to_string()).collect();
    args.extend([helper_name(name)?, "--label".into(), HELPER_LABEL.into()]);
    if let Some(source) = source {
        args.extend(["--network".into(), format!("container:{}", container_ref(source)?)]);
    }
    args.extend([operand(image, "image")?, "sleep".into(), HELPER_LIFETIME_SECS.to_string()]);
    Ok(args)
}

/// Runs `VM_SCRIPT` where the engine's containers run: WSL Containers' session VM directly, and a
/// one-shot helper on the host network elsewhere. Apple's containers each have a VM of their own.
pub fn vm_args(kind: EngineKind, name: &str, image: &str, host: &str) -> EngineResult<Vec<String>> {
    let host = operand(host, "host")?;
    match kind {
        EngineKind::Wslc => Ok(crate::engine::hosts::session(&["sh", "-c", VM_SCRIPT, "sh", &host])),
        EngineKind::Docker | EngineKind::Podman => {
            let mut args: Vec<String> = ["run", "--rm", "--name"].iter().map(|s| s.to_string()).collect();
            args.extend([helper_name(name)?, "--label".into(), HELPER_LABEL.into(), "--network".into(), "host".into(), operand(image, "image")?]);
            args.extend(["sh".into(), "-c".into(), VM_SCRIPT.into(), "sh".into(), host]);
            Ok(args)
        }
        EngineKind::Apple => Err(EngineError::Unsupported("Each of Apple's containers runs in a VM of its own.".into())),
        EngineKind::WindowsContainers => Err(EngineError::Unsupported(super::WINDOWS_PROBES.into())),
    }
}

/// A byte pipe to `host:port` from inside the probe, for the TLS check.
pub fn pipe_args(helper: &str, host: &str, port: u16) -> EngineResult<Vec<String>> {
    Ok(vec!["exec".into(), "-i".into(), helper_name(helper)?, "nc".into(), operand(host, "host")?, port.to_string()])
}

/// A command the way someone would type it, with the pinned image shown by its tag.
pub fn shown(kind: EngineKind, args: &[String], image: &str) -> String {
    std::iter::once(cli_name(kind).to_string())
        .chain(args.iter().map(|a| {
            let a = if a == image { BUSYBOX_SHOWN.to_string() } else { a.clone() };
            if a.is_empty() || a.chars().any(|c| c.is_whitespace() || "\"'$;&|<>()".contains(c)) { format!("'{}'", a.replace('\'', "'\\''")) } else { a }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The probe's command as a one-off people can run themselves.
pub fn reproduce(kind: EngineKind, source: Option<&str>, command: &str) -> String {
    match source {
        Some(s) => format!("{} run --rm --network container:{s} {BUSYBOX_SHOWN} {command}", cli_name(kind)),
        None => format!("{} run --rm {BUSYBOX_SHOWN} {command}", cli_name(kind)),
    }
}

// ───────────── Scripts ─────────────

const STAMP: &str = "a=$(tr -d . < /proc/uptime | cut -d' ' -f1)";
const STAMP_END: &str = "rc=$?; b=$(tr -d . < /proc/uptime | cut -d' ' -f1); echo \"@@ rc=$rc cs=$((b - a))\"";

/// `$1`: the host. The nameserver, any hosts-file entry, then a lookup against that nameserver;
/// the trailing dot stops search domains from being tried.
pub fn dns_script() -> String {
    format!(
        "ns=$(awk '/^nameserver/{{print $2; exit}}' /etc/resolv.conf 2>/dev/null)\n\
         echo \"@@ nameserver=${{ns:-none}}\"\n\
         awk -v h=\"$1\" '$1 !~ /^#/ {{ for (i = 2; i <= NF; i++) if ($i == h) print \"@@ hosts=\" $1 }}' /etc/hosts 2>/dev/null\n\
         {STAMP}\n\
         timeout 4 nslookup \"$1.\" $ns 2>&1\n\
         {STAMP_END}"
    )
}

/// `$1`: address, `$2`: port, `$3`: seconds to wait.
pub fn connect_script() -> String {
    format!("{STAMP}\ntimeout 5 nc -z -w \"$3\" \"$1\" \"$2\" 2>&1\n{STAMP_END}")
}

/// `$1`: the host, then ping payload sizes. Reads the route's interface and its MTU, pings once
/// at 56 bytes, then every size at once: a packet that fits the interface leaves with
/// do-not-fragment set, so a size that goes missing is one the path can't carry.
pub fn mtu_script() -> String {
    "h=$1; shift\n\
     i=$(ip route 2>/dev/null | awk '/^default/{print $5; exit}')\n\
     echo \"@@ iface=${i:-none}\"\n\
     [ -n \"$i\" ] && echo \"@@ mtu=$(cat /sys/class/net/$i/mtu 2>/dev/null)\"\n\
     out=$(ping -c 1 -W 2 -s 56 \"$h\" 2>&1); rc=$?\n\
     echo \"@@ base=$rc\"\n\
     if [ $rc -ne 0 ]; then echo \"$out\" | tail -n 2; exit 0; fi\n\
     for s in \"$@\"; do ( ping -c 1 -W 2 -s \"$s\" \"$h\" >/dev/null 2>&1 && echo \"@@ ok=$s\" || echo \"@@ lost=$s\" ) & done\n\
     wait"
        .to_string()
}

/// Run where the engine's containers run, `$1` the host: its nameservers, whether WSL mirrors this
/// computer's network into it (a `loopback0` link), its uplink's MTU and address, then a lookup.
pub const VM_SCRIPT: &str = "for n in $(awk '/^nameserver/{print $2}' /etc/resolv.conf 2>/dev/null); do echo \"@@ nameserver=$n\"; done\n\
ip -o link show loopback0 >/dev/null 2>&1 && echo \"@@ mirrored=1\"\n\
i=$(ip route 2>/dev/null | awk '/^default/{print $5; exit}')\n\
echo \"@@ iface=${i:-none}\"\n\
if [ -n \"$i\" ]; then echo \"@@ mtu=$(cat /sys/class/net/$i/mtu 2>/dev/null)\"; ip -4 -o addr show dev \"$i\" 2>/dev/null | awk '{print \"@@ addr=\" $4}'; fi\n\
a=$(tr -d . < /proc/uptime | cut -d' ' -f1)\n\
timeout 4 nslookup \"$1.\" 2>&1\n\
rc=$?; b=$(tr -d . < /proc/uptime | cut -d' ' -f1); echo \"@@ rc=$rc cs=$((b - a))\"";

// ───────────── What the probes found ─────────────

/// A name lookup's answer, from any side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// Who answered: the DNS server asked.
    pub server: Option<String>,
    pub addresses: Vec<String>,
    pub error: Option<String>,
    pub elapsed_ms: Option<u64>,
}

impl Answer {
    pub fn ok(&self) -> bool {
        !self.addresses.is_empty()
    }

    /// From the DNS probe's output: BusyBox's or bind's `nslookup`.
    pub fn from_probe(probe: &ProbeOutput) -> Self {
        let lookup = crate::netdiag::trace::parse_lookup(probe);
        let mut addresses = lookup.hosts_file.clone();
        addresses.extend(lookup.addresses.iter().filter(|a| !lookup.hosts_file.contains(a)).cloned());
        let error = if addresses.is_empty() { Some(lookup.error.unwrap_or_else(|| "The DNS server had no answer for it.".into())) } else { None };
        Answer { server: lookup.nameserver, addresses, error, elapsed_ms: probe.elapsed_ms }
    }

    /// "54.1.2.3 and 3 more".
    pub fn short(&self) -> String {
        match self.addresses.len() {
            0 => String::new(),
            1 => self.addresses[0].clone(),
            2 => format!("{} and {}", self.addresses[0], self.addresses[1]),
            n => format!("{}, {} and {} more", self.addresses[0], self.addresses[1], n - 2),
        }
    }
}

fn private(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]),
        Ok(IpAddr::V6(v6)) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => false,
    }
}

/// Two answers that point at different worlds: one side gets only private addresses and the other
/// only public ones, as when a VPN's DNS server answers this computer and not the containers.
/// Different public addresses alone are normal for services behind a CDN.
pub fn split_answers(here: &Answer, there: &Answer) -> bool {
    let side = |a: &Answer| {
        let v4: Vec<&String> = a.addresses.iter().filter(|x| !x.contains(':')).collect();
        if v4.is_empty() { None } else { Some(v4.iter().all(|x| private(x))) }
    };
    matches!((side(here), side(there)), (Some(a), Some(b)) if a != b)
}

/// The proxy variables a container has, and what a client in it does with them for the target.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerProxy {
    /// Each variable that's set, with any sign-in masked.
    pub vars: Vec<(String, String)>,
    /// The proxy a client uses for the target, host and port.
    pub used: Option<(String, u16)>,
    /// `NO_PROXY` covers the target.
    pub bypassed: bool,
    /// Read from the container; otherwise it's what new containers get.
    pub from_container: bool,
}

/// An address with its sign-in masked: `http://alice:***@proxy:8080`.
pub fn mask(value: &str) -> String {
    match (value.find("://"), value.rfind('@')) {
        (Some(scheme), Some(at)) if at > scheme => {
            let userinfo = &value[scheme + 3..at];
            let user = userinfo.split(':').next().unwrap_or_default();
            format!("{}{user}:***{}", &value[..scheme + 3], &value[at..])
        }
        (None, Some(at)) => format!("***{}", &value[at..]),
        _ => value.to_string(),
    }
}

fn proxy_host_port(value: &str) -> Option<(String, u16)> {
    let value = value.trim();
    let url = Url::parse(&if value.contains("://") { value.to_string() } else { format!("http://{value}") }).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']).to_string();
    (!host.is_empty()).then(|| (host, url.port_or_known_default().unwrap_or(80)))
}

/// Whether a `NO_PROXY` list covers `host`.
pub fn no_proxy_covers(list: &str, host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.split([',', ' ']).map(str::trim).filter(|e| !e.is_empty()).any(|entry| {
        let entry = entry.to_ascii_lowercase();
        let entry = entry.split(':').next().unwrap_or_default();
        entry == "*" || entry == host || {
            let domain = entry.trim_start_matches("*.").trim_start_matches('.');
            !domain.is_empty() && host.ends_with(&format!(".{domain}"))
        }
    })
}

/// Reads the proxy variables from an environment, in either case, as curl and Go read them.
pub fn container_proxy(env: &[(String, String)], host: &str, tls: bool, from_container: bool) -> ContainerProxy {
    let get = |name: &str| env.iter().find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.trim().is_empty()).map(|(_, v)| v.trim().to_string());
    let mut vars = Vec::new();
    for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"] {
        if let Some(v) = get(name) {
            vars.push((name.to_string(), if name == "NO_PROXY" { v } else { mask(&v) }));
        }
    }
    let bypassed = get("NO_PROXY").is_some_and(|list| no_proxy_covers(&list, host));
    let wanted = if tls { get("HTTPS_PROXY") } else { get("HTTP_PROXY") }.or_else(|| get("ALL_PROXY"));
    let used = if bypassed { None } else { wanted.as_deref().and_then(proxy_host_port) };
    ContainerProxy { vars, used, bypassed, from_container }
}

/// What the do-not-fragment pings found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mtu {
    pub iface: Option<String>,
    pub iface_mtu: Option<u32>,
    /// A 56-byte ping got an answer.
    pub answers_ping: bool,
    pub answered: Vec<u32>,
    pub lost: Vec<u32>,
    /// What ping said when even the small one failed.
    pub error: Option<String>,
}

impl Mtu {
    /// The largest packet that got through, headers included.
    pub fn path_mtu(&self) -> Option<u32> {
        self.answered.iter().max().map(|s| s + 28)
    }

    /// Every size up to the largest answered came back, and every size above it went missing,
    /// so the number means something rather than a ping lost at random.
    pub fn clean(&self) -> bool {
        let Some(top) = self.answered.iter().max() else { return false };
        self.lost.iter().all(|l| l > top)
    }

    /// The path carries less than the interface sends.
    pub fn short(&self) -> Option<(u32, u32)> {
        let (path, iface) = (self.path_mtu()?, self.iface_mtu?);
        (self.clean() && !self.lost.is_empty() && path < iface).then_some((path, iface))
    }
}

pub fn parse_mtu(probe: &ProbeOutput) -> Mtu {
    let mut mtu = Mtu::default();
    for (k, v) in &probe.markers {
        match k.as_str() {
            "iface" if v != "none" => mtu.iface = Some(v.clone()),
            "mtu" => mtu.iface_mtu = v.trim().parse().ok(),
            "base" => mtu.answers_ping = v == "0",
            "ok" => mtu.answered.extend(v.parse::<u32>().ok()),
            "lost" => mtu.lost.extend(v.parse::<u32>().ok()),
            _ => {}
        }
    }
    mtu.answered.sort_unstable();
    mtu.lost.sort_unstable();
    if !mtu.answers_ping {
        let text = probe.text.trim();
        mtu.error = Some(if text.to_ascii_lowercase().contains("permission denied") || text.contains("Operation not permitted") {
            "ping isn't permitted in this container.".into()
        } else if text.contains("bad address") {
            "The name didn't resolve for ping.".into()
        } else {
            "It doesn't answer ping.".into()
        });
    }
    mtu
}

/// Where the engine's containers run, as `VM_SCRIPT` saw it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vm {
    pub nameservers: Vec<String>,
    /// WSL mirrors this computer's network into the VM.
    pub mirrored: bool,
    pub iface: Option<String>,
    pub mtu: Option<u32>,
    /// The uplink's addresses with their prefix, like `172.22.80.5/20`.
    pub addresses: Vec<String>,
    pub answer: Answer,
}

impl Vm {
    /// WSL's DNS tunneling answers at this address.
    pub fn dns_tunneling(&self) -> bool {
        self.nameservers.iter().any(|n| n == "10.255.255.254")
    }
}

pub fn parse_vm(probe: &ProbeOutput) -> Vm {
    let mut vm = Vm::default();
    for (k, v) in &probe.markers {
        match k.as_str() {
            "nameserver" => vm.nameservers.push(v.clone()),
            "mirrored" => vm.mirrored = true,
            "iface" if v != "none" => vm.iface = Some(v.clone()),
            "mtu" => vm.mtu = v.trim().parse().ok(),
            "addr" => vm.addresses.push(v.clone()),
            _ => {}
        }
    }
    let mut answer = Answer::from_probe(probe);
    answer.server = vm.nameservers.first().cloned();
    vm.answer = answer;
    vm
}

/// A subnet one of this computer's routes overlaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    /// The engine's network, or where the engine runs.
    pub owner: String,
    pub subnet: String,
    /// Whether `owner` is a network Quayside can create again elsewhere.
    pub network: bool,
    pub route: String,
    pub interface: String,
    pub vpn: Option<String>,
}

/// A published port inside a range Windows reserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservedPort {
    pub container: String,
    pub port: u16,
    pub start: u16,
    pub end: u16,
    pub running: bool,
}

/// Interfaces that are the engines' own: their bridges on Linux, and the Hyper-V switches WSL and
/// Docker Desktop's VMs sit behind on Windows. Their routes are how containers get out, so they
/// never count as overlaps.
const ENGINE_LINKS: [&str; 8] = ["docker", "br-", "veth", "podman", "cni", "virbr", "vmnet", "vethernet"];

/// The routes that overlap the engine's networks, or the subnet the engine's VM sits on. Routes are
/// `subnets::routes::read()`'s, and only those a new network would avoid count.
pub fn overlaps(networks: &[(String, Vec<String>, bool)], vm: Option<(String, String)>, routes: &[Route]) -> Vec<Overlap> {
    let mut found = Vec::new();
    let mut owners: Vec<(String, String, bool)> =
        networks.iter().flat_map(|(name, subnets, own)| subnets.iter().map(move |s| (name.clone(), s.clone(), *own))).collect();
    if let Some((label, address)) = vm {
        owners.push((label, address, false));
    }
    let routes: Vec<Route> = crate::subnets::routes::avoidable(routes)
        .into_iter()
        .filter(|r| !ENGINE_LINKS.iter().any(|l| r.interface.to_ascii_lowercase().starts_with(l)))
        .collect();
    for (owner, subnet, network) in owners {
        let Some(block) = parse_lenient(&subnet) else { continue };
        for route in routes.iter().filter(|r| r.block.overlaps(block)) {
            found.push(Overlap {
                owner: owner.clone(),
                subnet: block.to_string(),
                network,
                route: route.block.to_string(),
                interface: route.interface.clone(),
                vpn: route.vpn.clone(),
            });
        }
    }
    // VPN routes first: they're the usual reason, and the ones a person can't see. Then networks
    // you made, which Suggest a Free Subnet can move, before the engine's default network and VM.
    found.sort_by_key(|o| (o.vpn.is_none(), !o.network, o.owner.starts_with("where ")));
    found
}

// ───────────── The plan ─────────────

/// What a run knows before it starts.
#[derive(Debug, Clone)]
pub struct Plan {
    pub kind: EngineKind,
    /// "Docker Engine", "WSL Containers".
    pub engine: String,
    pub source: Option<String>,
    /// "api", or "a new container".
    pub source_label: String,
    pub target: Target,
    /// The proxy Quayside's settings use for the target.
    pub proxy: Option<Url>,
    /// Where those settings come from: "Manual", "your system's settings".
    pub proxy_source: String,
    pub windows: bool,
    /// Where the engine's containers run can be checked apart from this computer.
    pub vm: bool,
    /// That's a WSL VM with WSL's own networking (Docker Engine in a distro, a Podman machine,
    /// WSL Containers), not Docker Desktop's.
    pub wsl_vm: bool,
    /// "this PC", "this Mac", "this computer".
    pub here: &'static str,
}

impl Plan {
    pub fn proxy_shown(&self) -> Option<String> {
        self.proxy.as_ref().map(crate::http::route::host_port)
    }

    fn here_title(&self) -> String {
        let mut c = self.here.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    }

    /// "api", or "A new container" at the start of a sentence.
    fn source_title(&self) -> String {
        if self.source.is_some() { self.source_label.clone() } else { "A new container".into() }
    }
}

/// "this PC" on Windows, "this Mac", or "this computer".
pub fn here() -> &'static str {
    if cfg!(windows) {
        "this PC"
    } else if cfg!(target_os = "macos") {
        "this Mac"
    } else {
        "this computer"
    }
}

/// Every step a run takes, in the order the report shows them: out from the container, through
/// the engine and this computer, to the proxy and the target.
pub fn plan_steps(p: &Plan) -> Vec<DoctorStep> {
    let host = &p.target.host;
    let src = &p.source_label;
    let mut steps = vec![
        DoctorStep::pending(
            id::PROBE,
            Hop::Container,
            match &p.source {
                Some(s) => format!("Start a probe in {s}'s network"),
                None => "Start a probe in a new container".into(),
            },
        ),
        DoctorStep::pending(
            id::CONTAINER_PROXY,
            Hop::Container,
            match &p.source {
                Some(s) => format!("Read {s}'s proxy variables"),
                None => "Read the proxy variables new containers get".into(),
            },
        ),
        DoctorStep::pending(id::CONTAINER_DNS, Hop::Container, format!("Look up {host} from {src}")),
        DoctorStep::pending(id::CONTAINER_TCP, Hop::Container, format!("Connect to {} from {src}", super::tls::authority(host, p.target.port))),
    ];
    if p.target.tls {
        steps.push(DoctorStep::pending(id::CONTAINER_TLS, Hop::Container, format!("Check TLS from {src}")));
    }
    steps.push(DoctorStep::pending(id::CONTAINER_MTU, Hop::Container, format!("Measure the path MTU from {src}")));
    if p.vm {
        steps.push(DoctorStep::pending(id::ENGINE_DNS, Hop::Engine, format!("Look up {host} where {} runs", p.engine)));
    }
    steps.push(DoctorStep::pending(id::ENGINE_PROXY, Hop::Engine, format!("Read {} proxy for pulls", possessive(&p.engine))));
    steps.push(DoctorStep::pending(id::HOST_DNS, Hop::Host, format!("Look up {host} on {}", p.here)));
    steps.push(DoctorStep::pending(id::HOST_TCP, Hop::Host, format!("Connect to {} from {}", super::tls::authority(host, p.target.port), p.here)));
    if p.target.tls {
        steps.push(DoctorStep::pending(id::HOST_TLS, Hop::Host, format!("Check TLS from {}", p.here)));
    }
    if p.windows {
        steps.push(DoctorStep::pending(id::WSL, Hop::Host, "Read WSL's network settings and firewall"));
    }
    steps.push(DoctorStep::pending(id::ROUTES, Hop::Host, "Check routes against container subnets"));
    if p.windows {
        steps.push(DoctorStep::pending(id::PORTS, Hop::Host, "Check published ports against reserved ranges"));
    }
    steps.push(DoctorStep::pending(
        id::PROXY,
        Hop::Proxy,
        match p.proxy_shown() {
            Some(proxy) => format!("Reach the proxy at {proxy}"),
            None => "Find the proxy".into(),
        },
    ));
    steps.push(DoctorStep::pending(id::TARGET, Hop::Target, format!("Request {}", p.target.url)));
    steps
}

/// How a hop went, from its steps: the worst finished result, or running, or waiting.
pub fn hop_status(steps: &[DoctorStep], hop: Hop) -> StepStatus {
    let mine: Vec<StepStatus> = steps.iter().filter(|s| s.hop == hop).map(|s| s.status).collect();
    let has = |s: StepStatus| mine.contains(&s);
    if mine.is_empty() || mine.iter().all(|s| *s == StepStatus::Skipped) {
        StepStatus::Skipped
    } else if has(StepStatus::Fail) {
        StepStatus::Fail
    } else if has(StepStatus::Running) || (has(StepStatus::Pending) && mine.iter().any(|s| *s != StepStatus::Pending)) {
        StepStatus::Running
    } else if has(StepStatus::Pending) {
        StepStatus::Pending
    } else if has(StepStatus::Warn) {
        StepStatus::Warn
    } else {
        StepStatus::Pass
    }
}

pub fn hops(p: &Plan, steps: &[DoctorStep]) -> Vec<HopView> {
    [
        (Hop::Container, p.source.clone().unwrap_or_else(|| "New container".into())),
        (Hop::Engine, p.engine.clone()),
        (Hop::Host, p.here_title()),
        (Hop::Proxy, p.proxy_shown().unwrap_or_else(|| "No proxy".into())),
        (Hop::Target, p.target.host.clone()),
    ]
    .into_iter()
    .map(|(hop, label)| HopView { hop, label, status: hop_status(steps, hop) })
    .collect()
}

// ───────────── Step results ─────────────

/// A step's finished state.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: StepStatus,
    pub summary: String,
    pub explanation: Option<String>,
}

fn outcome(status: StepStatus, summary: impl Into<String>, explanation: Option<String>) -> Outcome {
    Outcome { status, summary: summary.into(), explanation }
}

fn server_name(kind: EngineKind, server: Option<&str>) -> String {
    match server {
        Some("127.0.0.11") => "the engine's DNS server at 127.0.0.11, which asks where the engine runs".into(),
        Some("10.255.255.254") => "WSL's DNS tunnel at 10.255.255.254, which asks Windows".into(),
        Some("192.168.65.7") => "Docker Desktop's DNS server at 192.168.65.7, which asks this computer".into(),
        Some(s) if kind == EngineKind::Podman && s.starts_with("10.89.") => format!("Podman's DNS server (aardvark-dns) at {s}"),
        Some(s) => format!("the DNS server at {s}"),
        None => "its resolver".into(),
    }
}

/// The container's or the VM's lookup.
pub fn dns_outcome(kind: EngineKind, who: &str, host: &str, answer: &Answer, proxied: bool) -> Outcome {
    let server = server_name(kind, answer.server.as_deref());
    if answer.ok() {
        return outcome(StepStatus::Pass, format!("{host} resolves to {}", answer.short()), Some(format!("Answered by {server}.")));
    }
    let why = answer.error.clone().unwrap_or_default();
    if proxied {
        return outcome(
            StepStatus::Warn,
            format!("{host} doesn't resolve from {who}"),
            Some(format!("{} asked {server}. {why} That's fine while {who} goes through its proxy, which looks names up itself.", capital(who))),
        );
    }
    outcome(StepStatus::Fail, format!("{host} doesn't resolve from {who}"), Some(format!("{} asked {server}. {why}", capital(who))))
}

pub fn host_dns_outcome(here: &str, host: &str, answer: &Answer, proxied: bool) -> Outcome {
    if answer.ok() {
        return outcome(StepStatus::Pass, format!("{host} resolves to {}", answer.short()), Some(format!("Answered by {here}'s DNS settings.")));
    }
    let why = answer.error.clone().unwrap_or_default();
    if proxied {
        return outcome(
            StepStatus::Pass,
            format!("{host} doesn't resolve on {here}, which is fine behind a proxy"),
            Some(format!("{why} Quayside's connections go through the proxy, which looks names up itself.")),
        );
    }
    outcome(StepStatus::Fail, format!("{host} doesn't resolve on {here}"), Some(why))
}

pub fn proxy_vars_outcome(p: &Plan, found: &ContainerProxy) -> Outcome {
    let who = p.source_title();
    let quayside = p.proxy_shown();
    match (&found.used, &quayside) {
        (Some((h, port)), _) => outcome(
            StepStatus::Pass,
            format!("{who} goes through the proxy at {}", super::tls::authority(h, *port)),
            Some(if found.from_container {
                "Read from the container's environment. Its HTTP clients connect to the proxy and ask it for the target.".into()
            } else {
                "Pass the proxy to new containers is on in Settings > Network, so new containers get these.".into()
            }),
        ),
        (None, Some(q)) if found.bypassed => outcome(
            StepStatus::Warn,
            format!("NO_PROXY skips the proxy for {}", p.target.host),
            Some(format!("Quayside goes through {q} for it, so {who} connecting directly may not get through.")),
        ),
        (None, Some(q)) => outcome(
            StepStatus::Warn,
            format!("{who} has no proxy variables"),
            Some(format!(
                "Quayside goes through {q} for {}, but {} connects directly. The next steps show whether that gets through.",
                p.target.host,
                if found.from_container { "the container" } else { "a new container" }
            )),
        ),
        (None, None) if found.vars.is_empty() => {
            outcome(StepStatus::Pass, format!("{who} has no proxy variables"), Some("Neither Quayside nor the container uses a proxy for it.".into()))
        }
        (None, None) => outcome(StepStatus::Pass, format!("{who} connects directly"), Some("NO_PROXY covers the target.".into())),
    }
}

/// The TCP connect from a container, or from this computer.
pub fn connect_outcome(who: &str, to: &str, connection: &Connection, elapsed: Option<u64>, proxied_elsewhere: bool) -> Outcome {
    let time = elapsed.map(|ms| if ms < 10 { "under 10 ms".to_string() } else { format!("{ms} ms") }).unwrap_or_default();
    match connection {
        Connection::Open => outcome(StepStatus::Pass, format!("Connected to {to} in {time}"), None),
        Connection::Refused => outcome(
            StepStatus::Fail,
            format!("{to} refused the connection"),
            Some("The address answered, but nothing accepts connections on that port.".into()),
        ),
        Connection::TimedOut if proxied_elsewhere => outcome(
            StepStatus::Warn,
            format!("No direct connection to {to}"),
            Some(format!("{who} can't connect directly, which is usual on a network that sends everything through its proxy.")),
        ),
        Connection::TimedOut => outcome(
            StepStatus::Fail,
            format!("No answer from {to}"),
            Some("Packets went out and nothing came back: a firewall, a VPN or a missing route is dropping them.".into()),
        ),
        Connection::Error(e) => outcome(StepStatus::Fail, format!("Couldn't connect to {to}"), Some(e.clone())),
        Connection::NotTried => outcome(StepStatus::Skipped, "Not tried.", None),
    }
}

/// One line per certificate, as the evidence shows a chain.
pub fn chain_text(tls: &Tls) -> String {
    let mut lines: Vec<String> = tls
        .chain
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!("{i} {}\n  issued by {}\n  SHA-256 {}", c.subject, if c.self_signed { "itself".to_string() } else { c.issuer.clone() }, c.fingerprint)
        })
        .collect();
    if let Some(v) = tls.version {
        lines.push(format!("{v}, {} bytes back", tls.bytes_in));
    }
    if let Some(status) = &tls.status_line {
        lines.push(status.clone());
    }
    lines.join("\n")
}

/// The TLS check, from either side.
pub fn tls_outcome(who: &str, host: &str, tls: &Tls, here: bool) -> Outcome {
    if let Some(failure) = &tls.failure {
        let explanation = match failure {
            Failure::Stalled => Some(
                "The connection opened, then the certificates never arrived. Packets that are too large for the path going missing look exactly like this: a VPN or tunnel with a smaller MTU often causes it.".into(),
            ),
            Failure::Closed(_) => Some("Something on the way closed the connection: a firewall that inspects traffic, or a server that turned the handshake down.".into()),
            Failure::ProxyAuth => Some("Enter the proxy's user name and password under Settings > Network > Proxy sign-in.".into()),
            _ => None,
        };
        return outcome(StepStatus::Fail, failure.describe(host), explanation);
    }
    let authority = tls.authority().unwrap_or_else(|| "an unknown authority".into());
    let version = tls.version.map(|v| format!("{v}, ")).unwrap_or_default();
    match &tls.anchor {
        Anchor::Public => {
            outcome(StepStatus::Pass, format!("{version}signed by {authority}"), Some(format!("{authority} is a public authority, as browsers trust.")))
        }
        Anchor::Invalid(why) => outcome(StepStatus::Warn, format!("{host}'s certificate didn't check out"), Some(why.clone())),
        Anchor::Private => {
            let trusted = matches!(tls.trusted_here, Some(Ok(())));
            let status = if here && !trusted { StepStatus::Fail } else { StepStatus::Warn };
            let note = if here {
                if trusted {
                    format!(" {} trusts it.", capital(who))
                } else {
                    format!(" Nothing on {who} trusts it, so Quayside's connections to {host} fail.")
                }
            } else {
                String::new()
            };
            outcome(
                status,
                format!("{version}signed by {authority}, which isn't a public authority"),
                Some(format!("Something between {who} and {host} reads HTTPS and signs it again with its own authority, as company firewalls do.{note}")),
            )
        }
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `WSL Containers'` network, `api's` network.
pub fn possessive(name: &str) -> String {
    if name.ends_with('s') { format!("{name}'") } else { format!("{name}'s") }
}

pub fn mtu_outcome(who: &str, host: &str, mtu: &Mtu, tls: Option<&Tls>) -> Outcome {
    let tls_ok = tls.is_some_and(Tls::ok);
    let big = tls.map(|t| t.bytes_in).unwrap_or(0);
    if !mtu.answers_ping {
        let why = mtu.error.clone().unwrap_or_default();
        return if tls_ok && big > 1500 {
            outcome(
                StepStatus::Pass,
                format!("{host} doesn't answer ping, but full-size packets got through"),
                Some(format!("{why} The TLS handshake brought back {big} bytes, more than one packet holds, so large packets reach {who}.")),
            )
        } else {
            outcome(
                StepStatus::Skipped,
                format!("{host} doesn't answer ping, so Quayside can't measure the path MTU to it"),
                Some(format!(
                    "{why} To measure it yourself, ping a host that answers with do-not-fragment set, from a container: ping -M do -s 1472 <host>, lowering the size until it answers."
                )),
            )
        };
    }
    let iface = mtu
        .iface_mtu
        .map(|m| format!("{} network sends packets up to {m} bytes", possessive(&capital(who))))
        .unwrap_or_else(|| format!("{} packet size is unknown", possessive(&capital(who))));
    match (mtu.short(), mtu.path_mtu()) {
        (Some((path, sent)), _) if tls_ok => outcome(
            StepStatus::Warn,
            format!("Packets over {path} bytes go missing on the way to {host}"),
            Some(format!(
                "{iface}, {sent} at most, and the path carries {path}. TLS still worked, so connections adjust, but large uploads and some handshakes may stall."
            )),
        ),
        (Some((path, sent)), _) => outcome(
            StepStatus::Fail,
            format!("Packets over {path} bytes go missing on the way to {host}"),
            Some(format!(
                "{iface}, {sent} at most, and the path carries only {path}. A VPN or tunnel with a smaller MTU does this, and handshakes stall when their large packets vanish."
            )),
        ),
        (None, Some(path)) if mtu.clean() => {
            outcome(StepStatus::Pass, format!("Packets of {path} bytes reach {host}"), Some(format!("{iface}, and the whole size gets through.")))
        }
        (None, Some(path)) => outcome(
            StepStatus::Pass,
            format!("Packets of up to {path} bytes got answers"),
            Some("Some pings went missing at random, so this is a lower bound.".into()),
        ),
        (None, None) => outcome(StepStatus::Warn, format!("Only small pings reach {host}"), Some(format!("{iface}, and every large ping went missing."))),
    }
}

pub fn engine_proxy_outcome(p: &Plan, row: &EngineNetwork) -> Outcome {
    let quayside = p.proxy_shown();
    match (row.state, &quayside) {
        (ApplyState::Applied, _) => outcome(StepStatus::Pass, row.summary.clone(), None),
        (ApplyState::NotApplied, Some(q)) => {
            outcome(StepStatus::Warn, row.summary.clone(), Some(format!("Quayside goes through {q}; Apply gives {} the same proxy for its pulls.", row.name)))
        }
        (ApplyState::NotApplied, None) => outcome(StepStatus::Pass, row.summary.clone(), None),
        (ApplyState::NeedsRestart, _) => outcome(StepStatus::Warn, row.summary.clone(), Some(format!("{} reads its new settings when it restarts.", row.name))),
        (ApplyState::ReadOnly, _) if row.matches == Some(false) && quayside.is_some() => {
            outcome(StepStatus::Warn, row.summary.clone(), row.elsewhere.as_ref().map(|e| format!("It differs from Quayside's proxy. Change it in {e}.")))
        }
        (ApplyState::ReadOnly, _) => outcome(StepStatus::Pass, row.summary.clone(), row.elsewhere.as_ref().map(|e| format!("Set in {e}."))),
        (ApplyState::Unsupported, Some(_)) => outcome(StepStatus::Warn, row.summary.clone(), None),
        (ApplyState::Unsupported, None) => outcome(StepStatus::Pass, row.summary.clone(), None),
        (ApplyState::Stopped | ApplyState::Failed, _) => outcome(StepStatus::Warn, row.summary.clone(), None),
    }
}

pub fn wsl_outcome(config: &WslConfig, vm: Option<&Vm>, firewall: Option<&FirewallRead>) -> Outcome {
    let mode = match vm {
        Some(vm) if vm.mirrored => "mirrored",
        _ => config.mode(),
    };
    let mut facts = vec![match mode {
        "mirrored" => "Mirrored networking".to_string(),
        "nat" => "NAT networking".to_string(),
        other => format!("{other} networking"),
    }];
    let tunneling = vm.map(Vm::dns_tunneling).filter(|t| *t).or(config.dns_tunneling);
    facts.push(match tunneling {
        Some(true) => "DNS tunneling on".into(),
        Some(false) => "DNS tunneling off".into(),
        None => "DNS tunneling left at WSL's default".into(),
    });
    let mut status = StepStatus::Pass;
    let mut notes = Vec::new();
    match firewall {
        Some(FirewallRead::Read(Firewall { enabled, inbound, outbound, blocked_out, .. })) => {
            facts.push(match enabled {
                Some(false) => "Hyper-V firewall off".into(),
                _ => format!("Hyper-V firewall: inbound {}, outbound {}", inbound.to_lowercase(), outbound.to_lowercase()),
            });
            if *enabled != Some(false) && outbound.eq_ignore_ascii_case("block") {
                status = StepStatus::Fail;
                notes.push("The Hyper-V firewall blocks WSL's outgoing connections unless a rule allows them.".to_string());
            }
            if !blocked_out.is_empty() {
                status = status.max_with(StepStatus::Warn);
                notes.push(format!("Outbound rules that block WSL: {}.", blocked_out.join(", ")));
            }
        }
        Some(FirewallRead::Absent) => facts.push("no Hyper-V firewall".into()),
        Some(FirewallRead::Unreadable(why)) => {
            facts.push("Hyper-V firewall unread".into());
            notes.push(format!("{why} To check it yourself, run this in PowerShell as an administrator: {}", super::host::FIREWALL_COMMAND));
        }
        None => {
            facts.push("Hyper-V firewall unread".into());
            notes.push(format!(
                "Windows didn't answer within {STEP_LIMIT_SECS} seconds; the next run reads what it found. To check it yourself, run this in PowerShell: {}",
                super::host::FIREWALL_COMMAND
            ));
        }
    }
    if config.found {
        notes.insert(0, format!("Read from {}.", config.path.as_deref().unwrap_or(".wslconfig")));
    } else {
        notes.insert(0, "No .wslconfig, so WSL uses its defaults.".into());
    }
    outcome(status, facts.join(", "), Some(notes.join(" ")))
}

impl StepStatus {
    /// The more serious of two finished results.
    pub fn max_with(self, other: StepStatus) -> StepStatus {
        let rank = |s: StepStatus| match s {
            StepStatus::Fail => 3,
            StepStatus::Warn => 2,
            StepStatus::Pass => 1,
            _ => 0,
        };
        if rank(other) > rank(self) { other } else { self }
    }
}

pub fn routes_outcome(overlaps: &[Overlap], read: Result<usize, String>) -> Outcome {
    match (overlaps.first(), read) {
        (Some(o), _) => outcome(
            StepStatus::Warn,
            format!(
                "{} {} goes through {}, overlapping {} ({})",
                o.vpn.as_deref().map(|v| format!("{v}'s route")).unwrap_or_else(|| "A route to".into()),
                o.route,
                o.interface,
                o.owner,
                o.subnet
            ),
            Some(
                format!(
                    "Traffic for those addresses goes to the containers instead of {}, or the other way round. {}",
                    o.vpn.as_deref().unwrap_or("that network"),
                    if overlaps.len() > 1 { format!("{} overlaps in all.", overlaps.len()) } else { String::new() }
                )
                .trim_end()
                .to_string(),
            ),
        ),
        (None, Ok(n)) => outcome(
            StepStatus::Pass,
            "No route overlaps a container subnet".to_string(),
            Some(format!("Checked {} against the engine's networks.", if n == 1 { "1 route".to_string() } else { format!("{n} routes") })),
        ),
        (None, Err(why)) => outcome(StepStatus::Skipped, "Quayside couldn't read this computer's routes", Some(why)),
    }
}

pub fn ports_outcome(hits: &[ReservedPort], problem: Option<&str>) -> Outcome {
    match (hits.first(), problem) {
        (Some(h), _) => outcome(
            if hits.iter().any(|h| !h.running) { StepStatus::Fail } else { StepStatus::Warn },
            format!("Windows reserved {}-{}, which holds {} port {}", h.start, h.end, possessive(&h.container), h.port),
            Some(if h.running {
                "The container has the port now, but it won't get it back after a restart until the range is freed or moves.".into()
            } else {
                "The container can't start while Windows holds that port.".into()
            }),
        ),
        (None, Some(why)) => outcome(StepStatus::Skipped, "Quayside couldn't read the reserved ranges", Some(why.to_string())),
        (None, None) => outcome(StepStatus::Pass, "No published port is in a reserved range", None),
    }
}

// ───────────── The verdict ─────────────

/// Everything the doctor found.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// The probe started, or why it couldn't.
    pub helper: Option<Result<(), String>>,
    pub container_proxy: Option<ContainerProxy>,
    pub container_dns: Option<Answer>,
    pub container_tcp: Option<Connection>,
    pub container_tls: Option<Tls>,
    pub mtu: Option<Mtu>,
    pub vm: Option<Vm>,
    pub engine_proxy: Option<EngineNetwork>,
    pub host_dns: Option<Answer>,
    pub host_tcp: Option<Connection>,
    pub host_tls: Option<Tls>,
    /// TCP to Quayside's proxy from this computer.
    pub proxy_here: Option<Connection>,
    /// TCP to the proxy from the container: its own, or Quayside's as containers reach it.
    pub proxy_there: Option<Connection>,
    pub wsl: Option<WslConfig>,
    pub firewall: Option<FirewallRead>,
    pub overlaps: Vec<Overlap>,
    /// Suggest a Free Subnet's pick for the network a route overlaps.
    pub free_subnet: Option<String>,
    pub reserved: Vec<ReservedPort>,
    /// Quayside's own request: the status, or what went wrong.
    pub target: Option<Result<u16, String>>,
    pub adapters: Vec<Adapter>,
    pub dns_servers: Vec<String>,
    /// Fingerprints of the certificates Quayside already trusts besides the system's.
    pub added: Vec<String>,
    /// New containers get the added certificates.
    pub containers_trust: bool,
    /// New containers get the proxy.
    pub containers_proxy: bool,
}

struct Cause {
    status: StepStatus,
    hop: Hop,
    summary: String,
    fixes: Vec<Fix>,
}

fn cause(status: StepStatus, hop: Hop, summary: String, fixes: Vec<Fix>) -> Cause {
    Cause { status, hop, summary, fixes }
}

/// The DNS fix for the engine: WSL's tunnel, Docker's daemon.json or Podman's containers.conf.
fn dns_fix(p: &Plan, f: &Facts, for_container: bool) -> Fix {
    let servers: Vec<String> = f.dns_servers.iter().filter(|s| !s.contains(':')).take(3).cloned().collect();
    let list = if servers.is_empty() { "<your DNS server>".to_string() } else { servers.join(", ") };
    let quoted =
        if servers.is_empty() { "\"<your DNS server>\"".to_string() } else { servers.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ") };
    let cli = cli_name(p.kind);
    if for_container {
        let flags = servers.iter().map(|s| format!("--dns {s}")).collect::<Vec<_>>().join(" ");
        return Fix::new(
            FixKind::SetDns,
            format!("Give {} DNS servers that answer", p.source_label),
            format!("{} asks a DNS server that doesn't know {}. Recreate it with {}'s DNS servers ({list}).", p.source_label, p.target.host, p.here),
        )
        .snippet(format!(
            "# docker run, podman run or wslc run\n{cli} run {} <image>\n\n# compose.yaml\nservices:\n  <service>:\n    dns: [{quoted}]",
            if flags.is_empty() { "--dns <your DNS server>".into() } else { flags }
        ));
    }
    let mut fix = match p.kind {
        // Without the tunnel, WSL's VM asks DNS servers that don't know a VPN's names; mirrored
        // networking doesn't change that. WSL Containers' session VM doesn't follow .wslconfig.
        _ if p.kind != EngineKind::Wslc && p.wsl_vm && f.vm.as_ref().is_some_and(|vm| !vm.dns_tunneling()) => Fix::new(
            FixKind::SetDns,
            "Turn on WSL's DNS tunneling",
            "With DNS tunneling, WSL asks Windows to look names up, so the VPN's DNS servers answer containers too. WSL reads it when it restarts, which stops every distro.",
        )
        .snippet("# %USERPROFILE%\\.wslconfig\n[wsl2]\ndnsTunneling=true\n\n# then, in PowerShell\nwsl --shutdown"),
        EngineKind::Podman => Fix::new(
            FixKind::SetDns,
            format!("Give {} DNS servers that answer", p.engine),
            format!("New containers ask these instead ({list})."),
        )
        .snippet(format!("# ~/.config/containers/containers.conf, or in the Podman machine\n[containers]\ndns_servers = [{quoted}]")),
        EngineKind::Wslc => {
            let flags = if servers.is_empty() { "--dns <your DNS server>".to_string() } else { servers.iter().map(|s| format!("--dns {s}")).collect::<Vec<_>>().join(" ") };
            Fix::new(
                FixKind::SetDns,
                "Give containers DNS servers that answer",
                format!("WSL Containers has no setting for every container's DNS servers, so give them when a container starts ({list})."),
            )
            .snippet(format!("wslc run {flags} <image>"))
        }
        _ => Fix::new(FixKind::SetDns, format!("Give {} DNS servers that answer", p.engine), format!("New containers ask these instead ({list})."))
            .snippet(format!("# /etc/docker/daemon.json (Docker Desktop: Settings > Docker Engine), then restart Docker\n{{\n  \"dns\": [{quoted}]\n}}")),
    };
    fix.engine = Some(p.kind);
    fix
}

fn apply_proxy_fix(p: &Plan, row: &EngineNetwork) -> Fix {
    let mut fix = Fix::new(
        FixKind::ApplyProxy,
        format!("Apply the proxy to {}", row.name),
        format!("{} pulls through Quayside's proxy and trusts its added certificates once applied.", row.name),
    );
    fix.engine = Some(p.kind);
    fix.href = Some("/settings?section=network".into());
    fix
}

fn pass_proxy_fix(p: &Plan) -> Fix {
    let mut fix = Fix::new(
        FixKind::PassProxy,
        "Pass the proxy to new containers",
        format!(
            "New containers get HTTP_PROXY, HTTPS_PROXY and NO_PROXY for {}.{}",
            p.proxy_shown().unwrap_or_default(),
            p.source.as_ref().map(|s| format!(" Recreate {s} to give it them.")).unwrap_or_default()
        ),
    );
    fix.href = Some("/settings?section=network".into());
    fix
}

fn trust_fix(p: &Plan, f: &Facts, cert: &CertInfo, authority: &str) -> Option<Fix> {
    if trusted_everywhere(f, cert) {
        let source = p.source.as_ref()?;
        return Some(Fix::new(
            FixKind::Manual,
            format!("Recreate {source}"),
            format!("Quayside trusts {authority} and new containers get it, but {source} was made before that. Recreated, it gets the certificate bundle."),
        ));
    }
    // Quayside applies certificates where it runs the engine itself; elsewhere it says where to add them.
    let row = f.engine_proxy.as_ref();
    let both = format!("Adds {authority} to Quayside's certificates and turns on Trust added certificates in new containers.");
    let detail = match row.map(|r| r.state) {
        Some(ApplyState::Unsupported) => format!("{both} Quayside can't add certificates to {} itself.", p.engine),
        Some(ApplyState::ReadOnly) => match row.and_then(|r| r.elsewhere.as_deref()) {
            Some(e) => format!("{both} Add it to {} in {e}.", p.engine),
            None => format!("{both} {} keeps certificates of its own.", p.engine),
        },
        _ => format!("Adds {authority} to Quayside's certificates, applies it to {}, and turns on Trust added certificates in new containers.", p.engine),
    };
    let mut fix = Fix::new(FixKind::TrustCertificate, format!("Trust {authority} in engines and containers"), detail);
    fix.engine = Some(p.kind);
    fix.certificate = Some(cert.clone());
    fix.href = Some("/settings?section=network".into());
    Some(fix)
}

/// Quayside already trusts the certificate and gives it to new containers.
fn trusted_everywhere(f: &Facts, cert: &CertInfo) -> bool {
    f.containers_trust && f.added.iter().any(|a| a.eq_ignore_ascii_case(&cert.fingerprint))
}

/// Getting out of a route's way: a network of your own moves to a subnet Suggest a Free Subnet
/// picks; the engine's default network moves in its config; the VM's subnet moves when the VM
/// starts again after the VPN.
fn subnet_fixes(p: &Plan, o: &Overlap, avoid: Vec<String>, free: Option<&str>) -> Vec<Fix> {
    let via = o.vpn.clone().unwrap_or_else(|| format!("the route through {}", o.interface));
    let create = |title: String, detail: String| {
        let mut fix = Fix::new(FixKind::ChangeSubnet, title, detail);
        fix.network = o.network.then(|| o.owner.clone());
        fix.subnet = free.map(String::from);
        fix.avoid = avoid.clone();
        fix.engine = Some(p.kind);
        fix.href = Some("/networks?create=1".into());
        fix
    };
    let pick = free
        .map(|f| format!("Suggest a Free Subnet picks {f}, clear of {}", o.route))
        .unwrap_or_else(|| format!("Suggest a Free Subnet picks one clear of {}", o.route));
    if o.network {
        return vec![create(
            format!("Move {} to a free subnet", o.owner),
            format!("Create {} again on a free subnet and move its containers to it. {pick}.", o.owner),
        )];
    }
    if o.owner.starts_with("where ") {
        let fix = match p.kind {
            EngineKind::Docker if p.windows && !p.wsl_vm => Fix::new(
                FixKind::Manual,
                "Move Docker Desktop's subnet",
                format!(
                    "Docker Desktop's VM sits on {}, which {via} also routes. Pick another under Settings > Resources > Network in Docker Desktop.",
                    o.subnet
                ),
            ),
            _ if p.wsl_vm => Fix::new(
                FixKind::Manual,
                "Restart WSL after the VPN connects",
                format!(
                    "WSL took {} before {via} claimed it. Shut WSL down with the VPN connected, and it picks a subnet no route uses when it starts.",
                    o.subnet
                ),
            )
            .snippet("wsl --shutdown"),
            _ => Fix::new(
                FixKind::Manual,
                format!("Move {} VM subnet", possessive(&p.engine)),
                format!(
                    "{} VM sits on {}, which {via} also routes. Restart it with the VPN connected, or give it another subnet.",
                    possessive(&p.engine),
                    o.subnet
                ),
            ),
        };
        return vec![fix];
    }
    let gateway = free.and_then(parse_lenient).and_then(|b| b.first_host().map(|g| format!("{g}/{}", b.len)));
    let mut fixes = vec![create(
        "Run containers on a network of your own".into(),
        format!("{} is {} default network, so containers that don't name one use it. {pick}.", o.owner, possessive(&p.engine)),
    )];
    match p.kind {
        EngineKind::Docker => fixes.push(
            Fix::new(
                FixKind::Manual,
                format!("Move {} bridge network", possessive(&p.engine)),
                format!("Set \"bip\" in daemon.json to a gateway on a free subnet, then restart {}.", p.engine),
            )
            .snippet(format!(
                "# /etc/docker/daemon.json (Docker Desktop: Settings > Docker Engine)\n{{\n  \"bip\": \"{}\"\n}}",
                gateway.as_deref().unwrap_or("<gateway>/<length>")
            )),
        ),
        EngineKind::Podman => fixes.push(
            Fix::new(
                FixKind::Manual,
                format!("Move {} default network", possessive(&p.engine)),
                format!("Set default_subnet in containers.conf where Podman runs, then restart {}.", p.engine),
            )
            .snippet(format!("# containers.conf\n[network]\ndefault_subnet = \"{}\"", free.unwrap_or("<subnet>"))),
        ),
        _ => {}
    }
    fixes
}

fn mtu_fix(p: &Plan, mtu: u32) -> Fix {
    let cli = cli_name(p.kind);
    let mut snippet = format!(
        "# A network whose containers send smaller packets\n{cli} network create --opt com.docker.network.driver.mtu={mtu} small-mtu\n\n# compose.yaml\nnetworks:\n  default:\n    driver_opts:\n      com.docker.network.driver.mtu: {mtu}"
    );
    if p.kind == EngineKind::Docker {
        snippet.push_str(&format!("\n\n# Or every network: /etc/docker/daemon.json, then restart Docker\n{{\n  \"mtu\": {mtu}\n}}"));
    }
    if p.windows {
        snippet.push_str(&format!("\n\n# Or WSL's own interface, from inside its distro (until WSL restarts)\nsudo ip link set dev eth0 mtu {mtu}"));
    }
    Fix::new(FixKind::Manual, format!("Lower the MTU to {mtu}"), format!("Containers then send packets the path can carry, {mtu} bytes or less."))
        .snippet(snippet)
}

/// One sentence and the fixes, from the first thing that went wrong.
pub fn verdict(p: &Plan, f: &Facts) -> DoctorVerdict {
    let mut causes: Vec<Cause> = Vec::new();
    let host = &p.target.host;
    let src = p.source_title();
    let here = p.here;
    let quayside_proxy = p.proxy_shown();
    let container_proxy = f.container_proxy.as_ref().and_then(|c| c.used.clone());

    // This computer can't resolve the target and has no proxy to do it.
    if let Some(dns) = &f.host_dns
        && !dns.ok()
        && quayside_proxy.is_none()
    {
        causes.push(cause(
            StepStatus::Fail,
            Hop::Host,
            format!("{host} doesn't resolve on {here}. {}", dns.error.clone().unwrap_or_default()),
            vec![Fix::new(
                FixKind::Manual,
                "Check the name and your connection",
                format!("Check the spelling of {host}, and that {here} is online and on its VPN if the name needs one."),
            )],
        ));
    }

    // The proxy: this computer can't reach it, it wants a sign-in, or the container's is out of reach.
    if let (Some(q), Some(c)) = (&quayside_proxy, &f.proxy_here)
        && *c != Connection::Open
    {
        causes.push(cause(
            StepStatus::Fail,
            Hop::Proxy,
            format!("{} can't reach the proxy at {q}.", capital(here)),
            vec![Fix::new(
                FixKind::Manual,
                "Check the proxy's address",
                format!("Check {q} in Settings > Network, and that {here} is on the network or VPN the proxy serves."),
            )],
        ));
    }
    if f.host_tls.as_ref().and_then(|t| t.failure.as_ref()) == Some(&Failure::ProxyAuth) {
        let mut fix = Fix::new(FixKind::Manual, "Sign in to the proxy", "Enter the proxy's user name and password under Settings > Network > Proxy sign-in.");
        fix.href = Some("/settings?section=network".into());
        causes.push(cause(StepStatus::Fail, Hop::Proxy, format!("The proxy at {} asks for a sign-in.", quayside_proxy.clone().unwrap_or_default()), vec![fix]));
    }
    if let (Some((h, port)), Some(c)) = (&container_proxy, &f.container_tcp)
        && *c != Connection::Open
    {
        let shown = super::tls::authority(h, *port);
        let fix = if is_loopback(h) {
            Fix::new(
                FixKind::Manual,
                format!("Point {src} at a proxy it can reach"),
                format!(
                    "Inside a container, {h} is the container itself. Use host.docker.internal (host.containers.internal on Podman), or Pass the proxy to new containers, which does that for you."
                ),
            )
        } else {
            Fix::new(FixKind::Manual, format!("Check {src}'s proxy"), format!("Check that {shown} is right and reachable from where the engine runs."))
        };
        causes.push(cause(StepStatus::Fail, Hop::Proxy, format!("{src} can't reach its proxy at {shown}."), vec![fix]));
    }

    // The container goes direct where the network wants the proxy.
    let direct_failed = container_proxy.is_none() && f.container_tcp.as_ref().is_some_and(|c| *c != Connection::Open);
    if let Some(q) = &quayside_proxy
        && direct_failed
    {
        let how = match f.container_tcp {
            Some(Connection::Refused) => "was refused",
            _ => "got no answer",
        };
        let mut fixes = Vec::new();
        if !f.containers_proxy {
            fixes.push(pass_proxy_fix(p));
        }
        if let Some(s) = &p.source {
            let reach = match p.kind {
                EngineKind::Podman => "host.containers.internal",
                _ => "host.docker.internal",
            };
            let proxy_for_container = p
                .proxy
                .as_ref()
                .filter(|u| u.host_str().is_some_and(crate::http::bypass::is_loopback))
                .map(|u| format!("http://{reach}:{}", u.port_or_known_default().unwrap_or(80)))
                .unwrap_or_else(|| format!("http://{q}"));
            fixes.push(
                Fix::new(FixKind::Manual, format!("Give {s} the proxy"), format!("Recreate {s} with the proxy variables, or add them to its Compose service."))
                    .snippet(format!("HTTPS_PROXY={proxy_for_container}\nHTTP_PROXY={proxy_for_container}\nNO_PROXY=localhost,127.0.0.1")),
            );
        }
        causes.push(cause(
            StepStatus::Fail,
            Hop::Container,
            format!("{src} connects to {host} directly and {how}, but this network needs the proxy at {q}."),
            fixes,
        ));
    }

    // Names: what this computer resolves, the containers don't.
    let host_ok = f.host_dns.as_ref().is_some_and(Answer::ok);
    let vm_ok = f.vm.as_ref().map(|vm| vm.answer.ok());
    let container_dns_failed = f.container_dns.as_ref().is_some_and(|a| !a.ok());
    if container_dns_failed && container_proxy.is_none() && host_ok {
        if vm_ok == Some(false) {
            causes.push(cause(
                StepStatus::Fail,
                Hop::Engine,
                format!("{} resolves {host}, but where {} runs it doesn't, so containers can't either.", capital(here), p.engine),
                vec![dns_fix(p, f, false)],
            ));
        } else {
            causes.push(cause(
                StepStatus::Fail,
                Hop::Container,
                format!("{src} can't resolve {host}, though {} and {here} can.", p.engine),
                vec![dns_fix(p, f, p.source.is_some())],
            ));
        }
    }
    if let (Some(here_answer), Some(there)) = (&f.host_dns, &f.container_dns)
        && here_answer.ok()
        && there.ok()
        && split_answers(here_answer, there)
    {
        causes.push(cause(
            StepStatus::Warn,
            Hop::Engine,
            format!("{} gets {} for {host}, but {src} gets {}: they ask different DNS servers.", capital(here), here_answer.short(), there.short()),
            vec![dns_fix(p, f, false)],
        ));
    }

    // Connections: nothing gets through to the target directly, or only this computer does.
    let host_direct = f.host_tcp.as_ref() == Some(&Connection::Open);
    if quayside_proxy.is_none() && f.host_tcp.as_ref().is_some_and(|c| *c != Connection::Open) && f.host_dns.as_ref().is_some_and(Answer::ok) {
        let how = if f.host_tcp == Some(Connection::Refused) { "refused the connection" } else { "didn't answer" };
        let from = if direct_failed { format!("from {here} or {}", p.source_label) } else { format!("from {here}") };
        causes.push(cause(
            StepStatus::Fail,
            Hop::Target,
            format!("{host} {how} on port {} {from}.", p.target.port),
            vec![Fix::new(
                FixKind::Manual,
                "Check the port and your firewall",
                format!("Check that {host} serves port {}, and that no firewall or VPN on {here} drops it.", p.target.port),
            )],
        ));
    }
    if quayside_proxy.is_none() && direct_failed && host_direct && !container_dns_failed {
        let firewall_blocks = matches!(&f.firewall, Some(FirewallRead::Read(fw)) if fw.outbound.eq_ignore_ascii_case("block") || !fw.blocked_out.is_empty());
        let fix = if firewall_blocks {
            Fix::new(
                FixKind::Manual,
                "Let WSL's VMs connect out",
                "The Hyper-V firewall blocks WSL's outgoing connections. Ask whoever manages this PC, or allow them as an administrator.",
            )
            .snippet(format!("Set-NetFirewallHyperVVMSetting -Name '{}' -DefaultOutboundAction Allow", super::host::WSL_VM_CREATOR))
        } else {
            Fix::new(
                FixKind::Manual,
                format!("Check {} network", possessive(&p.engine)),
                format!("{} connects, so the block is between {src} and {here}: the engine's VM, its firewall or a route.", capital(here)),
            )
        };
        causes.push(cause(StepStatus::Fail, Hop::Engine, format!("{} connects to {host}, but {src} can't.", capital(here)), vec![fix]));
    }

    // TLS: an authority that isn't public, on either side.
    if let Some(tls) = &f.container_tls
        && tls.ok()
        && tls.anchor == Anchor::Private
        && let (Some(cert), Some(authority)) = (tls.top(), tls.authority())
    {
        let here_authority = f.host_tls.as_ref().filter(|t| t.ok()).and_then(Tls::authority);
        let summary = match &here_authority {
            Some(a) if *a != authority => format!("Something between {src} and {host} signs HTTPS as {authority}, while {here} sees {a}."),
            _ => format!("Your network signs HTTPS for {host} as {authority}, which isn't a public authority."),
        };
        let fix = trust_fix(p, f, cert, &authority);
        let status = if trusted_everywhere(f, cert) { StepStatus::Warn } else { StepStatus::Fail };
        causes.push(cause(status, Hop::Container, summary, fix.into_iter().collect()));
    }
    if let Some(tls) = &f.host_tls
        && tls.ok()
        && tls.anchor == Anchor::Private
        && matches!(tls.trusted_here, Some(Err(_)))
        && let (Some(cert), Some(authority)) = (tls.top(), tls.authority())
        && !causes.iter().any(|c| c.fixes.iter().any(|x| x.certificate.as_ref().is_some_and(|c2| c2.fingerprint == cert.fingerprint)))
    {
        causes.push(cause(
            StepStatus::Fail,
            Hop::Host,
            format!("{} doesn't trust {authority}, which signs {host}'s certificate on this network.", capital(here)),
            trust_fix(p, f, cert, &authority).into_iter().collect(),
        ));
    }

    // Large packets: a measured shortfall, or a handshake that stalls after connecting.
    let stalled = |t: &Option<Tls>| t.as_ref().and_then(|t| t.failure.as_ref()) == Some(&Failure::Stalled);
    if let Some((path, sent)) = f.mtu.as_ref().and_then(Mtu::short) {
        let failing = !f.container_tls.as_ref().is_some_and(Tls::ok);
        causes.push(cause(
            if failing { StepStatus::Fail } else { StepStatus::Warn },
            Hop::Engine,
            format!("Packets over {path} bytes don't get from {src} to {host}, but its network sends {sent}."),
            vec![mtu_fix(p, path)],
        ));
    } else if stalled(&f.container_tls) && f.container_tcp == Some(Connection::Open) {
        let smallest = f.adapters.iter().filter(|a| a.up && a.mtu >= 576 && a.mtu < 1500).min_by_key(|a| a.mtu);
        let adapter =
            smallest.map(|a| format!(" {} adapter on {here} has an MTU of {}.", possessive(a.vpn.as_deref().unwrap_or(&a.name)), a.mtu)).unwrap_or_default();
        causes.push(cause(
            StepStatus::Fail,
            Hop::Engine,
            format!("{src} connects to {host}, but the TLS handshake stalls: large packets likely go missing on the way.{adapter}"),
            vec![mtu_fix(p, smallest.map_or(1400, |a| a.mtu))],
        ));
    } else if stalled(&f.host_tls) {
        causes.push(cause(
            StepStatus::Fail,
            Hop::Host,
            format!("{} connects to {host}, but the TLS handshake stalls.", capital(here)),
            vec![Fix::new(
                FixKind::Manual,
                "Check your VPN and firewall",
                "A VPN or firewall that drops large packets, or inspects TLS slowly, does this. Try again off the VPN to compare.",
            )],
        ));
    }

    // Routes, the firewall and the engine's own proxy.
    if let Some(o) = f.overlaps.first() {
        let mut avoid: Vec<String> = Vec::new();
        let mut owners: Vec<&Overlap> = Vec::new();
        for x in &f.overlaps {
            if !avoid.contains(&x.route) {
                avoid.push(x.route.clone());
            }
            if !owners.iter().any(|y| y.owner == x.owner) {
                owners.push(x);
            }
        }
        let mut fixes: Vec<Fix> = Vec::new();
        for x in owners.iter().take(3) {
            for fix in subnet_fixes(p, x, avoid.clone(), f.free_subnet.as_deref()) {
                if !fixes.iter().any(|y| y.kind == fix.kind && y.title == fix.title) {
                    fixes.push(fix);
                }
            }
        }
        let more = match owners.len() - 1 {
            0 => String::new(),
            1 => " and 1 more subnet".into(),
            n => format!(" and {n} more subnets"),
        };
        causes.push(cause(
            StepStatus::Warn,
            Hop::Host,
            format!(
                "{} sends {} through {}, which overlaps {} ({}){more}.",
                o.vpn.clone().unwrap_or_else(|| capital(here)),
                o.route,
                o.interface,
                o.owner,
                o.subnet
            ),
            fixes,
        ));
    }
    if let Some(row) = &f.engine_proxy {
        match row.state {
            ApplyState::NotApplied | ApplyState::NeedsRestart if quayside_proxy.is_some() => {
                causes.push(cause(
                    StepStatus::Warn,
                    Hop::Engine,
                    format!("{} doesn't pull through Quayside's proxy yet.", row.name),
                    vec![apply_proxy_fix(p, row)],
                ));
            }
            ApplyState::ReadOnly if row.matches == Some(false) && quayside_proxy.is_some() => {
                let mut fix = Fix::new(
                    FixKind::Manual,
                    format!("Change {} proxy", possessive(&row.name)),
                    row.elsewhere.clone().map(|e| format!("Set it in {e}.")).unwrap_or_default(),
                );
                fix.engine = Some(p.kind);
                causes.push(cause(StepStatus::Warn, Hop::Engine, format!("{} pulls through a different proxy than Quayside.", row.name), vec![fix]));
            }
            _ => {}
        }
    }
    if let Some(r) = f.reserved.first() {
        let mut fix = Fix::new(
            FixKind::FreePort,
            format!("Free ports {}-{}", r.start, r.end),
            "The Ports page shows the commands that free a range Windows reserved. They need an administrator, so Quayside never runs them.",
        );
        fix.href = Some("/ports".into());
        causes.push(cause(
            if r.running { StepStatus::Warn } else { StepStatus::Fail },
            Hop::Host,
            format!("Windows reserved ports {}-{}, including {} port {}.", r.start, r.end, possessive(&r.container), r.port),
            vec![fix],
        ));
    }
    if let Some(Ok(code)) = f.target
        && code >= 500
    {
        causes.push(cause(
            StepStatus::Warn,
            Hop::Target,
            format!("{host} answered {code}: the way there works, and the server failed the request."),
            Vec::new(),
        ));
    }

    // The probe never started and nothing else explains it.
    if let Some(Err(why)) = &f.helper
        && !causes.iter().any(|c| c.status == StepStatus::Fail)
    {
        causes.push(cause(
            StepStatus::Warn,
            Hop::Container,
            format!("Quayside couldn't start its probe container, so only {here}'s side was checked. {why}"),
            Vec::new(),
        ));
    }

    let worst = causes.iter().map(|c| c.status).fold(StepStatus::Pass, StepStatus::max_with);
    let first = causes.iter().find(|c| c.status == worst);
    let mut fixes: Vec<Fix> = Vec::new();
    for c in causes.iter().filter(|c| c.status == StepStatus::Fail).chain(causes.iter().filter(|c| c.status != StepStatus::Fail)) {
        for fix in &c.fixes {
            if !fixes.iter().any(|x| x.kind == fix.kind && x.title == fix.title) {
                fixes.push(fix.clone());
            }
        }
    }
    match first {
        Some(c) => {
            let more = causes.iter().filter(|x| !std::ptr::eq(*x, c)).count();
            DoctorVerdict {
                status: worst,
                summary: if more > 0 && worst == StepStatus::Fail {
                    format!("{} {}", c.summary, if more == 1 { "One more thing needs a look.".to_string() } else { format!("{more} more things need a look.") })
                } else {
                    c.summary.clone()
                },
                hop: Some(c.hop),
                fixes,
            }
        }
        None => {
            let via = match (&container_proxy, &quayside_proxy) {
                (Some((h, port)), _) => format!(" through the proxy at {}", super::tls::authority(h, *port)),
                (None, Some(q)) => format!(", and {here} through {q}"),
                (None, None) => String::new(),
            };
            let signed =
                f.container_tls.as_ref().filter(|t| t.ok()).and_then(Tls::authority).map(|a| format!(" Its certificate comes from {a}.")).unwrap_or_default();
            let summary = if matches!(f.helper, Some(Ok(()))) {
                format!("{src} reaches {host}{via}.{signed}")
            } else {
                format!("{} reaches {host}{via}.", capital(here))
            };
            DoctorVerdict { status: StepStatus::Pass, summary, hop: None, fixes }
        }
    }
}

#[cfg(test)]
mod tests;
