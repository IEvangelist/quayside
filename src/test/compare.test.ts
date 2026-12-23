import { describe, expect, it } from "vitest";
import type { CompareRow, PackageChange } from "../lib/api";
import { compareHref, describeWhat, imageReference, listItems, packageGroups, parseCompareRef, sizeChange, WHAT } from "../lib/compare";

const row = (path: string, change: number, what = 0): CompareRow => [path, change, 0, 1, 2, 0o644, 0o644, 0, 0, what, "", ""];

describe("image references", () => {
  it("never names an untagged image by its bare repository, which the engine reads as :latest", () => {
    const image = { id: "sha256:20e7ae1d17c7", repository: "mcr.microsoft.com/azurelinux/base/core", sizeBytes: null, createdAt: null, containers: null };
    expect(imageReference({ ...image, tag: null })).toBeNull();
    expect(imageReference({ ...image, tag: "3.0" })).toBe("mcr.microsoft.com/azurelinux/base/core:3.0");
  });
});

describe("comparing images", () => {
  it("names local and registry images in the URL and reads them back", () => {
    const href = compareHref({ kind: "local", ref: "sha256:abc" }, { kind: "remote", ref: "node:22-slim", platform: "linux/arm64" });
    const params = new URL(href, "http://x").searchParams;
    expect(href.startsWith("/images/compare?")).toBe(true);
    expect(parseCompareRef(params.get("a"), params.get("ap"))).toEqual({ kind: "local", ref: "sha256:abc" });
    expect(parseCompareRef(params.get("b"), params.get("bp"))).toEqual({ kind: "remote", ref: "node:22-slim", platform: "linux/arm64" });
    expect(parseCompareRef("remote:", null)).toBeNull();
    expect(parseCompareRef("  ", null)).toBeNull();
  });

  it("groups rows under their folder and filters by change and path", () => {
    const rows = [row("/srv", 1), row("/app/a.js", 2, WHAT.content), row("/app/b.js", 1), row("/etc/motd", 3)];
    const shown = (items: ReturnType<typeof listItems>) => items.map((i) => (i.kind === "folder" ? `${i.folder} (${i.count})` : rows[i.row][0]));
    expect(shown(listItems(rows, "all", ""))).toEqual(["/ (1)", "/srv", "/app (2)", "/app/a.js", "/app/b.js", "/etc (1)", "/etc/motd"]);
    expect(shown(listItems(rows, "added", ""))).toEqual(["/ (1)", "/srv", "/app (1)", "/app/b.js"]);
    expect(shown(listItems(rows, "all", "APP/A"))).toEqual(["/app (1)", "/app/a.js"]);
    expect(listItems(rows, "removed", "app")).toEqual([]);
  });

  it("groups package differences by type, OS packages first, and filters them", () => {
    const pkg = (type: string, name: string, a: string | null, b: string | null): PackageChange => ({ type, name, a, b });
    const changes = [pkg("npm", "zod", null, "3.24.1"), pkg("npm", "Express", "4.21.1", "4.21.2"), pkg("binary", "node", "22.20.0", "22.21.1"), pkg("apk", "musl", "1.2.5-r9", null)];
    const shown = (groups: ReturnType<typeof packageGroups>) => groups.map((g) => `${g.type}: ${g.changes.map((c) => c.name).join(", ")}`);
    expect(shown(packageGroups(changes, "all", ""))).toEqual(["apk: musl", "npm: Express, zod", "binary: node"]);
    expect(shown(packageGroups(changes, "added", ""))).toEqual(["npm: zod"]);
    expect(shown(packageGroups(changes, "changed", "4.21"))).toEqual(["npm: Express"]);
    expect(packageGroups(changes, "removed", "zod")).toEqual([]);
  });

  it("says what changed in plain words", () => {    expect(describeWhat(WHAT.content | WHAT.size)).toBe("content");
    expect(describeWhat(WHAT.size | WHAT.mode | WHAT.owner)).toBe("size, permissions and owner");
    expect(describeWhat(WHAT.link)).toBe("link target");
    const bytes = (n: number) => `${n} B`;
    expect([sizeChange(10, 30, bytes), sizeChange(30, 10, bytes), sizeChange(5, 5, bytes)]).toEqual(["+20 B", "−20 B", "same size"]);
  });
});
