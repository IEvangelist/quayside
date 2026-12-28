# More choices when creating a network

Backlog id `w1-network-options`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | networks |

- Create dialog: the driver (bridge, plus macvlan and ipvlan where the engine supports them, the reason otherwise); subnet, gateway and IP range, with Suggest a Free Subnet, which avoids other networks and the host's routes, VPN routes included; IPv6 and its subnet; DNS servers (Podman); Internal; Attachable; labels. Validation is inline.
- Route tables come from `Get-NetRoute` on Windows, `ip route` on Linux and `netstat -rn` on macOS, with fixtures for each.
- Tests: subnet math and overlap detection, live create on each engine, flows, DOM. Docs: `networks.md`. Shots `network-create`. CHANGELOG.

## As built

- The backend is a module, `src-tauri/src/subnets/`: `cidr.rs` (subnet math), `routes.rs` (route tables and the VPNs behind them), `mod.rs` (what's in use, Suggest a Free Subnet, and the commands `network_space`, `network_suggest_subnet` and `network_create`) and `live.rs`. `engine/networks.rs` checks a `NetworkSpec`, writes each engine's `network create` arguments, maps the engines' refusals to plain words, and reports what each engine can do as `networks.create.*` capabilities.
- On Windows, routes come from the IP Helper API (`GetIpForwardTable2`, with `GetIfTable2` for each interface's name and description, which name its VPN) instead of a PowerShell `Get-NetRoute`: one call, no process to start. The fixtures are in `src-tauri/tests/fixtures/routes/`.
- The window's dialog is `src/components/NetworkCreateDialog.tsx`, with its checks in `src/lib/networkCreate.ts` and the TypeScript subnet math in `src/lib/cidr.ts`. Macvlan on a Wi-Fi interface points to IPvlan, because access points drop traffic from MAC addresses that didn't connect to them.
- The MCP tool `create_network` is in the `network` toolset and makes bridge networks, on a free subnet when the agent asks for `free`.
- Shots `network-create`, `network-create-checks` and `network-create-macvlan`. Suggest answers from what the dialog read as it opened, in under a millisecond; see [docs/performance.md](../performance.md#creating-a-network).
