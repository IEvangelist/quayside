//! USB and serial devices for containers (docs/specs/w3-usb-devices.md), behind the `usb-devices`
//! Labs flag.
//!
//! - Windows: usbipd-win shares a USB device with WSL (`usbipd`). Quayside finds it or installs
//!   it, lists devices from `usbipd state`, shares one (`bind`, which asks for administrator rights
//!   once), attaches it to WSL and detaches it, and keeps the devices you choose attached (`auto`).
//!   An attached device shows up in every WSL 2 distro, so Docker Engine in WSL, Docker Desktop and
//!   a Podman machine can give it to containers. WSL Containers runs containers in a VM of its own
//!   and takes no devices.
//! - Linux: containers take this computer's devices directly; Quayside lists them from sysfs.
//! - macOS: Docker's, Podman's and Apple's VMs can't reach the Mac's USB devices.
//!
//! The Devices page reads usbipd-win's state every 30 seconds while it shows, at once when a device
//! is plugged in or removed (`changes`), and nothing reads it otherwise. The device nodes inside the
//! engine's VM (`nodes`) are read only when what's attached changes, since each look starts a
//! process in WSL. While a device is attached, the engine in use doesn't rest: Resource saver would
//! stop its WSL distro, and WSL with it, which detaches it.

pub mod auto;
pub mod changes;
pub mod commands;
pub mod nodes;
pub mod usbipd;

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use serde::Serialize;
use tauri::{AppHandle, Manager};

pub use auto::AutoView;
pub use nodes::{DeviceMapping, Node, VmDevice};

use crate::{
    engine::{
        Backend, QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    features::{self, FeatureId},
    locks::LockExt,
    state::AppState,
};

pub const MAC_REASON: &str = "Containers on a Mac run in a Linux VM, and Docker's, Podman's and Apple's VMs can't reach this Mac's USB devices.";
pub const WSLC_REASON: &str = "WSL Containers can't pass devices into containers. Docker Engine and Podman can.";
pub const APPLE_REASON: &str = "Apple's containers can't pass devices into containers.";
pub const WINDOWS_REASON: &str = "Windows containers can't take USB devices: usbipd-win shares them with WSL, where the Linux engines run.";
/// How long usbipd-win gets to list devices, and to attach one: attaching checks WSL's kernel,
/// network and firewall first.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
const ATTACH_TIMEOUT: Duration = Duration::from_secs(90);
/// How long Windows' administrator prompt may wait for an answer.
const ELEVATED_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Where Quayside runs, as the Devices page needs to know.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

impl Platform {
    pub const HERE: Platform = if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Macos
    } else {
        Platform::Linux
    };
}

/// Where a device is, as its lamp on the Devices page says.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DeviceState {
    /// Plugged in, and only Windows uses it.
    NotShared,
    /// usbipd-win may hand it to WSL.
    Shared,
    /// Attached to WSL, so engines there can give it to containers.
    Attached,
    /// Shared before, and not plugged in now.
    Unplugged,
    /// On a USB hub usbipd-win can't share from.
    Incompatible,
    /// On Linux: containers can have it as it is.
    Available,
}

/// What a device probably is, for its icon and for the warning before sharing a keyboard.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Serial,
    Input,
    Storage,
    Camera,
    Audio,
    Network,
    Bluetooth,
    Other,
}

/// A USB device on this computer.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// usbipd-win's instance id on Windows; the ids and serial number or port on Linux.
    pub id: String,
    /// Where it's plugged in: usbipd-win's bus id (`2-1`), or the port on Linux (`1-2.1`).
    pub bus_id: Option<String>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub name: String,
    pub serial: Option<String>,
    pub kind: DeviceKind,
    pub state: DeviceState,
    /// Shared with `--force`: Windows can't use it until it's unshared and Windows restarts.
    pub forced: bool,
    /// usbipd-win's id for a shared device, which unsharing one that isn't plugged in takes.
    pub guid: Option<String>,
    /// WSL's address while attached.
    pub client: Option<String>,
    /// Attach automatically, when it's on for this device.
    pub auto: Option<AutoView>,
    /// Its device nodes, on Linux. On Windows they're inside WSL, from `usb_engine`.
    pub nodes: Vec<Node>,
}

