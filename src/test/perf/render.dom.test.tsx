// @vitest-environment jsdom
/**
 * Render budgets from docs/performance.md: a stats sample renders no row of the Containers page with
 * 200 containers, only its CPU and memory cells; a page that renders again for something its rows
 * don't show renders none of them; the log viewer taking 1,000 lines a second commits at most once
 * per batch the backend sends (it sends one every 100 ms); and the Volumes page with 200 volumes
 * doesn't commit at all while a confirmation opens over it.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { Profiler, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Handler } from "../../../demo/fixtures/handlers";
import type { Container, ContainerStats, LogLine, Volume } from "../../lib/api";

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
  await Promise.all([import("../../pages/Containers"), import("../../components/LogViewer")]);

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
