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

As built:

- A microVM is another kind of sandbox (`IsolationKind::MicroVm`), not another engine, so the review, presets, keys, ports, flight recorder, egress requests, snapshots, MCP tools and CLI are the container sandbox's. Design notes are under "microVMs on Windows" in `docs/sandboxes.md`.
- The runtime is about 69 MB, not 25: it adds NVX's Ubuntu 26.04.1 userland as an EROFS image under an ext4 disk per sandbox, since the Alpine initramfs has no package manager. The download takes only the entries it needs from NVX's 152 MB zip with HTTP range requests.
- Commands go through the `nvx` crate's guest agent, which runs one workload without a terminal, so each VM runs a Perl multiplexer as that workload for concurrent commands, terminals, signals and port connections.
- Folders are virtio-fs shares. Ports are connections Quayside makes through the multiplexer, so nothing in the VM is published.
- The proxy also takes absolute-form `https://` requests, which BusyBox's `wget` sends, and checks the server's certificate itself.
- OpenVMM is pinned by its PE digest, so the copy a signed release signs through SignPath passes the same pin. The release carries the Linux and Alpine source archives and the runtime's notices (`scripts/microvm-runtime.sh`), and CI builds them on manual runs and pull requests that change them.
- x64 Windows only: NVX has no Arm64 package for Windows. Performance against the budgets is in `docs/performance.md`, "microVM sandboxes".
