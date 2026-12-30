// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { OpenInBrowser } from "../components/OpenInBrowser";
import { RunDialog } from "../components/RunDialog";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { reloadBrowserPorts, savedBrowserPorts, type Owner, type Probe, type Reserved } from "../lib/endpoints";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { PortsPage } from "../pages/Ports";

let visibility: DocumentVisibilityState = "visible";

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollIntoView = () => {};
  // Wide enough that every column shows; jsdom lays nothing out.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => visibility });
  Object.defineProperty(document, "hidden", { configurable: true, get: () => visibility === "hidden" });
  installMocks();
});

const original = { ...handlers };
beforeEach(() => {
  localStorage.clear();
  reloadBrowserPorts();
});
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  vi.useRealTimers();
  visibility = "visible";
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

function Providers({ children, route }: { children: ReactNode; route: string }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">{children}</main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

const renderPage = (route = "/ports") =>
  render(
    <Providers route={route}>
      <Connected>
        <PortsPage />
      </Connected>
    </Providers>,
  );

async function portsTable() {
  renderPage();
  const table = await screen.findByRole("grid", { name: "Published ports" }, { timeout: 10_000 });
  return {
    table,
    row: (address: string) => {
      const found = within(table).getAllByRole("row").find((r) => r.querySelector("[role=rowheader]")?.textContent?.includes(address));
      if (!found) throw new Error(`No row for ${address}`);
      return found;
    },
  };
}

const LOW: Reserved = {
  supported: true,
  ranges: [
    { start: 4980, end: 5079, administered: false, ipv4: true, ipv6: true },
    { start: 50000, end: 50059, administered: true, ipv4: true, ipv6: true },
  ],
  dynamic: { start: 1025, count: 64510 },
  readMs: 0,
  problem: null,
};

describe("the Ports page", () => {
  it("lists each published port with what answers, where it goes and the program holding it, from the containers already listed", async () => {
    const list = answer("endpoints_list", original.endpoints_list);
    const { table, row } = await portsTable();
    await waitFor(() => expect(within(table).getAllByRole("row")).toHaveLength(5));
    expect(list).toHaveBeenCalledWith(expect.objectContaining({ engine: "wslc", containers: expect.arrayContaining([expect.objectContaining({ name: "shop-web-1" })]) }));
    await waitFor(() => expect(row("localhost:8080").textContent).toContain("HTTP 200"));
    expect(row("localhost:8080").textContent).toContain("Shop · Handmade ceramics");
    expect(row("localhost:8080").textContent).toContain("shop / web");
    expect(row("localhost:8080").textContent).toContain("Every network interface");
    expect(row("localhost:3000").textContent).toContain("application/json");
    expect(row("localhost:4317").textContent).toContain("TCP open");
    expect(row("localhost:4317").textContent).toContain("aspire-dashboard");
    expect(row("localhost:18888").textContent).toContain("Aspire Dashboard");
    // WSL Containers forwards ports from dllhost.exe, which reads as its relay rather than a stranger.
    await waitFor(() => expect(row("localhost:8080").textContent).toContain("dllhost.exe"));
    expect(row("localhost:8080").textContent).toContain("Engine relay · PID 31108");
    expect(screen.queryByText(/need a look/)).toBeNull();
  }, 30_000);

  it("marks a program sharing a port and a port nothing answers behind, and filters to them", async () => {
    answer("endpoints_probe", (a) => (original.endpoints_probe(a) as Probe[]).map((p) => (p.check.endsWith(":8080") ? { ...p, answer: { kind: "noReply" } } : p)));
    answer("host_port_owners", (a) => [...(original.host_port_owners(a) as Owner[]), { port: 3000, protocol: "tcp", address: "127.0.0.1", pid: 4812, process: "node.exe", role: null }]);
    const { table, row } = await portsTable();
    await waitFor(() => expect(row("localhost:8080").textContent).toContain("No reply"));
    expect(row("localhost:8080").textContent).toContain("Nothing listens behind it");
    await waitFor(() => expect(row("localhost:3000").textContent).toContain("node.exe listens too"));
    expect(screen.getByText(/2 need a look/)).toBeTruthy();
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("radio", { name: "Problems (2)" }));
    await waitFor(() => expect(within(table).getAllByRole("row")).toHaveLength(3));
    // The program sharing a port is found by name, though the engine's relay is the holder shown first.
    await user.click(screen.getByRole("searchbox", { name: "Filter ports" }));
    await user.paste("node");
    await waitFor(() => expect(within(table).getAllByRole("row")).toHaveLength(2));
    expect(row("localhost:3000").textContent).toContain("node.exe listens too");
  }, 30_000);

  it("says nothing is published when nothing is", async () => {
    answer("endpoints_list", () => []);
    renderPage();
    expect(await screen.findByRole("heading", { name: "No published ports" }, { timeout: 10_000 })).toBeTruthy();
    expect(screen.queryByRole("grid")).toBeNull();
  }, 30_000);

  it("shows Windows' reserved ranges and how to free one, folded until they matter", async () => {
    answer("excluded_port_ranges", () => LOW);
    renderPage();
    const section = await screen.findByRole("region", { name: "Reserved by Windows" }, { timeout: 10_000 });
    expect(within(section).getByText("4980 to 5079")).toBeTruthy();
    expect(within(section).getByText("Windows NAT")).toBeTruthy();
    expect(within(section).getByText("An administrator")).toBeTruthy();
    expect(within(section).getByText("Windows lends ports from 1025 up")).toBeTruthy();
    expect(section.textContent).toContain("netsh int ipv4 set dynamic tcp start=49152 num=16384");
    expect(section.textContent).toContain("Quayside never runs these");
  }, 30_000);

  it("leaves out the reserved ranges where Windows doesn't reserve ports", async () => {
    const read = answer("excluded_port_ranges", () => ({ supported: false, ranges: [], dynamic: null, readMs: 0, problem: null }));
    await portsTable();
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(screen.queryByRole("region", { name: "Reserved by Windows" })).toBeNull();
  }, 30_000);

  it("says who holds each port is unknown when it can't read the programs, and why", async () => {
    // Failing after the probes answer, as the app's retry does, so nothing else redraws the rows.
    answer("host_port_owners", () => new Promise((_, reject) => setTimeout(() => reject({ code: "io", message: "Couldn't read which programs hold ports: Access is denied. (os error 5)", detail: null }), 500)));
    const { row } = await portsTable();
    await waitFor(() => expect(row("localhost:8080").textContent).toContain("HTTP 200"));
    await waitFor(() => expect(row("localhost:8080").textContent).toContain("Unknown"));
    expect(screen.getByText("Couldn't read which programs hold ports: Access is denied. (os error 5)")).toBeTruthy();
  }, 30_000);
});

