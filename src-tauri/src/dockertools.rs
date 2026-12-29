//! The `docker` CLI with Compose and Buildx, for using Quayside's Docker API endpoint from a
//! terminal, scripts and editors. Optional and opt-in: Quayside fetches pinned releases into its
//! own tools folder, checks each against its SHA-256, and points Docker at the plugins with
//! `cliPluginsExtraDirs` in Docker's `config.json` (nothing goes into Docker's own folders). On
//! Windows it can also add the folder to your user `PATH`.

use crate::telemetry::TimedSend;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::error::{EngineError, EngineResult},
    http::read_capped_with,
    persist,
    security::{MAX_EXECUTABLE, exe_name, http, sha256_hex, tools_dir},
    state::AppState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Cli,
    Compose,
    Buildx,
    /// k3s in containers, for Quayside's cluster on Docker Engine and Podman (`kube::k3d`).
    K3d,
    /// Helm, for installing, upgrading and rolling back charts (`kube::helm`).
    Helm,
    /// Sigstore's cosign, for checking image signatures. Not part of the Docker bundle: it has a
    /// folder of its own and is fetched on its own (`download_cosign`).
    Cosign,
}

impl Tool {
    /// The docker CLI and its plugins, which Settings > Docker CLI installs together.
    const ALL: [Tool; 3] = [Tool::Cli, Tool::Compose, Tool::Buildx];

