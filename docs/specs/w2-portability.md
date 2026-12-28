# Will this app run on that engine?

Backlog id `w2-portability`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | appmodel (read) |

Why: Switching engines breaks things users only find at runtime.
- `src-tauri/src/portability/` checks an app's compose file, or a container's `inspect`, against what each engine does with each setting: keys an engine refuses, restart policies, health checks and what waits on them, devices, privileged mode, network modes, host names, anonymous volumes, port binding defaults, build secrets and platforms, volume drivers, GPUs, limits, the Docker socket Testcontainers mounts and Windows paths. The facts are one table (`facts.rs`), printed under Portability in [compatibility.md](../compatibility.md), where a test keeps the two the same; each row says where Quayside knows it from, and what nobody has verified is *Not checked* rather than a blocker. Detection settles the rows that follow a capability (a rootless Podman machine's limits). Each finding has a verdict, an explanation and a fix; mechanical fixes (taking out a refused setting, a Windows path inside the app's folder written relative, ports published on 127.0.0.1) are text edits that keep the file's formatting, as Add Watch Rules does, shown as a diff first, written only over the file the diff came from, undoable and recorded on the change timeline. The check reads the file only and makes no engine calls.
- The app header shows chips such as "WSL Containers: 2 issues · Docker: ready · Podman: 1 issue · Apple: 4 blockers", with a Portability tab behind them. Move shows each app's and container's verdict on its target and what's in the way, and asks before moving something with a blocker; switching engines with an app that has blockers asks first. With nothing in the way, both work as before.
- MCP toolset `apps` gains `get_portability` (an app or a container, optionally one engine). The CLI gains `quayside check [app|file] [--engine]`, which checks a file without Quayside running and exits with 1 on a blocker for the named engine. Tests: Compose fixtures per setting (`src-tauri/tests/fixtures/portability`), the facts against `Backend::args_spec`, `gpus::args` and the capabilities, fixes, flows, DOM, and `portability::live::portability_facts_hold`. Bench `portability/check_200_services`, with a Portability section in [performance.md](../performance.md). Docs: `apps.md`, `app-details.md`, the moving and switching sections of `engines.md`, `command-line.md`, `mcp-server.md`. Shots `app-portability`, `app-portability-table`, `app-portability-fix`, `move-portability`, `switch-ask`. CHANGELOG.
