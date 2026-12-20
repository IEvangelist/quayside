//! "Why can't A reach B?": the pure half of a trace. Probes run in a helper container that joins
//! the source's network namespace; this module builds their arguments, reads their output and
//! turns the results into a verdict.

use std::net::IpAddr;

use serde::Serialize;

use super::findings::{cli_name, is_loopback};
use crate::engine::{
    cli::operand,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

/// Labels helper containers so they can be told apart from the user's.
pub const HELPER_LABEL: &str = "dev.quayside.helper=netdiag";
/// The long-lived probe stops itself after this long even if Quayside can't remove it.
pub const HELPER_LIFETIME_SECS: u32 = 120;
/// How long a TCP connect waits before calling it a timeout.
pub const CONNECT_WAIT_SECS: u32 = 4;
/// How long a DNS query over UDP waits for an answer.
pub const DNS_WAIT_SECS: u32 = 3;
/// The name a DNS reachability query asks for. Any answer, even “no such name”, proves the server
/// is reachable over UDP.
pub const DNS_PROBE_NAME: &str = "example.com";

/// Ports where an HTTP request is worth trying after a successful connect.
const HTTP_PORTS: [u16; 15] = [80, 443, 3000, 4000, 4200, 5000, 5173, 8000, 8008, 8080, 8081, 8443, 8888, 9000, 9090];

const STAMP: &str = "a=$(tr -d . < /proc/uptime | cut -d' ' -f1)";
const STAMP_END: &str = "rc=$?; b=$(tr -d . < /proc/uptime | cut -d' ' -f1); echo \"@@ rc=$rc cs=$((b - a))\"";

/// `$1`: the name. Reports the nameserver, any hosts-file entry, then an `nslookup` against that
/// nameserver. The trailing dot stops search domains from being tried.
pub fn resolve_script() -> String {
    format!(
        "ns=$(awk '/^nameserver/{{print $2; exit}}' /etc/resolv.conf 2>/dev/null)\n\
         echo \"@@ nameserver=${{ns:-none}}\"\n\
         awk -v h=\"$1\" '$1 !~ /^#/ {{ for (i = 2; i <= NF; i++) if ($i == h) print \"@@ hosts=\" $1 }}' /etc/hosts 2>/dev/null\n\
         {STAMP}\n\
         timeout 8 nslookup \"$1.\" $ns 2>&1\n\
         {STAMP_END}"
    )
}

/// `$1`: address, `$2`: port, `$3`: seconds to wait.
pub fn connect_script() -> String {
    format!("{STAMP}\ntimeout 15 nc -z -w \"$3\" \"$1\" \"$2\" 2>&1\n{STAMP_END}")
}

/// `$1`: URL. Headers only; HTTPS certificates aren't checked by BusyBox `wget`.
pub fn http_script() -> String {
    format!("{STAMP}\ntimeout 20 wget -S --spider -T 8 -U quayside-trace \"$1\" 2>&1\n{STAMP_END}")
}

/// `$1`: name to ask for, `$2`: server address, `$3`: port, `$4`: seconds to wait. One A query
/// over UDP, sent once and retried once within the wait.
pub fn dns_query_script() -> String {
    format!("{STAMP}\ntimeout 10 nslookup -type=a -timeout=\"$4\" -retry=2 -port=\"$3\" \"$1\" \"$2\" 2>&1\n{STAMP_END}")
}

/// Images that run a DNS server, so a trace to them without a port means UDP port 53.
pub fn is_dns_image(image: &str) -> bool {
    let name = image.rsplit('/').next().unwrap_or(image).split([':', '@']).next().unwrap_or_default().to_ascii_lowercase();
    ["coredns", "bind9", "bind", "dnsmasq", "pihole", "unbound", "adguardhome", "technitium", "powerdns", "pdns-recursor", "knot-resolver", "blocky"].contains(&name.as_str())
}

/// What the user asked to reach.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetSpec {
    pub host: String,
    pub port: Option<u16>,
    /// Set for URLs: the full URL to request.
    pub url: Option<String>,
    pub https: bool,
    /// `Some(true)` for `host:port/udp`, `Some(false)` for `/tcp`; `None` to decide from the target.
    pub udp: Option<bool>,
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (!host.is_empty() && host.len() <= 253 && !host.starts_with(['-', '.']) && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')))
}

/// Reads `db`, `db:5432`, `dns:53/udp`, `[::1]:80` or `http(s)://host[:port]/path`.
pub fn parse_target(input: &str) -> EngineResult<TargetSpec> {
    let input = operand(input, "target")?;
    let bad = || EngineError::InvalidInput(format!("“{input}” isn't a name, host:port or URL Quayside can trace."));
    let lower = input.to_ascii_lowercase();
    let udp = match lower.rsplit_once('/') {
        Some((_, p @ ("udp" | "tcp"))) if !lower.contains("://") => Some(p == "udp"),
        _ => None,
    };
    let body = if udp.is_some() { &input[..input.len() - 4] } else { input.as_str() };
    let (scheme, rest) = if let Some(rest) = lower.strip_prefix("http://") {
        (Some(false), &input[7..7 + rest.len()])
    } else if let Some(rest) = lower.strip_prefix("https://") {
        (Some(true), &input[8..8 + rest.len()])
    } else if lower.contains("://") {
        return Err(EngineError::InvalidInput("Quayside traces http:// and https:// URLs, or a host and port.".into()));
    } else {
        (None, body)
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if authority.contains('@') {
        return Err(EngineError::InvalidInput("Leave the user name and password out of the URL.".into()));
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let end = v6.find(']').ok_or_else(bad)?;
        (&v6[..end], v6[end + 1..].strip_prefix(':'))
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    let port = match port {
        Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| EngineError::InvalidInput(format!("“{p}” isn't a port number.")))?),
        None => None,
    };
    let host = host.trim_end_matches('.').to_string();
    if !valid_host(&host) || (scheme.is_none() && rest.len() != authority.len()) {
        return Err(bad());
    }
    let https = scheme == Some(true);
    Ok(TargetSpec {
        port: port.or(scheme.map(|s| if s { 443 } else { 80 })),
        url: scheme.map(|_| input.clone()),
        https,
        host,
        udp,
    })
}

pub fn is_http_port(port: u16) -> bool {
    HTTP_PORTS.contains(&port)
}

fn helper_name(name: &str) -> EngineResult<String> {
    let name = operand(name, "helper name")?;
    if !name.starts_with(crate::engine::volumes::HELPER_PREFIX) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a Quayside helper name.".into()));
    }
    Ok(name)
}

