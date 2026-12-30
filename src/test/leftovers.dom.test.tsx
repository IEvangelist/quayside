// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { TooltipLayer } from "../components/Tooltips";
import type { Container, Network, Volume, VolumeUser } from "../lib/api";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { NetworksPage, VolumesPage } from "../pages/Resources";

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

const container = (name: string, state: Container["state"], networks: string[], composeProject: string | null = null): Container => ({
  id: `${name}-id`,
  name,
  image: "alpine:3.21",
  command: null,
  state,
  health: null,
  status: state === "running" ? "Up 2 hours" : "Exited (0) 2 hours ago",
  createdAt: 1_797_400_000,
  ports: [],
  composeProject,
  composeService: composeProject ? "web" : null,
  networks,
});

const network = (name: string, extra: Partial<Network> = {}): Network => ({ id: `${name}-id`, name, driver: "bridge", internal: false, ipv6: false, builtin: false, createdAt: 1_797_400_000, ...extra });
const volume = (name: string, extra: Partial<Volume> = {}): Volume => ({ name, driver: "local", mountpoint: `/var/lib/docker/volumes/${name}/_data`, createdAt: 1_797_400_000, ...extra });

const CONTAINERS = [container("shop-web-1", "running", ["shop_default"], "shop"), container("blog-web-1", "exited", ["blog_default"], "blog"), container("registry", "running", ["bridge"])];

