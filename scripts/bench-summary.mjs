// The benches' results as a Markdown table, beside main's when there's a saved run to compare with.
// Usage: node scripts/bench-summary.mjs <criterion folder> [<main's criterion folder>]
// Reads criterion's <group>/<bench>/new/estimates.json in each folder. In CI it appends the table to
// $GITHUB_STEP_SUMMARY; otherwise it prints it. Always exits 0: the numbers are for reading, since
// shared CI machines vary from run to run.
import { appendFileSync, existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";

/** What each group's throughput counts. */
const UNITS = { logs: "lines", layers: "files", dockerfile: "lines" };
/** How far a bench may move against the others before the table points it out. */
export const NOTABLE = 0.1;

/** Every bench criterion recorded under `dir`: its id, time per run in nanoseconds (the slope estimate criterion prints, or the mean), the confidence interval and its throughput. */
export function readRuns(dir) {
  const runs = new Map();
  if (!dir || !existsSync(dir)) return runs;
  const walk = (at) => {
    for (const name of readdirSync(at)) {
      const path = join(at, name);
      if (!statSync(path).isDirectory()) continue;
      if (name === "new" && existsSync(join(path, "estimates.json")) && existsSync(join(path, "benchmark.json"))) {
        const bench = JSON.parse(readFileSync(join(path, "benchmark.json"), "utf8"));
        const estimates = JSON.parse(readFileSync(join(path, "estimates.json"), "utf8"));
        const typical = estimates.slope ?? estimates.mean;
        runs.set(bench.full_id ?? relative(dir, at).replaceAll("\\", "/"), { group: bench.group_id, mean: typical.point_estimate, low: typical.confidence_interval.lower_bound, high: typical.confidence_interval.upper_bound, throughput: bench.throughput ?? null });
      } else if (name !== "report" && name !== "base" && name !== "change") walk(path);
    }
  };
  walk(dir);
  return runs;
}

/** Nanoseconds the way people read them: 840 µs, 12.4 ms, 1.62 s. */
export function time(ns) {
  const [value, unit] = ns >= 1e9 ? [ns / 1e9, "s"] : ns >= 1e6 ? [ns / 1e6, "ms"] : ns >= 1e3 ? [ns / 1e3, "µs"] : [ns, "ns"];
  return `${value >= 100 ? Math.round(value) : value.toPrecision(3)} ${unit}`;
}

function rate(run) {
  const t = run.throughput;
  if (!t) return "";
  const perSecond = (n) => (n * 1e9) / run.mean;
  if (t.Bytes !== undefined) return `${(perSecond(t.Bytes) / 1048576).toFixed(1)} MB/s`;
  if (t.Elements !== undefined) {
    const n = perSecond(t.Elements);
    return `${n >= 1e6 ? `${(n / 1e6).toFixed(2)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : Math.round(n)} ${UNITS[run.group] ?? "items"}/s`;
  }
  return "";
}

/**
 * Hosted runners differ in speed from run to run, which moves every bench together. With three or
 * more benches run on both sides, their median change is the runner's pace; with fewer, there's no
 * telling it from the code's.
 */
export function paceOf(now, main) {
  const ratios = [...now].flatMap(([id, run]) => (main.has(id) ? [run.mean / main.get(id).mean] : [])).sort((a, b) => a - b);
  if (ratios.length < 3) return null;
  const mid = ratios.length >> 1;
  return ratios.length % 2 ? ratios[mid] : (ratios[mid - 1] + ratios[mid]) / 2;
}

const percent = (change) => `${change >= 0 ? "+" : ""}${(change * 100).toFixed(1)}%`;

function intro(pace) {
  if (pace === null) return "Time per run against main's last run. Hosted runners differ in speed from run to run, so treat a change as a hint and confirm it locally.";
  const overall = Math.round((pace - 1) * 100);
  const shift = overall === 0 ? "Overall this run took as long as main's." : `Overall this run took ${Math.abs(overall)}% ${overall < 0 ? "less" : "more"} time than main's, which is the runner's speed when every bench moves together.`;
  return `Time per run against main's last run. ${shift} The last column takes that out and points out a bench that moved ${NOTABLE * 100}% or more on its own; confirm one locally before acting on it.`;
}

/** The table: each bench's time now, main's, the change, and the change against the runner's pace, pointing out moves past NOTABLE. */
export function summary(now, main) {
  const lines = ["## Benches", ""];
  if (!now.size) return `${lines.join("\n")}No bench results were found.\n`;
  const pace = paceOf(now, main);
  lines.push(main.size ? intro(pace) : "No saved run from main to compare with yet; main saves one on its next push.", "");
  lines.push("| Bench | Now | Throughput | Main | Change | Against the others |", "|---|---|---|---|---|---|");
  for (const [id, run] of [...now].sort(([a], [b]) => a.localeCompare(b))) {
    const before = main.get(id);
    const change = before ? run.mean / before.mean - 1 : null;
    const own = change === null || pace === null ? null : (change + 1) / pace - 1;
    const mark = own === null ? "" : own >= NOTABLE ? " ⚠️ slower" : own <= -NOTABLE ? " ✅ faster" : "";
    lines.push(`| \`${id}\` | ${time(run.mean)} (${time(run.low)} to ${time(run.high)}) | ${rate(run)} | ${before ? time(before.mean) : "–"} | ${change === null ? "–" : percent(change)} | ${own === null ? "–" : `${percent(own)}${mark}`} |`);
  }
  return `${lines.join("\n")}\n`;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [nowDir, mainDir] = process.argv.slice(2);
  const text = summary(readRuns(nowDir), readRuns(mainDir));
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, text);
  console.log(text);
}
