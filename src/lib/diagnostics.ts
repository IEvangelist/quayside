import { useCallback, useEffect, useRef, useState } from "react";

/** What Quayside itself is doing: engine commands, streams and registry requests from the backend,
 * plus every IPC call the UI makes, timed here. Nothing leaves the machine. */
export type CallKind = "command" | "stream" | "http" | "ipc";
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
}

export type HealthStatus = "ok" | "warn" | "error" | "info";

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
const QUIET = new Set(["diagnostics_calls", "terminal_write", "terminal_resize"]);
const ipc: Call[] = [];
let ipcSeq = 0;

export function recordIpc(command: string, at: number, durationMs: number, error: unknown) {
  if (QUIET.has(command)) return;
  // The detail is usually what explains a failure, so the log keeps it with the message.
  const e = error as { message?: string; detail?: string | null } | null;
  const message = e ? [e.message ?? String(error), e.detail].filter(Boolean).join(" — ") : null;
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
    error: cancelled ? null : message,
  });
  if (ipc.length > IPC_CAPACITY) ipc.splice(0, ipc.length - IPC_CAPACITY);
}

/** Forgets the UI's own call records, alongside clearing the backend's. */
export function clearIpc() {
  ipc.length = 0;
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
    };
    void tick();
    const id = window.setInterval(tick, intervalMs);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [fetchSince, paused, intervalMs]);

  const clear = useCallback(() => {
    clearIpc();
    setCalls([]);
  }, []);

  return { calls, clear };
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
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 2 : 1)} s`;
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1000);
  return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
}
