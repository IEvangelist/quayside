import { describe, expect, it } from "vitest";
import { duration, folderName, formatSpan, heldText, imageMatches, lanes, language, library, outcomeText, readyIn, sessionLamp, sessionTitle, ticks, type SessionView, type TestContainer } from "../lib/tests";

const session = (over: Partial<SessionView> = {}): SessionView => ({
  id: "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c",
  engine: "wslc",
  lang: "java",
  version: "1.21.3",
  folder: "C:\\Users\\dev\\src\\orders",
  distro: null,
  started: 1_000_000,
  lastSeen: 1_041_000,
  ended: 1_041_000,
  outcome: "finished",
  requests: 212,
  containers: 2,
  left: 0,
  ryuk: true,
  held: 0,
  ryukHeld: false,
  released: false,
  images: ["postgres:17-alpine"],
  ...over,
});

describe("test sessions", () => {
  it("names a session by its folder, or by its library and ID", () => {
    expect(sessionTitle(session())).toBe("orders");
    expect(sessionTitle(session({ folder: "/home/dev/catalog-api/" }))).toBe("catalog-api");
    expect(sessionTitle(session({ folder: null, lang: "dotnet", id: "4b1f0e2d-7c3a" }))).toBe(".NET session 4b1f0e2d");
    expect(folderName(null)).toBeNull();
    expect(library(session({ lang: "go", version: "0.45.0" }))).toBe("Testcontainers for Go 0.45.0");
    expect(library(session({ lang: null, version: null }))).toBe("Testcontainers");
    expect(language("rust").mark).toBe("Rs");
    expect(language("elixir")).toMatchObject({ name: "Elixir", mark: "el" });
  });

  it("puts what Keep Containers holds ahead of how a session went", () => {
    expect(sessionLamp(session()).label).toBe("Finished");
    expect(sessionLamp(session({ outcome: "running" }))).toMatchObject({ label: "Running", filled: true });
    expect(sessionLamp(session({ outcome: "leftBehind" }))).toMatchObject({ label: "Left behind", tone: "warn" });
    expect(sessionLamp(session({ outcome: "cleanedUp" })).label).toBe("Cleaned up");
    expect(sessionLamp(session({ outcome: "running", held: 1 }))).toMatchObject({ label: "Kept", tone: "info" });
    expect(heldText(session({ held: 2, ryukHeld: true }))).toBe("2 removals held · Ryuk waits");
    expect(outcomeText(session({ outcome: "running", held: 1 }))).toBe("Keep Containers holds 1 removal. The tests wait until you release them.");
    expect(outcomeText(session({ outcome: "running", held: 1 }), false)).toBe("The tests are still running.");
    expect(outcomeText(session({ outcome: "leftBehind", left: 1 }))).toBe("1 container is still there after the tests ended.");
    expect(outcomeText(session({ outcome: "cleanedUp" }))).toBe("Ryuk removed what the tests left once they were done.");
  });

  it("says how long things took in a person's words", () => {
    expect(formatSpan(400)).toBe("0.4 s");
    expect(formatSpan(41_200)).toBe("41 s");
    expect(formatSpan(125_000)).toBe("2 min 5 s");
    expect(formatSpan(3_780_000)).toBe("1 h 3 min");
    expect(duration(session(), 2_000_000)).toBe(41_000);
    expect(duration(session({ ended: null }), 1_100_000), "running: until now").toBe(100_000);
  });

  it("matches a stable port's image as the backend does", () => {
    expect(imageMatches("postgres", "postgres:17-alpine")).toBe(true);
    expect(imageMatches("postgres", "docker.io/library/postgres:16")).toBe(true);
    expect(imageMatches("postgres:17-alpine", "postgres:17-alpine@sha256:abc")).toBe(true);
    expect(imageMatches("postgres:16", "postgres:17-alpine")).toBe(false);
    expect(imageMatches("postgres", "bitnami/postgresql:17")).toBe(false);
    expect(imageMatches("localhost:5000/me/api", "localhost:5000/me/api:2")).toBe(true);
  });

  it("lays each container's life out along one axis", () => {
    // A forced removal stops and removes at once, so its stop isn't a mark of its own.
    const pg: TestContainer = { id: "pg", name: "zealous_payne", image: "postgres:17-alpine", created: 1_000_000, started: 1_000_500, ready: 1_003_800, readyBy: "healthCheck", exited: 1_036_780, removed: 1_036_800, removedBy: "test" };
    const ryuk: TestContainer = { id: "r", ryuk: true, created: 1_000_000, started: 1_000_400 };
    const { from, to, lanes: out } = lanes([ryuk, pg], session({ ended: 1_041_000 }), 2_000_000);
    expect([from, to]).toEqual([1_000_000, 1_041_000]);
    const lane = out[1];
    expect(lane.marks.map((m) => m.kind)).toEqual(["created", "started", "ready", "removed"]);
    expect(lane.marks.find((m) => m.kind === "removed")!.x).toBeCloseTo(89.76, 1);
    expect(lane.stretches.map((s) => s.kind)).toEqual(["creating", "starting", "up", "stopped"]);
    expect(lane.summary).toBe("zealous_payne, postgres:17-alpine: created at 0 s, started at 0.5 s, healthy at 3.8 s, removed by the tests at 37 s.");
    expect(out[0]).toMatchObject({ name: "Ryuk", open: true });
    expect(out[0].summary).toBe("Ryuk: created at 0 s, started at 0.4 s, still there.");
    expect(readyIn(pg)).toBe(3_300);
    const stopped = lanes([{ ...pg, exited: 1_030_000 }], session(), 2_000_000).lanes[0];
    expect(stopped.marks.map((m) => m.kind)).toContain("exited");
  });

  it("marks the axis at a round step", () => {
    expect(ticks(41_000).map((t) => t.label)).toEqual(["0 s", "10 s", "20 s", "30 s", "40 s"]);
    expect(ticks(150_000).map((t) => t.label)).toEqual(["0 s", "30 s", "1 min", "1 min 30 s", "2 min", "2 min 30 s"]);
    expect(ticks(900).length).toBeLessThanOrEqual(7);
  });
});
