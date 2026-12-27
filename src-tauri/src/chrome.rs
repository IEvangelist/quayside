//! Window chrome support for the custom title bar.

/// Opens the Windows 11 Snap Layouts flyout for this window, the way hovering a native maximize
/// button does. Custom title bars don't get the native flyout, so this sends Win+Z, which shows
/// it for the foreground window. It's skipped unless this window has focus, so the shortcut can
/// never act on another app.
#[crate::telemetry::command(main_thread)]
pub fn window_snap_layouts(window: tauri::WebviewWindow) {
    #[cfg(not(windows))]
    let _ = window;
    #[cfg(windows)]
    {
        if !window.is_focused().unwrap_or(false) {
            return;
        }
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_LWIN};
        const VK_Z: u16 = b'Z' as u16;
        let key = |vk: u16, flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        };
        let inputs = [key(VK_LWIN, 0), key(VK_Z, 0), key(VK_Z, KEYEVENTF_KEYUP), key(VK_LWIN, KEYEVENTF_KEYUP)];
        // SAFETY: `inputs` is a valid, initialized array that outlives the call.
        unsafe {
            SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        }
    }
}

/// Sets the scheme the webview prefers (`light`, `dark`, or anything else for Windows' setting),
/// so pages Quayside frames, like extensions, match the theme chosen in Quayside.
#[crate::telemetry::command(main_thread)]
pub fn window_color_scheme(window: tauri::WebviewWindow, scheme: String) {
    #[cfg(not(windows))]
    let _ = (window, scheme);
    #[cfg(windows)]
    {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT, ICoreWebView2_13,
        };
        use windows_core::Interface;
        let value = match scheme.as_str() {
            "light" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
            "dark" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
            _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
        };
        let _ = window.with_webview(move |webview| {
            // SAFETY: the controller is alive for this callback, which runs on the webview's thread.
            unsafe {
                if let Ok(profile) = webview.controller().CoreWebView2().and_then(|core| core.cast::<ICoreWebView2_13>()).and_then(|core| core.Profile()) {
                    let _ = profile.SetPreferredColorScheme(value);
                }
            }
        });
    }
}
