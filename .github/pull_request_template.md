## What changed

<!-- What this does and why. Link the issue: "Fixes #123". -->

## Checklist

- [ ] Tests cover the new behavior (`pnpm test`, `cargo test`, clippy clean).
- [ ] Every new or changed persisted type (a state file in Quayside's data folder or a `localStorage` key) has a fixture of the shape it shipped with, under `src-tauri/tests/fixtures/<version>/` or `src/test/fixtures/<version>/`, and a test that loads it.
- [ ] Docs and `CHANGELOG.md` (under `## [Unreleased]`) are updated for anything you can see.
