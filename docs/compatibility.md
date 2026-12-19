# Engine compatibility matrix

Evidence gathered on Windows 10.0.26300 (x64) with WSL 3.1.0.0, WSL Containers (`wslc`) 3.1.0.0 and kernel 6.18.64.2-1. Docker Engine and Podman aren't installed on the test machine yet, so their columns reflect the adapter design and documented output, not a verified run. Docker Engine shares WSL Containers' Docker-format JSON, so it reuses the parsers verified on real `wslc` output.

Legend: **Yes**: verified on a real engine. **Built**: implemented against documented output and covered by unit tests, but not yet run on hardware. **No**: the engine can't do it, and Quayside disables it with a reason. **Not yet**: planned and not built.

| Workflow | WSL Containers | Docker Engine | Podman | Evidence |
|---|---|---|---|---|
| Detect engine, version and readiness | Yes | Built | Built | `wslc version`, `wslc info --format json`; `podman --version`, `podman machine list --format json` |
| Start a stopped engine or create its machine | Not needed (on demand) | No (start the service yourself) | Built | `podman machine start` / `podman machine init --now`, run only from a user action |
| List containers with state, health, ports and Compose labels | Yes | Built | Built | `src-tauri/tests/wslc_live.rs` |
| Start, stop, restart, kill, remove | Yes | Built | Built | `src-tauri/tests/wslc_live.rs` |
| Pause and resume | No | Built | Built | `wslc pause` → "Unrecognized command"; the UI disables Pause with the reason |
| Follow logs with timestamps | Yes | Built | Built | `logs --follow --timestamps --tail N`; stdout and stderr are merged by timestamp |
| Live CPU, memory, network and PIDs | Yes (snapshot, ~1 s per call) | Built | Built | `wslc stats --no-trunc --format json`; polled every 3 s while visible |
| Inspect containers, images, volumes and networks | Yes | Built | Built | `wslc inspect --type <t>` |
| Event stream (create, start, die, stop and so on) | Yes | Built | Built | `wslc events --format json`; reconnects with backoff |
| Health transitions | Polled | Polled | Polled | Quayside polls every 2 s while anything is starting, and every 15 s otherwise |
| Image pull with live per-layer bytes | Yes (through ConPTY) | Built | Built | Piped output is block-buffered until exit, so pulls run in a pseudo-console |
| Image list, remove, prune | Yes | Built | Built |  |
| Volume list, create, remove, prune | Yes | Built | Built | Named volumes persist across container restarts |
| Network list, create (internal), remove, prune | Yes | Built | Built | `bridge`, `host` and `none` are built in |
| Publish ports to `localhost` and `127.0.0.1` | Yes | Built | Unverified | `-p 18081:80` reachable from Windows |
| Bind mounts from Windows paths | Yes | Built | Unverified | `-v %TEMP%\dir:/w` |
| Container DNS | Yes | Built | Unverified | `nslookup github.com` from a container |
| Health checks | Yes | Built | Built | `--health-cmd` reported as healthy and starting |
| `exec -d` returns immediately | No (blocks) | Unverified | Unverified | Spike: `wslc exec -d` didn't return within 15 s |
| Interactive exec terminal | Yes | Built | Built | `exec -it <id> sh -c 'bash or sh'` in a pseudo-console with xterm.js; resize, exit codes and tab switching verified |
| Browse container files | Yes | Built | Built | `exec` runs a POSIX `stat` listing; images without `sh` show an explanation |
| Download and upload files and folders | Yes | Built | Built | `cp` both ways; folder downloads need a trailing separator on WSLc |
| Delete container files | Yes | Built | Built | `exec rm -rf -- <path>`, confirmed by name; `/` is refused |
| Edit ports, env, volumes, command and limits | Yes (recreate) | Built (recreate) | Built (recreate) | Stop, remove, then `run` with the same name; on failure the previous spec is recreated. Verified: data in a named volume survives, rollback restores the old container |
| Change restart policy in place | No (recreate) | Built (`update --restart`) | No (recreate) | `wslc` has no `update` or `rename` |
| Image details: config, OCI labels, layers | Yes (layer digests) | Built (build steps via `history`) | Built (build steps via `history`) | `wslc` has no `image history`; the Layers tab reads build steps from the image config once its files are read |
| Browse the files in a local image's layers (no container) | Yes | Built (unverified) | Built (unverified) | `save <image>` streamed from stdout (Podman: `save --format oci-archive`). WSL Containers 3.1 writes both an OCI layout and Docker's `manifest.json`, with uncompressed layer tars; Quayside indexes each blob as it streams by, gzip and zstd included. Verified on node:22-alpine and python:3.12-slim: computed layer digests match the config's `diff_ids` |
| Browse the files in a registry image without pulling it | Yes | Yes | Yes | Registry API, the same for every engine: tag → index → platform manifest → config, then one layer blob at a time when opened, each checked against its digest. Verified on Docker Hub, GHCR and MCR anonymously; private images use sign-ins from Docker's config, its credential helpers, or the GitHub CLI for ghcr.io |
| Registry sign-in and sign-out | Yes | Built | Built | `registry login --password-stdin` (WSLc) or `login --password-stdin`; verified a rejected token is reported plainly. Quayside remembers servers, never secrets |
| Tag and push with live progress | Yes | Built | Built | Verified pushing to a local `registry:2`; Docker Hub pushes without a namespace are caught before they fail |
| Save, load and import image archives | Yes | Built | Built | `save --output`, `load --input`, `import <file> [name]` run as cancellable jobs |
| Docker-compatible API and Docker context | No (no API socket) | Yes (native) | Not yet | The WSLc SDK manages its own sessions; it doesn't proxy the Docker API |
| Build images with step progress | Yes (ConPTY) | Built (BuildKit plain) | Built | Verified success, cached steps and a failing RUN; one parser handles all three output formats |
| Disk usage and targeted cleanup | Yes (computed; shows the virtual disk) | Built (`system df`) | Built (`system df`) | WSLc has no `system df`: Quayside sums image sizes and `ps --size` writable layers; volume sizes aren't reported |
| Volume browse, export, import, clone, used by | Yes | Built | Built | A short-lived helper (`busybox`/`alpine` already present, else `busybox:1.37`) mounts the volume; verified browse, clone and export, and that no helper is left behind |
| Network details, connect and disconnect | Yes | Built | Built | Members come from container inspect on every engine; the alias flag is `--network-alias` on WSLc and `--alias` elsewhere. Verified connect with alias, IP shown, disconnect |
| Trace a request (DNS, shared network, listening, TCP, HTTP) | Yes | Built (unverified) | Built (unverified) | A `busybox` helper joins the source with `--network container:<id>`; see [Network diagnostics](#network-diagnostics) |
| Network findings (localhost references, port mismatches and conflicts, internal networks, duplicate aliases, nginx proxies) | Yes | Built | Built | From container, network and image inspect; nginx configs read with `exec head`, like file previews |
| Image search in Pull (Docker Hub, Quay, Microsoft) and tags for any registry | Yes | Yes | Yes | Registry APIs, the same for every engine: Hub search, Quay v1 search, MCR catalog (cached, matched locally); tags via Hub/Quay/MCR APIs or OCI `tags/list` with an anonymous token (GHCR, ECR, others). GHCR has no search API, so `ghcr.io/<owner>/` lists that owner's packages through GitHub's REST API with the GitHub CLI's token (needs `read:packages`; Quayside stores no token) |
| Diagnostics: call log, latency, health checks, log files | Yes | Yes | Yes | Every engine command, stream and registry request is timed and recorded with secrets masked; daily JSONL files in Quayside's log folder, last 7 days kept |
| Tray icon, close to tray, start at sign-in | Yes | Yes | Yes | Tauri tray with engine status and quick actions; autostart through the OS (Windows Run key, macOS launch agent, Linux autostart entry) launching to the tray; verified on Windows |
| Troubleshooting: diagnostics bundle, clear logs, reset Quayside | Yes | Yes | Yes | Zip with versions, engine detection, health checks, calls and log files, secrets masked; reset touches only Quayside's own settings |
| Watch and rebuild (Compose `develop.watch`: sync, sync+restart, sync+exec, restart, rebuild) | Yes | Built (unverified) | Built (unverified) | Changes copied as one tar through `cp - <id>:/`, deletions with `exec rm -rf --`, restarts with `restart`, rebuilds through the build history then recreated like Apply Changes; see [Watch and rebuild](#watch-and-rebuild) |
| Compose up and down, Kubernetes, extensions | Not yet | Not yet | Not yet | Phases 4 and 5 |

## Network diagnostics

Traces run every probe from a short-lived helper (`quayside-helper-trace-*`, `busybox:1.37`, or `alpine` when that's already present) that joins the source container's network namespace, so they work for any image, distroless included. The helper runs `sleep 120` with `--rm` and is removed with `remove --force` (`rm --force` on Docker and Podman) when the trace ends, fails or is cancelled; the sleep and `--rm` clean it up even if Quayside can't. A second one-shot helper joins the target's namespace to list listening sockets. Values reach the probe scripts only as positional arguments (`sh -c '<script>' sh <host> <port>`), never interpolated, and every operand is checked so it can't start with `-`.

Verified on WSL Containers 3.1.0 with the storefront demo:

| Probe | Command (in the source's namespace unless noted) | Result on WSLc |
|---|---|---|
| Join a namespace | `wslc run -d --rm --name quayside-helper-x --network container:storefront-api-1 busybox:1.37 sleep 120` | Works; `run --rm` ≈ 210 ms, `exec` ≈ 105 ms |
| DNS server | `cat /etc/resolv.conf` | `nameserver 127.0.0.11`, `options ndots:0`, plus the host's search domains. On the default `bridge` network: the host's resolver (`192.168.0.1` here), and container names don't resolve |
| Resolve a service | `nslookup db. 127.0.0.11` | `Address: 172.21.0.2`. The trailing dot skips search domains; without it BusyBox tries every one and exits 1. An unknown name returns no records with exit code 0, so Quayside reads the answers rather than the exit code |
| Listening sockets (target's namespace) | `wslc run --rm --network container:<target> busybox:1.37 netstat -tln` | `:::8080` for the API; `127.0.0.1:9000` for a server bound to loopback. The engine's DNS listener (`127.0.0.11:<port>`) is ignored |
| TCP connect | `nc -z -w 4 <ip> <port>` | Exit 0 when open, 1 otherwise, with no message; Quayside tells refused (instant) from timed out (the full wait) by timing it with `/proc/uptime` (10 ms resolution; `date +%N` isn't supported) |
| HTTP | `wget -S --spider -T 8 http://web:80/` | Status line and headers (`HTTP/1.1 200 OK`, `Server: nginx/1.29.8`); errors read `Connection refused`, `download timed out` or `server returned error: HTTP/1.1 404 Not Found`. HTTPS works, but BusyBox doesn't check certificates |
| `alpine:3.20` as the helper | Same commands | Same results |

Docker Engine follows the same design per its documentation: user-defined networks answer container names at `127.0.0.11`, and the default `bridge` network doesn't. Podman answers names with aardvark-dns at each network's gateway (the `nameserver` in the container's `/etc/resolv.conf`), and its default `podman` network has DNS turned off; Quayside reads `dns_enabled` from `podman network inspect` and suggests the gateway as nginx's `resolver`. Both are unverified, and traces say so on those engines.

## Watch and rebuild

Measured on WSL Containers 3.1.0 with a `node:22-alpine` container (`cargo test -- --ignored live_wslc_sync live_wslc_compose_watch live_file_events`):

| What | Command | Result on WSLc |
|---|---|---|
| Copy a batch of changes | `wslc cp - <id>:/` with a tar on stdin | ≈30 ms for 1 file, 29 ms for 10, 33 ms for 100 and 54 ms for 1,000 (4 MB). Missing parent folders are created. Works on a stopped container too |
| The alternatives | `wslc exec -i <id> tar -x -C /`; `wslc cp <file> <id>:<path>` | 73–119 ms per batch; 45–73 ms per file, and `cp` to a file path whose name doesn't exist yet fails with `ERROR_PATH_NOT_FOUND`. So every sync is one tar, whatever its size |
| Delete what's gone | `wslc exec <id> rm -rf -- <paths>` | 67–88 ms; up to 200 paths per call |
| Restart after a sync | `wslc restart <id>` | 10.4 s when the process ignores SIGTERM (Node.js or `sleep` as PID 1), because the engine waits its default 10 s; 1.4 s with `-t 1`, and about 0.4 s for a server that handles SIGTERM. Quayside keeps the engine's default, as Compose does, and the event explains a slow stop |
| Rebuild and recreate | build through the history, then remove and `run` | ≈1 s for a small image on a cached base. An image that didn't change keeps its container |
| File modes | | Files `wslc build` copies from a Windows folder are `0777`. Synced files are `0644`, or `0755` when they start with `#!`, owned by root. Folders already in the container keep their owner and mode |
| File events | `notify` 9 (ReadDirectoryChangesW) | A save is a modify; a new folder of files arrives as the folder plus its files; a folder renamed into place is copied whole; a rename away and a delete remove the path. A deleted watched folder reports itself removed, and Quayside watches it again once it's back. One save can be reported twice about a second apart (antivirus or the indexer touching the file); a content fingerprint drops the repeat |

Docker and Podman both read a tar from stdin with `cp -` per their documentation; neither is verified here yet.

## WSL Containers SDK

`Microsoft.WSL.Containers` 3.1.0 on NuGet ships `wslcsdk.dll` for x64 and ARM64 with a C header. It manages app-owned sessions (create, start and stop containers, pull with callbacks, process I/O), but it doesn't list containers, volumes, logs, stats or events in the CLI's user session. Quayside therefore uses the CLI's JSON output for the user's session, and reserves the SDK for setup (`WslcGetMissingComponents`, `WslcInstallWithDependencies`).

