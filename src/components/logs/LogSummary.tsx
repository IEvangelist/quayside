import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronDown, CircleDashed, CircleX, Info, Minus, TriangleExclamationPoint, X, type LucideIcon } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Button as AriaButton, Label, ListBox, ListBoxItem, Popover, Select, SelectValue, type Key } from "react-aria-components";
import { formatCount } from "../../lib/format";
import { addTerm, fieldTerm, logQueryApi, timeRange, withTime, type Histogram, type LogSummary as Summary, type NumberSpread, type TopValues } from "../../lib/logquery";
import { IconButton } from "../ui";

/** How often the summary catches up with new lines while it's open. */
const REFRESH_MS = 2_000;

const LEVELS: { label: string; one: string; many: string; tone: string; icon: LucideIcon }[] = [
  { label: "Errors", one: "error", many: "errors", tone: "danger", icon: CircleX },
  { label: "Warnings", one: "warning", many: "warnings", tone: "warn", icon: TriangleExclamationPoint },
  { label: "Info", one: "info", many: "info", tone: "info", icon: Info },
  { label: "Debug", one: "debug", many: "debug", tone: "idle", icon: CircleDashed },
  { label: "No level", one: "without a level", many: "without a level", tone: "none", icon: Minus },
];

const clock = (step: number) =>
  new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", ...(step < 60_000 ? { second: "2-digit" } : {}), hour12: false });

function stepWords(step: number): string {
  if (step % 86_400_000 === 0) return step === 86_400_000 ? "day" : `${step / 86_400_000} days`;
  if (step % 3_600_000 === 0) return step === 3_600_000 ? "hour" : `${step / 3_600_000} hours`;
  if (step % 60_000 === 0) return step === 60_000 ? "minute" : `${step / 60_000} minutes`;
  return step === 1_000 ? "second" : `${step / 1_000} seconds`;
}

