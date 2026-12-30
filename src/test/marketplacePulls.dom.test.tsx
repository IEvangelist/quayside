// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { catalog } from "../../demo/fixtures/extensions";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { sender, type Args } from "../../demo/fixtures/plumbing";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { CatalogEntry } from "../lib/extensions";
import type { PullCount, PullsSummary } from "../lib/marketplacePulls";
import { PreferencesProvider } from "../lib/preferences";

const noop = () => {};
vi.mock("../lib/ui", async (original) => ({
  ...(await original<typeof import("../lib/ui")>()),
  useUi: () => ({ confirm: async () => true, openPull: noop, setPaletteOpen: noop, setActivityOpen: noop, toggleSidebar: noop, openSignIn: noop, openBuild: noop, setShortcutsOpen: noop }),
}));

const { ExtensionsPage } = await import("../pages/Extensions");

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <ExtensionsPage /> : null;
}

function renderMarketplace() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/extensions?tab=marketplace"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">
                <Connected />
              </main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

/** The catalog as a first visit gets it: Docker Hub's rounded figures, most first, then by name. */
const firstVisit: CatalogEntry[] = [
  ...catalog.map((e) => ({ ...e, pulls: null })),
  { ...catalog[0], image: "me/new-extension", title: "Zeta", roundedPulls: null, pulls: null },
].sort((a, b) => (b.roundedPulls?.about ?? -1) - (a.roundedPulls?.about ?? -1) || a.title.localeCompare(b.title));

const cards = () => screen.getAllByRole("article").map((a) => a.getAttribute("aria-label"));
const card = (title: string) => screen.getByRole("article", { name: title });

describe("the Marketplace's pull counts", () => {
  it("shows the catalog's figure at once, then the exact count in place, and orders by it when sorted again", async () => {
    let push: (counts: PullCount[]) => void = noop;
    let finish: (summary: PullsSummary) => void = noop;
    handlers.extensions_catalog = () => firstVisit;
    handlers.extensions_pull_counts = (a: Args) => {
      push = sender<PullCount[]>(a.onCounts);
      return new Promise((resolve) => (finish = resolve));
    };
    renderMarketplace();
    const user = userEvent.setup();

    // The cards don't wait for Docker Hub: the catalog's figures show as it writes them.
    await screen.findByRole("article", { name: "Disk Usage" }, { timeout: 5000 });
    const rounded = within(card("Disk Usage")).getByText("100K+ pulls");
    expect(rounded.closest("[title]")?.getAttribute("title")).toBe("Docker Hub's catalog rounds this count");
    expect(screen.getByRole("status").textContent).toBe("Reading exact pull counts from Docker Hub…");
    expect(within(card("Zeta")).queryByText(/pulls?$/)).toBeNull();
    const before = cards();
    expect(before.slice(0, 2)).toEqual(["Aqua Trivy", "Disk Usage"]);

    await act(async () =>
      push([
        { image: "docker/disk-usage-extension", pulls: 2_482_628 },
        { image: "redis/redis-for-docker-extension", pulls: null },
        { image: "me/new-extension", pulls: null },
      ]),
    );
    const exact = await within(card("Disk Usage")).findByText("2.5M pulls");
    expect(exact.closest("[title]")?.getAttribute("title")).toBe("2,482,628 pulls");
    // Screen readers hear the whole number.
    expect(within(card("Disk Usage")).getByText("2,482,628 pulls").className).toBe("visually-hidden");
    expect(within(card("Redis Insight")).getByText("10K+ pulls")).toBeTruthy();
    expect(within(card("Zeta")).queryByText(/pulls?$/)).toBeNull();
    expect(cards()).toEqual(before);

    await act(async () => finish({ read: 3, cached: 0, failed: 0, held: 7, limitedUntilMs: Date.now() + 60_000, elapsedMs: 900 }));
    expect(await screen.findByText("Docker Hub is limiting requests, so some counts stay rounded for now.")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Docker Hub is limiting requests, so some counts stay rounded for now.");
    expect(within(card("Portainer")).getByText("100K+ pulls")).toBeTruthy();

    // Disk Usage's exact count would put it first, so Sort Again offers to reorder.
    await user.click(screen.getByRole("button", { name: "Sort Again" }));
    expect(cards().slice(0, 3)).toEqual(["Disk Usage", "Aqua Trivy", "Logs Explorer"]);
    expect(screen.queryByRole("button", { name: "Sort Again" })).toBeNull();
    await user.click(screen.getByRole("radio", { name: "Name" }));
    expect(cards().slice(0, 2)).toEqual(["Anchore", "Aqua Trivy"]);
  });

  it("asks Docker Hub nothing when every count was read in the last day", async () => {
    const asked = vi.fn();
    handlers.extensions_catalog = () => catalog.map((e) => ({ ...e, pulls: e.pulls ?? 4_120 }));
    handlers.extensions_pull_counts = (a: Args) => {
      asked(a.images);
      return null;
    };
    renderMarketplace();
    await screen.findByRole("article", { name: "Disk Usage" }, { timeout: 5000 });
    expect(within(card("Disk Usage")).getByText("2.5M pulls")).toBeTruthy();
    expect(cards().slice(0, 2)).toEqual(["Disk Usage", "Portainer"]);
    expect(asked).not.toHaveBeenCalled();
    expect(screen.getByRole("status").textContent).toBe("");
  });
});
