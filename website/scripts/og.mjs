// Draws a 1200x630 share card for every page (og:image and twitter:image), so a link to any page
// unfurls with its own headline, copy and screenshot. Cards are HTML in the site's own look,
// captured with the same browser the screenshots use. Called by build.mjs after prerendering.
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { lampSvg } from "../src/lamps.mjs";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(site, "..");
const pub = join(site, "public");
const cache = join(repo, "node_modules", ".cache", "quayside-og");
const W = 1200;
const H = 630;

const escape = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

function dataUrl(file) {
  const ext = file.split(".").pop();
  const type = { webp: "image/webp", png: "image/png", svg: "image/svg+xml" }[ext] ?? "application/octet-stream";
  return `data:${type};base64,${readFileSync(file).toString("base64")}`;
}

function shotUrl(id) {
  const shots = JSON.parse(readFileSync(join(site, "src", "generated", "shots.json"), "utf8"));
  const shot = id && shots[id];
  if (!shot) return null;
  const file = join(pub, shot.dark.split("?")[0]);
  return existsSync(file) ? dataUrl(file) : null;
}

/** An engine's inline mark from the app (art.tsx), with its --docker-* or --podman-* tokens resolved to their dark-surface values. */
function markSvg(kind) {
  const art = readFileSync(join(repo, "src", "components", "art.tsx"), "utf8");
  const m = new RegExp(`case "${kind}":[\\s\\S]*?(<svg[\\s\\S]*?<\\/svg>)`).exec(art);
  if (!m) return "";
  const tokens = readFileSync(join(repo, "src", "styles", "tokens.css"), "utf8");
  const dark = Object.fromEntries(
    [...tokens.matchAll(/--((?:docker|podman)-[\w-]+):\s*(?:light-dark\([^,]+,\s*([^)]+)\)|([^;]+));/g)].map((t) => [t[1], (t[2] ?? t[3]).trim()]),
  );
  return m[1]
    .replace(/var\(--((?:docker|podman)-[\w-]+)\)/g, (_, name) => dark[name] ?? "currentColor")
    .replace(/xmlns="[^"]*"/, "")
    .replace("<svg", '<svg xmlns="http://www.w3.org/2000/svg"')
    .replace(/width="100%"/, 'width="100%" height="100%"');
}

function engineLogo(kind) {
  if (kind === "docker") return `<span class="logo">${markSvg(kind)}</span>`;
  if (kind === "podman") return `<span class="logo tile">${markSvg(kind)}</span>`;
  const file = join(pub, "brands", { wslc: "wsl.png", apple: "apple-container.png" }[kind]);
  return `<span class="logo${kind === "wslc" ? " tile" : ""}"><img src="${dataUrl(file)}" alt=""></span>`;
}

const mark = () => readFileSync(join(repo, "public", "logo.svg"), "utf8").replace(/<title[\s\S]*?<\/title>/, "");

