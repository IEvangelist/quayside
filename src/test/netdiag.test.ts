import { describe, expect, it } from "vitest";
import type { Job } from "../lib/activity";
import { matchTarget, splitTarget, targetOptions, traceMarkdown, traceState, type NetEndpoint, type TraceReport } from "../lib/netdiag";

const endpoint = (name: string, extra: Partial<NetEndpoint> = {}): NetEndpoint => ({
  id: `id-${name}`,
  name,
  service: null,
  project: null,
  running: true,
  ports: [],
  udpPorts: [],
  networks: [],
  ...extra,
});

const api = endpoint("storefront-api-1", { service: "api", project: "storefront", networks: ["storefront_backend", "storefront_frontend"], ports: [8080] });
const db = endpoint("storefront-db-1", { service: "db", project: "storefront", networks: ["storefront_backend"], ports: [5432] });
const dashboard = endpoint("aspire-dashboard", { networks: ["bridge"], ports: [18888, 18889] });
const stopped = endpoint("old", { running: false });

describe("trace targets", () => {
  it("reads names, ports and URLs like the backend", () => {
    expect(splitTarget("db")).toEqual({ host: "db", port: null, url: false, protocol: null });
    expect(splitTarget(" db:5432 ")).toEqual({ host: "db", port: 5432, url: false, protocol: null });
    expect(splitTarget("https://web/health")).toEqual({ host: "web", port: 443, url: true, protocol: null });
    expect(splitTarget("http://web:8081/")).toEqual({ host: "web", port: 8081, url: true, protocol: null });
    expect(splitTarget("[::1]:80")).toEqual({ host: "::1", port: 80, url: false, protocol: null });
    expect(splitTarget("dns:53/UDP")).toEqual({ host: "dns", port: 53, url: false, protocol: "udp" });
    expect(splitTarget("http://web/udp").protocol).toBeNull();
  });

  it("suggests service names within an app, running and shared first", () => {
    const options = targetOptions([stopped, dashboard, db, api], api);
    expect(options.map((o) => o.value)).toEqual(["db", "aspire-dashboard", "old"]);
    expect(options[0].shared).toBe(true);
    expect(options[1].shared).toBe(false);
    expect(matchTarget(options, "db:5432")?.endpoint).toBe(db);
    expect(matchTarget(options, "storefront-db-1")?.endpoint).toBe(db);
    expect(matchTarget(options, "example.com:443")).toBeUndefined();
  });
});

describe("trace reports", () => {
  const report: TraceReport = {
    engine: "wslc",
    source: "storefront-web-1",
    target: "db",
    host: "db",
    port: 5432,
    protocol: "tcp",
    url: null,
    targetContainer: "storefront-db-1",
    helperImage: "busybox:1.37",
    startedMs: Date.UTC(2026, 11, 18, 23, 0),
    steps: [
      {
        id: "resolve",
        title: "Look up db",
        status: "fail",
        summary: "db doesn't resolve",
        explanation: "web asked the engine's DNS server at 127.0.0.11.",
        evidence: [{ command: "wslc run --rm --network container:storefront-web-1 busybox:1.37 nslookup db. 127.0.0.11", output: "Server:\t\t127.0.0.11" }],
        elapsedMs: 0,
      },
      { id: "connect", title: "Connect to db:5432", status: "skipped", summary: "Nothing to connect to: db didn't resolve.", explanation: null, evidence: [], elapsedMs: null },
    ],
    verdict: {
      status: "fail",
      summary: "web and db aren't on a shared network, so web can't reach it.",
      fix: "Connect web to storefront_backend.",
      snippet: "services:\n  web:\n    networks: [frontend, backend]",
    },
  };

  it("copies as Markdown with the verdict, fix and evidence", () => {
    const md = traceMarkdown(report);
    expect(md).toContain("# Trace: storefront-web-1 → db:5432");
    expect(md).toContain("- Engine: WSL Containers");
    expect(md).toContain("- To: db (storefront-db-1), port 5432");
    expect(md).toContain("**Not reachable.** web and db aren't on a shared network");
    expect(md).toContain("**Fix:** Connect web to storefront_backend.");
    expect(md).toContain("```\nservices:\n  web:\n    networks: [frontend, backend]\n```");
    expect(md).toContain("1. **Look up db**: Failed. db doesn't resolve. (<10 ms)");
    expect(md).toContain("   $ wslc run --rm --network container:storefront-web-1 busybox:1.37 nslookup db. 127.0.0.11");
    expect(md).toContain("2. **Connect to db:5432**: Skipped. Nothing to connect to: db didn't resolve.\n");
    expect(md).not.toMatch(/\n{3}/);
  });

  it("marks UDP traces", () => {
    const md = traceMarkdown({ ...report, target: "dns", host: "dns", port: 53, protocol: "udp", targetContainer: null });
    expect(md).toContain("# Trace: storefront-web-1 → dns:53/udp");
    expect(md).toContain("- To: dns, UDP port 53");
  });
});

describe("trace jobs", () => {
  const job = (status: Job["status"], report: TraceReport | null, error?: Job["error"]): Job => ({
    id: "t1",
    kind: "trace",
    title: "Trace web → db",
    engine: "wslc",
    status,
    output: [],
    startedAt: 0,
    trace: { key: "wslc:app:storefront", report },
    error,
  });
  const report = { verdict: null, steps: [] } as unknown as TraceReport;

  it("shows the latest job's report, running or finished", () => {
    expect(traceState(undefined)).toEqual({ phase: "idle" });
    expect(traceState(job("running", null))).toEqual({ phase: "running", report: null });
    expect(traceState(job("succeeded", report))).toEqual({ phase: "done", report });
    expect(traceState(job("cancelled", report))).toEqual({ phase: "cancelled", report });
    const error = { code: "command" as const, message: "Boom", detail: null };
    expect(traceState(job("failed", null, error))).toEqual({ phase: "error", error, report: null });
  });
});
