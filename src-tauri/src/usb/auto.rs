//! Attach automatically: the devices you choose stay attached to WSL while Quayside runs, through
//! usbipd-win's own `attach --auto-attach`, which attaches a device again whenever it's plugged in
//! or WSL starts. Quayside starts one loop for each device when an engine in WSL becomes the one in
//! use, and ends them when the flag goes off or Quayside quits. The loops are usbipd-win's: Quayside
//! polls nothing. The choice is kept in `usb-devices.json`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio_util::sync::CancellationToken;

use super::{Device, DeviceState, usbipd};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
    persist,
};

pub const FILE: &str = "usb-devices.json";

/// What `usb-devices.json` holds.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// The devices to keep attached, in the order they were chosen.
    #[serde(default)]
    pub auto_attach: Vec<Remembered>,
}

/// A device to keep attached.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Remembered {
    /// usbipd-win's instance id: the same on any port for a device with a serial number.
    pub instance_id: String,
    /// The port it was in when it was chosen, which usbipd-win's loop watches.
    pub bus_id: String,
    #[serde(default)]
    pub name: String,
}

/// A device's loop, as the Devices page shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutoView {
    pub state: AutoState,
    /// What the loop said last, such as "Device 3-4 is available. Attempting to attach...".
    pub detail: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AutoState {
    /// usbipd-win's loop runs, and attaches the device whenever it's plugged in.
    On,
    /// No engine in WSL is in use yet; the loop starts with one.
    Waiting,
    /// The loop ended, as it does when WSL shuts down. It starts again with the engine.
    Stopped,
}

#[derive(Default)]
struct Status {
    alive: bool,
    last: Option<String>,
}

struct Loop {
    cancel: CancellationToken,
    status: Arc<Mutex<Status>>,
}

struct State {
    path: Option<PathBuf>,
    store: Store,
    loops: HashMap<String, Loop>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock_safe();
    let state = guard.get_or_insert_with(|| State { path: None, store: Store::default(), loops: HashMap::new() });
    f(state)
}

/// Reads the choice from the data folder.
pub fn init(data_dir: &Path) {
    let path = data_dir.join(FILE);
    let store = persist::load_json::<Store>(&path).unwrap_or_default();
    with(|state| {
        state.path = Some(path);
        state.store = store;
    });
}

pub fn remembered() -> Vec<Remembered> {
    with(|state| state.store.auto_attach.clone())
}

/// The devices in `devices` that are set to attach automatically.
pub fn chosen<'a>(devices: &'a [Device], remembered: &[Remembered]) -> Vec<&'a Device> {
    devices.iter().filter(|d| remembered.iter().any(|r| r.instance_id == d.id)).collect()
}

/// Turns attaching automatically on or off for a device, and saves the choice.
pub fn set(device: &Device, on: bool) -> EngineResult<()> {
    let (store, path) = with(|state| {
        let mut store = state.store.clone();
        store.auto_attach.retain(|r| r.instance_id != device.id);
        if on {
            let bus_id = device
                .bus_id
                .clone()
                .ok_or_else(|| EngineError::InvalidInput(format!("{} isn't plugged in, so it can't attach automatically yet.", device.name)))?;
            store.auto_attach.push(Remembered { instance_id: device.id.clone(), bus_id, name: device.name.chars().take(200).collect() });
        }
        Ok::<_, EngineError>((store, state.path.clone()))
    })?;
    if let Some(path) = &path {
        persist::write_json(path, &store).map_err(|e| EngineError::Io(format!("Quayside couldn't save which devices attach automatically: {e}")))?;
    }
    with(|state| state.store = store);
    if !on {
        stop(&device.id);
    }
    Ok(())
}

/// How a device's loop stands, when it's one to keep attached.
pub fn view_of(instance_id: &str) -> Option<AutoView> {
    with(|state| {
        state.store.auto_attach.iter().find(|r| r.instance_id == instance_id)?;
        Some(match state.loops.get(instance_id) {
            None => AutoView { state: AutoState::Waiting, detail: None },
            Some(l) => {
                let status = l.status.lock_safe();
                AutoView { state: if status.alive { AutoState::On } else { AutoState::Stopped }, detail: status.last.clone() }
            }
        })
    })
}

/// Starts a loop for each device to keep attached that has none running, through `distro`.
/// `devices` is usbipd-win's list now: a device that's plugged in elsewhere is followed to its
/// new port, and one that isn't plugged in is waited for (usbipd-win 4.4 and later).
pub fn start_all(exe: &Path, distro: Option<&str>, devices: &[Device]) {
    for remembered in remembered() {
        let running = with(|state| state.loops.get(&remembered.instance_id).is_some_and(|l| l.status.lock_safe().alive));
        if running {
            continue;
        }
        let now = devices.iter().find(|d| d.id == remembered.instance_id);
        if now.is_some_and(|d| d.state == DeviceState::NotShared) {
            // Unshared since: attaching would fail until it's shared again.
            continue;
        }
        let bus = now.and_then(|d| d.bus_id.clone()).unwrap_or(remembered.bus_id.clone());
        let Ok(bus) = usbipd::bus_id(&bus) else { continue };
        let plugged = now.is_some_and(|d| d.bus_id.is_some());
        start(exe, &remembered.instance_id, usbipd::auto_args(&bus, distro, !plugged));
    }
}

/// Starts one loop: usbipd-win's, hidden, ended when Quayside ends or the loop is stopped.
fn start(exe: &Path, id: &str, args: Vec<String>) {
    let status = Arc::new(Mutex::new(Status { alive: true, last: None }));
    let cancel = CancellationToken::new();
    let mut child = match cli::command(exe, &args).spawn() {
        Ok(child) => child,
        Err(e) => {
            *status.lock_safe() = Status { alive: false, last: Some(format!("usbipd-win didn't start: {e}")) };
            with(|state| state.loops.insert(id.to_string(), Loop { cancel, status }));
            return;
        }
    };
    cli::contain(&child);
    if let Some(out) = child.stdout.take() {
        tauri::async_runtime::spawn(follow(out, status.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tauri::async_runtime::spawn(follow(err, status.clone()));
    }
    let watched = status.clone();
    let stop = cancel.clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = child.wait() => {}
            () = stop.cancelled() => {
                let _ = child.kill().await;
            }
        }
        watched.lock_safe().alive = false;
    });
    if let Some(old) = with(|state| state.loops.insert(id.to_string(), Loop { cancel, status })) {
        old.cancel.cancel();
    }
}

/// Keeps the last line a loop printed, without its timestamp.
async fn follow(stream: impl AsyncRead + Unpin, status: Arc<Mutex<Status>>) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(line) = usbipd::loop_line(&line) {
            status.lock_safe().last = Some(line);
        }
    }
}

pub fn stop(id: &str) {
    if let Some(old) = with(|state| state.loops.remove(id)) {
        old.cancel.cancel();
    }
}

pub fn stop_all() {
    let loops: Vec<Loop> = with(|state| state.loops.drain().map(|(_, l)| l).collect());
    for l in loops {
        l.cancel.cancel();
    }
}
