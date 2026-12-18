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

## Budgets

Targets for the next release, enforced once the optimizations land:

| Measure | Budget |
|---|---|
| Idle CLI/min, any page, window visible | 15 |
| Idle CLI/min, window hidden or in the tray | 2 |
| Idle CPU %, any page | 2 |
| First data after launch | 1.5 s |
| Main JS chunk | 600 KB |
