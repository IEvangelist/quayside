//! A USB device plugged in or removed, as it happens, so the Devices page reads devices again at
//! once instead of at its next 30-second read. Nothing polls: on Windows the Configuration Manager
//! calls back for USB devices' interface class (`CM_Register_Notification`), and on Linux a
//! device's node appears or goes under `/dev/bus/usb`. The window hears `usb://changed` once a
//! burst of callbacks settles, while the `usb-devices` flag is on.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;

use crate::locks::LockExt;

/// What the window hears when what's plugged in changes.
pub const EVENT: &str = "usb://changed";
/// A device with several functions calls back more than once; the window hears once they settle.
const SETTLE: Duration = Duration::from_millis(300);

static CHANGED: Notify = Notify::const_new();
static WATCHING: Mutex<Option<os::Registration>> = Mutex::new(None);
static TELLING: OnceLock<()> = OnceLock::new();

/// Starts following device changes, unless it already is. Where the system can't say, the page's
/// 30-second read is all there is.
pub fn start(app: &AppHandle) {
    let mut watching = WATCHING.lock_safe();
    if watching.is_some() {
        return;
    }
    match os::register() {
        Ok(registration) => *watching = Some(registration),
        Err(e) => {
            crate::telemetry::warn("USB devices · changes", "device notifications", &e);
            return;
        }
    }
    drop(watching);
    if TELLING.set(()).is_ok() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                settled(&CHANGED, SETTLE).await;
                let _ = app.emit(EVENT, ());
            }
        });
    }
}

/// Stops following them, when the flag goes off.
pub fn stop() {
    WATCHING.lock_safe().take();
}

/// Waits for a change, then for `quiet` without another, so a burst counts once.
pub async fn settled(changed: &Notify, quiet: Duration) {
    changed.notified().await;
    while tokio::time::timeout(quiet, changed.notified()).await.is_ok() {}
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;

    use windows_sys::{
        Win32::Devices::DeviceAndDriverInstallation::{
            CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
            CM_NOTIFY_FILTER_0, CM_NOTIFY_FILTER_0_0, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification, CM_Unregister_Notification, CR_SUCCESS,
            HCMNOTIFICATION,
        },
        core::GUID,
    };

    /// `GUID_DEVINTERFACE_USB_DEVICE`: one interface for each USB device, hubs included.
    const USB_DEVICE: GUID = GUID::from_u128(0xa5dcbf10_6530_11d2_901f_00c04fb951ed);

    pub struct Registration(HCMNOTIFICATION);

    // SAFETY: the handle is an opaque token from the Configuration Manager, used only to unregister,
    // which it allows from any thread.
    unsafe impl Send for Registration {}

    impl Drop for Registration {
        fn drop(&mut self) {
            // SAFETY: the handle came from CM_Register_Notification and is unregistered only here,
            // once, never from inside the callback.
            unsafe { CM_Unregister_Notification(self.0) };
        }
    }

    unsafe extern "system" fn changed(_: HCMNOTIFICATION, _: *const c_void, action: CM_NOTIFY_ACTION, _: *const CM_NOTIFY_EVENT_DATA, _: u32) -> u32 {
        if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL {
            super::CHANGED.notify_one();
        }
        0
    }

    pub fn register() -> Result<Registration, String> {
        let filter = CM_NOTIFY_FILTER {
            cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            u: CM_NOTIFY_FILTER_0 { DeviceInterface: CM_NOTIFY_FILTER_0_0 { ClassGuid: USB_DEVICE } },
            ..Default::default()
        };
        let mut handle: HCMNOTIFICATION = std::ptr::null_mut();
        // SAFETY: `filter` is filled in and outlives the call, `changed` has the callback's signature
        // and touches only a static, and `handle` receives the registration.
        let status = unsafe { CM_Register_Notification(&filter, std::ptr::null(), Some(changed), &mut handle) };
        if status == CR_SUCCESS { Ok(Registration(handle)) } else { Err(format!("Windows didn't take the registration (CONFIGRET {status}).")) }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use notify::Watcher;

    pub struct Registration(#[allow(dead_code)] notify::RecommendedWatcher);

    pub fn register() -> Result<Registration, String> {
        let mut watcher = notify::recommended_watcher(|result: notify::Result<notify::Event>| {
            if result.is_ok_and(|event| matches!(event.kind, notify::EventKind::Create(_) | notify::EventKind::Remove(_))) {
                super::CHANGED.notify_one();
            }
        })
        .map_err(|e| e.to_string())?;
        watcher.watch(std::path::Path::new("/dev/bus/usb"), notify::RecursiveMode::Recursive).map_err(|e| e.to_string())?;
        Ok(Registration(watcher))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod os {
    pub struct Registration;

    pub fn register() -> Result<Registration, String> {
        Err("This computer's USB devices don't reach containers.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_burst_of_callbacks_is_one_change() {
        let changed = Notify::new();
        for _ in 0..5 {
            changed.notify_one();
        }
        let started = std::time::Instant::now();
        settled(&changed, Duration::from_millis(50)).await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(tokio::time::timeout(Duration::from_millis(100), changed.notified()).await.is_err(), "the burst left nothing behind");
        changed.notify_one();
        settled(&changed, Duration::from_millis(50)).await;
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_takes_the_registration() {
        // Linux CI runners may have no USB bus at all, and then nothing can be followed.
        if cfg!(target_os = "linux") && !std::path::Path::new("/dev/bus/usb").exists() {
            return;
        }
        let registration = os::register().expect("device change notifications");
        drop(registration);
    }
}
