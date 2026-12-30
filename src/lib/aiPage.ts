import { CircleX, TriangleExclamationPoint } from "lucide-react";
import { containerLamp, statusText, type LampSpec } from "../components/status";
import { buildFailureRequest, buildName, containerTrouble, jobFacts, TROUBLE_LABEL, type AssistRequest } from "./ai";
import type { Job } from "./activity";
import { OLD_TITLES, type AnswerQuestion, type AssistKind } from "./aiHistory";
import type { AppModel, BuildRecord, Container, EngineKind, Preflight, ScanReport, Severity, Vulnerability } from "./api";
import { appLamp } from "./apps";
import type { Call } from "./diagnostics";
import { t } from "./i18n";
import type { Insight, InsightSeverity } from "./insights";

/**
 * The AI page reads what Quayside already knows, from the lists and reports it keeps anyway, and
 * turns it into what can be explained right now. Nothing here asks the engine anything. Text is read
 * in the window's language when an item is made, so the page makes them again when it changes.
 */

export type ExplainKind = "container" | "app" | "checks" | "job" | "build" | "vulnerability";

export interface ExplainItem {
  key: string;
  kind: ExplainKind;
  /** What it is: a container, app or image name, or a job's title. */
  name: string;
  /** Where it lives in Quayside. */
  href: string | null;
  /** A lamp in the app's own vocabulary, or a severity for vulnerabilities. */
  status: { lamp: LampSpec } | { severity: Severity };
  /** One line of fact Quayside already has. */
  fact: string;
  /** Lower comes first: 0 is still going wrong, 1 went wrong, 2 and 3 are critical and high findings. */
  rank: number;
  /** When it happened, for ordering within a rank. */
  at: number;
  /** What it's about, to match an insight on the same thing: a container's ID, an app's name, an image's reference. */
  subject: string;
  request: AssistRequest;
  /** What its earlier answers are found by in the AI history, whatever language they were asked in. */
  question: AnswerQuestion;
}

export interface ExplainSources {
  engine: EngineKind;
  containers?: Container[];
  apps?: AppModel[];
  /** Preflight reports Quayside already ran, by compose file. Never run just for this. */
  preflights?: Map<string, Preflight>;
  jobs?: Job[];
  builds?: BuildRecord[];
  /** Full scan reports (with findings) for the riskiest images. */
  reports?: ScanReport[];
  now?: number;
}

/** Failed builds older than this have usually been dealt with, or forgotten on purpose. */
export const BUILD_WINDOW_MS = 7 * 24 * 3_600_000;
export const MAX_JOBS = 5;
export const MAX_VULNERABILITIES = 5;

const FAILED: LampSpec = {
  tone: "danger",
  get label() {
    return t("aiPage.lamp.failed", "Failed");
  },
  icon: CircleX,
};

const firstLine = (text: string) => text.split(/\r?\n/).find((l) => l.trim())?.trim() ?? "";

/** What an item's answers are found by: its assist, its subject, and the title 0.12.0 kept them under. */
const question = (assist: AssistKind, request: AssistRequest, title: string): AnswerQuestion => ({ assist, subject: request.subject, titles: [title] });

/**
 * App actions' job titles, as pages/Apps.tsx names them in the window's language ("Start shop"), each
 * as the text before and after the app's name.
 */
function appTaskTitles(): [string, string][] {
  const app = "\u0000";
  return [
    t("apps.task.start", "Start {{app}}", { app }),
    t("apps.task.stop", "Stop {{app}}", { app }),
    t("apps.task.restart", "Restart {{app}}", { app }),
    t("apps.task.remove", "Remove {{app}}", { app }),
    t("apps.task.build", "Build {{app}}", { app }),
    t("apps.task.pull", "Pull images for {{app}}", { app }),
  ].flatMap((title) => {
    const at = title.indexOf(app);
    return at < 0 ? [] : [[title.slice(0, at), title.slice(at + app.length)] as [string, string]];
  });
}

/** Running app actions say "Start shop"; an app that's busy explains itself once it settles. */
function busyApps(jobs: Job[]): Set<string> {
  const busy = new Set<string>();
  const titles = appTaskTitles();
  for (const j of jobs) {
    if (j.status !== "running" || j.kind !== "task") continue;
    const found = titles.find(([before, after]) => j.title.length > before.length + after.length && j.title.startsWith(before) && j.title.endsWith(after));
    if (found) busy.add(j.title.slice(found[0].length, j.title.length - found[1].length));
  }
  return busy;
}

