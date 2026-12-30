//! Debug shells for containers that have no shell of their own, such as distroless and hardened
//! images. There are two ways in, and `capabilities()` says which engines can do each:
//!
//! - Toolbox: a pinned BusyBox image (netshoot when asked) runs beside the container and joins its
//!   processes and network (`--pid container:<id> --network container:<id> --cap-add SYS_PTRACE`),
//!   with `/target` linked to `/proc/1/root`, so the container's files are at `/target`. Nothing is
//!   written into the container. Docker Engine and Podman: `wslc run` has no `--pid`, and each of
//!   Apple's containers is its own VM.
//! - Copy In: a static BusyBox for the container's platform, downloaded once through Quayside's
//!   HTTP layer and checked against its pinned SHA-256, goes into `/.quayside-debug/` as one tar
//!   through the engine's `cp -` (so the folder and the file's mode come with it). It runs as the
//!   shell and is removed when the last shell using it closes. When that can't happen (Quayside
//!   quit, or the container stopped first), `debug-shells.json` remembers it, and it's removed the
//!   next time Quayside connects to the engine or the container starts. Apple's containers take
//!   the copy through the container's own `tar` (`dockerapi::apple`), so there it needs one.
//!
//! Nothing is downloaded or pulled until someone opens a debug shell, and nothing runs at idle.

use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    ACTION_TIMEOUT, Backend, ObjectType,
    cli::{self, operand},
    error::{EngineError, EngineResult},
    files::container_path,
    model::{EngineEvent, EngineKind, PullProgress, Support},
    parse::apply_pull_line,
    stoppable,
    volumes::HELPER_PREFIX,
};
use crate::{
    locks::LockExt,
    persist,
    state::AppState,
    terminal::{TerminalEvent, Terminals},
};

// ───────────── What runs the shell ─────────────

/// The image a toolbox runs, pinned by its index digest, so every platform gets the build Quayside
/// was tested with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Toolbox {
    /// BusyBox 1.37: about 2 MB, with the usual Unix tools.
    #[default]
    Busybox,
    /// netshoot 0.17: about 160 MB of network tools (curl, dig, tcpdump, nmap, iperf3 and more).
    Netshoot,
}

impl Toolbox {
    /// The image by digest, the form `pull`, `run` and `inspect` take on every engine.
    pub const fn image(self) -> &'static str {
        match self {
            Toolbox::Busybox => "docker.io/library/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028",
            Toolbox::Netshoot => "docker.io/nicolaka/netshoot@sha256:7c6d613e96cbd29bc74f2d1d35035eeb2ec5e7b1cfbbc3277bd697bc3db7b40a",
        }
    }

    /// The name and version people know it by.
    pub const fn name(self) -> &'static str {
        match self {
            Toolbox::Busybox => "BusyBox 1.37",
            Toolbox::Netshoot => "netshoot 0.17",
        }
    }
}

/// The two ways into a container without a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Strategy {
    Toolbox,
    Copy,
}

/// BusyBox for Copy In: the binary from the official `busybox:1.37-musl` image, statically linked
/// against musl so it runs in any Linux container, read from that image's one layer. The layer is
/// checked against its digest as it downloads, and the binary against its own SHA-256 before it's
/// kept or copied anywhere.
#[derive(Debug, PartialEq)]
pub struct StaticBusybox {
    /// The architecture as image inspect names it.
    pub arch: &'static str,
    /// The layer in `docker.io/library/busybox` that holds it, and the layer's size.
    pub layer: &'static str,
    pub layer_bytes: u64,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const BUSYBOX_VERSION: &str = "1.37.0";
const BUSYBOX_REPOSITORY: &str = "docker.io/library/busybox";
/// The binaries, from the `linux/amd64` and `linux/arm64` manifests of
/// `busybox:1.37-musl@sha256:ab3c17bffe320906cb217e1ef8d840a2c188a4a133b53216f6f10acb6360981d`.
pub const STATIC_BUSYBOX: &[StaticBusybox] = &[
    StaticBusybox {
        arch: "amd64",
        layer: "sha256:c5d667da52f4bd7995a1024b423218afbb209f6cc465000d5141ced100827f4a",
        layer_bytes: 871_365,
        sha256: "a8f8e4d190ee9a769d8e9487c3fd4b7031c7f3c3163bd20ab8a86d309c0a28eb",
        bytes: 1_214_736,
    },
    StaticBusybox {
        arch: "arm64",
        layer: "sha256:61debed77f7e72fe616a3e1979fb25c09fd55c1ef465ff2e3dfb0d7a9d52e96b",
        layer_bytes: 899_736,
        sha256: "4153c38e5fae82970d47f082bd2de92cc52339220a601290b415de70e3990db0",
        bytes: 1_313_000,
    },
];

/// The pinned BusyBox for an image's architecture, whether the engine says `amd64` and `arm64` (as
/// image inspect does) or the kernel's `x86_64` and `aarch64`.
pub fn static_busybox(arch: &str) -> Option<&'static StaticBusybox> {
    let arch = match arch.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x86-64" => "amd64",
        "arm64" | "aarch64" | "arm64/v8" => "arm64",
        _ => return None,
    };
    STATIC_BUSYBOX.iter().find(|b| b.arch == arch)
}

/// Where Copy In puts BusyBox, on a writable root.
pub const COPY_DIR: &str = "/.quayside-debug";
/// Inside a toolbox, where the container's own files are.
pub const TARGET: &str = "/target";
/// Labels toolbox containers, which are named `quayside-helper-debug-*` and so stay out of lists.
pub const HELPER_LABEL: &str = "dev.quayside.helper=debug";

/// The prompt both ways set, so a debug shell never passes for the container's own.
const PROMPT: &str = r"\[\033[35m\]debug\[\033[0m\] \w \$ ";

/// `sh -c` in a toolbox: link the container's root to /target and start there.
const TOOLBOX_SHELL: &str = r#"ln -s /proc/1/root /target 2>/dev/null
cd /target 2>/dev/null || cd /
export PS1="$1"
command -v bash >/dev/null 2>&1 && exec bash --norc
exec sh"#;

/// `sh -c` in a toolbox for one command (`$1` the folder, `$2…` the command).
const TOOLBOX_RUN: &str = r#"ln -s /proc/1/root /target 2>/dev/null
cd "/target$1" 2>/dev/null || cd /target 2>/dev/null || cd /
shift
exec "$@""#;

/// BusyBox's `sh -c` after Copy In: its tools go in `$1/bin`, after the container's own on PATH, and
/// its history stays in `$1`, so the shell writes nothing else into the container.
const COPY_SHELL: &str = r#"d="$1"
"$d/busybox" mkdir -p "$d/bin" && "$d/busybox" --install -s "$d/bin" 2>/dev/null
export PATH="${PATH:+$PATH:}$d/bin" HISTFILE="$d/.history" PS1="$2"
exec "$d/busybox" sh"#;

/// `COPY_SHELL` for one command (`$1` the folder, `$2…` the command). It says its PID first, so a
/// time limit can stop the command where it runs (`engine::stoppable`).
const COPY_RUN: &str = r#"echo $$
d="$1"
shift
"$d/busybox" mkdir -p "$d/bin" && "$d/busybox" --install -s "$d/bin" 2>/dev/null
export PATH="${PATH:+$PATH:}$d/bin"
exec "$@""#;

// ───────────── Which way, for which engine and container ─────────────

/// Whether a toolbox can join a container on this engine.
pub fn toolbox_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Podman => Support::Available,
        EngineKind::Wslc => Support::Unsupported {
            reason: "WSL Containers can't start a container inside another one's processes (wslc run has no --pid), so use Copy In.".into(),
        },
        EngineKind::Apple => {
            Support::Unsupported { reason: "Each of Apple's containers runs in its own VM, so a toolbox can't see another one's processes.".into() }
        }
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::unsupported("containers.debug.toolbox").unwrap_or_default().into() },
    }
}

/// Copy In needs only the engine's `cp` and `exec`, which every engine has. On Apple's containers
/// the copy also needs the container's own `tar`, which `decide` checks for. BusyBox is a Linux
/// program, so it's no use in a Windows container, which has cmd and PowerShell of its own.
pub fn copy_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::unsupported("containers.debug.copy").unwrap_or_default().into() },
        _ => Support::Available,
    }
}

/// Engines that copy files into a container with the container's own `tar`: Quayside answers
/// Docker's API for Apple's containers, which have no copy of their own.
fn copy_needs_tar(kind: EngineKind) -> bool {
    kind == EngineKind::Apple
}

/// Turns Copy In off for a container without `tar` on an engine that needs it, and picks again.
fn without_tar(kind: EngineKind, options: &mut DebugOptions, name: &str) {
    for way in options.ways.iter_mut().filter(|w| w.strategy == Strategy::Copy && w.support == Support::Available) {
        way.support = Support::Unsupported {
            reason: format!("{} copy files in with the container's own tar, and {name} has none, so there's no way to add BusyBox.", kind.display_name()),
        };
    }
    options.recommended = options.ways.iter().find(|w| w.support == Support::Available).map(|w| w.strategy);
}

/// Engines whose `cp` writes inside a running container's own mounts, so Copy In can use a tmpfs
/// on a read-only root. Podman copies from inside the container's mount namespace; Docker Engine's
/// `cp` writes beneath its tmpfs mounts and refuses a read-only root outright.
fn copies_into_mounts(kind: EngineKind) -> bool {
    kind == EngineKind::Podman
}

/// What one way can do for one container, with every engine that can do it that way.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Way {
    pub strategy: Strategy,
    #[serde(flatten)]
    pub support: Support,
    pub engines: Vec<EngineKind>,
}

