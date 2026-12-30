import { describe, expect, it } from "vitest";
import { formatLocale } from "../lib/locale";
import { byDay, changedBefore, gapLabel, isChange, isProblem, matches, shape, took, type TimelineActor, type TimelineEntry, type TimelineRow } from "../lib/timeline";

const MIN = 60_000;
/** Monday, December 21, 2026, 10:30 AM in Chicago, as the flows' clock. */
const NOW = Date.parse("2026-12-21T16:30:00Z");
const YOU: TimelineActor = { kind: "you" };
const ENGINE: TimelineActor = { kind: "engine" };

const at = (minutesAgo: number) => NOW - minutesAgo * MIN;
const e = (minutesAgo: number, over: Partial<TimelineEntry>): TimelineEntry => ({ at: at(minutesAgo), kind: "start", by: ENGINE, title: "Started", ...over });
/** A crash of worker's container: out of memory, killed, then the restart policy starts it again. */
const crash = (minutesAgo: number): TimelineEntry[] => [
  e(minutesAgo - 0.2, { kind: "start", title: "Started", container: "shop-worker-1", outcome: "ok" }),
  e(minutesAgo, { kind: "die", title: "Killed (exit code 137)", container: "shop-worker-1", outcome: "warn", detail: { exitCode: 137 } }),
  e(minutesAgo + 0.01, { kind: "oom", title: "Ran out of memory", container: "shop-worker-1", outcome: "failed" }),
];
const titles = (rows: TimelineRow[]) => rows.map((r) => (r.kind === "entry" ? r.entry.title : r.kind === "loop" ? `loop of ${r.crashes}` : "gap"));

describe("shaping a timeline", () => {
  it("folds the engine events an action set off under it, but only while the action is loaded", () => {
    const apply = e(10, { kind: "apply", by: YOU, title: "Recreated worker", id: "a1" });
    const events = [e(9.9, { cause: "a1", container: "shop-worker-1" }), e(9.95, { kind: "create", title: "Created", cause: "a1", container: "shop-worker-1" })];
    const rows = shape([...events, apply]);
    expect(titles(rows)).toEqual(["Recreated worker"]);
    expect(rows[0].kind === "entry" && rows[0].children).toEqual(events);
    // On a page without the action, its events stand on their own.
    expect(titles(shape(events))).toEqual(["Started", "Created"]);
  });

  it("folds three or more crashes of one container into a loop, out-of-memory entries included", () => {
    const rows = shape([...crash(5), ...crash(8), ...crash(11), e(30, { kind: "edit", by: YOU, title: "Edited compose.yaml" })]);
    expect(titles(rows)).toEqual(["loop of 3", "Edited compose.yaml"]);
    const loop = rows[0];
    expect(loop.kind === "loop" && [loop.container, loop.entries.length, loop.at, loop.from]).toEqual(["shop-worker-1", 9, at(4.8), at(11.01)]);
  });

  it("leaves two crashes as they are, and breaks a loop at another container or after 30 minutes", () => {
    expect(titles(shape([...crash(5), ...crash(8)]))).not.toContain("loop of 2");
    const other = e(6, { kind: "die", title: "Exited with code 1", container: "shop-api-1", outcome: "failed" });
    expect(titles(shape([...crash(5), other, ...crash(8), ...crash(11)]))[0]).toBe("Started");
    expect(titles(shape([...crash(5), ...crash(30), ...crash(60)]))).not.toContain("loop of 3");
  });

  it("marks a stretch when recording was off among the entries it falls between", () => {
    const periods = [
      { from: at(600), to: at(500) },
      { from: at(100), to: null },
    ];
    expect(titles(shape([e(50, {}), e(550, { title: "Old" })], periods))).toEqual(["Started", "gap", "Old"]);
    // Nothing older than the gap is loaded yet, so it waits for Show Older.
    expect(titles(shape([e(50, {})], periods))).toEqual(["Started"]);
  });

  it("gives a row the same key with or without a filter, so a link to it still finds it", () => {
    const entries = [e(1, { kind: "health", title: "Became unhealthy", outcome: "failed", detail: { health: "unhealthy" } }), e(3, { kind: "apply", by: YOU, title: "Recreated api", id: "a2" })];
    const key = (rows: TimelineRow[], title: string) => rows.find((r) => r.kind === "entry" && r.entry.title === title)?.key;
    expect(key(shape(entries.filter((x) => isChange(x))), "Recreated api")).toBe(key(shape(entries), "Recreated api"));
  });
});

