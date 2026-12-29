# Portability for remote engines and single containers

Backlog id `portability-remote`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [Will this app run on that engine?](w2-portability.md), [Remote engines over SSH](w2-remote-engines.md), [Windows containers as a fifth engine](w3-windows-containers.md) |
| Touches | `portability/` (facts, subject, mod), the engine switcher's ask, container details, Move |

Why: the portability report checks an app or a container against the engines on this computer, from a table of facts per engine kind. It leaves out three things:

- A remote engine. Switching to one never asks first, even when the app can't run there, because the facts don't model another host. Remote engines refuse a Compose project with bind sources on this computer only at `up`, and nothing says beforehand that published ports open on the remote host, or that its architecture or GPUs differ.
- A container on its own. Containers have no Portability tab; only Move and the MCP tool `get_portability` check them.
- Podman's sysctls. Podman's `inspect` has no sysctls, so that row reads *Not checked* for every Podman container.

## A remote engine as a target

- The report gains a column for each remote engine the user added, after this computer's engines, headed with its name and host. Its verdicts are its kind's (Docker Engine or Podman) worked out for the remote host: OS and architecture, rootless or not, cgroup version, runtimes and GPUs, read from `docker info` or `podman info` over the engine's connection. Read them when the engine is added or tested and keep them in `remote-engines.json`; a check makes no SSH call.
- Rows only a remote engine has:
  - Bind mounts from this computer, and Compose `secrets:` and `configs:` with a `file:` source: a blocker, since the folder or file isn't on the host. The fix says to use a named volume, or a path on the host. This is the refusal `up` gives today, said before you switch.
  - Published ports: they open on the host (`build-box:8080`), not on this computer. A note rather than a blocker; it names the host and port.
  - Images without the host's platform: a blocker, as Apple's column is for images without `linux/arm64`.
  - GPU requests: a blocker unless the host's `info` lists the NVIDIA runtime or CDI devices.
  - The Docker socket, host networking, host PID and devices: they act on the remote host. A note says so.
- Switching to a remote engine with an open app that has blockers there asks first, as switching between local engines does. Move to a remote engine shows each app's and container's verdict.
- A remote engine Quayside hasn't reached since it was added shows *Not checked* for the rows that need its `info`, with Test Connection.
- MCP `get_portability` and `quayside check --engine <remote name>` take a remote engine's name.

## A container's Portability tab

- Container details get the Portability tab apps have, with the same table and verdicts, from the container's `inspect`.
- Fixes for a container can't edit a file. Where Duplicate (container ops) can apply the fix (ports on 127.0.0.1, a refused option taken out, a restart policy), the fix is **Duplicate with This Changed**, which opens the Duplicate dialog with the change filled in. Otherwise the finding explains what to change when the container is made again.
- The tab loads with container details, like the app's.

## Podman's sysctls

- Read a Podman container's sysctls from Podman's Docker-compatible API (`GET /containers/{id}/json`, `HostConfig.Sysctls`) where its own `inspect` leaves them out, or from `Config.CreateCommand`'s `--sysctl` flags when the API isn't served. Settle the row from that; keep *Not checked* only when neither is available.

## Tests

- Rust: facts for a remote Docker Engine on Linux x86-64 and arm64, and for rootless remote Podman, from recorded `info` output; the remote-only rows against Compose fixtures in `src-tauri/tests/fixtures/portability` (a local bind, a `secrets: file:`, a published port, an amd64-only image on an arm64 host, a GPU request on a host without a runtime). A v0.12.0 `remote-engines.json` without the stored facts still loads, and its column says *Not checked* until the next test. Podman sysctls from a recorded compat API response and from a `CreateCommand`.
- The facts table in compatibility.md gains the remote rows; the test that keeps the two the same covers them.
- Vitest and DOM: the switch-ask for a remote engine, the container tab, Duplicate with This Changed prefilled.
- Flows `e2e/flows/portability-remote.mjs`: switch to a remote engine with an app that binds a local folder (asks, names the folder), a container's tab with a fix through Duplicate, the remote column before the engine was tested, and an app with nothing in the way (no ask). a11y routes for the new states.
- Live: `portability::live::portability_facts_hold` against a remote engine. On CI, `live.yml` can reach the runner's own engine over SSH to 127.0.0.1 if the remote engines live tests already do so; otherwise run it on this PC against a remote engine at 127.0.0.1 only if one already exists, and say which ran.

## Performance

| Measure | Budget |
|---|---|
| A check with remote columns | No SSH or engine call; within 10% of `portability/check_200_services` |
| Reading a remote engine's facts | Once per add or test, one `info` call |
| Container details | The tab loads lazily; no added calls until it opens |

## Docs