    fn name(self) -> &'static str {
        match self {
            Tool::Cli => "the docker CLI",
            Tool::Compose => "Docker Compose",
            Tool::Buildx => "Docker Buildx",
            Tool::K3d => "k3d",
            Tool::Helm => "Helm",
            Tool::Cosign => "cosign",
        }
    }

    /// The file name it's installed as.
    fn file(self) -> String {
        exe_name(match self {
            Tool::Cli => "docker",
            Tool::Compose => "docker-compose",
            Tool::Buildx => "docker-buildx",
            Tool::K3d => "k3d",
            Tool::Helm => "helm",
            Tool::Cosign => "cosign",
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Packaging {
    /// The download is the executable.
    Raw,
    Zip(&'static str),
    /// A `.tgz`, with the executable's path inside it.
    Tgz(&'static str),
}

#[derive(Debug, PartialEq)]
pub struct Pinned {
    pub version: &'static str,
    pub url: String,
    pub sha256: &'static str,
    pub packaging: Packaging,
}

const CLI_VERSION: &str = "29.10.2";
const COMPOSE_VERSION: &str = "5.8.1";
const BUILDX_VERSION: &str = "0.39.1";
pub const K3D_VERSION: &str = "5.9.0";
pub const HELM_VERSION: &str = "4.3.3";
pub const COSIGN_VERSION: &str = "3.1.7";

/// `os` and `arch` are `std::env::consts::OS` and `ARCH`. Docker's static archives publish no
/// checksums, so theirs were taken from the downloads when they were pinned; Compose's come from
/// its `checksums.txt`, and Buildx's from its `checksums.txt` (Linux) or the downloads. k3d's come
/// from its release's `checksums.txt`, Helm's from the `.sha256sum` beside each archive on
/// get.helm.sh, and cosign's from its release's `cosign_checksums.txt`.
pub fn pinned(tool: Tool, os: &str, arch: &str) -> Option<Pinned> {
    let arm = match arch {
        "x86_64" => false,
        "aarch64" => true,
        _ => return None,
    };
    let pin = match (tool, os) {
        // k3d has no Windows Arm build; Windows on Arm runs the x64 one.
        (Tool::K3d, "windows") => Pinned {
            version: K3D_VERSION,
            url: format!("https://github.com/k3d-io/k3d/releases/download/v{K3D_VERSION}/k3d-windows-amd64.exe"),
            sha256: "49d0b9c796f5b8ba6f58a1dd5469e8b7b34bf9b6ce9078633eedb2789680a034",
            packaging: Packaging::Raw,
        },
        (Tool::K3d, "linux" | "macos") => {
            let platform = if os == "linux" { "linux" } else { "darwin" };
            let sha256 = match (os, arm) {
                ("linux", false) => "06d8f25bc3a971c4eb29e0ff08429b180402db0f4dec838c9eac427e296800a0",
                ("linux", true) => "03cde5cf23e6e8e67de5a039ecf26e5b85aca82fba3e5d13dadf904cd218a250",
                (_, false) => "b4aabc37534f95b9c764e7823f2df923f50d57600837aa60a06266cce47db732",
                (_, true) => "fe106541d5d0a3f18debcd4d432a16f8c0ce3e6ddc06f8fbb6f696a122313e00",
            };
            Pinned {
                version: K3D_VERSION,
                url: format!("https://github.com/k3d-io/k3d/releases/download/v{K3D_VERSION}/k3d-{platform}-{}", if arm { "arm64" } else { "amd64" }),
                sha256,
                packaging: Packaging::Raw,
            }
        }
        (Tool::Helm, "windows" | "linux" | "macos") => {
            let platform = match os {
                "windows" => "windows",
                "linux" => "linux",
                _ => "darwin",
            };
            let (sha256, packaging) = match (os, arm) {
                ("windows", false) => ("ba71dfd72058f833fdbda342c8679afe934e5685b453c8adb5eea32ed56b8d18", Packaging::Zip("windows-amd64/helm.exe")),
                ("windows", true) => ("1ceedde39647d3ea2a06d1d2af3ef0e9133834400948339243c0032fb6b0a074", Packaging::Zip("windows-arm64/helm.exe")),
                ("linux", false) => ("6cdf79e68da335e67f615c89c9ff090ff4733dbfef5ee8fd5f93ffbdd7460656", Packaging::Tgz("linux-amd64/helm")),
                ("linux", true) => ("4df87b2eb63600185b960efb3eb16524e4cc50a0165555943639fae4ca462637", Packaging::Tgz("linux-arm64/helm")),
                (_, false) => ("5507653dc84c6df03802241446486777b421737ea15cf16f5bc59db8b31244fe", Packaging::Tgz("darwin-amd64/helm")),
                (_, true) => ("f9159afca8952e25e7fd4f9b74b07cb402b11a6c38c5366f930cfd2ef27f5462", Packaging::Tgz("darwin-arm64/helm")),
            };
            let ext = if os == "windows" { "zip" } else { "tar.gz" };
            Pinned {
                version: HELM_VERSION,
                url: format!("https://get.helm.sh/helm-v{HELM_VERSION}-{platform}-{}.{ext}", if arm { "arm64" } else { "amd64" }),
                sha256,
                packaging,
            }
        }
        (Tool::Cli, "windows") => Pinned {
            version: CLI_VERSION,
            url: format!("https://download.docker.com/win/static/stable/{}/docker-{CLI_VERSION}.zip", if arm { "aarch64" } else { "x86_64" }),
            sha256: if arm { "bf703309fa2aa543a3daef7f48803cdae20499567fed6008891fad8e5bad565b" } else { "3438bfa948dbdc580c02d2f8679589a3ff18876192ee5ec999275b27a67b54bf" },
            packaging: Packaging::Zip("docker/docker.exe"),
        },
        (Tool::Cli, "linux" | "macos") => {
            let folder = if os == "linux" { "linux" } else { "mac" };
            let sha256 = match (os, arm) {
                ("linux", false) => "6813af07af22b513006ef8c5a06ce9de8e19342274fdd300999ebd11ef5501d9",
                ("linux", true) => "99b00c61e432feedd1c723fb95c9d8b639e7d46948d527346764f467611d205f",
                (_, false) => "9c6e016313cca6e838e902a8506e3da2aed0ebcbe0f1d40ca483e65e5523a14d",
                (_, true) => "d014808f55a299eb8f61c8c13c47fc673bf8092a92ff87c48b33dc975fe895f6",
            };
            Pinned {
                version: CLI_VERSION,
                url: format!("https://download.docker.com/{folder}/static/stable/{}/docker-{CLI_VERSION}.tgz", if arm { "aarch64" } else { "x86_64" }),
                sha256,
                packaging: Packaging::Tgz("docker/docker"),
            }
        }
        (Tool::Compose, "windows" | "linux" | "macos") => {
            let (platform, ext) = match os {
                "windows" => ("windows", ".exe"),
                "linux" => ("linux", ""),
                _ => ("darwin", ""),
            };
            let sha256 = match (os, arm) {
                ("windows", false) => "7a0e8c884521adfb5dbf7c6250f89172cd7f5cb68ce284c401cc3fe1a116f988",
                ("windows", true) => "b20430bda14878cee26410c1aadd6e0282a44c26f81bad540d7c8c101b4b9139",
                ("linux", false) => "cf2713394ca63900da5d00e0be12045634cea93a504e1ab2f2ae24eed7f2d359",
                ("linux", true) => "e169103deb35aa6633a78eca0a2a0658275d573dd689a33c839c71badfa00cce",
                (_, false) => "59ddcb7f6a077b2b11b361fca4c62a1de20fd44054ec6c98188c9bb993db4fbb",
                (_, true) => "775ddf9cfad37b21a29dd83707481d3806c2a83ed2139bc5f19543857d341d81",
            };
            Pinned {
                version: COMPOSE_VERSION,
                url: format!("https://github.com/docker/compose/releases/download/v{COMPOSE_VERSION}/docker-compose-{platform}-{}{ext}", if arm { "aarch64" } else { "x86_64" }),
                sha256,
                packaging: Packaging::Raw,
            }
        }
        (Tool::Buildx, "windows" | "linux" | "macos") => {
            let (platform, ext) = match os {
                "windows" => ("windows", ".exe"),
                "linux" => ("linux", ""),
                _ => ("darwin", ""),
            };
            let sha256 = match (os, arm) {
                ("windows", false) => "4a665d2c71f6f87a42313cb8847b8e834e2dfb1626a1b57fcdbaacf41a6c8387",
                ("windows", true) => "2edf4093a6eefc56c140a00b781c332e0654591e5952d7f13a8dd8353a9a57e1",
                ("linux", false) => "903090816da68f8bc1a2ff5346dd163a5adacfce4548d003c75df42cd47a9bf4",
                ("linux", true) => "05c88e0f9152825e609a1cdb391faf14d5f94d23d071eaecb87bae69d98da8b8",
                (_, false) => "52f6c18ba57d1d103aaaecd9c38087af124909c83aa8aa66fd6f130fc6c0619d",
                (_, true) => "7a7f10602f0826d36b046e8db012b4cbfaa4ba56f9d2a5d374fe5bb7ae864fc4",
            };
            Pinned {
                version: BUILDX_VERSION,
                url: format!("https://github.com/docker/buildx/releases/download/v{BUILDX_VERSION}/buildx-v{BUILDX_VERSION}.{platform}-{}{ext}", if arm { "arm64" } else { "amd64" }),
                sha256,
                packaging: Packaging::Raw,
            }
        }
        (Tool::Cosign, "windows" | "linux" | "macos") => {
            let (platform, ext) = match os {
                "windows" => ("windows", ".exe"),
                "linux" => ("linux", ""),
                _ => ("darwin", ""),
            };
            // cosign publishes no Windows on Arm build; Windows runs the x64 one under emulation.
            let arch = if arm && os != "windows" { "arm64" } else { "amd64" };
            let sha256 = match (os, arch) {
                ("windows", _) => "be12bfd0f59136ea1c044edbca976a15b448a931239c58e020edc90dd6721695",
                ("linux", "amd64") => "51c91de4d1a42872db0067b48518175e8cb08f6c1d53c21bdc8cb1c552f53afe",
                ("linux", _) => "c84ae4e7cf6e53144927a255cc74f160d737d916332d2e78eec681ec33b90977",
                (_, "amd64") => "95e7b4de8ede9874d7e3550e80ba792341490fa6ad33b8dd704dec9fa86943b6",
                _ => "b631fe3891235e5359c0564b789b958862b36cb16ef476954caac7e57c150522",
            };
            Pinned {
                version: COSIGN_VERSION,
                url: format!("https://github.com/sigstore/cosign/releases/download/v{COSIGN_VERSION}/cosign-{platform}-{arch}{ext}"),
                sha256,
                packaging: Packaging::Raw,
            }
        }
        _ => return None,
    };
    Some(pin)
}

fn this_pc(tool: Tool) -> Option<Pinned> {
    pinned(tool, std::env::consts::OS, std::env::consts::ARCH)
}

/// Docker's archives are about 50–75 MB, Compose and Buildx about 70 MB each.
const MAX_DOWNLOAD: u64 = 300 << 20;

pub fn bin_dir(data_dir: &Path) -> PathBuf {
    tools_dir(data_dir).join("docker")
}

fn plugins_dir(data_dir: &Path) -> PathBuf {
    bin_dir(data_dir).join("cli-plugins")
}

/// Where the installed CLI is, if it is.
#[cfg(all(test, windows))]
pub fn installed_cli(data_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let cli = path_of(data_dir, Tool::Cli);
    Tool::ALL.iter().all(|t| path_of(data_dir, *t).is_file()).then(|| (cli, plugins_dir(data_dir)))
}

/// The docker CLI, when Quayside has it. Apple's containers are driven with it.
pub fn cli_path(data_dir: &Path) -> Option<PathBuf> {
    Some(path_of(data_dir, Tool::Cli)).filter(|p| p.is_file())
}

/// The docker CLI and its plugin folder, when Quayside has them, with Compose. Extensions run
/// their backends and commands with it.
pub fn cli_with_compose(data_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    [Tool::Cli, Tool::Compose].iter().all(|t| path_of(data_dir, *t).is_file()).then(|| (path_of(data_dir, Tool::Cli), plugins_dir(data_dir)))
}

fn path_of(data_dir: &Path, tool: Tool) -> PathBuf {
    match tool {
        Tool::Cli | Tool::K3d | Tool::Helm => bin_dir(data_dir).join(tool.file()),
        Tool::Compose | Tool::Buildx => plugins_dir(data_dir).join(tool.file()),
        Tool::Cosign => cosign_dir(data_dir).join(tool.file()),
    }
}

/// cosign's folder in Quayside's tools folder: its executable, and the Sigstore trust root it
/// keeps (`TUF_ROOT`), so it writes nothing in your home folder.
pub fn cosign_dir(data_dir: &Path) -> PathBuf {
    tools_dir(data_dir).join("cosign")
}

/// Quayside's own copy of cosign, when it has fetched one.
pub fn cosign_installed(data_dir: &Path) -> Option<PathBuf> {
    Some(path_of(data_dir, Tool::Cosign)).filter(|p| p.is_file())
}

/// The cosign release Quayside fetches for this computer, if there's one.
pub fn cosign_pinned() -> Option<&'static str> {
    this_pc(Tool::Cosign).map(|p| p.version)
}

/// Fetches the pinned cosign into its folder, checked against its SHA-256.
pub async fn download_cosign(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    download_tools(data_dir, &[Tool::Cosign], token, log).await
}

/// Removes Quayside's copy of cosign and its trust root.
pub fn remove_cosign(data_dir: &Path) -> EngineResult<()> {
    let dir = cosign_dir(data_dir);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    tool: Tool,
    installed: bool,
    pinned: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    tools: Vec<ToolStatus>,
    /// Where the `docker` CLI lives.
    dir: String,
    /// Docker finds the plugins (`cliPluginsExtraDirs`).
    plugins_linked: bool,
    /// The folder is on the user's `PATH` (Windows), so new terminals find `docker`.
    on_path: bool,
    /// Quayside can change the user's `PATH` itself (Windows only).
    can_edit_path: bool,
    /// A `docker` that isn't Quayside's, found on `PATH`.
    other_docker: Option<String>,
}

fn docker_config_file() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DOCKER_CONFIG").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("config.json"));
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".docker").join("config.json"))
}

fn read_config(file: &Path) -> EngineResult<Option<Value>> {
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| EngineError::Io(format!("{} isn't valid JSON, so Quayside left it alone: {e}", file.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(EngineError::Io(e.to_string())),
    }
}

/// Docker's `config.json` with `dir` added to (or removed from) `cliPluginsExtraDirs`, keeping the
/// rest. `None` when nothing changes.
pub fn with_plugin_dir(config: Option<Value>, dir: &str, add: bool) -> Option<Value> {
    let mut config = match config {
        Some(Value::Object(map)) => map,
        _ if !add => return None,
        _ => serde_json::Map::new(),
    };
    let mut dirs: Vec<Value> = config.get("cliPluginsExtraDirs").and_then(Value::as_array).cloned().unwrap_or_default();
    let present = dirs.iter().any(|d| d.as_str() == Some(dir));
    match (add, present) {
        (true, true) | (false, false) => return None,
        (true, false) => dirs.push(Value::String(dir.to_string())),
        (false, true) => dirs.retain(|d| d.as_str() != Some(dir)),
    }
    if dirs.is_empty() {
        config.remove("cliPluginsExtraDirs");
    } else {
        config.insert("cliPluginsExtraDirs".into(), Value::Array(dirs));
    }
    Some(Value::Object(config))
}

fn link_plugins(data_dir: &Path, add: bool) -> EngineResult<()> {
    let Some(file) = docker_config_file() else { return Ok(()) };
    let dir = plugins_dir(data_dir).display().to_string();
    if let Some(next) = with_plugin_dir(read_config(&file)?, &dir, add) {
        persist::write_json(&file, &next).map_err(|e| EngineError::Io(format!("Couldn't update {}: {e}", file.display())))?;
    }
    Ok(())
}

fn plugins_linked(data_dir: &Path) -> bool {
    let dir = plugins_dir(data_dir).display().to_string();
    docker_config_file().and_then(|f| read_config(&f).ok().flatten()).is_some_and(|c| with_plugin_dir(Some(c), &dir, true).is_none())
}

/// A `PATH` value with `dir` added at the end or removed (compared case-insensitively on
/// Windows). `None` when nothing changes.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn with_path_entry(path: &str, dir: &str, add: bool, separator: char) -> Option<String> {
    let same = |a: &str| if separator == ';' { a.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\')) } else { a.trim_end_matches('/') == dir.trim_end_matches('/') };
    let entries: Vec<&str> = path.split(separator).filter(|e| !e.is_empty()).collect();
    let present = entries.iter().any(|e| same(e));
    match (add, present) {
        (true, false) => Some(entries.into_iter().chain(std::iter::once(dir)).collect::<Vec<_>>().join(&separator.to_string())),
        (false, true) => Some(entries.into_iter().filter(|e| !same(e)).collect::<Vec<_>>().join(&separator.to_string())),
        _ => None,
    }
}

#[cfg(windows)]
pub(crate) mod user_path {
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_CURRENT_USER, REG_EXPAND_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW},
        UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// The user's own `PATH` (not the system's), unexpanded.
    pub fn read() -> std::io::Result<String> {
        let (key, name) = (wide("Environment"), wide("Path"));
        let mut size = 0u32;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        // SAFETY: a null buffer asks for the size.
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
        if status != ERROR_SUCCESS {
            return if status == 2 { Ok(String::new()) } else { Err(std::io::Error::from_raw_os_error(status as i32)) };
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: `buf` holds `size` bytes.
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), flags, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn write(value: &str) -> std::io::Result<()> {
        let (key, name, data) = (wide("Environment"), wide("Path"), wide(value));
        // SAFETY: all strings are NUL-terminated and outlive the call.
        let status = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_EXPAND_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
        let env = wide("Environment");
        // Tells Explorer, and the terminals it starts, that the environment changed.
        // SAFETY: `env` is NUL-terminated and outlives the call; the result pointer may be null.
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, env.as_ptr() as isize, SMTO_ABORTIFHUNG, 3000, std::ptr::null_mut()) };
        Ok(())
    }
}

