// @vitest-environment jsdom
/**
 * The Engines page over the demo's world: WSL Containers in use, Docker Engine running and Podman
 * stopped. A tile per engine says what each runs; only running engines are glanced at; Move Here,
 * from its button or by dragging, opens Move with the app ticked; and a search names the engines
 * that have an image and the ones it didn't search.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

beforeAll(async () => {
  document.documentElement.dataset.platform = "windows";
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  window.history.replaceState(null, "", "/");
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  await import("../pages/Engines");
}, 60_000);

afterEach(cleanup);
afterAll(() => vi.unstubAllGlobals());

let path = "";
function Where() {
  const location = useLocation();
  path = `${location.pathname}${location.search}`;
  return null;
}

async function providers(children: ReactNode, at: string, seed?: (client: QueryClient) => void) {
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  seed?.(client);
  return (
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <Where />
                  {children}
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

const sent = (cmd: string) => (window.__quaysideIpc ?? []).filter((c) => c.cmd === cmd);

async function page(at = "/engines") {
  const { EnginesPage } = await import("../pages/Engines");
  return render(await providers(<EnginesPage />, at));
}

const tile = (name: string) => screen.getByRole("heading", { name, level: 2 }).closest("li") as HTMLElement;

describe("every engine at once", () => {
  it("shows a tile per engine and glances only at the running ones", async () => {
    await page();
    await screen.findByText("storefront-worker-1 stopped with exit code 137", {}, { timeout: 10_000 });

    const wslc = tile("WSL Containers");
    expect(within(wslc).getByText("In use")).toBeTruthy();
    expect(within(wslc).getByText(/This computer · 3\.1\.0/)).toBeTruthy();

    const docker = tile("Docker Engine");
    expect(within(docker).getByText("5 of 7 running")).toBeTruthy();
    expect(within(docker).getByRole("button", { name: "Use Docker Engine" })).toBeTruthy();
    // Its disk is measured in the background, so the first glance says so.
    expect(within(docker).getByText("Measuring…")).toBeTruthy();
    expect(within(docker).getByText(/^App · 4 of 5 running$/)).toBeTruthy();

    const podman = tile("Podman");
    expect(within(podman).getByText(/The podman-machine-default machine is stopped/)).toBeTruthy();
    expect(within(podman).getByRole("button", { name: "Start" })).toBeTruthy();

    const glanced = sent("overview_glance").map((c) => c.args.engine);
    expect(new Set(glanced)).toEqual(new Set(["wslc", "docker"]));
    expect(sent("engine_prepare"), "nothing starts an engine").toHaveLength(0);
    expect(screen.getByText(/Quayside reads each running engine every 10 seconds while this page is open, and starts none/)).toBeTruthy();
  }, 30_000);

  it("moves an app here with Move Here, opening Move with it ticked", async () => {
    await page();
    const user = userEvent.setup({ delay: null });
    const docker = await waitFor(() => {
      const t = tile("Docker Engine");
      within(t).getByRole("button", { name: "Move Here: storefront" });
      return t;
    }, { timeout: 10_000 });
    expect(within(tile("WSL Containers")).queryByRole("button", { name: /^Move Here/ }), "the engine in use moves nothing to itself").toBeNull();
    await user.click(within(docker).getByRole("button", { name: "Move Here: storefront" }));
    expect(path).toBe("/move?from=docker&to=wslc&app=storefront");
  }, 30_000);

  it("ticks what Move Here asked for once Move has read the engine again, not from an older plan", async () => {
    const { MovePage } = await import("../pages/Move");
    const { useEngine } = await import("../lib/engine");
    const { api } = await import("../lib/api");
    const fresh = await api.movePlan("docker");
    // A plan kept from an earlier visit to Move, from before storefront was on Docker Engine.
    const older = { ...fresh, apps: fresh.apps.filter((a) => a.name !== "storefront") };
    function WhenReady() {
      return useEngine().phase === "ready" ? <MovePage /> : null;
    }
    render(await providers(<WhenReady />, "/move?from=docker&to=wslc&app=storefront", (client) => client.setQueryData(["move-plan", "docker"], older)));
    const apps = () => screen.getByRole("region", { name: "Apps" });
    await waitFor(() => expect(within(apps()).getByRole("checkbox", { name: /storefront/ })).toHaveProperty("checked", true), { timeout: 10_000 });
    expect(within(screen.getByRole("region", { name: "Containers" })).getByRole("checkbox", { name: /aspire-dashboard/ })).toHaveProperty("checked", false);
  }, 30_000);

  it("moves a container here by dragging it onto the engine in use", async () => {
    await page();
    const docker = await waitFor(() => {
      const t = tile("Docker Engine");
      within(t).getByRole("button", { name: "Move Here: aspire-dashboard" });
      return t;
    }, { timeout: 10_000 });
    const wslc = tile("WSL Containers");
    const row = within(docker).getByText("aspire-dashboard").closest("li")!;
    const grip = row.querySelector<HTMLElement>(".engine-cargo-grip")!;
    // jsdom has no layout, so the tile under the pointer is the engine in use.
    const elementFromPoint = vi.fn(() => wslc);
    document.elementFromPoint = elementFromPoint;
    fireEvent.pointerDown(grip, { button: 0, clientX: 10, clientY: 10 });
    act(() => void window.dispatchEvent(new PointerEvent("pointermove", { clientX: 200, clientY: 40 })));
    expect(wslc.dataset.over).toBe("true");
    expect(within(wslc).getByText("Drop to move aspire-dashboard to WSL Containers")).toBeTruthy();
    act(() => void window.dispatchEvent(new PointerEvent("pointerup", { clientX: 200, clientY: 40 })));
    expect(path).toBe("/move?from=docker&to=wslc&container=aspire-dashboard");
  }, 30_000);

  it("leaves a drag alone when Esc cancels it", async () => {
    await page();
    const docker = await waitFor(() => {
      const t = tile("Docker Engine");
      within(t).getByRole("button", { name: "Move Here: storefront" });
      return t;
    }, { timeout: 10_000 });
    const wslc = tile("WSL Containers");
    document.elementFromPoint = vi.fn(() => wslc);
    const grip = within(docker).getByText("storefront").closest("li")!.querySelector<HTMLElement>(".engine-cargo-grip")!;
    fireEvent.pointerDown(grip, { button: 0, clientX: 10, clientY: 10 });
    act(() => void window.dispatchEvent(new PointerEvent("pointermove", { clientX: 200, clientY: 40 })));
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    act(() => void window.dispatchEvent(new PointerEvent("pointerup", { clientX: 200, clientY: 40 })));
    expect(path).toBe("/engines");
    expect(wslc.dataset.over).toBeUndefined();
  }, 30_000);

  it("finds an image on every engine and says which engines it didn't search", async () => {
    await page("/engines?q=postgres");
    const images = await screen.findByRole("region", { name: "Images" }, { timeout: 10_000 });
    await within(images).findByText("postgres:17-alpine is on WSL Containers and Docker Engine", {}, { timeout: 10_000 });
    const containers = screen.getByRole("region", { name: "Containers" });
    expect(within(containers).getByText("shop-db-1")).toBeTruthy();
    expect(within(containers).getByText("storefront-db-1")).toBeTruthy();
    const skipped = screen.getByRole("region", { name: "Not searched" });
    expect(within(skipped).getByText(/The podman-machine-default machine is stopped\. Quayside doesn't start an engine to search it\./)).toBeTruthy();
    expect(new Set(sent("overview_images").map((c) => c.args.engine))).toEqual(new Set(["wslc", "docker"]));
  }, 30_000);

  it("says nothing matched, with a way back", async () => {
    await page("/engines?q=no-such-thing");
    const user = userEvent.setup({ delay: null });
    await screen.findByText(/No containers or images match/, {}, { timeout: 10_000 });
    await user.click(screen.getByRole("button", { name: "Clear Search" }));
    expect(path).toBe("/engines");
    expect(await screen.findByRole("heading", { name: "Docker Engine", level: 2 })).toBeTruthy();
  }, 30_000);
});
