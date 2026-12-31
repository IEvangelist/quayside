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
  FastForward,
  Info,
  OctagonX,
  TriangleExclamationPoint,
  WrapText,
  type LucideIcon,
} from "lucide-react";
import { createContext, Fragment, lazy, memo, Suspense, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useReducer, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { Button as AriaButton, Switch, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import { useSearchParams } from "react-router";
import { api, type ContainerState, type LogLevel, type LogLine, type LogStyle } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useMenuResolver } from "../lib/contextMenu";
import { useActiveKind } from "../lib/engine";
import { useAiOn, type AssistInput } from "../lib/ai";
import { useAssist } from "./ai/useAssist";
import { useFeature } from "../lib/features";
import { formatCount } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { ruleState, rulesFor, useAlerts } from "../lib/logalerts";
import { addTerm, fieldTerm, lex, logQueryApi, matchSet, wantedText, type FeedSpec, type MatchSet, type QueryError, type QueryMatches, type QueryScope } from "../lib/logquery";
import {
  ansiProps,
  entryJson,
  entryMatcher,
  entryText,
  formatName,
  formatSummary,
  isExpandable,
  isStructured,
  LEVEL_FILTERS,
  LogBuffer,
  segments,
  type LevelFilter,
  type LogEntry,
  type LogFilters,
} from "../lib/logs";
import { usePreferences } from "../lib/preferences";
import { useParamWriter } from "../lib/searchParams";
import type { AlertTarget } from "../lib/logalerts";
import { QueryField } from "./logs/QueryField";
import { SavedQueries } from "./logs/SavedQueries";
import { NoResults } from "./NoResults";
import { Lamp, type LampSpec, type Tone } from "./status";
import { Button, IconButton } from "./ui";
import { ButtonGroup } from "./pageControls";

/** The summary and the rules load the first time they open. */
const LogSummary = lazy(() => import("./logs/LogSummary"));
const AlertRules = lazy(() => import("./logs/AlertRules"));

/** A query's time: "0.4 ms", "12 ms", "1.2 s". */
function formatMs(ms: number): string {
  if (ms < 1) return `${formatCount(Math.round(ms * 10) / 10)} ms`;
  if (ms < 1_000) return `${formatCount(Math.round(ms))} ms`;
  return `${formatCount(Math.round(ms / 100) / 10)} s`;
}

/** Log times to the millisecond, built again when the language changes the locale. */
let times: { locale: string | undefined; format: Intl.DateTimeFormat } | null = null;

function formatLogTime(ts: string | null) {
  if (!ts) return "";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return ts;
  const locale = formatLocale();
  if (!times || times.locale !== locale) {
    times = { locale, format: new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3, hour12: false }) };
  }
  return times.format.format(d);
}

/** Levels in the one status vocabulary: a lamp shape, its signal color and the word. */
const LEVEL_LAMPS: Record<LogLevel, LampSpec> = {
  fatal: {
    tone: "danger",
    icon: OctagonX,
    get label() {
      return t("logViewer.level.fatal", "Fatal");
    },
  },
  error: {
    tone: "danger",
    icon: CircleX,
    get label() {
      return t("logViewer.level.error", "Error");
    },
  },
  warn: {
    tone: "warn",
    icon: TriangleExclamationPoint,
    get label() {
      return t("logViewer.level.warn", "Warning");
    },
  },
  info: {
    tone: "info",
    icon: Info,
    get label() {
      return t("logViewer.level.info", "Info");
    },
  },
  debug: {
    tone: "idle",
    icon: CircleDashed,
    get label() {
      return t("logViewer.level.debug", "Debug");
    },
  },
  trace: {
    tone: "idle",
    icon: CircleDotDashed,
    get label() {
      return t("logViewer.level.trace", "Trace");
    },
  },
};

const FILTER_INFO: Record<LevelFilter, { label: string; tone: Tone; icon: LucideIcon }> = {
  errors: {
    tone: "danger",
    icon: CircleX,
    get label() {
      return t("logViewer.filter.errors", "Errors");
    },
  },
  warnings: {
    tone: "warn",
    icon: TriangleExclamationPoint,
    get label() {
      return t("logViewer.filter.warnings", "Warnings");
    },
  },
  info: {
    tone: "info",
    icon: Info,
    get label() {
      return t("logViewer.filter.info", "Info");
    },
  },
  debug: {
    tone: "idle",
    icon: CircleDashed,
    get label() {
      return t("logViewer.filter.debug", "Debug");
    },
  },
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

/** A function that stays the same from render to render and always runs the latest `fn`. */
function useStable<A extends unknown[], R>(fn: (...args: A) => R): (...args: A) => R {
  const latest = useRef(fn);
  latest.current = fn;
  return useCallback((...args: A) => latest.current(...args), []);
}

/**
 * Follows every source's logs into one `LogBuffer`, in time order and capped at `maxLines`. Each
 * follow also feeds the backend's view `viewId`, where queries run. The buffer takes each batch as
 * it arrives; the window renders once a frame, however many batches came in it.
 */
function useLogFeed(sources: LogSource[], initialTail: number, maxLines: number, viewId: string) {
  const engine = useActiveKind();
  const [buffer] = useState(() => new LogBuffer(maxLines));
  const [, setVersion] = useState(buffer.version);
  const [status, setStatus] = useState<Record<string, SourceStatus>>({});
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
      setVersion(buffer.version);
    });
  }, [buffer]);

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
          buffer.add(batch, id);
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
    [engine, publish, setSource, buffer],
  );

  const clear = useCallback(() => {
    buffer.clear();
    setVersion(buffer.version);
  }, [buffer]);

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
    buffer.setMax(maxLines);
    setVersion(buffer.version);
  }, [buffer, maxLines]);

  return { buffer, status, clear };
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

const InlineSwitch = memo(function InlineSwitch({ label, isSelected, isDisabled, onChange }: { label: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  return (
    <Switch className="switch" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange} style={{ minHeight: 0, gap: "var(--s2)" }}>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span style={{ fontSize: "var(--text-sm)" }}>{label}</span>
    </Switch>
  );
});

/**
 * The level counts, read by each count itself: a new line renders the numbers that changed and
 * not the toggle group around them, whose React Aria state would commit again after it.
 */
const LevelCounts = createContext<Record<LevelFilter, number>>({ errors: 0, warnings: 0, info: 0, debug: 0 });

