//! Each engine's own proxy and certificates (docs/specs/w1-proxy-engines.md).
//!
//! | Engine | What Quayside does |
//! |---|---|
//! | Docker Engine in a WSL distro | A systemd drop-in gives dockerd the proxy from `/etc/quayside/proxy.env`, which only root can read since it holds the proxy's sign-in, and the certificates go in the distro's trust store. dockerd reads both when it starts, which stops running containers, so restarting it is a choice |
//! | A Podman machine | `/etc/containers/containers.conf.d/quayside-proxy.conf` and the certificates in the machine's trust store, through `podman machine ssh`, then Podman's API service restarts. Containers keep running |
//! | Podman on Linux | `~/.config/containers/containers.conf.d/quayside-proxy.conf`, with Quayside's bundle as `SSL_CERT_FILE`. The next `podman` reads it |
//! | Docker Desktop, a Docker context, dockerd on Linux | Reads what it uses from `docker info` and says where to change it |
//! | WSL Containers | Nothing yet: WSL starts its engine without a proxy, and it has no setting for one |
//! | Apple's containers | Nothing: they pull with the Mac's own proxy settings and keychain |
//!
//! Quayside writes nothing until someone presses Apply. Each write records a digest of what it
//! wrote, so a status read compares digests instead of writing again, and Apply with nothing
//! changed does nothing.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Proxies;
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
        podman, strings, wsl,
    },
    http::{Config, certs, settings::Mode},
    locks::LockExt,
};

/// How a Settings row shows an engine: whether it has Quayside's proxy and certificates.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ApplyState {
    /// The engine pulls with Quayside's proxy and certificates.
    Applied,
    /// Quayside wrote them, and the engine reads them when it restarts.
    NeedsRestart,
    /// The engine's settings differ from Quayside's; Apply writes them.
    NotApplied,
    /// Set where the engine is hosted. Quayside shows what's set and where to change it.
    ReadOnly,
    /// The engine has no way to take them; the summary says why.
    Unsupported,
    /// The engine isn't running, so Quayside can't look.
    Stopped,
    /// Reading the engine's settings failed; the summary has the error.
    Failed,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Write,
    Remove,
    Run,
    Restart,
}

/// One thing Apply does, for its preview.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub kind: ChangeKind,
    /// A file, folder or command.
    pub target: String,
    pub detail: String,
}

/// What Settings > Network shows for one engine.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineNetwork {
    pub engine: EngineKind,
    /// "Docker Engine in Ubuntu-24.04", "Docker Desktop", "Podman machine podman-machine-default".
    pub name: String,
    pub state: ApplyState,
    /// One sentence: what the engine pulls through, or why Quayside can't change it.
    pub summary: String,
    /// The proxy the engine pulls through now, `proxy.contoso.com:8080`; `None` when it connects
    /// directly or Quayside can't tell.
    pub proxy: Option<String>,
    /// How many of the added certificates it trusts, when Quayside can tell.
    pub certificates: Option<usize>,
    /// Whether what the engine uses matches Quayside's settings, when Quayside can tell.
    pub matches: Option<bool>,
    /// What Apply does, for its preview. Empty when Apply has nothing to do.
    pub changes: Vec<Change>,
    /// Applying takes effect when the engine restarts, which stops its running containers.
    pub restart: bool,
    /// Where to change it, for an engine Quayside only reads.
    pub elsewhere: Option<String>,
    /// Anything else worth knowing: a proxy on loopback, a sign-in written into the engine.
    pub notes: Vec<String>,
}

impl EngineNetwork {
    fn new(engine: EngineKind, name: impl Into<String>, state: ApplyState, summary: impl Into<String>) -> Self {
        Self {
            engine,
            name: name.into(),
            state,
            summary: summary.into(),
            proxy: None,
            certificates: None,
            matches: None,
            changes: Vec::new(),
            restart: false,
            elsewhere: None,
            notes: Vec::new(),
        }
    }

    /// An engine that isn't ready, from its detection's summary.
    pub fn stopped(engine: EngineKind, reason: &str) -> Self {
        Self::new(
            engine,
            engine.display_name(),
            ApplyState::Stopped,
            format!("{}. Start it to check its proxy and certificates.", reason.trim().trim_end_matches('.')),
        )
    }

    fn failed(engine: EngineKind, name: impl Into<String>, error: &EngineError) -> Self {
        Self::new(engine, name, ApplyState::Failed, format!("Quayside couldn't read its settings: {error}"))
    }
}

// ───────────── What an engine should have ─────────────

/// An added certificate as an engine gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineCert {
    pub fingerprint: String,
    pub subject: String,
    pub pem: String,
}

/// What an engine should have under the network settings in effect: the proxy variables with the
/// sign-in, and the added certificates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub vars: Vec<(&'static str, String)>,
    pub certs: Vec<EngineCert>,
    pub proxy: Option<String>,
    pub loopback: bool,
    pub signed_in: bool,
    /// Quayside's bundle, for Podman on Linux's `SSL_CERT_FILE`.
    pub bundle: Option<PathBuf>,
}

impl Wanted {
    /// Can wait for a proxy lookup, so call it off the async runtime.
    pub fn from_config(config: &Config, added: &[certs::Cert]) -> Self {
        let proxies = Proxies::from_config(config);
        let sign_in = config.credentials();
        Self {
            vars: proxies.vars(sign_in, true),
            certs: added
                .iter()
                .map(|c| EngineCert { fingerprint: c.info.fingerprint.clone(), subject: c.info.subject.clone(), pem: certs::pem(&c.der) })
                .collect(),
            proxy: proxies.host(),
            loopback: proxies.on_loopback(),
            signed_in: !proxies.is_empty() && (sign_in.is_some() || [&proxies.http, &proxies.https].into_iter().flatten().any(|u| !u.username().is_empty())),
            bundle: config.bundle.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.vars.is_empty() && self.certs.is_empty()
    }

    /// "proxy.contoso.com:8080 and 2 certificates", for sentences.
    fn describe(&self) -> String {
        let certs = match self.certs.len() {
            0 => None,
            1 => Some("1 added certificate".to_string()),
            n => Some(format!("{n} added certificates")),
        };
        match (&self.proxy, certs) {
            (Some(proxy), Some(certs)) => format!("{proxy} and {certs}"),
            (Some(proxy), None) => proxy.clone(),
            (None, Some(certs)) => certs,
            (None, None) => "no proxy and no added certificates".into(),
        }
    }

    fn notes(&self, engine_in_vm: bool) -> Vec<String> {
        let mut notes = Vec::new();
        if self.loopback && engine_in_vm {
            notes.push("The proxy is at an address on this computer, which the engine's VM reaches only if it shares this computer's loopback, as WSL's mirrored networking does.".into());
        }
        if self.signed_in {
            notes.push("Your proxy sign-in is written into the engine's settings, where only root can read it.".into());
        }
        notes
    }
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The files Quayside writes into an engine, by their names in the archive it sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files(pub Vec<(String, Vec<u8>)>);

impl Files {
    pub fn digest(&self) -> String {
        let parts: Vec<&[u8]> = self.0.iter().flat_map(|(name, bytes)| [name.as_bytes(), bytes.as_slice()]).collect();
        digest(&parts)
    }

    /// The files as a tar archive, for the engine's side to unpack.
    pub fn archive(&self) -> EngineResult<Vec<u8>> {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, bytes) in &self.0 {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            // Certificates are public; the rest can hold the proxy's sign-in.
            header.set_mode(if name.starts_with("certs/") { 0o644 } else { 0o600 });
            header.set_mtime(0);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, name, bytes.as_slice()).map_err(|e| EngineError::Io(format!("Couldn't pack {name}: {e}")))?;
        }
        tar.into_inner().map_err(|e| EngineError::Io(e.to_string()))
    }
}