function Providers({ route, children }: { route: string; children: ReactNode }) {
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

function show(route: string, page: ReactNode) {
  answer("containers_list", () => CONTAINERS);
  render(
    <Providers route={route}>
      <Connected>{page}</Connected>
    </Providers>,
  );
  return userEvent.setup({ delay: null });
}

const row = (name: string | RegExp) => screen.getAllByRole("row").find((r) => within(r).queryByRole("link", { name }))!;

describe("Networks say where they came from", () => {
  const NETWORKS = [
    network("bridge", { builtin: true }),
    network("shop_default", { app: "shop" }),
    network("blog_default", { app: "blog" }),
    network("quayside-containerize-live-wslc-11948_default", { app: "quayside-containerize-live-wslc-11948" }),
    network("k3d-quayside", { cluster: true }),
  ];

  it("shows each network's app, and says when the app has no containers", async () => {
    answer("networks_list", () => NETWORKS);
    const user = show("/networks?view=list", <NetworksPage />);
    await screen.findByRole("link", { name: "View details for shop_default" }, { timeout: 10_000 });

    const shop = row("View details for shop_default");
    expect(shop.textContent).toContain("Network of the app shop");
    expect(shop.textContent).not.toContain("Its app has no containers");
    // One link in the row: a second under the name would crowd its target. The menu opens the app.
    expect(within(shop).getAllByRole("link").map((l) => l.getAttribute("aria-label"))).toEqual(["View details for shop_default"]);
    // A stopped container still counts: its app has containers.
    expect(row("View details for blog_default").textContent).not.toContain("Its app has no containers");

    const left = row("View details for quayside-containerize-live-wslc-11948_default");
    expect(left.textContent).toContain("Network of the app quayside-containerize-live-wslc-11948 · Its app has no containers");

    expect(row("View details for k3d-quayside").textContent).toContain("Part of Quayside's Kubernetes cluster");
    expect(row("View details for bridge").textContent).toContain("Built-in");

    await user.click(screen.getByRole("button", { name: "More actions for shop_default" }));
    expect(await screen.findByRole("menuitem", { name: "Open App" })).toBeTruthy();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "More actions for k3d-quayside" }));
    expect(await screen.findByRole("menuitem", { name: "Open Kubernetes" })).toBeTruthy();
  }, 30_000);

  it("lists what Remove Unused takes, and why a stopped app's network and the cluster's stay", async () => {
    answer("networks_list", () => NETWORKS);
    const prune = answer("prune", () => ({ removed: ["quayside-containerize-live-wslc-11948_default"], failed: [], kept: [] }));
    const user = show("/networks?view=list", <NetworksPage />);
    await screen.findByRole("link", { name: "View details for shop_default" }, { timeout: 10_000 });
    await user.click(screen.getByRole("button", { name: "Remove Unused" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 1 unused network?" });
    expect(dialog.textContent).toContain("No container is on the network, running or stopped.");
    expect(within(await within(dialog).findByRole("list")).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "quayside-containerize-live-wslc-11948_default",
      "blog_defaultIn use by blog-web-1, so it stays",
      "k3d-quaysidePart of Quayside's Kubernetes cluster, so it stays",
      "shop_defaultIn use by shop-web-1, so it stays",
    ]);
    await user.click(within(dialog).getByRole("button", { name: "Remove 1 Network" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "networks", ids: ["quayside-containerize-live-wslc-11948_default"] })));
  }, 30_000);

  it("can't Remove Unused when every custom network has a container or is the cluster's, and says why where the keyboard reaches it", async () => {
    answer("networks_list", () => NETWORKS.filter((n) => !n.name.startsWith("quayside-")));
    const prune = answer("prune", () => "Removed 0 networks.");
    const user = show(
      "/networks?view=list",
      <>
        <NetworksPage />
        <TooltipLayer />
      </>,
    );
    await screen.findByRole("link", { name: "View details for shop_default" }, { timeout: 10_000 });
    const button = screen.getByRole("button", { name: "Remove Unused" });
    // Not natively disabled, which would take it out of the tab order with no way to say why.
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    act(() => button.focus());
    expect(screen.getByRole("tooltip").textContent).toBe("No unused networks");
    await user.click(button);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(prune).not.toHaveBeenCalled();
  }, 30_000);

  it("warns before the cluster's network is removed by hand", async () => {
    answer("networks_list", () => NETWORKS);
    const user = show("/networks?view=list", <NetworksPage />);
    await screen.findByRole("link", { name: "View details for k3d-quayside" }, { timeout: 10_000 });
    await user.click(screen.getByRole("button", { name: "More actions for k3d-quayside" }));
    await user.click(await screen.findByRole("menuitem", { name: /Remove/ }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove network k3d-quayside?" });
    expect(dialog.textContent).toContain("Quayside's Kubernetes cluster uses this network. Without it, the cluster can't start.");
  }, 30_000);
});

describe("Volumes say where they came from", () => {
  const made = "3f9a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8";
  const left = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";
  const VOLUMES = [volume("shop_pgdata", { app: "shop" }), volume("todo_db-data", { app: "todo" }), volume("k3d-quayside-server-0-data", { cluster: true }), volume(made), volume(left), volume("notes")];
  const USERS: Record<string, VolumeUser[]> = {
    [made]: [{ id: "registry-id", name: "registry", running: true, destination: "/var/lib/registry", readOnly: false }],
    shop_pgdata: [{ id: "shop-db-1-id", name: "shop-db-1", running: true, destination: "/var/lib/postgresql/data", readOnly: false }],
  };

  it("shortens an anonymous volume's name, names the container that made it, and asks who uses each volume once", async () => {
    answer("volumes_list", () => VOLUMES);
    const usedBy = answer("volumes_used_by", () => USERS);
    const user = show("/volumes", <VolumesPage />);
    await screen.findByRole("link", { name: "View details for 3f9a1b2c3d4e" }, { timeout: 10_000 });

    const anonymous = row("View details for 3f9a1b2c3d4e");
    expect(within(anonymous).getByText("3f9a1b2c3d4e").getAttribute("title")).toBe(made);
    expect(anonymous.textContent).toContain("Anonymous, made by registry");
    expect(row("View details for c0ffee00c0ff").textContent).toContain("Anonymous");
    expect(row("View details for todo_db-data").textContent).toContain("Volume of the app todo · Its app has no containers");
    expect(row("View details for shop_pgdata").textContent).not.toContain("Its app has no containers");
    expect(row("View details for k3d-quayside-server-0-data").textContent).toContain("Part of Quayside's Kubernetes cluster");
    expect(row("View details for notes").textContent).not.toMatch(/Anonymous|app/);
    expect(usedBy).toHaveBeenCalledTimes(1);

    await user.click(within(anonymous).getByRole("button", { name: /^More actions for / }));
    expect(await screen.findByRole("menuitem", { name: "Open Container" })).toBeTruthy();
  }, 30_000);

  it("Remove Unused lists the anonymous volumes nothing uses, and why every other volume stays", async () => {
    answer("volumes_list", () => VOLUMES);
    answer("volumes_used_by", () => USERS);
    const prune = answer("prune", () => ({ removed: [left], failed: [], kept: [] }));
    const user = show("/volumes", <VolumesPage />);
    await screen.findByRole("link", { name: "View details for c0ffee00c0ff" }, { timeout: 10_000 });
    const button = screen.getByRole("button", { name: "Remove Unused" });
    await waitFor(() => expect(button.hasAttribute("disabled") || button.getAttribute("aria-disabled") === "true").toBe(false));
    await user.click(button);
    const dialog = await screen.findByRole("alertdialog", { name: "Delete 1 unused volume?" });
    expect(dialog.textContent).toContain("No container uses the anonymous volume. It's deleted with its data, which can't be undone.");
    expect(within(await within(dialog).findByRole("list")).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      `c0ffee00c0ff${left}`,
      `3f9a1b2c3d4e${made}In use by registry, so it stays`,
      "k3d-quayside-server-0-dataPart of Quayside's Kubernetes cluster, so it stays",
      "notesNamed, so it stays",
      "shop_pgdataIn use by shop-db-1, so it stays",
      "todo_db-dataNamed, so it stays",
    ]);
    await user.click(within(dialog).getByRole("button", { name: "Delete 1 Volume" }));
    await waitFor(() => expect(prune).toHaveBeenCalledWith(expect.objectContaining({ target: "volumes", ids: [left] })));
  }, 30_000);

  it("doesn't ask who uses each volume when none is anonymous", async () => {
    answer("volumes_list", () => VOLUMES.filter((v) => !/^[0-9a-f]{64}$/.test(v.name)));
    const usedBy = answer("volumes_used_by", () => USERS);
    show("/volumes", <VolumesPage />);
    await screen.findByRole("link", { name: "View details for todo_db-data" }, { timeout: 10_000 });
    expect(usedBy).not.toHaveBeenCalled();
    const button = screen.getByRole("button", { name: "Remove Unused" });
    expect(button.hasAttribute("disabled") || button.getAttribute("aria-disabled") === "true").toBe(true);
  }, 30_000);
});

