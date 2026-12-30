// @vitest-environment jsdom
/**
 * USB devices for containers (docs/specs/w3-usb-devices.md) over the demo's fixtures: the Devices page
 * while the flag is off and on, sharing (after saying what Windows loses), attaching and detaching,
 * installing usbipd-win, an engine that can't take devices, and the Run dialog's Devices field.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender } from "../../demo/fixtures/plumbing";
import { containerId, engines } from "../../demo/fixtures/world";
import { RunDialog } from "../components/RunDialog";
import { ActivityProvider } from "../lib/activity";
import type { EngineKind } from "../lib/api";
import { EngineProvider, useEngine } from "../lib/engine";
import type { Feature } from "../lib/features";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import type { EngineDevices, UsbDevice, UsbTool, UsbView } from "../lib/usbDevices";
import { DevicesPage } from "../pages/Devices";

beforeAll(() => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

/** Replaces a command's demo answer for one test, keeping the calls for assertions. */
function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

/** Makes `kind` the active engine, ready. */
function activeEngine(kind: EngineKind) {
  answer("engines_bootstrap", () => ({
    engines: engines.map((e) => (e.kind === kind ? { ...e, state: { kind: "ready", version: "version" in e.state && e.state.version ? e.state.version : "5.6.2" } } : e)),
    active: { kind, generation: 1 },
  }));
}

const flag = (on: boolean): Feature => ({
  id: "usb-devices",
  title: "USB devices",
  summary: "Gives containers this computer's USB and serial devices: on Windows through usbipd-win and WSL, on Linux directly.",
  effects: [],
  docs: "usb-devices",
  restart: false,
  shipped: true,
  on,
  active: on,
  hidden: false,
  lock: null,
  available: true,
  reason: null,
  confirmed: on,
});
const flagOn = () => answer("features_list", () => ({ features: [flag(true)], environment: null }));

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function show(at: string, children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Connected>{children}</Connected>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  return userEvent.setup({ delay: null });
}

const TOOL: UsbTool = {
  installed: true,
  version: "5.3.0",
  path: "C:\\Program Files\\usbipd-win\\usbipd.exe",
  outdated: false,
  minimum: "4.0.0",
  install: {
    winget: true,
    version: "5.3.0",
    url: "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi",
    bytes: 4_501_504,
    sha256: "1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938",
    commands: ["winget install --exact --id dorssel.usbipd-win --source winget --accept-package-agreements --accept-source-agreements --disable-interactivity"],
  },
};

const base = { serial: null, forced: false, guid: null, client: null, auto: null, nodes: [] };
const CH340: UsbDevice = { ...base, id: "USB\\VID_1A86&PID_7523\\5&2C4B1E6A&0&1", busId: "2-1", vid: "1a86", pid: "7523", name: "USB-SERIAL CH340 (COM3)", kind: "serial", state: "attached", guid: "358623cf-530e-4db0-87d1-bec49d24ad35", client: "172.27.220.183", auto: { state: "on", detail: null } };
const UNO: UsbDevice = { ...base, id: "USB\\VID_2341&PID_0043\\95037323935351D0D1A1", busId: "2-3", vid: "2341", pid: "0043", name: "Arduino Uno (COM4)", serial: "95037323935351D0D1A1", kind: "serial", state: "shared", guid: "9d2f6e51-8a0b-4c1e-b7d3-52c8e1f04a69" };
const RECEIVER: UsbDevice = { ...base, id: "USB\\VID_046D&PID_C548\\5&1F0A3B27&0&3", busId: "1-3", vid: "046d", pid: "c548", name: "Logitech USB Input Device, USB Input Device", kind: "input", state: "notShared" };
const CP2102: UsbDevice = { ...base, id: "USB\\VID_10C4&PID_EA60\\0001", busId: null, vid: "10c4", pid: "ea60", name: "Silicon Labs CP210x USB to UART Bridge (COM5)", serial: "0001", kind: "serial", state: "unplugged", guid: "1bc13d90-40d2-4436-9f2b-ba6918f6159c" };

