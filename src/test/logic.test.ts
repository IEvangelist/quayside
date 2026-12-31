import { createElement, Fragment } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { statusText } from "../components/status";
import { capJobs, type Job } from "../lib/activity";
import { layerFill, pullFraction } from "../lib/progress";
import { callFacts, callIssue, operationKey, operationStats, operationTrends, traceFamily, waterfall } from "../lib/callLog";
import { formatDuration, type Call } from "../lib/diagnostics";
import { balancedSlots } from "../components/DetailLayout";
import type { PullProgress } from "../lib/api";
import { describeAccess } from "../lib/fileTypes";
import { quipFor } from "../components/NoResultsArt";
import { barycenterOrder, depthColumns } from "../lib/graph";
import { allRunning, appContainers, appLamp, layoutAppGraph, serviceLamp } from "../lib/apps";
import type { AppContainer, AppModel } from "../lib/api";
import { fileStem, mermaidIds, mermaidLabel } from "../lib/graphExport";
import { appendLog, failingLine, stepSummary } from "../pages/Builds";
import { formatBytes, pluralize, shortId } from "../lib/format";
import { formatAge } from "../lib/formatAge";
import { specFromContainer, summarizeContainer, summarizeImage, summarizeNetwork } from "../lib/inspect";
import { kernelText } from "../lib/isolation";
import { nextSelection, sortBy } from "../lib/list";
import { layoutColumns } from "../lib/columns";
import { countFailures } from "../components/RecentLog";
import { githubOwner } from "../lib/exploreRegistries";
import { validateReference } from "../lib/imageReference";
import { readJson, readString, writeJson, writeString } from "../lib/storage";
import { sanitizePreferences } from "../lib/preferences";
import { crashReport, ErrorBoundary, type FallbackProps } from "../components/ErrorBoundary";
import { formatTook, hasWatchRules, shownPath, watchLamp } from "../lib/watch";
import type { WatchStatus } from "../lib/api";
import { updateStep } from "../components/EngineUpdates";
import { versionSentence } from "../components/EngineUpdateButton";
import { moveSelection } from "../lib/move";
import type { MovePlan } from "../lib/api";
import type { EngineInfo, EngineVersions } from "../lib/api";

describe("pull progress", () => {
  const progress = (phases: PullProgress["layers"][number]["phase"][]): PullProgress => ({
    layers: phases.map((phase, i) => ({ id: `l${i}`, phase, currentBytes: null, totalBytes: null })),
    message: null,
  });

  it("is indeterminate until layers are known, then advances by phase", () => {
    expect(pullFraction(progress([]))).toBeNull();
    expect(pullFraction(progress(["done", "queued"]))).toBe(0.5);
    expect(pullFraction(progress(["done", "done"]))).toBe(1);
  });

  it("uses byte counts when the engine reports them", () => {
    expect(layerFill({ id: "x", phase: "downloading", currentBytes: 50, totalBytes: 100 })).toBeCloseTo(0.35);
    expect(layerFill({ id: "x", phase: "downloading", currentBytes: 0, totalBytes: 100 })).toBeGreaterThan(0);
    expect(layerFill({ id: "x", phase: "extracting", currentBytes: 50, totalBytes: 100 })).toBeCloseTo(0.85);
  });

  it("fills a model's pull by bytes, so its one big layer counts for what it holds", () => {
    const model: PullProgress = {
      layers: [
        { id: "weights", phase: "downloading", currentBytes: 120, totalBytes: 1000 },
        { id: "template", phase: "done", currentBytes: 2, totalBytes: 2 },
        { id: "params", phase: "done", currentBytes: 1, totalBytes: 1 },
      ],
      message: null,
    };
    expect(pullFraction(model, true)).toBeCloseTo(0.123, 2);
    expect(pullFraction(model)).toBeGreaterThan(0.6);
  });
});

describe("formatting", () => {
  it("formats sizes with SI units like container CLIs", () => {
    expect(formatBytes(276_000_000)).toMatch(/^276\s?MB$/);
    expect(formatBytes(7_800_000)).toMatch(/^7\.8\s?MB$/);
    expect(formatBytes(null)).toBe("—");
  });

  it("pluralizes counts and shortens digests", () => {
    expect(pluralize(1, "container")).toBe("1 container");
    expect(pluralize(3, "container")).toBe("3 containers");
    expect(shortId("sha256:e50d940e9d2c1234")).toBe("e50d940e9d2c");
  });

  it("drops the health suffix the status lamp already shows", () => {
    expect(statusText("Up 2 minutes (healthy)")).toBe("Up 2 minutes");
    expect(statusText("Up 4 seconds (health: starting)")).toBe("Up 4 seconds");
    expect(statusText("Exited (0) 3 minutes ago")).toBe("Exited (0) 3 minutes ago");
  });
});

describe("validateReference", () => {
  it("accepts registry references and rejects flags, spaces and empty input", () => {
    expect(validateReference("ghcr.io/org/app:1.2")).toBeNull();
    expect(validateReference("localhost:5000/team/app@sha256:abc")).toBeNull();
    expect(validateReference("")).not.toBeNull();
    expect(validateReference("redis 8")).not.toBeNull();
    expect(validateReference("--privileged")).not.toBeNull();
  });
});

describe("sortBy", () => {
  it("sorts numerically-aware, keeps missing values last in both directions", () => {
    const items = [{ n: "web-10" }, { n: null }, { n: "web-2" }];
    const asc = sortBy(items, { column: "n", direction: "ascending" }, { n: (i) => i.n });
    const desc = sortBy(items, { column: "n", direction: "descending" }, { n: (i) => i.n });
    expect(asc.map((i) => i.n)).toEqual(["web-2", "web-10", null]);
    expect(desc.map((i) => i.n)).toEqual(["web-10", "web-2", null]);
  });
});

