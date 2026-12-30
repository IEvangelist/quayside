import { ArrowDown, ArrowUp, ArrowUpDown, Check, ChevronsLeftRight, ChevronsRightLeft, Minus, Scan } from "lucide-react";
import { forwardRef, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Checkbox,
  Column,
  ColumnResizer,
  ResizableTableContainer,
  TableStateContext,
  type ColumnProps,
  type Key,
  type ResizableTableContainerProps,
  type Selection,
  type SortDescriptor,
} from "react-aria-components";
import { useSearchParams } from "react-router";
import { useMenuScope } from "./contextMenu";
import { useT } from "./i18n";
import { useParamWriter } from "./searchParams";
import { virtualTable } from "./virtualTableLoader";

/** Filter, sort and search state kept in the URL so it survives navigation and can be deep-linked. */
export function useListState<S extends string>(defaults: { sort: S; direction?: "ascending" | "descending"; filter?: string }) {
  const [params] = useSearchParams();
  // A sort or filter chosen right after a keystroke builds on that keystroke's write.
  const write = useParamWriter();
  const urlQuery = params.get("q") ?? "";
  // The search text lives here and goes to the URL on every keystroke. Navigations land after the
  // keystroke that caused them, so a field read straight from the URL would show an older value
  // in between and lose the keys typed meanwhile. The URL wins only when it changes on its own
  // (back and forward, a deep link), not when it catches up with what was typed.
  const [query, setLocalQuery] = useState(urlQuery);
  // What this list wrote to the URL and when; a write that never lands expires after 2 s.
  const sent = useRef<{ q: string; at: number }[]>([]);
  useEffect(() => {
    const now = Date.now();
    const pending = sent.current.filter((s) => now - s.at < 2000);
    const at = pending.findIndex((s) => s.q === urlQuery);
    if (at >= 0) sent.current = pending.slice(at + 1);
    else {
      sent.current = [];
      setLocalQuery(urlQuery);
    }
  }, [urlQuery]);
  const filter = params.get("show") ?? defaults.filter ?? "all";
  const column = (params.get("sort") as S) ?? defaults.sort;
  const direction = (params.get("dir") as "ascending" | "descending") ?? defaults.direction ?? "ascending";
  // The same object until the sort changes: lists sorted by it in a useMemo would otherwise sort
  // again on every render, and React Aria would build every row again for the new objects.
  const sort: SortDescriptor = useMemo(() => ({ column, direction }), [column, direction]);

  const update = useCallback(
    (patch: Record<string, string | null>) =>
      write((next) => {
        for (const [k, v] of Object.entries(patch)) {
          if (v == null || v === "") next.delete(k);
          else next.set(k, v);
        }
      }),
    [write],
  );
  const setQuery = (q: string) => {
    sent.current.push({ q, at: Date.now() });
    setLocalQuery(q);
    update({ q });
  };

  return {
    query,
    setQuery,
    filter,
    setFilter: (f: string) => update({ show: f === (defaults.filter ?? "all") ? null : f }),
    sort,
    setSort: (s: SortDescriptor) => update({ sort: String(s.column), dir: s.direction }),
    clear: () => {
      sent.current.push({ q: "", at: Date.now() });
      setLocalQuery("");
      update({ q: null, show: null });
    },
  };
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export function sortBy<T>(items: T[], sort: SortDescriptor, accessors: Record<string, (item: T) => string | number | null | undefined>): T[] {
  const get = accessors[String(sort.column)];
  if (!get) return items;
  const factor = sort.direction === "descending" ? -1 : 1;
  return [...items].sort((a, b) => {
    const x = get(a);
    const y = get(b);
    if (x == null && y == null) return 0;
    if (x == null) return 1;
    if (y == null) return -1;
    const result = typeof x === "number" && typeof y === "number" ? x - y : collator.compare(String(x), String(y));
    return result * factor;
  });
}

export function matches(query: string, ...fields: (string | null | undefined)[]): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return fields.some((f) => f?.toLowerCase().includes(q));
}

