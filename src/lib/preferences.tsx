import { invoke } from "@tauri-apps/api/core";
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { fontStack } from "./fonts";
import { isRecord, readJson, writeJson } from "./storage";

export type Theme = "system" | "light" | "dark";
export type Density = "comfortable" | "compact";
export type Motion = "system" | "reduced";
export type Accent = "orange" | "blue" | "maroon" | "green" | "teal" | "violet" | "rose" | "pinkink" | "mondrian" | "amber" | "graphite";
export type Palette = "galvanized" | "harbor" | "graphite" | "linen" | "sage" | "dusk" | "ink" | "mondrian" | "midnight" | "contrast";
/** How far the accent reaches: controls only, a tint through the chrome, or a filled status bar too. */
export type AccentReach = "subtle" | "tinted" | "vivid";
export type TextScale = 90 | 100 | 110 | 120 | 150 | 200;
/** The scanner to use when more than one is installed. */
export type PreferredScanner = "all" | "trivy" | "grype";
/** Automatic downloads in the background and asks for a restart; Notify only says one is out; Manual never checks on its own. */
export type UpdateMode = "auto" | "notify" | "manual";

export interface Preferences {
  theme: Theme;
  palette: Palette;
  accent: Accent;
  accentReach: AccentReach;
  density: Density;
  motion: Motion;
  textScale: TextScale;
  /** Font families; "" keeps Quayside's default. */
  fontUi: string;
  fontMono: string;
  fontProse: string;
  desktopNotifications: boolean;
  notifyOnSuccess: boolean;
  notifyOnFailure: boolean;
  notifyOnDisconnect: boolean;
  logTimestamps: boolean;
  logWrap: boolean;
  sidebarCollapsed: boolean;
  /** Closing the window keeps Quayside running in the notification area. */
  closeToTray: boolean;
  /** Linux: the desktop's own title bar and window buttons instead of Quayside's. */
  nativeTitleBar: boolean;
  /** Container logs keep this many of the newest lines; older ones are trimmed as new ones arrive. */
  logMaxLines: number;
  /** Days of Quayside's own call logs to keep on disk. */
  diagnosticsDays: number;
  /** Total size Quayside's own call logs may use on disk, in MB. */
  diagnosticsMaxMb: number;
  /** Which scanners a scan runs; "all" joins every installed one. Replaces `scanner`, which always held "trivy" whether or not anyone chose it. */
  scanWith: PreferredScanner;
  updateMode: UpdateMode;
  updateChannel: "stable" | "preview";
}

export const LOG_LINE_PRESETS = [10_000, 50_000, 100_000, 250_000] as const;
export const LOG_LINE_LIMITS = { min: 1_000, max: 1_000_000 };

export const defaultPreferences: Preferences = {
  theme: "system",
  palette: "galvanized",
  accent: "pinkink",
  accentReach: "tinted",
  density: "comfortable",
  motion: "system",
  textScale: 100,
  fontUi: "",
  fontMono: "",
  fontProse: "",
  desktopNotifications: true,
  notifyOnSuccess: true,
  notifyOnFailure: true,
  notifyOnDisconnect: true,
  logTimestamps: false,
  logWrap: true,
  sidebarCollapsed: false,
  closeToTray: true,
  nativeTitleBar: false,
  logMaxLines: 50_000,
  diagnosticsDays: 7,
  diagnosticsMaxMb: 100,
  scanWith: "all",
  updateMode: "auto",
  updateChannel: "stable",
};

export const accents: { id: Accent; label: string }[] = [
  { id: "pinkink", label: "Pink Ink" },
  { id: "orange", label: "Container Orange" },
  { id: "blue", label: "Ocean Blue" },
  { id: "maroon", label: "Maroon" },
  { id: "green", label: "Evergreen" },
  { id: "teal", label: "Harbor Teal" },
  { id: "violet", label: "Violet" },
  { id: "rose", label: "Rose" },
  { id: "mondrian", label: "Mondrian" },
  { id: "amber", label: "Amber" },
  { id: "graphite", label: "Graphite" },
];

export const palettes: { id: Palette; label: string; hint: string }[] = [
  { id: "galvanized", label: "Galvanized", hint: "Cool neutral steel, the default" },
  { id: "harbor", label: "Harbor", hint: "Slate with a blue cast" },
  { id: "graphite", label: "Graphite", hint: "True neutral grays" },
  { id: "linen", label: "Linen", hint: "Warm paper and charcoal" },
  { id: "sage", label: "Sage", hint: "Soft green-gray, easy on the eyes" },
  { id: "dusk", label: "Dusk", hint: "Muted plum-gray" },
  { id: "ink", label: "Ink", hint: "Blackened plum and crisp white, from PinkInk" },
  { id: "mondrian", label: "Mondrian", hint: "Deep indigo, after the GitHub Copilot app's theme" },
  { id: "midnight", label: "Midnight", hint: "Crisp white, near-black" },
  { id: "contrast", label: "High Contrast", hint: "Strong rules, full-strength text" },
];

const STORAGE_KEY = "quayside.preferences.v1";

