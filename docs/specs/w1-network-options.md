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
