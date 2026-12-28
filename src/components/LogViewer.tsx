import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowDown,
  BellRing,
  Braces,
  ChartColumn,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  CircleDashed,
  CircleDotDashed,
  CircleX,
  Clock,
  Copy,
  Eraser,
  Info,
  OctagonX,
  TriangleExclamationPoint,
  WrapText,
  type LucideIcon,
} from "lucide-react";
import { Fragment, lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Button as AriaButton, Switch, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import { useSearchParams } from "react-router";
import { api, type ContainerState, type LogLevel, type LogLine, type LogStyle } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useMenuResolver } from "../lib/contextMenu";
import { useActiveKind } from "../lib/engine";
import { useAiOn, type AssistInput } from "../lib/ai";
import { useAssist } from "./ai/Assist";
import { useFeature } from "../lib/features";
import { formatCount } from "../lib/format";
import { ruleState, rulesFor, useAlerts } from "../lib/logalerts";
import { addTerm, fieldTerm, lex, logQueryApi, matchSet, wantedText, type FeedSpec, type MatchSet, type QueryError, type QueryMatches, type QueryScope } from "../lib/logquery";
import {
  ansiProps,
  capEntries,
  entryJson,
  entryMatcher,
  entryText,
  formatSummary,
  isExpandable,
  isStructured,
  LEVEL_FILTERS,
  mergeEntries,
  nextError,
  segments,
  viewEntries,
  type LevelFilter,
  type LogEntry,
} from "../lib/logs";
import { usePreferences } from "../lib/preferences";
import type { AlertTarget } from "./logs/AlertRules";
import { QueryField } from "./logs/QueryField";
import { SavedQueries } from "./logs/SavedQueries";
import { NoResults } from "./NoResults";
import { Lamp, type LampSpec, type Tone } from "./status";
import { Button, ButtonGroup, IconButton } from "./ui";

/** The summary and the rules load the first time they open. */
const LogSummary = lazy(() => import("./logs/LogSummary"));
const AlertRules = lazy(() => import("./logs/AlertRules"));

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3, hour12: false });

/** A query's time: "0.4 ms", "12 ms", "1.2 s". */
function formatMs(ms: number): string {
  if (ms < 1) return `${(Math.round(ms * 10) / 10).toLocaleString()} ms`;
  if (ms < 1_000) return `${Math.round(ms).toLocaleString()} ms`;
  return `${(Math.round(ms / 100) / 10).toLocaleString()} s`;
}

function formatLogTime(ts: string | null) {
  if (!ts) return "";
  const d = new Date(ts);
  return Number.isNaN(d.getTime()) ? ts : timeFormat.format(d);
}

/** Levels in the one status vocabulary: a lamp shape, its signal color and the word. */
const LEVEL_LAMPS: Record<LogLevel, LampSpec> = {
  fatal: { tone: "danger", label: "Fatal", icon: OctagonX },
  error: { tone: "danger", label: "Error", icon: CircleX },
  warn: { tone: "warn", label: "Warning", icon: TriangleExclamationPoint },
  info: { tone: "info", label: "Info", icon: Info },
  debug: { tone: "idle", label: "Debug", icon: CircleDashed },
  trace: { tone: "idle", label: "Trace", icon: CircleDotDashed },
};

const FILTER_INFO: Record<LevelFilter, { label: string; tone: Tone; icon: LucideIcon }> = {
  errors: { label: "Errors", tone: "danger", icon: CircleX },
  warnings: { label: "Warnings", tone: "warn", icon: TriangleExclamationPoint },
  info: { label: "Info", tone: "info", icon: Info },
  debug: { label: "Debug", tone: "idle", icon: CircleDashed },
};

const NO_LEVELS: ReadonlySet<LevelFilter> = new Set();
const NO_SOURCES: ReadonlySet<string> = new Set();

type StreamState = "connecting" | "live" | "ended" | "error";

interface SourceStatus {
  state: StreamState;
  error?: string;
}

/** A container whose logs to follow. Several make a merged view, each tagged with its name. */
export interface LogSource {
  id: string;
  name: string;
  state: ContainerState | null;
  /** One of the eight service colors. */
  color?: number;
  /** Follows a source the active engine doesn't run, such as a Kubernetes pod's container. */
  follow?: (tail: number, jobId: string, onLines: (lines: LogLine[]) => void, view?: FeedSpec) => Promise<void>;
}

const isRunning = (state: ContainerState | null) => state === "running" || state === "restarting";

/**
 * Follows every source's logs into one time-ordered list of entries, capped at `maxLines`. Each
 * follow also feeds the backend's view `viewId`, where queries run.
 */
