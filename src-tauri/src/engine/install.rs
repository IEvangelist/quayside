//! Installing and updating engines, only ever from an explicit user action:
//!
//! - WSL Containers ships with WSL: `wsl --install --no-distribution`, or `wsl --update`.
//! - Podman: its Windows installer from the GitHub release, checked against the release's
//!   `shasums` before it runs. Windows asks for permission, as with any installer.
//! - Docker Engine: Docker's own packages inside a WSL distro, as root, through Docker's apt or dnf
//!   repository. A PC without a distro gets Ubuntu first.

use crate::telemetry::TimedSend;
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    time::Duration,
};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::{
    Detection, cli, docker,
    error::{EngineError, EngineResult},
    model::EngineKind,
    strings,
    versions::{self, InstallAction, Release},
};
use crate::streams::{Signal, stream_lines};

const MAX_INSTALLER: u64 = 512 << 20;
const MAX_CHECKSUMS: u64 = 1 << 20;
const WSL_DISTRO_INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The distro Quayside installs when a PC has none to put Docker Engine in.
pub const DEFAULT_DISTRO: &str = "Ubuntu";

pub const DOCKER_INSTALL_SCRIPT: &str = r#"set -e
. /etc/os-release
case "$ID" in
  ubuntu|debian)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y ca-certificates curl
    install -m 0755 -d /etc/apt/keyrings
    curl -fsSL "https://download.docker.com/linux/$ID/gpg" -o /etc/apt/keyrings/docker.asc
    chmod a+r /etc/apt/keyrings/docker.asc
    echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/$ID $VERSION_CODENAME stable" > /etc/apt/sources.list.d/docker.list
    apt-get update
    apt-get install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    ;;
  fedora)
    dnf -y install dnf-plugins-core
    dnf config-manager addrepo --from-repofile=https://download.docker.com/linux/fedora/docker-ce.repo || dnf config-manager --add-repo https://download.docker.com/linux/fedora/docker-ce.repo
    dnf -y install docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    ;;
  *)
    echo "Quayside installs Docker Engine on Ubuntu, Debian or Fedora. This distro is $ID." >&2
    exit 64
    ;;
esac
user=$(getent passwd "${QUAYSIDE_UID:-${PKEXEC_UID:-1000}}" | cut -d: -f1)
if [ -n "$user" ]; then usermod -aG docker "$user"; fi
systemctl enable --now docker 2>/dev/null || service docker start
docker version --format 'Docker Engine {{.Server.Version}} is running'
"#;

pub const DOCKER_UPDATE_SCRIPT: &str = r#"set -e
. /etc/os-release
case "$ID" in
  ubuntu|debian)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --only-upgrade docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    ;;
  fedora)
    dnf -y upgrade docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    ;;
  *)
    echo "Quayside updates Docker Engine on Ubuntu, Debian or Fedora. This distro is $ID." >&2
    exit 64
    ;;
esac
systemctl restart docker 2>/dev/null || service docker restart
docker version --format 'Docker Engine {{.Server.Version}} is running'
"#;

pub(super) type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// Runs a command as a job, passing its output on line by line. WSL writes UTF-16, so NULs go.
pub(super) async fn stream(exe: &Path, args: &[String], token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    stream_lines(exe, args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            let line = crate::engine::parse::strip_ansi(&text.replace('\0', "")).trim().to_string();
            if !line.is_empty() {
                log(line);
            }
        }
    })
    .await
}

fn wsl_exe() -> EngineResult<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]).ok_or_else(|| EngineError::Unsupported("WSL isn't available on this PC.".into()))
}

pub async fn run(data_dir: &Path, detection: &Detection, action: InstallAction, version: Option<&str>, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if !cfg!(windows) {
        return super::packages::run(data_dir, detection, action, version, token, log).await;
    }
    if !versions::windows_actions(detection).contains(&action) {
        return Err(EngineError::Unsupported(format!("Quayside can't {} {} here.", if action == InstallAction::Install { "install" } else { "update" }, detection.kind.display_name())));
    }
    match detection.kind {
        EngineKind::Wslc => {
            let args = match action {
                InstallAction::Install => strings(&["--install", "--no-distribution"]),
                InstallAction::Update => strings(&["--update"]),
            };
            log("Windows may ask for permission to change WSL.".into());
            stream(&wsl_exe()?, &args, token, log).await
        }
        EngineKind::Podman => podman(data_dir, detection, action, version, token, log).await,
        EngineKind::Docker => docker_in_wsl(detection, action, token, log).await,
        EngineKind::Apple => Err(EngineError::Unsupported(format!("Install Apple's container from {}.", super::apple::INSTALL_URL))),
        EngineKind::WindowsContainers => Err(super::windows::setup::prepare_refusal()),
    }
}

