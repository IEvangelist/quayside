// Builds the site for GitHub Pages: the client bundle, a server bundle, then static HTML for every
// route (plus 404.html, sitemap.xml and robots.txt) so every page works without JavaScript.
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "vite";
import { renderCards } from "./og.mjs";
import { writeMarkdown } from "./markdown-export.mjs";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const configFile = join(site, "vite.config.ts");
const dist = join(site, "dist");
const ssr = join(site, ".ssr");
// SITE_URL points canonical and share links at another host, for previewing cards locally.
const SITE = process.env.SITE_URL ?? "https://ievangelist.github.io/quayside/";

await import("./lint-prose.mjs");

await build({ configFile, logLevel: "warn" });
await build({
  configFile,
  logLevel: "warn",
  define: { "import.meta.env.SITE_URL": JSON.stringify(SITE) },
  build: { ssr: join(site, "src", "entry-server.tsx"), outDir: ssr, emptyOutDir: true, copyPublicDir: false },
});

const { render, routes, shares, markdownInput } = await import(pathToFileURL(join(ssr, "entry-server.js")).href);
const template = readFileSync(join(dist, "index.html"), "utf8");

async function page(path, file) {
  const { html, head } = await render(path);
  const out = template.replace("<!--app-head-->", head).replace("<!--app-html-->", html);
  const target = join(dist, file);
  mkdirSync(dirname(target), { recursive: true });
  writeFileSync(target, out);
}

const paths = routes();
for (const path of paths) await page(path, path === "/" ? "index.html" : `${path.slice(1)}.html`);
await page("/404", "404.html");
await renderCards(shares(), dist);
const exported = writeMarkdown({ dist, site, siteUrl: SITE, ...markdownInput() });
console.log(`Wrote ${exported} Markdown pages, llms.txt and llms-full.txt.`);

// /docs and /docs/ (GitHub Pages serves docs/index.html for the slash) land on the first page.
const redirect = `<!doctype html><meta charset="utf-8"><title>Quayside docs</title><link rel="icon" type="image/svg+xml" href="/quayside/logo.svg"><meta name="robots" content="noindex"><link rel="canonical" href="${SITE}docs/introduction"><meta http-equiv="refresh" content="0; url=/quayside/docs/introduction"><a href="/quayside/docs/introduction">Quayside docs</a>`;
writeFileSync(join(dist, "docs.html"), redirect);
writeFileSync(join(dist, "docs", "index.html"), redirect);

const today = new Date().toISOString().slice(0, 10);
writeFileSync(
  join(dist, "sitemap.xml"),
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${paths
    .map((p) => `  <url><loc>${SITE}${p.slice(1)}</loc><lastmod>${today}</lastmod></url>`)
    .join("\n")}\n</urlset>\n`,
);
writeFileSync(join(dist, "robots.txt"), `User-agent: *\nAllow: /\n\nSitemap: ${SITE}sitemap.xml\n# Plain-text docs for language models: ${SITE}llms.txt\n`);
writeFileSync(join(dist, ".nojekyll"), "");
rmSync(ssr, { recursive: true, force: true });
console.log(`Built ${paths.length + 1} pages into ${dist}`);
