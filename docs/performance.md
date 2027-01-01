# Performance

How Quayside performs, measured on a real build, and the budgets it's held to. Re-measure after any change that touches polling, streaming, startup or rendering, and update the tables.

## Measuring

```powershell
pnpm tauri build -- --no-bundle
node e2e/perf.mjs --exe src-tauri/target/release/quayside.exe --idle 60 --out perf.json
```

`e2e/perf.mjs` launches the build with remote debugging, waits for the Containers list, then sits on each page for `--idle` seconds. `--pages containers,apps` measures only those pages, and `--features <flag>` (or `all`) turns Labs flags on through `QUAYSIDE_FEATURES`, so background work is measured with its flag on. With `--out`, each run is kept under its features, and a run with a flag prints its difference from the run without one. On a first launch it chooses `--engine`'s card on the Welcome page. It records:

- **CLI/min:** engine processes started per minute, from Quayside's own call log (Diagnostics). Every `wslc`, `docker` or `podman` call costs tens to hundreds of milliseconds and, for WSL Containers, a hop into the VM.
- **CPU %:** the app and its WebView2 processes, averaged over the window (100% = one core).
- **Memory:** working set of the same process tree, and the page's JS heap.
- **Startup:** time to a debuggable window and to the first rows of data.

`gh workflow run app-perf.yml --ref <branch>` measures the same way on GitHub's Windows runner, with no Labs flag and then with every flag on ([testing.md](testing.md#features-with-background-work)).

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

## Labs flags on and off, on GitHub's Windows runner