describe("Check a Port", () => {
  it("says whether a port is free, published, in use or reserved by Windows, and offers the next free one", async () => {
    answer("excluded_port_ranges", () => LOW);
    renderPage("/ports?check=1");
    const dialog = await screen.findByRole("dialog", { name: "Check a Port" }, { timeout: 10_000 });
    const user = userEvent.setup({ delay: null });
    const field = within(dialog).getByRole("textbox", { name: "Port" });
    const check = async (text: string) => {
      await user.clear(field);
      await user.type(field, text);
      await user.click(within(dialog).getByRole("button", { name: "Check" }));
    };

    await check("5000");
    await waitFor(() => expect(within(dialog).getByText("Windows reserved port 5000")).toBeTruthy());
    expect(dialog.textContent).toContain("It's in 4980 to 5079");
    expect(dialog.textContent).toContain("The next free port is 5080");
    expect(dialog.textContent).toContain("startport=5000");

    await check("5432");
    await waitFor(() => expect(within(dialog).getByText("Port 5432 is in use")).toBeTruthy());
    expect(dialog.textContent).toContain("postgres.exe (PID 4120) listens on 0.0.0.0");

    await check("8080");
    await waitFor(() => expect(within(dialog).getByText("Port 8080 is published by shop-web-1")).toBeTruthy());

    await check("50051");
    await waitFor(() => expect(within(dialog).getByText("Port 50051 is free")).toBeTruthy());
    expect(dialog.textContent).toContain("An administrator reserved 50000 to 50059, which doesn't stop a program listening on 50051.");

    await check("70000");
    expect(within(dialog).getByRole("alert").textContent).toBe("Enter a port from 1 to 65535.");
  }, 30_000);
});

