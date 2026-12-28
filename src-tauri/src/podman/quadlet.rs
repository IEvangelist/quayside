//! Quadlet: Podman's systemd generator, which turns `.container`, `.pod`, `.kube`, `.volume`,
//! `.network`, `.image` and `.build` files into services. Quayside lists the units in Podman's
//! folder for them with systemd's view of each, writes a `.container` unit from a container's
//! settings, and starts, stops, restarts and removes units through systemctl.
//!
//! Rootless Podman reads `~/.config/containers/systemd` and runs units with `systemctl --user`;
//! rootful Podman reads `/etc/containers/systemd` and runs them as system services. On Linux that's
//! this computer. Elsewhere it's the running Podman machine, reached with `podman machine ssh`,
//! through `sudo` for a rootful machine (Quayside makes its machines rootful).
//!
//! Each step is a fixed POSIX shell script that takes its values as positional arguments, so
//! nothing typed becomes shell code: `sh -c SCRIPT quayside ARGS` on Linux, and the same line,
//! single-quoted, for the machine's shell, with each value first checked to a safe set of
//! characters. A unit file's text goes on stdin, so its environment values never appear in a
//! command line or the call log.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{NATIVE, object_name, quadlet_support, require, text};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType, QUERY_TIMEOUT, cli,
        cli::operand,
        error::{EngineError, EngineResult},
        gpus,
        model::*,
        ops::{Source, source},
        strings,
    },
    locks::LockExt,
    timeline::{self, Actor, Expect, Target},
};

/// How long a found host and its systemd status are reused.
const STATUS_TTL: Duration = Duration::from_secs(60);
/// `systemctl start` waits for the container, which may pull its image first.
const START_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The first line of every unit Quayside writes.
pub const MARK: &str = "# Written by Quayside";
/// Unit file kinds Quadlet reads.
pub const KINDS: [&str; 7] = ["container", "pod", "kube", "volume", "network", "image", "build"];

const ROOTFUL_LOCAL: &str = "Podman runs as root here, and Quayside writes rootful Quadlet units only when it runs as root too. Use rootless Podman, or write the unit in /etc/containers/systemd yourself.";

/// Where Quadlet units live and run.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Host {
    /// This Linux computer: the user's units, or the system's for rootful Podman run as root.
    Local { system: bool },
    /// Inside a Podman machine; `system` for a rootful one.
    Machine { name: String, system: bool },
}

impl Host {
    pub fn system(&self) -> bool {
        match self {
            Host::Local { system } | Host::Machine { system, .. } => *system,
        }
    }

    pub fn scope(&self) -> &'static str {
        if self.system() { "system" } else { "user" }
    }

    /// Where, as the end of a sentence: "on this computer", "in the Podman machine podman-machine-default".
    pub fn place(&self) -> String {
        match self {
            Host::Local { .. } => "on this computer".into(),
            Host::Machine { name, .. } => format!("in the Podman machine {name}"),
        }
    }
}

// ───────────── The scripts ─────────────
// None of them has a single quote: in a machine, each is single-quoted for the machine's shell.

/// Whether systemd runs, where the units go, and whether Podman's generator is set up for it. `$1`
/// is the scope.
pub const STATUS: &str = r#"if [ -d /run/systemd/system ]; then echo systemd=1; else echo systemd=0; fi
if [ "$1" = user ]; then
  echo "dir=${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd"
  echo "manager=$(systemctl --user is-system-running 2>/dev/null)"
  g=podman-user-generator
  for d in /etc/systemd/user-generators /usr/local/lib/systemd/user-generators /usr/lib/systemd/user-generators /lib/systemd/user-generators; do
    if [ -e "$d/$g" ]; then echo "generator=$d/$g"; break; fi
  done
else
  echo dir=/etc/containers/systemd
  echo "manager=$(systemctl is-system-running 2>/dev/null)"
  g=podman-system-generator
  for d in /etc/systemd/system-generators /usr/local/lib/systemd/system-generators /usr/lib/systemd/system-generators /lib/systemd/system-generators; do
    if [ -e "$d/$g" ]; then echo "generator=$d/$g"; break; fi
  done
fi
"#;

/// Every unit file (up to 64 KB of each) and systemd's state for the service it makes. `$1` is the scope.
pub const LIST: &str = r#"if [ "$1" = user ]; then u=--user; d="${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd"; else u=; d=/etc/containers/systemd; fi
echo "dir=$d"
[ -d "$d" ] || exit 0
s=
for f in "$d"/*.container "$d"/*.pod "$d"/*.kube "$d"/*.volume "$d"/*.network "$d"/*.image "$d"/*.build; do
  [ -f "$f" ] || continue
  b=${f##*/}
  case "$b" in *[!A-Za-z0-9_.@-]*) continue;; esac
  n=${b%.*}
  case "$b" in
    *.container|*.kube) s="$s $n.service";;
    *.pod) s="$s $n-pod.service";;
    *) s="$s $n-${b##*.}.service";;
  esac
  echo "==> file $b"
  head -c 65536 "$f"
  echo
  echo "<== quayside"
