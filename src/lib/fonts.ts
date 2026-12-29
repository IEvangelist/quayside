/** Font choices for the interface, code and reading, with detection of which are installed. */
import { t } from "./i18n";

export type FontRole = "ui" | "mono" | "prose";

export interface FontChoice {
  /** The family name, or "" for Quayside's default stack. */
  family: string;
  label: string;
}

// i18n-ignore-start: font names
const CANDIDATES: Record<FontRole, string[]> = {
  ui: ["Segoe UI", "Aptos", "Inter", "Atkinson Hyperlegible", "Roboto", "Noto Sans", "IBM Plex Sans", "Source Sans 3", "Open Sans", "Lato", "Verdana", "Arial"],
  mono: ["Cascadia Code", "Consolas", "JetBrains Mono", "Fira Code", "Source Code Pro", "IBM Plex Mono", "Iosevka", "Hack", "Lucida Console", "Courier New"],
  prose: ["Georgia", "Charter", "Cambria", "Iowan Old Style", "Source Serif 4", "Merriweather", "Literata", "Palatino Linotype", "Segoe UI", "Atkinson Hyperlegible", "Inter"],
};

/** The family each role's default choice names; the reading font follows the interface's. */
const DEFAULT_FAMILY: Record<FontRole, string> = { ui: "Segoe UI Variable", mono: "Cascadia Mono", prose: "" };
// i18n-ignore-end

/** The CSS stack for a chosen family, falling back to the role's generic family. */
export function fontStack(role: FontRole, family: string) {
  const generic = role === "mono" ? "ui-monospace, monospace" : role === "prose" && /georgia|charter|cambria|serif|merriweather|literata|palatino|iowan/i.test(family) ? "serif" : "system-ui, sans-serif";
  return `"${family.replace(/"/g, "")}", ${generic}`;
}

let canvas: HTMLCanvasElement | null = null;

/**
 * Whether a font is installed: text set in it measures differently from the same text in each
 * generic fallback. Works for local fonts without asking the system for its font list.
 */
export function isInstalled(family: string) {
  canvas ??= document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  if (!ctx) return true;
  const sample = "mmmmmmmmmmlli1|WQ@#%&-_ 0123456789";
  return ["monospace", "serif", "sans-serif"].some((generic) => {
    ctx.font = `72px ${generic}`;
    const base = ctx.measureText(sample).width;
    ctx.font = `72px "${family}", ${generic}`;
    return ctx.measureText(sample).width !== base;
  });
}

const cache: Partial<Record<FontRole, FontChoice[]>> = {};

/** The default plus every candidate that's installed on this machine. */
export function fontChoices(role: FontRole, current: string): FontChoice[] {
  cache[role] ??= CANDIDATES[role].filter(isInstalled).map((family) => ({ family, label: family }));
  const label = t("fonts.choice.default", { prose: "Same as interface (default)", other: "{{font}} (default)" }, { select: role, font: DEFAULT_FAMILY[role] });
  const list = [{ family: "", label }, ...cache[role]!];
  // Keep a saved choice listed even if it was uninstalled since, so the picker can show it.
  if (current && !list.some((c) => c.family === current)) list.push({ family: current, label: t("fonts.choice.notInstalled", "{{font}} (not installed)", { font: current }) });
  return list;
}
