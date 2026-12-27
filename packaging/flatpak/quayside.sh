#!/bin/sh
# Starts Quayside inside its Flatpak sandbox. Quayside runs engine CLIs on the host (host-run), and
# some of them write files Quayside reads back, such as an image exported for a scan. The sandbox's
# /tmp is its own, so temporary files go to the app's cache folder, which has the same path inside
# the sandbox and on the host.
TMPDIR="${XDG_CACHE_HOME:-$HOME/.var/app/${FLATPAK_ID:-io.github.ievangelist.Quayside}/cache}/tmp"
export TMPDIR
mkdir -p "$TMPDIR"
exec /app/libexec/quayside/quayside "$@"