done
if [ -n "$s" ]; then
  echo "==> systemctl"
  systemctl $u show -p Id -p Description -p LoadState -p ActiveState -p SubState -p Result -p ActiveEnterTimestamp -- $s
fi
"#;

/// Writes the unit on stdin to `$2`, through a temporary file so a half-written unit never loads.
pub const WRITE: &str = r#"set -e
if [ "$1" = user ]; then d="${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd"; else d=/etc/containers/systemd; fi
mkdir -p "$d"
t="$d/.$2.quayside"
cat > "$t"
mv -f "$t" "$d/$2"
echo "path=$d/$2"
"#;

/// Removes the unit file `$2`.
pub const REMOVE: &str = r#"if [ "$1" = user ]; then d="${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd"; else d=/etc/containers/systemd; fi
rm -f "$d/$2"
"#;

/// systemctl for the scope, with the rest of the arguments.
pub const SYSTEMCTL: &str = r#"if [ "$1" = user ]; then u=--user; else u=; fi
shift
systemctl $u "$@"
"#;

/// The last lines a service logged, for a start that failed.
pub const JOURNAL: &str = r#"if [ "$1" = user ]; then u=--user; else u=; fi
journalctl $u -u "$2" -n 25 --no-pager -o cat 2>/dev/null
true
"#;

/// What Podman's generator says is wrong with the units: its errors alone. `$2` is the generator.
pub const DRYRUN: &str = r#"if [ "$1" = user ]; then "$2" -dryrun -user 2>&1 >/dev/null; else "$2" -dryrun 2>&1 >/dev/null; fi
true
"#;

/// A value that may go into the machine's shell, single-quoted: nothing the shell reads as code.
fn shell_safe(value: &str) -> EngineResult<&str> {
    let ok = !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_.@-/:=".contains(c));
    if ok { Ok(value) } else { Err(EngineError::InvalidInput(format!("“{value}” can't be passed to the Podman machine."))) }
}

/// The arguments that run `script` with `args` where `host` keeps its units: `sh` itself on this
/// computer, or `podman machine ssh` for a machine.
pub fn script_args(host: &Host, script: &str, args: &[&str]) -> EngineResult<Vec<String>> {
    match host {
        Host::Local { .. } => {
            let mut all = vec!["-c".to_string(), script.to_string(), "quayside".into()];
            all.extend(args.iter().map(|a| a.to_string()));
            Ok(all)
        }
        Host::Machine { name, system } => {
            let mut quoted = Vec::with_capacity(args.len());
            for a in args {
                quoted.push(format!("'{}'", shell_safe(a)?));
            }
            let sudo = if *system { "sudo " } else { "" };
            let command = format!("{sudo}sh -c '{script}' quayside {}", quoted.join(" "));
            Ok(vec!["machine".into(), "ssh".into(), operand(name, "machine")?, command])
        }
    }
}

impl Backend {
    async fn on_host(&self, host: &Host, script: &str, args: &[&str], input: Option<&[u8]>, timeout: Duration) -> EngineResult<String> {
        let all = script_args(host, script, args)?;
        match (host, input) {
            (Host::Local { .. }, Some(bytes)) => cli::run_with_input(Path::new("sh"), &all, bytes, timeout).await,
            (Host::Local { .. }, None) => cli::run(Path::new("sh"), &all, timeout).await,
            (Host::Machine { .. }, Some(bytes)) => self.run_input(all, bytes, timeout).await,
            (Host::Machine { .. }, None) => self.run(all, timeout).await,
        }
    }
}

// ───────────── Where, and whether ─────────────

/// Whether Quadlet units can run, and where they live.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuadletStatus {
    #[serde(flatten)]
    pub support: Support,
    pub host: Option<Host>,
    /// `user` or `system`.
    pub scope: String,
    /// The folder units are read from.
    pub dir: Option<String>,
    /// Podman's generator, which systemd runs to turn units into services.
    pub generator: Option<String>,
}

impl QuadletStatus {
    fn unsupported(reason: String, host: Option<Host>) -> Self {
        let scope = host.as_ref().map_or("user", Host::scope).to_string();
        QuadletStatus { support: Support::Unsupported { reason }, host, scope, dir: None, generator: None }
    }
}

/// What `STATUS` printed, read for `host`.
pub fn parse_status(out: &str, host: &Host) -> QuadletStatus {
    let values: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    let place = host.place();
    let manager = values.get("manager").copied().unwrap_or_default();
    let generator = values.get("generator").filter(|g| !g.is_empty()).map(|g| g.to_string());
    let reason = if values.get("systemd") != Some(&"1") {
        Some(format!("systemd isn't running {place}, so nothing there can run Quadlet units."))
    } else if !matches!(manager, "running" | "degraded" | "starting" | "initializing") {
        Some(if host.system() {
            format!("systemd isn't ready {place} (it says “{}”), so it can't run Quadlet units yet.", if manager.is_empty() { "unknown" } else { manager })
        } else {
            format!(
                "systemd's user manager isn't running for you {place}, so it can't run Quadlet units. Log in to a desktop session, or keep it running with loginctl enable-linger."
            )
        })
    } else if generator.is_none() {
        Some(format!(
            "Podman's Quadlet generator isn't set up for systemd {place}, so .container files don't become services. The Podman package from your Linux distribution sets it up."
        ))
    } else {
        None
    };
    QuadletStatus {
        support: reason.map_or(Support::Available, |reason| Support::Unsupported { reason }),
        host: Some(host.clone()),
        scope: host.scope().into(),
        dir: values.get("dir").filter(|d| !d.is_empty()).map(|d| d.to_string()),
        generator,
    }
}

