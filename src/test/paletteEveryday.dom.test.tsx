// @vitest-environment jsdom
// The command palette for everyday work (docs/specs/retro-0.12.md, retro-everyday: C3): its order
// with nothing typed, keywords, new commands for containers, images and cleanups, recent commands,
// and the cleanups' confirmations on Storage and Networks.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { containerId, networks } from "../../demo/fixtures/world";
import { ActivityProvider, toastQueue } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { readRecent, RECENT_KEY } from "../lib/palette";
import { PreferencesProvider } from "../lib/preferences";
import { useContainers, useImages } from "../lib/queries";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";
import { NetworksPage } from "../pages/Resources";
import { StoragePage } from "../pages/Storage";

const { PaletteBody } = await import("../components/PaletteBody");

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
  installMocks();
});

const original = { ...handlers };
beforeEach(() => localStorage.removeItem(RECENT_KEY));
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  for (const toast of toastQueue.visibleToasts) toastQueue.close(toast.key);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

const SLOW = { timeout: 10_000 };

function Where() {
  const at = useLocation();
  return <output data-testid="where">{at.pathname + at.search}</output>;
}

/** The lists the sidebar keeps, which the palette reads as they are. */
function Lists({ children }: { children: ReactNode }) {
  const containers = useContainers();
  const images = useImages();
  return containers.data && images.data ? <>{children}</> : null;
}

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <Lists>{children}</Lists> : null;
}

function show(children: ReactNode, at = "/containers") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[at]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Ready>
                      <Routes>
                        <Route path="*" element={children} />
                      </Routes>
                      <Where />
                    </Ready>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  return { user: userEvent.setup({ delay: null }), view };
}

const palette = () => show(<PaletteBody close={() => {}} />);
const sections = () => [...document.querySelectorAll(".palette-section-title")].map((h) => h.textContent);
const items = () => screen.getAllByRole("menuitem").map((i) => i.querySelector(".menu-item-label")?.textContent);
const within_ = (title: string) => {
  const header = [...document.querySelectorAll(".palette-section-title")].find((h) => h.textContent === title);
  return header ? [...header.closest("[role=group], section")!.querySelectorAll("[role=menuitem] .menu-item-label")].map((l) => l.textContent) : [];
};
const where = () => screen.getByTestId("where").textContent;

describe("the command palette with nothing typed", () => {
  it("lists recent commands, then containers, images and apps, then commands, and no Labs switches or templates", async () => {
    localStorage.setItem(RECENT_KEY, JSON.stringify(["go-images", "gone-for-good"]));
    palette();
    await screen.findByRole("menuitem", { name: /Go to Containers/ }, SLOW);
    expect(sections().slice(0, 6)).toEqual(["Recent", "Containers", "Images", "Apps", "Actions", "Go to"]);
    expect(within_("Recent")).toEqual(["Go to Images"]);
    const containers = within_("Containers");
    expect(containers.length).toBeGreaterThan(0);
    expect(containers.length).toBeLessThanOrEqual(8);
    expect(containers.every((label) => label?.startsWith("Open "))).toBe(true);
    // Running ones first: the stopped scratchpad comes after them.
    expect(containers.indexOf("Open shop-api-1")).toBeLessThan(containers.includes("Open scratchpad") ? containers.indexOf("Open scratchpad") : Infinity);
    const images = within_("Images");
    expect(images).toHaveLength(6);
    expect(images.every((label) => /^Run .+…$/.test(label ?? ""))).toBe(true);
    expect(within_("Apps")).toContain("Open shop");
    expect(items().some((label) => label?.startsWith("Turn On") || label?.startsWith("Launch "))).toBe(false);
  }, 30_000);
});

