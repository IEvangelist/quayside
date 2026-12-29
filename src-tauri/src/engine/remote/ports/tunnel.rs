//! One forward's `ssh`: the arguments that carry a loopback port here to a port on the engine's
//! host, and what ssh prints about it, read line by line as it goes: when each listener opens, why
//! ssh stopped, and what each connection through the forward found on the host.
//!
//! ssh runs with `-v`, because its plain output says nothing when a forward works: the debug
//! lines name each listener as it opens and each connection as it ends. A connection the host
//! turns down is a plain line (`channel 3: open failed: administratively prohibited`).

use std::{
    collections::{HashSet, VecDeque},
    net::IpAddr,
    time::Duration,
};

use super::super::ssh::{self, Failure, Target};
use crate::engine::cli;

/// The most lines kept to explain why ssh stopped.
const KEEP_LINES: usize = 40;

/// Where the host's side of a forward connects, from the host's own point of view: its loopback
/// for a port published on every address or on loopback, else the one address it's published on.
/// None for an address that isn't one.
pub fn remote_address(host_ip: Option<&str>, port: u16) -> Option<String> {
    let ip = host_ip.map(|ip| ip.trim().trim_matches(['[', ']'])).filter(|ip| !ip.is_empty());
    match ip {
        None | Some("0.0.0.0" | "*") => Some(format!("127.0.0.1:{port}")),
        Some("::") => Some(format!("[::1]:{port}")),
        Some(ip) => match ip.parse::<IpAddr>().ok()? {
            IpAddr::V4(v4) => Some(format!("{v4}:{port}")),
            IpAddr::V6(v6) => Some(format!("[{v6}]:{port}")),
        },
    }
}

/// The arguments for one forward: `127.0.0.1:<local>` here, and `[::1]:<local>` when this
/// computer has IPv6's loopback, to `remote` on the host. Nothing listens on any other address.
///
/// With `session`, the connection also runs `cat` on the host, reading a stdin Quayside keeps open
/// and never writes to, so it exits on the host when the connection ends. OpenSSH clients before
/// 10.1 turn off Nagle's algorithm only once a session opens; without one, each exchange through
/// the forward waits for a delayed ACK (31.6 ms against 1.3 ms a round trip, measured with
/// Windows' OpenSSH 9.5). Without `session` it's `-N`, for an account that can't run commands.
pub fn args(target: &Target, local: u16, ipv6: bool, remote: &str, session: bool) -> Vec<String> {
    let mut args = target.forward_options();
    if !session {
        args.push("-N".into());
    }
    args.extend(["-T".into(), "-L".into(), format!("127.0.0.1:{local}:{remote}")]);
    if ipv6 {
        args.extend(["-L".into(), format!("[::1]:{local}:{remote}")]);
    }
    args.extend(["--".into(), target.destination()]);
    if session {
        args.push("cat".into());
    }
    args
}

/// The forwards `~/.ssh/config` opens for the host on every connection (`LocalForward`,
/// `RemoteForward`, `DynamicForward`), from what `ssh -G` prints. A forward's own connection
/// would open them too, and a second forward would fail on them, so none starts while there are.
pub fn config_forwards(printed: &str) -> Vec<String> {
    printed
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once(' ')?;
            let shown = match key.to_ascii_lowercase().as_str() {
                "localforward" => "LocalForward",
                "remoteforward" => "RemoteForward",
                "dynamicforward" => "DynamicForward",
                _ => return None,
            };
            Some(format!("{shown} {}", value.trim()))
        })
        .collect()
}

/// Asks `ssh -G` what `~/.ssh/config` says for the host, with the forward's own options, and
/// returns the forwards it opens.
pub async fn read_config_forwards(target: &Target) -> Result<Vec<String>, String> {
    let mut args = target.forward_options();
    args.retain(|a| a != "-v");
    args.extend(["-G".into(), "--".into(), target.destination()]);
    let out = cli::capture(&target.ssh, &args, Duration::from_secs(10)).await.map_err(|e| e.to_string())?;
    if !out.success {
        let said = cli::meaningful_lines(&out.stderr).first().map(|l| l.to_string()).unwrap_or_else(|| "ssh -G stopped without saying why.".into());
        return Err(said);
    }
    Ok(config_forwards(&out.stdout))
}

