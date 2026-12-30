// USB devices for containers (docs/specs/w3-usb-devices.md): flows over the demo, and the states the
// accessibility audit visits. Scenarios come from demo/fixtures/features/w3-usb-devices.ts; without
// one, and with the flag on, it's a Windows PC with usbipd-win 5.3.0, a CH340 attached to WSL that
// the esphome container uses, an Arduino Uno shared and waiting, and a keyboard receiver, a J-Link
// and a webcam that only Windows uses. WSL Containers can't take devices, so most flows run on
// Docker Engine (?engine=docker).
import { axeFor } from "../lib/demo.mjs";

const PAGE = "#/devices";
const IMAGE = "#/images/python%3A3.12-slim";
const ON = ["usb-devices"];
const DOCKER = { engine: "docker" };
const rowOf = (name) => ({ css: ".device-row", hasText: name });
const CH340 = "USB-SERIAL CH340 (COM3)";
const UNO = "Arduino Uno (COM4)";
const JLINK = "JLink CDC UART Port (COM7), J-Link driver";
const RECEIVER = "Logitech USB Input Device, USB Input Device";
const CP2102 = "Silicon Labs CP210x USB to UART Bridge (COM5)";
const dialog = { role: "dialog" };
const devicesField = { css: "[data-section=devices]" };
// Devices wait under the Run dialog's More Options until a container has one.
const MORE = { role: "button", name: /^More Options/ };
const openRun = [{ go: IMAGE }, { click: { role: "button", name: /^Run/ } }, { click: MORE }, { waitFor: devicesField }];
const at = (scenario, route = PAGE) => `?flags=usb-devices&engine=docker&scenario=w3-usb-devices-${scenario}${route}`;

/** Extra routes for e2e/a11y-demo.mjs. `--only devices` runs them all. */
export const a11y = [
  { id: "devices", route: `?flags=usb-devices&engine=docker${PAGE}`, steps: [{ wait: 1200 }], probe: ".device-rows" },
  { id: "devices-off", route: PAGE },
  { id: "devices-wslc", route: `?flags=usb-devices${PAGE}`, probe: ".device-rows" },
  { id: "devices-share", route: `?flags=usb-devices&engine=docker${PAGE}`, steps: [{ wait: 800 }, { click: { role: "button", name: "Share…" } }, { wait: 300 }], probe: ".device-share" },
  { id: "devices-setup", route: at("setup"), probe: ".devices-setup" },
  { id: "devices-outdated", route: at("outdated") },
  { id: "devices-error", route: at("error") },
  { id: "devices-empty", route: at("empty") },
  { id: "devices-forced", route: at("forced"), steps: [{ wait: 1200 }], probe: ".device-rows" },
  { id: "devices-linux", route: `?os=linux&flags=usb-devices${PAGE}`, steps: [{ wait: 800 }], probe: ".device-paths" },
  { id: "devices-mac", route: `?os=mac&flags=usb-devices${PAGE}` },
  { id: "run-dialog-devices", route: `?flags=usb-devices&engine=docker${IMAGE}`, steps: [{ wait: 600 }, { click: { role: "button", name: /^Run/ } }, { click: MORE }, { wait: 1200 }], probe: "[data-section=devices]" },
];

/**
 * axe on part of the page. A button partly under the pinned header, or partly past the bottom of its
 * pane, is where the page is scrolled to, not a small target, so those are left out, as the audit
 * does. Toasts come and go on their own, so they're hidden first.
 */
const axeOn = (include) => ({
  title: `axe on "${include}"`,
  run: async ({ page }) => {
    await page.addStyleTag({ content: ".toast-region { display: none !important; }" });
    const { violations } = await axeFor(page).include(include).analyze();
    const problems = violations.flatMap((v) => v.nodes.filter((n) => !(v.id === "target-size" && /obscured/.test(n.failureSummary ?? ""))).map((n) => `- ${v.id} (${v.impact}): ${n.target.join(" ")}`));
    if (problems.length) throw new Error(`axe found ${problems.length} problem${problems.length === 1 ? "" : "s"}:\n${problems.join("\n")}`);
  },
});

