import { ArrowDown, ArrowUp, ArrowUpDown } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Column, type ColumnProps, type SortDescriptor } from "react-aria-components";
import { useSearchParams } from "react-router";

/** Filter, sort and search state kept in the URL so it survives navigation and can be deep-linked. */
export function useListState<S extends string>(defaults: { sort: S; direction?: "ascending" | "descending"; filter?: string }) {
  const [params, setParams] = useSearchParams();
  const query = params.get("q") ?? "";
  const filter = params.get("show") ?? defaults.filter ?? "all";
  const sort: SortDescriptor = {
    column: (params.get("sort") as S) ?? defaults.sort,
    direction: (params.get("dir") as "ascending" | "descending") ?? defaults.direction ?? "ascending",
  };

  const update = useCallback(
    (patch: Record<string, string | null>) =>
      setParams(
        (prev) => {
          const next = new URLSearchParams(prev);
          for (const [k, v] of Object.entries(patch)) {
            if (v == null || v === "") next.delete(k);
            else next.set(k, v);
          }
          return next;
        },
        { replace: true },
      ),
    [setParams],
  );

  return {
    query,
    setQuery: (q: string) => update({ q }),
    filter,
    setFilter: (f: string) => update({ show: f === (defaults.filter ?? "all") ? null : f }),
    sort,
    setSort: (s: SortDescriptor) => update({ sort: String(s.column), dir: s.direction }),
    clear: () => update({ q: null, show: null }),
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

export function SortableColumn({ children, className, ...props }: ColumnProps & { children: ReactNode; className?: string }) {
  return (
    <Column {...props} className={`react-aria-Column ${className ?? ""}`}>
      {({ allowsSorting, sortDirection }) => (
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
      )}
    </Column>
  );
}

/** Measures an element's inline size so tables can drop low-priority columns instead of overflowing. */
export function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [width, setWidth] = useState(Number.POSITIVE_INFINITY);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    setWidth(el.getBoundingClientRect().width);
  }, []);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return [ref, width] as const;
}
