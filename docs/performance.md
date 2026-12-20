# Performance

How Quayside performs, measured on a real build, and the budgets it's held to. Re-measure after any change that touches polling, streaming, startup or rendering, and update the tables.

## Measuring

```powershell
npm run tauri build -- --no-bundle
node e2e/perf.mjs --exe src-tauri/target/release/quayside.exe --idle 60 --out perf.json
```

`e2e/perf.mjs` launches the build with remote debugging, waits for the Containers list, then sits on each page for `--idle` seconds. It records:

- **CLI/min:** engine processes started per minute, from Quayside's own call log (Diagnostics). Every `wslc`, `docker` or `podman` call costs tens to hundreds of milliseconds and, for WSL Containers, a hop into the VM.
- **CPU %:** the app and its WebView2 processes, averaged over the window (100% = one core).
- **Memory:** working set of the same process tree, and the page's JS heap.
- **Startup:** time to a debuggable window and to the first rows of data.

## Baseline: 0.1.1

Release build, WSL Containers 3.1.0, six running containers (a five-service Compose app and the Aspire dashboard), 60 s idle per page, Windows 11 on x64.

Startup: window ready in 0.8 s, first data in 2.4 s.

| Page | CLI/min | CPU % | Memory MB | JS heap MB | Calls per minute |
|---|---|---|---|---|---|
| Containers | 100 | 5.9 | 549 | 19 | volume list 22, network list 22, list 22, images 22, stats 12 |
| Apps | 61 | 1.5 | 484 | 12 | list 25, volume list 12, network list 12, images 12 |
| Images | 48 | 2.2 | 541 | 35 | network list 12, volume list 12, images 12, list 12 |
| Networks | 52 | 1.0 | 556 | 13 | volume list 13, network list 13, list 13, images 13 |
| Security | 48 | 2.5 | 558 | 25 | volume list 12, network list 12, list 12, images 12 |
| Settings | 60 | 1.0 | 516 | 17 | volume list 15, network list 15, images 15, list 15 |
| Logs | 72 | 2.7 | 566 | 17 | volume list 12, inspect 24, network list 12, list 12, images 12 |
| Stats | 84 | 1.5 | 545 | 17 | stats 12, inspect 24, volume list 12, list 12, network list 12, images 12 |

What it shows:

- Containers, images, networks and volumes are each listed about every 5 seconds on every page, even pages that show none of them. That's 48 processes a minute before a page adds its own.
- Container detail inspects the container twice every 5 seconds.
- The Containers page costs the most CPU in the renderer (stats ticking through the whole table).
- The main JS chunk is 1.6 MB and loads before first paint.

## After the first optimization pass

Same setup, after the changes below. Startup: window ready in 0.7 s, first data in 1.2 s (was 2.4 s). Startup JavaScript: 868 KB (was 1,609 KB).

| Page | CLI/min | CPU % | Memory MB | JS heap MB | Calls per minute |
|---|---|---|---|---|---|
| Containers | 15 | 2.9 | 517 | 20 | stats 11, list 4 |
| Apps | 6 | 0.8 | 503 | 23 | list 6 |
| Images | 4 | 0.4 | 509 | 14 | list 4 |
| Networks | 4 | 0.4 | 483 | 16 | list 4 |
| Security | 4 | 0.5 | 481 | 14 | list 4 |
| Settings | 4 | 0.4 | 497 | 16 | list 4 |
| Logs | 4 | 1.4 | 536 | 16 | list 4 |
| Stats | 16 | 0.5 | 538 | 14 | stats 12, list 4 |

CPU includes the engine processes Quayside starts, so pages that sample stats cost more.

What changed:

- **Healthchecks no longer refresh everything.** Each healthcheck probe emits three `exec` events, and every container event re-listed containers, images, volumes and networks. Events that don't change state (`exec_*`, `attach`, `resize`, `top`, file copies) are now dropped in the backend, and the frontend refreshes only what an event can change: starts, stops and health touch containers and apps; only creating or removing a container also refreshes images, volumes and networks.
- **Apps follow events** instead of polling every 5 seconds; a 30-second poll remains as a safety net.
- **Pages load on demand.** Everything but Containers is a separate chunk, preloaded once the app is idle, and Markdown rendering loads only when release notes are shown.
- **Stats render once per sample.** The stats hook no longer re-renders its page when a fetch starts or ends, and its lookups stay stable between samples.
- **Build logs stream.** A running build's log is sent as the build writes it, over a Channel (`build_log_follow`), batched every 100 ms, instead of being read every second; a viewer that falls behind rereads the file from where it was, and a finished build's log is read once from where the viewer left off. The viewer keeps a bounded tail.

## Responsiveness: overlays and the command palette

Measured on the production demo build (`npm run demo:build`, mocked IPC) in Edge with the CPU throttled 6×, so slow machines and a busy CPU show up. Each number is the time from a key press to the next paint.

| Interaction | Before | After |
|---|---|---|
| Open the command palette (Ctrl+K) | 555 to 954 ms | 345 to 533 ms |
| Close it (Escape) | 584 to 1,123 ms | 271 to 472 ms |
| Type in it, median | 20 to 37 ms | 24 to 32 ms |

Typing was already cheap; opening and closing were not, because every overlay's open flag lived in the same context as the app's actions. Opening the palette re-rendered the workspace and the whole page under it. Now:

- **Open flags live in `useUiFlags()`.** `useUi()` holds only actions that never change identity, so the components that open the palette, Activity or the shortcuts sheet don't re-render when they do. The sidebar's toggle is stable too.
- **The palette mounts only while open,** so app activity doesn't re-render it in the background, and its list filters on a deferred value so each keystroke paints first.

Keep new state that flips often out of `useUi()`, or every consumer re-renders with it.

## Budgets

Last measured after structured logs, network diagnostics, the app model, image layers and watch landed. What each release is held to. The bundle budget fails CI; the others are re-measured with `e2e/perf.mjs` before a release.

| Measure | Budget | Now |
|---|---|---|
| Idle CLI/min, any page, window visible | 16 | 4 to 16 |
| Idle CLI/min, window hidden or in the tray | 2 | 0 |
| Idle CPU %, any page | 3 | 0.2 to 2.3 |
| First data after launch | 1.5 s | 1.0 s |
| Startup JavaScript | 900 KB | 894 KB, checked in CI by `scripts/check-bundle.mjs`. The command palette's commands load after startup, when the app is idle |