describe("summarizeContainer", () => {
  it("reads wslc/Docker inspect output and masks secret-looking variables", () => {
    const s = summarizeContainer({
      Config: {
        Cmd: ["sh", "-c", "echo hi"],
        Entrypoint: null,
        Env: ["HELLO=world", "DB_PASSWORD=hunter2", "EMPTY="],
        Healthcheck: { Test: ["CMD-SHELL", "wget -q localhost"] },
        Labels: { "com.example.team": "platform" },
        WorkingDir: "/",
      },
      HostConfig: { NanoCpus: 500000000, Memory: 268435456, RestartPolicy: { Name: "unless-stopped" } },
      Mounts: [{ Type: "volume", Name: "data", Source: "data", Destination: "/data", ReadWrite: true }],
      NetworkSettings: { Networks: { bridge: { IPAddress: "172.17.0.3", IPPrefixLen: 16, Gateway: "172.17.0.1", Aliases: [] } } },
      State: { StartedAt: "2026-12-17T16:22:49Z", FinishedAt: "0001-01-01T00:00:00Z", ExitCode: 0 },
    });
    expect(s.command).toBe('sh -c "echo hi"');
    expect(s.cpus).toBe(0.5);
    expect(s.memoryBytes).toBe(268435456);
    expect(s.healthcheck).toBe("wget -q localhost");
    expect(s.env.find((e) => e.key === "DB_PASSWORD")?.sensitive).toBe(true);
    expect(s.env.find((e) => e.key === "HELLO")?.sensitive).toBe(false);
    expect(s.mounts[0]).toMatchObject({ volume: "data", destination: "/data", readOnly: false });
    expect(s.networks[0]).toMatchObject({ name: "bridge", ip: "172.17.0.3/16" });
    expect(s.finishedAt).toBeNull();
    expect(s.restartPolicy).toBe("unless-stopped");
  });

  it("reads Podman-style read-only binds and CPU quotas", () => {
    const s = summarizeContainer({
      HostConfig: { CpuQuota: 150000, CpuPeriod: 100000 },
      Mounts: [{ Type: "bind", Source: "/home/me/src", Destination: "/src", RW: false }],
    });
    expect(s.cpus).toBe(1.5);
    expect(s.mounts[0]).toMatchObject({ volume: null, readOnly: true });
    expect(s.command).toBeNull();
    expect(s.restartPolicy).toBe("no");
  });

  it("says whose kernel a container runs on, and keeps an isolating runtime when it's recreated", () => {
    const gvisor = { Config: { Image: "ubuntu" }, HostConfig: { Runtime: "runsc" } };
    expect(summarizeContainer(gvisor).runtime).toBe("runsc");
    expect(kernelText("docker", "runsc")).toBe("Its own, through gVisor (runsc)");
    expect(kernelText("docker", "runc")).toBe("Shared with the engine (runc)");
    expect(kernelText("wslc", null)).toBe("Shared with the WSL VM");
    expect(kernelText("apple", null)).toContain("own VM");
    expect(specFromContainer(gvisor, {}, []).runtime).toBe("runsc");
    expect(specFromContainer({ ...gvisor, HostConfig: { Runtime: "io.containerd.runc.v2" } }, {}, []).runtime).toBeNull();
  });
});
describe("summarizeImage", () => {
  it("reads config, OCI labels and layers", () => {
    const s = summarizeImage({
      Id: "sha256:abc",
      Architecture: "amd64",
      Os: "linux",
      RepoTags: ["ghcr.io/x/api:latest"],
      RepoDigests: ["ghcr.io/x/api@sha256:def"],
      Config: {
        Entrypoint: ["dotnet", "/app/Api.dll"],
        ExposedPorts: { "8080/tcp": {}, "443/tcp": {} },
        Labels: { "org.opencontainers.image.url": "\n  https://github.com/x/api\n ", "org.opencontainers.image.description": "An API." },
      },
      RootFS: { Layers: ["sha256:1", "sha256:2"] },
    });
    expect(s.platform).toBe("linux/amd64");
    expect(s.digest).toBe("sha256:def");
    expect(s.entrypoint).toBe("dotnet /app/Api.dll");
    expect(s.exposedPorts).toEqual(["443/tcp", "8080/tcp"]);
    expect(s.source).toBe("https://github.com/x/api");
    expect(s.description).toBe("An API.");
    expect(s.layers).toHaveLength(2);
  });
});
describe("summarizeNetwork", () => {
  it("reads Docker and Podman shapes", () => {
    const docker = summarizeNetwork({ Driver: "bridge", IPAM: { Config: [{ Subnet: "172.17.0.0/16", Gateway: "172.17.0.1" }] }, Internal: false, Created: "2026-12-16T19:52:05Z" });
    expect(docker.subnets).toEqual([{ subnet: "172.17.0.0/16", gateway: "172.17.0.1" }]);
    expect(docker.createdAt).toBe("2026-12-16T19:52:05Z");
    const podman = summarizeNetwork({ driver: "bridge", subnets: [{ subnet: "10.89.0.0/24", gateway: "10.89.0.1" }], internal: true });
    expect(podman.internal).toBe(true);
    expect(podman.subnets[0].gateway).toBe("10.89.0.1");
  });
});
describe("formatAge", () => {
  const now = Date.UTC(2026, 11, 17, 12);
  const ago = (seconds: number) => formatAge(now / 1000 - seconds, now);
  it("rounds like the spoken relative time and rolls over at unit boundaries", () => {
    expect(ago(10)).toBe("now");
    expect(ago(59.6 * 60)).toBe("1h");
    expect(ago(36 * 3600)).toBe("2d");
    expect(ago(20 * 86400)).toBe("3w");
    expect(ago(400 * 86400)).toBe("1y");
    expect(formatAge(null)).toBe("");
  });
});
describe("validateReference", () => {
  it("treats names that end mid-reference as unfinished", () => {
    expect(validateReference("ghcr.io/ievangelist/")).toBe("Finish the image name.");
    expect(validateReference("redis:")).toBe("Finish the image name.");
    expect(validateReference("ghcr.io//app")).toBe("Finish the image name.");
    expect(validateReference("ghcr.io/ievangelist/app:1.2")).toBeNull();
  });
});
describe("operationStats", () => {
  const call = (operation: string, durationMs: number, outcome: Call["outcome"] = "ok"): Call => ({ id: Math.random(), at: 0, kind: "command", operation, detail: operation, durationMs, outcome, status: null, error: null });
  it("groups by operation with nearest-rank percentiles and counts only real failures", () => {
    const durations = Array.from({ length: 20 }, (_, i) => (i + 1) * 10);
    const [stats] = operationStats([...durations.map((d) => call("wslc list", d)), call("wslc list", 5, "cancelled"), call("wslc list", 7, "timedOut")]);
    expect(stats).toMatchObject({ operation: "wslc list", count: 22, failed: 1, median: 90, p95: 190, slowest: 200 });
  });
  it("formats durations for scanning", () => {
    expect([formatDuration(68), formatDuration(2054), formatDuration(12_340), formatDuration(125_000)]).toEqual(["68 ms", "2.05 s", "12.3 s", "2m 05s"]);
  });
});
describe("operationTrends", () => {
  const at = (operation: string, start: number, durationMs: number, outcome: Call["outcome"] = "ok"): Call => ({ id: Math.random(), at: start, kind: "command", operation, detail: "", durationMs, outcome, status: null, error: null });
  it("cuts the time since the first call into slices with each one's 95th percentile and failures", () => {
    const calls = [at("ps", 0, 10), at("ps", 10, 30), at("ps", 990, 50, "error"), at("pull", 500, 2000)];
    const trends = operationTrends(calls, 1000, 4);
    expect(trends.get(operationKey(calls[0]))).toEqual({ p95: [30, null, null, 50], failures: [0, 0, 0, 1] });
    expect(trends.get(operationKey(calls[3]))?.p95).toEqual([null, null, 2000, null]);
  });
  it("has nothing to say about no calls", () => {
    expect(operationTrends([], 1000).size).toBe(0);
  });
});
describe("waterfall", () => {
  const at = (id: number, start: number, durationMs: number): Call => ({ id, at: start, kind: "command", operation: `op${id}`, detail: "", durationMs, outcome: "ok", status: null, error: null });
  it("lays calls on the parent's timeline and stretches it for a call that runs past the parent", () => {
    const { spanMs, bars } = waterfall(at(1, 1000, 100), [at(2, 1050, 50), at(3, 1080, 120)]);
    expect(spanMs).toBe(200);
    expect(bars.map((b) => [b.startMs, b.left, b.width])).toEqual([
      [0, 0, 50],
      [50, 25, 25],
      [80, 40, 60],
    ]);
  });
  it("keeps instant and early calls visible and on the track", () => {
    const { bars } = waterfall(at(1, 1000, 0), [at(2, 990, 0)]);
    expect(bars.every((b) => b.left >= 0 && b.left + b.width <= 100 && b.width > 0)).toBe(true);
  });
});
describe("traceFamily", () => {
  const call = (id: number, spanId: string, parentId?: string, traceId = "t1", at = id): Call => ({ id, at, kind: "command", operation: `op${id}`, detail: "", durationMs: 1, outcome: "ok", status: null, error: null, traceId, spanId, parentId });
  it("finds the call that made this one and the calls it made, in order", () => {
    const request = call(1, "a");
    const later = call(3, "c", "a", "t1", 30);
    const earlier = call(2, "b", "a", "t1", 20);
    const otherTrace = call(4, "d", "a", "t2");
    const calls = [request, later, earlier, otherTrace];
    expect(traceFamily(calls, request)).toEqual({ parent: null, children: [earlier, later] });
    expect(traceFamily(calls, earlier)).toEqual({ parent: request, children: [] });
  });
  it("treats a parent that's no longer in the log, or a call without ids, as standing alone", () => {
    expect(traceFamily([call(2, "b", "gone")], call(2, "b", "gone"))).toEqual({ parent: null, children: [] });
    const bare: Call = { id: "ipc-1", at: 0, kind: "ipc", operation: "x", detail: "x", durationMs: 0, outcome: "ok", status: null, error: null };
    expect(traceFamily([bare], bare)).toEqual({ parent: null, children: [] });
  });
  it("hangs a call whose parent only went to the collector off the trace's root", () => {
    // The window's call (a) -> the command's span (not logged) -> the CLI call (b).
    const window = call(1, "a", undefined);
    const cli = call(2, "b", "server");
    expect(traceFamily([window, cli], cli)).toEqual({ parent: window, children: [] });
    expect(traceFamily([window, cli], window)).toEqual({ parent: null, children: [cli] });
  });
});
describe("balancedSlots", () => {
  it("evens out rows instead of leaving an orphan", () => {
    expect(balancedSlots(5, 4)).toBe(3); // 3 + 2, not 4 + 1
    expect(balancedSlots(5, 5)).toBe(5);
    expect(balancedSlots(6, 4)).toBe(3); // 3 + 3
    expect(balancedSlots(7, 3)).toBe(3); // 3 + 3 + 1 is unavoidable at this width
    expect(balancedSlots(4, 10)).toBe(4);
  });
});
describe("describeAccess", () => {
  it("names common modes in plain language", () => {
    expect(describeAccess("-rw-r--r--", false).label).toBe("Others can read");
    expect(describeAccess("-rw-------", false).label).toBe("Owner only");
    expect(describeAccess("-rw-rw-rw-", false).label).toBe("Anyone can edit");
    expect(describeAccess("-r--r--r--", false).label).toBe("Read-only");
    expect(describeAccess("-rwxr-xr-x", false).label).toBe("Runnable · others can read");
    expect(describeAccess("drwxrwxrwt", true).label).toBe("Anyone can add files");
    expect(describeAccess("d---------", true).label).toBe("No access");
  });

  it("breaks access down per audience", () => {
    expect(describeAccess("-rwxr-x---", false).rows).toEqual([
      { who: "Owner", can: "Read, edit, run" },
      { who: "Group", can: "Read, run" },
      { who: "Everyone else", can: "No access" },
    ]);
  });
});

