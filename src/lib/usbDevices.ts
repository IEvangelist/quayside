/**
 * USB and serial devices for containers (docs/specs/w3-usb-devices.md, `src-tauri/src/usb`), behind
 * the `usb-devices` Labs flag. On Windows, usbipd-win shares a device with WSL, where Docker Engine
 * and Podman machines give it to containers; on Linux, containers take this computer's devices as
 * they are. The Devices page reads usbipd-win's state every 30 seconds while it shows, and at once
 * when the backend says a device was plugged in or removed (`usb://changed`); nothing reads it
 * otherwise. Where the engine's containers run is looked at only when what's attached changes.
 */
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { usePageVisible } from "./queries";

export type UsbPlatform = "windows" | "linux" | "macos";
export type DeviceState = "notShared" | "shared" | "attached" | "unplugged" | "incompatible" | "available";
export type DeviceKind = "serial" | "input" | "storage" | "camera" | "audio" | "network" | "bluetooth" | "other";

export interface DeviceNode {
  path: string;
  /** A serial port (/dev/ttyUSB0), or the whole device for programs that talk USB themselves. */
  kind: "serial" | "usb";
  /** The name under /dev/serial/by-id that stays the same on any port. */
  byId: string | null;
}

export interface AutoAttach {
  /** usbipd-win's loop runs; no engine in WSL is in use yet; or the loop ended. */
  state: "on" | "waiting" | "stopped";
  /** What the loop said last. */
  detail: string | null;
}

export interface UsbDevice {
  /** usbipd-win's instance id on Windows; the ids and serial number or port on Linux. */
  id: string;
  /** usbipd-win's bus id (2-1), or the port on Linux (1-2.1). */
  busId: string | null;
  vid: string | null;
  pid: string | null;
  name: string;
  serial: string | null;
  kind: DeviceKind;
  state: DeviceState;
  /** Shared with --force: Windows can't use it until it's unshared and Windows restarts. */
  forced: boolean;
  /** usbipd-win's id for a shared device, which unsharing one that isn't plugged in takes. */
  guid: string | null;
  /** WSL's address while attached. */
  client: string | null;
  auto: AutoAttach | null;
  /** On Linux, its device nodes. On Windows they're inside WSL (`useEngineDevices`). */
  nodes: DeviceNode[];
}

export interface InstallPlan {
  /** winget is here, so it installs the newest usbipd-win; otherwise Quayside downloads `version`. */
  winget: boolean;
  version: string;
  url: string;
  bytes: number;
  sha256: string;
  commands: string[];
}

export interface UsbTool {
  installed: boolean;
  version: string | null;
  path: string | null;
  outdated: boolean;
  minimum: string;
  install: InstallPlan;
}

export interface UsbView {
  platform: UsbPlatform;
  on: boolean;
  /** Why this computer can't give containers its devices. */
  unsupported: string | null;
  tool: UsbTool | null;
  devices: UsbDevice[];
  error: string | null;
  readMs: number;
}

/** A USB device where the engine's containers run. */
export interface VmDevice {
  port: string;
  vid: string;
  pid: string;
  serial: string | null;
  manufacturer: string | null;
  product: string | null;
  kind: DeviceKind;
  nodes: DeviceNode[];
}

export interface EngineDevices {
  engine: EngineKind;
  supported: boolean;
  /** Why it can't, or what to know first. */
  reason: string | null;
  /** Where its containers run: a WSL distro, or "this computer". */
  place: string | null;
  devices: VmDevice[];
}

export interface DeviceMapping {
  host: string;
  container: string;
  permissions: string | null;
}

export interface ContainerDevices {
  id: string;
  devices: DeviceMapping[];
}

