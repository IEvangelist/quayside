# Remote engines over SSH

Backlog id `w2-remote-engines`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine-core, dockerapi |

Why: [orbstack/orbstack#222](https://github.com/orbstack/orbstack/issues/222) and [podman-desktop/podman-desktop#15000](https://github.com/podman-desktop/podman-desktop/issues/15000). Podman Desktop, Pods and iongion's Container Desktop do it.
- Add Remote Engine, from the engine switcher: the host (from `~/.ssh/config` or typed), the user, a key or the agent, and the engine (Docker or Podman), then a test timeline: SSH connects, engine found, version, API reachable, round-trip time.
- Docker: a Docker context with `host=ssh://user@host`. Quayside's calls use the context, and the Docker API proxy forwards through `docker system dial-stdio`. Podman: `podman system connection add`, with the remote socket path.
- Model: a remote engine is a Docker or Podman engine with a location (the host); `EngineKind` stays as it is and Backend gains the location. Features that need this PC's files (bind mounts from here, Watch, moving engine data) are disabled with the reason, and port links use the remote host.
- A REMOTE chip with the host shows on the switcher and the status bar, with a latency lamp.
- Windows: needs the OpenSSH client, and checks the ssh-agent service.
- Tests: SSH config parsing, URIs, live (an sshd container running Docker or Podman, on Linux CI), flows, DOM. Performance: one long-lived event stream per remote engine; connections reused with ControlMaster on macOS and Linux; latency measured and shown.
- Docs: `engines.md` (remote engines); compatibility rows. Shots `remote-engine-add`, `engine-switcher-remote`. CHANGELOG.
