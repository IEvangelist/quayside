import { QueryClient } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppModel, Container, DiskUsage, Preflight } from "../lib/api";
import {
  attention,
  dismissInsight,
  DISMISSED_KEY,
  insightsNow,
  isInsight,
  partition,
  reloadDismissed,
  restoreInsight,
  setInsights,
  snoozeInsight,
  SNOOZE_MS,
  topInsightFor,
  type Insight,
} from "../lib/insights";
import { insightRequest } from "../lib/insightActions";
import { observe } from "../lib/insightsRunner";

const openAssist = vi.hoisted(() => vi.fn());
vi.mock("../lib/ai", async (original) => ({ ...(await original<typeof import("../lib/ai")>()), openAssist }));

const { fixWithAi, InsightsView } = await import("../components/Insights");

const NOW = Date.UTC(2026, 11, 19, 12);

const loop: Insight = {
  id: "restartLoop:api",
  kind: "restartLoop",
  severity: "problem",
  subject: { kind: "container", id: "abc123abc123abc123", name: "api" },
  title: "api keeps restarting",
  detail: "api exits soon after it starts. It has exited 4 times in the last 10 minutes.",
  recommendation: "Read its last log lines for the error it exits with and fix that.",
  evidence: ["Exited 4 times in the last 10 minutes", "Restart policy: always"],
  action: { kind: "open", href: "/containers/abc123abc123abc123?tab=logs", label: "View Logs" },
};

const cache: Insight = {
  id: "buildCache",
  kind: "buildCache",
  severity: "info",
  subject: { kind: "engine", id: "", name: "Docker Engine" },
  title: "The build cache holds 3.0 GB you can clear",
  detail: "Docker Engine keeps layers from earlier builds.",
  recommendation: "Clear it if you need the space.",
  evidence: [],
  action: null,
};

const shopChecks: Insight = { ...cache, id: "appChecks:shop", kind: "appChecks", severity: "warning", subject: { kind: "app", id: "shop", name: "shop" }, title: "shop has 1 network problem" };

function render(props: Partial<Parameters<typeof InsightsView>[0]> = {}) {
  return renderToStaticMarkup(
    <MemoryRouter initialEntries={["/ai"]}>
      <InsightsView engine="docker" shown={[loop, cache]} hidden={[]} ready aiOn {...props} />
    </MemoryRouter>,
  );
}

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k), clear: () => store.clear() });

beforeEach(() => {
  localStorage.clear();
  reloadDismissed();
  openAssist.mockClear();
});

describe("Insights section", () => {
  it("lists each insight with its evidence, recommendation, the app's own step and Fix with AI", () => {
    const html = render();
    for (const expected of ["api keeps restarting", "Problem", "Restart loop", "Recommended:", "Read its last log lines", "What Quayside saw", "Restart policy: always", "View Logs", "The build cache holds 3.0 GB you can clear", "Info"]) {
      expect(html).toContain(expected);
    }
    expect(html).toContain('href="/containers/abc123abc123abc123?tab=logs"');
    expect(html.match(/Fix with AI<\/span>/g)).toHaveLength(2);
    expect(html).toContain('aria-label="Dismiss: api keeps restarting"');
    expect(html).toContain('aria-label="Snooze for a day: api keeps restarting"');
  });

  it("with AI off keeps the insights and their direct steps, without Fix with AI", () => {
    const html = render({ aiOn: false });
    expect(html).toContain("api keeps restarting");
    expect(html).toContain("View Logs");
    expect(html).not.toContain("Fix with AI");
    expect(html).toContain("Nothing here is sent anywhere.");
  });

  it("says things look healthy when there's nothing to show, and waits for the first run", () => {
    expect(render({ shown: [] })).toContain("Everything looks healthy");
    expect(render({ shown: [], ready: false })).toContain("Looking for patterns");
  });

  it("Fix with AI opens the assist with the insight as its facts", () => {
    fixWithAi("podman", loop);
    expect(openAssist).toHaveBeenCalledTimes(1);
    const request = openAssist.mock.calls[0][0];
    expect(request).toMatchObject({ label: "Fix with AI", subject: "api keeps restarting" });
    const { action: _action, ...facts } = loop;
    expect(request.input()).toEqual({ assist: "insight", engine: "podman", insight: facts });
    expect(insightRequest("podman", loop).input()).toEqual(request.input());
  });
});

