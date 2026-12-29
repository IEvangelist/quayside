// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { AppForward, RemoteEndpoints } from "../components/RemotePorts";
import { ActivityProvider } from "../lib/activity";
import type { Container } from "../lib/api";
import type { Endpoint, Probe } from "../lib/endpoints";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import type { Forward, RemotePorts, RemoteSide } from "../lib/remotePorts";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { PortsPage } from "../pages/Ports";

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
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1600 });
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const BUILD_BOX = { id: "3f9a0c1e", name: "build-box", host: "build-box.lan" };
const API = "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2";
const WEB = "f0e1d2c3b4a5f6e7d8c9b0a1f2e3d4c5b6a7f8e9d0c1b2a3f4e5d6c7b8a9f0e1";

/** build-box in use from the start, as the engine the app boots with. */
function onBuildBox() {
  answer("engines_bootstrap", async (args) => {
    const boot = (await original.engines_bootstrap(args)) as { active: { kind: string; generation: number } };
    return { ...boot, active: { kind: "docker", generation: boot.active.generation, remote: BUILD_BOX } };
  });
}

function forward(patch: Partial<Forward> = {}): Forward {
  return {
    id: `${WEB.slice(0, 12)}:80`,
    engine: BUILD_BOX.id,
    containerId: WEB.slice(0, 12),
    container: "shop-web-1",
    app: "shop",
    service: "web",
    containerPort: 80,
    hostIp: "0.0.0.0",
    hostPort: 8080,
    host: "build-box.lan",
    localPort: 8081,
    moved: "taken",
    ipv6: true,
    state: { kind: "listening" },
    problem: null,
    byApp: false,
    startedMs: 0,
    restarts: 0,
    readyMs: 410,
    ...patch,
  };
}

function endpoint(id: string, container: string, containerPort: number, hostPort: number, f: Forward | null): Endpoint {
  const side: RemoteSide = { engine: "build-box", address: `build-box.lan:${hostPort}`, hostIp: "0.0.0.0", port: hostPort, forward: f };
  const here = !!f && f.localPort !== 0 && f.state.kind !== "failed";
  return {
    id: `docker:${id.slice(0, 12)}:${hostPort}/tcp`,
    address: here ? `localhost:${f!.localPort}` : side.address,
    hostIp: here ? "127.0.0.1" : "0.0.0.0",
    hostPort: here ? f!.localPort : hostPort,
    protocol: "tcp",
    reach: here ? "thisComputer" : "everywhere",
    phase: "live",
    target: { kind: "service", app: "shop", service: container.split("-")[1], containerId: id, container, image: "nginx:1.29-alpine", port: containerPort },
    engine: "docker",
    check: here && f!.state.kind === "listening" ? `127.0.0.1:${f!.localPort}` : null,
    remote: side,
  };
}