/// Why a listener couldn't open here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindWhy {
    /// Another program has the port.
    InUse,
    /// The address isn't on this computer: no IPv6, say.
    Unavailable,
    /// The system keeps the port from programs: Windows reserved it, or it's below 1024 on Linux.
    Denied,
    Other,
}

/// What a line of ssh's output means for the forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Signed in, and every listener is open. `ipv6` says whether `[::1]` is one of them.
    Ready {
        ipv6: bool,
    },
    /// The host turned a connection through the forward down: AllowTcpForwarding is off, or the
    /// key may not forward ports.
    Prohibited,
    /// Nothing listens on the host's port: the host refused the connection.
    NothingListens,
    /// The host couldn't reach the port for another reason, in ssh's words.
    Unreachable(String),
    /// A connection through the forward reached the host's port and has ended.
    Answered,
}

/// How a forward's `ssh` ended, from what it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// A listener couldn't open: the port is taken or reserved here.
    PortTaken(BindWhy),
    /// `[::1]` isn't on this computer after all.
    NoIpv6,
    /// It can't work until something changes: the host key, the sign-in, the SSH config.
    Failed(Failure),
    /// It stopped before listening, with ssh's last words.
    Said(String),
    /// The connection went, or never came; worth trying again. With the reason when ssh gave one.
    Dropped(Option<Failure>),
    /// The session's command ended on the host, taking the connection with it: the account can't
    /// run one, so the forward goes on without.
    SessionEnded,
}

/// Reads a forward's ssh output as it comes.
#[derive(Debug)]
pub struct Reader {
    local: u16,
    want_ipv6: bool,
    listening: Vec<String>,
    ready: bool,
    binds: Vec<(Option<String>, BindWhy)>,
    failed_channels: HashSet<u32>,
    /// The session's command ended on the host.
    session_ended: bool,
    /// The lines that weren't debug output or about one connection, newest last.
    said: VecDeque<String>,
}

fn strip_debug(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("debug")?;
    let (level, rest) = rest.split_once(':')?;
    level.chars().all(|c| c.is_ascii_digit()).then(|| rest.trim_start())
}

/// `channel 3: …` → 3.
fn channel_number(line: &str) -> Option<u32> {
    line.trim().strip_prefix("channel ")?.split(':').next()?.trim().parse().ok()
}

fn bind_why(text: &str) -> BindWhy {
    let lower = text.to_ascii_lowercase();
    if lower.contains("already in use") {
        BindWhy::InUse
    } else if lower.contains("cannot assign requested address") || lower.contains("not available") || lower.contains("not supported") {
        BindWhy::Unavailable
    } else if lower.contains("permission denied") || lower.contains("access is denied") || lower.contains("forbidden by its access permissions") {
        BindWhy::Denied
    } else {
        BindWhy::Other
    }
}

impl Reader {
    pub fn new(local: u16, want_ipv6: bool) -> Self {
        Reader {
            local,
            want_ipv6,
            listening: Vec::new(),
            ready: false,
            binds: Vec::new(),
            failed_channels: HashSet::new(),
            session_ended: false,
            said: VecDeque::new(),
        }
    }

    fn ready_now(&mut self) -> Step {
        if self.ready || !self.listening.iter().any(|a| a == "127.0.0.1") {
            return Step::Nothing;
        }
        self.ready = true;
        Step::Ready { ipv6: self.listening.iter().any(|a| a == "::1") }
    }

