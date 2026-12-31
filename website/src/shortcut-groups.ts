import { contextShortcuts, type ShortcutGroup } from "@app/lib/contextShortcuts";

/** Every place-specific shortcut group in the app, each listed once, in the order the app's pages come. */
export function allContextGroups(): ShortcutGroup[] {
  const probes: [string, string][] = [
    ["/containers", ""],
    ["/containers/x", "?tab=inspect"],
    ["/containers/x", "?tab=logs"],
    ["/containers/x", "?tab=terminal"],
    ["/containers/x", "?tab=files"],
    ["/builds/dockerfile", ""],
    ["/settings", ""],
  ];
  const seen = new Map<string, ShortcutGroup>();
  for (const [path, search] of probes) for (const g of contextShortcuts(path, search)) if (!seen.has(g.title)) seen.set(g.title, g);
  return [...seen.values()];
}

/** The keyboard shortcuts page's anchor for a group. */
export const shortcutAnchor = (title: string) => title.toLowerCase().replace(/[^a-z0-9]+/g, "-");
