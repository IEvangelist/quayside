//! The fast path: while Docker Engine in a WSL distro is the engine selected in Quayside, its
//! socket is shared at `/mnt/wsl/quayside/docker.sock`, which every WSL 2 distro sees, and each
//! distro's relay goes straight to it. Those calls skip Quayside's Docker API, so they aren't in its
//! call log; Settings says so. Nothing is shared while no distro is turned on.

use std::sync::Mutex;

use super::wsl::{self, As};
use crate::{engine::Backend, engine::model::EngineKind, locks::LockExt};

pub const SOCKET: &str = quayside_wsl_relay::paths::FAST_PATH;

/// Shares the engine's socket. A bind mount under `/mnt/wsl` reaches every WSL 2 distro.
pub const MOUNT: &str = r#"set -e
[ -S /var/run/docker.sock ] || { echo "Docker Engine's socket isn't at /var/run/docker.sock" >&2; exit 3; }
mkdir -p /mnt/wsl/quayside
grep -qs ' /mnt/wsl/quayside/docker.sock ' /proc/self/mounts && exit 0
[ -e /mnt/wsl/quayside/docker.sock ] || : > /mnt/wsl/quayside/docker.sock
mount --bind /var/run/docker.sock /mnt/wsl/quayside/docker.sock"#;

pub const UNMOUNT: &str = r#"umount /mnt/wsl/quayside/docker.sock 2>/dev/null
rm -f /mnt/wsl/quayside/docker.sock
rmdir /mnt/wsl/quayside 2>/dev/null
true"#;

/// The distro whose Docker Engine is shared now.
static SHARED: Mutex<Option<String>> = Mutex::new(None);

pub fn shared() -> Option<String> {
    SHARED.lock_safe().clone()
}

/// Forgets that `distro`'s socket is shared, after it stopped (Resource saver rests it): the mount
/// went with it, so following the engine again mounts it afresh.
pub fn forget(distro: &str) {
    let mut shared = SHARED.lock_safe();
    if shared.as_deref() == Some(distro) {
        *shared = None;
    }
}

/// The distro whose socket to share for this engine: Docker Engine running in a WSL distro.
pub fn distro_for(backend: &Backend) -> Option<String> {
    (backend.kind == EngineKind::Docker).then(|| crate::engine::wsl::distro_of(&backend.prefix).map(str::to_string)).flatten()
}

/// Shares the engine's socket when it's Docker Engine in a distro and a distro is turned on, and
/// stops sharing the one before. Runs in the background.
pub fn follow(backend: Option<Backend>, any_on: bool) {
    let wanted = backend.as_ref().and_then(distro_for).filter(|_| any_on);
    let current = shared();
    if wanted == current {
        return;
    }
    let Some(wsl_exe) = wsl::exe() else { return };
    tauri::async_runtime::spawn(async move {
        if let Some(old) = current {
            let _ = wsl::script(&wsl_exe, &old, As::Root, UNMOUNT, &[], None).await;
            *SHARED.lock_safe() = None;
        }
        if let Some(distro) = wanted {
            match wsl::script(&wsl_exe, &distro, As::Root, MOUNT, &[], None).await {
                Ok(ran) if ran.ok() => *SHARED.lock_safe() = Some(distro),
                Ok(ran) => crate::telemetry::warn("WSL distros · fast path", &distro, &ran.error()),
                Err(e) => crate::telemetry::warn("WSL distros · fast path", &distro, &e.to_string()),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(kind: EngineKind, prefix: &[&str]) -> Backend {
        Backend { kind, exe: std::path::PathBuf::from("wsl.exe"), prefix: prefix.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn only_docker_engine_in_a_distro_is_shared() {
        assert_eq!(distro_for(&backend(EngineKind::Docker, &["-d", "Ubuntu-24.04", "--exec", "docker"])).as_deref(), Some("Ubuntu-24.04"));
        assert_eq!(distro_for(&backend(EngineKind::Docker, &[])), None, "Docker Desktop or a docker CLI on Windows");
        assert_eq!(distro_for(&backend(EngineKind::Wslc, &[])), None);
        assert_eq!(distro_for(&backend(EngineKind::Podman, &["-d", "podman-machine-default"])), None);
    }

    #[test]
    fn the_shared_socket_is_a_bind_mount_that_comes_off_cleanly() {
        assert!(MOUNT.contains("mount --bind /var/run/docker.sock /mnt/wsl/quayside/docker.sock"));
        assert!(MOUNT.contains("grep -qs ' /mnt/wsl/quayside/docker.sock ' /proc/self/mounts && exit 0"), "mounting twice is a no-op");
        assert!(UNMOUNT.starts_with("umount /mnt/wsl/quayside/docker.sock") && UNMOUNT.trim_end().ends_with("true"));
        assert_eq!(SOCKET, "/mnt/wsl/quayside/docker.sock");
    }
}