describe("what changed before a problem", () => {
  const apply = e(29, { kind: "apply", by: YOU, title: "Recreated worker", id: "a1" });
  const started = e(28.9, { cause: "a1", by: YOU, container: "shop-worker-1" });

  it("points an engine event an action set off at the action", () => {
    expect(changedBefore({ at: at(27) }, [started, apply])).toBe(apply);
  });

  it("skips what the engine did on its own and anything past two hours", () => {
    const restart = e(20, { container: "shop-worker-1" });
    expect(changedBefore({ at: at(10) }, [restart, started, apply])).toBe(apply);
    expect(changedBefore({ at: at(-100) }, [apply])).toBeNull();
  });

  it("counts what an agent or Watch did, but not what failed", () => {
    const stopped = e(15, { kind: "die", by: { kind: "agent", name: "GitHub Copilot CLI" }, title: "Stopped (exit code 143)", outcome: "ok" });
    const failed = e(12, { kind: "apply", by: YOU, title: "Apply Changes failed", outcome: "failed" });
    expect(changedBefore({ at: at(5) }, [failed, stopped, apply])).toBe(stopped);
  });
});

describe("filters", () => {
  const unhealthy = e(1, { kind: "health", title: "Became unhealthy", outcome: "failed", detail: { health: "unhealthy" }, container: "shop-api-1", service: "api" });
  const edit = e(2, { kind: "edit", by: { kind: "agent", name: "GitHub Copilot CLI" }, title: "Edited compose.yaml", detail: { file: "C:\\src\\shop\\compose.yaml" } });
  const started = e(3, {});

  it("sorts entries into changes and problems", () => {
    expect([unhealthy, edit, started].map((x) => [isChange(x), isProblem(x)])).toEqual([
      [false, true],
      [true, false],
      [false, false],
    ]);
  });

  it("finds entries by title, service, who did it or file", () => {
    expect([unhealthy, edit, started].filter((x) => matches(x, "all", "copilot"))).toEqual([edit]);
    expect([unhealthy, edit, started].filter((x) => matches(x, "all", "API"))).toEqual([unhealthy]);
    expect([unhealthy, edit, started].filter((x) => matches(x, "changes", "compose.yaml"))).toEqual([edit]);
    expect([unhealthy, edit, started].filter((x) => matches(x, "problems", ""))).toEqual([unhealthy]);
  });
});

describe("time", () => {
  it("says how long an action took and how long before a problem a change came", () => {
    expect([took(840), took(3_800), took(251_400), took(120_000)]).toEqual(["840 ms", "3.8 s", "4 min 11 s", "2 min"]);
    expect([gapLabel(40_000), gapLabel(2 * MIN), gapLabel(5 * 60 * MIN), gapLabel(3 * 24 * 60 * MIN)]).toEqual(["40 s", "2 min", "5 h", "3 days"]);
  });

  it("groups rows under Today, Yesterday and the date", () => {
    // Local noon, so the days come out the same in every time zone.
    const noon = new Date(2026, 11, 21, 12).getTime();
    const hoursAgo = (h: number) => ({ ...e(0, {}), at: noon - h * 60 * MIN });
    const rows = shape([hoursAgo(1), hoursAgo(24), hoursAgo(24 * 9)]);
    const date = new Date(noon - 9 * 24 * 60 * MIN).toLocaleDateString(formatLocale(), { weekday: "long", month: "long", day: "numeric" });
    expect(byDay(rows, noon).map((d) => d.day)).toEqual(["Today", "Yesterday", date]);
  });
});
