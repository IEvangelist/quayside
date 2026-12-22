import { describe, expect, it } from "vitest";
import css from "../styles/app.css?raw";

/**
 * The token rule: every color, type value, radius, shadow, layer, timing and spacing step in the
 * app's stylesheet comes from src/styles/tokens.css. A line can opt out with a trailing
 * `token-exempt: <reason>` comment, which reviewers should treat as a smell.
 */

interface Decl {
  line: number;
  prop: string;
  value: string;
  exempt: boolean;
}

/** Declarations with comments removed, keeping each one's line and whether it's marked exempt. */
function declarations(css: string): Decl[] {
  const out: Decl[] = [];
  const lines = css.split(/\r?\n/);
  let inComment = false;
  let pending: { start: number; text: string; exempt: boolean } | null = null;
  lines.forEach((raw, i) => {
    const exempt = /token-exempt:/.test(raw);
    let l = raw;
    if (inComment) {
      const end = l.indexOf("*/");
      if (end < 0) return;
      l = l.slice(end + 2);
      inComment = false;
    }
    l = l.replace(/\/\*.*?\*\//g, "");
    const open = l.indexOf("/*");
    if (open >= 0) {
      l = l.slice(0, open);
      inComment = true;
    }
    // Declarations can span lines (multi-layer shadows); gather until the semicolon.
    for (const part of l.split(/(?<=;)/)) {
      const text = part.replace(/^[^{]*\{/, "").replace(/\}[\s\S]*$/, "");
      if (!pending) {
        if (!/^\s*(--[\w-]+|[a-z-]+)\s*:/.test(text)) continue;
        pending = { start: i + 1, text, exempt };
      } else {
        pending.text += ` ${text}`;
        pending.exempt ||= exempt;
      }
      if (/;\s*$/.test(pending.text) || /\}/.test(part)) {
        const m = pending.text.match(/^\s*(--[\w-]+|[a-z-]+)\s*:([\s\S]*?);?\s*$/);
        if (m) out.push({ line: pending.start, prop: m[1], value: m[2].trim(), exempt: pending.exempt });
        pending = null;
      }
    }  });
  return out;
}

/** The value with var() references removed, so only what's written literally remains. */
function literal(value: string, keepMix = false) {
  let v = value;
  // Strip var(...) including nested fallbacks.
  for (let guard = 0; guard < 20 && /var\(/.test(v); guard++) v = v.replace(/var\([^()]*\)/g, "");
  // Mixing token colors by a percentage is a derivation, not a hard-coded value.
  for (let guard = 0; !keepMix && guard < 5 && /color-mix\(/.test(v); guard++) v = v.replace(/color-mix\([^()]*\)/g, "");
  return v;
}

const COLOR = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|oklch|lch|lab)\(|\boklab\(|(?<![\w-])(?:black|white|red|green|blue|gray|grey|orange|pink|purple|yellow|silver)(?![\w-])/i;
const SYSTEM_COLOR = /\b(?:Canvas|CanvasText|Highlight|HighlightText|LinkText|ButtonText|ButtonFace|GrayText|Mark|MarkText)\b/;
/** Absolute lengths and percentages. Unitless numbers in calc() are multipliers; ch, em, vw and vh track text or the window. */
const LENGTH = /(?<![\w.-])-?(?:\d*\.)?\d+(?:px|rem|%)(?![\w.])/g;
const NON_ZERO = (m: RegExpMatchArray) => !/^-?0(?:px|rem|%)?$/.test(m[0]);

const typed = (props: string[]) => (d: Decl) => props.includes(d.prop);
const report = (list: Decl[]) => list.map((d) => `app.css:${d.line}  ${d.prop}: ${d.value}`);

describe("design tokens", () => {
  const all = declarations(css).filter((d) => !d.exempt);
  const decls = all.filter((d) => !d.prop.startsWith("--"));
  // Forced-colors blocks hand roles to system colors by design.
  const forced = new Set<number>();
  {
    const lines = css.split(/\r?\n/);
    let depth = 0;
    let inForced = false;
    lines.forEach((l: string, i: number) => {
      if (/@media[^{]*forced-colors/.test(l)) inForced = true;
      if (inForced) forced.add(i + 1);
      depth += (l.match(/\{/g) ?? []).length - (l.match(/\}/g) ?? []).length;
      if (inForced && depth === 0 && /\}/.test(l)) inForced = false;
    });
  }
  const live = decls.filter((d) => !forced.has(d.line));
  const liveAll = all.filter((d) => !forced.has(d.line));

  it("has no raw colors", () => {
    const bad = liveAll.filter((d) => d.prop !== "white-space" && COLOR.test(literal(d.value, true)) && !SYSTEM_COLOR.test(d.value));
    expect(report(bad)).toEqual([]);
  });

  it("sets type only from tokens", () => {
    const bad = live
      .filter(typed(["font-size", "font-weight", "line-height", "letter-spacing", "font-family"]))
      .filter((d) => !(d.prop === "font-size" && d.value === "100%")) // the root size the scale hangs from
      .filter((d) => /\d/.test(literal(d.value)) || (d.prop === "font-family" && !/var\(/.test(d.value) && d.value !== "inherit"));
    expect(report(bad)).toEqual([]);
  });

  it("rounds corners, layers and casts shadows only from tokens", () => {
    const bad = [
      ...live.filter(typed(["z-index"])).filter((d) => /\d/.test(literal(d.value))),
      ...live
        .filter(typed(["border-radius", "border-top-left-radius", "border-top-right-radius", "border-bottom-left-radius", "border-bottom-right-radius", "box-shadow", "text-shadow"]))
        .filter((d) => [...literal(d.value).matchAll(LENGTH)].some(NON_ZERO) || /\d(?:\.\d+)?em\b/.test(literal(d.value))),
    ];
    expect(report(bad)).toEqual([]);
  });

  it("times motion only from tokens", () => {
    const bad = live
      .filter(typed(["transition", "transition-duration", "transition-delay", "animation", "animation-duration", "animation-delay"]))
      .filter((d) => /(?<![\w.-])(?:\d*\.)?\d+m?s\b/.test(literal(d.value).replace(/(?<![\w.-])0m?s\b/g, "")));
    expect(report(bad)).toEqual([]);
  });

  it("spaces only on the spacing scale", () => {
    const spacing = /^(?:padding|margin|gap|row-gap|column-gap|inset|top|right|bottom|left)(?:-[a-z-]+)?$/;
    const bad = live
      .filter((d) => spacing.test(d.prop))
      // Percentages position things relative to their box; ems track the text they sit beside.
      .filter((d) => [...literal(d.value).matchAll(LENGTH)].some((m) => NON_ZERO(m) && !m[0].endsWith("%")));
    expect(report(bad)).toEqual([]);
  });
  it("draws lines and fades only from tokens", () => {
    const lines = /^(?:border(?:-(?:top|right|bottom|left|inline|block|inline-start|inline-end|block-start|block-end))?(?:-width)?|outline(?:-width|-offset)?|column-rule(?:-width)?|text-decoration-thickness|text-underline-offset|stroke-width)$/;
    const bad = [
      ...live.filter((d) => lines.test(d.prop)).filter((d) => [...literal(d.value).matchAll(LENGTH)].some(NON_ZERO)),
      ...live.filter(typed(["opacity", "fill-opacity", "stroke-opacity"])).filter((d) => !/^(?:0|1)$/.test(literal(d.value).trim()) && literal(d.value).trim() !== ""),
    ];
    expect(report(bad)).toEqual([]);
  });

  it("keeps colors and spacing out of components", () => {
    // Inline styles and SVG presentation attributes in TS/TSX use tokens too.
    const sources = import.meta.glob(["../**/*.{ts,tsx}", "!../test/**"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    const bad: string[] = [];
    for (const [path, text] of Object.entries(sources)) {
      text.split(/\r?\n/).forEach((line, i) => {
        if (/token-exempt/.test(line) || /^\s*(\/\/|\*|\/\*)/.test(line)) return;
        const raw = /#[0-9a-fA-F]{3,8}\b(?![\w-])|\brgba?\(/.test(line) && !/["'`]#[\w-]*\/|href=|url\(#|#\/|`#|"#\w+-|\(#\$/.test(line);
        const inlinePx = [...line.matchAll(/\b(?:padding|margin|gap|fontSize|fontWeight|zIndex|borderRadius|boxShadow|letterSpacing|lineHeight)\w*:\s*("[^"]*"|'[^']*'|[^,}]+)/g)].some(([, v]) => {
          const lit = v.replace(/var\([^()]*\)/g, "");
          return /\d(?:px|rem)\b/.test(lit) || /^\s*-?[1-9]\d*(?:\.\d+)?\s*$/.test(lit);
        });
        if (raw || inlinePx) {
          const displayPath = path.startsWith("../") ? `src/${path.slice(3)}` : path;
          bad.push(`${displayPath}:${i + 1}  ${line.trim().slice(0, 140)}`);
        }
      });
    }
    expect(bad).toEqual([]);
  });
});