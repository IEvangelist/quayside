import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getVersion } from "@tauri-apps/api/app";
import { ArrowLeft, ArrowRight, BookOpen, Bug, Copy, Minus, Monitor, Moon, Search, Sparkles, Square, Sun, X, type LucideIcon } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useLocation, useNavigate, useNavigationType } from "react-router";
import { flushSync } from "react-dom";
import { Button as AriaButton, Tooltip, TooltipTrigger } from "react-aria-components";
import { openUrl } from "@tauri-apps/plugin-opener";
import { usePreferences, useReducedMotion, type Theme } from "../lib/preferences";
import { useEngine } from "../lib/engine";
import { useAiOn } from "../lib/ai";
import { toggleAsk, useAsk } from "../lib/ask";
import { bindListener } from "../lib/listen";
import { docsUrl } from "../lib/docs";
import { ariaShortcut, isMac, platform, shortcutText } from "../lib/platform";
import { useUi } from "../lib/ui";
import { BrandMark, GitHubMark } from "./art";
import { IconButton, Kbd } from "./ui";

/** The project's home. The repository doesn't exist yet; this is where it will live. */
export const REPO_URL = "https://github.com/IEvangelist/quayside";

/** Opens a new issue with the environment already filled in, so reports arrive with context. */
function ReportBug() {
  const { activeInfo } = useEngine();
  return (
    <IconButton
      label="Report a bug"
      tooltip="Report a bug on GitHub"
      icon={Bug}
      onPress={async () => {
        const version = await getVersion().catch(() => "unknown");
        const engine = activeInfo ? `${activeInfo.displayName}${"version" in activeInfo.state && activeInfo.state.version ? ` ${activeInfo.state.version}` : ""}` : "no engine selected";
        const body = [
          "**What happened?**",
          "",
          "",
          "**What did you expect to happen?**",
          "",
          "",
          "**Steps to reproduce**",
          "1. ",
          "",
          "---",
          `Quayside ${version} · ${engine} · ${navigator.platform || "unknown OS"}`,
        ].join("\n");
        void openUrl(`${REPO_URL}/issues/new?${new URLSearchParams({ body })}`);
      }}
    />
  );
}

/** Opens the docs page for the screen you're on. */
function DocsButton() {
  const { pathname } = useLocation();
  return <IconButton label="Documentation" tooltip="Docs for this page" icon={BookOpen} onPress={() => void openUrl(docsUrl(pathname))} />;
}

const THEMES: Record<Theme, { label: string; icon: LucideIcon; next: Theme }> = {
  system: { label: "System", icon: Monitor, next: "light" },
  light: { label: "Light", icon: Sun, next: "dark" },
  dark: { label: "Dark", icon: Moon, next: "system" },
};

/** Cycles System, Light and Dark; the icon shows the current mode. Cross-fades unless motion is reduced. */
function ThemeToggle() {
  const { preferences, update, managed } = usePreferences();
  const reduced = useReducedMotion();
  const current = THEMES[preferences.theme];
  const next = THEMES[current.next];
  const locked = "theme" in managed.locked;
  const apply = () => {
    flushSync(() => update({ theme: current.next }));
    document.documentElement.dataset.theme = current.next;
  };
  return (
    <IconButton
      label={locked ? `Theme: ${current.label}, set by your organization` : `Theme: ${current.label}. Switch to ${next.label}`}
      tooltip={locked ? `${current.label} theme · set by your organization` : `${current.label} theme · switch to ${next.label}`}
      icon={current.icon}
      isDisabled={locked}
      onPress={() => {
        if (!reduced && document.startViewTransition) document.startViewTransition(apply).ready.catch(() => {});
        else apply();
      }}
    />
  );
}

/** React Router numbers each history entry; 0 is where Quayside started. */
const historyIndex = () => (window.history.state as { idx?: number } | null)?.idx ?? 0;
export const canGoBack = () => historyIndex() > 0;

