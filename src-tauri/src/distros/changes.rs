//! What turning a distro on changes in it, recorded so turning it off undoes exactly that.
//!
//! Each change is made with a small fixed script run through `wsl.exe`; paths and contents reach
//! it as arguments and on standard input, never in its text. A file is only removed or restored
//! when it still holds what Quayside wrote.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::wsl::{self, As};
use crate::engine::error::{EngineError, EngineResult};

pub const FILE: &str = "wsl-integration.json";
pub const CONTEXT: &str = crate::dockerapi::CONTEXT_NAME;
pub const UNIT: &str = "quayside-wsl-relay.service";
pub const BLOCK_START: &str = "# >>> quayside >>>";
pub const BLOCK_END: &str = "# <<< quayside <<<";

/// How the relay starts when the distro does.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Start {
    /// A systemd user unit, in distros that boot with systemd.
    Systemd,
    /// A line in the shell profile, everywhere else.
    Profile,
}

/// The choices the person makes when turning a distro on.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// Make `quayside` the Docker context `docker` uses.
    pub current_context: bool,
    /// Set `DOCKER_HOST` in the shell profile, for tools that don't read contexts.
    pub docker_host: bool,
    /// Link `/var/run/docker.sock` to the relay's socket. Runs as root in the distro.
    pub root_socket: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { current_context: true, docker_host: false, root_socket: false }
    }
}

/// One change Quayside made in a distro.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    /// A folder that wasn't there.
    #[serde(rename_all = "camelCase")]
    Dir {
        path: String,
        #[serde(default)]
        root: bool,
    },
    /// A file Quayside wrote, with its SHA-256 and what it held before, when it existed.
    #[serde(rename_all = "camelCase")]
    File {
        path: String,
        sha256: String,
        #[serde(default)]
        previous: Option<String>,
        #[serde(default)]
        root: bool,
    },
    /// Quayside's lines, between its markers, in a shell profile.
    #[serde(rename_all = "camelCase")]
    Block { path: String, created: bool },
    #[serde(rename_all = "camelCase")]
    Link {
        path: String,
        target: String,
        #[serde(default)]
        root: bool,
    },
    /// `currentContext` in Docker's `config.json`, and what it was.
    #[serde(rename_all = "camelCase")]
    CurrentContext { path: String, previous: Option<String>, created: bool },
    /// The `[boot]` command in `/etc/wsl.conf` that links `/var/run/docker.sock` at each start.
    #[serde(rename_all = "camelCase")]
    BootCommand { path: String, command: String },
    /// The relay, started.
    Relay,
}

impl Change {
    pub fn root(&self) -> bool {
        match self {
            Change::Dir { root, .. } | Change::File { root, .. } | Change::Link { root, .. } => *root,
            Change::BootCommand { .. } => true,
            _ => false,
        }
    }

    /// The change in a sentence, for the list of what turning the distro off removes.
    pub fn describe(&self) -> String {
        match self {
            Change::Dir { path, .. } => format!("Made the folder {path}"),
            Change::File { path, previous: Some(_), .. } => format!("Replaced {path}"),
            Change::File { path, .. } => format!("Wrote {path}"),
            Change::Block { path, .. } => format!("Added Quayside's lines to {path}"),
            Change::Link { path, target, .. } => format!("Linked {path} to {target}"),
            Change::CurrentContext { path, previous, .. } => match previous {
                Some(previous) => format!("Made quayside the current Docker context in {path}, in place of {previous}"),
                None => format!("Made quayside the current Docker context in {path}"),
            },
            Change::BootCommand { path, .. } => format!("Added a boot command to {path}"),
            Change::Relay => "Started the relay".into(),
        }
    }
}

/// Everything Quayside changed in one distro.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DistroRecord {
    pub enabled_at_ms: u64,
    pub user: String,
    pub home: String,
    pub start: Start,
    pub options: Options,
    /// The relay copied in, to tell when Quayside ships a different one.
    pub relay_sha256: String,
    /// `quayside.exe` as the distro sees it.
    pub bridge: String,
    /// `quayside.exe` on Windows, to tell when Quayside moved.
    #[serde(default)]
    pub quayside: String,
    pub changes: Vec<Change>,
}

