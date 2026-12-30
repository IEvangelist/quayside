/**
 * Log queries (docs/specs/w2-log-queries.md). The query runs in the backend, over the lines a Logs
 * tab's view holds there (src-tauri/src/logquery); this side splits a query into tokens for the
 * field's highlighting and suggestions, keeps which entries match, and edits queries for the
 * summary panel and field values. `lex` mirrors the backend's lexer: both are tested against
 * src-tauri/src/logquery/tokens.json.
 */
import { call } from "./api";
import { t } from "./i18n";

// ───────────── Tokens ─────────────

export type TokenKind = "word" | "phrase" | "field" | "op" | "value" | "not" | "or" | "and" | "open" | "close" | "time";

export interface Token {
  kind: TokenKind;
  /** Where it is in the query, in UTF-16 units, as string indexes count. */
  at: number;
  len: number;
  /** What it says: a phrase or quoted value without its quotes and escapes. */
  text: string;
  quoted?: boolean;
  /** A quote that never closes. */
  open?: boolean;
}

const isSpace = (c: string) => /\s/u.test(c);
const isNameStart = (c: string) => /^[A-Za-z_@$]$/.test(c);
const isNameChar = (c: string) => /^[A-Za-z0-9_.\-@$/]$/.test(c);

/** Splits a query into tokens, never failing: the backend says what's wrong with one. */
export function lex(input: string): Token[] {
  // Code points, each with where it starts in UTF-16 units.
  const chars: string[] = [];
  const at: number[] = [];
  let pos = 0;
  for (const c of input) {
    chars.push(c);
    at.push(pos);
    pos += c.length;
  }
  at.push(pos);
  const out: Token[] = [];
  const token = (kind: TokenKind, from: number, to: number, text: string): Token => ({ kind, at: at[from], len: at[to] - at[from], text });
  const text = (from: number, to: number) => chars.slice(from, to).join("");
  const termEnd = (from: number) => {
    let depth = 0;
    let i = from;
    while (i < chars.length) {
      const c = chars[i];
      if (isSpace(c)) break;
      if (c === "(") depth++;
      else if (c === ")") {
        if (depth === 0) break;
        depth--;
      }
      i++;
    }
    return i;
  };
  const quoted = (from: number): [string, number, boolean] => {
    let s = "";
    let i = from + 1;
    while (i < chars.length) {
      const c = chars[i];
      if (c === "\\" && (chars[i + 1] === '"' || chars[i + 1] === "\\")) {
        s += chars[i + 1];
        i += 2;
        continue;
      }
      if (c === '"') return [s, i + 1, true];
      s += c;
      i++;
    }
    return [s, i, false];
  };
  const op = (i: number): [string, number] | null => {
    const two = (chars[i] ?? "") + (chars[i + 1] ?? "");
    if (two === ">=" || two === "<=" || two === "!=" || two === "!~") return [two, 2];
    const one = chars[i];
    return one === ":" || one === "=" || one === "~" || one === ">" || one === "<" ? [one, 1] : null;
  };
  const value = (from: number): number => {
    if (chars[from] === '"') {
      const [s, end, closed] = quoted(from);
      out.push({ ...token("value", from, end, s), quoted: true, ...(closed ? {} : { open: true }) });
      return end;
    }
    const end = termEnd(from);
    out.push(token("value", from, end, text(from, end)));
    return end;
  };
  let i = 0;
  while (i < chars.length) {
    const c = chars[i];
    if (isSpace(c)) {
      i++;
      continue;
    }
    if (c === "(" || c === ")") {
      out.push(token(c === "(" ? "open" : "close", i, i + 1, c));
      i++;
      continue;
    }
    const next = chars[i + 1];
    if (c === "-" && next !== undefined && !isSpace(next) && next !== "-" && next !== ")") {
      out.push(token("not", i, i + 1, "-"));
      i++;
      continue;
    }
    if (c === '"') {
      const [s, end, closed] = quoted(i);
      const o = closed ? op(end) : null;
      if (o) {
        out.push({ ...token("field", i, end, s), quoted: true });
        out.push(token("op", end, end + o[1], o[0]));
        i = value(end + o[1]);
        continue;
      }
      out.push({ ...token("phrase", i, end, s), quoted: true, ...(closed ? {} : { open: true }) });
      i = end;
      continue;
    }
    if (c === "@" && next !== undefined && (next === "-" || next === "+" || /^[0-9]$/.test(next))) {
      const end = termEnd(i);
      out.push(token("time", i, end, text(i, end)));
      i = end;
      continue;
    }
    let nameEnd = i;
    if (isNameStart(c)) {
      nameEnd++;
      while (nameEnd < chars.length && isNameChar(chars[nameEnd])) nameEnd++;
    }
    const o = nameEnd > i ? op(nameEnd) : null;
    if (o) {
      const after = nameEnd + o[1];
      const path = o[0] === ":" && ((chars[after] === "/" && chars[after + 1] === "/") || chars[after] === "\\");
      if (!path) {
        out.push(token("field", i, nameEnd, text(i, nameEnd)));
        out.push(token("op", nameEnd, after, o[0]));
        i = value(after);
        continue;
      }
    }
    const end = termEnd(i);
    const word = text(i, end);
    out.push(token(word === "OR" ? "or" : word === "AND" ? "and" : "word", i, end, word));
    i = end;
  }
  return out;
}

