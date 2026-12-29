import type { CompareRow, Image, PackageChange } from "./api";
import { shortId } from "./format";
import { t } from "./i18n";
import { compareTypes } from "./packages";

/** `repository:tag`, or null when the image has no tag: a bare repository means `:latest` to the engine, which may be a different image. */
export const imageReference = (i: Image) => (i.repository && i.tag ? `${i.repository}:${i.tag}` : null);

/** Whether `key` names a local image: its reference, its ID (full or short), or `name` for `name:latest`. */
export function matchesImage(i: Image, key: string) {
  return imageReference(i) === key || i.id === key || shortId(i.id) === shortId(key) || (i.repository === key && i.tag === "latest");
}

// ───────────── What to compare ─────────────

/** One side of a comparison as the URL names it: an image on this engine, or one in a registry. */
export type CompareRef = { kind: "local"; ref: string } | { kind: "remote"; ref: string; platform: string | null };

const REMOTE = "remote:";

/** `a=node:22-alpine` is a local image; `a=remote:node:22-alpine` the registry's, with `ap` its platform. */
export function parseCompareRef(value: string | null, platform: string | null): CompareRef | null {
  const v = value?.trim();
  if (!v) return null;
  if (v.startsWith(REMOTE)) {
    const ref = v.slice(REMOTE.length).trim();
    return ref ? { kind: "remote", ref, platform: platform || null } : null;
  }
  return { kind: "local", ref: v };
}

/** The Compare page for two images. */
export function compareHref(a: CompareRef, b: CompareRef | null) {
  const params = new URLSearchParams();
  const put = (key: "a" | "b", side: CompareRef) => {
    params.set(key, side.kind === "remote" ? `${REMOTE}${side.ref}` : side.ref);
    if (side.kind === "remote" && side.platform) params.set(`${key}p`, side.platform);
  };
  put("a", a);
  if (b) put("b", b);
  return `/images/compare?${params}`;
}

// ───────────── Rows ─────────────

/** Row fields, by position in a `CompareRow` tuple. */
export const R = { path: 0, change: 1, kind: 2, sizeA: 3, sizeB: 4, modeA: 5, modeB: 6, layerA: 7, layerB: 8, what: 9, linkA: 10, linkB: 11 } as const;
export const CHANGE = { added: 1, changed: 2, removed: 3 } as const;
/** What differs about a changed path, as bits of `R.what`. */
export const WHAT = { kind: 1, size: 2, content: 4, mode: 8, owner: 16, link: 32 } as const;

export type FileFilter = "all" | "added" | "removed" | "changed";

export const folderOf = (path: string) => path.slice(0, path.lastIndexOf("/")) || "/";
export const nameOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** A folder heading, or a row by its index in the full list. */
export type ListItem = { kind: "folder"; folder: string; count: number } | { kind: "file"; row: number };

/**
 * The rows that pass `filter` and `query` (a path substring), each folder's under a heading with
 * its count. Rows arrive grouped by folder, so one pass builds the list.
 */
export function listItems(rows: CompareRow[], filter: FileFilter, query: string): ListItem[] {
  const q = query.trim().toLowerCase();
  const want = filter === "all" ? 0 : CHANGE[filter];
  const items: ListItem[] = [];
  let heading = null as { kind: "folder"; folder: string; count: number } | null;
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (want && row[R.change] !== want) continue;
    if (q && !row[R.path].toLowerCase().includes(q)) continue;
    const folder = folderOf(row[R.path]);
    if (heading?.folder !== folder) {
      heading = { kind: "folder", folder, count: 0 };
      items.push(heading);
    }
    heading.count++;
    items.push({ kind: "file", row: i });
  }
  return items;
}

export function countChanges(rows: CompareRow[]) {
  const counts = { all: rows.length, added: 0, removed: 0, changed: 0 };
  for (const row of rows) {
    if (row[R.change] === CHANGE.added) counts.added++;
    else if (row[R.change] === CHANGE.removed) counts.removed++;
    else counts.changed++;
  }
  return counts;
}

/** What changed about a path, in words: "content and size", "permissions". */
export function describeWhat(what: number) {
  const words: string[] = [];
  if (what & WHAT.kind) words.push(t("compare.whatChanged.type", "type"));
  if (what & WHAT.content) words.push(t("compare.whatChanged.content", "content"));
  else if (what & WHAT.size) words.push(t("compare.whatChanged.size", "size"));
  if (what & WHAT.mode) words.push(t("compare.whatChanged.permissions", "permissions"));
  if (what & WHAT.owner) words.push(t("compare.whatChanged.owner", "owner"));
  if (what & WHAT.link) words.push(t("compare.whatChanged.linkTarget", "link target"));
  if (words.length <= 1) return words[0] ?? "";
  return t("compare.whatChanged.list", "{{items}} and {{last}}", { items: words.slice(0, -1).join(", "), last: words[words.length - 1] });
}

/** "+1.2 MB", "−300 KB", or "same size". */
export function sizeChange(before: number, after: number, bytes: (n: number) => string) {
  const delta = after - before;
  if (delta === 0) return t("compare.sizeChange.same", "same size");
  return `${delta > 0 ? "+" : "−"}${bytes(Math.abs(delta))}`;
}

// ───────────── Packages ─────────────

export type PackageFilter = "all" | "added" | "removed" | "changed";

export const packageChange = (c: PackageChange): Exclude<PackageFilter, "all"> => (c.a == null ? "added" : c.b == null ? "removed" : "changed");

/** Package differences grouped by type (OS packages first, as on the Packages tab), names in order, after the filter and a name search. */
export function packageGroups(changes: PackageChange[], filter: PackageFilter, query: string): { type: string; changes: PackageChange[] }[] {
  const q = query.trim().toLowerCase();
  const groups = new Map<string, PackageChange[]>();
  for (const c of changes) {
    if (filter !== "all" && packageChange(c) !== filter) continue;
    if (q && !`${c.name} ${c.a ?? ""} ${c.b ?? ""}`.toLowerCase().includes(q)) continue;
    const list = groups.get(c.type);
    if (list) list.push(c);
    else groups.set(c.type, [c]);
  }
  return [...groups.keys()].sort(compareTypes).map((type) => ({ type, changes: groups.get(type)!.sort((x, y) => x.name.localeCompare(y.name, undefined, { sensitivity: "base" })) }));
}