const HEADER: &str = "# Written by Quayside from Settings > Network. Apply there changes it.\n";
/// dockerd's systemd drop-in.
pub const DOCKER_DROP_IN: &str = "/etc/systemd/system/docker.service.d/quayside-proxy.conf";
/// The proxy variables dockerd reads, with the sign-in, so only root can read the file.
pub const DOCKER_ENV: &str = "/etc/quayside/proxy.env";
const DEBIAN_CERTS: &str = "/usr/local/share/ca-certificates/quayside";
const FEDORA_CERTS: &str = "/etc/pki/ca-trust/source/anchors";
pub const PODMAN_CONF: &str = "/etc/containers/containers.conf.d/quayside-proxy.conf";

/// What Docker Engine in a WSL distro gets.
pub fn docker_files(w: &Wanted) -> Files {
    let mut files = Vec::new();
    if !w.vars.is_empty() {
        let env: String = w.vars.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        files.push(("proxy.env".to_string(), format!("{HEADER}{env}").into_bytes()));
        files.push(("quayside-proxy.conf".to_string(), format!("{HEADER}[Service]\nEnvironmentFile=-{DOCKER_ENV}\n").into_bytes()));
    }
    files.extend(w.certs.iter().map(|c| (format!("certs/{}.crt", c.fingerprint), c.pem.clone().into_bytes())));
    Files(files)
}

/// `containers.conf`'s `[engine] env`, which Podman sets for itself (pulls and builds) but not for
/// containers. `append` keeps variables other files set.
pub fn podman_conf(vars: &[(&'static str, String)], cert_file: Option<&str>) -> Option<String> {
    let mut entries: Vec<String> = vars.iter().map(|(k, v)| format!("\"{k}={v}\"")).collect();
    if let Some(file) = cert_file {
        entries.push(format!("\"SSL_CERT_FILE={file}\""));
    }
    (!entries.is_empty()).then(|| format!("{HEADER}[engine]\nenv = [{}, {{append = true}}]\n", entries.join(", ")))
}

/// What a Podman machine gets: the certificates go in its trust store.
pub fn podman_machine_files(w: &Wanted) -> Files {
    let mut files = Vec::new();
    if let Some(conf) = podman_conf(&w.vars, None) {
        files.push(("quayside-proxy.conf".to_string(), conf.into_bytes()));
    }
    files.extend(w.certs.iter().map(|c| (format!("certs/{}.crt", c.fingerprint), c.pem.clone().into_bytes())));
    Files(files)
}

/// What Podman on Linux gets: Quayside's bundle as `SSL_CERT_FILE`, since writing the system's
/// trust store needs root. A bundle path a config file can't hold as it is stays out.
pub fn podman_native_conf(w: &Wanted) -> Option<String> {
    let bundle = w.bundle.as_ref().filter(|_| !w.certs.is_empty()).map(|p| p.display().to_string()).filter(|p| super::safe(p));
    podman_conf(&w.vars, bundle.as_deref())
}

// ───────────── Scripts ─────────────

/// Reads what Docker Engine's distro has, as root: `key=value` lines.
pub(super) const DOCKER_READ: &str = r#"if [ -d /run/systemd/system ]; then echo systemd=1; else echo systemd=0; fi
if command -v update-ca-certificates >/dev/null 2>&1; then echo trust=debian; elif command -v update-ca-trust >/dev/null 2>&1; then echo trust=fedora; else echo trust=none; fi
echo "pid=$(systemctl show -p MainPID --value docker 2>/dev/null)"
echo "boot=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
n=0
for f in /usr/local/share/ca-certificates/quayside/*.crt /etc/pki/ca-trust/source/anchors/quayside-*.crt; do if [ -e "$f" ]; then n=$((n+1)); fi; done
echo "certs=$n"
if grep -qs '"proxies"' /etc/docker/daemon.json; then echo daemonjson=1; fi
if [ -f /etc/quayside/proxy.stamp ]; then sed 's/^/stamp./' /etc/quayside/proxy.stamp; fi
echo "info=$(docker info --format '{{json .}}' 2>/dev/null | tr -d '\n')"
"#;

/// Writes Docker Engine's files from the archive on stdin, as root. `$1` is `restart` or `keep`,
/// `$2` the digest of what's written.
pub(super) const DOCKER_APPLY: &str = r#"set -e
t=$(mktemp -d)
trap "rm -rf $t" EXIT
tar -xf - -C "$t"
mkdir -p /etc/quayside
if [ -f "$t/proxy.env" ]; then
  install -m 0600 "$t/proxy.env" /etc/quayside/proxy.env
  mkdir -p /etc/systemd/system/docker.service.d
  install -m 0644 "$t/quayside-proxy.conf" /etc/systemd/system/docker.service.d/quayside-proxy.conf
else
  rm -f /etc/quayside/proxy.env /etc/systemd/system/docker.service.d/quayside-proxy.conf
fi
if command -v update-ca-certificates >/dev/null 2>&1; then
  dir=/usr/local/share/ca-certificates/quayside
  if [ -d "$dir" ] || [ -d "$t/certs" ]; then
    rm -rf "$dir"
    if [ -d "$t/certs" ]; then mkdir -p "$dir"; cp "$t"/certs/*.crt "$dir"/; fi
    update-ca-certificates --fresh >/dev/null
  fi
elif command -v update-ca-trust >/dev/null 2>&1; then
  had=0
  for f in /etc/pki/ca-trust/source/anchors/quayside-*.crt; do if [ -e "$f" ]; then had=1; rm -f "$f"; fi; done
  if [ -d "$t/certs" ]; then
    for f in "$t"/certs/*.crt; do cp "$f" "/etc/pki/ca-trust/source/anchors/quayside-${f##*/}"; done
    had=1
  fi
  if [ "$had" = 1 ]; then update-ca-trust extract; fi
fi
systemctl daemon-reload
if [ "$1" = restart ]; then
  systemctl restart docker
  printf 'digest=%s\n' "$2" > /etc/quayside/proxy.stamp
else
  printf 'digest=%s\npid=%s\nboot=%s\n' "$2" "$(systemctl show -p MainPID --value docker)" "$(cat /proc/sys/kernel/random/boot_id)" > /etc/quayside/proxy.stamp
fi
"#;

/// Restarts dockerd after an Apply that didn't, as root. `$1` is the digest it applied.
pub(super) const DOCKER_RESTART: &str = r#"set -e
systemctl restart docker
printf 'digest=%s\n' "$1" > /etc/quayside/proxy.stamp
"#;

/// Reads what a Podman machine has, as its user, through `podman machine ssh`. The machine's shell
/// reads it, so it has no single quotes.
pub(super) const PODMAN_READ: &str = "if [ -f /etc/quayside/proxy.stamp ]; then sed s/^/stamp./ /etc/quayside/proxy.stamp; fi; n=0; for f in /etc/pki/ca-trust/source/anchors/quayside-*.crt; do if [ -e \"$f\" ]; then n=$((n+1)); fi; done; echo certs=$n";

/// Writes a Podman machine's files from the archive on stdin, as root through sudo, then restarts
/// Podman's API service so the next pull reads them. Containers run on without it. `$1` is the
/// digest. Wrapped in single quotes for the machine's shell, so it has none of its own.
pub(super) const PODMAN_APPLY: &str = r#"set -e
t=$(mktemp -d)
trap "rm -rf $t" EXIT
tar -xf - -C "$t"
mkdir -p /etc/quayside /etc/containers/containers.conf.d
if [ -f "$t/quayside-proxy.conf" ]; then
  install -m 0640 -g "$(id -g "${SUDO_USER:-root}")" "$t/quayside-proxy.conf" /etc/containers/containers.conf.d/quayside-proxy.conf
else
  rm -f /etc/containers/containers.conf.d/quayside-proxy.conf
fi
had=0
for f in /etc/pki/ca-trust/source/anchors/quayside-*.crt; do if [ -e "$f" ]; then had=1; rm -f "$f"; fi; done
if [ -d "$t/certs" ]; then
  for f in "$t"/certs/*.crt; do cp "$f" "/etc/pki/ca-trust/source/anchors/quayside-${f##*/}"; done
  had=1
