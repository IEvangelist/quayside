import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { JobFacts } from "./ai";
import { t } from "./i18n";

/** What Quayside itself is doing: engine commands, streams and registry requests from the backend,
 * plus every IPC call the UI makes, timed here. It leaves the machine only when OpenTelemetry
 * export is on (`src-tauri/src/otel.rs`). */
export type CallKind = "command" | "stream" | "http" | "ipc" | "mcp" | "dockerApi" | "extension";
export type Outcome = "ok" | "rejected" | "error" | "cancelled" | "timedOut";

export interface Call {
  id: number | string;
  /** Unix milliseconds when the call started. */
  at: number;
  kind: CallKind;
  operation: string;
  detail: string;
  durationMs: number;
  outcome: Outcome;
  status: string | null;
  error: string | null;
  /** What a failure printed in full: a command's stderr, an error's details, or a stack trace. */
  output?: string | null;
  /** W3C trace context from the backend. Calls made for a Docker client's request or an agent's
   * tool call point at it with `parentId`. The same ids show in an OpenTelemetry collector. */
  traceId?: string;
  spanId?: string;
  parentId?: string;
}

export type HealthStatus = "ok" | "warn" | "error" | "info";

/** What the OpenTelemetry exporter may send: the call log's kinds, plus the UI's own calls. */
export type OtelSource = CallKind | "ui";

/** `otel.json`, saved by the backend. */
export interface OtelSettings {
  enabled: boolean;
  /** The collector's OTLP/HTTP base address, such as http://localhost:4318. */
  endpoint: string;
  traces: boolean;
  metrics: boolean;
  logs: boolean;
  sources: OtelSource[];
  /** Command lines, URLs, arguments and failure output (masked), not only operation names. */
  details: boolean;
  /** Where Open Trace goes when it isn't Quayside's own dashboard: a link with {traceId} in it. */
  viewer: string;
  /** Export goes to the Aspire dashboard Quayside runs. */
  dashboard: boolean;
}

/** One minute of exporting. */
export interface OtelMinute {
  /** Unix milliseconds at the start of the minute. */
  at: number;
  sent: number;
  dropped: number;
  failures: number;
}

export interface DashboardStatus {
  state: "missing" | "stopped" | "running";
  image: string;
  url: string;
}

export interface OtelStatus {
  settings: OtelSettings;
  /** Calls are going out now: turned on here or by `OTEL_EXPORTER_OTLP_ENDPOINT`. */
  active: boolean;
  /** Open Trace has somewhere to go: Quayside's dashboard, or a viewer link. */
  canOpen: boolean;
  endpoint: string;
  fromEnvironment: boolean;
  hasHeaders: boolean;
  credentialStore: boolean;
  spans: number;
  logs: number;
  metricExports: number;
  dropped: number;
  failures: number;
  lastError: string | null;
  lastSuccess: number | null;
  /** The last half hour, a minute at a time, oldest first. */
  history: OtelMinute[];
}

export interface HealthCheck {
  id: string;
  label: string;
  status: HealthStatus;
  summary: string;
  detail: string | null;
  durationMs: number | null;
}

const IPC_CAPACITY = 1000;
/** Polling and keystroke traffic would drown out everything else. */
const QUIET = new Set(["diagnostics_calls", "diagnostics_ui_calls", "otel_status", "terminal_write", "terminal_resize", "ai_voice_feed"]);
const ipc: Call[] = [];
let ipcSeq = 0;

/** A W3C trace context the window starts for one of its calls. */
export interface Span {
  traceId: string;
  spanId: string;
}

function randomHex(bytes: number): string {
  const values = crypto.getRandomValues(new Uint8Array(bytes));
  const hex = Array.from(values, (b) => b.toString(16).padStart(2, "0")).join("");
  // All-zero ids are invalid; the odds are nil, but the backend would ignore one.
  return /^0+$/.test(hex) ? randomHex(bytes) : hex;
}

export function newSpan(): Span {
  return { traceId: randomHex(16), spanId: randomHex(8) };
}

/** The header the backend reads to run a command inside this call (`telemetry::Caller`). */
export function traceparent(span: Span) {
  return `00-${span.traceId}-${span.spanId}-01`;
}

export function recordIpc(command: string, at: number, durationMs: number, error: unknown, span?: Span) {
  if (QUIET.has(command)) return;
  const e = error as { message?: string; detail?: string | null } | null;
  const cancelled = (error as { code?: string } | null)?.code === "cancelled";
  ipc.push({
    id: `ipc-${++ipcSeq}`,
    at,
    kind: "ipc",
    operation: command,
    detail: command,
    durationMs: Math.round(durationMs),
    outcome: error ? (cancelled ? "cancelled" : "error") : "ok",
    status: null,
    error: cancelled || !e ? null : (e.message ?? String(error)),
    // The detail is usually what explains a failure, so the log keeps it in full.
    output: cancelled ? null : e?.detail || null,
    ...span,
  });
  if (ipc.length > IPC_CAPACITY) ipc.splice(0, ipc.length - IPC_CAPACITY);
  forward(ipc[ipc.length - 1]);
}

/** UI calls waiting for the backend's OpenTelemetry exporter, while it wants them. */
const outbox: Call[] = [];
const OUTBOX_CAPACITY = 1000;
const FORWARD_MS = 2000;
let forwarding: ReturnType<typeof setInterval> | undefined;

function forward(c: Call) {
  if (forwarding === undefined) return;
  outbox.push(c);
  if (outbox.length > OUTBOX_CAPACITY) outbox.splice(0, outbox.length - OUTBOX_CAPACITY);
}