    pub fn read(&mut self, raw: &str) -> Step {
        let line = raw.trim();
        if line.is_empty() {
            return Step::Nothing;
        }
        if let Some(debug) = strip_debug(line) {
            return self.read_debug(debug);
        }
        // `bind [127.0.0.1]:8080: Address already in use`, or `bind: Address already in use`
        // from older clients, printed plainly for the last address ssh tries.
        if let Some(rest) = line.strip_prefix("bind") {
            let address = rest.trim_start().strip_prefix('[').and_then(|r| r.split_once(']')).map(|(a, _)| a.to_string());
            self.binds.push((address, bind_why(rest)));
        }
        if let Some(channel) = channel_number(line)
            && let Some((_, why)) = line.split_once("open failed:")
        {
            let why = why.trim();
            let lower = why.to_ascii_lowercase();
            if lower.contains("administratively prohibited") {
                return Step::Prohibited;
            }
            self.failed_channels.insert(channel);
            if lower.contains("connection refused") {
                return Step::NothingListens;
            }
            let reason = why.strip_prefix("connect failed:").map(str::trim).unwrap_or(why);
            return Step::Unreachable(reason.chars().filter(|c| !c.is_control()).take(200).collect());
        }
        // ssh's version, which -v prints first, and the sign-in it made say nothing about a failure.
        if line.starts_with("OpenSSH") || line.starts_with("Authenticated to ") {
            return Step::Nothing;
        }
        if self.said.len() == KEEP_LINES {
            self.said.pop_front();
        }
        self.said.push_back(line.chars().filter(|c| !c.is_control()).take(400).collect());
        Step::Nothing
    }

    fn read_debug(&mut self, line: &str) -> Step {
        // `Local forwarding listening on 127.0.0.1 port 8080.`
        if let Some(rest) = line.strip_prefix("Local forwarding listening on ")
            && let Some((address, port)) = rest.rsplit_once(" port ")
            && port.trim_end_matches('.').trim().parse::<u16>() == Ok(self.local)
        {
            let address = address.trim().trim_matches(['[', ']']).to_string();
            if !self.listening.contains(&address) {
                self.listening.push(address);
            }
            let all = self.listening.iter().any(|a| a == "127.0.0.1") && (!self.want_ipv6 || self.listening.iter().any(|a| a == "::1"));
            return if all { self.ready_now() } else { Step::Nothing };
        }
        // Every listener that will open has, by the time the session starts.
        if line.starts_with("Entering interactive session") {
            return self.ready_now();
        }
        // client_input_channel_req: channel 2 rtype exit-status reply 0: the command ended.
        if line.contains("rtype exit-status") || line.contains("rtype exit-signal") {
            self.session_ended = true;
            return Step::Nothing;
        }
        // A bind that failed for an address other than the last is a debug line in some clients.
        if let Some(rest) = line.strip_prefix("bind [") {
            let address = rest.split_once(']').map(|(a, _)| a.to_string());
            self.binds.push((address, bind_why(rest)));
            return Step::Nothing;
        }
        // `channel 3: free: direct-tcpip: listening port 8080 for 127.0.0.1 port 8080, connect
        // from 127.0.0.1 port 51234 to 127.0.0.1 port 8080, nchannels 4`: a connection through the
        // forward ended.
        if line.contains(": free: ")
            && line.contains("connect from ")
            && let Some(channel) = channel_number(line)
        {
            return if self.failed_channels.remove(&channel) { Step::Nothing } else { Step::Answered };
        }
        Step::Nothing
    }

