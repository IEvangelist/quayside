import { useId, useMemo, type CSSProperties, type ReactNode } from "react";
import { T, t, useT } from "../lib/i18n";
import { Button } from "./ui";

/** Friendly lines from the shipping yard. The plain fact always follows; these never replace it. */
const quips = () => [
  t("noResults.quip.strayLayer", "Not even a stray layer here."),
  t("noResults.quip.quietYard", "The yard's quiet on that one."),
  t("noResults.quip.nothingDocked", "Nothing's docked under that name."),
  t("noResults.quip.everyQuayside", "We checked every quayside. Empty."),
  t("noResults.quip.noCargo", "No cargo matches that manifest."),
  t("noResults.quip.emptyCrane", "The crane came up empty."),
  t("noResults.quip.noCrate", "Not a single crate. We looked."),
  t("noResults.quip.freshPull", "Clean as a fresh pull."),
  t("noResults.quip.quietQuay", "All quiet on the quay."),
];

/** The same query always gets the same line, so the text doesn't jump while results settle. */
export function quipFor(seed: string) {
  let h = 0;
  for (const c of seed) h = (Math.imul(h, 31) + c.charCodeAt(0)) | 0;
  const all = quips();
  return all[Math.abs(h) % all.length];
}

/*
 * The empty container is a real 3D model, not hand-placed shapes: a 20ft box in feet (x along its
 * length from the door end, y up, z across), seen through one orthographic camera. Every edge
 * recedes the same way, hidden faces are culled, and each face is lit from one light.
 */
type Vec = readonly [number, number, number];

const LEN = 20;
const WIDE = 8;
const TALL = 8.5;
const SCALE = 5;
const YAW = (55 * Math.PI) / 180;
const PITCH = (24 * Math.PI) / 180;
const [sinY, cosY, sinP, cosP] = [Math.sin(YAW), Math.cos(YAW), Math.sin(PITCH), Math.cos(PITCH)];
const TO_VIEWER: Vec = [-sinY * cosP, sinP, -cosY * cosP];
const LIGHT: Vec = (() => {
  const v: Vec = [-0.55, 1, -0.35];
  const m = Math.hypot(...v);
  return [v[0] / m, v[1] / m, v[2] / m];
})();

const dot = (a: Vec, b: Vec) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const round = (n: number) => +n.toFixed(2);
const project = ([x, y, z]: Vec) => {
  const across = x * cosY - z * sinY;
  const away = x * sinY + z * cosY;
  return [round(across * SCALE), round(-(y * cosP + away * sinP) * SCALE)] as const;
};
/** Distance from the camera, for painting far things first. */
const depth = ([x, y, z]: Vec) => (x * sinY + z * cosY) * cosP - y * sinP;
const faces = (n: Vec) => dot(n, TO_VIEWER) > 0.001;
const line = (ps: Vec[]) => "M" + ps.map((p) => project(p).join(" ")).join("L");
const poly = (ps: Vec[]) => line(ps) + "z";
/** Accent paint, brighter the more squarely a face catches the light. */
const tone = (n: Vec, base = 86, range = 26) =>
  `color-mix(in oklab, var(--accent), var(--surface-2) ${round(base - range * Math.max(0, dot(n, LIGHT)))}%)`;

const UP: Vec = [0, 1, 0];
const NEAR_SIDE: Vec = [0, 0, -1];
const DOOR_END: Vec = [-1, 0, 0];

