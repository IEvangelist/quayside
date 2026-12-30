---
title: Build from source
description: Set up Node, pnpm, Rust and the Tauri prerequisites, run Quayside with hot reload, run its tests and checks, and work on the docs website.
share: Run Quayside from a clone of the repository
---

Quayside is a Tauri app, with a Rust backend in `src-tauri/` and a React and TypeScript UI in `src/`. You can run it from a clone of [the repository](https://github.com/IEvangelist/quayside) on Windows, macOS or Linux, with hot reload for the UI. Building from source is for working on Quayside itself; to use it, [install a release](/docs/install).

## Prerequisites

You need Node 24 or later, pnpm (`corepack enable` gets the version the repository pins), a stable Rust toolchain, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS (WebKitGTK 4.1 on Linux). The app opens without an engine, but to work with containers you need one of the [engines](/docs/engines) installed.

```powershell
git clone https://github.com/IEvangelist/quayside
cd quayside
pnpm install
```

## Run the app

```powershell
pnpm tauri dev
```

This starts the Vite dev server on port 1420 and opens Quayside with hot reload for the UI. Rust changes rebuild the backend and restart the app. A debug build uses its own identity, `dev.quayside.debug`, and its own data folder, `.quayside-debug`, so it never shares settings, the WebView2 profile or the single-instance lock with an installed copy, and you can run both side by side.

## Run the tests

```powershell
pnpm test              # frontend unit tests (Vitest)
pnpm test:engine       # Rust tests, including a live WSL Containers round trip
```

`test:engine` runs `cargo test` with the ignored tests included, which talk to a real WSL Containers engine, so it needs `wslc` installed. Plain `cargo test --manifest-path src-tauri/Cargo.toml` skips them.

Frontend tests run in Node by default. A test that clicks and types through a component starts with `// @vitest-environment jsdom` and uses Testing Library, like `src/test/insights.dom.test.tsx`.

## Checks CI runs

`.github/workflows/ci.yml` runs on every push to `main` and every pull request. To catch failures before you push, run the same steps locally:

```powershell
pnpm build                                      # type check and build the UI
node scripts/check-bundle.mjs                   # startup bundle budget
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
pnpm demo:build; pnpm site:build                # the demo app and the docs site
```

CI also runs `pnpm audit` and `cargo audit` on the dependencies. Run `pnpm build` before any `cargo` command on a fresh clone: Tauri embeds the built UI at compile time, so `dist/` has to exist first.

## Accessibility and visual checks

The accessibility and screenshot scripts connect to the running app, so start it with WebView2's remote debugging port open:

```powershell
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"
pnpm tauri dev
```

Then, from a second terminal:

```powershell
pnpm a11y                        # axe across every route and theme
pnpm a11y:demo                   # the same on the demo (pnpm demo:dev first), no engine needed
node e2e/review.mjs screens r1   # screenshots: wide, narrow, dark, high contrast
```

The web demo needs no running app: `pnpm demo:build`, then `pnpm a11y:demo` checks every route and tab in every mode against its own build (see `docs/accessibility.md`).

## The docs website

This website lives in `website/`. It's a Vite and React app that shares the desktop app's design tokens and components, prerendered to static HTML.

```powershell
pnpm site:dev           # http://localhost:4321/quayside/
pnpm site:build         # static build in website/dist
pnpm site:preview       # serve the build on http://localhost:4322/quayside/
```

`site:dev` and `site:build` first run `site:sync`, which generates the compatibility page from `docs/compatibility.md`, the release notes from `CHANGELOG.md`, and the shortcuts page from `src/lib/shortcuts.ts`. `site:build` also runs a prose check on every docs page.

Screenshots come from the real UI running in a browser against a mocked backend in `demo/`:

```powershell
pnpm demo:build                          # the app with mocked IPC, in dist-demo
pnpm site:shots                          # every shot in website/shots.json, light and dark
pnpm site:shots --only containers        # just some
pnpm site:shots --force                  # recapture shots whose inputs haven't changed
```

`pnpm demo:dev` serves the demo on port 1430 while you work on its fixtures in `demo/fixtures/`. Add a mock for any new backend command in `src/lib/api.ts`: `src/test/demo.test.ts` fails when one is missing. `docs/website.md` in the repository covers the site in more detail.

## Releases

Pushing a version tag runs `.github/workflows/release.yml`, which builds the x64 and Arm64 installers, signs the update files and publishes the release. Before tagging, merge the changelog's fragments into the new version's section with `node scripts/changelog.mjs release <version>`, then set the version with `node scripts/version.mjs <version>`. `docs/releasing.md` has the steps, the update channels and how signing works, including how to test an update against a local manifest.

## Repository layout

| Path | Holds |
|---|---|
| `src-tauri/src/engine/` | Engine adapters (`wslc.rs`, `docker.rs`, `podman.rs`), parsers, models and the hidden process runner |
| `src-tauri/src/pty.rs` | ConPTY streaming for commands that buffer output when piped |
| `src-tauri/src/streams.rs` | Cancellable streaming and the reconnecting event watcher |
| `src-tauri/src/state.rs`, `commands.rs` | Engine selection, request scoping and typed Tauri commands |
| `src/lib/` | API bindings, engine context, queries, activity and notifications, preferences, shortcuts |
| `src/pages/`, `src/components/` | Screens and UI built on React Aria Components |
| `src/styles/` | Design tokens and styles |
| `website/` | This docs website |
| `demo/` | The mocked backend for screenshots |
