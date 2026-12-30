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

## As built

- **One `ssh` per forwarded port.** The engine's own connection (`forward.rs`) runs `docker system dial-stdio`, a byte stream to the engine's API socket, which can't carry a connection to a port on the host. Adding `-L` to it needs a shared connection (`ControlMaster`), which Windows' OpenSSH doesn't have. So a forward signs in once when it starts and again only after its connection drops, never per request. Its arguments are the engine's own (user, port, key or agent, Quayside's `known_hosts`) plus `BatchMode=yes`, `ExitOnForwardFailure=yes`, `ClearAllForwardings=no`, `GatewayPorts=no` and `-L 127.0.0.1:<local>:<host side>` with `-L [::1]:…` when this computer has IPv6's loopback (`engine/remote/ssh.rs`, `ports/tunnel.rs`).
- **A `cat` session beside each forward.** OpenSSH for Windows 9.5 sets `TCP_NODELAY` only when a session opens, so `ssh -N -L` held each small packet for the last one's ACK: 31.6 ms an exchange, against 1.3 ms with a session (measured on this PC against nginx in a container; a Linux client was 0.96 ms either way). `-tt` didn't help. Each forward runs `cat` on the host with its standard input kept open, and starts again with `-N` at once when the account can't run commands (the session ends with an exit status).
- **Settling.** A host that refuses forwarding (`AllowTcpForwarding no`, `no-port-forwarding`, `restrict`, `PermitOpen`) says so only when a connection opens ("administratively prohibited"), so once ssh listens, Quayside opens one connection through the forward and waits 250 ms for ssh's verdict before Forward to This Computer answers. A refusal fails the forward with the fix; nothing listening on the host is a warning on a forward that keeps running.
- **ssh's own words.** Readiness and failures come from `-v` output (`Local forwarding listening on`, `channel N: open failed:`, bind errors), so the forward's lamp follows what ssh did rather than polling the port.
- **The local port.** The host's number when both loopback addresses are free here, else the next free one above it, from 256 candidates read in one go. A port below 1024 moves up by 8000. A port taken between the check and ssh's bind moves on, up to 8 tries. Each forward keeps its port across reconnects while it's free.
- **An SSH config that forwards.** `ClearAllForwardings=yes` would clear the command line's `-L` too (OpenSSH applies it after reading options), so Quayside reads `ssh -G` once per engine and refuses to forward through a host entry with `LocalForward`, `RemoteForward` or `DynamicForward`, with the fix.
- **Lifetimes.** A container's stop events (`die`, `died`, `stop`, `destroy`, `remove`, `cleanup`) and an app's start are reasons to look, not verdicts: once events settle for 400 ms, the follower reads the containers and keeps a forward only while its container still publishes that port on that number. Podman reads its events from a file, and on CI's live podman run a `cleanup` from a kill arrived after the container had started again and a new forward was up, which took the new forward with it (run 52631094957). A read counts only for forwards started before it was asked for (`Forwards::mark`), and when the engine can't be read, the stops are taken at their word. The window's own container lists reconcile the same way (`ports::saw`). Switching engines, removing one and quitting end every forward. A dropped connection starts again after 1, 2, 4, 8, 16 and then 30 s, back to 1 s after a forward stayed up 30 s.
- **Local domains.** Names are built as for an engine here, with each published TCP port read as if on loopback, so forwarding never moves a name to another container. A name routes to its forward's local port, or waits (`Status.waiting`). The `unsupported` field went: nothing sets it now. The MCP tool `list_local_domains` returns `waiting` in its place.
- **Live tests.** `engine::remote::live` runs nginx in the remote engine published on the host's loopback, forwards it, fetches it at 127.0.0.1 and `[::1]`, checks the owner listens on loopback only, times requests against the echo, kills the container and sees the forward go, delays the host 50 ms, switches engines, forwards a port nothing listens on, and forwards with a key marked `no-port-forwarding`. The harness image gained `tc`, and the Podman test's container uses `--network bridge`, since the Podman image's `containers.conf` puts containers on the host's network, which drops `--publish`.
