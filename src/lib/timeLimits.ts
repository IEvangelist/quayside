/**
 * Time limits on requests that count as Deny when nobody answers (WCAG 2.2.1): the MCP
 * confirmation and the assistant's approval card. `src-tauri/src/mcp/confirm.rs` owns the deadline,
 * so More Time asks it to move one, and the agent's call or the assistant's step waits for the new
 * one.
 */
import { call } from "./api";

/** With this much time left, a request says so and offers More Time. */
export const WARN_MS = 20_000;

/** What More Time adds, as `MORE_TIME` in confirm.rs. */
export const MORE_TIME_MS = 120_000;

/** A request's time limit, as the backend sends it with the request. */
export interface TimeLimit {
  /** Unix milliseconds after which it counts as Deny. */
  expiresMs: number;
  /** How many more times More Time can move it later; it stops at 10. */
  moreTimeLeft?: number;
}

export const timeLimitsApi = {
  /** More Time on an agent's request in the MCP confirmation. */
  mcp: (id: number) => call<TimeLimit>("mcp_more_time", { id }),
  /** More Time on an approval card in an assistant's turn. */
  approval: (jobId: string, promptId: number) => call<TimeLimit>("ai_agent_more_time", { jobId, promptId }),
};

/** Whole seconds until `expiresMs`, at least 0. */
export function secondsLeft(expiresMs: number, now: number): number {
  return Math.max(0, Math.ceil((expiresMs - now) / 1000));
}

/** Whether a request with this deadline shows its warning now. */
export function warning(expiresMs: number, now: number): boolean {
  const left = expiresMs - now;
  return left > 0 && left <= WARN_MS;
}
