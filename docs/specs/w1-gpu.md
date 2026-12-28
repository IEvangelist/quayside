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

As built:
- WSL Containers' `wslc run --gpus all` gives a container WSL's `/dev/dxg` and Direct3D 12 libraries on any GPU, and CUDA where NVIDIA's driver put its WSL libraries. It takes every GPU or none, and records it only in its list's metadata label, which `engine/gpus.rs` reads.
- Without an NVIDIA GPU, Docker Desktop's `--gpus all` fails, but `--device /dev/dxg` with WSL's libraries works, so Docker Engine in WSL and Podman machines offer DirectX 12 as their **All**. Both were proved on an AMD Radeon 860M: an Ubuntu 24.04 container's OpenGL renderer reads `D3D12 (AMD Radeon(TM) 860M Graphics)`.
- Check GPU runs the CUDA image only with an NVIDIA GPU, after showing its size. Without one it looks for `/dev/dxg` where the engine runs (WSL Containers' VM, Docker's distro, a Podman machine) and pulls nothing.
- Podman on a Mac can give containers the Mac's GPU through Vulkan on a krunkit machine; its row says how to make one.
- Agents get `get_gpus`, and `run_container` takes `gpus: "all"`. An app's checks flag GPU requests the engine can't meet.
- Detection takes 6 ms on the test PC. GPU use is sampled 30 times a minute on a GPU container's Stats tab and nowhere else. Startup JavaScript grows by 6 KB, for the Containers list's chip; the rest loads with its page ([performance.md](../performance.md#gpus)).
