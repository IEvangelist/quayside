import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { SIGN_IN_EVENT } from "./registry";
import { RUN_EVENT } from "./runRequest";
import { ConfirmDialog, type ConfirmOptions } from "../components/ui";
import { useActivity } from "./activity";
import { useEngine } from "./engine";
import { t } from "./i18n";
import { whenIdle } from "./idle";
import type { BuildSpec } from "./api";
import { usePreferences } from "./preferences";

/** Actions and settings that rarely change, so reading them doesn't re-render on every dialog toggle. */
interface UiContextValue {
  openPull: (prefill?: string) => void;
  /** Opens the Run dialog for `image`, or, without one, the picker that finds an image here or in a registry first. */
  openRun: (image?: string) => void;
  setPaletteOpen: (open: boolean) => void;
  setActivityOpen: (open: boolean) => void;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  toggleSidebar: () => void;
  openSignIn: (server?: string) => void;
  /** Opens the build dialog, optionally filled in from an earlier build; `onStarted` gets the new build's id. */
  openBuild: (initial?: BuildSpec, onStarted?: (id: string) => void) => void;
  setShortcutsOpen: (open: boolean) => void;
}

/** Which overlays are open; kept apart because these flip often and few components show them. */
interface UiFlags {
  /** True when the sidebar shows icons only. */
  sidebarRail: boolean;
  paletteOpen: boolean;
  activityOpen: boolean;
  shortcutsOpen: boolean;
}

// Pull, Build, Sign In and the shortcuts sheet load after startup, keeping first paint small, and are mounted long before anyone opens them.
type Dialogs = {
  Pull: typeof import("../components/PullDialog").PullDialog;
  Build: typeof import("../components/BuildDialog").BuildDialog;
  SignIn: typeof import("../components/Registries").SignInDialog;
  Shortcuts: typeof import("../components/ShortcutsSheet").ShortcutsSheet;
};
let dialogs: Promise<Dialogs> | null = null;
function loadDialogs() {
  dialogs ??= Promise.all([
    import("../components/PullDialog"),
    import("../components/BuildDialog"),
    import("../components/Registries"),
    import("../components/ShortcutsSheet"),
  ]).then(([p, b, r, s]) => ({
    Pull: p.PullDialog,
    Build: b.BuildDialog,
    SignIn: r.SignInDialog,
    Shortcuts: s.ShortcutsSheet,
  }));
  return dialogs;
}

// The Run dialog loads on its own, being the largest of them, so the others never wait for it.
type Run = typeof import("../components/RunDialog").RunDialog;
let runDialog: Promise<Run> | null = null;
function loadRunDialog() {
  runDialog ??= import("../components/RunDialog").then((m) => m.RunDialog);
  return runDialog;
}

const UiContext = createContext<UiContextValue | null>(null);
const UiFlagsContext = createContext<UiFlags | null>(null);

const referencePattern = /^[a-z0-9][a-z0-9._\-/:@]*$/i;

export function validateReference(value: string): string | null {
  const v = value.trim();
  if (!v) return t("ui.reference.empty", "Enter an image reference.");
  if (/\s/.test(v)) return t("ui.reference.spaces", "Image references can't contain spaces.");
  if (!referencePattern.test(v)) return t("ui.reference.characters", "Use letters, numbers, and {{characters}} only, starting with a letter or number.", { characters: ". _ - / : @" });
  if (/[/:@]$/.test(v) || v.includes("//")) return t("ui.reference.unfinished", "Finish the image name.");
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
  const latest = useRef({ narrow, collapsed: preferences.sidebarCollapsed, update });
  latest.current = { narrow, collapsed: preferences.sidebarCollapsed, update };
  // Stable, so components that only toggle the sidebar don't re-render when it changes.
  const toggleSidebar = useCallback(() => {
    const { narrow, collapsed, update } = latest.current;
    if (narrow) setNarrowExpanded((v) => !v);
    else update({ sidebarCollapsed: !collapsed });
  }, []);
  useEffect(() => {
    document.documentElement.dataset.sidebar = sidebarRail ? "rail" : "full";
  }, [sidebarRail]);
  return { sidebarRail, toggleSidebar };
}

