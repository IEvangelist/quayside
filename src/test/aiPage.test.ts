import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Job } from "../lib/activity";
import type { AppModel, BuildRecord, Container, ScanReport, Vulnerability } from "../lib/api";
import { clearExplanations, explanationsNow, HISTORY_KEY, MAX_ANSWER_CHARS, MAX_EXPLANATIONS, recordExplanation, reloadExplanations, askAgainInput } from "../lib/aiHistory";
import { agentActivity, attentionList, explainables, explainSummary, parseAgentCall, topVulnerabilities } from "../lib/aiPage";
import type { Call } from "../lib/diagnostics";
import type { Insight } from "../lib/insights";

const NOW = Date.UTC(2026, 11, 19, 12);

const container = (over: Partial<Container>): Container => ({
  id: "c1",
  name: "web",
  image: "nginx:1.29",
  command: null,
  state: "running",
  health: null,
  status: "Up 3 hours",
  createdAt: 100,
  ports: [],
  composeProject: null,
  composeService: null,
  networks: [],
  ...over,
});

const app = (name: string, phase: AppModel["status"]["phase"], over: Partial<AppModel> = {}): AppModel => ({
  name,
  provider: "compose",
  file: `C:\\src\\${name}\\compose.yaml`,
  dir: `C:\\src\\${name}`,
  workloads: [],
  networks: [],
  volumes: [],
  endpoints: [],
  edges: [],
  status: { phase, longRunning: 3, longRunningUp: 2, inits: 0, initsDone: 0, detail: null },
  running: 2,
  openedMs: 0,
  missing: false,
  watch: { workloads: [], issues: [] },
  ...over,
});

const build = (id: string, status: BuildRecord["status"], startedMs: number, tag = "shop-api"): BuildRecord => ({
  id,
  engine: "wslc",
  spec: { context: "C:\\src\\api", tags: [tag], buildArgs: [], noCache: false, pull: false },
  status,
  startedMs,
  finishedMs: startedMs + 1000,
  progress: { steps: [{ index: 1, total: 2, instruction: "RUN npm ci", status: status === "failed" ? "failed" : "done", output: [] }], exporting: false, error: null },
  error: status === "failed" ? "process \"npm ci\" exited with 1\nmore detail" : null,
  logBytes: 0,
});

const vuln = (id: string, severity: Vulnerability["severity"], fixed: string | null, pkg = "openssl"): Vulnerability => ({ id, severity, package: pkg, installed: "3.0.1", fixed, title: null, url: null });

const report = (image: string, vulnerabilities: Vulnerability[]): ScanReport => ({
  image,
  imageId: null,
  engine: "wslc",
  scanner: "trivy",
  scannerVersion: null,
  scannedMs: NOW,
  summary: { critical: 0, high: 0, medium: 0, low: 0, unknown: 0, fixable: 0 },
  vulnerabilities,
  scanners: [],
});