/// Whether this process runs as root, which writing system units on Linux needs.
fn running_as_root() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(2)).map(|uid| uid == "0"))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

static STATUS_CACHE: LazyLock<Mutex<HashMap<String, (Instant, QuadletStatus)>>> = LazyLock::new(Default::default);

fn cache_key(b: &Backend) -> String {
    format!("{}|{}", b.exe.display(), b.prefix.join(" "))
}

impl Backend {
    /// Where Podman keeps its containers: this computer for rootless Podman on Linux, or the
    /// running machine, rootful or not. Fails with the reason when units can't go there, as on a
    /// remote engine, whose units belong to its host.
    async fn quadlet_host(&self) -> EngineResult<Result<Host, String>> {
        require(quadlet_support(self.kind))?;
        if self.remote().is_some() {
            return Ok(Err(match crate::engine::remote::refusal(self, super::QUADLET) {
                Some(EngineError::Unsupported(reason)) => reason,
                _ => "Quayside writes systemd units only for Podman on this computer or in its machine.".into(),
            }));
        }
        let info = self.run(strings(&["info", "--format", "json"]), QUERY_TIMEOUT).await?;
        let info: Value = serde_json::from_str(info.trim()).unwrap_or_default();
        let rootless = info.pointer("/host/security/rootless").and_then(Value::as_bool).unwrap_or(true);
        if NATIVE {
            if !rootless && !running_as_root() {
                return Ok(Err(ROOTFUL_LOCAL.into()));
            }
            return Ok(Ok(Host::Local { system: !rootless }));
        }
        let out = self.run(strings(&["machine", "list", "--format", "json"]), QUERY_TIMEOUT).await?;
        let machines = crate::engine::podman_machines(&out).map_err(|message| EngineError::Command { message, detail: None })?;
        match machines.into_iter().find(|m| m.running) {
            Some(machine) => Ok(Ok(Host::Machine { name: machine.name, system: !rootless })),
            None => Ok(Err("Start the Podman machine to use Quadlet units.".into())),
        }
    }

    /// Whether Quadlet units can run here, and where they go. Kept for a minute.
    pub async fn quadlet_status(&self, fresh: bool) -> EngineResult<QuadletStatus> {
        let key = cache_key(self);
        let cached = STATUS_CACHE.lock_safe().get(&key).filter(|(at, _)| at.elapsed() < STATUS_TTL).map(|(_, s)| s.clone());
        if let Some(status) = cached.filter(|_| !fresh) {
            return Ok(status);
        }
        let status = match self.quadlet_host().await? {
            Err(reason) => QuadletStatus::unsupported(reason, None),
            Ok(host) => {
                let out = self.on_host(&host, STATUS, &[host.scope()], None, QUERY_TIMEOUT).await?;
                parse_status(&out, &host)
            }
        };
        STATUS_CACHE.lock_safe().insert(key, (Instant::now(), status.clone()));
        Ok(status)
    }

    /// The host, once units are known to run there.
    async fn ready_host(&self) -> EngineResult<(Host, QuadletStatus)> {
        let status = self.quadlet_status(false).await?;
        require(status.support.clone())?;
        let host = status.host.clone().ok_or_else(|| EngineError::Unsupported("Quayside couldn't tell where Podman keeps its containers.".into()))?;
        Ok((host, status))
    }
}

// ───────────── The units ─────────────

/// systemd's view of a unit's service.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnitState {
    /// `loaded`, `not-found` (the generator made no service: the file has an error), `error`.
    pub load: String,
    /// `active`, `inactive`, `failed`, `activating`, `deactivating`.
    pub active: String,
    pub sub: String,
    /// `success`, or why it last failed: `exit-code`, `timeout` and the like.
    pub result: String,
    /// When it last started, as systemd writes it.
    pub since: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuadletUnit {
    /// The unit file: `web.container`.
    pub file: String,
    /// `container`, `pod`, `kube`, `volume`, `network`, `image` or `build`.
    pub kind: String,
    /// The service systemd runs: `web.service`.
    pub service: String,
    pub description: Option<String>,
    pub image: Option<String>,
    /// The container it runs: `ContainerName=`, or Quadlet's `systemd-<name>`.
    pub container: Option<String>,
    pub pod: Option<String>,
    pub ports: Vec<String>,
    /// It starts at login (or at boot, for system units): its `[Install]` has `WantedBy=`.
    pub at_login: bool,
    pub by_quayside: bool,
    pub state: UnitState,
    /// The file as it is, up to 64 KB.
    pub text: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuadletList {
    pub dir: String,
    pub units: Vec<QuadletUnit>,
}

/// A unit file's keys, by `[Section]`: the last value of each, and every value for keys that repeat.
pub fn sections(text: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            out.entry(section.clone()).or_default().push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

fn last<'a>(s: &'a HashMap<String, Vec<(String, String)>>, section: &str, key: &str) -> Option<&'a str> {
    s.get(section)?.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.trim_matches('"')).filter(|v| !v.is_empty())
}