/// The choice the Terminal tab offers for one container.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DebugOptions {
    pub running: bool,
    /// The image's platform, such as `linux/amd64`, when the engine reports it.
    pub platform: Option<String>,
    /// Toolbox, then Copy In.
    pub ways: Vec<Way>,
    /// Toolbox when it works here (it leaves the container untouched), else Copy In.
    pub recommended: Option<Strategy>,
    /// What Copy In adds to the container while a shell is open, in bytes.
    pub copy_bytes: Option<u64>,
    /// Where Copy In puts BusyBox.
    pub copy_dir: Option<String>,
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A container's name from its inspect, for messages.
fn name_of(inspect: &Value) -> String {
    text(inspect, "/Name").map(|n| n.trim_start_matches('/').to_string()).unwrap_or_else(|| "The container".into())
}

/// Running and not paused: what `exec` and `--pid container:` need.
fn running(inspect: &Value) -> bool {
    let state = inspect.get("State");
    let running = state.and_then(|s| s.get("Running")).and_then(Value::as_bool).unwrap_or_else(|| text(inspect, "/State/Status") == Some("running"));
    let paused = state.and_then(|s| s.get("Paused")).and_then(Value::as_bool).unwrap_or(false);
    running && !paused
}

/// The image's architecture from image inspect, such as `amd64`.
pub fn image_arch(image: &Value) -> Option<String> {
    text(image, "/Architecture").map(|a| match text(image, "/Variant") {
        Some(v) if a == "arm" => format!("{a}/{v}"),
        _ => a.to_string(),
    })
}

/// Whether mount options (`rw,exec,nosuid`) let programs run from the mount.
fn allows_exec(options: &str) -> bool {
    let tokens: Vec<&str> = options.split(',').map(str::trim).collect();
    tokens.contains(&"exec") && !tokens.contains(&"noexec")
}

/// A writable tmpfs mounted with `exec`, from `HostConfig.Tmpfs` (`--tmpfs /x:exec`) or a tmpfs
/// mount's options. The first by path, so the choice doesn't change between calls.
fn exec_tmpfs(inspect: &Value) -> Option<String> {
    let mut found: Vec<String> = inspect
        .pointer("/HostConfig/Tmpfs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, options)| options.as_str().is_some_and(allows_exec))
        .map(|(dest, _)| dest.clone())
        .collect();
    for mount in inspect.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
        let options = match mount.get("Options") {
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
            _ => mount.get("Mode").and_then(Value::as_str).unwrap_or_default().to_string(),
        };
        if mount.get("Type").and_then(Value::as_str) == Some("tmpfs") && mount.get("RW").and_then(Value::as_bool) != Some(false) && allows_exec(&options) {
            found.extend(mount.get("Destination").and_then(Value::as_str).map(str::to_string));
        }
    }
    found.sort();
    found.into_iter().filter_map(|d| container_path(&d).ok()).find(|d| d != "/" && d.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)))
}

/// Where Copy In puts BusyBox in a container, or why it can't: `/.quayside-debug` on a writable
/// root, else a folder in an `exec` tmpfs the engine's `cp` reaches.
pub fn copy_dir(kind: EngineKind, inspect: &Value) -> Result<String, String> {
    if inspect.pointer("/HostConfig/ReadonlyRootfs").and_then(Value::as_bool) != Some(true) {
        return Ok(COPY_DIR.to_string());
    }
    if copies_into_mounts(kind)
        && let Some(dir) = exec_tmpfs(inspect)
    {
        return Ok(format!("{dir}{COPY_DIR}"));
    }
    let toolbox = matches!(toolbox_support(kind), Support::Available);
    Err(if copies_into_mounts(kind) {
        format!(
            "{}'s root folder is read-only and it has no in-memory folder mounted with exec, so there's nowhere to copy BusyBox. {}",
            name_of(inspect),
            if toolbox { "Use Toolbox, which leaves the container untouched." } else { "Run it with --tmpfs /debug:exec to use Copy In." }
        )
    } else {
        format!(
            "{}'s root folder is read-only, and {}'s copy can't write into it. {}",
            name_of(inspect),
            kind.display_name(),
            if toolbox { "Use Toolbox, which leaves the container untouched." } else { "Run it without a read-only root to use Copy In." }
        )
    })
}

/// Every engine a way works on, for the chooser's "Works on" line.
fn engines_for(strategy: Strategy) -> Vec<EngineKind> {
    let support = |k: EngineKind| match strategy {
        Strategy::Toolbox => toolbox_support(k),
        Strategy::Copy => copy_support(k),
    };
    EngineKind::ALL.into_iter().filter(|k| support(*k) == Support::Available).collect()
}

/// What each way can do for this container, from its inspect and its image's.
pub fn options_for(kind: EngineKind, inspect: &Value, image: Option<&Value>) -> DebugOptions {
    let running = running(inspect);
    let name = name_of(inspect);
    let stopped = || Support::Unsupported { reason: format!("{name} isn't running. Start it to open a debug shell.") };
    let arch = image.and_then(image_arch);
    let pin = arch.as_deref().and_then(static_busybox);
    let toolbox = match toolbox_support(kind) {
        Support::Available if !running => stopped(),
        other => other,
    };
    let dir = copy_dir(kind, inspect);
    let copy = match copy_support(kind) {
        Support::Available if !running => stopped(),
        Support::Available => match (&dir, pin, arch.as_deref()) {
            (Err(reason), ..) => Support::Unsupported { reason: reason.clone() },
            (Ok(_), Some(_), _) => Support::Available,
            (Ok(_), None, Some(arch)) => {
                Support::Unsupported { reason: format!("Quayside has no BusyBox for linux/{arch} containers yet, only linux/amd64 and linux/arm64.") }
            }
            (Ok(_), None, None) => Support::Unsupported {
                reason: format!("{} didn't say which platform {name}'s image is for, so Quayside can't pick a BusyBox for it.", kind.display_name()),
            },
        },
        other => other,
    };
    let recommended = [(Strategy::Toolbox, &toolbox), (Strategy::Copy, &copy)].into_iter().find(|(_, s)| **s == Support::Available).map(|(w, _)| w);
    DebugOptions {
        running,
        platform: arch.as_ref().map(|a| format!("{}/{a}", text(image.unwrap_or(&Value::Null), "/Os").unwrap_or("linux"))),
        ways: vec![
            Way { strategy: Strategy::Toolbox, support: toolbox, engines: engines_for(Strategy::Toolbox) },
            Way { strategy: Strategy::Copy, support: copy, engines: engines_for(Strategy::Copy) },
        ],
        recommended,
        copy_bytes: pin.map(|p| p.bytes),
        copy_dir: dir.ok(),
    }
}

// ───────────── Arguments ─────────────

fn helper_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or_default();
    format!("{HELPER_PREFIX}debug-{:x}{:x}{:x}", std::process::id(), nanos, NEXT.fetch_add(1, Ordering::Relaxed))
}

/// `run` for a toolbox beside `target`: interactive in a terminal, or one command when `command`
/// is given (`workdir` is then a folder inside the container's files).
pub fn toolbox_args(target: &str, helper: &str, toolbox: Toolbox, command: Option<(&str, &[String])>) -> EngineResult<Vec<String>> {
    let target = operand(target, "container")?;
    let helper = operand(helper, "helper")?;
    if !helper.starts_with(HELPER_PREFIX) {
        return Err(EngineError::InvalidInput("That isn't a Quayside helper's name.".into()));
    }
    let mut args = vec!["run".to_string(), "--rm".into()];
    if command.is_none() {
        args.push("-it".into());
    }
    args.extend([
        "--name".into(),
        helper,
        "--label".into(),
        HELPER_LABEL.into(),
        "--pid".into(),
        format!("container:{target}"),
        "--network".into(),
        format!("container:{target}"),
        "--cap-add".into(),
        "SYS_PTRACE".into(),
        toolbox.image().into(),
        "sh".into(),
        "-c".into(),
    ]);
    match command {
        None => args.extend([TOOLBOX_SHELL.into(), "sh".into(), PROMPT.into()]),
        Some((workdir, command)) => {
            args.extend([TOOLBOX_RUN.into(), "sh".into(), workdir.into()]);
            args.extend(command.iter().cloned());
        }
    }
    Ok(args)
}

/// `exec` of the BusyBox copied into `dir`, as root: a shell in a terminal, or one command.
pub fn copy_args(container: &str, dir: &str, command: Option<(Option<&str>, &[String])>) -> EngineResult<Vec<String>> {
    let container = operand(container, "container")?;
    let dir = container_path(dir)?;
    let mut args = vec!["exec".to_string()];
    match command {
        None => args.push("-it".into()),
        Some((Some(workdir), _)) => args.extend(["-w".into(), container_path(workdir)?]),
        Some((None, _)) => {}
    }
    args.extend(["-u".into(), "0".into(), container, format!("{dir}/busybox"), "sh".into(), "-c".into()]);
    match command {
        None => args.extend([COPY_SHELL.into(), "sh".into(), dir, PROMPT.into()]),
        Some((_, command)) => {
            args.extend([COPY_RUN.into(), "sh".into(), dir]);
            args.extend(command.iter().cloned());
        }
    }
    Ok(args)
}

/// `exec … rm -rf <dir>` with the BusyBox being removed, as root.
pub fn cleanup_args(container: &str, dir: &str) -> EngineResult<Vec<String>> {
    let dir = container_path(dir)?;
    if !dir.ends_with(COPY_DIR) {
        return Err(EngineError::InvalidInput("Quayside only removes its own debug folder.".into()));
    }
    Ok(vec!["exec".into(), "-u".into(), "0".into(), operand(container, "container")?, format!("{dir}/busybox"), "rm".into(), "-rf".into(), "--".into(), dir])
}

