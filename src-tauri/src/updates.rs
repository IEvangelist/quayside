//! Self-update: check a release channel for a newer signed build, download it with progress, and
//! install it. Every update is verified against the public key in tauri.conf.json, so whatever
//! the endpoint serves, only a build signed with Quayside's private key can install.

use crate::telemetry::TimedSend;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, State, ipc::Channel};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    state::AppState,
};

const REPO: &str = "https://github.com/IEvangelist/quayside/releases";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Stable,
    Preview,
}

/// Where a channel's manifest lives. Stable reads the latest release; preview reads a release the
/// workflow keeps pointed at the newest build of any kind. `QUAYSIDE_UPDATE_ENDPOINT` replaces
/// both, for testing against a local server.
pub fn endpoint(channel: UpdateChannel, override_url: Option<&str>) -> String {
    if let Some(url) = override_url.filter(|u| !u.trim().is_empty()) {
        return url.trim().to_string();
    }
    match channel {
        UpdateChannel::Stable => format!("{REPO}/latest/download/latest.json"),
        UpdateChannel::Preview => format!("{REPO}/download/channel-preview/latest.json"),
    }
}

#[derive(Default)]
pub struct Updates {
    pending: Mutex<Option<Update>>,
    downloaded: Mutex<Option<(String, Vec<u8>)>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    /// When the release was published, in milliseconds since the epoch.
    pub date_ms: Option<i64>,
    pub notes: Option<String>,
    /// Already downloaded and waiting for a restart.
    pub downloaded: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// How this copy of Quayside was installed, which decides what updates it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum InstallKind {
    /// Quayside's installer, app, AppImage or package, which Quayside updates itself.
    Installer,
    /// A Flatpak bundle from a release, which the next release's bundle replaces.
    FlatpakBundle,
    /// A Flatpak from a remote such as Flathub, which Flatpak updates.
    Flatpak,
    /// A Scoop install, which Scoop updates.
    Scoop,
    /// The Microsoft Store's MSIX package, which the Store updates.
    Store,
}

/// Who updates this copy, for the Updates settings and the update dialog.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSource {
    pub kind: InstallKind,
    /// Whether Quayside downloads and installs its own updates.
    pub self_updates: bool,
    /// The Flatpak's ID, for `flatpak update`.
    pub app_id: Option<String>,
    /// The Flatpak's architecture as release files name it, to pick a bundle to download.
    pub arch: Option<String>,
}

/// Worked out once: how Quayside was installed doesn't change while it runs.
pub fn source() -> &'static UpdateSource {
    static SOURCE: std::sync::OnceLock<UpdateSource> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| {
        let flatpak = crate::flatpak::info();
        let kind = kind_of(std::env::current_exe().ok().as_deref(), flatpak.map(|_| crate::flatpak::from_bundle()), crate::msix::active(), &scoop_roots());
        UpdateSource {
            kind,
            self_updates: kind == InstallKind::Installer,
            app_id: flatpak.map(|f| f.app_id.clone()),
            arch: flatpak.and_then(|f| f.arch.clone()),
        }
    })
}

/// `flatpak_bundle` is `Some` inside a Flatpak, saying whether it came from a bundle file.
fn kind_of(exe: Option<&std::path::Path>, flatpak_bundle: Option<bool>, msix: bool, scoop_roots: &[String]) -> InstallKind {
    match flatpak_bundle {
        Some(true) => return InstallKind::FlatpakBundle,
        Some(false) => return InstallKind::Flatpak,
        None => {}
    }
    if msix {
        return InstallKind::Store;
    }
    // Scoop keeps each app under <root>\apps\<name>\<version>, with `current` pointing at the newest.
    let exe = exe.map(|p| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase()).unwrap_or_default();
    if scoop_roots.iter().any(|root| exe.starts_with(&format!("{}\\apps\\quayside\\", root.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()))) {
        return InstallKind::Scoop;
    }
    InstallKind::Installer
}

/// Where Scoop installs apps for this user and for the whole PC.
fn scoop_roots() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let user = var("SCOOP").or_else(|| var("USERPROFILE").map(|home| format!("{home}\\scoop")));
    let global = var("SCOOP_GLOBAL").or_else(|| var("ProgramData").map(|data| format!("{data}\\scoop")));
    user.into_iter().chain(global).collect()
}

/// Refuses to download or install when something else updates this copy.
fn self_updating() -> EngineResult<()> {
    let source = source();
    let reason = match source.kind {
        InstallKind::Installer => return Ok(()),
        InstallKind::FlatpakBundle => "This copy of Quayside is a Flatpak bundle. Install the new release's bundle to update it.".to_string(),
        InstallKind::Flatpak => {
            format!("Flatpak updates this copy of Quayside. Run flatpak update {}.", source.app_id.as_deref().unwrap_or("io.github.ievangelist.Quayside"))
        }
        InstallKind::Scoop => "Scoop updates this copy of Quayside. Run scoop update quayside.".to_string(),
        InstallKind::Store => "The Microsoft Store updates this copy of Quayside.".to_string(),
    };
    Err(EngineError::Unsupported(reason))
}

