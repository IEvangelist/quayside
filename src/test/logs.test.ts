import * as fc from "fast-check";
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
  LogBuffer,
  segments,
  type LevelFilter,
  type LogEntry,
  type LogFilters,
} from "../lib/logs";

const line = (timestamp: string | null, text: string, extra: Partial<LogLine> = {}): LogLine => ({ stream: "stdout", timestamp, text, ...extra });
const ts = (s: number, fraction = "") => `2026-12-18T10:00:${String(s).padStart(2, "0")}${fraction}Z`;
const gap = (timestamp: string | null, skipped: number): LogLine => ({ stream: "stdout", timestamp, text: "", skipped });

const texts = (entries: LogEntry[]) => entries.map((e) => (e.skipped ? `[${e.skipped} skipped]` : [e.line.text, ...e.more.map((m) => m.text)].join(" / ")));

/** A buffer that has taken each batch in turn, as a Logs tab does. */
function fed(max: number, ...batches: [LogLine[], string][]) {
  const buffer = new LogBuffer(max);
  for (const [batch, source] of batches) buffer.add(batch, source);
  return buffer;
}

const filters = (f: Partial<LogFilters>): LogFilters => ({ match: null, levels: new Set(), hidden: new Set(), ...f });

describe("LogBuffer: what it holds", () => {
  it("restores write order across stdout and stderr batches, even with uneven fractional seconds", () => {
    const stdout = [line(ts(20, ".5"), "a"), line(ts(21, ".25"), "c")];
    const stderr = [line(ts(20, ".75"), "b", { stream: "stderr" })];
    expect(texts(fed(100, [stdout, "c1"], [stderr, "c1"]).entries())).toEqual(["a", "b", "c"]);
  });

  it("folds continuations into the latest entry from the same stream, even from a later batch", () => {
    const buffer = fed(100, [[line(ts(1), "ERROR boom", { level: "error" }), line(ts(1), "  at A()", { cont: true })], "c1"], [[line(ts(2), "warn on stderr", { stream: "stderr" })], "c1"]);
    const [before] = buffer.entries();
    buffer.add([line(ts(1), "  at B()", { cont: true })], "c1");
    expect(texts(buffer.entries())).toEqual(["ERROR boom /   at A() /   at B()", "warn on stderr"]);
    // A new object with the same id, so the row showing it renders again and keeps its state.
    expect(before.more).toHaveLength(1);
    expect(buffer.entries()[0]).not.toBe(before);
    expect(buffer.entries()[0].id).toBe(before.id);
  });

  it("keeps sources apart and interleaves them by time", () => {
    const buffer = fed(
      100,
      [[line(ts(1), "api 1"), line(ts(3), "api 3")], "api"],
      [[line(ts(2), "db 2"), line(ts(4), "db 4"), line(ts(4), "  at db()", { cont: true })], "db"],
      [[line(ts(5), "  at api()", { cont: true })], "api"],
    );
    expect(texts(buffer.entries())).toEqual(["api 1", "db 2", "api 3 /   at api()", "db 4 /   at db()"]);
  });

  it("starts an entry when a continuation has nothing to join, and keeps untimed lines in place", () => {
    expect(texts(fed(100, [[line(null, "  at orphan()", { cont: true }), line(ts(1), "x"), line(null, "y")], "c1"]).entries())).toEqual(["  at orphan()", "x", "y"]);
  });

  it("caps at the newest entries and counts the lines that fell off", () => {
    const buffer = fed(3, [[line(ts(1), "0"), line(ts(1), "  0b", { cont: true }), ...[1, 2, 3, 4].map((i) => line(ts(1 + i), String(i)))], "c1"]);
    expect(texts(buffer.entries())).toEqual(["2", "3", "4"]);
    expect(buffer.trimmed).toBe(3);
    // Lowering the cap drops more at once.
    buffer.setMax(1);
    expect(texts(buffer.entries())).toEqual(["4"]);
    expect(buffer.trimmed).toBe(5);
  });

  it("keeps a stack trace from joining an entry from before lines the follow skipped", () => {
    const buffer = fed(100, [[line(ts(1), "Unhandled exception", { stream: "stderr", level: "error" })], "c1"]);
    buffer.add([gap(ts(3), 12_345), line(ts(4), "  at Worker.run()", { stream: "stderr", cont: true }), line(ts(4), "INFO ok")], "c1");
    buffer.add([line(ts(5), "  at Worker.next()", { stream: "stderr", cont: true })], "c1");
    expect(texts(buffer.entries())).toEqual(["Unhandled exception", "[12345 skipped]", "  at Worker.run() /   at Worker.next()", "INFO ok"]);
    // Another source's gap doesn't stand between a source and its own entries.
    buffer.add([gap(ts(6), 7)], "c2");
    buffer.add([line(ts(7), "  at Worker.last()", { stream: "stderr", cont: true })], "c1");
    expect(texts(buffer.entries()).at(-1)).toBe("[7 skipped]");
    expect(buffer.entries()[2].more.map((m) => m.text)).toEqual(["  at Worker.next()", "  at Worker.last()"]);
  });
});

