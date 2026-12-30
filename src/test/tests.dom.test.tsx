// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Feature, FeaturesView } from "../lib/features";
import type { SessionDetail, SessionView, TestsView } from "../lib/tests";

const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(event, handler);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
const notify = vi.fn();
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify }) }));
const confirm = vi.fn(async () => true);
vi.mock("../lib/ui", async (original) => ({ ...(await original<typeof import("../lib/ui")>()), useUi: () => ({ confirm }) }));
vi.mock("../lib/engine", async (original) => ({
  ...(await original<typeof import("../lib/engine")>()),
  useActiveKind: () => "docker",
  useActiveKindOrNull: () => "docker",
  useEngine: () => ({ engines: [{ kind: "docker", displayName: "Docker Engine" }], active: { kind: "docker", generation: 1 }, activeInfo: { kind: "docker", displayName: "Docker Engine" } }),
}));

const MIN = 60_000;
const NOW = Date.now();
const ORDERS = "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c";
const CATALOG = "4b1f0e2d-7c3a-4d5e-9f10-2a3b4c5d6e7f";

const session = (over: Partial<SessionView>): SessionView => ({
  id: ORDERS,
  engine: "docker",
  lang: "java",
  version: "1.21.3",
  folder: "C:\\Users\\dev\\src\\orders",
  distro: null,
  started: NOW - 2 * MIN,
  lastSeen: NOW,
  ended: null,
  outcome: "running",
  requests: 212,
  containers: 2,
  left: 2,
  ryuk: true,
  held: 0,
  ryukHeld: false,
  released: false,
  images: ["postgres:17-alpine", "confluentinc/cp-kafka:7.6.1"],
  ...over,
});

const orders = (over: Partial<SessionView> = {}) => session(over);
const catalog = session({ id: CATALOG, lang: "python", version: "4.8.2", folder: "/home/dev/src/catalog-api", started: NOW - 26 * 60 * MIN, lastSeen: NOW - 25 * 60 * MIN, ended: NOW - 25 * 60 * MIN, outcome: "leftBehind", containers: 1, left: 1, ryuk: false, images: ["mongo:7"] });

const flag = (over: Partial<Feature> = {}): Feature => ({
  id: "testcontainers-control",
  title: "Keep test containers and stable ports",
  summary: "Holds back removals from test runs so you can look inside, and gives containers fixed loopback ports you pick.",
  effects: [{ kind: "changes", text: "Holds back removals from test runs until you release them" }],
  docs: "testcontainers",
  restart: false,
  shipped: true,
  on: true,
  active: true,
  hidden: false,
  lock: null,
  available: true,
  reason: null,
  confirmed: true,
  ...over,
});

let features: FeaturesView;
let view: TestsView;
let detail: SessionDetail;
/** testcontainers.json can't be read: every read of the history fails. */
let unreadable = false;
/** OpenTelemetry export can open a trace in a dashboard. */
let canOpen = false;
/** Open Trace goes to the Aspire dashboard Quayside runs, in this state. */
let dashboard: "running" | "stopped" | null = null;
const dashboardStatus = vi.fn(async () => ({ state: dashboard, image: "", url: "" }));
const otelOpen = vi.fn(async (_traceId: string | null, _spanId: string | null) => {});
const call = vi.fn(async (command: string, args?: Record<string, unknown>) => {
  switch (command) {
    case "features_list":
      return features;
    case "tests_list":
    case "tests_check":
      if (unreadable) throw { code: "io", message: "Quayside couldn't read testcontainers.json.", detail: null };
      return view;
    case "tests_session":
      if (args?.id !== detail.id) throw { code: "notFound", message: "No test session with that ID.", detail: null };
      return detail;
    case "tests_release":
      view = { ...view, held: 0, sessions: view.sessions.map((s) => (args?.id == null || s.id === args.id ? { ...s, held: 0, ryukHeld: false, released: true } : s)) };
      return view;
    case "tests_settings_set":
      view = { ...view, record: typeof args?.record === "boolean" ? args.record : view.record };
      return view;
    case "tests_remove_leftovers":
      view = { ...view, sessions: view.sessions.map((s) => (s.id === args?.id ? { ...s, left: 0, outcome: "cleanedUp" } : s)) };
      return view;
    default:
      throw { code: "invalidInput", message: `No fixture for ${command}`, detail: null };
  }
});
vi.mock("../lib/api", async (original) => {
  const real = await original<typeof import("../lib/api")>();
  return { ...real, call, api: { ...real.api, otelOpen, dashboardStatus } };
});
const otelStatus = vi.fn(() => ({ data: { canOpen, settings: { dashboard: dashboard !== null } } }));
vi.mock("../lib/otel", async (original) => ({ ...(await original<typeof import("../lib/otel")>()), useOtelStatus: otelStatus }));

const { TestsPage, TestSessionPage } = await import("../pages/Tests");

function Where() {
  const at = useLocation();
  return <output data-testid="where">{at.pathname + at.search}</output>;
}

