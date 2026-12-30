//! Where each engine keeps its data on this PC, and moving it to another folder. Callers use
//! `data_location` and `move_data` the same way for every engine; what differs lives here:
//!
//! - WSL Containers: session disks under `session.storagePath`. They're copied to the new folder,
//!   the setting points there, and the old copy goes only once the engine answers from it.
//! - Docker Engine in WSL and Podman: a WSL distro (Podman's machine is one), moved with
//!   `wsl --manage <distro> --move`, stopped first and started again after. Docker Engine's data
//!   disk (`engine::datadisk`), when it has one, is detached first and moves with it.
//! - A Docker Engine reached through the Windows CLI (Docker Desktop's, say) is kept where its host
//!   decides, so the capability says so.

use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli, datadisk, docker,
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
    resources, strings, wsl,
};

/// Where an engine's data is, and whether Quayside can move it.
#[derive(Debug, Clone, PartialEq)]
pub struct DataLocation {
    /// What's kept there, like "WSL distro Ubuntu-24.04".
    pub detail: String,
    pub path: Option<PathBuf>,
    pub size_bytes: Option<u64>,
    pub support: Support,
    /// Moved away from the engine's default place.
    pub custom: bool,
}

/// Whether Quayside can move this engine's data, from how it's reached.
pub fn location_support(kind: EngineKind, prefix: &[String]) -> Support {
    if !cfg!(windows) {
        return Support::Unsupported {
            reason: format!("Quayside moves engine data on Windows only for now. Move {}'s storage with its own settings.", kind.display_name()),
        };
    }
    match kind {
        EngineKind::Docker if wsl::distro_of(prefix).is_none() => Support::Unsupported {
            reason: "This Docker Engine runs outside a WSL distro Quayside manages, such as Docker Desktop's. Set its disk location where it's hosted.".into(),
        },
        EngineKind::WindowsContainers => {
            Support::Unsupported { reason: "Only administrators can open the Windows engine's data folder, so Quayside doesn't move it yet.".into() }
        }
        _ => Support::Available,
    }
}

/// The bytes in a folder and everything under it. A sparse file counts what it holds on the drive,
/// as copying keeps its holes.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => match e.metadata() {
                Ok(m) if crate::sparse::is_sparse(&m) => crate::sparse::used_bytes(&e.path()).unwrap_or(m.len()),
                Ok(m) => m.len(),
                Err(_) => 0,
            },
            Err(_) => 0,
        })
        .sum()
}

async fn size_of(path: &Path) -> u64 {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || dir_size(&path)).await.unwrap_or(0)
}

/// What copying `bytes` takes on the destination drive: the bytes, plus 5% and 512 MB to spare so
/// the copy doesn't fill the drive to the last byte.
fn room_needed(bytes: u64) -> u64 {
    bytes.saturating_add(bytes / 20).saturating_add(512 << 20)
}

/// Refuses a copy of `bytes` into `to` that its drive can't hold. A drive whose free space can't
/// be read is let through.
pub fn ensure_room(to: &Path, bytes: u64) -> EngineResult<()> {
    let Some(drive) = to.ancestors().find(|p| p.exists()).and_then(crate::storage::drive_space) else { return Ok(()) };
    let needed = room_needed(bytes);
    if drive.free_bytes < needed {
        return Err(EngineError::InvalidInput(format!(
            "{} has {:.1} GB free, and this needs about {:.1} GB. Free up space or choose another drive.",
            drive.root,
            drive.free_bytes as f64 / f64::from(1u32 << 30),
            needed as f64 / f64::from(1u32 << 30)
        )));
    }
    Ok(())
}

/// Missing, or an empty folder: something a failed copy into it can remove whole.
pub fn vacant(path: &Path) -> bool {
    std::fs::read_dir(path).map_or(!path.exists(), |mut d| d.next().is_none())
}

fn cancelled() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled")
}

