# Networks and volumes that say where they came from, and live tests that leave nothing behind

Backlog id `leftovers`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | None |
| Touches | The live tests under `src-tauri/src` (`crate::live` and each `on_every_engine!` test), the Networks and Volumes lists and their detail pages, `src/lib/networks*` and `src/lib/volumes*` or their equivalents, `docs/testing.md` |

Why: on a developer's PC, the Networks page listed `quayside-containerize-live-wslc-11948_default` and `quayside-containerize-live-wslc-42368_default` beside `bridge`, which read as several default networks. They are the default networks Compose made for two runs of Quayside's own live test `containerized_node_sample_runs`: the test removes its project only when it passes, and it names the project after the process id, so every failed run leaves a network behind, and the next run's clean-up can't find it. Hash-named volumes piled up the same way. Nothing on the page said where any of them came from.

## Live tests clean up

- Every live test removes what it made (containers with their anonymous volumes, networks, named volumes, images it built, temp folders) whether it passes, fails or panics: a guard runs the clean-up after the test body and then lets a panic continue.
- Names are fixed per test and engine (`quayside-live-<test>-<engine>`), never a process id, and each test first removes what an earlier run of it left, so an interrupted run is cleaned up by the next one.
- A sweep at the start of each engine's live run removes anything named `quayside-live-*` that is more than an hour old, and logs what it removed.
- `docs/testing.md` says how a live test names and cleans up what it makes. A unit test checks that the guard runs the clean-up on a panic.

## Where a network or volume came from

- A network or volume Compose made shows its app under its name, the way `bridge` shows Built-in: "Network of the app shop" or "Volume of the app shop", the app's name linking to it. The engine's `com.docker.compose.project` label says which app; on an engine that doesn't keep labels, a name of the form `<app>_default` or `<app>_<volume>` matches an app Quayside knows.
- The parts of Quayside's cluster in containers (k3d's network, volumes and containers) say "Part of Quayside's Kubernetes cluster", linking to the Kubernetes page.
- When an app has no containers left, its row says so ("Its app has no containers"), and Remove Unused lists it.
- Remove Unused leaves out the parts of Quayside's cluster, even while the cluster is stopped. Deleting one by hand warns in its confirmation: "Quayside's Kubernetes cluster uses this network. Without it, the cluster can't start." The Kubernetes page's Repair (`kube-recovery`) makes a removed network again.
- An anonymous volume (a 64-character hex name) shows "Anonymous", with the container that made it while one exists. Its name shows as a short form with the whole name in a tooltip.
- The detail pages show the same.
- Tests: Rust tests for reading the app from labels and from names on each engine's shapes; DOM tests for the rows; a flow `e2e/flows/leftovers.mjs` over a demo scenario with an app's network, a leftover network whose app has no containers, and anonymous volumes, in every audit mode; live tests on WSL Containers, Docker and Podman showing the app comes back from each engine.

## Checks and docs

- Performance: nothing new polls; the app for each row comes from data the lists already load.
- The Networks and Volumes docs pages say what the app line and "Anonymous" mean, with current screenshots.
- One CHANGELOG entry under `## [Unreleased]`.
