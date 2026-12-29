//! usbipd-win (https://github.com/dorssel/usbipd-win), which shares USB devices on Windows with WSL:
//! finding it, reading what it says about devices, and the commands Quayside runs.
//!
//! - `usbipd state` prints every device as JSON. `usbipd list` prints a table, read when `state`
//!   fails.
//! - Sharing a device (`bind`) and stopping (`unbind`) need administrator rights, so they run in an
//!   elevated PowerShell that Windows asks about first (`elevated`). Attaching to WSL and detaching
//!   don't, since usbipd-win 2.0.
//! - 4.0 changed `usbipd wsl attach` into `usbipd attach --wsl`, so Quayside drives 4.0 and later.
//!
//! The formats come from usbipd-win 5.3.0's source and from output people pasted into its issues
//! (`src-tauri/tests/fixtures/usb/README.md`).

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Device, DeviceKind, DeviceState};
use crate::engine::{
    cli,
    error::{EngineError, EngineResult},
};

/// The oldest usbipd-win Quayside drives.
pub const MINIMUM: &str = "4.0.0";
/// winget's id for usbipd-win.
pub const WINGET_ID: &str = "dorssel.usbipd-win";
/// The release Quayside installs without winget, from its GitHub release.
pub const PINNED: &str = "5.3.0";

/// One of the release's installers, with the size and SHA-256 its GitHub release lists.
pub struct Msi {
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

pub const MSI_X64: Msi = Msi {
    url: "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi",
    bytes: 4_501_504,
    sha256: "1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938",
};

pub const MSI_ARM64: Msi = Msi {
    url: "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_arm64.msi",
    bytes: 4_448_256,
    sha256: "efd7c4eb99b144c1623e616064a7b262f83d0994b0d7fde16c95d4b07528b24d",
};

/// The installer for this PC's processor.
pub fn msi() -> &'static Msi {
    if std::env::consts::ARCH == "aarch64" { &MSI_ARM64 } else { &MSI_X64 }
}

/// Where usbipd-win's installer puts it. It adds that folder to the system PATH too, but a
/// Quayside that was already running keeps the PATH it started with.
fn installed_at() -> PathBuf {
    let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    programs.join("usbipd-win").join("usbipd.exe")
}

/// usbipd.exe, when it's installed.
pub fn find() -> Option<PathBuf> {
    let fallback = installed_at();
    cli::find_executable("usbipd", &[fallback.to_str().unwrap_or_default()])
}

pub fn winget() -> Option<PathBuf> {
    cli::find_executable("winget", &[])
}

/// `usbipd --version` prints `5.0.0-10+Branch.master.Sha.…`; the version is what's before `-`.
pub fn read_version(out: &str) -> Option<String> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let version = line.split(['-', '+', ' ']).next()?;
    let parts: Vec<&str> = version.split('.').collect();
    (parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))).then(|| version.to_string())
}

/// Whether `version` is older than `wanted`, number by number.
pub fn older(version: &str, wanted: &str) -> bool {
    let numbers = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (a, b) = (numbers(version), numbers(wanted));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x < y;
        }
    }
    false
}

// ───────────── Reading devices ─────────────

#[derive(Deserialize)]
struct State {
    #[serde(rename = "Devices", default)]
    devices: Vec<Raw>,
}

/// One device as `usbipd state` writes it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Raw {
    #[serde(rename = "BusId")]
    bus_id: Option<String>,
    #[serde(rename = "ClientIPAddress")]
    client: Option<String>,
    #[serde(rename = "Description")]
    description: String,
    #[serde(rename = "InstanceId")]
    instance_id: String,
    #[serde(rename = "IsForced")]
    forced: bool,
    #[serde(rename = "PersistedGuid")]
    persisted: Option<String>,
}

/// usbipd's name for a device on a hub it can't share from, in place of a bus id.
const INCOMPATIBLE_HUB: &str = "IncompatibleHub";

