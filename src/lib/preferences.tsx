import { invoke } from "@tauri-apps/api/core";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { fontStack } from "./fonts";
import { LANGUAGE_CHOICES, t, type LanguageChoice } from "./i18n";
import { usePolicy, type PolicyView } from "./policy";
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
/** Automatic image update checks: never (the default), or once a day or week. */
export type ImageUpdateChecks = "off" | "daily" | "weekly";

export interface Preferences {
  /** The window's language: the system's, English, a machine-translated language or the pseudo-locale. */
  language: LanguageChoice;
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
  /** How often Quayside checks images for updates on its own, while the window is idle. Off makes no calls. */
  imageUpdateChecks: ImageUpdateChecks;
  /**
   * Shortcuts that are one key without Ctrl or Alt, such as ? and [ (WCAG 2.1.4). Turned off, they
   * do nothing, for speech input and anyone who presses keys by accident.
   */
  singleKeyShortcuts: boolean;
  /** How large each sandbox's flight record may grow, in MB, before its oldest events go. */
  flightRecordMb: number;
  /** How many of a flight record's newest events its tab loads. */
  flightEventsShown: number;
  /** How far Shift+Left and Shift+Right move the flight recorder's playhead, in seconds. */
  flightStepSeconds: number;
  /**
   * The Dockerfile editor suggests images, tags and digests from registries while you type. Off, it
   * suggests only the engine's images, its own list of official images and the file's stages, and
   * asks no registry anything.
   */
  imageSuggestions: boolean;
}

export const LOG_LINE_PRESETS = [10_000, 50_000, 100_000, 250_000] as const;
export const LOG_LINE_LIMITS = { min: 1_000, max: 1_000_000 };
/** The bounds of the flight recorder's settings; the backend clamps to the same ones. */
export const FLIGHT_LIMITS = {
  flightRecordMb: { min: 1, max: 1_024, presets: [4, 16, 64, 256] },
  flightEventsShown: { min: 500, max: 50_000, presets: [2_000, 5_000, 10_000, 25_000] },
  flightStepSeconds: { min: 1, max: 3_600, presets: [10, 30, 60, 300] },
} as const;

export const defaultPreferences: Preferences = {
  language: "system",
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
  imageUpdateChecks: "off",
  singleKeyShortcuts: true,
  flightRecordMb: 4,
  flightEventsShown: 2_000,
  flightStepSeconds: 30,
  imageSuggestions: true,
};

/** A choice whose name, and hint if it has one, are read in the window's language each time. */
const accent = (id: Accent, label: () => string) => ({ id, get label() { return label(); } });
const palette = (id: Palette, label: () => string, hint: () => string) => ({ id, get label() { return label(); }, get hint() { return hint(); } });

export const accents: { id: Accent; label: string }[] = [
  accent("pinkink", () => t("preferences.accent.pinkink", "Pink Ink")),
  accent("orange", () => t("preferences.accent.orange", "Container Orange")),
  accent("blue", () => t("preferences.accent.blue", "Ocean Blue")),
  accent("maroon", () => t("preferences.accent.maroon", "Maroon")),
  accent("green", () => t("preferences.accent.green", "Evergreen")),
  accent("teal", () => t("preferences.accent.teal", "Harbor Teal")),
  accent("violet", () => t("preferences.accent.violet", "Violet")),
  accent("rose", () => t("preferences.accent.rose", "Rose")),
  accent("mondrian", () => t("preferences.accent.mondrian", "Mondrian")),
  accent("amber", () => t("preferences.accent.amber", "Amber")),
  accent("graphite", () => t("preferences.accent.graphite", "Graphite")),
];

