import { Maximize2, Minimize2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useSearchParams } from "react-router";
import { pageKind, rememberDetailFocus, savedDetailFocus } from "../lib/detailFocus";
import { useT } from "../lib/i18n";
import { shortcutText } from "../lib/platform";
import { useShortcuts } from "../lib/shortcuts";
import { IconButton } from "./ui";

/**
 * Focus mode for detail pages: the header and data plate fold away so the active tab gets the
 * whole content area below the breadcrumb. Each tab remembers whether it was left in focus mode,
 * for every page of its kind, so a container's Logs can open focused while its Inspect doesn't.
 * `?expand=1` opens the tab it arrives on focused without changing what's remembered.
 */
export function useDetailFocus(defaultTab = "", param = "tab") {
  const [params, setParams] = useSearchParams();
  const { pathname } = useLocation();
  const tab = params.get(param) ?? defaultTab;
  const key = `${pageKind(pathname)}:${tab}`;
  const [remembered, setRemembered] = useState(savedDetailFocus);
  const linked = params.get("expand") === "1";
  const expanded = linked || remembered.includes(key);

  // A link's focus mode belongs to the tab it opened; another tab opens as it was last left.
  const shownTab = useRef(tab);
  useEffect(() => {
    if (shownTab.current === tab) return;
    shownTab.current = tab;
    if (linked) setParams((p) => (p.delete("expand"), p), { replace: true });
  }, [tab, linked, setParams]);

  const toggle = useCallback(() => {
    setRemembered(rememberDetailFocus(key, !expanded));
    if (linked) setParams((p) => (p.delete("expand"), p), { replace: true });
  }, [key, expanded, linked, setParams]);
  useShortcuts({ expand: toggle });

  // Escape leaves focus mode, unless something that owns Escape (a field, the terminal) has focus.
  useEffect(() => {
    if (!expanded) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, .xterm, [role=dialog], [role=menu]")) return;
      toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [expanded, toggle]);

  return { expanded, toggle };
}

export function FocusToggle({ expanded, onToggle }: { expanded: boolean; onToggle: () => void }) {
  const t = useT();
  return (
    <IconButton
      size="sm"
      icon={expanded ? Minimize2 : Maximize2}
      label={expanded ? t("detailFocus.toggle.exit", "Exit Focus Mode") : t("detailFocus.toggle.enter", "Focus on This Panel")}
      tooltip={expanded ? t("detailFocus.toggle.exitTooltip", "Exit focus mode ({{shortcut}} or Esc)", { shortcut: shortcutText("Ctrl+Shift+F") }) : t("detailFocus.toggle.enterTooltip", "Focus on this panel ({{shortcut}})", { shortcut: shortcutText("Ctrl+Shift+F") })}
      aria-keyshortcuts="Control+Shift+F"
      onPress={onToggle}
    />
  );
}

/** Folds its children away in focus mode with a height animation, and removes them from the tab order. */
export function Collapsible({ collapsed, children }: { collapsed: boolean; children: ReactNode }) {
  return (
    <div className="collapsible" data-collapsed={collapsed || undefined} inert={collapsed || undefined}>
      <div className="collapsible-inner">{children}</div>
    </div>
  );
}
