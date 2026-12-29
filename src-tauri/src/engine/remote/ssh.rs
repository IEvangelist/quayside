//! The OpenSSH client, run the way Quayside always runs it: never asking anything. Every call has
//! `BatchMode=yes`, so a missing key or passphrase fails with a reason instead of waiting at a
//! prompt nobody sees, and `StrictHostKeyChecking=yes`, so a host key nothing trusts yet fails too.
//! Quayside learns a new host's key with a probe that can't sign in (`probe`), shows its
//! fingerprint, and records it in its own known_hosts only once the person trusts it there. It never
//! writes to `~/.ssh`.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::uri;
use crate::engine::cli;

/// How long ssh waits for the host to answer before giving up.
pub const CONNECT_TIMEOUT_SECS: u32 = 10;
/// How long a quick command over SSH may take, the connection included.
pub const QUICK: Duration = Duration::from_secs(30);

/// The OpenSSH client. Windows' own comes first there: another `ssh` on the PATH (Git's, say)
/// keeps its keys and agent apart from Windows' ssh-agent service.
pub fn client() -> Option<PathBuf> {
    if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let inbox = system.join("System32").join("OpenSSH").join("ssh.exe");
        if inbox.is_file() {
            return Some(inbox);
        }
    }
    cli::find_executable("ssh", &[])
}

/// Another OpenSSH program beside the client, like `ssh-add` or `ssh-keygen`.
pub fn tool(client: &Path, name: &str) -> Option<PathBuf> {
    let sibling = client.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if sibling.is_file() { Some(sibling) } else { cli::find_executable(name, &[]) }
}

/// The client's version from `ssh -V`, which prints to stderr: `OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2`.
pub fn read_version(text: &str) -> Option<String> {
    let first = text.lines().map(str::trim).find(|l| l.starts_with("OpenSSH"))?;
    let product = first.split([',', ' ']).next()?;
    let number = product.rsplit('_').next()?;
    Some(format!("OpenSSH {number}"))
}

pub async fn version(client: &Path) -> Option<String> {
    let out = cli::capture(client, &["-V".to_string()], Duration::from_secs(10)).await.ok()?;
    read_version(&out.stderr).or_else(|| read_version(&out.stdout))
}

/// Where and how to reach one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub ssh: PathBuf,
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// The key file to use alone; none lets ssh use the agent and `~/.ssh/config`.
    pub key: Option<PathBuf>,
    /// Files whose keys the host may present: Quayside's own known_hosts, then `~/.ssh/known_hosts`.
    pub known_hosts: Vec<PathBuf>,
    /// The folder for shared connections (`ControlPath`) on macOS and Linux.
    pub control: Option<PathBuf>,
}

/// How a call connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Every call Quayside makes once a host is trusted: shared connections where the OS has them.
    Normal,
    /// The connection test's sign-in, with ssh's debug lines (which name the host key and the
    /// sign-in method) and without sharing, since a shared connection would hold stderr open.
    Verbose,
}

/// A path as ssh reads it in an option: forward slashes, and quoted when it has spaces.
fn option_path(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    if text.contains(' ') { format!("\"{text}\"") } else { text }
}

fn known_hosts_option(files: &[PathBuf]) -> String {
    files.iter().map(|f| option_path(f)).collect::<Vec<_>>().join(" ")
}

/// The system-wide known_hosts files ssh reads when nothing overrides them.
fn global_known_hosts() -> &'static str {
    if cfg!(windows) { "__PROGRAMDATA__/ssh/ssh_known_hosts" } else { "/etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2" }
}

impl Target {
    /// `user@host`.
    pub fn destination(&self) -> String {
        uri::destination(self.user.as_deref(), &self.host)
    }

    /// How the host reads in messages: `dev@build-box:2222`.
    pub fn label(&self) -> String {
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("{}{port}", uri::destination(self.user.as_deref(), &uri::url_host(&self.host)))
    }

    fn base(&self) -> Vec<String> {
        self.base_with(true)
    }

