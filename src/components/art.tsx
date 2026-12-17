/** Hairline elevation of an intermodal container: corrugated side, door end with locking bars. */
export function ContainerArt({ stacked = false }: { stacked?: boolean }) {
  const ribs = Array.from({ length: 11 }, (_, i) => 10 + i * 6);
  const box = (y: number, opacity = 1) => (
    <g transform={`translate(0 ${y})`} opacity={opacity}>
      <rect x="4.5" y="0.5" width="87" height="31" rx="1.5" />
      {ribs.map((x) => (
        <line key={x} x1={x} y1="4" x2={x} y2="28" />
      ))}
      <line x1="76.5" y1="0.5" x2="76.5" y2="31.5" />
      <line x1="81" y1="5" x2="81" y2="27" />
      <line x1="86" y1="5" x2="86" y2="27" />
      <rect x="2" y="27.5" width="4" height="4" rx="0.5" />
      <rect x="90" y="27.5" width="4" height="4" rx="0.5" />
    </g>
  );
  return (
    <svg width="96" height={stacked ? 72 : 36} viewBox={`0 0 96 ${stacked ? 72 : 36}`} fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
      {stacked && box(0, 0.45)}
      {box(stacked ? 36 : 2)}
    </svg>
  );
}

/** The Berth mark: a container docked in its slip. Same artwork as public/logo.svg and the app icons. */
export function BrandMark({ size = 20 }: { size?: number }) {
  return (
    <svg className="brand-mark" width={size} height={size} viewBox="0 0 64 64" aria-hidden="true">
      <rect width="64" height="64" rx="15" fill="#C2410C" />
      <rect x="16" y="17" width="32" height="19" rx="2.5" fill="#FFFFFF" />
      <path d="M24 21.5v10M32 21.5v10M40 21.5v10" stroke="#C2410C" strokeWidth="3" strokeLinecap="round" />
      <path
        d="M9.5 26v14a4 4 0 0 0 4 4h37a4 4 0 0 0 4-4V26"
        fill="none"
        stroke="#FFFFFF"
        strokeWidth="4.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