describe("probing", () => {
  it("asks once a minute while the window shows, and not while it's hidden", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const probe = answer("endpoints_probe", original.endpoints_probe);
    renderPage();
    const run = async (ms: number) => {
      for (let left = ms; left > 0; left -= 1000) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(Math.min(1000, left));
        });
      }
    };
    await run(5_000);
    expect(probe).toHaveBeenCalledTimes(1);
    await run(60_000);
    expect(probe).toHaveBeenCalledTimes(2);
    visibility = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await run(120_000);
    expect(probe).toHaveBeenCalledTimes(2);
    visibility = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    await run(61_000);
    expect(probe.mock.calls.length).toBeGreaterThanOrEqual(3);
    expect(probe.mock.calls.every(([a]) => a.fresh === false)).toBe(true);
  }, 30_000);
});

describe("Open in Browser", () => {
  const ports = [
    { hostIp: "0.0.0.0", hostPort: 18888, containerPort: 18888, protocol: "tcp" },
    { hostIp: "0.0.0.0", hostPort: 4317, containerPort: 18889, protocol: "tcp" },
  ];

  it("asks once which of a container's ports to open, then remembers it", async () => {
    const opened = answer("plugin:opener|open_url", () => null);
    const { rerender } = render(
      <Providers route="/containers">
        <OpenInBrowser name="aspire-dashboard" ports={ports} />
      </Providers>,
    );
    const user = userEvent.setup({ delay: null });
    await user.click(screen.getByRole("button", { name: "Open in Browser…" }));
    // The menu takes its name from the button that opened it.
    const menu = await screen.findByRole("menu", { name: "Open in Browser…" });
    expect(within(menu).getByText("Opens the port you pick from now on")).toBeTruthy();
    await waitFor(() => expect(within(menu).getByText("HTTP 200 · Aspire Dashboard")).toBeTruthy());
    expect(within(menu).getByText("TCP open")).toBeTruthy();
    await user.click(within(menu).getByRole("menuitem", { name: /localhost:18888/ }));
    await waitFor(() => expect(opened).toHaveBeenCalledWith(expect.objectContaining({ url: "http://localhost:18888" })));
    expect(savedBrowserPorts()).toEqual({ "aspire-dashboard": 18888 });

    rerender(
      <Providers route="/containers">
        <OpenInBrowser name="aspire-dashboard" ports={ports} />
      </Providers>,
    );
    await user.click(await screen.findByRole("button", { name: "Open in Browser" }));
    await waitFor(() => expect(opened).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("button", { name: "Choose the port Open in Browser opens for aspire-dashboard" })).toBeTruthy();
  }, 30_000);

  it("opens a container's only web port straight away", async () => {
    const opened = answer("plugin:opener|open_url", () => null);
    render(
      <Providers route="/containers">
        <OpenInBrowser name="web" ports={[ports[0]]} />
      </Providers>,
    );
    await userEvent.setup({ delay: null }).click(screen.getByRole("button", { name: "Open in Browser" }));
    await waitFor(() => expect(opened).toHaveBeenCalledWith(expect.objectContaining({ url: "http://localhost:18888" })));
    expect(savedBrowserPorts()).toEqual({});
  }, 30_000);
});