impl Device {
    fn from_vm(d: VmDevice) -> Device {
        let key = d.serial.clone().unwrap_or_else(|| d.port.clone());
        Device {
            id: format!("{}:{}:{key}", d.vid, d.pid),
            bus_id: Some(d.port.clone()),
            name: d.name(),
            vid: Some(d.vid),
            pid: Some(d.pid),
            serial: d.serial,
            kind: d.kind,
            state: DeviceState::Available,
            forced: false,
            guid: None,
            client: None,
            auto: None,
            nodes: d.nodes,
        }
    }
}

/// usbipd-win, on Windows.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    /// Older than `minimum`, whose commands Quayside doesn't know.
    pub outdated: bool,
    pub minimum: &'static str,
    pub install: InstallPlan,
}

/// What installing usbipd-win does, shown before it does it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    /// winget is here, so it installs the newest release. Without it, Quayside downloads `version`.
    pub winget: bool,
    pub version: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// The commands it runs, as you'd type them.
    pub commands: Vec<String>,
}

impl InstallPlan {
    pub fn new(winget: bool) -> InstallPlan {
        let msi = usbipd::msi();
        InstallPlan { winget, version: usbipd::PINNED, url: msi.url, bytes: msi.bytes, sha256: msi.sha256, commands: usbipd::install_commands(winget) }
    }
}

/// The Devices page: this computer's USB devices, and what it takes to share them.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsbView {
    pub platform: Platform,
    /// The `usb-devices` flag.
    pub on: bool,
    /// Why this computer can't give containers its devices.
    pub unsupported: Option<String>,
    pub tool: Option<Tool>,
    pub devices: Vec<Device>,
    /// Why the list couldn't be read.
    pub error: Option<String>,
    /// How long reading took.
    pub read_ms: u64,
}

/// What an engine's containers can have: the devices where they run.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineDevices {
    pub engine: EngineKind,
    pub supported: bool,
    /// Why it can't, or what to know first.
    pub reason: Option<String>,
    /// Where its containers run: a WSL distro, or "this computer".
    pub place: Option<String>,
    pub devices: Vec<VmDevice>,
}

impl EngineDevices {
    fn refused(engine: EngineKind, reason: impl Into<String>) -> EngineDevices {
        EngineDevices { engine, supported: false, reason: Some(reason.into()), place: None, devices: Vec::new() }
    }
}

/// A container's devices.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContainerDevices {
    pub id: String,
    pub devices: Vec<DeviceMapping>,
}

pub fn enabled() -> bool {
    features::enabled(FeatureId::UsbDevices)
}

/// What a command says while the flag is off.
pub fn refusal() -> EngineError {
    EngineError::Unsupported(features::refusal(FeatureId::UsbDevices))
}

fn check_on() -> EngineResult<()> {
    if enabled() { Ok(()) } else { Err(refusal()) }
}

// ───────────── Reading devices ─────────────

/// This computer's devices: usbipd-win's on Windows, sysfs's on Linux. With the flag off it reads
/// nothing.
pub async fn read() -> UsbView {
    let started = Instant::now();
    let on = enabled();
    let mut view = UsbView { platform: Platform::HERE, on, unsupported: None, tool: None, devices: Vec::new(), error: None, read_ms: 0 };
    match Platform::HERE {
        Platform::Macos => view.unsupported = Some(MAC_REASON.into()),
        _ if !on => {}
        Platform::Windows => read_windows(&mut view).await,
        Platform::Linux => match probe_here().await {
            Ok(devices) => view.devices = devices.into_iter().map(Device::from_vm).collect(),
            Err(e) => view.error = Some(e.to_string()),
        },
    }
    view.read_ms = started.elapsed().as_millis() as u64;
    view
}

