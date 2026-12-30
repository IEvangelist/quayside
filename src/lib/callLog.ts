import type { JobFacts } from "./ai";
import type { Call, CallKind } from "./diagnostics";
import { t } from "./i18n";

/**
 * What Diagnostics works out from the call log: where a call sits in its trace, timings per
 * operation, and a failed call's facts for Diagnose and Report Bug. Only the Diagnostics page uses
 * these, so they load with it rather than at startup.
 */

/**
 * A call's parent and children within its trace. The command span between a window call and the
 * backend's calls only goes to the collector, so a call whose parent isn't in the log hangs off the
 * trace's root instead, and the root adopts it.
 */
export function traceFamily(calls: Call[], c: Call): { parent: Call | null; children: Call[] } {
  const inTrace = c.traceId ? calls.filter((k) => k.traceId === c.traceId) : [];
  const spans = new Set(inTrace.map((k) => k.spanId));
  const root = inTrace.find((k) => !k.parentId);
  const orphan = (k: Call) => !!k.parentId && !spans.has(k.parentId);
  const parent = c.parentId ? (inTrace.find((p) => p.spanId === c.parentId) ?? (root && root !== c ? root : null)) : null;
  const children = c.spanId
    ? inTrace.filter((k) => k !== c && (k.parentId === c.spanId || (c === root && orphan(k)))).sort((a, b) => a.at - b.at)
    : [];
  return { parent, children };
}

export interface WaterfallBar {
  call: Call;
  /** Milliseconds after the parent started. */
  startMs: number;
  /** Percent of the timeline, both kept inside 0 to 100 so a bar never runs off its track. */
  left: number;
  width: number;
}

/** A parent and its calls laid out on one timeline, from the parent's start to whichever ends last. */
export function waterfall(parent: Call, children: Call[]): { spanMs: number; bars: WaterfallBar[] } {
  const end = Math.max(parent.at + parent.durationMs, ...children.map((c) => c.at + c.durationMs));
  const spanMs = Math.max(1, end - parent.at);
  const bars = [parent, ...children].map((call) => {
    const startMs = Math.max(0, call.at - parent.at);
    const left = Math.min(100, (startMs / spanMs) * 100);
    return { call, startMs, left, width: Math.max(0.5, Math.min(100 - left, (call.durationMs / spanMs) * 100)) };
  });
  return { spanMs, bars };
}

/** Nearest-rank percentile of already-sorted values. */
export function percentile(sorted: number[], q: number) {
  if (!sorted.length) return 0;
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil(q * sorted.length) - 1))];
}

export interface OperationStats {
  operation: string;
  kind: CallKind;
  count: number;
  failed: number;
  median: number;
  p95: number;
  slowest: number;
}

/** Groups calls the way the Performance table does: one row per kind and operation. */
export const operationKey = (c: Pick<Call, "kind" | "operation">) => `${c.kind}\u0000${c.operation}`;

export interface Trend {
  /** The 95th percentile in each slice of time, oldest first; null where the operation didn't run. */
  p95: (number | null)[];
  /** Failed calls in each slice. */
  failures: number[];
}

/**
 * How each operation's timings moved: the time from the oldest call to `now` cut into `slices`
 * equal parts, with each part's 95th percentile and failures.
 */
export function operationTrends(calls: Call[], now: number, slices = 24): Map<string, Trend> {
  const trends = new Map<string, Trend>();
  if (!calls.length) return trends;
  const start = Math.min(...calls.map((c) => c.at));
  const width = Math.max(1, (now - start) / slices);
  const grouped = new Map<string, number[][]>();
  for (const c of calls) {
    const key = operationKey(c);
    let slots = grouped.get(key);
    if (!slots) {
      slots = Array.from({ length: slices }, () => []);
      grouped.set(key, slots);
      trends.set(key, { p95: [], failures: Array(slices).fill(0) });
    }
    const slot = Math.min(slices - 1, Math.max(0, Math.floor((c.at - start) / width)));
    slots[slot].push(c.durationMs);
    if (c.outcome === "error" || c.outcome === "timedOut") trends.get(key)!.failures[slot]++;
  }
  for (const [key, slots] of grouped) trends.get(key)!.p95 = slots.map((s) => (s.length ? percentile([...s].sort((a, b) => a - b), 0.95) : null));
  return trends;
}