/** Starts or stops handing the UI's own calls to the backend's OpenTelemetry exporter. */
export function setUiExport(on: boolean) {
  if (on === (forwarding !== undefined)) return;
  if (!on) {
    clearInterval(forwarding);
    forwarding = undefined;
    outbox.length = 0;
    return;
  }
  forwarding = setInterval(() => {
    if (!outbox.length) return;
    const calls = outbox
      .splice(0)
      .map(({ at, operation, detail, durationMs, outcome, error, output, traceId, spanId }) => ({ at, operation, detail, durationMs, outcome, error, output, traceId, spanId }));
    void invoke("diagnostics_ui_calls", { calls }).catch(() => undefined);
  }, FORWARD_MS);
}

/** Forgets the UI's own call records, alongside clearing the backend's. */
export function clearIpc() {
  ipc.length = 0;
}

function errorText(error: unknown) {
  if (error instanceof Error) return `${error.name}: ${error.message}`;
  if (error && typeof error === "object" && "message" in error) return String((error as { message: unknown }).message);
  return String(error);
}

/** The stack trace, or for a thrown value that isn't an Error, the value itself. */
export function errorTrace(error: unknown): string | null {
  if (error instanceof Error) {
    const stack = error.stack?.trim();
    if (!stack) return null;
    return stack.includes(error.message) ? stack : `${error.name}: ${error.message}\n${stack}`;
  }
  if (error && typeof error === "object") {
    try {
      return JSON.stringify(error, null, 2);
    } catch {
      return null;
    }
  }
  return null;
}

/**
 * A failure in the UI itself (a view that crashed, a promise nothing handled) goes into the same
 * App log as IPC calls, so it shows on the Diagnostics page and in the status bar's recent calls,
 * with its stack trace (and the component stack, for a crashed view).
 */
export function recordUiError(operation: string, error: unknown, detail?: string, componentStack?: string | null) {
  const trace = [errorTrace(error), componentStack?.trim() ? `${t("diagnostics.uiError.componentStack", "Component stack:")}\n${componentStack.replace(/^\n+/, "")}` : null].filter(Boolean).join("\n\n");
  ipc.push({
    id: `ipc-${++ipcSeq}`,
    at: Date.now(),
    kind: "ipc",
    operation,
    detail: detail ?? operation,
    durationMs: 0,
    outcome: "error",
    status: null,
    error: errorText(error),
    output: trace || null,
  });
  if (ipc.length > IPC_CAPACITY) ipc.splice(0, ipc.length - IPC_CAPACITY);
  forward(ipc[ipc.length - 1]);
}

let reporting = false;

/**
 * Logs errors and rejections nothing else caught. They go to the App log rather than onto the
 * screen; the browser still prints them to the console.
 */
export function reportUncaughtErrors() {
  if (reporting || typeof window === "undefined") return;
  reporting = true;
  window.addEventListener("error", (e) => {
    // Resizing can trip ResizeObserver's loop notice; it's harmless and constant.
    if (/ResizeObserver loop/.test(e.message)) return;
    recordUiError("uncaught error", e.error ?? e.message, e.filename ? `${e.filename}:${e.lineno}:${e.colno}` : undefined); // i18n-ignore: an operation's name, kept as is like a command's in the log and its spans
  });
  window.addEventListener("unhandledrejection", (e) => {
    const reason: unknown = e.reason;
    // Failed backend calls are already in the log, recorded when they returned.
    if (reason && typeof reason === "object" && !(reason instanceof Error) && "code" in reason) return;
    recordUiError("unhandled rejection", reason); // i18n-ignore: an operation's name, as above
  });
}

function ipcSince(seq: number) {
  return ipc.filter((c) => Number(String(c.id).slice(4)) > seq);
}

const CAPACITY = 4000;
const POLL_MS = 1000;

/** Live calls: everything buffered so far, then new ones every `intervalMs` until paused. */
export function useCalls(fetchSince: (since: number) => Promise<Call[]>, paused: boolean, intervalMs = POLL_MS) {
  const [calls, setCalls] = useState<Call[]>([]);
  const cursor = useRef({ backend: 0, ipc: 0 });

  useEffect(() => {
    if (paused) return;
    let alive = true;
    let timer: number | undefined;
    // Each poll starts only after the last one settles, so a slow backend never gets two
    // requests for the same cursor and the list never gains duplicates.
    const tick = async () => {
      try {
        const fresh = await fetchSince(cursor.current.backend);
        const local = ipcSince(cursor.current.ipc);
        if (!alive) return;
        if (fresh.length) cursor.current.backend = Number(fresh[fresh.length - 1].id);
        if (local.length) cursor.current.ipc = Number(String(local[local.length - 1].id).slice(4));
        if (fresh.length || local.length) {
          setCalls((prev) => {
            const next = prev.concat(fresh, local).sort((a, b) => a.at - b.at);
            return next.length > CAPACITY ? next.slice(next.length - CAPACITY) : next;
          });
        }
      } catch {
        // The next tick tries again; a failed poll isn't worth interrupting the page for.
      }
      if (alive) timer = window.setTimeout(tick, intervalMs);
    };
    void tick();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [fetchSince, paused, intervalMs]);

  const clear = useCallback(() => {
    clearIpc();
    setCalls([]);
  }, []);

  return { calls, clear };
}

/** Where a call sits in its trace: the call that made it, and the calls it made, oldest first. */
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

export function formatDuration(ms: number) {
  if (ms < 1000) return t("diagnostics.duration.ms", "{{ms}} ms", { ms: String(Math.round(ms)) });
  if (ms < 60_000) return t("diagnostics.duration.seconds", "{{seconds}} s", { seconds: (ms / 1000).toFixed(ms < 10_000 ? 2 : 1) });
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1000);
  return t("diagnostics.duration.minutes", "{{minutes}}m {{seconds}}s", { minutes: String(minutes), seconds: String(seconds).padStart(2, "0") });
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