const css = `
  * { box-sizing: border-box; margin: 0; }
  html, body { width: ${W}px; height: ${H}px; overflow: hidden; }
  body {
    position: relative;
    background:
      radial-gradient(520px 380px at 8% 0%, oklch(0.45 0.15 350 / 0.55), transparent 70%),
      radial-gradient(520px 360px at 100% 100%, oklch(0.52 0.1 195 / 0.35), transparent 70%),
      #121417;
    color: #eef0f2;
    font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif;
    -webkit-font-smoothing: antialiased;
  }
  body::before {
    content: ""; position: absolute; inset: 0;
    background: radial-gradient(circle, rgb(255 255 255 / 0.09) 1px, transparent 1.5px) 0 0 / 26px 26px;
    mask-image: radial-gradient(70% 80% at 30% 40%, #000, transparent 80%);
  }
  .copy { position: absolute; left: 72px; top: 64px; bottom: 60px; width: 560px; display: flex; flex-direction: column; }
  .brand { display: flex; align-items: center; gap: 14px; font-size: 28px; font-weight: 650; letter-spacing: -0.01em; }
  .brand svg { width: 44px; height: 44px; filter: drop-shadow(0 6px 16px rgb(255 79 163 / 0.35)); }
  .brand .where { color: #939da7; font-weight: 500; }
  h1 { margin-top: auto; font-size: 60px; line-height: 1.04; font-weight: 700; letter-spacing: -0.032em; text-wrap: balance; }
  p.sub { margin-top: 22px; font-size: 25px; line-height: 1.38; color: #b4bcc4; font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; text-wrap: pretty;
    display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .url { margin-top: 30px; font-size: 19px; color: #939da7; font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; display: flex; align-items: center; gap: 10px; }
  .url::before { content: ""; width: 26px; height: 4px; border-radius: 2px; background: linear-gradient(to right, #ff4fa3, #55e6e6); }
  .shot {
    position: absolute; left: 676px; top: 92px; width: 640px; height: 600px;
    border: 1px solid rgb(255 255 255 / 0.14); border-radius: 14px;
    background-color: #1b1f23; background-repeat: no-repeat; background-size: 1180px auto; background-position: -236px 0;
    box-shadow: 0 30px 80px -30px rgb(0 0 0 / 0.8), 0 0 0 1px rgb(0 0 0 / 0.4);
    mask-image: linear-gradient(to right, #000 55%, transparent 96%), linear-gradient(to bottom, #000 62%, transparent 96%);
    mask-composite: intersect;
  }

  /* Landing: the headline over the full app window, which runs off the bottom-right corner. */
  .card-landing .copy { width: 760px; bottom: auto; }
  .card-landing h1 { margin-top: 74px; font-size: 76px; line-height: 1; }
  .card-landing p.sub { width: 470px; font-size: 24px; margin-top: 20px; }
  .card-landing .shot { left: 560px; top: 300px; width: 760px; height: 420px; background-size: 1040px auto; background-position: 0 0;
    transform: rotate(-3deg); transform-origin: top left; }
  .card-landing .url { position: absolute; left: 72px; bottom: 56px; }

  /* Compatibility: one row per engine with its verified count and the mix of statuses. */
  .engines { position: absolute; left: 676px; right: 64px; top: 104px; display: grid; gap: 12px; }
  .engine { display: grid; grid-template-columns: 52px 1fr auto; align-items: center; gap: 6px 18px; padding: 14px 22px;
    border: 1px solid rgb(255 255 255 / 0.12); border-radius: 14px; background: rgb(255 255 255 / 0.04); }
  .logo { width: 52px; height: 52px; display: grid; place-items: center; grid-row: span 2; border-radius: 22%; overflow: hidden; }
  .logo.tile { padding: 12%; background: #22272c; box-shadow: inset 0 0 0 1px #2c3238; }
  .logo img, .logo svg { width: 100%; height: auto; max-height: 100%; }
  .engine .name { font-size: 24px; font-weight: 650; }
  .engine .count { grid-row: span 2; text-align: right; font-size: 44px; font-weight: 700; letter-spacing: -0.02em; line-height: 1; }
  .engine .count small { display: block; font-size: 16px; font-weight: 500; color: #939da7; letter-spacing: 0; margin-top: 4px; }
  .bar { display: flex; height: 8px; border-radius: 4px; overflow: hidden; gap: 2px; }
  .bar i { display: block; height: 100%; }
  .ok { background: #4fc483; } .built { background: #6eaaf2; } .no { background: #f2706f; } .rest { background: #3d454d; }
  .legend { position: absolute; left: 676px; top: 540px; display: flex; gap: 22px; font: 17px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #b4bcc4; }
  .legend span { display: inline-flex; align-items: center; gap: 8px; }
  .legend .ok-l svg { color: #4fc483; } .legend .built-l svg { color: #6eaaf2; } .legend .no-l svg { color: #f2706f; }

  /* Keyboard shortcuts: the palette's keys, large, with a few more below. */
  .keys { position: absolute; left: 690px; top: 120px; right: 64px; }
  .big { display: flex; gap: 18px; align-items: center; }
  kbd { display: inline-grid; place-items: center; min-width: 64px; height: 64px; padding: 0 18px; border-radius: 12px;
    background: linear-gradient(#2a2f35, #1e2328); border: 1px solid rgb(255 255 255 / 0.16); border-bottom-width: 5px;
    font: 600 26px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #eef0f2; }
  .big kbd { min-width: 150px; height: 150px; font-size: 56px; border-radius: 22px; border-bottom-width: 9px; }
  .big kbd:last-child { border-color: #ff4fa3; box-shadow: 0 0 0 1px #ff4fa3, 0 18px 40px -16px rgb(255 79 163 / 0.6); }
  .big .plus { font-size: 44px; color: #939da7; }
  .big-label { margin-top: 18px; font: 22px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #b4bcc4; }
  .list { margin-top: 38px; display: grid; gap: 14px; }
  .list div { display: flex; align-items: center; gap: 14px; font: 20px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #b4bcc4; }
  .list kbd { min-width: 40px; height: 38px; padding: 0 10px; font-size: 16px; border-radius: 8px; border-bottom-width: 3px; }
  .list .k { display: flex; gap: 6px; min-width: 180px; }

  /* Introduction: the mark in the middle, wired to the engines it runs on. */
  .hub { position: absolute; left: 640px; top: 0; width: 560px; height: 630px; }
  .hub svg.wires { position: absolute; inset: 0; }
  .hub .core { position: absolute; left: 196px; top: 218px; width: 190px; height: 190px; border-radius: 44px;
    box-shadow: 0 0 0 1px rgb(255 255 255 / 0.12), 0 30px 80px -20px rgb(255 79 163 / 0.55), 0 0 120px -10px rgb(85 230 230 / 0.25); }
  .hub .core svg { width: 100%; height: 100%; display: block; }
  .chip { position: absolute; display: flex; align-items: center; gap: 14px; padding: 14px 22px 14px 16px; border-radius: 16px;
    border: 1px solid rgb(255 255 255 / 0.14); background: rgb(27 31 35 / 0.92); box-shadow: 0 20px 40px -20px rgb(0 0 0 / 0.7);
    font: 600 22px "Segoe UI Variable Text", "Segoe UI", sans-serif; white-space: nowrap; }
  .chip .logo { width: 40px; height: 40px; grid-row: auto; }

  /* Release notes: the version, large, beside the update dialog. */
  .card-release h1 { font-size: 50px; }
  .notes { position: absolute; left: 676px; right: 60px; top: 120px; display: grid; gap: 14px; padding: 0; list-style: none; }
  .notes li { display: flex; gap: 14px; padding: 18px 22px; border: 1px solid rgb(255 255 255 / 0.12); border-radius: 14px; background: rgb(255 255 255 / 0.04);
    font: 21px/1.35 "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #dfe3e7; }
  .notes svg { flex: none; color: #4fc483; margin-top: 2px; }
  .card-release .date { margin-top: 14px; font: 21px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #55e6e6; }

  /* Pages without a screenshot: a terminal with the page's own commands. */
  .term { position: absolute; left: 676px; top: 120px; width: 600px; height: 420px; border-radius: 14px; overflow: hidden;
    border: 1px solid rgb(255 255 255 / 0.14); background: #0c0e10;
    box-shadow: 0 30px 80px -30px rgb(0 0 0 / 0.8), 0 0 80px -30px rgb(85 230 230 / 0.25);
    mask-image: linear-gradient(to right, #000 70%, transparent 98%); }
  .term .bar-t { display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 18px; background: #1b1f23; border-bottom: 1px solid rgb(255 255 255 / 0.08);
    font: 16px "Segoe UI Variable Text", "Segoe UI", sans-serif; color: #939da7; }
  .term .bar-t i { width: 12px; height: 12px; border-radius: 50%; background: #3d454d; }
  .term .bar-t span { margin-left: 10px; }
  .term pre { margin: 0; padding: 24px 26px; display: grid; gap: 12px; font: 21px/1.3 "Cascadia Code", "Cascadia Mono", Consolas, monospace; color: #dfe3e7; white-space: pre; }
  .term b { font-weight: 600; color: #ff4fa3; }
  .term u { display: inline-block; width: 12px; height: 24px; vertical-align: -4px; background: #55e6e6; text-decoration: none; }
`;

