import { describe, expect, it } from "vitest";
import { emptyHistory, FORGET_MS, MAX_PER_HOUR, planDiagnosis, RERUN_MS, type DiagnosisHistory } from "../lib/backgroundDiagnosis";
import type { Insight, InsightSeverity } from "../lib/insights";

const NOW = 1_800_000_000_000;
const HOUR = 3_600_000;

function insight(id: string, severity: InsightSeverity = "problem"): Insight {
  return {
    id,
    kind: "restartLoop",
    severity,
    subject: { kind: "container", id, name: id },
    title: `${id} keeps restarting`,
    detail: "",
    recommendation: "",
    evidence: [],
    action: null,
  };
}

const plan = (insights: Insight[], history: DiagnosisHistory, opts: { now?: number; enabled?: boolean; busy?: boolean; dismissed?: Parameters<typeof planDiagnosis>[0]["dismissed"] } = {}) =>
  planDiagnosis({ engine: "wslc", insights, dismissed: opts.dismissed ?? {}, history, now: opts.now ?? NOW, enabled: opts.enabled ?? true, busy: opts.busy ?? false });

describe("background diagnosis", () => {
  it("diagnoses a new problem once, and never warnings or info", () => {
    const first = plan([insight("api"), insight("cache", "warning"), insight("disk", "info")], emptyHistory());
    expect(first.run?.id).toBe("api");
    expect(first.next.runs).toEqual({ "wslc:api": NOW });
    const again = plan([insight("api")], first.next, { now: NOW + 60_000 });
    expect(again.run).toBeNull();
  });

  it("marks problems seen while it's off, so turning it on doesn't diagnose them", () => {
    const off = plan([insight("api")], emptyHistory(), { enabled: false });
    expect(off.run).toBeNull();
    expect(off.next.seen["wslc:api"]).toBe(NOW);
    expect(plan([insight("api")], off.next, { now: NOW + 1_000 }).run).toBeNull();
    expect(plan([insight("api"), insight("db")], off.next, { now: NOW + 1_000 }).run?.id).toBe("db");
  });

  it("skips dismissed and snoozed problems", () => {
    const dismissed = { api: { until: null, severity: "problem" as const, at: NOW - 1 }, db: { until: NOW + HOUR, severity: "problem" as const, at: NOW - 1 } };
    const result = plan([insight("api"), insight("db")], emptyHistory(), { dismissed });
    expect(result.run).toBeNull();
    expect(result.next.pending).toEqual([]);
  });

  it("runs one at a time; the rest wait their turn", () => {
    const busy = plan([insight("api"), insight("db")], emptyHistory(), { busy: true });
    expect(busy.run).toBeNull();
    expect(busy.next.pending).toEqual(["wslc:api", "wslc:db"]);
    const next = plan([insight("api"), insight("db")], busy.next, { now: NOW + 1_000 });
    expect(next.run?.id).toBe("api");
    expect(plan([insight("api"), insight("db")], next.next, { now: NOW + 2_000 }).run?.id).toBe("db");
  });

  it("drops a waiting problem that went away", () => {
    const busy = plan([insight("api")], emptyHistory(), { busy: true });
    expect(plan([], busy.next, { now: NOW + 1_000 }).next.pending).toEqual([]);
  });

  it("runs at most five an hour, and says when the next can run", () => {
    const names = Array.from({ length: MAX_PER_HOUR + 1 }, (_, n) => `c${n}`);
    let history = emptyHistory();
    for (let n = 0; n < MAX_PER_HOUR; n++) {
      const step = plan(names.map((c) => insight(c)), history, { now: NOW + n * 60_000 });
      expect(step.run).not.toBeNull();
      history = step.next;
    }
    const capped = plan(names.map((c) => insight(c)), history, { now: NOW + 10 * 60_000 });
    expect(capped.run).toBeNull();
    expect(capped.retryAt).toBe(NOW + HOUR);
    expect(plan(names.map((c) => insight(c)), capped.next, { now: NOW + HOUR }).run?.id).toBe(`c${MAX_PER_HOUR}`);
  });

  it("never diagnoses the same problem twice within a day, across restarts", () => {
    const first = plan([insight("api")], emptyHistory());
    // Gone for a week (forgotten as seen) and back within the day of its run: still not again.
    const back = plan([insight("api")], { ...first.next, seen: {} }, { now: NOW + HOUR });
    expect(back.run).toBeNull();
    const later = plan([insight("api")], { ...first.next, seen: {} }, { now: NOW + RERUN_MS });
    expect(later.run?.id).toBe("api");
  });

  it("treats a problem gone for a week as new when it comes back", () => {
    const first = plan([insight("api")], emptyHistory(), { enabled: false });
    const back = plan([insight("api")], first.next, { now: NOW + FORGET_MS });
    expect(back.run?.id).toBe("api");
  });

  it("keeps engines apart", () => {
    const wslc = plan([insight("api")], emptyHistory(), { enabled: false });
    const docker = planDiagnosis({ engine: "docker", insights: [insight("api")], dismissed: {}, history: wslc.next, now: NOW, enabled: true, busy: false });
    expect(docker.run?.id).toBe("api");
  });
});