fn on_path(data_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        let dir = bin_dir(data_dir).display().to_string();
        user_path::read().is_ok_and(|p| with_path_entry(&p, &dir, true, ';').is_none())
    }
    #[cfg(not(windows))]
    {
        let dir = bin_dir(data_dir);
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == dir))
    }
}

pub fn status(data_dir: &Path) -> Status {
    let other = crate::engine::cli::find_executable("docker", &[]).filter(|p| !p.starts_with(bin_dir(data_dir)));
    Status {
        tools: Tool::ALL.iter().map(|&tool| ToolStatus { tool, installed: path_of(data_dir, tool).is_file(), pinned: this_pc(tool).map(|p| p.version) }).collect(),
        dir: bin_dir(data_dir).display().to_string(),
        plugins_linked: plugins_linked(data_dir),
        on_path: on_path(data_dir),
        can_edit_path: cfg!(windows),
        other_docker: other.map(|p| crate::flatpak::for_host(&p).display().to_string()),
    }
}

fn unpack(tool: Tool, pin: &Pinned, bytes: Vec<u8>) -> EngineResult<Vec<u8>> {
    let name = tool.name();
    let actual = sha256_hex(&bytes);
    if actual != pin.sha256 {
        return Err(EngineError::Command {
            message: format!("The download of {name} didn't match its pinned checksum, so Quayside discarded it."),
            detail: Some(format!("expected {}, got {actual}", pin.sha256)),
        });
    }
    let too_big = |entry: &str| EngineError::Command { message: format!("{entry} in the download of {name} is larger than Quayside allows."), detail: None };
    let missing = |entry: &str| EngineError::Command { message: format!("The download of {name} didn't contain {entry}."), detail: None };
    match pin.packaging {
        Packaging::Raw => Ok(bytes),
        Packaging::Zip(entry) => {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| EngineError::Io(e.to_string()))?;
            let file = archive.by_name(entry).map_err(|_| missing(entry))?;
            let mut exe = Vec::new();
            file.take(MAX_EXECUTABLE + 1).read_to_end(&mut exe)?;
            if exe.len() as u64 > MAX_EXECUTABLE {
                return Err(too_big(entry));
            }
            Ok(exe)
        }
        Packaging::Tgz(entry) => {
            let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(bytes)));
            for file in archive.entries()? {
                let file = file?;
                if file.path()?.to_string_lossy().trim_start_matches("./") == entry {
                    let mut exe = Vec::new();
                    file.take(MAX_EXECUTABLE + 1).read_to_end(&mut exe)?;
                    if exe.len() as u64 > MAX_EXECUTABLE {
                        return Err(too_big(entry));
                    }
                    return Ok(exe);
                }
            }
            Err(missing(entry))
        }
    }
}