fn all<'a>(s: &'a HashMap<String, Vec<(String, String)>>, section: &str, key: &str) -> Vec<&'a str> {
    s.get(section).map(|l| l.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()).unwrap_or_default()
}

/// The service Quadlet makes for a unit file: `web.container` → `web.service`, `db.volume` →
/// `db-volume.service`, `shop.pod` → `shop-pod.service`.
pub fn service_of(file: &str) -> Option<String> {
    let (base, kind) = file.rsplit_once('.')?;
    match kind {
        "container" | "kube" => Some(format!("{base}.service")),
        k if KINDS.contains(&k) => Some(format!("{base}-{k}.service")),
        _ => None,
    }
}

/// A unit file's name, checked: a letter or number first, then letters, numbers, `_ . @ -`, and
/// one of Quadlet's extensions.
pub fn unit_file(file: &str) -> EngineResult<String> {
    let file = file.trim();
    let kind = file.rsplit_once('.').map(|(_, k)| k).unwrap_or_default();
    let ok = file.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && file.chars().all(|c| c.is_ascii_alphanumeric() || "_.@-".contains(c))
        && file.len() <= 200
        && KINDS.contains(&kind);
    if ok { Ok(file.to_string()) } else { Err(EngineError::InvalidInput(format!("“{file}” isn't a Quadlet unit file."))) }
}

/// What `LIST` printed.
pub fn parse_list(out: &str) -> QuadletList {
    let mut list = QuadletList::default();
    let mut file: Option<(String, String)> = None;
    let mut states: HashMap<String, UnitState> = HashMap::new();
    let mut in_states = false;
    let mut block: HashMap<String, String> = HashMap::new();
    let end_block = |block: &mut HashMap<String, String>, states: &mut HashMap<String, UnitState>| {
        if let Some(id) = block.get("Id").cloned() {
            let get = |k: &str| block.get(k).cloned().unwrap_or_default();
            let since = block.get("ActiveEnterTimestamp").filter(|t| !t.is_empty() && *t != "n/a").cloned();
            states.insert(id, UnitState { load: get("LoadState"), active: get("ActiveState"), sub: get("SubState"), result: get("Result"), since });
        }
        block.clear();
    };
    for line in out.lines() {
        if let Some((name, text)) = file.as_mut() {
            if line == "<== quayside" {
                let text = text.trim_end_matches('\n').to_string();
                list.units.push(unit(name, text));
                file = None;
            } else {
                text.push_str(line);
                text.push('\n');
            }
            continue;
        }
        if let Some(name) = line.strip_prefix("==> file ") {
            file = Some((name.trim().to_string(), String::new()));
        } else if line == "==> systemctl" {
            in_states = true;
        } else if in_states {
            if line.trim().is_empty() {
                end_block(&mut block, &mut states);
            } else if let Some((k, v)) = line.split_once('=') {
                block.insert(k.to_string(), v.to_string());
            }
        } else if let Some(dir) = line.strip_prefix("dir=") {
            list.dir = dir.trim().to_string();
        }
    }
    end_block(&mut block, &mut states);
    for u in &mut list.units {
        if let Some(state) = states.remove(&u.service) {
            u.state = state;
        }
    }
    list.units.sort_by(|a, b| a.file.cmp(&b.file));
    list
}

fn unit(file: &str, text: String) -> QuadletUnit {
    let s = sections(&text);
    let kind = file.rsplit_once('.').map(|(_, k)| k.to_string()).unwrap_or_default();
    let base = file.rsplit_once('.').map_or(file, |(b, _)| b);
    let section = match kind.as_str() {
        "container" => "Container",
        "pod" => "Pod",
        "kube" => "Kube",
        "volume" => "Volume",
        "network" => "Network",
        "image" => "Image",
        _ => "Build",
    };
    let service = last(&s, section, "ServiceName").map(|n| format!("{n}.service")).or_else(|| service_of(file)).unwrap_or_default();
    QuadletUnit {
        file: file.to_string(),
        service,
        description: last(&s, "Unit", "Description").map(str::to_string),
        image: last(&s, section, "Image").or_else(|| last(&s, section, "Yaml")).map(str::to_string),
        container: (kind == "container").then(|| last(&s, "Container", "ContainerName").map_or_else(|| format!("systemd-{base}"), str::to_string)),
        pod: last(&s, "Container", "Pod").map(str::to_string),
        ports: all(&s, section, "PublishPort").into_iter().map(str::to_string).collect(),
        at_login: !all(&s, "Install", "WantedBy").iter().all(|v| v.trim().is_empty()),
        by_quayside: text.trim_start().starts_with(MARK),
        state: UnitState::default(),
        kind,
        text,
    }
}

// ───────────── Writing a unit from a container ─────────────

