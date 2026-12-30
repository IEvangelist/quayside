# Copilot instructions

Quayside is a desktop container manager built with Tauri 2: a React and TypeScript UI in `src/`, a Rust backend in `src-tauri/`, a browser demo of the real UI over mocked IPC in `demo/`, and the docs site in `website/`. Read `PRODUCT.md` for who it serves and `DESIGN.md` for how it looks and behaves.

Most changes come from community contributors. Hold every change, yours or theirs, to the same bar: it is tested, it is secure, it works for keyboard and screen reader users at every window size, its prose is plain, and its pull request shows what changed.

Path-specific rules live in `.github/instructions/`:

| File | Applies to |
|---|---|
| [code-review.instructions.md](instructions/code-review.instructions.md) | Every review |
| [frontend.instructions.md](instructions/frontend.instructions.md) | `src/`, `demo/`, `website/src/` |
| [rust.instructions.md](instructions/rust.instructions.md) | `src-tauri/` |
| [prose.instructions.md](instructions/prose.instructions.md) | Markdown, the docs site, UI copy, pull request bodies |
| [workflows.instructions.md](instructions/workflows.instructions.md) | `.github/workflows/` |

## Commands

Install with `pnpm install --frozen-lockfile`.

| Check | Command | Runs in CI |
|---|---|---|
| Unit and DOM tests, design tokens, polling and render budgets | `pnpm test` | yes |
| Type check and bundle | `pnpm build` | yes |
| Type check the demo's fixtures | `pnpm exec tsc -p demo/tsconfig.json` | yes |
| Rust lint | `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | yes |
| Rust tests | `cargo test --manifest-path src-tauri/Cargo.toml` | yes |
| Docs site, including the prose lint | `pnpm demo:build && pnpm site:build` | yes |
| Released notes as their tags have them, and the fragments in `changes/` | `node scripts/changelog.mjs check` | yes |
| Accessibility (axe plus Quayside's rules, seven modes) | `pnpm demo:build && pnpm a11y:demo` | yes |
| Flows (journeys through the demo) | `pnpm demo:build && pnpm flows` (`--only <id>` for one) | yes |
| Benches | `pnpm bench` | yes, for reading only |
| Live engine tests | `cargo test --lib -- --ignored ::docker --test-threads=1` from `src-tauri/` (or `::podman`, `::wslc`) | manual (`live.yml`) |
| Workflow lint | `actionlint` and `zizmor .` | yes |

Run rustfmt only on the files you touch (`rustfmt --check --edition 2024 --config-path src-tauri/rustfmt.toml <files>`); the tree is not fmt-clean.

## Tests

[docs/testing.md](../docs/testing.md) covers the layers, how to write a flow, and the budgets.

- New behavior ships with tests that would fail without it. A bug fix ships with a regression test that reproduces the bug.
- TypeScript tests go in `src/test/` (`*.test.ts`, or `*.dom.test.tsx` for components). Rust tests go in the module's `#[cfg(test)]` block or `src-tauri/tests/`.
- A user-facing journey gets a flow in `e2e/flows/<id>.mjs`, covering its main path and its off, unsupported, empty and error states.
- A new or changed persisted type (a state file in the data folder or a `localStorage` key) gets a fixture of the shape it shipped with under `src-tauri/tests/fixtures/<version>/` or `src/test/fixtures/<version>/`, plus a test that loads it. Old fixtures are never edited; users still have those files.
- A new Tauri command is declared with `#[crate::telemetry::command]`, not `#[tauri::command]` (see [rust.instructions.md](instructions/rust.instructions.md#commands-and-async)), and needs a handler in `demo/fixtures/handlers.ts`, or the demo, the docs screenshots and `a11y:demo` break.
- Text people read goes through `t()` or `<T>` with a stable id ([docs/localization.md](../docs/localization.md)), and `node scripts/i18n.mjs extract` updates `src/locales/strings.en.json`. `pnpm test` fails when the catalog is out of date or a file gains untranslated text over `src/locales/untranslated.json`.
- Test the edges: empty, error, long text, an engine that isn't running, a missing CLI, a cancelled operation.
- Don't write tests that restate the implementation or check constants.

## Verify nothing broke

Before calling a change done:

1. Run every row of the commands table that covers the files you touched. A UI change runs `pnpm test`, `pnpm build`, `pnpm a11y:demo` and `pnpm flows`. A Rust change runs clippy and `cargo test`. A docs change runs `pnpm site:build`.
2. When a check fails, compare against `main` before calling it unrelated. Fix anything you caused.
3. Open the change in the demo (`pnpm demo:dev`, then `http://localhost:1430/#/<route>`) or the app, in light and dark, at the minimum window (960x640) and a wide one.
4. A change to `.github/workflows/ci.yml` inputs or a new build input needs its glob in the `changes` job's path filters, or CI skips it.
5. Add a changelog fragment in `changes/` ([changes/README.md](../changes/README.md)) and update the docs for anything a user can see. Don't edit `CHANGELOG.md` itself: a release merges the fragments into it, and CI fails when a released section changes.

## Pull requests

Fill in every section of `.github/pull_request_template.md`. Every pull request has a before-and-after screenshots table. When nothing visible changes, write `N/A: no visible change` and say why (for example, "Rust refactor, no IPC shape change"). UI changes show both themes and the minimum window size.

## Releases

Cut a release with the [release skill](skills/release/SKILL.md). It lists every step in order, from checking CI on main to confirming the website shows the new version. Don't tag without it.

## Naming

The product is "Aspire", never ".NET Aspire".
