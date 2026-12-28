// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { engines, netDefs, networks } from "../../demo/fixtures/world";
import type { EngineKind } from "../lib/api";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { NetworkSpec } from "../lib/networkCreate";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { NetworksPage } from "../pages/Resources";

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
// Creating a network adds it to the demo world's lists; each test starts from the world as it was.
const listed = networks.length;
const defined = netDefs().length;
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  networks.splice(listed);
  netDefs().splice(defined);
});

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

function Providers({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/networks?create=1"]}>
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

async function openDialog() {
  render(
    <Providers>
      <Connected>
        <NetworksPage />
      </Connected>
    </Providers>,
  );
  const dialog = await screen.findByRole("dialog", { name: "Create a Network" }, { timeout: 10_000 });
  const user = userEvent.setup({ delay: null });
  const field = (name: string) => within(dialog).getByRole("textbox", { name }) as HTMLInputElement;
  // The dialog reads what's in use when it opens; Suggest and the overlap checks use it.
  await within(dialog).findByRole("button", { name: /^In use here/ });
  return { dialog, user, field };
}

describe("Create a Network", () => {
  it("suggests a free subnet, says what it stayed clear of, and creates the network with every option set", async () => {
    const created = answer("network_create", original.network_create);
    const suggest = answer("network_suggest_subnet", original.network_suggest_subnet);
    const { dialog, user, field } = await openDialog();
    await user.type(field("Name"), "payments");
    await user.click(within(dialog).getByRole("button", { name: "Suggest a Free Subnet" }));
    expect(suggest).toHaveBeenCalledWith(expect.objectContaining({ engine: "wslc", family: "ipv4", prefix: null }));
    // 172.20 and 172.21 are the shop app's networks, so the first free /24 is 172.22.0.0.
    await waitFor(() => expect(field("Subnet").value).toBe("172.22.0.0/24"));
    expect(within(dialog).getByRole("status").textContent).toBe("Nothing here uses 172.22.0.0/24: checked 3 networks and 3 routes, in under a millisecond.");
    await user.type(field("Gateway"), "172.22.0.1");
    await user.type(field("IP range"), "172.22.0.128/25");
    await user.click(within(dialog).getByRole("checkbox", { name: /Internal only/ }));
    await user.click(within(dialog).getByRole("button", { name: "Add Label" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Label name" }), "com.example.team");
    await user.type(within(dialog).getByRole("textbox", { name: "Label value" }), "payments");
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    await waitFor(() => expect(created).toHaveBeenCalledTimes(1));
    expect(created.mock.calls[0][0]).toEqual({
      engine: "wslc",
      spec: {
        name: "payments",
        driver: "bridge",
        subnet: "172.22.0.0/24",
        gateway: "172.22.0.1",
        ipRange: "172.22.0.128/25",
        ipv6: false,
        ipv6Subnet: null,
        dns: [],
        internal: true,
        attachable: false,
        labels: [{ key: "com.example.team", value: "payments" }],
        parent: null,
      } satisfies NetworkSpec,
    });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Create a Network" })).toBeNull());
  }, 30_000);

  it("keeps the size you typed when it suggests", async () => {
    const suggest = answer("network_suggest_subnet", original.network_suggest_subnet);
    const { dialog, user, field } = await openDialog();
    await user.type(field("Subnet"), "10.9.0.0/20");
    await user.click(within(dialog).getByRole("button", { name: "Suggest a Free Subnet" }));
    expect(suggest).toHaveBeenCalledWith(expect.objectContaining({ family: "ipv4", prefix: 20 }));
    await waitFor(() => expect(field("Subnet").value).toBe("172.22.0.0/20"));
  }, 30_000);

  it("checks fields as you type, offers one-press fixes, and creates nothing while a field is wrong", async () => {
    const created = answer("network_create", original.network_create);
    const { dialog, user, field } = await openDialog();
    await user.type(field("Name"), "bridge");
    expect(within(dialog).getByText("There's already a network named bridge.")).toBeTruthy();
    await user.clear(field("Name"));
    await user.type(field("Name"), "billing");
    await user.type(field("Subnet"), "10.231.9.5/24");
    expect(within(dialog).getByText("A subnet starts at its first address: use 10.231.9.0/24.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Use 10.231.9.0/24" }));
    expect(field("Subnet").value).toBe("10.231.9.0/24");
    expect(within(dialog).queryByText(/starts at its first address/)).toBeNull();
    await user.type(field("Gateway"), "10.231.9.0");
    expect(within(dialog).getByText("10.231.9.0 is the subnet's own address. Use one after it, like 10.231.9.1.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Use 10.231.9.1" }));
    expect(field("Gateway").value).toBe("10.231.9.1");
    await user.type(field("IP range"), "10.232.0.0/25");
    expect(within(dialog).getByText("The IP range has to be inside 10.231.9.0/24.")).toBeTruthy();
    await user.clear(field("Subnet"));
    await user.type(field("Subnet"), "172.21.4.0/24");
    expect(within(dialog).getByText("shop_backend already uses 172.21.0.0/16. Choose another subnet, or use Suggest.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    expect(created).not.toHaveBeenCalled();
    // Create took you to the first field that's wrong.
    expect(document.activeElement).toBe(field("Subnet"));
    expect(field("Subnet").getAttribute("aria-invalid")).toBe("true");
  }, 30_000);

  it("warns about a subnet a route uses, and creates it anyway when asked", async () => {
    const created = answer("network_create", original.network_create);
    const { dialog, user, field } = await openDialog();
    await user.type(field("Name"), "lan-test");
    await user.type(field("Subnet"), "192.168.1.0/24");
    expect(within(dialog).getByText("Overlaps 192.168.1.0/24, a route through Wi-Fi. Containers on this network can't reach addresses in it.")).toBeTruthy();
    await user.clear(field("Subnet"));
    await user.type(field("Subnet"), "8.8.8.0/24");
    expect(within(dialog).getByText("8.8.8.0/24 isn't a private range, so containers on this network can't reach the internet addresses in it.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    await waitFor(() => expect(created).toHaveBeenCalledWith(expect.objectContaining({ spec: expect.objectContaining({ name: "lan-test", subnet: "8.8.8.0/24" }) })));
  }, 30_000);

  it("says what WSL Containers can't do: other drivers, DNS servers, Attachable, and IPv4 beside IPv6", async () => {
    const { dialog, user, field } = await openDialog();
    for (const driver of ["Macvlan", "IPvlan", "Overlay"]) expect(within(dialog).getByRole("radio", { name: driver }).hasAttribute("disabled")).toBe(true);
    expect(within(dialog).getByText("Macvlan, IPvlan and Overlay: WSL Containers makes bridge networks only.")).toBeTruthy();
    expect(field("DNS servers").disabled).toBe(true);
    expect(within(dialog).getByText("WSL Containers sets DNS servers for each container rather than each network.")).toBeTruthy();
    expect((within(dialog).getByRole("checkbox", { name: /Attachable/ }) as HTMLInputElement).disabled).toBe(true);
    await user.click(within(dialog).getByRole("checkbox", { name: /^IPv6/ }));
    expect(field("Subnet").disabled && field("Gateway").disabled && field("IP range").disabled).toBe(true);
    expect(within(dialog).getByText("WSL Containers takes one subnet per network, so with IPv6 on, it picks the IPv4 subnet itself.")).toBeTruthy();
    await user.type(field("Name"), "v6");
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    expect(within(dialog).getByText("WSL Containers needs an IPv6 subnet for an IPv6 network. Enter one, or use Suggest.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Suggest" }));
    await waitFor(() => expect(field("IPv6 subnet").value).toBe("fd3c:9a1e:7f04::/64"));
  }, 30_000);

  it("takes DNS servers on Podman, up to three", async () => {
    activeEngine("podman");
    const created = answer("network_create", original.network_create);
    const { dialog, user, field } = await openDialog();
    expect(field("DNS servers").disabled).toBe(false);
    await user.type(field("Name"), "resolvers");
    await user.type(field("DNS servers"), "1.1.1.1, 9.9.9.9 8.8.8.8, 1.0.0.1");
    expect(within(dialog).getByText("Containers use at most 3 DNS servers.")).toBeTruthy();
    await user.clear(field("DNS servers"));
    await user.type(field("DNS servers"), "1.1.1.1, 2606:4700:4700::1111");
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    await waitFor(() => expect(created).toHaveBeenCalledWith(expect.objectContaining({ engine: "podman", spec: expect.objectContaining({ dns: ["1.1.1.1", "2606:4700:4700::1111"] }) })));
  }, 30_000);

  it("shows the engine's refusal in the dialog and keeps what you entered", async () => {
    answer("network_create", () => {
      throw { code: "command", message: "Another network already uses addresses in 172.22.0.0/24. Suggest a Free Subnet finds one nothing uses.", detail: "Pool overlaps with other one on this address space" };
    });
    const { dialog, user, field } = await openDialog();
    await user.type(field("Name"), "payments");
    await user.type(field("Subnet"), "172.22.0.0/24");
    await user.click(within(dialog).getByRole("button", { name: "Create Network" }));
    const banner = await within(dialog).findByRole("alert");
    expect(banner.textContent).toContain("The network wasn't created");
    expect(banner.textContent).toContain("Another network already uses addresses in 172.22.0.0/24.");
    expect(field("Name").value).toBe("payments");
  }, 30_000);
});