/// The tar `cp -` extracts at the container's root: `dir` and BusyBox in it, both 0755 and root's.
pub fn copy_archive(dir: &str, busybox: &[u8]) -> EngineResult<Vec<u8>> {
    let dir = container_path(dir)?;
    let relative = dir.trim_start_matches('/');
    if relative.is_empty() {
        return Err(EngineError::InvalidInput("Quayside won't copy BusyBox into the container's root folder itself.".into()));
    }
    let mtime = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
    let header = |kind: tar::EntryType, size: u64| {
        let mut h = tar::Header::new_ustar();
        h.set_entry_type(kind);
        h.set_size(size);
        h.set_mode(0o755);
        h.set_uid(0);
        h.set_gid(0);
        h.set_mtime(mtime);
        h
    };
    let mut tar = tar::Builder::new(Vec::with_capacity(busybox.len() + 4096));
    tar.append_data(&mut header(tar::EntryType::Directory, 0), format!("{relative}/"), std::io::empty())?;
    tar.append_data(&mut header(tar::EntryType::Regular, busybox.len() as u64), format!("{relative}/busybox"), busybox)?;
    Ok(tar.into_inner()?)
}

/// The most a BusyBox binary in a layer may be; the pinned ones are about 1.3 MB.
const MAX_BINARY: u64 = 8 << 20;

/// BusyBox's binary from the image's layer. The layer keeps one real copy under one applet's name
/// (`bin/[`) and makes `bin/busybox` a hard link to it, so the link is followed.
pub fn extract_busybox(layer: &[u8]) -> EngineResult<Vec<u8>> {
    let archive = || tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(layer)));
    let clean = |p: &Path| p.to_string_lossy().trim_start_matches("./").to_string();
    let mut target = "bin/busybox".to_string();
    let mut entries = archive();
    for entry in entries.entries()? {
        let entry = entry?;
        if clean(&entry.path()?) == "bin/busybox" {
            if entry.header().entry_type().is_hard_link()
                && let Some(link) = entry.link_name()?
            {
                target = clean(&link);
            }
            break;
        }
    }
    let mut entries = archive();
    for entry in entries.entries()? {
        let entry = entry?;
        if clean(&entry.path()?) == target && entry.header().entry_type().is_file() {
            let mut bytes = Vec::new();
            entry.take(MAX_BINARY + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_BINARY {
                return Err(EngineError::Command { message: "BusyBox in the download is larger than Quayside allows.".into(), detail: None });
            }
            return Ok(bytes);
        }
    }
    Err(EngineError::Command { message: "The BusyBox download didn't contain bin/busybox.".into(), detail: None })
}

/// Fails unless `bytes` is the pinned binary.
fn verify(pin: &StaticBusybox, bytes: &[u8]) -> EngineResult<()> {
    let actual = crate::security::sha256_hex(bytes);
    if actual != pin.sha256 || bytes.len() as u64 != pin.bytes {
        return Err(EngineError::Command {
            message: "BusyBox didn't match its pinned checksum, so Quayside discarded it.".into(),
            detail: Some(format!("expected {}, got {actual}", pin.sha256)),
        });
    }
    Ok(())
}

// ───────────── Getting BusyBox, and the toolbox image ─────────────

fn cache_path(data_dir: &Path, pin: &StaticBusybox) -> PathBuf {
    crate::security::tools_dir(data_dir).join("debug").join(format!("busybox-{BUSYBOX_VERSION}-{}", pin.arch))
}

/// The most the BusyBox download may take, start to end.
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(120);

/// The pinned BusyBox for `pin`'s platform: Quayside's copy when it still matches its checksum,
/// otherwise downloaded from Docker Hub, checked and kept for next time.
pub async fn busybox(
    data_dir: &Path,
    pin: &'static StaticBusybox,
    cancel: &CancellationToken,
    status: &mut (dyn FnMut(String) + Send),
) -> EngineResult<Vec<u8>> {
    let path = cache_path(data_dir, pin);
    let blocking = |e: tokio::task::JoinError| EngineError::Io(e.to_string());
    let cached = path.clone();
    let kept = tokio::task::spawn_blocking(move || std::fs::read(&cached).ok().filter(|b| verify(pin, b).is_ok())).await.map_err(blocking)?;
    if let Some(bytes) = kept {
        return Ok(bytes);
    }
    status(format!("Downloading BusyBox {BUSYBOX_VERSION} for linux/{} ({:.1} MB)…", pin.arch, pin.layer_bytes as f64 / 1e6));
    let reference = crate::layers::remote::parse_reference(&format!("{BUSYBOX_REPOSITORY}@{}", pin.layer))?;
    let mut registry = crate::layers::remote::Registry::new(reference)?;
    let mut layer = Vec::with_capacity(pin.layer_bytes as usize);
    let download = registry.download(pin.layer, pin.layer_bytes, &mut layer, cancel, |_| {});
    tokio::time::timeout(DOWNLOAD_LIMIT, download).await.map_err(|_| EngineError::Timeout(DOWNLOAD_LIMIT.as_secs()))??;
    tokio::task::spawn_blocking(move || {
        let bytes = extract_busybox(&layer)?;
        verify(pin, &bytes)?;
        if let Err(e) = persist::write_cache(&path, &bytes) {
            crate::telemetry::warn("debug.busybox", path.display(), &format!("Couldn't keep BusyBox for next time: {e}"));
        }
        Ok(bytes)
    })
    .await
    .map_err(blocking)?
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// Pulls the toolbox image unless the engine has it, reporting the pull's progress. True when it pulled.
pub async fn ensure_toolbox(backend: &Backend, toolbox: Toolbox, cancel: &CancellationToken, status: &mut (dyn FnMut(String) + Send)) -> EngineResult<bool> {
    if backend.kind == EngineKind::WindowsContainers {
        return Err(EngineError::Unsupported(super::windows::NO_LINUX_HELPER.into()));
    }
    if backend.inspect(ObjectType::Image, toolbox.image()).await.is_ok() {
        return Ok(false);
    }
    status(format!("Pulling {}…", toolbox.name()));
    let args = backend.args_pull(toolbox.image())?;
    let mut progress = PullProgress::default();
    let mut shown = Instant::now();
    crate::pty::stream_pty(&backend.exe, &args, cancel.clone(), |line| {
        if apply_pull_line(&mut progress, &line) && shown.elapsed() >= Duration::from_millis(100) {
            shown = Instant::now();
            let (got, total) = progress.layers.iter().fold((0, 0), |(got, total), l| (got + l.current_bytes.unwrap_or(0), total + l.total_bytes.unwrap_or(0)));
            status(if total > 0 {
                format!("Pulling {}: {} of {}", toolbox.name(), megabytes(got.min(total)), megabytes(total))
            } else {
                format!("Pulling {}…", toolbox.name())
            });
        }
    })
    .await?;
    Ok(true)
}

// ───────────── What debug shells leave behind ─────────────

/// Something a debug shell made that has to go when it ends: kept in `debug-shells.json` until
/// it's gone, so it's removed later if Quayside quits first or the container stopped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Leftover {
    /// A toolbox container, which `--rm` removes when its shell exits.
    Toolbox { engine: EngineKind, helper: String, since_ms: u64 },
    /// BusyBox copied into a container.
    Copy { engine: EngineKind, container: String, dir: String, since_ms: u64 },
}

impl Leftover {
    fn engine(&self) -> EngineKind {
        match self {
            Leftover::Toolbox { engine, .. } | Leftover::Copy { engine, .. } => *engine,
        }
    }

    fn same(&self, other: &Leftover) -> bool {
        match (self, other) {
            (Leftover::Toolbox { engine: a, helper: x, .. }, Leftover::Toolbox { engine: b, helper: y, .. }) => a == b && x == y,
            (Leftover::Copy { engine: a, container: x, dir: d, .. }, Leftover::Copy { engine: b, container: y, dir: e, .. }) => a == b && x == y && d == e,
            _ => false,
        }
    }
}

pub const LEDGER_FILE: &str = "debug-shells.json";

/// The ledger as last read or written, so engine events never touch the disk.
static LEDGER: Mutex<Option<(PathBuf, Vec<Leftover>)>> = Mutex::new(None);

fn with_ledger<T>(data_dir: &Path, change: impl FnOnce(&mut Vec<Leftover>) -> (bool, T)) -> T {
    let path = data_dir.join(LEDGER_FILE);
    let mut ledger = LEDGER.lock_safe();
    if ledger.as_ref().is_none_or(|(p, _)| *p != path) {
        *ledger = Some((path.clone(), persist::load_json::<Vec<Leftover>>(&path).unwrap_or_default()));
    }
    let (_, entries) = ledger.get_or_insert_with(|| (path.clone(), Vec::new()));
    let (changed, out) = change(entries);
    if changed {
        let written = if entries.is_empty() {
            std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        } else {
            persist::write_json(&path, entries)
        };
        if let Err(e) = written {
            crate::telemetry::warn("debug.ledger", path.display(), &format!("Couldn't record a debug shell's cleanup: {e}"));
        }
    }
    out
}

fn remember(data_dir: &Path, leftover: &Leftover) {
    with_ledger(data_dir, |entries| {
        let known = entries.iter().any(|e| e.same(leftover));
        if !known {
            entries.push(leftover.clone());
        }
        (!known, ())
    });
}

fn forget(data_dir: &Path, leftover: &Leftover) {
    with_ledger(data_dir, |entries| {
        let before = entries.len();
        entries.retain(|e| !e.same(leftover));
        (entries.len() != before, ())
    });
}

/// What's waiting to be removed on one engine, optionally for one container.
pub fn leftovers(data_dir: &Path, engine: EngineKind, container: Option<&str>) -> Vec<Leftover> {
    with_ledger(data_dir, |entries| {
        let found = entries
            .iter()
            .filter(|e| e.engine() == engine)
            .filter(|e| match (e, container) {
                (_, None) => true,
                (Leftover::Copy { container: c, .. }, Some(id)) => c.starts_with(id) || id.starts_with(c.as_str()),
                (Leftover::Toolbox { .. }, Some(_)) => false,
            })
            .cloned()
            .collect();
        (false, found)
    })
}

