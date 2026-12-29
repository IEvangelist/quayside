import type { FileEntry, FileSighting, LayerNode, LayersProgress } from "./api";
import { formatBytes } from "./format";
import { t } from "./i18n";

/** Node fields, by position in a `LayerNode` tuple. */
export const F = { name: 0, parent: 1, kind: 2, change: 3, size: 4, mode: 5, uid: 6, gid: 7, mtime: 8, link: 9, layer: 10 } as const;
export const KIND = { file: 0, dir: 1, symlink: 2, hardlink: 3, other: 4 } as const;
export const CHANGE = { none: 0, added: 1, modified: 2, removed: 3 } as const;
export type ChangeName = "added" | "modified" | "removed";
export const changeName = (c: number): ChangeName | null => (c === CHANGE.added ? "added" : c === CHANGE.modified ? "modified" : c === CHANGE.removed ? "removed" : null);

export type SortKey = "name" | "size";

/** A layer's files with parent links resolved into child lists, depths and lazily built paths. */
export interface FileTree {
  nodes: LayerNode[];
  roots: number[];
  children: (number[] | undefined)[];
  depth: Uint16Array;
  path: (i: number) => string;
}

export function buildFileTree(nodes: LayerNode[]): FileTree {
  const n = nodes.length;
  const children: (number[] | undefined)[] = new Array(n);
  const depth = new Uint16Array(n);
  const roots: number[] = [];
  for (let i = 0; i < n; i++) {
    const p = nodes[i][F.parent];
    if (p < 0) roots.push(i);
    else {
      (children[p] ??= []).push(i);
      depth[i] = depth[p] + 1;
    }
  }
  const paths: (string | undefined)[] = new Array(n);
  const path = (i: number): string => {
    const known = paths[i];
    if (known !== undefined) return known;
    const p = nodes[i][F.parent];
    const value = `${p < 0 ? "" : path(p)}/${nodes[i][F.name]}`;
    paths[i] = value;
    return value;
  };
  return { nodes, roots, children, depth, path };
}

export const isFolder = (tree: FileTree, i: number) => tree.nodes[i][F.kind] === KIND.dir || tree.children[i] !== undefined;

/** Child lists in display order: folders first then by name, or largest first. */
export interface Order {
  roots: number[];
  children: (number[] | undefined)[];
}

export function orderTree(tree: FileTree, key: SortKey): Order {
  const { nodes } = tree;
  const byName = (a: number, b: number) => {
    const fa = isFolder(tree, a);
    if (fa !== isFolder(tree, b)) return fa ? -1 : 1;
    const x = nodes[a][F.name].toLowerCase();
    const y = nodes[b][F.name].toLowerCase();
    return x < y ? -1 : x > y ? 1 : 0;
  };
  const compare = key === "name" ? byName : (a: number, b: number) => nodes[b][F.size] - nodes[a][F.size] || byName(a, b);
  return { roots: [...tree.roots].sort(compare), children: tree.children.map((list) => list && [...list].sort(compare)) };
}

/**
 * Marks paths containing `query` (1) and the folders above them (2), so a filtered tree shows
 * every match in place. Null when there's no query.
 */
export function matchTree(tree: FileTree, query: string): Uint8Array | null {
  const q = query.trim().toLowerCase();
  if (!q) return null;
  const marks = new Uint8Array(tree.nodes.length);
  for (let i = 0; i < tree.nodes.length; i++) {
    if (!tree.path(i).toLowerCase().includes(q)) continue;
    marks[i] = 1;
    for (let p = tree.nodes[i][F.parent]; p >= 0 && marks[p] === 0; p = tree.nodes[p][F.parent]) marks[p] = 2;
  }
  return marks;
}

/** The rows to draw, depth first: open folders show their children; a filter shows every match. */
export function visibleRows(order: Order, open: ReadonlySet<number>, marks: Uint8Array | null): number[] {
  const rows: number[] = [];
  const stack = [...order.roots].reverse();
  while (stack.length) {
    const i = stack.pop()!;
    if (marks && marks[i] === 0) continue;
    rows.push(i);
    const kids = order.children[i];
    // A matching folder opens like any other; folders above a match are always open.
    if (kids && (marks ? marks[i] === 2 || open.has(i) : open.has(i))) {
      for (let k = kids.length - 1; k >= 0; k--) stack.push(kids[k]);
    }
  }
  return rows;
}

/** `drwxr-xr-x`, as `ls` writes it, so file access reads the same as in containers. */
export function modeString(kind: number, mode: number) {
  const type = kind === KIND.dir ? "d" : kind === KIND.symlink ? "l" : "-";
  const triple = (shift: number, special: number, on: string, off: string) => {
    const bits = (mode >> shift) & 7;
    const x = bits & 1 ? (mode & special ? on : "x") : mode & special ? off : "-";
    return `${bits & 4 ? "r" : "-"}${bits & 2 ? "w" : "-"}${x}`;
  };
  return type + triple(6, 0o4000, "s", "S") + triple(3, 0o2000, "s", "S") + triple(0, 0o1000, "t", "T");
}

