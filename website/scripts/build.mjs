// Builds the site for GitHub Pages: the client bundle, a server bundle, then static HTML for every
// route (plus 404.html, sitemap.xml and robots.txt) so every page works without JavaScript.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "vite";
import { analyticsTag } from "./analytics.mjs";
import { launch, renderCards } from "./og.mjs";
import { writeMarkdown } from "./markdown-export.mjs";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const configFile = join(site, "vite.config.ts");
const dist = join(site, "dist");
const ssr = join(site, ".ssr");
// SITE_URL points canonical and share links at another host, for previewing cards locally.
const SITE = process.env.SITE_URL ?? "https://ievangelist.github.io/quayside/";

await import("./lint-prose.mjs");

// The browser for the share cards starts while Vite builds; the two builds don't depend on each other.
const browser = launch();
await Promise.all([
  build({ configFile, logLevel: "warn" }),
  build({
    configFile,
    logLevel: "warn",
    define: { "import.meta.env.SITE_URL": JSON.stringify(SITE) },
    // Bundled rather than imported at render time: react-aria-components' entry alone takes over a second to load in Node.
    ssr: { noExternal: ["react-aria-components", "lucide-react"] },
    build: { ssr: join(site, "src", "entry-server.tsx"), outDir: ssr, emptyOutDir: true, copyPublicDir: false },
  }),
]);

const { render, routes, shares, markdownInput, feed } = await import(pathToFileURL(join(ssr, "entry-server.js")).href);
const template = readFileSync(join(dist, "index.html"), "utf8").replace("</head>", `${analyticsTag(process.env.GA_MEASUREMENT_ID)}</head>`);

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
await renderCards(shares(), dist, await browser);
const exported = writeMarkdown({ dist, site, siteUrl: SITE, ...markdownInput() });
console.log(`Wrote ${exported} Markdown pages, llms.txt and llms-full.txt.`);

// /docs and /docs/ (GitHub Pages serves docs/index.html for the slash) land on the first page.
// Link previews don't follow redirects, so the stub carries the Introduction's share metadata.
const intro = (await render("/docs/introduction")).head;
const redirect = `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <link rel="icon" type="image/svg+xml" href="/quayside/logo.svg">
    ${intro}
    <meta http-equiv="refresh" content="0; url=/quayside/docs/introduction">
  </head>
  <body><a href="/quayside/docs/introduction">Quayside docs</a></body>
</html>
`;
writeFileSync(join(dist, "docs.html"), redirect);
writeFileSync(join(dist, "docs", "index.html"), redirect);

// Each page's lastmod is its source's last commit; shallow clones leave it out rather than guess.
// One git log over every source is far faster than a git process per page. Combined diffs list a
// merge's files only when the merge itself changed them, which is what git log -1 -- <file> picks.
const repoRoot = join(site, "..");
const git = (...args) => execFileSync("git", args, { cwd: repoRoot, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], windowsHide: true, maxBuffer: 64 * 1024 * 1024 }).trim();
let shallow = true;
try {
  shallow = git("rev-parse", "--is-shallow-repository") !== "false";
} catch {
  // Not a git checkout.
}
function sourceOf(path) {
  if (path === "/") return "website/src/pages/Landing.tsx";
  if (path === "/contributors") return "website/src/pages/Contributors.tsx";
  const slug = path.slice("/docs/".length);
  if (slug === "compatibility") return "docs/compatibility.md";
  if (slug === "keyboard-shortcuts") return "src/lib/shortcuts.ts";
  if (slug === "release-notes") return "CHANGELOG.md";
  if (slug === "gallery") return "website/shots.json";
  return `website/content/docs/${slug}.md`;
}
const lastCommit = new Map();
if (!shallow) {
  try {
    let date = "";
    for (const line of git("log", "--diff-merges=combined", "--format=@%cI", "--name-only", "--", ...new Set(paths.map(sourceOf))).split("\n")) {
      if (line.startsWith("@")) date = line.slice(1);
      else if (line && !lastCommit.has(line)) lastCommit.set(line, date);
    }
  } catch {
    // Leave every lastmod out.
  }
}
function lastmod(path) {
  const date = lastCommit.get(sourceOf(path));
  return date ? `<lastmod>${date}</lastmod>` : "";
}
writeFileSync(
  join(dist, "sitemap.xml"),
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${paths
    .map((p) => `  <url><loc>${SITE}${p.slice(1)}</loc>${lastmod(p)}</url>`)
    .join("\n")}\n</urlset>\n`,
);
writeFileSync(join(dist, "robots.txt"), `User-agent: *\nAllow: /\n\nSitemap: ${SITE}sitemap.xml\n# Plain-text docs for language models: ${SITE}llms.txt\n`);
writeFileSync(join(dist, "blog", "rss.xml"), feed());
writeFileSync(join(dist, ".nojekyll"), "");
rmSync(ssr, { recursive: true, force: true });

// Every page a link can land on must unfurl: title, description, image (that exists) and alt text.
const required = ["og:title", "og:description", "og:image", "og:image:alt", "og:url", "twitter:card", "twitter:image"];
const missing = [];
const htmlFiles = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? htmlFiles(join(dir, e.name)) : e.name.endsWith(".html") ? [join(dir, e.name)] : []));
for (const file of htmlFiles(dist)) {
  const html = readFileSync(file, "utf8");
  const tag = (k) => new RegExp(`<meta (?:property|name)="${k}" content="([^"]+)"`).exec(html)?.[1];
  const lacks = required.filter((k) => !tag(k));
  const image = tag("og:image");
  if (image && !existsSync(join(dist, image.replace(/^https?:\/\/[^/]+\/quayside\//, "")))) lacks.push(`og:image file (${image})`);
  if (lacks.length) missing.push(`${file.slice(dist.length + 1)}: ${lacks.join(", ")}`);
}
if (missing.length) {
  console.error(`Share metadata check failed:\n${missing.map((m) => `  ${m}`).join("\n")}`);
  process.exit(1);
}
console.log(`Built ${paths.length + 1} pages into ${dist}`);
