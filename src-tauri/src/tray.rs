//! The notification-area (tray) icon: engine status at a glance, quick actions, and somewhere for
//! Quayside to live when its window is closed.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use tauri::{
    AppHandle, Emitter, Manager, Runtime, WindowEvent, Wry,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::locks::LockExt;

/// The flag autostart launches Quayside with, so it opens to the tray instead of a window.
pub const MINIMIZED_FLAG: &str = "--minimized";
const TRAY_ID: &str = "quayside";
pub const EVENT_TRAY: &str = "quayside://tray";
/// The main window was hidden to the tray, minimized, or shown again, so the UI can stop polling.
pub const EVENT_WINDOW: &str = "quayside://window";

#[derive(Default)]
pub struct Tray {
    close_to_tray: AtomicBool,
    minimized: AtomicBool,
    status: Mutex<Option<MenuItem<Wry>>>,
}

pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit(EVENT_WINDOW, "shown");
    }
}

pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    app.manage(Tray { close_to_tray: AtomicBool::new(true), ..Default::default() });

    let status = MenuItem::with_id(app, "status", "Connecting to the engine…", false, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "open", "Open Quayside", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &status,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "containers", "Containers", true, None::<&str>)?,
            &MenuItem::with_id(app, "images", "Images", true, None::<&str>)?,
            &MenuItem::with_id(app, "pull", "Pull an Image…", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", "Quit Quayside", true, None::<&str>)?,
        ],
    )?;
    *app.state::<Tray>().status.lock_safe() = Some(status);

    // A menu bar extra opens its menu on click, as macOS expects; elsewhere a click opens Quayside.
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Quayside")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            match id {
                "quit" => app.exit(0),
                "open" => show_main(app),
                _ => {
                    show_main(app);
                    let _ = app.emit(EVENT_TRAY, id);
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event
                && !cfg!(target_os = "macos")
            {
                show_main(tray.app_handle());
            }
        });
    // The menu bar wants a template image: macOS tints it for light, dark and highlighted bars.
    #[cfg(target_os = "macos")]
    {
        builder = builder.icon_templated(tauri::include_image!("icons/tray-template.png"));
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;

    if launched_minimized(crate::telemetry::Caller::default())
        && let Some(window) = app.get_webview_window("main")
    {
        let _ = window.hide();
    }
    Ok(())
}

/// Closing the window hides it to the tray when the user wants Quayside to keep running.
pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    match event {
        WindowEvent::CloseRequested { api, .. } if window.app_handle().state::<Tray>().close_to_tray.load(Ordering::Relaxed) => {
            api.prevent_close();
            let _ = window.hide();
            let _ = window.emit(EVENT_TRAY, "hidden");
            let _ = window.emit(EVENT_WINDOW, "hidden");
        }
        WindowEvent::Resized(_) => {
            let minimized = window.is_minimized().unwrap_or(false);
            let state = window.app_handle().state::<Tray>();
            if state.minimized.swap(minimized, Ordering::Relaxed) != minimized {
                let _ = window.emit(EVENT_WINDOW, if minimized { "minimized" } else { "shown" });
            }
        }
        _ => {}
    }
}

/// Mirrors the engine's state in the tray's tooltip and menu.
pub fn set_status<R: Runtime>(app: &AppHandle<R>, text: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(format!("Quayside · {text}")));
    }
    if let Some(state) = app.try_state::<Tray>() && let Some(item) = state.status.lock_safe().as_ref() {
        let _ = item.set_text(text);
    }
}

#[crate::telemetry::command]
pub fn tray_set_close_to_tray(tray: tauri::State<'_, Tray>, enabled: bool) {
    tray.close_to_tray.store(enabled, Ordering::Relaxed);
}

#[crate::telemetry::command]
pub fn tray_set_status(app: AppHandle, text: String) {
    set_status(&app, &text);
}

/// Whether this launch came from signing in, so the UI can stay quiet. The Store's package can't
/// pass `--minimized` from its startup task, so it asks how it was started.
#[crate::telemetry::command]
pub fn launched_minimized() -> bool {
    std::env::args().any(|a| a == MINIMIZED_FLAG) || crate::msix::started_at_sign_in()
}
