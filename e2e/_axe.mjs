import { chromium } from "playwright-core";
import AxeBuilder from "@axe-core/playwright";
const browser = await chromium.connectOverCDP("http://127.0.0.1:9333");
const page = browser.contexts()[0].pages()[0];
for (const hash of ["#/containers/berth-detail-test?tab=inspect", "#/images/ghcr.io%2Fievangelist%2Fprofanity-filter-api%3Alatest", "#/containers/berth-term-test?tab=files&path=%2Fetc"]) {
  await page.evaluate((h) => (location.hash = h), hash);
  await page.waitForTimeout(2500);
  const r = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  console.log(hash, r.violations.map((v) => `${v.id}(${v.nodes.length}): ${v.nodes[0]?.target}`).join(" | ") || "clean");
}
await browser.close();
