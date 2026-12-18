// Runs axe (WCAG 2.2 AA) against every route of the running Quayside app in light and dark themes.
// Usage: node e2e/a11y.mjs   (requires the app running with --remote-debugging-port=9333)
import { AxeBuilder } from "@axe-core/playwright";
import { chromium } from "playwright-core";

const browser = await chromium.connectOverCDP("http://127.0.0.1:9333");
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().includes("localhost:1420"));
if (!page) throw new Error("Quayside page not found");

const first = await page.evaluate(async () => (await window.__TAURI_INTERNALS__.invoke("containers_list", { engine: "wslc" }))[0]?.id);
const app = await page.evaluate(async () => (await window.__TAURI_INTERNALS__.invoke("apps_list", { engine: "wslc" }).catch(() => []))[0]?.name);
const image = await page.evaluate(async () => (await window.__TAURI_INTERNALS__.invoke("images_list", { engine: "wslc" }).catch(() => [])).find((i) => i.repository)?.repository);
const routes = [
  "#/containers", `#/containers/${first}?tab=logs`, `#/containers/${first}?tab=terminal`, `#/containers/${first}?tab=files`, `#/containers/${first}?tab=stats`, `#/containers/${first}?tab=inspect`,
  "#/apps", ...(app ? [`#/apps/${encodeURIComponent(app)}`, `#/apps/${encodeURIComponent(app)}?tab=services`] : []),
  "#/images", ...(image ? [`#/images/${encodeURIComponent(image)}`] : []),
  "#/builds", "#/volumes", "#/networks", "#/networks?view=list", "#/storage", "#/security",
  "#/explore", "#/deploy", "#/diagnostics", "#/settings",
];

let failures = 0;
for (const hash of routes) {
  await page.evaluate((h) => (window.location.hash = h), hash);
  await page.waitForTimeout(1200);
  for (const theme of ["light", "dark"]) {
    await page.evaluate((t) => (document.documentElement.dataset.theme = t), theme);
    await page.waitForTimeout(150);
    const { violations } = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    for (const v of violations) {
      failures += 1;
      console.log(`${hash} [${theme}] ${v.id} (${v.impact}): ${v.nodes.map((n) => `${n.target.join(" ")} ${n.html.slice(0, 160)}`).slice(0, 3).join(" | ")}`);
    }
  }
}
await page.evaluate(() => (document.documentElement.dataset.theme = "system"));
console.log(failures === 0 ? `PASS: ${routes.length} routes x 2 themes, no WCAG 2.2 AA violations` : `FAIL: ${failures} violations`);
await browser.close();
process.exit(failures === 0 ? 0 : 1);