    /// Whether every listener opened.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// How it ended, once ssh has stopped.
    pub fn ended(&self) -> End {
        if !self.ready {
            if self.binds.iter().any(|(address, why)| address.as_deref() == Some("::1") && *why == BindWhy::Unavailable) {
                return End::NoIpv6;
            }
            let worst = self.binds.iter().map(|(_, why)| *why).find(|why| matches!(why, BindWhy::InUse | BindWhy::Denied));
            if let Some(why) = worst.or_else(|| self.binds.first().map(|(_, why)| *why)) {
                return End::PortTaken(why);
            }
        }
        let said: Vec<&str> = self.said.iter().map(String::as_str).collect();
        let said = said.join("\n");
        match ssh::explain(&said) {
            Some(
                failure @ (Failure::HostKeyUnknown | Failure::HostKeyChanged { .. } | Failure::Denied { .. } | Failure::BadConfig(_) | Failure::KeyUnusable(_)),
            ) => End::Failed(failure),
            Some(failure) => End::Dropped(Some(failure)),
            None if self.session_ended => End::SessionEnded,
            None if self.ready => End::Dropped(None),
            None => match cli::meaningful_lines(&said).last() {
                Some(line) => End::Said(line.to_string()),
                None => End::Dropped(None),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn target() -> Target {
        Target {
            ssh: PathBuf::from("ssh"),
            host: "build-box".into(),
            user: Some("dev".into()),
            port: Some(2222),
            key: Some(PathBuf::from("/keys/id_build")),
            known_hosts: vec![PathBuf::from("/data/remote/known_hosts"), PathBuf::from("~/.ssh/known_hosts")],
            control: Some(PathBuf::from("/tmp/quayside-501")),
        }
    }

    fn option<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
        args.windows(2).filter(|w| w[0] == "-o" && w[1].starts_with(&format!("{name}="))).map(|w| &w[1][name.len() + 1..]).collect()
    }

    #[test]
    fn a_forward_listens_on_loopback_only_with_the_engines_own_settings() {
        let args = args(&target(), 8081, true, "127.0.0.1:8080", true);
        assert_eq!(option(&args, "BatchMode"), ["yes"]);
        assert_eq!(option(&args, "StrictHostKeyChecking"), ["yes"]);
        assert_eq!(option(&args, "UserKnownHostsFile"), ["/data/remote/known_hosts ~/.ssh/known_hosts"], "Quayside's known_hosts first");
        assert_eq!(option(&args, "IdentitiesOnly"), ["yes"]);
        assert!(args.windows(2).any(|w| w == ["-i", "/keys/id_build"]));
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]));
        assert_eq!(option(&args, "ClearAllForwardings"), ["no"], "the forward's own -L stays");
        assert_eq!(option(&args, "ExitOnForwardFailure"), ["yes"]);
        assert_eq!(option(&args, "GatewayPorts"), ["no"]);
        assert_eq!(option(&args, "ControlMaster"), ["no"], "its own connection, even where connections are shared");
        assert_eq!(option(&args, "ControlPath"), ["none"]);
        assert_eq!(option(&args, "ForwardAgent"), ["no"]);
        assert_eq!(option(&args, "PermitLocalCommand"), ["no"]);
        assert!(args.contains(&"-v".to_string()) && args.contains(&"-T".to_string()));
        assert!(!args.contains(&"-N".to_string()), "a session runs beside the forward");
        let forwards: Vec<&str> = args.windows(2).filter(|w| w[0] == "-L").map(|w| w[1].as_str()).collect();
        assert_eq!(forwards, ["127.0.0.1:8081:127.0.0.1:8080", "[::1]:8081:127.0.0.1:8080"]);
        for spec in &forwards {
            assert!(spec.starts_with("127.0.0.1:") || spec.starts_with("[::1]:"), "never a wildcard, localhost or a bare port: {spec}");
        }
        let tail: Vec<&str> = args.iter().rev().take(3).map(String::as_str).collect();
        assert_eq!(tail, ["cat", "dev@build-box", "--"], "cat on the host, reading a stdin nothing writes to");
        let bare = super::args(&target(), 8080, false, "[::1]:8080", false);
        let v4: Vec<&String> = bare.windows(2).filter(|w| w[0] == "-L").map(|w| &w[1]).collect();
        assert_eq!(v4, ["127.0.0.1:8080:[::1]:8080"], "no IPv6 loopback here: one listener");
        assert!(bare.contains(&"-N".to_string()) && bare.last().map(String::as_str) == Some("dev@build-box"), "without a session: -N, and no command");
    }

    #[test]
    fn the_host_side_connects_where_the_port_was_published() {
        assert_eq!(remote_address(None, 8080).as_deref(), Some("127.0.0.1:8080"));
        assert_eq!(remote_address(Some("0.0.0.0"), 8080).as_deref(), Some("127.0.0.1:8080"));
        assert_eq!(remote_address(Some("127.0.0.1"), 5432).as_deref(), Some("127.0.0.1:5432"), "a port on the host's loopback can be forwarded");
        assert_eq!(remote_address(Some("::"), 8080).as_deref(), Some("[::1]:8080"));
        assert_eq!(remote_address(Some("[::1]"), 3000).as_deref(), Some("[::1]:3000"));
        assert_eq!(remote_address(Some("10.0.0.7"), 9000).as_deref(), Some("10.0.0.7:9000"));
        assert_eq!(remote_address(Some("not an address"), 9000), None);
        assert_eq!(remote_address(Some("127.0.0.1:22 -o ProxyCommand=x"), 9000), None, "nothing but an address reaches -L");
    }

    #[test]
    fn forwards_in_the_ssh_config_are_found() {
        let printed =
            "user dev\nhostname build-box.lan\nport 22\nlocalforward [127.0.0.1]:5432 [db]:5432\ndynamicforward [localhost]:1080\nclearallforwardings no\n";
        assert_eq!(config_forwards(printed), ["LocalForward [127.0.0.1]:5432 [db]:5432", "DynamicForward [localhost]:1080"]);
        assert!(config_forwards("user dev\nport 22\n").is_empty());
    }

    // What Windows' OpenSSH 9.5 prints with -v for a forward, trimmed.
    const OPENED: &str = "OpenSSH_for_Windows_9.5p1, LibreSSL 3.8.2\r
