//! Release builds abort on panic, which would make Quayside vanish without a word.
//! This hook explains what happened first.

pub fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        if cfg!(debug_assertions) {
            return;
        }
        let payload = info.payload();
        let detail = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("Unknown error");
        show(&message(detail));
    }));
}

fn message(detail: &str) -> String {
    let hint = if detail.contains("0x8007139F") {
        "Another copy of Quayside is using its data folder. Close it (check the tray), then open Quayside again."
    } else {
        "Please report this at https://github.com/IEvangelist/quayside/issues and include the details below."
    };
    format!("Quayside couldn't keep running.\n\n{hint}\n\nDetails: {detail}")
}

#[cfg(windows)]
fn show(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide("Quayside"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn show(_text: &str) {}

#[cfg(test)]
mod tests {
    use super::message;

    #[test]
    fn webview_profile_conflict_explains_the_fix() {
        let text = message("failed to create webview: WebView2 error: HRESULT(0x8007139F)");
        assert!(text.contains("Another copy of Quayside"));
        assert!(text.contains("0x8007139F"));
    }
}