/// The Windows installer for this PC's architecture. A Podman installed by the old EXE bundle is
/// updated with the bundle while releases still ship one; otherwise the MSI newer releases use.
pub fn installer_asset(release: &Release, arch: &str, bundle_installed: bool) -> Option<versions::Asset> {
    let windows = |ext: &str| release.assets.iter().find(|a| a.name.starts_with("podman-installer-windows-") && a.name.contains(arch) && a.name.ends_with(ext)).cloned();
    if bundle_installed { windows(".exe").or_else(|| windows(".msi")) } else { windows(".msi").or_else(|| windows(".exe")) }
}

/// An installed Podman EXE bundle, from Windows' uninstall entries: a WiX bundle (it has a
/// `BundleUpgradeCode`) at the detected CLI's version. Podman 5.7 and later's MSI refuses to
/// install over one, so it's removed first; Podman keeps machines, images and containers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InstalledBundle {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub upgrade_codes: Vec<String>,
    pub quiet_uninstall: String,
}

/// The `UpgradeCode` of Podman's WiX bundle (`contrib/win-installer/burn.wxs`).
const PODMAN_BUNDLE_UPGRADE_CODE: &str = "f3e1f40a-a791-49b7-9bc6-050975293353";

const UNINSTALL_ENTRIES: &str = r#"$roots = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
@(foreach ($r in $roots) { Get-ChildItem $r -ErrorAction SilentlyContinue | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.BundleUpgradeCode -and $_.QuietUninstallString } | Select-Object DisplayName, DisplayVersion, Publisher, BundleUpgradeCode, QuietUninstallString }) | ConvertTo-Json -Compress"#;

fn bundle_from(value: &serde_json::Value) -> Option<InstalledBundle> {
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    let upgrade_codes = match value.get("BundleUpgradeCode") {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        // Windows PowerShell 5.1 can write a registry string list as `{"value":[…],"Count":n}`.
        Some(serde_json::Value::Object(map)) => map.get("value").and_then(|v| v.as_array()).map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        _ => Vec::new(),
    };
    let bundle = InstalledBundle { name: text("DisplayName"), version: text("DisplayVersion"), publisher: text("Publisher"), upgrade_codes, quiet_uninstall: text("QuietUninstallString") };
    (!bundle.quiet_uninstall.is_empty()).then_some(bundle)
}

/// Podman's own bundle at `version`: named "Podman…", and from Red Hat or with Podman's upgrade
/// code when the entry says. Any other bundle at the same version is left alone.
pub fn select_bundle<'a>(bundles: &'a [InstalledBundle], version: &str) -> Option<&'a InstalledBundle> {
    bundles.iter().find(|b| {
        let named = b.name.trim().to_ascii_lowercase().starts_with("podman");
        let known_code = b.upgrade_codes.iter().any(|c| c.trim_matches(['{', '}', ' ']).eq_ignore_ascii_case(PODMAN_BUNDLE_UPGRADE_CODE));
        let publisher = b.publisher.trim().to_ascii_lowercase();
        let from_red_hat = publisher.is_empty() || publisher.starts_with("red hat");
        b.version == version && named && (known_code || from_red_hat)
    })
}

pub fn parse_bundles(json: &str, version: &str) -> Option<InstalledBundle> {
    let value: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    let items = match value {
        serde_json::Value::Array(items) => items,
        other => vec![other],
    };
    let bundles: Vec<InstalledBundle> = items.iter().filter_map(bundle_from).collect();
    select_bundle(&bundles, version).cloned()
}

