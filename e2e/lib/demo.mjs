// The demo build (dist-demo/, the real UI over mocked IPC) served on 127.0.0.1, a Chromium to drive
// it, and the axe check both run. Shared by the accessibility audit (e2e/a11y-demo.mjs) and the flow
// runner (e2e/flows.mjs).
import { AxeBuilder } from "@axe-core/playwright";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

export const repo = resolve(fileURLToPath(new URL("../..", import.meta.url)));
export const demoDist = join(repo, "dist-demo");

/**
 * axe over the page with WCAG 2.2 AA's rules. React Aria's hidden live region is left out: a button
 * that finishes a pending action and then goes away leaves its announcements pointing at its id for
 * 7 s after screen readers have read them, and axe would count each as an image without a name.
 */
export const axeFor = (page) => new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).exclude("[data-live-announcer]");

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".webp": "image/webp",
  ".json": "application/json",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".ttf": "font/ttf",
  ".wasm": "application/wasm",
  ".ico": "image/x-icon",
};

/**
 * Serves `dist` as a single-page app on 127.0.0.1 and a free port: unknown paths get index.html.
 * Returns the base URL (with a trailing slash) and a `close` that stops the server. Exits with a hint
 * when there's no build.
 */
export async function serveDemo(dist = demoDist) {
  if (!existsSync(join(dist, "index.html"))) {
    console.error(`No demo build at ${dist}. Run \`pnpm demo:build\` first, or pass --url.`);
    process.exit(1);
  }
  const server = createServer(async (req, res) => {
    const path = decodeURIComponent(new URL(req.url ?? "/", "http://x").pathname);
    let file = normalize(join(dist, path));
    if (!file.startsWith(dist + sep) && file !== dist) return void res.writeHead(403).end();
    if (path.endsWith("/") || !existsSync(file)) file = join(dist, "index.html");
    try {
      res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" }).end(await readFile(file));
    } catch {
      res.writeHead(404).end();
    }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { base: `http://127.0.0.1:${server.address().port}/`, close: () => new Promise((done) => server.close(done)) };
}

/**
 * The installed Edge, else Chrome, through Playwright's channels; CHROME_PATH picks a browser
 * binary instead. CI runners have both.
 */
export async function launchBrowser({ headed = false, slowMo } = {}) {
  const options = { headless: !headed, ...(slowMo ? { slowMo } : {}) };
  if (process.env.CHROME_PATH) return chromium.launch({ ...options, executablePath: process.env.CHROME_PATH });
  try {
    return await chromium.launch({ ...options, channel: "msedge" });
  } catch (error) {
    return chromium.launch({ ...options, channel: "chrome" }).catch(() => Promise.reject(error));
  }
}
