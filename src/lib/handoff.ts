import { engineNames, type EngineKind } from "./api";
import { t } from "./i18n";

/**
 * Handing a finished answer from Quayside's assistant to the user's own agent, which reaches
 * Quayside through its MCP server. VS Code opens its chat in agent mode with the prompt filled in,
 * from the `vscode://GitHub.Copilot-Chat/chat?agent=agent%26prompt=…` link VS Code's own docs use;
 * the Copilot CLI gets a `copilot -i` command line to paste in a terminal. Both carry the answer
 * exactly as Quayside shows it, so values it hid stay hidden.
 */

export interface Handoff {
  /** The assist's label, like Diagnose, and what it was about. */
  title: string;
  subject: string;
  engine: EngineKind;
  /** The question asked in Ask Quayside, when it came from there. */
  question?: string;
  answer: string;
}

/** The longest VS Code link Quayside opens; some systems cut longer ones short. */
export const LINK_LIMIT = 2000;
/** The most of an answer a Copilot CLI command carries. */
const CLI_ANSWER_LIMIT = 8000;

export function handoffPrompt(h: Handoff, answer = h.answer): string {
  const engine = engineNames[h.engine];
  const about = h.question
    ? t("handoff.prompt.asked", "I asked Quayside's assistant \"{{question}}\" about my containers on {{engine}}. Its answer:", { question: h.question, engine })
    : t("handoff.prompt.ran", "Quayside's assistant ran {{assist}} on {{subject}} ({{engine}}). Its answer:", { assist: h.title, subject: h.subject, engine });
  return [
    about,
    "",
    answer.trim(),
    "",
    t(
      "handoff.prompt.pickUp",
      "Pick it up from here with the quayside MCP tools. Check that the answer still holds against what's running now before changing anything; Quayside asks me before each change.",
    ),
  ].join("\n");
}

/** The answer cut to at most `max` characters, at a line break or space when there's one near the end. */
function cut(answer: string, max: number): string {
  if (answer.length <= max) return answer;
  const head = answer.slice(0, max);
  const line = head.lastIndexOf("\n");
  const space = head.lastIndexOf(" ");
  return head.slice(0, line > max / 2 ? line : space > max / 2 ? space : max).trimEnd();
}

/**
 * VS Code reads the link's query twice: once as part of the URI and once as form parameters. So
 * the prompt is form-encoded (spaces as +), then its % signs are encoded again, and the parameters
 * are joined by %26 rather than &.
 */
export function vscodeChatLink(prompt: string, insiders = false): string {
  const form = new URLSearchParams({ prompt }).toString().slice("prompt=".length);
  return `${insiders ? "vscode-insiders" : "vscode"}://GitHub.Copilot-Chat/chat?agent=agent%26prompt=${form.replace(/%/g, "%25")}`;
}

/**
 * The VS Code link for an answer, shortened to fit when it's long (the question as well as the
 * answer, since a long or non-ASCII question can fill the link on its own); `full` is the whole
 * prompt, for the clipboard, when it was. `link` is null when nothing fits: the clipboard only.
 */
export function vscodeHandoff(h: Handoff, insiders = false): { link: string | null; full: string | null } {
  const whole = handoffPrompt(h);
  let link = vscodeChatLink(whole, insiders);
  if (link.length <= LINK_LIMIT) return { link, full: null };
  let max = Math.max(h.answer.length, h.question?.length ?? 0);
  do {
    max = Math.floor(max * 0.8);
    const question = h.question === undefined ? undefined : cut(h.question, max);
    link = vscodeChatLink(handoffPrompt({ ...h, question }, `${cut(h.answer, max)}\n\n${t("handoff.prompt.shortened", "(Shortened. The whole answer is on the clipboard.)")}`), insiders);
  } while (link.length > LINK_LIMIT && max > 0);
  return { link: link.length <= LINK_LIMIT ? link : null, full: whole };
}

/**
 * A command line that starts a Copilot CLI session with the prompt. On Windows it's quoted for
 * PowerShell: its single quotes (and the curly ones it also treats as quotes) are doubled, and
 * double quotes become single ones, since Windows PowerShell drops them from a program's arguments.
 * Elsewhere it's quoted for a POSIX shell.
 */
export function copilotCliCommand(h: Handoff, windows: boolean): string {
  const prompt = handoffPrompt(h, h.answer.length > CLI_ANSWER_LIMIT ? `${cut(h.answer, CLI_ANSWER_LIMIT)}\n\n${t("handoff.prompt.shortenedCli", "(Shortened.)")}` : h.answer);
  const quoted = windows ? `'${prompt.replace(/"/g, "'").replace(/['\u2018\u2019\u201a\u201b]/g, "$&$&")}'` : `'${prompt.replace(/'/g, "'\\''")}'`;
  return `copilot -i ${quoted}`;
}
