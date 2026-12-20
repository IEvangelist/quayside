import { describe, expect, it } from "vitest";
import type { BuildRecord, ImageLayers } from "../lib/api";
import { describeChange, formatScore, instructionsOf, layerParams, previousBuild, scoreTone } from "../lib/efficiency";

const build = (id: string, tag: string, startedMs: number, status: BuildRecord["status"] = "succeeded", imageId: string | null = `sha256:${id}`): BuildRecord => ({
  id,
  engine: "wslc",
  spec: { context: "C:\\app", tags: [tag], buildArgs: [], noCache: false, pull: false },
  status,
  startedMs,
  finishedMs: startedMs + 1,
  progress: { steps: [], exporting: false, error: null },
  error: null,
  logBytes: 0,
  imageId,
});

describe("image efficiency", () => {
  it("never rounds an image with waste up to 100%", () => {
    expect(formatScore(0.999724)).toBe("99.9%");
    expect(formatScore(0.966321)).toBe("96.6%");
    expect(formatScore(1)).toBe("100%");
    expect([scoreTone(0.95), scoreTone(0.8), scoreTone(0.5)]).toEqual(["ok", "warn", "danger"]);
    const bytes = (n: number) => `${n} B`;
    expect(describeChange({ score: 0.0123, wastedBytes: -300, bytes: 0 }, bytes)).toEqual([
      { text: "efficiency up 1.2 points", better: true },
      { text: "wasted space down 300 B", better: true },
      { text: "same size", better: null },
    ]);
    expect(describeChange({ score: -0.00001, wastedBytes: 5, bytes: 7 }, bytes).map((p) => [p.text, p.better])).toEqual([
      ["same efficiency", null],
      ["wasted space up 5 B", false],
      ["image 7 B larger", false],
    ]);
  });

  it("lines up each layer with the step that made it", () => {
    const info: ImageLayers = {
      reference: "app",
      digest: null,
      platform: null,
      platforms: [],
      layers: ["a", "b", "c"].map((diffId) => ({ diffId, size: 1, blob: null, mediaType: null, ready: true })),
      steps: [
        { instruction: "ADD rootfs.tar.gz /", created: null, layer: 0 },
        { instruction: "ENV A=1", created: null, layer: null },
        { instruction: "RUN npm ci", created: null, layer: 2 },
      ],
      remote: false,
    };
    expect(instructionsOf(info)).toEqual(["ADD rootfs.tar.gz /", "", "RUN npm ci"]);
  });

  it("jumps into the Layers tab at a path", () => {
    const p = layerParams(new URLSearchParams("tab=efficiency&open=/etc/hosts"), { path: "/var/cache/apk", layer: 2, files: "layer" });
    expect(Object.fromEntries(p)).toEqual({ tab: "layers", layer: "3", files: "layer", reveal: "/var/cache/apk" });
    const final = layerParams(new URLSearchParams("layer=2&reveal=/x"), { path: null, layer: null, files: "all" });
    expect(Object.fromEntries(final)).toEqual({ tab: "layers", files: "all" });
  });

  it("compares a build with the newest earlier successful build of the same tag", () => {
    const builds = [build("now", "shop-api", 400), build("failed", "shop-api:latest", 300, "failed"), build("older", "shop-api:latest", 200), build("oldest", "shop-api", 100), build("other", "worker", 350), build("later", "shop-api", 500)];
    expect(previousBuild(builds, builds[0])?.id).toBe("older");
    expect(previousBuild(builds, builds[3])).toBeNull();
    expect(previousBuild([{ ...builds[1], engine: "docker", status: "succeeded" }, builds[0]], builds[0])).toBeNull();
  });
});
