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