describe("Run a Container's ports", () => {
  it("refuses a port Windows reserved, and warns about one a program holds", async () => {
    answer("excluded_port_ranges", () => LOW);
    render(
      <Providers route="/images">
        <Connected>
          <RunDialog image="nginx:1.29" onClose={() => {}} />
        </Connected>
      </Providers>,
    );
    const dialog = await screen.findByRole("dialog", {}, { timeout: 10_000 });
    const user = userEvent.setup({ delay: null });
    await user.click(within(dialog).getByRole("button", { name: "Add Port" }));
    const host = within(dialog).getAllByRole("textbox", { name: /^Host port \d+$/ }).at(-1)!;
    const container = within(dialog).getAllByRole("textbox", { name: /^Container port \d+$/ }).at(-1)!;
    await user.type(container, "80");
    await user.type(host, "5000");
    await waitFor(() => expect(within(dialog).getByText("Windows reserved ports 4980 to 5079, so no program can use 5000. Pick a port outside that range.")).toBeTruthy());
    await user.clear(host);
    await user.type(host, "5432");
    await waitFor(() => expect(within(dialog).getByText("postgres.exe (PID 4120) is listening on port 5432, so the container may not start.")).toBeTruthy(), { timeout: 5_000 });
    expect(within(dialog).queryByRole("alert")).toBeNull();
  }, 30_000);

  it("labels each column over its rows, and names each field by its column and its row's number", async () => {
    render(
      <Providers route="/images">
        <Connected>
          <RunDialog image="nginx:1.29" onClose={() => {}} />
        </Connected>
      </Providers>,
    );
    const dialog = await screen.findByRole("dialog", {}, { timeout: 10_000 });
    const user = userEvent.setup({ delay: null });
    // No variables yet, so no labels over them.
    expect(within(dialog).queryByText("Variable name")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: /^More Options/ }));
    for (const add of ["Add Port", "Add Port", "Add Variable", "Add Volume"]) await user.click(within(dialog).getByRole("button", { name: add }));
    for (const label of ["Host port", "Container port", "Protocol", "Variable name", "Value", "Volume or folder", "Path in container", "Read-only"]) {
      expect(within(dialog).getByText(label, { exact: true, selector: ".run-col" })).toBeTruthy();
    }
    const last = within(dialog).getAllByRole("textbox", { name: /^Host port \d+$/ }).length;
    expect(last).toBeGreaterThanOrEqual(2);
    await user.type(within(dialog).getByRole("textbox", { name: `Host port ${last}` }), "8081");
    expect((within(dialog).getByRole("textbox", { name: `Host port ${last}` }) as HTMLInputElement).value).toBe("8081");
    expect(within(dialog).getByRole("textbox", { name: `Container port ${last}` })).toBeTruthy();
    expect(within(dialog).getByRole("radiogroup", { name: `Protocol ${last}` })).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: `Remove port ${last}` })).toBeTruthy();
    expect(within(dialog).getByRole("textbox", { name: "Variable name 1" })).toBeTruthy();
    expect(within(dialog).getByRole("textbox", { name: "Value 1" })).toBeTruthy();
    expect(within(dialog).getByRole("combobox", { name: "Volume or folder 1" })).toBeTruthy();
    expect(within(dialog).getByRole("textbox", { name: "Path in container 1" })).toBeTruthy();
    await user.click(within(dialog).getByRole("checkbox", { name: "Read-only 1" }));
    expect((within(dialog).getByRole("checkbox", { name: "Read-only 1" }) as HTMLInputElement).checked).toBe(true);

    // Taking a row out numbers the rest again.
    await user.click(within(dialog).getByRole("button", { name: "Remove port 1" }));
    expect((within(dialog).getByRole("textbox", { name: `Host port ${last - 1}` }) as HTMLInputElement).value).toBe("8081");
  }, 30_000);
});