function show(at: string) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[at]}>
        <Routes>
          <Route path="/tests" element={<TestsPage />} />
          <Route path="/tests/:id" element={<TestSessionPage />} />
          <Route path="*" element={null} />
        </Routes>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const calls = (command: string) => call.mock.calls.filter(([c]) => c === command);

beforeAll(() => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
  Element.prototype.scrollIntoView = () => {};
});

beforeEach(() => {
  call.mockClear();
  notify.mockClear();
  confirm.mockClear();
  unreadable = false;
  canOpen = false;
  dashboard = null;
  features = { features: [flag()], environment: null };
  view = { record: true, keep: false, keeping: false, labs: true, here: true, held: 0, sessions: [orders(), catalog], stablePorts: [], now: NOW };
  detail = { ...orders(), lanes: [], holds: [], bindings: [], now: NOW };
});
afterEach(cleanup);

describe("the Tests page", () => {
  it("lists each run, asks the active engine once as it opens, and opens a session", async () => {
    show("/tests");
    const table = await screen.findByRole("grid", { name: "Test sessions" });
    expect(within(table).getByRole("rowheader", { name: /orders/ })).toBeTruthy();
    expect(within(table).getByText("Running")).toBeTruthy();
    await waitFor(() => expect(calls("tests_check")).toEqual([["tests_check", { engine: "docker" }]]));

    await userEvent.click(within(table).getByText("Left behind"));
    expect(screen.getByTestId("where").textContent).toBe(`/tests/${CATALOG}`);
  });

  it("reads again when the backend says sessions changed, and never on a timer", async () => {
    show("/tests");
    await screen.findByRole("grid", { name: "Test sessions" });
    await waitFor(() => expect(listeners.has("tests://changed")).toBe(true));
    const before = calls("tests_list").length;
    view = { ...view, sessions: [orders({ ended: NOW, outcome: "finished", left: 0 }), catalog] };
    await act(async () => listeners.get("tests://changed")!({ payload: null }));
    await waitFor(() => expect(calls("tests_list").length).toBe(before + 1));
    expect(await screen.findByText("Finished")).toBeTruthy();
  });

  it("sends Keep Containers to Labs while its flag is off", async () => {
    features = { features: [flag({ on: false, active: false, confirmed: false })], environment: null };
    view = { ...view, labs: false };
    show("/tests");
    await userEvent.click(await screen.findByRole("button", { name: "Turn On in Labs" }));
    expect(screen.getByTestId("where").textContent).toBe("/settings?section=labs&confirm=testcontainers-control");
  });

  it("says how many removals Keep Containers holds, and Release All lets them go", async () => {
    view = { ...view, keep: true, keeping: true, held: 1, sessions: [orders({ held: 1, ryukHeld: true }), catalog] };
    show("/tests");
    expect(await screen.findByText("1 removal held. The tests wait until you release them.")).toBeTruthy();
    expect(screen.getByText("1 removal held · Ryuk waits")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Release All" }));
    await waitFor(() => expect(calls("tests_release")).toEqual([["tests_release", { id: null }]]));
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Released every test session" }), "info");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Release All" })).toBeNull());
  });

  it("turns recording back on from its banner", async () => {
    view = { ...view, record: false };
    show("/tests");
    await userEvent.click(await screen.findByRole("button", { name: "Turn On Recording" }));
    await waitFor(() => expect(calls("tests_settings_set")).toEqual([["tests_settings_set", { record: true, keep: null }]]));
    await waitFor(() => expect(screen.queryByText("Quayside isn't recording test sessions")).toBeNull());
  });

  it("shows its own error when the history can't be read", async () => {
    unreadable = true;
    show("/tests");
    expect(await screen.findByText("Couldn't read the test sessions")).toBeTruthy();
    expect(screen.getByText("Quayside couldn't read testcontainers.json.")).toBeTruthy();
    expect(notify, "the check as the page opens stays quiet").not.toHaveBeenCalled();
  });
});

