import { describe, expect, it } from "vitest";
import { serviceLamp } from "../lib/apps";
import { objectName, permissionChecks, readPermissions, since } from "../lib/kube";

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