/// Opens the downloaded installer so nothing else can change or delete it, and checks its hash
/// again: it was verified in memory, but sat in a user-writable folder after being written. Keep
/// the file open until the installer has finished reading it.
fn open_verified(path: &Path, expected: &str) -> EngineResult<std::fs::File> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        options.share_mode(FILE_SHARE_READ);
    }
    let mut file = options.open(path).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| EngineError::Io(e.to_string()))?;
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(EngineError::Command {
            message: "The Podman installer changed on disk after it was checked, so Quayside won't run it.".into(),
            detail: Some(format!("expected {expected}, got {actual}")),
        });
    }
    Ok(file)
}

async fn installed_bundle(version: &str) -> Option<InstalledBundle> {
    let powershell = cli::find_executable("powershell", &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"])?;
    let out = cli::run(&powershell, &strings(&["-NoProfile", "-NonInteractive", "-Command", UNINSTALL_ENTRIES]), Duration::from_secs(30)).await.ok()?;
    parse_bundles(&out, version)
}

fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" }
}

async fn podman(data_dir: &Path, detection: &Detection, action: InstallAction, version: Option<&str>, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let release = podman_release(data_dir, detection, action, version).await?;
    let installed = versions::installed(detection).await.0;
    let bundle = match installed.as_deref() {
        Some(v) => installed_bundle(v).await,
        None => None,
    };
    let asset = installer_asset(&release, arch(), bundle.is_some())
        .ok_or_else(|| EngineError::Command { message: format!("Podman {} has no Windows installer for this PC.", release.version), detail: None })?;
    let (file, expected) = download_verified(data_dir, &release, &asset, token, log).await?;
    if let Some(bundle) = bundle.as_ref().filter(|_| asset.name.ends_with(".msi")) {
        log(format!("Removing the Podman {} installer's copy first. Machines, images and containers stay.", bundle.version));
        let parts = super::split_command(&bundle.quiet_uninstall)?;
        let (exe, args) = parts.split_first().ok_or_else(|| EngineError::Command { message: "Podman's uninstaller entry is empty.".into(), detail: None })?;
        stream(Path::new(exe), args, token, log).await?;
    }
    log("Running the Podman installer. Windows may ask for permission.".into());
    let (exe, args) = installer_command(&file);
    run_held(&file, &expected, &exe, &args, &release.version, token, log).await
}

