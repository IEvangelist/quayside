# Pods, Kubernetes YAML, Quadlet and secrets for Podman

Backlog id `w2-podman-extras`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | podman |

- Pods (`#/pods`, shown while Podman is active): a list with status, containers, infra and ports; create from containers; start, stop, restart and remove; a detail page with its containers and merged logs.
- Kube play: a YAML file or the editor, a dry-run summary of what it creates, then play (with replace). Generate Kubernetes YAML from a container or pod (view, copy, save).
- Quadlet, on Linux and on Podman machines with systemd: list units in `~/.config/containers/systemd`, generate a `.container` unit from a running container, enable and start it with `systemctl --user`, with status lamps.
- Secrets: list, create (the value is typed once and never logged or stored by Quayside) and remove; mount from the Run dialog.
- Checkpoint and restore with CRIU (rootful Podman on Linux; everywhere else, the reason).
- Tests: parsers, live on Podman in `live.yml`, flows, DOM. Docs: a new `podman` page. Shots `pods`, `podman-kube-play`, `podman-quadlet`. CHANGELOG.
