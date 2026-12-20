//! Window chrome support for the custom title bar.

/// Opens the Windows 11 Snap Layouts flyout for this window, the way hovering a native maximize
/// button does. Custom title bars don't get the native flyout, so this sends Win+Z, which shows
/// it for the foreground window. It's skipped unless this window has focus, so the shortcut can
/// never act on another app.
#[tauri::command]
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