/// `wsl-integration.json` in Quayside's data folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub distros: BTreeMap<String, DistroRecord>,
}

fn version() -> u32 {
    1
}

impl Record {
    pub fn load(data_dir: &Path) -> Record {
        crate::persist::load_json(&data_dir.join(FILE)).unwrap_or(Record { version: 1, distros: BTreeMap::new() })
    }

    pub fn save(&self, data_dir: &Path) -> EngineResult<()> {
        crate::persist::write_json(&data_dir.join(FILE), self).map_err(|e| EngineError::Io(format!("Couldn't save {FILE}: {e}")))
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

// ───────────── What gets written ─────────────

pub fn socket(home: &str) -> String {
    format!("{home}/{}", quayside_wsl_relay::paths::SOCKET)
}

pub fn docker_host(home: &str) -> String {
    format!("unix://{}", socket(home))
}

/// The lines Quayside adds to a shell profile.
pub fn profile_block() -> String {
    format!(
        "{BLOCK_START}\n# Added by Quayside, so Docker here reaches the engine selected in Quayside. Turn it off in Quayside's Settings > WSL distros.\n[ -f \"$HOME/.quayside/env.sh\" ] && . \"$HOME/.quayside/env.sh\"\n{BLOCK_END}\n"
    )
}

/// `text` with Quayside's block: in place of the one it has, or after a blank line at the end.
pub fn with_block(text: &str, block: &str) -> String {
    let (without, _) = without_block(text);
    let mut out = without;
    if !out.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str(block);
    out
}

/// `text` without Quayside's block and the blank line it adds before it, and whether it had one.
pub fn without_block(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == BLOCK_START) else { return (text.to_string(), false) };
    let Some(end) = lines[start..].iter().position(|l| l.trim_end() == BLOCK_END).map(|i| start + i) else { return (text.to_string(), false) };
    let before = if start > 0 && lines[start - 1].trim().is_empty() { start - 1 } else { start };
    let mut out: String = lines[..before].concat();
    out.push_str(&lines[end + 1..].concat());
    (out, true)
}

/// `~/.quayside/env.sh`, which the profile block runs. With `DOCKER_HOST` set, Testcontainers also
/// learns which socket to mount into its containers: the engine's own, not the relay's.
pub fn env_script(home: &str, start: bool, docker_host_var: bool) -> String {
    let mut text = "# Written by Quayside. Settings > WSL distros in Quayside changes or removes it.\n".to_string();
    if start {
        text.push_str("\"$HOME/.quayside/bin/quayside-wsl-relay\" start >/dev/null 2>&1\n");
    }
    if docker_host_var {
        text.push_str(&format!("export DOCKER_HOST=\"{}\"\nexport TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE=/var/run/docker.sock\n", docker_host(home)));
    }
    text
}

/// fish reads its own syntax, from a file of its own.
pub fn fish_script(home: &str, start: bool, docker_host_var: bool) -> String {
    let mut text = "# Written by Quayside. Settings > WSL distros in Quayside changes or removes it.\n".to_string();
    if start {
        text.push_str("\"$HOME/.quayside/bin/quayside-wsl-relay\" start >/dev/null 2>&1\n");
    }
    if docker_host_var {
        text.push_str(&format!("set -gx DOCKER_HOST \"{}\"\nset -gx TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE /var/run/docker.sock\n", docker_host(home)));
    }
    text
}

pub fn unit_file() -> String {
    "# Written by Quayside. Settings > WSL distros in Quayside removes it.\n[Unit]\nDescription=Quayside's Docker relay: Docker here reaches the engine selected in Quayside\n\n[Service]\nExecStart=%h/.quayside/bin/quayside-wsl-relay serve\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=default.target\n".into()
}

pub fn context_meta_path(home: &str) -> String {
    format!("{home}/.docker/contexts/meta/{}/meta.json", sha256_hex(CONTEXT.as_bytes()))
}

pub fn context_meta(home: &str) -> String {
    let mut meta = crate::dockerapi::context_meta(CONTEXT, &docker_host(home));
    meta["Metadata"]["Description"] = serde_json::Value::String("Quayside: the engine selected in Quayside on Windows".into());
    format!("{}\n", serde_json::to_string_pretty(&meta).unwrap_or_default())
}

pub fn tmpfiles_conf(home: &str) -> String {
    format!("# Written by Quayside. Settings > WSL distros in Quayside removes it.\nL /run/docker.sock - - - - {}\n", socket(home))
}

pub fn boot_command(home: &str) -> String {
    format!("ln -sfn {} /run/docker.sock", socket(home))
}

/// `wsl.conf` with a `[boot]` command added. Refused when it already has one: WSL runs only one.
pub fn with_boot_command(text: &str, command: &str) -> Result<String, String> {
    if wsl::parse_wsl_conf(text).boot_command.is_some() {
        return Err("/etc/wsl.conf already has a boot command, and WSL runs only one.".into());
    }
    let line = format!("command = {command}\n");
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    if let Some(boot) = lines.iter().position(|l| l.trim().eq_ignore_ascii_case("[boot]")) {
        lines.insert(boot + 1, line);
        if !lines[boot].ends_with('\n') {
            lines[boot].push('\n');
        }
        return Ok(lines.concat());
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!("[boot]\n{line}"));
    Ok(out)
}

/// `wsl.conf` without Quayside's boot command, and without the `[boot]` heading if that leaves it empty.
pub fn without_boot_command(text: &str, command: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some(at) = lines.iter().position(|l| l.split_once('=').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("command") && v.trim() == command)) else {
        return text.to_string();
    };
    let mut kept: Vec<&str> = lines.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, l)| *l).collect();
    // A [boot] heading left with nothing under it goes too, with the blank line before it.
    if let Some(boot) = kept.iter().position(|l| l.trim().eq_ignore_ascii_case("[boot]")) {
        let empty = kept[boot + 1..].iter().take_while(|l| !l.trim().starts_with('[')).all(|l| l.trim().is_empty());
        if empty {
            let end = kept[boot + 1..].iter().position(|l| l.trim().starts_with('[')).map_or(kept.len(), |i| boot + 1 + i);
            let start = if boot > 0 && kept[boot - 1].trim().is_empty() && end == kept.len() { boot - 1 } else { boot };
            kept.drain(start..end);
        }
    }
    kept.concat()
}

