// Captures every panel of the demo build (dist-demo/) for the docs website, in light and dark.
// Usage: pnpm demo:build && pnpm site:shots [-- --only containers,images] [-- --readme] [-- --force]
// Reads website/shots.json; writes website/public/shots/<id>-<theme>.webp and index.json.
// A shot is skipped when its file exists and its fingerprint (the demo build, this script and its
// manifest entry) matches the one recorded in fingerprints.json; --force recaptures everything.
// CHROME_PATH overrides the browser; otherwise the installed Chrome (or Edge) is used.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { extname, join, normalize, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { loadShots } from "../website/scripts/shot-manifest.mjs";

const repo = resolve(fileURLToPath(new URL("..", import.meta.url)));
const dist = join(repo, "dist-demo");
const manifestPath = join(repo, "website", "shots.json");
const outDir = join(repo, "website", "public", "shots");
const fingerprintsPath = join(outDir, "fingerprints.json");

const argv = process.argv.slice(2);
const flag = (name) => {
  const i = argv.indexOf(`--${name}`);
  if (i === -1) return argv.find((a) => a.startsWith(`--${name}=`))?.split("=")[1];
  return argv[i + 1];
};
const only = flag("only")?.split(",").map((s) => s.trim()).filter(Boolean);
const verbose = argv.includes("--verbose");
// Also keeps PNGs in e2e/_shots (ignored by git), handy for reviewing captures.
const keepPng = argv.includes("--png");
// Writes the README's light and dark pairs to docs/images from the same captures, at 1800×1125.
// Alone, it captures only the shots the README uses.
const readme = argv.includes("--readme");
// PNG and README outputs aren't fingerprinted, so asking for them captures every selected shot.
const force = argv.includes("--force") || keepPng || readme;
/** Docs shot id → README image name (docs/images/<name>-<theme>.png). */
const README_IMAGES = {
  containers: "containers",
  "engines-at-a-glance": "engines",
  "app-graph": "app-graph",
  "container-logs": "logs",
  networks: "networks",
  "network-trace": "trace",
  "image-layers": "layers",
  security: "security",
  "image-updates-tab": "updates",
  ai: "ai",
  "sandbox-recorder": "sandboxes",
  "kube-browser": "kubernetes",
  "extensions-view": "extensions",
  "settings-appearance": "appearance",
  "settings-labs": "labs",
};

if (!existsSync(join(dist, "index.html"))) {
  console.error(`No demo build at ${dist}. Run \`pnpm demo:build\` first.`);
  process.exit(1);
}

/** `prefs` is merged into the app's saved preferences, such as `{ "palette": "harbor" }`.
 * @type {{id: string, alt: string, route: string, steps?: object[], width?: number, height?: number, theme?: "both"|"light"|"dark", settle?: number, toasts?: boolean, prefs?: object}[]} */
const manifest = loadShots(manifestPath);
const ids = new Set();
for (const shot of manifest) {
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(shot.id)) throw new Error(`Shot id "${shot.id}" must be kebab-case`);
  if (ids.has(shot.id)) throw new Error(`Shot id "${shot.id}" appears twice`);
  ids.add(shot.id);
}
if (only) {
  const unknown = only.filter((id) => !ids.has(id));
  if (unknown.length) {
    console.error(`Unknown shot ids: ${unknown.join(", ")}`);
    process.exit(1);
  }
}
const shots = only ? manifest.filter((s) => only.includes(s.id)) : readme ? manifest.filter((s) => s.id in README_IMAGES) : manifest;

// ───────────── Fingerprints ─────────────

/** Every file of the demo build and this script: any change to the UI or the capture recaptures. */
function inputsHash() {
  const hash = createHash("sha256");
  const walk = (dir) =>
    readdirSync(dir, { withFileTypes: true })
      .sort((a, b) => (a.name < b.name ? -1 : 1))
      .flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]));
  for (const file of walk(dist)) hash.update(relative(dist, file).replaceAll(sep, "/")).update("\0").update(readFileSync(file)).update("\0");
  hash.update(readFileSync(fileURLToPath(import.meta.url)));
  return hash.digest("hex");
}
const inputs = inputsHash();
const fingerprint = (shot, theme) => createHash("sha256").update(inputs).update(JSON.stringify(shot)).update(theme).digest("hex");