async fn read_windows(view: &mut UsbView) {
    let install = InstallPlan::new(usbipd::winget().is_some());
    let Some(exe) = usbipd::find() else {
        view.tool = Some(Tool { installed: false, version: None, path: None, outdated: false, minimum: usbipd::MINIMUM, install });
        hold(0);
        return;
    };
    let version = version_of(&exe).await;
    let outdated = version.as_deref().is_some_and(|v| usbipd::older(v, usbipd::MINIMUM));
    view.tool = Some(Tool { installed: true, version, path: Some(exe.display().to_string()), outdated, minimum: usbipd::MINIMUM, install });
    if outdated {
        return;
    }
    match devices_of(&exe).await {
        Ok(mut devices) => {
            for d in &mut devices {
                d.auto = auto::view_of(&d.id);
            }
            hold(attached(&devices));
            view.devices = devices;
        }
        Err(e) => view.error = Some(e.to_string()),
    }
}

/// usbipd-win's devices: `state`, or `list` when that fails.
async fn devices_of(exe: &Path) -> EngineResult<Vec<Device>> {
    let state = cli::capture(exe, &["state".to_string()], LIST_TIMEOUT).await;
    if let Ok(out) = &state
        && out.success
        && let Ok(devices) = usbipd::read_state(&out.stdout)
    {
        return Ok(devices);
    }
    let out = cli::capture(exe, &["list".to_string()], LIST_TIMEOUT).await?;
    if !out.success {
        return Err(usbipd::explain(&out.stderr, &out.stdout));
    }
    Ok(usbipd::read_list(&out.stdout))
}

/// Devices attached to a client: WSL, as Quayside uses usbipd-win.
fn attached(devices: &[Device]) -> usize {
    devices.iter().filter(|d| d.state == DeviceState::Attached).count()
}

/// `usbipd --version`, read once for each install.
async fn version_of(exe: &Path) -> Option<String> {
    type Seen = Option<(PathBuf, Option<SystemTime>, Option<String>)>;
    static SEEN: Mutex<Seen> = Mutex::new(None);
    let modified = std::fs::metadata(exe).and_then(|m| m.modified()).ok();
    if let Some((path, at, version)) = SEEN.lock_safe().as_ref()
        && path == exe
        && *at == modified
    {
        return version.clone();
    }
    let out = cli::capture(exe, &["--version".to_string()], LIST_TIMEOUT).await.ok()?;
    let version = usbipd::read_version(&out.stdout);
    *SEEN.lock_safe() = Some((exe.to_path_buf(), modified, version.clone()));
    version
}

/// Runs `PROBE` on this computer.
async fn probe_here() -> EngineResult<Vec<VmDevice>> {
    let sh = cli::find_executable("sh", &["/bin/sh"]).ok_or_else(|| EngineError::Unsupported("Quayside needs /bin/sh to read USB devices.".into()))?;
    let out = cli::capture(&sh, &["-c".to_string(), nodes::PROBE.to_string()], LIST_TIMEOUT).await?;
    nodes::read_probe(&out.stdout).ok_or_else(|| EngineError::Io("Quayside couldn't read this computer's USB devices from /sys.".into()))
}

// ───────────── Where the engine's containers run ─────────────

/// The WSL distro an engine's containers run in: Docker Engine's own distro, Docker Desktop's,
/// or the Podman machine's. Its kernel is the one usbipd-win attaches devices to.
pub async fn distro_of(backend: &Backend) -> Result<String, String> {
    if let Some(remote) = backend.remote() {
        return Err(format!(
            "{} runs on {}, so its containers get that computer's devices, which Quayside can't list. Type a device's path in the Run dialog.",
            remote.name, remote.host
        ));
    }
    match backend.kind {
        EngineKind::Wslc => Err(WSLC_REASON.into()),
        EngineKind::Apple => Err(APPLE_REASON.into()),
        EngineKind::WindowsContainers => Err(WINDOWS_REASON.into()),
        EngineKind::Docker => Ok(crate::engine::wsl::distro_of(&backend.prefix).unwrap_or("docker-desktop").to_string()),
        EngineKind::Podman => {
            let named = backend.prefix.windows(2).find(|w| w[0] == "--connection" || w[0] == "-c").map(|w| w[1].trim_end_matches("-root").to_string());
            let machine = match named {
                Some(name) => name,
                None => {
                    let out = backend.run(crate::engine::strings(&["machine", "list", "--format", "json"]), QUERY_TIMEOUT).await.map_err(|e| e.to_string())?;
                    let machines = crate::engine::podman_machines(&out)?;
                    let pick = machines.iter().find(|m| m.running).or_else(|| machines.iter().find(|m| m.default)).or(machines.first());
                    pick.map(|m| m.name.clone()).ok_or_else(|| "Podman has no machine to run containers in yet.".to_string())?
                }
            };
            Ok(machine_distro(&machine))
        }
    }
}

