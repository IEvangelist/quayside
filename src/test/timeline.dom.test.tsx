// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Feature, FeaturesView } from "../lib/features";
import { switchLanguage } from "../lib/i18n";
import { pseudo } from "../lib/pseudo";
import type { TimelineActor, TimelineEntry, TimelinePage, TimelineStatus } from "../lib/timeline";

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
  useEngine: () => ({ engines: [{ kind: "docker", displayName: "Docker Engine" }], active: { kind: "docker", generation: 1 } }),
}));

let features: FeaturesView;
let page: TimelinePage;
let status: TimelineStatus;
const call = vi.fn(async (command: string, args?: Record<string, unknown>) => {
  switch (command) {
    case "features_list":
      return features;
    case "features_set":
      features = { ...features, features: features.features.map((f) => (f.id === args?.id ? { ...f, on: Boolean(args?.on), active: Boolean(args?.on) } : f)) };
      return features;
    case "timeline_list":
      return page;
    case "timeline_status":
      return status;
    case "timeline_clear":
      status = { ...status, bytes: 0, files: 0 };
      return status;
    default:
      throw { code: "invalidInput", message: `No fixture for ${command}`, detail: null };
  }
});
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), call }));

const { TimelinePanel } = await import("../components/Timeline");
const { LabsFlag } = await import("../components/Labs");
const { useFeatures } = await import("../lib/features");

/** The change timeline's row in Labs, following the list as Settings does. */
function TimelineFlag() {
  const feature = useFeatures().data?.features.find((f) => f.id === "change-timeline");
  return feature ? <LabsFlag feature={feature} /> : null;
}

const MIN = 60_000;
const YOU: TimelineActor = { kind: "you" };
const ENGINE: TimelineActor = { kind: "engine" };
/** The container Apply Changes replaced, and the one there now. */
const OLD = "b".repeat(12);
const NOW_ID = "c".repeat(64);

const flag = (over: Partial<Feature> = {}): Feature => ({
  id: "change-timeline",
  title: "Change timeline",
  summary: "Records engine events and Quayside's own actions, so apps and containers show what changed, when and who did it.",
  effects: [{ kind: "writes", text: "Keeps up to 5 MB per app or container in Quayside's data folder, for 30 days" }],
  docs: "app-details#timeline",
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

/** shop's worker, recreated with new settings, then crashing three times; api unhealthy since. */
function story(): TimelineEntry[] {
  const now = Date.now();
  const at = (minutesAgo: number) => now - minutesAgo * MIN;
  const worker = { app: "shop", service: "worker", container: "shop-worker-1", containerId: OLD };
  const crash = (m: number): TimelineEntry[] => [
    { ...worker, at: at(m - 0.2), kind: "start", by: ENGINE, title: "Started", outcome: "ok" },
    { ...worker, at: at(m), kind: "die", by: ENGINE, title: "Killed (exit code 137)", outcome: "warn", detail: { exitCode: 137 } },
    { ...worker, at: at(m + 0.01), kind: "oom", by: ENGINE, title: "Ran out of memory", outcome: "failed" },
  ];
  return [
    { at: at(5), kind: "health", by: ENGINE, title: "Became unhealthy", outcome: "failed", detail: { health: "unhealthy" }, app: "shop", service: "api", container: "shop-api-1", containerId: "a".repeat(12) },
    ...crash(10),
    ...crash(12),
    ...crash(14),
    { ...worker, at: at(15.9), kind: "start", by: YOU, title: "Started", cause: "a1", outcome: "ok" },
    {
      at: at(16),
      kind: "apply",
      by: YOU,
      title: "Recreated worker",
      id: "a1",
      app: "shop",
      outcome: "ok",
      tookMs: 3_800,
      detail: { services: [{ service: "worker", container: "shop-worker-1", change: "recreated", why: "its settings changed" }], kept: 4 },
    },
  ];
}

function wrap(children: ReactNode) {
  return (
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>{children}</MemoryRouter>
    </QueryClientProvider>
  );
}

function showShop() {
  render(wrap(<TimelinePanel subject={{ kind: "app", name: "shop" }} file={null} live={[{ name: "shop-worker-1", id: NOW_ID }]} diagnose={() => null} />));
}

const reads = () => call.mock.calls.filter(([command]) => command === "timeline_list").length;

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
  features = { features: [flag()], environment: null };
  page = { entries: story(), more: false, bytes: 4_096, periods: [{ from: Date.now() - 60 * MIN, to: null }] };
  status = { on: true, bytes: 20_480, files: 6, periods: page.periods };
});
afterEach(cleanup);