    /// Every call's options. `clear` drops the forwards `~/.ssh/config` asks for, which a port
    /// forward can't do: ssh clears the command line's `-L` with them.
    fn base_with(&self, clear: bool) -> Vec<String> {
        let mut args = Vec::new();
        let mut opt = |value: String| {
            args.push("-o".to_string());
            args.push(value);
        };
        opt("BatchMode=yes".into());
        opt(format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"));
        opt("ServerAliveInterval=15".into());
        opt("ServerAliveCountMax=3".into());
        opt("UpdateHostKeys=no".into());
        opt("CheckHostIP=no".into());
        // Nothing from ~/.ssh/config may open listeners here, forward the agent or run commands. A
        // port forward keeps its own -L, so it checks the config has no forwards first (`ports`).
        opt(format!("ClearAllForwardings={}", if clear { "yes" } else { "no" }));
        opt("ForwardAgent=no".into());
        opt("ForwardX11=no".into());
        opt("PermitLocalCommand=no".into());
        opt("RemoteCommand=none".into());
        if let Some(key) = &self.key {
            opt("IdentitiesOnly=yes".into());
            args.push("-i".into());
            args.push(key.display().to_string());
        }
        if let Some(port) = self.port {
            args.push("-p".into());
            args.push(port.to_string());
        }
        args.push("-e".into());
        args.push("none".into());
        args
    }

    fn sharing(&self, share: bool) -> Vec<String> {
        match (&self.control, share) {
            (Some(dir), true) => vec![
                "-o".into(),
                "ControlMaster=auto".into(),
                "-o".into(),
                format!("ControlPath={}", option_path(&dir.join("c-%C"))),
                "-o".into(),
                "ControlPersist=120".into(),
            ],
            _ => vec!["-o".into(), "ControlMaster=no".into(), "-o".into(), "ControlPath=none".into()],
        }
    }

    /// The options for a call in `mode`, before the destination.
    pub fn options(&self, mode: Mode) -> Vec<String> {
        let mut args = self.base();
        args.extend(["-o".into(), "StrictHostKeyChecking=yes".into(), "-o".into(), format!("UserKnownHostsFile={}", known_hosts_option(&self.known_hosts))]);
        match mode {
            Mode::Normal => {
                args.extend(["-o".into(), "LogLevel=ERROR".into()]);
                args.extend(self.sharing(true));
            }
            Mode::Verbose => {
                args.extend(self.sharing(false));
                args.push("-v".into());
            }
        }
        args
    }

    /// The options for a port forward (`ports`): every call's, keeping the forward's own `-L`s, on
    /// a connection of its own (a forward added to a shared connection outlives the `ssh` that
    /// asked for it, so stopping that `ssh` wouldn't end it), and exiting when a listener can't
    /// open rather than running without it. `-v` makes ssh say when each listener opens and why a
    /// connection through it failed. `GatewayPorts=no` keeps a listener off every other address.
    pub fn forward_options(&self) -> Vec<String> {
        let mut args = self.base_with(false);
        for value in [
            "StrictHostKeyChecking=yes".to_string(),
            format!("UserKnownHostsFile={}", known_hosts_option(&self.known_hosts)),
            "ExitOnForwardFailure=yes".into(),
            "GatewayPorts=no".into(),
            "Tunnel=no".into(),
        ] {
            args.extend(["-o".into(), value]);
        }
        args.extend(self.sharing(false));
        args.push("-v".into());
        args
    }

    /// The options for a probe that learns the host's key without signing in: an unknown key goes
    /// to `scratch` (a file nothing else reads), and every way of signing in is off.
    fn probe_options(&self, scratch: &Path) -> Vec<String> {
        let mut args = self.base();
        let globals = format!("{} {}", known_hosts_option(&self.known_hosts), global_known_hosts());
        for value in [
            "StrictHostKeyChecking=accept-new".to_string(),
            format!("UserKnownHostsFile={}", option_path(scratch)),
            format!("GlobalKnownHostsFile={globals}"),
            "PubkeyAuthentication=no".into(),
            "PasswordAuthentication=no".into(),
            "KbdInteractiveAuthentication=no".into(),
            "HostbasedAuthentication=no".into(),
            "LogLevel=ERROR".into(),
        ] {
            args.extend(["-o".into(), value]);
        }
        args.extend(self.sharing(false));
        args
    }

    /// The full argument list to run `words` on the host, each quoted for its shell. `tty` asks
    /// for a terminal there, for interactive shells.
    pub fn command(&self, mode: Mode, words: &[String], tty: bool) -> Vec<String> {
        let mut args = self.options(mode);
        args.push(if tty { "-tt" } else { "-T" }.into());
        args.push("--".into());
        args.push(self.destination());
        args.extend(words.iter().map(|w| uri::quote(w)));
        args
    }

    /// Runs `words` on the host and returns what it printed; a failure is explained.
    pub async fn run(&self, words: &[&str], timeout: Duration) -> Result<cli::Captured, Failure> {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let args = self.command(Mode::Normal, &words, false);
        let out = cli::capture(&self.ssh, &args, timeout).await.map_err(|e| Failure::Other(e.to_string()))?;
        if !out.success
            && let Some(failure) = explain(&out.stderr)
        {
            return Err(failure);
        }
        Ok(out)
    }
}

// ───────────── What went wrong ─────────────

/// Why ssh couldn't connect or sign in, read from what it printed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Failure {
    /// Nothing trusts the host's key yet.
    HostKeyUnknown,
    /// The host's key isn't the one trusted for it.
    HostKeyChanged {
        offending: Option<String>,
    },
    /// The host turned down every way ssh offered to sign in.
    Denied {
        methods: String,
    },
    Refused,
    TimedOut,
    Unresolved,
    Unreachable,
    /// The host closed the connection before it finished.
    Closed,
    /// `~/.ssh/config` has a line this ssh can't read.
    BadConfig(String),
    /// The key file couldn't be used, and why (permissions, format).
    KeyUnusable(String),
    /// The host refused another session on a shared connection (its `MaxSessions`).
    SessionsFull,
    Other(String),
}

