import { share } from "../lib/kubeMetrics";
import { Sparkline } from "./Sparkline";

/** A reading with its share of what's there, when that's known, and the line of recent readings. */
export function Usage({ value, of, series, label, format }: { value: number; of?: number | null; series: number[]; label: string; format: (v: number) => string }) {
  const pct = share(value, of);
  return (
    <span className="usage">
      <span className="usage-value num">{format(value)}</span>
      {pct && <span className="usage-share subtle num">{pct}</span>}
      <Sparkline values={series} label={label} format={format} />
    </span>
  );
}