/// The devices in `usbipd state`'s JSON, plugged in first, by bus id.
pub fn read_state(json: &str) -> Result<Vec<Device>, String> {
    let state: State = serde_json::from_str(json.trim_start_matches('\u{feff}').trim()).map_err(|e| format!("usbipd-win's state didn't read as JSON: {e}"))?;
    let mut devices: Vec<Device> = state
        .devices
        .into_iter()
        .filter(|d| !d.instance_id.is_empty())
        .map(|d| {
            let bus = d.bus_id.filter(|b| !b.is_empty());
            let state = match (&bus, &d.client, &d.persisted) {
                (Some(b), _, _) if b == INCOMPATIBLE_HUB => DeviceState::Incompatible,
                (None, _, Some(_)) => DeviceState::Unplugged,
                (None, _, None) => DeviceState::NotShared,
                (Some(_), Some(_), _) => DeviceState::Attached,
                (Some(_), None, Some(_)) => DeviceState::Shared,
                (Some(_), None, None) => DeviceState::NotShared,
            };
            let (vid, pid) = vid_pid(&d.instance_id).map_or((None, None), |(v, p)| (Some(v), Some(p)));
            Device {
                id: d.instance_id.clone(),
                bus_id: bus.filter(|b| b != INCOMPATIBLE_HUB),
                vid,
                pid,
                kind: kind_of(&d.description),
                name: d.description,
                serial: serial_of(&d.instance_id),
                state,
                forced: d.forced,
                guid: d.persisted.as_deref().and_then(|g| guid(g).ok()),
                client: d.client.filter(|c| !c.is_empty()),
                auto: None,
                nodes: Vec::new(),
            }
        })
        .collect();
    devices.sort_by_key(sort_key);
    Ok(devices)
}

/// Plugged-in devices by bus number then port, then the rest by name.
fn sort_key(d: &Device) -> (bool, u32, u32, String) {
    let (bus, port) = d
        .bus_id
        .as_deref()
        .and_then(|b| b.split_once('-'))
        .map_or((u32::MAX, u32::MAX), |(b, p)| (b.parse().unwrap_or(u32::MAX), p.parse().unwrap_or(u32::MAX)));
    (d.bus_id.is_none(), bus, port, d.name.clone())
}

/// `USB\VID_1366&PID_1051\001050114502` → `("1366", "1051")`, lowercase as `usbipd list` shows them.
pub fn vid_pid(instance_id: &str) -> Option<(String, String)> {
    let ids = instance_id.split('\\').nth(1)?.to_ascii_lowercase();
    let mut vid = None;
    let mut pid = None;
    for part in ids.split('&') {
        if let Some(v) = part.strip_prefix("vid_") {
            vid = Some(v.to_string());
        } else if let Some(p) = part.strip_prefix("pid_") {
            pid = Some(p.to_string());
        }
    }
    let hex = |s: &String| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
    Some((vid.filter(hex)?, pid.filter(hex)?))
}

/// The serial number at the end of an instance id. Windows makes up an id with `&`s in it for a
/// device that has none, such as `5&242A2F40&0&4`.
pub fn serial_of(instance_id: &str) -> Option<String> {
    let last = instance_id.split('\\').nth(2)?;
    (!last.is_empty() && !last.contains('&') && last.len() <= 126).then(|| last.to_string())
}

/// What a device probably is, from Windows' description of it, for its icon and for the warning
/// before sharing a keyboard. Descriptions are in Windows' language, so this only reads the
/// English ones and serial ports' `(COMn)`; the rest are `Other`.
pub fn kind_of(description: &str) -> DeviceKind {
    let lower = description.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["(com", "serial", "uart", "cdc acm"]) {
        DeviceKind::Serial
    } else if has(&["input device", "keyboard", "mouse", "hid-compliant", "touchpad", "game controller", "smartcard", "smart card"]) {
        DeviceKind::Input
    } else if has(&["mass storage", "card reader", "flash drive", "disk drive", "uas"]) {
        DeviceKind::Storage
    } else if has(&["camera", "webcam", "uvc", "video"]) {
        DeviceKind::Camera
    } else if has(&["audio", "microphone", "speaker", "headset", "sound"]) {
        DeviceKind::Audio
    } else if has(&["bluetooth"]) {
        DeviceKind::Bluetooth
    } else if has(&["ethernet", "wireless lan", "wi-fi", "network adapter"]) {
        DeviceKind::Network
    } else {
        DeviceKind::Other
    }
}

