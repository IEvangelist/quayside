# A container's connections

Backlog id `container-connections`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [Trace a request](../../website/content/docs/networks.md#tracing-a-request) (its helper) |
| Touches | `netdiag/connections.rs`, a container's Network tab, the demo |

Why: the network map shows which containers could reach each other, and a trace tests one path on demand. Neither says which containers are talking right now. When an app misbehaves, the first question is often "who is calling this, and what is it calling?"

## What it shows

- A **Connections** section on a container's Network tab, below Trace a Request. Its count is the number of peers with a connection open now.
- **Connect to it**: containers, the engine host and addresses that opened a connection to a port the container listens on. **It connects to**: where the container opened connections itself.
- Each row names the peer (a container's name links to its own Network tab), the port and what usually runs there (`postgres`, `redis`, `https`), how many connections are open now, or **Closed**, and when it was last seen.
- A small drawing puts callers on the left and callees on the right, up to 8 each with "and N more". It's hidden from screen readers; the tables carry the same facts.
- Peers are kept for a day and the list holds at most 200. Loopback, unspecified addresses and closed sockets are skipped.
- States: stopped (asks to start it), networking off, host network, Windows containers (unsupported), helper missing (**Pull Helper and Watch**), a failed look, and watching.

## How

- A `busybox:1.37` helper (`quayside-helper-conn-<hex>`, labelled `dev.quayside.helper=netdiag`) joins the container with `--network container:<id>`, runs `sleep 120` with `--rm`, and is replaced after 100 s. Every 5 s Quayside runs `cat /proc/net/tcp /proc/net/tcp6` in it with `exec`. Exec events don't change any list, so the polling doesn't refetch containers, images or networks.
- A row is incoming when its local port is one the container listens on, and outgoing otherwise. IPv4 addresses in `tcp6` read as IPv4.
- Peers are named from the network topology (container addresses, each network's gateway as the engine host), cached for 60 s and read again after 15 s when an unknown private address shows up.
- When an exec fails (the container restarted and the helper's namespace went with it), the helper is made again once. Leaving the tab calls `container_connections_stop`, which removes the helper.

## Tests

- Rust: parsing both tables, which side opened a connection, naming peers, counting sockets and preferring the open state, forgetting old peers and bounding the list. Live: `netdiag::connections::live::live_connections` runs a server and a client and checks each sees the other and no helper is left.
- Flows `e2e/flows/container-connections.mjs`: watching and following a peer, pulling the helper, a quiet container and a stopped one, a refused look. a11y routes for watching and helper missing.

## Performance

| Measure | Budget |
|---|---|
| Per look | One `exec` of `cat`; no list refetch |
| Engine calls per minute with the tab open | About 12 execs, plus a topology read at most once a minute |
| With the tab closed | No helper, no timer |
