//! Links that open Quayside on a page, such as `quayside://open/extensions?tab=marketplace` from
//! the docs site (docs/website.md, "App links").
//!
//! Any web page can fire one of these links, so they only ever pick a page: the page has to be one
//! of [`PAGES`], and the query can only choose a tab, a Settings section or a registry. Nothing a
//! link carries starts work or changes anything.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::locks::LockExt;

/// A link arrived; the UI asks [`link_take`] for its page.
pub const EVENT_LINK: &str = "quayside://link";
const PREFIX: &str = "quayside://open/";
/// The pages a link can open, as in the UI's routes (src/App.tsx).
const PAGES: &[&str] = &[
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
    "storage",
    "sandboxes",
    "move",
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
    if let Some(links) = app.try_state::<Links>() {
        *links.0.lock_safe() = Some(route);
    }
    crate::tray::show_main(app);
    let _ = app.emit(EVENT_LINK, ());
}

pub fn setup(app: &tauri::App) {
    use tauri_plugin_deep_link::DeepLinkExt;
    app.manage(Links::default());
    // The installer registers the scheme, but a development build, a copy installed before links
    // existed and an AppImage have none, so the browser has nothing to open. Each start makes this
    // copy the handler when it isn't (on Windows, under HKCU: no administrator rights needed). A
    // Flatpak's desktop file registers it on the host; from inside the sandbox there's nothing to do.
    #[cfg(any(windows, target_os = "linux"))]
    if !crate::flatpak::active()
        && !app.deep_link().is_registered("quayside").unwrap_or(false)
        && let Err(e) = app.deep_link().register_all()
    {
        crate::telemetry::warn("register links", "quayside://", &e.to_string());
    }
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |event| open(&handle, &event.urls().iter().map(|u| u.to_string()).collect::<Vec<_>>()));
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        open(app.handle(), &urls.iter().map(|u| u.to_string()).collect::<Vec<_>>());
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
}
