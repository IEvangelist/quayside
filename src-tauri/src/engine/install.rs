//! Installing and updating engines, only ever from an explicit user action:
//!
//! - WSL Containers ships with WSL: `wsl --install --no-distribution`, or `wsl --update`.
//! - Podman: its Windows installer from the GitHub release, checked against the release's
//!   `shasums` before it runs. Windows asks for permission, as with any installer.
//! - Docker Engine: Docker's own packages inside a WSL distro, as root, through Docker's apt or dnf
//!   repository. A PC without a distro gets Ubuntu first.

use std::{
    path::{Path, PathBuf},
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
user=$(getent passwd 1000 | cut -d: -f1)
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

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// Runs a command as a job, passing its output on line by line. WSL writes UTF-16, so NULs go.
async fn stream(exe: &Path, args: &[String], token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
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
    if !versions::actions(detection).contains(&action) {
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
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct InstalledBundle {
    #[serde(rename = "DisplayVersion")]
    pub version: String,
    #[serde(rename = "QuietUninstallString")]
    pub quiet_uninstall: String,
}

const UNINSTALL_ENTRIES: &str = r#"$roots = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
@(foreach ($r in $roots) { Get-ChildItem $r -ErrorAction SilentlyContinue | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.BundleUpgradeCode -and $_.QuietUninstallString } | Select-Object DisplayVersion, QuietUninstallString }) | ConvertTo-Json -Compress"#;

pub fn parse_bundles(json: &str, version: &str) -> Option<InstalledBundle> {
    let value: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    let items = match value {
        serde_json::Value::Array(items) => items,
        other => vec![other],
    };
    items.into_iter().filter_map(|v| serde_json::from_value::<InstalledBundle>(v).ok()).find(|b| b.version == version)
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
    let (releases, _) = versions::releases(data_dir, EngineKind::Podman, true).await?;
    let installed = versions::installed(detection).await.0;
    let release = match (version, action, installed.as_deref()) {
        (Some(v), _, _) => releases.iter().find(|r| r.version == v),
        // Updates stay in the installed major version unless a newer major was chosen.
        (None, InstallAction::Update, Some(current)) => {
            let major = current.split('.').next();
            releases.iter().find(|r| r.version.split('.').next() == major)
        }
        _ => releases.first(),
    }
    .ok_or_else(|| EngineError::Command { message: "Quayside couldn't find that Podman release.".into(), detail: version.map(str::to_string) })?;
    let bundle = match installed.as_deref() {
        Some(v) => installed_bundle(v).await,
        None => None,
    };
    let asset = installer_asset(release, arch(), bundle.is_some())
        .ok_or_else(|| EngineError::Command { message: format!("Podman {} has no Windows installer for this PC.", release.version), detail: None })?;
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == "shasums")
        .ok_or_else(|| EngineError::Command { message: format!("Podman {} doesn't publish checksums, so Quayside won't run its installer.", release.version), detail: None })?;

    let client = versions::http()?;
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't download Podman.".into(), detail: Some(e.to_string()) };
    let response = client.get(&sums.url).send().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let sums = crate::http::text_capped(response, MAX_CHECKSUMS).await.map_err(|e| net(&e))?;
    let expected = crate::security::expected_sha256(&sums, &asset.name)
        .ok_or_else(|| EngineError::Command { message: format!("Podman's checksums don't list {}.", asset.name), detail: None })?;

    log(format!("Downloading Podman {} ({})…", release.version, asset.name));
    let response = client.get(&asset.url).send().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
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
    if let Some(bundle) = bundle.as_ref().filter(|_| asset.name.ends_with(".msi")) {
        log(format!("Removing the Podman {} installer's copy first. Machines, images and containers stay.", bundle.version));
        let parts = super::split_command(&bundle.quiet_uninstall)?;
        let (exe, args) = parts.split_first().ok_or_else(|| EngineError::Command { message: "Podman's uninstaller entry is empty.".into(), detail: None })?;
        stream(Path::new(exe), args, token, log).await?;
    }
    log("Running the Podman installer. Windows may ask for permission.".into());
    let (exe, args) = installer_command(&file);
    let result = stream(&exe, &args, token, log).await;
    let _ = std::fs::remove_file(&file);
    // Installers also exit non-zero for "installed, restart later"; what's installed now decides.
    let now_installed = versions::installed(&super::detect(EngineKind::Podman).await).await.0;
    match result {
        Err(EngineError::Command { .. }) if now_installed.as_deref() == Some(release.version.as_str()) => Ok(()),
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

async fn docker_in_wsl(detection: &Detection, action: InstallAction, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let wsl = wsl_exe()?;
    let distro = match action {
        InstallAction::Update => super::wsl::distro_of(&detection.prefix).map(str::to_string),
        InstallAction::Install => None,
    };
    let distro = match distro {
        Some(d) => d,
        None => {
            let out = cli::capture(&wsl, &strings(&["--list", "--verbose"]), Duration::from_secs(15)).await?;
            match docker::parse_wsl_list(&out.stdout).into_iter().next() {
                Some((name, _)) => name,
                None => {
                    log(format!("Installing {DEFAULT_DISTRO} in WSL first…"));
                    stream(&wsl, &strings(&["--install", DEFAULT_DISTRO, "--no-launch"]), token, log).await?;
                    DEFAULT_DISTRO.to_string()
                }
            }
        }
    };
    super::wsl::keep_alive(&wsl, &distro);
    let script = if action == InstallAction::Install { DOCKER_INSTALL_SCRIPT } else { DOCKER_UPDATE_SCRIPT };
    log(format!("{} Docker Engine in {distro}…", if action == InstallAction::Install { "Installing" } else { "Updating" }));
    let args = vec!["-d".to_string(), distro, "-u".into(), "root".into(), "--exec".into(), "sh".into(), "-c".into(), script.into()];
    stream(&wsl, &args, token, log).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let one = r#"{"DisplayVersion":"5.8.10","QuietUninstallString":"\"C:\\ProgramData\\Package Cache\\{A1}\\podman-setup.exe\" /uninstall /quiet"}"#;
        let bundle = parse_bundles(one, "5.8.10").unwrap();
        assert_eq!(super::super::split_command(&bundle.quiet_uninstall).unwrap(), [r"C:\ProgramData\Package Cache\{A1}\podman-setup.exe", "/uninstall", "/quiet"]);
        let many = r#"[{"DisplayVersion":"1.2.3","QuietUninstallString":"x"},{"DisplayVersion":"5.8.10","QuietUninstallString":"y"}]"#;
        assert_eq!(parse_bundles(many, "5.8.10").unwrap().quiet_uninstall, "y");
        assert!(parse_bundles(many, "6.2.1").is_none());
        assert!(parse_bundles("", "5.8.10").is_none());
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
