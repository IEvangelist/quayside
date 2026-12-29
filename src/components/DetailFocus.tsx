import { Maximize2, Minimize2 } from "lucide-react";
import { useCallback, useEffect, type ReactNode } from "react";
import { useSearchParams } from "react-router";
import { useT } from "../lib/i18n";
import { shortcutText } from "../lib/platform";
import { useShortcuts } from "../lib/shortcuts";
import { IconButton } from "./ui";

/**
 * Focus mode for detail pages: the header and data plate fold away so the active tab gets the
 * whole content area below the breadcrumb. Kept in the URL so it survives tab switches.
 */
export function useDetailFocus() {
  const [params, setParams] = useSearchParams();
  const expanded = params.get("expand") === "1";
  const toggle = useCallback(
    () =>
      setParams(
        (p) => {
          if (p.get("expand") === "1") p.delete("expand");
          else p.set("expand", "1");
          return p;
        },
        { replace: true },
      ),
    [setParams],
  );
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
