import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronDown, CircleDashed, CircleX, Info, Minus, TriangleExclamationPoint, X, type LucideIcon } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Button as AriaButton, Label, ListBox, ListBoxItem, Popover, Select, SelectValue, type Key } from "react-aria-components";
import { formatCount } from "../../lib/format";
import { T, t, useT } from "../../lib/i18n";
import { formatLocale } from "../../lib/locale";
import { addTerm, fieldTerm, logQueryApi, timeRange, withTime, type Histogram, type LogSummary as Summary, type NumberSpread, type TopValues } from "../../lib/logquery";
import { IconButton } from "../ui";

/** How often the summary catches up with new lines while it's open. */
const REFRESH_MS = 2_000;

/** Each level the backend counts, in its order: its name in the legend, its count in a bar, its tone and its icon. */
const LEVELS: { label: () => string; count: (count: number) => string; tone: string; icon: LucideIcon }[] = [
  {
    label: () => t("logSummary.level.error.label", "Errors"),
    count: (count) => t("logSummary.level.error.count", { one: "{{count}} error", other: "{{count}} errors" }, { count }),
    tone: "danger",
    icon: CircleX,
  },
  {
    label: () => t("logSummary.level.warn.label", "Warnings"),
    count: (count) => t("logSummary.level.warn.count", { one: "{{count}} warning", other: "{{count}} warnings" }, { count }),
    tone: "warn",
    icon: TriangleExclamationPoint,
  },
  {
    label: () => t("logSummary.level.info.label", "Info"),
    count: (count) => t("logSummary.level.info.count", { one: "{{count}} info", other: "{{count}} info" }, { count }),
    tone: "info",
    icon: Info,
  },
  {
    label: () => t("logSummary.level.debug.label", "Debug"),
    count: (count) => t("logSummary.level.debug.count", { one: "{{count}} debug", other: "{{count}} debug" }, { count }),
    tone: "idle",
    icon: CircleDashed,
  },
  {
    label: () => t("logSummary.level.none.label", "No level"),
    count: (count) => t("logSummary.level.none.count", { one: "{{count}} without a level", other: "{{count}} without a level" }, { count }),
    tone: "none",
    icon: Minus,
  },
];

const clock = (step: number) =>
  new Intl.DateTimeFormat(formatLocale(), { hour: "2-digit", minute: "2-digit", ...(step < 60_000 ? { second: "2-digit" } : {}), hour12: false });

/** A bar's span, as a number of days, hours, minutes or seconds. */
function stepOf(step: number): { unit: "day" | "hour" | "minute" | "second"; count: number } {
  if (step % 86_400_000 === 0) return { unit: "day", count: step / 86_400_000 };
  if (step % 3_600_000 === 0) return { unit: "hour", count: step / 3_600_000 };
  if (step % 60_000 === 0) return { unit: "minute", count: step / 60_000 };
  return { unit: "second", count: step / 1_000 };
}

/** The bars' name: "Entries per minute", "Entries per 5 minutes". */
function entriesPer(step: number): string {
  const { unit, count } = stepOf(step);
  switch (unit) {
    case "day":
      return t("logSummary.histogram.label.day", { one: "Entries per day", other: "Entries per {{count}} days" }, { count });
    case "hour":
      return t("logSummary.histogram.label.hour", { one: "Entries per hour", other: "Entries per {{count}} hours" }, { count });
    case "minute":
      return t("logSummary.histogram.label.minute", { one: "Entries per minute", other: "Entries per {{count}} minutes" }, { count });
    case "second":
      return t("logSummary.histogram.label.second", { one: "Entries per second", other: "Entries per {{count}} seconds" }, { count });
  }
}

/** Under the bars: "per minute", "per 5 minutes". */
function perStep(step: number): string {
  const { unit, count } = stepOf(step);
  switch (unit) {
    case "day":
      return t("logSummary.histogram.axis.day", { one: "per day", other: "per {{count}} days" }, { count });
    case "hour":
      return t("logSummary.histogram.axis.hour", { one: "per hour", other: "per {{count}} hours" }, { count });
    case "minute":
      return t("logSummary.histogram.axis.minute", { one: "per minute", other: "per {{count}} minutes" }, { count });
    case "second":
      return t("logSummary.histogram.axis.second", { one: "per second", other: "per {{count}} seconds" }, { count });
  }
}

/** A number as a summary shows it: whole when it is, otherwise to three significant digits. */
export function shortNumber(n: number): string {
  if (Number.isInteger(n)) return formatCount(n);
  const abs = Math.abs(n);
  return abs >= 100 ? formatCount(Math.round(n)) : n.toPrecision(3).replace(/\.?0+$/, "");
}