/// Reads ssh's stderr. `None` when it doesn't say anything about connecting or signing in.
pub fn explain(stderr: &str) -> Option<Failure> {
    let lower = stderr.to_lowercase();
    let line_with = |needle: &str| stderr.lines().find(|l| l.to_lowercase().contains(needle)).map(|l| l.trim().to_string());
    if lower.contains("remote host identification has changed") || (lower.contains("host key for") && lower.contains("has changed")) {
        let offending =
            stderr.lines().find_map(|l| l.split_once(" key in ").filter(|(head, _)| head.contains("Offending")).map(|(_, tail)| tail.trim().to_string()));
        return Some(Failure::HostKeyChanged { offending });
    }
    if lower.contains("host key is known for") || lower.contains("host key verification failed") {
        return Some(Failure::HostKeyUnknown);
    }
    if lower.contains("bad permissions") || lower.contains("unprotected private key file") {
        return Some(Failure::KeyUnusable("permissions".into()));
    }
    if lower.contains("load key") && (lower.contains("invalid format") || lower.contains("error in libcrypto")) {
        return Some(Failure::KeyUnusable("format".into()));
    }
    if let Some(line) = line_with("permission denied (") {
        let methods = line.rsplit_once('(').and_then(|(_, m)| m.split_once(')')).map(|(m, _)| m.to_string()).unwrap_or_default();
        return Some(Failure::Denied { methods });
    }
    if lower.contains("session open refused by peer") || lower.contains("mux_client_request_session") {
        return Some(Failure::SessionsFull);
    }
    if lower.contains("could not resolve hostname")
        || lower.contains("name or service not known")
        || lower.contains("nodename nor servname")
        || lower.contains("no such host")
    {
        return Some(Failure::Unresolved);
    }
    if lower.contains("connection refused") {
        return Some(Failure::Refused);
    }
    if lower.contains("timed out") {
        return Some(Failure::TimedOut);
    }
    if lower.contains("network is unreachable") || lower.contains("no route to host") || lower.contains("host is down") {
        return Some(Failure::Unreachable);
    }
    if lower.contains("bad configuration option") {
        return Some(Failure::BadConfig(line_with("bad configuration").unwrap_or_default()));
    }
    if lower.contains("kex_exchange_identification") || lower.contains("connection closed by") || lower.contains("connection reset by") {
        return Some(Failure::Closed);
    }
    None
}

impl Failure {
    /// What happened, about `host`, in a sentence.
    pub fn message(&self, host: &str) -> String {
        match self {
            Failure::HostKeyUnknown => format!("Nothing on this computer trusts {host}'s host key yet."),
            Failure::HostKeyChanged { .. } => format!("{host}'s host key isn't the one this computer trusts for it."),
            Failure::Denied { methods } if methods.is_empty() => format!("{host} didn't accept the key."),
            Failure::Denied { methods } => format!("{host} didn't accept the key. It takes: {methods}."),
            Failure::Refused => format!("{host} refused the connection. sshd may not be running there, or it listens on another port."),
            Failure::TimedOut => format!("{host} didn't answer within {CONNECT_TIMEOUT_SECS} seconds."),
            Failure::Unresolved => format!("This computer couldn't find {host}. Check the name, or pick it from your SSH config."),
            Failure::Unreachable => format!("This computer has no route to {host}. Check that you're on its network or VPN."),
            Failure::Closed => format!("{host} closed the connection before it finished."),
            Failure::BadConfig(line) => format!("ssh couldn't read your SSH config: {line}"),
            Failure::KeyUnusable(why) if why == "permissions" => "ssh won't use the key because other accounts can read it.".to_string(),
            Failure::KeyUnusable(_) => "ssh couldn't read the key file.".to_string(),
            Failure::SessionsFull => format!("{host} won't open more sessions on one connection."),
            Failure::Other(message) => message.clone(),
        }
    }

    /// What to do about it, when there's something to do.
    pub fn fix(&self, key: Option<&Path>) -> Option<String> {
        Some(match self {
            Failure::HostKeyUnknown => "Check the fingerprint against the host's own, then trust it.".into(),
            Failure::HostKeyChanged { .. } => {
                "If the host was reinstalled, remove its old key from known_hosts and test again. If it wasn't, someone may be in the way of the connection: don't connect.".into()
            }
            Failure::Denied { .. } => match key {
                Some(key) => format!("Add {}.pub to ~/.ssh/authorized_keys on the host, for the user you connect as.", key.display()),
                None => "Add your key to the SSH agent with ssh-add, or choose a key file, and make sure the host has its public key in ~/.ssh/authorized_keys.".into(),
            },
            Failure::Refused => "Start sshd on the host, or set the port it listens on.".into(),
            Failure::TimedOut | Failure::Unreachable => "Check that the host is on and that a firewall lets SSH through.".into(),
            Failure::KeyUnusable(why) if why == "permissions" => {
                let key = key.map(|k| k.display().to_string()).unwrap_or_else(|| "<key>".into());
                if cfg!(windows) {
                    format!("Give only your account access to the key: icacls \"{key}\" /inheritance:r /grant:r \"%USERNAME%:R\"")
                } else {
                    format!("Make the key readable by you alone: chmod 600 {key}")
                }
            }
            Failure::KeyUnusable(_) => "Use an OpenSSH key. PuTTY keys (.ppk) need converting with PuTTYgen first.".into(),
            Failure::SessionsFull => "Raise MaxSessions in the host's sshd_config, or close some logs and terminals.".into(),
            _ => return None,
        })
    }