/** The words and phrases a query looks for (not those it rules out), to mark in matching lines. */
export function wantedText(query: string): string[] {
  const tokens = lex(query);
  const found = new Set<string>();
  const groups: boolean[] = [];
  let negated = false;
  let pending = false;
  for (const t of tokens) {
    switch (t.kind) {
      case "not":
        pending = !pending;
        continue;
      case "open":
        groups.push(negated);
        negated = negated !== pending;
        pending = false;
        continue;
      case "close":
        negated = groups.pop() ?? false;
        continue;
      case "word":
      case "phrase":
        if (!(negated !== pending) && t.text.trim()) found.add(t.text);
        break;
      default:
        break;
    }
    if (t.kind !== "field" && t.kind !== "op") pending = false;
  }
  return [...found].sort((a, b) => b.length - a.length);
}

// ───────────── Editing queries ─────────────

const plainValue = /^[^\s"()\\]+$/;
const plainName = /^[A-Za-z_@$][A-Za-z0-9_.\-@$/]*$/;

/** A value as the query writes it: bare when it can be, quoted otherwise. */
export function quoteValue(value: string): string {
  return plainValue.test(value) && value !== "OR" && value !== "AND" ? value : `"${value.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
}

/** `field=value`, quoting either part when it has to be. */
export function fieldTerm(field: string, value: string, op: string = "="): string {
  const name = plainName.test(field) ? field : `"${field.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
  return `${name}${op}${quoteValue(value)}`;
}

/** Adds a term to a query, unless it's already there. */
export function addTerm(query: string, term: string): string {
  const q = query.trim();
  if (!q) return term;
  if (q.split(/\s+/).includes(term)) return q;
  // A query with OR in it is grouped first, so the term narrows all of it.
  const tokens = lex(q);
  const top = tokens.some((t, i) => t.kind === "or" && depthAt(tokens, i) === 0);
  return top ? `(${q}) ${term}` : `${q} ${term}`;
}

function depthAt(tokens: Token[], index: number): number {
  let depth = 0;
  for (let i = 0; i < index; i++) {
    if (tokens[i].kind === "open") depth++;
    else if (tokens[i].kind === "close") depth = Math.max(0, depth - 1);
  }
  return depth;
}

/** The query with its time range (`@-15m`) replaced, or added; `null` takes it out. */
export function withTime(query: string, range: string | null): string {
  const tokens = lex(query);
  const times = tokens.filter((t) => t.kind === "time");
  let out = query;
  for (const t of [...times].reverse()) out = (out.slice(0, t.at) + out.slice(t.at + t.len)).replace(/\s{2,}/g, " ");
  out = out.trim();
  return range ? (out ? `${out} ${range}` : range) : out;
}

/** A whole number of seconds as the query writes it: `12m`, `90s`, `2h`. */
function span(s: number): string {
  if (s % 86_400 === 0) return `${s / 86_400}d`;
  if (s % 3_600 === 0) return `${s / 3_600}h`;
  if (s % 60 === 0) return `${s / 60}m`;
  return `${s}s`;
}

/**
 * A time range from `from` to `to` (milliseconds since 1970), counted back from `now`. It rounds
 * outward, to whole minutes for a range of a minute or more and to seconds otherwise, so it
 * covers everything between the two.
 */
export function timeRange(from: number, to: number, now: number): string {
  const unit = to - from >= 60_000 ? 60 : 1;
  const start = Math.max(unit, Math.ceil((now - from) / 1000 / unit) * unit);
  const end = Math.floor((now - to) / 1000 / unit) * unit;
  return end <= 0 ? `@-${span(start)}` : `@-${span(start)}..-${span(end)}`;
}

// ───────────── Suggestions ─────────────

export interface FieldInfo {
  name: string;
  count: number;
  numeric: boolean;
}

export interface TopValue {
  value: string;
  count: number;
}

export interface FieldCatalog {
  fields: FieldInfo[];
  values: TopValue[];
  sources: string[];
}

export interface Suggestion {
  kind: "field" | "value" | "time" | "op";
  label: string;
  /** What it adds, in a few words: "412 entries · number". */
  detail?: string;
  /** Replaces query[from, to) with `insert`, and puts the caret after it. */
  insert: string;
  from: number;
  to: number;
}

export type SuggestContext = { kind: "field"; prefix: string; from: number; to: number } | { kind: "value"; field: string; op: string; prefix: string; from: number; to: number } | { kind: "time"; from: number; to: number } | null;

/** What the caret is in: a field name to finish, a value after an operator, a time range, or nothing. */
export function suggestContext(query: string, caret: number): SuggestContext {
  const tokens = lex(query);
  const index = tokens.findIndex((t) => caret >= t.at && caret <= t.at + t.len && t.len > 0);
  const t = index >= 0 ? tokens[index] : undefined;
  const before = query.slice(0, caret);
  if (!t) {
    // After a space, or at the start: any field.
    const prev = tokens.filter((x) => x.at + x.len <= caret).at(-1);
    if (prev?.kind === "op") {
      const field = tokens[tokens.indexOf(prev) - 1];
      if (prev.at + prev.len === caret && field?.kind === "field") return { kind: "value", field: field.text, op: prev.text, prefix: "", from: caret, to: caret };
    }
    if (before === "" || /[\s(]$/.test(before)) return { kind: "field", prefix: "", from: caret, to: caret };
    return null;
  }
  if (t.kind === "time") return { kind: "time", from: t.at, to: t.at + t.len };
  if (t.kind === "value" || (t.kind === "op" && caret === t.at + t.len)) {
    const op = t.kind === "op" ? t : tokens[index - 1];
    const field = tokens[tokens.indexOf(op) - 1];
    if (op?.kind !== "op" || field?.kind !== "field") return null;
    const value = t.kind === "value" ? t : undefined;
    return { kind: "value", field: field.text, op: op.text, prefix: value ? value.text.slice(0, caret - value.at - (value.quoted ? 1 : 0)) : "", from: value?.at ?? caret, to: value ? value.at + value.len : caret };
  }
  if (t.kind === "word" && (t.text === "@" || /^@$/.test(before.slice(t.at)))) return { kind: "time", from: t.at, to: t.at + t.len };
  if ((t.kind === "word" || t.kind === "field") && plainName.test(t.text.slice(0, caret - t.at) || "a")) {
    return { kind: "field", prefix: t.text.slice(0, caret - t.at), from: t.at, to: t.at + t.len };
  }
  return null;
}

export const LEVEL_WORDS = ["fatal", "error", "warn", "info", "debug", "trace"];

const timePresets = (): [string, string][] => [
  ["@-5m", t("logquery.timePreset.last5Minutes", "The last 5 minutes")],
  ["@-15m", t("logquery.timePreset.last15Minutes", "The last 15 minutes")],
  ["@-1h", t("logquery.timePreset.lastHour", "The last hour")],
  ["@-24h", t("logquery.timePreset.lastDay", "The last day")],
  ["@-1h..-30m", t("logquery.timePreset.hourToHalfHour", "From an hour ago to half an hour ago")],
];

const builtInFields = (): { name: string; detail: string; insert: string }[] => [
  { name: "level", detail: t("logquery.builtInField.level", "Its level, such as {{example}}", { example: "level>=warn" }), insert: "level>=" },
  { name: "message", detail: t("logquery.builtInField.message", "Its message"), insert: "message:" },
  { name: "stream", detail: t("logquery.builtInField.stream", "{{stdout}} or {{stderr}}", { stdout: "stdout", stderr: "stderr" }), insert: "stream:" },
];

/** Suggestions for where the caret is, from the fields and values the view's entries have. */
export function suggest(ctx: SuggestContext, catalog: FieldCatalog | undefined, count: (n: number) => string): Suggestion[] {
  if (!ctx) return [];
  const lower = (s: string) => s.toLowerCase();
  if (ctx.kind === "time") return timePresets().map(([insert, detail]) => ({ kind: "time", label: insert, detail, insert, from: ctx.from, to: ctx.to }));
  if (ctx.kind === "value") {
    const field = lower(ctx.field);
    let values: { value: string; detail?: string }[];
    if (field === "level") values = LEVEL_WORDS.map((value) => ({ value }));
    else if (field === "stream") values = [{ value: "stdout" }, { value: "stderr" }];
    else if (field === "service" || field === "source" || field === "container") values = (catalog?.sources ?? []).map((value) => ({ value }));
    else values = (catalog?.values ?? []).map((v) => ({ value: v.value, detail: t("logquery.suggest.entries", { one: "{{n}} entry", other: "{{n}} entries" }, { count: v.count, n: count(v.count) }) }));
    const prefix = lower(ctx.prefix);
    return values
      .filter((v) => !prefix || lower(v.value).startsWith(prefix) || lower(v.value).includes(prefix))
      .slice(0, 12)
      .map((v) => ({ kind: "value", label: v.value, detail: v.detail, insert: `${quoteValue(v.value)} `, from: ctx.from, to: ctx.to }));
  }
  const prefix = lower(ctx.prefix);
  const fields = catalog?.fields ?? [];
  const hasService = fields.some((f) => f.name === "service");
  const builtIn = [...(hasService ? [{ name: "service", detail: t("logquery.builtInField.service", "One service's lines, such as {{example}}", { example: "service:api" }), insert: "service:" }] : []), ...builtInFields()];
  const out: Suggestion[] = [];
  for (const b of builtIn) {
    if (!prefix || b.name.startsWith(prefix)) out.push({ kind: "field", label: b.name, detail: b.detail, insert: b.insert, from: ctx.from, to: ctx.to });
  }
  for (const f of fields) {
    if (["service", "level", "stream"].includes(f.name)) continue;
    const name = lower(f.name);
    const last = name.split(".").at(-1) ?? name;
    if (prefix && !name.startsWith(prefix) && !last.startsWith(prefix)) continue;
    const detail = f.numeric
      ? t("logquery.suggest.numberEntries", { one: "{{n}} entry · number", other: "{{n}} entries · number" }, { count: f.count, n: count(f.count) })
      : t("logquery.suggest.entries", { one: "{{n}} entry", other: "{{n}} entries" }, { count: f.count, n: count(f.count) });
    const label = plainName.test(f.name) ? f.name : `"${f.name}"`;
    out.push({ kind: "field", label: f.name, detail, insert: `${label}${f.numeric ? ">" : ":"}`, from: ctx.from, to: ctx.to });
  }
  return out.slice(0, 12);
}

/** The query once a suggestion is taken, and where the caret goes. */
export function applySuggestion(query: string, s: Suggestion): { query: string; caret: number } {
  const next = query.slice(0, s.from) + s.insert + query.slice(s.to);
  return { query: next, caret: s.from + s.insert.length };
}

// ───────────── Matches ─────────────

export interface QueryError {
  message: string;
  at: number;
  len: number;
}

/** Which of the lines a view holds match its query: one bit per line from `base` to `through`. */
export interface QueryMatches {
  error?: QueryError;
  cleared: boolean;
  base: number;
  through: number;
  bits: string;
  entries: number;
  lines: number;
  total: number;
  totalLines: number;
  tookMs: number;
}

/** A query's matches, ready to look up: lines after `through` say for themselves. */
export interface MatchSet {
  base: number;
  through: number;
  bits: Uint8Array;
}

export function matchSet(m: QueryMatches): MatchSet {
  const raw = atob(m.bits);
  const bits = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bits[i] = raw.charCodeAt(i);
  return { base: m.base, through: m.through, bits };
}

/** Whether line `seq` matched when the query was set. */
export function inSet(set: MatchSet, seq: number): boolean {
  if (seq < set.base || seq > set.through) return false;
  const i = seq - set.base;
  return ((set.bits[i >> 3] ?? 0) & (1 << (i & 7))) !== 0;
}

// ───────────── Summaries ─────────────

export interface Histogram {
  from: number;
  step: number;
  /** Per bucket: errors, warnings, info, debug, no level. */
  counts: [number, number, number, number, number][];
  untimed: number;
}

export interface TopValues {
  field: string;
  values: TopValue[];
  other: number;
  missing: number;
  distinct: number;
  capped: boolean;
}

export interface NumberSpread {
  field: string;
  count: number;
  min: number;
  max: number;
  mean: number;
  p50: number;
  p90: number;
  p95: number;
  p99: number;
  spread: number[];
}

export interface LogSummary {
  entries: number;
  total: number;
  histogram: Histogram | null;
  fields: FieldInfo[];
  top: TopValues | null;
  numbers: NumberSpread | null;
}

// ───────────── Saved queries ─────────────

/**
 * Whose queries, or what an alert rule watches: an app (a Compose project, or a Kubernetes app's
 * `k8s/<namespace>/<name>`), a container or a Podman pod by name, or a dev container by its folder
 * and devcontainer.json. `key` is the dev container's id on the Apps page; the backend works it out.
 */
export type QueryScope = { kind: "app" | "container" | "pod"; name: string } | { kind: "devContainer"; name: string; folder: string; config?: string; key: string };

export interface SavedQuery {
  id: string;
  scope: QueryScope;
  name: string;
  query: string;
  createdMs: number;
}

export interface QueryCheck {
  error?: QueryError;
  empty: boolean;
  hasTime: boolean;
}

/** Which view a follow feeds, sent with `logs_follow` and `kube_logs_follow`. */
export interface FeedSpec {
  id: string;
  source: string;
  name: string;
  keep: number;
}

export const logQueryApi = {
  query: (view: string, query: string) => call<QueryMatches>("logs_query", { view, query }),
  summary: (view: string, query: string, top: string | null, numeric: string | null) => call<LogSummary>("logs_summary", { view, query, top, numeric }),
  fields: (view: string, field: string | null) => call<FieldCatalog>("logs_fields", { view, field }),
  close: (view: string) => call<void>("logs_view_close", { view }),
  clear: (view: string) => call<void>("logs_view_clear", { view }),
  check: (query: string) => call<QueryCheck>("logs_query_check", { query }),
  saved: (scope: QueryScope) => call<SavedQuery[]>("log_queries_list", { scope }),
  save: (scope: QueryScope, name: string, query: string) => call<SavedQuery[]>("log_query_save", { scope, name, query }),
  remove: (scope: QueryScope, id: string) => call<SavedQuery[]>("log_query_delete", { scope, id }),
  /** Undo for `remove`: puts the query back where it was. */
  restore: (query: SavedQuery) => call<SavedQuery[]>("log_query_restore", { query }),
};