describe("dismissing and snoozing", () => {
  it("hides an insight, remembers it, and lists it as dismissed", () => {
    dismissInsight(loop, NOW);
    const stored = JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? "{}");
    expect(stored[loop.id]).toEqual({ until: null, severity: "problem", at: NOW });
    reloadDismissed();
    const { shown, hidden } = partition([loop, cache], JSON.parse(localStorage.getItem(DISMISSED_KEY)!), NOW);
    expect(shown.map((i) => i.id)).toEqual(["buildCache"]);
    expect(hidden.map((i) => i.id)).toEqual([loop.id]);
    const html = render({ shown, hidden });
    expect(html).toContain("1 dismissed or snoozed insight");
    expect(html).not.toContain("api keeps restarting");
    restoreInsight(loop.id);
    expect(partition([loop], JSON.parse(localStorage.getItem(DISMISSED_KEY)!), NOW).shown).toHaveLength(1);
  });

  it("snoozes for a day, and a worse severity brings an insight back early", () => {
    snoozeInsight(shopChecks, NOW);
    const all = JSON.parse(localStorage.getItem(DISMISSED_KEY)!);
    expect(partition([shopChecks], all, NOW + SNOOZE_MS - 1).hidden).toHaveLength(1);
    expect(partition([shopChecks], all, NOW + SNOOZE_MS + 1).shown).toHaveLength(1);
    expect(partition([{ ...shopChecks, severity: "problem" }], all, NOW).shown).toHaveLength(1);
  });
});

describe("indicators", () => {
  it("survive a missing or malformed answer from the backend", () => {
    setInsights("docker", null);
    expect(insightsNow()).toEqual({ engine: "docker", list: [], ready: true });
    expect(partition(undefined, null).shown).toEqual([]);
    setInsights("docker", { not: "a list" });
    expect(insightsNow().list).toEqual([]);
    setInsights("docker", [loop, { id: 3 }, { ...cache, severity: "urgent" }, { ...shopChecks, evidence: undefined }]);
    expect(insightsNow().list.map((i) => i.id)).toEqual([loop.id]);
    expect(isInsight(loop) && !isInsight({ id: "x" })).toBe(true);
    expect(partition([loop], { [loop.id]: "nonsense" } as never).shown).toEqual([loop]);
  });
  it("count problems and warnings, never info, and mark rows by container or app", () => {
    expect(attention([loop, cache, shopChecks])).toEqual({ count: 2, tone: "danger" });
    expect(attention([cache, shopChecks])).toEqual({ count: 1, tone: "warn" });
    expect(attention([cache])).toEqual({ count: 0, tone: null });
    expect(topInsightFor([cache, loop], { container: "abc123abc123" })?.id).toBe(loop.id);
    expect(topInsightFor([loop, shopChecks], { app: "shop", containers: [] })?.id).toBe("appChecks:shop");
    expect(topInsightFor([loop, shopChecks], { app: "shop", containers: ["abc123abc123abc123"] })?.id).toBe(loop.id);
    expect(topInsightFor([cache], { container: "zzz" })).toBeNull();
  });
});

describe("what the detectors are sent", () => {
  const container = (over: Partial<Container>): Container => ({
    id: "c1",
    name: "web",
    image: "nginx:1.29",
    command: null,
    state: "running",
    health: null,
    status: "Up 3 hours",
    createdAt: 100,
    ports: [],
    composeProject: null,
    composeService: null,
    networks: ["shop_default"],
    ...over,
  });

  it("reads only what's cached, keeps unknown lists unknown, and sends stats for running containers", () => {
    const client = new QueryClient();
    const bare = observe("docker", client, [container({})], undefined, []);
    expect(bare).toMatchObject({ images: null, disk: null, apps: null, cpus: null, stats: [] });
    expect(bare.containers[0]).not.toHaveProperty("networks");

    const app = { name: "shop", file: "C:\\shop\\compose.yaml", status: { phase: "stopped" }, endpoints: [{ workload: "web", hostIp: null, hostPort: 8080, containerPort: 80, protocol: "tcp" }] } as unknown as AppModel;
    const preflight: Preflight = { checkedMs: 1, findings: [{ id: "p", kind: "bind", severity: "problem", containers: ["web"], title: "./data is missing", detail: "d", fix: "f", snippet: null }] };
    const disk: DiskUsage = { categories: [{ kind: "buildCache", count: 3, active: 0, sizeBytes: 10, reclaimableBytes: 10 }], diskFile: null };
    client.setQueryData(["docker", "apps"], [app]);
    client.setQueryData(["docker", "preflight", app.file], preflight);
    client.setQueryData(["docker", "disk"], disk);
    const sample = { t: 1, cpu: 5, memory: 10, rx: 0, tx: 0 };
    const stats = [
      { id: "c1", memoryLimit: 100, recent: [sample], trend: [sample] },
      { id: "gone", memoryLimit: 100, recent: [sample], trend: [] },
    ];
    const full = observe("docker", client, [container({})], [], stats);
    expect(full.apps?.[0]).toMatchObject({ name: "shop", phase: "stopped", checks: [{ title: "./data is missing" }], network: [] });
    expect(full.disk).toEqual(disk.categories);
    expect(full.stats).toEqual([{ id: "c1", memoryLimit: 100, recent: [{ t: 1, cpu: 5, memory: 10 }], trend: [{ t: 1, cpu: 5, memory: 10 }] }]);
  });
});
