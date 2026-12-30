import { useEffect, useMemo, useState, type ReactNode } from "react";
import { TableLayout, Virtualizer } from "react-aria-components";

type RowHeights = { rowHeight: number; headingHeight: number };

/** The heights a long table lays out its rows and header at, in pixels: --row and --table-head at the current text size and density. */
function rowHeightsNow(): RowHeights {
  const style = getComputedStyle(document.documentElement);
  const rem = parseFloat(style.fontSize) || 16;
  const px = (name: string, fallback: number) => {
    const value = style.getPropertyValue(name).trim();
    const n = parseFloat(value);
    return Math.round(Number.isFinite(n) ? (value.endsWith("rem") ? n * rem : n) : fallback * rem);
  };
  return { rowHeight: px("--row", 2.5), headingHeight: px("--table-head", 2) };
}

/** `rowHeightsNow`, kept up to date as the text size or density changes. */
function useRowHeights(): RowHeights {
  const [heights, setHeights] = useState(rowHeightsNow);
  useEffect(() => {
    const update = () =>
      setHeights((prev) => {
        const next = rowHeightsNow();
        return prev.rowHeight === next.rowHeight && prev.headingHeight === next.headingHeight ? prev : next;
      });
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["style", "class", "data-scale", "data-density"] });
    return () => observer.disconnect();
  }, []);
  return heights;
}

/**
 * React Aria's virtualizer around a long table: only the rows in view are in the page, and it keeps
 * keyboard navigation, selection, sorting, `aria-rowcount` and `aria-rowindex`. The page around the
 * table scrolls it, so it needs no height of its own. `TableFrame` (list.tsx) puts it in.
 */
export function VirtualRows({ children }: { children: ReactNode }) {
  const { rowHeight, headingHeight } = useRowHeights();
  const layoutOptions = useMemo(() => ({ rowHeight, headingHeight }), [rowHeight, headingHeight]);
  return (
    <Virtualizer layout={TableLayout} layoutOptions={layoutOptions}>
      {children}
    </Virtualizer>
  );
}

/**
 * Notes the content width of a long table's header cells and of the cells in view, for
 * `useColumnLayout` (columns.ts) while the table is in its measuring pass. A cell's column comes
 * from its index.
 */
export function measureGrid(grid: HTMLElement, note: (column: string | undefined, el: Element) => void) {
  const columns = new Map<string, string>();
  for (const th of grid.querySelectorAll<HTMLElement>("[role=columnheader][data-key][aria-colindex]")) {
    if (th.closest(".table") !== grid) continue;
    columns.set(th.getAttribute("aria-colindex")!, th.dataset.key!);
    note(th.dataset.key, th);
  }
  for (const cell of grid.querySelectorAll<HTMLElement>(":is([role=gridcell], [role=rowheader])[aria-colindex]")) {
    if (cell.closest(".table") === grid) note(columns.get(cell.getAttribute("aria-colindex")!), cell);
  }
}