/** "Exited (3) 8 minutes ago" says the state twice beside its lamp; the fact leads with the code. The status is the engine's own English. */
function stoppedFact(status: string): string {
  const m = /^(?:Exited|Restarting) \((-?\d+)\)\s*(.*)$/i.exec(status.trim());
  if (!m) return status;
  const code = t("aiPage.fact.exitCode", "Exit code {{code}}", { code: m[1] });
  return m[2] ? `${code} · ${m[2]}` : code;
}

function containerItems(engine: EngineKind, containers: Container[]): ExplainItem[] {
  return containers.flatMap((c) => {
    const trouble = containerTrouble(c);
    if (!trouble) return [];
    const ongoing = trouble === "unhealthy" || c.state === "restarting" || c.state === "dead";
    const state = trouble === "unhealthy" ? t("aiPage.fact.unhealthy", "Failing its health check · {{status}}", { status: statusText(c.status) }) : stoppedFact(statusText(c.status));
    const request: AssistRequest = { label: TROUBLE_LABEL[trouble], subject: c.name, input: () => ({ assist: "container", engine, id: c.id, trouble }) };
    return [
      {
        key: `container:${c.id}`,
        kind: "container" as const,
        name: c.name,
        href: `/containers/${encodeURIComponent(c.id)}`,
        status: { lamp: containerLamp(c) },
        fact: [state, c.composeProject ? t("aiPage.fact.inApp", "in {{app}}", { app: c.composeProject }) : c.image].filter(Boolean).join(" · "),
        rank: ongoing ? 0 : 1,
        at: (c.createdAt ?? 0) * 1000,
        subject: c.id,
        request,
        question: question("container", request, OLD_TITLES.diagnose),
      },
    ];
  });
}