export function operationStats(calls: Call[]): OperationStats[] {
  const groups = new Map<string, Call[]>();
  for (const c of calls) {
    const key = `${c.kind}\u0000${c.operation}`;
    const list = groups.get(key);
    if (list) list.push(c);
    else groups.set(key, [c]);
  }
  return [...groups.values()].map((list) => {
    const durations = list.map((c) => c.durationMs).sort((a, b) => a - b);
    return {
      operation: list[0].operation,
      kind: list[0].kind,
      count: list.length,
      failed: list.filter((c) => c.outcome === "error" || c.outcome === "timedOut").length,
      median: percentile(durations, 0.5),
      p95: percentile(durations, 0.95),
      slowest: durations[durations.length - 1],
    };
  });
}

/** A failed call as Diagnose's facts: what ran, how it ended and what it printed. */
export function callFacts(c: Call): JobFacts {
  const status = c.status ? t("diagnostics.facts.status", { command: "Exit code {{status}}", stream: "Exit code {{status}}", other: "Status {{status}}" }, { select: c.kind, status: c.status }) : null;
  return {
    kind: t(
      "diagnostics.facts.kind",
      { command: "engine command", stream: "engine stream", http: "network request", ipc: "app call", mcp: "agent request", dockerApi: "Docker client request", other: "extension call" },
      { select: c.kind },
    ),
    title: c.operation,
    error: c.error ?? t("diagnostics.facts.noMessage", "It failed without a message."),
    detail: [c.detail !== c.operation ? c.detail : null, status].filter(Boolean).join("\n") || null,
    output: (c.output ?? "").split("\n").slice(-60),
    startedMs: c.at,
    endedMs: c.at + c.durationMs,
  };
}

/** GitHub refuses very long new-issue links, so the report carries the output's tail. */
const ISSUE_OUTPUT_CHARS = 3000;

/** The title and body for a GitHub issue about a failed call, details already masked. */
export function callIssue(c: Call, about: { version: string | null; engine: string; platform: string }) {
  const firstLine = (c.error ?? t("diagnostics.issue.failed", "failed")).split("\n")[0];
  const title = `${c.operation}: ${firstLine}`.slice(0, 120);
  const output = c.output ? (c.output.length > ISSUE_OUTPUT_CHARS ? `…${c.output.slice(-ISSUE_OUTPUT_CHARS)}` : c.output) : null;
  const fence = (text: string) => ["```", text.replaceAll("```", "`\u200b``"), "```"];
  const status = c.status ? t("diagnostics.issue.status", { command: "Exit code: {{status}}", stream: "Exit code: {{status}}", other: "Status: {{status}}" }, { select: c.kind, status: c.status }) : null;
  const failedCall = t(
    "diagnostics.issue.failedCall",
    {
      command: "The engine command that failed",
      stream: "The engine stream that failed",
      http: "The network request that failed",
      ipc: "The app call that failed",
      mcp: "The agent request that failed",
      dockerApi: "The Docker client request that failed",
      other: "The extension call that failed",
    },
    { select: c.kind },
  );
  const body = [
    `**${t("diagnostics.issue.doing", "What were you doing?")}**`,
    "",
    "",
    `**${t("diagnostics.issue.expected", "What did you expect to happen?")}**`,
    "",
    "",
    `**${failedCall}**`,
    ...fence(
      [c.detail, status, t("diagnostics.issue.error", "Error: {{error}}", { error: c.error ?? t("diagnostics.issue.noError", "none") }), t("diagnostics.issue.took", "Took: {{ms}} ms", { ms: String(c.durationMs) })]
        .filter(Boolean)
        .join("\n"),
    ),
    ...(output ? ["", `**${t("diagnostics.issue.output", "Output")}**`, ...fence(output)] : []),
    "",
    "---",
    `Quayside ${about.version || t("diagnostics.issue.unknownVersion", "(unknown version)")} · ${about.engine} · ${about.platform}`,
    "",
    t("diagnostics.issue.secrets", "Secrets are masked in the command and output. A diagnostics bundle (Diagnostics > Troubleshoot > Export) has more, if a maintainer asks."),
  ].join("\n");
  return { title, body };
}
