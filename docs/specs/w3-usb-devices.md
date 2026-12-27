# USB and serial devices for containers

Backlog id `w3-usb-devices`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `usb-devices` |
| Depends on | [w1-gpu](w1-gpu.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | run-dialog, wsl |

Why: [microsoft/WSL#2195](https://github.com/microsoft/WSL/issues/2195) (371 reactions) and [#4322](https://github.com/microsoft/WSL/issues/4322) (200); [docker/for-mac#900](https://github.com/docker/for-mac/issues/900) (238); [docker/for-win#1018](https://github.com/docker/for-win/issues/1018) (46).
- Windows, through usbipd-win: detect it and offer to install it (winget, or a pinned MSI with a checksum), list devices, Share (bind, which needs administrator rights once), Attach to WSL, and an auto-attach option. Devices then appear inside the WSL VM for Docker Engine in WSL and for the Podman machine. WSL Containers refuses devices, and the UI gives the reason.
- Linux: native devices from `/dev` and udev. macOS: not supported, with the reason.
- Run dialog: a Devices picker mapping a host device to a path in the container. Compose `devices:` applies per engine.
- A Devices page with a lamp per device (Not Shared, Shared, Attached to WSL, In Use by <container>), refreshed from usbipd's state only while the page is open.
- Tests: parsers, flows (demo devices), DOM; live tests are run by hand, since CI has no USB devices. Docs: a new `usb-devices` page. Shots `devices`, `run-dialog-devices`. CHANGELOG.