function cardHtml(share) {
  const c = share.card;
  const area = c.kind === "landing" ? null : (c.area ?? (share.path.startsWith("/docs/") ? "docs" : null));
  const brand = `<div class="brand">${mark()}<span>Quayside${area ? ` <span class="where">${escape(area)} · ${escape(c.section)}</span>` : ""}</span></div>`;
  const url = `<div class="url">ievangelist.github.io/quayside${escape(share.path === "/" ? "" : share.path)}</div>`;
  const shot = (id) => {
    const src = shotUrl(id);
    return src ? `<div class="shot" style="background-image:url('${src}')"></div>` : "";
  };
  let body = "";
  if (c.kind === "landing") {
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1><p class="sub">${escape(c.sub)}</p></div>${shot(c.shot)}${url}`;
  } else if (c.kind === "hub") {
    const spots = [
      { x: -16, y: 92, cx: 120, cy: 125 },
      { x: 282, y: 92, cx: 400, cy: 125 },
      { x: -16, y: 470, cx: 120, cy: 503 },
      { x: 282, y: 470, cx: 400, cy: 503 },
    ];
    const core = { x: 291, y: 313 };
    const wires = spots
      .map((s) => `<path d="M${s.cx} ${s.cy} C ${s.cx} ${(s.cy + core.y) / 2}, ${core.x} ${(s.cy + core.y) / 2}, ${core.x} ${core.y}" />`)
      .join("");
    const chips = c.engines
      .map((e, i) => `<div class="chip" style="left:${spots[i].x}px;top:${spots[i].y}px">${engineLogo(e.kind)}<span>${escape(e.name)}</span></div>`)
      .join("");
    const svg = `<svg class="wires" viewBox="0 0 560 630" fill="none"><defs><linearGradient id="w" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#55e6e6" stop-opacity="0.7"/><stop offset="1" stop-color="#ff4fa3" stop-opacity="0.9"/></linearGradient></defs><g stroke="url(#w)" stroke-width="3" stroke-dasharray="2 9" stroke-linecap="round">${wires}</g></svg>`;
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1><p class="sub">${escape(c.sub)}</p>${url}</div><div class="hub">${svg}<div class="core">${mark()}</div>${chips}</div>`;
  } else if (c.kind === "engines") {
    const rows = c.tallies
      .map((t) => {
        const pct = (n) => `${(n / t.total) * 100}%`;
        const rest = t.total - t.verified - t.built - t.no;
        return `<div class="engine">${engineLogo(t.kind)}<span class="name">${escape(t.name)}</span><span class="count">${t.verified}<small>of ${t.total} verified</small></span><span class="bar"><i class="ok" style="width:${pct(t.verified)}"></i><i class="built" style="width:${pct(t.built)}"></i><i class="no" style="width:${pct(t.no)}"></i><i class="rest" style="width:${pct(rest)}"></i></span></div>`;
      })
      .join("");
    const legend = `<div class="legend"><span class="ok-l">${lampSvg("yes", 18)}Verified</span><span class="built-l">${lampSvg("built", 18)}Built</span><span class="no-l">${lampSvg("no", 18)}Not supported</span></div>`;
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1><p class="sub">${escape(c.sub)}</p>${url}</div><div class="engines">${rows}</div>${legend}`;
  } else if (c.kind === "keys") {
    const palette = c.keys.find((k) => k.keys.join("+") === "Ctrl+K") ?? c.keys[0];
    const big = palette.keys.map((k) => `<kbd>${escape(k)}</kbd>`).join('<span class="plus">+</span>');
    const list = c.keys
      .filter((k) => k !== palette)
      .slice(0, 4)
      .map((k) => `<div><span class="k">${k.keys.map((x) => `<kbd>${escape(x)}</kbd>`).join("")}</span>${escape(k.label)}</div>`)
      .join("");
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1><p class="sub">${escape(c.sub)}</p>${url}</div><div class="keys"><div class="big">${big}</div><p class="big-label">${escape(palette.label)}</p><div class="list">${list}</div></div>`;
  } else if (c.kind === "release") {
    const notes = c.notes.map((n) => `<li>${lampSvg("yes", 22)}<span>${escape(n)}</span></li>`).join("");
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1>${c.date ? `<p class="date">Released ${escape(c.date)}</p>` : ""}<p class="sub">${escape(c.sub)}</p>${url}</div><ul class="notes">${notes}</ul>`;
  } else {
    const terminal = (cmds) =>
      `<div class="term"><div class="bar-t"><i></i><i></i><i></i><span>PowerShell</span></div><pre>${cmds
        .map((x) => `<div><b>PS&gt;</b> ${escape(x)}</div>`)
        .join("")}<div><b>PS&gt;</b> <u></u></div></pre></div>`;
    const art = c.shot ? shot(c.shot) : c.commands?.length ? terminal(c.commands) : "";
    body = `<div class="copy">${brand}<h1>${escape(c.headline)}</h1><p class="sub">${escape(c.sub)}</p>${url}</div>${art}`;
  }
  return `<!doctype html><html><head><meta charset="utf-8"><style>${css}</style></head><body class="card-${c.kind}">${body}</body></html>`;
}

