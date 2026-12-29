/**
 * USB and serial devices for containers (docs/specs/w3-usb-devices.md): this computer's USB devices
 * as usbipd-win lists them on Windows, or as /sys has them on Linux; the devices an engine's
 * containers can have; and sharing, attaching and installing usbipd-win, answered from memory in
 * the backend's own sentences (src-tauri/src/usb).
 *
 * With the `usb-devices` flag on and no scenario, it's a Windows PC with usbipd-win 5.3.0: an ESP32
 * board on a CH340 attached to WSL that the esphome container uses, an Arduino Uno shared and
 * waiting, a J-Link, a keyboard receiver and a webcam that only Windows uses, and a CP2102 adapter
 * shared before and unplugged now. Docker Engine and Podman give containers devices and WSL
 * Containers can't, so flows start on `?engine=docker`. `?os=linux` has the same devices as Linux
 * sees them, and `?os=mac` can't give containers any.
 */
import { engineNames, type EngineErrorPayload, type EngineKind } from "../../../src/lib/api";
import type { FeaturesView } from "../../../src/lib/features";
import type { ContainerDevices, DeviceKind, DeviceNode, DeviceState, EngineDevices, UsbDevice, UsbTool, UsbView, VmDevice } from "../../../src/lib/usbDevices";
import { flagOn } from "../params";
import { cancelled, sender, timeline, type Handler } from "../plumbing";
import { MIN, hex } from "../util";
import { addContainer, containerId, defOf, engines, onLinux, onMac, scenario } from "../world";
import { handlers as labs, type DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "usb-devices",
    title: "USB devices",
    summary: "Gives containers this computer's USB and serial devices: on Windows through usbipd-win and WSL, on Linux directly.",
    effects: [
      { kind: "installs", text: "Installs usbipd-win on Windows" },
      { kind: "admin", text: "Asks for administrator rights once to share a device" },
    ],
    docs: "usb-devices",
    os: ["windows", "linux"],
  },
];

const id = "w3-usb-devices";
export const scenarios = {
  [`${id}-setup`]: "Windows without usbipd-win, with winget: the Devices page says what installing changes, then winget installs it.",
  [`${id}-no-winget`]: "Windows without usbipd-win or winget: Quayside downloads usbipd-win 5.3.0 from GitHub and checks its SHA-256.",
  [`${id}-outdated`]: "usbipd-win 3.2.0, older than the 4.0.0 Quayside drives: the Devices page offers to update it.",
  [`${id}-empty`]: "usbipd-win, and no USB device plugged in.",
  [`${id}-error`]: "usbipd-win's service isn't running, so it can't list devices.",
  [`${id}-fails`]: "Windows' administrator prompt is declined when sharing, and a firewall keeps WSL from reaching usbipd-win when attaching.",
  [`${id}-forced`]: "A Wi-Fi adapter shared with Force, which Windows can't use until it's unshared and Windows restarts, and a drive on a hub usbipd-win can't share from.",
};
const is = (name: string) => scenario === `${id}-${name}`;
const ours = scenario.startsWith(`${id}-`);

// ───────────── What each engine can do ─────────────

const WSLC_REASON = "WSL Containers can't pass devices into containers. Docker Engine and Podman can.";
const APPLE_REASON = "Apple's containers can't pass devices into containers.";
const MAC_REASON = "Containers on a Mac run in a Linux VM, and Docker's, Podman's and Apple's VMs can't reach this Mac's USB devices.";
const ROOTLESS = "Rootless Podman gives a container only the devices your user can open. For serial ports, that usually means being in the dialout group.";
const refusedBy = (kind: EngineKind) => (kind === "wslc" ? WSLC_REASON : kind === "apple" ? APPLE_REASON : onMac ? MAC_REASON : null);

// The capability detection reports (src-tauri/src/engine/mod.rs, usb_support).
for (const engine of engines) {
  const reason = refusedBy(engine.kind);
  engine.capabilities.push(reason ? { feature: "devices.usb", support: "unsupported", reason } : { feature: "devices.usb", support: "available" });
}

