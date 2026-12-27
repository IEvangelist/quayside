# Docker inside your WSL distros

Backlog id `w1-wsl-integration`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (opt-in per distro) |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | wsl, dockerapi listener, workflows (relay build) |

Why: Docker Desktop and Rancher Desktop expose Docker to WSL distros, while Quayside's endpoints are Windows pipes only.

Backend:
- `quayside.exe wsl-bridge`, dispatched in `main.rs` before GUI startup as `mcp` is: a framed multiplexing protocol over stdin and stdout, with one named-pipe connection to `\\.\pipe\quayside-docker` per stream.
- `quayside-wsl-relay`: a small static binary (a new workspace crate built for x86_64 and aarch64 musl in `release.yml`, shipped as a resource). It listens on `$HOME/.quayside/docker.sock` (and on `/var/run/docker.sock` if you agree to sudo) and multiplexes over one `quayside.exe wsl-bridge` started through WSL interop.
- Fast path: while Docker Engine in Quayside's own distro is active, its socket is also exposed at `/mnt/wsl/quayside/docker.sock`, which every distro shares. This bypasses Quayside's API, so those calls skip the call log, and the UI says so.
- Per distro: copy the relay to `~/.quayside/bin`, start it from a systemd user unit or a profile snippet, create the `quayside` Docker context, and optionally set `DOCKER_HOST` in the shell profile. Every change is recorded in `wsl-integration.json`, so turning a distro off removes exactly those changes.
- Status per distro: relay running, last connection, and `docker version` run from inside.

Frontend: Settings > Engines > WSL Distros, with a row per distro (name, default, WSL version), a switch, a lamp and Test. Turning one on shows a step timeline listing the changes before it makes them.
Engines: whichever engine is active, through Quayside's API. Windows only.
Tests: unit (framing, multiplexing, idempotent profile edits); live on this PC with a throwaway Alpine distro (`wsl --import` of a pinned minirootfs): `docker version`, `docker run --rm alpine echo ok`, and the Node Testcontainers sample from inside; flows; DOM.
Performance: a new stream opens in under 10 ms once the bridge runs; `docker load` of 200 MB runs at 100 MB/s or better; nothing happens while idle.
Risks: interop turned off in a distro (`[interop] enabled=false`) is detected and explained.
Docs: a new `wsl-integration` page; troubleshooting. Shots `settings-wsl-distros`. CHANGELOG.
