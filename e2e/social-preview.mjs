// Draws the repository's social preview (docs/images/social-preview.png, 1280×640) from the logo
// and the README's dark app graph, in the share cards' look. Run after `npm run site:shots -- --readme`.
// GitHub has no API for it: upload the file in the repository's Settings › Social preview.
// CHROME_PATH overrides the browser; otherwise the installed Chrome (or Edge) is used.
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const repo = resolve(fileURLToPath(new URL("..", import.meta.url)));
const shot = `data:image/png;base64,${readFileSync(join(repo, "docs", "images", "app-graph-dark.png")).toString("base64")}`;
const logo = readFileSync(join(repo, "public", "logo.svg"), "utf8").replace(/<title[\s\S]*?<\/title>/, "");
const github = `<svg viewBox="0 0 16 16" width="26" height="26" fill="currentColor" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z"/></svg>`;

const html = `<!doctype html><html><head><meta charset="utf-8"><style>
  * { box-sizing: border-box; margin: 0; }
  html, body { width: 1280px; height: 640px; overflow: hidden; }
  body {
    position: relative;
    background:
      radial-gradient(560px 400px at 10% 0%, oklch(0.45 0.15 350 / 0.55), transparent 70%),
      radial-gradient(620px 420px at 70% 0%, oklch(0.42 0.14 350 / 0.35), transparent 70%),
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
  .copy { position: absolute; left: 72px; top: 80px; width: 560px; }
  .tile { width: 96px; height: 96px; border-radius: 22px; box-shadow: 0 0 0 1px rgb(255 255 255 / 0.12), 0 18px 50px -14px rgb(255 79 163 / 0.55); overflow: hidden; }
  .tile svg { width: 100%; height: 100%; display: block; }
  h1 { margin-top: 36px; font-size: 96px; line-height: 1; font-weight: 700; letter-spacing: -0.035em; }
  .say { margin-top: 18px; font: 22px "Cascadia Code", "Cascadia Mono", Consolas, monospace; color: #b4bcc4; }
  .say b { color: #ff4fa3; font-weight: 600; }
  .sub { margin-top: 30px; font: 28px/1.32 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; color: #eef0f2; }
  .chips { margin-top: 30px; display: flex; gap: 12px; }
  .chips span { padding: 9px 18px; border: 1px solid rgb(255 255 255 / 0.18); border-radius: 999px; background: rgb(255 255 255 / 0.05);
    font: 600 18px "Segoe UI Variable Text", "Segoe UI", sans-serif; }
  .url { position: absolute; left: 72px; bottom: 44px; display: flex; align-items: center; gap: 12px;
    font: 21px "Cascadia Code", "Cascadia Mono", Consolas, monospace; color: #b4bcc4; }
  .shot { position: absolute; left: 606px; top: 62px; width: 900px; height: 562px;
    border: 1px solid rgb(255 255 255 / 0.16); border-radius: 14px;
    background: #1b1f23 url('${shot}') no-repeat 0 0 / 900px auto;
    box-shadow: 0 30px 80px -30px rgb(0 0 0 / 0.8), 0 0 0 1px rgb(0 0 0 / 0.4);
    transform: perspective(1600px) rotateY(-14deg) rotateZ(-2deg); transform-origin: left center; }
</style></head><body>
  <div class="copy">
    <div class="tile">${logo}</div>
    <h1>Quayside</h1>
    <p class="say">/ˈkiː.saɪd/ · <b>key-side</b></p>
    <p class="sub">A native desktop app for your containers.<br>No Docker Desktop required.</p>
    <div class="chips"><span>WSL Containers</span><span>Docker Engine</span><span>Podman</span></div>
  </div>
  <div class="shot"></div>
  <div class="url">${github}github.com/IEvangelist/quayside</div>
</body></html>`;

async function launch() {
  if (process.env.CHROME_PATH) return chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
  try {
    return await chromium.launch({ channel: "chrome", headless: true });
  } catch (error) {
    return chromium.launch({ channel: "msedge", headless: true }).catch(() => Promise.reject(error));
  }
}

const browser = await launch();
const page = await (await browser.newContext({ viewport: { width: 1280, height: 640 } })).newPage();
await page.setContent(html, { waitUntil: "load" });
await page.evaluate(() => document.fonts.ready);
const out = join(repo, "docs", "images", "social-preview.png");
writeFileSync(out, await page.screenshot({ type: "png" }));
await browser.close();
console.log(`Wrote ${out}. Upload it in the repository's Settings › Social preview.`);