describe("builds", () => {
  it("finds the Dockerfile line a step failed on", () => {
    const file = "FROM alpine:3.20\nRUN echo hi\nRUN make \\\n  build\nCOPY . /app\n";
    expect(failingLine(file, "RUN make build")).toBe(3);
    expect(failingLine(file, "COPY . /app")).toBe(5);
    expect(failingLine(file, "RUN npm test")).toBeNull();
  });

  it("counts steps and cache hits", () => {
    const step = (status: "done" | "cached", total = 4) => ({ index: 1, total, instruction: "RUN x", status, output: [] });
    expect(stepSummary({ steps: [step("cached"), step("done")], exporting: false, error: null })).toEqual({ total: 4, cached: 1 });
  });
});

describe("quipFor", () => {
  it("keeps the same line for the same search, and varies across searches", () => {
    expect(quipFor("images:redis")).toBe(quipFor("images:redis"));
    const lines = new Set(["a", "b", "c", "d", "e", "f", "g", "h"].map((q) => quipFor(`images:${q}`)));
    expect(lines.size).toBeGreaterThan(2);
  });
});

describe("graph layout", () => {
  it("puts dependents to the right of what they wait on", () => {
    const d = depthColumns([
      { id: "web", deps: ["api"] },
      { id: "api", deps: ["db", "cache"] },
      { id: "db", deps: [] },
      { id: "cache", deps: ["ghost"] },
    ]);
    expect([d.get("db"), d.get("cache"), d.get("api"), d.get("web")]).toEqual([0, 0, 1, 2]);
    expect(depthColumns([{ id: "a", deps: ["b"] }, { id: "b", deps: ["a"] }]).get("a")).toBeTypeOf("number");
  });

  it("orders linked items by where their links sit", () => {
    const order = barycenterOrder(["x", "y", "z"], (i) => ({ x: [2], y: [0], z: [] })[i]!, (a, b) => a.localeCompare(b));
    expect(order).toEqual(["y", "x", "z"]);
  });
});