function LevelCount({ level }: { level: LevelFilter }) {
  return <span className="segment-count num">{formatCount(useContext(LevelCounts)[level])}</span>;
}

/** All, or any mix of Errors, Warnings, Info and Debug, each with how many entries it holds. */
const LevelFilterControl = memo(function LevelFilterControl({ levels, onChange }: { levels: ReadonlySet<LevelFilter>; onChange: (levels: ReadonlySet<LevelFilter>) => void }) {
  const t = useT();
  return (
    <ToggleButtonGroup
      className="segmented log-levels"
      aria-label={t("logViewer.filter.label", "Levels to show")}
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
        {t("logViewer.filter.all", "All")}
      </ToggleButton>
      {LEVEL_FILTERS.map((level) => {
        const info = FILTER_INFO[level];
        return (
          <ToggleButton key={level} id={level} className="segment">
            <span className="lamp" data-tone={info.tone}>
              <info.icon className="lamp-icon" size={12} strokeWidth={2.25} aria-hidden="true" />
            </span>
            {info.label}
            <LevelCount level={level} />
          </ToggleButton>
        );
      })}
    </ToggleButtonGroup>
  );
});

/** Previous Error and Next Error. */
const ErrorNav = memo(function ErrorNav({ hasErrors, onJump }: { hasErrors: boolean; onJump: (direction: 1 | -1) => void }) {
  const t = useT();
  return (
    <ButtonGroup label={t("logViewer.toolbar.errors", "Errors")}>
      <IconButton
        size="sm"
        variant="default"
        icon={ChevronUp}
        label={t("logViewer.toolbar.previousError", "Previous Error")}
        tooltip={t("logViewer.toolbar.previousErrorTooltip", "Previous Error ({{shortcut}})", { shortcut: "Shift+F8" })}
        isDisabled={!hasErrors}
        onPress={() => onJump(-1)}
      />
      <IconButton
        size="sm"
        variant="default"
        icon={ChevronDown}
        label={t("logViewer.toolbar.nextError", "Next Error")}
        tooltip={t("logViewer.toolbar.nextErrorTooltip", "Next Error ({{shortcut}})", { shortcut: "F8" })}
        isDisabled={!hasErrors}
        onPress={() => onJump(1)}
      />
    </ButtonGroup>
  );
});

const FollowToggle = memo(function FollowToggle({ follow, onFollow }: { follow: boolean; onFollow: (on: boolean) => void }) {
  const t = useT();
  return (
    <ToggleButton className="btn btn-sm" isSelected={follow} onChange={onFollow}>
      {t("logViewer.toolbar.follow", "Follow")}
    </ToggleButton>
  );
});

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
  const t = useT();
  const { line, more } = entry;
  const structured = isStructured(line);
  const explain = useAssist({ label: t("logViewer.detail.explain", "Explain"), subject, enabled: !!explainInput, input: () => explainInput!() });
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
                <button
                  type="button"
                  className="log-field-value"
                  translate="no"
                  title={t("logViewer.detail.addField", "Add {{term}} to the query", { term: fieldTerm(key, value) })}
                  onClick={() => onFilter(key, value)}
                >
                  <Styled text={value} needles={needles} />
                </button>
              </dd>
            </div>
          ))}
        </dl>
      )}
      {line.fieldsTruncated && <p className="log-detail-note">{t("logViewer.detail.truncated", "Some fields aren't listed. The raw line has all of them.")}</p>}
      {structured && (
        <p className="log-raw">
          <span className="log-detail-note">{t("logViewer.detail.raw", "Raw")}</span>
          <code translate="no">
            <Styled text={line.text} styles={line.styles} needles={needles} />
          </code>
        </p>
      )}
      <div className="log-detail-actions">
        {canExplain && explain.button}
        {structured && (
          <Button size="sm" variant="quiet" icon={Braces} onPress={() => onCopy("json")}>
            {t("logViewer.copy.json", "Copy as JSON")}
          </Button>
        )}
        <Button size="sm" variant="quiet" icon={Copy} onPress={() => onCopy("entry")}>
          {more.length ? t("logViewer.copy.entry", "Copy Entry") : t("logViewer.copy.line", "Copy Line")}
        </Button>
      </div>
      {canExplain && explain.panel}
    </div>
  );
}

/** What a row does for its entry, the same object for every row for the life of the list. */
interface RowActions {
  toggle: (id: number) => void;
  filter: (key: string, value: string) => void;
  copy: (entry: LogEntry, what: "json" | "entry") => void;
  explain: (entry: LogEntry) => AssistInput;
  subject: (entry: LogEntry) => string;
  /** Tells the list which element shows an entry, or that it's gone. */
  attach: (node: HTMLElement, entry: LogEntry | null) => void;
  /** A row's measured height, or null once it's one line again. */
  resize: (entry: LogEntry, px: number | null) => void;
  /** Watches rows that wrap or open; null where there's no ResizeObserver. */
  sizer: ResizeObserver | null;
}

interface RowProps {
  entry: LogEntry;
  uid: string;
  /** The service it came from, in an app's merged logs. */
  source?: { name: string; color: number };
  showTime: boolean;
  /** Whether any entry has a level, so every row keeps the level column. */
  showLevel: boolean;
  /** Whether any entry opens, so every row keeps the disclosure column. */
  disclose: boolean;
  expandable: boolean;
  open: boolean;
  current: boolean;
  /** It wraps or it's open, so its height is measured. */
  measure: boolean;
  needles: readonly string[];
  explain: boolean;
  actions: RowActions;
}

/**
 * One entry, or a gap where the follow skipped lines. Memoized, so a new line renders its own row
 * and no other. The list writes where a row sits, its index and its row number straight to the
 * element (`place` in `Logs`), so older lines leaving the top or a row above growing don't render
 * every row again.
 */
