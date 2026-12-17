import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { SignInDialog } from "../components/Registries";
import { BuildDialog } from "../components/BuildDialog";
import { PullDialog } from "../components/PullDialog";
import { SIGN_IN_EVENT } from "./registry";
import { ConfirmDialog, type ConfirmOptions } from "../components/ui";
import { useActivity } from "./activity";
import { useEngine } from "./engine";
import type { BuildSpec } from "./api";
import { usePreferences } from "./preferences";
import { ShortcutsSheet } from "../components/ShortcutsSheet";

interface UiContextValue {
  openPull: (prefill?: string) => void;
  paletteOpen: boolean;
  setPaletteOpen: (open: boolean) => void;
  activityOpen: boolean;
  setActivityOpen: (open: boolean) => void;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  /** True when the sidebar shows icons only. */
  sidebarRail: boolean;
  toggleSidebar: () => void;
  openSignIn: (server?: string) => void;
  /** Opens the build dialog, optionally filled in from an earlier build; `onStarted` gets the new build's id. */
  openBuild: (initial?: BuildSpec, onStarted?: (id: string) => void) => void;
  shortcutsOpen: boolean;
  setShortcutsOpen: (open: boolean) => void;
}

const UiContext = createContext<UiContextValue | null>(null);

const referencePattern = /^[a-z0-9][a-z0-9._\-/:@]*$/i;

export function validateReference(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter an image reference.";
  if (/\s/.test(v)) return "Image references can't contain spaces.";
  if (!referencePattern.test(v)) return "Use letters, numbers, and . _ - / : @ only, starting with a letter or number.";
  if (/[/:@]$/.test(v) || v.includes("//")) return "Finish the image name.";
  return null;
}

const NARROW = "(max-width: 860px)";

/**
 * The sidebar collapses to a rail on request, and on its own in narrow windows. In a narrow window,
 * expanding is temporary so the saved preference still describes wide windows.
 */
function useSidebarState() {
  const { preferences, update } = usePreferences();
  const [narrow, setNarrow] = useState(() => matchMedia(NARROW).matches);
  const [narrowExpanded, setNarrowExpanded] = useState(false);
  useEffect(() => {
    const query = matchMedia(NARROW);
    const onChange = () => {
      setNarrow(query.matches);
      setNarrowExpanded(false);
    };
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);
  const sidebarRail = narrow ? !narrowExpanded : preferences.sidebarCollapsed;
  const toggleSidebar = useCallback(() => {
    if (narrow) setNarrowExpanded((v) => !v);
    else update({ sidebarCollapsed: !preferences.sidebarCollapsed });
  }, [narrow, preferences.sidebarCollapsed, update]);
  useEffect(() => {
    document.documentElement.dataset.sidebar = sidebarRail ? "rail" : "full";
  }, [sidebarRail]);
  return { sidebarRail, toggleSidebar };
}

export function UiProvider({ children }: { children: ReactNode }) {
  const { active } = useEngine();
  const { sidebarRail, toggleSidebar } = useSidebarState();
  const { pull } = useActivity();
  const [pullOpen, setPullOpen] = useState(false);
  const [reference, setReference] = useState("");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [activityOpen, setActivityOpen] = useState(false);
  const [confirmState, setConfirmState] = useState<ConfirmOptions | null>(null);
  const [signIn, setSignIn] = useState<string | null>(null);
  const [buildOpen, setBuildOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [buildInitial, setBuildInitial] = useState<{ spec?: BuildSpec; onStarted?: (id: string) => void }>({});
  const openBuild = useCallback((spec?: BuildSpec, onStarted?: (id: string) => void) => {
    setBuildInitial({ spec, onStarted });
    setBuildOpen(true);
  }, []);
  const openSignIn = useCallback((server = "") => setSignIn(server), []);

  // Toasts step aside while the Activity panel occupies their corner.
  useEffect(() => {
    document.documentElement.dataset.activity = activityOpen ? "open" : "closed";
  }, [activityOpen]);

  useEffect(() => {
    const onRequest = (e: Event) => setSignIn((e as CustomEvent<string>).detail ?? "");
    window.addEventListener(SIGN_IN_EVENT, onRequest);
    return () => window.removeEventListener(SIGN_IN_EVENT, onRequest);
  }, []);
  const resolver = useRef<((value: boolean) => void) | null>(null);
  const lastConfirm = useRef<ConfirmOptions | null>(null);

  const openPull = useCallback((prefill = "") => {
    setReference(prefill);
    setPullOpen(true);
  }, []);

  const confirm = useCallback((options: ConfirmOptions) => {
    resolver.current?.(false);
    lastConfirm.current = options;
    setConfirmState(options);
    return new Promise<boolean>((resolve) => {
      resolver.current = resolve;
    });
  }, []);

  const value = useMemo(
    () => ({ openPull, paletteOpen, setPaletteOpen, activityOpen, setActivityOpen, confirm, sidebarRail, toggleSidebar, openSignIn, openBuild, shortcutsOpen, setShortcutsOpen }),
    [openPull, paletteOpen, activityOpen, confirm, sidebarRail, toggleSidebar, openSignIn, openBuild, shortcutsOpen],
  );

  return (
    <UiContext.Provider value={value}>
      {children}
      {active && (
        <PullDialog
          isOpen={pullOpen}
          initial={reference}
          onClose={() => setPullOpen(false)}
          onPull={(r) => {
            pull(active.kind, r);
            setActivityOpen(true);
          }}
        />
      )}
      {active && <BuildDialog isOpen={buildOpen} initial={buildInitial.spec} onStarted={buildInitial.onStarted} onClose={() => setBuildOpen(false)} />}
      <ShortcutsSheet isOpen={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      {active && <SignInDialog isOpen={signIn !== null} initialServer={signIn ?? ""} onClose={() => setSignIn(null)} />}
      <ConfirmDialog
        isOpen={confirmState !== null}
        options={confirmState ?? lastConfirm.current}
        onOpenChange={(open) => {
          if (!open) {
            resolver.current?.(false);
            resolver.current = null;
            setConfirmState(null);
          }
        }}
        onConfirm={() => {
          resolver.current?.(true);
          resolver.current = null;
        }}
      />
    </UiContext.Provider>
  );
}

export function useUi() {
  const context = useContext(UiContext);
  if (!context) throw new Error("useUi must be used inside UiProvider");
  return context;
}
