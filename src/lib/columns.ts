import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ResizableTableContainerProps } from "react-aria-components";
import { isRecord, readJson, writeJson } from "./storage";
import { virtualTable } from "./virtualTableLoader";

type ResizeMap = Parameters<NonNullable<ResizableTableContainerProps["onResize"]>>[0];

/**
 * How a column sizes itself. Widths are in CSS pixels at a 16px root and scale with the text size.
 * - `min`: never narrower than this (also the width a column needs before it's worth showing).
 * - `max`: content fitting stops here; longer values truncate unless there's room to spare.
 * - `grow`: share of leftover space once every column fits its content.
 * - `fixed`: sized to its content and not resizable (checkboxes, row actions).
 * - `hide`: when space runs out, columns hide in descending `hide` order. Omit to always show.
 * - `keep`: the content doesn't truncate well (chips, times), so the column keeps its natural width
 *   and another column hides first rather than squeezing it.
 */
export type ColumnSpec = { id: string; min?: number; max?: number; grow?: number; fixed?: boolean; hide?: number; keep?: boolean };

const DEFAULT_MIN = 64;
/** How much Wider and Narrower in a column's header menu change it, at a 16px root. */
const WIDTH_STEP = 48;

export function layoutColumns<T extends ColumnSpec>(
  specs: readonly T[],
  natural: Readonly<Record<string, number | undefined>>,
  overrides: Readonly<Record<string, number | undefined>>,
  available: number,
  scale = 1,
  oneLine = false,
): { visible: T[]; widths: Record<string, number> } {
  // A fixed column measured at 0 wasn't laid out (it was hidden, or there's no layout at all), so it
  // takes its minimum: a long table leaves out a column of no width altogether.
  const min = (c: T) => (c.fixed ? natural[c.id] || (c.min ?? 40) * scale : (c.min ?? DEFAULT_MIN) * scale);
  const userSet = (c: T) => !c.fixed && overrides[c.id] != null;
  const base = (c: T) => (userSet(c) ? Math.max(min(c), overrides[c.id]!) : min(c));
  // Rows of a long table can't grow taller, so a column that keeps its content keeps all of it
  // rather than wrapping at its `max`.
  const limit = (c: T) => (oneLine && c.keep ? Infinity : (c.max ?? Infinity) * scale);
  const capped = (c: T) => Math.max(min(c), Math.min(natural[c.id] ?? min(c), limit(c)));
  // What a column needs to stay visible: its minimum, or its whole content when it shouldn't be squeezed.
  const need = (c: T) => (c.keep && !userSet(c) ? capped(c) : base(c));

  let visible = [...specs];
  const sum = (f: (c: T) => number) => visible.reduce((n, c) => n + f(c), 0);
  while (sum(need) > available) {
    const next = visible.filter((c) => c.hide != null).sort((a, b) => b.hide! - a.hide!)[0];
    if (!next) break;
    visible = visible.filter((c) => c !== next);
  }

  const widths: Record<string, number> = {};
  const fit = (c: T) => Math.max(min(c), natural[c.id] ?? min(c));
  for (const c of visible) {
    widths[c.id] = c.fixed ? min(c) : userSet(c) ? base(c) : Math.min(fit(c), Math.max(min(c), limit(c)));
  }

  const total = () => visible.reduce((n, c) => n + widths[c.id], 0);
  const flexible = visible.filter((c) => !c.fixed && !userSet(c));

  if (Number.isFinite(available) && total() > available) {
    // Too wide. Long text truncates cleanly, so growing columns give way first (the hideable ones
    // before the rest), then other text; columns marked `keep` only as a last resort.
    let deficit = total() - available;
    const shrink = (cols: T[]) => {
      const slack = cols.map((c) => widths[c.id] - min(c));
      const room = slack.reduce((a, b) => a + b, 0);
      if (room <= 0 || deficit <= 0) return;
      const take = Math.min(deficit, room);
      cols.forEach((c, i) => (widths[c.id] -= (take * slack[i]) / room));
      deficit -= take;
    };
    shrink(flexible.filter((c) => !c.keep && c.grow && c.hide != null));
    shrink(flexible.filter((c) => !c.keep && c.grow && c.hide == null));
    shrink(flexible.filter((c) => !c.keep && !c.grow));
    shrink(flexible.filter((c) => c.keep));
  } else if (Number.isFinite(available)) {
    // Room to spare: first let clipped values show in full, then hand the rest to the growing columns.
    let extra = available - total();
    const clipped = flexible.map((c) => Math.max(0, fit(c) - widths[c.id]));
    const wanted = clipped.reduce((a, b) => a + b, 0);
    if (wanted > 0) {
      const give = Math.min(extra, wanted);
      flexible.forEach((c, i) => (widths[c.id] += (give * clipped[i]) / wanted));
      extra -= give;
    }
    const growers = visible.filter((c) => !c.fixed && c.grow && !userSet(c));
    const cap = (c: T) => (c.max ?? Infinity) * scale;
    // Grow toward each column's cap, re-sharing what capped columns can't take.
    for (let open = growers.filter((c) => widths[c.id] < cap(c)); extra > 0.5 && open.length; open = open.filter((c) => widths[c.id] < cap(c))) {
      const weight = open.reduce((n, c) => n + c.grow!, 0);
      let used = 0;
      for (const c of open) {
        const add = Math.min((extra * c.grow!) / weight, cap(c) - widths[c.id]);
        widths[c.id] += add;
        used += add;
      }
      extra -= used;
      if (used < 0.5) break;
    }
    // Still room once everything is at its cap: share it evenly across the data columns, so a
    // wide window spaces the table out instead of handing it all to one column.
    if (extra > 0.5 && flexible.length) {
      for (const c of flexible) widths[c.id] += extra / flexible.length;
    }
  }

  // Whole pixels, never wider than the frame (a stray half pixel would summon a scrollbar).
  let spare = Number.isFinite(available) ? available : Infinity;
  for (const c of visible) {
    widths[c.id] = Math.floor(widths[c.id]);
    spare -= widths[c.id];
  }
  const filler = visible.find((c) => !c.fixed && c.grow);
  if (filler && spare > 0 && spare < visible.length) widths[filler.id] += spare;

  return { visible, widths };
}

