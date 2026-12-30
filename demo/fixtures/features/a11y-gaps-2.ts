/**
 * Accessibility gaps, part two (docs/specs/a11y-gaps.md): tooltips, language, labels, graphs and
 * dragging. Undo for a removed saved log query is the only part that reaches the backend; it puts
 * the query back in w2-log-queries.ts's list, where the other saved-query commands keep it.
 */
import type { SavedQuery } from "../../../src/lib/logquery";
import type { Handler } from "../plumbing";
import { restoreSavedQuery } from "./w2-log-queries";

export const scenarios = {};

export const handlers: Record<string, Handler> = {
  log_query_restore: (a) => restoreSavedQuery(a.query as SavedQuery),
};
