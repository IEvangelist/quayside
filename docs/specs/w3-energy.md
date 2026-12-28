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

## As built

- `src-tauri/src/energy`: `model.rs` is the power model, the Teads curve over a 28 W laptop or 65 W desktop base power with the sources cited, charging each engine and container its CPU-time share of what work adds over idle. `probe/` reads each OS's counters as the user: `NtQuerySystemInformation`, `GetSystemTimes` and the battery state on Windows; `proc_pid_rusage` (with `ri_energy_nj`), Mach host ticks and IOKit's power sources on macOS; `/proc`, `/sys/class/power_supply` and RAPL (only `intel-rapl:N`, and only when readable) on Linux. `sampler.rs` turns two looks into a sample per engine, keeps an hour, calibrates the rated power from RAPL or from how the battery's draw follows the load (at least 12 readings, R² of 0.5 or better, within 0.3 to 4 times the base), and finds an engine busy while idle (3% of a CPU for 2 minutes with no container running).
- Engines are found by their processes: WSL Containers' session VMs, WSL's VM (shared by Docker Engine, Podman and other distros, and counted for an engine only when it has its own helpers or Quayside listed its containers) and Docker Desktop's and Podman's helpers on Windows; the engines' VM processes on macOS; the daemons and every process under `containerd-shim` or `conmon` on Linux. A remote engine reports `stats.energy` unsupported.
- The background task checks the power source every 30 s and samples every 10 s only on battery; a Stats tab asks for samples every 10 s while it shows. Which containers run comes from the container list and the event stream: always for the engine in use, and for 30 minutes after the last list for an engine Quayside switched from. Off, nothing is read and the samples are dropped.
- The window: Energy (estimated) and the engine's processes on the Stats tab, with what's measured or why nothing is; on battery, a status bar note naming an engine busy while idle, with a popover of every engine's processes. The insight (`engineIdleCpu`, Windows and macOS) recommends Resource saver for the engine in use while it's off, and says nothing of that engine while it's on; for another engine, which Resource saver doesn't rest, it recommends stopping it.
- Agents get `get_energy` in an `energy` toolset (Labs), and the command line `quayside energy`. Shots also cover `status-energy` and `insight-engine-idle`.
