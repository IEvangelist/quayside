# Remote engines' info

What `docker info --format '{{json .}}'` and `podman info --format json` print on a Linux host, read by `engine::remote::info` into the facts the portability check uses for a remote engine's column. Each was recorded on a Windows PC running Docker Desktop 29.10.2, from an engine started in a container just for that:

| File | How it was recorded |
|---|---|
| `docker-29-linux-amd64.json` | `docker:29-dind` (the image `engine::remote::live` uses), `dockerd` with its defaults |
| `docker-29-linux-amd64-nvidia.json` | The same, with `dockerd --add-runtime nvidia=/usr/bin/nvidia-container-runtime`, as NVIDIA's `nvidia-ctk runtime configure` sets up |
| `docker-29-linux-amd64-cdi.json` | The same, with a CDI spec for `nvidia.com/gpu=0` in `/etc/cdi`, which Docker 29 lists under `DiscoveredDevices` |
| `docker-29-linux-arm64.json` | `docker:29-dind` for `linux/arm64` under Docker Desktop's emulation, `dockerd --iptables=false --bridge=none --storage-driver=vfs` |
| `podman-5-linux-amd64-rootful.json` | `quay.io/podman/stable:v5` (the image `engine::remote::live` uses), as root |
| `podman-5-linux-amd64-rootless.json` | The same, as its `podman` user |

They're kept as printed, so the parser meets every field an engine adds.
