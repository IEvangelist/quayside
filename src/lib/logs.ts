import type { LogFormat, LogLevel, LogLine, LogStyle } from "./api";
import { t } from "./i18n";
import { inSet, type MatchSet } from "./logquery";

/**
 * Log entries for the log viewer: a line plus the continuation lines (stack frames, indented
 * bodies) folded into it. Quayside's engine side recognizes formats, marks continuations and runs
 * queries; this side groups, filters and renders. Everything here is a pure function so it can be
 * tested.
 */
export interface LogEntry {
  /** Stable for the life of the view: React keys, expanded state, the current error. */
  id: number;
  /** The source (container) it came from, for merged app logs. */
  source: string;
  line: LogLine;
  /** Continuation lines, in order. */
  more: LogLine[];
  /** Sort key from the engine timestamp. */
  key: string;
  /** Worked out once when the entry is made, so filtering a full buffer stays cheap. */
  bucket: LevelFilter | null;
  /** The line's format, and its flavor after a colon (`json`, `text:.NET`), in words no language changes; `formatName` says it in the window's. */
  format: string | null;
  structured: boolean;
  /** The newest continuation line that said whether the entry matches the query, and what it said. */
  flip?: { seq: number; q: boolean };
}

export type LevelFilter = "errors" | "warnings" | "info" | "debug";
export const LEVEL_FILTERS: LevelFilter[] = ["errors", "warnings", "info", "debug"];

export function levelBucket(level: LogLevel | undefined): LevelFilter | null {
  switch (level) {
    case "fatal":
    case "error":
      return "errors";
    case "warn":
      return "warnings";
    case "info":
      return "info";
    case "debug":
    case "trace":
      return "debug";
    default:
      return null;
  }
}

/** Sortable key for RFC 3339 timestamps whose fractional seconds vary in length. */
export function timeKey(ts: string | null): string {
  if (!ts) return "";
  const fraction = /\.(\d+)/.exec(ts)?.[1] ?? "";
  return `${ts.slice(0, 19)}.${fraction.padEnd(9, "0")}`;
}

const NONE: LogLine[] = [];
/** How far back a continuation looks for its entry when it arrives in a later batch. */
const LOOKBACK = 400;

/**
 * Folds a batch from one source into the entries, which stay in timestamp order. Continuations
 * join the latest entry from the same source and stream, even across batches. stdout and stderr
 * arrive on separate pipes (and app logs from several containers), so new entries are merged in
 * by time rather than appended. Returns the newest `max` entries and how many lines fell off.
 */
export function mergeEntries(
  existing: LogEntry[],
  batch: LogLine[],
  source: string,
  max: number,
  nextId: () => number,
): { entries: LogEntry[]; trimmed: number } {
  let out = existing;
  let copied = false;
  const fresh: LogEntry[] = [];
  const latest = new Map<string, LogEntry>();
  let lastKey = existing.length ? existing[existing.length - 1].key : "";
  for (const line of batch) {
    if (line.cont) {
      let target = latest.get(line.stream);
      if (!target) {
        for (let i = out.length - 1, n = 0; i >= 0 && n < LOOKBACK; i--, n++) {
          const e = out[i];
          if (e.source !== source || e.line.stream !== line.stream) continue;
          if (!copied) {
            out = out.slice();
            copied = true;
          }
          target = { ...e, more: e.more.slice() };
          out[i] = target;
          latest.set(line.stream, target);
          break;
        }
      }
      if (target) {
        if (target.more === NONE) target.more = [line];
        else target.more.push(line);
        // A trace line can change whether its entry matches the view's query.
        if (line.q !== undefined) target.flip = { seq: line.seq ?? 0, q: line.q };
        continue;
      }
    }
    // A line without a timestamp stays where it arrived.
    const key = line.timestamp ? timeKey(line.timestamp) : lastKey;
    lastKey = key;
    const entry: LogEntry = { id: nextId(), source, line, more: NONE, key, bucket: levelBucket(line.level), format: formatKey(line), structured: isStructured(line) };
    fresh.push(entry);
    latest.set(line.stream, entry);
  }

  let merged = out;
  if (fresh.length) {
    fresh.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
    // Entries at or before the earliest new one are settled; only the tail after it interleaves.
    let lo = 0;
    let hi = out.length;
    const first = fresh[0].key;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (out[mid].key <= first) lo = mid + 1;
      else hi = mid;
    }
    if (lo === out.length) merged = out.concat(fresh);
    else {
      const tail = out.slice(lo);
      const woven: LogEntry[] = [];
      let i = 0;
      let j = 0;
      while (i < tail.length || j < fresh.length) {
        if (j >= fresh.length || (i < tail.length && tail[i].key <= fresh[j].key)) woven.push(tail[i++]);
        else woven.push(fresh[j++]);
      }
      merged = out.slice(0, lo).concat(woven);
    }
  }

  return capEntries(merged, max);
}

