import { useSyncExternalStore } from "react";
import type { EngineKind } from "./api";
import type { AnswerUsage, AssistInput, ContainerTrouble } from "./ai";
import { t } from "./i18n";
import { isRecord, readJson, writeJson } from "./storage";

/** An assist by its id, the same in every language: its input's `assist` ("container", "insight"). */
export type AssistKind = AssistInput["assist"];

/**
 * The answers the assistant gave, newest first, for the AI page's Recent sessions (a conversation's follow-ups included). What's kept is the
 * question, its subject, who answered and the answer. The facts that were sent never are: they can
 * hold log lines and config, and the answer already says what mattered.
 */
export interface Explanation {
  id: string;
  /** The assist's label, in the language the window had when it was asked: "Diagnose". */
  title: string;
  subject: string;
  provider: string;
  model: string;
  at: number;
  text: string;
  /** Cut to fit; the full answer was longer. */
  truncated: boolean;
  /** Where the subject lives in Quayside, when it has a page. */
  href: string | null;
  /** How to ask again across restarts: only assists whose facts Quayside gathers itself, by name. */
  ask: AskAgain | null;
  /** Diagnosed in the background, on its own, when Quayside noticed a new problem. */
  background?: boolean;
  /** Tokens (and AI credits) the answer used, when the provider said. */
  usage?: AnswerUsage | null;
  /** The question in terms no language changes: the assist, what sets its question apart, and the subject. Answers kept before 0.12.1 have none. */
  key?: string;
  /** The assist that answered, so a row finds its answer in any language. Answers kept before 0.12.1 have none, and are found by their English title. */
  assist?: AssistKind;
}

export type AskAgain =
  | { assist: "container"; engine: EngineKind; id: string; trouble: ContainerTrouble }
  | { assist: "app"; engine: EngineKind; name: string }
  | { assist: "dockerfile"; engine: EngineKind; build: string }
  | { assist: "harden"; engine: EngineKind; name: string }
  | { assist: "space"; engine: EngineKind }
  | { assist: "performance"; engine: EngineKind; id: string };

export const HISTORY_KEY = "quayside.ai.history.v1";
/** What background diagnoses are kept under, in the window's language, with the insight's title as the subject. */
export const backgroundTitle = () => t("ai.assist.diagnose", "Diagnose");
// i18n-ignore-start: the titles answers were kept under before 0.12.1, in the English they were stored in, to find those answers by
/** The labels 0.12.0 and earlier kept answers under, always in English. */
export const OLD_TITLES = { diagnose: "Diagnose", fix: "Fix with AI", explain: "Explain" } as const;
// i18n-ignore-end
export const MAX_EXPLANATIONS = 20;
export const MAX_ANSWER_CHARS = 16_000;

/** Facts for asking again this session, by entry. Never written to disk. */
const inputs = new Map<string, AssistInput>();

function isExplanation(value: unknown): value is Explanation {
  if (!isRecord(value)) return false;
  const strings = ["id", "title", "subject", "provider", "model", "text"] as const;
  return strings.every((k) => typeof value[k] === "string") && typeof value.at === "number";
}

function sanitizeAsk(value: unknown): AskAgain | null {
  if (!isRecord(value) || typeof value.engine !== "string") return null;
  const engine = value.engine as EngineKind;
  if (value.assist === "container" && typeof value.id === "string" && (value.trouble === "stopped" || value.trouble === "unhealthy")) return { assist: "container", engine, id: value.id, trouble: value.trouble };
  if (value.assist === "app" && typeof value.name === "string") return { assist: "app", engine, name: value.name };
  if (value.assist === "dockerfile" && typeof value.build === "string") return { assist: "dockerfile", engine, build: value.build };
  if (value.assist === "harden" && typeof value.name === "string") return { assist: "harden", engine, name: value.name };
  if (value.assist === "space") return { assist: "space", engine };
  if (value.assist === "performance" && typeof value.id === "string") return { assist: "performance", engine, id: value.id };
  return null;
}

function sanitizeUsage(value: unknown): AnswerUsage | null {
  if (!isRecord(value) || typeof value.inputTokens !== "number" || typeof value.outputTokens !== "number") return null;
  return { inputTokens: value.inputTokens, outputTokens: value.outputTokens, credits: typeof value.credits === "number" ? value.credits : null };
}

function load(): Explanation[] {
  const raw = readJson<unknown[]>(HISTORY_KEY, []);
  return raw
    .filter(isExplanation)
    .slice(0, MAX_EXPLANATIONS)
    .map((e) => {
      const entry: Explanation = { ...e, truncated: e.truncated === true, href: typeof e.href === "string" ? e.href : null, ask: sanitizeAsk(e.ask) };
      delete entry.background;
      delete entry.usage;
      delete entry.key;
      delete entry.assist;
      if (e.background === true) entry.background = true;
      const usage = sanitizeUsage(e.usage);
      if (usage) entry.usage = usage;
      if (typeof e.key === "string") entry.key = e.key;
      if (typeof e.assist === "string" && e.assist) entry.assist = e.assist;
      return entry;
    });
}

let entries: Explanation[] | null = null;
const listeners = new Set<() => void>();

function current(): Explanation[] {
  entries ??= load();
  return entries;
}

function commit(next: Explanation[]) {
  entries = next;
  writeJson(HISTORY_KEY, next);
  listeners.forEach((l) => l());
}