    pub fn code(&self) -> &'static str {
        match self {
            Failure::HostKeyUnknown => "hostKeyUnknown",
            Failure::HostKeyChanged { .. } => "hostKeyChanged",
            Failure::Denied { .. } => "denied",
            Failure::Refused => "refused",
            Failure::TimedOut => "timedOut",
            Failure::Unresolved => "unresolved",
            Failure::Unreachable => "unreachable",
            Failure::Closed => "closed",
            Failure::BadConfig(_) => "badConfig",
            Failure::KeyUnusable(_) => "keyUnusable",
            Failure::SessionsFull => "sessionsFull",
            Failure::Other(_) => "other",
        }
    }
}

// ───────────── Host keys ─────────────

/// A host key: its type and SHA-256 fingerprint, as `ssh-keygen -l` prints them.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostKey {
    /// `ED25519`, `ECDSA`, `RSA`.
    pub key_type: String,
    /// `SHA256:…`.
    pub fingerprint: String,
}

/// The type name ssh-keygen shows for an algorithm.
fn short_type(algorithm: &str) -> String {
    match algorithm {
        "ssh-ed25519" => "ED25519".into(),
        "ssh-rsa" => "RSA".into(),
        "ssh-dss" => "DSA".into(),
        a if a.starts_with("ecdsa-sha2-") => "ECDSA".into(),
        a if a.starts_with("sk-ssh-ed25519") => "ED25519-SK".into(),
        a if a.starts_with("sk-ecdsa") => "ECDSA-SK".into(),
        other => other.to_uppercase(),
    }
}

/// Where sshd keeps its host key of this type, for comparing fingerprints on the host itself.
pub fn host_key_file(key_type: &str) -> &'static str {
    match key_type {
        "RSA" => "/etc/ssh/ssh_host_rsa_key.pub",
        "ECDSA" => "/etc/ssh/ssh_host_ecdsa_key.pub",
        _ => "/etc/ssh/ssh_host_ed25519_key.pub",
    }
}

/// The SHA-256 fingerprint of a base64 key blob: `SHA256:` and unpadded base64.
pub fn fingerprint_of(blob_base64: &str) -> Option<String> {
    let blob = base64::engine::general_purpose::STANDARD.decode(blob_base64.trim()).ok()?;
    let digest = Sha256::digest(&blob);
    Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)))
}

/// The key on a known_hosts line (`host[,host] algorithm base64 [comment]`, the host part possibly
/// hashed). Markers (`@cert-authority`, `@revoked`) and comments aren't keys to trust.
pub fn known_hosts_key(line: &str) -> Option<HostKey> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
        return None;
    }
    let mut parts = line.split_whitespace();
    let _hosts = parts.next()?;
    let algorithm = parts.next()?;
    let blob = parts.next()?;
    Some(HostKey { key_type: short_type(algorithm), fingerprint: fingerprint_of(blob)? })
}

/// A public key file's line (`algorithm base64 comment`), for the key picker.
pub fn public_key(line: &str) -> Option<(HostKey, Option<String>)> {
    let mut parts = line.split_whitespace();
    let algorithm = parts.next()?;
    let blob = parts.next()?;
    let comment = parts.collect::<Vec<_>>().join(" ");
    Some((HostKey { key_type: short_type(algorithm), fingerprint: fingerprint_of(blob)? }, Some(comment).filter(|c| !c.is_empty())))
}

/// What a probe learned about the host's key.
#[derive(Debug, PartialEq, Eq)]
pub enum Probe {
    /// A file ssh reads already trusts it.
    Known,
    /// Nothing trusts it yet: the known_hosts lines ssh wrote for it, exactly as it saw them.
    New(Vec<String>),
}