/** Drops the oldest entries past `max`, counting the lines that go. */
export function capEntries(entries: LogEntry[], max: number): { entries: LogEntry[]; trimmed: number } {
  if (entries.length <= max) return { entries, trimmed: 0 };
  const drop = entries.length - max;
  let trimmed = 0;
  for (let i = 0; i < drop; i++) trimmed += 1 + entries[i].more.length;
  return { entries: entries.slice(drop), trimmed };
}

/**
 * Whether an entry matches the query the view had when `set` came back: the bitmap for lines it
 * held then, and each later line's own mark. A trace line that arrived later has the last word.
 */
export function entryMatcher(set: MatchSet): (entry: LogEntry) => boolean {
  return (entry) => {
    if (entry.flip && entry.flip.seq > set.through) return entry.flip.q;
    const seq = entry.line.seq;
    if (seq === undefined) return false;
    return seq <= set.through ? inSet(set, seq) : entry.line.q === true;
  };
}

export interface LogFilters {
  /** The query's matches; null shows every entry. */
  match: ((entry: LogEntry) => boolean) | null;
  /** Empty shows every level, including lines without one. */
  levels: ReadonlySet<LevelFilter>;
  /** Sources to leave out. */
  hidden: ReadonlySet<string>;
}

export interface LogView {
  shown: LogEntry[];
  /** Indexes in `shown` of errors and fatal entries, in order. */
  errors: number[];
  /** Per level, among entries that pass every filter but the level one. */
  counts: Record<LevelFilter, number>;
  /** Physical lines in what's shown, and in everything. */
  lines: number;
  total: number;
  /** Detected formats ("JSON · Serilog") and how many entries each. */
  formats: Map<string, number>;
  anyLevel: boolean;
  anyExpandable: boolean;
}

export function isStructured(line: LogLine): boolean {
  return (line.format !== undefined && line.format !== "text") || !!line.message || !!line.fields?.length;
}

export function isExpandable(entry: LogEntry): boolean {
  return entry.more.length > 0 || entry.structured;
}

// i18n-ignore: format names
const FORMAT_NAMES: Record<Exclude<LogFormat, "text">, string> = { json: "JSON", logfmt: "logfmt", syslog: "Syslog" };

/** A line's format as `LogEntry.format` keeps it, or null for plain text nobody can name. */
export function formatKey(line: LogLine): string | null {
  const format = line.format ?? "text";
  if (format === "text" && !line.flavor) return null;
  return line.flavor ? `${format}:${line.flavor}` : format;
}

/** What a format key reads as in the toolbar, in the window's language: "JSON · Serilog", "Text · .NET". */
export function formatName(key: string): string {
  const at = key.indexOf(":");
  const format = (at < 0 ? key : key.slice(0, at)) as LogFormat;
  const flavor = at < 0 ? null : key.slice(at + 1);
  const name = format === "text" ? t("logs.formatNames.text", "Text") : (FORMAT_NAMES[format] ?? format);
  return flavor ? `${name} · ${flavor}` : name;
}

