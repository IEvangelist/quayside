//! Links that open Quayside on a page, such as `quayside://open/extensions?tab=marketplace` from
//! the docs site (docs/website.md, "App links").
//!
//! Any web page can fire one of these links, so they only ever pick a page: the page has to be one
//! of [`PAGES`], and the query can only choose a tab, a Settings section or a registry. Nothing a
//! link carries starts work or changes anything.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::locks::LockExt;

/// Which program opens quayside:// links on Linux desktops.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod xdg;

/// A link arrived; the UI asks [`link_take`] for its page.
pub const EVENT_LINK: &str = "quayside://link";
const PREFIX: &str = "quayside://open/";
/// The pages a link can open, as in the UI's routes (src/App.tsx).
pub(crate) const PAGES: &[&str] = &[
    "containers",
    "images",
    "apps",
    "kubernetes",
    "deploy",
    "extensions",
    "ai",
    "explore",
    "builds",
    "volumes",
    "networks",
    "ports",
    "devices",
    "pods",
    "storage",
    "machines",
    "sandboxes",
    "models",
    "tests",
    "move",
    "engines",
    "security",
    "settings",
    "diagnostics",
    "compatibility",
];
/// What the query may set, once: a page's tab, a Settings section, the Explore registry.
const KEYS: &[&str] = &["tab", "section", "registry"];

/// The page the last link asked for, until the UI takes it.
#[derive(Default)]
pub struct Links(Mutex<Option<String>>);

/// The UI route for a link, such as `/extensions?tab=marketplace`, or `None` when it isn't one.
pub fn route(url: &str) -> Option<String> {
    if url.len() > 200 || url.contains('#') {
        return None;
    }
    let rest = url.strip_prefix(PREFIX)?;
    let (page, query) = rest.split_once('?').unwrap_or((rest, ""));
    let page = page.strip_suffix('/').unwrap_or(page);
    if !PAGES.contains(&page) {
        return None;
    }
    let mut seen = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=')?;
        let valid = (1..=40).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !KEYS.contains(&key) || !valid || !seen.is_empty() {
            return None;
        }
        seen.push(key);
    }
    Some(if query.is_empty() { format!("/{page}") } else { format!("/{page}?{query}") })
}

/// Opens Quayside on the first link that names a page; anything else is ignored.
pub fn open<R: Runtime>(app: &AppHandle<R>, urls: &[String]) {
    let Some(route) = urls.iter().find_map(|u| route(u)) else { return };
    show(app, route);
}

/// Opens Quayside on a route that's already been checked: a link's page, or one item on a page
/// that `quayside open` asked for. The UI takes it once its window is ready, so it also works
/// when the window has only just started.
pub fn show<R: Runtime>(app: &AppHandle<R>, route: String) {
    if let Some(links) = app.try_state::<Links>() {
        *links.0.lock_safe() = Some(route);
    }
    crate::tray::show_main(app);
    let _ = app.emit(EVENT_LINK, ());
}

pub fn setup(app: &tauri::App) {
    use tauri_plugin_deep_link::DeepLinkExt;
    app.manage(Links::default());
    // The installer registers the scheme, but a development build and a copy installed before links
    // existed have none, so the browser has nothing to open. Each start makes this copy the handler
    // when it isn't, under HKCU: no administrator rights needed. The Store's package declares the
    // scheme in its manifest, and its folder changes with each update, so it never registers one.
    #[cfg(windows)]
    if !crate::msix::active()
        && !app.deep_link().is_registered("quayside").unwrap_or(false)
        && !handled_here("quayside")
        && let Err(e) = app.deep_link().register_all()
    {
        crate::telemetry::warn("register links", "quayside://", &e.to_string());
    }
    // On Linux a package's desktop file declares the scheme and a Flatpak's is exported to the
    // host, so only an AppImage or a development build registers itself, and a package clears away
    // what earlier versions registered. Both run xdg tools or rewrite files, so they wait on a
    // thread of their own rather than hold up the first window.
    #[cfg(target_os = "linux")]
    if !crate::flatpak::active() {
        let handle = app.handle().clone();
        std::thread::spawn(move || linux_links(&handle));
    }
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |event| open(&handle, &event.urls().iter().map(|u| u.to_string()).collect::<Vec<_>>()));
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        open(app.handle(), &urls.iter().map(|u| u.to_string()).collect::<Vec<_>>());
    }
}