debug1: Reading configuration data C:\\\\Users\\\\dev/.ssh/config\r
debug1: Connecting to 127.0.0.1 [127.0.0.1] port 55022.\r
debug1: Connection established.\r
Authenticated to 127.0.0.1 ([127.0.0.1]:55022) using \"publickey\".\r
debug1: Local connections to 127.0.0.1:8081 forwarded to remote address 127.0.0.1:8080\r
debug1: Local forwarding listening on 127.0.0.1 port 8081.\r
debug1: channel 0: new port-listener [port listener] (inactive timeout: 0)\r
debug1: Local connections to [::1]:8081 forwarded to remote address 127.0.0.1:8080\r
debug1: Local forwarding listening on ::1 port 8081.\r
debug1: channel 1: new port-listener [port listener] (inactive timeout: 0)\r
debug1: Requesting no-more-sessions@openssh.com\r
debug1: Entering interactive session.\r";

    fn read_all(reader: &mut Reader, text: &str) -> Vec<Step> {
        text.lines().map(|l| reader.read(l)).filter(|s| *s != Step::Nothing).collect()
    }

    #[test]
    fn listening_is_when_every_listener_opened() {
        let mut reader = Reader::new(8081, true);
        assert_eq!(read_all(&mut reader, OPENED), [Step::Ready { ipv6: true }], "once, when both opened");
        assert!(reader.is_ready());
        let mut v4 = Reader::new(8081, false);
        let steps = read_all(&mut v4, OPENED);
        assert_eq!(steps.first(), Some(&Step::Ready { ipv6: false }));
        let mut other = Reader::new(9999, true);
        assert!(read_all(&mut other, &OPENED.replace("Entering interactive session.", "")).is_empty(), "another port's listener isn't this one");
    }

    #[test]
    fn connections_through_the_forward_say_what_they_found() {
        let mut reader = Reader::new(8081, true);
        read_all(&mut reader, OPENED);
        let refused = "debug1: Connection to port 8081 forwarding to 127.0.0.1 port 8080 requested.\r
debug1: channel 2: new direct-tcpip [direct-tcpip] (inactive timeout: 0)\r
channel 2: open failed: connect failed: Connection refused\r
debug1: channel 2: free: direct-tcpip: listening port 8081 for 127.0.0.1 port 8080, connect from 127.0.0.1 port 50912 to 127.0.0.1 port 8081, nchannels 3\r";
        assert_eq!(read_all(&mut reader, refused), [Step::NothingListens], "the failed channel's end isn't an answer");
        let answered = "debug1: channel 3: new direct-tcpip [direct-tcpip] (inactive timeout: 0)\r
debug1: channel 3: free: direct-tcpip: listening port 8081 for 127.0.0.1 port 8080, connect from 127.0.0.1 port 50913 to 127.0.0.1 port 8081, nchannels 3\r";
        assert_eq!(read_all(&mut reader, answered), [Step::Answered]);
        assert_eq!(read_all(&mut reader, "channel 4: open failed: administratively prohibited: open failed\r"), [Step::Prohibited]);
        assert_eq!(read_all(&mut reader, "channel 5: open failed: connect failed: No route to host\r"), [Step::Unreachable("No route to host".into())]);
        assert_eq!(reader.ended(), End::Dropped(None), "a forward that listened and stopped is tried again");
    }

    #[test]
    fn why_ssh_stopped_decides_what_happens_next() {
        let ended = |text: &str, local: u16, ipv6: bool| {
            let mut reader = Reader::new(local, ipv6);
            read_all(&mut reader, text);
            reader.ended()
        };
        let taken = "debug1: Local connections to 127.0.0.1:8080 forwarded to remote address 127.0.0.1:8080\r
bind [127.0.0.1]:8080: Address already in use\r
channel_setup_fwd_listener_tcpip: cannot listen to port: 8080\r
Could not request local forwarding.\r";
        assert_eq!(ended(taken, 8080, true), End::PortTaken(BindWhy::InUse));
        assert_eq!(
            ended("bind: Address already in use\nCould not request local forwarding.\n", 8080, false),
            End::PortTaken(BindWhy::InUse),
            "older clients name no address"
        );
        assert_eq!(ended("bind [127.0.0.1]:80: Permission denied\nCould not request local forwarding.\n", 80, false), End::PortTaken(BindWhy::Denied));
        let no_ipv6 = "debug1: Local forwarding listening on 127.0.0.1 port 8080.\r\nbind [::1]:8080: Cannot assign requested address\r\nCould not request local forwarding.\r";
        assert_eq!(ended(no_ipv6, 8080, true), End::NoIpv6);
        assert_eq!(ended("dev@build-box: Permission denied (publickey).\r", 8080, true), End::Failed(Failure::Denied { methods: "publickey".into() }));
        assert_eq!(
            ended("No ED25519 host key is known for build-box and you have requested strict checking.\r\nHost key verification failed.\r", 8080, true),
            End::Failed(Failure::HostKeyUnknown)
        );
        assert_eq!(
            ended("ssh: connect to host build-box port 22: Connection refused\r", 8080, true),
            End::Dropped(Some(Failure::Refused)),
            "sshd may come back"
        );
        let dropped = format!("{OPENED}\nTimeout, server build-box not responding.\r");
        assert_eq!(ended(&dropped, 8081, true), End::Dropped(None));
        assert_eq!(ended("Bad local forwarding specification 'x'\r", 8080, true), End::Said("Bad local forwarding specification 'x'".into()));
        // A connection refused through the forward isn't the SSH connection being refused.
        let mut reader = Reader::new(8081, true);
        read_all(&mut reader, OPENED);
        read_all(&mut reader, "channel 2: open failed: connect failed: Connection refused\r\nConnection to build-box closed by remote host.\r");
        assert_eq!(reader.ended(), End::Dropped(None));
        // The session's command ended on the host (an account that can't run cat): no session next time.
        let mut reader = Reader::new(8081, true);
        read_all(&mut reader, OPENED);
        read_all(
            &mut reader,
            "debug1: client_input_channel_req: channel 2 rtype exit-status reply 0\r\ndebug1: channel 2: free: client-session, nchannels 3\r",
        );
        assert_eq!(reader.ended(), End::SessionEnded);
    }
}
