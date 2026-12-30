//! Which WSL disks there are and whose each one is, from WSL's own registry entries, WSL Containers'
//! sessions folder and what Quayside knows of its engines. Reading these starts nothing.

use std::path::{Path, PathBuf};

use super::{Owner, Role};

/// The registry key WSL keeps its distros under, one subkey each.
#[cfg(windows)]
pub const LXSS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
/// Docker Desktop's distros. Its data disk sits beside the first, in `..\disk`; older versions kept
/// it in the second.
pub const DOCKER_DESKTOP: &[&str] = &["docker-desktop", "docker-desktop-data"];
/// Distros other programs run for their own use, which Quayside doesn't look inside.
const OTHER_PRODUCTS: &[&str] = &["rancher-desktop", "rancher-desktop-data"];

/// A distro WSL has registered.
#[derive(Debug, Clone, PartialEq)]
pub struct Registered {
    pub name: String,
    /// The folder holding its disk.
    pub base: PathBuf,
    /// Its disk's file name, `ext4.vhdx` unless WSL says otherwise.
    pub vhd: String,
    /// 1 or 2. WSL 1 distros keep their files in a folder, with no disk to shrink.
    pub version: u32,
}

impl Registered {
    pub fn disk(&self) -> PathBuf {
        self.base.join(&self.vhd)
    }
}

/// A WSL Containers session and its disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub name: String,
    pub disk: PathBuf,
}

/// The distros in WSL's registry entries.
#[cfg(any(windows, test))]
pub fn from_registry(key: &crate::policy::RegKey) -> Vec<Registered> {
    use crate::policy::RegValue;
    let value = |k: &crate::policy::RegKey, name: &str| k.values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    let text = |k: &crate::policy::RegKey, name: &str| match value(k, name) {
        Some(RegValue::Sz(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    };
    let number = |k: &crate::policy::RegKey, name: &str| match value(k, name) {
        Some(RegValue::Dword(n)) => Some(n),
        _ => None,
    };
    let mut out: Vec<Registered> = key
        .keys
        .iter()
        .filter_map(|(_, k)| {
            let name = text(k, "DistributionName")?;
            let base = text(k, "BasePath")?;
            Some(Registered {
                name,
                base: PathBuf::from(base.trim_start_matches(r"\\?\")),
                vhd: text(k, "VhdFileName").unwrap_or_else(|| "ext4.vhdx".into()),
                // Some builds leave Version out; bit 8 of Flags is WSL 2.
                version: number(k, "Version").unwrap_or_else(|| if number(k, "Flags").is_some_and(|f| f & 8 != 0) { 2 } else { 1 }),
            })
        })
        .collect();
    out.sort_by_key(|r| r.name.to_ascii_lowercase());
    out
}

/// The distros this PC's WSL has registered. Empty where there's no WSL or it couldn't be read.
pub fn registered() -> Vec<Registered> {
    lxss().distros
}

/// WSL's registry entries in full: each distro, which one is the default, and the user each starts
/// as (`DefaultUid`), which `wsl --import` doesn't carry over.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lxss {
    pub distros: Vec<Registered>,
    pub default: Option<String>,
    /// Each distro's `DefaultUid`, by name.
    pub uids: Vec<(String, u32)>,
    /// Each distro's own key under `LXSS_KEY`, by name.
    pub keys: Vec<(String, String)>,
    /// Each distro's `State`, by name: 1 once it's installed, 3 while it's imported, 4 while it's
    /// unregistered (`LxssDistributionState` in WSL's `wslservice.idl`).
    pub states: Vec<(String, u32)>,
}

/// `State` of a distro that's installed, the only one `wsl --list` lists without `--all`.
const INSTALLED: u32 = 1;

impl Lxss {
    pub fn uid(&self, name: &str) -> Option<u32> {
        self.uids.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, uid)| *uid)
    }

    /// Whether `wsl --list` lists the distro: it's registered and not still being imported or
    /// unregistered. One without a `State` reads as installed.
    pub fn lists(&self, name: &str) -> bool {
        self.distros.iter().any(|d| d.name.eq_ignore_ascii_case(name))
            && self.states.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).is_none_or(|(_, state)| *state == INSTALLED)
    }

    /// The distro's own subkey, which only the Windows build writes to.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn key(&self, name: &str) -> Option<&str> {
        self.keys.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, key)| key.as_str())
    }
}