- [app-details.md](../../website/content/docs/app-details.md) and [container-details.md](../../website/content/docs/container-details.md): the remote columns and the container tab.
- [engines.md](../../website/content/docs/engines.md#remote-engines): what doesn't carry over to a remote engine, and the ask when you switch.
- [command-line.md](../../website/content/docs/command-line.md) and [mcp-server.md](../../website/content/docs/mcp-server.md): `--engine` with a remote engine's name.
- [compatibility.md](../compatibility.md): the new rows.
- Shots: `container-portability` and `switch-ask-remote`, light and dark. `CHANGELOG.md` under Unreleased.

## As built

- Host facts: `engine::remote::info` reads one `docker info` or `podman info` in the connection test's Version step, after the version, and Podman's socket comes from the same JSON. `remote-engines.json` keeps them as `facts` on every saved engine with the same connection (kind, host, user, port and sign-in); a file from before has none, and that engine's column says *Not checked* until its next test (`tests/fixtures/v0.12.1/remote-engines-facts.json`). Recorded `info` from Docker 29.10 (x64, with NVIDIA's runtime, with a CDI device, and arm64) and Podman 5 (rootful and rootless) is in `src-tauri/tests/fixtures/remote-info`.
- The report: `Report.columns` lists `wslc`, `docker`, `podman` and `apple`, then `remote:<id>` for each remote engine, and each `EngineReport` has its `id` and, for a remote engine, `remote` (its id, name, label and what the test read). `facts::Fact.remote` says what a remote engine does with each fact: its kind's cell on Linux, one verdict on any host, or one worked out from the host's facts. The rows `local-bind`, `ports-on-host`, `image-platform` and `build-here` show in remote columns only, and `ports` without an address folds into published ports there.
- Compose `secrets:` and `configs:` with a `file:` source work on a remote engine: Quayside reads the file here and copies it into the container (`apps::file_archive`). They're no blocker there, unlike the first draft above.
- A finding's title names what it mounts when one service mounts folders from this computer, so the question before switching names them. A finding about more than eight services names seven and counts the rest, and gives six of its services' sentences.
- Images: on a host whose processor isn't this computer's, each image is checked against what **Check Images** (`portability_image_platforms`: up to 64 images, 4 at a time, 20 s each) last read from its registry, kept in memory for an hour. An image nobody has checked says *Not checked*, and services that build their image aren't checked.
- Podman's sysctls: Podman 5.8.9's Docker-compatible API (`GET /containers/{id}/json`) has no `HostConfig.Sysctls`, even for a container it made with them, and `podman inspect` has none either (recorded in `src-tauri/tests/fixtures/container-ops/podman-5.8.9-*`). Quayside reads `Config.CreateCommand`'s `--sysctl` flags instead; a container made through the API keeps no command, so it stays *Not checked*, and no API call was added.
- A container's tab: `container_portability(engine, id, detected)` inspects the container once, when the tab (`src/components/ContainerPortability.tsx`, loaded with it) opens. A finding Duplicate can fix has `duplicate` ids (`loopback`, `drop:<setting>`, `restart:<policy>`), which `DuplicateRequest.changes` carries and `engine::ops::duplicate::apply_changes` applies, refusing any other.
- `useAskBeforeSwitch` takes `{ remote, name }` and compares columns, so the switcher's remote cards and the palette ask before `remote_engine_select`.
- Move: `move_plan(engine, remote)` and `MoveRequest.sourceRemote` and `targetRemote` reach a remote engine through its endpoint (`migrate::reach`), and let it go after the move unless it's in use. `move_volume_sizes` counts the volumes, two at a time, for the confirmation's Over SSH list. `/move?from=` and `?to=` take an engine's id or `remote:<id>`: `moveAsk` reads them without checking them, and the page uses one once it's among the engines Move can reach, since remote engines load after the page opens. On the Engines page, `moveRefusal` no longer refuses a remote engine, so its rows offer **Move Here** and a search's images can come from one. An app whose compose file isn't on this computer, as with one started on a remote host, can't move, and says so.
- Published ports on a remote engine: the note's fix names **Forward to This Computer** on the Ports page, from the remote-ports work, for both ports open on the host and ports on its loopback.
- `get_portability`'s `engine` and `quayside check --engine` take a remote engine's name or id (`portability::column_named`).
- **Test Connection…** on an untested column opens the engine's Edit dialog with the test running (`openAddRemote(view, { test: true })`). The demo's connection test checked names, which only saving does, so testing an engine you'd added failed there; it doesn't now.
- Performance: a check finds the uses that are the same in every column once (`same_in_every_column`) instead of once a column, and a finding names at most eight services and says at most six sentences about them. In a release build on the busy test PC, `portability/check_200_services_with_2_remote_engines` took 3.27 ms against 2.03 ms for `portability/check_200_services` in the same run: 61% more, over this spec's 10% budget. Each remote column finds and words its own findings, as a local column does, and costs about the same, 0.6 ms for 201 services. Getting within 10% would take building a remote column's findings only when someone opens that column, which changes what the report carries for Move and the question before switching; that's left for a follow-up.
- Tests: Rust unit tests in `engine::remote::info`, `engine::remote::tests`, `portability::tests` (the fixtures' remote cells, the recorded hosts, local binds against `check_project_mounts`, ports, images, Podman's sysctls, Duplicate's ids, long findings and the demo's data), `engine::ops::tests` and `migrate`; `src/test/portabilityRemote.dom.test.tsx`, `src/test/containerOps.test.ts` and `src/test/engineOverview.test.ts`; flows in `e2e/flows/portability-remote.mjs`, Move Here from build-box's tile among them, with six audit routes; live tests `engine::remote::live::docker_hosts_remote_portability_for_docker`, `docker_hosts_remote_portability_for_podman` and `docker_moves_a_container_to_a_remote_engine_and_back`. The Podman host those use gives its containers their own network and UTS namespaces (`Host::with_own_namespaces`): the Podman image's containers.conf shares its container's, where a container can't take a hostname or a `net.*` sysctl, which a Podman host that isn't itself a container can.
- Demo: `demo/fixtures/features/portability-remote.ts`, with `portability-remote.json` written by `portability::tests::the_demo_shows_what_the_check_finds`, and the scenarios `portability-remote-switch`, `portability-remote-untested` and `portability-remote-clean`.
- Shots `container-portability`, `container-portability-duplicate`, `app-portability-remote`, `switch-ask-remote` and `move-remote`.
