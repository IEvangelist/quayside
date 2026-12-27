// Draws a diagram spec as inline SVG for the docs and the landing page, and as Mermaid for the
// Markdown copies agents read. Everything is placed by hand on a grid, so the build needs no layout
// engine and no fonts. Colors come from classes in site.css, so a diagram follows the reader's theme.
//
// A spec: { title, alt, width, height, groups?, nodes, edges?, notes? }
//   group  { x, y, w, h, label }                       a dashed frame with a stencil label
//   node   { id, x, y, w, h, title, sub?, kind?, lamp?, align? }
//          kind: accent | ghost | ok | warn | danger | decision | span | span-root
//          lamp: a status from lamps.mjs, drawn before the title (shape and word, never color alone)
//   edge   { from: "id.side[@at]", to: "id.side[@at]", label?, kind?, both?, via?, mid?, labelAt? }
//          side: l r t b; at: 0..1 along that side (0.5 by default); kind: accent | dashed | deny | plain
//   note   { x, y, text, anchor?, mono?, stencil? }
import { lampSvg, lampTone } from "./lamps.mjs";

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const lines = (sub) => (sub == null ? [] : Array.isArray(sub) ? sub : [sub]);

const TITLE = 13;
const SUB = 11;
const LABEL = 11;
const ARROW = 7;
const BEND = 8;

/** A width estimate for laying out text without a font: close enough to center and pad it. */
export const textWidth = (text, size, mono = false) => String(text).length * size * (mono ? 0.6 : 0.55);

function endpoint(spec, nodes, end) {
  const m = /^([\w-]+)\.([lrtb])(?:@([\d.]+))?$/.exec(end);
  if (!m) throw new Error(`Diagram "${spec.title}": bad edge end "${end}"`);
  const node = nodes.get(m[1]);
  if (!node) throw new Error(`Diagram "${spec.title}": no node "${m[1]}"`);
  const at = m[3] ? Number(m[3]) : 0.5;
  const side = m[2];
  const point = {
    l: [node.x, node.y + node.h * at],
    r: [node.x + node.w, node.y + node.h * at],
    t: [node.x + node.w * at, node.y],
    b: [node.x + node.w * at, node.y + node.h],
  }[side];
  return { node, side, point };
}

const across = (side) => side === "l" || side === "r";

/** Right-angled route between two sides: straight, one bend, or two bends around a midline. */
function route(a, b, edge) {
  const [x1, y1] = a.point;
  const [x2, y2] = b.point;
  if (edge.via) return [a.point, ...edge.via, b.point];
  if (across(a.side) && across(b.side)) {
    if (y1 === y2) return [a.point, b.point];
    const mx = edge.mid ?? (x1 + x2) / 2;
    return [a.point, [mx, y1], [mx, y2], b.point];
  }
  if (!across(a.side) && !across(b.side)) {
    if (x1 === x2) return [a.point, b.point];
    const my = edge.mid ?? (y1 + y2) / 2;
    return [a.point, [x1, my], [x2, my], b.point];
  }
  return across(a.side) ? [a.point, [x2, y1], b.point] : [a.point, [x1, y2], b.point];
}

const unit = ([x1, y1], [x2, y2]) => {
  const d = Math.hypot(x2 - x1, y2 - y1) || 1;
  return [(x2 - x1) / d, (y2 - y1) / d];
};
const r1 = (n) => Math.round(n * 10) / 10;

/** A path through the points with rounded bends, trimmed at either end to make room for heads. */
function pathOf(points, trimStart, trimEnd) {
  const pts = points.map((p) => [...p]);
  const n = pts.length;
  const [sx, sy] = unit(pts[0], pts[1]);
  pts[0] = [pts[0][0] + sx * trimStart, pts[0][1] + sy * trimStart];
  const [ex, ey] = unit(pts[n - 2], pts[n - 1]);
  pts[n - 1] = [pts[n - 1][0] - ex * trimEnd, pts[n - 1][1] - ey * trimEnd];
  let d = `M${r1(pts[0][0])} ${r1(pts[0][1])}`;
  for (let i = 1; i < n - 1; i++) {
    const [px, py] = pts[i];
    const before = Math.hypot(px - pts[i - 1][0], py - pts[i - 1][1]);
    const after = Math.hypot(pts[i + 1][0] - px, pts[i + 1][1] - py);
    const r = Math.min(BEND, before / 2, after / 2);
    const [ix, iy] = unit(pts[i - 1], pts[i]);
    const [ox, oy] = unit(pts[i], pts[i + 1]);
    d += ` L${r1(px - ix * r)} ${r1(py - iy * r)} Q${r1(px)} ${r1(py)} ${r1(px + ox * r)} ${r1(py + oy * r)}`;
  }
  return `${d} L${r1(pts[n - 1][0])} ${r1(pts[n - 1][1])}`;
}