const plural = (n: number, one: string, many: string) => `${formatCount(n)} ${n === 1 ? one : many}`;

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
  const { counts, from, step } = histogram;
  const totals = counts.map((c) => c.reduce((a, b) => a + b, 0));
  const lastFull = totals.findLastIndex((t) => t > 0);
  const [focus, setFocus] = useState(lastFull);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const max = Math.max(1, ...totals);
  const format = clock(step);
  const at = totals[focus] > 0 ? focus : lastFull;
  const move = (e: KeyboardEvent, i: number) => {
    const full = totals.flatMap((t, n) => (t > 0 ? [n] : []));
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
      <div className="log-hist-bars" role="group" aria-label={`Entries per ${stepWords(step)}`}>
        {counts.map((c, i) => {
          const total = totals[i];
          const start = from + i * step;
          const words = c.flatMap((n, l) => (n ? [`${formatCount(n)} ${n === 1 ? LEVELS[l].one : LEVELS[l].many}`] : []));
          const label = `${format.format(start)} to ${format.format(start + step)}: ${total ? words.join(", ") : "nothing"}`;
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
        <span>per {stepWords(step)}</span>
        <span className="num">{format.format(from + counts.length * step)}</span>
      </div>
    </div>
  );
}

function FieldPicker({ label, fields, value, onChange }: { label: string; fields: { name: string; count: number }[]; value: string | null; onChange: (field: string) => void }) {
  const items = useMemo(() => fields.map((f) => ({ id: f.name, ...f })), [fields]);
  return (
    <Select className="log-summary-picker" aria-label={label} selectedKey={value} onSelectionChange={(k: Key | null) => k != null && onChange(String(k))}>
      <Label className="visually-hidden">{label}</Label>
      <AriaButton className="btn btn-sm btn-quiet log-summary-picker-button">
        <SelectValue className="truncate mono" translate="no">
          {({ selectedText, isPlaceholder }) => (isPlaceholder ? "Choose a field" : selectedText)}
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
  const most = Math.max(1, ...top.values.map((v) => v.count));
  return (
    <>
      <ul className="log-top-list">
        {top.values.map((v) => (
          <li key={v.value}>
            <button type="button" className="log-top-row" title={`Show only entries where ${top.field} is ${v.value}`} onClick={() => onAdd(v.value)}>
              <span className="log-top-value mono truncate" translate="no">
                {v.value === "" ? <em className="subtle">empty</em> : v.value}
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
        {top.capped ? `More than ${formatCount(top.distinct)} values` : plural(top.distinct, "value", "different values")}
        {top.other > 0 && ` · ${formatCount(top.other)} more ${top.other === 1 ? "entry" : "entries"} with others`}
        {top.missing > 0 && ` · ${formatCount(top.missing)} without it`}
      </p>
    </>
  );
}

const MARKS: (keyof Pick<NumberSpread, "p50" | "p90" | "p95" | "p99">)[] = ["p50", "p90", "p95", "p99"];

function Spread({ numbers, onAdd }: { numbers: NumberSpread; onAdd: (op: string, value: number) => void }) {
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
                aria-label={`${m}: ${shortNumber(numbers[m])}. Show entries at or above it`}
                title={`Show entries where ${numbers.field} is at least ${shortNumber(numbers[m])}`}
                onClick={() => onAdd(">=", numbers[m])}
              >
                {shortNumber(numbers[m])}
              </button>
            </dd>
          </div>
        ))}
      </dl>
      <p className="log-summary-note">
        {plural(numbers.count, "value", "values")} · mean {shortNumber(numbers.mean)}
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

  return (
    <section className="log-summary" aria-label="Summary">
      <header className="log-summary-head">
        <p className="log-summary-title">
          {!data
            ? "Summary"
            : query.trim()
              ? `${formatCount(data.entries)} of ${formatCount(data.total)} ${data.total === 1 ? "entry matches" : "entries match"}`
              : plural(data.total, "entry", "entries")}
        </p>
        {data && data.entries > 0 && (
          <span className="log-summary-legend" aria-hidden="true">
            {LEVELS.slice(0, 4).map((l) => (
              <span key={l.label} className="lamp" data-tone={l.tone}>
                <l.icon className="lamp-icon" size={12} strokeWidth={2.25} />
                {l.label}
              </span>
            ))}
          </span>
        )}
        <IconButton size="sm" icon={X} label="Close Summary" onPress={onClose} />
      </header>
      {summary.isError ? (
        <p className="log-summary-empty">The summary isn't available: {(summary.error as { message?: string }).message ?? "the view went away."}</p>
      ) : !data ? (
        <p className="log-summary-empty">Adding up…</p>
      ) : data.entries === 0 ? (
        <p className="log-summary-empty">{data.total ? "Nothing matches the query yet." : "No lines yet."}</p>
      ) : (
        <div className="log-summary-grid">
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-time`}>
            <div className="log-summary-label" id={`${uid}-time`}>
              Over time
            </div>
            {data.histogram ? (
              <Bars histogram={data.histogram} onRange={narrow} />
            ) : (
              <p className="log-summary-note">These lines have no timestamps to place them in time.</p>
            )}
            {data.histogram && data.histogram.untimed > 0 && <p className="log-summary-note">{plural(data.histogram.untimed, "entry has", "entries have")} no time</p>}
          </div>
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-top`}>
            <div className="log-summary-label">
              <span id={`${uid}-top`}>
                Top values
                {data.top && (
                  <>
                    {" "}
                    <span className={data.fields.length > 1 ? "visually-hidden" : undefined}>of {data.top.field}</span>
                  </>
                )}
              </span>
              {data.top && data.fields.length > 1 && <FieldPicker label="Field to count" fields={data.fields} value={data.top.field} onChange={setTop} />}
            </div>
            {data.top && data.top.values.length > 0 ? (
              <TopList top={data.top} onAdd={(value) => onQuery(addTerm(draft, fieldTerm(data.top!.field, value)))} />
            ) : (
              <p className="log-summary-note">No fields yet. JSON, logfmt and other structured lines have them.</p>
            )}
          </div>
          <div className="log-summary-pane" role="group" aria-labelledby={`${uid}-spread`}>
            <div className="log-summary-label">
              <span id={`${uid}-spread`}>
                Spread
                {data.numbers && (
                  <>
                    {" "}
                    <span className={numericFields.length > 1 ? "visually-hidden" : undefined}>of {data.numbers.field}</span>
                  </>
                )}
              </span>
              {data.numbers && numericFields.length > 1 && <FieldPicker label="Numeric field" fields={numericFields} value={data.numbers.field} onChange={setNumeric} />}
            </div>
            {data.numbers ? (
              <Spread numbers={data.numbers} onAdd={(op, value) => onQuery(addTerm(draft, fieldTerm(data.numbers!.field, queryNumber(value), op)))} />
            ) : (
              <p className="log-summary-note">No numeric field, such as a duration, in what matches.</p>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
