import type { EngineErrorPayload } from "./api";
import type { AgentPrompt, AgentStep, AnswerUsage, AssistAnswer, AssistEvent, AssistPreview } from "./ai";
import { formatCount } from "./format";
import { t } from "./i18n";
import { formatLocale } from "./locale";

/**
 * The assist panel's state: one conversation with the assistant, turn by turn. Each turn has a
 * timeline of what it did (tool calls and what it said between them), the approval cards waiting
 * on the user, and the answer as it streams. Pure, so the panel's phases can be tested.
 */

export type TimelineItem = { kind: "step"; step: AgentStep } | { kind: "note"; text: string } | { kind: "limit"; text: string };

export interface Approval {
  /** The tool call asking. */
  step: number;
  prompt: AgentPrompt;
  /** Approve or Deny was pressed; waiting for Quayside to take it. */
  deciding: boolean;
}

export type TurnState = "answering" | "done" | "stopped" | "error";

export interface Turn {
  /** The follow-up asked; null for the first turn, which starts from Quayside's facts. */
  question: string | null;
  /** The job Stop and the approval cards answer to. */
  jobId: string;
  state: TurnState;
  /** What's happening before the answer starts. */
  status: string;
  timeline: TimelineItem[];
  approvals: Approval[];
  /** The answer so far, then the answer. */
  text: string;
  answer: AssistAnswer | null;
  error: EngineErrorPayload | null;
}

export type AssistSession =
  | { phase: "preparing" }
  | { phase: "preview"; preview: AssistPreview }
  | { phase: "failed"; error: EngineErrorPayload }
  | { phase: "talking"; preview: AssistPreview; conversation: string | null; turns: Turn[] };

export type AssistAction =
  | { type: "prepare" }
  | { type: "prepared"; preview: AssistPreview; jobId: string }
  | { type: "prepareFailed"; error: EngineErrorPayload }
  /** Send from the preview. */
  | { type: "send"; jobId: string }
  | { type: "event"; event: AssistEvent }
  | { type: "deciding"; promptId: number }
  | { type: "answered"; answer: AssistAnswer }
  | { type: "failed"; error: EngineErrorPayload }
  | { type: "followUp"; question: string; jobId: string };

export const initialSession: AssistSession = { phase: "preparing" };

function turn(jobId: string, question: string | null): Turn {
  return {
    question,
    jobId,
    state: "answering",
    status: question ? t("assistSession.turnStatus.asking", "Asking…") : t("assistSession.turnStatus.sending", "Sending…"),
    timeline: [],
    approvals: [],
    text: "",
    answer: null,
    error: null,
  };
}

function talking(preview: AssistPreview, jobId: string): AssistSession {
  return { phase: "talking", preview, conversation: null, turns: [turn(jobId, null)] };
}

/** Applies a change to the turn that's running (the last one). */
function onLast(session: AssistSession, change: (t: Turn) => Turn): AssistSession {
  if (session.phase !== "talking" || session.turns.length === 0) return session;
  const turns = session.turns.slice();
  turns[turns.length - 1] = change(turns[turns.length - 1]);
  return { ...session, turns };
}

function applyEvent(t: Turn, event: AssistEvent): Turn {
  switch (event.kind) {
    case "status":
      return { ...t, status: event.text };
    case "delta":
      return { ...t, text: t.text + event.text };
    case "note":
      // What streamed so far was the model thinking aloud before using a tool.
      return { ...t, text: "", timeline: event.text.trim() ? [...t.timeline, { kind: "note", text: event.text.trim() }] : t.timeline };
    case "step": {
      const at = t.timeline.findIndex((i) => i.kind === "step" && i.step.id === event.step.id);
      if (at < 0) return { ...t, timeline: [...t.timeline, { kind: "step", step: event.step }] };
      const timeline = t.timeline.slice();
      timeline[at] = { kind: "step", step: event.step };
      return { ...t, timeline };
    }
    case "approval":
      if (t.approvals.some((a) => a.prompt.id === event.prompt.id)) return t;
      return { ...t, approvals: [...t.approvals, { step: event.step, prompt: event.prompt, deciding: false }] };
    case "approvalClosed":
      return { ...t, approvals: t.approvals.filter((a) => a.prompt.id !== event.promptId) };
    case "limit":
      return { ...t, timeline: [...t.timeline, { kind: "limit", text: event.text }] };
  }
}