/// Copies one file a chunk at a time, stopping when `stop` is set. A sparse file (a microVM's disk)
/// stays sparse.
fn copy_file(from: &Path, to: &Path, stop: &AtomicBool, copied: &mut u64, log: &mut dyn FnMut(u64)) -> std::io::Result<()> {
    use std::io::{Read, Write};
    if std::fs::metadata(from).is_ok_and(|m| crate::sparse::is_sparse(&m)) {
        let base = *copied;
        *copied = base + crate::sparse::copy(from, to, &|| stop.load(Ordering::Relaxed), &mut |n| log(base + n))?;
        return Ok(());
    }
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::File::create(to)?;
    let mut buf = vec![0u8; 8 << 20];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        target.write_all(&buf[..n])?;
        *copied += n as u64;
        log(*copied);
    }
    target.flush()?;
    if let Ok(meta) = source.metadata() {
        let _ = target.set_permissions(meta.permissions());
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path, stop: &AtomicBool, copied: &mut u64, log: &mut dyn FnMut(u64)) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        if stop.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target, stop, copied, log)?;
        } else {
            copy_file(&entry.path(), &target, stop, copied, log)?;
        }
    }
    Ok(())
}

/// Sets its flag when dropped, so a copy thread stops when whatever awaited it is cancelled.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Copies a folder and everything in it, reporting progress every 256 MB. It checks the drive has
/// room first. When the copy fails or is cancelled (this future dropped), it stops and removes
/// what it wrote, as long as `to` was missing or empty before.
pub async fn copy_folder(from: PathBuf, to: PathBuf, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let fresh = vacant(&to);
    ensure_room(&to, size_of(&from).await)?;
    let stop = Arc::new(AtomicBool::new(false));
    let _stop = StopOnDrop(stop.clone());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let work = tokio::task::spawn_blocking(move || {
        let (mut copied, mut last) = (0, 0);
        let result = copy_dir(&from, &to, &stop, &mut copied, &mut |n| {
            if n - last >= 256 << 20 {
                last = n;
                let _ = tx.send(n);
            }
        });
        if result.is_err() && fresh {
            let _ = std::fs::remove_dir_all(&to);
        }
        result
    });
    tokio::pin!(work);
    loop {
        tokio::select! {
            Some(n) = rx.recv() => log(format!("Copied {} MB", n >> 20)),
            done = &mut work => return match done.map_err(|e| EngineError::Io(e.to_string()))? {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Err(EngineError::Cancelled),
                Err(e) => Err(EngineError::Io(e.to_string())),
            },
        }
    }
}

/// Copies one large file (a data disk) the way `copy_folder` copies a folder: it checks the drive
/// has room, reports progress, and removes the partial copy when it fails or is cancelled.
pub async fn copy_one(from: PathBuf, to: PathBuf, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let size = std::fs::metadata(&from)?.len();
    ensure_room(to.parent().unwrap_or(&to), size)?;
    let stop = Arc::new(AtomicBool::new(false));
    let _stop = StopOnDrop(stop.clone());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let work = tokio::task::spawn_blocking(move || {
        let mut last = 0;
        let result = copy_file(&from, &to, &stop, &mut 0, &mut |n| {
            if n - last >= 256 << 20 {
                last = n;
                let _ = tx.send(n);
            }
        });
        if result.is_err() {
            let _ = std::fs::remove_file(&to);
        }
        result
    });
    tokio::pin!(work);
    loop {
        tokio::select! {
            Some(n) = rx.recv() => log(format!("Copied {} MB of {} MB", n >> 20, size >> 20)),
            done = &mut work => return match done.map_err(|e| EngineError::Io(e.to_string()))? {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Err(EngineError::Cancelled),
                Err(e) => Err(EngineError::Io(e.to_string())),
            },
        }
    }
}

/// Starts an engine again when a move ends early, failed or cancelled, so it isn't left stopped.
struct Restart(Option<Pin<Box<dyn Future<Output = ()> + Send>>>);

impl Restart {
    fn new(start: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(Some(Box::pin(start)))
    }

    /// The move got far enough to start the engine itself.
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for Restart {
    fn drop(&mut self) {
        if let Some(start) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(start);
        }
    }
}