describe("layoutColumns", () => {
  const specs = [
    { id: "select", fixed: true },
    { id: "name", min: 120, max: 300, grow: 1 },
    { id: "image", min: 100, max: 200, hide: 1 },
    { id: "created", min: 90, hide: 2 },
    { id: "actions", fixed: true },
  ];
  const natural = { select: 30, name: 140, image: 260, created: 95, actions: 78 };
  const total = (w: Record<string, number>) => Object.values(w).reduce((a, b) => a + b, 0);

  it("lets clipped values show in full before growing, and fills the frame exactly", () => {
    const { widths } = layoutColumns(specs, natural, {}, 700);
    expect(widths.image).toBe(260);
    expect(widths.created).toBe(95);
    expect(widths.name).toBe(700 - 30 - 260 - 95 - 78);
    expect(total(widths)).toBe(700);
  });

  it("stops growing columns at their cap and spreads the rest across the data columns", () => {
    const { widths } = layoutColumns(specs, natural, {}, 1600);
    expect(widths.name).toBeGreaterThan(300);
    expect(widths.name).toBeLessThan(700);
    expect(widths.image).toBeGreaterThan(260);
    expect(widths.created).toBeGreaterThan(95);
    expect(widths.select).toBe(30);
    expect(widths.actions).toBe(78);
    expect(total(widths)).toBe(1600);
  });

  it("shrinks toward minimums, then hides the most expendable columns", () => {
    const tight = layoutColumns(specs, natural, {}, 500);
    expect(tight.visible.map((c) => c.id)).toEqual(["select", "name", "image", "created", "actions"]);
    expect(total(tight.widths)).toBeLessThanOrEqual(500);
    expect(tight.widths.image).toBeGreaterThanOrEqual(100);

    const narrow = layoutColumns(specs, natural, {}, 400);
    expect(narrow.visible.map((c) => c.id)).toEqual(["select", "name", "image", "actions"]);
  });

  it("takes space from long text before clipping chips, times and numbers", () => {
    const cols = [
      { id: "name", min: 120, max: 320, grow: 1 },
      { id: "image", min: 120, max: 340, grow: 1 },
      { id: "ports", min: 96, max: 240 },
      { id: "created", min: 96 },
    ];
    const { widths } = layoutColumns(cols, { name: 160, image: 340, ports: 164, created: 106 }, {}, 650);
    expect(widths.ports).toBe(164);
    expect(widths.created).toBe(106);
    expect(widths.name + widths.image).toBe(650 - 164 - 106);
  });

  it("hides an expendable column rather than squeezing one that's marked keep", () => {
    const cols = [
      { id: "name", min: 120, max: 320, grow: 1 },
      { id: "ports", min: 96, max: 240, hide: 3, keep: true },
      { id: "cpu", min: 64, hide: 4, keep: true },
    ];
    const roomy = layoutColumns(cols, { name: 150, ports: 164, cpu: 63 }, {}, 400);
    expect(roomy.visible.map((c) => c.id)).toEqual(["name", "ports", "cpu"]);
    const tight = layoutColumns(cols, { name: 150, ports: 164, cpu: 63 }, {}, 320);
    expect(tight.visible.map((c) => c.id)).toEqual(["name", "ports"]);
    expect(tight.widths.ports).toBe(164);
  });

  it("keeps a dragged width and takes the difference from the growing column", () => {
    const { widths } = layoutColumns(specs, natural, { created: 180 }, 800);
    expect(widths.created).toBe(180);
    expect(widths.name).toBe(800 - 30 - 260 - 180 - 78);
  });

  it("scales minimums with the text size", () => {
    const { widths } = layoutColumns([{ id: "a", min: 100 }], {}, {}, Infinity, 1.25);
    expect(widths.a).toBe(125);
  });

  // A long table's rows are one line each, so a status that would wrap at its column's max keeps all of itself.
  it("gives a long table's keep columns all of their content, past their max", () => {
    const cols = [
      { id: "name", min: 120, max: 320, grow: 1 },
      { id: "status", min: 96, max: 180, keep: true },
    ];
    const natural = { name: 200, status: 240 };
    expect(layoutColumns(cols, natural, {}, 380).widths.status).toBe(180);
    expect(layoutColumns(cols, natural, {}, 380, 1, true).widths.status).toBe(240);
  });

  it("gives a fixed column that measured nothing its minimum, so it isn't left out", () => {
    const { widths } = layoutColumns(specs, { ...natural, select: 0 }, {}, 700);
    expect(widths.select).toBe(40);
  });
});
describe("countFailures", () => {
  const call = (id: string, kind: Call["kind"], at: number, outcome: Call["outcome"] = "error"): Call => ({ id, kind, at, durationMs: 50, outcome, operation: id, detail: id, status: null, error: null });

  it("counts an app call and the engine command it failed on once", () => {
    expect(countFailures([call("cmd", "command", 1000), call("ipc", "ipc", 990)])).toBe(1);
  });

  it("counts separate failures and ignores successes", () => {
    expect(countFailures([call("a", "command", 1000), call("b", "command", 9000), call("c", "ipc", 20000), call("d", "ipc", 21000, "ok")])).toBe(3);
  });
});

