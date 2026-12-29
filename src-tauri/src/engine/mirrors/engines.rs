//! Each engine's registry mirrors (docs/specs/w1-registry-mirrors.md), shown with the same rows,
//! states and Apply as the engine's proxy (`engine::proxy::engines`):
//!
//! | Engine | What Quayside does |
//! |---|---|
//! | Docker Engine in a WSL distro | Sets `registry-mirrors` in dockerd's `daemon.json`, leaving the rest of the file as it was written, checks the result with `dockerd --validate`, then reloads dockerd, which takes new mirrors without stopping containers |
//! | A Podman machine | `/etc/containers/registries.conf.d/quayside-mirrors.conf` through `podman machine ssh`, then Podman's API service restarts. Containers keep running |
//! | Podman on Linux | `~/.config/containers/registries.conf.d/quayside-mirrors.conf`, which the next `podman` reads |
//! | Docker Desktop, a Docker context, dockerd on Linux | Reads the mirrors from `docker info` and says where to add them, with the setting to paste |
//! | WSL Containers | Nothing: its settings have no mirrors |
//! | Apple's containers | Nothing: `container` has a default registry but no mirrors |
//!
//! Docker Engine takes mirrors for Docker Hub only, each at a registry's root; Podman takes
//! mirrors for any registry, paths included. Quayside writes nothing until someone presses Apply.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Mirror, Scheme, Upstream};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
        podman,
        proxy::engines::{ApplyState, Change, ChangeKind, Running, as_root, machine_ssh, running_machine},
        registry::DOCKER_HUB,
        strings, wsl,
    },
    locks::LockExt,
};

const HEADER: &str = "# Written by Quayside from Settings > Registries. Apply there changes it.\n";
/// dockerd's settings, unless it starts with `--config-file`.
pub const DAEMON_JSON: &str = "/etc/docker/daemon.json";
/// A Podman machine's drop-in, and Podman on Linux's under the user's config folder.
pub const PODMAN_DROP_IN: &str = "/etc/containers/registries.conf.d/quayside-mirrors.conf";
/// The most of `daemon.json` Quayside reads.
const MAX_DAEMON_JSON: usize = 1 << 20;

/// A file Apply changes, before and after, for its preview.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub lines: Vec<crate::ai::fix::DiffLine>,
}

/// What Settings > Registries shows for one engine's mirrors.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineMirrors {
    pub engine: EngineKind,
    /// "Docker Engine in Ubuntu-24.04", "Docker Desktop", "Podman machine podman-machine-default".
    pub name: String,
    pub state: ApplyState,
    /// One sentence: where the engine pulls Docker Hub's images from, or why Quayside can't change it.
    pub summary: String,
    /// The mirrors the engine uses for Docker Hub now, when Quayside can tell.
    pub mirrors: Option<Vec<String>>,
    /// Whether that matches Quayside's list, when Quayside can tell.
    pub matches: Option<bool>,
    /// What Apply does, for its preview. Empty when Apply has nothing to do.
    pub changes: Vec<Change>,
    /// Applying stops running containers. Never for mirrors: dockerd reloads them, and Podman's
    /// service restarts on its own.
    pub restart: bool,
    /// Where to change it, for an engine Quayside only reads.
    pub elsewhere: Option<String>,
    /// The setting to paste there.
    pub snippet: Option<String>,
    /// The file Apply edits, before and after.
    pub diff: Option<FileDiff>,
    pub notes: Vec<String>,
}

impl EngineMirrors {
    fn new(engine: EngineKind, name: impl Into<String>, state: ApplyState, summary: impl Into<String>) -> Self {
        Self {
            engine,
            name: name.into(),
            state,
            summary: summary.into(),
            mirrors: None,
            matches: None,
            changes: Vec::new(),
            restart: false,
            elsewhere: None,
            snippet: None,
            diff: None,
            notes: Vec::new(),
        }
    }

    /// An engine that isn't ready, from its detection's summary.
    pub fn stopped(engine: EngineKind, reason: &str) -> Self {
        Self::new(engine, engine.display_name(), ApplyState::Stopped, format!("{}. Start it to check its mirrors.", reason.trim().trim_end_matches('.')))
    }