export function assistReducer(session: AssistSession, action: AssistAction): AssistSession {
  switch (action.type) {
    case "prepare":
      return initialSession;
    case "prepared":
      return action.preview.confirm ? { phase: "preview", preview: action.preview } : talking(action.preview, action.jobId);
    case "prepareFailed":
      return { phase: "failed", error: action.error };
    case "send":
      return session.phase === "preview" ? talking(session.preview, action.jobId) : session;
    case "event":
      return onLast(session, (t) => (t.state === "answering" ? applyEvent(t, action.event) : t));
    case "deciding":
      return onLast(session, (t) => ({ ...t, approvals: t.approvals.map((a) => (a.prompt.id === action.promptId ? { ...a, deciding: true } : a)) }));
    case "answered": {
      const next = onLast(session, (t) => ({ ...t, state: "done", text: action.answer.text, answer: action.answer, approvals: [] }));
      return next.phase === "talking" ? { ...next, conversation: action.answer.conversation ?? next.conversation } : next;
    }
    case "failed":
      return onLast(session, (t) => ({ ...t, state: action.error.code === "cancelled" ? "stopped" : "error", error: action.error.code === "cancelled" ? null : action.error, approvals: [] }));
    case "followUp":
      if (session.phase !== "talking" || !session.conversation || session.turns.some((t) => t.state === "answering")) return session;
      return { ...session, turns: [...session.turns, turn(action.jobId, action.question)] };
  }
}

/** The turn that's running or ran last. */
export function lastTurn(session: AssistSession): Turn | null {
  return session.phase === "talking" ? (session.turns[session.turns.length - 1] ?? null) : null;
}

/** Whether a follow-up can be asked now: the conversation is open and nothing is running. */
export function canFollowUp(session: AssistSession): boolean {
  return session.phase === "talking" && !!session.conversation && session.turns.every((t) => t.state !== "answering");
}

/** What was sent, in a sentence: the facts, what the tools read, the follow-ups, and what was hidden. */
export function sentSummary(preview: AssistPreview, turns: Turn[]): string {
  const results = turns.reduce((n, t) => n + t.timeline.filter((i) => i.kind === "step" && i.step.status !== "running").length, 0);
  const questions = turns.filter((t) => t.question).length;
  const hidden = preview.redactions + turns.reduce((n, t) => n + (t.answer?.hidden ?? 0), 0);
  const provider = preview.provider;
  const sent =
    results && questions
      ? t(
          "assistSession.sentSummary.resultsAndQuestions",
          {
            one: "Sent to {{provider}}: Quayside's instructions and the facts below, {{results}} and {{count}} follow-up question.",
            other: "Sent to {{provider}}: Quayside's instructions and the facts below, {{results}} and {{count}} follow-up questions.",
          },
          { count: questions, provider, results: t("assistSession.sentSummary.toolResults", { one: "{{count}} tool result", other: "{{count}} tool results" }, { count: results }) },
        )
      : results
        ? t(
            "assistSession.sentSummary.results",
            { one: "Sent to {{provider}}: Quayside's instructions and the facts below and {{count}} tool result.", other: "Sent to {{provider}}: Quayside's instructions and the facts below and {{count}} tool results." },
            { count: results, provider },
          )
        : questions
          ? t(
              "assistSession.sentSummary.questions",
              {
                one: "Sent to {{provider}}: Quayside's instructions and the facts below and {{count}} follow-up question.",
                other: "Sent to {{provider}}: Quayside's instructions and the facts below and {{count}} follow-up questions.",
              },
              { count: questions, provider },
            )
          : t("assistSession.sentSummary.facts", "Sent to {{provider}}: Quayside's instructions and the facts below.", { provider });
  const secrets =
    hidden > 0
      ? t("assistSession.sentSummary.hidden", { one: "{{count}} value that looked secret was hidden first.", other: "{{count}} values that looked secret were hidden first." }, { count: hidden })
      : t("assistSession.sentSummary.nothingHidden", "Nothing in it looked secret.");
  return `${sent} ${secrets}`;
}

let fractions: { locale: string | undefined; tenths: Intl.NumberFormat; hundredths: Intl.NumberFormat } | null = null;
/** Formats for the window's locale, built again when the language changes it. */
function fractionFormats() {
  const locale = formatLocale();
  if (!fractions || fractions.locale !== locale) {
    fractions = { locale, tenths: new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }), hundredths: new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }) };
  }
  return fractions;
}