/** The stream's main format for the toolbar, and every format with its share for the tooltip, from format keys and their counts. */
export function formatSummary(formats: Map<string, number>, count: (n: number) => string): { label: string; detail: string } | null {
  const ranked = [...formats.entries()].sort((a, b) => b[1] - a[1]);
  if (ranked.length === 0) return null;
  const rest = ranked.length - 1;
  const first = formatName(ranked[0][0]);
  return {
    label: rest ? t("logs.formatSummary.more", { one: "{{format}} + {{count}} more", other: "{{format}} + {{count}} more" }, { format: first, count: rest }) : first,
    detail: ranked.map(([key, n]) => t("logs.formatSummary.entries", { one: "{{format}}: {{entries}} entry", other: "{{format}}: {{entries}} entries" }, { format: formatName(key), count: n, entries: count(n) })).join("\n"),
  };
}

export function viewEntries(entries: readonly LogEntry[], filters: LogFilters): LogView {
  const counts: Record<LevelFilter, number> = { errors: 0, warnings: 0, info: 0, debug: 0 };
  const formats = new Map<string, number>();
  const shown: LogEntry[] = [];
  const errors: number[] = [];
  const { hidden, match, levels } = filters;
  let lines = 0;
  let total = 0;
  let anyLevel = false;
  let anyExpandable = false;
  for (const entry of entries) {
    const size = 1 + entry.more.length;
    const { bucket, format } = entry;
    total += size;
    if (bucket) anyLevel = true;
    if (size > 1 || entry.structured) anyExpandable = true;
    if (format) formats.set(format, (formats.get(format) ?? 0) + 1);

    if (hidden.size && hidden.has(entry.source)) continue;
    if (match && !match(entry)) continue;
    if (bucket) counts[bucket]++;
    if (levels.size && (!bucket || !levels.has(bucket))) continue;
    if (bucket === "errors") errors.push(shown.length);
    shown.push(entry);
    lines += size;
  }
  return { shown, errors, counts, lines, total, formats, anyLevel, anyExpandable };
}

/** The next (or previous) error from `from`, wrapping around. -1 when there are none. */
export function nextError(shown: readonly LogEntry[], from: number, direction: 1 | -1): number {
  const n = shown.length;
  for (let step = 1; step <= n; step++) {
    const i = (((from + direction * step) % n) + n) % n;
    if (shown[i].bucket === "errors") return i;
  }
  return -1;
}

/** Where any of `needles` occurs in `text`, case-insensitively, as [start, end) pairs (at most 50). */
export function matchRanges(text: string, needles: readonly string[]): [number, number][] {
  const wanted = needles.map((n) => n.trim().toLowerCase()).filter(Boolean);
  if (!wanted.length) return [];
  const lower = text.toLowerCase();
  // Lowercasing can change a string's length; marks are only placed when it doesn't.
  if (lower.length !== text.length) return [];
  const out: [number, number][] = [];
  for (const q of wanted) {
    let at = lower.indexOf(q);
    while (at !== -1 && out.length < 50) {
      out.push([at, at + q.length]);
      at = lower.indexOf(q, at + q.length);
    }
  }
  return out.sort((a, b) => a[0] - b[0]);
}

export interface Segment {
  text: string;
  style?: LogStyle;
  match: boolean;
}

/** Splits text where ANSI styles or query matches start and end, so each piece renders once. */
export function segments(text: string, styles: readonly LogStyle[] | undefined, needles: readonly string[]): Segment[] {
  const matches = matchRanges(text, needles);
  if (!styles?.length && !matches.length) return [{ text, match: false }];
  const cuts = new Set([0, text.length]);
  for (const s of styles ?? []) cuts.add(Math.min(s.s, text.length)).add(Math.min(s.e, text.length));
  for (const [a, b] of matches) cuts.add(a).add(b);
  const points = [...cuts].sort((a, b) => a - b);
  const out: Segment[] = [];
  for (let i = 0; i < points.length - 1; i++) {
    const [a, b] = [points[i], points[i + 1]];
    if (a === b) continue;
    out.push({
      text: text.slice(a, b),
      style: styles?.find((s) => s.s <= a && b <= s.e),
      match: matches.some(([x, y]) => x <= a && b <= y),
    });
  }
  return out;
}

const cube = (n: number) => (n === 0 ? 0 : 55 + n * 40);
const hex = ([r, g, b]: number[]) => `#${[r, g, b].map((x) => Math.round(x).toString(16).padStart(2, "0")).join("")}`;

