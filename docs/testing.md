# Testing

Every change is tested at the layer closest to it, and every layer runs in CI. This page is for contributors: the layers, how to write a flow, and the budgets the tests hold.

## Layers

| Layer | Tool | Run it | In CI |
|---|---|---|---|
| Unit | Rust `#[cfg(test)]`, Vitest | `cargo test --manifest-path src-tauri/Cargo.toml`, `pnpm test` | `native`, `native-macos`, `web` |
| DOM | Testing Library in jsdom (`src/test/*.dom.test.tsx`) | `pnpm test` | `web`, and `web (macos)` on macOS |
| Budgets | The polling and render budget tests (`src/test/perf/`) | `pnpm test` | `web` |
| Flows | The flow runner over the demo (`e2e/flows.mjs`) | `pnpm demo:build && pnpm flows` | `flows`, four shards |
| Accessibility | `e2e/a11y-demo.mjs`, seven modes | `pnpm demo:build && pnpm a11y:demo` | `a11y`, two to four runners per mode |
| Live engines | `src-tauri/src/live.rs` and module live tests | `cargo test --lib -- --ignored ::docker --test-threads=1` from `src-tauri/` | `live.yml`, by hand |
| Smoke | `e2e/smoke.mjs` on the Windows release build, then again with every shipped Labs flag on. CI runs each pass in a job object (`e2e/in-job.ps1`), which ends whatever Quayside leaves running and stops a pass at 9 minutes | `pnpm tauri build --no-bundle`, then `node e2e/smoke.mjs --exe src-tauri/target/release/quayside.exe` (add `--features all` for the second run) | `smoke` |
| Install | `e2e/install.mjs` with each installer on a clean runner: install, start, upgrade from the release before, uninstall | `gh workflow run install.yml --ref <branch>` | `install.yml`, weekly, by hand and after each release |
| Benches | criterion (`src-tauri/benches/hot_paths.rs`) | `pnpm bench` | `perf`, for reading only |
| App performance | `e2e/perf.mjs` on a release build | see [performance.md](performance.md#measuring) | `app-perf.yml`, by hand before landing background work |

The demo (`demo/`) is the real UI with its backend replaced by fixtures in `demo/fixtures`. Flows, the accessibility audit, the budget tests and the docs screenshots all run on it, so a new command needs a fixture before any of them can reach the page that calls it.

## CI

`ci.yml` runs the jobs a change needs side by side, and `CI passed` fails when any of them fails. The slow layers are split across runners so no single job holds a run up:

| Job | Runners | Each runs |
|---|---|---|
| `native` | Windows, Ubuntu | clippy, then `cargo test` |
| `native-macos` | macOS, three parts | clippy; the libraries' unit tests (`cargo test --lib`); or the app's other tests (`--bins --test '*'`, then `--doc`) and opening the app for 20 seconds. Each part compiles the main crate once, where one `cargo test` compiled it twice at the same time. |
| `web (macos)` | macOS | the DOM tests (`vitest run .dom.test`) |
| `flows` | Ubuntu, four shards | `node e2e/flows.mjs --shard <n>/4` |
| `a11y` | Ubuntu, two per mode | `node e2e/a11y-demo.mjs --modes <mode> --shard <n>/2` |
| `changelog` | Ubuntu | `node scripts/changelog.mjs check` ([releasing.md](releasing.md#changelog-fragments)) |

Before the split, the median green run on 29 and 30 December took 46 minutes, and its longest job was the macOS one at 40, about 30 of them compiling the tests. Split, a run on 30 December took 29 minutes: the macOS parts 8, 14 and 3.5, the slowest accessibility runner 12.5 and the flows shards 5 to 7. The smoke test, a release build on Windows, is now the longest job, at 25 to 29 minutes.

## Flows

A flow is a journey a person takes through the app, written as steps, each checked as it runs. Flows live in `e2e/flows/<id>.mjs`, one file per spec in [docs/specs](specs/), and `e2e/flows/core.mjs` covers what Quayside did before the backlog. A file exports `flows`, and optionally `a11y`: extra routes for the accessibility audit, in the shape of `ROUTES` in `e2e/a11y-demo.mjs`.

```js
export const flows = [
  {
    id: "pull-image",
    title: "Find an image by searching and pull it",
    route: "#/images",
    steps: [
      { press: "Control+Shift+D" },
      { expect: { role: "dialog", name: "Pull an Image" } },
      { type: "redis", into: { role: "textbox", name: "Image" } },
      { click: { role: "option", name: /^library\/redis Official/ } },
      { click: { role: "button", name: "Pull library/redis:latest" } },
      { expectIpc: { cmd: "image_pull", args: { reference: "library/redis:latest" } } },
      { expect: { role: "alertdialog", name: "Pulled library/redis:latest" }, timeout: 20_000 },
      { shot: "pulled" },
    ],
  },
];
```

Cover the main journey, then the states around it: the feature off, an engine that can't do it, nothing to show, and a failure. Each of those is usually a scenario (see below) and a short flow of its own.

### A flow

| Key | Required | What it does |
|---|---|---|
| `id` | yes | Kebab-case, unique across every file. `--only` matches it. |
| `title` | yes | What the person does, as a sentence. |
| `route` | yes | Where it starts, such as `#/containers` or `?scenario=welcome#/`. |
| `scenario` | | A demo scenario, such as `sandboxes`. |
| `flags` | | Labs flags turned on, as a list of ids, or `"all"`. |
| `policy` | | A managed policy: a fixture's name for one, or the policy as an object. |
| `os` | | `windows` (the default), `mac` or `linux`. |
| `theme` | | `light` (the default) or `dark`. |
| `now` | | Where the clock starts, an ISO time. Flows start at 2026-12-21T16:30:00Z unless they set it; `null` uses the real clock. |
| `viewport` | | `{ width, height }`, 1280x800 by default. Use 960x640 to check the smallest window. |
| `query` | | Any other demo switch, as `{ name: value }`. |
| `timeout` | | Milliseconds for the whole flow, 60,000 by default. |
| `ignoreErrors` | | Strings or patterns for page errors this flow expects. |
| `skip` | | Why the flow doesn't run yet. It's reported as skipped. |

### Targets

A step names what it acts on with a target. Prefer roles and names, as a person or a screen reader finds them, over CSS.

| Target | Finds |
|---|---|
| `{ role: "button", name: "Run" }` | By role and accessible name. A string name matches part of the name; add `exact: true` for all of it, or use a pattern such as `/^Run/`. |
| `{ text: "Pulled" }` | By visible text. |
| `{ label: "Name" }` | A field by its label. |
| `{ placeholder: "Search" }` | A field by its placeholder. |
| `{ css: ".trace" }`, or the string `".trace"` | By CSS selector. |
| `{ testId: "graph" }` | By `data-testid`. |

Any target can add `hasText` (only matches containing that text, for elements without a name, such as list items), `within` (another target to look inside) and `nth` (a number from 0, or `"last"`). When several elements match, a step acts on the first visible one, and with a dialog open, on the dialog's own: `{ click: { role: "button", name: "Close" } }` closes the dialog rather than reaching for the title bar's Close behind it.

### Steps

Each step is an object with one step key and its options. A step fails after its timeout: 10 seconds for actions and 5 for expectations, or `timeout` in milliseconds.

| Step | Example | Options |
|---|---|---|
| `go` | `{ go: "#/images" }` | A route starting with `?` reloads the demo with those switches. |
| `click` | `{ click: { role: "button", name: "Stop" } }` | `button` (`"right"`), `modifiers`, `double`, `force` |
| `hover`, `focus` | `{ hover: { role: "row", name: /shop-web-1/ } }` | |
| `type` | `{ type: "redis", into: { label: "Image" } }` | Without `into`, types into whatever has focus. `delay` between keys. |
| `fill` | `{ fill: { label: "Name" }, value: "web" }` | Replaces a field's text in one go. |
| `press` | `{ press: "Control+K" }` | `on`: a target to press it on. |
| `wait` | `{ wait: 300 }` | Milliseconds. Prefer `waitFor` or `expect`, which wait for exactly what you need. |
| `waitFor` | `{ waitFor: ".graph-canvas" }` | `state`: `visible` (default), `hidden`, `attached`, `detached`; `text`, as for `expect` |
| `expect` | `{ expect: { role: "row" }, count: 6 }` | `state`, `count` (a number or `{ min, max }`), `text`, `value`, `attr` |
| `expectUrl` | `{ expectUrl: "#/apps/shop" }` | A route without a query matches any query. A pattern also works. |
| `expectIpc` | `{ expectIpc: { cmd: "image_pull", args: { reference: "redis" } } }` | `count` |
| `shot` | `{ shot: "review" }` | `of`: a target to capture alone; `full`: the whole page. |
| `axe` | `{ axe: { include: "[role=dialog]" } }` | `include`, `exclude` (CSS), `disable` (rule ids) |
| `emit` | `{ emit: "mcp://confirm-closed", payload: 7 }` | Sends an app event, as the backend would. |
| `run` | `{ run: ({ page }) => page.setViewportSize({ width: 960, height: 640 }), title: "Shrink the window" }` | A function for anything the other steps can't do. |

`expect` retries until it holds or times out. With no options it waits for the target to be visible. `state` is one of `visible`, `hidden`, `attached`, `detached`, `enabled`, `disabled`, `checked`, `unchecked`, `focused`, `editable`, `readonly`, `expanded`, `collapsed`, `selected` and `pressed`. `text` matches part of the element's text, or a pattern, and with several matches on screen, the step is about the one that reads it; `value` is a field's value; `attr` maps attribute names to values (`null` for absent). Options can also sit inside the target, so `{ expect: { role: "radio", name: "Preview", count: 0 } }` reads the same as `{ expect: { role: "radio", name: "Preview" }, count: 0 }`; `text` there is the target itself only when nothing else names one, so `{ waitFor: { role: "alert", text: "isn't supported" } }` waits for the alert to say so.

`expectIpc` checks the commands the UI sent to the backend, from the demo's IPC log. It looks at calls made since the last step that does something (`go`, `click`, `hover`, `focus`, `type`, `fill`, `press`, `emit` or `run`), so it tests what that step caused. `args` matches the arguments it names and ignores the rest; a value can be exact, a pattern, or a function that returns whether it fits. Without `count`, one matching call is enough. `count: 0` asserts nothing matching was called; any other count must match exactly.

`shot` saves an image to `e2e/_flows/shots/<flow id>/` for a person to look at. Nothing compares them, so add one at each state worth reviewing. A fixed clock and no animation keep them the same between runs.

The runner also fails a flow when the page throws, when the UI calls a command no fixture answers, when the view crashes, when the flow names a scenario the demo doesn't know, and when the demo can't use a switch the flow set, such as a `policy` no fixture defines or a `now` that isn't a time.

### Running them

```powershell
pnpm demo:build                                  # after changing the app or the demo
pnpm flows                                       # every flow, four at a time
pnpm flows --only pull-image,core                # by flow id or file id; part of an id also matches
pnpm flows --only pull-image --headed --slowmo 300   # watch it, one step at a time
pnpm flows --only pull-image --trace             # keep a Playwright trace when it fails
pnpm flows --url http://localhost:1430/          # against pnpm demo:dev, without rebuilding
pnpm flows --list                                # what would run
```

`--shard 1/4` runs one share, as CI does, and `--retries 1` tries a failed flow again, reporting it as flaky when the retry passes. Results go to `e2e/_flows/`: `report.json`, `junit.xml`, `summary.md`, a screenshot of each failure in `failures/`, traces in `traces/` and the `shot` images in `shots/`. The server and the browser stay on 127.0.0.1.

A failure names the step, says what it expected and what the page had, and lists the last commands the UI sent:

```text
✗ Review what a sandbox can reach, cancel, then approve and start it [review-sandbox] in e2e/flows/core.mjs
    Step 13 of 14: expect listitem with text "untrusted-pr" to read "Running"
    Expected listitem with text "untrusted-pr" to read "Running", but it reads "untrusted-pr docker.io/library/python:3.13-slim gVisor (runsc) No network 1 folder Stopped".
    At #/sandboxes
    Last IPC calls:
      - sandbox_start { engine: "docker", id: "5e6f7a8b", approve: "1c9d3edeaaed6df527c91d089481adcf" }
      - sandboxes_list { engine: "docker" }
    Screenshot: e2e/_flows/failures/review-sandbox.png
    Run it again: node e2e/flows.mjs --only review-sandbox --headed
```

A target that isn't there lists what is ("No button "Pull" after 10 s. Visible buttons: "Back", "Forward", "Pull Image", …"), and an `expectIpc` that doesn't match shows each call to that command and where its arguments differ ("action is "stop", not "start").

`pnpm flows --self-test` runs `e2e/flows-selftest.mjs`, flows built to fail in known ways, and passes only when the runner catches each one with the right message. CI runs it before the real flows.

## Demo switches and scenarios

The demo reads these from its URL (`demo/fixtures/params.ts`). Flows set them from their keys; screenshots and audit routes write them into the route.

| Switch | Effect |
|---|---|
| `?scenario=<id>` | A prepared state, such as `welcome` (no engine chosen) or `long` (every name very long). |
| `?os=mac`, `?os=linux` | The Mac or Linux app. |
| `?flags=a,b`, `?flags=all` | Labs flags on from the start. Fixtures ask with `flagOn(id)`. |
| `?policy=<name>`, `?policy=<JSON>` | A managed policy, by a fixture's name for it (`org`, `org-labs`, `org-signed` and `typo` in `demo/fixtures/policy.ts`, `hide-labs` in `demo/fixtures/features/w0-flags-policy.ts`) or spelled out. Fixtures read it with `rawPolicy()` or `policySection()` from `demo/fixtures/policy.ts`, and a feature lays it over a command another file answers with `wraps` |
| `?now=<ISO time>` | The clock starts there and runs on (`demo/fixtures/clock.ts`). |
| `?engine=<kind>` | The engine the demo starts on, ready: `wslc`, `docker`, `podman` or `apple`, or `windows` with `?flags=windows-containers`. `?engine=podman` brings pods, secrets and systemd units (`demo/fixtures/features/w2-podman-extras.ts`), and `?engine=windows` Windows containers and images (`demo/fixtures/features/w3-windows-containers.ts`). |
| `?ipclog=1` | Every IPC call is kept on `window.__quaysideIpc`, which `expectIpc` reads. |

Fixtures read switches from `params.ts` rather than the URL, so there's one parser. A switch the demo can't use goes on `window.__quaysideDemo.problems` through `problem()`, and a flow fails on it before its first step.

A feature's fixtures go in `demo/fixtures/features/<id>.ts`, exporting `handlers` and, when it adds any, `scenarios`: each scenario's id and what it shows. Scenario ids start with the feature's id. A handler reads the active one as `scenario` from `demo/fixtures/world.ts`. `src/test/demo.test.ts` fails when two files answer the same command or claim the same scenario, and a flow that names a scenario nobody declared fails before its first step, listing the ones that exist. A file that exports no `scenarios` has any `<id>-<state>` scenario taken as its own, unchecked, so declare them to have typos caught.

```ts
import { scenario } from "../world";
import { flagOn } from "../params";

export const scenarios = { "resource-saver-asleep": "Resource saver has stopped the idle engine" };

export const handlers = {
  resource_saver_status: () => ({ enabled: flagOn("resource-saver"), asleep: scenario === "resource-saver-asleep" }),
};
```

## Policy templates

`src-tauri/src/org/it.rs` writes the Group Policy templates, the macOS profile, the Linux policy file and the MSI's properties from the policy's keys and every shipped Labs flag. `org::it::tests::the_templates_match_the_golden_files` holds them to `src-tauri/tests/golden/policy/` and to `src-tauri/windows/QuaysidePolicy.wxs`, the fragment the MSI is built with. Shipping a flag or adding a policy key changes them: run `QUAYSIDE_GOLDEN=update cargo test --lib org::it` from `src-tauri/`, read the diff and commit the files with the change.

## Docker clients

`src-tauri/src/dockerapi/clients.rs` runs the docker CLI and the `probe` in each Testcontainers sample against Quayside's pipe on Windows, once for every way of writing the pipe's address and once in a test's trace, and keeps what each client read and carried in `src-tauri/tests/golden/docker-clients.json`. The table in `website/content/docs/docker-api.md` and Settings' Copy for popover are tested against that file. A client whose toolchain isn't installed is skipped; `live.yml`'s `windows` job installs them all. When a client's version or a probe changes, run `QUAYSIDE_GOLDEN=update cargo test --lib -- --ignored dockerapi::clients::windows --test-threads=1` from `src-tauri/`, read the diff, and change the docs' table to match.

## Install checks

[`install.yml`](../.github/workflows/install.yml) installs each installer on a clean GitHub runner, starts Quayside and asks it through `quayside mcp` which version is running, upgrades it from the release before as the updater would, and uninstalls it. What uninstalling leaves has to be exactly what the Uninstall section of the [install docs](../website/content/docs/install.md#remove-your-settings-and-data) removes: the check runs that section's command for its OS and fails on anything named after Quayside that's still there. [releasing.md](releasing.md#install-checks) has each step and how to run it.

## Live tests

Live tests drive a real engine: this computer's when you run them, and the runners' in [`live.yml`](../.github/workflows/live.yml). They leave nothing behind, whether they pass, fail or panic.

- `on_every_engine!` in `src-tauri/src/live.rs` makes each test once per engine and runs it through `run_test`, which removes what an earlier run of the test left, runs it, removes what it made, then lets a panic go on. `live::tests::the_guard_cleans_up_after_a_panic_then_lets_the_panic_go_on` holds it to that.
- A test names everything it makes from `live::name()`, `quayside-live-<test>-<engine>`, which is the same on every run: `live::named("data")` for a second thing, `live::temp_dir("build")` for a folder, and `live::app_fixture(path, &live::name())` for a copy of a Compose fixture with the test's own project name. Never use a process id in a name, since the next run can't find what it names.
- The clean-up removes the engine's containers (with their anonymous volumes), Compose apps, Podman pods, networks, volumes and images named from the test, and its temp folders. Something Quayside or a tool names, such as k3d's nodes, is registered with `live::claim(&b, Made::...)` before it's made, or `live::made(...)` after. A test that uses two engines at once runs through `run_test_between`.
- Before the first test on each engine, a sweep removes anything named `quayside-live-*` that's more than an hour old, and what earlier versions of the tests left (`quayside-<area>-live-*`), and logs each thing it removes. The hour keeps a run going on elsewhere safe.
- A test never removes what it didn't make. The `prune` test removes everything unused on the engine, so it runs on CI, or locally with `QUAYSIDE_LIVE_PRUNE=1`.

[`live.yml`](../.github/workflows/live.yml) runs the live tests on a runner's Docker or Podman in two jobs side by side: the Kubernetes tests (`kube::` in the name), which make Quayside's own k3d cluster on the engine, and the rest of the suite. With `-f cluster=kind` or `-f cluster=minikube` it makes that cluster instead and runs only the Kubernetes tests against it. The NuGet, npm and Maven packages the Testcontainers samples download are cached between runs; a branch's first run restores main's copy when there is one. Each job stops its tests at 100 minutes (60 for the Kubernetes tests), inside the job's own limit, and its summary then says that the suite hit the limit and which test was running. A suite that stopped for another reason says that instead.

## The live suite on a Mac

GitHub's macOS runners can't run Docker or Podman, so the [live engine suite](compatibility.md#running-the-live-suite) runs on a real Mac by hand ([#52](https://github.com/IEvangelist/quayside/issues/52)). It needs a Mac with Apple silicon or Intel, macOS 11 or later, and an engine you already use.

1. Install [rustup](https://rustup.rs), Node 24 and pnpm, clone Quayside and run `pnpm install --frozen-lockfile`.
2. Start one engine. Docker comes through a `docker` context: Colima, OrbStack, Docker Desktop or Rancher Desktop. `docker context ls` marks the one Quayside uses. Podman needs a machine: `podman machine init`, then `podman machine start`.
3. Run that engine's tests from `src-tauri`, one at a time:

   ```sh
   cd src-tauri
   QUAYSIDE_LIVE_STRICT=1 cargo test --lib -- --ignored ::docker --test-threads=1
   QUAYSIDE_LIVE_STRICT=1 cargo test --lib -- --ignored ::podman --test-threads=1
   ```

   `QUAYSIDE_LIVE_STRICT=1` fails a run that finds no engine, where the suite would otherwise skip it. The tests pull the small images they need and remove what they create. The suite starts a stopped Podman machine itself, the way **Start** in the app does, but not a stopped Docker context: start Colima or the app first.
4. Try **Start** in the app, which hasn't run on a Mac yet. Stop the engine (`colima stop`, quit OrbStack, Docker Desktop or Rancher Desktop, or `podman machine stop`), start Quayside from source with `pnpm tauri dev`, and choose **Start** on the Welcome page. Quayside should start the engine and connect to it with nothing else from you. Do this once for Colima and once for one of the apps.
5. Write down what ran: the Mac and its macOS version, each engine and its version, how many tests passed and how long they took. Put the results in the Platforms table in [compatibility.md](compatibility.md#platforms), and open an issue for each failure with the test's output.

Installing, upgrading and removing the DMG need no Mac of your own: the install checks cover them on GitHub's Apple silicon and Intel runners.

## Budgets

The numbers come from [performance.md](performance.md), and each has a test that fails when a change breaks it.

### Polling

`src/test/perf/polling.dom.test.tsx` renders the whole app over the demo's fixtures with fake timers, opens every page and the tabs that poll, and sits on each for a simulated minute with the window showing, then another with it hidden, then a third with live updates paused, when it may read nothing at all. It counts the IPC calls that reach an engine or a cluster: any command that takes an `engine` argument, every `kube_*` command, and `engines_detect`, except the few that read only Quayside's own records (listed in the test). The budget is 16 a minute while showing and 2 while hidden. Live stats are counted apart: a page showing CPU or memory takes one sample every 3 seconds, so up to 20 a minute.

On each page the test also brings the window back to the front once, and holds what that reads to 1 engine call (`FOCUS_BUDGET`). It counts container lists too: the commands in `LIST_USERS` each list the engine's containers, and the backend answers every one that asks within 2 seconds of a list with that list (`src-tauri/src/engine/shared.rs`), so calls that close together count once. Apps and Sandboxes are held to 4 lists a minute (`LIST_BUDGET`). While a page settles, an image event moves the containers poll off the other timers' beat, as engine events do when Quayside runs, so lists that line up only because the fake clock started every timer together don't pass. `src/test/settlingPoll.dom.test.tsx` holds a container in a crash loop to 6 lists a minute after its first 30 seconds.

A failure names the route and each command's count:

```text
/apps: 40 engine calls a minute while showing, besides stats (apps_list ×30, kube_apps ×6, containers_list ×4); the budget is 16
```

`QUAYSIDE_POLLING_REPORT=1 npx vitest run src/test/perf/polling.dom.test.tsx --silent=false` prints every route's counts. A new page goes in the test's `ROUTES`. The test takes about a minute on CI. Pages that show only on one engine get a test of their own over that engine's demo world, as `src/test/perf/podmanPolling.dom.test.tsx` does for Podman's (`?engine=podman`).

The same test counts reads of Quayside's own call log (`diagnostics_calls`), which reach no engine but run on every page: the status bar's recent log reads it once every 15 seconds, Diagnostics every 3, and nothing reads it while the window is hidden or live updates are paused. `src/test/diagnostics.dom.test.tsx` checks the same while the window is in the tray or minimized, where WebView2 still calls the page visible.

`src/test/perf/resting.dom.test.tsx` opens the same pages, read from that `ROUTES`, while [Resource saver](../website/content/docs/engines.md#resource-saver) rests the engine, and fails when any of them reaches it. The window holds a resting engine's reads and wakes it for anything else, so a new command that only reads the engine goes in `READS` in `src/lib/resourceSaver.ts`, and one that reads only Quayside's own records in `OWN`; otherwise opening its page wakes the engine.

### Rendering

`src/test/perf/render.dom.test.tsx` counts React commits with a Profiler, and the rows React Aria builds by counting the calls a row makes to build itself and fill in its cells. A stats sample on the Containers page with 200 containers builds no row and fills in no cells: the CPU and memory cells follow the sample on their own, so the page commits once per sample. The page renders again for other reasons, such as its engine's status or a list refresh (its spinner showing, then gone), and those renders build no rows either, since every row's container is the same object as before. On the Volumes page, selecting volumes renders the page and the table again and fills in no row's cells. The log viewer, fed 1,000 lines a second in 100 ms batches, commits at most once per batch: following the newest line writes the scroll position without a render. Following a line at a time, with 1,000 lines held or 50,000 (the cap, so each line also drops the oldest), renders that line's row and the level counts, and no other row, the query field, Saved or the toolbar; the test counts the components that rendered with a React DevTools hook it installs before React loads. The Volumes page with 200 volumes doesn't commit at all while a bulk confirmation opens over it, counted from the moment the engine says which volumes are in use: a dialog writes to `<html>`'s style, and a table that took that for a new text size rendered every row again.

A table past 120 rows renders only the rows in view (`TableFrame`'s `rows` in `src/lib/list.tsx`). `src/test/longTables.dom.test.tsx` holds the Volumes page with 501 volumes to that: fewer than 40 rows in the page, `aria-rowcount` and `aria-rowindex` on the table and its rows, End and Home reaching rows that weren't in the page, and Select All and sorting covering every row. React Aria's virtualizer renders every row in a test unless elements have a size, so the test gives table frames one. The `tables` flows (`e2e/flows/tables.mjs`) do the same in the demo's production build, and `tables-volumes-long` prints how long Volumes takes to show its 501 rows and the page's JavaScript heap after a forced collection. It fails past 60 MB, and past 2 seconds rather than the 500 ms budget, since hosted runners are uneven.

The `dialogs-bulk-many` flow opens the confirmation for 501 volumes in the demo, fails unless every row is in the dialog when it arrives, and prints how long it took to show after its rows were known. Hosted runners are too uneven to hold that to a frame, so it fails only past 2 seconds.

`src/test/perf/templatesRender.dom.test.tsx` gives the Templates page 500 templates. A keystroke in its filter box commits the page at most three times (the text and React Aria's state for the field, with one to spare for a busy machine), and the address catches up once typing pauses for 300 ms, in at most two commits that render no rows, since the list's filters don't depend on `q` in the address. A filter change commits at most twice. Rows that stay on screen don't render again, so narrowing the list or sorting the one list again renders no rows, and filtering the catalog itself takes well under a millisecond.

`src/test/perf/jobProgress.dom.test.tsx` renders the whole app on Containers with live updates paused, starts an agent's pull and sends 50 progress reports, 10 a second. It counts the components each report renders with React DevTools' hook (`src/test/perf/renderCount.ts`): the status bar's job chip, the Activity panel while it's open, and nothing else. A failure names every other component and how often it rendered, such as `{ NavItem: 1000, Sidebar: 50, ContainersPage: 50 }`. In the panel, a report renders its own job's row and none of the others. Clocks that tick between reports, such as a job's running time, aren't counted. Components read jobs through `useJobs(select)` in `src/lib/activity.tsx`, which renders them again only when what `select` returns changes; `useActivity()` returns actions that never change. To count renders for another budget, install `renderCount.ts` in `vi.hoisted` before React loads, `start` it with the components a change may render, and `stop` returns each render with the innermost of those it happened in.

Settings is counted in section hooks, since each section builds itself in a component of its own (`src/pages/Settings.tsx`). In `render.dom.test.tsx`, opening Developer tools runs none of another group's hooks, new data for Test sessions runs that section's hook and no other, and the side list following the scroll runs none. The `settings-groups-open` flow (`e2e/flows/retro-settings.mjs`) opens each group again after a first visit, twice, and prints the faster time to its heading, failing only past a second for the same reason as the bulk dialog's.

### Startup and bundle

Startup JavaScript stays under 900 KB: `scripts/check-bundle.mjs` fails the `web` job past it, and the summary shows what a change adds against main. It counts the page's module script and every file that script imports statically, and says how much of the entry only lazy pages use ([performance.md](performance.md#startup-javascript)). New pages are lazy routes, and a helper only pages call goes in a file of its own rather than beside code startup runs.

Each install check fails when Quayside takes more than 30 seconds from starting to its MCP server answering, on every runner it checks. The times it measures are in [performance.md](performance.md#installing-and-starting).

### Benches

`pnpm bench` (`cargo bench --manifest-path src-tauri/Cargo.toml --bench hot_paths`) times the code that runs on a user's data, on generated inputs: 100,000 mixed log lines through the log reader, and again through a follow that reads them all within one tick, a 200-service Compose file parsed and interpolated, a 50,000-file layer indexed, every Dockerfile check on a 1,000-line file, and Resource saver's idle clock through 10,000 engine events and Docker API requests. Baselines are in [performance.md](performance.md#benches). CI's `perf` job (`bench.yml`) runs them on every change to `src-tauri/` in a pull request and on every push to main that changes it, and adds a table to the run's summary comparing each with main's last run; `gh workflow run bench.yml --ref <branch>` runs them for a branch. Hosted runners differ in speed, and that moves every bench together: two runs of the same code were 18 to 27% apart. So the table takes the benches' median change out and points out one that moved 10% or more on its own. It never fails a change: a bench it points out is a reason to measure locally. `bench::*` in `src-tauri/src/bench.rs` reaches the hot paths that live in private modules.

### Features with background work

A feature that polls, streams or works in the background measures the release build with its flag on and off, and adds a row to [performance.md](performance.md):

```powershell
pnpm tauri build -- --no-bundle
node e2e/perf.mjs --exe src-tauri/target/release/quayside.exe --idle 60 --pages containers,apps --out perf.json
node e2e/perf.mjs --exe src-tauri/target/release/quayside.exe --idle 60 --pages containers,apps --out perf.json --features resource-saver
```

`--features` sets `QUAYSIDE_FEATURES` for the app. Each run is kept in `perf.json` under its features (`none` without the flag), and the second run prints how each page changed against the first.

A PC that's busy with other work skews these numbers, and running a second Quayside hands it to the one already open, so the same measurement also runs on GitHub's Windows runner: `gh workflow run app-perf.yml --ref <branch>`, with `-f features=<flag>` for one flag instead of all of them. It builds the release as the smoke job does, starts a Compose app of Windows containers on the runner's Docker (`e2e/perf-app`), measures with no flag and with the flags on, and puts both tables and the change between them in the job summary.
