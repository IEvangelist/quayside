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
