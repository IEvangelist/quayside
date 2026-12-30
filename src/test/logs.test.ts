import { describe, expect, it } from "vitest";
import type { LogLine } from "../lib/api";
import {
  ansiColor,
  ansiProps,
  contrastRatio,
  entryJson,
  entryMatcher,
  entryText,
  formatName,
  formatSummary,
  mergeEntries,
  nextError,
  segments,
  viewEntries,
  type LevelFilter,
  type LogEntry,
  type LogFilters,
} from "../lib/logs";

const line = (timestamp: string | null, text: string, extra: Partial<LogLine> = {}): LogLine => ({ stream: "stdout", timestamp, text, ...extra });
const ts = (s: number, fraction = "") => `2026-12-18T10:00:${String(s).padStart(2, "0")}${fraction}Z`;

function ids() {
  let n = 0;
  return () => ++n;
}

const texts = (entries: LogEntry[]) => entries.map((e) => [e.line.text, ...e.more.map((m) => m.text)].join(" / "));

describe("mergeEntries", () => {
  it("restores write order across stdout and stderr batches, even with uneven fractional seconds", () => {
    const next = ids();
    const stdout = [line(ts(20, ".5"), "a"), line(ts(21, ".25"), "c")];
    const stderr = [line(ts(20, ".75"), "b", { stream: "stderr" })];
    const first = mergeEntries([], stdout, "c1", 100, next);
    expect(texts(mergeEntries(first.entries, stderr, "c1", 100, next).entries)).toEqual(["a", "b", "c"]);
  });

  it("folds continuations into the latest entry from the same stream, even from a later batch", () => {
    const next = ids();
    let { entries } = mergeEntries([], [line(ts(1), "ERROR boom", { level: "error" }), line(ts(1), "  at A()", { cont: true })], "c1", 100, next);
    // stderr interleaves, then more frames arrive for the stdout entry.
    ({ entries } = mergeEntries(entries, [line(ts(2), "warn on stderr", { stream: "stderr" })], "c1", 100, next));
    const before = entries[0];
    ({ entries } = mergeEntries(entries, [line(ts(1), "  at B()", { cont: true })], "c1", 100, next));
    expect(texts(entries)).toEqual(["ERROR boom /   at A() /   at B()", "warn on stderr"]);
    expect(before.more).toHaveLength(1);
    expect(entries[0]).not.toBe(before);
    expect(entries[0].id).toBe(before.id);
  });

  it("keeps sources apart and interleaves them by time", () => {
    const next = ids();
    let { entries } = mergeEntries([], [line(ts(1), "api 1"), line(ts(3), "api 3")], "api", 100, next);
    ({ entries } = mergeEntries(entries, [line(ts(2), "db 2"), line(ts(4), "db 4"), line(ts(4), "  at db()", { cont: true })], "db", 100, next));
    ({ entries } = mergeEntries(entries, [line(ts(5), "  at api()", { cont: true })], "api", 100, next));
    expect(texts(entries)).toEqual(["api 1", "db 2", "api 3 /   at api()", "db 4 /   at db()"]);
  });

  it("starts an entry when a continuation has nothing to join, and keeps untimed lines in place", () => {
    const { entries } = mergeEntries([], [line(null, "  at orphan()", { cont: true }), line(ts(1), "x"), line(null, "y")], "c1", 100, ids());
    expect(texts(entries)).toEqual(["  at orphan()", "x", "y"]);
  });

  it("caps at the newest entries and counts the lines that fell off", () => {
    const batch = [line(ts(1), "0"), line(ts(1), "  0b", { cont: true }), ...[1, 2, 3, 4].map((i) => line(ts(1 + i), String(i)))];
    const { entries, trimmed } = mergeEntries([], batch, "c1", 3, ids());
    expect(texts(entries)).toEqual(["2", "3", "4"]);
    expect(trimmed).toBe(3);
  });
});

