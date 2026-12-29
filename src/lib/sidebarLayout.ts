import { useCallback, useEffect, useState } from "react";
import { readJson, writeJson, isRecord } from "./storage";

/** Which sidebar groups are folded and which pages were hidden from it, by group id and route. */
export interface SidebarLayout {
  collapsed: string[];
  hidden: string[];
}

export const SIDEBAR_LAYOUT_KEY = "quayside.sidebar.v1";

const EMPTY: SidebarLayout = { collapsed: [], hidden: [] };

const strings = (value: unknown): string[] => (Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : []);

/** Keeps only lists of strings, so a hand-edited or older value can't break the sidebar. */
export function sanitizeSidebarLayout(raw: unknown): SidebarLayout {
  if (!isRecord(raw)) return EMPTY;
  return { collapsed: strings(raw.collapsed), hidden: strings(raw.hidden) };
}

function toggle(list: string[], id: string, on: boolean) {
  const without = list.filter((x) => x !== id);
  return on ? [...without, id] : without;
}

export function useSidebarLayout() {
  const [layout, setLayout] = useState<SidebarLayout>(() => sanitizeSidebarLayout(readJson<unknown>(SIDEBAR_LAYOUT_KEY, null, () => true)));
  useEffect(() => {
    writeJson(SIDEBAR_LAYOUT_KEY, layout);
  }, [layout]);
  const setCollapsed = useCallback((group: string, collapsed: boolean) => setLayout((l) => ({ ...l, collapsed: toggle(l.collapsed, group, collapsed) })), []);
  const setHidden = useCallback((to: string, hidden: boolean) => setLayout((l) => ({ ...l, hidden: toggle(l.hidden, to, hidden) })), []);
  const showAll = useCallback(() => setLayout((l) => ({ ...l, hidden: [] })), []);
  return { layout, setCollapsed, setHidden, showAll };
}