#[cfg(any(windows, test))]
pub fn lxss_from_registry(key: &crate::policy::RegKey) -> Lxss {
    use crate::policy::RegValue;
    let text = |values: &[(String, RegValue)], name: &str| match values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v) {
        Some(RegValue::Sz(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    };
    let default_key = text(&key.values, "DefaultDistribution");
    let dword = |values: &[(String, RegValue)], name: &str| match values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v) {
        Some(RegValue::Dword(n)) => Some(*n),
        _ => None,
    };
    let mut default = None;
    let mut uids = Vec::new();
    let mut keys = Vec::new();
    let mut states = Vec::new();
    for (sub, k) in &key.keys {
        let Some(name) = text(&k.values, "DistributionName") else { continue };
        if default_key.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(sub)) {
            default = Some(name.clone());
        }
        if let Some(uid) = dword(&k.values, "DefaultUid") {
            uids.push((name.clone(), uid));
        }
        if let Some(state) = dword(&k.values, "State") {
            states.push((name.clone(), state));
        }
        keys.push((name, sub.clone()));
    }
    Lxss { distros: from_registry(key), default, uids, keys, states }
}

/// WSL's registry entries, read once. Empty where there's no WSL or they couldn't be read.
pub fn lxss() -> Lxss {
    read_lxss().unwrap_or_default()
}

/// WSL's registry entries, or why they couldn't be read, in words.
pub fn try_lxss() -> Result<Lxss, String> {
    read_lxss().map_err(|e| e.to_string())
}

/// WSL's registry entries, or why they couldn't be read. With no WSL, or no distro ever registered,
/// there's no key, which reads as none.
pub fn read_lxss() -> std::io::Result<Lxss> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
        Ok(crate::policy::registry::read(HKEY_CURRENT_USER, LXSS_KEY)?.map(|key| lxss_from_registry(&key)).unwrap_or_default())
    }
    #[cfg(not(windows))]
    {
        Ok(Lxss::default())
    }
}

/// WSL Containers' sessions with a disk, from its sessions folder (`<storage>\wslc\sessions\<name>\storage.vhdx`).
pub fn sessions(base: &Path) -> Vec<Session> {
    let folder = base.join("wslc").join("sessions");
    let mut out: Vec<Session> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let disk = e.path().join("storage.vhdx");
            disk.is_file().then(|| Session { name: e.file_name().to_string_lossy().into_owned(), disk })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// What Quayside knows of its engines' distros.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    /// The distro Docker Engine runs in.
    pub docker: Option<String>,
}

/// A disk found, before anything is measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: String,
    pub owner: Owner,
    pub role: Role,
    pub label: String,
    /// The distro or WSL Containers session it belongs to.
    pub distro: Option<String>,
    pub path: PathBuf,
}

/// Whose a distro is.
pub fn owner_of(name: &str, known: &Known) -> Owner {
    let lower = name.to_ascii_lowercase();
    if known.docker.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(name)) {
        Owner::Docker
    } else if lower == crate::kube::cluster::DISTRO {
        Owner::Kubernetes
    } else if lower.starts_with("podman-") {
        Owner::Podman
    } else if DOCKER_DESKTOP.contains(&lower.as_str()) {
        Owner::DockerDesktop
    } else {
        Owner::Distro
    }
}

/// Whether Quayside may take a read-only look (`df`, memory) inside a running distro: anything but
/// another program's own distros, which aren't Quayside's or yours to look into.
pub fn may_look_inside(name: &str, known: &Known) -> bool {
    let lower = name.to_ascii_lowercase();
    owner_of(name, known) != Owner::DockerDesktop && !OTHER_PRODUCTS.contains(&lower.as_str())
}

pub fn label(owner: Owner, distro: &str) -> String {
    match owner {
        Owner::Wslc => "WSL Containers".into(),
        Owner::Docker => "Docker Engine".into(),
        Owner::Kubernetes => "Kubernetes".into(),
        Owner::Podman => "Podman".into(),
        Owner::DockerDesktop => "Docker Desktop".into(),
        Owner::Distro => distro.into(),
    }
}

