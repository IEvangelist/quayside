// @vitest-environment jsdom
/**
 * Render budgets from docs/performance.md, counted as React commits: the Containers page with 200
 * containers commits once per stats sample, the log viewer taking 1,000 lines a second commits at
 * most once per batch the backend sends (it sends one every 100 ms), and the Volumes page with 200
 * volumes doesn't commit at all while a confirmation opens over it. Settings is counted in section
 * hooks: a section's new data runs its own hook and no other.
 */
import { QueryClient, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { Profiler, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../../demo/fixtures/handlers";
import type { Container, ContainerStats, LogLine, Volume } from "../../lib/api";
import type { SettingsSectionModule } from "../../settings/types";

// Which Settings sections build themselves, counted per section: a section's hook runs each time it renders.
const hooks = vi.hoisted(() => {
  const runs: Record<string, number> = {};
  const counted = (module: SettingsSectionModule) => ({
    ...module,
    // A mocked module refuses to read an export it doesn't have, and most sections have no flag.
    flag: module.flag,
    useSection: () => {
      runs[module.id] = (runs[module.id] ?? 0) + 1;
      return module.useSection();
    },
  });
  return { runs, counted };
});
vi.mock("../../settings/sections/tests", async (load) => hooks.counted(await load()));
vi.mock("../../settings/sections/logs", async (load) => hooks.counted(await load()));
vi.mock("../../settings/sections/kubernetes", async (load) => hooks.counted(await load()));
vi.mock("../../settings/sections/updates", async (load) => hooks.counted(await load()));
vi.mock("../../settings/sections/appearance", async (load) => hooks.counted(await load()));

let handlers: Record<string, Handler>;
let Providers: (props: { children: ReactNode; entry?: string }) => ReactNode;
let feedLogView: (spec: unknown, batch: LogLine[]) => LogLine[];

/** Runs the app for `ms` of simulated time, a step at a time, so each step's renders and effects land before the next. */
async function run(ms: number, step = 100) {
  for (let left = ms; left > 0; left -= step) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(step, left));
    });
  }
}

const calls = () => window.__quaysideIpc ?? [];
const last = () => calls().at(-1)?.seq ?? 0;
// Engines take a moment to answer, so a fetch starting and ending are separate moments, as in the app.
const later = <T,>(value: T, ms: number) => new Promise<T>((done) => setTimeout(() => done(value), ms));