/** A token count at a glance: 340, 1.2k, 3.4M. */
export function compactTokens(n: number): string {
  if (n < 1000) return formatCount(Math.round(n));
  const { tenths } = fractionFormats();
  if (n < 999_950) return t("assistSession.compactTokens.thousands", "{{number}}k", { number: tenths.format(n / 1000) });
  return t("assistSession.compactTokens.millions", "{{number}}M", { number: tenths.format(n / 1_000_000) });
}

/** The quiet line under an answer: "1.2k tokens in, 340 out", with Copilot's charge when it reported one. Null when the provider didn't report usage. */
export function usageLine(usage: AnswerUsage | null | undefined): string | null {
  if (!usage || usage.inputTokens + usage.outputTokens <= 0) return null;
  const tokens = t(
    "assistSession.usageLine.tokens",
    { one: "{{input}} token in, {{output}} out", other: "{{input}} tokens in, {{output}} out" },
    { count: usage.inputTokens, input: compactTokens(usage.inputTokens), output: compactTokens(usage.outputTokens) },
  );
  const credits = usage.credits;
  if (credits == null || !Number.isFinite(credits) || credits < 0) return tokens;
  if (credits === 0) return t("assistSession.usageLine.noCredits", "{{tokens}} · no AI credits", { tokens });
  if (credits < 0.01) return t("assistSession.usageLine.underCredits", "{{tokens}} · under 0.01 AI credits", { tokens });
  // The count is the charge as shown, to two decimals: 1.00 reads as one credit.
  return t(
    "assistSession.usageLine.credits",
    { one: "{{tokens}} · {{credits}} AI credit", other: "{{tokens}} · {{credits}} AI credits" },
    { count: Math.round(credits * 100) / 100, tokens, credits: fractionFormats().hundredths.format(credits) },
  );
}

/** The conversation as one answer, for Recent sessions: the first answer, then each follow-up. */
export function transcript(turns: Turn[]): string {
  return turns
    .filter((t) => t.state === "done" && t.text.trim())
    .map((t) => {
      const text = splitOffer(t.text).text.trim();
      return t.question ? `**${t.question.replace(/\s+/g, " ").trim()}**\n\n${text}` : text;
    })
    .join("\n\n---\n\n");
}

const OFFER = /^[\s>*_`]*offer:[\s*_`]*(.*?)[\s*_`]*$/i;

/**
 * An answer's closing "Offer: …" line, which the panel asks as a question (Do It, or No Thanks),
 * apart from the answer it ends. While the answer streams, a last line that may become the offer
 * is held back so it doesn't flash.
 */
export function splitOffer(text: string, streaming = false): { text: string; offer: string | null } {
  const trimmed = text.replace(/\s+$/, "");
  const cut = trimmed.lastIndexOf("\n");
  const last = trimmed.slice(cut + 1);
  const rest = cut < 0 ? "" : trimmed.slice(0, cut).replace(/\s+$/, "");
  const match = OFFER.exec(last);
  if (match) return { text: rest, offer: streaming || !match[1] ? null : match[1].replace(/\.$/, "") };
  const head = last.replace(/^[\s>*_`]+/, "").toLowerCase();
  if (streaming && head && "offer:".startsWith(head)) return { text: rest, offer: null };
  return { text: streaming ? text : trimmed, offer: null };
}

/**
 * Which answers still belong to a panel. An answer that lands after the panel closed, or after Ask
 * Again started over, isn't shown; its conversation is ended instead, so nothing is left open on
 * the runtime that no panel can follow up or end.
 */
export function answerOwner(end: (conversation: string) => void) {
  let generation = 0;
  let open = true;
  return {
    /** The token a run carries; follow-ups in the same conversation share it. */
    current: () => generation,
    /** Ask Again: answers already on their way no longer belong. */
    restart: () => void generation++,
    /** The panel opened (again, under React's development double mount). */
    open: () => void (open = true),
    /** The panel closed. */
    close: () => {
      open = false;
      generation++;
    },
    /** Whether an answer for `token` still belongs here; if not, its conversation is ended. */
    accept: (token: number, conversation: string | null | undefined): boolean => {
      if (open && token === generation) return true;
      if (conversation) end(conversation);
      return false;
    },
  };
}
