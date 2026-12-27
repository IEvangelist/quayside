# A doctor for proxies, VPNs, DNS and certificates

Backlog id `w2-network-doctor`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w1-proxy-engines](w1-proxy-engines.md), [w1-endpoints](w1-endpoints.md) |
| Touches | netdiag |

Why: [microsoft/WSL#10380](https://github.com/microsoft/WSL/issues/10380) and [docker/desktop-feedback#783](https://github.com/docker/desktop-feedback/issues/783).
- Trace a Request gains a Through the Host mode. The container, the engine VM, the host, the proxy and the internet target become steps, each with evidence:
  - DNS answers compared across the container, the engine VM and the host (including WSL's DNS tunneling mode).
  - Proxy variables present in the container and the engine.
  - TCP connect from the container and from the host.
  - TLS from both sides, comparing the certificate chains. A different issuer means interception, with the fix "Trust <issuer> in engines and containers" through w1-proxy-engines.
  - Path MTU from inside the container (do-not-fragment probes of falling sizes), which catches VPN MTU trouble.
  - VPN routes overlapping container subnets, linked to Suggest a Free Subnet.
  - WSL networking mode (NAT or mirrored), Hyper-V firewall rules for WSL, and Windows reserved ranges for published ports.
- Network Doctor lives on Diagnostics, and Run Network Doctor appears on failed pulls, Explore errors and failed trace verdicts. The verdict offers fixes: apply the proxy, trust a certificate, change a subnet, set DNS servers, or the text of a step you run yourself.
- Tests: unit per check with fixtures; live (reach example.com; a blocked target); flows over demo scenarios (interception, VPN overlap, DNS mismatch); DOM. Performance: a full run in under 15 s, at most 5 s per step, with independent steps in parallel.
- Docs: `networks.md`; `diagnostics.md`; troubleshooting "Corporate networks and VPNs". Shots `network-doctor`, `network-doctor-interception`. CHANGELOG.