describe("a test session", () => {
  it("names what Keep Containers holds and releases only this session", async () => {
    detail = {
      ...orders({ held: 1, ryukHeld: true }),
      lanes: [
        { id: "r".repeat(64), ryuk: true, image: "testcontainers/ryuk:0.11.0", created: NOW - 2 * MIN, started: NOW - 2 * MIN + 400 },
        { id: "p".repeat(64), name: "silly_hopper", image: "postgres:17-alpine", created: NOW - 2 * MIN + 600, started: NOW - 2 * MIN + 900, ready: NOW - 2 * MIN + 4_100, readyBy: "healthCheck", ports: [{ port: 5432, protocol: "tcp", hostPort: 32_768 }] },
      ],
      holds: [{ container: "p".repeat(64), name: "silly_hopper", op: "stop", at: NOW - 10_000, waiting: true }],
      bindings: [],
      now: NOW,
    };
    view = { ...view, keep: true, keeping: true, held: 1, sessions: [detail, catalog] };
    show(`/tests/${ORDERS}`);
    const held = await screen.findByRole("list", { name: "Held removals" });
    expect(within(held).getByText(/the tests wait for it/).closest("li")!.textContent).toBe("Stop silly_hopper · the tests wait for it");
    expect(screen.getByText("silly_hopper, postgres:17-alpine: created at 0.6 s, started at 0.9 s, healthy at 4.1 s, still there.")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Release" }));
    await waitFor(() => expect(calls("tests_release")).toEqual([["tests_release", { id: ORDERS }]]));
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Released orders" }), "info");
  });

  it("asks before removing what a run left behind", async () => {
    detail = { ...catalog, lanes: [{ id: "m".repeat(64), name: "eager_turing", image: "mongo:7", created: catalog.started, started: catalog.started + 500 }], holds: [], bindings: [], now: NOW };
    show(`/tests/${CATALOG}`);
    expect(await screen.findByText("1 container left behind")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Remove Leftovers…" }));
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Remove what catalog-api left behind?", confirmLabel: "Remove Leftovers" }));
    await waitFor(() => expect(calls("tests_remove_leftovers")).toEqual([["tests_remove_leftovers", { id: CATALOG }]]));
  });

  it("says when a session is no longer in the history", async () => {
    show("/tests/gone");
    expect(await screen.findByText("This session is no longer in the history")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Back to Tests" }));
    expect(screen.getByTestId("where").textContent).toBe("/tests");
  });

  it("shows the trace each container was created in, to copy and open in the dashboard", async () => {
    canOpen = true;
    detail = {
      ...orders(),
      lanes: [
        { id: "d".repeat(64), name: "orders-db", image: "postgres:17-alpine", created: NOW - MIN, started: NOW - MIN + 500, traceId: "4bf92f3577b34da6a3ce929d0e0e4736" },
        { id: "c".repeat(64), name: "orders-cache", image: "redis:8-alpine", created: NOW - MIN, started: NOW - MIN + 400 },
      ],
      holds: [],
      bindings: [],
      now: NOW,
    };
    show(`/tests/${ORDERS}`);
    expect(await screen.findByRole("columnheader", { name: "Trace" })).toBeTruthy();
    const db = screen.getByRole("rowheader", { name: "orders-db" }).closest("tr")!;
    expect(within(db).getByText("4bf92f3577b34da6a3ce929d0e0e4736").getAttribute("title")).toBe("4bf92f3577b34da6a3ce929d0e0e4736");
    expect(within(db).getByRole("button", { name: "Copy trace ID" })).toBeTruthy();
    const cache = screen.getByRole("rowheader", { name: "orders-cache" }).closest("tr")!;
    expect(within(cache).queryByRole("button", { name: "Copy trace ID" })).toBeNull();
    await userEvent.click(await within(db).findByRole("button", { name: "Open trace in the dashboard" }));
    await waitFor(() => expect(otelOpen).toHaveBeenCalledWith("4bf92f3577b34da6a3ce929d0e0e4736", null));
  });

  it("offers the Aspire dashboard only while it's running", async () => {
    canOpen = true;
    dashboard = "stopped";
    detail = {
      ...orders(),
      lanes: [{ id: "d".repeat(64), name: "orders-db", image: "postgres:17-alpine", created: NOW - MIN, started: NOW - MIN + 500, traceId: "4bf92f3577b34da6a3ce929d0e0e4736" }],
      holds: [],
      bindings: [],
      now: NOW,
    };
    show(`/tests/${ORDERS}`);
    const db = (await screen.findByRole("rowheader", { name: "orders-db" })).closest("tr")!;
    await waitFor(() => expect(dashboardStatus).toHaveBeenCalledWith("docker"));
    expect(within(db).getByRole("button", { name: "Copy trace ID" })).toBeTruthy();
    expect(within(db).queryByRole("button", { name: "Open trace in the dashboard" })).toBeNull();
    cleanup();

    dashboard = "running";
    show(`/tests/${ORDERS}`);
    expect(await screen.findByRole("button", { name: "Open trace in the dashboard" })).toBeTruthy();
  });

  it("leaves the trace out of a run whose client sent none, and Open out while nothing can show it", async () => {
    detail = { ...orders(), lanes: [{ id: "c".repeat(64), name: "orders-cache", image: "redis:8-alpine", created: NOW - MIN, started: NOW - MIN + 400 }], holds: [], bindings: [], now: NOW };
    show(`/tests/${ORDERS}`);
    await screen.findByRole("rowheader", { name: "orders-cache" });
    expect(screen.queryByRole("columnheader", { name: "Trace" })).toBeNull();

    cleanup();
    detail = { ...detail, lanes: [{ ...detail.lanes[0], traceId: "4bf92f3577b34da6a3ce929d0e0e4736" }] };
    show(`/tests/${ORDERS}`);
    expect(await screen.findByRole("button", { name: "Copy trace ID" })).toBeTruthy();
    expect(otelStatus).toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Open trace in the dashboard" })).toBeNull();
  });
});
