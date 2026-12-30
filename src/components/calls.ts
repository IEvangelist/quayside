import { ArrowLeftRight, Bot, CircleCheck, CircleX, Container, Globe, Puzzle, SquareTerminal, TriangleExclamationPoint, Waves, type LucideIcon } from "lucide-react";
import type { Call, CallKind, Outcome } from "../lib/diagnostics";
import { t } from "../lib/i18n";
import { formatLocale } from "../lib/locale";

/** How Quayside's own calls read wherever they're listed: Diagnostics and the status bar's recent log. Each label is read in the window's language. */
export const KIND: Record<CallKind, { label: string; icon: LucideIcon }> = {
  command: {
    get label() {
      return t("calls.kind.command", "Engine");
    },
    icon: SquareTerminal,
  },
  stream: {
    get label() {
      return t("calls.kind.stream", "Stream");
    },
    icon: Waves,
  },
  http: {
    get label() {
      return t("calls.kind.http", "Network");
    },
    icon: Globe,
  },
  ipc: {
    get label() {
      return t("calls.kind.ipc", "App");
    },
    icon: ArrowLeftRight,
  },
  mcp: {
    get label() {
      return t("calls.kind.mcp", "Agent");
    },
    icon: Bot,
  },
  dockerApi: {
    get label() {
      return t("calls.kind.dockerApi", "Docker client");
    },
    icon: Container,
  },
  extension: {
    get label() {
      return t("calls.kind.extension", "Extension");
    },
    icon: Puzzle,
  },
};

/** Calls whose status is an HTTP status rather than an exit code. */
const HTTP_KINDS: CallKind[] = ["http", "mcp", "dockerApi"];

/** A call Quayside made on its own (`Call.background`): its chip's word, and what its tooltip says. */
export const BACKGROUND = {
  get label() {
    return t("calls.background.label", "Background");
  },
  get hint() {
    return t("calls.background.hint", "Quayside made this call on its own, such as a read for metrics export. Calls like this stay in this log and aren't sent to OpenTelemetry.");
  },
};

/** Streams run for as long as someone watches them, so their duration isn't latency. */
export const SLOW_MS = 1000;

let timeFormat: { locale: string | undefined; format: Intl.DateTimeFormat } | null = null;

/** A call's time to the millisecond, as the window's language writes it. */
export const callTime = {
  format(at: number): string {
    const locale = formatLocale();
    if (!timeFormat || timeFormat.locale !== locale) {
      timeFormat = { locale, format: new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3, hour12: false }) };
    }
    return timeFormat.format.format(at);
  },
};

export function failed(c: Call) {
  return c.outcome === "error" || c.outcome === "timedOut";
}

export function slow(c: Call) {
  return c.kind !== "stream" && c.durationMs >= SLOW_MS;
}

export function outcomeLabel(c: Call): { tone: string; text: string; icon: LucideIcon } {
  const ok = t("calls.outcome.ok", "OK");
  const failedText = t("calls.outcome.failed", "Failed");
  const map: Record<Outcome, { tone: string; text: string; icon: LucideIcon }> = {
    // An HTTP status or an exit code is the engine's own, and reads the same in every language.
    ok: { tone: "ok", text: c.status ? (HTTP_KINDS.includes(c.kind) ? c.status : c.status === "0" ? ok : t("calls.outcome.exit", "Exit {{code}}", { code: c.status })) : ok, icon: CircleCheck },
    rejected: { tone: "warn", text: c.status ?? t("calls.outcome.rejected", "Rejected"), icon: TriangleExclamationPoint },
    error: { tone: "danger", text: c.status ? (HTTP_KINDS.includes(c.kind) ? c.status : failedText) : failedText, icon: CircleX },
    cancelled: { tone: "idle", text: t("calls.outcome.cancelled", "Cancelled"), icon: CircleX },
    timedOut: { tone: "danger", text: t("calls.outcome.timedOut", "Timed out"), icon: CircleX },
  };
  return map[c.outcome];
}