function readFingerprints() {
  try {
    return JSON.parse(readFileSync(fingerprintsPath, "utf8"));
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    return {};
  }
}

const recorded = readFingerprints();

const themesOf = (s) => (!s.theme || s.theme === "both" ? ["light", "dark"] : [s.theme]);
const jobs = shots.flatMap((shot) => themesOf(shot).map((theme) => ({ shot, theme, key: `${shot.id}-${theme}`, print: fingerprint(shot, theme) })));
const pending = force ? jobs : jobs.filter((j) => recorded[j.key] !== j.print || !existsSync(join(outDir, `${j.key}.webp`)));

function writeIndex() {
  const index = manifest
    .filter((s) => themesOf(s).every((t) => existsSync(join(outDir, `${s.id}-${t}.webp`))))
    .map((s) => ({ id: s.id, alt: s.alt, width: s.width ?? 1280, height: s.height ?? 800, ...(s.theme && s.theme !== "both" ? { themes: [s.theme] } : {}) }));
  writeFileSync(join(outDir, "index.json"), `${JSON.stringify(index, null, 2)}\n`);
}

mkdirSync(outDir, { recursive: true });
if (pending.length < jobs.length) console.log(`  ${jobs.length - pending.length} of ${jobs.length} captures unchanged, reusing them (--force recaptures).`);
if (!pending.length) {
  writeIndex();
  process.exit(0);
}

// ───────────── A tiny static server for the SPA ─────────────

const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".webp": "image/webp", ".json": "application/json", ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf", ".wasm": "application/wasm", ".ico": "image/x-icon" };
const server = createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url ?? "/", "http://x").pathname);
  let file = normalize(join(dist, path));
  if (!file.startsWith(dist + sep) && file !== dist) {
    res.writeHead(403).end();
    return;
  }
  if (path.endsWith("/") || !existsSync(file)) file = join(dist, "index.html");
  try {
    const body = await readFile(file);
    res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}/`;

// ───────────── Browser ─────────────

// Headless Chromium hides scrollbars by default. The app draws its own, and without them a dialog
// whose body scrolls looks cut off with nothing to say there's more.
const SHOW_SCROLLBARS = { headless: true, ignoreDefaultArgs: ["--hide-scrollbars"] };
async function launch() {
  if (process.env.CHROME_PATH) return chromium.launch({ executablePath: process.env.CHROME_PATH, ...SHOW_SCROLLBARS });
  try {
    return await chromium.launch({ channel: "chrome", ...SHOW_SCROLLBARS });
  } catch (error) {
    // Windows machines without Chrome still have Edge, which renders the same.
    return chromium.launch({ channel: "msedge", ...SHOW_SCROLLBARS }).catch(() => Promise.reject(error));
  }
}
const browser = await launch();

const STILL = `
  *, *::before, *::after {
    animation-duration: 1ms !important;
    animation-delay: 0s !important;
    animation-iteration-count: 1 !important;
    transition-duration: 1ms !important;
    transition-delay: 0s !important;
    caret-color: transparent !important;
    scroll-behavior: auto !important;
  }
  ::view-transition-group(*), ::view-transition-old(*), ::view-transition-new(*) { animation: none !important; }
  /* A 1ms duration makes every property transition, and the context menu measures its anchor
     before the anchor has moved to the pointer, so the menu would open in the window's corner. */
  .context-anchor { transition: none !important; }
