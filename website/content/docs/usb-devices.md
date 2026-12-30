---
title: USB devices
share: Give containers your USB and serial devices
description: Share a USB device with WSL through usbipd-win, attach it, and give containers its serial port or device node from the Run dialog or a compose file.
---

The **Devices** page lists this computer's USB devices and where each one is, and the Run dialog gives them to containers. On Windows, containers run in a Linux VM that has no USB devices of its own, so [usbipd-win](https://github.com/dorssel/usbipd-win) hands a device from Windows to WSL, where Docker Engine and Podman give it to containers. On Linux, containers have this computer's devices as they are. USB devices is a [Labs](/docs/labs) feature: turn it on in **Settings** > **Labs**.

::shot devices | The Devices page on Windows: a CH340 serial adapter attached to WSL and in use by esphome, an Arduino Uno shared and waiting, and a keyboard receiver, a J-Link and a webcam that only Windows uses

## Each engine and your devices

| Engine | What its containers can have |
|---|---|
| Docker Engine on Windows, in a WSL distro or Docker Desktop | The devices you attach to WSL |
| Podman on Windows | The devices you attach to WSL, in the Podman machine |
| Docker Engine and Podman on Linux | This computer's devices. Rootless Podman gives a container only the devices your user can open, so serial ports usually need you in the `dialout` group |
| WSL Containers | None. It can't pass devices into containers, so the Devices page and the Run dialog say so |
| Every engine on a Mac | None. Docker's, Podman's and Apple's Linux VMs can't reach the Mac's USB devices |

::engines USB devices for containers

## Set up usbipd-win

Without usbipd-win, the Devices page lists what it takes, then what installing changes on this computer before anything does:

1. Install usbipd-win, once. Windows asks for administrator rights.
2. Share a device, once for each device. Windows asks for administrator rights again.
3. Attach it to WSL. That needs no administrator rights.

::shot devices-setup | The Devices page without usbipd-win: the steps it takes, what installing changes, the winget command it runs, and Install with winget

Installing adds the `usbipd` service, which starts with Windows and shares only the devices you choose, and a Windows Firewall rule that lets your local network reach it on TCP port 3240. **Install with winget** runs `winget install --exact --id dorssel.usbipd-win`, which checks the installer's hash. Without winget, or with **Use the Installer**, Quayside downloads usbipd-win 5.3.0's installer from its GitHub release (4.5 MB), checks it against the SHA-256 the release lists, and runs it. Either way the install runs in [Activity](/docs/activity) with what it prints.

Quayside drives usbipd-win 4.0.0 and later. With an older one, the page offers **Update usbipd-win**, which keeps the devices you shared.

## Share and attach a device

Each device has a lamp:

| Lamp | Meaning |
|---|---|
| Not shared | Only Windows uses it |
| Shared | usbipd-win may hand it to WSL. Windows keeps using it until it's attached |
| Attached to WSL | WSL has it, and Docker Engine and Podman can give it to containers. Windows can't use it |
| In use by | A running container has it. The container's name links to its page |
| Unplugged | Shared before and not plugged in now, listed under **Shared, not plugged in** |
| Can't be shared | It's on a USB hub usbipd-win can't share from. Plug it into a port on the computer itself |
| Available | On Linux, containers can have it as it is |

**Share…** says what sharing changes and shows the command it runs, such as `usbipd bind --busid 1-4`. Sharing a keyboard, mouse, security key, drive, Bluetooth adapter or network adapter also says what Windows loses while it's attached. **Share with Force** is for a device Windows won't let go of: Windows then can't use the device at all until you stop sharing it and restart Windows.

::shot devices-share | Share for a Logitech keyboard receiver: Windows asks for administrator rights once, other computers on the local network can attach it too, a warning that Windows can't use a keyboard while it's attached to WSL, Share with Force, and the usbipd bind command

**Attach** hands a shared device to WSL through the distro of the engine you're using: Docker Engine's distro, or the Podman machine. Once it's there, the row lists its paths where the containers run, such as `/dev/ttyUSB0` for a serial adapter and `/dev/bus/usb/001/002` for the whole device, each with a button that copies its `--device` flag. **Detach** gives the device back to Windows. When a running container uses it, Quayside names the container and asks first.