function luminance(rgb: number[]) {
  const [r, g, b] = rgb.map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrastRatio(a: number[], b: number[]) {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

/** The lightest log surface in light themes, and the lightest in dark ones (Linen's). */
const LIGHT_SURFACE = [255, 255, 255];
const DARK_SURFACE = [0x27, 0x22, 0x1d];

/** Moves a color toward `target` just far enough to read at 4.5:1 on `surface`. */
function readableOn(rgb: number[], surface: number[], target: number) {
  for (let t = 0; t <= 1; t += 0.05) {
    const mixed = rgb.map((v) => v + (target - v) * t);
    if (contrastRatio(mixed, surface) >= 4.5) return mixed;
  }
  return rgb.map(() => target);
}

/**
 * A program's own 256-color or 24-bit color, nudged darker in light themes and lighter in dark
 * ones only as far as it takes to stay readable on the log surface.
 */
function readable(rgb: number[]) {
  const light = hex(readableOn(rgb, LIGHT_SURFACE, 0));
  const dark = hex(readableOn(rgb, DARK_SURFACE, 255));
  return light === dark ? light : `light-dark(${light}, ${dark})`;
}

const colors = new Map<number | string, string | undefined>();

/** A CSS color for an ANSI color: theme tokens for the 16 standard colors, readable versions of the rest. */
export function ansiColor(color: number | string | undefined): string | undefined {
  if (color === undefined) return undefined;
  if (!colors.has(color)) colors.set(color, cssColor(color));
  return colors.get(color);
}

function cssColor(color: number | string): string | undefined {
  if (typeof color === "string") {
    const rgb = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color);
    return rgb ? readable(rgb.slice(1).map((x) => parseInt(x, 16))) : undefined;
  }
  if (color < 16) return `var(--ansi-${color})`;
  if (color < 232) {
    const n = color - 16;
    return readable([cube(Math.floor(n / 36)), cube(Math.floor(n / 6) % 6), cube(n % 6)]);
  }
  const gray = 8 + (color - 232) * 10;
  return readable([gray, gray, gray]);
}

const ATTRS: [number, string][] = [
  [1, "ansi-b"],
  [2, "ansi-d"],
  [4, "ansi-i"],
  [8, "ansi-u"],
  [32, "ansi-s"],
];

/** Class names and inline colors for a styled span. Backgrounds are a tint, so text stays readable. */
export function ansiProps(style: LogStyle): { className?: string; style?: { color?: string; background?: string } } {
  const a = style.a ?? 0;
  const className = ATTRS.filter(([bit]) => a & bit)
    .map(([, name]) => name)
    .join(" ");
  let color = ansiColor(style.fg);
  // i18n-ignore: CSS
  let background = style.bg === undefined ? undefined : `color-mix(in oklab, ${ansiColor(style.bg)} 28%, transparent)`;
  if (a & 16) {
    background = ansiColor(style.fg) ?? "var(--ink)";
    color = ansiColor(style.bg) ?? "var(--surface-2)";
  }
  const css = color || background ? { ...(color && { color }), ...(background && { background }) } : undefined;
  return { ...(className && { className }), ...(css && { style: css }) };
}

/** An entry as text: its line (with the engine timestamp, if asked) and any continuation lines. */
export function entryText(entry: LogEntry, withTime: boolean): string {
  const head = withTime && entry.line.timestamp ? `${entry.line.timestamp} ${entry.line.text}` : entry.line.text;
  return entry.more.length ? [head, ...entry.more.map((m) => m.text)].join("\n") : head;
}

/** An entry as pretty JSON: a JSON line as written, anything else built from what was recognized. */
export function entryJson(entry: LogEntry): string {
  const { line } = entry;
  if (line.format === "json") {
    try {
      return JSON.stringify(JSON.parse(line.text), null, 2);
    } catch {
      // Fall through and describe it instead.
    }
  }
  const out: Record<string, unknown> = {};
  if (line.timestamp) out.timestamp = line.timestamp;
  if (line.level) out.level = line.level;
  out.message = line.message ?? line.text;
  for (const [k, v] of line.fields ?? []) if (!(k in out)) out[k] = v;
  if (entry.more.length) out.lines = entry.more.map((m) => m.text);
  return JSON.stringify(out, null, 2);
}
