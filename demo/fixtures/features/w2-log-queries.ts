/**
 * Log queries and alert rules (docs/specs/w2-log-queries.md) for the demo.
 *
 * The Logs tab's query runs in the backend's view of the lines a follow sends
 * (src-tauri/src/logquery). Here the same happens in the window: `feedLogView` numbers each line
 * for its view and marks whether its entry matches, as the backend does, and the query, summary
 * and suggestion commands read those views. The language follows the backend's closely enough for
 * the docs' examples, the flows and the screenshots.
 *
 * Alert rules (`?flags=log-alerts`, or turned on in Labs): shop has a rule for checkout errors
 * that calls a Slack webhook, and shop-worker-1 one that fires when its heartbeat stops.
 */
import type { EngineErrorPayload, EngineKind, LogLine } from "../../../src/lib/api";
import type { FeaturesView } from "../../../src/lib/features";
import type { Insight } from "../../../src/lib/insights";
import { firingHref, firingPlace, kubeApp, type AlertDraft, type AlertFiring, type AlertRule, type AlertRuleView, type AlertsView, type AlertStatus, type AlertWhen, type WebhookDelivery } from "../../../src/lib/logalerts";
import { lex, type FeedSpec, type FieldCatalog, type FieldInfo, type LogSummary, type QueryScope, type SavedQuery, type Token, type TopValue, type TopValues } from "../../../src/lib/logquery";
import { internals, whenListening, type Handler } from "../plumbing";
import { MIN } from "../util";
import { scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "log-alerts",
    title: "Log alert rules",
    summary: "Checks the logs of the containers your rules name and notifies you when a rule fires.",
    effects: [
      { kind: "background", text: "Follows the logs your rules name in the background" },
      { kind: "sends", text: "Calls a rule's webhook over HTTPS when it fires" },
    ],
    docs: "container-details#alert-rules",
  },
];

export const scenarios = {
  "w2-log-queries-empty": "Log alert rules on, with no rules and no saved queries yet",
  "w2-log-queries-fired": "Log alert rules on, and shop's Checkout errors rule fires a few seconds after the demo loads",
  "w2-log-queries-webhook-failed": "Log alert rules on, and the last call to Checkout errors' webhook failed",
  "w2-log-queries-save-fails": "Saving a query or an alert rule fails, as when the data folder can't be written",
};

const empty = scenario === "w2-log-queries-empty";
const saveFails = scenario === "w2-log-queries-save-fails";
const ioError: EngineErrorPayload = { code: "io", message: "Quayside couldn't save it: the data folder is read-only.", detail: null };
const invalid = (message: string): EngineErrorPayload => ({ code: "invalidInput", message, detail: null });

// ───────────── The query language ─────────────

/** Where an entry's words, fields, level, source and time are, for a query to read. */
interface Ctx {
  line: LogLine;
  more: string[];
  source: string;
  time: number | null;
}

type Pred = (e: Ctx) => boolean;

class QueryError {
  constructor(
    readonly message: string,
    readonly at: number,
    readonly len: number,
  ) {}
}

interface Compiled {
  text: string;
  pred: Pred;
  hasTime: boolean;
}

const LEVELS = ["trace", "debug", "info", "warn", "error", "fatal"];
const LEVEL_ALIASES: Record<string, string> = { warning: "warn", err: "error", crit: "fatal", critical: "fatal", panic: "fatal", dbg: "debug", information: "info" };
const levelRank = (word: string) => LEVELS.indexOf(LEVEL_ALIASES[word.toLowerCase()] ?? word.toLowerCase());

const num = (s: string) => (/^[-+]?(\d+(\.\d*)?|\.\d+)(e[-+]?\d+)?$/i.test(s.trim()) ? Number(s) : null);