/// Connects without signing in, to learn whether anything trusts the host's key. An unknown key
/// is written to a scratch file in `scratch_dir`, read back and removed: it's trusted only once
/// someone says so (`trust`). A changed key, or a connection that fails, comes back as a failure.
pub async fn probe(target: &Target, scratch_dir: &Path) -> Result<Probe, Failure> {
    std::fs::create_dir_all(scratch_dir).map_err(|e| Failure::Other(format!("Quayside couldn't use {}: {e}", scratch_dir.display())))?;
    let scratch = scratch_dir.join(format!("probe-{}-{}", std::process::id(), crate::telemetry::random_u64()));
    let mut args = target.probe_options(&scratch);
    args.extend(["-T".into(), "--".into(), target.destination(), "true".into()]);
    let result = cli::capture(&target.ssh, &args, QUICK).await;
    let written = std::fs::read_to_string(&scratch).unwrap_or_default();
    let _ = std::fs::remove_file(&scratch);
    let _ = std::fs::remove_file(scratch.with_extension("old"));
    let out = result.map_err(|e| Failure::Other(e.to_string()))?;
    match explain(&out.stderr) {
        Some(Failure::Denied { .. }) | None => {}
        Some(other) => return Err(other),
    }
    let lines: Vec<String> = written.lines().map(str::trim).filter(|l| known_hosts_key(l).is_some()).map(str::to_string).collect();
    if lines.is_empty() {
        if !out.success && !out.stderr.to_lowercase().contains("permission denied") {
            return Err(Failure::Other(
                cli::meaningful_lines(&out.stderr).first().map(|l| l.to_string()).unwrap_or_else(|| "ssh stopped without saying why.".into()),
            ));
        }
        return Ok(Probe::Known);
    }
    Ok(Probe::New(lines))
}

/// Records the line among `lines` whose key has `fingerprint` in Quayside's known_hosts. Nothing
/// else is recorded: the person trusted that one key.
pub fn trust(known_hosts: &Path, lines: &[String], fingerprint: &str) -> Result<HostKey, String> {
    let line = lines
        .iter()
        .find(|l| known_hosts_key(l).is_some_and(|k| k.fingerprint == fingerprint))
        .ok_or_else(|| "The host offered a different key than the one shown. Test again to see the key it offers now.".to_string())?;
    if let Some(dir) = known_hosts.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut text = std::fs::read_to_string(known_hosts).unwrap_or_default();
    if text.lines().any(|l| l.trim() == line.trim()) {
        return known_hosts_key(line).ok_or_else(|| "That isn't a key.".into());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line.trim());
    text.push('\n');
    crate::persist::write_atomic(known_hosts, text.as_bytes()).map_err(|e| e.to_string())?;
    known_hosts_key(line).ok_or_else(|| "That isn't a key.".into())
}

/// Reads the host key and sign-in method from a `-v` connection's debug lines.
pub fn verbose_facts(stderr: &str) -> (Option<HostKey>, Option<String>) {
    let key = stderr.lines().find_map(|l| {
        let rest = l.split_once("Server host key: ")?.1;
        let mut parts = rest.split_whitespace();
        let algorithm = parts.next()?;
        let fingerprint = parts.next()?.to_string();
        Some(HostKey { key_type: short_type(algorithm), fingerprint })
    });
    let method = stderr.lines().find_map(|l| {
        l.split_once(" using \"").and_then(|(head, tail)| head.contains("Authenticated to").then(|| tail.trim_end_matches(['"', '.']).to_string()))
    });
    (key, method)
}

// ───────────── Keys and the agent ─────────────

/// A private key file, for the key picker.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyFile {
    pub path: String,
    pub key: Option<HostKey>,
    pub comment: Option<String>,
    /// It has a passphrase, which ssh can't ask for here; the agent can hold it unlocked.
    pub encrypted: bool,
    /// Why ssh can't use it at all, like a PuTTY key.
    pub problem: Option<String>,
}

/// What the start of a private key file says about it: (encrypted, problem).
pub fn read_private_key(text: &str) -> (bool, Option<String>) {
    if text.starts_with("PuTTY-User-Key-File") {
        return (false, Some("This is a PuTTY key. Convert it to OpenSSH's format with PuTTYgen first.".into()));
    }
    if text.contains("BEGIN ENCRYPTED PRIVATE KEY") || text.contains("Proc-Type: 4,ENCRYPTED") {
        return (true, None);
    }
    if let Some(body) = text.split("-----BEGIN OPENSSH PRIVATE KEY-----").nth(1).and_then(|b| b.split("-----END").next()) {
        let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(compact) else { return (false, Some("The key file is damaged.".into())) };
        let Some(rest) = bytes.strip_prefix(b"openssh-key-v1\0") else { return (false, Some("The key file is damaged.".into())) };
        let cipher = rest.get(..4).map(|n| u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize).and_then(|n| rest.get(4..4 + n));
        return (cipher.is_some_and(|c| c != b"none"), None);
    }
    if text.contains("PRIVATE KEY-----") {
        return (false, None);
    }
    (false, Some("This file isn't a private key.".into()))
}

pub fn inspect_key(path: &Path) -> KeyFile {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b[..b.len().min(64 << 10)]).into_owned());
    let (encrypted, problem) = match &text {
        Ok(text) => read_private_key(text),
        Err(e) => (false, Some(format!("Quayside couldn't read it: {e}"))),
    };
    let public = std::fs::read_to_string(format!("{}.pub", path.display())).ok().and_then(|t| public_key(t.lines().next().unwrap_or_default()));
    KeyFile { path: path.display().to_string(), key: public.as_ref().map(|(k, _)| k.clone()), comment: public.and_then(|(_, c)| c), encrypted, problem }
}

