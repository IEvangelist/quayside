// Dates, times and numbers follow the window's language rather than the system's (docs/localization.md).
import { afterEach, describe, expect, it } from "vitest";
import { formatCompact, formatDate, formatDateTime, formatTime } from "../lib/format";
import { flatten, switchLanguage } from "../lib/i18n";

afterEach(() => switchLanguage("en"));

// A language counts as the window's once its catalog has a translation; until then it stays English.
const translated = () => Promise.resolve(flatten({ any: { message: "x" } }));

/** Every source file in src/ but this one, which quotes the calls it looks for. */
const sources = import.meta.glob<string>(["../**/*.{ts,tsx}", "!../test/formatLanguage.test.ts"], { query: "?raw", import: "default", eager: true });

/** A formatter left to the system's language: no locale, `undefined` or `[]`. */
const SYSTEM_LANGUAGE = /\.toLocale(?:Date|Time)?String\(\s*(?:\)|undefined\b|\[\s*\])|new Intl\.\w+Format\(\s*(?:\)|undefined\b|\[\s*\])/g;

const systemFormatted = (code: string) => [...code.matchAll(SYSTEM_LANGUAGE)].map((m) => m[0]);

describe("formatting", () => {
  it("never leaves a date or number to the system's language", () => {
    const found = Object.entries(sources).flatMap(([file, code]) =>
      [...code.matchAll(SYSTEM_LANGUAGE)].map((m) => `${file.replace(/^\.\.\//, "src/")}:${code.slice(0, m.index).split("\n").length}: ${m[0]}`),
    );
    expect(found, "Format with the helpers in src/lib/format.ts, or pass formatLocale() from src/lib/locale.ts (docs/localization.md)").toEqual([]);
  });

  it("finds the calls that do, and leaves the ones with a language alone", () => {
    expect(systemFormatted("new Date(ms).toLocaleString(); n.toLocaleDateString( ); d.toLocaleTimeString([], { hour: 'numeric' })")).toHaveLength(3);
    expect(systemFormatted("new Intl.NumberFormat(undefined, { notation: 'compact' }); new Intl.DateTimeFormat(); new Intl.RelativeTimeFormat([])")).toHaveLength(3);
    expect(systemFormatted("d.toLocaleString(formatLocale()); new Intl.NumberFormat(locale); new Intl.ListFormat(tag); new Intl.Collator(undefined); s.toLocaleUpperCase()")).toEqual([]);
  });

  it("writes dates, times and short numbers in the window's language", async () => {
    // Local time, so it reads the same in every time zone. English follows the system's region, so it's only compared with itself.
    const at = new Date(2026, 11, 30, 15, 4, 5).getTime() / 1000;
    const english = () => [formatDate(at), formatDateTime(at), formatTime(at), formatTime(at, true), formatCompact(1_200_000)];
    const before = english();

    await switchLanguage("de", { load: translated });
    expect([formatDate(at), formatDateTime(at), formatTime(at), formatTime(at, true), formatCompact(1_200_000)]).toEqual(["30.12.2026", "30.12.2026, 15:04", "15:04", "15:04:05", "1,2\u00a0Mio."]);

    await switchLanguage("en");
    expect(english()).toEqual(before);
  });

  it("shows nothing for a time it can't read, such as a registry's unparsable date", () => {
    const unreadable = Date.parse("sometime") / 1000;
    expect([formatDate(unreadable), formatDateTime(unreadable), formatTime(unreadable), formatTime(null)]).toEqual(["", "", "", ""]);
  });
});