/** Whether every row's text and buttons fit inside it, without spilling past its right edge. */
const rowsFit = {
  title: "Every device row fits the window",
  run: async ({ page }) => {
    const spills = await page.evaluate(() =>
      [...document.querySelectorAll(".device-row")].flatMap((row) => {
        const box = row.getBoundingClientRect();
        return [...row.querySelectorAll("*")].filter((el) => el.getBoundingClientRect().right > box.right + 1).map((el) => `${row.querySelector(".device-name")?.textContent}: ${el.className || el.tagName}`);
      }),
    );
    if (spills.length) throw new Error(`Rows spill past their edge:\n${spills.slice(0, 6).join("\n")}`);
  },
};

export const flows = [
  {
    id: "devices-share-attach-run",
    title: "Share a J-Link, attach the Arduino to WSL, then run a container with its serial port from the Run dialog",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { waitFor: { text: "In use by", within: rowOf(CH340) } },
      { expect: { role: "link", name: "esphome", within: rowOf(CH340) } },
      { expect: { text: "Containers on Docker Engine get the devices you attach to WSL, through Ubuntu-24.04." } },
      { expect: { role: "list", name: `Paths for ${CH340}`, text: "/dev/ttyUSB0" } },
      { expect: { role: "button", name: "Copy --device /dev/ttyUSB0" } },
      { expect: { text: "Shared", within: rowOf(UNO) } },
      { expect: { text: "Not shared", within: rowOf(JLINK) } },
      { expect: { text: /^Quayside reads usbipd-win as soon as a device is plugged in or removed, and every 30 seconds while this page shows\. Nothing reads it otherwise\./ } },
      { shot: "devices" },

      { click: { role: "button", name: "Share…", within: rowOf(JLINK) } },
      { expect: { role: "heading", name: `Share ${JLINK}?`, within: dialog } },
      { expect: { text: "Windows asks for administrator rights, once for this device.", within: dialog } },
      { expect: { text: "usbipd bind --busid 1-4", within: dialog } },
      { expectIpc: { cmd: "usb_share", count: 0 } },
      { click: { role: "button", name: "Share", exact: true, within: dialog } },
      { expectIpc: { cmd: "usb_share", args: { busId: "1-4", force: false } } },
      { waitFor: { text: `Shared ${JLINK}` } },
      { waitFor: { role: "button", name: "Attach", within: rowOf(JLINK) } },

      { click: { role: "button", name: "Attach", within: rowOf(UNO) } },
      { expectIpc: { cmd: "usb_attach", args: { engine: "docker", busId: "2-3" } } },
      { waitFor: { text: `Attached ${UNO} to WSL` } },
      { waitFor: { role: "list", name: `Paths for ${UNO}`, text: "/dev/ttyACM0" } },
      { expect: { text: "Attached to WSL", within: rowOf(UNO) } },
      { expect: { role: "button", name: "Detach", within: rowOf(UNO) } },

      ...openRun,
      { waitFor: { role: "group", name: "Devices Quayside found" } },
      { expect: { text: "Give the container a USB device attached to WSL, such as a serial port at /dev/ttyUSB0.", within: devicesField } },
      { click: { role: "button", name: /^\/dev\/ttyACM0/, within: devicesField } },
      { expect: { role: "combobox", name: "Device", within: devicesField }, value: "/dev/ttyACM0" },
      { fill: { role: "textbox", name: "Path in container", within: devicesField }, value: "/dev/arduino" },
      { run: ({ page }) => page.locator("[data-section=devices]").scrollIntoViewIfNeeded(), title: "Scroll to Devices" },
      { shot: "run-dialog" },
      { click: { role: "button", name: "Run Container" } },
      { expectIpc: { cmd: "container_run", args: { engine: "docker", spec: (s) => JSON.stringify(s.devices) === '["/dev/ttyACM0:/dev/arduino"]' } } },
    ],
  },
  {
    id: "devices-keyboard-warning",
    title: "Sharing a keyboard receiver says Windows loses it while it's attached, and Force says what it costs",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { click: { role: "button", name: "Share…", within: rowOf(RECEIVER) } },
      { expect: { text: "Windows loses it while it's attached", within: dialog } },
      { expect: { text: "If it's your keyboard, mouse or security key, Windows can't use it while it's attached to WSL.", within: dialog } },
      { expect: { text: /^Other computers on your local network can attach it too/, within: dialog } },
      { expect: { role: "button", name: "Cancel", within: dialog }, state: "focused" },
      { click: { role: "checkbox", name: "Share with Force" }, force: true },
      { expect: { text: "usbipd bind --busid 1-3 --force", within: dialog } },
      { shot: "share-dialog" },
      { press: "Escape" },
      { expect: dialog, count: 0 },
      { expectIpc: { cmd: "usb_share", count: 0 } },
    ],
  },
  {
    id: "devices-detach-in-use",
    title: "Detaching a device a container uses names the container first, and turns off attaching it automatically",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { waitFor: { text: "In use by", within: rowOf(CH340) } },
      { expect: { role: "switch", name: `Attach automatically: ${CH340}` }, state: "checked" },
      { click: { role: "button", name: "Detach", within: rowOf(CH340) } },
      { expect: { role: "alertdialog", name: `Detach ${CH340}?` } },
      { expect: { text: "esphome uses it, and loses it until it's attached again. Attach automatically turns off for it, or usbipd-win would attach it again." } },
      { expectIpc: { cmd: "usb_detach", count: 0 } },
      { click: { role: "button", name: "Detach", exact: true, within: { role: "alertdialog" } } },
      { expectIpc: { cmd: "usb_detach", args: { busId: "2-1" } } },
      { waitFor: { text: `${CH340} is back with Windows` } },
      { waitFor: { text: "Shared", within: rowOf(CH340) } },
      { expect: { role: "switch", name: `Attach automatically: ${CH340}` }, state: "unchecked" },
      { expect: { role: "list", name: `Paths for ${CH340}` }, count: 0 },
    ],
  },
  {
    id: "devices-auto-attach",
    title: "Attach automatically keeps the Arduino attached: usbipd-win's loop attaches it at once",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { expect: { text: "Shared", within: rowOf(UNO) } },
      { click: { role: "switch", name: `Attach automatically: ${UNO}` }, force: true },
      { expectIpc: { cmd: "usb_auto_attach", args: { engine: "docker", on: true } } },
      { waitFor: { text: `${UNO} attaches automatically` } },
      { waitFor: { text: "Attached to WSL", within: rowOf(UNO) } },
      { expect: { text: "Attaches whenever it's plugged in, while Quayside runs.", within: rowOf(UNO) } },
      { click: { role: "switch", name: `Attach automatically: ${UNO}` }, force: true },
      { expectIpc: { cmd: "usb_auto_attach", args: { on: false } } },
      { waitFor: { text: `${UNO} no longer attaches automatically` } },
    ],
  },
  {
    id: "devices-unshare-unplugged",
    title: "Stop sharing a device that isn't plugged in, by the GUID usbipd-win keeps for it",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { waitFor: { role: "list", name: "Shared devices that aren't plugged in" } },
      { expect: { text: "Unplugged", within: rowOf(CP2102) } },
      { expect: { role: "button", name: "Attach", within: rowOf(CP2102) }, count: 0 },
      { click: { role: "button", name: `More actions for ${CP2102}` } },
      { click: { role: "menuitem", name: "Stop Sharing…" } },
      { expect: { role: "alertdialog", name: `Stop sharing ${CP2102}?` } },
      { expect: { text: "Windows asks for administrator rights. Windows can use it again." } },
      { click: { role: "button", name: "Stop Sharing" } },
      { expectIpc: { cmd: "usb_unshare", args: { busId: null, guid: (g) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(g) } } },
      { waitFor: { text: `Stopped sharing ${CP2102}` } },
      { expect: { role: "list", name: "Shared devices that aren't plugged in" }, count: 0 },
    ],
  },
  {
    id: "devices-install-winget",
    title: "Without usbipd-win, the page says what installing changes, then winget installs it and the devices appear",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-setup",
    steps: [
      { waitFor: { role: "region", name: "Share USB devices with WSL" } },
      { expect: { role: "list", name: "Steps" } },
      { expect: { text: "Adds the usbipd service, which starts with Windows and shares only the devices you choose" } },
      { expect: { text: "Adds a Windows Firewall rule that lets your local network reach it on TCP port 3240" } },
      { expect: { text: "winget downloads usbipd-win from its community repository and checks its hash" } },
      { expect: { css: ".devices-setup pre", text: /^winget install --exact --id dorssel\.usbipd-win --source winget/ } },
      { expect: { role: "list", name: "USB devices" }, count: 0 },
      { shot: "setup" },
      { click: { role: "button", name: "Install with winget" } },
      { expectIpc: { cmd: "usb_install", args: { method: "winget" } } },
      // The install's latest line stands in for the first step while it runs.
      { waitFor: { text: /^(Running winget|Windows asks for administrator rights before|Found usbipd-win|This application|Microsoft is not|Downloading https|Successfully|Starting package)/ } },
      { waitFor: { text: "Installed usbipd-win" }, timeout: 10_000 },
      { waitFor: { role: "list", name: "USB devices" } },
      { expect: { role: "region", name: "Share USB devices with WSL" }, count: 0 },
      { expect: { text: "Not shared", within: rowOf(CH340) } },
    ],
  },
  {
    id: "devices-install-msi",
    title: "Without winget, Quayside downloads usbipd-win's installer from GitHub and checks its SHA-256",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-no-winget",
    steps: [
      { waitFor: { role: "region", name: "Share USB devices with WSL" } },
      { expect: { text: /^Downloads usbipd-win 5\.3\.0 from GitHub \(4\.5\sMB\) and checks it against its SHA-256$/ } },
      { expect: { css: ".devices-setup pre", text: "msiexec /i %TEMP%\\usbipd-win_5.3.0_x64.msi /passive /norestart" } },
      { expect: { role: "button", name: /^Use the Installer/ }, count: 0 },
      { click: { role: "button", name: /^Download and Install \(4\.5\sMB\)$/ } },
      { expectIpc: { cmd: "usb_install", args: { method: "msi" } } },
      { waitFor: { text: "Installed usbipd-win" }, timeout: 10_000 },
      { waitFor: { role: "list", name: "USB devices" } },
    ],
  },
  {
    id: "devices-outdated",
    title: "usbipd-win older than 4.0.0: the page offers the update, which keeps the devices shared before",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-outdated",
    steps: [
      { waitFor: { text: "usbipd-win 3.2.0 is older than 4.0.0" } },
      { expect: { text: /^Version 4\.0\.0 changed how devices attach to WSL/ } },
      { expect: { role: "list", name: "USB devices" }, count: 0 },
      { click: { role: "button", name: "Update usbipd-win" } },
      { expectIpc: { cmd: "usb_install", args: { method: "winget" } } },
      { waitFor: { role: "list", name: "USB devices" }, timeout: 10_000 },
      { expect: { text: "Shared", within: rowOf(UNO) } },
    ],
  },
  {
    id: "devices-failures",
    title: "A declined administrator prompt changes nothing, and a firewall in the way says which port to allow",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-fails",
    steps: [
      { click: { role: "button", name: "Share…", within: rowOf(JLINK) } },
      { click: { role: "button", name: "Share", exact: true, within: dialog } },
      { expectIpc: { cmd: "usb_share" } },
      { waitFor: { text: "Nothing changed" } },
      { expect: { text: "Windows didn't get administrator rights." } },
      { expect: { text: "Not shared", within: rowOf(JLINK) } },
      { click: { role: "button", name: "Attach", within: rowOf(UNO) } },
      { waitFor: { text: `Couldn't attach ${UNO}` } },
      { expect: { text: "A firewall is blocking WSL from reaching usbipd-win on TCP port 3240. Allow that port for WSL, then try again." } },
      { expect: { text: "Shared", within: rowOf(UNO) } },
    ],
  },
  {
    id: "devices-service-down",
    title: "usbipd-win's service isn't running: the page says so and what to do",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-error",
    steps: [
      { waitFor: { text: "usbipd-win didn't list devices" } },
      { expect: { text: "usbipd-win's service isn't running. Restart Windows, or reinstall usbipd-win." } },
      { expect: { text: "No USB devices are plugged in" }, count: 0 },
      { click: { role: "button", name: "Try Again" } },
      { expectIpc: { cmd: "usb_devices" } },
    ],
  },
  {
    id: "devices-empty",
    title: "With nothing plugged in, the page says a device shows within a few seconds of plugging it in",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-empty",
    steps: [
      { waitFor: { text: "No USB devices are plugged in" } },
      { expect: { text: "Plug one in and it shows here within a few seconds." } },
      { expect: { css: ".page-meta", text: "0 devices" } },
      { expectIpc: { cmd: "usb_engine", count: 0 } },
    ],
  },
  {
    id: "devices-read-on-change",
    title: "Plugging a device in or removing one reads usbipd-win at once; between changes the page reads it every 30 seconds",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    steps: [
      { waitFor: { text: "In use by", within: rowOf(CH340) } },
      { expectIpc: { cmd: "usb_devices", count: 1 } },
      // Past the 3 seconds the page used to wait between reads.
      { wait: 4000 },
      { expectIpc: { cmd: "usb_devices", count: 1 } },
      // Counted from here on: the change reads once, and Refresh once more.
      { emit: "usb://changed" },
      { expectIpc: { cmd: "usb_devices", count: 1 } },
      { click: { role: "button", name: "Read Devices Again" } },
      { expectIpc: { cmd: "usb_devices", count: 1 } },
    ],
  },
  {
    id: "devices-forced",
    title: "A device shared with Force says Windows can't use it until a restart, and one on a hub says where to plug it",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-forced",
    steps: [
      { waitFor: { text: "Shared with Force: Windows can't use it until you stop sharing it and restart Windows.", within: rowOf("Realtek 8812BU") } },
      { expect: { text: "Can't be shared", within: rowOf("USB Mass Storage Device") } },
      { expect: { text: "usbipd-win can't share devices on this hub. Plug it into a port on the computer itself.", within: rowOf("USB Mass Storage Device") } },
      { expect: { role: "button", name: "Share…", within: rowOf("USB Mass Storage Device") }, count: 0 },
      { click: { role: "button", name: "More actions for Realtek 8812BU Wireless LAN 802.11ac USB NIC" } },
      { click: { role: "menuitem", name: "Stop Sharing…" } },
      { expect: { text: "Windows asks for administrator rights. Windows can use it again after a restart." } },
    ],
  },
  {
    id: "devices-flag-off",
    title: "With the flag off there's no Devices page in the sidebar and nothing reads usbipd-win; Labs turns it on",
    route: PAGE,
    query: DOCKER,
    steps: [
      { waitFor: { text: "USB devices is off" } },
      { expect: { role: "link", name: "Devices" }, count: 0 },
      { expectIpc: { cmd: "usb_devices", count: 0 } },
      { press: "Control+k" },
      { type: "Go to Dev" },
      { expect: { role: "menuitem", name: "Go to Devices" }, count: 0 },
      // The first Escape clears the search, the second closes the palette.
      { press: "Escape" },
      { press: "Escape" },
      { expect: { role: "dialog", name: "Command palette" }, count: 0 },
      { click: { role: "button", name: "Turn On in Labs" } },
      { expectUrl: /#\/settings\?section=labs/ },
      { expect: { role: "group", name: "Turn on USB devices?" } },
      { expect: { text: "Installs usbipd-win on Windows" } },
      { expect: { text: "Asks for administrator rights once to share a device" } },
      { click: { role: "button", name: "Turn On", exact: true } },
      { expectIpc: { cmd: "features_set", args: { id: "usb-devices", on: true } } },
      { waitFor: { role: "link", name: "Devices" } },
      { press: "Control+k" },
      { type: "Go to Dev" },
      { click: { role: "menuitem", name: "Go to Devices" } },
      { expectUrl: PAGE },
      // The demo adds the esphome container only when the flag starts on, so nothing uses the CH340 here.
      { waitFor: { text: "Attached to WSL", within: rowOf(CH340) } },
      { expectIpc: { cmd: "usb_devices" } },
    ],
  },
  {
    id: "devices-wslc",
    title: "WSL Containers can't give containers devices: the page says so and still shares with WSL, and the Run dialog says why",
    route: PAGE,
    flags: ON,
    steps: [
      { waitFor: { text: "WSL Containers can't pass devices into containers. Docker Engine and Podman can." } },
      { expect: { role: "button", name: "Choose Another Engine" } },
      { expect: { role: "button", name: "Attach", within: rowOf(UNO) } },
      { expectIpc: { cmd: "usb_engine", count: 0 } },
      { expectIpc: { cmd: "containers_devices", count: 0 } },
      ...openRun,
      { expect: { text: "WSL Containers can't pass devices into containers. Docker Engine and Podman can.", within: devicesField } },
      { expect: { role: "button", name: "Add Device", within: devicesField }, state: "disabled" },
    ],
  },
  {
    id: "devices-linux",
    title: "On Linux, containers have this computer's devices as they are: each with its paths, and who uses it",
    route: PAGE,
    flags: ON,
    os: "linux",
    steps: [
      { waitFor: { text: "In use by", within: rowOf("USB Serial") } },
      { expect: { text: "Containers on Docker Engine can have these devices as they are." } },
      { expect: { text: "Available", within: rowOf("Arduino (www.arduino.cc) device 2341:0043") } },
      { expect: { role: "list", name: "Paths for USB Serial", text: "/dev/ttyUSB0" } },
      { expect: { role: "button", name: /^(Share…|Attach)$/ }, count: 0 },
      { expect: { role: "region", name: "Share USB devices with WSL" }, count: 0 },
      { expect: { text: /^Quayside reads \/sys as soon as a device is plugged in or removed, and every 30 seconds while this page shows/ } },
      { shot: "linux" },
      ...openRun,
      { waitFor: { role: "group", name: "Devices Quayside found" } },
      { expect: { text: "Give the container a device from this computer, such as a serial port at /dev/ttyUSB0.", within: devicesField } },
      { click: { role: "button", name: /^\/dev\/ttyUSB0/, within: devicesField } },
      { click: { role: "button", name: "Run Container" } },
      { expectIpc: { cmd: "container_run", args: { engine: "docker", spec: (s) => JSON.stringify(s.devices) === '["/dev/ttyUSB0"]' } } },
    ],
  },
  {
    id: "devices-mac",
    title: "On a Mac, containers run in VMs that can't reach USB devices, and the page says so",
    route: PAGE,
    flags: ON,
    os: "mac",
    steps: [
      { waitFor: { text: "Containers here can't have USB devices" } },
      { expect: { text: /^Docker and Podman run containers in a Linux VM on a Mac/ } },
      { expect: { role: "button", name: "Turn On in Labs" }, count: 0 },
      { expectIpc: { cmd: "usb_devices", count: 0 } },
    ],
  },
  {
    id: "devices-small-window-dark",
    title: "The Devices page, the share dialog and the Run dialog's Devices fit the smallest window in dark mode",
    route: PAGE,
    flags: ON,
    query: DOCKER,
    scenario: "w3-usb-devices-forced",
    theme: "dark",
    viewport: { width: 960, height: 640 },
    steps: [
      { waitFor: { text: "In use by", within: rowOf(CH340) } },
      rowsFit,
      { shot: "small-dark" },
      axeOn(".devices-page"),
      { click: { role: "button", name: "Share…", within: rowOf(JLINK) } },
      { waitFor: { text: "usbipd bind --busid 1-4", within: dialog } },
      { shot: "small-dark-share" },
      axeOn("[role=dialog]"),
      { press: "Escape" },
      ...openRun,
      { waitFor: { role: "group", name: "Devices Quayside found" } },
      { run: ({ page }) => page.locator("[data-section=devices]").scrollIntoViewIfNeeded(), title: "Scroll to Devices" },
      { shot: "small-dark-run" },
      axeOn("[data-section=devices]"),
    ],
  },
];