function glob(pattern: string, anchored: boolean): RegExp {
  const body = pattern
    .split("*")
    .map((p) => p.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
    .join(".*");
  return new RegExp(anchored ? `^${body}$` : body, "i");
}

function hay(e: Ctx): string {
  return [e.line.text, e.line.message ?? "", ...(e.line.fields ?? []).flat(), ...e.more].join("\n").toLowerCase();
}

/** A field's value on an entry: pseudo-fields first, then as written, in any case, or by its last dotted part. */
function fieldOf(e: Ctx, name: string): string | undefined {
  const lower = name.toLowerCase();
  if (lower === "message" || lower === "msg") return e.line.message ?? e.line.text;
  if (lower === "text" || lower === "line") return e.line.text;
  if (lower === "stream") return e.line.stream;
  if (lower === "format") return e.line.format ?? "text";
  const fields = e.line.fields ?? [];
  return (
    fields.find(([k]) => k === name)?.[1] ?? fields.find(([k]) => k.toLowerCase() === lower)?.[1] ?? fields.find(([k]) => k.toLowerCase().split(".").at(-1) === lower)?.[1]
  );
}

function compare(op: string, actual: string, value: string, quoted: boolean): boolean {
  const a = num(actual);
  const v = num(value);
  switch (op) {
    case ":":
      if (a !== null && v !== null) return a === v;
      return !quoted && value.includes("*") ? glob(value, false).test(actual) : actual.toLowerCase().includes(value.toLowerCase());
    case "=":
      if (a !== null && v !== null) return a === v;
      return !quoted && value.includes("*") ? glob(value, true).test(actual) : actual.toLowerCase() === value.toLowerCase();
    case "~":
      return new RegExp(value, "i").test(actual);
    case ">":
      return a !== null && a > v!;
    case ">=":
      return a !== null && a >= v!;
    case "<":
      return a !== null && a < v!;
    case "<=":
      return a !== null && a <= v!;
    default:
      return false;
  }
}

function fieldPred(t: Token, op: Token, value: Token): Pred {
  const name = t.text;
  const lower = name.toLowerCase();
  const negated = op.text === "!=" || op.text === "!~";
  const base = op.text === "!=" ? "=" : op.text === "!~" ? "~" : op.text;
  const quoted = !!value.quoted;
  const err = (message: string) => new QueryError(message, t.at, value.at + value.len - t.at);
  if (base === "~") {
    if (value.text.length > 500) throw err("A regular expression can be up to 500 characters.");
    try {
      new RegExp(value.text, "i");
    } catch {
      throw err("This isn't a regular expression Quayside can read.");
    }
  }
  if ([">", ">=", "<", "<="].includes(base) && num(value.text) === null && !(lower === "level" && levelRank(value.text) >= 0)) {
    throw err(`Use a number after ${name}${op.text}, like ${name}${op.text}500.`);
  }
  let test: (e: Ctx) => boolean | null;
  if (lower === "level") {
    const want = levelRank(value.text);
    test = (e) => {
      if (!e.line.level) return null;
      const rank = LEVELS.indexOf(e.line.level);
      if (base === "~") return new RegExp(value.text, "i").test(e.line.level);
      if (want < 0) return false;
      return base === ">" ? rank > want : base === ">=" ? rank >= want : base === "<" ? rank < want : base === "<=" ? rank <= want : rank === want;
    };
  } else if (lower === "service" || lower === "source" || lower === "container") {
    test = (e) => compare(base, e.source, value.text, quoted) || (fieldOf(e, name) !== undefined && compare(base, fieldOf(e, name)!, value.text, quoted));
  } else {
    test = (e) => {
      const actual = fieldOf(e, name);
      return actual === undefined ? null : compare(base, actual, value.text, quoted);
    };
  }
  // `name:value` on a line without that field finds the words "name:value", as in host:port.
  const literal = op.text === ":" && !quoted && !t.quoted ? `${name}:${value.text}`.toLowerCase() : null;
  return (e) => {
    const r = test(e);
    if (r === null) return negated ? true : literal !== null && hay(e).includes(literal);
    return negated ? !r : r;
  };
}

/** Milliseconds ago for `15m`, `-2h`, `now`; a bare number is minutes. */
function ago(text: string): number | null {
  const t = text.trim();
  if (t === "now") return 0;
  const m = /^[-+]?(\d+(?:\.\d+)?)([smhdw]?)$/.exec(t);
  if (!m) return null;
  const unit = { s: 1_000, m: 60_000, h: 3_600_000, d: 86_400_000, w: 604_800_000, "": 60_000 }[m[2] as "s"];
  const ms = Number(m[1]) * unit;
  return ms <= 366 * 86_400_000 ? ms : null;
}

function timePred(t: Token, now: number): Pred {
  const [a, b] = t.text.slice(1).split("..");
  let from = ago(a);
  let to = b === undefined ? null : ago(b);
  if (from === null || (b !== undefined && to === null)) throw new QueryError("Write a time range like @-15m, @-2h or @-1h..-30m.", t.at, t.len);
  if (to !== null && to > from) [from, to] = [to, from];
  const start = now - from;
  const end = to === null ? Infinity : now - to;
  return (e) => e.time !== null && e.time >= start && e.time <= end;
}

/** A query as a predicate, `null` for an empty one. Throws a `QueryError` with where it is. */
function compile(query: string, now: number): Compiled | null {
  const end = query.length;
  if ([...query].length > 2_000) throw new QueryError("A query can be up to 2,000 characters.", 0, end);
  const tokens = lex(query);
  if (!tokens.length) return null;
  let i = 0;
  let hasTime = false;
  const peek = () => tokens[i] as Token | undefined;
  const missing = () => new QueryError("Something is missing at the end.", end, 0);
  const at = (message: string, t: Token) => new QueryError(message, t.at, t.len);

  const anyOf = (): Pred => {
    const sides = [allOf()];
    while (peek()?.kind === "or") {
      const or = tokens[i++];
      const next = peek();
      if (!next || next.kind === "or" || next.kind === "close") throw at("OR needs something on each side.", or);
      sides.push(allOf());
    }
    return sides.length === 1 ? sides[0] : (e) => sides.some((s) => s(e));
  };
  const allOf = (): Pred => {
    const terms: Pred[] = [];
    for (let t = peek(); t; t = peek()) {
      if (t.kind === "or" || t.kind === "close") break;
      if (t.kind === "and") {
        i++;
        const next = peek();
        if (!terms.length || !next || next.kind === "or" || next.kind === "close" || next.kind === "and") throw at("AND needs something on each side.", t);
        continue;
      }
      terms.push(unary());
    }
    if (!terms.length) {
      const t = peek();
      if (t?.kind === "close") throw at("This ) has no ( before it.", t);
      if (t) throw at(`${t.text} needs something on each side.`, t);
      throw missing();
    }
    return terms.length === 1 ? terms[0] : (e) => terms.every((p) => p(e));
  };
  const unary = (): Pred => {
    const t = peek();
    if (!t) throw missing();
    if (t.kind !== "not") return atom();
    i++;
    const next = peek();
    if (!next || next.kind === "or" || next.kind === "and" || next.kind === "close") throw at("Put a word or a field after -.", t);
    const inner = unary();
    return (e) => !inner(e);
  };
  const atom = (): Pred => {
    const t = tokens[i++];
    if (!t) throw missing();
    switch (t.kind) {
      case "open": {
        const next = peek();
        if (!next) throw at("Add a ) to close this group.", t);
        if (next.kind === "close") throw new QueryError("Put something between ( and ).", t.at, 2);
        const inner = anyOf();
        if (tokens[i++]?.kind !== "close") throw at("Add a ) to close this group.", t);
        return inner;
      }
      case "word":
      case "phrase": {
        if (t.open) throw at('Add a " to close this phrase.', t);
        if (!t.text.trim()) throw at("Put words between the quotes.", t);
        const needle = t.text.toLowerCase();
        return (e) => hay(e).includes(needle);
      }
      case "field": {
        const op = tokens[i++];
        const value = tokens[i++];
        if (!op || !value) throw at("Add an operator and a value.", t);
        if (value.open) throw at('Add a " to close this value.', value);
        if (value.text === "" && !value.quoted) throw new QueryError(`Add a value after ${t.quoted ? `"${t.text}"` : t.text}${op.text}.`, op.at, op.len);
        return fieldPred(t, op, value);
      }
      case "time":
        hasTime = true;
        return timePred(t, now);
      case "close":
        throw at("This ) has no ( before it.", t);
      case "or":
      case "and":
        throw at(`${t.text} needs something on each side.`, t);
      default:
        throw at("Something is out of place here.", t);
    }
  };
  const pred = anyOf();
  const left = peek();
  if (left) throw at("This ) has no ( before it.", left);
  return { text: query.trim(), pred, hasTime };
}

function tryCompile(query: string): { compiled: Compiled | null } | { error: QueryError } {
  try {
    return { compiled: compile(query, Date.now()) };
  } catch (e) {
    if (e instanceof QueryError) return { error: e };
    throw e;
  }
}

// ───────────── Views ─────────────

interface Entry {
  seq: number;
  moreSeq: number[];
  ctx: Ctx;
  matched: boolean;
}

interface View {
  keep: number;
  next: number;
  entries: Entry[];
  names: Map<string, string>;
  /** The entry each source's stream continues. */
  open: Map<string, Entry>;
  query: Compiled | null;
}

const views = new Map<string, View>();

function viewOf(id: string): View {
  let v = views.get(id);
  if (!v) {
    v = { keep: 50_000, next: 1, entries: [], names: new Map(), open: new Map(), query: null };
    views.set(id, v);
  }
  return v;
}

const isSpec = (spec: unknown): spec is FeedSpec => !!spec && typeof spec === "object" && typeof (spec as FeedSpec).id === "string";

/**
 * A batch on its way to the window through a Logs tab's view: each line gets its number, and
 * while a query is set, whether its entry matches. handlers.ts's follows send every batch here.
 */
export function feedLogView(spec: unknown, batch: LogLine[]): LogLine[] {
  if (!isSpec(spec)) return batch;
  const v = viewOf(spec.id);
  v.keep = Math.max(1_000, Math.min(1_000_000, spec.keep || 50_000));
  v.names.set(spec.source, spec.name);
  const out = batch.map((line) => {
    const seq = v.next++;
    const key = `${spec.source}\n${line.stream}`;
    const open = line.cont ? v.open.get(key) : undefined;
    if (open) {
      open.ctx.more.push(line.text);
      open.moreSeq.push(seq);
      if (!v.query) return { ...line, seq };
      open.matched = v.query.pred(open.ctx);
      return { ...line, seq, q: open.matched };
    }
    const ctx: Ctx = { line, more: [], source: spec.name, time: line.timestamp ? Date.parse(line.timestamp) : null };
    const entry: Entry = { seq, moreSeq: [], ctx, matched: v.query ? v.query.pred(ctx) : true };
    v.entries.push(entry);
    v.open.set(key, entry);
    return v.query ? { ...line, seq, q: entry.matched } : { ...line, seq };
  });
  if (v.entries.length > v.keep) v.entries.splice(0, v.entries.length - v.keep);
  return out;
}

function base64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function setQuery(v: View, compiled: Compiled | null) {
  const started = performance.now();
  v.query = compiled;
  const through = v.next - 1;
  let base = v.next;
  for (const e of v.entries) base = Math.min(base, e.seq);
  const bits = new Uint8Array(Math.ceil(Math.max(0, through + 1 - base) / 8));
  const set = (seq: number) => {
    if (seq >= base && seq <= through) bits[(seq - base) >> 3] |= 1 << ((seq - base) & 7);
  };
  let entries = 0;
  let lines = 0;
  let totalLines = 0;
  for (const e of v.entries) {
    totalLines += 1 + e.ctx.more.length;
    e.matched = compiled ? compiled.pred(e.ctx) : true;
    if (!e.matched) continue;
    entries++;
    lines += 1 + e.ctx.more.length;
    set(e.seq);
    e.moreSeq.forEach(set);
  }
  return { cleared: !compiled, base, through, bits: compiled ? base64(bits) : "", entries, lines, total: v.entries.length, totalLines, tookMs: performance.now() - started };
}

// ───────────── Summaries and suggestions ─────────────

const STEPS = [1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 900_000, 1_800_000, 3_600_000, 7_200_000, 10_800_000, 21_600_000, 43_200_000, 86_400_000, 172_800_000, 604_800_000];
const bucketOf = (level: string | undefined) => (level === "fatal" || level === "error" ? 0 : level === "warn" ? 1 : level === "info" ? 2 : level === "debug" || level === "trace" ? 3 : 4);

function valueOf(e: Ctx, name: string): string | undefined {
  if (name === "service") return e.source;
  if (name === "level") return e.line.level;
  if (name === "stream") return e.line.stream;
  const fields = e.line.fields ?? [];
  return fields.find(([k]) => k === name)?.[1] ?? fields.find(([k]) => k.toLowerCase() === name.toLowerCase())?.[1];
}

function countFields(entries: Ctx[]): FieldInfo[] {
  const seen = new Map<string, [number, number]>();
  for (const e of entries) {
    for (const [k, v] of e.line.fields ?? []) {
      const slot = seen.get(k) ?? [0, 0];
      slot[0]++;
      if (num(v) !== null) slot[1]++;
      seen.set(k, slot);
    }
  }
  return [...seen]
    .map(([name, [count, numbers]]) => ({ name, count, numeric: count >= 3 && numbers * 10 >= count * 9 }))
    .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
}

const lastPart = (name: string) => (name.split(".").at(-1) ?? name).toLowerCase();
const soundsLikeDuration = (name: string) => {
  const n = lastPart(name);
  return ["duration", "elapsed", "latency", "took", "responsetime", "response_time", "time_ms", "millis"].some((w) => n.includes(w)) || n.endsWith("ms") || n.endsWith("_s") || n.endsWith("seconds");
};
const notAMeasure = (name: string) => {
  const n = lastPart(name);
  return n.endsWith("id") || n.endsWith("code") || n.endsWith("status") || n === "port" || n === "v" || n === "version" || n === "time" || n === "ts" || n.endsWith("timestamp");
};

function top(matched: Ctx[], field: string): TopValues {
  const counts = new Map<string, number>();
  let missing = 0;
  for (const e of matched) {
    const v = valueOf(e, field);
    if (v === undefined) missing++;
    else counts.set(v, (counts.get(v) ?? 0) + 1);
  }
  const ranked = [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const values: TopValue[] = ranked.slice(0, 10).map(([value, count]) => ({ value: value.slice(0, 200), count }));
  return { field, values, other: ranked.slice(10).reduce((n, [, c]) => n + c, 0), missing, distinct: counts.size, capped: false };
}

function summarize(v: View, query: string, topField: string | null, numericField: string | null): LogSummary {
  const own = v.query?.text === query.trim();
  const compiled = own ? v.query : compile(query, Date.now());
  const matched = v.entries.filter((e) => (own ? e.matched : compiled ? compiled.pred(e.ctx) : true)).map((e) => e.ctx);
  const sources = new Set(matched.map((e) => e.source)).size;
  const fields: FieldInfo[] = [
    ...(sources > 1 ? [{ name: "service", count: matched.length, numeric: false }] : []),
    ...(matched.some((e) => e.line.level) ? [{ name: "level", count: matched.length, numeric: false }] : []),
    ...(matched.length ? [{ name: "stream", count: matched.length, numeric: false }] : []),
    ...countFields(matched),
  ];
  const pickTop = () => {
    if (sources > 1) return "service";
    const floor = Math.max(3, Math.floor(matched.length / 10));
    for (const f of fields.filter((f) => !f.numeric && f.count >= floor)) {
      const distinct = new Set(matched.slice(-2_000).map((e) => valueOf(e, f.name)).filter((x) => x !== undefined)).size;
      if (distinct >= 2 && distinct <= 30) return f.name;
    }
    return matched.some((e) => e.line.level) ? "level" : null;
  };
  const pickNumeric = () => {
    const candidates = fields.filter((f) => f.numeric && !notAMeasure(f.name));
    return (candidates.find((f) => soundsLikeDuration(f.name)) ?? candidates[0])?.name ?? null;
  };
  const times = matched.map((e) => e.time).filter((t): t is number => t !== null);
  let histogram: LogSummary["histogram"] = null;
  if (times.length) {
    const lo = Math.min(...times);
    const hi = Math.max(...times);
    const span = Math.max(1, hi - lo);
    const step = STEPS.find((s) => Math.floor(span / s) < 60) ?? STEPS[STEPS.length - 1];
    const from = Math.floor(lo / step) * step;
    const counts = Array.from({ length: Math.min(61, Math.floor((hi - from) / step) + 1) }, () => [0, 0, 0, 0, 0] as [number, number, number, number, number]);
    let untimed = 0;
    for (const e of matched) {
      if (e.time === null) untimed++;
      else counts[Math.min(counts.length - 1, Math.floor((e.time - from) / step))][bucketOf(e.line.level)]++;
    }
    histogram = { from, step, counts, untimed };
  }
  const topName = topField ?? pickTop();
  const numName = numericField ?? pickNumeric();
  let numbers: LogSummary["numbers"] = null;
  if (numName) {
    const values = matched
      .map((e) => valueOf(e, numName))
      .map((x) => (x === undefined ? null : num(x)))
      .filter((x): x is number => x !== null)
      .sort((a, b) => a - b);
    if (values.length) {
      const n = values.length;
      const q = (p: number) => values[Math.min(n, Math.max(1, Math.ceil(p * n))) - 1];
      const [min, max] = [values[0], values[n - 1]];
      const spread = new Array(24).fill(0);
      const width = (max - min) / 24;
      for (const x of values) spread[width > 0 ? Math.min(23, Math.floor((x - min) / width)) : 0]++;
      numbers = { field: numName, count: n, min, max, mean: values.reduce((a, b) => a + b, 0) / n, p50: q(0.5), p90: q(0.9), p95: q(0.95), p99: q(0.99), spread };
    }
  }
  return { entries: matched.length, total: v.entries.length, histogram, fields, top: topName ? top(matched, topName) : null, numbers };
}

function catalog(v: View, field: string | null): FieldCatalog {
  const recent = v.entries.slice(-20_000).map((e) => e.ctx);
  const sources = [...new Set(v.entries.map((e) => e.ctx.source))];
  const fields: FieldInfo[] = [
    ...(sources.length > 1 ? [{ name: "service", count: recent.length, numeric: false }] : []),
    ...(recent.some((e) => e.line.level) ? [{ name: "level", count: recent.length, numeric: false }] : []),
    ...countFields(recent),
  ].slice(0, 60);
  return { fields, values: field ? top(recent, field).values.slice(0, 20) : [], sources };
}

// ───────────── Saved queries ─────────────

const scopeKey = (s: QueryScope) => `${s.kind}:${s.name}`;
const saved = new Map<string, SavedQuery[]>();
if (!empty) {
  const shop: QueryScope = { kind: "app", name: "shop" };
  saved.set(scopeKey(shop), [
    { id: "q3", scope: shop, name: "Slow checkouts", query: "req.url:/checkout responseTime>100", createdMs: Date.now() - 2 * 86_400_000 },
    { id: "q2", scope: shop, name: "Errors without health checks", query: "level>=error -health", createdMs: Date.now() - 6 * 86_400_000 },
    { id: "q1", scope: shop, name: "Worker failures", query: 'service:worker ("job failed" OR "supplier slow")', createdMs: Date.now() - 9 * 86_400_000 },
  ]);
}

function saveQuery(a: Record<string, unknown>): SavedQuery[] | Promise<never> {
  const scope = a.scope as QueryScope;
  const name = String(a.name ?? "").trim();
  const query = String(a.query ?? "").trim();
  if (saveFails) return Promise.reject(ioError);
  if (!name) return Promise.reject(invalid("Name the query."));
  if (name.length > 60) return Promise.reject(invalid("A name can be up to 60 characters."));
  const c = tryCompile(query);
  if ("error" in c) return Promise.reject(invalid(`The query doesn't read: ${c.error.message}`));
  if (!c.compiled) return Promise.reject(invalid("Write a query to save."));
  const list = saved.get(scopeKey(scope)) ?? [];
  const same = list.find((q) => q.name.toLowerCase() === name.toLowerCase());
  const next = same
    ? list.map((q) => (q === same ? { ...q, name, query, createdMs: Date.now() } : q))
    : [{ id: `q${Date.now().toString(16)}`, scope, name, query, createdMs: Date.now() }, ...list];
  saved.set(scopeKey(scope), next.sort((x, y) => y.createdMs - x.createdMs));
  return saved.get(scopeKey(scope))!;
}

/** Undo for a removed saved query, as the backend does it: back with its id and time, so it's where it was. `log_query_restore` is answered in a11y-gaps-2.ts. */
export function restoreSavedQuery(q: SavedQuery): SavedQuery[] | Promise<never> {
  const key = scopeKey(q.scope);
  const list = saved.get(key) ?? [];
  if (list.some((x) => x.id === q.id)) return list;
  if (list.some((x) => x.name.toLowerCase() === q.name.trim().toLowerCase())) return Promise.reject(invalid(`${q.name} was saved again since, so the one you removed can't come back.`));
  const c = tryCompile(q.query);
  if ("error" in c) return Promise.reject(invalid(`The query doesn't read: ${c.error.message}`));
  if (!c.compiled) return Promise.reject(invalid("Write a query to save."));
  saved.set(key, [...list, q].sort((x, y) => y.createdMs - x.createdMs));
  return saved.get(key)!;
}

// ───────────── Alert rules ─────────────

const SHOP_CONTAINERS = ["shop-web-1", "shop-api-1", "shop-worker-1", "shop-db-1", "shop-cache-1"];

export interface DemoRule extends AlertRule {
  fired: AlertFiring[];
  delivery?: WebhookDelivery;
}

/**
 * What a rule of another kind follows, and why it can't: rules on pods, dev containers and
 * Kubernetes apps (log-alerts-everywhere.ts). A hook answers null for rules it doesn't know.
 */
export const alertStatusHooks: ((rule: AlertRule) => Promise<Pick<AlertStatus, "following" | "problem" | "context"> | null>)[] = [];
/** Told of each rule saved, as the backend starts following it. */
export const alertSavedHooks: ((rule: AlertRule) => void)[] = [];

const firedAt = Date.now() - 4 * MIN * 1000;
const checkoutFiring = (at: number): AlertFiring => ({
  rule: "r-checkout",
  ruleName: "Checkout errors",
  at,
  engine: "wslc",
  scope: { kind: "app", name: "shop" },
  container: "shop-api-1",
  kind: "atLeast",
  matches: 3,
  minutes: 10,
  query: "level>=error service:api",
  lines: ['{"level":50,"msg":"checkout failed","reqId":"9f3a2c1d","orderId":10424,"err":{"type":"PaymentDeclinedError","message":"card_declined"}}'],
  changes: ["7 min before: You recreated api (Apply Changes)"],
});

let rules: DemoRule[] = empty
  ? []
  : [
      {
        id: "r-checkout",
        name: "Checkout errors",
        scope: { kind: "app", name: "shop" },
        query: "level>=error service:api",
        when: { kind: "atLeast", count: 3, minutes: 10 },
        webhook: { host: "hooks.slack.com", lines: false },
        enabled: true,
        createdMs: Date.now() - 3 * 86_400_000,
        fired: scenario === "w2-log-queries-webhook-failed" ? [checkoutFiring(firedAt)] : [],
        delivery:
          scenario === "w2-log-queries-webhook-failed"
            ? { at: firedAt + 300, ok: false, status: 404, tookMs: 212, error: "The webhook answered 404." }
            : { at: Date.now() - 2 * 86_400_000, ok: true, status: 200, tookMs: 184 },
      },
      {
        id: "r-heartbeat",
        name: "Worker heartbeat",
        scope: { kind: "container", name: "shop-worker-1" },
        query: "heartbeat",
        when: { kind: "none", minutes: 5 },
        enabled: true,
        createdMs: Date.now() - 6 * 86_400_000,
        fired: [],
      },
    ];

async function alertsOn(): Promise<boolean> {
  const view = (await internals().invoke("features_list")) as FeaturesView | null;
  return view?.features.find((f) => f.id === "log-alerts")?.active ?? false;
}

function following(rule: DemoRule): string[] {
  return rule.scope.kind === "app" ? (rule.scope.name === "shop" ? SHOP_CONTAINERS : []) : [rule.scope.name];
}

async function alertsView(): Promise<AlertsView> {
  const on = await alertsOn();
  const list: AlertRuleView[] = await Promise.all(
    rules.map(async ({ fired, delivery, ...rule }) => {
      const running = on && rule.enabled;
      let other: Pick<AlertStatus, "following" | "problem" | "context"> | null = null;
      for (const hook of alertStatusHooks) other ??= running ? await hook(rule) : null;
      const status: AlertStatus = {
        following: running ? (other?.following ?? following({ ...rule, fired, delivery })) : [],
        fired: fired.slice(0, 20),
        ...(delivery && rule.webhook ? { webhook: delivery } : {}),
        ...(other?.problem ? { problem: other.problem } : {}),
        ...(other?.context ? { context: other.context } : {}),
      };
      return { ...rule, status };
    }),
  );
  return { on, ...(on ? {} : { refusal: "Turn on Log alert rules in Settings > Labs first." }), rules: list };
}

/** Rules another feature's scenario starts with. */
export function seedAlertRules(list: DemoRule[]) {
  rules = [...rules, ...list];
}

/** A rule fires, as the backend tells the window: its history, the toast and the insight. */
export function fireAlert(firing: AlertFiring, delivery?: WebhookDelivery) {
  const rule = rules.find((r) => r.id === firing.rule);
  if (rule) {
    rule.fired = [firing, ...rule.fired];
    if (delivery) rule.delivery = delivery;
  }
  void internals().invoke("plugin:event|emit", { event: "log-alerts://fired", payload: firing });
  void internals().invoke("plugin:event|emit", { event: "log-alerts://changed", payload: null });
}

const refuseOff = async () => {
  if (!(await alertsOn())) throw invalid("Turn on Log alert rules in Settings > Labs first.");
};

function checkWebhook(url: string): string {
  const u = url.trim();
  if (!u) throw invalid("Add the webhook's address.");
  let parsed: URL;
  try {
    parsed = new URL(u);
  } catch {
    throw invalid("That isn't a web address. A webhook's starts with https://.");
  }
  if (parsed.protocol !== "https:") throw invalid("Quayside calls webhooks over HTTPS only, so the address starts with https://.");
  if (!parsed.hostname) throw invalid("Add the webhook's host, as in https://hooks.example.com/….");
  return parsed.port ? `${parsed.hostname}:${parsed.port}` : parsed.hostname;
}

function checkDraft(d: AlertDraft) {
  const name = d.name.trim();
  if (!name) throw invalid("Name the rule.");
  if (name.length > 80) throw invalid("A rule's name can be up to 80 characters.");
  if (d.scope.kind === "app" && d.scope.name.startsWith("k8s/") && !/^k8s\/[^/]+\/[^/]+$/.test(d.scope.name)) throw invalid("A Kubernetes app is named k8s/<namespace>/<name>.");
  const c = tryCompile(d.query);
  if ("error" in c) throw invalid(`The query doesn't read: ${c.error.message}`);
  if (!c.compiled) throw invalid("Write the query the rule looks for.");
  if (c.compiled.hasTime) throw invalid("A rule counts within its own minutes, so leave @ times out of its query.");
  if (d.when.kind === "atLeast" && !(d.when.count >= 1 && d.when.count <= 10_000)) throw invalid("A rule counts from 1 to 10,000 lines.");
  if (!(d.when.minutes >= 1 && d.when.minutes <= 1_440)) throw invalid("A rule's window is from 1 minute to 24 hours (1,440 minutes).");
}

/** How often a rule would have fired on the times of the lines that match. */
function dryRun(when: AlertWhen, times: number[], from: number, to: number): number[] {
  const win = when.minutes * 60_000;
  const out: number[] = [];
  if (when.kind === "atLeast") {
    let quietUntil = -Infinity;
    for (let i = 0; i < times.length; i++) {
      if (times[i] < quietUntil) continue;
      let n = 0;
      for (let j = i; j >= 0 && times[i] - times[j] < win; j--) n++;
      if (n >= when.count) {
        out.push(times[i]);
        quietUntil = times[i] + win;
      }
    }
  } else {
    let last = from;
    for (const t of [...times, to]) {
      if (t - last >= win) out.push(last + win);
      last = t;
    }
  }
  return out;
}

if (scenario === "w2-log-queries-fired") {
  // The rule fires a little after the app starts listening for firings, so the toast shows over whatever page is open.
  void whenListening("log-alerts://fired").then(() => window.setTimeout(() => fireAlert(checkoutFiring(Date.now()), { at: Date.now(), ok: true, status: 200, tookMs: 173 }), 1_000));
}

/** The insight a rule that fired in the last hour leaves, for demo/fixtures/insights.ts. A Kubernetes app's shows on every engine. */
export function logAlertInsights(engine: EngineKind): Insight[] {
  const out: Insight[] = [];
  for (const rule of rules) {
    const f = rule.fired[0];
    if (!f || (f.engine && f.engine !== engine) || Date.now() - f.at > 60 * MIN * 1000) continue;
    const kube = f.scope.kind === "app" ? kubeApp(f.scope.name) : null;
    const subject: Insight["subject"] =
      f.scope.kind === "container"
        ? { kind: "container", id: f.container ?? f.scope.name, name: f.container ?? f.scope.name }
        : f.scope.kind === "pod"
          ? { kind: "pod", id: f.scope.name, name: f.scope.name }
          : f.scope.kind === "devContainer"
            ? { kind: "app", id: `devcontainer/${f.scope.key}`, name: f.scope.name }
            : { kind: "app", id: f.scope.name, name: kube?.name ?? f.scope.name };
    out.push({
      id: `logAlert:${rule.id}`,
      kind: "logAlert",
      severity: "warning",
      subject,
      title: `${rule.name} fired on ${firingPlace(f)}`,
      detail: `${f.matches} lines matched ${f.query} within ${f.minutes} minutes.`,
      recommendation: "Read the lines that matched, and what changed just before.",
      evidence: [`Matched: ${f.lines[0] ?? f.query}`, ...(f.changes.length ? [`Changes around then: ${f.changes.join("; ")}`] : [])],
      action: { kind: "open", href: firingHref(f), label: "View Logs" },
    });
  }
  return out;
}

// ───────────── Handlers ─────────────

const queryResult = (r: ReturnType<typeof tryCompile>, v: View) =>
  "error" in r
    ? { error: { message: r.error.message, at: r.error.at, len: r.error.len }, cleared: false, base: 0, through: 0, bits: "", entries: 0, lines: 0, total: 0, totalLines: 0, tookMs: 0 }
    : setQuery(v, r.compiled);

export const handlers: Record<string, Handler> = {
  logs_query: (a) => queryResult(tryCompile(String(a.query ?? "")), viewOf(String(a.view))),
  logs_summary: (a) => {
    const r = tryCompile(String(a.query ?? ""));
    if ("error" in r) return Promise.reject(invalid(r.error.message));
    return summarize(viewOf(String(a.view)), String(a.query ?? ""), (a.top as string | null) ?? null, (a.numeric as string | null) ?? null);
  },
  logs_fields: (a) => catalog(viewOf(String(a.view)), (a.field as string | null) ?? null),
  logs_view_close: (a) => void views.delete(String(a.view)),
  logs_view_clear: (a) => {
    const v = views.get(String(a.view));
    if (v) {
      v.entries = [];
      v.open.clear();
    }
    return null;
  },
  logs_query_check: (a) => {
    const r = tryCompile(String(a.query ?? ""));
    return "error" in r ? { error: { message: r.error.message, at: r.error.at, len: r.error.len }, empty: false, hasTime: false } : { empty: !r.compiled, hasTime: !!r.compiled?.hasTime };
  },
  log_queries_list: (a) => saved.get(scopeKey(a.scope as QueryScope)) ?? [],
  log_query_save: (a) => saveQuery(a),
  log_query_delete: (a) => {
    const key = scopeKey(a.scope as QueryScope);
    saved.set(key, (saved.get(key) ?? []).filter((q) => q.id !== a.id));
    return saved.get(key);
  },
  log_alerts_list: () => alertsView(),
  log_alert_save: async (a) => {
    await refuseOff();
    const d = a.draft as AlertDraft;
    if (saveFails) throw ioError;
    checkDraft(d);
    const host = d.webhook.kind === "set" ? checkWebhook(d.webhook.url) : null;
    const previous = d.id ? rules.find((r) => r.id === d.id) : undefined;
    if (d.id && !previous) throw invalid("That rule is gone. It may have been removed in another window.");
    const webhook = d.webhook.kind === "none" ? undefined : d.webhook.kind === "keep" ? (previous?.webhook ? { ...previous.webhook, lines: d.webhook.lines } : undefined) : { host: host!, lines: d.webhook.lines };
    const rule: DemoRule = {
      id: previous?.id ?? `r-${Date.now().toString(16)}`,
      name: d.name.trim(),
      scope: d.scope,
      query: d.query.trim(),
      when: d.when,
      ...(webhook ? { webhook } : {}),
      enabled: d.enabled,
      createdMs: previous?.createdMs ?? Date.now(),
      fired: previous?.fired ?? [],
      delivery: previous?.delivery,
    };
    rules = previous ? rules.map((r) => (r === previous ? rule : r)) : [...rules, rule];
    alertSavedHooks.forEach((hook) => hook(rule));
    return alertsView();
  },
  log_alert_remove: async (a) => {
    await refuseOff();
    rules = rules.filter((r) => r.id !== a.id);
    return alertsView();
  },
  log_alert_toggle: async (a) => {
    await refuseOff();
    const rule = rules.find((r) => r.id === a.id);
    if (!rule) throw invalid("That rule is gone. It may have been removed in another window.");
    rule.enabled = !!a.enabled;
    return alertsView();
  },
  log_alert_test: async (a): Promise<WebhookDelivery> => {
    await refuseOff();
    const d = a.draft as AlertDraft;
    let host: string;
    if (d.webhook.kind === "set") host = checkWebhook(d.webhook.url);
    else if (d.webhook.kind === "keep") {
      const rule = rules.find((r) => r.id === d.id && r.webhook);
      if (!rule?.webhook) throw invalid("This rule has no webhook yet. Add its address.");
      host = rule.webhook.host;
    } else throw invalid("Add the webhook's address.");
    await new Promise((done) => window.setTimeout(done, 350));
    return host.includes("fail") ? { at: Date.now(), ok: false, status: 500, tookMs: 296, error: "The webhook answered 500." } : { at: Date.now(), ok: true, status: 204, tookMs: 182 };
  },
  log_alert_preview: async (a) => {
    await refuseOff();
    const r = tryCompile(String(a.query ?? ""));
    if ("error" in r) throw invalid(r.error.message);
    if (!r.compiled) return { firings: [], count: 0, matches: 0, from: null, to: null };
    const v = viewOf(String(a.view));
    let from = Infinity;
    let to = -Infinity;
    const times: number[] = [];
    for (const e of v.entries) {
      if (e.ctx.time === null) continue;
      from = Math.min(from, e.ctx.time);
      to = Math.max(to, e.ctx.time);
      if (r.compiled.pred(e.ctx)) times.push(e.ctx.time);
    }
    times.sort((x, y) => x - y);
    if (from > to) return { firings: [], count: 0, matches: times.length, from: null, to: null };
    const firings = dryRun(a.when as AlertWhen, times, from, to);
    return { firings: firings.slice(0, 20), count: firings.length, matches: times.length, from, to };
  },
};
