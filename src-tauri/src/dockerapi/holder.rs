//! Who holds a Docker API pipe Quayside couldn't open, on Windows.
//!
//! Every account and session on a computer shares one set of pipe names, so another account, or a
//! sandboxed program of your own, can make `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker`
//! before Quayside starts. Docker clients can't check who answers a pipe, so the check is
//! Quayside's: it connects as a client, sends nothing, and asks Windows which process serves the
//! pipe, which account runs it, at what integrity level and with which program (`identify`). That
//! decides what Settings says, whether Settings and an insight warn, and whether Quayside's own
//! endpoint moves to a name nobody else can guess (`fallback_address`). A holder Windows doesn't
//! describe stays unknown; Quayside never guesses one.
//!
//! macOS and Linux need none of this: the endpoint there is a `0600` socket in a folder only the
//! user can open (`mcp::pipe`).

// Only Windows has pipe names to share; the types are used everywhere, the lookups only there.
#![cfg_attr(not(windows), allow(dead_code))]

use std::{io, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp::pipe::trusted_level;

/// Who holds a pipe, as far as Windows says.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Holder {
    /// Another copy of Quayside running as you.
    Quayside,
    /// A program running as you at Medium integrity or higher: Docker Desktop, Podman or another,
    /// by its file name when Quayside doesn't know it.
    Yours { program: Option<String> },
    /// Windows or one of its services (SYSTEM, LocalService, NetworkService, `NT SERVICE\…`), or a
    /// program an administrator ran elevated.
    System { program: Option<String> },
    /// A program running as you below Medium integrity, such as one in a sandbox.
    Sandboxed { program: Option<String> },
    /// Another account on this computer, by name when Windows has one.
    Account { name: Option<String> },
    /// A pipe this user can't open, so its holder can't be read. Docker tools running as this user
    /// can't open it either.
    Closed,
    /// Windows didn't say.
    Unknown,
}

/// Programs Quayside names by product rather than by file.
const PRODUCTS: [&str; 4] = ["Docker Desktop", "Docker Engine", "Podman", "Quayside"];

impl Holder {
    /// Docker clients that reach this holder hand it what they send, `docker login` passwords and
    /// build contexts included, across a boundary Windows otherwise keeps.
    pub fn untrusted(&self) -> bool {
        matches!(self, Holder::Sandboxed { .. } | Holder::Account { .. })
    }

    /// Who, to start a sentence: "Another account on this computer (PC\eve)".
    pub fn who(&self) -> String {
        match self {
            Holder::Quayside => "Another copy of Quayside running as you".into(),
            Holder::Yours { program: Some(p) } if PRODUCTS.contains(&p.as_str()) => p.clone(),
            Holder::Yours { program: Some(p) } => format!("Your program {p}"),
            Holder::Yours { program: None } => "Another program of yours".into(),
            Holder::System { program: Some(p) } => format!("{p}, a Windows service,"),
            Holder::System { program: None } => "A Windows service or an administrator".into(),
            Holder::Sandboxed { program: Some(p) } => format!("A sandboxed program running as you ({p})"),
            Holder::Sandboxed { program: None } => "A sandboxed program running as you".into(),
            Holder::Account { name: Some(n) } => format!("Another account on this computer ({n})"),
            Holder::Account { name: None } => "Another account on this computer".into(),
            Holder::Closed => "A program Windows doesn't let you connect to".into(),
            Holder::Unknown => "Another program".into(),
        }
    }

    /// What ends its hold: signing the account out, or closing the program.
    pub fn fix(&self) -> String {
        match self {
            Holder::Sandboxed { program: Some(p) } => format!("close {p}"),
            Holder::Sandboxed { program: None } => "close that program".into(),
            _ => "sign the other account out".into(),
        }
    }
}

/// The line under Windows' default pipe when someone else holds it.
pub fn taken_reason(holder: &Holder) -> String {
    match holder {
        h if h.untrusted() => format!("{} holds this pipe. Docker tools with no context reach that program, not Quayside or Docker Desktop.", h.who()),
        Holder::Quayside => "Another copy of Quayside running as you already serves this pipe, so this one leaves it alone.".into(),
        Holder::Closed => "Windows doesn't let you open this pipe, so Quayside can't tell which program holds it, and leaves it alone.".into(),
        Holder::Unknown => "Another program holds this pipe, and Windows didn't say which, so Quayside leaves it alone.".into(),
        h => format!("{} already serves this pipe, so Quayside leaves it alone.", h.who()),
    }
}

/// The line under Quayside's own endpoint while it serves on its fallback because `primary` is
/// held by `holder`.
pub fn fallback_reason(primary: &str, holder: &Holder) -> String {
    let why = match holder {
        Holder::Closed => format!("Windows doesn't let you open {primary}"),
        h => format!("{} holds {primary}", h.who()),
    };
    format!("{why}, so Quayside serves here instead. Set DOCKER_HOST to this address, or use the quayside context.")
}