const LogRow = memo(function LogRow({ entry, uid, source, showTime, showLevel, disclose, expandable, open, current, measure, needles, explain, actions }: RowProps) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const node = ref.current!;
    actions.attach(node, entry);
    return () => actions.attach(node, null);
  }, [entry, actions]);
  useLayoutEffect(() => {
    const node = ref.current!;
    if (!measure) {
      actions.resize(entry, null);
      return;
    }
    actions.sizer?.observe(node);
    return () => actions.sizer?.unobserve(node);
    // A new object for the same entry keeps its element, which is what's observed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [measure, actions]);

  const { line, more } = entry;
  if (entry.skipped) {
    return (
      <div ref={ref} data-id={entry.id} className="log-entry log-gap" tabIndex={-1} role="row" aria-level={1} aria-labelledby={`${uid}-${entry.id}`}>
        <div className="log-line" role="gridcell">
          {disclose && <span className="log-disclose" aria-hidden="true" />}
          {showTime && <span className="log-time">{formatLogTime(line.timestamp)}</span>}
          {source && (
            <span className="log-source" data-color={source.color} translate="no">
              {source.name}
            </span>
          )}
          {showLevel && <span className="log-level" />}
          <span className="log-gap-text" id={`${uid}-${entry.id}`}>
            <FastForward size={12} aria-hidden="true" />
            {t("logViewer.row.skipped", { one: "Skipped {{count}} line to keep up", other: "Skipped {{count}} lines to keep up" }, { count: entry.skipped })}
          </span>
        </div>
      </div>
    );
  }
  // What a screen reader hears when arrows or F8 land here: source, level and message.
  const named = [source && `${uid}-${entry.id}-source`, showLevel && line.level && `${uid}-${entry.id}-level`, `${uid}-${entry.id}`].filter(Boolean).join(" ");
  return (
    <div
      ref={ref}
      data-id={entry.id}
      className="log-entry"
      data-level={entry.bucket ?? undefined}
      data-open={open || undefined}
      data-current={current || undefined}
      tabIndex={-1}
      role="row"
      aria-level={1}
      aria-expanded={expandable ? open : undefined}
      aria-labelledby={named}
      onKeyDown={(e) => {
        if (!expandable || e.target !== e.currentTarget) return;
        // As in any tree: Enter or Space toggles, → opens and ← closes.
        const want = e.key === "Enter" || e.key === " " ? !open : e.key === "ArrowRight" ? true : e.key === "ArrowLeft" ? false : null;
        if (want === null) return;
        e.preventDefault();
        if (want !== open) actions.toggle(entry.id);
      }}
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
                actions.toggle(entry.id);
              }
            : undefined
        }
      >
        {disclose && (
          // The row says whether it's open; this marker is for the eye and the mouse.
          <span className="log-disclose" aria-hidden="true" title={expandable ? (open ? t("logViewer.row.hideDetails", "Hide details") : t("logViewer.row.showDetails", "Show details")) : undefined}>
            {expandable && <ChevronRight size={12} aria-hidden="true" />}
          </span>
        )}
        {showTime && <span className="log-time">{formatLogTime(line.timestamp)}</span>}
        {source && (
          <span className="log-source" id={`${uid}-${entry.id}-source`} data-color={source.color} translate="no">
            {source.name}
          </span>
        )}
        {showLevel && (
          <span className="log-level" id={`${uid}-${entry.id}-level`}>
            {line.level && <Lamp spec={LEVEL_LAMPS[line.level]} size={12} />}
          </span>
        )}
        <span className="log-text" id={`${uid}-${entry.id}`} translate="no">
          {line.message !== undefined ? <Styled text={line.message} needles={needles} /> : <Styled text={line.text} styles={line.styles} needles={needles} />}
          {more.length > 0 && !open && <span className="log-more">{t("logViewer.row.more", { one: "+{{count}} line", other: "+{{count}} lines" }, { count: more.length })}</span>}
        </span>
      </div>
      {open && (
        <div role="gridcell">
          <LogDetail
            entry={entry}
            needles={needles}
            onFilter={actions.filter}
            explainInput={explain ? () => actions.explain(entry) : undefined}
            subject={actions.subject(entry)}
            onCopy={(what) => actions.copy(entry, what)}
          />
        </div>
      )}
    </div>
  );
});

/** Summary, Rules, Copy and Clear beside the query field. */
const LogActions = memo(function LogActions({
  summaryOpen,
  onSummary,
  rules,
  fired,
  onRules,
  copyLabel,
  canCopy,
  onCopy,
  canClear,
  onClear,
}: {
  summaryOpen: boolean;
  onSummary: (on: boolean) => void;
  /** How many alert rules this tab has, or null when they're off. */
  rules: number | null;
  fired: number;
  onRules: () => void;
  copyLabel: string;
  canCopy: boolean;
  onCopy: () => void;
  canClear: boolean;
  onClear: () => void;
}) {
  const t = useT();
  return (
    <>
      <ToggleButton className="btn btn-sm btn-quiet" isSelected={summaryOpen} onChange={onSummary}>
        <ChartColumn size={14} aria-hidden="true" />
        <span className="btn-label">{t("logViewer.summary", "Summary")}</span>
      </ToggleButton>
      {rules !== null && (
        <AriaButton className="btn btn-sm btn-quiet logs-rules" data-fired={fired > 0 || undefined} onPress={onRules}>
          <BellRing size={14} aria-hidden="true" />
          <span className="btn-label">{t("logViewer.rules.label", "Rules")}</span>
          {rules > 0 && (
            <span className="segment-count num">
              {fired > 0 ? (
                <T
                  id="logViewer.rules.count"
                  message={{ one: "{{rules}}{{#hidden}}, {{count}} fired in the last hour{{/hidden}}", other: "{{rules}}{{#hidden}}, {{count}} fired in the last hour{{/hidden}}" }}
                  values={{ rules, count: fired, hidden: (text) => <span className="visually-hidden">{text}</span> }}
                />
              ) : (
                formatCount(rules)
              )}
            </span>
          )}
        </AriaButton>
      )}
      <IconButton size="sm" icon={Copy} label={copyLabel} isDisabled={!canCopy} onPress={onCopy} />
      <IconButton
        size="sm"
        icon={Eraser}
        label={t("logViewer.clear.label", "Clear")}
        tooltip={t("logViewer.clear.tooltip", "Clear the lines shown so far. The engine keeps the whole log.")}
        isDisabled={!canClear}
        onPress={onClear}
      />
    </>
  );
});

