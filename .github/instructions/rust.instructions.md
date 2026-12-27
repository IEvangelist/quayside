---
applyTo: "src-tauri/**"
---

# Rust backend

## Checks

```powershell
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
rustfmt --check --edition 2024 --config-path src-tauri/rustfmt.toml <files you touched>
```

Live engine tests are generated per engine by `on_every_engine!` in `src-tauri/src/live.rs`. Run one engine from `src-tauri/` with `cargo test --lib -- --ignored ::docker --test-threads=1` (or `::podman`, `::wslc`). Linux engines run in CI through `gh workflow run live.yml -f engine=docker`. The Apple engine runs in `apple-container.yml`. Engine-facing changes say in the pull request which engines were tested.

## Tests

- Unit tests sit in the module's `#[cfg(test)] mod tests`. Fixtures for persisted state go in `src-tauri/tests/fixtures/<version>/` and are never edited once shipped.
- Parse functions get tests against real CLI and API output, including the odd shapes older engine versions return.
- A fix for an engine-specific bug gets a test that pins that engine's output.
- Tests listen on 127.0.0.1 only. A socket on `0.0.0.0` or `::` brings up Windows' firewall prompt, once for every new test binary path.

## Commands and async

- Declare commands with `#[crate::telemetry::command]`, never `#[tauri::command]`. Tauri spawns async commands onto its runtime itself, so a tokio task-local (the current trace) set around the invoke never reaches the body. The attribute (`src-tauri/macros`) reads the window's `traceparent` header and runs the body inside it, so the engine commands and requests it makes record as children of the window's call. `telemetry::tests::every_command_runs_inside_its_caller` fails on a plain `#[tauri::command]`.
- A synchronous command runs on Tauri's async runtime, not the main thread, because the attribute adds `async` for it: a file read, a process or a lock on the main thread freezes the whole window. Mark one `#[crate::telemetry::command(main_thread)]` only when its calls must run in the order they arrive (keystrokes to a terminal) or it drives the window itself. Work that takes more than a moment (hashing or unpacking a download, walking a folder) goes in `tokio::task::spawn_blocking`, so it doesn't hold an async worker either.
- Work that spawns its own task loses the trace the same way. Wrap the future in `telemetry::propagate(...)` before `tokio::spawn` when the task does work for the call that started it. Leave long-lived listeners and pumps (accept loops, event watchers, idle timers) unwrapped, or every connection they ever serve lands in one trace. Use `telemetry::Scope` for a request that makes calls of its own.
- Wrap a step worth timing on its own (reading layers, gathering facts, waiting for a service) in `telemetry::work` (fallible) or `telemetry::step`, so it shows as a span between the command and the CLI calls it makes.
- A generic wrapper around a future boxes it before any `async` body holds it (a plain `fn` that returns `impl Future` and passes on `Box::pin(fut)`, as `work` and `Caller::run` do). An `async fn` stores its arguments in its own state, so wrapping inline copies the whole inner future at each layer. In debug builds the MCP tool dispatcher then overflows a worker's stack, which shows up as `STATUS_STACK_OVERFLOW` in the `ai::agent` tests.
- Record something that happened, rather than took time, with `telemetry::event`, or `telemetry::outcome` for a change someone asked for. Event names are dotted, area first (`image.pulled`, `mcp.consent`); attributes are masked but must never hold secrets.
- No unstable features: no `--cfg tokio_unstable`, no nightly-only flags or `#![feature]`. Builds, CI and contributors use stable Rust; tokio's spawn hooks and task metadata are unstable, so they're off the table even where they'd be convenient.

## Safety

- Tauri commands validate every argument. The webview is not trusted.
- Spawn processes with `Command::new(program).arg(a).arg(b)`. Never build a shell string, and never pass user input to `sh -c` or `cmd /c`. Put `--` before user-supplied positional values where the CLI supports it.
- Canonicalize and check paths before reading, writing or extracting. Reject `..`, absolute paths and symlinks that escape the root.
- No `unwrap()` or `expect()` on data from engines, registries, files or the network. Return an error the UI can show.
- No secrets in logs, errors, state files or telemetry. Credentials go through `keyring`.
- Set timeouts on network calls and child processes. Long operations support cancellation.
- No new `unsafe` without a `// SAFETY:` comment and a reviewer's sign-off.
- Hold no lock across an `.await`.
