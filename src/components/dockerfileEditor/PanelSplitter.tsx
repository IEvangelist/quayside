import { useRef, type KeyboardEvent, type PointerEvent } from "react";
import { useT } from "../../lib/i18n";

/** How far an arrow key moves the bar; Page Up and Page Down move four times as far. */
const STEP = 24;

/**
 * The bar between the editor and its panel, after WAI-ARIA's window splitter: drag it, or focus it and
 * use the arrow keys, Page Up and Page Down, Home (tallest) and End (shortest). Enter folds the panel
 * to its tabs. Screen readers hear the panel's share of the room.
 */
export function PanelSplitter({
  height,
  min,
  max,
  total,
  panelId,
  onResize,
  onCommit,
  onToggle,
}: {
  /** The panel's height now. */
  height: number;
  min: number;
  max: number;
  /** The room the editor and the panel share. */
  total: number;
  panelId: string;
  onResize: (height: number) => void;
  /** A drag or a key press ended: keep where the bar is. */
  onCommit: () => void;
  onToggle: () => void;
}) {
  const t = useT();
  const drag = useRef<{ y: number; height: number } | null>(null);
  const share = (h: number) => (total > 0 ? Math.round((Math.min(h, total) / total) * 100) : 0);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const by: Record<string, number> = { ArrowUp: STEP, ArrowDown: -STEP, PageUp: STEP * 4, PageDown: -STEP * 4 };
    if (e.key in by) onResize(height + by[e.key]);
    else if (e.key === "Home") onResize(max);
    else if (e.key === "End") onResize(min);
    else if (e.key === "Enter") {
      e.preventDefault();
      onToggle();
      return;
    } else return;
    e.preventDefault();
    onCommit();
  };
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { y: e.clientY, height };
    e.preventDefault();
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (drag.current) onResize(drag.current.height + (drag.current.y - e.clientY));
  };
  const onPointerEnd = () => {
    if (!drag.current) return;
    drag.current = null;
    onCommit();
  };

  return (
    <div
      className="df-splitter"
      role="separator"
      tabIndex={0}
      aria-orientation="horizontal"
      aria-controls={panelId}
      aria-label={t("dockerfileEditor.splitter.label", "Panel height")}
      aria-valuenow={share(height)}
      aria-valuemin={share(min)}
      aria-valuemax={share(max)}
      aria-valuetext={t("dockerfileEditor.splitter.value", "The panel takes {{percent}}% of the height", { percent: share(height) })}
      onKeyDown={onKeyDown}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onLostPointerCapture={onPointerEnd}
    />
  );
}
