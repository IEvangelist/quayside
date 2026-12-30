import { describe, expect, it } from "vitest";
import { dispatch } from "../../demo/fixtures/handlers";
import type { CleanupItem, CleanupPlan, CleanupResult, Container, DiskUsage, Image, Volume } from "../lib/api";

const ask = async <T,>(cmd: string, args: Record<string, unknown> = {}) => (await dispatch(cmd, { engine: "docker", ...args })) as T;
const plan = (target: string) => ask<CleanupPlan>("prune_plan", { target }).then((p) => p.items);
const usage = async (kind: string) => (await ask<DiskUsage>("disk_usage")).categories.find((c) => c.kind === kind)!;
const going = (items: CleanupItem[]) => items.filter((i) => !i.keep);

// The docs screenshots and flows run the real window over these fixtures (docs/specs/retro-0.12.md, retro-cleanups).
describe("the demo's cleanups", () => {
  it("remove exactly what they listed, and Storage's numbers drop by what they freed", async () => {
    const stopped = await plan("containers");
    expect(going(stopped).map((i) => [i.name, i.sizeBytes])).toEqual([["scratchpad", 41_000]]);
    const containers = await usage("containers");
    expect(await ask<CleanupResult>("prune", { target: "containers", ids: [stopped[0].id] })).toEqual({ removed: ["scratchpad"], failed: [], kept: [], freedBytes: 41_000 });
    expect((await ask<Container[]>("containers_list")).map((c) => c.name)).not.toContain("scratchpad");
    expect(await usage("containers")).toMatchObject({ count: containers.count - 1, reclaimableBytes: (containers.reclaimableBytes ?? 0) - 41_000 });

    // With scratchpad gone, nothing uses ubuntu; a pinned image asked for alongside stays.
    const images = await plan("unusedImages");
    const unused = going(images);
    expect(unused.map((i) => i.name).sort()).toEqual(["node:22-alpine", "python:3.12-slim", expect.stringMatching(/^sha256:/), "ubuntu:24.04"]);
    const pinned = images.find((i) => i.keep?.reason === "pinned")!;
    const done = await ask<CleanupResult>("prune", { target: "unusedImages", ids: [...unused.map((i) => i.id), pinned.id] });
    expect(done.removed).toHaveLength(4);
    expect(done.kept.map((i) => i.id)).toEqual([pinned.id]);
    expect(done.freedBytes).toBe(unused.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0));
    const left = (await ask<Image[]>("images_list")).map((i) => i.id);
    expect(unused.filter((i) => left.includes(i.id))).toEqual([]);
    expect(left).toContain(pinned.id);

    const volumes = await plan("volumes");
    expect(volumes.find((v) => v.name === "scratch-home")?.keep).toEqual({ reason: "named" });
    const anonymous = going(volumes);
    expect(anonymous.map((v) => v.sizeBytes)).toEqual([44_000_000]);
    await ask("prune", { target: "volumes", ids: anonymous.map((v) => v.id) });
    expect((await ask<Volume[]>("volumes_list")).map((v) => v.name)).not.toContain(anonymous[0].name);
    expect((await usage("volumes")).reclaimableBytes).toBe(0);

    expect((await ask<CleanupResult>("prune", { target: "buildCache" })).freedBytes).toBe(1_131_000_000);
    expect((await usage("buildCache")).reclaimableBytes).toBe(0);
  });
});
