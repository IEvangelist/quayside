// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Moon } from "lucide-react";
import { call } from "../lib/api";
import { applyView, gate, minutesText, restText, saverLamp, wakeText, wakingTitle, type SaverActive, type SaverView } from "../lib/resourceSaver";

const active = (patch: Partial<SaverActive> = {}): SaverActive => ({
  engine: "docker",
  generation: 1,
  phase: "awake",
  sinceMs: Date.UTC(2026, 11, 21, 16, 20),
  restsAtMs: null,
  inUse: null,
  waker: null,
  skipped: null,
  error: null,
  ...patch,
});

const view = (patch: Partial<SaverActive> = {}, on = true): SaverView => ({
  on,
  settings: { minutes: {}, awakeForCluster: true, awakeForWatch: true },
  engines: [],
  active: active(patch),
  lastRest: null,
  lastWake: null,
  wakes: [],
});

let sent: string[] = [];

beforeEach(() => {
  sent = [];
  mockIPC((cmd) => {
    sent.push(cmd);
    return cmd === "engine_wake" ? view() : [];
  });
});

afterEach(() => {
  clearMocks();
  applyView(view({}, false));
  vi.useRealTimers();
});

const settled = () => new Promise((r) => setTimeout(r, 0));

describe("the call gate", () => {
  it("lets everything through while Resource saver is off", () => {
    applyView(view({ phase: "resting" }, false));
    expect(gate("containers_list", { engine: "docker" })).toBeUndefined();
    expect(gate("container_action", { engine: "docker", id: "web", action: "start" })).toBeUndefined();
  });

  it("holds a resting engine's reads until it's awake, without waking it", async () => {
    applyView(view({ phase: "resting" }));
    let listed = false;
    const list = call("containers_list", { engine: "docker" }).then(() => (listed = true));
    await settled();
    expect(listed).toBe(false);
    expect(sent).toEqual([]);
    applyView(view({ phase: "waking" }));
    await settled();
    expect(listed, "still waking").toBe(false);
    applyView(view({ phase: "awake" }));
    await list;
    expect(sent).toEqual(["containers_list"]);
  });

  it("wakes a resting engine before an action, once for several at a time", async () => {
    applyView(view({ phase: "resting" }));
    await Promise.all([call("container_action", { engine: "docker", id: "web", action: "start" }), call("image_pull", { engine: "docker", reference: "redis" })]);
    expect(sent).toEqual(["engine_wake", "container_action", "image_pull"]);
  });

  it("lets through what doesn't reach the engine, and other engines' calls", async () => {
    applyView(view({ phase: "resting" }));
    await call("builds_list", { engine: "docker" });
    await call("timeline_list", { engine: "docker", subject: { kind: "app", name: "shop" } });
    await call("containers_list", { engine: "podman" });
    await call("kube_contexts", { engine: "docker" });
    expect(sent).toEqual(["builds_list", "timeline_list", "containers_list", "kube_contexts"]);
  });

  it("wakes it when the resting engine is chosen again by kind", async () => {
    applyView(view({ phase: "resting" }));
    await call("engine_select", { kind: "docker" });
    expect(sent).toEqual(["engine_wake", "engine_select"]);
  });

  it("counts an action as use at most once in 30 seconds, and a read never", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    // Later than any real touch an earlier test made.
    vi.setSystemTime(Date.UTC(2099, 0, 1, 12, 0));
    applyView(view());
    await call("containers_list", { engine: "docker" });
    await call("container_action", { engine: "docker", id: "web", action: "stop" });
    await call("volume_create", { engine: "docker", name: "data" });
    expect(sent).toEqual(["containers_list", "resource_saver_touch", "container_action", "volume_create"]);
    vi.setSystemTime(Date.UTC(2099, 0, 1, 12, 1));
    await call("volume_create", { engine: "docker", name: "more" });
    expect(sent.filter((c) => c === "resource_saver_touch")).toHaveLength(2);
  });

  it("fails an action with the reason when waking fails", async () => {
    mockIPC((cmd) => {
      sent.push(cmd);
      if (cmd === "engine_wake") return Promise.reject({ code: "notReady", message: "Docker Engine isn't ready.", detail: "Ubuntu-24.04 didn't start." });
      return null;
    });
    applyView(view({ phase: "resting" }));
    await expect(call("container_action", { engine: "docker", id: "web", action: "start" })).rejects.toMatchObject({ code: "notReady", detail: "Ubuntu-24.04 didn't start." });
    expect(sent).toEqual(["engine_wake"]);
  });
});

describe("what it says", () => {
  it("lamps a resting engine with a moon and the word, and says nothing while it's awake", () => {
    expect(saverLamp(null)).toBeNull();
    expect(saverLamp(active())).toBeNull();
    expect(saverLamp(active({ phase: "resting" }))).toMatchObject({ tone: "info", label: "Resting", icon: Moon });
    expect(saverLamp(active({ phase: "waking" }))).toMatchObject({ label: "Waking", spin: true });
    expect(saverLamp(active({ phase: "stopping" }))).toMatchObject({ label: "Going to rest", spin: true });
    expect(saverLamp(active({ phase: "resting", error: "It didn't start." }))).toMatchObject({ tone: "warn", label: "Didn't wake" });
  });

  it("names who woke it, what resting freed and how long waking took", () => {
    expect(wakingTitle("docker", "docker")).toBe("Waking Docker Engine for docker");
    expect(wakingTitle("podman", null)).toBe("Waking Podman");
    const at = Date.UTC(2026, 11, 21, 16, 20);
    expect(restText({ engine: "docker", atMs: at, freedBytes: 1.4e9, idleMinutes: 10, by: null })).toMatch(/^Quayside stopped it at .+ after 10 minutes idle and freed 1\.4 GB\.$/);
    expect(restText({ engine: "docker", atMs: at, freedBytes: null, idleMinutes: null, by: "GitHub Copilot" })).toMatch(/^Quayside stopped it at .+ when GitHub Copilot asked\.$/);
    expect(restText(null)).toBe("Quayside stopped it while it was idle.");
    expect(wakeText({ engine: "docker", atMs: at, tookMs: 3640, by: "docker", budgetMs: 5000 })).toBe("It woke in 3.6 s for docker.");
    expect([minutesText(1), minutesText(10), minutesText(60), minutesText(120)]).toEqual(["1 minute", "10 minutes", "1 hour", "2 hours"]);
  });
});
