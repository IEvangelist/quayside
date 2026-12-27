# Flow tests, performance guards and CI jobs

Backlog id `w0-test-perf-infra`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | e2e, workflows, demo core |

- Flow runner `e2e/flows.mjs`: serves `dist-demo` on 127.0.0.1 (through `e2e/lib/demo.mjs`, which `a11y-demo.mjs` shares), launches Chromium through `playwright-core` (the Edge or Chrome channel, or `CHROME_PATH`), and runs each flow in a fresh context with parallel workers. Options `--only`, `--headed`, `--trace` (a Playwright trace saved on failure), `--shard`, `--retries`, `--url` and `--list`. It writes JSON and JUnit reports and a Markdown summary.
- Flow files `e2e/flows/<id>.mjs` export `flows` and `a11y`. A flow has an `id`, `title`, `route`, optional `flags`, `scenario`, `policy`, `os`, `theme`, `now` and `viewport`, and `steps`: `go`, `click`, `hover`, `focus`, `type`, `fill`, `press`, `wait`, `waitFor`, `expect` (role and name, state, count, text, value, attributes), `expectUrl`, `expectIpc` (a command was called with matching arguments, since the last action), `shot` (saves an image for review), `axe`, `emit` (an app event) and `run` (a function). [docs/testing.md](../testing.md#flows) is the reference.
- Demo additions: `?flags=`, `?policy=`, `?now=` (a fixed clock for stable images), `?ipclog=1` (records every IPC call on `window.__quaysideIpc` for `expectIpc`), and scenarios declared by `demo/fixtures/features/*.ts` (`export const scenarios`), checked for duplicates and against each flow's scenario.
- First flows, in `e2e/flows/core.mjs`, over today's journeys prove the runner works: run a container, pull an image, open an app graph, trace a request, apply a Dockerfile fix, review a sandbox, approve an MCP request (and deny one with Escape), switch engines (on Windows and Linux), search the palette, change the theme.
- CI: a `flows` job (Ubuntu, demo build, the runner's self-test, the runner in two shards, artifacts on failure) with a path filter and a place in `CI passed`. A `perf` job (Ubuntu, informational) runs the benches and compares them with main's cached baseline in the summary.
- Polling budget test, `src/test/perf/polling.dom.test.tsx`: renders each route over the demo handlers with fake timers for a simulated minute, counts calls to engine-costly commands, and fails over 16 visible or 2 hidden. Live stats samples are counted apart, at most one per `STATS_INTERVAL`: an engine that answers at once, as the demo does, takes 20 a minute, where WSL Containers' slower `stats` takes about 11.
- Render budget test, `src/test/perf/render.dom.test.tsx`: React Profiler commit counts for the Containers page with 200 containers and ticking stats (one page render per sample, which React Aria's table commits twice), and for the log viewer taking 1,000 lines a second (at most two commits per batch).
- Benches, with criterion as a Rust dev-dependency (`src-tauri/benches/hot_paths.rs`, reaching private modules through `src-tauri/src/bench.rs`): parsing 100,000 mixed log lines, parsing and interpolating a large Compose file, indexing a 50,000-file layer, and running the Dockerfile checks on a 1,000-line file. Baselines go in `docs/performance.md`.
- `e2e/perf.mjs`: `--features` (sets `QUAYSIDE_FEATURES`) and `--pages`, with output keyed by feature.
- `e2e/smoke.mjs`: a second pass with `QUAYSIDE_FEATURES=all` once w0-flags-policy has landed. Whichever of the two lands second adds it.
- `docs/testing.md` for contributors: the layers, how to write a flow, and the budgets.
Tests: the runner proves itself (a failing flow fails the run; `expectIpc` matches and mismatches).
Performance: the `flows` job runs sharded; the polling test adds under 30 s to `pnpm test`.
