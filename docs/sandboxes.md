# Sandboxes (design)

Status: option 1 and the policy layer are built (see "Built" below). Option 2 is a separate spike.

A sandbox is a Linux environment with its own kernel, its own writable disk and no network unless you allow it. You can open a shell in it, give an agent access to it through MCP, and throw it away. A container shares the engine's kernel; a sandbox doesn't, so a kernel exploit or a misbehaving agent stays inside it.

Quayside runs on Windows, macOS and Linux and on four engines (`EngineKind` in `src-tauri/src/engine/model.rs`), so a sandbox has to work across all of them or say plainly where it doesn't.

## Goals

- Run a command, a container or an agent with its own kernel, on every OS Quayside supports.
- Networking is off by default. Egress is allowed per domain or address, and Quayside enforces it on the host, outside the guest.
- Host folders are shared only when you name them, read-only unless you say otherwise.
- Before a sandbox starts, Quayside shows what it can reach and change, and you approve it.
- An agent gets one sandbox through MCP and nothing else on the machine.

Out of scope for now: GPU passthrough, Windows guests, and confidential computing (SEV-SNP, TDX).

## Prior art

[ContainerDesktop](https://github.com/qxsch/ContainerDesktop) ships `cdsbx`, a Windows-only CLI that runs each sandbox in its own partition on Windows Hypervisor Platform, using [OpenVMM](https://openvmm.dev) as the VMM. It builds its own kernels and EROFS profile images, enforces firewall policies on the host, and hands one sandbox to an agent through a scoped MCP file. Its full installer is about 313 MB, and building it needs WSL with Ubuntu to compile the kernels.

Docker Desktop's sandboxes and Apple's `container` (one VM per container) are the other references.

## Option 1: isolation from the engine you already run

Quayside asks the active engine for a runtime that gives each container its own kernel, and starts the container with it.

| Engine | Runtime | Where |
|---|---|---|
| Apple `container` | Every container already runs in its own VM | macOS, Apple silicon |
| Podman | `krun` (libkrun microVM, through crun) | Linux with KVM |
| Docker, Podman | `kata` or `runsc` (gVisor), when installed | Linux |
| WSL Containers | None known | Windows |
| Docker on Windows or macOS | None known | Windows, macOS |

Detection reads the runtimes the engine reports (`docker info` and `podman info` list them) and runs a short boot check, since an installed runtime can still fail without KVM. The Run dialog gets an isolation choice, and each container shows whether it shares the engine's kernel.

Pros: little new code, no images or kernels to ship, works with the containers and Compose apps people already have.

Cons: Windows gets nothing, and Docker on macOS gets nothing. The network policy depends on what each runtime allows, so the guarantees differ by engine.

## Option 2: a microVM Quayside runs itself

Quayside ships a VMM, a kernel and a small root file system, and runs sandboxes without any engine.

| VMM | Windows | Linux | macOS |
|---|---|---|---|
| [OpenVMM](https://github.com/microsoft/openvmm/blob/main/Guide/src/user_guide/openvmm.md) | WHP, x64 and arm64 | KVM, MSHV | Hypervisor.framework, Apple silicon only |
| [libkrun](https://github.com/libkrun/libkrun) | WHP listed as upcoming | KVM | Hypervisor.framework, Apple silicon |

OpenVMM is the only one of the two that covers all three operating systems today, and it's written in Rust like the backend. A guest that needs Docker runs `dockerd` inside the VM, and the Docker API proxy (`src-tauri/src/dockerapi/`) can forward to it, so the rest of Quayside treats a sandbox like another engine.

Pros: the same behavior and the same network policy on every OS, independent of the engine.

Cons:

- CI has to build and sign kernels and root file systems for x64 and arm64.
- The installer grows by hundreds of MB, or the first sandbox downloads its image (which then needs the same verification as the WSL Containers and Podman installers).
- Intel Macs aren't covered.
- Windows needs Windows Hypervisor Platform turned on, which takes an elevated step and a restart.
- Hosts that are VMs themselves need nested virtualization.
- Guest kernel security updates become Quayside's job.

## The policy layer

Both options need the same layer on top, and most of it exists for MCP today.

- Grants: `mcp/confirm.rs` scopes a grant to a tool and a scope (`engine:<kind>`, `k8s:<context>`, a registry). A sandbox becomes one more scope, `sandbox:<id>`, so a grant for one sandbox covers no other and no engine.
- Policies: `mcp/policy.rs` keeps Ask first, Allow changes and Read only per scope. A sandbox handed to an agent defaults to Allow changes inside it and Read only everywhere else.
- Audit: every MCP call is already recorded with its consent (`mcp/server.rs`), so sandbox calls show up in the same trace view and OpenTelemetry export.
- New: the network policy (allowed domains and addresses, enforced by the host side of the VM's network device or the runtime's network namespace), the folder shares, and a review screen that lists both before the first start.

## Recommendation

Build the policy layer and option 1 first. It's useful on macOS and Linux right away, and the review screen, the `sandbox:<id>` scope and the agent hand-off carry over unchanged to option 2. Then prototype option 2 on OpenVMM behind a feature flag on Windows, where option 1 has nothing, and decide from boot time, memory per sandbox and installer size.

## Built

Option 1 and the policy layer, in `src-tauri/src/sandbox/` and the Sandboxes page (`src/pages/Sandboxes.tsx`).

- Isolation: `sandbox/isolation.rs` reads `docker info` runtimes, or Podman's runtime plus the names `containers.conf` gives by default (krun, runsc, kata). Nothing counts until a boot check runs `uname -r` in a container with the runtime and one without and the kernels differ. A sandbox can only use a runtime that passed. WSL Containers, and Docker or Podman without such a runtime, say so on the page with the runtimes they did report.
- The Run dialog offers the checked runtimes as a Kernel choice (`RunSpec.runtime`, `--runtime`), and container details show whose kernel a container runs on.
- A sandbox is saved in `sandboxes.json` in the data folder: name, engine, image, runtime, network policy, folder shares, the approved policy's fingerprint and, when it's handed off, the SHA-256 of the agent's key. Its container is `quayside-sbx-<id>`, started with `/bin/sh` waiting, so its disk lasts until the sandbox is deleted.
- Network off is `--network none`. On Apple containers, which can't use `none` through Quayside, it's an internal network with nothing else on it. An allowlist puts the sandbox on an internal network with one other member, an egress gateway: Canonical's Squid image pinned by digest, configured from the list, ports 80 and 443 only, 443 only for tunnels. The sandbox gets `HTTP_PROXY` and `HTTPS_PROXY` and a hosts entry for the gateway (gVisor can't use the engine's DNS). Anything that ignores the proxy has no route out. Entries are host names, `*.domain`, addresses or ranges; `0.0.0.0/0` is refused.
- Folders are bind mounts, read-only unless marked writable, at absolute paths outside `/proc`, `/sys` and `/dev`.
- Review: the page shows what the sandbox reaches in sentences (`sandbox::reach`) and starts it only with the fingerprint of the policy the user read. A changed policy needs a new review. Agents can't create sandboxes, change what they reach or start one that hasn't been reviewed.
- Agents: `confirm::sandbox_scope` and `policy::Target::Sandbox` make `sandbox:<id>` a grant scope with its own policy. Any agent gets `list_sandboxes`, `get_sandbox`, `start_sandbox`, `stop_sandbox`, `exec_in_sandbox`, `expose_port` and `get_flight_record`, asking under that scope. Hand to Agent makes a key, sets the sandbox to Allow Changes unless it already has a policy, and shows a configuration that runs `quayside mcp --sandbox <id>` with the key in `QUAYSIDE_SANDBOX_KEY`. The relay sends the id and key before any MCP; that connection lists only the tools for one sandbox (all of them but `list_sandboxes`), with no resources or prompts, and every call checks the key again, so Revoke Access or a new key ends it at the next call.

Verified: unit tests for each part, an MCP test of a handed-off connection, and `sandbox::live::end_to_end` (`cargo test --lib -- --ignored sandbox::live --test-threads=1`) on Docker Engine in WSL with gVisor 2026-12: own kernel, read-only folder, one allowed host answering while another host, another port and `--noproxy` don't, network off, stop and start, and clean removal. Podman (no krun or gVisor installed) and WSL Containers take the "no isolation here" path. Not run: Kata, krun, Apple containers, and Docker or Podman on macOS or Linux hosts.

Limits: only HTTP and HTTPS leave an allowlisted sandbox. If the gateway comes back on a new address after a restart, the sandbox says so and has to be made again. Docker Desktop on Windows and macOS reports no isolating runtime.

### Sandboxes for coding agents

Then what a coding agent needs ([w3-sandboxes-v2](specs/w3-sandboxes-v2.md)):

- Presets: `sandbox/presets.rs` describes Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI and Aider, each with an image, the hosts it needs (its model's API, its package registries and github.com), the project folder read-write at `/workspace`, the keys it reads and its install command. New Sandbox and `quayside sandbox new --preset` start from one; the review lists all of it.
- Keys: `sandbox/keys.rs` keeps values in the OS's credential store and the sandbox keeps only their names. A value reaches only the environment of the engine command that needs it (`--env NAME`, with `WSLENV` naming it for `wsl.exe`): when the container is made, and each time its terminal opens, so a key replaced later reaches the agent there. Apple's containers take environment values only as arguments and a remote engine runs elsewhere, so neither gets keys. The flight recorder and the call log mask values.
- Install: the preset's command runs once, after the first start, through the gateway, with its output streamed to the start's step timeline. A failure leaves the sandbox running; Run Install tries again.
- Ports: `sandbox/ports.rs` opens each port with a BusyBox forwarder (`quayside-sbx-<id>-port-<port>`, pinned by digest) published on 127.0.0.1 only and joined to the sandbox's internal network, so what the sandbox can reach doesn't change. A sandbox with its network off gets an internal network of its own for them when it's made.
- Limits: CPUs, memory, swap and processes go on `run`; changes go through `update` while it runs, and when the runtime refuses, they're saved as pending and applied before its next start.
- Snapshots: `sandbox/snapshots.rs` reads the disk from inside, since gVisor keeps changes where `commit` can't see them: `tar` as root in the sandbox, without shared folders, `/proc`, `/sys` and `/dev`, piped into `import` with the base image's environment, working folder and user (never the container's environment, which holds keys). Restoring makes the container again from it. Up to 20 a sandbox.
- Flight recorder: `sandbox/recorder.rs` follows each running sandbox, worked out from the engine's event stream: the gateway's access log, handled in 250 ms batches; writable folders through the OS's change notifications; and the sandbox's CPU, memory, processes and network every 15 s. The log and the readings come through the engine's own Docker API (`sandbox/recorder/api.rs`), on two connections kept while the sandbox runs: Docker Engine on this computer at the pipe or socket its CLI's context names, other engines the way the Docker API endpoint reaches them, and never through Quayside's own endpoint. Where the API can't be reached, `logs --follow` and `stats` stand in until the sandbox next starts. Commands, tool calls and what the user did are written where they happen. `sandbox/flight.rs` keeps the record as JSON lines in the data folder, up to the size Settings > Developer tools > Sandboxes sets (`flightRecordMb`, 4 MB unless changed; `sandbox_flight_set_limit`) before it drops its oldest events down to half, and exports it as Markdown or JSON. Until the window sends that size after Quayside starts, nothing is trimmed short of the 1,024 MB ceiling, so a larger record isn't cut to the default by an early batch. `sandbox_flight` sends the newest `flightEventsShown` events (2,000 unless changed). The Flight Recorder tab's lanes are a slider (`src/components/SandboxFlight.tsx`): a press picks the nearest event, a drag a stretch of time, keys step by event or by `flightStepSeconds`, and a pick holds the view still and lives in the address as `?at=` or `?from=&to=`.
- Egress requests: a refused host that isn't listed becomes a request the window shows as a card, a toast and, when it isn't focused, a desktop notification. Allow Once puts the host on the gateway's running list until a request to it finishes or 2 minutes pass; Always for This Sandbox adds it to the sandbox's list, and the approval stands since the user added it; Deny keeps it out without asking again until the sandbox restarts; an unanswered request stays refused. The gateway reloads its configuration on `SIGHUP` through `exec`, without restarting.
- devcontainer.json: `sandbox/devcontainer.rs` is a small reader of its own (comments and trailing commas allowed) for the image or Dockerfile with its build arguments and context, `forwardPorts`, `containerEnv`, `workspaceFolder` and `postCreateCommand`. Features are listed and not installed, and the UI says so. A Dockerfile is built by the engine's builder outside the sandbox, and its hash is part of what the user approves.
- MCP and the command line: `expose_port` and `get_flight_record` join the `sandbox` toolset and a handed-off connection. `quayside sandbox` gains `presets`, `new`, `expose` and `record`.

Verified: unit tests for each part, DOM tests and flows (`e2e/flows/w3-sandboxes-v2.mjs`), and the live tests on GitHub's Ubuntu 24.04 runner with Docker Engine 28.0.4 and gVisor 20261228.0, which `live.yml` installs: `end_to_end` on gVisor's own kernel (`4.19.0-gvisor`), `agent_sandbox` and `recorder_cpu`. `agent_sandbox` also passes on Docker Desktop 29.10.2 on Windows, on `runc`, since Docker Desktop reports no isolating runtime, and with `recorder_cpu` on rootless Podman 6.2.1 in CI, on crun. Rootless Podman can't unpack Canonical's Squid image, whose files belong to user 584792, with the 65,536 user IDs an account maps by default; the app says how to map more, and `live.yml` maps a million for its Podman job.

### microVMs on Windows

Option 2 on Windows ([w3-microvm-windows](specs/w3-microvm-windows.md)), in `src-tauri/src/sandbox/microvm/`, behind the `microvm-sandboxes` Labs flag. A microVM is another kind of sandbox (`IsolationKind::MicroVm`, with its machine in `Sandbox.vm`), not another engine: `start_on`, `exec_on`, `expose_on` and the rest take the microVM's way for one, so the review, presets, keys, ports, flight recorder, egress requests, snapshots, MCP tools and `quayside sandbox` are the ones above.

- Runtime: `release.rs` downloads the parts of NVX release `v0.1.0-dev.e5d6ef54c000` a sandbox uses, 68.6 MB of its 152 MB zip, with HTTP range requests: OpenVMM, Linux 7.3.7, the Alpine initramfs and the Ubuntu 26.04.1 EROFS image. Each file is checked against its SHA-256 as it's written. A server that ignores ranges gets the whole zip, checked first. OpenVMM is pinned by its PE digest, which signing doesn't change, so a release whose installers are signed carries a signed copy the download prefers ([releasing.md](releasing.md#the-microvm-runtime)).
- Initramfs: VMs boot `guest/initramfs-sandbox.cpio`, 4.8 MB, which `release.rs` makes from NVX's initramfs, 8.9 MB of gzip that unpacks to 20 MB, when it installs the runtime, or at the first start after an older Quayside installed it. It's the `newc` archive's entries a layered root's boot runs, byte for byte: `/init`, BusyBox, util-linux's `mount` and `umount` with the three libraries they load, `nvx-init`, `nvx-time`, `nvx-exit` and `nvx-ingress`, `etc` but for its certificates, and every folder and link. It isn't compressed, and it's pinned by its SHA-256 as the downloaded files are. The rest of NVX's initramfs (OpenSSL, apk, e2fsprogs, and the helpers of snapshots, restores, benchmarks and the console shell) serves NVX's other modes.
- Hypervisor: `whp.rs` loads `WinHvPlatform.dll` to read Windows Hypervisor Platform's state. Turning it on runs DISM through `Start-Process -Verb RunAs`, only from a confirmed click; Quayside restarts Windows only when asked to.
- VM: `vm.rs` drives the `nvx` crate's host API. The root is the EROFS image under an ext4 upper on the sandbox's own sparse disk, which a helper VM makes with `mke2fs` the first time. Folders are virtio-fs shares. NVX's proxy-only network lets the guest reach one port of this computer's loopback, at 10.0.0.1, and nothing else. OpenVMM runs in a job object that ends it with Quayside. The kernel's command line adds `quiet`: in an A/B at 100% host CPU, boots took a median of 2.9 s with it and 3.6 s without. It also adds `swiotlb=128`. A VM of more than 3 GB has RAM past the 4 GB address, as OpenVMM puts what's above 3 GB past its 1 GB MMIO hole, and Linux then sets aside a 64 MB bounce buffer and zeroes it, though the VM's virtio devices take 64-bit addresses and never bounce. `swiotlb=128` makes that buffer 256 KB, which took an idle 4 GB VM from 213 MB to 153 MB of this computer's memory.
- Commands: NVX's guest agent runs one workload at a time, with no terminal, so each VM runs a multiplexer as that workload: `quayside-wsl-relay mux` (`src-tauri/wsl-relay/src/mux/guest.rs`), the static Linux program the installers carry for WSL distros. It runs every command beside it, on pipes or a pseudo-terminal, with resizes, signals and input flow control, and makes the connections to the VM's ports. NVX's init switches into the Ubuntu image before any workload runs, so a file in the initramfs never reaches one: as a VM boots, a first workload (`busybox sh -c 'busybox cat > /dev/shm/quayside-mux'`) takes the program on its standard input, and the multiplexer runs from there. It uses Ubuntu's static busybox because Ubuntu's own `cat` and `chmod` are uutils' multicall program, which kept about 11 MB more of the image in the guest's memory. `mux.rs` is the host's side of its frames, which `quayside_wsl_relay::mux` defines for both sides. Until 0.13.0 the multiplexer was `mux.pl`, run by Ubuntu's Perl; `wsl-relay/tests/mux.rs` runs each of its scenarios on both.
- Network: `proxy.rs` is a proxy per sandbox on 127.0.0.1 that enforces the list as the Squid gateway does: ports 80 and 443, 443 only for `CONNECT`, nothing on this computer or its network unless listed. It also takes absolute-form `https://` requests, which BusyBox's `wget` sends, and makes the TLS connection itself, checking the server against this computer's roots. Such a client closes its side of the connection after its request, which isn't passed on, since a TLS server takes it as the end.
- Ports: Quayside listens on 127.0.0.1, and each connection becomes a stream through the multiplexer, which connects to the port inside the VM. Each side's close reaches the other.
- Flight recorder: `recorder::Follow::MicroVm` reads the proxy's requests over a channel and samples the VM's process every 15 s with a few system calls. It needs no engine and starts no process.
- Snapshots: the disk of a stopped sandbox, copied without its unwritten ranges (`src-tauri/src/sparse.rs`), up to 20.
- Data: the data folder's `microvm` folder holds the runtime and each sandbox's disk, snapshots and log. Moving the data folder waits until no microVM runs, and copies disks as sparse files.

Verified: unit tests for each part, DOM tests, flows (`e2e/flows/w3-microvm-windows.mjs`) and `microvm::live` on Windows Hypervisor Platform on a Windows 11 laptop with an AMD Ryzen AI 7 PRO 350 (`cargo test --lib -- --ignored microvm::live --test-threads=1`): boot, commands, a read-only folder, the disk across restarts, snapshots, delete; a listed host answering through the proxy while others are refused and recorded; ports on loopback and a writable folder; Claude Code's preset installing Node.js and the agent through the proxy; and the budgets in [performance.md](performance.md#microvm-sandboxes). This network refuses TLS to `registry.npmjs.org`, so the preset ran with `QUAYSIDE_LIVE_NPM_REGISTRY` naming the registry its npm uses. GitHub's runners have no Windows Hypervisor Platform, so CI runs the unit tests and builds the release's source archives, not the live tests.

Limits: x64 Windows only, as NVX has no Arm64 package for Windows. Only HTTP and HTTPS leave, through programs that use the proxy settings. OpenVMM's microVM machine is on a feature branch and NVX is a preview, so each NVX upgrade is pinned and run through the live tests first.

## Open questions

- Does WSL Containers have, or plan, an isolation mode with a VM per container? If so, Windows is covered by option 1.
- Can Podman machine on macOS run `krun` inside its VM? That needs nested virtualization, which only some Apple silicon and macOS versions support.
- Should sandboxes live on their own page, or as an engine in the engine picker?
- Persistent sandboxes need a home for their disks. The engine data folder setting could cover them, or they could get their own.

## Option 2 spike: OpenVMM findings

Measured on 2026-12-23 with [`spikes/openvmm`](../spikes/openvmm/), a standalone Rust program that is not part of the app. It starts OpenVMM, connects to the guest console, waits for the boot banner, runs a command in the guest shell, powers the guest off and reads the VMM's memory.

OpenVMM's microVM machine isn't on OpenVMM's `main` branch. It lives on `feature/microvm/dev`, and [NVX](https://github.com/microsoft/nvx) (MIT, Microsoft Research and Azure Research) pins a revision of it, patches Linux 7.3.7 for it and publishes prebuilt packages for `windows-whp`, `linux-kvm` and `linux-mshv`. The spike uses NVX release `v0.1.0-dev.e5d6ef54c000` (OpenVMM `0cbac6f`, Alpine 3.24.1 guest). ContainerDesktop's `cdsbx` takes the same packages.

Every run: 1 vCPU, 128 MiB guest RAM unless noted, Alpine initramfs, `uname -sr; cat /etc/alpine-release; free -m` as the command.

### Numbers

| | Windows 11 (build 26300), WHP, bare metal, Core i9-10900 | Linux 6.18 on KVM, nested inside WSL2 on the same PC |
|---|---|---|
| Cold boot, process start to `NVX-GUEST-BOOT-OK` | median 586 ms, 547 to 665 ms over 10 runs | median 1,513 ms, 1,165 to 2,358 ms over 10 runs |
| Cold boot with 512 MiB guest RAM | median 592 ms over 3 runs | not measured |
| Command round trip through the console | 22 to 24 ms | 28 to 129 ms |
| Power off to process exit | 43 to 49 ms | 57 to 91 ms |
| VMM working set (RSS on Linux) | 82 MiB at 128 MiB, 92 MiB at 512 MiB | 82 MiB |
| VMM private bytes (anonymous RSS on Linux) | 4.3 MiB | 3.9 MiB |
| Host RAM per extra idle VM, 5 and 10 running at once | 25 to 55 MiB | not measured |
| Commit charge per VM | 97 to 117 MiB | not measured |

The guest sees 110 MiB and uses 20 MiB after boot. Guest RAM is committed up front, so the commit charge tracks the configured size even though only the touched pages use physical memory. The Linux column is an upper bound: nested KVM inside WSL2 is slower than KVM on bare metal.

Boot time depends on host load. With other work holding the CPU at about 60%, the Windows median rose to 756 ms (634 to 1,205 ms over 10 runs). Right after the WSL2 VM had been busy, two runs took 5,192 and 2,330 ms.

What Quayside would ship for one Alpine guest:

| File | Windows | Linux |
|---|---|---|
| `openvmm` | 25.4 MiB | 527.7 MiB as packaged with debug info, 32.2 MiB stripped |
| `vmlinux` | 20.8 MiB | 20.8 MiB |
| `initramfs.cpio.gz` | 8.5 MiB | 8.5 MiB |
| Total | 54.7 MiB, 25.2 MiB zipped | 61.5 MiB stripped |

A guest that runs `dockerd` needs a bigger image: `cdsbx` builds a second kernel and a Docker EROFS layer for it. NVX's Ubuntu userland is a 37.6 MiB initramfs or a 58 MiB EROFS layer.

### Confirmed

- Windows Hypervisor Platform was already on here, so `WHvCreatePartition` succeeded from an unelevated process. No elevation or restart was needed for the spike.
- The same Rust driver ran unchanged on Windows and Linux, with only the console endpoint differing.
- Boot, command and power off were reliable: all 26 Windows runs passed. On Linux the first run failed with `No such file or directory` and the next 11 passed.
- Many small VMs fit: 10 ran side by side on a 64 GB desktop with no tuning.

### Blockers and risks

- OpenVMM's microVM code is on a feature branch, and NVX is a preview: its crate is `0.2.0-alpha`, its releases are daily development builds, and each one declares a boot contract version. Quayside would pin one release by SHA-256 and test every upgrade.
- A stock kernel doesn't boot. The guest needs NVX's kernel patches (time ABI, virtio interrupt status page); without the time ABI the guest powers off with status 193.
- MicroVM consoles refuse TCP. On Windows the console is a named pipe that must be called `//./pipe/openvmm-microvm-<name>` and accepts one client, and a synchronous pipe handle serializes reads and writes, so the spike drives it turn by turn. The app would use overlapped I/O, and would run commands through NVX's guest agent over vsock instead of typing into a shell.
- `openvmm.exe` in the NVX package isn't Authenticode signed. Quayside would sign it or build it.
- The Linux `openvmm` links the host's `libssl.so.3` and `libcrypto.so.3`, so it won't run on distros without OpenSSL 3 unless it's rebuilt.
- A fresh Windows machine still needs Windows Hypervisor Platform turned on, which takes an elevated step and a restart.
- NVX publishes no macOS package. `cdsbx` runs on macOS with its own Swift VMM on Virtualization.framework, not OpenVMM.

### Licences of what would ship

- `openvmm`: MIT. Keep the notice; no source obligation.
- `vmlinux`: GPL-2.0-only, with NVX's patches. Quayside must offer the complete corresponding source. NVX's development releases are binary-only, so Quayside would build the source archive with `nvx.py collect-sources` and publish it next to each release.
- Alpine initramfs: 56 packages under GPL-1.0 to GPL-3.0, LGPL, MIT, BSD, Apache-2.0, MPL-2.0, ISC, Zlib and public domain. The GPL and LGPL packages need the same source offer, which `collect-sources` gathers from the exact aports commits.
- NVX's guest binaries in the initramfs: MIT.

### Go or no-go by OS

| OS | Decision | Conditions |
|---|---|---|
| Windows | Go, as a prototype behind a feature flag | Download the runtime on first use (about 25 MiB) instead of bundling it, pin and verify the NVX release, sign `openvmm.exe`, publish GPL source with each release, and add a Windows Hypervisor Platform setup step. |
| Linux | Go later | Option 1 (`krun`, `kata`, gVisor) covers Linux first. Before shipping, measure on bare-metal KVM, strip `openvmm` and solve the OpenSSL 3 dependency. |
| macOS | No-go for OpenVMM | NVX doesn't support it. Use Apple `container` from option 1, or a Virtualization.framework VMM as `cdsbx` does. |

To reproduce on Windows, extract `nvx-<version>-windows-whp.zip` from the [NVX releases](https://github.com/microsoft/nvx/releases) and run:

```powershell
cargo run --release --manifest-path spikes/openvmm/Cargo.toml -- --root <extracted folder> --runs 10
```

On Linux, use the `linux-kvm` package; the same command works with read and write access to `/dev/kvm`.
