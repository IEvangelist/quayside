// @vitest-environment jsdom
/**
 * The polling budget for Bake, builders and BuildKit history on Docker Engine, where they work
 * (docs/specs/w2-builds-bake.md). The shared polling test runs on WSL Containers, which has none of
 * them. Left open, each page keeps to the 16 calls a minute (2 hidden) every page has, and the
 * feature's own commands run once when the page opens and never again until something changes.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { IpcCall } from "../../../demo/fixtures/mock";

const BUDGET = { visible: 16, hidden: 2 };
const SETTLE_MS = 5_000;
const LOCAL = new Set(["builds_list"]);
const BAKE = "/builds/bake?folder=C%3A%5CUsers%5Cdev%5Csrc%5Cshop";
const ROUTES = ["/builds", BAKE, `${BAKE}&tab=targets`, `${BAKE}&tab=variables`];
/** This feature's commands: read when a page opens, never polled. */
const FEATURE = /^(bake_|builder_|buildkit_history|buildx_builders$)/;

let visibility: DocumentVisibilityState = "visible";
let navigate: (to: string) => void = () => {};

function Navigator() {
  navigate = useNavigate();
  return null;
}

async function run(ms: number) {
  for (let left = ms; left > 0; left -= 1000) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(1000, left));
    });
  }
}

function show(state: DocumentVisibilityState) {
  visibility = state;
  document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
}

const calls = () => window.__quaysideIpc ?? [];
const last = () => calls().at(-1)?.seq ?? 0;
const engineCall = ({ cmd, args }: Pick<IpcCall, "cmd" | "args">) => !LOCAL.has(cmd) && typeof args.engine === "string";

function since(seq: number) {
  const counts = new Map<string, number>();
  for (const c of calls()) if (c.seq > seq && engineCall(c)) counts.set(c.cmd, (counts.get(c.cmd) ?? 0) + 1);
  const ours = [...counts].filter(([cmd]) => FEATURE.test(cmd)).reduce((a, [, n]) => a + n, 0);
  return { all: [...counts.values()].reduce((a, b) => a + b, 0), ours, said: [...counts].map(([cmd, n]) => `${cmd} ×${n}`).join(", ") };
}

beforeAll(async () => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => visibility });
  Object.defineProperty(document, "hidden", { configurable: true, get: () => visibility === "hidden" });
  if (!("fonts" in document)) Object.defineProperty(document, "fonts", { configurable: true, value: { ready: Promise.resolve(), addEventListener() {}, removeEventListener() {} } });

  window.history.replaceState(null, "", "/?scenario=w2-builds-bake");
  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  await Promise.all([import("../../pages/Builds"), import("../../pages/Bake"), import("../../components/BakeGraph"), import("../../components/BuildkitHistory")]);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterAll(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the polling budget for Bake and builders", () => {
  it("holds on Docker Engine, with the window showing and hidden", async () => {
    const { App } = await import("../../App");
    const { ActivityProvider } = await import("../../lib/activity");
    const { EngineProvider } = await import("../../lib/engine");
    const { PreferencesProvider } = await import("../../lib/preferences");
    const { UiProvider } = await import("../../lib/ui");
    const { UpdatesProvider } = await import("../../lib/updates");
    const { ContextMenuProvider } = await import("../../lib/contextMenu");
    const client = new QueryClient({ defaultOptions: { queries: { retry: (failures, error) => failures < 1 && (error as { code?: string }).code !== "engineChanged", refetchOnWindowFocus: true } } });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/builds"]}>
            <ActivityProvider>
              <EngineProvider>
                <UpdatesProvider>
                  <UiProvider>
                    <ContextMenuProvider>
                      <Navigator />
                      <App />
                    </ContextMenuProvider>
                  </UiProvider>
                </UpdatesProvider>
              </EngineProvider>
            </ActivityProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    await run(SETTLE_MS);

    const over: string[] = [];
    for (const route of ROUTES) {
      await act(async () => navigate(route));
      await run(SETTLE_MS);
      expect(document.querySelector("main h1, main [role=heading]")?.textContent, `${route} rendered a page`).toBeTruthy();
      let from = last();
      await run(60_000);
      const showing = since(from);
      show("hidden");
      await run(SETTLE_MS);
      from = last();
      await run(60_000);
      const away = since(from);
      show("visible");
      if (showing.all > BUDGET.visible) over.push(`${route}: ${showing.all} engine calls a minute while showing (${showing.said}); the budget is ${BUDGET.visible}`);
      if (away.all > BUDGET.hidden) over.push(`${route}: ${away.all} engine calls a minute while hidden (${away.said}); the budget is ${BUDGET.hidden}`);
      if (showing.ours + away.ours > 0) over.push(`${route}: polls Bake, builders or BuildKit history (${showing.said}; hidden ${away.said})`);
    }
    expect(over).toEqual([]);
  }, 120_000);
});
