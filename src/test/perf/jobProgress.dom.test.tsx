// @vitest-environment jsdom
/**
 * The render budget for a job reporting progress (docs/performance.md): while a pull reports its
 * layers 10 times a second on Containers, the status bar's job chip renders, and the Activity panel
 * while it's open, and nothing else does: not the sidebar, not the page, not the rest of the status
 * bar. The whole app renders over the demo's fixtures with fake timers and live updates paused, so
 * nothing but the job changes, and React DevTools' hook says which components rendered.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { McpJobEvent, PullProgress } from "../../lib/api";
import { tally, type Render } from "./renderCount";

// React looks for DevTools' hook as it loads, so the hook goes in before anything imports React.
const renders = await vi.hoisted(async () => (await import("./renderCount")).countRenders());

const UPDATES = 50;
const INTERVAL_MS = 100;
const SETTLE_MS = 5_000;
/** Where a render may happen while a job reports progress: the job chip, which holds the panel's popover, and the panel. */
const ZONES = ["JobChip", "ActivityPanel"];

let Providers: (props: { children: ReactNode }) => ReactNode;
let App: () => ReactNode;
let emit: (payload: McpJobEvent) => Promise<unknown>;
let pause: () => void;
let resume: () => void;

/** Runs the app for `ms` of simulated time, a step at a time, so each step's renders and effects land before the next. */
async function run(ms: number, step = 100) {
  for (let left = ms; left > 0; left -= step) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(step, left));
    });
  }
}

const MB = 1 << 20;
const SIZES = [31, 12, 4, 1, 9].map((m) => m * MB);

/** The nth of a pull's reports: five layers downloading, then extracting, one after another. */
function progress(n: number): PullProgress {
  const layers = SIZES.map((total, i) => {
    const share = Math.max(0, Math.min(1, (n / UPDATES) * SIZES.length - i));
    const phase = share >= 1 ? "done" : share > 0.7 ? "extracting" : share > 0 ? "downloading" : "queued";
    return { id: `sha256:${i}`, phase: phase as PullProgress["layers"][number]["phase"], currentBytes: Math.round(Math.min(share / 0.7, 1) * total), totalBytes: total };
  });
  return { layers, message: null };
}

/** An agent's job, as Quayside's MCP server reports one. */
const agent = { engine: "docker" as const, client: "Claude" };

/** Opens Containers with the app idle and live updates paused, then starts a pull and lets it show. */
async function openContainersWithAPull(jobId: string) {
  render(
    <Providers>
      <App />
    </Providers>,
  );
  await run(SETTLE_MS, 500);
  await act(() => vi.dynamicImportSettled());
  expect(document.querySelector("main h1")?.textContent).toBe("Containers");
  act(() => pause());
  await run(SETTLE_MS, 500);
  await act(async () => void (await emit({ phase: "started", jobId, kind: "pull", title: "Pull library/redis:7", ...agent })));
  await run(1_000);
  expect(screen.getByRole("button", { name: /^Pull library\/redis:7 · asked by Claude · Resolving image…, Activity$/ })).toBeTruthy();
}

/**
 * Sends the pull's reports at 10 a second and returns what each one rendered: the commits from the
 * moment it arrives until React has rendered what it changed. Clocks that tick between reports (a
 * job's running time, "Updated 1 minute ago") render on their own schedule and aren't counted.
 */
async function report(jobId: string) {
  const made: Render[] = [];
  for (let n = 1; n <= UPDATES; n++) {
    renders.start(ZONES);
    await act(async () => void (await emit({ phase: "progress", jobId, progress: progress(n) })));
    made.push(...renders.stop());
    await run(INTERVAL_MS);
  }
  return made;
}