const STORE = "quayside.columnWidths.v1";

function loadOverrides(table: string): Record<string, number> {
  const saved = readJson<Record<string, unknown>>(STORE, {})[table];
  if (!isRecord(saved)) return {};
  return Object.fromEntries(Object.entries(saved).filter((entry): entry is [string, number] => typeof entry[1] === "number" && Number.isFinite(entry[1]) && entry[1] > 0));
}

function saveOverrides(table: string, widths: Record<string, number>) {
  const all = readJson<Record<string, unknown>>(STORE, {});
  if (Object.keys(widths).length) all[table] = widths;
  else delete all[table];
  // Storage is a nicety; if this doesn't save, widths still work for this session.
  writeJson(STORE, all);
}

const sameNumbers = (a: Record<string, number>, b: Record<string, number>) => {
  const ka = Object.keys(a);
  return ka.length === Object.keys(b).length && ka.every((k) => a[k] === b[k]);
};

/** The fonts Settings > Appearance sets inline on the root element (see `applyAppearance`). */
const FONT_PROPERTIES = ["--font-ui", "--font-display", "--font-mono", "--mono-weight", "--font-prose"];

/**
 * What on the root element changes how wide text renders, its own font size included (as a zoom
 * or the accessibility audit's 200% text sets it). Other inline styles there, such as the scroll
 * lock every dialog sets while it's open, leave it alone, so a dialog opening over a long table
 * doesn't make the table render again.
 */
const appearanceKey = (root: HTMLElement) =>
  [root.className, root.dataset.scale, root.dataset.density, root.style.fontSize, ...FONT_PROPERTIES.map((p) => root.style.getPropertyValue(p))].join("|");

