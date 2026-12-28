import { describe, expect, it } from "vitest";
import { applySetupEvent, nodesText, runStepLine, shownStepStatus, supportLine, type RunStep, type SetupEvent } from "../lib/clusterSetup";
import { changeSummary, releaseNameFor, releaseNameProblem, statusTone, suggestChart } from "../lib/helm";
import { clearUsage, formatCpu, formatMemory, HISTORY, recordMetrics, share, sumSeries, usageKey, usageSeries, workloadUsage, type KubeMetrics } from "../lib/kubeMetrics";

const MIB = 1024 * 1024;

describe("CPU and memory in words", () => {
  it("reads CPU in millicores up to a whole CPU, as kubectl top does", () => {
    expect([0, 0.4, 187.4, 999, 1_000, 1_940, 12_400].map(formatCpu)).toEqual(["0m", "<1m", "187m", "999m", "1.0 CPU", "1.9 CPU", "12 CPU"]);
    expect([null, undefined, Number.NaN].map(formatCpu)).toEqual(["—", "—", "—"]);
  });

  it("reads memory in the binary units requests and limits use", () => {
    expect([512, 128 * MIB, 1.5 * 1024 * MIB, 300 * 1024 * MIB].map(formatMemory)).toEqual(["512 B", "128 MiB", "1.5 GiB", "300 GiB"]);
    expect(formatMemory(-5)).toBe("0 B");
  });

  it("gives a share only when the whole is known", () => {
    expect(share(400, 8_000)).toBe("5%");
    expect(share(1, 8_000)).toBe("<1%");
    expect(share(400, null)).toBeNull();
    expect(share(400, 0)).toBeNull();
  });
});

describe("readings over time", () => {
  const reading = (at: string, cpu: number): KubeMetrics => ({
    available: true,
    reason: null,
    at,
    nodes: [{ name: "node-a", cpuMillis: cpu, memoryBytes: 100, cpuAllocatableMillis: 1_000, memoryAllocatableBytes: 1_000 }],
    pods: [{ namespace: "shop", name: "web-1", cpuMillis: cpu / 2, memoryBytes: 10, containers: [] }],
  });

  it("keeps one reading per metrics-server sample, and only the last few minutes", () => {
    clearUsage();
    recordMetrics("ctx", reading("t0", 10));
    recordMetrics("ctx", reading("t0", 99));
    expect(usageSeries(usageKey("ctx", "node", null, "node-a"))?.cpu).toEqual([10]);
    for (let i = 1; i <= HISTORY + 5; i++) recordMetrics("ctx", reading(`t${i}`, i));
    const cpu = usageSeries(usageKey("ctx", "node", null, "node-a"))!.cpu;
    expect(cpu).toHaveLength(HISTORY);
    expect(cpu.at(-1)).toBe(HISTORY + 5);
    expect(usageSeries(usageKey("other", "node", null, "node-a"))).toBeUndefined();
  });

  it("ignores a cluster without a metrics API", () => {
    clearUsage();
    recordMetrics("ctx", { available: false, reason: "No metrics API", nodes: [], pods: [], at: null });
    expect(usageSeries(usageKey("ctx", "node", null, "node-a"))).toBeUndefined();
  });

  it("sums a workload's pods, lining up a pod that started later with the newest readings", () => {
    clearUsage();
    recordMetrics("ctx", { ...reading("t1", 0), nodes: [], pods: [{ namespace: "shop", name: "a", cpuMillis: 10, memoryBytes: 1, containers: [] }] });
    recordMetrics("ctx", {
      ...reading("t2", 0),
      nodes: [],
      pods: [
        { namespace: "shop", name: "a", cpuMillis: 20, memoryBytes: 2, containers: [] },
        { namespace: "shop", name: "b", cpuMillis: 5, memoryBytes: 3, containers: [] },
      ],
    });
    const keys = ["a", "b"].map((p) => usageKey("ctx", "pod", "shop", p));
    expect(sumSeries(keys, "cpu")).toEqual([10, 25]);
    expect(sumSeries(keys, "memory")).toEqual([1, 5]);
    expect(sumSeries([], "cpu")).toEqual([]);
  });

  it("adds up a workload's usage from its pods in its namespace", () => {
    const pods = [
      { namespace: "shop", name: "web-1", cpuMillis: 10, memoryBytes: 100 },
      { namespace: "shop", name: "web-2", cpuMillis: 15, memoryBytes: 50 },
      { namespace: "other", name: "web-1", cpuMillis: 900, memoryBytes: 900 },
    ];
    expect(workloadUsage(pods, "shop", ["web-1", "web-2"])).toEqual({ cpuMillis: 25, memoryBytes: 150, pods: 2 });
    expect(workloadUsage(pods, "shop", ["db-0"])).toBeNull();
  });
});

