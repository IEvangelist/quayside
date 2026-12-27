# Will this app run on that engine?

Backlog id `w2-portability`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | appmodel (read) |

Why: Switching engines breaks things users only find at runtime.
- `src-tauri/src/portability.rs` checks an app or container against each engine's capabilities and the Compose support facts kept in code: keys an engine refuses, restart policies, health checks, devices, privileged mode, network modes, port binding defaults, build secrets and platforms, volume drivers, GPUs, Testcontainers' needs and Windows paths. Each finding has a severity, an explanation and a fix; mechanical fixes are applied as text edits that keep the file's formatting, as Add Watch Rules does.
- The app header shows chips such as "WSL Containers: 2 issues · Docker: ready · Podman: 1 issue · Apple: 4 blockers", with a Portability tab behind them. Move shows the report for its target first, and switching engines with an app that has blockers asks first.
- MCP toolset `apps` gains `get_portability`. Tests: Compose fixtures per issue, flows, DOM. Docs: `apps.md`; the moving section of `engines.md`. Shots `app-portability`. CHANGELOG.
