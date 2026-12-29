// @vitest-environment jsdom
/**
 * Resource saver's promise to the window: while the engine rests, opening and sitting on any page
 * never reaches it, so looking around Quayside doesn't wake it. Lists show what they had, and reads
 * wait in `src/lib/resourceSaver.ts`'s gate until something wakes the engine on purpose. The whole
 * app renders over the demo's fixtures with fake timers in the w2-resource-saver-resting world,
 * visits every page the polling budget test does and sits on each for a simulated half minute.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { IpcCall } from "../../../demo/fixtures/mock";
import pollingSource from "./polling.dom.test.tsx?raw";

/** Commands that take an engine but read only Quayside's own records, or are Resource saver's own. */
const LOCAL = new Set([
  "builds_list",
  "security_reports",
  "security_report",
  "watch_list",
  "app_notes",
  "registries_list",
  "insights_detect",
  "endpoints_list",
  "templates_catalog",
  "templates_launches",
  "timeline_list",
  "diagnostics_health",
  "engine_resources",
  "image_updates",
  "devcontainer_tools",
]);

/**
 * Every page the polling budget test visits, read from its source so a page added there is held
 * here too, and Resource saver's own section. A deep link that starts a trace is an action, so
 * it's left out.
 */
const PAGES = [...pollingSource.matchAll(/^\s+"(\/[^"]*)",$/gm)].map((m) => m[1]);
const ROUTES = [...PAGES.filter((route) => !route.includes("trace=")), "/settings?section=resource-saver"];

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

const calls = () => window.__quaysideIpc ?? [];
/** The engine the scenario rests. Settings also reads the other engines here, which stay awake. */
const RESTING = "docker";
const reachesEngine = ({ cmd, args }: Pick<IpcCall, "cmd" | "args">) =>
  cmd === "engine_wake" || ((args.engine === RESTING || args.kind === RESTING) && !LOCAL.has(cmd) && !cmd.startsWith("kube_"));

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
  if (!("fonts" in document)) Object.defineProperty(document, "fonts", { configurable: true, value: { ready: Promise.resolve(), addEventListener() {}, removeEventListener() {} } });

  window.history.replaceState(null, "", "/?scenario=w2-resource-saver-resting&flags=resource-saver");
  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  await Promise.all([
    import("../../pages/ContainerDetail"),
    import("../../pages/ImageDetail"),
    import("../../pages/Compare"),
    import("../../pages/Images"),
    import("../../pages/Builds"),
    import("../../pages/Bake"),
    import("../../pages/DockerfileWorkbench"),
    import("../../pages/Apps"),
    import("../../pages/DevContainer"),
    import("../../pages/KubeApp"),
    import("../../pages/KubeBrowser"),
    import("../../pages/Explore"),
    import("../../pages/Extensions"),
    import("../../pages/QuaysideExtension"),
    import("../../pages/Deploy"),
    import("../../pages/Ai"),
    import("../../pages/Security"),
    import("../../pages/Resources"),
    import("../../pages/Diagnostics"),
    import("../../pages/Settings"),
    import("../../pages/Storage"),
    import("../../pages/VolumeDetail"),
    import("../../pages/NetworkDetail"),
    import("../../pages/Ports"),
    import("../../pages/Sandboxes"),
    import("../../pages/Templates"),
    import("../../pages/Engines"),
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

describe("a resting engine", () => {
  it("isn't reached, let alone woken, by opening or sitting on any page", async () => {
    const { App } = await import("../../App");
    const { ActivityProvider } = await import("../../lib/activity");
    const { EngineProvider } = await import("../../lib/engine");
    const { PreferencesProvider } = await import("../../lib/preferences");
    const { UiProvider } = await import("../../lib/ui");
    const { UpdatesProvider } = await import("../../lib/updates");
    const { ContextMenuProvider } = await import("../../lib/contextMenu");
    const saver = await import("../../lib/resourceSaver");
    const client = new QueryClient({ defaultOptions: { queries: { retry: (failures, error) => failures < 1 && (error as { code?: string }).code !== "engineChanged", refetchOnWindowFocus: true } } });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/containers"]}>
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
    // The first lists load before the view arrives, as they would have before the engine rested.
    expect(PAGES.length, "the polling budget test's pages").toBeGreaterThan(20);
    await run(5_000);
    expect(document.querySelector(".saver-bar")?.textContent, "the banner says it rests").toMatch(/Docker Engine is resting/);

    const reached: string[] = [];
    for (const route of ROUTES) {
      const from = calls().at(-1)?.seq ?? 0;
      await act(async () => navigate(route));
      await run(30_000);
      const these = calls().filter((c) => c.seq > from && reachesEngine(c));
      if (these.length) reached.push(`${route}: ${these.map((c) => c.cmd).join(", ")}`);
    }
    expect(reached).toEqual([]);
    expect(saver.lastWakeCause, "nothing woke it").toBeNull();
  }, 120_000);
});