`;
const NO_TOASTS = `.toast-region { display: none !important; }`;

const converter = await (await browser.newContext()).newPage();
async function toWebp(png) {
  const dataUrl = await converter.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    canvas.getContext("2d").drawImage(img, 0, 0);
    return canvas.toDataURL("image/webp", 0.86);
  }, png.toString("base64"));
  return Buffer.from(dataUrl.slice(dataUrl.indexOf(",") + 1), "base64");
}

/** A 1280×800 capture at 2× scaled to the README's 1800×1125. */
async function toReadmePng(png) {
  const dataUrl = await converter.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = 1800;
    canvas.height = 1125;
    const ctx = canvas.getContext("2d");
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/png");
  }, png.toString("base64"));
  return Buffer.from(dataUrl.slice(dataUrl.indexOf(",") + 1), "base64");
}

const asName = (name) => (typeof name === "string" && name.length > 2 && name.startsWith("/") && name.lastIndexOf("/") > 0 ? new RegExp(name.slice(1, name.lastIndexOf("/")), name.slice(name.lastIndexOf("/") + 1)) : name);

function locate(page, target) {
  if (typeof target === "string") return page.locator(target).first();
  let loc = target.role ? page.getByRole(target.role, { name: asName(target.name), exact: target.exact }) : target.text ? page.getByText(asName(target.text), { exact: target.exact }) : target.label ? page.getByLabel(asName(target.label), { exact: target.exact }) : page.locator(target.selector);
  if (target.within) loc = page.locator(target.within).locator(loc);
  return target.nth === "last" ? loc.last() : target.nth != null ? loc.nth(target.nth) : loc.first();
}

async function runStep(page, step) {
  if ("press" in step) await page.keyboard.press(step.press);
  else if ("type" in step) await page.keyboard.type(step.type, { delay: 15 });
  else if ("click" in step) await locate(page, step.click).click({ button: step.button, timeout: 8_000 });
  else if ("hover" in step) await locate(page, step.hover).hover({ timeout: 8_000 });
  else if ("fill" in step) await locate(page, step.fill).fill(step.fill.value, { timeout: 8_000 });
  else if ("wait" in step) await page.waitForTimeout(step.wait);
  else if ("waitFor" in step) await page.waitForSelector(step.waitFor, { state: "visible", timeout: 10_000 });
  else if ("go" in step) {
    // Replaces the current entry, so the title bar's Back stays disabled the way it is on launch.
    await page.evaluate((hash) => location.replace(hash), step.go);
    await page.waitForTimeout(150);
  } else if ("scroll" in step) await page.locator(step.scroll.selector).first().evaluate((el, top) => el.scrollTo({ top }), step.scroll.top ?? 0);
  else throw new Error(`Unknown step ${JSON.stringify(step)}`);
}

// The app's route Suspense renders nothing while a page's chunk loads, and under several
// concurrent captures that can outlast the settle time: wait for the view to show text, and
// fail rather than save a blank screenshot.
async function viewRendered(page) {
  const ok = await page
    .waitForFunction(() => (document.querySelector("main")?.innerText.trim().length ?? 0) > 0, null, { timeout: 20_000 })
    .then(() => true, () => false);
  if (!ok) throw new Error("the view never rendered (main stayed empty)");
  await page.waitForFunction(() => !document.querySelector("main .skeleton"), null, { timeout: 5_000 }).catch(() => undefined);
}

async function capture(shot, theme) {
  const width = shot.width ?? 1280;
  const height = shot.height ?? 800;
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, reducedMotion: "reduce", colorScheme: theme, locale: "en-US", timezoneId: "America/Chicago" });
  await context.addInitScript(
    ({ theme, css, prefs }) => {
      localStorage.setItem("quayside.preferences.v1", JSON.stringify({ theme, motion: "reduced", ...prefs }));
      localStorage.setItem("quayside.lastEngineName", "WSL Containers");
      const style = () => {
        const el = document.createElement("style");
        el.dataset.shots = "";
        el.textContent = css;
        document.head.append(el);
      };
      if (document.head) style();
      else document.addEventListener("DOMContentLoaded", style, { once: true });
    },
    { theme, css: STILL + (shot.toasts ? "" : NO_TOASTS), prefs: shot.prefs ?? {} },
  );
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  page.on("console", (m) => {
    const missing = /^\[demo\] No fixture for "([^"]+)"/.exec(m.text());
    if (missing) unhandled.add(missing[1]);
    if (verbose && (m.type() === "error" || m.type() === "warning")) console.log(`    [${m.type()}] ${m.text()}`);
  });
  try {
    await page.goto(new URL(shot.route.replace(/^\//, ""), base).href, { waitUntil: "load" });
    await page.waitForSelector(".splash", { state: "detached", timeout: 15_000 });
    await viewRendered(page);
    await page.waitForTimeout(400);
    for (const step of shot.steps ?? []) await runStep(page, step);
    await viewRendered(page);
    await page.waitForTimeout(shot.settle ?? 700);
    await page.evaluate(() => document.fonts.ready);
    if (await page.locator(".crash-details").count()) problems.push("the view crashed");
    // A dialog whose body scrolls shows only part of itself; listed at the end, so the shot can
    // be made taller or scrolled to what it's about.
    const hidden = await page.evaluate(() => {
      const body = document.querySelector(".modal .dialog-body");
      return body ? Math.max(0, body.scrollHeight - body.clientHeight) : 0;
    });
    if (hidden > 24) clipped.push(`${shot.id}-${theme}: ${hidden}px of the dialog's body is out of view`);
    const png = await page.screenshot({ type: "png" });
    writeFileSync(join(outDir, `${shot.id}-${theme}.webp`), await toWebp(png));
    if (keepPng) {
      mkdirSync(join(repo, "e2e", "_shots"), { recursive: true });
      writeFileSync(join(repo, "e2e", "_shots", `${shot.id}-${theme}.png`), png);
    }
    if (readme && README_IMAGES[shot.id]) {
      if ((shot.width ?? 1280) * 10 !== (shot.height ?? 800) * 16) throw new Error("README images are 16:10");
      writeFileSync(join(repo, "docs", "images", `${README_IMAGES[shot.id]}-${theme}.png`), await toReadmePng(png));
    }
    if (problems.length) throw new Error(problems.join("; "));
  } finally {
    await context.close();
  }
}