const ART = (() => {
  const skin = 0.22;
  const header = 0.7;
  const post = 0.42;
  const sill = 0.3;
  const rail = 0.45;
  const opening: Vec[] = [[0, sill, post], [0, sill, WIDE - post], [0, TALL - header, WIDE - post], [0, TALL - header, post]];

  const floor: Vec[] = [[0, skin, skin], [LEN - skin, skin, skin], [LEN - skin, skin, WIDE - skin], [0, skin, WIDE - skin]];
  const wall: Vec[] = [[0, skin, WIDE - skin], [LEN - skin, skin, WIDE - skin], [LEN - skin, TALL - header, WIDE - skin], [0, TALL - header, WIDE - skin]];
  const back: Vec[] = [[LEN - skin, skin, skin], [LEN - skin, skin, WIDE - skin], [LEN - skin, TALL, WIDE - skin], [LEN - skin, TALL, skin]];
  let planks = "";
  for (let z = skin + 0.9; z < WIDE - skin; z += 0.9) planks += line([[0, skin, z], [LEN - skin, skin, z]]);

  let corrugation = "";
  for (let x = post + 0.25; x + 0.46 < LEN - post; x += 0.92) {
    corrugation += poly([[x, rail, 0], [x + 0.46, rail, 0], [x + 0.46, TALL - rail, 0], [x, TALL - rail, 0]]);
  }
  let roof = "";
  for (let x = 1.4; x < LEN - 0.8; x += 1.4) roof += line([[x, TALL, 0.25], [x, TALL, WIDE - 0.25]]);
  const rails = ([
    [[0, rail, 0], [LEN, rail, 0]],
    [[0, TALL - rail, 0], [LEN, TALL - rail, 0]],
    [[post, 0, 0], [post, TALL, 0]],
    [[LEN - post, 0, 0], [LEN - post, TALL, 0]],
  ] as Vec[][]).map(line).join("") + poly(opening);
  const edges = ([
    [[0, 0, 0], [LEN, 0, 0], [LEN, TALL, 0], [LEN, TALL, WIDE], [0, TALL, WIDE], [0, 0, WIDE], [0, 0, 0], [0, TALL, 0], [LEN, TALL, 0]],
    [[0, TALL, 0], [0, TALL, WIDE]],
  ] as Vec[][]).map(line).join("");

  // Corner castings: a small square on every visible face that meets each corner.
  const cast = 0.62;
  let castings = "";
  for (const x of [0, LEN]) for (const y of [0, TALL]) for (const z of [0, WIDE]) {
    const [dx, dy, dz] = [x ? -cast : cast, y ? -cast : cast, z ? -cast : cast];
    const sides: [Vec, Vec[]][] = [
      [[-Math.sign(dx), 0, 0], [[x, y, z], [x, y + dy, z], [x, y + dy, z + dz], [x, y, z + dz]]],
      [[0, -Math.sign(dy), 0], [[x, y, z], [x + dx, y, z], [x + dx, y, z + dz], [x, y, z + dz]]],
      [[0, 0, -Math.sign(dz)], [[x, y, z], [x + dx, y, z], [x + dx, y + dy, z], [x, y + dy, z]]],
    ];
    for (const [n, q] of sides) if (faces(n)) castings += poly(q);
  }

  // Two door leaves, hinged on the corner posts and swung out by `angle` degrees.
  type Part = { key: string; d: string; fill: string; depth: number; className?: string; detail?: { className: string; d: string }[] };
  const leaf = (key: string, hingeZ: number, closes: 1 | -1, angle: number): Part[] => {
    const a = (angle * Math.PI) / 180;
    const span = WIDE / 2;
    const thick = 0.16;
    const along: Vec = [-Math.sin(a), 0, closes * Math.cos(a)];
    const out: Vec = [-Math.cos(a), 0, -closes * Math.sin(a)];
    const at = (k: number, y: number, d = 0): Vec => [along[0] * k + out[0] * d, y, hingeZ + along[2] * k + out[2] * d];
    const parts: Part[] = [];
    const add = (id: string, q: Vec[], n: Vec, fill: string, detail?: Part["detail"]) => {
      if (!faces(n)) return;
      const mid = q.reduce<Vec>((m, p) => [m[0] + p[0] / q.length, m[1] + p[1] / q.length, m[2] + p[2] / q.length], [0, 0, 0]);
      parts.push({ key: `${key}-${id}`, d: poly(q), fill, depth: depth(mid), detail });
    };
    let rods = "";
    for (const k of [span * 0.3, span * 0.72]) {
      const lift = thick + 0.06;
      rods += line([at(k, 0.3, lift), at(k, TALL - 0.3, lift)]) + line([at(k, TALL * 0.42, lift), at(k + span * 0.16, TALL * 0.42, lift)]);
    }
    let ribs = "";
    for (const y of [0.2, 0.5, 0.8]) {
      ribs += poly([at(0.25, TALL * y, thick), at(span - 0.25, TALL * y, thick), at(span - 0.25, TALL * y + 0.5, thick), at(0.25, TALL * y + 0.5, thick)]);
    }
    const inset = poly([at(0.35, 0.4), at(span - 0.35, 0.4), at(span - 0.35, TALL - 0.4), at(0.35, TALL - 0.4)]);
    const inside: Vec = [-out[0], 0, -out[2]];
    add("out", [at(0, 0, thick), at(span, 0, thick), at(span, TALL, thick), at(0, TALL, thick)], out, tone(out), [
      { className: "nr-groove", d: ribs },
      { className: "nr-rod", d: rods },
    ]);
    add("in", [at(0, 0), at(span, 0), at(span, TALL), at(0, TALL)], inside, `color-mix(in oklab, ${tone(inside)}, var(--shade) 12%)`, [
      { className: "nr-inset", d: inset },
    ]);
    add("edge", [at(span, 0), at(span, 0, thick), at(span, TALL, thick), at(span, TALL)], along, tone(along));
    add("top", [at(0, TALL), at(span, TALL), at(span, TALL, thick), at(0, TALL, thick)], UP, tone(UP));
    return parts;
  };
  const doors = [...leaf("far", WIDE, -1, 105), ...leaf("near", 0, 1, 160)].sort((a, b) => b.depth - a.depth);

  // The tumbleweed rolls on the ground from the doorway out past the near corner.
  const weedRadius = 1.1;
  const weedFrom = project([-2.6, weedRadius, WIDE / 2]);
  const weedTo = project([-4.4, weedRadius, -11]);

  const outline: Vec[] = [
    [0, 0, 0], [LEN, 0, 0], [LEN, TALL, 0], [LEN, TALL, WIDE], [0, TALL, WIDE], [0, 0, WIDE],
    [-4, 0, -2], [-4, TALL, -2], [-2, 0, WIDE + 2], [LEN + 2.2, 0, -0.6],
  ];
  const pts = [...outline.map(project), weedTo];
  const xs = pts.map((p) => p[0]);
  const ys = pts.map((p) => p[1]);
  const pad = 6;
  const left = Math.min(...xs) - pad;
  const top = Math.min(...ys) - pad;

  return {
    viewBox: [left, top, Math.max(...xs) + pad - left, Math.max(...ys) + pad - top].map(round).join(" "),
    shadow: poly([[-0.6, 0, -0.6], [LEN + 2.2, 0, -0.6], [LEN + 2.2, 0, WIDE + 0.6], [-0.6, 0, WIDE + 0.6]]),
    deep: [project([0, 0, WIDE / 2]), project([LEN * 0.6, 0, WIDE / 2])] as const,
    floor: { d: poly(floor), fill: tone(UP, 90, 20) },
    wall: { d: poly(wall), fill: tone(NEAR_SIDE, 90, 20) },
    back: poly(back),
    planks,
    shell: [
      { key: "top", d: poly([[0, TALL, 0], [LEN, TALL, 0], [LEN, TALL, WIDE], [0, TALL, WIDE]]), fill: tone(UP) },
      { key: "side", d: poly([[0, 0, 0], [LEN, 0, 0], [LEN, TALL, 0], [0, TALL, 0]]), fill: tone(NEAR_SIDE) },
      { key: "end", d: poly([[0, 0, 0], [0, TALL, 0], [0, TALL, WIDE], [0, 0, WIDE]]) + poly(opening), fill: tone(DOOR_END) },
    ],
    corrugation,
    roof,
    rails,
    edges,
    castings,
    doors,
    weed: {
      "--weed-x": `${weedFrom[0]}px`,
      "--weed-y": `${weedFrom[1]}px`,
      "--weed-dx": `${round(weedTo[0] - weedFrom[0])}px`,
      "--weed-dy": `${round(weedTo[1] - weedFrom[1])}px`,
    } as CSSProperties,
  };
})();

