// @vitest-environment jsdom
/**
 * Render budgets from docs/performance.md: a stats sample renders no row of the Containers page with
 * 200 containers, only its CPU and memory cells; a page that renders again for something its rows
 * don't show renders none of them; the log viewer taking 1,000 lines a second commits at most once
 * per batch the backend sends (it sends one every 100 ms); and the Volumes page with 200 volumes
 * doesn't commit at all while a confirmation opens over it.
 * Settings is counted in section hooks: a section's new data runs its own hook and no other. Following a
 * log a line at a time renders that line's row and nothing else of the list, with 1,000 lines held or 50,000.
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

/**
 * Components that rendered, by name, counted the way React DevTools counts them: a commit's fibers
 * that did work, walking only the parts of the tree that changed. React calls the hook on every
 * commit once it's there before React loads, which `vi.hoisted` sees to.
 */
const renders = vi.hoisted(() => {
  interface Fiber {
    type: unknown;
    flags: number;
    child: Fiber | null;
    sibling: Fiber | null;
    alternate: Fiber | null;
  }
  const counts = new Map<string, number>();
  // React's PerformedWork flag: the component's function ran in this render.
  const PERFORMED_WORK = 1;
  const walk = (fiber: Fiber, before: Fiber | null) => {
    if (typeof fiber.type === "function" && fiber.flags & PERFORMED_WORK) {
      const name = (fiber.type as { name: string }).name;
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    // Children that are the same fibers as before didn't render; neither did anything under them.
    if (before && fiber.child === before.child) return;
    for (let child = fiber.child; child; child = child.sibling) walk(child, child.alternate);
  };
  Object.assign(globalThis, {
    __REACT_DEVTOOLS_GLOBAL_HOOK__: {
      supportsFiber: true,
      renderers: new Map(),
      inject: () => 1,
      checkDCE: () => undefined,
      onScheduleFiberRoot: () => undefined,
      onCommitFiberUnmount: () => undefined,
      onPostCommitFiberRoot: () => undefined,
      onCommitFiberRoot: (_renderer: number, root: { current: Fiber }) => walk(root.current, root.current.alternate),
    },
  });
  return counts;
});

// React Aria builds a Containers row by calling `containerLamp` for it and fills in its cells by
// calling `statusText`; a volume's cells call `shortVolumeName`. Nothing else on these pages does,
// so the counts say how many rows and cells rendered.
const built = vi.hoisted(() => ({ rows: 0, cells: 0, volumeCells: 0 }));
vi.mock("../../components/status", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../components/status")>();
  return {
    ...real,
    containerLamp: (...args: Parameters<typeof real.containerLamp>) => (built.rows++, real.containerLamp(...args)),
    statusText: (...args: Parameters<typeof real.statusText>) => (built.cells++, real.statusText(...args)),
  };
});
vi.mock("../../lib/leftovers", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../lib/leftovers")>();
  return { ...real, shortVolumeName: (...args: Parameters<typeof real.shortVolumeName>) => (built.volumeCells++, real.shortVolumeName(...args)) };
});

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

afterEach(() => {
  cleanup();
  // Undoes a test's frame width (jsdom has none of its own).
  delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
});
afterAll(() => vi.useRealTimers());

