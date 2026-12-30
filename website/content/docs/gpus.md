---
title: GPUs
share: Give containers your GPU, with CUDA or DirectX 12
description: Give containers this computer's GPUs from the Run dialog or a compose file, see what each engine can give them, and check that it works.
---

Quayside finds the GPUs in your computer and tells you what each engine can give a container: CUDA on an NVIDIA GPU, DirectX 12 on any GPU Windows has a driver for, and `/dev/dri` on Linux. You choose GPUs when you run a container, a chip marks the containers that have one, and their Stats tab charts how busy the GPU is.

::shot settings-gpus | Settings > Engines > GPUs after Check GPU passed on WSL Containers

## Each engine and your GPU

**Settings** > **Engines** lists your GPUs under **GPUs**, then a row per engine with a lamp and a sentence on what its containers get. The rows come from what Quayside reads when it starts: DXGI's list of adapters on Windows, `nvidia-smi` when NVIDIA's driver is installed, and the render nodes and CDI specs on Linux. That takes a few milliseconds without NVIDIA's driver.

| Engine | With an NVIDIA GPU | With another GPU |
|---|---|---|
| WSL Containers | CUDA and DirectX 12, with `--gpus all` | DirectX 12, with `--gpus all` |
| Docker Desktop, or Docker Engine in a WSL distro | CUDA, through NVIDIA's container toolkit, which Docker Desktop includes | DirectX 12, through `/dev/dxg` and WSL's libraries |
| Docker Engine on Linux | CUDA, through NVIDIA's container toolkit or CDI | `/dev/dri`, for VA-API, Vulkan and OpenGL |
| Podman | CUDA, through CDI (`nvidia.com/gpu=all`) once NVIDIA's container toolkit is installed where it runs | DirectX 12 in a WSL machine, `/dev/dri` on Linux, and Vulkan on a Mac whose machine runs on krunkit |
| Apple Containers | None | None. Each container runs in its own VM, and Apple's Virtualization framework gives Linux VMs no GPU |

Docker on a Mac runs its containers in a Linux VM with no GPU, so its row says so.

::engines GPUs for containers

### DirectX 12 on WSL

WSL gives Linux every GPU Windows has a driver for, AMD, Intel and NVIDIA alike, through the device `/dev/dxg` and Direct3D 12 libraries in `/usr/lib/wsl/lib`. Apps built for DirectML or Direct3D 12 use it as it is, and Mesa's d3d12 driver turns it into OpenGL 4.6 (and Vulkan, through Dozen) for apps that need those. On an AMD Radeon 860M, an Ubuntu 24.04 container with Mesa reports its OpenGL renderer as `D3D12 (AMD Radeon(TM) 860M Graphics)` on both WSL Containers and Docker Desktop.

CUDA needs an NVIDIA GPU. With one, NVIDIA's Windows driver adds its CUDA libraries to the same folder, and containers get CUDA too.

The same container from the command line:

```powershell
wslc run --rm --gpus all ubuntu:24.04 ls -l /dev/dxg
docker run --rm --device /dev/dxg --volume /usr/lib/wsl:/usr/lib/wsl:ro ubuntu:24.04 ls -l /dev/dxg
```

## Give a container GPUs

The Run dialog's **GPUs** field offers **None** and **All**, and **Choose** where the engine can pass GPUs one at a time (Docker Engine and Podman on Linux). Under it, a sentence says what **All** gives on the engine you're using, with a chip for each kind of access: **CUDA**, **DirectX 12**, `/dev/dri` or **Vulkan**. **Choose** lists each GPU with its memory and driver.

::shot run-dialog-gpu | The Run dialog's GPUs field set to All, giving CUDA and DirectX 12 on WSL Containers

On WSL a container that gets a GPU sees every GPU, through one device. To run on one of several NVIDIA GPUs, set `CUDA_VISIBLE_DEVICES` in the container. When an engine can't give a container a GPU, the field is turned off and the sentence says why. If its row in **Settings** > **Engines** needs setup, a link takes you there.