describe("What the assistant can diagnose", () => {
  it("finds what's wrong on this engine from data Quayside already has, most urgent first", () => {
    const jobs: Job[] = [
      { id: "j1", kind: "pull", title: "Pull redis:9", engine: "wslc", status: "failed", output: [], startedAt: NOW - 5000, endedAt: NOW - 4000, error: { code: "command", message: "manifest unknown\nat registry", detail: null } },
      // A build job is the same build the history lists; it's offered once, from the history.
      { id: "b2", kind: "build", title: "Build shop-api", engine: "wslc", status: "failed", output: [], startedAt: NOW - 9000 },
      { id: "j3", kind: "pull", title: "Pull alpine", engine: "podman", status: "failed", output: [], startedAt: NOW },
      { id: "j4", kind: "task", title: "Start blog", engine: "wslc", status: "running", output: [], startedAt: NOW },
    ];
    const items = explainables({
      engine: "wslc",
      now: NOW,
      containers: [
        container({ id: "ok", name: "fine" }),
        container({ id: "sick", name: "api", health: "unhealthy", status: "Up 2 minutes (unhealthy)", composeProject: "shop" }),
        container({ id: "crash", name: "crash-demo", state: "exited", status: "Exited (3) 1 minute ago", image: "alpine:3.20" }),
        container({ id: "clean", name: "job", state: "exited", status: "Exited (0) 1 minute ago" }),
      ],
      apps: [app("shop", "unhealthy"), app("half", "partial"), app("blog", "failed"), app("calm", "up")],
      jobs,
      builds: [build("b1", "failed", NOW - 86_400_000 * 30, "old"), build("b2", "failed", NOW - 9000), build("b0", "succeeded", NOW - 20_000)],
    });

    expect(items.map((i) => i.key)).toEqual(["container:sick", "app:shop", "job:j1", "build:b2", "container:crash", "app:half"]);
    const byKey = Object.fromEntries(items.map((i) => [i.key, i]));
    expect(byKey["container:sick"]).toMatchObject({ fact: "Failing its health check · Up 2 minutes · in shop", request: { label: "Diagnose", subject: "api" } });
    expect(byKey["container:crash"].fact).toBe("Exit code 3 · 1 minute ago · alpine:3.20");
    expect(byKey["container:crash"].request.input()).toEqual({ assist: "container", engine: "wslc", id: "crash", trouble: "stopped" });
    expect(byKey["app:half"].fact).toBe("2 of 3 services running");
    expect(byKey["job:j1"]).toMatchObject({ fact: "manifest unknown", href: null, request: { label: "Diagnose", subject: "Pull redis:9" } });
    expect(byKey["build:b2"]).toMatchObject({ name: "shop-api", fact: 'RUN step failed: process "npm ci" exited with 1', request: { subject: "Build shop-api" } });
  });

  it("uses preflight reports Quayside already ran, and offers to fix the first problem", () => {
    const shop = app("shop", "notStarted");
    const finding = { id: "port", kind: "port-in-use", severity: "problem" as const, containers: ["web"], title: "Port 8080 is taken", detail: "", fix: "", snippet: null };
    const items = explainables({
      engine: "wslc",
      apps: [shop],
      preflights: new Map([[shop.file!, { checkedMs: 5, findings: [finding, { ...finding, id: "env", title: "API_KEY isn't set" }, { ...finding, id: "w", severity: "warning" as const }] }]]),
    });
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: "checks", href: "/apps/shop?tab=checks", fact: "Port 8080 is taken, and 1 more problem", request: { label: "Fix with AI", subject: "Port 8080 is taken" } });
    expect(items[0].request.input()).toMatchObject({ assist: "fix", file: shop.file, finding: { id: "port" } });
  });

  it("picks the most severe findings: critical, then fixable, then images in use", () => {
    const reports = [
      report("idle:1", [vuln("CVE-3", "critical", "3.0.9"), vuln("CVE-9", "medium", "1")]),
      report("web:1", [vuln("CVE-2", "high", "3.0.7"), vuln("CVE-1", "critical", null), vuln("CVE-4", "critical", "3.0.8"), vuln("CVE-5", "high", null)]),
    ];
    const top = topVulnerabilities(reports, new Set(["web:1"]), 4);
    expect(top.map((t) => `${t.report.image} ${t.vulnerability.id}`)).toEqual(["web:1 CVE-4", "idle:1 CVE-3", "web:1 CVE-1", "web:1 CVE-2"]);

    const items = explainables({ engine: "wslc", reports, containers: [container({ image: "web:1" })] });
    expect(items[0]).toMatchObject({ kind: "vulnerability", status: { severity: "critical" }, fact: "openssl 3.0.1 in web:1 · fixed in 3.0.8", request: { label: "Explain", subject: "CVE-4 in openssl" } });
    expect(items.filter((i) => i.kind === "vulnerability")).toHaveLength(5);
  });

  it("says what's waiting in a sentence when AI is off", () => {
    const items = explainables({
      engine: "wslc",
      containers: [container({ id: "a", state: "exited", status: "Exited (1)" }), container({ id: "b", state: "restarting", status: "Restarting" })],
      builds: [build("b", "failed", Date.now())],
    });
    expect(explainSummary(items)).toBe("2 containers in trouble and 1 failed job or build");
    expect(explainSummary([])).toBe("");
  });
});

