import { describe, expect, it } from "vitest";
import { devicesFromInspect } from "../lib/gpuInspect";
import { specFromContainer } from "../lib/inspect";
import {
  attachedKey,
  deviceFlag,
  deviceParts,
  deviceProblem,
  deviceSpec,
  nodesOf,
  reaches,
  takesFromWindows,
  usersOf,
  type DeviceNode,
  type UsbDevice,
  type UsbView,
  type VmDevice,
} from "../lib/usbDevices";

const device = (more: Partial<UsbDevice> = {}): UsbDevice => ({
  id: "USB\\VID_1A86&PID_7523\\5&2C4B1E6A&0&1",
  busId: "2-1",
  vid: "1a86",
  pid: "7523",
  name: "USB-SERIAL CH340 (COM3)",
  serial: null,
  kind: "serial",
  state: "attached",
  forced: false,
  guid: null,
  client: "172.27.220.183",
  auto: null,
  nodes: [],
  ...more,
});
const port: DeviceNode = { path: "/dev/ttyUSB0", kind: "serial", byId: "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0" };
const bus: DeviceNode = { path: "/dev/bus/usb/001/002", kind: "usb", byId: null };
const vm = (more: Partial<VmDevice> = {}): VmDevice => ({ port: "1-1", vid: "1a86", pid: "7523", serial: null, manufacturer: null, product: "USB Serial", kind: "serial", nodes: [port, bus], ...more });

describe("a device's paths where the engine runs", () => {
  it("finds a Windows device's paths in WSL by its ids and serial number, once it's attached", () => {
    expect(nodesOf(device(), [vm()])).toEqual([port, bus]);
    // Two J-Links have the same ids; their serial numbers tell them apart.
    const jlink = device({ vid: "1366", pid: "1051", serial: "001050139568" });
    const other = vm({ vid: "1366", pid: "1051", serial: "001050114502", nodes: [{ path: "/dev/ttyACM1", kind: "serial", byId: null }] });
    const same = vm({ vid: "1366", pid: "1051", serial: "001050139568", nodes: [{ path: "/dev/ttyACM0", kind: "serial", byId: null }] });
    expect(nodesOf(jlink, [other, same]).map((n) => n.path)).toEqual(["/dev/ttyACM0"]);
    expect(nodesOf(device({ state: "shared" }), [vm()]), "WSL doesn't have it until it's attached").toEqual([]);
    expect(nodesOf(device(), undefined)).toEqual([]);
    expect(nodesOf(device({ state: "available", nodes: [port] }), []), "on Linux a device brings its own").toEqual([port]);
  });

  it("knows which running containers have a device: by its path, its stable name or the whole bus", () => {
    expect([reaches(port, "/dev/ttyUSB0"), reaches(port, "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0"), reaches(port, "/dev/ttyUSB1")]).toEqual([true, true, false]);
    expect([reaches(bus, "/dev/bus/usb"), reaches(bus, "/dev/bus/usb/001/"), reaches(bus, "/dev/bus/usb/002"), reaches(port, "/dev/bus/usb")]).toEqual([true, true, false, false]);
    const users = usersOf(
      [port, bus],
      [
        { id: "c1", devices: [{ host: "/dev/ttyUSB0", container: "/dev/ttyUSB0", permissions: "rwm" }, { host: "/dev/bus/usb", container: "/dev/bus/usb", permissions: "rwm" }] },
        { id: "c2abcdef0123456789", devices: [{ host: "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0", container: "/dev/esp", permissions: "rw" }] },
        { id: "c3", devices: [{ host: "/dev/ttyACM0", container: "/dev/ttyACM0", permissions: "rwm" }] },
      ],
      new Map([["c1", "esphome"]]),
    );
    expect(users).toEqual([
      { id: "c1", name: "esphome", inside: "/dev/ttyUSB0" },
      { id: "c2abcdef0123456789", name: "c2abcdef0123", inside: "/dev/esp" },
    ]);
  });

  it("looks where containers run again only when what's attached changes", () => {
    const view = (devices: UsbDevice[]): UsbView => ({ platform: "windows", on: true, unsupported: null, tool: null, devices, error: null, readMs: 80 });
    expect(attachedKey(view([device({ id: "c", state: "available" }), device({ id: "b", state: "shared" }), device({ id: "a" })]))).toBe("a|c");
    expect(attachedKey(view([device({ state: "shared" })]))).toBe("");
    expect(attachedKey(undefined)).toBe("");
  });
});