fi
if [ "$had" = 1 ]; then update-ca-trust extract; fi
printf "digest=%s\n" "$1" > /etc/quayside/proxy.stamp
chmod 0644 /etc/quayside/proxy.stamp
systemctl try-restart podman.socket podman.service >/dev/null 2>&1 || true
"#;

/// `wsl` arguments that run one of this module's scripts as root in `distro`; values go in as
/// positional arguments, never into the script.
pub(crate) fn as_root(distro: &str, script: &str, args: &[&str]) -> Vec<String> {
    let mut all = strings(&["-d", distro, "-u", "root", "--exec", "sh", "-c", script, "quayside"]);
    all.extend(args.iter().map(|a| a.to_string()));
    all
}

/// The command a Podman machine's shell runs to apply: the script as root, then a restart of the
/// machine user's own API service, which rootless Podman serves.
pub fn podman_apply_command(digest: &str) -> String {
    format!("sudo sh -c '{PODMAN_APPLY}' quayside {digest} && (systemctl --user try-restart podman.socket podman.service >/dev/null 2>&1 || true)")
}

/// `podman machine ssh` arguments that run `command` in `machine`.
pub(crate) fn machine_ssh(machine: &str, command: String) -> Vec<String> {
    vec!["machine".into(), "ssh".into(), machine.into(), command]
}

// ───────────── Reading what an engine has ─────────────

/// What `DOCKER_READ` printed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockerFacts {
    pub systemd: bool,
    /// `debian`, `fedora` or `none`: which trust store tool the distro has.
    pub trust: String,
    pub pid: String,
    pub boot: String,
    pub certs: usize,
    pub daemon_json: bool,
    pub stamp: Stamp,
    /// What `docker info` says dockerd uses now.
    pub running: Running,
}

/// What Quayside recorded when it last applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub digest: Option<String>,
    /// dockerd's process and the VM's boot when applied without a restart.
    pub pid: Option<String>,
    pub boot: Option<String>,
}

/// The proxy an engine's daemon reports in `docker info`, sign-ins masked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Running {
    pub http: Option<String>,
    pub https: Option<String>,
    pub no_proxy: Option<String>,
    pub os: Option<String>,
    pub name: Option<String>,
}

impl Running {
    pub fn from_info(info: &Value) -> Self {
        let text = |key: &str| info.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        Self { http: text("HttpProxy"), https: text("HttpsProxy"), no_proxy: text("NoProxy"), os: text("OperatingSystem"), name: text("Name") }
    }

    /// The proxy's host and port, the HTTPS one first.
    pub fn host(&self) -> Option<String> {
        self.https.as_deref().or(self.http.as_deref()).and_then(host_of)
    }
}

/// `proxy:8080` from `http://xxxxx:xxxxx@proxy:8080` or `proxy:8080`.
fn host_of(value: &str) -> Option<String> {
    let url = reqwest::Url::parse(&if value.contains("://") { value.to_string() } else { format!("http://{value}") }).ok()?;
    url.host_str().map(|_| crate::http::route::host_port(&url))
}

pub fn parse_docker_facts(out: &str) -> DockerFacts {
    let mut f = DockerFacts::default();
    for line in out.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "systemd" => f.systemd = value == "1",
            "trust" => f.trust = value.to_string(),
            "pid" => f.pid = value.to_string(),
            "boot" => f.boot = value.to_string(),
            "certs" => f.certs = value.parse().unwrap_or(0),
            "daemonjson" => f.daemon_json = value == "1",
            "stamp.digest" => f.stamp.digest = Some(value.to_string()).filter(|v| !v.is_empty()),
            "stamp.pid" => f.stamp.pid = Some(value.to_string()).filter(|v| !v.is_empty() && v != "0"),
            "stamp.boot" => f.stamp.boot = Some(value.to_string()).filter(|v| !v.is_empty()),
            "info" => f.running = serde_json::from_str::<Value>(value).map(|v| Running::from_info(&v)).unwrap_or_default(),
            _ => {}
        }
    }
    f
}

/// Whether the engine's daemon still runs from before Quayside applied without restarting it.
fn still_running(stamp: &Stamp, pid: &str, boot: &str) -> bool {
    stamp.pid.as_deref().is_some_and(|p| p == pid) && stamp.boot.as_deref().is_some_and(|b| b == boot)
}

/// The state of Docker Engine in a WSL distro, from what it has and what Quayside wants for it.
pub fn docker_in_wsl_state(distro: &str, facts: &DockerFacts, wanted: &Wanted, files: &Files) -> EngineNetwork {
    let name = format!("Docker Engine in {distro}");
    let mut n = EngineNetwork::new(EngineKind::Docker, name, ApplyState::NotApplied, "");
    n.proxy = facts.running.host();
    n.certificates = Some(facts.certs);
    n.notes = wanted.notes(true);
    if facts.daemon_json {
        n.state = ApplyState::ReadOnly;
        n.elsewhere = Some(format!("\"proxies\" in /etc/docker/daemon.json in {distro}"));
        n.summary =
            "dockerd takes its proxy from /etc/docker/daemon.json, which wins over the variables Quayside sets. Remove \"proxies\" there to use Quayside's."
                .into();
        n.matches = Some(n.proxy == wanted.proxy);
        return n;
    }
    let want = files.digest();
    let applied = facts.stamp.digest.as_deref() == Some(want.as_str()) || (wanted.is_empty() && facts.stamp.digest.is_none());
    if !facts.systemd && !(wanted.is_empty() && facts.stamp.digest.is_none()) {
        n.state = ApplyState::Unsupported;
        n.summary = format!(
            "{distro} starts Docker Engine without systemd, so Quayside can't give dockerd a proxy. Turn on systemd in {distro}'s /etc/wsl.conf ([boot] systemd=true), restart WSL, then apply."
        );
        return n;
    }
    n.matches = Some(applied);
    if applied && still_running(&facts.stamp, &facts.pid, &facts.boot) {
        n.state = ApplyState::NeedsRestart;
        n.restart = true;
        n.summary = format!("Quayside wrote {} into {distro}. Docker Engine uses them once it restarts.", wanted.describe());
        n.changes = vec![restart_change()];
        return n;
    }
    if applied {
        n.state = ApplyState::Applied;
        n.summary = if wanted.is_empty() {
            match &n.proxy {
                Some(proxy) => format!("Pulls go through {proxy}, from dockerd's own settings. Quayside has no proxy or certificates to add."),
                None => "Pulls connect directly. Quayside has no proxy or certificates to add.".into(),
            }
        } else {
            format!("Pulls go through {}, as Quayside's do.", wanted.describe())
        };
        if wanted.proxy.is_none() && !wanted.certs.is_empty() {
            n.summary = format!("Docker Engine trusts the {}.", wanted.describe());
        }
        return n;
    }
    n.summary = match (&n.proxy, &wanted.proxy) {
        (Some(now), Some(want)) if now != want => format!("Docker Engine pulls through {now}; Quayside uses {want}."),
        (None, Some(want)) => format!("Docker Engine pulls directly; Quayside uses {want}."),
        _ if !wanted.certs.is_empty() && facts.certs != wanted.certs.len() => format!("Docker Engine doesn't trust the {} yet.", wanted.describe()),
        _ if wanted.is_empty() => "Quayside's proxy and certificates are still in Docker Engine. Apply takes them out.".into(),
        _ => format!("Docker Engine doesn't have Quayside's {} yet.", wanted.describe()),
    };
    n.changes = docker_changes(facts, wanted);
    n.restart = true;
    n
}