pub(crate) fn write_executable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("download");
    let result = (|| {
        let mut out = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut out, bytes)?;
        out.sync_all()?;
        drop(out);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Downloads all three, verified, then links the plugins.
pub async fn install(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    download(data_dir, token, log).await?;
    link_plugins(data_dir, true)?;
    log("Docker finds Compose and Buildx through cliPluginsExtraDirs in its config.json".into());
    Ok(())
}

/// Downloads the CLI and both plugins into Quayside's tools folder, each verified.
pub async fn download(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    download_tools(data_dir, &Tool::ALL, token, log).await
}

/// Downloads only the CLI, which is all Apple's containers need.
pub async fn download_cli(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    download_tools(data_dir, &[Tool::Cli], token, log).await
}

async fn download_tools(data_dir: &Path, tools: &[Tool], token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    for &tool in tools {
        let Some(pin) = this_pc(tool) else {
            return Err(EngineError::Unsupported(format!(
                "Quayside has no download of {} for this PC. Install Docker's CLI with your package manager.",
                tool.name()
            )));
        };
        fetch_tool(tool, pin, path_of(data_dir, tool), token, log).await?;
    }
    Ok(())
}

/// Downloads one pinned tool to `target`, checked against its SHA-256 and unpacked off the async
/// workers. A `.pin` file beside it records which download it came from.
async fn fetch_tool(tool: Tool, pin: Pinned, target: PathBuf, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let name = tool.name();
    let bytes = download_pinned(name, &pin, token, log).await?;
    let version = pin.version;
    // Checking and unpacking runs on the blocking pool, off the async workers the window uses.
    tokio::task::spawn_blocking(move || -> EngineResult<()> {
        let sha256 = pin.sha256;
        let exe = unpack(tool, &pin, bytes)?;
        write_executable(&target, &exe)?;
        fs::write(pin_file(&target), sha256)?;
        // What `programs` checks it against when another account could have changed it.
        crate::programs::record(&target, &sha256_hex(&exe));
        Ok(())
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    log(format!("{name} {version} verified and installed"));
    Ok(())
}

/// A pinned download's bytes, with its progress in tenths, or `Cancelled` once `token` is. An
/// offline bundle's copy of the same file is used instead when there is one.
async fn download_pinned(name: &str, pin: &Pinned, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<Vec<u8>> {
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {name}."), detail: Some(e.to_string()) };
    // An offline bundle may have put this exact download here already.
    if let Some(bytes) = crate::org::bundle::cached(pin.sha256) {
        log(format!("Using {name} {} from an offline bundle", pin.version));
        return Ok(bytes);
    }
    log(format!("Downloading {name} {}…", pin.version));
    let response = http()?.get(crate::org::mirror::url(&pin.url)).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last_tenth = 0;
    let download = read_capped_with(response, MAX_DOWNLOAD, |received, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            let tenth = received * 10 / total;
            if tenth > last_tenth {
                last_tenth = tenth;
                log(format!("{name}: {}%", tenth * 10));
            }
        }
    });
    tokio::select! {
        bytes = download => bytes.map_err(|e| net(&e)),
        () = token.cancelled() => Err(EngineError::Cancelled),
    }
}

/// The Windows engine's programs inside Docker's static Windows zip, which is the docker CLI's own
/// download, so one pin covers both. Each SHA-256 was taken from the unpacked zip when it was
/// pinned, and is checked again when Quayside unpacks it and by the administrator step that copies
/// the engine into Program Files (`engine::windows::setup`).
pub fn windows_engine_pins(arch: &str) -> Option<[(&'static str, &'static str); 3]> {
    Some(match arch {
        "x86_64" => [
            ("docker.exe", "d58d66ec686881d41e15250569eb7054b108477d0be4fe9dbe7db6b3d17d1eaa"),
            ("dockerd.exe", "0d702ccb43a33d9dc6671e513194aa31cdaedb2a2661f0ae17910636a3defed2"),
            ("containerd-shim-runhcs-v1.exe", "9f11959e036cd19a9df721347f993ab372949b34ac370d9c7d83ccb6f4db815b"),
        ],
        "aarch64" => [
            ("docker.exe", "46142b7b778df5126883b543bc293f198128345985a479faa203a51505ac562b"),
            ("dockerd.exe", "c48ebe97eec73f65106ed1e3cb4fb19867d95682803a59ae00a7b0cc8e5ded1f"),
            ("containerd-shim-runhcs-v1.exe", "7418ddc1370b2a8aef7688b8061954909d4a4c145f294292e0bddc95f35c7868"),
        ],
        _ => return None,
    })
}

/// The Docker version the Windows engine installs.
pub fn windows_engine_version() -> &'static str {
    CLI_VERSION
}

/// Docker's Windows zip, which holds the engine: its URL, size limit and SHA-256 for this PC.
pub fn windows_engine_download(arch: &str) -> Option<Pinned> {
    pinned(Tool::Cli, "windows", arch)
}

/// Whether `dir` holds the pinned engine programs for `arch`, each from the pinned download.
pub fn windows_engine_current(dir: &Path, arch: &str) -> bool {
    windows_engine_pins(arch).is_some_and(|pins| {
        pins.iter().all(|(file, sha256)| {
            let path = dir.join(file);
            path.is_file() && fs::read_to_string(pin_file(&path)).is_ok_and(|s| s.trim() == *sha256)
        })
    })
}

/// A writer that hashes what passes through it.
struct Hashing<W: std::io::Write> {
    inner: W,
    hasher: sha2::Sha256,
    len: u64,
}

impl<W: std::io::Write> std::io::Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        sha2::Digest::update(&mut self.hasher, &buf[..n]);
        self.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Unpacks `docker/<file>` for each pin from Docker's Windows zip into `dir`, hashing each as it's
/// written: a file that doesn't match its pin is deleted and stops the rest, naming both hashes.
pub fn unpack_windows_engine(zip: Vec<u8>, pins: &[(&str, &str)], dir: &Path) -> EngineResult<()> {
    fs::create_dir_all(dir)?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| EngineError::Io(e.to_string()))?;
    for (file, sha256) in pins {
        let entry = format!("docker/{file}");
        let source = archive
            .by_name(&entry)
            .map_err(|_| EngineError::Command { message: format!("Docker's Windows download didn't contain {entry}."), detail: None })?;
        let target = dir.join(file);
        let tmp = target.with_extension("download");
        let mut out = Hashing { inner: fs::File::create(&tmp)?, hasher: sha2::Sha256::default(), len: 0 };
        let copied = std::io::copy(&mut source.take(MAX_EXECUTABLE + 1), &mut out).and_then(|_| out.inner.sync_all());
        let Hashing { inner, hasher, len } = out;
        // Windows can't delete a file that's still open.
        drop(inner);
        let actual: String = sha2::Digest::finalize(hasher).iter().map(|b| format!("{b:02x}")).collect();
        let problem = match copied {
            Err(e) => Some(EngineError::from(e)),
            Ok(()) if len > MAX_EXECUTABLE => {
                Some(EngineError::Command { message: format!("{entry} in Docker's Windows download is larger than Quayside allows."), detail: None })
            }
            Ok(()) if actual != *sha256 => Some(EngineError::Command {
                message: format!("{file} in Docker's Windows download didn't match its pinned checksum, so Quayside discarded it."),
                detail: Some(format!("expected {sha256}, got {actual}")),
            }),
            Ok(()) => None,
        };
        if let Some(problem) = problem {
            let _ = fs::remove_file(&tmp);
            return Err(problem);
        }
        // A running program can be renamed but not replaced, and Quayside may be running the old
        // docker.exe for the engine's events right now.
        let old = target.with_extension("old");
        if target.exists() {
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&target, &old);
        }
        fs::rename(&tmp, &target)?;
        let _ = fs::remove_file(&old);
        fs::write(pin_file(&target), sha256)?;
    }
    Ok(())
}

