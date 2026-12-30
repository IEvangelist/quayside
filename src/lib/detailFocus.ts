import { readJson, writeJson } from "./storage";

/** The tabs left in focus mode, as "<kind of page>:<tab>" ("containers/*:logs"). */
export const DETAIL_FOCUS_KEY = "quayside.detailFocus.v1";

/** "containers/*" for any container's page: focus mode is remembered per kind of page, as folded sections are. */
export function pageKind(pathname: string) {
  const parts = pathname.split("/").filter(Boolean);
  return parts.length > 1 ? `${parts[0]}/*` : (parts[0] ?? "home");
}

/** Keeps only strings, so a hand-edited or older value can't break a detail page. */
export function savedDetailFocus(): string[] {
  const raw = readJson<unknown>(DETAIL_FOCUS_KEY, null, () => true);
  return Array.isArray(raw) ? raw.filter((v): v is string => typeof v === "string") : [];
}

/** Remembers whether a tab was left in focus mode, and returns every tab that was. */
export function rememberDetailFocus(key: string, on: boolean) {
  const rest = savedDetailFocus().filter((k) => k !== key);
  const next = on ? [...rest, key] : rest;
  writeJson(DETAIL_FOCUS_KEY, next);
  return next;
}
