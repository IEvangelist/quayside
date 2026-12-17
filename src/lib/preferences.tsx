import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";

export type Theme = "system" | "light" | "dark";
export type Density = "comfortable" | "compact";
export type Motion = "system" | "reduced";
export type Accent = "orange" | "blue" | "maroon" | "green" | "teal" | "graphite";

export interface Preferences {
  theme: Theme;
  accent: Accent;
  density: Density;
  motion: Motion;
  desktopNotifications: boolean;
  notifyOnSuccess: boolean;
  notifyOnFailure: boolean;
  notifyOnDisconnect: boolean;
  logTimestamps: boolean;
  logWrap: boolean;
  sidebarCollapsed: boolean;
  /** Closing the window keeps Berth running in the notification area. */
  closeToTray: boolean;
  /** Container logs keep this many of the newest lines; older ones are trimmed as new ones arrive. */
  logMaxLines: number;
  /** Days of Berth's own call logs to keep on disk. */
  diagnosticsDays: number;
  /** Total size Berth's own call logs may use on disk, in MB. */
  diagnosticsMaxMb: number;
}

export const LOG_LINE_PRESETS = [10_000, 50_000, 100_000, 250_000] as const;
export const LOG_LINE_LIMITS = { min: 1_000, max: 1_000_000 };

export const defaultPreferences: Preferences = {
  theme: "system",
  accent: "orange",
  density: "comfortable",
  motion: "system",
  desktopNotifications: true,
  notifyOnSuccess: true,
  notifyOnFailure: true,
  notifyOnDisconnect: true,
  logTimestamps: false,
  logWrap: true,
  sidebarCollapsed: false,
  closeToTray: true,
  logMaxLines: 50_000,
  diagnosticsDays: 7,
  diagnosticsMaxMb: 100,
};

export const accents: { id: Accent; label: string }[] = [
  { id: "orange", label: "Container Orange" },
  { id: "blue", label: "Ocean Blue" },
  { id: "maroon", label: "Maroon" },
  { id: "green", label: "Evergreen" },
  { id: "teal", label: "Harbor Teal" },
  { id: "graphite", label: "Graphite" },
];

const STORAGE_KEY = "berth.preferences.v1";

function load(): Preferences {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw ? { ...defaultPreferences, ...(JSON.parse(raw) as Partial<Preferences>) } : defaultPreferences;
  } catch {
    return defaultPreferences;
  }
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
    localStorage.setItem(STORAGE_KEY, JSON.stringify(preferences));
    const root = document.documentElement;
    root.dataset.theme = preferences.theme;
    root.dataset.accent = preferences.accent;
    root.dataset.density = preferences.density;
    root.dataset.motion = preferences.motion;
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
    const known = Object.fromEntries(Object.entries(next).filter(([k]) => k in defaultPreferences));
    setPreferences({ ...defaultPreferences, ...known });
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
