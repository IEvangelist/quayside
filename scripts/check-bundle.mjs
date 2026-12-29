// Fails when the JavaScript that loads before first paint grows past its budget (docs/performance.md),
// or when React Aria's languages aren't where they belong (docs/localization.md). Run after
// `pnpm build`. Also writes bundle.json, which CI's job summary reads.
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { LAZY_ARIA_LOCALES } from "./vite-i18n.mjs";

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

/**
 * React Aria's strings: each Preview language's in a chunk of its own and never at startup, and no
 * other language's anywhere, since @react-aria/optimize-locales-plugin leaves those out. A language
 * is found by its search field's "Clear search", which differs between them (pt-PT's is pt-BR's).
 */
async function reactAriaProblems() {
  const require = createRequire(join(process.cwd(), "package.json"));
  const components = dirname(require.resolve("react-aria-components/package.json"));
  const dir = join(dirname(createRequire(join(components, "package.json")).resolve("react-aria/package.json")), "dist", "private", "intl", "searchfield");
  if (!existsSync(dir)) return [`React Aria keeps its strings somewhere new, so the check of its languages can't find them; update ${dir} in scripts/check-bundle.mjs.`];
  const text = (list) => list.map((f) => readFileSync(join(dist, f), "utf8")).join("\n");
  const startup = text(entries);
  const later = text(readdirSync(join(dist, "assets")).map((f) => `assets/${f}`).filter((f) => f.endsWith(".js") && !entries.includes(f)));
  const marker = {};
  for (const name of readdirSync(dir).filter((n) => /^[a-z]{2}-[A-Z]{2}\.mjs$/.test(n))) {
    marker[name.slice(0, -".mjs".length)] = (await import(pathToFileURL(join(dir, name)).href)).default["Clear search"];
  }
  const problems = [];
  for (const locale of LAZY_ARIA_LOCALES) {
    if (startup.includes(marker[locale])) problems.push(`React Aria's ${locale} strings load at startup; scripts/vite-i18n.mjs should put them in a chunk of their own.`);
    else if (!later.includes(marker[locale])) problems.push(`React Aria's ${locale} strings aren't in the build, so its controls stay in English in that language.`);
  }
  const kept = new Set(["en-US", ...LAZY_ARIA_LOCALES].map((l) => marker[l]));
  for (const [locale, words] of Object.entries(marker)) {
    if (!kept.has(words) && (startup.includes(words) || later.includes(words))) problems.push(`React Aria's ${locale} strings are in the build; @react-aria/optimize-locales-plugin in vite.config.ts should leave them out.`);
  }
  return problems;
}

const problems = await reactAriaProblems();
for (const p of problems) console.error(p);
if (problems.length === 0) console.log(`React Aria's strings: English at startup; ${LAZY_ARIA_LOCALES.join(", ")} in chunks of their own; no other language.`);

if (kb > BUDGET_KB) {
  console.error(`Over budget by ${kb - BUDGET_KB} KB. Load the new code on demand, or raise the budget in docs/performance.md and here with a reason.`);
  process.exit(1);
}
if (problems.length) process.exit(1);
