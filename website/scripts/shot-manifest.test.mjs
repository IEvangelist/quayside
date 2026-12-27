import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { loadShots, readManifest } from "./shot-manifest.mjs";

const dirs = [];
function site(main, fragments = {}) {
  const dir = mkdtempSync(join(tmpdir(), "shots-"));
  dirs.push(dir);
  writeFileSync(join(dir, "shots.json"), JSON.stringify(main));
  if (Object.keys(fragments).length) {
    mkdirSync(join(dir, "shots"));
    for (const [name, entries] of Object.entries(fragments)) writeFileSync(join(dir, "shots", name), JSON.stringify(entries));
  }
  return join(dir, "shots.json");
}

afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

describe("the screenshot manifest", () => {
  it("adds each feature's file after the main list, in name order", () => {
    const path = site([{ id: "a", route: "#/a" }], { "z.json": [{ id: "z", route: "#/z" }], "m.json": [{ id: "m", route: "#/m" }] });
    expect(readManifest(path).map((s) => s.id)).toEqual(["a", "m", "z"]);
  });

  it("works with no feature files at all", () => {
    expect(readManifest(site([{ id: "a", route: "#/a" }])).map((s) => s.id)).toEqual(["a"]);
  });

  it("refuses an id used twice, naming both files", () => {
    const path = site([{ id: "a", route: "#/a" }], { "f.json": [{ id: "a", route: "#/b" }] });
    expect(() => readManifest(path)).toThrow(/"a" is in both .*shots\.json and .*f\.json/);
  });

  it("expands Mac and Linux captures for feature files too", () => {
    const path = site([], { "f.json": [{ id: "f", route: "#/f", mac: true, linux: { alt: "On Linux" } }] });
    expect(loadShots(path)).toEqual([
      { id: "f", route: "#/f" },
      { id: "f-mac", route: "?os=mac#/f" },
      { id: "f-linux", route: "?os=linux#/f", alt: "On Linux" },
    ]);
  });
});
