import { describe, expect, it } from "vitest";
import { formatCount } from "../lib/format";
import { dockerTakes, healthWord, tidyUpstream, usageSentence, withMirror, withMirrorMoved, withoutMirror, type MirrorHealth, type MirrorUsage, type SavedRegistry } from "../lib/mirrors";

const GCR = "https://mirror.gcr.io";
const HARBOR = "https://harbor.contoso.com/dockerhub-proxy";
const list: SavedRegistry[] = [
  { upstream: "docker.io", mirrors: [GCR, HARBOR] },
  { upstream: "ghcr.io", mirrors: ["https://harbor.contoso.com/ghcr-proxy"] },
];

describe("changing the list", () => {
  it("moves a mirror within its registry and leaves the ends alone", () => {
    expect(withMirrorMoved(list, "docker.io", HARBOR, -1)[0].mirrors).toEqual([HARBOR, GCR]);
    expect(withMirrorMoved(list, "docker.io", GCR, 1)[0].mirrors).toEqual([HARBOR, GCR]);
    expect(withMirrorMoved(list, "docker.io", GCR, -1)).toEqual(list);
    expect(withMirrorMoved(list, "docker.io", HARBOR, 1)).toEqual(list);
    expect(withMirrorMoved(list, "ghcr.io", GCR, 1)).toEqual(list);
  });

  it("adds a registry the first time it gets a mirror, and drops it with its last one", () => {
    const added = withMirror(list, "quay.io", "  https://harbor.contoso.com/quay-proxy ");
    expect(added[2]).toEqual({ upstream: "quay.io", mirrors: ["https://harbor.contoso.com/quay-proxy"] });
    expect(withMirror(list, "docker.io", "https://cache.contoso.com")[0].mirrors).toEqual([GCR, HARBOR, "https://cache.contoso.com"]);
    expect(withoutMirror(list, "ghcr.io", "https://harbor.contoso.com/ghcr-proxy").map((r) => r.upstream)).toEqual(["docker.io"]);
  });

  it("reads Docker Hub's other names as docker.io, and a pasted address as its host", () => {
    expect(tidyUpstream("https://index.docker.io/v1/")).toBe("docker.io");
    expect(tidyUpstream("registry-1.docker.io")).toBe("docker.io");
    expect(tidyUpstream(" HTTPS://GHCR.io/ ")).toBe("ghcr.io");
    expect(tidyUpstream("")).toBe("");
  });

  it("gives Docker Engine only Docker Hub mirrors at a registry's root", () => {
    expect(dockerTakes({ upstream: "docker.io" }, { namespace: null })).toBe(true);
    expect(dockerTakes({ upstream: "docker.io" }, { namespace: "dockerhub-proxy" })).toBe(false);
    expect(dockerTakes({ upstream: "ghcr.io" }, { namespace: null })).toBe(false);
  });
});

describe("words", () => {
  const none: MirrorUsage = { served: 0, passed: 0, lastServedMs: null, problem: null, problemMs: null, skippedUntilMs: null };
  const now = Date.UTC(2026, 11, 21, 16, 30);
  const ago = () => "2 min. ago";

  it("says a skipped mirror is skipped before what it served", () => {
    const skipped = usageSentence({ ...none, served: 40, lastServedMs: now - 60_000, problem: "Couldn't connect to cache.contoso.com.", skippedUntilMs: now + 7 * 60_000 }, now, ago);
    expect(skipped).toMatch(/^Skipped until .+: Couldn't connect to cache\.contoso\.com\.$/);
    expect(usageSentence({ ...none, problem: "Couldn't connect.", skippedUntilMs: now - 1 }, now, ago)).toBeNull();
  });

  it("counts reads, one or many, and says nothing before the first", () => {
    expect(usageSentence({ ...none, served: 1, lastServedMs: now - 120_000 }, now, ago)).toBe("Served 1 read for Quayside, the last 2 min. ago.");
    expect(usageSentence({ ...none, served: 1214 }, now, ago)).toBe(`Served ${formatCount(1214)} reads for Quayside.`);
    expect(usageSentence(none, now, ago)).toBeNull();
  });

  it("names a lamp for what went wrong", () => {
    const health = (more: Partial<MirrorHealth>): MirrorHealth => ({ url: GCR, upstream: "docker.io", health: "ok", summary: "", latencyMs: 12, tls: true, checkedMs: now, ...more });
    expect(healthWord(undefined)).toBe("Checking");
    expect(healthWord(health({}))).toBe("Reachable");
    expect(healthWord(health({ health: "warn", tls: false }))).toBe("Plain HTTP");
    expect(healthWord(health({ health: "warn" }))).toBe("Warning");
    expect(healthWord(health({ health: "down", latencyMs: null, tls: null }))).toBe("Can't connect");
    expect(healthWord(health({ health: "down" }))).toBe("Not working");
  });
});
