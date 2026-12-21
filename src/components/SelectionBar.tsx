import { X } from "lucide-react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { pluralize } from "../lib/format";
import { IconButton } from "./ui";

/** Floating bar for bulk actions on the selected rows of a list. */
export function SelectionBar({ count, noun, onClear, children }: { count: number; noun: string; onClear: () => void; children: ReactNode }) {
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
  return (
    <div ref={ref} className="selection-bar" role="toolbar" aria-label={`Actions for ${pluralize(count, `selected ${noun}`)}`}>
      <span className="selection-count" aria-live="polite">
        {pluralize(count, noun)} selected
      </span>
      <span className="selection-actions">{children}</span>
      <IconButton size="sm" icon={X} label="Clear selection" tooltip="Clear selection (Esc)" onPress={onClear} />
    </div>
  );
}