/// Podman names a machine's WSL distro after it, with `podman-` in front unless it starts so.
pub fn machine_distro(machine: &str) -> String {
    if machine.starts_with("podman") { machine.to_string() } else { format!("podman-{machine}") }
}

fn wsl_exe() -> EngineResult<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]).ok_or_else(|| EngineError::Unsupported("WSL isn't installed.".into()))
}

/// The WSL distros running now. Quayside never starts one just to look inside it.
async fn running_distros(wsl: &Path) -> EngineResult<Vec<String>> {
    let out = cli::run(wsl, &crate::engine::strings(&["--list", "--running", "--quiet"]), QUERY_TIMEOUT).await?;
    Ok(out.lines().map(|l| l.trim().trim_matches('\u{feff}').to_string()).filter(|l| !l.is_empty()).collect())
}

/// What the engine's containers can have, read where they run.
pub async fn engine_devices(backend: Option<&Backend>, engine: EngineKind) -> EngineDevices {
    match (Platform::HERE, engine) {
        (_, EngineKind::Wslc) => return EngineDevices::refused(engine, WSLC_REASON),
        (_, EngineKind::Apple) => return EngineDevices::refused(engine, APPLE_REASON),
        (_, EngineKind::WindowsContainers) => return EngineDevices::refused(engine, WINDOWS_REASON),
        (Platform::Macos, _) => return EngineDevices::refused(engine, MAC_REASON),
        _ => {}
    }
    let Some(backend) = backend else {
        return EngineDevices::refused(engine, format!("{} isn't running. Start it to see the devices its containers can have.", engine.display_name()));
    };
    if let Some(remote) = backend.remote() {
        let reason = format!(
            "{} runs on {}, so its containers get that computer's devices, which Quayside can't list. Type a device's path in the Run dialog.",
            remote.name, remote.host
        );
        return EngineDevices { engine, supported: true, reason: Some(reason), place: Some(remote.host), devices: Vec::new() };
    }
    if Platform::HERE == Platform::Linux {
        let rootless = backend.kind == EngineKind::Podman;
        return match probe_here().await {
            Ok(devices) => EngineDevices {
                engine,
                supported: true,
                reason: rootless.then(|| "Rootless Podman gives a container only the devices your user can open. For serial ports, that usually means being in the dialout group.".to_string()),
                place: Some("this computer".into()),
                devices,
            },
            Err(e) => EngineDevices { engine, supported: true, reason: Some(e.to_string()), place: Some("this computer".into()), devices: Vec::new() },
        };
    }
    let distro = match distro_of(backend).await {
        Ok(distro) => distro,
        Err(reason) => return EngineDevices::refused(engine, reason),
    };
    match probe_distro(&distro).await {
        Ok(devices) => EngineDevices { engine, supported: true, reason: None, place: Some(distro), devices },
        Err(e) => EngineDevices { engine, supported: true, reason: Some(e.to_string()), place: Some(distro), devices: Vec::new() },
    }
}