/// WSL's distros and the folders their disks live in, from its registry entries, which starts no
/// process. An error when the entries couldn't be read, which says nothing about whether a distro
/// is there.
pub(crate) async fn wsl_distros() -> Result<BTreeMap<String, PathBuf>, String> {
    tokio::task::spawn_blocking(|| crate::wsldoctor::inventory::try_lxss().map(|lxss| distro_folders(&lxss))).await.map_err(|e| e.to_string())?
}

/// Each distro's name and the folder its disk is in.
pub fn distro_folders(lxss: &crate::wsldoctor::inventory::Lxss) -> BTreeMap<String, PathBuf> {
    lxss.distros.iter().map(|d| (d.name.clone(), d.base.clone())).collect()
}

fn local_app_data() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
}

pub(crate) fn wslc_base() -> PathBuf {
    let text = resources::wslc_settings_file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    resources::read_wslc_storage_path(&text).map(PathBuf::from).unwrap_or_else(local_app_data)
}

fn wslc_sessions(base: &Path) -> PathBuf {
    base.join("wslc").join("sessions")
}

async fn wsl_exe() -> EngineResult<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]).ok_or_else(|| EngineError::Unsupported("WSL isn't available.".into()))
}

/// Moves a WSL distro's disk into `to`, stopping the distro first.
pub(crate) async fn move_distro(distro: &str, to: &Path, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let wsl = wsl_exe().await?;
    if to.join("ext4.vhdx").exists() {
        return Err(EngineError::InvalidInput(format!("{} already holds a WSL disk. Choose an empty folder.", to.display())));
    }
    std::fs::create_dir_all(to)?;
    log(format!("Stopping {distro}…"));
    let _ = cli::run(&wsl, &strings(&["--terminate", distro]), ACTION_TIMEOUT).await;
    log(format!("Moving {distro} to {}…", to.display()));
    let args = ["--manage".into(), distro.into(), "--move".into(), to.display().to_string()];
    // WSL keeps a stopped distro's disk open until its VM shuts down, about a minute after the last
    // distro stops, so a move waits for that. With other distros running it never would.
    let mut attempt = 0;
    loop {
        attempt += 1;
        let out = cli::capture(&wsl, &args, Duration::from_secs(60 * 60)).await?;
        if out.success {
            return Ok(());
        }
        let code = cli::wsl_error_code(&out.stdout).or(cli::wsl_error_code(&out.stderr));
        if attempt == 60 || !code.is_some_and(|c| c.ends_with("ERROR_SHARING_VIOLATION")) {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
        let running = running_distros(&wsl).await;
        if !running.is_empty() {
            return Err(EngineError::Command {
                message: format!("WSL keeps {distro}'s disk open while other distros run: {}. Stop them, or run wsl --shutdown, and move again.", running.join(", ")),
                detail: None,
            });
        }
        if attempt == 1 {
            log("Waiting for WSL to shut down and let go of the disk…".into());
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn running_distros(wsl: &Path) -> Vec<String> {
    let out = cli::run(wsl, &strings(&["--list", "--running", "--quiet"]), QUERY_TIMEOUT).await.unwrap_or_default();
    running_names(&out)
}

/// Distro names from `wsl --list --running --quiet`. Names have no spaces, so a sentence in their
/// place ("There are no running distributions.") holds none.
pub fn running_names(out: &str) -> Vec<String> {
    out.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{feff}'))
        .filter(|l| !l.is_empty() && !l.contains(char::is_whitespace))
        .map(str::to_string)
        .collect()
}

impl Backend {
    /// The Podman machine this backend runs, named like its WSL distro.
    async fn podman_machine(&self) -> Option<String> {
        let out = self.run(strings(&["machine", "list", "--format", "json"]), QUERY_TIMEOUT).await.ok()?;
        let machines = super::podman::machines(&out).ok()?;
        machines.iter().find(|m| m.default).or(machines.first()).map(|m| m.name.clone())
    }

    /// The WSL distro holding this engine's data, for engines kept in one.
    pub(crate) async fn distro(&self) -> Option<String> {
        match self.kind {
            EngineKind::Docker => wsl::distro_of(&self.prefix).map(str::to_string),
            EngineKind::Podman => self.podman_machine().await,
            EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => None,
        }
    }

    pub async fn data_location(&self) -> DataLocation {
        if let Some(place) = self.remote() {
            let reason = super::remote::refusal(self, "engine.data")
                .map(|e| e.to_string())
                .unwrap_or_else(|| format!("{} keeps its data on {}.", place.name, place.host));
            return DataLocation {
                detail: format!("On {}", place.host),
                path: None,
                size_bytes: None,
                support: Support::Unsupported { reason },
                custom: false,
            };
        }
        if self.kind == EngineKind::WindowsContainers {
            // Its folder belongs to administrators, so this account can see where it is but not its size.
            return DataLocation {
                detail: "Images, containers and volumes, in a folder only administrators can open".into(),
                path: Some(super::windows::data_root()),
                size_bytes: None,
                support: location_support(self.kind, &self.prefix),
                custom: false,
            };
        }
        if let Support::Unsupported { reason } = location_support(self.kind, &self.prefix) {
            return DataLocation { detail: "Kept by its host".into(), path: None, size_bytes: None, support: Support::Unsupported { reason }, custom: false };
        }
        if self.kind == EngineKind::Wslc {
            let base = wslc_base();
            let sessions = wslc_sessions(&base);
            return DataLocation {
                detail: "Session disks with its images, containers and volumes".into(),
                size_bytes: Some(size_of(&sessions).await),
                path: Some(sessions),
                support: Support::Available,
                custom: base != local_app_data(),
            };
        }
        let Some(distro) = self.distro().await else {
            return DataLocation {
                detail: "No machine yet".into(),
                path: None,
                size_bytes: None,
                support: Support::Unsupported { reason: "Set up the engine first; its data has nowhere to live yet.".into() },
                custom: false,
            };
        };
        let detail = if self.kind == EngineKind::Podman { format!("Machine {distro}") } else { format!("WSL distro {distro}") };
        let unsupported =
            |reason: String| DataLocation { detail: detail.clone(), path: None, size_bytes: None, support: Support::Unsupported { reason }, custom: false };
        match wsl_distros().await.map(|mut d| d.remove(&distro)) {
            Ok(Some(path)) => DataLocation { detail, size_bytes: Some(size_of(&path).await), path: Some(path), support: Support::Available, custom: false },
            Ok(None) => unsupported(format!("WSL doesn't list where {distro} is kept, so it may not be a WSL distro.")),
            Err(e) => unsupported(format!("Quayside couldn't read where WSL keeps {distro}: {e}")),
        }
    }

    /// Moves this engine's data into `to`. The engine stops while it moves and starts again after.
    pub async fn move_data(&self, to: &Path, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        let at = self.data_location().await;
        if let Support::Unsupported { reason } = at.support {
            return Err(EngineError::Unsupported(reason));
        }
        ensure_room(to, at.size_bytes.unwrap_or(0))?;
        match self.kind {
            EngineKind::Wslc => self.move_wslc(to, log).await,
            EngineKind::Docker => {
                let distro = self.distro().await.unwrap_or_default();
                let wsl = wsl_exe().await?;
                // A data disk moves with its distro: WSL lets go of it first, and it's attached again after.
                let data_disk = datadisk::let_go(&wsl, &distro, datadisk::docker_stop()).await?;
                wsl::release(&wsl, &distro).await;
                let restart = {
                    let (wsl, distro) = (wsl.clone(), distro.clone());
                    Restart::new(async move {
                        let _ = datadisk::attach_for(&distro).await;
                        drop(cli::run(&wsl, &docker::start_args(&distro), ACTION_TIMEOUT).await)
                    })
                };
                move_distro(&distro, &to.join(&distro), log).await?;
                if let Some(conf) = data_disk {
                    datadisk::after_move(&wsl, &distro, conf, &to.join(&distro), log).await?;
                }
                restart.disarm();
                log("Starting Docker Engine…".into());
                datadisk::attach_for(&distro).await?;
                cli::run(&wsl, &docker::start_args(&distro), ACTION_TIMEOUT).await.map(drop)
            }
            EngineKind::Podman => {
                let machine = self.distro().await.unwrap_or_default();
                log(format!("Stopping the {machine} machine…"));
                let _ = self.run(vec!["machine".into(), "stop".into(), machine.clone()], ACTION_TIMEOUT).await;
                let restart = {
                    let (backend, machine) = (self.clone(), machine.clone());
                    Restart::new(async move { drop(backend.run(vec!["machine".into(), "start".into(), machine], ACTION_TIMEOUT).await) })
                };
                move_distro(&machine, &to.join(&machine), log).await?;
                restart.disarm();
                log(format!("Starting the {machine} machine…"));
                self.run(vec!["machine".into(), "start".into(), machine], ACTION_TIMEOUT).await.map(drop)
            }
            EngineKind::Apple => Err(EngineError::Unsupported("Apple keeps its containers' data in its own folder, which Quayside doesn't move.".into())),
            EngineKind::WindowsContainers => {
                Err(EngineError::Unsupported("Only administrators can open the Windows engine's data folder, so Quayside doesn't move it yet.".into()))
            }
        }
    }

    async fn move_wslc(&self, to: &Path, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        let settings = resources::wslc_settings_file().ok_or_else(|| EngineError::Io("Couldn't find your local app data folder.".into()))?;
        let existing = std::fs::read_to_string(&settings).unwrap_or_default();
        let (old, new) = (wslc_sessions(&wslc_base()), wslc_sessions(to));
        if old == new {
            return Ok(());
        }
        let fresh = vacant(&new);
        log("Stopping WSL Containers…".into());
        let _ = self.run(strings(&["system", "session", "terminate"]), ACTION_TIMEOUT).await;
        // Until it's running from the new folder, failing or cancelling starts it from the old one.
        let restart = {
            let backend = self.clone();
            Restart::new(async move { drop(backend.fresh_containers().await) })
        };
        if old.exists() {
            copy_folder(old.clone(), new.clone(), log).await?;
        }
        let pointed = settings.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
            crate::persist::write_atomic(&settings, resources::write_wslc_storage_path(&existing, (to != local_app_data()).then(|| to.display().to_string()).as_deref()).as_bytes())
        });
        if let Err(e) = pointed {
            if fresh {
                let _ = std::fs::remove_dir_all(&new);
            }
            return Err(e.into());
        }
        // A session something started while the disks copied still uses the old folder.
        let _ = self.run(strings(&["system", "session", "terminate"]), ACTION_TIMEOUT).await;
        log("Starting WSL Containers from the new folder…".into());
        let started = match self.fresh_containers().await {
            // WSL Containers starts on its default folder when it can't read the setting.
            Ok(_) if !disk_in_use(&new) => Err("It started, but not from the new folder.".to_string()),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
        match started {
            Ok(()) => {
                restart.disarm();
                if old.exists() && std::fs::remove_dir_all(&old).is_err() {
                    log(format!("Some files in {} are in use and stay there; remove them later.", old.display()));
                }
                Ok(())
            }
            Err(detail) => {
                // The old disks were never touched, so putting the setting back restores everything.
                let _ = crate::persist::write_atomic(&settings, existing.as_bytes());
                let _ = self.run(strings(&["system", "session", "terminate"]), ACTION_TIMEOUT).await;
                if fresh {
                    let _ = std::fs::remove_dir_all(&new);
                }
                Err(EngineError::Command { message: "WSL Containers didn't start from the new folder, so Quayside left its data where it was.".into(), detail: Some(detail) })
            }
        }
    }
}

/// Whether a running session holds a disk under this sessions folder open.
fn disk_in_use(sessions: &Path) -> bool {
    let disks = std::fs::read_dir(sessions).into_iter().flatten().flatten().map(|e| e.path().join("storage.vhdx")).filter(|p| p.is_file());
    disks.into_iter().any(|disk| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // ERROR_SHARING_VIOLATION: the VM has it open.
            std::fs::OpenOptions::new().read(true).share_mode(0).open(&disk).is_err_and(|e| e.raw_os_error() == Some(32))
        }
        #[cfg(not(windows))]
        {
            let _ = disk;
            true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wsl_distro_folders_from_the_registry() {
        use crate::policy::{RegKey, RegValue};
        let distro = |name: &str, base: &str| {
            let values = vec![("DistributionName".to_string(), RegValue::Sz(name.into())), ("BasePath".to_string(), RegValue::Sz(base.into()))];
            (format!("{{{name}}}"), RegKey { values, keys: Vec::new() })
        };
        let key = RegKey {
            values: Vec::new(),
            keys: vec![
                distro("Ubuntu-24.04", r"C:\Users\me\AppData\Local\wsl\{ba83}"),
                distro("docker-desktop", r"\\?\C:\Users\me\AppData\Local\Docker\wsl\main"),
                ("{half-made}".into(), RegKey { values: vec![("BasePath".into(), RegValue::Sz(r"C:\x".into()))], keys: Vec::new() }),
            ],
        };
        let d = distro_folders(&crate::wsldoctor::inventory::lxss_from_registry(&key));
        assert_eq!(d["Ubuntu-24.04"], PathBuf::from(r"C:\Users\me\AppData\Local\wsl\{ba83}"));
        assert_eq!(d["docker-desktop"], PathBuf::from(r"C:\Users\me\AppData\Local\Docker\wsl\main"), "the long-path prefix goes");
        assert_eq!(d.len(), 2, "a key WSL left without a name isn't a distro");
    }

    /// Insights, Storage, save points and the Engines page ask this often; it used to start
    /// PowerShell with a 30-second timeout each time.
    #[cfg(windows)]
    #[tokio::test]
    async fn reading_wsls_distros_starts_no_process() {
        let before = crate::telemetry::since(0).last().map_or(0, |c| c.id);
        let distros = wsl_distros().await.expect("this user's own registry key reads");
        assert_eq!(distros, distro_folders(&crate::wsldoctor::inventory::lxss()));
        let started: Vec<String> = crate::telemetry::since(before).into_iter().filter(|c| c.detail.contains("Lxss")).map(|c| c.detail).collect();
        assert!(started.is_empty(), "reading WSL's distros started {started:?}");
    }

    #[test]
    fn running_distros_are_names_not_sentences() {
        assert_eq!(running_names("Ubuntu\r\ndocker-desktop\r\n"), ["Ubuntu", "docker-desktop"], "Docker Desktop's distro holds the VM too");
        assert!(running_names("There are no running distributions.\r\n").is_empty());
        assert_eq!(running_names("\u{feff}Ubuntu\n"), ["Ubuntu"]);
    }

    #[cfg(windows)]
    #[test]
    fn every_engine_can_move_its_data_unless_its_host_keeps_it() {
        let in_wsl: Vec<String> = ["-d", "Ubuntu", "--exec", "docker"].iter().map(|s| s.to_string()).collect();
        assert_eq!(location_support(EngineKind::Docker, &in_wsl), Support::Available);
        assert!(matches!(location_support(EngineKind::Docker, &[]), Support::Unsupported { .. }), "Docker Desktop keeps its own disk");
        assert_eq!(location_support(EngineKind::Podman, &[]), Support::Available);
        assert_eq!(location_support(EngineKind::Wslc, &[]), Support::Available);
    }

    #[test]
    fn copies_folders_whole() {
        let dir = std::env::temp_dir().join(format!("quayside-location-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("from/a/b")).unwrap();
        std::fs::write(dir.join("from/a/b/c.txt"), "hello").unwrap();
        std::fs::write(dir.join("from/top.txt"), "top").unwrap();
        let mut copied = 0;
        copy_dir(&dir.join("from"), &dir.join("to"), &AtomicBool::new(false), &mut copied, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("to/a/b/c.txt")).unwrap(), "hello");
        assert_eq!((copied, dir_size(&dir.join("to"))), (8, 8));
        let err = copy_dir(&dir.join("from"), &dir.join("stopped"), &AtomicBool::new(true), &mut 0, &mut |_| {}).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Interrupted, "a cancelled copy stops before the next file");
        assert!(!vacant(&dir.join("to")) && vacant(&dir.join("stopped")) && vacant(&dir.join("missing")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("quayside-location-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let result = runtime.block_on(copy_folder(dir.join("missing"), dir.join("to"), &mut |_| {}));
        assert!(result.is_err());
        assert!(!dir.join("to").exists(), "the folder the copy made is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