Editing a container keeps its GPUs, and changing them recreates it like any other change on the [container's page](/docs/container-details#editing-a-container).

## In compose files

Apps start their services with the GPUs their compose file asks for, either form:

```yaml
services:
  llm:
    image: ollama/ollama
    gpus: all
  trainer:
    image: pytorch/pytorch
    deploy:
      resources:
        reservations:
          devices:
            - driver: nvidia
              count: 1
              capabilities: [gpu]
```

Before an app starts, its [checks](/docs/apps#checks-before-starting) compare the requests with what the engine can give:

| Finding | When |
|---|---|
| A problem | The engine can't give the service a GPU, or the compose file asks for NVIDIA's GPUs on a computer without one. On Docker Desktop the fix offers `/dev/dxg` and WSL's libraries instead, for apps built for DirectX 12 |
| A problem | `device_ids` on WSL Containers, which gives a container every GPU or none |
| A warning | A service on WSL Containers without an NVIDIA GPU gets DirectX 12, not CUDA |
| A note | `count` on WSL Containers, which gives every GPU whatever the count |

## Containers with GPUs

A **GPU** chip follows the container's ID on the [Containers](/docs/containers) page, and its tooltip says which GPUs and what they give it. The container's page shows the same under **GPUs**, with an edit button.

## GPU use

A container with GPUs shows charts for each GPU's use and memory on its Stats tab, read with `nvidia-smi` every 2 seconds. One `nvidia-smi` runs while the tab is open and its window shows, printing a reading every 2 seconds, and stops a few seconds after you leave the tab or hide the window. The use is the whole GPU's, shared with anything else that uses it.

::shot container-stats-gpu | ollama's Stats tab, with charts for its NVIDIA GeForce RTX 4090's use and memory under CPU, memory and network

Only NVIDIA's driver has `nvidia-smi`. Without it, the tab says where to see the GPU's use instead: Task Manager on Windows, Activity Monitor on a Mac.

## Check GPU

**Check GPU** on an engine's row proves what the row says. It finds your GPUs again, reads what the engine can give, then:

- With an NVIDIA GPU, it runs `nvidia-smi` in a container from NVIDIA's `nvidia/cuda:12.8.2-base-ubuntu24.04` image, pinned by its digest, and reports the GPUs, the driver and the CUDA version it supports.
- Without one, it looks for `/dev/dxg` and WSL's Direct3D 12 libraries where the engine runs: WSL Containers' own VM, Docker's WSL distro or the Podman machine. Nothing is pulled.

When the engine doesn't have the CUDA image yet, the row says it pulls the image from Docker Hub and how big it is (35 MB), and the button reads **Pull and Check (35 MB)**. Nothing is pulled until you press it.

Each step shows what it found and the command it ran. The result ends with a command to copy that gives a container the GPU, such as `wslc run --rm --gpus all ubuntu:24.04 ls -l /dev/dxg`. The check runs in [Activity](/docs/activity), so it carries on if you leave Settings, and **Cancel** stops it.

## Set up NVIDIA's container toolkit

Docker Engine in a WSL distro or on Linux, and Podman, need NVIDIA's container toolkit before they can give a container an NVIDIA GPU. Their row in **Settings** > **Engines** then reads **Needs setup** and lists the steps, each marked done or not, with the command to copy:

::shot settings-gpus-setup | Docker Engine in Ubuntu-24.04 needing NVIDIA's container toolkit: the driver is there, and installing the toolkit, configuring Docker and restarting it are left

| Engine | Steps |
|---|---|
| Docker Engine | Install NVIDIA's container toolkit from [NVIDIA's install guide](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html), run `sudo nvidia-ctk runtime configure --runtime=docker`, then restart Docker |
| Podman machine on Windows | Install the toolkit in the machine, then write its CDI spec with `podman machine ssh` and `sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml` |
| Podman on Linux | Install the toolkit, then `sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml` |
| Podman on a Mac | Make a machine on krunkit with `CONTAINERS_MACHINE_PROVIDER=libkrun podman machine init --now`; its containers get the Mac's GPU through Vulkan |

Until Docker Engine in a WSL distro has the toolkit, **All** gives containers DirectX 12. Docker Desktop includes the toolkit, so it needs no setup. After you run the steps, press the refresh button beside **Check GPU** to read the engine again.

When a container fails to start because of the toolkit, Quayside says what went wrong in plain words and keeps the toolkit's own message under it, as with "NVIDIA's container toolkit found no NVIDIA GPU in WSL" when Docker Desktop gets `--gpus all` on a computer without one. [Troubleshooting](/docs/troubleshooting#a-container-with-a-gpu-wont-start) lists the others.

## From a terminal

[`quayside gpus`](/docs/command-line) lists this computer's GPUs with their memory and driver, then what the engine in use can give containers, the steps left to set up and what the Run dialog offers. `--engine` asks about another engine on this computer. `quayside gpus check` runs Check GPU, printing each step as it settles; when it needs the CUDA image, it says how big it is and asks before pulling it.

```text
> quayside gpus
GPU                      VENDOR  MEMORY        DRIVER
NVIDIA GeForce RTX 4090  NVIDIA  24 GB         581.57
Intel UHD Graphics 770   Intel   8.0 GB shared
NVIDIA's driver supports CUDA 13.0, and WSL has its CUDA libraries.

✓ WSL Containers: Containers can use CUDA and DirectX 12.
Containers can use CUDA and DirectX 12 through WSL.
The Run dialog gives a container all of them.
```

## Agents

Through the [MCP server](/docs/mcp-server), `get_gpus` tells an agent your GPUs, what the active engine can give containers or needs first, and which containers have GPUs. `run_container` takes `gpus: "all"` and asks you first, like every change.
