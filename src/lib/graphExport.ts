/**
 * Turns a Quayside graph into files: a standalone SVG drawn from the same layout and theme colours,
 * a PNG rendered from that SVG, and Mermaid text that other tools can redraw.
 */
import { t } from "./i18n";

export type Tone = "ok" | "warn" | "danger" | "idle" | "info";

export interface DocLine {
  text: string;
  mono?: boolean;
  muted?: boolean;
  /** Network colour indexes drawn as dots before the text. */
  dots?: number[];
  /** Each dot's letter, so it reads without its colour. */
  marks?: string[];
}

export interface DocNode {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  title: string;
  lines?: DocLine[];
  lamp?: Tone;
  /** An accent stripe on the left edge; `muted` draws it in the line colour. */
  stripe?: "accent" | "muted";
  badge?: string;
}

export interface DocEdge {
  d: string;
  dashed?: boolean;
  arrow?: boolean;
  label?: { x: number; y: number; text: string };
}

export interface GraphDoc {
  width: number;
  height: number;
  nodes: DocNode[];
  edges: DocEdge[];
  legend?: { label: string; color: number; mark?: string }[];
}

interface Palette {
  bg: string;
  node: string;
  line: string;
  lineStrong: string;
  ink: string;
  ink2: string;
  ink3: string;
  accent: string;
  ok: string;
  warn: string;
  danger: string;
  info: string;
  svc: string[];
  ui: string;
  mono: string;
}