describe("render budgets", () => {
  it("renders no row of the Containers page for a stats sample, with 200 containers", async () => {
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
    // jsdom lays nothing out, so every table frame would be 0 px wide and the columns that can hide,
    // CPU and memory among them, would. A window's width shows them.
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get() { return (this as HTMLElement).classList.contains("table-frame") ? 1600 : 0; } });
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
    const cpu = () => document.querySelector("[data-live]")?.textContent;
    const firstReading = cpu();

    const [before, from] = [commits, last()];
    built.rows = 0;
    built.cells = 0;
    await run(6 * STATS_INTERVAL, 500);
    const made = calls().filter((c) => c.seq > from);
    const samples = made.filter((c) => c.cmd === "containers_stats").length;
    const lists = made.filter((c) => c.cmd === "containers_list").length;
    expect(samples).toBeGreaterThanOrEqual(5);
    // Each sample renders the CPU and memory cells whose figures changed, each on its own: React Aria
    // builds no row and fills in no row's cells again. A list refresh that brings the same containers
    // renders the page twice (its spinner showing, then gone) and no row either.
    expect(built.rows, `rows built for ${samples} stats samples and ${lists} list refreshes`).toBe(0);
    expect(built.cells, `rows whose cells were filled in again for ${samples} stats samples and ${lists} list refreshes`).toBe(0);
    expect(cpu(), "the CPU cells follow the samples").not.toBe(firstReading);
    const committed = commits - before;
    // The engine's status and the like also render the page now and then; that and React Aria's
    // second commit after a page render are why the bound is twice the samples and refreshes.
    const allowed = 2 * (samples + 2 * lists);
    expect(committed, `${committed} commits for ${samples} stats samples and ${lists} list refreshes; ${allowed} allowed`).toBeLessThanOrEqual(allowed);
    expect(committed, "The Containers page should show every sample").toBeGreaterThanOrEqual(samples);
  }, 60_000);

  // Selecting a row renders the page again, and React Aria's table with it; the rows it keeps are
  // the ones whose volume didn't change, so none of them builds its cells again.
  it("builds no volume row again when the Volumes page renders for a selection", async () => {
    const { VolumesPage } = await import("../../pages/Resources");
    const some: Volume[] = Array.from({ length: 100 }, (_, i) => ({ name: `${i.toString(16).padStart(4, "0")}${"ef".repeat(30)}`, driver: "local", mountpoint: `/var/lib/docker/volumes/${i}/_data`, createdAt: null }));
    handlers.volumes_list = () => later(some.map((v) => ({ ...v })), 300);
    render(
      <Providers entry="/volumes">
        <VolumesPage />
      </Providers>,
    );
    await run(2_000, 250);
    const rows = screen.getAllByRole("row");
    expect(rows).toHaveLength(101);
    built.volumeCells = 0;
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all volumes" }));
    await run(500);
    fireEvent.click(within(rows[4]).getByRole("checkbox"));
    await run(500);
    expect(screen.getByRole("toolbar").textContent).toContain("99 volumes selected");
    expect(built.volumeCells, "volume cells built again while selecting").toBe(0);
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
    // 200 rows are past the long-table threshold: the virtualizer loads, then shows the rows in view.
    await act(() => vi.dynamicImportSettled());
    await run(500);
    expect(screen.getByRole("grid", { name: "Volumes" }).getAttribute("aria-rowcount")).toBe("201");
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
    let commits = 0;
    // Commits from the first batch on; opening the tab (its first render, the saved queries and the
    // query's answer arriving) is counted apart.
    let opened = -1;
    const sources = [
      {
        id: "flood",
        name: "flood",
        state: "running" as const,
        // A live stream: it stays open after the last batch, as a quiet container's does.
        follow: (_tail: number, _job: string, onLines: (lines: LogLine[]) => void, view?: unknown) =>
          new Promise<void>(() => {
            const timer = setInterval(() => {
              if (opened < 0) opened = commits;
              onLines(feedLogView(view, Array.from({ length: PER_BATCH }, (_, i) => line(batches * PER_BATCH + i))));
              if (++batches === BATCHES) clearInterval(timer);
            }, BATCH_MS);
          }),
      },
    ];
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
    // Batches are rendered on the next frame, at most one commit each: following them to the newest
    // writes the scroll position without rendering. The stream going live is one more, and so is
    // the query's answer arriving. A commit per line would be a hundred times that.
    const streaming = commits - opened;
    const allowed = BATCHES + 1 + (query ? 1 : 0);
    expect(streaming, `${streaming} commits for ${BATCHES} batches of ${PER_BATCH} lines, and ${opened} opening the tab`).toBeLessThanOrEqual(allowed);
    expect(streaming, "The log viewer should show the stream as it arrives").toBeGreaterThanOrEqual(BATCHES / 2);
  }, 60_000);

  // Each new line is a new row at the bottom: the rows already on screen, the query field, the
  // saved queries and the rest of the toolbar stay as they are; only the level counts change. At
  // 50,000 lines (the default cap) each new line also drops the oldest, moving every row up.
  it.each([1_000, 50_000])("renders only the new row for each line it follows, with %i lines held", async (held) => {
    const { Logs } = await import("../../components/LogViewer");
    const start = Date.UTC(2026, 11, 21, 16, 30);
    const line = (n: number): LogLine => ({ stream: "stdout", timestamp: new Date(start + n).toISOString(), text: `INFO worker handled job ${n} in ${n % 300} ms`, level: "info" });
    let next = 0;
    let send: (lines: LogLine[]) => void = () => undefined;
    const sources = [
      {
        id: "steady",
        name: "steady",
        state: "running" as const,
        follow: (_tail: number, _job: string, onLines: (lines: LogLine[]) => void, view?: unknown) =>
          new Promise<void>(() => {
            send = (lines) => onLines(feedLogView(view, lines));
          }),
      },
    ];
    let commits = 0;
    render(
      <Providers>
        <Profiler id="logs" onRender={() => void commits++}>
          <Logs sources={sources} label="steady" initialTail={1_000} emptyText="No logs yet." saved={{ kind: "container", name: "steady" }} />
        </Profiler>
      </Providers>,
    );
    await run(500);
    // What the tab holds before it follows, in the backend's batches of 5,000.
    for (let sent = 0; sent < held; sent += 5_000) {
      send(Array.from({ length: Math.min(5_000, held - sent) }, () => line(next++)));
      await run(100);
    }
    await run(1_000);
    expect(document.querySelector(".logs-foot")?.textContent).toContain(`${held.toLocaleString("en-US")} lines`);

    const LINES = 30;
    const before = commits;
    renders.clear();
    for (let i = 0; i < LINES; i++) {
      send([line(next++)]);
      await run(1_000);
    }
    expect(document.body.textContent, "the newest line is on screen").toContain(`worker handled job ${next - 1} `);
    const rowRenders = renders.get("LogRow") ?? 0;
    const rendered = [...renders].map(([name, n]) => `${name} ×${n}`).join(", ");
    expect(rowRenders, `${rowRenders} row renders for ${LINES} lines. Rendered: ${rendered}`).toBe(LINES);
    expect(renders.get("QueryField") ?? 0, "the query field").toBe(0);
    expect(renders.get("SavedQueries") ?? 0, "the saved queries").toBe(0);
    expect(renders.get("LogActions") ?? 0, "Summary, Copy and Clear").toBe(0);
    expect(renders.get("ErrorNav") ?? 0, "the error buttons").toBe(0);
    expect(renders.get("LevelFilterControl") ?? 0, "the level filter, besides its counts").toBe(0);
    expect(renders.get("LevelCount") ?? 0, "the level counts").toBeLessThanOrEqual(4 * LINES);
    expect(commits - before, `${commits - before} commits for ${LINES} lines. Rendered: ${rendered}`).toBeLessThanOrEqual(LINES);
  }, 120_000);
});
