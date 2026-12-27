# Flow tests, performance guards and CI jobs

Backlog id `w0-test-perf-infra`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | e2e, workflows, demo core |

- Flow runner `e2e/flows.mjs`: serves `dist-demo` on 127.0.0.1 (as `a11y-demo.mjs` does), launches Chromium through `playwright-core` (the Edge or Chrome channel, or `CHROME_PATH`), and runs each flow in a fresh context with parallel workers. Options `--only`, `--headed` and `--trace` (a Playwright trace saved on failure). It writes JSON and JUnit reports and a Markdown summary.
- Flow files `e2e/flows/<id>.mjs` export `flows` and `a11y`. A flow has an `id`, `title`, `route`, optional `flags`, `scenario` and `os`, and `steps`: `go`, `click`, `type`, `press`, `wait`, `waitFor`, `expect` (role and name, state, count, text), `expectUrl`, `expectIpc` (a command was called with matching arguments), `shot` (saves an image for review) and `axe`.
- Demo additions: `?flags=`, `?policy=`, `?now=` (a fixed clock for stable images), `?ipclog=1` (records every IPC call on `window.__quaysideIpc` for `expectIpc`), and scenarios read from `demo/fixtures/features/*.ts`.
- First flows over today's journeys prove the runner works: run a container, pull an image, open an app graph, trace a request, apply a Dockerfile fix, review a sandbox, approve an MCP request, switch engines, search the palette, change the theme.
- CI: a `flows` job (Ubuntu, demo build, the runner, artifacts on failure) with a path filter and a place in `CI passed`. A `perf` job (Ubuntu, informational) runs the benches and compares them with main's cached baseline in the summary.
- Polling budget test, `src/test/perf/polling.dom.test.tsx`: renders each route over the demo handlers with fake timers for a simulated minute, counts calls to engine-costly commands, and fails over 16 visible or 2 hidden.
- Render budget test: React Profiler commit counts for the Containers page with 200 containers and ticking stats (one commit per sample), and for the log viewer taking 1,000 lines a second (commits bounded by batches).
- Benches, with criterion as a Rust dev-dependency: parsing 100,000 mixed log lines, parsing and interpolating a large Compose file, indexing a 50,000-file layer, and running the Dockerfile checks on a 1,000-line file. Baselines go in `docs/performance.md`.
- `e2e/perf.mjs`: `--features` (sets `QUAYSIDE_FEATURES`) and `--pages`, with output keyed by feature.
- `e2e/smoke.mjs`: a second pass with `QUAYSIDE_FEATURES=all` once w0-flags-policy has landed. Whichever of the two lands second adds it.
- `docs/testing.md` for contributors: the layers, how to write a flow, and the budgets.
Tests: the runner proves itself (a failing flow fails the run; `expectIpc` matches and mismatches).
Performance: the `flows` job runs sharded; the polling test adds under 30 s to `pnpm test`.