/// Downloads Docker's Windows zip for `arch` once, checks it against its pin, and unpacks the
/// Windows engine's programs into `dir`, each checked against its own.
pub async fn download_windows_engine(dir: &Path, arch: &str, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let (Some(pin), Some(pins)) = (windows_engine_download(arch), windows_engine_pins(arch)) else {
        return Err(EngineError::Unsupported("Docker publishes its Windows engine for x64 and Arm64 PCs only.".into()));
    };
    let name = "Docker's Windows engine";
    let zip = download_pinned(name, &pin, token, log).await?;
    let actual = sha256_hex(&zip);
    if actual != pin.sha256 {
        return Err(EngineError::Command {
            message: format!("The download of {name} didn't match its pinned checksum, so Quayside discarded it."),
            detail: Some(format!("expected {}, got {actual}", pin.sha256)),
        });
    }
    log(format!("{name} {} matches its pinned SHA-256. Unpacking…", pin.version));
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || unpack_windows_engine(zip, &pins, &dir)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    log(format!("{name} {} unpacked and each program checked", pin.version));
    Ok(())
}

fn pin_file(exe: &Path) -> PathBuf {
    exe.with_extension("pin")
}

/// Whether the copy at `exe` came from `pin`'s download.
fn is_current(exe: &Path, pin: &Pinned) -> bool {
    exe.is_file() && fs::read_to_string(pin_file(exe)).is_ok_and(|s| s.trim() == pin.sha256)
}

