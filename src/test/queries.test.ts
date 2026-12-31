import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ContainerStats } from "../lib/api";

const stats = vi.hoisted(() => vi.fn());
vi.mock("../lib/api", async (original) => {
  const actual = await original<typeof import("../lib/api")>();
  return { ...actual, api: { ...actual.api, stats } };
});

const { recordStats, statsHistoryFor, statsQuery, statsSnapshot, subscribeStats } = await import("../lib/queries");
const { missingState } = await import("../lib/detailQueries");

const reading = (id: string, cpu = 0.1): ContainerStats =>
  ({ id, name: id, cpuPercent: cpu, memoryUsedBytes: 1024, memoryLimitBytes: 4096, netRxBytes: 10, netTxBytes: 20, pids: 1 }) as ContainerStats;

/** A reader the way a Stats tab is one: an observer of the shared query (useStats) that re-reads history on every sample (useStatsHistory). */
function reader(client: QueryClient) {
  const observer = new QueryObserver(client, { ...statsQuery("docker"), staleTime: Infinity });
  const seen: number[] = [];
  const unobserve = observer.subscribe(() => {});
  const unsubscribe = subscribeStats(() => seen.push(statsHistoryFor("docker", "abc").length));
  return { seen, stop: () => (unobserve(), unsubscribe()) };
}

describe("stats history", () => {
  beforeEach(() => {
    stats.mockReset();
    recordStats("podman", [], 0);
  });

  it("grows for every reader, whichever one's fetch ran", async () => {
    stats.mockResolvedValue([reading("abc")]);
    const client = new QueryClient();
    const a = reader(client);
    const b = reader(client);
    await vi.waitFor(() => expect(a.seen).toHaveLength(1));
    for (let i = 0; i < 2; i++) await client.refetchQueries({ queryKey: ["docker", "stats"] });

    // The query is shared, so one fetch per sample serves both.
    expect(stats).toHaveBeenCalledTimes(3);
    expect(a.seen.at(-1)).toBe(3);
    expect(b.seen.at(-1)).toBe(3);
    a.stop();
    b.stop();
  });

  it("tells readers about a sample that reads the same as the last", () => {
    const history: number[] = [];
    const unsubscribe = subscribeStats(() => history.push(statsHistoryFor("docker", "abc").length));
    const before = statsHistoryFor("docker", "abc");
    recordStats("docker", [reading("abc")], 1_000);
    recordStats("docker", [reading("abc")], 4_000);
    unsubscribe();

    expect(history).toEqual([1, 2]);
    expect(statsHistoryFor("docker", "abc")).not.toBe(before);
  });

  it("keeps the last 40 samples and starts over on another engine", () => {
    for (let i = 0; i < 45; i++) recordStats("docker", [reading("abc", i)], i * 3_000);
    const kept = statsHistoryFor("docker", "abc");
    expect(kept).toHaveLength(40);
    expect(kept[0].cpu).toBe(5);
    expect(statsHistoryFor("docker", "ab")).toBe(kept);

    expect(statsHistoryFor("podman", "abc")).toEqual([]);
    recordStats("podman", [reading("def")], 200_000);
    expect(statsHistoryFor("docker", "abc")).toEqual([]);
    expect(statsSnapshot("docker")).toEqual([]);
    expect(statsSnapshot("podman").map((s) => s.id)).toEqual(["def"]);
  });
});

describe("an item missing from a cached list", () => {
  it("is checked against a fresh list before it's called missing", async () => {
    const client = new QueryClient();
    client.setQueryData(["docker", "apps"], [], { updatedAt: 1_000 });
    const readAt = () => client.getQueryState(["docker", "apps"])!.dataUpdatedAt;
    const has = () => client.getQueryData<{ name: string }[]>(["docker", "apps"])!.some((a) => a.name === "shop");

    // The cached list predates the app: wait for the refetch rather than say it's gone.
    expect(missingState(has(), true, null, readAt())).toBe("checking");
    const checkedAt = Date.now();
    expect(missingState(has(), true, checkedAt, readAt())).toBe("checking");

    await client.fetchQuery({ queryKey: ["docker", "apps"], queryFn: async () => [{ name: "shop" }] });
    expect(missingState(has(), true, checkedAt, readAt())).toBe("present");

    await client.fetchQuery({ queryKey: ["docker", "apps"], queryFn: async () => [] });
    expect(missingState(has(), true, checkedAt, readAt())).toBe("missing");
  });

  it("waits while the list hasn't loaded", () => {
    expect(missingState(false, false, null, 0)).toBe("checking");
    expect(missingState(false, false, 5, 10)).toBe("checking");
  });
});

describe("engine events invalidating lists", () => {
  it("doesn't start a second fetch beside one in flight, and refetches once it ends", async () => {
    const { invalidateIdle } = await import("../lib/engine");
    const client = new QueryClient();
    let finish = () => {};
    const containers = vi.fn(() => (containers.mock.calls.length === 1 ? Promise.resolve([]) : new Promise<string[]>((resolve) => (finish = () => resolve([])))));
    const images = vi.fn(async () => []);
    const stop = [
      new QueryObserver(client, { queryKey: ["docker", "containers"], queryFn: containers }).subscribe(() => {}),
      new QueryObserver(client, { queryKey: ["docker", "images"], queryFn: images }).subscribe(() => {}),
    ];
    await vi.waitFor(() => expect(client.getQueryState(["docker", "images"])?.status).toBe("success"));
    await vi.waitFor(() => expect(client.getQueryState(["docker", "containers"])?.status).toBe("success"));
    // A refresh of the loaded list is under way when the event lands.
    void client.refetchQueries({ queryKey: ["docker", "containers"] });

    expect(invalidateIdle(client, "docker", ["containers", "images"])).toEqual(["containers"]);
    await vi.waitFor(() => expect(images).toHaveBeenCalledTimes(2));
    expect(containers).toHaveBeenCalledTimes(2);

    finish();
    await vi.waitFor(() => expect(client.isFetching({ queryKey: ["docker", "containers"] })).toBe(0));
    expect(invalidateIdle(client, "docker", ["containers"])).toEqual([]);
    await vi.waitFor(() => expect(containers).toHaveBeenCalledTimes(3));
    stop.forEach((s) => s());
  });
});