import type { LogFormat, LogLevel, LogLine, LogStyle } from "./api";
import { t } from "./i18n";
import { inSet, type MatchSet } from "./logquery";

/**
 * Log entries for the log viewer: a line plus the continuation lines (stack frames, indented
 * bodies) folded into it. Quayside's engine side recognizes formats, marks continuations and runs
 * queries; this side groups, filters and renders. `LogBuffer` holds a followed log and what its
 * filters show; everything else here is a pure function.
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
  /** Not an entry but a gap: the follow skipped this many lines here to keep up with a flood. */
  skipped?: number;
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
/** Entries and rows dropped from the front are copied off their arrays once there are this many. */
const COMPACT_AT = 4_096;
const NO_LEVELS: ReadonlySet<LevelFilter> = new Set();
const NO_SOURCES: ReadonlySet<string> = new Set();

const byKey = (a: LogEntry, b: LogEntry) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
/** Physical lines in an entry; a skipped-lines marker has none of its own. */
const linesIn = (entry: LogEntry) => (entry.skipped ? 0 : 1 + entry.more.length);
const capacity = (n: number) => {
  let size = 1_024;
  while (size < n) size *= 2;
  return size;
};

/**
 * Row heights in pixels, and the sum of any run of them in O(log n): a Fenwick tree over the
 * rows' places in `LogBuffer`'s row array. Rows are added at the end, set again where a batch
 * rewrote them, and measured when they wrap or open, without adding up every row each time.
 */
class Heights {
  private h: Float64Array;
  private tree: Float64Array;

  constructor(rows = 0, height: (place: number) => number = () => 0) {
    this.h = new Float64Array(capacity(rows));
    for (let p = 0; p < rows; p++) this.h[p] = height(p);
    this.tree = Heights.build(this.h);
  }

  get(place: number): number {
    return place < this.h.length ? this.h[place] : 0;
  }

  set(place: number, px: number) {
    if (place >= this.h.length) this.grow(place + 1);
    const delta = px - this.h[place];
    if (delta === 0) return;
    this.h[place] = px;
    for (let i = place + 1; i < this.tree.length; i += i & -i) this.tree[i] += delta;
  }

  /** Rows [0, place) together. */
  sum(place: number): number {
    let total = 0;
    for (let i = Math.min(place, this.h.length); i > 0; i -= i & -i) total += this.tree[i];
    return total;
  }

  /** How many rows from the first fit within `y` pixels: the row at `y` is the one after them. */
  fit(y: number): number {
    let at = 0;
    let left = y;
    for (let step = this.h.length; step > 0; step >>= 1) {
      const next = at + step;
      if (next < this.tree.length && this.tree[next] <= left) {
        at = next;
        left -= this.tree[next];
      }
    }
    return at;
  }

  /** Keeps rows [from, from + n) as rows [0, n). */
  rebase(from: number, n: number) {
    const h = new Float64Array(capacity(n));
    h.set(this.h.subarray(from, from + n));
    this.h = h;
    this.tree = Heights.build(h);
  }

  private grow(n: number) {
    const h = new Float64Array(capacity(n));
    h.set(this.h);
    this.h = h;
    this.tree = Heights.build(h);
  }

  private static build(h: Float64Array): Float64Array {
    const tree = new Float64Array(h.length + 1);
    for (let i = 1; i <= h.length; i++) {
      tree[i] += h[i - 1];
      const up = i + (i & -i);
      if (up <= h.length) tree[up] += tree[i];
    }
    return tree;
  }
}

/** Where an entry goes under the filters: nowhere, counted under its level but not shown, or shown. */
type Placement = 0 | 1 | 2;

export interface LogFilters {
  /** The query's matches; null shows every entry. */
  match: ((entry: LogEntry) => boolean) | null;
  /** Empty shows every level, including lines without one. */
  levels: ReadonlySet<LevelFilter>;
  /** Sources to leave out. */
  hidden: ReadonlySet<string>;
}

