# Every published port in one place

Backlog id `w1-endpoints`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | ports |

Why: [docker/for-win#9537](https://github.com/docker/for-win/issues/9537) (25 reactions) and [rancher-sandbox/rancher-desktop#4355](https://github.com/rancher-sandbox/rancher-desktop/issues/4355); reserved Windows ports break publishing ([docker/desktop-feedback#783](https://github.com/docker/desktop-feedback/issues/783)).
- Ports page (`#/ports`, under Networks in the sidebar): every endpoint with its host address and port (mono), a protocol lamp (HTTP 200 with the page title, HTTPS, TCP open, Closed), its target (container and port, app service, Kubernetes port-forward or sandbox; local domains later), the engine, Open in Browser and Copy Address, with context menus as elsewhere.
- Conflicts: who else holds a host port (process name and PID through `GetExtendedTcpTable` on Windows, `lsof` on macOS, `ss` on Linux).
- Windows reserved ranges: `netsh int ipv4 show excludedportrange protocol=tcp` (and ipv6), cached for 5 minutes and shown as "Reserved by Windows" with what causes it and how to free a range. The fix is shown as text and never run for you. The Run dialog's port check and Compose preflight use the same data.
- Open in Browser port per container: chosen once and remembered.
- Probes: GET `/` with a 1 s timeout, at most 8 at once, once a minute, only while the page is open.
- Backend commands: `endpoints_list`, `host_port_owners(ports)`, `excluded_port_ranges()`.
- MCP toolset `networks` with `list_endpoints`. CLI `quayside ports`.
- Tests: `netsh` output fixtures, owner lookups, flows, DOM, live (publish a port and see it probed as HTTP). Performance: refreshing the page reuses the container list query; probes as above. Docs: a new `ports` page; `networks.md`; troubleshooting (reserved ports). Shots `ports`, `ports-reserved`. CHANGELOG.

## As built

- The backend is a module, `src-tauri/src/endpoints/`: `mod.rs` (the endpoint model, the commands and `collect`), `probe.rs`, `owners.rs`, `reserved.rs` and `live.rs`. A target is a container, an app service, a sandbox or a port-forward; it's a tagged enum, so local domains (`w3-local-domains`) can add a kind and the network doctor (`w2-network-doctor`) can start from any endpoint.
- `endpoints_list(engine, containers)` builds the list from the container list the window already has, so the page adds no engine calls; port-forwards come from Quayside's own record of them. Probes are a command of their own, `endpoints_probe(checks, fresh)`, so the list shows before any port answers. `excluded_port_ranges` takes an optional `refresh`, which **Read Again** sets.
- Probes connect first and only then send `GET /` through `http::client(Purpose::Loopback)`, which skips any proxy. They accept loopback addresses only, follow at most 3 redirects on the same address, read at most 64 KB for the title, and keep each answer 55 seconds. A server that sends nothing within the second is *TCP open*; a connection the engine accepts and closes is *No reply*.
- WSL Containers forwards published ports from `dllhost.exe` and Docker Desktop from `com.docker.backend.exe`, as the live tests show; the UI counts the first as WSL Containers' relay, and `owners::role_of` names the known forwarders of other engines.
- The Run dialog and the Compose preflight read the same owners and reserved ranges: a reserved port is a problem (`port-reserved`), a held one names its program (`port-in-use`), and the free port each suggests skips reserved ranges.
- The MCP tool `list_endpoints` is in the existing `network` toolset (named `networks` above) and takes an optional `port`. `show_in_quayside` can open the Ports page.
- `quayside ports` ([w1-cli](w1-cli.md)) calls `endpoints::collect` and `endpoints::port_report`, so it prints what the page and `list_endpoints` show.
