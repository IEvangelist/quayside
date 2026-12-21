#!/usr/bin/env bash
# Records Apple's `container` CLI on this Mac: every command's help, and the JSON it prints for
# images, networks, volumes and a created container. Writes to $1 (default ./capture).
set -u
out="${1:-capture}"
mkdir -p "$out/help" "$out/json" "$out/text"

# swift-argument-parser lists subcommands under "SUBCOMMANDS:" headings (one per group); walk them all.
walk() {
  local name="$*"
  local file="$out/help/$(echo "$name" | tr ' ' '_').txt"
  container ${name#container} --help > "$file" 2>&1 || true
  awk '/SUBCOMMANDS:$/{on=1;next} /^$/{on=0} on&&/^  [a-z]/{sub(",","",$1); print $1}' "$file" | while read -r sub; do
    [ "$sub" = "help" ] && continue
    walk "$name $sub"
  done
}
walk container

run() { # run <file> <args...>: stdout and stderr, then the exit code
  local file="$1"; shift
  { container "$@"; echo "exit=$?"; } > "$file" 2>&1
}

run "$out/text/version.txt" --version
run "$out/text/system-status.txt" system status
run "$out/json/system-status.json" system status --format json
run "$out/text/system-version.txt" system version
run "$out/json/system-version.json" system version --format json
run "$out/text/system-property-list.txt" system property list
run "$out/json/system-property-list.json" system property list --format json
run "$out/text/system-df.txt" system df
run "$out/json/system-df.json" system df --format json
run "$out/text/system-dns-list.txt" system dns list

run "$out/text/pull-alpine.txt" image pull docker.io/library/alpine:3.21
run "$out/text/pull-nginx.txt" image pull docker.io/library/nginx:1.29-alpine
run "$out/text/image-tag.txt" image tag docker.io/library/alpine:3.21 quayside/capture:1
run "$out/json/image-list.json" image list --format json
run "$out/text/image-list.txt" image list
run "$out/json/image-inspect.json" image inspect docker.io/library/alpine:3.21

run "$out/text/network-create.txt" network create quayside-capture
run "$out/json/network-list.json" network list --format json
run "$out/json/network-inspect.json" network inspect quayside-capture
run "$out/text/volume-create.txt" volume create quayside-capture
run "$out/json/volume-list.json" volume list --format json
run "$out/json/volume-inspect.json" volume inspect quayside-capture

mkdir -p "$HOME/quayside-capture-bind" && echo hi > "$HOME/quayside-capture-bind/hello.txt"
run "$out/text/create.txt" create --name quayside-capture -p 127.0.0.1:18080:80 -e GREETING=hello -l dev.quayside.test=1 \
  -v quayside-capture:/data -v "$HOME/quayside-capture-bind:/bind" --network quayside-capture --cpus 1 --memory 512M \
  docker.io/library/nginx:1.29-alpine
run "$out/json/list-all.json" list --all --format json
run "$out/text/list-all.txt" list --all
run "$out/json/inspect.json" inspect quayside-capture
run "$out/text/start.txt" start quayside-capture
run "$out/text/logs.txt" logs quayside-capture
run "$out/json/stats.json" stats --no-stream --format json quayside-capture
run "$out/json/list-after-start.json" list --all --format json
run "$out/text/run-rm.txt" run --rm docker.io/library/alpine:3.21 true
run "$out/text/builder-status.txt" builder status
run "$out/json/builder-status.json" builder status --format json

run "$out/text/delete.txt" delete --force quayside-capture
run "$out/text/network-delete.txt" network delete quayside-capture
run "$out/text/volume-delete.txt" volume delete quayside-capture
run "$out/text/image-delete.txt" image delete quayside/capture:1
run "$out/json/image-list-after.json" image list --format json