/// Runs `PROBE` in a running WSL distro.
async fn probe_distro(distro: &str) -> EngineResult<Vec<VmDevice>> {
    let distro = usbipd::distro_name(distro)?;
    let wsl = wsl_exe()?;
    if !running_distros(&wsl).await?.iter().any(|d| d.eq_ignore_ascii_case(&distro)) {
        return Err(EngineError::Unsupported(format!("{distro} isn't running, so Quayside can't see the devices attached to WSL.")));
    }
    let args = crate::engine::strings(&["-d", &distro, "--exec", "sh", "-c", nodes::PROBE]);
    let out = cli::capture(&wsl, &args, LIST_TIMEOUT).await?;
    nodes::read_probe(&out.stdout).ok_or_else(|| cli::command_error(&out.stderr, &out.stdout))
}

/// The distro to attach through: the engine's own, when it's a distro usbipd-win can mount its
/// client in. Docker Desktop's is left to usbipd-win, which picks a running WSL 2 distro itself.
async fn attach_distro(backend: Option<&Backend>) -> Option<String> {
    let backend = backend.filter(|b| b.remote().is_none())?;
    match backend.kind {
        EngineKind::Docker => crate::engine::wsl::distro_of(&backend.prefix).map(str::to_string),
        EngineKind::Podman => distro_of(backend).await.ok(),
        EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => None,
    }
}

// ───────────── Containers' devices ─────────────

/// Each container's devices, by id. Inspect answers once per container, since a container's devices
/// can't change without making a new one.
pub async fn containers_devices(backend: &Backend, ids: &[String]) -> EngineResult<Vec<ContainerDevices>> {
    if matches!(backend.kind, EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers) || ids.is_empty() {
        return Ok(Vec::new());
    }
    static SEEN: Mutex<Vec<(EngineKind, String, Vec<DeviceMapping>)>> = Mutex::new(Vec::new());
    let ids: Vec<String> = ids.iter().map(|id| cli::operand(id, "container")).collect::<EngineResult<_>>()?;
    let known = |id: &str| SEEN.lock_safe().iter().find(|(k, i, _)| *k == backend.kind && i == id).map(|(_, _, m)| m.clone());
    let unknown: Vec<String> = ids.iter().filter(|id| known(id).is_none()).cloned().collect();
    if !unknown.is_empty() {
        let mut args = if backend.kind == EngineKind::Podman {
            crate::engine::strings(&["container", "inspect"])
        } else {
            crate::engine::strings(&["inspect", "--type", "container"])
        };
        args.extend(unknown.iter().cloned());
        // A container removed in the meantime fails the command, which still prints the rest.
        let out = cli::capture(&backend.exe, &backend.argv(args), QUERY_TIMEOUT).await?;
        let items = match serde_json::from_str::<serde_json::Value>(out.stdout.trim()) {
            Ok(serde_json::Value::Array(items)) => items,
            _ if !out.success => return Err(cli::command_error(&out.stderr, &out.stdout)),
            _ => Vec::new(),
        };
        let mut seen = SEEN.lock_safe();
        // A few hundred containers at most; the oldest go first.
        if seen.len() > 2000 {
            seen.drain(..1000);
        }
        for item in &items {
            let full = item.get("Id").and_then(serde_json::Value::as_str).unwrap_or_default();
            let name = item.get("Name").and_then(serde_json::Value::as_str).unwrap_or_default().trim_start_matches('/');
            let found = nodes::mappings(item);
            for id in unknown.iter().filter(|id| (!full.is_empty() && full.starts_with(id.as_str())) || name == id.as_str()) {
                seen.push((backend.kind, id.clone(), found.clone()));
            }
        }
    }
    Ok(ids.iter().filter_map(|id| known(id).map(|devices| ContainerDevices { id: id.clone(), devices })).filter(|c| !c.devices.is_empty()).collect())
}

// ───────────── Changing things ─────────────

fn tool() -> EngineResult<PathBuf> {
    usbipd::find().ok_or_else(|| EngineError::Unsupported("usbipd-win isn't installed. Install it on the Devices page first.".into()))
}