describe("viewEntries", () => {
  const next = ids();
  const { entries } = mergeEntries(
    [],
    [
      line(ts(1), '{"level":"error","msg":"payment failed","order":"7"}', { level: "error", format: "json", flavor: "pino", message: "payment failed", fields: [["order", "7"]] }),
      line(ts(2), "plain text"),
      line(ts(3), "WARN low disk", { level: "warn" }),
      line(ts(4), "fatal crash", { level: "fatal" }),
      line(ts(5), "debug detail", { level: "debug" }),
      line(ts(6), '{"level":"info","msg":"ok","order":"8"}', { level: "info", format: "json", flavor: "pino", message: "ok", fields: [["order", "8"]] }),
    ],
    "c1",
    100,
    next,
  );
  const filters = (f: Partial<LogFilters>): LogFilters => ({ match: null, levels: new Set(), hidden: new Set(), ...f });
  const shownTexts = (f: Partial<LogFilters>) => viewEntries(entries, filters(f)).shown.map((e) => e.line.message ?? e.line.text);

  it("counts levels and shows everything, unleveled lines included, with no level picked", () => {
    const view = viewEntries(entries, filters({}));
    expect(view.counts).toEqual({ errors: 2, warnings: 1, info: 1, debug: 1 });
    expect(view.shown).toHaveLength(6);
    expect([...view.formats]).toEqual([["json:pino", 2]]);
    expect(view.anyLevel && view.anyExpandable).toBe(true);
  });

  it("filters by any mix of levels", () => {
    expect(shownTexts({ levels: new Set<LevelFilter>(["errors"]) })).toEqual(["payment failed", "fatal crash"]);
    expect(shownTexts({ levels: new Set<LevelFilter>(["warnings", "debug"]) })).toEqual(["WARN low disk", "debug detail"]);
  });

  it("shows what the query matched, and counts levels within it", () => {
    const disk = (e: LogEntry) => e.line.text.includes("disk") || e.line.text.includes("crash");
    expect(shownTexts({ match: disk })).toEqual(["WARN low disk", "fatal crash"]);
    expect(viewEntries(entries, filters({ match: disk })).counts).toEqual({ errors: 1, warnings: 1, info: 0, debug: 0 });
    expect(shownTexts({ match: disk, levels: new Set<LevelFilter>(["warnings"]) })).toEqual(["WARN low disk"]);
  });

  it("hides sources", () => {
    expect(shownTexts({ hidden: new Set(["c1"]) })).toEqual([]);
  });

  it("jumps between errors in both directions, wrapping around", () => {
    const { shown } = viewEntries(entries, filters({}));
    expect(nextError(shown, -1, 1)).toBe(0);
    expect(nextError(shown, 0, 1)).toBe(3);
    expect(nextError(shown, 3, 1)).toBe(0);
    expect(nextError(shown, shown.length, -1)).toBe(3);
    expect(nextError(shown, 0, -1)).toBe(3);
    expect(nextError(viewEntries(entries, filters({ levels: new Set<LevelFilter>(["info"]) })).shown, -1, 1)).toBe(-1);
  });
});

describe("entryMatcher", () => {
  // The backend numbers each line (`seq`) and answers a query with a bitmap of the lines it held.
  const set = (base: number, through: number, matching: number[]) => {
    const bits = new Uint8Array(Math.ceil((through - base + 1) / 8));
    for (const s of matching) bits[(s - base) >> 3] |= 1 << ((s - base) & 7);
    return { base, through, bits };
  };

  it("reads held lines from the bitmap and later lines from their own mark", () => {
    const next = ids();
    const { entries } = mergeEntries(
      [],
      [line(ts(1), "a", { seq: 3 }), line(ts(2), "b", { seq: 4 }), line(ts(3), "c", { seq: 10, q: true }), line(ts(4), "d", { seq: 11, q: false }), line(ts(5), "e")],
      "c1",
      100,
      next,
    );
    const matches = entryMatcher(set(3, 9, [4]));
    expect(entries.map(matches)).toEqual([false, true, true, false, false]);
  });

  it("lets a later stack trace line change whether its entry matches", () => {
    const next = ids();
    let { entries } = mergeEntries([], [line(ts(1), "Unhandled exception", { seq: 20, q: false })], "c1", 100, next);
    const matches = entryMatcher(set(1, 19, []));
    expect(matches(entries[0])).toBe(false);
    // `timeout` was only in the trace: the line that completed it says the entry matches now.
    ({ entries } = mergeEntries(entries, [line(ts(1), "  at Timeout.check()", { seq: 21, cont: true, q: true })], "c1", 100, next));
    expect(entries[0].flip).toEqual({ seq: 21, q: true });
    expect(matches(entries[0])).toBe(true);
    // A query set after the trace arrived answers from its bitmap, which covers the trace line.
    expect(entryMatcher(set(20, 21, []))(entries[0])).toBe(false);
  });
});

