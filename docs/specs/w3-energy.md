# Energy estimates

Backlog id `w3-energy`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `energy` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | stats |

- Estimates per engine and container from CPU time and a device power model, plus measured sources where they exist: battery discharge on Windows, `proc_pid_rusage` energy for the VM processes on macOS, and RAPL on Linux when it's readable. Always labeled as estimates.
- Stats shows an Energy (estimated) chart. On battery, the status bar notes when engines keep the CPU busy while idle, and an insight suggests Resource Saver when an idle engine keeps using CPU.
- Samples every 10 s, only on battery or while the chart is open.
- Tests: the model against fixtures, flows, DOM. Docs: the Stats part of `container-details.md`; `labs`. Shots `stats-energy`. CHANGELOG.
