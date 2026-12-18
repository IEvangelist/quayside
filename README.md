# Quayside

A cross-platform Docker Desktop replacement that runs Linux containers on **WSL Containers** (Windows), **Docker Engine** (no Docker Desktop required) or **Podman**. It's built with Tauri 2 (Rust), React, TypeScript and Vite, and targets Windows, macOS and Linux. Today it's built and verified on Windows; the macOS and Linux ports are planned (see [Platform support](#platform-support)).

Quayside is engine-honest. You choose the engine, and it never switches silently. Each feature says whether the active engine supports it and, if not, why. See [docs/compatibility.md](docs/compatibility.md) for the verified matrix.

## What works today

- **First run and engines:** detects WSL Containers, Docker Engine (a Windows `docker` CLI, or `docker` inside a running WSL distro) and Podman, picks the one that's ready, and asks when more than one is. You can start, set up or get each engine from the engine plate or Settings.
- **Containers:** grouped by Compose project, with health-aware status lamps, published ports as `localhost` links, and live CPU and memory. Start, stop, restart, kill and remove are available, with pause where the engine supports it.
- **Container detail:** live logs with search, follow, timestamps, wrap and copy, merged by timestamp across stdout and stderr. Also live CPU, memory and network charts, and formatted inspect JSON.
- **Images, volumes and networks:** list, filter, sort, create, remove and clean up, with confirmations that name exactly what's lost.
- **Background work:** pulls stream per-layer progress into the status bar and Activity panel. Toasts and a notification history report outcomes, and native OS notifications fire when Quayside is in the background.
- **Keyboard and settings:** a command palette (`Ctrl+K`) covers every action and container, along with global shortcuts. Settings is searchable and covers theme, accent, density, motion, notifications and logs, with import and export.
- **Accessibility:** WCAG 2.2 AA (axe-verified on every route, in light and dark), high contrast (forced colors), reduced motion, full keyboard operation, and screen-reader labels on all controls.

## Formerly Berth

Quayside was called Berth. On first launch it moves Berth's folders (`dev.berth.app` in `%APPDATA%` and `%LOCALAPPDATA%`, including the WebView profile), renames its saved keys and daily logs, recognizes its saved sign-ins and leftover volume helpers, and carries over start at login. Nothing is overwritten if a Quayside folder already exists. See `src-tauri/src/migrate.rs` and `public/boot.js`.

## Develop

```powershell
npm install
npm run tauri dev          # app with hot reload
npm test                   # frontend unit tests
npm run test:engine        # Rust tests, including the live WSL Containers round trip
```

To verify the running app's accessibility and visuals, set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` before `npm run tauri dev`, then run:

```powershell
npm run a11y                              # axe across every route and theme
node e2e/review.mjs screens r1            # screenshots: wide, narrow, dark, high contrast
```

## Layout

| Path | What |
|---|---|
| `src-tauri/src/engine/` | Engine adapters (`wslc.rs`, `docker.rs`, `podman.rs`), parsers, models, hidden process runner |
| `src-tauri/src/pty.rs` | ConPTY streaming for commands that buffer output when piped |
| `src-tauri/src/streams.rs` | Cancellable streaming and the reconnecting event watcher |
| `src-tauri/src/state.rs`, `commands.rs` | Engine selection, request scoping and typed Tauri commands |
| `src/lib/` | API bindings, engine context, queries, activity and notifications, preferences, shortcuts |
| `src/pages/`, `src/components/` | Screens and UI built on React Aria Components |
| `src/styles/` | Design tokens and styles; see [DESIGN.md](DESIGN.md) |
| `PRODUCT.md` | Product context and principles |
| `docs/backlog.md` | Ideas and planned work, by theme |

## Platform support

| Engine | Windows | macOS | Linux |
|---|---|---|---|
| WSL Containers | Verified (3.1.0) | n/a | n/a |
| Docker Engine | Built (Windows CLI or docker in a WSL distro), unverified | Planned (docker contexts: Colima, Lima, remote) | Planned (native dockerd, rootful or rootless) |
| Podman | Built (Podman Machine), unverified | Planned (Podman Machine) | Planned (native rootless) |

OS-specific behavior (window chrome, PTY, tray, start on login, credential store, shortcut modifiers) is isolated behind platform modules so the UI stays shared.
