#!/usr/bin/env bash
# End-to-end checks for the installed Flatpak against the Docker Engine and Podman on this machine:
# first the host bridge (host-run) on its own, then Quayside in its sandbox, asked through its MCP
# server what it sees on the host.
#
#   dbus-run-session -- packaging/flatpak/e2e.sh
#
# flatpak-spawn reaches the host through the session bus, so run it inside a D-Bus session. Needs
# the Flatpak installed for the current user (build.sh --install), docker and podman on the host,
# and xvfb-run and jq. Writes a Markdown report to $GITHUB_STEP_SUMMARY when that's set.
set -uo pipefail

app=io.github.ievangelist.Quayside
report=${GITHUB_STEP_SUMMARY:-/dev/null}
logs=${E2E_LOGS:-$PWD/flatpak-e2e}
mkdir -p "$logs"
failures=0

result() {
  if [ "$1" = 0 ]; then
    echo "PASS: $2"
    echo "| $2 | ✅ Passed |" >>"$report"
  else
    echo "::error title=Flatpak end to end::$2"
    echo "| $2 | ❌ Failed |" >>"$report"
    failures=$((failures + 1))
  fi
}
check() {
  local name=$1
  shift
  "$@"
  result $? "$name"
}

host_run() { flatpak run --command=/app/libexec/quayside/host-run "$app" "$@"; }
in_sandbox() { flatpak run --command=bash "$app" -c "$1"; }
median() { sort -n | awk '{ v[NR] = $1 } END { print (NR % 2 ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2) }'; }
p95() { sort -n | awk '{ v[NR] = $1 } END { i = int(NR * 0.95 + 0.999); print v[i < 1 ? 1 : i] }'; }

{
  echo "## Flatpak on $(uname -m)"
  echo
  echo "| Check | Result |"
  echo "|---|---|"
} >>"$report"

# --- The host bridge --------------------------------------------------------------------------

docker_version=$(docker version --format '{{.Server.Version}}')
podman_version=$(podman version --format '{{.Client.Version}}')
check "Runs docker on the host (Docker Engine $docker_version)" \
  test "$(host_run /usr/bin/docker version --format '{{.Server.Version}}')" = "$docker_version"
check "Runs podman on the host (Podman $podman_version)" \
  test "$(host_run /usr/bin/podman version --format '{{.Client.Version}}')" = "$podman_version"

host_run /bin/sh -c 'exit 7'
check "Passes the exit status back" test $? = 7

check "Passes standard input through" test "$(echo hello | host_run /bin/cat)" = hello

out=$(flatpak run --env=DOCKER_HOST=unix:///nonexistent/quayside-e2e.sock --command=/app/libexec/quayside/host-run "$app" \
  /usr/bin/docker version 2>&1)
check "Passes engine variables such as DOCKER_HOST on" grep -q nonexistent/quayside-e2e.sock <<<"$out"

out=$(flatpak run --env=QUAYSIDE_E2E_PRIVATE=1 --command=/app/libexec/quayside/host-run "$app" /usr/bin/env)
check "Keeps the sandbox's other variables in the sandbox" test "$(grep -c QUAYSIDE_E2E_PRIVATE <<<"$out")" = 0

in_sandbox '/app/libexec/quayside/host-run /usr/bin/sleep 271 & sleep 3; kill -9 $!; sleep 3'
# Anchored, so the pattern doesn't find the shell running this check.
check "Ends the host program when its sandbox side is killed" bash -c '! pgrep -f "^/usr/bin/sleep 271$" >/dev/null'

# Each call through host-run against the same call straight on the host.
for _ in $(seq 20); do
  start=$(date +%s%N)
  docker version --format x >/dev/null
  echo $((($(date +%s%N) - start) / 1000000))
done >"$logs/direct.txt"
# shellcheck disable=SC2016 # Expanded inside the sandbox.
in_sandbox 'for _ in $(seq 20); do s=$(date +%s%N); /app/libexec/quayside/host-run /usr/bin/docker version --format x >/dev/null; echo $((($(date +%s%N) - s) / 1000000)); done' \
  >"$logs/bridged.txt"