/// Attaches a shared device to WSL, through the engine's distro when it has one.
pub async fn attach(backend: Option<&Backend>, bus: &str) -> EngineResult<()> {
    let bus = usbipd::bus_id(bus)?;
    let exe = tool()?;
    let distro = attach_distro(backend).await;
    let out = cli::capture(&exe, &usbipd::attach_args(&bus, distro.as_deref()), ATTACH_TIMEOUT).await?;
    if !out.success {
        return Err(usbipd::explain(&out.stderr, &out.stdout));
    }
    Ok(())
}

pub async fn detach(bus: &str) -> EngineResult<()> {
    let bus = usbipd::bus_id(bus)?;
    let exe = tool()?;
    stop_attaching(&exe, Some(&bus), None).await?;
    let out = cli::capture(&exe, &usbipd::detach_args(&bus), QUERY_TIMEOUT).await?;
    if !out.success {
        return Err(usbipd::explain(&out.stderr, &out.stdout));
    }
    Ok(())
}

/// Shares a device with WSL. Windows asks for administrator rights first.
pub async fn share(bus: &str, force: bool) -> EngineResult<()> {
    let bus = usbipd::bus_id(bus)?;
    elevated(&usbipd::bind_args(&bus, force)).await
}

/// Stops sharing a device, which detaches it: one that's plugged in by its bus id, one that isn't
/// by its GUID. Windows asks for administrator rights first.
pub async fn unshare(bus: Option<&str>, guid: Option<&str>) -> EngineResult<()> {
    match (bus, guid) {
        (Some(bus), _) => {
            let bus = usbipd::bus_id(bus)?;
            stop_attaching(&tool()?, Some(&bus), None).await?;
            elevated(&usbipd::unbind_args(usbipd::Unbind::Bus(&bus))).await
        }
        (None, Some(guid)) => {
            let guid = usbipd::guid(guid)?;
            stop_attaching(&tool()?, None, Some(&guid)).await?;
            elevated(&usbipd::unbind_args(usbipd::Unbind::Guid(&guid))).await
        }
        (None, None) => Err(EngineError::InvalidInput("Name the device to stop sharing by its bus id or its GUID.".into())),
    }
}

/// Whether `d` is the device a command names by its bus id or its GUID.
fn named(d: &Device, bus: Option<&str>, guid: Option<&str>) -> bool {
    bus.is_some_and(|b| d.bus_id.as_deref() == Some(b)) || guid.is_some_and(|g| d.guid.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(g)))
}

/// A device set to attach automatically would be attached again at once, so detaching it or no
/// longer sharing it turns that off first.
async fn stop_attaching(exe: &Path, bus: Option<&str>, guid: Option<&str>) -> EngineResult<()> {
    let remembered = auto::remembered();
    if remembered.is_empty() {
        return Ok(());
    }
    let devices = devices_of(exe).await?;
    for d in auto::chosen(&devices, &remembered).into_iter().filter(|d| named(d, bus, guid)) {
        auto::set(d, false)?;
    }
    Ok(())
}