Measured on 2026-12-30 by `app-perf.yml` ([run 52669568670](https://github.com/IEvangelist/quayside/actions/runs/52669568670)): a release build on GitHub's `windows-2025-vs2026` runner image (Windows Server 2025, build 26100), with the runner's Docker Engine running five Nano Server ltsc2025 containers as a Compose app, each writing a line a second, and 60 s on each page. The first run has no Labs flag; the second turns on every shipped flag with `QUAYSIDE_FEATURES=all`. A short launch before both chose Docker Engine on the Welcome page, so both start the way a returning user's Quayside does.

Startup: window ready in 0.4 s and first data in 2.5 s, in both runs.

| Page | CLI/min | CPU % | Memory MB | JS heap MB | Calls per minute | Every flag on: CLI/min, CPU %, MB |
|---|---|---|---|---|---|---|
| Containers | 15 | 3.9 | 565 | 21 | stats 11, list 4 | 15, 3.6, 568 |
| Apps | 7 | 1.0 | 504 | 18 | list 7 | 7, 0.7, 508 |
| Images | 6 | 0.6 | 406 | 23 | list 4, `wsl` 2 | 6, 0.5, 413 |
| Networks | 4 | 0.4 | 332 | 16 | list 4 | 4, 0.4, 321 |
| Security | 4 | 1.2 | 334 | 18 | list 4 | 4, 0.5, 330 |
| Settings | 6 | 1.1 | 383 | 28 | list 4, `wsl` 2 | 6, 1.3, 382 |
| Logs | 4 | 2.0 | 417 | 22 | list 4 | 4, 2.4, 419 |
| Stats | 17 | 0.7 | 362 | 27 | stats 12, list 5 | 17, 0.6, 368 |

What it shows:

- With every Labs flag on, each page starts the same engine commands as with none, and its CPU and memory stay within 0.7 points and 11 MB of the run without flags.
- Each page stays inside the polling budget: 4 to 7 engine commands a minute besides stats, and stats once every 5 seconds on Containers and Stats.
- Following shop-api-1's line a second on its Logs tab takes 2.0 to 2.4% of a core, most of it the window's own work: about a second of it a minute.

The runner can't run WSL Containers or a Linux engine, so these numbers come from Docker's Windows engine; the baselines above are WSL Containers on a PC.

## Responsiveness: overlays and the command palette

Measured on the production demo build (`pnpm demo:build`, mocked IPC) in Edge with the CPU throttled 6×, so slow machines and a busy CPU show up. Each number is the time from a key press to the next paint.

| Interaction | Before | After |
|---|---|---|
| Open the command palette (Ctrl+K) | 555 to 954 ms | 345 to 533 ms |
| Close it (Escape) | 584 to 1,123 ms | 271 to 472 ms |
| Type in it, median | 20 to 37 ms | 24 to 32 ms |

Typing was already cheap; opening and closing were not, because every overlay's open flag lived in the same context as the app's actions. Opening the palette re-rendered the workspace and the whole page under it. Now:

- **Open flags live in `useUiFlags()`.** `useUi()` holds only actions that never change identity, so the components that open the palette, Activity or the shortcuts sheet don't re-render when they do. The sidebar's toggle is stable too.
- **The palette mounts only while open,** so app activity doesn't re-render it in the background, and its list filters on a deferred value so each keystroke paints first.

Keep new state that flips often out of `useUi()`, or every consumer re-renders with it.

## Job progress

Measured on the production demo build (`pnpm demo:build`, mocked IPC) in headless Edge at 1600x1000: an agent's pull on Containers reports its layers 50 times, 10 a second, as Quayside's MCP server sends them (`mcp://job`). Renders are counted with React DevTools' hook, grouped by where each component's output sits in the window; main-thread time is CDP's task duration over the 5 seconds, from separate runs without the hook, scaled to a minute. Medians of 3 runs, on a PC busy with other builds.

| With Activity closed | Before | After |
|---|---|---|
| Sidebar | 50 commits, 7,350 component renders | None |
| Containers page | 107 commits, 55,231 component renders | 6 commits, 3,343 component renders, from its own stats samples |
| Status bar | 51 commits, 2,563 component renders | 16 commits, 148 component renders, the job chip's |
| Main thread | 51.4 s a minute, against 2.8 idle | 4.0 s a minute, against 2.7 idle |

With Activity open, the panel renders for every report before and after (123 and 121 commits), and the main thread went from 55.6 to 11.4 s a minute.

Each report used to replace the jobs list in the same context value as `notify` and `runTask`. Everything that called `useActivity()` rendered again with it, including the workspace, which renders the sidebar and the page. Jobs and notifications now live in a store outside React state, and `useActivity()` returns actions made once per window, which never change. A component reads jobs with `useJobs(select)` and renders again only when what `select` returns changes, so a page that shows whether its own job runs doesn't render for another job's progress. The status bar's job chip selects the running job's title and summary, which a pull changes only as its layers move on, and in the panel each row renders only for its own job.

Select what a component shows from `useJobs`, such as a flag, a count or the one job it follows, rather than the whole list: every report gives its job a new object. The render budget test holds this ([testing.md](testing.md#rendering)).

## Dialogs over long lists

Measured on the production demo build in headless Chromium, with 501 volumes selected on the Volumes page: the time from the engine saying which volumes are in use to the frame that shows the confirmation listing all 501.

| | Before | After |
|---|---|---|
| Confirmation for 501 volumes | 4.3 s | 190 to 360 ms, median about 230 ms |

- **Tables measured themselves again whenever `<html>`'s style changed,** to catch a new font or text size. React Aria writes `overflow: hidden` and `scrollbar-gutter` there while any dialog is open, and the selection bar writes its height there, so the list rendered all its rows again when a dialog opened or closed: two passes of about 2 s each with 501 rows. `useColumnLayout` now compares the text size, density and fonts, and measures again only when one of them changed.
- **What's left** is mostly React Aria making everything outside the dialog `inert`, which restyles the page behind it (about 12,000 elements with 501 rows). Rows of a confirmation out of view skip layout and paint (`content-visibility: auto`), which saves about 30 ms.

Keep `:has()` off selectors whose subject could be any element. Chromium then restyles the whole page after any change to it: with 501 rows behind a dialog, 13,000 elements and about 140 ms each time a button showed its spinner.

## Settings

Measured the way the [0.12 retrospective](retrospectives/0.12.md) measured W5: the production demo build in headless Edge at 1600x1000, each Settings group visited once, then timed from the Ports page to the group's heading on a second visit, with the longest main-thread task during the switch. Main's build and this one ran side by side, five passes each, taking turns, while other builds held the PC's CPU at 100%, so both columns read slow: on a quiet machine, main took 51 to 138 ms, with Appearance and Engines over the 120 ms budget.

| Group | Before | After | Longest task, before and after |
|---|---|---|---|
| About | 141 ms | 111 ms | 63 ms, none over 50 ms |
| General | 137 ms | 114 ms | 73 ms, none |
| Appearance | 193 ms | 111 ms | 100 ms, none |
| Engines | 174 ms | 96 ms | 113 ms, none |
| Images and storage | 191 ms | 127 ms | 78 ms, none |
| Networking | 153 ms | 123 ms | 64 ms, none |
| Developer tools | 158 ms | 97 ms | 91 ms, none |
| Organization | 138 ms | 88 ms | none, none |
| Labs | 160 ms | 109 ms | 63 ms, none |

Medians, with no Labs flag on. With every flag on, the busy PC read 186 to 306 ms before and 133 to 217 ms after.

- A group builds only its own sections. Each section is a component of its own that runs its hook, mounted while its group is open or a search looks through every group. Before, every group page ran all 30 sections' hooks, so new data in any of them, or the side list marking a new section as the page scrolled, rendered the whole page. `src/test/perf/render.dom.test.tsx` holds it: on Developer tools, no other group's hook runs, new data for Test sessions runs only that section's, and scrolling runs none.
- The heading, search and side list show first, and the sections build right after (`useDeferredValue`). A search's results build the same way, so a keystroke doesn't wait for 30 sections.
- Every group but Developer tools stopped reading Quayside's cluster status for the Kubernetes section, which starts `wsl.exe` on Windows: 4 engine calls a minute instead of 6 (the polling budget test).
- Startup JavaScript stays at 885 KB; the Settings chunk grows by 0.8 KB, to 234 KB.

## Long tables

Measured on the production demo build in headless Edge on the test PC, with about 17 other sessions' builds keeping it busy: the same 501-volume page took 3 s in the 0.12 retrospective's run and 8.6 s here, so times here run about three times the retrospective's. Volumes is the `dialogs-many` scenario, opened from Ports in a 1600x1000 window and timed inside the page from the route changing to the frame after its first rows are drawn. The heap is the page's JavaScript heap after a forced collection. Containers is the demo's own containers, then the `tables-containers` scenario's 300 more, each sat on for a minute while stats came every 3 seconds.

| | Before | After |
|---|---|---|
| Volumes with 501 volumes, opened from Ports | 8.5 to 8.9 s, the longest task 5.3 s | 0.46 to 0.53 s, the longest task 235 ms; 0.32 s in a 1280x800 window (`tables-volumes-long`) |
| JavaScript heap with 501 volumes listed | 218.6 MB | 37.5 MB, with 34 of the 501 rows in the page |
| Containers, the demo's 7 containers: main thread a minute | 1.8 s of script, 2.5 s of tasks, 228 ms of layout | 0.7 s of script, 1.4 s of tasks, 23 ms of layout |
| Containers with 307 containers: main thread a minute | 49.2 s of script, 58.2 s of tasks | 2.0 s of script, 3.3 s of tasks |
| Rows React Aria builds for a stats sample, 200 containers | 200 | 0 (`src/test/perf/render.dom.test.tsx`) |

- A table past 120 rows renders only the rows in view, through React Aria's `Virtualizer` with `TableLayout` (`TableFrame`'s `rows` in `src/lib/list.tsx`). The page scrolls the table as it scrolls any other, the rows are `--row` tall and the header `--table-head`, and React Aria keeps keyboard navigation, selection, sorting, `aria-rowcount` and `aria-rowindex`. Columns fit the rows in view and only widen as wider ones scroll in, and a column marked `keep`, such as a status, takes its whole word rather than wrapping, since every row is one line.
- A stats sample renders only the CPU and memory cells whose figures changed. They read the latest sample through `useLatestStats` (`src/lib/queries.ts`), and the page samples with `useStatsSampling`, which doesn't render it. Before, every sample made a new lookup that every running row depended on, so React Aria built all of them again, and the column layout measured the table twice. A reading keeps room for 7 characters (`.live-num`), so a new figure never widens its column, and the layout's observer leaves text changes inside a reading alone.
- Rows stay built while a page renders for something they don't show, such as a selection, a refresh or a job reporting progress. Each table's items are memoized, so React Aria finds the same object for an unchanged row, and every value its cells show is in its dependencies. That relies on a query's data being a new object when it changes, which it is for every IPC result; the demo copies each of its results to match (`demo/fixtures/mock.ts`). `useListState` keeps one sort object until the sort changes; a new one each render had every page sort its list again and hand the table new rows.
- Startup JavaScript grows by 1.4 KB, 906,182 bytes to 907,598 (`scripts/check-bundle.mjs`): the live cells and the store they read. The virtualizer is a 43 KB chunk of its own, loaded when a table passes 120 rows or once Quayside is idle, and the Stats tab's sampling left startup for the container page's chunk.

## Reading an image's layers again

The report: reading node:22-alpine's files again after its layers were cleared from the cache took 1.3 to 1.7 s, against about 0.6 s the first time. Measured with timing logs around each phase of a read (the engine's `save` stream, decompressing and indexing, writing the tar, committing it to the cache) in a temporary test, on an optimized build, node:22-alpine (170 MB, 4 layers) read read-only from WSL Containers 3.1.0 and from saved archives:

| Read of node:22-alpine | Time | Where it goes |
|---|---|---|
| First read, WSL Containers | 0.80 to 0.82 s | `wslc save` streaming: 0.60 to 0.63 s. Indexing overlaps it; committing 11 to 18 ms |
| Again, every layer cached | 0.67 to 0.71 s | All of it `wslc save`; cached layers are skipped by name |
| Again, after the layers were evicted | 0.77 to 0.93 s | The same work as the first read |
| Any of the three while other builds ran on the PC | 1.37 to 1.56 s | The engine's stream slows to 1.0 to 1.3 s, and committing waits for the disk |

So on WSL Containers a re-read does exactly the work of a first read, and the engine's `save` is the floor: a local image's bytes only come from there. The reported spread matched the busy-machine row. Two things made re-reads slower than they needed to be, and both are fixed:

- **Every layer write waited for the disk.** The index after each layer, and the image's summary at the end, were synced to disk. Right after a large unsynced tar, a sync can wait for the disk to take both; on a busy disk the commit phase alone took 0.29 to 0.92 s per read. The layer cache is a cache, so its writes are still atomic (a temp file renamed into place, and a torn index fails to decode and reads as a miss) but no longer synced: usually 5 to 7 ms, at most 61 ms in the same runs.
- **Compressed layers were never recognized.** A cached layer was skipped only when the archive named its blob by the layer's own digest, which is true only for uncompressed layers. Docker Engine 29's containerd image store and Podman's OCI archives save compressed blobs, so every re-read decompressed, hashed and rewrote each layer only to throw it away. Quayside now remembers which layer each compressed blob holds (downloads from a registry too), and forgets it when the layer is evicted. Reading a saved archive of node:22-alpine with gzip layers, with every layer cached: 0.50 to 0.51 s before, 0.016 to 0.020 s after.

| Measure | Before | After |
|---|---|---|
| Re-read with gzip layers cached (saved archive) | 0.50 to 0.51 s | 0.016 to 0.020 s |
| Committing a read's layers on a busy disk | 0.29 to 0.92 s | 5 to 61 ms, usually 5 to 7 |
| WSL Containers re-read after eviction, quiet machine | 0.65 to 0.83 s | 0.66 to 0.79 s (bound by `wslc save`) |

## Duplicate, commit and export

Timed in `engine::ops::live` on the test PC, with WSL Containers 3.1.0 and Docker Desktop 29.10.2 (169 images), while other builds ran. The export is of an Alpine container holding a 64 MB file, 75 MB as a tar.

| Measure | WSL Containers | Docker Desktop |
|---|---|---|
| Export to a file | 0.61 s, 124 MB/s | 0.94 s, 80 MB/s (`docker export -o` took 1.05 s) |
| Size from `inspect --size` against the bytes written | Within 0.4% | Within 0.6% |
| Commit, paused | 0.45 s | 0.68 s |
| Duplicate with a volume to copy, reading the engine one call at a time | 3.2 s | 9.9 s |
| The same, with the reads together | 2.5 s | 3.7 s |

Before it copies anything, Duplicate reads the container, the container and volume lists, and the images for a helper to copy the volume with. Listing images alone took 2.1 s on Docker Desktop with 169 of them, so the reads now run together and the helper's name goes to the copy, which no longer lists the images a second time. An export streams in 256 KiB reads through a 1 MiB buffer and reports its bytes every 100 ms, so Activity redraws at most ten times a second however fast the engine writes.

The same tests on GitHub's Ubuntu 24.04 runner (`live.yml`), with rootless Podman 6.2.1: the commit took 64 ms and the export streamed 75 MB in 0.67 s (112 MB/s). Podman holds the container's lock for a whole export and its `inspect --size` waits for that lock, so Quayside reads Podman's size before the export starts rather than alongside it. On the test PC with its CPU at 100% from other builds, the export took 4.4 s on WSL Containers and 15.2 s on Docker Desktop, and the commit 2.7 s and 4.3 s.

## The Flatpak's host bridge

Inside the [Flatpak](releasing.md#flatpak), every engine command runs on the host through `host-run` and `flatpak-spawn --host`, which costs a round trip over D-Bus on each call. `packaging/flatpak/e2e.sh` times 20 `docker version` calls through the bridge against the same call made on the host, and fails above 50 ms added. On GitHub's runners, the range over four or five runs of the Flatpak workflow:

| Runner | On the host, median | Through the bridge, median | p95 | Added |
|---|---|---|---|---|
| `ubuntu-24.04` (x64) | 16-21 ms | 27.5-37 ms | 30-38 ms | 11-16 ms |
| `ubuntu-24.04-arm` | 11-17 ms | 18-29 ms | 19-30 ms | 7-12 ms |

At the 16 engine calls a minute Quayside allows itself with the window open, that's at most 0.3 s of extra waiting a minute, off the window's thread. Finding a program on the host is one more bridged call, made at most once a minute per program, or after 5 seconds for one that wasn't there. The bundles are 13 MB for x64 and 11 MB for Arm64; the GNOME runtime they run on comes from Flathub once and is shared with other apps.

The startup JavaScript grows by 3 KB (845 KB to 848 KB) for how package-managed copies update. The update command and its highlighting load only in copies that show it.

## GPUs

Quayside finds the computer's [GPUs](../website/content/docs/gpus.md) once a launch, the first time a page asks, and keeps the answer. On the test PC (an AMD Radeon 860M, no NVIDIA driver) DXGI lists the adapter in 6 ms, under the spec's 200 ms; with NVIDIA's driver, `nvidia-smi` runs alongside and adds its own start-up. Each engine's row in Settings > Engines is kept a minute.

GPU use is read with `nvidia-smi`, never as an engine call, and only on a GPU container's Stats tab while it shows. `src/test/perf/polling.dom.test.tsx` runs in the `w1-gpu-nvidia` demo world and holds it there: 30 samples a minute on `/containers/ollama?tab=stats` (one every 2 seconds), none while hidden, and none on any other page, with no extra engine calls from the GPU chip, the GPUs fact or Settings. Without NVIDIA's driver nothing is sampled at all.

The samples come from one `nvidia-smi --query-gpu=… -lms 2000`, which starts with the tab's first sample, prints every GPU's reading every 2 seconds, and stops 6 seconds after the last sample was asked for, as when the tab closes or the window hides. A minute on the tab starts one process where it started 30, one a sample (`host::gpu::tests::one_followed_program_answers_every_sample_until_nobody_asks`, which asks a stand-in for `nvidia-smi` six times and counts one start, then sees it stop and start again).

The startup JavaScript grows by 6 KB (854 KB to 860 KB) for the Containers list's GPU chip and the calls behind it. The Run dialog's GPUs, the Stats tab's charts and Settings > Engines > GPUs load with the pages that show them, so Check GPU's steps don't bring the network diagnostics they share into startup.

## Local models

The Models page and AI setup ask for a scan of this computer's [model servers](../website/content/docs/local-models.md) when they open, then every 30 seconds while the window shows. Nothing else asks for one, and nothing asks while the window is hidden. A scan pings each server's usual port on loopback, all at once, then reads the models of those that answer. It runs no engine command: Model Runner is read over HTTP, and Foundry Local's CLI runs at most once a minute, off the scan's path. `src/test/perf/polling.dom.test.tsx` holds `models_scan` to `/models` and `/ai`, at most 2 a minute with the window visible and none while hidden, and checks every route's engine calls with the flag on.

| Measure | Budget | Now |
|---|---|---|
| A scan with every server absent | 1 s | About 185 ms on Windows, the median of three in `models::tests::with_every_server_absent_a_scan_ends_in_under_a_second`. It took 630 to 690 ms before a port with no listener got a 150 ms ping: Windows retries a refused connection on loopback for about a second, so each absent server cost the whole 600 ms ping. Elsewhere a refused connection returns at once |
| A scan with Ollama answering, two models | None | 145 ms, Ollama 0.40.26 in a container on Docker Desktop (`models::live`); 570 ms with the test PC's CPU busy with other builds |
| Test, `smollm:135m` on the CPU | None | 64 tokens at 91 tokens a second, the first after 963 ms, 518 ms of it loading the model; 14 tokens a second with the CPU busy |

A pull reports its progress to Activity at most every 100 ms, and Test sends the reply in 100 ms batches, so a fast model doesn't redraw the dialog on every token.

The startup JavaScript grows by 1 KB (859 KB to 860 KB, against main's build) for the `/models` route, the Models link in the sidebar and a model pull's progress in Activity. The Models page, its dialogs and glyph, AI setup's **Found on this PC** and an app's models load with the pages that show them.

## Installing and starting

The [install checks](releasing.md#install-checks) time each step on GitHub's runners. Starting runs from launching Quayside to its MCP server answering through `quayside mcp`, which comes after the backend's setup; a check fails when that takes more than 30 seconds. These are 0.11.2's published installers, upgraded from 0.11.1, in [one run](https://github.com/IEvangelist/quayside/actions/runs/52196362309) in December 2026:

| Installer | Runner | Download | Installed | Install | Upgrade | Uninstall | First start | Start after upgrade |
|---|---|---|---|---|---|---|---|---|
| setup.exe, x64 | `windows-latest` | 10.8 MB | 37.2 MB | 3.2 s | 3.2 s | 3.0 s | 7.2 s | 0.5 s |
| setup.exe, Arm64 | `windows-11-arm` | 9.6 MB | 33.1 MB | 4.5 s | 4.2 s | 4.4 s | 1.1 s | 0.6 s |
| MSI, x64 | `windows-latest` | 15.2 MB | 37.1 MB | 2.6 s | 2.0 s | 2.2 s | 6.8 s | 0.5 s |
| MSI, Arm64 | `windows-11-arm` | 14.3 MB | 33.1 MB | 3.4 s | 19.1 s | 3.1 s | 1.1 s | 0.7 s |
| `.deb`, x64 | `ubuntu-latest` (26.04) | 18.2 MB | 47.3 MB | 11.2 s | 2.4 s | 1.7 s | 2.2 s | 0.6 s |
| `.deb`, Arm64 | `ubuntu-26.04-arm` | 17.3 MB | 40.8 MB | 8.5 s | 4.7 s | 2.3 s | 2.4 s | 0.6 s |
| `.rpm`, x64 | `fedora:45` on `ubuntu-latest` | 18.3 MB | 47.2 MB | 24.1 s | 1.1 s | 4.1 s | 3.8 s | 3.2 s |
| `.rpm`, Arm64 | `fedora:45` on `ubuntu-26.04-arm` | 17.3 MB | 40.8 MB | 16.1 s | 1.1 s | 3.2 s | 3.8 s | 3.8 s |
| AppImage, x64 | `ubuntu-latest` (26.04) | 91.2 MB | 91.2 MB | 0.1 s | 0.1 s | 0 s | 6.4 s | 1.3 s |
| AppImage, Arm64 | `ubuntu-26.04-arm` | 88.6 MB | 88.6 MB | 0.2 s | 0.2 s | 0 s | 2.9 s | 1.2 s |
| DMG, Apple silicon | `macos-latest` (26) | 14.6 MB | 33.8 MB | 13.5 s | 3.8 s | 0 s | 2.6 s | 1.1 s |
| DMG, Intel | `macos-26-intel` | 15.9 MB | 39.1 MB | 4.4 s | 8.0 s | 0 s | 2.2 s | 1.1 s |

The first start on a runner is the slowest one, up to 7.2 s on Windows x64 in this run and 13.6 s in [another](https://github.com/IEvangelist/quayside/actions/runs/52199797571); every later start answered within 1.3 s, except in the Fedora container, where each start took over 3 s. The `.deb` and `.rpm` installs include downloading WebKitGTK and the rest of their dependencies.

## Budgets

Last measured after structured logs, network diagnostics, the app model, image layers and watch landed. What each release is held to. The bundle, polling and render budgets fail CI ([testing.md](testing.md#budgets)); the others are re-measured with `e2e/perf.mjs` before a release.

| Measure | Budget | Now |
|---|---|---|
| Idle CLI/min besides stats samples, any page, window visible | 16 | 4 to 16, checked per page in CI by the polling budget test |
| Stats samples while a page shows CPU or memory | One per 3 s, so at most 20 a minute | 20 from an engine that answers at once; about 11 on WSL Containers, whose `stats` takes longer |
| Idle CLI/min, window hidden or in the tray | 2 | 0, checked per page in CI by the polling budget test |
| Reads a minute, any page, with live updates paused | 0 | 0, checked per page in CI by the polling budget test: no engine call, stats sample, glance, GPU or energy sample, model scan, machine list, USB read or call log read ([Live updates](../website/content/docs/accessibility.md#live-updates)) |
| Call log reads a minute (`diagnostics_calls`), any page | 4 with the status bar's recent log closed, 20 on Diagnostics, 0 while hidden or paused | 4, 20 on Diagnostics and 16 on AI with an agent connected, and 0 while hidden or paused, checked per page in CI by the polling budget test ([Diagnostics and metrics export](#diagnostics-and-metrics-export)) |
| Container lists a minute on Apps and Sandboxes | 4 | 4, checked in CI by the polling budget test ([Container lists and startup](#container-lists-and-startup)) |
| Engine calls when the window comes back to the front, any page | 1 | 0 or 1, checked per page in CI by the polling budget test |
| Container lists a minute with a container in a crash loop, after its first 30 s | 6 | 6, checked in CI by `src/test/settlingPoll.dom.test.tsx` |
| Idle CPU %, any page | 3 | 0.2 to 2.3 |
| First data after launch | 1.5 s | 1.0 s |
| Launch to the MCP server answering, on GitHub's runners | 30 s | 0.5 to 13.6 s, the high end a fresh Windows runner's first start; checked for every installer by `install.yml` ([Installing and starting](#installing-and-starting)) |
| Startup JavaScript | 900 KB | 838 KB (857,972 bytes) after the 0.12 retrospective's fixes, from 888 KB: the entry carries no preload lists, the welcome page loads when a launch shows it, and code only lazy pages call left the modules startup imports ([Startup JavaScript](#startup-javascript)). Checked in CI by `scripts/check-bundle.mjs`. The command palette's commands and the Pull, Build and Sign In dialogs load after startup, when the app is idle, and are mounted before anyone opens them (Pull opens in 45 ms after idle, as before). React Aria's strings for languages other than English are left out at build time (`@react-aria/optimize-locales-plugin`, 52 KB), and the Preview languages' load as chunks of their own ([Languages](#languages)). Splitting vendor code into its own chunks made startup larger, not smaller: with any manual chunk group, Rolldown preloads 70-odd shared files (868 to 940 KB), and a desktop app reading from disk gains nothing from caching them separately. In December 2026, with startup at 900 KB, Sign In (which brought all of `Registries.tsx` along), the update dialog and Engine Resources (which App took one hook from) left startup: 922,199 bytes to 877,259. On 29 December 2026, with startup at 907 KB once the localization sweep's last shards were in, the Activity panel with React Aria's tabs (20 KB), the no-results illustration and quips (6 KB) and the MCP confirmation dialog (4 KB) left it too ([startup-diet](specs/startup-diet.md)). Each loads once Quayside is idle or the moment it's needed (`src/components/afterStartup.ts`). Measured on d03033f0 with `scripts/check-bundle.mjs`, and each part with `vite build --sourcemap` and `source-map-explorer`: 928,498 bytes to 899,925 |
| Containers page with 200 containers, rows React Aria builds per stats sample | 0: only the CPU and memory cells render | 0, checked in CI by the render budget test (200 before, [Long tables](#long-tables)) |
| A page rendering again for something its rows don't show: rows built again | 0 | 0 for a selection on Volumes, checked in CI by the render budget test |
| Volumes with 501 volumes: opening it, and its JavaScript heap after a collection | 500 ms, 60 MB | 0.32 s at 1280x800 and 0.46 to 0.53 s at 1600x1000 on a busy test PC, 37.5 MB ([Long tables](#long-tables)); the `tables-volumes-long` flow fails past 2 s and 60 MB |
| Log viewer at 1,000 lines a second, commits per 100 ms batch | 1 | 1.02: 51 commits for 50 batches, the stream going live among them. Checked in CI by the render budget test, which also holds following a line at a time to rendering the new row ([Following a log](#following-a-log)) |
| Volumes page with 200 volumes, commits while a confirmation opens over it | 0 | 0, checked in CI by the render budget test |
| A job reporting progress 10 times a second on Containers: components each report renders outside the status bar's job chip and the Activity panel | 0 | 0, checked in CI by the render budget test ([Job progress](#job-progress)) |
| Confirmation for 500 volumes, from knowing its rows to showing them | One frame, with every row | The first frame, median about 230 ms ([Dialogs over long lists](#dialogs-over-long-lists)); the `dialogs-bulk-many` flow checks every row arrives with the dialog and fails past 2 s |

## Finding the proxy

Every HTTP client Quayside makes asks `src-tauri/src/http/route.rs` which proxy each request goes through. Manual mode, Off and the proxy variables are answered in memory. System mode and PAC Script ask the operating system (WinHTTP, CFNetwork or the desktop's settings) and keep each answer for five minutes per scheme and host, and the usual addresses are looked up in the background at startup.

| Measure | Budget | Now |
|---|---|---|
| A cached lookup | Under 0.1 ms | 1.9 µs in a debug build, from `http::route::tests::cached_lookups_take_under_a_tenth_of_a_millisecond` |
| The first lookup for a host | At most 2 s, then direct with a note | 2.0 to 2.5 s with a lookup that takes 2.6 s, from `http::route::tests::a_slow_lookup_falls_back_to_direct_within_the_cap_and_fills_the_cache_later`. A real WinHTTP lookup on a Windows 11 PC without a proxy: 8 ms first, about 1 ms after (`http::system::tests::live_lookup_timing`) |
| Idle engine calls | Unchanged | Settings > Network reads its status once when Settings opens and doesn't poll; the HTTPS inspection check runs at most every ten minutes |

## Labs flags and managed settings

Quayside reads its managed settings once while it starts, before the window shows; the budget is 10 ms. `policy::tests::reading_a_policy_file_takes_well_under_ten_milliseconds` holds a full policy file's read and parse to it (the median of 21 reads, in a debug build), and the real read's time shows in Diagnostics under **Managed settings** and in the `policy.read` log record. On Windows, opening a registry key that isn't there takes microseconds, so a computer without a policy pays almost nothing.

Measured on a Windows 11 PC in a debug build: with no policy anywhere, reading every place takes 0.02 ms, and a policy file with every section, a PEM certificate among them, takes 0.4 to 0.8 ms to read and check. Certificate files the policy names are read on the network's startup thread, not here.

The window asks for the Labs flags once (`features_list`, when the workspace first shows) and keeps the answer. Changes arrive with the backend's `features-changed` event, so neither flags nor policy are polled. `e2e/flows/w0-flags-policy.mjs` checks this: one `features_list` and one `policy_get` at startup, and neither again after a flag goes on, the command palette opens, Settings moves to another section or View Policy opens.

## Debug shells

A [debug shell](../website/content/docs/container-details.md#debug-shells) does its work when someone opens one. Nothing polls: the Terminal tab calls `container_debug_options` once, when it shows the choice (on Apple's containers that runs `tar --help` in the container too), and BusyBox and the toolbox images download on first use. Measured over two runs of the `engine::debug` live tests against `gcr.io/distroless/static`, in a debug build on a Windows 11 PC (build 26300) while other builds kept its CPU at 100%:

| Measure | Budget | Docker Desktop 29.10.2 | WSL Containers 3.1.0 |
|---|---|---|---|
| Toolbox with its image cached: Open Debug Shell to the prompt | 3 s | 0.77 to 1.02 s, 0.47 to 0.65 s of it starting the toolbox | Not supported |
| Copy In: BusyBox's tar through `cp -` | 500 ms | 127 to 153 ms | 102 to 119 ms |
| Copy In: Open Debug Shell to the prompt | None | 0.67 to 0.79 s | 0.64 to 0.88 s |
| Downloading and checking BusyBox, once per platform | None | 0.62 s | 0.64 s |

Before it copies, Copy In inspects the container and its image again, in case either changed since the choice showed; on a busy PC each `wslc inspect` takes 0.6 to 1.1 s. The netshoot toolbox (158 MB) takes as long as the network does the first time, and the terminal shows its progress meanwhile. Set `QUAYSIDE_LIVE_BUDGETS=1` to make the live tests fail over budget; otherwise they print their times.

While measuring, the console host of Windows 11 build 26300 held a pseudo-console's output for about 3 seconds until something answered its request for the terminal's attributes. The Terminal tab's xterm.js answers it. Pulls, pushes and builds read the console themselves and didn't, so each one showed nothing for its first 3 seconds; they answer it now. `cmd /c echo` through `pty::stream_pty` takes 0.27 s, against 3.09 s without the answer (`pty::tests::conpty_output_isnt_held_back`).

## Templates

The [Templates page](../website/content/docs/templates.md) is a lazy chunk of 31.6 KB (9.9 KB gzipped), plus 4.3 KB it shares with the command palette, loaded once Quayside is idle or when the page first opens. It reads the catalog, which is built into Quayside and parsed once, and the launches from Quayside's own `templates.json`; neither reaches the engine, and nothing on the page polls. The Launched list's lamps read the container list the sidebar already keeps, and only while something has been launched. Nothing downloads until a launch, and during one, download progress reaches the window at most every 100 ms. Measured with `templates::live::launches_valkey` (Valkey 9.2.2, 22 MB) in a debug build on a Windows 11 PC (build 26300) while other builds kept its CPU busy:

| Measure | Budget | Docker Desktop 29.10.2 | WSL Containers 3.1.0 |
|---|---|---|---|
| Launch Valkey with its download: pull, volume, start and ready | None | 37.8 s | 17.3 s |
| Launch Valkey with its image already there | None | 8.4 s | 4.9 s |

## Containerize a folder

[Containerize a Folder](../website/content/docs/containerize.md) reads the folder when its page opens, again when a choice changes, and on **Read Again**; nothing polls, and the page calls the engine only for **Build and Run**. The read walks at most four levels and 20,000 entries, honors `.gitignore` and `.dockerignore`, never opens folders like `node_modules`, and reads only the manifests and entry points it needs. The page says how many files it read and how long that took.

| Measure | Budget | Now |
|---|---|---|
| Reading a 10,000-file Node.js project and finding its stack | 300 ms | 36 to 44 ms in a release build, from the `containerize/detect_10k_file_project` bench, on a Windows 11 PC while other builds ran |
| The same, in a debug build | 1.5 s | Held by `craft::scaffold::tests::detection_reads_a_10000_file_repository_within_its_budget` |
| Idle engine calls | Unchanged | None |

## The change timeline

The [change timeline](../website/content/docs/app-details.md#timeline) does nothing while its Labs flag is off. While it's on, each container event the engine reports costs a lookup in memory and a line appended to one or two files, on a thread of its own that batches what arrives within 100 ms, so the event stream never waits on the disk. The window hears `timeline://changed` and reads a timeline again only when that names it. Measured in a release build on a Windows 11 PC while other builds kept its CPU at 80%:

| Measure | Budget | Now |
|---|---|---|
| Recording one entry | Under 1 ms | 216 µs (181 to 260 µs), from the `timeline/append_one_entry` bench: open the file, append the line, close it, and compact it once it passes 5 MB. CI's Linux runner took 8.54 µs; on Windows, opening and closing the file costs most of the time |
| Reading 1,000 entries | Under 50 ms | 1.54 ms (1.50 to 1.58 ms), from the `timeline/read_1000_entries` bench, and 984 µs on CI's Linux runner. The Timeline tab reads 200 at a time |
| A file | 5 MB and 30 days | Compacted to 4 MB, oldest entries first, when an append takes it past 5 MB; entries past 30 days go when Quayside starts and once a day |
| Idle engine calls | Unchanged | None more on any page: the polling budget test counts an app's and a container's Timeline tab, and `timeline_list` reads only Quayside's files |
| Startup JavaScript | 900 KB | 861 KB, half a kilobyte more than without the timeline (its tab in the two pages, its Labs card and palette wiring). The tab (24 KB), its helpers (9 KB) and the card Labs shows when the flag goes off (2 KB) load when they're first needed |

## Test sessions

[Test sessions](../website/content/docs/testcontainers.md) sit on the Docker API's request path: before each request goes to the engine, the hook reads its headers, method and path, and for Testcontainers' requests the small JSON answers that say which containers a session made. Request bodies pass through untouched, and nothing is read while recording is off. The file is written off the request path, at most every 2 seconds, and the window reads sessions again only when `tests://changed` says to. Measured in a release build on a Windows 11 PC (build 26300) while other builds ran:

| Measure | Budget | Now |
|---|---|---|
| The hook, on a request from anything but Testcontainers | Under 0.5 ms | 101 ns (99 to 103 ns), from the `test_sessions/hook_docker_cli_request` bench: a few header lookups |
| The hook, on an inspect from Testcontainers with the answer recorded | Under 0.5 ms | 10.6 µs (10.2 to 11.0 µs), from the `test_sessions/hook_testcontainers_inspect` bench. In a debug build, with every other test running beside it, the median of 3,000 mixed requests is 5.6 µs and the 95th percentile 73 µs (`testsessions::tests::the_hook_adds_well_under_half_a_millisecond_per_request`, which holds the median under 0.5 ms) |
| Reading a test process's folder, once per connection | None | One `OpenProcess`, `NtQueryInformationProcess` and three small `ReadProcessMemory` calls on Windows, or a `readlink` of `/proc/<pid>/cwd` on Linux, the first time a Testcontainers request on the connection needs it |
| Idle engine calls | Unchanged | None while no session runs. While one does, Quayside looks every 5 seconds at its test processes without calling the engine, and lists containers once for a session that went quiet for 2 minutes with no process to watch. The Tests page lists containers once as it opens and on Check Again; the polling budget test counts the page, a session and its Logs tab |
| Startup JavaScript | 900 KB | A few hundred bytes more, for the sidebar item, the page's title and its palette command; the page itself is a lazy chunk of 25 KB, loaded when it first opens |

## The command line

[`quayside`](../website/content/docs/command-line.md) is the app's own binary: `main.rs` hands the arguments to `cli::run` before Tauri starts, so a command pays for a process start and one request over the control pipe, and nothing else. The app answers on a pipe it opens at startup and does nothing between requests. Measured with `node` timing 15 runs of each command against a debug build on a Windows 11 PC (build 26300), with WSL Containers 3.1.0 as the engine and other builds running:

| Measure | Budget | Median | Range |
|---|---|---|---|
| `quayside --version`, which never reaches the app | 1.5 s in CI smoke | 32 ms | 27 to 37 ms |
| `quayside --version` through `bin\quayside.cmd`, as a terminal runs it | None | 173 ms | 141 to 314 ms |
| `quayside features list --json`: one round trip with no engine call | 5 s in CI smoke | 31 ms | 28 to 38 ms |
| `quayside status --json`, which lists the engine's containers | 5 s in CI smoke | 165 ms | 147 to 241 ms |
| `quayside ps --json` | None | 175 ms | 149 to 283 ms |
| `quayside engines --json`, which looks for every engine | None | 423 ms | 280 to 605 ms |
| `quayside ports`, which asks each published port what answers there | None | about 5 s | 4.6 to 5.2 s in two runs |
| `quayside init` on the Express sample, which reads the folder in its own process with Quayside closed | None | 275 ms | 200 to 453 ms in three runs |
| `quayside status` with Quayside closed | None | 30 ms | 27 to 32 ms |
| `quayside ps --json` with Quayside closed: starting it, then the list | 90 s, then it gives up | 1.8 s | 1.73 to 1.87 s |
| A request and its answer over a real pipe, in process (`cli::tests::a_round_trip_takes_milliseconds`) | 25 ms median | under 1 ms | |

Batch files cost Command Prompt about 140 ms to start, which is most of the shim's time. `quayside ports` waits on the [Ports](../website/content/docs/ports.md) probes, which give each port up to a second: here WSL Containers' relay took 2.9 s to pass nginx's page to curl. The CI smoke job runs `quayside status --json` against the release build it tests, with the exe and through the shim, and puts the medians of `--version`, `status --json` and `features list --json` in its summary; a median over budget fails the job. On GitHub's Windows runner, with no engine, the release build answered `status --json` in 18 ms, or 43 ms through the shim, and the medians were 16 ms for `--version`, 18 ms for `status --json` and 17 ms for `features list --json`.

## Network Doctor

[Network Doctor](../website/content/docs/diagnostics.md#network-doctor) does its work when someone runs it, and nothing polls. Its tab, and Trace a Request's Through the Host mode, ask once as they open whether BusyBox is already there (one `image inspect`). A run checks three sides at once. In the container, the probe starts, then its lookup, its connection (with TLS after it) and its largest packet run side by side. Where the engine runs, the lookup runs beside the read of this computer's routes and the engine's subnets. On this computer, the lookup, connection, TLS, proxy, the target's answer, reserved ports, adapters and WSL's settings all run at once. Each step stops at 5 seconds and says so. The slow one is Windows' Hyper-V firewall, 1.6 to 10 s to read the first time, so its read starts with the run and is kept for 10 minutes. The verdict shows when the last step ends, and the probe is removed as soon as its own steps finish, beside the rest. The window gets the report at most every 100 ms.

Measured with `netdiag::doctor::live` in a debug build on a Windows 11 PC (build 26300) while other builds kept its CPU busy:

| Measure | Budget | Docker Desktop 29.10.2 | WSL Containers 3.1.0 |
|---|---|---|---|
| example.com from a new container, to the verdict | 15 s | 6.8 s; 8.7 s the first time that day | 3.9 s; 12.4 s the first time that day |
| The same, with its helpers removed | 15 s | 6.9 s; 9.9 s the first time | 4.8 s; 14.4 s the first time |
| example.com from a running container, with clean-up | 15 s | 10.3 s, 3.6 s of it `docker run` reading where the engine runs | 4.2 s |
| `10.255.255.1:443`, which never answers, to the verdict | 15 s | 9.6 s; 10.2 s with clean-up | 8.8 s; 11.0 s with clean-up |
| A name that doesn't exist, with clean-up | 15 s | 5.8 s | 5.9 s |
| The slowest step | 5 s | 5.0 s, at its limit: WSL's settings waiting on the first firewall read, and the connection to `10.255.255.1` | 5.0 s, at its limit: TLS from this PC to `10.255.255.1` |

Set `QUAYSIDE_LIVE_BUDGETS=1` to make the live test fail over budget; otherwise it prints its times. On GitHub's Ubuntu runner, rootless Podman 6.2.1 ran the whole test, all five runs with BusyBox's first download, in 65.5 s (`live.yml`, which doesn't show a passing test's output).

| Measure | Budget | Now |
|---|---|---|
| Idle engine calls | Unchanged | None more on any page: the polling budget test counts Diagnostics' Network Doctor tab and a container's Network tab in Through the Host |
| Startup JavaScript | 900 KB | 873 KB, 1,533 bytes more than main's: Run Network Doctor on Activity's failed pulls and pushes and their toasts, and the links into the tab (`scripts/check-bundle.mjs`). The panel (21 KB) loads when the tab or Through the Host first shows |

## Log queries and alert rules

A Logs tab's query runs in the backend (`src-tauri/src/logquery`), in a view of the lines the tab follows: each line that passes through on its way to the window is numbered and, while a query is set, marked with whether its entry matches, so the window never filters a batch itself. Setting a query answers with a bitmap of the lines the view holds. Measured in a release build on a Windows 11 PC while other builds ran:

| Measure | Budget | Now |
|---|---|---|
| A query over 100,000 lines | Under 150 ms | 34.9 ms (34.6 to 35.2 ms) for `(timeout OR level>=warn OR Exception) -health service:api @-2h` over three services' lines, from the `log_queries/query_100k_lines` bench, and 21.6 ms for one word (`log_queries/word_100k_lines`). Words are matched without lowercasing a copy of each line |
| A summary of 100,000 lines | Under 150 ms | 17.5 ms (16.7 to 18.5 ms) from `log_queries/summary_100k_lines`: levels over time, top values and percentiles. While the panel is open it catches up at most every 2 seconds, and not while the window is hidden |
| Lines while a query is set | One commit per batch, as without one | The render budget test runs the log viewer at 1,000 lines a second with a query set and holds it to the same budget, with one `logs_query` call for the whole run. A query with a time range runs again every 30 seconds so its window moves |
| Memory | The Logs tab's line cap | A view keeps the newest entries the tab keeps (50,000 by default) without their ANSI styles. Quayside keeps 24 views at most, and a view nothing feeds goes after 5 minutes |
| Idle engine calls | Unchanged | None more on any page: queries, summaries and suggestions read Quayside's own views |
| Alert rules off | Nothing runs | Engine events return from the rules' hook at once; no follow, no timer |
| Alert rules on | One follow per running container a rule names | `logs --follow` from that moment (`--since` now on WSL Containers, which refuses `--tail 0`), counted as the lines arrive; rules for no lines are checked every 15 seconds, only while one follows something. On the test PC a rule fired 69 to 147 ms after the third matching line on Docker Desktop 29.10.2 (`logalerts::runner::live`, on the engine's clock) |
| Rules on pods and dev containers | No more calls | A container's pod comes from the container list's own `podman ps`, which asks for it with `--pod` (`PodName`, `IsInfra`), and a dev container's containers from the labels that list already has, so the runner still lists containers once. Each container is followed as a container rule's is |
| Rules on a Kubernetes app | One watch per app and one follow per container; no polling | One `kubectl get` of the namespace's workloads and pods, then one `kubectl get pods --watch` and one `kubectl logs -f` per running container. A pod of a workload not seen before takes one more listing; a cluster that can't be reached is tried again after 5 seconds, doubling to a minute. With no rule on a Kubernetes app, nothing reads the cluster or `kube.json` (`logalerts::tests::kubernetes_rules_get_one_watch_per_app_in_the_chosen_context`, `a_rollout_replaces_the_pods_a_kubernetes_rule_follows`). On kind 0.33.0 in the live workflow, the live test took 5.3 s from applying the app through two firings with a rollout between them (`logalerts::kube::tests::live_a_rule_follows_an_apps_pods_through_a_rollout`) |
| Startup JavaScript | 900 KB | 882 KB, 502 bytes more than main's (`scripts/check-bundle.mjs`). The summary (9 KB) and the rules dialog (14 KB) load the first time they open, and the listener that turns a firing into a notification (1 KB) loads only while the flag is on |

## Following a log

A Logs tab keeps the lines it follows in a `LogBuffer` (`src/lib/logs.ts`). New lines go on the end, and the counts, the rows shown and each row's height change by what came in and what was trimmed, so a line costs the same with 1,000 lines held as with 50,000. The tab draws the rows in view and 20 on either side, places them itself, and follows the newest line by writing the scroll position, so a new line renders its own row and the level counts and nothing else. The backend sends each Logs tab at most 5,000 lines every 100 ms (`src-tauri/src/logquery/outbox.rs`). Past that it keeps the newest 5,000 and sends a marker that the tab shows as a row, "Skipped 12,345 lines to keep up". An app's containers share their tab's allowance.

The window's numbers come from the demo's production build, measured as the 0.12 retrospective measured W2: headless Edge at 1600x1000 following shop-api-1, which logs about a line a second, with CDP's main-thread metrics over 30 s. Each is the median of three runs, less what the same page costs on its Inspect tab with nothing followed (49 ms of script and 104 ms of tasks in 30 s). The test PC ran Windows 11 while other sessions' builds kept it busy, and took 2.7 times as long for 0.13.0's tasks as GitHub's Windows runner did (app-perf run 52669568670: 633 to 669 ms of script and 1,009 to 1,051 ms of tasks a minute on the Logs tab, about 9.8 and 15.6 ms a line).

| Measure | Budget | Now |
|---|---|---|
| Main thread per followed line | 3 ms | 3.1 ms of script and 9.2 ms of tasks with 180 lines held, and 2.6 and 10.1 ms with 50,000, from 31.5 and 41.5 ms in 0.13.0. At the runner's speed that's about 1 ms of script and 3.5 ms of tasks. Most of what's left is the frame each line needs: this page spends about 2.7 ms of a frame here on pre-paint, paint and layers, as much on its Inspect tab as on its Logs tab |
| Rows rendered per line | The new row | 1.0, from 176 in 0.13.0, counted with a React DevTools hook. The render budget test follows 30 lines with 1,000 held and with 50,000, and fails if anything but the new rows, the level counts and the Logs tab itself renders |
| A line with 50,000 held | 0.1 ms | 0.023 ms to add a line and read what the tab shows, and 0.009 ms with a level filter and a query set, from 3.08 and 7.59 ms with 0.13.0's `mergeEntries` and `viewEntries`. With 1,000 held, 0.020 and 0.009 ms, from 0.070 and 0.118 ms. Both versions' code timed on the same lines in Node, with Vitest on the test PC |
| A flood | 5,000 lines per tab every 100 ms | The window gets 5,000 lines as they're read and the newest 5,000 after a marker at the next tick (`logs/follow_cap`, under [Benches](#benches)). The `retro-logs-skipped` flow follows a container that writes 22,345 lines at once |
| Startup JavaScript | 900 KB | 906,154 bytes, 28 fewer than main's (`scripts/check-bundle.mjs`). The Logs tab's code (60 KB) loads when it first shows |

Two `:has()` rules on a detail page's tabs looked through all of the tabs' descendants, so Blink ran them again for every row added to the log and walked every row when the summary was closed: 0.6 to 0.7 ms of style a line on the test PC. They now name the path to the Logs box with child combinators. The app's `:has()` rules on `:root` and `.shell` (toasts, dialogs, the selection bar and the Ask dock) still run for every element added anywhere, a few tenths of a millisecond a line here.

## Kubernetes on every OS

[Quayside's cluster](../website/content/docs/kubernetes.md#quaysides-cluster) and Helm change nothing until asked, and read only while their views show. Measured with `kube::cluster::live::k3d_end_to_end::docker` in a debug build on a Windows 11 PC (build 26300) with Docker Desktop 29.10.2, while other builds kept its CPU busy:

| Measure | Budget | Now |
|---|---|---|
| CPU and memory reads | Every 15 s while Nodes, Pods or an app's Workloads tab shows; none while the window is hidden | Held per page by the polling budget test, below |
| Setting up in containers: k3d download, image pulls, a server and an agent, metrics-server | None | 52 to 70 s over three runs; 45 to 53 s on rootless Podman 6.2.1 on CI's Ubuntu runner |
| Upgrading from k3s 1.36.8 to 1.37.4, keeping the data | None | 31 to 47 s over three runs; 46 to 50 s on rootless Podman |
| A Helm preview's diff | Off the window's thread | Rendered manifests are compared in the backend (`kube::helm::diff_manifests` in `spawn_blocking`); the dialog draws an object's lines only once it's open, the first three to start with |
| Version check | Only when the version picker opens | One request to `update.k3s.io`, kept an hour |
| Startup JavaScript | 900 KB | 882 KB, 376 bytes more than main's 882 KB (`scripts/check-bundle.mjs`): the setup dialog, the Helm views and the metrics columns load with the pages that use them |

## Compose to Kubernetes

[Preview for Kubernetes](../website/content/docs/compose-to-kubernetes.md) reads the compose file and the files it names, and asks the cluster only when Deploy opens. Measured on the Windows 11 test PC in a debug build:

| Measure | Budget | Now |
|---|---|---|
| Converting an app, again with each pick | Median under 100 ms in a debug build | 15 to 18 ms over two runs for `samples/compose/shop` (17 objects), the median of 21 beside the module's other tests (`kube::convert::tests::converting_an_app_takes_well_under_its_budget`); single runs reached 108 ms while other builds kept the PC busy. Reading and converting run in `spawn_blocking`; parsing the compose file is the `compose/parse_and_interpolate_200_services` bench |
| Asking the engine while converting | Nothing new on a pick | Images of services that publish no ports are inspected one at a time, 16 at most, and each answer is kept 5 minutes |
| Checking with the cluster | Only when Deploy opens | At most four kubectl calls, each with a timeout: the namespace, the objects there now, what the app no longer has, and a server-side dry run. Cancel stops it, and the plan is kept 15 minutes |
| Deploy output | A batch at most every 100 ms | 1,001 lines logged at once reach the window as 2 messages, every line once and in order (`kube::convert::tests::deploy_output_reaches_the_window_in_batches`), so a build printing hundreds of lines a second updates its Activity job a few times a second |
| Deploying `samples/compose/shop` to a new k3d cluster | None | Setting up took 44 s and deploying 182 s on Docker Desktop 29.10.2, most of it k3s pulling postgres, redis and nginx (`kube::convert::live`). The whole live test took 83 s with Docker Engine 28.0.4 and 117 s with rootless Podman 6.2.1 on CI's Ubuntu runner |
| Idle engine calls | Unchanged | 6 a minute while the page shows and none while it's hidden, counted by the polling budget test below |
| Startup JavaScript | 900 KB | 858 KB, 465 bytes more than main's 858 KB (`scripts/check-bundle.mjs`). The page (25 KB) and its commands (2 KB) load when it opens |

## Kubernetes apps

A Kubernetes app's page and the Apps page keep one `kubectl get pods --watch-only -o name` on the namespace, or on every namespace for Apps, while they show (`src-tauri/src/kube/watch.rs`). kubectl watches one kind at a time, and pods change with nearly everything an app does, so a pod's change is when the window reads the app again: a `kube_apps`, which is two kubectl processes, its objects and its Warning events. The window decides when (`nextKubeRead` in `src/lib/kube.ts`). Quayside's cluster's status reads WSL's registry entries instead of running `wsl.exe`. Counted by the polling budget test and the minute of reads in `src/test/kube.test.ts`, with `wsl --list --quiet` timed on the Windows 11 test PC while other sessions' builds ran:

| Measure | Budget | Before | Now |
|---|---|---|---|
| kubectl on a Kubernetes app's page, a minute | 8 | 24: `kube_apps` every 5 seconds, 16 on its Workloads tab | 2 while nothing changes, besides the watch the page keeps. At most 8 while pods keep changing, a read every 15 seconds. 7 while Quayside can't watch: a read every 20 seconds and another try at the watch each minute |
| kubectl on Apps with a context, a minute | 6 | 12: `kube_apps` every 10 seconds | 2 while nothing changes. At most 6 while pods keep changing, a read every 20 seconds. 5 while Quayside can't watch, a read every 30 seconds |
| A pod's change on screen | None | At the next read, up to 5 seconds on an app's page and 10 on Apps | Within about a second when the page last read the app 15 seconds ago or more (20 on Apps), otherwise at that mark. The watch tells the window once a second at most |
| Quayside's cluster's status on Images, an image's page, Settings and Preview for Kubernetes, a minute | None while idle | 2 on each page, each a `wsl --list --quiet`: 0.67 to 6.4 s on the test PC, 1.08 s the median of 10 | None. A page or an image's menu reads it as it shows it, when the one kept is over 5 minutes old or there's none, and Settings every 2 seconds while the cluster starts. Quayside's own start, stop, setup, reset, removal and recovery set it |
| Opening the command palette | No read | A read when the one kept was over 30 seconds old | None once a page has read the status, which is kept for the session: the palette offers **Start Quayside's Cluster** from it. With nothing read yet, opening the palette reads it once |
| One status read | No process | `wsl --list --quiet` on every Windows PC with WSL, then the settings, the kubeconfig and PATH read on an async worker | Those files and PATH on the blocking pool. WSL's registry entries only while a cluster in a WSL distro is set up, being set up or running: about 2 ms through PowerShell, and Quayside reads them through the registry API. A read is reused for 3 seconds, or until Quayside changes the cluster |
| A stopped cluster in containers | No worker held | A blocking 300 ms connect on an async worker for each read, where a closed port takes about 2 seconds to refuse on Windows, and the engine's volumes and networks listed for each read | The connect waits without holding a worker (`kube::cluster::tests::a_cluster_that_doesnt_answer_holds_no_worker`). Volumes and networks are read once a minute at most, and again once Quayside changes the cluster or its containers change |
| Startup JavaScript | 900 KB | 885 KB (906,182 bytes) | 885 KB, 56 bytes more (`scripts/check-bundle.mjs`): a menu's `onOpen`, which the image menus use. The watch and its timing load with the Apps page |

## Polling, page by page

What the polling budget test (`src/test/perf/polling.dom.test.tsx`) counts on each page over a simulated minute, with the demo standing in for the engine. The demo answers at once, so these are the most calls a page can make; an engine that takes longer to answer makes fewer.

Stats samples are counted apart from the 16, under their own cap of one per `STATS_INTERVAL` (3 s). Live CPU and memory readings are what the Containers page and a container's Stats tab are for, and fitting them inside the 16 would slow those charts to one reading every 5 seconds.

| Page | Engine calls a minute, besides stats | Stats samples a minute | While hidden |
|---|---|---|---|
| Containers | 4 (`containers_list`) | 20 | 0 |
| A container's Stats tab | 4 | 20 | 0 |
| A container's Logs, Timeline, Inspect and Storage tabs | 4 | 0 | 0 |
| Apps | 8 (`containers_list` 4, `apps_list` 2, `devcontainers_list` 1, `kube_apps` 1) | 0 | 0 |
| An app's Graph, Logs, Timeline and Watch tabs | 6 (`containers_list` 4, `apps_list` 2) | 0 | 0 |
| A dev container and its tabs | 5 (`containers_list` 4, `devcontainers_list` 1) | 0 | 0 |
| A Kubernetes app | 5 (`containers_list` 4, `kube_apps` 1) | 0 | 0 |
| A Kubernetes app's Workloads tab | 9 (`containers_list` 4, `kube_metrics` 4, `kube_apps` 1) | 0 | 0 |
| Kubernetes | 8 (`kube_objects` 4, `containers_list` 4) | 0 | 0 |
| Kubernetes, on Nodes or Pods | 12 (`kube_objects` 4, `kube_metrics` 4, `containers_list` 4) | 0 | 0 |
| Kubernetes, on Helm releases | 8 (`kube_helm_releases` 4, `containers_list` 4) | 0 | 0 |
| A Helm release | 4 (`containers_list`) | 0 | 0 |
| Images, an image, Settings, an app's Preview for Kubernetes | 4 (`containers_list`) | 0 | 0 |
| Sandboxes, and a sandbox's page with its Flight Recorder, Ports and Limits and Snapshots tabs | 8 (`sandboxes_list` 4, `containers_list` 4) | 0 | 0 |
| Deploy | 8 (`cloudnet_list` 4, `containers_list` 4) | 0 | 0 |
| Builds, Volumes, a volume (its Save Points and Backups tabs too), Networks, Ports, Devices, Storage, Security, Explore, Templates, Extensions, AI, Diagnostics, Settings' other groups | 4 (`containers_list`) | 0 | 0 |
| Engines | 4 (`containers_list`), plus 6 `overview_glance` for each running engine, counted apart: 12 with the demo's two | 0 | 0 |

A Kubernetes app and Apps read their apps once a minute while the demo's watch reports no change to the pods; [Kubernetes apps](#kubernetes-apps) has what each read costs in kubectl and how often a changing cluster is read. The Workloads tab reads CPU and memory every 15 seconds, as often as metrics-server does. Without a metrics API, `kube_metrics` drops to once a minute. The 15-second container list is the floor every page shares. Calls that list containers within 2 seconds of each other share one list in the backend, so Apps and Sandboxes run 4 lists a minute ([Container lists and startup](#container-lists-and-startup)).

With Podman as the engine (`src/test/perf/podmanPolling.dom.test.tsx`, the demo's Podman world):

| Page | Engine calls a minute, besides stats | Stats samples a minute | While hidden |
|---|---|---|---|
| Pods | 6 (`containers_list` 4, `podman_pods` 2) | 0 | 0 |
| Pods > Secrets | 4 (`containers_list`) | 0 | 0 |
| Pods > systemd Units | 6 (`containers_list` 4, `podman_quadlet_units` 2) | 0 | 0 |
| A pod, on each tab | 6 (`containers_list` 4, `podman_pod` 2) | 0 | 0 |
| A container | 4 (`containers_list`) | 0 | 0 |
| Ports | 5 (`containers_list` 4, `endpoints_inside` 1) | 0 | 0 |
| Devices | 4 (`containers_list`) | 0 | 0 |

The pod list refreshes every 30 s, and engine events for a pod or its containers refresh it at once. Secrets refresh after a change, not on a timer. `endpoints_inside` runs one `podman exec` per container, four at once at most, only for ports where Podman's forwarder answered with nothing behind it, and keeps each answer 55 s.

## Container lists and startup

The backend lists an engine's containers once for every caller that asks at the same time (`src-tauri/src/engine/shared.rs`). A caller that asks while a list runs gets that list, and a list answers callers for 2 seconds after it arrives. A command that changes the engine ends the reuse when its process exits, and so does each engine event. Reads such as `ps`, `inspect`, `logs`, `stats` and `compose ps` leave it, and the Docker API endpoint ends it for any request other than a GET or HEAD. `apps_list`, `devcontainers_list`, `sandboxes_list`, the k3d status and the Engines page's glance at the engine in use read through it. A caller that has to see a change it just made asks for a new list: the WSL session restarts in `engine/location.rs` and the proxy waiting for its container do.

Sharing a list only helps when the calls arrive together. The window reads the apps, dev containers and sandboxes as the containers poll starts (`src/lib/containersPoll.ts`), so one `ps` answers both; each keeps a timer of its own at twice its interval for when the containers poll stops. With the shared list and the old timers, the polling test counted 6 lists a minute on Apps and 8 on Sandboxes, since the timers drifted apart after the first engine event.

Coming back to the window reads nothing by itself. A page's main list reads again on focus once it's 30 seconds old (`MAIN_LIST` in `src/lib/queries.ts`), and the sidebar's counts never do.

A container that restarts, starts its health check or is being removed has the window read the containers list every 2 seconds for its first 30 seconds, then every 10 seconds until it settles. One not seen settling for 30 seconds starts over at 2 seconds.

At startup, `engines_bootstrap` answers as soon as the saved engine's own detection does, and the other engines join the engine list when theirs finish (`engines_found`). Until then the engine switcher says Quayside is still looking for them, and lists no engine as missing from the computer. Docker Engine in WSL is looked for in up to four distros at once, and the first distro in the list's order where it's ready is used (`engine::docker::in_order`).

| Measure | Budget | Before | Now |
|---|---|---|---|
| Container lists a minute on Apps | 4 | 7: `containers_list` 4, `apps_list` 2 and `devcontainers_list` 1, each running its own `ps` | 4 |
| Container lists a minute on Sandboxes | 4 | 8: `containers_list` 4 and `sandboxes_list` 4 | 4 |
| Engine calls when the window comes back to the front | 1 | 4 to 11, on every page | 0 on 71 of the polling test's 74 routes; 1 on Images, Volumes and Networks, whose lists have no poll and are over 30 seconds old by then |
| Container lists a minute with a container in a crash loop, after its first 30 seconds | 6 | 30 | 6 |
| First rows with a slow engine beside the saved one | Before the slow engine's detection ends | After the slowest engine's detection | When the saved engine's detection answers: after 1 second in the Rust test, where Docker's takes 20. In the `retro-engine-calls-first-rows` flow, rows show while Docker takes 15 seconds |
| Startup JavaScript | 900 KB | 906,182 bytes (885 KB) | 907,035 bytes (886 KB): `queries.ts` 394 bytes more (the settling cap and the focus option, with `main.tsx` 66 fewer), `engine.tsx` and `api.ts` 201 (the engine list's second step), `EngineSwitcher.tsx` 194 (the looking card), and 130 from the minifier's longer names elsewhere |

The list and focus counts are from the polling budget test, which counts container lists the way the backend shares them; an image event during its settling moves the containers poll off the other timers' beat. The crash loop is `src/test/settlingPoll.dom.test.tsx`, the startup order `commands::tests::startup_waits_only_for_the_engine_it_uses_and_lists_the_others_once_they_answer`, and the startup bytes `scripts/check-bundle.mjs`, with each module's share from `vite build --sourcemap`.

Background readers that listed or parsed more than they needed:

| Reader | Now |
|---|---|
| Sandbox flight recorder | Lists the engine's containers only when a saved sandbox runs as a container on it |
| Docker API endpoint | Starts its `docker system dial-stdio` connections once the first client connects rather than when it opens, keeps none ready while the engine rests, and starts them outside its pool's lock |
| `apps_list` | Keeps each parsed compose file while every file it read has the same modification time and size, and the Labs flags, the app's chosen profiles, the stacks Quayside records and a stack's branch are the same too. Apps are found in `spawn_blocking`. A file written in the last 2 seconds isn't kept |
| `security_reports` | Reads only each scan's totals, keeps them until the file's time or size changes, skips other engines' files by their names, and runs in `spawn_blocking` |

## Startup JavaScript

`scripts/check-bundle.mjs` adds up the page's module script and every file it imports statically: what loads before the window's first paint. The 0.12 retrospective found 885 KB of the 900 KB budget in use (W8 and W9), and its fixes took it to 838 KB, measured with `scripts/check-bundle.mjs` on the production build:

| Change | Startup bytes |
|---|---|
| The retrospective's other fixes, merged | 909,040 (888 KB) |
| `build.modulePreload` off, so the entry no longer lists each lazy chunk's files (`__vite__mapDeps`, mostly `App.tsx`'s pages) | 892,664 (872 KB) |
| The welcome page loads only when a launch shows it | 887,708 (867 KB) |
| Code only lazy pages call moves out of the modules startup imports | 857,666 (838 KB) |
| The command palette keeps what's typed before its commands load | 857,972 (838 KB) |

Rolldown puts a module the entry shares with a lazy chunk into the entry whole, so a helper only one page calls loads at startup when it sits beside code the first paint runs. `check-bundle.mjs` tree-shakes the entry again without its export list, and reports what drops out as the code only lazy pages use. Before the split that was 37.5 KB in 193 declarations, and now it's 10.9 KB in 68. 7.2 KB of what's left is in packages, 4.9 KB of it React Aria's autocomplete, whose module the search fields at startup share. Most of the 3.7 KB in Quayside's own modules shares state with code startup runs, such as the stats readers in `queries.ts`. CI's summary shows the figure under the startup size. To see which modules it comes from, build with a source map the build doesn't link to:

```powershell
pnpm exec vite build --sourcemap hidden
node scripts/check-bundle.mjs
```

A page's helper goes in a file of its own that the page imports, such as `src/lib/gpuDetails.ts` beside `gpus.ts` or `src/lib/detailQueries.ts` beside `queries.ts`.

Without the preload lists, a page fetches the chunks it shares with other pages once its own chunk arrives. They come from disk, and `usePreloadPages` in `App.tsx` loads every page once Quayside is idle, so moving between pages doesn't wait.

## The Ports page

The [Ports](../website/content/docs/ports.md) page builds its list from the container list every page shares, so it costs 4 engine calls a minute while it shows, all `containers_list`, and none while it's hidden, as the polling budget test counts. The rest of its work stays on this computer:

| Measure | Budget | Now |
|---|---|---|
| Checks | Once a minute while the page shows, and none while it's hidden or closed | `endpoints_probe` every 60 s, each answer kept 55 s for its address and the endpoints that hold it, so a port another container takes over is asked again (`probe::tests::nothing_listening_is_closed_and_answers_are_reused_until_asked_fresh`, `probe::tests::answers_are_kept_for_the_address_and_who_holds_it`) |
| One check | 1 s | A server that never answers is cut off at 1 s (`a_server_that_never_answers_is_slow_tcp`). nginx published on WSL Containers 3.1.0 answered in 10 ms and on Docker Desktop 29.10.2 in 11 ms, and a port with nothing behind it gave No reply in 20 ms and 59 ms (`endpoints::live`, on the test PC) |
| Checks at once | 8 | 8 at most: 12 ports that never answer finish in two rounds, under 3 s (`at_most_eight_are_asked_at_once`) |
| Programs holding ports | Once a minute while the page shows | One table read per address family on Windows; `lsof` or `ss` elsewhere, stopped after 5 s |
| Windows' reserved ranges | Read at most every 5 minutes | `netsh` for IPv4, IPv6 and the dynamic range side by side, each stopped after 5 s |
| Startup JavaScript | 900 KB, as for every page | 853 KB, about 1 KB more than without the page (its route, sidebar item and palette commands; `scripts/check-bundle.mjs`). The page (22 KB) and its module (6 KB) load when the page first opens |

## Creating a network

[Create a Network](../website/content/docs/networks.md#creating-a-network) reads what's in use once, when the dialog opens, so **Suggest a Free Subnet** answers from memory. Nothing polls while the dialog is open.

| Measure | Budget | Now |
|---|---|---|
| Reading what's in use | Once as the dialog opens, kept 5 s; Suggest reuses a read up to 60 s old | Two engine calls (`network ls`, then `network inspect` on every network at once; Podman's `network ls` alone has the subnets) beside one route table read: 359 to 852 ms on WSL Containers 3.1.0 and 458 to 1,088 ms on Docker Desktop 29.10.2 (`subnets::live`, on the test PC, depending on what else it ran), and 31.5 ms with rootless Podman on GitHub's Ubuntu runner (`live.yml`) |
| This computer's routes | One read, no process started on Windows | `GetIpForwardTable2` and `GetIfTable2`: 52 routes in 3.4 to 5.1 ms (`routes::tests::this_computer_has_routes`, run alone). `ip route` for IPv4 and IPv6 side by side on Linux, `netstat -rn` on macOS, each stopped after 5 s |
| Suggest a Free Subnet | Under a millisecond once the dialog has read what's in use | 0.010 to 0.024 ms on WSL Containers, Docker Desktop and Podman (`subnets::live`), and 85.7 µs among 2,000 subnets in use (`subnets/suggest_among_2000_used` below). The search skips past each run of used blocks instead of trying every `/24`, and a unit test holds the median under 5 ms in a debug build |
| Creating | One engine call | `network create` with the options as arguments; the next read starts fresh, so the new network counts as used |
| Startup JavaScript | 900 KB, as for every page | 854 KB, 262 bytes under main's (`scripts/check-bundle.mjs`): the dialog, its checks and the subnet math load with the Networks page, whose chunk grows from 14 KB to 41 KB |

## Save points and backups

[Save points and backups](../website/content/docs/volumes.md#save-points) work only when asked, or before Apply Changes, an image update or an agent recreates something; nothing polls. A volume's Save Points and Backups tabs read Quayside's own `savepoints.json` and the engine's volume list once when they open, and the polling budget test counts them with the rest of a volume's page. Backup schedules sleep until the next one is due, waking at least hourly to correct for a PC that slept. Backups stream: a helper's `tar` goes through zstd (level 3) and, when encrypted, age in 1 MiB chunks to the file or the registry, with at most 8 chunks in flight, so nothing is held whole in memory or on disk first.

Measured with `savepoints::live::a_gigabyte_save_point_is_quick` (1,000 files of 1 MB from `/dev/urandom`) in a debug build on a Windows 11 PC (build 26300):

| Measure | Budget | Docker Desktop 29.10.2 | WSL Containers 3.1.0 |
|---|---|---|---|
| Save point of 1 GB, from the call to the record | 20 s on an SSD | 6.0 s: 2.3 s to get ready (who uses it, its labels, the helper image), 1.3 s to measure, 2.4 s to copy | 5.5 s: 1.4 s, 1.8 s and 2.3 s |
| Restoring it in place | None | 5.7 s | 3.8 s |
| Backing up and reading back 300 kB, encrypted | None | 5.5 s | 3.7 s |
| Sending 300 kB to a registry on 127.0.0.1 | None | 5.4 s | 3.9 s |

While seven other builds kept the PC busy, the same save point took 8.2 to 28.3 s on Docker Desktop and 7.1 to 21.5 s on WSL Containers, so the live test holds the budget only with `QUAYSIDE_LIVE_BUDGETS=1` and prints its time otherwise. Finding the containers that use a volume reads every container once: one `ps` and one `inspect` of them all, whose cost grows with the number of containers on the engine (97 here).

## Remote engines

A [remote engine](../website/content/docs/engines.md#remote-engines) costs SSH round trips, so Quayside keeps its connections open and asks the host only for what the window shows. The budgets are held by the live tests (`engine::remote::live`) with `QUAYSIDE_LIVE_BUDGETS=1` and printed otherwise. The quiet-PC times are from the test PC with nothing else running; the busy ones are from the same PC with its CPU at 100% from parallel Rust builds.

| Measure | Budget | Now |
|---|---|---|
| Connection test, all six steps | 15 s | 1.4 to 2.3 s on a quiet PC; 15.0 s (Docker Engine 29.10.2) and 12.5 s (Podman 5.8.9) on a busy one, where each step took 1 to 7 s. On Windows each step signs in again, since Windows' OpenSSH can't share a connection (`ControlMaster`); on macOS and Linux the steps share one, kept for 2 minutes |
| Test to an unknown host key | 10 s | 1.1 and 3.8 s on the busy PC: the test stops at the second step |
| Connecting and the first list | 10 s | 0.6 to 0.9 s on a quiet PC; 1.3 and 1.7 s on a busy one |
| A kill seen on the event stream | 5 s | 0.4 s on a quiet PC; 3.1 and 3.6 s on a busy one. One event stream follows the engine in use, so lists change without polling |
| Echo round trip, the status bar's latency | Median under 150 ms, where the lamp turns Slow | 1 to 2 ms on a quiet PC; 15 and 28 ms on a busy one (median of 5, through Docker Desktop's port forwarding) |
| SSH sessions for list refreshes | Connections kept, not one sign-in per call | 10 refreshes used 1 `dial-stdio` session on the host. The pipe keeps up to 4 idle connections for 4 minutes (`forward::MAX_IDLE_CONNECTIONS`, `MAX_IDLE`) |
| Sign-ins on Containers, with Podman on another computer in use | At most 2 a minute | No new SSH session for a minute of 4 lists and 20 stats samples, the connection it had already made doing it all, where the same reads as commands over SSH took 24, and on Windows, whose OpenSSH can't share a connection, each of those is a sign-in. Podman's lists and stats are read in its own API (`/libpod`) over the endpoint's kept connections, and written as `podman … --format json` prints them, so the same readers take either; a host without Podman's socket is read over SSH, and its API tried again after 5 minutes. Counted from sshd's log on Podman 5.8.9 hosts, under Docker Engine and under Podman on GitHub's Ubuntu runner (`engine::remote::live`). Docker Engine in use is still 20 sessions for that minute: the docker CLI closes each stats sample's answer just before its end, and the endpoint lets that connection go |
| Latency readings | No polling | One SSH session runs `cat` on the host while the engine is in use; every 30 s Quayside times a line's echo and sends it to the window as `remote://latency`. A reading that takes over 10 s is dropped. A reading goes to a store only the lamps that show it read, so it redraws them and nothing that reads the engine (`remoteEngines.dom.test.tsx`) |
| Engines not in use | Read at most once a minute | `remote_engines_check` reads each one when the switcher or **Settings > Remote engines** opens, unless it was read in the last minute; **Check Again** and **Check Now** read them all. The engine in use isn't asked. The call answers at once with the states Quayside knows, and each engine's state follows as `remote://state` when its own check ends, so a host that doesn't answer holds only its own card, for up to its 20 s limit, where before every card waited for the slowest host. A card not read before says **Checking** until then (`remote-check-streams` flow) |
| Startup JavaScript | 900 KB, as for every page | 880 KB, 8 KB more than main's 872 KB (`scripts/check-bundle.mjs`): the switcher's cards, the status bar's chip and the Settings section. Add a Remote Engine, with its form checks and test report (20 KB), loads when it first opens. Streaming the check's states took 148 bytes off startup, 906,182 to 906,034: the check's code (1 KB) loads with the first check, and the calls only Add a Remote Engine and Settings make load with them |

## Every engine at once

The [Engines page](../website/content/docs/engines.md#every-engine-at-once) reads each running engine every 10 seconds while it shows, and nothing while it's hidden or closed. One read (`overview_glance`) is the container list and, while containers run, one `stats` sample; once a read has seen containers running, the next ones take both side by side, since `stats` samples CPU over about a second. The CPU and memory lines are drawn from those reads, so they cost no more calls. The remote engine in use counts its forwarded ports from the window's own copy of its forwards, which the backend's `remote-ports://changed` events keep current, so the count adds no read either. A search reads each running engine's images once and keeps them a minute.

| Measure | Budget | Now |
|---|---|---|
| Reads while the page shows | One per running engine every 10 s; none while hidden, and none from any other page | 6 a minute for each of the demo's two running engines, 0 while hidden and 0 on every other route (`polling.dom.test.tsx`, which counts them apart from the 16). The `overview-away` flow leaves the page, waits past the next read and sees none |
| One read | Median under 5 s, well inside the 10 s between reads | 2.0 s on Docker Desktop 29.10.2 and 2.0 s on WSL Containers 3.1.0, median of 9 (slowest 2.5 and 3.3 s), with the PC's CPU near 100% from other builds (`overview::live`). Taking the list and stats one after the other, the medians were 3.4 and 3.0 s |
| A remote engine's read | 25 s at most; for one not in use, at most a sign-in a minute | Each call is cut off at 25 s (`REMOTE_LIMIT`). A remote engine that isn't in use is read through its own API, over a connection of its own made with the first glance and let go a minute after the last: one SSH session for six glances, a minute's worth, at Docker Engine 29.10.2 and at Podman 5.8.9, where a `ps` and a `stats` over SSH every 10 s took 12 a minute, each a sign-in on Windows (`engine::remote::live`). Docker's CPU is measured from one glance to the next. Podman's service, started by its socket as hosts usually run it, lets a connection go after 10 s without a request, so a Podman glance's connection gets a ping once it has sat 5 s (`pings_keep_a_connection_the_engine_would_let_go`). Disk is still read over SSH, at most every 5 minutes |
| Disk | In the background, at most every 5 minutes | Measured after an engine's first read (`DISK_EVERY`): 150.7 GB on Docker Desktop from `system df`, and 7.0 GB of WSL Containers' session disks from the drive, each within 90 s (`overview::live`) |
| Engines not in use | Found again at most once a minute | `DETECTED_FOR`. Docker Engine in a WSL distro is asked only while `wsl --list --running` names its distro, since `wsl -d` would start it. A read of the running distros that found the distro stopped stands for 30 s and one that found it running for 5 s, under the 8 s WSL leaves an idle distro running, so a stopped Docker Engine costs 2 `wsl.exe` a minute where it cost 6, and a running one still 6. The engine in use keeps its distro running and isn't asked about it while it answers, where that cost 6 a minute; a read that fails asks then, to say the distro is stopped (`running_distros_are_read_again_before_a_stopped_one_could_be_started`, `docker_engine_in_a_stopped_distro_reads_as_stopped`) |
| Search | One image list per running engine, kept 60 s | `overview_images` when a search starts (`IMAGES_STALE`); stopped and resting engines aren't asked |
| Startup JavaScript | 900 KB, as for every page | 877 KB, 1 KB more than main's 876 KB (`scripts/check-bundle.mjs`): the route, its sidebar item, palette commands and the switcher's All Engines. The page (24 KB) loads when it first opens |

## A remote engine's ports

[Forwarding a remote engine's port](../website/content/docs/engines.md#forward-ports-to-this-computer) runs one `ssh` per port, started when the port is forwarded and kept while it is. The live tests (`engine::remote::live::*_forwards_*`) time it against an sshd container on this PC's Docker Desktop that runs the engine, with `tc netem` putting the host 50 ms away for the second row. Times are from the test PC with its CPU near 100% from parallel Rust builds; the Docker host's sshd is OpenSSH 10.6 on Alpine, the Podman host's is Fedora's.

| Measure | Budget | Now |
|---|---|---|
| Forwarding a port | Listening within 2 s on a host 50 ms away | ssh listens after 277 ms (Docker host) and 656 ms (Podman host) here; Forward to This Computer answers after 575 ms and 1.04 s, once a first connection through the forward shows whether the host refuses it. With the host 52 and 53 ms away: 887 ms and 1.58 s. A later run with every core busy (the echo at 17 ms, the host 115 ms away) took 2.3 s to listen here and 6.3 s at that distance, almost all of it ssh starting and signing in |
| Added to a request through a forward | Under 1 ms over the SSH round trip, at the median | Docker host: 2,503 µs a request against a 2,270 µs echo, 233 µs added (median of 21 each). Podman host: 16.1 ms against a 19.1 ms echo, nothing added |
| Windows' OpenSSH without a session | | 31.6 ms an exchange through `ssh -N -L` with OpenSSH for Windows 9.5, against 1.3 ms with a `cat` session open beside the forward: without a session, the client never sets `TCP_NODELAY`, so each small packet waits for the last one's ACK. Every forward runs `cat` on the host for this, and falls back to `-N` when the account can't run commands |
| With no forwards | No process, no timer, no SSH connection | Nothing runs. The task that follows container events to drop a stopped container's forwards runs only while there are forwards or apps kept forwarded, and the window reads `remote_ports` once when a remote engine comes into use; changes arrive as `remote-ports://changed`, so nothing polls |
| Startup JavaScript | Unchanged; the controls load with the pages that show ports | 887 bytes more than main's 892,064 (`scripts/check-bundle.mjs`): the forwarded-port lookup the Containers list's port links read, the import of the listener that loads only while a remote engine is in use, and the engine plate's label. The Ports page's remote rows, a container's and an app's forwards, and Local domains' waiting names load with their pages |

## Image update checks

A check asks each tagged image's registry which digest its tag names now (`src-tauri/src/layers/updates`), at most four registry requests at a time and 30 seconds per tag, and streams results to the window in 100 ms batches. Answers stand for six hours, and a digest's date and platforms are read once. The engine is asked once for its images and once, batched, to inspect those it hasn't described before.

| Measure | Budget | Now |
|---|---|---|
| 100 tags checked, every one with an update (the slowest case: each also asks Docker Hub when it was pushed) | 20 s on broadband | 5.7 to 6.1 s on WSL Containers 3.1.0.0 and 6.4 to 13.1 s on Docker Desktop's engine 29.10.2 over three runs each of `live_hundred_tags_within_the_budget` on a Windows 11 PC; the same test passes on rootless Podman 6.2.1 on GitHub's Ubuntu runner (`live.yml`) |
| Calls while automatic checks are off and no page asks | 0 | 0. The schedule's code doesn't load while the setting is off (`App.tsx`), and `src/test/imageUpdates.dom.test.tsx` holds it to no calls over 20 minutes; reading the last results (`image_updates`) reads Quayside's own file |
| A preview | Manifests, configs and SBOMs only | The layers are never downloaded; the Grype comparison of both SBOMs runs once per update and is kept for the session |
| Automatic checks, when on | One check a day or a week | The schedule reads when the last check ran every 15 minutes, from that file, and checks while the window is idle |

## Marketplace pull counts

The Marketplace shows the catalog as soon as Docker Hub's search answers, and exact [pull counts](../website/content/docs/extensions.md#pull-counts) fill in after it (`src-tauri/src/extensions/pulls.rs`). Quayside asks Docker Hub's repository API only for the counts it hasn't read in the last day, four at a time, and sends them to the window in 100 ms batches. Nothing polls: the read runs once when the Marketplace opens, and cards don't move as counts arrive. Measured on the Windows 11 test PC against Docker Hub's 118 extensions, in the debug build the tests run, while other sessions' Rust builds kept the CPU busy:

| Measure | Budget | Now |
|---|---|---|
| First paint | Doesn't wait for exact counts | The cards render with the catalog's figures while the read runs (`src/test/marketplacePulls.dom.test.tsx`, the `marketplace-exact-pulls` flow) |
| Requests at once | A few | 4 (`extensions::pulls::tests::at_most_a_few_requests_run_at_once`) |
| A first visit's read | In the background | 4.4 s for all 118 counts, the first batch after 230 ms, in 32 batches |
| Docker Hub's rate limit | Leave room for Explore | A first visit takes 118 of the 180 requests Docker Hub allows an address in a minute. The read stops while 30 or fewer are left, and after a 429 it waits the time Docker Hub gives, at most 15 minutes (`extensions::pulls::tests::while_docker_hub_limits_requests_nothing_is_asked`) |
| Opening the Marketplace again within a day | No requests | None: all 118 counts answered from `extension-pulls.json` in 1.1 ms (`extensions::pulls::tests::a_second_read_answers_from_the_first_and_asks_docker_hub_nothing`) |
| Docker Hub unreachable | Gives up quickly | After 8 failures in a row (`extensions::pulls::tests::an_unreachable_docker_hub_is_given_up_on_quickly`) |
| Engine calls | Unchanged | None: the read never reaches an engine |
| Startup JavaScript | 900 KB | Unchanged at 899,925 bytes, 879 KB, before and after (`scripts/check-bundle.mjs`): the Marketplace, `src/lib/marketplacePulls.ts` included, loads with the Extensions page |

## Bake, builders and BuildKit history

[Bake](../website/content/docs/builds.md#bake) reads a definition when its page opens and on **Read Again**, and nothing on the Builds or Bake page polls: the Builders section reads `buildx ls` once (kept 30 s), BuildKit history reads `history ls` once (kept 30 s, with what `history --help` offers kept 10 minutes), and a run streams. Measured in a release build on a Windows 11 PC while other builds and the accessibility audit ran, and against Docker Desktop 29.10.2 (Buildx 0.39.0) in a debug build:

| Measure | Budget | Now |
|---|---|---|
| Reading a definition | One round of `bake --list`, `--list type=variables` and `--print` side by side, then one `--print` of the named targets | 2.6 to 4.1 s cold on Docker Desktop for three targets over two runs, most of it Buildx starting (`buildkit::live::bake_runs_each_target`). Parsing a 50-target `--print` takes 378 µs (`bake/read_print_50_targets` below) |
| Following a run | Faster than BuildKit prints; progress to the window at most every 120 ms | 49 ms for 101,060 lines of 20 targets running side by side (`bake/route_100k_lines`), 2.06 million lines a second. A three-target run on Docker Desktop took 8.9 s and sent 12 reports, and 21.1 s with 11 reports while other sessions built on the same engine |
| Making a builder | None | 9.1 to 18.5 s for a `docker-container` builder with its BuildKit image already pulled, over two runs (`builders_are_made_used_and_removed`) |
| Idle engine calls | Unchanged: 4 a minute on Builds, none from Bake, the builders or BuildKit history | `src/test/perf/bake.polling.dom.test.tsx` holds the Builds page and the Bake page's three tabs on Docker Engine to the budget, with none of their own commands after they open |
| Startup JavaScript | 900 KB | 882 KB, 1 KB more than main's 881 KB (`scripts/check-bundle.mjs`). The Bake page and its graph load with the route, Create a Builder when it opens, and the Build dialog's Advanced section with the dialog |

## WSL disks and memory

[WSL disks and memory](../website/content/docs/storage.md#wsl-disks) measure only on the Storage page: when it opens and on **Refresh**, never on a timer, and not when the window comes back (`refetchOnWindowFocus` is off for them). The polling budget test (`src/test/perf/polling.dom.test.tsx`) fails if any other route asks for `wsl_breakdown`, or Storage asks more than twice as it opens. Insights read Storage's last look, within half an hour, and Settings > WSL memory reads `.wslconfig` alone.

The breakdown is two looks asked at once. The look from outside reads WSL's registry entries, each disk file's size (`GetCompressedFileSizeW`) and the VMs' memory (`NtQuerySystemInformation`), starting no process, so the page has sizes on the drive at once. The look inside asks WSL which distros run, then runs one `sh` in each running distro and WSL Containers' session side by side (`df`, `/proc/meminfo`, the cgroup's `memory.current`), each given up after 8 s. Measured with `wsldoctor::live::breakdown_reads_a_throwaway_distro_within_its_budget`, on a throwaway Alpine distro beside docker-desktop and quayside-k3s, in a debug build on the Windows 11 test PC while other sessions' Rust builds kept its CPU at 85 to 97%:

| Measure | Budget | Now |
|---|---|---|
| The look from outside: 5 disks, 2 VMs | 2 s | 29 ms, and 157 ms with the CPU at 97% |
| The look inside the running distros | 2 s | 4.4 s and 7.1 s on the busy PC. `wsl --list --running` alone took 220 to 420 ms from a shell then, and each look inside 1.7 to 2.8 s. The live test holds 2 s only with `QUAYSIDE_LIVE_BUDGETS=1` and prints its time otherwise; it hasn't run on a quiet PC |
| Compacting a data disk that 128 MB were written to and deleted from (2 GiB limit), with the administrator step left out | None | 23 s and 52 s on the busy PC |

## Portability

The [Portability tab](../website/content/docs/app-details.md#portability), the chips under an app's header, Move's verdicts and the question before switching engines all check an app's compose file in memory. None of them calls an engine, and nothing polls: a check runs when an app's page first shows, when its compose file changes, and when Move or the engine switcher needs one, and a report is reused for 30 seconds. Move's verdicts on containers read the `inspect` its plan already made, so Move makes the same engine calls as before. `quayside check` with a compose file runs the same check in its own process, so Quayside needn't be running. Measured in a release build on a Windows 11 PC while other builds kept its CPU busy:

| Measure | Budget | Now |
|---|---|---|
| Checking a 200-service compose file against all four engines | None | 0.74 ms (0.73 to 0.77 ms over three runs with the CPU at 100%) since 0.13.1, from 2.03 to 2.29 ms in 0.13.0, from the `portability/check_200_services` bench. Findings hold their services as places in the check's list of names, not copies of them, their words stop at the six sentences and eight names a finding shows, and what doesn't depend on a column is made once a check: the uses, each fact's sentences about its services, and findings that name neither the engine nor its host. 0.13.0 took 2.29 ms (2.14 to 2.44 ms) in a run where the compose bench took 30.3 ms, twice its baseline, and 1.20 ms on CI's Linux runner. The first version took 16.7 ms: it parsed the file a second time to find Windows paths as the file writes them, which now happens only when the text holds one, and it looked services up in lists rather than sets |
| Idle engine calls | Unchanged | None more on any page: `app_portability` reads only the compose file, and nothing calls it on a timer |
| Startup JavaScript | 900 KB | 888 KB, 2,443 bytes more than main's 885 KB: the question before switching engines, which the engine switcher and the command palette need at startup (`scripts/check-bundle.mjs`). The tab, the chips and Move's verdicts (15 KB) load with the app and Move pages |

### Remote engines and single containers

A remote engine's column ([the spec](specs/portability-remote.md)) comes from what its last connection test read of its host: one `docker info` or `podman info` in the test's Version step, kept with the engine in `remote-engines.json`. So a check with remote columns opens no SSH connection and asks no engine anything. A container's Portability tab loads with the tab and inspects the container once when it opens; nothing polls. **Check Images** asks registries only when you select it: up to 64 images, four at a time, 20 seconds each, and it keeps what it read in memory for an hour, 512 images at most. Before a move over SSH, Move counts the volumes it will send on the engine they leave, with one short `du` container a volume, two at a time, once when the confirmation opens. Measured in a release build on the same busy PC:

| Measure | Budget | Now |
|---|---|---|
| Checking the 200-service file with two remote engines' columns too | Within 10% of the same check without them ([the spec](specs/portability-remote.md)) | Over it, by less: 0.92 ms against 0.74 ms without them in the middle of three runs of the `portability/check_200_services_with_2_remote_engines` and `portability/check_200_services` benches with the CPU at 100%, 26% more (21 to 37% over the three). 0.13.0 took 3.27 ms against 2.03 ms, 61% more. Published ports with an address read the same on every remote engine, so they're found once for both. What's left is each remote engine's own work for 201 services: on the host with the other processor, a use and an image name for each service's image, and the findings that name the host. Profiling that is the next step |
| Reading a remote engine's host | One `info` call a connection test | One, in the Version step. A whole connection test, sign-in included, took 26.5 s to a Docker Engine host and 42.5 s to a Podman one that had just started in a container on the busy PC (`engine::remote::live`) |
| A container's Portability tab | No calls until it opens | One `inspect` when it opens, and none on a timer: the polling budget test holds `/containers/shop-api-1?tab=portability` to that. Its code is 1.4 KB, and the Portability chunk it shares with the app page grew 3.6 KB to 19 KB |
| Startup JavaScript | 900 KB | 508 bytes more than main's 908,888 bytes, 909,396 in all: the question before switching to a remote engine. Move grew 2.9 KB to 14.7 KB with remote engines and its Over SSH list |

## Resource saver

[Resource saver](../website/content/docs/engines.md#resource-saver) does nothing while its Labs flag is off: the Docker API proxy reads one flag per request, and nothing else runs. While it's on, it asks the engine nothing on a timer. Engine events, Docker API requests, actions in the window, agents and the command line move one idle clock in memory, and one task sleeps until the clock's deadline. Measured on the Windows 11 test PC while other builds ran on it:

| Measure | Budget | Now |
|---|---|---|
| Waking Docker Engine in a WSL distro | Under 5 s | 4.45, 4.56 and 4.81 s, median 4.56 s (`saver::live::own_distro_rests_and_wakes`): Docker Engine 29.10.2 in an Alpine 3.25 distro made for the test, woken by `docker ps` through Quayside's endpoint once the distro had stopped. dockerd took 2.85 s of it to start there, a second of that setting up its firewall without `nft`; booting the distro took about 0.5 s and listing its containers 0.6 s. Booting, starting Docker Engine and listing in one `wsl.exe` call, instead of three, brought it down from 5.5 to 6.1 s. A wake started while WSL was still taking the distro down took 8.5 s |
| Waking a Podman machine or Apple's services | Under 15 s | Not measured: the test PC has no Podman, and GitHub's macOS runners can't run Apple's VMs. Diagnostics flags a wake over its budget |
| Memory a rest gave back | | 150 MB for that distro with no containers: what its processes held just before it stopped (`/proc/*/statm`) |
| Idle engine calls | Unchanged | None more on any page: the polling budget test runs with the flag on. While the engine rests, `src/test/perf/resting.dom.test.tsx` opens every page that test does, sits on each for 30 s and none reaches the engine |
| The idle clock | Under 1 µs an event | 82 ns an event with its request: 822 µs (799 to 850 µs) for 10,000, from the `saver/track_10k_events_and_requests` bench, and 397 µs on CI's Linux runner |
| Startup JavaScript | 900 KB, as for every page | 893 KB, 7 KB more than main's 886 KB (`scripts/check-bundle.mjs`): the gate every call passes and the banner. Its Settings section loads with Settings |

## Energy estimates

[Energy estimates](../website/content/docs/container-details.md#energy) read this computer's own counters, never the engine, and only while the `energy` flag is on; with it off, the background task waits for the flag and reads nothing. The containers that run come from the list every page already reads and from the event stream. Measured on the Windows 11 test PC (16 CPUs, about 570 processes) in a debug build while other sessions' Rust builds kept its CPU at around 90%:

| Measure | Budget | Now |
|---|---|---|
| Engine calls | Unchanged | None more on any page. The polling budget test runs every route with `energy` on and holds each to the counts in [Polling, page by page](#polling-page-by-page) |
| Energy samples | Every 10 s, only on battery or while a Stats tab shows | 6 `energy_sample` calls a minute on a container's Stats tab, none on any other route, none while hidden, and no reads of `energy_status` beyond the first (the polling budget test). On battery the backend samples every 10 s on its own and tells the window only when what it would show changes |
| One sample: every process's CPU time, the computer's and the battery's | Under 100 ms | 19 to 22 ms at best and 21 to 28 ms at the median of 11, over three runs of `energy::probe::tests::a_look_takes_well_under_a_tenth_of_a_second` with the CPU at 94%. The test holds the best of 11 to the budget on every OS in CI, since on a busy computer the slower looks wait for a CPU. 20 to 22 ms in `energy::live` beside a busy container on Docker Desktop 29.10.2 and WSL Containers 3.1.0. A first sample takes two looks a second apart |
| The power check: battery or mains | Every 30 s while the flag is on | 12 to 14 µs at best of 11, in the same test |
| Memory | An hour of samples | 360 samples per engine and 120 calibration readings, freed when the flag goes off |
| Startup JavaScript | 900 KB | 893 KB, 321 bytes more than main's (`scripts/check-bundle.mjs`). The Stats charts (2 KB), the status bar note (3.5 KB) and the helpers they share (2.5 KB) load only while the flag is on |

`e2e/perf.mjs --features energy` wasn't run: the test PC runs an installed Quayside, which a second build hands itself to. CI's smoke test runs the release build on every page with every Labs flag on.

## USB devices

[USB devices](../website/content/docs/usb-devices.md) read nothing while the `usb-devices` flag is off. While it's on, usbipd-win (or `/sys` on Linux) is read only on the Devices page, and where the engine's containers run only when what's attached changes. Measured on the Windows 11 test PC, which has no usbipd-win, in a debug build:

| Measure | Budget | Now |
|---|---|---|
| Reading usbipd-win | Only while the Devices page shows, every 30 s, and at once when a device is plugged in or removed | 2 `usb_devices` calls a minute on the Devices page, where there were 20, one every 3 s; none on any other page or while hidden (the polling budget test, which runs every route with the flag on). A device plugged in or removed reads at once: Windows calls back through `CM_Register_Notification` for USB devices' interface class, and on Linux a node appears or goes under `/dev/bus/usb`, so nothing polls for it; the window hears `usb://changed` once a burst of callbacks settles for 300 ms (`devices-read-on-change` flow, `usb::changes::tests`). usbipd-win isn't an engine, so these aren't engine calls; the page's foot shows how long each read took |
| Engine calls on the Devices page | 16 a minute | 4, all `containers_list`, on WSL Containers and on Podman (both polling budget tests). Where the containers run (`usb_engine`) and which containers have devices (`containers_devices`) are read as the page opens, and again only when the attached devices or the running containers change. A container's devices are read from `inspect` once, since they can't change without making a new container |
| Looking inside WSL for an attached device's paths | Once for each change, never in a stopped distro | 169 ms to list the running distros and 1.7 s for the probe in docker-desktop, one `wsl.exe` call (`usb::live::usb_attached_devices_show_up_in_wsl`). With nothing attached, WSL has no USB bus, so Quayside doesn't look |
| Startup JavaScript | 900 KB | 859 KB, 464 bytes more than main's (`scripts/check-bundle.mjs`): the route and the sidebar item. The Devices page (19 KB) and the helpers it shares with the Run dialog (3 KB) load when first needed |

Resting is held off while a device is attached: a WSL distro or Podman machine with a device attached doesn't rest, since stopping it would detach the device, and Resource saver's reason says so.

## Dev containers

[Dev containers](../website/content/docs/dev-containers.md) add one engine call a minute to the Apps page and to a dev container's page: `devcontainers_list` lists the engine's containers and reads each dev container's devcontainer.json, on a blocking thread. Nothing else polls, nothing runs while the window is hidden, and the Dev Container CLI runs only for Rebuild.

| Measure | Budget | Now |
|---|---|---|
| Engine calls on the Apps page | 16 a minute | 13, one of them `devcontainers_list` (the polling budget test) |
| Engine calls on a dev container's page | 16 a minute | 5: `containers_list` 4 and `devcontainers_list` 1 |
| Reading one devcontainer.json | Under 1 ms | 32.5 µs for 2.5 KB with comments, trailing commas and 12 features (`devcontainers/read_one_config` below) |
| The list with 25 dev containers among 300 containers | Under 50 ms | 29.7 ms (26.3 to 33.4 ms) besides the container list call: each devcontainer.json opened and read, and its folder's git repository looked for (`devcontainers/list_25_among_300_containers`). CI's Linux runner took 967 µs; on Windows, opening the files costs most of the time |
| A devcontainer.json | 1 MB | A larger file isn't read, and its page says why |
| Rebuild's steps and output | Batches every 100 ms | The CLI's JSON log is read as it comes and sent in 100 ms batches; a line is cut at 2,000 characters, and the page keeps the last 400 |
| Rebuild of `samples/devcontainers/hello` | None | Docker Desktop 29.10.2: built in 71.6 s, rebuilt in 103.2 s. WSL Containers 3.1.0 through Quayside's Docker API, with other builds running: 297.1 s and 316.5 s (`devcontainers::live`, with `npx` starting the CLI each time) |
| Startup JavaScript | 900 KB | 893 KB, about half a kilobyte more than main's (`scripts/check-bundle.mjs`): the page's route. The page (26 KB) and the parts it shares with the Apps list and Settings (12 KB) load when first needed |

## Registries, reporting and offline bundles

The [registry allowlist](../website/content/docs/managed-settings.md#allowed-registries) is parsed when the policy is read and kept in memory, so each pull, push, run, build, Compose up and Docker API request pays one check against it, and none when the policy sets no list. [Organization reporting](../website/content/docs/managed-settings.md#organization-reporting) sleeps until a report is due: the first goes 2 minutes after Quayside starts, the next after the policy's interval (60 minutes when it doesn't say), and one that failed tries again within 15 minutes. With its Labs flag off, or no collector in the policy, the task waits for a change and makes no calls. A report asks the engine in use for its containers, images and volumes once each, finds the engines as Diagnostics does, and reads the totals of the saved scans in one pass, skipping their findings. It's written straight to OTLP JSON text, which is what goes to the collector and what Settings > Organization keeps, ten reports at most.

| Measure | Budget | Now |
|---|---|---|
| A registry check | 2 µs in a release build | 575 to 684 ns in a release build, the median of five runs of 20,000 checks (`org::allow::tests::checking_a_reference_takes_a_few_microseconds_at_most`); 1 to 6 µs in a debug build, depending on load |
| A report of 500 scanned images, 1,056 KB of JSON | 20 ms in a release build | 7.4 ms in a release build while other builds kept the CPU at 100% (`org::report::tests::a_report_of_five_hundred_images_builds_quickly`). Built as a tree of `serde_json` values first, the same report took 166 ms |
| Idle engine calls | Unchanged | Settings > Organization, Explore and the Pull and Run dialogs read `org_status` when they open, kept for a minute, and again on `org-report`, `features-changed` and `policy-changed`. It reads Quayside's own files, not the engine; the polling budget test covers Settings and Explore |
| Installing an offline bundle | Every checksum checked before anything is written | Each file streams through SHA-256 in 1 MiB pieces on a blocking thread, with progress for each, and nothing is written until all of them match (`org::bundle::tests::a_changed_byte_installs_nothing`) |

## Sandboxes

A sandbox's [flight recorder](../website/content/docs/sandboxes.md#flight-recorder) follows it only while it runs. For each running sandbox, Quayside follows its egress gateway's log and handles what it reads in 250 ms batches, watches its writable folders through the OS's change notifications, and reads its CPU, memory, processes and network every 15 seconds. The log and the readings come through the engine's own Docker API, on two connections the recording keeps (`sandbox/recorder/api.rs`). Quayside opens the pipe or socket that Docker Desktop, Docker Engine on Linux and Podman serve, so recording starts no process there, apart from one `podman info` that finds Podman's socket for the first recording after Quayside starts. WSL Containers, Docker Engine in a WSL distro and a remote engine take one `dial-stdio` process for each connection, for as long as it's kept. While no sandbox runs, the recorder reads nothing.

| Measure | Budget | Now |
|---|---|---|
| Following a busy sandbox, every process the recorder starts included | Under 2% of one core | `sandbox::live::recorder_cpu` follows a sandbox for a minute while four loops make requests through its gateway as fast as they can, half of them refused, and change files in its project folder. In a release build on the test PC, while other sessions' builds kept its CPU at 100%, Docker Desktop 29.10.2 took 0.73% for 1,094 requests (18 a second) and 0.31% for 754, all of it in Quayside's own process. Before, with `docker logs --follow` and a `docker stats` for every sample, it took 2.00% for 152 requests, 2.21% for 256 and 2.80% for 822, 1.85 to 2.05% of it in those commands. WSL Containers 3.1.0 can't run a sandbox, so the test runs its busy one on WSL Containers' own runtime: 1.20% for 1,076 requests, 1.61% for 1,359 and 1.82% for 1,243, about half of it in its two `wslc` processes, where its commands took 2.36% for 1,232 and 2.76% for 1,194. On GitHub's Ubuntu runner, in the debug build the live suite runs, Docker Engine 28.0.4 with gVisor took 2.41% for 2,548 requests and 2.56% for 3,928, all of it in Quayside's own process, where before it took 2.67% for 3,599, 0.51% of it in its commands. Rootless Podman 6.2.1 took 1.71% for 3,467 with its socket already found, and 2.80% for 2,546 when the minute included the `podman info` that finds it, which took 1.24%; before, it took 2.32% for 5,226, 0.86% of it in its commands. The test holds the budget only with `QUAYSIDE_LIVE_BUDGETS=1` |
| Processes the recorder starts while a sandbox runs | None on Docker Desktop and Podman, one for each connection on WSL Containers, none for a sample | Counted by the job `recorder_cpu` runs in: none on Docker Desktop, and 4 on WSL Containers for the whole minute, its two `wslc system session run docker system dial-stdio` processes and the console host Windows starts for each. On Linux, where the test can't count them, the processes Quayside started took no CPU in the minute on Docker Engine, or on Podman once its socket was found. Before, the log was a `logs --follow` and every sample a `stats` process |
| Reading the sandbox's use | The cheaper of a one-shot request for each sample and one streamed read for each, with the documents in between dropped | One-shot. Over two minutes of 8 readings, after a first one, Quayside took 56 and 58 million CPU cycles one-shot and 84 and 92 million streamed on Docker Desktop's pipe; through WSL Containers, whose `wslc` process counts too, 76 million both times one-shot and 134 and 136 million streamed. At this PC's 2 GHz that's 28 to 38 ms of CPU one-shot and 42 to 68 ms streamed. A stream also has Docker read the container every second, where one-shot reads it once a sample. Counted in cycles (`QueryProcessCycleTime`), since Windows charges process time a 15.6 ms clock tick at a time |
| Handling the access log | 250 ms batches | 12.2 ms for 10,000 lines in a release build, about 1.2 µs a line (`sandbox_recorder/handle_10k_access_lines` below), so a batch at 60 requests a second takes about 20 µs |
| Taking 10,000 frames of the gateway's log apart | Under the time `handle_10k_access_lines` takes for the same lines | 943 µs on Windows against 12.4 ms for handling them in the same run, and 597 µs against 4.97 ms and 720 µs against 6.38 ms in two runs on CI's Linux runner (`sandbox_recorder/demux_10k_frames` below) |
| Idle engine calls | Unchanged | The Sandboxes page and a sandbox's page read `sandboxes_list` and the container list, 8 a minute while they show and none while hidden, as the polling budget test counts. The flight record comes from Quayside's own file and its events, so its tab adds no engine calls |
| Startup JavaScript | 900 KB | 860 KB (`scripts/check-bundle.mjs`), under a kilobyte more than main's: the routes and the lazy listener in `App.tsx`. A sandbox's page, its flight recorder and the listener for host requests load when they're first needed |

## microVM sandboxes

[microVM sandboxes](../website/content/docs/sandboxes.md#microvms-on-windows) run no engine command. Measured with `sandbox::microvm::live` on a Windows 11 laptop (build 26300, AMD Ryzen AI 7 PRO 350, 8 cores and 16 threads, 56 GB) in the release build, which is what Quayside ships; 0.12.0's numbers came from the debug build. Other sessions' builds share this PC, so each number says how busy its CPU was. An A/B boots its variants in turn, round after round, so a change in that load falls on each alike.

| Measure | Budget | Now |
|---|---|---|
| Cold boot, from starting OpenVMM to the guest agent answering | Under 1 s | Met. A median of 422 ms (383 to 443 ms over 9 boots) with the CPU 42% busy, and 459 ms from **Start** to running, with the proxy, the multiplexer and the ports (`idle_microvms_boot_fast_and_take_little_of_this_computer`). The 1.20 s median 0.12.0 recorded came from the debug build: its release build booted in 470 ms (466 to 480 ms) with the CPU 16% busy, before the change that follows. NVX's initramfs is 8.9 MB of gzip that the kernel unpacks into 20 MB before it runs `/init`, at 165 ms. Sandboxes boot a copy with only what their boot runs, 4.8 MB and not compressed, and the kernel runs `/init` at 60 to 70 ms. In an A/B of 7 boots each with the CPU 48% busy, the copy took the median from 514 to 406 ms, and the same copy gzipped took 534 ms. Adding `loglevel=0 rcupdate.rcu_expedited=1 cryptomgr.notests` to the kernel's command line moved it by 10 ms either way, as [NVX's own benchmarks](https://github.com/microsoft/nvx/blob/e5d6ef54c000fa886be9e696bc1ded9e38bea1f7/doc/benchmarks.md#cold-start) find too. More memory boots slower: 378 ms with 1 GB, 406 ms with 2 GB and 458 ms with 4 GB. Since 0.13.1 a start also copies the 633 KB multiplexer into the VM after the guest agent answers, outside the boot's time. The runs that measured it had the CPU at 100%, where a start's work besides the boot (its disk, proxy and multiplexer) took 99 ms at best and a median of 1.1 to 1.8 s, so the copy's own cost still needs a quieter PC |
| First start, making its disk | None | 1.2 s with the CPU 45% busy, and 6.0 s at 100%: a helper VM runs `mke2fs` on a sparse file. 0.12.0's debug build took 3.5 to 4.1 s |
| Checking the runtime, at a session's first start | None | 81 ms with the CPU 45% busy, and 150 ms at 100%: the SHA-256 of the kernel, both initramfs files and the Ubuntu image, 96 MB, and OpenVMM's PE digest. The first check of a runtime 0.12.0 installed also makes the sandbox initramfs, which takes about 50 ms more: 131 ms in all at 45%, 285 ms at 100% |
| Host memory per idle sandbox | Under 90 MB with a plain sandbox's 1 GB, under 110 MB with 2 GB and under 160 MB with an agent's 4 GB, restated from 60 MB | Met as restated: 81 to 83 MB with 1 GB, 97 MB with 2 GB and 149 MB with 4 GB, in the debug build with the CPU at 100% (what a VM holds doesn't depend on Quayside's build). On the same PC that day, 0.13.0 held 101 to 103 MB with 2 GB, then a plain sandbox's default, and 151 MB with 4 GB; it held 100 to 112 MB and 149 to 156 MB when it shipped, and 0.12.0 121 to 127 MB and 235 MB. The 1 GB default takes about 20 MB off a plain sandbox. The multiplexer takes about 5 MB off what Linux uses at any size: 27 to 29 MB in an idle 2 GB VM, against 32 to 35 MB with 0.13.0's Perl script, which kept 2.7 MB of heap and more of the image in memory. Ubuntu's own `cat` and `chmod` are uutils' multicall program, and copying the multiplexer in with them kept 11 MB more of the image than Perl did, so the copy runs Ubuntu's static busybox. Of a 2 GB VM's working set, 80 to 87 MB is the guest's RAM, 13 MB OpenVMM's program files, which every microVM shares, and 4 MB OpenVMM's own memory, the private working set that Task Manager shows for the process and the flight recorder samples. Linux touches 16 MB of RAM for each GB it's given, the 64 bytes it keeps for every 4 KB page. On top of that come its 13.6 MB kernel, the initramfs, which stays in memory, the multiplexer's 633 KB copy in `/dev/shm`, and what it reads of Ubuntu, about 5 MB. The sandbox initramfs took 14 MB off. A VM of more than 3 GB has RAM past the 4 GB address, since OpenVMM puts what's above 3 GB past its 1 GB MMIO hole, and Linux then zeroed a 64 MB bounce buffer that the VM's virtio devices never use: `swiotlb=128` on the kernel's command line took an idle 4 GB VM from 213 to 153 MB, and one with 8 GB idles at 225 MB. A cold boot can't reach 60 MB with NVX's kernel, which has no balloon or free page reporting to give memory back and keeps 32 MB of records for a 2 GB VM's pages alone. [NVX's own benchmarks](https://github.com/microsoft/nvx/blob/e5d6ef54c000fa886be9e696bc1ded9e38bea1f7/data/windows-whp-virtual-machine-microvm-v3-1vcpu.csv) on a Windows VM measure a peak of 78 MiB and 465 ms to boot its 128 MiB Alpine guest, and 21.5 MiB and 138 ms to restore one from a snapshot. Restoring each sandbox from a snapshot of a booted VM, rather than booting it, is the next step toward 60 MB. The test holds the budgets only with `QUAYSIDE_LIVE_BUDGETS=1` |
| Idle CPU | None | 0 to 1.6% of one core per idle VM's process with the CPU 45% busy, 1.2 to 2.2% at 100%, and 0.10 to 0.21% in Quayside for three of them: each VM's driver waits on its console 40 ms at a time once it has been quiet for a second |
| Stop | None | 74 ms with the CPU 45% busy, and 545 ms at 100% |
| Following a busy microVM with the flight recorder | Under 2% of one core | 0.34%. `recording_a_busy_microvm_costs_little` puts `recorder_cpu`'s load on a microVM, four loops making requests as fast as they can, half refused, and changing files in a writable folder, and runs the recording on a thread of its own. In the release build, with other sessions' builds keeping the PC's CPU at 100%, 2,835 requests (47 a second) and 828 file changes in 60 s took 0.34% of one core, 72 µs a request, and Quayside's whole process used 9.2%, most of it the proxy making a TLS connection to each server. The debug build took 0.55% for 1,880 requests (31 a second) and 755 file changes, 175 µs a request, and 1.54% for 3,300 requests at 100% CPU. It starts no process and opens no connection to an engine: the proxy hands it each request inside Quayside. The test holds the budget only with `QUAYSIDE_LIVE_BUDGETS=1` |
| Downloading the runtime | None | 68.6 MB of the 152 MB zip, by range requests, in 4.8 to 10 s |
| Idle engine calls | Unchanged | None. The Sandboxes page reads the microVM setup when it opens and after each change, never on a timer, and the polling budget test passes |
| Startup JavaScript | 900 KB | 860 KB. The microVM setup and its dialogs load with the Sandboxes page |
## Parallel stacks

[Parallel stacks](../website/content/docs/apps.md#parallel-stacks) adds no polling, no stream and no background task. Its work happens when a compose file is read and when a stack starts. Reading a file looks up from its folder for the `.git` file a linked worktree has, from the files git writes rather than by running git; a file in a worktree then reads the stacks `apps.json` keeps, places the stack's ports and renames its networks, volumes and container names. The `QUAYSIDE_PORT_…` variables join each container as it's created rather than when the file is read, and the config hash takes in the stack's ports, so a port that moves still recreates every service that hears it. Starting a stack asks the engine for its containers and who holds its ports and the rest of its block, once, before the first container starts. Measured in a release build on the Windows 11 test PC while other sessions' Rust builds kept its CPU at 100%:

| Measure | Budget | Now |
|---|---|---|
| Making a 200-service file in a worktree a stack: finding the worktree, reading `apps.json`, placing 200 ports and renaming what the stack makes | Less than reading the file | 418 µs (405 to 427 µs) on CI's Linux runner, beside 7.68 ms for the compose bench. On the busy Windows PC, 22.5 ms (19.6 to 25.6 ms) in a run where the compose bench took 27.3 ms, 1.75 times its baseline. Timed part by part in a debug build there, reading the worktree's three small git files took 1.4 to 1.7 ms between spikes of 30 ms, and placing the ports and renaming took about 5 ms. The first version took 89 ms beside a 25.8 ms parse: it copied all 400 port variables into each of the 201 services, checking each against the service's variables as they grew. Checking with sets brought it to 74 ms, and giving the variables to containers as they're created, to this |
| Reading a compose file outside any worktree | 2 ms | 137 µs (127 to 144 µs) on CI's Linux runner and 1.14 ms (1.08 to 1.20 ms) on the busy Windows PC, from `stacks/outside_a_worktree`: a folder seven levels deep with no repository above it, one look for `.git` in each. A file in a repository's main checkout stops at the first `.git` it finds |
| Idle engine calls | Unchanged | None more. The Apps page's bays and a stack's tiles come with `apps_list` and the app's page, and the polling budget test passes |
| Startup JavaScript | 900 KB | 857 KB, none of it Parallel stacks': the bays, tiles and banners load with the Apps page, whose file is 45 KB |
| Starting a stack | None | One container list and one lookup of what holds the stack's ports and its block of 100, before the first container starts |

## Local domains

[Local domains](../website/content/docs/local-domains.md) run only while the `local-domains` flag is on. Quayside's listeners wait on their ports: no timer runs, kept connections hold no timer, and the pooled connections to containers keep none either. The route table follows the window's own `containers_list` and the engine's events, so the feature adds no polling. Measured in a debug build on the Windows 11 test PC while other sessions' Rust builds kept it busy:

| Measure | Budget | Now |
|---|---|---|
| Added to a request, at the median | 2 ms | 0.53 ms over HTTP/1.1 and 1.17 ms over HTTPS with HTTP/2, on kept connections, against 0.43 ms straight to the container (`domains::tests::the_proxy_adds_under_two_milliseconds_at_p50`, beside the module's other tests). In the whole suite on 8 threads: 0.69 ms and 1.66 ms. The test takes requests straight, through HTTP and through HTTPS in turn, so load slows all three alike, and keeps the best of up to three medians |
| CPU while idle | None | 0 ms in 10 s with both listeners and a kept connection open (`idle_proxy_uses_no_cpu`, run alone) |
| A name's certificate | Made once, then from memory | 31 to 36 ms for the first connection to a name, then 1,000 lookups in 2.9 to 5.5 ms (`certificates_for_a_name_are_made_once_while_a_browser_keeps_asking`). Each lasts 90 days and is made again in its last week; up to 512 are kept |
| Engine calls | None on a timer | One `inspect` per new container ID, for its `dev.quayside.domain` label, kept by ID. Engine events read the window's list again after a 400 ms pause, and a request for a name nobody has reads it again at most every 2 s |
| A request on a real engine | None | nginx answered `docs.localhost` over HTTPS and `en.docs.localhost` over HTTP through the listeners on WSL Containers 3.1.0 (`domains::live`, on the test PC), and on Docker Engine and rootless Podman on GitHub's Ubuntu runner (`live.yml`) |
| Startup JavaScript | 900 KB | 66 bytes more than without it: the preload list naming the module. The Settings section, its checklist and dialogs load with the Settings page, and the names with the Ports page, a container's page or an app's graph |

## Languages

The [Language setting](../website/content/docs/settings.md#language) and its catalog ([localization.md](localization.md)) load nothing for English: the English messages are the code. A Preview language loads two chunks when someone picks it, its catalog and React Aria's strings for it, and the window changes once both are in; the pseudo-locale loads its 0.8 KB transform the same way. A window that opens in a Preview language loads it before its first render, waiting 300 ms at most; one in English waits for nothing and asks the backend for nothing. Nothing polls: the language changes when the setting or the policy does.

| Measure | Budget | Now |
|---|---|---|
| Startup JavaScript | 10 KB more ([the spec](specs/w3-i18n-infra.md)) | 8,097 bytes more than main's build, 882,601 to 890,698 (`scripts/check-bundle.mjs`): `t()`, `<T>`, the language list and the provider, and a slot for each Preview language in each of React Aria's string tables the app uses |
| React Aria's strings for a Preview language | Not at startup | 5.9 to 7.3 KB, 2.2 to 2.5 KB gzipped, one chunk per language. `scripts/check-bundle.mjs` fails when one loads at startup or when any of React Aria's other 27 languages gets into the build |
| A Preview language's catalog | Not at startup | One chunk per language, loaded when it's picked: 473 KB (中文) to 663 KB (日本語), 151 to 163 KB gzipped, for 10,661 messages, all translated by GitHub Copilot (production build, short keys) |
| The catalog and ratchet test | None | Reads all 349 source files once with Vite's parser, about 1.1 s of `pnpm test` |
| A message's id in a build | A few bytes | A production build swaps each id for a key of one to three characters, in the code and in the Preview languages' catalogs (`scripts/vite-i18n.mjs`), so `t("containers.list.empty.title", …)` ships as `t("4F", …)`: about 30 bytes saved a message. With 934 of the 11,356 messages still to move sitting in startup code, ids would have added about 30 KB at startup. `scripts/check-bundle.mjs` fails when an id is left at startup; `src/test/i18nIds.test.ts` checks the swap finds every message the catalog does |

## Quayside extensions

[Quayside extensions](../website/content/docs/extension-api.md) add no polling. The list is read once while the `quayside-extensions` flag is on and kept fresh by the backend's `qext://changed` event. The page server starts the first time a frame needs it, and a page's hidden frame for tools and palette commands loads on its extension's first call and unloads two minutes after its last. The dev folder watcher runs only while the flag is on and a folder extension is installed, and waits 150 ms for a burst of saves to settle. Measured on the Windows 11 test PC in a debug build while other sessions' Rust builds ran:

| Measure | Budget | Now |
|---|---|---|
| Engine calls | Unchanged | None more on any page. The polling budget test runs every route with the flag on, `/ext/hello/home` and a container's extension tab included, at 4 calls a minute each, the shell's own `containers_list` |
| The bridge's work on each call | Under 1 ms | 16.6 µs median and 62 µs at the 95th percentile to check the origin and the permission, take one from the page's allowance and mask the call log's line (`bridge::tests::the_checks_on_a_call_take_microseconds`) |
| A request to an extension's page server | Well under the 300 ms WebView2 waits on [::1] before trying 127.0.0.1 | 1.7 ms on [::1] and 1.9 ms on 127.0.0.1, median of 21 requests on new connections, both answered at one port (`extensions::server::tests::both_loopback_addresses_answer_at_one_port`) |
| A page's calls | 60 at once, then 30 a second | A page past that is told it's calling too often, and the engine sees nothing |
| Lists for every extension | One engine call per 2 s | `containers.list` and `images.list` from any number of pages share one answer for 2 seconds |
| Startup JavaScript | 900 KB | About 5 KB of it this feature's: 866 KB on CI against main's 861 KB before Languages landed (`scripts/check-bundle.mjs`). The extension list, its event and the sidebar's pages are in it; the Extensions page, the extension page, the frames and the review load when first needed, and the services host only while the flag is on |

`e2e/perf.mjs --features quayside-extensions` wasn't run: the test PC runs an installed Quayside, which a second build hands itself to. CI's smoke test runs the release build on every page with every Labs flag on.

## MCP gateway

The [MCP gateway](../website/content/docs/mcp-gateway.md) does nothing while its flag is off, and turning the flag off stops every server. While it's on, nothing polls. A server starts on an agent's first call to one of its tools and stops after 10 minutes without one, checked in memory every 15 seconds; the stop looks again at the server's calls with its list held, so a call that just took the server keeps it running. Call counts are written to the server's `stats.json` by one writer, at most once a second. Its sandbox's flight recorder has no follower: the gateway records each call itself and tells the recorder when the server was used, and the recorder reads the egress gateway's log 2 seconds after a call, at most every 10 seconds while calls keep coming and once after they stop, samples it at most every 2 minutes, and reads once more when the server stops. Each read is one request to the engine's API where a connection to it starts no process (Docker Desktop, Docker Engine on Linux, Podman), and one `logs` or `stats` command on WSL Containers and Docker Engine in a WSL distro, where a connection would be a `dial-stdio` process of its own. Measured on the Windows 11 test PC (16 CPUs) with WSL Containers 3.1.0, in the debug build the live suite runs, while other sessions' Rust builds kept the CPU at 100%:

| Measure | Budget | Now |
|---|---|---|
| The gateway's own time on a call | Under 20 ms | 4.4 ms at the median and 9.3 ms at the 95th percentile over 200 calls to an allowed tool of a server in Quayside's process, through `quayside mcp --gateway`'s session, the tool's level, the call log, the flight record and masking (`mcp::tests::a_gateway_call_adds_under_20_ms`, which holds the median to the budget). Through a sandbox on WSL Containers, `echo` on the reference "everything" server took 4.9 ms at the median and 9.4 ms at most over 20 calls, the server's own time and WSL Containers' included, and 16.4 ms and 33 ms with the CPU at 100% (`gateway::live::everything_through_the_gateway`). On GitHub's Ubuntu runner (`live.yml`): 2.4 ms and 8.2 ms on Docker Engine 28.0.4 with gVisor, and 1.7 ms and 4.6 ms on rootless Podman 6.2.1 |
| Reads of the egress gateway's log while an agent calls tools without a break | At most 6 a minute, and one after the calls stop | Met: reads come at least 10 s apart through a burst, and one comes 2 s or more after its last call (`sandbox::recorder::tests::a_burst_of_calls_reads_the_gateways_log_at_most_every_ten_seconds`, which runs the schedule 30 times faster: 75 calls 20 ms apart get reads at least 300 ms apart, and exactly one at least 50 ms after the last call). Before, each read was followed 2 s later by another when a call came during it, so a burst was read every 2 to 3 s, 20 to 30 times a minute, each a `logs` process on WSL Containers (read from the code in the 0.12 retrospective) |
| Idle CPU with three servers | Under 1% of one core | 0.00% enabled and not started; 0.05% started and idle; 0.04% with their flight recorders as well, over 120 s (`gateway::live::three_idle_servers`, which holds the budget with `QUAYSIDE_LIVE_BUDGETS` set). 0.01% with their recorders on Docker Engine and on Podman on GitHub's Ubuntu runner. The first build followed each server's egress gateway with `logs --follow` and sampled it every 2 minutes, and the same three took 1.50%: here a `wslc logs --follow` with nothing to read costs 0.24% of one core, and each `wslc stats` 80 to 125 ms |
| First start | None | 14.7 s for the "everything" server on WSL Containers with Node's image already pulled, `npx` fetching the package through npm's mirror and the sandbox's egress gateway; 34 to 172 s while the CPU was at 100%. 13.7 s on Docker Engine with gVisor and 7.0 s on Podman on GitHub's runner |
| Engine calls | Unchanged | The AI page reads `gateway_status`, and a server's page `gateway_server`, when they open and when the gateway says something changed (`gateway://changed`, at most every 500 ms for call counts); neither asks the engine. The polling budget test runs the AI page and four of a server's pages with the flag on |
| Startup JavaScript | 900 KB | 874 KB with everything on main (`scripts/check-bundle.mjs`), under a kilobyte of it the gateway's: the route, the approval's line for a server's tool and the shared-kernel label. The MCP servers pane, Add Server and a server's page load when first shown |

## Benches

`pnpm bench` times the code that runs on a user's data, with criterion, on generated inputs (`src-tauri/benches/hot_paths.rs`). The Windows baselines are from a release build on Windows 11 x64 while other builds ran on the same PC, so hold to their order of magnitude rather than the last digit; throughput is worked out from them. CI's `perf` job (`bench.yml`) runs the benches on ubuntu-latest on every change to `src-tauri/` in a pull request and on every push to main that changes it, and compares each with main's last run, in the run's summary. It's a workflow of its own, so the 20 minutes it holds a runner don't hold up CI; `gh workflow run bench.yml --ref <branch>` runs it for a branch. The CI column spans two runs of the same code: hosted runners differ in speed, and the second took 18 to 27% less time on every bench, so the summary judges each bench against the others' median change.

| Bench | Work per run | Windows | CI | Throughput |
|---|---|---|---|---|
| `logs/parse_100k_lines` | 100,000 lines through the log reader in 1,000-line batches, as following a container does: plain text, JSON from pino and Serilog, logfmt, .NET console output, Python, Java and Go traces, ANSI colors, access logs and syslog | 67.9 ms | 37.2 to 48.2 ms | 1.47 million lines/s |
| `logs/follow_cap` | The same 100,000 lines read within one tick, as from a container logging in a tight loop: the first 5,000 go to the window in 500-line batches through a Logs tab's view and channel, the newest 5,000 after a marker at the next tick, and the rest are skipped |  |  |  |
| `compose/parse_and_interpolate_200_services` | A 200-service Compose file of 189 KB, parsed and its variables interpolated | 15.6 ms | 6.29 to 8.56 ms | 11.6 MB/s |
| `portability/check_200_services` | The same file's 201 services checked against every engine's facts, as an app's Portability tab does once the file is read | 0.74 ms |  | 271,600 services/s |
| `portability/check_200_services_with_2_remote_engines` | The same check with two remote engines' columns too: Docker Engine on a host with the other processor, and rootless Podman | 0.92 ms |  | 218,500 services/s |
| `stacks/adopt_200_services` | What Parallel stacks adds to reading the same file in a git worktree: finding the worktree, reading `apps.json`, placing 200 host ports and renaming the stack's networks, volumes and labels | 22.5 ms | 418 µs (one run) | 8,900 services/s |
| `stacks/outside_a_worktree` | What it adds to reading the same file outside any worktree: looking up seven folders for `.git` | 1.14 ms | 137 µs (one run) | 880 files/s |
| `layers/index_50k_files` | A plain layer tar of 50,000 files, links and whiteouts in 416 folders, read once: every file hashed, the entries indexed and the tar's digest taken | 198 ms | 144 to 176 ms | 252,000 files/s |
| `dockerfile/check_1000_lines` | Every Dockerfile check on a 1,015-line file of 44 stages | 3.77 ms | 1.49 to 2.01 ms | 269,000 lines/s |
| `subnets/suggest_among_2000_used` | Suggest a Free Subnet's search for a free `/24` in Quayside's pools, past 2,000 subnets in use: `/24`s and `/16`s through 172.16.0.0/12 and 192.168.0.0/16 and a few wide VPN routes, in no order | 85.7 µs |  | 23.3 million subnets/s |
| `timeline/append_one_entry` | One entry appended to a change timeline file that starts with 1,000, as the recorder writes it: open, append a line, close, and compact past 5 MB | 216 µs | 8.54 µs (one run) | 4,600 entries/s |
| `timeline/read_1000_entries` | The 1,000 newest entries of a change timeline file read and parsed, newest first | 1.54 ms | 984 µs (one run) | 651,000 entries/s |
| `log_queries/query_100k_lines` | `(timeout OR level>=warn OR Exception) -health service:api @-2h` set on a log view of 100,000 lines from three services, answered with its bitmap | 34.9 ms |  | 2.87 million lines/s |
| `log_queries/word_100k_lines` | One word set on the same view | 21.6 ms |  | 4.63 million lines/s |
| `log_queries/summary_100k_lines` | The Summary panel's sums for `level>=info` on the same view: levels over time, top values and percentiles | 17.5 ms |  | 5.72 million lines/s |
| `bake/route_100k_lines` | 101,060 lines of a Bake run's plain output followed to their targets: 20 targets of 25 steps running side by side, 200 lines a step, then each export | 49.0 ms |  | 2.06 million lines/s |
| `bake/read_print_50_targets` | `bake --print` for 50 targets, each with tags, platforms, arguments, a registry cache and a `target:` context, read into targets | 378 µs |  | 132,000 targets/s |
| `saver/track_10k_events_and_requests` | 10,000 container events across 50 containers through Resource saver's idle clock, each with a Docker API request begun and ended and the deadline asked | 822 µs | 397 µs (one run) | 12.2 million events/s |
| `devcontainers/read_one_config` | A 2.5 KB devcontainer.json with comments, trailing commas, 12 features, lifecycle commands and VS Code settings, read as JSONC and summarized for its page | 32.5 µs | 17.6 µs (one run) | 76 MB/s |
| `devcontainers/list_25_among_300_containers` | The Apps page's dev container list: 25 dev containers among 300 containers, each one's devcontainer.json read from disk and its git repository looked for | 29.7 ms | 967 µs (one run) | 840 dev containers/s |
| `sandbox_recorder/handle_10k_access_lines` | 10,000 lines of a sandbox gateway's access log, a tenth of them the gateway's own log and some to hosts it refused, read and handled as one batch of the flight recorder: requests counted, hosts it asks for raised and events made | 12.2 ms | 4.97 to 6.38 ms | 822,000 lines/s |
| `sandbox_recorder/demux_10k_frames` | The same 10,000 lines as the engine's API sends them, a frame each, stdout and stderr mixed, read 4 KB at a time and taken out whole, as following a gateway's log does | 943 µs | 597 to 720 µs | 10.6 million frames/s |

## Linux machines

[Linux machines](../website/content/docs/machines.md) reads nothing while its Labs flag is off, and runs nothing in the background while it's on. The Machines pages read the list when they open, every 15 seconds while they show and after each change, and never while the window is hidden or another page shows; the polling budget test holds `machines_list` to that. The list reads WSL's registry entries and the disks' sizes on the drive, asks `wsl --list --running` once, and reads each running distro's `/etc/os-release` once, so it starts no distro. Snapshots stream `wsl --export` through zstd into the file, and restores stream the file back through `wsl --import -`, so no uncompressed tar lands on the drive. Each snapshot is hashed as it's written and again as it's read back, and a new distro's root file system is hashed after the download and again as it goes in through stdin. Only an in-place restore reads a snapshot an extra time, to check it before it removes anything. Measured with `machines::live::throwaway_alpine_round_trip` in a debug build on this PC (WSL 3.1.0, with docker-desktop and quayside-k3s registered), where zstd and the hash run unoptimized:

| Measure | Budget | Now |
|---|---|---|
| Listing every machine | Median under 1.5 s | Median 845 ms over 5 reads, slowest 1,536 ms |
| Machine list reads | 4 a minute on the Machines pages, none elsewhere or hidden | 4 (`src/test/perf/polling.dom.test.tsx`); `machines_list` takes no engine, so it's counted on its own |
| Making an Alpine 3.25 distro with a user, the file downloaded before | None | 7.6 to 16 s over four runs on a busy PC: the import, which hashes the file again as WSL reads it through stdin, 1.5 to 7.2 s, then the user |
| A snapshot of 109 MB of files, a third of them random | None | 37 MB in 14 s, stopping and starting the distro around it |
| Restoring it as a new distro | None | 109 MB in 6.9 s, 16 MB/s |
| Restoring in place, keeping a snapshot of what was there | None | 13 s; since sec-review-4, 7.6 to 17 s, of which checking the snapshot's SHA-256 before anything is removed takes 0.8 to 1 s for its 37 MB |
| A snapshot whose file was swapped | Refused before anything changes | In place, at the check, in 0.9 s; as a new distro, after 3.7 s of streaming, with no distro or folder left |
| Duplicating it, running | None | 5.8 s |
| Startup JavaScript | 900 KB | 862 KB, 889 bytes more than its base (`scripts/check-bundle.mjs`): the route, the sidebar item and the title. The page and its dialogs (48 KB) and `src/lib/machines.ts` (7 KB) load when the page or Settings opens |

## Programs Quayside downloaded

A program in Quayside's `tools` or `ai` folder runs without being hashed while the folder is protected: only the user, SYSTEM and administrators can change what's in it, and they could change Quayside's records too (`src-tauri/src/programs.rs`). That's the usual case, a folder under the user's home or one Quayside closed up under a chosen data folder, and it costs nothing per run. Each program is hashed before its first run after Quayside starts only when the folder isn't protected, such as one on an exFAT drive or a network share. Measured on this PC, busy with other builds, with `programs::tests::what_a_check_costs` for the checks and a release build of `sha2` for the hashing:

| Measure | Budget | Now |
|---|---|---|
| A check in a protected folder | No hashing, nothing read from the drive after the first | 4.7 µs from memory in a debug build; the first check of a run reads `programs.json` and the folder's DACL, 0.6 ms |
| The first run of a program in a folder that isn't protected | None; off the async workers, once a run | trivy.exe, 181 MB: 123 ms (153 ms the first time); grype, 94 MB: 70 ms; syft, 90 MB: 77 ms. 1.2 to 1.5 GB/s from the file cache, 2 GB/s in memory. The docker CLI and its plugins, about 170 MB, hash side by side, and callers that arrive together, as the engine's first commands do, share one hash |
| Closing up a folder that was there already, on the first start after the upgrade | None; in the background, once | Every program recorded in it, at the speeds above. Until that pass ends, a program's first run hashes it, as in a folder that isn't protected |
| A later check of the same program in the same run, in a folder that isn't protected | No hashing | Its size and time, about 40 µs |

## Programs started in the background

Some readers used to start a program each time they ran; these read the same thing without one. Counted from the code:

| Reader | Before | Now |
|---|---|---|
| WSL's distros and their folders (`engine::location::wsl_distros`), which Insights read every 2 minutes for Docker Engine in WSL, and the Engines page, Storage and save points read too | One PowerShell, given 30 s, each time | WSL's registry entries, read in `spawn_blocking`, which start nothing (`reading_wsls_distros_starts_no_process`) |
| Why an engine failed (`commands::failure_of`) | One PowerShell probe of WSL's plug-ins and every installed program, before the reason showed | WSL's plug-ins from the registry; the PowerShell probe runs only when the error names one of them (`a_failure_that_names_no_plugin_starts_nothing`) |
| A remote engine's round trip, every 30 s while it's in use | The reading went into the remote engines' list, which re-rendered everything that reads the engine | Kept apart for the lamps that show it: two readings re-rendered a component that reads the engine twice, and now not at all (`remoteEngines.dom.test.tsx`) |

## Live updates, time limits and window titles

[Pause Live Updates](../website/content/docs/accessibility.md#live-updates) stops every poll on every page: TanStack Query's timers wait as they do while the window is hidden, the engine's events are held and their refreshes run once on Resume, and the AI page's agent poll skips its turns. The polling budget test runs a paused minute on every route and fails on any read ([Budgets](#budgets)). More Time adds no timer: a request's wait reads its deadline from the backend each time it wakes, so a request given more time sleeps once more, to the new deadline.

| Measure | Budget | Now |
|---|---|---|
| Startup JavaScript | 900 KB, and no more than its base | 884 KB, 904,708 bytes against its base's 905,892 (`scripts/check-bundle.mjs`). Startup keeps the paused store and the status bar's live region (1 KB together), the single-key setting and the notification buttons' checks. The page-title list (2.3 KB) and the paused chip with the pages' buttons (0.9 KB) load when first needed, the time-limit warning with the MCP confirmation and the assistant's panel, and the shortcuts sheet (3.8 KB) left startup to load with Pull, Build and Sign In when the app is idle |

## Diagnostics and metrics export

The call log has one reader for the whole window (`useCalls` in `src/lib/diagnostics.ts`). It reads as often as the most eager page that shows calls asks: every 15 seconds for the status bar's recent log while it's closed, every 3 for Diagnostics or the open recent log, and every second for the call log with Live on. Nothing reads it while the window is hidden, in the tray or minimized, or while live updates are paused, and coming back reads at once. The call log holds what it showed until Live or Show New, so a read draws only rows that changed.

Metrics export takes the container list, stats, images and volumes from the window's own reads as they return (`otel::saw_*`), and engine events mark what changed. It reads the engine itself only for what the window hasn't read lately, one read at least 30 seconds after its last: stats once a minute while a container runs, the container list, images and volumes after an event or every 5 minutes, and an engine that stopped answering once a minute. Those reads run inside `telemetry::quietly`, so the call log keeps them marked Background, `e2e/perf.mjs` counts them in its `backgroundPerMin` column, and they aren't exported.

Window numbers are from the demo's production build in headless Edge on this PC, a minute on each page (the same way as the 0.12 retrospective), call log reads also from the polling budget test, and the exporter's from `otel::tests::with_the_window_hidden_metrics_export_reads_the_engine_at_most_twice_a_minute` and reading the code. The PC was shared with other builds, so the times are a guide.

| Measure | Budget | Before | Now |
|---|---|---|---|
| Call log reads a minute, Containers, window showing | One every 15 s | 15 | 4 |
| Call log reads a minute, in the tray or minimized | 0 | 15 | 0 |
| Call log reads a minute, live updates paused | 0 | 15 | 0 |
| Call log reads a minute on Diagnostics, Live off | One every 3 s | 74 (75 in the polling test) | 20 |
| Call log rows drawn when a read finds new calls, Live off | 0 | 50, every read: 500 in 10 s | 0, checked by `src/test/diagnostics.dom.test.tsx` |
| Main thread on Diagnostics' Calls tab, Live off | | 705 ms script and 1,184 ms of tasks a minute | 252 ms and 491 ms |
| Turning on Live | Shows calls as they come | The view stopped with "This view hit a problem" | 50 rows, new ones as they come, checked by the `call-log-live` flow |
| Tooltip layer's timer ticks a minute with no tooltip showing | 0 | 120 | 0 |
| Metrics export's engine calls a minute, window hidden or in the tray | 2 | 12 to 16 | At most 2 in any minute, 1.6 on average: stats once a minute, and the container list, images and volumes every 5 minutes |
| Metrics export's engine calls a minute, Containers showing | | 12 to 16 | 0.4, images and volumes every 5 minutes; the window's lists and stats samples cover the rest |
| Startup JavaScript | 900 KB, and no more than its base | 906,182 bytes (885 KB) | 904,043 bytes (883 KB), `scripts/check-bundle.mjs`. The shared reader costs about 1.4 KB at startup; the trace, timing and report helpers only Diagnostics uses moved to `src/lib/callLog.ts`, which loads with the page |