/// Shells open on each leftover right now, so a cleanup never pulls BusyBox out from under one.
static IN_USE: Mutex<Vec<(Leftover, usize)>> = Mutex::new(Vec::new());

/// Counts one more shell on `leftover`. True for the first, which makes it.
fn hold(leftover: &Leftover) -> bool {
    let mut in_use = IN_USE.lock_safe();
    match in_use.iter_mut().find(|(l, _)| l.same(leftover)) {
        Some((_, count)) => {
            *count += 1;
            false
        }
        None => {
            in_use.push((leftover.clone(), 1));
            true
        }
    }
}

/// Counts one shell fewer. True when that was the last, so it can be removed.
fn release(leftover: &Leftover) -> bool {
    let mut in_use = IN_USE.lock_safe();
    let Some(at) = in_use.iter().position(|(l, _)| l.same(leftover)) else { return true };
    in_use[at].1 -= 1;
    if in_use[at].1 == 0 {
        in_use.remove(at);
        true
    } else {
        false
    }
}

fn in_use(leftover: &Leftover) -> bool {
    IN_USE.lock_safe().iter().any(|(l, _)| l.same(leftover))
}

/// Whether an engine's error says the container is gone, so there's nothing left to clean.
fn gone(e: &EngineError) -> bool {
    let text = format!("{e} {}", e.detail().unwrap_or_default()).to_lowercase();
    text.contains("no such container") || text.contains("not found") || text.contains("no container with")
}

/// Removes one leftover if it can now, and forgets it once it's gone. A container that's stopped
/// keeps its BusyBox until it next starts.
pub async fn tidy(backend: &Backend, data_dir: &Path, leftover: &Leftover) {
    if in_use(leftover) {
        return;
    }
    let _live = crate::streams::live();
    let done = match leftover {
        Leftover::Toolbox { helper, .. } => match backend.remove(ObjectType::Container, helper, true).await {
            Ok(()) => true,
            Err(e) => gone(&e),
        },
        Leftover::Copy { container, dir, .. } => match backend.inspect(ObjectType::Container, container).await {
            Err(e) => gone(&e),
            Ok(inspect) if !running(&inspect) => false,
            Ok(_) => match cleanup_args(container, dir) {
                Err(_) => true,
                Ok(args) => match backend.run(args, ACTION_TIMEOUT).await {
                    Ok(_) => true,
                    // BusyBox is gone already (someone removed it, or the container was recreated).
                    Err(e) => gone(&e) || e.to_string().to_lowercase().contains("no such file"),
                },
            },
        },
    };
    if done {
        forget(data_dir, leftover);
    }
}

/// Removes what earlier debug shells left on this engine. Runs when Quayside connects to it.
pub fn on_connected(app: &AppHandle, backend: &Backend) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let data_dir = state.data_dir();
    let pending: Vec<Leftover> = leftovers(&data_dir, backend.kind, None).into_iter().filter(|l| !in_use(l)).collect();
    if pending.is_empty() {
        return;
    }
    let backend = backend.clone();
    tauri::async_runtime::spawn(async move {
        for leftover in pending {
            tidy(&backend, &data_dir, &leftover).await;
        }
    });
}

/// Removes BusyBox from a container that stopped with it inside, once it starts again.
pub fn on_engine_event(app: &AppHandle, event: &EngineEvent) {
    if event.object_type != "container" || event.action.split([':', ' ']).next() != Some("start") || event.id.is_empty() {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else { return };
    let data_dir = state.data_dir();
    let pending: Vec<Leftover> = leftovers(&data_dir, event.engine, Some(&event.id)).into_iter().filter(|l| !in_use(l)).collect();
    if pending.is_empty() {
        return;
    }
    let Ok(backend) = state.backend_for(event.engine) else { return };
    tauri::async_runtime::spawn(async move {
        for leftover in pending {
            tidy(&backend, &data_dir, &leftover).await;
        }
    });
}

// ───────────── Opening a shell ─────────────

/// What the Terminal tab shows about an open debug shell.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DebugSession {
    pub strategy: Strategy,
    pub toolbox: Option<Toolbox>,
    /// Where the container's own files are in the shell: `/target` in a toolbox, `/` with Copy In.
    pub files_at: String,
    /// Where BusyBox and its tools are with Copy In.
    pub tools_at: Option<String>,
    /// What runs the shell, such as "BusyBox 1.37".
    pub tools: String,
    /// How long getting ready took: a pull for a toolbox, the download and copy for Copy In.
    pub prepare_ms: u64,
}

/// A debug shell ready to start in a terminal: its arguments (without the engine's prefix), what
/// the UI shows about it, and what to remove when it ends.
pub struct Prepared {
    pub args: Vec<String>,
    pub session: DebugSession,
    pub leftover: Leftover,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// The container's inspect and, best effort, its image's.
async fn inspect_both(backend: &Backend, id: &str) -> EngineResult<(Value, Option<Value>)> {
    let inspect = backend.inspect(ObjectType::Container, id).await?;
    let image = match text(&inspect, "/Image") {
        Some(image) => backend.inspect(ObjectType::Image, image).await.ok(),
        None => None,
    };
    Ok((inspect, image))
}

/// How long checking a container for `tar` may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Inspects a container and works out what each way can do for it. `tar --help` exits 0 in GNU tar
/// and in BusyBox's, so anything else means the container can't take a copy that needs `tar`.
async fn decide(backend: &Backend, id: &str) -> EngineResult<(Value, Option<Value>, DebugOptions)> {
    let (inspect, image) = inspect_both(backend, id).await?;
    let mut options = options_for(backend.kind, &inspect, image.as_ref());
    // Podman on another computer runs `cp` there, where this computer's BusyBox isn't.
    if let Some(refusal) = super::remote::refusal(backend, "containers.debug.copy") {
        for way in options.ways.iter_mut().filter(|w| w.strategy == Strategy::Copy) {
            way.support = Support::Unsupported { reason: refusal.to_string() };
        }
        options.recommended = options.ways.iter().find(|w| w.support == Support::Available).map(|w| w.strategy);
    }
    if copy_needs_tar(backend.kind) && refused(&options, Strategy::Copy).is_none() {
        let probe = vec!["exec".to_string(), text(&inspect, "/Id").unwrap_or(id).to_string(), "tar".into(), "--help".into()];
        if backend.run(probe, PROBE_TIMEOUT).await.is_err() {
            without_tar(backend.kind, &mut options, &name_of(&inspect));
        }
    }
    Ok((inspect, image, options))
}

pub async fn options(backend: &Backend, id: &str) -> EngineResult<DebugOptions> {
    let id = operand(id, "container")?;
    decide(backend, &id).await.map(|(_, _, options)| options)
}

fn refused(options: &DebugOptions, strategy: Strategy) -> Option<String> {
    options.ways.iter().find(|w| w.strategy == strategy).and_then(|w| match &w.support {
        Support::Unsupported { reason } => Some(reason.clone()),
        Support::Available => None,
    })
}

/// Gets a debug shell ready: pulls the toolbox, or downloads BusyBox and copies it in.
pub async fn prepare(
    backend: &Backend,
    data_dir: &Path,
    id: &str,
    strategy: Strategy,
    toolbox: Toolbox,
    cancel: &CancellationToken,
    status: &mut (dyn FnMut(String) + Send),
) -> EngineResult<Prepared> {
    let id = operand(id, "container")?;
    let started = Instant::now();
    let (inspect, image, options) = decide(backend, &id).await?;
    if let Some(reason) = refused(&options, strategy) {
        return Err(EngineError::Unsupported(reason));
    }
    let full_id = text(&inspect, "/Id").unwrap_or(&id).to_string();
    match strategy {
        Strategy::Toolbox => {
            ensure_toolbox(backend, toolbox, cancel, status).await?;
            let helper = helper_name();
            let args = toolbox_args(&full_id, &helper, toolbox, None)?;
            Ok(Prepared {
                args,
                session: DebugSession {
                    strategy,
                    toolbox: Some(toolbox),
                    files_at: TARGET.into(),
                    tools_at: None,
                    tools: toolbox.name().into(),
                    prepare_ms: started.elapsed().as_millis() as u64,
                },
                leftover: Leftover::Toolbox { engine: backend.kind, helper, since_ms: now_ms() },
            })
        }
        Strategy::Copy => {
            let dir = options.copy_dir.clone().ok_or_else(|| EngineError::Unsupported("Copy In can't be used here.".into()))?;
            let pin = image
                .as_ref()
                .and_then(image_arch)
                .as_deref()
                .and_then(static_busybox)
                .ok_or_else(|| EngineError::Unsupported("Copy In can't be used here.".into()))?;
            let leftover = Leftover::Copy { engine: backend.kind, container: full_id.clone(), dir: dir.clone(), since_ms: now_ms() };
            copy_in(backend, data_dir, &leftover, pin, cancel, status).await?;
            Ok(Prepared {
                args: copy_args(&full_id, &dir, None)?,
                session: DebugSession {
                    strategy,
                    toolbox: None,
                    files_at: "/".into(),
                    tools_at: Some(dir),
                    tools: format!("BusyBox {BUSYBOX_VERSION}"),
                    prepare_ms: started.elapsed().as_millis() as u64,
                },
                leftover,
            })
        }
    }
}

/// Ends a debug shell's hold on what it made and removes it once nothing else uses it.
pub async fn finish(backend: &Backend, data_dir: &Path, leftover: &Leftover) {
    if matches!(leftover, Leftover::Copy { .. }) && !release(leftover) {
        return;
    }
    tidy(backend, data_dir, leftover).await;
}

/// Held while BusyBox is copied in, so a second shell into the same container waits for the copy
/// the first one started. It's tokio's lock, which is made to be held across awaits.
static COPYING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Copies BusyBox into the container for one more shell, unless an open one already did.
async fn copy_in(
    backend: &Backend,
    data_dir: &Path,
    leftover: &Leftover,
    pin: &'static StaticBusybox,
    cancel: &CancellationToken,
    status: &mut (dyn FnMut(String) + Send),
) -> EngineResult<()> {
    let Leftover::Copy { container, dir, .. } = leftover else { return Ok(()) };
    let _copying = COPYING.lock().await;
    if !hold(leftover) {
        return Ok(());
    }
    let bytes = match busybox(data_dir, pin, cancel, status).await {
        Ok(_) if cancel.is_cancelled() => Err(EngineError::Cancelled),
        other => other,
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(e) => {
            release(leftover);
            return Err(e);
        }
    };
    status(format!("Copying BusyBox into {dir}…"));
    remember(data_dir, leftover);
    let copied = match copy_archive(dir, &bytes) {
        Ok(archive) => backend.copy_archive(container, archive).await,
        Err(e) => Err(e),
    };
    match copied {
        // A shell from before Quayside last quit can still be running the copy that's there.
        Err(e) if e.to_string().to_lowercase().contains("text file busy") => Ok(()),
        Err(e) => {
            release(leftover);
            tidy(backend, data_dir, leftover).await;
            Err(e)
        }
        Ok(()) => Ok(()),
    }
}

#[crate::telemetry::command]
pub async fn container_debug_options(state: State<'_, AppState>, engine: EngineKind, id: String) -> EngineResult<DebugOptions> {
    options(&state.backend_for(engine)?, &id).await
}

/// Gets a debug shell ready as job `job_id`, which `job_cancel` stops, for the Terminal tab or
/// `quayside debug`: pulls the toolbox or copies BusyBox in, and records what to remove once the
/// shell ends. Whoever runs the shell calls `finish` when it does.
pub async fn ready(
    state: &AppState,
    backend: &Backend,
    id: &str,
    strategy: Strategy,
    toolbox: Toolbox,
    job_id: &str,
    status: &mut (dyn FnMut(String) + Send),
) -> EngineResult<Prepared> {
    let data_dir = state.data_dir();
    let token = state.start_job(job_id)?;
    let prepared = prepare(backend, &data_dir, id, strategy, toolbox, &token, status).await;
    state.finish_job(job_id);
    let prepared = match prepared {
        Ok(p) if token.is_cancelled() => {
            finish(backend, &data_dir, &p.leftover).await;
            Err(EngineError::Cancelled)
        }
        other => other,
    };
    crate::telemetry::outcome(
        "debug.opened",
        format_args!("Open a debug shell in {id}"),
        &[
            ("debug.strategy", format!("{strategy:?}").to_lowercase()),
            ("debug.prepare_ms", prepared.as_ref().map(|p| p.session.prepare_ms.to_string()).unwrap_or_default()),
        ],
        &prepared,
    );
    let prepared = prepared?;
    if matches!(prepared.leftover, Leftover::Toolbox { .. }) {
        remember(&data_dir, &prepared.leftover);
    }
    Ok(prepared)
}

/// Opens a debug shell in a terminal registered as `session_id`, so `terminal_write`, `_resize`
/// and `_close` reach it. Getting ready runs as job `job_id`, which `job_cancel` stops.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn container_debug_shell(
    app: AppHandle,
    state: State<'_, AppState>,
    terminals: State<'_, Terminals>,
    engine: EngineKind,
    id: String,
    strategy: Strategy,
    toolbox: Option<Toolbox>,
    job_id: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> EngineResult<DebugSession> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let events = on_event.clone();
    let mut status = move |text: String| {
        let _ = events.send(TerminalEvent::Status { text });
    };
    let Prepared { args, session, leftover } = ready(&state, &backend, &id, strategy, toolbox.unwrap_or_default(), &job_id, &mut status).await?;
    let (cleanup_backend, cleanup_dir, cleanup) = (backend.clone(), data_dir.clone(), leftover.clone());
    let on_exit = move || {
        tauri::async_runtime::spawn(async move { finish(&cleanup_backend, &cleanup_dir, &cleanup).await });
    };
    if let Err(e) = crate::terminal::open_session(app, &terminals, &backend.exe, &backend.argv(args), session_id, cols, rows, on_event, on_exit) {
        finish(&backend, &data_dir, &leftover).await;
        return Err(e);
    }
    Ok(session)
}

