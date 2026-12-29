import { ArrowLeftRight, Bot, CircleCheck, CircleX, Container, Globe, Puzzle, SquareTerminal, TriangleExclamationPoint, Waves, type LucideIcon } from "lucide-react";
import type { Call, CallKind, Outcome } from "../lib/diagnostics";
import { t } from "../lib/i18n";

/** How Quayside's own calls read wherever they're listed: Diagnostics and the status bar's recent log. */
export const KIND: Record<CallKind, { label: string; icon: LucideIcon }> = {
  command: { label: "Engine", icon: SquareTerminal },
  stream: { label: "Stream", icon: Waves },
  http: { label: "Network", icon: Globe },
  ipc: { label: "App", icon: ArrowLeftRight },
  mcp: { label: "Agent", icon: Bot },
  dockerApi: { label: "Docker client", icon: Container },
  extension: {
    get label() {
      return t("calls.kind.extension", "Extension");
    },
    icon: Puzzle,
  },
};

/** Calls whose status is an HTTP status rather than an exit code. */
const HTTP_KINDS: CallKind[] = ["http", "mcp", "dockerApi"];

/** Streams run for as long as someone watches them, so their duration isn't latency. */
export const SLOW_MS = 1000;

export const callTime = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3, hour12: false });

export function failed(c: Call) {
  return c.outcome === "error" || c.outcome === "timedOut";
}

export function slow(c: Call) {
  return c.kind !== "stream" && c.durationMs >= SLOW_MS;
}

export function outcomeLabel(c: Call): { tone: string; text: string; icon: LucideIcon } {
  const map: Record<Outcome, { tone: string; text: string; icon: LucideIcon }> = {
    ok: { tone: "ok", text: c.status ? (HTTP_KINDS.includes(c.kind) ? c.status : c.status === "0" ? "OK" : `Exit ${c.status}`) : "OK", icon: CircleCheck },
    rejected: { tone: "warn", text: c.status ?? "Rejected", icon: TriangleExclamationPoint },
    error: { tone: "danger", text: c.status ? (HTTP_KINDS.includes(c.kind) ? c.status : "Failed") : "Failed", icon: CircleX },
    cancelled: { tone: "idle", text: "Cancelled", icon: CircleX },
    timedOut: { tone: "danger", text: "Timed out", icon: CircleX },
  };
  return map[c.outcome];
}
