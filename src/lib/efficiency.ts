import type { BuildRecord, ImageEfficiency, ImageLayers } from "./api";

/** The step that made each layer, or "" where the image's history doesn't say. */
export function instructionsOf(info: ImageLayers): string[] {
  const out = info.layers.map(() => "");
  for (const step of info.steps) if (step.layer != null && step.layer < out.length) out[step.layer] = step.instruction;
  return out;
}

/** "97.2%", rounded down so an image with any waste never reads as 100%. */
export function formatScore(score: number) {
  if (score >= 1) return "100%";
  return `${(Math.floor(score * 1000) / 10).toFixed(1)}%`;
}

/** Dive's CI check fails below 90% by default. */
export function scoreTone(score: number): "ok" | "warn" | "danger" {
  return score >= 0.9 ? "ok" : score >= 0.75 ? "warn" : "danger";
}

/** Where a path is in the Layers tab: a layer's own changes, or everything up to it (the last layer when unset). */
export interface LayerTarget {
  /** The path to select, or null to just open the layer. */
  path: string | null;
  layer: number | null;
  files: "layer" | "all";
}

/** The search params that open the Layers tab with `target` selected. */
export function layerParams(params: URLSearchParams, target: LayerTarget) {
  params.set("tab", "layers");
  if (target.layer == null) params.delete("layer");
  else params.set("layer", String(target.layer + 1));
  params.set("files", target.files);
  if (target.path == null) params.delete("reveal");
  else params.set("reveal", target.path);
  params.delete("open");
  return params;
}

/** The newest successful build before `record` that tagged the same image. */
export function previousBuild(builds: BuildRecord[], record: BuildRecord): BuildRecord | null {
  const bare = (t: string) => t.replace(/:latest$/, "");
  const tags = new Set(record.spec.tags.map(bare));
  return (
    builds
      .filter((b) => b.id !== record.id && b.engine === record.engine && b.status === "succeeded" && b.startedMs < record.startedMs && b.spec.tags.some((t) => tags.has(bare(t))))
      .sort((a, b) => b.startedMs - a.startedMs)[0] ?? null
  );
}

export interface EfficiencyChange {
  score: number;
  wastedBytes: number;
  bytes: number;
}

/** How a build changed from the one before: positive score is better, positive bytes is bigger. */
export function compareEfficiency(now: ImageEfficiency, before: ImageEfficiency): EfficiencyChange {
  return { score: now.score - before.score, wastedBytes: now.wastedBytes - before.wastedBytes, bytes: now.totalBytes - before.totalBytes };
}

/** The change in plain words, each part with whether it's better (null when it didn't move). */
export function describeChange(change: EfficiencyChange, bytes: (n: number) => string): { text: string; better: boolean | null }[] {
  const points = Math.round(change.score * 1000) / 10;
  const part = (delta: number, same: string, up: string, down: string, upIsBetter: boolean) =>
    delta === 0 ? { text: same, better: null } : { text: delta > 0 ? up : down, better: delta > 0 === upIsBetter };
  return [
    part(points, "same efficiency", `efficiency up ${points.toFixed(1)} points`, `efficiency down ${Math.abs(points).toFixed(1)} points`, true),
    part(change.wastedBytes, "same wasted space", `wasted space up ${bytes(change.wastedBytes)}`, `wasted space down ${bytes(-change.wastedBytes)}`, false),
    part(change.bytes, "same size", `image ${bytes(change.bytes)} larger`, `image ${bytes(-change.bytes)} smaller`, false),
  ];
}