/// What Settings and the insight warn about a pipe an untrusted holder has, and what to do. `own`
/// is for Quayside's own pipe's name, while Quayside serves on its fallback.
pub fn warning(address: &str, holder: &Holder, own: bool) -> Option<String> {
    if !holder.untrusted() {
        return None;
    }
    let who = holder.who();
    let fix = holder.fix();
    Some(if own {
        format!(
            "{who} holds {address}, so Quayside serves on a pipe of its own instead. Docker tools with DOCKER_HOST set to {address} reach that program, not Quayside. Use the quayside context, or {fix}."
        )
    } else {
        format!("{who} holds {address}. Docker tools with no context reach that program, not Quayside or Docker Desktop. Use the quayside context, or {fix}.")
    })
}

/// A pipe someone else holds, as the insight reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct TakenPipe {
    /// The name: `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker`.
    pub address: String,
    /// Whether it's Quayside's own pipe's name rather than Windows' default one.
    pub own: bool,
    pub holder: Holder,
    /// The process serving it, when Windows said.
    pub pid: Option<u32>,
    /// Where Quayside serves instead, while its own pipe's name is someone else's.
    pub instead: Option<String>,
}

// ───────────── Identifying a holder ─────────────

/// What a client finds at a pipe name.
#[derive(Debug, Clone, PartialEq)]
pub enum Peek {
    /// Nothing has the name now.
    Gone,
    /// A pipe this user can't open.
    Closed,
    /// It's there, every instance stayed busy, or Windows answered with something else.
    Silent,
    /// Connected: the server's process and the pipe's owner (its creator).
    Served { pid: Option<u32>, owner: Option<String> },
}

/// A process, as much of it as Windows shows this user. Another account's processes show nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Process {
    pub user: Option<String>,
    pub level: Option<u32>,
    /// Its program's full path.
    pub image: Option<String>,
}

/// The lookups `identify` makes, replaced in tests.
pub trait Lookup: Send + Sync {
    /// Connects to a pipe as a client and closes it again without sending anything.
    fn peek(&self, name: &str) -> Peek;
    fn process(&self, pid: u32) -> Process;
    /// `DOMAIN\name` for a SID.
    fn account(&self, sid: &str) -> Option<String>;
}

/// This Quayside: the user it runs as, its process and its integrity level.
#[derive(Debug, Clone, PartialEq)]
pub struct Me {
    pub user: String,
    pub pid: u32,
    pub level: u32,
}

/// Who holds a pipe, and the process serving it when Windows said.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub holder: Holder,
    pub pid: Option<u32>,
}

/// Windows' own accounts: SYSTEM, LocalService, NetworkService and `NT SERVICE\…`, and the
/// Administrators group, which owns what an elevated administrator makes.
fn system_account(sid: &str) -> bool {
    matches!(sid, "S-1-5-18" | "S-1-5-19" | "S-1-5-20" | "S-1-5-32-544") || sid.starts_with("S-1-5-80-")
}

/// What Quayside calls a program, from its path: Docker Desktop, Docker Engine, Podman and Quayside
/// by name, anything else by its file name. The path is a Windows one on every platform.
pub fn program_name(image: &str) -> Option<String> {
    let file = image.rsplit(['\\', '/']).next().filter(|f| !f.is_empty())?;
    let product = match file.to_ascii_lowercase().as_str() {
        "docker desktop.exe" | "com.docker.backend.exe" | "com.docker.proxy.exe" => "Docker Desktop",
        "dockerd.exe" => "Docker Engine",
        "podman.exe" | "win-sshproxy.exe" | "gvproxy.exe" => "Podman",
        "quayside.exe" => "Quayside",
        _ => return Some(file.to_string()),
    };
    Some(product.to_string())
}

/// Who holds `name`: `None` when nothing does any more, or when it's this very process, whose
/// earlier pipe is still closing. Blocks: call it off the async runtime.
pub fn identify(lookup: &dyn Lookup, me: &Me, name: &str) -> Option<Found> {
    let (pid, owner) = match lookup.peek(name) {
        Peek::Gone => return None,
        Peek::Closed => return Some(Found { holder: Holder::Closed, pid: None }),
        Peek::Silent => return Some(Found { holder: Holder::Unknown, pid: None }),
        Peek::Served { pid, owner } => (pid, owner),
    };
    if pid == Some(me.pid) {
        return None;
    }
    Some(Found { holder: describe(lookup, me, pid, owner), pid })
}

/// Who a pipe's server is, from its process (`pid`, as Windows said) and the pipe's owner.
pub fn describe(lookup: &dyn Lookup, me: &Me, pid: Option<u32>, owner: Option<String>) -> Holder {
    let process = pid.map(|p| lookup.process(p)).unwrap_or_default();
    let program = process.image.as_deref().and_then(program_name);
    match (process.user, owner) {
        (Some(user), _) if user == me.user => match process.level {
            Some(level) if !trusted_level(me.level, level) => Holder::Sandboxed { program },
            Some(_) if program.as_deref() == Some("Quayside") => Holder::Quayside,
            Some(_) => Holder::Yours { program },
            None => Holder::Unknown,
        },
        (Some(user), _) if system_account(&user) => Holder::System { program },
        (Some(user), _) => Holder::Account { name: lookup.account(&user) },
        // Another account's process can't be opened from here, but the pipe's owner can be read.
        // One of the user's own whose process won't open has a level Quayside can't see.
        (None, Some(owner)) if owner == me.user => Holder::Unknown,
        (None, Some(owner)) if system_account(&owner) => Holder::System { program: None },
        (None, Some(owner)) => Holder::Account { name: lookup.account(&owner) },
        (None, None) => Holder::Unknown,
    }
}

