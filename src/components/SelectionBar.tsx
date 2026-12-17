import { X } from "lucide-react";
import type { ReactNode } from "react";
import { pluralize } from "../lib/format";
import { IconButton } from "./ui";

/** Floating bar for bulk actions on the selected rows of a list. */
export function SelectionBar({ count, noun, onClear, children }: { count: number; noun: string; onClear: () => void; children: ReactNode }) {
  if (count === 0) return null;
  return (
    <div className="selection-bar" role="toolbar" aria-label={`Actions for ${pluralize(count, `selected ${noun}`)}`}>
      <span className="selection-count" aria-live="polite">
        {pluralize(count, noun)} selected
      </span>
      <span className="selection-actions">{children}</span>
      <IconButton size="sm" icon={X} label="Clear selection" tooltip="Clear selection (Esc)" onPress={onClear} />
    </div>
  );
}
