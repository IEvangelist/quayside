import { describe, expect, it } from "vitest";
import type { ImagePackage } from "../lib/api";
import { countTypes, packageRows, packageType } from "../lib/packages";

const pkg = (name: string, type: string, extra: Partial<ImagePackage> = {}): ImagePackage => ({ name, version: "1.0", type, licenses: ["MIT"], path: null, layer: null, purl: null, ...extra });

const list = [pkg("zod", "npm"), pkg("binary-thing", "binary"), pkg("musl", "apk"), pkg("Express", "npm", { licenses: ["Apache-2.0"] }), pkg("requests", "python"), pkg("busybox", "apk", { path: "/lib/apk/db/installed" })];

describe("image packages", () => {
  it("groups OS packages first, then languages by name, binaries last", () => {
    expect(countTypes(list).map((t) => `${t.type}:${t.count}`)).toEqual(["apk:2", "npm:2", "python:1", "binary:1"]);
    const rows = packageRows(list, "", null);
    expect(rows.map((r) => (r.kind === "group" ? `[${r.type}]` : r.pkg.name))).toEqual(["[apk]", "busybox", "musl", "[npm]", "Express", "zod", "[python]", "requests", "[binary]", "binary-thing"]);
    expect(packageType("deb")).toEqual({ label: "Debian packages (dpkg)", os: true });
    expect(packageType("something-new").label).toBe("something-new");
  });

  it("filters by type and by name, license or path", () => {
    expect(packageRows(list, "apache", null).flatMap((r) => (r.kind === "package" ? [r.pkg.name] : []))).toEqual(["Express"]);
    expect(packageRows(list, "apk/db", null).flatMap((r) => (r.kind === "package" ? [r.pkg.name] : []))).toEqual(["busybox"]);
    expect(packageRows(list, "", "npm")[0]).toEqual({ kind: "group", type: "npm", count: 2 });
    expect(packageRows(list, "nothing", null)).toEqual([]);
  });
});