describe("graph export", () => {
  it("makes unique Mermaid IDs that can't collide with keywords", () => {
    const ids = mermaidIds(["end", "my-db", "my.db"], "svc");
    expect([...ids.values()]).toEqual(["svc_end", "svc_my_db", "svc_my_db_2"]);
  });

  it("escapes Mermaid labels and drops empty lines", () => {
    expect(mermaidLabel('say "hi"', null, "<b>")).toBe('"say #quot;hi#quot;<br/>#lt;b#gt;"');
  });

  it("keeps file names legal on Windows", () => {
    expect(fileStem("a/b:c")).toBe("a-b-c");
    expect(fileStem("...")).toBe("graph");
  });
});

describe("storage", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("falls back when what's stored is corrupt or the wrong shape", () => {
    store.set("k", "{not json");
    expect(readJson("k", { a: 1 })).toEqual({ a: 1 });
    store.set("k", "[1, 2]");
    expect(readJson("k", { a: 1 })).toEqual({ a: 1 });
    store.set("k", '"text"');
    expect(readJson<string[]>("k", [])).toEqual([]);
    store.set("k", '{"a": 2}');
    expect(readJson("k", { a: 1 })).toEqual({ a: 2 });
    expect(readJson("k", { a: 1 }, () => false)).toEqual({ a: 1 });
  });

  it("never throws when storage is blocked or full", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new DOMException("denied", "SecurityError");
      },
      setItem: () => {
        throw new DOMException("full", "QuotaExceededError");
      },
    });
    expect(readJson("k", 5)).toBe(5);
    expect(readString("k")).toBeNull();
    expect(writeJson("k", { a: 1 })).toBe(false);
    expect(writeString("k", "v")).toBe(false);
  });
});

describe("sanitizePreferences", () => {
  it("keeps known settings of the right kind and clamps the log cap", () => {
    expect(sanitizePreferences({ theme: "dark", palette: "nope", textScale: "110", logWrap: false, logMaxLines: 5, toString: 1, extra: true })).toEqual({
      theme: "dark",
      logWrap: false,
      logMaxLines: 1_000,
    });
  });

  it("ignores anything that isn't an object", () => {
    expect(sanitizePreferences(null)).toEqual({});
    expect(sanitizePreferences(["dark"])).toEqual({});
  });

  it("drops the old single-scanner setting so scans join every installed scanner", () => {
    expect(sanitizePreferences({ scanner: "trivy" })).toEqual({});
    expect(sanitizePreferences({ scanWith: "grype" })).toEqual({ scanWith: "grype" });
    expect(sanitizePreferences({ scanWith: "both" })).toEqual({});
  });
});

describe("capJobs", () => {
  const job = (id: string, status: Job["status"], endedAt?: number): Job => ({ id, kind: "task", title: id, engine: "docker", status, output: [], startedAt: 0, endedAt });

  it("drops the finished jobs that ended longest ago and keeps every running one", () => {
    const list = [job("r1", "running"), job("f3", "succeeded", 3), job("r2", "running"), job("f1", "failed", 1), job("f2", "cancelled", 2)];
    expect(capJobs(list, 2).map((j) => j.id)).toEqual(["r1", "f3", "r2", "f2"]);
    expect(capJobs(list, 3)).toBe(list);
  });
});

