/** The command palette's model, kept apart from the component so it can be tested. */

import type { AppModel, WatchStatus } from "./api";
import { t } from "./i18n";
import { readJson, writeJson } from "./storage";
import { hasWatchRules, isWatching } from "./watching";

export interface PaletteCommand<Icon = unknown> {
  id: string;
  label: string;
  icon: Icon;
  hint?: string;
  /** Other words that find it, in the window's language and the CLI's: "prune" finds Remove Unused Images…. */
  keywords?: readonly string[];
  run: () => void;
}

export interface PaletteSection<C extends { label: string } = PaletteCommand> {
  id: string;
  title: string;
  items: C[];
}

type Matchable = { label: string; keywords?: readonly string[] };
type Compare = (text: string, sub: string) => boolean;

const startsWithAnyCase: Compare = (text, sub) => text.toLowerCase().startsWith(sub.toLowerCase());

/**
 * Whether a keyword matches the query from the start of one of its words: "run" finds "docker run"
 * but not "prune", and "nginx" or "alpine" finds `nginx:1.29-alpine`. A query of several words can
 * match anywhere in it.
 */
function keywordMatches(keyword: string, query: string, contains: Compare, startsWith: Compare): boolean {
  return startsWith(keyword, query) || keyword.split(/[\s/:@._-]+/).some((word) => startsWith(word, query)) || (/\s/.test(query) && contains(keyword, query));
}

/** Whether a command's name holds the query, or one of its keywords starts with it. */
export function commandMatches(command: Matchable, query: string, contains: Compare, startsWith: Compare = startsWithAnyCase): boolean {
  return contains(command.label, query) || (command.keywords ?? []).some((k) => keywordMatches(k, query, contains, startsWith));
}

/** Commands whose label contains the query, or whose keywords start with it, keeping section order; empty sections drop out. */
export function filterSections<C extends Matchable>(sections: PaletteSection<C>[], query: string, contains: Compare, startsWith: Compare = startsWithAnyCase): PaletteSection<C>[] {
  const q = query.trim();
  if (!q) return sections;
  return sections.map((s) => ({ ...s, items: s.items.filter((c) => commandMatches(c, q, contains, startsWith)) })).filter((s) => s.items.length > 0);
}

/**
 * Keywords from a message that lists them with commas (a translation keeps its own separators), then
 * words no language changes, such as the CLI's.
 */
export function words(list: string, ...more: string[]): string[] {
  return [...list.split(/[,،、，;；]/).map((w) => w.trim()).filter(Boolean), ...more];
}

/** Where the commands run from the palette are kept, newest first: ids only, which no language changes. */
export const RECENT_KEY = "quayside.palette.recent.v1";
/** How many ids it keeps; a container's commands go once it's removed, so it keeps more than it shows. */
const RECENT_KEEP = 12;
/** How many show, with nothing typed. */
export const RECENT_SHOWN = 5;
/** Commands that mean something else from one moment to the next: AI's, by their place in its list, and what was typed. */
const FLEETING = /^(explain-|recent-)|^(ask-quayside|find-on-engines)$/;

export function readRecent(): string[] {
  return readJson<unknown[]>(RECENT_KEY, [], Array.isArray)
    .filter((id): id is string => typeof id === "string" && !FLEETING.test(id))
    .slice(0, RECENT_KEEP);
}

export function rememberRecent(id: string) {
  if (FLEETING.test(id)) return;
  writeJson(RECENT_KEY, [id, ...readRecent().filter((r) => r !== id)].slice(0, RECENT_KEEP));
}

/**
 * The recent commands that are still offered, newest first. Their ids take a prefix, so they don't
 * clash in the list with the same command in its own section, and `source` names the command.
 */
export function recentCommands<C extends { id: string }>(recent: readonly string[], sections: readonly PaletteSection<C & { label: string }>[]): (C & { source: string })[] {
  const byId = new Map(sections.flatMap((s) => s.items).map((c) => [c.id, c]));
  return recent
    .map((id) => byId.get(id))
    .filter((c): c is C & { label: string } => !!c)
    .slice(0, RECENT_SHOWN)
    .map((c) => ({ ...c, id: `recent-${c.id}`, source: c.id }));
}

/** At most `max` of a section's items while nothing is typed; typing finds the rest. */
export function firstOf<C extends { label: string }>(section: PaletteSection<C>, max: number): PaletteSection<C> {
  return section.items.length > max ? { ...section, items: section.items.slice(0, max) } : section;
}

/** With nothing typed: what's about this page, recent commands, then containers, images and apps, then commands. */
const EMPTY_ORDER = ["container-ops", "explain", "recent", "containers", "images", "apps", "actions", "go", "extensions"];
/** Typed: commands first, then what matches among containers, images, apps, Labs switches and templates. */
const TYPED_ORDER = ["explain", "go", "actions", "extensions", "containers", "images", "apps", "labs", "templates"];
/** Sections that show only once a query matches them: turning on a Labs feature, launching a template. */
const TYPED_ONLY = new Set(["labs", "templates"]);

/** The sections in the order the palette lists them; sections it doesn't know keep their place at the end. */
export function arrange<C extends { label: string }>(sections: PaletteSection<C>[], typed: boolean): PaletteSection<C>[] {
  const order = typed ? TYPED_ORDER : EMPTY_ORDER;
  const rank = (id: string) => (order.includes(id) ? order.indexOf(id) : order.length);
  return sections.filter((s) => typed || !TYPED_ONLY.has(s.id)).sort((a, b) => rank(a.id) - rank(b.id));
}

/** Adds "Ask Quayside: …" after the matches once something is typed and AI is on; it's never filtered out. */
export function withAsk<C extends { label: string }>(sections: PaletteSection<C>[], query: string, aiOn: boolean, make: (question: string) => C): PaletteSection<C>[] {
  const q = query.trim();
  if (!aiOn || !q) return sections;
  return [...sections, { id: "ask", title: t("palette.withAsk.title", "Ask Quayside"), items: [make(q)] }];
}

/** The app whose page is open, from the route: `/apps/shop?tab=watch` is shop. */
export function appOnScreen(pathname: string): string | null {
  const raw = /^\/apps\/([^/]+)/.exec(pathname)?.[1];
  if (!raw) return null;
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** Start Watching or Stop Watching for an app with watch rules, as its Watch toggle would: stop while it's watched, start once it runs. */
export function watchCommand(app: Pick<AppModel, "name" | "file" | "running" | "watch"> | undefined, status: WatchStatus | null | undefined): { on: boolean; label: string } | null {
  if (!app || !hasWatchRules(app.watch)) return null;
  if (isWatching(status)) return { on: false, label: t("palette.watchCommand.stop", "Stop Watching {{app}}", { app: app.name }) };
  if (app.running > 0 && app.file) return { on: true, label: t("palette.watchCommand.start", "Start Watching {{app}}", { app: app.name }) };
  return null;
}