// ───────────── Making and undoing changes ─────────────

/// Writes `$1` from standard input with mode `$2`, through a temporary file. `$3` is what the file
/// must hold first: `absent`, `any`, or a SHA-256. Prints the folders it had to make.
const WRITE: &str = r#"set -e
f=$1
[ -L "$f" ] && f=$(readlink -f "$f")
d=$(dirname "$f"); made=""
while [ ! -d "$d" ]; do made="$d
$made"; d=$(dirname "$d"); done
case "$3" in
  absent) [ ! -e "$f" ] || { echo "$f appeared while Quayside was working" >&2; exit 3; } ;;
  any) ;;
  *) [ "$(sha256sum "$f" 2>/dev/null | cut -d' ' -f1)" = "$3" ] || { echo "$f changed while Quayside was working" >&2; exit 3; } ;;
esac
mkdir -p "$(dirname "$f")"
mode=$2
[ "$mode" = keep ] && mode=$(stat -c %a "$f" 2>/dev/null || echo 644)
cat > "$f.quayside-new"
chmod "$mode" "$f.quayside-new"
mv -f "$f.quayside-new" "$f"
printf '%s' "$made"
"#;

/// Prints `$1`, or exits 9 when there's nothing there.
const READ: &str = r#"[ -e "$1" ] || exit 9
cat -- "$1""#;

/// The SHA-256 of `$1`, or nothing when it isn't there.
const HASH: &str = r#"[ -f "$1" ] && sha256sum -- "$1" | cut -d' ' -f1; true"#;

/// Links `$2` to `$1`, printing the folders it had to make. Refuses to replace anything but a link.
const LINK: &str = r#"set -e
[ ! -e "$2" ] || [ -L "$2" ] || { echo "$2 is already there" >&2; exit 3; }
d=$(dirname "$2"); made=""
while [ ! -d "$d" ]; do made="$d
$made"; d=$(dirname "$d"); done
mkdir -p "$(dirname "$2")"
ln -sfn -- "$1" "$2"
printf '%s' "$made"
"#;