describe("ErrorBoundary", () => {
  const fallback = ({ error }: FallbackProps) => createElement("p", null, `Fell back: ${error.message}`);
  const html = (b: ErrorBoundary) => renderToStaticMarkup(createElement(Fragment, null, b.render()));
  const crashed = () => {
    const b = new ErrorBoundary({ scope: "view", resetKey: "/b", fallback, children: createElement("span", null, "content") });
    vi.spyOn(b, "setState").mockImplementation((s) => void Object.assign(b.state, s));
    b.state = { ...b.state, ...ErrorBoundary.getDerivedStateFromError("boom") };
    return b;
  };

  it("shows the fallback in place of children that threw", () => {
    expect(html(crashed())).toBe("<p>Fell back: boom</p>");
  });

  it("tries again on reset, or when the route changes after a crash", () => {
    const reset = crashed();
    reset.reset();
    expect(html(reset)).toBe("<span>content</span>");

    const moved = crashed();
    // The update that navigated here is the one that threw, so it keeps the fallback.
    moved.componentDidUpdate({ ...moved.props, resetKey: "/a" }, { error: null, componentStack: null });
    expect(moved.state.error).not.toBeNull();
    moved.componentDidUpdate({ ...moved.props, resetKey: "/a" }, { ...moved.state });
    expect(moved.state.error).toBeNull();
  });

  it("copies the version, route and stack", () => {
    const error = new Error("boom");
    const report = crashReport(error, "\n    at Page", "0.1.1", "/containers");
    expect(report).toContain("Quayside 0.1.1");
    expect(report).toContain("Route: /containers");
    expect(report).toContain("Error: boom");
    expect(report).toContain("Component stack:\n    at Page");
  });
});

describe("appendLog", () => {
  it("keeps whole lines and counts what it drops", () => {
    const line = "x".repeat(1023) + "\n";
    let log = { text: "", dropped: 0, next: 0 };
    for (let i = 0; i < 5000; i++) log = appendLog(log, { text: line, next: log.next + line.length });
    expect(log.text.length).toBeLessThanOrEqual(4 * 1024 * 1024);
    expect(log.text.startsWith("x")).toBe(true);
    expect(log.dropped + log.text.split("\n").length - 1).toBe(5000);
  });

  it("starts over when the log was replaced", () => {
    const log = appendLog({ text: "old\n", dropped: 3, next: 100 }, { text: "new\n", next: 4 });
    expect(log).toEqual({ text: "new\n", dropped: 0, next: 4 });
  });
});

describe("app roles", () => {
  const c = (name: string, extra: Partial<AppContainer> = {}): AppContainer => ({
    name,
    role: "main",
    sidecarOf: null,
    containerId: `id-${name}`,
    containerName: `shop-${name}-1`,
    image: "img",
    build: false,
    state: "running",
    health: null,
    healthcheck: false,
    exitCode: null,
    ports: [],
    networks: [],
    mounts: [],
    ...extra,
  });
  const app = (containers: AppContainer[], edges: AppModel["edges"] = []): Pick<AppModel, "workloads" | "edges"> => ({
    workloads: containers.map((x) => ({ name: x.name, replicas: 1, containers: [x] })),
    edges,
  });

  it("reads init containers by how they finished", () => {
    expect(serviceLamp(c("migrate", { role: "init", state: "exited", exitCode: 0 })).label).toBe("Completed");
    expect(serviceLamp(c("migrate", { role: "init", state: "exited", exitCode: 3 }))).toMatchObject({ tone: "danger", label: "Failed (exit 3)" });
    expect(serviceLamp(c("migrate", { role: "init", state: "running" })).label).toBe("Running");
    expect(serviceLamp(c("web", { state: "exited", exitCode: 0 })).label).toBe("Exited");
    expect(serviceLamp(c("web", { state: null })).label).toBe("Not started");
  });

  it("counts an app as up from its status, not its running containers", () => {
    const status = { phase: "partial" as const, longRunning: 3, longRunningUp: 2, inits: 1, initsDone: 1, detail: null };
    expect(appLamp({ status }).label).toBe("2 of 3 running");
    expect(appLamp({ status: { ...status, phase: "up" } }).label).toBe("Running");
    expect(appLamp({ status: { ...status, phase: "failed" } }).tone).toBe("danger");
    // A finished init container doesn't keep Stop from being offered.
    expect(allRunning(app([c("web"), c("migrate", { role: "init", state: "exited", exitCode: 0 })]))).toBe(true);
    expect(allRunning(app([c("web"), c("db", { state: "exited" })]))).toBe(false);
  });

  it("lists and draws sidecars with their main, and init steps first", () => {
    const a = app(
      [c("web"), c("proxy", { role: "sidecar", sidecarOf: "web" }), c("migrate", { role: "init", state: "exited", exitCode: 0 }), c("api")],
      [{ from: "migrate", to: "web", kind: "dependsOn", condition: "service_completed_successfully" }],
    );
    expect(appContainers(a).map((x) => x.name)).toEqual(["api", "migrate", "web", "proxy"]);
    const g = layoutAppGraph(a);
    const web = g.pos.get("web")!;
    const proxy = g.pos.get("proxy")!;
    expect(g.pos.get("migrate")!.x).toBeLessThan(web.x);
    expect(proxy.x).toBeGreaterThan(web.x);
    expect(proxy.y).toBeGreaterThan(web.y + web.h);
    expect(g.sidecars).toEqual([{ main: "web", side: "proxy" }]);
    expect(g.height).toBeGreaterThanOrEqual(proxy.y + proxy.h);
  });
});

