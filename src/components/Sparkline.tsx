/**
 * A small line of recent readings, for a value that moves: a node's or pod's CPU or memory. It
 * says in words what it draws (first, now and highest), so a screen reader hears the trend too.
 */
export function Sparkline({ values, label, format }: { values: number[]; label: string; format: (v: number) => string }) {
  if (values.length < 2) return <span className="sparkline sparkline-empty" aria-hidden="true" />;
  const max = Math.max(...values);
  const min = Math.min(...values);
  // A flat line sits in the middle rather than pinned to the floor or ceiling.
  const span = max - min || 1;
  const x = (i: number) => (i / (values.length - 1)) * 100;
  const y = (v: number) => (max === min ? 10 : 18 - ((v - min) / span) * 16);
  const points = values.map((v, i) => `${x(i).toFixed(2)},${y(v).toFixed(2)}`).join(" ");
  const last = values[values.length - 1];
  const summary = `${label}: ${format(values[0])} at first, ${format(last)} now, highest ${format(max)}`;
  return (
    <svg className="sparkline" viewBox="0 0 100 20" preserveAspectRatio="none" role="img" aria-label={summary}>
      <title>{summary}</title>
      <polyline points={points} vectorEffect="non-scaling-stroke" />
      <circle cx={x(values.length - 1)} cy={y(last)} r="1.6" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
