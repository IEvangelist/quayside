//! Installing and updating engines on macOS and Linux, only ever from an explicit user action:
//!
//! - macOS: Podman through Homebrew, or podman.io's installer package (checked against the
//!   release's `shasums`, then opened in Installer, which asks for a password itself). Docker
//!   Engine is Colima through Homebrew, and an update also updates the runtime in Colima's VM.
//! - Linux: Podman from the distro's packages, and Docker Engine from Docker's apt or dnf
//!   repository, both run as root through `pkexec`, so the desktop asks for a password.
//!
//! An update is offered only when the package manager owns the engine Quayside found, and an
//! install only when the package it would get meets Quayside's minimum version.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use tokio_util::sync::CancellationToken;

use super::{
    Detection, cli,
    error::{EngineError, EngineResult},
    install::{self, Log},
    model::{EngineKind, EngineState},
    parse::{parse_version, version_at_least},
    strings,
    versions::{self, InstallAction},
};

const QUERY_TIMEOUT: Duration = Duration::from_secs(15);

/// The package manager Quayside installs engines with on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Brew,
    Apt,
    Dnf,
}

/// What this machine's packages say about one engine.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts {
    pub manager: Option<Manager>,
    /// The manager owns the engine Quayside found: its CLI, and on a Mac, Colima behind the
    /// current Docker context.
    pub owned: bool,
    /// The installed version, when there is one.
    pub installed: Option<String>,
    /// The version the manager would install or update to, when it says.
    pub candidate: Option<String>,
    /// macOS: Podman from podman.io's installer package, which lives in `/opt/podman`.
    pub podman_pkg: bool,
    /// macOS: podman.io publishes an installer package for this Mac (Apple silicon only today).
    pub pkg_available: bool,
}

/// What Quayside can do for an engine outside Windows, given what the packages say.
pub fn actions(kind: EngineKind, missing: bool, mac: bool, facts: &Facts) -> Vec<InstallAction> {
    let brew = facts.manager == Some(Manager::Brew);
    let distro = matches!(facts.manager, Some(Manager::Apt | Manager::Dnf));
    let meets_minimum = facts.candidate.as_deref().is_none_or(|c| version_at_least(c, super::minimum_version(kind)));
    let newer = match (facts.candidate.as_deref(), facts.installed.as_deref()) {
        (Some(c), Some(i)) => version_at_least(c, i) && c != i,
        _ => true,
    };
    let install = match kind {
        EngineKind::Podman if mac => brew || facts.pkg_available,
        EngineKind::Podman => distro && meets_minimum,
        // Docker's own repository always has a current Docker Engine; Colima needs Homebrew.
        EngineKind::Docker if mac => brew,
        EngineKind::Docker => distro,
        EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => false,
    };
    let update = match kind {
        EngineKind::Podman if mac => (brew && facts.owned) || facts.podman_pkg,
        EngineKind::Podman | EngineKind::Docker => facts.owned && newer && (brew || distro),
        EngineKind::Wslc | EngineKind::Apple | EngineKind::WindowsContainers => false,
    };
    match (missing, install, update) {
        (true, true, _) => vec![InstallAction::Install],
        (false, _, true) => vec![InstallAction::Update],
        _ => Vec::new(),
    }
}

fn brew() -> Option<PathBuf> {
    cli::find_executable("brew", &["/opt/homebrew/bin/brew", "/usr/local/bin/brew"])
}

fn pkexec() -> Option<PathBuf> {
    cli::find_executable("pkexec", &["/usr/bin/pkexec"])
}

/// apt or dnf, when the desktop can ask for a password to run them as root.
fn distro_manager() -> Option<Manager> {
    pkexec()?;
    if cli::find_executable("apt-get", &["/usr/bin/apt-get"]).is_some() {
        Some(Manager::Apt)
    } else if cli::find_executable("dnf", &["/usr/bin/dnf"]).is_some() {
        Some(Manager::Dnf)
    } else {
        None
    }
}

/// The package Quayside installs for an engine, and the one that owns its CLI.
fn package(kind: EngineKind, manager: Manager) -> Option<(&'static str, &'static str)> {
    match (kind, manager) {
        (EngineKind::Podman, _) => Some(("podman", "podman")),
        (EngineKind::Docker, Manager::Brew) => Some(("colima", "colima")),
        (EngineKind::Docker, _) => Some(("docker-ce", "docker-ce-cli")),
        _ => None,
    }
}

/// The package that owns `file`, from `dpkg-query -S` ("podman: /usr/bin/podman").
pub fn dpkg_owner(out: &str) -> Option<&str> {
    let line = out.lines().find(|l| !l.starts_with("diversion "))?;
    let (packages, path) = line.split_once(": ")?;
    if !path.starts_with('/') {
        return None;
    }
    // A file shared by several packages lists them all; the first is enough.
    packages.split(", ").next().map(|p| p.split(':').next().unwrap_or(p).trim()).filter(|p| !p.is_empty())
}

