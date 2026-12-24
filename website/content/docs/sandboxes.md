---
title: Sandboxes
description: Run a container on its own kernel with no network unless you list hosts, share folders read-only, review what it can reach before it starts, and hand it to one agent.
share: Give an agent one isolated Linux box and nothing else
---

A sandbox is a container that runs on its own kernel, reaches only the hosts you list and sees only the folders you share. You approve all of that before it first starts. You can open a terminal in it, hand it to one agent through Quayside's [MCP server](/docs/mcp-server), and delete it with everything on its disk. Open it from **Sandboxes** in the sidebar.

::shot sandboxes | Sandboxes page with gVisor checked, a running sandbox handed to an agent and one waiting for review

## Isolation

A sandbox gets its own kernel from a runtime the active engine already has:

| Engine | Runtime |
|---|---|
| Docker Engine | gVisor (`runsc`) or Kata Containers, when installed where Docker Engine runs |
| Podman | libkrun (`krun`), gVisor or Kata Containers, when installed |
| Apple containers | Every container already runs in its own VM |
| WSL Containers, Docker Desktop | None. The page says so and lists the runtimes the engine reported |

**Isolation** lists the runtimes the engine reports. **Check** starts a small container with the runtime and one without and compares their kernels; a runtime that fails, or that reports the engine's own kernel, is marked "Didn't isolate". You can only make a sandbox with a runtime that passed.

The [Run dialog](/docs/containers) offers the same checked runtimes under **Kernel**, and a container's details say whose kernel it runs on.

## Make a sandbox

**New Sandbox** asks for a name, an image with `/bin/sh` (Ubuntu 24.04 to start), the runtime, the network and any folders:

With the network **Off**, it has no network at all: no internet, nothing on this computer, no other containers.

With **Only Listed Hosts**, give host names, `*.domain` for a domain and every name under it, addresses and ranges. The sandbox reaches them on ports 80 and 443 through an egress gateway Quayside runs next to it, outside the sandbox's kernel. Programs have to use the `HTTP_PROXY` and `HTTPS_PROXY` settings Quayside gives them; the sandbox has no other way out.

::diagram sandbox-egress | The only way out of a sandbox with listed hosts

Shared folders are read-only unless you tick **Writable**.

## Review before it starts

Saving opens the review: every sentence of what the sandbox can reach and change. **Approve and Start** starts it with exactly that. Quayside won't start a sandbox whose settings differ from what you approved, and agents can't make sandboxes, change what one reaches or start one you haven't reviewed. **What It Can Reach** in a sandbox's menu shows the same list later.

::shot sandbox-review | The review before a sandbox first starts, with Approve and Start

Stopping keeps the sandbox's files. **Delete Sandbox** removes its container, its disk, its gateway and any agent's access. Shared folders on this computer stay as they are.

## Hand a sandbox to an agent

**Hand to Agent** in a sandbox's menu makes a key for VS Code, Copilot CLI or Claude Desktop and shows the configuration to add. It runs `quayside mcp --sandbox <id>` with the key in `QUAYSIDE_SANDBOX_KEY`. Keep it in your private settings; don't commit it or paste it into a prompt.

That agent's server offers four tools for that sandbox and nothing else in Quayside: `get_sandbox`, `start_sandbox`, `stop_sandbox` and `exec_in_sandbox`. Handing it over sets the sandbox to **Allow Changes**, so starting, stopping and running commands don't open a dialog. Set it to **Ask First** or **Read Only** in the same dialog or under [Policies](/docs/mcp-server#policies). The policy covers that sandbox only, never its engine.

A new key replaces the old one, and **Revoke Access** ends it; the agent's next call is refused. Other agents see your sandboxes through `list_sandboxes` and the same tools, which ask you first under the sandbox's policy.

## Limits

- Only HTTP and HTTPS leave a sandbox with listed hosts.
- On Apple containers, Off puts the sandbox alone on a network of its own.
- If the gateway comes back on a new address after the engine restarts, the sandbox says so and has to be made again.
- Windows has no sandboxes on WSL Containers or Docker Desktop yet. Docker Engine in a WSL distro with gVisor installed works.
