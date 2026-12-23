# Sandboxes (design)

Status: proposal. Nothing here is built.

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

## Open questions

- Does WSL Containers have, or plan, an isolation mode with a VM per container? If so, Windows is covered by option 1.
- Can Podman machine on macOS run `krun` inside its VM? That needs nested virtualization, which only some Apple silicon and macOS versions support.
- Should sandboxes live on their own page, or as an engine in the engine picker?
- Persistent sandboxes need a home for their disks. The engine data folder setting could cover them, or they could get their own.
