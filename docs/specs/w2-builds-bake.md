# Bake, builders and build cache options

Backlog id `w2-builds-bake`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | builds |

- Bake: find `docker-bake.hcl`, `docker-bake.json` or a Compose file; read targets and groups with `docker buildx bake --print`; show them in the graph frame; run the chosen targets with step progress per target; each target joins the build history.
- Builders: create (docker-container driver with platforms, remote BuildKit over TCP or SSH, Kubernetes driver), remove, set default, bootstrap and inspect. Podman and Apple say why they have none.
- Cache, in the Build dialog's Advanced section: cache from and to (a local folder, a registry reference, inline), and BuildKit history (`buildx history` list, inspect, export and import where the CLI supports it).
- Tests: `--print` fixtures, live (a Bake sample on Docker), flows, DOM. Docs: `builds.md` (Bake, builders, cache). Shots `builds-bake`, `builders-create`. CHANGELOG.

## As built

- The backend reads what the CLIs print in `src-tauri/src/engine/`: `bake.rs` (Bake's files, `--list`, `--print`, `--metadata-file`, and `BakeProgress`, which follows BuildKit's step numbers to the target each header names, since Bake numbers steps across every target at once), `buildkit_history.rs` (`buildx history`), `builders.rs` (making, using, starting, stopping and removing builders, endpoints, the SSH check) and `build.rs` (`--builder`, `--load` and the cache flags for each engine). `src-tauri/src/buildkit/` runs them: `run.rs` reads a definition and runs it with each target as a record in the build history, `setup.rs` makes a builder as a step report like Trace a Request's, and `commands.rs` holds the 14 Tauri commands.
- Bake runs in the definition's folder, because Bake resolves relative contexts and Dockerfiles from where it runs. A builder that keeps images to itself gets `--load` from Quayside (`builders::keeps_images`, from a `buildx ls` kept 30 s), so every image a run makes lands in the engine.
- Remote BuildKit over SSH runs `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes` first (inside the distro for Docker Engine in WSL), so nothing can prompt; Buildx's own SSH helper has no BatchMode. Builders a Docker context owns (the `docker` driver) can't be stopped or removed.
- WSL Containers has Buildx in its session, but the session can't read this PC's files and `wslc build` takes no `--builder` or cache flags, so Bake, builder management, cache options and history are unsupported there with the reason. Podman reads and saves a registry cache (a repository without a tag); the rest is unsupported on Podman and Apple's containers.
- BuildKit history is read only from a builder with BuildKit 0.29 or later (`buildkit_history::unsafe_history`). Buildx lists records with a limit for `ls`, `inspect` and `export`, and an older BuildKit sorts that list with a nil slot for a record it's about to remove, which stops it ([moby/moby#52257](https://github.com/moby/moby/issues/52257)). In the live suite on GitHub's runner, Docker Engine 28.0.4 panicked in that sort and restarted during `history export` when the test ran after the Bake and builder tests; run alone, it passed. The engine's own builder before Docker Engine 29.4 is refused with that reason, and the builder picker stays so another builder can be read.
- The window: `src/pages/Bake.tsx` (a lazy route, `/builds/bake`), `src/components/BakeGraph.tsx` in the graph frame, `BakeFiles.tsx`, `BuildAdvanced.tsx` (the Build dialog's Advanced section), `BuilderCreateDialog.tsx`, `BuildkitHistory.tsx` and the extended `Builders.tsx`, over `src/lib/buildkit.ts`. Runs are kept in a store while they go, so the Bake page shows one it didn't start; the Bake files you opened are remembered in `quayside.bake.recent` (fixture `src/test/fixtures/v0.12.0/bake-recent.json`). Bake records carry `bake` and `buildkitRef` (fixtures `src-tauri/tests/fixtures/v0.12.0/build-bake.json` and `build-cache.json`).
- The MCP server has a `bake` toolset: `list_bake_targets`, and `bake_targets`, which asks first.
- Tests: `engine::bake`, `engine::buildkit_history`, `engine::builders`, `engine::build` and `buildkit::setup` unit tests over real CLI output; `buildkit::live` (Bake, builders, a remote BuildKit on 127.0.0.1 and history) on every engine; `src/test/buildkit.test.ts` and `src/test/bake.dom.test.tsx`; flows and audit routes in `e2e/flows/w2-builds-bake.mjs`. Shots `builds-bake`, `builds-bake-targets`, `builders-create`, `builders-create-steps`, `build-advanced` and `buildkit-history`.

## Performance

| Measure | Budget | Measured by |
|---|---|---|
| Idle engine calls on the Builds and Bake pages | 16 a minute visible and 2 hidden, with none of Bake's, the builders' or BuildKit history's own commands after the page opens | `src/test/perf/polling.dom.test.tsx` and, on Docker Engine, `src/test/perf/bake.polling.dom.test.tsx` |
| Following a run's output | Faster than BuildKit prints, with progress to the window at most every 120 ms, as a build's is | The `bake/route_100k_lines` bench; a run sends what changed over a Channel on the stream's 120 ms tick |
| Reading a definition | One `--list`, one `--variables` and one `--print` side by side, then one `--print` of the named targets | `bake/read_print_50_targets` and the read time `bake_runs_each_target` prints |
| Startup JavaScript | 900 KB | `scripts/check-bundle.mjs`; the Bake page is a lazy route and Create a Builder loads when it opens |

See [docs/performance.md](../performance.md#bake-builders-and-buildkit-history) for the numbers.