export const palettes: { id: Palette; label: string; hint: string }[] = [
  palette("galvanized", () => t("preferences.palette.galvanized", "Galvanized"), () => t("preferences.palette.galvanizedHint", "Cool neutral steel, the default")),
  palette("harbor", () => t("preferences.palette.harbor", "Harbor"), () => t("preferences.palette.harborHint", "Slate with a blue cast")),
  palette("graphite", () => t("preferences.palette.graphite", "Graphite"), () => t("preferences.palette.graphiteHint", "True neutral grays")),
  palette("linen", () => t("preferences.palette.linen", "Linen"), () => t("preferences.palette.linenHint", "Warm paper and charcoal")),
  palette("sage", () => t("preferences.palette.sage", "Sage"), () => t("preferences.palette.sageHint", "Soft green-gray, easy on the eyes")),
  palette("dusk", () => t("preferences.palette.dusk", "Dusk"), () => t("preferences.palette.duskHint", "Muted plum-gray")),
  palette("ink", () => t("preferences.palette.ink", "Ink"), () => t("preferences.palette.inkHint", "Blackened plum and crisp white, from PinkInk")),
  palette("mondrian", () => t("preferences.palette.mondrian", "Mondrian"), () => t("preferences.palette.mondrianHint", "Deep indigo, after the GitHub Copilot app's theme")),
  palette("midnight", () => t("preferences.palette.midnight", "Midnight"), () => t("preferences.palette.midnightHint", "Crisp white, near-black")),
  palette("contrast", () => t("preferences.palette.contrast", "High Contrast"), () => t("preferences.palette.contrastHint", "Strong rules, full-strength text")),
];

export const PREFERENCES_KEY = "quayside.preferences.v1";

/** Settings that only make sense as one of a few values; anything else would leave the UI unstyled. */
const CHOICES: Partial<Record<keyof Preferences, readonly unknown[]>> = {
  language: LANGUAGE_CHOICES,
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
  imageUpdateChecks: ["off", "daily", "weekly"],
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
  for (const [key, { min, max }] of Object.entries(FLIGHT_LIMITS)) {
    const n = out[key];
    if (typeof n === "number") out[key] = Math.min(max, Math.max(min, Math.round(n)));
  }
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
  return { ...defaultPreferences, ...sanitizePreferences(readJson<unknown>(PREFERENCES_KEY, null)) };
}

/** The preferences in effect, for code that runs outside React; null until the provider has rendered. */
let inEffect: Preferences | null = null;

/** One preference in effect now, policy locks included, for code outside React such as an editor extension. */
export function preferenceNow<K extends keyof Preferences>(key: K): Preferences[K] {
  return (inEffect ?? load())[key];
}

/** What an organization's policy does to preferences: values it locks, and values a new install starts with and Reset goes back to. */
export interface ManagedPreferences {
  locked: Partial<Preferences>;
  recommended: Partial<Preferences>;
  /** Where each of those keys is set: a registry key or a file. */
  sources: Partial<Record<keyof Preferences, string>>;
}

/** A policy value as the preference's own type: registry DWORDs of 0 and 1 for switches, numbers written as text. */
function coerce(fallback: unknown, value: unknown): unknown {
  if (typeof fallback === "boolean") {
    if (value === 0 || value === "0" || value === "false") return false;
    if (value === 1 || value === "1" || value === "true") return true;
  }
  if (typeof fallback === "number" && typeof value === "string" && value.trim() !== "" && Number.isFinite(Number(value))) return Number(value);
  return value;
}

/** The preferences a policy sets. A value Quayside can't use, such as an unknown theme, is left out. */
export function managedPreferences(policy: PolicyView | null): ManagedPreferences {
  const out: ManagedPreferences = { locked: {}, recommended: {}, sources: {} };
  for (const setting of policy?.settings ?? []) {
    if (!(setting.key in defaultPreferences)) continue;
    const key = setting.key as keyof Preferences;
    const clean = sanitizePreferences({ [key]: coerce(defaultPreferences[key], setting.value) });
    if (!(key in clean)) continue;
    Object.assign(setting.locked ? out.locked : out.recommended, { [key]: clean[key] });
    out.sources[key] = setting.source;
  }
  return out;
}

const NOT_MANAGED: ManagedPreferences = { locked: {}, recommended: {}, sources: {} };

