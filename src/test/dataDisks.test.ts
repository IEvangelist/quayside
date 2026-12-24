import { describe, expect, it } from "vitest";
import { diskUsage, gib, parseLimit } from "../components/DataDisks";
import type { DataDisk } from "../lib/api";

const GIB = 2 ** 30;
const disk = (over: Partial<DataDisk>): DataDisk =>
  ({ owner: "docker", label: "Docker Engine", distro: "Ubuntu", separate: true, path: null, fileBytes: null, usedBytes: null, freeBytes: null, limitBytes: null, running: false, support: "available", ...over }) as DataDisk;

describe("data disk limits", () => {
  it("only go up, in whole GiB, to 64 TiB", () => {
    expect(parseLimit("64", 32 * GIB)).toEqual({ bytes: 64 * GIB });
    expect(parseLimit("32", 32 * GIB)).toEqual({ error: "Enter more than 32 GiB. A limit only goes up." });
    expect(parseLimit("", 32 * GIB)).toEqual({ error: "Enter a whole number of GiB." });
    expect(parseLimit("40.5", 32 * GIB)).toEqual({ error: "Enter a whole number of GiB." });
    expect(parseLimit("-1", 0)).toEqual({ error: "Enter a whole number of GiB." });
    expect(parseLimit("65537", 32 * GIB)).toHaveProperty("error");
    expect(parseLimit("65536", 32 * GIB)).toEqual({ bytes: 65536 * GIB });
  });
});

describe("data disk rows", () => {
  it("count in GiB, as limits are set", () => {
    expect([gib(32 * GIB), gib(1.5 * GIB), gib(64 * 1024 * GIB)]).toEqual(["32 GiB", "1.5 GiB", "64.0 TiB"]);
  });

  it("say how full a running disk is and what a stopped one can grow to", () => {
    expect(diskUsage(disk({ usedBytes: 3 * GIB, freeBytes: 29 * GIB, limitBytes: 32 * GIB, running: true }))).toBe("3 GiB used of 32 GiB, 29 GiB free");
    expect(diskUsage(disk({ limitBytes: 32 * GIB }))).toBe("Can grow to 32 GiB. Start Docker Engine to see how full it is.");
    expect(diskUsage(disk({}))).toBe("Start Docker Engine to see how full it is.");
  });
});