fn namespace(container: &str) -> EngineResult<String> {
    let id = operand(container, "container")?;
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a container name or ID.".into()));
    }
    Ok(format!("container:{id}"))
}

/// Starts the long-lived probe in `source`'s network namespace. It sleeps until removed, and
/// `--rm` plus the sleep's end clean it up even if Quayside can't. The flags are the same on
/// every engine.
pub fn helper_args(_kind: EngineKind, name: &str, source: &str, image: &str) -> EngineResult<Vec<String>> {
    Ok(vec![
        "run".into(),
        "--detach".into(),
        "--rm".into(),
        "--name".into(),
        helper_name(name)?,
        "--label".into(),
        HELPER_LABEL.into(),
        "--network".into(),
        namespace(source)?,
        operand(image, "image")?,
        "sleep".into(),
        HELPER_LIFETIME_SECS.to_string(),
    ])
}

/// A one-shot helper in `target`'s namespace that lists listening TCP (or UDP) sockets.
pub fn listen_args(_kind: EngineKind, name: &str, target: &str, image: &str, udp: bool) -> EngineResult<Vec<String>> {
    Ok(vec![
        "run".into(),
        "--rm".into(),
        "--name".into(),
        helper_name(name)?,
        "--label".into(),
        HELPER_LABEL.into(),
        "--network".into(),
        namespace(target)?,
        operand(image, "image")?,
        "netstat".into(),
        netstat_flags(udp).into(),
    ])
}

pub fn netstat_flags(udp: bool) -> &'static str {
    if udp { "-uln" } else { "-tln" }
}

/// Runs `script` in the probe with `args` as `$1…`, never interpolated into the script.
pub fn probe_args(name: &str, script: &str, args: &[&str]) -> EngineResult<Vec<String>> {
    let mut out = vec!["exec".into(), helper_name(name)?, "sh".into(), "-c".into(), script.into(), "sh".into()];
    for a in args {
        out.push(operand(a, "probe argument")?);
    }
    Ok(out)
}

pub fn remove_args(kind: EngineKind, name: &str) -> EngineResult<Vec<String>> {
    let verb = if kind == EngineKind::Wslc { "remove" } else { "rm" };
    Ok(vec![verb.into(), "--force".into(), helper_name(name)?])
}

/// The same probe as a one-off command people can run themselves.
pub fn reproduce(kind: EngineKind, namespace_of: &str, image: &str, command: &str) -> String {
    format!("{} run --rm --network container:{namespace_of} {image} {command}", cli_name(kind))
}

/// The `@@ rc=… cs=…` trailer every probe prints, and the output above it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbeOutput {
    pub rc: Option<i32>,
    pub elapsed_ms: Option<u64>,
    pub markers: Vec<(String, String)>,
    pub text: String,
}

pub fn parse_probe(out: &str) -> ProbeOutput {
    let mut probe = ProbeOutput::default();
    let mut text = Vec::new();
    for line in out.lines() {
        match line.strip_prefix("@@ ") {
            Some(marker) if marker.starts_with("rc=") => {
                for part in marker.split_whitespace() {
                    match part.split_once('=') {
                        Some(("rc", v)) => probe.rc = v.parse().ok(),
                        Some(("cs", v)) => probe.elapsed_ms = v.parse::<u64>().ok().map(|cs| cs * 10),
                        _ => {}
                    }
                }
            }
            Some(marker) => {
                if let Some((k, v)) = marker.split_once('=') {
                    probe.markers.push((k.to_string(), v.to_string()));
                }
            }
            None => text.push(line.trim_end()),
        }
    }
    while text.last().is_some_and(|l| l.is_empty()) {
        text.pop();
    }
    probe.text = excerpt(&text.join("\n"));
    probe
}

