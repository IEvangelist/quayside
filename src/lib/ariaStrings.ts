/**
 * React Aria's own strings (a popover's hidden Dismiss button, a table's sort announcements, a date
 * field's segments) in the Preview languages, loaded when one is picked. scripts/vite-i18n.mjs
 * points each of React Aria's string tables for those languages at a slot here. A slot holds the
 * English strings until its language loads, so React Aria reads English wherever the window isn't
 * in that language, as it did before; @react-aria/optimize-locales-plugin leaves the other
 * languages out of the build. Where the build doesn't use the plugin (`vite dev`, tests, the docs
 * site), React Aria keeps all its languages and there are no slots to fill.
 */

type Strings = Record<string, unknown>;

/** The slots for each of React Aria's tables, found by its English strings, then by locale. */
const slots = new Map<Strings, Map<string, Strings>>();

/** Called by the modules scripts/vite-i18n.mjs writes: the object React Aria reads for a table in `locale`. */
export function slot(locale: string, english: Strings): Strings {
  let byLocale = slots.get(english);
  if (!byLocale) slots.set(english, (byLocale = new Map()));
  let live = byLocale.get(locale);
  if (!live) byLocale.set(locale, (live = { ...english }));
  return live;
}

/** Each lazily loaded locale's tables, one chunk per language: pairs of a table's English strings and its strings in that locale. */
const LOADERS: Record<string, () => Promise<{ default: [Strings, Strings][] }>> = {
  "de-DE": () => import("virtual:quayside/react-aria-strings/de-DE"),
  "es-ES": () => import("virtual:quayside/react-aria-strings/es-ES"),
  "fr-FR": () => import("virtual:quayside/react-aria-strings/fr-FR"),
  "ja-JP": () => import("virtual:quayside/react-aria-strings/ja-JP"),
  "pt-BR": () => import("virtual:quayside/react-aria-strings/pt-BR"),
  "zh-CN": () => import("virtual:quayside/react-aria-strings/zh-CN"),
};

let filled: string | null = null;

/** Loads `locale`'s strings into its slots, and puts English back in the ones filled before. */
export async function fillAriaStrings(locale: string | null): Promise<void> {
  if (locale === filled) return;
  const load = locale ? LOADERS[locale] : undefined;
  const tables = load && slots.size > 0 ? (await load()).default : [];
  for (const [english, byLocale] of slots) {
    const before = filled ? byLocale.get(filled) : undefined;
    if (before) Object.assign(before, english);
  }
  for (const [english, strings] of tables) {
    const live = locale ? slots.get(english)?.get(locale) : undefined;
    if (live) Object.assign(live, strings);
  }
  filled = locale;
}