/// A .deb or .rpm removes the handler earlier versions registered for it (xdg.rs); an AppImage or a
/// development build makes itself the handler when nothing is.
#[cfg(target_os = "linux")]
fn linux_links<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_deep_link::DeepLinkExt;
    let Ok(exe) = std::env::current_exe() else { return };
    if xdg::packaged(&exe, std::env::var_os("APPIMAGE").as_deref()) {
        let Some((applications, lists)) = xdg::places(std::env::var_os("HOME"), std::env::var_os("XDG_DATA_HOME"), std::env::var_os("XDG_CONFIG_HOME")) else {
            return;
        };
        match xdg::remove_old_handler(&applications, &lists, &exe) {
            Ok(removed) if !removed.is_empty() => {
                let changed: Vec<String> = removed.handler.iter().chain(&removed.lists).map(|p| p.display().to_string()).collect();
                let message = format!("Removed the quayside:// handler an earlier version registered: {}", changed.join(", "));
                crate::telemetry::event(crate::telemetry::Level::Info, "links.handler_removed", message, &[]);
            }
            Ok(_) => {}
            Err(e) => crate::telemetry::warn("remove the old link handler", applications.display(), &e.to_string()),
        }
    } else if !app.deep_link().is_registered("quayside").unwrap_or(false)
        && let Err(e) = app.deep_link().register_all()
    {
        crate::telemetry::warn("register links", "quayside://", &e.to_string());
    }
}

/// Whether Windows already opens `scheme` links with this copy. The deep-link plugin compares the
/// registered command with this copy's path as text, but the MSI writes the path's short 8.3 form
/// (`C:\PROGRA~1\...`). A copy the MSI installed then registered itself again under HKCU, where
/// the MSI's uninstall never looks, and links went to a program that was gone.
#[cfg(windows)]
fn handled_here(scheme: &str) -> bool {
    let command = windows_registry::CLASSES_ROOT.open(format!(r"{scheme}\shell\open\command")).and_then(|key| key.get_string(""));
    match (command, std::env::current_exe()) {
        (Ok(command), Ok(exe)) => starts(&command, &exe),
        _ => false,
    }
}

/// Whether `command`, an open command such as `"C:\Program Files\Quayside\quayside.exe" "%1"`,
/// starts `exe`. The two are compared as files, so a short path matches its long form.
#[cfg(windows)]
fn starts(command: &str, exe: &std::path::Path) -> bool {
    let program = command.trim().strip_prefix('"').and_then(|quoted| quoted.split('"').next());
    match (program.map(std::fs::canonicalize), std::fs::canonicalize(exe)) {
        (Some(Ok(registered)), Ok(this)) => registered == this,
        _ => false,
    }
}

/// The page a link asked for, once: a reload doesn't open it again.
#[crate::telemetry::command]
pub fn link_take(links: tauri::State<'_, Links>) -> Option<String> {
    links.0.lock_safe().take()
}

#[cfg(test)]
mod tests {
    use super::route;

    #[test]
    fn links_open_known_pages_with_a_tab_or_section() {
        assert_eq!(route("quayside://open/extensions?tab=marketplace").as_deref(), Some("/extensions?tab=marketplace"));
        assert_eq!(route("quayside://open/settings?section=docker-api").as_deref(), Some("/settings?section=docker-api"));
        assert_eq!(route("quayside://open/containers").as_deref(), Some("/containers"));
        assert_eq!(route("quayside://open/containers/").as_deref(), Some("/containers"));
        assert_eq!(route("quayside://open/ports").as_deref(), Some("/ports"));
        assert_eq!(route("quayside://open/ports?check=1"), None, "a link only navigates, so it can't open Check a Port");
        assert_eq!(route("quayside://open/models").as_deref(), Some("/models"));
        assert_eq!(route("quayside://open/models?pull=1"), None, "nor start a pull");
    }

    #[test]
    fn links_refuse_anything_else() {
        for url in [
            "quayside://containers",
            "quayside://open/",
            "quayside://open/nowhere",
            "quayside://open/containers/abc",
            "quayside://open/../settings",
            "quayside://open/settings?section=",
            "quayside://open/settings?section=Docker",
            "quayside://open/settings?section=a%2Fb",
            "quayside://open/settings?run=1",
            "quayside://open/settings?tab=a&tab=b",
            "quayside://open/settings#top",
            "https://open/settings",
        ] {
            assert_eq!(route(url), None, "{url}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_registered_program_matches_this_copy_however_its_path_is_spelled() {
        let dir = std::env::temp_dir().join(format!("quayside-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("quayside.exe");
        std::fs::write(&exe, b"").unwrap();
        let command = |path: &str| format!(r#""{path}" "%1""#);
        // The long form of a temp folder that Windows hands out short, as on GitHub's runners.
        let canonical = std::fs::canonicalize(&exe).unwrap();
        let long = canonical.to_string_lossy();
        let long = long.trim_start_matches(r"\\?\");
        let spelled = exe.to_string_lossy();
        assert!(super::starts(&command(&spelled), &exe));
        assert!(super::starts(&command(long), &exe), "{long} against {spelled}");
        assert!(super::starts(&command(&spelled.to_uppercase()), &exe));
        assert!(!super::starts(&command(&dir.join("other.exe").to_string_lossy()), &exe));
        assert!(!super::starts("", &exe));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