function head(tip, from) {
  const [dx, dy] = unit(from, tip);
  const [bx, by] = [tip[0] - dx * ARROW, tip[1] - dy * ARROW];
  const [nx, ny] = [-dy * (ARROW / 2), dx * (ARROW / 2)];
  return `<path class="dg-head" d="M${r1(tip[0])} ${r1(tip[1])} L${r1(bx + nx)} ${r1(by + ny)} L${r1(bx - nx)} ${r1(by - ny)} Z"/>`;
}

/** The middle of the route's longest straight run, where a label reads best. */
function labelPoint(points) {
  let best = [points[0], points[1]];
  let len = -1;
  for (let i = 1; i < points.length; i++) {
    const l = Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]);
    if (l > len) [len, best] = [l, [points[i - 1], points[i]]];
  }
  return [(best[0][0] + best[1][0]) / 2, (best[0][1] + best[1][1]) / 2];
}

function labelSvg(text, [x, y]) {
  const w = textWidth(text, LABEL) + 10;
  const h = LABEL + 7;
  return `<rect class="dg-label-bg" x="${r1(x - w / 2)}" y="${r1(y - h / 2)}" width="${r1(w)}" height="${h}" rx="3"/><text class="dg-label" x="${r1(x)}" y="${r1(y + LABEL / 2 - 1.5)}" text-anchor="middle">${esc(text)}</text>`;
}

function edgeSvg(spec, nodes, edge) {
  const a = endpoint(spec, nodes, edge.from);
  const b = endpoint(spec, nodes, edge.to);
  const points = route(a, b, edge);
  const n = points.length;
  const d = pathOf(points, edge.both ? ARROW - 1 : 0, edge.kind === "plain" ? 0 : ARROW - 1);
  const heads = [edge.kind === "plain" ? "" : head(points[n - 1], points[n - 2]), edge.both ? head(points[0], points[1]) : ""].join("");
  const label = edge.label ? labelSvg(edge.label, edge.labelAt ?? labelPoint(points)) : "";
  return `<g class="dg-edge"${edge.kind ? ` data-kind="${edge.kind}"` : ""}><path class="dg-line" d="${d}"/>${heads}${label}</g>`;
}

function nodeSvg(node) {
  const subs = lines(node.sub);
  const cx = node.x + node.w / 2;
  const cy = node.y + node.h / 2;
  const left = node.align === "left";
  const lampW = node.lamp ? 20 : 0;
  const titleW = textWidth(node.title, TITLE) + lampW;
  const startX = left ? node.x + 12 : cx - titleW / 2;
  const titleY = cy - (subs.length * 15) / 2 + 4.5;
  const anchor = left ? "start" : "middle";
  const tx = left ? startX + lampW : cx + lampW / 2;
  const lamp = node.lamp ? lampSvg(node.lamp, 14).replace("<svg ", `<svg x="${r1(startX)}" y="${r1(titleY - 11.5)}" `) : "";
  const subText = subs
    .map((s, i) => `<text class="dg-sub" x="${r1(left ? node.x + 12 : cx)}" y="${r1(titleY + 16 + i * 15)}" text-anchor="${anchor}">${esc(s)}</text>`)
    .join("");
  const rx = node.kind === "decision" ? node.h / 2 : node.kind?.startsWith("span") ? 3 : 6;
  const attrs = [node.kind && ` data-kind="${node.kind}"`, node.lamp && ` data-tone="${lampTone[node.lamp]}"`].filter(Boolean).join("");
  return `<g class="dg-node"${attrs}><rect x="${node.x}" y="${node.y}" width="${node.w}" height="${node.h}" rx="${rx}"/>${lamp}<text class="dg-title" x="${r1(tx)}" y="${r1(titleY)}" text-anchor="${anchor}">${esc(node.title)}</text>${subText}</g>`;
}

