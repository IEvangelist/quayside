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

## As built

- `src-tauri/src/usb`: `usbipd.rs` reads usbipd-win's `state` JSON, and its `list` table in any language when that fails, and words its errors in plain sentences (`explain`). Every command it builds takes checked bus ids, GUIDs and distro names. `bind` and `unbind` run in a PowerShell that Windows starts with `-Verb RunAs`, which writes usbipd-win's own output to files Quayside reads. `nodes.rs` is a POSIX `sh` probe of `/sys/bus/usb` for each device's ids, strings, serial ports and stable `/dev/serial/by-id` names, run in the engine's WSL distro or Podman machine on Windows and on the computer itself on Linux. `auto.rs` keeps the devices to attach automatically in `usb-devices.json` and runs usbipd-win's own `attach --auto-attach` loop for each, in Quayside's job object.
- Installing: winget (`dorssel.usbipd-win`) when it's there; otherwise usbipd-win 5.3.0's MSI from its GitHub release, checked against the SHA-256 the release lists, then `msiexec /passive`. Quayside drives 4.0.0 and later.
- The Devices page reads `usb_devices` every 3 s while it shows. `usb_engine` runs the probe only when what's attached changes and never starts a distro, and `containers_devices` reads each container's `HostConfig.Devices` once.
- The Run dialog's Devices field writes `RunSpec.devices` (`--device`), which editing a container now keeps; it used to drop them. Compose `devices:` already went to Docker Engine and Podman, and the checks before starting already stop it on WSL Containers.
- Resource saver holds the engine awake for each attached device, only where it rests by stopping a WSL distro or a Podman machine. `InUse::Devices` words the reason, and a rest asked for anyway is refused with it.
- Detaching or unsharing a device turns off attaching it automatically first, or usbipd-win's loop would attach it again. A shared device that isn't plugged in is unshared by its GUID (`unbind --guid`).
- Agents get a `devices` toolset (`list_usb_devices`, `attach_usb_device`, `detach_usb_device`), and `run_container` takes `devices`, checked by `nodes::device_spec`. The command line gets `quayside devices` with `attach` and `detach`. Sharing stays in the window, where Windows asks for administrator rights.
- The live tests (`usb::live`) only read and run by hand; docs/compatibility.md says how to run them with a device attached. Shots: `devices` (with Mac and Linux), `devices-setup`, `devices-share`, and `run-dialog-devices` (with Linux).
