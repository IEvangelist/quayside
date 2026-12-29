// @vitest-environment jsdom
/**
 * The polling budget in docs/performance.md on Podman's own pages (docs/specs/w2-podman-extras.md):
 * left open with nothing happening, each costs at most 16 engine calls a minute while the window
 * shows and 2 while it's hidden. The app renders over the demo's Podman world (`?engine=podman`)
 * with fake timers, as src/test/perf/polling.dom.test.tsx does for every other page.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { IpcCall } from "../../../demo/fixtures/mock";

const BUDGET = { visible: 16, hidden: 2 };
const SAMPLING = new Set(["containers_stats"]);
const SETTLE_MS = 5_000;
/** Commands that take an engine but only read Quayside's own records (as in polling.dom.test.tsx). */
const LOCAL = new Set(["builds_list", "security_reports", "watch_list", "app_notes", "registries_list", "insights_detect", "endpoints_list", "templates_catalog", "templates_launches", "timeline_list"]);

const ROUTES = [
  "/pods",
  "/pods?tab=secrets",
  "/pods?tab=units",
  "/pods/metrics",
  "/pods/metrics?tab=logs",
  "/pods/metrics?tab=details",
  "/containers/ledger-api",
  "/ports",
  // USB devices on an engine that takes them: where its containers run is read once for what's attached.
  "/devices",
];

function engineCall({ cmd, args }: Pick<IpcCall, "cmd" | "args">) {
  if (LOCAL.has(cmd)) return false;
  return typeof args.engine === "string" || cmd.startsWith("kube_") || cmd === "engines_detect";
}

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

function since(seq: number) {
  const counts = new Map<string, number>();
  for (const c of calls()) if (c.seq > seq && engineCall(c)) counts.set(c.cmd, (counts.get(c.cmd) ?? 0) + 1);
  const all = [...counts.values()].reduce((a, b) => a + b, 0);
  const samples = [...counts].filter(([cmd]) => SAMPLING.has(cmd)).reduce((a, [, n]) => a + n, 0);
  return { all, polls: all - samples, samples, counts };
}

const breakdown = (counts: Map<string, number>) =>
  [...counts]
    .sort((a, b) => b[1] - a[1])
    .map(([cmd, n]) => `${cmd} ×${n}`)
    .join(", ");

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

  window.history.replaceState(null, "", "/?engine=podman&flags=usb-devices");
  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  await Promise.all([
    import("../../pages/Pods"),
    import("../../pages/ContainerDetail"),
    import("../../pages/Ports"),
    import("../../pages/Devices"),
    import("../../components/podman/Dialogs"),
    import("../../lib/insightsRunner"),
    import("../../lib/backgroundDiagnosis"),
    import("../../components/ai/AskDock"),
    import("../../components/PaletteBody"),
    import("../../components/Timeline"),
  ]);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterAll(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the polling budget on Podman's pages", () => {
  it("holds with the window showing and hidden", async () => {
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
          <MemoryRouter initialEntries={["/pods"]}>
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

    const { STATS_INTERVAL } = await import("../../lib/queries");
    const maxSamples = 60_000 / STATS_INTERVAL;
    const results: { route: string; polls: number; samples: number; hidden: number; showing: string; whileHidden: string }[] = [];
    for (const route of ROUTES) {
      await act(async () => navigate(route));
      await run(SETTLE_MS);
      expect(document.querySelector("main h1, main [role=heading]")?.textContent, `${route} rendered a page`).toBeTruthy();

      let from = last();
      await run(60_000);
      const visible = since(from);

      show("hidden");
      await run(SETTLE_MS);
      from = last();
      await run(60_000);
      const hidden = since(from);
      show("visible");

      results.push({ route, polls: visible.polls, samples: visible.samples, hidden: hidden.all, showing: breakdown(visible.counts), whileHidden: breakdown(hidden.counts) });
    }

    const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env ?? {};
    if (env.QUAYSIDE_POLLING_REPORT) console.table(results);
    // Podman's pages poll something of their own: the pods, a pod, the units and what listens inside.
    const own = results.map((r) => r.showing).join(", ");
    expect(own).toMatch(/podman_pods/);
    expect(own).toMatch(/podman_quadlet_units/);
    expect(own).toMatch(/endpoints_inside/);
    const over = results.flatMap((r) => [
      ...(r.polls > BUDGET.visible ? [`${r.route}: ${r.polls} engine calls a minute while showing, besides stats (${r.showing}); the budget is ${BUDGET.visible}`] : []),
      ...(r.samples > maxSamples ? [`${r.route}: ${r.samples} stats samples a minute (${r.showing}); one every ${STATS_INTERVAL / 1000} s is ${maxSamples}`] : []),
      ...(r.hidden > BUDGET.hidden ? [`${r.route}: ${r.hidden} engine calls a minute while hidden (${r.whileHidden}); the budget is ${BUDGET.hidden}`] : []),
    ]);
    expect(over).toEqual([]);
  }, 120_000);
});
