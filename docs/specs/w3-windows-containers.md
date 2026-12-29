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
  - Docker's static binaries, pinned with checksums, downloaded into Quayside's tools folder, then copied into `C:\Program Files\Quayside Windows Engine` and checked again there, since a LocalSystem service must not run a binary the user can change;
  - `dockerd` registered as a service listening on `npipe:////./pipe/quayside_windows_engine`, so it never takes `docker_engine`, with its data in `C:\ProgramData\Quayside Windows Engine`, `isolation=process` as its default, demand start, and the user's account allowed to start and stop it and use the pipe, so only setup and removal need an administrator. All of setup's administrator steps run in one elevated PowerShell script behind one prompt.
- The backend reuses the Docker CLI paths with that endpoint, and capabilities name what Windows containers can't do: BuildKit (the engine builds with the classic builder), pausing, the debug shell and everything else that runs BusyBox (volume browsing, save points, network traces), and registry mirrors. Networks are created with the `nat` driver. The Run dialog offers isolation (process or Hyper-V). Images and Explore show whether an image's OS version matches this PC's build, since process isolation needs a match. The fit rules live in `src/lib/windowsFit.ts` and `engine::windows::images`, and both test against `src-tauri/tests/fixtures/windows/fit.json`.
- The engine switcher shows it beside the Linux engines, and the Docker API proxy forwards to it while it's active. Resource saver rests it by stopping the service; energy estimates count `dockerd`, its shims and each process-isolated container's processes under `CExecSvc`. Portability compares the Linux engines only.
- Tests: unit; live on GitHub's `windows-latest` (it has Docker with Windows containers) through a new `windows` choice in `live.yml`; flows; DOM.
- Docs: the Windows containers section of `engines.md`; a Windows containers column in the compatibility matrix. Shots `engine-windows-setup`, `windows-containers`, `windows-images`. CHANGELOG.
