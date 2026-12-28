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

## As built

- The backend is `src-tauri/src/netdiag/doctor/`: `mod.rs` runs it (the plan, the probe, the steps side by side, clean-up) and holds the commands `netdiag_doctor`, `netdiag_doctor_context` and `netdiag_doctor_trust`; `checks.rs` turns evidence into each step's outcome, the verdict and its fixes, and is pure so its tests run on fixtures (`src-tauri/tests/fixtures/doctor/`); `host.rs` reads this computer's side (DNS, TCP, adapters and their MTU, WSL's settings, the Hyper-V firewall); `tls.rs` does the handshake itself, from this computer (through the proxy's CONNECT tunnel when there is one) and over `exec -i <probe> nc` in the container, so both chains can be compared; `live.rs` runs it against each engine.
- It builds on what's there: routes, VPN names and Suggest a Free Subnet from `subnets` (w1-network-options), reserved ranges from `endpoints` (w1-endpoints), and the proxy's Apply and the certificate store from Settings > Network (w1-proxy-engines). `netdiag_doctor_trust` adds only a certificate a recent run saw; applying it is Settings > Network's own commands. Nothing asks for administrator rights: where Windows won't show something without them, the step says so and how to check it.
- The probe is BusyBox 1.37, pinned by digest. Where the engine runs is read with `run --network host` on Docker and Podman and `wslc system session run` on WSL Containers. That session uses mirrored networking and ignores `.wslconfig`, so its DNS fix is `wslc run --dns` rather than DNS tunneling. Apple's containers each run in a VM of their own, so they start a new container instead of joining one; the capability `network.doctor.source` says so.
- The window: `src/components/NetworkDoctor.tsx` (the form, the path, the verdict with its fixes and approvals, the steps by hop), `src/lib/doctor.ts`, and `src/lib/doctorLinks.ts` for links into it (`#/diagnostics?tab=network&target=…&from=…&run=1`). Trace a Request's Through the Host mode is the same panel, with the container filled in. Run Network Doctor sits on failed pulls and pushes (in Activity and their toast), Explore's errors, failed trace verdicts and the command palette.
- The MCP tool `run_network_doctor` is in the `network` toolset; it asks before it runs and answers with the verdict and the steps.
- Tests: 25 Rust unit tests, the MCP tool's test, `live_network_doctor` on every engine (passed on WSL Containers 3.1.0 and Docker Desktop 29.10.2 on Windows, and on rootless Podman 6.2.1 in `live.yml`), 16 Vitest and DOM tests, 15 flows in `e2e/flows/w2-network-doctor.mjs` and 7 audited routes. Demo scenarios `w2-network-doctor-interception`, `-vpn-overlap`, `-dns-mismatch`, `-proxy`, `-mtu`, `-helper` and `-error`.
- Shots `network-doctor` (with Mac and Linux captures) and `network-doctor-interception`. Times are in [docs/performance.md](../performance.md#network-doctor).