describe("watch", () => {
  const status = (over: Partial<WatchStatus>): WatchStatus => ({
    engine: "wslc",
    app: "shop",
    file: "C:\\src\\shop\\compose.yaml",
    state: "watching",
    activity: null,
    services: ["web"],
    startedMs: 0,
    stoppedReason: null,
    remembered: true,
    events: [],
    ...over,
  });

  it("lights the header only while watching, saying what it's doing", () => {
    expect(watchLamp(null)).toBeNull();
    expect(watchLamp(status({ state: "stopped" }))).toBeNull();
    expect(watchLamp(status({}))).toMatchObject({ tone: "info", label: "Watching" });
    expect(watchLamp(status({ state: "working", activity: "Rebuilding web" }))).toMatchObject({ label: "Rebuilding web…", spin: true });
    expect(watchLamp(status({ state: "waiting" }))?.tone).toBe("warn");
  });

  it("writes paths the way the compose file does", () => {
    expect(shownPath("C:\\src\\shop\\web\\public", "C:\\src\\shop")).toBe("./web/public");
    expect(shownPath("c:\\SRC\\shop\\web", "C:\\src\\shop\\")).toBe("./web");
    expect(shownPath("C:\\src\\shop", "C:\\src\\shop")).toBe(".");
    expect(shownPath("C:\\src\\shopping\\x", "C:\\src\\shop")).toBe("C:\\src\\shopping\\x");
    expect(shownPath("D:\\other", null)).toBe("D:\\other");
  });

  it("reads rules and durations", () => {
    expect(hasWatchRules({ workloads: [{ name: "web", context: null, rules: [] }], issues: ["skipped"] })).toBe(false);
    expect(formatTook(38)).toBe("38 ms");
    expect(formatTook(4200)).toBe("4.2 s");
    expect(formatTook(65_000)).toBe("1 min 5 s");
    expect(formatTook(null)).toBeNull();
  });
});

