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