    fn failed(engine: EngineKind, name: impl Into<String>, error: &EngineError) -> Self {
        Self::new(engine, name, ApplyState::Failed, format!("Quayside couldn't read its settings: {error}"))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How a URL compares: `https://mirror.gcr.io/` is `https://mirror.gcr.io`.
fn same_url(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/').eq_ignore_ascii_case(b.trim().trim_end_matches('/'))
}

fn same_list(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_url(x, y))
}

/// A mirror as Docker's `registry-mirrors` takes it: `https://host[:port]`.
pub fn docker_url(mirror: &Mirror) -> String {
    format!("{}://{}", mirror.scheme.as_str(), mirror.host)
}

/// The mirrors as people read them in a sentence: hosts, with paths.
fn shown(urls: &[String]) -> String {
    and_list(&urls.iter().map(|u| u.trim_end_matches('/').trim_start_matches("https://").to_string()).collect::<Vec<_>>())
}

// ───────────── What each engine should have ─────────────

/// The mirrors Docker Engine takes from the list (Docker Hub's, at a registry's root), and notes
/// naming the ones it can't.
pub fn docker_wanted(upstreams: &[Upstream]) -> (Vec<Mirror>, Vec<String>) {
    let mut notes = Vec::new();
    let hub = upstreams.iter().find(|u| u.upstream == DOCKER_HUB);
    let (rooted, pathed): (Vec<&Mirror>, Vec<&Mirror>) = hub.map(|u| u.mirrors.iter().partition(|m| m.namespace.is_none())).unwrap_or_default();
    if !pathed.is_empty() {
        let names: Vec<String> = pathed.iter().map(|m| m.location()).collect();
        notes.push(format!(
            "Docker Engine takes a mirror only at a registry's root, so {} {} left out. Quayside's own reads and Podman still use {}.",
            and_list(&names),
            if names.len() == 1 { "is" } else { "are" },
            if names.len() == 1 { "it" } else { "them" }
        ));
    }
    let others: Vec<String> = upstreams.iter().filter(|u| u.upstream != DOCKER_HUB).map(|u| u.upstream.clone()).collect();
    if !others.is_empty() {
        notes.push(format!(
            "Docker Engine takes mirrors for Docker Hub only, so the mirrors for {} stay with Quayside's own reads and Podman.",
            and_list(&others)
        ));
    }
    (rooted.into_iter().cloned().collect(), notes)
}

/// Podman's drop-in: a `[[registry]]` for each registry with its mirrors in order. `None` when there
/// are none, which takes the file out. Every value has already been checked to need no escaping.
pub fn podman_conf(upstreams: &[Upstream]) -> Option<String> {
    if upstreams.iter().all(|u| u.mirrors.is_empty()) {
        return None;
    }
    let mut out = String::from(HEADER);
    for u in upstreams.iter().filter(|u| !u.mirrors.is_empty()) {
        out.push_str(&format!("\n[[registry]]\nprefix = \"{0}\"\nlocation = \"{0}\"\n", u.upstream));
        for m in &u.mirrors {
            out.push_str(&format!("\n[[registry.mirror]]\nlocation = \"{}\"\n", m.location()));
            if m.scheme == Scheme::Http {
                out.push_str("insecure = true\n");
            }
        }
    }
    Some(out)
}

fn loopback_note(mirrors: &[&Mirror], who: &str) -> Option<String> {
    let local: Vec<String> = mirrors.iter().filter(|m| m.loopback()).map(|m| m.host.clone()).collect();
    (!local.is_empty()).then(|| {
        format!(
            "{} {} an address on this computer, which {who} reaches only when the mirror runs there or shares this computer's loopback, as WSL's mirrored networking does.",
            and_list(&local),
            if local.len() == 1 { "is" } else { "are" }
        )
    })
}

// ───────────── daemon.json ─────────────

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// The end of the JSON string starting at `i` (just past its closing quote).
fn end_of_string(bytes: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// The end of the JSON value starting at `i`.
fn end_of_value(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes.get(i)? {
        b'"' => end_of_string(bytes, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < bytes.len() {
                match bytes[j] {
                    b'"' => {
                        j = end_of_string(bytes, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        _ => {
            let mut j = i;
            while j < bytes.len() && !matches!(bytes[j], b',' | b'}' | b']') && !bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            (j > i).then_some(j)
        }
    }
}

/// A top-level member: where its key starts, and where its value starts and ends.
struct Member {
    key: String,
    start: usize,
    value: (usize, usize),
}

/// The members of the JSON object `text`, and where its closing brace is.
fn members(text: &str) -> Option<(usize, usize, Vec<Member>)> {
    let bytes = text.as_bytes();
    let open = skip_ws(bytes, 0);
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    let mut list = Vec::new();
    let mut i = open + 1;
    loop {
        i = skip_ws(bytes, i);
        match bytes.get(i)? {
            b'}' => return Some((open, i, list)),
            b'"' => {
                let start = i;
                let end = end_of_string(bytes, i)?;
                let key: String = serde_json::from_str(&text[start..end]).ok()?;
                i = skip_ws(bytes, end);
                if bytes.get(i) != Some(&b':') {
                    return None;
                }
                let value_start = skip_ws(bytes, i + 1);
                let value_end = end_of_value(bytes, value_start)?;
                list.push(Member { key, start, value: (value_start, value_end) });
                i = skip_ws(bytes, value_end);
                match bytes.get(i)? {
                    b',' => i += 1,
                    b'}' => return Some((open, i, list)),
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
}

/// `text` (a JSON object, as `daemon.json` is) with its top-level `key` set to `value`, or taken
/// out when `value` is `None`, keeping every other byte as it was written. Text that doesn't read
/// as a JSON object is `None`.
pub fn set_member(text: &str, key: &str, value: Option<&Value>) -> Option<String> {
    let mut parsed: serde_json::Map<String, Value> = serde_json::from_str(text).ok()?;
    match value {
        Some(v) => parsed.insert(key.to_string(), v.clone()),
        None => parsed.remove(key),
    };
    let edited = edit_member(text, key, value);
    // Only text that reads back as exactly the change is kept; otherwise the whole file is written fresh.
    match edited.filter(|e| serde_json::from_str::<serde_json::Map<String, Value>>(e).ok().as_ref() == Some(&parsed)) {
        Some(text) => Some(text),
        None => Some(format!("{}\n", serde_json::to_string_pretty(&Value::Object(parsed)).ok()?)),
    }
}

fn edit_member(text: &str, key: &str, value: Option<&Value>) -> Option<String> {
    let (open, close, list) = members(text)?;
    let multiline = text[open..close].contains('\n');
    let indent = list
        .first()
        .and_then(|m| {
            let line = text[..m.start].rfind('\n')? + 1;
            let lead = &text[line..m.start];
            lead.chars().all(|c| c == ' ' || c == '\t').then(|| lead.to_string())
        })
        .unwrap_or_else(|| "  ".to_string());
    let rendered = |v: &Value| -> Option<String> {
        if multiline {
            let pretty = serde_json::to_string_pretty(v).ok()?;
            Some(pretty.lines().enumerate().map(|(n, l)| if n == 0 { l.to_string() } else { format!("{indent}{l}") }).collect::<Vec<_>>().join("\n"))
        } else {
            serde_json::to_string(v).ok()
        }
    };
    let name = serde_json::to_string(key).ok()?;
    let found = list.iter().rposition(|m| m.key == key);
    let mut out = String::with_capacity(text.len() + 128);
    match (found, value) {
        (Some(at), Some(v)) => {
            let (start, end) = list[at].value;
            out.push_str(&text[..start]);
            out.push_str(&rendered(v)?);
            out.push_str(&text[end..]);
        }
        (Some(at), None) => {
            let m = &list[at];
            let (from, to) = match (at, list.get(at + 1)) {
                // Up to the next member's key, taking the comma between them.
                (_, Some(next)) => (m.start, next.start),
                // The last of several: from the end of the one before, taking its comma.
                (n, None) if n > 0 => (list[n - 1].value.1, m.value.1),
                // The only one: the object is left empty.
                _ => (open + 1, close),
            };
            out.push_str(&text[..from]);
            out.push_str(&text[to..]);
        }
        (None, Some(v)) => match list.last() {
            Some(last) => {
                let end = last.value.1;
                out.push_str(&text[..end]);
                out.push_str(if multiline { ",\n" } else { ", " });
                if multiline {
                    out.push_str(&indent);
                }
                out.push_str(&format!("{name}: {}", rendered(v)?));
                out.push_str(&text[end..]);
            }
            None => {
                out.push_str(&text[..=open]);
                let pretty = serde_json::to_string_pretty(v).ok()?.lines().collect::<Vec<_>>().join("\n  ");
                out.push_str(&format!("\n  {name}: {pretty}\n"));
                out.push_str(&text[close..]);
            }
        },
        (None, None) => out.push_str(text),
    }
    Some(out)
}

/// The mirrors `daemon.json` sets, or `None` when the file isn't a JSON object.
pub fn daemon_json_mirrors(text: &str) -> Option<Vec<String>> {
    let value: serde_json::Map<String, Value> = serde_json::from_str(text).ok()?;
    Some(value.get("registry-mirrors").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default())
}

/// `daemon.json` as Apply leaves it: `registry-mirrors` set to `mirrors`, or taken out when there
/// are none. Empty when nothing else is left in it, which takes the file away.
pub fn daemon_json_after(before: Option<&str>, mirrors: &[String]) -> Option<String> {
    let before = before.filter(|t| !t.trim().is_empty());
    let value = (!mirrors.is_empty()).then(|| Value::from(mirrors.to_vec()));
    let mut after = set_member(before.unwrap_or("{}"), "registry-mirrors", value.as_ref())?;
    // An empty object is the same to dockerd as no file at all.
    if serde_json::from_str::<serde_json::Map<String, Value>>(&after).is_ok_and(|m| m.is_empty()) {
        return Some(String::new());
    }
    if before.is_none() && !after.ends_with('\n') {
        after.push('\n');
    }
    Some(after)
}

/// The digest Quayside records for the mirrors it wrote into `daemon.json`.
pub fn stamp(mirrors: &[String]) -> String {
    sha256_hex(mirrors.iter().map(|m| m.trim_end_matches('/')).collect::<Vec<_>>().join("\n").as_bytes())
}

// ───────────── Scripts ─────────────

/// Reads what Docker Engine's distro has, as root: `key=value` lines, then `---` and the
/// settings file when there is one. dockerd's own `--config-file` names the file.
pub(super) const DOCKER_READ: &str = r#"f=/etc/docker/daemon.json
pid=$(pidof dockerd 2>/dev/null | cut -d' ' -f1)
if [ -n "$pid" ] && [ -r "/proc/$pid/cmdline" ]; then
  set -- $(tr '\000' ' ' < "/proc/$pid/cmdline")
  while [ $# -gt 0 ]; do
    case "$1" in
      --registry-mirror|--registry-mirror=*) echo flags=1 ;;
      --config-file) if [ $# -gt 1 ]; then shift; f=$1; fi ;;
      --config-file=*) f=${1#--config-file=} ;;
    esac
    shift
  done
fi
if [ -d /run/systemd/system ]; then echo systemd=1; else echo systemd=0; fi
if command -v dockerd >/dev/null 2>&1; then echo dockerd=1; fi
if [ -f /etc/quayside/mirrors.stamp ]; then sed 's/^/stamp./' /etc/quayside/mirrors.stamp; fi
echo "running=$(docker info --format '{{json .RegistryConfig.Mirrors}}' 2>/dev/null | tr -d '\n')"
echo "file=$f"
if [ -f "$f" ]; then
  echo "sha=$(sha256sum "$f" | cut -d' ' -f1)"
  echo ---
  head -c 1048576 "$f"
fi
"#;

/// Writes the settings file from stdin, as root, after `dockerd --validate` accepts it, then
/// reloads dockerd. `$1` is the file, `$2` its digest when read (`none` when it didn't exist),
/// `$3` the digest to record. Empty input takes the file away.
pub(super) const DOCKER_APPLY: &str = r#"set -e
f=$1
cur=none
if [ -f "$f" ]; then cur=$(sha256sum "$f" | cut -d' ' -f1); fi
if [ "$cur" != "$2" ]; then echo "$f changed after Quayside read it. Check again, then apply." >&2; exit 3; fi
t=$(mktemp)
trap 'rm -f "$t"' EXIT
cat > "$t"
if [ -s "$t" ] && command -v dockerd >/dev/null 2>&1; then
  if ! out=$(dockerd --validate --config-file "$t" 2>&1); then echo "Docker Engine won't take these settings: $out" >&2; exit 4; fi
fi
mkdir -p /etc/quayside "$(dirname "$f")"
if [ -f "$f" ]; then cp -p "$f" /etc/quayside/daemon.json.before-mirrors; fi
if [ -s "$t" ]; then
  if [ -f "$f" ]; then cat "$t" > "$f"; else install -m 0644 "$t" "$f"; fi
else
  rm -f "$f"
fi
printf 'digest=%s\n' "$3" > /etc/quayside/mirrors.stamp
pid=$(pidof dockerd 2>/dev/null | cut -d' ' -f1 || true)
if [ -d /run/systemd/system ] && systemctl reload docker >/dev/null 2>&1; then echo reloaded=systemd
elif [ -n "$pid" ]; then kill -HUP "$pid"; echo reloaded=signal
else echo reloaded=none; fi
"#;

/// Has dockerd read its settings again, as root: SIGHUP, which `systemctl reload docker` sends.
pub(super) const DOCKER_RELOAD: &str = r#"pid=$(pidof dockerd 2>/dev/null | cut -d' ' -f1 || true)
if [ -d /run/systemd/system ] && systemctl reload docker >/dev/null 2>&1; then exit 0; fi
if [ -n "$pid" ]; then kill -HUP "$pid"; exit 0; fi
echo "dockerd isn't running." >&2
exit 1
"#;

/// Reads a Podman machine's drop-in's digest, as its user. The machine's shell reads it, so it has
/// no single quotes.
pub(super) const PODMAN_READ: &str =
    "f=/etc/containers/registries.conf.d/quayside-mirrors.conf; if [ -f $f ]; then echo conf=$(sha256sum $f | cut -d\" \" -f1); fi";

/// Writes a Podman machine's drop-in from stdin, as root through sudo, or takes it out when stdin
/// is empty, then restarts Podman's API service so the next pull reads it. Containers run on.
/// Wrapped in single quotes for the machine's shell, so it has none of its own.
pub(super) const PODMAN_APPLY: &str = r#"set -e
f=/etc/containers/registries.conf.d/quayside-mirrors.conf
t=$(mktemp)
trap "rm -f $t" EXIT
cat > "$t"
mkdir -p /etc/containers/registries.conf.d
if [ -s "$t" ]; then install -m 0644 "$t" "$f"; else rm -f "$f"; fi
systemctl try-restart podman.socket podman.service >/dev/null 2>&1 || true
"#;

/// The command a Podman machine's shell runs to apply: the script as root, then a restart of the
/// machine user's own API service, which rootless Podman serves.
pub fn podman_apply_command() -> String {
    format!("sudo sh -c '{PODMAN_APPLY}' quayside && (systemctl --user try-restart podman.socket podman.service >/dev/null 2>&1 || true)")
}

/// Restarts a Podman machine's API services, so they read the drop-in again.
const PODMAN_RESTART: &str =
    "sudo systemctl try-restart podman.socket podman.service >/dev/null 2>&1; systemctl --user try-restart podman.socket podman.service >/dev/null 2>&1; true";

// ───────────── Reading what an engine has ─────────────

/// What `DOCKER_READ` printed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockerFacts {
    pub systemd: bool,
    /// dockerd is on the PATH, so `dockerd --validate` can check new settings.
    pub dockerd: bool,
    /// dockerd starts with `--registry-mirror`, which daemon.json can't set as well.
    pub flags: bool,
    /// The digest of the mirrors Quayside last wrote.
    pub stamp: Option<String>,
    /// What `docker info` says dockerd uses now.
    pub running: Option<Vec<String>>,
    /// The settings file and its contents, when it exists.
    pub file: String,
    pub sha: Option<String>,
    pub content: Option<String>,
}

pub fn parse_docker_facts(out: &str) -> DockerFacts {
    let (head, content) = match out.split_once("\n---\n") {
        Some((head, content)) => (head, Some(content.to_string())),
        None => (out, None),
    };
    let mut f = DockerFacts { file: DAEMON_JSON.to_string(), content, ..Default::default() };
    for line in head.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "systemd" => f.systemd = value == "1",
            "dockerd" => f.dockerd = value == "1",
            "flags" => f.flags = value == "1",
            "stamp.digest" => f.stamp = Some(value.to_string()).filter(|v| !v.is_empty()),
            "running" => f.running = serde_json::from_str::<Option<Vec<String>>>(value).ok().map(Option::unwrap_or_default),
            "file" if value.starts_with('/') => f.file = value.to_string(),
            "sha" => f.sha = Some(value.to_string()).filter(|v| v.len() == 64),
            _ => {}
        }
    }
    if f.content.as_ref().is_some_and(|c| c.len() > MAX_DAEMON_JSON) {
        f.content = None;
    }
    f
}

/// Whether a path is one the apply script can take as an argument.
fn safe_path(path: &str) -> bool {
    path.starts_with('/') && !path.contains("..") && path.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

fn reload_change(systemd: bool) -> Change {
    Change {
        kind: ChangeKind::Restart,
        target: if systemd { "systemctl reload docker".into() } else { "kill -HUP dockerd".into() },
        detail: "Docker Engine reads its mirrors again. Running containers keep running.".into(),
    }
}

/// The state of Docker Engine in a WSL distro, from what it has and the mirrors Quayside wants
/// it to have.
pub fn docker_in_wsl_state(distro: &str, facts: &DockerFacts, upstreams: &[Upstream]) -> EngineMirrors {
    let (wanted, mut notes) = docker_wanted(upstreams);
    let want: Vec<String> = wanted.iter().map(docker_url).collect();
    let name = format!("Docker Engine in {distro}");
    let mut n = EngineMirrors::new(EngineKind::Docker, name, ApplyState::NotApplied, "");
    n.mirrors = facts.running.clone();
    notes.extend(loopback_note(&wanted.iter().collect::<Vec<_>>(), "Docker Engine's distro"));
    n.notes = notes;
    let running = facts.running.clone().unwrap_or_default();
    if facts.flags {
        n.state = ApplyState::ReadOnly;
        n.matches = Some(same_list(&running, &want));
        n.elsewhere = Some(format!("the --registry-mirror options dockerd starts with in {distro}"));
        n.summary =
            "dockerd starts with --registry-mirror options, and it won't start with mirrors in daemon.json as well. Remove them to use Quayside's.".into();
        return n;
    }
    if !safe_path(&facts.file) {
        n.state = ApplyState::Unsupported;
        n.summary = format!("dockerd reads its settings from {}, a path Quayside won't write to.", facts.file);
        return n;
    }
    let file_mirrors = match facts.content.as_deref().filter(|c| !c.trim().is_empty()) {
        None => Vec::new(),
        Some(text) => match daemon_json_mirrors(text) {
            Some(list) => list,
            None => {
                n.state = ApplyState::Failed;
                n.summary = format!("{} in {distro} isn't valid JSON, so Quayside leaves it alone. Fix it, then check again.", facts.file);
                return n;
            }
        },
    };
    let ours = !file_mirrors.is_empty() && facts.stamp.as_deref() == Some(stamp(&file_mirrors).as_str());
    if want.is_empty() && (file_mirrors.is_empty() || !ours) {
        n.state = ApplyState::Applied;
        n.summary = if running.is_empty() {
            "Docker Engine pulls from Docker Hub directly. Quayside has no Docker Hub mirrors to add.".into()
        } else {
            format!("Docker Engine pulls Docker Hub images through {}, from its own settings. Quayside has no Docker Hub mirrors to add.", shown(&running))
        };
        return n;
    }
    let file_ok = same_list(&file_mirrors, &want);
    let running_ok = facts.running.as_ref().is_some_and(|r| same_list(r, &want));
    n.matches = Some(file_ok && running_ok);
    if file_ok && running_ok {
        n.state = ApplyState::Applied;
        n.summary = format!("Docker Engine pulls Docker Hub images through {}, then from Docker Hub itself.", shown(&want));
        return n;
    }
    if file_ok {
        n.state = ApplyState::NeedsRestart;
        n.summary = format!("Quayside wrote the mirrors into {}. Docker Engine uses them once it reads its settings again.", facts.file);
        n.changes = vec![reload_change(facts.systemd)];
        return n;
    }
    n.summary = match (running.is_empty(), want.is_empty()) {
        (_, true) => format!("Quayside's mirrors are still in {}. Apply takes them out.", facts.file),
        (true, false) => format!("Docker Engine pulls from Docker Hub directly; Quayside uses {}.", shown(&want)),
        (false, false) => format!("Docker Engine pulls Docker Hub images through {}; Quayside uses {}.", shown(&running), shown(&want)),
    };
    let before = facts.content.as_deref().filter(|c| !c.trim().is_empty());
    if let Some(after) = daemon_json_after(before, &want) {
        let detail = match (want.is_empty(), after.is_empty()) {
            (true, true) => "Takes registry-mirrors out, and the file with it, since nothing else is in it.".to_string(),
            (true, false) => "Takes registry-mirrors out. The rest of the file stays as it is.".to_string(),
            (false, _) if before.is_some() => format!("Sets registry-mirrors to {}. The rest of the file stays as it is.", and_list(&want)),
            (false, _) => format!("Sets registry-mirrors to {}.", and_list(&want)),
        };
        n.changes.push(Change { kind: if after.is_empty() { ChangeKind::Remove } else { ChangeKind::Write }, target: facts.file.clone(), detail });
        if facts.dockerd && !after.is_empty() {
            n.changes.push(Change {
                kind: ChangeKind::Run,
                target: "dockerd --validate".into(),
                detail: "Checks the new settings first. Nothing changes if dockerd won't take them.".into(),
            });
        }
        n.diff = Some(FileDiff { path: facts.file.clone(), lines: crate::ai::fix::diff(before.unwrap_or_default(), &after, 3) });
    }
    n.changes.push(reload_change(facts.systemd));
    n
}

/// The mirrors Podman uses for each registry, from `podman info`'s `registries`.
pub fn podman_info_mirrors(info: &Value) -> HashMap<String, Vec<String>> {
    let Some(registries) = info.get("registries").and_then(Value::as_object) else { return HashMap::new() };
    registries
        .iter()
        .filter_map(|(prefix, entry)| {
            let mirrors = entry.get("Mirrors")?.as_array()?;
            let list: Vec<String> = mirrors.iter().filter_map(|m| m.get("Location")?.as_str().map(str::to_string)).collect();
            Some((prefix.clone(), list))
        })
        .collect()
}

/// Whether Podman's registries have the mirrors Quayside wants, by location.
fn podman_uses(info: &HashMap<String, Vec<String>>, upstreams: &[Upstream]) -> bool {
    upstreams.iter().all(|u| {
        let want: Vec<String> = u.mirrors.iter().map(Mirror::location).collect();
        info.get(&u.upstream).is_some_and(|have| same_list(have, &want))
    })
}

fn podman_hub(info: Option<&HashMap<String, Vec<String>>>) -> Option<Vec<String>> {
    info.map(|i| i.get(DOCKER_HUB).cloned().unwrap_or_default())
}

fn podman_summary(who: &str, upstreams: &[Upstream]) -> String {
    let names: Vec<String> = upstreams.iter().map(|u| u.label.clone()).collect();
    match upstreams {
        [] => format!("{who} pulls from each registry directly. Quayside has no mirrors to add."),
        [one] => format!(
            "{who} pulls {} images through {}, then from {} itself.",
            one.label,
            shown(&one.mirrors.iter().map(|m| m.url.clone()).collect::<Vec<_>>()),
            one.label
        ),
        _ => format!("{who} pulls {} images through Quayside's mirrors first.", and_list(&names)),
    }
}

/// The state of a Podman machine: its drop-in's digest, and what Podman's service uses.
pub fn podman_machine_state(machine: &str, conf: Option<&str>, info: Option<&HashMap<String, Vec<String>>>, upstreams: &[Upstream]) -> EngineMirrors {
    let mut n = EngineMirrors::new(EngineKind::Podman, format!("Podman machine {machine}"), ApplyState::NotApplied, "");
    n.mirrors = podman_hub(info);
    let want = podman_conf(upstreams);
    let written = conf.map(str::to_string) == want.as_deref().map(|w| sha256_hex(w.as_bytes()));
    n.notes.extend(loopback_note(&upstreams.iter().flat_map(|u| &u.mirrors).collect::<Vec<_>>(), "the machine"));
    if written {
        let serving = want.is_none() || info.is_none_or(|i| podman_uses(i, upstreams));
        n.matches = Some(serving);
        if serving {
            n.state = ApplyState::Applied;
            n.summary = podman_summary("Podman", upstreams);
        } else {
            n.state = ApplyState::NeedsRestart;
            n.summary = "Quayside wrote the mirrors into the machine. Podman uses them once its service starts again.".into();
            n.changes = vec![Change {
                kind: ChangeKind::Restart,
                target: "systemctl try-restart podman.service".into(),
                detail: "Restarts Podman's API service in the machine so the next pull reads them. Containers keep running.".into(),
            }];
        }
        return n;
    }
    n.matches = Some(false);
    n.summary = match &want {
        None => "Quayside's mirrors are still in the machine. Apply takes them out.".into(),
        Some(_) => format!("The machine doesn't have Quayside's mirrors for {} yet.", and_list(&upstreams.iter().map(|u| u.label.clone()).collect::<Vec<_>>())),
    };
    n.changes.push(match &want {
        Some(_) => Change { kind: ChangeKind::Write, target: PODMAN_DROP_IN.into(), detail: podman_detail(upstreams) },
        None => Change { kind: ChangeKind::Remove, target: PODMAN_DROP_IN.into(), detail: "Podman stops using Quayside's mirrors.".into() },
    });
    n.changes.push(Change {
        kind: ChangeKind::Restart,
        target: "systemctl try-restart podman.service".into(),
        detail: "Restarts Podman's API service in the machine so the next pull reads it. Containers keep running.".into(),
    });
    n
}

fn podman_detail(upstreams: &[Upstream]) -> String {
    let parts: Vec<String> =
        upstreams.iter().map(|u| format!("{} through {}", u.upstream, and_list(&u.mirrors.iter().map(Mirror::location).collect::<Vec<_>>()))).collect();
    format!("Podman pulls {} first, then from each registry itself.", and_list(&parts))
}

/// Podman on Linux's drop-in, in the user's own config folder.
pub fn native_conf_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("containers").join("registries.conf.d").join("quayside-mirrors.conf"))
}

/// The state of Podman on Linux, from its file and what Quayside wants in it.
pub fn podman_native_state(path: &Path, existing: Option<&str>, info: Option<&HashMap<String, Vec<String>>>, upstreams: &[Upstream]) -> EngineMirrors {
    let mut n = EngineMirrors::new(EngineKind::Podman, "Podman", ApplyState::NotApplied, "");
    n.mirrors = podman_hub(info);
    let want = podman_conf(upstreams);
    let applied = existing == want.as_deref();
    n.matches = Some(applied);
    if applied {
        n.state = ApplyState::Applied;
        n.summary = podman_summary("Podman", upstreams);
        return n;
    }
    n.summary = match &want {
        None => "Quayside's mirrors are still in Podman's settings. Apply takes them out.".into(),
        Some(_) => format!("Podman doesn't have Quayside's mirrors for {} yet.", and_list(&upstreams.iter().map(|u| u.label.clone()).collect::<Vec<_>>())),
    };
    n.changes.push(match &want {
        Some(_) => Change { kind: ChangeKind::Write, target: path.display().to_string(), detail: podman_detail(upstreams) },
        None => Change { kind: ChangeKind::Remove, target: path.display().to_string(), detail: "Podman stops using Quayside's mirrors.".into() },
    });
    n
}

/// The `registry-mirrors` setting to paste into an engine's settings.
pub fn snippet(mirrors: &[String]) -> String {
    let lines: Vec<String> = mirrors.iter().map(|m| format!("  \"{m}\"")).collect();
    format!("\"registry-mirrors\": [\n{}\n]", lines.join(",\n"))
}

/// A Docker Engine Quayside doesn't host: the mirrors it uses, and where to add Quayside's.
pub fn docker_elsewhere_state(running: &Running, mirrors: &[String], context: Option<&str>, upstreams: &[Upstream]) -> EngineMirrors {
    let (wanted, mut notes) = docker_wanted(upstreams);
    let want: Vec<String> = wanted.iter().map(docker_url).collect();
    let os = running.os.as_deref().unwrap_or_default();
    let name = running.name.as_deref().unwrap_or_default();
    let (who, elsewhere) = if os.contains("Docker Desktop") {
        ("Docker Desktop".to_string(), "Docker Desktop's Settings > Docker Engine".to_string())
    } else if os.contains("OrbStack") {
        ("OrbStack".to_string(), "~/.orbstack/config/docker.json".to_string())
    } else if name.starts_with("colima") {
        ("Colima".to_string(), "the docker section of colima start --edit".to_string())
    } else if os.contains("Rancher Desktop") || name.contains("rancher-desktop") {
        ("Rancher Desktop".to_string(), "/etc/docker/daemon.json in Rancher Desktop's VM, through a provisioning script".to_string())
    } else if let Some(context) = context {
        (format!("Docker Engine ({context})"), format!("/etc/docker/daemon.json on the computer the {context} context reaches"))
    } else {
        ("Docker Engine".to_string(), "/etc/docker/daemon.json, then sudo systemctl reload docker".to_string())
    };
    let mut n = EngineMirrors::new(EngineKind::Docker, who.clone(), ApplyState::ReadOnly, "");
    n.mirrors = Some(mirrors.to_vec());
    n.elsewhere = Some(elsewhere.clone());
    n.summary = match (mirrors.is_empty(), want.is_empty()) {
        (true, true) => format!("{who} pulls from Docker Hub directly."),
        (false, true) => format!("{who} pulls Docker Hub images through {}, from its own settings.", shown(mirrors)),
        (true, false) => format!("{who} pulls from Docker Hub directly. Add Quayside's mirrors to its settings to use them."),
        (false, false) if same_list(mirrors, &want) => format!("{who} pulls Docker Hub images through {}, as Quayside does.", shown(mirrors)),
        (false, false) => format!("{who} pulls Docker Hub images through {}, not Quayside's mirrors.", shown(mirrors)),
    };
    if !want.is_empty() {
        n.matches = Some(same_list(mirrors, &want));
        n.snippet = Some(snippet(&want));
    }
    notes.extend(loopback_note(&wanted.iter().collect::<Vec<_>>(), &who));
    n.notes = notes;
    n
}

/// WSL Containers: its settings have no mirrors.
pub fn wslc_state() -> EngineMirrors {
    EngineMirrors::new(
        EngineKind::Wslc,
        EngineKind::Wslc.display_name(),
        ApplyState::Unsupported,
        "WSL Containers has no mirror setting: its settings.yaml has none, so it pulls from each registry directly. Quayside's own reads still go through your mirrors.",
    )
}

/// Apple's containers: `container` names a default registry, but has no mirrors.
pub fn apple_state() -> EngineMirrors {
    EngineMirrors::new(
        EngineKind::Apple,
        EngineKind::Apple.display_name(),
        ApplyState::Unsupported,
        "Apple's container tool has no mirror setting, only a default registry, so it pulls from each registry directly. Quayside's own reads still go through your mirrors.",
    )
}

/// Windows containers: the engine reads mirrors from a daemon.json only administrators can change.
pub fn windows_state() -> EngineMirrors {
    EngineMirrors::new(
        EngineKind::WindowsContainers,
        EngineKind::WindowsContainers.display_name(),
        ApplyState::Unsupported,
        "Quayside can't set the Windows engine's mirrors yet: they go in its daemon.json, in a folder only administrators can change. It pulls from each registry directly. Quayside's own reads still go through your mirrors.",
    )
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

fn host_of(backend: &Backend) -> Host {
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

type Kept = HashMap<EngineKind, (String, Vec<String>, Instant, EngineMirrors)>;
static STATUS: Mutex<Option<Kept>> = Mutex::new(None);

/// A digest of the list, so a kept status from before a change isn't shown after it.
fn list_key(upstreams: &[Upstream]) -> String {
    sha256_hex(serde_json::to_string(upstreams).unwrap_or_default().as_bytes())
}

fn kept(backend: &Backend, key: &str) -> Option<EngineMirrors> {
    let all = STATUS.lock_safe();
    let (k, prefix, at, status) = all.as_ref()?.get(&backend.kind)?;
    (k == key && *prefix == backend.prefix && at.elapsed() < STATUS_TTL).then(|| status.clone())
}

fn keep(backend: &Backend, key: String, status: &EngineMirrors) {
    STATUS.lock_safe().get_or_insert_with(HashMap::new).insert(backend.kind, (key, backend.prefix.clone(), Instant::now(), status.clone()));
}

/// Forgets every kept status, after the list changes.
pub fn forget_all() {
    *STATUS.lock_safe() = None;
}

fn forget(kind: EngineKind) {
    if let Some(all) = STATUS.lock_safe().as_mut() {
        all.remove(&kind);
    }
}

/// What Settings last read from an engine, however long ago, for agents that mustn't run anything.
pub fn last_read(kind: EngineKind) -> Option<EngineMirrors> {
    STATUS.lock_safe().as_ref()?.get(&kind).map(|(.., status)| status.clone())
}

/// The engine's mirrors, kept for a minute unless `refresh`.
pub async fn status(backend: &Backend, refresh: bool) -> EngineMirrors {
    let upstreams = super::effective();
    let key = list_key(&upstreams);
    if !refresh && let Some(status) = kept(backend, &key) {
        return status;
    }
    let status = read(backend, &upstreams).await;
    keep(backend, key, &status);
    status
}

async fn docker_facts(backend: &Backend, distro: &str) -> EngineResult<DockerFacts> {
    cli::run(&backend.exe, &as_root(distro, DOCKER_READ, &[]), QUERY_TIMEOUT).await.map(|out| parse_docker_facts(&out))
}

async fn podman_info(backend: &Backend) -> Option<HashMap<String, Vec<String>>> {
    let out = backend.run(strings(&["info", "--format", "json"]), QUERY_TIMEOUT).await.ok()?;
    serde_json::from_str::<Value>(out.trim()).ok().map(|v| podman_info_mirrors(&v))
}

async fn read(backend: &Backend, upstreams: &[Upstream]) -> EngineMirrors {
    match host_of(backend) {
        Host::Wslc => wslc_state(),
        Host::Apple => apple_state(),
        Host::Windows => windows_state(),
        Host::DockerInWsl { distro } => match docker_facts(backend, &distro).await {
            Ok(facts) => docker_in_wsl_state(&distro, &facts, upstreams),
            Err(e) => EngineMirrors::failed(EngineKind::Docker, format!("Docker Engine in {distro}"), &e),
        },
        Host::DockerElsewhere => match backend.run(strings(&["info", "--format", "{{json .}}"]), QUERY_TIMEOUT).await {
            Ok(out) => {
                let info: Value = serde_json::from_str(out.trim()).unwrap_or_default();
                let mirrors: Vec<String> = info
                    .pointer("/RegistryConfig/Mirrors")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let context = backend.prefix.windows(2).find(|w| w[0] == "--context").map(|w| w[1].as_str());
                docker_elsewhere_state(&Running::from_info(&info), &mirrors, context, upstreams)
            }
            Err(e) => EngineMirrors::failed(EngineKind::Docker, "Docker Engine", &e),
        },
        Host::PodmanNative => match native_conf_path() {
            Some(path) => {
                let existing = tokio::fs::read_to_string(&path).await.ok();
                let info = podman_info(backend).await;
                podman_native_state(&path, existing.as_deref(), info.as_ref(), upstreams)
            }
            None => EngineMirrors::new(EngineKind::Podman, "Podman", ApplyState::Unsupported, "Quayside couldn't find your home folder for Podman's settings."),
        },
        Host::PodmanMachine => match running_machine(backend).await {
            Ok(machine) => match backend.run(machine_ssh(&machine, PODMAN_READ.into()), QUERY_TIMEOUT).await {
                Ok(out) => {
                    let conf = out.lines().find_map(|l| l.trim().strip_prefix("conf=")).map(str::to_string).filter(|c| c.len() == 64);
                    let info = podman_info(backend).await;
                    podman_machine_state(&machine, conf.as_deref(), info.as_ref(), upstreams)
                }
                Err(e) => EngineMirrors::failed(EngineKind::Podman, format!("Podman machine {machine}"), &e),
            },
            Err(e) => EngineMirrors::failed(EngineKind::Podman, "Podman", &e),
        },
    }
}

/// Writes Quayside's mirrors into the engine, or takes them out when there are none, and has the
/// engine read them. Does nothing when the engine already has them. Containers keep running.
pub async fn apply(backend: &Backend) -> EngineResult<EngineMirrors> {
    let upstreams = super::effective();
    forget(backend.kind);
    let result = match host_of(backend) {
        Host::DockerInWsl { distro } => apply_docker(backend, &distro, &upstreams).await,
        Host::PodmanMachine | Host::PodmanNative => apply_podman(backend, &upstreams).await,
        Host::DockerElsewhere | Host::Wslc | Host::Apple | Host::Windows => Err(EngineError::Unsupported(read(backend, &upstreams).await.summary)),
    };
    crate::telemetry::outcome(
        "registry.mirrors-applied",
        format_args!("Apply registry mirrors to {}", backend.kind.display_name()),
        &[("quayside.engine", backend.kind.display_name().into())],
        &result,
    );
    result?;
    Ok(status(backend, true).await)
}

async fn apply_docker(backend: &Backend, distro: &str, upstreams: &[Upstream]) -> EngineResult<()> {
    let facts = docker_facts(backend, distro).await?;
    let row = docker_in_wsl_state(distro, &facts, upstreams);
    match row.state {
        ApplyState::Applied => return Ok(()),
        ApplyState::NeedsRestart => {
            cli::run(&backend.exe, &as_root(distro, DOCKER_RELOAD, &[]), ACTION_TIMEOUT).await?;
        }
        ApplyState::NotApplied => {
            let (wanted, _) = docker_wanted(upstreams);
            let want: Vec<String> = wanted.iter().map(docker_url).collect();
            let after = daemon_json_after(facts.content.as_deref(), &want).ok_or_else(|| EngineError::InvalidInput(row.summary.clone()))?;
            let sha = facts.sha.clone().unwrap_or_else(|| "none".into());
            let digest = stamp(&want);
            cli::run_with_input(&backend.exe, &as_root(distro, DOCKER_APPLY, &[&facts.file, &sha, &digest]), after.as_bytes(), ACTION_TIMEOUT).await?;
        }
        _ => return Err(EngineError::Unsupported(row.summary)),
    }
    // dockerd reloads in the background: wait until `docker info` shows the mirrors.
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let facts = docker_facts(backend, distro).await?;
        if docker_in_wsl_state(distro, &facts, upstreams).state == ApplyState::Applied {
            break;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    Ok(())
}

async fn apply_podman(backend: &Backend, upstreams: &[Upstream]) -> EngineResult<()> {
    let want = podman_conf(upstreams);
    if podman::NATIVE {
        let path = native_conf_path().ok_or_else(|| EngineError::Io("Quayside couldn't find your home folder for Podman's settings.".into()))?;
        let file = path.clone();
        tokio::task::spawn_blocking(move || match want {
            Some(text) => crate::persist::write_atomic(&file, text.as_bytes()),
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
        return Ok(());
    }
    let machine = running_machine(backend).await?;
    let conf = backend.run(machine_ssh(&machine, PODMAN_READ.into()), QUERY_TIMEOUT).await?;
    let written = conf.lines().find_map(|l| l.trim().strip_prefix("conf=")).map(str::to_string) == want.as_deref().map(|w| sha256_hex(w.as_bytes()));
    if written {
        backend.run(machine_ssh(&machine, PODMAN_RESTART.into()), ACTION_TIMEOUT).await?;
    } else {
        backend.run_input(machine_ssh(&machine, podman_apply_command()), want.unwrap_or_default().as_bytes(), ACTION_TIMEOUT).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