/// Every state `usbipd list` writes, longest first so `Shared (forced)` wins over `Shared`. 3.x
/// wrote `Attached - <distro>`.
const LIST_STATES: [(&str, DeviceState, bool); 7] = [
    ("Shared (forced)", DeviceState::Shared, true),
    ("Incompatible hub", DeviceState::Incompatible, false),
    ("Not shared", DeviceState::NotShared, false),
    ("Allowed", DeviceState::NotShared, false),
    ("Attached", DeviceState::Attached, false),
    ("Shared", DeviceState::Shared, false),
    ("Not attached", DeviceState::Shared, false),
];

/// The devices in `usbipd list`'s table, for when `usbipd state` fails. The table has no instance
/// ids, so a plugged-in device goes by its bus id and a persisted one by its GUID.
pub fn read_list(text: &str) -> Vec<Device> {
    let mut devices = Vec::new();
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim();
        match trimmed {
            "Connected:" | "Persisted:" => {
                section = trimmed;
                continue;
            }
            "" => continue,
            t if t.starts_with("BUSID ") || t.starts_with("GUID ") => continue,
            t if t.starts_with("usbipd:") => continue,
            _ => {}
        }
        match section {
            "Connected:" => devices.extend(list_row(line)),
            "Persisted:" => devices.extend(persisted_row(trimmed)),
            _ => {}
        }
    }
    devices
}

fn list_row(line: &str) -> Option<Device> {
    let mut rest = line.trim_start();
    let starts_blank = line.starts_with(' ');
    let mut bus = None;
    if !starts_blank {
        let (first, after) = rest.split_once(char::is_whitespace)?;
        bus = Some(bus_id(first).ok()?);
        rest = after.trim_start();
    }
    let (ids, after) = rest.split_once(char::is_whitespace)?;
    let (vid, pid) = ids.split_once(':')?;
    let hex = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
    if !hex(vid) || !hex(pid) {
        return None;
    }
    let rest = after.trim();
    let (word, state, forced) = LIST_STATES.iter().find(|(word, ..)| rest.ends_with(word) || rest.contains(&format!(" {word} - ")))?;
    let name = match rest.rfind(word) {
        Some(at) => rest[..at].trim(),
        None => rest,
    };
    let attached_to = rest.split_once(&format!("{word} - ")).map(|(_, distro)| distro.trim().to_string()).filter(|_| *word == "Attached");
    Some(Device {
        id: bus.clone().map_or_else(|| format!("hub:{vid}:{pid}"), |b| format!("busid:{b}")),
        bus_id: bus,
        vid: Some(vid.to_ascii_lowercase()),
        pid: Some(pid.to_ascii_lowercase()),
        kind: kind_of(name),
        name: name.to_string(),
        serial: None,
        state: *state,
        forced: *forced,
        guid: None,
        client: attached_to,
        auto: None,
        nodes: Vec::new(),
    })
}

fn persisted_row(line: &str) -> Option<Device> {
    let (first, name) = line.split_once(char::is_whitespace)?;
    let guid = guid(first).ok()?;
    Some(Device {
        id: format!("guid:{guid}"),
        bus_id: None,
        vid: None,
        pid: None,
        kind: kind_of(name.trim()),
        name: name.trim().to_string(),
        serial: None,
        state: DeviceState::Unplugged,
        forced: false,
        guid: Some(guid),
        client: None,
        auto: None,
        nodes: Vec::new(),
    })
}

// ───────────── Commands ─────────────

/// A bus id as usbipd-win writes and takes it: the bus and the port, each 1 to 99.
pub fn bus_id(text: &str) -> EngineResult<String> {
    let text = text.trim();
    let part = |s: &str| !s.is_empty() && s.len() <= 2 && !s.starts_with('0') && s.chars().all(|c| c.is_ascii_digit());
    match text.split_once('-') {
        Some((bus, port)) if part(bus) && part(port) => Ok(text.to_string()),
        _ => {
            let shown: String = text.chars().filter(|c| !c.is_control()).take(24).collect();
            Err(EngineError::InvalidInput(format!("“{shown}” isn't a USB bus id like 2-1.")))
        }
    }
}

/// A WSL distro's name, as WSL allows them.
pub fn distro_name(name: &str) -> EngineResult<String> {
    let ok = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !name.starts_with(['-', '.']);
    if ok { Ok(name.to_string()) } else { Err(EngineError::InvalidInput("That isn't a WSL distro's name.".into())) }
}

