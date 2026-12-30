import { invoke } from "@tauri-apps/api/core";
import { useEffect, useSyncExternalStore } from "react";
import { t } from "./i18n";
import { liveUpdatesPaused, onLiveUpdatesChange, windowAway } from "./liveUpdates";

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
  /** Made by work Quayside does on its own, such as sampling the engine for metrics export, rather
   * than for something on screen. These calls aren't exported. */
  background?: boolean;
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
/** How often the status bar's recent log reads the call log while its ledger is closed. */
export const RECENT_LOG_INTERVAL = 15_000;
/** How often Diagnostics, or the recent log's open ledger, reads it. */
export const CALL_LOG_INTERVAL = 3_000;
/** How often Diagnostics' call log reads it while Live is on. */
export const LIVE_INTERVAL = 1_000;

type FetchSince = (since: number) => Promise<Call[]>;

interface Feed {
  snapshot: () => Call[];
  subscribe: (listener: () => void) => () => void;
  /** Asks for a read every `every` ms until the returned function is called. */
  want: (every: number) => () => void;
  clear: () => void;
}

const feeds = new Map<FetchSince, Feed>();

/** The first index in `list`, sorted by start time, of a call that started after `at`. */
function after(list: Call[], at: number) {
  let lo = 0;
  let hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid].at <= at) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/**
 * `added` merged into `prev` by start time. Most new calls started after every held one, so they go
 * on the end; one that ran long, such as a stream, goes in where it started, without sorting
 * everything held again.
 */
export function mergeCalls(prev: Call[], added: Call[], capacity = CAPACITY): Call[] {
  const next = prev.slice();
  for (const c of [...added].sort((a, b) => a.at - b.at)) {
    if (!next.length || c.at >= next[next.length - 1].at) next.push(c);
    else next.splice(after(next, c.at), 0, c);
  }
  return next.length > capacity ? next.slice(next.length - capacity) : next;
}

/**
 * One reader of the call log for the whole window, shared by everything that shows it: it reads as
 * often as the most eager of them asks, and not at all while the window is hidden, in the tray or
 * minimized, or live updates are paused. Coming back reads at once.
 */
function feedOf(fetchSince: FetchSince): Feed {
  const known = feeds.get(fetchSince);
  if (known) return known;
  let calls: Call[] = [];
  const cursor = { backend: 0, ipc: 0 };
  const wants = new Set<{ every: number }>();
  const listeners = new Set<() => void>();
  let timer: number | undefined;
  let reading = false;
  let last = 0;

  const watched = () => document.visibilityState === "visible" && !liveUpdatesPaused() && !windowAway();
  const changed = () => listeners.forEach((listener) => listener());
  let watching = watched();

  // Each read starts only after the last one settles, so a slow backend never gets two requests for
  // the same cursor and the list never gains duplicates.
  const schedule = () => {
    window.clearTimeout(timer);
    timer = undefined;
    if (reading || !wants.size || !watched()) return;
    const every = Math.min(...[...wants].map((w) => w.every));
    timer = window.setTimeout(() => void read(), Math.max(0, last + every - Date.now()));
  };

  const read = async () => {
    timer = undefined;
    reading = true;
    try {
      const fresh = await fetchSince(cursor.backend);
      const local = ipcSince(cursor.ipc);
      if (fresh.length) cursor.backend = Number(fresh[fresh.length - 1].id);
      if (local.length) cursor.ipc = Number(String(local[local.length - 1].id).slice(4));
      if (fresh.length || local.length) {
        calls = mergeCalls(calls, fresh.concat(local));
        changed();
      }
    } catch {
      // The next read tries again; a failed one isn't worth interrupting the page for.
    }
    reading = false;
    last = Date.now();
    schedule();
  };

  // Coming back on screen, or resuming, reads at once rather than waiting out the interval.
  const onWatchedChange = () => {
    const now = watched();
    if (now && !watching) last = 0;
    watching = now;
    schedule();
  };
  document.addEventListener("visibilitychange", onWatchedChange);
  onLiveUpdatesChange(onWatchedChange);

  const feed: Feed = {
    snapshot: () => calls,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    want: (every) => {
      const want = { every };
      wants.add(want);
      schedule();
      return () => {
        wants.delete(want);
        schedule();
      };
    },
    clear: () => {
      clearIpc();
      calls = [];
      changed();
    },
  };
  feeds.set(fetchSince, feed);
  return feed;
}

/**
 * Live calls: everything buffered so far, then new ones every `intervalMs` until paused. Everything
 * that shows calls shares one reader, which reads as often as the most eager asks and stops while
 * nobody can see the window; so `fetchSince` must be the same function each time
 * (`api.diagnosticsCalls`).
 */
export function useCalls(fetchSince: FetchSince, paused: boolean, intervalMs = CALL_LOG_INTERVAL) {
  const feed = feedOf(fetchSince);
  const calls = useSyncExternalStore(feed.subscribe, feed.snapshot, feed.snapshot);
  useEffect(() => (paused ? undefined : feed.want(intervalMs)), [feed, paused, intervalMs]);
  return { calls, clear: feed.clear };
}

export function formatDuration(ms: number) {
  if (ms < 1000) return t("diagnostics.duration.ms", "{{ms}} ms", { ms: String(Math.round(ms)) });
  if (ms < 60_000) return t("diagnostics.duration.seconds", "{{seconds}} s", { seconds: (ms / 1000).toFixed(ms < 10_000 ? 2 : 1) });
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1000);
  return t("diagnostics.duration.minutes", "{{minutes}}m {{seconds}}s", { minutes: String(minutes), seconds: String(seconds).padStart(2, "0") });
}
