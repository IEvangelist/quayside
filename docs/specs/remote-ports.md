# A remote engine's ports on this computer

Backlog id `remote-ports`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (remote engines have none) |
| Depends on | [Remote engines over SSH](w2-remote-engines.md), [Every published port in one place](w1-endpoints.md), [Local domains with HTTPS](w3-local-domains.md) |
| Touches | `engine/remote/` (a new forwards module), the Ports page, container and app ports, `domains/` (routes), the CLI |

Why: with a remote engine in use, published ports link to the remote host (`http://build-box:8080`). That works only when the network between the two lets it through, and a port the engine publishes on its own `127.0.0.1` (the safe default, and what Quayside uses for agents' containers) has no link at all ([engines.md](../../website/content/docs/engines.md#use-a-remote-engine)). Local domains don't route for remote engines either ([local-domains.md](../../website/content/docs/local-domains.md)). On this computer's engines, a container's port is on `localhost`, as it is in Docker Desktop, Podman Desktop and OrbStack; a remote engine's should be too.

## Forwarding a port

- **Forward to This Computer** on a published port, from the Ports page, a container's page and an app's page, carries `127.0.0.1:<local>` (and `[::1]:<local>`, for browsers that try IPv6 first) on this computer to the port on the host, over SSH with the engine's own settings: its user, port, key or agent, `BatchMode=yes`, and Quayside's `known_hosts`. Nothing listens on any other address.
- The local port is the same number when it's free here, and the next free one above it otherwise; the row says which ("localhost:8081, since 8080 is taken here").
- A port the engine published only on the host's loopback can be forwarded too: SSH connects from the host's side.
- How: one `ssh -N` per forwarded port with `-L` for each loopback address, started hidden, its exit watched, started again with backoff when the connection drops, and stopped when the forward is turned off, the container stops, the engine changes or Quayside quits. Check first whether the engine's existing connection code can carry the forward instead (`engine/remote/forward.rs` serves the API over `dial-stdio`); keep whichever needs fewer SSH sign-ins per forward, and say why in the As built section.
- **Forward This App's Ports** on an app's page forwards every published port of its running containers, including containers that start later, until it's turned off. The choice is kept per engine and app in `remote-engines.json`.
- Forwarded rows show `localhost:8080 -> build-box:8080`, and **Open in Browser** opens the local address. A forward that can't connect shows why ("build-box refused the forward: AllowTcpForwarding is off") and how to fix it.

## Local domains

- With local domains on and a remote engine in use, names route to forwarded ports as they do to local ones: `web.shop.localhost` reaches the forwarded port of the shop app's web service. A container whose port isn't forwarded keeps its name in the list, marked "Forward its port to use this name", with the button.
- Update local-domains.md's sentence that names wait for an engine on this computer.

## Agents and the command line

- `quayside ports forward <container>[:<port>]` and `quayside ports unforward <container>[:<port>]`, and `--app <name>` for an app's ports, following command-line.md's conventions (`--json`, exit codes). Forwarding asks first in the window's terms, since it opens a port on this computer.
- No MCP tool: an agent reaches a remote container's port through its own tools on the host.

## Tests

- Rust: the `ssh` arguments for a forward (user, port, key, `BatchMode`, `known_hosts`, both loopback addresses, never a wildcard), the local port choice, the backoff, cleanup on stop and on engine change, and a v0.12.0 `remote-engines.json` without the new field.
- Live: extend `engine::remote::live` (the sshd container that runs an engine on 127.0.0.1): run nginx in the remote engine published on the host's 127.0.0.1, forward it, fetch it from this computer, stop the container and see the forward go. Docker and Podman, on this PC and on CI through `live.yml`.
- Vitest and DOM: the Ports page rows, the app switch, the error states.
- Flows `e2e/flows/remote-ports.mjs`: forward one port and open it, forward an app's ports and see a new container's port join, a port that can't be forwarded, a local port that was taken, local domains routing a remote container's name, and switching engines stopping every forward. a11y routes for each state.

## Performance

| Measure | Budget |
|---|---|
| Forwarding a port | Listening within 2 s on a host 50 ms away |
| Added to a request through a forward | Under 1 ms over the SSH round trip, at the median, on the live harness |
| With no forwards | No process, no timer, no SSH connection |
| Startup JavaScript | Unchanged; the controls load with the pages that show ports |

## Docs

- [engines.md](../../website/content/docs/engines.md#remote-engines): forwarding, the app switch, what the host needs (`AllowTcpForwarding yes`, the default).
- [ports.md](../../website/content/docs/ports.md), [local-domains.md](../../website/content/docs/local-domains.md), [command-line.md](../../website/content/docs/command-line.md), [troubleshooting.md](../../website/content/docs/troubleshooting.md) (a forward that's refused).
- Shots: `remote-ports-forwarded` (the Ports page with a remote engine and two forwards) and `remote-app-forward`, light and dark. `CHANGELOG.md` under Unreleased.
