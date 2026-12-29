# usbipd-win output

Recorded output from usbipd-win, for the parsers in `src-tauri/src/usb/usbipd.rs`. This PC has no usbipd-win and its tests never run it, so each file is output someone pasted into an issue in [dorssel/usbipd-win](https://github.com/dorssel/usbipd-win), kept byte for byte apart from what this list says.

| File | From | Notes |
|---|---|---|
| `state-jlink.json` | [#835](https://github.com/dorssel/usbipd-win/issues/835), "Attached 8-2" | Three SEGGER J-Links, two attached to WSL and one not shared. The issue pasted the devices; the `{ "Devices": [` around them is added, as `usbipd state` writes it, and the comma after the last one is dropped |
| `state-unplugged.json` | [#835](https://github.com/dorssel/usbipd-win/issues/835), after power cycling 9-2 | A shared device that's no longer plugged in: `BusId` is null, `PersistedGuid` stays. Wrapped the same way |
| `state-utf8.json` | [#827](https://github.com/dorssel/usbipd-win/issues/827) | A whole `usbipd state` on a Chinese Windows: usbipd-win writes UTF-8 whatever the console's code page |
| `list-fr.txt` | [#977](https://github.com/dorssel/usbipd-win/issues/977) | French descriptions, one device attached, an empty `Persisted:` |
| `list-de-persisted.txt` | [#804](https://github.com/dorssel/usbipd-win/issues/804) | German descriptions, after a failed attach left the CH340 under `Persisted:` |
| `list-cjk.txt` | [#1204](https://github.com/dorssel/usbipd-win/issues/1204) | Chinese descriptions, usbipd-win 5.0.0, no `Persisted:` section in the paste |
| `list-forced.txt` | [#1465](https://github.com/dorssel/usbipd-win/issues/1465) | `Shared (forced)`, and a description cut at 60 characters with `...` |
| `list-misaligned.txt` | [#1074](https://github.com/dorssel/usbipd-win/issues/1074) | The paste lost the padding before `Attached` |
| `attach-ok.txt` | [#1204](https://github.com/dorssel/usbipd-win/issues/1204) | What a successful `usbipd attach --wsl --busid 1-2` writes to stderr |
| `attach-not-shared.txt` | [#977](https://github.com/dorssel/usbipd-win/issues/977) | Attaching a device that isn't shared |
| `attach-error-state.txt` | [#804](https://github.com/dorssel/usbipd-win/issues/804) | The Linux side's usbip refusing a CH340 |
| `auto-attach.txt` | [#1465](https://github.com/dorssel/usbipd-win/issues/1465) | `--auto-attach`, with its endless loop's lines |
| `version.txt` | [#1204](https://github.com/dorssel/usbipd-win/issues/1204) | `usbipd --version` on 5.0.0 |

The messages Quayside reads in plain words, such as "There is no WSL 2 distribution running", are quoted from usbipd-win 5.3.0's source (`Usbipd/Wsl.cs`, `Usbipd/CommandHandlersCli.cs` and `Usbipd/ConsoleTools.cs`), where each is a fixed string.

`probe-*.txt` are what Quayside's own probe (`PROBE` in `src-tauri/src/usb/nodes.rs`) prints: `probe-wsl-empty.txt` from this PC's WSL with nothing attached, and `probe-ch340.txt` and `probe-linux.txt` written to the probe's format for a CH340 serial adapter attached to WSL and a Linux computer with an Arduino Uno, a CP2102 and a keyboard.
