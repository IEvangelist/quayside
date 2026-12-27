import { describe, expect, it } from "vitest";
import { featureConflicts, handlers } from "../../demo/fixtures/handlers";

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
  // answers would be silently ignored.
  it("answers each command from one fixture", () => {
    expect(featureConflicts).toEqual([]);
  });
});