/**
 * A followed log as the Logs tab holds it: the newest `max` entries from every source in time
 * order, the rows its filters show, and where each row sits in pixels for the virtualized list.
 *
 * Everything is kept up to date a batch at a time. Lines after the newest entry are appended;
 * when a batch lands earlier (a line another source or the other pipe wrote a moment before, a
 * stack trace's next frame), only the entries after the first one it touches are counted and
 * placed again. Entries past `max` leave from the front without copying what's held. So a line
 * costs about the same with 50,000 held as with 1,000, while the counts, rows and errors stay
 * exactly what filtering everything again would give, which is what changing the filters does.
 */
export class LogBuffer {
  /** Goes up with every change to what's held or shown, so the window knows to render again. */
  version = 0;
  /** Lines dropped from the front to keep to `max`, since the last clear. */
  trimmed = 0;

  private items: LogEntry[] = [];
  private head = 0;
  private ids = 0;
  private max: number;
  private filters: LogFilters = { match: null, levels: NO_LEVELS, hidden: NO_SOURCES };

  // The rows shown: the entries that pass the filters, and the markers for skipped lines.
  private rows: LogEntry[] = [];
  private rowHead = 0;
  /** Rows copied off the front so far, so a row's remembered place outlives the copy. */
  private moved = 0;
  private places = new WeakMap<LogEntry, number>();
  private errs: number[] = [];
  private errHead = 0;

  // Each row's height (one line unless measured) and the height of the rows dropped from the front.
  private heights = new Heights();
  private base = 0;
  private dropped = 0;
  private rowPx = 20;
  private sizes = new WeakMap<LogEntry, number>();

  // What the toolbar and the footer count.
  private levelCounts: Record<LevelFilter, number> = { errors: 0, warnings: 0, info: 0, debug: 0 };
  private formatCounts = new Map<string, number>();
  private shownLines = 0;
  private allLines = 0;
  private levelled = 0;
  private openable = 0;
  private skippedLines = 0;

  constructor(max: number) {
    this.max = max;
  }

