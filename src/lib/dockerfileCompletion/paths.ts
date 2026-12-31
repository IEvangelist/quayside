/**
 * COPY and ADD sources from the build folder, one folder level at a time, through
 * `craft_context_paths` (`src-tauri/src/craft/complete.rs`), marking what `.dockerignore` leaves out.
 * A listing is kept for 5 seconds, so typing within a folder asks once.
 */
import type { Completion, CompletionContext, CompletionResult } from "@codemirror/autocomplete";
import { call } from "../api";
import { t } from "../i18n";
import { live, type Sync } from "./live";
import { spotAt, type Spot } from "./spot";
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
const listings = new Map<string, { at: number; value: Promise<ContextListing>; settled?: ContextListing }>();

/** One level of the build folder `context`, at `dir` inside it. A folder that can't be read lists nothing. */
export function contextPaths(context: string, dir: string): Promise<ContextListing> {
  const key = `${context}\u0000${dir}`;
  const hit = listings.get(key);
  if (hit && Date.now() - hit.at < LISTING_MS) return hit.value;
  const value = call<ContextListing>("craft_context_paths", { context, dir }).catch((): ContextListing => ({ entries: [], truncated: false }));
  const entry: { at: number; value: Promise<ContextListing>; settled?: ContextListing } = { at: Date.now(), value };
  void value.then((listing) => (entry.settled = listing));
  listings.set(key, entry);
  return value;
}

/** The listing `contextPaths` already has for `dir`, without asking. */
export function cachedPaths(context: string, dir: string): ContextListing | undefined {
  const hit = listings.get(`${context}\u0000${dir}`);
  return hit && Date.now() - hit.at < LISTING_MS ? hit.settled : undefined;
}

export function clearPathCache() {
  listings.clear();
}

function pathResult(from: number, listing: ContextListing): CompletionResult | null {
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
  return options.length ? { from, options, validFor: /^[^/\s"']*$/ } : null;
}

export function pathSource(deps: { context: () => string | null }) {
  const sync: Sync = (context) => {
    const spot = spotAt(context.state, context.pos);
    const root = deps.context();
    if (spot?.kind !== "path" || !root) return null;
    const listing = cachedPaths(root, spot.dir);
    return listing ? pathResult(spot.from, listing) : undefined;
  };
  return (context: CompletionContext): CompletionResult | Promise<CompletionResult | null> => {
    const now = sync(context);
    if (now !== undefined) return live(now, context.pos, sync);
    const spot = spotAt(context.state, context.pos) as Extract<Spot, { kind: "path" }>;
    return contextPaths(deps.context()!, spot.dir).then((listing) => (context.aborted ? null : live(pathResult(spot.from, listing), context.pos, sync)));
  };
}