direct=$(median <"$logs/direct.txt")
bridged=$(median <"$logs/bridged.txt")
bridged_p95=$(p95 <"$logs/bridged.txt")
overhead=$(awk -v a="$bridged" -v b="$direct" 'BEGIN { printf "%d", a - b }')
# docs/performance.md: the bridge adds under 50 ms to a call.
check "host-run adds ${overhead} ms to a call (median of 20; ${bridged} ms against ${direct} ms, p95 ${bridged_p95} ms)" \
  test "$overhead" -lt 50

# --- Quayside in its sandbox ------------------------------------------------------------------

home=$HOME/quayside-flatpak-e2e
rm -rf "$home"
mkdir -p "$home"
echo '{"enabled":true}' >"$home/mcp.json"
# Docker Engine as the engine in use, as if chosen on the welcome screen.
echo '{"engine":"docker"}' >"$home/settings.json"
docker rm -f quayside-e2e-web >/dev/null 2>&1
docker run -d --name quayside-e2e-web nginx:alpine >/dev/null

xvfb-run -a flatpak run --env=QUAYSIDE_HOME="$home" "$app" >"$logs/app.log" 2>&1 &
socket="$XDG_RUNTIME_DIR/app/$app/quayside-$(id -u)/mcp.sock"
for _ in $(seq 90); do
  [ -S "$socket" ] && break
  sleep 1
done
check "Quayside starts in the sandbox and its MCP server listens where the host sees it" test -S "$socket"

# One tool call through `flatpak run ... mcp`, as an agent makes it: prints the tool's text answer.
mcp_call() {
  local out
  out=$({
    echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"flatpak-e2e","version":"1"}}}'
    echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    printf '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"%s","arguments":{}}}\n' "$1"
    sleep 4
  } | timeout 60 flatpak run --env=QUAYSIDE_HOME="$home" "$app" mcp 2>>"$logs/mcp.err")
  echo "$out" >>"$logs/mcp.jsonl"
  jq -r 'select(.id == 2) | .result.content[0].text' <<<"$out" 2>/dev/null
}
# The window picks the saved engine once it has looked for engines; until then there's none in use.
engines=""
for _ in $(seq 20); do
  engines=$(mcp_call get_engines)
  [ -n "$(jq -r '.active // empty' <<<"$engines" 2>/dev/null)" ] && break
  sleep 2
done
containers=$(mcp_call list_containers)
echo "$engines" >"$logs/engines.json"
echo "$containers" >"$logs/containers.json"
check "An agent reaches Quayside in the sandbox through flatpak run ... mcp" test -n "$engines"
check "Quayside finds Docker Engine on the host and it's ready" \
  jq -e '.engines[] | select(.kind == "docker") | .state | tostring | test("ready"; "i")' <<<"$engines"
check "Quayside finds Podman on the host" jq -e '.engines[] | select(.kind == "podman")' <<<"$engines"
# shellcheck disable=SC2016 # $docker is jq's variable.
check "Settings show the host's docker, not the script that runs it" \
  jq -e --arg docker "$(command -v docker)" '.engines[] | select(.kind == "docker") | .executable == $docker' <<<"$engines"
check "Quayside lists the host's containers (quayside-e2e-web)" grep -q quayside-e2e-web <<<"$containers"

start=$(date +%s)
timeout 30 xvfb-run -a flatpak run --env=QUAYSIDE_HOME="$home" "$app" >"$logs/second.log" 2>&1
code=$?
check "A second launch hands off to the running copy and exits (code $code in $(($(date +%s) - start)) s)" test "$code" = 0

flatpak kill "$app" >/dev/null 2>&1
sleep 2
check "Quayside didn't panic" bash -c "! grep -qi panicked '$logs/app.log'"
docker rm -f quayside-e2e-web >/dev/null 2>&1

echo >>"$report"
echo "$failures failed."
exit $((failures > 0))