export async function launch() {
  const options = process.env.CHROME_PATH ? [{ executablePath: process.env.CHROME_PATH }] : [{ channel: "chrome" }, { channel: "msedge" }, {}];
  for (const o of options) {
    try {
      return await chromium.launch(o);
    } catch {
      // Try the next browser.
    }
  }
  return null;
}

/**
 * Writes og/<image> into outDir for every share. Without a browser, every card falls back to the repo's social preview.
 * Cards are cached by their HTML in node_modules/.cache, so a rebuild only draws the cards that changed.
 */
export async function renderCards(shares, outDir, browser) {
  const dir = join(outDir, "og");
  mkdirSync(dir, { recursive: true });
  if (!browser) {
    console.warn("og: no Chrome or Edge found; every share card falls back to social-preview.png.");
    for (const s of shares) copyFileSync(join(repo, "docs", "images", "social-preview.png"), join(dir, s.image));
    return;
  }
  mkdirSync(cache, { recursive: true });
  const used = new Set();
  const queue = [];
  for (const s of shares) {
    const html = cardHtml(s);
    // Kept beside the cache for debugging a card; only the PNGs ship.
    const source = join(cache, s.image.replace(/\.png$/, ".html"));
    writeFileSync(source, html);
    used.add(source);
    const cached = join(cache, `${createHash("sha256").update(html).digest("hex").slice(0, 32)}.png`);
    used.add(cached);
    if (existsSync(cached)) copyFileSync(cached, join(dir, s.image));
    else queue.push({ s, html, cached });
  }
  const drawn = queue.length;
  // Chromium captures one screenshot at a time, but a few pages keep it busy while others load.
  const context = await browser.newContext({ viewport: { width: W, height: H }, deviceScaleFactor: 1 });
  const worker = async () => {
    const page = await context.newPage();
    for (let job = queue.shift(); job; job = queue.shift()) {
      await page.setContent(job.html, { waitUntil: "load" });
      await page.evaluate(() => document.fonts.ready);
      await page.screenshot({ path: join(dir, job.s.image), type: "png" });
      copyFileSync(join(dir, job.s.image), job.cached);
    }
  };
  await Promise.all(Array.from({ length: Math.min(4, drawn) }, worker));
  await browser.close();
  for (const f of readdirSync(cache)) if (!used.has(join(cache, f))) rmSync(join(cache, f));
  console.log(`og: drew ${drawn} share cards, reused ${shares.length - drawn}.`);
}
