#!/usr/bin/env bash
# Builds Quayside's Flatpak from this checkout, and with --bundle, a single-file bundle of it.
#
#   packaging/flatpak/build.sh [--arch x86_64|aarch64] [--install] [--bundle FILE]
#
# Needs flatpak, Node and git, and flatpak-builder 1.4 or later; without one on PATH it uses
# Flathub's (org.flatpak.Builder), which needs a D-Bus session (a desktop has one; elsewhere, run it
# with `dbus-run-session --`). It adds Flathub for the current user, installs the GNOME runtime, the
# SDK and its Rust and Node extensions, checks out Flathub's shared modules at a pinned commit,
# writes the metainfo with the release notes from CHANGELOG.md, and builds. The build itself
# downloads the pnpm and crates.io packages. --install installs the result for the current user.
set -euo pipefail

app_id=io.github.ievangelist.Quayside
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
# flathub/shared-modules, for libayatana-appindicator. Move it with care: a newer commit can change
# what the tray library is built from.
shared_modules_commit=34add58f536223b780a3c9f077980cdaa51fc81f

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
arch=$(flatpak --default-arch)
install=
bundle=
while [ $# -gt 0 ]; do
  case "$1" in
    --arch) arch=$2; shift 2 ;;
    --arch=*) arch=${1#*=}; shift ;;
    --install) install=1; shift ;;
    --bundle) bundle=$2; shift 2 ;;
    --bundle=*) bundle=${1#*=}; shift ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

# The bundle's path is relative to where this was run from, not to this folder.
[ -z "$bundle" ] || bundle=$(realpath -m "$bundle")

cd "$here"
flatpak remote-add --user --if-not-exists flathub "$flathub"
# The runtime, the SDK and the SDK extensions the manifest names, installed here rather than by
# the builder, since Flathub's builder runs in a sandbox of its own. The extensions' branch is the
# one the SDK asks for.
runtime_version=$(sed -n 's/^runtime-version: *"\{0,1\}\([^"]*\)"\{0,1\} *$/\1/p' "$app_id.yml")
flatpak install --user --noninteractive --or-update --arch="$arch" flathub \
  "org.gnome.Platform//$runtime_version" "org.gnome.Sdk//$runtime_version"
sdk_metadata=$(flatpak info --user --show-metadata --arch="$arch" "org.gnome.Sdk//$runtime_version")
extensions=$(awk -F' *= *' '/^\[Extension org.freedesktop.Sdk.Extension\]/ { on = 1; next } /^\[/ { on = 0 }
  on && ($1 == "version" || $1 == "versions") { split($2, v, ";"); print v[1]; exit }' <<<"$sdk_metadata")
if [ -z "$extensions" ]; then
  echo "org.gnome.Sdk//$runtime_version names no branch for SDK extensions:" >&2
  echo "$sdk_metadata" >&2
  exit 1
fi
flatpak install --user --noninteractive --or-update --arch="$arch" flathub \
  "org.freedesktop.Sdk.Extension.rust-stable//$extensions" "org.freedesktop.Sdk.Extension.node24//$extensions"

if [ "$(git -C shared-modules rev-parse HEAD 2>/dev/null || true)" != "$shared_modules_commit" ]; then
  rm -rf shared-modules
  git init -q shared-modules
  git -C shared-modules fetch -q --depth 1 https://github.com/flathub/shared-modules.git "$shared_modules_commit"
  git -C shared-modules checkout -q FETCH_HEAD
fi

node metainfo.mjs --out build

if command -v flatpak-builder >/dev/null; then
  builder=(flatpak-builder)
else
  flatpak install --user --noninteractive --or-update flathub org.flatpak.Builder
  builder=(flatpak run --command=flatpak-builder org.flatpak.Builder)
fi
# rofiles-fuse needs FUSE, which containers and CI runners often lack; it only saves disk space.
"${builder[@]}" --user --arch="$arch" --disable-rofiles-fuse --force-clean \
  --repo=repo ${install:+--install} builddir "$app_id.yml"

if [ -n "$bundle" ]; then
  mkdir -p "$(dirname "$bundle")"
  # --runtime-repo lets `flatpak install` fetch the GNOME runtime from Flathub when it's missing.
  flatpak build-bundle --arch="$arch" --runtime-repo="$flathub" repo "$bundle" "$app_id"
  echo "Wrote $bundle ($(du -h "$bundle" | cut -f1))"
fi