/// Keeps evidence short enough to read and copy: at most 40 lines and 4 KB.
pub fn excerpt(text: &str) -> String {
    let mut out: String = text.lines().take(40).collect::<Vec<_>>().join("\n");
    if out.len() > 4096 {
        let mut cut = 4096;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n…");
    } else if text.lines().count() > 40 {
        out.push_str("\n…");
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub nameserver: Option<String>,
    pub hosts_file: Vec<String>,
    pub addresses: Vec<String>,
    pub error: Option<String>,
}

/// Reads the resolve probe: BusyBox `nslookup` prints the server's address first, then answers.
pub fn parse_lookup(probe: &ProbeOutput) -> Lookup {
    let marker = |key: &str| probe.markers.iter().filter(|(k, _)| k == key).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    let nameserver = marker("nameserver").into_iter().next().filter(|n| n != "none");
    let mut addresses = Vec::new();
    let mut server_seen = false;
    let mut error = None;
    for line in probe.text.lines().map(str::trim) {
        if line.starts_with("Server:") {
            server_seen = false;
            continue;
        }
        if let Some(rest) = line.strip_prefix("Address") {
            // `Address: 1.2.3.4` or the older `Address 1: 1.2.3.4 name`.
            let value = rest.split_once(':').map(|(_, v)| v).unwrap_or_default().split_whitespace().next().unwrap_or_default();
            // The first address after `Server:` is the DNS server's own.
            if !server_seen {
                server_seen = true;
                continue;
            }
            if value.parse::<IpAddr>().is_ok() && !addresses.iter().any(|a| a == value) {
                addresses.push(value.to_string());
            }
        } else if line.contains("can't find") || line.contains("NXDOMAIN") {
            error.get_or_insert_with(|| "The name doesn't exist.".to_string());
        } else if line.contains("timed out") || line.contains("no servers could be reached") {
            error = Some("The DNS server didn't answer.".into());
        }
    }
    if probe.rc.is_some_and(|rc| rc == 124 || rc == 143) {
        error = Some("The DNS server didn't answer.".into());
    }
    Lookup { nameserver, hosts_file: marker("hosts"), addresses, error }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listener {
    pub address: String,
    pub port: u16,
}

/// Reads `netstat -tln` (or `-uln`), leaving out the engine's own DNS listener on 127.0.0.11.
/// UDP sockets have no LISTEN state; every bound one counts.
pub fn parse_listeners(out: &str, udp: bool) -> Vec<Listener> {
    let mut found: Vec<Listener> = out
        .lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            let proto = cols.first()?;
            let wanted = if udp { proto.starts_with("udp") } else { proto.starts_with("tcp") && line.contains("LISTEN") };
            if !wanted {
                return None;
            }
            let (address, port) = cols.get(3)?.rsplit_once(':')?;
            let address = if address.is_empty() { "::".to_string() } else { address.to_string() };
            Some(Listener { port: port.parse().ok()?, address })
        })
        .filter(|l| l.address != "127.0.0.11")
        .collect();
    found.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.address.cmp(&b.address)));
    found.dedup();
    found
}

#[derive(Debug, Clone, PartialEq)]
pub enum Listening {
    /// Not a container, so nothing to look inside.
    NotContainer,
    NotRunning,
    All,
    Loopback(String),
    Specific(String),
    /// Nothing on the port; these are the ports something does listen on.
    Nothing(Vec<u16>),
    Unknown(String),
}