describe("a device in the Run dialog", () => {
  it("writes each device as --device takes it, with permissions only when they aren't rwm", () => {
    expect(deviceSpec(" /dev/ttyUSB0 ", "")).toBe("/dev/ttyUSB0");
    expect(deviceSpec("/dev/ttyUSB0", "/dev/ttyUSB0")).toBe("/dev/ttyUSB0");
    expect(deviceSpec("/dev/ttyUSB0", "/dev/esp")).toBe("/dev/ttyUSB0:/dev/esp");
    expect(deviceSpec("/dev/ttyUSB0", "", "rw")).toBe("/dev/ttyUSB0:/dev/ttyUSB0:rw");
    expect(deviceSpec("/dev/ttyUSB0", "", "rwm")).toBe("/dev/ttyUSB0");
    for (const entry of ["/dev/ttyUSB0", "/dev/ttyUSB0:/dev/esp", "/dev/ttyUSB0:/dev/ttyUSB0:rw"]) {
      const { host, inside, permissions } = deviceParts(entry);
      expect(deviceSpec(host, inside, permissions)).toBe(entry);
    }
    expect(deviceParts("/dev/ttyUSB0:/dev/ttyUSB0")).toEqual({ host: "/dev/ttyUSB0", inside: "", permissions: null });
    expect([deviceFlag("/dev/ttyUSB0"), deviceFlag("/dev/ttyUSB0", "/dev/esp")]).toEqual(["--device /dev/ttyUSB0", "--device /dev/ttyUSB0:/dev/esp"]);
  });

  it("takes a path under /dev, and an absolute path inside", () => {
    expect(deviceProblem("", "")).toBe("Choose a device, or type its path, like /dev/ttyUSB0.");
    for (const bad of ["ttyUSB0", "/etc/shadow", "/dev/../etc/shadow", "/dev/tty USB0", "/dev/ttyUSB0:/dev/x"]) expect(deviceProblem(bad, ""), bad).toBe("Use a path under /dev, like /dev/ttyUSB0.");
    for (const bad of ["relative", "/dev/a:b", "/x/../y"]) expect(deviceProblem("/dev/ttyUSB0", bad), bad).toBe("Use an absolute path inside the container, like /dev/ttyUSB0.");
    expect([deviceProblem("/dev/ttyUSB0", ""), deviceProblem("/dev/bus/usb", "/dev/bus/usb"), deviceProblem("/dev/serial/by-id/usb-x", "/dev/esp")]).toEqual([null, null, null]);
  });

  it("keeps a container's devices when it's edited, and leaves its GPUs to the GPUs field", () => {
    const devices = [
      { PathOnHost: "/dev/ttyUSB0", PathInContainer: "/dev/ttyUSB0", CgroupPermissions: "rwm" },
      { PathOnHost: "/dev/serial/by-id/usb-x", PathInContainer: "/dev/esp", CgroupPermissions: "rw" },
      { PathOnHost: "/dev/dxg", PathInContainer: "/dev/dxg", CgroupPermissions: "rwm" },
    ];
    const container = { Name: "/esphome", Config: { Image: "ghcr.io/esphome/esphome" }, HostConfig: { Devices: devices } };
    expect(devicesFromInspect(container)).toEqual(["/dev/ttyUSB0", "/dev/serial/by-id/usb-x:/dev/esp:rw"]);
    const spec = specFromContainer(container, {}, []);
    expect(spec.devices).toEqual(["/dev/ttyUSB0", "/dev/serial/by-id/usb-x:/dev/esp:rw"]);
    expect([spec.gpus, spec.gpuDriver]).toEqual(["all", "directx"]);
    expect(specFromContainer({ ...container, HostConfig: {} }, {}, []).devices).toBeUndefined();
  });
});

describe("devices Windows uses every day", () => {
  it("says what Windows loses before a keyboard, a drive, Bluetooth or a network adapter goes to WSL", () => {
    expect(takesFromWindows(device({ kind: "input" }))).toBe("If it's your keyboard, mouse or security key, Windows can't use it while it's attached to WSL.");
    expect(takesFromWindows(device({ kind: "storage" }))).toMatch(/^Windows can't open its files/);
    expect(takesFromWindows(device({ kind: "bluetooth" }))).toMatch(/every Bluetooth device on it/);
    expect(takesFromWindows(device({ kind: "network" }))).toMatch(/network adapter/);
    expect([takesFromWindows(device()), takesFromWindows(device({ kind: "camera" }))]).toEqual([null, null]);
  });
});
