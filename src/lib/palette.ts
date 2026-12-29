/** The command palette's model, kept apart from the component so it can be tested. */

import type { AppModel, WatchStatus } from "./api";
import { t } from "./i18n";
import { hasWatchRules, isWatching } from "./watching";

export interface PaletteCommand<Icon = unknown> {
  id: string;
  label: string;
  icon: Icon;
  hint?: string;
  run: () => void;
}

export interface PaletteSection<C extends { label: string } = PaletteCommand> {
  id: string;
  title: string;
  items: C[];
}

/** Commands whose label contains the query, keeping section order; empty sections drop out. */
export function filterSections<C extends { label: string }>(sections: PaletteSection<C>[], query: string, contains: (text: string, sub: string) => boolean): PaletteSection<C>[] {
  const q = query.trim();
  if (!q) return sections;
  return sections.map((s) => ({ ...s, items: s.items.filter((c) => contains(c.label, q)) })).filter((s) => s.items.length > 0);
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