function Providers({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/ports"]}>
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

function OnRemote({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active?.remote ? <>{children}</> : null;
}

function show(ui: ReactNode) {
  render(
    <Providers>
      <OnRemote>{ui}</OnRemote>
    </Providers>,
  );
  return userEvent.setup({ delay: null });
}

async function portsTable() {
  const table = await screen.findByRole("grid", { name: "Published ports" }, { timeout: 10_000 });
  return (address: string) => {
    const found = within(table)
      .getAllByRole("row")
      .find((r) => r.querySelector("[role=rowheader]")?.textContent?.startsWith(address));
    if (!found) throw new Error(`No row for ${address}`);
    return found;
  };
}

describe("The Ports page on a remote engine", () => {
  it("lists a port on its host until it's forwarded, then at localhost with where it comes from, and forwards one", async () => {
    onBuildBox();
    answer("endpoints_list", () => [endpoint(API, "shop-api-1", 3000, 3000, null), endpoint(WEB, "shop-web-1", 80, 8080, forward())]);
    answer("endpoints_probe", (args) => (args.checks as string[]).map((check): Probe => ({ check, answer: { kind: "http", status: 200, title: "Shop", contentType: "text/html", landed: null, redirect: null }, ms: 2, checkedMs: 0 })));
    const owners = answer("host_port_owners", (args) => (args.ports as number[]).map((port) => ({ port, protocol: "tcp", address: "127.0.0.1", pid: 6150, process: "ssh.exe", role: null })));
    const forwarded = answer("remote_port_forward", () => [forward({ id: `${API.slice(0, 12)}:3000`, containerId: API.slice(0, 12), container: "shop-api-1", containerPort: 3000, hostPort: 3000, localPort: 3000, moved: null })]);
    const user = show(<PortsPage />);
    const row = await portsTable();

    const remote = row("build-box.lan:3000");
    expect(remote.textContent).toContain("Not forwarded");
    expect(remote.textContent).toContain("Every interface on build-box");
    expect(remote.textContent).toContain("Remote host");
    const here = row("localhost:8081");
    expect(here.textContent).toContain("build-box.lan:8080, since 8080 is taken here");
    await waitFor(() => expect(row("localhost:8081").textContent).toContain("SSH forward · PID 6150"));
    expect(screen.getByText(/1 forwarded here/)).toBeTruthy();
    // Nothing asks this computer who holds a port that's on build-box.
    expect(owners.mock.calls.every(([args]) => !(args.ports as number[]).includes(3000))).toBe(true);

    await user.click(within(remote).getByRole("button", { name: "Forward build-box.lan:3000 to this computer" }));
    await waitFor(() => expect(forwarded).toHaveBeenCalledWith(expect.objectContaining({ container: API, port: 3000 })));
  }, 20_000);

  it("says why a forward failed, with what to change, and counts it as a problem", async () => {
    onBuildBox();
    const refused = forward({
      localPort: 0,
      moved: null,
      state: { kind: "failed" },
      problem: { code: "refused", message: "build-box refused the forward: AllowTcpForwarding is off there.", fix: "Set AllowTcpForwarding yes in /etc/ssh/sshd_config on build-box.lan." },
    });
    answer("endpoints_list", () => [endpoint(WEB, "shop-web-1", 80, 8080, refused)]);
    show(<PortsPage />);
    const row = await portsTable();
    const failed = row("build-box.lan:8080");
    expect(failed.textContent).toContain("Can't forward");
    expect(failed.textContent).toContain("build-box refused the forward: AllowTcpForwarding is off there.");
    expect(within(failed).getByRole("button", { name: "Forward build-box.lan:8080 to this computer" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Problems (1)" })).toBeTruthy();
  }, 20_000);
});

describe("A container's ports on a remote engine", () => {
  const web: Pick<Container, "id" | "name" | "ports" | "state"> = { id: WEB, name: "shop-web-1", state: "running", ports: [{ hostIp: "0.0.0.0", hostPort: 8080, containerPort: 80, protocol: "tcp" }] };

  it("shows a refused forward's reason and fix beside the port, with Try Again", async () => {
    onBuildBox();
    const refused = forward({ localPort: 0, moved: null, state: { kind: "failed" }, problem: { code: "refused", message: "build-box refused the forward: AllowTcpForwarding is off there.", fix: "Set AllowTcpForwarding yes." } });
    answer("remote_ports", (): RemotePorts => ({ engine: BUILD_BOX, forwards: [refused], apps: [] }));
    const forwardCall = answer("remote_port_forward", () => [refused]);
    const user = show(<RemoteEndpoints container={web} />);
    const reason = await screen.findByText("build-box refused the forward: AllowTcpForwarding is off there.", {}, { timeout: 10_000 });
    expect(reason.closest("li")?.textContent).toContain("Set AllowTcpForwarding yes.");
    await user.click(screen.getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect(forwardCall).toHaveBeenCalledWith(expect.objectContaining({ container: WEB, port: 80 })));
  }, 20_000);

  it("opens a forwarded port at localhost and stops it", async () => {
    onBuildBox();
    answer("remote_ports", (): RemotePorts => ({ engine: BUILD_BOX, forwards: [forward()], apps: [] }));
    const stop = answer("remote_port_unforward", (): RemotePorts => ({ engine: BUILD_BOX, forwards: [], apps: [] }));
    const user = show(<RemoteEndpoints container={web} />);
    expect(await screen.findByRole("button", { name: /^localhost:8081\s*to\s*build-box\.lan:8080/ }, { timeout: 10_000 })).toBeTruthy();
    expect(screen.getByText("localhost:8081, since 8080 is taken here")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Stop forwarding build-box.lan:8080 to localhost:8081" }));
    await waitFor(() => expect(stop).toHaveBeenCalledWith(expect.objectContaining({ id: `${WEB.slice(0, 12)}:80` })));
    expect(await screen.findByRole("button", { name: "Forward to This Computer" })).toBeTruthy();
  }, 20_000);
});

describe("Forward This App's Ports", () => {
  const containers = [
    { id: WEB, name: "shop-web-1", service: "web", running: true, ports: [{ hostIp: "0.0.0.0", hostPort: 8080, containerPort: 80, protocol: "tcp" }] },
    { id: API, name: "shop-api-1", service: "api", running: true, ports: [{ hostIp: "0.0.0.0", hostPort: 3000, containerPort: 3000, protocol: "tcp" }] },
  ];

  it("turns on for the app, and its ports open at localhost here", async () => {
    onBuildBox();
    answer("remote_ports", (): RemotePorts => ({ engine: BUILD_BOX, forwards: [], apps: [] }));
    const on = answer("remote_app_forward", (): RemotePorts => ({
      engine: BUILD_BOX,
      forwards: [forward({ byApp: true }), forward({ id: `${API.slice(0, 12)}:3000`, containerId: API.slice(0, 12), container: "shop-api-1", containerPort: 3000, hostPort: 3000, localPort: 3000, moved: null, byApp: true })],
      apps: ["shop"],
    }));
    const user = show(<AppForward app="shop" containers={containers} />);
    const toggle = await screen.findByRole("switch", { name: "Forward This App's Ports" }, { timeout: 10_000 });
    expect((toggle as HTMLInputElement).checked).toBe(false);
    expect(screen.getByText(/Its ports open on build-box/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Forward build-box.lan:8080 to this computer" })).toBeTruthy();

    await user.click(toggle);
    await waitFor(() => expect(on).toHaveBeenCalledWith(expect.objectContaining({ name: "shop", on: true })));
    await waitFor(() => expect((screen.getByRole("switch", { name: "Forward This App's Ports" }) as HTMLInputElement).checked).toBe(true));
    expect(screen.getByText(/2 of its ports open at localhost here/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /^localhost:3000\s*to\s*build-box\.lan:3000/ })).toBeTruthy();
  }, 20_000);
});