describe("typing in the command palette", () => {
  it("finds the cleanups by what people call them, and opens Storage's confirmation", async () => {
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "prune");
    await waitFor(() => expect(items()).toEqual(expect.arrayContaining(["Remove Stopped Containers…", "Remove Unused Images…", "Remove Unused Volumes…", "Remove Unused Networks…"])));
    await user.click(screen.getByRole("menuitem", { name: "Remove Unused Images…" }));
    expect(where()).toBe("/storage?cleanup=images");
  }, 30_000);

  it("offers a container's logs, restart and removal, and restarts it as its row would", async () => {
    const restart = answer("container_action", () => null);
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "shop-api-1");
    await waitFor(() => expect(items()).toEqual(expect.arrayContaining(["Open shop-api-1", "View Logs of shop-api-1", "Restart shop-api-1", "Remove shop-api-1…"])));
    await user.click(screen.getByRole("menuitem", { name: "Restart shop-api-1" }));
    await waitFor(() => expect(restart).toHaveBeenCalled());
    expect(restart.mock.calls[0][0]).toMatchObject({ id: containerId("shop-api-1"), action: "restart" });
  }, 30_000);

  it("opens a container's logs", async () => {
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "logs of shop-db");
    await user.click(await screen.findByRole("menuitem", { name: "View Logs of shop-db-1" }));
    expect(where()).toBe(`/containers/${containerId("shop-db-1")}?tab=logs`);
  }, 30_000);

  it("removes a container after the same confirmation as its row menu, and offers no Restart for a stopped one", async () => {
    const remove = answer("object_remove", () => null);
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "scratchpad");
    await waitFor(() => expect(items()).toContain("Remove scratchpad…"));
    expect(items()).not.toContain("Restart scratchpad");
    await user.click(screen.getByRole("menuitem", { name: "Remove scratchpad…" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Remove scratchpad?" }, SLOW);
    await user.click(within(confirm).getByRole("button", { name: "Remove Container" }));
    await waitFor(() => expect(remove).toHaveBeenCalled());
    expect(remove.mock.calls[0][0]).toMatchObject({ object: "container", id: containerId("scratchpad"), force: false });
  }, 30_000);

  it("runs an image straight from its name, and finds containers by the image they run", async () => {
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "nginx");
    await waitFor(() => expect(items()).toEqual(expect.arrayContaining(["Run nginx:1.29-alpine…", "Open shop-web-1"])));
    await user.click(screen.getByRole("menuitem", { name: /^Run nginx:1\.29-alpine…/ }));
    const run = (await screen.findByRole("button", { name: "Run Container" }, SLOW)).closest("[role=dialog]") as HTMLElement;
    expect(within(run).getByText("nginx:1.29-alpine")).toBeTruthy();
  }, 30_000);

  it("shows Labs switches and templates once the query matches them", async () => {
    const { user } = palette();
    const search = await screen.findByRole("searchbox", undefined, SLOW);
    await user.type(search, "labs");
    await waitFor(() => expect(items()[0]).toBe("Open Labs"));
    expect(items().filter((label) => label?.startsWith("Turn On")).length).toBeGreaterThan(0);
    await user.clear(search);
    await user.type(search, "templates");
    await waitFor(() => expect(items()).toContain("Go to Templates"));
    expect(items().filter((label) => label?.startsWith("Launch ")).length).toBeGreaterThan(0);
  }, 30_000);

  it("runs a container from the palette's Run a Container…", async () => {
    const { user } = palette();
    await user.type(await screen.findByRole("searchbox", undefined, SLOW), "docker run");
    await user.click(await screen.findByRole("menuitem", { name: "Run a Container…" }));
    expect(await screen.findByRole("listbox", { name: "On WSL Containers" }, SLOW)).toBeTruthy();
  }, 30_000);
});

describe("recent commands", () => {
  it("puts what ran from the palette first the next time it opens", async () => {
    const first = palette();
    await first.user.type(await screen.findByRole("searchbox", undefined, SLOW), "go to images");
    await first.user.click(await screen.findByRole("menuitem", { name: /^Go to Images/ }));
    expect(readRecent()[0]).toBe("go-images");
    first.view.unmount();

    palette();
    await screen.findByRole("menuitem", { name: /Go to Containers/ }, SLOW);
    expect(sections()[0]).toBe("Recent");
    expect(within_("Recent")).toEqual(["Go to Images"]);
  }, 30_000);
});

describe("a cleanup the palette asked for", () => {
  it("opens Storage's confirmation for it once, then forgets the request", async () => {
    show(<StoragePage />, "/storage?cleanup=images");
    expect(await screen.findByRole("alertdialog", { name: /^Remove \d+ unused images?\?$/ }, SLOW)).toBeTruthy();
    await waitFor(() => expect(where()).toBe("/storage"));
  }, 30_000);

  it("says when there's nothing to clean up", async () => {
    answer("disk_usage", () => ({ categories: [{ kind: "images", count: 6, active: 6, sizeBytes: 1_000, reclaimableBytes: 0 }], diskFile: null }));
    show(<StoragePage />, "/storage?cleanup=images");
    await waitFor(() => expect(toastQueue.visibleToasts.map((t) => t.content.title)).toContain("No unused images to remove"), SLOW);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    // A kind this engine doesn't report has nothing either.
    cleanup();
    show(<StoragePage />, "/storage?cleanup=buildCache");
    await waitFor(() => expect(toastQueue.visibleToasts.map((t) => t.content.title)).toContain("The build cache is already empty"), SLOW);
  }, 30_000);

  it("opens Networks' Remove Unused, or says there's none", async () => {
    show(<NetworksPage />, "/networks?cleanup=unused");
    await waitFor(() => expect(toastQueue.visibleToasts.map((t) => t.content.title)).toContain("No unused networks to remove"), SLOW);
    cleanup();
    answer("networks_list", () => [...networks, { id: "0ld0ld0ld0ld", name: "old_net", driver: "bridge", internal: false, ipv6: false, builtin: false, createdAt: 1_700_000_000 }]);
    show(<NetworksPage />, "/networks?cleanup=unused");
    const confirm = await screen.findByRole("alertdialog", { name: /^Remove \d+ unused networks?\?$/ }, SLOW);
    expect(confirm.textContent).toContain("old_net");
    await waitFor(() => expect(where()).toBe("/networks"));
  }, 30_000);
});
