import { chromium } from "playwright-core";
const out = process.argv[2];
const browser = await chromium.connectOverCDP("http://127.0.0.1:9333");
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().includes("localhost:1420"));
const t = (ms) => page.waitForTimeout(ms);
const hash = await page.evaluate(() => location.hash);
page.on("pageerror", (e) => console.log("PAGEERROR:", e.message));
await page.reload();
await t(3500);
const routes = {
  containers: "#/containers",
  container: "#/containers/6a72024b5333",
  images: "#/images",
  image: "#/images/mcr.microsoft.com%2Faspire%2Fdashboard%3Alatest",
  volumes: "#/volumes",
  volume: "#/volumes/berth-detail-vol",
  networks: "#/networks",
  network: "#/networks/bridge",
  storage: "#/storage",
  diagnostics: "#/diagnostics",
  settings: "#/settings",
};
const collapsed0 = await page.evaluate(() => document.querySelector(".shell")?.getAttribute("data-sidebar") ?? document.documentElement.dataset.sidebar);
console.log("viewport", JSON.stringify(page.viewportSize() ?? (await page.evaluate(() => ({ w: innerWidth, h: innerHeight })))), "sidebar attr", collapsed0);
const metrics = [];
for (const mode of ["expanded", "collapsed"]) {
  for (const [name, h] of Object.entries(routes)) {
    await page.evaluate((x) => (location.hash = x), h);
    await t(1600);
    const m = await page.evaluate(() => {
      const main = document.querySelector(".main");
      const pageEl = main?.querySelector(".page");
      const mr = main?.getBoundingClientRect();
      const pr = pageEl?.getBoundingClientRect();
      const cs = pageEl ? getComputedStyle(pageEl) : null;
      const widest = [...(pageEl?.querySelectorAll(":scope > *") ?? [])].reduce((w, el) => Math.max(w, el.getBoundingClientRect().width), 0);
      const overflowX = main ? main.scrollWidth > main.clientWidth + 1 : false;
      const acts = document.querySelector(".header-actions, .detail-actions"); const kids = acts ? [...acts.children].filter((c) => c.getBoundingClientRect().width > 0).map((c) => c.getBoundingClientRect()) : []; const gaps = kids.slice(1).map((r, i) => Math.round(r.left - kids[i].right)); const settings = document.querySelector(".settings-sections")?.getBoundingClientRect(); return { main: Math.round(mr?.width ?? 0), page: Math.round(pr?.width ?? 0), widestChild: Math.round(widest), overflowX, actionGaps: gaps.join(","), settingsW: settings ? Math.round(settings.width) : "" };
    });
    metrics.push({ mode, name, ...m });
    await page.screenshot({ path: `${out}/lay-${mode}-${name}.png` });
  }
  if (mode === "expanded") {
    await page.keyboard.press("Control+b");
    await t(700);
  }
}
await page.keyboard.press("Control+b");
await t(500);
console.table(metrics);
await page.evaluate((x) => (location.hash = x), hash);
await browser.close();