/** An app's services, each a chip that hides or shows its lines. */
const LogSources = memo(function LogSources({
  sources,
  info,
  hidden,
  onToggle,
}: {
  sources: LogSource[];
  info: Map<string, { name: string; color: number }>;
  hidden: ReadonlySet<string>;
  onToggle: (id: string) => void;
}) {
  const t = useT();
  return (
    <div className="logs-filters">
      <span className="suggest-row" role="group" aria-label={t("logViewer.services", "Services to show")}>
        {sources.map((s) => (
          <AriaButton key={s.id} className="suggest-chip app-log-chip" data-color={info.get(s.id)?.color} aria-pressed={!hidden.has(s.id)} onPress={() => onToggle(s.id)}>
            <span className="app-dot" aria-hidden="true" />
            {s.name}
          </AriaButton>
        ))}
      </span>
    </div>
  );
});

/** A container's logs: the Logs tab on a container. Its saved queries are its app's, when it's in one. */
export function LogViewer({ containerId, containerName, state, app = null }: { containerId: string; containerName: string; state: ContainerState; app?: string | null }) {
  const t = useT();
  const sources = useMemo(() => [{ id: containerId, name: containerName, state }], [containerId, containerName, state]);
  const saved = useMemo<QueryScope>(() => (app ? { kind: "app", name: app } : { kind: "container", name: containerName }), [app, containerName]);
  const alerts = useMemo<AlertTarget>(() => ({ kind: "container", name: containerName, app }), [containerName, app]);
  return <Logs sources={sources} label={containerName} initialTail={1_000} emptyText={t("logViewer.empty", "This container hasn't written any logs yet.")} saved={saved} alerts={alerts} />;
}