// ───────────── The flag ─────────────

/** On from `?flags=`, or turned on in Labs since, as Labs' fixture has it: the backend checks the same before each command. */
const active = () => !onMac && !!(labs.features_list({}) as FeaturesView).features.find((f) => f.id === "usb-devices")?.active;

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): Promise<never> => Promise.reject({ code, message, detail } satisfies EngineErrorPayload);
const later = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));
const refusal = () => fail("unsupported", "USB devices is off. The user can turn it on in Quayside under Settings > Labs.");
const windowsOnly = () => fail("unsupported", "Only Windows shares USB devices through usbipd-win.");

// ───────────── Devices ─────────────

/** A device, with what Linux reads from it once it's there: in WSL after it's attached, or on this computer. */
interface Plug {
  device: UsbDevice;
  manufacturer: string | null;
  product: string | null;
  /** The serial port its driver makes, if it makes one, and that port's name under /dev/serial/by-id. */
  tty: "ttyUSB" | "ttyACM" | null;
  byId: string | null;
  /** Where Linux has it: its port, its node under /dev/bus/usb and its serial port. Null while it isn't attached to WSL. */
  port: string | null;
  node: string | null;
  path: string | null;
}

const WSL_ADDRESS = "172.27.220.183";
const guidOf = (instance: string) => {
  const h = hex(`usbipd:${instance}`, 32);
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20, 32)}`;
};

/** A device as usbipd-win's state lists it: ids from its instance id, and a serial number when Windows didn't make one up. */
function windowsPlug(instance: string, busId: string | null, name: string, kind: DeviceKind, state: DeviceState, linux: Partial<Plug> = {}): Plug {
  const ids = instance.split("\\")[1] ?? "";
  const last = instance.split("\\")[2] ?? "";
  const device: UsbDevice = {
    id: instance,
    busId,
    vid: /VID_([0-9A-F]{4})/i.exec(ids)?.[1]?.toLowerCase() ?? null,
    pid: /PID_([0-9A-F]{4})/i.exec(ids)?.[1]?.toLowerCase() ?? null,
    name,
    serial: last && !last.includes("&") ? last : null,
    kind,
    state,
    forced: false,
    guid: state === "notShared" || state === "incompatible" ? null : guidOf(instance),
    client: null,
    auto: null,
    nodes: [],
  };
  return { device, manufacturer: null, product: null, tty: null, byId: null, port: null, node: null, path: null, ...linux };
}

const CH340 = { manufacturer: null, product: "USB Serial", tty: "ttyUSB" as const, byId: "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0" };
const UNO = { manufacturer: "Arduino (www.arduino.cc)", product: null, tty: "ttyACM" as const, byId: "/dev/serial/by-id/usb-Arduino__www.arduino.cc__0043_95037323935351D0D1A1-if00" };
const JLINK = { manufacturer: "SEGGER", product: "J-Link", tty: "ttyACM" as const, byId: "/dev/serial/by-id/usb-SEGGER_J-Link_001050139568-if00" };
const RECEIVER = { manufacturer: "Logitech", product: "USB Receiver" };
const WEBCAM = { manufacturer: null, product: "Integrated_Webcam_HD" };
const CP2102 = { manufacturer: "Silicon Labs", product: "CP2102 USB to UART Bridge Controller", tty: "ttyUSB" as const, byId: "/dev/serial/by-id/usb-Silicon_Labs_CP2102_USB_to_UART_Bridge_Controller_0001-if00-port0" };

/** The devices plugged into this PC, and those usbipd-win remembers. */
function windowsPlugs(): Plug[] {
  if (is("empty")) return [];
  // Before usbipd-win, nothing is shared yet.
  const fresh = is("setup") || is("no-winget");
  const attached = !fresh && !is("outdated");
  const plugs = [
    windowsPlug("USB\\VID_1A86&PID_7523\\5&2C4B1E6A&0&1", "2-1", "USB-SERIAL CH340 (COM3)", "serial", fresh ? "notShared" : "shared", CH340),
    windowsPlug("USB\\VID_2341&PID_0043\\95037323935351D0D1A1", "2-3", "Arduino Uno (COM4)", "serial", fresh ? "notShared" : "shared", UNO),
    windowsPlug("USB\\VID_046D&PID_C548\\5&1F0A3B27&0&3", "1-3", "Logitech USB Input Device, USB Input Device", "input", "notShared", RECEIVER),
    windowsPlug("USB\\VID_1366&PID_1051\\001050139568", "1-4", "JLink CDC UART Port (COM7), J-Link driver", "serial", "notShared", JLINK),
    windowsPlug("USB\\VID_0C45&PID_6A10\\200901010001", "1-6", "Integrated Webcam", "camera", "notShared", WEBCAM),
  ];
  if (!fresh) plugs.push(windowsPlug("USB\\VID_10C4&PID_EA60\\0001", null, "Silicon Labs CP210x USB to UART Bridge (COM5)", "serial", "unplugged", CP2102));
  if (is("forced")) {
    const wifi = windowsPlug("USB\\VID_0BDA&PID_B812\\123456", "3-2", "Realtek 8812BU Wireless LAN 802.11ac USB NIC", "network", "shared", { manufacturer: "Realtek", product: "802.11ac NIC" });
    wifi.device.forced = true;
    plugs.splice(2, 0, wifi);
    plugs.push(windowsPlug("USB\\VID_0781&PID_5581\\4C530001230722114323", null, "USB Mass Storage Device", "storage", "incompatible", { manufacturer: "SanDisk", product: "Ultra" }));
  }
  if (attached) {
    const [ch340] = plugs;
    plugIn(ch340, plugs);
    ch340.device.auto = { state: "on", detail: "Device 2-1 is attached." };
  }
  return plugs;
}

/** The same devices on a Linux desktop, which containers can have as they are. */
function linuxPlugs(): Plug[] {
  const linux = (vid: string, pid: string, serial: string | null, kind: DeviceKind, port: string, devnum: number, strings: Partial<Plug>, tty: string | null): Plug => {
    const plug: Plug = { device: { id: "", busId: port, vid, pid, name: "", serial, kind, state: "available", forced: false, guid: null, client: null, auto: null, nodes: [] }, manufacturer: null, product: null, tty: null, byId: null, ...strings, port, node: `/dev/bus/usb/${port.split("-")[0].padStart(3, "0")}/${String(devnum).padStart(3, "0")}`, path: tty };
    plug.device.id = `${vid}:${pid}:${serial ?? port}`;
    plug.device.name = nameOf(plug);
    plug.device.nodes = nodesOf(plug);
    return plug;
  };
  return [
    linux("2341", "0043", "95037323935351D0D1A1", "serial", "1-1", 4, UNO, "/dev/ttyACM0"),
    linux("1a86", "7523", null, "serial", "1-2", 5, CH340, "/dev/ttyUSB0"),
    linux("046d", "c548", null, "input", "1-3", 3, RECEIVER, null),
    linux("0c45", "6a10", "200901010001", "camera", "3-6", 2, WEBCAM, null),
  ];
}

/** How the backend names a device from its strings (src-tauri/src/usb/nodes.rs). */
function nameOf({ manufacturer: m, product: p, device: d }: Plug): string {
  if (m && p) return p.startsWith(m) ? p : `${m} ${p}`;
  if (p) return p;
  if (m) return `${m} device ${d.vid}:${d.pid}`;
  return `USB device ${d.vid}:${d.pid}`;
}

function nodesOf(p: Plug): DeviceNode[] {
  return [...(p.path ? [{ path: p.path, kind: "serial" as const, byId: p.byId }] : []), ...(p.node ? [{ path: p.node, kind: "usb" as const, byId: null }] : [])];
}

const vmOf = (p: Plug): VmDevice => ({ port: p.port ?? "", vid: p.device.vid ?? "", pid: p.device.pid ?? "", serial: p.device.serial, manufacturer: p.manufacturer, product: p.product, kind: p.device.kind, nodes: nodesOf(p) });

/** Linux numbers devices on a bus as they arrive and never reuses one; WSL's USB bus starts at 2. */
let devnum = 1;

/** Attaches a device to WSL: it takes the first free port on WSL's USB bus, and the lowest free serial port. */
function plugIn(p: Plug, all: Plug[]) {
  const others = all.filter((o) => o !== p && o.port);
  let port = 1;
  while (others.some((o) => o.port === `1-${port}`)) port++;
  devnum++;
  p.port = `1-${port}`;
  p.node = `/dev/bus/usb/001/${String(devnum).padStart(3, "0")}`;
  if (p.tty) {
    let n = 0;
    while (others.some((o) => o.path === `/dev/${p.tty}${n}`)) n++;
    p.path = `/dev/${p.tty}${n}`;
  }
  p.device.state = "attached";
  p.device.client = WSL_ADDRESS;
}

function unplug(p: Plug) {
  p.port = p.node = p.path = null;
  p.device.client = null;
  if (p.device.state === "attached") p.device.state = "shared";
}

let plugs: Plug[] = onMac ? [] : onLinux ? linuxPlugs() : windowsPlugs();
const byBus = (busId: unknown) => plugs.find((p) => p.device.busId === busId);

// ───────────── usbipd-win ─────────────

const PINNED = "5.3.0";
const MSI = "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi";
const WINGET_ARGS = "install --exact --id dorssel.usbipd-win --source winget --accept-package-agreements --accept-source-agreements --disable-interactivity";
const winget = !is("no-winget");
let installed = !is("setup") && !is("no-winget");
let version = is("outdated") ? "3.2.0" : PINNED;

function tool(): UsbTool {
  return {
    installed,
    version: installed ? version : null,
    path: installed ? "C:\\Program Files\\usbipd-win\\usbipd.exe" : null,
    outdated: installed && Number(version.split(".")[0]) < 4,
    minimum: "4.0.0",
    install: {
      winget,
      version: PINNED,
      url: MSI,
      bytes: 4_501_504,
      sha256: "1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938",
      commands: [winget ? `winget ${WINGET_ARGS}` : "msiexec /i %TEMP%\\usbipd-win_5.3.0_x64.msi /passive /norestart"],
    },
  };
}

const SERVICE_DOWN = "usbipd-win's service isn't running. Restart Windows, or reinstall usbipd-win.";
const FIREWALL = "A firewall is blocking WSL from reaching usbipd-win on TCP port 3240. Allow that port for WSL, then try again.";

function view(): UsbView {
  if (onMac) return { platform: "macos", on: false, unsupported: MAC_REASON, tool: null, devices: [], error: null, readMs: 0 };
  const platform = onLinux ? "linux" : "windows";
  const on = active();
  if (!on) return { platform, on, unsupported: null, tool: null, devices: [], error: null, readMs: 0 };
  if (onLinux) return { platform, on, unsupported: null, tool: null, devices: plugs.map((p) => structuredClone(p.device)), error: null, readMs: 7 };
  const t = tool();
  if (!t.installed || t.outdated) return { platform, on, unsupported: null, tool: t, devices: [], error: null, readMs: 3 };
  if (is("error")) return { platform, on, unsupported: null, tool: t, devices: [], error: SERVICE_DOWN, readMs: 41 };
  // usbipd-win lists plugged-in devices by bus and port, then the rest by name (src-tauri/src/usb/usbipd.rs).
  const key = (d: UsbDevice) => (d.busId ? `0${d.busId.split("-").map((n) => n.padStart(3, "0")).join("-")}` : `1${d.name}`);
  const devices = plugs.map((p) => structuredClone(p.device)).sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0));
  return { platform, on, unsupported: null, tool: t, devices, error: null, readMs: 86 };
}

/** What the engine's containers can have, as the probe reads it where they run. */
function engineDevices(kind: EngineKind): EngineDevices {
  const refused = refusedBy(kind);
  if (refused) return { engine: kind, supported: false, reason: refused, place: null, devices: [] };
  const engine = engines.find((e) => e.kind === kind);
  if (engine?.state.kind !== "ready") return { engine: kind, supported: false, reason: `${engineNames[kind]} isn't running. Start it to see the devices its containers can have.`, place: null, devices: [] };
  if (onLinux) return { engine: kind, supported: true, reason: kind === "podman" ? ROOTLESS : null, place: "this computer", devices: plugs.map(vmOf) };
  return { engine: kind, supported: true, reason: null, place: kind === "podman" ? "podman-machine-default" : "Ubuntu-24.04", devices: plugs.filter((p) => p.device.state === "attached").map(vmOf) };
}