interface PreferencesContextValue {
  /** In effect: your choices, with any the organization locks set its way. */
  preferences: Preferences;
  /** Changes your choices; a locked key keeps the organization's value. */
  update: (patch: Partial<Preferences>) => void;
  /** Puts keys back to their defaults (the organization's starting values first), skipping locked ones. */
  reset: (keys?: (keyof Preferences)[]) => void;
  replace: (next: Partial<Preferences>) => void;
  /** Where Reset goes: Quayside's defaults with the organization's starting values over them. */
  defaults: Preferences;
  managed: ManagedPreferences;
}

const PreferencesContext = createContext<PreferencesContextValue | null>(null);

/** `patch` without the keys `locked` holds. */
function unlocked(patch: Partial<Preferences>, locked: Partial<Preferences>): Partial<Preferences> {
  return Object.fromEntries(Object.entries(patch).filter(([key]) => !(key in locked))) as Partial<Preferences>;
}

export function PreferencesProvider({ children }: { children: ReactNode }) {
  // A first launch has nothing saved yet; it starts from the organization's starting values, once.
  const [fresh] = useState(() => readJson<unknown>(PREFERENCES_KEY, null) === null);
  const [stored, setStored] = useState<Preferences>(load);
  const policy = usePolicy();
  const managed = useMemo(() => (policy ? managedPreferences(policy) : NOT_MANAGED), [policy]);
  const preferences = useMemo(() => ({ ...stored, ...managed.locked }), [stored, managed]);
  const defaults = useMemo(() => ({ ...defaultPreferences, ...managed.recommended }), [managed]);
  const current = useRef({ managed, defaults });
  current.current = { managed, defaults };

  const seeded = useRef(false);
  useEffect(() => {
    if (!fresh || seeded.current || !policy) return;
    seeded.current = true;
    if (Object.keys(managed.recommended).length > 0) setStored((p) => ({ ...p, ...managed.recommended }));
  }, [fresh, policy, managed]);

  useEffect(() => {
    writeJson(PREFERENCES_KEY, stored);
  }, [stored]);
  useEffect(() => {
    inEffect = preferences;
    applyAppearance(preferences);
  }, [preferences]);

  const update = useCallback((patch: Partial<Preferences>) => setStored((p) => ({ ...p, ...unlocked(patch, current.current.managed.locked) })), []);
  const reset = useCallback(
    (keys?: (keyof Preferences)[]) =>
      setStored((p) => {
        const { managed, defaults } = current.current;
        const next = { ...p };
        for (const key of keys ?? (Object.keys(defaults) as (keyof Preferences)[])) {
          if (!(key in managed.locked)) (next as Record<string, unknown>)[key] = defaults[key];
        }
        return next;
      }),
    [],
  );
  const replace = useCallback((next: Partial<Preferences>) => {
    setStored({ ...current.current.defaults, ...sanitizePreferences(next) });
  }, []);

  const value = useMemo(() => ({ preferences, update, reset, replace, defaults, managed }), [preferences, update, reset, replace, defaults, managed]);
  return <PreferencesContext.Provider value={value}>{children}</PreferencesContext.Provider>;
}

export function usePreferences() {
  const context = useContext(PreferencesContext);
  // i18n-ignore: a developer's error
  if (!context) throw new Error("usePreferences must be used inside PreferencesProvider");
  return context;
}

/** One preference in effect, or its default where nothing provides them (a component on its own in a test). */
export function usePreference<K extends keyof Preferences>(key: K): Preferences[K] {
  return useContext(PreferencesContext)?.preferences[key] ?? defaultPreferences[key];
}

/** One preference: its value in effect, whether the organization locks it and where, and a setter that leaves a locked one alone. */
export function useSetting<K extends keyof Preferences>(key: K): { value: Preferences[K]; locked: boolean; source: string | null; set: (value: Preferences[K]) => void } {
  const { preferences, update, managed } = usePreferences();
  return {
    value: preferences[key],
    locked: key in managed.locked,
    source: managed.sources[key] ?? null,
    set: (value) => update({ [key]: value } as Partial<Preferences>),
  };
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