/// The private keys in `~/.ssh`: files with a `.pub` beside them.
pub fn keys(ssh_dir: &Path) -> Vec<KeyFile> {
    let mut found: Vec<KeyFile> = std::fs::read_dir(ssh_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_none_or(|e| e != "pub") && PathBuf::from(format!("{}.pub", p.display())).is_file())
        .map(|p| inspect_key(&p))
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Whether an SSH agent is there to sign with.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Agent {
    Ready {
        keys: usize,
    },
    /// Running, without keys.
    Empty,
    /// Not running. On Windows, the OpenSSH Authentication Agent service is stopped.
    Stopped,
    /// Windows' OpenSSH Authentication Agent service is disabled.
    Disabled,
    /// No `ssh-add` to ask.
    Unknown,
}

/// Asks `ssh-add -l`, which exits 0 with keys, 1 without, and 2 when there's no agent.
pub async fn agent(client: &Path) -> Agent {
    let Some(ssh_add) = tool(client, "ssh-add") else { return Agent::Unknown };
    let Ok((out, code)) = cli::capture_with_code(&ssh_add, &["-l".to_string()], Duration::from_secs(10)).await else { return Agent::Unknown };
    match code {
        Some(0) => Agent::Ready { keys: out.stdout.lines().filter(|l| !l.trim().is_empty()).count() },
        Some(1) => Agent::Empty,
        _ if windows_agent_disabled() => Agent::Disabled,
        _ => Agent::Stopped,
    }
}

/// Windows' agent service set to Disabled (`Start` = 4), when SSH_AUTH_SOCK doesn't point
/// elsewhere. Read from the registry, which doesn't depend on the language Windows speaks.
fn windows_agent_disabled() -> bool {
    #[cfg(windows)]
    {
        if std::env::var_os("SSH_AUTH_SOCK").is_some_and(|s| !s.is_empty()) {
            return false;
        }
        windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Services\ssh-agent").and_then(|k| k.get_u32("Start")).is_ok_and(|start| start == 4)
    }
    #[cfg(not(windows))]
    false
}

/// What starts Windows' agent, for someone with administrator rights to run. Quayside never
/// runs it: it changes a service.
pub const START_AGENT: &str = "Get-Service ssh-agent | Set-Service -StartupType Automatic -PassThru | Start-Service";

/// The folder for shared connections on macOS and Linux, kept short because a socket's path has
/// a length limit (ssh adds 17 characters while it makes one), and closed to other users.
pub fn control_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        // SAFETY: getuid has no preconditions and can't fail.
        let uid = unsafe { libc::getuid() };
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|d| !d.is_empty() && cfg!(target_os = "linux"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let dir = base.join(format!("quayside-{uid}"));
        if dir.join("c-").display().to_string().len() + 40 + 17 >= 100 {
            return None;
        }
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok()?;
        let meta = std::fs::symlink_metadata(&dir).ok()?;
        if !meta.is_dir() || meta.uid() != uid {
            return None;
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
        Some(dir)
    }
    #[cfg(not(unix))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target {
            ssh: PathBuf::from("ssh"),
            host: "build-box".into(),
            user: Some("dev".into()),
            port: Some(2222),
            key: None,
            known_hosts: vec![PathBuf::from("/data/remote/known_hosts"), PathBuf::from("~/.ssh/known_hosts")],
            control: None,
        }
    }

    fn option<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
        args.windows(2).filter(|w| w[0] == "-o" && w[1].starts_with(&format!("{name}="))).map(|w| &w[1][name.len() + 1..]).collect()
    }

    #[test]
    fn every_call_refuses_to_prompt_and_trusts_only_known_keys() {
        let args = target().command(Mode::Normal, &["docker".into(), "ps".into(), "--format".into(), "{{json .}}".into()], false);
        assert_eq!(option(&args, "BatchMode"), ["yes"]);
        assert_eq!(option(&args, "StrictHostKeyChecking"), ["yes"]);
        assert_eq!(option(&args, "UserKnownHostsFile"), ["/data/remote/known_hosts ~/.ssh/known_hosts"]);
        assert_eq!(option(&args, "UpdateHostKeys"), ["no"]);
        assert_eq!(option(&args, "ClearAllForwardings"), ["yes"]);
        assert_eq!(option(&args, "ForwardAgent"), ["no"]);
        assert_eq!(option(&args, "ControlMaster"), ["no"], "no control folder, no sharing");
        let tail: Vec<&str> = args.iter().skip_while(|a| *a != "-T").map(String::as_str).collect();
        assert_eq!(tail, ["-T", "--", "dev@build-box", "docker", "ps", "--format", "'{{json .}}'"]);
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(!args.contains(&"-i".to_string()));
    }

    #[test]
    fn a_chosen_key_is_the_only_one_offered() {
        let mut t = target();
        t.key = Some(PathBuf::from(r"C:\Users\Dev One\.ssh\id_build"));
        let args = t.options(Mode::Normal);
        assert_eq!(option(&args, "IdentitiesOnly"), ["yes"]);
        assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == r"C:\Users\Dev One\.ssh\id_build"));
    }

    #[test]
    fn paths_with_spaces_are_quoted_for_ssh() {
        let mut t = target();
        t.known_hosts = vec![PathBuf::from(r"C:\Users\Dev One\AppData\Roaming\quayside\remote\known_hosts")];
        assert_eq!(option(&t.options(Mode::Normal), "UserKnownHostsFile"), ["\"C:/Users/Dev One/AppData/Roaming/quayside/remote/known_hosts\""]);
    }

    #[test]
    fn shared_connections_where_there_is_a_folder_for_them() {
        let mut t = target();
        t.control = Some(PathBuf::from("/tmp/quayside-501"));
        let args = t.options(Mode::Normal);
        assert_eq!(option(&args, "ControlMaster"), ["auto"]);
        assert_eq!(option(&args, "ControlPath"), ["/tmp/quayside-501/c-%C"]);
        assert_eq!(option(&t.options(Mode::Verbose), "ControlMaster"), ["no"], "a verbose connection can't be shared");
        assert!(t.options(Mode::Verbose).contains(&"-v".to_string()));
    }

    #[test]
    fn a_probe_cant_sign_in_and_keeps_new_keys_aside() {
        let args = target().probe_options(Path::new("/tmp/scratch"));
        assert_eq!(option(&args, "StrictHostKeyChecking"), ["accept-new"]);
        assert_eq!(option(&args, "UserKnownHostsFile"), ["/tmp/scratch"]);
        assert!(option(&args, "GlobalKnownHostsFile")[0].starts_with("/data/remote/known_hosts ~/.ssh/known_hosts "));
        for method in ["PubkeyAuthentication", "PasswordAuthentication", "KbdInteractiveAuthentication", "HostbasedAuthentication"] {
            assert_eq!(option(&args, method), ["no"], "{method}");
        }
        assert_eq!(option(&args, "BatchMode"), ["yes"]);
    }

    #[test]
    fn ssh_errors_read_as_reasons() {
        let cases: &[(&str, &str)] = &[
            ("No ED25519 host key is known for build-box and you have requested strict checking.\r\nHost key verification failed.\r\n", "hostKeyUnknown"),
            (
                "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\nOffending ED25519 key in C:\\Users\\dev/.ssh/known_hosts:3\r\nHost key verification failed.",
                "hostKeyChanged",
            ),
            ("dev@build-box: Permission denied (publickey,password).", "denied"),
            ("ssh: connect to host build-box port 22: Connection refused", "refused"),
            ("ssh: connect to host 10.9.9.9 port 22: Connection timed out", "timedOut"),
            ("ssh: Could not resolve hostname nope: No such host is known. ", "unresolved"),
            ("ssh: Could not resolve hostname nope: Name or service not known", "unresolved"),
            ("ssh: connect to host 10.9.9.9 port 22: Network is unreachable", "unreachable"),
            ("kex_exchange_identification: Connection closed by remote host", "closed"),
            (
                "C:\\Users\\dev/.ssh/config: line 4: Bad configuration option: usekeychain\r\nC:\\Users\\dev/.ssh/config: terminating, 1 bad configuration options",
                "badConfig",
            ),
            (
                "Bad permissions. Try removing permissions for user: BUILTIN\\Users on file C:/Users/dev/.ssh/id_build.\r\nLoad key \"C:/Users/dev/.ssh/id_build\": bad permissions",
                "keyUnusable",
            ),
            ("mux_client_request_session: session request failed: Session open refused by peer", "sessionsFull"),
        ];
        for (stderr, code) in cases {
            assert_eq!(explain(stderr).map(|f| f.code()), Some(*code), "{stderr}");
        }
        assert_eq!(explain("Error response from daemon: No such container: web"), None);
        assert_eq!(
            explain("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nOffending ECDSA key in /home/dev/.ssh/known_hosts:7\n"),
            Some(Failure::HostKeyChanged { offending: Some("/home/dev/.ssh/known_hosts:7".into()) })
        );
        assert_eq!(explain("dev@build-box: Permission denied (publickey)."), Some(Failure::Denied { methods: "publickey".into() }));
        let denied = Failure::Denied { methods: "publickey".into() };
        assert!(denied.message("build-box").contains("didn't accept the key"));
        assert!(denied.fix(None).unwrap().contains("ssh-add"));
    }

    #[test]
    fn fingerprints_match_ssh_keygen() {
        // ssh-keygen -lf printed these for two throwaway keys.
        let line = "build-box ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKc4JlSTW2NGVzZq6/tpDvS4UeYoDJrjKcb9tf36Z8rn";
        let key = known_hosts_key(line).unwrap();
        assert_eq!(key, HostKey { key_type: "ED25519".into(), fingerprint: "SHA256:IEwnHRbROYs6CsckwcvQ2VlNlqxKPGNdidSPACyCflA".into() });
        assert_eq!(
            fingerprint_of("AAAAC3NzaC1lZDI1NTE5AAAAIFvPHeQ3L9NGpPUkrBFbweM5SEbAOXGECOpV9RmO+iC1").as_deref(),
            Some("SHA256:eIFpvd+G7tIfrrbfjX1PfeAoOTdsrpw7I1l/Sw36Iug")
        );
        assert_eq!(known_hosts_key("|1|c2FsdA==|aGFzaA== ecdsa-sha2-nistp256 AAAAE2VjZHNh").map(|k| k.key_type), Some("ECDSA".into()));
        assert_eq!(known_hosts_key("# comment"), None);
        assert_eq!(known_hosts_key("@revoked * ssh-rsa AAAA"), None);
        assert_eq!(known_hosts_key("build-box ssh-ed25519 not*base64"), None);
        let (key, comment) = public_key("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKc4JlSTW2NGVzZq6/tpDvS4UeYoDJrjKcb9tf36Z8rn dev@laptop").unwrap();
        assert_eq!(key.fingerprint, "SHA256:IEwnHRbROYs6CsckwcvQ2VlNlqxKPGNdidSPACyCflA");
        assert_eq!(comment.as_deref(), Some("dev@laptop"));
    }

    #[test]
    fn trusting_records_only_the_approved_key() {
        let dir = std::env::temp_dir().join(format!("quayside-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("known_hosts");
        let ed = "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKc4JlSTW2NGVzZq6/tpDvS4UeYoDJrjKcb9tf36Z8rn";
        let other = "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFvPHeQ3L9NGpPUkrBFbweM5SEbAOXGECOpV9RmO+iC1";
        let lines = vec![other.to_string(), ed.to_string()];
        let wanted = "SHA256:IEwnHRbROYs6CsckwcvQ2VlNlqxKPGNdidSPACyCflA";
        assert!(trust(&file, &lines, "SHA256:nottheone").is_err());
        assert!(!file.exists(), "nothing recorded for a key nobody approved");
        assert_eq!(trust(&file, &lines, wanted).unwrap().fingerprint, wanted);
        assert_eq!(trust(&file, &lines, wanted).unwrap().fingerprint, wanted, "trusting twice records once");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{ed}\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verbose_lines_name_the_key_and_sign_in() {
        let stderr = "debug1: Connecting to build-box [10.0.0.7] port 22.\r\ndebug1: Server host key: ssh-ed25519 SHA256:2VP3bUQKoHw/Wey8hFUTMdOcqlXkbRwDkHLKrIrEaVM\r\ndebug1: Authenticated to build-box ([10.0.0.7]:22) using \"publickey\".\r\n";
        let (key, method) = verbose_facts(stderr);
        assert_eq!(key, Some(HostKey { key_type: "ED25519".into(), fingerprint: "SHA256:2VP3bUQKoHw/Wey8hFUTMdOcqlXkbRwDkHLKrIrEaVM".into() }));
        assert_eq!(method.as_deref(), Some("publickey"));
    }

    #[test]
    fn private_keys_say_whether_they_need_a_passphrase() {
        let openssh = |cipher: &str| {
            let mut bytes = b"openssh-key-v1\0".to_vec();
            bytes.extend((cipher.len() as u32).to_be_bytes());
            bytes.extend(cipher.as_bytes());
            bytes.extend(b"rest");
            format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", base64::engine::general_purpose::STANDARD.encode(bytes))
        };
        assert_eq!(read_private_key(&openssh("none")), (false, None));
        assert_eq!(read_private_key(&openssh("aes256-ctr")), (true, None));
        assert_eq!(read_private_key("-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n"), (true, None));
        assert_eq!(read_private_key("-----BEGIN ENCRYPTED PRIVATE KEY-----\n"), (true, None));
        assert_eq!(read_private_key("-----BEGIN PRIVATE KEY-----\nMII\n"), (false, None));
        assert!(read_private_key("PuTTY-User-Key-File-3: ssh-ed25519\n").1.unwrap().contains("PuTTYgen"));
        assert!(read_private_key("hello").1.is_some());
    }

    #[test]
    fn versions_read_from_ssh_v() {
        assert_eq!(read_version("OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2\r\n").as_deref(), Some("OpenSSH 9.5p2"));
        assert_eq!(read_version("OpenSSH_9.6p1 Ubuntu-3ubuntu13.5, OpenSSL 3.0.13 30 Jan 2024").as_deref(), Some("OpenSSH 9.6p1"));
        assert_eq!(read_version("OpenSSH_9.8p1, LibreSSL 3.3.6").as_deref(), Some("OpenSSH 9.8p1"));
        assert_eq!(read_version("bash: ssh: command not found"), None);
    }
}
