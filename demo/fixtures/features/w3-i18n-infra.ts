/**
 * Localization infrastructure (docs/specs/w3-i18n-infra.md). The window's language lives with the
 * other preferences in localStorage and the catalogs load as chunks, so there are no commands to
 * answer and no scenarios: this lists the Preview languages flag in Labs. `?flags=preview-languages`
 * starts it on.
 */
import type { DemoFlag } from "./w0-flags-policy";

export const scenarios = {};

export const flags: DemoFlag[] = [
  {
    id: "preview-languages",
    title: "Preview languages",
    summary: "Lists machine-translated languages under Appearance before native speakers have checked them, with a pseudo-locale that shows where longer text gets cut off.",
    effects: [{ kind: "changes", text: "Shows machine-translated languages and the pseudo-locale under Appearance" }],
    docs: "settings#language",
  },
];