describe("the Timeline tab", () => {
  it("with the flag off, says what turning it on records and reads nothing", async () => {
    features = { features: [flag({ on: false, active: false, confirmed: false })], environment: null };
    status = { on: false, bytes: 0, files: 0, periods: [] };
    showShop();
    expect(await screen.findByRole("heading", { name: "The change timeline is off" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Turn On in Labs" })).toBeTruthy();
    expect(reads()).toBe(0);
  });

  it("locked off by policy, says so without a way to turn it on", async () => {
    features = { features: [flag({ on: false, active: false, lock: { by: "policy", rule: "off", source: "HKLM\\SOFTWARE\\Policies\\Quayside" } })], environment: null };
    showShop();
    expect(await screen.findByRole("heading", { name: "Your organization turned off the change timeline" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Turn On in Labs" })).toBeNull();
    expect(reads()).toBe(0);
  });

  it("while off, offers to delete what it still keeps, after asking", async () => {
    const user = userEvent.setup();
    features = { features: [flag({ on: false, active: false })], environment: null };
    showShop();
    expect(await screen.findByText(/Quayside still keeps .+ it recorded for 6 apps and containers while the timeline was on/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Delete Recorded Changes…" }));
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Delete recorded changes?" }));
    expect(call).toHaveBeenCalledWith("timeline_clear", { engine: null, subject: null });
    await waitFor(() => expect(screen.queryByText(/Quayside still keeps/)).toBeNull());
  });

  it("folds an action's events and a crash loop, and a problem leads to the change before it", async () => {
    const user = userEvent.setup();
    showShop();
    const apply = await screen.findByRole("button", { name: "Recreated worker" });
    expect(screen.getByText("1 engine event")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Crashed and restarted 3 times/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Killed/ })).toBeNull();
    expect(screen.getByRole("button", { name: /^11 min after Recreated worker/ })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: /^2 min after Recreated worker/ }));
    await waitFor(() => expect(apply.getAttribute("aria-expanded")).toBe("true"));
    await waitFor(() => expect(document.activeElement).toBe(apply));
    expect(screen.getByText("because its settings changed")).toBeTruthy();
    expect(screen.getByText("What the engine reported")).toBeTruthy();
  });

  it("clears the filters when the change a problem points at is hidden", async () => {
    const user = userEvent.setup();
    showShop();
    await user.click(await screen.findByRole("radio", { name: "Problems" }));
    expect(screen.queryByRole("button", { name: "Recreated worker" })).toBeNull();
    await user.click(screen.getByRole("button", { name: /^11 min after Recreated worker/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Recreated worker" }).getAttribute("aria-expanded")).toBe("true"));
    expect(screen.getByRole("radio", { name: "All" }).getAttribute("aria-checked")).toBe("true");
  });

  it("says why there are no logs around a container Apply Changes replaced since", async () => {
    const user = userEvent.setup();
    showShop();
    await user.click(await screen.findByRole("button", { name: /^Crashed and restarted 3 times/ }));
    expect((screen.getByRole("button", { name: "Logs Around the Last Crash" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("shop-worker-1 was recreated since, so these logs went with the container it replaced.")).toBeTruthy();
  });

  it("reads again when the backend says this timeline changed, and not for another", async () => {
    showShop();
    await screen.findByRole("button", { name: "Recreated worker" });
    expect(reads()).toBe(1);
    act(() => listeners.get("timeline://changed")!({ payload: { engine: "docker", subjects: [{ kind: "app", name: "blog" }] } }));
    act(() => listeners.get("timeline://changed")!({ payload: { engine: "podman", subjects: [{ kind: "app", name: "shop" }] } }));
    await new Promise((r) => setTimeout(r, 50));
    expect(reads()).toBe(1);
    act(() => listeners.get("timeline://changed")!({ payload: { engine: "docker", subjects: [{ kind: "app", name: "shop" }] } }));
    await waitFor(() => expect(reads()).toBe(2));
  });

  it("clears one timeline after asking", async () => {
    const user = userEvent.setup();
    showShop();
    await user.click(await screen.findByRole("button", { name: "Clear…" }));
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Clear shop's timeline?" }));
    expect(call).toHaveBeenCalledWith("timeline_clear", { engine: "docker", subject: { kind: "app", name: "shop" } });
  });

  it("shows its days and who did each change in a new language without a reload", async () => {
    showShop();
    await screen.findByRole("button", { name: "Recreated worker" });
    expect(screen.getByRole("heading", { name: "Today" })).toBeTruthy();
    try {
      await act(() => switchLanguage("pseudo"));
      // The days are worked out in a memo, so it has to work them out again for the new language.
      expect(screen.getByRole("heading", { name: pseudo("Today") })).toBeTruthy();
      expect(screen.queryByRole("heading", { name: "Today" })).toBeNull();
      // The entry's title is the backend's, and reads as it's written inside the sentence.
      expect(screen.getAllByRole("button", { name: /Recreated worker/ }).some((b) => (b.textContent ?? "").startsWith("["))).toBe(true);
    } finally {
      await act(() => switchLanguage("en"));
    }
  });
});

describe("Labs", () => {
  it("offers to delete what the change timeline kept when it goes off, with Keep It focused", async () => {
    const user = userEvent.setup();
    render(wrap(<TimelineFlag />));
    await user.click(await screen.findByRole("switch", { name: "Change timeline" }));
    expect(call).toHaveBeenCalledWith("features_set", { id: "change-timeline", on: false });
    const card = await screen.findByRole("group", { name: "Delete what it recorded?" });
    expect(card.textContent).toMatch(/Quayside still keeps .+ it recorded for 6 apps and containers/);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Keep It" })));
    await user.click(screen.getByRole("button", { name: "Delete Recorded Changes" }));
    expect(call).toHaveBeenCalledWith("timeline_clear", { engine: null, subject: null });
    await waitFor(() => expect(screen.queryByRole("group", { name: "Delete what it recorded?" })).toBeNull());
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Deleted the recorded changes" }), "info");
  });

  it("says when it kept nothing", async () => {
    const user = userEvent.setup();
    status = { on: false, bytes: 0, files: 0, periods: [] };
    render(wrap(<TimelineFlag />));
    await user.click(await screen.findByRole("switch", { name: "Change timeline" }));
    expect(await screen.findByText("Recording stopped. The change timeline kept nothing, so there's nothing to delete.")).toBeTruthy();
  });
});