/** Where an assist's subject has a page of its own. */
export function hrefFor(input: AssistInput): string | null {
  switch (input.assist) {
    case "container":
      return `/containers/${encodeURIComponent(input.id)}`;
    case "app":
      return `/apps/${encodeURIComponent(input.name)}`;
    case "vulnerability":
      return `/images/${encodeURIComponent(input.image)}?tab=security`;
    case "insight":
      return `/ai?insight=${encodeURIComponent(input.insight.id)}`;
    case "dockerfile":
      return `/builds/${encodeURIComponent(input.build)}`;
    case "harden":
      return `/apps/${encodeURIComponent(input.name)}`;
    case "space":
      return "/storage";
    case "performance":
      return `/containers/${encodeURIComponent(input.id)}?tab=stats`;
    case "containerize":
      return `/builds/containerize?${new URLSearchParams({ path: input.folder })}`;
    default:
      return null;
  }
}

/** The part of an input that can be kept: names Quayside looks up again, never gathered facts. */
export function askAgainFor(input: AssistInput): AskAgain | null {
  switch (input.assist) {
    case "container":
      return { assist: "container", engine: input.engine, id: input.id, trouble: input.trouble };
    case "app":
    case "harden":
      return { assist: input.assist, engine: input.engine, name: input.name };
    case "dockerfile":
      return { assist: "dockerfile", engine: input.engine, build: input.build };
    case "space":
      return { assist: "space", engine: input.engine };
    case "performance":
      return { assist: "performance", engine: input.engine, id: input.id };
    default:
      return null;
  }
}

/**
 * The same question asked again, whatever the window's language: the assist, what sets its question
 * apart (a container's trouble, a moment on a timeline, the words asked) and the subject. The
 * assist's label isn't part of it, since it's in the language the window had then.
 */
function questionKey(input: AssistInput, subject: string, background: boolean): string {
  const apart = input.assist === "container" ? [input.trouble, input.at != null] : input.assist === "app" ? [input.at != null] : input.assist === "ask" ? [input.question] : [];
  return JSON.stringify([input.assist, background, ...apart, subject]);
}

/** Keeps an answer that finished. The same question about the same subject replaces its older answer. */
export function recordExplanation(answer: {
  title: string;
  subject: string;
  provider: string;
  model: string;
  text: string;
  input: AssistInput;
  at?: number;
  background?: boolean;
  usage?: AnswerUsage | null;
}): Explanation | null {
  const text = answer.text.trim();
  if (!text) return null;
  const truncated = text.length > MAX_ANSWER_CHARS;
  const entry: Explanation = {
    id: crypto.randomUUID(),
    title: answer.title,
    subject: answer.subject,
    provider: answer.provider,
    model: answer.model,
    at: answer.at ?? Date.now(),
    text: truncated ? text.slice(0, MAX_ANSWER_CHARS) : text,
    truncated,
    href: hrefFor(answer.input),
    ask: askAgainFor(answer.input),
  };
  if (answer.background) entry.background = true;
  if (answer.usage) entry.usage = answer.usage;
  entry.key = questionKey(answer.input, answer.subject, answer.background === true);
  entry.assist = answer.input.assist;
  // Answers kept before keys were stored match by their title, as they always did.
  const kept = current().filter((e) => !(e.key ? e.key === entry.key : e.title === entry.title && e.subject === entry.subject));
  const next = [entry, ...kept].slice(0, MAX_EXPLANATIONS);
  for (const e of current()) if (!next.includes(e)) inputs.delete(e.id);
  inputs.set(entry.id, answer.input);
  commit(next);
  return entry;
}

/** The facts to ask again with: this session's own, or a name Quayside can look up again. */
export function askAgainInput(entry: Explanation): AssistInput | null {
  return inputs.get(entry.id) ?? entry.ask;
}

/** A row's question, to find the newest answer to it. */
export interface AnswerQuestion {
  /** The assist that would answer it. */
  assist: AssistKind;
  subject: string;
  /** What answers kept before 0.12.1, which have no assist, carry as their title instead: OLD_TITLES. */
  titles: readonly string[];
}

export type FindAnswer = (question: AnswerQuestion) => Explanation | undefined;

/**
 * Finds the newest answer to a row's question among `entries`: by the assist that answered, so an
 * answer asked for in one language shows in another, or by the English title an older answer carries.
 */
export function answerFinder(entries: readonly Explanation[]): FindAnswer {
  const byAssist = new Map<string, Explanation>();
  const byTitle = new Map<string, Explanation>();
  for (const e of entries) {
    const [found, key] = e.assist ? [byAssist, `${e.assist}\u0000${e.subject}`] : [byTitle, `${e.title}\u0000${e.subject}`];
    const kept = found.get(key);
    if (!kept || e.at > kept.at) found.set(key, e);
  }
  return ({ assist, subject, titles }) => {
    let newest = byAssist.get(`${assist}\u0000${subject}`);
    for (const title of titles) {
      const old = byTitle.get(`${title}\u0000${subject}`);
      if (old && (!newest || old.at > newest.at)) newest = old;
    }
    return newest;
  };
}

export function removeExplanation(id: string) {
  inputs.delete(id);
  commit(current().filter((e) => e.id !== id));
}

export function clearExplanations() {
  inputs.clear();
  commit([]);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const explanationsNow = current;

export function useExplanations(): Explanation[] {
  return useSyncExternalStore(subscribe, current);
}

/** Tests start from what's on disk. */
export function reloadExplanations() {
  entries = null;
  inputs.clear();
}
