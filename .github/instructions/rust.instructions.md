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

## Safety

- Tauri commands validate every argument. The webview is not trusted.
- Spawn processes with `Command::new(program).arg(a).arg(b)`. Never build a shell string, and never pass user input to `sh -c` or `cmd /c`. Put `--` before user-supplied positional values where the CLI supports it.
- Canonicalize and check paths before reading, writing or extracting. Reject `..`, absolute paths and symlinks that escape the root.
- No `unwrap()` or `expect()` on data from engines, registries, files or the network. Return an error the UI can show.
- No secrets in logs, errors, state files or telemetry. Credentials go through `keyring`.
- Set timeouts on network calls and child processes. Long operations support cancellation.
- No new `unsafe` without a `// SAFETY:` comment and a reviewer's sign-off.
- Hold no lock across an `.await`.