function appItems(engine: EngineKind, apps: AppModel[], busy: Set<string>, preflights: Map<string, Preflight>): ExplainItem[] {
  const items: ExplainItem[] = [];
  for (const app of apps) {
    const href = `/apps/${encodeURIComponent(app.name)}`;
    const phase = app.status.phase;
    if ((phase === "unhealthy" || phase === "failed" || phase === "partial") && !busy.has(app.name)) {
      const lamp = appLamp(app);
      const counts = app.status.longRunning
        ? t("aiPage.fact.servicesRunning", { one: "{{up}} of {{count}} service running", other: "{{up}} of {{count}} services running" }, { up: app.status.longRunningUp, count: app.status.longRunning })
        : null;
      const request: AssistRequest = { label: t("ai.assist.diagnose", "Diagnose"), subject: app.name, input: () => ({ assist: "app", engine, name: app.name }) };
      items.push({
        key: `app:${app.name}`,
        kind: "app",
        name: app.name,
        href,
        status: { lamp },
        fact: app.status.detail ?? counts ?? lamp.label,
        rank: phase === "partial" ? 1 : 0,
        at: app.openedMs ?? 0,
        subject: app.name,
        request,
        question: question("app", request, OLD_TITLES.diagnose),
      });
    }
    const report = app.file ? preflights.get(app.file) : undefined;
    const problems = (report?.findings ?? []).filter((f) => f.severity === "problem");
    if (app.file && problems.length > 0) {
      const file = app.file;
      const first = problems[0];
      const request: AssistRequest = { label: t("ai.assist.fixWithAi", "Fix with AI"), subject: first.title, input: () => ({ assist: "fix", engine, file, finding: first }) };
      items.push({
        key: `checks:${app.name}`,
        kind: "checks",
        name: app.name,
        href: `${href}?tab=checks`,
        status: { lamp: { tone: "danger", label: t("aiPage.lamp.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: problems.length }), icon: TriangleExclamationPoint } },
        fact:
          problems.length > 1
            ? t("aiPage.fact.moreProblems", { one: "{{title}}, and {{count}} more problem", other: "{{title}}, and {{count}} more problems" }, { title: first.title, count: problems.length - 1 })
            : first.title,
        rank: 1,
        at: report?.checkedMs ?? 0,
        subject: app.name,
        request,
        question: question("fix", request, OLD_TITLES.fix),
      });
    }
  }
  return items;
}

function jobItems(jobs: Job[], builds: BuildRecord[]): ExplainItem[] {
  const recorded = new Set(builds.map((b) => b.id));
  return jobs
    .filter((j) => j.status === "failed" && !recorded.has(j.id))
    .sort((a, b) => (b.endedAt ?? b.startedAt) - (a.endedAt ?? a.startedAt))
    .slice(0, MAX_JOBS)
    .map((j) => {
      const request: AssistRequest = { label: t("ai.assist.diagnose", "Diagnose"), subject: j.title, input: () => ({ assist: "failure" as const, engine: j.engine, job: jobFacts(j) }) };
      return {
        key: `job:${j.id}`,
        kind: "job" as const,
        name: j.title,
        href: null,
        status: { lamp: FAILED },
        fact: firstLine(j.error?.message ?? "") || t("aiPage.fact.noMessage", "It failed without a message."),
        rank: 1,
        at: j.endedAt ?? j.startedAt,
        subject: j.id,
        request,
        question: question("failure", request, OLD_TITLES.diagnose),
      };
    });
}

function buildItems(builds: BuildRecord[], now: number): ExplainItem[] {
  const latest = new Map<string, BuildRecord>();
  for (const b of builds) {
    const key = buildName(b);
    const seen = latest.get(key);
    if (!seen || b.startedMs > seen.startedMs) latest.set(key, b);
  }
  return [...latest.values()]
    .filter((b) => b.status === "failed" && now - (b.finishedMs ?? b.startedMs) <= BUILD_WINDOW_MS)
    .map((b) => {
      const step = b.progress.steps.find((s) => s.status === "failed");
      const instruction = step ? step.instruction.split(/\s+/)[0] : null;
      const error = firstLine(b.error ?? b.progress.error ?? "");
      const request = buildFailureRequest(b);
      return {
        key: `build:${b.id}`,
        kind: "build" as const,
        name: buildName(b),
        href: `/builds/${encodeURIComponent(b.id)}`,
        status: { lamp: FAILED },
        fact: instruction
          ? error
            ? t("aiPage.fact.stepFailedWith", "{{instruction}} step failed: {{error}}", { instruction, error })
            : t("aiPage.fact.stepFailed", "{{instruction}} step failed", { instruction })
          : error || t("aiPage.fact.buildFailed", "The build failed."),
        rank: 1,
        at: b.finishedMs ?? b.startedMs,
        subject: b.id,
        request,
        question: question("failure", request, OLD_TITLES.diagnose),
      };
    });
}

const SEVERITY_RANK: Partial<Record<Severity, number>> = { critical: 2, high: 3 };

/**
 * The most severe findings across scanned images: critical before high, then ones with a fix
 * (something you can do now), then images a container uses.
 */
export function topVulnerabilities(reports: ScanReport[], inUse: Set<string>, limit = MAX_VULNERABILITIES): { report: ScanReport; vulnerability: Vulnerability }[] {
  const all = reports.flatMap((report) =>
    report.vulnerabilities.filter((v) => v.severity in SEVERITY_RANK).map((vulnerability) => ({ report, vulnerability })),
  );
  const seen = new Set<string>();
  return all
    .sort(
      (a, b) =>
        SEVERITY_RANK[a.vulnerability.severity]! - SEVERITY_RANK[b.vulnerability.severity]! ||
        Number(!a.vulnerability.fixed) - Number(!b.vulnerability.fixed) ||
        Number(!inUse.has(a.report.image)) - Number(!inUse.has(b.report.image)) ||
        a.vulnerability.id.localeCompare(b.vulnerability.id),
    )
    .filter(({ report, vulnerability }) => {
      const key = `${report.image}\u0000${vulnerability.id}\u0000${vulnerability.package}`;
      return !seen.has(key) && (seen.add(key), true);
    })
    .slice(0, limit);
}

function vulnerabilityItems(engine: EngineKind, reports: ScanReport[], containers: Container[]): ExplainItem[] {
  const inUse = new Set(containers.map((c) => c.image));
  return topVulnerabilities(reports, inUse).map(({ report, vulnerability: v }) => {
    const request: AssistRequest = {
      label: t("ai.assist.explain", "Explain"),
      // The subject its answer is kept under in the AI history, so it reads the same in every language.
      subject: `${v.id} in ${v.package}`,
      input: () => ({ assist: "vulnerability", engine, image: report.image, vulnerability: { id: v.id, severity: v.severity, package: v.package, installed: v.installed, fixed: v.fixed, title: v.title, url: v.url } }),
    };
    return {
      key: `vulnerability:${report.image}:${v.id}:${v.package}`,
      kind: "vulnerability" as const,
      name: v.id,
      href: `/images/${encodeURIComponent(report.image)}?tab=security`,
      status: { severity: v.severity },
      fact: t(
        "aiPage.fact.vulnerability",
        { fixed: "{{package}} {{installed}} in {{image}} · fixed in {{fixed}}", other: "{{package}} {{installed}} in {{image}} · no fix yet" },
        { select: v.fixed ? "fixed" : "unfixed", package: v.package, installed: v.installed, image: report.image, fixed: v.fixed ?? "" },
      ),
      rank: SEVERITY_RANK[v.severity]!,
      at: report.scannedMs,
      subject: report.image,
      request,
      question: question("vulnerability", request, OLD_TITLES.explain),
    };
  });
}

/** Everything on this engine an assist could explain right now, most urgent first. */
export function explainables(sources: ExplainSources): ExplainItem[] {
  const { engine, containers = [], apps = [], jobs = [], builds = [], reports = [], preflights = new Map(), now = Date.now() } = sources;
  const trouble = [
    ...containerItems(engine, containers),
    ...appItems(engine, apps, busyApps(jobs), preflights),
    ...jobItems(jobs.filter((j) => j.engine === engine), builds),
    ...buildItems(builds.filter((b) => b.engine === engine), now),
  ].sort((a, b) => a.rank - b.rank || b.at - a.at || a.name.localeCompare(b.name));
  // Findings come last, in the order topVulnerabilities chose.
  return [...trouble, ...vulnerabilityItems(engine, reports, containers)];
}

// ───────────── Needs attention ─────────────

/** A row in the AI page's one list: an insight Quayside raised, or something the assistant can diagnose. */
export type AttentionEntry = { key: string; severity: InsightSeverity } & ({ source: "insight"; insight: Insight } | { source: "explain"; item: ExplainItem });

const SEVERITY_ORDER: Record<InsightSeverity, number> = { problem: 0, warning: 1, info: 2 };

const sameContainer = (a: string, b: string) => !!a && !!b && (a === b || a.startsWith(b) || b.startsWith(a));

/** Whether an insight already covers what an item would diagnose, so the list shows it once. */
function covers(insight: Insight, item: ExplainItem, appOf: Map<string, string>): boolean {
  const s = insight.subject;
  switch (item.kind) {
    case "container":
      return s.kind === "container" && sameContainer(s.id, item.subject);
    case "app":
      return (
        (s.kind === "app" && s.id === item.subject) ||
        (s.kind === "container" && insight.severity !== "info" && [...appOf].some(([id, app]) => app === item.subject && sameContainer(id, s.id)))
      );
    case "checks":
      return insight.kind === "appChecks" && s.kind === "app" && s.id === item.subject;
    case "vulnerability":
      return insight.kind === "fixableVulnerabilities" && s.kind === "image" && (s.id === item.subject || s.name === item.subject);
    default:
      return false;
  }
}

/** How urgent an item is, in an insight's words: something wrong is a problem; a high-severity finding a warning. */
function itemSeverity(item: ExplainItem): InsightSeverity {
  if ("severity" in item.status) return item.status.severity === "critical" ? "problem" : "warning";
  return item.rank === 0 || item.status.lamp.tone === "danger" ? "problem" : "warning";
}

/**
 * Everything that needs attention, once: Quayside's insights (the ones showing), and what the
 * assistant can diagnose that no insight already covers, dismissed insights included, so dismissing
 * one doesn't bring it back in other words. Problems first, then warnings, then info; at the same
 * severity, insights before the rest, each in its own order.
 */
export function attentionList(shown: Insight[], all: Insight[], items: ExplainItem[], containers: Container[] = []): AttentionEntry[] {
  const appOf = new Map(containers.flatMap((c) => (c.composeProject ? [[c.id, c.composeProject] as [string, string]] : [])));
  const entries: AttentionEntry[] = [
    ...shown.map((insight): AttentionEntry => ({ key: `insight:${insight.id}`, severity: insight.severity, source: "insight", insight })),
    ...items.filter((item) => !all.some((i) => covers(i, item, appOf))).map((item): AttentionEntry => ({ key: item.key, severity: itemSeverity(item), source: "explain", item })),
  ];
  return entries
    .map((e, n) => ({ e, n }))
    .sort((a, b) => SEVERITY_ORDER[a.e.severity] - SEVERITY_ORDER[b.e.severity] || Number(a.e.source === "explain") - Number(b.e.source === "explain") || a.n - b.n)
    .map(({ e }) => e);
}

/** "2 containers in trouble and 1 failed job or build": what's waiting, for when AI is off. */
export function explainSummary(items: ExplainItem[]): string {
  const count = (kinds: ExplainKind[]) => items.filter((i) => kinds.includes(i.kind)).length;
  const parts: [number, (count: number) => string][] = [
    [count(["container"]), (n) => t("aiPage.summary.containers", { one: "{{count}} container in trouble", other: "{{count}} containers in trouble" }, { count: n })],
    [count(["app", "checks"]), (n) => t("aiPage.summary.apps", { one: "{{count}} app in trouble", other: "{{count}} apps in trouble" }, { count: n })],
    [count(["job", "build"]), (n) => t("aiPage.summary.failures", { one: "{{count}} failed job or build", other: "{{count}} failed jobs and builds" }, { count: n })],
    [count(["vulnerability"]), (n) => t("aiPage.summary.vulnerabilities", { one: "{{count}} serious vulnerability", other: "{{count}} serious vulnerabilities" }, { count: n })],
  ];
  const said = parts.filter(([n]) => n > 0).map(([n, text]) => text(n));
  return said.length <= 1 ? (said[0] ?? "") : t("aiPage.summary.and", "{{rest}} and {{last}}", { rest: said.slice(0, -1).join(", "), last: said.at(-1)! });
}

// ───────────── Agents ─────────────

export interface AgentCall {
  key: string;
  agent: string;
  tool: string;
  /** The resource it read (quayside://apps), when it read one rather than calling a tool. */
  resource: string | null;
  at: number;
  /** Calls folded into this row: the same agent asking the same thing in a row. */
  count: number;
  /** `denied` when you or a policy refused it, so its lamp shows that in any language. */
  outcome: { tone: "ok" | "warn" | "danger" | "idle"; label: string; denied?: boolean };
  error: string | null;
}

/** Agent calls in the log look like "Visual Studio Code · list_containers {…}" or "… · read quayside://…". */
export function parseAgentCall(call: Call): { agent: string; tool: string; resource: string | null } | null {
  if (call.kind !== "mcp") return null;
  const tool = call.operation.replace(/^MCP · /, "");
  for (const [marker, resource] of [[` · ${tool}`, false], [" · read ", true]] as const) {
    const at = call.detail.indexOf(marker);
    const after = call.detail.charAt(at + marker.length);
    if (at > 0 && (resource || after === "" || after === " ")) return { agent: call.detail.slice(0, at), tool, resource: resource ? call.detail.slice(at + marker.length).trim() || null : null };
  }
  return { agent: t("aiPage.agent.unknown", "An agent"), tool, resource: null };
}

/** A call's outcome as a row shows it. A status the call carries is the backend's own English. */
export function agentOutcome(call: Pick<Call, "outcome" | "status">): AgentCall["outcome"] {
  switch (call.outcome) {
    case "ok":
      return { tone: "ok", label: call.status ?? t("aiPage.agent.answered", "Answered") };
    case "rejected":
      return { tone: "warn", label: call.status ?? t("aiPage.agent.denied", "Denied"), denied: true };
    case "timedOut":
      return { tone: "warn", label: call.status ?? t("aiPage.agent.notAnswered", "Not answered") };
    case "cancelled":
      return { tone: "idle", label: t("aiPage.agent.cancelled", "Cancelled") };
    default:
      return { tone: "danger", label: t("aiPage.agent.failed", "Failed") };
  }
}

/** A tool as an activity row names it: "Restart container", or "Create issue on github" for a gateway server's `github.create_issue`. Tool names are the server's own words. */
export function agentToolTitle(tool: string): string {
  const human = (name: string) => name.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
  const dot = tool.indexOf(".");
  return dot > 0 ? t("aiPage.agent.toolOn", "{{tool}} on {{server}}", { tool: human(tool.slice(dot + 1)), server: tool.slice(0, dot) }) : human(tool);
}

/**
 * What agents did, newest first. An agent asking the same thing several times in a row (polling a
 * list, say) is one row with a count, as long as the answers match and no more than `gapMs` apart.
 */
export function agentActivity(calls: Call[], limit = 12, gapMs = 120_000): AgentCall[] {
  const rows: AgentCall[] = [];
  const ordered = calls.filter((c) => c.kind === "mcp").sort((a, b) => a.at - b.at);
  for (const c of ordered) {
    const parsed = parseAgentCall(c);
    if (!parsed) continue;
    const outcome = agentOutcome(c);
    const last = rows.at(-1);
    if (last && last.agent === parsed.agent && last.tool === parsed.tool && last.outcome.label === outcome.label && c.at - last.at <= gapMs && !c.error) {
      last.count += 1;
      last.at = c.at;
      continue;
    }
    rows.push({ key: String(c.id), ...parsed, at: c.at, count: 1, outcome, error: c.error });
  }
  return rows.reverse().slice(0, limit);
}
