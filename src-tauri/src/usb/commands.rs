//! The Devices page's and the Run dialog's commands. Each checks the `usb-devices` flag first, and
//! each change is recorded as an outcome for Diagnostics and the change timeline.

use std::{path::Path, time::Duration};

use tauri::{State, ipc::Channel};

use super::{
    ContainerDevices, Device, DeviceState, EngineDevices, Platform, UsbView, active_backend, attach_distro, auto, check_on, devices_of, read, tool, usbipd,
};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
    telemetry::TimedSend,
};

/// How long installing may take: winget's download and Windows' prompt included.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// The installer is 4.5 MB; anything far larger isn't it.
const MAX_INSTALLER: u64 = 64 << 20;

fn windows_only() -> EngineResult<()> {
    if Platform::HERE == Platform::Windows { Ok(()) } else { Err(EngineError::Unsupported("Only Windows shares USB devices through usbipd-win.".into())) }
}

fn bus_attr(bus: &str) -> [(&'static str, String); 1] {
    [("quayside.usb.bus", bus.chars().take(8).collect())]
}

/// This computer's USB devices, and what sharing them takes. With the flag off it reads nothing.
#[crate::telemetry::command]
pub async fn usb_devices() -> UsbView {
    read().await
}

/// The devices an engine's containers can have, read where they run.
#[crate::telemetry::command]
pub async fn usb_engine(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<EngineDevices> {
    check_on()?;
    let backend = state.backend_for(engine).ok();
    Ok(super::engine_devices(backend.as_ref(), engine).await)
}

/// Which of these containers have devices, and which.
#[crate::telemetry::command]
pub async fn containers_devices(state: State<'_, AppState>, engine: EngineKind, ids: Vec<String>) -> EngineResult<Vec<ContainerDevices>> {
    check_on()?;
    if ids.len() > 2000 {
        return Err(EngineError::InvalidInput("Ask about fewer containers at a time.".into()));
    }
    super::containers_devices(&state.backend_for(engine)?, &ids).await
}

/// Shares a device with WSL (`usbipd bind`). Windows asks for administrator rights first.
#[crate::telemetry::command]
pub async fn usb_share(bus_id: String, force: bool) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let result = super::share(&bus_id, force).await;
    let what = if force { "Share the USB device with force" } else { "Share the USB device" };
    crate::telemetry::outcome("usb.shared", format_args!("{what} at {}", bus_id.chars().take(8).collect::<String>()), &bus_attr(&bus_id), &result);
    result?;
    Ok(read().await)
}

/// Stops sharing a device (`usbipd unbind`), which detaches it first: one that's plugged in by its
/// bus id, one that isn't by its GUID. Windows asks for administrator rights.
#[crate::telemetry::command]
pub async fn usb_unshare(bus_id: Option<String>, guid: Option<String>) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let result = super::unshare(bus_id.as_deref(), guid.as_deref()).await;
    let which = bus_id.as_deref().or(guid.as_deref()).unwrap_or_default();
    crate::telemetry::outcome(
        "usb.unshared",
        format_args!("Stop sharing the USB device at {}", which.chars().take(8).collect::<String>()),
        &bus_attr(which),
        &result,
    );
    result?;
    Ok(read().await)
}

/// Attaches a shared device to WSL, through the engine's distro.
#[crate::telemetry::command]
pub async fn usb_attach(state: State<'_, AppState>, engine: Option<EngineKind>, bus_id: String) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let backend = active_backend(&state, engine);
    let result = super::attach(backend.as_ref(), &bus_id).await;
    crate::telemetry::outcome(
        "usb.attached",
        format_args!("Attach the USB device at {} to WSL", bus_id.chars().take(8).collect::<String>()),
        &bus_attr(&bus_id),
        &result,
    );
    result?;
    Ok(read().await)
}

#[crate::telemetry::command]
pub async fn usb_detach(bus_id: String) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let result = super::detach(&bus_id).await;
    crate::telemetry::outcome(
        "usb.detached",
        format_args!("Detach the USB device at {} from WSL", bus_id.chars().take(8).collect::<String>()),
        &bus_attr(&bus_id),
        &result,
    );
    result?;
    Ok(read().await)
}

/// Keeps a shared device attached to WSL while Quayside runs, or stops.
#[crate::telemetry::command]
pub async fn usb_auto_attach(state: State<'_, AppState>, engine: Option<EngineKind>, id: String, on: bool) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let exe = tool()?;
    let devices = devices_of(&exe).await?;
    let device: &Device =
        devices.iter().find(|d| d.id == id).ok_or_else(|| EngineError::InvalidInput("That device isn't in usbipd-win's list anymore.".into()))?;
    if on && device.state == DeviceState::NotShared {
        return Err(EngineError::InvalidInput(format!("Share {} first. Windows asks for administrator rights once.", device.name)));
    }
    let result = auto::set(device, on);
    let what = if on { "Attach a USB device automatically" } else { "Stop attaching a USB device automatically" };
    crate::telemetry::outcome("usb.auto", what, &[], &result);
    result?;
    if on && let Some(backend) = active_backend(&state, engine).filter(|b| matches!(b.kind, EngineKind::Docker | EngineKind::Podman) && b.remote().is_none()) {
        let distro = attach_distro(Some(&backend)).await;
        auto::start_all(&exe, distro.as_deref(), &devices);
    }
    Ok(read().await)
}