/** Reads the theme as plain hex colours (other SVG viewers don't know `oklab()` or `light-dark()`). */
function readPalette(scope: Element): Palette {
  const probe = document.createElement("span");
  probe.style.cssText = "position:absolute;visibility:hidden;pointer-events:none";
  scope.appendChild(probe);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  const hex = (css: string) => {
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = "#000"; // token-exempt: resets the probe canvas between reads
    ctx.fillStyle = css;
    ctx.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
    const h = `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
    return a === 255 ? h : `rgba(${r},${g},${b},${(a / 255).toFixed(3)})`; // token-exempt: writes a resolved token into a file
  };
  const read = (value: string, color?: number) => {
    if (color === undefined) probe.removeAttribute("data-color");
    else probe.setAttribute("data-color", String(color));
    probe.style.color = value;
    return hex(getComputedStyle(probe).color);
  };
  const style = getComputedStyle(scope);
  const palette: Palette = {
    bg: read("var(--surface-1)"),
    node: read("var(--surface-2)"),
    line: read("var(--line)"),
    lineStrong: read("var(--line-strong)"),
    ink: read("var(--ink)"),
    ink2: read("var(--ink-2)"),
    ink3: read("var(--ink-3)"),
    accent: read("var(--accent)"),
    ok: read("var(--ok)"),
    warn: read("var(--warn)"),
    danger: read("var(--danger)"),
    info: read("var(--info, var(--accent))"),
    svc: Array.from({ length: 8 }, (_, i) => read("var(--svc)", i)),
    ui: `${style.getPropertyValue("--font-ui").trim() || "system-ui"}, sans-serif`,
    mono: `${style.getPropertyValue("--font-mono").trim() || "ui-monospace"}, monospace`,
  };
  probe.remove();
  return palette;
}

const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const attr = (s: string) => s.replace(/"/g, "'");

const PAD = 28;
const LEGEND = 30;

/** A network's dot: its colour, with its letter in the node's colour when it has one. */
function dot(p: Palette, cx: number, cy: number, color: number, mark: string | undefined) {
  if (!mark) return `<circle cx="${cx}" cy="${cy}" r="3.5" fill="${p.svc[color % 8]}"/>`;
  return [
    `<circle cx="${cx}" cy="${cy}" r="6" fill="${p.svc[color % 8]}"/>`,
    `<text x="${cx}" y="${cy + 3}" text-anchor="middle" fill="${p.node}" font-family="${attr(p.ui)}" font-size="8" font-weight="700">${esc(mark)}</text>`,
  ].join("");
}

/** A standalone SVG of the graph in the current theme, plus its size in CSS pixels. */
export function graphSvg(doc: GraphDoc, scope: Element): { svg: string; width: number; height: number } {
  const p = readPalette(scope);
  const measure = document.createElement("canvas").getContext("2d")!;
  const fit = (text: string, font: string, max: number) => {
    measure.font = font;
    if (measure.measureText(text).width <= max) return text;
    let lo = 0;
    let hi = text.length;
    while (lo < hi) {
      const mid = Math.ceil((lo + hi) / 2);
      if (measure.measureText(`${text.slice(0, mid)}…`).width <= max) lo = mid;
      else hi = mid - 1;
    }
    return `${text.slice(0, lo)}…`;
  };
  const top = PAD + (doc.legend?.length ? LEGEND : 0);
  const width = Math.ceil(doc.width + PAD * 2);
  const height = Math.ceil(doc.height + top + PAD);
  const out: string[] = [];
  out.push(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">`,
    `<defs>`,
    `<marker id="arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0 L8 4 L0 8 z" fill="${p.lineStrong}"/></marker>`,
    `<marker id="arrow-accent" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0 L8 4 L0 8 z" fill="${p.accent}"/></marker>`,
    `</defs>`,
    `<rect width="100%" height="100%" fill="${p.bg}"/>`,
  );

  if (doc.legend?.length) {
    let x = PAD;
    const font = `11px ${p.mono}`;
    measure.font = font;
    for (const item of doc.legend) {
      out.push(dot(p, x + 6, PAD + 7, item.color, item.mark));
      out.push(`<text x="${x + 16}" y="${PAD + 11}" fill="${p.ink2}" font-family="${attr(p.mono)}" font-size="11">${esc(item.label)}</text>`);
      x += 16 + measure.measureText(item.label).width + 20;
    }
  }

  out.push(`<g transform="translate(${PAD} ${top})">`);
  for (const e of doc.edges) {
    const stroke = e.dashed ? p.accent : p.lineStrong;
    const marker = e.arrow ? ` marker-end="url(#${e.dashed ? "arrow-accent" : "arrow"})"` : "";
    out.push(`<path d="${e.d}" fill="none" stroke="${stroke}" stroke-width="1.5"${e.dashed ? ` stroke-dasharray="5 4"` : ""}${marker}/>`);
    if (e.label) {
      out.push(
        `<text x="${e.label.x}" y="${e.label.y}" text-anchor="middle" fill="${p.ink3}" font-family="${attr(p.ui)}" font-size="11" stroke="${p.bg}" stroke-width="4" paint-order="stroke">${esc(e.label.text)}</text>`,
      );
    }
  }

  doc.nodes.forEach((n, i) => {
    out.push(`<g>`);
    out.push(`<rect x="${n.x + 0.5}" y="${n.y + 0.5}" width="${n.w - 1}" height="${n.h - 1}" rx="8" fill="${p.node}" stroke="${p.line}"/>`);
    if (n.stripe) {
      out.push(`<clipPath id="clip-${i}"><rect x="${n.x}" y="${n.y}" width="${n.w}" height="${n.h}" rx="8"/></clipPath>`);
      out.push(`<rect x="${n.x}" y="${n.y}" width="3" height="${n.h}" fill="${n.stripe === "accent" ? p.accent : p.lineStrong}" clip-path="url(#clip-${i})"/>`);
    }
    const lines = n.lines ?? [];
    const block = 18 + lines.length * 17;
    const y0 = n.y + (n.h - block) / 2;
    let x = n.x + 14;
    if (n.lamp) {
      const color = { ok: p.ok, warn: p.warn, danger: p.danger, info: p.info, idle: p.ink3 }[n.lamp];
      out.push(
        n.lamp === "idle"
          ? `<circle cx="${x + 4}" cy="${y0 + 9}" r="3.25" fill="none" stroke="${color}" stroke-width="1.5"/>`
          : `<circle cx="${x + 4}" cy="${y0 + 9}" r="4" fill="${color}"/>`,
      );
      x += 14;
    }
    let titleMax = n.x + n.w - 14 - x;
    if (n.badge) {
      const font = `600 10px ${p.ui}`;
      measure.font = font;
      const bw = measure.measureText(n.badge).width + 12;
      const bx = n.x + n.w - 12 - bw;
      out.push(`<rect x="${bx}" y="${y0 + 2}" width="${bw}" height="15" rx="7.5" fill="${p.accent}" fill-opacity="0.14"/>`);
      out.push(`<text x="${bx + bw / 2}" y="${y0 + 13}" text-anchor="middle" fill="${p.accent}" font-family="${attr(p.ui)}" font-size="10" font-weight="600">${esc(n.badge)}</text>`);
      titleMax = bx - 8 - x;
    }
    const titleFont = `600 13px ${p.mono}`;
    out.push(`<text x="${x}" y="${y0 + 13.5}" fill="${p.ink}" font-family="${attr(p.mono)}" font-size="13" font-weight="600">${esc(fit(n.title, titleFont, titleMax))}</text>`);
    lines.forEach((line, li) => {
      const y = y0 + 18 + li * 17 + 12.5;
      let lx = n.x + 14;
      (line.dots ?? []).forEach((d, di) => {
        const mark = line.marks?.[di];
        out.push(dot(p, lx + (mark ? 6 : 3.5), y - 4, d, mark));
        lx += mark ? 15 : 11;
      });
      if (line.dots?.length) lx += 2;
      const family = line.mono ? p.mono : p.ui;
      const text = fit(line.text, `11px ${family}`, n.x + n.w - 14 - lx);
      out.push(`<text x="${lx}" y="${y}" fill="${line.muted ? p.ink3 : p.ink2}" font-family="${attr(family)}" font-size="11">${esc(text)}</text>`);
    });
    out.push(`</g>`);
  });
  out.push(`</g></svg>`);
  return { svg: out.join("\n"), width, height };
}