export function UiProvider({ children }: { children: ReactNode }) {
  const { active, activeInfo } = useEngine();
  const { sidebarRail, toggleSidebar } = useSidebarState();
  const { pull } = useActivity();
  const [pullOpen, setPullOpen] = useState(false);
  const [reference, setReference] = useState("");
  // The Pull dialog either pulls, or, opened by Run…, picks the image to run.
  const [pullIntent, setPullIntent] = useState<"pull" | "run">("pull");
  // The image the Run dialog runs, and the pull Pull and Run started for it.
  const [running, setRunning] = useState<{ image: string; pulling: Promise<boolean> | null } | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [activityOpen, setActivityOpen] = useState(false);
  const [confirmState, setConfirmState] = useState<ConfirmOptions | null>(null);
  const [signIn, setSignIn] = useState<string | null>(null);
  const [buildOpen, setBuildOpen] = useState(false);
  const [Dialogs, setDialogs] = useState<Dialogs | null>(null);
  const showDialogs = useCallback(() => void loadDialogs().then(setDialogs), []);
  const [RunDialog, setRunDialog] = useState<Run | null>(null);
  const showRun = useCallback(() => void loadRunDialog().then((dialog) => setRunDialog(() => dialog)), []);
  const [shortcutsOpen, setShortcutsFlag] = useState(false);
  const setShortcutsOpen = useCallback(
    (open: boolean) => {
      setShortcutsFlag(open);
      if (open) showDialogs();
    },
    [showDialogs],
  );
  const [buildInitial, setBuildInitial] = useState<{ spec?: BuildSpec; onStarted?: (id: string) => void }>({});
  const openBuild = useCallback((spec?: BuildSpec, onStarted?: (id: string) => void) => {
    setBuildInitial({ spec, onStarted });
    setBuildOpen(true);
    showDialogs();
  }, [showDialogs]);
  const openSignIn = useCallback(
    (server = "") => {
      setSignIn(server);
      showDialogs();
    },
    [showDialogs],
  );

  useEffect(() => whenIdle(showDialogs, 3000), [showDialogs]);
  useEffect(() => whenIdle(showRun, 6000), [showRun]);

  // Toasts step aside while the Activity panel occupies their corner.
  useEffect(() => {
    document.documentElement.dataset.activity = activityOpen ? "open" : "closed";
  }, [activityOpen]);

  useEffect(() => {
    const onRequest = (e: Event) => openSignIn((e as CustomEvent<string>).detail ?? "");
    window.addEventListener(SIGN_IN_EVENT, onRequest);
    return () => window.removeEventListener(SIGN_IN_EVENT, onRequest);
  }, [openSignIn]);
  const resolver = useRef<((value: boolean) => void) | null>(null);
  const lastConfirm = useRef<ConfirmOptions | null>(null);

  const openPull = useCallback((prefill = "") => {
    setReference(prefill);
    setPullIntent("pull");
    setPullOpen(true);
    showDialogs();
  }, [showDialogs]);

  const openRun = useCallback(
    (image = "") => {
      if (image) setRunning({ image, pulling: null });
      else {
        setReference("");
        setPullIntent("run");
        setPullOpen(true);
        showDialogs();
      }
      // Asked for now, so it's there by the time an image is chosen.
      showRun();
    },
    [showDialogs, showRun],
  );

  useEffect(() => {
    const onRequest = (e: Event) => openRun((e as CustomEvent<string>).detail ?? "");
    window.addEventListener(RUN_EVENT, onRequest);
    return () => window.removeEventListener(RUN_EVENT, onRequest);
  }, [openRun]);

  const confirm = useCallback((options: ConfirmOptions) => {
    resolver.current?.(false);
    lastConfirm.current = options;
    setConfirmState(options);
    return new Promise<boolean>((resolve) => {
      resolver.current = resolve;
    });
  }, []);

  const value = useMemo(
    () => ({ openPull, openRun, setPaletteOpen, setActivityOpen, confirm, toggleSidebar, openSignIn, openBuild, setShortcutsOpen }),
    [openPull, openRun, confirm, toggleSidebar, openSignIn, openBuild, setShortcutsOpen],
  );
  const flags = useMemo(() => ({ sidebarRail, paletteOpen, activityOpen, shortcutsOpen }), [sidebarRail, paletteOpen, activityOpen, shortcutsOpen]);

  return (
    <UiContext.Provider value={value}>
      <UiFlagsContext.Provider value={flags}>{children}</UiFlagsContext.Provider>
      {active && Dialogs && (
        <Dialogs.Pull
          isOpen={pullOpen}
          initial={reference}
          intent={pullIntent}
          engine={{ kind: active.kind, name: activeInfo?.displayName ?? "" }}
          onClose={() => setPullOpen(false)}
          onPull={(r) => {
            void pull(active.kind, r);
            setActivityOpen(true);
          }}
          onRun={(r, pullFirst) => {
            setRunning({ image: r, pulling: pullFirst ? pull(active.kind, r) : null });
            showRun();
          }}
        />
      )}
      {active && RunDialog && <RunDialog image={running?.image ?? null} pulling={running?.pulling ?? null} onClose={() => setRunning(null)} />}
      {active && Dialogs && <Dialogs.Build isOpen={buildOpen} initial={buildInitial.spec} onStarted={buildInitial.onStarted} onClose={() => setBuildOpen(false)} />}
      {Dialogs && <Dialogs.Shortcuts isOpen={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />}
      {active && Dialogs && <Dialogs.SignIn isOpen={signIn !== null} initialServer={signIn ?? ""} onClose={() => setSignIn(null)} />}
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
  if (!context) throw new Error("useUi must be used inside UiProvider"); // i18n-ignore: a developer's error
  return context;
}

export function useUiFlags() {
  const context = useContext(UiFlagsContext);
  if (!context) throw new Error("useUiFlags must be used inside UiProvider"); // i18n-ignore: a developer's error
  return context;
}
