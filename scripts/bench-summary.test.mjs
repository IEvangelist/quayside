import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { readRuns, summary, time } from "./bench-summary.mjs";

const root = mkdtempSync(join(tmpdir(), "bench-summary-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

/** Writes one bench's result the way criterion does: <group>/<bench>/new/{benchmark,estimates}.json. */
function result(dir, group, bench, meanNs, throughput) {
  const at = join(root, dir, group, bench, "new");
  mkdirSync(at, { recursive: true });
  writeFileSync(join(at, "benchmark.json"), JSON.stringify({ group_id: group, function_id: bench, full_id: `${group}/${bench}`, throughput }));
  writeFileSync(join(at, "estimates.json"), JSON.stringify({ mean: { point_estimate: meanNs, confidence_interval: { lower_bound: meanNs * 0.98, upper_bound: meanNs * 1.02 } } }));
}

describe("the bench summary", () => {
  result("now", "logs", "parse_100k_lines", 52e6, { Elements: 100_000 });
  result("now", "compose", "parse_and_interpolate_200_services", 9.1e6, { Bytes: 180_000 });
  result("main", "logs", "parse_100k_lines", 40e6, { Elements: 100_000 });
  result("main", "compose", "parse_and_interpolate_200_services", 9.3e6, { Bytes: 180_000 });

  it("compares each bench with main's run and points out the slower ones", () => {
    const text = summary(readRuns(join(root, "now")), readRuns(join(root, "main")));
    expect(text).toContain("| `logs/parse_100k_lines` | 52.0 ms (51.0 ms to 53.0 ms) | 1.92M lines/s | 40.0 ms | +30.0% ⚠️ slower |");
    expect(text).toContain("| `compose/parse_and_interpolate_200_services` | 9.10 ms (8.92 ms to 9.28 ms) | 18.9 MB/s | 9.30 ms | -2.2% |");
  });

  it("says when main has no saved run yet", () => {
    expect(summary(readRuns(join(root, "now")), readRuns(join(root, "missing")))).toContain("No saved run from main to compare with yet");
  });

  it("reads times at a glance", () => {
    expect([time(840), time(840_000), time(12_400_000), time(1_620_000_000)]).toEqual(["840 ns", "840 µs", "12.4 ms", "1.62 s"]);
  });
});
