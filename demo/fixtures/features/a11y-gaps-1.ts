/**
 * Accessibility gaps 1 (docs/specs/a11y-gaps.md): More Time on an agent's request and on an
 * assistant's approval card (WCAG 2.2.1). Pause Live Updates, page titles and single-key shortcuts
 * need nothing of their own here; they work on the rest of the demo.
 *
 * `?scenario=a11y-gaps-1-more-time` has an agent's request with 15 seconds left, so its warning and
 * More Time show at once. More Time adds 2 minutes, up to 10 times, as `mcp/confirm.rs` does.
 */
import type { EngineErrorPayload, McpPrompt } from "../../../src/lib/api";
import type { TimeLimit } from "../../../src/lib/timeLimits";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const ID = "a11y-gaps-1";
const is = (name: string) => scenario === `${ID}-${name}`;

export const scenarios = {
  [`${ID}-more-time`]: "An agent asks to restart shop-api-1 and the request has 15 seconds left, so it warns and offers More Time.",
};

/** What More Time adds, and how many times, as confirm.rs has them. */
const MORE_TIME_MS = 120_000;
const MORE_TIME_LIMIT = 10;

const refuse = (message: string): never => {
  throw { code: "invalidInput", message, detail: null } satisfies EngineErrorPayload;
};

/** The request as the backend keeps it, so More Time moves the deadline the window reads back. */
const RESTART: McpPrompt & TimeLimit = {
  id: 41,
  client: "Visual Studio Code",
  tool: "restart_container",
  title: "Restart shop-api-1?",
  detail: "Stops and starts the container shop-api-1 (shop / api) on WSL Containers. Its logs and data are kept.",
  destructive: false,
  engine: "wslc",
  expiresMs: Date.now() + 15_000,
  moreTimeLeft: MORE_TIME_LIMIT,
};

/** More Time on any request the window shows: its deadline moves 2 minutes, as the backend's does. */
function moreTime(limit: TimeLimit): TimeLimit {
  if (Date.now() > limit.expiresMs) refuse("That request's time ran out, so it was already denied.");
  if ((limit.moreTimeLeft ?? 0) <= 0) refuse("That request already had all the extra time it can get.");
  limit.expiresMs += MORE_TIME_MS;
  limit.moreTimeLeft = (limit.moreTimeLeft ?? 0) - 1;
  return { expiresMs: limit.expiresMs, moreTimeLeft: limit.moreTimeLeft };
}

/** Approval cards' deadlines, by prompt, from the first More Time on each. */
const cards = new Map<number, TimeLimit>();

export const handlers: Record<string, Handler> = {
  mcp_more_time: (a) => (Number(a.id) === RESTART.id ? { ...RESTART, ...moreTime(RESTART) } : refuse("That request was already answered, or withdrawn.")),
  ai_agent_more_time: (a) => {
    const id = Number(a.promptId);
    // The demo's approval card starts with 2 minutes (handlers.ts, ?scenario=approval).
    const limit = cards.get(id) ?? { expiresMs: Date.now() + MORE_TIME_MS, moreTimeLeft: MORE_TIME_LIMIT };
    cards.set(id, limit);
    return moreTime(limit);
  },
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  mcp_prompts: (base) => (a) => (is("more-time") ? [RESTART] : base(a)),
};
