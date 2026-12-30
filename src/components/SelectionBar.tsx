import { X } from "lucide-react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { useT } from "../lib/i18n";
import { IconButton } from "./ui";

/** Floating bar for bulk actions on the selected rows of a list. */
export function SelectionBar({ count, noun, onClear, children }: { count: number; noun: "container" | "image" | "volume" | "network"; onClear: () => void; children: ReactNode }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const shown = count > 0;

  // Publish the bar's height so toasts can stack above it instead of landing on top of it.
  useLayoutEffect(() => {
    const bar = ref.current;
    if (!shown || !bar) return;
    const root = document.documentElement.style;
    const observer = new ResizeObserver(() => root.setProperty("--selection-clearance", `${bar.offsetHeight}px`));
    observer.observe(bar);
    return () => {
      observer.disconnect();
      root.removeProperty("--selection-clearance");
    };
  }, [shown]);

  if (!shown) return null;
  const actions =
    noun === "container"
      ? t("selectionBar.actions.container", { one: "Actions for {{count}} selected container", other: "Actions for {{count}} selected containers" }, { count })
      : noun === "image"
        ? t("selectionBar.actions.image", { one: "Actions for {{count}} selected image", other: "Actions for {{count}} selected images" }, { count })
        : noun === "network"
          ? t("selectionBar.actions.network", { one: "Actions for {{count}} selected network", other: "Actions for {{count}} selected networks" }, { count })
          : t("selectionBar.actions.volume", { one: "Actions for {{count}} selected volume", other: "Actions for {{count}} selected volumes" }, { count });
  const selected =
    noun === "container"
      ? t("selectionBar.count.container", { one: "{{count}} container selected", other: "{{count}} containers selected" }, { count })
      : noun === "image"
        ? t("selectionBar.count.image", { one: "{{count}} image selected", other: "{{count}} images selected" }, { count })
        : noun === "network"
          ? t("selectionBar.count.network", { one: "{{count}} network selected", other: "{{count}} networks selected" }, { count })
          : t("selectionBar.count.volume", { one: "{{count}} volume selected", other: "{{count}} volumes selected" }, { count });
  return (
    <div ref={ref} className="selection-bar" role="toolbar" aria-label={actions}>
      <span className="selection-count" aria-live="polite">
        {selected}
      </span>
      <span className="selection-actions">{children}</span>
      <IconButton size="sm" icon={X} label={t("selectionBar.clear", "Clear selection")} tooltip={t("selectionBar.clearHint", "Clear selection (Esc)")} onPress={onClear} />
    </div>
  );
}
