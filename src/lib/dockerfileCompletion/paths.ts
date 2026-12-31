/**
 * COPY and ADD sources from the build folder, one folder level at a time, through
 * `craft_context_paths` (`src-tauri/src/craft/complete.rs`), marking what `.dockerignore` leaves out.
 * A listing is kept for 5 seconds, so typing within a folder asks once.
 */
import type { Completion, CompletionContext, CompletionResult } from "@codemirror/autocomplete";
import { call } from "../api";
import { t } from "../i18n";
import { spotAt } from "./spot";
import { reopen } from "./ui";

export interface ContextEntry {
  name: string;
  dir: boolean;
  /** `.dockerignore` leaves it out of the build. */
  ignored: boolean;
}

export interface ContextListing {
  /** Folders first, then files. */
  entries: ContextEntry[];
  truncated: boolean;
}

const LISTING_MS = 5_000;
const listings = new Map<string, { at: number; value: Promise<ContextListing> }>();

/** One level of the build folder `context`, at `dir` inside it. A folder that can't be read lists nothing. */
export function contextPaths(context: string, dir: string): Promise<ContextListing> {
  const key = `${context}\u0000${dir}`;
  const hit = listings.get(key);
  if (hit && Date.now() - hit.at < LISTING_MS) return hit.value;
  const value = call<ContextListing>("craft_context_paths", { context, dir }).catch((): ContextListing => ({ entries: [], truncated: false }));
  listings.set(key, { at: Date.now(), value });
  return value;
}

export function clearPathCache() {
  listings.clear();
}

export function pathSource(deps: { context: () => string | null }) {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const spot = spotAt(context.state, context.pos);
    if (spot?.kind !== "path") return null;
    const root = deps.context();
    if (!root) return null;
    const listing = await contextPaths(root, spot.dir);
    if (context.aborted) return null;
    const left = t("dockerfileCompletion.detail.ignored", "Left out by .dockerignore");
    const options = listing.entries.map((e) => {
      const option: Completion = {
        label: e.dir ? `${e.name}/` : e.name,
        type: e.dir ? "namespace" : "text",
        detail: e.ignored ? left : undefined,
        boost: (e.dir ? 5 : 0) - (e.ignored ? 40 : 0),
      };
      if (e.dir) reopen.add(option);
      return option;
    });
    return options.length ? { from: spot.from, options, validFor: /^[^/\s"']*$/ } : null;
  };
}