describe("Needs attention: insights and what the assistant can diagnose, once each", () => {
  const insight = (over: Partial<Insight> & Pick<Insight, "id" | "kind" | "severity" | "subject">): Insight => ({ title: over.id, detail: "", recommendation: "", evidence: [], action: null, ...over });

  it("drops what an insight already covers, keeps the rest, and puts problems first", () => {
    const shop = app("shop", "unhealthy");
    const finding = { id: "port", kind: "port-in-use", severity: "problem" as const, containers: ["web"], title: "Port 8080 is taken", detail: "", fix: "", snippet: null };
    const items = explainables({
      engine: "wslc",
      now: NOW,
      containers: [
        container({ id: "sick123456", name: "api", health: "unhealthy", status: "Up 2 minutes (unhealthy)", composeProject: "shop" }),
        container({ id: "crash", name: "crash-demo", state: "exited", status: "Exited (3) 1 minute ago" }),
      ],
      apps: [shop],
      preflights: new Map([[shop.file!, { checkedMs: 5, findings: [finding] }]]),
      builds: [build("b2", "failed", NOW - 9000)],
      reports: [report("web:1", [vuln("CVE-1", "critical", "3.0.9")]), report("idle:1", [vuln("CVE-2", "high", null)])],
    });
    const unhealthy = insight({ id: "unhealthy:sick", kind: "unhealthy", severity: "problem", subject: { kind: "container", id: "sick", name: "api" } });
    const checks = insight({ id: "appChecks:shop", kind: "appChecks", severity: "warning", subject: { kind: "app", id: "shop", name: "shop" } });
    const fixable = insight({ id: "fixable:web:1", kind: "fixableVulnerabilities", severity: "warning", subject: { kind: "image", id: "web:1", name: "web:1" } });
    const cache = insight({ id: "buildCache", kind: "buildCache", severity: "info", subject: { kind: "engine", id: "", name: "Docker Engine" } });
    // A dismissed insight still covers its item, so dismissing doesn't bring it back in other words.
    const crashed = insight({ id: "crashed:crash", kind: "crashed", severity: "warning", subject: { kind: "container", id: "crash", name: "crash-demo" } });
    const containers = [container({ id: "sick123456", name: "api", composeProject: "shop" })];

    const list = attentionList([unhealthy, checks, fixable, cache], [unhealthy, checks, fixable, cache, crashed], items, containers);
    expect(list.map((e) => e.key)).toEqual(["insight:unhealthy:sick", "build:b2", "insight:appChecks:shop", "insight:fixable:web:1", `vulnerability:idle:1:CVE-2:openssl`, "insight:buildCache"]);
    expect(new Set(list.map((e) => e.key)).size).toBe(list.length);
    // The unhealthy container, its app, the app's checks, the crash and web:1's finding are each covered by an insight.
    for (const gone of ["container:sick123456", "app:shop", "checks:shop", "container:crash", "vulnerability:web:1:CVE-1:openssl"]) expect(list.some((e) => e.key === gone)).toBe(false);
    const buildEntry = list.find((e) => e.key === "build:b2");
    expect(buildEntry).toMatchObject({ source: "explain", severity: "problem", item: { request: { label: "Diagnose" } } });
  });

  it("without insights, everything the assistant can diagnose is listed", () => {
    const items = explainables({ engine: "wslc", containers: [container({ id: "crash", name: "crash-demo", state: "exited", status: "Exited (3)" })] });
    expect(attentionList([], [], items).map((e) => [e.key, e.severity])).toEqual([["container:crash", "warning"]]);
  });
});

describe("Recent sessions", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), clear: () => store.clear() });
    reloadExplanations();
  });
  afterEach(() => vi.unstubAllGlobals());

  const input = { assist: "failure" as const, engine: "wslc" as const, job: { kind: "pull", title: "Pull x", error: "SECRET_TOKEN=abc failed", output: ["password=hunter2"] } };

  it("keeps the answer, never the facts that were sent", () => {
    recordExplanation({ title: "Explain This Failure", subject: "Pull x", provider: "GitHub Copilot", model: "gpt-5", text: "The registry refused the pull.", input, at: 1 });
    const stored = localStorage.getItem(HISTORY_KEY)!;
    expect(stored).toContain("The registry refused the pull.");
    expect(stored).not.toContain("hunter2");
    expect(stored).not.toContain("SECRET_TOKEN");
    // This session can still ask again with the facts it had; after a restart, only by name.
    expect(askAgainInput(explanationsNow()[0])).toBe(input);
    reloadExplanations();
    expect(explanationsNow()[0]).toMatchObject({ subject: "Pull x", provider: "GitHub Copilot", model: "gpt-5", ask: null, href: null });
    expect(askAgainInput(explanationsNow()[0])).toBeNull();
  });

  it("keeps a background diagnosis marked as one, with what it used", () => {
    const usage = { inputTokens: 5000, outputTokens: 200, credits: 0.03 };
    recordExplanation({ title: "Diagnose", subject: "api keeps restarting", provider: "GitHub Copilot", model: "Auto", text: "It exits 1.", input, background: true, usage });
    localStorage.setItem(HISTORY_KEY, JSON.stringify([...JSON.parse(localStorage.getItem(HISTORY_KEY)!), { id: "y", title: "Explain", subject: "web", provider: "p", model: "m", text: "t", at: 1, background: "yes", usage: { inputTokens: "many" } }]));
    reloadExplanations();
    const [entry, odd] = explanationsNow();
    expect(entry).toMatchObject({ background: true, usage });
    expect(odd.background).toBeUndefined();
    expect(odd.usage).toBeUndefined();
  });

  it("can ask again across restarts when Quayside gathers the facts itself", () => {
    recordExplanation({ title: "Explain Why It Stopped", subject: "web", provider: "Ollama", model: "llama3.2", text: "Exit 3.", input: { assist: "container", engine: "wslc", id: "abc", trouble: "stopped" } });
    reloadExplanations();
    const [entry] = explanationsNow();
    expect(entry.href).toBe("/containers/abc");
    expect(askAgainInput(entry)).toEqual({ assist: "container", engine: "wslc", id: "abc", trouble: "stopped" });
  });

  it("caps how many it keeps and how long each answer is, newest first, one per question", () => {
    for (let i = 0; i < MAX_EXPLANATIONS + 5; i++) recordExplanation({ title: "Explain", subject: `s${i}`, provider: "p", model: "m", text: `answer ${i}`, input, at: i });
    recordExplanation({ title: "Explain", subject: "s24", provider: "p", model: "m", text: "x".repeat(MAX_ANSWER_CHARS + 10), input, at: 99 });
    const list = explanationsNow();
    expect(list).toHaveLength(MAX_EXPLANATIONS);
    expect(list[0]).toMatchObject({ subject: "s24", truncated: true });
    expect(list[0].text).toHaveLength(MAX_ANSWER_CHARS);
    expect(list.filter((e) => e.subject === "s24")).toHaveLength(1);
    expect(list.at(-1)!.subject).toBe("s5");
    expect(recordExplanation({ title: "Explain", subject: "empty", provider: "p", model: "m", text: "  ", input })).toBeNull();
  });

  it("ignores what it can't read, and clears", () => {
    localStorage.setItem(HISTORY_KEY, JSON.stringify([{ id: "x" }, { id: "ok", title: "Explain", subject: "web", provider: "p", model: "m", text: "t", at: 1, ask: { assist: "failure", engine: "wslc" } }]));
    reloadExplanations();
    expect(explanationsNow()).toHaveLength(1);
    expect(explanationsNow()[0].ask).toBeNull();
    clearExplanations();
    expect(explanationsNow()).toEqual([]);
    expect(JSON.parse(localStorage.getItem(HISTORY_KEY)!)).toEqual([]);
  });
});

