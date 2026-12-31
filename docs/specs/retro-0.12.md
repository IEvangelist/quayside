# The 0.12 retrospective's fixes

[The 0.12 retrospective](../retrospectives/0.12.md) looked at what 0.12.0 and 0.12.1 shipped and found bugs, performance costs, clunky screens and gaps in the checks. 0.13.0 shipped the day it was written, with Settings in groups and the translated languages out of Labs; the findings otherwise still stand. This spec splits every finding into work items that run in parallel, one session each, and land together in one batch. Finding ids (B1, W3, E2, C5 and so on) point into the retrospective, which has the evidence: files, lines, measurements and screenshots.

Every item meets [README.md](README.md)'s definition of done: tests that fail without the change (a regression test for each bug), budgets measured before and after, docs and screenshots for anything a person can see, and a CHANGELOG line under `## [Unreleased]`. None of these items needs a Labs flag: they're fixes to what's there.

| Item | Findings | Builds Rust |
|---|---|---|
| [retro-image-updates](#retro-image-updates) | B1, B8, B12 | yes |
| [retro-logs](#retro-logs) | W2, W13, E7 | yes |
| [retro-kube](#retro-kube) | E1, W7, E8, the k3d status in E9 | yes |
| [retro-engine-calls](#retro-engine-calls) | E2, E3, W6, four of E9's items, the restarting poll | yes |
| [retro-process-spawns](#retro-process-spawns) | E5, E6, W14, five of E9's items | yes |
| [retro-diagnostics](#retro-diagnostics) | B2, W11, W12, E4 | yes |
| [retro-backend-fixes](#retro-backend-fixes) | B4, B6, B7, B9 with #71, B13, B14, the gateway's egress reads | yes |
| [retro-perf-misses](#retro-perf-misses) | E10 | yes |
| [retro-cleanups](#retro-cleanups) | C5 | yes |
| [retro-activity](#retro-activity) | W1's context split | no |
| [retro-tables](#retro-tables) | W1's table items, W3, W4 | no |
| [retro-settings](#retro-settings) | W5, C6 | no |
| [retro-keyboard-focus](#retro-keyboard-focus) | B3, B5, B15, B19 | no |
| [retro-text-and-demo](#retro-text-and-demo) | B10, B11, B16, demo and housekeeping | no |
| [retro-layout](#retro-layout) | B17, B18, B20, C8 to C12, W10 | no |
| [retro-small-window](#retro-small-window) | C2, C4 | no |
| [retro-everyday](#retro-everyday) | C1, C3, C7 | no |
| [retro-ci-release](#retro-ci-release) | CI, tests and the process | no |
| [retro-startup-bundle](#retro-startup-bundle) | W8, W9, after the others land | no |

Files more than one item touches: `src/pages/Containers.tsx` (retro-tables for the stats cells, retro-everyday for the header and empty state, retro-cleanups for Remove Stopped), `src/settings/sections/kubernetes.tsx` (retro-settings for the section's structure, retro-kube for its polling), `src/lib/queries.ts` (retro-engine-calls for the restarting poll, retro-cleanups for `usePrune`) and `CHANGELOG.md`. Keep edits there small and local.

## retro-image-updates

Image Update and Roll Back must keep everything a container was made with (B1), scheduled checks must respect Pause Live Updates (B8), and a plural is wrong (B12).

- One reader for everything a container was created with, shared by Duplicate and by the recreate that Update, Roll Back and the restore-on-failure use. Factor it out of `engine/ops/duplicate.rs` (its `source` reader). `migrate::spec_from_inspect` stays for Move, which copies to another engine.
- The recreate keeps anonymous volumes by name, so the new container mounts the same volume. It keeps the hostname, network aliases, GPUs, devices, privileged mode, added and dropped capabilities, shm size, extra hosts, DNS, sysctls, ulimits, init, tty, runtime and pod, and anything else Duplicate reads.
- Before confirming, the update's preview lists, per container, any setting the engine can't carry over. The confirmation's wording matches what's kept.
- Compose services recreated through Apply Changes keep their anonymous volumes, as `docker compose up` does without `-V` (`apps.rs:661`).
- Scheduled update checks don't run while live updates are paused; a check that came due runs once when they resume (`src/lib/updatesRunner.ts`).
- "N containers weren't recreated" (`src/lib/imageUpdates.ts:574-575`).

Tests: a Rust test per carried field, from an inspect fixture with every field set; a test that an anonymous volume keeps its name through Update and Roll Back; the engine arguments for the new fields on each engine. A live test on every engine that supports it: run a container from a small image that declares a `VOLUME` (pinned by digest), write a file into the anonymous volume, update it to a new tag of the same image, check the file, hostname and labels are still there, then Roll Back and check again. A DOM test for the preview's list and one for the paused check. Docs: the image updates page says what's kept and what the preview lists.

## retro-logs

Following a log should cost a few milliseconds per line (W2), holding 50,000 lines shouldn't copy them all on every batch (W13), and the backend should cap a flood (E7).

- Rows become a memoized component (`LogViewer.tsx:994`); `QueryField.tsx`'s layout effect gets `[value]` as its dependencies; the toolbar, query field and saved queries are memoized so a new line only updates the counts.
- Following writes `scrollTop` directly. The Logs tab places its rows itself rather than through react-virtual, which rebuilds its measurements of every row for each new one (0.81 ms a line with 50,000 held); a row's height is the measured line height, and rows that aren't wrapped or opened aren't measured.
- An append-only path for followed lines (`LogBuffer` in `src/lib/logs.ts`, replacing `mergeEntries` and `viewEntries`): new entries extend what's shown, the counts and the row heights without copying and rescanning everything held, with queries and filters still exact.
- `logs_follow` and `kube_logs_follow` send at most 5,000 lines per 100 ms tick for each view (`src-tauri/src/logquery/outbox.rs`). When they skip lines they keep the newest, and send a marker that the viewer shows as a row, "Skipped 12,345 lines to keep up".

Budgets: in the demo's production build, following one line a second costs at most 3 ms of main thread per line, measured over 30 s as the retrospective did; a new line renders only the new row, and the render budget test says so; with 50,000 lines held, each line costs at most 0.1 ms. Tests: the render budget, the append path with a query and filters set, the cap and its marker in Rust, and a `logs/follow_cap` bench. Docs: performance.md's Logs numbers.

## retro-kube

The cluster's status shouldn't start `wsl.exe` (E1), pages that only need a menu item shouldn't poll it (W7), a Kubernetes app shouldn't start 24 kubectl processes a minute (E8), and a stopped cluster's status shouldn't block a runtime worker (E9).

- `registered()` reads the Lxss registry key (`wsldoctor::inventory::lxss`) instead of running `wsl --list`. When `kube-cluster.json` names no location and no setup is running, the status skips WSL altogether. The status is cached for 3 s, and its file reads move to `spawn_blocking`.
- `useKubeCluster` has no interval by default, a 5 minute staleTime and no refetch on focus. The image menu reads it when it opens; Settings polls every 2 s only while the cluster starts. Quayside's own start, stop, setup, reset, removal and recovery invalidate it.
- The k3d status connects asynchronously with its timeout, reads volumes and networks only while the cluster isn't running (at most once a minute), and lists containers through `Backend::containers`, which retro-engine-calls makes shared.
- A Kubernetes app keeps one `kubectl get … --watch -o json` per context and namespace while its page shows, with events read alongside. If a watch can't be made to reconnect reliably in this item, select the app's objects by label and read events every other poll instead, and say which in the report.

Budgets: Images, an image's page and Settings make no `kube_cluster_status` call a minute while idle; opening the palette makes none; a Kubernetes app starts at most 8 kubectl processes a minute, and Apps with a context at most 6. Tests: the polling test's numbers, a test that the status doesn't block when nothing listens, and the cluster live tests on Docker and Podman. Docs: performance.md's rows for Images, Settings and Kubernetes.

## retro-engine-calls

The window shouldn't list containers twice for one poll (E2), startup shouldn't wait for engines nobody picked (E3), switching back to the window shouldn't re-list everything (W6), and several background readers do work they don't need (E9).

- `Backend::containers` shares one list per engine: callers that ask while a list runs get its answer, and a list is reused for 2 s. Any command that changes that engine, and its engine events, end the reuse; a caller that must have a fresh list can say so. `apps_list`, `devcontainers_list`, `sandboxes_list`, the k3d status and the Engines page's glance at the engine in use all go through it.
- `engines_bootstrap` activates the saved engine as soon as its own detection answers. The other engines' detection fills in the engine list afterwards. Distros are probed concurrently, at most four at a time, and the list `try_activate` reads goes into the shared list, so the window's first `containers_list` uses it.
- `refetchOnWindowFocus` is off by default. A page's main list opts in, at most once every 30 s; the sidebar's counts never refetch on focus. `polling.dom.test.tsx` gets a focus step.
- The flight recorder's reconcile doesn't list containers when no saved sandbox is on the engine. The Docker API endpoint warms its dial-stdio pool on its first client connection, and spawns outside its lock.
- `apps_list` caches each parsed compose file by its inputs' paths, modification times and sizes, and discovers apps in `spawn_blocking`.
- `security_reports` reads only the totals, caches them by modification time, skips other engines' files by name, and runs in `spawn_blocking`.
- A restarting container, or one waiting on its health check, makes the window list every 2 s for at most 30 s, then every 10 s (`src/lib/queries.ts:25-28`).

Budgets: Apps at most 4 lists a minute (7 now), Sandboxes at most 4 (8 now), one focus at most 1 engine call, and a crash-looping container at most 6 lists a minute after its first 30 s. Startup: with a slow engine beside the saved one, the first rows arrive before the slow detection ends. Tests: single-flight, reuse and invalidation in Rust; startup order with a slow fake engine; the compose cache; the totals reader; the polling test with focus. Docs: performance.md.

## retro-process-spawns

Background readers shouldn't start PowerShell, `wsl.exe`, `usbipd` or `nvidia-smi` over and over (E5, E9), remote Podman shouldn't sign in for every command (E6), one offline host shouldn't hold every remote card (E9), and a latency reading shouldn't re-render the window (W14).

- `wsl_distros` reads the Lxss key through `lxss()` in `spawn_blocking` (`engine/location.rs:269-276`).
- The Engines page keeps its `wsl --list --running` answer, and skips it for the engine in use while that engine answers (`overview/mod.rs:534-548`). As built: a distro found stopped is believed for 30 s, one found running for 5 s, since WSL stops an idle distro about 8 s after its last process and a glance through `wsl -d` at one that stopped would start it again.
- An engine failure reads WSL's plug-ins from the registry, and looks up installed programs only when the error names a plug-in (`host.rs:110-115`).
- Devices reads `usbipd state` every 30 s while the page shows, and at once on a device change or Refresh. A GPU container's Stats tab keeps one `nvidia-smi --query-gpu=… -lms 2000` process running while it shows, instead of starting one every 2 s.
- Remote Podman engines read through the dial-stdio forwarder, as Docker remotes do, and so do the Engines page's glances at remotes not in use. As built: through each engine's own API rather than Quayside's docker CLI. Podman's compat `stats` with `stream=false` sends no earlier CPU sample, so `docker stats` against it shows a wrong CPU %, and the docker CLI asks once per running container, each on a connection of its own. Podman reads go to `/libpod` (one request for every container's use), written as `podman … --format json` prints them so the same parsers read them; a Docker Engine glance reads `/containers/json` and one-shot stats, measuring CPU from one glance to the next. A glance's connection is kept a minute after the last glance, and a Podman glance's gets a ping once it has sat 5 s, since Podman's service, started by its socket, lets a connection go after 10 s without a request. Without the host's Podman socket, reads go over SSH and the API is tried again after 5 minutes.
- `remote_engines_check` returns the cached states at once and sends each engine's state as its probe finishes.
- Remote latency goes into a store that only the status bar's chip reads (`remoteEngines.ts:203`, `engine.tsx:100`). As built, the switcher's and Engines page's lamps for the engine in use read it too; nothing that reads the engine context does.

Budgets: on Containers with remote Podman in use, at most 2 SSH sign-ins a minute (about 24 now); a remote that isn't in use, on the Engines page, at most 1 a minute. Tests: unit tests for each reader, the remote live tests on CI, and a DOM test that a latency reading renders only the chip. Docs: performance.md's remote engines, Devices and GPU numbers.

## retro-diagnostics

Live mustn't crash the call log (B2), Diagnostics and the status bar shouldn't poll when nobody's looking (W11, W12), and metrics export shouldn't run engine commands nobody can see (E4).

- While Live is on, the call log shows `all` directly; `held` changes only when Live turns off and on the first load (`Diagnostics.tsx:439-441`).
- The call log's rows are memoized, the held array is stable, and it polls every 3 s unless Live is on.
- The recent log doesn't tick while the window is away or live updates are paused, and ticks every 15 s while its ledger is closed. The tooltip's interval runs only while a tooltip shows (`Tooltips.tsx:264`).
- Metrics export reads from what the window already has: the shared container list (retro-engine-calls), its stats samples and engine events. Images and volumes are read on change or every 5 minutes, and with the window hidden it stays within the hidden budget of 2 calls a minute.
- Calls made inside `telemetry::quietly` show in the call log, marked as background calls, and `e2e/perf.mjs` counts them.

Tests: a DOM regression test that turns Live on and off; the polling test for Diagnostics' routes and the status bar while hidden and paused; the background marker in Rust. Docs: the diagnostics page and performance.md.

As built: the window's container, stats, image and volume reads feed the exporter as they return (`otel::saw_*` in `commands.rs`), engine events mark what changed, and the exporter's own reads, at least 30 seconds apart, go through `Backend::containers` inside `telemetry::quietly`. Background calls stay out of the OpenTelemetry export. The tray state reaches `usePageVisible()` as well, so every poller that waits for it rests in the tray along with the recent log.

## retro-backend-fixes

- B4: a stable test port keeps one listener for as long as any container wants the port. A handover points it at the new container's port, and connections already open finish on the old one. The flaky test passes 50 runs in a row on this PC, and on CI's macOS runner.
- B6: Ports answers are cached by address and owner. The probe tests clear or inject the cache, and the flaky test's assert prints the answer.
- B7: `SandboxEgressListener` and `McpConfirm` subscribe before their startup read, and drop its result once any event has arrived. `McpConfirm`'s events each add or withdraw one prompt, so it drops the prompts they withdrew rather than the whole read, which would lose a prompt raised before it listened.
- B9 and #71: a timed-out command stops inside the container. Start it through the container's shell (`sh -c 'echo $$; exec "$@"'`) to learn its PID, send TERM, then KILL after 5 s. For a container without a shell, say the command may still be running, as now. This covers `exec_in_container` and the sandbox tool, and closes #71.
- B13: `\\?\UNC\server\share` maps back to `\\server\share`, and the message says network shares aren't supported.
- B14: the gateway checks and clears its idle watcher under one lock, rechecks in-flight calls and last use inside the idle stop, and writes `stats.json` from one debounced writer.
- The gateway reads its egress log at most every 10 s during a burst of calls, and once after the burst ends.

Tests: Rust tests for each; live tests on Docker and Podman for a timed-out command that's gone afterwards; DOM tests for B7. Docs: the MCP server page (timeouts stop the command) and the sandbox command line page.

## retro-perf-misses

- The portability check: images deduplicated with a set, no formatting past the six sentences and eight names shown, findings that don't depend on the host built once, and findings that carry service indexes instead of cloned names. The bench comes within its budget of 10% over the local-only check. As built, the check takes 0.74 ms without remote engines and 0.92 ms with two, from 2.03 and 3.27 ms: 26% over rather than 61%, so the budget isn't met yet. Profiling each remote engine's own work, the image check and the findings that name the host, is the next step.
- microVM memory: the guest's multiplexer becomes a small static binary in the initramfs Quayside builds, instead of Ubuntu's Perl, speaking the same protocol, and plain sandboxes default to 1 GB of memory (2 GB stays available). Measure idle memory with the microVM live test before and after if it runs on this PC without a prompt; otherwise give the estimate and leave the measurement to the batch. Snapshot restore, which 60 MB needs, isn't part of this item.
- As built: NVX's init switches into the Ubuntu image before any workload starts, so no file in the initramfs reaches a workload. The multiplexer is `quayside-wsl-relay mux`, in the static program the installers already carry for WSL distros, and a first workload copies it into the VM's `/dev/shm` from its standard input at each boot. The Perl one died whenever a sandbox opened a terminal: its `ioctl` wrote back into a read-only `pack('i', 0)`. The copy runs Ubuntu's static busybox, since Ubuntu's own `cat` and `chmod` are uutils' multicall program, which kept 11 MB more of the image in memory than Perl did. Measured, the multiplexer takes about 5 MB off what Linux uses in an idle VM, not the 25 to 35 MB estimated, and with the 1 GB default an idle plain sandbox holds 81 to 83 MB of the host's memory instead of 101 to 103 MB.

Tests: the portability benches and unit tests; the multiplexer's protocol tests against the Perl one's behavior. Docs: performance.md's portability and microVM rows, and the sandboxes page for the 1 GB default.

## retro-cleanups

Cleanups must say what they remove before they do, and what they got back after (C5).

- Every cleanup confirmation lists what goes, with sizes, and what stays with the reason (pinned, in use, part of the cluster, kept by a save point), with a total: Remove Unused Images, Remove Stopped Containers, and Remove Unused Volumes and Networks, from their own pages and from Storage. Reuse the bulk confirmation's rows.
- The backend works out the list without removing anything, then removes exactly that list.
- The result toast gives the count and the space freed, such as "Removed 3 images, freed 387 MB": from the engine's report where it has one, otherwise from the list's sizes. Clear Build Cache says what it freed too.
- The demo's `prune` handler removes what it says it removed.

Tests: Rust tests for the lists and the results on each engine; DOM tests for the rows and the toast; a flow for cleaning up from Storage and from Images. Docs: the storage and cleanup pages, with screenshots.

## retro-activity

Job progress must stop re-rendering the whole window (W1).

- `ActivityProvider` splits into an actions context, which never changes, and a jobs store read through `useSyncExternalStore`. `useActivity()` keeps returning the actions; the 23 or so callers that read jobs move to `useJobs(selector)`, and the Notifications tab reads `useNotices()`. `useSavePointBridge` subscribes only to what it uses.
- A render budget for a job reporting progress: at 10 updates a second on Containers, the sidebar and the page render no times per update, and only the Activity panel and the status bar's job chip render.

Tests: the new render budget, and the existing activity tests and flows. Docs: performance.md and testing.md's budget rows. Leave the pages' tables to retro-tables.

## retro-tables

Tables must stop rebuilding every row on every render (W1), a stats sample must stop re-rendering the Containers table (W3), and big lists must stop rendering every row (W4).

- Memoize the mapped `items` on every page W1 lists, apart from `Diagnostics.tsx`, which retro-diagnostics owns.
- On Containers, the CPU and memory cells read a sample store through `useSyncExternalStore`, and stats leave the table's and the rows' dependencies. The number columns get fixed tabular widths, and the column layout's observer doesn't measure again when only their text changed.
- Tables with more than 120 rows use React Aria's Virtualizer with TableLayout, keeping keyboard navigation, selection, sorting and `aria-rowcount` and `aria-rowindex`.

Budgets: a stats sample renders no rows; Volumes with 501 rows opens in under 500 ms in the demo's production build and holds under 60 MB of JS heap after a GC. Tests: the render budgets, a 500-row perf test, the accessibility audit on a long list, and the bulk dialog flows. Docs: performance.md and testing.md.

## retro-settings

Settings must open and scroll quickly (W5), and finding a setting must be easy (C6). Since the walkthrough, 0.13.0 groups Settings into pages with an expandable side list (566e9484), which answers most of C6. Measure both findings again on main first, then fix what remains:

- Each section is a memoized component with its own hooks, so one section's data renders only that section; the current section lives in the side list. If a group page still runs every section's hook (`registry.ts`), it shouldn't, apart from what search needs.
- The side list keeps the current group and section in view.
- Sections that only say a Labs flag is off are hidden until it's on; Labs still lists the flag.

Budgets: a group page shows its heading in under 120 ms on a second visit in the demo's production build (Settings took 185 to 209 ms before the groups), and a section's data update renders only that section. Tests: the side list's scrolling, hidden Labs sections, and the render budget. Docs: the settings pages and screenshots if anything visible changes. The Kubernetes section's polling belongs to retro-kube.

## retro-keyboard-focus

- B3: shortcuts ignore Ctrl chords inside `.xterm`; F5 stays blocked.
- B5: a helper that moves focus only when it's still on `body` or inside the component, used at every delayed focus move B5 lists.
- B15: the sidebar's links draw their ring inside them.
- B19: Deploy's code blocks put the tab stop and focus style on their scrolling parent.
- The audit's focus check (`inPageFocus` in `e2e/a11y-demo.mjs`) fails when an ancestor that clips its overflow cuts off the focused element's outline. Fix everything else it finds. Check the result in Edge too (Playwright's `msedge` channel), since WebView2 is Edge.

Tests: DOM tests for shortcuts in a terminal and for the helper, the audit's own test for a clipped outline, and the audit in every mode. Docs: the conformance report's 2.4.7 evidence, and the keyboard page (shortcuts don't fire in terminals).

## retro-text-and-demo

- B10: the helpers in `format.ts` at every site B10 lists, and a test that fails on `toLocale*String(` without the language or `new Intl.*Format(undefined` in `src/`.
- B11: `formatList` at every join B11 lists, and a catalog check that flags messages joining placeholders with " and " or ", ".
- B16: `PageHeading` takes an icon key, not the translated title, and Kubernetes, Sandboxes and Extensions get icons.
- Demo: `volume_create` adds the volume to the demo's list; the `kube-setup` scenario has its context once setup adds it.
- Code scanning: `Object.hasOwn` in `demo/fixtures/features/dialogs.ts`, and a line-by-line parser instead of the regex in `demo/fixtures/features/sec-review-5.ts`.
- Dependabot: `io.opentelemetry:opentelemetry-api` 1.67.0 in `samples/testcontainers/java/pom.xml`.

Tests: the guard tests, `PageHeading` in German, and the demo's tests. Docs: localization.md's formatting rules.

## retro-layout

- B17: tabs never wrap; a row that doesn't fit scrolls sideways with an edge fade, as DESIGN.md's Layout section describes.
- B18: toasts sit to the left of an open Ask dock.
- B20: Move's cards wrap image names, as the Images card does.
- C8: the engine update toast has an Open Settings action; an engine that isn't in use gets no toast at startup, and Settings > Engines and the Engines page show its update.
- C9: one `RefreshButton` on every list page; Check Again only for actions that run a check again.
- C10: filter fields grow with the toolbar (`flex: 1 1 16rem; max-width: 28rem`), and placeholders that still don't fit get shorter.
- C11: actions that can't run use `aria-disabled` with a tooltip that says why, such as "No unused networks", on Networks, Volumes, Images and Containers.
- C12: the network map never scales below 0.85 and pans instead, and opens on List below 1,100px wide.
- W10: Templates writes `?q=` after 300 ms without typing, and its render budget goes back to 3 commits.

Tests: DOM tests or flows for each, and the audit's pseudo and narrow modes. Docs: screenshots of the pages that change, and DESIGN.md for the Refresh and disabled-with-a-reason patterns.

As built: Ports, Models, Tests and Engines read their checks again from their page's Refresh (its `also`, which F5 runs too), since each header's Check Again was that page's refresh; Check Again stays for setup checklists, findings, update checks and empty states. `Button` takes `unavailable` (the reason), built on React Aria's pending state so a menu's or dialog's trigger can't open either; Images' Check for Updates and Networks' Trace a Request use it too. Toasts beside the dock read its edge and the sidebar's with CSS anchor positioning, stack under the dock's header in full screen, and with the Activity panel open stay off the sidebar, waiting in its Notifications tab below 64rem. An engine on this computer with an update shows it on its Engines page tile.

## retro-small-window

- C2: below 760px of window height, detail pages (container, image, app, pod, build, volume, network) fold their fact tiles into one summary line that opens on demand. At 960x640 a container's tab bar starts above 300px, and its Logs tab shows at least 15 lines. Focus mode is remembered per tab.
- C4: at short heights, the sidebar's links are 28px with tighter headings, so each group's heading and first links stay in view. At 960x640 with no flags, More holds at most 3 pages.

Tests: flows at 960x640 for the tab bar's position and the visible log lines, the sidebar at short heights, and the audit's narrow and text200 modes. Docs: DESIGN.md's short window rules, and screenshots at 960x640.

## retro-everyday

- C1: Containers gets a primary Run…, which picks a local image (with search) or searches a registry, then opens the Run dialog. The pull toast's action becomes Run…, the Pull dialog gets Pull and Run, and Containers' empty state offers Run… and Templates.
- C7: the Run dialog shows Name and Ports, with the rest under More Options; a section with values opens on its own, as when editing or duplicating.
- C3: palette commands get keywords; new commands: Run <image>…, Remove Stopped Containers, Remove Unused Images, Volumes and Networks, Clear Build Cache, View Logs of <name>, Restart <name>, Remove <name> and Open Labs. With nothing typed, recent items come first, then containers, images and apps, then commands; Turn On rows and templates show only when the query matches them.

As built: the cleanups open the confirmation their page owns (`?cleanup=` on Storage, and on Networks for networks), so a cleanup started from the palette lists what goes the way that page's does. What's about the page you're on (the open container's commands, AI's assists) stays ahead of Recent, as DESIGN.md has it.

Tests: a flow that runs a container starting from Containers, and one from its empty state; palette tests for each new command and the order; the Run dialog's sections. Docs: the containers, running and palette pages, with screenshots.

## retro-ci-release

- native: on macOS, clippy, the tests and the launch check become jobs that run side by side; Windows and Ubuntu stay as they are. CI passed needs them all.
- flows: four shards. a11y: each mode's routes split over two runners.
- A `web (macos)` job runs the DOM tests on macOS when `src/` changes; the release builds retry `pnpm test` once.
- live.yml: each engine's Kubernetes tests in a job of their own; the Testcontainers samples' NuGet, npm and Maven caches kept between runs; and the summary says when the suite hit its time limit and which test was running.
- `scripts/version.mjs` sets the `quayside` entry in `src-tauri/Cargo.lock` itself when cargo isn't on PATH.
- Changelog fragments: a file per change in `changes/`, with its section in front matter. `scripts/changelog.mjs` merges the fragments, and any bullets under `## [Unreleased]`, into the release's section. The release skill, docs/releasing.md, `.github/copilot-instructions.md`, the pull request template and [README.md](README.md) say to add a fragment. CI fails when a released section of CHANGELOG.md differs from its tag's copy.

Tests: actionlint and zizmor; unit tests for `changelog.mjs` and `version.mjs`. This item may run CI and the live suites on its own branch, to show the new jobs. Docs: releasing.md and testing.md.

As built: on its own, the macOS unit-test build takes 12 minutes and the app's 2, where one `cargo test` built both at once in about 29. So the macOS parts are clippy, the libraries' unit tests (`cargo test --lib`), and the app's other tests (`--bins --test '*'`, then `--doc`) with the launch check, which opens the binary that build leaves; together they run what `cargo test` does. The tests and launch parts keep macOS's `native` cache, and clippy gets one of its own. `version.mjs` always sets the lock entry itself, with or without cargo. Released sections that changed before the check existed are pinned by hash, with the reason, in `scripts/changelog-rewrites.json`.

## retro-startup-bundle

Starts once the other items have landed, because it moves code they edit.

- W8: `build.modulePreload: false`, with `scripts/check-bundle.mjs` following the entry's static import of the Rolldown runtime.
- W9: split the modules W9 lists into a startup file and a page file, lazy-load the welcome page, and have `check-bundle.mjs` report the bytes the entry carries only for lazy pages.

Budget: startup at or under 840 KB (885 KB now). Tests: the bundle check, and a test for the welcome page's lazy load. Docs: performance.md's startup row.

As built: 909,040 bytes (888 KB) on the batch's base to 857,972 (838 KB). `check-bundle.mjs` counts the page's module script and every file it imports statically, and reports what only lazy pages use by tree-shaking the entry again without its export list; with a hidden source map it names the modules. Code that shares state with what startup runs stayed put: `queries.ts`'s stats readers, `insights.ts`'s dismissals and `setInsights`, and the assists `ai.ts` registers for the palette. So did React Aria's autocomplete (4.9 KB), whose module the search fields at startup share. The demo builds without preload lists too, so flows load pages the way the app does. Without them a part fetches its shared chunks one after another, so a Ctrl+K in the first moments after launch lost what was typed more often; the palette now keeps it as its search.

## Follow-ups

What the batch found and left for later, with the item it came up in where that's known. None of it blocked 0.14.0.

- Remote Docker engines: a remote engine's reads still open about 20 SSH sessions a minute (retro-process-spawns). Podman's remote reads go over kept connections since this batch; Docker's could do the same.
- Portability: a remote engine's column adds 21 to 37% to the check, against a 10% budget, though both checks run about three times as fast as in 0.13.0 (retro-perf-misses). Profile each remote column's own work: every service's image becomes a use and an image name on the host with the other processor, and findings that name the host are built for each column.
- Startup: 3.7 KB of what only lazy pages use shares state with code startup runs (the stats readers in `queries.ts`, Insights' dismissals, AI's registered assists, `formatCompact` and `formatDate`), and React Aria's autocomplete adds 7.2 KB (retro-startup-bundle).
- Podman's Make a Pod and Quadlet should read the container with `Purpose::Recreate`, as Update and Roll Back do (retro-image-updates).
- Ctrl+C in a sandbox's exec came up and wasn't looked into: check what it reaches.
- The cost of the stylesheet's page-wide `:has()` rules hasn't been measured.
- The MCP gateway's `docker start --attach` and Network Doctor's probe containers change the engine outside Quayside's commands, so only the engine's events end the shared container list's reuse for them (retro-engine-calls).
- Settings: grouping the Labs section's flags, the rest of C6 (retro-settings).
- Tests: `src/test/fileTypes.test.ts` doesn't await `fc.assert`. The GPUs check's "cancels a running check" fails about one run in three when the file's other tests run before it, and passes alone: Cancel reaches Activity's `cancel` with the job's id, but the demo's `job_cancel` isn't called, so the check finishes. It failed on the release workflow's macOS runner and in CI.
