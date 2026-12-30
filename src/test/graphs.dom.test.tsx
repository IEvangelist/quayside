// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import { networkMarks } from "../lib/graph";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { AppDetailPage } from "../pages/Apps";

// The graph's view, which jsdom doesn't lay out.
const VIEW = { w: 1000, h: 600 };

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
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => VIEW.w });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => VIEW.h });
  installMocks();
});
afterEach(cleanup);

function Connected({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

/** The shop app's page, which opens on its graph. */
function showShop() {
  render(
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/apps/shop"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UiProvider>
                <main id="main">
                  <Connected>
                    <Routes>
                      <Route path="/apps/:name" element={<AppDetailPage />} />
                    </Routes>
                  </Connected>
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

/** Where the graph sits in its view, from the stage's transform. */
const at = () => {
  const m = document.querySelector<HTMLElement>(".graph-stage")!.style.transform.match(/translate\((-?[\d.]+)px, (-?[\d.]+)px\)/)!;
  return { x: Number(m[1]), y: Number(m[2]) };
};
const expectAt = (x: number, y: number) => {
  expect(at().x).toBeCloseTo(x, 6);
  expect(at().y).toBeCloseTo(y, 6);
};

describe("an app graph's networks (WCAG 1.4.1, 1.3.1)", () => {
  it("gives each network a letter of its own name, and a digit once its letters are taken", () => {
    expect(networkMarks(["frontend", "backend"])).toEqual(["F", "B"]);
    expect(networkMarks(["backend", "bridge", "front_db", "front_net"])).toEqual(["B", "R", "F", "N"]);
    expect(networkMarks(["a", "a", "a"])).toEqual(["A", "1", "2"]);
  });

  it("marks each dot with its network's letter, names the networks in the legend and on each service", async () => {
    showShop();
    const legend = await screen.findByRole("list", { name: "Networks" }, { timeout: 10_000 });
    const marks = new Map(within(legend).getAllByRole("listitem").map((li) => [li.querySelector(".graph-dot")!.textContent, li.textContent!.slice(1)]));
    expect(marks).toEqual(new Map([["F", "shop_frontend"], ["B", "shop_backend"]]));

    // api is on both networks: its dots carry both letters, and its name says both networks in words.
    const api = document.querySelector<HTMLElement>('[data-node-id="api"]')!;
    const dots = [...api.querySelectorAll(".graph-dot")];
    expect(dots.map((d) => marks.get(d.textContent!))).toEqual(expect.arrayContaining(["shop_frontend", "shop_backend"]));
    expect(dots.every((d) => d.getAttribute("aria-hidden") === "true")).toBe(true);
    expect(api.querySelector(".visually-hidden")!.textContent).toMatch(/on networks shop_(frontend|backend) and shop_(backend|frontend)/);
  });
});

describe("a graph's pan buttons (WCAG 2.5.7)", () => {
  it("move the graph a quarter of the view at a click, and from the keyboard", async () => {
    showShop();
    const toolbar = await screen.findByRole("toolbar", { name: "shop graph view" }, { timeout: 10_000 });
    const user = userEvent.setup();
    const start = at();
    await user.click(within(toolbar).getByRole("button", { name: "Pan left" }));
    expectAt(start.x + VIEW.w / 4, start.y);
    await user.click(within(toolbar).getByRole("button", { name: "Pan right" }));
    expectAt(start.x, start.y);
    within(toolbar).getByRole("button", { name: "Pan up" }).focus();
    await user.keyboard("{Enter}");
    expectAt(start.x, start.y + VIEW.h / 4);
    await user.click(within(toolbar).getByRole("button", { name: "Pan down" }));
    expectAt(start.x, start.y);
  });
});