// ───────────── A container with a device ─────────────

// ESPHome's dashboard flashes the ESP32 board on the CH340, wherever it's attached.
if (flagOn("usb-devices") && !onMac && (!ours || is("fails") || is("forced"))) {
  addContainer({
    name: "esphome",
    image: "ghcr.io/esphome/esphome:2025.10.3",
    command: "/entrypoint.sh dashboard /config",
    state: "running",
    health: null,
    upFor: 52 * MIN,
    createdAgo: 53 * MIN,
    ports: [{ hostIp: "127.0.0.1", hostPort: 6052, containerPort: 6052, protocol: "tcp" }],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.7" },
    env: ["TZ=America/Chicago", "ESPHOME_DASHBOARD_USE_PING=true"],
    mounts: [{ type: "volume", name: "esphome-config", source: "/var/lib/docker/volumes/esphome-config/_data", target: "/config", rw: true }],
    restart: "unless-stopped",
    cpu: 0.8,
    mem: 182_000_000,
    limit: 33_554_432_000,
    pids: 14,
    devices: ["/dev/ttyUSB0"],
  });
}

function containersDevices(engine: EngineKind, ids: string[]): ContainerDevices[] {
  if (engine === "wslc" || engine === "apple") return [];
  return ids.flatMap((cid) => {
    const def = defOf(cid);
    if (!def?.devices?.length) return [];
    const devices = def.devices.map((entry) => {
      const [host, inside = host, permissions = "rwm"] = entry.split(":");
      return { host, container: inside, permissions };
    });
    return [{ id: containerId(def.name), devices }];
  });
}