describe("LogBuffer: what it shows", () => {
  const sample = [
    line(ts(1), '{"level":"error","msg":"payment failed","order":"7"}', { level: "error", format: "json", flavor: "pino", message: "payment failed", fields: [["order", "7"]] }),
    line(ts(2), "plain text"),
    line(ts(3), "WARN low disk", { level: "warn" }),
    line(ts(4), "fatal crash", { level: "fatal" }),
    line(ts(5), "debug detail", { level: "debug" }),
    line(ts(6), '{"level":"info","msg":"ok","order":"8"}', { level: "info", format: "json", flavor: "pino", message: "ok", fields: [["order", "8"]] }),
  ];
  const shownTexts = (f: Partial<LogFilters>) => {
    const buffer = fed(100, [sample, "c1"]);
    buffer.setFilters(filters(f));
    return buffer.shown().map((e) => e.line.message ?? e.line.text);
  };

  it("counts levels and shows everything, unleveled lines included, with no level picked", () => {
    const buffer = fed(100, [sample, "c1"]);
    expect(buffer.counts).toEqual({ errors: 2, warnings: 1, info: 1, debug: 1 });
    expect(buffer.length).toBe(6);
    expect([...buffer.formats]).toEqual([["json:pino", 2]]);
    expect(buffer.anyLevel && buffer.anyExpandable).toBe(true);
  });

  it("filters by any mix of levels", () => {
    expect(shownTexts({ levels: new Set<LevelFilter>(["errors"]) })).toEqual(["payment failed", "fatal crash"]);
    expect(shownTexts({ levels: new Set<LevelFilter>(["warnings", "debug"]) })).toEqual(["WARN low disk", "debug detail"]);
  });

  it("shows what the query matched, and counts levels within it", () => {
    const disk = (e: LogEntry) => e.line.text.includes("disk") || e.line.text.includes("crash");
    expect(shownTexts({ match: disk })).toEqual(["WARN low disk", "fatal crash"]);
    const buffer = fed(100, [sample, "c1"]);
    buffer.setFilters(filters({ match: disk }));
    expect(buffer.counts).toEqual({ errors: 1, warnings: 1, info: 0, debug: 0 });
    expect(shownTexts({ match: disk, levels: new Set<LevelFilter>(["warnings"]) })).toEqual(["WARN low disk"]);
  });

  it("hides sources", () => {
    expect(shownTexts({ hidden: new Set(["c1"]) })).toEqual([]);
  });

  it("jumps between errors in both directions, wrapping around", () => {
    const buffer = fed(100, [sample, "c1"]);
    expect(buffer.nextError(-1, 1)).toBe(0);
    expect(buffer.nextError(0, 1)).toBe(3);
    expect(buffer.nextError(3, 1)).toBe(0);
    expect(buffer.nextError(buffer.length, -1)).toBe(3);
    expect(buffer.nextError(0, -1)).toBe(3);
    expect([buffer.errorRank(3), buffer.errorRank(2)]).toEqual([1, -1]);
    buffer.setFilters(filters({ levels: new Set<LevelFilter>(["info"]) }));
    expect(buffer.nextError(-1, 1)).toBe(-1);
  });

  it("shows where lines were skipped whatever the filters, and counts them apart from lines", () => {
    const buffer = fed(100, [[line(ts(1), "ERROR first", { level: "error" }), gap(ts(2), 5_000), line(ts(3), "INFO after", { level: "info" })], "c1"]);
    expect(texts(buffer.shown())).toEqual(["ERROR first", "[5000 skipped]", "INFO after"]);
    expect([buffer.lines, buffer.total, buffer.skipped]).toEqual([2, 2, 5_000]);
    buffer.setFilters(filters({ levels: new Set<LevelFilter>(["errors"]), match: (e) => e.line.text.includes("ERROR") }));
    expect(texts(buffer.shown())).toEqual(["ERROR first", "[5000 skipped]"]);
    expect(buffer.lines).toBe(1);
    // A hidden source's gaps go with its lines.
    buffer.setFilters(filters({ hidden: new Set(["c1"]) }));
    expect(buffer.length).toBe(0);
  });

  it("drops the oldest rows past the cap, with their errors and counts", () => {
    const buffer = fed(3, [[line(ts(1), "E1", { level: "error" }), line(ts(2), "I2", { level: "info" }), line(ts(3), "E3", { level: "error" })], "c1"]);
    buffer.add([line(ts(4), "I4", { level: "info" })], "c1");
    expect(texts(buffer.shown())).toEqual(["I2", "E3", "I4"]);
    expect(buffer.counts).toEqual({ errors: 1, warnings: 0, info: 2, debug: 0 });
    expect([buffer.errorCount, buffer.errorAt(0), buffer.nextError(-1, 1)]).toEqual([1, 1, 1]);
    expect(buffer.indexOfId(buffer.at(2)!.id)).toBe(2);
  });
});