describe("engine updates", () => {
  const podman: EngineInfo = { kind: "podman", displayName: "Podman", state: { kind: "ready", version: "5.8.10" }, executable: null, capabilities: [] };
  const versions = (advice: EngineVersions["advice"], actions: EngineVersions["actions"] = ["update"]): EngineVersions => ({
    kind: "podman",
    client: "5.8.10",
    server: "5.8.11",
    minimum: "5.0.0",
    latest: { version: "6.2.1", url: "", publishedAt: null },
    latestInMajor: { version: "5.8.11", url: "", publishedAt: null },
    advice,
    actions,
    notesUrl: "",
    checkedAt: 1,
    checkError: null,
  });

  it("recommends the update in the installed major before the next major", () => {
    const v = versions([
      { kind: "updateAvailable", from: "5.8.10", to: "5.8.11" },
      { kind: "majorAvailable", from: "5.8.10", to: "6.2.1" },
    ]);
    expect(updateStep(v, podman)).toEqual({ label: "Update to 5.8.11", action: "update", version: "5.8.11", primary: true });
    expect(versionSentence(v)).toBe("CLI 5.8.10, machine 5.8.11. 5.8.11 is available. Version 6.2.1 is out too.");
  });

  it("offers a new major without pushing it, and nothing where Quayside can't help", () => {
    expect(updateStep(versions([{ kind: "majorAvailable", from: "5.8.11", to: "6.2.1" }]), podman)?.primary).toBe(false);
    expect(updateStep(versions([{ kind: "updateAvailable", from: "5.8.10", to: "5.8.11" }], []), podman)).toBeNull();
    const missing: EngineInfo = { ...podman, state: { kind: "missing", installUrl: "" } };
    expect(updateStep(versions([], ["install"]), missing)?.action).toBe("install");
  });
});
describe("moving to another engine", () => {
  const plan: MovePlan = {
    source: "docker",
    apps: [
      { name: "shop", file: "C:\\shop\\compose.yaml", services: ["db", "web"], running: true, volumes: ["shop_db"], images: ["nginx:1.29-alpine", "postgres:17-alpine"], skip: null },
      { name: "old", file: null, services: ["cache"], running: false, volumes: ["old_data"], images: ["redis:8"], skip: "No compose file." },
    ],
    containers: [{ name: "tool", image: "tool:1", running: true, volumes: ["scratch"], skip: null }],
    volumes: [
      { name: "shop_db", usedBy: ["shop-db-1"] },
      { name: "scratch", usedBy: ["tool"] },
      { name: "spare", usedBy: [] },
    ],
    images: [
      { reference: "postgres:17-alpine", sizeBytes: 100, usedBy: ["shop-db-1"] },
      { reference: "tool:1", sizeBytes: 5, usedBy: ["tool"] },
      { reference: "alpine:3.21", sizeBytes: 3, usedBy: [] },
    ],
  };

  it("brings the volumes and images an app or container uses", () => {
    const s = moveSelection(plan, new Set(["shop", "old"]), new Set(["tool"]), new Set(["spare"]), new Set());
    expect([...s.volumes].sort()).toEqual(["scratch", "shop_db", "spare"]);
    expect([...s.images].sort()).toEqual(["postgres:17-alpine", "tool:1"]);
    expect(s.volumesWith.get("shop_db")).toBe("shop");
    expect(s.volumesWith.has("old_data")).toBe(false);
    expect(s.bytes).toBe(105);
  });
});
describe("engineList", () => {
  it("names the engines this computer can run, Apple's included on a Mac", async () => {
    const { engineList } = await import("../pages/Welcome");
    expect(engineList(["wslc", "docker", "podman"])).toBe("WSL Containers, Docker Engine or Podman");
    expect(engineList(["docker", "podman", "apple"])).toBe("Docker Engine, Podman or Apple's containers");
  });
});
describe("enginesElsewhere", () => {
  const found = (kind: EngineInfo["kind"]) => ({ kind }) as EngineInfo;
  it("lists the engines this computer can't run, with why", async () => {
    const { enginesElsewhere } = await import("../lib/engine");
    expect(enginesElsewhere([found("wslc"), found("docker"), found("podman")])).toEqual([
      { kind: "apple", displayName: "Apple Containers", reason: "Needs a Mac with Apple silicon." },
    ]);
    expect(enginesElsewhere([found("docker"), found("podman")]).map((e) => e.kind)).toEqual(["wslc", "apple"]);
  });
  it("lists nothing until the backend has found engines", async () => {
    const { enginesElsewhere } = await import("../lib/engine");
    expect(enginesElsewhere([])).toEqual([]);
  });
});
describe("imageKey", () => {
  it("tells apart the rows the engine lists for each tag of one image", async () => {
    const { imageKey } = await import("../pages/Images");
    const base = { id: "sha256:abc", sizeBytes: null, createdAt: null, containers: null };
    const keys = [
      imageKey({ ...base, repository: "app", tag: "1.0" }),
      imageKey({ ...base, repository: "app", tag: "latest" }),
      imageKey({ ...base, repository: null, tag: null }),
    ];
    expect(new Set(keys).size).toBe(3);
  });
});
describe("textHash", () => {
  it("differs for texts that only differ in the middle", async () => {
    const { textHash } = await import("../components/FilePreview");
    const edge = "x".repeat(100);
    expect(textHash(`${edge}a${edge}`)).not.toBe(textHash(`${edge}b${edge}`));
    expect(textHash(`${edge}a${edge}`)).toBe(textHash(`${edge}a${edge}`));
  });
});
describe("a failed call's help", () => {
  const pull: Call = {
    id: 7,
    at: 1_000,
    kind: "command",
    operation: "wslc image pull",
    detail: "wslc.exe image pull shop/api:1.4",
    durationMs: 2_140,
    outcome: "error",
    status: "1",
    error: "Pull access denied for shop/api",
    output: "Trying to pull...\nError response from daemon: pull access denied",
  };

  it("gives Diagnose the command, exit code, output and when it ran", () => {
    expect(callFacts(pull)).toEqual({
      kind: "engine command",
      title: "wslc image pull",
      error: "Pull access denied for shop/api",
      detail: "wslc.exe image pull shop/api:1.4\nExit code 1",
      output: ["Trying to pull...", "Error response from daemon: pull access denied"],
      startedMs: 1_000,
      endedMs: 3_140,
    });
  });

  it("files an issue with the details and the output's tail, without breaking its code fences", () => {
    const long = { ...pull, output: "```\n" + "x".repeat(5_000) + "\nthe end" };
    const { title, body } = callIssue(long, { version: "0.5.0", engine: "WSL Containers 3.1.0", platform: "Windows" });
    expect(title).toBe("wslc image pull: Pull access denied for shop/api");
    expect(body).toContain("wslc.exe image pull shop/api:1.4\nExit code: 1\nError: Pull access denied for shop/api");
    expect(body).toContain("the end");
    expect(body).not.toContain("x".repeat(3_500));
    expect(body.match(/^```$/gm)?.length).toBe(4);
    expect(body).toContain("Quayside 0.5.0 · WSL Containers 3.1.0 · Windows");
  });
});

describe("nextSelection", () => {
  const ids = ["a", "b", "c", "d", "e"];

  it("selects every row between the anchor and a Shift+clicked row", () => {
    const first = nextSelection(new Set(), ids, new Set(["b"]), null, false);
    const ranged = nextSelection(first.selected, ids, new Set(["b", "e"]), first.anchor, true);
    expect([...ranged.selected].sort()).toEqual(["b", "c", "d", "e"]);
    expect(ranged.anchor).toBe("e");
  });

  it("clears the range when the Shift+clicked row is being deselected", () => {
    const all = new Set(ids);
    const ranged = nextSelection(all, ids, new Set(["a", "b", "c", "e"]), "a", true);
    expect([...ranged.selected].sort()).toEqual(["e"]);
  });

  it("toggles one row without Shift and keeps rows owned by other tables", () => {
    const result = nextSelection(new Set(["other"]), ids, new Set(["c"]), "a", false);
    expect([...result.selected].sort()).toEqual(["c", "other"]);
  });
});

describe("githubOwner", () => {
  it("reads the owner from names, handles and pasted links", () => {
    expect(githubOwner("dotnet")).toBe("dotnet");
    expect(githubOwner(" @IEvangelist ")).toBe("ievangelist");
    expect(githubOwner("ghcr.io/dotnet/aspire-dashboard:9.0")).toBe("dotnet");
    expect(githubOwner("https://github.com/orgs/home-assistant/packages")).toBe("home-assistant");
    expect(githubOwner("github.com/linuxserver?tab=packages")).toBe("linuxserver");
  });

  it("rejects text that can't be an owner, so Explore doesn't send it to GitHub", () => {
    expect(githubOwner("")).toBeNull();
    expect(githubOwner("dotnet sdk")).toBeNull();
    expect(githubOwner("nginx:latest")).toBeNull();
    expect(githubOwner("-dotnet")).toBeNull();
    expect(githubOwner("ghcr.io/")).toBeNull();
    expect(githubOwner("a".repeat(40))).toBeNull();
  });
});