/**
 * Back and Forward, like a browser's, enabled only when there's somewhere to go. Alt+←/→ and the
 * mouse's side buttons do the same.
 */
function HistoryNav() {
  const navigate = useNavigate();
  const location = useLocation();
  const type = useNavigationType();
  const furthest = useRef(0);
  const { back, forward } = useMemo(() => {
    const idx = historyIndex();
    // A new page drops everything ahead of it, as in a browser.
    furthest.current = type === "PUSH" ? idx : Math.max(furthest.current, idx);
    return { back: idx > 0, forward: idx < furthest.current };
  }, [location.key, type]);

  useEffect(() => {
    const onMouseUp = (e: MouseEvent) => {
      if (e.button !== 3 && e.button !== 4) return;
      e.preventDefault();
      if (e.button === 3) {
        if (canGoBack()) navigate(-1);
      } else navigate(1);
    };
    window.addEventListener("mouseup", onMouseUp);
    return () => window.removeEventListener("mouseup", onMouseUp);
  }, [navigate]);

  return (
    <div className="history-nav" role="group" aria-label="History">
      <IconButton size="sm" icon={ArrowLeft} label="Back" tooltip={`Back (${shortcutText("Alt+←")})`} isDisabled={!back} onPress={() => navigate(-1)} />
      <IconButton size="sm" icon={ArrowRight} label="Forward" tooltip={`Forward (${shortcutText("Alt+→")})`} isDisabled={!forward} onPress={() => navigate(1)} />
    </div>
  );
}

// Segoe Fluent Icons (Windows 11) / Segoe MDL2 Assets (Windows 10) caption glyphs.
const glyphs = { minimize: "\uE921", maximize: "\uE922", restore: "\uE923", close: "\uE8BB" };
const SNAP_HOVER_MS = 450;

/** A caption glyph: Segoe's on Windows, where it matches the system's own; drawn icons on Linux, which lacks the font. */
function CaptionGlyph({ name }: { name: keyof typeof glyphs }) {
  if (platform === "windows") return <span aria-hidden="true">{glyphs[name]}</span>;
  const Icon = { minimize: Minus, maximize: Square, restore: Copy, close: X }[name];
  return <Icon size={name === "close" ? 16 : 14} strokeWidth={1.25} aria-hidden="true" />;
}

/**
 * Minimize, maximize (with the Snap Layouts flyout on hover on Windows) and close. macOS has its
 * own traffic lights over the title bar instead, and Linux the desktop's when 
ative is set.
 */
function CaptionButtons({ native = false }: { native?: boolean }) {
  if (isMac || native) return null;
  return <CaptionButtonRow />;
}

function CaptionButtonRow() {
  const appWindow = useMemo(getCurrentWindow, []);
  const [maximized, setMaximized] = useState(false);
  const snapTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    let disposed = false;
    const sync = () => void appWindow.isMaximized().then((m) => !disposed && setMaximized(m), () => undefined);
    sync();
    const resized = bindListener(appWindow.onResized(sync), "window resize");
    return () => {
      disposed = true;
      resized();
    };
  }, [appWindow]);

  const cancelSnap = () => window.clearTimeout(snapTimer.current);

  return (
    <div className="caption-buttons">
      <AriaButton className="caption-button" aria-label="Minimize" excludeFromTabOrder onPress={() => void appWindow.minimize()}>
        <CaptionGlyph name="minimize" />
      </AriaButton>
      <AriaButton
        className="caption-button"
        aria-label={maximized ? "Restore" : "Maximize"}
        excludeFromTabOrder
        onPress={() => {
          cancelSnap();
          void appWindow.toggleMaximize();
        }}
        onHoverStart={() => {
          cancelSnap();
          if (platform !== "windows") return;
          snapTimer.current = window.setTimeout(() => {
            if (document.hasFocus()) void invoke("window_snap_layouts");
          }, SNAP_HOVER_MS);
        }}
        onHoverEnd={cancelSnap}
      >
        <CaptionGlyph name={maximized ? "restore" : "maximize"} />
      </AriaButton>
      <AriaButton className="caption-button caption-close" aria-label="Close" excludeFromTabOrder onPress={() => void appWindow.close()}>
        <CaptionGlyph name="close" />
      </AriaButton>
    </div>
  );
}