/// How this copy was installed and whether Quayside updates it itself.
#[crate::telemetry::command]
pub fn update_source() -> UpdateSource {
    source().clone()
}

fn failed(what: &str, e: impl std::fmt::Display) -> EngineError {
    let detail = e.to_string();
    // A missing manifest means nothing has been published on this channel yet.
    let message = if detail.contains("404") || detail.to_ascii_lowercase().contains("not found") {
        "There's no release on this channel yet.".to_string()
    } else if detail.to_ascii_lowercase().contains("signature") {
        "The update's signature didn't match Quayside's key, so it was discarded.".to_string()
    } else {
        format!("Couldn't {what}.")
    };
    EngineError::Command { message, detail: Some(detail) }
}

/// Why a manifest couldn't be used, found by fetching it directly.
enum Unreachable {
    /// Nothing has been released on this channel yet, which isn't a failure.
    NothingPublished,
    Status(u16),
    Offline(String),
    BadManifest,
}

async fn explain(address: &str) -> Unreachable {
    let client = match crate::http::client(crate::http::Purpose::Api(std::time::Duration::from_secs(15))) {
        Ok(c) => c,
        Err(e) => return Unreachable::Offline(e.to_string()),
    };
    match client.get(address).send_timed().await {
        Ok(r) => classify(r.status().as_u16()),
        Err(e) => Unreachable::Offline(e.to_string()),
    }
}

fn classify(status: u16) -> Unreachable {
    match status {
        404 => Unreachable::NothingPublished,
        200..=299 => Unreachable::BadManifest,
        other => Unreachable::Status(other),
    }
}

fn info(update: &Update, downloaded: bool) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        date_ms: update.date.map(|d| d.unix_timestamp() * 1000),
        notes: update.body.clone().filter(|b| !b.trim().is_empty()),
        downloaded,
    }
}

/// Asks the channel for a newer version; `None` means Quayside is up to date.
#[crate::telemetry::command]
pub async fn update_check(app: AppHandle, updates: State<'_, Updates>, channel: UpdateChannel) -> EngineResult<Option<UpdateInfo>> {
    let address = endpoint(channel, std::env::var("QUAYSIDE_UPDATE_ENDPOINT").ok().as_deref());
    let url = address.parse().map_err(|e| failed("read the update address", e))?;
    // The updater builds its own client for the check and the download; it gets the same proxy,
    // proxy sign-in and added certificates as every other connection.
    let updater = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(|e| failed("set up the updater", e))?
        .configure_client(crate::http::configure)
        .build()
        .map_err(|e| failed("set up the updater", e))?;
    let found = match updater.check().await {
        Ok(found) => found,
        // The updater only says it couldn't get a valid manifest; ask the server directly why.
        Err(e) => match explain(&address).await {
            Unreachable::NothingPublished => None,
            Unreachable::Status(status) => {
                return Err(EngineError::Command {
                    message: format!("The update server answered HTTP {status}."),
                    detail: Some(format!("{address}\n{e}")),
                });
            }
            Unreachable::Offline(why) => {
                return Err(EngineError::Command { message: "Couldn't reach the update server. Check your connection.".into(), detail: Some(format!("{address}\n{why}")) });
            }
            Unreachable::BadManifest => return Err(EngineError::Command { message: "The update manifest couldn't be read.".into(), detail: Some(format!("{address}\n{e}")) }),
        },
    };
    let Some(update) = found else {
        *updates.pending.lock_safe() = None;
        return Ok(None);
    };
    let downloaded = updates.downloaded.lock_safe().as_ref().is_some_and(|(v, _)| *v == update.version);
    if !downloaded {
        *updates.downloaded.lock_safe() = None;
    }
    let result = info(&update, downloaded);
    *updates.pending.lock_safe() = Some(update);
    Ok(Some(result))
}

