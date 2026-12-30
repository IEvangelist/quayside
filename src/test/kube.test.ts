import { describe, expect, it } from "vitest";
import { serviceLamp } from "../lib/apps";
import { APP_READS, KUBE_SAFETY_READ, LIST_READS, nextKubeRead, objectName, permissionChecks, readPermissions, since, type KubeReads } from "../lib/kube";

/** kubectl processes a page's reads of a context's apps start in a minute, after the read it opens with: two a read, and a watch tried again at most once a minute while it's down. */
function kubectlInAMinute(reads: KubeReads, watching: boolean, changeEvery: number | null): number {
  let [read, count, changed] = [0, 0, null as number | null];
  for (let now = 100; now <= 60_000; now += 100) {
    if (changeEvery !== null && now % changeEvery === 0) changed = now;
    if (now >= nextKubeRead(read, watching, changed, reads)) [read, count] = [now, count + 1];
  }
  return count * 2 + (watching ? 0 : 1);
}

describe("reading a context's apps", () => {
  it("reads again when pods change, at once after a quiet stretch and at most once a gap while they keep changing", () => {
    const reads = { gap: 15_000, poll: 20_000 };
    expect(nextKubeRead(0, true, null, reads)).toBe(KUBE_SAFETY_READ);
    expect(nextKubeRead(0, true, 4_000, reads)).toBe(15_000);
    expect(nextKubeRead(0, true, 30_000, reads)).toBe(30_000);
    expect(nextKubeRead(10_000, true, 4_000, reads)).toBe(10_000 + KUBE_SAFETY_READ);
    expect(nextKubeRead(0, false, 4_000, reads)).toBe(20_000);
  });

  it("holds a Kubernetes app to 8 kubectl processes a minute and Apps to 6, watched or not", () => {
    for (const [reads, budget] of [
      [APP_READS, 8],
      [LIST_READS, 6],
    ] as const) {
      expect(kubectlInAMinute(reads, true, null)).toBe(2);
      expect(kubectlInAMinute(reads, true, 1_000)).toBeLessThanOrEqual(budget);
      expect(kubectlInAMinute(reads, false, null)).toBeLessThanOrEqual(budget);
    }
  });
});

describe("Kubernetes apps", () => {
  it("names the reason a container is stuck in its lamp", () => {
    expect(serviceLamp({ role: "main", state: "restarting", health: null, exitCode: 137, reason: "OOMKilled" })).toMatchObject({ tone: "danger", label: "OOMKilled" });
    expect(serviceLamp({ role: "main", state: "created", health: null, exitCode: null, reason: "ImagePullBackOff" })).toMatchObject({ tone: "danger", label: "ImagePullBackOff" });
    expect(serviceLamp({ role: "main", state: "created", health: null, exitCode: null, reason: "Unschedulable" }).label).toBe("Can't be scheduled");
    expect(serviceLamp({ role: "main", state: "created", health: null, exitCode: null, reason: "ContainerCreating" }).label).toBe("Creating");
    expect(serviceLamp({ role: "main", state: "exited", health: null, exitCode: null, reason: "Scaled to 0" })).toMatchObject({ tone: "idle", label: "Scaled to 0" });
    // A finished Job reads as completed, like an init container.
    expect(serviceLamp({ role: "init", state: "exited", health: null, exitCode: 0, reason: "Completed" }).label).toBe("Completed");
  });

  it("checks each action's permission for the kinds in the app, and reads denials", () => {
    const app = { workloads: [{ name: "web", replicas: 2, containers: [], kind: "Deployment" }, { name: "seed", replicas: 1, containers: [], kind: "Job" }] };
    const checks = permissionChecks(app);
    expect(checks.filter((c) => c.action === "restart").map((c) => c.check)).toEqual([{ verb: "patch", resource: "deployments.apps" }]);
    expect(checks.find((c) => c.action === "scale")?.check).toEqual({ verb: "patch", resource: "deployments.apps/scale" });
    expect(checks.filter((c) => c.action === "delete").map((c) => c.check.resource)).toEqual(["deployments.apps", "jobs.batch"]);
    const answers = checks.map((c) => ({ ...c.check, allowed: c.action !== "exec", reason: c.action === "exec" ? "This account isn't allowed to create pods/exec in shop." : null }));
    const allowed = readPermissions(checks, answers);
    expect(allowed("restart", "Deployment")).toBeNull();
    expect(allowed("exec")).toBe("This account isn't allowed to create pods/exec in shop.");
    expect(readPermissions(checks, undefined)("exec")).toBeNull();
  });

  it("finds a workload's object name and says how long ago", () => {
    expect(objectName("web (statefulset)")).toBe("web");
    expect(objectName("web")).toBe("web");
    const now = Date.parse("2026-12-20T16:10:00Z");
    expect(since("2026-12-20T16:05:00Z", now)).toBe("5m ago");
    expect(since(null, now)).toBe("");
  });
});
