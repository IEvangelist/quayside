/**
 * Keeps an open completion list usable while typing. CodeMirror asks a source again on a keystroke
 * unless its last result still holds, and while any source is being asked the list is greyed and
 * Enter falls through to the editor, so a quick Enter after a letter would start a new line instead
 * of taking the suggestion. A source that can answer at once gives CodeMirror an `update` that does,
 * and holds an empty result where it has nothing, so it's asked again only when it has to wait.
 */
import type { CompletionContext, CompletionResult } from "@codemirror/autocomplete";

/** A source's answer now: a result, null for nothing here, or undefined when only waiting (a read, a registry) can answer. */
export type Sync = (context: CompletionContext) => CompletionResult | null | undefined;

/** `result` (or nothing, at `pos`) with an `update` that answers each keystroke through `sync`. */
export function live(result: CompletionResult | null, pos: number, sync: Sync): CompletionResult {
  const update = (_current: CompletionResult, _from: number, _to: number, context: CompletionContext): CompletionResult | null => {
    const next = sync(context);
    return next === undefined ? null : live(next, context.pos, sync);
  };
  return result ? { ...result, update } : { from: pos, options: [], update };
}