/// Installs usbipd-win: with winget when it's here, otherwise the pinned release from GitHub,
/// checked against its SHA-256. Windows asks for administrator rights either way.
#[crate::telemetry::command]
pub async fn usb_install(state: State<'_, AppState>, method: String, job_id: String, on_output: Channel<String>) -> EngineResult<UsbView> {
    check_on()?;
    windows_only()?;
    let winget = match method.as_str() {
        "winget" => true,
        "msi" => false,
        _ => return Err(EngineError::InvalidInput("Install with winget or the installer.".into())),
    };
    let token = state.start_job(&job_id)?;
    let log = |line: &str| drop(on_output.send(line.to_string()));
    let work = async { if winget { install_winget(&log).await } else { install_msi(&log).await } };
    let result = tokio::select! {
        r = tokio::time::timeout(INSTALL_TIMEOUT, work) => r.unwrap_or_else(|_| Err(EngineError::Command {
            message: format!("Installing usbipd-win took longer than {} minutes, so Quayside stopped waiting.", INSTALL_TIMEOUT.as_secs() / 60),
            detail: None,
        })),
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    let how = if winget { "winget" } else { "its installer" };
    crate::telemetry::outcome("usb.installed", format_args!("Install usbipd-win with {how}"), &[], &result);
    result?;
    Ok(read().await)
}

/// winget's output, one line at a time: its progress bars redraw with `\r`, so only lines with
/// words in them are kept, once.
pub fn winget_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.split(['\r', '\n']) {
        let line: String = line.chars().filter(|c| !c.is_control() && !matches!(c, '█' | '▒' | '░' | '▓')).collect();
        let line = line.trim().trim_matches(['-', '\\', '|', '/']).trim();
        // `2.00 MB / 4.29 MB` is a progress bar's count.
        let progress = line.contains(" / ") && line.ends_with('B');
        if progress || line.chars().filter(char::is_ascii_alphabetic).count() < 3 || lines.last().is_some_and(|l| l == line) {
            continue;
        }
        lines.push(line.to_string());
    }
    lines
}

async fn install_winget(log: &(dyn Fn(&str) + Sync)) -> EngineResult<()> {
    let winget = usbipd::winget().ok_or_else(|| EngineError::Unsupported("winget isn't installed. Install usbipd-win with its installer instead.".into()))?;
    log(&format!("Running winget {}", usbipd::winget_args().join(" ")));
    log("Windows asks for administrator rights before usbipd-win installs.");
    let output = cli::finish(cli::command(&winget, &usbipd::winget_args()).spawn()?, INSTALL_TIMEOUT, None).await?;
    let text = String::from_utf8_lossy(&output.stdout);
    let lines = winget_lines(&text);
    for line in &lines {
        log(line);
    }
    if output.status.success() || usbipd::find().is_some() {
        return Ok(());
    }
    let code = output.status.code().unwrap_or(-1);
    // winget's own code for a declined prompt or a cancelled install.
    if code == 1223 || code == 1602 || lines.iter().any(|l| l.contains("cancelled by the user")) {
        return Err(EngineError::Cancelled);
    }
    Err(EngineError::Command {
        message: "winget didn't install usbipd-win.".into(),
        detail: Some(lines.last().cloned().unwrap_or_else(|| format!("winget exited with {code}."))),
    })
}

async fn install_msi(log: &(dyn Fn(&str) + Sync)) -> EngineResult<()> {
    let msi = usbipd::msi();
    let file = msi.url.rsplit('/').next().unwrap_or("usbipd-win.msi");
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Quayside couldn't download usbipd-win.".into(), detail: Some(e.to_string()) };
    log(&format!("Downloading usbipd-win {} ({:.1} MB) from GitHub…", usbipd::PINNED, msi.bytes as f64 / 1_000_000.0));
    let response = crate::security::http()?.get(msi.url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last = 0;
    let bytes = crate::http::read_capped_with(response, MAX_INSTALLER, |received, total| {
        let tenth = received * 10 / total.filter(|t| *t > 0).unwrap_or(msi.bytes).max(1);
        if tenth > last {
            last = tenth;
            log(&format!("Downloaded {}%", (tenth * 10).min(100)));
        }
    })
    .await
    .map_err(|e| net(&e))?;
    let expected = msi.sha256;
    let bytes = tokio::task::spawn_blocking(move || {
        let actual = crate::security::sha256_hex(&bytes);
        if actual == expected {
            Ok(bytes)
        } else {
            Err(EngineError::Command {
                message: "The download of usbipd-win didn't match its checksum, so Quayside discarded it.".into(),
                detail: Some(format!("expected {expected}, got {actual}")),
            })
        }
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    log("The download matches its SHA-256 from the release.");
    let dir = std::env::temp_dir().join(format!("quayside-usbipd-{}", usbipd::PINNED));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file);
    std::fs::write(&path, &bytes)?;
    log("Windows asks for administrator rights before usbipd-win installs.");
    let result = run_msiexec(&path).await;
    let _ = std::fs::remove_dir_all(&dir);
    match result? {
        RESTART => log("Installed. Windows needs a restart before usbipd-win can share devices."),
        _ => log("Installed."),
    }
    Ok(())
}

/// Windows Installer: installed, or installed and needing a restart.
const RESTART: i32 = 3010;

async fn run_msiexec(path: &Path) -> EngineResult<i32> {
    let output = cli::finish(cli::command(Path::new("msiexec.exe"), &usbipd::msiexec_args(path)).spawn()?, INSTALL_TIMEOUT, None).await?;
    match output.status.code() {
        Some(0) => Ok(0),
        Some(RESTART | 1641) => Ok(RESTART),
        Some(1223 | 1602) => Err(EngineError::Cancelled),
        code => Err(EngineError::Command {
            message: "Windows Installer didn't install usbipd-win.".into(),
            detail: code.map(|c| format!("msiexec exited with {c}.")),
        }),
    }
}