/** A number as a query writes it, whatever the locale: `512.346`. */
const queryNumber = (n: number) => String(Number(n.toPrecision(6)));

/** Entries over time, one bar per step, stacked by level. ← and → move between bars with entries; Enter narrows to a bar's time. */
function Bars({ histogram, onRange }: { histogram: Histogram; onRange: (from: number, to: number) => void }) {
  const t = useT();
  const { counts, from, step } = histogram;
  const totals = counts.map((c) => c.reduce((a, b) => a + b, 0));
  const lastFull = totals.findLastIndex((sum) => sum > 0);
  const [focus, setFocus] = useState(lastFull);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const max = Math.max(1, ...totals);
  const format = clock(step);
  const at = totals[focus] > 0 ? focus : lastFull;
  const move = (e: KeyboardEvent, i: number) => {
    const full = totals.flatMap((sum, n) => (sum > 0 ? [n] : []));
    const here = full.indexOf(i);
    const next = e.key === "ArrowRight" ? full[here + 1] : e.key === "ArrowLeft" ? full[here - 1] : e.key === "Home" ? full[0] : e.key === "End" ? full.at(-1) : null;
    if (next === null) return;
    e.preventDefault();
    if (next === undefined) return;
    setFocus(next);
    refs.current[next]?.focus();
  };
  return (
    <div className="log-hist">
      <div className="log-hist-bars" role="group" aria-label={entriesPer(step)}>
        {counts.map((c, i) => {
          const total = totals[i];
          const start = from + i * step;
          const span = { from: format.format(start), to: format.format(start + step) };
          const words = c.flatMap((n, l) => (n ? [LEVELS[l].count(n)] : []));
          const label = total
            ? t("logSummary.histogram.bar.counts", "{{from}} to {{to}}: {{counts}}", { ...span, counts: words.join(", ") })
            : t("logSummary.histogram.bar.empty", "{{from}} to {{to}}: nothing", span);
          return (
            <button
              key={start}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              className="log-hist-bar"
              tabIndex={i === at ? 0 : -1}
              aria-label={label}
              title={label}
              disabled={total === 0}
              onKeyDown={(e) => move(e, i)}
              onFocus={() => setFocus(i)}
              onClick={() => onRange(start, start + step)}
            >
              <span className="log-hist-stack" style={{ height: `${(total / max) * 100}%` }}>
                {c.map((n, l) =>
                  n ? <span key={l} className="log-hist-part" data-tone={LEVELS[l].tone} style={{ flexGrow: n }} /> : null,
                )}
              </span>
            </button>
          );
        })}
      </div>
      <div className="log-hist-axis" aria-hidden="true">
        <span className="num">{format.format(from)}</span>
        <span>{perStep(step)}</span>
        <span className="num">{format.format(from + counts.length * step)}</span>
      </div>
    </div>
  );
}

