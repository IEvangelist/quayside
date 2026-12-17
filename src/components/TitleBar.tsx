import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Search } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import { useUi } from "../lib/ui";
import { BrandMark } from "./art";
import { Kbd } from "./ui";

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
    </header>
  );
}