/** A shipping container, doors swung wide on nothing at all, and a tumbleweed rolling out of it. */
function EmptyContainer() {
  const id = useId().replace(/:/g, "");
  const [[x1, y1], [x2, y2]] = ART.deep;
  return (
    <svg className="no-results-art" viewBox={ART.viewBox} aria-hidden="true" focusable="false">
      <defs>
        <filter id={`${id}-soft`} x="-10%" y="-50%" width="120%" height="200%">
          <feGaussianBlur stdDeviation="1.5" />
        </filter>
        {/* Light falls off with distance into the box. */}
        <linearGradient id={`${id}-deep`} gradientUnits="userSpaceOnUse" x1={x1} y1={y1} x2={x2} y2={y2}>
          <stop offset="0" className="nr-deep-mouth" />
          <stop offset="1" className="nr-deep-far" />
        </linearGradient>
      </defs>
      <path className="nr-shadow" d={ART.shadow} filter={`url(#${id}-soft)`} />
      <g className="nr-box" strokeLinejoin="round" strokeLinecap="round">
        <path d={ART.floor.d} style={{ fill: ART.floor.fill }} />
        <path d={ART.floor.d} fill={`url(#${id}-deep)`} />
        <path className="nr-plank" d={ART.planks} />
        <path d={ART.wall.d} style={{ fill: ART.wall.fill }} />
        <path d={ART.wall.d} fill={`url(#${id}-deep)`} />
        <path className="nr-wall" d={ART.wall.d} />
        <path className="nr-back" d={ART.back} />
        {ART.shell.map((s) => (
          <path key={s.key} className="nr-face" d={s.d} fillRule="evenodd" style={{ fill: s.fill }} />
        ))}
        <path className="nr-groove" d={ART.corrugation} />
        <path className="nr-roof" d={ART.roof} />
        <path className="nr-rail" d={ART.rails} />
        <path className="nr-edge" d={ART.edges} />
        <path className="nr-corner" d={ART.castings} />
        {ART.doors.map((p) => (
          <g key={p.key}>
            <path className="nr-face" d={p.d} style={{ fill: p.fill }} />
            {p.detail?.map((d) => <path key={d.className} className={d.className} d={d.d} />)}
          </g>
        ))}
      </g>
      <g className="nr-weed" style={ART.weed}>
        <path transform="scale(0.95)" d="M-5.8 1.6c-.9-3.4 1.2-6.6 4.6-7.4M1.2-6.2c3.2.2 5.6 2.8 5.4 6.2M6.2 1.8c-.8 2.8-3.4 4.8-6.4 4.8M-1.6 6.4c-2.2-.4-3.8-1.8-4.6-3.6M-4.2-2.8c2.6-.4 6.2.6 7.8 3.4M-3.6 3.6c1.2-2.4 4-4.6 7.4-4.8M-1-4.4c-.8 2.6.2 6.2 2.6 8M-2.2-1.2c1.6-1.6 4.2-.8 4.4 1.2s-2 3.2-3.6 2.2M4.4-3.6c1 1.4 1.2 3.2.6 4.8" />
      </g>
    </svg>
  );
}