/// Where Quayside keeps its copy of k3d or Helm: beside the docker CLI and kubectl.
pub fn kube_tool_path(data_dir: &Path, tool: Tool) -> PathBuf {
    path_of(data_dir, tool)
}

/// The Linux k3d that runs inside a WSL distro, for Docker Engine there.
pub fn linux_k3d_path(data_dir: &Path) -> PathBuf {
    bin_dir(data_dir).join("linux").join("k3d")
}

/// Quayside's copy of k3d or Helm at the pinned version, downloading it first when it's missing or
/// older. `linux` gets the Linux k3d for a WSL distro instead of this PC's own.
pub async fn ensure_kube_tool(
    data_dir: &Path,
    tool: Tool,
    linux: bool,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<PathBuf> {
    let (pin, target) =
        if linux { (pinned(tool, "linux", std::env::consts::ARCH), linux_k3d_path(data_dir)) } else { (this_pc(tool), path_of(data_dir, tool)) };
    let Some(pin) = pin else {
        return Err(EngineError::Unsupported(format!("Quayside has no download of {} for this PC.", tool.name())));
    };
    if is_current(&target, &pin) {
        return Ok(target);
    }
    fetch_tool(tool, pin, target.clone(), token, log).await?;
    Ok(target)
}

/// Whether Quayside's copy of k3d or Helm is here at the pinned version.
pub fn kube_tool_current(data_dir: &Path, tool: Tool) -> bool {
    this_pc(tool).is_some_and(|pin| is_current(&path_of(data_dir, tool), &pin))
}

/// Removes Quayside's copies, the plugin link and the `PATH` entry.
pub fn uninstall(data_dir: &Path) -> EngineResult<()> {
    link_plugins(data_dir, false)?;
    set_on_path(data_dir, false)?;
    let dir = bin_dir(data_dir);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

pub fn set_on_path(data_dir: &Path, add: bool) -> EngineResult<()> {
    #[cfg(windows)]
    {
        let dir = bin_dir(data_dir).display().to_string();
        let current = user_path::read().map_err(|e| EngineError::Io(format!("Couldn't read your PATH: {e}")))?;
        if let Some(next) = with_path_entry(&current, &dir, add, ';') {
            user_path::write(&next).map_err(|e| EngineError::Io(format!("Couldn't update your PATH: {e}")))?;
        }
        // Terminals Quayside opens from now on see the change too.
        if let Some(process) = std::env::var_os("PATH").map(|p| p.to_string_lossy().into_owned())
            && let Some(next) = with_path_entry(&process, &dir, add, ';')
        {
            // SAFETY: Quayside's own threads read PATH only when starting processes.
            unsafe { std::env::set_var("PATH", next) };
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (data_dir, add);
        if add { Err(EngineError::Unsupported("Add the folder to PATH in your shell's profile.".into())) } else { Ok(()) }
    }
}

/// Docker's `config.json` with the plugin folder `old` swapped for `new`. `None` when it didn't
/// list `old`, so Quayside never links plugins you hadn't.
pub fn with_moved_plugin_dir(config: Option<Value>, old: &str, new: &str) -> Option<Value> {
    let without = with_plugin_dir(config, old, false)?;
    Some(with_plugin_dir(Some(without.clone()), new, true).unwrap_or(without))
}

/// A `PATH` value with `old` swapped for `new`. `None` when `old` wasn't on it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn with_moved_path_entry(path: &str, old: &str, new: &str, separator: char) -> Option<String> {
    let without = with_path_entry(path, old, false, separator)?;
    Some(with_path_entry(&without, new, true, separator).unwrap_or(without))
}

/// After Quayside's tools folder moves from `old_tools` to `new_tools`, points Docker's
/// `cliPluginsExtraDirs` and the user's `PATH` at the new copy wherever they named the old one.
pub fn follow_move(old_tools: &Path, new_tools: &Path) -> EngineResult<()> {
    let (old, new) = (old_tools.join("docker"), new_tools.join("docker"));
    if let Some(file) = docker_config_file() {
        let (old_plugins, new_plugins) = (old.join("cli-plugins").display().to_string(), new.join("cli-plugins").display().to_string());
        if let Some(next) = with_moved_plugin_dir(read_config(&file)?, &old_plugins, &new_plugins) {
            persist::write_json(&file, &next).map_err(|e| EngineError::Io(format!("Couldn't update {}: {e}", file.display())))?;
        }
    }
    #[cfg(windows)]
    {
        let (old, new) = (old.display().to_string(), new.display().to_string());
        let current = user_path::read().map_err(|e| EngineError::Io(format!("Couldn't read your PATH: {e}")))?;
        if let Some(next) = with_moved_path_entry(&current, &old, &new, ';') {
            user_path::write(&next).map_err(|e| EngineError::Io(format!("Couldn't update your PATH: {e}")))?;
        }
        if let Some(process) = std::env::var_os("PATH").map(|p| p.to_string_lossy().into_owned())
            && let Some(next) = with_moved_path_entry(&process, &old, &new, ';')
        {
            // SAFETY: Quayside's own threads read PATH only when starting processes.
            unsafe { std::env::set_var("PATH", next) };
        }
    }
    Ok(())
}

#[crate::telemetry::command]
pub fn docker_tools_status(state: State<'_, AppState>) -> Status {
    status(&state.data_dir())
}

#[crate::telemetry::command]
pub async fn docker_tools_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<Status> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = tokio::time::timeout(Duration::from_secs(1800), install(&state.data_dir(), &token, &mut log)).await.unwrap_or(Err(EngineError::Timeout(1800)));
    state.finish_job(&job_id);
    result.map(|()| status(&state.data_dir()))
}

#[crate::telemetry::command]
pub fn docker_tools_uninstall(state: State<'_, AppState>) -> EngineResult<Status> {
    uninstall(&state.data_dir())?;
    Ok(status(&state.data_dir()))
}

#[crate::telemetry::command]
pub fn docker_tools_path(state: State<'_, AppState>, add: bool) -> EngineResult<Status> {
    set_on_path(&state.data_dir(), add)?;
    Ok(status(&state.data_dir()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_platform_has_pinned_downloads() {
        for tool in Tool::ALL {
            for os in ["windows", "linux", "macos"] {
                for arch in ["x86_64", "aarch64"] {
                    let pin = pinned(tool, os, arch).unwrap_or_else(|| panic!("{tool:?} {os} {arch}"));
                    assert!(pin.url.starts_with("https://") && pin.url.contains(pin.version), "{}", pin.url);
                    assert!(pin.sha256.len() == 64 && pin.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
                }
            }
            assert_eq!(pinned(tool, "windows", "x86"), None);
        }
        assert_eq!(pinned(Tool::Cli, "windows", "x86_64").unwrap().url, "https://download.docker.com/win/static/stable/x86_64/docker-29.10.2.zip");
        assert_eq!(pinned(Tool::Compose, "macos", "aarch64").unwrap().url, "https://github.com/docker/compose/releases/download/v5.8.1/docker-compose-darwin-aarch64");
        assert_eq!(pinned(Tool::Buildx, "windows", "aarch64").unwrap().url, "https://github.com/docker/buildx/releases/download/v0.39.1/buildx-v0.39.1.windows-arm64.exe");
    }

    #[test]
    fn k3d_and_helm_are_pinned_for_every_platform() {
        for tool in [Tool::K3d, Tool::Helm] {
            for os in ["windows", "linux", "macos"] {
                for arch in ["x86_64", "aarch64"] {
                    let pin = pinned(tool, os, arch).unwrap_or_else(|| panic!("{tool:?} {os} {arch}"));
                    assert!(pin.url.starts_with("https://") && pin.url.contains(pin.version), "{}", pin.url);
                    assert!(pin.sha256.len() == 64 && pin.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
                }
            }
        }
        assert_eq!(
            pinned(Tool::K3d, "windows", "aarch64").unwrap().url,
            "https://github.com/k3d-io/k3d/releases/download/v5.9.0/k3d-windows-amd64.exe",
            "Windows on Arm runs the x64 k3d"
        );
        assert_eq!(pinned(Tool::K3d, "macos", "aarch64").unwrap().url, "https://github.com/k3d-io/k3d/releases/download/v5.9.0/k3d-darwin-arm64");
        let helm = pinned(Tool::Helm, "windows", "x86_64").unwrap();
        assert_eq!((helm.url.as_str(), helm.packaging), ("https://get.helm.sh/helm-v4.3.3-windows-amd64.zip", Packaging::Zip("windows-amd64/helm.exe")));
        assert_eq!(pinned(Tool::Helm, "linux", "aarch64").unwrap().packaging, Packaging::Tgz("linux-arm64/helm"));
        assert!(!Tool::ALL.contains(&Tool::K3d) && !Tool::ALL.contains(&Tool::Helm), "the docker CLI's install leaves them to Kubernetes");
    }

    #[test]
    fn a_copy_from_another_download_is_replaced() {
        let dir = std::env::temp_dir().join(format!("quayside-pin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let exe = dir.join(exe_name("helm"));
        let pin = pinned(Tool::Helm, "linux", "x86_64").unwrap();
        assert!(!is_current(&exe, &pin), "missing");
        write_executable(&exe, b"helm").unwrap();
        assert!(!is_current(&exe, &pin), "no record of where it came from");
        fs::write(pin_file(&exe), "0000").unwrap();
        assert!(!is_current(&exe, &pin), "an older pin");
        fs::write(pin_file(&exe), pin.sha256).unwrap();
        assert!(is_current(&exe, &pin));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tampered_download_is_refused() {
        let pin = Pinned { version: "1", url: String::new(), sha256: "00", packaging: Packaging::Raw };
        assert!(unpack(Tool::Compose, &pin, b"evil".to_vec()).unwrap_err().to_string().contains("checksum"));
        let good = Pinned { version: "1", url: String::new(), sha256: Box::leak(sha256_hex(b"ok").into_boxed_str()), packaging: Packaging::Raw };
        assert_eq!(unpack(Tool::Compose, &good, b"ok".to_vec()).unwrap(), b"ok");
    }

    #[test]
    fn tgz_archives_give_up_the_cli() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o755);
        tar.append_data(&mut header, "docker/docker", &b"elf"[..]).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar.into_inner().unwrap()).unwrap();
        let bytes = gz.finish().unwrap();
        let pin = Pinned { version: "1", url: String::new(), sha256: Box::leak(sha256_hex(&bytes).into_boxed_str()), packaging: Packaging::Tgz("docker/docker") };
        assert_eq!(unpack(Tool::Cli, &pin, bytes).unwrap(), b"elf");
    }

    #[test]
    fn plugins_are_linked_without_touching_the_rest_of_the_config() {
        let config = json!({"auths": {"ghcr.io": {}}, "cliPluginsExtraDirs": ["/other"]});
        let linked = with_plugin_dir(Some(config.clone()), "/q/cli-plugins", true).unwrap();
        assert_eq!(linked, json!({"auths": {"ghcr.io": {}}, "cliPluginsExtraDirs": ["/other", "/q/cli-plugins"]}));
        assert_eq!(with_plugin_dir(Some(linked.clone()), "/q/cli-plugins", true), None);
        assert_eq!(with_plugin_dir(Some(linked), "/q/cli-plugins", false).unwrap(), config);
        assert_eq!(with_plugin_dir(None, "/q", true).unwrap(), json!({"cliPluginsExtraDirs": ["/q"]}));
        assert_eq!(with_plugin_dir(None, "/q", false), None);
        assert_eq!(with_plugin_dir(Some(json!({"cliPluginsExtraDirs": ["/q"]})), "/q", false).unwrap(), json!({}));
    }

    #[test]
    fn path_entries_are_added_once_and_removed_cleanly() {
        let dir = r"C:\Users\me\AppData\Roaming\dev.quayside\tools\docker";
        assert_eq!(with_path_entry(r"C:\bin;%USERPROFILE%\go\bin", dir, true, ';').unwrap(), format!(r"C:\bin;%USERPROFILE%\go\bin;{dir}"));
        assert_eq!(with_path_entry(&format!(r"C:\bin;{}\", dir.to_uppercase()), dir, true, ';'), None);
        assert_eq!(with_path_entry(&format!(r"C:\bin;{dir};D:\x"), dir, false, ';').unwrap(), r"C:\bin;D:\x");
        assert_eq!(with_path_entry("", dir, true, ';').unwrap(), dir);
        assert_eq!(with_path_entry("/usr/bin:/q/docker", "/q/docker", true, ':'), None);
    }

    #[test]
    fn a_moved_tools_folder_takes_its_links_along() {
        let config = json!({"auths": {}, "cliPluginsExtraDirs": ["/other", "/old/cli-plugins"]});
        assert_eq!(with_moved_plugin_dir(Some(config), "/old/cli-plugins", "/new/cli-plugins").unwrap(), json!({"auths": {}, "cliPluginsExtraDirs": ["/other", "/new/cli-plugins"]}));
        assert_eq!(with_moved_plugin_dir(Some(json!({"cliPluginsExtraDirs": ["/other"]})), "/old/cli-plugins", "/new/cli-plugins"), None, "plugins never linked stay unlinked");
        assert_eq!(with_moved_path_entry(r"C:\bin;C:\old\docker", r"C:\old\docker", r"D:\new\docker", ';').unwrap(), r"C:\bin;D:\new\docker");
        assert_eq!(with_moved_path_entry(r"C:\bin", r"C:\old\docker", r"D:\new\docker", ';'), None);
    }

    #[test]
    fn cosign_is_pinned_for_every_platform_with_its_published_checksums() {
        let mut seen = std::collections::BTreeSet::new();
        for os in ["windows", "linux", "macos"] {
            for arch in ["x86_64", "aarch64"] {
                let pin = pinned(Tool::Cosign, os, arch).unwrap_or_else(|| panic!("cosign {os} {arch}"));
                assert!(pin.url.starts_with("https://github.com/sigstore/cosign/releases/download/v3.1.7/cosign-"), "{}", pin.url);
                assert_eq!(pin.packaging, Packaging::Raw);
                seen.insert(pin.sha256);
            }
        }
        assert_eq!(seen.len(), 5, "five builds: Windows on Arm runs the x64 one");
        assert_eq!(pinned(Tool::Cosign, "windows", "aarch64").unwrap().url, pinned(Tool::Cosign, "windows", "x86_64").unwrap().url);
        assert!(pinned(Tool::Cosign, "macos", "aarch64").unwrap().url.ends_with("cosign-darwin-arm64"));
        assert!(!Tool::ALL.contains(&Tool::Cosign), "cosign isn't part of the Docker bundle");
        let data = Path::new("data");
        assert_eq!(path_of(data, Tool::Cosign), tools_dir(data).join("cosign").join(exe_name("cosign")));
    }
}