function FieldPicker({ label, fields, value, onChange }: { label: string; fields: { name: string; count: number }[]; value: string | null; onChange: (field: string) => void }) {
  const t = useT();
  const items = useMemo(() => fields.map((f) => ({ id: f.name, ...f })), [fields]);
  return (
    <Select className="log-summary-picker" aria-label={label} selectedKey={value} onSelectionChange={(k: Key | null) => k != null && onChange(String(k))}>
      <Label className="visually-hidden">{label}</Label>
      <AriaButton className="btn btn-sm btn-quiet log-summary-picker-button">
        <SelectValue className="truncate mono" translate="no">
          {({ selectedText, isPlaceholder }) => (isPlaceholder ? t("logSummary.field.placeholder", "Choose a field") : selectedText)}
        </SelectValue>
        <ChevronDown size={14} aria-hidden="true" />
      </AriaButton>
      <Popover className="popover" placement="bottom start">
        <ListBox className="menu" items={items}>
          {(f) => (
            <ListBoxItem id={f.id} className="menu-item" textValue={f.name}>
              <span className="menu-item-label mono truncate" translate="no">
                {f.name}
              </span>
              <span className="menu-item-hint num">{formatCount(f.count)}</span>
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}

function TopList({ top, onAdd }: { top: TopValues; onAdd: (value: string) => void }) {
  const t = useT();
  const most = Math.max(1, ...top.values.map((v) => v.count));
  return (
    <>
      <ul className="log-top-list">
        {top.values.map((v) => (
          <li key={v.value}>
            <button
              type="button"
              className="log-top-row"
              title={t("logSummary.top.value.title", "Show only entries where {{field}} is {{value}}", { field: top.field, value: v.value })}
              onClick={() => onAdd(v.value)}
            >
              <span className="log-top-value mono truncate" translate="no">
                {v.value === "" ? <em className="subtle">{t("logSummary.top.value.empty", "empty")}</em> : v.value}
              </span>
              <span className="log-top-count num">{formatCount(v.count)}</span>
              <span className="log-top-meter" aria-hidden="true">
                <span style={{ width: `${(v.count / most) * 100}%` }} />
              </span>
            </button>
          </li>
        ))}
      </ul>
      <p className="log-summary-note">
        {top.capped
          ? t("logSummary.top.capped", "More than {{count}} values", { count: top.distinct })
          : t("logSummary.top.distinct", { one: "{{count}} value", other: "{{count}} different values" }, { count: top.distinct })}
        {top.other > 0 && ` · ${t("logSummary.top.others", { one: "{{count}} more entry with others", other: "{{count}} more entries with others" }, { count: top.other })}`}
        {top.missing > 0 && ` · ${t("logSummary.top.missing", "{{count}} without it", { count: top.missing })}`}
      </p>
    </>
  );
}

const MARKS: (keyof Pick<NumberSpread, "p50" | "p90" | "p95" | "p99">)[] = ["p50", "p90", "p95", "p99"];

function Spread({ numbers, onAdd }: { numbers: NumberSpread; onAdd: (op: string, value: number) => void }) {
  const t = useT();
  const most = Math.max(1, ...numbers.spread);
  return (
    <>
      <div className="log-spread" aria-hidden="true">
        {numbers.spread.map((n, i) => (
          <span key={i} style={{ height: `${(n / most) * 100}%` }} />
        ))}
      </div>
      <div className="log-spread-axis num" aria-hidden="true">
        <span>{shortNumber(numbers.min)}</span>
        <span>{shortNumber(numbers.max)}</span>
      </div>
      <dl className="log-percentiles">
        {MARKS.map((m) => (
          <div key={m}>
            <dt>{m}</dt>
            <dd>
              <button
                type="button"
                className="log-percentile num"
                aria-label={t("logSummary.spread.mark.label", "{{mark}}: {{value}}. Show entries at or above it", { mark: m, value: shortNumber(numbers[m]) })}
                title={t("logSummary.spread.mark.title", "Show entries where {{field}} is at least {{value}}", { field: numbers.field, value: shortNumber(numbers[m]) })}
                onClick={() => onAdd(">=", numbers[m])}
              >
                {shortNumber(numbers[m])}
              </button>
            </dd>
          </div>
        ))}
      </dl>
      <p className="log-summary-note">
        {t("logSummary.spread.note", { one: "{{count}} value · mean {{mean}}", other: "{{count}} values · mean {{mean}}" }, { count: numbers.count, mean: shortNumber(numbers.mean) })}
      </p>
    </>
  );
}

/**
 * The Summary panel of a Logs tab: what the query matches, counted by level over time, the most
 * common values of a field and the spread of a numeric one. Choosing a bar, a value or a
 * percentile narrows the query. It reads the backend's view, and catches up with new lines at most
 * every two seconds while it's open.
 */
export default function LogSummary({
  view,
  query,
  draft,
  version,
  onQuery,
  onClose,
}: {
  view: string;
  /** The query the view runs: the last one that read. */
  query: string;
  /** What the field holds now, which bars, values and percentiles add to. */
  draft: string;
  /** Changes when the view's lines do. */
  version: string | number;
  onQuery: (next: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [top, setTop] = useState<string | null>(null);
  const [numeric, setNumeric] = useState<string | null>(null);
  const [stamp, setStamp] = useState(version);
  const last = useRef(0);

  useEffect(() => {
    if (version === stamp) return;
    const wait = Math.max(0, last.current + REFRESH_MS - Date.now());
    const timer = window.setTimeout(() => {
      if (document.visibilityState === "hidden") return;
      last.current = Date.now();
      setStamp(version);
    }, wait);
    return () => window.clearTimeout(timer);
  }, [version, stamp]);

  const summary = useQuery({
    queryKey: ["log-summary", view, query, top, numeric, stamp],
    queryFn: () => logQueryApi.summary(view, query, top, numeric),
    placeholderData: keepPreviousData,
    staleTime: Infinity,
    gcTime: 10_000,
  });
  const data: Summary | undefined = summary.data;
  const numericFields = useMemo(() => (data?.fields ?? []).filter((f) => f.numeric), [data?.fields]);
  const now = Date.now();
  const narrow = (from: number, to: number) => onQuery(withTime(draft, timeRange(from, to, now)));
  const uid = useId();
  const title = t("logSummary.label", "Summary");
  const reason = (summary.error as { message?: string } | null)?.message;

  return (
    <section className="log-summary" aria-label={title}>
      <header className="log-summary-head">
        <p className="log-summary-title">
          {!data
            ? title
            : query.trim()
              ? t("logSummary.matches", { one: "{{entries}} of {{count}} entry matches", other: "{{entries}} of {{count}} entries match" }, { count: data.total, entries: data.entries })
              : t("logSummary.total", { one: "{{count}} entry", other: "{{count}} entries" }, { count: data.total })}
        </p>
        {data && data.entries > 0 && (
          <span className="log-summary-legend" aria-hidden="true">
            {LEVELS.slice(0, 4).map((l) => (
              <span key={l.tone} className="lamp" data-tone={l.tone}>
                <l.icon className="lamp-icon" size={12} strokeWidth={2.25} />
                {l.label()}
              </span>
            ))}
          </span>
        )}
        <IconButton size="sm" icon={X} label={t("logSummary.close", "Close Summary")} onPress={onClose} />
      </header>
      {summary.isError ? (
        <p className="log-summary-empty">
          {reason != null
            ? t("logSummary.unavailable.reason", "The summary isn't available: {{reason}}", { reason })
            : t("logSummary.unavailable.gone", "The summary isn't available: the view went away.")}
        </p>
      ) : !data ? (
        <p className="log-summary-empty">{t("logSummary.loading", "Adding up…")}</p>
      ) : data.entries === 0 ? (
        <p className="log-summary-empty">{data.total ? t("logSummary.empty.noMatch", "Nothing matches the query yet.") : t("logSummary.empty.noLines", "No lines yet.")}</p>
      ) : (
        <div className="log-summary-grid">
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-time`}>
            <div className="log-summary-label" id={`${uid}-time`}>
              {t("logSummary.time.label", "Over time")}
            </div>
            {data.histogram ? (
              <Bars histogram={data.histogram} onRange={narrow} />
            ) : (
              <p className="log-summary-note">{t("logSummary.time.none", "These lines have no timestamps to place them in time.")}</p>
            )}
            {data.histogram && data.histogram.untimed > 0 && (
              <p className="log-summary-note">{t("logSummary.time.untimed", { one: "{{count}} entry has no time", other: "{{count}} entries have no time" }, { count: data.histogram.untimed })}</p>
            )}
          </div>
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-top`}>
            <div className="log-summary-label">
              <span id={`${uid}-top`}>
                {data.top ? (
                  <T
                    id="logSummary.top.labelOf"
                    message="Top values {{#of}}of {{field}}{{/of}}"
                    values={{ of: (text) => <span className={data.fields.length > 1 ? "visually-hidden" : undefined}>{text}</span>, field: data.top.field }}
                  />
                ) : (
                  t("logSummary.top.label", "Top values")
                )}
              </span>
              {data.top && data.fields.length > 1 && <FieldPicker label={t("logSummary.top.picker", "Field to count")} fields={data.fields} value={data.top.field} onChange={setTop} />}
            </div>
            {data.top && data.top.values.length > 0 ? (
              <TopList top={data.top} onAdd={(value) => onQuery(addTerm(draft, fieldTerm(data.top!.field, value)))} />
            ) : (
              <p className="log-summary-note">{t("logSummary.top.none", "No fields yet. JSON, logfmt and other structured lines have them.")}</p>
            )}
          </div>
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-spread`}>
            <div className="log-summary-label">
              <span id={`${uid}-spread`}>
                {data.numbers ? (
                  <T
                    id="logSummary.spread.labelOf"
                    message="Spread {{#of}}of {{field}}{{/of}}"
                    values={{ of: (text) => <span className={numericFields.length > 1 ? "visually-hidden" : undefined}>{text}</span>, field: data.numbers.field }}
                  />
                ) : (
                  t("logSummary.spread.label", "Spread")
                )}
              </span>
              {data.numbers && numericFields.length > 1 && <FieldPicker label={t("logSummary.spread.picker", "Numeric field")} fields={numericFields} value={data.numbers.field} onChange={setNumeric} />}
            </div>
            {data.numbers ? (
              <Spread numbers={data.numbers} onAdd={(op, value) => onQuery(addTerm(draft, fieldTerm(data.numbers!.field, queryNumber(value), op)))} />
            ) : (
              <p className="log-summary-note">{t("logSummary.spread.none", "No numeric field, such as a duration, in what matches.")}</p>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
