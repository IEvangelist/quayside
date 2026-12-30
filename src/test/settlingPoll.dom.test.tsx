// @vitest-environment jsdom
/**
 * A container that's restarting, or waiting on its health check, has the window read the containers
 * list every 2 s, since engines don't always send events for those changes: but only for its first
 * 30 s, then every 10 s, so one in a crash loop costs at most 6 lists a minute rather than 30
 * (docs/retrospectives/0.12.md, E9).
 */
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Container, ContainerState, Health } from "../lib/api";
import { containersQuery } from "../lib/queries";

let listed: { state: ContainerState; health: Health | null } = { state: "running", health: null };
const lists = vi.fn(() => Promise.resolve([container("crashing", listed)]));
vi.mock("../lib/api", async (original) => {
  const real = await original<typeof import("../lib/api")>();
  return { ...real, api: { ...real.api, containers: () => lists() } };
});

function container(name: string, over: Partial<Container>): Container {
  return { id: `${name}-id`, name, image: "busybox", command: null, state: "running", health: null, status: "", createdAt: null, ports: [], composeProject: null, composeService: null, networks: [], ...over };
}

let stop = () => {};

/** The containers list's query on `engine`, observed as the window does, with the clock faked. */
async function watch(engine: "wslc" | "docker" | "podman") {
  const client = new QueryClient();
  stop = new QueryObserver(client, containersQuery(engine)).subscribe(() => {});
  await vi.advanceTimersByTimeAsync(0);
}

/** Lists read over the next `ms`. */
async function listsOver(ms: number) {
  const before = lists.mock.calls.length;
  await vi.advanceTimersByTimeAsync(ms);
  return lists.mock.calls.length - before;
}

beforeEach(() => {
  vi.useFakeTimers();
  lists.mockClear();
});

afterEach(() => {
  stop();
  vi.useRealTimers();
});

describe("the containers list while something settles", () => {
  it("reads every 2 s for a crash loop's first 30 s, then every 10 s", async () => {
    listed = { state: "restarting", health: null };
    await watch("docker");
    expect(await listsOver(30_000)).toBeGreaterThanOrEqual(14);
    const minute = await listsOver(60_000);
    expect(minute, "a crash loop after its first 30 s").toBeLessThanOrEqual(6);
    expect(minute).toBeGreaterThanOrEqual(5);

    // Caught running between restarts, it keeps its place rather than starting over at every 2 s.
    listed = { state: "running", health: null };
    await listsOver(10_000);
    listed = { state: "restarting", health: null };
    expect(await listsOver(60_000)).toBeLessThanOrEqual(6);
  });

  it("reads quickly again for a container that settled and then restarts", async () => {
    listed = { state: "running", health: "starting" };
    await watch("wslc");
    expect(await listsOver(30_000)).toBeGreaterThanOrEqual(14);
    listed = { state: "running", health: "healthy" };
    expect(await listsOver(60_000), "settled, the list is read every 15 s").toBeLessThanOrEqual(5);
    listed = { state: "restarting", health: null };
    expect(await listsOver(30_000), "a restart after a quiet minute gets 2 s reads again").toBeGreaterThanOrEqual(8);
  });
});