/**
 * Ask Quayside, beside search: opens or closes the dock. While AI is off it leads to the AI page
 * to set it up instead. Only with an engine, since the dock works on the active one.
 */
function AskButton() {
  const { active } = useEngine();
  const aiOn = useAiOn();
  const { open } = useAsk();
  const navigate = useNavigate();
  if (!active) return null;
  const label = aiOn ? "Ask Quayside" : "Set up AI to ask Quayside";
  return (
    <TooltipTrigger delay={500}>
      <AriaButton
        className="btn btn-icon btn-quiet titlebar-ask"
        aria-label={label}
        aria-expanded={aiOn ? open : undefined}
        aria-keyshortcuts={ariaShortcut("Control+J")}
        onPress={() => (aiOn ? toggleAsk() : navigate("/ai"))}
      >
        <Sparkles size={16} aria-hidden="true" />
      </AriaButton>
      <Tooltip className="tooltip" offset={6}>
        {aiOn ? `Ask Quayside (${shortcutText("Ctrl+J")})` : label}
      </Tooltip>
    </TooltipTrigger>
  );
}

/** Just enough window to move, minimize and close Quayside when the rest of it can't render. */
export function BareTitleBar() {
  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <BrandMark size={18} />
        <span className="titlebar-name" data-tauri-drag-region>
          Quayside
        </span>
      </div>
      <div className="titlebar-center" data-tauri-drag-region />
      <div className="titlebar-end">
        <CaptionButtons />
      </div>
    </header>
  );
}

/**
 * A custom title bar that keeps native behavior: drag to move, double-click to maximize,
 * dimmed when inactive, and the Snap Layouts flyout when hovering maximize.
 */
export function TitleBar() {
  const appWindow = useMemo(getCurrentWindow, []);
  const { setPaletteOpen } = useUi();
  const [focused, setFocused] = useState(true);
  const { preferences } = usePreferences();
  const native = platform === "linux" && preferences.nativeTitleBar;

  useEffect(() => bindListener(appWindow.onFocusChanged(({ payload }) => setFocused(payload)), "window focus"), [appWindow]);
  useEffect(() => {
    if (platform === "linux") void appWindow.setDecorations(native).catch(() => undefined);
  }, [appWindow, native]);

  return (
    <header className="titlebar" data-tauri-drag-region data-inactive={!focused || undefined}>
      <div className="titlebar-brand" data-tauri-drag-region>
        <BrandMark size={18} />
        <span className="titlebar-name" data-tauri-drag-region>
          Quayside
        </span>
        <HistoryNav />
      </div>
      <div className="titlebar-center" data-tauri-drag-region>
        <AriaButton className="titlebar-search" onPress={() => setPaletteOpen(true)} aria-keyshortcuts={ariaShortcut("Control+K")}>
          <Search size={14} aria-hidden="true" />
          <span className="titlebar-search-text">Search or run a command…</span>
          <span className="titlebar-search-kbd" aria-hidden="true">
            <Kbd keys={["Ctrl", "K"]} />
          </span>
        </AriaButton>
        <AskButton />
      </div>
      <div className="titlebar-end">
        <div className="titlebar-tools">
          <ReportBug />
          <DocsButton />
          <TooltipTrigger delay={500}>
            <AriaButton className="btn btn-icon btn-quiet" aria-label="Quayside on GitHub" onPress={() => void openUrl(REPO_URL)}>
              <GitHubMark size={16} />
            </AriaButton>
            <Tooltip className="tooltip" offset={6}>
              Quayside on GitHub
            </Tooltip>
          </TooltipTrigger>
          <ThemeToggle />
        </div>
        <CaptionButtons native={native} />
      </div>
    </header>
  );
}
