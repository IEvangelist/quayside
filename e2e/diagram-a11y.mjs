// Runs axe (WCAG 2.2 AA) on every diagram on the docs site, in light and dark.
// Usage: pnpm site:dev, then  node e2e/diagram-a11y.mjs [base-url]
import { AxeBuilder } from "@axe-core/playwright";
import { chromium } from "playwright-core";
import { diagramPages, launch } from "./diagram-pages.mjs";

const base = process.argv[2] ?? "http://localhost:4321/quayside/";
const paths = ["", ...diagramPages().map((slug) => `docs/${slug}`)];

const browser = await launch(chromium);
let failed = 0;
for (const scheme of ["light", "dark"]) {
  for (const path of paths) {
    const ctx = await browser.newContext({ colorScheme: scheme });
    const page = await ctx.newPage();
    await page.goto(`${base}${path}`, { waitUntil: "networkidle" });
    const { violations } = await new AxeBuilder({ page }).include(".diagram").withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    failed += violations.length;
    console.log(`${scheme} ${path || "landing"}: ${violations.map((v) => `${v.id} (${v.nodes.length})`).join(", ") || "ok"}`);
    await ctx.close();
  }
}
await browser.close();
process.exitCode = failed ? 1 : 0;