/// `$` and `%` as systemd reads them back literally: Quadlet copies values into `ExecStart`, where
/// systemd expands `$VAR` and `%` specifiers.
fn literal(value: &str) -> String {
    value.replace('%', "%%").replace('$', "$$")
}

/// One word of a key Quadlet splits into words (Exec, Environment, Label, PodmanArgs), quoted with
/// C-style escapes when it has spaces, quotes, backslashes or control characters.
pub fn word(value: &str) -> String {
    let value = literal(value);
    let plain = !value.is_empty() && !value.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\'' || c == '\\');
    if plain {
        return value;
    }
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A `.container` unit that runs a container with `source`'s settings under its name. Returns the
/// text and what the unit can't keep.
pub fn container_unit(source: &Source, kind: EngineKind, system: bool, at_login: bool, date: &str) -> (String, Vec<String>) {
    let spec = &source.spec;
    let name = &source.name;
    let mut left_out: Vec<String> = source.left_out.clone();
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut podman_args: Vec<String> = Vec::new();
    let mut one = |key: &str, value: &str, keys: &mut Vec<(String, String)>| {
        if value.chars().any(char::is_control) {
            left_out.push(format!("{key}: its value has a line break, which a unit file can't hold."));
        } else {
            keys.push((key.to_string(), literal(value)));
        }
    };
    one("ContainerName", name, &mut keys);
    one("Image", &spec.image, &mut keys);
    for p in &spec.ports {
        let ip = p.host_ip.as_deref().map(|ip| if ip.contains(':') { format!("[{ip}]:") } else { format!("{ip}:") }).unwrap_or_default();
        let host = p.host_port.map(|h| h.to_string()).unwrap_or_default();
        let mapping = if ip.is_empty() && host.is_empty() {
            format!("{}/{}", p.container_port, p.protocol)
        } else {
            format!("{ip}{host}:{}/{}", p.container_port, p.protocol)
        };
        one("PublishPort", &mapping, &mut keys);
    }
    for v in &spec.volumes {
        let mode = if v.read_only { ":ro" } else { "" };
        let value = if v.source.trim().is_empty() { v.target.clone() } else { format!("{}:{}{mode}", v.source, v.target) };
        one("Volume", &value, &mut keys);
    }
    for t in &spec.tmpfs {
        one("Tmpfs", t, &mut keys);
    }
    for n in spec.network.iter().chain(&source.networks) {
        one("Network", n, &mut keys);
    }
    for a in &spec.network_aliases {
        one("NetworkAlias", a, &mut keys);
    }
    if let Some(h) = &spec.hostname {
        one("HostName", h, &mut keys);
    }
    if let Some(user) = &spec.user {
        match user.split_once(':') {
            Some((u, g)) => {
                one("User", u, &mut keys);
                one("Group", g, &mut keys);
            }
            None => one("User", user, &mut keys),
        }
    }
    if let Some(w) = &spec.workdir {
        one("WorkingDir", w, &mut keys);
    }
    for e in &spec.env {
        keys.push(("Environment".into(), word(&format!("{}={}", e.key, e.value))));
    }
    for l in &spec.labels {
        keys.push(("Label".into(), word(&format!("{}={}", l.key, l.value))));
    }
    if let Some(entrypoint) = &spec.entrypoint {
        one("Entrypoint", entrypoint, &mut keys);
    }
    if let Some(args) = spec.args.as_ref().filter(|a| !a.is_empty()) {
        keys.push(("Exec".into(), args.iter().map(|a| word(a)).collect::<Vec<_>>().join(" ")));
    }
    if let Some(health) = &spec.health {
        if health.disable {
            one("HealthCmd", "none", &mut keys);
        } else if let Some(command) = &health.command {
            one("HealthCmd", command, &mut keys);
            for (key, value) in [("HealthInterval", &health.interval), ("HealthTimeout", &health.timeout), ("HealthStartPeriod", &health.start_period)] {
                if let Some(v) = value {
                    one(key, v, &mut keys);
                }
            }
            if let Some(r) = health.retries {
                one("HealthRetries", &r.to_string(), &mut keys);
            }
        }
    }
    for d in &spec.dns {
        one("DNS", d, &mut keys);
    }
    for d in &spec.dns_search {
        one("DNSSearch", d, &mut keys);
    }
    for d in &spec.dns_options {
        one("DNSOption", d, &mut keys);
    }
    for (h, ip) in &spec.extra_hosts {
        one("AddHost", &format!("{h}:{ip}"), &mut keys);
    }
    for c in &spec.cap_add {
        one("AddCapability", c, &mut keys);
    }
    for c in &spec.cap_drop {
        one("DropCapability", c, &mut keys);
    }
    for d in &spec.devices {
        one("AddDevice", d, &mut keys);
    }
    for (k, v) in &spec.sysctls {
        one("Sysctl", &format!("{k}={v}"), &mut keys);
    }
    for (n, soft, hard) in &spec.ulimits {
        one("Ulimit", &format!("{n}={soft}:{hard}"), &mut keys);
    }
    if spec.init {
        one("RunInit", "true", &mut keys);
    }
    if spec.read_only {
        one("ReadOnly", "true", &mut keys);
    }
    if let Some(s) = &spec.stop_signal {
        one("StopSignal", s, &mut keys);
    }
    if let Some(t) = spec.stop_timeout {
        one("StopTimeout", &t.to_string(), &mut keys);
    }
    if let Some(s) = &spec.shm_size {
        one("ShmSize", s, &mut keys);
    }
    for s in &spec.secrets {
        let target = s.target.as_deref().filter(|t| !t.trim().is_empty());
        let value = match (s.env, target) {
            (true, t) => format!("{},type=env,target={}", s.name, t.unwrap_or(&s.name)),
            (false, Some(t)) => format!("{},type=mount,target={t}", s.name),
            (false, None) => s.name.clone(),
        };
        one("Secret", &value, &mut keys);
    }
    if let Some(cpus) = spec.cpus {
        podman_args.push(format!("--cpus={}", (cpus * 1000.0).round() / 1000.0));
    }
    if let Some(memory) = spec.memory_bytes {
        podman_args.push(format!("--memory={}m", memory.div_ceil(1024 * 1024)));
    }
    if spec.privileged {
        podman_args.push("--privileged".into());
    }
    for o in &spec.security_opt {
        podman_args.push(format!("--security-opt={o}"));
    }
    if let Some(d) = &spec.domainname {
        podman_args.push(format!("--domainname={d}"));
    }
    if let Some(r) = &spec.runtime {
        podman_args.push(format!("--runtime={r}"));
    }
    if let Some(p) = &spec.platform {
        podman_args.push(format!("--platform={p}"));
    }
    if spec.tty {
        podman_args.push("--tty".into());
    }
    if spec.interactive {
        podman_args.push("--interactive".into());
    }
    match gpus::args(kind, &spec.gpus, spec.gpu_driver) {
        Ok(flags) => podman_args.extend(flags),
        Err(e) => left_out.push(format!("Its GPUs: {e}")),
    }
    if !podman_args.is_empty() {
        keys.push(("PodmanArgs".into(), podman_args.iter().map(|a| word(a)).collect::<Vec<_>>().join(" ")));
    }

    let mut text = format!("{MARK} from the container {name} on {date}.\n");
    text.push_str("[Unit]\n");
    text.push_str(&format!("Description={}\n", name.replace('%', "%%")));
    text.push_str("\n[Container]\n");
    for (key, value) in &keys {
        text.push_str(&format!("{key}={value}\n"));
    }
    text.push_str("\n[Service]\n");
    match spec.restart.as_deref() {
        Some("always" | "unless-stopped") => text.push_str("Restart=always\n"),
        Some("on-failure") => text.push_str("Restart=on-failure\n"),
        _ => {}
    }
    // Room for a slow pull of the image.
    text.push_str("TimeoutStartSec=900\n");
    if at_login {
        text.push_str("\n[Install]\n");
        text.push_str(if system { "WantedBy=multi-user.target\n" } else { "WantedBy=default.target\n" });
    }
    (text, left_out)
}