/**
 * The shared "nothing matched" state: a dashed yard where results would be, a friendly line, the
 * plain fact, and what to do next. In narrow panes it folds to a single line.
 */
export function NoResults({
  query,
  what,
  fact,
  onClear,
  clearLabel,
  actions,
  compact = false,
  children,
}: {
  /** What was searched for, if anything. */
  query?: string;
  /** What wasn't found, plural: "containers", "lines", "packages". It picks the quip, and builds the fact when there's no `fact`. */
  what: string;
  /**
   * The fact as a whole sentence in the window's language, such as "No images match “redis”.". A
   * sentence built around `what` can't make its words agree with the noun in other languages.
   */
  fact?: ReactNode;
  onClear?: () => void;
  clearLabel?: string;
  actions?: ReactNode;
  /** Always one line, for menus and small panels. */
  compact?: boolean;
  /** Extra guidance under the fact. */
  children?: ReactNode;
}) {
  const t = useT();
  const q = query?.trim() ?? "";
  const quip = useMemo(() => quipFor(`${what}:${q}`), [what, q, t]);
  return (
    <div className="no-results" data-compact={compact || undefined} role="status">
      <div className="no-results-box">
      <EmptyContainer />
      <div className="no-results-copy">
        <p className="no-results-quip">{quip}</p>
        <p className="no-results-fact">
          {fact ??
            (q ? (
              <T id="noResults.fact.query" message="No {{what}} match “{{query}}”." values={{ what, query: <span className="no-results-query">{q}</span> }} />
            ) : (
              t("noResults.fact.filters", "No {{what}} match these filters.", { what })
            ))}
        </p>
        {children && <p className="no-results-hint">{children}</p>}
      </div>
      {(onClear || actions) && (
        <div className="no-results-actions">
          {onClear && (
            <Button size="sm" onPress={onClear}>
              {clearLabel ?? t("noResults.clear", "Clear Filter")}
            </Button>
          )}
          {actions}
        </div>
      )}
      </div>
    </div>
  );
}