const windows = (devices: UsbDevice[], more: Partial<UsbView> = {}): UsbView => ({ platform: "windows", on: true, unsupported: null, tool: TOOL, devices, error: null, readMs: 84, ...more });
const inWsl: EngineDevices = {
  engine: "docker",
  supported: true,
  reason: null,
  place: "Ubuntu-24.04",
  devices: [
    {
      port: "1-1",
      vid: "1a86",
      pid: "7523",
      serial: null,
      manufacturer: null,
      product: "USB Serial",
      kind: "serial",
      nodes: [
        { path: "/dev/ttyUSB0", kind: "serial", byId: "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0" },
        { path: "/dev/bus/usb/001/002", kind: "usb", byId: null },
      ],
    },
  ],
};
const SHOP_API = containerId("shop-api-1");

/** A device's row on the Devices page, by its name. */
const row = (name: string) => screen.getByText(name, { selector: ".device-name" }).closest("li") as HTMLElement;

describe("the Devices page", () => {
  it("says what the flag does while it's off, and turns it on in Labs", async () => {
    activeEngine("docker");
    answer("features_list", () => ({ features: [flag(false)], environment: null }));
    const read = answer("usb_devices", () => windows([]));
    show("/devices", <DevicesPage />);
    expect(await screen.findByText("USB devices is off")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Turn On in Labs" })).toBeTruthy();
    expect(read, "nothing reads devices while the flag is off").not.toHaveBeenCalled();
  });

  it("lists each device with its lamp, its paths in WSL and the containers using it", async () => {
    activeEngine("docker");
    flagOn();
    answer("usb_devices", () => windows([CH340, UNO, RECEIVER, CP2102]));
    const engine = answer("usb_engine", () => inWsl);
    const users = answer("containers_devices", () => [{ id: SHOP_API, devices: [{ host: "/dev/ttyUSB0", container: "/dev/ttyUSB0", permissions: "rwm" }] }]);
    show("/devices", <DevicesPage />);

    await waitFor(() => expect(within(row("USB-SERIAL CH340 (COM3)")).getByText("In use by")).toBeTruthy(), { timeout: 10_000 });
    const ch340 = row("USB-SERIAL CH340 (COM3)");
    expect(within(ch340).getByRole("link", { name: "shop-api-1" }).getAttribute("href")).toBe(`/containers/${SHOP_API}`);
    expect(within(within(ch340).getByRole("list", { name: "Paths for USB-SERIAL CH340 (COM3)" })).getAllByRole("listitem").map((li) => li.querySelector("code")?.textContent)).toEqual([
      "/dev/ttyUSB0",
      "/dev/bus/usb/001/002",
    ]);
    expect(within(ch340).getByRole("button", { name: "Copy --device /dev/ttyUSB0" })).toBeTruthy();
    expect(within(ch340).getByRole("switch", { name: "Attach automatically: USB-SERIAL CH340 (COM3)" })).toBeTruthy();
    expect(within(row("Arduino Uno (COM4)")).getByText("Shared")).toBeTruthy();
    expect(within(row("Logitech USB Input Device, USB Input Device")).getByText("Not shared")).toBeTruthy();
    const unplugged = screen.getByRole("list", { name: "Shared devices that aren't plugged in" });
    expect(within(unplugged).getByText("Unplugged")).toBeTruthy();
    expect(screen.getByText(/^Containers on Docker Engine get the devices you attach to WSL, through Ubuntu-24\.04\./)).toBeTruthy();
    expect(screen.getByText(/The last read took 84 ms\./)).toBeTruthy();
    // Where the containers run is read once for what's attached, and the containers once for who's running.
    expect(engine).toHaveBeenCalledTimes(1);
    expect(engine.mock.calls[0][0]).toMatchObject({ engine: "docker" });
    expect(users).toHaveBeenCalledTimes(1);
  });

  it("attaches a shared device through the engine, and says what Windows loses before sharing a keyboard", async () => {
    activeEngine("docker");
    flagOn();
    answer("usb_devices", () => windows([CH340, UNO, RECEIVER]));
    answer("usb_engine", () => inWsl);
    answer("containers_devices", () => []);
    const attach = answer("usb_attach", () => windows([CH340, { ...UNO, state: "attached" }, RECEIVER]));
    const share = answer("usb_share", () => windows([CH340, UNO, { ...RECEIVER, state: "shared" }]));
    const user = show("/devices", <DevicesPage />);

    await user.click(await within(await waitFor(() => row("Arduino Uno (COM4)"))).findByRole("button", { name: "Attach" }));
    await waitFor(() => expect(attach).toHaveBeenCalled());
    expect(attach.mock.calls[0][0]).toMatchObject({ engine: "docker", busId: "2-3" });

    await user.click(within(row("Logitech USB Input Device, USB Input Device")).getByRole("button", { name: "Share…" }));
    const dialog = await screen.findByRole("dialog", { name: "Share Logitech USB Input Device, USB Input Device?" });
    expect(within(dialog).getByText("If it's your keyboard, mouse or security key, Windows can't use it while it's attached to WSL.")).toBeTruthy();
    expect(within(dialog).getByText(/Other computers on your local network can attach it too/)).toBeTruthy();
    expect(dialog.textContent).toContain("usbipd bind --busid 1-3");
    expect(dialog.textContent).not.toContain("--force");
    await user.click(within(dialog).getByRole("checkbox", { name: "Share with Force" }));
    expect(dialog.textContent).toContain("usbipd bind --busid 1-3 --force");
    await user.click(within(dialog).getByRole("button", { name: "Share" }));
    await waitFor(() => expect(share).toHaveBeenCalled());
    expect(share.mock.calls[0][0]).toMatchObject({ busId: "1-3", force: true });
  });

  it("asks before taking a device from a container, and unshares an unplugged device by its GUID", async () => {
    activeEngine("docker");
    flagOn();
    answer("usb_devices", () => windows([CH340, CP2102]));
    answer("usb_engine", () => inWsl);
    answer("containers_devices", () => [{ id: SHOP_API, devices: [{ host: "/dev/ttyUSB0", container: "/dev/ttyUSB0", permissions: "rwm" }] }]);
    const detach = answer("usb_detach", () => windows([{ ...CH340, state: "shared", client: null, auto: null }, CP2102]));
    const unshare = answer("usb_unshare", () => windows([CH340]));
    const user = show("/devices", <DevicesPage />);

    await waitFor(() => expect(within(row("USB-SERIAL CH340 (COM3)")).getByText("In use by")).toBeTruthy(), { timeout: 10_000 });
    await user.click(within(row("USB-SERIAL CH340 (COM3)")).getByRole("button", { name: "Detach" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Detach USB-SERIAL CH340 (COM3)?" });
    expect(within(confirm).getByText("shop-api-1 uses it, and loses it until it's attached again. Attach automatically turns off for it, or usbipd-win would attach it again.")).toBeTruthy();
    expect(detach).not.toHaveBeenCalled();
    await user.click(within(confirm).getByRole("button", { name: "Detach" }));
    await waitFor(() => expect(detach).toHaveBeenCalled());
    expect(detach.mock.calls[0][0]).toMatchObject({ busId: "2-1" });

    const unplugged = screen.getByRole("list", { name: "Shared devices that aren't plugged in" });
    await user.click(within(unplugged).getByRole("button", { name: "More actions for Silicon Labs CP210x USB to UART Bridge (COM5)" }));
    await user.click(await screen.findByRole("menuitem", { name: "Stop Sharing…" }));
    const stop = await screen.findByRole("alertdialog", { name: "Stop sharing Silicon Labs CP210x USB to UART Bridge (COM5)?" });
    await user.click(within(stop).getByRole("button", { name: "Stop Sharing" }));
    await waitFor(() => expect(unshare).toHaveBeenCalled());
    expect(unshare.mock.calls[0][0]).toMatchObject({ busId: null, guid: "1bc13d90-40d2-4436-9f2b-ba6918f6159c" });
  });

  it("says what installing usbipd-win changes, then installs it with winget", async () => {
    activeEngine("docker");
    flagOn();
    let installed = false;
    answer("usb_devices", () => (installed ? windows([RECEIVER]) : windows([], { tool: { ...TOOL, installed: false, version: null, path: null } })));
    const install = answer("usb_install", (a) => {
      const send = sender<string>(a.onOutput);
      send("Successfully installed");
      installed = true;
      return windows([RECEIVER]);
    });
    const user = show("/devices", <DevicesPage />);

    const setup = await screen.findByRole("region", { name: "Share USB devices with WSL" });
    expect(within(setup).getByText("Adds a Windows Firewall rule that lets your local network reach it on TCP port 3240")).toBeTruthy();
    expect(setup.textContent).toContain("winget install --exact --id dorssel.usbipd-win");
    expect(within(setup).getByRole("button", { name: /^Use the Installer \(4\.5\sMB\)$/ })).toBeTruthy();
    await user.click(within(setup).getByRole("button", { name: "Install with winget" }));
    await waitFor(() => expect(install).toHaveBeenCalled());
    expect(install.mock.calls[0][0]).toMatchObject({ method: "winget" });
    await waitFor(() => expect(row("Logitech USB Input Device, USB Input Device")).toBeTruthy());
  });

  it("says when the engine in use can't give containers devices, and still shares them with WSL", async () => {
    activeEngine("wslc");
    flagOn();
    answer("usb_devices", () => windows([CH340, UNO]));
    const engine = answer("usb_engine", () => inWsl);
    show("/devices", <DevicesPage />);
    expect(await screen.findByText("WSL Containers can't pass devices into containers. Docker Engine and Podman can.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Choose Another Engine" })).toBeTruthy();
    expect(within(row("Arduino Uno (COM4)")).getByRole("button", { name: "Attach" })).toBeTruthy();
    expect(engine, "nothing looks inside an engine that can't take devices").not.toHaveBeenCalled();
  });
});

describe("the Run dialog's Devices", () => {
  function renderRun() {
    return show("/images", <RunDialog image="ghcr.io/esphome/esphome:2025.10.3" onClose={() => {}} />);
  }
  const devicesField = async () => {
    // Devices wait under More Options until the container has one.
    await userEvent.setup({ delay: null }).click(await screen.findByRole("button", { name: /^More Options/ }, { timeout: 10_000 }));
    return (await screen.findByText("Devices", { selector: "legend" }, { timeout: 10_000 })).closest("fieldset") as HTMLElement;
  };

  it("gives a new container a device Quayside found, at another path inside", async () => {
    activeEngine("docker");
    flagOn();
    answer("usb_devices", () => windows([CH340]));
    answer("usb_engine", () => inWsl);
    const run = answer("container_run", () => "f00d");
    const user = renderRun();

    const field = await devicesField();
    const found = await within(field).findByRole("group", { name: "Devices Quayside found" }, { timeout: 10_000 });
    const picks = within(found).getAllByRole("button");
    expect(picks.map((b) => b.textContent)).toEqual(["/dev/ttyUSB0 USB Serial, serial port", "/dev/bus/usb/001/002 USB Serial, whole device"]);
    await user.click(picks[0]);
    expect((within(field).getByRole("combobox", { name: "Device" }) as HTMLInputElement).value).toBe("/dev/ttyUSB0");
    expect(within(field).getAllByRole("button", { name: /\/dev\// }), "a device in a row isn't offered again").toHaveLength(1);
    await user.type(within(field).getByRole("textbox", { name: "Path in container" }), "/dev/esp");
    await user.click(screen.getByRole("button", { name: "Run Container" }));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0][0].spec.devices).toEqual(["/dev/ttyUSB0:/dev/esp"]);
  }, 30_000);

  it("won't run with a device that isn't a path under /dev", async () => {
    activeEngine("docker");
    flagOn();
    answer("usb_devices", () => windows([UNO]));
    const engine = answer("usb_engine", () => inWsl);
    const run = answer("container_run", () => "f00d");
    const user = renderRun();

    const field = await devicesField();
    expect(await within(field).findByText(/Arduino Uno \(COM4\) is shared but not attached\./)).toBeTruthy();
    expect(engine, "WSL has no USB bus until something is attached").not.toHaveBeenCalled();
    await user.click(within(field).getByRole("button", { name: "Add Device" }));
    await user.type(within(field).getByRole("combobox", { name: "Device" }), "ttyUSB0");
    expect(within(field).getByRole("alert").textContent).toBe("Use a path under /dev, like /dev/ttyUSB0.");
    await user.click(screen.getByRole("button", { name: "Run Container" }));
    expect(run).not.toHaveBeenCalled();
  }, 30_000);

  it("says why WSL Containers can't take one", async () => {
    activeEngine("wslc");
    flagOn();
    const read = answer("usb_devices", () => windows([CH340]));
    renderRun();
    const field = await devicesField();
    expect(within(field).getByText("WSL Containers can't pass devices into containers. Docker Engine and Podman can.")).toBeTruthy();
    const add = within(field).getByRole("button", { name: "Add Device" });
    expect(add.hasAttribute("disabled") || add.getAttribute("aria-disabled") === "true").toBe(true);
    expect(read, "nothing reads devices for an engine that can't take them").not.toHaveBeenCalled();
  }, 30_000);
});