/// podman.io's installer package for a Mac, opened in Installer, which asks for a password itself.
pub(super) async fn podman_pkg(
    data_dir: &Path,
    detection: &Detection,
    action: InstallAction,
    version: Option<&str>,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<()> {
    let release = podman_release(data_dir, detection, action, version).await?;
    let asset = mac_pkg_asset(&release, arch())
        .ok_or_else(|| EngineError::Command { message: format!("Podman {} has no installer package for this Mac.", release.version), detail: None })?;
    let (file, expected) = download_verified(data_dir, &release, &asset, token, log).await?;
    log("Opening the Podman installer. Follow its steps; it asks for your password.".into());
    let args = vec!["-W".to_string(), file.display().to_string()];
    run_held(&file, &expected, Path::new("/usr/bin/open"), &args, &release.version, token, log).await?;
    // Installer can be closed without installing, and `open` still succeeds.
    let now = versions::installed(&super::detect(EngineKind::Podman).await).await.0;
    if now.as_deref() != Some(release.version.as_str()) {
        return Err(EngineError::Command {
            message: format!("Podman {} wasn't installed. The installer closed before it finished.", release.version),
            detail: now,
        });
    }
    Ok(())
}

/// The release to install: the one asked for, the newest in the installed major version for an
/// update, or the newest.
async fn podman_release(data_dir: &Path, detection: &Detection, action: InstallAction, version: Option<&str>) -> EngineResult<Release> {
    let (releases, _) = versions::releases(data_dir, EngineKind::Podman, true).await?;
    let installed = versions::installed(detection).await.0;
    match (version, action, installed.as_deref()) {
        (Some(v), _, _) => releases.iter().find(|r| r.version == v),
        // Updates stay in the installed major version unless a newer major was chosen.
        (None, InstallAction::Update, Some(current)) => {
            let major = current.split('.').next();
            releases.iter().find(|r| r.version.split('.').next() == major)
        }
        _ => releases.first(),
    }
    .cloned()
    .ok_or_else(|| EngineError::Command { message: "Quayside couldn't find that Podman release.".into(), detail: version.map(str::to_string) })
}

/// The macOS installer package for this Mac's architecture, or a universal one.
pub fn mac_pkg_asset(release: &Release, arch: &str) -> Option<versions::Asset> {
    let named = |n: &str| release.assets.iter().find(|a| a.name == n).cloned();
    named(&format!("podman-installer-macos-{arch}.pkg")).or_else(|| named("podman-installer-macos-universal.pkg"))
}

/// Downloads `asset` into Quayside's downloads folder after checking it against the release's
/// published `shasums`. Returns the file and its expected SHA-256.
async fn download_verified(
    data_dir: &Path,
    release: &Release,
    asset: &versions::Asset,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<(PathBuf, String)> {
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == "shasums")
        .ok_or_else(|| EngineError::Command { message: format!("Podman {} doesn't publish checksums, so Quayside won't run its installer.", release.version), detail: None })?;

    let client = versions::http()?;
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't download Podman.".into(), detail: Some(e.to_string()) };
    let response = client.get(&sums.url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let sums = crate::http::text_capped(response, MAX_CHECKSUMS).await.map_err(|e| net(&e))?;
    let expected = crate::security::expected_sha256(&sums, &asset.name)
        .ok_or_else(|| EngineError::Command { message: format!("Podman's checksums don't list {}.", asset.name), detail: None })?;

    log(format!("Downloading Podman {} ({})…", release.version, asset.name));
    let response = client.get(&asset.url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last_tenth = 0;
    let download = crate::http::read_capped_with(response, MAX_INSTALLER, |received, total| {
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
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        return Err(EngineError::Command {
            message: "The Podman download didn't match its published checksum, so Quayside discarded it.".into(),
            detail: Some(format!("expected {expected}, got {actual}")),
        });
    }
    log("Checksum verified".into());

    let dir = crate::places::under(data_dir, "downloads");
    std::fs::create_dir_all(&dir).map_err(|e| EngineError::Io(e.to_string()))?;
    let file = dir.join(&asset.name);
    std::fs::write(&file, &bytes).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok((file, expected))
}

/// Runs an installer on a downloaded file while holding it open and re-checked, then removes it.
async fn run_held(file: &Path, expected: &str, exe: &Path, args: &[String], version: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let held = match open_verified(file, expected) {
        Ok(held) => held,
        Err(e) => {
            let _ = std::fs::remove_file(file);
            return Err(e);
        }
    };
    let result = stream(exe, args, token, log).await;
    drop(held);
    let _ = std::fs::remove_file(file);
    // Installers also exit non-zero for "installed, restart later"; what's installed now decides.
    let now_installed = versions::installed(&super::detect(EngineKind::Podman).await).await.0;
    match result {
        Err(EngineError::Command { .. }) if now_installed.as_deref() == Some(version) => Ok(()),
        other => other,
    }
}

/// `msiexec` for an MSI, or the bundle's own switches for an EXE. Both show progress without
/// asking questions.
pub fn installer_command(file: &Path) -> (PathBuf, Vec<String>) {
    let path = file.display().to_string();
    if path.to_ascii_lowercase().ends_with(".msi") {
        (PathBuf::from("msiexec.exe"), vec!["/i".into(), path, "/passive".into(), "/norestart".into()])
    } else {
        (file.to_path_buf(), strings(&["/install", "/passive", "/norestart"]))
    }
}

/// The installed distros' names. With none installed, or no WSL at all, `wsl --list` fails and
/// prints a help message instead, which must not be read as names.
async fn wsl_distros(wsl: &Path) -> Vec<String> {
    match cli::capture(wsl, &strings(&["--list", "--quiet"]), Duration::from_secs(15)).await {
        Ok(out) if out.success => docker::parse_wsl_names(&out.stdout),
        _ => Vec::new(),
    }
}

/// The `/etc/os-release` IDs the install script knows.
const SUPPORTED_DISTROS: &[&str] = &["ubuntu", "debian", "fedora"];

/// Another tool's own VM, which isn't a place for Docker Engine.
fn is_utility_distro(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("podman-machine") || name.starts_with("rancher-desktop")
}

/// The distro to put Docker Engine in: the first one, by name and `/etc/os-release` ID, that
/// the install script supports.
pub fn docker_distro(distros: &[(String, Option<String>)]) -> Option<String> {
    distros.iter().find(|(name, id)| !is_utility_distro(name) && id.as_deref().is_some_and(|id| SUPPORTED_DISTROS.contains(&id))).map(|(name, _)| name.clone())
}

/// The last non-empty line a command printed in `distro`, when it succeeded.
async fn ask_distro(wsl: &Path, distro: &str, command: &[&str]) -> Option<String> {
    let mut args = strings(&["-d", distro, "--exec"]);
    args.extend(strings(command));
    let out = cli::capture(wsl, &args, Duration::from_secs(60)).await.ok().filter(|o| o.success)?;
    out.stdout.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string)
}

/// Each distro with its `/etc/os-release` ID. Other tools' VMs aren't started to ask.
async fn distro_ids(wsl: &Path, names: Vec<String>) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for name in names.into_iter().filter(|n| !is_utility_distro(n)) {
        let id = ask_distro(wsl, &name, &["sh", "-c", ". /etc/os-release && echo \"$ID\""]).await;
        out.push((name, id));
    }
    out
}

/// The UID of the distro's default user, which joins the `docker` group. Not root.
async fn default_uid(wsl: &Path, distro: &str) -> Option<u32> {
    ask_distro(wsl, distro, &["id", "-u"]).await?.parse().ok().filter(|uid| *uid != 0)
}

/// `wsl` arguments that run `script` as root in `distro`, telling it which user to add to `docker`.
pub fn root_script_args(distro: &str, uid: Option<u32>, script: &str) -> Vec<String> {
    let mut args = strings(&["-d", distro, "-u", "root", "--exec"]);
    if let Some(uid) = uid {
        args.extend(["env".to_string(), format!("QUAYSIDE_UID={uid}")]);
    }
    args.extend(strings(&["sh", "-c", script]));
    args
}

fn docker_distro_install_error(error: EngineError) -> EngineError {
    match error {
        EngineError::Command { message, detail } => EngineError::Command {
            message: format!(
                "WSL couldn't install {DEFAULT_DISTRO}: {message} Run `wsl --install {DEFAULT_DISTRO} --no-launch` in PowerShell, then try Get Docker Engine again."
            ),
            detail,
        },
        other => other,
    }
}

async fn import_ubuntu(wsl: PathBuf, token: CancellationToken, log: Log<'_>) -> EngineResult<()> {
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let args = strings(&["--install", DEFAULT_DISTRO, "--no-launch"]);
    tokio::time::timeout(WSL_DISTRO_INSTALL_TIMEOUT, stream(&wsl, &args, &token, log))
        .await
        .map_err(|_| EngineError::Timeout(WSL_DISTRO_INSTALL_TIMEOUT.as_secs()))?
}

async fn ubuntu_is_missing(wsl: &Path) -> bool {
    // Include installs in progress so a failed command can't trigger a second import over one.
    cli::capture(wsl, &strings(&["--list", "--all", "--quiet"]), Duration::from_secs(15))
        .await
        .is_ok_and(|out| out.success && !docker::parse_wsl_names(&out.stdout).iter().any(|name| name.eq_ignore_ascii_case(DEFAULT_DISTRO)))
}

type UbuntuImport<'a> = Pin<Box<dyn Future<Output = EngineResult<()>> + Send + 'a>>;

async fn retry_ubuntu_install<F: Future<Output = bool> + Send>(
    token: &CancellationToken,
    log: Log<'_>,
    mut install: impl for<'a> FnMut(Log<'a>) -> UbuntuImport<'a>,
    is_missing: impl FnOnce() -> F,
) -> EngineResult<()> {
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let first = install(log).await;
    if !matches!(first, Err(EngineError::Command { .. })) {
        return first;
    }
    // WSL uses the same exit status for different errors and localizes the text.
    let missing = tokio::select! {
        biased;
        _ = token.cancelled() => return Err(EngineError::Cancelled),
        missing = is_missing() => missing,
    };
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    if !missing {
        return first;
    }
    log(format!("WSL couldn't install {DEFAULT_DISTRO}. Retrying once."));
    install(log).await
}

async fn docker_in_wsl(detection: &Detection, action: InstallAction, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let wsl = wsl_exe()?;
    let distro = match action {
        InstallAction::Update => super::wsl::distro_of(&detection.prefix).map(str::to_string),
        InstallAction::Install => None,
    };
    let distro = match distro {
        Some(d) => d,
        None => match docker_distro(&distro_ids(&wsl, wsl_distros(&wsl).await).await) {
            Some(name) => name,
            None => {
                log(format!("No WSL distro here is Ubuntu, Debian or Fedora, so Quayside is installing {DEFAULT_DISTRO} first…"));
                retry_ubuntu_install(token, log, |log| Box::pin(import_ubuntu(wsl.clone(), token.clone(), log)), || ubuntu_is_missing(&wsl))
                    .await
                    .map_err(docker_distro_install_error)?;
                if !wsl_distros(&wsl).await.iter().any(|d| d.eq_ignore_ascii_case(DEFAULT_DISTRO)) {
                    return Err(EngineError::Command {
                        message: format!(
                            "{DEFAULT_DISTRO} was downloaded but isn't set up yet. Open {DEFAULT_DISTRO} from the Start menu once, or restart Windows if WSL asked you to, then try again."
                        ),
                        detail: None,
                    });
                }
                DEFAULT_DISTRO.to_string()
            }
        },
    };
    super::wsl::keep_alive(&wsl, &distro);
    let script = if action == InstallAction::Install { DOCKER_INSTALL_SCRIPT } else { DOCKER_UPDATE_SCRIPT };
    log(format!("{} Docker Engine in {distro}…", if action == InstallAction::Install { "Installing" } else { "Updating" }));
    let uid = default_uid(&wsl, &distro).await;
    stream(&wsl, &root_script_args(&distro, uid, script), token, log).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    fn release(assets: &[&str]) -> Release {
        Release {
            version: "6.2.1".into(),
            url: String::new(),
            published_at: None,
            assets: assets.iter().map(|n| versions::Asset { name: n.to_string(), url: format!("https://d/{n}") }).collect(),
        }
    }

    #[test]
    fn picks_this_architectures_installer() {
        let r = release(&["podman-installer-macos-arm64.pkg", "podman-installer-windows-amd64.msi", "podman-installer-windows-arm64.msi", "shasums"]);
        assert_eq!(installer_asset(&r, "amd64", false).unwrap().name, "podman-installer-windows-amd64.msi");
        assert_eq!(installer_asset(&r, "arm64", false).unwrap().name, "podman-installer-windows-arm64.msi");
        assert_eq!(installer_asset(&r, "amd64", true).unwrap().name, "podman-installer-windows-amd64.msi", "the MSI when there's no bundle left");
        let both = release(&["podman-installer-windows-amd64.exe", "podman-installer-windows-amd64.msi"]);
        assert_eq!(installer_asset(&both, "amd64", true).unwrap().name, "podman-installer-windows-amd64.exe", "a bundle install updates with the bundle");
        assert_eq!(installer_asset(&both, "amd64", false).unwrap().name, "podman-installer-windows-amd64.msi");
        assert!(installer_asset(&release(&["shasums"]), "amd64", false).is_none());
    }

    #[test]
    fn finds_the_bundle_at_the_installed_version() {
        let one = r#"{"DisplayName":"Podman","Publisher":"Red Hat","DisplayVersion":"5.8.10","QuietUninstallString":"\"C:\\ProgramData\\Package Cache\\{A1}\\podman-setup.exe\" /uninstall /quiet"}"#;
        let bundle = parse_bundles(one, "5.8.10").unwrap();
        assert_eq!(super::super::split_command(&bundle.quiet_uninstall).unwrap(), [r"C:\ProgramData\Package Cache\{A1}\podman-setup.exe", "/uninstall", "/quiet"]);
        let many = r#"[{"DisplayName":"Podman 1.2.3","DisplayVersion":"1.2.3","QuietUninstallString":"x"},{"DisplayName":"Podman","DisplayVersion":"5.8.10","BundleUpgradeCode":["{F3E1F40A-A791-49B7-9BC6-050975293353}"],"QuietUninstallString":"y"}]"#;
        assert_eq!(parse_bundles(many, "5.8.10").unwrap().quiet_uninstall, "y");
        assert!(parse_bundles(many, "6.2.1").is_none());
        assert!(parse_bundles("", "5.8.10").is_none());
        let ps51 = r#"{"DisplayName":"Podman","Publisher":"Someone","DisplayVersion":"5.8.10","BundleUpgradeCode":{"value":["{f3e1f40a-a791-49b7-9bc6-050975293353}"],"Count":1},"QuietUninstallString":"z"}"#;
        assert_eq!(parse_bundles(ps51, "5.8.10").unwrap().quiet_uninstall, "z");
    }

    #[test]
    fn only_podmans_own_bundle_is_removed() {
        let entry = |name: &str, version: &str, publisher: &str, uninstall: &str| InstalledBundle {
            name: name.into(),
            version: version.into(),
            publisher: publisher.into(),
            upgrade_codes: vec!["{00000000-0000-0000-0000-000000000000}".into()],
            quiet_uninstall: uninstall.into(),
        };
        let installed = [
            entry("Some VPN Client", "5.8.10", "Contoso", "vpn.exe /uninstall /quiet"),
            entry("Podman Desktop helper", "5.8.10", "Contoso", "fake.exe /uninstall /quiet"),
            entry("podman", "5.8.10", "Red Hat Inc.", "podman-setup.exe /uninstall /quiet"),
        ];
        assert_eq!(select_bundle(&installed, "5.8.10").unwrap().quiet_uninstall, "podman-setup.exe /uninstall /quiet");
        assert!(select_bundle(&installed[..2], "5.8.10").is_none(), "another product at the same version is never uninstalled");
        assert!(select_bundle(&installed, "5.8.9").is_none());
        assert!(select_bundle(&[entry("Podman", "5.8.10", "", "p.exe")], "5.8.10").is_some(), "no publisher listed: the name decides");
        let mut known = entry("Podman", "5.8.10", "Someone", "p.exe");
        assert!(select_bundle(std::slice::from_ref(&known), "5.8.10").is_none());
        known.upgrade_codes = vec![format!("{{{}}}", PODMAN_BUNDLE_UPGRADE_CODE.to_uppercase())];
        assert!(select_bundle(std::slice::from_ref(&known), "5.8.10").is_some(), "Podman's upgrade code vouches for it");
    }

    #[test]
    fn the_installer_is_checked_again_and_held_while_it_runs() {
        let dir = std::env::temp_dir().join(format!("quayside-install-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("podman-installer-windows-amd64.msi");
        std::fs::write(&file, b"installer").unwrap();
        let expected: String = Sha256::digest(b"installer").iter().map(|b| format!("{b:02x}")).collect();
        let held = open_verified(&file, &expected).unwrap();
        #[cfg(windows)]
        {
            assert!(std::fs::OpenOptions::new().write(true).open(&file).is_err(), "nothing can rewrite it while it's held");
            assert!(std::fs::remove_file(&file).is_err(), "nor delete it");
        }
        drop(held);
        std::fs::write(&file, b"swapped").unwrap();
        assert!(matches!(open_verified(&file, &expected), Err(EngineError::Command { .. })), "a swapped file isn't run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn docker_goes_in_a_supported_distro() {
        let d = |name: &str, id: Option<&str>| (name.to_string(), id.map(str::to_string));
        let pick = |list: &[(String, Option<String>)]| docker_distro(list);
        assert_eq!(
            pick(&[d("podman-machine-default", Some("fedora")), d("Arch", Some("arch")), d("Ubuntu-24.04", Some("ubuntu"))]).as_deref(),
            Some("Ubuntu-24.04")
        );
        assert_eq!(pick(&[d("MyDebian", Some("debian"))]).as_deref(), Some("MyDebian"), "the ID decides, not the name");
        assert_eq!(pick(&[d("Ubuntu", None)]), None, "a distro that didn't answer isn't assumed");
        assert_eq!(pick(&[d("rancher-desktop", Some("ubuntu"))]), None);
        assert_eq!(pick(&[]), None);
        // `wsl --list` with no distros prints a help message; read as names, it once gave "You".
        let help = "Windows Subsystem for Linux has no installed distributions.\r\nYou can resolve this by installing a distribution with the instructions below:\r\n\r\nUse 'wsl.exe --list --online' to list available distributions\r\nand 'wsl.exe --install <Distro>' to install.\r\n";
        assert!(docker::parse_wsl_names(help).is_empty());
    }

    #[test]
    fn the_script_adds_the_distros_own_user() {
        assert_eq!(root_script_args("Ubuntu", Some(1001), "s"), ["-d", "Ubuntu", "-u", "root", "--exec", "env", "QUAYSIDE_UID=1001", "sh", "-c", "s"]);
        assert_eq!(root_script_args("Ubuntu", None, "s"), ["-d", "Ubuntu", "-u", "root", "--exec", "sh", "-c", "s"]);
    }

    #[test]
    fn failed_ubuntu_import_explains_how_to_retry() {
        let output = "Downloading: Ubuntu\nInstalling: Ubuntu\nImporting the distribution failed.";
        let error = crate::streams::exit_error(Path::new("wsl.exe"), Some(-1), "", output);
        let error = docker_distro_install_error(error);
        let message = error.to_string();
        assert!(message.starts_with("WSL couldn't install Ubuntu: Importing the distribution failed."));
        assert!(message.contains("wsl --install Ubuntu --no-launch"));
        assert!(message.contains("try Get Docker Engine again"));
        assert_eq!(error.detail(), Some(output));
        assert!(matches!(docker_distro_install_error(EngineError::Cancelled), EngineError::Cancelled));
    }

    fn failed_import(message: &str) -> UbuntuImport<'static> {
        Box::pin(ready(Err(crate::streams::exit_error(Path::new("wsl.exe"), Some(-1), "", message))))
    }

    #[tokio::test]
    async fn failed_import_can_recover_in_the_same_install_job() {
        let token = CancellationToken::new();
        let mut lines = Vec::new();
        let mut attempts = 0;
        retry_ubuntu_install(
            &token,
            &mut |line| lines.push(line),
            |log| {
                attempts += 1;
                if attempts == 1 {
                    let failure = "Importing the distribution failed.";
                    log(failure.into());
                    return failed_import(failure);
                }
                log("Distribution successfully installed.".into());
                Box::pin(ready(Ok(())))
            },
            || ready(true),
        )
        .await
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(lines, ["Importing the distribution failed.", "WSL couldn't install Ubuntu. Retrying once.", "Distribution successfully installed."]);
    }

    #[tokio::test]
    async fn repeated_import_failure_returns_the_second_error() {
        let token = CancellationToken::new();
        let mut attempts = ["Importing the distribution failed.", "Access is denied."].into_iter();
        let error = retry_ubuntu_install(&token, &mut |_| {}, |_| failed_import(attempts.next().unwrap()), || ready(true)).await.unwrap_err();
        assert_eq!(error.to_string(), "Access is denied.");
        assert!(attempts.next().is_none());
    }

    #[tokio::test]
    async fn does_not_retry_when_ubuntu_might_already_be_registered() {
        let token = CancellationToken::new();
        let mut attempts = ["Importing the distribution failed."].into_iter();
        let error = retry_ubuntu_install(&token, &mut |_| {}, |_| failed_import(attempts.next().unwrap()), || ready(false)).await.unwrap_err();
        assert_eq!(error.to_string(), "Importing the distribution failed.");
    }

    #[tokio::test]
    async fn cancellation_during_the_registration_check_prevents_retry() {
        let token = CancellationToken::new();
        let mut attempts = ["Importing the distribution failed."].into_iter();
        let error = retry_ubuntu_install(
            &token,
            &mut |_| {},
            |_| failed_import(attempts.next().unwrap()),
            || async {
                token.cancel();
                true
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(error, EngineError::Cancelled));
    }

    #[test]
    fn installers_run_without_questions() {
        let (exe, args) = installer_command(Path::new(r"C:\q\podman-installer-windows-amd64.msi"));
        assert_eq!(exe, PathBuf::from("msiexec.exe"));
        assert_eq!(args, [r"/i", r"C:\q\podman-installer-windows-amd64.msi", "/passive", "/norestart"]);
        let (exe, args) = installer_command(Path::new(r"C:\q\podman-installer-windows-amd64.exe"));
        assert_eq!(exe, PathBuf::from(r"C:\q\podman-installer-windows-amd64.exe"));
        assert_eq!(args, ["/install", "/passive", "/norestart"]);
    }
}