/// The version apt would install, from `apt-cache policy`. "(none)" means no repository has it.
pub fn apt_candidate(out: &str) -> Option<String> {
    let value = out.lines().find_map(|l| l.trim().strip_prefix("Candidate:"))?.trim();
    if value == "(none)" {
        return None;
    }
    // Strip an epoch and the Debian revision ("5:29.1.3-1~ubuntu.24.04~noble", "4.9.3+ds1-1ubuntu0.2").
    let upstream = value.split_once(':').map_or(value, |(_, rest)| rest);
    parse_version(upstream.split(['-', '+', '~']).next().unwrap_or(upstream))
}

/// A Homebrew-installed file resolves into its formula's keg: `.../Cellar/<formula>/<version>/...`.
pub fn brew_formula(real: &Path) -> Option<String> {
    let parts: Vec<_> = real.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let i = parts.iter().position(|p| p == "Cellar")?;
    parts.get(i + 1).cloned()
}

async fn query(exe: &Path, args: &[&str]) -> Option<String> {
    let out = cli::capture(exe, &strings(args), QUERY_TIMEOUT).await.ok()?;
    out.success.then_some(out.stdout)
}

fn real(exe: &Path) -> PathBuf {
    // Inside a Flatpak the program is the host's, and only the host can follow its links.
    crate::flatpak::host_real_path(exe).unwrap_or_else(|| std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf()))
}

/// Whether the Docker CLI's current context is a Colima VM.
async fn colima_context(detection: &Detection) -> bool {
    let Some(exe) = detection.exe.as_deref() else { return false };
    if !detection.prefix.is_empty() {
        return false;
    }
    query(exe, &["context", "show"]).await.is_some_and(|name| {
        let name = name.trim();
        name == "colima" || name.starts_with("colima-")
    })
}

pub async fn facts(detection: &Detection) -> Facts {
    let kind = detection.kind;
    let mac = cfg!(target_os = "macos");
    let manager = if mac { brew().map(|_| Manager::Brew) } else { distro_manager() };
    let installed = versions::installed(detection).await.0;
    let mut facts = Facts { manager, installed, pkg_available: mac && cfg!(target_arch = "aarch64"), ..Facts::default() };
    let missing = matches!(detection.state, EngineState::Missing { .. });

    if mac && kind == EngineKind::Podman {
        facts.podman_pkg = detection.exe.as_deref().is_some_and(|e| real(e).starts_with("/opt/podman"));
    }
    let (Some(manager), Some((install_pkg, owner_pkg))) = (manager, manager.and_then(|m| package(kind, m))) else { return facts };

    match manager {
        Manager::Brew => {
            facts.owned = match kind {
                EngineKind::Podman => detection.exe.as_deref().and_then(|e| brew_formula(&real(e))).as_deref() == Some("podman"),
                EngineKind::Docker => {
                    colima_context(detection).await && cli::find_executable("colima", &[]).and_then(|e| brew_formula(&real(&e))).as_deref() == Some("colima")
                }
                _ => false,
            };
        }
        Manager::Apt => {
            facts.candidate = match cli::find_executable("apt-cache", &["/usr/bin/apt-cache"]) {
                Some(apt) => query(&apt, &["policy", install_pkg]).await.as_deref().and_then(apt_candidate),
                None => None,
            };
            if !missing && let Some(exe) = detection.exe.as_deref().filter(|_| detection.prefix.is_empty()) {
                let file = real(exe).display().to_string();
                let owner = match cli::find_executable("dpkg-query", &["/usr/bin/dpkg-query"]) {
                    Some(dpkg) => query(&dpkg, &["-S", &file]).await,
                    None => None,
                };
                facts.owned = owner.as_deref().and_then(dpkg_owner) == Some(owner_pkg);
            }
        }
        Manager::Dnf => {
            if !missing && let Some(exe) = detection.exe.as_deref().filter(|_| detection.prefix.is_empty()) {
                let file = real(exe).display().to_string();
                let owner = match cli::find_executable("rpm", &["/usr/bin/rpm"]) {
                    Some(rpm) => query(&rpm, &["-qf", "--qf", "%{NAME}", &file]).await,
                    None => None,
                };
                facts.owned = owner.as_deref().map(str::trim) == Some(owner_pkg);
            }
        }
    }
    facts
}

pub async fn available(detection: &Detection) -> Vec<InstallAction> {
    let missing = matches!(detection.state, EngineState::Missing { .. });
    actions(detection.kind, missing, cfg!(target_os = "macos"), &facts(detection).await)
}