  /**
   * Folds a batch from one source in. Continuations join the latest entry from the same source
   * and stream, even across batches, but never across lines the follow skipped. stdout and
   * stderr arrive on separate pipes (and app logs from several containers), so new entries are
   * woven in by time rather than appended, and a line without a timestamp stays where it arrived.
   */
  add(batch: readonly LogLine[], source: string) {
    if (!batch.length) return;
    const items = this.items;
    const end = items.length;
    // The first entry, by place in `items`, that this batch changes or puts something before.
    let from = end;
    const replaced = new Map<number, LogEntry>();
    const fresh: LogEntry[] = [];
    const latest = new Map<string, LogEntry>();
    let lastKey = end > this.head ? items[end - 1].key : "";
    let gap = false;
    for (const line of batch) {
      if (line.skipped) {
        const key = line.timestamp ? timeKey(line.timestamp) : lastKey;
        lastKey = key;
        fresh.push({ id: ++this.ids, source, line, more: NONE, key, bucket: null, format: null, structured: false, skipped: line.skipped });
        // Whatever the next lines continue was on the far side of the gap.
        latest.clear();
        gap = true;
        continue;
      }
      if (line.cont) {
        let target = latest.get(line.stream);
        if (!target && !gap) {
          for (let i = end - 1, n = 0; i >= this.head && n < LOOKBACK; i--, n++) {
            const e = items[i];
            if (e.source !== source) continue;
            if (e.skipped) break;
            if (e.line.stream !== line.stream) continue;
            if (!replaced.has(i)) replaced.set(i, e);
            // A new object, so the row that shows it renders again.
            target = { ...e, more: e.more.slice() };
            const size = this.sizes.get(e);
            if (size !== undefined) this.sizes.set(target, size);
            items[i] = target;
            if (i < from) from = i;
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
      const key = line.timestamp ? timeKey(line.timestamp) : lastKey;
      lastKey = key;
      const entry: LogEntry = { id: ++this.ids, source, line, more: NONE, key, bucket: levelBucket(line.level), format: formatKey(line), structured: isStructured(line) };
      fresh.push(entry);
      latest.set(line.stream, entry);
    }

    // Entries at or before the earliest new one are settled; only the tail after it interleaves.
    let lo = end;
    if (fresh.length) {
      fresh.sort(byKey);
      const first = fresh[0].key;
      let hi = end;
      lo = this.head;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (items[mid].key <= first) lo = mid + 1;
        else hi = mid;
      }
      if (lo < from) from = lo;
    }

    // Take back what [from, end) counted and showed before this batch, then weave and count again.
    let dropped = 0;
    for (let i = from; i < end; i++) {
      const old = replaced.get(i) ?? items[i];
      const where = this.placement(old);
      this.count(old, where, -1);
      if (where === 2) dropped++;
    }
    this.truncateRows(this.rows.length - dropped);
    if (fresh.length) {
      if (lo === end) for (const e of fresh) items.push(e);
      else {
        const tail = items.slice(lo, end);
        items.length = lo;
        let i = 0;
        let j = 0;
        while (i < tail.length || j < fresh.length) {
          if (j >= fresh.length || (i < tail.length && tail[i].key <= fresh[j].key)) items.push(tail[i++]);
          else items.push(fresh[j++]);
        }
      }
    }
    for (let i = from; i < items.length; i++) this.show(items[i]);
    this.trim();
    this.version++;
  }

  /** Filters what's shown. The same filters again change nothing; new ones place every entry once. */
  setFilters(filters: LogFilters): boolean {
    const now = this.filters;
    if (now.match === filters.match && now.levels === filters.levels && now.hidden === filters.hidden) return false;
    this.filters = filters;
    this.recount();
    this.version++;
    return true;
  }

  /** Keeps the newest `max` entries, dropping older ones now if there are more. */
  setMax(max: number) {
    if (max === this.max) return;
    this.max = max;
    const held = this.held;
    this.trim();
    if (this.held !== held) this.version++;
  }

  clear() {
    this.items = [];
    this.head = 0;
    this.trimmed = 0;
    this.recount();
    this.version++;
  }

  // ───────────── What's shown ─────────────

  /** Rows shown. */
  get length(): number {
    return this.rows.length - this.rowHead;
  }

  at(index: number): LogEntry | undefined {
    return index >= 0 && index < this.length ? this.rows[this.rowHead + index] : undefined;
  }

  /** The rows shown, in order. */
  shown(): LogEntry[] {
    return this.rows.slice(this.rowHead);
  }

  /** Every entry held, shown or not, in order. */
  entries(): LogEntry[] {
    return this.items.slice(this.head);
  }

  get held(): number {
    return this.items.length - this.head;
  }

  /** Where the row with this entry id is, or -1. */
  indexOfId(id: number): number {
    for (let p = this.rows.length - 1; p >= this.rowHead; p--) if (this.rows[p].id === id) return p - this.rowHead;
    return -1;
  }

  /** Per level, among entries that pass every filter but the level one. */
  get counts(): Record<LevelFilter, number> {
    return { ...this.levelCounts };
  }

  /** Physical lines in what's shown. */
  get lines(): number {
    return this.shownLines;
  }

  /** Physical lines held. */
  get total(): number {
    return this.allLines;
  }

  /** Lines the follows skipped to keep up, among the markers held. */
  get skipped(): number {
    return this.skippedLines;
  }

  /** Format keys ("json:Serilog") and how many entries each; `formatSummary` names them. */
  get formats(): ReadonlyMap<string, number> {
    return this.formatCounts;
  }

  get anyLevel(): boolean {
    return this.levelled > 0;
  }

  get anyExpandable(): boolean {
    return this.openable > 0;
  }

  get errorCount(): number {
    return this.errs.length - this.errHead;
  }

  /** The row of the `k`th error shown. */
  errorAt(k: number): number {
    return this.errs[this.errHead + k] - this.rowHead;
  }

  /** Which error the row at `index` is, or -1 when it isn't one. */
  errorRank(index: number): number {
    const k = this.firstError(index + this.rowHead);
    return k < this.errorCount && this.errs[this.errHead + k] === index + this.rowHead ? k : -1;
  }

  /** The next (or previous) error from the row at `from`, wrapping around; -1 when there are none. */
  nextError(from: number, direction: 1 | -1): number {
    const n = this.errorCount;
    if (!n) return -1;
    const place = from + this.rowHead;
    if (direction === 1) {
      const k = this.firstError(place + 1);
      return this.errorAt(k < n ? k : 0);
    }
    const k = this.firstError(place) - 1;
    return this.errorAt(k >= 0 ? k : n - 1);
  }

  // ───────────── Where rows sit ─────────────

  /** A row's height when it doesn't wrap or open: the log's line height. Measured rows measure again. */
  setRowHeight(px: number): boolean {
    if (!(px > 0) || px === this.rowPx) return false;
    this.rowPx = px;
    this.sizes = new WeakMap();
    this.relayout();
    return true;
  }

  /** Forgets measured heights, but for the entries `keep` names, as when lines stop wrapping. */
  forgetSizes(keep: (entry: LogEntry) => boolean) {
    const sizes = new WeakMap<LogEntry, number>();
    for (let p = this.rowHead; p < this.rows.length; p++) {
      const size = this.sizes.get(this.rows[p]);
      if (size !== undefined && keep(this.rows[p])) sizes.set(this.rows[p], size);
    }
    this.sizes = sizes;
    this.relayout();
  }

  /**
   * A row's measured height, or null once it's one line again; within half a pixel of the line
   * height is one line. Returns how far the rows after it moved.
   */
  measure(entry: LogEntry, px: number | null): number {
    const size = px === null || Math.abs(px - this.rowPx) < 0.5 ? null : px;
    const known = this.sizes.get(entry);
    if (size === null) {
      if (known === undefined) return 0;
      this.sizes.delete(entry);
    } else {
      if (known === size) return 0;
      this.sizes.set(entry, size);
    }
    const place = this.placeOf(entry);
    if (place < 0) return 0;
    const before = this.heights.get(place);
    const after = size ?? this.rowPx;
    this.heights.set(place, after);
    return after - before;
  }

  /** Where the row at `index` starts, in pixels from the top of the list. */
  offset(index: number): number {
    return this.heights.sum(this.rowHead + index) - this.base;
  }

  /** Where the row showing `entry` starts, or -1 when it isn't shown. */
  offsetOf(entry: LogEntry): number {
    const place = this.placeOf(entry);
    return place < 0 ? -1 : this.heights.sum(place) - this.base;
  }

  height(index: number): number {
    return this.heights.get(this.rowHead + index);
  }

  get totalHeight(): number {
    return this.heights.sum(this.rows.length) - this.base;
  }

  /** The height of the rows dropped from the top as older lines left, in all, so a list can keep its place. */
  get droppedHeight(): number {
    return this.dropped;
  }

  /** The row at `y` pixels from the top, or the nearest one there is. */
  indexAt(y: number): number {
    const n = this.length;
    if (!n) return 0;
    return Math.min(n - 1, Math.max(0, this.heights.fit(Math.max(0, y) + this.base) - this.rowHead));
  }

  // ───────────── Inside ─────────────

  private placement(entry: LogEntry): Placement {
    const { hidden, match, levels } = this.filters;
    if (hidden.size && hidden.has(entry.source)) return 0;
    // A gap shows whatever the filters, since the lines it stands for might have matched.
    if (entry.skipped) return 2;
    if (match && !match(entry)) return 0;
    if (levels.size && (!entry.bucket || !levels.has(entry.bucket))) return 1;
    return 2;
  }

  private count(entry: LogEntry, where: Placement, sign: 1 | -1) {
    if (entry.skipped) {
      this.skippedLines += sign * entry.skipped;
      return;
    }
    const size = 1 + entry.more.length;
    this.allLines += sign * size;
    if (entry.bucket) {
      this.levelled += sign;
      if (where) this.levelCounts[entry.bucket] += sign;
    }
    if (size > 1 || entry.structured) this.openable += sign;
    if (entry.format) {
      const n = (this.formatCounts.get(entry.format) ?? 0) + sign;
      if (n > 0) this.formatCounts.set(entry.format, n);
      else this.formatCounts.delete(entry.format);
    }
  }

  /** Counts an entry and shows it if the filters let it through. */
  private show(entry: LogEntry) {
    const where = this.placement(entry);
    this.count(entry, where, 1);
    if (where !== 2) return;
    const place = this.rows.length;
    this.rows.push(entry);
    this.places.set(entry, place + this.moved);
    this.heights.set(place, this.sizes.get(entry) ?? this.rowPx);
    this.shownLines += linesIn(entry);
    if (entry.bucket === "errors") this.errs.push(place);
  }

  /** Keeps the rows before place `n`. */
  private truncateRows(n: number) {
    for (let p = n; p < this.rows.length; p++) {
      this.shownLines -= linesIn(this.rows[p]);
      this.heights.set(p, 0);
    }
    this.rows.length = n;
    while (this.errs.length > this.errHead && this.errs[this.errs.length - 1] >= n) this.errs.pop();
  }

  /** Drops the oldest entries past `max`. The oldest entry shown is always the first row. */
  private trim() {
    while (this.items.length - this.head > this.max) {
      const entry = this.items[this.head];
      const where = this.placement(entry);
      this.count(entry, where, -1);
      this.trimmed += linesIn(entry);
      if (where === 2) {
        this.shownLines -= linesIn(entry);
        if (entry.bucket === "errors") this.errHead++;
        const height = this.heights.get(this.rowHead);
        this.base += height;
        this.dropped += height;
        this.rowHead++;
      }
      this.head++;
    }
    if (this.head > COMPACT_AT && this.head * 2 > this.items.length) {
      this.items = this.items.slice(this.head);
      this.head = 0;
    }
    if (this.rowHead > COMPACT_AT && this.rowHead * 2 > this.rows.length) {
      const drop = this.rowHead;
      this.rows = this.rows.slice(drop);
      this.errs = this.errs.slice(this.errHead).map((p) => p - drop);
      this.errHead = 0;
      this.heights.rebase(drop, this.rows.length);
      this.moved += drop;
      this.rowHead = 0;
      this.base = 0;
    }
  }

  /** Counts and places every entry again, as new filters need. */
  private recount() {
    this.rows = [];
    this.rowHead = 0;
    this.errs = [];
    this.errHead = 0;
    this.heights = new Heights(this.held);
    this.base = 0;
    this.levelCounts = { errors: 0, warnings: 0, info: 0, debug: 0 };
    this.formatCounts.clear();
    this.shownLines = 0;
    this.allLines = 0;
    this.levelled = 0;
    this.openable = 0;
    this.skippedLines = 0;
    for (let i = this.head; i < this.items.length; i++) this.show(this.items[i]);
  }

  /** Sets every row's height again, after the line height or the measured rows changed. */
  private relayout() {
    const { rows, rowHead, sizes, rowPx } = this;
    this.heights = new Heights(rows.length, (p) => (p < rowHead ? 0 : (sizes.get(rows[p]) ?? rowPx)));
    this.base = 0;
  }

  private placeOf(entry: LogEntry): number {
    const at = this.places.get(entry);
    if (at === undefined) return -1;
    const place = at - this.moved;
    return place >= this.rowHead && place < this.rows.length && this.rows[place] === entry ? place : -1;
  }

  /** The first error, counted from `errHead`, whose row is at `place` or after it. */
  private firstError(place: number): number {
    let lo = this.errHead;
    let hi = this.errs.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.errs[mid] < place) lo = mid + 1;
      else hi = mid;
    }
    return lo - this.errHead;
  }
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
export function formatSummary(formats: ReadonlyMap<string, number>, count: (n: number) => string): { label: string; detail: string } | null {
  const ranked = [...formats.entries()].sort((a, b) => b[1] - a[1]);
  if (ranked.length === 0) return null;
  const rest = ranked.length - 1;
  const first = formatName(ranked[0][0]);
  return {
    label: rest ? t("logs.formatSummary.more", { one: "{{format}} + {{count}} more", other: "{{format}} + {{count}} more" }, { format: first, count: rest }) : first,
    detail: ranked.map(([key, n]) => t("logs.formatSummary.entries", { one: "{{format}}: {{entries}} entry", other: "{{format}}: {{entries}} entries" }, { format: formatName(key), count: n, entries: count(n) })).join("\n"),
  };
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