describe("LogBuffer: where rows sit", () => {
  const at = (n: number) => new Date(Date.UTC(2026, 11, 18, 10) + n).toISOString();
  const many = (n: number, from = 0) => Array.from({ length: n }, (_, i) => line(at(from + i), `line ${from + i}`));

  it("places rows one line apart until one is measured, and finds the row at a height", () => {
    const buffer = fed(100, [many(10), "c1"]);
    buffer.setRowHeight(20.5);
    expect([buffer.offset(3), buffer.totalHeight]).toEqual([61.5, 205]);
    // The fourth row opens to 80 px; the rows after it move down by the difference.
    expect(buffer.measure(buffer.at(3)!, 80)).toBe(59.5);
    expect([buffer.offset(4), buffer.totalHeight, buffer.offsetOf(buffer.at(4)!)]).toEqual([141.5, 264.5, 141.5]);
    expect([buffer.indexAt(0), buffer.indexAt(61.5), buffer.indexAt(140), buffer.indexAt(141.5), buffer.indexAt(10_000)]).toEqual([0, 3, 3, 4, 9]);
    // Within half a pixel of a line is one line; null is one line again.
    expect(buffer.measure(buffer.at(5)!, 20.7)).toBe(0);
    expect(buffer.measure(buffer.at(3)!, null)).toBe(-59.5);
    expect(buffer.totalHeight).toBe(205);
  });

  it("keeps measured heights for the rows it's told to when lines stop wrapping", () => {
    const buffer = fed(100, [many(4), "c1"]);
    const [a, b] = [buffer.at(1)!, buffer.at(2)!];
    buffer.measure(a, 60);
    buffer.measure(b, 100);
    buffer.forgetSizes((e) => e === b);
    expect([buffer.height(1), buffer.height(2), buffer.totalHeight]).toEqual([20, 100, 160]);
  });

  it("measures from the first row it holds as older rows leave, without copying every batch", () => {
    const buffer = new LogBuffer(5_000);
    for (let i = 0; i < 20; i++) buffer.add(many(1_000, i * 1_000), "c1");
    expect([buffer.held, buffer.length, buffer.trimmed]).toEqual([5_000, 5_000, 15_000]);
    expect([buffer.offset(0), buffer.totalHeight, buffer.at(0)!.line.text]).toEqual([0, 100_000, "line 15000"]);
    // What a list scrolled up moves back by, to keep the rows being read where they were.
    expect(buffer.droppedHeight).toBe(15_000 * 20);
    buffer.measure(buffer.at(4_999)!, 40);
    expect(buffer.totalHeight).toBe(100_020);
    expect(buffer.indexAt(99_990)).toBe(4_999);
  });
});