// ───────────── Installing ─────────────

const WINGET_LINES = [
  `Running winget ${WINGET_ARGS}`,
  "Windows asks for administrator rights before usbipd-win installs.",
  `Found usbipd-win [dorssel.usbipd-win] Version ${PINNED}`,
  "This application is licensed to you by its owner.",
  "Microsoft is not responsible for, nor does it grant any licenses to, third-party packages.",
  `Downloading ${MSI}`,
  "Successfully verified installer hash",
  "Starting package install...",
  "Successfully installed",
];
const MSI_LINES = [
  `Downloading usbipd-win ${PINNED} (4.5 MB) from GitHub…`,
  "Downloaded 30%",
  "Downloaded 70%",
  "Downloaded 100%",
  "The download matches its SHA-256 from the release.",
  "Windows asks for administrator rights before usbipd-win installs.",
  "Installed.",
];

// ───────────── Handlers ─────────────

export const handlers: Record<string, Handler> = {
  usb_devices: () => view(),
  // Looking where the containers run takes a moment on Windows: Quayside asks inside the WSL distro.
  usb_engine: async (a) => {
    if (!active()) return refusal();
    await later(onLinux ? 40 : 500);
    return engineDevices(a.engine as EngineKind);
  },
  containers_devices: (a) => (active() ? containersDevices(a.engine as EngineKind, (a.ids as string[]) ?? []) : refusal()),
  usb_share: async (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const p = byBus(a.busId);
    if (!p) return fail("command", "The device isn't plugged in anymore. Plug it in again, then try again.", `usbipd: error: There is no device with busid '${String(a.busId)}'.`);
    // Windows' administrator prompt.
    await later(900);
    if (is("fails")) return Promise.reject(cancelled);
    p.device.state = "shared";
    p.device.forced = !!a.force;
    p.device.guid = guidOf(p.device.id);
    return view();
  },
  usb_unshare: async (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const p = a.busId ? byBus(a.busId) : plugs.find((x) => x.device.guid === a.guid);
    if (!p) return fail("command", "The device isn't plugged in anymore. Plug it in again, then try again.", `usbipd: error: There is no device with busid '${String(a.busId)}'.`);
    await later(900);
    if (is("fails")) return Promise.reject(cancelled);
    p.device.auto = null;
    unplug(p);
    // A shared device that isn't plugged in is forgotten.
    if (!p.device.busId) plugs = plugs.filter((x) => x !== p);
    Object.assign(p.device, { state: "notShared", forced: false, guid: null });
    return view();
  },
  usb_attach: async (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const p = byBus(a.busId);
    if (!p) return fail("command", "The device isn't plugged in anymore. Plug it in again, then try again.", `usbipd: error: There is no device with busid '${String(a.busId)}'.`);
    if (p.device.state === "notShared") return fail("command", "Share the device first. Windows asks for administrator rights once.", `usbipd: error: Device is not shared; run 'usbipd bind --busid ${p.device.busId}' as administrator first.`);
    if (p.device.state === "attached") return fail("command", "The device is already attached. Detach it first.", `usbipd: error: Device with busid '${p.device.busId}' is already attached to a client.`);
    await later(1200);
    if (is("fails")) {
      return fail(
        "command",
        FIREWALL,
        `usbipd: info: Using WSL distribution 'Ubuntu-24.04' to attach; the device will be available in all WSL 2 distributions.\nusbipd: info: Detected networking mode 'nat'.\nusbipd: info: Using IP address 172.27.208.1 to reach the host.\nWSL usbip: error: tcp connect\nusbipd: warning: A firewall appears to be blocking the connection; ensure TCP port 3240 is allowed.\nusbipd: error: Failed to attach device with busid '${p.device.busId}'.`,
      );
    }
    plugIn(p, plugs);
    return view();
  },
  usb_detach: async (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const p = byBus(a.busId);
    if (p?.device.state !== "attached") return fail("command", "usbipd-win: Device is not attached.", "usbipd: error: Device is not attached.");
    await later(300);
    // Attaching automatically would attach it again at once, so detaching turns it off.
    p.device.auto = null;
    unplug(p);
    return view();
  },
  usb_auto_attach: async (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const p = plugs.find((x) => x.device.id === a.id);
    if (!p) return fail("invalidInput", "That device isn't in usbipd-win's list anymore.");
    if (!a.on) {
      p.device.auto = null;
      return view();
    }
    if (p.device.state === "notShared") return fail("invalidInput", `Share ${p.device.name} first. Windows asks for administrator rights once.`);
    if (!p.device.busId) return fail("invalidInput", `${p.device.name} isn't plugged in, so it can't attach automatically yet.`);
    const inWsl = a.engine === "docker" || a.engine === "podman";
    p.device.auto = { state: inWsl ? "on" : "waiting", detail: null };
    // usbipd-win's loop attaches it straight away, unless a firewall is in the way.
    if (inWsl && p.device.state === "shared") {
      await later(600);
      if (is("fails")) p.device.auto = { state: "on", detail: "A firewall appears to be blocking the connection; ensure TCP port 3240 is allowed." };
      else plugIn(p, plugs);
    }
    return view();
  },
  usb_install: (a) => {
    if (!active()) return refusal();
    if (onLinux) return windowsOnly();
    const viaWinget = a.method === "winget";
    if (viaWinget && !winget) return fail("unsupported", "winget isn't installed. Install usbipd-win with its installer instead.");
    const send = sender<string>(a.onOutput);
    const lines = viaWinget ? WINGET_LINES : MSI_LINES;
    return timeline(
      a.jobId as string | undefined,
      320,
      lines.map((line) => () => send(line)),
      () => {
        installed = true;
        version = PINNED;
        return view();
      },
    );
  },
};