/// Runs usbipd-win with `args` in an elevated PowerShell, after Windows asks.
async fn elevated(args: &[String]) -> EngineResult<()> {
    use crate::wsldoctor::elevate;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let exe = tool()?;
    let dir = std::env::temp_dir().join(format!("quayside-usbipd-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir)?;
    let result = async {
        let script = usbipd::elevated_script(&exe, args, &dir)?;
        let powershell = elevate::powershell()?;
        let output = cli::finish(cli::command(&powershell, &elevate::launcher(&script)).spawn()?, ELEVATED_TIMEOUT, None).await?;
        let read = |name: &str| std::fs::read(dir.join(name)).map(|b| usbipd::read_output(&b)).unwrap_or_default();
        match output.status.code() {
            Some(0) => Ok(()),
            Some(elevate::DECLINED) => Err(EngineError::Cancelled),
            code => {
                let (out, err) = (read(usbipd::OUT), read(usbipd::ERR));
                if out.trim().is_empty() && err.trim().is_empty() {
                    return Err(EngineError::Command {
                        message: "usbipd-win didn't make the change.".into(),
                        detail: code.map(|c| format!("It exited with {c}.")),
                    });
                }
                Err(usbipd::explain(&err, &out))
            }
        }
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// ───────────── Keeping the engine awake ─────────────

/// One guard per device attached to WSL: while any is held, Resource saver doesn't rest the
/// engine in use, which would stop WSL and detach them.
static HOLDS: Mutex<Vec<crate::saver::Busy>> = Mutex::new(Vec::new());
static ATTACHED: AtomicUsize = AtomicUsize::new(0);

/// Holds the engine in use awake once for each of `attached` devices, or lets go.
pub fn hold(attached: usize) {
    ATTACHED.store(attached, Ordering::Relaxed);
    let mut holds = HOLDS.lock_safe();
    holds.truncate(attached);
    while holds.len() < attached {
        match crate::saver::device() {
            Some(busy) => holds.push(busy),
            None => break,
        }
    }
}

/// Resource saver follows another engine, or the same one again: the holds on the one before
/// count for nothing, so they're taken again on this one.
pub fn saver_followed() {
    let attached = ATTACHED.load(Ordering::Relaxed);
    HOLDS.lock_safe().clear();
    hold(attached);
}

// ───────────── Starting and following the flag ─────────────

/// Reads which devices attach automatically, and follows the flag: turned on, Quayside follows
/// device changes; turned off, it stops their loops and lets the engine rest again.
pub fn setup(app: &AppHandle, data_dir: &Path) {
    auto::init(data_dir);
    let follows = Platform::HERE != Platform::Macos;
    if follows && enabled() {
        changes::start(app);
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut was = enabled();
        let mut flags = features::subscribe();
        while flags.changed().await.is_ok() {
            let now = enabled();
            if now == was {
                continue;
            }
            was = now;
            if now {
                if follows {
                    changes::start(&app);
                }
                if let Some(state) = app.try_state::<AppState>()
                    && let Some(backend) = state.active_backend()
                {
                    activated(&backend);
                }
            } else {
                changes::stop();
                auto::stop_all();
                hold(0);
            }
        }
    });
}

/// An engine became the one in use: devices that attach automatically start attaching through it,
/// and the usbipd-win state is read once so Resource saver knows what's attached.
pub fn activated(backend: &Backend) {
    if !enabled() || Platform::HERE != Platform::Windows || usbipd::find().is_none() {
        return;
    }
    let backend = backend.clone();
    tauri::async_runtime::spawn(async move {
        let Some(exe) = usbipd::find() else { return };
        let devices = devices_of(&exe).await.unwrap_or_default();
        hold(attached(&devices));
        if auto::remembered().is_empty() || !matches!(backend.kind, EngineKind::Docker | EngineKind::Podman) || backend.remote().is_some() {
            return;
        }
        let distro = attach_distro(Some(&backend)).await;
        auto::start_all(&exe, distro.as_deref(), &devices);
    });
}

/// The engine in use, for commands that attach through it.
pub fn active_backend(state: &AppState, engine: Option<EngineKind>) -> Option<Backend> {
    match engine {
        Some(kind) => state.backend_for(kind).ok(),
        None => state.active_backend(),
    }
}

// ───────────── One answer, for agents and the command line ─────────────

/// A device's nodes where the engine runs: its own on Linux; on Windows, those of the device WSL
/// has with the same ids, and serial number when it has one.
pub fn nodes_of(d: &Device, vm: &[VmDevice]) -> Vec<Node> {
    if !d.nodes.is_empty() {
        return d.nodes.clone();
    }
    if d.state != DeviceState::Attached {
        return Vec::new();
    }
    let same = |a: &Option<String>, b: &String| a.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(b));
    vm.iter()
        .filter(|v| {
            same(&d.vid, &v.vid)
                && same(&d.pid, &v.pid)
                && (d.serial.is_none() || v.serial.as_deref().is_some_and(|s| d.serial.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(s))))
        })
        .flat_map(|v| v.nodes.clone())
        .collect()
}

/// A device's state, as a person says it.
pub fn state_word(state: DeviceState) -> &'static str {
    match state {
        DeviceState::NotShared => "not shared",
        DeviceState::Shared => "shared",
        DeviceState::Attached => "attached to WSL",
        DeviceState::Unplugged => "unplugged",
        DeviceState::Incompatible => "on a hub usbipd-win can't share from",
        DeviceState::Available => "available",
    }
}

