// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks, type IpcCall } from "../../demo/fixtures/mock";
import { recordCall } from "../../demo/fixtures/more";
import type { Call } from "../lib/diagnostics";

/** Every render of a call log row reads its result once, so counting the reads counts the renders. */
const rows = vi.hoisted(() => ({ rendered: 0 }));
vi.mock("../components/calls", async (original) => {
  const actual = await original<typeof import("../components/calls")>();
  return {
    ...actual,
    outcomeLabel: (c: Call) => {
      rows.rendered++;
      return actual.outcomeLabel(c);
    },
  };
});

const noop = () => {};
vi.mock("../lib/ui", async (original) => ({
  ...(await original<typeof import("../lib/ui")>()),
  useUi: () => ({ confirm: async () => true, openPull: noop, setPaletteOpen: noop, setActivityOpen: noop, toggleSidebar: noop, openSignIn: noop, openBuild: noop, setShortcutsOpen: noop }),
}));

const { DiagnosticsPage } = await import("../pages/Diagnostics");
const { RecentLog } = await import("../components/RecentLog");
const { ActivityProvider } = await import("../lib/activity");
const { EngineProvider, useEngine } = await import("../lib/engine");
const { PreferencesProvider } = await import("../lib/preferences");
const { pauseLiveUpdates, resumeLiveUpdates, setWindowAway } = await import("../lib/liveUpdates");
const { CALL_LOG_INTERVAL, LIVE_INTERVAL, mergeCalls, RECENT_LOG_INTERVAL } = await import("../lib/diagnostics");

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
  installMocks({ log: true });
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
  act(() => {
    resumeLiveUpdates();
    setWindowAway(false);
  });
});

afterAll(() => {
  vi.useRealTimers();
});

/** Every read of the log finds a new call, as a busy Quayside's would. */
function busy() {
  handlers.diagnostics_calls = (a) => {
    recordCall({ at: Date.now(), kind: "command", operation: "wslc container list", detail: "wslc.exe container list --all --format json", durationMs: 90, outcome: "ok", status: "0", error: null });
    return original.diagnostics_calls(a);
  };
}

/** Lets `ms` of time pass, a second at a time, so each read's answer lands before the next. */
async function pass(ms: number) {
  for (let left = ms; left > 0; left -= 1000) {
    await act(() => vi.advanceTimersByTimeAsync(Math.min(1000, left)));
  }
}

const ipc = (): IpcCall[] => window.__quaysideIpc ?? [];
const mark = () => ipc().at(-1)?.seq ?? 0;
const reads = (since: number) => ipc().filter((c) => c.seq > since && c.cmd === "diagnostics_calls").length;
const showNew = () => screen.queryByRole("button", { name: /^Show \d+ New$/ });

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <DiagnosticsPage /> : null;
}

