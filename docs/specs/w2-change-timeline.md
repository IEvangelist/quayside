# What changed before it broke

Backlog id `w2-change-timeline`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `change-timeline` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | appmodel, events |

Why: Radar shows a change timeline for Kubernetes; nothing does it for local containers.
- Recorder: engine events (create, start, die, health, update, rename, destroy); Quayside's actions (Apply Changes with the Compose diff, recreate, an image change with old and new digests, scale, Watch rebuilds, AI fixes, and agent actions with the agent's name); Compose file changes (a hash and a capped diff). JSON lines per app and container under `timeline/` in the data folder, capped at 5 MB each and 30 days.
- A Timeline tab on apps and containers, grouped by day. Each entry has a lamp, a title, who did it (You, Watch, an agent, the engine) and details (diffs, and digests linking to Compare). Logs Around This opens the logs a minute either side; Diagnose From Here sends that stretch to the assistant as evidence. Diagnose includes recent entries anyway.
- Tests: recorder unit tests, file caps, flows, DOM. Performance: an append takes under 1 ms; reading 1,000 entries takes under 50 ms. Docs: `app-details.md`; `container-details.md`; `labs`. Shots `app-timeline`. CHANGELOG.