/// Removes the link `$1` if it still points at `$2`.
const UNLINK: &str = r#"[ "$(readlink -- "$1" 2>/dev/null)" = "$2" ] && rm -f -- "$1"; true"#;

/// Removes the relay's own files from `$1` (`~/.quayside`), then the folder if that empties it.
/// Prints what's left when something else is in it.
const REMOVE_DIR: &str = r#"case "$1" in */.quayside) rm -f -- "$1/docker.sock" "$1/relay.lock" "$1/relay.state" "$1/relay.tmp" "$1/relay.log" ;; esac
rmdir -- "$1" 2>/dev/null || ls -A -- "$1" 2>/dev/null; true"#;

/// Has the user's systemd forget a unit that's gone. A user manager that isn't running is fine.
pub const RELOAD: &str = r#"XDG_RUNTIME_DIR=/run/user/$(id -u) systemctl --user daemon-reload 2>/dev/null; true"#;

/// Starts the relay's unit, falling back to starting it directly when the user's systemd can't.
pub const START_UNIT: &str = r#"export XDG_RUNTIME_DIR=/run/user/$(id -u)
if systemctl --user daemon-reload 2>/dev/null && systemctl --user start quayside-wsl-relay.service 2>/dev/null; then echo systemd; exit 0; fi
"$HOME/.quayside/bin/quayside-wsl-relay" start && echo direct"#;

/// One distro, and how to reach it.
pub struct Distro<'a> {
    pub wsl: &'a Path,
    pub name: &'a str,
}

fn user(root: bool) -> As {
    if root { As::Root } else { As::User }
}

fn failed(what: &str, ran: &wsl::Ran) -> EngineError {
    EngineError::Command { message: format!("{what}: {}", ran.error()), detail: None }
}

