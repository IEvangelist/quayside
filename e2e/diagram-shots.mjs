// Screenshots every diagram on the docs site in light and dark, for reviewing a diagram change.
// Usage: pnpm site:dev, then  node e2e/diagram-shots.mjs [out-dir] [base-url]
// Writes <page>-<n>-<theme>.png per diagram, plus landing-<theme>.png, to out-dir (default
// website/dist/diagram-shots, which git ignores).
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { diagramPages, launch } from "./diagram-pages.mjs";

const out = process.argv[2] ?? join("website", "dist", "diagram-shots");
const base = process.argv[3] ?? "http://localhost:4321/quayside/";
mkdirSync(out, { recursive: true });

const browser = await launch(chromium);
for (const scheme of ["light", "dark"]) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 }, colorScheme: scheme, deviceScaleFactor: 1.5 });
  const page = await ctx.newPage();
  for (const slug of diagramPages()) {
    await page.goto(`${base}docs/${slug}`, { waitUntil: "networkidle" });
    const figures = await page.locator("figure.diagram").all();
    for (const [i, f] of figures.entries()) await f.screenshot({ path: join(out, `${slug}-${i}-${scheme}.png`) });
  }
  await page.goto(base, { waitUntil: "networkidle" });
  await page.locator("section.architecture").screenshot({ path: join(out, `landing-${scheme}.png`) });
  await ctx.close();
}
await browser.close();
console.log(`Diagram screenshots in ${out}`);