const failures = [];
const clipped = [];
const unhandled = new Set();
const started = Date.now();
// Each capture has its own browser context, so several run at once (SHOTS_CONCURRENCY, default 4).
const concurrency = Math.max(1, Number(process.env.SHOTS_CONCURRENCY) || 4);
const queue = [...pending];
async function worker() {
  for (let job = queue.shift(); job; job = queue.shift()) {
    const { shot, theme, key, print } = job;
    const t = Date.now();
    // Dropped first, so a failed capture never keeps an old fingerprint beside a half-written file.
    delete recorded[key];
    try {
      // One retry: late in a long run a page can be slow enough to time out once.
      await capture(shot, theme).catch(() => capture(shot, theme));
      recorded[key] = print;
      console.log(`  ✓ ${key} (${Date.now() - t} ms)`);
    } catch (error) {
      failures.push({ id: key, error: String(error?.message ?? error).split("\n")[0] });
      console.log(`  ✗ ${key}: ${failures.at(-1).error}`);
    }
  }
}
await Promise.all(Array.from({ length: Math.min(concurrency, pending.length) }, worker));

writeIndex();
writeFileSync(fingerprintsPath, `${JSON.stringify(recorded, null, 2)}\n`);

await browser.close();
server.close();
if (unhandled.size) console.warn(`\nCommands with no demo fixture (answered null): ${[...unhandled].join(", ")}`);
if (clipped.length) console.warn(`\nDialogs that scroll in their screenshot:\n${clipped.sort().map((c) => `  - ${c}`).join("\n")}`);
console.log(`\n${pending.length} captures in ${((Date.now() - started) / 1000).toFixed(0)} s → ${outDir}`);
if (failures.length) {
  console.error(`\n${failures.length} capture${failures.length === 1 ? "" : "s"} failed:\n${failures.map((f) => `  - ${f.id}: ${f.error}`).join("\n")}`);
  process.exit(1);
}