impl Distro<'_> {
    pub async fn read(&self, root: bool, path: &str) -> EngineResult<Option<String>> {
        let ran = wsl::script(self.wsl, self.name, user(root), READ, &[path], None).await?;
        match ran.code {
            Some(0) => Ok(Some(ran.stdout)),
            Some(9) => Ok(None),
            _ => Err(failed(&format!("Couldn't read {path}"), &ran)),
        }
    }

    pub async fn hash(&self, root: bool, path: &str) -> EngineResult<Option<String>> {
        let ran = wsl::script(self.wsl, self.name, user(root), HASH, &[path], None).await?;
        Ok(Some(ran.stdout.trim().to_string()).filter(|h| h.len() == 64))
    }

    /// Writes a file; returns the folders it made, top first.
    pub async fn write(&self, root: bool, path: &str, mode: &str, contents: &[u8], expect: &str) -> EngineResult<Vec<String>> {
        let ran = wsl::script(self.wsl, self.name, user(root), WRITE, &[path, mode, expect], Some(contents)).await?;
        if !ran.ok() {
            return Err(failed(&format!("Couldn't write {path}"), &ran));
        }
        Ok(ran.stdout.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
    }

    pub async fn link(&self, root: bool, path: &str, target: &str) -> EngineResult<Vec<String>> {
        let ran = wsl::script(self.wsl, self.name, user(root), LINK, &[target, path], None).await?;
        if !ran.ok() {
            return Err(failed(&format!("Couldn't link {path}"), &ran));
        }
        Ok(ran.stdout.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
    }

    pub async fn remove(&self, root: bool, path: &str) -> EngineResult<()> {
        let ran = wsl::exec(self.wsl, self.name, user(root), &["rm", "-f", "--", path], None, wsl::TIMEOUT).await?;
        if ran.ok() { Ok(()) } else { Err(failed(&format!("Couldn't remove {path}"), &ran)) }
    }

    /// Runs the installed relay with one of its subcommands.
    pub async fn relay(&self, home: &str, command: &str) -> EngineResult<wsl::Ran> {
        let relay = format!("{home}/{}", quayside_wsl_relay::paths::BIN);
        wsl::exec(self.wsl, self.name, As::User, &[&relay, command], None, wsl::TIMEOUT).await
    }
}

/// The record for folders a change made, deepest last.
pub fn made_dirs(made: Vec<String>, root: bool) -> Vec<Change> {
    made.into_iter().map(|path| Change::Dir { path, root }).collect()
}

/// Undoes one change. `Ok(Some(note))` when it left something as it was, and why.
pub async fn undo(d: &Distro<'_>, record: &DistroRecord, change: &Change) -> EngineResult<Option<String>> {
    match change {
        Change::Relay => {
            let ran = d.relay(&record.home, "stop").await?;
            if !ran.ok() && ran.code != Some(127) && !ran.stderr.contains("No such file") {
                return Err(failed("Couldn't stop the relay", &ran));
            }
            if record.start == Start::Systemd {
                let _ = wsl::script(d.wsl, d.name, As::User, RELOAD, &[], None).await;
            }
            // Folders containers mounted from the distro, shared with the engine while it was on.
            super::folders::unshare(d.wsl, d.name).await;
            Ok(None)
        }
        Change::File { path, sha256, previous, root } => match d.hash(*root, path).await? {
            None => Ok(None),
            Some(now) if now == *sha256 => {
                match previous {
                    Some(previous) => {
                        d.write(*root, path, "keep", previous.as_bytes(), sha256).await?;
                    }
                    None => d.remove(*root, path).await?,
                }
                Ok(None)
            }
            Some(_) => Ok(Some(format!("Left {path} as it is: it changed after Quayside wrote it."))),
        },
        Change::Block { path, created } => {
            let Some(text) = d.read(false, path).await? else { return Ok(None) };
            let (without, had) = without_block(&text);
            if !had {
                return Ok(None);
            }
            if *created && without.trim().is_empty() {
                d.remove(false, path).await?;
            } else {
                d.write(false, path, "keep", without.as_bytes(), &sha256_hex(text.as_bytes())).await?;
            }
            Ok(None)
        }
        Change::Link { path, target, root } => {
            let ran = wsl::script(d.wsl, d.name, user(*root), UNLINK, &[path, target], None).await?;
            if ran.ok() { Ok(None) } else { Err(failed(&format!("Couldn't remove {path}"), &ran)) }
        }
        Change::Dir { path, root } => {
            let ran = wsl::script(d.wsl, d.name, user(*root), REMOVE_DIR, &[path], None).await?;
            let left: Vec<&str> = ran.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            Ok((!left.is_empty()).then(|| format!("Left {path} in place: it also holds {}.", left.join(", "))))
        }
        Change::CurrentContext { path, previous, created } => {
            let Some(text) = d.read(false, path).await? else { return Ok(None) };
            let Ok(config) = serde_json::from_str::<serde_json::Value>(&text) else {
                return Ok(Some(format!("Left {path} as it is: it isn't valid JSON anymore.")));
            };
            if config.get("currentContext").and_then(|c| c.as_str()) != Some(CONTEXT) {
                return Ok(None);
            }
            let restored = crate::dockerapi::with_current_context(Some(config), previous.as_deref());
            if *created && restored.as_object().is_some_and(|o| o.is_empty()) {
                d.remove(false, path).await?;
            } else {
                let body = format!("{}\n", serde_json::to_string_pretty(&restored).unwrap_or_default());
                d.write(false, path, "keep", body.as_bytes(), &sha256_hex(text.as_bytes())).await?;
            }
            Ok(None)
        }
        Change::BootCommand { path, command } => {
            let Some(text) = d.read(true, path).await? else { return Ok(None) };
            let without = without_boot_command(&text, command);
            if without != text {
                if without.trim().is_empty() {
                    d.remove(true, path).await?;
                } else {
                    d.write(true, path, "keep", without.as_bytes(), &sha256_hex(text.as_bytes())).await?;
                }
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_block_goes_in_once_and_comes_out_cleanly() {
        let block = profile_block();
        for original in ["", "alias ll='ls -l'\n", "export PATH=\"$HOME/bin:$PATH\"\n\n# end\n"] {
            let once = with_block(original, &block);
            assert_eq!(with_block(&once, &block), once, "adding it again changes nothing");
            assert_eq!(once.matches(BLOCK_START).count(), 1);
            assert!(once.ends_with(&block));
            assert_eq!(without_block(&once), (original.to_string(), true), "taking it out leaves what was there");
        }
        // A file that didn't end its last line gets the line ended.
        assert_eq!(without_block(&with_block("set -o vi", &block)).0, "set -o vi\n");
        // Someone's lines after the block stay.
        let later = format!("{}export EDITOR=vim\n", with_block("a\n", &block));
        assert_eq!(without_block(&later).0, "a\nexport EDITOR=vim\n");
        assert_eq!(without_block("no block here\n"), ("no block here\n".to_string(), false));
        assert!(!without_block(&format!("{BLOCK_START}\nunfinished\n")).1, "a block without its end marker is left alone");
    }

    #[test]
    fn shell_scripts_say_only_what_was_chosen() {
        let both = env_script("/home/dev", true, true);
        assert!(both.contains("quayside-wsl-relay\" start") && both.contains("export DOCKER_HOST=\"unix:///home/dev/.quayside/docker.sock\""), "{both}");
        let host_only = env_script("/home/dev", false, true);
        assert!(!host_only.contains(" start") && host_only.contains("DOCKER_HOST"));
        assert!(fish_script("/home/dev", true, true).contains("set -gx DOCKER_HOST \"unix:///home/dev/.quayside/docker.sock\""));
        assert!(unit_file().contains("ExecStart=%h/.quayside/bin/quayside-wsl-relay serve"));
    }

    #[test]
    fn the_context_is_dockers_own_format() {
        let path = context_meta_path("/home/dev");
        assert!(path.starts_with("/home/dev/.docker/contexts/meta/") && path.ends_with("/meta.json"));
        let meta: serde_json::Value = serde_json::from_str(&context_meta("/home/dev")).unwrap();
        assert_eq!(meta["Name"], "quayside");
        assert_eq!(meta["Endpoints"]["docker"]["Host"], "unix:///home/dev/.quayside/docker.sock");
        // The folder is the SHA-256 of the name, as the docker CLI makes it and Quayside does on Windows.
        let windows = crate::dockerapi::context_meta_path(Path::new("config"), CONTEXT);
        let digest = windows.parent().and_then(|p| p.file_name()).unwrap().to_string_lossy().into_owned();
        assert!(path.contains(&format!("/{digest}/")), "{path}");
    }

    #[test]
    fn a_boot_command_goes_in_and_out_exactly() {
        let command = boot_command("/home/dev");
        let empty = with_boot_command("", &command).unwrap();
        assert_eq!(empty, format!("[boot]\ncommand = {command}\n"));
        assert_eq!(without_boot_command(&empty, &command), "");
        let systemd = "[boot]\nsystemd=true\n\n[user]\ndefault=dev\n";
        let added = with_boot_command(systemd, &command).unwrap();
        assert!(added.starts_with(&format!("[boot]\ncommand = {command}\nsystemd=true")), "{added}");
        assert_eq!(without_boot_command(&added, &command), systemd);
        let other = "[user]\ndefault=dev";
        let added = with_boot_command(other, &command).unwrap();
        assert_eq!(without_boot_command(&added, &command), "[user]\ndefault=dev\n");
        assert!(with_boot_command("[boot]\ncommand = service ssh start\n", &command).is_err(), "WSL runs only one");
        assert_eq!(without_boot_command("[boot]\ncommand = service ssh start\n", &command), "[boot]\ncommand = service ssh start\n");
    }

    #[test]
    fn the_record_from_0_12_0_still_loads() {
        let record: Record = crate::persist::fixtures::load("v0.12.0/wsl-integration.json");
        assert_eq!(record.version, 1);
        let ubuntu = &record.distros["Ubuntu-24.04"];
        assert_eq!((ubuntu.user.as_str(), ubuntu.start), ("dev", Start::Systemd));
        assert_eq!(ubuntu.options, Options { current_context: true, docker_host: false, root_socket: false });
        assert!(ubuntu.changes.contains(&Change::Relay));
        assert!(ubuntu.changes.iter().any(|c| matches!(c, Change::CurrentContext { previous: Some(p), .. } if p == "default")));
        let alpine = &record.distros["Alpine"];
        assert_eq!(alpine.start, Start::Profile);
        assert!(alpine.changes.iter().any(|c| matches!(c, Change::Block { path, created: false } if path == "/root/.profile")));
        assert!(alpine.changes.iter().any(|c| c.root()), "the /var/run/docker.sock link ran as root");
    }
}
