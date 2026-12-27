# microVM sandboxes on Windows

Backlog id `w3-microvm-windows`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `microvm-sandboxes` |
| Depends on | [w3-sandboxes-v2](w3-sandboxes-v2.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | sandbox, workflows |

Why: option 2 in `docs/sandboxes.md`. The OpenVMM spike measured a 586 ms median cold boot and a 25 MB zipped runtime.
- First use downloads a pinned NVX release (SHA-256 pinned), checks Windows Hypervisor Platform, and offers to turn it on (administrator rights and a restart, said first).
- Each sandbox runs `openvmm` with NVX's kernel and an Alpine initramfs. Commands go through NVX's guest agent over vsock, consoles use overlapped I/O on the named pipe, and each sandbox has its own disk.
- Networking is off by default. An allowlist goes through a host-side CONNECT proxy that enforces it, as the container gateway does. Folders are shared read-only by default (virtio-fs if NVX supports it, otherwise copied in and out).
- Release workflow: publish the kernel and initramfs source archive (`nvx.py collect-sources`) next to each release, and sign `openvmm.exe` through w4-signing.
- Tests: unit; live on this PC (boot, exec, egress allowed and denied, a folder share, delete); flows (a demo scenario); DOM. Performance: a cold boot under 1 s and under 60 MB of host memory per idle sandbox, both recorded in `docs/performance.md`.
- Docs: the Windows microVM section of `sandboxes.md`; licenses of the shipped components. Shots `sandbox-microvm`. CHANGELOG.