beforeAll(async () => {
  document.documentElement.dataset.platform = "windows";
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

  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  const { invoke } = await import("@tauri-apps/api/core");
  emit = (payload) => invoke("plugin:event|emit", { event: "mcp://job", payload });
  ({ pauseLiveUpdates: pause, resumeLiveUpdates: resume } = await import("../../lib/liveUpdates"));
  ({ App } = await import("../../App"));
  const { ActivityProvider, useActivity } = await import("../../lib/activity");
  const { EngineProvider } = await import("../../lib/engine");
  const { PreferencesProvider } = await import("../../lib/preferences");
  const { UiProvider } = await import("../../lib/ui");
  const { UpdatesProvider } = await import("../../lib/updates");
  const { ContextMenuProvider } = await import("../../lib/contextMenu");
  // The page and the panel's chunks, loaded before the clock is faked, so they render from the module cache.
  await Promise.all([import("../../pages/Containers"), import("../../components/ActivityPanel")]);

  // As src/main.tsx builds it: the engine's provider takes a callback from Activity.
  function EngineWithNotifications({ children }: { children: ReactNode }) {
    const { notify } = useActivity();
    return <EngineProvider onDisconnect={(engine) => notify({ tone: "warn", title: engine }, "disconnect")}>{children}</EngineProvider>;
  }
  Providers = ({ children }) => (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/containers"]}>
          <ActivityProvider>
            <EngineWithNotifications>
              <UpdatesProvider>
                <UiProvider>
                  <ContextMenuProvider>{children}</ContextMenuProvider>
                </UiProvider>
              </UpdatesProvider>
            </EngineWithNotifications>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterEach(() => {
  cleanup();
  act(() => resume());
});
afterAll(() => vi.useRealTimers());

describe("the render budget for a job's progress", () => {
  it("renders only the job chip while a pull reports progress", async () => {
    await openContainersWithAPull("pull-1");
    const made = await report("pull-1");

    expect(tally(made.filter((r) => r.zone === null)), "Components outside the job chip that rendered for the pull's progress").toEqual({});
    const chip = made.filter((r) => r.name === "JobChip").length;
    // The chip shows the layer count and phase, so it renders when those change, at most once a report.
    expect(chip, "The job chip shows the pull's progress").toBeGreaterThan(0);
    expect(chip, `The job chip rendered ${chip} times for ${UPDATES} reports`).toBeLessThanOrEqual(UPDATES);
    expect(screen.getByRole("button", { name: /^Pull library\/redis:7 · asked by Claude · 5 of 5 layers · Finishing, Activity$/ })).toBeTruthy();
  }, 120_000);

  it("renders only the job chip and the Activity panel while the panel is open", async () => {
    await openContainersWithAPull("pull-2");
    // Finished jobs in the list, which a report for another job mustn't render again. Cancelled ones
    // leave no toast behind, whose timer would render the toast region meanwhile.
    for (const id of ["done-1", "done-2", "done-3"]) {
      await act(async () => void (await emit({ phase: "started", jobId: id, kind: "task", title: `Restart ${id}`, ...agent })));
      await act(async () => void (await emit({ phase: "finished", jobId: id, status: "cancelled", title: `Restart ${id}`, error: null, ...agent })));
    }
    await run(2_000);
    fireEvent.click(screen.getByRole("button", { name: /, Activity$/ }));
    await act(() => vi.dynamicImportSettled());
    await run(1_000);
    const panel = screen.getByRole("dialog", { name: "Activity" });
    expect(within(panel).getAllByRole("listitem")).toHaveLength(4);

    const made = await report("pull-2");

    expect(tally(made.filter((r) => r.zone === null)), "Components outside the job chip and the Activity panel that rendered for the pull's progress").toEqual({});
    const rendered = tally(made);
    expect(rendered.ActivityPanel, "The panel shows every report").toBe(UPDATES);
    // Each report renders the pull's own row, not the finished ones beside it.
    expect(rendered.JobRow, `${rendered.JobRow} row renders for ${UPDATES} reports on one of 4 jobs`).toBe(UPDATES);
  }, 120_000);
});
