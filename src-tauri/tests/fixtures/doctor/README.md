# Network Doctor fixtures

What the doctor's probes print, for `src-tauri/src/netdiag/doctor/checks/tests.rs`. Each script is in `checks.rs`.

| File | Captured from |
|---|---|
| `dns-docker-desktop.txt` | `dns_script()` for `registry-1.docker.io` in a new container on Docker Desktop 29.10.2 (BusyBox `nslookup`, Docker Desktop's DNS server) |
| `dns-wslc-nxdomain.txt` | `dns_script()` for `nothing.invalid` in a new container on WSL Containers 3.1.0 |
| `vm-docker-desktop.txt` | `VM_SCRIPT` for `example.com` in a `--network host` BusyBox on Docker Desktop 29.10.2 |
| `vm-wslc-session.txt` | `VM_SCRIPT` for `example.com` through `wslc system session run` on WSL Containers 3.1.0, whose VM mirrors Windows' network (bind's `nslookup`) |
| `vm-wsl-nat-silent.txt` | Written by hand in `VM_SCRIPT`'s shape: a WSL VM on NAT with DNS tunneling (`10.255.255.254`) whose lookup gets no answer, as on a VPN that doesn't share its DNS |
| `mtu-wslc.txt` | `mtu_script()` for `example.com` in a new container on WSL Containers 3.1.0: every size answered |
| `mtu-no-ping.txt` | `mtu_script()` for `registry-1.docker.io`, which doesn't answer ping, on Docker Desktop 29.10.2 |
| `mtu-vpn-1400.txt` | Written by hand in `mtu_script()`'s shape: a path that carries 1400-byte packets, as many VPN clients set |

Captured on Windows 11 on 2026-12-28. The hand-written ones stand in for networks the test PC isn't on.