pub fn listening_on(listeners: &[Listener], port: u16) -> Listening {
    let on: Vec<&Listener> = listeners.iter().filter(|l| l.port == port).collect();
    if on.iter().any(|l| matches!(l.address.as_str(), "0.0.0.0" | "::" | "*" | "[::]")) {
        return Listening::All;
    }
    if let Some(l) = on.iter().find(|l| !is_loopback(&l.address)) {
        return Listening::Specific(l.address.clone());
    }
    if let Some(l) = on.first() {
        return Listening::Loopback(l.address.clone());
    }
    let mut others: Vec<u16> = listeners.iter().map(|l| l.port).collect();
    others.dedup();
    Listening::Nothing(others)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Connection {
    NotTried,
    Open,
    Refused,
    TimedOut,
    Error(String),
}

pub fn parse_connect(probe: &ProbeOutput, wait_secs: u32) -> Connection {
    match probe.rc {
        Some(0) => Connection::Open,
        _ if probe.text.contains("bad address") => Connection::Error("The address didn't resolve.".into()),
        Some(124 | 143) => Connection::TimedOut,
        Some(_) if probe.elapsed_ms.is_some_and(|ms| ms + 300 >= u64::from(wait_secs) * 1000) => Connection::TimedOut,
        Some(_) => Connection::Refused,
        None => Connection::Error(if probe.text.is_empty() { "The probe didn't finish.".into() } else { probe.text.clone() }),
    }
}

/// What a DNS query over UDP got back.
#[derive(Debug, Clone, PartialEq)]
pub struct DnsAnswer {
    /// `Open` when any DNS reply came back, even one saying the name doesn't exist.
    pub connection: Connection,
    /// The reply in a few words: addresses, or a code like `NXDOMAIN` or `REFUSED`.
    pub answer: Option<String>,
}

/// Reads the DNS query probe. BusyBox `nslookup` prints `Server:` only once a reply arrives, and
/// reports an ICMP “port unreachable” as a refused read before timing out.
pub fn parse_dns_answer(probe: &ProbeOutput) -> DnsAnswer {
    let lower = probe.text.to_ascii_lowercase();
    if probe.text.lines().any(|l| l.trim_start().starts_with("Server:")) {
        let code = probe.text.lines().find(|l| l.to_ascii_lowercase().contains("can't find")).and_then(|l| l.rsplit_once(": ")).map(|(_, c)| c.trim().to_string());
        let answer = code.or_else(|| {
            let addresses = parse_lookup(probe).addresses;
            (!addresses.is_empty()).then(|| addresses.join(", "))
        });
        return DnsAnswer { connection: Connection::Open, answer };
    }
    let connection = if lower.contains("connection refused") {
        Connection::Refused
    } else if lower.contains("bad address") {
        Connection::Error("The address didn't resolve.".into())
    } else if probe.rc.is_some_and(|rc| rc == 124 || rc == 143) || lower.contains("timed out") || lower.contains("no servers could be reached") {
        Connection::TimedOut
    } else if probe.rc.is_none() {
        Connection::Error(if probe.text.is_empty() { "The probe didn't finish.".into() } else { probe.text.clone() })
    } else {
        Connection::Error(if probe.text.is_empty() { "No DNS reply came back.".into() } else { probe.text.clone() })
    };
    DnsAnswer { connection, answer: None }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HttpResult {
    NotTried,
    Status { code: u16, reason: String, headers: Vec<(String, String)> },
    NoResponse(String),
}

/// Headers worth showing; the rest stay in the evidence.
const KEY_HEADERS: [&str; 5] = ["server", "content-type", "location", "content-length", "www-authenticate"];

pub fn parse_http(probe: &ProbeOutput) -> HttpResult {
    let mut status: Option<(u16, String)> = None;
    let mut headers = Vec::new();
    for line in probe.text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("HTTP/") {
            let mut parts = rest.splitn(3, ' ');
            let _version = parts.next();
            if let Some(code) = parts.next().and_then(|c| c.parse().ok()) {
                status = Some((code, parts.next().unwrap_or_default().trim().to_string()));
                headers.clear();
            }
        } else if line.starts_with("  ")
            && status.is_some()
            && let Some((k, v)) = trimmed.split_once(':')
            && KEY_HEADERS.contains(&k.trim().to_ascii_lowercase().as_str())
        {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    if let Some((code, reason)) = status {
        return HttpResult::Status { code, reason, headers };
    }
    let text = probe.text.to_ascii_lowercase();
    let reason = if text.contains("connection refused") {
        "The connection was refused."
    } else if text.contains("timed out") || probe.rc.is_some_and(|rc| rc == 124 || rc == 143) {
        "The server didn't answer in time."
    } else if text.contains("reset by peer") || text.contains("error getting response") {
        "The server closed the connection without an HTTP answer."
    } else if text.contains("tls") || text.contains("ssl") {
        "The TLS handshake failed."
    } else {
        "No HTTP answer came back."
    };
    HttpResult::NoResponse(reason.into())
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Pending,
    Running,
    Pass,
    Warn,
    Fail,
    Skipped,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepId {
    Probe,
    Resolve,
    Network,
    Listen,
    Connect,
    Http,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Evidence {
    pub command: String,
    pub output: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: StepId,
    pub title: String,
    pub status: StepStatus,
    /// One line: what was found.
    pub summary: String,
    /// What it means, in plain words.
    pub explanation: Option<String>,
    pub evidence: Vec<Evidence>,
    /// Measured inside the container, to 10 ms.
    pub elapsed_ms: Option<u64>,
}

impl Step {
    pub fn pending(id: StepId, title: impl Into<String>) -> Self {
        Step { id, title: title.into(), status: StepStatus::Pending, summary: String::new(), explanation: None, evidence: Vec::new(), elapsed_ms: None }
    }

    pub fn skip(&mut self, why: impl Into<String>) {
        self.status = StepStatus::Skipped;
        self.summary = why.into();
    }

    pub fn set(&mut self, status: StepStatus, summary: impl Into<String>, explanation: Option<String>) {
        self.status = status;
        self.summary = summary.into();
        self.explanation = explanation;
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: StepStatus,
    pub summary: String,
    pub fix: Option<String>,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Resolution {
    /// The target is an IP address; nothing to look up.
    Literal,
    Localhost,
    Found(Vec<String>),
    NotFound(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sharing {
    /// The target isn't a container; `true` when the source can only reach internal networks.
    External { internal_only: bool },
    Shared(Vec<String>),
    /// They share only networks without container DNS.
    NoDns(Vec<String>),
    NotShared { join: Vec<String> },
}

/// Everything a verdict is decided from.
#[derive(Debug, Clone)]
pub struct Outcomes {
    pub kind: EngineKind,
    pub source: String,
    pub target: String,
    pub host: String,
    pub port: Option<u16>,
    pub url: bool,
    /// The trace went over UDP: a DNS query on port 53, or only a listen check elsewhere.
    pub udp: bool,
    /// What the DNS server said, for UDP traces that queried one.
    pub dns_answer: Option<String>,
    pub target_running: Option<bool>,
    pub resolution: Resolution,
    pub sharing: Sharing,
    pub listening: Listening,
    pub connection: Connection,
    pub http: HttpResult,
    /// For `localhost:<published port>`: the container that port leads to, and its own port.
    pub published_by: Option<(String, u16)>,
    /// How to join the network the target is on.
    pub join_snippet: Option<String>,
}

fn ports_text(ports: &[u16]) -> String {
    ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
}

fn fail(summary: String, fix: impl Into<String>, snippet: Option<String>) -> Verdict {
    Verdict { status: StepStatus::Fail, summary, fix: Some(fix.into()), snippet }
}

/// One sentence and a concrete fix, from the first thing that went wrong.
pub fn verdict(o: &Outcomes) -> Verdict {
    let (source, target) = (o.source.as_str(), o.target.as_str());
    let port = o.port.map(|p| p.to_string()).unwrap_or_else(|| "?".into());
    if o.resolution == Resolution::Localhost && o.connection != Connection::Open {
        return fail(
            format!("{} inside {source} means {source} itself, not your PC or another container.", o.host),
            match &o.published_by {
                Some((name, p)) => format!("Use {name}:{p} instead. localhost:{port} on Windows leads to {name}, but only from outside the engine."),
                None => "Use the other container's name instead, like db:5432.".to_string(),
            },
            None,
        );
    }
    if o.target_running == Some(false) {
        return fail(format!("{target} isn't running, so nothing can reach it."), format!("Start {target}, then trace again."), None);
    }
    match &o.sharing {
        Sharing::NotShared { join } => {
            return fail(
                format!("{source} and {target} aren't on a shared network, so {source} can't reach it."),
                match join.first() {
                    Some(n) => format!("Connect {source} to {n}."),
                    None => format!("Put {source} and {target} on the same network."),
                },
                o.join_snippet.clone(),
            );
        }
        Sharing::NoDns(networks) if matches!(o.resolution, Resolution::NotFound(_)) => {
            let cli = cli_name(o.kind);
            return fail(
                format!("{source} and {target} share only {}, where containers can't find each other by name.", networks.join(", ")),
                "Put both on a network you create; containers there can find each other by name.",
                Some(format!("{cli} network create app-net\n{cli} network connect app-net {source}\n{cli} network connect app-net {target}")),
            );
        }
        Sharing::External { internal_only: true } => {
            return fail(
                format!("{source} is only on internal networks, which have no route to {}.", o.host),
                format!("Connect {source} to a network that isn't internal as well."),
                None,
            );
        }
        _ => {}
    }
    if let Resolution::NotFound(why) = &o.resolution {
        return fail(
            format!("{} doesn't resolve from {source}. {why}", o.host),
            if o.host.contains('.') {
                "Check the spelling, and that the name exists in DNS.".to_string()
            } else {
                "Check the name: containers answer to their name, their Compose service name and their aliases.".to_string()
            },
            None,
        );
    }
    let Some(p) = o.port else {
        return Verdict {
            status: StepStatus::Warn,
            summary: format!("{} resolves, but Quayside couldn't tell which port to try.", o.host),
            fix: Some(match &o.listening {
                Listening::Nothing(others) if !others.is_empty() => format!("Trace again with one of the ports {target} listens on: {}.", ports_text(others)),
                _ => "Trace again with a port, like host:8080.".into(),
            }),
            snippet: None,
        };
    };
    match &o.listening {
        Listening::Loopback(address) => {
            return fail(
                format!("{target} listens on {address}:{p} only, so connections from other containers are refused."),
                "Make the server listen on all addresses (0.0.0.0). Most frameworks take a host setting, like --host 0.0.0.0.",
                None,
            );
        }
        Listening::Nothing(others) => {
            let what = if o.udp { "UDP port" } else { "port" };
            return fail(
                format!("Nothing in {target} listens on {what} {p}."),
                if others.is_empty() {
                    format!("Check that the app in {target} started; its logs usually say which port it uses.")
                } else {
                    format!("{target} listens on {}. Use {} instead, or change the app's port.", ports_text(others), others[0])
                },
                None,
            );
        }
        _ => {}
    }
    if o.udp {
        return udp_verdict(o, p);
    }
    match &o.connection {
        Connection::Refused => {
            return fail(format!("{target} refused the connection on port {p}."), format!("Check that the server in {target} is up and listening on {p}."), None);
        }
        Connection::TimedOut => {
            return fail(
                format!("The connection to {}:{p} timed out.", o.host),
                "Something is dropping the traffic: a firewall, or a network without a route there.",
                None,
            );
        }
        Connection::Error(e) => return fail(format!("Quayside couldn't connect to {}:{p}. {e}", o.host), "Check the address and try again.", None),
        Connection::NotTried => {
            return Verdict { status: StepStatus::Warn, summary: "Quayside couldn't try a connection.".into(), fix: Some("Check the steps above for what stopped it.".into()), snippet: None };
        }
        Connection::Open => {}
    }
    match &o.http {
        HttpResult::Status { code, reason, .. } if *code >= 500 => Verdict {
            status: StepStatus::Warn,
            summary: format!("{source} reaches {target} on port {p}, but the server answered {code} {reason}."),
            fix: Some(format!("The network is fine; the request failed inside {target}. Check its logs.")),
            snippet: None,
        },
        HttpResult::Status { code, reason, .. } => Verdict {
            status: StepStatus::Pass,
            summary: format!("{source} can reach {target} on port {p}; it answered {code} {reason}."),
            fix: None,
            snippet: None,
        },
        HttpResult::NoResponse(why) if o.url => fail(
            format!("{source} connects to {target} on port {p}, but gets no HTTP answer. {why}"),
            "Check that the port serves HTTP, and the scheme (http or https).",
            None,
        ),
        _ => Verdict { status: StepStatus::Pass, summary: format!("{source} can reach {target} on port {p}."), fix: None, snippet: None },
    }
}

/// UDP has no handshake: a DNS query proves reachability on port 53; elsewhere only the listen
/// check says anything.
fn udp_verdict(o: &Outcomes, p: u16) -> Verdict {
    let (source, target) = (o.source.as_str(), o.target.as_str());
    match &o.connection {
        Connection::Open => Verdict {
            status: StepStatus::Pass,
            summary: format!(
                "{source} can reach {target} on UDP port {p}; its DNS server answered{}.",
                o.dns_answer.as_deref().map(|a| format!(" ({a})")).unwrap_or_default()
            ),
            fix: None,
            snippet: None,
        },
        Connection::Refused => fail(
            format!("Nothing in {target} answers on UDP port {p}: the query was turned away."),
            format!("Check that the DNS server in {target} is running and listening on UDP port {p}."),
            None,
        ),
        Connection::TimedOut => fail(
            format!("{}:{p} didn't answer a DNS query over UDP.", o.host),
            format!("Check that the DNS server is up and accepts queries from {source}. A firewall or a missing route may also be dropping UDP."),
            None,
        ),
        Connection::Error(e) => fail(format!("Quayside couldn't query {}:{p} over UDP. {e}", o.host), "Check the address and try again.", None),
        Connection::NotTried => Verdict {
            status: StepStatus::Warn,
            summary: match o.listening {
                Listening::All | Listening::Specific(_) => format!("{target} listens on UDP port {p}, and {source} can find it. UDP has no handshake, so Quayside can't test it further."),
                _ => format!("UDP has no handshake, so Quayside can't test port {p} on {} without speaking the app's protocol.", o.host),
            },
            fix: Some("Test it with the app's own client. For a DNS server, trace port 53.".into()),
            snippet: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_names_ports_and_urls() {
        assert_eq!(parse_target("db").unwrap(), TargetSpec { host: "db".into(), port: None, url: None, https: false, udp: None });
        assert_eq!(parse_target("db:5432").unwrap().port, Some(5432));
        let dns = parse_target("dns:53/UDP").unwrap();
        assert_eq!((dns.host.as_str(), dns.port, dns.udp), ("dns", Some(53), Some(true)));
        assert_eq!(parse_target("db:5432/tcp").unwrap().udp, Some(false));
        assert_eq!(parse_target("http://web/udp").unwrap().udp, None, "a URL path isn't a protocol");
        assert_eq!(parse_target("[::1]:8080").unwrap().host, "::1");
        let url = parse_target("HTTPS://api.example.com/health?x=1").unwrap();
        assert_eq!((url.host.as_str(), url.port, url.https), ("api.example.com", Some(443), true));
        assert_eq!(url.url.as_deref(), Some("HTTPS://api.example.com/health?x=1"));
        assert_eq!(parse_target("http://web:8081/").unwrap().port, Some(8081));
        for bad in ["-oProxyCommand", "db:99999", "db:0", "ftp://x", "http://u:p@db/", "db/path", "a b", "http://-x/"] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn helper_arguments_are_the_same_on_every_engine_and_validated() {
        for kind in [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman] {
            let args = helper_args(kind, "quayside-helper-ab12", "df64d501cae3", "busybox:1.37").unwrap();
            assert_eq!(
                args,
                [
                    "run", "--detach", "--rm", "--name", "quayside-helper-ab12", "--label", HELPER_LABEL, "--network", "container:df64d501cae3", "busybox:1.37", "sleep",
                    "120"
                ]
            );
            assert_eq!(listen_args(kind, "quayside-helper-cd34", "db", "busybox:1.37", false).unwrap()[7..], ["container:db", "busybox:1.37", "netstat", "-tln"]);
            assert_eq!(listen_args(kind, "quayside-helper-cd34", "dns", "busybox:1.37", true).unwrap()[10], "-uln");
        }
        assert!(helper_args(EngineKind::Wslc, "quayside-helper-1", "--privileged", "busybox").is_err());
        assert!(helper_args(EngineKind::Wslc, "quayside-helper-1", "a;b", "busybox").is_err());
        assert!(helper_args(EngineKind::Wslc, "my-container", "web", "busybox").is_err(), "only helper names");
        assert!(helper_args(EngineKind::Wslc, "quayside-helper-1", "web", "--rm").is_err());
        let exec = probe_args("quayside-helper-1", "echo \"$1\"", &["db", "5432"]).unwrap();
        assert_eq!(exec[..2], ["exec", "quayside-helper-1"]);
        assert_eq!(exec[5..], ["sh", "db", "5432"]);
        assert!(probe_args("quayside-helper-1", "x", &["-e"]).is_err(), "arguments can't become flags");
        assert_eq!(remove_args(EngineKind::Wslc, "quayside-helper-1").unwrap()[0], "remove");
        assert_eq!(remove_args(EngineKind::Podman, "quayside-helper-1").unwrap()[0], "rm");
        assert_eq!(reproduce(EngineKind::Docker, "api", "busybox:1.37", "nc -z db 5432"), "docker run --rm --network container:api busybox:1.37 nc -z db 5432");
    }

    #[test]
    fn scripts_take_values_only_as_arguments() {
        for script in [resolve_script(), connect_script(), http_script(), dns_query_script()] {
            assert!(script.contains("\"$1"), "{script}");
            assert!(script.ends_with("echo \"@@ rc=$rc cs=$((b - a))\""));
        }
        assert!(resolve_script().contains("awk '/^nameserver/{print $2; exit}'"));
    }

    /// Captured from `nslookup db. 127.0.0.11` in storefront-api-1's namespace on WSL Containers 3.1.0.
    const NSLOOKUP: &str = "@@ nameserver=127.0.0.11\nServer:\t\t127.0.0.11\nAddress:\t127.0.0.11:53\n\nNon-authoritative answer:\nName:\tdb\nAddress: 172.21.0.2\n\nNon-authoritative answer:\n\n@@ rc=0 cs=1\n";

    #[test]
    fn lookups_read_answers_and_misses() {
        let probe = parse_probe(NSLOOKUP);
        assert_eq!(probe.elapsed_ms, Some(10));
        let lookup = parse_lookup(&probe);
        assert_eq!(lookup.nameserver.as_deref(), Some("127.0.0.11"));
        assert_eq!(lookup.addresses, ["172.21.0.2"]);
        assert!(!probe.text.contains("@@"));

        // A name that doesn't exist: WSL Containers answers with no records and exit code 0.
        let miss = parse_lookup(&parse_probe("@@ nameserver=127.0.0.11\nServer:\t\t127.0.0.11\nAddress:\t127.0.0.11:53\n\nNon-authoritative answer:\n\n@@ rc=0 cs=0\n"));
        assert!(miss.addresses.is_empty());
        let nx = parse_lookup(&parse_probe("Server: 10.89.0.1\nAddress: 10.89.0.1:53\n\n** server can't find nope.: NXDOMAIN\n@@ rc=1 cs=2"));
        assert_eq!(nx.error.as_deref(), Some("The name doesn't exist."));
        let old = parse_lookup(&parse_probe("Server:    10.0.0.1\nAddress 1: 10.0.0.1\n\nName:      db\nAddress 1: 10.0.0.5 db.shop\n@@ rc=0 cs=0"));
        assert_eq!(old.addresses, ["10.0.0.5"]);
        let hosts = parse_lookup(&parse_probe("@@ nameserver=none\n@@ hosts=10.1.2.3\n@@ rc=124 cs=800"));
        assert_eq!(hosts.hosts_file, ["10.1.2.3"]);
        assert_eq!(hosts.error.as_deref(), Some("The DNS server didn't answer."));
    }

    /// From `netstat -tln` in two namespaces on WSL Containers 3.1.0.
    const NETSTAT_ALL: &str = "Active Internet connections (only servers)\nProto Recv-Q Send-Q Local Address           Foreign Address         State       \ntcp        0      0 127.0.0.11:45191        0.0.0.0:*               LISTEN      \ntcp        0      0 :::8080                 :::*                    LISTEN      \n";
    const NETSTAT_LOCAL: &str = "Active Internet connections (only servers)\nProto Recv-Q Send-Q Local Address           Foreign Address         State       \ntcp        0      0 127.0.0.1:9000          0.0.0.0:*               LISTEN      \ntcp        0      0 127.0.0.11:36353        0.0.0.0:*               LISTEN      \n";

    #[test]
    fn listeners_tell_all_addresses_from_loopback() {
        let all = parse_listeners(NETSTAT_ALL, false);
        assert_eq!(all, [Listener { address: "::".into(), port: 8080 }]);
        assert_eq!(listening_on(&all, 8080), Listening::All);
        assert_eq!(listening_on(&all, 80), Listening::Nothing(vec![8080]));
        let local = parse_listeners(NETSTAT_LOCAL, false);
        assert_eq!(listening_on(&local, 9000), Listening::Loopback("127.0.0.1".into()));
        assert_eq!(listening_on(&parse_listeners("tcp 0 0 172.22.0.3:80 0.0.0.0:* LISTEN", false), 80), Listening::Specific("172.22.0.3".into()));
        assert_eq!(listening_on(&[], 80), Listening::Nothing(vec![]));
    }

    /// `netstat -uln` in a CoreDNS container's namespace: UDP sockets have no state column.
    const NETSTAT_UDP: &str = "Active Internet connections (only servers)\nProto Recv-Q Send-Q Local Address           Foreign Address         State       \nudp        0      0 127.0.0.11:51023        0.0.0.0:*                           \nudp        0      0 :::53                   :::*                                \n";

    #[test]
    fn udp_listeners_have_no_state() {
        let udp = parse_listeners(NETSTAT_UDP, true);
        assert_eq!(udp, [Listener { address: "::".into(), port: 53 }]);
        assert!(parse_listeners(NETSTAT_UDP, false).is_empty());
        assert!(parse_listeners(NETSTAT_ALL, true).is_empty());
    }

    #[test]
    fn dns_queries_tell_answers_from_silence() {
        let ok = parse_dns_answer(&parse_probe("Server:\t\t172.21.0.5\nAddress:\t172.21.0.5:53\n\nNon-authoritative answer:\nName:\texample.com\nAddress: 93.184.215.14\n\n@@ rc=0 cs=2"));
        assert_eq!(ok, DnsAnswer { connection: Connection::Open, answer: Some("93.184.215.14".into()) });
        let refused = parse_dns_answer(&parse_probe("Server:\t\t172.21.0.5\nAddress:\t172.21.0.5:53\n\n** server can't find example.com: REFUSED\n\n@@ rc=1 cs=1"));
        assert_eq!(refused, DnsAnswer { connection: Connection::Open, answer: Some("REFUSED".into()) }, "any reply proves the server is reachable");
        let closed = parse_dns_answer(&parse_probe("nslookup: read: Connection refused\nnslookup: read: Connection refused\n;; connection timed out; no servers could be reached\n\n@@ rc=1 cs=300"));
        assert_eq!(closed.connection, Connection::Refused);
        let silent = parse_dns_answer(&parse_probe(";; connection timed out; no servers could be reached\n\n@@ rc=1 cs=300"));
        assert_eq!(silent.connection, Connection::TimedOut);
        assert!(is_dns_image("coredns/coredns:1.12.0") && is_dns_image("pihole/pihole:latest") && !is_dns_image("nginx:alpine"));
    }

    #[test]
    fn connections_tell_refused_from_timed_out() {
        assert_eq!(parse_connect(&parse_probe("@@ rc=0 cs=0"), 4), Connection::Open);
        assert_eq!(parse_connect(&parse_probe("@@ rc=1 cs=1"), 4), Connection::Refused);
        assert_eq!(parse_connect(&parse_probe("@@ rc=1 cs=400"), 4), Connection::TimedOut);
        assert_eq!(parse_connect(&parse_probe("nc: bad address 'x'\n@@ rc=1 cs=0"), 4), Connection::Error("The address didn't resolve.".into()));
    }

    #[test]
    fn http_reads_status_headers_and_failures() {
        let ok = "Connecting to web (172.22.0.3:80)\n  HTTP/1.1 200 OK\n  Server: nginx/1.29.8\n  Date: Fri, 18 Dec 2026 23:11:54 GMT\n  Content-Type: text/html\n  Content-Length: 896\n  \nremote file exists\n@@ rc=0 cs=1";
        match parse_http(&parse_probe(ok)) {
            HttpResult::Status { code, reason, headers } => {
                assert_eq!((code, reason.as_str()), (200, "OK"));
                assert_eq!(headers, [("Server".to_string(), "nginx/1.29.8".to_string()), ("Content-Type".into(), "text/html".into()), ("Content-Length".into(), "896".into())]);
            }
            other => panic!("{other:?}"),
        }
        let missing = "  HTTP/1.1 404 Not Found\nwget: server returned error: HTTP/1.1 404 Not Found\n@@ rc=1 cs=0";
        assert!(matches!(parse_http(&parse_probe(missing)), HttpResult::Status { code: 404, .. }));
        let refused = "wget: can't connect to remote host (172.23.0.2): Connection refused\n@@ rc=1 cs=0";
        assert_eq!(parse_http(&parse_probe(refused)), HttpResult::NoResponse("The connection was refused.".into()));
    }

    fn outcomes() -> Outcomes {
        Outcomes {
            kind: EngineKind::Wslc,
            source: "api".into(),
            target: "db".into(),
            host: "db".into(),
            port: Some(5432),
            url: false,
            udp: false,
            dns_answer: None,
            target_running: Some(true),
            resolution: Resolution::Found(vec!["172.21.0.2".into()]),
            sharing: Sharing::Shared(vec!["storefront_backend".into()]),
            listening: Listening::All,
            connection: Connection::Open,
            http: HttpResult::NotTried,
            published_by: None,
            join_snippet: None,
        }
    }

    #[test]
    fn verdicts_pass_and_name_the_first_problem() {
        let ok = verdict(&outcomes());
        assert_eq!(ok.status, StepStatus::Pass);
        assert_eq!(ok.summary, "api can reach db on port 5432.");

        let o = Outcomes { sharing: Sharing::NotShared { join: vec!["storefront_backend".into()] }, resolution: Resolution::NotFound(String::new()), join_snippet: Some("x".into()), ..outcomes() };
        let v = verdict(&o);
        assert_eq!(v.status, StepStatus::Fail);
        assert_eq!(v.fix.as_deref(), Some("Connect api to storefront_backend."));
        assert_eq!(v.snippet.as_deref(), Some("x"));

        let v = verdict(&Outcomes { listening: Listening::Loopback("127.0.0.1".into()), connection: Connection::Refused, ..outcomes() });
        assert!(v.summary.contains("127.0.0.1:5432 only"));

        let v = verdict(&Outcomes { listening: Listening::Nothing(vec![5433]), connection: Connection::Refused, ..outcomes() });
        assert_eq!(v.fix.as_deref(), Some("db listens on 5433. Use 5433 instead, or change the app's port."));

        let v = verdict(&Outcomes { resolution: Resolution::Localhost, host: "localhost".into(), connection: Connection::Refused, published_by: Some(("api".into(), 8080)), ..outcomes() });
        assert!(v.summary.starts_with("localhost inside api means api itself"));
        assert!(v.fix.unwrap().starts_with("Use api:8080 instead."));

        let v = verdict(&Outcomes { target_running: Some(false), ..outcomes() });
        assert_eq!(v.fix.as_deref(), Some("Start db, then trace again."));

        let v = verdict(&Outcomes { sharing: Sharing::NoDns(vec!["bridge".into()]), resolution: Resolution::NotFound(String::new()), ..outcomes() });
        assert!(v.snippet.unwrap().starts_with("wslc network create app-net"));

        assert_eq!(verdict(&Outcomes { connection: Connection::TimedOut, ..outcomes() }).status, StepStatus::Fail);
        let v = verdict(&Outcomes { sharing: Sharing::External { internal_only: true }, ..outcomes() });
        assert!(v.summary.contains("internal networks"));
    }

    #[test]
    fn verdicts_read_http_answers() {
        let http = |code: u16| HttpResult::Status { code, reason: "X".into(), headers: vec![] };
        assert_eq!(verdict(&Outcomes { http: http(200), ..outcomes() }).status, StepStatus::Pass);
        assert_eq!(verdict(&Outcomes { http: http(404), ..outcomes() }).status, StepStatus::Pass);
        assert_eq!(verdict(&Outcomes { http: http(502), ..outcomes() }).status, StepStatus::Warn);
        assert_eq!(verdict(&Outcomes { http: HttpResult::NoResponse("x".into()), url: true, ..outcomes() }).status, StepStatus::Fail);
        assert_eq!(verdict(&Outcomes { http: HttpResult::NoResponse("x".into()), url: false, ..outcomes() }).status, StepStatus::Pass);
        assert_eq!(verdict(&Outcomes { port: None, ..outcomes() }).status, StepStatus::Warn);
    }

    #[test]
    fn udp_verdicts_read_dns_answers() {
        let dns = || Outcomes { target: "dns".into(), host: "dns".into(), port: Some(53), udp: true, ..outcomes() };
        let ok = verdict(&Outcomes { dns_answer: Some("NXDOMAIN".into()), ..dns() });
        assert_eq!((ok.status, ok.summary.as_str()), (StepStatus::Pass, "api can reach dns on UDP port 53; its DNS server answered (NXDOMAIN)."));
        assert_eq!(verdict(&Outcomes { connection: Connection::TimedOut, ..dns() }).status, StepStatus::Fail);
        assert!(verdict(&Outcomes { connection: Connection::Refused, ..dns() }).summary.contains("turned away"));
        let other = verdict(&Outcomes { port: Some(5000), connection: Connection::NotTried, ..dns() });
        assert_eq!(other.status, StepStatus::Warn);
        assert!(other.summary.starts_with("dns listens on UDP port 5000"));
        assert_eq!(verdict(&Outcomes { listening: Listening::Nothing(vec![]), connection: Connection::NotTried, ..dns() }).summary, "Nothing in dns listens on UDP port 53.");
    }
}