pub const PODMAN_INSTALL_SCRIPT: &str = r#"set -e
if command -v apt-get >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update
  apt-get install -y podman
else
  dnf -y install podman
fi
podman --version
"#;

pub const PODMAN_UPDATE_SCRIPT: &str = r#"set -e
if command -v apt-get >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update
  apt-get install -y --only-upgrade podman
else
  dnf -y upgrade podman
fi
podman --version
"#;

/// The script and what to tell the user, for an engine on Linux.
pub fn linux_script(kind: EngineKind, action: InstallAction) -> Option<&'static str> {
    match (kind, action) {
        (EngineKind::Podman, InstallAction::Install) => Some(PODMAN_INSTALL_SCRIPT),
        (EngineKind::Podman, InstallAction::Update) => Some(PODMAN_UPDATE_SCRIPT),
        (EngineKind::Docker, InstallAction::Install) => Some(install::DOCKER_INSTALL_SCRIPT),
        (EngineKind::Docker, InstallAction::Update) => Some(install::DOCKER_UPDATE_SCRIPT),
        _ => None,
    }
}

/// The Homebrew commands for an engine on a Mac, run in order.
pub fn brew_steps(kind: EngineKind, action: InstallAction) -> Vec<Vec<String>> {
    match (kind, action) {
        (EngineKind::Podman, InstallAction::Install) => vec![strings(&["install", "podman"])],
        (EngineKind::Podman, InstallAction::Update) => vec![strings(&["upgrade", "podman"])],
        (EngineKind::Docker, InstallAction::Install) => vec![strings(&["install", "colima", "docker"])],
        (EngineKind::Docker, InstallAction::Update) => vec![strings(&["upgrade", "colima", "docker"])],
        _ => Vec::new(),
    }
}

