//! Opening an image in Dive or Dredge, for people who already use them. Neither is required:
//! Quayside finds a copy you installed, or fetches a pinned release into its own tools folder
//! (nothing system-wide) and checks it against the SHA-256 the release publishes, like the
//! scanners. Both are terminal apps, so they run in Quayside's own terminal, or in Windows
//! Terminal when a pseudo-console isn't available.
//!
//! Dive reads local images from an archive the engine's own `save` writes, so it works on every
//! engine and never pulls. Dredge reads registry images, and local images on Docker Engine.

use crate::telemetry::TimedSend;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        build::now_ms,
        cli::{find_executable, operand},
        error::{EngineError, EngineResult},
        images::ImageFileOp,
        model::EngineKind,
    },
    http::read_capped_with,
    security::{MAX_EXECUTABLE, exe_name, http, parse_version, sha256_hex, tools_dir},
    state::AppState,
    streams::stream_lines,
    terminal::{TerminalEvent, Terminals, open_session},
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExplorerKind {
    Dive,
    Dredge,
}

impl ExplorerKind {
    fn exe(self) -> &'static str {
        match self {
            Self::Dive => "dive",
            Self::Dredge => "dredge",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Dive => "Dive",
            Self::Dredge => "Dredge",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explorer {
    pub kind: ExplorerKind,
    /// Where it's installed, or `None` when it isn't.
    pub path: Option<String>,
    pub version: Option<String>,
    /// Installed by Quayside into its data folder.
    pub managed: bool,
    /// The release Quayside downloads, when it can download one for this PC.
    pub pinned: Option<String>,
    /// Whether it can open the engine's own images (Dive always can; Dredge only on Docker Engine).
    pub opens_local: bool,
}

// ───────────── Pinned releases ─────────────

/// One verified download: the release, its Windows asset for this PC, and that asset's SHA-256
/// as the release's checksum file lists it.
#[derive(Debug, PartialEq)]
pub struct Pinned {
    pub version: &'static str,
    pub url: String,
    pub sha256: &'static str,
    /// The executable inside a zip, or `None` when the download is the executable itself.
    pub zip_entry: Option<&'static str>,
}

/// `arch` is `std::env::consts::ARCH`.
pub fn pinned(kind: ExplorerKind, arch: &str) -> Option<Pinned> {
    match (kind, arch) {
        // https://github.com/wagoodman/dive/releases/download/v0.13.1/dive_0.13.1_checksums.txt
        (ExplorerKind::Dive, "x86_64" | "aarch64") => {
            let (asset, sha256) = if arch == "x86_64" {
                ("amd64", "3e764ff28c7b89f4da679deac80483249fbbae3a1d512c103d54609eec09086a")
            } else {
                ("arm64", "de298f2edeffeac3e4c715eb516eab8075b50a7c8fce28194f730f2a384d4dc9")
            };
            Some(Pinned {
                version: "0.13.1",
                url: format!("https://github.com/wagoodman/dive/releases/download/v0.13.1/dive_0.13.1_windows_{asset}.zip"),
                sha256,
                zip_entry: Some("dive.exe"),
            })
        }
        // https://github.com/mthalman/dredge/releases/download/v8.0.0/dredge-8.0.0-win-<arch>.exe.sha256sum
        (ExplorerKind::Dredge, "x86_64" | "aarch64") => {
            let (asset, sha256) = if arch == "x86_64" {
                ("x64", "1a783efb9e3fcea0f10204ffe5017f51f8e0348d42486dd05d17621d067f6053")
            } else {
                ("arm64", "94bdb75ad04be52ab334fe1a9e9ef4399365ed483c938d48648699495697bfc7")
            };
            Some(Pinned { version: "8.0.0", url: format!("https://github.com/mthalman/dredge/releases/download/v8.0.0/dredge-8.0.0-win-{asset}.exe"), sha256, zip_entry: None })
        }
        _ => None,
    }
}

fn this_pc(kind: ExplorerKind) -> Option<Pinned> {
    if cfg!(windows) { pinned(kind, std::env::consts::ARCH) } else { None }
}

/// Dive's and Dredge's downloads are well under this.
const MAX_DOWNLOAD: u64 = 300 << 20;

// ───────────── Finding and installing ─────────────

/// `dive 0.13.1` or `8.0.0+5db93426cc` → the version number.
fn version_of(output: &str) -> Option<String> {
    parse_version(output).map(|v| v.split('+').next().unwrap_or_default().to_string()).filter(|v| !v.is_empty())
}

fn installed(data_dir: &Path, kind: ExplorerKind) -> Option<(PathBuf, bool)> {
    let managed = tools_dir(data_dir).join(exe_name(kind.exe()));
    if managed.is_file() {
        return Some((managed, true));
    }
    let winget = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft").join("WinGet").join("Links").join(exe_name(kind.exe())));
    let fallbacks: Vec<String> = winget.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let fallback_refs: Vec<&str> = fallbacks.iter().map(String::as_str).collect();
    find_executable(kind.exe(), &fallback_refs).map(|p| (p, false))
}

/// Dive and Dredge, installed or not, and whether each can open `backend`'s images.
pub async fn detect(data_dir: &Path, backend: Option<&Backend>) -> Vec<Explorer> {
    let mut found = Vec::new();
    for kind in [ExplorerKind::Dive, ExplorerKind::Dredge] {
        let pinned = this_pc(kind).map(|p| p.version.to_string());
        let opens_local = kind == ExplorerKind::Dive || backend.is_some_and(dredge_reaches);
        let explorer = match installed(data_dir, kind) {
            Some((path, managed)) => {
                let version = crate::engine::cli::run(&path, &["--version".to_string()], Duration::from_secs(20)).await.ok().and_then(|o| version_of(&o));
                Explorer { kind, path: Some(path.to_string_lossy().into_owned()), version, managed, pinned, opens_local }
            }
            None => Explorer { kind, path: None, version: None, managed: false, pinned, opens_local },
        };
        found.push(explorer);
    }
    found
}

/// The executable from a download, checked against its pinned SHA-256 first.
fn unpack(kind: ExplorerKind, pin: &Pinned, bytes: Vec<u8>) -> EngineResult<Vec<u8>> {
    let name = kind.name();
    let actual = sha256_hex(&bytes);
    if actual != pin.sha256 {
        return Err(EngineError::Command {
            message: format!("The {name} download didn't match its published checksum, so Quayside discarded it."),
            detail: Some(format!("expected {}, got {actual}", pin.sha256)),
        });
    }
    let Some(entry) = pin.zip_entry else { return Ok(bytes) };
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| EngineError::Io(e.to_string()))?;
    let file = archive.by_name(entry).map_err(|_| EngineError::Command { message: format!("The {name} download didn't contain {entry}."), detail: None })?;
    let mut exe = Vec::new();
    file.take(MAX_EXECUTABLE + 1).read_to_end(&mut exe)?;
    if exe.len() as u64 > MAX_EXECUTABLE {
        return Err(EngineError::Command { message: format!("{entry} in the {name} download is larger than Quayside allows."), detail: None });
    }
    Ok(exe)
}

/// Downloads the pinned release into Quayside's tools folder, verified against its checksum.
pub async fn install(data_dir: &Path, kind: ExplorerKind, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let name = kind.name();
    let Some(pin) = this_pc(kind) else {
        return Err(EngineError::Unsupported(format!("Install {name} with your package manager, then check again.")));
    };
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {name}."), detail: Some(e.to_string()) };
    log(format!("Downloading {name} {}…", pin.version));
    let response = http()?.get(&pin.url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last_tenth = 0;
    let download = read_capped_with(response, MAX_DOWNLOAD, |received, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            let tenth = received * 10 / total;
            if tenth > last_tenth {
                last_tenth = tenth;
                log(format!("Downloaded {}%", tenth * 10));
            }
        }
    });
    let bytes = tokio::select! {
        bytes = download => bytes.map_err(|e| net(&e))?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let version = pin.version;
    let dir = tools_dir(data_dir);
    // Checking and writing a large executable runs on the blocking pool, off the async workers.
    tokio::task::spawn_blocking(move || -> EngineResult<()> {
        let exe = unpack(kind, &pin, bytes)?;
        fs::create_dir_all(&dir)?;
        let file = exe_name(kind.exe());
        let tmp = dir.join(format!("{file}.download"));
        let result = (|| {
            let mut out = fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut out, &exe)?;
            out.sync_all()?;
            drop(out);
            fs::rename(&tmp, dir.join(&file))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result?;
        // What `programs` checks it against when another account could have changed it.
        crate::programs::record(&dir.join(&file), &sha256_hex(&exe));
        Ok(())
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    log("Checksum verified".into());
    log(format!("{name} {version} is ready"));
    Ok(())
}

/// Removes Quayside's own copy (never one installed another way).
pub fn uninstall(data_dir: &Path, kind: ExplorerKind) -> EngineResult<()> {
    let path = tools_dir(data_dir).join(exe_name(kind.exe()));
    if path.is_file() {
        fs::remove_file(path)?;
    }
    Ok(())
}

// ───────────── Opening an image ─────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreTarget {
    pub reference: String,
    /// The local image's ID; `None` for a registry image.
    pub image_id: Option<String>,
    /// For registry images: `os/arch[/variant]`.
    pub platform: Option<String>,
}

/// How an explorer reaches an image: a registry, an engine Dredge can talk to, or an archive.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Run with these arguments as they are.
    Run(Vec<String>),
    /// Save the image to an archive first; the archive's path follows these arguments.
    Archive(Vec<String>),
}

/// Whether Dredge can reach an engine's images: only Docker Engine on this PC, through the same
/// context the `docker` CLI uses.
fn dredge_reaches(backend: &Backend) -> bool {
    backend.kind == EngineKind::Docker && backend.prefix.is_empty()
}

pub fn plan(kind: ExplorerKind, backend: Option<&Backend>, target: &ExploreTarget) -> EngineResult<Plan> {
    let reference = operand(&target.reference, "image")?;
    match (kind, &target.image_id) {
        (ExplorerKind::Dive, Some(_)) => Ok(Plan::Archive(vec!["--source".into(), "docker-archive".into()])),
        (ExplorerKind::Dive, None) => Err(EngineError::Unsupported("Dive reads images on this PC. Pull the image to open it in Dive.".into())),
        (ExplorerKind::Dredge, Some(id)) => {
            if !backend.is_some_and(dredge_reaches) {
                return Err(EngineError::Unsupported("Dredge reads registry images and Docker Engine's images, not this engine's.".into()));
            }
            let hex = id.strip_prefix("sha256:").unwrap_or(id);
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(EngineError::InvalidInput("That isn't an image ID.".into()));
            }
            Ok(Plan::Run(vec!["image".into(), "explore".into(), format!("docker://sha256:{}", hex.to_ascii_lowercase())]))
        }
        (ExplorerKind::Dredge, None) => {
            let mut args = vec!["image".into(), "explore".into(), reference];
            if let Some(platform) = target.platform.as_deref() {
                let mut parts = platform.split('/');
                if let (Some(os), Some(arch)) = (parts.next(), parts.next()) {
                    args.extend(["--os".into(), operand(os, "platform")?, "--arch".into(), operand(arch, "platform")?]);
                }
            }
            Ok(Plan::Run(args))
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// Opened in Windows Terminal rather than in Quayside.
    pub external: bool,
}

/// Arguments for `wt.exe` that open `exe args` in a new tab. Windows Terminal splits commands at
/// `;`, so those are escaped.
pub fn wt_args(title: &str, exe: &Path, args: &[String]) -> Vec<String> {
    let mut out = vec!["new-tab".to_string(), "--title".into(), title.into(), "--".into(), exe.to_string_lossy().into_owned()];
    out.extend(args.iter().map(|a| a.replace(';', "\\;")));
    out
}

fn windows_terminal() -> Option<PathBuf> {
    let alias = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft").join("WindowsApps").join("wt.exe"));
    // App execution aliases are reparse points that `is_file` can't follow.
    find_executable("wt", &[]).or_else(|| alias.filter(|p| fs::symlink_metadata(p).is_ok()))
}

/// Starts `exe` in Quayside's terminal as `session_id`, or in Windows Terminal when a
/// pseudo-console can't be opened. `on_exit` runs when the session ends (never for Windows
/// Terminal, which outlives Quayside's knowledge of it).
#[allow(clippy::too_many_arguments)]
fn launch(
    app: AppHandle,
    terminals: &Terminals,
    kind: ExplorerKind,
    exe: &Path,
    args: &[String],
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
    on_exit: impl FnOnce() + Send + 'static,
) -> EngineResult<Opened> {
    match open_session(app, terminals, exe, args, session_id, cols, rows, on_event, on_exit) {
        Ok(()) => Ok(Opened { external: false }),
        Err(e) => {
            let Some(wt) = windows_terminal() else { return Err(e) };
            let mut command = std::process::Command::new(wt);
            command.args(wt_args(kind.name(), exe, args)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            command.spawn().map_err(|_| e)?;
            Ok(Opened { external: true })
        }
    }
}

/// Saves a local image where Dive can read it: Quayside's layer cache `tmp` folder, which is
/// swept of anything left behind.
async fn export(app: &AppHandle, backend: &Backend, reference: &str, token: &CancellationToken) -> EngineResult<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = crate::layers::cache_root(app)?.join("tmp");
    fs::create_dir_all(&dir)?;
    let tar = dir.join(format!("{}-dive-{:x}-{}.tar", std::process::id(), now_ms(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let save = backend.args_file_op(&ImageFileOp::Save { references: vec![reference.to_string()], path: tar.to_string_lossy().into_owned() })?;
    match stream_lines(&backend.exe, &save, token.clone(), |_| {}).await {
        Ok(()) => Ok(tar),
        Err(e) => {
            let _ = fs::remove_file(&tar);
            Err(e)
        }
    }
}

/// Opens an image in Dive or Dredge. Saving a local image for Dive is a cancellable job.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn explorer_open(
    app: AppHandle,
    state: State<'_, AppState>,
    terminals: State<'_, Terminals>,
    engine: EngineKind,
    explorer: ExplorerKind,
    target: ExploreTarget,
    job_id: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> EngineResult<Opened> {
    let backend = if target.image_id.is_some() { Some(state.backend_for(engine)?) } else { None };
    let plan = plan(explorer, backend.as_ref(), &target)?;
    let (exe, _) = installed(&state.data_dir(), explorer).ok_or_else(|| EngineError::InvalidInput(format!("Install {} first.", explorer.name())))?;
    match plan {
        Plan::Run(args) => launch(app, &terminals, explorer, &exe, &args, session_id, cols, rows, on_event, || {}),
        Plan::Archive(mut args) => {
            let backend = backend.ok_or_else(|| EngineError::InvalidInput("Choose a local image.".into()))?;
            let token = state.start_job(&job_id)?;
            let saved = export(&app, &backend, &target.reference, &token).await;
            state.finish_job(&job_id);
            let tar = saved?;
            args.push(tar.to_string_lossy().into_owned());
            let cleanup = tar.clone();
            let opened = launch(app, &terminals, explorer, &exe, &args, session_id, cols, rows, on_event, move || {
                let _ = fs::remove_file(&cleanup);
            });
            if opened.is_err() {
                let _ = fs::remove_file(&tar);
            }
            opened
        }
    }
}

#[crate::telemetry::command]
pub async fn explorers_list(state: State<'_, AppState>, engine: Option<EngineKind>) -> EngineResult<Vec<Explorer>> {
    let backend = engine.and_then(|e| state.backend_for(e).ok());
    Ok(detect(&state.data_dir(), backend.as_ref()).await)
}

/// Downloads Dive or Dredge into Quayside's own folder, verified against the release checksum.
#[crate::telemetry::command]
pub async fn explorer_install(state: State<'_, AppState>, explorer: ExplorerKind, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = install(&state.data_dir(), explorer, &token, &mut log).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub fn explorer_uninstall(state: State<'_, AppState>, explorer: ExplorerKind) -> EngineResult<()> {
    uninstall(&state.data_dir(), explorer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(id: &str) -> ExploreTarget {
        ExploreTarget { reference: "node:22-alpine".into(), image_id: Some(id.into()), platform: None }
    }

    #[test]
    fn downloads_are_pinned_per_architecture() {
        for kind in [ExplorerKind::Dive, ExplorerKind::Dredge] {
            for arch in ["x86_64", "aarch64"] {
                let pin = pinned(kind, arch).unwrap();
                assert!(pin.url.starts_with("https://github.com/") && pin.url.contains(pin.version), "{}", pin.url);
                assert!(pin.sha256.len() == 64 && pin.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            }
            assert_eq!(pinned(kind, "x86"), None);
        }
        assert_eq!(pinned(ExplorerKind::Dive, "aarch64").unwrap().url, "https://github.com/wagoodman/dive/releases/download/v0.13.1/dive_0.13.1_windows_arm64.zip");
        assert_eq!(pinned(ExplorerKind::Dredge, "x86_64").unwrap().url, "https://github.com/mthalman/dredge/releases/download/v8.0.0/dredge-8.0.0-win-x64.exe");
    }

    #[test]
    fn downloads_that_dont_match_their_checksum_are_refused() {
        let body = b"not dredge".to_vec();
        let pin = |sha256| Pinned { version: "1", url: String::new(), sha256, zip_entry: None };
        assert!(matches!(unpack(ExplorerKind::Dredge, &pin("0000000000000000000000000000000000000000000000000000000000000000"), body.clone()), Err(EngineError::Command { message, .. }) if message.contains("checksum")));
        let sha = sha256_hex(&body);
        let leaked: &'static str = Box::leak(sha.into_boxed_str());
        assert_eq!(unpack(ExplorerKind::Dredge, &pin(leaked), body.clone()).unwrap(), body);

        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("README.md", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, b"read me").unwrap();
        zip.start_file("dive.exe", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, b"MZ dive").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let sha: &'static str = Box::leak(sha256_hex(&bytes).into_boxed_str());
        let zipped = Pinned { version: "1", url: String::new(), sha256: sha, zip_entry: Some("dive.exe") };
        assert_eq!(unpack(ExplorerKind::Dive, &zipped, bytes.clone()).unwrap(), b"MZ dive");
        let missing = Pinned { zip_entry: Some("other.exe"), ..zipped };
        assert!(unpack(ExplorerKind::Dive, &missing, bytes).is_err());
    }

    #[test]
    fn each_explorer_reads_images_the_way_it_can() {
        let id = format!("sha256:{}", "AB".repeat(32));
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        let docker_in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: vec!["-d".into(), "Ubuntu".into(), "--exec".into(), "docker".into()] };

        assert_eq!(plan(ExplorerKind::Dive, Some(&wslc), &local(&id)).unwrap(), Plan::Archive(vec!["--source".into(), "docker-archive".into()]));
        let remote = ExploreTarget { reference: "mcr.microsoft.com/dotnet/aspnet:10.0".into(), image_id: None, platform: Some("linux/arm64/v8".into()) };
        assert!(matches!(plan(ExplorerKind::Dive, None, &remote), Err(EngineError::Unsupported(_))), "Dive would have to pull");

        assert_eq!(
            plan(ExplorerKind::Dredge, None, &remote).unwrap(),
            Plan::Run(["image", "explore", "mcr.microsoft.com/dotnet/aspnet:10.0", "--os", "linux", "--arch", "arm64"].map(String::from).to_vec())
        );
        assert_eq!(plan(ExplorerKind::Dredge, Some(&docker), &local(&id)).unwrap(), Plan::Run(vec!["image".into(), "explore".into(), format!("docker://sha256:{}", "ab".repeat(32))]));
        for other in [&wslc, &docker_in_wsl] {
            assert!(matches!(plan(ExplorerKind::Dredge, Some(other), &local(&id)), Err(EngineError::Unsupported(_))));
        }
        assert!(plan(ExplorerKind::Dredge, Some(&docker), &local("sha256:../../x")).is_err());
        let flag = ExploreTarget { reference: "--output=x".into(), image_id: None, platform: None };
        assert!(plan(ExplorerKind::Dredge, None, &flag).is_err());
    }

    #[test]
    fn windows_terminal_runs_the_whole_command_in_one_tab() {
        let args = wt_args("Dive", Path::new(r"C:\tools\dive.exe"), &["--source".into(), "docker-archive".into(), r"C:\a;b\x.tar".into()]);
        assert_eq!(args, ["new-tab", "--title", "Dive", "--", r"C:\tools\dive.exe", "--source", "docker-archive", r"C:\a\;b\x.tar"]);
    }

    #[test]
    fn versions_read_from_either_tool() {
        assert_eq!(version_of("dive 0.13.1\n").as_deref(), Some("0.13.1"));
        assert_eq!(version_of("8.0.0+5db93426cc7a573d9fe007c99e2431733cd82cab\n").as_deref(), Some("8.0.0"));
    }
}
