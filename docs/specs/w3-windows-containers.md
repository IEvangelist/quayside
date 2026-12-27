# Windows containers as a fifth engine

Backlog id `w3-windows-containers`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `windows-containers` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine-core, dockerapi, workflows |

Why: [rancher-sandbox/rancher-desktop#255](https://github.com/rancher-sandbox/rancher-desktop/issues/255) (69 reactions) and [#3999](https://github.com/rancher-sandbox/rancher-desktop/issues/3999). Docker Desktop switches modes instead of running both kinds at once.
- `EngineKind::WindowsContainers` (Windows only), with a setup timeline:
  - the Windows edition supports containers;
  - the Containers feature, turned on with administrator rights (restart needed);
  - Hyper-V for Hyper-V isolation (optional);
  - Docker's static binaries, pinned with checksums, installed in Quayside's tools folder;
  - `dockerd` registered as a service listening on `npipe:////./pipe/quayside_windows_engine`, so it never takes `docker_engine`, and started.
- The backend reuses the Docker CLI paths with that endpoint, and capabilities name what Windows containers can't do. The Run dialog offers isolation (process or Hyper-V). Images and Explore show whether an image's OS version matches this PC's build, since process isolation needs a match.
- The engine switcher shows it beside the Linux engines, and the Docker API proxy forwards to it while it's active.
- Tests: unit; live on GitHub's `windows-latest` (it has Docker with Windows containers) through a new `windows` choice in `live.yml`; flows; DOM.
- Docs: the Windows containers section of `engines.md`; a Windows containers column in the compatibility matrix. Shots `engine-windows-setup`, `windows-containers`. CHANGELOG.