**Stop Sharing…** in a device's menu unshares it, also when it isn't plugged in. Windows asks for administrator rights.

### Attach automatically

A shared device's **Attach automatically** switch keeps it attached while Quayside runs: usbipd-win's own `usbipd attach --auto-attach` attaches it again whenever it's plugged in or WSL restarts. Quayside starts it when Docker Engine or Podman in WSL becomes the engine in use, and stops it when you turn the switch off, turn the feature off or quit. Detaching a device, or no longer sharing it, turns the switch off for it, since usbipd-win would attach it again at once. Quayside keeps the choice in `usb-devices.json` in its data folder.

## Give a container a device

The Run dialog's **Devices** field gives a new container devices from where the engine runs. Each row takes a device's path and, if it should have another name inside, a path in the container. The devices Quayside found are a press away, serial ports first, and any path under `/dev` can be typed. When a shared device isn't attached yet, the field says so and links to the Devices page.

::shot run-dialog-devices | The Run dialog's Devices field giving the container /dev/ttyUSB0 from the CH340 adapter, with the whole device at /dev/bus/usb/001/002 offered below

Editing a container keeps its devices, and changing them recreates it like any other change on the [container's page](/docs/container-details#editing-a-container). On WSL Containers the field is turned off and says why.

The same from the command line:

```powershell
docker run --rm -it --device /dev/ttyUSB0 python:3.12-slim
podman run --rm -it --device /dev/serial/by-id/usb-1a86_USB_Serial-if00-port0:/dev/esp python:3.12-slim
```

A device's name under `/dev/serial/by-id/` stays the same in any port, while `/dev/ttyUSB0` and `/dev/ttyACM0` are numbered in the order devices arrive.

## In compose files

Apps pass a service's `devices:` to Docker Engine and Podman:

```yaml
services:
  esphome:
    image: ghcr.io/esphome/esphome
    devices:
      - /dev/ttyUSB0:/dev/ttyUSB0
```

On WSL Containers, the app's [checks](/docs/apps#checks-before-starting) stop it before it starts, since WSL Containers can't apply `devices:`. On Windows, attach the device before the app starts: Docker won't start a container whose device isn't there.

## Resource saver

While [Resource saver](/docs/engines#resource-saver) is on, it doesn't rest a WSL distro or a Podman machine with a USB device attached, since stopping it would detach the device. **Settings** > **Resource saver** says "A USB device is attached to WSL, and resting would detach it". Detach the device to let the engine rest.

## Reading devices

The Devices page reads usbipd-win's state as soon as a device is plugged in or removed, which Windows tells Quayside about, and every 30 seconds while the page shows; it never reads it otherwise. The note at the foot of the page says how long the last read took. Where the containers run is read only when the attached devices change, with a short script in the engine's WSL distro or Podman machine, which takes about 1.5 seconds through `wsl.exe`. Quayside never starts a distro to look inside it. On Linux the page reads `/sys` instead, as soon as a device's node appears or goes under `/dev/bus/usb`, and every 30 seconds.

## Agents and the command line

Through the [MCP server](/docs/mcp-server), the `devices` toolset has `list_usb_devices`, with each device's state, its paths for containers and the containers using it, `attach_usb_device`, which asks you every time, and `detach_usb_device`, which asks you first. `run_container` takes `devices` from the paths `list_usb_devices` shows for a device attached now, such as `["/dev/ttyUSB0"]` or `/dev/bus/usb/001/002`, and asks every time, since the container can talk to the device directly; no **Allow for This Session** or **Allow Changes** covers it. Any other path, such as a disk, `/dev/mem` or the whole `/dev/bus/usb`, is refused with the reason. Sharing needs administrator rights, so an agent asks you to share a device on the Devices page.

::shot mcp-device-asks | An agent asking to run ESPHome with the USB serial adapter attached now, named under Reaches this computer

From a terminal, `quayside devices` lists the same, and `quayside devices attach 2-1` and `quayside devices detach 2-1` ask before they change anything. [Command line](/docs/command-line) has the options.

## Troubleshooting

[Troubleshooting](/docs/troubleshooting#a-usb-device-doesnt-reach-a-container) covers a device that doesn't show up in a container, a firewall in the way, and WSL kernels that can't take USB devices.