export const usbApi = {
  devices: () => call<UsbView>("usb_devices"),
  engine: (engine: EngineKind) => call<EngineDevices>("usb_engine", { engine }),
  containers: (engine: EngineKind, ids: string[]) => call<ContainerDevices[]>("containers_devices", { engine, ids }),
  share: (busId: string, force: boolean) => call<UsbView>("usb_share", { busId, force }),
  /** By its bus id while it's plugged in, else by its GUID. Attach automatically turns off for it. */
  unshare: (d: Pick<UsbDevice, "busId" | "guid">) => call<UsbView>("usb_unshare", { busId: d.busId, guid: d.busId ? null : d.guid }),
  attach: (engine: EngineKind | null, busId: string) => call<UsbView>("usb_attach", { engine, busId }),
  /** Attach automatically turns off for it first, or usbipd-win would attach it again. */
  detach: (busId: string) => call<UsbView>("usb_detach", { busId }),
  autoAttach: (engine: EngineKind | null, id: string, on: boolean) => call<UsbView>("usb_auto_attach", { engine, id, on }),
  install: (method: "winget" | "msi", jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<UsbView>("usb_install", { method, jobId, onOutput: channel });
  },
};

export const USB_KEY = ["usb"];
/** How often the Devices page reads usbipd-win's state while it shows, besides when a device changes. */
export const USB_REFRESH = 30_000;
/** The backend's word that a USB device was plugged in or removed (`src-tauri/src/usb/changes.rs`). */
export const USB_CHANGED_EVENT = "usb://changed";

/**
 * This computer's devices: read every 30 seconds while `live` and the window shows, and at once when
 * a device is plugged in or removed; else once.
 */
export function useUsbDevices({ live = false, enabled = true }: { live?: boolean; enabled?: boolean } = {}) {
  const visible = usePageVisible();
  const client = useQueryClient();
  const following = live && enabled && visible;
  useEffect(() => {
    if (!following) return;
    return bindListener(
      listen(USB_CHANGED_EVENT, () => void client.invalidateQueries({ queryKey: USB_KEY })),
      USB_CHANGED_EVENT,
    );
  }, [client, following]);
  return useQuery({ queryKey: USB_KEY, queryFn: usbApi.devices, enabled, refetchInterval: following ? USB_REFRESH : false, staleTime: live ? 1_000 : 30_000 });
}

/** What's attached now, as a key: where the engine's containers run is read again only when it changes. */
export function attachedKey(view: UsbView | undefined): string {
  return (view?.devices ?? [])
    .filter((d) => d.state === "attached" || d.state === "available")
    .map((d) => d.id)
    .sort()
    .join("|");
}

/** The devices an engine's containers can have, read where they run, again only when `key` changes. */
export function useEngineDevices(engine: EngineKind | null, key: string, enabled = true) {
  return useQuery({ queryKey: [engine, "usb", "engine", key], queryFn: () => usbApi.engine(engine!), enabled: !!engine && enabled, staleTime: Infinity, retry: false });
}

/** Which of these running containers have devices: asked again only when the running ones change. */
export function useContainersDevices(engine: EngineKind | null, ids: string[], enabled = true) {
  const key = [...ids].sort().join(",");
  return useQuery({
    queryKey: [engine, "usb", "containers", key],
    queryFn: () => usbApi.containers(engine!, ids),
    enabled: !!engine && enabled && ids.length > 0,
    staleTime: Infinity,
    retry: false,
  });
}

// ───────────── Reading it ─────────────

const same = (a: string | null | undefined, b: string | null | undefined) => !!a && !!b && a.toLowerCase() === b.toLowerCase();

/** A device's nodes where the engine runs: its own on Linux; on Windows, those of the device WSL has with the same ids and serial number. */
export function nodesOf(device: UsbDevice, vm: VmDevice[] | undefined): DeviceNode[] {
  if (device.nodes.length) return device.nodes;
  if (device.state !== "attached") return [];
  return (vm ?? []).filter((v) => same(device.vid, v.vid) && same(device.pid, v.pid) && (!device.serial || same(device.serial, v.serial))).flatMap((v) => v.nodes);
}

