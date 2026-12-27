// Turns a diagram drawn on the page into files people can keep: an SVG that carries its own colors
// and fonts (the page's come from site.css, which a downloaded file doesn't have) and a PNG of it.

const SVG_NS = "http://www.w3.org/2000/svg";
const PAD = 16;
const PNG_SCALE = 2;

const PROPS = [
  "fill",
  "fill-opacity",
  "stroke",
  "stroke-width",
  "stroke-dasharray",
  "stroke-linecap",
  "stroke-linejoin",
  "stroke-opacity",
  "opacity",
  "font-family",
  "font-size",
  "font-weight",
  "letter-spacing",
];
const COLORS = new Set(["fill", "stroke"]);

let probe: CanvasRenderingContext2D | null | undefined;

/** Computed colors can be oklab() or color-mix() results; files read elsewhere want plain rgb(). */
function plainColor(value: string): string {
  if (!value || value === "none" || value.startsWith("rgb") || value.startsWith("#")) return value;
  if (probe === undefined) {
    try {
      probe = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    } catch {
      probe = null;
    }
  }
  if (!probe) return value;
  probe.clearRect(0, 0, 1, 1);
  probe.fillStyle = "#000";
  probe.fillStyle = value;
  probe.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = probe.getImageData(0, 0, 1, 1).data;
  return a === 255 ? `rgb(${r}, ${g}, ${b})` : `rgba(${r}, ${g}, ${b}, ${Math.round((a / 255) * 1000) / 1000})`;
}

function inlineStyle(el: Element): string {
  const style = getComputedStyle(el);
  return PROPS.map((p) => {
    const v = style.getPropertyValue(p).trim();
    return v ? `${p}:${COLORS.has(p) ? plainColor(v) : v}` : "";
  })
    .filter(Boolean)
    .join(";");
}

/**
 * The diagram as a standalone SVG file in the colors it shows in now, on its frame's background
 * with a margin, so it reads the same in an editor, a chat or a slide.
 */
export function standaloneSvg(svg: SVGSVGElement, background: string): string {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  const from = [svg, ...svg.querySelectorAll("*")];
  const to = [copy, ...copy.querySelectorAll("*")];
  to.forEach((el, i) => {
    const style = inlineStyle(from[i]);
    for (const a of ["class", "id", "role", "aria-labelledby", "aria-hidden", "style"]) el.removeAttribute(a);
    if (style) el.setAttribute("style", style);
  });
  const [, , w, h] = (svg.getAttribute("viewBox") ?? "0 0 0 0").split(/\s+/).map(Number);
  const width = w + PAD * 2;
  const height = h + PAD * 2;
  copy.setAttribute("viewBox", `${-PAD} ${-PAD} ${width} ${height}`);
  copy.setAttribute("width", String(width));
  copy.setAttribute("height", String(height));
  const bg = document.createElementNS(SVG_NS, "rect");
  for (const [k, v] of Object.entries({ x: -PAD, y: -PAD, width, height, fill: plainColor(background) })) bg.setAttribute(k, String(v));
  const desc = copy.querySelector("desc");
  (desc ?? copy.querySelector("title"))?.after(bg);
  if (!bg.parentNode) copy.prepend(bg);
  return `<?xml version="1.0" encoding="UTF-8"?>\n${new XMLSerializer().serializeToString(copy)}`;
}

/** Draws the SVG onto a canvas at twice its size, sharp enough for a slide or a retina screen. */
export async function svgToPng(svgText: string): Promise<Blob> {
  const url = URL.createObjectURL(new Blob([svgText], { type: "image/svg+xml" }));
  try {
    const img = new Image();
    img.decoding = "async";
    img.src = url;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalWidth * PNG_SCALE;
    canvas.height = img.naturalHeight * PNG_SCALE;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("No canvas");
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    return await new Promise<Blob>((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("No PNG"))), "image/png"));
  } finally {
    URL.revokeObjectURL(url);
  }
}

export function saveFile(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