/// The GUID usbipd-win keeps for a shared device, as it writes and takes them: 8-4-4-4-12 hex digits.
pub fn guid(text: &str) -> EngineResult<String> {
    let text = text.trim();
    let groups: Vec<&str> = text.split('-').collect();
    let ok = groups.len() == 5 && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()));
    if ok { Ok(text.to_ascii_lowercase()) } else { Err(EngineError::InvalidInput("That isn't the GUID of a shared USB device.".into())) }
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

/// `usbipd attach`: through `distro` when given, else the WSL 2 distro usbipd-win picks.
pub fn attach_args(bus: &str, distro: Option<&str>) -> Vec<String> {
    let mut args = strings(&["attach", "--busid", bus, "--wsl"]);
    args.extend(distro.map(str::to_string));
    args
}

/// `usbipd attach --auto-attach`, which keeps running and attaches the device again whenever it's
/// plugged in or WSL starts. `unplugged` waits for a device that isn't plugged in now (4.4 and later).
pub fn auto_args(bus: &str, distro: Option<&str>, unplugged: bool) -> Vec<String> {
    let mut args = strings(&["attach", "--busid", bus, "--auto-attach"]);
    if unplugged {
        args.push("--unplugged".into());
    }
    args.push("--wsl".into());
    args.extend(distro.map(str::to_string));
    args
}

pub fn detach_args(bus: &str) -> Vec<String> {
    strings(&["detach", "--busid", bus])
}

/// `usbipd bind`. `force` hands the device to usbipd-win's driver for good, for devices Windows
/// won't let go of; Windows can't use it until it's unshared, and that needs a restart.
pub fn bind_args(bus: &str, force: bool) -> Vec<String> {
    let mut args = strings(&["bind", "--busid", bus]);
    if force {
        args.push("--force".into());
    }
    args
}