pub async fn run(
    data_dir: &Path,
    detection: &Detection,
    action: InstallAction,
    version: Option<&str>,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<()> {
    let kind = detection.kind;
    let facts = facts(detection).await;
    let missing = matches!(detection.state, EngineState::Missing { .. });
    if !actions(kind, missing, cfg!(target_os = "macos"), &facts).contains(&action) {
        return Err(EngineError::Unsupported(format!(
            "Quayside can't {} {} here.",
            if action == InstallAction::Install { "install" } else { "update" },
            kind.display_name()
        )));
    }
    if cfg!(target_os = "macos") { mac(data_dir, detection, action, version, &facts, token, log).await } else { linux(kind, action, token, log).await }
}

async fn linux(kind: EngineKind, action: InstallAction, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let pkexec = pkexec().ok_or_else(|| EngineError::Unsupported("Quayside needs pkexec to install engines as root.".into()))?;
    let script = linux_script(kind, action).ok_or_else(|| EngineError::Unsupported(format!("Quayside can't install {} here.", kind.display_name())))?;
    let sh = cli::find_executable("sh", &["/bin/sh", "/usr/bin/sh"]).unwrap_or_else(|| PathBuf::from("/bin/sh"));
    log("Your desktop will ask for your password to install packages as root.".into());
    // pkexec runs on the host from a Flatpak, so it gets the host's sh, not the script that reaches it.
    let args = vec![crate::flatpak::for_host(&sh).display().to_string(), "-c".into(), script.into()];
    install::stream(&pkexec, &args, token, log).await?;
    if kind == EngineKind::Docker && action == InstallAction::Install {
        log("Sign out and back in so your account can use Docker without sudo.".into());
    }
    Ok(())
}

async fn mac(
    data_dir: &Path,
    detection: &Detection,
    action: InstallAction,
    version: Option<&str>,
    facts: &Facts,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<()> {
    let kind = detection.kind;
    let use_pkg = kind == EngineKind::Podman && (facts.podman_pkg || (action == InstallAction::Install && facts.manager.is_none()));
    if use_pkg {
        return install::podman_pkg(data_dir, detection, action, version, token, log).await;
    }
    let brew = brew().ok_or_else(|| EngineError::Unsupported("Quayside installs this with Homebrew, which isn't on this Mac.".into()))?;
    for args in brew_steps(kind, action) {
        log(format!("brew {}", args.join(" ")));
        install::stream(&brew, &args, token, log).await?;
    }
    if kind == EngineKind::Docker {
        let colima =
            cli::find_executable("colima", &[]).ok_or_else(|| EngineError::Command { message: "Homebrew didn't install colima.".into(), detail: None })?;
        let args = match action {
            InstallAction::Install => {
                log("Starting Colima. The first start downloads its VM and takes a few minutes.".into());
                strings(&["start"])
            }
            InstallAction::Update => {
                log("Updating Docker Engine in Colima's VM…".into());
                strings(&["update"])
            }
        };
        install::stream(&colima, &args, token, log).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(manager: Option<Manager>) -> Facts {
        Facts { manager, ..Facts::default() }
    }

    #[test]
    fn linux_offers_an_install_only_when_the_distro_has_a_new_enough_podman() {
        let mut f = facts(Some(Manager::Apt));
        f.candidate = Some("4.9.3".into());
        assert!(actions(EngineKind::Podman, true, false, &f).is_empty(), "Ubuntu 24.04's Podman 4.9 is below the minimum");
        f.candidate = Some("5.4.2".into());
        assert_eq!(actions(EngineKind::Podman, true, false, &f), vec![InstallAction::Install]);
        assert!(actions(EngineKind::Podman, true, false, &facts(None)).is_empty(), "no apt or dnf, or no pkexec");
        assert_eq!(actions(EngineKind::Docker, true, false, &facts(Some(Manager::Dnf))), vec![InstallAction::Install]);
    }

    #[test]
    fn linux_updates_only_what_the_package_manager_owns_and_can_move_forward() {
        let mut f = Facts { manager: Some(Manager::Apt), installed: Some("5.4.2".into()), candidate: Some("5.4.2".into()), ..Facts::default() };
        assert!(actions(EngineKind::Podman, false, false, &f).is_empty(), "not owned");
        f.owned = true;
        assert!(actions(EngineKind::Podman, false, false, &f).is_empty(), "nothing newer in the repository");
        f.candidate = Some("5.6.0".into());
        assert_eq!(actions(EngineKind::Podman, false, false, &f), vec![InstallAction::Update]);
        f.candidate = None;
        assert_eq!(actions(EngineKind::Docker, false, false, &f), vec![InstallAction::Update], "dnf doesn't say, so offer it");
    }

    #[test]
    fn mac_installs_podman_with_homebrew_or_the_package_and_docker_only_with_homebrew() {
        let none = facts(None);
        assert!(actions(EngineKind::Podman, true, true, &none).is_empty(), "Intel Mac without Homebrew");
        let pkg = Facts { pkg_available: true, ..Facts::default() };
        assert_eq!(actions(EngineKind::Podman, true, true, &pkg), vec![InstallAction::Install]);
        assert!(actions(EngineKind::Docker, true, true, &pkg).is_empty());
        let brew = facts(Some(Manager::Brew));
        assert_eq!(actions(EngineKind::Docker, true, true, &brew), vec![InstallAction::Install]);
        assert!(actions(EngineKind::Docker, false, true, &brew).is_empty(), "OrbStack or Docker Desktop isn't Homebrew's to update");
        let colima = Facts { owned: true, ..brew.clone() };
        assert_eq!(actions(EngineKind::Docker, false, true, &colima), vec![InstallAction::Update]);
        let from_pkg = Facts { podman_pkg: true, ..Facts::default() };
        assert_eq!(actions(EngineKind::Podman, false, true, &from_pkg), vec![InstallAction::Update]);
        assert!(actions(EngineKind::Apple, true, true, &brew).is_empty());
    }

    #[test]
    fn reads_package_owners_and_candidates() {
        assert_eq!(dpkg_owner("podman: /usr/bin/podman\n"), Some("podman"));
        assert_eq!(dpkg_owner("docker-ce-cli:amd64: /usr/bin/docker\n"), Some("docker-ce-cli"));
        assert_eq!(dpkg_owner("diversion by foo from: /usr/bin/x\nbar, baz: /usr/bin/x\n"), Some("bar"));
        assert_eq!(dpkg_owner("dpkg-query: no path found matching pattern /usr/local/bin/podman\n"), None);
        let policy = "podman:\n  Installed: (none)\n  Candidate: 4.9.3+ds1-1ubuntu0.2\n  Version table:\n";
        assert_eq!(apt_candidate(policy).as_deref(), Some("4.9.3"));
        assert_eq!(
            apt_candidate("docker-ce:\n  Installed: 5:29.1.3-1~ubuntu.24.04~noble\n  Candidate: 5:29.1.5-1~ubuntu.24.04~noble\n").as_deref(),
            Some("29.1.5")
        );
        assert_eq!(apt_candidate("podman:\n  Installed: (none)\n  Candidate: (none)\n"), None);
        assert_eq!(apt_candidate(""), None);
        assert_eq!(brew_formula(Path::new("/opt/homebrew/Cellar/podman/6.2.1/bin/podman")).as_deref(), Some("podman"));
        assert_eq!(brew_formula(Path::new("/usr/local/Cellar/colima/0.9.1/bin/colima")).as_deref(), Some("colima"));
        assert_eq!(brew_formula(Path::new("/opt/podman/bin/podman")), None);
    }
}
