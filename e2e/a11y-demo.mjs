// Runs axe (WCAG 2.2 AA) over every route of the demo, every tab on each page, a few dialogs and
// scenarios, in light and dark. Needs no engine: the demo answers every command from fixtures.
// Usage: npm run demo:dev (in another terminal), then npm run a11y:demo [-- --url http://localhost:1430/]
// CHROME_PATH overrides the browser; otherwise the installed Chrome (or Edge) is used.
import { AxeBuilder } from "@axe-core/playwright";
import { chromium } from "playwright-core";

const argv = process.argv.slice(2);
const urlFlag = argv.indexOf("--url");
const base = (urlFlag === -1 ? "http://localhost:1430/" : argv[urlFlag + 1]).replace(/\/?$/, "/");

async function launch() {
  if (process.env.CHROME_PATH) return chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
  try {
    return await chromium.launch({ channel: "chrome", headless: true });
  } catch (error) {
    return chromium.launch({ channel: "msedge", headless: true }).catch(() => Promise.reject(error));
  }
}

const browser = await launch();
const page = await (await browser.newContext({ viewport: { width: 1280, height: 900 } })).newPage();
const errors = [];
page.on("pageerror", (e) => errors.push(String(e)));
const found = new Map();
let checks = 0;

async function axe(where) {
  for (const theme of ["light", "dark"]) {
    await page.evaluate((t) => (document.documentElement.dataset.theme = t), theme);
    await page.waitForTimeout(120);
    const { violations } = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    checks += 1;
    for (const v of violations) {
      for (const n of v.nodes.slice(0, 3)) {
        const key = `${v.id} ${n.target.join(" ")}`;
        if (!found.has(key)) found.set(key, `${where} [${theme}] ${v.id} (${v.impact}): ${n.target.join(" ")}\n  ${n.failureSummary?.split("\n").slice(0, 2).join(" ")}`);
      }
    }
  }
}

/** A page, then each of its tabs. */
async function visit(hash, scenario = "") {
  await page.goto(base + (scenario ? `?scenario=${scenario}` : "") + hash);
  await page.waitForTimeout(1400);
  await axe(hash + (scenario ? ` (${scenario})` : ""));
  const tabs = page.locator("main [role=tab]");
  for (let i = 1; i < (await tabs.count()); i++) {
    const name = (await tabs.nth(i).innerText()).trim().split("\n")[0];
    await tabs.nth(i).click();
    await page.waitForTimeout(900);
    await axe(`${hash} › ${name}`);
  }
}

/** The first item a list links to, for its detail page. */
async function firstDetail(list, pattern) {
  await page.goto(base + list);
  await page.waitForTimeout(1400);
  const hrefs = await page.$$eval("a[href]", (as) => as.map((a) => a.getAttribute("href")));
  return hrefs.find((h) => h && pattern.test(h));
}

const lists = ["#/containers", "#/apps", "#/images", "#/builds", "#/volumes", "#/networks", "#/storage", "#/security", "#/explore", "#/deploy", "#/ai", "#/move", "#/diagnostics", "#/settings"];
for (const hash of lists) await visit(hash);
const details = [
  ["#/containers", /^#\/containers\/[^?]+/],
  ["#/apps", /^#\/apps\/[^?]+/],
  ["#/images", /^#\/images\/(?!compare)[^?]+/],
  ["#/builds", /^#\/builds\/[^?]+/],
  ["#/volumes", /^#\/volumes\/[^?]+/],
  ["#/networks", /^#\/networks\/[^?]+/],
];
for (const [list, pattern] of details) {
  const href = await firstDetail(list, pattern);
  if (href) await visit(href);
  else errors.push(`No detail page linked from ${list}`);
}

// Dialogs, panels and scenarios that only appear on demand.
await visit("#/containers", "mcp-confirm");
await visit("#/containers", "blocked");
await page.click(".engine-plate");
await page.waitForTimeout(500);
await axe("engine list (blocked)");
await page.keyboard.press("Escape");
await page.goto(base + "#/builds");
await page.waitForTimeout(1200);
await page.getByRole("button", { name: /^Build/ }).first().click();
await page.waitForTimeout(500);
await axe("build dialog");
await page.keyboard.press("Escape");
await page.keyboard.press("Control+j");
await page.waitForTimeout(700);
await axe("ask panel");

await browser.close();
for (const line of found.values()) console.log(line);
if (errors.length) console.log(`Page errors:\n${errors.join("\n")}`);
console.log(found.size === 0 && errors.length === 0 ? `PASS: ${checks} checks, no WCAG 2.2 AA violations` : `FAIL: ${found.size} violations, ${errors.length} page errors`);
process.exit(found.size === 0 && errors.length === 0 ? 0 : 1);