/// Windows' own answers.
#[cfg(windows)]
pub struct Windows;

#[cfg(windows)]
impl Lookup for Windows {
    fn peek(&self, name: &str) -> Peek {
        use crate::mcp::pipe;
        match pipe::peek(name) {
            Ok(server) => Peek::Served { pid: server.pid, owner: server.owner },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Peek::Gone,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Peek::Closed,
            Err(_) => Peek::Silent,
        }
    }

    fn process(&self, pid: u32) -> Process {
        use crate::mcp::pipe;
        Process {
            user: pipe::sid_of_pid(pid).ok(),
            level: pipe::integrity_of_pid(pid).ok(),
            image: pipe::image_of_pid(pid).ok().map(|p| p.display().to_string()),
        }
    }

    fn account(&self, sid: &str) -> Option<String> {
        crate::mcp::pipe::account_name(sid)
    }
}

#[cfg(windows)]
impl Me {
    pub fn current() -> io::Result<Me> {
        Ok(Me { user: crate::mcp::pipe::current_user_sid()?, pid: std::process::id(), level: crate::mcp::pipe::current_integrity()? })
    }
}

// ───────────── The fallback for Quayside's own pipe ─────────────

/// Where the fallback's name is kept, in Quayside's data folder, so it stays the same across restarts.
pub const FALLBACK_FILE: &str = "docker-pipe.json";

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    /// The fallback's suffix: 32 hex digits nobody else can guess.
    pub suffix: Option<String>,
}

pub fn valid_suffix(suffix: &str) -> bool {
    suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 128 bits from the system's random numbers, as hex.
pub fn new_suffix() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Quayside's own endpoint when `primary` is someone else's: `\\.\pipe\quayside-docker-<suffix>`.
pub fn fallback_address(primary: &str, suffix: &str) -> String {
    format!("{primary}-{suffix}")
}

/// The saved suffix, if there is a valid one.
pub fn saved_suffix(data_dir: &Path) -> Option<String> {
    crate::persist::load_json::<Saved>(&data_dir.join(FALLBACK_FILE)).and_then(|s| s.suffix).filter(|s| valid_suffix(s))
}

pub fn save_suffix(data_dir: &Path, suffix: &str) -> io::Result<()> {
    crate::persist::write_json(&data_dir.join(FALLBACK_FILE), &Saved { suffix: Some(suffix.to_string()) })
}

/// Where a Docker client of Quayside's own (the WSL bridge) should try: the fallback first when
/// one was ever needed, since Quayside serves there while its own name is taken, then the documented
/// name. The bridge checks that whichever answers runs as this user.
pub fn candidates(primary: &str, data_dir: Option<&Path>) -> Vec<String> {
    let fallback = data_dir.and_then(saved_suffix).map(|s| fallback_address(primary, &s));
    fallback.into_iter().chain(std::iter::once(primary.to_string())).collect()
}

// ───────────── The `quayside` context follows ─────────────

/// Whether a context's host is one of this build's own addresses: its pipe, or a fallback of it,
/// however the context spells the pipe.
pub fn own_host(host: &str, primary_host: &str) -> bool {
    use super::address::{Address, read};
    let (Some(Address::Pipe(name)), Some(Address::Pipe(primary))) = (read(host), read(primary_host)) else {
        return host == primary_host || host.strip_prefix(primary_host).and_then(|rest| rest.strip_prefix('-')).is_some_and(valid_suffix);
    };
    // Windows' pipe names ignore case.
    let (name, primary) = (name.to_ascii_lowercase(), primary.to_ascii_lowercase());
    name == primary || name.strip_prefix(&primary).and_then(|rest| rest.strip_prefix('-')).is_some_and(valid_suffix)
}

/// Points the context whose metadata is at `meta` at `served_host`, when it points at another of
/// this build's addresses. A context pointed somewhere else on purpose is left alone, and so is
/// everything else in the file. Returns whether it changed.
pub fn follow_context(meta: &Path, served_host: &str, primary_host: &str) -> io::Result<bool> {
    let text = match std::fs::read(meta) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    // Docker's file, so one Quayside can't read is left as it is rather than set aside.
    let Ok(mut value) = serde_json::from_slice::<Value>(&text) else { return Ok(false) };
    let Some(host) = value.pointer_mut("/Endpoints/docker/Host") else { return Ok(false) };
    if host.as_str() == Some(served_host) || !host.as_str().is_some_and(|h| own_host(h, primary_host)) {
        return Ok(false);
    }
    *host = Value::String(served_host.to_string());
    crate::persist::write_json(meta, &value)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