describe("The Networks page opens where its names stay readable", () => {
  const SHOP = [network("bridge", { builtin: true }), network("shop_default", { app: "shop" }), network("blog_default", { app: "blog" })];
  const width = (px: number) => Object.defineProperty(window, "innerWidth", { configurable: true, value: px });
  afterEach(() => {
    width(1024);
    delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
  });

  it("opens on the list in a window under 1,100px wide, and shows the map once it's chosen", async () => {
    answer("networks_list", () => SHOP);
    width(960);
    const user = show("/networks", <NetworksPage />);
    expect(await screen.findByRole("grid", { name: "Networks" }, { timeout: 10_000 })).toBeTruthy();
    expect(screen.queryByRole("toolbar", { name: "Network map view" })).toBeNull();
    await user.click(screen.getByRole("radio", { name: "Map" }));
    expect(await screen.findByRole("toolbar", { name: "Network map view" })).toBeTruthy();
    expect(screen.queryByRole("grid", { name: "Networks" })).toBeNull();
  }, 30_000);

  it("opens on the map from 1,100px wide, and never fits it smaller than 85%", async () => {
    answer("networks_list", () => SHOP);
    width(1600);
    // A short frame: fitting the whole map would take it far below 85%.
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 140 });
    show("/networks", <NetworksPage />);
    expect(await screen.findByRole("button", { name: "Zoom 85%. Reset to actual size" }, { timeout: 10_000 })).toBeTruthy();
  }, 30_000);
});