/// A unit Quayside would write for a container, and what writing it changes.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnitPreview {
    pub file: String,
    pub service: String,
    pub dir: String,
    pub text: String,
    pub container: String,
    pub container_id: String,
    pub running: bool,
    /// A unit file by this name exists, and writing replaces it.
    pub exists: bool,
    pub left_out: Vec<String>,
    /// Why Quayside won't write it. Nothing changes while there's one.
    pub problems: Vec<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub container: String,
    /// Stop the container, keep it as `<name>-before-quadlet`, and start the service in its place.
    #[serde(default = "yes")]
    pub replace: bool,
    /// Start the service at login, or at boot for system units.
    #[serde(default = "yes")]
    pub at_login: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UnitAction {
    Start,
    Stop,
    Restart,
}

impl UnitAction {
    fn verb(self) -> &'static str {
        match self {
            UnitAction::Start => "start",
            UnitAction::Stop => "stop",
            UnitAction::Restart => "restart",
        }
    }

    fn expect(self) -> Expect {
        match self {
            UnitAction::Start => Expect::Create,
            UnitAction::Stop => Expect::Remove,
            UnitAction::Restart => Expect::Recreate,
        }
    }
}

/// `<name>-before-quadlet`, or `-2` and on, whichever no container has.
pub fn kept_name(name: &str, taken: &HashSet<String>) -> String {
    (1..=999)
        .map(|n| if n == 1 { format!("{name}-before-quadlet") } else { format!("{name}-before-quadlet-{n}") })
        .find(|n| !taken.contains(n))
        .unwrap_or_else(|| format!("{name}-before-quadlet-{}", taken.len() + 1))
}

fn today() -> String {
    let date = time::OffsetDateTime::now_utc().date();
    format!("{:04}-{:02}-{:02}", date.year(), u8::from(date.month()), date.day())
}

impl Backend {
    /// The units in Podman's folder for them, with systemd's state of each.
    pub async fn quadlet_units(&self) -> EngineResult<QuadletList> {
        let (host, _) = self.ready_host().await?;
        self.quadlet_units_on(&host).await
    }

