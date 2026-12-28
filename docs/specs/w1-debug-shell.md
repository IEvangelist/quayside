# A shell for containers that have none

Backlog id `w1-debug-shell`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | terminal |

Why: Docker Debug is in Docker's free tier, and OrbStack sells `orb debug`. Distroless and hardened images ship without a shell.

Backend (`src-tauri/src/engine/debug.rs`), with two strategies chosen by capability:
- Toolbox: run a pinned busybox (by digest; a larger toolbox such as netshoot when you ask) with `--pid container:<id> --network container:<id> --cap-add SYS_PTRACE`, and link `/target` to `/proc/1/root` so the container's files are at `/target`. Works on Docker and Podman, and on WSL Containers if `wslc` accepts both flags (check; otherwise use the next strategy).
- Copy in: download a pinned static busybox for the container's platform (checksummed), copy it to `/.quayside-debug/` with the engine's copy, exec it as a shell, and delete the folder when the shell closes (or at the next start, if it was left behind). Works anywhere copy and exec work, including Apple's containers. A read-only root uses a writable tmpfs path when there is one; otherwise only the toolbox works.
- `container_debug_shell(id, strategy)` opens a PTY through `pty.rs`.

Frontend:
- Terminal tab with no shell: "This image has no shell", with Open Debug Shell and the choice between Toolbox (leaves the container untouched) and Copy In (adds a 1 MB file while the shell is open and removes it after), each listing the engines that support it.
- The terminal shows a DEBUG chip and "The container's files are at /target", and a Tools popover lists what busybox provides.
- Row menu and palette: Debug Shell.

Agents: `exec_in_container` gains `debug: true` for containers without a shell (asks first).
Tests: unit (strategy choice); live on Docker, Podman and WSL Containers with `gcr.io/distroless/static` (`ls /target` through the toolbox; copy in leaves nothing behind); flows; DOM.
Performance: the toolbox shell opens in under 3 s with the image cached; copy in takes under 500 ms; nothing at idle.
Docs: the Terminal section of `container-details.md`; compatibility rows. Shots `container-debug-shell`. CHANGELOG.

## As built

- `container_debug_options(id)` says which ways work for a container, and why not when they don't. `container_debug_shell(id, strategy, toolbox, jobId)` gets the shell ready as a cancellable job, showing status lines in the terminal, then opens it through `terminal.rs`.
- Toolbox: `docker.io/library/busybox` 1.37 or `docker.io/nicolaka/netshoot` 0.17, pinned by index digest and pulled the first time. The toolbox runs with `--rm`, is named `quayside-helper-debug-*` so container lists leave it out, and carries `dev.quayside.helper=debug`. `wslc run` has no `--pid`, so WSL Containers is Not supported; each of Apple's containers is its own VM, so it can't see another one's processes.
- Copy In: the static (musl) BusyBox 1.37.0 from `busybox:1.37-musl`, its amd64 or arm64 layer downloaded through `layers::remote` and `http::client`, the binary checked against a pinned SHA-256 and kept in the data folder under `tools/debug`. It goes in as one tar through `cp -` with mode 0755 (a plain `wslc cp` of a Windows file drops the execute bit), runs as root with `--install -s` links in `/.quayside-debug/bin`, and the shell's `PATH` and history point there. Docker's `cp` can't write to a read-only root or into a tmpfs, so a read-only container on Docker gets Toolbox only; Podman's can, so there a tmpfs mounted with `exec` takes the copy. WSL Containers has no read-only root. Quayside's Docker API for Apple's containers copies with the container's own `tar`, so Copy In runs `tar --help` in the container first and is off, with the reason, when that fails; an image without a shell rarely has `tar`, so Apple's containers seldom get a debug shell. Neither GitHub's macOS runner nor the test PC can run Apple's containers, so this is covered by unit tests only.
- Cleanup: `debug-shells.json` in the data folder records what each shell made until it's gone. Copy In shells into one container share the copy, and the last one to close removes it. A container that stops first keeps BusyBox until it next starts; anything else left behind is removed when Quayside next connects to the engine.
- The DEBUG chip, where the files are and Tools sit in the Terminal toolbar, and the prompt starts with a magenta `debug`.
- `exec_in_container` with `debug: true` runs the command with BusyBox's tools on the `PATH`, after the confirmation names the way; through a toolbox, the result's `debug.filesAt` is `/target`. A command that fails with exit code 126 or 127 gets a note suggesting `debug: true`.
- Measuring found that Windows 11 build 26300 holds a pseudo-console's output for about 3 s until something answers its request for the terminal's attributes, so `pty::stream_pty` answers it, which speeds up every pull, push and build. Docker Desktop's "What's next" hints are off in terminals (`DOCKER_CLI_HINTS=false`).
- Live tests in `engine::debug::tests` run on every engine: `debug_toolbox`, `debug_copy_in` (with a container that stops before its shell's cleanup), `debug_read_only_root` and `debug_command`. They pass on Docker Desktop 29.10.2 and WSL Containers 3.1.0 on the test PC, and on Docker Engine 28.0.4 and rootless Podman 6.2.1 on GitHub's Ubuntu 24.04 runner (`live.yml`). Times are in [performance.md](../performance.md#debug-shells); `QUAYSIDE_LIVE_BUDGETS=1` makes them fail over budget.
- Shots `container-debug-shell-choose`, `container-debug-shell` and `container-debug-shell-tools`.