fn restart_change() -> Change {
    Change {
        kind: ChangeKind::Restart,
        target: "systemctl restart docker".into(),
        detail: "Restarts Docker Engine so it reads them. Running containers stop; ones with a restart policy start again.".into(),
    }
}

fn certificate_list(certs: &[EngineCert]) -> String {
    let names: Vec<&str> = certs.iter().map(|c| c.subject.as_str()).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn docker_changes(facts: &DockerFacts, wanted: &Wanted) -> Vec<Change> {
    let mut changes = Vec::new();
    if wanted.vars.is_empty() {
        if facts.stamp.digest.is_some() {
            changes.push(Change { kind: ChangeKind::Remove, target: DOCKER_DROP_IN.into(), detail: "dockerd stops using Quayside's proxy.".into() });
            changes.push(Change { kind: ChangeKind::Remove, target: DOCKER_ENV.into(), detail: "The proxy variables Quayside wrote.".into() });
        }
    } else {
        let names: Vec<&str> = wanted.vars.iter().map(|(k, _)| *k).filter(|k| k.chars().all(|c| !c.is_ascii_lowercase())).collect();
        changes.push(Change { kind: ChangeKind::Write, target: DOCKER_DROP_IN.into(), detail: format!("Gives dockerd the proxy from {DOCKER_ENV}.") });
        changes.push(Change {
            kind: ChangeKind::Write,
            target: DOCKER_ENV.into(),
            detail: format!(
                "{}, for {}{}. Only root can read it.",
                names.join(", "),
                wanted.proxy.as_deref().unwrap_or("the proxy"),
                if wanted.signed_in { ", with your proxy sign-in" } else { "" }
            ),
        });
    }
    let fedora = facts.trust == "fedora";
    let (place, tool) =
        if fedora { (format!("{FEDORA_CERTS}/quayside-*.crt"), "update-ca-trust") } else { (format!("{DEBIAN_CERTS}/"), "update-ca-certificates") };
    if !wanted.certs.is_empty() {
        changes.push(Change { kind: ChangeKind::Write, target: place, detail: certificate_list(&wanted.certs) });
        changes.push(Change { kind: ChangeKind::Run, target: tool.into(), detail: "Adds them to the distro's trusted certificates.".into() });
    } else if facts.certs > 0 {
        changes.push(Change { kind: ChangeKind::Remove, target: place, detail: "The certificates Quayside added.".into() });
        changes.push(Change { kind: ChangeKind::Run, target: tool.into(), detail: "Takes them out of the distro's trusted certificates.".into() });
    }
    changes.push(Change { kind: ChangeKind::Run, target: "systemctl daemon-reload".into(), detail: "systemd reads the drop-in.".into() });
    changes.push(restart_change());
    changes
}

/// The state of a Podman machine.
pub fn podman_machine_state(machine: &str, stamp: &Stamp, certs: usize, wanted: &Wanted, files: &Files) -> EngineNetwork {
    let mut n = EngineNetwork::new(EngineKind::Podman, format!("Podman machine {machine}"), ApplyState::NotApplied, "");
    n.certificates = Some(certs);
    n.notes = wanted.notes(true);
    let applied = stamp.digest.as_deref() == Some(files.digest().as_str()) || (wanted.is_empty() && stamp.digest.is_none());
    n.matches = Some(applied);
    if applied {
        n.state = ApplyState::Applied;
        n.proxy = wanted.proxy.clone();
        n.summary = if wanted.is_empty() {
            "Pulls connect directly. Quayside has no proxy or certificates to add.".into()
        } else {
            format!("Pulls go through {}, as Quayside's do.", wanted.describe())
        };
        return n;
    }
    n.summary = if wanted.is_empty() {
        "Quayside's proxy and certificates are still in the machine. Apply takes them out.".into()
    } else {
        format!("The machine doesn't have Quayside's {} yet.", wanted.describe())
    };
    if wanted.vars.is_empty() {
        if stamp.digest.is_some() {
            n.changes.push(Change { kind: ChangeKind::Remove, target: PODMAN_CONF.into(), detail: "Podman stops using Quayside's proxy.".into() });
        }
    } else {
        n.changes.push(Change {
            kind: ChangeKind::Write,
            target: PODMAN_CONF.into(),
            detail: format!(
                "Podman pulls and builds through {}{}. Containers don't get it from here.",
                wanted.proxy.as_deref().unwrap_or("the proxy"),
                if wanted.signed_in { ", with your proxy sign-in" } else { "" }
            ),
        });
    }
    if !wanted.certs.is_empty() {
        n.changes.push(Change { kind: ChangeKind::Write, target: format!("{FEDORA_CERTS}/quayside-*.crt"), detail: certificate_list(&wanted.certs) });
        n.changes.push(Change { kind: ChangeKind::Run, target: "update-ca-trust".into(), detail: "Adds them to the machine's trusted certificates.".into() });
    } else if certs > 0 {
        n.changes.push(Change {
            kind: ChangeKind::Remove,
            target: format!("{FEDORA_CERTS}/quayside-*.crt"),
            detail: "The certificates Quayside added.".into(),
        });
    }
    n.changes.push(Change {
        kind: ChangeKind::Restart,
        target: "systemctl restart podman.service".into(),
        detail: "Restarts Podman's API service in the machine so the next pull reads them. Containers keep running.".into(),
    });
    n
}

/// The user's own `containers.conf.d` for Podman on Linux.
pub fn native_conf_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("containers").join("containers.conf.d").join("quayside-proxy.conf"))
}

