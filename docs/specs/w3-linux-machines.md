# Linux machines and snapshots

Backlog id `w3-linux-machines`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `linux-machines` |
| Depends on | [w1-wsl-integration](w1-wsl-integration.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | wsl |

Why: [orbstack/orbstack#11](https://github.com/orbstack/orbstack/issues/11) (419 reactions) asks for custom VM images; OrbStack, Lima and Colima manage Linux machines.
- Machines page (`#/machines`): WSL distros on Windows, Lima instances on macOS and Linux when `limactl` is present, Apple's `container machine` on macOS 26, and Podman machines (start and stop).
- Create from pinned root filesystems (Ubuntu, Debian, Fedora, Alpine) with checksums: `wsl --import` on Windows, `limactl create` from a template, or `container machine create`.
- Start, Stop, Terminal (`wsl -d`, `limactl shell`), Files, Set Default, Duplicate, and Delete (the confirmation names the disk size).
- Snapshots: WSL exports (zstd) in Quayside's data folder with timestamps, Restore as new or in place, and Lima snapshots where supported, with sizes and retention.
- Ties in with WSL integration's per-distro switch.
- Tests: parsers; live (import, export and restore a throwaway Alpine distro); flows; DOM. Docs: a new `machines` page. Shots `machines`, `machine-snapshots`. CHANGELOG.
