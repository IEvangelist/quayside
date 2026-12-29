#!/usr/bin/env bash
# What a Quayside release carries for the microVM runtime (docs/releasing.md, "The microVM
# runtime"). It checks NVX's pinned release (src-tauri/src/sandbox/microvm/nvx-release.json), keeps
# its openvmm.exe for the Windows signing job, builds the corresponding source of its Linux kernel
# and Alpine initramfs with NVX's own tools at the pinned commit, and writes the runtime's notices.
# Release dry runs and CI run it too, without publishing anything.
#
# Usage: scripts/microvm-runtime.sh <NVX checkout at the pinned commit> <output folder>
# Needs curl, jq, unzip, git, python3, patch, tar, gzip and Docker.
#
# Writes <output>/sign/openvmm.exe and, for the release, <output>/release/:
#   microvm-linux-source-<kernel>.tar.gz, microvm-alpine-source-<tag>.tar.gz,
#   microvm-runtime-NOTICES.md and the package lists of the initramfs and the userland.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
pins="$root/src-tauri/src/sandbox/microvm/nvx-release.json"
pin() { jq -er ".$1" "$pins"; }
fail() {
  echo "::error title=microVM runtime::$1"
  exit 1
}

[ "$#" -eq 2 ] || fail "Usage: scripts/microvm-runtime.sh <NVX checkout> <output folder>"
nvx="$(cd "$1" && pwd)"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
tag="$(pin tag)"
commit="$(pin commit)"
kernel="$(pin kernel)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

head="$(git -C "$nvx" rev-parse HEAD)"
[ "$head" = "$commit" ] || fail "The NVX checkout is at $head, not the pinned $commit."

echo "Downloading NVX $tag"
curl -fsSL --retry 3 -o "$work/nvx.zip" "$(pin url)"
actual="$(sha256sum "$work/nvx.zip" | cut -d' ' -f1)"
[ "$actual" = "$(pin sha256)" ] || fail "$(pin url) didn't match its pin: expected $(pin sha256), got $actual."
unzip -q "$work/nvx.zip" -d "$work"
release="$work/$(pin root)"

openvmm="$release/$(pin openvmm)"
actual="$(sha256sum "$openvmm" | cut -d' ' -f1)"
[ "$actual" = "$(pin openvmmSha256)" ] || fail "openvmm.exe didn't match its pin: expected $(pin openvmmSha256), got $actual."
digest="$(python3 "$root/scripts/pe-digest.py" "$openvmm")"
[ "$digest" = "$(pin openvmmPeSha256)" ] || fail "openvmm.exe's PE digest is $digest, not the pinned $(pin openvmmPeSha256)."
mkdir -p "$out/sign" "$out/release"
cp "$openvmm" "$out/sign/openvmm.exe"

# The kernel's configuration is the one the release says it was built with.
config="$release/$(pin kernelConfig)"
actual="$(sha256sum "$config" | cut -d' ' -f1)"
expected="$(jq -er .linux.config_sha256 "$release/SOURCE-MANIFEST.json")"
[ "$actual" = "$expected" ] || fail "$(pin kernelConfig) isn't the configuration NVX's manifest names: expected $expected, got $actual."

linux="microvm-linux-source-$kernel.tar.gz"
alpine="microvm-alpine-source-$tag.tar.gz"
initramfs_packages="$release/$(pin initramfsPackages)"
userland_packages="$release/$(pin userlandPackages)"
echo "Building the Linux $kernel source archive"
(cd "$nvx" && python3 scripts/nvx.py create-linux-source-archive --config "$config" --output "$out/release/$linux")
echo "Collecting the Alpine sources"
# Alpine's GitLab refuses clones from CI runners (HTTP 418), so the recipes come from its mirror on
# GitHub: the collector fetches from the origin of the clone it's given.
branch="$(jq -er .alpine_branch "$initramfs_packages")"
git clone --quiet --filter=blob:none --no-checkout --single-branch --branch "${branch#v}-stable" \
  https://github.com/alpinelinux/aports.git "$work/aports"
(cd "$nvx" && python3 scripts/nvx.py collect-alpine-sources "$initramfs_packages" --output "$work/alpine" --cache "$work/aports")
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$work" -cf - alpine | gzip -9 -n > "$out/release/$alpine"
cp "$initramfs_packages" "$userland_packages" "$out/release/"

notices="$out/release/microvm-runtime-NOTICES.md"
{
  cat <<EOF
# Notices for the microVM runtime

Quayside's microVM sandboxes on Windows run OpenVMM with NVX's Linux kernel, its $(pin initramfs) initramfs and its $(pin userland) userland. Quayside downloads them from NVX release [$tag](https://github.com/microsoft/nvx/releases/tag/$tag), built from commit [$commit](https://github.com/microsoft/nvx/tree/$commit), the first time someone uses them, and checks each file against the SHA-256 it pins.

| Component | License | Source |
|---|---|---|
| OpenVMM | MIT | [microsoft/openvmm](https://github.com/microsoft/openvmm) |
| NVX and its guest programs | MIT | [microsoft/nvx at $commit](https://github.com/microsoft/nvx/tree/$commit) |
| Linux $kernel with NVX's patches | GPL-2.0-only | \`$linux\`, attached to this release |
| $(pin initramfs) initramfs | Each package's own: GPL-1.0 to GPL-3.0, LGPL, MIT, BSD, Apache-2.0, MPL-2.0, ISC, Zlib and public domain. \`$(basename "$(pin initramfsPackages)")\` lists them | \`$alpine\`, attached to this release |
| $(pin userland) userland | Each package's own. \`$(basename "$(pin userlandPackages)")\` lists them | Canonical's archive at [launchpad.net/ubuntu](https://launchpad.net/ubuntu), at the versions listed |

The texts of the licenses and NVX's own notices follow.
EOF
  for file in LICENSE licenses/LICENSE-OPENVMM licenses/COPYING-LINUX; do
    printf '\n## %s\n\n```text\n' "$file"
    cat "$release/$file"
    printf '\n```\n'
  done
  printf '\n## THIRD_PARTY_NOTICES.md\n\n'
  cat "$release/THIRD_PARTY_NOTICES.md"
} > "$notices"

echo "The microVM runtime's release files:"
(cd "$out" && find . -type f -printf '%10s  %p\n' | sort -k2)