describe("Agent activity", () => {
  let id = 0;
  const call = (at: number, detail: string, operation: string, outcome: Call["outcome"] = "ok", status: string | null = null): Call => ({ id: ++id, at, kind: "mcp", operation, detail, durationMs: 3, outcome, status, error: null });

  it("reads who asked for what from the call log", () => {
    expect(parseAgentCall(call(0, 'Visual Studio Code · list_containers {"running":true}', "MCP · list_containers"))).toEqual({ agent: "Visual Studio Code", tool: "list_containers", resource: null });
    expect(parseAgentCall(call(0, "Claude · read quayside://containers", "MCP · list_containers"))).toEqual({ agent: "Claude", tool: "list_containers", resource: "quayside://containers" });
    expect(parseAgentCall(call(0, "Copilot · pull_image {}", "MCP · pull_image"))?.agent).toBe("Copilot");
    expect(parseAgentCall({ ...call(0, "x", "wslc ps"), kind: "command" })).toBeNull();
  });

  it("folds an agent repeating itself into one row, newest first, with your answers", () => {
    const calls = [
      call(1_000, "VS Code · list_containers {}", "MCP · list_containers"),
      call(2_000, "VS Code · list_containers {}", "MCP · list_containers"),
      call(3_000, "VS Code · list_containers {}", "MCP · list_containers"),
      call(4_000, "VS Code · stop_container {}", "MCP · stop_container", "rejected", "Denied by you"),
      call(5_000, "VS Code · stop_container {}", "MCP · stop_container", "ok", "Allowed by you"),
      call(6_000, "Claude · list_containers {}", "MCP · list_containers"),
      // Long after the last list: a new row, not part of the earlier run.
      call(500_000, "VS Code · list_containers {}", "MCP · list_containers"),
      { ...call(7_000, "wslc ps", "wslc container list"), kind: "command" as const },
    ];
    const rows = agentActivity(calls);
    expect(rows.map((r) => [r.agent, r.tool, r.count, r.outcome.label])).toEqual([
      ["VS Code", "list_containers", 1, "Answered"],
      ["Claude", "list_containers", 1, "Answered"],
      ["VS Code", "stop_container", 1, "Allowed by you"],
      ["VS Code", "stop_container", 1, "Denied by you"],
      ["VS Code", "list_containers", 3, "Answered"],
    ]);
    expect(rows[3].outcome.tone).toBe("warn");
    expect(rows[4].at).toBe(3_000);
    expect(agentActivity(calls, 2)).toHaveLength(2);
  });
});
