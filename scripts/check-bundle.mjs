// Fails when the JavaScript that loads before first paint grows past its budget (docs/performance.md).
// Run after `npm run build`. Also writes bundle.json, which CI's job summary reads.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const BUDGET_KB = 900;
const dist = "dist";
const html = readFileSync(join(dist, "index.html"), "utf8");
const entries = [...html.matchAll(/<script[^>]+src="\/(assets\/[^"]+\.js)"/g), ...html.matchAll(/<link[^>]+rel="modulepreload"[^>]+href="\/(assets\/[^"]+\.js)"/g)].map((m) => m[1]);
if (entries.length === 0) {
  console.error(`No entry scripts found in ${dist}/index.html. Files: ${readdirSync(join(dist, "assets")).join(", ")}`);
  process.exit(1);
}
const files = entries.map((file) => ({ file, bytes: statSync(join(dist, file)).size }));
const kb = Math.round(files.reduce((sum, f) => sum + f.bytes, 0) / 1024);
writeFileSync("bundle.json", JSON.stringify({ kb, budget: BUDGET_KB, files: files.map((f) => ({ file: f.file, kb: Math.round(f.bytes / 1024) })) }));
console.log(`Startup JavaScript: ${kb} KB (budget ${BUDGET_KB} KB) in ${entries.join(", ")}`);
if (kb > BUDGET_KB) {
  console.error(`Over budget by ${kb - BUDGET_KB} KB. Load the new code on demand, or raise the budget in docs/performance.md and here with a reason.`);
  process.exit(1);
}
