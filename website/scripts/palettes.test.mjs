import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { palettes, palettesHtml } from "../src/palettes.mjs";
import { loadShots } from "./shot-manifest.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

describe("palettes", () => {
  it("lists every palette the app has, in its order, with a screenshot for each", () => {
    const app = [...read("../../src/lib/preferences.tsx").matchAll(/^\s*palette\("([\w-]+)",/gm)].map((m) => m[1]);
    expect(palettes.map((p) => p.id)).toEqual(app);
    const shots = new Map(loadShots(fileURLToPath(new URL("../shots.json", import.meta.url))).map((s) => [s.id, s]));
    for (const p of palettes) expect(shots.get(`palette-${p.id}`)?.prefs).toEqual({ palette: p.id });
  });

  it("renders the palettes as one lightbox gallery and skips ones not captured yet", () => {
    const shot = { alt: "Harbor", light: "shots/palette-harbor-light.webp", dark: "shots/palette-harbor-dark.webp", width: 1280, height: 800 };
    const html = palettesHtml("/q/", { "palette-harbor": shot });
    expect(html).toContain('data-gallery=""');
    expect(html.match(/class="shot-zoom/g)).toHaveLength(1);
    expect(html).toContain('src="/q/shots/palette-harbor-dark.webp"');
    expect(palettesHtml("/q/", {})).toContain("pnpm site:shots");
  });
});
