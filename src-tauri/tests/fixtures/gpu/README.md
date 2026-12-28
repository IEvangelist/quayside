# GPU fixtures

Real output for the GPU parsers in `src/engine/gpus.rs` and `src/host/gpu`. Files from this project's test PC (an AMD Radeon 860M, no NVIDIA GPU) were captured there; the NVIDIA ones are copied as published, since neither the test PC nor CI has an NVIDIA GPU.

| File | What | Source |
|---|---|---|
| `docker-info-desktop.json` | `docker info --format '{{json .}}'` on Docker Desktop 29.10.2, trimmed to the fields Quayside reads (runtimes without their status) | Test PC |
| `docker-desktop-cdi.json` | Docker Desktop's CDI spec, `/etc/cdi/docker-desktop.json` in its VM | Test PC |
| `docker-inspect-gpus.json` | `HostConfig` from `docker inspect` for `--gpus all`, `--gpus '"device=0,1"'`, `--gpus 2`, `--device docker.com/gpu=webgpu` and `--device /dev/dxg -v /usr/lib/wsl:/usr/lib/wsl:ro` | Test PC, Docker Desktop 29.10.2 |
| `wslc-list-gpus.json` | `wslc list --all --no-trunc --format json` with one container started with `--gpus all` and one without | Test PC, WSL Containers 3.1.0 |
| `wslc-inspect-gpus.json` | `wslc inspect` of the container started with `--gpus all`: nothing about GPUs | Test PC, WSL Containers 3.1.0 |
| `docker-desktop-gpus-amd.txt` | `docker run --gpus all` on Docker Desktop with only an AMD GPU | Test PC, Docker Desktop 29.10.2 |
| `nvidia-smi-wsl.txt` | `nvidia-smi` in WSL 2, driver 552.12 | [microsoft/WSL#11589](https://github.com/microsoft/WSL/issues/11589#issuecomment-2118529741) |
| `nvidia-smi-container.txt` | `nvidia-smi` in a container, driver 535.86.10 | [NVIDIA Container Toolkit, sample workload](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/sample-workload.html) |
| `nvidia-smi-podman.txt` | `nvidia-smi` in a Podman container with two GPUs (the processes table left out) | [NVIDIA/nvidia-container-toolkit#1013](https://github.com/NVIDIA/nvidia-container-toolkit/issues/1013) |
| `nvidia-smi-L.txt` | `nvidia-smi -L` on an eight-GPU host | [NVIDIA/nvkind README](https://github.com/NVIDIA/nvkind/blob/b2a7778f014079daefdd81c13257540cf399fe45/README.md#L42-L50) |
| `nvidia-smi-query-permissions.csv` | `nvidia-smi --query-gpu=... --format=csv` where values read `[N/A]` and `[Insufficient Permissions]` | [Stability-AI/StableSwarmUI#388](https://github.com/Stability-AI/StableSwarmUI/issues/388) |
| `cdi-nvidia-0.7.0.yaml` | The start of a spec from `nvidia-ctk cdi generate` (CDI 0.7.0) | [JaimeStill/spike-ai-pipeline](https://github.com/JaimeStill/spike-ai-pipeline/blob/6a631f13ee3f6a13da7386455b67d82c0a90c355/scripts/testdata/host-update/cdi-current.yaml#L1-L12) |
| `cdi-nvidia-gpu0.yaml` | An older spec with devices named `gpu0` and `all` | [NVIDIA/nvidia-container-toolkit#38](https://github.com/NVIDIA/nvidia-container-toolkit/issues/38) |
| `cdi-nvidia-wsl.yaml` | A spec generated in WSL 2, with `/dev/dxg` | [NVIDIA container-toolkit merge request 289](https://gitlab.com/nvidia/container-toolkit/container-toolkit/-/merge_requests/289) |
| `nvidia-ctk-cdi-list.txt` | `nvidia-ctk cdi list` | [NVIDIA/nvidia-container-toolkit#2241](https://github.com/NVIDIA/nvidia-container-toolkit/issues/2241) |
| `podman-inspect-cdi.json` | `Config.CreateCommand` (up to the CDI device) and `HostConfig.Devices` of a container started with `--device nvidia.com/gpu=all` | [malaiwah/qwen38-27b-exl3](https://github.com/malaiwah/qwen38-27b-exl3/blob/8558b8ca3bba028f852f4b53167b79b4cd552f93/receipts/frontier-g01/g0/incumbent-a9/container-inspect.json) |
| `errors.txt` | NVIDIA's container toolkit and CDI errors, one a line | [#940](https://github.com/NVIDIA/nvidia-container-toolkit/issues/940), [#1011](https://github.com/NVIDIA/nvidia-container-toolkit/issues/1011), [#1853](https://github.com/NVIDIA/nvidia-container-toolkit/issues/1853), [#155](https://github.com/NVIDIA/nvidia-container-toolkit/issues/155#issuecomment-1817891098) |