/** What a resizable column's header menu does: Wider and Narrower step its width, and Fit to Content puts it back. */
export interface WidthMenu {
  wider: () => void;
  narrower: () => void;
  /** At its narrowest, so Narrower does nothing. */
  narrowest: boolean;
  /** Sized to its content, as nobody has set its width. */
  fitted: boolean;
}

export function SortableColumn({
  children,
  className,
  resizable,
  onResetWidth,
  widthMenu,
  ...props
}: ColumnProps & { children: ReactNode; className?: string; resizable?: boolean; onResetWidth?: () => void; widthMenu?: WidthMenu }) {
  const t = useT();
  const column = typeof children === "string" ? children : null;
  // Right-click, Shift+F10 or the Menu key on the header sets the width without a drag (WCAG 2.5.7).
  const menu = useMenuScope({
    label: column ? t("list.columnMenu.label", "{{column}} column", { column }) : t("list.columnMenu.any", "Column"),
    actions: [
      { id: "wider", label: t("list.columnMenu.wider", "Wider"), icon: ChevronsLeftRight },
      { id: "narrower", label: t("list.columnMenu.narrower", "Narrower"), icon: ChevronsRightLeft, disabled: widthMenu?.narrowest },
      { id: "fit", label: t("list.columnMenu.fit", "Fit to Content"), icon: Scan, disabled: widthMenu?.fitted, separatorBefore: true },
    ],
    onAction: (id) => (id === "wider" ? widthMenu?.wider() : id === "narrower" ? widthMenu?.narrower() : onResetWidth?.()),
  });
  return (
    <Column {...props} ref={resizable && widthMenu ? menu : undefined} className={`react-aria-Column ${className ?? ""}`}>
      {({ allowsSorting, sortDirection }) => (
        <>
          <span className="column-head">
            {children}
            {allowsSorting &&
              (sortDirection === "descending" ? (
                <ArrowDown className="column-sort" size={12} aria-hidden="true" />
              ) : sortDirection === "ascending" ? (
                <ArrowUp className="column-sort" size={12} aria-hidden="true" />
              ) : (
                <ArrowUpDown className="column-sort" size={12} aria-hidden="true" />
              ))}
          </span>
          {resizable && (
            <ResizerSlot columnKey={props.id} sortable={allowsSorting}>
              <ColumnResizer
                className="column-resizer"
                aria-label={typeof children === "string" ? t("list.resizer.column", "Resize {{column}}", { column: children }) : t("list.resizer.any", "Resize column")}
                onDoubleClick={(e) => {
                  e.stopPropagation();
                  onResetWidth?.();
                }}
                onClick={(e) => e.stopPropagation()}
              />
            </ResizerSlot>
          )}
        </>
      )}
    </Column>
  );
}

/** Keyboard focus on a header lands on its resizer, where Enter starts resizing; Space sorts instead. */
function ResizerSlot({ columnKey, sortable, children }: { columnKey: Key | undefined; sortable: boolean; children: ReactNode }) {
  const table = useContext(TableStateContext);
  return (
    <span
      className="column-resizer-slot"
      onKeyDownCapture={(e) => {
        if (e.key === " " && sortable && columnKey != null && table) {
          e.preventDefault();
          e.stopPropagation();
          table.sort(columnKey);
        }
      }}
    >
      {children}
    </span>
  );
}

/** Past this many rows a table renders only the rows in view (docs/performance.md, "Long tables"). */
export const VIRTUALIZE_PAST = 120;

/**
 * The bordered frame around a table; resizable so its columns can be dragged. Given `rows` past
 * `VIRTUALIZE_PAST`, it renders only the rows in view through React Aria's virtualizer, which
 * loads after startup.
 */