/** Renders an SVG to PNG at `scale`× for crisp results on high-DPI screens. */
export async function svgToPng(svg: string, width: number, height: number, scale = 2): Promise<Blob> {
  const img = new Image();
  img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  await img.decode();
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(width * scale);
  canvas.height = Math.round(height * scale);
  const ctx = canvas.getContext("2d")!;
  ctx.scale(scale, scale);
  ctx.drawImage(img, 0, 0, width, height);
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error(t("graphExport.png.notEncoded", "The image couldn't be encoded.")))), "image/png"));
}

/** Mermaid node IDs: letters, digits and underscores, unique, and never a Mermaid keyword. */
export function mermaidIds(names: string[], prefix: string): Map<string, string> {
  const ids = new Map<string, string>();
  const used = new Set<string>();
  for (const name of names) {
    const base = `${prefix}_${name.replace(/[^A-Za-z0-9_]/g, "_")}`;
    let id = base;
    for (let i = 2; used.has(id); i++) id = `${base}_${i}`;
    used.add(id);
    ids.set(name, id);
  }
  return ids;
}

/** A quoted Mermaid label; `#quot;` is Mermaid's own escape for a double quote. */
export function mermaidLabel(...lines: (string | null | undefined)[]) {
  return `"${lines
    .filter((l): l is string => !!l)
    .map((l) => l.replace(/"/g, "#quot;").replace(/</g, "#lt;").replace(/>/g, "#gt;"))
    .join("<br/>")}"`;
}

/** Mermaid class definitions for container state, shared by both graphs. These colors are written into the exported file, not used by the app, so they're exempt from the token rule. */
export const MERMAID_STATE_CLASSES = [
  "  classDef ok stroke:#1a7f37,stroke-width:2px", // token-exempt: exported Mermaid
  "  classDef warn stroke:#9a6700,stroke-width:2px", // token-exempt: exported Mermaid
  "  classDef danger stroke:#cf222e,stroke-width:2px", // token-exempt: exported Mermaid
  "  classDef info stroke:#0b6bcb,stroke-width:2px", // token-exempt: exported Mermaid
  "  classDef idle stroke:#8c959f,stroke-dasharray:4 3", // token-exempt: exported Mermaid
];

/** A file-name-safe stem. */
export const fileStem = (name: string) => name.replace(/[<>:"/\\|?*\u0000-\u001f]+/g, "-").replace(/^[-. ]+|[-. ]+$/g, "") || "graph";
