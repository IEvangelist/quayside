import { afterEach, describe, expect, it, vi } from "vitest";
import { featureConflicts, handlers } from "../../demo/fixtures/handlers";
import { loggable } from "../../demo/fixtures/mock";

const sources = import.meta.glob<string>(["../**/*.{ts,tsx}", "!../test/**"], { query: "?raw", import: "default", eager: true });

describe("demo build", () => {
  // The docs screenshots run the real UI over these fixtures; a command without one would quietly answer null.
  it("has a fixture for every backend command the UI calls", () => {
    const text = Object.values(sources);
    const viaCall = text.flatMap((t) => [...t.matchAll(/\bcall<[^<>]*(?:<[^<>]*>[^<>]*)*>\(\s*"([^"]+)"/g)].map((m) => m[1]));
    const direct = text.flatMap((t) => [...t.matchAll(/\binvoke(?:<[^>]*>)?\(\s*"([^"]+)"/g)].map((m) => m[1]));
    const commands = [...new Set([...viaCall, ...direct])];

    expect(viaCall.length).toBeGreaterThan(100);
    expect(viaCall).toContain("ai_settings");
    expect(direct).toContain("window_snap_layouts");
    expect(commands.filter((c) => !(c in handlers))).toEqual([]);
  });

  // Feature fixtures live in demo/fixtures/features/*.ts; one answering a command another already
  // answers, or claiming a scenario another already has, would be silently ignored.
  it("answers each command from one fixture", () => {
    expect(featureConflicts).toEqual([]);
  });
});

describe("the demo's URL switches", () => {
  const RealDate = Date;
  afterEach(() => {
    globalThis.Date = RealDate;
    vi.unstubAllGlobals();
    vi.resetModules();
  });
  const load = async (search: string) => {
    vi.stubGlobal("location", { search });
    vi.resetModules();
    return import("../../demo/fixtures/params");
  };

  it("turns on the flags ?flags= names, or all of them", async () => {
    const some = await load("?flags=resource-saver,%20energy");
    expect([some.flagOn("resource-saver"), some.flagOn("energy"), some.flagOn("usb-devices")]).toEqual([true, true, false]);
    expect((await load("?flags=all")).flagOn("usb-devices")).toBe(true);
    expect((await load("")).flagOn("energy")).toBe(false);
  });

  it("reads ?policy= as a fixture's name or as JSON", async () => {
    expect((await load("?policy=locked")).policy).toEqual({ name: "locked", value: null });
    expect((await load(`?policy=${encodeURIComponent('{"features":{"energy":"off"}}')}`)).policy).toEqual({ name: null, value: { features: { energy: "off" } } });
    vi.spyOn(console, "warn").mockImplementation(() => {});
    expect((await load("?policy=%7Bnot%20json")).policy).toEqual({ name: null, value: null });
  });

  it("lists the switches it couldn't use, so a flow fails on them", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    expect((await load("?now=soon&policy=%7Bnot%20json")).problems).toEqual([
      "?policy= isn't valid JSON, so no policy is in effect.",
      "?now=soon isn't a time; use an ISO time such as 2026-12-21T16:30:00Z.",
    ]);
    expect((await load("?now=2026-12-21T16:30:00Z&policy=org")).problems).toEqual([]);
  });

  it("starts the clock at ?now= and lets it run from there", async () => {
    await load("?now=2026-12-21T16:30:00Z");
    await import("../../demo/fixtures/clock");
    const start = Date.parse("2026-12-21T16:30:00Z");
    expect(Date.now() - start).toBeGreaterThanOrEqual(0);
    expect(Date.now() - start).toBeLessThan(5_000);
    expect(new Date().toISOString().slice(0, 16)).toBe("2026-12-21T16:30");
    expect(new Date(0).getTime()).toBe(0);
    expect(new Date() instanceof Date).toBe(true);
    expect(typeof Date()).toBe("string");
  });
});

describe("the demo's IPC log", () => {
  it("keeps arguments JSON-safe and short", () => {
    const channel = { id: 7, toJSON: () => "__CHANNEL__:7" };
    const logged = loggable({ engine: "wslc", onProgress: channel, bytes: new Uint8Array(64), text: "x".repeat(2_500), list: Array.from({ length: 250 }, (_, i) => i) });
    expect(logged.engine).toBe("wslc");
    expect(logged.onProgress).toBe("__CHANNEL__:7");
    expect(logged.bytes).toBe("(64 bytes)");
    expect(logged.text).toMatch(/^x{2000}… \(2500 characters\)$/);
    expect((logged.list as unknown[]).at(-1)).toBe("… (250 items)");
    expect((logged.list as unknown[]).length).toBe(201);
  });
});

describe("the demo's fixtures", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  /** What the fixtures emitted over IPC, such as engine events. */
  const emitted: { cmd: string; args: unknown }[] = [];
  /** The fixtures as the demo loads them at `search`, with the window's IPC and timers they use. */
  const fixtures = async (search = "") => {
    emitted.length = 0;
    vi.stubGlobal("location", { search });
    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: { invoke: async (cmd: string, args: unknown) => void emitted.push({ cmd, args }), runCallback: () => {} },
      setInterval: (fn: () => void, ms: number) => setInterval(fn, ms),
      clearInterval: (id: ReturnType<typeof setInterval>) => clearInterval(id),
    });
    vi.resetModules();
    return (await import("../../demo/fixtures/handlers")).handlers;
  };
  const names = async (list: unknown) => ((await list) as { name: string }[]).map((v) => v.name);

  it("adds a volume Create makes to the list, once, and says so as the engine would", async () => {
    const demo = await fixtures();
    expect(await names(demo.volumes_list({}))).not.toContain("cache");
    expect(await demo.volume_create({ engine: "wslc", name: "cache" })).toBe("cache");
    await demo.volume_create({ engine: "wslc", name: "cache" });
    expect((await names(demo.volumes_list({}))).filter((n) => n === "cache")).toHaveLength(1);
    expect(emitted.filter((e) => e.cmd === "plugin:event|emit").map((e) => (e.args as { payload: { objectType: string; action: string; name: string } }).payload)).toContainEqual(expect.objectContaining({ objectType: "volume", action: "create", name: "cache" }));
  });

  it("gives ?scenario=kube-setup's computer kubectl and the quayside context once setup adds it, and takes the context away with the cluster", async () => {
    vi.useFakeTimers();
    const demo = await fixtures("?scenario=kube-setup");
    const status = () => demo.kube_status({}) as { kubectl: string | null; contexts: { name: string; server: string | null }[]; current: string | null; problem: string | null };
    expect(status()).toMatchObject({ kubectl: null, contexts: [], current: null });

    const done = demo.kube_cluster_setup({ request: { kind: "wsl", version: "v1.37.4+k3s1", agents: 0, metrics: false, addContext: true, ports: [], location: null }, onEvent: { id: 1 } }) as Promise<unknown>;
    await vi.runAllTimersAsync();
    await done;
    expect(status()).toMatchObject({ kubectl: "C:\\Users\\dev\\.quayside\\bin\\kubectl.exe", contexts: [{ name: "quayside", server: "https://127.0.0.1:6443" }], current: "quayside", problem: null });
    expect((demo.kube_apps({ context: "quayside", namespace: null }) as { apps: unknown[] }).apps).toEqual([]);

    demo.kube_cluster_remove({});
    expect(status()).toMatchObject({ kubectl: "C:\\Users\\dev\\.quayside\\bin\\kubectl.exe", contexts: [], current: null, problem: "kubectl has no contexts yet, so there's no cluster to show." });
  });

  it("answers ?scenario= names an object inherits, such as constructor, as any other unknown scenario", async () => {
    const demo = await fixtures("?scenario=constructor");
    expect(await names(demo.volumes_list({}))).toContain("shop_pgdata");
  });

  it("reads Play Kube's YAML a line at a time, so a long document can't stall it", async () => {
    vi.stubGlobal("location", { search: "" });
    vi.resetModules();
    const { wraps } = await import("../../demo/fixtures/features/sec-review-5");
    const plan = (yaml: string) => (wraps.podman_kube_plan(() => ({ host: [] }))({ yaml }) as { host: string[] }).host;
    const yaml = ["kind: Pod", "metadata:", "  name: probe", "  annotations:", "    io.podman.annotations.volumes-from/tools: host-share", '    "run.oci.keep_original_groups": "1"', "spec:", "  containers: []"].join("\r\n");
    expect(plan(yaml)).toEqual([
      "Pod probe gives container tools the volumes of host-share, with any host folders they mount (io.podman.annotations.volumes-from/tools).",
      "Pod probe sets run.oci.keep_original_groups, which the container runtime acts on outside the containers.",
    ]);
    // Indented lines with no name: each one multiplied the time a regex took to give up.
    const started = performance.now();
    expect(plan(`kind: Pod\nmetadata:\n${"    x\n".repeat(16)}`)).toEqual([]);
    expect(performance.now() - started).toBeLessThan(250);
  });
});