/** A node in the shape the file preview reads. */
export function asFileEntry(node: LayerNode, folder: boolean): FileEntry {
  const kind = node[F.kind];
  return {
    name: node[F.name],
    kind: folder ? "directory" : kind === KIND.symlink ? "link" : kind === KIND.other ? "other" : "file",
    isDir: folder,
    contents: "some",
    size: node[F.size],
    modified: node[F.mtime] || null,
    mode: modeString(folder ? KIND.dir : kind, node[F.mode]),
  };
}

/** Where a symlink points, resolved against its folder, as an absolute image path. */
export function resolveLink(path: string, target: string) {
  const base = target.startsWith("/") ? [] : path.split("/").slice(1, -1);
  for (const part of target.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") base.pop();
    else base.push(part);
  }
  return `/${base.join("/")}`;
}

/** "Reading layer 3 of 7 · 45 MB of 120 MB"; without `live`, just the layer and its size. */
export function describeProgress(p: LayersProgress | null | undefined, live = true) {
  if (!p) return t("layers.progress.starting", "Starting…");
  if (p.phase === "exporting") return t("layers.progress.exporting", "Exporting the image…");
  const which = { select: p.total > 1 ? "several" : "single", layer: Math.min(p.done + 1, p.total), total: p.total };
  const doing =
    p.phase === "downloading"
      ? t("layers.progress.downloading", { several: "Downloading layer {{layer}} of {{total}}", other: "Downloading layer" }, which)
      : t("layers.progress.reading", { several: "Reading layer {{layer}} of {{total}}", other: "Reading layer" }, which);
  const bytes =
    live && p.bytes > 0
      ? p.size
        ? t("layers.progress.bytes", "{{done}} of {{size}}", { done: formatBytes(p.bytes), size: formatBytes(p.size) })
        : formatBytes(p.bytes)
      : p.size
        ? formatBytes(p.size)
        : "";
  return bytes ? `${doing} · ${bytes}` : doing;
}

/** What a layer did to a path, in a word or two. */
export const SIGHTING_LABEL: Record<FileSighting["change"], string> = {
  get added() {
    return t("layers.sightingLabel.added", "Added");
  },
  get modified() {
    return t("layers.sightingLabel.modified", "Modified");
  },
  get unchanged() {
    return t("layers.sightingLabel.unchanged", "Copied again");
  },
  get removed() {
    return t("layers.sightingLabel.removed", "Removed");
  },
};

/** How a layer touched a path, for its history: what changed, and for removals, how. */
export function describeSighting(s: FileSighting, previous: FileSighting | undefined): string {
  switch (s.change) {
    case "added":
      return previous?.change === "removed"
        ? t("layers.sighting.addedBack", "Added back after being removed")
        : s.kind === KIND.dir
          ? t("layers.sighting.created", "Created")
          : t("layers.sighting.firstWritten", "First written");
    case "modified": {
      if (!previous || previous.change === "removed") return t("layers.sighting.changed", "Changed");
      const what: string[] = [];
      if (previous.kind !== s.kind) what.push(t("layers.sighting.type", "type"));
      else if (s.kind === KIND.symlink && previous.link !== s.link) what.push(t("layers.sighting.target", "target"));
      else if (previous.size !== s.size) what.push(t("layers.sighting.size", "size {{before}} → {{after}}", { before: formatBytes(previous.size), after: formatBytes(s.size) }));
      else if (s.kind === KIND.file) what.push(t("layers.sighting.contents", "contents"));
      if (previous.mode !== s.mode) what.push(t("layers.sighting.mode", "mode {{before}} → {{after}}", { before: modeString(s.kind, previous.mode), after: modeString(s.kind, s.mode) }));
      if (previous.uid !== s.uid || previous.gid !== s.gid) what.push(t("layers.sighting.owner", "owner {{before}} → {{after}}", { before: `${previous.uid}:${previous.gid}`, after: `${s.uid}:${s.gid}` }));
      return what.length ? t("layers.sighting.changedWhat", "Changed {{what}}", { what: what.join(", ") }) : t("layers.sighting.changedMetadata", "Changed metadata");
    }
    case "unchanged":
      return t("layers.sighting.storedAgain", "Same bytes stored again, so the image carries both copies");
    case "removed":
      switch (s.cause) {
        case "whiteout":
          return t("layers.sighting.whiteout", "Deleted (a whiteout file)");
        case "folderWhiteout":
          return t("layers.sighting.folderWhiteout", "Deleted with its folder {{folder}}", { folder: `/${s.via}` });
        case "opaque":
          return t("layers.sighting.opaque", "{{folder}} was emptied (an opaque folder)", { folder: `/${s.via}` });
        case "replaced":
          return t("layers.sighting.replaced", "{{folder}} was replaced by a file", { folder: `/${s.via}` });
        default:
          return t("layers.sighting.deleted", "Deleted");
      }
  }
}