// ───────────── One command, for agents ─────────────

/// How a debug command will run, decided before anyone is asked.
pub struct CommandPlan {
    pub strategy: Strategy,
    pub container: String,
    pub name: String,
    /// What the prompt says happens, in plain words.
    pub description: String,
    pub files_at: &'static str,
    dir: Option<String>,
    pin: Option<&'static StaticBusybox>,
}

/// Picks the way for a command in a container: a toolbox where the engine can run one, else Copy In.
pub async fn plan_command(backend: &Backend, id: &str) -> EngineResult<CommandPlan> {
    let (inspect, image, options) = decide(backend, &operand(id, "container")?).await?;
    let name = name_of(&inspect);
    let container = text(&inspect, "/Id").unwrap_or(id).to_string();
    let Some(strategy) = options.recommended else {
        let reasons: Vec<String> = [Strategy::Toolbox, Strategy::Copy].into_iter().filter_map(|s| refused(&options, s)).collect();
        return Err(EngineError::Unsupported(reasons.join(" ")));
    };
    Ok(match strategy {
        Strategy::Toolbox => CommandPlan {
            description: format!(
                "It runs in a {} toolbox beside {name} that shares its processes and network, with {name}'s files at {TARGET}. Nothing is written into {name}.",
                Toolbox::Busybox.name()
            ),
            strategy,
            container,
            name,
            files_at: TARGET,
            dir: None,
            pin: None,
        },
        Strategy::Copy => {
            let dir = options.copy_dir.clone().unwrap_or_else(|| COPY_DIR.into());
            CommandPlan {
                description: format!(
                    "Quayside copies BusyBox {BUSYBOX_VERSION} ({}) into {name} at {dir}, runs it there as root, then removes it.",
                    megabytes(options.copy_bytes.unwrap_or_default())
                ),
                strategy,
                container,
                name,
                files_at: "/",
                pin: image.as_ref().and_then(image_arch).as_deref().and_then(static_busybox),
                dir: Some(dir),
            }
        }
    })
}

/// Runs one command the planned way and returns its output and exit code, removing the toolbox or
/// BusyBox afterwards. Pulling the toolbox or downloading BusyBox stops with `cancel`. Past
/// `timeout` the command is stopped too: removing a toolbox ends what runs in it, and a command
/// run with the copied BusyBox is stopped through BusyBox's shell before BusyBox goes.
pub async fn run_command(
    backend: &Backend,
    data_dir: &Path,
    plan: &CommandPlan,
    command: &[String],
    workdir: Option<&str>,
    timeout: Duration,
    cancel: &CancellationToken,
) -> stoppable::Ran {
    match plan.strategy {
        Strategy::Toolbox => {
            let workdir = match workdir.map(container_path).transpose() {
                Ok(w) => w.filter(|w| w != "/").unwrap_or_default(),
                Err(e) => return stoppable::Ran::waited(Err(e)),
            };
            let mut quiet = |_: String| {};
            let pull = ensure_toolbox(backend, Toolbox::Busybox, cancel, &mut quiet);
            match tokio::time::timeout(ACTION_TIMEOUT, pull).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => return stoppable::Ran::waited(Err(e)),
                Err(_) => return stoppable::Ran::waited(Err(EngineError::Timeout(ACTION_TIMEOUT.as_secs()))),
            }
            let helper = helper_name();
            let leftover = Leftover::Toolbox { engine: backend.kind, helper: helper.clone(), since_ms: now_ms() };
            remember(data_dir, &leftover);
            let args = match toolbox_args(&plan.container, &helper, Toolbox::Busybox, Some((&workdir, command))) {
                Ok(args) => backend.argv(args),
                Err(e) => return stoppable::Ran::waited(Err(e)),
            };
            let result = cli::capture_with_code(&backend.exe, &args, timeout).await;
            tidy(backend, data_dir, &leftover).await;
            let stopped = matches!(result, Err(EngineError::Timeout(_)));
            stoppable::Ran { result, stopped }
        }
        Strategy::Copy => {
            let (Some(dir), Some(pin)) = (plan.dir.clone(), plan.pin) else {
                return stoppable::Ran::waited(Err(EngineError::Unsupported(format!("Quayside can't copy BusyBox into {}.", plan.name))));
            };
            let leftover = Leftover::Copy { engine: backend.kind, container: plan.container.clone(), dir: dir.clone(), since_ms: now_ms() };
            if let Err(e) = copy_in(backend, data_dir, &leftover, pin, cancel, &mut |_| {}).await {
                return stoppable::Ran::waited(Err(e));
            }
            let ran = match copy_args(&plan.container, &dir, Some((workdir, command))) {
                Ok(args) => {
                    let (pid, result) = cli::capture_with_pid(&backend.exe, &backend.argv(args), timeout).await;
                    let stopped = match (pid, &result) {
                        (Some(pid), Err(EngineError::Timeout(_))) => stoppable::stop(backend, &copy_stop_args(&plan.container, &dir, pid)).await,
                        _ => false,
                    };
                    stoppable::Ran { result, stopped }
                }
                Err(e) => stoppable::Ran::waited(Err(e)),
            };
            finish(backend, data_dir, &leftover).await;
            ran
        }
    }
}

