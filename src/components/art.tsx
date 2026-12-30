import { lazy, Suspense, useId } from "react";

// Podman's mark is 12 KB of path data, so it loads beside the startup bundle rather than in it.
// The import starts with this module, so it's usually there by the first paint; until then the tile shows empty.
const podmanMark = import("./PodmanMark");
const LazyPodmanMark = lazy(() => podmanMark);

/** Hairline elevation of an intermodal container: corrugated side, door end with locking bars. */
export function ContainerArt() {
  const ribs = Array.from({ length: 11 }, (_, i) => 10 + i * 6);
  return (
    <svg width="96" height="36" viewBox="0 0 96 36" fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
      <g transform="translate(0 2)">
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
    </svg>
  );
}

/** The Quayside mark: a container docked in its slip. Same artwork as public/logo.svg and the app icons. */
export function BrandMark({ size = 20 }: { size?: number }) {
  // Unique per instance, so two marks on one page never share a gradient or mask.
  const id = useId().replace(/:/g, "");
  return (
    <svg className="brand-mark" width={size} height={size} viewBox="0 0 64 64" aria-hidden="true">
      <defs>
        <linearGradient id={`${id}-tile`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" style={{ stopColor: "var(--brand-tile-top)" }} />
          <stop offset="1" style={{ stopColor: "var(--brand-tile-bottom)" }} />
        </linearGradient>
        <mask id={`${id}-cut`} maskUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
          <rect width="64" height="64" style={{ fill: "var(--tint)" }} />
          <rect x="28.25" y="32" width="31.5" height="22.5" rx="4.5" style={{ fill: "var(--shade)" }} />
        </mask>
      </defs>
      <rect width="64" height="64" rx="15" fill={`url(#${id}-tile)`} />
      <rect x="0.5" y="0.5" width="63" height="63" rx="14.5" fill="none" strokeOpacity="0.1" style={{ stroke: "var(--brand-ring)" }} />
      <circle cx="27.5" cy="27.5" r="13.5" fill="none" strokeWidth="7.5" mask={`url(#${id}-cut)`} style={{ stroke: "var(--brand-ring)" }} />
      <rect x="31.25" y="35" width="25.5" height="16.5" rx="2" style={{ fill: "var(--brand-container)" }} />
      <path d="M37 39v8.5M41.5 39v8.5M46 39v8.5M50.5 39v8.5" strokeWidth="1.8" strokeLinecap="round" style={{ stroke: "var(--brand-ribs)" }} />
    </svg>
  );
}
/**
 * Monoline engine glyphs drawn on Lucide's 24px grid so they sit beside the nav icons. They
 * describe each engine's shape without borrowing anyone's logo.
 */
/** GitHub's mark. Lucide no longer ships brand icons, so it's drawn here. */
export function GitHubMark({ size = 16, ...props }: React.SVGProps<SVGSVGElement> & { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" {...props}>
      <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
    </svg>
  );
}

/**
 * Aspire's line developer icon (microsoft/aspire-brand, logo/developer-tools/aspire-line.svg) in one
 * ink, as its developer-icon permission allows; the docs site's StackMap draws the same artwork.
 */
export function AspireMark({ size = 16 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 128 128" fill="currentColor" aria-hidden="true">
      <path d="M63.953 6.617l.001.005c4.77.302 6.756 2.923 9.059 5.24 17.528 30.207 34.935 60.486 52.417 90.721 5.43 8.541 2.032 18.096-8.086 18.707-24.748.116-49.498.098-74.247.08h-.17c-10.542-.007-21.085-.015-31.627-.012-10.085-.106-14.109-9.2-9.236-18.016 16.798-29.22 33.717-58.369 50.537-87.574 2.595-5.65 6.074-8.385 11.352-9.151zM51.21 41.965q2.096 1.152 3.37 3.31l11.933 20.664 3.262 5.668H97.58L84.201 48.466l-.158-.237-.078-.17-17.167-29.74q-.947-1.64-2.842-1.64-1.894 0-2.841 1.639L48.116 40.824q1.59.263 3.093 1.141zm15.15 35.552l-.002-.004H37.58l11.41 18.633 5.35 8.714q.257.323.412.684 1.07 1.977 1.07 4.314 0 1.818-.36 3.276h25.812q3.273-.001 3.273-3.276 0-.825-.454-1.673L66.797 78.237l-.422-.72zm24.096 32.34q0 1.82-.36 3.277h25.768q3.242 0 3.276-3.208v-.069q0-.901-.435-1.639l-17.708-30.701H73.203l16.045 27.78.018.033q1.19 2.183 1.19 4.528zm-40.541 0q0-.821-.35-1.485l-5.61-9.14-12.333-20.138q-.951-1.55-2.726-1.58l-.053-.001h-.019q-1.88 0-2.851 1.656L9.19 108.246q-.42.71-.42 1.612 0 3.276 3.276 3.276h34.595q3.274-.001 3.274-3.276zm13.004-38.25h.04l-1.562-2.712-11.916-20.636q-.442-.748-1.133-1.123l-.05-.026-.047-.029q-1.138-.673-2.437-.323-.983.265-1.62.992v.006l-.61.915-13.256 22.936z" />
    </svg>
  );
}

/**
 * Each engine's official mark, so people recognize it at a glance. Docker's is its 2025 symbol in
 * an approved colorway (Ether on light surfaces, Zero on dark); Podman's is devicon's mark (MIT),
 * with a dark-surface palette in the --podman-* tokens; WSL's is the icon from microsoft/WSL (MIT);
 * Apple's `container` uses its Containerization mark from apple/container (Apache-2.0). Marks are
 * never distorted; see public/brands/NOTICE.md. Windows containers have no mark of their own, so
 * theirs is Quayside's: a container whose door end is a four-pane window.
 */
export function EngineGlyph({ kind, size = 16 }: { kind: "wslc" | "docker" | "podman" | "apple" | "windows"; size?: number }) {
  const box = { width: size, height: size };
  switch (kind) {
    case "windows":
      return (
        <span className="engine-logo" data-engine="windows" style={box} aria-hidden="true">
          <svg viewBox="0 0 64 64" width="100%" xmlns="http://www.w3.org/2000/svg">
            <rect className="windows-tile" width="64" height="64" rx="14" fill="var(--windows-tile)" />
            <g fill="none" stroke="var(--windows-ink)" strokeWidth="3" strokeLinejoin="round">
              <rect x="9" y="18" width="46" height="28" rx="2.5" />
              <path d="M16 23v18M22 23v18M28 23v18" strokeLinecap="round" />
            </g>
            <g fill="var(--windows-ink)">
              <rect x="34" y="23" width="7.5" height="7.5" rx="1" />
              <rect x="43.5" y="23" width="7.5" height="7.5" rx="1" />
              <rect x="34" y="33.5" width="7.5" height="7.5" rx="1" />
              <rect x="43.5" y="33.5" width="7.5" height="7.5" rx="1" />
            </g>
          </svg>
        </span>
      );
    case "apple":
      return (
        <span className="engine-logo" data-engine="apple" style={box} aria-hidden="true">
          <img src="/brands/apple-container.png" alt="" draggable={false} />
        </span>
      );
    case "docker":
      return (
        <span className="engine-logo" data-engine="docker" style={box} aria-hidden="true">
          {/* Docker's "Ether on Base" colorway: its black whale on its signature blue, so a ready Docker reads in color beside the other engines' logos. */}
          <svg viewBox="0 0 1800 1800" width="100%" xmlns="http://www.w3.org/2000/svg">
            <rect className="docker-tile" width="1800" height="1800" rx="400" fill="var(--docker-base)" />
            <path
              fill="var(--docker-ether)"
              transform="translate(274.13 522.67)"
              d="m1077.76 0c-75.81 0-137.27 61.46-137.27 137.27-.01-75.81-61.47-137.27-137.28-137.27h-173.98v110.51c0 84.77 68.72 153.49 153.49 153.49h86.97v82.26h-84.37c-131.59 0-238.28-106.66-238.28-238.25v-108.01h-323.58c-123.42 0-223.46 100.03-223.46 223.43v307.8c0 123.4 100.04 223.43 223.46 223.43h561.87c123.42 0 223.46-100.03 223.46-223.43v-267.23h89.46c84.77 0 153.49-68.72 153.49-153.49v-110.51z"
            />
          </svg>
        </span>
      );
    case "podman":
      return (
        <span className="engine-logo" data-engine="podman" style={box} aria-hidden="true">
          <Suspense fallback={null}>
            <LazyPodmanMark />
          </Suspense>
        </span>
      );
    case "wslc":
      return (
        <span className="engine-logo" data-engine="wslc" style={box} aria-hidden="true">
          <img src="/brands/wsl.png" alt="" draggable={false} />
        </span>
      );
  }
}