beforeAll(async () => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};

  const { installMocks } = await import("../../../demo/fixtures/mock");
  installMocks({ log: true });
  handlers = (await import("../../../demo/fixtures/handlers")).handlers;
  feedLogView = (await import("../../../demo/fixtures/features/w2-log-queries")).feedLogView;
  const { ActivityProvider } = await import("../../lib/activity");
  const { EngineProvider, useEngine } = await import("../../lib/engine");
  const { PreferencesProvider } = await import("../../lib/preferences");
  const { UiProvider } = await import("../../lib/ui");
  await Promise.all([import("../../pages/Containers"), import("../../components/LogViewer"), import("../../pages/Settings")]);

  // Pages render once an engine is connected, as App.tsx's Workspace does.
  function Connected({ children }: { children: ReactNode }) {
    const { phase, active } = useEngine();
    return phase === "ready" && active ? children : null;
  }
  Providers = ({ children, entry = "/containers" }) => (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={[entry]}>
          <ActivityProvider>
            <EngineProvider>
              <UiProvider>
                <main id="main">
                  <Connected>{children}</Connected>
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterEach(cleanup);
afterAll(() => vi.useRealTimers());

describe("render budgets", () => {
  it("commits the Containers page once per stats sample with 200 containers", async () => {
    const { ContainersPage } = await import("../../pages/Containers");
    const { STATS_INTERVAL } = await import("../../lib/queries");
    const template = (handlers.containers_list({}) as Container[]).find((c) => c.state === "running")!;
    const many: Container[] = Array.from({ length: 200 }, (_, i) => ({ ...template, id: `${i.toString(16).padStart(4, "0")}${"ab".repeat(30)}`, name: `load-${i}`, composeProject: i < 100 ? "load" : null, composeService: i < 100 ? `svc-${i}` : null }));
    let sample = 0;
    handlers.containers_list = () => later(many.map((c) => ({ ...c })), 300);
    handlers.containers_stats = () => {
      sample++;
      return later(
        many.map(
          (c, i): ContainerStats => ({ id: c.id, name: c.name, cpuPercent: ((i * 7 + sample * 13) % 1000) / 10, memoryUsedBytes: (64 + ((i + sample) % 32)) << 20, memoryLimitBytes: 2 << 30, netRxBytes: sample * 4096, netTxBytes: sample * 1024, blockReadBytes: 0, blockWriteBytes: 0, pids: 1 + (sample % 5) }),
        ),
        800,
      );
    };
    let commits = 0;
    render(
      <Providers>
        <Profiler id="containers" onRender={() => void commits++}>
          <ContainersPage />
        </Profiler>
      </Providers>,
    );
    // The list, then a first sample or two.
    await run(2 * STATS_INTERVAL, 500);
    expect(document.body.textContent).toContain("load-199");

    const [before, from] = [commits, last()];
    await run(6 * STATS_INTERVAL, 500);
    const made = calls().filter((c) => c.seq > from);
    const samples = made.filter((c) => c.cmd === "containers_stats").length;
    const lists = made.filter((c) => c.cmd === "containers_list").length;
    const committed = commits - before;
    expect(samples).toBeGreaterThanOrEqual(5);
    // The page renders once per sample, and twice per list refresh (its spinner showing, then gone).
    // Each render commits twice, because React Aria's table rebuilds its rows after the page renders.
    const allowed = 2 * (samples + 2 * lists);
    expect(committed, `${committed} commits of the Containers page for ${samples} stats samples and ${lists} list refreshes; ${allowed} allowed`).toBeLessThanOrEqual(allowed);
    expect(committed, "The Containers page should show every sample").toBeGreaterThanOrEqual(samples);
  }, 60_000);

  // A dialog locks the page's scroll on <html> while it's open. The table behind must not take that
  // for a change in text size and render its rows again, which took seconds with hundreds of them.
  it("doesn't commit the Volumes page while a confirmation for 200 volumes opens over it", async () => {
    const { VolumesPage } = await import("../../pages/Resources");
    const many: Volume[] = Array.from({ length: 200 }, (_, i) => ({ name: `${i.toString(16).padStart(4, "0")}${"cd".repeat(30)}`, driver: "local", mountpoint: `/var/lib/docker/volumes/${i}/_data`, createdAt: null }));
    handlers.volumes_list = () => later(many.map((v) => ({ ...v })), 300);
    let commits = 0;
    let atAnswer = -1;
    // Counted from the read's answer: pressing Delete… is the button's own work.
    handlers.volumes_used_by = () => later({ [many[0].name]: [{ id: "db", name: "shop-db-1", running: true, destination: "/data", readOnly: false }] }, 120).then((users) => ((atAnswer = commits), users));
    render(
      <Providers entry="/volumes">
        <Profiler id="volumes" onRender={() => void commits++}>
          <VolumesPage />
        </Profiler>
      </Providers>,
    );
    await run(2_000, 250);
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all volumes" }));
    await run(500);
    fireEvent.click(screen.getByRole("button", { name: "Delete…" }));
    await run(1_000);
    await act(() => vi.dynamicImportSettled());
    await run(500);
    const dialog = screen.getByRole("alertdialog", { name: "Delete 199 volumes?" });
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(200);
    expect(atAnswer, "the confirmation reads which volumes are in use").toBeGreaterThanOrEqual(0);
    expect(commits - atAnswer, `${commits - atAnswer} commits of the Volumes page while the confirmation opened over it`).toBe(0);
  }, 60_000);

  // Settings shows one group at a time, and each section builds itself: new data for one section
  // runs that section's hook alone, other groups' sections don't run at all, and the side list
  // following the scroll renders no section.
  it("runs only the changed section's hook on a Settings page, and none as the page scrolls", async () => {
    const { SettingsPage } = await import("../../pages/Settings");
    const { UpdatesProvider } = await import("../../lib/updates");
    const { TESTS_KEY } = await import("../../lib/tests");
    let client: QueryClient | undefined;
    function Client() {
      client = useQueryClient();
      return null;
    }
    const counts = () => ({ ...hooks.runs });
    const reset = () => Object.keys(hooks.runs).forEach((id) => delete hooks.runs[id]);
    reset();
    render(
      <Providers entry="/settings?group=developer">
        <UpdatesProvider>
          <Client />
          <SettingsPage />
        </UpdatesProvider>
      </Providers>,
    );
    await run(2_000, 100);
    expect(document.getElementById("settings-tests")).not.toBeNull();
    expect(document.getElementById("settings-logs")).not.toBeNull();
    expect(counts(), "General's and Appearance's sections on the Developer tools page").not.toHaveProperty("updates");
    expect(counts()).not.toHaveProperty("appearance");

    reset();
    await act(async () => void client!.setQueryData<{ record: boolean }>(TESTS_KEY, (view) => view && { ...view, record: !view.record }));
    await run(200);
    expect(counts().tests, "Test sessions, whose data changed").toBeGreaterThan(0);
    expect(counts(), "Kubernetes and Logs, whose data didn't").toEqual({ tests: counts().tests });

    // The page scrolls until Logs reaches the top of the pane: the side list marks it, and no section renders.
    reset();
    const main = document.getElementById("main")!;
    Object.defineProperties(main, { scrollHeight: { value: 6_000, configurable: true }, clientHeight: { value: 600, configurable: true } });
    const tops: Record<string, number> = { "settings-tests": -1_600, "settings-command-line": -1_200, "settings-kubernetes": -800, "settings-dev-containers": -400, "settings-logs": 0 };
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const y = tops[this.id] ?? (this.classList.contains("settings-section") ? 900 : 0);
      return { x: 0, y, top: y, left: 0, right: 0, bottom: y + 300, width: 0, height: 300, toJSON: () => ({}) } as DOMRect;
    });
    try {
      fireEvent.scroll(main);
      await run(200, 50);
      const nav = screen.getByRole("navigation", { name: "Settings sections" });
      expect(within(nav).getByRole("button", { name: "Logs" }).getAttribute("aria-current")).toBe("location");
      expect(counts(), "sections rendered while the side list followed the scroll").toEqual({});
    } finally {
      rect.mockRestore();
    }
  }, 60_000);

  // With a query, every line also comes marked with whether it matches, as the backend's view sends
  // it, and the query itself runs once when the tab opens: the budget is the same.
  it.each([
    ["no query", null],
    ["a query", "(timeout OR level>=warn) -health"],
  ])("commits the log viewer at most once per batch at 1,000 lines a second, with %s", async (_, query) => {
    const { Logs } = await import("../../components/LogViewer");
    const BATCH_MS = 100;
    const PER_BATCH = 100;
    const BATCHES = 50;
    let batches = 0;
    const start = Date.UTC(2026, 11, 21, 16, 30);
    const line = (n: number): LogLine => ({
      stream: n % 9 === 0 ? "stderr" : "stdout",
      timestamp: new Date(start + n).toISOString(),
      text: n % 3 === 0 ? `{"level":"info","msg":"request ${n}","path":"/api/orders/${n % 50}","ms":${n % 40}}` : `${n % 11 === 0 ? "WARN" : "INFO"} worker handled job ${n} in ${n % 300} ms`,
      level: n % 11 === 0 ? "warn" : "info",
    });
    const sources = [
      {
        id: "flood",
        name: "flood",
        state: "running" as const,
        // A live stream: it stays open after the last batch, as a quiet container's does.
        follow: (_tail: number, _job: string, onLines: (lines: LogLine[]) => void, view?: unknown) =>
          new Promise<void>(() => {
            const timer = setInterval(() => {
              onLines(feedLogView(view, Array.from({ length: PER_BATCH }, (_, i) => line(batches * PER_BATCH + i))));
              if (++batches === BATCHES) clearInterval(timer);
            }, BATCH_MS);
          }),
      },
    ];
    let commits = 0;
    const from = last();
    render(
      <Providers entry={query ? `/containers/flood?tab=logs&q=${encodeURIComponent(query)}` : "/containers"}>
        <Profiler id="logs" onRender={() => void commits++}>
          <Logs sources={sources} label="flood" initialTail={1_000} emptyText="No logs yet." saved={{ kind: "container", name: "flood" }} />
        </Profiler>
      </Providers>,
    );
    await run(BATCHES * BATCH_MS + 2_000, 50);
    expect(batches).toBe(BATCHES);
    const queries = calls().filter((c) => c.seq > from && c.cmd === "logs_query").length;
    expect(queries, "the query runs when the tab opens, not per batch").toBe(query ? 1 : 0);
    if (query) expect(document.body.textContent, "the footer counts the lines that match").toMatch(/of [\d,]+ lines/);
    // Batches are rendered on the next frame, so at most one commit for the lines and one for the list
    // following them to the newest, plus the query's answer arriving; a commit per line would be a
    // hundred times that.
    const allowed = 2 * BATCHES + (query ? 2 : 0);
    expect(commits, `${commits} commits for ${BATCHES} batches of ${PER_BATCH} lines`).toBeLessThanOrEqual(allowed);
    expect(commits, "The log viewer should show the stream as it arrives").toBeGreaterThanOrEqual(BATCHES / 2);
  }, 60_000);
});
