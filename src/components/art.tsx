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

/**
 * Monoline engine glyphs drawn on Lucide's 24px grid so they sit beside the nav icons. They
 * describe each engine's shape without borrowing anyone's logo.
 */
export function EngineGlyph({ kind, size = 16 }: { kind: "wslc" | "docker" | "podman"; size?: number }) {
  const common = { width: size, height: size, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 2, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, "aria-hidden": true };
  switch (kind) {
    case "wslc":
      // A container inside a window frame.
      return (
        <svg {...common}>
          <rect x="3" y="3" width="18" height="18" rx="2" />
          <path d="M3 8h18" />
          <rect x="7" y="11.5" width="10" height="6" rx="0.5" />
          <path d="M10.5 11.5v6M13.5 11.5v6" />
        </svg>
      );
    case "docker":
      // A whale carrying containers.
      return (
        <svg {...common}>
          <path d="M2 13h17.5c1.4 0 2.3-.7 2.8-1.8-1-.3-1.7-1.1-1.7-2.2-1.2.5-1.9 1.5-2.1 2.8" />
          <path d="M2 13c.4 4.6 3.8 7.5 9.3 7.5 4.8 0 8.1-2.5 9.4-7" />
          <path d="M4.5 13V9H8v4M8 13V9h3.5v4M11.5 13V9H15v4M8 9V5h3.5v4" />
        </svg>
      );
    case "podman":
      // A pod: containers held together in a rounded shell.
      return (
        <svg {...common}>
          <rect x="2.5" y="5" width="19" height="14" rx="7" />
          <rect x="6.5" y="9" width="4" height="6" rx="0.5" />
          <rect x="13.5" y="9" width="4" height="6" rx="0.5" />
        </svg>
      );
  }
}