/// The device nodes of the USB devices attached now where `backend`'s containers run, each with
/// its device's name: exactly the paths `list_usb_devices` reports, by path and stable name. Agents
/// may give a container only these (`mcp::tools::devices::for_container`). The error says why
/// there are none to read.
pub async fn attached_nodes(backend: &Backend) -> Result<Vec<(Node, String)>, String> {
    let view = read().await;
    if let Some(reason) = view.unsupported {
        return Err(reason);
    }
    if let Some(error) = view.error {
        return Err(error);
    }
    let engine = engine_devices(Some(backend), backend.kind).await;
    if !engine.supported {
        return Err(engine.reason.unwrap_or_else(|| format!("{}'s containers can't have USB devices.", backend.kind.display_name())));
    }
    let nodes: Vec<(Node, String)> = view.devices.iter().flat_map(|d| nodes_of(d, &engine.devices).into_iter().map(|n| (n, d.name.clone()))).collect();
    match engine.reason {
        // Why none could be read: a remote engine's devices are that computer's, or WSL isn't running.
        Some(reason) if nodes.is_empty() => Err(reason),
        _ => Ok(nodes),
    }
}

/// The Devices page in one answer: each device with where it is, its paths where the engine runs
/// and the running containers that have it. A resting engine isn't woken to look inside it.
pub async fn report(backend: Option<&Backend>) -> serde_json::Value {
    use crate::engine::model::ContainerState;
    use serde_json::json;
    let view = read().await;
    let engine = match backend {
        Some(b) if view.on && !crate::saver::resting_now() => Some(engine_devices(Some(b), b.kind).await),
        _ => None,
    };
    let mut users: Vec<(String, DeviceMapping)> = Vec::new();
    if let (Some(b), Some(e)) = (backend, &engine)
        && e.supported
        && let Ok(containers) = b.containers().await
    {
        let running: Vec<_> = containers.iter().filter(|c| c.state == ContainerState::Running).collect();
        let ids: Vec<String> = running.iter().map(|c| c.id.clone()).collect();
        for found in containers_devices(b, &ids).await.unwrap_or_default() {
            let name = running.iter().find(|c| c.id == found.id).map_or_else(|| found.id.clone(), |c| c.name.clone());
            users.extend(found.devices.into_iter().map(|m| (name.clone(), m)));
        }
    }
    let vm = engine.as_ref().map(|e| e.devices.as_slice()).unwrap_or_default();
    let devices: Vec<serde_json::Value> = view
        .devices
        .iter()
        .map(|d| {
            let nodes = nodes_of(d, vm);
            let mut used_by: Vec<&str> =
                users.iter().filter(|(_, m)| nodes.iter().any(|n| nodes::reaches(n, &m.host))).map(|(name, _)| name.as_str()).collect();
            used_by.dedup();
            json!({
                "name": d.name,
                "bus_id": d.bus_id,
                "ids": d.vid.as_ref().zip(d.pid.as_ref()).map(|(v, p)| format!("{v}:{p}")),
                "serial": d.serial,
                "kind": d.kind,
                "state": state_word(d.state),
                "forced": d.forced,
                "attaches_automatically": d.auto.is_some(),
                "paths": nodes.iter().map(|n| json!({ "path": n.path, "stable": n.by_id, "kind": n.kind })).collect::<Vec<_>>(),
                "used_by": used_by,
            })
        })
        .collect();
    json!({
        "platform": view.platform,
        "on": view.on,
        "unsupported": view.unsupported,
        "error": view.error,
        "usbipd": view.tool.as_ref().map(|t| json!({ "installed": t.installed, "version": t.version, "outdated": t.outdated, "minimum": t.minimum })),
        "engine": engine.as_ref().map(|e| json!({ "engine": e.engine, "supported": e.supported, "note": e.reason, "where": e.place })),
        "devices": devices,
    })
}
