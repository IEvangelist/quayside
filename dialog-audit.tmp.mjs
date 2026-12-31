import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { readFileSync, existsSync, readdirSync } from "node:fs";
import { join, extname } from "node:path";
const repo = process.cwd(), dist = join(repo, "dist-demo");
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2", ".json": "application/json", ".png": "image/png", ".webp": "image/webp", ".wasm": "application/wasm" };
const srv = createServer((q, r) => { let p = join(dist, decodeURIComponent(q.url.split("?")[0])); if (!existsSync(p) || p.endsWith("\\") || p === dist) p = join(dist, "index.html"); r.setHeader("content-type", types[extname(p)] ?? "application/octet-stream"); r.end(readFileSync(p)); }).listen(5197);
const manifests = [join(repo, "website/shots.json"), ...readdirSync(join(repo, "website/shots")).map((f) => join(repo, "website/shots", f))];
const routes = [...new Set(manifests.flatMap((f) => JSON.parse(readFileSync(f, "utf8")).map((s) => s.route)).filter(Boolean))];
const browser = await chromium.launch({ channel: "msedge" });
const found = new Map();
let opened = 0;
const check = () => {
  const modal = document.querySelector(".modal"); if (!modal) return null;
  const title = modal.querySelector(".dialog-title, [slot=title], h2")?.textContent?.trim().slice(0, 60) ?? modal.querySelector("[role=dialog],[role=alertdialog]")?.getAttribute("aria-label") ?? "(untitled)";
  const p = []; const box = modal.getBoundingClientRect();
  const frame = (el) => el && (el.classList.contains("dialog") || ((el.localName === "form" || el.classList.contains("run-form")) && el.parentElement?.classList.contains("dialog")));
  if (modal.matches(".palette, .explorer-modal")) return null;
  for (const b of modal.querySelectorAll(".dialog-body")) if (!frame(b.parentElement)) p.push(`body is inside <${b.parentElement.localName} class="${b.parentElement.className}">, not the frame`);
  if (box.bottom > innerHeight + 1 || box.top < -1) p.push(`runs past the window (${Math.round(box.top)}..${Math.round(box.bottom)} of ${innerHeight})`);
  for (const el of [modal, ...modal.querySelectorAll("[role=dialog],[role=alertdialog], .dialog, .dialog > form")]) if (el.scrollHeight > el.clientHeight + 2 && getComputedStyle(el).overflowY !== "visible") p.push(`<${el.localName}.${[...el.classList].join(".")}> clips or scrolls ${el.scrollHeight - el.clientHeight}px itself`);
  const inside = (el) => { const r = el.getBoundingClientRect(); return r.height === 0 || (r.top >= box.top - 1 && r.bottom <= box.bottom + 1); };
  for (const b of modal.querySelectorAll(".dialog-actions button")) if (!inside(b)) p.push(`button "${b.textContent.trim()}" is outside the dialog`);
  if (!modal.querySelector(".dialog-body") && !modal.querySelector(".assist-body")) p.push("no .dialog-body");
  return { title, p };
};
for (const route of routes) {
  const ctx = await browser.newContext({ viewport: { width: 960, height: 640 } });
  await ctx.addInitScript(() => localStorage.setItem("quayside.lastEngineName", "WSL Containers"));
  const page = await ctx.newPage();
  const url = "http://localhost:5197/" + route.replace(/^\//, "");
  try {
    await page.goto(url, { waitUntil: "load" });
    await page.waitForSelector(".splash", { state: "detached", timeout: 15000 });
    await page.waitForFunction(() => (document.querySelector("main")?.innerText.trim().length ?? 0) > 0, null, { timeout: 15000 });
    await page.waitForTimeout(600);
    const names = await page.evaluate(() => [...new Set([...document.querySelectorAll("main button:not([disabled]), main [role=button]:not([aria-disabled=true])")].map((b) => (b.getAttribute("aria-label") || b.textContent).trim()).filter((n) => /(…|\.\.\.)$/.test(n)))].slice(0, 30));
    for (const name of names) {
      if (/^(Remove|Delete|Prune|Kill|Stop)/.test(name) && false) continue;
      await page.goto(url, { waitUntil: "load" }).catch(() => {});
      await page.waitForSelector(".splash", { state: "detached", timeout: 15000 }).catch(() => {});
      await page.waitForTimeout(500);
      const b = page.locator("main").getByRole("button", { name, exact: true }).first();
      if (!(await b.isVisible().catch(() => false))) continue;
      await b.click({ timeout: 3000 }).catch(() => {});
      await page.waitForTimeout(700);
      const r = await page.evaluate(check);
      if (!r) continue;
      opened++;
      const key = r.title;
      if (r.p.length && !found.has(key)) found.set(key, { route, button: name, problems: r.p });
      // look inside: switch to "More Options" etc. not attempted
    }
  } catch (e) { /* skip route */ }
  await ctx.close();
}
console.log(`routes ${routes.length}, dialogs opened ${opened}, with problems ${found.size}`);
for (const [k, v] of found) console.log(`- "${k}" via ${v.button} on ${v.route}\n    ${v.problems.join("\n    ")}`);
await browser.close(); srv.close();