export const TableFrame = forwardRef<HTMLDivElement, ResizableTableContainerProps & { className?: string; rows?: number }>(function TableFrame({ className, rows, children, ...props }, ref) {
  const long = rows !== undefined && rows > VIRTUALIZE_PAST;
  const VirtualRows = virtualTable.useLoaded(long)?.VirtualRows;
  // A className replaces React Aria's own class, which app.css needs for sideways scrolling.
  const frameClass = `table-frame react-aria-ResizableTableContainer ${className ?? ""}`;
  // The container finds what scrolls by walking up from its table once, as it mounts, so it never
  // mounts without one: a long table waits in an empty frame for the virtualizer to arrive.
  if (long && !VirtualRows) return <div ref={ref} className={frameClass} data-virtualized aria-busy="true" />;
  return (
    <ResizableTableContainer ref={ref} {...props} className={frameClass} data-virtualized={long || undefined}>
      {long && VirtualRows ? <VirtualRows>{children}</VirtualRows> : children}
    </ResizableTableContainer>
  );
});

/**
 * Applies a table's new selection for the rows in `ids` (in display order). When one row changes
 * while Shift is held, every row between the anchor and that row takes the same state, which gives
 * checkboxes the Shift+click range that React Aria only offers on row presses.
 */
export function nextSelection(current: Set<string>, ids: string[], keys: Selection, anchor: string | null, shift: boolean) {
  const chosen = new Set(keys === "all" ? ids : [...keys].map(String));
  const changed = ids.filter((id) => chosen.has(id) !== current.has(id));
  let nextAnchor = anchor;
  if (changed.length === 1) {
    const key = changed[0];
    const from = anchor == null ? -1 : ids.indexOf(anchor);
    if (shift && from >= 0) {
      const to = ids.indexOf(key);
      const on = chosen.has(key);
      for (const id of ids.slice(Math.min(from, to), Math.max(from, to) + 1)) {
        if (on) chosen.add(id);
        else chosen.delete(id);
      }
    }
    nextAnchor = key;
  }
  const next = new Set([...current].filter((id) => !ids.includes(id)));
  for (const id of chosen) next.add(id);
  return { selected: next, anchor: nextAnchor };
}

/**
 * A selection shared by several tables (Compose bays render one table each). Keys that leave the
 * list, for example after a removal, drop out automatically.
 */
export function useSelection(allIds: string[]) {
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const anchor = useRef<string | null>(null);
  const shift = useRef(false);
  useEffect(() => {
    const track = (e: PointerEvent | KeyboardEvent) => {
      shift.current = e.shiftKey;
    };
    window.addEventListener("pointerdown", track, true);
    window.addEventListener("keydown", track, true);
    return () => {
      window.removeEventListener("pointerdown", track, true);
      window.removeEventListener("keydown", track, true);
    };
  }, []);
  const idsKey = allIds.join("\u0000");
  useEffect(() => {
    const present = new Set(allIds);
    setSelected((current) => {
      const next = new Set([...current].filter((id) => present.has(id)));
      return next.size === current.size ? current : next;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idsKey]);

  const clear = useCallback(() => setSelected(new Set()), []);
  useEffect(() => {
    if (selected.size === 0) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !(e.target as HTMLElement | null)?.closest("input, textarea, [role=dialog], [role=menu]")) clear();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected.size, clear]);

  /** Props for one table that owns `ids`. */
  const tableProps = (ids: string[]) => ({
    selectionMode: "multiple" as const,
    selectionBehavior: "toggle" as const,
    selectedKeys: new Set(ids.filter((id) => selected.has(id))),
    onSelectionChange: (keys: Selection) => {
      const result = nextSelection(selected, ids, keys, anchor.current, shift.current);
      anchor.current = result.anchor;
      setSelected(result.selected);
    },
  });

  return { selected, count: selected.size, clear, tableProps };
}

/** The checkbox RAC tables render in their selection column and cells. */
export function SelectCheckbox({ label }: { label?: string }) {
  return (
    <Checkbox slot="selection" className="checkbox table-check" aria-label={label}>
      {({ isSelected, isIndeterminate }) => (
        <span className="checkbox-box" aria-hidden="true">
          {isIndeterminate ? <Minus size={12} strokeWidth={3} /> : isSelected ? <Check size={12} strokeWidth={3} /> : null}
        </span>
      )}
    </Checkbox>
  );
}