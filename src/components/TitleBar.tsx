import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getVersion } from "@tauri-apps/api/app";
import { Bug, Monitor, Moon, Search, Sun, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Button as AriaButton, Tooltip, TooltipTrigger } from "react-aria-components";
import { openUrl } from "@tauri-apps/plugin-opener";
import { usePreferences, useReducedMotion, type Theme } from "../lib/preferences";
import { useEngine } from "../lib/engine";
import { useUi } from "../lib/ui";
import { BrandMark, GitHubMark } from "./art";
import { IconButton, Kbd } from "./ui";

/** The project's home. The repository doesn't exist yet; this is where it will live. */
export const REPO_URL = "https://github.com/IEvangelist/berth";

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
          `Berth ${version} · ${engine} · ${navigator.platform || "unknown OS"}`,
        ].join("\n");
        void openUrl(`${REPO_URL}/issues/new?${new URLSearchParams({ body })}`);
      }}
    />
  );
}

const THEMES: Record<Theme, { label: string; icon: LucideIcon; next: Theme }> = {
  system: { label: "System", icon: Monitor, next: "light" },
  light: { label: "Light", icon: Sun, next: "dark" },
  dark: { label: "Dark", icon: Moon, next: "system" },
};

/** Cycles System, Light and Dark; the icon shows the current mode. Cross-fades unless motion is reduced. */
function ThemeToggle() {
  const { preferences, update } = usePreferences();
  const reduced = useReducedMotion();
  const current = THEMES[preferences.theme];
  const next = THEMES[current.next];
  const apply = () => {
    flushSync(() => update({ theme: current.next }));
    document.documentElement.dataset.theme = current.next;
  };
  return (
    <IconButton
      label={`Theme: ${current.label}. Switch to ${next.label}`}
      tooltip={`${current.label} theme · switch to ${next.label}`}
      icon={current.icon}
      onPress={() => {
        if (!reduced && document.startViewTransition) document.startViewTransition(apply);
        else apply();
      }}
    />
  );
}

// Segoe Fluent Icons (Windows 11) / Segoe MDL2 Assets (Windows 10) caption glyphs.
const glyphs = { minimize: "\uE921", maximize: "\uE922", restore: "\uE923", close: "\uE8BB" };
const SNAP_HOVER_MS = 450;

/**
 * A custom title bar that keeps native behavior: drag to move, double-click to maximize,
 * dimmed when inactive, and the Snap Layouts flyout when hovering maximize.
 */
export function TitleBar() {
  const appWindow = getCurrentWindow();
  const { setPaletteOpen } = useUi();
  const [maximized, setMaximized] = useState(false);
  const [focused, setFocused] = useState(true);
  const snapTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    let disposed = false;
    const sync = () => void appWindow.isMaximized().then((m) => !disposed && setMaximized(m));
    sync();
    const resized = appWindow.onResized(sync);
    const focus = appWindow.onFocusChanged(({ payload }) => setFocused(payload));
    return () => {
      disposed = true;
      void resized.then((off) => off());
      void focus.then((off) => off());
    };
  }, [appWindow]);

  const cancelSnap = () => window.clearTimeout(snapTimer.current);

  return (
    <header className="titlebar" data-tauri-drag-region data-inactive={!focused || undefined}>
      <div className="titlebar-brand" data-tauri-drag-region>
        <BrandMark size={18} />
        <span className="titlebar-name" data-tauri-drag-region>
          Berth
        </span>
      </div>
      <div className="titlebar-center" data-tauri-drag-region>
        <AriaButton className="titlebar-search" onPress={() => setPaletteOpen(true)} aria-label="Search or run a command (Ctrl+K)">
          <Search size={14} aria-hidden="true" />
          <span className="titlebar-search-text">Search or run a command…</span>
          <span className="titlebar-search-kbd" aria-hidden="true">
            <Kbd keys={["Ctrl", "K"]} />
          </span>
        </AriaButton>
      </div>
      <div className="titlebar-end">
        <div className="titlebar-tools">
          <ReportBug />
          <TooltipTrigger delay={500}>
            <AriaButton className="btn btn-icon btn-quiet" aria-label="Berth on GitHub" onPress={() => void openUrl(REPO_URL)}>
              <GitHubMark size={16} />
            </AriaButton>
            <Tooltip className="tooltip" offset={6}>
              Berth on GitHub
            </Tooltip>
          </TooltipTrigger>
          <ThemeToggle />
        </div>
        <div className="caption-buttons">
          <AriaButton className="caption-button" aria-label="Minimize" excludeFromTabOrder onPress={() => void appWindow.minimize()}>
            <span aria-hidden="true">{glyphs.minimize}</span>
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
              snapTimer.current = window.setTimeout(() => {
                if (document.hasFocus()) void invoke("window_snap_layouts");
              }, SNAP_HOVER_MS);
            }}
            onHoverEnd={cancelSnap}
          >
            <span aria-hidden="true">{maximized ? glyphs.restore : glyphs.maximize}</span>
          </AriaButton>
          <AriaButton className="caption-button caption-close" aria-label="Close" excludeFromTabOrder onPress={() => void appWindow.close()}>
            <span aria-hidden="true">{glyphs.close}</span>
          </AriaButton>
        </div>
      </div>
    </header>
  );
}
