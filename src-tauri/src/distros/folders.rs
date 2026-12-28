//! Folders a container mounts from a WSL distro, shared with an engine in WSL's own VM (Docker
//! Engine in another distro, Docker Desktop) under `/mnt/wsl`, which every WSL 2 distro shares
//! (`dockerapi::distro` decides when). A share is a bind mount in the distro, made as root when a
//! container that mounts the folder is created, and again when it starts after WSL restarted, which
//! ends every share. Turning Docker off in the distro stops sharing its folders.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::wsl::{self, As};

/// The folder shares go under in every distro, one folder per distro.
pub const ROOT: &str = "/mnt/wsl/quayside/mounts";

/// A folder shared for a container: where it is in the distro, and its name under the distro's
/// folder in `ROOT`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub source: String,
    /// Made when it's missing, as Docker does for `-v`; a bind mount (`--mount`) needs it there.
    #[serde(default)]
    pub create: bool,
}

impl Folder {
    pub fn new(source: &str, create: bool) -> Self {
        Self { id: super::changes::sha256_hex(source.as_bytes())[..16].to_string(), source: source.to_string(), create }
    }
}

/// The distro's folder under `ROOT`: its name, with anything but letters, digits, `.`, `_` and `-`
/// made a `_`.
pub fn dir_name(distro: &str) -> String {
    distro.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

/// As root: `$1` is the distro's folder under `ROOT`, then each folder's id, path and whether to
/// make it when it's missing. A folder already shared stays as it is.
pub const SHARE: &str = r#"grep -qs ' /mnt/wsl ' /proc/self/mounts || { echo "This distro runs on WSL 1, which has no /mnt/wsl to share folders through." >&2; exit 6; }
d=/mnt/wsl/quayside/mounts/$1; shift
while [ $# -ge 3 ]; do id=$1 src=$2 make=$3; shift 3; at=$d/$id
  if [ ! -e "$src" ]; then
    [ "$make" = 1 ] || { echo "bind source path does not exist: $src" >&2; exit 3; }
    mkdir -p "$src" || exit 4
  fi
  grep -qs " $at " /proc/self/mounts && continue
  mkdir -p "$d" || exit 5
  if [ -d "$src" ]; then mkdir -p "$at"; else [ -e "$at" ] || : > "$at"; fi
  mount --bind "$src" "$at" || exit 5
done"#;

/// As root: stops sharing every folder of the distro whose folder under `ROOT` is `$1`. A share is
/// unmounted before its placeholder goes, and only an empty folder or file is ever removed, so
/// nothing is deleted through a share.
pub const UNSHARE: &str = r#"d=/mnt/wsl/quayside/mounts/$1
[ -d "$d" ] || exit 0
for m in "$d"/*; do
  [ -e "$m" ] || continue
  if grep -qs " $m " /proc/self/mounts; then umount -l "$m" || continue; fi
  if [ -d "$m" ]; then rmdir "$m"; elif [ ! -s "$m" ]; then rm -f "$m"; fi
done
rmdir "$d" /mnt/wsl/quayside/mounts /mnt/wsl/quayside 2>/dev/null
true"#;

/// Shares `folders` from `distro`. `Err` says why one couldn't be, in Docker's words where it has them.
pub async fn share(distro: &str, folders: &[Folder]) -> Result<(), String> {
    let wsl_exe = wsl::exe().ok_or("WSL isn't installed, so Quayside can't share folders from WSL distros.")?;
    let mut values = vec![dir_name(distro)];
    for folder in folders {
        values.extend([folder.id.clone(), folder.source.clone(), if folder.create { "1" } else { "0" }.to_string()]);
    }
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    let ran = wsl::script(&wsl_exe, distro, As::Root, SHARE, &values, None).await.map_err(|e| e.to_string())?;
    match ran.code {
        Some(0) => Ok(()),
        Some(3) => Err(format!("invalid mount config for type \"bind\": {}", ran.stderr.trim())),
        Some(6) => Err(ran.stderr.trim().to_string()),
        _ => Err(format!("Quayside couldn't share a folder from {distro} with the engine: {}", ran.error())),
    }
}

/// Stops sharing every folder of `distro`, as far as it can.
pub async fn unshare(wsl_exe: &Path, distro: &str) {
    let _ = wsl::script(wsl_exe, distro, As::Root, UNSHARE, &[&dir_name(distro)], None).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_distro_has_a_folder_and_each_path_a_name() {
        assert_eq!(dir_name("Ubuntu-24.04"), "Ubuntu-24.04");
        assert_eq!(dir_name("my distro/../x"), "my_distro_.._x");
        let folder = Folder::new("/home/dev/shop", true);
        assert_eq!(folder.id.len(), 16);
        assert_eq!(folder.id, Folder::new("/home/dev/shop", false).id, "the same folder, the same share");
        assert_ne!(folder.id, Folder::new("/home/dev/shop/web", true).id);
    }

    #[test]
    fn stopping_sharing_never_deletes_through_a_share() {
        assert!(!UNSHARE.contains("rm -r"), "only empty folders and files go");
        let unmount = UNSHARE.find("umount -l").unwrap();
        assert!(unmount < UNSHARE.find("rmdir \"$m\"").unwrap() && unmount < UNSHARE.find("rm -f").unwrap(), "a share is unmounted first");
        assert!(UNSHARE.contains("umount -l \"$m\" || continue"), "one that won't unmount is left alone");
    }
}