function useLogFeed(sources: LogSource[], initialTail: number, maxLines: number, viewId: string) {
  const engine = useActiveKind();
  const [entries, setEntries] = useState<LogEntry[]>([]);
  const [trimmed, setTrimmed] = useState(0);
  const [status, setStatus] = useState<Record<string, SourceStatus>>({});
  const buffer = useRef<LogEntry[]>([]);
  const trimmedRef = useRef(0);
  const ids = useRef(0);
  const maxRef = useRef(maxLines);
  maxRef.current = maxLines;
  const viewRef = useRef(viewId);
  viewRef.current = viewId;
  const stops = useRef(new Map<string, () => void>());
  const frame = useRef(0);
  const followers = useRef(new Map<string, LogSource["follow"]>());
  followers.current = new Map(sources.map((s) => [s.id, s.follow]));
  const names = useRef(new Map<string, string>());
  names.current = new Map(sources.map((s) => [s.id, s.name]));

  // Batches from several sources land in the same frame; render them once.
  const publish = useCallback(() => {
    if (frame.current) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      setEntries(buffer.current);
      setTrimmed(trimmedRef.current);
    });
  }, []);

  const setSource = useCallback(
    (id: string, next: SourceStatus) => setStatus((s) => (s[id]?.state === next.state && s[id]?.error === next.error ? s : { ...s, [id]: next })),
    [],
  );

  const start = useCallback(
    (id: string, tail: number) => {
      stops.current.get(id)?.();
      const jobId = crypto.randomUUID();
      let disposed = false;
      let live = false;
      const goLive = () => {
        if (live) return;
        live = true;
        setSource(id, { state: "live" });
      };
      setSource(id, { state: "connecting" });
      // Streams only deliver batches when there's output, so a quiet container would look stuck.
      const settle = window.setTimeout(() => !disposed && goLive(), 1500);
      const spec: FeedSpec = { id: viewRef.current, source: id, name: names.current.get(id) ?? id, keep: maxRef.current };
      const follow =
        followers.current.get(id) ?? ((t: number, job: string, on: (lines: LogLine[]) => void, view?: FeedSpec) => api.followLogs(engine, id, t, job, on, view));
      follow(
        tail,
        jobId,
        (batch) => {
          if (disposed) return;
          goLive();
          const merged = mergeEntries(buffer.current, batch, id, maxRef.current, () => ++ids.current);
          buffer.current = merged.entries;
          trimmedRef.current += merged.trimmed;
          publish();
        },
        spec,
      )
        .then(() => !disposed && setSource(id, { state: "ended" }))
        .catch((e: { message: string }) => !disposed && setSource(id, { state: "error", error: e.message }));
      stops.current.set(id, () => {
        disposed = true;
        window.clearTimeout(settle);
        void api.cancelJob(jobId);
      });
    },
    [engine, publish, setSource],
  );

  const clear = useCallback(() => {
    buffer.current = [];
    trimmedRef.current = 0;
    setEntries([]);
    setTrimmed(0);
  }, []);

  const signature = sources.map((s) => s.id).join("\n");
  useEffect(() => {
    clear();
    setStatus({});
    for (const id of signature ? signature.split("\n") : []) start(id, initialTail);
    const all = stops.current;
    return () => {
      for (const stop of all.values()) stop();
      all.clear();
      cancelAnimationFrame(frame.current);
      frame.current = 0;
    };
  }, [signature, start, clear, initialTail]);

  // When a stopped container starts again, pick its stream back up without repeating history.
  useEffect(() => {
    const timers = sources.flatMap((s) => {
      const state = status[s.id]?.state;
      if (!isRunning(s.state) || (state !== "ended" && state !== "error")) return [];
      return [window.setTimeout(() => start(s.id, 0), state === "error" ? 2000 : 250)];
    });
    return () => timers.forEach((t) => window.clearTimeout(t));
  }, [sources, status, start]);

  // Lowering the cap applies to what's already on screen, not just to new lines.
  useEffect(() => {
    const capped = capEntries(buffer.current, maxLines);
    if (!capped.trimmed) return;
    buffer.current = capped.entries;
    trimmedRef.current += capped.trimmed;
    setEntries(capped.entries);
    setTrimmed(trimmedRef.current);
  }, [maxLines]);

  return { entries, trimmed, status, clear };
}

/** Text with its ANSI styles, and the query's words marked. */
function Styled({ text, styles, needles }: { text: string; styles?: LogStyle[]; needles: readonly string[] }) {
  if (!styles?.length && !needles.length) return <>{text}</>;
  return (
    <>
      {segments(text, styles, needles).map((seg, i) => {
        const node = seg.style ? <span {...ansiProps(seg.style)}>{seg.text}</span> : seg.text;
        return seg.match ? (
          <mark key={i} className="log-match">
            {node}
          </mark>
        ) : (
          <Fragment key={i}>{node}</Fragment>
        );
      })}
    </>
  );
}

function InlineSwitch({ label, isSelected, isDisabled, onChange }: { label: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  return (
    <Switch className="switch" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange} style={{ minHeight: 0, gap: "var(--s2)" }}>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span style={{ fontSize: "var(--text-sm)" }}>{label}</span>
    </Switch>
  );
}

