# Specs

One file per item in the [strategic backlog](../backlog.md#strategic-backlog). Each says why the item exists (with the issues and products behind it), then the backend, the UI, engine support, agents and the CLI, tests, the performance budget and the docs it needs. A spec is a starting point: when the code shows a better way, follow the code and update the spec in the same change.

## Definition of done

An item is done when all of these hold:

1. It works on every engine and OS that can support it. Everywhere else the action is disabled with the reason, through `capabilities()` in `src-tauri/src/engine/mod.rs` and `supportOf` in `src/lib/api.ts`.
2. If it has a flag: it's off by default, listed in **Settings** > **Labs** with what turning it on changes, lockable by managed settings, and checked in the backend, the UI, MCP and the CLI.
3. Tests:
   - Rust unit tests, and Vitest unit and DOM tests, for new behavior.
   - At least one end-to-end flow in `e2e/flows/<id>.mjs` for the main journey, plus its unsupported, empty and error states.
   - Live engine tests (`src-tauri/src/live.rs` or the module's own live tests) for anything that drives an engine.
   - A fixture under `src-tauri/tests/fixtures/<version>/` or `src/test/fixtures/<version>/` for every new persisted shape.
4. Performance: the budget in the spec is measured and met, and the measurement is named: the polling budget test, the bundle check, a bench, or `e2e/perf.mjs` with the feature on. New pages are lazy routes.
5. Demo: a handler and a scenario for every new command, so flows, screenshots and the accessibility audit run against it.
6. Accessibility: `pnpm a11y:demo` is clean for the new routes and states in all seven modes.
7. Docs: the docs page (new or updated) and its nav entry; screenshots in `website/shots/<id>.json` used with `::shot`, with Mac and Linux captures where the UI differs; `website/src/app-links.mjs` entries for UI paths; compatibility rows for engine-dependent workflows; a changelog fragment in `changes/` ([changes/README.md](../../changes/README.md)); the privacy page for new network calls or stored data; troubleshooting entries for known failures; MCP and CLI docs for new tools and subcommands; `DESIGN.md` for new UI patterns.
8. Agents: MCP tools where an agent would use the feature, in a toolset (never the core catalog) and within `CATALOG_BUDGET`. Anything that changes state goes through `src-tauri/src/mcp/confirm.rs` and `policy.rs`.
9. Safety: arguments validated in Rust, no shell strings, paths checked, secrets in the keyring, timeouts on network calls and processes, cancellation for long work.

## UX

Quayside's surface is Operate mode ([DESIGN.md](../../DESIGN.md)): state before chrome, honest capability, background by default, reversible or confirmed, keyboard first. New features reuse these patterns before inventing any:

- Step timelines with a lamp, a one-line result, evidence and a verdict banner, as Trace a Request has, for diagnosis, setup checklists, connection tests and cluster setup.
- "What will change" previews and approval cards, as the AI assists have, before anything touches the system, an engine, a distro or a file.
- Dry-run diffs, as Kubernetes edits and Dockerfile fixes have, before writes.
- The transfer progress signature for downloads and long jobs, in Activity with Cancel.
- The graph frame for dependency views, such as Bake targets and the resources of a Helm release.
- The NoResults yard for empty searches, and empty states that say what the feature does once turned on.
- The Lamp Rule everywhere, Settings rows for settings, no cards as page structure and no hero metrics.

Stencil chips (DEBUG, REMOTE, GPU, WORKTREE, PREVIEW), swimlane timelines, manifest-style fact tiles, live lamps and plain sentences saying what Quayside is about to do keep new screens in the same idiom as the rest of the app.

## Flags

A feature gets a flag when it changes the system, needs administrator rights, opens a listener or runs in the background. Flags live in **Settings** > **Labs**, are off until turned on, and can be set or locked by managed settings. Parity features ship on. Per-item opt-ins, such as one WSL distro or one backup schedule, don't get a flag of their own.

| Flag | Feature | What turning it on does |
|---|---|---|
| `resource-saver` | Resource saver | Stops idle engines in the background and starts them on demand |
| `local-domains` | Local domains and HTTPS | Listens on 127.0.0.1 and ::1, ports 80 and 443, and creates a local certificate authority you trust once |
| `mcp-gateway` | MCP gateway | Runs third-party MCP servers in sandboxes and offers their tools to agents |
| `microvm-sandboxes` | microVM sandboxes on Windows | Downloads a VM runtime of about 69 MB; needs Windows Hypervisor Platform |
| `windows-containers` | Windows containers | Downloads Docker's Windows engine and installs it as a service; asks for administrator rights once |
| `usb-devices` | USB devices | Installs usbipd-win; sharing a device asks for administrator rights once |
| `parallel-stacks` | Parallel stacks | Gives Compose files in git worktrees their own project names and host ports |
| `change-timeline` | Change timeline | Records engine events and Quayside's actions in the data folder |
| `log-alerts` | Log alert rules | Checks rules against followed logs in the background |
| `testcontainers-control` | Keep test containers and stable ports | Holds back removals from test runs and listens on loopback ports you pick |
| `local-models` | Local models | Looks for local model servers and pulls the models you choose |
| `energy` | Energy estimates | Samples power and CPU use in the background while on battery |
| `linux-machines` | Linux machines | Creates and changes WSL distros, Lima instances and Apple machines |
| `quayside-extensions` | Quayside extensions | Runs third-party extensions with the permissions you grant |
| `preview-languages` | Preview languages | Shows machine-translated languages under Appearance |
| `org-reporting` | Organization reporting | Sends a summary to your organization's collector at the endpoint its policy names |

The automatic image update check is a setting, off by default, rather than a flag.

## Performance

- Idle engine calls stay within [performance.md](../performance.md): 16 a minute with the window visible, 2 while hidden, with live stats counted apart (one sample every 3 seconds while a page shows CPU or memory). The polling budget test enforces this per route ([testing.md](../testing.md#polling)).
- Startup JavaScript stays under 900 KB (`scripts/check-bundle.mjs` in CI). New pages and heavy components load lazily.
- No polling while a feature's page is closed, except flagged background features, each with its own budget in its spec.
- Long work runs in `spawn_blocking`, streams over Channels in 100 ms batches and can be cancelled.
- Network calls have timeouts, bounded concurrency and caches with a TTL, using HEAD before GET where that saves bytes.
- Lists over 200 rows virtualize.
- A feature that adds polling, a stream or a background task measures it with `e2e/perf.mjs --features <flag>` and adds a row to `docs/performance.md`.

## Testing layers

| Layer | Tool | Where it runs |
|---|---|---|
| Unit | Rust `#[cfg(test)]`, Vitest | Locally, CI `native` and `web` |
| DOM | Testing Library | Locally, CI `web` |
| Flows | Playwright over the demo (`e2e/flows.mjs`) | Locally, CI `flows` |
| Accessibility | `e2e/a11y-demo.mjs`, seven modes | Locally, CI `a11y` |
| Live engines | `live.rs` and module live tests | Local engines; `live.yml` for Docker and Podman on Linux |
| Smoke | `e2e/smoke.mjs` on the Windows release build, again with every flag on | CI `smoke` |
| Benches | criterion | CI `perf`, informational |
| App performance | `e2e/perf.mjs` | Locally on Windows, or `app-perf.yml` on GitHub's Windows runner, before landing features with background work |

## Checks before landing

| Touched | Commands |
|---|---|
| UI | `pnpm test`, `pnpm build`, `pnpm demo:build`, `node e2e/flows.mjs --only <id>`, `pnpm a11y:demo --only <route>` |
| Rust | `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`, `cargo test --manifest-path src-tauri/Cargo.toml`, rustfmt on touched files |
| Engine behavior | The feature's live tests on the engines you have (`cargo test --lib -- --ignored <test> --test-threads=1` from `src-tauri`) |
| Docs | `pnpm site:build`, `pnpm site:shots --only <ids>`, then look at every captured image |
| Workflows | `actionlint`, `zizmor .` |
| Changelog fragments | `node scripts/changelog.mjs check` |

A branch can run the full CI suite before it lands with `gh workflow run ci.yml --ref <branch>`, and the benches with `gh workflow run bench.yml --ref <branch>`, which a change to a hot path should.

## Docs and screenshots

Screenshots come from the demo, so every visible state needs a demo scenario. Each item adds its screenshots in `website/shots/<id>.json`, references them with `::shot`, captures them with `pnpm site:shots --only <ids>` and checks each image. The site's deploy captures them again in CI. Demo fixtures for a feature go in `demo/fixtures/features/<id>.ts`, and its flows and audit routes in `e2e/flows/<id>.mjs`, so items don't edit the same shared files.
