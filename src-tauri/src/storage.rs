//! Where Quayside and every installed engine keep their data on this PC, how much room each takes
//! and how much each drive has left, and moving any of them to another folder. Engines all go
//! through `Backend::data_location` and `Backend::move_data`; how each one stores its data is
//! `engine::location`'s business. Quayside's own bulky folders are copied to the new folder, which
//! then takes over, and the old copies are removed.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        self, cli, datadisk,
        error::{EngineError, EngineResult},
        location::{copy_folder, dir_size, ensure_room, vacant},
        model::{EngineKind, EngineState, Support},
    },
    dockertools, places,
    state::AppState,
};

/// Quayside's own data (no `engine`) or one engine's.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub engine: Option<EngineKind>,
    pub label: String,
    /// What's kept there, like "WSL distro Ubuntu-24.04".
    pub detail: String,
    pub path: Option<String>,
    pub size_bytes: Option<u64>,
    #[serde(flatten)]
    pub support: Support,
    /// Moved away from where it started.
    pub custom: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub root: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    pub places: Vec<Place>,
    pub drives: Vec<Drive>,
}

/// Free and total bytes on the drive holding `path`.
#[cfg(windows)]
pub(crate) fn drive_space(path: &Path) -> Option<Drive> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let root: String = path.to_string_lossy().trim_start_matches(r"\\?\").chars().take(3).collect();
    if !root.ends_with(":\\") {
        return None;
    }
    let wide: Vec<u16> = std::ffi::OsStr::new(&root).encode_wide().chain(std::iter::once(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated; the out pointers are valid u64s.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then(|| Drive { root: root.to_ascii_uppercase(), free_bytes: free, total_bytes: total })
}

/// Free and total bytes on the file system holding `path`, named by where it's mounted.
#[cfg(unix)]
// The statvfs field types differ between Linux and macOS.
#[allow(clippy::useless_conversion)]
pub(crate) fn drive_space(path: &Path) -> Option<Drive> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let path = path.ancestors().find(|p| p.exists())?;
    let device = std::fs::metadata(path).ok()?.dev();
    let root = path.ancestors().take_while(|p| std::fs::metadata(p).is_ok_and(|m| m.dev() == device)).last()?;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: a zeroed statvfs is a valid value to fill, and `c_path` is NUL-terminated.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `stats` outlives the call that fills it.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    let unit = u64::from(stats.f_frsize);
    Some(Drive { root: root.display().to_string(), free_bytes: u64::from(stats.f_bavail) * unit, total_bytes: u64::from(stats.f_blocks) * unit })
}

#[cfg(not(any(windows, unix)))]
pub(crate) fn drive_space(_path: &Path) -> Option<Drive> {
    None
}

/// An installed engine's backend, whether or not it's running.
async fn installed(kind: EngineKind) -> Option<engine::Backend> {
    let detection = engine::detect(kind).await;
    if matches!(detection.state, EngineState::Missing { .. }) {
        return None;
    }
    detection.backend()
}

async fn quayside_place(config_dir: &Path) -> Place {
    let folders: Vec<PathBuf> = places::current(places::folder().as_deref()).into_iter().map(|(_, p)| p).collect();
    let size = tokio::task::spawn_blocking(move || folders.iter().map(|f| dir_size(f)).sum::<u64>()).await.unwrap_or(0);
    Place {
        engine: None,
        label: "Quayside".into(),
        detail: "Build history, scanners, the AI runtime, downloads, the image layer cache, SBOMs and microVM sandboxes".into(),
        path: Some(places::folder().unwrap_or_else(|| config_dir.to_path_buf()).display().to_string()),
        size_bytes: Some(size),
        support: Support::Available,
        custom: places::folder().is_some(),
    }
}

pub async fn overview(config_dir: &Path, cache_dir: &Path) -> StorageOverview {
    let mut places = vec![quayside_place(config_dir).await];
    for kind in crate::engine::shown_here() {
        let Some(backend) = installed(kind).await else { continue };
        let at = backend.data_location().await;
        places.push(Place {
            engine: Some(kind),
            label: kind.display_name().into(),
            detail: at.detail,
            path: at.path.map(|p| p.display().to_string()),
            size_bytes: at.size_bytes,
            support: at.support,
            custom: at.custom,
        });
    }
    let mut drives: Vec<Drive> = Vec::new();
    for path in places.iter().filter_map(|p| p.path.as_deref()).map(PathBuf::from).chain([cache_dir.to_path_buf()]) {
        if let Some(d) = drive_space(&path)
            && !drives.iter().any(|x| x.root == d.root)
        {
            drives.push(d);
        }
    }
    drives.sort_by(|a, b| a.root.cmp(&b.root));
    StorageOverview { places, drives }
}

/// A folder to move into: absolute, and an existing folder or one that can be made.
fn destination(to: &str) -> EngineResult<PathBuf> {
    let path = PathBuf::from(cli::operand(to, "folder")?);
    if !path.is_absolute() {
        return Err(EngineError::InvalidInput("Choose a folder on a drive, like D:\\Containers.".into()));
    }
    std::fs::create_dir_all(&path).map_err(|e| EngineError::Io(format!("Couldn't use {}: {e}", path.display())))?;
    Ok(path)
}

/// Folders a move copied, removed again if the move doesn't finish (failed or cancelled).
struct Copies(Vec<PathBuf>);

impl Drop for Copies {
    fn drop(&mut self) {
        let made = std::mem::take(&mut self.0);
        if !made.is_empty() {
            std::thread::spawn(move || made.iter().for_each(|p| drop(std::fs::remove_dir_all(p))));
        }
    }
}

async fn move_quayside(to: Option<PathBuf>, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    if !crate::sandbox::microvm::running_ids().is_empty() {
        return Err(EngineError::InvalidInput("Stop your microVM sandboxes first: their disks move with the data folder.".into()));
    }
    let from = places::current(places::folder().as_deref());
    let next = places::current(to.as_deref());
    let moving: Vec<(&str, PathBuf, PathBuf)> = from.iter().zip(next.iter()).filter(|((_, old), (_, new))| old != new && old.exists()).map(|((name, old), (_, new))| (*name, old.clone(), new.clone())).collect();
    if let Some((_, _, first)) = moving.first() {
        let olds: Vec<PathBuf> = moving.iter().map(|(_, old, _)| old.clone()).collect();
        let total = tokio::task::spawn_blocking(move || olds.iter().map(|f| dir_size(f)).sum::<u64>()).await.unwrap_or(0);
        ensure_room(first, total)?;
    }
    let mut copies = Copies(Vec::new());
    for (name, old, new) in &moving {
        log(format!("Copying {name}…"));
        let fresh = vacant(new);
        // Made private first, so everything copied into it is too.
        if to.is_some()
            && let Err(e) = places::make_private(new)
        {
            log(format!("Couldn't make {} private: {e}", new.display()));
        }
        copy_folder(old.clone(), new.clone(), log).await?;
        if fresh {
            copies.0.push(new.clone());
        }
    }
    places::set(to).map_err(|e| EngineError::Io(e.to_string()))?;
    copies.0.clear();
    if let Some((_, old, new)) = moving.iter().find(|(name, ..)| *name == "tools")
        && let Err(e) = dockertools::follow_move(old, new)
    {
        log(format!("Couldn't point Docker and your PATH at the tools' new folder: {e}. Turn the Docker CLI tools off and on again to fix it."));
    }
    for (_, old, _) in &moving {
        if old.exists() && std::fs::remove_dir_all(old).is_err() {
            log(format!("Some files in {} are in use and stay there; remove them later.", old.display()));
        }
    }
    Ok(())
}

pub async fn move_place(state: &AppState, engine: Option<EngineKind>, to: Option<&str>, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let to = to.map(destination).transpose()?;
    let Some(kind) = engine else { return move_quayside(to, log).await };
    let to = to.ok_or_else(|| EngineError::InvalidInput("Choose a folder to move to.".into()))?;
    let backend = installed(kind).await.ok_or_else(|| EngineError::Unsupported(format!("{} isn't installed.", kind.display_name())))?;
    backend.move_data(&to, log).await?;
    // Moving stops the engine, so the active one is held up again.
    if state.active().is_some_and(|a| a.kind == kind) {
        backend.keep_alive();
    }
    Ok(())
}

/// Where data lives, how big it is and how much room each drive has.
#[crate::telemetry::command]
pub async fn storage_overview(app: tauri::AppHandle, state: State<'_, AppState>) -> EngineResult<StorageOverview> {
    let cache = crate::msix::on_disk(app.path().app_cache_dir().map_err(|e| EngineError::Io(e.to_string()))?);
    Ok(overview(&state.data_dir(), &cache).await)
}

// ───────────── Data disks ─────────────

/// Docker Engine's distro and folder, when it runs in a WSL distro Quayside manages.
async fn docker_target() -> Option<datadisk::Target> {
    if !cfg!(windows) {
        return None;
    }
    let backend = installed(EngineKind::Docker).await?;
    let distro = backend.distro().await?;
    let base = engine::location::wsl_distros().await.ok()?.remove(&distro)?;
    Some(datadisk::Target { owner: datadisk::Owner::Docker, distro, base })
}

async fn target(state: &AppState, owner: datadisk::Owner) -> EngineResult<datadisk::Target> {
    let found = match owner {
        datadisk::Owner::Docker => docker_target().await,
        datadisk::Owner::Kubernetes => crate::kube::cluster::data_disk_target(&state.data_dir()),
    };
    found.ok_or_else(|| EngineError::Unsupported(format!("{} isn't set up in a WSL distro Quayside manages.", owner.label())))
}

/// The data disks of Docker Engine in WSL and Quayside's cluster, or the system disks their data is
/// on until it moves.
#[crate::telemetry::command]
pub async fn data_disks(state: State<'_, AppState>) -> EngineResult<Vec<datadisk::DataDisk>> {
    let mut out = Vec::new();
    if let Some(t) = docker_target().await {
        out.push(datadisk::status(&t).await);
    }
    if let Some(t) = crate::kube::cluster::data_disk_target(&state.data_dir()) {
        out.push(datadisk::status(&t).await);
    }
    Ok(out)
}

async fn disk_job(state: &AppState, job_id: &str, on_output: Channel<String>, owner: datadisk::Owner, limit: Option<u64>) -> EngineResult<()> {
    let t = target(state, owner).await?;
    let token: CancellationToken = state.start_job(job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let data_dir = state.data_dir();
    let work = async {
        match (owner, limit) {
            (datadisk::Owner::Docker, None) => datadisk::separate(&t, datadisk::Docker::new(&t.distro)?, &mut log).await,
            (datadisk::Owner::Docker, Some(l)) => datadisk::raise(&t, datadisk::Docker::new(&t.distro)?, l, &mut log).await,
            (datadisk::Owner::Kubernetes, None) => datadisk::separate(&t, crate::kube::cluster::Cluster { data_dir }, &mut log).await,
            (datadisk::Owner::Kubernetes, Some(l)) => datadisk::raise(&t, crate::kube::cluster::Cluster { data_dir }, l, &mut log).await,
        }
    };
    let result = tokio::select! {
        r = work => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(job_id);
    result
}

/// Moves an engine's data onto a data disk of its own. Only ever run from an explicit user action.
#[crate::telemetry::command]
pub async fn data_disk_separate(state: State<'_, AppState>, owner: datadisk::Owner, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    disk_job(&state, &job_id, on_output, owner, None).await
}

/// Raises a data disk's size limit to `limit_bytes`. Only ever run from an explicit user action.
#[crate::telemetry::command]
pub async fn data_disk_raise(
    state: State<'_, AppState>,
    owner: datadisk::Owner,
    limit_bytes: u64,
    job_id: String,
    on_output: Channel<String>,
) -> EngineResult<()> {
    if !(1 << 30..=datadisk::MAX_LIMIT).contains(&limit_bytes) {
        return Err(EngineError::InvalidInput("Choose a limit between 1 GiB and 64 TiB.".into()));
    }
    disk_job(&state, &job_id, on_output, owner, Some(limit_bytes)).await
}

/// Moves Quayside's data (no `engine`) or an engine's data to `to`. `None` puts Quayside's back in
/// its app folders. Engines stop while they move. Only ever run from an explicit user action.
#[crate::telemetry::command]
pub async fn storage_move(state: State<'_, AppState>, engine: Option<EngineKind>, to: Option<String>, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    if engine.is_none() && state.running_jobs() > 0 {
        return Err(EngineError::InvalidInput("Wait for running jobs to finish before moving Quayside's data.".into()));
    }
    let token: CancellationToken = state.start_job(&job_id)?;
    let mut log = |line: String| drop(on_output.send(line));
    let result = tokio::select! {
        r = move_place(&state, engine, to.as_deref(), &mut log) => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    result
}