describe("LogBuffer: keeping up batch by batch", () => {
  const source = fc.constantFrom("api", "db", "web");
  const logLine = fc.record({
    stream: fc.constantFrom<"stdout" | "stderr">("stdout", "stderr"),
    // Seconds from the start, often a little earlier than the line before, sometimes missing.
    at: fc.option(fc.integer({ min: 0, max: 40 }), { freq: 8, nil: null }),
    text: fc.constantFrom("GET /orders/7", "timeout talking to db", "ok", "  at Api.handle()", "retry 7 of 9"),
    level: fc.option(fc.constantFrom("error" as const, "warn" as const, "info" as const, "debug" as const, "fatal" as const), { nil: undefined }),
    json: fc.boolean(),
    cont: fc.integer({ min: 0, max: 4 }).map((n) => n === 0),
    skipped: fc.integer({ min: 0, max: 30 }).map((n) => (n === 0 ? 1_000 : 0)),
  });
  type Generated = typeof logLine extends fc.Arbitrary<infer T> ? T : never;
  const toLine = (l: Generated): LogLine =>
    l.skipped
      ? gap(l.at === null ? null : ts(l.at), l.skipped)
      : line(l.at === null ? null : ts(l.at), l.text, { stream: l.stream, cont: l.cont, ...(l.cont ? {} : { level: l.level, ...(l.json && { format: "json" as const, flavor: "pino", message: l.text }) }) });
  const pickFilters = fc.record({
    levels: fc.subarray<LevelFilter>(["errors", "warnings", "info", "debug"]),
    hidden: fc.subarray(["api", "db", "web"]),
    query: fc.boolean(),
  });
  const toFilters = (f: { levels: LevelFilter[]; hidden: string[]; query: boolean }): LogFilters => ({
    levels: new Set(f.levels),
    hidden: new Set(f.hidden),
    // A match that reads the trace too, so lines joining an entry can change whether it shows.
    match: f.query ? (e) => e.line.text.includes("7") || e.more.some((m) => m.text.includes("Api")) : null,
  });
  /** Everything the window reads from a buffer. */
  const looks = (b: LogBuffer) => ({
    held: b.entries().map((e) => e.id),
    shown: b.shown().map((e) => e.id),
    counts: b.counts,
    lines: b.lines,
    total: b.total,
    skipped: b.skipped,
    trimmed: b.trimmed,
    formats: [...b.formats].sort(),
    anyLevel: b.anyLevel,
    anyExpandable: b.anyExpandable,
    errors: Array.from({ length: b.errorCount }, (_, k) => b.errorAt(k)),
    offsets: Array.from({ length: b.length + 1 }, (_, i) => b.offset(i)),
  });

  it("shows, counts and places exactly what filtering everything again would", async () => {
    // fast-check 5 reports a failed property when it settles, so the test waits for it.
    await fc.assert(
      fc.property(fc.array(fc.tuple(source, fc.array(logLine, { minLength: 1, maxLength: 8 })), { minLength: 1, maxLength: 40 }), fc.integer({ min: 3, max: 60 }), pickFilters, (batches, max, picked) => {
        const live = new LogBuffer(max);
        live.setFilters(toFilters(picked));
        const later = new LogBuffer(max);
        for (const [from, lines] of batches) {
          const batch = lines.map(toLine);
          live.add(batch, from);
          later.add(batch, from);
        }
        // `later` filters everything it holds at once; `live` filtered each batch as it came.
        later.setFilters(toFilters(picked));
        expect(looks(live)).toEqual(looks(later));
      }),
      { numRuns: 300 },
    );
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
    const buffer = fed(100, [[line(ts(1), "a", { seq: 3 }), line(ts(2), "b", { seq: 4 }), line(ts(3), "c", { seq: 10, q: true }), line(ts(4), "d", { seq: 11, q: false }), line(ts(5), "e")], "c1"]);
    const matches = entryMatcher(set(3, 9, [4]));
    expect(buffer.entries().map(matches)).toEqual([false, true, true, false, false]);
  });

  it("lets a later stack trace line change whether its entry matches", () => {
    const buffer = fed(100, [[line(ts(1), "Unhandled exception", { seq: 20, q: false })], "c1"]);
    const matches = entryMatcher(set(1, 19, []));
    expect(matches(buffer.entries()[0])).toBe(false);
    buffer.setFilters(filters({ match: matches }));
    expect(buffer.length).toBe(0);
    // `timeout` was only in the trace: the line that completed it says the entry matches now.
    buffer.add([line(ts(1), "  at Timeout.check()", { seq: 21, cont: true, q: true })], "c1");
    expect(buffer.entries()[0].flip).toEqual({ seq: 21, q: true });
    expect(matches(buffer.entries()[0])).toBe(true);
    expect(buffer.length).toBe(1);
    // A query set after the trace arrived answers from its bitmap, which covers the trace line.
    expect(entryMatcher(set(20, 21, []))(buffer.entries()[0])).toBe(false);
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
    const [plain, dotnet, json] = fed(10, [[line(ts(1), "hi"), line(ts(2), "info: Started", { flavor: ".NET" }), line(ts(3), "{}", { format: "json" })], "c"]).entries();
    expect([plain.format, dotnet.format, json.format]).toEqual([null, "text:.NET", "json"]);
    expect(formatName("logfmt")).toBe("logfmt");
  });

  it("copies structured entries as JSON", () => {
    const [json] = fed(10, [[line(ts(1), '{"msg":"hi","n":1}', { format: "json", message: "hi" })], "c"]).entries();
    expect(JSON.parse(entryJson(json))).toEqual({ msg: "hi", n: 1 });
    const [logfmt] = fed(10, [[line(ts(1), "level=warn msg=slow ms=900", { level: "warn", format: "logfmt", message: "slow", fields: [["ms", "900"]] }), line(ts(1), "  more", { cont: true })], "c"]).entries();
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
