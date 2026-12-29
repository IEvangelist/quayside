import { Copy } from "lucide-react";
import { useMemo, type ReactNode } from "react";
import { useActivity } from "../lib/activity";
import { useT } from "../lib/i18n";
import { Button } from "./ui";

const token = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false)\b|\b(null)\b|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g;

/** Past this, JSON shows as plain text: highlighting megabytes of it would freeze the page. */
const HIGHLIGHT_LIMIT = 256 << 10;

/**
 * Renders a string value as something richer, such as a link, or returns null to leave it as text.
 * `key` is the object key the value sits under (the array's key, for strings in an array).
 */
export type JsonLinker = (value: string, key: string | null) => ReactNode | null;

function unquote(str: string) {
  try {
    return JSON.parse(str) as string;
  } catch {
    return str.slice(1, -1);
  }
}

function highlight(json: string, link?: JsonLinker) {
  const out: React.ReactNode[] = [];
  let last = 0;
  let key: string | null = null;
  for (const m of json.matchAll(token)) {
    const i = m.index ?? 0;
    if (i > last) out.push(json.slice(last, i));
    const [whole, str, colon, bool, nil, num] = m;
    const linked = str && !colon && link ? link(unquote(str), key) : null;
    if (str && colon) key = unquote(str);
    const cls = str ? (colon ? "json-key" : "json-string") : bool ? "json-boolean" : nil ? "json-null" : num ? "json-number" : "";
    out.push(
      <span key={i} className={cls}>
        {/* i18n-ignore: the quote marks around a linked string */}
        {linked ? <>&quot;{linked}&quot;</> : (str ?? whole)}
      </span>,
    );
    if (colon) out.push(colon);
    last = i + whole.length;
  }
  out.push(json.slice(last));
  return out;
}

/** Indented JSON, or the text as it came when it isn't JSON. */
function pretty(text: string) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

export function JsonView({ value, text: raw, label, link, copied }: { value?: unknown; text?: string; label: string; link?: JsonLinker; copied?: string }) {
  const t = useT();
  const { notify } = useActivity();
  const text = useMemo(() => (raw !== undefined ? pretty(raw) : JSON.stringify(value, null, 2)), [raw, value]);
  const nodes = useMemo(() => (text.length <= HIGHLIGHT_LIMIT ? highlight(text, link) : text), [text, link]);
  const copiedTitle = copied ?? t("inspectPanel.json.copied", "Copied details as JSON");
  return (
    <div style={{ display: "grid", gap: "var(--s2)", flex: 1, minHeight: 0, gridTemplateRows: "auto 1fr" }}>
      <div className="toolbar">
        <span className="toolbar-spacer" />
        <Button
          size="sm"
          variant="quiet"
          icon={Copy}
          onPress={async () => {
            await navigator.clipboard.writeText(text);
            notify({ tone: "ok", title: copiedTitle }, "info");
          }}
        >
          {t("inspectPanel.json.copy", "Copy JSON")}
        </Button>
      </div>
      <pre className="json" tabIndex={0} aria-label={label} translate="no">
        {nodes}
      </pre>
    </div>
  );
}

export function Chart({
  label,
  value,
  samples,
  max,
  ceiling,
  note,
  formatScale,
}: {
  label: string;
  value: string;
  samples: number[];
  max?: number;
  /** The most a value can be, such as 100 for a percentage of a GPU: the scale never goes above it. */
  ceiling?: number;
  note?: string;
  formatScale: (value: number) => string;
}) {
  const t = useT();
  const width = 100;
  const height = 40;
  // Headroom above the observed peak keeps small, steady values from reading as "full".
  const peak = Math.max(...samples, 0);
  const top = Math.min(ceiling ?? Infinity, Math.max(max ?? 0, peak * 1.25, 1e-9));
  const step = samples.length > 1 ? width / (samples.length - 1) : width;
  const points = samples.map((v, i) => `${(i * step).toFixed(2)},${(height - (v / top) * height).toFixed(2)}`);
  return (
    <figure className="chart" style={{ margin: 0 }}>
      <div className="chart-head">
        <figcaption className="chart-label">{label}</figcaption>
        <span className="chart-value">{value}</span>
      </div>
      <div className="chart-plot">
        {samples.length > 1 ? (
          <span className="chart-scale num" aria-hidden="true">
            {formatScale(top)}
          </span>
        ) : (
          <span className="chart-scale" aria-hidden="true">
            {t("inspectPanel.chart.collecting", "Collecting samples…")}
          </span>
        )}
        <svg viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden="true">
          <line className="chart-grid" x1="0" y1="0.5" x2={width} y2="0.5" />
          <line className="chart-grid" x1="0" y1={height - 0.5} x2={width} y2={height - 0.5} />
          {samples.length > 1 && (
            <>
              <polygon className="chart-area" points={`0,${height} ${points.join(" ")} ${width},${height}`} />
              <polyline className="chart-line" points={points.join(" ")} />
            </>
          )}
        </svg>
      </div>
      {note && <span className="chart-note">{note}</span>}
    </figure>
  );
}