/// Which shared device `unbind` stops sharing: one that's plugged in, by its bus id, or one that
/// isn't, by its GUID. Both come checked from `bus_id` and `guid`.
pub enum Unbind<'a> {
    Bus(&'a str),
    Guid(&'a str),
}

pub fn unbind_args(which: Unbind) -> Vec<String> {
    match which {
        Unbind::Bus(bus) => strings(&["unbind", "--busid", bus]),
        Unbind::Guid(guid) => strings(&["unbind", "--guid", guid]),
    }
}

/// Where the elevated step writes what usbipd-win printed, in a folder of the job's own.
pub const OUT: &str = "out.txt";
pub const ERR: &str = "err.txt";

/// The script an elevated PowerShell runs: usbipd-win with `args`, its output and errors written
/// to files in `dir` so Quayside can read why it failed. Every argument comes from the builders
/// above, and `exe` and `dir` are quoted for PowerShell, so nothing in it comes from the webview
/// unchecked. `Start-Process` keeps usbipd-win's own words: `*>` would wrap each line of its
/// errors in PowerShell's.
pub fn elevated_script(exe: &Path, args: &[String], dir: &Path) -> EngineResult<String> {
    let text = |p: &Path| {
        p.to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .map(crate::wsldoctor::elevate::ps_quote)
            .ok_or_else(|| EngineError::InvalidInput(format!("{} isn't a path Windows can pass on.", p.display())))
    };
    let safe = |a: &String| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    if args.is_empty() || !args.iter().all(safe) {
        return Err(EngineError::InvalidInput("usbipd-win's arguments can only be letters, digits and hyphens.".into()));
    }
    let quoted: Vec<String> = args.iter().map(|a| crate::wsldoctor::elevate::ps_quote(a)).collect();
    Ok(format!(
        "$p = Start-Process -FilePath {exe} -ArgumentList {args} -RedirectStandardOutput {out} -RedirectStandardError {err} -NoNewWindow -Wait -PassThru\nif ($null -eq $p.ExitCode) {{ exit 1 }}\nexit $p.ExitCode\n",
        exe = text(exe)?,
        args = quoted.join(","),
        out = text(&dir.join(OUT))?,
        err = text(&dir.join(ERR))?,
    ))
}

/// What the elevated step wrote: Windows PowerShell writes UTF-16 with a byte order mark.
pub fn read_output(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// winget's install of usbipd-win, which asks Windows for administrator rights on its own.
pub fn winget_args() -> Vec<String> {
    strings(&[
        "install",
        "--exact",
        "--id",
        WINGET_ID,
        "--source",
        "winget",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
    ])
}

/// Windows Installer's install of the downloaded package, with its progress bar and no restart.
pub fn msiexec_args(msi: &Path) -> Vec<String> {
    vec!["/i".into(), msi.display().to_string(), "/passive".into(), "/norestart".into()]
}

/// The commands installing runs, as someone would type them, for the "what will change" card.
pub fn install_commands(winget: bool) -> Vec<String> {
    if winget {
        return vec![format!("winget {}", winget_args().join(" "))];
    }
    let file = msi().url.rsplit('/').next().unwrap_or_default();
    vec![format!("msiexec /i %TEMP%\\{file} /passive /norestart")]
}

// ───────────── usbipd-win's errors, in plain words ─────────────

/// What usbipd-win printed, as an error that says what to do. `usbipd: error:` lines carry the
/// reason; `info` lines and the Linux side's `WSL usbip:` lines are kept as detail.
pub fn explain(stderr: &str, stdout: &str) -> EngineError {
    let lines: Vec<&str> = stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty()).collect();
    let all = lines.join("\n");
    let has = |text: &str| all.contains(text);
    let message = if has("Device is not shared") {
        "Share the device first. Windows asks for administrator rights once."
    } else if has("There is no WSL 2 distribution running") || has("The selected WSL distribution is not running") {
        "No WSL distro is running, and usbipd-win attaches devices through one. Start Docker Engine or Podman, then try again."
    } else if has("WSL kernel is not USBIP capable") || has("Loading vhci_hcd failed") {
        "WSL's kernel can't take USB devices. Update WSL with wsl --update, then try again."
    } else if has("There is no device with busid") || has("There is no device with guid") {
        "The device isn't plugged in anymore. Plug it in again, then try again."
    } else if has("is already attached to a client") {
        "The device is already attached. Detach it first."
    } else if has("firewall") {
        "A firewall is blocking WSL from reaching usbipd-win on TCP port 3240. Allow that port for WSL, then try again."
    } else if has("used by Windows") || has("Device busy") {
        "Windows is still using the device. Close the program using it, or share it with Force, which keeps Windows from using it."
    } else if has("Device in error state") {
        "The device didn't start in WSL. Unplug it, plug it in again and try again. Some devices only work shared with Force."
    } else if has("The service is currently not running") || has("VBoxUsbMon") {
        "usbipd-win's service isn't running. Restart Windows, or reinstall usbipd-win."
    } else if has("Access denied") || has("requires administrator privileges") {
        "That needs administrator rights, and Windows didn't give them."
    } else if has("WSL support was not installed") {
        "usbipd-win was installed without its WSL part. Reinstall it with the WSL feature."
    } else if has("is not supported") && has("Networking mode") {
        "usbipd-win doesn't support WSL's networking mode. Switch WSL to NAT or mirrored networking."
    } else {
        ""
    };
    let reason = lines.iter().find_map(|l| l.strip_prefix("usbipd: error:")).map(str::trim);
    match (message, reason) {
        ("", Some(reason)) => EngineError::Command { message: format!("usbipd-win: {reason}"), detail: (lines.len() > 1).then(|| all.clone()) },
        ("", None) => cli::command_error(stderr, stdout),
        (message, _) => EngineError::Command { message: message.into(), detail: (!all.is_empty()).then_some(all) },
    }
}

/// The last thing an auto-attach loop said, without its timestamp: "Device 3-4 is available.
/// Attempting to attach...".
pub fn loop_line(line: &str) -> Option<String> {
    let line = line.trim();
    let line = line
        .strip_prefix("usbipd: info:")
        .or_else(|| line.strip_prefix("usbipd: warning:"))
        .or_else(|| line.strip_prefix("usbipd: error:"))
        .unwrap_or(line)
        .trim();
    let line = line.strip_prefix("WSL ").unwrap_or(line);
    // `2026-08-26 10:51:06 Device 3-4 is available.`
    let timestamped = line.len() > 20 && line.as_bytes().get(4) == Some(&b'-') && line.as_bytes().get(13) == Some(&b':');
    let line = if timestamped { line[20..].trim() } else { line };
    (!line.is_empty()).then(|| line.chars().filter(|c| !c.is_control()).take(200).collect())
}