/// `exec` that stops a command started with the copied BusyBox, through BusyBox's own shell.
fn copy_stop_args(container: &str, dir: &str, pid: u32) -> Vec<String> {
    let (busybox, pid) = (format!("{dir}/busybox"), pid.to_string());
    ["exec", "-u", "0", container, busybox.as_str(), "sh", "-c", stoppable::STOP, "sh", pid.as_str()].map(String::from).to_vec()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn container(extra: Value) -> Value {
        let mut base = json!({ "Id": "f00dfeed1234", "Name": "/rates", "Image": "sha256:aa", "State": { "Running": true, "Paused": false } });
        if let (Value::Object(base), Value::Object(extra)) = (&mut base, extra) {
            base.extend(extra);
        }
        base
    }

    fn support(options: &DebugOptions, strategy: Strategy) -> &Support {
        &options.ways.iter().find(|w| w.strategy == strategy).unwrap().support
    }

    fn reason(s: &Support) -> &str {
        match s {
            Support::Unsupported { reason } => reason,
            Support::Available => panic!("available"),
        }
    }

    #[test]
    fn a_toolbox_is_preferred_where_the_engine_can_run_one() {
        let amd64 = json!({ "Architecture": "amd64", "Os": "linux" });
        for kind in [EngineKind::Docker, EngineKind::Podman] {
            let options = options_for(kind, &container(json!({})), Some(&amd64));
            assert_eq!(options.recommended, Some(Strategy::Toolbox), "{kind:?}");
            assert_eq!(*support(&options, Strategy::Copy), Support::Available);
            assert_eq!(options.platform.as_deref(), Some("linux/amd64"));
            assert_eq!(options.copy_dir.as_deref(), Some(COPY_DIR));
            assert_eq!(options.copy_bytes, Some(1_214_736));
        }
        for kind in [EngineKind::Wslc, EngineKind::Apple] {
            let options = options_for(kind, &container(json!({})), Some(&amd64));
            assert_eq!(options.recommended, Some(Strategy::Copy), "{kind:?}");
            assert!(reason(support(&options, Strategy::Toolbox)).contains(if kind == EngineKind::Wslc { "use Copy In" } else { "own VM" }));
        }
        let ways = options_for(EngineKind::Wslc, &container(json!({})), Some(&amd64)).ways;
        assert_eq!(ways[0].engines, [EngineKind::Docker, EngineKind::Podman]);
        assert_eq!(ways[1].engines, [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::Apple], "BusyBox is a Linux program");
        let windows = options_for(EngineKind::WindowsContainers, &container(json!({})), None);
        assert_eq!(windows.recommended, None, "a Windows container has cmd or PowerShell already");
        assert!(reason(support(&windows, Strategy::Copy)).contains("Windows images have cmd or PowerShell"));
    }

    #[test]
    fn a_stopped_or_paused_container_has_no_way_in() {
        for state in [json!({ "Running": false }), json!({ "Running": true, "Paused": true }), json!({ "Status": "exited" })] {
            let options = options_for(EngineKind::Docker, &container(json!({ "State": state })), Some(&json!({ "Architecture": "amd64" })));
            assert!(!options.running);
            assert_eq!(options.recommended, None);
            assert!(reason(support(&options, Strategy::Toolbox)).contains("rates isn't running"));
            assert!(reason(support(&options, Strategy::Copy)).contains("Start it"));
        }
        assert!(options_for(EngineKind::Podman, &container(json!({ "State": { "Status": "running" } })), None).running, "Podman's status word");
    }

    #[test]
    fn copy_in_needs_a_known_platform() {
        let options = options_for(EngineKind::Wslc, &container(json!({})), Some(&json!({ "Architecture": "s390x" })));
        assert!(reason(support(&options, Strategy::Copy)).contains("linux/s390x"));
        assert_eq!(options.recommended, None, "and WSL Containers can't run a toolbox");
        let unknown = options_for(EngineKind::Wslc, &container(json!({})), None);
        assert!(reason(support(&unknown, Strategy::Copy)).contains("didn't say which platform"));
        assert_eq!(static_busybox("aarch64").unwrap().arch, "arm64");
        assert_eq!(static_busybox("x86_64").unwrap().arch, "amd64");
        assert_eq!(image_arch(&json!({ "Architecture": "arm", "Variant": "v7" })).as_deref(), Some("arm/v7"));
        assert!(static_busybox("arm/v7").is_none());
    }

    #[test]
    fn apples_containers_need_tar_for_copy_in() {
        let arm64 = json!({ "Architecture": "arm64", "Os": "linux" });
        let mut options = options_for(EngineKind::Apple, &container(json!({})), Some(&arm64));
        without_tar(EngineKind::Apple, &mut options, "rates");
        assert!(reason(support(&options, Strategy::Copy)).contains("rates has none"), "{options:?}");
        assert!(reason(support(&options, Strategy::Toolbox)).contains("own VM"), "the toolbox's reason stays");
        assert_eq!(options.recommended, None);
        // A way that was already off keeps its own reason.
        let mut stopped = options_for(EngineKind::Apple, &container(json!({ "State": { "Running": false } })), Some(&arm64));
        without_tar(EngineKind::Apple, &mut stopped, "rates");
        assert!(reason(support(&stopped, Strategy::Copy)).contains("isn't running"));
    }

    #[test]
    fn a_read_only_root_leaves_the_toolbox_or_an_exec_tmpfs() {
        let ro = |tmpfs: Value, mounts: Value| container(json!({ "HostConfig": { "ReadonlyRootfs": true, "Tmpfs": tmpfs }, "Mounts": mounts }));
        // Docker's cp can't reach a tmpfs, so only the toolbox works.
        let docker = options_for(EngineKind::Docker, &ro(json!({ "/scratch": "exec,mode=1777" }), json!([])), Some(&json!({ "Architecture": "amd64" })));
        assert!(reason(support(&docker, Strategy::Copy)).contains("read-only"));
        assert_eq!(docker.recommended, Some(Strategy::Toolbox));
        // Podman copies inside the container's mounts: an exec tmpfs works, a noexec one doesn't.
        assert_eq!(copy_dir(EngineKind::Podman, &ro(json!({ "/scratch": "rw,exec,nosuid" }), json!([]))).unwrap(), "/scratch/.quayside-debug");
        assert!(copy_dir(EngineKind::Podman, &ro(json!({ "/tmp": "rw,noexec,nosuid,nodev" }), json!([]))).is_err());
        let mounted = ro(json!({}), json!([{ "Type": "tmpfs", "Destination": "/work", "Options": ["rw", "exec"], "RW": true }]));
        assert_eq!(copy_dir(EngineKind::Podman, &mounted).unwrap(), "/work/.quayside-debug");
        assert!(copy_dir(EngineKind::Podman, &ro(json!({ "/a b": "exec" }), json!([]))).is_err(), "odd paths are skipped");
        assert_eq!(copy_dir(EngineKind::Docker, &container(json!({ "HostConfig": { "ReadonlyRootfs": false } }))).unwrap(), COPY_DIR);
        let apple = copy_dir(EngineKind::Apple, &ro(json!({}), json!([]))).unwrap_err();
        assert!(apple.contains("without a read-only root"), "{apple}");
    }

    #[test]
    fn toolbox_arguments_join_the_container_and_never_take_flags() {
        let args = toolbox_args("f00d", "quayside-helper-debug-1", Toolbox::Busybox, None).unwrap();
        assert_eq!(args[..3], ["run", "--rm", "-it"]);
        let at = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str());
        assert_eq!(at("--pid"), Some("container:f00d"));
        assert_eq!(at("--network"), Some("container:f00d"));
        assert_eq!(at("--cap-add"), Some("SYS_PTRACE"));
        assert_eq!(at("--label"), Some(HELPER_LABEL));
        assert!(args.contains(&Toolbox::Busybox.image().to_string()));
        assert_eq!(args.last().map(String::as_str), Some(PROMPT));
        assert!(toolbox_args("--privileged", "quayside-helper-debug-1", Toolbox::Busybox, None).is_err());
        assert!(toolbox_args("f00d", "someone-else", Toolbox::Busybox, None).is_err());
        let command = ["ls".to_string(), "-la".to_string()];
        let one = toolbox_args("f00d", "quayside-helper-debug-2", Toolbox::Netshoot, Some(("/app", &command))).unwrap();
        assert!(!one.contains(&"-it".to_string()));
        assert!(one.contains(&Toolbox::Netshoot.image().to_string()));
        assert_eq!(one[one.len() - 4..], ["sh", "/app", "ls", "-la"], "the command follows as arguments, never in the script");
    }

    #[test]
    fn copy_in_runs_busybox_as_root_and_removes_only_its_folder() {
        let shell = copy_args("f00d", COPY_DIR, None).unwrap();
        assert_eq!(shell[..6], ["exec", "-it", "-u", "0", "f00d", "/.quayside-debug/busybox"]);
        assert_eq!(shell[shell.len() - 3..], ["sh", "/.quayside-debug", PROMPT]);
        let command = ["cat".to_string(), "/etc/os-release".to_string()];
        let one = copy_args("f00d", "/scratch/.quayside-debug", Some((Some("/app"), &command))).unwrap();
        assert_eq!(one[..3], ["exec", "-w", "/app"]);
        assert_eq!(one[one.len() - 3..], ["/scratch/.quayside-debug", "cat", "/etc/os-release"]);
        assert!(copy_args("-x", COPY_DIR, None).is_err());
        assert_eq!(cleanup_args("f00d", COPY_DIR).unwrap()[4..], ["/.quayside-debug/busybox", "rm", "-rf", "--", "/.quayside-debug"]);
        assert!(cleanup_args("f00d", "/etc").is_err(), "only Quayside's own folder");
        assert!(cleanup_args("f00d", "/").is_err());
    }

    #[test]
    fn the_copy_is_one_tar_with_the_folder_and_an_executable() {
        let tar = copy_archive("/scratch/.quayside-debug", b"\x7fELF").unwrap();
        let mut archive = tar::Archive::new(std::io::Cursor::new(tar));
        let entries: Vec<(String, u32, u64, bool)> = archive
            .entries()
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.path().unwrap().display().to_string().replace('\\', "/"),
                    e.header().mode().unwrap(),
                    e.header().uid().unwrap(),
                    e.header().entry_type().is_dir(),
                )
            })
            .collect();
        assert_eq!(entries, [("scratch/.quayside-debug/".into(), 0o755, 0, true), ("scratch/.quayside-debug/busybox".into(), 0o755, 0, false)]);
        assert!(copy_archive("/", b"x").is_err());
    }

    fn layer(entries: &[(&str, Option<&str>, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, link, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o755);
            match link {
                Some(target) => {
                    header.set_entry_type(tar::EntryType::Link);
                    header.set_size(0);
                    tar.append_link(&mut header, path, target).unwrap();
                }
                None => {
                    header.set_size(data.len() as u64);
                    tar.append_data(&mut header, path, *data).unwrap();
                }
            }
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar.into_inner().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn busybox_is_read_through_its_hard_link() {
        // The shape of the busybox:1.37-musl layer: the bytes under `bin/[`, every applet a link.
        let official =
            layer(&[("./bin/[", None, b"real"), ("./bin/ls", Some("bin/["), b""), ("./bin/busybox", Some("bin/["), b""), ("./bin/getconf", None, b"other")]);
        assert_eq!(extract_busybox(&official).unwrap(), b"real");
        assert_eq!(extract_busybox(&layer(&[("bin/busybox", None, b"plain")])).unwrap(), b"plain");
        assert!(extract_busybox(&layer(&[("bin/sh", None, b"x")])).unwrap_err().to_string().contains("didn't contain"));
    }

    #[test]
    fn only_the_pinned_binary_is_used() {
        let pin =
            StaticBusybox { arch: "amd64", layer: "", layer_bytes: 0, sha256: Box::leak(crate::security::sha256_hex(b"good").into_boxed_str()), bytes: 4 };
        assert!(verify(&pin, b"good").is_ok());
        assert!(verify(&pin, b"evil").unwrap_err().to_string().contains("checksum"));
        for pin in STATIC_BUSYBOX {
            assert!(pin.layer.starts_with("sha256:") && pin.layer.len() == 71, "{}", pin.layer);
            assert!(pin.sha256.len() == 64 && pin.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            assert!(pin.bytes < MAX_BINARY && pin.layer_bytes < pin.bytes);
        }
        for toolbox in [Toolbox::Busybox, Toolbox::Netshoot] {
            let (_, digest) = toolbox.image().split_once('@').unwrap();
            assert!(digest.starts_with("sha256:") && digest.len() == 71, "{}", toolbox.image());
            assert!(crate::layers::remote::parse_reference(toolbox.image()).is_ok());
        }
    }

    #[test]
    fn leftovers_are_kept_until_gone_and_only_the_last_shell_removes_busybox() {
        let dir = std::env::temp_dir().join(format!("quayside-debug-ledger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let copy = Leftover::Copy { engine: EngineKind::Docker, container: "f00dfeed".into(), dir: COPY_DIR.into(), since_ms: 1 };
        let toolbox = Leftover::Toolbox { engine: EngineKind::Podman, helper: "quayside-helper-debug-9".into(), since_ms: 2 };
        remember(&dir, &copy);
        remember(&dir, &copy);
        remember(&dir, &toolbox);
        assert_eq!(leftovers(&dir, EngineKind::Docker, None), std::slice::from_ref(&copy));
        assert_eq!(leftovers(&dir, EngineKind::Docker, Some("f00d")), std::slice::from_ref(&copy), "a short id finds it");
        assert!(leftovers(&dir, EngineKind::Docker, Some("beef")).is_empty());
        assert_eq!(leftovers(&dir, EngineKind::Podman, None), std::slice::from_ref(&toolbox));
        let saved: Vec<Leftover> = persist::load_json(&dir.join(LEDGER_FILE)).unwrap();
        assert_eq!(saved.len(), 2, "written through");

        assert!(hold(&copy), "the first shell copies BusyBox in");
        assert!(!hold(&copy), "a second one finds it there");
        assert!(in_use(&copy));
        assert!(!release(&copy), "the first to close leaves it for the other");
        assert!(release(&copy), "the last removes it");
        assert!(!in_use(&copy));

        forget(&dir, &copy);
        forget(&dir, &toolbox);
        assert!(!dir.join(LEDGER_FILE).exists(), "an empty ledger leaves no file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_ledger_written_by_0_12_0() {
        let saved: Vec<Leftover> = persist::fixtures::load("v0.12.0/debug-shells.json");
        assert_eq!(
            saved,
            [
                Leftover::Copy {
                    engine: EngineKind::Wslc,
                    container: "8e77698402caad6ad77a7cb346922726e83e1d761dc6b61b74e0b4fed1390298".into(),
                    dir: COPY_DIR.into(),
                    since_ms: 1798416000000
                },
                Leftover::Toolbox { engine: EngineKind::Docker, helper: "quayside-helper-debug-3a1c9f04e2".into(), since_ms: 1798416060000 },
            ]
        );
    }

    #[test]
    fn errors_that_mean_the_container_is_gone() {
        let error = |m: &str| EngineError::Command { message: m.into(), detail: None };
        assert!(gone(&error("Error response from daemon: No such container: quayside-helper-debug-1")));
        assert!(gone(&error("no container with name or ID \"x\" found: no such container")));
        assert!(gone(&error("Container 'x' not found.")));
        assert!(!gone(&error("Container 'x' is not running.")));
    }

    // ───────────── Live, on every engine ─────────────

    use crate::live::{args, ensure_image, run, temp_dir};

    const DISTROLESS: &str = "gcr.io/distroless/static:latest";
    const PAUSE: &str = "registry.k8s.io/pause:3.10";

    async fn clear(b: &Backend, name: &str) {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }

    /// A folder on this PC holding the static `pause` binary, copied out of its image.
    async fn pause_dir(b: &Backend) -> PathBuf {
        let dir = temp_dir("pause");
        ensure_image(b, PAUSE).await;
        let helper = &crate::live::named("pause");
        clear(b, helper).await;
        run(b, &["create", "--name", helper, PAUSE]).await;
        b.copy_from(helper, "/pause", &dir.join("pause").display().to_string(), false).await.unwrap();
        clear(b, helper).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("pause"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    /// Runs `gcr.io/distroless/static` as `name`: no shell and no tools, kept up by `pause` from a
    /// read-only bind mount.
    async fn distroless(b: &Backend, name: &str, pause: &Path, extra: &[&str]) {
        clear(b, name).await;
        ensure_image(b, DISTROLESS).await;
        let mount = format!("{}:/q:ro", b.engine_path(pause.display().to_string()).unwrap());
        let mut items = vec!["run", "-d", "--name", name, "-v", &mount];
        items.extend(extra);
        items.extend(["--entrypoint", "/q/pause", DISTROLESS]);
        run(b, &items).await;
        let (_, code) = cli::capture_with_code(&b.exe, &b.argv(args(&["exec", name, "sh", "-c", "true"])), Duration::from_secs(60)).await.unwrap();
        assert!(matches!(code, Some(126 | 127)), "{name} has no shell: exec sh exited {code:?}");
    }

    /// Opens `argv` in a pseudo-console as the Terminal tab does, waits for the debug prompt, then
    /// types `line`. Returns what the terminal showed, the exit code, and when the prompt appeared.
    async fn drive(exe: PathBuf, argv: Vec<String>, line: &'static str) -> (String, Option<u32>, Option<Duration>) {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        use std::io::Write;
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let pty = native_pty_system().openpty(PtySize { rows: 30, cols: 120, pixel_width: 0, pixel_height: 0 }).unwrap();
            let mut command = CommandBuilder::new(&exe);
            command.args(&argv);
            command.env("DOCKER_CLI_HINTS", "false");
            let mut child = pty.slave.spawn_command(command).unwrap();
            drop(pty.slave);
            let mut reader = pty.master.try_clone_reader().unwrap();
            let mut writer = pty.master.take_writer().unwrap();
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || tx.send(String::from_utf8_lossy(&buf[..n]).into_owned()).is_err() {
                        break;
                    }
                }
            });
            let (mut seen, mut prompt) = (String::new(), None);
            let trace = std::env::var_os("QUAYSIDE_LIVE_TRACE").is_some();
            let deadline = Instant::now() + Duration::from_secs(90);
            while Instant::now() < deadline {
                if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
                    if trace {
                        eprintln!("{:>6} ms {:?}", started.elapsed().as_millis(), chunk.chars().take(120).collect::<String>());
                    }
                    // Answer as xterm.js does in the app: ConPTY asks for the cursor position and the
                    // terminal's attributes as it starts, and holds output until it hears back.
                    if chunk.contains("\u{1b}[6n") {
                        let _ = writer.write_all(b"\x1b[1;1R");
                    }
                    if chunk.contains("\u{1b}[c") {
                        let _ = writer.write_all(b"\x1b[?1;2c");
                    }
                    seen.push_str(&chunk);
                }
                if prompt.is_none() && crate::engine::parse::strip_ansi(&seen).contains("debug /") && seen.contains('#') {
                    prompt = Some(started.elapsed());
                    writer.write_all(format!("{line}\r").as_bytes()).unwrap();
                }
                if let Ok(Some(status)) = child.try_wait() {
                    while let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) {
                        seen.push_str(&chunk);
                    }
                    return (seen, Some(status.exit_code()), prompt);
                }
            }
            let _ = child.kill();
            (seen, None, prompt)
        })
        .await
        .unwrap()
    }

    crate::live::on_every_engine!(debug_toolbox, debug_copy_in, debug_read_only_root, debug_command, debug_command_timeout);

    /// Past its time limit, a command in a container without a shell can only be waited for (#71),
    /// and one run with BusyBox's tools is stopped, whichever way BusyBox got in.
    async fn debug_command_timeout(b: Backend) {
        let pause = pause_dir(&b).await;
        let name = &crate::live::name();
        distroless(&b, name, &pause, &[]).await;
        let target = stoppable::Target { container: name, user: None, workdir: None };
        let waited = stoppable::run(&b, &target, &args(&["/q/pause"]), Duration::from_secs(2)).await;
        assert!(matches!(waited.result, Err(EngineError::Timeout(2))) && !waited.stopped, "without a shell it's only waited for: {:?}", waited.result.err());

        let data = temp_dir("data");
        let plan = plan_command(&b, name).await.unwrap();
        let ran = run_command(&b, &data, &plan, &args(&["sleep", "600"]), None, Duration::from_secs(3), &CancellationToken::new()).await;
        assert!(matches!(ran.result, Err(EngineError::Timeout(3))) && ran.stopped, "{:?} stopped {}", ran.result.err(), ran.stopped);
        let (ps, _) =
            run_command(&b, &data, &plan, &args(&["ps", "-o", "args"]), None, Duration::from_secs(60), &CancellationToken::new()).await.result.unwrap();
        assert!(!ps.stdout.contains("sleep 600"), "nothing it started is left:\n{}", ps.stdout);
        assert!(leftovers(&data, b.kind, None).is_empty(), "nothing left behind");
        clear(&b, name).await;
        let _ = std::fs::remove_dir_all(&data);
    }

    async fn debug_toolbox(b: Backend) {
        let pause = pause_dir(&b).await;
        let name = &crate::live::name();
        distroless(&b, name, &pause, &[]).await;
        let data = temp_dir("data");
        let options = options(&b, name).await.unwrap();
        if toolbox_support(b.kind) != Support::Available {
            assert_eq!(options.recommended, Some(Strategy::Copy), "{options:?}");
            let refused = prepare(&b, &data, name, Strategy::Toolbox, Toolbox::Busybox, &CancellationToken::new(), &mut |_| {}).await;
            assert!(matches!(&refused, Err(EngineError::Unsupported(reason)) if reason.contains("Copy In")), "{:?}", refused.err());
            clear(&b, name).await;
            return;
        }
        assert_eq!(options.recommended, Some(Strategy::Toolbox), "{options:?}");
        assert_eq!(options.platform.as_deref(), Some(if cfg!(target_arch = "aarch64") { "linux/arm64" } else { "linux/amd64" }));
        // The budget is with the image cached, so the first pull isn't timed.
        let pulled = ensure_toolbox(&b, Toolbox::Busybox, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        let started = Instant::now();
        let prepared = prepare(&b, &data, name, Strategy::Toolbox, Toolbox::Busybox, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        let ready = started.elapsed();
        let Leftover::Toolbox { helper, .. } = &prepared.leftover else { panic!("{:?}", prepared.leftover) };
        let helper = helper.clone();
        // Quayside names the toolbox, so it's registered to go with the test however it ends.
        crate::live::made(crate::live::Made::Container(helper.clone()));
        assert_eq!(prepared.session.files_at, TARGET);
        let (output, code, prompt) = drive(b.exe.clone(), b.argv(prepared.args.clone()), "ls /target/q; ls /target; ps; exit 3").await;
        let opened = ready + prompt.unwrap_or_else(|| panic!("no debug prompt: {output}"));
        eprintln!(
            "{}: the toolbox shell (image {}) prompted {opened:?} after Open Debug Shell ({ready:?} getting ready)",
            b.kind.display_name(),
            if pulled { "pulled first" } else { "cached" }
        );
        let text = crate::engine::parse::strip_ansi(&output);
        assert!(text.contains("pause"), "ls /target/q lists the container's own files: {text}");
        assert!(text.contains("etc"), "ls /target lists the container's root: {text}");
        assert!(text.contains("/q/pause"), "ps shows the container's processes: {text}");
        assert_eq!(code, Some(3), "{text}");
        budget(opened, Duration::from_secs(3), "the toolbox shell opens with the image cached");
        finish(&b, &data, &prepared.leftover).await;
        let left = b.containers().await.unwrap();
        assert!(!left.iter().any(|c| c.name == helper), "the toolbox is gone");
        assert!(leftovers(&data, b.kind, None).is_empty());
        clear(&b, name).await;
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Checks a time against the spec's budget when `QUAYSIDE_LIVE_BUDGETS` is set: on a busy PC or
    /// a shared CI runner every engine call slows down, so elsewhere the time is only printed.
    fn budget(took: Duration, limit: Duration, what: &str) {
        eprintln!("budget: {what} in {took:?} (budget {limit:?})");
        if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
            assert!(took < limit, "{what} in under {limit:?}, not {took:?}");
        }
    }

    async fn debug_copy_in(b: Backend) {
        let pause = pause_dir(&b).await;
        let name = &crate::live::name();
        distroless(&b, name, &pause, &[]).await;
        let data = temp_dir("data");
        let options = options(&b, name).await.unwrap();
        assert_eq!(options.copy_dir.as_deref(), Some(COPY_DIR), "{options:?}");
        // Downloaded once through Quayside's HTTP layer and checked; the budget is for the copy.
        let pin = static_busybox(options.platform.as_deref().and_then(|p| p.split('/').nth(1)).unwrap()).unwrap();
        let downloaded = Instant::now();
        let bytes = busybox(&data, pin, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        eprintln!("{}: BusyBox downloaded and checked in {:?}", b.kind.display_name(), downloaded.elapsed());
        // The copy alone, as Copy In makes it: one tar through `cp -`.
        let copying = Instant::now();
        b.copy_archive(name, copy_archive(COPY_DIR, &bytes).unwrap()).await.unwrap();
        budget(copying.elapsed(), Duration::from_millis(500), "copy in");

        let started = Instant::now();
        let prepared = prepare(&b, &data, name, Strategy::Copy, Toolbox::Busybox, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        let ready = started.elapsed();
        let (output, code, prompt) = drive(b.exe.clone(), b.argv(prepared.args.clone()), "ls -a /; id; exit 4").await;
        let prompt = prompt.unwrap_or_else(|| panic!("no debug prompt: {output}"));
        eprintln!("{}: Copy In ready in {ready:?} (inspect and copy); the shell prompted {:?} after Open Debug Shell", b.kind.display_name(), ready + prompt);
        let text = crate::engine::parse::strip_ansi(&output);
        assert!(text.contains(".quayside-debug") && text.contains("etc"), "ls -a / lists the container's root and BusyBox's folder: {text}");
        assert!(text.contains("uid=0(root)"), "{text}");
        assert_eq!(code, Some(4), "{text}");

        // The container stops before the shell's cleanup can run: BusyBox stays recorded, and goes
        // once the container starts again.
        run(&b, &["stop", name]).await;
        finish(&b, &data, &prepared.leftover).await;
        assert_eq!(leftovers(&data, b.kind, None).len(), 1, "kept until the container runs");
        run(&b, &["start", name]).await;
        for leftover in leftovers(&data, b.kind, None) {
            tidy(&b, &data, &leftover).await;
        }
        assert!(leftovers(&data, b.kind, None).is_empty());
        let (_, code) =
            cli::capture_with_code(&b.exe, &b.argv(args(&["exec", name, "/.quayside-debug/busybox", "true"])), Duration::from_secs(60)).await.unwrap();
        assert!(matches!(code, Some(126 | 127)), "copy in leaves nothing behind: exec of the removed BusyBox exited {code:?}");
        clear(&b, name).await;
        let _ = std::fs::remove_dir_all(&data);
    }

    async fn debug_read_only_root(b: Backend) {
        if b.kind == EngineKind::Wslc {
            eprintln!("skipped: wslc run has no --read-only");
            return;
        }
        let pause = pause_dir(&b).await;
        let name = &crate::live::name();
        distroless(&b, name, &pause, &["--read-only", "--tmpfs", "/dbg:exec"]).await;
        let data = temp_dir("data");
        let options = options(&b, name).await.unwrap();
        assert_eq!(options.recommended, Some(Strategy::Toolbox), "{options:?}");
        if !copies_into_mounts(b.kind) {
            assert!(refused(&options, Strategy::Copy).is_some_and(|r| r.contains("read-only")), "{options:?}");
            // As Docker Engine does: its cp can't write under a read-only root, even into a tmpfs.
            let archive = copy_archive("/dbg/.quayside-debug", b"x").unwrap();
            assert!(b.copy_archive(name, archive).await.is_err());
        } else {
            assert_eq!(options.copy_dir.as_deref(), Some("/dbg/.quayside-debug"), "{options:?}");
            let prepared = prepare(&b, &data, name, Strategy::Copy, Toolbox::Busybox, &CancellationToken::new(), &mut |_| {}).await.unwrap();
            let (output, code, _) = drive(b.exe.clone(), b.argv(prepared.args.clone()), "ls /; exit 5").await;
            assert_eq!(code, Some(5), "{output}");
            finish(&b, &data, &prepared.leftover).await;
            assert!(leftovers(&data, b.kind, None).is_empty());
        }
        clear(&b, name).await;
        let _ = std::fs::remove_dir_all(&data);
    }

    async fn debug_command(b: Backend) {
        let pause = pause_dir(&b).await;
        let name = &crate::live::name();
        distroless(&b, name, &pause, &[]).await;
        let data = temp_dir("data");
        let plan = plan_command(&b, name).await.unwrap();
        assert_eq!(plan.strategy, if toolbox_support(b.kind) == Support::Available { Strategy::Toolbox } else { Strategy::Copy });
        let command = args(&["ls", "q"]);
        let (out, code) = run_command(&b, &data, &plan, &command, None, Duration::from_secs(60), &CancellationToken::new()).await.result.unwrap();
        assert_eq!(code, Some(0), "{}", out.stderr);
        assert!(out.stdout.contains("pause"), "relative paths start at the container's root: {}", out.stdout);
        assert!(leftovers(&data, b.kind, None).is_empty(), "nothing left behind");
        clear(&b, name).await;
        let _ = std::fs::remove_dir_all(&data);
    }
}