/** How long typing settles before the query runs. */
const QUERY_DEBOUNCE_MS = 200;
/** A query with a time range runs again this often, so "the last 15 minutes" stays that. */
const SLIDE_MS = 30_000;
/** Rows drawn past each edge of the viewport, so scrolling finds them already there. */
const OVERSCAN = 20;
/** The list draws again once the viewport comes this many rows from the edge of what's drawn. */
const EDGE = 6;
/** The viewport assumed until the list has measured it, and where nothing measures (tests). */
const FALLBACK_VIEWPORT = 800;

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
 *
 * Following a busy log is the hot path (docs/performance.md, "Following a log"). The buffer folds
 * each batch in without going over what it holds, a new line renders only its own row and the
 * counts, and the list is virtualized by hand from the buffer's row heights: rows are one line
 * tall unless they wrap or open, so only those are measured, and following writes `scrollTop`
 * itself rather than asking for a render.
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
  const t = useT();
  const { preferences, update, managed } = usePreferences();
  const { notify } = useActivity();
  const maxLines = preferences.logMaxLines;
  const wrap = preferences.logWrap;
  const showTime = preferences.logTimestamps;
  // The level column fits this language's longest level, so every row's text starts in line.
  const levelChars = useMemo(() => Math.max(...Object.values(LEVEL_LAMPS).map((l) => [...l.label].length)), [t]);
  const signature = sources.map((s) => s.id).join("\n");
  // A view per set of sources: changing them starts fresh lines in a fresh view.
  const viewId = useMemo(() => crypto.randomUUID(), [signature, initialTail]);
  useEffect(() => () => void logQueryApi.close(viewId).catch(() => undefined), [viewId]);
  const { buffer, status, clear } = useLogFeed(sources, initialTail, maxLines, viewId);

  const [params] = useSearchParams();
  // Both writes below build on each other, so a debounced query can't undo the Summary toggle.
  const writeParams = useParamWriter();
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
        (e: { message?: string }) => ticket === asked.current && setQueryError({ message: e.message ?? t("logViewer.query.failed", "The query didn't run."), at: 0, len: 0 }),
      );
      if (text !== written.current) {
        written.current = text;
        writeParams((p) => (text ? p.set("q", text) : p.delete("q")));
      }
    };
    const timer = window.setTimeout(run, text === appliedText ? 0 : QUERY_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
    // `appliedText` and `hasError` only decide whether and when; a new answer mustn't run the query again.
  }, [query, viewId]);

  // "The last 15 minutes" moves with the clock: a query with a time range runs again now and then.
  const sliding = useMemo(() => lex(appliedText).some((token) => token.kind === "time"), [appliedText]);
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
  const filters = useMemo<LogFilters>(() => ({ match, levels, hidden }), [match, levels, hidden]);
  // The filters apply before anything below reads what's shown; the same filters again change nothing.
  buffer.setFilters(filters);
  const version = buffer.version;
  const view = useMemo(
    () => ({
      held: buffer.held,
      counts: buffer.counts,
      lines: buffer.lines,
      total: buffer.total,
      skipped: buffer.skipped,
      trimmed: buffer.trimmed,
      errors: buffer.errorCount,
      formats: formatSummary(buffer.formats, formatCount),
      anyLevel: buffer.anyLevel,
      anyExpandable: buffer.anyExpandable,
    }),
    // `version` stands for everything the buffer holds; `t` for the format names' language.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [buffer, version, t],
  );
  // The same object while the numbers stay the same, so the counts render only when one changes.
  const { errors: errorsCounted, warnings, info, debug } = view.counts;
  const levelCounts = useMemo(() => ({ errors: errorsCounted, warnings, info, debug }), [errorsCounted, warnings, info, debug]);

  const alertsOn = useFeature("log-alerts");
  const alertsList = useAlerts(alertsOn && !!alerts);
  const rules = alerts ? rulesFor(alertsList.data, alerts) : [];
  const now = Date.now();
  const firedRules = rules.filter((r) => ruleState(r, true, now) === "fired").length;
  // With AI on, error and warning entries open too, so they can be explained.
  const aiOn = useAiOn();
  const engine = useActiveKind();
  const explainable = (entry: LogEntry) => aiOn && (entry.bucket === "errors" || entry.bucket === "warnings");
  const canOpen = (entry: LogEntry) => !entry.skipped && (isExpandable(entry) || explainable(entry));
  const anyOpenable = view.anyExpandable || (aiOn && (view.counts.errors > 0 || view.counts.warnings > 0));
  const sourceName = (entry: LogEntry) => sourceInfo.get(entry.source)?.name ?? label;
  const filtered = applied.set !== null || levels.size > 0 || hidden.size > 0;
  const currentIndex = current === null ? -1 : buffer.indexOfId(current);
  // No line shows: the filters leave nothing, or nothing has come yet. Gaps alone don't make a list.
  const listed = view.lines > 0;

  // ───────────── The list ─────────────

  const [, redraw] = useReducer((n: number) => n + 1, 0);
  /** The scroller's scrollTop and height, as last seen. */
  const viewport = useRef({ top: 0, height: 0 });
  /** The rows the last render drew. */
  const drawn = useRef({ from: 0, to: -1 });
  const group = useRef<HTMLDivElement>(null);
  const probe = useRef<HTMLSpanElement>(null);
  const rowEls = useRef(new Map<number, HTMLElement>());
  const rowEntries = useRef(new WeakMap<Element, LogEntry>());
  const placed = useRef(new WeakMap<Element, { y: number; index: number }>());
  const followRef = useRef(follow);
  followRef.current = follow;

  const rows = buffer.length;
  const viewportHeight = viewport.current.height || FALLBACK_VIEWPORT;
  // Rows that left the top since the last render, which a reader scrolled up mustn't see move.
  const droppedSeen = useRef(buffer.droppedHeight);
  const dropped = buffer.droppedHeight - droppedSeen.current;
  // Following draws the newest rows, wherever the scroller still is.
  const top = follow ? Math.max(0, buffer.totalHeight - viewportHeight) : Math.max(0, viewport.current.top - dropped);
  const from = Math.max(0, buffer.indexAt(top) - OVERSCAN);
  const to = listed ? Math.min(rows - 1, buffer.indexAt(top + viewportHeight) + OVERSCAN) : -1;

  /** Writes where each drawn row sits, its index and its row number, and the list's height. */
  const place = useCallback(() => {
    const list = group.current;
    if (!list) return;
    list.style.height = `${buffer.totalHeight}px`;
    const { from, to } = drawn.current;
    let y = buffer.offset(from);
    for (let index = from; index <= to; index++) {
      const entry = buffer.at(index);
      if (!entry) break;
      const el = rowEls.current.get(entry.id);
      if (el) {
        const last = placed.current.get(el);
        if (last?.y !== y) el.style.transform = `translateY(${y}px)`;
        if (last?.index !== index) {
          el.dataset.index = String(index);
          el.setAttribute("aria-rowindex", String(index + 1));
        }
        placed.current.set(el, { y, index });
      }
      y += buffer.height(index);
    }
  }, [buffer]);

  /** Keeps the newest row in view while following. */
  const stick = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const bottom = buffer.totalHeight - (viewport.current.height || el.clientHeight);
    if (bottom > 0 && Math.abs(el.scrollTop - bottom) > 0.5) el.scrollTop = bottom;
    viewport.current.top = el.scrollTop;
  }, [buffer]);

  /** Whether the rows drawn reach past the viewport, by `EDGE` rows where there are more. */
  const covered = useCallback(() => {
    const { from, to } = drawn.current;
    const n = buffer.length;
    if (!n || to < 0) return true;
    const { top, height } = viewport.current;
    const first = buffer.indexAt(top);
    const last = buffer.indexAt(top + (height || FALLBACK_VIEWPORT));
    return (from === 0 || first >= from + EDGE) && (to >= n - 1 || last <= to - EDGE);
  }, [buffer]);

  // Rows that change height move the rows after them at once, and the scroll position on the next
  // frame: a ResizeObserver callback runs before the scroller is laid out again, so a scroll
  // written then stops short of the rows just measured. Rows above the viewport move it with them.
  const shift = useRef({ pending: false, frame: 0, above: 0 });
  const settle = useCallback(() => {
    shift.current.pending = false;
    place();
    if (shift.current.frame) return;
    shift.current.frame = requestAnimationFrame(() => {
      shift.current.frame = 0;
      const el = scroller.current;
      if (el) {
        if (followRef.current) stick();
        else if (shift.current.above) {
          el.scrollTop += shift.current.above;
          viewport.current.top = el.scrollTop;
        }
      }
      shift.current.above = 0;
      if (!covered()) redraw();
    });
  }, [place, stick, covered]);
  useEffect(() => () => cancelAnimationFrame(shift.current.frame), []);
  const resize = useCallback(
    (entry: LogEntry, px: number | null) => {
      const at = buffer.offsetOf(entry);
      const moved = buffer.measure(entry, px);
      if (!moved) return;
      if (at >= 0 && at < viewport.current.top) shift.current.above += moved;
      if (shift.current.pending) return;
      shift.current.pending = true;
      queueMicrotask(settle);
    },
    [buffer, settle],
  );
  const [sizer] = useState(() =>
    typeof ResizeObserver === "undefined"
      ? null
      : new ResizeObserver((records) => {
          for (const r of records) {
            const entry = rowEntries.current.get(r.target);
            const px = r.borderBoxSize?.[0]?.blockSize ?? r.contentRect.height;
            if (entry && r.target.isConnected && px > 0) resize(entry, px);
          }
        }),
  );
  useEffect(() => () => sizer?.disconnect(), [sizer]);

  // The line height (it follows the text size) and the viewport, measured as they change.
  useLayoutEffect(() => {
    const el = scroller.current;
    const line = probe.current;
    if (!el || !line) return;
    const measureLine = () => {
      if (!buffer.setRowHeight(line.getBoundingClientRect().height)) return;
      settle();
      redraw();
    };
    const measureViewport = () => {
      viewport.current = { top: el.scrollTop, height: el.clientHeight };
      if (followRef.current) stick();
      if (!covered()) redraw();
    };
    measureLine();
    measureViewport();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver((records) => records.forEach((r) => (r.target === line ? measureLine() : measureViewport())));
    watch.observe(el);
    watch.observe(line);
    return () => watch.disconnect();
  }, [buffer, settle, stick, covered]);

  // Lines that stop wrapping are one line again, measured or not, but for the ones open.
  const wrapped = useRef(wrap);
  useLayoutEffect(() => {
    if (wrapped.current === wrap) return;
    wrapped.current = wrap;
    if (!wrap) buffer.forgetSizes((entry) => open.has(entry.id));
    settle();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wrap]);

  // After every render: place the rows drawn, and keep following, or keep the rows being read in
  // place as older lines leave the top.
  useLayoutEffect(() => {
    drawn.current = { from, to };
    place();
    const el = scroller.current;
    const gone = buffer.droppedHeight - droppedSeen.current;
    droppedSeen.current = buffer.droppedHeight;
    if (follow) stick();
    else if (gone > 0 && el) {
      el.scrollTop = Math.max(0, el.scrollTop - gone);
      viewport.current.top = el.scrollTop;
    }
  });

  /** Brings a row into view and draws it there at once, so focus can move to it. */
  const scrollToRow = (index: number, align: "auto" | "center") => {
    const el = scroller.current;
    if (!el) return;
    const height = el.clientHeight;
    const y = buffer.offset(index);
    const size = buffer.height(index);
    let next = el.scrollTop;
    if (align === "center") next = y - (height - size) / 2;
    else if (y < next) next = y;
    else if (y + size > next + height) next = y + size - height;
    next = Math.max(0, Math.min(next, buffer.totalHeight - height));
    if (next !== el.scrollTop) el.scrollTop = next;
    viewport.current = { top: el.scrollTop, height: height || viewport.current.height };
    if (!covered()) flushSync(redraw);
  };

  // Only the person scrolling turns following off. Rows measured after a batch lands move the
  // content too, and those scrolls shouldn't count.
  const intent = useRef(0);
  const holding = useRef(false);
  const markIntent = () => {
    intent.current = performance.now();
  };
  const stopFollowing = () => {
    followRef.current = false;
    setFollow(false);
  };
  const onFollow = useCallback((on: boolean) => {
    followRef.current = on;
    setFollow(on);
  }, []);

  const firstShown = () => buffer.indexAt(viewport.current.top);
  const lastShown = () => buffer.indexAt(viewport.current.top + (viewport.current.height || FALLBACK_VIEWPORT) - 1);

  /** ↑ and ↓ move between entries; each entry's details button (or the entry itself) takes focus. */
  const onScrollerKey = (e: KeyboardEvent<HTMLDivElement>) => {
    markIntent();
    if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !listed) return;
    const row = (e.target as HTMLElement).closest<HTMLElement>(".log-entry");
    const down = e.key === "ArrowDown";
    const index = row ? Number(row.dataset.index) + (down ? 1 : -1) : down ? firstShown() : lastShown();
    e.preventDefault();
    const target = Math.max(0, Math.min(rows - 1, index));
    scrollToRow(target, "auto");
    focusEntry(target);
  };

  function focusEntry(index: number) {
    scroller.current?.querySelector<HTMLElement>(`.log-entry[data-index="${index}"]`)?.focus({ preventScroll: true });
  }
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    viewport.current.top = el.scrollTop;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    if (atBottom) {
      if (!follow) onFollow(true);
    } else if (holding.current || performance.now() - intent.current < 800) {
      if (follow) stopFollowing();
    } else if (follow) {
      el.scrollTop = el.scrollHeight;
      viewport.current.top = el.scrollTop;
    }
    setAtTop(el.scrollTop < 8 && el.scrollHeight > el.clientHeight);
    if (!covered()) flushSync(redraw);
  };

  // ───────────── Actions ─────────────

  const toggle = useCallback((id: number) => {
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
    // Reading an entry shouldn't be scrolled away by the next batch.
    followRef.current = false;
    setFollow(false);
  }, []);

  /** A field value adds `key=value` to the query, which runs at once. */
  const addField = useCallback((key: string, value: string) => setQuery((q) => addTerm(q, fieldTerm(key, value))), []);

  const setSummary = useCallback((on: boolean) => writeParams((p) => (on ? p.set("summary", "1") : p.delete("summary"))), [writeParams]);

  /** A query from the summary or a saved query: it runs, and focus stays where it was. */
  const runQuery = useCallback((next: string) => setQuery(next), []);

  const showEverything = () => {
    setQuery("");
    setLevels(NO_LEVELS);
    setHidden(NO_SOURCES);
  };

  const clearAll = useStable(() => {
    clear();
    void logQueryApi.clear(viewId).catch(() => undefined);
    setOpen(new Set());
    setCurrent(null);
  });

  /** Moves to the next or previous error, from the current one or from what's on screen. */
  const jump = useStable((direction: 1 | -1) => {
    if (view.errors === 0) return;
    let from = currentIndex;
    if (from < 0) from = direction === 1 ? firstShown() - 1 : lastShown() + 1;
    const target = buffer.nextError(from, direction);
    if (target < 0) return;
    stopFollowing();
    setCurrent(buffer.at(target)!.id);
    scrollToRow(target, "center");
    if (scroller.current?.contains(document.activeElement)) requestAnimationFrame(() => focusEntry(target));
  });

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "F8" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      jump(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape" && current !== null && scroller.current?.contains(e.target as Node)) {
      setCurrent(null);
    }
  };

  const copy = async (text: string, title: string) => {
    await navigator.clipboard.writeText(text);
    notify({ tone: "ok", title }, "info");
  };
  const copyEntries = (list: LogEntry[], title: string) =>
    copy(
      list
        .filter((e) => !e.skipped)
        .map((e) => entryText(e, showTime))
        .join("\n"),
      title,
    );
  const copyEntry = (entry: LogEntry) => copyEntries([entry], entry.more.length ? t("logViewer.copied.entry", "Copied log entry") : t("logViewer.copied.line", "Copied log line"));
  const copyJson = (entry: LogEntry) => copy(entryJson(entry), t("logViewer.copied.json", "Copied entry as JSON"));
  const copyShown = useStable(() => copyEntries(buffer.shown(), t("logViewer.copied.lines", { one: "Copied {{count}} log lines", other: "Copied {{count}} log lines" }, { count: view.lines })));
  const copyAllLabel = filtered
    ? t("logViewer.copy.matching", { one: "Copy {{count}} Matching Lines", other: "Copy {{count}} Matching Lines" }, { count: view.lines })
    : t("logViewer.copy.all", "Copy All Lines");

  const explainInput = (entry: LogEntry): AssistInput => {
    const entries = buffer.entries();
    const at = entries.findIndex((e) => e.id === entry.id);
    const near = (from: number, to: number) =>
      entries
        .slice(Math.max(0, from), Math.max(0, to))
        .filter((e) => e.source === entry.source && !e.skipped)
        .map((e) => e.line.text);
    return {
      assist: "logEntry",
      engine,
      entry: {
        container: sourceName(entry),
        level: entry.line.level ?? null,
        timestamp: entry.line.timestamp,
        format: entry.format ? formatName(entry.format) : null,
        message: entry.line.message ?? entry.line.text,
        raw: entry.line.text,
        trace: entry.more.map((m) => m.text),
        fields: entry.line.fields ?? [],
        before: near(at - 60, at).slice(-15),
        after: near(at + 1, at + 20).slice(0, 5),
      },
    };
  };

  const rowCopy = useStable((entry: LogEntry, what: "json" | "entry") => (what === "json" ? void copyJson(entry) : void copyEntry(entry)));
  const rowExplain = useStable(explainInput);
  const rowSubject = useStable((entry: LogEntry) => `${sourceName(entry)}: ${entry.line.message ?? entry.line.text}`.slice(0, 160));
  const attach = useCallback((node: HTMLElement, entry: LogEntry | null) => {
    if (entry) {
      rowEls.current.set(entry.id, node);
      rowEntries.current.set(node, entry);
      return;
    }
    const was = rowEntries.current.get(node);
    if (was && rowEls.current.get(was.id) === node) rowEls.current.delete(was.id);
    rowEntries.current.delete(node);
  }, []);
  const actions = useMemo<RowActions>(
    () => ({ toggle, filter: addField, copy: rowCopy, explain: rowExplain, subject: rowSubject, attach, resize, sizer }),
    [toggle, addField, rowCopy, rowExplain, rowSubject, attach, resize, sizer],
  );

  const onTime = useCallback((on: boolean) => update({ logTimestamps: on }), [update]);
  const onWrap = useCallback((on: boolean) => update({ logWrap: on }), [update]);
  const toggleSource = useCallback(
    (id: string) =>
      setHidden((h) => {
        const next = new Set(h);
        if (next.has(id)) next.delete(id);
        else next.add(id);
        return next;
      }),
    [],
  );
  const openRules = useCallback(() => setRulesOpen(true), []);

  /** The entry a right-click landed on, by the id its row carries. */
  const entryAt = (target: Element) => {
    const row = target.closest<HTMLElement>(".log-entry");
    if (!row) return undefined;
    const id = Number(row.dataset.id);
    const shown = buffer.at(Number(row.dataset.index));
    if (shown?.id === id) return shown;
    const index = buffer.indexOfId(id);
    return index < 0 ? undefined : buffer.at(index);
  };

  const logMenu = useMenuResolver((target) => {
    const found = entryAt(target);
    const entry = found?.skipped ? undefined : found;
    return {
      label: t("logViewer.menu.label", "Logs"),
      actions: [
        ...(entry ? [{ id: "line", label: entry.more.length ? t("logViewer.copy.entry", "Copy Entry") : t("logViewer.copy.line", "Copy Line"), icon: Copy }] : []),
        ...(entry && isStructured(entry.line) ? [{ id: "json", label: t("logViewer.copy.json", "Copy as JSON"), icon: Braces }] : []),
        ...(entry && canOpen(entry)
          ? [{ id: "details", label: open.has(entry.id) ? t("logViewer.menu.hideDetails", "Hide Details") : t("logViewer.menu.showDetails", "Show Details"), icon: ChevronRight }]
          : []),
        { id: "all", label: copyAllLabel, icon: Copy, disabled: !listed, separatorBefore: !!entry },
        { id: "follow", label: follow ? t("logViewer.menu.stopFollowing", "Stop Following") : t("logViewer.menu.followLatest", "Follow Latest"), icon: ArrowDown, separatorBefore: true },
        {
          id: "time",
          label: showTime ? t("logViewer.menu.hideTimestamps", "Hide Timestamps") : t("logViewer.menu.showTimestamps", "Show Timestamps"),
          icon: Clock,
          disabled: "logTimestamps" in managed.locked,
        },
        { id: "wrap", label: wrap ? t("logViewer.menu.unwrap", "Don't Wrap Lines") : t("logViewer.menu.wrap", "Wrap Lines"), icon: WrapText, disabled: "logWrap" in managed.locked },
        { id: "clear", label: t("logViewer.clear.label", "Clear"), icon: Eraser, separatorBefore: true, disabled: view.held === 0 },
      ],
      onAction: (id) => {
        if (id === "line" && entry) void copyEntry(entry);
        else if (id === "json" && entry) void copyJson(entry);
        else if (id === "details" && entry) toggle(entry.id);
        else if (id === "all") void copyShown();
        else if (id === "follow") onFollow(!follow);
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
    const error = status[sources[0]?.id]?.error;
    statusText =
      state === "connecting"
        ? t("logViewer.status.connecting", "Connecting…")
        : state === "live"
          ? follow
            ? t("logViewer.status.following", "Following")
            : t("logViewer.status.paused", "Paused while you scroll")
          : state === "ended"
            ? isRunning(sources[0]?.state ?? null)
              ? t("logViewer.status.reconnecting", "Reconnecting…")
              : t("logViewer.status.ended", "Stream ended. Logs resume when the container starts.")
            : error != null
              ? t("logViewer.status.unavailable", "Logs unavailable: {{error}}", { error })
              : t("logViewer.status.unavailableUnknown", "Logs unavailable: the engine didn't say why.");
  } else {
    const live = states.filter((s) => s === "live").length;
    statusText = connecting
      ? t("logViewer.status.connecting", "Connecting…")
      : live === 0
        ? t("logViewer.status.noneStreaming", "No service is streaming. Logs resume when the app starts.")
        : !follow
          ? t("logViewer.status.paused", "Paused while you scroll")
          : live === sources.length
            ? t("logViewer.status.followingAll", { one: "Following {{count}} services", other: "Following {{count}} services" }, { count: sources.length })
            : t("logViewer.status.followingSome", { one: "Following {{count}} of {{total}} services", other: "Following {{count}} of {{total}} services" }, { count: live, total: sources.length });
  }
  const errorPosition = currentIndex >= 0 ? buffer.errorRank(currentIndex) : -1;
  const currentEntry = currentIndex >= 0 ? buffer.at(currentIndex) : undefined;

  const drawnRows: ReactNode[] = [];
  for (let index = from; index <= to; index++) {
    const entry = buffer.at(index);
    if (!entry) break;
    const expandable = canOpen(entry);
    const isOpen = expandable && open.has(entry.id);
    drawnRows.push(
      <LogRow
        key={entry.id}
        entry={entry}
        uid={uid}
        source={multi ? sourceInfo.get(entry.source) : undefined}
        showTime={showTime}
        showLevel={view.anyLevel}
        disclose={anyOpenable}
        expandable={expandable}
        open={isOpen}
        current={entry.id === current}
        measure={wrap || isOpen}
        needles={needles}
        explain={explainable(entry)}
        actions={actions}
      />,
    );
  }

  return (
    <div className="logs" data-wrap={wrap} ref={logMenu} onKeyDown={onKeyDown} style={{ "--log-level-chars": levelChars } as CSSProperties}>
      <div className="logs-querybar">
        <QueryField label={t("logViewer.query.label", "Query logs for {{name}}", { name: label })} value={query} onChange={setQuery} error={queryError} errorId={queryErrorId} view={viewId} inputRef={queryInput} />
        <span className="logs-querybar-actions">
          <SavedQueries scope={saved} query={query} valid={!queryError} onPick={runQuery} />
          <LogActions
            summaryOpen={summaryOpen}
            onSummary={setSummary}
            rules={alertsOn && alerts ? rules.length : null}
            fired={firedRules}
            onRules={openRules}
            copyLabel={copyAllLabel}
            canCopy={listed}
            onCopy={copyShown}
            canClear={view.held > 0}
            onClear={clearAll}
          />
        </span>
      </div>
      {queryError && (
        <p className="logs-query-error" id={queryErrorId}>
          <CircleX size={14} aria-hidden="true" />
          {queryError.message}
          {applied.text && <span className="logs-query-kept"> {t("logViewer.query.kept", "Showing the last query that read.")}</span>}
        </p>
      )}
      {/* Each piece is memoized: a new line renders the level counts that changed, and nothing else here. */}
      <div className="logs-toolbar">
        <LevelCounts.Provider value={levelCounts}>
          <LevelFilterControl levels={levels} onChange={setLevels} />
        </LevelCounts.Provider>
        {view.formats && (
          <span className="tag log-format" title={view.formats.detail}>
            <span className="visually-hidden">{t("logViewer.toolbar.format", "Format:")} </span>
            {view.formats.label}
          </span>
        )}
        <InlineSwitch label={t("logViewer.toolbar.timestamps", "Timestamps")} isSelected={showTime} isDisabled={"logTimestamps" in managed.locked} onChange={onTime} />
        <InlineSwitch label={t("logViewer.toolbar.wrap", "Wrap Lines")} isSelected={wrap} isDisabled={"logWrap" in managed.locked} onChange={onWrap} />
        <span className="logs-toolbar-end">
          <ErrorNav hasErrors={view.errors > 0} onJump={jump} />
          <FollowToggle follow={follow} onFollow={onFollow} />
        </span>
      </div>
      {multi && <LogSources sources={sources} info={sourceInfo} hidden={hidden} onToggle={toggleSource} />}
      {summaryOpen && (
        <Suspense fallback={<div className="log-summary" aria-busy="true" />}>
          <LogSummary view={viewId} query={appliedText} draft={query} version={`${view.trimmed}:${view.total}`} onQuery={runQuery} onClose={() => setSummary(false)} />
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
          role={listed ? "treegrid" : "log"}
          aria-label={t("logViewer.label", "Logs for {{name}}", { name: label })}
          aria-rowcount={listed ? rows : undefined}
          aria-readonly={listed ? true : undefined}
          aria-live="off"
        >
          <span ref={probe} className="log-probe" aria-hidden="true" />
          {!listed ? (
            filtered && view.held > 0 ? (
              <div className="logs-no-results">
                <NoResults
                  what="lines"
                  query={appliedText || undefined}
                  fact={
                    appliedText ? (
                      <T id="logViewer.noResults.query" message="No lines match “{{query}}”." values={{ query: <span className="no-results-query">{appliedText}</span> }} />
                    ) : (
                      t("logViewer.noResults.filters", "No lines match these filters.")
                    )
                  }
                  onClear={showEverything}
                  clearLabel={levels.size || hidden.size ? t("logViewer.noResults.showEverything", "Show Everything") : t("logViewer.noResults.clearQuery", "Clear Query")}
                />
              </div>
            ) : (
              <p className="palette-empty" style={{ fontFamily: "var(--font-ui)" }}>
                {connecting ? t("logViewer.loading", "Loading logs…") : emptyText}
              </p>
            )
          ) : (
            <div ref={group} role="rowgroup" className="log-rows">
              {drawnRows}
            </div>
          )}
        </div>
        {view.trimmed > 0 && atTop && !filtered && (
          <p className="logs-trimmed" role="status">
            {t(
              "logViewer.trimmed",
              { one: "{{count}} earlier line trimmed · keeping the newest {{max}}", other: "{{count}} earlier lines trimmed · keeping the newest {{max}}" },
              { count: view.trimmed, max: maxLines },
            )}
          </p>
        )}
        {!follow && listed && (
          <Button className="logs-jump" size="sm" variant="primary" icon={ArrowDown} onPress={() => onFollow(true)}>
            {t("logViewer.jump", "Jump to Latest")}
          </Button>
        )}
      </div>
      {/* Only what changes because you did something is announced; line counts tick with every batch. */}
      <div className="logs-foot">
        <span className="num">
          {filtered
            ? t("logViewer.foot.matching", { one: "{{count}} of {{total}} lines", other: "{{count}} of {{total}} lines" }, { count: view.lines, total: view.total })
            : t("logViewer.foot.lines", { one: "{{count}} lines", other: "{{count}} lines" }, { count: view.total })}
          {applied.stats && (
            <span title={t("logViewer.foot.tookTitle", "How long the query took over the lines held when it ran")}> · {t("logViewer.foot.took", "queried in {{time}}", { time: formatMs(applied.stats.tookMs) })}</span>
          )}
          {view.trimmed > 0 && ` · ${t("logViewer.foot.trimmed", { one: "{{count}} earlier trimmed", other: "{{count}} earlier trimmed" }, { count: view.trimmed })}`}
          {view.skipped > 0 && ` · ${t("logViewer.foot.skipped", { one: "{{count}} skipped to keep up", other: "{{count}} skipped to keep up" }, { count: view.skipped })}`}
          {errorPosition >= 0 && " · "}
          <span role="status">
            {errorPosition >= 0 && t("logViewer.foot.error", "Error {{position}} of {{total}}", { position: errorPosition + 1, total: view.errors })}
            {/* F8 can move while focus stays in the toolbar; this says which error it landed on. */}
            {errorPosition >= 0 && currentEntry && <span className="visually-hidden">: {(currentEntry.line.message ?? currentEntry.line.text).slice(0, 200)}</span>}
          </span>
        </span>
        <span role="status">{statusText}</span>
      </div>
    </div>
  );
}
