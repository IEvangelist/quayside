import { describe, expect, it } from "vitest";
import shared from "../../src-tauri/src/logquery/tokens.json";
import {
  addTerm,
  applySuggestion,
  fieldTerm,
  inSet,
  lex,
  matchSet,
  quoteValue,
  suggest,
  suggestContext,
  timeRange,
  wantedText,
  withTime,
  type FieldCatalog,
  type QueryMatches,
} from "../lib/logquery";

type Case = { query: string; tokens: [string, string, number, number, ("q" | "qo")?][] };

describe("lex", () => {
  it("splits every shared case as the backend does", () => {
    // src-tauri/src/logquery/tests.rs reads the same file, so the highlighting and the query agree.
    for (const c of shared as unknown as Case[]) {
      const got = lex(c.query).map((t) => [t.kind, t.text, t.at, t.len, ...(t.open ? ["qo"] : t.quoted ? ["q"] : [])]);
      expect(got, c.query).toEqual(c.tokens);
    }
  });

  it("tiles any text without gaps or overlaps", () => {
    for (const q of ['a "b c" -(d OR e) f:g @-5m', "((()))", '"', "-", "x>=", "  spaced   out  ", "日本 😀 x:\"y"]) {
      let at = 0;
      for (const t of lex(q)) {
        expect(t.at, q).toBeGreaterThanOrEqual(at);
        expect(q.slice(at, t.at).trim(), q).toBe("");
        at = t.at + t.len;
      }
      expect(q.slice(at).trim(), q).toBe("");
    }
  });
});

describe("wantedText", () => {
  it("lists the words and phrases a query looks for, not those it rules out", () => {
    expect(wantedText('timeout "connection refused" -health level>=warn')).toEqual(["connection refused", "timeout"]);
    expect(wantedText("-(a OR b) c")).toEqual(["c"]);
    expect(wantedText("-(-a)")).toEqual(["a"]);
    expect(wantedText("")).toEqual([]);
  });
});

describe("editing queries", () => {
  it("quotes only what has to be", () => {
    expect(quoteValue("api")).toBe("api");
    expect(quoteValue("two words")).toBe('"two words"');
    expect(quoteValue('say "hi"')).toBe('"say \\"hi\\""');
    expect(quoteValue("OR")).toBe('"OR"');
    expect(fieldTerm("req.url", "/checkout")).toBe("req.url=/checkout");
    expect(fieldTerm("my field", "x y", ">=")).toBe('"my field">="x y"');
  });

  it("adds a term once, grouping a top-level OR first", () => {
    expect(addTerm("", "status=500")).toBe("status=500");
    expect(addTerm("timeout", "status=500")).toBe("timeout status=500");
    expect(addTerm("timeout status=500", "status=500")).toBe("timeout status=500");
    expect(addTerm("a OR b", "c")).toBe("(a OR b) c");
    expect(addTerm("(a OR b) d", "c")).toBe("(a OR b) d c");
  });

  it("replaces a query's time range", () => {
    expect(withTime("timeout @-1h", "@-15m")).toBe("timeout @-15m");
    expect(withTime("@-1h timeout", null)).toBe("timeout");
    expect(withTime("", "@-5m")).toBe("@-5m");
  });

  it("writes a time range that covers the bar it came from", () => {
    const now = Date.UTC(2026, 11, 21, 16, 30, 0);
    const min = 60_000;
    // A minute's bar from 16:20 to 16:21: 10 to 9 minutes ago.
    expect(timeRange(now - 10 * min, now - 9 * min, now)).toBe("@-10m..-9m");
    // A bar that runs into the present stays open-ended.
    expect(timeRange(now - 5 * min, now + min, now)).toBe("@-5m");
    // Rounded outward: 9.5 to 8.5 minutes ago becomes 10 to 8.
    expect(timeRange(now - 9.5 * min, now - 8.5 * min, now)).toBe("@-10m..-8m");
    // Short bars count in seconds; whole hours read as hours.
    expect(timeRange(now - 30_000, now - 20_000, now)).toBe("@-30s..-20s");
    expect(timeRange(now - 120 * min, now - 60 * min, now)).toBe("@-2h..-1h");
  });
});

describe("suggestions", () => {
  const catalog: FieldCatalog = {
    fields: [
      { name: "service", count: 900, numeric: false },
      { name: "req.url", count: 412, numeric: false },
      { name: "responseTime", count: 400, numeric: true },
      { name: "my field", count: 3, numeric: false },
    ],
    values: [
      { value: "/checkout", count: 200 },
      { value: "/cart", count: 120 },
      { value: "/health", count: 80 },
    ],
    sources: ["api", "worker"],
  };
  const count = (n: number) => String(n);

  it("offers fields at the start of a term, built-ins first", () => {
    const ctx = suggestContext("timeout ", 8);
    expect(ctx).toEqual({ kind: "field", prefix: "", from: 8, to: 8 });
    const labels = suggest(ctx, catalog, count).map((s) => s.label);
    expect(labels.slice(0, 4)).toEqual(["service", "level", "message", "stream"]);
    expect(labels).toContain("req.url");
  });

  it("narrows fields by what's typed, last dotted part included", () => {
    expect(suggest(suggestContext("ur", 2), catalog, count).map((s) => s.label)).toEqual(["req.url"]);
    const [time] = suggest(suggestContext("resp", 4), catalog, count);
    // A numeric field goes on to a comparison; one with a space in its name is quoted.
    expect(applySuggestion("resp", time)).toEqual({ query: "responseTime>", caret: 13 });
    const [spaced] = suggest(suggestContext("my", 2), catalog, count);
    expect(spaced.insert).toBe('"my field":');
  });

  it("offers values after an operator: levels, streams, sources and a field's common values", () => {
    expect(suggest(suggestContext("level>=", 7), catalog, count).map((s) => s.label)).toEqual(["fatal", "error", "warn", "info", "debug", "trace"]);
    expect(suggest(suggestContext("service:", 8), catalog, count).map((s) => s.label)).toEqual(["api", "worker"]);
    const urls = suggest(suggestContext("req.url:/c", 10), catalog, count);
    expect(urls.map((s) => s.label)).toEqual(["/checkout", "/cart"]);
    expect(urls[0].detail).toBe("200 entries");
    expect(applySuggestion("req.url:/c x", urls[0])).toEqual({ query: "req.url:/checkout  x", caret: 18 });
  });

  it("offers time ranges after an @", () => {
    const s = suggest(suggestContext("timeout @", 9), catalog, count);
    expect(s[0]).toMatchObject({ kind: "time", label: "@-5m" });
    expect(applySuggestion("timeout @", s[1]).query).toBe("timeout @-15m");
  });

  it("offers nothing inside a phrase", () => {
    expect(suggest(suggestContext('"conn', 3), catalog, count)).toEqual([]);
  });
});

describe("matchSet", () => {
  it("reads the backend's bitmap, least significant bit first", () => {
    const m: QueryMatches = { cleared: false, base: 5, through: 14, bits: btoa(String.fromCharCode(0b1000_0101, 0b10)), entries: 4, lines: 4, total: 10, totalLines: 10, tookMs: 1 };
    const set = matchSet(m);
    expect([5, 6, 7, 8, 9, 10, 11, 12, 13, 14].filter((s) => inSet(set, s))).toEqual([5, 7, 12, 14]);
    expect(inSet(set, 4)).toBe(false);
    expect(inSet(set, 15)).toBe(false);
  });
});