    async fn quadlet_units_on(&self, host: &Host) -> EngineResult<QuadletList> {
        let out = self.on_host(host, LIST, &[host.scope()], None, QUERY_TIMEOUT).await?;
        Ok(parse_list(&out))
    }

    async fn systemctl(&self, host: &Host, args: &[&str], timeout: Duration) -> EngineResult<String> {
        let mut all = vec![host.scope()];
        all.extend_from_slice(args);
        self.on_host(host, SYSTEMCTL, &all, None, timeout).await
    }

    /// The service's last log lines, for an error that only points at them.
    async fn journal(&self, host: &Host, service: &str) -> Option<String> {
        let out = self.on_host(host, JOURNAL, &[host.scope(), service], None, QUERY_TIMEOUT).await.ok()?;
        Some(out.trim().to_string()).filter(|o| !o.is_empty())
    }

    /// What Podman's generator says is wrong with the units, for a unit that made no service.
    async fn generator_errors(&self, host: &Host, generator: Option<&str>) -> Option<String> {
        let out = self.on_host(host, DRYRUN, &[host.scope(), generator?], None, QUERY_TIMEOUT).await.ok()?;
        Some(out.trim().to_string()).filter(|o| !o.is_empty())
    }

    /// A container's settings, read for a unit of its own.
    async fn quadlet_source(&self, id: &str) -> EngineResult<(Source, String, Option<String>)> {
        let c = self.inspect(ObjectType::Container, id).await?;
        let reference = text(&c, "/Config/Image").or_else(|| text(&c, "/ImageName")).unwrap_or_default().to_string();
        let image = if reference.is_empty() { None } else { self.inspect(ObjectType::Image, &reference).await.ok() };
        let read = source(&c, image.as_ref(), self.kind)?;
        Ok((read, text(&c, "/Id").unwrap_or(id).to_string(), text(&c, "/Pod").map(str::to_string)))
    }

    /// The unit Quayside would write for container `id`.
    pub async fn quadlet_preview(&self, id: &str, at_login: bool) -> EngineResult<UnitPreview> {
        let (host, status) = self.ready_host().await?;
        let id = operand(id, "container")?;
        let (list, (read, full_id, pod)) = tokio::try_join!(self.quadlet_units_on(&host), self.quadlet_source(&id))?;
        Ok(preview(&read, &full_id, pod.as_deref(), self.kind, &host, status.dir.unwrap_or(list.dir.clone()), &list, at_login, &today()))
    }