describe("a setup's steps", () => {
  const steps: SetupEvent = { kind: "steps", steps: [{ id: "tool", title: "Get k3d 5.9.0" }, { id: "create", title: "Create 1 server on Docker Engine" }] };

  it("follows the backend's events, keeping each running step's latest output", () => {
    let run = applySetupEvent({ steps: [], log: [] }, steps);
    expect(run.steps.map((s) => s.status)).toEqual(["waiting", "waiting"]);
    run = applySetupEvent(run, { kind: "step", id: "tool", status: "running", summary: null, elapsedMs: null });
    run = applySetupEvent(run, { kind: "log", line: "  Downloading k3d 5.9.0…  " });
    expect(run.steps[0]).toMatchObject({ status: "running", last: "Downloading k3d 5.9.0…" });
    run = applySetupEvent(run, { kind: "step", id: "tool", status: "done", summary: "Verified", elapsedMs: 2_100 });
    expect(run.steps[0]).toMatchObject({ status: "done", summary: "Verified", elapsedMs: 2_100 });
    expect(run.log).toEqual(["  Downloading k3d 5.9.0…  "]);
  });

  it("keeps the last 200 lines of output", () => {
    let run = applySetupEvent({ steps: [], log: [] }, steps);
    for (let i = 0; i < 250; i++) run = applySetupEvent(run, { kind: "log", line: `line ${i}` });
    expect(run.log).toHaveLength(200);
    expect(run.log[0]).toBe("line 50");
  });

  it("shows a step cut short by a failure or a cancel, and steps that never ran as skipped", () => {
    expect(shownStepStatus({ status: "running" }, { status: "failed" })).toBe("failed");
    expect(shownStepStatus({ status: "running" }, { status: "cancelled" })).toBe("cancelled");
    expect(shownStepStatus({ status: "waiting" }, { status: "failed" })).toBe("skipped");
    expect(shownStepStatus({ status: "running" }, { status: "running" })).toBe("running");
    expect(shownStepStatus({ status: "done" }, { status: "failed" })).toBe("done");
  });

  it("writes one Activity line for each step that ended", () => {
    const step = (s: Partial<RunStep>): RunStep => ({ id: "x", title: "Wait for the nodes", status: "done", summary: null, elapsedMs: null, ...s });
    expect(runStepLine(step({ elapsedMs: 9_400, summary: "2 nodes Ready" }))).toBe("Wait for the nodes (9.4 s): 2 nodes Ready");
    expect(runStepLine(step({ status: "skipped", summary: "Off" }))).toBe("Wait for the nodes: Off");
    expect(runStepLine(step({ status: "failed", elapsedMs: 1_000, summary: "Ports are not available" }))).toBe("Wait for the nodes failed (1.0 s): Ports are not available");
    expect(runStepLine(step({ status: "running" }))).toBeNull();
  });

  it("names a cluster's nodes", () => {
    expect([0, 1, 2].map(nodesText)).toEqual(["1 server", "1 server and 1 agent", "1 server and 2 agents"]);
  });

  it("says where upstream support for a version stands", () => {
    expect(supportLine({ status: "supported", endOfLife: "2027-10-28" })).toMatch(/^Supported until .*2027$/);
    expect(supportLine({ status: "endsSoon", endOfLife: "2027-02-28" })).toMatch(/^Support ends .*2027$/);
    expect(supportLine({ status: "endOfLife", endOfLife: "2026-10-27" })).toMatch(/^Support ended .*2026$/);
    expect(supportLine({ status: "endOfLife", endOfLife: null })).toBe("End of life");
  });
});

describe("Helm releases", () => {
  it("sums up what a change does", () => {
    expect(changeSummary([{ change: "changed" }, { change: "changed" }, { change: "added" }, { change: "unchanged" }])).toBe("2 changed, 1 added");
    expect(changeSummary([{ change: "removed" }])).toBe("1 removed");
    expect(changeSummary([{ change: "unchanged" }])).toBe("Nothing changes");
    expect(changeSummary([])).toBe("Nothing changes");
  });

  it("suggests the repository chart a release came from, when only one name fits", () => {
    expect(suggestChart("redis", ["bitnami/redis-cluster", "bitnami/redis"])).toBe("bitnami/redis");
    expect(suggestChart("redis", ["bitnami/redis-cluster"])).toBe("");
    expect(suggestChart(null, ["bitnami/redis"])).toBe("");
  });

  it("makes a release name Helm takes from any chart reference", () => {
    expect(releaseNameFor("bitnami/redis")).toBe("redis");
    expect(releaseNameFor("oci://registry-1.docker.io/bitnamicharts/PostgreSQL_HA")).toBe("postgresql-ha");
    expect(releaseNameFor("___")).toBe("release");
    expect(releaseNameFor(`x/${"a".repeat(80)}`)).toHaveLength(53);
  });

  it("explains a release name Helm would refuse", () => {
    expect(releaseNameProblem("redis")).toBeNull();
    expect(releaseNameProblem(" ")).toBe("Enter a name.");
    expect(releaseNameProblem("Redis")).toMatch(/^Lowercase/);
    expect(releaseNameProblem("redis-")).toMatch(/^Lowercase/);
    expect(releaseNameProblem("r".repeat(54))).toBe("Up to 53 characters.");
  });

  it("colors a release by how it stands", () => {
    expect(["deployed", "failed", "pending-upgrade", "superseded", "uninstalling"].map(statusTone)).toEqual(["ok", "danger", "info", "idle", "warn"]);
  });
});