/// Every disk: each WSL Containers session's, each WSL 2 distro's own, and the data disks Quayside
/// made for Docker Engine and its cluster (`engine::datadisk`), with Docker Desktop's data disk.
/// `exists` says whether a file is there, so tests can lay out a PC of their own.
pub fn disks(registered: &[Registered], sessions: &[Session], known: &Known, exists: &dyn Fn(&Path) -> bool) -> Vec<Found> {
    let mut out: Vec<Found> = sessions
        .iter()
        .map(|s| Found {
            id: format!("wslc:{}", s.name),
            owner: Owner::Wslc,
            role: Role::Session,
            label: label(Owner::Wslc, ""),
            distro: Some(s.name.clone()),
            path: s.disk.clone(),
        })
        .collect();
    for r in registered.iter().filter(|r| r.version == 2) {
        let owner = owner_of(&r.name, known);
        if owner == Owner::DockerDesktop {
            let lower = r.name.to_ascii_lowercase();
            // Docker Desktop's own distro is small; its data is on a disk beside it, or in an older
            // version's docker-desktop-data distro.
            let (id, path) = if lower == "docker-desktop" {
                ("docker-desktop:docker_data".to_string(), r.base.parent().map(|p| p.join("disk").join("docker_data.vhdx")))
            } else {
                (format!("docker-desktop:{lower}"), Some(r.disk()))
            };
            if let Some(path) = path.filter(|p| exists(p)) {
                out.push(Found { id, owner, role: Role::Data, label: label(owner, ""), distro: Some(r.name.clone()), path });
            }
            continue;
        }
        let id = match owner {
            Owner::Docker => "docker:system".to_string(),
            Owner::Kubernetes => "kubernetes:system".to_string(),
            Owner::Podman => format!("podman:{}", r.name),
            _ => format!("distro:{}", r.name),
        };
        if exists(&r.disk()) {
            out.push(Found { id, owner, role: Role::System, label: label(owner, &r.name), distro: Some(r.name.clone()), path: r.disk() });
        }
        if matches!(owner, Owner::Docker | Owner::Kubernetes) {
            let data = r.base.join(crate::engine::datadisk::FILE_NAME);
            if exists(&data) {
                let id = if owner == Owner::Docker { "docker:data" } else { "kubernetes:data" };
                out.push(Found { id: id.into(), owner, role: Role::Data, label: label(owner, &r.name), distro: Some(r.name.clone()), path: data });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{RegKey, RegValue};

    fn distro(name: &str, base: &str, version: Option<u32>) -> (String, RegKey) {
        let mut values = vec![("DistributionName".to_string(), RegValue::Sz(name.into())), ("BasePath".to_string(), RegValue::Sz(base.into()))];
        if let Some(v) = version {
            values.push(("Version".into(), RegValue::Dword(v)));
        }
        values.push(("Flags".into(), RegValue::Dword(15)));
        (format!("{{{name}}}"), RegKey { values, keys: Vec::new() })
    }

    #[test]
    fn reads_wsls_registry_entries() {
        let key = RegKey {
            values: vec![("DefaultDistribution".into(), RegValue::Sz("{x}".into()))],
            keys: vec![
                distro("Ubuntu-24.04", r"C:\Users\me\AppData\Local\wsl\{ba83}", Some(2)),
                distro("docker-desktop", r"\\?\C:\Users\me\AppData\Local\Docker\wsl\main", None),
                distro("Legacy", r"C:\Legacy", Some(1)),
                ("{broken}".into(), RegKey { values: vec![("BasePath".into(), RegValue::Sz(r"C:\x".into()))], keys: Vec::new() }),
            ],
        };
        let found = from_registry(&key);
        assert_eq!(found.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["docker-desktop", "Legacy", "Ubuntu-24.04"], "a key without a name is skipped");
        assert_eq!(found[0].base, PathBuf::from(r"C:\Users\me\AppData\Local\Docker\wsl\main"), "the long-path prefix goes");
        assert_eq!(found[0].version, 2, "Flags says WSL 2 when Version is missing");
        assert_eq!((found[1].version, found[2].vhd.as_str()), (1, "ext4.vhdx"));
    }

    #[test]
    fn reads_the_default_distro_and_each_ones_user() {
        let (ubuntu_key, mut ubuntu) = distro("Ubuntu-24.04", r"C:\wsl\ubuntu", Some(2));
        ubuntu.values.push(("DefaultUid".into(), RegValue::Dword(1000)));
        let key = RegKey {
            values: vec![("DefaultDistribution".into(), RegValue::Sz(ubuntu_key.to_ascii_uppercase()))],
            keys: vec![(ubuntu_key, ubuntu), distro("Alpine", r"C:\wsl\alpine", Some(2))],
        };
        let lxss = lxss_from_registry(&key);
        assert_eq!(lxss.default.as_deref(), Some("Ubuntu-24.04"), "the default's key matches whatever its case");
        assert_eq!((lxss.uid("ubuntu-24.04"), lxss.uid("Alpine")), (Some(1000), None), "a distro without DefaultUid starts as root");
        assert_eq!(lxss.key("Alpine"), Some("{Alpine}"));
        assert_eq!(lxss.distros.len(), 2);
        assert_eq!(lxss_from_registry(&RegKey::default()), Lxss::default());
    }

    #[test]
    fn lists_only_distros_wsl_has_finished_importing() {
        let with_state = |name: &str, state: Option<u32>| {
            let (key, mut values) = distro(name, &format!(r"C:\wsl\{name}"), Some(2));
            values.values.extend(state.map(|s| ("State".to_string(), RegValue::Dword(s))));
            (key, values)
        };
        let key = RegKey {
            values: Vec::new(),
            keys: vec![with_state("quayside-k3s", Some(1)), with_state("importing", Some(3)), with_state("unregistering", Some(4)), with_state("older", None)],
        };
        let lxss = lxss_from_registry(&key);
        assert!(lxss.lists("quayside-k3s") && lxss.lists("QUAYSIDE-K3S"), "an installed distro, whatever the case");
        assert!(!lxss.lists("importing") && !lxss.lists("unregistering"), "wsl --list leaves out a distro on its way in or out");
        assert!(lxss.lists("older"), "one without a State reads as installed");
        assert!(!lxss.lists("Ubuntu-24.04"), "one that isn't registered");
        assert!(!Lxss::default().lists("quayside-k3s"));
    }

    // WSL's folders are Windows paths, which join and compare as paths only on Windows.
    #[cfg(windows)]
    #[test]
    fn every_disk_has_an_owner() {
        let reg = |name: &str, base: &str| Registered { name: name.into(), base: PathBuf::from(base), vhd: "ext4.vhdx".into(), version: 2 };
        let registered = [
            reg("Ubuntu-24.04", r"C:\wsl\ubuntu"),
            reg("quayside-k3s", r"D:\Quayside\k3s"),
            reg("podman-machine-default", r"C:\podman"),
            reg("docker-desktop", r"C:\Docker\wsl\main"),
            reg("Debian", r"C:\wsl\debian"),
            Registered { version: 1, ..reg("Legacy", r"C:\legacy") },
        ];
        let sessions = [Session { name: "wslc-cli-me".into(), disk: PathBuf::from(r"C:\wslc\sessions\wslc-cli-me\storage.vhdx") }];
        let known = Known { docker: Some("Ubuntu-24.04".into()) };
        let present = [
            r"C:\wsl\ubuntu\ext4.vhdx",
            r"C:\wsl\ubuntu\quayside-data.vhdx",
            r"D:\Quayside\k3s\ext4.vhdx",
            r"C:\podman\ext4.vhdx",
            r"C:\Docker\wsl\disk\docker_data.vhdx",
            r"C:\wsl\debian\ext4.vhdx",
        ];
        let exists = |p: &Path| present.iter().any(|x| Path::new(x) == p);
        let found = disks(&registered, &sessions, &known, &exists);
        let summary: Vec<(&str, Owner, Role)> = found.iter().map(|f| (f.id.as_str(), f.owner, f.role)).collect();
        assert_eq!(
            summary,
            [
                ("wslc:wslc-cli-me", Owner::Wslc, Role::Session),
                ("docker:system", Owner::Docker, Role::System),
                ("docker:data", Owner::Docker, Role::Data),
                ("kubernetes:system", Owner::Kubernetes, Role::System),
                ("podman:podman-machine-default", Owner::Podman, Role::System),
                ("docker-desktop:docker_data", Owner::DockerDesktop, Role::Data),
                ("distro:Debian", Owner::Distro, Role::System),
            ],
            "WSL 1 distros have no disk, and the cluster's data disk isn't there yet"
        );
        assert_eq!(found[1].label, "Docker Engine");
        assert_eq!(found[6].label, "Debian");
        assert!(may_look_inside("Debian", &known) && may_look_inside("quayside-k3s", &known));
        assert!(!may_look_inside("docker-desktop", &known) && !may_look_inside("rancher-desktop", &known), "another program's distros stay closed");
    }
}