/** Bumps whenever text size, fonts or density change, since all of them change how wide content renders. */
function useAppearanceVersion() {
  const [version, setVersion] = useState(0);
  useEffect(() => {
    const root = document.documentElement;
    let key = appearanceKey(root);
    const observer = new MutationObserver(() => {
      const next = appearanceKey(root);
      if (next === key) return;
      key = next;
      setVersion((v) => v + 1);
    });
    observer.observe(root, { attributes: true, attributeFilter: ["style", "class", "data-scale", "data-density"] });
    void document.fonts?.ready.then(() => setVersion((v) => v + 1));
    return () => observer.disconnect();
  }, []);
  return version;
}

/**
 * A live reading whose text changed (`data-live` holds how many characters its box keeps room for),
 * and still fits: nothing about the columns can have changed.
 */
function onlyLiveText(record: MutationRecord): boolean {
  const live = (record.target instanceof Element ? record.target : record.target.parentElement)?.closest<HTMLElement>("[data-live]");
  return !!live && (live.textContent?.length ?? 0) <= Number(live.dataset.live || Infinity);
}

/**
 * Column widths that fit their content, fill the frame, hide low-priority columns when space runs
 * out, and remember what the user dragged. Attach `ref` to the table frame, or to an element that
 * wraps several frames sharing one layout (Compose groups on the Containers page).
 *
 * `content` should change whenever rendered values might (pass the rows). When `rows` is given and
 * unchanged, columns only ever widen. Live readings (`data-live`) keep a fixed width and don't make
 * the table measure itself again. A long table (`TableFrame`'s `rows`) shows only the rows in view:
 * its columns fit the rows it shows, and widen as wider ones scroll into view.
 */