/** Settings that only make sense as one of a few values; anything else would leave the UI unstyled. */
const CHOICES: Partial<Record<keyof Preferences, readonly unknown[]>> = {
  theme: ["system", "light", "dark"],
  palette: palettes.map((p) => p.id),
  accent: accents.map((a) => a.id),
  accentReach: ["subtle", "tinted", "vivid"],
  density: ["comfortable", "compact"],
  motion: ["system", "reduced"],
  textScale: [90, 100, 110, 120, 150, 200],
  scanWith: ["all", "trivy", "grype"],
  updateMode: ["auto", "notify", "manual"],
  updateChannel: ["stable", "preview"],
};

/**
 * Keeps only settings Quayside knows, with values of the right kind, so a copy from an older
 * version or a hand-edited import can't break the app. Anything dropped keeps its default.
 */
export function sanitizePreferences(raw: unknown): Partial<Preferences> {
  if (!isRecord(raw)) return {};
  const out: Record<string, unknown> = {};
  for (const [key, fallback] of Object.entries(defaultPreferences)) {
    const value = raw[key];
    if (typeof value !== typeof fallback || (typeof value === "number" && !Number.isFinite(value))) continue;
    const choices = CHOICES[key as keyof Preferences];
    if (choices && !choices.includes(value)) continue;
    out[key] = value;
  }
  if (typeof out.logMaxLines === "number") out.logMaxLines = Math.min(LOG_LINE_LIMITS.max, Math.max(LOG_LINE_LIMITS.min, Math.round(out.logMaxLines)));
  return out as Partial<Preferences>;
}

/** Applies the appearance preferences to the document; boot.js mirrors this before first paint. */
export function applyAppearance(p: Preferences) {
  const root = document.documentElement;
  // boot.js paints a first color inline; once the stylesheet is in, the palette owns it.
  root.style.removeProperty("background");
  root.dataset.theme = p.theme;
  root.dataset.palette = p.palette;
  root.dataset.accent = p.accent;
  root.dataset.reach = p.accentReach;
  root.dataset.density = p.density;
  root.dataset.motion = p.motion;
  root.dataset.scale = String(p.textScale);
  const font = (name: string, value: string) => (value ? root.style.setProperty(name, value) : root.style.removeProperty(name));
  font("--font-ui", p.fontUi ? fontStack("ui", p.fontUi) : "");
  font("--font-display", p.fontUi ? fontStack("ui", p.fontUi) : "");
  font("--font-mono", p.fontMono ? fontStack("mono", p.fontMono) : "");
  // Cascadia sets heavy, so the default mono runs lighter; other fonts use their regular weight.
  font("--mono-weight", p.fontMono ? "400" : "");
  font("--font-prose", p.fontProse ? fontStack("prose", p.fontProse) : "");
  syncWindowTheme(p.theme);
}

/**
 * Tells the webview which scheme to prefer, so pages Quayside frames (extensions) see the theme
 * chosen here through `prefers-color-scheme` rather than Windows' setting.
 */
function syncWindowTheme(theme: Preferences["theme"]) {
  if (!("__TAURI_INTERNALS__" in window)) return;
  invoke("window_color_scheme", { scheme: theme }).catch(() => undefined);
}

function load(): Preferences {
  return { ...defaultPreferences, ...sanitizePreferences(readJson<unknown>(STORAGE_KEY, null)) };
}

interface PreferencesContextValue {
  preferences: Preferences;
  update: (patch: Partial<Preferences>) => void;
  reset: (keys?: (keyof Preferences)[]) => void;
  replace: (next: Partial<Preferences>) => void;
}

const PreferencesContext = createContext<PreferencesContextValue | null>(null);

export function PreferencesProvider({ children }: { children: ReactNode }) {
  const [preferences, setPreferences] = useState<Preferences>(load);

  useEffect(() => {
    writeJson(STORAGE_KEY, preferences);
    applyAppearance(preferences);
  }, [preferences]);

  const update = useCallback((patch: Partial<Preferences>) => setPreferences((p) => ({ ...p, ...patch })), []);
  const reset = useCallback(
    (keys?: (keyof Preferences)[]) =>
      setPreferences((p) => {
        if (!keys) return defaultPreferences;
        const next = { ...p };
        for (const key of keys) (next as Record<string, unknown>)[key] = defaultPreferences[key];
        return next;
      }),
    [],
  );
  const replace = useCallback((next: Partial<Preferences>) => {
    setPreferences({ ...defaultPreferences, ...sanitizePreferences(next) });
  }, []);

  const value = useMemo(() => ({ preferences, update, reset, replace }), [preferences, update, reset, replace]);
  return <PreferencesContext.Provider value={value}>{children}</PreferencesContext.Provider>;
}

export function usePreferences() {
  const context = useContext(PreferencesContext);
  if (!context) throw new Error("usePreferences must be used inside PreferencesProvider");
  return context;
}

export function useReducedMotion(): boolean {
  const { preferences } = usePreferences();
  const [systemReduced, setSystemReduced] = useState(() => window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  useEffect(() => {
    const query = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onChange = () => setSystemReduced(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);
  return preferences.motion === "reduced" || systemReduced;
}