/// Downloads the update found by the last check and verifies its signature. It isn't installed
/// until `update_install`, so a download can finish in the background and wait for a restart.
#[crate::telemetry::command]
pub async fn update_download(state: State<'_, AppState>, updates: State<'_, Updates>, job_id: String, on_progress: Channel<DownloadProgress>) -> EngineResult<()> {
    self_updating()?;
    let update = updates.pending.lock_safe().clone().ok_or_else(|| EngineError::InvalidInput("Check for updates first.".into()))?;
    if updates.downloaded.lock_safe().as_ref().is_some_and(|(v, _)| *v == update.version) {
        return Ok(());
    }
    let token = state.start_job(&job_id)?;
    let mut downloaded: u64 = 0;
    let mut last_sent: u64 = 0;
    let work = update.download(
        |chunk, total| {
            downloaded += chunk as u64;
            // A message per chunk floods the channel; every 256 KB is plenty for a smooth bar.
            if downloaded - last_sent >= 256 * 1024 || total.is_some_and(|t| downloaded >= t) {
                last_sent = downloaded;
                let _ = on_progress.send(DownloadProgress { downloaded, total });
            }
        },
        || {},
    );
    let result = tokio::select! {
        bytes = work => bytes.map_err(|e| failed("download the update", e)),
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    let bytes = result?;
    *updates.downloaded.lock_safe() = Some((update.version.clone(), bytes));
    Ok(())
}

/// Installs the downloaded update and restarts. On Windows the installer closes Quayside, runs
/// passively and opens the new version; elsewhere Quayside restarts itself.
#[crate::telemetry::command]
pub fn update_install(app: AppHandle, updates: State<'_, Updates>) -> EngineResult<()> {
    self_updating()?;
    let update = updates.pending.lock_safe().clone().ok_or_else(|| EngineError::InvalidInput("Check for updates first.".into()))?;
    let (version, bytes) = updates.downloaded.lock_safe().take().ok_or_else(|| EngineError::InvalidInput("Download the update first.".into()))?;
    if version != update.version {
        return Err(EngineError::InvalidInput("Download the update again; a newer one was found.".into()));
    }
    // The Windows installer ends Quayside without an exit event, so the window's place is saved first.
    let _ = tauri_plugin_window_state::AppHandleExt::save_window_state(&app, crate::WINDOW_STATE);
    update.install(bytes).map_err(|e| failed("install the update", e))?;
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_have_their_own_manifests() {
        assert_eq!(endpoint(UpdateChannel::Stable, None), "https://github.com/IEvangelist/quayside/releases/latest/download/latest.json");
        assert_eq!(endpoint(UpdateChannel::Preview, None), "https://github.com/IEvangelist/quayside/releases/download/channel-preview/latest.json");
        assert_eq!(endpoint(UpdateChannel::Stable, Some(" http://127.0.0.1:8787/latest.json ")), "http://127.0.0.1:8787/latest.json");
        assert_eq!(endpoint(UpdateChannel::Preview, Some("")), endpoint(UpdateChannel::Preview, None));
    }

    #[test]
    fn an_unpublished_channel_is_not_a_failure() {
        assert!(matches!(classify(404), Unreachable::NothingPublished));
        assert!(matches!(classify(200), Unreachable::BadManifest));
        assert!(matches!(classify(503), Unreachable::Status(503)));
    }

    #[test]
    fn package_managers_update_their_own_copies() {
        use std::path::Path;
        let roots = [r"C:\Users\me\scoop".to_string(), r"C:\ProgramData\scoop".to_string()];
        let kind = |exe: &str, flatpak: Option<bool>| kind_of(Some(Path::new(exe)), flatpak, false, &roots);
        assert_eq!(kind(r"C:\Users\me\AppData\Local\Quayside\quayside.exe", None), InstallKind::Installer);
        assert_eq!(kind(r"C:\Users\me\scoop\apps\quayside\current\quayside.exe", None), InstallKind::Scoop);
        assert_eq!(kind(r"c:/programdata/SCOOP/apps/quayside/0.12.0/quayside.exe", None), InstallKind::Scoop);
        assert_eq!(kind(r"C:\Users\me\scoop\apps\quayside-preview\current\quayside.exe", None), InstallKind::Installer, "another app's folder");
        assert_eq!(kind("/app/libexec/quayside/quayside", Some(true)), InstallKind::FlatpakBundle);
        assert_eq!(kind("/app/libexec/quayside/quayside", Some(false)), InstallKind::Flatpak);
        assert_eq!(kind_of(None, None, false, &[]), InstallKind::Installer);
        let store = Path::new(r"C:\Program Files\WindowsApps\DavidPine.Quayside_0.13.0.0_x64__abc\quayside.exe");
        assert_eq!(kind_of(Some(store), None, true, &roots), InstallKind::Store);
    }

    #[test]
    fn explains_missing_releases_and_bad_signatures() {
        let message = |e: EngineError| match e {
            EngineError::Command { message, .. } => message,
            other => other.to_string(),
        };
        assert_eq!(message(failed("check for updates", "Could not fetch a valid release JSON from the remote: 404 Not Found")), "There's no release on this channel yet.");
        assert!(message(failed("download the update", "signature verification failed")).contains("signature"));
        assert_eq!(message(failed("check for updates", "timed out")), "Couldn't check for updates.");
    }
}
