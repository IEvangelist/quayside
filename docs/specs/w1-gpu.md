# GPUs for containers

Backlog id `w1-gpu`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | run-dialog, stats |

Why: Docker and Podman support NVIDIA GPUs on WSL 2, and Rancher Desktop users ask for it ([rancher-sandbox/rancher-desktop#3968](https://github.com/rancher-sandbox/rancher-desktop/issues/3968), 37 reactions).

Backend:
- `src-tauri/src/host/gpu.rs` detects GPUs: on Windows, DXGI adapters and `nvidia-smi -L` (including WSL's copy); on Linux, `/dev/dri`, `nvidia-smi`, and CDI specs in `/etc/cdi` and `/var/run/cdi`; on macOS, it says what Podman's krunkit offers. Detection is cached per launch.
- Engine support:
  - Docker: device requests, plus the NVIDIA runtime or CDI devices reported by `docker info`.
  - Podman: CDI `nvidia.com/gpu=all`; in a WSL machine, check for the NVIDIA container toolkit and offer a checklist to install it.
  - WSL Containers: its GPU access, if `wslc run` exposes it.
  - Apple: Not supported, with the reason.
- Run spec: `gpus` (None, All, or a list) and CDI `devices`. Compose `gpus:` and device reservations apply per engine.
- Check GPU: a job that runs `nvidia-smi` in a pinned CUDA base image (the size shown first) and reports the driver and CUDA versions.
- Stats: GPU use and memory for containers with GPUs, sampled every 2 s and only while their Stats tab is open.

Frontend: a GPUs field in the Run dialog (None, All, or Choose from the detected GPUs, each with name, memory and driver); a GPU chip on containers that have one; a GPU chart on Stats; a GPU readiness row in Settings > Engines with Check GPU.
Tests: unit (parsers against real `nvidia-smi` output, CDI specs, the run spec per engine); live tests skipped without a GPU (run by hand on a GPU machine); flows (a demo scenario with GPUs); DOM.
Performance: detection takes under 200 ms, once per launch; GPU sampling only on Stats.
Docs: a new `gpus` page; Run dialog docs; compatibility rows. Shots `run-dialog-gpu`, `container-stats-gpu`. CHANGELOG.