describe("log formats", () => {
  it("names the main format and lists the rest, in the window's words", () => {
    const summary = formatSummary(
      new Map([
        ["text:.NET", 3],
        ["json:Serilog", 40],
      ]),
      String,
    );
    expect(summary).toEqual({ label: "JSON · Serilog + 1 more", detail: "JSON · Serilog: 40 entries\nText · .NET: 3 entries" });
    expect(formatSummary(new Map(), String)).toBeNull();
  });

  it("keeps a line's format as a key no language changes", () => {
    const [plain, dotnet, json] = mergeEntries([], [line(ts(1), "hi"), line(ts(2), "info: Started", { flavor: ".NET" }), line(ts(3), "{}", { format: "json" })], "c", 10, ids()).entries;
    expect([plain.format, dotnet.format, json.format]).toEqual([null, "text:.NET", "json"]);
    expect(formatName("logfmt")).toBe("logfmt");
  });

  it("copies structured entries as JSON", () => {
    const [json] = mergeEntries([], [line(ts(1), '{"msg":"hi","n":1}', { format: "json", message: "hi" })], "c", 10, ids()).entries;
    expect(JSON.parse(entryJson(json))).toEqual({ msg: "hi", n: 1 });
    const [logfmt] = mergeEntries(
      [],
      [line(ts(1), "level=warn msg=slow ms=900", { level: "warn", format: "logfmt", message: "slow", fields: [["ms", "900"]] }), line(ts(1), "  more", { cont: true })],
      "c",
      10,
      ids(),
    ).entries;
    expect(JSON.parse(entryJson(logfmt))).toEqual({ timestamp: ts(1), level: "warn", message: "slow", ms: "900", lines: ["  more"] });
    expect(entryText(logfmt, true)).toBe(`${ts(1)} level=warn msg=slow ms=900\n  more`);
  });
});

describe("ANSI rendering", () => {
  it("splits text at style edges and the query's words", () => {
    const red = { s: 0, e: 5, fg: 1 };
    expect(segments("error: disk full", [red], ["DISK"])).toEqual([
      { text: "error", style: red, match: false },
      { text: ": ", style: undefined, match: false },
      { text: "disk", style: undefined, match: true },
      { text: " full", style: undefined, match: false },
    ]);
    expect(segments("plain", undefined, [])).toEqual([{ text: "plain", match: false }]);
    // A match inside a styled run keeps the style on both halves.
    expect(segments("abcdef", [{ s: 0, e: 6, a: 1 }], ["cd"]).map((s) => [s.text, !!s.style, s.match])).toEqual([
      ["ab", true, false],
      ["cd", true, true],
      ["ef", true, false],
    ]);
    // Every word the query looks for is marked.
    expect(segments("timeout after retry", undefined, ["retry", "timeout"]).filter((s) => s.match).map((s) => s.text)).toEqual(["timeout", "retry"]);
  });

  it("maps the 16 colors to theme tokens and keeps the rest readable in both themes", () => {
    expect(ansiColor(1)).toBe("var(--ansi-1)");
    expect(ansiColor(15)).toBe("var(--ansi-15)");
    expect(ansiColor(undefined)).toBeUndefined();
    expect(ansiColor("not a color")).toBeUndefined();
    const parts = (css: string | undefined) => /^light-dark\(#(\w{6}), #(\w{6})\)$/.exec(css ?? "")?.slice(1).map((h) => [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)));
    for (const color of [16, 196, 244, 208, 226, 231, 232, 255, "#ffd700", "#010203"]) {
      const [light, dark] = parts(ansiColor(color))!;
      expect(contrastRatio(light, [255, 255, 255])).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(dark, [0x27, 0x22, 0x1d])).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("turns attributes into classes, tints backgrounds and swaps colors for inverse", () => {
    expect(ansiProps({ s: 0, e: 1, fg: 2, a: 1 | 8 })).toEqual({ className: "ansi-b ansi-u", style: { color: "var(--ansi-2)" } });
    expect(ansiProps({ s: 0, e: 1, bg: 4 })).toEqual({ style: { background: "color-mix(in oklab, var(--ansi-4) 28%, transparent)" } });
    expect(ansiProps({ s: 0, e: 1, fg: 3, a: 16 })).toEqual({ style: { color: "var(--surface-2)", background: "var(--ansi-3)" } });
    expect(ansiProps({ s: 0, e: 1, a: 2 })).toEqual({ className: "ansi-d" });
  });
});
