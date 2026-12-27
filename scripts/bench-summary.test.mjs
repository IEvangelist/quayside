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
  // Two CI runs of the same code (52184195048 and 52188861705): the second runner was faster at everything.
  const ci = { "logs/parse_100k_lines": [48.2e6, 37.2e6], "compose/parse_and_interpolate_200_services": [8.56e6, 6.29e6], "layers/index_50k_files": [176e6, 144e6], "dockerfile/check_1000_lines": [2.01e6, 1.49e6] };
  for (const [id, [before, after]] of Object.entries(ci)) {
    const [group, bench] = id.split("/");
    result("ci-main", group, bench, before);
    result("ci-fast", group, bench, after);
    result("ci-regressed", group, bench, group === "logs" ? before : after);
  }

  it("compares each bench with main's run, and with too few benches to tell the runner's pace, points nothing out", () => {
    const text = summary(readRuns(join(root, "now")), readRuns(join(root, "main")));
    expect(text).toContain("| `logs/parse_100k_lines` | 52.0 ms (51.0 ms to 53.0 ms) | 1.92M lines/s | 40.0 ms | +30.0% | – |");
    expect(text).toContain("| `compose/parse_and_interpolate_200_services` | 9.10 ms (8.92 ms to 9.28 ms) | 18.9 MB/s | 9.30 ms | -2.2% | – |");
    expect(text).toContain("treat a change as a hint");
  });

  it("takes a faster runner out, so the same code points nothing out", () => {
    const text = summary(readRuns(join(root, "ci-fast")), readRuns(join(root, "ci-main")));
    expect(text).toContain("Overall this run took 24% less time than main's");
    expect(text).not.toMatch(/⚠️|✅/);
    expect(text).toContain("| `logs/parse_100k_lines` | 37.2 ms (36.5 ms to 37.9 ms) |  | 48.2 ms | -22.8% | +2.0% |");
  });

  it("points out a bench that slowed while the runner sped up the rest", () => {
    const text = summary(readRuns(join(root, "ci-regressed")), readRuns(join(root, "ci-main")));
    expect(text).toMatch(/\| `logs\/parse_100k_lines` \| .* \| \+0\.0% \| \+28\.\d% ⚠️ slower \|/);
    expect(text).not.toContain("✅");
  });

  it("says when main has no saved run yet", () => {
    expect(summary(readRuns(join(root, "now")), readRuns(join(root, "missing")))).toContain("No saved run from main to compare with yet");
  });

  it("reads times at a glance", () => {
    expect([time(840), time(840_000), time(12_400_000), time(1_620_000_000)]).toEqual(["840 ns", "840 µs", "12.4 ms", "1.62 s"]);
  });
});