/** All, or any mix of Errors, Warnings, Info and Debug, each with how many entries it holds. */
function LevelFilterControl({
  levels,
  counts,
  onChange,
}: {
  levels: ReadonlySet<LevelFilter>;
  counts: Record<LevelFilter, number>;
  onChange: (levels: ReadonlySet<LevelFilter>) => void;
}) {
  return (
    <ToggleButtonGroup
      className="segmented log-levels"
      aria-label="Levels to show"
      selectionMode="multiple"
      selectedKeys={levels.size ? [...levels] : ["all"]}
      onSelectionChange={(keys) => {
        const next = new Set([...keys].map(String));
        if (next.has("all") && levels.size > 0) return onChange(NO_LEVELS);
        next.delete("all");
        onChange(next as Set<LevelFilter>);
      }}
    >
      <ToggleButton id="all" className="segment">
        All
      </ToggleButton>
      {LEVEL_FILTERS.map((level) => {
        const info = FILTER_INFO[level];
        return (
          <ToggleButton key={level} id={level} className="segment">
            <span className="lamp" data-tone={info.tone}>
              <info.icon className="lamp-icon" size={12} strokeWidth={2.25} aria-hidden="true" />
            </span>
            {info.label}
            <span className="segment-count num">{formatCount(counts[level])}</span>
          </ToggleButton>
        );
      })}
    </ToggleButtonGroup>
  );
}