/// The state of Podman on Linux, from its file and what Quayside wants in it.
pub fn podman_native_state(path: &Path, existing: Option<&str>, wanted: &Wanted) -> EngineNetwork {
    let mut n = EngineNetwork::new(EngineKind::Podman, "Podman", ApplyState::NotApplied, "");
    let want = podman_native_conf(wanted);
    let applied = existing == want.as_deref();
    n.matches = Some(applied);
    n.notes = wanted.notes(false).into_iter().filter(|note| !note.contains("only root")).collect();
    if wanted.signed_in {
        n.notes.push(format!("Your proxy sign-in is written into {}, which only you can read.", path.display()));
    }
    if !wanted.certs.is_empty() && want.as_deref().is_some_and(|c| !c.contains("SSL_CERT_FILE")) {
        n.notes.push("Quayside's data folder has a path a config file can't hold as it is, so Podman doesn't get the added certificates.".into());
    }
    if applied {
        n.state = ApplyState::Applied;
        n.proxy = wanted.proxy.clone();
        n.certificates = Some(if existing.is_some_and(|c| c.contains("SSL_CERT_FILE")) { wanted.certs.len() } else { 0 });
        n.summary = if wanted.is_empty() {
            "Pulls connect directly. Quayside has no proxy or certificates to add.".into()
        } else {
            format!("Pulls go through {}, as Quayside's do.", wanted.describe())
        };
        return n;
    }
    n.summary = if want.is_none() {
        "Quayside's proxy is still in Podman's settings. Apply takes it out.".into()
    } else {
        format!("Podman doesn't have Quayside's {} yet.", wanted.describe())
    };
    n.changes.push(match want {
        Some(_) => Change {
            kind: ChangeKind::Write,
            target: path.display().to_string(),
            detail: format!(
                "Podman pulls and builds through {}{}.",
                wanted.describe(),
                if wanted.certs.is_empty() { "" } else { ", with Quayside's certificate bundle as SSL_CERT_FILE" }
            ),
        },
        None => Change { kind: ChangeKind::Remove, target: path.display().to_string(), detail: "Podman stops using Quayside's proxy.".into() },
    });
    n
}

/// A Docker Engine Quayside doesn't host: what it uses, and where to change it.
pub fn docker_elsewhere_state(running: &Running, context: Option<&str>, wanted: &Wanted) -> EngineNetwork {
    let os = running.os.as_deref().unwrap_or_default();
    let name = running.name.as_deref().unwrap_or_default();
    let mac = cfg!(target_os = "macos");
    let (who, elsewhere, certs) = if os.contains("Docker Desktop") {
        (
            "Docker Desktop".to_string(),
            "Docker Desktop's Settings > Resources > Proxies".to_string(),
            if mac {
                "Docker Desktop trusts the certificates in your keychain."
            } else {
                "Docker Desktop trusts the certificates in Windows' certificate store."
            },
        )
    } else if os.contains("OrbStack") {
        ("OrbStack".into(), "your Mac's network settings, which OrbStack follows".into(), "OrbStack trusts the certificates in your keychain.")
    } else if name.starts_with("colima") {
        ("Colima".into(), "the proxy variables set when you run colima start".into(), "Colima's VM keeps its own trusted certificates.")
    } else if os.contains("Rancher Desktop") || name.contains("rancher-desktop") {
        ("Rancher Desktop".into(), "Rancher Desktop's preferences".into(), "Rancher Desktop keeps its own trusted certificates.")
    } else if let Some(context) = context {
        (format!("Docker Engine ({context})"), format!("the computer the {context} context reaches"), "That engine keeps its own trusted certificates.")
    } else {
        (
            "Docker Engine".to_string(),
            "a systemd drop-in for docker.service, or \"proxies\" in /etc/docker/daemon.json".to_string(),
            "dockerd trusts the system's certificates. Add yours with update-ca-certificates.",
        )
    };
    let mut n = EngineNetwork::new(EngineKind::Docker, who.clone(), ApplyState::ReadOnly, "");
    n.proxy = running.host();
    n.matches = Some(n.proxy == wanted.proxy);
    n.elsewhere = Some(elsewhere);
    // Docker Desktop always reports its own forwarder, which follows the proxy in its settings, or
    // none, so what it pulls through can't be told from here.
    let forwarder = n.proxy.as_deref().is_some_and(|p| p.split(':').next() == Some("http.docker.internal"));
    if forwarder {
        n.proxy = None;
        n.matches = None;
    }
    let pulls = match &n.proxy {
        _ if forwarder => format!("{who} pulls through its own proxy, which follows its proxy settings."),
        Some(proxy) if n.matches == Some(true) => format!("{who} sets its own proxy and pulls through {proxy}, the same as Quayside."),
        Some(proxy) => format!("{who} sets its own proxy and pulls through {proxy}."),
        None => format!("{who} sets its own proxy and pulls directly."),
    };
    n.summary = if wanted.certs.is_empty() { pulls } else { format!("{pulls} {certs}") };
    n
}

/// WSL Containers: its engine runs in a session VM that WSL starts without a proxy.
pub fn wslc_state() -> EngineNetwork {
    let mut n = EngineNetwork::new(
        EngineKind::Wslc,
        EngineKind::Wslc.display_name(),
        ApplyState::Unsupported,
        "WSL Containers has no proxy or certificate setting yet: WSL starts its engine without them, so pulls connect directly. New containers still get both from the switches below.",
    );
    n.notes.push("microsoft/WSL#40981 asks for a proxy setting.".into());
    n
}

/// Apple's containers: Apple's services pull on the Mac, with its proxy settings and keychain.
pub fn apple_state(config: &Config) -> EngineNetwork {
    let mut n = EngineNetwork::new(
        EngineKind::Apple,
        EngineKind::Apple.display_name(),
        ApplyState::ReadOnly,
        "Apple's container services pull with your Mac's proxy settings and trust the certificates in your keychain.",
    );
    n.elsewhere = Some("System Settings > Network, and Keychain Access for certificates".into());
    n.matches = (config.settings.mode == Mode::System && config.env.is_none()).then_some(true);
    n
}

/// Windows containers: the engine is a Windows service, which pulls with the proxy in its own
/// daemon.json and trusts the certificates Windows trusts for the whole PC.
pub fn windows_state() -> EngineNetwork {
    let mut n = EngineNetwork::new(
        EngineKind::WindowsContainers,
        EngineKind::WindowsContainers.display_name(),
        ApplyState::Unsupported,
        "Quayside can't set the Windows engine's proxy yet: it goes in its daemon.json, in a folder only administrators can change. It trusts the certificates Windows trusts for the whole PC.",
    );
    n.elsewhere = Some(format!("{}\\config\\daemon.json, as administrator", super::super::windows::data_root().display()));
    n
}

// ───────────── Status and Apply ─────────────

/// Where Quayside writes for an engine.
enum Host {
    DockerInWsl { distro: String },
    PodmanMachine,
    PodmanNative,
    DockerElsewhere,
    Wslc,
    Apple,
    Windows,
}

fn host_of_backend(backend: &Backend) -> Host {
    match backend.kind {
        EngineKind::Docker => match wsl::distro_of(&backend.prefix) {
            Some(distro) => Host::DockerInWsl { distro: distro.to_string() },
            None => Host::DockerElsewhere,
        },
        EngineKind::Podman if podman::NATIVE => Host::PodmanNative,
        EngineKind::Podman => Host::PodmanMachine,
        EngineKind::Wslc => Host::Wslc,
        EngineKind::Apple => Host::Apple,
        EngineKind::WindowsContainers => Host::Windows,
    }
}

/// How long a status is kept: reading it runs a command in the engine's distro or machine.
const STATUS_TTL: Duration = Duration::from_secs(60);

type Kept = HashMap<EngineKind, (u64, Vec<String>, Instant, EngineNetwork)>;
static STATUS: Mutex<Option<Kept>> = Mutex::new(None);

fn kept(backend: &Backend, generation: u64) -> Option<EngineNetwork> {
    let all = STATUS.lock_safe();
    let (g, prefix, at, status) = all.as_ref()?.get(&backend.kind)?;
    (*g == generation && *prefix == backend.prefix && at.elapsed() < STATUS_TTL).then(|| status.clone())
}

fn keep(backend: &Backend, generation: u64, status: &EngineNetwork) {
    STATUS.lock_safe().get_or_insert_with(HashMap::new).insert(backend.kind, (generation, backend.prefix.clone(), Instant::now(), status.clone()));
}