export function useColumnLayout<T extends ColumnSpec>(table: string, specs: readonly T[], content: unknown, rows?: string) {
  // A callback ref: frames often appear only once data loads, and observers must follow them.
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  const ref = useRef<HTMLDivElement | null>(null);
  ref.current = root;
  const [available, setAvailable] = useState(Number.POSITIVE_INFINITY);
  const [scale, setScale] = useState(1);
  const [natural, setNatural] = useState<Record<string, number>>({});
  const [overrides, setOverrides] = useState<Record<string, number>>(() => loadOverrides(table));
  const [oneLine, setOneLine] = useState(false);
  const version = useAppearanceVersion();
  const lastRows = useRef<string | undefined>(undefined);

  const { visible, widths } = useMemo(() => layoutColumns(specs, natural, overrides, available, scale, oneLine), [specs, natural, overrides, available, scale, oneLine]);
  const visibleKey = visible.map((c) => c.id).join(",");
  const widthsRef = useRef(widths);
  widthsRef.current = widths;

  useLayoutEffect(() => {
    if (!root) return;
    const read = () => readAvailable(root);
    read();
    const observer = new ResizeObserver(read);
    observer.observe(root);
    return () => observer.disconnect();
  }, [root]);

  const readAvailable = (root: HTMLElement) => {
    const frames = root.matches(".table-frame") ? [root] : [...root.querySelectorAll<HTMLElement>(".table-frame")];
    // One pixel of slack: fractional cell widths can otherwise round past the frame and summon a scrollbar.
    if (frames.length) setAvailable(Math.min(...frames.map((f) => f.clientWidth)) - 1);
  };

  /** Reads each column's content width; `widen` keeps any column from narrowing. */
  const measure = useRef((_widen?: boolean) => {});
  measure.current = (widen = false) => {
    const root = ref.current;
    if (!root) return;
    const tables = [...root.querySelectorAll<HTMLElement>(".table")].filter((t) => t.matches("table, [role=grid]"));
    if (tables.length === 0) return;
    const known = new Set(specs.map((c) => c.id));
    const measured: Record<string, number> = {};
    const note = (id: string | undefined, el: Element) => {
      if (id && known.has(id)) measured[id] = Math.max(measured[id] ?? 0, Math.ceil(el.getBoundingClientRect().width));
    };
    for (const t of tables) t.setAttribute("data-measuring", "");
    for (const t of tables) {
      if (t.matches("table")) {
        for (const th of t.querySelectorAll<HTMLElement>(":scope > thead > tr > th[data-key]")) note(th.dataset.key, th);
      } else {
        // A long table's cells are positioned boxes; the virtualizer that drew them is loaded.
        virtualTable.get()?.measureGrid(t, note);
      }
    }
    for (const t of tables) t.removeAttribute("data-measuring");

    setOneLine(tables.some((t) => !t.matches("table")));
    const keep = widen || (rows !== undefined && rows === lastRows.current);
    lastRows.current = rows;
    setNatural((prev) => {
      // Hidden columns keep their last width so they come back the size they left.
      const next = { ...prev };
      for (const [id, w] of Object.entries(measured)) next[id] = keep ? Math.max(prev[id] ?? 0, w) : w;
      return sameNumbers(prev, next) ? prev : next;
    });
  };

  useLayoutEffect(() => {
    if (!root) return;
    setScale(parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1);
    readAvailable(root);
    measure.current();
  }, [root, content, visibleKey, version, rows]);

  // Tables render their cells a beat after their data arrives; that shows up as DOM mutations. So do
  // live readings changing, which need nothing, and a long table's rows coming and going as it
  // scrolls, which wait until the rows settle and only ever widen a column.
  useEffect(() => {
    if (!root) return;
    let later = 0;
    const observer = new MutationObserver((records) => {
      if (records.every(onlyLiveText)) return;
      if (root.querySelector(".table-frame[data-virtualized] [role=grid]")) {
        window.clearTimeout(later);
        later = window.setTimeout(() => {
          readAvailable(root);
          measure.current(true);
        }, 150);
        return;
      }
      readAvailable(root);
      measure.current();
    });
    observer.observe(root, { childList: true, subtree: true, characterData: true });
    return () => {
      observer.disconnect();
      window.clearTimeout(later);
    };
  }, [root]);

  const overridesRef = useRef(overrides);
  overridesRef.current = overrides;

  const onResize = useCallback((map: ResizeMap) => {
    for (const [key, size] of map) {
      const id = String(key);
      const current = widthsRef.current[id];
      if (typeof size === "number" && current != null && Math.abs(size - current) > 0.5) {
        setOverrides((o) => ({ ...o, [id]: Math.round(size) }));
        return;
      }
    }
  }, []);
  const onResizeEnd = useCallback(() => saveOverrides(table, overridesRef.current), [table]);

  const reset = useCallback(
    (id: string) =>
      setOverrides((o) => {
        if (o[id] == null) return o;
        const { [id]: _gone, ...rest } = o;
        saveOverrides(table, rest);
        return rest;
      }),
    [table],
  );

  // Wider and Narrower in a column's header menu: a click instead of a drag (WCAG 2.5.7), kept as a dragged width is.
  const step = useCallback(
    (id: string, direction: 1 | -1) => {
      const spec = specs.find((c) => c.id === id);
      const current = widthsRef.current[id];
      if (!spec || current == null) return;
      const narrowest = Math.round((spec.min ?? DEFAULT_MIN) * scale);
      const next = { ...overridesRef.current, [id]: Math.max(narrowest, Math.round(current + direction * WIDTH_STEP * scale)) };
      setOverrides(next);
      saveOverrides(table, next);
    },
    [specs, scale, table],
  );

  const columnProps = useCallback(
    (id: string) => {
      const spec = specs.find((c) => c.id === id);
      const width = widths[id];
      if (!spec || width == null) return {};
      if (spec.fixed) return { width, minWidth: width, maxWidth: width };
      const minWidth = Math.round((spec.min ?? DEFAULT_MIN) * scale);
      return {
        width,
        minWidth,
        resizable: true as const,
        onResetWidth: () => reset(id),
        widthMenu: { wider: () => step(id, 1), narrower: () => step(id, -1), narrowest: width <= minWidth, fitted: overrides[id] == null },
      };
    },
    [specs, widths, scale, reset, step, overrides],
  );

  return { ref: setRoot, columns: visible, columnProps, containerProps: { onResize, onResizeEnd }, reset };
}
