import { describe, expect, it } from "vitest";
import type { LayerNode } from "../lib/api";
import { asFileEntry, buildFileTree, describeProgress, matchTree, modeString, orderTree, resolveLink, visibleRows } from "../lib/layers";

const node = (name: string, parent: number, kind: number, size = 0, change = 0): LayerNode => [name, parent, kind, change, size, 0o644, 0, 0, 0, "", 0];

// /etc (dir) /etc/hosts /etc/ssl (dir) /etc/ssl/cert.pem /bin (dir) /bin/sh /big
const nodes: LayerNode[] = [
  node("etc", -1, 1, 30),
  node("hosts", 0, 0, 10, 1),
  node("ssl", 0, 1, 20),
  node("cert.pem", 2, 0, 20, 2),
  node("bin", -1, 1, 5),
  node("sh", 4, 0, 5),
  node("big", -1, 0, 900, 3),
];

describe("layer file trees", () => {
  const tree = buildFileTree(nodes);

  it("resolves paths and depths from parent links", () => {
    expect(tree.path(3)).toBe("/etc/ssl/cert.pem");
    expect(Array.from(tree.depth)).toEqual([0, 1, 1, 2, 0, 1, 0]);
  });

  it("shows open folders, folders first by name or largest first by size", () => {
    const byName = orderTree(tree, "name");
    expect(visibleRows(byName, new Set(), null)).toEqual([4, 0, 6]);
    expect(visibleRows(byName, new Set([0]), null)).toEqual([4, 0, 2, 1, 6]);
    expect(visibleRows(orderTree(tree, "size"), new Set([0]), null)).toEqual([6, 0, 2, 1, 4]);
  });

  it("filters by path and keeps the folders above each match open", () => {
    const marks = matchTree(tree, "SSL/cert")!;
    expect(visibleRows(orderTree(tree, "name"), new Set(), marks)).toEqual([0, 2, 3]);
    expect(matchTree(tree, "  ")).toBeNull();
  });

  it("writes modes the way ls does, so access reads the same as in containers", () => {
    expect(modeString(1, 0o755)).toBe("drwxr-xr-x");
    expect(modeString(0, 0o4755)).toBe("-rwsr-xr-x");
    expect(modeString(1, 0o1777)).toBe("drwxrwxrwt");
    expect(modeString(2, 0o777)).toBe("lrwxrwxrwx");
    expect(asFileEntry(nodes[5], false)).toMatchObject({ name: "sh", kind: "file", isDir: false, size: 5, mode: "-rw-r--r--" });
  });

  it("resolves links against their folder", () => {
    expect(resolveLink("/usr/bin/python3", "python3.12")).toBe("/usr/bin/python3.12");
    expect(resolveLink("/lib/ld.so", "../usr/lib/ld-2.so")).toBe("/usr/lib/ld-2.so");
    expect(resolveLink("/a/b", "/etc/x")).toBe("/etc/x");
  });

  it("describes progress in plain words", () => {
    expect(describeProgress({ phase: "reading", done: 2, total: 7, bytes: 45e6, size: 120e6, ready: [] })).toBe("Reading layer 3 of 7 · 45 MB of 120 MB");
    expect(describeProgress({ phase: "downloading", done: 0, total: 1, bytes: 1e6, size: 4e6, ready: [] }, false)).toBe("Downloading layer · 4 MB");
    expect(describeProgress({ phase: "exporting", done: 0, total: 4, bytes: 0, size: null, ready: [] })).toBe("Exporting the image…");
  });
});