function wrap(children: ReactNode, route: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <main id="main">{children}</main>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

async function callLog() {
  wrap(<Connected />, "/diagnostics?tab=calls");
  await pass(5000);
  const table = screen.getByRole("table", { name: "Call log" });
  expect(within(table).getAllByRole("row").length).toBeGreaterThan(10);
  return table;
}

describe("the call log", () => {
  // B2: with Live on, the log set what it held on every render, and looped until React stopped it.
  it("turns Live on and off without crashing, and holds still again once it's off", async () => {
    busy();
    await callLog();
    fireEvent.click(screen.getByRole("switch", { name: "Live" }));
    await pass(5000);
    expect(screen.getByRole("switch", { name: "Live" })).toHaveProperty("checked", true);
    expect(screen.getByRole("table", { name: "Call log" })).toBeTruthy();
    expect(showNew(), "Live shows new calls as they come").toBeNull();

    fireEvent.click(screen.getByRole("switch", { name: "Live" }));
    await pass(1000);
    const first = screen.getAllByRole("row")[1].textContent;
    await pass(10_000);
    expect(screen.getAllByRole("row")[1].textContent, "new calls wait").toBe(first);
    fireEvent.click(showNew()!);
    await act(async () => {});
    expect(showNew(), "showing them takes them in").toBeNull();
    expect(screen.getAllByRole("row")[1].textContent).not.toBe(first);
  });

  // W12: every read of the log rendered all fifty rows again, even while they held still.
  it("renders no row while new calls wait, and reads the log every few seconds unless Live is on", async () => {
    busy();
    await callLog();
    rows.rendered = 0;
    let from = mark();
    await pass(30_000);
    expect(showNew(), "new calls arrived").toBeTruthy();
    expect(rows.rendered, "but no row rendered again").toBe(0);
    expect(reads(from)).toBeLessThanOrEqual(30_000 / CALL_LOG_INTERVAL);
    expect(reads(from)).toBeGreaterThanOrEqual(30_000 / CALL_LOG_INTERVAL - 1);

    fireEvent.click(screen.getByRole("switch", { name: "Live" }));
    await pass(1000);
    from = mark();
    await pass(10_000);
    expect(reads(from), "Live reads every second").toBeGreaterThanOrEqual(10_000 / LIVE_INTERVAL - 1);
  });

  // The demo exports metrics, so its log holds what metrics export read itself (features/retro-diagnostics.ts).
  it("marks a call Quayside made in the background, and finds it by that word", async () => {
    await callLog();
    fireEvent.change(screen.getByRole("searchbox", { name: "Filter calls" }), { target: { value: "background" } });
    await pass(1000);
    const table = screen.getByRole("table", { name: "Call log" });
    const found = within(table).getAllByRole("row").slice(1);
    expect(found.length).toBeGreaterThan(1);
    expect(found.every((row) => row.querySelector(".diag-background")), "every call it finds is a background one").toBe(true);
    const call = within(table).getAllByRole("button", { name: /wslc volume list/ })[0];
    expect(call.textContent, "read as one phrase").toBe("wslc volume list, Background");
    expect(call.querySelector(".diag-background")?.getAttribute("title")).toMatch(/on its own/);
  });
});

describe("the status bar's recent log", () => {
  // W11: it read the log every 4 seconds from start to quit, in the tray and while paused too.
  it("reads every 15 seconds while closed, and not at all while away or paused", async () => {
    wrap(<RecentLog />, "/containers");
    await pass(2000);
    let from = mark();
    await pass(60_000);
    expect(reads(from)).toBeLessThanOrEqual(60_000 / RECENT_LOG_INTERVAL);
    expect(reads(from)).toBeGreaterThanOrEqual(60_000 / RECENT_LOG_INTERVAL - 1);

    act(() => setWindowAway(true));
    from = mark();
    await pass(60_000);
    expect(reads(from), "in the tray or minimized").toBe(0);
    act(() => setWindowAway(false));
    from = mark();
    await pass(1000);
    expect(reads(from), "coming back reads at once").toBe(1);

    act(() => pauseLiveUpdates());
    from = mark();
    await pass(60_000);
    expect(reads(from), "with live updates paused").toBe(0);
    act(() => resumeLiveUpdates());
    from = mark();
    await pass(1000);
    expect(reads(from), "resuming reads at once").toBe(1);

    fireEvent.click(screen.getByRole("button", { name: /^Recent log/ }));
    await pass(1000);
    from = mark();
    await pass(30_000);
    expect(reads(from), "open, it reads as often as Diagnostics").toBeGreaterThanOrEqual(30_000 / CALL_LOG_INTERVAL - 1);
  });
});

describe("merging new calls", () => {
  const call = (id: number, at: number): Call => ({ id, at, kind: "command", operation: "x", detail: "x", durationMs: 1, outcome: "ok", status: null, error: null });

  it("keeps the log in start order, and keeps only the newest past its capacity", () => {
    const held = [call(1, 10), call(2, 20), call(3, 30)];
    // A stream that started long ago is recorded when it ends, so it arrives late.
    const merged = mergeCalls(held, [call(5, 40), call(4, 15)]);
    expect(merged.map((c) => c.id)).toEqual([1, 4, 2, 3, 5]);
    expect(held.map((c) => c.id), "what was held isn't changed").toEqual([1, 2, 3]);
    expect(mergeCalls(held, [call(4, 30)]).map((c) => c.id), "a tie goes after what's held").toEqual([1, 2, 3, 4]);
    expect(mergeCalls(held, [call(4, 5), call(5, 50)], 3).map((c) => c.id)).toEqual([2, 3, 5]);
  });
});