    /// Writes the container's unit and, when asked, swaps the container for the service: it's
    /// stopped and kept as `<name>-before-quadlet`, and systemd starts the unit's container under
    /// its name. If the service doesn't start, the unit is removed and the container comes back.
    pub async fn quadlet_install_as(
        &self,
        request: &InstallRequest,
        token: &CancellationToken,
        log: &mut (dyn FnMut(String) + Send),
        actor: Actor,
    ) -> EngineResult<UnitPreview> {
        let cancelled = || if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) };
        let (host, status) = self.ready_host().await?;
        let id = operand(&request.container, "container")?;
        let (list, (read, full_id, pod), containers) = tokio::try_join!(self.quadlet_units_on(&host), self.quadlet_source(&id), self.containers())?;
        let shown =
            preview(&read, &full_id, pod.as_deref(), self.kind, &host, status.dir.clone().unwrap_or(list.dir.clone()), &list, request.at_login, &today());
        if !shown.problems.is_empty() {
            return Err(EngineError::InvalidInput(shown.problems.join(" ")));
        }
        cancelled()?;
        log(format!("Writing {} {}…", shown.file, host.place()));
        self.on_host(&host, WRITE, &[host.scope(), &shown.file], Some(shown.text.as_bytes()), ACTION_TIMEOUT).await?;
        self.systemctl(&host, &["daemon-reload"], ACTION_TIMEOUT).await?;
        let loaded = self.systemctl(&host, &["show", "-p", "LoadState", "--value", &shown.service], QUERY_TIMEOUT).await.unwrap_or_default();
        if loaded.trim() == "not-found" {
            let detail = self.generator_errors(&host, status.generator.as_deref()).await;
            let _ = self.on_host(&host, REMOVE, &[host.scope(), &shown.file], None, ACTION_TIMEOUT).await;
            let _ = self.systemctl(&host, &["daemon-reload"], ACTION_TIMEOUT).await;
            return Err(EngineError::Command {
                message: format!("Podman's generator didn't make {} from {}, so Quayside removed it.", shown.service, shown.file),
                detail,
            });
        }
        if !request.replace {
            log(format!("Wrote {}. Start it once {} is stopped.", shown.file, shown.container));
            return Ok(shown);
        }
        let taken: HashSet<String> = containers.iter().map(|c| c.name.clone()).collect();
        let kept_as = kept_name(&shown.container, &taken);
        let acting = [
            timeline::acting(self.kind, Target::container(&full_id, None), Expect::Recreate, actor.clone()),
            timeline::acting(self.kind, Target::container("", Some(&shown.container)), Expect::Create, actor.clone()),
        ];
        let result = async {
            cancelled()?;
            if shown.running {
                log(format!("Stopping {}…", shown.container));
                self.run(vec!["stop".into(), full_id.clone()], ACTION_TIMEOUT).await?;
            }
            self.run(vec!["rename".into(), full_id.clone(), kept_as.clone()], ACTION_TIMEOUT).await?;
            log(format!("Kept the container as {kept_as}"));
            cancelled()?;
            log(format!("Starting {}…", shown.service));
            if let Err(e) = self.systemctl(&host, &["start", &shown.service], START_TIMEOUT).await {
                let detail = self.journal(&host, &shown.service).await.or_else(|| e.detail().map(str::to_string));
                return Err(EngineError::Command { message: format!("{} didn't start.", shown.service), detail });
            }
            Ok(())
        }
        .await;
        if let Err(e) = &result {
            log("Putting the container back…".into());
            let _ = self.systemctl(&host, &["stop", &shown.service], ACTION_TIMEOUT).await;
            let _ = self.on_host(&host, REMOVE, &[host.scope(), &shown.file], None, ACTION_TIMEOUT).await;
            let _ = self.systemctl(&host, &["daemon-reload"], ACTION_TIMEOUT).await;
            let _ = self.run(vec!["rename".into(), full_id.clone(), shown.container.clone()], ACTION_TIMEOUT).await;
            if shown.running {
                let _ = self.run(vec!["start".into(), full_id.clone()], ACTION_TIMEOUT).await;
            }
            timeline::action_failed(self.kind, &full_id, Some(&shown.container), "run as a systemd service", e, actor.clone());
        } else {
            log(format!("{} runs {} {}", shown.service, shown.container, host.place()));
        }
        drop(acting);
        result.map(|()| shown)
    }

    /// Starts, stops or restarts a unit's service as `actor` asked.
    pub async fn quadlet_action_as(&self, file: &str, action: UnitAction, actor: Actor) -> EngineResult<()> {
        let file = unit_file(file)?;
        let (host, _) = self.ready_host().await?;
        let list = self.quadlet_units_on(&host).await?;
        let unit =
            list.units.into_iter().find(|u| u.file == file).ok_or_else(|| EngineError::InvalidInput(format!("{file} isn't in {} anymore.", list.dir)))?;
        let acting = unit.container.as_deref().map(|c| timeline::acting(self.kind, Target::container("", Some(c)), action.expect(), actor.clone()));
        let timeout = if action == UnitAction::Stop { ACTION_TIMEOUT } else { START_TIMEOUT };
        let result = match self.systemctl(&host, &[action.verb(), &unit.service], timeout).await {
            Ok(_) => Ok(()),
            Err(e) => {
                let detail = self.journal(&host, &unit.service).await.or_else(|| e.detail().map(str::to_string));
                Err(EngineError::Command { message: format!("{} didn't {}.", unit.service, action.verb()), detail })
            }
        };
        drop(acting);
        result
    }

    /// Stops a unit's service and removes its file.
    pub async fn quadlet_remove_as(&self, file: &str, actor: Actor) -> EngineResult<()> {
        let file = unit_file(file)?;
        let (host, _) = self.ready_host().await?;
        let list = self.quadlet_units_on(&host).await?;
        let unit = list.units.into_iter().find(|u| u.file == file);
        let acting = unit
            .as_ref()
            .and_then(|u| u.container.as_deref())
            .map(|c| timeline::acting(self.kind, Target::container("", Some(c)), Expect::Remove, actor.clone()));
        if let Some(unit) = &unit
            && unit.state.active != "inactive"
            && !unit.state.active.is_empty()
        {
            let _ = self.systemctl(&host, &["stop", &unit.service], ACTION_TIMEOUT).await;
        }
        let result = async {
            self.on_host(&host, REMOVE, &[host.scope(), &file], None, ACTION_TIMEOUT).await?;
            self.systemctl(&host, &["daemon-reload"], ACTION_TIMEOUT).await.map(drop)
        }
        .await;
        drop(acting);
        result
    }
}

/// The unit for a container, given what's in the folder already.
#[allow(clippy::too_many_arguments)]
pub(crate) fn preview(
    read: &Source,
    id: &str,
    pod: Option<&str>,
    kind: EngineKind,
    host: &Host,
    dir: String,
    list: &QuadletList,
    at_login: bool,
    date: &str,
) -> UnitPreview {
    let name = read.name.clone();
    let file = format!("{name}.container");
    let (text, left_out) = container_unit(read, kind, host.system(), at_login, date);
    let mut problems = Vec::new();
    if let Some(pod) = pod {
        problems.push(format!(
            "{name} is in the pod {pod}. Quayside writes units for containers on their own; a pod needs a .pod unit too, which you write yourself."
        ));
    }
    if object_name(&name, "container").is_err() || unit_file(&file).is_err() {
        problems.push(format!("{name} can't name a unit file. Rename the container first."));
    }
    UnitPreview {
        service: service_of(&file).unwrap_or_default(),
        exists: list.units.iter().any(|u| u.file == file),
        dir,
        text,
        container: name,
        container_id: id.to_string(),
        running: read.running,
        left_out,
        problems,
        file,
    }
}
