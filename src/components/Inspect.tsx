import { Copy } from "lucide-react";
import { useMemo } from "react";
import { useActivity } from "../lib/activity";
import { Button } from "./ui";

const token = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false)\b|\b(null)\b|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g;

function highlight(json: string) {
  const out: React.ReactNode[] = [];
  let last = 0;
  for (const m of json.matchAll(token)) {
    const i = m.index ?? 0;
    if (i > last) out.push(json.slice(last, i));
    const [whole, str, colon, bool, nil, num] = m;
    const cls = str ? (colon ? "json-key" : "json-string") : bool ? "json-boolean" : nil ? "json-null" : num ? "json-number" : "";
    out.push(
      <span key={i} className={cls}>
        {str ?? whole}
      </span>,
    );
    if (colon) out.push(colon);
    last = i + whole.length;
  }
  out.push(json.slice(last));
  return out;
}

export function JsonView({ value, label }: { value: unknown; label: string }) {
  const { notify } = useActivity();
  const text = useMemo(() => JSON.stringify(value, null, 2), [value]);
  const nodes = useMemo(() => highlight(text), [text]);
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
            notify({ tone: "ok", title: "Copied details as JSON" }, "info");
          }}
        >
          Copy JSON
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
  note,
  formatScale,
}: {
  label: string;
  value: string;
  samples: number[];
  max?: number;
  note?: string;
  formatScale: (value: number) => string;
}) {
  const width = 100;
  const height = 40;
  // Headroom above the observed peak keeps small, steady values from reading as "full".
  const peak = Math.max(...samples, 0);
  const top = Math.max(max ?? 0, peak * 1.25, 1e-9);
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
            Collecting samples…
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