function groupSvg(group) {
  const label = group.label.toUpperCase();
  const w = textWidth(label, 10.5) * 1.12 + 12;
  return `<g class="dg-group"${group.kind ? ` data-kind="${group.kind}"` : ""}><rect class="dg-frame" x="${group.x}" y="${group.y}" width="${group.w}" height="${group.h}" rx="10"/><rect class="dg-group-label-bg" x="${group.x + 10}" y="${group.y - 7}" width="${r1(w)}" height="14"/><text class="dg-group-label" x="${group.x + 16}" y="${group.y + 4}">${esc(label)}</text></g>`;
}

function noteSvg(note) {
  const kind = note.mono ? " dg-mono" : note.stencil ? " dg-stencil" : "";
  return `<text class="dg-note${kind}" x="${note.x}" y="${note.y}" text-anchor="${note.anchor ?? "start"}">${esc(note.text)}</text>`;
}

/** The diagram as an `<svg>` with its title and description, for a figure or a landing section. */
export function diagramSvg(id, spec) {
  const nodes = new Map(spec.nodes.map((n) => [n.id, n]));
  const body = [
    ...(spec.groups ?? []).map(groupSvg),
    ...(spec.edges ?? []).map((e) => edgeSvg(spec, nodes, e)),
    ...spec.nodes.map(nodeSvg),
    ...(spec.notes ?? []).map(noteSvg),
  ].join("");
  const minWidth = spec.minWidth ?? Math.round(spec.width * 0.72);
  return `<svg class="dg" viewBox="0 0 ${spec.width} ${spec.height}" width="${spec.width}" height="${spec.height}" style="min-width:${minWidth}px" role="img" aria-labelledby="dg-${id}-title dg-${id}-desc"><title id="dg-${id}-title">${esc(spec.title)}</title><desc id="dg-${id}-desc">${esc(spec.alt)}</desc>${body}</svg>`;
}

/**
 * A framed figure, scrollable sideways on narrow screens. The page fills the empty actions slot
 * with Enlarge and Share buttons (website/src/components/Diagrams.tsx), and the id makes it linkable.
 */
export function diagramFigure(id, spec, caption) {
  return `<figure class="diagram" id="diagram-${id}"><div class="diagram-frame" role="region" aria-label="${esc(spec.title)}" tabindex="0">${diagramSvg(id, spec)}</div><div class="diagram-actions" data-diagram="${id}"></div>${caption ? `<figcaption>${esc(caption)}</figcaption>` : ""}</figure>`;
}

const mq = (s) => String(s).replace(/"/g, "#quot;");

/** The same diagram as a Mermaid flowchart, for the Markdown copies of each page. */
export function diagramMermaid(spec) {
  const inside = (n, g) => n.x >= g.x && n.y >= g.y && n.x + n.w <= g.x + g.w && n.y + n.h <= g.y + g.h;
  const nodeLine = (n) => `${n.id}["${mq([n.title, ...lines(n.sub)].join("<br/>"))}"]`;
  const placed = new Set();
  const out = [spec.direction === "TB" ? "flowchart TB" : "flowchart LR"];
  (spec.groups ?? []).forEach((g, i) => {
    const members = spec.nodes.filter((n) => !placed.has(n.id) && inside(n, g));
    if (!members.length) return;
    out.push(`  subgraph g${i}["${mq(g.label)}"]`);
    for (const n of members) {
      placed.add(n.id);
      out.push(`    ${nodeLine(n)}`);
    }
    out.push("  end");
  });
  for (const n of spec.nodes) if (!placed.has(n.id)) out.push(`  ${nodeLine(n)}`);
  for (const e of spec.edges ?? []) {
    const [from, to] = [e.from, e.to].map((x) => x.split(".")[0]);
    const dashed = e.kind === "dashed" || e.kind === "deny";
    const arrow = e.kind === "plain" ? (dashed ? "-.-" : "---") : e.both ? (dashed ? "<-.->" : "<-->") : dashed ? "-.->" : "-->";
    out.push(`  ${from} ${arrow}${e.label ? `|"${mq(e.label)}"|` : ""} ${to}`);
  }
  return out.join("\n");
}
