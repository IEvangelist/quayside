# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

Cross-platform Tauri 2 desktop app: WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux. Platform-native window controls, tray and notifications; everything inside the window is shared web UI. Built and verified on Windows first; macOS and Linux ship as previews from the same code. Linux passes the live engine suite on GitHub's Ubuntu runner, and macOS hasn't run against a live engine yet.

## Users

Developers on Windows, macOS and Linux who build, run and debug Linux containers as part of daily work: running a Compose stack for a service they're coding against, pulling and pruning images, reading logs when something fails, and checking what's eating memory. They're mid-task in an editor or terminal and switch to the app to answer a question fast, then leave. Teams that roll Quayside out to many machines get managed settings, a registry allowlist, offline bundles and organization reporting. *(Assumed: no accounts; organization features work through policy files and the organization's own collector.)*

## Product Purpose

A cross-platform Docker Desktop replacement that runs Linux containers on the user's choice of engine: WSL Containers (`wslc`, Windows), Docker Engine (without Docker Desktop), Podman or Apple's containers, on this computer, or Docker Engine or Podman on another computer over SSH. Success means a developer can see what's running, act on it, and diagnose failures without opening a terminal, and always knows which engine they're using and what it can and can't do.

## Positioning

Engine-honest: one app over every engine you have, choosing explicitly and never switching silently. Each feature states whether the active engine supports it, and why not when it doesn't. Built on Microsoft's in-box WSL Containers, with no proprietary daemon or account required.

## Operating Context

- Used alongside VS Code, the OS terminal, the Docker/Podman CLIs, Compose files and browsers pointed at `localhost` ports.
- Sessions are short and frequent: glance at state, open logs, restart, open a port, clean up disk.
- Long operations (pulls, builds, machine setup) run in the background while the user keeps working.
- Keyboard-heavy users; many run multiple monitors, narrow side-docked windows and high-contrast or scaled displays.

## Capabilities and Constraints

- Engines: WSL Containers 2.9.3+ (verified on 3.1.0), Docker Engine 24+ through a Windows `docker` CLI or `docker` inside a running WSL distro, and Podman 5.0+, each verified with the live engine suite ([docs/compatibility.md](docs/compatibility.md)). Apple's containers on a Mac and Docker's Windows engine (in Labs) are previews.
- Verified on WSLc: container list, start, stop, restart, kill and remove; logs (follow); stats snapshots; inspect; events stream; images, volumes and networks (list, create, remove, prune); pull with per-layer phases; named volumes; Windows bind mounts; localhost port publishing; request traces from inside a container's network namespace (embedded DNS at 127.0.0.11).
- WSLc limitations: no pause/unpause; `exec -d` blocks; pull reports layer phases but not byte counts; no Docker API of its own (Quayside serves one; see docs/compatibility.md#docker-api).
- Terminology: "engine" (WSL Containers, Podman), "container", "image", "volume", "network", "Compose project", "machine" (Podman only).
- Undecided: final product name ("Quayside" is a working name).
- Shipped from the [strategic backlog](docs/backlog.md#strategic-backlog) in 0.12.0: managed settings and organization controls, and Quayside's own extension API (in Labs) beside Docker Desktop's extensions.

## Brand Commitments

None confirmed. "Quayside" is a working name. *(Assumed: no affiliation styling; the product should feel at home on each OS (Windows 11, macOS, GNOME/KDE) without imitating Microsoft, Apple or Docker branding.)*

## Evidence on Hand

Real engine output captured from WSL Containers 3.1.0 is in `src-tauri/src/engine/wslc.rs` tests. There are no users, testimonials, benchmarks or screenshots yet; don't fabricate any.

## Product Principles

1. **State before chrome:** the answer to "what's running and is it healthy?" is visible without a click.
2. **Honest capability:** never offer an action the engine can't perform; say why, and offer the alternative.
3. **Background by default:** long work never blocks the window; progress stays reachable and finishes with a clear outcome.
4. **Reversible or confirmed:** destructive actions name exactly what will be lost and require confirmation.
5. **Keyboard first:** every action is reachable from the keyboard and the command palette.

## Accessibility & Inclusion

WCAG 2.2 AA minimum. Full keyboard operation, screen-reader support (Narrator, VoiceOver, Orca), high contrast (forced colors), 200% text scaling, reduced motion, and status never conveyed by color alone.