/// Forgets an engine's kept status, after an Apply or an engine restart.
pub fn forget(kind: EngineKind) {
    if let Some(all) = STATUS.lock_safe().as_mut() {
        all.remove(&kind);
    }
}

/// What Settings > Network last read from an engine, however long ago, for insights that mustn't
/// run anything.
pub fn last_read(kind: EngineKind) -> Option<EngineNetwork> {
    STATUS.lock_safe().as_ref()?.get(&kind).map(|(.., status)| status.clone())
}

/// What Quayside wants every engine to have now, and the settings it came from. Can wait for a
/// proxy lookup, so it runs off the async runtime.
async fn wanted() -> EngineResult<(std::sync::Arc<Config>, Wanted)> {
    tokio::task::spawn_blocking(|| {
        let config = crate::http::config();
        let added: Vec<certs::Cert> = config.roots.iter().filter_map(|der| certs::read(der).ok().map(|info| certs::Cert { der: der.clone(), info })).collect();
        let wanted = Wanted::from_config(&config, &added);
        (config, wanted)
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}

/// The engine's proxy and certificates, kept for a minute unless `refresh`.
pub async fn status(backend: &Backend, refresh: bool) -> EngineNetwork {
    let generation = crate::http::config().generation;
    if !refresh && let Some(status) = kept(backend, generation) {
        return status;
    }
    let status = match wanted().await {
        Ok((config, wanted)) => read(backend, &config, &wanted).await,
        Err(e) => EngineNetwork::failed(backend.kind, backend.kind.display_name(), &e),
    };
    keep(backend, generation, &status);
    status
}

async fn read(backend: &Backend, config: &Config, wanted: &Wanted) -> EngineNetwork {
    match host_of_backend(backend) {
        Host::Wslc => wslc_state(),
        Host::Apple => apple_state(config),
        Host::Windows => windows_state(),
        Host::DockerInWsl { distro } => {
            let name = format!("Docker Engine in {distro}");
            match cli::run(&backend.exe, &as_root(&distro, DOCKER_READ, &[]), QUERY_TIMEOUT).await {
                Ok(out) => docker_in_wsl_state(&distro, &parse_docker_facts(&out), wanted, &docker_files(wanted)),
                Err(e) => EngineNetwork::failed(EngineKind::Docker, name, &e),
            }
        }
        Host::DockerElsewhere => match backend.run(strings(&["info", "--format", "{{json .}}"]), QUERY_TIMEOUT).await {
            Ok(out) => {
                let info: Value = serde_json::from_str(out.trim()).unwrap_or_default();
                let context = backend.prefix.windows(2).find(|w| w[0] == "--context").map(|w| w[1].as_str());
                docker_elsewhere_state(&Running::from_info(&info), context, wanted)
            }
            Err(e) => EngineNetwork::failed(EngineKind::Docker, "Docker Engine", &e),
        },
        Host::PodmanNative => match native_conf_path() {
            Some(path) => {
                let existing = tokio::fs::read_to_string(&path).await.ok();
                podman_native_state(&path, existing.as_deref(), wanted)
            }
            None => EngineNetwork::new(EngineKind::Podman, "Podman", ApplyState::Unsupported, "Quayside couldn't find your home folder for Podman's settings."),
        },
        Host::PodmanMachine => match running_machine(backend).await {
            Ok(machine) => match backend.run(machine_ssh(&machine, PODMAN_READ.into()), QUERY_TIMEOUT).await {
                Ok(out) => {
                    let facts = parse_docker_facts(&out);
                    podman_machine_state(&machine, &facts.stamp, facts.certs, wanted, &podman_machine_files(wanted))
                }
                Err(e) => EngineNetwork::failed(EngineKind::Podman, format!("Podman machine {machine}"), &e),
            },
            Err(e) => EngineNetwork::failed(EngineKind::Podman, "Podman", &e),
        },
    }
}

/// The running Podman machine's name, as `podman machine ssh` takes it.
pub(crate) async fn running_machine(backend: &Backend) -> EngineResult<String> {
    let out = backend.run(strings(&["machine", "list", "--format", "json"]), QUERY_TIMEOUT).await?;
    let machines = podman::machines(&out).map_err(EngineError::Io)?;
    let machine = machines
        .into_iter()
        .find(|m| m.running)
        .ok_or_else(|| EngineError::NotReady { engine: "Podman".into(), detail: "No Podman machine is running.".into() })?;
    if machine.name.is_empty() || !machine.name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(EngineError::InvalidInput(format!("Quayside can't reach a machine named {}.", machine.name)));
    }
    Ok(machine.name)
}

/// Writes Quayside's proxy and certificates into the engine, or takes them out when there are
/// none, and restarts Docker Engine when `restart`. Does nothing when the engine already has them.
pub async fn apply(backend: &Backend, restart: bool) -> EngineResult<EngineNetwork> {
    let (config, wanted) = wanted().await?;
    let before = read(backend, &config, &wanted).await;
    forget(backend.kind);
    let result = match (host_of_backend(backend), before.state) {
        (_, ApplyState::Applied) => Ok(()),
        (Host::DockerInWsl { distro }, ApplyState::NeedsRestart) if restart => {
            let digest = docker_files(&wanted).digest();
            cli::run(&backend.exe, &as_root(&distro, DOCKER_RESTART, &[&digest]), ACTION_TIMEOUT).await.map(drop)
        }
        (_, ApplyState::NeedsRestart) => Ok(()),
        (Host::DockerInWsl { distro }, ApplyState::NotApplied) => {
            let files = docker_files(&wanted);
            let digest = files.digest();
            let archive = files.archive()?;
            let mode = if restart { "restart" } else { "keep" };
            cli::run_with_input(&backend.exe, &as_root(&distro, DOCKER_APPLY, &[mode, &digest]), &archive, ACTION_TIMEOUT).await.map(drop)
        }
        (Host::PodmanMachine, ApplyState::NotApplied) => {
            let machine = running_machine(backend).await?;
            let files = podman_machine_files(&wanted);
            let archive = files.archive()?;
            backend.run_input(machine_ssh(&machine, podman_apply_command(&files.digest())), &archive, ACTION_TIMEOUT).await.map(drop)
        }
        (Host::PodmanNative, ApplyState::NotApplied) => apply_native(&wanted).await,
        (_, _) => Err(EngineError::Unsupported(before.summary.clone())),
    };
    let what = before.name.clone();
    crate::telemetry::outcome(
        "network.engine-applied",
        format_args!("Apply the proxy to {what}"),
        &[("quayside.engine", backend.kind.display_name().into())],
        &result,
    );
    result?;
    if restart && matches!(host_of_backend(backend), Host::DockerInWsl { .. }) {
        wait_for(backend).await;
    }
    Ok(status(backend, true).await)
}

/// Writes or removes Podman on Linux's file, then restarts the user's Podman API service when it
/// runs, so Docker API clients get it too.
pub(super) async fn apply_native(wanted: &Wanted) -> EngineResult<()> {
    let path = native_conf_path().ok_or_else(|| EngineError::Io("Quayside couldn't find your home folder for Podman's settings.".into()))?;
    let want = podman_native_conf(wanted);
    let file = path.clone();
    tokio::task::spawn_blocking(move || match want {
        Some(text) => write_private(&file, text.as_bytes()),
        None => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
    .map_err(|e| EngineError::Io(format!("Couldn't write {}: {e}", path.display())))?;
    if let Some(systemctl) = cli::find_executable("systemctl", &["/usr/bin/systemctl", "/bin/systemctl"]) {
        let _ = cli::capture(&systemctl, &strings(&["--user", "try-restart", "podman.socket", "podman.service"]), QUERY_TIMEOUT).await;
    }
    Ok(())
}

/// Writes a file only its owner can read: it can hold the proxy's sign-in.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::persist::write_atomic(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Waits for Docker Engine to answer after its restart, as the engine restart in Settings does.
async fn wait_for(backend: &Backend) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while backend.fresh_containers().await.is_err() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(750)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::settings::{Locks, NetworkSettings};

    fn wanted(proxy: bool, certs: usize, signed_in: bool) -> Wanted {
        let settings = NetworkSettings { mode: Mode::Manual, http_proxy: "proxy.contoso.com:8080".into(), username: "build".into(), ..Default::default() };
        let config = Config::new(
            settings,
            signed_in.then(|| "p@ss".into()),
            Locks::default(),
            Vec::new(),
            Some(PathBuf::from("/home/me/.local/share/quayside/ca-bundle.pem")),
            &|_| None,
        );
        let added: Vec<certs::Cert> = (0..certs)
            .map(|i| {
                let (root, ..) = certs::tests::root_and_leaf(&format!("Contoso Root {i}"), "registry.test");
                certs::Cert { der: root.der().to_vec(), info: certs::read(root.der()).unwrap() }
            })
            .collect();
        let mut w = Wanted::from_config(&config, &added);
        if !proxy {
            w.vars.clear();
            w.proxy = None;
            w.signed_in = false;
        }
        w
    }

    fn facts(text: &str) -> DockerFacts {
        parse_docker_facts(text)
    }

    #[test]
    fn dockerd_gets_a_drop_in_and_a_root_only_environment_file() {
        let w = wanted(true, 2, true);
        let files = docker_files(&w);
        let names: Vec<&str> = files.0.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.len(), 4);
        assert_eq!(&names[..2], ["proxy.env", "quayside-proxy.conf"]);
        assert!(names[2].starts_with("certs/") && names[2].ends_with(".crt"));
        let env = String::from_utf8(files.0[0].1.clone()).unwrap();
        assert!(env.contains("\nHTTPS_PROXY=http://build:p%40ss@proxy.contoso.com:8080\n"), "{env}");
        assert!(env.contains("\nno_proxy=localhost,127.0.0.1,::1\n"));
        let drop_in = String::from_utf8(files.0[1].1.clone()).unwrap();
        assert!(drop_in.ends_with("[Service]\nEnvironmentFile=-/etc/quayside/proxy.env\n"), "{drop_in}");
        assert!(!drop_in.contains("p%40ss"), "the sign-in stays out of the drop-in, which systemctl shows to anyone");
        assert_eq!(files.digest(), docker_files(&w).digest(), "the same settings give the same digest");
        assert_ne!(files.digest(), docker_files(&wanted(true, 1, true)).digest());
        assert!(docker_files(&wanted(false, 0, false)).0.is_empty(), "nothing to write takes everything out");
    }

    #[test]
    fn the_archive_unpacks_to_the_files() {
        let files = docker_files(&wanted(true, 1, false));
        let archive = files.archive().unwrap();
        let mut tar = tar::Archive::new(archive.as_slice());
        let names: Vec<String> = tar.entries().unwrap().map(|e| e.unwrap().path().unwrap().display().to_string().replace('\\', "/")).collect();
        assert_eq!(names, files.0.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn podman_gets_engine_variables_that_add_to_others() {
        let w = wanted(true, 1, false);
        let conf = podman_conf(&w.vars, None).unwrap();
        assert!(conf.contains("[engine]\nenv = [\"HTTP_PROXY=http://proxy.contoso.com:8080\", "), "{conf}");
        assert!(conf.trim_end().ends_with("{append = true}]"), "{conf}");
        assert!(!conf.contains("[containers]"), "containers get the proxy from Quayside's switch, not from here");
        let native = podman_native_conf(&w).unwrap();
        assert!(native.contains("\"SSL_CERT_FILE=/home/me/.local/share/quayside/ca-bundle.pem\""), "{native}");
        assert_eq!(podman_native_conf(&wanted(false, 0, false)), None);
        let machine = podman_machine_files(&w);
        assert_eq!(machine.0.len(), 2);
        assert!(!String::from_utf8(machine.0[0].1.clone()).unwrap().contains("SSL_CERT_FILE"), "a machine's certificates go in its trust store");
    }

    #[test]
    fn the_podman_command_passes_no_settings_through_the_machines_shell() {
        let command = podman_apply_command("abc123");
        assert!(command.starts_with("sudo sh -c 'set -e\n"));
        assert!(command.contains("' quayside abc123 && (systemctl --user try-restart"));
        assert_eq!(PODMAN_APPLY.matches('\'').count(), 0, "the script sits inside single quotes");
        assert_eq!(PODMAN_READ.matches('\'').count(), 0);
        assert_eq!(machine_ssh("podman-machine-default", "x".into()), ["machine", "ssh", "podman-machine-default", "x"]);
    }

    #[test]
    fn docker_scripts_take_values_as_arguments() {
        let args = as_root("Ubuntu-24.04", DOCKER_APPLY, &["keep", "abc"]);
        assert_eq!(args[..7], ["-d", "Ubuntu-24.04", "-u", "root", "--exec", "sh", "-c"]);
        assert_eq!(args[8..], ["quayside", "keep", "abc"]);
    }

    const READ: &str = "systemd=1\ntrust=debian\npid=812\nboot=6b1d\ncerts=2\nstamp.digest=DIGEST\nstamp.pid=812\nstamp.boot=6b1d\ninfo={\"HttpProxy\":\"http://xxxxx:xxxxx@proxy.contoso.com:8080\",\"HttpsProxy\":\"http://xxxxx:xxxxx@proxy.contoso.com:8080\",\"NoProxy\":\"localhost\",\"Name\":\"ubuntu\"}\n";

    #[test]
    fn reads_what_the_distro_has() {
        let f = facts(READ);
        assert!(f.systemd && !f.daemon_json);
        assert_eq!((f.trust.as_str(), f.pid.as_str(), f.certs), ("debian", "812", 2));
        assert_eq!(f.stamp, Stamp { digest: Some("DIGEST".into()), pid: Some("812".into()), boot: Some("6b1d".into()) });
        assert_eq!(f.running.host().as_deref(), Some("proxy.contoso.com:8080"), "docker info masks the sign-in; the host is what's compared");
        assert_eq!(facts("systemd=0\ninfo=\n").running, Running::default());
    }

    #[test]
    fn a_dockerd_that_hasnt_restarted_since_apply_needs_one() {
        let w = wanted(true, 2, false);
        let files = docker_files(&w);
        let read = READ.replace("DIGEST", &files.digest());
        let n = docker_in_wsl_state("Ubuntu", &facts(&read), &w, &files);
        assert_eq!((n.state, n.restart), (ApplyState::NeedsRestart, true));
        assert_eq!(n.changes, [restart_change()]);
        let restarted = read.replace("pid=812\nboot", "pid=990\nboot");
        assert_eq!(docker_in_wsl_state("Ubuntu", &facts(&restarted), &w, &files).state, ApplyState::Applied);
        let rebooted = read.replace("boot=6b1d\ncerts", "boot=77aa\ncerts");
        assert_eq!(docker_in_wsl_state("Ubuntu", &facts(&rebooted), &w, &files).state, ApplyState::Applied, "a new VM boot started dockerd again");
        let restarted_by_quayside = read.replace("stamp.pid=812\nstamp.boot=6b1d\n", "");
        assert_eq!(docker_in_wsl_state("Ubuntu", &facts(&restarted_by_quayside), &w, &files).state, ApplyState::Applied);
    }

    #[test]
    fn a_changed_setting_needs_applying_with_a_preview() {
        let w = wanted(true, 2, true);
        let n = docker_in_wsl_state("Ubuntu", &facts(READ), &w, &docker_files(&w));
        assert_eq!(n.state, ApplyState::NotApplied);
        assert!(n.restart);
        assert!(
            n.summary.contains("doesn't trust the proxy.contoso.com:8080 and 2 added certificates yet") || n.summary.contains("doesn't have"),
            "{}",
            n.summary
        );
        let targets: Vec<&str> = n.changes.iter().map(|c| c.target.as_str()).collect();
        assert_eq!(
            targets,
            [
                DOCKER_DROP_IN,
                DOCKER_ENV,
                "/usr/local/share/ca-certificates/quayside/",
                "update-ca-certificates",
                "systemctl daemon-reload",
                "systemctl restart docker"
            ]
        );
        assert!(n.changes[1].detail.contains("with your proxy sign-in") && n.changes[1].detail.contains("Only root"));
        assert!(n.changes[2].detail.contains("Contoso Root 0 and Contoso Root 1"));
        assert!(n.notes.iter().any(|note| note.contains("sign-in")));

        let fedora = facts(&READ.replace("trust=debian", "trust=fedora"));
        let n = docker_in_wsl_state("Fedora", &fedora, &w, &docker_files(&w));
        assert!(n.changes.iter().any(|c| c.target == "update-ca-trust"));
    }

    #[test]
    fn taking_everything_out_is_a_change_too() {
        let none = wanted(false, 0, false);
        let n = docker_in_wsl_state("Ubuntu", &facts(READ), &none, &docker_files(&none));
        assert_eq!(n.state, ApplyState::NotApplied);
        assert!(n.changes.iter().any(|c| c.kind == ChangeKind::Remove && c.target == DOCKER_DROP_IN));
        let clean = docker_in_wsl_state("Ubuntu", &facts("systemd=1\ntrust=debian\ncerts=0\ninfo={}\n"), &none, &docker_files(&none));
        assert_eq!(clean.state, ApplyState::Applied);
        assert_eq!(clean.summary, "Pulls connect directly. Quayside has no proxy or certificates to add.");
    }

    #[test]
    fn without_systemd_or_with_daemon_json_quayside_says_why() {
        let w = wanted(true, 0, false);
        let n = docker_in_wsl_state("Debian", &facts("systemd=0\ntrust=debian\ninfo={}\n"), &w, &docker_files(&w));
        assert_eq!(n.state, ApplyState::Unsupported);
        assert!(n.summary.contains("[boot] systemd=true"));
        let n = docker_in_wsl_state("Ubuntu", &facts(&format!("{READ}daemonjson=1\n")), &w, &docker_files(&w));
        assert_eq!(n.state, ApplyState::ReadOnly);
        assert!(n.elsewhere.unwrap().contains("daemon.json"));
    }

    #[test]
    fn hosts_quayside_doesnt_run_say_where_to_change_them() {
        let w = wanted(true, 1, false);
        let desktop = Running {
            https: Some("http://proxy.contoso.com:8080".into()),
            os: Some("Docker Desktop".into()),
            name: Some("docker-desktop".into()),
            ..Default::default()
        };
        let n = docker_elsewhere_state(&desktop, None, &w);
        assert_eq!((n.name.as_str(), n.state, n.matches), ("Docker Desktop", ApplyState::ReadOnly, Some(true)));
        assert!(n.summary.contains("the same as Quayside") && n.summary.contains("certificate store") || n.summary.contains("keychain"), "{}", n.summary);
        assert!(n.elsewhere.unwrap().contains("Resources > Proxies"));
        let native = docker_elsewhere_state(&Running { os: Some("Ubuntu 24.04 LTS".into()), ..Default::default() }, None, &w);
        assert_eq!((native.matches, native.proxy), (Some(false), None));
        assert!(native.summary.contains("pulls directly"));
        let remote = docker_elsewhere_state(&Running::default(), Some("build01"), &w);
        assert_eq!(remote.name, "Docker Engine (build01)");

        // What Docker Desktop 29 reports, whatever its own proxy setting is.
        let info = serde_json::json!({ "OperatingSystem": "Docker Desktop", "Name": "docker-desktop", "HttpProxy": "http.docker.internal:3128", "HttpsProxy": "http.docker.internal:3128", "NoProxy": "hubproxy.docker.internal" });
        let forwarder = docker_elsewhere_state(&Running::from_info(&info), None, &w);
        assert_eq!(
            (forwarder.state, forwarder.matches, forwarder.proxy),
            (ApplyState::ReadOnly, None, None),
            "its forwarder says nothing about its upstream proxy"
        );
        assert!(forwarder.summary.starts_with("Docker Desktop pulls through its own proxy, which follows its proxy settings."), "{}", forwarder.summary);
    }

    #[test]
    fn podman_machines_and_podman_on_linux() {
        let w = wanted(true, 1, true);
        let files = podman_machine_files(&w);
        let fresh = podman_machine_state("podman-machine-default", &Stamp::default(), 0, &w, &files);
        assert_eq!((fresh.state, fresh.restart), (ApplyState::NotApplied, false), "Podman's API restarts without stopping containers");
        assert!(fresh.changes.last().unwrap().detail.contains("Containers keep running"));
        let done = podman_machine_state("podman-machine-default", &Stamp { digest: Some(files.digest()), ..Default::default() }, 1, &w, &files);
        assert_eq!(done.state, ApplyState::Applied);

        let path = PathBuf::from("/home/me/.config/containers/containers.conf.d/quayside-proxy.conf");
        let want = podman_native_conf(&w);
        assert_eq!(podman_native_state(&path, want.as_deref(), &w).state, ApplyState::Applied);
        let stale = podman_native_state(&path, Some("# older"), &w);
        assert_eq!(stale.state, ApplyState::NotApplied);
        assert!(stale.notes.iter().any(|n| n.contains("only you can read")));
        assert_eq!(podman_native_state(&path, None, &wanted(false, 0, false)).state, ApplyState::Applied);
    }

    #[test]
    fn wsl_containers_and_apple_say_what_they_use() {
        assert_eq!(wslc_state().state, ApplyState::Unsupported);
        assert!(wslc_state().notes[0].contains("40981"));
        let system = Config::new(NetworkSettings::default(), None, Locks::default(), Vec::new(), None, &|_| None);
        assert_eq!(apple_state(&system).matches, Some(true));
        let manual = Config::new(
            NetworkSettings { mode: Mode::Manual, http_proxy: "p:1".into(), ..Default::default() },
            None,
            Locks::default(),
            Vec::new(),
            None,
            &|_| None,
        );
        assert_eq!(apple_state(&manual).matches, None);
    }

    #[test]
    fn a_loopback_proxy_is_flagged_for_engines_in_a_vm() {
        let settings = NetworkSettings { mode: Mode::Manual, http_proxy: "http://127.0.0.1:3128".into(), ..Default::default() };
        let w = Wanted::from_config(&Config::new(settings, None, Locks::default(), Vec::new(), None, &|_| None), &[]);
        assert!(w.loopback);
        assert!(w.notes(true).iter().any(|n| n.contains("mirrored networking")));
        assert!(w.notes(false).is_empty());
    }
}
