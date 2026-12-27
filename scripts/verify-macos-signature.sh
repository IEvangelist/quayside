#!/usr/bin/env bash
# Checks a signed and notarized macOS build before a release uses it (docs/releasing.md, "macOS").
# The app Tauri built, the app inside the DMG and the app inside the updater's .app.tar.gz must
# each pass `codesign --verify --deep --strict`, run with the hardened runtime and exactly the
# entitlements in src-tauri/Entitlements.plist, be accepted by Gatekeeper (`spctl --assess`) as a
# notarized Developer ID app, and carry a stapled notarization ticket (`xcrun stapler validate`).
# The DMG itself has to be signed, notarized and stapled too. Writes a table to the job summary
# when there is one and exits 1 if any check fails.
#
#   scripts/verify-macos-signature.sh src-tauri/target/aarch64-apple-darwin/release/bundle
#
# The labels hold Markdown code spans, and the check functions run through check(), which the
# linter can't follow.
# shellcheck disable=SC2016,SC2317
set -uo pipefail

bundle=${1:?usage: scripts/verify-macos-signature.sh <bundle folder>}
root=$(cd "$(dirname "$0")/.." && pwd)
entitlements="$root/src-tauri/Entitlements.plist"
work=$(mktemp -d)
mounted=""
cleanup() {
  if [ -n "$mounted" ]; then hdiutil detach "$mounted" -quiet || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

failed=0
rows=()
# check <what> <label> <command...>: runs the command and records the result.
check() {
  local what=$1 label=$2 out
  shift 2
  if out=$("$@" 2>&1); then
    rows+=("| $what | $label | ✅ |")
  else
    rows+=("| $what | $label | ❌ $(tail -n 1 <<<"$out" | tr '|' '/') |")
    printf '::error title=macOS signing::%s: %s failed\n%s\n' "$what" "$label" "$out"
    failed=1
  fi
}

runtime() {
  local out
  out=$(codesign --display --verbose=2 "$1" 2>&1) || { echo "$out"; return 1; }
  grep -E '^CodeDirectory .*flags=0x[0-9a-f]+\([^)]*runtime' <<<"$out" || { echo "not signed with the hardened runtime: $(grep '^CodeDirectory' <<<"$out")"; return 1; }
}

same_entitlements() {
  local signed="$work/signed-entitlements.plist" want got
  codesign --display --entitlements - --xml "$1" >"$signed" 2>/dev/null || { echo "codesign couldn't read the entitlements"; return 1; }
  want=$(plutil -convert json -o - "$entitlements" | jq -cS .) || return 1
  got=$(plutil -convert json -o - "$signed" | jq -cS .) || { echo "signed without entitlements"; return 1; }
  [ "$got" = "$want" ] || { echo "signed with $got, not $want"; return 1; }
}

notarized() {
  local out
  out=$(spctl --assess --type execute --verbose=4 "$1" 2>&1)
  local status=$?
  echo "$out"
  [ "$status" -eq 0 ] && grep -q 'source=Notarized Developer ID' <<<"$out"
}

# A disk image is assessed as something opened, by its own signature.
notarized_dmg() {
  local out
  out=$(spctl --assess --type open --context context:primary-signature --verbose=4 "$1" 2>&1)
  local status=$?
  echo "$out"
  [ "$status" -eq 0 ] && grep -q 'source=Notarized Developer ID' <<<"$out"
}

check_app() {
  local what=$1 app=$2
  if [ ! -d "$app" ]; then
    rows+=("| $what | The app is there | ❌ $app is missing |")
    echo "::error title=macOS signing::$what: $app is missing"
    failed=1
    return
  fi
  check "$what" '`codesign --verify --deep --strict`' codesign --verify --deep --strict --verbose=2 "$app"
  check "$what" 'Hardened runtime' runtime "$app"
  check "$what" 'Entitlements match `Entitlements.plist`' same_entitlements "$app"
  check "$what" '`spctl --assess`: notarized Developer ID' notarized "$app"
  check "$what" '`xcrun stapler validate`' xcrun stapler validate "$app"
}

app=$(find "$bundle/macos" -maxdepth 1 -name '*.app' -type d | head -n 1)
check_app "App" "${app:-$bundle/macos/Quayside.app}"
codesign --display --verbose=2 "${app:-$bundle/macos/Quayside.app}" 2>&1 | grep -E '^(Identifier|Authority|TeamIdentifier)=' || true

dmg=$(find "$bundle/dmg" -maxdepth 1 -name '*.dmg' | head -n 1)
if [ -n "$dmg" ]; then
  check "DMG" '`codesign --verify`' codesign --verify --verbose=2 "$dmg"
  check "DMG" '`spctl --assess`: notarized Developer ID' notarized_dmg "$dmg"
  check "DMG" '`xcrun stapler validate`' xcrun stapler validate "$dmg"
  mkdir -p "$work/dmg"
  if hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$work/dmg" "$dmg" >/dev/null; then
    mounted="$work/dmg"
    check_app "App in the DMG" "$(find "$work/dmg" -maxdepth 1 -name '*.app' -type d | head -n 1)"
    hdiutil detach "$mounted" -quiet && mounted=""
  else
    rows+=("| DMG | Mounts | ❌ |")
    failed=1
  fi
else
  rows+=("| DMG | The DMG is there | ❌ no .dmg in $bundle/dmg |")
  failed=1
fi

tarball=$(find "$bundle/macos" -maxdepth 1 -name '*.app.tar.gz' | head -n 1)
if [ -n "$tarball" ]; then
  mkdir -p "$work/updater"
  tar -xzf "$tarball" -C "$work/updater"
  check_app "App in the updater's .app.tar.gz" "$(find "$work/updater" -maxdepth 1 -name '*.app' -type d | head -n 1)"
else
  rows+=("| Updater | The .app.tar.gz is there | ❌ no .app.tar.gz in $bundle/macos |")
  failed=1
fi

table=$(printf '%s\n' '| What | Check | Result |' '|---|---|---|' "${rows[@]}")
echo "$table"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  # The bundle folder is src-tauri/target/<target>/release/bundle.
  target=$(basename "$(dirname "$(dirname "$bundle")")")
  printf '### macOS signature: %s\n\n%s\n\n' "$target" "$table" >>"$GITHUB_STEP_SUMMARY"
fi
exit "$failed"
