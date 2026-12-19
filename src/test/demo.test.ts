import { describe, expect, it } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import api from "../lib/api.ts?raw";

const sources = import.meta.glob<string>(["../**/*.{ts,tsx}", "!../test/**"], { query: "?raw", import: "default", eager: true });

describe("demo build", () => {
  // The docs screenshots run the real UI over these fixtures; a command without one would quietly answer null.
  it("has a fixture for every backend command the UI calls", () => {
    const viaApi = [...api.matchAll(/\bcall<[^>]*(?:<[^>]*>[^>]*)*>\(\s*"([^"]+)"/g)].map((m) => m[1]);
    const direct = Object.values(sources).flatMap((text) => [...text.matchAll(/\binvoke(?:<[^>]*>)?\(\s*"([^"]+)"/g)].map((m) => m[1]));
    const commands = [...new Set([...viaApi, ...direct])];

    expect(viaApi.length).toBeGreaterThan(100);
    expect(direct).toContain("window_snap_layouts");
    expect(commands.filter((c) => !(c in handlers))).toEqual([]);
  });
});