/** Whether a container given `host` reaches this node: by its path, its stable name, or the whole bus. */
export function reaches(node: DeviceNode, host: string): boolean {
  const path = host.replace(/\/+$/, "");
  return path === node.path || node.byId === path || (node.kind === "usb" && (path === "/dev/bus/usb" || node.path.startsWith(`${path}/`)));
}

export interface DeviceUser {
  id: string;
  name: string;
  /** Where the container sees it. */
  inside: string;
}

/** The running containers that have one of these nodes. */
export function usersOf(nodes: DeviceNode[], mappings: ContainerDevices[] | undefined, names: Map<string, string>): DeviceUser[] {
  const users: DeviceUser[] = [];
  for (const c of mappings ?? []) {
    const hit = c.devices.find((m) => nodes.some((n) => reaches(n, m.host)));
    if (hit && !users.some((u) => u.id === c.id)) users.push({ id: c.id, name: names.get(c.id) ?? c.id.slice(0, 12), inside: hit.container });
  }
  return users;
}

/** The ids as `usbipd list` shows them: 1a86:7523. */
export function idsOf(d: Pick<UsbDevice, "vid" | "pid">): string | null {
  return d.vid && d.pid ? `${d.vid}:${d.pid}` : null;
}

/** Devices people use every day on Windows: sharing one takes it away from Windows until it's detached. */
export function takesFromWindows(d: UsbDevice): string | null {
  switch (d.kind) {
    case "input":
      return t("usbDevices.takesFromWindows.input", "If it's your keyboard, mouse or security key, Windows can't use it while it's attached to WSL.");
    case "storage":
      return t("usbDevices.takesFromWindows.storage", "Windows can't open its files while it's attached to WSL. Eject it in Windows first.");
    case "bluetooth":
      return t("usbDevices.takesFromWindows.bluetooth", "Windows' Bluetooth stops while it's attached to WSL, with every Bluetooth device on it.");
    case "network":
      return t("usbDevices.takesFromWindows.network", "Windows loses this network adapter while it's attached to WSL.");
    default:
      return null;
  }
}

/** `--device` for the docker CLI, as someone would type it. */
export function deviceFlag(path: string, inside = path): string {
  return inside === path ? `--device ${path}` : `--device ${path}:${inside}`;
}

/**
 * A device as the Run dialog takes one: a path under /dev, then optionally where it goes inside and
 * its permissions (some of rwm). Null when it reads; otherwise what to fix.
 */
export function deviceProblem(host: string, inside: string): string | null {
  const path = (p: string) => p.startsWith("/") && !p.split("/").includes("..") && !/[\s:]/.test(p);
  const example = { example: "/dev/ttyUSB0", folder: "/dev" };
  if (!host.trim()) return t("usbDevices.deviceProblem.empty", "Choose a device, or type its path, like {{example}}.", example);
  if (!host.trim().startsWith("/dev/") || !path(host.trim())) return t("usbDevices.deviceProblem.notDev", "Use a path under {{folder}}, like {{example}}.", example);
  if (inside.trim() && !path(inside.trim())) return t("usbDevices.deviceProblem.inside", "Use an absolute path inside the container, like {{example}}.", example);
  return null;
}

/** The run spec's `devices` entry: the host path alone when it's the same inside, with permissions only when they aren't rwm. */
export function deviceSpec(host: string, inside: string, permissions: string | null = null): string {
  const h = host.trim();
  const i = inside.trim() || h;
  if (permissions && permissions !== "rwm") return `${h}:${i}:${permissions}`;
  return i === h ? h : `${h}:${i}`;
}

/** A run spec's `devices` entry as the Run dialog's row: the path inside is empty when it's the same. */
export function deviceParts(entry: string): { host: string; inside: string; permissions: string | null } {
  const [host = "", inside = "", permissions = ""] = entry.split(":");
  return { host, inside: inside === host ? "" : inside, permissions: permissions || null };
}
