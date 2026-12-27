# The quayside command line

Backlog id `w1-cli`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | main.rs, mcp pipe |

Why: `docker desktop`, `rdctl` and `orb` all exist, and [docker/for-win#5458](https://github.com/docker/for-win/issues/5458) and [#1373](https://github.com/docker/for-win/issues/1373) ask for scripting.
- `quayside <command>` is parsed in `main.rs` before GUI startup, like `mcp`: `status`, `engines`, `engine use <name>`, `open <page or link>`, `ps`, `logs <container> [-f]`, `diagnose [--bundle <path>]`, `reset <engine> [--everything]` (asks to confirm unless given `--yes`), `sandbox list|start|stop|exec`, `update check`, `features list|on|off`, `ports`, `images updates`, `templates list|launch`, and `completions <shell>`. Every command takes `--json` and uses documented exit codes.
- Transport: a `quayside-control` endpoint on the same per-user pipe and socket code as MCP (`mcp/pipe.rs`, with the same access checks), as JSON-RPC mapped onto existing commands. When the app is closed, `status` says so and other commands start it (`--no-launch` makes them fail instead).
- PATH: the NSIS installer adds Quayside to the user PATH. Otherwise Settings offers it: a `quayside.cmd` shim on Windows, or a link in `/usr/local/bin` on macOS after asking. Linux packages install `/usr/bin/quayside`.
- Later features add their own subcommands to this list.
- Tests: argument parsing, the protocol against a fake server, and an end-to-end run in CI smoke (`quayside status --json` against the running release build). Docs: a new `command-line` page. CHANGELOG.
