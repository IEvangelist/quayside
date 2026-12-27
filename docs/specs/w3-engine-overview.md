# Every engine at once

Backlog id `w3-engine-overview`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w3-windows-containers](w3-windows-containers.md), [w2-remote-engines](w2-remote-engines.md) |
| Touches | engine-core (read) |

- Engines page (`#/engines`): each detected engine (local, remote, Windows) with a lamp, version, location, running and total containers, current CPU and memory, disk used and its last event, plus Switch.
- Search across running engines for containers and images by name, with results grouped by engine.
- One list call per running engine every 10 s, only while the page is open.
- Tests, flows, DOM. Docs: `engines.md`. Shots `engines-overview`. CHANGELOG.
