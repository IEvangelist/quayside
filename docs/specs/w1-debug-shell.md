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