/** An open entry: its stack trace, its fields (each value narrows the query), the raw line and copy actions. */
function LogDetail({
  entry,
  needles,
  onFilter,
  onCopy,
  explainInput,
  subject,
}: {
  entry: LogEntry;
  needles: readonly string[];
  onFilter: (key: string, value: string) => void;
  onCopy: (what: "json" | "entry") => void;
  /** Error entries can be explained when AI is on. */
  explainInput?: () => AssistInput;
  subject: string;
}) {
  const { line, more } = entry;
  const structured = isStructured(line);
  const explain = useAssist({ label: "Explain", subject, enabled: !!explainInput, input: () => explainInput!() });
  const canExplain = !!explainInput && !!explain.button;
  return (
    <div className="log-detail">
      {more.length > 0 && (
        <div className="log-trace">
          {more.map((m, i) => (
            <div key={i} className="log-trace-line" translate="no">
              <Styled text={m.text} styles={m.styles} needles={needles} />
            </div>
          ))}
        </div>
      )}
      {line.fields && line.fields.length > 0 && (
        <dl className="log-fields">
          {line.fields.map(([key, value], i) => (
            <div key={i} className="log-field">
              <dt translate="no">{key}</dt>
              <dd>
                <button type="button" className="log-field-value" translate="no" title={`Add ${fieldTerm(key, value)} to the query`} onClick={() => onFilter(key, value)}>
                  <Styled text={value} needles={needles} />
                </button>
              </dd>
            </div>
          ))}
        </dl>
      )}
      {line.fieldsTruncated && <p className="log-detail-note">Some fields aren't listed. The raw line has all of them.</p>}
      {structured && (
        <p className="log-raw">
          <span className="log-detail-note">Raw</span>
          <code translate="no">
            <Styled text={line.text} styles={line.styles} needles={needles} />
          </code>
        </p>
      )}
      <div className="log-detail-actions">
        {canExplain && explain.button}
        {structured && (
          <Button size="sm" variant="quiet" icon={Braces} onPress={() => onCopy("json")}>
            Copy as JSON
          </Button>
        )}
        <Button size="sm" variant="quiet" icon={Copy} onPress={() => onCopy("entry")}>
          {more.length ? "Copy Entry" : "Copy Line"}
        </Button>
      </div>
      {canExplain && explain.panel}
    </div>
  );
}

/** A container's logs: the Logs tab on a container. Its saved queries are its app's, when it's in one. */
export function LogViewer({ containerId, containerName, state, app = null }: { containerId: string; containerName: string; state: ContainerState; app?: string | null }) {
  const sources = useMemo(() => [{ id: containerId, name: containerName, state }], [containerId, containerName, state]);
  const saved = useMemo<QueryScope>(() => (app ? { kind: "app", name: app } : { kind: "container", name: containerName }), [app, containerName]);
  const alerts = useMemo<AlertTarget>(() => ({ kind: "container", name: containerName, app }), [containerName, app]);
  return <Logs sources={sources} label={containerName} initialTail={1_000} emptyText="This container hasn't written any logs yet." saved={saved} alerts={alerts} />;
}

/** How long typing settles before the query runs. */
const QUERY_DEBOUNCE_MS = 200;
/** A query with a time range runs again this often, so "the last 15 minutes" stays that. */
const SLIDE_MS = 30_000;

interface Applied {
  /** The query the view runs now, trimmed. */
  text: string;
  set: MatchSet | null;
  stats: QueryMatches | null;
}

const NOTHING_APPLIED: Applied = { text: "", set: null, stats: null };

/**
 * Logs that read themselves: levels, messages and fields from structured lines, ANSI colors, and
 * stack traces folded into the entry they belong to. Follows one container, or several merged
 * in time order (an app's services). The query field's query runs in the backend's view of the
 * same lines (src-tauri/src/logquery), over what's held and every line that arrives after.
 */
export function Logs({
  sources,
  label,
  initialTail,
  emptyText,
  saved,
  alerts,
}: {
  sources: LogSource[];
  label: string;
  initialTail: number;
  emptyText: string;
  /** Whose saved queries the Saved menu lists. */
  saved: QueryScope;
  /** What the Rules button's alert rules are about (Labs flag `log-alerts`). */
  alerts?: AlertTarget;
}) {
  const { preferences, update, managed } = usePreferences();
  const { notify } = useActivity();
  const maxLines = preferences.logMaxLines;
  const wrap = preferences.logWrap;
  const showTime = preferences.logTimestamps;
  const signature = sources.map((s) => s.id).join("\n");
  // A view per set of sources: changing them starts fresh lines in a fresh view.
  const viewId = useMemo(() => crypto.randomUUID(), [signature, initialTail]);
  useEffect(() => () => void logQueryApi.close(viewId).catch(() => undefined), [viewId]);
  const { entries, trimmed, status, clear } = useLogFeed(sources, initialTail, maxLines, viewId);

  const [params, setParams] = useSearchParams();
  // Writes from timers use the newest setter, which knows every param set since (the Summary toggle, the tab).
  const setParamsRef = useRef(setParams);
  setParamsRef.current = setParams;
  const [query, setQuery] = useState(() => params.get("q") ?? "");
  const [applied, setApplied] = useState<Applied>(NOTHING_APPLIED);
  const [queryError, setQueryError] = useState<QueryError | null>(null);
  const written = useRef(query);
  const asked = useRef(0);
  const summaryOpen = params.get("summary") === "1";
  const [rulesOpen, setRulesOpen] = useState(false);
  const queryInput = useRef<HTMLInputElement>(null);
  const uid = useId();
  const queryErrorId = `${uid}-query-error`;

  // A link that changes `q` while the tab is open (a saved query, an insight's View Logs) runs it.
  const urlQuery = params.get("q") ?? "";
  useEffect(() => {
    if (urlQuery === written.current) return;
    written.current = urlQuery;
    setQuery(urlQuery);
  }, [urlQuery]);

  // Typing settles, then the backend runs the query; a slower answer to an older query is dropped.
  const appliedText = applied.text;
  const hasError = queryError !== null;
  useEffect(() => {
    const text = query.trim();
    // Nothing to run and nothing to undo: no call at all.
    if (!text && !appliedText && !hasError && !written.current) return;
    const run = () => {
      const ticket = ++asked.current;
      logQueryApi.query(viewId, text).then(
        (m) => {
          if (ticket !== asked.current) return;
          if (m.error) return setQueryError(m.error);
          setQueryError(null);
          setApplied(m.cleared ? NOTHING_APPLIED : { text, set: matchSet(m), stats: m });
        },
        (e: { message?: string }) => ticket === asked.current && setQueryError({ message: e.message ?? "The query didn't run.", at: 0, len: 0 }),
      );
      if (text !== written.current) {
        written.current = text;
        setParamsRef.current(
          (p) => {
            if (text) p.set("q", text);
            else p.delete("q");
            return p;
          },
          { replace: true },
        );
      }
    };
    const timer = window.setTimeout(run, text === appliedText ? 0 : QUERY_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
    // `appliedText` and `hasError` only decide whether and when; a new answer mustn't run the query again.
  }, [query, viewId]);

  // "The last 15 minutes" moves with the clock: a query with a time range runs again now and then.
  const sliding = useMemo(() => lex(appliedText).some((t) => t.kind === "time"), [appliedText]);
  useEffect(() => {
    if (!sliding) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "hidden") return;
      const ticket = ++asked.current;
      void logQueryApi.query(viewId, appliedText).then((m) => {
        if (ticket === asked.current && !m.error && !m.cleared) setApplied({ text: appliedText, set: matchSet(m), stats: m });
      });
    }, SLIDE_MS);
    return () => window.clearInterval(timer);
  }, [sliding, appliedText, viewId]);

  const [levels, setLevels] = useState<ReadonlySet<LevelFilter>>(NO_LEVELS);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(NO_SOURCES);
  const [follow, setFollow] = useState(true);
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  const [current, setCurrent] = useState<number | null>(null);
  const [atTop, setAtTop] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const multi = sources.length > 1;
  const sourceInfo = useMemo(() => new Map(sources.map((s, i) => [s.id, { name: s.name, color: s.color ?? i % 8 }])), [sources]);

  const match = useMemo(() => (applied.set ? entryMatcher(applied.set) : null), [applied.set]);
  const needles = useMemo(() => wantedText(appliedText), [appliedText]);
  const view = useMemo(() => viewEntries(entries, { match, levels, hidden }), [entries, match, levels, hidden]);
  const { shown } = view;

  const alertsOn = useFeature("log-alerts");
  const alertsList = useAlerts(alertsOn && !!alerts);
  const rules = alerts && alerts.kind !== "kube" ? rulesFor(alertsList.data, alerts.kind === "container" ? alerts.name : null, alerts.kind === "container" ? alerts.app : alerts.name) : [];
  const now = Date.now();
  const firedRules = rules.filter((r) => ruleState(r, true, now) === "fired").length;
  // With AI on, error and warning entries open too, so they can be explained.
  const aiOn = useAiOn();
  const engine = useActiveKind();
  const explainable = (entry: LogEntry) => aiOn && (entry.bucket === "errors" || entry.bucket === "warnings");
  const canOpen = (entry: LogEntry) => isExpandable(entry) || explainable(entry);
  const anyOpenable = view.anyExpandable || (aiOn && (view.counts.errors > 0 || view.counts.warnings > 0));
  const sourceName = (entry: LogEntry) => sourceInfo.get(entry.source)?.name ?? label;
  const explainInput = (entry: LogEntry) => (): AssistInput => {
    const at = entries.findIndex((e) => e.id === entry.id);
    const near = (from: number, to: number) => entries.slice(Math.max(0, from), Math.max(0, to)).filter((e) => e.source === entry.source).map((e) => e.line.text);
    return {
      assist: "logEntry",
      engine,
      entry: {
        container: sourceName(entry),
        level: entry.line.level ?? null,
        timestamp: entry.line.timestamp,
        format: entry.label,
        message: entry.line.message ?? entry.line.text,
        raw: entry.line.text,
        trace: entry.more.map((m) => m.text),
        fields: entry.line.fields ?? [],
        before: near(at - 60, at).slice(-15),
        after: near(at + 1, at + 20).slice(0, 5),
      },
    };
  };
  const filtered = applied.set !== null || levels.size > 0 || hidden.size > 0;
  const formats = formatSummary(view.formats, formatCount);
  const errorIndexes = view.errors;
  const currentIndex = current === null ? -1 : shown.findIndex((e) => e.id === current);

  const virtualizer = useVirtualizer({
    count: shown.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 20,
    overscan: 24,
    getItemKey: (i) => shown[i]?.id ?? i,
  });

  useEffect(() => {
    if (follow && shown.length > 0) virtualizer.scrollToIndex(shown.length - 1, { align: "end" });
  }, [shown, follow, virtualizer]);

  // Only the person scrolling turns following off. Rows measured after a batch lands move the
  // content too, and those scrolls shouldn't count.
  const intent = useRef(0);
  const holding = useRef(false);
  const markIntent = () => {
    intent.current = performance.now();
  };

  /** ↑ and ↓ move between entries; each entry's details button (or the entry itself) takes focus. */
  const onScrollerKey = (e: KeyboardEvent<HTMLDivElement>) => {
    markIntent();
    if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || shown.length === 0) return;
    const row = (e.target as HTMLElement).closest<HTMLElement>(".log-entry");
    const down = e.key === "ArrowDown";
    const range = virtualizer.range;
    const index = row ? Number(row.dataset.index) + (down ? 1 : -1) : down ? (range?.startIndex ?? 0) : (range?.endIndex ?? shown.length - 1);
    e.preventDefault();
    const target = Math.max(0, Math.min(shown.length - 1, index));
    virtualizer.scrollToIndex(target, { align: "auto" });
    requestAnimationFrame(() => focusEntry(target));
  };

  function focusEntry(index: number) {
    scroller.current?.querySelector<HTMLElement>(`.log-entry[data-index="${index}"]`)?.focus({ preventScroll: true });
  }
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    if (atBottom) {
      if (!follow) setFollow(true);
    } else if (holding.current || performance.now() - intent.current < 800) {
      if (follow) setFollow(false);
    } else if (follow) {
      el.scrollTop = el.scrollHeight;
    }
    setAtTop(el.scrollTop < 8 && el.scrollHeight > el.clientHeight);
  };

  const toggle = useCallback((id: number) => {
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
    // Reading an entry shouldn't be scrolled away by the next batch.
    setFollow(false);
  }, []);

  /** A field value adds `key=value` to the query, which runs at once. */
  const addField = useCallback((key: string, value: string) => setQuery((q) => addTerm(q, fieldTerm(key, value))), []);

  const setSummary = (on: boolean) =>
    setParams(
      (p) => {
        if (on) p.set("summary", "1");
        else p.delete("summary");
        return p;
      },
      { replace: true },
    );

  /** A query from the summary or a saved query: it runs, and focus stays where it was. */
  const runQuery = useCallback((next: string) => setQuery(next), []);

  const showEverything = () => {
    setQuery("");
    setLevels(NO_LEVELS);
    setHidden(NO_SOURCES);
  };

  const clearAll = () => {
    clear();
    void logQueryApi.clear(viewId).catch(() => undefined);
    setOpen(new Set());
    setCurrent(null);
  };

  /** Moves to the next or previous error, from the current one or from what's on screen. */
  const jump = (direction: 1 | -1) => {
    if (errorIndexes.length === 0) return;
    let from = currentIndex;
    if (from < 0) {
      const range = virtualizer.range;
      from = direction === 1 ? (range?.startIndex ?? 0) - 1 : (range?.endIndex ?? shown.length - 1) + 1;
    }
    const target = nextError(shown, from, direction);
    if (target < 0) return;
    const id = shown[target].id;
    setFollow(false);
    setCurrent(id);
    virtualizer.scrollToIndex(target, { align: "center" });
    if (scroller.current?.contains(document.activeElement)) {
      requestAnimationFrame(() => focusEntry(target));
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "F8" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      jump(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape" && current !== null && scroller.current?.contains(e.target as Node)) {
      setCurrent(null);
    }
  };

  const copy = async (text: string, what: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title: `Copied ${what}` }, "info");
  };
  const copyEntries = (list: LogEntry[], what: string) => copy(list.map((e) => entryText(e, showTime)).join("\n"), what);
  const copyAllLabel = filtered ? `Copy ${formatCount(view.lines)} Matching Lines` : "Copy All Lines";

  const logMenu = useMenuResolver((target) => {
    const index = Number(target.closest(".log-entry")?.getAttribute("data-index"));
    const entry = Number.isNaN(index) ? undefined : shown[index];
    return {
      label: "Logs",
      actions: [
        ...(entry ? [{ id: "line", label: entry.more.length ? "Copy Entry" : "Copy Line", icon: Copy }] : []),
        ...(entry && isStructured(entry.line) ? [{ id: "json", label: "Copy as JSON", icon: Braces }] : []),
        ...(entry && canOpen(entry) ? [{ id: "details", label: open.has(entry.id) ? "Hide Details" : "Show Details", icon: ChevronRight }] : []),
        { id: "all", label: copyAllLabel, icon: Copy, disabled: shown.length === 0, separatorBefore: !!entry },
        { id: "follow", label: follow ? "Stop Following" : "Follow Latest", icon: ArrowDown, separatorBefore: true },
        { id: "time", label: showTime ? "Hide Timestamps" : "Show Timestamps", icon: Clock, disabled: "logTimestamps" in managed.locked },
        { id: "wrap", label: wrap ? "Don't Wrap Lines" : "Wrap Lines", icon: WrapText, disabled: "logWrap" in managed.locked },
        { id: "clear", label: "Clear", icon: Eraser, separatorBefore: true, disabled: entries.length === 0 },
      ],
      onAction: (id) => {
        if (id === "line" && entry) void copyEntries([entry], entry.more.length ? "log entry" : "log line");
        else if (id === "json" && entry) void copy(entryJson(entry), "entry as JSON");
        else if (id === "details" && entry) toggle(entry.id);
        else if (id === "all") void copyEntries(shown, `${formatCount(view.lines)} log lines`);
        else if (id === "follow") setFollow(!follow);
        else if (id === "time") update({ logTimestamps: !showTime });
        else if (id === "wrap") update({ logWrap: !wrap });
        else if (id === "clear") clearAll();
      },
    };
  });

  const states = sources.map((s) => status[s.id]?.state ?? "connecting");
  const connecting = states.every((s) => s === "connecting");
  let statusText: string;
  if (!multi) {
    const state = states[0];
    statusText =
      state === "connecting"
        ? "Connecting…"
        : state === "live"
          ? follow
            ? "Following"
            : "Paused while you scroll"
          : state === "ended"
            ? isRunning(sources[0]?.state ?? null)
              ? "Reconnecting…"
              : "Stream ended. Logs resume when the container starts."
            : `Logs unavailable: ${status[sources[0]?.id]?.error ?? "the engine didn't say why."}`;
  } else {
    const live = states.filter((s) => s === "live").length;
    statusText = connecting
      ? "Connecting…"
      : live === 0
        ? "No service is streaming. Logs resume when the app starts."
        : !follow
          ? "Paused while you scroll"
          : live === sources.length
            ? `Following ${sources.length} services`
            : `Following ${live} of ${sources.length} services`;
  }
  const errorPosition = currentIndex >= 0 ? errorIndexes.indexOf(currentIndex) : -1;
  const kubeRules = alerts?.kind === "kube";

  return (
    <div className="logs" data-wrap={wrap} ref={logMenu} onKeyDown={onKeyDown}>
      <div className="logs-querybar">
        <QueryField label={`Query logs for ${label}`} value={query} onChange={setQuery} error={queryError} errorId={queryErrorId} view={viewId} inputRef={queryInput} />
        <span className="logs-querybar-actions">
          <SavedQueries scope={saved} query={query} valid={!queryError} onPick={runQuery} />
          <ToggleButton className="btn btn-sm btn-quiet" isSelected={summaryOpen} onChange={setSummary}>
            <ChartColumn size={14} aria-hidden="true" />
            <span className="btn-label">Summary</span>
          </ToggleButton>
          {alertsOn && alerts && (
            <AriaButton className="btn btn-sm btn-quiet logs-rules" data-fired={firedRules > 0 || undefined} onPress={() => setRulesOpen(true)}>
              <BellRing size={14} aria-hidden="true" />
              <span className="btn-label">Rules</span>
              {!kubeRules && rules.length > 0 && (
                <span className="segment-count num">
                  {formatCount(rules.length)}
                  {firedRules > 0 && <span className="visually-hidden">, {formatCount(firedRules)} fired in the last hour</span>}
                </span>
              )}
            </AriaButton>
          )}
          <IconButton size="sm" icon={Copy} label={copyAllLabel} isDisabled={shown.length === 0} onPress={() => copyEntries(shown, `${formatCount(view.lines)} log lines`)} />
          <IconButton size="sm" icon={Eraser} label="Clear" tooltip="Clear the lines shown so far. The engine keeps the whole log." isDisabled={entries.length === 0} onPress={clearAll} />
        </span>
      </div>
      {queryError && (
        <p className="logs-query-error" id={queryErrorId}>
          <CircleX size={14} aria-hidden="true" />
          {queryError.message}
          {applied.text && <span className="logs-query-kept"> Showing the last query that read.</span>}
        </p>
      )}
      <div className="logs-toolbar">
        <LevelFilterControl levels={levels} counts={view.counts} onChange={setLevels} />
        {formats && (
          <span className="tag log-format" title={formats.detail}>
            <span className="visually-hidden">Format: </span>
            {formats.label}
          </span>
        )}
        <InlineSwitch label="Timestamps" isSelected={showTime} isDisabled={"logTimestamps" in managed.locked} onChange={(v) => update({ logTimestamps: v })} />
        <InlineSwitch label="Wrap Lines" isSelected={wrap} isDisabled={"logWrap" in managed.locked} onChange={(v) => update({ logWrap: v })} />
        <span className="logs-toolbar-end">
          <ButtonGroup label="Errors">
            <IconButton size="sm" variant="default" icon={ChevronUp} label="Previous Error" tooltip="Previous Error (Shift+F8)" isDisabled={errorIndexes.length === 0} onPress={() => jump(-1)} />
            <IconButton size="sm" variant="default" icon={ChevronDown} label="Next Error" tooltip="Next Error (F8)" isDisabled={errorIndexes.length === 0} onPress={() => jump(1)} />
          </ButtonGroup>
          <ToggleButton className="btn btn-sm" isSelected={follow} onChange={setFollow}>
            Follow
          </ToggleButton>
        </span>
      </div>
      {multi && (
        <div className="logs-filters">
          <span className="suggest-row" role="group" aria-label="Services to show">
            {sources.map((s) => (
              <AriaButton
                key={s.id}
                className="suggest-chip app-log-chip"
                data-color={sourceInfo.get(s.id)?.color}
                aria-pressed={!hidden.has(s.id)}
                onPress={() =>
                  setHidden((h) => {
                    const next = new Set(h);
                    if (next.has(s.id)) next.delete(s.id);
                    else next.add(s.id);
                    return next;
                  })
                }
              >
                <span className="app-dot" aria-hidden="true" />
                {s.name}
              </AriaButton>
            ))}
          </span>
        </div>
      )}
      {summaryOpen && (
        <Suspense fallback={<div className="log-summary" aria-busy="true" />}>
          <LogSummary view={viewId} query={appliedText} draft={query} version={`${trimmed}:${view.total}`} onQuery={runQuery} onClose={() => setSummary(false)} />
        </Suspense>
      )}
      {rulesOpen && alerts && (
        <Suspense fallback={null}>
          <AlertRules target={alerts} view={viewId} query={query} onClose={() => setRulesOpen(false)} />
        </Suspense>
      )}
      <div className="logs-body">
        <div
          ref={scroller}
          className="logs-scroller"
          onScroll={onScroll}
          onWheel={markIntent}
          onTouchMove={markIntent}
          onKeyDown={onScrollerKey}
          onPointerDown={() => {
            holding.current = true;
            const release = () => (holding.current = false);
            window.addEventListener("pointerup", release, { once: true });
            window.addEventListener("pointercancel", release, { once: true });
          }}
          tabIndex={0}
          role={shown.length > 0 ? "treegrid" : "log"}
          aria-label={`Logs for ${label}`}
          aria-rowcount={shown.length > 0 ? shown.length : undefined}
          aria-readonly={shown.length > 0 ? true : undefined}
          aria-live="off"
        >
          {shown.length === 0 ? (
            filtered && entries.length > 0 ? (
              <div className="logs-no-results">
                <NoResults
                  what="lines"
                  query={appliedText || undefined}
                  onClear={showEverything}
                  clearLabel={levels.size || hidden.size ? "Show Everything" : "Clear Query"}
                />
              </div>
            ) : (
              <p className="palette-empty" style={{ fontFamily: "var(--font-ui)" }}>
                {connecting ? "Loading logs…" : emptyText}
              </p>
            )
          ) : (
            <div role="rowgroup" style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
              {virtualizer.getVirtualItems().map((item) => {
                const entry = shown[item.index];
                const { line, more } = entry;
                const expandable = canOpen(entry);
                const isOpen = expandable && open.has(entry.id);
                const source = multi ? sourceInfo.get(entry.source) : undefined;
                // What a screen reader hears when arrows or F8 land here: source, level and message.
                const named = [source && `${uid}-${entry.id}-source`, view.anyLevel && line.level && `${uid}-${entry.id}-level`, `${uid}-${entry.id}`].filter(Boolean).join(" ");
                return (
                  <div
                    key={item.key}
                    ref={virtualizer.measureElement}
                    data-index={item.index}
                    data-id={entry.id}
                    className="log-entry"
                    data-level={entry.bucket ?? undefined}
                    data-open={isOpen || undefined}
                    data-current={entry.id === current || undefined}
                    tabIndex={-1}
                    role="row"
                    aria-rowindex={item.index + 1}
                    aria-level={1}
                    aria-expanded={expandable ? isOpen : undefined}
                    aria-labelledby={named}
                    onKeyDown={(e) => {
                      if (!expandable || e.target !== e.currentTarget) return;
                      // As in any tree: Enter or Space toggles, → opens and ← closes.
                      const want = e.key === "Enter" || e.key === " " ? !isOpen : e.key === "ArrowRight" ? true : e.key === "ArrowLeft" ? false : null;
                      if (want === null) return;
                      e.preventDefault();
                      if (want !== isOpen) toggle(entry.id);
                    }}
                    style={{ position: "absolute", top: 0, left: 0, right: wrap ? 0 : undefined, minWidth: "100%", transform: `translateY(${item.start}px)` }}
                  >
                    <div
                      className="log-line"
                      role="gridcell"
                      data-stream={line.stream}
                      data-expandable={expandable || undefined}
                      onClick={
                        expandable
                          ? (e) => {
                              // Selecting text to copy isn't a click on the line.
                              if (window.getSelection()?.toString() || (e.target as HTMLElement).closest("button")) return;
                              toggle(entry.id);
                            }
                          : undefined
                      }
                    >
                      {anyOpenable && (
                        // The row says whether it's open; this marker is for the eye and the mouse.
                        <span className="log-disclose" aria-hidden="true" title={expandable ? (isOpen ? "Hide details" : "Show details") : undefined}>
                          {expandable && <ChevronRight size={12} aria-hidden="true" />}
                        </span>
                      )}
                      {showTime && <span className="log-time">{formatLogTime(line.timestamp)}</span>}
                      {source && (
                        <span className="log-source" id={`${uid}-${entry.id}-source`} data-color={source.color} translate="no">
                          {source.name}
                        </span>
                      )}
                      {view.anyLevel && (
                        <span className="log-level" id={`${uid}-${entry.id}-level`}>
                          {line.level && <Lamp spec={LEVEL_LAMPS[line.level]} size={12} />}
                        </span>
                      )}
                      <span className="log-text" id={`${uid}-${entry.id}`} translate="no">
                        {line.message !== undefined ? <Styled text={line.message} needles={needles} /> : <Styled text={line.text} styles={line.styles} needles={needles} />}
                        {more.length > 0 && !isOpen && <span className="log-more">+{formatCount(more.length)} {more.length === 1 ? "line" : "lines"}</span>}
                      </span>
                    </div>
                    {isOpen && (
                      <div role="gridcell">
                        <LogDetail
                          entry={entry}
                          needles={needles}
                          onFilter={addField}
                          explainInput={explainable(entry) ? explainInput(entry) : undefined}
                          subject={`${sourceName(entry)}: ${line.message ?? line.text}`.slice(0, 160)}
                          onCopy={(what) =>
                            what === "json" ? void copy(entryJson(entry), "entry as JSON") : void copyEntries([entry], more.length ? "log entry" : "log line")
                          }
                        />
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
        {trimmed > 0 && atTop && !filtered && (
          <p className="logs-trimmed" role="status">
            {formatCount(trimmed)} earlier {trimmed === 1 ? "line" : "lines"} trimmed · keeping the newest {formatCount(maxLines)}
          </p>
        )}
        {!follow && shown.length > 0 && (
          <Button className="logs-jump" size="sm" variant="primary" icon={ArrowDown} onPress={() => setFollow(true)}>
            Jump to Latest
          </Button>
        )}
      </div>
      {/* Only what changes because you did something is announced; line counts tick with every batch. */}
      <div className="logs-foot">
        <span className="num">
          {filtered ? `${formatCount(view.lines)} of ${formatCount(view.total)} lines` : `${formatCount(view.total)} lines`}
          {applied.stats && <span title="How long the query took over the lines held when it ran"> · queried in {formatMs(applied.stats.tookMs)}</span>}
          {trimmed > 0 && ` · ${formatCount(trimmed)} earlier trimmed`}
          {errorPosition >= 0 && " · "}
          <span role="status">
            {errorPosition >= 0 && `Error ${formatCount(errorPosition + 1)} of ${formatCount(errorIndexes.length)}`}
            {/* F8 can move while focus stays in the toolbar; this says which error it landed on. */}
            {errorPosition >= 0 && <span className="visually-hidden">: {(shown[currentIndex].line.message ?? shown[currentIndex].line.text).slice(0, 200)}</span>}
          </span>
        </span>
        <span role="status">{statusText}</span>
      </div>
    </div>
  );
}
